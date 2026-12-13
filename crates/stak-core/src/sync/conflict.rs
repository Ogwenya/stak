use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{Result, git::Git};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFile {
    /// Relative to the repo root.
    pub path: String,
    /// Lines that are conflict markers (`<<<<<<<`, `|||||||`, `=======`,
    /// `>>>>>>>`). One conflicted hunk has three.
    pub markers_left: usize,
    /// The resolution deleted the file.
    pub deleted: bool,
}

impl ConflictFile {
    pub fn is_resolved(&self) -> bool {
        self.markers_left == 0
    }
}

/// Paths git marks as unmerged.
pub fn unmerged_paths(git: &Git) -> Result<Vec<String>> {
    let out = git.run(["diff", "--name-only", "-z", "--diff-filter=U"])?;
    let mut paths: Vec<String> = out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    paths.dedup();
    Ok(paths)
}

/// Reads each file in the working tree and counts the conflict markers left.
pub fn check(root: &Path, paths: &[String]) -> Vec<ConflictFile> {
    paths
        .iter()
        .map(|path| match fs::read(root.join(path)) {
            Ok(bytes) => ConflictFile {
                path: path.clone(),
                markers_left: count_markers(&String::from_utf8_lossy(&bytes)),
                deleted: false,
            },
            Err(_) => ConflictFile {
                path: path.clone(),
                markers_left: 0,
                deleted: true,
            },
        })
        .collect()
}

pub fn count_markers(text: &str) -> usize {
    text.lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| is_marker(line))
        .count()
}

fn is_marker(line: &str) -> bool {
    ["<<<<<<<", "|||||||", "=======", ">>>>>>>"]
        .iter()
        .any(|marker| match line.strip_prefix(marker) {
            Some(rest) => rest.is_empty() || rest.starts_with(' '),
            None => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_marker_line() {
        let text = "\
fn total() {
<<<<<<< feat/checkout-analytics (yours)
    track(\"summary_viewed\");
=======
    <SummaryCard total={total} items={items} />
>>>>>>> feat/checkout-ui (incoming)
}
";
        assert_eq!(count_markers(text), 3);
    }

    #[test]
    fn counts_diff3_style_and_windows_line_endings() {
        let text = "<<<<<<< HEAD\r\na\r\n||||||| base\r\nb\r\n=======\r\nc\r\n>>>>>>> other\r\n";
        assert_eq!(count_markers(text), 4);
    }

    #[test]
    fn lookalikes_are_not_markers() {
        let text = "========\nheading\n=======x\n<<<<<<<<< long\n// <<<<<<< in a comment\n";
        assert_eq!(count_markers(text), 0);
    }
}
