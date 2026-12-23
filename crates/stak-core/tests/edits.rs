mod common;

use common::{forge::MemoryForge, git};
use stak_core::{
    git::repo,
    github::{FinishOptions, PrState, RepoSlug, finish},
    ops::{
        create, edit_base, land,
        remove::{self, RemoveOptions},
        reorder, undo,
    },
    stack::{Stack, StackStore},
    sync::{MergeStep, Progress, SyncEngine},
};
use stak_testkit::TestRepo;

fn store(r: &TestRepo) -> StackStore {
    StackStore::for_repo(&repo::open(&git(r)).unwrap())
}

fn save(r: &TestRepo, stack: &Stack) {
    store(r).save(std::slice::from_ref(stack)).unwrap();
}

fn load(r: &TestRepo, name: &str) -> Stack {
    store(r)
        .load()
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no stack {name}"))
}

fn names(stack: &Stack) -> Vec<&str> {
    stack.branches.iter().map(|b| b.name.as_str()).collect()
}

fn run(engine: Option<SyncEngine>) {
    if let Some(mut engine) = engine {
        assert_eq!(engine.run().unwrap(), Progress::Done);
    }
}

fn stack_of(r: &TestRepo, base: &str, branches: &[&str]) -> Stack {
    r.stack(base, branches);
    let mut stack = Stack::new("Checkout", base).unwrap();
    for b in branches {
        stack.push(*b).unwrap();
    }
    save(r, &stack);
    stack
}

fn tips(r: &TestRepo, branches: &[&str]) -> Vec<String> {
    branches.iter().map(|b| r.rev(b)).collect()
}

fn slug() -> RepoSlug {
    RepoSlug::new("acme", "app")
}

