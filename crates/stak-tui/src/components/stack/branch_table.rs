use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::{Focus, StackUi};
use crate::{
    action::Action,
    components::{Hit, Hits, Ui, fill, frame, key_button, plural, put, put_spans, truncate},
    config::Mode,
    model::StackData,
};
use stak_core::stack::{BranchState, MissingFix, RemoteState};

/// The rail glyph for branch `index`.
pub fn glyph(ui: &Ui, stack: &StackData, index: usize) -> (&'static str, Style) {
    let t = ui.theme;
    let Some(status) = stack.status() else {
        return ("?", t.dim());
    };
    let Some(branch) = status.branches.get(index) else {
        return ("?", t.dim());
    };
    if status.changed_branch().map(|(name, _)| name) == Some(branch.name.as_str()) {
        return ("●", t.accent_bold());
    }
    match branch.state {
        BranchState::InSync => ("●", t.ok()),
        BranchState::BehindParent { .. } | BranchState::WaitsOn { .. } => ("○", t.warn()),
        BranchState::Missing { .. } | BranchState::ParentMissing => ("✗", t.err_bold()),
    }
}

/// The STATUS column for branch `index`.
pub fn status_text(ui: &Ui, stack: &StackData, index: usize) -> (String, Style) {
    let t = ui.theme;
    let Some(status) = stack.status() else {
        return (String::new(), t.dim());
    };
    let Some(branch) = status.branches.get(index) else {
        return (String::new(), t.dim());
    };
    if let Some((name, commits)) = status.changed_branch() {
        if name == branch.name {
            return (
                format!(
                    "+{commits} new {}",
                    if commits == 1 { "commit" } else { "commits" }
                ),
                t.accent(),
            );
        }
    }
    let fix = ui.key(Mode::Stack, Action::FixMissing);
    match &branch.state {
        BranchState::InSync => ("✓ in sync".to_owned(), t.ok()),
        BranchState::BehindParent { commits } => {
            (format!("{commits} behind parent"), t.warn_bold())
        }
        BranchState::WaitsOn { branch: below } => {
            let label = match stack.pr_number(below) {
                Some(n) => format!("#{n}"),
                None => below.clone(),
            };
            (format!("waits on {label}"), t.warn())
        }
        BranchState::Missing { fix: how } => {
            let text = match how {
                MissingFix::Renamed { to } => format!("renamed to {to} · {fix} follow"),
                MissingFix::Recreate { .. } => format!("deleted · {fix} restore"),
                MissingFix::RemoveFromStack => format!("deleted · {fix} remove"),
            };
            (text, t.err())
        }
        BranchState::ParentMissing => ("nothing below exists".to_owned(), t.err()),
    }
}

/// How the base compares with origin.
pub fn remote_text(remote: RemoteState) -> String {
    match remote {
        RemoteState::LocalOnly => "not on origin".to_owned(),
        RemoteState::UpToDate => "up to date with origin".to_owned(),
        RemoteState::Ahead { commits } => format!("{commits} ahead of origin"),
        RemoteState::Behind { commits } => format!("{commits} behind origin"),
        RemoteState::Diverged { ahead, behind } => {
            format!("diverged from origin (↑{ahead} ↓{behind})")
        }
    }
}

