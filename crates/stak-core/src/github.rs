pub mod auth;
pub mod client;
pub mod finish;
pub mod import;
pub mod map;
pub mod pr;
pub mod push;
pub mod remote;

pub use client::GitHub;
pub use finish::{FinishOptions, FinishReport, finish};
pub use pr::{BranchPr, PrState, PullRequest, Review, ReviewKind, ReviewState};
pub use remote::{RemoteRepo, RepoSlug};

use crate::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    pub slug: RepoSlug,
    pub default_branch: String,
    /// The repository this one is a fork of. Stacked PRs are opened in the
    /// repository the branches are pushed to, since each PR's base is the branch
    /// below it and that branch only exists there.
    pub fork_of: Option<RepoSlug>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPull {
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PullUpdate {
    pub base: Option<String>,
    pub body: Option<String>,
    /// Close the PR without merging.
    pub close: bool,
}

/// A code host stak opens and updates pull requests on. [`GitHub`] is the real
/// one; tests use an in-memory one. GitLab or Bitbucket would be another.
pub trait Forge {
    fn repository(&self, repo: &RepoSlug) -> Result<RepoInfo>;
    fn open_pulls(&self, repo: &RepoSlug) -> Result<Vec<PullRequest>>;
    fn pull(&self, repo: &RepoSlug, number: u64) -> Result<PullRequest>;
    /// Reviews in the order they were submitted.
    fn reviews(&self, repo: &RepoSlug, number: u64) -> Result<Vec<Review>>;
    fn create_pull(&self, repo: &RepoSlug, pull: &NewPull) -> Result<PullRequest>;
    fn update_pull(&self, repo: &RepoSlug, number: u64, update: &PullUpdate)
    -> Result<PullRequest>;
    /// Repositories the signed-in user can access, most recently pushed first.
    fn user_repos(&self) -> Result<Vec<RepoSlug>>;
}
