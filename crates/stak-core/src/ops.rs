pub mod create;
pub mod edit_base;
pub mod land;
pub mod remove;
pub mod reorder;
pub mod undo;

use std::collections::BTreeMap;

use crate::{
    Error, Result,
    git::{Git, branch, repo},
    stack::{Stack, StackStore},
    sync::{Plan, SyncEngine},
};

/// A change to a stack: the stack before and after, and the merges that make
/// the branches match the new shape. Nothing is touched until [`apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// `None` when the edit creates the stack.
    pub before: Option<Stack>,
    pub after: Stack,
    pub plan: Plan,
}

/// Applies `edit`: saves an undo record with every branch tip it could touch,
/// runs `prepare` (for git changes an edit makes before merging), saves the
/// new stack, and starts the merges. Returns the engine to run, or `None` when
/// there is nothing to merge. If anything fails before the merges start, the
/// edit is undone.
pub fn apply(
    git: &Git,
    edit: Edit,
    prepare: impl FnOnce(&Git) -> Result<()>,
) -> Result<Option<SyncEngine>> {
    let repo = repo::open(git)?;
    let git = git.at(&repo.root);
    if SyncEngine::in_progress(&git)? {
        return Err(Error::SyncInProgress);
    }
    if !edit.plan.is_empty() {
        repo::ensure_clean(&git)?;
    }
    let store = StackStore::for_repo(&repo);

    let mut names: Vec<&str> = edit
        .after
        .branches
        .iter()
        .map(|b| b.name.as_str())
        .collect();
    if let Some(before) = &edit.before {
        names.extend(before.branches.iter().map(|b| b.name.as_str()));
    }
    let mut tips = BTreeMap::new();
    for name in names {
        let tip = match branch::exists(&git, name)? {
            true => Some(branch::tip(&git, &branch::local_ref(name))?),
            false => None,
        };
        tips.insert(name.to_owned(), tip);
    }
    undo::save(
        &store,
        undo::UndoRecord::new(
            edit.after.name.clone(),
            edit.before.clone(),
            tips,
            repo.head.branch().map(str::to_owned),
        ),
    )?;

    let result = (|| {
        prepare(&git)?;
        replace_stack(
            &store,
            edit.before.as_ref().map(|s| s.name.as_str()),
            Some(&edit.after),
        )?;
        if edit.plan.is_empty() {
            Ok(None)
        } else {
            SyncEngine::start(&git, edit.plan).map(Some)
        }
    })();
    if let Err(err) = &result {
        tracing::warn!("edit failed, undoing: {err}");
        if let Err(undo_err) = undo::undo(&git, &edit.after.name) {
            tracing::error!("could not undo the failed edit: {undo_err}");
        }
    }
    result
}

/// Puts `new` where the stack named `old` was (or at the end), or removes
/// `old` when `new` is `None`.
pub(crate) fn replace_stack(
    store: &StackStore,
    old: Option<&str>,
    new: Option<&Stack>,
) -> Result<()> {
    let mut stacks = store.load()?;
    let index = old.and_then(|name| stacks.iter().position(|s| s.name == name));
    match (index, new) {
        (Some(i), Some(new)) => stacks[i] = new.clone(),
        (Some(i), None) => {
            stacks.remove(i);
        }
        (None, Some(new)) => stacks.push(new.clone()),
        (None, None) => {}
    }
    store.save(&stacks)
}

/// The commits on `rev` that aren't on `not`, leaving out merge commits.
pub(crate) fn count_commits(git: &Git, rev: &str, not: &[&str]) -> Result<u32> {
    let mut args = vec!["rev-list", "--count", "--no-merges", rev];
    let excluded: Vec<String> = not.iter().map(|n| format!("^{n}")).collect();
    args.extend(excluded.iter().map(String::as_str));
    let out = git.run(args)?;
    out.trim()
        .parse()
        .map_err(|_| Error::Sync(format!("unexpected rev-list output: {out}")))
}

pub(crate) fn require_branch(git: &Git, name: &str) -> Result<()> {
    if branch::exists(git, name)? {
        Ok(())
    } else {
        Err(Error::InvalidStack(format!(
            "there is no branch named {name}"
        )))
    }
}
