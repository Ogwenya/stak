use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::{
    git::Git,
    ops::reorder::{self, ReorderPreview},
    stack::Stack,
};

use super::{
    Hit, Hits, Ui, chrome, fill, frame, header,
    key_hints::{self, Bound},
    number_word, plural, put,
    status_bar::{self, Toast},
    truncate, wrap,
};
use crate::{
    action::Action,
    config::Mode,
    model::{RepoData, short_dirs, short_names},
};

/// Reordering a stack: the order being built and what it will change.
#[derive(Debug, Clone)]
pub struct ReorderUi {
    pub stack: Stack,
    /// Branch names, bottom first, as they were.
    pub original: Vec<String>,
    /// Branch names, bottom first, as they'll be.
    pub order: Vec<String>,
    /// The selected branch, as an index into `order`.
    pub selected: usize,
    pub preview: Result<ReorderPreview, String>,
}

impl ReorderUi {
    pub fn new(git: &Git, stack: Stack, selected: usize) -> Self {
        let original: Vec<String> = stack.branches.iter().map(|b| b.name.clone()).collect();
        let mut ui = Self {
            order: original.clone(),
            original,
            selected: selected.min(stack.len().saturating_sub(1)),
            preview: Err(String::new()),
            stack,
        };
        ui.refresh(git);
        ui
    }

    pub fn refresh(&mut self, git: &Git) {
        let order: Vec<&str> = self.order.iter().map(String::as_str).collect();
        self.preview = reorder::prepare(git, &self.stack, &order).map_err(|e| e.to_string());
    }

    pub fn changed(&self) -> bool {
        self.order != self.original
    }

    /// Moves the selected branch up (towards the top) or down.
    pub fn shift(&mut self, git: &Git, up: bool) {
        let i = self.selected;
        let j = if up {
            if i + 1 >= self.order.len() {
                return;
            }
            i + 1
        } else {
            let Some(j) = i.checked_sub(1) else {
                return;
            };
            j
        };
        self.order.swap(i, j);
        self.selected = j;
        self.refresh(git);
    }

    pub fn reset(&mut self, git: &Git) {
        let name = self.order[self.selected].clone();
        self.order = self.original.clone();
        self.selected = self.order.iter().position(|b| *b == name).unwrap_or(0);
        self.refresh(git);
    }

    /// "moved up one · was below checkout-ui"
    fn moved_note(&self, short: impl Fn(&str) -> String) -> Option<String> {
        let name = &self.order[self.selected];
        let was = self.original.iter().position(|b| b == name)?;
        let now = self.selected;
        if was == now {
            return None;
        }
        Some(if now > was {
            let above = self
                .original
                .get(was + 1)
                .map_or(String::new(), |b| short(b));
            format!("moved up {} · was below {above}", number_word(now - was))
        } else {
            let below = match was.checked_sub(1) {
                Some(i) => short(&self.original[i]),
                None => short(&self.stack.base),
            };
            format!("moved down {} · was above {below}", number_word(was - now))
        })
    }
}

pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    data: &RepoData,
    state: &ReorderUi,
    toast: Option<&Toast>,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let (head, body, status, keys) = chrome(area);
    let on = data
        .current_branch()
        .map_or_else(|| "detached HEAD".to_owned(), |b| format!("on {b}"));
    header::render(
        buf,
        head,
        ui,
        &[
            (&data.name, t.strong()),
            (&state.stack.name, t.text()),
            (&on, t.dim()),
        ],
        &[(" REORDER ", t.filled(t.accent))],
    );

    let (side_w, changes_w) = super::stack::columns(body.width);
    if side_w > 0 {
        let side = Rect::new(body.x, body.y, side_w, body.height);
        let inner = frame(buf, side, t.border(), Some(("Stacks", t.dim())));
        for (i, s) in data.stacks.iter().enumerate() {
            if i as u16 + 1 >= inner.height {
                break;
            }
            put(
                buf,
                inner,
                2,
                1 + i as u16,
                &truncate(&s.stack.name, usize::from(inner.width.saturating_sub(3))),
                t.dim(),
            );
        }
    }
    let main = Rect::new(
        body.x + side_w,
        body.y,
        body.width - side_w - changes_w,
        body.height,
    );
    let changes = Rect::new(main.right(), body.y, changes_w, body.height);
    render_order(buf, main, ui, state, hits);
    render_changes(buf, changes, ui, state, hits);

    let parents = state.preview.as_ref().map_or(0, |p| p.reparented.len());
    let note = format!(
        " · {} · runs like a sync and pauses on conflicts",
        plural(parents, "parent changes", "parents change")
    );
    status_bar::render(
        buf,
        status,
        ui,
        t.bar(),
        &[("REORDER", t.accent_bold()), (&note, t.dim())],
        &[],
        toast,
        None,
    );
    key_hints::render(
        buf,
        keys,
        ui,
        Mode::Reorder,
        &[
            Bound(&[Action::MoveUp, Action::MoveDown], "move branch"),
            Bound(&[Action::Up, Action::Down], "select"),
            Bound(&[Action::Select], "apply"),
            Bound(&[Action::ResetOrder], "reset"),
            Bound(&[Action::Back], "cancel"),
        ],
    );
}

