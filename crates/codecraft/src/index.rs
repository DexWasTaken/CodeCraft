//! The project index, kept up to date in the background: the list of files, and the names in the ones
//! with code. It starts from what was saved last time, parses only files that changed since, and follows
//! the folder watcher from then on. Questions about names run on threads of their own.

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use codecraft_lsp::Location;
use codecraft_model::{Config, Definition, File, Model, Place};
use codecraft_syntax::Lang;
use codecraft_text::Rope;
use rayon::prelude::*;

use crate::complete::chars_in;
use crate::{git, history, timings, tree, watch};

const MAX_FILES: usize = 50_000;
/// Larger files are searched for neither names nor text.
const MAX_BYTES: u64 = 1024 * 1024;
/// The whole folder is looked through at most this often.
const SCAN_EVERY: Duration = Duration::from_secs(2);
/// The index is saved once nothing changed for this long.
const SAVE_AFTER: Duration = Duration::from_secs(5);

/// Paths, with how they look from the project folder (with `/` between the parts).
pub type Files = Arc<Vec<(PathBuf, String)>>;

/// The project at one moment.
#[derive(Default)]
pub struct Project {
    pub files: Files,
    pub model: Arc<Model>,
    /// Every file has been looked at since the folder was opened.
    pub ready: bool,
}

#[derive(Default)]
struct Shared {
    now: Mutex<Arc<Project>>,
    stop: AtomicBool,
    /// How many files the scan that is running has looked at, and how many there are.
    done: AtomicUsize,
    total: AtomicUsize,
}

enum Change {
    Files(BTreeSet<PathBuf>),
    Scan,
}

/// Stops when dropped.
pub struct Index {
    root: PathBuf,
    shared: Arc<Shared>,
    changes: mpsc::Sender<Change>,
    /// What does the work, until it starts.
    worker: Option<(Worker, mpsc::Receiver<Change>)>,
}

