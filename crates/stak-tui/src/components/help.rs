use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::help::HOW_STACKS_WORK;

use super::{
    Ui, clear, dialog,
    key_hints::{self, Bound},
    put, truncate, wrap,
};
use crate::{action::Action, config::Mode};

/// The `?` overlay: this screen's keys and how stacks work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpUi {
    /// The keys of the screen it was opened from.
    pub mode: Mode,
    pub scroll: usize,
}

pub fn render(buf: &mut Buffer, area: Rect, keys_area: Rect, ui: &Ui, help: &HelpUi) {
    let t = ui.theme;
    let w = area.width.saturating_sub(8).min(130);
    let h = area.height.saturating_sub(4);
    let inner = dialog(buf, area, t, w, h, "Help", t.accent_bold(), t.accent());
    if inner.height < 4 {
        return;
    }
    let col_w = (inner.width / 2).saturating_sub(3);

    // Left: the keys.
    let bindings = ui.keys.list(help.mode);
    let mut left = vec![(true, format!("KEYS · {}", screen_name(help.mode)))];
    for (keys, action) in &bindings {
        left.push((false, format!("{keys:<12} {}", action.describe())));
    }
    // Right: how stacks work.
    let mut right = vec![(true, "HOW STACKS WORK".to_owned())];
    for (title, text) in HOW_STACKS_WORK {
        right.push((false, String::new()));
        right.push((true, title.to_owned()));
        for line in wrap(text, usize::from(col_w)) {
            right.push((false, line));
        }
    }
    let room = usize::from(inner.height.saturating_sub(2));
    let longest = left.len().max(right.len());
    let scroll = help.scroll.min(longest.saturating_sub(room));
    for (col, x, lines) in [(0, 2u16, &left), (1, col_w + 5, &right)] {
        for (row, (heading, line)) in lines.iter().skip(scroll).take(room).enumerate() {
            let style = match (col, heading) {
                (_, true) => t.dim(),
                (0, false) => t.text(),
                _ => t.text(),
            };
            put(
                buf,
                inner,
                x,
                1 + row as u16,
                &truncate(line, usize::from(col_w)),
                style,
            );
        }
    }
    clear(buf, keys_area, t.base());
    key_hints::render(
        buf,
        keys_area,
        ui,
        Mode::Message,
        &[
            Bound(&[Action::Back], "close"),
            Bound(&[Action::Up, Action::Down], "scroll"),
        ],
    );
}

fn screen_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Global => "everywhere",
        Mode::NoRepo => "outside a repository",
        Mode::NoStacks => "no stacks yet",
        Mode::Stack => "stack overview",
        Mode::Sync => "sync",
        Mode::Commit => "commit prompt",
        Mode::Reorder => "reorder",
        Mode::EditBase => "change base",
        Mode::Remove => "remove",
        Mode::Picker => "lists",
        Mode::Message => "messages",
    }
}