fn render_order(buf: &mut Buffer, area: Rect, ui: &Ui, state: &ReorderUi, hits: &mut Hits) {
    let t = ui.theme;
    let title = format!("Reorder · {}", state.stack.name);
    let inner = frame(buf, area, t.accent(), Some((&title, t.accent_bold())));
    if inner.height < 8 {
        return;
    }
    let w = inner.width;
    let move_keys = ui
        .keys
        .keys_for(Mode::Reorder, &[Action::MoveUp, Action::MoveDown])
        .unwrap_or_default()
        .replace("shift+↑shift+↓", "shift+↑↓")
        .replace("shift+↑/shift+↓", "shift+↑↓");
    put(
        buf,
        inner,
        1,
        1,
        &truncate(
            &format!("{move_keys} moves a branch. Its new parent gets merged into it, then up."),
            usize::from(w.saturating_sub(2)),
        ),
        t.dim(),
    );
    let on_top_x = (w / 2).saturating_sub(5).max(20);
    let marker_x = w.saturating_sub(19);
    put(buf, inner, 4, 3, "#", t.dim());
    put(buf, inner, 6, 3, "BRANCH", t.dim());
    put(buf, inner, on_top_x, 3, "ON TOP OF", t.dim());

    let dirs = short_dirs(
        state
            .order
            .iter()
            .map(String::as_str)
            .chain([state.stack.base.as_str()]),
    );
    let reparented: Vec<&str> = state
        .preview
        .as_ref()
        .map(|p| p.reparented.iter().map(|r| r.branch.as_str()).collect())
        .unwrap_or_default();
    let n = state.order.len();
    let gap: u16 = if 10 + (n as u16) * 2 < inner.height {
        2
    } else {
        1
    };
    let note = state.moved_note(|b| dirs.short(b).to_owned());
    let mut y = 5;
    for i in (0..n).rev() {
        if y + 3 > inner.height {
            break;
        }
        let name = &state.order[i];
        let selected = i == state.selected;
        if selected {
            let rows = if note.is_some() && gap == 2 { 2 } else { 1 };
            let style = if note.is_some() {
                t.grabbed()
            } else {
                t.selected()
            };
            fill(buf, inner, 0, y, w, rows, style);
            for r in 0..rows {
                put(buf, inner, 0, y + r, "▌", t.accent_bold());
            }
        }
        put(
            buf,
            inner,
            2,
            y,
            if selected { "◆" } else { "≡" },
            if selected { t.accent_bold() } else { t.dim() },
        );
        put(buf, inner, 4, y, &(i + 1).to_string(), t.dim());
        put(
            buf,
            inner,
            6,
            y,
            &truncate(name, usize::from(on_top_x.saturating_sub(8))),
            if selected { t.strong() } else { t.text() },
        );
        let parent = match i.checked_sub(1) {
            Some(j) => state.order[j].as_str(),
            None => state.stack.base.as_str(),
        };
        put(
            buf,
            inner,
            on_top_x,
            y,
            &truncate(
                dirs.short(parent),
                usize::from(marker_x.saturating_sub(on_top_x + 1)),
            ),
            t.dim(),
        );
        if selected && note.is_some() {
            let keys = ui
                .keys
                .keys_for(Mode::Reorder, &[Action::Up, Action::Down])
                .unwrap_or_default();
            put(
                buf,
                inner,
                marker_x,
                y,
                &format!("{keys} moving"),
                t.accent_bold(),
            );
        } else if reparented.contains(&name.as_str()) {
            put(buf, inner, marker_x, y, "● new parent", t.accent());
        }
        hits.add(Rect::new(inner.x, inner.y + y, w, 1), Hit::Row(i));
        if selected && gap == 2 {
            if let Some(note) = &note {
                put(buf, inner, 6, y + 1, note, t.accent());
            }
        }
        y += gap;
    }
    y += 2 - gap;
    put(buf, inner, 2, y, "■", t.strong());
    let x = put(buf, inner, 6, y, &state.stack.base, t.strong());
    put(buf, inner, x, y, " · base", t.dim());
}