impl Drop for Index {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Index {
    /// An index of `root`, which is made once `start` is called. The result is kept in the folder `dir`, if there is one.
    pub fn new(root: &Path, dir: Option<PathBuf>, ctx: &egui::Context) -> Index {
        let (changes, rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker = Worker {
            root: root.to_path_buf(),
            saved: dir
                .filter(|_| !root.as_os_str().is_empty())
                .map(|d| d.join(format!("{:016x}.idx", history::hash(&root.to_string_lossy())))),
            shared: shared.clone(),
            ctx: ctx.clone(),
        };
        Index {
            root: root.to_path_buf(),
            shared,
            changes,
            worker: Some((worker, rx)),
        }
    }

    /// Start to work, after the window has been drawn.
    pub fn start(&mut self) {
        if let Some((worker, rx)) = self.worker.take() {
            codecraft_text::background::run(move || worker.run(&rx));
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn project(&self) -> Arc<Project> {
        self.shared.project()
    }

    /// Take in what the folder watcher saw.
    pub fn changed(&self, batch: &watch::Batch) {
        let _ = self.changes.send(Change::Files(batch.files.clone()));
        if batch.rescan || !batch.dirs.is_empty() {
            self.rescan();
        }
    }

    /// Take in a file the app wrote itself, without waiting for the watcher.
    pub fn saved(&self, path: &Path) {
        let _ = self.changes.send(Change::Files([path.to_path_buf()].into()));
    }

    pub fn rescan(&self) {
        let _ = self.changes.send(Change::Scan);
    }

    /// How far the first look at the project is, until it is done.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let count = |n: &AtomicUsize| n.load(Ordering::Relaxed);
        (!self.project().ready).then(|| (count(&self.shared.done), count(&self.shared.total)))
    }

    /// Answer a question about a name on another thread.
    pub fn ask(&self, question: Question, ctx: &egui::Context) -> mpsc::Receiver<Answer> {
        let (tx, rx) = mpsc::channel();
        let (root, shared, ctx) = (self.root.clone(), self.shared.clone(), ctx.clone());
        codecraft_text::background::run(move || {
            question.answer(&root, &shared, &tx);
            ctx.request_repaint();
        });
        rx
    }
}

impl Shared {
    fn project(&self) -> Arc<Project> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

struct Worker {
    root: PathBuf,
    saved: Option<PathBuf>,
    shared: Arc<Shared>,
    ctx: egui::Context,
}

impl Worker {
    fn publish(&self, project: Project) {
        *self.shared.now.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(project);
        self.ctx.request_repaint();
    }

    fn run(&self, changes: &mpsc::Receiver<Change>) {
        let name = self.root.to_string_lossy();
        if let Some(files) = self.saved.as_deref().and_then(|s| codecraft_model::load(s, &name)) {
            let model = Model::new(files.into_iter().map(Arc::new).collect(), Arc::default());
            self.publish(Project {
                model: Arc::new(model),
                ..Project::default()
            });
        }
        let started = Instant::now();
        let mut save = self.scan().then(Instant::now);
        timings::note("indexed", timings::millis(started.elapsed()));
        let mut last = Instant::now();
        let mut scan: Option<Instant> = None;
        while !self.shared.stopped() {
            let due = [scan, save].into_iter().flatten().min();
            let wait = due.map_or(Duration::from_secs(3600), |d| d.saturating_duration_since(Instant::now()));
            match changes.recv_timeout(wait) {
                Ok(Change::Scan) => {
                    scan.get_or_insert(last + SCAN_EVERY);
                }
                Ok(Change::Files(paths)) => {
                    if paths.iter().any(|p| is_config(p)) {
                        scan.get_or_insert(last + SCAN_EVERY);
                    }
                    if self.update(&paths) {
                        save = Some(Instant::now() + SAVE_AFTER);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if scan.is_some_and(|s| s <= Instant::now()) {
                if self.scan() {
                    save = Some(Instant::now() + SAVE_AFTER);
                }
                (scan, last) = (None, Instant::now());
            }
            if save.is_some_and(|s| s <= Instant::now()) {
                save = None;
                if let Some(to) = &self.saved {
                    // Without it the next start parses everything again, which is no reason to bother anyone.
                    let project = self.shared.project();
                    let _ = codecraft_model::save(to, &name, project.model.files().iter().map(Arc::as_ref));
                }
            }
        }
    }

    /// Look through the whole folder. Returns whether the names in it changed.
    fn scan(&self) -> bool {
        let before = self.shared.project();
        let files: Files = Arc::new(list_files(&self.root));
        self.shared.done.store(0, Ordering::Relaxed);
        self.shared.total.store(files.len(), Ordering::Relaxed);
        if before.files != files {
            self.publish(Project {
                files: files.clone(),
                model: before.model.clone(),
                ready: before.ready,
            });
        }
        let stopped = || self.shared.stopped();
        let code = each(&files, &stopped, |(path, rel)| {
            self.shared.done.fetch_add(1, Ordering::Relaxed);
            read(path, rel, before.model.get(rel))
        });
        if stopped() {
            return false;
        }
        let configs = files.iter().filter(|f| is_config(&f.0));
        let configs: Vec<(String, String)> = configs.filter_map(|(path, rel)| Some((rel.clone(), read_text(path)?))).collect();
        let config = Config::new(&configs);
        let same = code.len() == before.model.files().len() && code.iter().all(|f| before.model.get(&f.path).is_some_and(|b| Arc::ptr_eq(b, f)));
        let model = if same && config == **before.model.config() {
            before.model.clone()
        } else {
            Arc::new(Model::new(code, Arc::new(config)))
        };
        if !same || !before.ready || !Arc::ptr_eq(&model, &before.model) {
            self.publish(Project { files, model, ready: true });
        }
        !same
    }

    /// Read files again that were written to. New ones wait for the next scan, as Git may ignore them.
    fn update(&self, paths: &BTreeSet<PathBuf>) -> bool {
        let now = self.shared.project();
        let mut changed = Vec::new();
        for path in paths {
            let rel = relative(&self.root, path);
            if let Some(old) = now.model.get(&rel) {
                // A file that is gone for a moment while it is saved comes right back; a scan notices the rest.
                match read(path, &rel, Some(old)) {
                    Some(new) if !Arc::ptr_eq(&new, old) => changed.push((rel, Arc::into_inner(new))),
                    _ => {}
                }
            }
        }
        if changed.is_empty() {
            return false;
        }
        let written = changed.iter().filter_map(|c| c.1.as_ref()).map(|f| f.modified).max();
        self.publish(Project {
            files: now.files.clone(),
            model: Arc::new(now.model.with(changed)),
            ready: now.ready,
        });
        if let Some(written) = written.and_then(|w| UNIX_EPOCH.checked_add(Duration::from_millis(w))) {
            timings::note("reindexed", timings::millis(written.elapsed().unwrap_or_default()));
        }
        true
    }
}

fn is_config(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(Config::is_config)
}

/// The names in a file: `old` when it didn't change since. `None` when it has no code or can't be read.
fn read(path: &Path, rel: &str, old: Option<&Arc<File>>) -> Option<Arc<File>> {
    if !File::is_code(Lang::from_path(path)) {
        return None;
    }
    let meta = std::fs::metadata(path).ok().filter(|m| m.len() <= MAX_BYTES)?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    if let Some(old) = old.filter(|o| o.modified == modified && o.size == meta.len()) {
        return Some(old.clone());
    }
    let text = read_text(path)?;
    parse(rel, modified, meta.len(), &text).map(Arc::new)
}

/// One odd file must not take the whole index down.
fn parse(rel: &str, modified: u64, size: u64, text: &str) -> Option<File> {
    catch_unwind(AssertUnwindSafe(|| File::parse(rel.to_owned(), modified, size, text)))
        .ok()
        .flatten()
}

/// A text file, unless it is very large.
pub fn read_text(path: &Path) -> Option<String> {
    std::fs::metadata(path).ok().filter(|m| m.len() <= MAX_BYTES)?;
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.strip_prefix('\u{feff}').map_or(text.clone(), str::to_owned))
}

/// A path from the project folder, with `/` between the parts. Files elsewhere keep their whole path.
pub fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// The other way round.
pub fn absolute(root: &Path, rel: &str) -> PathBuf {
    root.join(Path::new(rel).components().collect::<PathBuf>())
}

/// Run `f` for every item on all processors. Results keep the order of the items.
pub fn each<T: Sync, R: Send>(items: &[T], stopped: &(impl Fn() -> bool + Sync), f: impl Fn(&T) -> Option<R> + Sync) -> Vec<R> {
    let one = |item| if stopped() { None } else { f(item) };
    items.par_iter().with_max_len(1).filter_map(one).collect()
}

/// The project's files: what Git tracks or would track, or else everything outside build folders.
fn list_files(root: &Path) -> Vec<(PathBuf, String)> {
    // No folder is open.
    if root.as_os_str().is_empty() {
        return Vec::new();
    }
    let named = |path: PathBuf| {
        let rel = relative(root, &path);
        (path, rel)
    };
    if let Some(files) = git::files(root) {
        return files.into_iter().filter(|f| f.is_file()).take(MAX_FILES).map(named).collect();
    }
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && !tree::SKIP.iter().any(|s| entry.file_name() == *s) {
                folders.push(entry.path());
            } else if kind.is_file() {
                files.push(named(entry.path()));
            }
            if files.len() >= MAX_FILES {
                break;
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    files
}

/// The text of an open file, and whether it has unsaved changes.
pub type Open = (PathBuf, Rope, bool);

/// Which name: a line and column (from 0) in a file.
pub struct Question {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub name: String,
    pub open: Vec<Open>,
    /// Where is it used, rather than defined?
    pub usages: bool,
    /// What the language server said. Empty when it didn't know.
    pub exact: Vec<Location>,
}

/// A place in a file and the line it is on.
#[derive(Clone, Debug)]
pub struct Spot {
    pub path: PathBuf,
    pub rel: String,
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub text: String,
    /// Only the name says that it belongs here.
    pub possible: bool,
}

pub enum Answer {
    Definition {
        name: String,
        spots: Vec<Spot>,
        guess: bool,
        /// The whole project was looked at.
        ready: bool,
    },
    Usages(String, Vec<Spot>),
}

impl Question {
    fn answer(&self, root: &Path, shared: &Shared, tx: &mpsc::Sender<Answer>) {
        let rel = relative(root, &self.path);
        let mut project = shared.project();
        if !self.exact.is_empty() {
            let spots = self.exact_spots(root);
            let _ = tx.send(if !self.usages {
                Answer::Definition {
                    name: self.name.clone(),
                    spots,
                    guess: false,
                    ready: true,
                }
            } else {
                Answer::Usages(self.name.clone(), self.with_ours(root, &project, spots))
            });
            return;
        }
        if !self.usages {
            let found = self.model(root, &project.model).definition(&rel, self.line, self.col);
            if !found.here {
                let Definition { name, places, guess, .. } = found;
                let spots = self.spots(root, places.into_iter().map(|p| (p, guess)));
                let _ = tx.send(Answer::Definition {
                    name,
                    spots,
                    guess,
                    ready: project.ready,
                });
                return;
            }
        }
        // A list with half of the usages would be misleading, so wait for the rest of the project.
        while !project.ready {
            if shared.stopped() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
            project = shared.project();
        }
        let found = self.model(root, &project.model).usages(&rel, self.line, self.col);
        let spots = self.spots(root, found.list.into_iter().map(|u| (u.place, u.possible)));
        let _ = tx.send(Answer::Usages(found.name, spots));
    }

    /// The places the language server named, in order and without other people's code among the usages.
    fn exact_spots(&self, root: &Path) -> Vec<Spot> {
        let mut texts = HashMap::new();
        let foreign = |l: &&Location| !l.path.starts_with(root) || l.path.iter().any(|p| p == "node_modules" || p == "site-packages");
        let places = self.exact.iter().filter(|l| !self.usages || !foreign(l));
        let mut spots: Vec<Spot> = places
            .map(|at| {
                let ((line, from), (end, to)) = at.span;
                let text = self.lines(&mut texts, &at.path).get(line as usize).cloned();
                // A file that is too large to read keeps the server's columns.
                let col = |units: u32| text.as_ref().map_or(units as usize, |t| chars_in(t, units));
                Spot {
                    rel: relative(root, &at.path),
                    path: at.path.clone(),
                    line: line as usize,
                    col: col(from),
                    len: if end == line { col(to).saturating_sub(col(from)) } else { 0 },
                    text: text.clone().unwrap_or_default(),
                    possible: false,
                }
            })
            .collect();
        self.order(&mut spots);
        spots
    }

    /// The asked file first, every place once.
    fn order(&self, spots: &mut Vec<Spot>) {
        spots.sort_by(|a, b| (a.path != self.path, &a.rel, a.line, a.col).cmp(&(b.path != self.path, &b.rel, b.line, b.col)));
        spots.dedup_by(|b, a| (&a.path, a.line, a.col) == (&b.path, b.line, b.col));
    }

    /// Add usages that the index is sure of. A server may not look at every file: TypeScript's only knows
    /// those that a `tsconfig.json` or an open file leads to, so without one even possible ones help.
    fn with_ours(&self, root: &Path, project: &Project, mut spots: Vec<Spot>) -> Vec<Spot> {
        if !project.ready {
            return spots;
        }
        let script = !matches!(Lang::from_path(&self.path), Lang::Python | Lang::Rust);
        let loose = script && !["tsconfig.json", "jsconfig.json"].iter().any(|f| root.join(f).is_file());
        let found = self.model(root, &project.model).usages(&relative(root, &self.path), self.line, self.col);
        let ours = found.list.into_iter().filter(|u| loose || !u.possible).map(|u| (u.place, u.possible));
        spots.extend(self.spots(root, ours));
        self.order(&mut spots);
        spots
    }

    /// The lines of a file, as they are on screen if it is open.
    fn lines<'a>(&self, texts: &'a mut HashMap<PathBuf, Vec<String>>, path: &Path) -> &'a Vec<String> {
        texts.entry(path.to_path_buf()).or_insert_with(|| {
            let open = self.open.iter().find(|o| o.0 == path).map(|o| o.1.to_string());
            let text = open.or_else(|| read_text(path)).unwrap_or_default();
            let lines = text.split('\n').map(|l| l.trim_end_matches('\r').to_owned());
            if text.is_empty() { Vec::new() } else { lines.collect() }
        })
    }

    /// The project with the open files as they are on screen.
    fn model(&self, root: &Path, model: &Arc<Model>) -> Arc<Model> {
        let mut changed = Vec::new();
        for (path, text, unsaved) in &self.open {
            let rel = relative(root, path);
            if *unsaved || (*path == self.path && model.get(&rel).is_none()) {
                let file = parse(&rel, 0, 0, &text.to_string());
                changed.push((rel, file));
            }
        }
        if changed.is_empty() { model.clone() } else { Arc::new(model.with(changed)) }
    }

    fn spots(&self, root: &Path, places: impl Iterator<Item = (Place, bool)>) -> Vec<Spot> {
        let mut texts = HashMap::new();
        let spot = |(place, possible): (Place, bool)| {
            let path = absolute(root, &place.path);
            Spot {
                text: self.lines(&mut texts, &path).get(place.line).cloned().unwrap_or_default(),
                path,
                rel: place.path,
                line: place.line,
                col: place.col,
                len: place.len,
                possible,
            }
        };
        places.map(spot).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wait until `done` is true for the project.
    fn wait(index: &Index, done: impl Fn(&Project) -> bool) -> Arc<Project> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < end, "the index didn't get there");
            let project = index.project();
            if done(&project) {
                return project;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn follows_files_as_they_change_and_starts_from_the_saved_index() {
        let dir = std::env::temp_dir().join(format!("codecraft-live-{}", std::process::id()));
        let (root, saved) = (dir.join("project"), dir.join("index"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.py"), "def f(): pass\n").unwrap();
        std::fs::write(root.join("b.py"), "from a import f\nf()\n").unwrap();
        let ctx = egui::Context::default();
        let mut index = Index::new(&root, Some(saved.clone()), &ctx);
        index.start();
        let first = wait(&index, |p| p.ready);
        assert_eq!(first.files.len(), 2);

        let ask = |index: &Index, usages, open| {
            let question = Question {
                path: root.join("b.py"),
                line: 1,
                col: 0,
                name: "f".into(),
                open,
                usages,
                exact: Vec::new(),
            };
            index.ask(question, &ctx).recv_timeout(Duration::from_secs(10)).unwrap()
        };
        let place = |answer| match answer {
            Answer::Definition { spots, .. } => spots.iter().map(|s| (s.rel.clone(), s.line, s.text.clone())).collect::<Vec<_>>(),
            Answer::Usages(..) => Vec::new(),
        };
        assert_eq!(place(ask(&index, false, Vec::new())), [("a.py".into(), 0, "def f(): pass".into())]);
        let unsaved = vec![(root.join("a.py"), Rope::from_str("\r\ndef f(): 1\r\n"), true)];
        assert_eq!(place(ask(&index, false, unsaved)), [("a.py".into(), 1, "def f(): 1".into())]);
        assert!(matches!(ask(&index, true, Vec::new()), Answer::Usages(name, list) if name == "f" && list.len() == 2));

        std::fs::write(root.join("a.py"), "\n\n\ndef f(): pass\n").unwrap();
        let mut batch = watch::Batch::default();
        batch.files.insert(root.join("a.py"));
        index.changed(&batch);
        wait(&index, |p| !Arc::ptr_eq(&p.model, &first.model));
        assert_eq!(place(ask(&index, false, Vec::new()))[0].1, 3);
        std::fs::write(root.join("c.py"), "").unwrap();
        index.rescan();
        wait(&index, |p| p.model.get("c.py").is_some());

        // The first scan is saved at once.
        let file = std::fs::read_dir(&saved).unwrap().flatten().next().unwrap().path();
        assert_eq!(codecraft_model::load(&file, &root.to_string_lossy()).map(|f| f.len()), Some(2));
        drop(index);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn work_on_all_processors_stays_in_order() {
        let items: Vec<usize> = (0..1000).collect();
        let even = each(&items, &|| false, |i| (i % 2 == 0).then_some(*i));
        assert_eq!(even, (0..1000).step_by(2).collect::<Vec<_>>());
        assert!(each(&items, &|| true, |i| Some(*i)).is_empty());
    }
}
