use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::Stack;
use crate::{Error, Result, git::Repo};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    stacks: Vec<Stack>,
}

/// Saves stacks to `stak/stacks.json` inside the repo's shared git folder, so
/// nothing is committed to the repo and every worktree sees the same stacks.
#[derive(Debug, Clone)]
pub struct StackStore {
    path: PathBuf,
}

impl StackStore {
    pub fn new(common_dir: &Path) -> Self {
        Self {
            path: common_dir.join("stak").join("stacks.json"),
        }
    }

    pub fn for_repo(repo: &Repo) -> Self {
        Self::new(&repo.common_dir)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved stacks; none when nothing has been saved yet.
    pub fn load(&self) -> Result<Vec<Stack>> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };
        let file: StoreFile =
            serde_json::from_slice(&bytes).map_err(|err| self.unreadable(err.to_string()))?;
        if file.version > SCHEMA_VERSION {
            return Err(self.unreadable(format!(
                "it was saved by a newer stak (format {}, this one reads up to {SCHEMA_VERSION}); update stak",
                file.version
            )));
        }
        check_all(&file.stacks).map_err(|err| self.unreadable(err.to_string()))?;
        Ok(file.stacks)
    }

    /// Writes every stack. The data goes to a temporary file that is flushed to
    /// disk and then renamed over the old one, so a killed process leaves either
    /// the old file or the new one, never half of one.
    pub fn save(&self, stacks: &[Stack]) -> Result<()> {
        check_all(stacks)?;
        let dir = self.path.parent().expect("store path has a parent");
        fs::create_dir_all(dir)?;

        let file = StoreFile {
            version: SCHEMA_VERSION,
            stacks: stacks.to_vec(),
        };
        let mut bytes = serde_json::to_vec_pretty(&file)?;
        bytes.push(b'\n');

        let tmp = dir.join(format!(".stacks.json.{}.tmp", std::process::id()));
        let written = (|| {
            let mut out = File::create(&tmp)?;
            out.write_all(&bytes)?;
            out.sync_all()?;
            fs::rename(&tmp, &self.path)
        })();
        if let Err(err) = written {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        Ok(())
    }

    fn unreadable(&self, reason: String) -> Error {
        Error::Store {
            path: self.path.clone(),
            reason,
        }
    }
}

/// The rules across stacks: each one valid, names unique, and a branch in at
/// most one stack.
fn check_all(stacks: &[Stack]) -> Result<()> {
    let mut owner: HashMap<&str, &str> = HashMap::new();
    for (i, stack) in stacks.iter().enumerate() {
        stack.validate()?;
        if stacks[..i].iter().any(|s| s.name == stack.name) {
            return Err(Error::InvalidStack(format!(
                "there are two stacks named {}",
                stack.name
            )));
        }
        for branch in &stack.branches {
            if let Some(other) = owner.insert(&branch.name, &stack.name) {
                return Err(Error::InvalidStack(format!(
                    "{} is in both {other} and {}; a branch can be in one stack only",
                    branch.name, stack.name
                )));
            }
        }
    }
    Ok(())
}
