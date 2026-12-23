use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("git is not installed, or not on PATH")]
    GitNotFound,

    #[error("`git {args}` failed{}: {stderr}", exit_suffix(.code))]
    Git {
        args: String,
        code: Option<i32>,
        stderr: String,
    },

    #[error("git {found} is too old; stak needs git {required} or newer")]
    GitTooOld { found: String, required: String },

    #[error("{} is not inside a git repository", .0.display())]
    NotARepo(PathBuf),

    #[error("{} has no working tree (a bare repository, or inside .git)", .0.display())]
    NoWorkTree(PathBuf),

    #[error(
        "{} with uncommitted changes ({}); commit or stash them (`git stash`), then try again",
        plural(.files.len(), "file", "files"),
        preview(.files)
    )]
    DirtyWorktree { files: Vec<String> },

    #[error(
        "a {operation} is in progress; finish it or run `git {operation} --abort`, then try again"
    )]
    OperationInProgress { operation: String },

    #[error("{0}")]
    InvalidStack(String),

    #[error("a sync is already in progress here; continue it or abort it first")]
    SyncInProgress,

    #[error(
        "resolve every conflict first; conflict markers are still in {} ({})",
        plural(.files.len(), "file", "files"),
        preview(.files)
    )]
    ConflictsLeft { files: Vec<String> },

    #[error("{0}")]
    Sync(String),

    #[error("saved stack data at {} is unreadable: {reason}", .path.display())]
    Store { path: PathBuf, reason: String },

    #[error("no remote named {0}; add one with `git remote add {0} <url>`")]
    NoRemote(String),

    #[error("{0} doesn't look like a GitHub repository URL")]
    NotGitHub(String),

    #[error(
        "{remote} has commits you don't have on {}; fetch, sync, then finish again",
        .branches.join(", ")
    )]
    RemoteMoved {
        remote: String,
        branches: Vec<String>,
    },

    #[error("not signed in to GitHub: run `gh auth login`, set GITHUB_TOKEN, or sign in from stak")]
    NotSignedIn,

    #[error("GitHub rejected the saved token; sign in again")]
    TokenRejected,

    #[error(
        "browser sign-in isn't set up in this build of stak: install the GitHub CLI and run `gh auth login`, or set GITHUB_TOKEN"
    )]
    DeviceFlowUnavailable,

    #[error("can't reach GitHub ({0}); check your connection and try again")]
    Offline(String),

    #[error("GitHub's rate limit is used up; try again {}", retry_hint(.retry_after_secs))]
    RateLimited { retry_after_secs: Option<u64> },

    #[error("GitHub: {0}")]
    GitHub(String),

    #[error("{0}")]
    Update(String),

    #[error("{0}")]
    Uninstall(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn exit_suffix(code: &Option<i32>) -> String {
    code.map(|c| format!(" (exit {c})")).unwrap_or_default()
}

fn retry_hint(secs: &Option<u64>) -> String {
    match secs {
        Some(s) if *s < 90 => format!("in {s} seconds"),
        Some(s) => format!("in {} minutes", s.div_ceil(60)),
        None => "in a few minutes".into(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn preview(files: &[String]) -> String {
    const SHOWN: usize = 3;
    let mut text = files
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > SHOWN {
        text.push_str(&format!(" and {} more", files.len() - SHOWN));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_error_names_the_command_and_exit_code() {
        let err = Error::Git {
            args: "merge --no-ff feat/a".into(),
            code: Some(1),
            stderr: "CONFLICT (content)".into(),
        };
        assert_eq!(
            err.to_string(),
            "`git merge --no-ff feat/a` failed (exit 1): CONFLICT (content)"
        );
    }

    #[test]
    fn git_error_without_exit_code() {
        let err = Error::Git {
            args: "status".into(),
            code: None,
            stderr: "killed".into(),
        };
        assert_eq!(err.to_string(), "`git status` failed: killed");
    }

    #[test]
    fn rate_limit_says_when_to_retry() {
        let err = |secs| Error::RateLimited {
            retry_after_secs: secs,
        };
        assert!(
            err(Some(30))
                .to_string()
                .ends_with("try again in 30 seconds")
        );
        assert!(
            err(Some(600))
                .to_string()
                .ends_with("try again in 10 minutes")
        );
        assert!(
            err(None)
                .to_string()
                .ends_with("try again in a few minutes")
        );
    }

    #[test]
    fn dirty_worktree_lists_a_few_files_and_the_fix() {
        let err = Error::DirtyWorktree {
            files: ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"]
                .map(String::from)
                .to_vec(),
        };
        assert_eq!(
            err.to_string(),
            "5 files with uncommitted changes (a.rs, b.rs, c.rs and 2 more); \
             commit or stash them (`git stash`), then try again"
        );

        let one = Error::DirtyWorktree {
            files: vec!["a.rs".into()],
        };
        assert!(
            one.to_string()
                .starts_with("1 file with uncommitted changes (a.rs);")
        );
    }
}