/// The stack pane: banner, graph rail and branch table, base at the bottom.
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    stack: &StackData,
    state: &StackUi,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let focused = state.focus == Focus::Table;
    let title = format!(
        "{} · base {} · merge-up",
        stack.stack.name, stack.stack.base
    );
    let inner = frame(
        buf,
        area,
        if focused { t.accent() } else { t.border() },
        Some((&title, if focused { t.accent_bold() } else { t.text() })),
    );
    if inner.height < 6 || inner.width < 20 {
        return;
    }
    let w = inner.width;

    banner(buf, inner, ui, stack);

    // Columns, from the right edge in.
    // The design's columns at 80 wide; a narrower status column below that.
    let status_x = if w >= 78 {
        w - 27
    } else {
        w.saturating_sub(18).max(24)
    };
    let commits_x = status_x - 10;
    let pr_x = commits_x - 8;
    let name_w = usize::from(pr_x.saturating_sub(7));
    put(buf, inner, 4, 3, "#", t.dim());
    put(buf, inner, 6, 3, "BRANCH", t.dim());
    put(buf, inner, pr_x, 3, "PR", t.dim());
    put(buf, inner, commits_x, 3, "COMMITS", t.dim());
    put(buf, inner, status_x, 3, "STATUS", t.dim());

    let n = stack.stack.len();
    // Two lines a branch when they fit, one when they don't, then scroll.
    let fits = |gap: u16| 11 + (n as u16).saturating_sub(1) * gap < inner.height;
    let gap: u16 = if fits(2) { 2 } else { 1 };
    let visible = if fits(gap) {
        n
    } else {
        usize::from(inner.height.saturating_sub(10)).max(1)
    };
    // The window of branches shown, counted from the bottom.
    let low = state
        .branch
        .saturating_sub(visible - 1)
        .min(n - visible.min(n));
    let high = (low + visible).min(n);

    let status = stack.status();
    let sync_from = status.and_then(|s| s.sync_from);
    let out_of_sync =
        |i: usize| status.is_some_and(|s| s.needs_sync().contains(&s.branches[i].name.as_str()));

    let top_y = 5u16;
    for (row, index) in (low..high).rev().enumerate() {
        let y = top_y + row as u16 * gap;
        let entry = &stack.stack.branches[index];
        let selected = index == state.branch;
        if selected {
            if focused {
                fill(buf, inner, 0, y, w, 1, t.selected());
            }
            put(buf, inner, 0, y, "▌", t.accent_bold());
        }
        let (g, gs) = glyph(ui, stack, index);
        put(buf, inner, 2, y, g, gs);
        put(buf, inner, 4, y, &(index + 1).to_string(), t.dim());
        put(
            buf,
            inner,
            6,
            y,
            &truncate(&entry.name, name_w),
            if selected { t.strong() } else { t.text() },
        );
        match stack.pr_number(&entry.name) {
            Some(pr) => put(buf, inner, pr_x, y, &format!("#{pr}"), t.accent()),
            None => put(buf, inner, pr_x, y, "—", t.dim()),
        };
        let commits = status
            .and_then(|s| s.branches.get(index))
            .map_or_else(String::new, |b| b.own_commits.to_string());
        put(buf, inner, commits_x, y, &commits, t.text());
        let (text, style) = status_text(ui, stack, index);
        put(
            buf,
            inner,
            status_x,
            y,
            &truncate(&text, usize::from(w - status_x)),
            style,
        );
        hits.add(Rect::new(inner.x, inner.y + y, w, 1), Hit::Branch(index));

        // The rail down to the next branch, or to the base.
        if gap == 2 {
            let (rail, rail_style) = if out_of_sync(index) {
                ("┆", t.warn())
            } else {
                ("│", t.dim())
            };
            put(buf, inner, 2, y + 1, rail, rail_style);
            if sync_from == Some(index) {
                put(buf, inner, 6, y + 1, &sync_note(stack), t.warn());
            }
        }
    }

    let last_y = top_y + (high - low).saturating_sub(1) as u16 * gap;
    let base_y = last_y + 2;
    if gap == 1 {
        put(buf, inner, 2, last_y + 1, "│", t.dim());
    }
    put(buf, inner, 2, base_y, "■", t.strong());
    let x = put(buf, inner, 6, base_y, &stack.stack.base, t.strong());
    let base_note = match status.map(|s| &s.base) {
        Some(base) if !base.exists => " · base · missing".to_owned(),
        Some(base) => format!(" · base · {}", remote_text(base.remote)),
        None => " · base".to_owned(),
    };
    put(buf, inner, x, base_y, &base_note, t.dim());
    let base_key = ui.key(Mode::Stack, Action::EditBase);
    let bx = w.saturating_sub(16);
    if bx > x + 2 {
        key_button(buf, inner, bx, base_y, t, &base_key, "change base", t.dim());
        hits.add(
            Rect::new(inner.x + bx, inner.y + base_y, 15, 1),
            Hit::Button(Action::EditBase),
        );
    }

    let hint_y = base_y + 3;
    if hint_y < inner.height {
        let open = ui.key(Mode::Stack, Action::Select);
        let checkout = ui.key(Mode::Stack, Action::CheckOut);
        let add = ui.key(Mode::Stack, Action::AddBranch);
        put_spans(
            buf,
            inner,
            6,
            hint_y,
            &[(
                &format!("{open} open PR   {checkout} check out   {add} add branch"),
                t.dim(),
            )],
        );
    }
}

/// "↑ out of sync from here up · sync merges 3 → 4 → 5 → 6"
fn sync_note(stack: &StackData) -> String {
    let Some(status) = stack.status() else {
        return String::new();
    };
    let Some(from) = status.sync_from else {
        return String::new();
    };
    let mut steps = vec![if from == 0 {
        stack.stack.base.clone()
    } else {
        from.to_string()
    }];
    for name in status.needs_sync() {
        if let Some(pos) = stack.stack.position(name) {
            steps.push((pos + 1).to_string());
        }
    }
    format!(
        "↑ out of sync from here up · sync merges {}",
        steps.join(" → ")
    )
}

/// The line across the top: what needs doing, if anything.
fn banner(buf: &mut Buffer, inner: Rect, ui: &Ui, stack: &StackData) {
    let t = ui.theme;
    let w = inner.width;
    let (text, style, key): (String, Style, Option<(Action, &str)>) = match &stack.status {
        Err(err) => (format!("✗ {err}"), t.err(), None),
        Ok(status) => {
            let missing = status
                .branches
                .iter()
                .find(|b| matches!(b.state, BranchState::Missing { .. }));
            if let Some(branch) = missing {
                (
                    format!("✗ {} is missing", branch.name),
                    t.err(),
                    Some((Action::FixMissing, "fix")),
                )
            } else if let Some(pr) = stack.bottom_merged() {
                (
                    format!(
                        "▲ #{} was merged; land it to take it out of the stack",
                        pr.pull.number
                    ),
                    t.warn(),
                    Some((Action::Land, "land")),
                )
            } else if !status.is_in_sync() {
                let behind = status.needs_sync().len();
                let above = plural(behind, "branch above is", "branches above are");
                let text = match status.changed_branch() {
                    Some((name, commits)) => format!(
                        "▲ {} got {}; {above} behind",
                        short_branch(name),
                        plural(commits as usize, "new commit", "new commits")
                    ),
                    None => format!(
                        "▲ {} out of sync",
                        plural(behind, "branch is", "branches are")
                    ),
                };
                (text, t.warn(), Some((Action::Sync, "sync")))
            } else {
                return;
            }
        }
    };
    fill(buf, inner, 0, 1, w, 1, t.warn_bar());
    let chip = key.map(|(action, label)| format!(" {} {label} ", ui.key(Mode::Stack, action)));
    let chip_w = chip
        .as_deref()
        .map_or(0, |c| crate::components::width(c) as u16);
    put(
        buf,
        inner,
        1,
        1,
        &truncate(&text, usize::from(w.saturating_sub(chip_w + 3))),
        style,
    );
    if let Some(chip) = chip {
        put(buf, inner, w.saturating_sub(chip_w + 1), 1, &chip, t.key());
    }
}

/// "feat/checkout-validation" → "checkout-validation".
fn short_branch(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, rest)| rest)
}
