//! The git test helper itself.

use stak_testkit::TestRepo;

#[test]
fn new_repo_starts_on_main_with_one_commit() {
    let repo = TestRepo::new();
    assert_eq!(repo.current_branch().as_deref(), Some("main"));
    assert_eq!(repo.git(["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn six_branch_stack_with_a_conflict_in_a_few_lines() {
    let repo = TestRepo::new();
    let tips = repo.stack("main", &["s1", "s2", "s3", "s4", "s5", "s6"]);
    repo.conflict("s3", "s4", "shared.txt");

    assert_eq!(tips.len(), 6);
    assert_eq!(repo.current_branch().as_deref(), Some("s6"));
    // Each branch builds on the one below.
    assert!(repo.is_ancestor("main", "s1"));
    assert!(repo.is_ancestor("s5", "s6"));
    // s3 moved on, so s4 is now behind it.
    assert!(!repo.is_ancestor("s3", "s4"));

    repo.checkout("s4");
    let merge = repo.try_git(["merge", "--no-ff", "--no-edit", "s3"]);
    assert!(!merge.status.success(), "merge should stop on the conflict");
    assert!(repo.merge_in_progress());
    assert_eq!(repo.conflicted_files(), vec!["shared.txt"]);
    assert!(repo.read("shared.txt").contains("<<<<<<<"));
}

#[test]
fn conflict_returns_to_the_starting_branch() {
    let repo = TestRepo::new();
    repo.stack("main", &["a", "b"]);
    repo.checkout("main");
    repo.conflict("a", "b", "x.txt");
    assert_eq!(repo.current_branch().as_deref(), Some("main"));
}

#[test]
fn origin_receives_branches_and_outside_pushes() {
    let mut repo = TestRepo::new();
    repo.stack("main", &["a", "b"]);
    repo.add_origin();
    assert_eq!(repo.rev("origin/b"), repo.rev("b"));

    let pushed = repo.push_from_elsewhere("a", "teammate.txt", "hi\n");
    repo.git(["fetch", "--quiet", "origin"]);
    assert_eq!(repo.rev("origin/a"), pushed);
    assert_ne!(repo.rev("a"), pushed, "the local branch is untouched");
}

#[test]
fn git_config_of_the_machine_is_ignored() {
    let repo = TestRepo::new();
    assert_eq!(repo.git(["config", "user.name"]), "stak tests");
    let global = repo.try_git(["config", "--global", "--list"]);
    assert!(String::from_utf8_lossy(&global.stdout).trim().is_empty());
}
