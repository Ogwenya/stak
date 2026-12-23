use std::{
    collections::BTreeSet,
    path::Path,
    sync::mpsc::{Receiver, channel},
};

use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::{
    event::CoreEvent,
    sync::{ConflictFile, Phase, Plan, Progress, StartPoint, StepOutcome, SyncEngine},
};

use super::{
    Hit, Hits, Ui, chrome, fill, frame, header, key_button,
    key_hints::{self, Bound},
    plural, put,
    status_bar::{self, Toast},
    truncate, wrap,
};
use crate::{action::Action, config::Mode, model::short_names};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Running,
    /// Paused on conflicts.
    Conflicts,
    /// Every conflict is fixed; the commit prompt is next.
    ReadyToCommit,
    Done,
    Aborted,
    /// Git or stak refused something. The sync is saved and can go on later.
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Command,
    Output,
    Conflict,
    Note,
    Good,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncFocus {
    #[default]
    Files,
    Output,
}

/// A sync in progress: its steps, the conflicted files and git's output.
pub struct SyncUi {
    pub engine: Option<SyncEngine>,
    events: Option<Receiver<CoreEvent>>,
    pub stack: String,
    pub plan: Plan,
    /// How each step went, once it's done.
    pub outcomes: Vec<Option<StepOutcome>>,
    /// Steps that stopped on conflicts.
    pub conflicted: BTreeSet<usize>,
    pub current: usize,
    pub stage: Stage,
    pub files: Vec<ConflictFile>,
    pub file: usize,
    /// The first conflict in the selected file: (line number, lines).
    pub preview: Option<(usize, Vec<String>)>,
    pub log: Vec<(LogKind, String)>,
    pub focus: SyncFocus,
    /// Lines scrolled up from the end of the output.
    pub scroll: usize,
    /// The branch the sync goes back to.
    pub home: String,
    pending: Option<(String, String)>,
}

impl SyncUi {
    /// Shows `engine`'s sync, as saved: new or resumed.
    pub fn new(engine: SyncEngine) -> Self {
        let (tx, rx) = channel();
        let engine = engine.with_events(tx);
        let state = engine.state();
        let mut outcomes: Vec<Option<StepOutcome>> = vec![None; state.plan.steps.len()];
        for (slot, outcome) in outcomes.iter_mut().zip(&state.outcomes) {
            *slot = Some(outcome.clone());
        }
        let stage = match state.phase {
            Phase::Running => Stage::Running,
            Phase::Conflicted => Stage::Conflicts,
            Phase::ReadyToCommit => Stage::ReadyToCommit,
        };
        let mut conflicted = BTreeSet::new();
        if stage != Stage::Running {
            conflicted.insert(state.current);
        }
        let home = match &state.start {
            StartPoint::Branch(b) => b.clone(),
            StartPoint::Detached(c) => c.chars().take(7).collect(),
        };
        Self {
            stack: state.plan.stack.clone(),
            plan: state.plan.clone(),
            current: state.current,
            outcomes,
            conflicted,
            stage,
            files: Vec::new(),
            file: 0,
            preview: None,
            log: Vec::new(),
            focus: SyncFocus::Files,
            scroll: 0,
            home,
            pending: None,
            engine: Some(engine),
            events: Some(rx),
        }
    }

    /// A sync to draw without an engine. For tests.
    #[cfg(test)]
    pub fn detached(plan: Plan, home: &str) -> Self {
        Self {
            stack: plan.stack.clone(),
            outcomes: vec![None; plan.steps.len()],
            plan,
            conflicted: BTreeSet::new(),
            current: 0,
            stage: Stage::Running,
            files: Vec::new(),
            file: 0,
            preview: None,
            log: Vec::new(),
            focus: SyncFocus::Files,
            scroll: 0,
            home: home.to_owned(),
            pending: None,
            engine: None,
            events: None,
        }
    }

    /// Takes in what the engine reported.
    pub fn drain(&mut self) {
        let Some(rx) = &self.events else {
            return;
        };
        let events: Vec<CoreEvent> = rx.try_iter().collect();
        for event in events {
            self.on_event(event);
        }
    }

