use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{} is not inside a git repository", .0.display())]
    NotARepo(PathBuf),

    #[error("`git {args}` failed{}: {stderr}", exit_suffix(.code))]
    Git {
        args: String,
        code: Option<i32>,
        stderr: String,
    },

    #[error("git {found} is too old; stak needs git {required} or newer")]
    GitTooOld { found: String, required: String },

    #[error("the working tree has uncommitted changes; commit or stash them, then try again")]
    DirtyWorktree,

    #[error("saved stack data is unreadable: {0}")]
    Store(String),

    #[error("GitHub: {0}")]
    GitHub(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn exit_suffix(code: &Option<i32>) -> String {
    code.map(|c| format!(" (exit {c})")).unwrap_or_default()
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
}
