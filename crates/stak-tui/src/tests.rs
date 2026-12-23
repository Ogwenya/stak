//! Screens drawn at many sizes and in every colour mode, plus key-driven runs
//! against real repositories.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::Color,
};
use stak_core::{
    detect::DetectedChain,
    git::{Git, Head, Repo},
    github::{
        BranchPr, FinishReport, PrState, PullRequest, RemoteRepo, RepoSlug, ReviewState,
        auth::{Token, TokenSource},
        finish::PushOutcome,
    },
    ops::{
        Edit,
        edit_base::EditBasePreview,
        remove::RemovePreview,
        reorder::{HeldCommits, ReorderPreview, Reparent},
    },
    recent::RepoSummary,
    stack::{
        BranchState, BranchStatus, RemoteState, Stack, StackStatus, StackStore, status::BaseStatus,
    },
    sync::{CommitProposal, ConflictFile, MergeStep, Plan, PlanKind, StepOutcome},
};
use stak_testkit::TestRepo;

use crate::{
    app::{App, Auth, Ctx, Effect, Overlay, RepoUi, Screen, Update, View, finish_message},
    components::{
        commit::CommitUi,
        edit_base::EditBaseUi,
        help::HelpUi,
        home::{no_repo::NoRepoUi, no_stacks::NoStacksUi},
        picker::{CloneUi, ImportUi, Load},
        prompt::{PromptUi, Purpose},
        remove::RemoveUi,
        reorder::ReorderUi,
        stack::{Focus, StackUi},
        sync::{LogKind, Stage, SyncUi},
    },
    config::{KeyBindings, Mode, Settings},
    model::{RepoData, StackData},
    theme::{ColorMode, Theme},
    worker::Msg,
};

/// 2026-12-14 10:00 UTC, so "2 min ago" stays put.
const NOW: u64 = 1_797_242_400;

fn ctx(git: Git, data_dir: PathBuf, cwd: PathBuf, mode: ColorMode) -> Ctx {
    Ctx {
        git,
        theme: Theme::new(mode),
        keys: KeyBindings::defaults(),
        data_dir,
        cwd,
        home: Some(PathBuf::from("/home/dev")),
        settings: Settings::default(),
        now: NOW,
        offline: true,
    }
}

fn app(mode: ColorMode) -> App {
    let mut app = App::new(ctx(
        Git::new("/nonexistent"),
        PathBuf::from("/nonexistent/data"),
        PathBuf::from("/home/dev/Downloads"),
        mode,
    ));
    app.auth = Auth::SignedIn(Token::new("test"), TokenSource::GhCli);
    app
}

fn render(app: &mut App, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    terminal
}

fn text(app: &mut App, w: u16, h: u16) -> String {
    render(app, w, h).backend().to_string()
}

// ---- Fixtures: the repository in the designs --------------------------------

fn pull(number: u64, title: &str, head: &str, base: &str) -> PullRequest {
    PullRequest {
        number,
        title: title.to_owned(),
        body: String::new(),
        head: head.to_owned(),
        head_owner: Some("acme".to_owned()),
        base: base.to_owned(),
        state: PrState::Open,
        draft: false,
        url: format!("https://github.com/acme/payments-service/pull/{number}"),
    }
}

fn branch(
    name: &str,
    parent: &str,
    state: BranchState,
    own: u32,
    remote: RemoteState,
) -> BranchStatus {
    BranchStatus {
        name: name.to_owned(),
        parent: Some(parent.to_owned()),
        state,
        own_commits: own,
        remote,
    }
}

fn stack_of(name: &str, base: &str, branches: &[(&str, Option<u64>)]) -> Stack {
    let mut stack = Stack::new(name, base).unwrap();
    for (b, pr) in branches {
        stack.push(*b).unwrap();
        stack.set_pr(b, *pr).unwrap();
    }
    stack
}

const CHECKOUT: [(&str, u64, &str); 6] = [
    (
        "feat/checkout-schema",
        412,
        "Order schema for the new checkout",
    ),
    ("feat/checkout-api", 413, "Checkout API endpoints"),
    (
        "feat/checkout-validation",
        414,
        "Validate addresses and cards",
    ),
    ("feat/checkout-ui", 415, "Summary card & checkout form"),
    ("feat/checkout-analytics", 417, "Checkout analytics events"),
    ("feat/checkout-flags", 418, "Flags for the checkout rollout"),
];

