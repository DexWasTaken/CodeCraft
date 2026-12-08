//! Git facts for the window: branch, changed files and per-line changes.
//! Runs the `git` command line; a folder that isn't a repository simply has no Git facts. This happens by
//! itself, so in a folder that isn't trusted nothing from the repository's own settings may run.
//! The one thing it writes is that a file moved (`moved`), with the same care.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::RwLock;

/// The folders the user trusts, as Git also reads files outside the project.
static TRUSTED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

pub fn set_trusted(folders: &[String]) {
    if let Ok(mut trusted) = TRUSTED.write() {
        *trusted = folders.iter().map(PathBuf::from).collect();
    }
}

fn is_trusted(dir: &Path) -> bool {
    TRUSTED.read().is_ok_and(|all| all.iter().any(|t| dir.starts_with(t)))
}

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

/// How much Git knows about a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It is in the last commit.
    Known,
    /// It was added to Git, but isn't in a commit yet.
    Added,
    /// Git doesn't keep it yet.
    New,
    /// Two versions of it have to be put together.
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: PathBuf,
    pub change: Change,
    pub kind: Kind,
    /// Something about it is ready for the next commit already.
    pub staged: bool,
}

/// Something that takes several steps and isn't finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Doing {
    /// What Git calls it.
    pub fn name(self) -> &'static str {
        match self {
            Doing::Merge => "merge",
            Doing::Rebase => "rebase",
            Doing::CherryPick => "cherry-pick",
            Doing::Revert => "revert",
        }
    }

    fn in_folder(git: &Path) -> Option<Doing> {
        let signs = [
            ("rebase-merge", Doing::Rebase),
            ("rebase-apply", Doing::Rebase),
            ("MERGE_HEAD", Doing::Merge),
            ("CHERRY_PICK_HEAD", Doing::CherryPick),
            ("REVERT_HEAD", Doing::Revert),
        ];
        signs.into_iter().find(|s| git.join(s.0).exists()).map(|s| s.1)
    }
}

#[derive(Debug, Default)]
pub struct Repo {
    pub top: PathBuf,
    pub branch: String,
    /// The branch on a remote that this one belongs to, such as `origin/main`.
    pub upstream: Option<String>,
    /// How many commits are only here, and only there as far as is known.
    pub ahead: usize,
    pub behind: usize,
    pub doing: Option<Doing>,
    /// What Git suggests as the message of the commit that finishes that.
    pub message: String,
    /// Changed files, in `git status` order.
    pub files: Vec<File>,
    by_path: HashMap<PathBuf, Change>,
}

impl Repo {
    /// Git facts for the repository holding `dir`, or `None` outside a repository or without git.
    pub fn load(dir: &Path) -> Option<Repo> {
        // No folder is open. Git would take the one the app was started in.
        if dir.as_os_str().is_empty() {
            return None;
        }
        let places = git(dir, &["rev-parse", "--show-toplevel", "--absolute-git-dir"])?;
        let mut places = places.lines().map(native);
        let (top, folder) = (places.next()?, places.next()?);
        let branch = git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .or_else(|| git(dir, &["rev-parse", "--short", "HEAD"]).map(|h| format!("{} (detached)", h.trim())))
            .map(|b| b.trim().to_owned())
            .unwrap_or_default();
        let mut args = vec!["status", "--porcelain=v1", "-z", "-uall", "--branch", "--ahead-behind", "--no-renames"];
        if !is_trusted(dir) {
            // Looking inside a submodule goes by the settings of that.
            args.push("--ignore-submodules=dirty");
        }
        // For the whole repository, also from a folder in it.
        let status = git(dir, &args).unwrap_or_default();
        let (head, status) = status.split_once('\0').unwrap_or_default();
        let (upstream, ahead, behind) = parse_branch(head);
        let files = parse_status(&top, status);
        let mut by_path = HashMap::new();
        for File { path, change, .. } in &files {
            by_path.insert(path.clone(), *change);
            for dir in path.ancestors().skip(1) {
                if !dir.starts_with(&top) {
                    break;
                }
                let merged = by_path.get(dir).map_or(*change, |c: &Change| c.merge(*change));
                by_path.insert(dir.to_path_buf(), merged);
            }
        }
        let doing = Doing::in_folder(&folder);
        let message = doing.and_then(|_| std::fs::read_to_string(folder.join("MERGE_MSG")).ok()).unwrap_or_default();
        let message: Vec<&str> = message.lines().filter(|l| !l.starts_with('#')).collect();
        Some(Repo {
            top,
            branch,
            upstream,
            ahead,
            behind,
            doing,
            message: message.join("\n").trim().to_owned(),
            files,
            by_path,
        })
    }

    /// The change for a file, or the strongest change inside a folder.
    pub fn change(&self, path: &Path) -> Option<Change> {
        self.by_path.get(path).copied()
    }

