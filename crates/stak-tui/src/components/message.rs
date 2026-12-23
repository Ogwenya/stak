use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::{
    Ui, dialog,
    key_hints::{self, Bound},
    put, truncate, wrap,
};
use crate::{action::Action, config::Mode};

/// A dialog that only shows text, like Finish's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageUi {
    pub title: String,
    pub tone: Tone,
    pub lines: Vec<(Tone, String)>,
    pub scroll: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Dim,
    Good,
    Warn,
    Bad,
    Heading,
}

impl MessageUi {
    pub fn new(title: impl Into<String>, tone: Tone, lines: Vec<(Tone, String)>) -> Self {
        Self {
            title: title.into(),
            tone,
            lines,
            scroll: 0,
        }
    }
}

fn style(ui: &Ui, tone: Tone) -> Style {
    let t = ui.theme;
    match tone {
        Tone::Plain => t.text(),
        Tone::Dim => t.dim(),
        Tone::Good => t.ok(),
        Tone::Warn => t.warn(),
        Tone::Bad => t.err(),
        Tone::Heading => t.dim(),
    }
}

pub fn render(buf: &mut Buffer, area: Rect, keys_area: Rect, ui: &Ui, msg: &MessageUi) {
    let t = ui.theme;
    let width = 80u16.min(area.width.saturating_sub(4));
    let text_w = usize::from(width.saturating_sub(6));
    let mut lines: Vec<(Tone, String)> = Vec::new();
    for (tone, line) in &msg.lines {
        for part in wrap(line, text_w) {
            lines.push((*tone, part));
        }
    }
    let h = (lines.len() as u16 + 5).min(area.height.saturating_sub(2));
    let (title_style, border) = match msg.tone {
        Tone::Good => (t.ok_bold(), t.ok()),
        Tone::Warn => (t.warn_bold(), t.warn()),
        Tone::Bad => (t.err_bold(), t.err()),
        _ => (t.accent_bold(), t.accent()),
    };
    let inner = dialog(buf, area, t, width, h, &msg.title, title_style, border);
    let room = usize::from(inner.height.saturating_sub(3));
    let scroll = msg.scroll.min(lines.len().saturating_sub(room));
    for (row, (tone, line)) in lines.iter().skip(scroll).take(room).enumerate() {
        put(
            buf,
            inner,
            2,
            1 + row as u16,
            &truncate(line, text_w),
            style(ui, *tone),
        );
    }
    if lines.len() > room + scroll {
        put(buf, inner, 2, inner.height - 1, "↓ more", t.dim());
    }
    super::clear(buf, keys_area, t.base());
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
