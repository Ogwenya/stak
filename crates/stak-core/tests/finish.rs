mod common;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use common::git;
use stak_core::{
    Error, Result,
    github::{
        BranchPr, FinishOptions, Forge, NewPull, PrState, PullRequest, PullUpdate, RepoInfo,
        RepoSlug, Review, ReviewKind, ReviewState, finish,
        finish::{PullOutcome, PushOutcome},
        map, pr,
    },
    stack::Stack,
};
use stak_testkit::TestRepo;

/// GitHub in memory. PRs can only be opened for branches that are on `origin`.
struct MemoryForge {
    origin: PathBuf,
    pulls: RefCell<Vec<PullRequest>>,
    reviews: RefCell<HashMap<u64, Vec<Review>>>,
    next: Cell<u64>,
    writes: Cell<usize>,
    fail_writes_with: RefCell<Option<fn() -> Error>>,
}

impl MemoryForge {
    fn new(origin: PathBuf) -> Self {
        Self {
            origin,
            pulls: RefCell::default(),
            reviews: RefCell::default(),
            next: Cell::new(1),
            writes: Cell::new(0),
            fail_writes_with: RefCell::default(),
        }
    }

    fn seed(&self, number: u64, head: &str, base: &str, body: &str) {
        self.pulls.borrow_mut().push(PullRequest {
            number,
            title: head.into(),
            body: body.into(),
            head: head.into(),
            head_owner: Some("acme".into()),
            base: base.into(),
            state: PrState::Open,
            draft: false,
            url: format!("https://github.com/acme/app/pull/{number}"),
        });
        self.next.set(self.next.get().max(number + 1));
    }

    fn get(&self, head: &str) -> PullRequest {
        self.pulls
            .borrow()
            .iter()
            .find(|p| p.head == head && p.state == PrState::Open)
            .cloned()
            .unwrap_or_else(|| panic!("no open PR from {head}"))
    }

    fn count(&self) -> usize {
        self.pulls.borrow().len()
    }

    fn on_origin(&self, branch: &str) -> bool {
        self.origin.join("refs/heads").join(branch).exists() || {
            let packed = fs::read_to_string(self.origin.join("packed-refs")).unwrap_or_default();
            packed
                .lines()
                .any(|l| l.ends_with(&format!(" refs/heads/{branch}")))
        }
    }

    fn write(&self) -> Result<()> {
        if let Some(fail) = *self.fail_writes_with.borrow() {
            return Err(fail());
        }
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
}

impl Forge for MemoryForge {
    fn repository(&self, repo: &RepoSlug) -> Result<RepoInfo> {
        Ok(RepoInfo {
            slug: repo.clone(),
            default_branch: "main".into(),
            fork_of: None,
        })
    }

    fn open_pulls(&self, _: &RepoSlug) -> Result<Vec<PullRequest>> {
        Ok(self
            .pulls
            .borrow()
            .iter()
            .filter(|p| p.state == PrState::Open)
            .cloned()
            .collect())
    }

    fn pull(&self, _: &RepoSlug, number: u64) -> Result<PullRequest> {
        self.pulls
            .borrow()
            .iter()
            .find(|p| p.number == number)
            .cloned()
            .ok_or_else(|| Error::GitHub(format!("Not Found (HTTP 404) #{number}")))
    }

    fn reviews(&self, _: &RepoSlug, number: u64) -> Result<Vec<Review>> {
        Ok(self
            .reviews
            .borrow()
            .get(&number)
            .cloned()
            .unwrap_or_default())
    }

    fn create_pull(&self, _: &RepoSlug, new: &NewPull) -> Result<PullRequest> {
        self.write()?;
        for branch in [&new.head, &new.base] {
            if !self.on_origin(branch) {
                return Err(Error::GitHub(format!(
                    "{branch} is not on GitHub (HTTP 422)"
                )));
            }
        }
        let number = self.next.get();
        self.next.set(number + 1);
        self.seed(number, &new.head, &new.base, &new.body);
        let mut pulls = self.pulls.borrow_mut();
        let pull = pulls.last_mut().unwrap();
        pull.title = new.title.clone();
        pull.draft = new.draft;
        Ok(pull.clone())
    }

