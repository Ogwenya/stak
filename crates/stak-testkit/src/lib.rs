//! Test support for stak.
//!
//! [`TestRepo`]: a throwaway git repository with branches, commits, stacks and
//! conflicts, plus an optional bare `origin`.
//!
//! ```no_run
//! use stak_testkit::TestRepo;
//!
//! let repo = TestRepo::new();
//! repo.stack("main", &["s1", "s2", "s3", "s4", "s5", "s6"]);
//! repo.conflict("s3", "s4", "shared.txt");
//! ```

mod repo;

pub use repo::TestRepo;
