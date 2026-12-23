use std::{
    io::{Stdout, stdout},
    path::Path,
    process::{Command, Output, Stdio},
    time::Duration,
};

use color_eyre::Result;
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    crossterm::{
        cursor,
        event::{self, EnableBracketedPaste, EnableMouseCapture, Event, KeyEventKind},
        execute,
        terminal::{self, EnterAlternateScreen},
    },
};

pub type Backend = CrosstermBackend<Stdout>;

/// The terminal while stak owns it: raw mode, alternate screen, mouse.
pub struct Tui {
    pub terminal: Terminal<Backend>,
}

impl Tui {
    pub fn new() -> Result<Self> {
        Ok(Self {
            terminal: Terminal::new(CrosstermBackend::new(stdout()))?,
        })
    }

    pub fn enter(&mut self) -> Result<()> {
        terminal::enable_raw_mode()?;
        execute!(
            stdout(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            cursor::Hide
        )?;
        self.terminal.clear()?;
        Ok(())
    }

    pub fn exit(&mut self) -> Result<()> {
        crate::errors::restore_terminal()?;
        Ok(())
    }

    /// Hands the terminal to `command` (an editor or a shell) and takes it back
    /// when it exits.
    pub fn run_outside(&mut self, mut command: Command) -> Result<std::process::ExitStatus> {
        self.exit()?;
        let status = command.status();
        self.enter()?;
        Ok(status?)
    }

    /// Like [`Self::run_outside`], but keeps what the command writes to stderr.
    pub fn run_outside_for_errors(&mut self, mut command: Command) -> Result<Output> {
        self.exit()?;
        let output = command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .output();
        self.enter()?;
        Ok(output?)
    }

    /// Waits up to `timeout` for a key press, mouse event, paste or resize.
    pub fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        if !event::poll(timeout)? {
            return Ok(None);
        }
        Ok(match event::read()? {
            // Windows also reports key releases.
            Event::Key(key) if key.kind != KeyEventKind::Press => None,
            other => Some(other),
        })
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.exit();
    }
}

/// `$VISUAL` or `$EDITOR`, split into program and arguments.
pub fn editor_command(path: &Path, line: Option<usize>) -> Command {
    let configured = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()));
    let fallback = if cfg!(windows) { "notepad" } else { "vi" };
    let configured = configured.unwrap_or_else(|| fallback.to_owned());
    let mut words = configured.split_whitespace();
    let program = words.next().unwrap_or(fallback).to_owned();
    let mut command = Command::new(&program);
    command.args(words);
    // Editors that take "+42" to open at a line.
    let name = Path::new(&program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let takes_line = matches!(
        name,
        "vi" | "vim" | "nvim" | "nano" | "emacs" | "hx" | "kak" | "micro" | "helix"
    );
    if let (Some(line), true) = (line, takes_line) {
        command.arg(format!("+{line}"));
    }
    command.arg(path);
    command
}

/// The user's shell, started in `dir`.
pub fn shell_command(dir: &Path) -> Command {
    let shell = if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd".to_owned())
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "sh".to_owned())
    };
    let mut command = Command::new(shell);
    command.current_dir(dir);
    command
}

/// Opens `url` in the browser without waiting.
pub fn open_url(url: &str) {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Err(err) = command.spawn() {
        tracing::warn!("could not open {url}: {err}");
    }
}