    fn on_event(&mut self, event: CoreEvent) {
        match event {
            CoreEvent::StepStarted { index, step, .. } => {
                self.current = index;
                self.pending = Some((step.into.clone(), step.from.clone()));
            }
            CoreEvent::GitOutput(line) => {
                self.flush_commands();
                let kind = if line.starts_with("CONFLICT") {
                    LogKind::Conflict
                } else {
                    LogKind::Output
                };
                self.log.push((kind, line));
            }
            CoreEvent::StepFinished { index, outcome } => {
                if let (Some((into, from)), StepOutcome::NothingToDo) = (&self.pending, &outcome) {
                    self.log.push((
                        LogKind::Note,
                        format!("{into} already has everything from {from}"),
                    ));
                }
                self.pending = None;
                if let Some(slot) = self.outcomes.get_mut(index) {
                    *slot = Some(outcome);
                }
                self.current = index + 1;
            }
            CoreEvent::Conflicts { files } => {
                self.files = files;
                self.conflicted.insert(self.current);
                self.log.push((
                    LogKind::Note,
                    "— sync paused, waiting for conflicts to be resolved".to_owned(),
                ));
            }
            CoreEvent::ReadyToCommit => {
                self.log.push((
                    LogKind::Note,
                    "— no conflict markers left; staged the fixed files".to_owned(),
                ));
            }
            CoreEvent::Done => {
                self.log
                    .push((LogKind::Good, format!("— sync done, back on {}", self.home)));
            }
            CoreEvent::Aborted => {
                self.log.push((
                    LogKind::Note,
                    "— sync aborted, every branch is back where it was".to_owned(),
                ));
            }
        }
        self.scroll = 0;
    }

    fn flush_commands(&mut self) {
        if let Some((into, from)) = self.pending.take() {
            self.log
                .push((LogKind::Command, format!("$ git checkout {into}")));
            self.log
                .push((LogKind::Command, format!("$ git merge --no-ff {from}")));
        }
    }

    /// Takes in where the engine got to.
    pub fn apply(&mut self, progress: &Progress) {
        self.drain();
        match progress {
            Progress::Done => {
                self.stage = Stage::Done;
                self.current = self.plan.steps.len();
            }
            Progress::Conflicts { files, .. } => {
                self.stage = Stage::Conflicts;
                self.files = files.clone();
                self.conflicted.insert(self.current);
            }
            Progress::ReadyToCommit(_) => self.stage = Stage::ReadyToCommit,
        }
        self.file = self.file.min(self.files.len().saturating_sub(1));
    }

    pub fn fail(&mut self, error: String) {
        self.drain();
        self.log.push((LogKind::Conflict, error.clone()));
        self.stage = Stage::Failed(error);
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.stage, Stage::Done | Stage::Aborted)
    }

    pub fn resolved(&self) -> usize {
        self.files.iter().filter(|f| f.is_resolved()).count()
    }

    /// Re-reads the selected file's first conflict for the preview.
    pub fn refresh_preview(&mut self, root: &Path) {
        self.preview = self
            .files
            .get(self.file)
            .and_then(|f| std::fs::read_to_string(root.join(&f.path)).ok())
            .and_then(|text| first_conflict(&text));
    }

    /// The line the selected file's first conflict starts on.
    pub fn conflict_line(&self) -> Option<usize> {
        self.preview.as_ref().map(|(line, _)| *line)
    }
}

/// The first "<<<<<<<" … ">>>>>>>" block: (1-based line, its lines).
pub fn first_conflict(text: &str) -> Option<(usize, Vec<String>)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.starts_with("<<<<<<<"))?;
    let end = lines[start..]
        .iter()
        .position(|l| l.starts_with(">>>>>>>"))
        .map_or(lines.len() - 1, |i| start + i);
    Some((
        start + 1,
        lines[start..=end].iter().map(|l| (*l).to_owned()).collect(),
    ))
}

pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    repo_name: &str,
    sync: &SyncUi,
    toast: Option<&Toast>,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let (head, body, status, keys) = chrome(area);
    let step = sync.plan.steps.get(sync.current);
    let on = match (&sync.stage, step) {
        (Stage::Done | Stage::Aborted, _) | (_, None) => format!("on {}", sync.home),
        (_, Some(step)) => format!("on {}", step.into),
    };
    let (badge, badge_style) = match sync.stage {
        Stage::Conflicts | Stage::ReadyToCommit => (" MERGING ", t.filled(t.warn)),
        Stage::Done => (" DONE ", t.filled(t.ok)),
        Stage::Aborted => (" ABORTED ", t.filled(t.warn)),
        Stage::Failed(_) => (" STOPPED ", t.filled(t.err)),
        Stage::Running => (" SYNCING ", t.filled(t.accent)),
    };
    header::render(
        buf,
        head,
        ui,
        &[
            (repo_name, t.strong()),
            (&sync.stack, t.text()),
            (&on, t.dim()),
        ],
        &[(badge, badge_style)],
    );

    // The design gives git output 15 of 37 lines; on short terminals the
    // conflicts get the room first.
    let output_h = if body.height >= 37 {
        15
    } else {
        body.height.saturating_sub(19).max(6)
    };
    let top_h = body.height.saturating_sub(output_h).max(body.height.min(8));
    let steps_w = if body.width >= 130 { 40 } else { 32 }.min(body.width / 2);
    let steps = Rect::new(body.x, body.y, steps_w, top_h);
    let pane = Rect::new(body.x + steps_w, body.y, body.width - steps_w, top_h);
    let output = Rect::new(body.x, body.y + top_h, body.width, body.height - top_h);
    render_steps(buf, steps, ui, sync);
    render_pane(buf, pane, ui, sync, hits);
    render_output(buf, output, ui, sync);

    // Status line and keys.
    match (&sync.stage, step) {
        (Stage::Conflicts | Stage::ReadyToCommit, Some(step)) => {
            let left = sync.files.len() - sync.resolved();
            let what = format!(" {} → {}", step.from, step.into);
            let note = format!(
                "  ·  {}  ·  nothing pushed yet",
                plural(left, "file with conflicts", "files with conflicts")
            );
            status_bar::render(
                buf,
                status,
                ui,
                t.warn_bar(),
                &[
                    ("MERGING", t.warn_bold()),
                    (&what, t.text()),
                    (&note, t.warn()),
                ],
                &[],
                toast,
                None,
            );
            key_hints::render(
                buf,
                keys,
                ui,
                Mode::Sync,
                &[
                    Bound(&[Action::OpenEditor], "editor"),
                    Bound(&[Action::CheckAgain], "check again"),
                    Bound(&[Action::Select], "continue"),
                    Bound(&[Action::Abort], "abort"),
                    Bound(&[Action::Up, Action::Down], "file"),
                    Bound(&[Action::NextPane], "pane"),
                    Bound(&[Action::Quit], "quit"),
                ],
            );
        }
        (Stage::Done, _) => {
            let note = format!(
                " · {} · nothing pushed yet",
                plural(merged_count(sync), "merge", "merges")
            );
            status_bar::render(
                buf,
                status,
                ui,
                t.bar(),
                &[("SYNC DONE", t.ok_bold()), (&note, t.dim())],
                &[],
                toast,
                None,
            );
            key_hints::render(
                buf,
                keys,
                ui,
                Mode::Sync,
                &[
                    Bound(&[Action::Push], "push & update PRs"),
                    Bound(&[Action::Back], "back to the stack"),
                    Bound(&[Action::Quit], "quit"),
                ],
            );
        }
        _ => {
            let label = match &sync.stage {
                Stage::Aborted => ("SYNC ABORTED", t.warn_bold()),
                Stage::Failed(_) => ("SYNC STOPPED", t.err_bold()),
                _ => ("SYNCING", t.accent_bold()),
            };
            status_bar::render(buf, status, ui, t.bar(), &[label], &[], toast, None);
            key_hints::render(
                buf,
                keys,
                ui,
                Mode::Sync,
                &[
                    Bound(&[Action::Back], "back to the stack"),
                    Bound(&[Action::Abort], "abort"),
                    Bound(&[Action::Quit], "quit"),
                ],
            );
        }
    }
}

