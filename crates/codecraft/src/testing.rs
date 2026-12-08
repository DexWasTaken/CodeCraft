//! How tests went: the tree in the Run window, and what the gutter shows next to each test. A small reporter
//! that runs with the tests writes what happens to a file, which is read from here.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use codecraft_syntax::{ANY, Lang, Test, begins};
use codecraft_terminal::{Size, Terminal};
use codecraft_text::Rope;
use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::editor::Doc;
use crate::icons::{self, ChipStyle, Icon, Part, Tone};
use crate::index;
use crate::launch::{Runner, Tests};

const ROW_H: f32 = 24.0;
const HEAD_H: f32 = 30.0;
/// With more tests than this, only what has a failed one in it starts open.
const MANY: usize = 100;
/// Longer output loses its middle.
const MAX_LINES: usize = 3000;
/// How much to read at once while tests run.
const MAX_READ: u64 = 4 << 20;

/// A test by its file, and its name in there as the runner writes it. For Vitest and Jest that is a list of names
/// in JSON. Without a name it is the whole file.
pub type Only = (PathBuf, String);

/// The folder where a run keeps its reporter and results. It goes away with this.
#[derive(Debug)]
pub struct Scratch(pub PathBuf);

impl Runner {
    /// The file with its reporter, and what is in there.
    fn reporter(self) -> (&'static str, &'static str) {
        match self {
            Runner::Pytest => ("codecraft_pytest.py", include_str!("../reporters/codecraft_pytest.py")),
            Runner::Vitest => ("codecraft_vitest.mjs", include_str!("../reporters/codecraft_vitest.mjs")),
            Runner::Jest => ("codecraft_jest.cjs", include_str!("../reporters/codecraft_jest.cjs")),
        }
    }
}

impl Scratch {
    /// With the reporter in it, and the list of the only tests to run when there is one.
    pub fn new(runner: Runner, only: &[Only]) -> std::io::Result<Scratch> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
        let name = format!("codecraft-tests-{}-{since}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let folder = std::env::temp_dir().join(name);
        // This fails when it is there already, as then it isn't ours.
        std::fs::create_dir(&folder)?;
        let scratch = Scratch(folder);
        std::fs::write(scratch.reporter(runner), runner.reporter().1)?;
        if !only.is_empty() {
            let all: Vec<Value> = only.iter().map(|o| json!([o.0.to_string_lossy(), o.1])).collect();
            std::fs::write(scratch.only(), Value::from(all).to_string())?;
        }
        Ok(scratch)
    }

    pub fn reporter(&self, runner: Runner) -> PathBuf {
        self.0.join(runner.reporter().0)
    }

    pub fn results(&self) -> PathBuf {
        self.0.join("results.jsonl")
    }

    pub fn only(&self) -> PathBuf {
        self.0.join("only.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let folder = self.0.clone();
        if std::fs::remove_dir_all(&folder).is_ok() {
            return;
        }
        // The tests may still be on their way out.
        codecraft_text::background::run(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(250));
                if std::fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
                    return;
                }
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Waiting,
    Running,
    Passed,
    Skipped,
    Failed,
}

impl How {
    fn word(self) -> &'static str {
        match self {
            How::Waiting => "not run",
            How::Running => "running",
            How::Passed => "passed",
            How::Skipped => "skipped",
            How::Failed => "failed",
        }
    }
}

/// A test by its name after those of the classes around it, and what is in its brackets.
type Case = (Vec<String>, String);

/// How the tests in each file went last time, for the gutter.
#[derive(Default)]
pub struct Marks {
    /// Goes up with every change.
    turn: u64,
    files: HashMap<String, HashMap<Case, How>>,
}

/// The same for every way to write a path.
fn key(path: &Path) -> String {
    let path = path.components().collect::<PathBuf>().to_string_lossy().into_owned();
    if cfg!(windows) { path.to_lowercase() } else { path }
}

impl Marks {
    /// Forget what is about to run again in the project `root`.
    fn forget(&mut self, which: &Tests, root: &Path) {
        self.turn += 1;
        if which.file.is_empty() {
            let folder = key(&root.join(&which.folder));
            self.files.retain(|file, _| !Path::new(file).starts_with(&folder));
        } else if let Some(tests) = self.files.get_mut(&key(&root.join(&which.file))) {
            tests.retain(|(names, _), _| !begins(names, &which.names));
        }
    }

    fn set(&mut self, file: &Path, test: Case, how: Option<How>) {
        self.turn += 1;
        let tests = self.files.entry(key(file)).or_default();
        match how {
            Some(how) => tests.insert(test, how),
            None => tests.remove(&test),
        };
    }

