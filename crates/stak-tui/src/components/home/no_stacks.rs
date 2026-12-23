use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::detect::DetectedChain;

use crate::{
    action::Action,
    components::{
        Hit, Hits, Ui, chrome, fill, frame, header,
        key_hints::{self, Bound},
        plural, put,
        status_bar::{self, Toast},
        truncate, wrap,
    },
    config::Mode,
    model::{RepoData, short_dirs},
};

/// The choices on the no-stacks screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeOption {
    /// Adopt detected chain `n`.
    Adopt(usize),
    /// Detection found nothing; run it again.
    Detect,
    New,
    Import,
    Help,
}

/// A repository with no stacks yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoStacksUi {
    pub chains: Vec<DetectedChain>,
    pub selected: usize,
}

impl NoStacksUi {
    pub fn options(&self) -> Vec<HomeOption> {
        let mut options: Vec<HomeOption> = (0..self.chains.len()).map(HomeOption::Adopt).collect();
        if options.is_empty() {
            options.push(HomeOption::Detect);
        }
        options.extend([HomeOption::New, HomeOption::Import, HomeOption::Help]);
        options
    }

    pub fn option(&self) -> HomeOption {
        let options = self.options();
        options[self.selected.min(options.len() - 1)]
    }

    /// Selects the first detected chain, or the detect row.
    pub fn select_detect(&mut self) {
        self.selected = 0;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    data: &RepoData,
    state: &NoStacksUi,
    toast: Option<&Toast>,
    busy: Option<&str>,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let (head, body, status, keys) = chrome(area);
    let on = data
        .current_branch()
        .map_or_else(|| "detached HEAD".to_owned(), |b| format!("on {b}"));
    let fetched = match data.fetched {
        Some(at) => format!("fetched {}", stak_core::recent::ago(at, ui.now)),
        None => "never fetched".to_owned(),
    };
    let fetch = format!(" · {} fetch", ui.key(Mode::NoStacks, Action::Fetch));
    header::render(
        buf,
        head,
        ui,
        &[
            (&data.name, t.strong()),
            ("no stacks", t.dim()),
            (&on, t.dim()),
        ],
        &[(&fetched, t.dim()), (&fetch, t.dim())],
    );

    // Sidebar: the branches.
    let side_w = if body.width >= 120 { 30 } else { 0 };
    if side_w > 0 {
        let side = Rect::new(body.x, body.y, side_w, body.height);
        let inner = frame(buf, side, t.border(), Some(("Stacks", t.dim())));
        put(buf, inner, 2, 1, "No stacks yet", t.dim());
        put(buf, inner, 2, 4, "BRANCHES", t.dim());
        let in_chain = |b: &str| {
            state
                .chains
                .iter()
                .any(|c| c.branches.iter().any(|x| x == b))
        };
        for (i, branch) in data.branches.iter().enumerate() {
            let y = 5 + i as u16;
            if y + 1 >= inner.height {
                break;
            }
            let current = data.current_branch() == Some(branch.as_str());
            if current {
                put(buf, inner, 0, y, "●", t.accent());
            }
            let style = if current {
                t.strong()
            } else if in_chain(branch) || !stak_core::git::branch::looks_like_base(branch) {
                t.text()
            } else {
                t.dim()
            };
            put(
                buf,
                inner,
                2,
                y,
                &truncate(branch, usize::from(inner.width - 3)),
                style,
            );
        }
    }

    let main = Rect::new(body.x + side_w, body.y, body.width - side_w, body.height);
    let title = format!("{} has no stacks yet", data.name);
    let inner = frame(buf, main, t.accent(), Some((&title, t.accent_bold())));
    if inner.height < 10 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(4));
    let intro = "A stack is a chain of branches where each one builds on the one below it. Each branch gets its own PR, and new commits are merged upward through the chain, so nothing is ever rebased or force-pushed.";
    let mut y = 1;
    for line in wrap(intro, w).iter().take(2) {
        put(buf, inner, 2, y, line, t.dim());
        y += 1;
    }

    // A small picture of a stack: the first detected chain, or an example.
    let (base, names): (String, Vec<String>) = match state.chains.first() {
        Some(chain) => {
            let dirs = short_dirs(chain.branches.iter().map(String::as_str));
            (
                chain.base.clone(),
                chain
                    .branches
                    .iter()
                    .take(4)
                    .map(|b| dirs.short(b).to_owned())
                    .collect(),
            )
        }
        None => (
            "main".to_owned(),
            vec!["model".to_owned(), "api".to_owned(), "ui".to_owned()],
        ),
    };
    let dy = y + 1;
    let mut x = put(buf, inner, 4, dy, &base, t.strong());
    put(buf, inner, 4, dy + 1, "base", t.dim());
    let mut below = base.clone();
    let mut label_end: u16 = 4 + 5;
    for name in &names {
        let label = format!("PR → {below}");
        // Leave room for the label under the previous branch.
        let gap = usize::from(label_end.saturating_sub(x)).max(1);
        x = put(
            buf,
            inner,
            x,
            dy,
            &format!("{}──", " ".repeat(gap)),
            t.border(),
        );
        x = put(buf, inner, x, dy, "● ", t.accent());
        let at = x;
        x = put(buf, inner, x, dy, name, t.text());
        label_end = put(buf, inner, at, dy + 1, &label, t.dim()) + 1;
        below = name.clone();
    }

    put(buf, inner, 2, dy + 4, "START A STACK", t.dim());
    let mut y = dy + 5;
    let options = state.options();
    let selected = state.option();
    let adopt_key = ui.key(Mode::NoStacks, Action::Select);

