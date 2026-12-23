//! stak: a terminal UI for stacked pull requests that only ever merges upward.

use std::process::ExitCode;

use clap::Parser;
use color_eyre::Result;
use stak_core::git::Git;

use crate::{
    app::{App, Ctx},
    cli::{Cli, Command},
    config::{KeyBindings, Settings, get_config_dir, get_data_dir},
    theme::{ColorMode, Theme},
    tui::Tui,
};

mod action;
mod app;
mod cli;
mod components;
mod config;
mod errors;
mod logging;
mod model;
mod theme;
mod tui;
mod worker;

#[cfg(test)]
mod tests;

fn main() -> Result<ExitCode> {
    errors::init()?;
    let cli = Cli::parse();
    // Before logging starts, which would put the log file back.
    if let Some(Command::Uninstall { purge, yes }) = cli.command {
        return Ok(exit_code(cli::uninstall(purge, yes)));
    }
    logging::init()?;
    tracing::info!(path = ?cli.path, "parsed arguments");

    if let Some(Command::Update) = cli.command {
        return Ok(exit_code(cli::update()));
    }

    let cwd = std::env::current_dir()?;
    let path = match cli.path {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => cwd.clone(),
    };
    let data_dir = get_data_dir();
    let ctx = Ctx {
        git: Git::new(&path),
        theme: Theme::new(ColorMode::detect()),
        keys: KeyBindings::load(&get_config_dir())?,
        settings: Settings::load(&data_dir),
        data_dir,
        cwd: path.clone(),
        home: directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()),
        now: stak_core::recent::now(),
        offline: false,
    };
    let mut app = App::new(ctx);
    app.start(&path);

    let mut tui = Tui::new()?;
    tui.enter()?;
    let result = app.run(&mut tui);
    tui.exit()?;
    result.map(|()| ExitCode::SUCCESS)
}

fn exit_code(result: stak_core::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}
