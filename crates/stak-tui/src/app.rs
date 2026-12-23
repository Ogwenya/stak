use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use color_eyre::Result;
use ratatui::{
    Frame,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
};
use stak_core::{
    detect,
    git::{Git, Repo, RepoState, repo},
    github::{
        self, FinishOptions, FinishReport, PullRequest, RemoteRepo, auth,
        finish::{PullOutcome, PushOutcome},
        import, pr,
    },
    ops::{create, edit_base, land, remove, reorder, undo},
    recent::{self, RecentRepos},
    setup,
    stack::{BranchState, StackStore, status},
    sync::{Progress, SyncEngine, plan::sync_plan},
    update,
};

use crate::{
    action::Action,
    components::{
        Hit, Hits, Ui,
        commit::{self, CommitUi},
        edit_base::{self as edit_base_ui, EditBaseUi},
        help::{self, HelpUi},
        home::{
            no_repo::{self, NoRepoUi},
            no_stacks::{self, HomeOption, NoStacksUi},
            tilde,
        },
        message::{self, MessageUi, Tone},
        picker::{self, CloneUi, ImportUi, Load},
        prompt::{self, Input, PromptUi, Purpose},
        remove::{self as remove_ui, RemoveUi},
        reorder::{self as reorder_ui, ReorderUi},
        stack::{self as stack_ui, Focus, StackUi},
        status_bar::Toast,
        sync::{self as sync_ui, Stage, SyncFocus, SyncUi},
    },
    config::{KeyBindings, Mode, RECENT_FILE, Settings},
    model::{REMOTE, RepoData, save_stack},
    theme::Theme,
    tui::{self, Tui},
    worker::{self, Msg, Worker},
};

/// What the app runs with: settings, folders, and a git runner to copy.
pub struct Ctx {
    /// Copied with `at` for each repository, so its environment carries over.
    pub git: Git,
    pub theme: Theme,
    pub keys: KeyBindings,
    pub data_dir: PathBuf,
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
    pub settings: Settings,
    pub now: u64,
    /// Never start network jobs. For tests.
    pub offline: bool,
}

/// Whether we can talk to GitHub.
#[derive(Debug, Clone)]
pub enum Auth {
    Unknown,
    SignedIn(auth::Token, auth::TokenSource),
    SignedOut,
}

pub enum Screen {
    NoRepo(NoRepoUi),
    Repo(Box<RepoUi>),
}

/// An open repository.
pub struct RepoUi {
    pub git: Git,
    pub repo: Repo,
    pub data: RepoData,
    pub view: View,
    /// Open PRs, once loaded: they help detection.
    pub pulls: Option<Vec<PullRequest>>,
}

impl RepoUi {
    /// Open PRs on GitHub that go on top of a stack but aren't in it yet.
    pub fn new_prs(&self, stack_index: usize) -> Vec<(String, u64)> {
        let (Some(pulls), Some(remote), Some(stack)) = (
            &self.pulls,
            &self.data.remote,
            self.data.stacks.get(stack_index),
        ) else {
            return Vec::new();
        };
        let stacks: Vec<_> = self.data.stacks.iter().map(|s| s.stack.clone()).collect();
        import::on_top(&remote.slug, pulls, &stack.stack, &stacks)
    }
}

pub enum View {
    Home(NoStacksUi),
    Stack(StackUi),
    Sync(Box<SyncUi>),
    Reorder(Box<ReorderUi>),
}

pub enum Overlay {
    Help(HelpUi),
    Commit(CommitUi),
    EditBase(EditBaseUi),
    Remove(RemoveUi),
    Prompt(PromptUi),
    Clone(CloneUi),
    Import(ImportUi),
    Message(MessageUi),
}

/// Something only the terminal loop can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Open `path` in the editor, then come back.
    Edit {
        path: PathBuf,
        line: Option<usize>,
        after: AfterEdit,
    },
    Shell(PathBuf),
    OpenUrl(String),
    /// Install this release of stak over the running one.
    Update(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterEdit {
    /// Re-check the conflicted files.
    Conflicts,
    /// Read the commit message back.
    CommitMessage,
}

/// Where updating stak itself has got to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    Unchecked,
    Checking,
    /// This release is out; updating again installs it.
    Available(String),
    /// Installed, but this run is still the old one.
    Installed(String),
}

pub struct App {
    pub ctx: Ctx,
    pub screen: Screen,
    pub overlay: Option<Overlay>,
    pub toast: Option<Toast>,
    pub worker: Worker,
    pub auth: Auth,
    pub update: Update,
    /// The user fetched, so PRs that load next go into their stacks.
    pub add_new_prs: bool,
    pub quit: bool,
    pub hits: Hits,
}

impl App {
    pub fn new(ctx: Ctx) -> Self {
        let screen = Screen::NoRepo(NoRepoUi {
            path: ctx.cwd.clone(),
            shown: tilde(&ctx.cwd, ctx.home.as_deref()),
            reason: String::new(),
            recent: Vec::new(),
            recent_shown: Vec::new(),
            selected: 0,
            filter: None,
        });
        Self {
            ctx,
            screen,
            overlay: None,
            toast: None,
            worker: Worker::default(),
            auth: Auth::Unknown,
            update: Update::default(),
            add_new_prs: false,
            quit: false,
            hits: Hits::default(),
        }
    }

    /// Opens `path`: a repository's stacks, or the not-a-repo screen.
    pub fn start(&mut self, path: &Path) {
        self.check_sign_in();
        self.open(path);
    }

    fn recent(&self) -> RecentRepos {
        RecentRepos::new(self.ctx.data_dir.join(RECENT_FILE))
    }

    pub fn open(&mut self, path: &Path) {
        let git = self.ctx.git.at(path);
        match repo::discover(&git) {
            Ok(RepoState::Ready(repo)) => self.open_repo(repo),
            Ok(RepoState::NotARepo) => self.no_repo(path, "isn't a git repository"),
            Ok(RepoState::Bare { .. }) => {
                self.no_repo(path, "is a bare repository, with no files to work on")
            }
            Ok(RepoState::InsideGitDir { .. }) => self.no_repo(path, "is inside a .git folder"),
            Err(err) => {
                self.no_repo(path, "couldn't be opened");
                self.toast = Some(Toast::error(err.to_string()));
            }
        }
    }

    fn no_repo(&mut self, path: &Path, reason: &str) {
        let git = self.ctx.git.clone();
        let list = self.recent().list().unwrap_or_default();
        let recent: Vec<_> = list.iter().map(|r| recent::summarize(&git, r)).collect();
        let home = self.ctx.home.clone();
        self.screen = Screen::NoRepo(NoRepoUi {
            path: path.to_path_buf(),
            shown: tilde(path, home.as_deref()),
            reason: reason.to_owned(),
            recent_shown: recent
                .iter()
                .map(|r| tilde(&r.path, home.as_deref()))
                .collect(),
            recent,
            selected: 0,
            filter: None,
        });
    }

    fn open_repo(&mut self, repo: Repo) {
        let git = self.ctx.git.at(&repo.root);
        if let Err(err) = git.check_version() {
            self.toast = Some(Toast::error(err.to_string()));
        }
        let data = match RepoData::load(&git, &repo) {
            Ok(data) => data,
            Err(err) => {
                self.no_repo(&repo.root, "couldn't be read");
                self.toast = Some(Toast::error(err.to_string()));
                return;
            }
        };
        if let Err(err) = self.recent().touch(&repo.root, self.ctx.now) {
            tracing::warn!("could not update recent repositories: {err}");
        }
        let view = match SyncEngine::resume(&git) {
            Ok(Some(engine)) => {
                self.toast = Some(Toast::info("Picked up the sync where it stopped"));
                View::Sync(Box::new(SyncUi::new(engine)))
            }
            Ok(None) => Self::home_view(&git, &data, None),
            Err(err) => {
                self.toast = Some(Toast::error(err.to_string()));
                Self::home_view(&git, &data, None)
            }
        };
        self.screen = Screen::Repo(Box::new(RepoUi {
            git,
            repo,
            data,
            view,
            pulls: None,
        }));
        self.overlay = None;
        if let Some(r) = self.repo_mut() {
            if let View::Sync(sync) = &mut r.view {
                let root = r.data.root.clone();
                match sync.engine.as_mut().map(|e| e.continue_sync()) {
                    Some(Ok(progress)) => {
                        sync.apply(&progress);
                        sync.refresh_preview(&root);
                        if let Progress::ReadyToCommit(proposal) = progress {
                            let always = self.ctx.settings.always_default_message;
                            self.overlay = Some(Overlay::Commit(CommitUi::new(proposal, always)));
                        }
                    }
                    Some(Err(err)) => sync.fail(err.to_string()),
                    None => {}
                }
            }
        }
        self.load_prs();
    }

