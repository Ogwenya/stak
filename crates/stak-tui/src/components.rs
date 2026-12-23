pub mod commit;
pub mod edit_base;
pub mod header;
pub mod help;
pub mod home;
pub mod key_hints;
pub mod message;
pub mod picker;
pub mod prompt;
pub mod remove;
pub mod reorder;
pub mod stack;
pub mod status_bar;
pub mod sync;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
};

use crate::{
    action::Action,
    config::{KeyBindings, Mode},
    theme::Theme,
};

/// What every component needs to draw.
pub struct Ui<'a> {
    pub theme: &'a Theme,
    pub keys: &'a KeyBindings,
    /// Seconds since 1970, for "2 min ago".
    pub now: u64,
}

impl Ui<'_> {
    /// The key bound to `action` in `mode`, or "?" if none is.
    pub fn key(&self, mode: Mode, action: Action) -> String {
        self.keys
            .key_for(mode, action)
            .unwrap_or_else(|| "?".to_owned())
    }
}

/// Something on screen a mouse click can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Sidebar(usize),
    Branch(usize),
    /// A row in a home screen or dialog list.
    Row(usize),
    File(usize),
    Button(Action),
}

/// Clickable areas, collected while drawing.
#[derive(Debug, Default)]
pub struct Hits(pub Vec<(Rect, Hit)>);

impl Hits {
    pub fn add(&mut self, area: Rect, hit: Hit) {
        if area.width > 0 && area.height > 0 {
            self.0.push((area, hit));
        }
    }

    pub fn at(&self, x: u16, y: u16) -> Option<Hit> {
        // Later areas are drawn on top.
        self.0
            .iter()
            .rev()
            .find(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
            .map(|(_, h)| *h)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Writes `text` at (`x`, `y`) inside `area`, clipped to its right edge.
/// Returns the column after the text.
pub fn put(buf: &mut Buffer, area: Rect, x: u16, y: u16, text: &str, style: Style) -> u16 {
    if y >= area.height || x >= area.width {
        return x;
    }
    let max = usize::from(area.width - x);
    let (end, _) = buf.set_stringn(area.x + x, area.y + y, text, max, style);
    end - area.x
}

/// Writes styled pieces one after another.
pub fn put_spans(buf: &mut Buffer, area: Rect, x: u16, y: u16, spans: &[(&str, Style)]) -> u16 {
    let mut cx = x;
    for (text, style) in spans {
        cx = put(buf, area, cx, y, text, *style);
    }
    cx
}

/// Writes `text` so it ends at column `right` (exclusive).
pub fn put_right(
    buf: &mut Buffer,
    area: Rect,
    right: u16,
    y: u16,
    text: &str,
    style: Style,
) -> u16 {
    let width = width(text) as u16;
    let x = right.saturating_sub(width);
    put(buf, area, x, y, text, style);
    x
}

/// Sets the background (and other set parts) of a row range.
pub fn fill(buf: &mut Buffer, area: Rect, x: u16, y: u16, w: u16, h: u16, style: Style) {
    let rect = Rect::new(area.x + x, area.y + y, w, h).intersection(area);
    buf.set_style(rect, style);
}

/// Blanks a rectangle and gives it `style`.
pub fn clear(buf: &mut Buffer, rect: Rect, style: Style) {
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_style(style);
            }
        }
    }
}

/// Dims everything in `rect`, for the screen behind a dialog.
pub fn shade(buf: &mut Buffer, rect: Rect, theme: &Theme) {
    let style = theme.shaded();
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.modifier = Modifier::empty();
                cell.bg = theme.bg;
                cell.set_style(style);
            }
        }
    }
}

/// A rounded box with an optional title, like "╭─ Stacks ──╮". Returns the
/// area inside the border.
pub fn frame(buf: &mut Buffer, rect: Rect, border: Style, title: Option<(&str, Style)>) -> Rect {
    if rect.width < 2 || rect.height < 2 {
        return Rect::default();
    }
    let w = usize::from(rect.width);
    let top = format!("╭{}╮", "─".repeat(w - 2));
    let bottom = format!("╰{}╯", "─".repeat(w - 2));
    buf.set_string(rect.x, rect.y, &top, border);
    buf.set_string(rect.x, rect.bottom() - 1, &bottom, border);
    for y in rect.y + 1..rect.bottom() - 1 {
        buf.set_string(rect.x, y, "│", border);
        buf.set_string(rect.right() - 1, y, "│", border);
    }
    if let Some((title, style)) = title {
        if rect.width > 6 {
            let text = format!(" {} ", truncate(title, w.saturating_sub(6)));
            buf.set_string(rect.x + 2, rect.y, &text, style);
        }
    }
    Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2)
}

/// A centred rectangle of at most `w`×`h` inside `area`.
pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// Shades the screen and draws an empty dialog box. Returns its inside.
#[allow(clippy::too_many_arguments)]
pub fn dialog(
    buf: &mut Buffer,
    area: Rect,
    theme: &Theme,
    w: u16,
    h: u16,
    title: &str,
    title_style: Style,
    border: Style,
) -> Rect {
    shade(buf, area, theme);
    let rect = centered(area, w, h);
    clear(buf, rect, theme.dialog());
    frame(buf, rect, border, Some((title, title_style)))
}

/// A key chip, " s ", followed by its label, " sync". Returns the next column.
#[allow(clippy::too_many_arguments)]
pub fn key_button(
    buf: &mut Buffer,
    area: Rect,
    x: u16,
    y: u16,
    theme: &Theme,
    key: &str,
    label: &str,
    label_style: Style,
) -> u16 {
    let x = put(buf, area, x, y, &format!(" {key} "), theme.key());
    put(buf, area, x, y, &format!(" {label}"), label_style)
}

/// The number of columns `text` takes.
pub fn width(text: &str) -> usize {
    Line::from(text).width()
}

/// Cuts `text` to `max` columns, ending with "…" when it was longer.
pub fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = width(&ch.to_string());
        if used + w > max - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Breaks `text` into lines of at most `max` columns, at spaces.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && width(&line) + 1 + width(word) > max {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}

/// "1 branch", "3 branches".
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "one", "two", … for small counts, digits after ten.
pub fn number_word(n: usize) -> String {
    const WORDS: [&str; 11] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    WORDS
        .get(n)
        .map_or_else(|| n.to_string(), |w| (*w).to_owned())
}

/// Splits the screen into header, body, status line and key hints.
pub fn chrome(area: Rect) -> (Rect, Rect, Rect, Rect) {
    let h = area.height;
    if h < 4 {
        return (Rect::default(), area, Rect::default(), Rect::default());
    }
    let header = Rect::new(area.x, area.y, area.width, 1);
    let body = Rect::new(area.x, area.y + 1, area.width, h - 3);
    let status = Rect::new(area.x, area.y + h - 2, area.width, 1);
    let keys = Rect::new(area.x, area.y + h - 1, area.width, 1);
    (header, body, status, keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_with_an_ellipsis() {
        assert_eq!(truncate("feat/checkout-ui", 20), "feat/checkout-ui");
        assert_eq!(truncate("feat/checkout-ui", 8), "feat/ch…");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(
            wrap("checkout-ui already has the commits", 16),
            vec!["checkout-ui", "already has the", "commits"]
        );
    }
}
