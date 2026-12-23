use serde::{Deserialize, Serialize};

use crate::stack::{BranchState, Stack, StackStatus};

/// Merge `from` into `into`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeStep {
    pub from: String,
    pub into: String,
}

impl MergeStep {
    pub fn new(from: impl Into<String>, into: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            into: into.into(),
        }
    }

    /// The ref to merge: `from` itself when it is a full ref such as
    /// `refs/remotes/origin/main`, otherwise the local branch.
    pub fn from_ref(&self) -> String {
        if self.from.starts_with("refs/") {
            self.from.clone()
        } else {
            crate::git::branch::local_ref(&self.from)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanKind {
    Sync,
    EditBase,
    Reorder,
    Remove,
    Insert,
    Land,
}

/// Merges each branch's parent into it, from `from` (an index into
/// `stack.branches`) to the top.
pub fn merge_up(kind: PlanKind, stack: &Stack, from: usize) -> Plan {
    Plan {
        kind,
        stack: stack.name.clone(),
        steps: (from..stack.len())
            .map(|i| MergeStep::new(stack.parent_of(i), stack.branches[i].name.clone()))
            .collect(),
    }
}

/// An ordered list of merges for the sync engine to run. Every change to a
/// stack becomes one of these; nothing is ever rebased or force-pushed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub kind: PlanKind,
    /// Name of the stack the plan is for.
    pub stack: String,
    pub steps: Vec<MergeStep>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Merges each branch's parent into it, from the lowest out-of-sync branch to
/// the top. When branch 3 of 6 gets new commits, that is 3→4, 4→5, 5→6.
/// Missing branches are stepped over: the branch above one takes its parent.
pub fn sync_plan(stack: &Stack, status: &StackStatus) -> Plan {
    let steps = match status.sync_from {
        None => Vec::new(),
        Some(from) => status.branches[from..]
            .iter()
            .filter(|b| {
                !matches!(
                    b.state,
                    BranchState::Missing { .. } | BranchState::ParentMissing
                )
            })
            .filter_map(|b| Some(MergeStep::new(b.parent.clone()?, b.name.clone())))
            .collect(),
    };
    Plan {
        kind: PlanKind::Sync,
        stack: stack.name.clone(),
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::{BranchStatus, MissingFix, RemoteState, status::BaseStatus};

    fn branch(name: &str, parent: &str, state: BranchState) -> BranchStatus {
        BranchStatus {
            name: name.into(),
            parent: Some(parent.into()),
            state,
            own_commits: 1,
            remote: RemoteState::LocalOnly,
        }
    }

    fn status(branches: Vec<BranchStatus>, sync_from: Option<usize>) -> StackStatus {
        StackStatus {
            base: BaseStatus {
                name: "main".into(),
                exists: true,
                remote: RemoteState::LocalOnly,
            },
            branches,
            sync_from,
        }
    }

    fn stack() -> Stack {
        let mut stack = Stack::new("S", "main").unwrap();
        for name in ["b1", "b2", "b3", "b4", "b5", "b6"] {
            stack.push(name).unwrap();
        }
        stack
    }

    #[test]
    fn new_commits_on_branch_3_of_6_plan_3_4_then_4_5_then_5_6() {
        let behind = BranchState::BehindParent { commits: 2 };
        let waits = |b: &str| BranchState::WaitsOn { branch: b.into() };
        let s = status(
            vec![
                branch("b1", "main", BranchState::InSync),
                branch("b2", "b1", BranchState::InSync),
                branch("b3", "b2", BranchState::InSync),
                branch("b4", "b3", behind),
                branch("b5", "b4", waits("b4")),
                branch("b6", "b5", waits("b5")),
            ],
            Some(3),
        );
        let plan = sync_plan(&stack(), &s);
        assert_eq!(
            plan.steps,
            [
                MergeStep::new("b3", "b4"),
                MergeStep::new("b4", "b5"),
                MergeStep::new("b5", "b6"),
            ]
        );
        assert_eq!(plan.stack, "S");
    }

    #[test]
    fn an_in_sync_stack_plans_nothing() {
        let s = status(vec![branch("b1", "main", BranchState::InSync)], None);
        assert!(sync_plan(&stack(), &s).is_empty());
    }

    #[test]
    fn a_missing_branch_is_stepped_over() {
        let missing = BranchState::Missing {
            fix: MissingFix::RemoveFromStack,
        };
        let s = status(
            vec![
                branch("b1", "main", BranchState::BehindParent { commits: 1 }),
                branch("b2", "b1", missing),
                branch(
                    "b3",
                    "b1",
                    BranchState::WaitsOn {
                        branch: "b1".into(),
                    },
                ),
            ],
            Some(0),
        );
        assert_eq!(
            sync_plan(&stack(), &s).steps,
            [MergeStep::new("main", "b1"), MergeStep::new("b1", "b3")]
        );
    }
}
