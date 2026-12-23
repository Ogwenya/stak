//! Removing the stak program. Its settings are the front end's to remove.

use std::{path::Path, process::Command};

use crate::{Error, Result};

/// Deletes the program at `exe`. It may ask for a sudo password, so it needs
/// the terminal.
#[cfg(not(windows))]
pub fn remove_program(exe: &Path) -> Result<()> {
    match std::fs::remove_file(exe) {
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            println!(
                "{} needs administrator access, so sudo may ask for your password.",
                exe.display()
            );
            finish(Command::new("sudo").arg("rm").arg("--").arg(exe), exe)
        }
        result => Ok(result?),
    }
}

/// Deletes the program at `exe`, which must be the one running. Its folder and
/// `PATH` entry go too, if nothing else is in the folder.
#[cfg(windows)]
pub fn remove_program(exe: &Path) -> Result<()> {
    finish(
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "Invoke-Expression $env:STAK_UNINSTALL_SCRIPT",
            ])
            // An environment variable avoids quoting the script on a command line.
            .env("STAK_UNINSTALL_SCRIPT", include_str!("uninstall.ps1"))
            .env("STAK_EXE", exe)
            .env("STAK_PID", std::process::id().to_string())
            // PowerShell 7's value stops this older one loading its own modules.
            .env_remove("PSModulePath"),
        exe,
    )
}

fn finish(command: &mut Command, exe: &Path) -> Result<()> {
    if command.status()?.success() {
        return Ok(());
    }
    Err(Error::Uninstall(format!(
        "{} could not be removed",
        exe.display()
    )))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn removes_only_the_program() {
        let repo = stak_testkit::TestRepo::new();
        let dir = repo.scratch().join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["stak", "other"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        remove_program(&dir.join("stak")).unwrap();
        assert!(!dir.join("stak").exists());
        assert!(dir.join("other").exists());
        assert!(remove_program(&dir.join("stak")).is_err());
    }
}