/// Pushes the stack and opens its PRs, then saves the PR numbers.
fn publish(r: &TestRepo, forge: &MemoryForge, name: &str) {
    let mut stack = load(r, name);
    let report = finish(
        &git(r),
        forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(report.is_complete(), "{report:?}");
    save(r, &stack);
}

// 4.1, 4.2

#[test]
fn moving_from_main_to_a_release_branch_works_end_to_end() {
    let mut r = TestRepo::new();
    r.branch("release/2.4");
    r.checkout("main");
    for i in 0..14 {
        r.commit_file(&format!("main-{i}.txt"), "x\n", &format!("main work {i}"));
    }
    let stack = stack_of(&r, "main", &["s1", "s2", "s3"]);
    r.checkout("release/2.4");
    let hotfix = r.commit_file("hotfix.txt", "fix\n", "release hotfix");
    r.checkout("main");
    let forge = MemoryForge::new(r.add_origin());
    publish(&r, &forge, "Checkout");

    let preview = edit_base::prepare(&git(&r), &load(&r, "Checkout"), "release/2.4").unwrap();
    assert_eq!(preview.commits_left_behind, 14);
    assert_eq!(
        preview.edit.plan.steps,
        [
            MergeStep::new("release/2.4", "s1"),
            MergeStep::new("s1", "s2"),
            MergeStep::new("s2", "s3"),
        ]
    );
    run(edit_base::apply(&git(&r), preview).unwrap());

    for b in names(&stack) {
        assert!(r.is_ancestor(&hotfix, b), "{b} has the release fix");
    }
    assert_eq!(load(&r, "Checkout").base, "release/2.4");

    r.git(["push", "--quiet", "origin", "release/2.4"]);
    publish(&r, &forge, "Checkout");
    assert_eq!(forge.get("s1").base, "release/2.4", "bottom PR retargeted");
    assert_eq!(forge.get("s2").base, "s1");
}

// 4.3, 4.4

const DESIGN: [&str; 6] = [
    "checkout-schema",
    "checkout-api",
    "checkout-validation",
    "checkout-ui",
    "checkout-analytics",
    "checkout-flags",
];

fn design_stack(r: &TestRepo) -> Stack {
    let mut stack = stack_of(r, "main", &DESIGN);
    for (name, pr) in DESIGN.iter().zip([412, 413, 414, 415, 417, 418]) {
        stack.set_pr(name, Some(pr)).unwrap();
    }
    save(r, &stack);
    stack
}

#[test]
fn reorder_matches_the_changes_panel_in_the_designs() {
    let r = TestRepo::new();
    let stack = design_stack(&r);
    let order = [
        "checkout-schema",
        "checkout-api",
        "checkout-ui",
        "checkout-validation",
        "checkout-analytics",
        "checkout-flags",
    ];
    let preview = reorder::prepare(&git(&r), &stack, &order).unwrap();

    assert_eq!(preview.reparented.len(), 3, "3 branches get a new parent");
    assert_eq!(
        preview.merges(),
        [
            MergeStep::new("checkout-api", "checkout-ui"),
            MergeStep::new("checkout-ui", "checkout-validation"),
            MergeStep::new("checkout-validation", "checkout-analytics"),
        ]
    );
    assert_eq!(
        preview.base_changes(),
        [
            (415, "checkout-api".to_owned()),
            (414, "checkout-ui".to_owned()),
            (417, "checkout-validation".to_owned()),
        ]
    );
    assert_eq!(preview.held.len(), 1);
    assert_eq!(
        preview.held[0].message(),
        "checkout-ui already has the commits from checkout-validation. A merge can't take them out, so they stay in #415's diff until #414 lands."
    );

    let before = tips(&r, &DESIGN);
    run(reorder::apply(&git(&r), preview).unwrap());
    assert_eq!(names(&load(&r, "Checkout")), order);
    assert!(r.is_ancestor("checkout-ui", "checkout-validation"));
    assert!(r.is_ancestor("checkout-validation", "checkout-flags"));
    for (b, old) in DESIGN.iter().zip(&before) {
        assert!(r.is_ancestor(old, b), "{b} was not rewritten");
    }
}

#[test]
fn reorder_flags_every_branch_holding_commits_of_one_now_above_it() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["a", "b", "c"]);
    let preview = reorder::prepare(&git(&r), &stack, &["c", "b", "a"]).unwrap();
    let held: Vec<(&str, &str)> = preview
        .held
        .iter()
        .map(|h| (h.holder.as_str(), h.branch.as_str()))
        .collect();
    assert_eq!(held, [("c", "b"), ("c", "a"), ("b", "a")]);

    assert!(reorder::prepare(&git(&r), &stack, &["a", "b"]).is_err());
    assert!(reorder::prepare(&git(&r), &stack, &["a", "a", "b"]).is_err());
    let unchanged = reorder::prepare(&git(&r), &stack, &["a", "b", "c"]).unwrap();
    assert!(unchanged.reparented.is_empty() && unchanged.edit.plan.is_empty());
}

// 4.5

#[test]
fn removing_branch_2_of_6_works_end_to_end() {
    let mut r = TestRepo::new();
    let all = ["s1", "s2", "s3", "s4", "s5", "s6"];
    stack_of(&r, "main", &all);
    let forge = MemoryForge::new(r.add_origin());
    publish(&r, &forge, "Checkout");
    let stack = load(&r, "Checkout");
    r.checkout("s2");

    let preview = remove::prepare(&git(&r), &stack, "s2").unwrap();
    assert_eq!(preview.child.as_deref(), Some("s3"));
    assert_eq!(preview.commits_kept, 1);
    assert_eq!(
        preview.warning().as_deref(),
        Some("s3 keeps the 1 commit from s2. Add a revert commit to take the changes out.")
    );
    let pr = preview.pr.unwrap();
    let options = RemoveOptions {
        delete_branch: true,
        revert: false,
    };
    run(remove::apply(&git(&r), preview, options).unwrap());

    assert_eq!(names(&load(&r, "Checkout")), ["s1", "s3", "s4", "s5", "s6"]);
    assert!(
        r.try_git(["rev-parse", "--verify", "--quiet", "refs/heads/s2"])
            .stdout
            .is_empty()
    );
    assert_eq!(
        r.current_branch().as_deref(),
        Some("s1"),
        "moved off the deleted branch"
    );

    remove::close_pr(&forge, &slug(), pr).unwrap();
    publish(&r, &forge, "Checkout");
    assert_eq!(forge.get("s3").base, "s1");
    assert_eq!(
        forge
            .pulls
            .borrow()
            .iter()
            .find(|p| p.number == pr)
            .unwrap()
            .state,
        PrState::Closed
    );
}