fn checkout_stack() -> StackData {
    let stack = stack_of(
        "Checkout redesign",
        "main",
        &CHECKOUT.map(|(b, pr, _)| (b, Some(pr))),
    );
    let up = RemoteState::UpToDate;
    let status = StackStatus {
        base: BaseStatus {
            name: "main".into(),
            exists: true,
            remote: up,
        },
        branches: vec![
            branch(CHECKOUT[0].0, "main", BranchState::InSync, 4, up),
            branch(CHECKOUT[1].0, CHECKOUT[0].0, BranchState::InSync, 6, up),
            branch(CHECKOUT[2].0, CHECKOUT[1].0, BranchState::InSync, 5, up),
            branch(
                CHECKOUT[3].0,
                CHECKOUT[2].0,
                BranchState::BehindParent { commits: 2 },
                7,
                up,
            ),
            branch(
                CHECKOUT[4].0,
                CHECKOUT[3].0,
                BranchState::WaitsOn {
                    branch: CHECKOUT[3].0.into(),
                },
                3,
                up,
            ),
            branch(
                CHECKOUT[5].0,
                CHECKOUT[4].0,
                BranchState::WaitsOn {
                    branch: CHECKOUT[4].0.into(),
                },
                2,
                up,
            ),
        ],
        sync_from: Some(3),
    };
    let mut data = StackData::new(stack, Ok(status));
    let mut below = "main";
    for (b, number, title) in CHECKOUT {
        let review = if number == 415 {
            ReviewState::Approved { count: 1 }
        } else {
            ReviewState::None
        };
        data.prs.insert(
            b.to_owned(),
            BranchPr {
                pull: pull(number, title, b, below),
                review,
            },
        );
        below = b;
    }
    data
}

fn simple_stack(name: &str, branches: &[&str], remote: RemoteState) -> StackData {
    let stack = stack_of(
        name,
        "main",
        &branches.iter().map(|b| (*b, None)).collect::<Vec<_>>(),
    );
    let mut parent = "main";
    let statuses = branches
        .iter()
        .map(|b| {
            let s = branch(b, parent, BranchState::InSync, 2, remote);
            parent = b;
            s
        })
        .collect();
    StackData::new(
        stack,
        Ok(StackStatus {
            base: BaseStatus {
                name: "main".into(),
                exists: true,
                remote: RemoteState::UpToDate,
            },
            branches: statuses,
            sync_from: None,
        }),
    )
}

fn payments(stacks: Vec<StackData>, head: &str, branches: &[&str]) -> RepoData {
    RepoData {
        name: "payments-service".into(),
        root: PathBuf::from("/home/dev/code/payments-service"),
        head: Head::Branch(head.into()),
        stacks,
        branches: branches.iter().map(|b| (*b).to_owned()).collect(),
        fetched: Some(NOW - 60),
        remote: Some(RemoteRepo {
            host: "github.com".into(),
            slug: RepoSlug::new("acme", "payments-service"),
        }),
        taken_out: Default::default(),
        upstream: Some((0, 0)),
    }
}

fn design_repo() -> RepoData {
    let mut branches: Vec<&str> = CHECKOUT.iter().map(|(b, _, _)| *b).collect();
    branches.extend([
        "feat/ledger-v2-model",
        "feat/ledger-v2-api",
        "feat/refund-queue",
        "fix/rounding",
        "main",
        "release/2.4",
    ]);
    branches.sort_unstable();
    payments(
        vec![
            checkout_stack(),
            simple_stack(
                "Ledger v2",
                &["feat/ledger-v2-model", "feat/ledger-v2-api"],
                RemoteState::UpToDate,
            ),
            simple_stack(
                "Refund queue",
                &["feat/refund-queue"],
                RemoteState::LocalOnly,
            ),
        ],
        "feat/checkout-validation",
        &branches,
    )
}

fn repo_ui(data: RepoData, view: View) -> Screen {
    Screen::Repo(Box::new(RepoUi {
        git: Git::new("/nonexistent"),
        repo: Repo {
            root: data.root.clone(),
            git_dir: data.root.join(".git"),
            common_dir: data.root.join(".git"),
            head: data.head.clone(),
            is_linked_worktree: false,
        },
        data,
        view,
        pulls: None,
    }))
}

fn main_app(mode: ColorMode) -> App {
    let mut app = app(mode);
    app.screen = repo_ui(
        design_repo(),
        View::Stack(StackUi {
            stack: 0,
            branch: 3,
            focus: Focus::Table,
        }),
    );
    app
}

fn sync_plan() -> Plan {
    Plan {
        kind: PlanKind::Sync,
        stack: "Checkout redesign".into(),
        steps: vec![
            MergeStep::new(CHECKOUT[2].0, CHECKOUT[3].0),
            MergeStep::new(CHECKOUT[3].0, CHECKOUT[4].0),
            MergeStep::new(CHECKOUT[4].0, CHECKOUT[5].0),
        ],
    }
}

