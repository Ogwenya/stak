use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::TempDir;

/// A git repository in a temp folder, deleted on drop.
///
/// Git runs with the user's global and system config shut out, so tests behave
/// the same on every machine. Every helper panics with git's stderr on failure:
/// a broken fixture should fail the test loudly.
pub struct TestRepo {
    dir: TempDir,
    /// An empty file that stands in for `~/.gitconfig`.
    global_config: PathBuf,
    origin: Option<TempDir>,
}

impl TestRepo {
    /// A repo on `main` with one commit, so `main` exists as a base.
    pub fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("stak-test-")
            .tempdir()
            .expect("create temp dir");
        let global_config = dir.path().join(".test-gitconfig");
        fs::write(&global_config, "").expect("write empty gitconfig");
        let workdir = dir.path().join("repo");
        fs::create_dir(&workdir).expect("create repo dir");

        let repo = Self {
            dir,
            global_config,
            origin: None,
        };
        repo.git(["init", "--quiet", "--initial-branch=main"]);
        for (key, value) in [
            ("user.name", "stak tests"),
            ("user.email", "tests@stak.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
            ("merge.conflictStyle", "merge"),
        ] {
            repo.git(["config", key, value]);
        }
        repo.commit_file("README.md", "# test repo\n", "initial commit");
        repo
    }

    /// The working tree root.
    pub fn path(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    /// Runs git in the repo and returns trimmed stdout. Panics if git fails.
    pub fn git<I, S>(&self, args: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let output = self.try_git(&args);
        assert!(
            output.status.success(),
            "git {:?} failed:\n{}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// Runs git and returns the raw output, whatever the exit code.
    pub fn try_git<I, S>(&self, args: I) -> Output
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.command(self.path())
            .args(args)
            .output()
            .expect("run git")
    }

    /// A `git` command with the test environment, run in `dir`.
    pub fn command(&self, dir: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).envs(self.env());
        cmd
    }

    /// The environment every test git command runs with: the machine's global
    /// and system config shut out, no prompts, no repo discovery above the temp
    /// folder. Give it to code under test that runs git itself.
    pub fn env(&self) -> Vec<(&'static str, OsString)> {
        vec![
            (
                "GIT_CONFIG_GLOBAL",
                self.global_config.clone().into_os_string(),
            ),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("GIT_CEILING_DIRECTORIES", self.ceiling().into_os_string()),
            ("LC_ALL", "C".into()),
        ]
    }

    // macOS temp folders sit behind a symlink, and git compares ceilings by
    // real path. Windows' canonical form (\\?\C:\...) is one git doesn't read.
    fn ceiling(&self) -> PathBuf {
        if cfg!(windows) {
            return self.dir.path().to_path_buf();
        }
        fs::canonicalize(self.dir.path()).unwrap_or_else(|_| self.dir.path().to_path_buf())
    }

    /// The temp folder that holds the repo. Put other test folders here (a
    /// non-repo folder, a bare repo, a worktree) so they are cleaned up too.
    pub fn scratch(&self) -> &Path {
        self.dir.path()
    }

    /// Writes a file, creating parent folders. Does not stage or commit.
    pub fn write(&self, path: &str, contents: &str) -> &Self {
        let full = self.path().join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, contents).expect("write file");
        self
    }

