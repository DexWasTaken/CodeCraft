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
        // No folder is open. Git would take the one the app was started in.
        if dir.as_os_str().is_empty() {
            return None;
        }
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

/// The file as of the last commit, split into lines, or `None` when it isn't tracked
/// (or there is no commit, or no repository).
pub fn head_lines(file: &Path) -> Option<Vec<String>> {
    let dir = file.parent()?;
    let name = file.file_name()?.to_str()?;
    let text = git(dir, &["show", &format!("HEAD:./{name}")])?;
    // Split like the editor does, so a final line break leaves an empty last line in both.
    Some(text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()).collect())
}

/// Per-line marks for `current` against the committed `head` lines. Texts with little in common are
/// compared only roughly, as an exact answer could take minutes.
pub fn line_marks(head: &[String], current: &[String]) -> Vec<Option<LineMark>> {
    let mut marks = vec![None; current.len()];
    let mut mark = |range: std::ops::Range<usize>, m: LineMark| {
        for i in range {
            if let Some(slot) = marks.get_mut(i) {
                *slot = Some(m);
            }
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    for op in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, head, current, Some(deadline)) {
        match op {
            similar::DiffOp::Equal { .. } => {}
            similar::DiffOp::Insert { new_index, new_len, .. } => mark(new_index..new_index + new_len, LineMark::Added),
            similar::DiffOp::Replace { new_index, new_len, .. } => mark(new_index..new_index + new_len, LineMark::Modified),
            similar::DiffOp::Delete { new_index, .. } => mark(new_index.saturating_sub(1)..new_index.max(1), LineMark::RemovedBelow),
        }
    }
    marks
}

/// Every file under `dir` that Git tracks or would track.
pub fn files(dir: &Path) -> Option<Vec<PathBuf>> {
    let out = git(dir, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let mut files: Vec<&str> = out.split('\0').filter(|f| !f.is_empty()).collect();
    files.sort_unstable();
    // A file with a merge conflict is listed more than once.
    files.dedup();
    Some(files.into_iter().map(|f| dir.join(native(f))).collect())
}

/// Git prints `/` separators; the tree uses the platform's own.
fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    // Without this, `git status` rewrites the index, which the folder watcher would see as a change.
    cmd.env("GIT_OPTIONAL_LOCKS", "0").arg("-C").arg(dir).args(args);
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
    fn marks_from_line_diff() {
        let lines = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let head = lines(&["a", "b", "c", "d"]);
        let now = lines(&["a", "B", "c", "new", "d"]);
        assert_eq!(line_marks(&head, &now), [None, Some(LineMark::Modified), None, Some(LineMark::Added), None]);
        let cut = lines(&["a", "d"]);
        assert_eq!(line_marks(&head, &cut), [Some(LineMark::RemovedBelow), None]);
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