fn conflict_sync(resolved: bool) -> SyncUi {
    let mut sync = SyncUi::detached(sync_plan(), "feat/checkout-validation");
    sync.outcomes[0] = Some(StepOutcome::Merged {
        commit: "8c41e2f9a0".into(),
    });
    sync.current = 1;
    sync.stage = Stage::Conflicts;
    sync.conflicted.insert(1);
    sync.files = vec![
        ConflictFile {
            path: "src/analytics/events.ts".into(),
            markers_left: 0,
            deleted: false,
        },
        ConflictFile {
            path: "src/checkout/Summary.tsx".into(),
            markers_left: if resolved { 0 } else { 3 },
            deleted: false,
        },
    ];
    sync.file = 1;
    if !resolved {
        sync.preview = Some((
            42,
            vec![
                "<<<<<<< feat/checkout-analytics".into(),
                "  track('summary_viewed', { total });".into(),
                "=======".into(),
                "  <SummaryCard total={total} items={items} />".into(),
                ">>>>>>> feat/checkout-ui".into(),
            ],
        ));
    }
    let lines = [
        (LogKind::Command, "$ git checkout feat/checkout-ui"),
        (
            LogKind::Command,
            "$ git merge --no-ff feat/checkout-validation",
        ),
        (LogKind::Output, "Merge made by the 'ort' strategy."),
        (LogKind::Command, "$ git checkout feat/checkout-analytics"),
        (LogKind::Command, "$ git merge --no-ff feat/checkout-ui"),
        (LogKind::Output, "Auto-merging src/analytics/events.ts"),
        (
            LogKind::Conflict,
            "CONFLICT (content): Merge conflict in src/analytics/events.ts",
        ),
        (LogKind::Output, "Auto-merging src/checkout/Summary.tsx"),
        (
            LogKind::Conflict,
            "CONFLICT (content): Merge conflict in src/checkout/Summary.tsx",
        ),
        (
            LogKind::Output,
            "Automatic merge failed; fix conflicts and then commit the result.",
        ),
        (
            LogKind::Note,
            "— sync paused, waiting for conflicts to be resolved",
        ),
    ];
    sync.log = lines.iter().map(|(k, l)| (*k, (*l).to_owned())).collect();
    sync
}

fn sync_app(sync: SyncUi) -> App {
    let mut app = app(ColorMode::TrueColor);
    app.screen = repo_ui(design_repo(), View::Sync(Box::new(sync)));
    app
}

fn reorder_ui() -> ReorderUi {
    let stack = checkout_stack().stack;
    let original: Vec<String> = CHECKOUT.iter().map(|(b, _, _)| (*b).to_owned()).collect();
    let mut order = original.clone();
    order.swap(2, 3);
    let reparent = |branch: &str, pr: u64, old: &str, new: &str| Reparent {
        branch: branch.into(),
        pr: Some(pr),
        old_parent: old.into(),
        new_parent: new.into(),
    };
    let mut after = stack.clone();
    after.branches.swap(2, 3);
    let preview = ReorderPreview {
        edit: Edit {
            before: Some(stack.clone()),
            after,
            plan: Plan {
                kind: PlanKind::Reorder,
                stack: stack.name.clone(),
                steps: vec![],
            },
        },
        reparented: vec![
            reparent(CHECKOUT[3].0, 415, CHECKOUT[2].0, CHECKOUT[1].0),
            reparent(CHECKOUT[2].0, 414, CHECKOUT[1].0, CHECKOUT[3].0),
            reparent(CHECKOUT[4].0, 417, CHECKOUT[3].0, CHECKOUT[2].0),
        ],
        held: vec![HeldCommits {
            holder: "checkout-ui".into(),
            holder_pr: Some(415),
            branch: "checkout-validation".into(),
            branch_pr: Some(414),
            commits: 5,
        }],
    };
    ReorderUi {
        stack,
        original,
        order,
        selected: 3,
        preview: Ok(preview),
    }
}

fn no_stacks_app() -> App {
    let mut app = app(ColorMode::TrueColor);
    let data = payments(
        vec![],
        "feat/refunds-api",
        &[
            "feat/refunds-api",
            "feat/refunds-model",
            "feat/refunds-ui",
            "fix/rounding",
            "main",
            "release/2.4",
        ],
    );
    let chain = DetectedChain {
        base: "main".into(),
        branches: vec![
            "feat/refunds-model".into(),
            "feat/refunds-api".into(),
            "feat/refunds-ui".into(),
        ],
        prs: BTreeMap::from([
            ("feat/refunds-model".into(), 501),
            ("feat/refunds-api".into(), 502),
        ]),
        pr_bases_differ: vec![("feat/refunds-api".into(), 502, "main".into())],
        suggested_name: "Refunds".into(),
    };
    app.screen = repo_ui(
        data,
        View::Home(NoStacksUi {
            chains: vec![chain],
            selected: 0,
        }),
    );
    app
}

fn no_repo_app() -> App {
    let mut app = app(ColorMode::TrueColor);
    let summary = |path: &str, ago: u64, stacks: usize, out: usize, available: bool| RepoSummary {
        path: PathBuf::from(path),
        opened: NOW - ago,
        available,
        stacks,
        out_of_sync: out,
    };
    let recent = vec![
        summary("/home/dev/code/payments-service", 120, 3, 1, true),
        summary("/home/dev/code/ledger", 30 * 3600, 1, 0, true),
        summary("/home/dev/code/mobile-app", 3 * 86_400, 0, 0, true),
        summary("/home/dev/work/infra", 9 * 86_400, 2, 0, true),
    ];
    app.screen = Screen::NoRepo(NoRepoUi {
        path: PathBuf::from("/home/dev/Downloads"),
        shown: "~/Downloads".into(),
        reason: "isn't a git repository".into(),
        recent_shown: recent
            .iter()
            .map(|r| r.path.display().to_string().replace("/home/dev", "~"))
            .collect(),
        recent,
        selected: 0,
        filter: None,
    });
    app
}

// ---- Snapshots: one for each screen ------------------------------------------

