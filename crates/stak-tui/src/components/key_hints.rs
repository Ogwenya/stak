use ratatui::{buffer::Buffer, layout::Rect};

use super::{Ui, put};
use crate::{action::Action, config::Mode};

/// One entry in the hint bar.
pub enum Hint<'a> {
    /// The keys bound to these actions, so a rebound key shows as bound.
    Bound(&'a [Action], &'a str),
    /// A fixed key name, for things that aren't bindings, like "type".
    Raw(&'a str, &'a str),
}

pub use Hint::{Bound, Raw};

/// The bottom line: each key, then what it does.
pub fn render(buf: &mut Buffer, area: Rect, ui: &Ui, mode: Mode, hints: &[Hint]) {
    if area.height == 0 {
        return;
    }
    let mut items: Vec<(String, &str)> = hints
        .iter()
        .filter_map(|hint| match hint {
            Hint::Bound(actions, label) => ui.keys.keys_for(mode, actions).map(|k| (k, *label)),
            Hint::Raw(key, label) => Some(((*key).to_owned(), *label)),
        })
        .collect();
    // When they don't fit, drop hints from the middle: the first ones are the
    // screen's main actions and the last are help and quit.
    let width = |items: &[(String, &str)]| -> usize {
        items
            .iter()
            .map(|(k, l)| super::width(k) + super::width(l) + 5)
            .sum()
    };
    while width(&items) > usize::from(area.width) && items.len() > 3 {
        items.remove(items.len() - 3);
    }
    let mut x = 0;
    for (key, label) in items {
        x = put(buf, area, x, 0, &format!(" {key} "), ui.theme.key());
        x = put(buf, area, x, 0, &format!(" {label}  "), ui.theme.dim());
    }
}
