use std::path::PathBuf;

use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use stak_core::recent::{RepoSummary, ago};

use crate::{
    action::Action,
    components::{
        Hit, Hits, Ui, chrome, fill, frame, header,
        key_hints::{self, Bound},
        prompt::Input,
        put,
        status_bar::{self, Toast},
        truncate,
    },
    config::Mode,
};

/// Outside a repository: recent repositories and ways to get into one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoRepoUi {
    pub path: PathBuf,
    /// `path` as shown, with "~".
    pub shown: String,
    /// "isn't a git repository"
    pub reason: String,
    pub recent: Vec<RepoSummary>,
    /// Recent repositories as shown, with "~".
    pub recent_shown: Vec<String>,
    pub selected: usize,
    /// Typing filters the recent list while this is set.
    pub filter: Option<Input>,
}

impl NoRepoUi {
    /// Indexes into `recent` that match the filter.
    pub fn visible(&self) -> Vec<usize> {
        let filter = self
            .filter
            .as_ref()
            .map(|f| f.text.to_lowercase())
            .unwrap_or_default();
        (0..self.recent.len())
            .filter(|i| self.recent_shown[*i].to_lowercase().contains(&filter))
            .collect()
    }

    pub fn selected_repo(&self) -> Option<&RepoSummary> {
        self.visible().get(self.selected).map(|i| &self.recent[*i])
    }
}

