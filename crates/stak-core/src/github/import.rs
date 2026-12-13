use std::collections::{BTreeMap, BTreeSet};

use super::{PrState, PullRequest, RepoSlug, push};
use crate::{
    Error, Result,
    detect::suggest_name,
    git::{Git, branch, repo},
    stack::{Stack, StackStore},
};

/// A chain of open PRs, each based on the branch of the one below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedChain {
    pub base: String,
    /// Bottom to top: (branch, PR).
    pub branches: Vec<(String, u64)>,
    pub suggested_name: String,
}

/// Rebuilds stacks from open PRs in `repo`: a PR whose base is another open
/// PR's branch sits on that PR. Chains start at a PR on a branch that isn't a
/// PR's, and end at a fork. PRs from forks are left out.
pub fn find(repo: &RepoSlug, pulls: &[PullRequest], stacks: &[Stack]) -> Vec<ImportedChain> {
    let taken: BTreeSet<&str> = stacks
        .iter()
        .flat_map(|s| s.branches.iter().map(|b| b.name.as_str()))
        .collect();
    let open: Vec<&PullRequest> = pulls
        .iter()
        .filter(|p| p.state == PrState::Open && p.is_from(repo, &p.head))
        .filter(|p| !taken.contains(p.head.as_str()))
        .collect();
    let heads: BTreeSet<&str> = open.iter().map(|p| p.head.as_str()).collect();
    let mut on: BTreeMap<&str, Vec<&PullRequest>> = BTreeMap::new();
    for pull in &open {
        on.entry(pull.base.as_str()).or_default().push(pull);
    }

    let mut chains = Vec::new();
    for (base, roots) in &on {
        if heads.contains(base) {
            continue;
        }
        for root in roots {
            let mut branches = vec![(root.head.clone(), root.number)];
            let mut at = root.head.as_str();
            while let Some([only]) = on.get(at).map(Vec::as_slice) {
                branches.push((only.head.clone(), only.number));
                at = only.head.as_str();
            }
            if branches.len() < 2 {
                continue;
            }
            let names: Vec<String> = branches.iter().map(|(b, _)| b.clone()).collect();
            chains.push(ImportedChain {
                base: (*base).to_owned(),
                suggested_name: suggest_name(&names),
                branches,
            });
        }
    }
    chains
}

/// Fetches, creates local branches for PR branches that aren't here yet
/// (tracking the remote), and saves the chain as a stack. Existing local
/// branches are left as they are.
pub fn adopt(git: &Git, chain: &ImportedChain, name: &str, remote: &str) -> Result<Stack> {
    push::fetch(git, remote)?;
    let mut stack = Stack::new(name, &chain.base)?;
    for (b, number) in &chain.branches {
        stack.push(b.as_str())?;
        stack.set_pr(b, Some(*number))?;
    }
    let store = StackStore::for_repo(&repo::open(git)?);
    let mut stacks = store.load()?;
    if stacks.iter().any(|s| s.name == stack.name) {
        return Err(Error::InvalidStack(format!(
            "there is already a stack named {}",
            stack.name
        )));
    }
    stacks.push(stack.clone());
    store.check(&stacks)?;

    for b in std::iter::once(&chain.base).chain(chain.branches.iter().map(|(b, _)| b)) {
        if branch::exists(git, b)? {
            continue;
        }
        let upstream = format!("{remote}/{b}");
        if !branch::ref_exists(git, &branch::remote_ref(remote, b))? {
            return Err(Error::GitHub(format!(
                "{b} isn't on {remote}; it may have been deleted"
            )));
        }
        git.run([
            "branch",
            "--quiet",
            "--track",
            b.as_str(),
            upstream.as_str(),
        ])?;
    }
    store.save(&stacks)?;
    Ok(stack)
}
