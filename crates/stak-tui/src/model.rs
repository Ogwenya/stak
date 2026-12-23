use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use stak_core::{
    Result,
    git::{Git, Head, Repo, branch},
    github::{
        BranchPr, PrState, RemoteRepo,
        remote::{parse_remote_url, remote_url},
    },
    ops::undo,
    stack::{BranchState, RemoteState, Stack, StackStatus, StackStore, status},
};

pub const REMOTE: &str = status::DEFAULT_REMOTE;

/// Everything the screens show about one repository, read from git.
#[derive(Debug, Clone)]
pub struct RepoData {
    /// The repository folder's name.
    pub name: String,
    pub root: PathBuf,
    pub head: Head,
    pub stacks: Vec<StackData>,
    /// Every local branch, sorted.
    pub branches: Vec<String>,
    /// When `origin` was last fetched (seconds since 1970).
    pub fetched: Option<u64>,
    /// `origin`'s host and repository, if it has a URL stak understands.
    pub remote: Option<RemoteRepo>,
    /// The current branch against its upstream: (ahead, behind).
    pub upstream: Option<(u32, u32)>,
    /// Branches that left a stack since stak started, so that a fetch doesn't
    /// put them back.
    pub taken_out: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct StackData {
    pub stack: Stack,
    pub status: std::result::Result<StackStatus, String>,
    /// PRs found on GitHub, by branch. Empty until they load.
    pub prs: BTreeMap<String, BranchPr>,
    pub can_undo: bool,
}

impl StackData {
    pub fn new(stack: Stack, status: std::result::Result<StackStatus, String>) -> Self {
        Self {
            stack,
            status,
            prs: BTreeMap::new(),
            can_undo: false,
        }
    }

    pub fn status(&self) -> Option<&StackStatus> {
        self.status.as_ref().ok()
    }

    /// Branches a sync would merge into.
    pub fn out_of_sync(&self) -> usize {
        self.status().map_or(0, |s| s.needs_sync().len())
    }

    /// No branch is on the remote yet.
    pub fn is_local(&self) -> bool {
        self.status().is_some_and(|s| {
            s.branches
                .iter()
                .all(|b| b.remote == RemoteState::LocalOnly)
        })
    }

    pub fn has_missing(&self) -> bool {
        self.status().is_some_and(|s| {
            s.branches
                .iter()
                .any(|b| matches!(b.state, BranchState::Missing { .. }))
        })
    }

    /// The bottom branch's PR, if GitHub says it was merged.
    pub fn bottom_merged(&self) -> Option<&BranchPr> {
        let bottom = self.stack.branches.first()?;
        self.prs
            .get(&bottom.name)
            .filter(|p| p.pull.state == PrState::Merged)
    }

