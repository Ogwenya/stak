pub mod branch_table;
pub mod inspector;
pub mod sidebar;

use ratatui::{buffer::Buffer, layout::Rect};

use super::{
    Hits, Ui, chrome, header,
    key_hints::{self, Bound},
    status_bar::{self, Toast},
};
use crate::{action::Action, config::Mode, model::RepoData};

/// Which pane the arrow keys move in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    Sidebar,
    #[default]
    Table,
}

/// The stack overview's own state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StackUi {
    /// The stack shown, as an index into the repo's stacks.
    pub stack: usize,
    /// The selected branch, counted from the bottom.
    pub branch: usize,
    pub focus: Focus,
}

impl StackUi {
    /// Keeps the selection inside the data after a reload.
    pub fn clamp(&mut self, data: &RepoData) {
        self.stack = self.stack.min(data.stacks.len().saturating_sub(1));
        let len = data.stacks.get(self.stack).map_or(0, |s| s.stack.len());
        self.branch = self.branch.min(len.saturating_sub(1));
    }
}

/// Column widths for the three panes at a given screen width.
pub fn columns(width: u16) -> (u16, u16) {
    let sidebar = match width {
        w if w >= 140 => 30,
        w if w >= 120 => 26,
        _ => 0,
    };
    let inspector = if width >= 140 { 38 } else { 32 };
    (sidebar, inspector)
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    data: &RepoData,
    state: &StackUi,
    new_prs: &[(String, u64)],
    toast: Option<&Toast>,
    busy: Option<&str>,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let (head, body, status, keys) = chrome(area);
    let Some(stack) = data.stacks.get(state.stack) else {
        return;
    };

    let on = data
        .current_branch()
        .map_or_else(|| "detached HEAD".to_owned(), |b| format!("on {b}"));
    let fetched = match data.fetched {
        Some(at) => format!("fetched {}", stak_core::recent::ago(at, ui.now)),
        None => "never fetched".to_owned(),
    };
    let fetch_hint = format!(" · {} fetch", ui.key(Mode::Stack, Action::Fetch));
    header::render(
        buf,
        head,
        ui,
        &[
            (&data.name, t.strong()),
            (&stack.stack.name, t.text()),
            (&on, t.dim()),
        ],
        &[(&fetched, t.dim()), (&fetch_hint, t.dim())],
    );

    let (side_w, insp_w) = columns(body.width);
    let side = Rect::new(body.x, body.y, side_w, body.height);
    let insp_w = insp_w.min(body.width.saturating_sub(side_w + 20));
    let main = Rect::new(
        body.x + side_w,
        body.y,
        body.width - side_w - insp_w,
        body.height,
    );
    let insp = Rect::new(main.right(), body.y, insp_w, body.height);
    if side_w > 0 {
        sidebar::render(buf, side, ui, data, state, hits);
    }
    branch_table::render(buf, main, ui, stack, state, hits);
    inspector::render(buf, insp, ui, data, stack, state.branch);

    // Status line.
    let current = data.current_branch().unwrap_or("detached");
    let upstream = data
        .upstream
        .map(|(ahead, behind)| format!("↑{ahead} ↓{behind}"))
        .unwrap_or_default();
    let out = stack.out_of_sync();
    let sync_text = match &stack.status {
        Err(_) => "✗ couldn't read the stack".to_owned(),
        Ok(_) if out > 0 => format!("▲ {} out of sync", super::plural(out, "branch", "branches")),
        Ok(_) => "✓ in sync".to_owned(),
    };
    let sync_style = match &stack.status {
        Err(_) => t.err(),
        Ok(_) if out > 0 => t.warn(),
        Ok(_) => t.ok(),
    };
    let remote = format!("merge-up · {}", data.remote_label());
    status_bar::render(
        buf,
        status,
        ui,
        t.bar(),
        &[
            (current, t.accent()),
            ("  ", t.dim()),
            (&upstream, t.dim()),
            (if upstream.is_empty() { "" } else { "  " }, t.dim()),
            (&sync_text, sync_style),
        ],
        &[(&remote, t.dim())],
        toast,
        busy,
    );
    let add = match new_prs {
        [(_, number)] => format!("add #{number}"),
        many => format!("add {} PRs", many.len()),
    };
    let mut hints = Vec::new();
    if !new_prs.is_empty() {
        hints.push(Bound(&[Action::Import], &add));
    }
    hints.extend([
        Bound(&[Action::Sync], "sync"),
        Bound(&[Action::EditBase], "base"),
        Bound(&[Action::Reorder], "reorder"),
        Bound(&[Action::Remove], "remove"),
        Bound(&[Action::Push], "push"),
        Bound(&[Action::Fetch], "fetch"),
        Bound(&[Action::Up, Action::Down], "move"),
        Bound(&[Action::Select], "open PR"),
        Bound(&[Action::NextPane], "pane"),
        Bound(&[Action::Help], "help"),
        Bound(&[Action::Quit], "quit"),
    ]);
    key_hints::render(buf, keys, ui, Mode::Stack, &hints);
}
