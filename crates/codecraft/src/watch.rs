//! Watches the project folder and reports what changed in it, in batches.
//! Build output and package folders are ignored, and so is most of `.git`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};

use crate::tree;

/// A batch is reported once nothing changed for `QUIET`, or after `LONGEST` when changes keep coming.
const QUIET: Duration = Duration::from_millis(200);
const LONGEST: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub struct Batch {
    /// Folders that gained or lost entries.
    pub dirs: BTreeSet<PathBuf>,
    /// What changed, itself.
    pub files: BTreeSet<PathBuf>,
    /// The system dropped events, so anything may have changed.
    pub rescan: bool,
    any: bool,
}

impl Batch {
    fn add(&mut self, root: &Path, event: notify::Result<notify::Event>) {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            _ => {
                self.rescan = true;
                self.any = true;
                return;
            }
        };
        let entries = matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) | EventKind::Any
        );
        for path in &event.paths {
            match place(root, path) {
                Place::Ignored => {}
                Place::Git => self.any = true,
                Place::Project => {
                    self.any = true;
                    self.files.insert(path.clone());
                    if entries && let Some(dir) = path.parent() {
                        self.dirs.insert(dir.to_path_buf());
                    }
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Place {
    Project,
    /// The parts of `.git` that move on a commit, checkout, stage, push or fetch.
    Git,
    Ignored,
}

fn place(root: &Path, path: &Path) -> Place {
    let Ok(rel) = path.strip_prefix(root) else { return Place::Ignored };
    let mut names = rel.components().map(|c| c.as_os_str());
    match names.find(|n| tree::SKIP.iter().any(|s| *n == *s)) {
        None => Place::Project,
        Some(n) if n == ".git" && path.file_name().is_some_and(|f| f == "HEAD" || f == "index" || f == "MERGE_HEAD") => Place::Git,
        // Branches, also those on a remote, which move on a push or fetch.
        Some(n) if n == ".git" && names.next().is_some_and(|f| f == "refs") && path.extension().is_none_or(|e| e != "lock") => Place::Git,
        Some(_) => Place::Ignored,
    }
}

/// Watching stops when this is dropped.
pub struct Watch {
    _watcher: notify::RecommendedWatcher,
    batches: mpsc::Receiver<Batch>,
}

impl Watch {
    /// Watch `root`, waking `ctx` for every batch. `None` when the folder can't be watched.
    pub fn new(root: &Path, ctx: &egui::Context) -> Option<Watch> {
        if root.as_os_str().is_empty() {
            return None;
        }
        let (event_tx, events) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = event_tx.send(event);
        })
        .ok()?;
        watcher.watch(root, RecursiveMode::Recursive).ok()?;
        let (tx, batches) = mpsc::channel();
        let (root, ctx) = (root.to_path_buf(), ctx.clone());
        // Ends when the watcher, and with it the sending side of `events`, is dropped.
        codecraft_text::background::run(move || {
            while let Ok(first) = events.recv() {
                let mut batch = Batch::default();
                batch.add(&root, first);
                let end = Instant::now() + LONGEST;
                while Instant::now() < end
                    && let Ok(event) = events.recv_timeout(QUIET)
                {
                    batch.add(&root, event);
                }
                if batch.any {
                    if tx.send(batch).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        });
        Some(Watch { _watcher: watcher, batches })
    }

    pub fn next(&self) -> Option<Batch> {
        self.batches.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_output_and_git_internals_are_ignored() {
        // The project itself may sit under a folder with a skipped name.
        let root = Path::new("/target/app");
        let at = |p: &str| place(root, &root.join(p));
        assert_eq!(at("src/main.py"), Place::Project);
        assert_eq!(at("target/debug/app"), Place::Ignored);
        assert_eq!(at("web/node_modules/x/index"), Place::Ignored);
        assert_eq!(at(".git/objects/ab/cd"), Place::Ignored);
        assert_eq!(at(".git/index.lock"), Place::Ignored);
        assert_eq!(at(".git/index"), Place::Git);
        assert_eq!(at(".git/refs/remotes/origin/main"), Place::Git);
        assert_eq!(at(".git/refs/heads/main.lock"), Place::Ignored);
        assert_eq!(at(".git/logs/HEAD"), Place::Git);
        assert_eq!(place(root, Path::new("/elsewhere")), Place::Ignored);
    }
}