// 4.6

#[test]
fn the_revert_option_takes_the_removed_changes_out_of_the_stack() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["s1", "s2", "s3", "s4"]);
    let preview = remove::prepare(&git(&r), &stack, "s2").unwrap();
    let options = RemoveOptions {
        delete_branch: false,
        revert: true,
    };
    run(remove::apply(&git(&r), preview, options).unwrap());

    for b in ["s3", "s4"] {
        let has = |path: &str| {
            r.try_git(["cat-file", "-e", &format!("{b}:{path}")])
                .status
                .success()
        };
        assert!(!has("s2.txt"), "{b} no longer has s2's change");
        assert!(has("s1.txt") && has("s3.txt"), "{b} keeps everything else");
    }
    assert_eq!(
        r.git(["log", "-1", "--format=%s", "s3"]),
        "Revert the changes from s2"
    );
    assert!(r.rev("s2").len() == 40, "s2 kept locally");
}

// 4.7

#[test]
fn a_stack_can_be_built_without_leaving_the_app() {
    let r = TestRepo::new();
    r.branch("hotfix");
    r.checkout("hotfix");
    r.commit_file("hotfix.txt", "fix\n", "hotfix");
    r.checkout("main");

    let stack = create::new_stack(&git(&r), "Payments", "main").unwrap();
    assert!(
        create::new_stack(&git(&r), "Payments", "main").is_err(),
        "names are unique"
    );

    let stack = create::add_new_branch(&git(&r), &stack, "pay-api").unwrap();
    assert_eq!(r.current_branch().as_deref(), Some("pay-api"));
    r.commit_file("api.txt", "api\n", "api");
    let stack = create::add_new_branch(&git(&r), &stack, "pay-ui").unwrap();
    r.commit_file("ui.txt", "ui\n", "ui");
    assert!(
        r.is_ancestor("pay-api", "pay-ui"),
        "new branches start from the top"
    );

    let edit = create::insert_existing(&git(&r), &stack, "hotfix", 1).unwrap();
    assert_eq!(
        edit.plan.steps,
        [
            MergeStep::new("pay-api", "hotfix"),
            MergeStep::new("hotfix", "pay-ui")
        ]
    );
    run(create::apply_insert(&git(&r), edit).unwrap());
    assert_eq!(
        names(&load(&r, "Payments")),
        ["pay-api", "hotfix", "pay-ui"]
    );
    assert!(r.is_ancestor("hotfix", "pay-ui"));
}

// 4.8

#[test]
fn undo_puts_back_branches_and_stack_after_a_finished_edit() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["a", "b", "c"]);
    let before = tips(&r, &["a", "b", "c"]);
    let preview = reorder::prepare(&git(&r), &stack, &["b", "a", "c"]).unwrap();
    run(reorder::apply(&git(&r), preview).unwrap());
    assert_ne!(tips(&r, &["a", "b", "c"]), before);

    undo::undo(&git(&r), "Checkout").unwrap();
    assert_eq!(tips(&r, &["a", "b", "c"]), before);
    assert_eq!(load(&r, "Checkout"), stack);
    assert!(undo::record(&store(&r), "Checkout").unwrap().is_none());
    assert!(
        undo::undo(&git(&r), "Checkout").is_err(),
        "nothing left to undo"
    );
}