    /// How a test went, or all tests in a class. `others` are the tests in the same file.
    fn of(&self, file: &str, names: &[String], others: &[Test]) -> Option<How> {
        let is_open = |names: &[String]| names.iter().any(|n| n.contains(ANY));
        // With a name that isn't known, the ones that another test is sure of don't count.
        let sure: Vec<&Test> = if is_open(names) {
            others.iter().filter(|o| o.names.len() == names.len() && !is_open(&o.names)).collect()
        } else {
            Vec::new()
        };
        let mine = |t: &[String]| begins(t, names) && !sure.iter().any(|o| t.starts_with(&o.names));
        let all = self.files.get(file)?.iter().filter(|t| mine(&t.0.0));
        let all: Vec<How> = all.map(|t| *t.1).collect();
        [How::Failed, How::Running, How::Passed, How::Skipped].into_iter().find(|h| all.contains(h))
    }

    /// Bring what the gutter of a file shows up to date.
    pub fn update(&self, doc: &mut Doc) {
        if doc.went_for == Some(self.turn) {
            return;
        }
        let file = doc.path().map(key).unwrap_or_default();
        let went: Vec<Option<How>> = doc.tests.iter().map(|t| self.of(&file, &t.names, &doc.tests)).collect();
        // A class hasn't passed while some of its tests didn't run.
        let all_ran = |at: usize| {
            let inside = doc
                .tests
                .iter()
                .zip(&went)
                .skip(at + 1)
                .take_while(|t| t.0.names.starts_with(&doc.tests[at].names));
            inside.into_iter().all(|t| t.1.is_some())
        };
        let known = |(at, how): (usize, &Option<How>)| how.filter(|h| *h != How::Passed || all_ran(at));
        doc.went = went.iter().enumerate().map(known).collect();
        doc.went_for = Some(self.turn);
    }
}

/// The file and names of a test for Vitest or Jest, which can have anything in them: `["a.test.ts","Cart","adds up"]`.
fn list(id: &str) -> Option<Vec<String>> {
    let all: Vec<String> = serde_json::from_str(id).ok()?;
    (!all.is_empty()).then_some(all)
}

/// The file, names and brackets in the name of a test: `tests/test_a.py::TestCart::test_add[1-2]`.
fn parts(id: &str) -> (String, Vec<String>, String) {
    if let Some(mut all) = list(id) {
        return (all.remove(0), all, String::new());
    }
    let (file, rest) = id.split_once("::").unwrap_or((id, ""));
    // What is in the brackets can be anything.
    let (names, case) = rest.split_at(rest.find('[').unwrap_or(rest.len()));
    let names = names.split("::").filter(|n| !n.is_empty()).map(str::to_owned).collect();
    (file.to_owned(), names, case.to_owned())
}

/// The id of what is called `name` inside of another one.
fn inside(id: &str, name: &str) -> String {
    match list(id) {
        Some(mut all) => {
            all.push(name.to_owned());
            json!(all).to_string()
        }
        None => format!("{id}::{name}"),
    }
}

/// Its names, for above its output.
fn title(id: &str) -> String {
    let name = match list(id) {
        Some(all) if all.len() > 1 => all[1..].join(" > "),
        Some(all) => all.concat(),
        None => id.split_once("::").map_or(id, |n| n.1).to_owned(),
    };
    name.replace(char::is_control, " ")
}

/// The run itself, a file, a class, a test with several cases, or a test.
struct Node {
    name: String,
    id: String,
    parent: usize,
    depth: usize,
    inside: Vec<usize>,
    /// What the user chose. Until then it depends on what is in it.
    closed: Option<bool>,
    /// For a test, and for a file that couldn't be read.
    own: Option<How>,
    /// How many tests in here are at each step.
    counts: [usize; 5],
    time: f64,
    /// How much of that is its own.
    took: f64,
    text: String,
    line: usize,
    /// The file and line (from 0) where it failed.
    place: Option<(PathBuf, usize)>,
    /// Its tests couldn't even be found.
    broken: bool,
}

impl Node {
    fn count(&self, how: How) -> usize {
        self.counts[how as usize]
    }
}

/// A place to open. With names, the test called that is looked for first.
#[derive(Debug, PartialEq, Eq)]
pub struct Open {
    pub path: PathBuf,
    names: Vec<String>,
    line: usize,
}

impl Open {
    /// The line to go to. `text` is what is in the file when that is open.
    pub fn find(&self, text: Option<Rope>) -> usize {
        if self.names.is_empty() {
            return self.line;
        }
        let text = text.or_else(|| index::read_text(&self.path).map(|t| Rope::from_str(&t))).unwrap_or_default();
        let tests = codecraft_syntax::tests(Lang::from_path(&self.path), &text);
        let same = tests.iter().find(|t| t.names == self.names);
        let like = || tests.iter().find(|t| t.names.len() == self.names.len() && begins(&self.names, &t.names));
        same.or_else(like).map_or(self.line, |t| t.line)
    }
}

