use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use ureq::{Agent, http::Response};

use super::{
    Forge, NewPull, PrState, PullRequest, PullUpdate, RepoInfo, RepoSlug, Review, ReviewKind,
    auth::Token,
};
use crate::{Error, Result};

pub const API_URL: &str = "https://api.github.com";
const PAGE_SIZE: usize = 100;

pub(crate) fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!("stak/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// GitHub's REST API.
pub struct GitHub {
    agent: Agent,
    api_url: String,
    token: Token,
}

impl GitHub {
    pub fn new(token: Token) -> Self {
        Self::with_api_url(token, API_URL)
    }

    /// For GitHub Enterprise: `https://<host>/api/v3`.
    pub fn with_api_url(token: Token, api_url: impl Into<String>) -> Self {
        Self {
            agent: agent(),
            api_url: api_url.into().trim_end_matches('/').to_owned(),
            token,
        }
    }

    /// The API URL for a host: github.com's, or an Enterprise server's.
    pub fn api_url_for(host: &str) -> String {
        if host.eq_ignore_ascii_case("github.com") {
            API_URL.to_owned()
        } else {
            format!("https://{host}/api/v3")
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self
            .agent
            .get(format!("{}{path}", self.api_url))
            .header("Authorization", format!("Bearer {}", self.token.expose()))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .map_err(transport_error)?;
        read(response)
    }

    fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let url = format!("{}{path}", self.api_url);
        let auth = format!("Bearer {}", self.token.expose());
        let response = match method {
            "POST" => self.agent.post(url),
            "PATCH" => self.agent.patch(url),
            other => unreachable!("unsupported method {other}"),
        }
        .header("Authorization", auth)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send_json(body)
        .map_err(transport_error)?;
        read(response)
    }
}

/// Pages of repositories to list for "clone from GitHub": up to 300.
const REPO_PAGES: u32 = 3;

impl Forge for GitHub {
    fn user_repos(&self) -> Result<Vec<RepoSlug>> {
        #[derive(Deserialize)]
        struct Wire {
            full_name: String,
        }
        let mut repos = Vec::new();
        for page in 1..=REPO_PAGES {
            let batch: Vec<Wire> = self.get(&format!(
                "/user/repos?sort=pushed&per_page={PAGE_SIZE}&page={page}"
            ))?;
            let last = batch.len() < PAGE_SIZE;
            repos.extend(batch.iter().filter_map(|r| RepoSlug::parse(&r.full_name)));
            if last {
                break;
            }
        }
        Ok(repos)
    }

    fn repository(&self, repo: &RepoSlug) -> Result<RepoInfo> {
        let wire: WireRepo = self.get(&format!("/repos/{repo}"))?;
        Ok(wire.into_info())
    }

    fn open_pulls(&self, repo: &RepoSlug) -> Result<Vec<PullRequest>> {
        let mut pulls = Vec::new();
        for page in 1.. {
            let batch: Vec<WirePull> = self.get(&format!(
                "/repos/{repo}/pulls?state=open&per_page={PAGE_SIZE}&page={page}"
            ))?;
            let last = batch.len() < PAGE_SIZE;
            pulls.extend(batch.into_iter().map(WirePull::into_pull));
            if last {
                break;
            }
        }
        Ok(pulls)
    }

    fn pull(&self, repo: &RepoSlug, number: u64) -> Result<PullRequest> {
        let wire: WirePull = self.get(&format!("/repos/{repo}/pulls/{number}"))?;
        Ok(wire.into_pull())
    }

    fn reviews(&self, repo: &RepoSlug, number: u64) -> Result<Vec<Review>> {
        let mut reviews = Vec::new();
        for page in 1.. {
            let batch: Vec<WireReview> = self.get(&format!(
                "/repos/{repo}/pulls/{number}/reviews?per_page={PAGE_SIZE}&page={page}"
            ))?;
            let last = batch.len() < PAGE_SIZE;
            reviews.extend(batch.into_iter().filter_map(WireReview::into_review));
            if last {
                break;
            }
        }
        Ok(reviews)
    }

    fn create_pull(&self, repo: &RepoSlug, pull: &NewPull) -> Result<PullRequest> {
        #[derive(Serialize)]
        struct Body<'a> {
            title: &'a str,
            head: &'a str,
            base: &'a str,
            body: &'a str,
            draft: bool,
        }
        let wire: WirePull = self.send(
            "POST",
            &format!("/repos/{repo}/pulls"),
            &Body {
                title: &pull.title,
                head: &pull.head,
                base: &pull.base,
                body: &pull.body,
                draft: pull.draft,
            },
        )?;
        Ok(wire.into_pull())
    }

    fn update_pull(
        &self,
        repo: &RepoSlug,
        number: u64,
        update: &PullUpdate,
    ) -> Result<PullRequest> {
        #[derive(Serialize)]
        struct Body<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            base: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            body: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            state: Option<&'a str>,
        }
        let wire: WirePull = self.send(
            "PATCH",
            &format!("/repos/{repo}/pulls/{number}"),
            &Body {
                base: update.base.as_deref(),
                body: update.body.as_deref(),
                state: update.close.then_some("closed"),
            },
        )?;
        Ok(wire.into_pull())
    }
}