fn merged_count(sync: &SyncUi) -> usize {
    sync.outcomes
        .iter()
        .filter(|o| !matches!(o, None | Some(StepOutcome::NothingToDo)))
        .count()
}

fn render_steps(buf: &mut Buffer, area: Rect, ui: &Ui, sync: &SyncUi) {
    let t = ui.theme;
    let total = sync.plan.steps.len();
    let done = sync.outcomes.iter().filter(|o| o.is_some()).count();
    let title = if sync.stage == Stage::Done {
        "Sync · done".to_owned()
    } else {
        format!("Sync · step {} of {total}", (sync.current + 1).min(total))
    };
    let inner = frame(buf, area, t.border(), Some((&title, t.strong())));
    if inner.height < 4 {
        return;
    }
    let bar_w = usize::from(inner.width.saturating_sub(2));
    let filled = (bar_w * done).checked_div(total).unwrap_or(bar_w);
    let x = put(buf, inner, 1, 1, &"━".repeat(filled), t.accent());
    put(buf, inner, x, 1, &"─".repeat(bar_w - filled), t.border());
    put(
        buf,
        inner,
        1,
        2,
        &format!("{done} of {} done", plural(total, "merge", "merges")),
        t.dim(),
    );

    // Every step merges into a stack branch.
    let names = short_names(sync.plan.steps.iter().map(|s| s.into.as_str()));
    let text_w = usize::from(inner.width.saturating_sub(4));
    // Three lines a step; scroll to keep the current one in view.
    let room = usize::from(inner.height.saturating_sub(4)) / 3;
    let first = sync.current.saturating_sub(room.saturating_sub(2));
    let mut y = 4;
    for (i, step) in sync.plan.steps.iter().enumerate().skip(first) {
        if y + 2 > inner.height {
            break;
        }
        let name = format!(
            "{} → {}",
            names.short(step.from.trim_start_matches("refs/remotes/")),
            names.short(&step.into)
        );
        let name = truncate(&name, text_w);
        match &sync.outcomes[i] {
            Some(outcome) => {
                let short = |c: &str| c.chars().take(7).collect::<String>();
                let detail = match outcome {
                    StepOutcome::Merged { commit } if sync.conflicted.contains(&i) => {
                        format!("resolved · {}", short(commit))
                    }
                    StepOutcome::Merged { commit } => format!("clean merge · {}", short(commit)),
                    StepOutcome::CommittedByUser { commit } => {
                        format!("you committed · {}", short(commit))
                    }
                    StepOutcome::NothingToDo => "nothing to merge".to_owned(),
                };
                put(buf, inner, 1, y, "✓", t.ok());
                put(buf, inner, 3, y, &name, t.text());
                put(buf, inner, 3, y + 1, &truncate(&detail, text_w), t.dim());
            }
            None if i == sync.current && sync.stage != Stage::Aborted => {
                fill(buf, inner, 0, y, inner.width, 2, t.selected());
                let all_fixed = !sync.files.is_empty() && sync.resolved() == sync.files.len();
                let (icon, detail, style) = match &sync.stage {
                    Stage::Conflicts if all_fixed => {
                        ("▲", "fixed · continue to commit".to_owned(), t.accent())
                    }
                    Stage::Conflicts => (
                        "▲",
                        format!(
                            "conflicts in {}",
                            plural(sync.files.len() - sync.resolved(), "file", "files")
                        ),
                        t.warn(),
                    ),
                    Stage::ReadyToCommit => {
                        ("▲", "fixed · waiting for the commit".to_owned(), t.accent())
                    }
                    Stage::Failed(_) => ("✗", "stopped".to_owned(), t.err()),
                    _ => ("◐", "merging…".to_owned(), t.accent()),
                };
                let bar = if matches!(sync.stage, Stage::Failed(_)) {
                    t.err_bold()
                } else {
                    t.warn_bold()
                };
                put(buf, inner, 0, y, "▌", bar);
                put(buf, inner, 0, y + 1, "▌", bar);
                put(
                    buf,
                    inner,
                    1,
                    y,
                    icon,
                    style.add_modifier(ratatui::style::Modifier::BOLD),
                );
                put(buf, inner, 3, y, &name, t.strong());
                put(buf, inner, 3, y + 1, &truncate(&detail, text_w), style);
            }
            None => {
                put(buf, inner, 1, y, "○", t.dim());
                put(buf, inner, 3, y, &name, t.dim());
                put(buf, inner, 3, y + 1, "waiting", t.dim());
            }
        }
        y += 3;
    }
    if y + 2 <= inner.height {
        let push = ui.key(Mode::Sync, Action::Push);
        put(buf, inner, 1, y, "↑", t.dim());
        put(buf, inner, 3, y, "push to GitHub", t.dim());
        put(
            buf,
            inner,
            3,
            y + 1,
            &format!("when you press {push}"),
            t.dim(),
        );
    }
}

