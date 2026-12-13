mod common;

use common::git;
use stak_core::stack::{
    BranchState, MissingFix, RemoteState, Stack,
    status::{self, DEFAULT_REMOTE},
};
use stak_testkit::TestRepo;

const CHECKOUT: [&str; 6] = [
    "checkout-schema",
    "checkout-api",
    "checkout-validation",
    "checkout-ui",
    "checkout-analytics",
    "checkout-flags",
];

fn stack(name: &str, base: &str, branches: &[&str]) -> Stack {
    let mut stack = Stack::new(name, base).unwrap();
    for branch in branches {
        stack.push(*branch).unwrap();
    }
    stack
}

fn states(status: &status::StackStatus) -> Vec<BranchState> {
    status.branches.iter().map(|b| b.state.clone()).collect()
}

fn waits_on(branch: &str) -> BranchState {
    BranchState::WaitsOn {
        branch: branch.into(),
    }
}

// matching the out-of-sync example in the designs: checkout-validation got
// 2 new commits, so the three branches above it are behind.
#[test]
fn the_design_example() {
    let r = TestRepo::new();
    r.stack("main", &CHECKOUT);
    let stack = stack("Checkout redesign", "main", &CHECKOUT);
    let git = git(&r);

    let status = status::compute(&git, &stack, DEFAULT_REMOTE).unwrap();
    assert!(status.is_in_sync());
    assert!(states(&status).iter().all(|s| *s == BranchState::InSync));
    assert!(status.branches.iter().all(|b| b.own_commits == 1));

    r.checkout("checkout-validation");
    r.commit_file("rules.rs", "1\n", "validate totals");
    r.commit_file("rules.rs", "2\n", "validate currency");

    let status = status::compute(&git, &stack, DEFAULT_REMOTE).unwrap();
    assert_eq!(
        states(&status),
        [
            BranchState::InSync,
            BranchState::InSync,
            BranchState::InSync,
            BranchState::BehindParent { commits: 2 },
            waits_on("checkout-ui"),
            waits_on("checkout-analytics"),
        ]
    );
    assert_eq!(status.sync_from, Some(3));
    assert_eq!(
        status.needs_sync(),
        ["checkout-ui", "checkout-analytics", "checkout-flags"]
    );
    assert_eq!(status.changed_branch(), Some(("checkout-validation", 2)));
    assert_eq!(status.branches[2].own_commits, 3);
}

#[test]
fn new_commits_on_the_base_put_the_whole_stack_out_of_sync() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.checkout("main");
    r.commit_file("hotfix.txt", "fix\n", "hotfix");

    let status =
        status::compute(&git(&r), &stack("S", "main", &["a", "b"]), DEFAULT_REMOTE).unwrap();
    assert_eq!(
        states(&status),
        [BranchState::BehindParent { commits: 1 }, waits_on("a")]
    );
    assert_eq!(status.needs_sync(), ["a", "b"]);
    assert_eq!(status.changed_branch(), Some(("main", 1)));
}

#[test]
fn compares_each_branch_with_origin() {
    let mut r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.add_origin();
    let git = git(&r);

    let mut s = stack("S", "main", &["a", "b"]);
    let status = status::compute(&git, &s, DEFAULT_REMOTE).unwrap();
    assert_eq!(status.base.remote, RemoteState::UpToDate);
    assert!(
        status
            .branches
            .iter()
            .all(|b| b.remote == RemoteState::UpToDate)
    );

    r.checkout("b");
    r.commit_file("b2.txt", "b2\n", "b2");
    r.push_from_elsewhere("a", "theirs.txt", "theirs\n");
    r.git(["fetch", "--quiet", "origin"]);
    r.branch("c");
    r.commit_file("c.txt", "c\n", "c");
    s.push("c").unwrap();

    let remote: Vec<_> = status::compute(&git, &s, DEFAULT_REMOTE)
        .unwrap()
        .branches
        .iter()
        .map(|b| b.remote)
        .collect();
    assert_eq!(
        remote,
        [
            RemoteState::Behind { commits: 1 },
            RemoteState::Ahead { commits: 1 },
            RemoteState::LocalOnly,
        ]
    );

    r.checkout("a");
    r.commit_file("mine.txt", "mine\n", "mine");
    let a = status::remote_state(&git, DEFAULT_REMOTE, "a").unwrap();
    assert_eq!(
        a,
        RemoteState::Diverged {
            ahead: 1,
            behind: 1
        }
    );
}

// Branches renamed or deleted outside the app

#[test]
fn a_renamed_branch_is_found_and_followed() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b", "c"]);
    r.checkout("main");
    r.git(["branch", "-m", "b", "b-renamed"]);
    let git = git(&r);
    let mut s = stack("S", "main", &["a", "b", "c"]);

    let status = status::compute(&git, &s, DEFAULT_REMOTE).unwrap();
    let fix = MissingFix::Renamed {
        to: "b-renamed".into(),
    };
    assert_eq!(
        status.branches[1].state,
        BranchState::Missing { fix: fix.clone() }
    );
    // The stack still loads: c is compared with the nearest branch that exists.
    assert_eq!(status.branches[2].parent.as_deref(), Some("a"));
    assert_eq!(status.branches[2].state, BranchState::InSync);

    status::apply_fix(&git, &mut s, "b", &fix).unwrap();
    assert!(s.contains("b-renamed"));
    let status = status::compute(&git, &s, DEFAULT_REMOTE).unwrap();
    assert!(status.missing().next().is_none());
    assert!(status.is_in_sync());
}

#[test]
fn a_deleted_branch_with_a_known_tip_can_be_put_back() {
    let r = TestRepo::new();
    let tips = r.stack("main", &["a", "b", "c"]);
    let git = git(&r);
    let mut s = stack("S", "main", &["a", "b", "c"]);
    assert!(status::record_tips(&git, &mut s).unwrap());
    assert!(
        !status::record_tips(&git, &mut s).unwrap(),
        "nothing new to record"
    );

    r.checkout("main");
    r.git(["branch", "-D", "b"]);
    let status = status::compute(&git, &s, DEFAULT_REMOTE).unwrap();
    let fix = MissingFix::Recreate {
        at: tips[1].clone(),
    };
    assert_eq!(status.missing().collect::<Vec<_>>(), [("b", &fix)]);

    status::apply_fix(&git, &mut s, "b", &fix).unwrap();
    assert_eq!(r.rev("b"), tips[1]);
    assert!(
        status::compute(&git, &s, DEFAULT_REMOTE)
            .unwrap()
            .is_in_sync()
    );
}

#[test]
fn a_deleted_branch_with_nothing_to_recover_is_taken_out() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b", "c"]);
    r.checkout("main");
    r.git(["branch", "-D", "b"]);
    let git = git(&r);
    let mut s = stack("S", "main", &["a", "b", "c"]);

    let status = status::compute(&git, &s, DEFAULT_REMOTE).unwrap();
    let fix = MissingFix::RemoveFromStack;
    assert_eq!(status.missing().collect::<Vec<_>>(), [("b", &fix)]);

    status::apply_fix(&git, &mut s, "b", &fix).unwrap();
    assert!(!s.contains("b"));
    assert_eq!(s.parent_of(1), "a");
}

#[test]
fn a_deleted_base_is_reported() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.checkout("a");
    r.git(["branch", "-D", "main"]);
    let status =
        status::compute(&git(&r), &stack("S", "main", &["a", "b"]), DEFAULT_REMOTE).unwrap();
    assert!(!status.base.exists);
    assert_eq!(
        states(&status),
        [BranchState::ParentMissing, BranchState::InSync]
    );
}
