use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Error, Result,
    git::{Git, branch, repo},
    github::{PrState, PullRequest},
    stack::{Stack, StackStore},
};

/// A chain of local branches that already looks like a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedChain {
    pub base: String,
    /// Bottom to top.
    pub branches: Vec<String>,
    /// Open PR number per branch, where there is one.
    pub prs: BTreeMap<String, u64>,
    /// Open PRs whose base isn't the branch below them: (branch, PR, its base).
    /// Finish fixes these; nothing else changes.
    pub pr_bases_differ: Vec<(String, u64, String)>,
    pub suggested_name: String,
}

impl DetectedChain {
    /// `main → feat/refunds-model → feat/refunds-api → feat/refunds-ui`
    pub fn path(&self) -> String {
        std::iter::once(self.base.as_str())
            .chain(self.branches.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" → ")
    }

    /// `3 branches · 2 open PRs`
    pub fn summary(&self) -> String {
        let count = |n: usize, one: &str, many: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {many}"),
        };
        format!(
            "{} · {}",
            count(self.branches.len(), "branch", "branches"),
            count(self.prs.len(), "open PR", "open PRs")
        )
    }
}

/// Finds chains among local branches that aren't in a stack yet: each branch
/// contains the tip of the one below, from a base branch up. Where an open PR
/// names its base and the branch contains that base, the PR decides the
/// parent. Forks end a chain; a single branch on a base isn't a chain.
pub fn detect(
    git: &Git,
    stacks: &[Stack],
    pulls: &[PullRequest],
    remote: &str,
) -> Result<Vec<DetectedChain>> {
    let in_stacks: BTreeSet<&str> = stacks
        .iter()
        .flat_map(|s| s.branches.iter().map(|b| b.name.as_str()))
        .collect();
    let all = branch::list_local(git)?;
    let default = repo::default_branch(git, remote)?;
    let open: BTreeMap<&str, &PullRequest> = pulls
        .iter()
        .filter(|p| p.state == PrState::Open)
        .map(|p| (p.head.as_str(), p))
        .collect();
    let pr_heads: BTreeSet<&str> = open.keys().copied().collect();
    let is_base = |name: &str| {
        Some(name) == default.as_deref()
            || branch::looks_like_base(name)
            || (pulls.iter().any(|p| p.base == name) && !pr_heads.contains(name))
    };

    let mut tips = BTreeMap::new();
    for name in &all {
        tips.insert(name.as_str(), branch::tip(git, &branch::local_ref(name))?);
    }

    // The parent of each candidate branch.
    let mut parent: BTreeMap<&str, &str> = BTreeMap::new();
    for name in all.iter().map(String::as_str) {
        if is_base(name) || in_stacks.contains(name) {
            continue;
        }
        let contained = branch::merged_into(git, &branch::local_ref(name))?;
        // Branches below this one: their tips are in it, and they aren't the
        // same commit (two branches on one commit can't be ordered).
        let below: Vec<&str> = contained
            .iter()
            .filter_map(|b| tips.get_key_value(b.as_str()).map(|(k, _)| *k))
            .filter(|b| *b != name && tips.get(b) != tips.get(name) && !in_stacks.contains(b))
            .collect();

        // The nearest branches below: those no other branch below contains.
        // Several on one commit count as one; the main branch is preferred.
        let mut nearest = maximal(git, &below, &tips)?;
        let preferred = |b: &&str| (Some(*b) != default.as_deref(), !is_base(b), b.to_string());
        let chosen = match open.get(name).map(|p| p.base.as_str()) {
            Some(base) if nearest.contains(&base) => Some(base),
            _ if nearest.is_empty() => closest_base(
                git,
                name,
                all.iter().map(String::as_str).filter(|b| is_base(b)),
            )?,
            _ if nearest.iter().all(|b| tips.get(b) == tips.get(nearest[0])) => {
                nearest.sort_by_key(preferred);
                Some(nearest[0])
            }
            // Built on two branches at once: not part of a chain.
            _ => None,
        };
        if let Some(p) = chosen {
            parent.insert(name, p);
        }
    }

    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (child, p) in &parent {
        children.entry(p).or_default().push(child);
    }

    let mut chains = Vec::new();
    for base in all.iter().map(String::as_str).filter(|b| is_base(b)) {
        for first in children.get(base).into_iter().flatten() {
            let mut branches = vec![first.to_string()];
            let mut at = *first;
            while let Some([only]) = children.get(at).map(Vec::as_slice) {
                branches.push(only.to_string());
                at = only;
            }
            if branches.len() < 2 {
                continue;
            }
            let mut prs = BTreeMap::new();
            let mut pr_bases_differ = Vec::new();
            for (i, name) in branches.iter().enumerate() {
                if let Some(pull) = open.get(name.as_str()) {
                    prs.insert(name.clone(), pull.number);
                    let below = if i == 0 {
                        base
                    } else {
                        branches[i - 1].as_str()
                    };
                    if pull.base != below {
                        pr_bases_differ.push((name.clone(), pull.number, pull.base.clone()));
                    }
                }
            }
            chains.push(DetectedChain {
                suggested_name: suggest_name(&branches),
                base: base.to_owned(),
                branches,
                prs,
                pr_bases_differ,
            });
        }
    }
    Ok(chains)
}