/// What was clicked in the tree.
pub enum Go {
    Open(Open),
    /// Run the failed ones again.
    Failed,
    Editor,
}

/// How the tree shows, for all runs.
#[derive(Default)]
pub struct View {
    hide_passed: bool,
    /// The tree has the keyboard.
    pub focused: bool,
}

/// How the tests of one run go.
pub struct Results {
    /// How far the file with results was read, and the start of a line that isn't all there yet.
    read: u64,
    rest: Vec<u8>,
    /// Where the paths of test files start.
    base: PathBuf,
    /// The first one is the run itself.
    nodes: Vec<Node>,
    known: HashMap<String, usize>,
    /// The run has ended.
    over: bool,
    picked: usize,
    /// The user picked that.
    chosen: bool,
    reveal: bool,
    scroll: f32,
    height: f32,
    /// The output of a node, and how far that was then.
    detail: Option<((usize, [usize; 5]), Terminal)>,
}

impl Results {
    /// Start without any. What is known of the tests from before is forgotten, unless only `some` run.
    pub fn new(which: &Tests, some: bool, root: &Path, marks: &mut Marks) -> Results {
        if !some {
            marks.forget(which, root);
        }
        let mut results = Results {
            read: 0,
            rest: Vec::new(),
            base: PathBuf::new(),
            nodes: Vec::new(),
            known: HashMap::new(),
            over: false,
            picked: 0,
            chosen: false,
            reveal: false,
            scroll: 0.0,
            height: 0.0,
            detail: None,
        };
        results.add(0, "Test results", String::new());
        results
    }

    /// There is something to show next to the output.
    pub fn any(&self) -> bool {
        self.nodes.len() > 1
    }

    /// Read what is new in the file with results.
    pub fn read(&mut self, file: &Path, ended: bool, marks: &mut Marks) {
        let Ok(mut file) = std::fs::File::open(file) else { return };
        let most = if ended { u64::MAX } else { MAX_READ };
        let mut new = Vec::new();
        if file.seek(SeekFrom::Start(self.read)).is_err() || file.take(most).read_to_end(&mut new).is_err() {
            return;
        }
        self.read += new.len() as u64;
        self.rest.extend(new);
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') else { return };
        let left = self.rest.split_off(end + 1);
        for line in std::mem::replace(&mut self.rest, left).split(|b| *b == b'\n') {
            if let Ok(event) = serde_json::from_slice(line) {
                self.apply(&event, marks);
            }
        }
    }

    fn apply(&mut self, event: &Value, marks: &mut Marks) {
        let id = event["id"].as_str().unwrap_or_default();
        let number = |value: &Value| value.as_u64().unwrap_or_default() as usize;
        match event["kind"].as_str().unwrap_or_default() {
            "begin" => self.base = PathBuf::from(event["root"].as_str().unwrap_or_default()),
            "found" => {
                for test in event["tests"].as_array().into_iter().flatten() {
                    self.test(test[0].as_str().unwrap_or_default(), number(&test[1]));
                }
            }
            "start" => {
                let at = self.test(id, number(&event["line"]));
                self.set(at, How::Running, marks);
            }
            "done" => self.done(id, event, marks),
            // What a file says outside of its tests.
            "text" => {
                let at = self.node(id);
                self.nodes[at].text = event["text"].as_str().unwrap_or_default().to_owned();
                self.detail = None;
            }
            _ => {}
        }
    }

    fn done(&mut self, id: &str, event: &Value, marks: &mut Marks) {
        // Tests are known by now. This is a file or class that couldn't be read.
        let broken = self.known.get(id).is_none_or(|at| self.nodes[*at].own.is_none() || self.nodes[*at].broken);
        let at = self.test(id, 0);
        let place = &event["place"];
        let place = place[0].as_str().map(|path| {
            let line = place[1].as_u64().unwrap_or(1).saturating_sub(1);
            (self.base.join(path), line as usize)
        });
        let node = &mut self.nodes[at];
        node.broken = broken;
        node.text = event["text"].as_str().unwrap_or_default().to_owned();
        node.place = place;
        // A test can be done more than once. The last time counts.
        let took = event["time"].as_f64().unwrap_or_default();
        let more = took - std::mem::replace(&mut node.took, took);
        self.up(at, |n| n.time += more);
        let how = match event["how"].as_str().unwrap_or_default() {
            "passed" => How::Passed,
            "skipped" => How::Skipped,
            _ => How::Failed,
        };
        self.set(at, how, marks);
    }

