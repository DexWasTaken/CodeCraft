//! Git work that the user asks for: commit, push, pull, fetch, branches and undoing changes. Each runs the
//! `git` command line on its own thread, never asks for anything in a terminal nobody can see, and says in
//! plain words what went wrong. Uncommitted work is never stashed or overwritten.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use crate::git::{Doing, File, Kind};
use crate::setup::quiet;

/// Something to do.
#[derive(Clone, Debug)]
pub enum Task {
    Commit {
        message: String,
        files: Vec<File>,
        /// What this finishes. Then everything that is ready goes along.
        doing: Option<Doing>,
        push: bool,
    },
    /// With a remote, as a new branch there.
    Push(Option<String>),
    Pull,
    Fetch,
    /// To a branch that is here, or one that is only on a remote.
    Switch {
        name: String,
        remote: bool,
    },
    Create(String),
    Delete {
        name: String,
        force: bool,
    },
    /// Put files back to how they were in the last commit. New ones go to the recycle bin.
    Undo(Vec<File>),
    /// Go back to how it was before a merge and the like.
    Cancel(Doing),
}

impl Task {
    /// What to show while it runs.
    pub fn label(&self) -> &'static str {
        match self {
            Task::Commit { .. } => "Committing…",
            Task::Push(_) => "Pushing…",
            Task::Pull => "Pulling…",
            Task::Fetch => "Fetching…",
            Task::Switch { .. } | Task::Create(_) => "Switching…",
            Task::Delete { .. } => "Deleting the branch…",
            Task::Undo(_) => "Undoing…",
            Task::Cancel(_) => "Going back…",
        }
    }

    /// Whether it can be stopped halfway. It may wait for the network, a sign-in or a hook.
    pub fn can_stop(&self) -> bool {
        matches!(self, Task::Commit { .. } | Task::Push(_) | Task::Pull | Task::Fetch)
    }
}

/// What to do about something that went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Pull,
    /// Push the branch to this remote as a new one.
    Publish {
        branch: String,
        remote: String,
    },
    /// Delete a branch although it has commits that nothing else has.
    Delete(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub text: String,
    pub next: Option<Next>,
    /// The commit was made. Only what came after it went wrong.
    pub committed: bool,
}

impl Trouble {
    fn new(text: impl Into<String>) -> Trouble {
        Trouble {
            text: text.into(),
            next: None,
            committed: false,
        }
    }
}

pub type Outcome = Result<String, Trouble>;

/// A task that runs.
pub struct Job {
    pub task: Task,
    pub since: Instant,
    rx: mpsc::Receiver<Outcome>,
    stop: Arc<Stop>,
}

#[derive(Default)]
struct Stop {
    now: AtomicBool,
    /// The `git` that runs, or 0.
    program: AtomicU32,
}

impl Job {
    /// Start a task in the repository at `top`.
    pub fn start(top: &Path, task: Task, ctx: &egui::Context) -> Job {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(Stop::default());
        let work = Work {
            top: top.to_path_buf(),
            stop: stop.clone(),
        };
        let (what, ctx) = (task.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work.run(&what));
            ctx.request_repaint();
        });
        Job {
            task,
            since: Instant::now(),
            rx,
            stop,
        }
    }

    /// How it ended, once it did.
    pub fn done(&self) -> Option<Outcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(Trouble::new("This stopped halfway."))),
        }
    }

    pub fn stop(&self) {
        self.stop.now.store(true, Ordering::SeqCst);
        let program = self.stop.program.load(Ordering::SeqCst);
        if program != 0 {
            codecraft_terminal::end_tree(program);
        }
    }
}

struct Work {
    top: PathBuf,
    stop: Arc<Stop>,
}

impl Work {
    fn run(&self, task: &Task) -> Outcome {
        match task {
            Task::Commit { message, files, doing, push } => {
                let note = self.commit(message, files, *doing)?;
                if !push {
                    return Ok(note);
                }
                let pushed = self.push(None).map_err(|t| Trouble { committed: true, ..t })?;
                Ok(format!("{note} {pushed}"))
            }
            Task::Push(remote) => self.push(remote.as_deref()),
            Task::Pull => self.pull(),
            Task::Fetch => self.fetch(),
            Task::Switch { name, remote } => self.switch(name, *remote),
            Task::Create(name) => self.create(name),
            Task::Delete { name, force } => self.delete(name, *force),
            Task::Undo(files) => self.undo(files),
            Task::Cancel(doing) => {
                self.git(&[doing.name(), "--abort"])?;
                Ok(format!("The {} was cancelled.", doing.name()))
            }
        }
    }

    /// Run `git` and return what it printed, or explain why it failed.
    fn git(&self, args: &[&str]) -> Outcome {
        self.git_with(args, "")
    }

    fn git_with(&self, args: &[&str], input: &str) -> Outcome {
        self.call(args, input, &[]).map_err(|said| explain(&said))
    }

