use std::{
    collections::BTreeMap, ffi::OsString, fs, path::PathBuf, process::Output, sync::mpsc::Sender,
};

use serde::{Deserialize, Serialize};

use super::{ConflictFile, MergeStep, Phase, Plan, StartPoint, SyncState, conflict};
use crate::{
    Error, Result,
    event::CoreEvent,
    git::{
        Git, Head,
        branch::{self, local_ref},
        repo,
        runner::failure,
    },
};

/// How a finished step went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepOutcome {
    /// Merged, cleanly or after the user resolved conflicts and stak committed.
    Merged { commit: String },
    /// The target already had everything; no merge needed.
    NothingToDo,
    /// The user resolved the conflicts and committed the merge themselves.
    CommittedByUser { commit: String },
}

/// Where a sync stands after a call: finished, or waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Done,
    /// Stopped on conflicts. Continuing stays blocked until every file is clean.
    Conflicts {
        step: MergeStep,
        files: Vec<ConflictFile>,
    },
    /// Conflicts are resolved and staged: commit with the proposed message, or
    /// an edited one.
    ReadyToCommit(CommitProposal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitProposal {
    pub step: MergeStep,
    pub message: String,
    pub conflicted_files: Vec<String>,
    /// Files the merge changed without conflicts.
    pub merged_cleanly: usize,
    /// Short hashes of the target's tip and the merged branch's tip.
    pub parents: [String; 2],
}

/// Runs a [`Plan`] one merge at a time. Clean merges are committed as they go;
/// a conflict pauses the sync until the user resolves it and agrees to the
/// commit. Progress is saved after every change, so the sync can be resumed
/// after the app closes, or aborted with every branch put back.
pub struct SyncEngine {
    git: Git,
    root: PathBuf,
    state_path: PathBuf,
    state: SyncState,
    events: Option<Sender<CoreEvent>>,
}

impl SyncEngine {
    /// Starts a new sync. Refuses if one is already in progress here, or the
    /// working tree has uncommitted changes.
    pub fn start(git: &Git, plan: Plan) -> Result<Self> {
        let repo = repo::open(git)?;
        let git = git.at(&repo.root);
        let state_path = SyncState::path(&repo.git_dir);
        if state_path.exists() {
            return Err(Error::SyncInProgress);
        }
        repo::ensure_clean(&git)?;

        let start = match repo.head {
            Head::Branch(name) => StartPoint::Branch(name),
            Head::Detached { commit } => StartPoint::Detached(commit),
            Head::Unborn(name) => {
                return Err(Error::Sync(format!(
                    "{name} has no commits yet; commit something first"
                )));
            }
        };

        let mut original_tips = BTreeMap::new();
        for step in &plan.steps {
            branch::tip(&git, &step.from_ref())?;
            if !original_tips.contains_key(&step.into) {
                let tip = branch::tip(&git, &local_ref(&step.into))?;
                original_tips.insert(step.into.clone(), tip);
            }
        }

        let engine = Self {
            git,
            root: repo.root,
            state_path,
            state: SyncState::new(plan, start, original_tips),
            events: None,
        };
        engine.save()?;
        Ok(engine)
    }

    /// Picks up a sync paused earlier, if there is one.
    pub fn resume(git: &Git) -> Result<Option<Self>> {
        let repo = repo::open(git)?;
        let state_path = SyncState::path(&repo.git_dir);
        let Some(state) = SyncState::load(&state_path)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            git: git.at(&repo.root),
            root: repo.root,
            state_path,
            state,
            events: None,
        }))
    }

    pub fn in_progress(git: &Git) -> Result<bool> {
        let repo = repo::open(git)?;
        Ok(SyncState::path(&repo.git_dir).exists())
    }

    /// Sends progress and git output to `tx` as the sync runs.
    pub fn with_events(mut self, tx: Sender<CoreEvent>) -> Self {
        self.events = Some(tx);
        self
    }

    pub fn state(&self) -> &SyncState {
        &self.state
    }

    /// Runs steps until the plan is done or one needs the user. On a paused
    /// sync this is the same as [`continue_sync`](Self::continue_sync).
    pub fn run(&mut self) -> Result<Progress> {
        if self.state.phase != Phase::Running {
            return self.continue_sync();
        }
        while let Some(step) = self.state.current_step().cloned() {
            self.emit(CoreEvent::StepStarted {
                index: self.state.current,
                total: self.state.plan.steps.len(),
                step: step.clone(),
            });
            let into = local_ref(&step.into);
            let from = step.from_ref();

            if branch::contains(&self.git, &into, &from)? {
                self.finish_step(StepOutcome::NothingToDo)?;
                continue;
            }

            self.git.run(["checkout", "--quiet", step.into.as_str()])?;
            self.state.step_start_tip = Some(branch::tip(&self.git, &into)?);
            self.save()?;

            let args = ["merge", "--no-ff", "--no-edit", step.from.as_str()];
            let output = self.git.output(args)?;
            self.emit_output(&output);

            if output.status.success() {
                let commit = branch::tip(&self.git, "HEAD")?;
                self.finish_step(StepOutcome::Merged { commit })?;
                continue;
            }
            if !self.merge_in_progress()? {
                // Git refused to start the merge, so nothing changed.
                let args: Vec<OsString> = args.iter().map(OsString::from).collect();
                return Err(failure(&args, &output));
            }

            self.state.phase = Phase::Conflicted;
            self.state.conflicted_files = conflict::unmerged_paths(&self.git)?;
            self.save()?;
            let files = self.check_again();
            self.emit(CoreEvent::Conflicts {
                files: files.clone(),
            });
            return Ok(Progress::Conflicts { step, files });
        }
        self.finish()
    }

    /// Counts the conflict markers left in each file the merge stopped on.
    pub fn check_again(&self) -> Vec<ConflictFile> {
        conflict::check(&self.root, &self.state.conflicted_files)
    }

    /// Moves a paused sync on. While conflict markers are left it stays on
    /// [`Progress::Conflicts`]. Once they're gone it stages the files and
    /// offers the commit. If the user committed the merge themselves, it notices
    /// and carries on with the next step.
    pub fn continue_sync(&mut self) -> Result<Progress> {
        let Some(step) = self.state.current_step().cloned() else {
            return self.finish();
        };
        if self.state.phase == Phase::Running {
            return self.run();
        }

        if !self.merge_in_progress()? {
            if let Some(commit) = self.committed_by_user(&step)? {
                self.finish_step(StepOutcome::CommittedByUser { commit })?;
            } else {
                // The merge was abandoned outside stak: run the step again.
                self.reset_step()?;
            }
            return self.run();
        }

        let files = self.check_again();
        if files.iter().any(|f| !f.is_resolved()) {
            return Ok(Progress::Conflicts { step, files });
        }

        let mut add: Vec<&str> = vec!["add", "--all", "--"];
        add.extend(self.state.conflicted_files.iter().map(String::as_str));
        self.git.run(&add)?;
        self.state.phase = Phase::ReadyToCommit;
        self.save()?;
        self.emit(CoreEvent::ReadyToCommit);
        Ok(Progress::ReadyToCommit(self.proposal(&step)?))
    }

    /// Commits the resolved merge with `message`, or the proposed one, then
    /// carries on with the rest of the plan. Git's hooks run as usual.
    pub fn commit(&mut self, message: Option<&str>) -> Result<Progress> {
        match self.state.phase {
            Phase::Running => {
                return Err(Error::Sync("no merge is waiting to be committed".into()));
            }
            Phase::Conflicted => {
                let files = self.check_again();
                let left: Vec<String> = files
                    .into_iter()
                    .filter(|f| !f.is_resolved())
                    .map(|f| f.path)
                    .collect();
                if !left.is_empty() {
                    return Err(Error::ConflictsLeft { files: left });
                }
                // Stages the files; or, if the user already committed, moves on.
                match self.continue_sync()? {
                    Progress::ReadyToCommit(_) => {}
                    other => return Ok(other),
                }
            }
            Phase::ReadyToCommit => {}
        }
        let Some(step) = self.state.current_step().cloned() else {
            return self.finish();
        };
        if !self.merge_in_progress()? {
            return self.continue_sync();
        }

        let message = match message {
            Some(message) => message.to_owned(),
            None => default_message(&step, &self.state.conflicted_files),
        };
        let message_file = self.state_path.with_file_name("MERGE_MSG");
        fs::write(&message_file, message)?;
        let args: Vec<OsString> = vec![
            "commit".into(),
            "--quiet".into(),
            "--cleanup=whitespace".into(),
            "--file".into(),
            message_file.clone().into(),
        ];
        let output = self.git.output(&args);
        let _ = fs::remove_file(&message_file);
        let output = output?;
        self.emit_output(&output);
        if !output.status.success() {
            return Err(failure(&args, &output));
        }

        let commit = branch::tip(&self.git, "HEAD")?;
        self.finish_step(StepOutcome::Merged { commit })?;
        self.run()
    }

    /// Abandons the sync: aborts the merge in progress, puts every branch the
    /// sync touched back on its starting commit, and returns the user to where
    /// they started.
    pub fn abort(self) -> Result<()> {
        if self.merge_in_progress()? {
            self.git.run(["merge", "--abort"])?;
        }
        self.git.run(["checkout", "--quiet", "--detach"])?;
        for (name, tip) in &self.state.original_tips {
            let refname = local_ref(name);
            if !branch::ref_exists(&self.git, &refname)? {
                self.git
                    .run(["update-ref", "-m", "stak: abort sync", &refname, tip])?;
                continue;
            }
            let now = branch::tip(&self.git, &refname)?;
            if now != *tip {
                self.git.run([
                    "update-ref",
                    "-m",
                    "stak: abort sync",
                    refname.as_str(),
                    tip.as_str(),
                    now.as_str(),
                ])?;
            }
        }
        self.return_to_start()?;
        self.clear()?;
        self.emit(CoreEvent::Aborted);
        Ok(())
    }

    fn proposal(&self, step: &MergeStep) -> Result<CommitProposal> {
        let conflicted = self.state.conflicted_files.clone();
        let staged = self
            .git
            .run(["diff", "--cached", "--name-only", "-z", "HEAD"])?;
        let merged_cleanly = staged
            .split('\0')
            .filter(|p| !p.is_empty() && !conflicted.iter().any(|c| c == p))
            .count();
        let short = |rev: &str| self.git.run(["rev-parse", "--short", rev]);
        Ok(CommitProposal {
            step: step.clone(),
            message: default_message(step, &conflicted),
            conflicted_files: conflicted,
            merged_cleanly,
            parents: [short("HEAD")?, short("MERGE_HEAD")?],
        })
    }

    fn committed_by_user(&self, step: &MergeStep) -> Result<Option<String>> {
        let into = local_ref(&step.into);
        let tip = branch::tip(&self.git, &into)?;
        let moved = self.state.step_start_tip.as_deref() != Some(tip.as_str());
        if moved && branch::contains(&self.git, &into, &step.from_ref())? {
            return Ok(Some(tip));
        }
        Ok(None)
    }

    fn finish_step(&mut self, outcome: StepOutcome) -> Result<()> {
        self.emit(CoreEvent::StepFinished {
            index: self.state.current,
            outcome: outcome.clone(),
        });
        self.state.outcomes.push(outcome);
        self.state.current += 1;
        self.reset_step()
    }

    fn reset_step(&mut self) -> Result<()> {
        self.state.phase = Phase::Running;
        self.state.step_start_tip = None;
        self.state.conflicted_files.clear();
        self.save()
    }

    fn finish(&mut self) -> Result<Progress> {
        self.return_to_start()?;
        self.clear()?;
        self.emit(CoreEvent::Done);
        Ok(Progress::Done)
    }

    fn return_to_start(&self) -> Result<()> {
        match &self.state.start {
            StartPoint::Branch(name) => self.git.run(["checkout", "--quiet", name.as_str()]),
            StartPoint::Detached(commit) => {
                self.git
                    .run(["checkout", "--quiet", "--detach", commit.as_str()])
            }
        }
        .map(drop)
    }

    fn merge_in_progress(&self) -> Result<bool> {
        branch::ref_exists(&self.git, "MERGE_HEAD")
    }

    fn save(&self) -> Result<()> {
        self.state.save(&self.state_path)
    }

    fn clear(&self) -> Result<()> {
        match fs::remove_file(&self.state_path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    fn emit(&self, event: CoreEvent) {
        if let Some(tx) = &self.events {
            let _ = tx.send(event);
        }
    }

    fn emit_output(&self, output: &Output) {
        for stream in [&output.stdout, &output.stderr] {
            for line in String::from_utf8_lossy(stream).lines() {
                if !line.trim().is_empty() {
                    self.emit(CoreEvent::GitOutput(line.to_owned()));
                }
            }
        }
    }
}

/// The message the commit prompt offers: what git would write, with the files
/// that conflicted listed.
pub fn default_message(step: &MergeStep, conflicted: &[String]) -> String {
    let mut message = match step.from.strip_prefix("refs/remotes/") {
        Some(remote) => format!("Merge remote-tracking branch '{remote}' into {}", step.into),
        None => format!("Merge branch '{}' into {}", step.from, step.into),
    };
    if !conflicted.is_empty() {
        message.push_str("\n\nConflicts:");
        for path in conflicted {
            message.push_str("\n    ");
            message.push_str(path);
        }
    }
    message
}
