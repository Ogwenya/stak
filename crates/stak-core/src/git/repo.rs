use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

use super::{Git, runner::failure};
use crate::{Error, Result};

/// What stak found in a folder. Each case gets its own screen, never a crash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoState {
    NotARepo,
    Bare {
        git_dir: PathBuf,
    },
    /// The folder is inside a repository's `.git` folder.
    InsideGitDir {
        git_dir: PathBuf,
    },
    Ready(Repo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// Top of the working tree.
    pub root: PathBuf,
    /// This working tree's git folder (`.git`, or `.git/worktrees/<name>`).
    pub git_dir: PathBuf,
    /// The git folder shared by every worktree. Stack data lives here.
    pub common_dir: PathBuf,
    pub head: Head,
    /// True for a worktree made with `git worktree add`.
    pub is_linked_worktree: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    /// On a branch with no commits yet.
    Unborn(String),
    Detached {
        commit: String,
    },
}

impl Head {
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Branch(name) | Self::Unborn(name) => Some(name),
            Self::Detached { .. } => None,
        }
    }
}

/// Finds the repository containing the runner's folder, from anywhere inside it.
pub fn discover(git: &Git) -> Result<RepoState> {
    let dir = git.workdir();
    if !dir.is_dir() {
        return Err(Error::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is not a folder", dir.display()),
        )));
    }

    let args = [
        "rev-parse",
        "--is-bare-repository",
        "--is-inside-work-tree",
        "--absolute-git-dir",
        "--git-common-dir",
    ];
    let output = git.output(args)?;
    if !output.status.success() {
        if String::from_utf8_lossy(&output.stderr).contains("not a git repository") {
            return Ok(RepoState::NotARepo);
        }
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        return Err(failure(&args, &output));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    let mut next = || lines.next().unwrap_or_default().to_owned();
    let is_bare = next() == "true";
    let in_work_tree = next() == "true";
    let git_dir = PathBuf::from(next());
    let common_dir = absolute(dir, next());

    if is_bare {
        return Ok(RepoState::Bare { git_dir });
    }
    if !in_work_tree {
        return Ok(RepoState::InsideGitDir { git_dir });
    }

    let root = PathBuf::from(git.run(["rev-parse", "--show-toplevel"])?);
    let is_linked_worktree = !same_path(&git_dir, &common_dir);
    Ok(RepoState::Ready(Repo {
        head: head(&git.at(&root))?,
        root,
        git_dir,
        common_dir,
        is_linked_worktree,
    }))
}

/// Like [`discover`], but anything other than a working tree is an error.
pub fn open(git: &Git) -> Result<Repo> {
    match discover(git)? {
        RepoState::Ready(repo) => Ok(repo),
        RepoState::NotARepo => Err(Error::NotARepo(git.workdir().to_path_buf())),
        RepoState::Bare { .. } | RepoState::InsideGitDir { .. } => {
            Err(Error::NoWorkTree(git.workdir().to_path_buf()))
        }
    }
}

pub fn head(git: &Git) -> Result<Head> {
    let symbolic = git.output(["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    if symbolic.status.success() {
        let name = String::from_utf8_lossy(&symbolic.stdout).trim().to_owned();
        let born = git
            .output(["rev-parse", "--verify", "--quiet", "HEAD"])?
            .status
            .success();
        return Ok(if born {
            Head::Branch(name)
        } else {
            Head::Unborn(name)
        });
    }
    Ok(Head::Detached {
        commit: git.run(["rev-parse", "--verify", "HEAD"])?,
    })
}

/// Refuses to start an operation on a working tree with uncommitted changes to
/// tracked files, or in the middle of a merge, rebase, cherry-pick or revert.
/// Untracked files are fine: git itself refuses to overwrite them.
pub fn ensure_clean(git: &Git) -> Result<()> {
    let git_dir = PathBuf::from(git.run(["rev-parse", "--absolute-git-dir"])?);
    let in_progress = [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ];
    if let Some((_, operation)) = in_progress
        .iter()
        .find(|(marker, _)| git_dir.join(marker).exists())
    {
        return Err(Error::OperationInProgress {
            operation: (*operation).to_owned(),
        });
    }

    let files = changed_files(git)?;
    if !files.is_empty() {
        return Err(Error::DirtyWorktree { files });
    }
    Ok(())
}

/// Tracked files with staged or unstaged changes.
pub fn changed_files(git: &Git) -> Result<Vec<String>> {
    let status = git.run(["status", "--porcelain=v1", "-z", "--untracked-files=no"])?;
    let mut files = Vec::new();
    let mut entries = status.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let (code, path) = entry.split_at(entry.len().min(3));
        files.push(path.to_owned());
        // A rename or copy is followed by its old path.
        if code.starts_with('R') || code.starts_with('C') {
            entries.next();
        }
    }
    Ok(files)
}

fn absolute(base: &Path, path: String) -> PathBuf {
    let path = PathBuf::from(path);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The repository's main branch: what `<remote>/HEAD` points at, or else the
/// first of main, master, trunk and develop that exists locally.
pub fn default_branch(git: &Git, remote: &str) -> Result<Option<String>> {
    let head = format!("refs/remotes/{remote}/HEAD");
    let output = git.output(["symbolic-ref", "--quiet", "--short", head.as_str()])?;
    if output.status.success() {
        let target = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if let Some(name) = target.strip_prefix(&format!("{remote}/")) {
            return Ok(Some(name.to_owned()));
        }
    }
    for name in super::branch::BASE_NAMES {
        if super::branch::exists(git, name)? {
            return Ok(Some((*name).to_owned()));
        }
    }
    Ok(None)
}