    fn home_view(git: &Git, data: &RepoData, pulls: Option<&[PullRequest]>) -> View {
        if data.stacks.is_empty() {
            View::Home(NoStacksUi {
                chains: Self::detect(git, data, pulls),
                selected: 0,
            })
        } else {
            let mut state = StackUi::default();
            // Start on the stack and branch that's checked out.
            if let Some(current) = data.current_branch() {
                for (i, s) in data.stacks.iter().enumerate() {
                    if let Some(pos) = s.stack.position(current) {
                        state.stack = i;
                        state.branch = pos;
                    }
                }
            }
            View::Stack(state)
        }
    }

    fn detect(
        git: &Git,
        data: &RepoData,
        pulls: Option<&[PullRequest]>,
    ) -> Vec<detect::DetectedChain> {
        let stacks: Vec<_> = data.stacks.iter().map(|s| s.stack.clone()).collect();
        detect::detect(git, &stacks, pulls.unwrap_or(&[]), REMOTE).unwrap_or_else(|err| {
            tracing::warn!("detection failed: {err}");
            Vec::new()
        })
    }

    pub fn repo(&self) -> Option<&RepoUi> {
        match &self.screen {
            Screen::Repo(r) => Some(r),
            Screen::NoRepo(_) => None,
        }
    }

    pub fn repo_mut(&mut self) -> Option<&mut RepoUi> {
        match &mut self.screen {
            Screen::Repo(r) => Some(r),
            Screen::NoRepo(_) => None,
        }
    }

    /// Reads the repository again after a change, and picks the right view.
    pub fn reload(&mut self) {
        let Some(r) = self.repo_mut() else {
            return;
        };
        if let Err(err) = r.data.reload(&r.git, &r.repo) {
            self.toast = Some(Toast::error(err.to_string()));
            return;
        }
        let empty = r.data.stacks.is_empty();
        match &mut r.view {
            View::Stack(state) if !empty => state.clamp(&r.data),
            View::Home(_) if !empty => r.view = View::Stack(StackUi::default()),
            View::Stack(_) | View::Home(_) if empty => {
                r.view = Self::home_view(&r.git, &r.data, r.pulls.as_deref());
            }
            View::Home(home) => {
                home.chains = Self::detect(&r.git, &r.data, r.pulls.as_deref());
            }
            _ => {}
        }
    }

    /// Back to the stack overview, on stack `name` if it still exists.
    fn show_stack(&mut self, name: Option<&str>) {
        let Some(r) = self.repo_mut() else {
            return;
        };
        let _ = r.data.reload(&r.git, &r.repo);
        let mut state = StackUi::default();
        if let Some(i) = name.and_then(|n| r.data.stack_index(n)) {
            state.stack = i;
        }
        state.clamp(&r.data);
        r.view = if r.data.stacks.is_empty() {
            Self::home_view(&r.git, &r.data, r.pulls.as_deref())
        } else {
            View::Stack(state)
        };
    }

    // ---- GitHub ----------------------------------------------------------

    fn check_sign_in(&mut self) {
        if self.ctx.offline {
            self.auth = Auth::SignedOut;
            return;
        }
        self.worker.spawn("checking GitHub sign-in", || {
            Msg::SignIn(auth::find_token(auth::DEFAULT_HOST).ok().flatten())
        });
    }

    fn token(&self) -> Option<auth::Token> {
        match &self.auth {
            Auth::SignedIn(token, _) => Some(token.clone()),
            _ => None,
        }
    }

    /// The repository on GitHub and a token, or a message saying what's missing.
    fn github_target(&self) -> Result<(RemoteRepo, auth::Token), String> {
        let r = self.repo().ok_or("open a repository first")?;
        let remote = r
            .data
            .remote
            .clone()
            .ok_or_else(|| format!("this repository has no {REMOTE} remote on GitHub"))?;
        match &self.auth {
            Auth::SignedIn(token, _) => Ok((remote, token.clone())),
            Auth::Unknown => Err("still checking GitHub sign-in; try again in a moment".to_owned()),
            Auth::SignedOut => {
                Err("not signed in to GitHub: run `gh auth login`, or set GITHUB_TOKEN".to_owned())
            }
        }
    }

    /// Loads PRs for every stack in the open repository.
    fn load_prs(&mut self) {
        if self.ctx.offline {
            return;
        }
        let Ok((remote, token)) = self.github_target() else {
            return;
        };
        let Some(r) = self.repo() else {
            return;
        };
        let root = r.data.root.clone();
        let stacks: Vec<_> = r.data.stacks.iter().map(|s| s.stack.clone()).collect();
        self.worker.spawn("loading PRs", move || {
            let forge = worker::github(token, &remote.host);
            let pulls = match github::Forge::open_pulls(&forge, &remote.slug) {
                Ok(pulls) => pulls,
                Err(err) => {
                    return Msg::PrsFailed {
                        root,
                        error: err.to_string(),
                    };
                }
            };
            let mut prs = Vec::new();
            for stack in &stacks {
                match pr::for_stack(&forge, &remote.slug, stack) {
                    Ok(found) => prs.push((stack.name.clone(), found)),
                    Err(err) => {
                        return Msg::PrsFailed {
                            root,
                            error: err.to_string(),
                        };
                    }
                }
            }
            Msg::Prs { root, prs, pulls }
        });
    }

    /// Takes in finished background work.
    pub fn tick(&mut self) {
        self.ctx.now = recent::now().max(self.ctx.now);
        while let Some(msg) = self.worker.try_recv() {
            self.on_msg(msg);
        }
    }

