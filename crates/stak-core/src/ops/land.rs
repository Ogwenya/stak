use super::Edit;
use crate::{
    Error, Result,
    git::{Git, branch},
    github::{PrState, PullRequest, push},
    stack::Stack,
    sync::{MergeStep, PlanKind, SyncEngine, plan::merge_up},
};

/// True when the bottom branch has landed in the base: its PR shows merged, or
/// the remote base already contains it.
pub fn bottom_landed(
    git: &Git,
    stack: &Stack,
    remote: &str,
    pull: Option<&PullRequest>,
) -> Result<bool> {
    let Some(bottom) = stack.branches.first() else {
        return Ok(false);
    };
    if pull.is_some_and(|p| p.state == PrState::Merged) {
        return Ok(true);
    }
    let base = branch::remote_ref(remote, &stack.base);
    Ok(branch::ref_exists(git, &base)?
        && branch::exists(git, &bottom.name)?
        && branch::contains(git, &base, &branch::local_ref(&bottom.name))?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandPreview {
    pub edit: Edit,
    pub landed: String,
}

/// After the bottom PR merges: fetches, drops the bottom branch from the stack,
/// and merges the remote base into the next branch and on up. Finish then
/// points the next PR at the base. The landed branch itself is kept locally.
pub fn prepare(git: &Git, stack: &Stack, remote: &str) -> Result<LandPreview> {
    let bottom = stack
        .branches
        .first()
        .ok_or_else(|| Error::InvalidStack(format!("{} has no branches to land", stack.name)))?
        .name
        .clone();
    push::fetch(git, remote)?;

    let mut after = stack.clone();
    after.remove(&bottom)?;
    let mut plan = merge_up(PlanKind::Land, &after, 0);
    if let Some(first) = plan.steps.first_mut() {
        *first = MergeStep::new(branch::remote_ref(remote, &stack.base), first.into.clone());
    }
    Ok(LandPreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan,
            after,
        },
        landed: bottom,
    })
}

/// Applies the edit and starts its merges.
pub fn apply(git: &Git, preview: LandPreview) -> Result<Option<SyncEngine>> {
    super::apply(git, preview.edit, |_| Ok(()))
}
