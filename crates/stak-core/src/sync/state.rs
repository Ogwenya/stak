use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{MergeStep, Plan, StepOutcome};
use crate::{Error, Result, atomic};

pub const STATE_VERSION: u32 = 1;

/// Where the running step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Between steps, or about to merge.
    Running,
    /// The merge stopped on conflicts the user is resolving.
    Conflicted,
    /// Every conflict is resolved and staged; waiting for the commit.
    ReadyToCommit,
}

/// Where the user was before the sync, to return there at the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartPoint {
    Branch(String),
    Detached(String),
}

/// A sync's progress, saved in the worktree's git folder so a paused sync
/// survives closing the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    pub version: u32,
    pub plan: Plan,
    /// Index of the step running now, or next to run.
    pub current: usize,
    pub phase: Phase,
    pub start: StartPoint,
    /// Branch → commit before the sync, for abort.
    pub original_tips: BTreeMap<String, String>,
    /// The target branch's commit before the current step's merge, to notice a
    /// commit the user made themselves.
    pub step_start_tip: Option<String>,
    /// Files the current step's merge stopped on.
    pub conflicted_files: Vec<String>,
    /// How each finished step went, in order.
    pub outcomes: Vec<StepOutcome>,
}

impl SyncState {
    pub fn new(plan: Plan, start: StartPoint, original_tips: BTreeMap<String, String>) -> Self {
        Self {
            version: STATE_VERSION,
            plan,
            current: 0,
            phase: Phase::Running,
            start,
            original_tips,
            step_start_tip: None,
            conflicted_files: Vec::new(),
            outcomes: Vec::new(),
        }
    }

    /// The file a worktree's sync state lives in.
    pub fn path(git_dir: &Path) -> PathBuf {
        git_dir.join("stak").join("sync.json")
    }

    pub fn current_step(&self) -> Option<&MergeStep> {
        self.plan.steps.get(self.current)
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let unreadable = |reason: String| Error::Store {
            path: path.to_path_buf(),
            reason,
        };
        let state: Self = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
        if state.version > STATE_VERSION {
            return Err(unreadable(format!(
                "it was saved by a newer stak (format {}); update stak",
                state.version
            )));
        }
        Ok(Some(state))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        atomic::write(path, &bytes)?;
        Ok(())
    }
}
