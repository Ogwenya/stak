//! stak: a terminal UI for stacked pull requests that only ever merges upward.

use clap::Parser;
use color_eyre::Result;

use crate::cli::Cli;

mod action;
mod app;
mod cli;
mod components;
mod config;
mod errors;
mod logging;
mod theme;
mod tui;

fn main() -> Result<()> {
    errors::init()?;
    logging::init()?;
    let cli = Cli::parse();
    tracing::info!(path = ?cli.path, "parsed arguments");

    println!(
        "stak {}: the terminal UI is not built yet.",
        env!("CARGO_PKG_VERSION")
    );
    Ok(())
}
