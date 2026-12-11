//! The language servers of the project. One starts when a file in its language is open and the folder is
//! trusted, hears about every change, and stops once its last file has been closed for a while.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use codecraft_lsp::{Can, Client, Completes, Edits, Event, Fix, Item, Location, Problem, Setup, Severity, Span};
use codecraft_syntax::Lang;
use codecraft_text::Rope;
use serde_json::{Value, json};

use crate::editor::Doc;
use crate::external::Programs;
use crate::packs::Role;
use crate::setup::{self, Kind, Launch, Missing, Python};

/// A server without open files stops after this long.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// A server that keeps stopping is started again at most this often in `CRASH_TIME`.
const MAX_CRASHES: usize = 3;
const CRASH_TIME: Duration = Duration::from_secs(3 * 60);
const SETTINGS: &str = "languages.txt";

type Environment = Option<(PathBuf, Option<SystemTime>)>;

fn environment(root: &Path) -> Environment {
    let found = setup::environment(root)?;
    let changed = setup::packages_changed(&found);
    Some((found, changed))
}

/// A file for a server: where it is, its revision and text.
type Known<'a> = (&'a Path, u64, &'a Rope);

enum State {
    /// Not looked for yet.
    New,
    Looking(mpsc::Receiver<Result<Launch, Missing>>),
    Missing(Missing),
    Installing(mpsc::Receiver<Result<(), String>>),
    Removing(mpsc::Receiver<Result<(), String>>),
    Found(Launch),
    /// Looking for the Python of the project first.
    Preparing(Launch, mpsc::Receiver<Option<Python>>),
    Running(Launch, Client, mpsc::Receiver<Event>),
}

struct Server {
    kind: Kind,
    /// The Python of the project.
    python: Option<Python>,
    /// The environment in the project when the server started, and when its packages last changed.
    environment: Environment,
    state: State,
    /// The revision of each open file it knows.
    open: HashMap<PathBuf, u64>,
    problems: BTreeMap<PathBuf, Vec<Problem>>,
    busy: Option<String>,
    /// What it can do, once it is ready.
    can: Option<Can>,
    crashes: Vec<Instant>,
    /// Why it isn't used until the user says so.
    failed: Option<String>,
    /// Since when no file needs it.
    unused: Option<Instant>,
    /// What it is doing, for a formatter or linter.
    programs: Programs,
}

/// What the bar above the code says.
#[derive(Debug, PartialEq, Eq)]
pub enum Bar {
    Install(Kind),
    Installing(Kind),
    /// Something to install first, and where to get it.
    Tool(Kind, &'static str, &'static str),
    Failed(Kind, String),
    Trust,
}

/// How far a language is, for the Languages page.
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Looking,
    Missing,
    /// Something to install first, and where to get it.
    Tool(&'static str, &'static str),
    Installing,
    Removing,
    Installed {
        /// By CodeCraft.
        own: bool,
        running: bool,
    },
    /// Why, and what to do about it.
    Failed(String, Answer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Install(Kind),
    Remove(Kind),
    Retry(Kind),
    Trust,
    NotNow,
    Never(Kind),
}

pub struct Servers {
    root: PathBuf,
    /// The settings folder. `None` keeps everything in memory.
    dir: Option<PathBuf>,
    list: Vec<Server>,
    /// Whether the files in a folder use a tool, as far as was looked.
    used: HashMap<(Kind, PathBuf), bool>,
    /// Files without a tab that a server has to know for a while.
    extra: Option<(Kind, BTreeMap<PathBuf, Rope>)>,
    trusted: Vec<String>,
    /// Languages to never ask about, by name.
    skipped: Vec<String>,
    /// Not asked about again until the app starts again.
    later: Vec<Kind>,
    trust_later: bool,
    /// Answers to questions, for `take_answers`.
    answers: Vec<(Kind, Event)>,
    /// Look for every server, also without files for it: the Languages page is open.
    pub look: bool,
}