fn edit_base_at(w: u16, h: u16) -> String {
    let mut app = main_app(ColorMode::TrueColor);
    let stack = checkout_stack().stack;
    let mut after = stack.clone();
    after.base = "release/2.4".into();
    let preview = EditBasePreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan: stak_core::sync::plan::merge_up(PlanKind::EditBase, &after, 0),
            after,
        },
        commits_left_behind: 3,
    };
    app.overlay = Some(Overlay::EditBase(EditBaseUi {
        stack,
        candidates: vec![
            "release/2.4".into(),
            "fix/rounding".into(),
            "feat/refund-queue".into(),
        ],
        selected: 0,
        preview: Some(Ok(preview)),
    }));
    text(&mut app, w, h)
}

fn remove_at(w: u16, h: u16) -> String {
    let mut app = main_app(ColorMode::TrueColor);
    let stack = checkout_stack().stack;
    let mut after = stack.clone();
    after.remove(CHECKOUT[3].0).unwrap();
    let preview = RemovePreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan: Plan {
                kind: PlanKind::Remove,
                stack: stack.name.clone(),
                steps: vec![
                    MergeStep::new(CHECKOUT[2].0, CHECKOUT[4].0),
                    MergeStep::new(CHECKOUT[4].0, CHECKOUT[5].0),
                ],
            },
            after,
        },
        branch: CHECKOUT[3].0.into(),
        pr: Some(415),
        child: Some(CHECKOUT[4].0.into()),
        commits_kept: 7,
    };
    let mut ui = RemoveUi::new(stack.name.clone(), CHECKOUT[2].0.into(), preview);
    ui.options.delete_branch = true;
    app.overlay = Some(Overlay::Remove(ui));
    text(&mut app, w, h)
}

// ---- Colour modes -------------------------------------------------------------

fn colors(app: &mut App) -> Vec<Color> {
    let terminal = render(app, 150, 40);
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .flat_map(|c| [c.fg, c.bg])
        .collect()
}

#[test]
fn no_color_draws_no_colour() {
    for mut app in [main_app(ColorMode::None), {
        let mut a = sync_app(conflict_sync(false));
        a.ctx.theme = Theme::new(ColorMode::None);
        a
    }] {
        assert!(colors(&mut app).iter().all(|c| *c == Color::Reset));
    }
}

#[test]
fn sixteen_colour_mode_uses_only_named_colours() {
    let used = colors(&mut main_app(ColorMode::Ansi16));
    assert!(
        used.iter()
            .all(|c| !matches!(c, Color::Rgb(..) | Color::Indexed(_)))
    );
    assert!(used.contains(&Color::Yellow), "warnings stand out");
}

#[test]
fn colour_256_mode_uses_no_true_colour() {
    let used = colors(&mut main_app(ColorMode::Ansi256));
    assert!(used.iter().all(|c| !matches!(c, Color::Rgb(..))));
    assert!(used.iter().any(|c| matches!(c, Color::Indexed(_))));
}

#[test]
fn text_is_the_same_in_every_mode() {
    let truecolor = text(&mut main_app(ColorMode::TrueColor), 150, 40);
    for mode in [ColorMode::Ansi256, ColorMode::Ansi16, ColorMode::None] {
        assert_eq!(text(&mut main_app(mode), 150, 40), truecolor);
    }
}

// ---- Layout -------------------------------------------------------------------

#[test]
fn every_screen_draws_at_every_size_from_the_minimum() {
    let sizes = [
        (100, 30),
        (101, 31),
        (119, 33),
        (120, 34),
        (139, 38),
        (150, 40),
        (220, 60),
    ];
    let builders: Vec<fn() -> App> = vec![
        || main_app(ColorMode::TrueColor),
        || sync_app(conflict_sync(false)),
        no_repo_app,
        no_stacks_app,
        || {
            let mut a = app(ColorMode::TrueColor);
            a.screen = repo_ui(design_repo(), View::Reorder(Box::new(reorder_ui())));
            a
        },
    ];
    for build in &builders {
        for (w, h) in sizes {
            let screen = text(&mut build(), w, h);
            assert!(screen.lines().count() == usize::from(h));
        }
    }
    // Smaller than supported still doesn't panic.
    for build in &builders {
        for (w, h) in [(80, 24), (50, 12), (40, 10), (10, 3), (1, 1)] {
            text(&mut build(), w, h);
        }
    }
}

