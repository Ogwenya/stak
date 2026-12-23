//! Command-line arguments, `stak update` and `stak uninstall`. `--version` also
//! prints where the config and log file live, for bug reports.

use std::{
    fs,
    io::{ErrorKind, Write, stdin, stdout},
    path::{Path, PathBuf},
};

use clap::{Parser, Subcommand};
use stak_core::{Error, Result, uninstall, update};

use crate::{
    config::{CONFIG_FILE, RECENT_FILE, Settings, get_config_dir, get_data_dir},
    logging::{LOG_FILE, log_path},
};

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
    /// Remove stak from this computer
    Uninstall {
        /// Also delete stak's key bindings, settings, recent repositories and log
        #[arg(long)]
        purge: bool,
        /// Don't ask first
        #[arg(short, long)]
        yes: bool,
    },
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

pub fn uninstall(purge: bool, yes: bool) -> Result<()> {
    let exe = update::current_exe()?;
    let files = user_files(&get_data_dir(), &get_config_dir());
    println!("This removes {}", exe.display());
    if purge {
        for file in &files {
            println!("         and {}", file.display());
        }
    }
    if !yes {
        print!("Go ahead? [y/N] ");
        stdout().flush()?;
        let mut answer = String::new();
        stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            return Err(Error::Uninstall("nothing was removed".into()));
        }
    }

    uninstall::remove_program(&exe)?;
    if purge {
        delete(&files)?;
    }
    println!("Removed stak. Your repositories and their stacks are untouched.");
    if !purge && !files.is_empty() {
        println!("Its settings are still here:");
        for file in &files {
            println!("  {}", file.display());
        }
    }
    Ok(())
}

/// The files stak keeps outside repositories, of those that exist.
fn user_files(data: &Path, config: &Path) -> Vec<PathBuf> {
    [
        config.join(CONFIG_FILE),
        data.join(Settings::FILE),
        data.join(RECENT_FILE),
        data.join(LOG_FILE),
    ]
    .into_iter()
    .filter(|file| file.exists())
    .collect()
}

/// Deletes `files`, then their folders if that leaves them empty. The folders
/// can be ones the user chose, with other things in them.
fn delete(files: &[PathBuf]) -> Result<()> {
    for file in files {
        match fs::remove_file(file) {
            Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    for dir in files.iter().filter_map(|file| file.parent()) {
        // This fails on a folder that isn't empty.
        let _ = fs::remove_dir(dir);
        // Windows keeps the data and config folders in one named stak.
        if let Some(parent) = dir.parent().filter(|p| p.ends_with("stak")) {
            let _ = fs::remove_dir(parent);
        }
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

    #[test]
    fn uninstall_keeps_settings_unless_told() {
        let parse = |args: &[&str]| match Cli::parse_from(args).command {
            Some(Command::Uninstall { purge, yes }) => (purge, yes),
            other => panic!("expected uninstall, got {other:?}"),
        };
        assert_eq!(parse(&["stak", "uninstall"]), (false, false));
        assert_eq!(parse(&["stak", "uninstall", "--purge", "-y"]), (true, true));
    }

    #[test]
    fn purging_deletes_only_staks_own_files() {
        let repo = stak_testkit::TestRepo::new();
        let [data, config] = ["data", "config"].map(|d| repo.scratch().join("purge").join(d));
        for dir in [&data, &config] {
            fs::create_dir_all(dir).unwrap();
        }
        let ours = [
            config.join(CONFIG_FILE),
            data.join(RECENT_FILE),
            data.join(LOG_FILE),
        ];
        let theirs = config.join("notes.txt");
        for file in ours.iter().chain([&theirs]) {
            fs::write(file, "").unwrap();
        }

        // settings.json doesn't exist, so it isn't listed.
        let files = user_files(&data, &config);
        assert_eq!(files, ours);
        delete(&files).unwrap();
        assert!(!data.exists(), "an empty folder goes too");
        assert!(theirs.exists(), "someone else's file stays");
        assert!(!config.join(CONFIG_FILE).exists());
        assert!(user_files(&data, &config).is_empty());
    }
}
