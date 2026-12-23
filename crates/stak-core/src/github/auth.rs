use std::{fmt, io::ErrorKind, process::Command, thread, time::Duration};

use serde::Deserialize;

use crate::{Error, Result};

const KEYCHAIN_SERVICE: &str = "stak";
pub const DEFAULT_HOST: &str = "github.com";
/// The GitHub OAuth App client ID for browser sign-in. Set at build time or at
/// run time; without it, browser sign-in is unavailable.
pub const CLIENT_ID_ENV: &str = "STAK_GITHUB_CLIENT_ID";
/// Read in this order before gh and the keychain.
pub const TOKEN_ENVS: [&str; 3] = ["STAK_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"];

#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Env(&'static str),
    GhCli,
    Keychain,
}

/// Finds a token without asking the user: an environment variable, then the
/// GitHub CLI's, then one stak saved in the OS keychain. `None` means the user
/// has to sign in.
pub fn find_token(host: &str) -> Result<Option<(Token, TokenSource)>> {
    Ok(pick_token(
        |name| std::env::var(name).ok(),
        || gh_token("gh", host),
        || keychain_token(host),
    ))
}

/// The order tokens are looked for in, apart from where they come from.
pub fn pick_token(
    env: impl Fn(&str) -> Option<String>,
    gh: impl FnOnce() -> Option<String>,
    keychain: impl FnOnce() -> Option<String>,
) -> Option<(Token, TokenSource)> {
    let usable = |t: String| (!t.trim().is_empty()).then(|| Token::new(t.trim()));
    for name in TOKEN_ENVS {
        if let Some(token) = env(name).and_then(usable) {
            return Some((token, TokenSource::Env(name)));
        }
    }
    if let Some(token) = gh().and_then(usable) {
        return Some((token, TokenSource::GhCli));
    }
    keychain()
        .and_then(usable)
        .map(|t| (t, TokenSource::Keychain))
}

/// The token `gh auth token` prints, or `None` when gh isn't installed or isn't
/// signed in to `host`.
pub fn gh_token(program: &str, host: &str) -> Option<String> {
    let output = match Command::new(program)
        .args(["auth", "token", "--hostname", host])
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            if err.kind() != ErrorKind::NotFound {
                tracing::warn!("could not run {program}: {err}");
            }
            return None;
        }
    };
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn keychain_token(host: &str) -> Option<String> {
    let entry = match keyring::Entry::new(KEYCHAIN_SERVICE, host) {
        Ok(entry) => entry,
        Err(err) => {
            tracing::warn!("keychain unavailable: {err}");
            return None;
        }
    };
    match entry.get_password() {
        Ok(token) => Some(token),
        Err(keyring::Error::NoEntry) => None,
        Err(err) => {
            tracing::warn!("could not read the keychain: {err}");
            None
        }
    }
}

/// Saves a token from browser sign-in so the user signs in once.
pub fn save_to_keychain(host: &str, token: &Token) -> Result<()> {
    keyring::Entry::new(KEYCHAIN_SERVICE, host)
        .and_then(|entry| entry.set_password(token.expose()))
        .map_err(|err| Error::GitHub(format!("could not save the token to the keychain: {err}")))
}

pub fn forget_keychain_token(host: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, host)
        .map_err(|err| Error::GitHub(format!("keychain unavailable: {err}")))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(Error::GitHub(format!(
            "could not remove the token from the keychain: {err}"
        ))),
    }
}

pub fn client_id() -> Option<String> {
    std::env::var(CLIENT_ID_ENV)
        .ok()
        .or_else(|| option_env!("STAK_GITHUB_CLIENT_ID").map(str::to_owned))
        .filter(|id| !id.trim().is_empty())
}

/// The code the user types at `verification_uri` during browser sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    /// Seconds until the code expires.
    pub expires_in: u64,
    /// Seconds to wait between polls.
    pub interval: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    Token(Token),
    /// The user hasn't finished in the browser yet.
    Pending,
    /// Polling too fast: wait this many more seconds between polls.
    SlowDown(u64),
    Expired,
    Denied,
}

/// Browser sign-in with GitHub's OAuth device flow: show the user a code, they
/// enter it on github.com, and stak polls until they approve.
pub struct DeviceFlow {
    agent: ureq::Agent,
    base_url: String,
    client_id: String,
}

impl DeviceFlow {
    pub fn new(host: &str) -> Result<Self> {
        let client_id = client_id().ok_or(Error::DeviceFlowUnavailable)?;
        Ok(Self {
            agent: super::client::agent(),
            base_url: format!("https://{host}"),
            client_id,
        })
    }

