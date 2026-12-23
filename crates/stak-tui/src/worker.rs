use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use stak_core::{
    github::{
        BranchPr, FinishReport, GitHub, PullRequest, RepoSlug,
        auth::{Token, TokenSource},
        import::ImportedChain,
    },
    stack::Stack,
};

/// A result from work done off the UI thread: network calls and clones.
#[derive(Debug)]
pub enum Msg {
    SignIn(Option<(Token, TokenSource)>),
    Fetched {
        root: PathBuf,
        result: Result<(), String>,
    },
    Prs {
        root: PathBuf,
        prs: Vec<(String, BTreeMap<String, BranchPr>)>,
        pulls: Vec<PullRequest>,
    },
    PrsFailed {
        root: PathBuf,
        error: String,
    },
    Finished {
        root: PathBuf,
        stack: Box<Stack>,
        result: Result<FinishReport, String>,
    },
    Cloned(Result<PathBuf, String>),
    UserRepos(Result<Vec<RepoSlug>, String>),
    ImportChains {
        root: PathBuf,
        result: Result<Vec<ImportedChain>, String>,
    },
    Adopted {
        root: PathBuf,
        result: Result<Stack, String>,
    },
    PrClosed(Result<u64, String>),
    /// PRs from GitHub went on top of stacks: (stack, branch, PR).
    Extended {
        root: PathBuf,
        result: Result<Vec<(String, String, u64)>, String>,
    },
    /// The tag of a newer stak, if there is one.
    UpdateChecked(Result<Option<String>, String>),
}

/// Runs jobs on their own threads and hands their results back.
pub struct Worker {
    tx: Sender<(u64, Msg)>,
    rx: Receiver<(u64, Msg)>,
    next: u64,
    /// Jobs still running: (id, what the status bar says).
    running: Vec<(u64, String)>,
}

impl Default for Worker {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            next: 0,
            running: Vec::new(),
        }
    }
}

impl Worker {
    pub fn spawn(&mut self, label: impl Into<String>, job: impl FnOnce() -> Msg + Send + 'static) {
        let id = self.next;
        self.next += 1;
        self.running.push((id, label.into()));
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send((id, job()));
        });
    }

    pub fn try_recv(&mut self) -> Option<Msg> {
        let (id, msg) = self.rx.try_recv().ok()?;
        self.running.retain(|(i, _)| *i != id);
        Some(msg)
    }

    /// Waits for the next result. For tests.
    #[cfg(test)]
    pub fn recv_timeout(&mut self, timeout: std::time::Duration) -> Option<Msg> {
        let (id, msg) = self.rx.recv_timeout(timeout).ok()?;
        self.running.retain(|(i, _)| *i != id);
        Some(msg)
    }

    pub fn is_busy(&self) -> bool {
        !self.running.is_empty()
    }

    /// What's running, for the status bar: "fetching…".
    pub fn label(&self) -> Option<String> {
        let (_, first) = self.running.first()?;
        Some(match self.running.len() {
            1 => format!("{first}…"),
            n => format!("{first}… (+{})", n - 1),
        })
    }
}

/// A GitHub client for `host`.
pub fn github(token: Token, host: &str) -> GitHub {
    GitHub::with_api_url(token, GitHub::api_url_for(host))
}