#[test]
fn every_dialog_draws_at_small_sizes() {
    let dialogs: Vec<fn() -> App> = vec![
        || {
            let mut a = main_app(ColorMode::TrueColor);
            a.overlay = Some(Overlay::Help(HelpUi {
                mode: Mode::Stack,
                scroll: 0,
            }));
            a
        },
        || {
            let mut a = sync_app(conflict_sync(true));
            let proposal = CommitProposal {
                step: MergeStep::new("a", "b"),
                message: "Merge branch 'a' into b\n\nConflicts:\n    x".into(),
                conflicted_files: vec!["x".into()],
                merged_cleanly: 1,
                parents: ["1".into(), "2".into()],
            };
            a.overlay = Some(Overlay::Commit(CommitUi::new(proposal, false)));
            a
        },
        || {
            let mut a = main_app(ColorMode::TrueColor);
            a.overlay = Some(Overlay::Prompt(PromptUi::new(
                Purpose::OpenPath,
                "Open",
                "Folder:",
                "~/code",
            )));
            a
        },
        || {
            let mut a = no_repo_app();
            a.overlay = Some(Overlay::Clone(CloneUi::new("~".into(), Load::Loading)));
            a
        },
        || {
            let mut a = no_stacks_app();
            a.overlay = Some(Overlay::Import(ImportUi {
                chains: Load::Loading,
                selected: 0,
            }));
            a
        },
        || {
            let mut a = main_app(ColorMode::TrueColor);
            a.overlay = Some(Overlay::Message(finish_message(
                "X",
                &FinishReport {
                    pushes: vec![("a".into(), PushOutcome::Pushed)],
                    pulls: vec![],
                    stopped: Some("offline".into()),
                },
            )));
            a
        },
    ];
    for build in &dialogs {
        for (w, h) in [(150, 40), (100, 30), (80, 24), (50, 12), (49, 11), (1, 1)] {
            text(&mut build(), w, h);
        }
    }
    // The edit-base and remove dialogs.
    for (w, h) in [(100, 30), (80, 24), (50, 12)] {
        edit_base_at(w, h);
        remove_at(w, h);
    }
}

// ---- Keyboard and mouse ---------------------------------------------------------

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(app: &mut App, keys: &str) {
    for c in keys.chars() {
        app.handle_key(key(KeyCode::Char(c)));
    }
}

#[test]
fn every_action_shown_in_the_designs_has_a_key() {
    use crate::action::Action::{self, *};
    let keys = KeyBindings::defaults();
    let needed: &[(Mode, &[crate::action::Action])] = &[
        (
            Mode::NoRepo,
            &[
                Up,
                Down,
                Select,
                GitInit,
                Clone,
                OpenPath,
                Filter,
                Quit,
                Help,
                Action::Update,
            ],
        ),
        (
            Mode::NoStacks,
            &[
                Detect,
                NewStack,
                Import,
                Up,
                Down,
                Select,
                Help,
                Quit,
                Fetch,
                Action::Update,
            ],
        ),
        (
            Mode::Stack,
            &[
                Sync,
                EditBase,
                Reorder,
                Remove,
                Push,
                Fetch,
                Up,
                Down,
                Select,
                NextPane,
                Help,
                Quit,
                CheckOut,
                Terminal,
                NewStack,
                AddBranch,
                Undo,
                Land,
                FixMissing,
                PrevStack,
                NextStack,
                Action::Update,
            ],
        ),
        (
            Mode::Sync,
            &[
                OpenEditor, CheckAgain, Select, Abort, Up, Down, NextPane, Quit, Push, Back,
            ],
        ),
        (Mode::Commit, &[Select, OpenEditor, ToggleOption, Back]),
        (
            Mode::Reorder,
            &[MoveUp, MoveDown, Up, Down, Select, ResetOrder, Back],
        ),
        (Mode::EditBase, &[Up, Down, Select, Back]),
        (
            Mode::Remove,
            &[ToggleDelete, ToggleRevert, ToggleClosePr, Select, Back],
        ),
    ];
    for (mode, actions) in needed {
        for action in *actions {
            assert!(
                keys.key_for(*mode, *action).is_some(),
                "{action} has no key in {mode}"
            );
        }
    }
}

#[test]
fn moving_and_switching_panes_by_keyboard_and_mouse() {
    let mut app = main_app(ColorMode::TrueColor);
    let state = |app: &App| match &app.repo().unwrap().view {
        View::Stack(s) => s.clone(),
        _ => panic!("not on the stack view"),
    };
    app.handle_key(key(KeyCode::Up));
    assert_eq!(state(&app).branch, 4);
    app.handle_key(key(KeyCode::Down));
    app.handle_key(key(KeyCode::Down));
    assert_eq!(state(&app).branch, 2);
    app.handle_key(key(KeyCode::Tab));
    assert_eq!(state(&app).focus, Focus::Sidebar);
    app.handle_key(key(KeyCode::Down));
    assert_eq!(state(&app).stack, 1);
    press(&mut app, "]");
    assert_eq!(state(&app).stack, 2);

    // Clicking a branch row in the table selects it.
    let mut app = main_app(ColorMode::TrueColor);
    render(&mut app, 150, 40);
    let (rect, _) = app
        .hits
        .0
        .iter()
        .find(|(_, h)| *h == crate::components::Hit::Branch(5))
        .copied()
        .unwrap();
    app.handle_mouse(ratatui::crossterm::event::MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Down(
            ratatui::crossterm::event::MouseButton::Left,
        ),
        column: rect.x + 10,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(state(&app).branch, 5);

    // ? opens help and esc closes it.
    press(&mut app, "?");
    assert!(matches!(app.overlay, Some(Overlay::Help(_))));
    app.handle_key(key(KeyCode::Esc));
    assert!(app.overlay.is_none());
}

#[test]
fn rebinding_a_key_changes_the_hint() {
    let mut app = main_app(ColorMode::TrueColor);
    app.ctx.keys = KeyBindings::from_sources(&[
        include_str!("../.config/config.json5"),
        r#"{ keybindings: { Stack: { "<s>": "Unbound", "<S>": "Sync" } } }"#,
    ])
    .unwrap();
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains(" S  sync"));
    assert!(!screen.contains(" s  sync"));
}

