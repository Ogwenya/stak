//! Configuration and the folders stak keeps files in.
//!
//! Key bindings and the rest of the config come with the app shell.
//! For now this only knows where config and data live, which the log
//! file needs.

use std::path::PathBuf;

use directories::ProjectDirs;

/// Overrides the data folder (log file).
pub const DATA_ENV: &str = "STAK_DATA";
/// Overrides the config folder.
pub const CONFIG_ENV: &str = "STAK_CONFIG";

pub fn get_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_ENV) {
        PathBuf::from(dir)
    } else if let Some(dirs) = project_directory() {
        dirs.data_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".data")
    }
}

pub fn get_config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(CONFIG_ENV) {
        PathBuf::from(dir)
    } else if let Some(dirs) = project_directory() {
        dirs.config_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".config")
    }
}

fn project_directory() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "stak")
}