fn render_changes(buf: &mut Buffer, area: Rect, ui: &Ui, state: &ReorderUi, hits: &mut Hits) {
    let t = ui.theme;
    let inner = frame(buf, area, t.border(), Some(("Changes", t.strong())));
    if inner.height < 6 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(3));
    let bottom = inner.height.saturating_sub(2);
    let mut y = 1;
    let preview = match &state.preview {
        Ok(p) => p,
        Err(err) => {
            for line in wrap(err, w) {
                put(buf, inner, 1, y, &line, t.err());
                y += 1;
            }
            return;
        }
    };
    if !state.changed() || preview.reparented.is_empty() {
        put(buf, inner, 1, y, "Nothing changes yet", t.dim());
        y += 2;
        for line in wrap(
            "Select a branch and move it up or down. Every branch that gets a new parent has that parent merged in.",
            w,
        ) {
            put(buf, inner, 1, y, &line, t.dim());
            y += 1;
        }
    } else {
        put(
            buf,
            inner,
            1,
            y,
            &plural(
                preview.reparented.len(),
                "branch gets a new parent",
                "branches get a new parent",
            ),
            t.strong(),
        );
        y += 2;
        let merges = preview.merges();
        let names = short_names(state.order.iter().map(String::as_str));
        put(buf, inner, 1, y, "MERGES, BOTTOM TO TOP", t.dim());
        y += 1;
        for (i, step) in merges.iter().enumerate() {
            if y >= bottom {
                break;
            }
            put(buf, inner, 1, y, &(i + 1).to_string(), t.dim());
            put(
                buf,
                inner,
                3,
                y,
                &truncate(
                    &format!("{} → {}", names.short(&step.from), names.short(&step.into)),
                    w.saturating_sub(2),
                ),
                t.text(),
            );
            y += 1;
        }
        let bases = preview.base_changes();
        if !bases.is_empty() && y + 2 < bottom {
            y += 1;
            put(buf, inner, 1, y, "PR BASES", t.dim());
            y += 1;
            let dirs = short_dirs(
                state
                    .order
                    .iter()
                    .map(String::as_str)
                    .chain([state.stack.base.as_str()]),
            );
            for (number, base) in bases {
                if y >= bottom {
                    break;
                }
                put(
                    buf,
                    inner,
                    1,
                    y,
                    &truncate(&format!("#{number} → {}", dirs.short(&base)), w),
                    t.text(),
                );
                y += 1;
            }
        }
        for held in &preview.held {
            let lines = wrap(&held.message(), w.saturating_sub(1));
            let h = lines.len() as u16 + 2;
            if y + h + 4 >= bottom {
                break;
            }
            y += 1;
            fill(buf, inner, 0, y, inner.width, h, t.warn_bar());
            put(buf, inner, 1, y, "▲ Some commits can't move", t.warn_bold());
            for (i, line) in lines.iter().enumerate() {
                put(buf, inner, 1, y + 1 + i as u16, line, t.warn());
            }
            y += h;
        }
    }

    let apply = format!(
        "  {}  Apply & merge up  ",
        ui.key(Mode::Reorder, Action::Select)
    );
    let by = (y + 2).min(bottom.saturating_sub(2));
    let can_apply = state.changed() && !preview.reparented.is_empty();
    put(
        buf,
        inner,
        1,
        by,
        &apply,
        if can_apply {
            t.filled(t.accent)
        } else {
            t.disabled()
        },
    );
    hits.add(
        Rect::new(inner.x + 1, inner.y + by, super::width(&apply) as u16, 1),
        Hit::Button(Action::Select),
    );
    let cancel = ui.key(Mode::Reorder, Action::Back);
    let reset = ui.key(Mode::Reorder, Action::ResetOrder);
    put(
        buf,
        inner,
        1,
        by + 2,
        &format!("{cancel} cancel   {reset} reset order"),
        t.dim(),
    );
}
