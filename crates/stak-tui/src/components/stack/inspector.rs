use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use stak_core::{
    github::ReviewState,
    stack::{BranchState, RemoteState},
    sync::plan::sync_plan,
};

use crate::{
    action::Action,
    components::{Ui, frame, plural, put, truncate},
    config::Mode,
    model::{RepoData, StackData, short_dirs, short_names},
};

/// Details of the selected branch, and the sync plan.
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    _data: &RepoData,
    stack: &StackData,
    index: usize,
) {
    let t = ui.theme;
    if area.width < 10 {
        return;
    }
    let Some(entry) = stack.stack.branches.get(index) else {
        frame(buf, area, t.border(), Some(("No branches", t.dim())));
        return;
    };
    let inner = frame(buf, area, t.border(), Some((&entry.name, t.strong())));
    if inner.height < 4 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(3));
    let pr = stack.prs.get(&entry.name);
    let push_key = ui.key(Mode::Stack, Action::Push);
    match (pr, entry.pr) {
        (Some(pr), _) => put(
            buf,
            inner,
            1,
            1,
            &truncate(&format!("#{} {}", pr.pull.number, pr.pull.title), w),
            t.accent(),
        ),
        (None, Some(number)) => put(buf, inner, 1, 1, &format!("#{number}"), t.accent()),
        (None, None) => put(
            buf,
            inner,
            1,
            1,
            &truncate(&format!("No PR yet · {push_key} opens one"), w),
            t.dim(),
        ),
    };

    let dirs = short_dirs(
        stack
            .stack
            .branches
            .iter()
            .map(|b| b.name.as_str())
            .chain([stack.stack.base.as_str()]),
    );
    let status = stack.status().and_then(|s| s.branches.get(index));
    let parent = stack.stack.parent_of(index);
    let mut props: Vec<(&str, String, Style)> =
        vec![("Parent", dirs.short(parent).to_owned(), t.text())];
    if let Some(pr) = pr {
        let style = if pr.pull.base == parent {
            t.text()
        } else {
            t.warn()
        };
        props.push(("PR base", dirs.short(&pr.pull.base).to_owned(), style));
    }
    if let Some(status) = status {
        let (behind, style) = match &status.state {
            BranchState::BehindParent { commits } => (
                plural(*commits as usize, "commit", "commits"),
                t.warn_bold(),
            ),
            BranchState::WaitsOn { branch } => {
                (format!("after {} syncs", dirs.short(branch)), t.warn())
            }
            BranchState::Missing { .. } => ("missing".to_owned(), t.err()),
            BranchState::ParentMissing => ("parent missing".to_owned(), t.err()),
            BranchState::InSync => ("—".to_owned(), t.dim()),
        };
        props.push(("Behind", behind, style));
        props.push(("Own commits", status.own_commits.to_string(), t.text()));
        let (remote, style) = match status.remote {
            RemoteState::LocalOnly => ("not pushed".to_owned(), t.dim()),
            RemoteState::UpToDate => ("up to date".to_owned(), t.text()),
            RemoteState::Ahead { commits } => (format!("{commits} to push"), t.accent()),
            RemoteState::Behind { commits } => (format!("{commits} new on origin"), t.warn()),
            RemoteState::Diverged { ahead, behind } => {
                (format!("diverged ↑{ahead} ↓{behind}"), t.err())
            }
        };
        props.push(("Origin", remote, style));
    }
    if let Some(pr) = pr {
        let (review, style) = match pr.review {
            ReviewState::None => ("none yet".to_owned(), t.dim()),
            ReviewState::Approved { count } => {
                (plural(count as usize, "approval", "approvals"), t.ok())
            }
            ReviewState::ChangesRequested => ("changes requested".to_owned(), t.warn()),
        };
        props.push(("Review", review, style));
    }
    let value_w = usize::from(inner.width.saturating_sub(14));
    let mut y = 3;
    for (label, value, style) in &props {
        put(buf, inner, 1, y, label, t.dim());
        put(buf, inner, 13, y, &truncate(value, value_w), *style);
        y += 1;
    }

    // The sync plan, or what to do next.
    y += 1;
    let bottom = inner.height.saturating_sub(2);
    if let Some(status) = stack.status() {
        let plan = sync_plan(&stack.stack, status);
        if plan.is_empty() {
            if y < bottom {
                put(buf, inner, 1, y, "✓ Stack is in sync", t.ok());
                y += 2;
            }
            let pushable = status
                .branches
                .iter()
                .any(|b| !matches!(b.remote, RemoteState::UpToDate))
                || stack
                    .stack
                    .branches
                    .iter()
                    .any(|b| stack.pr_number(&b.name).is_none());
            if pushable && y < bottom {
                put(
                    buf,
                    inner,
                    1,
                    y,
                    &format!("  {push_key}  Push & update PRs  "),
                    t.filled(t.accent),
                );
            }
        } else {
            let names = short_names(stack.stack.branches.iter().map(|b| b.name.as_str()));
            put(buf, inner, 1, y, "SYNC PLAN", t.dim());
            y += 1;
            for (i, step) in plan.steps.iter().enumerate() {
                if y + 4 >= bottom {
                    put(
                        buf,
                        inner,
                        3,
                        y,
                        &format!("+{} more", plan.steps.len() - i),
                        t.dim(),
                    );
                    y += 1;
                    break;
                }
                put(buf, inner, 1, y, &(i + 1).to_string(), t.dim());
                let line = format!("{} → {}", names.short(&step.from), names.short(&step.into));
                put(
                    buf,
                    inner,
                    3,
                    y,
                    &truncate(&line, w.saturating_sub(2)),
                    t.text(),
                );
                y += 1;
            }
            y += 1;
            if y < bottom {
                put(buf, inner, 1, y, "Merges only, so no force-push.", t.dim());
                y += 2;
            }
            if y < bottom {
                let sync = ui.key(Mode::Stack, Action::Sync);
                put(
                    buf,
                    inner,
                    1,
                    y,
                    &format!("  {sync}  Sync stack  "),
                    t.filled(t.accent),
                );
            }
        }
    }

    let checkout = ui.key(Mode::Stack, Action::CheckOut);
    let terminal = ui.key(Mode::Stack, Action::Terminal);
    put(
        buf,
        inner,
        1,
        inner.height - 2,
        &format!("{checkout} check out   {terminal} terminal"),
        t.dim(),
    );
}