impl Servers {
    pub fn new(root: &Path, dir: Option<PathBuf>) -> Servers {
        let text = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(SETTINGS)).ok()).unwrap_or_default();
        let all = |key: &str| {
            text.lines()
                .filter_map(|l| l.strip_prefix(key))
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let trusted: Vec<String> = all("trust ");
        crate::git::set_trusted(&trusted);
        Servers {
            root: root.to_path_buf(),
            list: fresh(),
            used: HashMap::new(),
            extra: None,
            trusted,
            skipped: all("skip "),
            later: Vec::new(),
            trust_later: false,
            answers: Vec::new(),
            look: false,
            dir,
        }
    }

    fn save(&self) -> std::io::Result<()> {
        crate::git::set_trusted(&self.trusted);
        let Some(dir) = &self.dir else { return Ok(()) };
        std::fs::create_dir_all(dir)?;
        let trusted = self.trusted.iter().map(|t| format!("trust {t}\n"));
        let skipped = self.skipped.iter().map(|s| format!("skip {s}\n"));
        std::fs::write(dir.join(SETTINGS), trusted.chain(skipped).collect::<String>())
    }

    /// Trust a new folder, or not. An older one in the same place may have been trusted.
    pub fn trust(&mut self, folder: &Path, trusted: bool) -> std::io::Result<()> {
        let folder = folder.to_string_lossy();
        self.trusted.retain(|t| *t != folder);
        if trusted {
            self.trusted.push(folder.into_owned());
        }
        self.save()
    }

    pub fn is_trusted(&self) -> bool {
        self.trusted.iter().any(|t| self.root.starts_with(t))
    }

    /// Every language and how far it is.
    pub fn status(&self) -> impl Iterator<Item = (Kind, Status)> {
        self.list.iter().filter(|s| !s.kind.is_tool()).map(|s| {
            let status = match (&s.state, &s.failed) {
                (State::Installing(_), _) => Status::Installing,
                (State::Removing(_), _) => Status::Removing,
                (State::Missing(Missing::Server), Some(why)) => Status::Failed(why.clone(), Answer::Install(s.kind)),
                (_, Some(why)) => Status::Failed(why.clone(), Answer::Retry(s.kind)),
                (State::New | State::Looking(_), _) => Status::Looking,
                (State::Missing(Missing::Server), _) => Status::Missing,
                (State::Missing(Missing::Tool(name, url)), _) => Status::Tool(name, url),
                (State::Found(launch) | State::Preparing(launch, _), _) => Status::Installed {
                    own: launch.own,
                    running: false,
                },
                (State::Running(launch, ..), _) => Status::Installed {
                    own: launch.own,
                    running: true,
                },
            };
            (s.kind, status)
        })
    }

    /// Where the servers from npm go.
    fn folder(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("servers"))
    }

    /// What to ask or say above a file, and what that is about.
    pub fn notice(&self, lang: Lang, path: &Path) -> Option<(Kind, Bar)> {
        let of = |kind: Kind| Some((kind, self.bar(kind, path)?));
        // Tools, formatters and linters only say here that the folder has to be trusted.
        let trust = || {
            let all = Kind::for_lang(lang).into_iter().filter(|k| !k.is_tool() || self.uses(*k, path));
            all.filter_map(of).find(|b| b.1 == Bar::Trust)
        };
        Kind::of(lang).and_then(of).or_else(trust)
    }

    /// Whether the project uses a tool for a file.
    fn uses(&self, kind: Kind, path: &Path) -> bool {
        let folder = path.parent().unwrap_or(path).to_path_buf();
        self.used.get(&(kind, folder)).copied().unwrap_or(false)
    }

    fn look_for_tools(&mut self, tabs: &[Doc]) {
        for (kind, path) in tabs.iter().filter_map(|t| Kind::tool(t.lang).zip(t.path())) {
            let folder = path.parent().unwrap_or(path);
            if covers(&self.root, path) && !self.used.contains_key(&(kind, folder.to_path_buf())) {
                let used = kind.used(&self.root, folder);
                self.used.insert((kind, folder.to_path_buf()), used);
            }
        }
    }

    /// Look again which tools the project has.
    pub fn check_tools(&mut self) {
        self.used.clear();
        for server in self.list.iter_mut().filter(|s| s.kind.is_tool()) {
            if matches!(server.state, State::Missing(_)) {
                server.state = State::New;
            }
        }
    }

    fn bar(&self, kind: Kind, path: &Path) -> Option<Bar> {
        let server = self.list.iter().find(|s| s.kind == kind)?;
        if !covers(&self.root, path) {
            return None;
        }
        let quiet = self.later.contains(&kind) || self.skipped.iter().any(|s| s == kind.name());
        match (&server.state, &server.failed) {
            (State::Installing(_), _) => Some(Bar::Installing(kind)),
            _ if quiet => None,
            (_, Some(why)) => Some(Bar::Failed(kind, why.clone())),
            (State::Missing(Missing::Server), _) => Some(Bar::Install(kind)),
            (State::Missing(Missing::Tool(name, url)), _) => Some(Bar::Tool(kind, name, url)),
            (State::Found(_), _) if !self.is_trusted() && !self.trust_later => Some(Bar::Trust),
            _ => None,
        }
    }

    /// Do what was picked in the bar of a file in `kind`. Installing and removing take the formatter and linter of
    /// its language along.
    pub fn answer(&mut self, kind: Kind, answer: Answer, ctx: &egui::Context) -> std::io::Result<()> {
        let together = |servers: &Servers, wanted: fn(&State) -> bool| -> Vec<Kind> {
            let same = |k: Kind| kind.group().is_some() && k.group() == kind.group() && k != kind;
            servers.list.iter().filter(|s| same(s.kind) && wanted(&s.state)).map(|s| s.kind).collect()
        };
        let mut result = self.answer_one(kind, answer, ctx);
        let more = match answer {
            Answer::Install(_) => together(self, |state| matches!(state, State::Missing(Missing::Server)))
                .into_iter()
                .map(Answer::Install)
                .collect(),
            Answer::Remove(_) => together(self, |state| matches!(state, State::Found(l) | State::Running(l, ..) if l.own))
                .into_iter()
                .map(Answer::Remove)
                .collect(),
            _ => Vec::new(),
        };
        for other in more {
            let kind = match other {
                Answer::Install(k) | Answer::Remove(k) => k,
                _ => continue,
            };
            result = result.and(self.answer_one(kind, other, ctx));
        }
        result
    }

    fn answer_one(&mut self, kind: Kind, answer: Answer, ctx: &egui::Context) -> std::io::Result<()> {
        let folder = self.folder();
        let trust = matches!(self.bar(kind, &self.root), Some(Bar::Trust));
        let Some(server) = self.list.iter_mut().find(|s| s.kind == kind) else {
            return Ok(());
        };
        match answer {
            // Pressed again while it goes on, as Install all can.
            Answer::Install(_) if matches!(server.state, State::Installing(_)) => {}
            Answer::Install(kind) => {
                server.failed = None;
                server.state = State::Installing(later(ctx, move || kind.install(folder.as_deref())));
                self.later.retain(|k| *k != kind);
                if self.skipped.iter().any(|s| s == kind.name()) {
                    self.skipped.retain(|s| s != kind.name());
                    return self.save();
                }
            }
            Answer::Remove(kind) => {
                server.failed = None;
                // This stops it when it runs.
                server.state = State::Removing(later(ctx, move || kind.remove(folder.as_deref())));
                // No need to offer it again right away.
                if !self.skipped.iter().any(|s| s == kind.name()) {
                    self.skipped.push(kind.name().to_owned());
                }
                return self.save();
            }
            Answer::Retry(_) => server.reset(),
            Answer::NotNow if trust => self.trust_later = true,
            Answer::NotNow => self.later.push(kind),
            Answer::Trust => {
                self.trusted.push(self.root.to_string_lossy().into_owned());
                return self.save();
            }
            Answer::Never(kind) => {
                self.skipped.push(kind.name().to_owned());
                return self.save();
            }
        }
        Ok(())
    }

    /// The packs were read again, so start over with what they name now.
    pub fn reload(&mut self) {
        self.list = fresh();
        self.used.clear();
        self.later.clear();
        self.extra = None;
        self.answers.clear();
    }

    /// Ask everything again and start over.
    pub fn restart(&mut self) -> std::io::Result<()> {
        self.used.clear();
        self.later.clear();
        self.trust_later = false;
        self.list.iter_mut().for_each(Server::reset);
        let skipped = !std::mem::take(&mut self.skipped).is_empty();
        if skipped { self.save() } else { Ok(()) }
    }

    /// Tell the servers about the open files and hear what they found. Returns files whose problems
    /// changed, and something to tell the user.
    pub fn tick(&mut self, tabs: &[Doc], ctx: &egui::Context) -> (BTreeSet<PathBuf>, Option<String>) {
        let mut changed = BTreeSet::new();
        let mut note = None;
        let (folder, trusted, look) = (self.folder(), self.is_trusted(), self.look);
        self.look_for_tools(tabs);
        for n in 0..self.list.len() {
            let kind = self.list[n].kind;
            let ours = tabs.iter().filter_map(|t| Some((t.path()?, t)));
            let ours = ours.filter(|(path, t)| covers(&self.root, path) && self.is_for(kind, t.lang, path));
            let mut ours: Vec<Known> = ours.map(|(path, t)| (path, t.buffer.revision(), t.buffer.rope())).collect();
            if let Some((_, extra)) = self.extra.as_ref().filter(|e| e.0 == kind) {
                let open: Vec<&Path> = ours.iter().map(|o| o.0).collect();
                ours.extend(
                    extra
                        .iter()
                        .filter(|e| !open.contains(&e.0.as_path()))
                        .map(|(path, text)| (path.as_path(), 0, text)),
                );
            }
            let server = &mut self.list[n];
            if look && !kind.is_tool() && matches!(server.state, State::New) {
                server.find(&folder, &self.root, ctx);
            }
            let worked = server.failed.is_none();
            server.step(&folder, &self.root, trusted && worked, !ours.is_empty(), &mut changed, ctx);
            server.hear(&self.root, &mut changed, &mut note, &mut self.answers);
            server.tell(&ours);
            if trusted && worked {
                server.run_programs(&self.root, &ours, &mut changed, &mut note, &mut self.answers, ctx);
            }
            // The languages have a bar for this.
            if let Some(why) = server.failed.as_ref().filter(|_| worked && kind.is_tool()) {
                note = Some(format!("What runs {} {why}", kind.name()));
            }
        }
        (changed, note)
    }

    fn is_for(&self, kind: Kind, lang: Lang, path: &Path) -> bool {
        if kind.is_tool() {
            Kind::tool(lang) == Some(kind) && self.uses(kind, path)
        } else {
            Kind::of(lang) == Some(kind) || kind.serves(lang)
        }
    }

    /// The servers, formatter and linter for a file, the project's own tools first.
    pub fn kinds(&self, doc: &Doc) -> Vec<Kind> {
        let Some(path) = doc.path() else { return Vec::new() };
        let all = Kind::for_lang(doc.lang).into_iter();
        all.filter(|k| self.is_for(*k, doc.lang, path)).collect()
    }

    /// Whether a server will know a file in a moment.
    pub fn is_starting(&self, kind: Kind, doc: &Doc) -> bool {
        let Some(server) = self.list.iter().find(|s| s.kind == kind && s.failed.is_none()) else {
            return false;
        };
        let soon = match &server.state {
            // A formatter is ready once it is found.
            State::Found(_) => kind.is_server(),
            State::New | State::Looking(_) | State::Preparing(..) => true,
            State::Running(..) => server.can.is_none(),
            _ => false,
        };
        soon && self.is_trusted() && doc.path().is_some_and(|p| covers(&self.root, p))
    }

    /// What one of the servers of a file can do, once it knows the file.
    pub fn can_in(&self, kind: Kind, doc: &Doc) -> Option<&Can> {
        let (server, _) = self.running(kind)?;
        server.can.as_ref().filter(|_| doc.path().is_some_and(|p| server.open.contains_key(p)))
    }

    /// Ask what can be done at a place, about `problem` or in general. With `only`, just for that kind.
    pub fn fixes(&self, kind: Kind, doc: &Doc, at: &std::ops::Range<usize>, problem: Option<&Problem>, only: Option<&str>) -> Option<u64> {
        self.can_in(kind, doc).filter(|c| c.fixes)?;
        let (server, client) = self.running(kind)?;
        let path = doc.path()?;
        let span = (doc.server_place(at.start), doc.server_place(at.end));
        let mut about = Vec::new();
        if let Some(problem) = problem {
            // Each only knows its own.
            server.problems.get(path)?.iter().find(|q| q.raw == problem.raw)?;
            let mut raw = problem.raw.clone();
            let place = |at: (u32, u32)| json!({ "line": at.0, "character": at.1 });
            raw["range"] = json!({ "start": place(span.0), "end": place(span.1) });
            about.push(raw);
        }
        Some(client.fixes(path, span, &about, only))
    }

    /// Ask for what a fix changes, if the server tells that later.
    pub fn resolve_fix(&self, kind: Kind, fix: &Fix) -> Option<u64> {
        let (server, client) = self.running(kind)?;
        server.can.as_ref().filter(|c| c.fixes_later).map(|_| client.resolve_fix(fix))
    }

    /// Let a server run one of its commands.
    pub fn run(&self, kind: Kind, name: &str, arguments: &Value) -> Option<u64> {
        let (server, client) = self.running(kind)?;
        let known = server.can.as_ref()?.commands.iter().any(|c| c == name);
        known.then(|| client.run(name, arguments))
    }

    /// Tell whether the changes a server asked for were made.
    pub fn applied(&self, kind: Kind, id: Value, applied: bool) {
        if let Some((_, client)) = self.running(kind) {
            client.applied(id, applied);
        }
    }

    /// The formatter of a pack that wasn't found for a language, and its name.
    pub fn missing_formatter(&self, lang: Lang) -> Option<&'static str> {
        let missing = |s: &Server| match s.state {
            State::Missing(Missing::Tool(name, _)) if s.kind.role() == Some(Role::Formatter) && s.kind.serves(lang) => Some(name),
            _ => None,
        };
        self.list.iter().find_map(missing)
    }

    /// Run the formatter of a pack on a whole file.
    fn run_formatter(&mut self, kind: Kind, doc: &Doc, ctx: &egui::Context) -> Option<u64> {
        if !self.is_trusted() {
            return None;
        }
        let path = doc.path().filter(|p| covers(&self.root, p))?;
        let server = self.list.iter_mut().find(|s| s.kind == kind && s.failed.is_none())?;
        let State::Found(launch) = &server.state else { return None };
        let command = launch.command_for(&self.root, path);
        let end = doc.server_place(doc.buffer.len_chars());
        Some(server.programs.format(command, doc.buffer.rope().to_string(), end, ctx))
    }

    /// Ask for a file to be formatted, or a part of it.
    pub fn format(&mut self, kind: Kind, doc: &Doc, part: Option<Span>, ctx: &egui::Context) -> Option<u64> {
        if kind.role() == Some(Role::Formatter) {
            // A program only does a whole file.
            return part.is_none().then(|| self.run_formatter(kind, doc, ctx))?;
        }
        self.can_in(kind, doc).filter(|c| if part.is_some() { c.format_part } else { c.format })?;
        let (tab, spaces) = doc.indent();
        Some(self.running(kind)?.1.format(doc.path()?, part, tab, spaces))
    }

    /// Ask whether the name at the caret can be changed, if the server can tell.
    pub fn can_rename(&self, doc: &Doc) -> Option<(Kind, u64)> {
        self.ask(doc, |c| c.can_rename, |client, path| client.can_rename(path, doc.server_place(doc.sel.head)))
    }

    /// Give the thing at a place in a file that the server knows another name.
    pub fn rename(&self, kind: Kind, path: &Path, at: (u32, u32), name: &str) -> Option<u64> {
        Some(self.running(kind)?.1.rename(path, at, name))
    }

    /// Let a server know files that have no tab, until the next call.
    pub fn know(&mut self, files: Option<(Kind, BTreeMap<PathBuf, Rope>)>) {
        self.extra = files;
    }

    fn running(&self, kind: Kind) -> Option<(&Server, &Client)> {
        self.list.iter().filter(|s| s.kind == kind).find_map(|s| match &s.state {
            State::Running(_, client, _) => Some((s, client)),
            _ => None,
        })
    }

    /// What the server of a file can do, if there is one that knows the file.
    pub fn can(&self, doc: &Doc) -> Option<&Can> {
        self.can_in(Kind::of(doc.lang)?, doc)
    }

    /// Ask the server of a file something, if it `can`. The answer has the same number.
    fn ask(&self, doc: &Doc, can: impl Fn(&Can) -> bool, ask: impl Fn(&Client, &Path) -> u64) -> Option<(Kind, u64)> {
        self.can(doc).filter(|c| can(c))?;
        let kind = Kind::of(doc.lang)?;
        Some((kind, ask(self.running(kind)?.1, doc.path()?)))
    }

    /// Ask what is known about the name at `at`.
    pub fn hover(&self, doc: &Doc, at: usize) -> Option<(Kind, u64)> {
        self.ask(doc, |c| c.hover, |client, path| client.hover(path, doc.server_place(at)))
    }

    /// Ask for the parameters of the call around the caret. `again` when they are on screen already.
    pub fn calls(&self, doc: &Doc, typed: Option<char>, again: bool) -> Option<(Kind, u64)> {
        let at = doc.server_place(doc.sel.head);
        self.ask(doc, |c| c.calls.is_some(), |client, path| client.calls(path, at, typed, again))
    }

    /// Ask where the name at the caret is defined.
    pub fn definition(&self, doc: &Doc) -> Option<(Kind, u64)> {
        self.ask(doc, |c| c.definition, |client, path| client.definition(path, doc.server_place(doc.sel.head)))
    }

    /// Ask where the name at the caret is used.
    pub fn usages(&self, doc: &Doc) -> Option<(Kind, u64)> {
        self.ask(doc, |c| c.usages, |client, path| client.usages(path, doc.server_place(doc.sel.head)))
    }

    /// What the server of a file can complete at its caret, if there is one that can.
    pub fn completes(&self, doc: &Doc) -> Option<&Completes> {
        // Ours doesn't look into the scripts of a page.
        let script = doc.lang == Lang::Html && doc.lang_at_caret() == Lang::JavaScript;
        self.can(doc).map(|c| &c.completes).filter(|c| c.names && !script)
    }

    /// Ask what can stand at the caret, after `typed` if that led to it. The answer has the same number.
    pub fn complete(&self, doc: &Doc, typed: Option<char>) -> Option<(Kind, u64)> {
        self.completes(doc)?;
        let kind = Kind::of(doc.lang)?;
        let (_, client) = self.running(kind)?;
        Some((kind, client.complete(doc.path()?, doc.server_place(doc.sel.head), typed)))
    }

    /// Ask for the rest of an item, if the server has more to tell.
    pub fn resolve(&self, kind: Kind, item: &Item) -> Option<u64> {
        let (server, client) = self.running(kind)?;
        server.can.as_ref().filter(|c| c.completes.more).map(|_| client.resolve(item))
    }

    /// An answer is no longer needed.
    pub fn forget(&self, kind: Kind, id: u64) {
        if let Some((_, client)) = self.running(kind) {
            client.forget(id);
        }
    }

    pub fn take_answers(&mut self) -> Vec<(Kind, Event)> {
        std::mem::take(&mut self.answers)
    }

    /// Whether a server is still getting ready or checking.
    pub fn is_busy(&self, kind: Kind) -> bool {
        self.running(kind).is_some_and(|r| r.0.busy.is_some())
    }

    /// The Python that the running server uses.
    pub fn python(&self) -> Option<&Python> {
        self.running(Kind::Python)?.0.python.as_ref()
    }

    /// Start the Python server again when the project got another environment or other packages.
    pub fn check_python(&mut self) {
        let now = self.running(Kind::Python).map(|_| environment(&self.root));
        if let Some(now) = now
            && let Some(server) = self.list.iter_mut().find(|s| s.kind == Kind::Python)
            && server.environment != now
        {
            server.state = State::New;
        }
    }

    /// A file was written by the app.
    pub fn saved(&mut self, path: &Path) {
        for server in &mut self.list {
            server.programs.saved(path);
            if let State::Running(_, client, _) = &server.state
                && server.open.contains_key(path)
            {
                client.saved(path);
            }
        }
    }

    /// Files changed on disk.
    pub fn files_changed(&mut self, paths: &BTreeSet<PathBuf>) {
        let sets_up = |p: &PathBuf| ["package.json", "pyproject.toml", "ruff.toml", ".ruff.toml"].iter().any(|n| p.ends_with(n));
        if paths.iter().any(sets_up) {
            self.check_tools();
        }
        for server in &self.list {
            let State::Running(_, client, _) = &server.state else { continue };
            client.files_changed(paths);
            // Rust is only checked again after a save, and other programs save files too. A check can write
            // files itself, which must not start the next one.
            let rust = |p: &PathBuf| p.extension().is_some_and(|e| e == "rs" || e == "toml");
            if server.kind == Kind::Rust
                && server.busy.is_none()
                && paths.iter().any(rust)
                && let Some(open) = server.open.keys().next()
            {
                client.saved(open);
            }
        }
    }

    /// Everything known to be wrong with a file.
    pub fn problems(&self, path: &Path) -> Vec<Problem> {
        self.list.iter().filter_map(|s| s.problems.get(path)).flatten().cloned().collect()
    }

    /// Every file with problems.
    pub fn all(&self) -> BTreeMap<&Path, Vec<&Problem>> {
        let mut all: BTreeMap<&Path, Vec<&Problem>> = BTreeMap::new();
        for (path, list) in self.list.iter().flat_map(|s| &s.problems) {
            all.entry(path).or_default().extend(list);
        }
        all
    }

    /// How many errors and warnings there are.
    pub fn count(&self) -> (usize, usize) {
        let all = || self.list.iter().flat_map(|s| s.problems.values().flatten());
        let of = |severity| all().filter(|p| p.severity == severity).count();
        (of(Severity::Error), of(Severity::Warning))
    }

    pub fn is_running(&self) -> bool {
        self.list.iter().any(|s| matches!(s.state, State::Running(..)))
    }

    /// What a server is busy with.
    pub fn busy(&self) -> Option<String> {
        let busy = self.list.iter().find_map(|s| Some((s.kind, s.busy.as_ref()?)));
        busy.map(|(kind, text)| format!("{}: {text}", kind.name()))
    }
}

