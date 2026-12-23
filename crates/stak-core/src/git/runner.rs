use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::{Error, Result};

pub const MIN_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 30,
    patch: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GitVersion {
    /// Reads `git --version` output, such as `git version 2.39.3 (Apple Git-146)`
    /// or `git version 2.47.1.windows.1`.
    pub fn parse(raw: &str) -> Option<Self> {
        let version = raw
            .trim()
            .strip_prefix("git version ")?
            .split_whitespace()
            .next()?;
        let mut parts = version.split('.').map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        });
        Some(Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next().flatten().unwrap_or(0),
        })
    }
}

impl fmt::Display for GitVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Runs the `git` command line in one folder. Every git call in stak goes
/// through this, so merges behave exactly like the user's own git: hooks,
/// config and conflict markers included.
#[derive(Debug, Clone)]
pub struct Git {
    workdir: PathBuf,
    envs: Vec<(OsString, OsString)>,
}

impl Git {
    pub fn new(workdir: impl Into<PathBuf>) -> Self {
        Self {
            workdir: workdir.into(),
            envs: Vec::new(),
        }
    }

    /// Sets an environment variable for every command this runner starts.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.envs.push((key.into(), value.into()));
        self
    }

    /// The same runner, environment included, in another folder.
    pub fn at(&self, workdir: impl Into<PathBuf>) -> Self {
        Self {
            workdir: workdir.into(),
            envs: self.envs.clone(),
        }
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Runs git and returns stdout without trailing whitespace. A non-zero exit
    /// becomes [`Error::Git`] carrying git's stderr.
    pub fn run<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args = collect(args);
        let output = self.output(&args)?;
        if !output.status.success() {
            return Err(failure(&args, &output));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned())
    }

    /// Runs git and returns its output whatever the exit code, for commands where
    /// a non-zero exit is an answer rather than a failure.
    pub fn output<I, S>(&self, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args = collect(args);
        tracing::debug!(dir = %self.workdir.display(), "git {}", join(&args));
        let output = Command::new("git")
            .current_dir(&self.workdir)
            // Stable, English messages to parse.
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(self.envs.iter().map(|(k, v)| (k, v)))
            .args(&args)
            .output()
            .map_err(|err| match err.kind() {
                ErrorKind::NotFound if self.workdir.is_dir() => Error::GitNotFound,
                _ => Error::Io(err),
            })?;
        if !output.status.success() {
            tracing::debug!(
                code = ?output.status.code(),
                "git stderr: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(output)
    }

    /// For yes/no commands such as `merge-base --is-ancestor`: exit 0 is yes,
    /// exit 1 is no, anything else is an error.
    pub fn succeeds<I, S>(&self, args: I) -> Result<bool>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args = collect(args);
        let output = self.output(&args)?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failure(&args, &output)),
        }
    }

    pub fn version(&self) -> Result<Option<GitVersion>> {
        Ok(GitVersion::parse(&self.run(["--version"])?))
    }

    /// Fails with [`Error::GitTooOld`] when git is older than [`MIN_VERSION`].
    /// A version string stak can't read is let through and logged.
    pub fn check_version(&self) -> Result<()> {
        match self.version()? {
            Some(found) if found < MIN_VERSION => Err(Error::GitTooOld {
                found: found.to_string(),
                required: MIN_VERSION.to_string(),
            }),
            Some(_) => Ok(()),
            None => {
                tracing::warn!("could not read the git version; carrying on");
                Ok(())
            }
        }
    }
}

pub(crate) fn failure(args: &[OsString], output: &Output) -> Error {
    Error::Git {
        args: join(args),
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    }
}

fn collect<I, S>(args: I) -> Vec<OsString>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter().map(|a| a.as_ref().to_owned()).collect()
}

/// The command line for logs and errors. Config that carries credentials
/// (`http.<url>.extraheader=...`) is hidden.
fn join(args: &[OsString]) -> String {
    args.iter()
        .map(|a| {
            let a = a.to_string_lossy();
            match a.to_ascii_lowercase().find("extraheader=") {
                Some(i) => format!("{}<hidden>", &a[..i + "extraheader=".len()]).into(),
                None => a,
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_show_in_logs_or_errors() {
        let args: Vec<OsString> = [
            "-c",
            "http.https://github.com/.extraheader=AUTHORIZATION: basic c2VjcmV0",
            "clone",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        assert_eq!(
            join(&args),
            "-c http.https://github.com/.extraheader=<hidden> clone"
        );
    }

    fn v(major: u32, minor: u32, patch: u32) -> GitVersion {
        GitVersion {
            major,
            minor,
            patch,
        }
    }

    #[test]
    fn parses_version_strings_from_each_platform() {
        assert_eq!(GitVersion::parse("git version 2.47.1\n"), Some(v(2, 47, 1)));
        assert_eq!(
            GitVersion::parse("git version 2.39.3 (Apple Git-146)"),
            Some(v(2, 39, 3))
        );
        assert_eq!(
            GitVersion::parse("git version 2.47.1.windows.1"),
            Some(v(2, 47, 1))
        );
        assert_eq!(GitVersion::parse("git version 2.45"), Some(v(2, 45, 0)));
        assert_eq!(GitVersion::parse("git version 3.0.0-rc1"), Some(v(3, 0, 0)));
        assert_eq!(GitVersion::parse("hub version 2.14"), None);
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(v(2, 9, 0) < v(2, 30, 0));
        assert!(v(2, 30, 1) > MIN_VERSION);
        assert!(v(3, 0, 0) > MIN_VERSION);
    }
}
