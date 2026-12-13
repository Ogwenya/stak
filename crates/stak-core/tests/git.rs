mod common;

use std::{fs, path::Path};

use common::git;
use stak_core::{
    Error,
    git::{Head, RepoState, branch, repo},
};
use stak_testkit::TestRepo;

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().unwrap() == b.canonicalize().unwrap()
}

#[test]
fn run_returns_stdout() {
    let r = TestRepo::new();
    let out = git(&r).run(["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
    assert_eq!(out, "main");
}

#[test]
fn failures_carry_the_command_exit_code_and_stderr() {
    let r = TestRepo::new();
    match git(&r).run(["rev-parse", "--verify", "no-such-branch"]) {
        Err(Error::Git { args, code, stderr }) => {
            assert_eq!(args, "rev-parse --verify no-such-branch");
            assert_eq!(code, Some(128));
            assert!(stderr.contains("fatal"), "stderr: {stderr}");
        }
        other => panic!("expected a git error, got {other:?}"),
    }
}

#[test]
fn installed_git_is_new_enough() {
    let r = TestRepo::new();
    let git = git(&r);
    assert!(git.version().unwrap().is_some());
    git.check_version().unwrap();
}

#[test]
fn succeeds_answers_yes_no_or_errors() {
    let r = TestRepo::new();
    r.stack("main", &["a"]);
    let git = git(&r);
    assert!(
        git.succeeds(["merge-base", "--is-ancestor", "main", "a"])
            .unwrap()
    );
    assert!(
        !git.succeeds(["merge-base", "--is-ancestor", "a", "main"])
            .unwrap()
    );
    assert!(
        git.succeeds(["merge-base", "--is-ancestor", "main", "nope"])
            .is_err()
    );
}

#[test]
fn finds_the_root_from_a_subfolder() {
    let r = TestRepo::new();
    r.commit_file("src/deep/x.txt", "x\n", "add x");
    let state = repo::discover(&git(&r).at(r.path().join("src/deep"))).unwrap();
    let RepoState::Ready(found) = state else {
        panic!("expected a repo, got {state:?}");
    };
    assert!(same(&found.root, &r.path()));
    assert_eq!(found.head, Head::Branch("main".into()));
    assert!(!found.is_linked_worktree);
    assert!(same(&found.git_dir, &found.common_dir));
}

#[test]
fn a_plain_folder_is_not_a_repo() {
    let r = TestRepo::new();
    let dir = r.scratch().join("plain");
    fs::create_dir(&dir).unwrap();
    let git = git(&r).at(&dir);
    assert_eq!(repo::discover(&git).unwrap(), RepoState::NotARepo);
    assert!(matches!(repo::open(&git), Err(Error::NotARepo(_))));
}

#[test]
fn a_missing_folder_is_an_error() {
    let r = TestRepo::new();
    assert!(repo::discover(&git(&r).at(r.scratch().join("nope"))).is_err());
}

#[test]
fn bare_repos_have_no_working_tree() {
    let r = TestRepo::new();
    let status = r
        .command(r.scratch())
        .args(["init", "--quiet", "--bare", "bare.git"])
        .status()
        .unwrap();
    assert!(status.success());
    let git = git(&r).at(r.scratch().join("bare.git"));
    assert!(matches!(
        repo::discover(&git).unwrap(),
        RepoState::Bare { .. }
    ));
    assert!(matches!(repo::open(&git), Err(Error::NoWorkTree(_))));
}

#[test]
fn inside_dot_git_has_no_working_tree() {
    let r = TestRepo::new();
    let git = git(&r).at(r.path().join(".git"));
    assert!(matches!(
        repo::discover(&git).unwrap(),
        RepoState::InsideGitDir { .. }
    ));
}

#[test]
fn detached_head() {
    let r = TestRepo::new();
    let commit = r.rev("HEAD");
    r.git(["checkout", "--quiet", "--detach"]);
    let found = repo::open(&git(&r)).unwrap();
    assert_eq!(found.head, Head::Detached { commit });
    assert_eq!(found.head.branch(), None);
}

#[test]
fn a_branch_with_no_commits_yet() {
    let r = TestRepo::new();
    let status = r
        .command(r.scratch())
        .args(["init", "--quiet", "--initial-branch=trunk", "empty"])
        .status()
        .unwrap();
    assert!(status.success());
    let found = repo::open(&git(&r).at(r.scratch().join("empty"))).unwrap();
    assert_eq!(found.head, Head::Unborn("trunk".into()));
    assert_eq!(found.head.branch(), Some("trunk"));
}

#[test]
fn a_linked_worktree_shares_the_common_git_folder() {
    let r = TestRepo::new();
    let wt = r.scratch().join("wt");
    r.git([
        "worktree",
        "add",
        "--quiet",
        "-b",
        "wt-branch",
        wt.to_str().unwrap(),
    ]);
    let found = repo::open(&git(&r).at(&wt)).unwrap();
    assert!(found.is_linked_worktree);
    assert!(same(&found.root, &wt));
    assert!(same(&found.common_dir, &r.path().join(".git")));
    assert_eq!(found.head, Head::Branch("wt-branch".into()));
}

#[test]
fn lists_local_branches() {
    let r = TestRepo::new();
    r.stack("main", &["feat/a", "feat/b"]);
    let names: Vec<_> = branch::list_local(&git(&r)).unwrap().into_iter().collect();
    assert_eq!(names, ["feat/a", "feat/b", "main"]);
}

#[test]
fn counts_ahead_and_behind() {
    let r = TestRepo::new();
    r.stack("main", &["a"]);
    r.checkout("main");
    r.commit_file("m1.txt", "1\n", "m1");
    r.commit_file("m2.txt", "2\n", "m2");
    let counts = branch::ahead_behind(&git(&r), "refs/heads/a", "refs/heads/main").unwrap();
    assert_eq!(counts.ahead, 1);
    assert_eq!(counts.behind, 2);
}

#[test]
fn merge_base_and_contains() {
    let r = TestRepo::new();
    let tips = r.stack("main", &["a", "b"]);
    let git = git(&r);
    assert_eq!(
        branch::merge_base(&git, "refs/heads/a", "refs/heads/b").unwrap(),
        Some(tips[0].clone())
    );
    assert!(branch::contains(&git, "refs/heads/b", "refs/heads/a").unwrap());
    assert!(!branch::contains(&git, "refs/heads/a", "refs/heads/b").unwrap());

    r.git(["checkout", "--quiet", "--orphan", "lonely"]);
    r.commit("unrelated history");
    assert_eq!(
        branch::merge_base(&git, "refs/heads/main", "refs/heads/lonely").unwrap(),
        None
    );
}

#[test]
fn own_commits_leave_out_merges() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.checkout("a");
    r.commit_file("a2.txt", "a2\n", "a2");
    r.checkout("b");
    r.git(["merge", "--quiet", "--no-ff", "--no-edit", "a"]);
    let own = branch::own_commits(&git(&r), "refs/heads/b", "refs/heads/a").unwrap();
    assert_eq!(own, 1);
}

#[test]
fn finds_a_renamed_branch() {
    let r = TestRepo::new();
    r.stack("main", &["old-name"]);
    r.checkout("main");
    r.git(["branch", "-m", "old-name", "new-name"]);
    let git = git(&r);
    assert_eq!(
        branch::find_rename(&git, "old-name", ["main", "new-name"]).unwrap(),
        Some("new-name".into())
    );
    assert_eq!(
        branch::find_rename(&git, "other", ["new-name"]).unwrap(),
        None
    );
}

#[test]
fn a_clean_tree_passes_even_with_untracked_files() {
    let r = TestRepo::new();
    r.write("notes.txt", "scratch\n");
    repo::ensure_clean(&git(&r)).unwrap();
}

#[test]
fn uncommitted_changes_block_operations_and_say_how_to_fix_it() {
    let r = TestRepo::new();
    r.write("README.md", "changed\n");
    r.write("staged.txt", "staged\n");
    r.git(["add", "staged.txt"]);
    let err = repo::ensure_clean(&git(&r)).unwrap_err();
    let Error::DirtyWorktree { files } = &err else {
        panic!("expected a dirty worktree, got {err:?}");
    };
    assert_eq!(files, &["README.md", "staged.txt"]);
    assert!(err.to_string().contains("git stash"));
}

#[test]
fn a_stopped_merge_blocks_operations() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.conflict("a", "b", "f.txt");
    r.checkout("b");
    assert!(!r.try_git(["merge", "--no-edit", "a"]).status.success());
    let err = repo::ensure_clean(&git(&r)).unwrap_err();
    assert!(
        matches!(&err, Error::OperationInProgress { operation } if operation == "merge"),
        "got {err:?}"
    );
    assert!(err.to_string().contains("git merge --abort"));
}