// ---- Full runs against real repositories -----------------------------------------

/// A stack s1 → s2 → s3 on main, where syncing stops on s1 → s2 because both
/// edited shared.txt.
fn conflicted_repo() -> TestRepo {
    let r = TestRepo::new();
    r.stack("main", &["s1", "s2", "s3"]);
    r.conflict("s1", "s2", "shared.txt");
    r.checkout("s3");
    let mut stack = Stack::new("Feature", "main").unwrap();
    for b in ["s1", "s2", "s3"] {
        stack.push(b).unwrap();
    }
    let common = r.path().join(".git");
    StackStore::new(&common).save(&[stack]).unwrap();
    r
}

fn real_app(r: &TestRepo) -> App {
    let git = r
        .env()
        .into_iter()
        .fold(Git::new(r.path()), |git, (k, v)| git.with_env(k, v));
    let mut app = App::new(ctx(
        git,
        r.scratch().join("data"),
        r.path(),
        ColorMode::TrueColor,
    ));
    app.start(&r.path());
    app
}

fn sync_stage(app: &App) -> Option<Stage> {
    match &app.repo()?.view {
        View::Sync(s) => Some(s.stage.clone()),
        _ => None,
    }
}

#[test]
fn a_full_conflict_round_trip() {
    let r = conflicted_repo();
    let mut app = real_app(&r);
    assert!(matches!(app.repo().unwrap().view, View::Stack(_)));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("s1 got 1 new commit"), "{screen}");

    // s: sync. It stops on the conflict.
    press(&mut app, "s");
    assert_eq!(sync_stage(&app), Some(Stage::Conflicts));
    assert!(r.merge_in_progress());
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("shared.txt"), "{screen}");
    assert!(screen.contains("3 conflict markers left"), "{screen}");
    assert!(screen.contains("<<<<<<<"), "{screen}");

    // ⏎ is refused while markers are left.
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(sync_stage(&app), Some(Stage::Conflicts));
    assert!(app.overlay.is_none());

    // e opens the file at the conflict.
    let effect = app.handle_key(key(KeyCode::Char('e')));
    match effect {
        Some(crate::app::Effect::Edit { path, line, .. }) => {
            // git resolves symlinks, and macOS's temp folder is behind one.
            assert_eq!(
                path.canonicalize().unwrap(),
                r.path().join("shared.txt").canonicalize().unwrap()
            );
            assert_eq!(line, Some(1));
        }
        other => panic!("expected the editor, got {other:?}"),
    }
    // The "editor" fixes the file; stak checks again when it closes.
    r.write("shared.txt", "both\n");
    app.after_editor(crate::app::AfterEdit::Conflicts);
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("All conflicts resolved"), "{screen}");

    // ⏎ continues and offers the commit; editing the message works.
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.overlay, Some(Overlay::Commit(_))));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("Merge branch 's1' into s2"), "{screen}");
    press(&mut app, "x");
    app.handle_key(key(KeyCode::Backspace));
    app.handle_key(key(KeyCode::Esc));
    // ⏎ commits and the sync runs to the end.
    app.handle_key(key(KeyCode::Enter));
    assert!(app.overlay.is_none());
    assert_eq!(sync_stage(&app), Some(Stage::Done));
    assert!(!r.merge_in_progress());
    assert!(r.is_ancestor("s1", "s2"));
    assert!(r.is_ancestor("s2", "s3"));
    assert_eq!(r.current_branch().as_deref(), Some("s3"));
    assert_eq!(r.read("shared.txt"), "both\n");

    // esc goes back to the stack, now in sync.
    app.handle_key(key(KeyCode::Esc));
    let screen = text(&mut app, 150, 40);
    assert!(matches!(app.repo().unwrap().view, View::Stack(_)));
    assert!(screen.contains("✓ in sync"), "{screen}");
}

#[test]
fn aborting_puts_every_branch_back() {
    let r = conflicted_repo();
    let before: Vec<String> = ["s1", "s2", "s3"].iter().map(|b| r.rev(b)).collect();
    let mut app = real_app(&r);
    press(&mut app, "s");
    assert_eq!(sync_stage(&app), Some(Stage::Conflicts));
    press(&mut app, "a");
    assert_eq!(sync_stage(&app), Some(Stage::Aborted));
    assert!(!r.merge_in_progress());
    let after: Vec<String> = ["s1", "s2", "s3"].iter().map(|b| r.rev(b)).collect();
    assert_eq!(before, after);
    assert_eq!(r.current_branch().as_deref(), Some("s3"));
}

#[test]
fn quitting_mid_conflict_resumes_next_time() {
    let r = conflicted_repo();
    let mut app = real_app(&r);
    press(&mut app, "s");
    press(&mut app, "q");
    assert!(app.quit);
    drop(app);

    let mut app = real_app(&r);
    assert_eq!(sync_stage(&app), Some(Stage::Conflicts));
    r.write("shared.txt", "both\n");
    press(&mut app, "c");
    app.handle_key(key(KeyCode::Enter));
    // Commit with the default message from now on.
    press(&mut app, " ");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(sync_stage(&app), Some(Stage::Done));
    assert!(Settings::load(&r.scratch().join("data")).always_default_message);
}

