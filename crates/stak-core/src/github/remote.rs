use std::fmt;

use crate::{Error, Result, git::Git};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RepoSlug {
    pub owner: String,
    pub name: String,
}

impl RepoSlug {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// Reads `owner/name`.
    pub fn parse(full_name: &str) -> Option<Self> {
        let (owner, name) = full_name.split_once('/')?;
        (!owner.is_empty() && !name.is_empty() && !name.contains('/'))
            .then(|| Self::new(owner, name))
    }
}

impl fmt::Display for RepoSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// A repository a remote points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRepo {
    /// Lower case, such as `github.com` or a GitHub Enterprise host.
    pub host: String,
    pub slug: RepoSlug,
}

impl RemoteRepo {
    pub fn is_github_com(&self) -> bool {
        self.host == "github.com"
    }
}

/// Reads the owner and repository from a remote URL in any form git accepts
/// for GitHub: `git@github.com:o/r.git`, `ssh://git@github.com[:22]/o/r`,
/// `https://[user@]github.com/o/r[.git]` and `git://github.com/o/r`.
pub fn parse_remote_url(url: &str) -> Option<RemoteRepo> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let known = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];
            if !known.contains(&scheme.to_ascii_lowercase().as_str()) {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            let host = host.split_once(':').map_or(host, |(h, _)| h);
            (host, path)
        }
        None => {
            // scp-like syntax: [user@]host:path. A slash before the colon means a
            // local path instead, and so does a single letter (a Windows drive).
            let (authority, path) = url.split_once(':')?;
            if authority.contains('/') || authority.contains('\\') || authority.len() == 1 {
                return None;
            }
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            (host, path)
        }
    };
    if host.is_empty() {
        return None;
    }

    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    if parts.next().is_some() || owner.is_empty() || name.is_empty() {
        return None;
    }
    Some(RemoteRepo {
        host: host.to_ascii_lowercase(),
        slug: RepoSlug::new(owner, name),
    })
}

pub fn remote_url(git: &Git, remote: &str) -> Result<Option<String>> {
    let output = git.output(["remote", "get-url", remote])?;
    Ok(output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// The GitHub repository `remote` points at.
pub fn github_repo(git: &Git, remote: &str) -> Result<RemoteRepo> {
    let url = remote_url(git, remote)?.ok_or_else(|| Error::NoRemote(remote.to_owned()))?;
    parse_remote_url(&url).ok_or(Error::NotGitHub(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(url: &str) -> Option<(String, String)> {
        parse_remote_url(url).map(|r| (r.host, r.slug.to_string()))
    }

    fn gh(slug: &str) -> Option<(String, String)> {
        Some(("github.com".into(), slug.into()))
    }

    #[test]
    fn ssh_forms() {
        assert_eq!(
            parsed("git@github.com:acme/payments.git"),
            gh("acme/payments")
        );
        assert_eq!(parsed("git@github.com:acme/payments"), gh("acme/payments"));
        assert_eq!(
            parsed("ssh://git@github.com/acme/payments.git"),
            gh("acme/payments")
        );
        assert_eq!(
            parsed("ssh://git@github.com:22/acme/payments"),
            gh("acme/payments")
        );
        assert_eq!(parsed("github.com:acme/payments.git"), gh("acme/payments"));
    }

    #[test]
    fn https_forms() {
        assert_eq!(
            parsed("https://github.com/acme/payments.git"),
            gh("acme/payments")
        );
        assert_eq!(
            parsed("https://github.com/acme/payments/"),
            gh("acme/payments")
        );
        assert_eq!(
            parsed("https://x-access-token:abc@GitHub.com/acme/payments.git"),
            gh("acme/payments")
        );
        assert_eq!(
            parsed("git://github.com/acme/payments.git"),
            gh("acme/payments")
        );
    }

    #[test]
    fn a_fork_is_the_forking_owners_repo() {
        assert_eq!(
            parsed("git@github.com:my-user/payments.git"),
            gh("my-user/payments")
        );
    }

    #[test]
    fn enterprise_hosts() {
        let repo = parse_remote_url("https://github.acme.dev/team/app.git").unwrap();
        assert_eq!(repo.host, "github.acme.dev");
        assert!(!repo.is_github_com());
    }

    #[test]
    fn not_a_repo_url() {
        assert_eq!(parsed("/srv/git/app.git"), None);
        assert_eq!(parsed("C:/repos/app"), None);
        assert_eq!(parsed("https://github.com/acme"), None);
        assert_eq!(parsed("https://github.com/acme/app/tree/main"), None);
        assert_eq!(parsed("ftp://github.com/acme/app"), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(
            RepoSlug::parse("acme/app"),
            Some(RepoSlug::new("acme", "app"))
        );
        assert_eq!(RepoSlug::parse("acme"), None);
        assert_eq!(RepoSlug::parse("a/b/c"), None);
    }
}
