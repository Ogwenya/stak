use std::collections::{BTreeMap, BTreeSet};

use super::{PrState, PullRequest, RepoSlug, push};
use crate::{
    Error, Result,
    detect::suggest_name,
    git::{Git, branch, repo},
    ops::{self, Edit},
    stack::{Stack, StackStore},
    sync::{Plan, PlanKind},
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

/// Open PRs that continue `stack` upward from its top branch, such as one
/// opened on GitHub's site: (branch, PR), bottom to top. Stops where two PRs
/// sit on the same branch, since a stack is a single chain.
pub fn on_top(
    repo: &RepoSlug,
    pulls: &[PullRequest],
    stack: &Stack,
    stacks: &[Stack],
) -> Vec<(String, u64)> {
    let mut found: Vec<(String, u64)> = Vec::new();
    let Some(top) = stack.top() else {
        return found;
    };
    let mut at = top.name.as_str();
    loop {
        let mut above = pulls.iter().filter(|p| {
            p.state == PrState::Open
                && p.base == at
                && p.is_from(repo, &p.head)
                && !stacks.iter().any(|s| s.contains(&p.head))
                && !found.iter().any(|(b, _)| *b == p.head)
        });
        let (Some(pull), None) = (above.next(), above.next()) else {
            return found;
        };
        found.push((pull.head.clone(), pull.number));
        at = &pull.head;
    }
}

/// Fetches and puts `branches` from [`on_top`] on top of `stack`, creating the
/// local branches that aren't here yet. Nothing is merged or checked out.
pub fn add_on_top(
    git: &Git,
    stack: &Stack,
    branches: &[(String, u64)],
    remote: &str,
) -> Result<Stack> {
    push::fetch(git, remote)?;
    // Fetching takes a while, so the stack may have been edited meanwhile.
    let saved = StackStore::for_repo(&repo::open(git)?).load()?;
    if !saved.contains(stack) {
        return Err(Error::InvalidStack(format!(
            "{} changed in the meantime; try again",
            stack.name
        )));
    }
    let mut after = stack.clone();
    for (b, number) in branches {
        after.push(b.as_str())?;
        after.set_pr(b, Some(*number))?;
    }
    let edit = Edit {
        before: Some(stack.clone()),
        plan: Plan {
            kind: PlanKind::Insert,
            stack: after.name.clone(),
            steps: Vec::new(),
        },
        after: after.clone(),
    };
    ops::apply(git, edit, |git| {
        branches
            .iter()
            .try_for_each(|(b, _)| create_local(git, b, remote))
    })?;
    Ok(after)
}

/// Creates local branch `name` tracking the one on `remote`, as last fetched.
/// Does nothing if the branch exists.
pub fn create_local(git: &Git, name: &str, remote: &str) -> Result<()> {
    if branch::exists(git, name)? {
        return Ok(());
    }
    if !branch::ref_exists(git, &branch::remote_ref(remote, name))? {
        return Err(Error::GitHub(format!(
            "{name} isn't on {remote}; it may have been deleted"
        )));
    }
    let upstream = format!("{remote}/{name}");
    git.run(["branch", "--quiet", "--track", name, upstream.as_str()])?;
    Ok(())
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
        create_local(git, b, remote)?;
    }
    store.save(&stacks)?;
    Ok(stack)
}
