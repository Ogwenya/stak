//! Updating stak itself, with the same scripts that install it.

use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Deserialize;

use crate::{
    Error, Result,
    github::client::{API_URL, agent, read, transport_error},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "Ogwenya/stak";

#[cfg(not(windows))]
const INSTALL_SCRIPT: &str = include_str!("../../../install.sh");
#[cfg(windows)]
const INSTALL_SCRIPT: &str = include_str!("../../../install.ps1");

/// The tag of the latest release, like "v0.2.0", if it's newer than this stak.
pub fn check() -> Result<Option<String>> {
    let tag = latest(API_URL)?;
    Ok(is_newer(&tag, VERSION)?.then_some(tag))
}

/// Asks without a token: the install scripts download without one too.
fn latest(api_url: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Wire {
        tag_name: String,
    }
    let response = agent()
        .get(format!("{api_url}/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(transport_error)?;
    if response.status().as_u16() == 404 {
        return Err(Error::Update("no release of stak was found".into()));
    }
    Ok(read::<Wire>(response)?.tag_name)
}

fn is_newer(tag: &str, current: &str) -> Result<bool> {
    let parse = |version: &str| {
        parse_version(version)
            .ok_or_else(|| Error::Update(format!("{version} isn't a version stak understands")))
    };
    Ok(parse(tag)? > parse(current)?)
}

/// Major, minor, patch, and whether it's a full release, which comes after its
/// own prereleases.
fn parse_version(version: &str) -> Option<(u64, u64, u64, bool)> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let version = version.split('+').next()?;
    let (numbers, full) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, false),
        None => (version, true),
    };
    let mut parts = numbers.split('.').map(|n| n.parse().ok());
    let parsed = (parts.next()??, parts.next()??, parts.next()??, full);
    parts.next().is_none().then_some(parsed)
}

/// The stak that's running.
pub fn current_exe() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    // Act on what a symlink points to, not the link. Not on Windows, where this
    // gives a `\\?\` path that PowerShell can't use.
    #[cfg(not(windows))]
    let exe = exe.canonicalize()?;
    Ok(exe)
}

/// The command that replaces the running stak with release `tag`. It may ask
/// for a sudo password, so it needs the terminal.
pub fn installer(tag: &str) -> Result<Command> {
    installer_for(tag, &current_exe()?)
}

fn installer_for(tag: &str, exe: &Path) -> Result<Command> {
    // The scripts always install under this name.
    let name = format!("stak{}", env::consts::EXE_SUFFIX);
    let dir = match exe.parent() {
        Some(dir) if exe.file_name().is_some_and(|n| n == name.as_str()) => dir,
        _ => {
            return Err(Error::Update(format!(
                "{} isn't named {name}, so it can't update itself",
                exe.display()
            )));
        }
    };
    let mut command = script_command(tag);
    command.env("STAK_INSTALL", dir);
    Ok(command)
}

#[cfg(not(windows))]
fn script_command(tag: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", INSTALL_SCRIPT, "stak-update", tag]);
    command
}

#[cfg(windows)]
fn script_command(tag: &str) -> Command {
    let mut command = Command::new("powershell.exe");
    // An environment variable avoids quoting the script on a command line.
    command
        .args([
            "-NoProfile",
            "-Command",
            "Invoke-Expression $env:STAK_INSTALL_SCRIPT",
        ])
        .env("STAK_INSTALL_SCRIPT", INSTALL_SCRIPT)
        .env("STAK_VERSION", tag)
        // PowerShell 7's value stops this older one loading its own modules.
        .env_remove("PSModulePath");
    command
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;

    #[test]
    fn compares_versions_by_number() {
        let newer = |tag, current| is_newer(tag, current).unwrap();
        assert!(newer("v0.2.0", "0.1.0"));
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(newer("v1.0.0", "1.0.0-beta.1"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("v0.1.0", "0.2.0"));
        assert!(!newer("v1.0.0-beta.1", "1.0.0"));
        assert!(parse_version(VERSION).is_some());
    }

    #[test]
    fn an_odd_tag_is_an_error() {
        for tag in ["nightly", "v1", "v1.2", "v1.2.3.4", "v1.x.0", ""] {
            assert!(is_newer(tag, "0.1.0").is_err(), "{tag}");
        }
    }

    /// Answers one request, and returns the URL to ask.
    fn serve(status: &'static str, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        url
    }

    #[test]
    fn reads_the_latest_release() {
        let url = serve("200 OK", r#"{"tag_name":"v0.2.0","name":"stak 0.2.0"}"#);
        assert_eq!(latest(&url).unwrap(), "v0.2.0");
    }

    #[test]
    fn no_release_yet_says_so() {
        let url = serve("404 Not Found", r#"{"message":"Not Found"}"#);
        let err = latest(&url).unwrap_err();
        assert_eq!(err.to_string(), "no release of stak was found");
    }

    #[test]
    fn a_renamed_stak_is_left_alone() {
        let err = installer_for("v0.2.0", Path::new("/opt/bin/stak-old")).unwrap_err();
        assert!(err.to_string().contains("can't update itself"), "{err}");
    }

    /// Runs the real install script with a `curl` that copies local files.
    #[cfg(unix)]
    #[test]
    fn the_installer_replaces_stak_where_it_is() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let repo = stak_testkit::TestRepo::new();
        let root = repo.scratch().join("update test");
        let [bin, stubs, files] = ["bin", "stubs", "files"].map(|d| root.join(d));
        for dir in [&bin, &stubs, &files] {
            fs::create_dir_all(dir).unwrap();
        }
        let exe = bin.join("stak");
        fs::write(&exe, "old").unwrap();
        fs::write(files.join("stak"), "new").unwrap();
        // Called as: curl -fsSL -o <file> <url>
        let curl = stubs.join("curl");
        fs::write(
            &curl,
            r#"#!/bin/sh
case "$4" in */releases/download/v0.2.0/*) ;; *) exit 22 ;; esac
case "$4" in
    *.sha256) { sha256sum "${3%.sha256}" 2>/dev/null || shasum -a 256 "${3%.sha256}"; } > "$3" ;;
    *) tar -czf "$3" -C "$FILES" stak ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", stubs.display(), env::var("PATH").unwrap());

        let run = |tag| {
            installer_for(tag, &exe)
                .unwrap()
                .env("PATH", &path)
                .env("FILES", &files)
                .output()
                .unwrap()
        };
        let failed = run("v0.3.0");
        assert!(!failed.status.success());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        let done = run("v0.2.0");
        assert!(done.status.success(), "{done:?}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
    }
}