    pub fn count(&self, change: Change) -> usize {
        self.files.iter().filter(|f| f.change == change).count()
    }
}

/// The upstream branch, and how many commits ahead and behind, from a line such as
/// `## main...origin/main [ahead 1, behind 2]`.
fn parse_branch(line: &str) -> (Option<String>, usize, usize) {
    let Some((_, upstream)) = line.split_once("...") else { return (None, 0, 0) };
    let (upstream, rest) = upstream.split_once(" [").unwrap_or((upstream, ""));
    if rest.starts_with("gone") {
        return (None, 0, 0);
    }
    let count = |word: &str| {
        let number = rest.split_once(word).map(|r| r.1.chars().take_while(char::is_ascii_digit).collect::<String>());
        number.and_then(|n| n.parse().ok()).unwrap_or(0)
    };
    (Some(upstream.to_owned()), count("ahead "), count("behind "))
}

/// Parse the files in `git status --porcelain=v1 -z` output.
fn parse_status(top: &Path, out: &str) -> Vec<File> {
    let mut files = Vec::new();
    let mut entries = out.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let (code, path) = (entry.get(..2).unwrap_or(""), entry.get(3..).unwrap_or(""));
        let (change, kind) = match code {
            "??" => (Change::Added, Kind::New),
            "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU" => (Change::Modified, Kind::Conflict),
            c if c.contains('A') => (Change::Added, Kind::Added),
            c if c.contains('D') => (Change::Removed, Kind::Known),
            _ => (Change::Modified, Kind::Known),
        };
        if code.contains('R') || code.contains('C') {
            // A rename or copy is followed by its old path.
            entries.next();
        }
        files.push(File {
            path: top.join(native(path)),
            change,
            kind,
            staged: !code.starts_with([' ', '?']),
        });
    }
    files
}

/// A branch to switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// For one on a remote, with the name of that.
    pub name: String,
    pub remote: bool,
    /// When its last commit was made, such as `3 days ago`.
    pub age: String,
}

/// Every branch, those used last first and those that are only on a remote at the end.
pub fn branches(dir: &Path) -> Vec<Branch> {
    let format = "--format=%(refname)%00%(symref)%00%(committerdate:relative)";
    let out = git(dir, &["for-each-ref", "--sort=-committerdate", format, "refs/heads", "refs/remotes"]);
    parse_branches(&out.unwrap_or_default())
}

fn parse_branches(out: &str) -> Vec<Branch> {
    let mut all = Vec::new();
    for line in out.lines() {
        let mut parts = line.split('\0');
        let (Some(name), Some(link), Some(age)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // `origin/HEAD` is only another name for one of the others.
        if !link.is_empty() {
            continue;
        }
        let local = name.strip_prefix("refs/heads/");
        if let Some(short) = local.or(name.strip_prefix("refs/remotes/")) {
            all.push(Branch {
                name: short.to_owned(),
                remote: local.is_none(),
                age: age.to_owned(),
            });
        }
    }
    let here: Vec<String> = all.iter().filter(|b| !b.remote).map(|b| b.name.clone()).collect();
    all.retain(|b| !b.remote || b.name.split_once('/').is_none_or(|(_, name)| !here.iter().any(|h| h == name)));
    all.sort_by_key(|b| b.remote);
    all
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
    // A removed file can have been the last one in its folder.
    let dir = file.ancestors().skip(1).find(|d| d.is_dir())?;
    let name = file.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
    let text = git(dir, &["cat-file", "blob", &format!("HEAD:./{name}")])?;
    // Split like the editor does, so a final line break leaves an empty last line in both.
    Some(text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()).collect())
}

/// The lines that differ, as a range in `old` and the one in `new` that took its place. Texts with little in
/// common are compared only roughly, as an exact answer could take minutes.
pub fn differences(old: &[String], new: &[String]) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, old, new, Some(deadline));
    // Where an op starts on the other side can be off in `similar`, so only their lengths count.
    let mut all: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> = Vec::new();
    let (mut a, mut b) = (0, 0);
    for op in ops {
        let (from, to) = ((a, b), (a + op.old_range().len(), b + op.new_range().len()));
        (a, b) = to;
        if matches!(op, similar::DiffOp::Equal { .. }) {
            continue;
        }
        match all.last_mut() {
            Some((old, new)) if (old.end, new.end) == from => (old.end, new.end) = to,
            _ => all.push((from.0..to.0, from.1..to.1)),
        }
    }
    all
}

