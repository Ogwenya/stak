use super::{Edit, require_branch};
use crate::{
    Error, Result,
    git::{Git, branch, repo},
    stack::{Stack, StackStore},
    sync::{Plan, PlanKind, SyncEngine, plan::merge_up},
};

/// Creates an empty stack on `base`.
pub fn new_stack(git: &Git, name: &str, base: &str) -> Result<Stack> {
    require_branch(git, base.trim())?;
    let stack = Stack::new(name, base)?;
    let repo = repo::open(git)?;
    let store = StackStore::for_repo(&repo);
    if store.load()?.iter().any(|s| s.name == stack.name) {
        return Err(Error::InvalidStack(format!(
            "there is already a stack named {}",
            stack.name
        )));
    }
    super::replace_stack(&store, None, Some(&stack))?;
    Ok(stack)
}

/// Creates `branch` on top of the stack, from the top branch (or the base),
/// and checks it out. Uncommitted changes come along, as with `git switch -c`.
pub fn add_new_branch(git: &Git, stack: &Stack, new: &str) -> Result<Stack> {
    let new = new.trim();
    if branch::exists(git, new)? {
        return Err(Error::InvalidStack(format!(
            "{new} already exists; add it with insert instead"
        )));
    }
    let start = stack
        .top()
        .map_or(stack.base.as_str(), |b| b.name.as_str())
        .to_owned();
    let mut after = stack.clone();
    after.push(new)?;
    let edit = Edit {
        before: Some(stack.clone()),
        plan: Plan {
            kind: PlanKind::Insert,
            stack: after.name.clone(),
            steps: Vec::new(),
        },
        after: after.clone(),
    };
    super::apply(git, edit, |git| {
        git.run(["switch", "--quiet", "--create", new, start.as_str()])?;
        Ok(())
    })?;
    Ok(after)
}

/// Puts an existing branch into the stack at `index` (0 = bottom). Its new
/// parent is merged into it, then everything above merges up.
pub fn insert_existing(git: &Git, stack: &Stack, existing: &str, index: usize) -> Result<Edit> {
    require_branch(git, existing.trim())?;
    let mut after = stack.clone();
    after.insert(index, existing)?;
    Ok(Edit {
        before: Some(stack.clone()),
        plan: merge_up(PlanKind::Insert, &after, index),
        after,
    })
}

/// Applies an edit from [`insert_existing`].
pub fn apply_insert(git: &Git, edit: Edit) -> Result<Option<SyncEngine>> {
    super::apply(git, edit, |_| Ok(()))
}

/// Starts a stack with the checked-out branch on top of the repository's main
/// branch. Named after the branch unless `name` is given.
pub fn from_current(git: &Git, name: Option<&str>, remote: &str) -> Result<Stack> {
    let current = repo::head(git)?
        .branch()
        .map(str::to_owned)
        .ok_or_else(|| Error::InvalidStack("check out a branch first".into()))?;
    if branch::looks_like_base(&current) {
        return Err(Error::InvalidStack(format!(
            "{current} is a base branch; check out the branch you're working on"
        )));
    }
    let base = repo::default_branch(git, remote)?
        .ok_or_else(|| Error::InvalidStack("can't tell which branch is the main one".into()))?;
    let name = match name {
        Some(n) => n.to_owned(),
        None => crate::detect::suggest_name(std::slice::from_ref(&current)),
    };
    let repo = repo::open(git)?;
    let store = StackStore::for_repo(&repo);
    let mut stacks = store.load()?;
    if let Some(owner) = stacks.iter().find(|s| s.contains(&current)) {
        return Err(Error::InvalidStack(format!(
            "{current} is already in {}",
            owner.name
        )));
    }
    if stacks.iter().any(|s| s.name == name) {
        return Err(Error::InvalidStack(format!(
            "there is already a stack named {name}"
        )));
    }
    let mut stack = Stack::new(name, base)?;
    stack.push(current.as_str())?;
    stacks.push(stack.clone());
    store.save(&stacks)?;
    Ok(stack)
}