    /// Run `git`. Both sides are all it printed.
    fn call(&self, args: &[&str], input: &str, env: &[(&str, String)]) -> Result<String, String> {
        if self.stop.now.load(Ordering::SeqCst) {
            return Err(STOPPED.to_owned());
        }
        let mut cmd = quiet(Path::new("git"));
        cmd.current_dir(&self.top).args(["-c", "core.quotePath=false"]).args(args);
        // A window to sign in can still open. These would wait for keys that nobody can press.
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", ":").env("SSH_ASKPASS_REQUIRE", "force");
        // What it says is read below.
        cmd.env("LC_ALL", "C.UTF-8").env("LANGUAGE", "C");
        cmd.envs(env.iter().map(|(k, v)| (k, v)));
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let missing = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => "Git wasn't found. Install it and restart CodeCraft.".to_owned(),
            _ => e.to_string(),
        };
        let mut child = cmd.spawn().map_err(missing)?;
        self.stop.program.store(child.id(), Ordering::SeqCst);
        if self.stop.now.load(Ordering::SeqCst) {
            codecraft_terminal::end_tree(child.id());
        }
        if let Some(mut stdin) = child.stdin.take() {
            // It may not want any of it.
            let _ = stdin.write_all(input.as_bytes());
        }
        let out = child.wait_with_output();
        self.stop.program.store(0, Ordering::SeqCst);
        let out = out.map_err(|e| e.to_string())?;
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.status.success() {
            return Ok(said);
        }
        if self.stop.now.load(Ordering::SeqCst) {
            return Err(STOPPED.to_owned());
        }
        Err(format!("{}\n{said}", String::from_utf8_lossy(&out.stderr)))
    }

    /// Like `git`, for what talks to a remote.
    fn far(&self, args: &[&str]) -> Outcome {
        let own = std::env::var("GIT_SSH_COMMAND").ok().filter(|c| !c.trim().is_empty());
        let own = own.or_else(|| self.setting("core.sshCommand"));
        let own = own.or_else(|| Some(format!("\"{}\"", std::env::var("GIT_SSH").ok()?.replace('\\', "/"))));
        let ssh = silent_ssh(&own.unwrap_or_else(|| "ssh".to_owned()));
        self.call(args, "", &[("GIT_SSH_COMMAND", ssh)]).map_err(|said| explain(&said))
    }

    fn setting(&self, key: &str) -> Option<String> {
        let value = self.call(&["config", "--get", key], "", &[]).ok()?;
        Some(value.trim().to_owned()).filter(|v| !v.is_empty())
    }

    fn branch(&self) -> Result<String, Trouble> {
        let name = self.call(&["symbolic-ref", "--quiet", "--short", "HEAD"], "", &[]);
        let name = name.map_err(|_| Trouble::new("You aren't on a branch. Switch to one first, or make a new one here."))?;
        Ok(name.trim().to_owned())
    }

    /// The branch on a remote that the current one belongs to.
    fn upstream(&self) -> Option<String> {
        let name = self.call(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], "", &[]);
        Some(name.ok()?.trim().to_owned())
    }

    /// Run `git` for these files, which go through a file as there can be too many for a command line.
    fn with_files(&self, args: &[&str], files: &[&File], input: &str) -> Outcome {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("codecraft-files-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let list = std::env::temp_dir().join(name);
        let mut text = String::new();
        for file in files {
            let path = file.path.strip_prefix(&self.top).unwrap_or(&file.path);
            // Without this, `[id].tsx` also means `i.tsx`.
            text += &format!(":(top,literal){}\0", path.to_string_lossy().replace('\\', "/"));
        }
        std::fs::write(&list, text).map_err(|e| Trouble::new(e.to_string()))?;
        let from = format!("--pathspec-from-file={}", list.display());
        let done = self.git_with(&[args, &[from.as_str(), "--pathspec-file-nul"]].concat(), input);
        let _ = std::fs::remove_file(&list);
        done
    }

    /// Commit just these files, whatever else is ready to be committed.
    fn commit(&self, message: &str, files: &[File], doing: Option<Doing>) -> Outcome {
        let all: Vec<&File> = files.iter().collect();
        if let Some(file) = files.iter().find(|f| f.kind == Kind::Conflict && has_marks(&f.path)) {
            let name = file.path.file_name().unwrap_or_default().to_string_lossy();
            return Err(Trouble::new(format!(
                "{name} still has conflict marks. Choose between the lines from <<<<<<< to >>>>>>>, and remove those marks."
            )));
        }
        let args = ["commit", "--quiet", "--cleanup=whitespace", "--file=-"];
        if let Some(doing) = doing {
            if !all.is_empty() {
                self.with_files(&["add", "--all"], &all, "")?;
            }
            if doing == Doing::Rebase {
                self.git(&["rebase", "--continue"])?;
                return Ok("The rebase went on.".to_owned());
            }
            self.git_with(&args, message)?;
            return Ok(format!("The {} is finished.", doing.name()));
        }
        let new: Vec<&File> = files.iter().filter(|f| f.kind == Kind::New).collect();
        if !new.is_empty() {
            self.with_files(&["add"], &new, "")?;
        }
        let done = self.with_files(&[args.as_slice(), &["--only"]].concat(), &all, message);
        if done.is_err() && !new.is_empty() {
            // They were not Git's before this.
            let after = Work {
                top: self.top.clone(),
                stop: Arc::default(),
            };
            let _ = after.with_files(&["rm", "--cached", "--quiet", "--force"], &new, "");
        }
        done?;
        Ok(format!("Committed {}.", count(files.len(), "file")))
    }

    fn push(&self, to: Option<&str>) -> Outcome {
        let branch = self.branch()?;
        if let Some(remote) = to {
            self.far(&["push", "--set-upstream", remote, "HEAD"])?;
            return Ok(format!("Pushed {branch} to {remote}."));
        }
        let upstream = self.upstream();
        let simple = self.setting("push.default").is_none_or(|d| d == "simple");
        let same = upstream.as_ref().is_some_and(|u| u.split_once('/').is_some_and(|(_, name)| name == branch));
        let auto = self.setting("push.autoSetupRemote").as_deref() == Some("true");
        if (upstream.is_none() && !auto) || (upstream.is_some() && simple && !same) {
            let remote = self.remote()?;
            return Err(Trouble {
                next: Some(Next::Publish {
                    branch: branch.clone(),
                    remote: remote.clone(),
                }),
                ..Trouble::new(format!("{branch} isn't on {remote} yet."))
            });
        }
        let ahead = self.call(&["rev-list", "--count", "@{upstream}..HEAD"], "", &[]);
        let ahead: Option<usize> = ahead.ok().and_then(|n| n.trim().parse().ok());
        self.far(&["push"])?;
        Ok(match ahead {
            Some(0) => "There was nothing to push.".to_owned(),
            Some(n) => format!("Pushed {}.", count(n, "commit")),
            None => format!("Pushed {branch}."),
        })
    }

    /// Where a new branch goes.
    fn remote(&self) -> Result<String, Trouble> {
        let all = self.git(&["remote"])?;
        let all: Vec<&str> = all.lines().collect();
        let main = all.iter().find(|r| **r == "origin").or(all.first());
        main.map(|r| (*r).to_owned()).ok_or_else(|| Trouble::new(NO_REMOTE))
    }

    fn fetch(&self) -> Outcome {
        self.remote()?;
        self.far(&["fetch"])?;
        let behind = self.call(&["rev-list", "--count", "HEAD..@{upstream}"], "", &[]);
        Ok(match behind.ok().and_then(|n| n.trim().parse().ok()) {
            Some(0) => "Fetched. There is nothing new for this branch.".to_owned(),
            Some(n) => format!("Fetched. Pull to get {}.", count(n, "new commit")),
            None => "Fetched.".to_owned(),
        })
    }

    /// Get new commits. When both sides have some they are merged, unless Git is set up to rebase.
    fn pull(&self) -> Outcome {
        let branch = self.branch()?;
        self.remote()?;
        self.far(&["fetch"])?;
        if self.upstream().is_none() {
            return Err(Trouble::new(format!(
                "{branch} has no branch on a remote to pull from. Push it first, and from then on they belong together."
            )));
        }
        let counts = self.git(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])?;
        let mut counts = counts.split_whitespace().map(|n| n.parse().unwrap_or(0));
        let (ahead, behind): (usize, usize) = (counts.next().unwrap_or(0), counts.next().unwrap_or(0));
        if behind == 0 {
            return Ok("Already up to date.".to_owned());
        }
        let rebase = self.setting(&format!("branch.{branch}.rebase")).or_else(|| self.setting("pull.rebase"));
        // All the ways to say no in Git's settings.
        let rebase = rebase.filter(|r| !["false", "no", "off", "0"].contains(&r.to_lowercase().as_str()));
        let lost = self.in_the_way(ahead > 0, rebase.is_some())?;
        if !lost.is_empty() {
            return Err(in_the_way(&lost));
        }
        match rebase.as_deref() {
            _ if ahead == 0 => self.git(&["merge", "--ff-only", "--no-overwrite-ignore", "@{upstream}"])?,
            Some("merges") => self.git(&["rebase", "--rebase-merges", "@{upstream}"])?,
            Some(_) => self.git(&["rebase", "@{upstream}"])?,
            _ if self.setting("pull.ff").as_deref() == Some("only") => {
                return Err(Trouble::new(
                    "You and the remote both have new commits, and your Git settings don't allow a merge (pull.ff is only).",
                ));
            }
            _ => self.git(&["merge", "--no-edit", "--no-overwrite-ignore", "@{upstream}"])?,
        };
        Ok(format!("Pulled {}.", count(behind, "commit")))
    }

    /// The files a pull would write over that aren't Git's, such as an ignored `.env`. Git only looks after
    /// those when there is nothing to merge or rebase. `ahead` is whether there are commits here to keep.
    fn in_the_way(&self, ahead: bool, rebase: bool) -> Result<Vec<String>, Trouble> {
        let mut written = String::new();
        let differs = |to: &str| {
            self.git(&[
                "diff",
                "--no-ext-diff",
                "--name-only",
                "--no-renames",
                "--diff-filter=d",
                "-z",
                "HEAD",
                to,
                "--",
            ])
        };
        if ahead {
            // A merge leaves alone what only this side removed. A Git without `merge-tree` can't tell.
            written += &differs(self.merged().as_deref().unwrap_or("@{upstream}"))?;
        }
        if !ahead || rebase {
            written += &differs("@{upstream}")?;
        }
        if ahead && rebase {
            // Every commit is made again, also one with a file that a later one removed.
            written += &self.git(&[
                "log",
                "--no-ext-diff",
                "--format=",
                "--name-only",
                "--no-renames",
                "-m",
                "-z",
                "@{upstream}..HEAD",
                "--",
            ])?;
        }
        let known = Known::new(&self.git(&["ls-files", "-z"])?, self.setting("core.ignoreCase").as_deref() == Some("true"));
        let written: BTreeSet<&str> = written.split('\0').map(|f| f.trim_start_matches('\n')).filter(|f| !f.is_empty()).collect();
        let lost: BTreeSet<String> = written.into_iter().flat_map(|file| known.lost(&self.top, file)).collect();
        Ok(lost.into_iter().collect())
    }

    /// What a merge with the remote makes of all files, as a tree. Nothing outside `.git` changes.
    fn merged(&self) -> Option<String> {
        let said = self.call(&["merge-tree", "--write-tree", "--no-messages", "HEAD", "@{upstream}"], "", &[]);
        // With conflicts it fails, but still says which tree.
        let said = said.unwrap_or_else(|e| e);
        let tree = said.lines().find(|l| l.len() >= 40 && l.chars().all(|c| c.is_ascii_hexdigit()));
        tree.map(str::to_owned)
    }

    fn switch(&self, name: &str, remote: bool) -> Outcome {
        // Git would replace a file it ignores, such as `.env`, without a word.
        let args = ["switch", "--quiet", "--no-overwrite-ignore"];
        let to: &[&str] = if remote { &["--track", name] } else { &[name] };
        self.git(&[args.as_slice(), to].concat())?;
        Ok(format!("Switched to {}.{}", self.branch()?, self.came_along()))
    }

    fn create(&self, name: &str) -> Outcome {
        if name.starts_with('-') {
            return Err(Trouble::new("A branch can't start with a dash."));
        }
        self.git(&["switch", "--quiet", "--create", name])?;
        Ok(format!("Made {name}.{}", self.came_along()))
    }

    fn came_along(&self) -> &'static str {
        let status = self.call(&["status", "--porcelain"], "", &[]);
        let dirty = status.is_ok_and(|s| !s.trim().is_empty());
        if dirty { " Your uncommitted changes came along." } else { "" }
    }

    fn delete(&self, name: &str, force: bool) -> Outcome {
        let last = self.call(&["rev-parse", "--short", &format!("refs/heads/{name}")], "", &[]).unwrap_or_default();
        let how = if force { "-D" } else { "-d" };
        match self.call(&["branch", "--quiet", how, "--", name], "", &[]) {
            Ok(_) => Ok(format!("Deleted {name}. Its last commit was {}.", last.trim())),
            Err(said) if said.contains("not fully merged") => Err(Trouble {
                next: Some(Next::Delete(name.to_owned())),
                ..Trouble::new(format!("{name} has commits that aren't merged."))
            }),
            Err(said) => Err(explain(&said)),
        }
    }

    fn undo(&self, files: &[File]) -> Outcome {
        let known: Vec<&File> = files.iter().filter(|f| f.kind == Kind::Known).collect();
        if !known.is_empty() {
            self.with_files(&["checkout", "--quiet", "HEAD"], &known, "")?;
        }
        let gone: Vec<&File> = files.iter().filter(|f| matches!(f.kind, Kind::New | Kind::Added)).collect();
        for file in gone.iter().filter(|f| f.path.exists()) {
            let moved = trash::delete(&file.path);
            moved.map_err(|e| Trouble::new(format!("{} couldn't go to the recycle bin: {e}", file.path.display())))?;
        }
        let added: Vec<&File> = gone.into_iter().filter(|f| f.kind == Kind::Added).collect();
        if !added.is_empty() {
            self.with_files(&["rm", "--cached", "--quiet", "--force"], &added, "")?;
        }
        Ok(format!("Undid the changes in {}.", count(files.len(), "file")))
    }
}