    /// The run ended. A test that was busy took the whole run down, unless the user stopped it.
    pub fn end(&mut self, stopped: bool, marks: &mut Marks) {
        self.over = true;
        for at in 0..self.nodes.len() {
            if self.nodes[at].own != Some(How::Running) {
                continue;
            }
            if !stopped {
                "The run ended in the middle of this test.".clone_into(&mut self.nodes[at].text);
            }
            self.set(at, if stopped { How::Waiting } else { How::Failed }, marks);
        }
        if !self.chosen && !stopped {
            let failed = self.walk(0, |_| (true, true)).into_iter().find(|i| self.nodes[*i].own == Some(How::Failed));
            self.picked = failed.unwrap_or(0);
            self.reveal = true;
        }
    }

    /// The failed tests, to run only those again. Empty when that has to be all of them.
    pub fn failed(&self) -> Vec<Only> {
        let failed = self.nodes.iter().filter(|n| n.own == Some(How::Failed));
        let only = failed.map(|node| {
            let (file, name) = match list(&node.id) {
                Some(all) => (all[0].clone(), json!(all[1..]).to_string()),
                None => {
                    let (file, name) = node.id.split_once("::").unwrap_or((&node.id, ""));
                    (file.to_owned(), name.to_owned())
                }
            };
            let path = self.base.join(file).components().collect::<PathBuf>();
            (path, if node.broken { String::new() } else { name })
        });
        let only: Vec<Only> = only.collect();
        if only.iter().all(|o| o.0.is_file()) { only } else { Vec::new() }
    }

    /// The node for a test, with what is around it. New ones wait to run.
    fn test(&mut self, id: &str, line: usize) -> usize {
        if let Some(at) = self.known.get(id).copied().filter(|at| self.nodes[*at].own.is_some()) {
            return at;
        }
        let at = self.node(id);
        self.nodes[at].line = line;
        if self.nodes[at].own.is_none() {
            self.nodes[at].own = Some(How::Waiting);
            self.up(at, |n| n.counts[How::Waiting as usize] += 1);
        }
        at
    }

    fn node(&mut self, id: &str) -> usize {
        let (file, names, case) = parts(id);
        let whole = if list(id).is_some() { json!([file]).to_string() } else { file.clone() };
        let mut at = self.child(0, &file, whole);
        for name in &names {
            let id = inside(&self.nodes[at].id, name);
            at = self.child(at, name, id);
        }
        if case.is_empty() { at } else { self.child(at, &case, id.to_owned()) }
    }

    fn child(&mut self, parent: usize, name: &str, id: String) -> usize {
        match self.known.get(&id) {
            Some(at) => *at,
            None => self.add(parent, name, id),
        }
    }

    fn add(&mut self, parent: usize, name: &str, id: String) -> usize {
        let at = self.nodes.len();
        self.nodes.push(Node {
            name: name.replace(char::is_control, " "),
            id: id.clone(),
            parent,
            depth: self.nodes.get(parent).map_or(0, |p| p.depth + 1),
            inside: Vec::new(),
            closed: None,
            own: None,
            counts: [0; 5],
            time: 0.0,
            took: 0.0,
            text: String::new(),
            line: 0,
            place: None,
            broken: false,
        });
        if at > 0 {
            self.known.insert(id, at);
            self.nodes[parent].inside.push(at);
        }
        at
    }

    /// Change a node and all that are around it.
    fn up(&mut self, mut at: usize, change: impl Fn(&mut Node)) {
        loop {
            change(&mut self.nodes[at]);
            if at == 0 {
                return;
            }
            at = self.nodes[at].parent;
        }
    }

    fn set(&mut self, at: usize, how: How, marks: &mut Marks) {
        let Some(old) = self.nodes[at].own.replace(how) else { return };
        self.up(at, |n| {
            n.counts[old as usize] -= 1;
            n.counts[how as usize] += 1;
        });
        if !self.nodes[at].broken {
            let (file, names, case) = parts(&self.nodes[at].id);
            let how = Some(how).filter(|h| *h != How::Waiting);
            marks.set(&self.base.join(file), (names, case), how);
        }
    }

    fn how(&self, at: usize) -> How {
        let node = &self.nodes[at];
        let has = |how| node.count(how) > 0;
        match () {
            () if has(How::Failed) => How::Failed,
            () if has(How::Running) => How::Running,
            () if has(How::Waiting) && !self.over && (has(How::Passed) || has(How::Skipped)) => How::Running,
            () if has(How::Waiting) => How::Waiting,
            () if has(How::Passed) => How::Passed,
            () if has(How::Skipped) => How::Skipped,
            () => How::Waiting,
        }
    }

    fn is_closed(&self, at: usize) -> bool {
        let node = &self.nodes[at];
        let many = self.nodes[0].counts.iter().sum::<usize>() > MANY;
        node.closed.unwrap_or(at > 0 && many && node.count(How::Failed) == 0)
    }

    /// The rows on screen.
    fn rows(&self, hide_passed: bool) -> Vec<usize> {
        self.walk(0, |at| (at == 0 || !hide_passed || self.how(at) != How::Passed, !self.is_closed(at)))
    }

