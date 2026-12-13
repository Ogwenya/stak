use std::collections::BTreeSet;

use super::Stack;
use crate::{
    Result,
    git::{
        Git,
        branch::{self, AheadBehind, local_ref, remote_ref},
    },
};

pub const DEFAULT_REMOTE: &str = "origin";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackStatus {
    pub base: BaseStatus,
    /// Same order as the stack: bottom to top.
    pub branches: Vec<BranchStatus>,
    /// Index of the lowest branch that is behind its parent. A sync merges into
    /// it and every branch above it.
    pub sync_from: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseStatus {
    pub name: String,
    pub exists: bool,
    pub remote: RemoteState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchStatus {
    pub name: String,
    /// The branch this one is compared with: the nearest one below that still
    /// exists, or the base. `None` when not even the base exists.
    pub parent: Option<String>,
    pub state: BranchState,
    /// Commits this branch adds on top of its parent, merges left out.
    pub own_commits: u32,
    pub remote: RemoteState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchState {
    InSync,
    /// The parent has commits this branch lacks.
    BehindParent {
        commits: u32,
    },
    /// Has everything its parent has, but a branch further down is behind, so
    /// this one will be too once the sync reaches it.
    WaitsOn {
        branch: String,
    },
    /// Renamed or deleted outside stak.
    Missing {
        fix: MissingFix,
    },
    /// Nothing below it exists, not even the base.
    ParentMissing,
}

/// How a branch compares with its copy on the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteState {
    LocalOnly,
    UpToDate,
    /// Has commits not pushed yet.
    Ahead {
        commits: u32,
    },
    /// Someone pushed commits this branch doesn't have.
    Behind {
        commits: u32,
    },
    Diverged {
        ahead: u32,
        behind: u32,
    },
}

/// What stak offers for a branch that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingFix {
    /// It was renamed with `git branch -m`: follow the new name.
    Renamed { to: String },
    /// It was deleted, but its last commit still exists: put the branch back.
    Recreate { at: String },
    /// Nothing to recover it from: take it out of the stack.
    RemoveFromStack,
}

impl StackStatus {
    pub fn is_in_sync(&self) -> bool {
        self.sync_from.is_none()
    }

    /// The branches a sync must merge into, bottom to top.
    pub fn needs_sync(&self) -> Vec<&str> {
        let Some(from) = self.sync_from else {
            return Vec::new();
        };
        self.branches[from..]
            .iter()
            .filter(|b| !matches!(b.state, BranchState::Missing { .. }))
            .map(|b| b.name.as_str())
            .collect()
    }

    /// The branch whose new commits put the stack out of sync, and how many it
    /// got: "checkout-validation got 2 new commits". It is the base when the
    /// bottom branch is the first one behind.
    pub fn changed_branch(&self) -> Option<(&str, u32)> {
        let first = &self.branches[self.sync_from?];
        match (&first.parent, &first.state) {
            (Some(parent), BranchState::BehindParent { commits }) => {
                Some((parent.as_str(), *commits))
            }
            _ => None,
        }
    }

    pub fn missing(&self) -> impl Iterator<Item = (&str, &MissingFix)> {
        self.branches.iter().filter_map(|b| match &b.state {
            BranchState::Missing { fix } => Some((b.name.as_str(), fix)),
            _ => None,
        })
    }
}

/// Works out where every branch of `stack` stands, against its parent and
/// against `remote`.
pub fn compute(git: &Git, stack: &Stack, remote: &str) -> Result<StackStatus> {
    let local = branch::list_local(git)?;

    let base_exists = local.contains(&stack.base);
    let base = BaseStatus {
        name: stack.base.clone(),
        exists: base_exists,
        remote: if base_exists {
            remote_state(git, remote, &stack.base)?
        } else {
            RemoteState::LocalOnly
        },
    };

    let mut parent = base_exists.then(|| stack.base.clone());
    let mut branches = Vec::with_capacity(stack.len());
    let mut sync_from = None;
    let mut out_of_sync_below = false;

    for (index, entry) in stack.branches.iter().enumerate() {
        if !local.contains(&entry.name) {
            branches.push(BranchStatus {
                name: entry.name.clone(),
                parent: parent.clone(),
                state: BranchState::Missing {
                    fix: missing_fix(git, stack, &local, &entry.name, entry.last_tip.as_deref())?,
                },
                own_commits: 0,
                remote: RemoteState::LocalOnly,
            });
            // The branch above is compared with the nearest one that exists.
            continue;
        }

        let here = local_ref(&entry.name);
        let (state, own_commits) = match &parent {
            None => (BranchState::ParentMissing, 0),
            Some(p) => {
                let there = local_ref(p);
                let AheadBehind { behind, .. } = branch::ahead_behind(git, &here, &there)?;
                let state = if behind > 0 {
                    BranchState::BehindParent { commits: behind }
                } else if out_of_sync_below {
                    BranchState::WaitsOn { branch: p.clone() }
                } else {
                    BranchState::InSync
                };
                (state, branch::own_commits(git, &here, &there)?)
            }
        };

        if matches!(state, BranchState::BehindParent { .. }) {
            if sync_from.is_none() {
                sync_from = Some(index);
            }
            out_of_sync_below = true;
        }

        branches.push(BranchStatus {
            name: entry.name.clone(),
            parent: parent.clone(),
            state,
            own_commits,
            remote: remote_state(git, remote, &entry.name)?,
        });
        parent = Some(entry.name.clone());
    }

    Ok(StackStatus {
        base,
        branches,
        sync_from,
    })
}

pub fn remote_state(git: &Git, remote: &str, branch: &str) -> Result<RemoteState> {
    let upstream = remote_ref(remote, branch);
    if !branch::ref_exists(git, &upstream)? {
        return Ok(RemoteState::LocalOnly);
    }
    let AheadBehind { ahead, behind } = branch::ahead_behind(git, &local_ref(branch), &upstream)?;
    Ok(match (ahead, behind) {
        (0, 0) => RemoteState::UpToDate,
        (ahead, 0) => RemoteState::Ahead { commits: ahead },
        (0, behind) => RemoteState::Behind { commits: behind },
        (ahead, behind) => RemoteState::Diverged { ahead, behind },
    })
}

fn missing_fix(
    git: &Git,
    stack: &Stack,
    local: &BTreeSet<String>,
    name: &str,
    last_tip: Option<&str>,
) -> Result<MissingFix> {
    // Only branches the stack doesn't already use can be the new name.
    let candidates = local
        .iter()
        .map(String::as_str)
        .filter(|b| *b != stack.base && !stack.contains(b));
    if let Some(to) = branch::find_rename(git, name, candidates)? {
        return Ok(MissingFix::Renamed { to });
    }
    if let Some(tip) = last_tip {
        if branch::commit_exists(git, tip)? {
            return Ok(MissingFix::Recreate { at: tip.to_owned() });
        }
    }
    Ok(MissingFix::RemoveFromStack)
}

/// Applies a fix from [`MissingFix`] to `branch`.
pub fn apply_fix(git: &Git, stack: &mut Stack, branch: &str, fix: &MissingFix) -> Result<()> {
    match fix {
        MissingFix::Renamed { to } => stack.rename_branch(branch, to.clone()),
        MissingFix::Recreate { at } => git.run(["branch", branch, at.as_str()]).map(drop),
        MissingFix::RemoveFromStack => stack.remove(branch).map(drop),
    }
}

/// Records each branch's current commit in the stack, so a branch deleted
/// later can be put back. Returns true when anything changed, meaning the
/// stack should be saved.
pub fn record_tips(git: &Git, stack: &mut Stack) -> Result<bool> {
    let local = branch::list_local(git)?;
    let mut changed = false;
    for entry in &mut stack.branches {
        if !local.contains(&entry.name) {
            continue;
        }
        let tip = branch::tip(git, &local_ref(&entry.name))?;
        if entry.last_tip.as_deref() != Some(tip.as_str()) {
            entry.last_tip = Some(tip);
            changed = true;
        }
    }
    Ok(changed)
}