/// The files that are Git's, so it looks after changes in them itself.
struct Known {
    files: BTreeSet<String>,
    /// `A` and `a` are the same file here.
    any_case: bool,
}

impl Known {
    fn new(listed: &str, any_case: bool) -> Known {
        let mut known = Known {
            files: BTreeSet::new(),
            any_case,
        };
        known.files = listed.split('\0').filter(|f| !f.is_empty()).map(|f| known.key(f)).collect();
        known
    }

    fn key(&self, file: &str) -> String {
        if self.any_case { file.to_lowercase() } else { file.to_owned() }
    }

    /// What isn't Git's and would be gone once `file` is written: the file that is there now, what is in a
    /// folder with that name, or a file where it needs a folder.
    fn lost(&self, top: &Path, file: &str) -> Vec<String> {
        if self.files.contains(&self.key(file)) {
            return Vec::new();
        }
        let mut at = file;
        loop {
            match top.join(at).symlink_metadata() {
                Ok(found) if found.is_dir() => return if at == file { self.inside(top, at) } else { Vec::new() },
                Ok(_) if self.files.contains(&self.key(at)) => return Vec::new(),
                Ok(_) => return vec![at.to_owned()],
                Err(_) => {}
            }
            let Some((folder, _)) = at.rsplit_once('/') else { return Vec::new() };
            at = folder;
        }
    }