    /// The PR number for `branch`: from GitHub, or the one recorded in the stack.
    pub fn pr_number(&self, branch: &str) -> Option<u64> {
        self.prs
            .get(branch)
            .map(|p| p.pull.number)
            .or_else(|| self.stack.get(branch).and_then(|b| b.pr))
    }
}

impl RepoData {
    pub fn load(git: &Git, repo: &Repo) -> Result<Self> {
        let store = StackStore::for_repo(repo);
        let stacks = store
            .load()?
            .into_iter()
            .map(|stack| {
                let status = status::compute(git, &stack, REMOTE).map_err(|e| e.to_string());
                let mut data = StackData::new(stack, status);
                data.can_undo = undo::record(&store, &data.stack.name)
                    .ok()
                    .flatten()
                    .is_some();
                data
            })
            .collect();
        let head = stak_core::git::repo::head(git)?;
        let upstream = match head.branch() {
            Some(_) => upstream(git),
            None => None,
        };
        Ok(Self {
            name: repo.root.file_name().map_or_else(
                || repo.root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            root: repo.root.clone(),
            head,
            stacks,
            branches: branch::list_local(git)?.into_iter().collect(),
            fetched: fetched_at(&[&repo.git_dir, &repo.common_dir]),
            remote: remote_url(git, REMOTE)
                .ok()
                .flatten()
                .and_then(|url| parse_remote_url(&url)),
            upstream,
            taken_out: BTreeSet::new(),
        })
    }

    /// Loads again, keeping the PRs already fetched from GitHub.
    pub fn reload(&mut self, git: &Git, repo: &Repo) -> Result<()> {
        let mut fresh = Self::load(git, repo)?;
        for stack in &mut fresh.stacks {
            if let Some(old) = self
                .stacks
                .iter()
                .find(|s| s.stack.name == stack.stack.name)
            {
                stack.prs = old.prs.clone();
            }
        }
        let branches = |data: &Self| -> BTreeSet<String> {
            let all = data.stacks.iter().flat_map(|s| &s.stack.branches);
            all.map(|b| b.name.clone()).collect()
        };
        let now = branches(&fresh);
        fresh.taken_out = &(&self.taken_out | &branches(self)) - &now;
        *self = fresh;
        Ok(())
    }

    pub fn current_branch(&self) -> Option<&str> {
        self.head.branch()
    }

    /// Local branches that aren't in any stack.
    pub fn other_branches(&self) -> Vec<&str> {
        self.branches
            .iter()
            .filter(|b| !self.stacks.iter().any(|s| s.stack.contains(b)))
            .map(String::as_str)
            .collect()
    }

    pub fn stack_index(&self, name: &str) -> Option<usize> {
        self.stacks.iter().position(|s| s.stack.name == name)
    }

    /// "origin github.com", for the status bar.
    pub fn remote_label(&self) -> String {
        match &self.remote {
            Some(remote) => format!("{REMOTE} {}", remote.host),
            None => "no remote".to_owned(),
        }
    }
}

/// The current branch against its upstream, or `None` without one.
fn upstream(git: &Git) -> Option<(u32, u32)> {
    let out = git
        .run(["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])
        .ok()?;
    let mut parts = out.split_whitespace();
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// When FETCH_HEAD was last written.
fn fetched_at(dirs: &[&Path]) -> Option<u64> {
    dirs.iter()
        .filter_map(|dir| std::fs::metadata(dir.join("FETCH_HEAD")).ok())
        .filter_map(|meta| meta.modified().ok())
        .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .max()
}

/// Saves `stack` over the stored stack of the same name, or adds it.
pub fn save_stack(repo: &Repo, stack: &Stack) -> Result<()> {
    let store = StackStore::for_repo(repo);
    let mut stacks = store.load()?;
    match stacks.iter_mut().find(|s| s.name == stack.name) {
        Some(slot) => *slot = stack.clone(),
        None => stacks.push(stack.clone()),
    }
    store.save(&stacks)
}

/// Shortens branch names that share a long prefix, the way the designs do:
/// "feat/checkout-validation" and "feat/checkout-ui" become "validation" and
/// "ui". A name that would end up empty is kept whole.
pub fn short_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Shortener {
    let names: Vec<&str> = names.into_iter().collect();
    let Some(first) = names.first() else {
        return Shortener::default();
    };
    let mut common = first.len();
    for name in &names[1..] {
        common = common.min(
            first
                .bytes()
                .zip(name.bytes())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    // Cut after the last separator inside the shared part.
    let cut = first[..common].rfind(['/', '-', '_']).map_or(0, |i| i + 1);
    let prefix = if names.len() > 1 {
        first[..cut].to_owned()
    } else {
        String::new()
    };
    Shortener { prefix }
}

/// Drops the directory part shared by every name: "feat/checkout-ui" becomes
/// "checkout-ui".
pub fn short_dirs<'a>(names: impl IntoIterator<Item = &'a str>) -> Shortener {
    // Names without a folder, like "main", don't count.
    let names: Vec<&str> = names.into_iter().filter(|n| n.contains('/')).collect();
    let Some(first) = names.first() else {
        return Shortener::default();
    };
    let Some(slash) = first.rfind('/') else {
        return Shortener::default();
    };
    let dir = &first[..=slash];
    if names.iter().all(|n| n.starts_with(dir)) {
        Shortener {
            prefix: dir.to_owned(),
        }
    } else {
        Shortener::default()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Shortener {
    prefix: String,
}

impl Shortener {
    pub fn short<'a>(&self, name: &'a str) -> &'a str {
        match name.strip_prefix(self.prefix.as_str()) {
            Some(rest) if !rest.is_empty() => rest,
            _ => name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_drop_the_shared_prefix() {
        let s = short_names(["feat/checkout-validation", "feat/checkout-ui", "main"]);
        assert_eq!(s.short("feat/checkout-ui"), "feat/checkout-ui");
        let s = short_names(["feat/checkout-validation", "feat/checkout-ui"]);
        assert_eq!(s.short("feat/checkout-ui"), "ui");
        assert_eq!(s.short("feat/checkout-validation"), "validation");
        assert_eq!(s.short("main"), "main");
        let one = short_names(["feat/x"]);
        assert_eq!(one.short("feat/x"), "feat/x");
    }

    #[test]
    fn short_dirs_drop_the_shared_folder() {
        let s = short_dirs(["feat/checkout-ui", "feat/checkout-api"]);
        assert_eq!(s.short("feat/checkout-ui"), "checkout-ui");
        let s = short_dirs(["feat/a", "fix/b"]);
        assert_eq!(s.short("feat/a"), "feat/a");
        let s = short_dirs(["feat/a", "main", "feat/b"]);
        assert_eq!(s.short("feat/a"), "a");
        assert_eq!(s.short("main"), "main");
    }
}
