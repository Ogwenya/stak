use std::collections::BTreeSet;

use super::Git;
use crate::Result;

/// Names that are a base for other work, never part of a stack.
pub const BASE_NAMES: &[&str] = &["main", "master", "trunk", "develop"];

/// True for branches other work is based on: the usual main branch names and
/// `release/*`.
pub fn looks_like_base(name: &str) -> bool {
    BASE_NAMES.contains(&name) || name.starts_with("release/")
}

/// Local branches whose tips `rev` contains, `rev`'s own branch included.
pub fn merged_into(git: &Git, rev: &str) -> Result<BTreeSet<String>> {
    let out = git.run([
        "for-each-ref",
        "--format=%(refname:short)",
        "--merged",
        rev,
        "refs/heads",
    ])?;
    Ok(out.lines().map(str::to_owned).collect())
}

pub fn local_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

pub fn remote_ref(remote: &str, branch: &str) -> String {
    format!("refs/remotes/{remote}/{branch}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AheadBehind {
    /// Commits on the branch that the other side lacks.
    pub ahead: u32,
    /// Commits on the other side that the branch lacks.
    pub behind: u32,
}

/// Local branch names, sorted.
pub fn list_local(git: &Git) -> Result<BTreeSet<String>> {
    Ok(git
        .run(["for-each-ref", "--format=%(refname)", "refs/heads"])?
        .lines()
        .filter_map(|r| r.strip_prefix("refs/heads/"))
        .map(str::to_owned)
        .collect())
}

/// True when `refname` (a full ref such as `refs/heads/main`) points at a commit.
pub fn ref_exists(git: &Git, refname: &str) -> Result<bool> {
    let output = git.output([
        "rev-parse",
        "--verify",
        "--quiet",
        format!("{refname}^{{commit}}").as_str(),
    ])?;
    Ok(output.status.success())
}

pub fn exists(git: &Git, branch: &str) -> Result<bool> {
    ref_exists(git, &local_ref(branch))
}

/// The commit `rev` points at.
pub fn tip(git: &Git, rev: &str) -> Result<String> {
    git.run([
        "rev-parse",
        "--verify",
        format!("{rev}^{{commit}}").as_str(),
    ])
}

/// True when the object database still holds `commit`, even with no branch on it.
pub fn commit_exists(git: &Git, commit: &str) -> Result<bool> {
    let output = git.output(["cat-file", "-e", format!("{commit}^{{commit}}").as_str()])?;
    Ok(output.status.success())
}

/// How `rev` compares with `other`. Both may be any revision; pass full refs to
/// avoid clashes with tags or file names.
pub fn ahead_behind(git: &Git, rev: &str, other: &str) -> Result<AheadBehind> {
    let range = format!("{other}...{rev}");
    let out = git.run(["rev-list", "--left-right", "--count", range.as_str(), "--"])?;
    let mut counts = out
        .split_whitespace()
        .map(|n| n.parse::<u32>().unwrap_or(0));
    let behind = counts.next().unwrap_or(0);
    let ahead = counts.next().unwrap_or(0);
    Ok(AheadBehind { ahead, behind })
}

/// Commits on `rev` that `base` lacks, leaving out merge commits: the work a
/// branch adds on top of its parent.
pub fn own_commits(git: &Git, rev: &str, base: &str) -> Result<u32> {
    let range = format!("{base}..{rev}");
    let out = git.run(["rev-list", "--count", "--no-merges", range.as_str(), "--"])?;
    Ok(out.trim().parse().unwrap_or(0))
}

/// The best common ancestor, or `None` when the histories never meet.
pub fn merge_base(git: &Git, a: &str, b: &str) -> Result<Option<String>> {
    let output = git.output(["merge-base", a, b])?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match output.status.code() {
        Some(0) => Ok(Some(stdout)),
        Some(1) if output.stderr.is_empty() => Ok(None),
        _ => Err(super::runner::failure(
            &["merge-base".into(), a.into(), b.into()],
            &output,
        )),
    }
}

/// True when `rev` already contains every commit of `ancestor`.
pub fn contains(git: &Git, rev: &str, ancestor: &str) -> Result<bool> {
    git.succeeds(["merge-base", "--is-ancestor", ancestor, rev])
}

/// Looks through `candidates` for the branch `old` was renamed to with
/// `git branch -m`, using the rename entry git writes to the branch's reflog.
pub fn find_rename<'a>(
    git: &Git,
    old: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Result<Option<String>> {
    for candidate in candidates {
        let new_ref = local_ref(candidate);
        let output = git.output(["reflog", "show", "--format=%gs", new_ref.as_str(), "--"])?;
        if !output.status.success() {
            continue;
        }
        let entry = format!("renamed {} to {new_ref}", local_ref(old));
        let renamed = String::from_utf8_lossy(&output.stdout).lines().any(|line| {
            line.strip_prefix("Branch: ")
                .or_else(|| line.strip_prefix("branch: "))
                .is_some_and(|rest| rest == entry)
        });
        if renamed {
            return Ok(Some(candidate.to_owned()));
        }
    }
    Ok(None)
}