#[test]
fn reorder_then_undo_by_keyboard() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b", "c"]);
    let mut stack = Stack::new("Letters", "main").unwrap();
    for b in ["a", "b", "c"] {
        stack.push(b).unwrap();
    }
    StackStore::new(&r.path().join(".git"))
        .save(&[stack])
        .unwrap();
    let tips: Vec<String> = ["a", "b", "c"].iter().map(|x| r.rev(x)).collect();

    let mut app = real_app(&r);
    // c is selected (it's checked out). Move it below b.
    press(&mut app, "r");
    assert!(matches!(app.repo().unwrap().view, View::Reorder(_)));
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("moved down one · was above b"), "{screen}");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(sync_stage(&app), Some(Stage::Done));
    app.handle_key(key(KeyCode::Esc));
    let order: Vec<String> = match &app.repo().unwrap().view {
        View::Stack(s) => app.repo().unwrap().data.stacks[s.stack]
            .stack
            .branches
            .iter()
            .map(|b| b.name.clone())
            .collect(),
        _ => panic!("not on the stack view"),
    };
    assert_eq!(order, ["a", "c", "b"]);
    assert!(r.is_ancestor("c", "b"));

    // z: undo puts the order and the tips back.
    press(&mut app, "z");
    let after: Vec<String> = ["a", "b", "c"].iter().map(|x| r.rev(x)).collect();
    assert_eq!(after, tips);
    let order: Vec<&str> = app.repo().unwrap().data.stacks[0]
        .stack
        .branches
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(order, ["a", "b", "c"]);
}

#[test]
fn adopting_a_detected_chain_from_the_home_screen() {
    let r = TestRepo::new();
    r.stack("main", &["feat/refunds-model", "feat/refunds-api"]);
    let mut app = real_app(&r);
    assert!(matches!(app.repo().unwrap().view, View::Home(_)));
    let screen = text(&mut app, 150, 40);
    assert!(
        screen.contains("main → feat/refunds-model → feat/refunds-api"),
        "{screen}"
    );
    app.handle_key(key(KeyCode::Enter));
    let data = &app.repo().unwrap().data;
    assert_eq!(data.stacks.len(), 1);
    assert_eq!(data.stacks[0].stack.name, "Refunds");
    assert!(matches!(app.repo().unwrap().view, View::Stack(_)));
}

#[test]
fn adding_a_branch_by_keyboard() {
    let r = TestRepo::new();
    r.stack("main", &["a"]);
    let mut stack = Stack::new("Letters", "main").unwrap();
    stack.push("a").unwrap();
    StackStore::new(&r.path().join(".git"))
        .save(&[stack])
        .unwrap();
    let mut app = real_app(&r);
    press(&mut app, "a");
    assert!(matches!(app.overlay, Some(Overlay::Prompt(_))));
    press(&mut app, "b");
    app.handle_key(key(KeyCode::Enter));
    assert!(app.overlay.is_none(), "{:?}", app.toast);
    assert_eq!(r.current_branch().as_deref(), Some("b"));
    let names: Vec<&str> = app.repo().unwrap().data.stacks[0]
        .stack
        .branches
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn outside_a_repository_git_init_opens_it() {
    let r = TestRepo::new();
    let folder = r.scratch().join("empty");
    std::fs::create_dir_all(&folder).unwrap();
    let git = r
        .env()
        .into_iter()
        .fold(Git::new(&folder), |git, (k, v)| git.with_env(k, v));
    let mut app = App::new(ctx(
        git,
        r.scratch().join("data"),
        folder.clone(),
        ColorMode::TrueColor,
    ));
    app.start(&folder);
    assert!(matches!(app.screen, Screen::NoRepo(_)));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("isn't a git repository"), "{screen}");
    press(&mut app, "g");
    assert!(app.repo().is_some(), "{:?}", app.toast);
    // It's now in the recent list.
    let recent = stak_core::recent::RecentRepos::new(r.scratch().join("data").join("recent.json"));
    assert_eq!(recent.list().unwrap().len(), 1);
}

#[test]
fn background_jobs_report_back() {
    let mut app = main_app(ColorMode::TrueColor);
    app.worker
        .spawn("testing", || crate::worker::Msg::PrClosed(Ok(7)));
    let msg = app.worker.recv_timeout(Duration::from_secs(5)).unwrap();
    app.on_msg(msg);
    assert_eq!(
        app.toast.as_ref().map(|t| t.text.as_str()),
        Some("Closed PR #7")
    );
    assert!(!app.worker.is_busy());
}

