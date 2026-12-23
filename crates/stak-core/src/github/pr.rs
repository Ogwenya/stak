use std::collections::{BTreeMap, HashMap};

use super::{Forge, RepoSlug};
use crate::{Result, stack::Stack};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
    /// The branch the PR merges from.
    pub head: String,
    /// Owner of the repository `head` lives in, when GitHub says.
    pub head_owner: Option<String>,
    /// The branch the PR merges into.
    pub base: String,
    pub state: PrState,
    pub draft: bool,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub user: String,
    pub kind: ReviewKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewKind {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
    Pending,
}

/// What reviewers think of a PR overall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    None,
    Approved { count: u32 },
    ChangesRequested,
}

/// A stack branch's PR and its review state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchPr {
    pub pull: PullRequest,
    pub review: ReviewState,
}

impl PullRequest {
    /// True when this PR is from `branch` in `repo`, not a same-named branch in
    /// someone's fork.
    pub fn is_from(&self, repo: &RepoSlug, branch: &str) -> bool {
        self.head == branch
            && self
                .head_owner
                .as_deref()
                .is_none_or(|owner| owner.eq_ignore_ascii_case(&repo.owner))
    }
}

/// Each reviewer's latest approval or change request counts; comments don't
/// change it, and a dismissal clears it. Any change request outweighs approvals.
pub fn summarize_reviews(reviews: &[Review]) -> ReviewState {
    let mut latest: HashMap<&str, ReviewKind> = HashMap::new();
    for review in reviews {
        match review.kind {
            ReviewKind::Approved | ReviewKind::ChangesRequested => {
                latest.insert(&review.user, review.kind);
            }
            ReviewKind::Dismissed => {
                latest.remove(review.user.as_str());
            }
            ReviewKind::Commented | ReviewKind::Pending => {}
        }
    }
    if latest.values().any(|k| *k == ReviewKind::ChangesRequested) {
        return ReviewState::ChangesRequested;
    }
    match latest.len() {
        0 => ReviewState::None,
        n => ReviewState::Approved { count: n as u32 },
    }
}

/// The PR for each branch of `stack`: the open PR from the branch, or else the
/// one the stack recorded (which may since have merged or closed). Review state
/// is fetched for open PRs.
pub fn for_stack(
    forge: &dyn Forge,
    repo: &RepoSlug,
    stack: &Stack,
) -> Result<BTreeMap<String, BranchPr>> {
    let open = forge.open_pulls(repo)?;
    let mut found = BTreeMap::new();
    for entry in &stack.branches {
        let pull = match open.iter().find(|p| p.is_from(repo, &entry.name)) {
            Some(pull) => pull.clone(),
            None => match entry.pr {
                Some(number) => forge.pull(repo, number)?,
                None => continue,
            },
        };
        let review = match pull.state {
            PrState::Open => summarize_reviews(&forge.reviews(repo, pull.number)?),
            _ => ReviewState::None,
        };
        found.insert(entry.name.clone(), BranchPr { pull, review });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(user: &str, kind: ReviewKind) -> Review {
        Review {
            user: user.into(),
            kind,
        }
    }

    #[test]
    fn latest_decision_per_reviewer_counts() {
        use ReviewKind::*;
        assert_eq!(summarize_reviews(&[]), ReviewState::None);
        assert_eq!(
            summarize_reviews(&[r("ana", Approved), r("ana", Commented), r("bo", Approved)]),
            ReviewState::Approved { count: 2 }
        );
        assert_eq!(
            summarize_reviews(&[r("ana", ChangesRequested), r("ana", Approved)]),
            ReviewState::Approved { count: 1 }
        );
        assert_eq!(
            summarize_reviews(&[r("ana", Approved), r("bo", ChangesRequested)]),
            ReviewState::ChangesRequested
        );
        assert_eq!(
            summarize_reviews(&[r("ana", Approved), r("ana", Dismissed)]),
            ReviewState::None
        );
    }

    #[test]
    fn a_same_named_branch_in_a_fork_is_not_ours() {
        let repo = RepoSlug::new("acme", "app");
        let mut pull = PullRequest {
            number: 1,
            title: String::new(),
            body: String::new(),
            head: "feat/x".into(),
            head_owner: Some("someone-else".into()),
            base: "main".into(),
            state: PrState::Open,
            draft: false,
            url: String::new(),
        };
        assert!(!pull.is_from(&repo, "feat/x"));
        pull.head_owner = Some("Acme".into());
        assert!(pull.is_from(&repo, "feat/x"));
        assert!(!pull.is_from(&repo, "feat/y"));
    }
}
