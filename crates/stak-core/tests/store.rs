mod common;

use std::fs;

use common::git;
use stak_core::{
    Error,
    git::repo,
    stack::{Stack, StackStore},
};
use stak_testkit::TestRepo;

fn stack(name: &str, base: &str, branches: &[&str]) -> Stack {
    let mut stack = Stack::new(name, base).unwrap();
    for branch in branches {
        stack.push(*branch).unwrap();
    }
    stack
}

fn store(r: &TestRepo) -> StackStore {
    StackStore::for_repo(&repo::open(&git(r)).unwrap())
}

#[test]
fn nothing_saved_yet_loads_no_stacks() {
    let r = TestRepo::new();
    assert!(store(&r).load().unwrap().is_empty());
}

#[test]
fn round_trips_inside_dot_git_without_touching_the_repo() {
    let r = TestRepo::new();
    let mut checkout = stack("Checkout redesign", "main", &["schema", "api"]);
    checkout.set_pr("api", Some(413)).unwrap();
    let stacks = vec![checkout, stack("Ledger v2", "main", &["ledger"])];

    let store = store(&r);
    store.save(&stacks).unwrap();
    assert_eq!(store.load().unwrap(), stacks);
    assert!(store.path().starts_with(r.path().join(".git")));
    assert_eq!(r.git(["status", "--porcelain"]), "", "nothing to commit");
}

#[test]
fn records_the_schema_version() {
    let r = TestRepo::new();
    let store = store(&r);
    store.save(&[stack("S", "main", &["a"])]).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(raw["version"], 1);
}

#[test]
fn refuses_data_from_a_newer_stak() {
    let r = TestRepo::new();
    let store = store(&r);
    fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    fs::write(store.path(), r#"{"version": 99, "stacks": []}"#).unwrap();
    let err = store.load().unwrap_err();
    assert!(
        matches!(&err, Error::Store { reason, .. } if reason.contains("newer")),
        "{err}"
    );
}

#[test]
fn a_corrupt_file_is_an_error_not_a_crash() {
    let r = TestRepo::new();
    let store = store(&r);
    fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    fs::write(store.path(), "{ \"version\": 1, \"sta").unwrap();
    assert!(matches!(store.load(), Err(Error::Store { .. })));
}

#[test]
fn a_temp_file_left_by_a_killed_process_is_ignored() {
    let r = TestRepo::new();
    let store = store(&r);
    let first = vec![stack("S", "main", &["a"])];
    store.save(&first).unwrap();

    let leftover = store.path().with_file_name(".stacks.json.4242.tmp");
    fs::write(&leftover, "{ half writ").unwrap();
    assert_eq!(store.load().unwrap(), first);

    let second = vec![stack("S", "main", &["a", "b"])];
    store.save(&second).unwrap();
    assert_eq!(store.load().unwrap(), second);
}

#[test]
fn a_branch_belongs_to_one_stack_and_bad_saves_write_nothing() {
    let r = TestRepo::new();
    let store = store(&r);
    let good = vec![stack("One", "main", &["shared"])];
    store.save(&good).unwrap();

    let both = [
        stack("One", "main", &["shared"]),
        stack("Two", "main", &["shared"]),
    ];
    assert!(matches!(store.save(&both), Err(Error::InvalidStack(_))));
    let same_name = [stack("One", "main", &["a"]), stack("One", "main", &["b"])];
    assert!(matches!(
        store.save(&same_name),
        Err(Error::InvalidStack(_))
    ));

    assert_eq!(store.load().unwrap(), good);
}

#[test]
fn worktrees_share_the_same_stacks() {
    let r = TestRepo::new();
    let stacks = vec![stack("S", "main", &["a"])];
    store(&r).save(&stacks).unwrap();

    let wt = r.scratch().join("wt");
    r.git([
        "worktree",
        "add",
        "--quiet",
        "-b",
        "wt",
        wt.to_str().unwrap(),
    ]);
    let in_worktree = StackStore::for_repo(&repo::open(&git(&r).at(&wt)).unwrap());
    assert_eq!(in_worktree.load().unwrap(), stacks);
}
