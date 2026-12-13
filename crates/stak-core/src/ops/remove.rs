use super::{Edit, count_commits};
use crate::{
    Error, Result,
    git::{Git, branch, repo},
    github::{Forge, PullUpdate, RepoSlug},
    stack::Stack,
    sync::{PlanKind, SyncEngine, plan::merge_up},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RemoveOptions {
    /// Delete the local branch too.
    pub delete_branch: bool,
    /// Add a commit to the branch above that reverts the removed branch's
    /// changes, so they leave the rest of the stack.
    pub revert: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovePreview {
    pub edit: Edit,
    pub branch: String,
    pub pr: Option<u64>,
    /// The branch above, which moves onto the removed branch's parent.
    pub child: Option<String>,
    /// The removed branch's own commits, which the branch above keeps: merging
    /// can't take them out. A revert commit undoes their changes.
    pub commits_kept: u32,
}

impl RemovePreview {
    pub fn warning(&self) -> Option<String> {
        let child = self.child.as_deref()?;
        (self.commits_kept > 0).then(|| {
            format!(
                "{child} keeps the {} from {}. Add a revert commit to take the changes out.",
                plural(self.commits_kept),
                self.branch
            )
        })
    }
}

fn plural(n: u32) -> String {
    match n {
        1 => "1 commit".into(),
        n => format!("{n} commits"),
    }
}

/// Takes `branch` out of `stack`. The branch above moves onto the removed
/// branch's parent; that parent is merged into it, then everything merges up.
pub fn prepare(git: &Git, stack: &Stack, branch_name: &str) -> Result<RemovePreview> {
    let index = stack
        .position(branch_name)
        .ok_or_else(|| Error::InvalidStack(format!("{branch_name} isn't in {}", stack.name)))?;
    let parent = stack.parent_of(index).to_owned();
    let child = stack.child_of(index).map(|b| b.name.clone());
    let pr = stack.branches[index].pr;

    let commits_kept = match &child {
        Some(child)
            if [branch_name, &parent, child]
                .iter()
                .all(|b| branch::exists(git, b).unwrap_or(false)) =>
        {
            let own = count_commits(git, branch_name, &[&parent])?;
            own - count_commits(git, branch_name, &[&parent, child])?
        }
        _ => 0,
    };

    let mut after = stack.clone();
    after.remove(branch_name)?;
    Ok(RemovePreview {
        edit: Edit {
            before: Some(stack.clone()),
            plan: merge_up(PlanKind::Remove, &after, index),
            after,
        },
        branch: branch_name.to_owned(),
        pr,
        child,
        commits_kept,
    })
}

/// Applies the removal. The revert commit and the branch delete happen before
/// the merges, and undo puts both back.
pub fn apply(
    git: &Git,
    preview: RemovePreview,
    options: RemoveOptions,
) -> Result<Option<SyncEngine>> {
    let RemovePreview {
        edit,
        branch: removed,
        child,
        ..
    } = preview;
    let parent = edit
        .before
        .as_ref()
        .and_then(|s| s.position(&removed).map(|i| s.parent_of(i).to_owned()))
        .unwrap_or_default();
    let revert_into = child.filter(|_| options.revert);

    super::apply(git, edit, |git| {
        if let Some(child) = &revert_into {
            if !branch::exists(git, &removed)? {
                return Err(Error::Sync(format!(
                    "{removed} doesn't exist, so there is nothing to revert"
                )));
            }
            revert(git, &parent, &removed, child)?;
        }
        if options.delete_branch && branch::exists(git, &removed)? {
            if repo::open(git)?.head.branch() == Some(removed.as_str()) {
                let fallback = revert_into.as_deref().unwrap_or(&parent);
                git.run(["checkout", "--quiet", fallback])?;
            }
            git.run(["branch", "--quiet", "-D", removed.as_str()])?;
        }
        Ok(())
    })
}

/// Commits on `child` the reverse of `removed`'s own changes: the diff from
/// where it last took `parent` to its tip.
fn revert(git: &Git, parent: &str, removed: &str, child: &str) -> Result<()> {
    repo::ensure_clean(git)?;
    let repo = repo::open(git)?;
    let back_to = match &repo.head {
        crate::git::Head::Branch(b) => b.clone(),
        crate::git::Head::Detached { commit } => commit.clone(),
        crate::git::Head::Unborn(_) => {
            return Err(Error::Sync(
                "commit something before removing a branch".into(),
            ));
        }
    };
    let range = format!("{parent}...{removed}");
    let patch = git.output(["diff", "--binary", "--full-index", range.as_str()])?;
    if !patch.status.success() {
        return Err(crate::git::runner::failure(
            &["diff".into(), range.clone().into()],
            &patch,
        ));
    }
    if patch.stdout.is_empty() {
        return Ok(());
    }
    let patch_path = repo.git_dir.join("stak").join("revert.patch");
    crate::atomic::write(&patch_path, &patch.stdout)?;

    git.run(["checkout", "--quiet", child])?;
    let path = patch_path.to_string_lossy().into_owned();
    let applied = git.output(["apply", "--index", "--reverse", "--3way", path.as_str()])?;
    let _ = std::fs::remove_file(&patch_path);
    if !applied.status.success() {
        git.run(["reset", "--quiet", "--hard"])?;
        git.run(["checkout", "--quiet", back_to.as_str()])?;
        return Err(Error::Sync(format!(
            "{removed}'s changes can't be reverted cleanly on {child}; remove it without the revert, or revert by hand"
        )));
    }
    let message =
        format!("Revert the changes from {removed}\n\n{removed} was removed from the stack.");
    git.run(["commit", "--quiet", "-m", message.as_str()])?;
    git.run(["checkout", "--quiet", back_to.as_str()])?;
    Ok(())
}

pub fn close_pr(forge: &dyn Forge, repo: &RepoSlug, number: u64) -> Result<()> {
    forge.update_pull(
        repo,
        number,
        &PullUpdate {
            close: true,
            ..PullUpdate::default()
        },
    )?;
    Ok(())
}