    /// A node and what is in it, from top to bottom. `visit` says whether a node counts, and what is in it.
    fn walk(&self, from: usize, visit: impl Fn(usize) -> (bool, bool)) -> Vec<usize> {
        let (mut all, mut next) = (Vec::new(), vec![from]);
        while let Some(at) = next.pop() {
            let (this, inside) = visit(at);
            if this {
                all.push(at);
            }
            if this && inside {
                next.extend(self.nodes[at].inside.iter().rev());
            }
        }
        all
    }

    /// "1 failed" and "12 passed".
    fn summary(&self) -> Vec<(How, String)> {
        let root = &self.nodes[0];
        let counted = [How::Failed, How::Passed, How::Skipped].into_iter().filter(|h| root.count(*h) > 0);
        let mut all: Vec<(How, String)> = counted.map(|h| (h, format!("{} {}", root.count(h), h.word()))).collect();
        let left = root.count(How::Waiting) + root.count(How::Running);
        if left > 0 {
            all.push((How::Waiting, format!("{left} {}", if self.over { "not run" } else { "to go" })));
        }
        if all.is_empty() {
            all.push((How::Waiting, "Looking for tests…".to_owned()));
        }
        all
    }

    /// What a double click opens.
    fn open(&self, at: usize) -> Option<Open> {
        let node = self.nodes.get(at).filter(|_| at > 0)?;
        let open = match &node.place {
            Some((path, line)) => Open {
                path: path.components().collect(),
                names: Vec::new(),
                line: *line,
            },
            None => {
                let (file, names, _) = parts(&node.id);
                Open {
                    path: self.base.join(file).components().collect(),
                    names,
                    line: node.line,
                }
            }
        };
        open.path.is_file().then_some(open)
    }

    /// The output of a test, or of everything in a node that has some.
    fn text(&self, at: usize) -> String {
        let mut all = Vec::new();
        for i in self.walk(at, |_| (true, true)) {
            let node = &self.nodes[i];
            if i == at {
                all.push(node.text.clone());
            } else if !node.text.is_empty() {
                all.push(format!("\x1b[1m{}\x1b[0m\n{}", title(&node.id), node.text));
            }
        }
        all.retain(|t| !t.is_empty());
        if all.is_empty() {
            let text = match (self.how(at), self.over) {
                (How::Waiting, false) => "Waiting for its turn.",
                (How::Waiting, true) => "It didn't run.",
                (How::Running, _) => "Running…",
                _ => "No output.",
            };
            return format!("\x1b[2m{text}\x1b[0m");
        }
        shorten(&all.join("\n\n"))
    }

    /// The output of what is picked. `None` is for the whole run, which has a real terminal.
    pub fn detail(&self) -> Option<&Terminal> {
        self.detail.as_ref().filter(|_| self.picked > 0).map(|d| &d.1)
    }

    /// The same, made when it isn't there yet.
    pub fn detail_at(&mut self, size: Size) -> Option<&mut Terminal> {
        if self.picked == 0 {
            self.detail = None;
            return None;
        }
        let shown = (self.picked, self.nodes[self.picked].counts);
        if self.detail.as_ref().is_none_or(|d| d.0 != shown) {
            self.detail = Some((shown, Terminal::reading(&self.text(self.picked), size)));
        }
        self.detail.as_mut().map(|d| &mut d.1)
    }

    fn pick(&mut self, at: usize) {
        self.picked = at;
        self.chosen = true;
    }

    /// Draw the tree in all of `ui`.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, view: &mut View, blocked: bool) -> Option<Go> {
        let id = egui::Id::unique("test-results");
        let mut go = None;
        view.focused = !blocked && ui.memory(|m| m.has_focus(id));
        if view.focused {
            go = self.keys(ui, view.hide_passed);
        }
        if self.head(ui, p, radius, view) {
            go = Some(Go::Failed);
        }
        let body = ui.available_rect_before_wrap();
        ui.interact(body, id, Sense::focusable_noninteractive());
        if view.focused {
            let filter = egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
        self.body(ui, p, view, id).or(go)
    }