#[test]
fn updating_takes_two_presses() {
    let u = key(KeyCode::Char('u'));
    for build in [
        || main_app(ColorMode::TrueColor),
        no_repo_app,
        no_stacks_app,
    ] {
        let mut app = build();
        // Tests are offline, so the first press starts nothing.
        assert_eq!(app.handle_key(u), None);
        app.update = Update::Checking;
        assert_eq!(app.handle_key(u), None);

        app.on_msg(Msg::UpdateChecked(Ok(Some("v9.0.0".into()))));
        let screen = text(&mut app, 150, 40);
        assert!(screen.contains("stak v9.0.0 is out"), "{screen}");
        assert!(screen.contains("Press u again to update"), "{screen}");
        assert_eq!(app.handle_key(u), Some(Effect::Update("v9.0.0".into())));

        // A failure shows why, and the next press tries again.
        app.after_update("v9.0.0".into(), Err("Error: checksum mismatch\n".into()));
        assert!(text(&mut app, 150, 40).contains("checksum mismatch"));
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.handle_key(u), Some(Effect::Update("v9.0.0".into())));

        app.after_update("v9.0.0".into(), Ok(()));
        assert!(text(&mut app, 150, 40).contains("Updated to v9.0.0"));
        assert_eq!(app.handle_key(u), None);
        assert!(text(&mut app, 150, 40).contains("Updated to v9.0.0"));
    }
}

#[test]
fn an_update_check_with_nothing_new_can_be_repeated() {
    let mut app = main_app(ColorMode::TrueColor);
    for (result, says) in [
        (Ok(None), "is the latest version"),
        (
            Err("offline".to_owned()),
            "Couldn't check for updates: offline",
        ),
    ] {
        app.update = Update::Checking;
        app.on_msg(Msg::UpdateChecked(result));
        assert!(text(&mut app, 150, 40).contains(says));
        assert_eq!(app.update, Update::Unchecked);
    }
}

/// A stack of a and b, with PR #8 from c on top of it on GitHub.
fn app_with_a_new_pr() -> (TestRepo, App, impl Fn(&mut App)) {
    let mut r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.add_origin();
    r.git(["push", "--quiet", "origin", "a", "b", "b:refs/heads/c"]);
    let mut stack = Stack::new("Letters", "main").unwrap();
    stack.push("a").unwrap();
    stack.push("b").unwrap();
    StackStore::new(&r.path().join(".git"))
        .save(&[stack])
        .unwrap();
    let app = real_app(&r);
    let root = app.repo().unwrap().data.root.clone();
    let prs_load = move |app: &mut App| {
        // The test's origin is a folder, not GitHub.
        app.repo_mut().unwrap().data.remote = Some(RemoteRepo {
            host: "github.com".into(),
            slug: RepoSlug::new("acme", "app"),
        });
        app.on_msg(Msg::Prs {
            root: root.clone(),
            prs: vec![],
            pulls: vec![pull(8, "C", "c", "b")],
        });
    };
    (r, app, prs_load)
}

fn finish_job(app: &mut App) {
    let msg = app.worker.recv_timeout(Duration::from_secs(20)).unwrap();
    app.on_msg(msg);
}

fn has_c(app: &App) -> bool {
    app.repo().unwrap().data.stacks[0].stack.contains("c")
}

#[test]
fn a_new_pr_is_offered_before_any_fetch() {
    let (_r, mut app, prs_load) = app_with_a_new_pr();
    prs_load(&mut app);
    assert!(!app.worker.is_busy());
    let screen = text(&mut app, 150, 40);
    assert!(
        screen.contains("PR #8 (c) is on top of this stack"),
        "{screen}"
    );
    assert!(screen.contains("add #8"), "{screen}");

    press(&mut app, "i");
    finish_job(&mut app);
    assert!(has_c(&app));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("Added PR #8 (c) to Letters"), "{screen}");
    assert!(!screen.contains("add #8"), "{screen}");
}

#[test]
fn fetching_adds_a_new_pr_to_its_stack() {
    let (_r, mut app, prs_load) = app_with_a_new_pr();
    let root = app.repo().unwrap().data.root.clone();
    let fetch = |app: &mut App| {
        app.on_msg(Msg::Fetched {
            root: root.clone(),
            result: Ok(()),
        });
        prs_load(app);
    };
    fetch(&mut app);
    finish_job(&mut app);
    assert!(has_c(&app));
    let screen = text(&mut app, 150, 40);
    assert!(screen.contains("Added PR #8 (c) to Letters"), "{screen}");

    // Once undone, fetching again only offers it.
    press(&mut app, "z");
    assert!(!has_c(&app));
    fetch(&mut app);
    assert!(!app.worker.is_busy());
    assert!(!has_c(&app));
    assert!(text(&mut app, 150, 40).contains("add #8"));
    press(&mut app, "i");
    finish_job(&mut app);
    assert!(has_c(&app));
}

#[test]
fn adding_a_branch_that_is_only_on_origin_uses_it() {
    let mut r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.add_origin();
    let mut stack = Stack::new("Letters", "main").unwrap();
    stack.push("a").unwrap();
    StackStore::new(&r.path().join(".git"))
        .save(&[stack])
        .unwrap();
    let theirs = r.rev("b");
    r.git(["push", "--quiet", "origin", "b"]);
    r.checkout("a");
    r.git(["branch", "-D", "b"]);

    let mut app = real_app(&r);
    press(&mut app, "ab");
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(r.rev("b"), theirs);
    assert!(app.repo().unwrap().data.stacks[0].stack.contains("b"));
}
