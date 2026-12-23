#![allow(dead_code)]

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::PathBuf,
};

use stak_core::{
    Error, Result,
    github::{Forge, NewPull, PrState, PullRequest, PullUpdate, RepoInfo, RepoSlug, Review},
};

/// GitHub in memory. PRs can only be opened for branches that are on `origin`.
pub struct MemoryForge {
    pub origin: PathBuf,
    pub pulls: RefCell<Vec<PullRequest>>,
    pub reviews: RefCell<HashMap<u64, Vec<Review>>>,
    next: Cell<u64>,
    pub writes: Cell<usize>,
    pub fail_writes_with: RefCell<Option<fn() -> Error>>,
}

impl MemoryForge {
    pub fn new(origin: PathBuf) -> Self {
        Self {
            origin,
            pulls: RefCell::default(),
            reviews: RefCell::default(),
            next: Cell::new(1),
            writes: Cell::new(0),
            fail_writes_with: RefCell::default(),
        }
    }

    pub fn seed(&self, number: u64, head: &str, base: &str, body: &str) {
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

    pub fn get(&self, head: &str) -> PullRequest {
        self.pulls
            .borrow()
            .iter()
            .find(|p| p.head == head && p.state == PrState::Open)
            .cloned()
            .unwrap_or_else(|| panic!("no open PR from {head}"))
    }

    pub fn count(&self) -> usize {
        self.pulls.borrow().len()
    }

    pub fn on_origin(&self, branch: &str) -> bool {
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
    fn user_repos(&self) -> Result<Vec<RepoSlug>> {
        Ok(vec![RepoSlug::new("acme", "app")])
    }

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
        if update.close {
            pull.state = PrState::Closed;
        }
        Ok(pull.clone())
    }
}