    // Detect.
    let detect_key = ui.key(Mode::NoStacks, Action::Detect);
    let detect_rows = if state.chains.is_empty() {
        2
    } else {
        2 + state.chains.len() as u16 * 2
    };
    let detect_selected = matches!(selected, HomeOption::Adopt(_) | HomeOption::Detect);
    if detect_selected {
        fill(buf, inner, 0, y, inner.width, detect_rows + 1, t.selected());
        for r in 0..=detect_rows {
            put(buf, inner, 0, y + r, "▌", t.accent_bold());
        }
    }
    let x = put(buf, inner, 2, y, &format!(" {detect_key} "), t.key());
    let x = put(
        buf,
        inner,
        x + 1,
        y,
        "Detect stacks from your branches",
        t.strong(),
    );
    put(buf, inner, x + 3, y, "recommended", t.ok());
    if state.chains.is_empty() {
        put(
            buf,
            inner,
            6,
            y + 1,
            &truncate(
                "No chains found yet: each branch needs to contain the one below it.",
                w.saturating_sub(4),
            ),
            t.dim(),
        );
        hits.add(Rect::new(inner.x, inner.y + y, inner.width, 2), Hit::Row(0));
    } else {
        put(
            buf,
            inner,
            6,
            y + 1,
            &format!(
                "Found {} that already {} like a stack:",
                plural(state.chains.len(), "chain", "chains"),
                if state.chains.len() == 1 {
                    "looks"
                } else {
                    "look"
                }
            ),
            t.dim(),
        );
        for (i, chain) in state.chains.iter().enumerate() {
            let cy = y + 2 + i as u16 * 2;
            let summary = chain.summary();
            let path_w = w.saturating_sub(summary.len() + 8);
            let mark = if selected == HomeOption::Adopt(i) {
                "▸ "
            } else {
                "  "
            };
            put(buf, inner, 6, cy, mark, t.accent());
            put(
                buf,
                inner,
                8,
                cy,
                &truncate(&chain.path(), path_w),
                t.text(),
            );
            crate::components::put_right(buf, inner, inner.width - 2, cy, &summary, t.dim());
            if selected == HomeOption::Adopt(i) {
                let button = format!(" {adopt_key} adopt as \"{}\" ", chain.suggested_name);
                let bx = put(buf, inner, 8, cy + 1, &button, t.filled(t.accent));
                let note = if chain.pr_bases_differ.is_empty() {
                    "nothing is rewritten".to_owned()
                } else {
                    "nothing is rewritten; only PR bases that differ get updated".to_owned()
                };
                put(
                    buf,
                    inner,
                    bx + 2,
                    cy + 1,
                    &truncate(&note, w.saturating_sub(usize::from(bx) + 2)),
                    t.dim(),
                );
            }
            hits.add(
                Rect::new(inner.x, inner.y + cy, inner.width, 2),
                Hit::Row(i),
            );
        }
    }
    y += detect_rows + 2;

    let rest = [
        (
            HomeOption::New,
            Action::NewStack,
            "New stack from the current branch".to_owned(),
            match data.current_branch() {
                Some(b) => format!(
                    "Starts with {b} on top of the main branch. Add branches above it as you go."
                ),
                None => "Check out a branch first.".to_owned(),
            },
        ),
        (
            HomeOption::Import,
            Action::Import,
            "Import from GitHub".to_owned(),
            "Finds open PRs whose base is another PR's branch and rebuilds the chain locally."
                .to_owned(),
        ),
        (
            HomeOption::Help,
            Action::Help,
            "How stacks work".to_owned(),
            "Merging upward, syncing, conflicts, and what Finish pushes.".to_owned(),
        ),
    ];
    for (option, action, label, note) in rest {
        if y + 2 > inner.height {
            break;
        }
        let index = options.iter().position(|o| *o == option).unwrap_or(0);
        if selected == option {
            fill(buf, inner, 0, y, inner.width, 2, t.selected());
            put(buf, inner, 0, y, "▌", t.accent_bold());
            put(buf, inner, 0, y + 1, "▌", t.accent_bold());
        }
        let x = put(
            buf,
            inner,
            2,
            y,
            &format!(" {} ", ui.key(Mode::NoStacks, action)),
            t.key(),
        );
        put(
            buf,
            inner,
            x + 1,
            y,
            &label,
            if selected == option {
                t.strong()
            } else {
                t.text()
            },
        );
        put(
            buf,
            inner,
            6,
            y + 1,
            &truncate(&note, w.saturating_sub(4)),
            t.dim(),
        );
        hits.add(
            Rect::new(inner.x, inner.y + y, inner.width, 2),
            Hit::Row(index),
        );
        y += 3;
    }

    let current = data.current_branch().unwrap_or("detached");
    let upstream = data
        .upstream
        .map(|(a, b)| format!("↑{a} ↓{b}  "))
        .unwrap_or_default();
    let found = format!(
        "· no stacks · {} detected",
        plural(state.chains.len(), "chain", "chains")
    );
    let remote = format!("merge-up · {}", data.remote_label());
    status_bar::render(
        buf,
        status,
        ui,
        t.bar(),
        &[
            (current, t.accent()),
            ("  ", t.dim()),
            (&upstream, t.dim()),
            (&found, t.dim()),
        ],
        &[(&remote, t.dim())],
        toast,
        busy,
    );
    key_hints::render(
        buf,
        keys,
        ui,
        Mode::NoStacks,
        &[
            Bound(&[Action::Detect], "detect"),
            Bound(&[Action::NewStack], "new stack"),
            Bound(&[Action::Import], "import"),
            Bound(&[Action::Up, Action::Down], "select"),
            Bound(&[Action::Select], "adopt"),
            Bound(&[Action::Help], "help"),
            Bound(&[Action::Quit], "quit"),
        ],
    );
}
