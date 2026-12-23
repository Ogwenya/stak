//! Command-line arguments and `stak update`. `--version` also prints where the
//! config and log file live, for bug reports.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use stak_core::{Error, Result, update};

use crate::{config::get_config_dir, logging::log_path};

#[derive(Parser, Debug)]
#[command(name = "stak", version = version(), about, args_conflicts_with_subcommands = true)]
pub struct Cli {
    /// Repository to open. Defaults to the current directory.
    #[arg(value_name = "PATH")]
    pub path: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Update stak to the latest release
    Update,
}

pub fn update() -> Result<()> {
    let Some(tag) = update::check()? else {
        println!("stak {} is the latest version.", update::VERSION);
        return Ok(());
    };
    println!("Updating stak {} to {tag}.", update::VERSION);
    // The script says what went wrong itself.
    if !update::installer(&tag)?.status()?.success() {
        return Err(Error::Update("stak was not updated".into()));
    }
    Ok(())
}

pub fn version() -> String {
    format!(
        "{}\n\nConfig folder: {}\nLog file:      {}",
        env!("CARGO_PKG_VERSION"),
        get_config_dir().display(),
        log_path().display(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_is_a_command_and_anything_else_a_path() {
        let cli = Cli::parse_from(["stak", "update"]);
        assert!(matches!(cli.command, Some(Command::Update)));
        assert_eq!(cli.path, None);

        for path in ["./update", "code/api"] {
            let cli = Cli::parse_from(["stak", path]);
            assert!(cli.command.is_none());
            assert_eq!(cli.path, Some(path.into()));
        }
        assert!(Cli::parse_from(["stak"]).command.is_none());
    }
}
