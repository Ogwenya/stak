use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::ops::remove::{RemoveOptions, RemovePreview};

use super::{Hit, Hits, Ui, dialog, key_button, put, truncate, wrap};
use crate::{action::Action, config::Mode, model::short_names};

/// Confirming a branch's removal from its stack.
#[derive(Debug, Clone)]
pub struct RemoveUi {
    pub stack: String,
    pub parent: String,
    pub preview: RemovePreview,
    pub options: RemoveOptions,
    pub close_pr: bool,
}

impl RemoveUi {
    pub fn new(stack: String, parent: String, preview: RemovePreview) -> Self {
        Self {
            stack,
            parent,
            preview,
            options: RemoveOptions::default(),
            close_pr: false,
        }
    }

    pub fn toggle_revert(&mut self) {
        if self.preview.child.is_some() {
            self.options.revert = !self.options.revert;
        }
    }

    pub fn toggle_close(&mut self) {
        if self.preview.pr.is_some() {
            self.close_pr = !self.close_pr;
        }
    }
}

pub fn render(buf: &mut Buffer, area: Rect, ui: &Ui, state: &RemoveUi, hits: &mut Hits) {
    let t = ui.theme;
    let p = &state.preview;
    let title = format!("Remove {} from {}", p.branch, state.stack);
    let inner = dialog(buf, area, t, 80, 20, &title, t.warn_bold(), t.warn());
    if inner.height < 8 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(4));
    let mut y = 1;
    let what = match &p.child {
        Some(child) => format!("{child} will build on {} instead.", state.parent),
        None => format!("{} is the top branch, so nothing else changes.", p.branch),
    };
    for line in wrap(&what, w) {
        put(buf, inner, 2, y, &line, t.text());
        y += 1;
    }
    if let Some(warning) = p.warning() {
        y += 1;
        for (i, line) in wrap(&format!("▲ {warning}"), w).iter().enumerate() {
            put(buf, inner, if i == 0 { 2 } else { 4 }, y, line, t.warn());
            y += 1;
        }
    }

    y += 1;
    let check = |on: bool| if on { "[x]" } else { "[ ]" };
    let mut options = vec![(
        Action::ToggleDelete,
        format!(
            "{} also delete the local branch {}",
            check(state.options.delete_branch),
            p.branch
        ),
        true,
    )];
    if let Some(child) = &p.child {
        options.push((
            Action::ToggleRevert,
            format!(
                "{} add a commit to {child} that takes {}'s changes out",
                check(state.options.revert),
                p.branch
            ),
            true,
        ));
    }
    if let Some(pr) = p.pr {
        options.push((
            Action::ToggleClosePr,
            format!("{} close PR #{pr} on GitHub", check(state.close_pr)),
            true,
        ));
    }
    for (action, label, _) in options {
        let key = ui.key(Mode::Remove, action);
        let x = put(buf, inner, 2, y, &format!(" {key} "), t.key());
        put(
            buf,
            inner,
            x + 1,
            y,
            &truncate(&label, w.saturating_sub(5)),
            t.text(),
        );
        hits.add(
            Rect::new(inner.x + 2, inner.y + y, inner.width - 4, 1),
            Hit::Button(action),
        );
        y += 1;
    }

    let steps = &p.edit.plan.steps;
    if !steps.is_empty() {
        y += 1;
        let names = short_names(
            p.edit
                .before
                .iter()
                .flat_map(|s| s.branches.iter().map(|b| b.name.as_str())),
        );
        let merges: Vec<String> = steps
            .iter()
            .map(|s| format!("{} → {}", names.short(&s.from), names.short(&s.into)))
            .collect();
        for line in wrap(&format!("Then merges {}", merges.join(", ")), w) {
            put(buf, inner, 2, y, &line, t.dim());
            y += 1;
        }
    }

    let by = inner.height - 2;
    let label = format!(" {} remove ", ui.key(Mode::Remove, Action::Select));
    let lw = super::width(&label) as u16;
    let lx = inner.width.saturating_sub(lw + 2);
    put(buf, inner, lx, by, &label, t.filled(t.warn));
    hits.add(
        Rect::new(inner.x + lx, inner.y + by, lw, 1),
        Hit::Button(Action::Select),
    );
    let back = ui.key(Mode::Remove, Action::Back);
    let bx = lx.saturating_sub(super::width(&back) as u16 + 12);
    key_button(buf, inner, bx, by, t, &back, "cancel", t.text());
    hits.add(
        Rect::new(inner.x + bx, inner.y + by, 10, 1),
        Hit::Button(Action::Back),
    );
}
