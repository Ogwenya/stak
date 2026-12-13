use std::collections::BTreeMap;

use crate::{
    Error, Result,
    git::{Git, branch},
    stack::Stack,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushNeed {
    /// The remote doesn't have the branch yet.
    New,
    /// The remote has an older commit of the branch; pushing fast-forwards it.
    Ahead,
    UpToDate,
    /// The remote has commits the local branch doesn't. Pushing would need force.
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushPlan {
    pub remote: String,
    /// Every stack branch that exists locally, bottom to top.
    pub branches: Vec<(String, PushNeed)>,
    /// Branch tips on the remote, as `ls-remote` saw them.
    pub remote_tips: BTreeMap<String, String>,
}

impl PushPlan {
    pub fn to_push(&self) -> impl Iterator<Item = &str> {
        self.branches
            .iter()
            .filter(|(_, need)| matches!(need, PushNeed::New | PushNeed::Ahead))
            .map(|(name, _)| name.as_str())
    }

    pub fn moved(&self) -> Vec<String> {
        self.branches
            .iter()
            .filter(|(_, need)| *need == PushNeed::Moved)
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub fn on_remote(&self, branch: &str) -> bool {
        self.remote_tips.contains_key(branch)
    }
}

/// Branch tips on `remote` right now, asked of the remote itself rather than
/// read from possibly stale remote-tracking refs.
pub fn remote_tips(git: &Git, remote: &str) -> Result<BTreeMap<String, String>> {
    let out = git.run(["ls-remote", "--heads", remote])?;
    Ok(out
        .lines()
        .filter_map(|line| {
            let (commit, refname) = line.split_once('\t')?;
            let name = refname.strip_prefix("refs/heads/")?;
            Some((name.to_owned(), commit.to_owned()))
        })
        .collect())
}

/// What a push of `stack` to `remote` would do. Never plans a force push: a
/// branch the remote moved is reported as [`PushNeed::Moved`].
pub fn plan(git: &Git, stack: &Stack, remote: &str) -> Result<PushPlan> {
    let remote_tips = remote_tips(git, remote)?;
    let mut branches = Vec::new();
    for entry in &stack.branches {
        if !branch::exists(git, &entry.name)? {
            continue;
        }
        let local = branch::tip(git, &branch::local_ref(&entry.name))?;
        let need = match remote_tips.get(&entry.name) {
            None => PushNeed::New,
            Some(theirs) if *theirs == local => PushNeed::UpToDate,
            Some(theirs) => {
                let known = branch::commit_exists(git, theirs)?;
                if known && branch::contains(git, &local, theirs)? {
                    PushNeed::Ahead
                } else {
                    PushNeed::Moved
                }
            }
        };
        branches.push((entry.name.clone(), need));
    }
    Ok(PushPlan {
        remote: remote.to_owned(),
        branches,
        remote_tips,
    })
}

/// Pushes one branch without force and sets it to track the remote branch.
pub fn push_branch(git: &Git, remote: &str, branch: &str) -> Result<()> {
    let spec = format!("refs/heads/{branch}:refs/heads/{branch}");
    git.run(["push", "--quiet", "--set-upstream", remote, spec.as_str()])?;
    Ok(())
}

/// Updates the remote-tracking refs, the first half of "fetch then sync".
pub fn fetch(git: &Git, remote: &str) -> Result<()> {
    git.run(["fetch", "--quiet", "--prune", remote])?;
    Ok(())
}

/// Turns a moved remote into the error that tells the user what to do.
pub fn ensure_not_moved(plan: &PushPlan) -> Result<()> {
    let branches = plan.moved();
    if branches.is_empty() {
        Ok(())
    } else {
        Err(Error::RemoteMoved {
            remote: plan.remote.clone(),
            branches,
        })
    }
}
