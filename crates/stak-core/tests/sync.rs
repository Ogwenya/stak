mod common;

use std::{collections::BTreeMap, sync::mpsc};

use common::git;
use stak_core::{
    Error,
    event::CoreEvent,
    stack::{
        Stack,
        status::{self, DEFAULT_REMOTE},
    },
    sync::{
        ConflictFile, MergeStep, Phase, Plan, PlanKind, Progress, StepOutcome, SyncEngine,
        plan::sync_plan,
    },
};
use stak_testkit::TestRepo;

const BRANCHES: [&str; 6] = ["s1", "s2", "s3", "s4", "s5", "s6"];

fn setup() -> (TestRepo, Stack) {
    let r = TestRepo::new();
    r.stack("main", &BRANCHES);
    let mut stack = Stack::new("S", "main").unwrap();
    for b in BRANCHES {
        stack.push(b).unwrap();
    }
    (r, stack)
}

fn plan_for(r: &TestRepo, stack: &Stack) -> Plan {
    let status = status::compute(&git(r), stack, DEFAULT_REMOTE).unwrap();
    sync_plan(stack, &status)
}

fn plan(steps: &[(&str, &str)]) -> Plan {
    Plan {
        kind: PlanKind::Sync,
        stack: "S".into(),
        steps: steps.iter().map(|(f, i)| MergeStep::new(*f, *i)).collect(),
    }
}

fn tips(r: &TestRepo) -> BTreeMap<&'static str, String> {
    BRANCHES.iter().map(|b| (*b, r.rev(b))).collect()
}

fn parent_count(r: &TestRepo, rev: &str) -> usize {
    r.git(["rev-list", "--parents", "-n", "1", rev])
        .split_whitespace()
        .count()
        - 1
}

/// s3 gets a clean change, then s3 and s4 both edit shared.txt, so syncing
/// stops on s3 → s4.
fn conflicted_setup() -> (TestRepo, Stack) {
    let (r, stack) = setup();
    r.checkout("s3");
    r.commit_file("clean.txt", "clean\n", "clean change on s3");
    r.conflict("s3", "s4", "shared.txt");
    r.checkout("main");
    (r, stack)
}

// 2.1

#[test]
fn new_commits_on_branch_3_plan_merges_up_from_there() {
    let (r, stack) = setup();
    r.checkout("s3");
    r.commit_file("more.txt", "more\n", "more on s3");
    assert_eq!(
        plan_for(&r, &stack).steps,
        [
            MergeStep::new("s3", "s4"),
            MergeStep::new("s4", "s5"),
            MergeStep::new("s5", "s6"),
        ]
    );
}

// 2.2, 2.7

#[test]
fn a_clean_sync_merges_up_without_rewriting_and_returns_home() {
    let (r, stack) = setup();
    let before = tips(&r);
    r.checkout("s3");
    let new = r.commit_file("more.txt", "more\n", "more on s3");
    r.checkout("s1");

    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    assert_eq!(engine.run().unwrap(), Progress::Done);

    for b in ["s4", "s5", "s6"] {
        assert!(r.is_ancestor(&new, b), "{b} has the new commit");
    }
    for (b, old) in &before {
        assert!(r.is_ancestor(old, b), "{b} was not rewritten");
    }
    assert_eq!(parent_count(&r, "s4"), 2, "a real merge commit");
    assert_eq!(
        r.git(["log", "-1", "--format=%s", "s4"]),
        "Merge branch 's3' into s4"
    );
    assert!(matches!(
        engine.state().outcomes.as_slice(),
        [
            StepOutcome::Merged { .. },
            StepOutcome::Merged { .. },
            StepOutcome::Merged { .. }
        ]
    ));
    assert_eq!(r.current_branch().as_deref(), Some("s1"));
    assert!(!SyncEngine::in_progress(&git(&r)).unwrap());
    assert!(
        status::compute(&git(&r), &stack, DEFAULT_REMOTE)
            .unwrap()
            .is_in_sync()
    );
}

#[test]
fn a_branch_that_already_has_everything_needs_no_merge() {
    let (r, _) = setup();
    let before = r.rev("s3");
    let mut engine = SyncEngine::start(&git(&r), plan(&[("s1", "s3")])).unwrap();
    assert_eq!(engine.run().unwrap(), Progress::Done);
    assert_eq!(engine.state().outcomes, [StepOutcome::NothingToDo]);
    assert_eq!(r.rev("s3"), before);
}

#[test]
fn an_empty_plan_is_done_at_once() {
    let (r, _) = setup();
    let mut engine = SyncEngine::start(&git(&r), plan(&[])).unwrap();
    assert_eq!(engine.run().unwrap(), Progress::Done);
    assert!(!SyncEngine::in_progress(&git(&r)).unwrap());
}

#[test]
fn a_detached_start_is_returned_to() {
    let (r, stack) = setup();
    r.checkout("s3");
    r.commit_file("more.txt", "more\n", "more on s3");
    let at = r.rev("s1");
    r.git(["checkout", "--quiet", "--detach", "s1"]);

    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    assert_eq!(engine.run().unwrap(), Progress::Done);
    assert_eq!(r.current_branch(), None);
    assert_eq!(r.rev("HEAD"), at);
}

// 2.4, 2.5