/// Per-line marks for `current` against the committed `head` lines.
pub fn line_marks(head: &[String], current: &[String]) -> Vec<Option<LineMark>> {
    let mut marks = vec![None; current.len()];
    let mut mark = |range: std::ops::Range<usize>, m: LineMark| {
        for i in range {
            if let Some(slot) = marks.get_mut(i) {
                *slot = Some(m);
            }
        }
    };
    for (old, new) in differences(head, current) {
        match () {
            () if new.is_empty() => mark(new.start.saturating_sub(1)..new.start.max(1), LineMark::RemovedBelow),
            () if old.is_empty() => mark(new, LineMark::Added),
            () => mark(new, LineMark::Modified),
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

/// Tell Git that the file or folder `old` is now `new`, so that a commit takes the whole move. Only the
/// index changes: nothing is added, and what Git doesn't keep stays that way.
pub fn moved(old: &Path, new: &Path) -> Result<(), String> {
    // The folder it was in and the one it is in now, as Git names them. Both are there.
    let place = |path: &Path| {
        let out = git(path.parent()?, &["rev-parse", "--show-toplevel", "--show-prefix"])?;
        let mut lines = out.lines();
        let (top, prefix) = (lines.next()?, lines.next().unwrap_or_default());
        Some((native(top), format!("{prefix}{}", path.file_name()?.to_string_lossy())))
    };
    let (Some((top, was)), Some((other, now))) = (place(old), place(new)) else {
        return Ok(());
    };
    if top != other {
        return Ok(());
    }
    let kept = git(&top, &["--literal-pathspecs", "ls-files", "--stage", "-z", "--", &was]).unwrap_or_default();
    let input = index_moves(&kept, &was, &now)?;
    if input.is_empty() {
        return Ok(());
    }
    let mut cmd = command(&top);
    cmd.args(["update-index", "-z", "--index-info"]).stdin(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if out.status.success() { Ok(()) } else { Err(said) }
}

/// What `update-index --index-info` has to hear to move the entries that `ls-files --stage` listed.
fn index_moves(kept: &str, was: &str, now: &str) -> Result<String, String> {
    let (mut gone, mut come) = (String::new(), String::new());
    for entry in kept.split('\0').filter(|e| !e.is_empty()) {
        let Some((about, path)) = entry.split_once('\t') else { continue };
        let mut about = about.split(' ');
        let (Some(mode), Some(hash), Some(stage)) = (about.next(), about.next(), about.next()) else {
            continue;
        };
        let Some(rest) = path.strip_prefix(was).filter(|r| r.is_empty() || r.starts_with('/')) else {
            continue;
        };
        if stage != "0" {
            return Err(format!("{path} has a merge conflict."));
        }
        // A repository inside this one stays as it is: moving it takes more than its entry.
        if mode != "160000" {
            gone.push_str(&format!("0 {}\t{path}\0", "0".repeat(hash.len())));
            come.push_str(&format!("{mode} {hash}\t{now}{rest}\0"));
        }
    }
    // All the old ones first, as a new name can differ only in its letters.
    Ok(gone + &come)
}

/// A Git command that runs nothing of a repository that isn't trusted.
fn command(dir: &Path) -> Command {
    let mut cmd = reader(dir);
    if !is_trusted(dir) {
        harmless(&mut cmd, dir);
    }
    cmd
}

/// Ask Git something without changing anything.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    said(command(dir).args(args))
}

fn reader(dir: &Path) -> Command {
    let mut cmd = crate::setup::quiet(Path::new("git"));
    // Without the first, `git status` rewrites the index, which the folder watcher would see as a change.
    cmd.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").arg("-C").arg(dir);
    cmd
}

fn said(cmd: &mut Command) -> Option<String> {
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Turn off the programs that a repository's own settings can make Git run while it reads: a file monitor,
/// hooks, filters, and whatever fetches files that aren't there yet.
fn harmless(cmd: &mut Command, dir: &Path) {
    let mut off = vec![("core.fsmonitor".to_owned(), "false"), ("core.hooksPath".to_owned(), "/dev/null")];
    // Listing settings runs nothing. The user's own filters, such as those of LFS, stay.
    let filters = said(reader(dir).args(["config", "--show-scope", "--name-only", "-z", "--get-regexp", r"^filter\."]));
    let filters = filters.unwrap_or_default();
    let mut parts = filters.split('\0');
    while let (Some(scope), Some(key)) = (parts.next(), parts.next()) {
        let Some((filter, _)) = key.rsplit_once('.').filter(|_| !matches!(scope, "system" | "global")) else {
            continue;
        };
        for (setting, value) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            off.push((format!("{filter}.{setting}"), value));
        }
    }
    for (i, (key, value)) in off.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key).env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    cmd.env("GIT_CONFIG_COUNT", off.len().to_string()).env("GIT_NO_LAZY_FETCH", "1");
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
        let files = parse_status(top, " M a.rs\0?? b.rs\0D  c.rs\0R  d.rs\0old.rs\0A  e.rs\0UU f.rs\0UD g.rs\0");
        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.file_name().unwrap().to_str().unwrap(), f.change, f.kind, f.staged))
            .collect();
        assert_eq!(
            got,
            [
                ("a.rs", Change::Modified, Kind::Known, false),
                ("b.rs", Change::Added, Kind::New, false),
                ("c.rs", Change::Removed, Kind::Known, true),
                ("d.rs", Change::Modified, Kind::Known, true),
                ("e.rs", Change::Added, Kind::Added, true),
                ("f.rs", Change::Modified, Kind::Conflict, true),
                ("g.rs", Change::Modified, Kind::Conflict, true),
            ]
        );
    }

    #[test]
    fn the_branch_line_says_how_far_the_remote_is() {
        let on = Some("origin/main".to_owned());
        assert_eq!(parse_branch("## main...origin/main [ahead 1, behind 12]"), (on.clone(), 1, 12));
        assert_eq!(parse_branch("## main...origin/main [behind 2]"), (on.clone(), 0, 2));
        assert_eq!(parse_branch("## main...origin/main"), (on, 0, 0));
        assert_eq!(parse_branch("## main...origin/main [gone]"), (None, 0, 0));
        assert_eq!(parse_branch("## No commits yet on main"), (None, 0, 0));
    }

    #[test]
    fn remote_branches_are_listed_once_they_are_not_here() {
        let out = "refs/remotes/origin/HEAD\0refs/remotes/origin/main\x001 day ago\nrefs/remotes/origin/main\0\x001 day ago\n\
                   refs/remotes/origin/fix/a\0\x002 days ago\nrefs/heads/main\0\x003 days ago\n";
        let got: Vec<_> = parse_branches(out).into_iter().map(|b| (b.name, b.remote, b.age)).collect();
        assert_eq!(
            got,
            [
                ("main".to_owned(), false, "3 days ago".to_owned()),
                ("origin/fix/a".to_owned(), true, "2 days ago".to_owned())
            ]
        );
    }

    #[test]
    fn a_repository_that_is_not_trusted_runs_nothing() {
        let dir = std::env::temp_dir().join(format!("codecraft-git-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| assert!(reader(&dir).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.com"]);
        std::fs::write(dir.join(".gitattributes"), "*.txt filter=x.y\n").unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        run(&["add", "."]);
        run(&["-c", "commit.gpgSign=false", "commit", "-q", "-m", "one"]);
        run(&["config", "filter.x.y.clean", "touch ran; cat"]);
        run(&["config", "filter.x.y.required", "true"]);
        run(&["config", "core.fsmonitor", "touch ran; false"]);
        // As long as before, so Git has to look inside.
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        let repo = Repo::load(&dir).unwrap();
        assert_eq!(repo.files.len(), 1, "{:?}", repo.files);
        assert!(files(&dir).is_some() && head_lines(&dir.join("a.txt")).is_some());
        assert!(!dir.join("ran").exists());
        // The check itself works.
        let _ = reader(&dir).arg("status").output();
        assert!(dir.join("ran").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_move_is_told_to_git_without_running_anything() {
        let dir = std::env::temp_dir().join(format!("codecraft-git-moved-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("old [1]")).unwrap();
        let run = |args: &[&str]| assert!(reader(&dir).args(args).output().unwrap().status.success(), "{args:?}");
        run(&["init", "-q"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.com"]);
        std::fs::write(dir.join("old [1]").join("a.txt"), "one\n").unwrap();
        run(&["add", "."]);
        run(&["-c", "commit.gpgSign=false", "commit", "-q", "-m", "one"]);
        run(&["config", "core.fsmonitor", "touch ran; false"]);
        std::fs::write(dir.join(".git/hooks/post-index-change"), "#!/bin/sh\ntouch ran\n").unwrap();
        std::fs::write(dir.join("old [1]").join("new.txt"), "two\n").unwrap();
        std::fs::rename(dir.join("old [1]"), dir.join("new")).unwrap();
        moved(&dir.join("old [1]"), &dir.join("new")).unwrap();
        assert!(!dir.join("ran").exists());
        let status = said(command(&dir).args(["status", "--porcelain", "-uall", "--no-renames"])).unwrap();
        // The file Git didn't keep is still new.
        assert_eq!(status, "A  new/a.txt\nD  \"old [1]/a.txt\"\n?? new/new.txt\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_entries_of_what_moved_are_moved() {
        let kept = "100644 ab 0\ta\x00100755 cd 0\ta/b\x00100644 ef 0\tab\x00";
        assert_eq!(index_moves(kept, "a", "z").unwrap(), "0 00\ta\x000 00\ta/b\x00100644 ab\tz\x00100755 cd\tz/b\0");
        assert!(index_moves("100644 ab 2\ta\0", "a", "z").is_err());
    }
}
