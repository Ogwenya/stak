//! Debug log file.
//!
//! Each run writes `stak.log` in the data folder, replacing the last run's log.
//! `stak --version` prints where it is, so users can attach it to a bug report.
//! Set `STAK_LOG=debug` (or any `tracing` filter) for more detail.

use std::path::PathBuf;

use color_eyre::Result;
use tracing::level_filters::LevelFilter;
use tracing_error::ErrorLayer;
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

use crate::config::get_data_dir;

pub const LOG_FILE: &str = "stak.log";
pub const LOG_ENV: &str = "STAK_LOG";

pub fn log_path() -> PathBuf {
    get_data_dir().join(LOG_FILE)
}

pub fn init() -> Result<()> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let log_file = std::fs::File::create(&path)?;

    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .with_env_var(LOG_ENV)
        .from_env_lossy();

    let file_layer = fmt::layer()
        .with_file(true)
        .with_line_number(true)
        .with_target(false)
        .with_ansi(false)
        .with_writer(log_file)
        .with_filter(filter);

    tracing_subscriber::registry()
        .with(file_layer)
        .with(ErrorLayer::default())
        .try_init()?;

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "stak started"
    );
    Ok(())
}
