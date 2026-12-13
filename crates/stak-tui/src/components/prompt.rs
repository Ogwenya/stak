use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};

use super::{
    Ui, clear, dialog, frame,
    key_hints::{self, Raw},
    put, truncate,
};
use crate::config::Mode;

/// What a typed answer is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    NewStack,
    AddBranch,
    OpenPath,
}

/// One line of input with a cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Input {
    pub text: String,
    /// In characters.
    pub cursor: usize,
}

impl Input {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.chars().count(),
        }
    }

    fn byte(&self) -> usize {
        self.text
            .char_indices()
            .nth(self.cursor)
            .map_or(self.text.len(), |(i, _)| i)
    }

    pub fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        let at = self.byte();
        self.text.insert_str(at, &text);
        self.cursor += text.chars().count();
    }

    pub fn set(&mut self, text: &str) {
        *self = Self::new(text);
    }

    /// Handles an editing key. Returns false for keys it doesn't use.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let len = self.text.chars().count();
        match key.code {
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => self.set(""),
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.insert(&c.to_string());
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                let at = self.byte();
                self.text.remove(at);
            }
            KeyCode::Delete if self.cursor < len => {
                let at = self.byte();
                self.text.remove(at);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            KeyCode::Backspace | KeyCode::Delete => {}
            _ => return false,
        }
        true
    }

    /// Draws the text with a block cursor, scrolled to keep it in view.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        buf: &mut Buffer,
        area: Rect,
        x: u16,
        y: u16,
        w: u16,
        ui: &Ui,
        focused: bool,
    ) {
        let t = ui.theme;
        let w = usize::from(w.max(2));
        let chars: Vec<char> = self.text.chars().collect();
        let first = self.cursor.saturating_sub(w - 1);
        let shown: String = chars.iter().skip(first).take(w - 1).collect();
        let end = put(buf, area, x, y, &shown, t.text());
        if focused {
            let cx = x + (self.cursor - first) as u16;
            let under = chars
                .get(self.cursor)
                .map_or(" ".to_owned(), |c| c.to_string());
            put(buf, area, cx, y, &under, t.filled(t.accent));
        }
        let _ = end;
    }
}

/// Asking for one line of text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptUi {
    pub purpose: Purpose,
    pub title: String,
    pub label: String,
    pub input: Input,
    /// Folder suggestions shown under the input after tab.
    pub completions: Vec<String>,
    pub error: Option<String>,
}

impl PromptUi {
    pub fn new(purpose: Purpose, title: &str, label: &str, text: &str) -> Self {
        Self {
            purpose,
            title: title.to_owned(),
            label: label.to_owned(),
            input: Input::new(text),
            completions: Vec::new(),
            error: None,
        }
    }

    pub fn completes_paths(&self) -> bool {
        self.purpose == Purpose::OpenPath
    }
}

pub fn render(buf: &mut Buffer, area: Rect, keys_area: Rect, ui: &Ui, prompt: &PromptUi) {
    let t = ui.theme;
    let extra = prompt.completions.len().min(8) as u16;
    let h = 10 + extra + u16::from(prompt.error.is_some());
    let inner = dialog(
        buf,
        area,
        t,
        72,
        h,
        &prompt.title,
        t.accent_bold(),
        t.accent(),
    );
    if inner.height < 5 {
        return;
    }
    let w = inner.width.saturating_sub(4);
    put(
        buf,
        inner,
        2,
        1,
        &truncate(&prompt.label, usize::from(w)),
        t.text(),
    );
    let rect = Rect::new(inner.x + 2, inner.y + 2, w, 3);
    clear(buf, rect, t.input());
    let field = frame(buf, rect, t.accent(), None);
    prompt
        .input
        .render(buf, field, 1, 0, field.width.saturating_sub(2), ui, true);
    let mut y = 6;
    if let Some(error) = &prompt.error {
        put(
            buf,
            inner,
            2,
            y,
            &truncate(&format!("✗ {error}"), usize::from(w)),
            t.err(),
        );
        y += 1;
    }
    for completion in prompt.completions.iter().take(8) {
        put(
            buf,
            inner,
            4,
            y,
            &truncate(completion, usize::from(w - 2)),
            t.dim(),
        );
        y += 1;
    }
    clear(buf, keys_area, t.base());
    let mut hints = vec![Raw("⏎", "ok"), Raw("esc", "cancel")];
    if prompt.completes_paths() {
        hints.insert(1, Raw("tab", "complete"));
    }
    key_hints::render(buf, keys_area, ui, Mode::Picker, &hints);
}