    /// The totals and two buttons. Returns true to run the failed tests again.
    fn head(&self, ui: &mut Ui, p: &Palette, radius: u8, view: &mut View) -> bool {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line_soft));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        let place = egui::UiBuilder::new()
            .id_salt("test-head")
            .max_rect(rect.shrink2(vec2(8.0, 0.0)))
            .layout(layout);
        let mut bar = ui.new_child(place);
        bar.spacing_mut().item_spacing.x = 4.0;
        let tone = if view.hide_passed { Tone::Active } else { Tone::Normal };
        if icons::icon_button(&mut bar, p, radius, 24.0, Icon::Check, "Hide passed tests", tone).clicked() {
            view.hide_passed = !view.hide_passed;
        }
        let failed = self.nodes[0].count(How::Failed);
        let mut again = false;
        if failed > 0 && self.over {
            let style = ChipStyle {
                height: 22.0,
                pad: 7.0,
                gap: 5.0,
                radius,
                fill: Some(p.plate()),
                stroke: None,
                hover: p.hover,
            };
            let parts = vec![
                Part::Icon(Icon::Rerun, 12.0, p.error),
                Part::Text("Run failed".to_owned(), icons::ui_font(12.0), p.text),
            ];
            let tip = "Run only the failed tests again";
            again = icons::chip(&mut bar, p, &style, tip, parts).on_hover_text(tip).clicked();
        }
        let mut job = egui::text::LayoutJob::default();
        for (i, (how, text)) in self.summary().into_iter().enumerate() {
            let (font, color) = match how {
                How::Failed => (icons::semibold(12.0), p.error),
                How::Passed => (icons::ui_font(12.0), p.ok),
                _ => (icons::ui_font(12.0), p.muted),
            };
            job.append(&text, if i == 0 { 0.0 } else { 10.0 }, egui::TextFormat::simple(font, color));
        }
        bar.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            ui.add(egui::Label::new(job).truncate());
        });
        again
    }

    fn keys(&mut self, ui: &Ui, hide_passed: bool) -> Option<Go> {
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            return Some(Go::Editor);
        }
        let rows = self.rows(hide_passed);
        let at = rows.iter().position(|r| *r == self.picked).unwrap_or(0);
        let picked = rows.get(at).copied()?;
        let (last, page) = (rows.len() - 1, ((self.height / ROW_H) as usize).max(2) - 1);
        let open = !self.nodes[picked].inside.is_empty() && !self.is_closed(picked);
        let to = match () {
            () if key(Key::ArrowDown) => rows[(at + 1).min(last)],
            () if key(Key::ArrowUp) => rows[at.saturating_sub(1)],
            () if key(Key::PageDown) => rows[(at + page).min(last)],
            () if key(Key::PageUp) => rows[at.saturating_sub(page)],
            () if key(Key::Home) => rows[0],
            () if key(Key::End) => rows[last],
            () if open && key(Key::ArrowLeft) => {
                self.nodes[picked].closed = Some(true);
                picked
            }
            () if key(Key::ArrowLeft) => self.nodes[picked].parent,
            () if open && key(Key::ArrowRight) => rows[(at + 1).min(last)],
            () if key(Key::ArrowRight) => {
                self.nodes[picked].closed = Some(false);
                picked
            }
            () if key(Key::Enter) => return self.open(picked).map(Go::Open),
            () => return None,
        };
        self.pick(to);
        self.reveal = true;
        None
    }

    fn body(&mut self, ui: &mut Ui, p: &Palette, view: &View, id: egui::Id) -> Option<Go> {
        let rows = self.rows(view.hide_passed);
        let mut scroll = egui::ScrollArea::vertical().id_salt("tests").auto_shrink(false);
        // How tall the list is isn't known until it was drawn once.
        if self.reveal && self.height == 0.0 {
            ui.ctx().request_repaint();
        } else if std::mem::take(&mut self.reveal) {
            let top = rows.iter().position(|r| *r == self.picked).unwrap_or(0) as f32 * ROW_H;
            scroll = scroll.vertical_scroll_offset(self.scroll.clamp((top + ROW_H - self.height).max(0.0).min(top), top));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let (mut clicked, mut go) = (None, None);
        let out = scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for at in range.filter_map(|i| rows.get(i).copied()) {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let on = at == self.picked;
                if on {
                    ui.painter().rect_filled(rect, 0.0, if view.focused { p.select } else { p.select_soft });
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, p.hover);
                }
                let arrow = self.row(ui, p, rect, at, on);
                let label = format!("{}, {}", self.nodes[at].name, self.how(at).word());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, on, &label));
                let has_arrow = !self.nodes[at].inside.is_empty();
                let on_arrow = has_arrow && resp.interact_pointer_pos().is_some_and(|pos| pos.x < arrow);
                if resp.clicked() {
                    clicked = Some((at, on_arrow));
                }
                if resp.double_clicked() && !on_arrow {
                    go = self.open(at).map(Go::Open);
                }
            }
        });
        self.scroll = out.state.clamped_offset().y;
        self.height = out.inner_rect.height();
        if let Some((at, on_arrow)) = clicked {
            if on_arrow {
                self.nodes[at].closed = Some(!self.is_closed(at));
            } else {
                self.pick(at);
            }
            if go.is_none() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            ui.ctx().request_repaint();
        }
        go
    }

    /// Draw a row. Returns where its arrow ends.
    fn row(&self, ui: &Ui, p: &Palette, rect: egui::Rect, at: usize, on: bool) -> f32 {
        let (node, how) = (&self.nodes[at], self.how(at));
        let quiet = if on { p.text } else { p.muted };
        let (x, y) = (rect.left() + 14.0 + node.depth as f32 * 14.0, rect.center().y);
        if !node.inside.is_empty() {
            let arrow = if self.is_closed(at) { Icon::ChevR } else { Icon::ChevD };
            icons::paint(ui, arrow, pos2(x, y), 12.0, quiet);
        }
        let center = pos2(x + 17.0, y);
        let icon = match how {
            How::Passed => Some((Icon::Check, p.ok)),
            How::Failed => Some((Icon::Xc, p.error)),
            How::Skipped => Some((Icon::Minus, quiet)),
            How::Running => Some((Icon::More, p.ok)),
            How::Waiting => None,
        };
        match icon {
            Some((icon, color)) => icons::paint(ui, icon, center, 14.0, color),
            None => {
                ui.painter().circle_stroke(center, 4.0, Stroke::new(1.2, quiet));
            }
        }
        let mut right = 12.0;
        if node.count(How::Passed) + node.count(How::Failed) > 0 {
            let time = ui.painter().layout_no_wrap(time(node.time), icons::ui_font(12.0), quiet);
            right += time.size().x + 10.0;
            ui.painter().galley(pos2(rect.right() - right + 10.0, y - time.size().y / 2.0), time, quiet);
        }
        // A file shows its name first, as folders can be long.
        let is_file = node.depth == 1;
        let (folder, name) = node.name.rsplit_once('/').filter(|_| is_file).unwrap_or(("", &node.name));
        let font = if is_file { icons::semibold(13.0) } else { icons::ui_font(13.0) };
        let mut job = egui::text::LayoutJob::default();
        job.append(name, 0.0, egui::TextFormat::simple(font, p.text));
        if !folder.is_empty() {
            job.append(folder, 8.0, egui::TextFormat::simple(icons::ui_font(12.0), quiet));
        }
        crate::results::line(ui, rect, x + 30.0 - rect.left(), right, job);
        x + 8.0
    }
}