    /// What isn't Git's in a folder. One with nothing of Git is named as a whole.
    fn inside(&self, top: &Path, folder: &str) -> Vec<String> {
        let start = self.key(&format!("{folder}/"));
        let shared = self.files.range(start.clone()..).next().is_some_and(|f| f.starts_with(&start));
        let mut lost = Vec::new();
        for entry in std::fs::read_dir(top.join(folder)).into_iter().flatten().flatten() {
            let name = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                lost.extend(self.inside(top, &name));
            } else if !self.files.contains(&self.key(&name)) {
                lost.push(name);
            }
            if !shared && !lost.is_empty() {
                return vec![format!("{folder}/")];
            }
        }
        lost
    }
}

/// Say which files stop a pull.
fn in_the_way(files: &[String]) -> Trouble {
    const MOST: usize = 20;
    let (what, it, is) = if files.len() == 1 {
        ("this file", "it", "It isn't")
    } else {
        ("these files", "them", "They aren't")
    };
    let mut list = files.iter().take(MOST).cloned().collect::<Vec<_>>().join("\n");
    if files.len() > MOST {
        list += &format!("\nand {} more", files.len() - MOST);
    }
    Trouble::new(format!(
        "Nothing was pulled, as that would overwrite {what} for good:\n{list}\n{is} in Git. Move {it} out of the project, pull, and put back what you need."
    ))
}

const STOPPED: &str = "Stopped.";
const NO_REMOTE: &str = "This repository has no remote yet. Add one in the terminal: git remote add origin <address>";

pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Whether a file has lines that Git put in to show a conflict.
fn has_marks(path: &Path) -> bool {
    let text = std::fs::read(path).unwrap_or_default();
    text.split(|b| *b == b'\n').any(|l| l.starts_with(b"<<<<<<< ") || l.starts_with(b">>>>>>> "))
}