    fn is_current(&self, root: &Path) -> bool {
        self.repo().is_some_and(|r| r.data.root == root)
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::SignIn(found) => {
                self.auth = match found {
                    Some((token, source)) => Auth::SignedIn(token, source),
                    None => Auth::SignedOut,
                };
                self.load_prs();
                if let Some(Overlay::Clone(clone)) = &self.overlay {
                    if clone.repos == Load::Loading {
                        self.load_user_repos();
                    }
                }
            }
            Msg::Fetched { root, result } => {
                if !self.is_current(&root) {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.toast = Some(Toast::ok(format!("Fetched from {REMOTE}")));
                        self.reload();
                        self.add_new_prs = true;
                        self.load_prs();
                    }
                    Err(err) => self.toast = Some(Toast::error(err)),
                }
            }
            Msg::Prs { root, prs, pulls } => {
                if !self.is_current(&root) {
                    return;
                }
                let Some(r) = self.repo_mut() else {
                    return;
                };
                for (name, found) in prs {
                    if let Some(stack) = r.data.stacks.iter_mut().find(|s| s.stack.name == name) {
                        stack.prs = found;
                    }
                }
                r.pulls = Some(pulls);
                if let View::Home(home) = &mut r.view {
                    home.chains = Self::detect(&r.git, &r.data, r.pulls.as_deref());
                }
                let add = std::mem::take(&mut self.add_new_prs);
                if !(add && self.add_fetched_prs()) {
                    self.offer_new_prs();
                }
            }
            Msg::PrsFailed { root, error } => {
                self.add_new_prs = false;
                if self.is_current(&root) {
                    self.toast = Some(Toast::warn(format!("Couldn't load PRs: {error}")));
                }
            }
            Msg::Finished {
                root,
                stack,
                result,
            } => {
                if !self.is_current(&root) {
                    return;
                }
                let Some(r) = self.repo() else {
                    return;
                };
                let saved = save_stack(&r.repo, &stack);
                let store = StackStore::for_repo(&r.repo);
                if let Err(err) = saved {
                    self.toast = Some(Toast::error(err.to_string()));
                }
                match result {
                    Ok(report) => {
                        // The pushed edit can't be undone without a force-push.
                        let _ = undo::forget(&store, &stack.name);
                        self.overlay = Some(Overlay::Message(finish_message(&stack.name, &report)));
                    }
                    Err(err) => {
                        self.overlay = Some(Overlay::Message(MessageUi::new(
                            "Nothing was pushed",
                            Tone::Bad,
                            vec![(Tone::Bad, err)],
                        )));
                    }
                }
                self.reload();
                self.load_prs();
            }
            Msg::Cloned(result) => match result {
                Ok(path) => {
                    self.overlay = None;
                    self.open(&path);
                    self.toast = Some(Toast::ok(format!("Cloned into {}", path.display())));
                }
                Err(err) => self.toast = Some(Toast::error(err)),
            },
            Msg::UserRepos(result) => {
                if let Some(Overlay::Clone(clone)) = &mut self.overlay {
                    clone.repos = match result {
                        Ok(repos) => Load::Ready(repos),
                        Err(err) => Load::Failed(format!("Couldn't list your repositories: {err}")),
                    };
                    clone.selected = 0;
                }
            }
            Msg::ImportChains { root, result } => {
                if !self.is_current(&root) {
                    return;
                }
                if let Some(Overlay::Import(import)) = &mut self.overlay {
                    import.chains = match result {
                        Ok(chains) => Load::Ready(chains),
                        Err(err) => Load::Failed(err),
                    };
                }
            }
            Msg::Adopted { root, result } => {
                if !self.is_current(&root) {
                    return;
                }
                match result {
                    Ok(stack) => {
                        self.overlay = None;
                        self.show_stack(Some(&stack.name));
                        self.toast = Some(Toast::ok(format!("Imported {}", stack.name)));
                        self.load_prs();
                    }
                    Err(err) => self.toast = Some(Toast::error(err)),
                }
            }
            Msg::Extended { root, result } => {
                if !self.is_current(&root) {
                    return;
                }
                // Some may have gone in before one failed.
                self.reload();
                self.toast = Some(match result {
                    Ok(added) => Toast::ok(match added.as_slice() {
                        [(stack, branch, number)] => {
                            format!("Added PR #{number} ({branch}) to {stack}")
                        }
                        many => format!("Added {} PRs from GitHub", many.len()),
                    }),
                    Err(err) => Toast::error(err),
                });
                self.load_prs();
            }
            Msg::PrClosed(result) => match result {
                Ok(n) => {
                    self.toast = Some(Toast::ok(format!("Closed PR #{n}")));
                    self.load_prs();
                }
                Err(err) => {
                    self.toast = Some(Toast::error(format!("Couldn't close the PR: {err}")))
                }
            },
            Msg::UpdateChecked(result) => {
                self.update = Update::Unchecked;
                self.toast = Some(match result {
                    Ok(Some(tag)) => {
                        let key = self.ctx.keys.key_for(self.mode(), Action::Update);
                        let toast = Toast::info(format!(
                            "stak {tag} is out (you have {}). Press {} again to update",
                            update::VERSION,
                            key.as_deref().unwrap_or("u"),
                        ));
                        self.update = Update::Available(tag);
                        toast
                    }
                    Ok(None) => {
                        Toast::ok(format!("stak {} is the latest version", update::VERSION))
                    }
                    Err(err) => Toast::error(format!("Couldn't check for updates: {err}")),
                });
            }
        }
    }

    fn load_user_repos(&mut self) {
        if self.ctx.offline {
            return;
        }
        match self.token() {
            Some(token) => self.worker.spawn("listing your repositories", move || {
                let forge = worker::github(token, auth::DEFAULT_HOST);
                Msg::UserRepos(github::Forge::user_repos(&forge).map_err(|e| e.to_string()))
            }),
            None => {
                if let (Auth::SignedOut, Some(Overlay::Clone(clone))) =
                    (&self.auth, &mut self.overlay)
                {
                    clone.repos = Load::Failed(
                        "Not signed in, so your repositories can't be listed. Type owner/name or a URL."
                            .to_owned(),
                    );
                }
            }
        }
    }

    // ---- Input -----------------------------------------------------------

    /// The key bindings that apply right now.
    pub fn mode(&self) -> Mode {
        match &self.overlay {
            Some(Overlay::Help(_) | Overlay::Message(_)) => return Mode::Message,
            Some(Overlay::Commit(_)) => return Mode::Commit,
            Some(Overlay::EditBase(_)) => return Mode::EditBase,
            Some(Overlay::Remove(_)) => return Mode::Remove,
            Some(Overlay::Prompt(_) | Overlay::Clone(_) | Overlay::Import(_)) => {
                return Mode::Picker;
            }
            None => {}
        }
        match &self.screen {
            Screen::NoRepo(_) => Mode::NoRepo,
            Screen::Repo(r) => match r.view {
                View::Home(_) => Mode::NoStacks,
                View::Stack(_) => Mode::Stack,
                View::Sync(_) => Mode::Sync,
                View::Reorder(_) => Mode::Reorder,
            },
        }
    }

    pub fn handle_event(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::Key(key) => self.handle_key(key),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            Event::Paste(text) => {
                self.paste(&text);
                None
            }
            _ => None,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Effect> {
        self.toast = None;
        // Text entry gets keys first.
        if let Some(effect) = self.text_key(key) {
            return effect;
        }
        let mode = self.mode();
        match self.ctx.keys.action(mode, key) {
            Some(action) => self.update(action),
            None => {
                // In the commit prompt, typing starts editing the message.
                if let Some(Overlay::Commit(c)) = &mut self.overlay {
                    if matches!(
                        key.code,
                        KeyCode::Char(_)
                            | KeyCode::Up
                            | KeyCode::Down
                            | KeyCode::Left
                            | KeyCode::Right
                    ) {
                        c.editing = true;
                        c.message.key(key);
                    }
                }
                None
            }
        }
    }

    /// Keys for whatever has a text cursor. `Some` when the key was used.
    fn text_key(&mut self, key: KeyEvent) -> Option<Option<Effect>> {
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c {
            return None;
        }
        match &mut self.overlay {
            Some(Overlay::Prompt(p)) => {
                match key.code {
                    KeyCode::Esc => self.overlay = None,
                    KeyCode::Enter => return Some(self.submit_prompt()),
                    KeyCode::Tab if p.completes_paths() => {
                        let done = setup::complete_path(
                            &p.input.text,
                            &self.ctx.cwd,
                            self.ctx.home.as_deref(),
                        );
                        match done.as_slice() {
                            [] => p.completions.clear(),
                            [one] => {
                                p.input.set(one);
                                p.completions.clear();
                            }
                            many => {
                                let common = common_prefix(many);
                                if common.chars().count() > p.input.text.chars().count() {
                                    p.input.set(&common);
                                }
                                p.completions = many.to_vec();
                            }
                        }
                    }
                    _ => {
                        p.input.key(key);
                        p.error = None;
                    }
                }
                Some(None)
            }
            Some(Overlay::Clone(c)) => {
                let before = c.input.text.clone();
                if !matches!(
                    key.code,
                    KeyCode::Up | KeyCode::Down | KeyCode::Enter | KeyCode::Esc
                ) && c.input.key(key)
                {
                    if c.input.text != before {
                        c.selected = 0;
                    }
                    return Some(None);
                }
                None
            }
            Some(Overlay::Commit(c)) if c.editing => {
                c.edit_key(key);
                Some(None)
            }
            Some(_) => None,
            None => {
                if let Screen::NoRepo(home) = &mut self.screen {
                    if let Some(filter) = &mut home.filter {
                        match key.code {
                            KeyCode::Esc => {
                                home.filter = None;
                                home.selected = 0;
                            }
                            KeyCode::Up | KeyCode::Down | KeyCode::Enter => return None,
                            _ => {
                                filter.key(key);
                                home.selected = 0;
                            }
                        }
                        return Some(None);
                    }
                }
                None
            }
        }
    }

    fn paste(&mut self, text: &str) {
        match &mut self.overlay {
            Some(Overlay::Prompt(p)) => p.input.insert(text),
            Some(Overlay::Clone(c)) => c.input.insert(text),
            Some(Overlay::Commit(c)) => {
                c.editing = true;
                c.message.insert(text);
            }
            _ => {
                if let Screen::NoRepo(NoRepoUi {
                    filter: Some(f), ..
                }) = &mut self.screen
                {
                    f.insert(text);
                }
            }
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<Effect> {
        match mouse.kind {
            MouseEventKind::ScrollUp => self.update(Action::Up),
            MouseEventKind::ScrollDown => self.update(Action::Down),
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self.hits.at(mouse.column, mouse.row)?;
                self.click(hit)
            }
            _ => None,
        }
    }

    fn click(&mut self, hit: Hit) -> Option<Effect> {
        match hit {
            Hit::Button(action) => return self.update(action),
            Hit::Sidebar(i) => {
                if let Some(View::Stack(s)) = self.repo_mut().map(|r| &mut r.view) {
                    s.stack = i;
                    s.branch = 0;
                    s.focus = Focus::Sidebar;
                }
            }
            Hit::Branch(i) => {
                if let Some(View::Stack(s)) = self.repo_mut().map(|r| &mut r.view) {
                    s.branch = i;
                    s.focus = Focus::Table;
                }
            }
            Hit::File(i) => {
                if let Some(r) = self.repo_mut() {
                    let root = r.data.root.clone();
                    if let View::Sync(sync) = &mut r.view {
                        sync.file = i;
                        sync.focus = SyncFocus::Files;
                        sync.refresh_preview(&root);
                    }
                }
            }
            Hit::Row(i) => match &mut self.overlay {
                Some(Overlay::Clone(c)) => c.selected = i,
                Some(Overlay::Import(m)) => m.selected = i,
                Some(Overlay::EditBase(e)) => {
                    e.selected = i;
                    if let Some(git) = self.repo().map(|r| r.git.clone()) {
                        if let Some(Overlay::EditBase(e)) = &mut self.overlay {
                            e.refresh(&git);
                        }
                    }
                }
                _ => match &mut self.screen {
                    Screen::NoRepo(home) => home.selected = i,
                    Screen::Repo(r) => match &mut r.view {
                        View::Home(home) => home.selected = i,
                        View::Reorder(re) => re.selected = i,
                        _ => {}
                    },
                },
            },
        }
        None
    }

    // ---- Actions ---------------------------------------------------------

    pub fn update(&mut self, action: Action) -> Option<Effect> {
        if action == Action::Quit {
            self.quit = true;
            return None;
        }
        if self.overlay.is_some() {
            return self.update_overlay(action);
        }
        if action == Action::Help {
            self.overlay = Some(Overlay::Help(HelpUi {
                mode: self.mode(),
                scroll: 0,
            }));
            return None;
        }
        if action == Action::Update {
            return self.update_stak();
        }
        match &self.screen {
            Screen::NoRepo(_) => self.update_no_repo(action),
            Screen::Repo(r) => match r.view {
                View::Home(_) => self.update_home(action),
                View::Stack(_) => self.update_stack(action),
                View::Sync(_) => self.update_sync(action),
                View::Reorder(_) => self.update_reorder(action),
            },
        }
    }

    /// The first press looks for a newer stak and the second installs it.
    fn update_stak(&mut self) -> Option<Effect> {
        match &self.update {
            Update::Unchecked => {
                if self.ctx.offline {
                    return None;
                }
                self.update = Update::Checking;
                self.worker.spawn("checking for updates", || {
                    Msg::UpdateChecked(update::check().map_err(|e| e.to_string()))
                });
            }
            Update::Checking => {}
            Update::Available(tag) => return Some(Effect::Update(tag.clone())),
            Update::Installed(tag) => self.toast = Some(installed_toast(tag)),
        }
        None
    }

    /// After the installer ran: says how it went.
    pub fn after_update(&mut self, tag: String, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.toast = Some(installed_toast(&tag));
                self.update = Update::Installed(tag);
            }
            Err(err) => {
                self.overlay = Some(Overlay::Message(MessageUi::new(
                    "stak was not updated",
                    Tone::Bad,
                    err.lines().map(|l| (Tone::Bad, l.to_owned())).collect(),
                )));
            }
        }
    }

    fn update_overlay(&mut self, action: Action) -> Option<Effect> {
        let git = self.repo().map(|r| r.git.clone());
        match self.overlay.as_mut()? {
            Overlay::Help(h) => match action {
                Action::Up => h.scroll = h.scroll.saturating_sub(1),
                Action::Down => h.scroll += 1,
                Action::Back | Action::Help => self.overlay = None,
                _ => {}
            },
            Overlay::Message(m) => match action {
                Action::Up => m.scroll = m.scroll.saturating_sub(1),
                Action::Down => m.scroll += 1,
                Action::Back | Action::Select => self.overlay = None,
                _ => {}
            },
            Overlay::Commit(c) => match action {
                Action::Select => return self.commit_merge(),
                Action::OpenEditor => return self.edit_commit_message(),
                Action::ToggleOption => {
                    c.always_default = !c.always_default;
                    self.ctx.settings.always_default_message = c.always_default;
                    if let Err(err) = self.ctx.settings.save(&self.ctx.data_dir) {
                        self.toast =
                            Some(Toast::error(format!("Couldn't save the setting: {err}")));
                    }
                }
                Action::Back => self.overlay = None,
                _ => {}
            },
            Overlay::EditBase(e) => match action {
                Action::Up => {
                    e.selected = e.selected.saturating_sub(1);
                    e.refresh(git.as_ref()?);
                }
                Action::Down => {
                    e.selected = (e.selected + 1).min(e.candidates.len().saturating_sub(1));
                    e.refresh(git.as_ref()?);
                }
                Action::Select => {
                    let Some(Ok(preview)) = e.preview.clone() else {
                        return None;
                    };
                    let name = e.stack.name.clone();
                    let base = preview.edit.after.base.clone();
                    self.overlay = None;
                    let result = edit_base::apply(git.as_ref()?, preview);
                    self.after_edit(result, &name, &format!("{name} now builds on {base}"));
                }
                Action::Back => self.overlay = None,
                _ => {}
            },
            Overlay::Remove(rm) => match action {
                Action::ToggleDelete => rm.options.delete_branch = !rm.options.delete_branch,
                Action::ToggleRevert => rm.toggle_revert(),
                Action::ToggleClosePr => rm.toggle_close(),
                Action::Select => {
                    let RemoveUi {
                        stack,
                        preview,
                        options,
                        close_pr,
                        ..
                    } = rm.clone();
                    self.overlay = None;
                    let pr = preview.pr.filter(|_| close_pr);
                    let branch = preview.branch.clone();
                    let result = remove::apply(git.as_ref()?, preview, options);
                    let ok = result.is_ok();
                    self.after_edit(result, &stack, &format!("Removed {branch} from {stack}"));
                    if let (true, Some(number)) = (ok, pr) {
                        self.close_pr(number);
                    }
                }
                Action::Back => self.overlay = None,
                _ => {}
            },
            Overlay::Clone(c) => match action {
                Action::Up => c.selected = c.selected.saturating_sub(1),
                Action::Down => {
                    c.selected = (c.selected + 1).min(c.matches().len().saturating_sub(1))
                }
                Action::Select => {
                    let source = c.choice()?;
                    self.clone_repo(source);
                }
                Action::Back => self.overlay = None,
                _ => {}
            },
            Overlay::Import(m) => match action {
                Action::Up => m.selected = m.selected.saturating_sub(1),
                Action::Down => m.selected += 1,
                Action::Select => {
                    let Load::Ready(chains) = &m.chains else {
                        return None;
                    };
                    let chain = chains
                        .get(m.selected.min(chains.len().saturating_sub(1)))
                        .cloned()?;
                    self.adopt_import(chain);
                }
                Action::Back => self.overlay = None,
                _ => {}
            },
            Overlay::Prompt(_) => {}
        }
        None
    }

    fn update_no_repo(&mut self, action: Action) -> Option<Effect> {
        let Screen::NoRepo(home) = &mut self.screen else {
            return None;
        };
        match action {
            Action::Up => home.selected = home.selected.saturating_sub(1),
            Action::Down => {
                home.selected = (home.selected + 1).min(home.visible().len().saturating_sub(1))
            }
            Action::Select => {
                let repo = home.selected_repo()?;
                if !repo.available {
                    self.toast = Some(Toast::warn(format!(
                        "{} isn't there any more",
                        repo.path.display()
                    )));
                    return None;
                }
                let path = repo.path.clone();
                self.open(&path);
            }
            Action::Filter => home.filter = Some(Input::default()),
            Action::Back => home.filter = None,
            Action::GitInit => {
                let path = home.path.clone();
                match setup::init(&self.ctx.git.at(&path), &path) {
                    Ok(_) => {
                        self.open(&path);
                        self.toast = Some(Toast::ok("Made a new git repository"));
                    }
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::Clone => {
                let into = home.shown.clone();
                let repos = match self.auth {
                    Auth::SignedOut => Load::Failed(
                        "Not signed in, so your repositories can't be listed. Type owner/name or a URL.".to_owned(),
                    ),
                    _ => Load::Loading,
                };
                self.overlay = Some(Overlay::Clone(CloneUi::new(into, repos)));
                self.load_user_repos();
            }
            Action::OpenPath => {
                self.overlay = Some(Overlay::Prompt(PromptUi::new(
                    Purpose::OpenPath,
                    "Open a repository",
                    "Folder to open:",
                    "",
                )));
            }
            _ => {}
        }
        None
    }

    fn update_home(&mut self, action: Action) -> Option<Effect> {
        let r = self.repo_mut()?;
        let View::Home(home) = &mut r.view else {
            return None;
        };
        match action {
            Action::Up => home.selected = home.selected.saturating_sub(1),
            Action::Down => home.selected = (home.selected + 1).min(home.options().len() - 1),
            Action::Detect => {
                home.chains = Self::detect(&r.git, &r.data, r.pulls.as_deref());
                home.select_detect();
                let found = home.chains.len();
                self.toast = Some(if found == 0 {
                    Toast::info("No branch chains found")
                } else {
                    Toast::ok(format!(
                        "Found {}",
                        crate::components::plural(found, "chain", "chains")
                    ))
                });
            }
            Action::Select => match home.option() {
                HomeOption::Adopt(i) => {
                    let chain = home.chains[i].clone();
                    let names: Vec<String> =
                        r.data.stacks.iter().map(|s| s.stack.name.clone()).collect();
                    let name = unique_name(&chain.suggested_name, &names);
                    match detect::adopt(&r.git, &chain, &name) {
                        Ok(stack) => {
                            self.show_stack(Some(&stack.name));
                            self.toast =
                                Some(Toast::ok(format!("Adopted {} as a stack", stack.name)));
                            self.load_prs();
                        }
                        Err(err) => self.toast = Some(Toast::error(err.to_string())),
                    }
                }
                HomeOption::Detect => return self.update_home(Action::Detect),
                HomeOption::New => return self.update_home(Action::NewStack),
                HomeOption::Import => return self.update_home(Action::Import),
                HomeOption::Help => return self.update(Action::Help),
            },
            Action::NewStack => match create::from_current(&r.git, None, REMOTE) {
                Ok(stack) => {
                    self.show_stack(Some(&stack.name));
                    self.toast = Some(Toast::ok(format!("Started {}", stack.name)));
                }
                Err(err) => self.toast = Some(Toast::error(err.to_string())),
            },
            Action::Import => self.start_import(),
            Action::Fetch => self.fetch(),
            Action::Terminal => return Some(Effect::Shell(r.data.root.clone())),
            _ => {}
        }
        None
    }

    fn selected_stack(&self) -> Option<(usize, usize)> {
        match &self.repo()?.view {
            View::Stack(s) => Some((s.stack, s.branch)),
            _ => None,
        }
    }

    fn update_stack(&mut self, action: Action) -> Option<Effect> {
        let (si, bi) = self.selected_stack()?;
        let r = self.repo_mut()?;
        let git = r.git.clone();
        let stack = r.data.stacks.get(si)?.clone();
        let branch = stack.stack.branches.get(bi).map(|b| b.name.clone());
        let View::Stack(state) = &mut r.view else {
            return None;
        };
        match action {
            Action::Up | Action::Down => {
                let up = action == Action::Up;
                match state.focus {
                    // Up the screen is up the stack.
                    Focus::Table => {
                        state.branch = if up {
                            (state.branch + 1).min(stack.stack.len().saturating_sub(1))
                        } else {
                            state.branch.saturating_sub(1)
                        };
                    }
                    Focus::Sidebar => {
                        state.stack = if up {
                            state.stack.saturating_sub(1)
                        } else {
                            (state.stack + 1).min(r.data.stacks.len() - 1)
                        };
                        state.branch = 0;
                    }
                }
            }
            Action::NextPane => {
                state.focus = match state.focus {
                    Focus::Table => Focus::Sidebar,
                    Focus::Sidebar => Focus::Table,
                };
            }
            Action::PrevStack => {
                state.stack = state
                    .stack
                    .checked_sub(1)
                    .unwrap_or(r.data.stacks.len() - 1);
                state.branch = 0;
            }
            Action::NextStack => {
                state.stack = (state.stack + 1) % r.data.stacks.len();
                state.branch = 0;
            }
            Action::Select => {
                if state.focus == Focus::Sidebar {
                    state.focus = Focus::Table;
                    return None;
                }
                let branch = branch?;
                match stack.prs.get(&branch) {
                    Some(pr) => return Some(Effect::OpenUrl(pr.pull.url.clone())),
                    None => {
                        let push = self
                            .ctx
                            .keys
                            .key_for(Mode::Stack, Action::Push)
                            .unwrap_or_default();
                        self.toast = Some(Toast::info(format!(
                            "{branch} has no PR yet. Press {push} to push and open one."
                        )));
                    }
                }
            }
            Action::Sync => {
                let Ok(status) = &stack.status else {
                    self.toast = Some(Toast::error("can't read the stack's status"));
                    return None;
                };
                let plan = sync_plan(&stack.stack, status);
                if plan.is_empty() {
                    self.toast = Some(Toast::ok(format!(
                        "{} is already in sync",
                        stack.stack.name
                    )));
                    return None;
                }
                match SyncEngine::start(&git, plan) {
                    Ok(engine) => self.run_sync(engine),
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::EditBase => {
                let branches = r.data.branches.clone();
                self.overlay = Some(Overlay::EditBase(EditBaseUi::new(
                    &git,
                    stack.stack.clone(),
                    &branches,
                )));
            }
            Action::Reorder => {
                if stack.stack.len() < 2 {
                    self.toast = Some(Toast::info(
                        "There's only one branch, so nothing to reorder",
                    ));
                    return None;
                }
                r.view = View::Reorder(Box::new(ReorderUi::new(&git, stack.stack.clone(), bi)));
            }
            Action::Remove => {
                let branch = branch?;
                match remove::prepare(&git, &stack.stack, &branch) {
                    Ok(preview) => {
                        let parent = stack.stack.parent_of(bi).to_owned();
                        self.overlay = Some(Overlay::Remove(RemoveUi::new(
                            stack.stack.name.clone(),
                            parent,
                            preview,
                        )));
                    }
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::Push => self.push(si),
            Action::Fetch => self.fetch(),
            Action::CheckOut => {
                let branch = branch?;
                match git.run(["switch", "--quiet", branch.as_str()]) {
                    Ok(_) => {
                        self.toast = Some(Toast::ok(format!("Checked out {branch}")));
                        self.reload();
                    }
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::Terminal => return Some(Effect::Shell(r.data.root.clone())),
            Action::NewStack => {
                let suggestion = r
                    .data
                    .current_branch()
                    .map(|b| detect::suggest_name(&[b.to_owned()]))
                    .unwrap_or_default();
                self.overlay = Some(Overlay::Prompt(PromptUi::new(
                    Purpose::NewStack,
                    "New stack",
                    "Starts with the current branch. Name:",
                    &suggestion,
                )));
            }
            Action::AddBranch => {
                let title = format!("Add a branch to {}", stack.stack.name);
                self.overlay = Some(Overlay::Prompt(PromptUi::new(
                    Purpose::AddBranch,
                    &title,
                    "New branch on top, or an existing branch to put there:",
                    "",
                )));
            }
            Action::Undo => {
                let store = StackStore::for_repo(&r.repo);
                match undo::record(&store, &stack.stack.name) {
                    Ok(Some(_)) => match undo::undo(&git, &stack.stack.name) {
                        Ok(()) => {
                            self.toast = Some(Toast::ok("Undid the last edit"));
                            self.show_stack(Some(&stack.stack.name));
                        }
                        Err(err) => self.toast = Some(Toast::error(err.to_string())),
                    },
                    Ok(None) => self.toast = Some(Toast::info("Nothing to undo")),
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::Import => {
                let new = r.new_prs(si);
                if new.is_empty() {
                    self.start_import();
                } else if self.worker.is_busy() {
                    self.toast = Some(Toast::info("Still working; try again in a moment"));
                } else {
                    self.add_prs(vec![(si, new)]);
                }
            }
            Action::Land => {
                if stack.bottom_merged().is_none() {
                    self.toast = Some(Toast::info("The bottom PR isn't merged on GitHub yet"));
                    return None;
                }
                match land::prepare(&git, &stack.stack, REMOTE) {
                    Ok(preview) => {
                        let landed = preview.landed.clone();
                        let result = land::apply(&git, preview);
                        self.after_edit(result, &stack.stack.name, &format!("Landed {landed}"));
                    }
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            Action::FixMissing => {
                let status = stack.status()?;
                let missing = status.branches.iter().find_map(|b| match &b.state {
                    BranchState::Missing { fix } => Some((b.name.clone(), fix.clone())),
                    _ => None,
                });
                let Some((name, fix)) = missing else {
                    self.toast = Some(Toast::info("No branch is missing"));
                    return None;
                };
                let mut fixed = stack.stack.clone();
                let result = status::apply_fix(&git, &mut fixed, &name, &fix)
                    .and_then(|()| save_stack(&r.repo, &fixed));
                match result {
                    Ok(()) => {
                        self.toast = Some(Toast::ok(format!("Fixed {name}")));
                        self.reload();
                    }
                    Err(err) => self.toast = Some(Toast::error(err.to_string())),
                }
            }
            _ => {}
        }
        None
    }

    /// After an edit: run its merges, or say it's done.
    fn after_edit(
        &mut self,
        result: stak_core::Result<Option<SyncEngine>>,
        stack: &str,
        done: &str,
    ) {
        match result {
            Ok(Some(engine)) => self.run_sync(engine),
            Ok(None) => {
                self.show_stack(Some(stack));
                self.toast = Some(Toast::ok(done));
            }
            Err(err) => {
                self.show_stack(Some(stack));
                self.toast = Some(Toast::error(err.to_string()));
            }
        }
    }

    fn update_reorder(&mut self, action: Action) -> Option<Effect> {
        let r = self.repo_mut()?;
        let git = r.git.clone();
        let View::Reorder(re) = &mut r.view else {
            return None;
        };
        match action {
            Action::Up => re.selected = (re.selected + 1).min(re.order.len() - 1),
            Action::Down => re.selected = re.selected.saturating_sub(1),
            Action::MoveUp => re.shift(&git, true),
            Action::MoveDown => re.shift(&git, false),
            Action::ResetOrder => re.reset(&git),
            Action::Select => {
                let name = re.stack.name.clone();
                let preview = match &re.preview {
                    Ok(p) if re.changed() && !p.reparented.is_empty() => p.clone(),
                    Ok(_) => {
                        self.toast = Some(Toast::info("Move a branch first"));
                        return None;
                    }
                    Err(err) => {
                        self.toast = Some(Toast::error(err.clone()));
                        return None;
                    }
                };
                let result = reorder::apply(&git, preview);
                self.after_edit(result, &name, &format!("Reordered {name}"));
            }
            Action::Back => {
                let name = re.stack.name.clone();
                self.show_stack(Some(&name));
            }
            _ => {}
        }
        None
    }

    // ---- Sync ------------------------------------------------------------

    fn run_sync(&mut self, engine: SyncEngine) {
        let Some(r) = self.repo_mut() else {
            return;
        };
        let root = r.data.root.clone();
        let mut sync = SyncUi::new(engine);
        let result = sync.engine.as_mut().map(SyncEngine::run);
        r.view = View::Sync(Box::new(sync));
        if let Some(result) = result {
            self.on_progress(result, &root);
        }
    }

    fn on_progress(&mut self, result: stak_core::Result<Progress>, root: &Path) {
        let always = self.ctx.settings.always_default_message;
        let Some(View::Sync(sync)) = self.repo_mut().map(|r| &mut r.view) else {
            return;
        };
        match result {
            Ok(Progress::ReadyToCommit(proposal)) if always => {
                sync.apply(&Progress::ReadyToCommit(proposal));
                let next = sync.engine.as_mut().map(|e| e.commit(None));
                if let Some(next) = next {
                    self.on_progress(next, root);
                }
            }
            Ok(progress) => {
                sync.apply(&progress);
                sync.refresh_preview(root);
                if let Progress::ReadyToCommit(proposal) = progress {
                    self.overlay = Some(Overlay::Commit(CommitUi::new(proposal, always)));
                }
                if let Some(View::Sync(sync)) = self.repo().map(|r| &r.view) {
                    if sync.stage == Stage::Done {
                        let _ = self.repo_mut().map(|r| r.data.reload(&r.git, &r.repo));
                    }
                }
            }
            Err(err) => sync.fail(err.to_string()),
        }
    }

    fn update_sync(&mut self, action: Action) -> Option<Effect> {
        let r = self.repo_mut()?;
        let root = r.data.root.clone();
        let View::Sync(sync) = &mut r.view else {
            return None;
        };
        match action {
            Action::Up | Action::Down => {
                let up = action == Action::Up;
                match sync.focus {
                    SyncFocus::Files => {
                        sync.file = if up {
                            sync.file.saturating_sub(1)
                        } else {
                            (sync.file + 1).min(sync.files.len().saturating_sub(1))
                        };
                        sync.refresh_preview(&root);
                    }
                    SyncFocus::Output => {
                        sync.scroll = if up {
                            (sync.scroll + 1).min(sync.log.len().saturating_sub(1))
                        } else {
                            sync.scroll.saturating_sub(1)
                        };
                    }
                }
            }
            Action::NextPane => {
                sync.focus = match sync.focus {
                    SyncFocus::Files => SyncFocus::Output,
                    SyncFocus::Output => SyncFocus::Files,
                };
            }
            Action::OpenEditor => {
                let file = sync.files.get(sync.file)?;
                return Some(Effect::Edit {
                    path: root.join(&file.path),
                    line: sync.conflict_line(),
                    after: AfterEdit::Conflicts,
                });
            }
            Action::CheckAgain => {
                let engine = sync.engine.as_ref()?;
                sync.files = engine.check_again();
                sync.refresh_preview(&root);
                let left = sync.files.len() - sync.resolved();
                self.toast = Some(if left == 0 {
                    Toast::ok("No conflict markers left")
                } else {
                    Toast::warn(format!(
                        "{} still {} conflict markers",
                        crate::components::plural(left, "file", "files"),
                        if left == 1 { "has" } else { "have" }
                    ))
                });
            }
            Action::Select => {
                if sync.is_finished() {
                    let name = sync.stack.clone();
                    self.show_stack(Some(&name));
                    return None;
                }
                if sync.stage == Stage::Conflicts && sync.resolved() < sync.files.len() {
                    // Maybe they were fixed outside: look again first.
                    if let Some(engine) = &sync.engine {
                        sync.files = engine.check_again();
                    }
                    if sync.resolved() < sync.files.len() {
                        sync.refresh_preview(&root);
                        self.toast = Some(Toast::warn("Resolve every file first"));
                        return None;
                    }
                }
                let result = sync.engine.as_mut()?.continue_sync();
                self.on_progress(result, &root);
            }
            Action::Abort => {
                if sync.is_finished() {
                    return None;
                }
                let engine = sync.engine.take()?;
                let failed = match engine.abort() {
                    Ok(()) => {
                        sync.drain();
                        sync.stage = Stage::Aborted;
                        let _ = r.data.reload(&r.git, &r.repo);
                        None
                    }
                    Err(err) => {
                        // The engine is gone; pick the saved sync back up.
                        if let Ok(Some(engine)) = SyncEngine::resume(&r.git) {
                            **sync = SyncUi::new(engine);
                            sync.stage = Stage::Failed(err.to_string());
                        }
                        Some(err.to_string())
                    }
                };
                if let Some(err) = failed {
                    self.toast = Some(Toast::error(err));
                }
            }
            Action::Push => {
                if sync.stage == Stage::Done {
                    let name = sync.stack.clone();
                    self.show_stack(Some(&name));
                    if let Some(i) = self.repo().and_then(|r| r.data.stack_index(&name)) {
                        self.push(i);
                    }
                }
            }
            Action::Back => {
                if sync.is_finished() {
                    let name = sync.stack.clone();
                    self.show_stack(Some(&name));
                } else {
                    let abort = self
                        .ctx
                        .keys
                        .key_for(Mode::Sync, Action::Abort)
                        .unwrap_or_default();
                    self.toast = Some(Toast::info(format!(
                        "The sync is paused. Press {abort} to abort it, or quit and pick it up later."
                    )));
                }
            }
            Action::Terminal => return Some(Effect::Shell(root)),
            _ => {}
        }
        None
    }

    fn commit_merge(&mut self) -> Option<Effect> {
        let Some(Overlay::Commit(c)) = &self.overlay else {
            return None;
        };
        let message = c.edited_message();
        let r = self.repo_mut()?;
        let root = r.data.root.clone();
        let View::Sync(sync) = &mut r.view else {
            return None;
        };
        let result = sync.engine.as_mut()?.commit(message.as_deref());
        match result {
            Ok(progress) => {
                self.overlay = None;
                self.on_progress(Ok(progress), &root);
            }
            Err(err) => {
                if let Some(Overlay::Commit(c)) = &mut self.overlay {
                    c.error = Some(err.to_string());
                }
            }
        }
        None
    }

    fn commit_message_path(&self) -> Option<PathBuf> {
        Some(self.repo()?.repo.git_dir.join("stak").join("MERGE_MSG"))
    }

    fn edit_commit_message(&mut self) -> Option<Effect> {
        let path = self.commit_message_path()?;
        let Some(Overlay::Commit(c)) = &self.overlay else {
            return None;
        };
        let text = format!(
            "{}\n\n# Write the merge commit's message above. Lines starting with '#' are left out.\n",
            c.message.text()
        );
        if let Err(err) =
            std::fs::create_dir_all(path.parent()?).and_then(|()| std::fs::write(&path, text))
        {
            self.toast = Some(Toast::error(err.to_string()));
            return None;
        }
        Some(Effect::Edit {
            path,
            line: None,
            after: AfterEdit::CommitMessage,
        })
    }

    /// Back from the editor.
    pub fn after_editor(&mut self, after: AfterEdit) {
        match after {
            AfterEdit::Conflicts => {
                let _ = self.update_sync(Action::CheckAgain);
            }
            AfterEdit::CommitMessage => {
                let Some(path) = self.commit_message_path() else {
                    return;
                };
                let Ok(text) = std::fs::read_to_string(&path) else {
                    return;
                };
                let _ = std::fs::remove_file(&path);
                let kept: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
                let message = kept.join("\n").trim_end().to_owned();
                if let Some(Overlay::Commit(c)) = &mut self.overlay {
                    if !message.trim().is_empty() {
                        c.message.set_text(&message);
                    }
                }
            }
        }
    }

    // ---- Network ---------------------------------------------------------

    fn fetch(&mut self) {
        let Some(r) = self.repo() else {
            return;
        };
        if self.ctx.offline {
            return;
        }
        let git = r.git.clone();
        let root = r.data.root.clone();
        self.worker.spawn("fetching", move || Msg::Fetched {
            root,
            result: github::push::fetch(&git, REMOTE).map_err(|e| e.to_string()),
        });
    }

    fn push(&mut self, stack_index: usize) {
        let (remote, token) = match self.github_target() {
            Ok(target) => target,
            Err(why) => {
                self.toast = Some(Toast::error(why));
                return;
            }
        };
        let Some(r) = self.repo() else {
            return;
        };
        let Some(stack) = r.data.stacks.get(stack_index) else {
            return;
        };
        let git = r.git.clone();
        let root = r.data.root.clone();
        let mut stack = stack.stack.clone();
        let label = format!("pushing {}", stack.name);
        self.worker.spawn(label, move || {
            let forge = worker::github(token, &remote.host);
            let options = FinishOptions {
                remote: REMOTE.to_owned(),
                draft: false,
            };
            let result = github::finish(&git, &forge, &remote.slug, &mut stack, &options)
                .map_err(|e| e.to_string());
            Msg::Finished {
                root,
                stack: Box::new(stack),
                result,
            }
        });
    }

    fn close_pr(&mut self, number: u64) {
        let Ok((remote, token)) = self.github_target() else {
            return;
        };
        self.worker.spawn("closing the PR", move || {
            let forge = worker::github(token, &remote.host);
            Msg::PrClosed(
                remove::close_pr(&forge, &remote.slug, number)
                    .map(|()| number)
                    .map_err(|e| e.to_string()),
            )
        });
    }

    /// Says so when GitHub has PRs on top of the stack being shown.
    fn offer_new_prs(&mut self) {
        let Some((si, _)) = self.selected_stack() else {
            return;
        };
        let new = self.repo().map(|r| r.new_prs(si)).unwrap_or_default();
        let Some(key) = self.ctx.keys.key_for(Mode::Stack, Action::Import) else {
            return;
        };
        let text = match new.as_slice() {
            [] => return,
            [(branch, number)] => {
                format!("PR #{number} ({branch}) is on top of this stack. Press {key} to add it")
            }
            many => format!(
                "{} PRs on GitHub are on top of this stack. Press {key} to add them",
                many.len()
            ),
        };
        self.toast = Some(Toast::info(text));
    }

    /// After a fetch: puts new PRs on top of every stack they belong to, apart
    /// from branches the user took out. Returns false if there are none.
    fn add_fetched_prs(&mut self) -> bool {
        let Some(r) = self.repo() else {
            return false;
        };
        // Not while a reorder or a sync is open on the stack as it was.
        if !matches!(r.view, View::Stack(_)) {
            return false;
        }
        let new: Vec<_> = (0..r.data.stacks.len())
            .map(|i| {
                let mut prs = r.new_prs(i);
                let wanted = prs
                    .iter()
                    .take_while(|(b, _)| !r.data.taken_out.contains(b))
                    .count();
                prs.truncate(wanted);
                (i, prs)
            })
            .filter(|(_, prs)| !prs.is_empty())
            .collect();
        let any = !new.is_empty();
        if any {
            self.add_prs(new);
        }
        any
    }

    /// Puts PRs on top of stacks: (stack index, its new branches).
    fn add_prs(&mut self, new: Vec<(usize, Vec<(String, u64)>)>) {
        let Some(r) = self.repo() else {
            return;
        };
        let git = r.git.clone();
        let root = r.data.root.clone();
        let new: Vec<_> = new
            .into_iter()
            .map(|(i, prs)| (r.data.stacks[i].stack.clone(), prs))
            .collect();
        self.worker.spawn("adding PRs to the stack", move || {
            let add = || {
                let mut added = Vec::new();
                for (stack, prs) in new {
                    import::add_on_top(&git, &stack, &prs, REMOTE)?;
                    added.extend(prs.into_iter().map(|(b, n)| (stack.name.clone(), b, n)));
                }
                Ok(added)
            };
            Msg::Extended {
                root,
                result: add().map_err(|e: stak_core::Error| e.to_string()),
            }
        });
    }

    fn start_import(&mut self) {
        let (remote, token) = match self.github_target() {
            Ok(target) => target,
            Err(why) => {
                self.toast = Some(Toast::error(why));
                return;
            }
        };
        let Some(r) = self.repo() else {
            return;
        };
        let root = r.data.root.clone();
        let stacks: Vec<_> = r.data.stacks.iter().map(|s| s.stack.clone()).collect();
        self.overlay = Some(Overlay::Import(ImportUi {
            chains: Load::Loading,
            selected: 0,
        }));
        self.worker.spawn("looking at open PRs", move || {
            let forge = worker::github(token, &remote.host);
            let result = github::Forge::open_pulls(&forge, &remote.slug)
                .map(|pulls| import::find(&remote.slug, &pulls, &stacks))
                .map_err(|e| e.to_string());
            Msg::ImportChains { root, result }
        });
    }

    fn adopt_import(&mut self, chain: import::ImportedChain) {
        let Some(r) = self.repo() else {
            return;
        };
        let git = r.git.clone();
        let root = r.data.root.clone();
        let names: Vec<String> = r.data.stacks.iter().map(|s| s.stack.name.clone()).collect();
        let name = unique_name(&chain.suggested_name, &names);
        self.worker.spawn("importing", move || Msg::Adopted {
            root,
            result: import::adopt(&git, &chain, &name, REMOTE).map_err(|e| e.to_string()),
        });
    }

    fn clone_repo(&mut self, source: String) {
        let Screen::NoRepo(home) = &self.screen else {
            return;
        };
        let parent = home.path.clone();
        let git = self.ctx.git.at(&parent);
        let token = self.token();
        self.worker.spawn(format!("cloning {source}"), move || {
            Msg::Cloned(
                setup::clone(&git, &parent, &source, token.as_ref()).map_err(|e| e.to_string()),
            )
        });
    }

    fn submit_prompt(&mut self) -> Option<Effect> {
        let Some(Overlay::Prompt(p)) = &self.overlay else {
            return None;
        };
        let text = p.input.text.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        let result: Result<(), String> = match p.purpose {
            Purpose::OpenPath => {
                let git = self.ctx.git.clone();
                match setup::open_path(&git, &text, &self.ctx.cwd, self.ctx.home.as_deref()) {
                    Ok(RepoState::Ready(repo)) => {
                        self.overlay = None;
                        self.open_repo(repo);
                        Ok(())
                    }
                    Ok(_) => Err(format!("{text} isn't a git repository")),
                    Err(err) => Err(err.to_string()),
                }
            }
            Purpose::NewStack => {
                let r = self.repo()?;
                match create::from_current(&r.git, Some(&text), REMOTE) {
                    Ok(stack) => {
                        self.overlay = None;
                        self.show_stack(Some(&stack.name));
                        self.toast = Some(Toast::ok(format!("Started {}", stack.name)));
                        Ok(())
                    }
                    Err(err) => Err(err.to_string()),
                }
            }
            Purpose::AddBranch => {
                let (si, _) = self.selected_stack()?;
                let r = self.repo()?;
                let git = r.git.clone();
                let stack = r.data.stacks.get(si)?.stack.clone();
                // A branch that's only on GitHub counts as existing.
                let _ = import::create_local(&git, &text, REMOTE);
                let exists = stak_core::git::branch::exists(&git, &text).unwrap_or(false);
                if exists {
                    match create::insert_existing(&git, &stack, &text, stack.len()) {
                        Ok(edit) => {
                            self.overlay = None;
                            let result = create::apply_insert(&git, edit);
                            self.after_edit(
                                result,
                                &stack.name,
                                &format!("Added {text} to {}", stack.name),
                            );
                            self.select_branch(&stack.name, &text);
                            Ok(())
                        }
                        Err(err) => Err(err.to_string()),
                    }
                } else {
                    match create::add_new_branch(&git, &stack, &text) {
                        Ok(_) => {
                            self.overlay = None;
                            self.show_stack(Some(&stack.name));
                            self.select_branch(&stack.name, &text);
                            self.toast = Some(Toast::ok(format!("Made {text} and checked it out")));
                            Ok(())
                        }
                        Err(err) => Err(err.to_string()),
                    }
                }
            }
        };
        if let (Err(err), Some(Overlay::Prompt(p))) = (result, &mut self.overlay) {
            p.error = Some(err);
        }
        None
    }

    fn select_branch(&mut self, stack: &str, branch: &str) {
        let Some(r) = self.repo_mut() else {
            return;
        };
        let Some(si) = r.data.stack_index(stack) else {
            return;
        };
        if let View::Stack(state) = &mut r.view {
            state.stack = si;
            if let Some(bi) = r.data.stacks[si].stack.position(branch) {
                state.branch = bi;
            }
        }
    }

    // ---- Drawing ---------------------------------------------------------

    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let buf = frame.buffer_mut();
        let ui = Ui {
            theme: &self.ctx.theme,
            keys: &self.ctx.keys,
            now: self.ctx.now,
        };
        let busy = self.worker.label();
        let busy = busy.as_deref();
        let toast = self.toast.as_ref();
        self.hits.clear();
        crate::components::clear(buf, area, ui.theme.base());
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let note = format!("Make the terminal bigger: {}×{}", area.width, area.height);
            crate::components::put(buf, area, 0, 0, &note, ui.theme.warn());
            return;
        }
        let hits = &mut self.hits;
        match &self.screen {
            Screen::NoRepo(home) => {
                let github = match &self.auth {
                    Auth::SignedIn(_, source) => Some(match source {
                        auth::TokenSource::GhCli => "via gh",
                        auth::TokenSource::Env(_) => "via a token",
                        auth::TokenSource::Keychain => "via the keychain",
                    }),
                    _ => None,
                };
                no_repo::render(buf, area, &ui, home, github, toast, busy, hits);
            }
            Screen::Repo(r) => match &r.view {
                View::Home(home) => {
                    no_stacks::render(buf, area, &ui, &r.data, home, toast, busy, hits)
                }
                View::Stack(state) => {
                    let new_prs = r.new_prs(state.stack);
                    stack_ui::render(buf, area, &ui, &r.data, state, &new_prs, toast, busy, hits)
                }
                View::Sync(sync) => {
                    sync_ui::render(buf, area, &ui, &r.data.name, sync, toast, hits)
                }
                View::Reorder(re) => reorder_ui::render(buf, area, &ui, &r.data, re, toast, hits),
            },
        }
        let keys_area = ratatui::layout::Rect::new(
            area.x,
            area.bottom().saturating_sub(1),
            area.width,
            1.min(area.height),
        );
        if self.overlay.is_some() {
            // Dialogs take the clicks.
            hits.clear();
        }
        match &self.overlay {
            Some(Overlay::Help(h)) => help::render(buf, area, keys_area, &ui, h),
            Some(Overlay::Commit(c)) => commit::render(buf, area, keys_area, &ui, c, hits),
            Some(Overlay::EditBase(e)) => edit_base_ui::render(buf, area, &ui, e, hits),
            Some(Overlay::Remove(rm)) => remove_ui::render(buf, area, &ui, rm, hits),
            Some(Overlay::Prompt(p)) => prompt::render(buf, area, keys_area, &ui, p),
            Some(Overlay::Clone(c)) => picker::render_clone(buf, area, keys_area, &ui, c, hits),
            Some(Overlay::Import(m)) => picker::render_import(buf, area, keys_area, &ui, m, hits),
            Some(Overlay::Message(m)) => message::render(buf, area, keys_area, &ui, m),
            None => {}
        }
    }

    // ---- The loop --------------------------------------------------------

    pub fn run(mut self, tui: &mut Tui) -> Result<()> {
        while !self.quit {
            self.tick();
            tui.terminal.draw(|frame| self.draw(frame))?;
            let wait = if self.worker.is_busy() {
                Duration::from_millis(100)
            } else {
                Duration::from_millis(500)
            };
            if let Some(event) = tui.next_event(wait)? {
                if let Some(effect) = self.handle_event(event) {
                    self.run_effect(effect, tui)?;
                }
            }
        }
        Ok(())
    }

    fn run_effect(&mut self, effect: Effect, tui: &mut Tui) -> Result<()> {
        match effect {
            Effect::Edit { path, line, after } => {
                let status = tui.run_outside(tui::editor_command(&path, line))?;
                if !status.success() {
                    self.toast = Some(Toast::warn("The editor exited with an error"));
                }
                self.after_editor(after);
            }
            Effect::Shell(dir) => {
                tui.run_outside(tui::shell_command(&dir))?;
                self.reload();
            }
            Effect::OpenUrl(url) => tui::open_url(&url),
            Effect::Update(tag) => {
                let result = match update::installer(&tag) {
                    Ok(command) => {
                        let output = tui.run_outside_for_errors(command)?;
                        if output.status.success() {
                            Ok(())
                        } else {
                            Err(String::from_utf8_lossy(&output.stderr).into_owned())
                        }
                    }
                    Err(err) => Err(err.to_string()),
                };
                self.after_update(tag, result);
            }
        }
        tui.terminal.clear()?;
        Ok(())
    }
}

fn installed_toast(tag: &str) -> Toast {
    Toast::ok(format!("Updated to {tag}. Quit and reopen stak to use it"))
}

/// Below this, stak only asks for a bigger terminal. The layout is designed
/// for 100×30 and up; between the two it squeezes.
const MIN_WIDTH: u16 = 50;
const MIN_HEIGHT: u16 = 12;

/// `name`, or "name 2", "name 3"… if it's taken.
fn unique_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} {n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| name.to_owned())
}

fn common_prefix(items: &[String]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let mut end = first.len();
    for item in &items[1..] {
        end = end.min(
            first
                .bytes()
                .zip(item.bytes())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    while !first.is_char_boundary(end) {
        end -= 1;
    }
    first[..end].to_owned()
}

/// Finish's report as a dialog.
pub fn finish_message(stack: &str, report: &FinishReport) -> MessageUi {
    let mut lines = vec![(Tone::Heading, "PUSHES".to_owned())];
    for (branch, outcome) in &report.pushes {
        lines.push(match outcome {
            PushOutcome::Pushed => (Tone::Good, format!("✓ pushed {branch}")),
            PushOutcome::UpToDate => (Tone::Dim, format!("· {branch} was already up to date")),
            PushOutcome::Failed(err) => (Tone::Bad, format!("✗ {branch}: {err}")),
        });
    }
    lines.push((Tone::Plain, String::new()));
    lines.push((Tone::Heading, "PULL REQUESTS".to_owned()));
    for (branch, outcome) in &report.pulls {
        lines.push(match outcome {
            PullOutcome::Created { number } => {
                (Tone::Good, format!("✓ opened #{number} for {branch}"))
            }
            PullOutcome::Updated { number } => {
                (Tone::Good, format!("✓ updated #{number} ({branch})"))
            }
            PullOutcome::Unchanged { number } => {
                (Tone::Dim, format!("· #{number} ({branch}) unchanged"))
            }
            PullOutcome::Skipped(why) => (Tone::Dim, format!("· {branch}: {why}")),
            PullOutcome::Failed(err) => (Tone::Bad, format!("✗ {branch}: {err}")),
        });
    }
    let failed = report
        .pushes
        .iter()
        .any(|(_, o)| matches!(o, PushOutcome::Failed(_)))
        || report
            .pulls
            .iter()
            .any(|(_, o)| matches!(o, PullOutcome::Failed(_)));
    if let Some(stopped) = &report.stopped {
        lines.push((Tone::Plain, String::new()));
        lines.push((Tone::Warn, format!("▲ {stopped}")));
    }
    let (title, tone) = if failed || report.stopped.is_some() {
        (format!("Finished {stack}, with problems"), Tone::Warn)
    } else {
        (format!("Finished {stack}"), Tone::Good)
    };
    if failed {
        lines.push((Tone::Plain, String::new()));
        lines.push((
            Tone::Dim,
            "Push again to retry only what failed.".to_owned(),
        ));
    }
    MessageUi::new(title, tone, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names_count_up() {
        let taken = vec!["Refunds".to_owned(), "Refunds 2".to_owned()];
        assert_eq!(unique_name("Ledger", &taken), "Ledger");
        assert_eq!(unique_name("Refunds", &taken), "Refunds 3");
    }

    #[test]
    fn common_prefix_of_paths() {
        let items = vec!["~/code/app/".to_owned(), "~/code/api/".to_owned()];
        assert_eq!(common_prefix(&items), "~/code/ap");
    }
}