/// Where GitHub sign-in stands, for the header.
pub fn github_label(signed_in: Option<&str>) -> (String, bool) {
    match signed_in {
        Some(how) => (format!("✓ GitHub · signed in {how}"), true),
        None => ("GitHub · not signed in".to_owned(), false),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    ui: &Ui,
    state: &NoRepoUi,
    github: Option<&str>,
    toast: Option<&Toast>,
    busy: Option<&str>,
    hits: &mut Hits,
) {
    let t = ui.theme;
    let (head, body, status, keys) = chrome(area);
    let reason = state.reason.clone();
    let (gh, _) = github_label(github);
    header::render(
        buf,
        head,
        ui,
        &[(&state.shown, t.strong()), (&reason, t.warn())],
        &[(&gh, t.dim())],
    );

    let panel = crate::components::centered(body, 100, 32);
    let panel = Rect::new(
        panel.x,
        body.y + (body.height.saturating_sub(panel.height)) / 2,
        panel.width,
        panel.height,
    );
    let inner = frame(buf, panel, t.border(), None);
    if inner.height < 10 {
        return;
    }
    let w = inner.width;
    put(buf, inner, 3, 1, "▲", t.warn_bold());
    put(
        buf,
        inner,
        5,
        1,
        &truncate(
            &format!("{} {}", state.shown, state.reason),
            usize::from(w - 7),
        ),
        t.strong(),
    );
    put(
        buf,
        inner,
        5,
        2,
        &truncate(
            "Stacks live inside a git repo. Open one you've used before, or set one up here.",
            usize::from(w - 7),
        ),
        t.dim(),
    );

    // Recent repositories.
    let ago_x = w.saturating_sub(16);
    let sync_x = ago_x.saturating_sub(33).max(30);
    let label_x = sync_x.saturating_sub(13);
    let path_w = usize::from(label_x.saturating_sub(6));
    let title = match &state.filter {
        Some(_) => "RECENT REPOSITORIES · filter",
        None => "RECENT REPOSITORIES",
    };
    put(buf, inner, 5, 5, title, t.dim());
    if let Some(filter) = &state.filter {
        filter.render(buf, inner, 36, 5, 30, ui, true);
    }
    let visible = state.visible();
    let list_room = visible
        .len()
        .clamp(2, usize::from(inner.height.saturating_sub(22)).clamp(2, 8));
    if visible.is_empty() {
        let text = if state.recent.is_empty() {
            "No recent repositories yet."
        } else {
            "Nothing matches the filter."
        };
        put(buf, inner, 5, 6, text, t.dim());
    }
    let first = state.selected.saturating_sub(list_room.saturating_sub(1));
    for (row, (pos, i)) in visible
        .iter()
        .enumerate()
        .skip(first)
        .take(list_room)
        .enumerate()
    {
        let y = 6 + row as u16;
        let repo = &state.recent[*i];
        let selected = pos == state.selected;
        if selected {
            fill(buf, inner, 0, y, w, 1, t.selected());
            put(buf, inner, 0, y, "▌", t.accent_bold());
        }
        put(
            buf,
            inner,
            5,
            y,
            &truncate(&state.recent_shown[*i], path_w),
            if selected { t.strong() } else { t.text() },
        );
        let label = repo.stacks_label();
        let label_style = if repo.available && repo.stacks > 0 {
            t.text()
        } else {
            t.dim()
        };
        put(buf, inner, label_x, y, &label, label_style);
        let sync = repo.sync_label();
        let sync_style: Style = if repo.out_of_sync > 0 {
            t.warn()
        } else {
            t.ok()
        };
        put(buf, inner, sync_x, y, &sync, sync_style);
        put(buf, inner, ago_x, y, &ago(repo.opened, ui.now), t.dim());
        hits.add(Rect::new(inner.x, inner.y + y, w, 1), Hit::Row(pos));
    }

    // Other ways in.
    let y = 6 + list_room as u16 + 2;
    put(buf, inner, 5, y, "OR", t.dim());
    let options = [
        (
            Action::GitInit,
            "git init here",
            format!("make {} a repository", state.shown),
        ),
        (
            Action::Clone,
            "clone from GitHub…",
            "pick from repos you have access to".to_owned(),
        ),
        (
            Action::OpenPath,
            "open a path…",
            "type a folder, tab to complete".to_owned(),
        ),
    ];
    for (i, (action, label, note)) in options.iter().enumerate() {
        let oy = y + 1 + i as u16;
        let x = put(
            buf,
            inner,
            5,
            oy,
            &format!(" {} ", ui.key(Mode::NoRepo, *action)),
            t.key(),
        );
        put(buf, inner, x + 1, oy, label, t.text());
        put(
            buf,
            inner,
            36,
            oy,
            &truncate(note, usize::from(w.saturating_sub(38))),
            t.dim(),
        );
        hits.add(
            Rect::new(inner.x + 5, inner.y + oy, w - 6, 1),
            Hit::Button(*action),
        );
    }

    let tip_y = y + 7;
    if tip_y + 3 < inner.height {
        put(
            buf,
            inner,
            5,
            tip_y - 1,
            &"─".repeat(usize::from(w.saturating_sub(10))),
            t.border(),
        );
        put(buf, inner, 5, tip_y + 1, "TIP", t.accent());
        put(
            buf,
            inner,
            10,
            tip_y + 1,
            &truncate(
                "Start it from inside a repo and it opens that repo's stacks directly.",
                usize::from(w - 12),
            ),
            t.dim(),
        );
        put(
            buf,
            inner,
            10,
            tip_y + 2,
            &truncate(
                "Inside a repo with no stacks yet, it offers to find stacks in your existing branches.",
                usize::from(w - 12),
            ),
            t.dim(),
        );
    }

    let count = format!("{} recent", state.recent.len());
    status_bar::render(
        buf,
        status,
        ui,
        t.bar(),
        &[
            ("no repository", t.dim()),
            (" · ", t.dim()),
            (&count, t.dim()),
        ],
        &[],
        toast,
        busy,
    );
    key_hints::render(
        buf,
        keys,
        ui,
        Mode::NoRepo,
        &[
            Bound(&[Action::Up, Action::Down], "select"),
            Bound(&[Action::Select], "open"),
            Bound(&[Action::GitInit], "git init"),
            Bound(&[Action::Clone], "clone"),
            Bound(&[Action::OpenPath], "open path"),
            Bound(&[Action::Filter], "filter"),
            Bound(&[Action::Quit], "quit"),
        ],
    );
}
