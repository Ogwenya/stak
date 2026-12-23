//! Command-line arguments. `--version` also prints where the config and log
//! file live, for bug reports.

use std::path::PathBuf;

use clap::Parser;

use crate::{config::get_config_dir, logging::log_path};

#[derive(Parser, Debug)]
#[command(name = "stak", version = version(), about)]
pub struct Cli {
    /// Repository to open. Defaults to the current directory.
    #[arg(value_name = "PATH")]
    pub path: Option<PathBuf>,
}

pub fn version() -> String {
    format!(
        "{}\n\nConfig folder: {}\nLog file:      {}",
        env!("CARGO_PKG_VERSION"),
        get_config_dir().display(),
        log_path().display(),
    )
}