/// The branches in `below` that no other branch in `below` contains, apart
/// from ones on the same commit.
fn maximal<'a>(
    git: &Git,
    below: &[&'a str],
    tips: &BTreeMap<&str, String>,
) -> Result<Vec<&'a str>> {
    let mut found = Vec::new();
    for c in below {
        let mut covered = false;
        for d in below {
            if c != d
                && tips.get(c) != tips.get(d)
                && branch::contains(git, &branch::local_ref(d), &branch::local_ref(c))?
            {
                covered = true;
                break;
            }
        }
        if !covered {
            found.push(*c);
        }
    }
    Ok(found)
}

fn closest_base<'a>(
    git: &Git,
    name: &str,
    bases: impl Iterator<Item = &'a str>,
) -> Result<Option<&'a str>> {
    let mut best: Option<(&str, u32)> = None;
    for base in bases {
        let Some(fork) = branch::merge_base(git, name, base)? else {
            continue;
        };
        let distance = crate::ops::count_commits(git, name, &[fork.as_str()])?;
        if best.is_none_or(|(_, d)| distance < d) {
            best = Some((base, distance));
        }
    }
    Ok(best.map(|(b, _)| b))
}

/// "Refunds" from feat/refunds-model, feat/refunds-api, feat/refunds-ui: the
/// words the branch names share, after any `prefix/`.
pub fn suggest_name(branches: &[String]) -> String {
    let words = |b: &str| -> Vec<String> {
        b.rsplit('/')
            .next()
            .unwrap_or(b)
            .split(['-', '_', '.'])
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let lists: Vec<Vec<String>> = branches.iter().map(|b| words(b)).collect();
    let mut shared: Vec<String> = Vec::new();
    if let Some(first) = lists.first() {
        for (i, word) in first.iter().enumerate() {
            if lists.iter().all(|l| l.get(i) == Some(word)) {
                shared.push(word.clone());
            } else {
                break;
            }
        }
        if shared.is_empty() {
            shared = first.clone();
        }
    }
    let name = shared.join(" ");
    let mut chars = name.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => "Stack".into(),
    }
}

/// Saves a detected chain as a stack named `name`. Rewrites nothing: branches
/// stay where they are, and PR bases that differ are left for Finish.
pub fn adopt(git: &Git, chain: &DetectedChain, name: &str) -> Result<Stack> {
    let mut stack = Stack::new(name, &chain.base)?;
    for b in &chain.branches {
        if !branch::exists(git, b)? {
            return Err(Error::InvalidStack(format!(
                "{b} no longer exists; detect again"
            )));
        }
        stack.push(b.as_str())?;
        stack.set_pr(b, chain.prs.get(b).copied())?;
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
    store.save(&stacks)?;
    Ok(stack)
}
