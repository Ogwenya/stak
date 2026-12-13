use std::{collections::BTreeMap, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result, atomic,
    git::{Git, branch, repo},
    stack::{Stack, StackStore},
    sync::SyncEngine,
};

const VERSION: u32 = 1;

/// What an edit changed, so it can be put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoRecord {
    pub version: u32,
    /// The stack's name after the edit.
    pub stack: String,
    /// The stack before the edit; `None` if the edit created it.
    pub before: Option<Stack>,
    /// Every branch the edit could touch, and its tip before. `None` means the
    /// branch didn't exist.
    pub tips: BTreeMap<String, Option<String>>,
    /// The branch checked out before the edit.
    pub head: Option<String>,
}

impl UndoRecord {
    pub fn new(
        stack: String,
        before: Option<Stack>,
        tips: BTreeMap<String, Option<String>>,
        head: Option<String>,
    ) -> Self {
        Self {
            version: VERSION,
            stack,
            before,
            tips,
            head,
        }
    }
}

fn path(store: &StackStore) -> PathBuf {
    store.path().with_file_name("undo.json")
}

fn load_all(store: &StackStore) -> Result<BTreeMap<String, UndoRecord>> {
    let path = path(store);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| Error::Store {
            path: path.clone(),
            reason: err.to_string(),
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(err) => Err(err.into()),
    }
}

fn save_all(store: &StackStore, records: &BTreeMap<String, UndoRecord>) -> Result<()> {
    let path = path(store);
    if records.is_empty() {
        return match fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        };
    }
    let json = serde_json::to_vec_pretty(records)?;
    Ok(atomic::write(&path, &json)?)
}

/// Keeps the latest edit of each stack.
pub(crate) fn save(store: &StackStore, record: UndoRecord) -> Result<()> {
    let mut records = load_all(store)?;
    if let Some(before) = &record.before {
        if before.name != record.stack {
            records.remove(&before.name);
        }
    }
    records.insert(record.stack.clone(), record);
    save_all(store, &records)
}

pub fn record(store: &StackStore, stack: &str) -> Result<Option<UndoRecord>> {
    Ok(load_all(store)?.remove(stack))
}

/// Drops the undo record, as Finish should once the edit is pushed: after that,
/// putting the old tips back would need a force push.
pub fn forget(store: &StackStore, stack: &str) -> Result<()> {
    let mut records = load_all(store)?;
    if records.remove(stack).is_some() {
        save_all(store, &records)?;
    }
    Ok(())
}

/// Undoes the last edit of `stack`: abandons its merges if they are still
/// running, puts every branch back on its old commit (deleting branches the
/// edit created, recreating ones it deleted), and restores the stack.
pub fn undo(git: &Git, stack: &str) -> Result<()> {
    let repo = repo::open(git)?;
    let git = git.at(&repo.root);
    let store = StackStore::for_repo(&repo);
    let record = record(&store, stack)?
        .ok_or_else(|| Error::Sync(format!("there is nothing to undo for {stack}")))?;

    if let Some(engine) = SyncEngine::resume(&git)? {
        if engine.state().plan.stack == stack {
            engine.abort()?;
        } else {
            return Err(Error::SyncInProgress);
        }
    }
    repo::ensure_clean(&git)?;

    let start = repo::open(&git)?.head.branch().map(str::to_owned);
    let has_commits = git.succeeds(["rev-parse", "--verify", "--quiet", "HEAD"])?;
    if has_commits {
        git.run(["checkout", "--quiet", "--detach"])?;
    }
    for (name, tip) in &record.tips {
        let refname = branch::local_ref(name);
        match tip {
            Some(tip) => {
                git.run(["update-ref", "-m", "stak: undo", refname.as_str(), tip])?;
            }
            None if branch::exists(&git, name)? => {
                git.run(["update-ref", "-d", refname.as_str()])?;
            }
            None => {}
        }
    }
    let back_to = [record.head.as_deref(), start.as_deref()]
        .into_iter()
        .flatten()
        .find(|b| branch::exists(&git, b).unwrap_or(false));
    if let Some(back_to) = back_to {
        git.run(["checkout", "--quiet", back_to])?;
    }

    super::replace_stack(&store, Some(&record.stack), record.before.as_ref())?;
    forget(&store, stack)
}
