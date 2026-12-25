mod common;

use std::fs;

use common::{forge::MemoryForge, git};
use stak_core::{
    detect,
    git::{RepoState, branch, repo},
    github::{PrState, PullRequest, RepoSlug, import},
    help, ops,
    recent::{self, RecentRepo, RecentRepos},
    setup,
    stack::{Stack, StackStore, status},
    sync::{Progress, SyncEngine, plan::sync_plan},
};
use stak_testkit::TestRepo;

fn pull(number: u64, head: &str, base: &str) -> PullRequest {
    PullRequest {
        number,
        title: head.into(),
        body: String::new(),
        head: head.into(),
        head_owner: Some("acme".into()),
        base: base.into(),
        state: PrState::Open,
        draft: false,
        url: String::new(),
    }
}

fn stacks(r: &TestRepo) -> Vec<Stack> {
    StackStore::for_repo(&repo::open(&git(r)).unwrap())
        .load()
        .unwrap()
}

/// The branches in the "no stacks" home design.
fn refunds_repo() -> TestRepo {
    let r = TestRepo::new();
    r.branch("release/2.4");
    r.checkout("main");
    r.stack(
        "main",
        &["feat/refunds-model", "feat/refunds-api", "feat/refunds-ui"],
    );
    r.stack("main", &["fix/rounding"]);
    r.checkout("feat/refunds-api");
    r
}

// 5.3

#[test]
fn finds_the_refunds_chain_in_the_designs_example() {
    let r = refunds_repo();
    let pulls = [
        pull(501, "feat/refunds-model", "main"),
        pull(502, "feat/refunds-api", "feat/refunds-model"),
        pull(509, "fix/rounding", "main"),
    ];
    let chains = detect::detect(&git(&r), &[], &pulls, "origin").unwrap();
    assert_eq!(chains.len(), 1, "{chains:#?}");
    let chain = &chains[0];
    assert_eq!(
        chain.path(),
        "main → feat/refunds-model → feat/refunds-api → feat/refunds-ui"
    );
    assert_eq!(chain.summary(), "3 branches · 2 open PRs");
    assert_eq!(chain.suggested_name, "Refunds");
    assert!(chain.pr_bases_differ.is_empty());
}

#[test]
fn a_pr_on_the_wrong_base_is_reported_not_trusted() {
    let r = refunds_repo();
    let pulls = [pull(502, "feat/refunds-api", "main")];
    let chains = detect::detect(&git(&r), &[], &pulls, "origin").unwrap();
    assert_eq!(chains[0].branches.len(), 3, "the chain stays whole");
    assert_eq!(
        chains[0].pr_bases_differ,
        [("feat/refunds-api".to_owned(), 502, "main".to_owned())]
    );
}

