use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};
use stak_core::sync::CommitProposal;

use super::{
    Hit, Hits, Ui, clear, dialog, frame, key_button,
    key_hints::{self, Bound, Raw},
    put, truncate, wrap,
};
use crate::{action::Action, config::Mode};

/// The commit prompt once every conflict is fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitUi {
    pub proposal: CommitProposal,
    pub message: TextArea,
    /// Typing goes into the message.
    pub editing: bool,
    pub always_default: bool,
    pub error: Option<String>,
}

impl CommitUi {
    pub fn new(proposal: CommitProposal, always_default: bool) -> Self {
        Self {
            message: TextArea::new(&proposal.message),
            proposal,
            editing: false,
            always_default,
            error: None,
        }
    }

    /// The message to commit with, or `None` for the proposed one.
    pub fn edited_message(&self) -> Option<String> {
        let text = self.message.text();
        (text.trim_end() != self.proposal.message.trim_end()).then_some(text)
    }

    /// A key while editing. Returns false when editing ends.
    pub fn edit_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.editing = false,
            _ => self.message.key(key),
        }
    }
}

/// A small multi-line text editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextArea {
    pub lines: Vec<String>,
    /// (line, character) of the cursor.
    pub cursor: (usize, usize),
}

impl TextArea {
    pub fn new(text: &str) -> Self {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let first = lines[0].chars().count();
        Self {
            lines,
            cursor: (0, first),
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn set_text(&mut self, text: &str) {
        *self = Self::new(text);
    }

    fn byte(&self) -> usize {
        let (row, col) = self.cursor;
        self.lines[row]
            .char_indices()
            .nth(col)
            .map_or(self.lines[row].len(), |(i, _)| i)
    }

    pub fn insert(&mut self, text: &str) {
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.newline();
            }
            let at = self.byte();
            self.lines[self.cursor.0].insert_str(at, part);
            self.cursor.1 += part.chars().count();
        }
    }

    fn newline(&mut self) {
        let at = self.byte();
        let rest = self.lines[self.cursor.0].split_off(at);
        self.lines.insert(self.cursor.0 + 1, rest);
        self.cursor = (self.cursor.0 + 1, 0);
    }

    pub fn key(&mut self, key: KeyEvent) {
        let (row, col) = self.cursor;
        let len = |s: &Self, r: usize| s.lines[r].chars().count();
        match key.code {
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.insert(&c.to_string());
            }
            KeyCode::Enter => self.newline(),
            KeyCode::Backspace if col > 0 => {
                self.cursor.1 -= 1;
                let at = self.byte();
                self.lines[row].remove(at);
            }
            KeyCode::Backspace if row > 0 => {
                let line = self.lines.remove(row);
                self.cursor = (row - 1, len(self, row - 1));
                self.lines[row - 1].push_str(&line);
            }
            KeyCode::Delete if col < len(self, row) => {
                let at = self.byte();
                self.lines[row].remove(at);
            }
            KeyCode::Delete if row + 1 < self.lines.len() => {
                let next = self.lines.remove(row + 1);
                self.lines[row].push_str(&next);
            }
            KeyCode::Left if col > 0 => self.cursor.1 -= 1,
            KeyCode::Left if row > 0 => self.cursor = (row - 1, len(self, row - 1)),
            KeyCode::Right if col < len(self, row) => self.cursor.1 += 1,
            KeyCode::Right if row + 1 < self.lines.len() => self.cursor = (row + 1, 0),
            KeyCode::Up if row > 0 => self.cursor = (row - 1, col.min(len(self, row - 1))),
            KeyCode::Down if row + 1 < self.lines.len() => {
                self.cursor = (row + 1, col.min(len(self, row + 1)));
            }
            KeyCode::Home => self.cursor.1 = 0,
            KeyCode::End => self.cursor.1 = len(self, row),
            _ => {}
        }
    }
}

