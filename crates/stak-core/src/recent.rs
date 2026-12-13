use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    Result, atomic,
    git::{Git, RepoState, repo},
    stack::{StackStore, status},
};

const VERSION: u32 = 1;
/// How many repositories the list keeps.
pub const KEEP: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentRepo {
    pub path: PathBuf,
    /// Seconds since the Unix epoch.
    pub opened: u64,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    repos: Vec<RecentRepo>,
}

/// Repositories opened in stak, newest first, kept in a file in stak's data
/// folder.
pub struct RecentRepos {
    path: PathBuf,
}

impl RecentRepos {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn list(&self) -> Result<Vec<RecentRepo>> {
        match fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice::<File>(&bytes) {
                Ok(file) => Ok(file.repos),
                Err(err) => {
                    // A damaged list isn't worth stopping for; it fills up again.
                    tracing::warn!("ignoring unreadable {}: {err}", self.path.display());
                    Ok(Vec::new())
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(err.into()),
        }
    }

    /// Puts `root` at the top of the list.
    pub fn touch(&self, root: &Path, now: u64) -> Result<()> {
        let mut repos = self.list()?;
        repos.retain(|r| r.path != root);
        repos.insert(
            0,
            RecentRepo {
                path: root.to_owned(),
                opened: now,
            },
        );
        repos.truncate(KEEP);
        self.write(repos)
    }

    pub fn remove(&self, root: &Path) -> Result<()> {
        let mut repos = self.list()?;
        repos.retain(|r| r.path != root);
        self.write(repos)
    }

    fn write(&self, repos: Vec<RecentRepo>) -> Result<()> {
        let json = serde_json::to_vec_pretty(&File {
            version: VERSION,
            repos,
        })?;
        Ok(atomic::write(&self.path, &json)?)
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// One row of the recent repositories list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSummary {
    pub path: PathBuf,
    pub opened: u64,
    /// False when the folder is gone or no longer a repository.
    pub available: bool,
    pub stacks: usize,
    /// Stacks that need a sync, or whose status can't be worked out.
    pub out_of_sync: usize,
}

impl RepoSummary {
    /// `3 stacks`, `1 stack`, `no stacks`, or `missing`.
    pub fn stacks_label(&self) -> String {
        match (self.available, self.stacks) {
            (false, _) => "missing".into(),
            (_, 0) => "no stacks".into(),
            (_, 1) => "1 stack".into(),
            (_, n) => format!("{n} stacks"),
        }
    }

    /// `▲ 1 out of sync`, `✓ in sync`, or nothing when there are no stacks.
    pub fn sync_label(&self) -> String {
        match (self.available, self.stacks, self.out_of_sync) {
            (false, ..) | (_, 0, _) => String::new(),
            (_, _, 0) => "✓ in sync".into(),
            (_, _, n) => format!("▲ {n} out of sync"),
        }
    }
}

/// Summarizes `repo`, reading only local state: no fetch, no network.
pub fn summarize(git: &Git, recent: &RecentRepo) -> RepoSummary {
    let mut summary = RepoSummary {
        path: recent.path.clone(),
        opened: recent.opened,
        available: false,
        stacks: 0,
        out_of_sync: 0,
    };
    if !recent.path.is_dir() {
        return summary;
    }
    let git = git.at(&recent.path);
    let Ok(RepoState::Ready(repo)) = repo::discover(&git) else {
        return summary;
    };
    summary.available = true;
    let Ok(stacks) = StackStore::for_repo(&repo).load() else {
        return summary;
    };
    summary.stacks = stacks.len();
    summary.out_of_sync = stacks
        .iter()
        .filter(|s| {
            status::compute(&git, s, status::DEFAULT_REMOTE).map_or(true, |st| !st.is_in_sync())
        })
        .count();
    summary
}

/// `just now`, `2 min ago`, `yesterday`, `3 days ago`, `last week`...
pub fn ago(then: u64, now: u64) -> String {
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    let secs = now.saturating_sub(then);
    match secs {
        s if s < MIN => "just now".into(),
        s if s < HOUR => format!("{} min ago", s / MIN),
        s if s < 2 * HOUR => "1 hour ago".into(),
        s if s < DAY => format!("{} hours ago", s / HOUR),
        s if s < 2 * DAY => "yesterday".into(),
        s if s < 7 * DAY => format!("{} days ago", s / DAY),
        s if s < 14 * DAY => "last week".into(),
        s if s < 60 * DAY => format!("{} weeks ago", s / (7 * DAY)),
        s if s < 365 * DAY => format!("{} months ago", s / (30 * DAY)),
        _ => "over a year ago".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_the_design() {
        let now = 1_000_000_000;
        assert_eq!(ago(now - 10, now), "just now");
        assert_eq!(ago(now - 2 * 60, now), "2 min ago");
        assert_eq!(ago(now - 30 * 3600, now), "yesterday");
        assert_eq!(ago(now - 3 * 86400, now), "3 days ago");
        assert_eq!(ago(now - 9 * 86400, now), "last week");
        assert_eq!(ago(now + 5, now), "just now", "clock skew");
    }

    #[test]
    fn labels_read_like_the_design() {
        let row = |available, stacks, out_of_sync| RepoSummary {
            path: PathBuf::new(),
            opened: 0,
            available,
            stacks,
            out_of_sync,
        };
        assert_eq!(
            (row(true, 3, 1).stacks_label(), row(true, 3, 1).sync_label()),
            ("3 stacks".into(), "▲ 1 out of sync".into())
        );
        assert_eq!(
            (row(true, 1, 0).stacks_label(), row(true, 1, 0).sync_label()),
            ("1 stack".into(), "✓ in sync".into())
        );
        assert_eq!(
            (row(true, 0, 0).stacks_label(), row(true, 0, 0).sync_label()),
            ("no stacks".into(), String::new())
        );
        assert_eq!(row(false, 2, 0).stacks_label(), "missing");
    }
}
