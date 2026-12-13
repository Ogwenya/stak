use std::collections::HashSet;

use super::{Edit, count_commits};
use crate::{
    Error, Result,
    git::{Git, branch},
    stack::Stack,
    sync::{MergeStep, PlanKind, SyncEngine, plan::merge_up},
};

/// A branch that sits on a different branch after the reorder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reparent {
    pub branch: String,
    pub pr: Option<u64>,
    pub old_parent: String,
    pub new_parent: String,
}

/// `holder` already has commits of `branch`, which now sits above it. A merge
/// can't take them out, so they stay in the holder's PR until `branch` lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCommits {
    pub holder: String,
    pub holder_pr: Option<u64>,
    pub branch: String,
    pub branch_pr: Option<u64>,
    pub commits: u32,
}

impl HeldCommits {
    pub fn message(&self) -> String {
        let pr = |pr: Option<u64>, name: &str| match pr {
            Some(n) => format!("#{n}"),
            None => name.to_owned(),
        };
        format!(
            "{} already has the commits from {}. A merge can't take them out, so they stay in {}'s diff until {} lands.",
            self.holder,
            self.branch,
            pr(self.holder_pr, &self.holder),
            pr(self.branch_pr, &self.branch),
        )
    }
}

/// What a reorder changes, as the Changes panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderPreview {
    pub edit: Edit,
    /// Branches with a new parent, bottom to top.
    pub reparented: Vec<Reparent>,
    pub held: Vec<HeldCommits>,
}

impl ReorderPreview {
    /// Each re-parented branch gets its new parent merged in, bottom to top.
    pub fn merges(&self) -> Vec<MergeStep> {
        self.reparented
            .iter()
            .map(|r| MergeStep::new(r.new_parent.clone(), r.branch.clone()))
            .collect()
    }

    /// PRs whose base changes: (PR, new base).
    pub fn base_changes(&self) -> Vec<(u64, String)> {
        self.reparented
            .iter()
            .filter_map(|r| Some((r.pr?, r.new_parent.clone())))
            .collect()
    }
}

/// Puts the branches of `stack` in `order`, bottom to top. Every branch from the
/// lowest re-parented one up gets its parent merged in, which carries the new
/// parents' changes all the way up.
pub fn prepare(git: &Git, stack: &Stack, order: &[&str]) -> Result<ReorderPreview> {
    let same_set = order.len() == stack.len()
        && order.iter().collect::<HashSet<_>>().len() == order.len()
        && order.iter().all(|b| stack.contains(b));
    if !same_set {
        return Err(Error::InvalidStack(
            "a new order must list every branch of the stack once".into(),
        ));
    }

    let mut after = stack.clone();
    after.branches = order
        .iter()
        .map(|name| stack.get(name).cloned().expect("checked above"))
        .collect();

    let mut reparented = Vec::new();
    for (index, entry) in after.branches.iter().enumerate() {
        let old_index = stack.position(&entry.name).expect("same branches");
        let (old_parent, new_parent) = (stack.parent_of(old_index), after.parent_of(index));
        if old_parent != new_parent {
            reparented.push(Reparent {
                branch: entry.name.clone(),
                pr: entry.pr,
                old_parent: old_parent.to_owned(),
                new_parent: new_parent.to_owned(),
            });
        }
    }

    let mut held = Vec::new();
    for (holder_index, holder) in after.branches.iter().enumerate() {
        let holder_old = stack.position(&holder.name).expect("same branches");
        for moved in &after.branches[holder_index + 1..] {
            let moved_old = stack.position(&moved.name).expect("same branches");
            if moved_old >= holder_old {
                continue;
            }
            let commits = held_count(git, stack, moved_old, &holder.name)?;
            if commits > 0 {
                held.push(HeldCommits {
                    holder: holder.name.clone(),
                    holder_pr: holder.pr,
                    branch: moved.name.clone(),
                    branch_pr: moved.pr,
                    commits,
                });
            }
        }
    }

    let first_change = reparented
        .first()
        .and_then(|r| after.position(&r.branch))
        .unwrap_or(after.len());
    Ok(ReorderPreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan: merge_up(PlanKind::Reorder, &after, first_change),
            after,
        },
        reparented,
        held,
    })
}

/// How many of the branch at `index`'s own commits `holder` already has.
fn held_count(git: &Git, stack: &Stack, index: usize, holder: &str) -> Result<u32> {
    let name = &stack.branches[index].name;
    let parent = stack.parent_of(index);
    if !branch::exists(git, name)? || !branch::exists(git, holder)? || !branch::exists(git, parent)?
    {
        return Ok(0);
    }
    let own = count_commits(git, name, &[parent])?;
    let not_held = count_commits(git, name, &[parent, holder])?;
    Ok(own - not_held)
}

/// Applies the edit and starts its merges.
pub fn apply(git: &Git, preview: ReorderPreview) -> Result<Option<SyncEngine>> {
    super::apply(git, preview.edit, |_| Ok(()))
}