pub fn render(
    buf: &mut Buffer,
    area: Rect,
    keys_area: Rect,
    ui: &Ui,
    commit: &CommitUi,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let inner = dialog(
        buf,
        area,
        t,
        86,
        24,
        "Commit merge",
        t.accent_bold(),
        t.accent(),
    );
    if inner.height < 12 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(4));
    put(buf, inner, 2, 1, "✓ All conflicts resolved", t.ok_bold());
    let text = format!(
        "The merge into {} isn't committed yet. Commit it with this message, or edit it first.",
        commit.proposal.step.into
    );
    for (i, line) in wrap(&text, w).iter().take(2).enumerate() {
        put(buf, inner, 2, 2 + i as u16, line, t.text());
    }

    // The message box.
    let box_h = inner.height.saturating_sub(15).clamp(3, 9);
    let rect = Rect::new(
        inner.x + 2,
        inner.y + 5,
        inner.width.saturating_sub(4),
        box_h,
    );
    clear(buf, rect, t.input());
    let border = if commit.editing {
        t.accent()
    } else {
        t.border()
    };
    let text_area = frame(buf, rect, border, Some(("message", t.dim())));
    let rows = usize::from(text_area.height);
    let first = commit
        .message
        .cursor
        .0
        .saturating_sub(rows.saturating_sub(1));
    let text_w = usize::from(text_area.width.saturating_sub(2));
    for (row, (i, line)) in commit
        .message
        .lines
        .iter()
        .enumerate()
        .skip(first)
        .take(rows)
        .enumerate()
    {
        let style = if commit.editing || i == 0 {
            t.text()
        } else {
            t.dim()
        };
        put(
            buf,
            text_area,
            1,
            row as u16,
            &truncate(line, text_w),
            style,
        );
        if commit.editing && i == commit.message.cursor.0 {
            let col = commit.message.lines[i]
                .chars()
                .take(commit.message.cursor.1)
                .collect::<String>();
            let x = 1 + super::width(&col) as u16;
            put(
                buf,
                text_area,
                x.min(text_area.width.saturating_sub(1)),
                row as u16,
                "█",
                t.accent(),
            );
        }
    }

    let y = 5 + box_h + 1;
    put(
        buf,
        inner,
        2,
        y,
        &format!(
            "staged   {} resolved · {} merged cleanly",
            commit.proposal.conflicted_files.len(),
            commit.proposal.merged_cleanly
        ),
        t.dim(),
    );
    let [a, b] = &commit.proposal.parents;
    put(
        buf,
        inner,
        2,
        y + 1,
        &format!("parents  {a} + {b}"),
        t.dim(),
    );
    let check = if commit.always_default { "[x]" } else { "[ ]" };
    put(
        buf,
        inner,
        2,
        y + 3,
        &format!("{check} always use the default message without asking"),
        t.dim(),
    );
    hits.add(
        Rect::new(inner.x + 2, inner.y + y + 3, 52, 1),
        Hit::Button(Action::ToggleOption),
    );
    if let Some(error) = &commit.error {
        put(
            buf,
            inner,
            2,
            y + 4,
            &truncate(&format!("✗ {error}"), w),
            t.err(),
        );
    }

    let by = inner.height - 2;
    let commit_label = format!(" {} commit ", ui.key(Mode::Commit, Action::Select));
    let cw = super::width(&commit_label) as u16;
    let cx = inner.width.saturating_sub(cw + 2);
    put(buf, inner, cx, by, &commit_label, t.filled(t.accent));
    hits.add(
        Rect::new(inner.x + cx, inner.y + by, cw, 1),
        Hit::Button(Action::Select),
    );
    let editor = format!("{} ", ui.key(Mode::Commit, Action::OpenEditor));
    let ex = cx.saturating_sub(super::width(&editor) as u16 + 11);
    let end = key_button(
        buf,
        inner,
        ex,
        by,
        t,
        editor.trim_end(),
        "$EDITOR",
        t.text(),
    );
    hits.add(
        Rect::new(inner.x + ex, inner.y + by, end - ex, 1),
        Hit::Button(Action::OpenEditor),
    );
    let back = ui.key(Mode::Commit, Action::Back);
    let bx = ex.saturating_sub(super::width(&back) as u16 + 10);
    key_button(buf, inner, bx, by, t, &back, "back", t.text());
    hits.add(
        Rect::new(inner.x + bx, inner.y + by, 9, 1),
        Hit::Button(Action::Back),
    );

    clear(buf, keys_area, t.base());
    if commit.editing {
        key_hints::render(
            buf,
            keys_area,
            ui,
            Mode::Commit,
            &[
                Raw("esc", "done editing"),
                Raw("⏎", "new line"),
                Raw("←→↑↓", "move"),
            ],
        );
    } else {
        key_hints::render(
            buf,
            keys_area,
            ui,
            Mode::Commit,
            &[
                Bound(&[Action::Select], "commit & continue"),
                Raw("type", "edit message"),
                Bound(&[Action::OpenEditor], "open in $EDITOR"),
                Bound(&[Action::ToggleOption], "toggle"),
                Bound(&[Action::Back], "back to files"),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn edits_text() {
        let mut area = TextArea::new("Merge a\n\nConflicts:");
        assert_eq!(area.cursor, (0, 7));
        area.key(key(KeyCode::Char('!')));
        area.key(key(KeyCode::Down));
        area.key(key(KeyCode::Down));
        area.key(key(KeyCode::Home));
        area.key(key(KeyCode::Backspace));
        assert_eq!(area.text(), "Merge a!\nConflicts:");
        area.key(key(KeyCode::Enter));
        assert_eq!(area.text(), "Merge a!\n\nConflicts:");
        area.insert("x\ny");
        assert_eq!(area.text(), "Merge a!\n\nx\nyConflicts:");
    }

    #[test]
    fn an_unchanged_message_uses_the_proposal() {
        let proposal = CommitProposal {
            step: stak_core::sync::MergeStep::new("a", "b"),
            message: "Merge branch 'a' into b".into(),
            conflicted_files: vec![],
            merged_cleanly: 0,
            parents: ["1".into(), "2".into()],
        };
        let mut ui = CommitUi::new(proposal, false);
        assert_eq!(ui.edited_message(), None);
        ui.message.insert(" now");
        assert_eq!(
            ui.edited_message().as_deref(),
            Some("Merge branch 'a' into b now")
        );
    }
}