    pub fn start(&self) -> Result<DeviceCode> {
        let mut response = self
            .agent
            .post(format!("{}/login/device/code", self.base_url))
            .header("Accept", "application/json")
            .send_form([("client_id", self.client_id.as_str()), ("scope", "repo")])
            .map_err(super::client::transport_error)?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(super::client::transport_error)?;
        serde_json::from_str(&text)
            .map_err(|_| Error::GitHub(format!("unexpected sign-in response: {text}")))
    }

    pub fn poll(&self, code: &DeviceCode) -> Result<Poll> {
        let mut response = self
            .agent
            .post(format!("{}/login/oauth/access_token", self.base_url))
            .header("Accept", "application/json")
            .send_form([
                ("client_id", self.client_id.as_str()),
                ("device_code", code.device_code.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .map_err(super::client::transport_error)?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(super::client::transport_error)?;
        parse_poll(&text)
    }

    /// Polls until the user approves, declines, or the code expires.
    pub fn wait(&self, code: &DeviceCode) -> Result<Token> {
        let mut interval = code.interval.max(1);
        loop {
            thread::sleep(Duration::from_secs(interval));
            match self.poll(code)? {
                Poll::Token(token) => return Ok(token),
                Poll::Pending => {}
                Poll::SlowDown(extra) => interval += extra.max(5),
                Poll::Expired => {
                    return Err(Error::GitHub(
                        "the sign-in code expired; start again".into(),
                    ));
                }
                Poll::Denied => return Err(Error::GitHub("sign-in was declined".into())),
            }
        }
    }
}

pub fn parse_poll(text: &str) -> Result<Poll> {
    #[derive(Deserialize)]
    struct Raw {
        access_token: Option<String>,
        error: Option<String>,
        interval: Option<u64>,
    }
    let raw: Raw = serde_json::from_str(text)
        .map_err(|_| Error::GitHub(format!("unexpected sign-in response: {text}")))?;
    if let Some(token) = raw.access_token {
        return Ok(Poll::Token(Token::new(token)));
    }
    Ok(match raw.error.as_deref() {
        Some("authorization_pending") => Poll::Pending,
        Some("slow_down") => Poll::SlowDown(raw.interval.unwrap_or(5)),
        Some("expired_token") => Poll::Expired,
        Some("access_denied") => Poll::Denied,
        other => {
            return Err(Error::GitHub(format!(
                "sign-in failed: {}",
                other.unwrap_or("no token in the response")
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn env_beats_gh_beats_keychain() {
        let some = |t: &str| {
            let t = t.to_owned();
            move || Some(t)
        };
        let (token, source) =
            pick_token(env(&[("GITHUB_TOKEN", "e")]), some("g"), some("k")).unwrap();
        assert_eq!(
            (token.expose(), source),
            ("e", TokenSource::Env("GITHUB_TOKEN"))
        );

        let (token, source) = pick_token(env(&[]), some("g"), some("k")).unwrap();
        assert_eq!((token.expose(), source), ("g", TokenSource::GhCli));

        let (token, source) = pick_token(env(&[]), || None, some("k")).unwrap();
        assert_eq!((token.expose(), source), ("k", TokenSource::Keychain));

        assert!(pick_token(env(&[("GH_TOKEN", "  ")]), || None, || None).is_none());
    }

    #[test]
    fn stak_token_wins_over_the_generic_ones() {
        let vars = [("GITHUB_TOKEN", "generic"), ("STAK_GITHUB_TOKEN", "mine")];
        let (token, _) = pick_token(env(&vars), || None, || None).unwrap();
        assert_eq!(token.expose(), "mine");
    }

    #[test]
    fn works_without_gh_installed() {
        assert_eq!(gh_token("stak-test-no-such-program", DEFAULT_HOST), None);
    }

    #[test]
    fn tokens_never_show_in_debug_output() {
        assert_eq!(format!("{:?}", Token::new("ghp_secret")), "Token(***)");
    }

    #[test]
    fn reads_device_flow_poll_answers() {
        assert_eq!(
            parse_poll(r#"{"access_token":"gho_x","token_type":"bearer","scope":"repo"}"#).unwrap(),
            Poll::Token(Token::new("gho_x"))
        );
        assert_eq!(
            parse_poll(r#"{"error":"authorization_pending"}"#).unwrap(),
            Poll::Pending
        );
        assert_eq!(
            parse_poll(r#"{"error":"slow_down","interval":10}"#).unwrap(),
            Poll::SlowDown(10)
        );
        assert_eq!(
            parse_poll(r#"{"error":"expired_token"}"#).unwrap(),
            Poll::Expired
        );
        assert_eq!(
            parse_poll(r#"{"error":"access_denied"}"#).unwrap(),
            Poll::Denied
        );
        assert!(parse_poll(r#"{"error":"incorrect_client_credentials"}"#).is_err());
    }
}
