use ratatui::{buffer::Buffer, layout::Rect};
use stak_core::github::{RepoSlug, import::ImportedChain};

use super::{
    Hit, Hits, Ui, clear, dialog, fill, frame,
    key_hints::{self, Raw},
    plural,
    prompt::Input,
    put, truncate,
};
use crate::config::Mode;

/// Loading, loaded, or failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// Cloning: type owner/name or a URL, or pick one of your repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneUi {
    pub input: Input,
    pub repos: Load<Vec<RepoSlug>>,
    pub selected: usize,
    /// Where the clone goes.
    pub into: String,
}

impl CloneUi {
    pub fn new(into: String, repos: Load<Vec<RepoSlug>>) -> Self {
        Self {
            input: Input::default(),
            repos,
            selected: 0,
            into,
        }
    }

    /// Your repositories that match what's typed.
    pub fn matches(&self) -> Vec<String> {
        let Load::Ready(repos) = &self.repos else {
            return Vec::new();
        };
        let filter = self.input.text.trim().to_lowercase();
        repos
            .iter()
            .map(|r| format!("{}/{}", r.owner, r.name))
            .filter(|name| name.to_lowercase().contains(&filter))
            .collect()
    }

    /// What ⏎ clones: the highlighted repository, or else the typed text.
    pub fn choice(&self) -> Option<String> {
        let typed = self.input.text.trim();
        if typed.contains(':') || typed.starts_with("https") {
            return Some(typed.to_owned());
        }
        self.matches()
            .get(self.selected)
            .cloned()
            .or_else(|| (!typed.is_empty()).then(|| typed.to_owned()))
    }
}

/// Stacks found in open PRs, to rebuild locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportUi {
    pub chains: Load<Vec<ImportedChain>>,
    pub selected: usize,
}

pub fn render_clone(
    buf: &mut Buffer,
    area: Rect,
    keys_area: Rect,
    ui: &Ui,
    state: &CloneUi,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let inner = dialog(
        buf,
        area,
        t,
        80,
        22,
        "Clone from GitHub",
        t.accent_bold(),
        t.accent(),
    );
    if inner.height < 8 {
        return;
    }
    let w = inner.width.saturating_sub(4);
    put(
        buf,
        inner,
        2,
        1,
        "Type owner/name or a URL, or pick one of your repositories.",
        t.text(),
    );
    let rect = Rect::new(inner.x + 2, inner.y + 2, w, 3);
    clear(buf, rect, t.input());
    let field = frame(buf, rect, t.accent(), None);
    state
        .input
        .render(buf, field, 1, 0, field.width.saturating_sub(2), ui, true);

    let bottom = inner.height.saturating_sub(2);
    let mut y = 6;
    match &state.repos {
        Load::Loading => {
            put(buf, inner, 2, y, "Loading your repositories…", t.dim());
        }
        Load::Failed(err) => {
            put(buf, inner, 2, y, &truncate(err, usize::from(w)), t.dim());
        }
        Load::Ready(_) => {
            let matches = state.matches();
            if matches.is_empty() {
                put(buf, inner, 2, y, "No matching repositories.", t.dim());
            }
            let room = usize::from(bottom.saturating_sub(y + 1));
            let first = state.selected.saturating_sub(room.saturating_sub(1));
            for (i, name) in matches.iter().enumerate().skip(first).take(room) {
                let selected = i == state.selected;
                if selected {
                    fill(buf, inner, 1, y, inner.width - 2, 1, t.selected());
                    put(buf, inner, 1, y, "▌", t.accent_bold());
                }
                put(
                    buf,
                    inner,
                    3,
                    y,
                    &truncate(name, usize::from(w - 2)),
                    if selected { t.strong() } else { t.text() },
                );
                hits.add(
                    Rect::new(inner.x + 1, inner.y + y, inner.width - 2, 1),
                    Hit::Row(i),
                );
                y += 1;
            }
        }
    }
    put(
        buf,
        inner,
        2,
        inner.height - 1,
        &truncate(&format!("clones into {}", state.into), usize::from(w)),
        t.dim(),
    );
    clear(buf, keys_area, t.base());
    key_hints::render(
        buf,
        keys_area,
        ui,
        Mode::Picker,
        &[
            Raw("type", "filter or URL"),
            Raw("↑↓", "select"),
            Raw("⏎", "clone"),
            Raw("esc", "cancel"),
        ],
    );
}

pub fn render_import(
    buf: &mut Buffer,
    area: Rect,
    keys_area: Rect,
    ui: &Ui,
    state: &ImportUi,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let inner = dialog(
        buf,
        area,
        t,
        90,
        20,
        "Import from GitHub",
        t.accent_bold(),
        t.accent(),
    );
    if inner.height < 6 {
        return;
    }
    let w = usize::from(inner.width.saturating_sub(4));
    put(
        buf,
        inner,
        2,
        1,
        &truncate(
            "Open PRs whose base is another PR's branch, rebuilt as stacks:",
            w,
        ),
        t.text(),
    );
    let mut y = 3;
    match &state.chains {
        Load::Loading => {
            put(buf, inner, 2, y, "Looking at open PRs…", t.dim());
        }
        Load::Failed(err) => {
            put(buf, inner, 2, y, &truncate(&format!("✗ {err}"), w), t.err());
        }
        Load::Ready(chains) if chains.is_empty() => {
            put(
                buf,
                inner,
                2,
                y,
                "No open PRs build on each other, so there's nothing to import.",
                t.dim(),
            );
        }
        Load::Ready(chains) => {
            for (i, chain) in chains.iter().enumerate() {
                if y + 3 > inner.height {
                    break;
                }
                let selected = i == state.selected;
                if selected {
                    fill(buf, inner, 1, y, inner.width - 2, 2, t.selected());
                    put(buf, inner, 1, y, "▌", t.accent_bold());
                    put(buf, inner, 1, y + 1, "▌", t.accent_bold());
                }
                put(
                    buf,
                    inner,
                    3,
                    y,
                    &chain.suggested_name,
                    if selected { t.strong() } else { t.text() },
                );
                let path: Vec<&str> = std::iter::once(chain.base.as_str())
                    .chain(chain.branches.iter().map(|(b, _)| b.as_str()))
                    .collect();
                let line = format!(
                    "{}  ·  {}",
                    path.join(" → "),
                    plural(chain.branches.len(), "PR", "PRs")
                );
                put(
                    buf,
                    inner,
                    3,
                    y + 1,
                    &truncate(&line, w.saturating_sub(2)),
                    t.dim(),
                );
                hits.add(
                    Rect::new(inner.x + 1, inner.y + y, inner.width - 2, 2),
                    Hit::Row(i),
                );
                y += 3;
            }
        }
    }
    clear(buf, keys_area, t.base());
    key_hints::render(
        buf,
        keys_area,
        ui,
        Mode::Picker,
        &[
            Raw("↑↓", "select"),
            Raw("⏎", "import"),
            Raw("esc", "cancel"),
        ],
    );
}
