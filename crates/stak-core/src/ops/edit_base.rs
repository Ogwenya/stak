use super::{Edit, count_commits, require_branch};
use crate::{
    Error, Result,
    git::{Git, branch},
    stack::Stack,
    sync::{PlanKind, SyncEngine, plan::merge_up},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditBasePreview {
    pub edit: Edit,
    /// Commits the stack already took from the old base that the new base
    /// doesn't have. Merging can't take them out, so they show up in the
    /// bottom PR against the new base.
    pub commits_left_behind: u32,
}

/// Moves `stack` onto `new_base`: the new base is merged into the bottom
/// branch, then everything merges up. Finish then points the bottom PR at the
/// new base.
pub fn prepare(git: &Git, stack: &Stack, new_base: &str) -> Result<EditBasePreview> {
    let new_base = new_base.trim();
    if new_base == stack.base {
        return Err(Error::InvalidStack(format!(
            "{} is already on {new_base}",
            stack.name
        )));
    }
    if stack.contains(new_base) {
        return Err(Error::InvalidStack(format!(
            "{new_base} is in the stack, so it can't be its base"
        )));
    }
    require_branch(git, new_base)?;

    let mut after = stack.clone();
    after.base = new_base.to_owned();
    after.validate()?;

    let commits_left_behind = match stack.branches.first() {
        Some(bottom) if branch::exists(git, &stack.base)? && branch::exists(git, &bottom.name)? => {
            match branch::merge_base(git, &bottom.name, &stack.base)? {
                Some(fork) => count_commits(git, &fork, &[new_base])?,
                None => 0,
            }
        }
        _ => 0,
    };

    Ok(EditBasePreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan: merge_up(PlanKind::EditBase, &after, 0),
            after,
        },
        commits_left_behind,
    })
}

/// Applies the edit and starts its merges.
pub fn apply(git: &Git, preview: EditBasePreview) -> Result<Option<SyncEngine>> {
    super::apply(git, preview.edit, |_| Ok(()))
}