    fn update_pull(&self, _: &RepoSlug, number: u64, update: &PullUpdate) -> Result<PullRequest> {
        self.write()?;
        if let Some(base) = &update.base {
            if !self.on_origin(base) {
                return Err(Error::GitHub(format!("{base} is not on GitHub (HTTP 422)")));
            }
        }
        let mut pulls = self.pulls.borrow_mut();
        let pull = pulls.iter_mut().find(|p| p.number == number).unwrap();
        if let Some(base) = &update.base {
            pull.base = base.clone();
        }
        if let Some(body) = &update.body {
            pull.body = body.clone();
        }
        Ok(pull.clone())
    }
}

fn slug() -> RepoSlug {
    RepoSlug::new("acme", "app")
}

fn stack_of(names: &[&str]) -> Stack {
    let mut stack = Stack::new("Checkout", "main").unwrap();
    for name in names {
        stack.push(*name).unwrap();
    }
    stack
}

/// A repo whose origin only has `main`; the stack branches are local only.
fn local_stack(names: &[&str]) -> (TestRepo, MemoryForge, Stack) {
    let mut r = TestRepo::new();
    let origin = r.add_origin();
    r.stack("main", names);
    (r, MemoryForge::new(origin), stack_of(names))
}

fn origin_tip(r: &TestRepo, origin: &Path, branch: &str) -> String {
    let out = r
        .command(origin)
        .args(["rev-parse", &format!("refs/heads/{branch}")])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn pushes(report: &stak_core::github::FinishReport) -> Vec<(&str, &PushOutcome)> {
    report.pushes.iter().map(|(n, o)| (n.as_str(), o)).collect()
}

#[test]
fn a_six_branch_local_stack_becomes_six_linked_prs() {
    let names = ["s1", "s2", "s3", "s4", "s5", "s6"];
    let (r, forge, mut stack) = local_stack(&names);
    let options = FinishOptions {
        draft: true,
        ..FinishOptions::default()
    };

    let report = finish(&git(&r), &forge, &slug(), &mut stack, &options).unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert!(report.pushes.iter().all(|(_, o)| *o == PushOutcome::Pushed));
    assert_eq!(forge.count(), 6);

    let mut below = "main";
    for name in names {
        let pull = forge.get(name);
        assert_eq!(pull.base, below, "{name} is on the branch below it");
        assert!(pull.draft);
        assert_eq!(pull.title, format!("add {name}.txt"), "first commit");
        assert_eq!(stack.get(name).unwrap().pr, Some(pull.number));
        assert!(matches!(report.pull_number(name), Some(n) if n == pull.number));
        assert_eq!(origin_tip(&r, &forge.origin, name), r.rev(name));
        assert_eq!(pull.body, map::render(&stack, name), "map lists every PR");
        below = name;
    }

    let writes = forge.writes.get();
    let again = finish(&git(&r), &forge, &slug(), &mut stack, &options).unwrap();
    assert!(
        again
            .pushes
            .iter()
            .all(|(_, o)| *o == PushOutcome::UpToDate)
    );
    assert!(
        again
            .pulls
            .iter()
            .all(|(_, o)| matches!(o, PullOutcome::Unchanged { .. }))
    );
    assert_eq!(
        forge.writes.get(),
        writes,
        "a second Finish changes nothing"
    );
}

#[test]
fn pushing_three_branches_updates_their_existing_prs() {
    let names = ["checkout-ui", "checkout-analytics", "checkout-flags"];
    let mut r = TestRepo::new();
    r.stack("main", &names);
    let origin = r.add_origin();
    let forge = MemoryForge::new(origin);
    forge.seed(415, "checkout-ui", "main", "Adds the summary card.");
    forge.seed(417, "checkout-analytics", "main", "");
    forge.seed(418, "checkout-flags", "checkout-analytics", "");
    let mut stack = stack_of(&names);
    for name in names {
        r.checkout(name);
        r.commit_file(&format!("{name}-2.txt"), "more\n", "more");
    }

    let report = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(
        pushes(&report),
        names
            .iter()
            .map(|n| (*n, &PushOutcome::Pushed))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        report.pulls,
        [
            ("checkout-ui".into(), PullOutcome::Updated { number: 415 }),
            (
                "checkout-analytics".into(),
                PullOutcome::Updated { number: 417 }
            ),
            (
                "checkout-flags".into(),
                PullOutcome::Updated { number: 418 }
            ),
        ]
    );
    assert_eq!(forge.count(), 3, "no new PRs");
    assert_eq!(
        forge.get("checkout-analytics").base,
        "checkout-ui",
        "base fixed"
    );
    let ui = forge.get("checkout-ui").body;
    assert!(
        ui.starts_with("Adds the summary card.\n\n"),
        "description kept"
    );
    assert!(ui.contains("#418 `checkout-flags`"));
}

#[test]
fn a_moved_remote_is_caught_before_any_push() {
    let mut r = TestRepo::new();
    r.stack("main", &["s1", "s2"]);
    let origin = r.add_origin();
    let forge = MemoryForge::new(origin.clone());
    let mut stack = stack_of(&["s1", "s2"]);
    let s1_on_origin = origin_tip(&r, &origin, "s1");
    r.checkout("s1");
    r.commit_file("local.txt", "local\n", "local work");
    r.push_from_elsewhere("s2", "theirs.txt", "theirs\n");

    let err = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, Error::RemoteMoved { branches, .. } if branches == &["s2"]),
        "{err}"
    );
    assert!(err.to_string().contains("fetch, sync, then finish again"));
    assert_eq!(origin_tip(&r, &origin, "s1"), s1_on_origin, "s1 not pushed");
    assert_eq!(forge.writes.get(), 0);
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn make_executable(_: &Path) {}

#[test]
fn a_failed_push_is_reported_and_retried_alone() {
    let (r, forge, mut stack) = local_stack(&["s1", "s2", "s3"]);
    let hook = forge.origin.join("hooks/pre-receive");
    fs::write(
        &hook,
        "#!/bin/sh\nwhile read old new ref; do\n  if [ \"$ref\" = refs/heads/s2 ]; then echo \"s2 is locked\" >&2; exit 1; fi\ndone\n",
    )
    .unwrap();
    make_executable(&hook);

    let report = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(
        matches!(&report.pushes[1], (n, PushOutcome::Failed(why)) if n == "s2" && why.contains("s2 is locked"))
    );
    assert_eq!(report.pushes[0].1, PushOutcome::Pushed);
    assert_eq!(report.pushes[2].1, PushOutcome::Pushed);
    assert!(matches!(report.pulls[0].1, PullOutcome::Created { .. }));
    assert!(matches!(report.pulls[1].1, PullOutcome::Skipped(_)));
    assert!(
        matches!(report.pulls[2].1, PullOutcome::Skipped(_)),
        "s3's base isn't there"
    );
    assert_eq!(report.failed(), ["s2"]);

    fs::remove_file(&hook).unwrap();
    let retry = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(retry.is_complete(), "{retry:?}");
    assert_eq!(
        pushes(&retry),
        [
            ("s1", &PushOutcome::UpToDate),
            ("s2", &PushOutcome::Pushed),
            ("s3", &PushOutcome::UpToDate)
        ]
    );
    assert!(
        matches!(retry.pulls[0].1, PullOutcome::Updated { .. }),
        "map gains s2, s3"
    );
    assert!(matches!(retry.pulls[1].1, PullOutcome::Created { .. }));
    assert!(matches!(retry.pulls[2].1, PullOutcome::Created { .. }));
    assert_eq!(forge.get("s3").base, "s2");
}

#[test]
fn a_rate_limit_stops_github_calls_but_keeps_the_pushes() {
    let (r, forge, mut stack) = local_stack(&["s1", "s2"]);
    *forge.fail_writes_with.borrow_mut() = Some(|| Error::RateLimited {
        retry_after_secs: Some(120),
    });

    let report = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(report.pushes.iter().all(|(_, o)| *o == PushOutcome::Pushed));
    assert_eq!(
        report.stopped.as_deref(),
        Some("GitHub's rate limit is used up; try again in 2 minutes")
    );
    assert!(!report.is_complete());

    *forge.fail_writes_with.borrow_mut() = None;
    let retry = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(retry.is_complete());
    assert_eq!(forge.count(), 2);
}

#[test]
fn editing_the_stack_updates_every_prs_map() {
    let (r, forge, mut stack) = local_stack(&["s1", "s2", "s3"]);
    finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    let s2 = forge.get("s2").number;

    stack.remove("s2").unwrap();
    let report = finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    assert!(report.is_complete(), "{report:?}");
    assert_eq!(forge.get("s3").base, "s1");
    for name in ["s1", "s3"] {
        let body = forge.get(name).body;
        assert_eq!(body, map::render(&stack, name));
        assert!(
            !body.contains(&format!("#{s2} ")),
            "{name} no longer lists s2"
        );
    }
}

#[test]
fn reads_each_branchs_pr_and_review_state() {
    let (r, forge, mut stack) = local_stack(&["s1", "s2", "s3"]);
    finish(
        &git(&r),
        &forge,
        &slug(),
        &mut stack,
        &FinishOptions::default(),
    )
    .unwrap();
    let (n1, n2) = (forge.get("s1").number, forge.get("s2").number);
    let review = |user: &str, kind| Review {
        user: user.into(),
        kind,
    };
    forge.reviews.borrow_mut().insert(
        n1,
        vec![
            review("ana", ReviewKind::Approved),
            review("bo", ReviewKind::Approved),
        ],
    );
    forge
        .reviews
        .borrow_mut()
        .insert(n2, vec![review("ana", ReviewKind::ChangesRequested)]);

    let prs = pr::for_stack(&forge, &slug(), &stack).unwrap();
    let state = |name: &str| {
        prs.get(name)
            .map(|BranchPr { pull, review }| (pull.number, *review))
    };
    assert_eq!(state("s1"), Some((n1, ReviewState::Approved { count: 2 })));
    assert_eq!(state("s2"), Some((n2, ReviewState::ChangesRequested)));
    assert_eq!(state("s3").map(|(_, r)| r), Some(ReviewState::None));
}