    /// Reads a file from the working tree.
    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path().join(path)).expect("read file")
    }

    /// Stages everything and commits. Returns the new commit's hash.
    pub fn commit(&self, message: &str) -> String {
        self.git(["add", "--all"]);
        self.git(["commit", "--quiet", "--allow-empty", "-m", message]);
        self.rev("HEAD")
    }

    /// Writes one file and commits it. Returns the new commit's hash.
    pub fn commit_file(&self, path: &str, contents: &str, message: &str) -> String {
        self.write(path, contents);
        self.commit(message)
    }

    /// Creates `name` at HEAD and checks it out.
    pub fn branch(&self, name: &str) -> &Self {
        self.git(["checkout", "--quiet", "-b", name]);
        self
    }

    pub fn checkout(&self, name: &str) -> &Self {
        self.git(["checkout", "--quiet", name]);
        self
    }

    /// The checked-out branch, or `None` on a detached HEAD.
    pub fn current_branch(&self) -> Option<String> {
        let out = self.try_git(["symbolic-ref", "--quiet", "--short", "HEAD"]);
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// The full hash `rev` points at.
    pub fn rev(&self, rev: &str) -> String {
        self.git(["rev-parse", "--verify", rev])
    }

    /// True when `descendant` contains every commit of `ancestor`.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        self.try_git(["merge-base", "--is-ancestor", ancestor, descendant])
            .status
            .success()
    }

    /// Builds a chain of branches, each on top of the one before, starting from
    /// `base`. Each branch gets one commit adding `<branch>.txt`. Returns the
    /// tip of each branch, bottom to top, and leaves the top branch checked out.
    pub fn stack(&self, base: &str, branches: &[&str]) -> Vec<String> {
        self.checkout(base);
        branches
            .iter()
            .map(|name| {
                self.branch(name);
                let file = format!("{}.txt", name.replace('/', "-"));
                self.commit_file(&file, &format!("{name}\n"), &format!("add {file}"))
            })
            .collect()
    }

    /// Makes merging `lower` into `upper` conflict on `path`: commits different
    /// contents for `path` on each branch. Returns to the branch that was checked
    /// out before.
    pub fn conflict(&self, lower: &str, upper: &str, path: &str) -> &Self {
        let start = self.current_branch();
        self.checkout(upper);
        self.commit_file(
            path,
            &format!("written on {upper}\n"),
            &format!("{upper}: edit {path}"),
        );
        self.checkout(lower);
        self.commit_file(
            path,
            &format!("written on {lower}\n"),
            &format!("{lower}: edit {path}"),
        );
        if let Some(branch) = start {
            self.checkout(&branch);
        }
        self
    }

    /// True while a merge is stopped (conflicts, or not yet committed).
    pub fn merge_in_progress(&self) -> bool {
        self.try_git(["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])
            .status
            .success()
    }

    /// Paths with unresolved conflicts.
    pub fn conflicted_files(&self) -> Vec<String> {
        self.git(["diff", "--name-only", "--diff-filter=U"])
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Adds a bare repository as `origin` and pushes every local branch to it.
    /// Returns the bare repo's path.
    pub fn add_origin(&mut self) -> PathBuf {
        let bare = tempfile::Builder::new()
            .prefix("stak-origin-")
            .tempdir()
            .expect("create origin dir");
        let out = self
            .command(bare.path())
            .args(["init", "--quiet", "--bare", "--initial-branch=main"])
            .output()
            .expect("run git");
        assert!(out.status.success(), "git init --bare failed");

        let path = bare.path().to_path_buf();
        self.git([
            OsString::from("remote"),
            "add".into(),
            "origin".into(),
            path.clone().into_os_string(),
        ]);
        self.git(["push", "--quiet", "--all", "--set-upstream", "origin"]);
        self.origin = Some(bare);
        path
    }

    /// Commits straight to `branch` on origin, as a teammate's push would, without
    /// touching the local branch. Returns the new commit's hash.
    pub fn push_from_elsewhere(&self, branch: &str, path: &str, contents: &str) -> String {
        let origin = self.origin.as_ref().expect("call add_origin first");
        let clone = tempfile::Builder::new()
            .prefix("stak-clone-")
            .tempdir()
            .expect("create clone dir");
        let run = |dir: &Path, args: &[&str]| {
            let out = self.command(dir).args(args).output().expect("run git");
            assert!(
                out.status.success(),
                "git {args:?} failed:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let origin_path = origin.path().to_string_lossy().into_owned();
        run(clone.path(), &["clone", "--quiet", &origin_path, "work"]);
        let work = clone.path().join("work");
        for (key, value) in [
            ("user.name", "teammate"),
            ("user.email", "teammate@stak.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            run(&work, &["config", key, value]);
        }
        run(&work, &["checkout", "--quiet", branch]);
        fs::write(work.join(path), contents).expect("write file");
        run(&work, &["add", "--all"]);
        run(
            &work,
            &["commit", "--quiet", "-m", &format!("teammate: edit {path}")],
        );
        run(&work, &["push", "--quiet", "origin", branch]);
        run(&work, &["rev-parse", "HEAD"])
    }
}

impl Default for TestRepo {
    fn default() -> Self {
        Self::new()
    }
}
