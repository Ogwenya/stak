pub mod forge;

use stak_core::git::Git;
use stak_testkit::TestRepo;

/// A runner for `repo` with the testkit's isolated git environment.
pub fn git(repo: &TestRepo) -> Git {
    repo.env()
        .into_iter()
        .fold(Git::new(repo.path()), |git, (key, value)| {
            git.with_env(key, value)
        })
}
