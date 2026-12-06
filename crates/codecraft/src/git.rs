//! Read-only Git facts for the window: branch, changed files and per-line changes.
//! Runs the `git` command line; a folder that isn't a repository simply has no Git facts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Modified,
    Added,
    Removed,
}

impl Change {
    /// Combine two changes under one folder: a modification wins, then an addition.
    fn merge(self, other: Change) -> Change {
        match (self, other) {
            (Change::Modified, _) | (_, Change::Modified) => Change::Modified,
            (Change::Added, _) | (_, Change::Added) => Change::Added,
            _ => Change::Removed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Change::Modified => "modified",
            Change::Added => "added",
            Change::Removed => "removed",
        }
    }
}

#[derive(Debug, Default)]
pub struct Repo {
    pub top: PathBuf,
    pub branch: String,
    /// Changed files, by absolute path, in `git status` order.
    pub files: Vec<(PathBuf, Change)>,
    by_path: HashMap<PathBuf, Change>,
}

impl Repo {
    /// Git facts for the repository holding `dir`, or `None` outside a repository or without git.
    pub fn load(dir: &Path) -> Option<Repo> {
        let top = git(dir, &["rev-parse", "--show-toplevel"])?;
        let top = native(top.trim());
        let branch = git(&top, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .or_else(|| git(&top, &["rev-parse", "--short", "HEAD"]).map(|h| format!("{} (detached)", h.trim())))
            .map(|b| b.trim().to_owned())
            .unwrap_or_default();
        let status = git(&top, &["status", "--porcelain=v1", "-z", "-uall"]).unwrap_or_default();
        let files = parse_status(&top, &status);
        let mut by_path = HashMap::new();
        for (path, change) in &files {
            by_path.insert(path.clone(), *change);
            for dir in path.ancestors().skip(1) {
                if !dir.starts_with(&top) {
                    break;
                }
                let merged = by_path.get(dir).map_or(*change, |c: &Change| c.merge(*change));
                by_path.insert(dir.to_path_buf(), merged);
            }
        }
        Some(Repo { top, branch, files, by_path })
    }

    /// The change for a file, or the strongest change inside a folder.
    pub fn change(&self, path: &Path) -> Option<Change> {
        self.by_path.get(path).copied()
    }

    pub fn count(&self, change: Change) -> usize {
        self.files.iter().filter(|(_, c)| *c == change).count()
    }
}

/// Parse `git status --porcelain=v1 -z` output into absolute paths.
fn parse_status(top: &Path, out: &str) -> Vec<(PathBuf, Change)> {
    let mut files = Vec::new();
    let mut entries = out.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let (code, path) = (entry.get(..2).unwrap_or(""), entry.get(3..).unwrap_or(""));
        let change = match code {
            "??" => Change::Added,
            c if c.contains('A') => Change::Added,
            c if c.contains('D') => Change::Removed,
            _ => Change::Modified,
        };
        if code.contains('R') || code.contains('C') {
            // A rename or copy is followed by its old path.
            entries.next();
        }
        files.push((top.join(native(path)), change));
    }
    files
}

/// How a line differs from the last commit, for the gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    Modified,
    Added,
    /// Lines were removed just below this one.
    RemovedBelow,
}

/// Per-line marks for one file against HEAD. Empty for untracked files or outside a repository.
pub fn line_marks(file: &Path, lines: usize) -> Vec<Option<LineMark>> {
    let mut marks = vec![None; lines];
    let Some(dir) = file.parent() else { return marks };
    let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
        return marks;
    };
    let Some(diff) = git(dir, &["diff", "--no-color", "--no-ext-diff", "-U0", "HEAD", "--", name]) else {
        return marks;
    };
    for hunk in diff.lines().filter(|l| l.starts_with("@@")) {
        let Some((old_count, new_start, new_count)) = parse_hunk(hunk) else {
            continue;
        };
        let mark = match (old_count, new_count) {
            (_, 0) => {
                // Removed lines sit after `new_start`; mark the line above the gap.
                if let Some(m) = new_start.checked_sub(1).and_then(|i| marks.get_mut(i)) {
                    *m = Some(LineMark::RemovedBelow);
                }
                continue;
            }
            (0, _) => LineMark::Added,
            _ => LineMark::Modified,
        };
        for i in new_start.saturating_sub(1)..new_start.saturating_sub(1) + new_count {
            if let Some(m) = marks.get_mut(i) {
                *m = Some(mark);
            }
        }
    }
    marks
}

/// `@@ -a,b +c,d @@` → (b, c, d). A missing count means 1.
fn parse_hunk(line: &str) -> Option<(usize, usize, usize)> {
    let mut parts = line.split_whitespace().skip(1);
    let range = |s: &str| -> Option<(usize, usize)> {
        let (start, count) = s.split_once(',').unwrap_or((s, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    let (_, old_count) = range(parts.next()?.strip_prefix('-')?)?;
    let (new_start, new_count) = range(parts.next()?.strip_prefix('+')?)?;
    Some((old_count, new_start, new_count))
}

/// Git prints `/` separators; the tree uses the platform's own.
fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks() {
        assert_eq!(parse_hunk("@@ -3,2 +3,4 @@ fn x"), Some((2, 3, 4)));
        assert_eq!(parse_hunk("@@ -10 +10 @@"), Some((1, 10, 1)));
        assert_eq!(parse_hunk("@@ -7,3 +6,0 @@"), Some((3, 6, 0)));
    }

    #[test]
    fn status_codes() {
        let top = Path::new("/r");
        let files = parse_status(top, " M a.rs\0?? b.rs\0D  c.rs\0R  d.rs\0old.rs\0A  e.rs\0");
        let got: Vec<_> = files.iter().map(|(p, c)| (p.file_name().unwrap().to_str().unwrap(), *c)).collect();
        assert_eq!(
            got,
            [
                ("a.rs", Change::Modified),
                ("b.rs", Change::Added),
                ("c.rs", Change::Removed),
                ("d.rs", Change::Modified),
                ("e.rs", Change::Added)
            ]
        );
    }
}