/// An ssh command that fails instead of asking for a password or about a new server, as there is nowhere to
/// answer. Keys in an agent still work.
fn silent_ssh(command: &str) -> String {
    let plink = command.to_ascii_lowercase().contains("plink");
    format!("{command} {}", if plink { "-batch" } else { "-o BatchMode=yes" })
}

/// Say in plain words why Git failed, from all it printed.
fn explain(said: &str) -> Trouble {
    let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let text = match () {
        () if has(&["(fetch first)", "(non-fast-forward)"]) => {
            return Trouble {
                next: Some(Next::Pull),
                ..Trouble::new("The remote has commits that you don't have yet. Pull first, then push again.")
            };
        }
        () if has(&["would be overwritten by"]) => {
            let files: Vec<&str> = said.lines().filter(|l| l.starts_with('\t')).map(str::trim).collect();
            return Trouble::new(format!(
                "Nothing was changed, as this would overwrite your own version of {}. Commit it, or undo or move it, and try again.",
                some(&files)
            ));
        }
        () if has(&["You have unstaged changes", "Your index contains uncommitted changes", "cannot rebase:"]) => {
            "Commit or undo your changes first. Git is set up to rebase when pulling, and that needs a clean start."
        }
        () if has(&["CONFLICT", "could not apply", "Automatic merge failed", "you need to resolve"]) => {
            "Both sides changed the same lines. Choose between them in the files with a conflict, then commit to finish."
        }
        () if has(&["Host key verification failed", "host key is not cached"]) => {
            "This server is new to SSH on this computer. Run git fetch in the terminal once, and check and accept its key there."
        }
        () if has(&["Permission denied (", "No supported authentication methods"]) => {
            "The server didn't accept your SSH key. If the key has a passphrase, add it to the SSH agent first (ssh-add)."
        }
        () if has(&[
            "terminal prompts disabled",
            "Authentication failed",
            "could not read Username",
            "could not read Password",
            "unable to get password",
            "The requested URL returned error: 401",
        ]) =>
        {
            "Signing in to the remote didn't work. Run git fetch in the terminal once to sign in, then try again."
        }
        () if has(&["The requested URL returned error: 403"]) => "Your account isn't allowed to do this on the remote.",
        () if has(&["Repository not found", "does not appear to be a git repository"]) => {
            "The remote repository wasn't found. Its address may be wrong, or your account can't see it."
        }
        () if has(&[
            "Could not resolve host",
            "Failed to connect",
            "Connection timed out",
            "Connection refused",
            "Could not connect",
        ]) =>
        {
            "The remote can't be reached. Check your connection and try again."
        }
        () if has(&["Please tell me who you are", "unable to auto-detect email", "empty ident name"]) => {
            "Git doesn't know who you are yet. Run these in the terminal: git config --global user.name \"Your name\" \
             and git config --global user.email \"you@example.com\""
        }
        () if has(&["index.lock"]) => "Git is busy in another program. If it isn't, one was cut off halfway: delete index.lock in the .git folder.",
        () if has(&["nothing to commit", "nothing added to commit", "no changes added to commit"]) => "There is nothing to commit in the files you picked.",
        () => return Trouble::new(clean(said)),
    };
    Trouble::new(text)
}