#[test]
fn undo_brings_back_a_deleted_branch_and_drops_a_revert() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["s1", "s2", "s3"]);
    let before = tips(&r, &["s1", "s2", "s3"]);
    let preview = remove::prepare(&git(&r), &stack, "s2").unwrap();
    let options = RemoveOptions {
        delete_branch: true,
        revert: true,
    };
    run(remove::apply(&git(&r), preview, options).unwrap());

    undo::undo(&git(&r), "Checkout").unwrap();
    assert_eq!(tips(&r, &["s1", "s2", "s3"]), before);
    assert_eq!(load(&r, "Checkout"), stack);
}

#[test]
fn undo_abandons_merges_paused_on_a_conflict() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["s1", "s2", "s3"]);
    r.conflict("s1", "s3", "shared.txt");
    r.checkout("main");
    let before = tips(&r, &["s1", "s2", "s3"]);

    let preview = reorder::prepare(&git(&r), &stack, &["s2", "s1", "s3"]).unwrap();
    let mut engine = reorder::apply(&git(&r), preview).unwrap().unwrap();
    assert!(matches!(engine.run().unwrap(), Progress::Conflicts { .. }));
    drop(engine);

    undo::undo(&git(&r), "Checkout").unwrap();
    assert_eq!(tips(&r, &["s1", "s2", "s3"]), before);
    assert!(!r.merge_in_progress());
    assert_eq!(load(&r, "Checkout"), stack);
    assert_eq!(r.current_branch().as_deref(), Some("main"));
}

#[test]
fn undo_of_a_new_branch_deletes_it() {
    let r = TestRepo::new();
    let stack = stack_of(&r, "main", &["s1"]);
    create::add_new_branch(&git(&r), &stack, "s2").unwrap();
    undo::undo(&git(&r), "Checkout").unwrap();
    assert!(
        r.try_git(["rev-parse", "--verify", "--quiet", "refs/heads/s2"])
            .stdout
            .is_empty()
    );
    assert_eq!(load(&r, "Checkout"), stack);
}

// 4.9

#[test]
fn the_stack_keeps_working_after_its_first_pr_merges() {
    let mut r = TestRepo::new();
    stack_of(&r, "main", &["s1", "s2", "s3"]);
    let forge = MemoryForge::new(r.add_origin());
    publish(&r, &forge, "Checkout");

    // s1's PR merges on GitHub; local main doesn't have it yet.
    r.checkout("main");
    r.git(["merge", "--quiet", "--no-ff", "--no-edit", "s1"]);
    r.git(["push", "--quiet", "origin", "main"]);
    let merged = r.rev("main");
    r.git(["reset", "--quiet", "--hard", "HEAD~1"]);
    let s1 = forge.get("s1");
    forge
        .pulls
        .borrow_mut()
        .iter_mut()
        .find(|p| p.number == s1.number)
        .unwrap()
        .state = PrState::Merged;

    let stack = load(&r, "Checkout");
    let pull = forge
        .pulls
        .borrow()
        .iter()
        .find(|p| p.number == s1.number)
        .cloned();
    assert!(land::bottom_landed(&git(&r), &stack, "origin", pull.as_ref()).unwrap());
    let preview = land::prepare(&git(&r), &stack, "origin").unwrap();
    assert_eq!(preview.landed, "s1");
    assert_eq!(
        preview.edit.plan.steps[0],
        MergeStep::new("refs/remotes/origin/main", "s2")
    );
    run(land::apply(&git(&r), preview).unwrap());

    assert_eq!(names(&load(&r, "Checkout")), ["s2", "s3"]);
    assert!(r.is_ancestor(&merged, "s3"), "the merged base flows up");
    assert!(land::bottom_landed(&git(&r), &load(&r, "Checkout"), "origin", None).is_ok());

    publish(&r, &forge, "Checkout");
    assert_eq!(forge.get("s2").base, "main", "next PR retargeted");
}
