use super::{
    Forge, NewPull, PrState, PullRequest, PullUpdate, RepoSlug, map,
    push::{self, PushNeed},
};
use crate::{Error, Result, git::Git, stack::Stack};

#[derive(Debug, Clone)]
pub struct FinishOptions {
    pub remote: String,
    /// Open new PRs as drafts.
    pub draft: bool,
}

impl Default for FinishOptions {
    fn default() -> Self {
        Self {
            remote: crate::stack::status::DEFAULT_REMOTE.to_owned(),
            draft: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed,
    UpToDate,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullOutcome {
    Created {
        number: u64,
    },
    /// Base or description changed.
    Updated {
        number: u64,
    },
    Unchanged {
        number: u64,
    },
    /// No PR was opened or changed, and why.
    Skipped(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FinishReport {
    pub pushes: Vec<(String, PushOutcome)>,
    pub pulls: Vec<(String, PullOutcome)>,
    /// Set when GitHub stopped answering part way (offline, rate limit, sign-in):
    /// the remaining PR changes weren't tried.
    pub stopped: Option<String>,
}

impl FinishReport {
    /// Branches whose push or PR change failed or wasn't reached. Running
    /// Finish again retries only these: everything that worked is now up to date.
    pub fn failed(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .pushes
            .iter()
            .filter(|(_, o)| matches!(o, PushOutcome::Failed(_)))
            .map(|(n, _)| n.as_str())
            .collect();
        for (name, outcome) in &self.pulls {
            if matches!(outcome, PullOutcome::Failed(_)) && !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names
    }

    pub fn is_complete(&self) -> bool {
        self.stopped.is_none() && self.failed().is_empty()
    }

    pub fn pull_number(&self, branch: &str) -> Option<u64> {
        self.pulls
            .iter()
            .find(|(n, _)| n == branch)
            .and_then(|(_, o)| match o {
                PullOutcome::Created { number }
                | PullOutcome::Updated { number }
                | PullOutcome::Unchanged { number } => Some(*number),
                _ => None,
            })
    }
}

/// Finish: push the stack's changed branches, then make GitHub match the
/// stack. Every branch gets one open PR whose base is the branch below it, and
/// every PR's description carries the current stack map. Records PR numbers in
/// `stack`; the caller saves it.
///
/// Refuses before pushing anything if the remote has commits the stack
/// doesn't. A push or PR change that fails is reported, and the rest go ahead.
pub fn finish(
    git: &Git,
    forge: &dyn Forge,
    repo: &RepoSlug,
    stack: &mut Stack,
    options: &FinishOptions,
) -> Result<FinishReport> {
    let plan = push::plan(git, stack, &options.remote)?;
    push::ensure_not_moved(&plan)?;

    let mut report = FinishReport::default();
    let mut on_remote: Vec<String> = plan.remote_tips.keys().cloned().collect();
    for (name, need) in &plan.branches {
        let outcome = match need {
            PushNeed::UpToDate => PushOutcome::UpToDate,
            _ => match push::push_branch(git, &options.remote, name) {
                Ok(()) => {
                    on_remote.push(name.clone());
                    PushOutcome::Pushed
                }
                Err(err) => {
                    tracing::warn!("push of {name} failed: {err}");
                    PushOutcome::Failed(push_failure(&err))
                }
            },
        };
        report.pushes.push((name.clone(), outcome));
    }

    if let Err(err) = sync_pulls(git, forge, repo, stack, options, &on_remote, &mut report) {
        if is_fatal(&err) {
            report.stopped = Some(err.to_string());
        } else {
            return Err(err);
        }
    }
    Ok(report)
}

enum Slot {
    Pull {
        pull: PullRequest,
        created: bool,
        base_changed: bool,
    },
    Done(PullOutcome),
}

fn sync_pulls(
    git: &Git,
    forge: &dyn Forge,
    repo: &RepoSlug,
    stack: &mut Stack,
    options: &FinishOptions,
    on_remote: &[String],
    report: &mut FinishReport,
) -> Result<()> {
    let remote_has = |b: &str| on_remote.iter().any(|r| r == b);
    let mut open: Vec<PullRequest> = forge
        .open_pulls(repo)?
        .into_iter()
        .filter(|p| p.state == PrState::Open)
        .collect();

    // Pass 1: one open PR per branch, on the branch below it.
    let mut slots = Vec::with_capacity(stack.len());
    for index in 0..stack.len() {
        let name = stack.branches[index].name.clone();
        let base = stack.parent_of(index).to_owned();
        let existing = open
            .iter()
            .position(|p| p.is_from(repo, &name))
            .map(|i| open.swap_remove(i));

        let result = match existing {
            Some(pull) if pull.base == base || !remote_has(&base) => Ok(Slot::Pull {
                pull,
                created: false,
                base_changed: false,
            }),
            Some(pull) => {
                let update = PullUpdate {
                    base: Some(base),
                    ..PullUpdate::default()
                };
                forge
                    .update_pull(repo, pull.number, &update)
                    .map(|pull| Slot::Pull {
                        pull,
                        created: false,
                        base_changed: true,
                    })
            }
            None if !remote_has(&name) => Ok(Slot::Done(PullOutcome::Skipped(format!(
                "{name} isn't on the remote"
            )))),
            None if !remote_has(&base) => Ok(Slot::Done(PullOutcome::Skipped(format!(
                "{base} isn't on the remote"
            )))),
            None => {
                let new = NewPull {
                    title: title_for(git, &base, &name),
                    head: name.clone(),
                    base,
                    body: String::new(),
                    draft: options.draft,
                };
                forge.create_pull(repo, &new).map(|pull| Slot::Pull {
                    pull,
                    created: true,
                    base_changed: false,
                })
            }
        };
        let slot = match result {
            Ok(slot) => slot,
            Err(err) if is_fatal(&err) => return Err(err),
            Err(err) => Slot::Done(PullOutcome::Failed(err.to_string())),
        };
        if let Slot::Pull { pull, .. } = &slot {
            stack.set_pr(&name, Some(pull.number))?;
        }
        slots.push((name, slot));
    }

    // Pass 2: the stack map, now that every PR has its number.
    for (name, slot) in slots {
        let outcome = match slot {
            Slot::Done(outcome) => outcome,
            Slot::Pull {
                pull,
                created,
                base_changed,
            } => {
                let number = pull.number;
                let body = map::upsert(&pull.body, &map::render(stack, &name));
                let body_changed = body != pull.body;
                let update = PullUpdate {
                    body: Some(body),
                    ..PullUpdate::default()
                };
                match body_changed.then(|| forge.update_pull(repo, number, &update)) {
                    Some(Err(err)) if is_fatal(&err) => return Err(err),
                    Some(Err(err)) => PullOutcome::Failed(err.to_string()),
                    _ if created => PullOutcome::Created { number },
                    _ if base_changed || body_changed => PullOutcome::Updated { number },
                    _ => PullOutcome::Unchanged { number },
                }
            }
        };
        report.pulls.push((name, outcome));
    }
    Ok(())
}

/// Errors that would fail every remaining call too, so Finish stops asking.
fn is_fatal(err: &Error) -> bool {
    matches!(
        err,
        Error::Offline(_) | Error::RateLimited { .. } | Error::TokenRejected | Error::NotSignedIn
    )
}

fn push_failure(err: &Error) -> String {
    match err {
        Error::Git { stderr, .. } if !stderr.trim().is_empty() => stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(stderr)
            .trim()
            .to_owned(),
        other => other.to_string(),
    }
}

/// A new PR's title: the first commit on the branch, or the branch name.
fn title_for(git: &Git, base: &str, branch: &str) -> String {
    let range = format!("{base}..{branch}");
    git.run([
        "log",
        "--reverse",
        "--no-merges",
        "--format=%s",
        range.as_str(),
    ])
    .ok()
    .and_then(|out| out.lines().next().map(str::to_owned))
    .filter(|t| !t.trim().is_empty())
    .unwrap_or_else(|| branch.to_owned())
}