fn render_pane(buf: &mut Buffer, area: Rect, ui: &Ui, sync: &SyncUi, hits: &mut Hits) {
    let t = ui.theme;
    let step = sync.plan.steps.get(sync.current);
    match (&sync.stage, step) {
        (Stage::Conflicts | Stage::ReadyToCommit, Some(step)) => {
            render_conflicts(
                buf,
                area,
                ui,
                sync,
                step.from.as_str(),
                step.into.as_str(),
                hits,
            );
        }
        (Stage::Done, _) => {
            let inner = frame(buf, area, t.ok(), Some(("Sync complete", t.ok_bold())));
            let merged = merged_count(sync);
            let lines: Vec<(String, _)> = vec![
                (
                    format!(
                        "✓ {} done; every branch in {} has the changes below it.",
                        plural(merged, "merge", "merges"),
                        sync.stack
                    ),
                    t.ok(),
                ),
                (format!("Back on {}.", sync.home), t.dim()),
                (String::new(), t.dim()),
                ("Nothing is pushed yet. Pushing updates each branch's PR; no force-push is needed.".to_owned(), t.text()),
            ];
            let mut y = 1;
            for (line, style) in lines {
                for part in wrap(&line, usize::from(inner.width.saturating_sub(4))) {
                    put(buf, inner, 2, y, &part, style);
                    y += 1;
                }
            }
            let by = inner.height.saturating_sub(3);
            let x = key_button(
                buf,
                inner,
                2,
                by,
                t,
                &ui.key(Mode::Sync, Action::Push),
                "push & update PRs",
                t.text(),
            );
            hits.add(
                Rect::new(inner.x + 2, inner.y + by, x - 2, 1),
                Hit::Button(Action::Push),
            );
            let x2 = key_button(
                buf,
                inner,
                x + 3,
                by,
                t,
                &ui.key(Mode::Sync, Action::Back),
                "back to the stack",
                t.text(),
            );
            hits.add(
                Rect::new(inner.x + x + 3, inner.y + by, x2 - x - 3, 1),
                Hit::Button(Action::Back),
            );
        }
        (Stage::Aborted, _) => {
            let inner = frame(buf, area, t.warn(), Some(("Sync aborted", t.warn_bold())));
            put(
                buf,
                inner,
                2,
                1,
                "Every branch is back where it was before the sync.",
                t.text(),
            );
            put(
                buf,
                inner,
                2,
                2,
                &format!("Back on {}.", sync.home),
                t.dim(),
            );
            let by = inner.height.saturating_sub(3);
            key_button(
                buf,
                inner,
                2,
                by,
                t,
                &ui.key(Mode::Sync, Action::Back),
                "back to the stack",
                t.text(),
            );
        }
        (Stage::Failed(error), _) => {
            let inner = frame(buf, area, t.err(), Some(("The sync stopped", t.err_bold())));
            let mut y = 1;
            for line in wrap(error, usize::from(inner.width.saturating_sub(4))) {
                put(buf, inner, 2, y, &line, t.err());
                y += 1;
            }
            y += 1;
            put(
                buf,
                inner,
                2,
                y,
                "The sync is saved. Fix the problem and continue, or abort to put every branch back.",
                t.dim(),
            );
            let by = inner.height.saturating_sub(3);
            let x = key_button(
                buf,
                inner,
                2,
                by,
                t,
                &ui.key(Mode::Sync, Action::Select),
                "try again",
                t.text(),
            );
            key_button(
                buf,
                inner,
                x + 3,
                by,
                t,
                &ui.key(Mode::Sync, Action::Abort),
                "abort sync",
                t.err(),
            );
        }
        _ => {
            let inner = frame(buf, area, t.border(), Some(("Merging", t.strong())));
            put(
                buf,
                inner,
                2,
                1,
                "Merging each branch into the one above…",
                t.dim(),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_conflicts(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    sync: &SyncUi,
    from: &str,
    into: &str,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let all_fixed = sync.files.iter().all(ConflictFile::is_resolved);
    let (border, title, title_style) = if all_fixed {
        (t.accent(), "All conflicts resolved", t.ok_bold())
    } else {
        (
            t.warn(),
            "Fix the conflicts before continuing",
            t.warn_bold(),
        )
    };
    let inner = frame(buf, area, border, Some((title, title_style)));
    if inner.height < 8 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(4));
    let from_name = from.trim_start_matches("refs/remotes/");
    put(
        buf,
        inner,
        2,
        1,
        &truncate(
            &format!("Merging {from_name} into {into} changed the same lines on both sides."),
            w,
        ),
        t.text(),
    );
    put(
        buf,
        inner,
        2,
        2,
        &truncate(
            "Resolve the markers in your editor and save. Staging and committing are optional; you'll be asked.",
            w,
        ),
        t.dim(),
    );

    let state_x = inner.width.saturating_sub(24).clamp(30, 44);
    put(buf, inner, 4, 4, "FILE", t.dim());
    put(
        buf,
        inner,
        state_x,
        4,
        &format!(
            "STATE  · {} of {} resolved",
            sync.resolved(),
            sync.files.len()
        ),
        t.dim(),
    );
    let buttons_y = inner.height - 3;
    let files_end = (5 + sync.files.len() as u16).min(buttons_y.saturating_sub(2));
    let file_room = usize::from(files_end - 5);
    let first = sync.file.saturating_sub(file_room.saturating_sub(1));
    let path_w = usize::from(state_x.saturating_sub(6));
    for (row, (i, file)) in sync
        .files
        .iter()
        .enumerate()
        .skip(first)
        .take(file_room)
        .enumerate()
    {
        let y = 5 + row as u16;
        let selected = i == sync.file;
        if selected {
            fill(buf, inner, 0, y, inner.width, 1, t.selected());
            put(buf, inner, 0, y, "▌", t.accent_bold());
        }
        let (icon, icon_style, state, state_style) = if file.is_resolved() {
            ("✓", t.ok(), "resolved".to_owned(), t.ok())
        } else if file.deleted {
            (
                "✗",
                t.err_bold(),
                "deleted on one side".to_owned(),
                t.warn(),
            )
        } else {
            (
                "✗",
                t.err_bold(),
                format!(
                    "{} left",
                    plural(file.markers_left, "conflict marker", "conflict markers")
                ),
                t.err(),
            )
        };
        put(buf, inner, 2, y, icon, icon_style);
        put(
            buf,
            inner,
            4,
            y,
            &truncate(&file.path, path_w),
            if selected { t.strong() } else { t.text() },
        );
        put(buf, inner, state_x, y, &state, state_style);
        hits.add(
            Rect::new(inner.x, inner.y + y, inner.width, 1),
            Hit::File(i),
        );
    }

    // The selected file's first conflict.
    let mut y = files_end + 1;
    if let (Some(file), Some((line, lines))) = (sync.files.get(sync.file), &sync.preview) {
        if y + 1 < buttons_y {
            put(buf, inner, 4, y, &format!("{}:{line}", file.path), t.dim());
            y += 1;
        }
        for text in lines {
            if y + 1 >= buttons_y {
                break;
            }
            let shown = truncate(text, w.saturating_sub(4));
            if text.starts_with("<<<<<<<") {
                put(buf, inner, 4, y, &format!("{shown} (yours)"), t.err());
            } else if text.starts_with(">>>>>>>") {
                put(buf, inner, 4, y, &format!("{shown} (incoming)"), t.accent());
            } else if text.starts_with("=======") || text.starts_with("|||||||") {
                put(buf, inner, 4, y, &shown, t.dim());
            } else {
                put(buf, inner, 6, y, &shown, t.text());
            }
            y += 1;
        }
    } else if let Some(file) = sync.files.get(sync.file) {
        if file.is_resolved() && y + 1 < buttons_y {
            put(
                buf,
                inner,
                4,
                y,
                "No conflict markers left in this file.",
                t.dim(),
            );
        } else if file.deleted && y + 1 < buttons_y {
            put(
                buf,
                inner,
                4,
                y,
                "Changed on one side and deleted on the other. Keep or delete it, then check again.",
                t.dim(),
            );
        }
    }

    // Buttons, with short labels when the full ones don't fit.
    let by = buttons_y;
    let mut x = 2;
    let roomy = inner.width >= 100;
    for (action, label, short, style) in [
        (Action::OpenEditor, "open in editor", "editor", t.text()),
        (Action::CheckAgain, "check again", "check", t.text()),
        (Action::Abort, "abort sync", "abort", t.err()),
    ] {
        let label = if roomy { label } else { short };
        let end = key_button(
            buf,
            inner,
            x,
            by,
            t,
            &ui.key(Mode::Sync, action),
            label,
            style,
        );
        hits.add(
            Rect::new(inner.x + x, inner.y + by, end - x, 1),
            Hit::Button(action),
        );
        x = end + if roomy { 3 } else { 2 };
    }
    let cont = format!(" {} continue ", ui.key(Mode::Sync, Action::Select));
    let cont_w = super::width(&cont) as u16;
    let cx = inner.width.saturating_sub(cont_w + 2);
    if all_fixed {
        put(buf, inner, cx, by, &cont, t.filled(t.accent));
    } else {
        let note = "resolve every file first";
        let nx = cx.saturating_sub(super::width(note) as u16 + 2);
        if nx > x {
            put(buf, inner, nx, by, note, t.dim());
        }
        put(buf, inner, cx, by, &cont, t.disabled());
    }
    hits.add(
        Rect::new(inner.x + cx, inner.y + by, cont_w, 1),
        Hit::Button(Action::Select),
    );
}

fn render_output(buf: &mut Buffer, area: Rect, ui: &Ui, sync: &SyncUi) {
    let t = ui.theme;
    let focused = sync.focus == SyncFocus::Output;
    let inner = frame(
        buf,
        area,
        if focused { t.accent() } else { t.border() },
        Some((
            "git output",
            if focused { t.accent_bold() } else { t.dim() },
        )),
    );
    if inner.height < 2 {
        return;
    }
    let room = usize::from(inner.height - 1);
    let end = sync.log.len().saturating_sub(sync.scroll);
    let start = end.saturating_sub(room);
    let w = usize::from(inner.width.saturating_sub(3));
    for (row, (kind, line)) in sync.log[start..end].iter().enumerate() {
        let style = match kind {
            LogKind::Command => t.dim(),
            LogKind::Output => t.text(),
            LogKind::Conflict => t.err(),
            LogKind::Note => t.warn(),
            LogKind::Good => t.ok(),
        };
        put(buf, inner, 1, 1 + row as u16, &truncate(line, w), style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_conflict() {
        let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nb\n";
        let (line, lines) = first_conflict(text).unwrap();
        assert_eq!(line, 2);
        assert_eq!(
            lines,
            ["<<<<<<< HEAD", "ours", "=======", "theirs", ">>>>>>> other"]
        );
        assert_eq!(first_conflict("clean\n"), None);
    }
}
