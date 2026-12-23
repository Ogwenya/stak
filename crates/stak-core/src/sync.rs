pub mod conflict;
pub mod engine;
pub mod plan;
pub mod state;

pub use conflict::ConflictFile;
pub use engine::{CommitProposal, Progress, StepOutcome, SyncEngine};
pub use plan::{MergeStep, Plan, PlanKind};
pub use state::{Phase, StartPoint, SyncState};
