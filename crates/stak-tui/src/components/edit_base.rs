use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::{
    git::Git,
    ops::edit_base::{self, EditBasePreview},
    stack::Stack,
};

use super::{Hit, Hits, Ui, dialog, fill, key_button, plural, put, truncate, wrap};
use crate::{action::Action, config::Mode, model::short_names};

/// Picking a new base branch for a stack.
#[derive(Debug, Clone)]
pub struct EditBaseUi {
    pub stack: Stack,
    /// Branches the stack could build on.
    pub candidates: Vec<String>,
    pub selected: usize,
    pub preview: Option<Result<EditBasePreview, String>>,
}

impl EditBaseUi {
    pub fn new(git: &Git, stack: Stack, branches: &[String]) -> Self {
        let mut candidates: Vec<String> = branches
            .iter()
            .filter(|b| !stack.contains(b) && **b != stack.base)
            .cloned()
            .collect();
        // Likely bases first.
        candidates.sort_by_key(|b| !stak_core::git::branch::looks_like_base(b));
        let mut ui = Self {
            stack,
            candidates,
            selected: 0,
            preview: None,
        };
        ui.refresh(git);
        ui
    }

    pub fn refresh(&mut self, git: &Git) {
        self.preview = self
            .candidates
            .get(self.selected)
            .map(|base| edit_base::prepare(git, &self.stack, base).map_err(|e| e.to_string()));
    }

    pub fn choice(&self) -> Option<&str> {
        self.candidates.get(self.selected).map(String::as_str)
    }
}

pub fn render(buf: &mut Buffer, area: Rect, ui: &Ui, state: &EditBaseUi, hits: &mut Hits) {
    let t = ui.theme;
    let title = format!("Change base · {}", state.stack.name);
    let inner = dialog(buf, area, t, 90, 24, &title, t.accent_bold(), t.accent());
    if inner.height < 10 {
        return;
    }
    let w = inner.width;
    put(
        buf,
        inner,
        2,
        1,
        &truncate(
            &format!(
                "{} builds on {}. Pick the branch it should build on instead:",
                state.stack.name, state.stack.base
            ),
            usize::from(w.saturating_sub(4)),
        ),
        t.text(),
    );

    let list_w = (w / 2).saturating_sub(2);
    let bottom = inner.height.saturating_sub(3);
    if state.candidates.is_empty() {
        put(buf, inner, 2, 3, "No other local branches.", t.dim());
    }
    let room = usize::from(bottom.saturating_sub(3));
    let first = state.selected.saturating_sub(room.saturating_sub(1));
    for (row, (i, name)) in state
        .candidates
        .iter()
        .enumerate()
        .skip(first)
        .take(room)
        .enumerate()
    {
        let y = 3 + row as u16;
        let selected = i == state.selected;
        if selected {
            fill(buf, inner, 1, y, list_w, 1, t.selected());
            put(buf, inner, 1, y, "▌", t.accent_bold());
        }
        put(
            buf,
            inner,
            3,
            y,
            &truncate(name, usize::from(list_w.saturating_sub(3))),
            if selected { t.strong() } else { t.text() },
        );
        hits.add(Rect::new(inner.x + 1, inner.y + y, list_w, 1), Hit::Row(i));
    }

    // What the change does.
    let px = list_w + 3;
    let pw = usize::from(w.saturating_sub(px + 2));
    let mut y = 3;
    match &state.preview {
        Some(Ok(preview)) => {
            let steps = &preview.edit.plan.steps;
            let names = short_names(preview.edit.after.branches.iter().map(|b| b.name.as_str()));
            put(buf, inner, px, y, "MERGES, BOTTOM TO TOP", t.dim());
            y += 1;
            for (i, step) in steps.iter().enumerate() {
                if y + 6 >= bottom {
                    put(
                        buf,
                        inner,
                        px,
                        y,
                        &format!("+{} more", steps.len() - i),
                        t.dim(),
                    );
                    y += 1;
                    break;
                }
                put(buf, inner, px, y, &(i + 1).to_string(), t.dim());
                put(
                    buf,
                    inner,
                    px + 2,
                    y,
                    &truncate(
                        &format!("{} → {}", names.short(&step.from), names.short(&step.into)),
                        pw.saturating_sub(2),
                    ),
                    t.text(),
                );
                y += 1;
            }
            if preview.commits_left_behind > 0 {
                y += 1;
                let text = format!(
                    "The stack already has {} from {} that {} doesn't. A merge can't take them out, so they show up in the bottom PR.",
                    plural(preview.commits_left_behind as usize, "commit", "commits"),
                    state.stack.base,
                    state.choice().unwrap_or_default(),
                );
                let lines = wrap(&text, pw.saturating_sub(1));
                fill(
                    buf,
                    inner,
                    px - 1,
                    y,
                    w - px,
                    lines.len() as u16 + 1,
                    t.warn_bar(),
                );
                put(buf, inner, px, y, "▲ Some commits stay", t.warn_bold());
                for (i, line) in lines.iter().enumerate() {
                    put(buf, inner, px, y + 1 + i as u16, line, t.warn());
                }
            }
        }
        Some(Err(err)) => {
            for line in wrap(err, pw) {
                put(buf, inner, px, y, &line, t.err());
                y += 1;
            }
        }
        None => {}
    }

    let by = inner.height - 2;
    let label = match state.choice() {
        Some(base) => format!(
            " {} change base to {} ",
            ui.key(Mode::EditBase, Action::Select),
            truncate(base, 30)
        ),
        None => format!(" {} change base ", ui.key(Mode::EditBase, Action::Select)),
    };
    let lw = super::width(&label) as u16;
    let lx = w.saturating_sub(lw + 2);
    let ok = matches!(state.preview, Some(Ok(_)));
    put(
        buf,
        inner,
        lx,
        by,
        &label,
        if ok { t.filled(t.accent) } else { t.disabled() },
    );
    hits.add(
        Rect::new(inner.x + lx, inner.y + by, lw, 1),
        Hit::Button(Action::Select),
    );
    let back = ui.key(Mode::EditBase, Action::Back);
    let bx = lx.saturating_sub(super::width(&back) as u16 + 12);
    key_button(buf, inner, bx, by, t, &back, "cancel", t.text());
    hits.add(
        Rect::new(inner.x + bx, inner.y + by, 10, 1),
        Hit::Button(Action::Back),
    );
}