pub(crate) fn read<T: DeserializeOwned>(mut response: Response<ureq::Body>) -> Result<T> {
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let limits = RateHeaders {
        remaining: header("x-ratelimit-remaining"),
        reset: header("x-ratelimit-reset"),
        retry_after: header("retry-after"),
    };
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(transport_error)?;
    check_status(status, &limits, &text, now_secs())?;
    serde_json::from_str(&text)
        .map_err(|err| Error::GitHub(format!("unexpected response from GitHub: {err}")))
}

#[derive(Debug, Default)]
pub(crate) struct RateHeaders {
    pub remaining: Option<String>,
    pub reset: Option<String>,
    pub retry_after: Option<String>,
}

/// Turns an HTTP status into stak's errors: a rejected token, a used-up rate
/// limit (with when to retry), or GitHub's own message.
pub(crate) fn check_status(status: u16, limits: &RateHeaders, body: &str, now: u64) -> Result<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if status == 401 {
        return Err(Error::TokenRejected);
    }
    let out_of_calls = limits.remaining.as_deref() == Some("0");
    if (status == 403 || status == 429) && (out_of_calls || limits.retry_after.is_some()) {
        let retry_after_secs = limits
            .retry_after
            .as_deref()
            .and_then(|s| s.parse().ok())
            .or_else(|| {
                let reset: u64 = limits.reset.as_deref()?.parse().ok()?;
                Some(reset.saturating_sub(now))
            });
        return Err(Error::RateLimited { retry_after_secs });
    }

    #[derive(Deserialize)]
    struct Message {
        message: Option<String>,
        #[serde(default)]
        errors: Vec<Detail>,
    }
    #[derive(Deserialize)]
    struct Detail {
        message: Option<String>,
    }
    let message = match serde_json::from_str::<Message>(body) {
        Ok(parsed) => {
            let mut text = parsed.message.unwrap_or_else(|| "request failed".into());
            let details: Vec<String> = parsed
                .errors
                .into_iter()
                .filter_map(|e| e.message)
                .collect();
            if !details.is_empty() {
                text = format!("{text}: {}", details.join("; "));
            }
            text
        }
        Err(_) => body.trim().chars().take(200).collect(),
    };
    Err(Error::GitHub(format!("{message} (HTTP {status})")))
}

/// Network failures become [`Error::Offline`]; anything else is a GitHub error.
pub(crate) fn transport_error(err: ureq::Error) -> Error {
    match err {
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed => Error::Offline(err.to_string()),
        other => Error::GitHub(other.to_string()),
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Deserialize)]
struct WireRepo {
    full_name: String,
    default_branch: String,
    #[serde(default)]
    parent: Option<WireParent>,
}

#[derive(Deserialize)]
struct WireParent {
    full_name: String,
}

impl WireRepo {
    fn into_info(self) -> RepoInfo {
        let slug = RepoSlug::parse(&self.full_name)
            .unwrap_or_else(|| RepoSlug::new(self.full_name.clone(), ""));
        RepoInfo {
            slug,
            default_branch: self.default_branch,
            fork_of: self.parent.and_then(|p| RepoSlug::parse(&p.full_name)),
        }
    }
}

#[derive(Deserialize)]
struct WirePull {
    number: u64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged_at: Option<String>,
    html_url: String,
    head: WireRef,
    base: WireRef,
}

#[derive(Deserialize)]
struct WireRef {
    #[serde(rename = "ref")]
    name: String,
    #[serde(default)]
    label: Option<String>,
}

impl WirePull {
    fn into_pull(self) -> PullRequest {
        let state = match (self.state.as_str(), self.merged_at.is_some()) {
            (_, true) => PrState::Merged,
            ("open", _) => PrState::Open,
            _ => PrState::Closed,
        };
        let head_owner = self
            .head
            .label
            .as_deref()
            .and_then(|label| label.split_once(':'))
            .map(|(owner, _)| owner.to_owned());
        PullRequest {
            number: self.number,
            title: self.title,
            body: self.body.unwrap_or_default(),
            head: self.head.name,
            head_owner,
            base: self.base.name,
            state,
            draft: self.draft,
            url: self.html_url,
        }
    }
}

#[derive(Deserialize)]
struct WireReview {
    user: Option<WireUser>,
    state: String,
}

#[derive(Deserialize)]
struct WireUser {
    login: String,
}

