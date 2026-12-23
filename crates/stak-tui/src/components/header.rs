use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::{Ui, fill, put_spans, width};

/// The top bar: where you are on the left, state on the right.
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    left: &[(&str, Style)],
    right: &[(&str, Style)],
) {
    if area.height == 0 {
        return;
    }
    fill(buf, area, 0, 0, area.width, 1, ui.theme.bar());
    let mut pieces: Vec<(&str, Style)> = Vec::new();
    for (i, piece) in left.iter().enumerate() {
        if i > 0 {
            pieces.push((" · ", ui.theme.dim()));
        }
        pieces.push(*piece);
    }
    put_spans(buf, area, 1, 0, &pieces);
    let right_width: usize = right.iter().map(|(t, _)| width(t)).sum();
    let mut x = area.width.saturating_sub(right_width as u16 + 1);
    for (text, style) in right {
        x = super::put(buf, area, x, 0, text, *style);
    }
}