/// A few names, and how many more there are.
fn some(files: &[&str]) -> String {
    let shown = files.iter().take(4).copied().collect::<Vec<_>>().join(", ");
    match files.len().saturating_sub(4) {
        0 if shown.is_empty() => "some files".to_owned(),
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// What Git or a hook printed, without what is only noise. The end is what matters when it is a lot.
fn clean(said: &str) -> String {
    let noise = ["hint:", "warning: in the working copy of", "To ", "error: failed to push"];
    let lines = said
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty() && !noise.iter().any(|n| l.starts_with(n)));
    let lines: Vec<&str> = lines.map(|l| l.strip_prefix("fatal: ").or(l.strip_prefix("error: ")).unwrap_or(l)).collect();
    let lines = &lines[lines.len().saturating_sub(60)..];
    if lines.is_empty() {
        "Git failed without saying why.".to_owned()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Change, Repo};

    /// A folder with a remote and two copies of it.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Place {
            let dir = std::env::temp_dir().join(format!("codecraft-vcs-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let place = Place(dir);
            let all = place.work("");
            all.git(&["init", "--quiet", "--bare", "--initial-branch=main", "remote"]).unwrap();
            for name in ["one", "two"] {
                all.git(&["clone", "--quiet", "remote", name]).unwrap();
                let settings = [
                    ("user.name", "Test"),
                    ("user.email", "test@example.com"),
                    ("commit.gpgSign", "false"),
                    ("core.autocrlf", "false"),
                    ("pull.rebase", "false"),
                ];
                for (key, value) in settings {
                    place.work(name).git(&["config", key, value]).unwrap();
                }
            }
            place
        }

        fn work(&self, name: &str) -> Work {
            Work {
                top: self.0.join(name),
                stop: Arc::default(),
            }
        }

        /// The same first commit on both sides.
        fn started(name: &str) -> Place {
            let place = Place::new(name);
            let one = place.work("one");
            one.write("a.txt", "a\nb\nc\n");
            one.write("b.txt", "b\n");
            one.all("first").unwrap();
            assert_eq!(one.push(Some("origin")).unwrap(), "Pushed main to origin.");
            place.work("two").pull_first();
            place
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Work {
        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.top.join(name), text).unwrap();
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.top.join(name)).unwrap_or_else(|_| "gone".to_owned())
        }

        fn files(&self) -> Vec<File> {
            Repo::load(&self.top).unwrap().files
        }

        fn status(&self) -> String {
            let out = self.git(&["status", "--porcelain", "-uall"]).unwrap();
            out.lines().collect::<Vec<_>>().join("|")
        }

        fn all(&self, message: &str) -> Outcome {
            self.commit(message, &self.files(), None)
        }

        fn only(&self, message: &str, names: &[&str]) -> Outcome {
            let mut files = self.files();
            files.retain(|f| names.iter().any(|n| f.path == self.top.join(n)));
            assert_eq!(files.len(), names.len());
            self.commit(message, &files, None)
        }

        fn pull_first(&self) {
            self.git(&["fetch", "--quiet"]).unwrap();
            self.git(&["reset", "--quiet", "--hard", "origin/main"]).unwrap();
            self.git(&["branch", "--quiet", "--set-upstream-to=origin/main"]).unwrap();
        }
    }

    #[test]
    fn only_the_picked_files_are_committed() {
        let place = Place::started("picked");
        let one = place.work("one");
        one.write("a.txt", "changed\n");
        one.write("i.tsx", "other\n");
        one.write("[id].tsx", "new\n");
        one.write("later.txt", "later\n");
        std::fs::remove_file(one.top.join("b.txt")).unwrap();
        one.git(&["add", "later.txt"]).unwrap();
        assert_eq!(one.only("Title\n\n# kept", &["b.txt", "[id].tsx"]).unwrap(), "Committed 2 files.");
        assert_eq!(one.status(), " M a.txt|A  later.txt|?? i.tsx");
        assert_eq!(one.git(&["log", "-1", "--format=%B"]).unwrap().trim(), "Title\n\n# kept");
    }

    #[test]
    fn a_hook_that_says_no_leaves_everything_as_it_was() {
        let place = Place::started("hook");
        let one = place.work("one");
        let hooks = one.top.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho 'the linter is unhappy' >&2\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        one.write("a.txt", "changed\n");
        one.write("new.txt", "new\n");
        assert_eq!(one.all("x").unwrap_err().text, "the linter is unhappy");
        assert_eq!(one.status(), " M a.txt|?? new.txt");
    }

    #[test]
    fn a_new_branch_has_to_be_published_first() {
        let place = Place::started("publish");
        let one = place.work("one");
        assert_eq!(one.push(None).unwrap(), "There was nothing to push.");
        one.create("fix/a").unwrap();
        let next = one.push(None).unwrap_err().next;
        let (branch, remote) = ("fix/a".to_owned(), "origin".to_owned());
        assert_eq!(next, Some(Next::Publish { branch, remote }));
        assert!(one.pull().unwrap_err().text.starts_with("fix/a has no branch on a remote"));
        one.push(Some("origin")).unwrap();
        one.git(&["remote", "remove", "origin"]).unwrap();
        assert_eq!(one.push(None).unwrap_err().text, NO_REMOTE);
        assert_eq!(one.fetch().unwrap_err().text, NO_REMOTE);
    }

    #[test]
    fn a_rejected_push_works_after_a_pull() {
        let place = Place::started("rejected");
        let (one, two) = (place.work("one"), place.work("two"));
        two.write("b.txt", "two\n");
        two.all("two").unwrap();
        assert_eq!(two.push(None).unwrap(), "Pushed 1 commit.");
        one.write("a.txt", "one\n");
        one.all("one").unwrap();
        assert_eq!(one.push(None).unwrap_err().next, Some(Next::Pull));
        assert_eq!(one.fetch().unwrap(), "Fetched. Pull to get 1 new commit.");
        let repo = Repo::load(&one.top).unwrap();
        assert_eq!((repo.ahead, repo.behind, repo.upstream.as_deref()), (1, 1, Some("origin/main")));
        // Work that isn't in the way stays as it is.
        one.write("a.txt", "more\n");
        assert_eq!(one.pull().unwrap(), "Pulled 1 commit.");
        assert_eq!((one.read("a.txt").as_str(), one.read("b.txt").as_str()), ("more\n", "two\n"));
        assert_eq!(one.push(None).unwrap(), "Pushed 2 commits.");
        assert_eq!(one.pull().unwrap(), "Already up to date.");
    }

    #[test]
    fn a_pull_never_overwrites_work() {
        let place = Place::started("overwrite");
        let (one, two) = (place.work("one"), place.work("two"));
        two.write("b.txt", "two\n");
        two.write("secret", "two\n");
        two.all("two").unwrap();
        two.push(None).unwrap();
        one.write("b.txt", "mine\n");
        let why = one.pull().unwrap_err().text;
        assert!(why.contains("your own version of b.txt."), "{why}");
        assert_eq!(one.read("b.txt"), "mine\n");
        one.git(&["checkout", "b.txt"]).unwrap();
        one.write(".git/info/exclude", "secret\n");
        one.write("secret", "mine\n");
        assert!(one.pull().unwrap_err().text.contains("\nsecret\n"));
        assert_eq!(one.read("secret"), "mine\n");
    }

    /// Both sides have a new commit, and the remote's has these files. Here they are ignored.
    fn apart(name: &str, files: &[&str]) -> Place {
        let place = Place::started(name);
        let (one, two) = (place.work("one"), place.work("two"));
        for file in files {
            std::fs::create_dir_all(two.top.join(file).parent().unwrap()).unwrap();
            two.write(file, "two\n");
        }
        two.all("two").unwrap();
        two.push(None).unwrap();
        one.write(".git/info/exclude", ".env\nbuild\nold\n");
        one.write("a.txt", "one\n");
        one.all("one").unwrap();
        place
    }

    /// What `pull` says is in the way. Nothing may have changed.
    fn stopped(one: &Work) -> Vec<String> {
        let state = || (one.git(&["rev-parse", "HEAD"]).unwrap(), one.status(), Repo::load(&one.top).unwrap().doing);
        let before = state();
        let why = one.pull().unwrap_err().text;
        assert!(why.starts_with("Nothing was pulled"), "{why}");
        assert_eq!(state(), before);
        let lines: Vec<String> = why.lines().map(str::to_owned).collect();
        lines[1..lines.len() - 1].to_vec()
    }

    #[test]
    fn a_pull_never_overwrites_ignored_files() {
        let place = apart("ignored", &[".env", "build/out/a.js", "old"]);
        let one = place.work("one");
        one.write(".env", "mine\n");
        // A file where a folder has to come, and a folder where a file has to.
        one.write("build", "mine\n");
        std::fs::create_dir_all(one.top.join("old/deep")).unwrap();
        one.write("old/deep/x", "mine\n");
        for rebase in ["false", "true", "merges"] {
            one.git(&["config", "pull.rebase", rebase]).unwrap();
            assert_eq!(stopped(&one), [".env", "build", "old/"], "{rebase}");
            let mine = [".env", "build", "old/deep/x"].map(|f| one.read(f));
            assert_eq!(mine, ["mine\n", "mine\n", "mine\n"]);
        }
        // Once they are away, it works.
        for file in [".env", "build", "old/deep/x"] {
            std::fs::remove_file(one.top.join(file)).unwrap();
        }
        assert_eq!(one.pull().unwrap(), "Pulled 1 commit.");
        assert_eq!(one.read("build/out/a.js"), "two\n");
    }

    #[test]
    fn a_rebase_keeps_files_that_a_commit_here_took_out_of_git() {
        let place = apart("untracked", &["c.txt"]);
        let one = place.work("one");
        // In one commit and out with the next, so only making them again would touch it.
        one.write(".env", "old\n");
        one.git(&["add", "--force", ".env"]).unwrap();
        one.git(&["commit", "--quiet", "-m", "in"]).unwrap();
        one.git(&["rm", "--cached", "--quiet", ".env"]).unwrap();
        one.git(&["commit", "--quiet", "-m", "out"]).unwrap();
        one.write(".env", "mine\n");
        one.git(&["config", "pull.rebase", "true"]).unwrap();
        assert_eq!(stopped(&one), [".env"]);
        // A merge doesn't touch it. This is another way to say no to a rebase.
        one.git(&["config", "pull.rebase", "no"]).unwrap();
        assert_eq!(one.pull().unwrap(), "Pulled 1 commit.");
        assert_eq!((one.read(".env").as_str(), one.read("c.txt").as_str()), ("mine\n", "two\n"));
        assert!(one.git(&["log", "-1", "--format=%s"]).unwrap().starts_with("Merge "));
    }

    #[test]
    fn a_merge_is_also_stopped_for_a_folder_with_a_new_name() {
        let place = Place::started("moved");
        let (one, two) = (place.work("one"), place.work("two"));
        std::fs::create_dir(one.top.join("config")).unwrap();
        one.write("config/a", "a long enough text\n");
        one.write("config/b", "another long enough text\n");
        one.all("config").unwrap();
        one.push(None).unwrap();
        two.pull().unwrap();
        two.write("config/.env", "two\n");
        two.all("two").unwrap();
        two.push(None).unwrap();
        one.git(&["mv", "config", "settings"]).unwrap();
        one.git(&["commit", "--quiet", "-m", "moved"]).unwrap();
        one.write(".git/info/exclude", ".env\n");
        one.write("settings/.env", "mine\n");
        assert_eq!(stopped(&one), ["settings/.env"]);
    }

    #[test]
    fn a_rebasing_pull_puts_your_commits_on_top() {
        let place = apart("rebase", &["c.txt"]);
        let one = place.work("one");
        one.write(".env", "mine\n");
        one.git(&["config", "pull.rebase", "true"]).unwrap();
        one.write("b.txt", "not committed\n");
        let why = one.pull().unwrap_err().text;
        assert!(why.starts_with("Commit or undo your changes first."), "{why}");
        assert_eq!(one.read("b.txt"), "not committed\n");
        one.git(&["checkout", "--quiet", "b.txt"]).unwrap();
        assert_eq!(one.pull().unwrap(), "Pulled 1 commit.");
        assert_eq!(one.git(&["log", "--format=%s"]).unwrap(), "one\ntwo\nfirst\n");
        assert_eq!((one.read(".env").as_str(), one.read("c.txt").as_str()), ("mine\n", "two\n"));
        assert_eq!(one.push(None).unwrap(), "Pushed 1 commit.");
    }

    #[test]
    fn another_case_is_the_same_file_where_windows_says_so() {
        let place = Place::new("case");
        place.work("").write("readme.md", "x");
        let top = &place.0;
        assert!(Known::new("readme.md\0", true).lost(top, "README.md").is_empty());
        assert_eq!(Known::new("", true).lost(top, "readme.md"), ["readme.md"]);
        assert!(Known::new("", true).lost(top, "docs/readme.md").is_empty());
    }

    #[test]
    fn a_conflict_is_finished_with_a_commit_or_cancelled() {
        let place = Place::started("conflict");
        let (one, two) = (place.work("one"), place.work("two"));
        two.write("a.txt", "a\ntwo\nc\n");
        two.all("two").unwrap();
        two.push(None).unwrap();
        one.write("a.txt", "a\none\nc\n");
        one.all("one").unwrap();
        for rebase in ["false", "true"] {
            one.git(&["config", "pull.rebase", rebase]).unwrap();
            let why = one.pull().unwrap_err().text;
            assert!(why.starts_with("Both sides changed the same lines"), "{why}");
            let doing = Repo::load(&one.top).unwrap().doing;
            assert_eq!(doing, Some(if rebase == "true" { Doing::Rebase } else { Doing::Merge }));
            one.run(&Task::Cancel(doing.unwrap())).unwrap();
            assert_eq!((one.status().as_str(), one.read("a.txt").as_str()), ("", "a\none\nc\n"));
        }
        one.git(&["config", "pull.rebase", "false"]).unwrap();
        one.pull().unwrap_err();
        let repo = Repo::load(&one.top).unwrap();
        assert!(repo.message.starts_with("Merge remote-tracking branch"), "{}", repo.message);
        let why = one.commit("merged", &repo.files, repo.doing).unwrap_err().text;
        assert!(why.starts_with("a.txt still has conflict marks"), "{why}");
        one.write("a.txt", "a\nboth\nc\n");
        assert_eq!(one.commit("merged", &repo.files, repo.doing).unwrap(), "The merge is finished.");
        assert_eq!(one.push(None).unwrap(), "Pushed 2 commits.");
        assert_eq!(Repo::load(&one.top).unwrap().doing, None);
    }

    #[test]
    fn switching_takes_uncommitted_work_along_or_does_nothing() {
        let place = Place::started("switch");
        let one = place.work("one");
        one.write("b.txt", "mine\n");
        assert_eq!(one.create("other").unwrap(), "Made other. Your uncommitted changes came along.");
        one.write("a.txt", "other\n");
        one.only("other", &["a.txt"]).unwrap();
        assert_eq!(one.switch("main", false).unwrap(), "Switched to main. Your uncommitted changes came along.");
        assert_eq!(one.read("b.txt"), "mine\n");
        one.write("a.txt", "mine too\n");
        let why = one.switch("other", false).unwrap_err().text;
        assert!(why.contains("your own version of a.txt."), "{why}");
        assert_eq!((one.read("a.txt").as_str(), one.branch().unwrap().as_str()), ("mine too\n", "main"));
        assert_eq!(one.delete("other", false).unwrap_err().next, Some(Next::Delete("other".to_owned())));
        assert!(one.delete("other", true).unwrap().starts_with("Deleted other. Its last commit was "));
        assert!(one.delete("main", true).is_err() && one.create("a b").is_err() && one.create("-x").is_err());
    }

    #[test]
    fn a_branch_on_the_remote_can_be_switched_to() {
        let place = Place::started("remote");
        let (one, two) = (place.work("one"), place.work("two"));
        one.create("fix/a").unwrap();
        one.push(Some("origin")).unwrap();
        two.fetch().unwrap();
        assert_eq!(two.switch("origin/fix/a", true).unwrap(), "Switched to fix/a.");
        assert_eq!(two.upstream().as_deref(), Some("origin/fix/a"));
    }

    #[test]
    fn undoing_brings_back_the_last_commit() {
        let place = Place::started("undo");
        let one = place.work("one");
        one.write("a.txt", "changed\n");
        one.git(&["add", "a.txt"]).unwrap();
        one.write("a.txt", "again\n");
        std::fs::remove_file(one.top.join("b.txt")).unwrap();
        assert_eq!(one.undo(&one.files()).unwrap(), "Undid the changes in 2 files.");
        assert_eq!(
            (one.status().as_str(), one.read("a.txt").as_str(), one.read("b.txt").as_str()),
            ("", "a\nb\nc\n", "b\n")
        );
        // One that was added and is gone already has nothing for the recycle bin.
        one.write("new.txt", "new\n");
        one.git(&["add", "new.txt"]).unwrap();
        std::fs::remove_file(one.top.join("new.txt")).unwrap();
        let files = one.files();
        assert_eq!((files[0].change, files[0].kind), (Change::Added, Kind::Added));
        one.undo(&files).unwrap();
        assert_eq!(one.status(), "");
    }

    #[test]
    fn git_errors_are_told_in_plain_words() {
        let text = |said: &str| explain(said).text;
        let sign_in = "fatal: could not read Username for 'https://x.com': terminal prompts disabled";
        assert!(text(sign_in).starts_with("Signing in to the remote didn't work"));
        assert!(text("git@x.com: Permission denied (publickey).\nfatal: Could not read from remote repository.").contains("SSH key"));
        assert!(text("Host key verification failed.").contains("new to SSH"));
        assert!(text("fatal: unable to access 'https://x/': Could not resolve host: x").contains("can't be reached"));
        assert!(text("*** Please tell me who you are.").contains("user.email"));
        let denied = "remote: the branch is protected\nTo x\n ! [remote rejected] main -> main (pre-receive hook declined)\n\
                      error: failed to push some refs to 'x'\nhint: x";
        assert_eq!(
            text(denied),
            "remote: the branch is protected\n ! [remote rejected] main -> main (pre-receive hook declined)"
        );
        assert_eq!(text("\n"), "Git failed without saying why.");
        assert_eq!(some(&["a", "b", "c", "d", "e", "f"]), "a, b, c, d and 2 more");
    }

    #[test]
    fn ssh_never_asks_anything() {
        assert_eq!(silent_ssh("ssh -i key"), "ssh -i key -o BatchMode=yes");
        assert_eq!(silent_ssh("\"C:/PuTTY/plink.exe\""), "\"C:/PuTTY/plink.exe\" -batch");
    }

    #[test]
    fn a_task_can_be_stopped() {
        let place = Place::started("stop");
        let one = place.work("one");
        one.git(&["config", "alias.wait", "!sleep 30"]).unwrap();
        let (stop, since) = (one.stop.clone(), Instant::now());
        std::thread::spawn(move || {
            while stop.program.load(Ordering::SeqCst) == 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            stop.now.store(true, Ordering::SeqCst);
            codecraft_terminal::end_tree(stop.program.load(Ordering::SeqCst));
        });
        assert_eq!(one.git(&["wait"]).unwrap_err().text, STOPPED);
        assert!(since.elapsed().as_secs() < 20);
    }
}
