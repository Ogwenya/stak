use crate::sync::{ConflictFile, MergeStep, StepOutcome};

/// Progress from the sync engine, for the front ends' live output panels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreEvent {
    StepStarted {
        index: usize,
        total: usize,
        step: MergeStep,
    },
    StepFinished {
        index: usize,
        outcome: StepOutcome,
    },
    /// One line git printed.
    GitOutput(String),
    /// The merge stopped on conflicts.
    Conflicts {
        files: Vec<ConflictFile>,
    },
    /// Conflicts are resolved and staged; waiting for the commit.
    ReadyToCommit,
    /// Every step is done and the user is back where they started.
    Done,
    /// The sync was abandoned and every branch put back.
    Aborted,
}
