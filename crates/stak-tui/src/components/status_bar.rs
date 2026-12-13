use ratatui::{buffer::Buffer, layout::Rect, style::Style};

use super::{Ui, fill, put, put_spans, width};

/// What the status line can show over the screen's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Warn,
    Error,
}

impl Toast {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Info,
            text: text.into(),
        }
    }
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Ok,
            text: text.into(),
        }
    }
    pub fn warn(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Warn,
            text: text.into(),
        }
    }
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Error,
            text: text.into(),
        }
    }
}

/// The status line above the key hints. A toast, if any, replaces the
/// middle, and a running job shows on the right.
#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    background: Style,
    left: &[(&str, Style)],
    right: &[(&str, Style)],
    toast: Option<&Toast>,
    busy: Option<&str>,
) {
    if area.height == 0 {
        return;
    }
    fill(buf, area, 0, 0, area.width, 1, background);
    let x = match toast {
        Some(toast) => {
            let t = ui.theme;
            let (icon, style) = match toast.kind {
                ToastKind::Info => ("·", t.text()),
                ToastKind::Ok => ("✓", t.ok()),
                ToastKind::Warn => ("▲", t.warn()),
                ToastKind::Error => ("✗", t.err()),
            };
            let x = put(buf, area, 1, 0, icon, style);
            put(buf, area, x + 1, 0, &toast.text, style)
        }
        None => put_spans(buf, area, 1, 0, left),
    };
    let right: Vec<(&str, Style)> = match busy {
        Some(label) => vec![("⟳ ", ui.theme.accent()), (label, ui.theme.dim())],
        None => right.to_vec(),
    };
    let right_width: usize = right.iter().map(|(t, _)| width(t)).sum();
    let start = area.width.saturating_sub(right_width as u16 + 1);
    if start > x + 1 {
        put_spans(buf, area, start, 0, &right);
    }
}