#[test]
fn works_offline_and_skips_branches_already_in_stacks() {
    let r = refunds_repo();
    assert_eq!(
        detect::detect(&git(&r), &[], &[], "origin").unwrap()[0].summary(),
        "3 branches · 0 open PRs"
    );
    let mut taken = Stack::new("Other", "main").unwrap();
    taken.push("feat/refunds-ui").unwrap();
    taken.push("feat/refunds-api").unwrap();
    assert!(
        detect::detect(&git(&r), &[taken], &[], "origin")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_branch_built_on_two_branches_is_left_out() {
    let r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.stack("main", &["x"]);
    r.checkout("b");
    r.git(["merge", "--quiet", "--no-edit", "x"]);
    r.branch("c");
    r.commit_file("c.txt", "c\n", "c");
    // b merged in both a and the unrelated x, so it has no single parent, and
    // a alone isn't a chain.
    assert!(
        detect::detect(&git(&r), &[], &[], "origin")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_chain_on_a_moved_base_starts_at_the_closest_one() {
    let r = refunds_repo();
    r.checkout("release/2.4");
    r.commit_file("release.txt", "r\n", "release only");
    r.stack("release/2.4", &["hotfix/a", "hotfix/b"]);
    // Neither base is inside the branches built on it any more.
    for base in ["main", "release/2.4"] {
        r.checkout(base);
        r.commit_file("moved.txt", base, "base moved on");
    }
    // Shares no history with any base, so it has no parent.
    r.git(["checkout", "--quiet", "--orphan", "unrelated"]);
    r.commit("unrelated");

    let chains = detect::detect(&git(&r), &[], &[], "origin").unwrap();
    let paths: Vec<_> = chains.iter().map(|c| c.path()).collect();
    assert_eq!(
        paths,
        [
            "main → feat/refunds-model → feat/refunds-api → feat/refunds-ui",
            "release/2.4 → hotfix/a → hotfix/b",
        ]
    );
}

/// Detection runs before the first frame. When it started git once per pair of
/// branches, a repository with 200 of them seemed to hang.
#[test]
fn detection_runs_as_many_git_commands_for_many_branches_as_for_few() {
    let r = refunds_repo();
    let commands = |log: &str| {
        let trace = r.scratch().join(log);
        let git = git(&r).with_env("GIT_TRACE", trace.as_os_str());
        let chains = detect::detect(&git, &[], &[], "origin").unwrap();
        let trace = fs::read_to_string(trace).unwrap();
        (trace.matches("trace: built-in: git").count(), chains)
    };
    let (few, _) = commands("few.log");
    assert!(few > 0, "git traced nothing");

    // More than 64, so that the branches don't fit in one word of a set.
    let names: Vec<String> = (0..70).map(|i| format!("long/{i:02}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    r.stack("main", &names);
    let (many, chains) = commands("many.log");
    assert_eq!(many, few);
    let long = chains.iter().find(|c| c.branches[0] == "long/00").unwrap();
    assert_eq!(long.branches, names);
}

// 5.4

#[test]
fn adopt_then_sync_works_on_the_detected_chain() {
    let r = refunds_repo();
    let pulls = [pull(501, "feat/refunds-model", "main")];
    let chain = detect::detect(&git(&r), &[], &pulls, "origin")
        .unwrap()
        .remove(0);
    let before = r.rev("feat/refunds-ui");

    let stack = detect::adopt(&git(&r), &chain, "Refunds").unwrap();
    assert_eq!(r.rev("feat/refunds-ui"), before, "nothing rewritten");
    assert_eq!(stack.get("feat/refunds-model").unwrap().pr, Some(501));
    assert_eq!(stacks(&r), std::slice::from_ref(&stack));
    assert!(detect::adopt(&git(&r), &chain, "Refunds").is_err());

    r.checkout("feat/refunds-model");
    let new = r.commit_file("model-2.txt", "more\n", "more model");
    let st = status::compute(&git(&r), &stack, "origin").unwrap();
    let mut engine = SyncEngine::start(&git(&r), sync_plan(&stack, &st)).unwrap();
    assert_eq!(engine.run().unwrap(), Progress::Done);
    assert!(r.is_ancestor(&new, "feat/refunds-ui"));
}

// 5.5

#[test]
fn import_rebuilds_stacks_in_a_repo_with_no_local_stack_data() {
    let mut r = TestRepo::new();
    r.stack("main", &["a", "b", "c"]);
    r.stack("main", &["lone"]);
    r.checkout("main");
    let origin = r.add_origin();
    let forge = MemoryForge::new(origin.clone());
    forge.seed(1, "a", "main", "");
    forge.seed(2, "b", "a", "");
    forge.seed(3, "c", "b", "");
    forge.seed(4, "lone", "main", "");
    forge.seed(5, "fork-work", "c", "");
    forge.pulls.borrow_mut()[4].head_owner = Some("someone".into());

    let parent = r.scratch().join("fresh");
    fs::create_dir_all(&parent).unwrap();
    let dest = setup::clone(&git(&r), &parent, origin.to_str().unwrap(), None).unwrap();
    let fresh = git(&r).at(&dest);
    assert!(
        !branch::exists(&fresh, "b").unwrap(),
        "only main is checked out"
    );

    let pulls = forge.pulls.borrow().clone();
    let chains = import::find(&RepoSlug::new("acme", "app"), &pulls, &[]);
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].base, "main");
    assert_eq!(
        chains[0].branches,
        [
            ("a".to_owned(), 1),
            ("b".to_owned(), 2),
            ("c".to_owned(), 3)
        ]
    );

    let stack = import::adopt(&fresh, &chains[0], "Imported", "origin").unwrap();
    for b in ["a", "b", "c"] {
        assert!(branch::exists(&fresh, b).unwrap(), "{b} created locally");
    }
    assert_eq!(stack.get("c").unwrap().pr, Some(3));
    let st = status::compute(&fresh, &stack, "origin").unwrap();
    assert!(st.is_in_sync());
    let saved = StackStore::for_repo(&repo::open(&fresh).unwrap())
        .load()
        .unwrap();
    assert_eq!(saved, [stack]);
}

#[test]
fn a_pr_opened_on_github_goes_on_top_of_its_stack() {
    let mut r = TestRepo::new();
    r.stack("main", &["a", "b"]);
    r.add_origin();
    r.git(["push", "--quiet", "origin", "a", "b"]);
    let mut stack = Stack::new("Letters", "main").unwrap();
    stack.push("a").unwrap();
    stack.push("b").unwrap();
    let g = git(&r);
    StackStore::for_repo(&repo::open(&g).unwrap())
        .save(&[stack.clone()])
        .unwrap();

    // Someone makes c and d on GitHub; here they were never fetched.
    r.git([
        "push",
        "--quiet",
        "origin",
        "b:refs/heads/c",
        "b:refs/heads/d",
    ]);
    r.git(["update-ref", "-d", "refs/remotes/origin/c"]);
    r.git(["update-ref", "-d", "refs/remotes/origin/d"]);
    let slug = RepoSlug::new("acme", "app");
    let mut pulls = vec![
        pull(1, "a", "main"),
        pull(2, "b", "a"),
        pull(3, "c", "b"),
        pull(4, "d", "c"),
    ];
    let ours = [stack.clone()];
    let new = import::on_top(&slug, &pulls, &stack, &ours);
    assert_eq!(new, [("c".to_owned(), 3), ("d".to_owned(), 4)]);

    let after = import::add_on_top(&g, &stack, &new, "origin").unwrap();
    let saved = stacks(&r);
    assert_eq!(saved, std::slice::from_ref(&after));
    assert_eq!(after.get("d").unwrap().pr, Some(4));
    assert_eq!(r.rev("c"), r.rev("origin/c"));
    assert!(import::on_top(&slug, &pulls, &after, &saved).is_empty());
    // The old stack isn't the saved one any more.
    assert!(import::add_on_top(&g, &stack, &new, "origin").is_err());

    ops::undo::undo(&g, "Letters").unwrap();
    assert_eq!(stacks(&r), [stack.clone()]);
    assert!(!branch::exists(&g, "c").unwrap());

    // Two PRs on the top branch: no telling which one continues the stack.
    pulls[3].base = "b".into();
    assert!(import::on_top(&slug, &pulls, &stack, &ours).is_empty());
    // One from a fork doesn't count.
    pulls[3].head_owner = Some("someone".into());
    assert_eq!(import::on_top(&slug, &pulls, &stack, &ours).len(), 1);
}

// 5.6

#[test]
fn one_action_creates_a_one_branch_stack() {
    let r = refunds_repo();
    let stack = ops::create::from_current(&git(&r), None, "origin").unwrap();
    assert_eq!(stack.name, "Refunds api");
    assert_eq!(stack.base, "main");
    assert_eq!(stack.len(), 1);
    assert_eq!(stack.branches[0].name, "feat/refunds-api");
    assert_eq!(stacks(&r), [stack]);
    assert!(ops::create::from_current(&git(&r), Some("Again"), "origin").is_err());

    r.checkout("main");
    assert!(
        ops::create::from_current(&git(&r), None, "origin").is_err(),
        "not on a base"
    );
}

// 5.2

#[test]
fn git_init_and_open_a_path() {
    let r = TestRepo::new();
    let dir = r.scratch().join("new-project");
    let new = setup::init(&git(&r), &dir).unwrap();
    assert_eq!(
        fs::canonicalize(&new.root).unwrap(),
        fs::canonicalize(&dir).unwrap()
    );

    let state = setup::open_path(&git(&r), "new-project", r.scratch(), None).unwrap();
    assert!(matches!(state, RepoState::Ready(_)));
    let plain = r.scratch().join("plain");
    fs::create_dir_all(&plain).unwrap();
    let state = setup::open_path(&git(&r), "plain", r.scratch(), None).unwrap();
    assert!(matches!(state, RepoState::NotARepo));
    assert!(setup::open_path(&git(&r), "nope", r.scratch(), None).is_err());
}

#[test]
fn tab_completes_folders() {
    let r = TestRepo::new();
    let root = r.scratch().join("code");
    for d in ["payments-service", "payroll", "ledger", ".hidden"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("pay.txt"), "").unwrap();
    assert_eq!(
        setup::complete_path("code/pay", r.scratch(), None),
        ["code/payments-service/", "code/payroll/"]
    );
    assert_eq!(
        setup::complete_path("~/c", r.scratch(), Some(r.scratch())),
        ["~/code/"]
    );
    assert_eq!(
        setup::complete_path("code/.h", r.scratch(), None),
        ["code/.hidden/"]
    );
}

// 5.1

#[test]
fn recent_repositories_show_their_stack_status() {
    let r = TestRepo::new();
    let mut in_sync = Stack::new("Done", "main").unwrap();
    r.stack("main", &["d1", "d2"]);
    in_sync.push("d1").unwrap();
    in_sync.push("d2").unwrap();
    let mut behind = Stack::new("Behind", "main").unwrap();
    r.stack("main", &["b1", "b2"]);
    behind.push("b1").unwrap();
    behind.push("b2").unwrap();
    r.checkout("b1");
    r.commit_file("more.txt", "more\n", "more");
    r.checkout("main");
    StackStore::for_repo(&repo::open(&git(&r)).unwrap())
        .save(&[in_sync, behind])
        .unwrap();

    let list = RecentRepos::new(r.scratch().join("data/recent.json"));
    let gone = r.scratch().join("deleted-repo");
    list.touch(&gone, 100).unwrap();
    list.touch(&r.path(), 200).unwrap();
    list.touch(&gone, 300).unwrap();
    list.touch(&r.path(), 400).unwrap();
    let repos = list.list().unwrap();
    assert_eq!(
        repos,
        [
            RecentRepo {
                path: r.path(),
                opened: 400
            },
            RecentRepo {
                path: gone.clone(),
                opened: 300
            },
        ]
    );

    let row = recent::summarize(&git(&r), &repos[0]);
    assert_eq!(row.stacks_label(), "2 stacks");
    assert_eq!(row.sync_label(), "▲ 1 out of sync");
    assert_eq!(recent::ago(row.opened, 520), "2 min ago");
    let missing = recent::summarize(&git(&r), &repos[1]);
    assert!(!missing.available);

    list.remove(&gone).unwrap();
    assert_eq!(list.list().unwrap().len(), 1);
}

// 5.7

#[test]
fn help_covers_the_four_topics() {
    let titles: Vec<&str> = help::HOW_STACKS_WORK.iter().map(|(t, _)| *t).collect();
    assert_eq!(titles, ["Merging upward", "Syncing", "Conflicts", "Finish"]);
}