#[test]
fn conflicts_block_continue_until_resolved_then_commit_the_proposal() {
    let (r, stack) = conflicted_setup();
    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();

    let Progress::Conflicts { step, files } = engine.run().unwrap() else {
        panic!("expected conflicts");
    };
    assert_eq!(step, MergeStep::new("s3", "s4"));
    assert_eq!(
        files,
        [ConflictFile {
            path: "shared.txt".into(),
            markers_left: 3,
            deleted: false,
        }]
    );

    assert!(matches!(
        engine.continue_sync().unwrap(),
        Progress::Conflicts { .. }
    ));
    assert!(matches!(
        engine.commit(None),
        Err(Error::ConflictsLeft { files }) if files == ["shared.txt"]
    ));

    r.write("shared.txt", "both\n");
    assert!(engine.check_again().iter().all(ConflictFile::is_resolved));

    let Progress::ReadyToCommit(proposal) = engine.continue_sync().unwrap() else {
        panic!("expected the commit prompt");
    };
    assert_eq!(
        proposal.message,
        "Merge branch 's3' into s4\n\nConflicts:\n    shared.txt"
    );
    assert_eq!(proposal.conflicted_files, ["shared.txt"]);
    assert_eq!(proposal.merged_cleanly, 1, "clean.txt");
    assert_eq!(
        proposal.parents,
        [
            r.git(["rev-parse", "--short", "s4"]),
            r.git(["rev-parse", "--short", "s3"])
        ]
    );

    assert_eq!(engine.commit(None).unwrap(), Progress::Done);
    assert_eq!(r.git(["log", "-1", "--format=%B", "s4"]), proposal.message);
    assert!(r.is_ancestor("s3", "s6"));
    assert_eq!(r.current_branch().as_deref(), Some("main"));
}

#[test]
fn a_merge_the_user_committed_themselves_is_noticed() {
    let (r, stack) = conflicted_setup();
    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    assert!(matches!(engine.run().unwrap(), Progress::Conflicts { .. }));

    r.write("shared.txt", "mine\n");
    r.git(["add", "shared.txt"]);
    r.git(["commit", "--quiet", "--no-edit"]);

    assert_eq!(engine.continue_sync().unwrap(), Progress::Done);
    assert!(matches!(
        engine.state().outcomes[0],
        StepOutcome::CommittedByUser { .. }
    ));
    assert!(r.is_ancestor("s3", "s6"));
}

// 2.3

#[test]
fn quitting_mid_conflict_and_reopening_resumes_on_the_same_step() {
    let (r, stack) = conflicted_setup();
    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    assert!(matches!(engine.run().unwrap(), Progress::Conflicts { .. }));
    drop(engine);

    assert!(SyncEngine::in_progress(&git(&r)).unwrap());
    let mut engine = SyncEngine::resume(&git(&r)).unwrap().expect("a saved sync");
    assert_eq!(engine.state().phase, Phase::Conflicted);
    assert_eq!(
        engine.state().current_step(),
        Some(&MergeStep::new("s3", "s4"))
    );

    r.write("shared.txt", "resolved\n");
    assert!(matches!(engine.run().unwrap(), Progress::ReadyToCommit(_)));
    let message = "Merge s3 into s4, keeping both";
    assert_eq!(engine.commit(Some(message)).unwrap(), Progress::Done);
    assert_eq!(r.git(["log", "-1", "--format=%B", "s4"]), message);
    assert!(SyncEngine::resume(&git(&r)).unwrap().is_none());
}

// 2.6

#[test]
fn abort_puts_every_branch_back_where_it_started() {
    let (r, stack) = setup();
    r.checkout("s3");
    r.commit_file("more.txt", "more\n", "more on s3");
    r.conflict("s4", "s5", "shared.txt");
    r.checkout("s2");
    let before = tips(&r);

    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    let Progress::Conflicts { step, .. } = engine.run().unwrap() else {
        panic!("expected conflicts");
    };
    assert_eq!(step, MergeStep::new("s4", "s5"));
    assert_eq!(engine.state().outcomes.len(), 1, "s3 → s4 merged first");
    assert_ne!(r.rev("s4"), before["s4"]);

    engine.abort().unwrap();
    assert_eq!(tips(&r), before);
    assert_eq!(r.current_branch().as_deref(), Some("s2"));
    assert!(!r.merge_in_progress());
    assert!(!SyncEngine::in_progress(&git(&r)).unwrap());
}

// Guards

#[test]
fn refuses_to_start_with_uncommitted_changes() {
    let (r, stack) = setup();
    r.write("README.md", "dirty\n");
    assert!(matches!(
        SyncEngine::start(&git(&r), plan_for(&r, &stack)),
        Err(Error::DirtyWorktree { .. })
    ));
}

#[test]
fn one_sync_at_a_time() {
    let (r, stack) = conflicted_setup();
    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack)).unwrap();
    assert!(matches!(engine.run().unwrap(), Progress::Conflicts { .. }));
    assert!(matches!(
        SyncEngine::start(&git(&r), plan(&[])),
        Err(Error::SyncInProgress)
    ));
}

// 2.8

#[test]
fn streams_progress_and_git_output() {
    let (r, stack) = setup();
    r.checkout("s3");
    r.commit_file("more.txt", "more\n", "more on s3");
    let (tx, rx) = mpsc::channel();

    let mut engine = SyncEngine::start(&git(&r), plan_for(&r, &stack))
        .unwrap()
        .with_events(tx);
    engine.run().unwrap();

    let events: Vec<CoreEvent> = rx.try_iter().collect();
    let started = events
        .iter()
        .filter(|e| matches!(e, CoreEvent::StepStarted { total: 3, .. }))
        .count();
    let finished = events
        .iter()
        .filter(|e| matches!(e, CoreEvent::StepFinished { .. }))
        .count();
    assert_eq!((started, finished), (3, 3));
    assert!(events.iter().any(|e| matches!(e, CoreEvent::GitOutput(_))));
    assert_eq!(events.last(), Some(&CoreEvent::Done));
}
