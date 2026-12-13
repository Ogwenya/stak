use ratatui::{buffer::Buffer, layout::Rect};

use super::{Focus, StackUi};
use crate::{
    action::Action,
    components::{Hit, Hits, Ui, fill, frame, put, put_right, truncate},
    config::Mode,
    model::RepoData,
};

/// The stacks in this repository, then the branches in none of them.
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    data: &RepoData,
    state: &StackUi,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let focused = state.focus == Focus::Sidebar;
    let border = if focused { t.accent() } else { t.border() };
    let inner = frame(
        buf,
        area,
        border,
        Some(("Stacks", if focused { t.accent_bold() } else { t.dim() })),
    );
    if inner.height < 3 {
        return;
    }
    let w = inner.width;
    let name_w = usize::from(w.saturating_sub(9));
    let bottom = inner.height.saturating_sub(2);

    let mut y = 1;
    for (i, stack) in data.stacks.iter().enumerate() {
        if y >= bottom {
            break;
        }
        let selected = i == state.stack;
        if selected {
            if focused {
                fill(buf, inner, 0, y, w, 1, t.selected());
            }
            put(buf, inner, 0, y, "▌", t.accent());
        }
        let style = if selected { t.strong() } else { t.text() };
        put(
            buf,
            inner,
            2,
            y,
            &truncate(&stack.stack.name, name_w),
            style,
        );
        let out = stack.out_of_sync();
        let (badge, badge_style) = if stack.status.is_err() || stack.has_missing() {
            ("✗".to_owned(), t.err_bold())
        } else if out > 0 {
            (out.to_string(), t.warn_bold())
        } else if stack.is_local() {
            ("local".to_owned(), t.dim())
        } else {
            ("✓".to_owned(), t.ok())
        };
        put_right(buf, inner, w - 2, y, &badge, badge_style);
        hits.add(Rect::new(inner.x, inner.y + y, w, 1), Hit::Sidebar(i));
        y += 1;
    }

    let others = data.other_branches();
    if !others.is_empty() && y + 3 < bottom {
        y += 1;
        put(buf, inner, 2, y, "OTHER BRANCHES", t.dim());
        y += 1;
        for branch in others {
            if y >= bottom {
                break;
            }
            let current = data.current_branch() == Some(branch);
            if current {
                put(buf, inner, 0, y, "●", t.accent());
            }
            put(
                buf,
                inner,
                2,
                y,
                &truncate(branch, usize::from(w.saturating_sub(3))),
                if current { t.text() } else { t.dim() },
            );
            y += 1;
        }
    }

    let new = format!("{}  new stack", ui.key(Mode::Stack, Action::NewStack));
    put(buf, inner, 2, inner.height - 2, &new, t.dim());
}
