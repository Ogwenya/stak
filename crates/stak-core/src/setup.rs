use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    Error, Result,
    git::{Git, Repo, RepoState, repo},
    github::{RemoteRepo, auth::Token, remote::parse_remote_url},
};

/// `git init` in `dir`, creating it if needed.
pub fn init(git: &Git, dir: &Path) -> Result<Repo> {
    fs::create_dir_all(dir)?;
    let git = git.at(dir);
    git.run(["init", "--quiet"])?;
    repo::open(&git)
}

/// What to clone: `owner/name` means that GitHub repository; anything else is
/// a URL or path git understands.
pub fn clone_url(source: &str) -> String {
    let source = source.trim();
    let is_slug = source.split('/').count() == 2
        && !source.contains(':')
        && !source.starts_with('.')
        && !source.starts_with('~')
        && !Path::new(source).exists();
    if is_slug {
        format!("https://github.com/{source}.git")
    } else {
        source.to_owned()
    }
}

/// The folder a clone of `url` goes in: the repository's name.
pub fn clone_dir_name(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':', '\\']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_owned())
}

/// Clones `source` into a new folder under `parent`. With a token, an HTTPS
/// clone from GitHub is signed in, so private repositories work without a
/// credential helper; the token is passed for this command only.
pub fn clone(git: &Git, parent: &Path, source: &str, token: Option<&Token>) -> Result<PathBuf> {
    let url = clone_url(source);
    let name = clone_dir_name(&url)
        .ok_or_else(|| Error::Sync(format!("can't tell what folder to clone {source} into")))?;
    let dest = parent.join(&name);
    if dest.exists() {
        return Err(Error::Sync(format!("{} already exists", dest.display())));
    }
    let git = git.at(parent);
    let mut args: Vec<String> = Vec::new();
    let remote: Option<RemoteRepo> = parse_remote_url(&url);
    if let (Some(token), Some(remote)) = (token, &remote) {
        if url.starts_with("https://") {
            let basic = base64(format!("x-access-token:{}", token.expose()).as_bytes());
            args.push("-c".into());
            args.push(format!(
                "http.https://{}/.extraheader=AUTHORIZATION: basic {basic}",
                remote.host
            ));
        }
    }
    args.extend(["clone".into(), "--quiet".into(), url, name]);
    git.run(&args)?;
    Ok(dest)
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Turns what the user typed into a path: `~` is the home folder and a
/// relative path starts at `cwd`.
pub fn resolve_path(input: &str, cwd: &Path, home: Option<&Path>) -> PathBuf {
    let input = input.trim();
    let expanded = match (input.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(input),
    };
    if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    }
}

/// Opens the repository at a typed path.
pub fn open_path(git: &Git, input: &str, cwd: &Path, home: Option<&Path>) -> Result<RepoState> {
    let path = resolve_path(input, cwd, home);
    if !path.is_dir() {
        return Err(Error::Sync(format!("{} isn't a folder", path.display())));
    }
    repo::discover(&git.at(&path))
}

/// Folders that complete what the user typed, for tab completion. Each keeps
/// the typed prefix (`~/co` → `~/code/`) and ends in `/`. Hidden folders show
/// only when the typed name starts with a dot.
pub fn complete_path(input: &str, cwd: &Path, home: Option<&Path>) -> Vec<String> {
    let (typed_dir, partial) = match input.rfind(['/', '\\']) {
        Some(i) => (&input[..=i], &input[i + 1..]),
        None if input == "~" => return vec!["~/".into()],
        None => ("", input),
    };
    let dir = resolve_path(
        if typed_dir.is_empty() { "." } else { typed_dir },
        cwd,
        home,
    );
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| {
            name.starts_with(partial) && (partial.starts_with('.') || !name.starts_with('.'))
        })
        .map(|name| format!("{typed_dir}{name}/"))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_slash_name_clones_from_github() {
        assert_eq!(
            clone_url("acme/payments"),
            "https://github.com/acme/payments.git"
        );
        assert_eq!(
            clone_url("git@github.com:acme/payments.git"),
            "git@github.com:acme/payments.git"
        );
        assert_eq!(clone_url("./acme/payments"), "./acme/payments");
    }

    #[test]
    fn clone_folder_is_the_repo_name() {
        assert_eq!(
            clone_dir_name("https://github.com/acme/payments.git").as_deref(),
            Some("payments")
        );
        assert_eq!(
            clone_dir_name("git@github.com:acme/ledger").as_deref(),
            Some("ledger")
        );
        assert_eq!(
            clone_dir_name("/srv/git/infra.git/").as_deref(),
            Some("infra")
        );
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"x-access-token:abc"), "eC1hY2Nlc3MtdG9rZW46YWJj");
    }

    #[test]
    fn paths_expand_home_and_relative() {
        let (cwd, home) = (Path::new("/work"), Path::new("/home/me"));
        assert_eq!(resolve_path("~/code", cwd, Some(home)), home.join("code"));
        assert_eq!(resolve_path("~", cwd, Some(home)), home.join(""));
        assert_eq!(resolve_path("app", cwd, Some(home)), cwd.join("app"));
        assert_eq!(resolve_path("/abs", cwd, Some(home)), PathBuf::from("/abs"));
    }
}