/// Nothing looked for yet.
fn fresh() -> Vec<Server> {
    let server = |kind| Server {
        kind,
        python: None,
        environment: None,
        state: State::New,
        open: HashMap::new(),
        problems: BTreeMap::new(),
        busy: None,
        can: None,
        crashes: Vec::new(),
        failed: None,
        unused: None,
        programs: Programs::default(),
    };
    Kind::all().into_iter().map(server).collect()
}

/// Whether a file is in the project. Without a folder none is.
fn covers(root: &Path, path: &Path) -> bool {
    !root.as_os_str().is_empty() && path.starts_with(root)
}

/// Run something on another thread.
fn later<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    codecraft_text::background::run(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

impl Server {
    /// Forget everything and look for the server again. An install that is running carries on.
    fn reset(&mut self) {
        if !matches!(self.state, State::Installing(_) | State::Removing(_)) {
            self.state = State::New;
        }
        self.failed = None;
        self.crashes.clear();
    }

    fn find(&mut self, folder: &Option<PathBuf>, root: &Path, ctx: &egui::Context) {
        let (kind, folder, root) = (self.kind, folder.clone(), root.to_path_buf());
        self.state = State::Looking(later(ctx, move || kind.find(folder.as_deref(), &root)));
    }

    /// Get closer to running when it is needed, and stop when it isn't.
    fn step(&mut self, folder: &Option<PathBuf>, root: &Path, allowed: bool, needed: bool, changed: &mut BTreeSet<PathBuf>, ctx: &egui::Context) {
        if needed {
            self.unused = None;
        } else if !self.problems.is_empty() || matches!(self.state, State::Running(..)) {
            let since = *self.unused.get_or_insert_with(Instant::now);
            ctx.request_repaint_after(IDLE.saturating_sub(since.elapsed()));
            if since.elapsed() >= IDLE {
                self.state = State::New;
            }
        }
        if needed && matches!(self.state, State::New) {
            self.find(folder, root, ctx);
        }
        self.state = match std::mem::replace(&mut self.state, State::New) {
            State::Looking(rx) => match rx.try_recv() {
                Ok(Ok(launch)) => State::Found(launch),
                Ok(Err(missing)) => State::Missing(missing),
                Err(mpsc::TryRecvError::Empty) => State::Looking(rx),
                Err(mpsc::TryRecvError::Disconnected) => State::Missing(Missing::Server),
            },
            State::Installing(rx) => match rx.try_recv() {
                Ok(Ok(())) => State::New,
                Ok(Err(why)) => {
                    self.failed = Some(format!("couldn't be installed: {why}"));
                    State::Missing(Missing::Server)
                }
                Err(mpsc::TryRecvError::Empty) => State::Installing(rx),
                Err(mpsc::TryRecvError::Disconnected) => State::New,
            },
            State::Removing(rx) => match rx.try_recv() {
                Ok(Err(why)) => {
                    self.failed = Some(format!("couldn't be removed: {why}"));
                    State::New
                }
                Err(mpsc::TryRecvError::Empty) => State::Removing(rx),
                _ => State::New,
            },
            State::Found(launch) if needed && allowed && self.kind == Kind::Python => {
                self.environment = environment(root);
                let (root, other) = (root.to_path_buf(), launch.python.clone());
                State::Preparing(launch, later(ctx, move || Python::find(&root, other)))
            }
            State::Found(launch) if needed && allowed && self.kind.is_server() => self.start(launch, root, ctx),
            State::Preparing(launch, rx) => match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => State::Preparing(launch, rx),
                found => {
                    self.python = found.ok().flatten();
                    self.start(launch, root, ctx)
                }
            },
            state => state,
        };
        // A formatter or linter does its work without running.
        let ready = !self.kind.is_server() && matches!(self.state, State::Found(_));
        if !ready && !matches!(self.state, State::Running(..)) {
            self.programs.clear();
            changed.extend(std::mem::take(&mut self.problems).into_keys());
            self.open.clear();
            self.busy = None;
            self.can = None;
        }
    }

    fn start(&mut self, launch: Launch, root: &Path, ctx: &egui::Context) -> State {
        let setup = Setup {
            command: launch.command(root),
            root: root.to_path_buf(),
            options: self.kind.options(),
            settings: self.kind.settings(self.python.as_ref().map(|p| p.path.as_path())),
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let started = Client::start(setup, move |event| {
            let _ = tx.send(event);
            ctx.request_repaint();
        });
        match started {
            Ok(client) => State::Running(launch, client, rx),
            Err(e) => {
                self.failed = Some(format!("couldn't be started: {e}"));
                State::Found(launch)
            }
        }
    }

    fn hear(&mut self, root: &Path, changed: &mut BTreeSet<PathBuf>, note: &mut Option<String>, answers: &mut Vec<(Kind, Event)>) {
        let State::Running(launch, _, events) = &self.state else { return };
        let mut stopped = None;
        for event in events.try_iter() {
            match event {
                Event::Ready(can) => self.can = Some(can),
                Event::Fixes(id, all) => {
                    let ours = |mut fix: Fix| {
                        fix.edits = fix.edits.map(|e| changed_under(root, e));
                        fix
                    };
                    answers.push((self.kind, Event::Fixes(id, all.into_iter().map(ours).collect())));
                }
                Event::Fix(id, mut found) => {
                    if let Ok(fix) = &mut found {
                        fix.edits = fix.edits.take().map(|e| changed_under(root, e));
                    }
                    answers.push((self.kind, Event::Fix(id, found)));
                }
                Event::Renamed(id, edits) => answers.push((self.kind, Event::Renamed(id, edits.map(|e| changed_under(root, e))))),
                Event::Apply(id, edits) => answers.push((self.kind, Event::Apply(id, changed_under(root, edits)))),
                Event::Places(id, found) => {
                    let ours = |mut at: Location| {
                        at.path = under(root, &at.path).unwrap_or(at.path);
                        at
                    };
                    let found = found.map(|all| all.into_iter().map(ours).collect());
                    answers.push((self.kind, Event::Places(id, found)));
                }
                Event::Busy(busy) => self.busy = busy,
                Event::Message(text) => *note = Some(text.lines().next().unwrap_or_default().chars().take(200).collect()),
                Event::Problems(path, mut list) => {
                    let Some(path) = under(root, &path) else { continue };
                    list.retain(|p| p.severity != Severity::Hint || p.unused);
                    // rust-analyzer comes before rustc, whose first line says less.
                    list.sort_by(|a, b| (a.start, a.severity, &a.source).cmp(&(b.start, b.severity, &b.source)));
                    list.dedup_by(|b, a| same(a, b));
                    if list.is_empty() {
                        self.problems.remove(&path);
                    } else {
                        self.problems.insert(path.clone(), list);
                    }
                    changed.insert(path);
                }
                Event::Stopped(why) => stopped = Some((launch.clone(), why)),
                // The rest are answers.
                event => answers.push((self.kind, event)),
            }
        }
        let Some((launch, why)) = stopped else { return };
        // Started again on the next frame, unless it keeps happening.
        self.state = State::Found(launch);
        self.open.clear();
        self.busy = None;
        self.can = None;
        changed.extend(std::mem::take(&mut self.problems).into_keys());
        self.crashes.retain(|c| c.elapsed() < CRASH_TIME);
        self.crashes.push(Instant::now());
        if self.crashes.len() > MAX_CRASHES {
            self.failed = Some(format!("keeps stopping. {why}").trim().to_owned());
        }
    }

    /// Run the linter of a pack on what changed, and hear from its formatter.
    fn run_programs(
        &mut self,
        root: &Path,
        files: &[Known],
        changed: &mut BTreeSet<PathBuf>,
        note: &mut Option<String>,
        answers: &mut Vec<(Kind, Event)>,
        ctx: &egui::Context,
    ) {
        let kind = self.kind;
        answers.extend(self.programs.hear().into_iter().map(|event| (kind, event)));
        let Some(tool) = (match kind {
            Kind::Pack(n) => crate::packs::tool(n).filter(|t| t.role == Role::Linter),
            _ => None,
        }) else {
            return;
        };
        let State::Found(launch) = &self.state else { return };
        let command = |path: &Path| launch.command_for(root, path);
        let why = self.programs.lint(files, command, tool, &mut self.problems, changed, ctx);
        if let Some(why) = why {
            *note = Some(format!("{} didn't work. {why}", tool.program));
            self.failed = Some(format!("didn't work. {why}"));
        }
    }

    fn tell(&mut self, files: &[Known]) {
        let State::Running(_, client, _) = &self.state else { return };
        for &(path, revision, text) in files {
            match self.open.insert(path.to_path_buf(), revision) {
                None => client.open(path, self.kind.language(path), revision, text.clone()),
                Some(known) if known != revision => client.change(path, revision, text.clone()),
                Some(_) => {}
            }
        }
        if self.open.len() > files.len() {
            let closed: Vec<PathBuf> = self.open.keys().filter(|p| files.iter().all(|f| f.0 != *p)).cloned().collect();
            for path in closed {
                self.open.remove(&path);
                client.close(&path);
            }
        }
    }
}

/// Whether the compiler and the language server both found this one: `rustc E0308` and `rust-analyzer E0308`.
fn same(a: &Problem, b: &Problem) -> bool {
    let (Some(x), Some(y)) = (a.source.split_once(' '), b.source.split_once(' ')) else {
        return false;
    };
    a.start == b.start && x.1 == y.1 && x.0 != y.0
}

/// The same changes, to files written the way `root` is.
fn changed_under(root: &Path, mut edits: Edits) -> Edits {
    for (path, _) in &mut edits.files {
        if let Some(ours) = under(root, path) {
            *path = ours;
        }
    }
    edits
}

/// `path` written the way `root` is, when it is in there. Servers may change the case of the drive letter.
fn under(root: &Path, path: &Path) -> Option<PathBuf> {
    if let Ok(rest) = path.strip_prefix(root) {
        return Some(root.join(rest));
    }
    let mut parts = path.components();
    for part in root.components() {
        if !parts.next()?.as_os_str().eq_ignore_ascii_case(part.as_os_str()) || !cfg!(windows) {
            return None;
        }
    }
    Some(root.join(parts.as_path()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installing_a_language_takes_its_formatter_and_linter_along() {
        crate::packs::load(None);
        let ctx = egui::Context::default();
        let mut servers = Servers::new(Path::new("project"), None);
        let all = Kind::for_lang(codecraft_syntax::Lang::from_path(Path::new("run.sh")));
        for server in servers.list.iter_mut().filter(|s| all.contains(&s.kind)) {
            server.state = State::Missing(Missing::Server);
        }
        let installing = |servers: &Servers| {
            servers
                .list
                .iter()
                .filter(|s| all.contains(&s.kind) && matches!(s.state, State::Installing(_)))
                .count()
        };
        servers.answer(all[1], Answer::Install(all[1]), &ctx).unwrap();
        assert_eq!(installing(&servers), 3, "the formatter, the server and the linter");
        servers.answer(all[0], Answer::Install(all[0]), &ctx).unwrap();
        assert_eq!(installing(&servers), 3, "pressed again, it goes on as it was");
    }

    #[test]
    fn answers_are_remembered() {
        let dir = std::env::temp_dir().join(format!("codecraft-languages-{}", std::process::id()));
        let ctx = egui::Context::default();
        let root = dir.join("my project");
        let open = |root: &Path| Servers::new(root, Some(dir.clone()));
        let mut servers = open(&root);
        servers.list[1].state = State::Missing(Missing::Server);
        let file = root.join("a.py");
        assert_eq!(servers.bar(Kind::Python, &file), Some(Bar::Install(Kind::Python)));
        assert_eq!(servers.bar(Kind::Python, &dir.join("b.py")), None, "not in the project");
        assert!(!servers.is_trusted());
        servers.answer(Kind::Python, Answer::Trust, &ctx).unwrap();
        servers.answer(Kind::Python, Answer::Never(Kind::Python), &ctx).unwrap();
        assert_eq!(servers.bar(Kind::Python, &file), None);
        servers = open(&root.join("part"));
        assert!(servers.is_trusted());
        assert_eq!(servers.skipped, ["Python"]);
        servers.answer(Kind::Python, Answer::Remove(Kind::Python), &ctx).unwrap();
        assert_eq!(servers.status().nth(1).unwrap().1, Status::Removing);
        assert_eq!(servers.skipped, ["Python"], "not offered again");
        servers.restart().unwrap();
        assert!(open(&dir.join("my project 2")).skipped.is_empty());
        assert!(!open(&dir.join("my project 2")).is_trusted());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_same_problem_from_two_places_is_one() {
        let problem = |line: u32, source: &str| Problem {
            start: (line, 0),
            end: (line, 1),
            severity: Severity::Error,
            message: String::new(),
            source: source.to_owned(),
            unused: false,
            raw: Value::Null,
        };
        let first = problem(1, "rust-analyzer E0308");
        let others = [
            problem(1, "rustc E0308"),
            problem(2, "rustc E0308"),
            problem(1, "rustc E0001"),
            first.clone(),
            problem(1, "ts"),
        ];
        assert_eq!(others.map(|o| same(&first, &o)), [true, false, false, false, false]);
    }

    #[cfg(windows)]
    #[test]
    fn paths_get_the_case_of_the_project() {
        let under = |path: &str| under(Path::new(r"c:\Dev\App"), Path::new(path));
        assert_eq!(under(r"C:\dev\app\Src\a.rs"), Some(PathBuf::from(r"c:\Dev\App\Src\a.rs")));
        assert_eq!(under(r"C:\dev\other\a.rs"), None);
        assert_eq!(under(r"C:\dev"), None);
    }
}