fn time(seconds: f64) -> String {
    match seconds {
        s if s < 1.0 => format!("{:.0} ms", s * 1000.0),
        s if s < 60.0 => format!("{s:.1} s"),
        s => format!("{} min {} s", s as u64 / 60, s as u64 % 60),
    }
}

/// Without the middle when there are too many lines.
fn shorten(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= MAX_LINES {
        return text.to_owned();
    }
    let half = MAX_LINES / 2;
    let left = format!("\x1b[0m\n… {} lines left out …\n", lines.len() - MAX_LINES);
    [&lines[..half], &[left.as_str()], &lines[lines.len() - half..]].concat().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(results: &mut Results, marks: &mut Marks, events: &[Value]) {
        for event in events {
            results.apply(event, marks);
        }
    }

    fn done(id: &str, how: &str) -> Value {
        json!({"kind": "done", "id": id, "how": how, "time": 0.5, "text": format!("{id} says hi"), "place": null})
    }

    fn totals(results: &Results) -> String {
        results.summary().into_iter().map(|s| s.1).collect::<Vec<_>>().join(", ")
    }

    fn started(marks: &mut Marks) -> Results {
        let mut results = Results::new(&Tests::default(), false, Path::new("base"), marks);
        let ids = [
            "t/test_a.py::TestX::test_1",
            "t/test_a.py::test_2[a::b]",
            "t/test_a.py::test_2[c]",
            "test_b.py::test_3",
        ];
        let tests: Vec<Value> = ids.iter().map(|id| json!([id, 3])).collect();
        play(
            &mut results,
            marks,
            &[json!({"kind": "begin", "root": "base"}), json!({"kind": "found", "tests": tests})],
        );
        results
    }

    #[test]
    fn results_are_a_tree_that_counts() {
        let mut marks = Marks::default();
        let mut results = started(&mut marks);
        assert_eq!(totals(&results), "4 to go");
        play(
            &mut results,
            &mut marks,
            &[
                json!({"kind": "start", "id": "t/test_a.py::TestX::test_1"}),
                done("t/test_a.py::TestX::test_1", "passed"),
                done("t/test_a.py::test_2[a::b]", "failed"),
                done("t/test_a.py::test_2[c]", "passed"),
                done("test_b.py::test_3", "skipped"),
            ],
        );
        results.end(false, &mut marks);
        assert_eq!(totals(&results), "1 failed, 2 passed, 1 skipped");
        let row = |i: &usize| (results.nodes[*i].depth, results.nodes[*i].name.as_str(), results.how(*i));
        assert_eq!(
            results.rows(false).iter().map(row).collect::<Vec<_>>(),
            [
                (0, "Test results", How::Failed),
                (1, "t/test_a.py", How::Failed),
                (2, "TestX", How::Passed),
                (3, "test_1", How::Passed),
                (2, "test_2", How::Failed),
                (3, "[a::b]", How::Failed),
                (3, "[c]", How::Passed),
                (1, "test_b.py", How::Skipped),
                (2, "test_3", How::Skipped),
            ]
        );
        assert_eq!(results.rows(true).len(), 6);
        // The first failed test is picked, and a class shows the output of all that is in it.
        assert_eq!(results.nodes[results.picked].name, "[a::b]");
        assert_eq!(
            results.text(results.known["t/test_a.py::TestX"]),
            "\x1b[1mTestX::test_1\x1b[0m\nt/test_a.py::TestX::test_1 says hi"
        );
        assert!((results.nodes[0].time - 2.0).abs() < 1e-9);
    }

    #[test]
    fn the_gutter_knows_how_tests_and_classes_went() {
        let mut marks = Marks::default();
        let mut results = started(&mut marks);
        play(
            &mut results,
            &mut marks,
            &[
                done("t/test_a.py::TestX::test_1", "passed"),
                done("t/test_a.py::test_2[a::b]", "failed"),
                done("t/test_a.py::test_2[c]", "passed"),
            ],
        );
        let file = key(&Path::new("base").join("t/test_a.py"));
        let of = |marks: &Marks, name: &str| marks.of(&file, &[name.to_owned()], &[]);
        assert_eq!(of(&marks, "TestX"), Some(How::Passed));
        assert_eq!(of(&marks, "test_2"), Some(How::Failed));
        assert_eq!(of(&marks, "test_9"), None);
        // Only one of them runs again.
        let one = Tests {
            names: vec!["test_2".to_owned()],
            file: "t/test_a.py".to_owned(),
            ..Tests::default()
        };
        marks.forget(&one, Path::new("base"));
        assert_eq!((of(&marks, "TestX"), of(&marks, "test_2")), (Some(How::Passed), None));
        marks.forget(&Tests::default(), Path::new("base"));
        assert_eq!(of(&marks, "TestX"), None);
    }

    #[test]
    fn a_test_that_takes_the_run_down_has_failed_and_a_stopped_one_has_not() {
        for (stopped, how) in [(false, How::Failed), (true, How::Waiting)] {
            let mut marks = Marks::default();
            let mut results = started(&mut marks);
            play(&mut results, &mut marks, &[json!({"kind": "start", "id": "test_b.py::test_3"})]);
            results.end(stopped, &mut marks);
            assert_eq!(results.how(results.known["test_b.py::test_3"]), how);
            assert_eq!(results.how(results.known["t/test_a.py"]), How::Waiting);
        }
    }

    #[test]
    fn script_tests_can_have_anything_in_their_names() {
        let mut marks = Marks::default();
        let mut results = Results::new(&Tests::default(), false, Path::new("base"), &mut marks);
        let id = |names: &[&str]| json!(names).to_string();
        let (one, two) = (id(&["a.test.ts", "x::y [1]", "adds 1"]), id(&["a.test.ts", "x::y [1]", "other"]));
        let events = [
            json!({"kind": "begin", "root": "base"}),
            json!({"kind": "text", "id": id(&["a.test.ts"]), "text": "hello"}),
            json!({"kind": "found", "tests": [[one, 0], [two, 0]]}),
            // It failed at first, and then ran again.
            done(&one, "failed"),
            done(&one, "passed"),
            done(&two, "failed"),
            done(&id(&["b.test.ts"]), "failed"),
        ];
        play(&mut results, &mut marks, &events);
        assert_eq!(totals(&results), "2 failed, 1 passed");
        assert!((results.nodes[0].time - 1.5).abs() < 1e-9);
        assert!(results.text(1).starts_with("hello\n\n\x1b[1mx::y [1] > adds 1\x1b[0m\n"));
        let test = |name: String| Test {
            names: vec!["x::y [1]".to_owned(), name],
            line: 0,
        };
        let (open, sure) = (test(format!("{ANY}")), test("other".to_owned()));
        let file = key(&Path::new("base").join("a.test.ts"));
        assert_eq!(marks.of(&file, &open.names, &[open.clone(), sure.clone()]), Some(How::Passed));
        assert_eq!(marks.of(&file, &open.names[..1], &[open.clone(), sure]), Some(How::Failed));
        assert_eq!(marks.of(&key(&Path::new("base").join("b.test.ts")), &[], &[]), None);
    }

    #[test]
    fn long_output_loses_its_middle() {
        let text = (0..MAX_LINES + 10).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
        let short = shorten(&text);
        assert!(short.starts_with("0\n1\n") && short.ends_with("3009") && short.contains("… 10 lines left out …"));
        assert_eq!(shorten("a\nb"), "a\nb");
    }
}