impl WireReview {
    fn into_review(self) -> Option<Review> {
        let kind = match self.state.as_str() {
            "APPROVED" => ReviewKind::Approved,
            "CHANGES_REQUESTED" => ReviewKind::ChangesRequested,
            "COMMENTED" => ReviewKind::Commented,
            "DISMISSED" => ReviewKind::Dismissed,
            _ => ReviewKind::Pending,
        };
        Some(Review {
            user: self.user?.login,
            kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(remaining: Option<&str>, reset: Option<&str>, retry: Option<&str>) -> RateHeaders {
        RateHeaders {
            remaining: remaining.map(Into::into),
            reset: reset.map(Into::into),
            retry_after: retry.map(Into::into),
        }
    }

    #[test]
    fn success_passes() {
        assert!(check_status(201, &RateHeaders::default(), "{}", 0).is_ok());
    }

    #[test]
    fn a_rejected_token_asks_to_sign_in_again() {
        let err = check_status(401, &RateHeaders::default(), "{}", 0).unwrap_err();
        assert!(matches!(err, Error::TokenRejected));
    }

    #[test]
    fn rate_limits_say_when_to_retry() {
        let err =
            check_status(403, &limits(Some("0"), Some("1600"), None), "{}", 1000).unwrap_err();
        assert!(matches!(
            err,
            Error::RateLimited {
                retry_after_secs: Some(600)
            }
        ));

        let err = check_status(429, &limits(None, None, Some("30")), "{}", 0).unwrap_err();
        assert!(matches!(
            err,
            Error::RateLimited {
                retry_after_secs: Some(30)
            }
        ));
    }

    #[test]
    fn a_forbidden_call_with_calls_left_is_not_a_rate_limit() {
        let body = r#"{"message":"Resource not accessible by integration"}"#;
        let err = check_status(403, &limits(Some("4999"), None, None), body, 0).unwrap_err();
        assert_eq!(
            err.to_string(),
            "GitHub: Resource not accessible by integration (HTTP 403)"
        );
    }

    #[test]
    fn validation_errors_include_githubs_details() {
        let body = r#"{"message":"Validation Failed","errors":[{"message":"A pull request already exists for acme:feat/x."}]}"#;
        let err = check_status(422, &RateHeaders::default(), body, 0).unwrap_err();
        assert_eq!(
            err.to_string(),
            "GitHub: Validation Failed: A pull request already exists for acme:feat/x. (HTTP 422)"
        );
    }

    #[test]
    fn network_failures_are_offline() {
        assert!(matches!(
            transport_error(ureq::Error::HostNotFound),
            Error::Offline(_)
        ));
        assert!(matches!(
            transport_error(ureq::Error::ConnectionFailed),
            Error::Offline(_)
        ));
        assert!(matches!(
            transport_error(ureq::Error::BadUri("x".into())),
            Error::GitHub(_)
        ));
    }

    #[test]
    fn reads_pull_request_json() {
        let json = r#"{
            "number": 415, "title": "Summary card & checkout form", "body": null,
            "state": "open", "draft": true, "merged_at": null,
            "html_url": "https://github.com/acme/payments/pull/415",
            "head": {"ref": "feat/checkout-ui", "label": "acme:feat/checkout-ui"},
            "base": {"ref": "feat/checkout-validation", "label": "acme:feat/checkout-validation"}
        }"#;
        let pull = serde_json::from_str::<WirePull>(json).unwrap().into_pull();
        assert_eq!(pull.number, 415);
        assert_eq!(pull.head, "feat/checkout-ui");
        assert_eq!(pull.head_owner.as_deref(), Some("acme"));
        assert_eq!(pull.base, "feat/checkout-validation");
        assert_eq!(pull.state, PrState::Open);
        assert!(pull.draft);
        assert_eq!(pull.body, "");

        let merged = json.replace(
            r#""merged_at": null"#,
            r#""merged_at": "2026-12-01T10:00:00Z""#,
        );
        let pull = serde_json::from_str::<WirePull>(&merged)
            .unwrap()
            .into_pull();
        assert_eq!(pull.state, PrState::Merged);
    }

    #[test]
    fn reads_a_forks_parent() {
        let json = r#"{"full_name":"my-user/payments","default_branch":"main",
                       "fork":true,"parent":{"full_name":"acme/payments"}}"#;
        let info = serde_json::from_str::<WireRepo>(json).unwrap().into_info();
        assert_eq!(info.slug, RepoSlug::new("my-user", "payments"));
        assert_eq!(info.fork_of, Some(RepoSlug::new("acme", "payments")));
    }

    #[test]
    fn enterprise_api_urls() {
        assert_eq!(GitHub::api_url_for("github.com"), API_URL);
        assert_eq!(
            GitHub::api_url_for("github.acme.dev"),
            "https://github.acme.dev/api/v3"
        );
    }
}
