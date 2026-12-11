//! CodeCraft desktop app: the main window with the JetBrains-style layout.
//! It holds the project tree, tabs, editor views and tool windows, runs commands, and keeps Git status
//! and the files on disk in step.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adapters;
mod appearance;
mod branches;
mod brand;
mod breakpoints;
mod cells;
mod changes;
mod colors;
mod commands;
mod commit;
mod complete;
mod console;
mod create;
mod debug;
mod diff;
mod dock;
mod docs;
mod download;
mod editor;
mod edits;
mod external;
mod fileicons;
mod files;
mod find;
mod fit;
mod fixes;
mod fonts;
mod format;
mod git;
mod guides;
mod history;
mod icons;
mod index;
mod jsonc;
mod languages;
mod launch;
mod layout;
mod links;
mod look;
mod manage;
mod media;
mod new;
mod options;
mod packs;
mod problems;
mod recent;
mod rename;
mod results;
mod runs;
mod script;
mod search;
mod servers;
mod session;
mod setup;
mod setups;
mod shells;
mod snippet;
mod snippets;
mod start;
mod terminal;
mod testing;
mod timings;
mod tips;
mod tools;
mod tree;
mod update;
mod updates;
mod vcs;
mod vscode;
mod watch;
mod welcome;
mod words;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_dap::Step;
use codecraft_lsp::Event;
use codecraft_syntax as syntax;
use codecraft_text::{Buffer, TextError};
use codecraft_theme::{Corners, Palette, THEMES};
use egui::{Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use commands::Command;
use git::{Change, Repo};
use icons::{ChipStyle, Icon, Part, Tone};
use layout::Layout;
use tools::Tool;

const TOOLBAR_H: f32 = 40.0;
const STATUS_H: f32 = 24.0;
const STRIPE_W: f32 = 40.0;
const HEAD_H: f32 = 34.0;
const TABS_H: f32 = 36.0;
const CRUMBS_H: f32 = 28.0;
/// The argument that starts the app without a folder.
const NEW_WINDOW: &str = "--new";
/// Changes on disk re-read Git at most this often, so a constantly written log file can't keep it busy.
const GIT_EVERY: Duration = Duration::from_secs(2);
/// How soon to look again at a file another program still has locked.
const DISK_RETRY: Duration = Duration::from_secs(1);
/// How often to look whether the open files and carets are still those that were kept for next time.
const SESSION_EVERY: Duration = Duration::from_secs(5);
/// How long a note stays in the status bar.
const NOTE_TIME: Duration = Duration::from_secs(5);
/// Places to go back to past this many are forgotten.
const MAX_TRAIL: usize = 100;

/// A file, and a line and column (from 0) in it.
type Place = (PathBuf, usize, usize);

/// What to start with, from the first argument: a folder, a file, or `--new` for neither. Without one it
/// is the folder that was open last.
enum Start {
    Last,
    Empty,
    Folder(PathBuf),
    File(PathBuf),
}

impl Start {
    fn from_args() -> Start {
        let Some(arg) = std::env::args_os().nth(1) else { return Start::Last };
        if arg == NEW_WINDOW {
            return Start::Empty;
        }
        let path = whole(arg.into());
        if path.is_file() { Start::File(path) } else { Start::Folder(path) }
    }
}

/// A path that doesn't depend on the current folder.
fn whole(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// Work in the folder of the app. Windows also looks for libraries in the current folder, and that can be a
/// project nobody trusts yet.
fn leave_current_folder() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(folder) = exe.parent()
    {
        let _ = std::env::set_current_dir(folder);
    }
}

fn main() -> eframe::Result {
    timings::start();
    let start = Start::from_args();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CodeCraft")
        // The toolbar is the title bar: it has the window's buttons and drags the window.
        .with_decorations(false)
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([800.0, 500.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon/icon-tile.png")) {
        viewport = viewport.with_icon(icon);
    }
    // For long scripts, so they don't get in the way of whoever uses the computer.
    if std::env::var_os("CODECRAFT_ASIDE").is_some() {
        viewport = viewport.with_position([-8000.0, 0.0]).with_active(false).with_taskbar(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let ended = eframe::run_native("CodeCraft", options, Box::new(move |cc| Ok(Box::new(App::start(cc, start).with_capture_env()))));
    if let Err(e) = &ended {
        // There is no window or console to say it in.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("CodeCraft")
            .set_description(format!(
                "CodeCraft couldn't open its window. It needs OpenGL 2 or newer: updating the graphics driver may help.\n\n{e}"
            ))
            .show();
    }
    ended
}

/// A close the user has to confirm because of unsaved changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    Tab(usize),
    Window,
    /// Every tab, to open `App::next_root` in their place.
    Folder,
}

/// What a background Git refresh found: the repository and each open file's committed lines.
type GitFacts = (Option<Repo>, Vec<(PathBuf, Option<Vec<String>>)>);

/// What the system's dialog is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Folder,
    File,
    /// The folder that a new project goes in.
    Parent,
    /// The file of a run setup, or its working folder.
    RunFile,
    RunFolder,
}

/// How long the language server may take before the index answers instead.
const DEFINITION_WAIT: Duration = Duration::from_secs(2);
const USAGES_WAIT: Duration = Duration::from_secs(10);

/// A question about a name that a language server is working on.
struct Exact {
    id: (setup::Kind, u64),
    until: Instant,
    question: index::Question,
    /// Where it is defined, once that is known and the question is where it is used.
    defined: Option<Vec<codecraft_lsp::Location>>,
    /// The file, revision and caret it was asked at, and that place the way servers count.
    place: (PathBuf, u64, usize),
    at: (u32, u32),
}

struct App {
    /// The project folder. Empty when no folder is open.
    root: PathBuf,
    /// Folders opened before.
    folders: recent::Recent,
    welcome: welcome::Welcome,
    tree: tree::Node,
    tabs: Vec<editor::Doc>,
    clip: editor::LineClip,
    complete: complete::Complete,
    tips: tips::Tips,
    changes: changes::Changes,
    fixes: fixes::Fixes,
    format: format::Format,
    rename: Option<rename::Rename>,
    find: find::Find,
    history: history::History,
    search: search::Search,
    index: index::Index,
    results: results::Results,
    servers: servers::Servers,
    problems: problems::Window,
    terminals: terminal::Terminals,
    runs: runs::Runs,
    /// The same for the Debug window.
    debugs: runs::Runs,
    /// The last thing that started is there.
    last_debug: bool,
    breakpoints: breakpoints::Breakpoints,
    /// The tool window that has the keyboard.
    tool_focus: Option<Tool>,
    setups: setups::Setups,
    /// The dialog to change those.
    setup_editor: Option<setups::Editor>,
    /// A file or folder that is being made.
    new: Option<new::New>,
    /// What the project tree does with files, and its keyboard.
    explorer: manage::Explorer,
    sessions: session::Store,
    session_at: Instant,
    /// The folder was only just opened. What is slow starts once the window has been drawn.
    fresh: bool,
    /// A question about a name, with the file, revision and caret it was asked at.
    asked: Option<(mpsc::Receiver<index::Answer>, (PathBuf, u64, usize))>,
    /// The same, while the language server has it.
    exact: Option<Exact>,
    /// Places left by a jump, the latest last, and those gone back from.
    back: Vec<Place>,
    forward: Vec<Place>,
    double_shift: commands::DoubleShift,
    /// Open Find anything on this frame.
    find_now: bool,
    /// Files shown before, the latest first.
    recent: Vec<PathBuf>,
    pending_close: Option<Close>,
    /// The window or folder to close once the user says so, and what still runs in it.
    ending: Option<(Close, Vec<String>)>,
    /// The folder to open once unsaved changes and what still runs are dealt with.
    next_root: Option<PathBuf>,
    /// Show a dialog to pick a folder or file on this frame.
    pick: Option<Pick>,
    /// That dialog is open; it answers here.
    picked: Option<(Pick, mpsc::Receiver<Option<PathBuf>>)>,
    watch: Option<watch::Watch>,
    /// Look at the open files again at this time, after one couldn't be read.
    disk_due: Option<Instant>,
    /// How far the tab bar is scrolled, and the active tab, tab count and bar width it was last
    /// scrolled for.
    tab_scroll: f32,
    tab_shown: (Option<usize>, usize, f32),
    /// The user answered what there was to ask, and quits.
    allow_close: bool,
    active: Option<usize>,
    layout: Layout,
    /// The tab in each view of `layout`. Empty without tabs.
    views: Vec<usize>,
    /// The view with the keyboard, which `active` is in.
    side: usize,
    /// Where the dividers are, as shares of the width and height.
    split_at: Vec2,
    look: look::Look,
    store: look::Store,
    /// The colours of `look` for this frame, and what egui's style was last made from.
    palette: Palette,
    applied: Option<(Palette, Corners)>,
    /// The code font in use.
    code: fonts::Code,
    /// Around panels. Held while the mouse is down, so a corner slider stays under the pointer.
    gap: i8,
    /// The Settings tab, after the files. It shows while no file is active.
    page: Option<appearance::Page>,
    /// Which of its pages shows.
    page_at: welcome::Section,
    tools: tools::Tools,
    dock: dock::Dock,
    repo: Option<Repo>,
    git: commit::Git,
    /// A Git refresh running in the background.
    repo_rx: Option<mpsc::Receiver<GitFacts>>,
    /// When to refresh Git next, and when it was last started.
    git_due: Option<Instant>,
    git_last: Instant,
    focused: bool,
    error: Option<String>,
    /// Something to know that isn't an error, and since when it shows.
    note: Option<(String, Instant)>,
    /// A message in a popup at the bottom of the window, and since when.
    popup: Option<(String, Instant)>,
    capture: Option<Capture>,
    script: Option<script::Script>,
    frames: timings::Frames,
    updates: updates::Updates,
}

/// Developer capture: `CODECRAFT_CAPTURE=out.png` saves the window once it has settled, then quits.
/// `CODECRAFT_THEME`, `CODECRAFT_CORNERS`, `CODECRAFT_OPEN` (files, `;`-separated, the last is active)
/// and `CODECRAFT_BOTTOM` (the name of a tool window) set up the scene.
struct Capture {
    path: PathBuf,
    started: std::time::Instant,
    /// How long to let the window settle first: `CODECRAFT_CAPTURE_MS`, 2000 by default.
    delay: std::time::Duration,
    requested: bool,
}

impl App {
    fn start(cc: &eframe::CreationContext<'_>, start: Start) -> Self {
        timings::note("window", 0.0);
        let (store, look) = look::Store::open();
        // Before anything looks at what language a file is in.
        packs::load(store.dir());
        snippets::load(store.dir());
        let folders = recent::Recent::load(store.dir().map(Path::to_path_buf));
        let (root, file) = match start {
            Start::Last => (folders.last.clone().filter(|f| f.is_dir()).unwrap_or_default(), None),
            Start::Empty => (PathBuf::new(), None),
            Start::Folder(folder) => (folder, None),
            Start::File(file) => (PathBuf::new(), Some(file)),
        };
        timings::note("settings", 0.0);
        let mut app = App::new(cc, root, store, look, folders);
        timings::note("app", 0.0);
        if app.has_folder() {
            app.remember_folder();
            app.restore_session();
        }
        if let Some(file) = file {
            app.open(&file);
        }
        timings::note("session", 0.0);
        app
    }

    fn new(cc: &eframe::CreationContext<'_>, root: PathBuf, store: look::Store, look: look::Look, folders: recent::Recent) -> Self {
        fonts::set_size(&look.code);
        fonts::install(&cc.egui_ctx, &look.code);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        // Ctrl+- and Ctrl+= fold code; zoom is on Ctrl+Alt (see `shortcuts`).
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let tree = tree::Node::root(&root);
        let watch = watch::Watch::new(&root, &cc.egui_ctx);
        let mut app = App {
            updates: updates::Updates::load(store.dir(), &look),
            tools: tools::Tools::load(store.dir().map(Path::to_path_buf)),
            dock: dock::Dock::default(),
            folders,
            welcome: welcome::Welcome::default(),
            index: index::Index::new(&root, store.dir().map(|d| d.join("index")), &cc.egui_ctx),
            results: results::Results::default(),
            servers: servers::Servers::new(&root, store.dir().map(Path::to_path_buf)),
            problems: problems::Window::default(),
            terminals: terminal::Terminals::default(),
            runs: runs::Runs::default(),
            debugs: runs::Runs::for_debug(),
            last_debug: false,
            breakpoints: breakpoints::Breakpoints::load(store.dir(), &root),
            tool_focus: None,
            setups: setups::Setups::load(store.dir(), &root),
            setup_editor: None,
            new: None,
            explorer: manage::Explorer::default(),
            // What `CODECRAFT_OPEN` shows isn't from last time, and isn't kept.
            sessions: session::Store::new(store.dir().filter(|_| std::env::var_os("CODECRAFT_OPEN").is_none()).map(|d| d.join("sessions"))),
            session_at: Instant::now(),
            fresh: true,
            asked: None,
            exact: None,
            back: Vec::new(),
            forward: Vec::new(),
            double_shift: commands::DoubleShift::default(),
            find_now: false,
            note: None,
            popup: None,
            root,
            tree,
            tabs: Vec::new(),
            clip: editor::LineClip::default(),
            complete: complete::Complete::default(),
            tips: tips::Tips::default(),
            changes: changes::Changes::default(),
            fixes: fixes::Fixes::default(),
            format: format::Format::default(),
            rename: None,
            find: find::Find::default(),
            history: history::History::new(store.dir().map(|d| d.join("history"))),
            search: search::Search::default(),
            recent: Vec::new(),
            pending_close: None,
            ending: None,
            next_root: None,
            pick: None,
            picked: None,
            watch,
            disk_due: None,
            tab_scroll: 0.0,
            tab_shown: (None, 0, 0.0),
            allow_close: false,
            active: None,
            layout: Layout::One,
            views: Vec::new(),
            side: 0,
            split_at: Vec2::splat(0.5),
            palette: look.palette(),
            code: look.code.clone(),
            look,
            store,
            page: None,
            page_at: welcome::Section::Appearance,
            applied: None,
            gap: 0,
            repo: None,
            git: commit::Git::default(),
            repo_rx: None,
            git_due: None,
            git_last: Instant::now(),
            focused: true,
            error: None,
            capture: None,
            script: None,
            frames: timings::Frames::default(),
        };
        // The first Git read happens up front so the first frame already shows the branch and colours.
        // Git takes a few hundred milliseconds, which the window doesn't wait for.
        app.git_due = Some(Instant::now());
        app.first_windows();
        app
    }

    fn with_capture_env(mut self) -> Self {
        if let Some(theme) = std::env::var("CODECRAFT_THEME")
            .ok()
            .and_then(|t| THEMES.into_iter().find(|x| x.0.eq_ignore_ascii_case(&t)))
        {
            self.look.theme.name = theme.0.to_owned();
        }
        if let Some(corners) = std::env::var("CODECRAFT_CORNERS")
            .ok()
            .and_then(|t| Corners::PRESETS.into_iter().find(|x| x.0.eq_ignore_ascii_case(&t)))
        {
            self.look.corners = corners.1;
        }
        if let Some(bottom) = std::env::var("CODECRAFT_BOTTOM").ok().and_then(|t| Tool::named(&t)) {
            self.show_window(bottom);
        }
        if let Ok(files) = std::env::var("CODECRAFT_OPEN") {
            for file in files.split(';').filter(|f| !f.is_empty()) {
                let path = self.root.join(file);
                self.open(&path);
            }
        }
        self.script = script::Script::from_env();
        if let Some(path) = std::env::var_os("CODECRAFT_CAPTURE") {
            self.capture = Some(Capture {
                path: whole(path.into()),
                started: std::time::Instant::now(),
                delay: std::time::Duration::from_millis(std::env::var("CODECRAFT_CAPTURE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2000)),
                requested: false,
            });
        }
        leave_current_folder();
        self
    }

    /// Show a file, and remember where the user was.
    fn open(&mut self, path: &Path) {
        self.explorer.let_go();
        self.leave_welcome();
        if self.active.and_then(|i| self.tabs.get(i)).is_some_and(|t| t.path() != Some(path)) {
            self.leave();
        }
        self.show_file(path);
    }

    /// Where the caret is.
    fn here(&self) -> Option<Place> {
        let doc = self.active.and_then(|i| self.tabs.get(i))?;
        let (line, col) = codecraft_text::cursor::line_col(&doc.buffer, doc.sel.head);
        Some((doc.path()?.to_path_buf(), line, col))
    }

    /// Remember where the caret is, to go back to after a jump.
    fn leave(&mut self) {
        if let Some(here) = self.here() {
            remember(&mut self.back, here);
            self.forward.clear();
        }
    }

    /// Go to a line and column (from 0) in a file.
    fn jump(&mut self, path: &Path, line: usize, col: usize) {
        self.leave();
        self.visit(path, line, col);
    }

    fn visit(&mut self, path: &Path, line: usize, col: usize) {
        self.explorer.let_go();
        self.show_file(path);
        if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)).filter(|t| t.path() == Some(path)) {
            doc.go_to(line, col);
        }
    }

    /// Go back to where the last jump started, or forward again.
    fn retrace(&mut self, forward: bool) {
        let here = self.here();
        loop {
            let from = if forward { &mut self.forward } else { &mut self.back };
            let Some((path, line, col)) = from.pop() else { return };
            let same = here.as_ref().is_some_and(|h| h.0 == path && h.1 == line);
            if same || !(path.is_file() || self.tabs.iter().any(|t| t.path() == Some(&path))) {
                continue;
            }
            if let Some(here) = here {
                remember(if forward { &mut self.back } else { &mut self.forward }, here);
            }
            return self.visit(&path, line, col);
        }
    }

    fn say(&mut self, note: impl Into<String>) {
        self.note = Some((note.into(), Instant::now()));
    }

    /// Show a message in a popup that is hard to miss.
    fn pop(&mut self, note: impl Into<String>) {
        self.popup = Some((note.into(), Instant::now()));
    }

    /// The popup, low in the middle of the window, until it times out or is clicked.
    fn show_popup(&mut self, ui: &Ui) {
        let Some((note, since)) = &self.popup else { return };
        let left = NOTE_TIME.saturating_sub(since.elapsed());
        if left.is_zero() {
            self.popup = None;
            return;
        }
        ui.ctx().request_repaint_after(left);
        let p = self.palette;
        let at = ui.ctx().content_rect().center_bottom() - egui::vec2(0.0, 48.0);
        let frame = egui::Frame::popup(ui.style())
            .fill(p.raised)
            .stroke(egui::Stroke::new(1.0, p.indicator))
            .inner_margin(egui::Margin::symmetric(16, 12));
        let shown = egui::Area::new(ui.scope_id().with("popup"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(at)
            .sense(egui::Sense::click())
            .constrain(true)
            .show(ui.ctx(), |ui| frame.show(ui, |ui| ui.label(egui::RichText::new(note.as_str()).color(p.text))));
        if shown.response.clicked() {
            self.popup = None;
        }
    }

    /// The text of every open file.
    fn open_texts(&self) -> Vec<index::Open> {
        let text = |t: &editor::Doc| Some((t.path()?.to_path_buf(), t.buffer.rope().clone(), t.buffer.is_modified()));
        self.tabs.iter().filter_map(text).collect()
    }

    /// Read the language packs again, and start over with what they say now.
    fn reload_packs(&mut self) {
        // These remember servers by their places, which may have changed.
        self.complete = complete::Complete::default();
        self.tips = tips::Tips::default();
        self.fixes = fixes::Fixes::default();
        self.format = format::Format::default();
        self.rename = None;
        self.exact = None;
        packs::reload(self.store.dir());
        snippets::reload(self.store.dir());
        self.servers.reload();
        for tab in &mut self.tabs {
            tab.repack();
            tab.set_problems(Vec::new());
        }
        let skipped = packs::broken().len() + snippets::broken().len();
        let skipped = if skipped == 0 {
            String::new()
        } else {
            format!(" {skipped} with problems: see Languages in the settings.")
        };
        self.pop(format!("Read {} language packs and {} snippets.{skipped}", packs::count(), snippets::count()));
    }

    /// Show the folder of the user's snippets in Explorer, made first if need be.
    fn open_snippets_folder(&mut self) {
        let Some(dir) = self.store.dir().map(|d| d.join(snippets::FOLDER)) else {
            return;
        };
        let shown = std::fs::create_dir_all(&dir).and_then(|()| files::show_in_explorer(&dir, true));
        if let Err(e) = shown {
            self.error = Some(format!("Couldn't open the folder of your snippets: {e}"));
        }
    }

    /// Look up where the name at the caret is defined, or used.
    fn ask(&mut self, usages: bool, ctx: &egui::Context) {
        let Some(((path, line, col), doc)) = self.here().zip(self.active.and_then(|i| self.tabs.get(i))) else {
            return;
        };
        // Languages from packs aren't indexed. Only their server can tell.
        let indexed = codecraft_model::File::is_code(doc.lang);
        if !indexed && doc.name_at(doc.sel.head).is_none() {
            return self.say(if packs::has_server(doc.lang) {
                "There is no name at the caret."
            } else {
                "Definitions and usages work for TypeScript, JavaScript, Python, Rust, HTML, CSS and JSON."
            });
        }
        let place = (path.clone(), doc.buffer.revision(), doc.sel.head);
        let name = doc.name_at(doc.sel.head).map(|n| doc.buffer.slice(n)).unwrap_or_default();
        let at = doc.server_place(doc.sel.head);
        // The language server knows types. What it can't answer goes to the index.
        let asked = self.servers.definition(doc);
        let question = index::Question {
            path,
            line,
            col,
            name,
            open: self.open_texts(),
            usages,
            exact: Vec::new(),
        };
        self.note = None;
        self.asked = None;
        self.exact = None;
        if let Some(id) = asked {
            ctx.request_repaint_after(DEFINITION_WAIT);
            self.exact = Some(Exact {
                id,
                until: Instant::now() + DEFINITION_WAIT,
                question,
                defined: None,
                place,
                at,
            });
            return;
        }
        if !indexed {
            return self.say("This needs the language support for this file. Languages in the settings shows what is installed.");
        }
        self.asked = Some((self.index.ask(question, ctx), place));
        if usages && !self.index.project().ready {
            self.results.wait();
            self.show_window(Tool::Find);
        }
    }

    /// Go on with what the language server said about a definition or usages, or without it.
    fn tick_exact(&mut self, answers: Vec<(setup::Kind, Event)>, ctx: &egui::Context) {
        let Some(exact) = &self.exact else { return };
        let answer = answers.into_iter().find_map(|(kind, event)| match event {
            Event::Places(id, found) if (kind, id) == exact.id => Some(found.unwrap_or_default()),
            _ => None,
        });
        if answer.is_none() && Instant::now() < exact.until {
            return;
        }
        let Some(mut exact) = self.exact.take() else { return };
        let mut found = answer.unwrap_or_default();
        if let Some(defined) = &exact.defined {
            // Servers list the definition too, also when told not to.
            found.retain(|f| !defined.iter().any(|d| (&d.path, d.span.0) == (&f.path, f.span.0)));
        } else {
            let here = |l: &codecraft_lsp::Location| l.path == exact.question.path && (l.span.0..=l.span.1).contains(&exact.at);
            // On the definition itself, its usages are more help.
            exact.question.usages |= found.iter().any(here);
            let doc = self.active.and_then(|i| self.tabs.get(i));
            if exact.question.usages
                && !self.moved_from(&exact.place)
                && let Some(id) = doc.and_then(|d| self.servers.usages(d))
            {
                ctx.request_repaint_after(USAGES_WAIT);
                exact.id = id;
                exact.until = Instant::now() + USAGES_WAIT;
                exact.defined = Some(found);
                self.exact = Some(exact);
                return;
            }
            if exact.question.usages {
                found.clear();
            }
        }
        // The index has nothing to add for the language of a pack.
        if found.is_empty() && !codecraft_model::File::is_code(codecraft_syntax::Lang::from_path(&exact.question.path)) {
            let name = &exact.question.name;
            return self.say(format!("The language server found nothing for “{name}”."));
        }
        exact.question.exact = found;
        self.asked = Some((self.index.ask(exact.question, ctx), exact.place));
    }

    /// Whether the user went on with something else.
    fn moved_from(&self, (path, revision, head): &(PathBuf, u64, usize)) -> bool {
        let doc = self.active.and_then(|i| self.tabs.get(i));
        doc.is_none_or(|d| d.path() != Some(path) || (d.buffer.revision(), d.sel.head) != (*revision, *head))
    }

    /// Show the answer to the last question.
    fn tick_answer(&mut self) {
        let Some((rx, asked_at)) = &self.asked else { return };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => return self.asked = None,
        };
        let moved = self.moved_from(asked_at);
        self.asked = None;
        match answer {
            index::Answer::Usages(name, _) if name.is_empty() => self.say("There is no name at the caret."),
            index::Answer::Usages(name, spots) => {
                self.results.show_usages(name, spots);
                self.show_window(Tool::Find);
            }
            // Never pull someone away who went on with something else.
            index::Answer::Definition { .. } if moved || self.dialog_open() => {}
            index::Answer::Definition { name, .. } if name.is_empty() => self.say("There is no name at the caret."),
            index::Answer::Definition {
                spots, guess, ready: false, ..
            } if guess || spots.is_empty() => {
                self.say("Still indexing the project. Try again in a moment.");
            }
            index::Answer::Definition { name, spots, guess, .. } => match spots.as_slice() {
                [] => self.say(format!("“{name}” isn't defined in this project.")),
                [spot] => {
                    let (path, line, col) = (spot.path.clone(), spot.line, spot.col);
                    self.jump(&path, line, col);
                    if !path.starts_with(&self.root) {
                        self.say("This file isn't part of the project.");
                    } else if guess {
                        self.say(format!("Found by name only: the type in front of “{name}” isn't known."));
                    }
                }
                _ if guess => self
                    .search
                    .choose(format!("Everything called {name}, as the type in front of it isn't known"), spots),
                _ => self.search.choose(format!("Definitions of {name}"), spots),
            },
        }
    }

    /// The tool windows of a folder that wasn't open before. There is nothing to run without one.
    fn first_windows(&mut self) {
        let run = self.has_folder().then_some(Tool::Run);
        self.tools.set_open([Tool::Project].into_iter().chain(run));
    }

    /// Show the terminal and give it the keyboard, or hide it when it has that already.
    fn toggle_terminal(&mut self) {
        if self.terminals.console.focused {
            self.change_tools(|t| t.hide(Tool::Terminal));
        } else {
            self.show_window(Tool::Terminal);
        }
    }

    fn terminal_scope(&self) -> terminal::Scope<'_> {
        terminal::Scope {
            root: &self.root,
            trusted: self.servers.is_trusted(),
            python: self.servers.python().map(|p| p.path.clone()),
            blocked: self.dialog_open(),
        }
    }

    fn terminal_body(&mut self, ui: &mut Ui) {
        let (p, radius) = (self.palette, self.radii().small);
        let mut terminals = std::mem::take(&mut self.terminals);
        let closed = terminals.show(ui, &p, radius, &self.terminal_scope());
        self.terminals = terminals;
        if closed {
            self.change_tools(|t| t.hide(Tool::Terminal));
            ui.ctx().request_repaint();
        }
    }

    /// Close the window or folder, or ask first when something still runs. Unsaved changes are dealt with by now.
    fn end_all(&mut self, close: Close, ctx: &egui::Context) {
        let running: Vec<String> = self.runs.would_end().chain(self.debugs.would_end()).chain(self.terminals.would_end()).collect();
        if running.is_empty() {
            self.close_all(close, ctx);
        } else {
            self.ending = Some((close, running));
            ctx.request_repaint();
        }
    }

    fn close_all(&mut self, close: Close, ctx: &egui::Context) {
        if close == Close::Folder {
            return self.switch_folder(ctx);
        }
        self.keep_unsaved();
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Ask before the window or folder closes where something still runs.
    fn ending_dialog(&mut self, ctx: &egui::Context) {
        let Some((close, running)) = &self.ending else { return };
        let close = *close;
        let what = if close == Close::Window { "window" } else { "folder" };
        let it = if running.len() == 1 { "it" } else { "them" };
        let body = format!("Still running: {}. Closing the {what} ends {it}.", running.join(", "));
        let button = format!("End {it} and close");
        let (clicked, dismissed) = self.dialog(ctx, "still-running-all", &format!("Close this {what}?"), &body, &[&button, "Cancel"]);
        if clicked.is_none() && !dismissed {
            return;
        }
        self.ending = None;
        if clicked == Some(0) {
            self.close_all(close, ctx);
        } else {
            self.next_root = None;
            self.updates.restart = false;
        }
        ctx.request_repaint();
    }

    /// Ask before a tab closes where something still runs.
    fn running_dialog(&mut self, ctx: &egui::Context) {
        if self.ending.is_some() {
            return self.ending_dialog(ctx);
        }
        let terminal = self.terminals.asking().cloned();
        let (title, body) = match (&terminal, self.runs.asking().or(self.debugs.asking())) {
            (Some((tab, program)), _) => (
                format!("Close {tab}?"),
                format!("{program} is still running in it. Closing the terminal ends it."),
            ),
            (_, Some(name)) => (format!("Stop and close {name}?"), "It is still running. Closing the tab ends it.".to_owned()),
            _ => return,
        };
        let (clicked, dismissed) = self.dialog(ctx, "still-running", &title, &body, &["End it and close", "Cancel"]);
        if clicked.is_none() && !dismissed {
            return;
        }
        let close = clicked == Some(0);
        if terminal.is_none() {
            self.runs.answer(close);
            self.debugs.answer(close);
        } else if self.terminals.answer(close) {
            self.change_tools(|t| t.hide(Tool::Terminal));
        }
        ctx.request_repaint();
    }

    /// Keep the terminals in step, also those that aren't on screen.
    fn tick_terminals(&mut self, ctx: &egui::Context) {
        let shown = self.tools.is_open(Tool::Terminal) && !self.at_welcome();
        if self.terminals.tick(ctx) && shown {
            self.change_tools(|t| t.hide(Tool::Terminal));
        } else if shown {
            return;
        }
        self.terminals.console.hide();
    }

    /// What is open now.
    fn session(&self) -> session::Session {
        // Every tab has a path, so places in the list stay the same.
        let files = self.tabs.iter().map(|t| (t.path().map(Path::to_path_buf).unwrap_or_default(), t.spots()));
        session::Session {
            files: files.collect(),
            layout: self.layout,
            views: self.views.clone(),
            side: self.side,
            split: (self.split_at.x, self.split_at.y),
            tools: self.tools.open().iter().map(|t| t.name().to_owned()).collect(),
        }
    }

    /// Keep what is open for the next time this folder is.
    fn keep_session(&mut self) {
        self.session_at = Instant::now();
        let session = self.session();
        if let Err(e) = self.sessions.save(&self.root, &session) {
            self.error = Some(format!("Couldn't save which files are open: {e}"));
        }
    }

    /// Open what was open in this folder last time. Files that are gone are left out, with their views.
    fn restore_session(&mut self) {
        let Some(session) = self.sessions.load(&self.root) else { return };
        self.tools.set_open(session.tools.iter().filter_map(|t| Tool::named(t)));
        if self.servers.is_trusted() {
            self.terminals.open(false);
        }
        self.split_at = vec2(session.split.0, session.split.1);
        let mut places = Vec::new();
        for (path, spots) in &session.files {
            let place = self.load(path).ok();
            let count = session.layout.count();
            let spots: Vec<session::Spot> = spots.iter().copied().filter(|s| s.view < count).collect();
            if let Some(tab) = place.and_then(|i| self.tabs.get_mut(i)) {
                tab.restore_spots(&spots);
                self.recent.push(path.clone());
            }
            places.push(place);
        }
        if self.tabs.is_empty() {
            return;
        }
        let views = session.views.iter().take(session.layout.count());
        let views: Vec<Option<usize>> = views.map(|v| places.get(*v).copied().flatten()).collect();
        let left: Vec<usize> = (0..views.len()).filter(|v| views[*v].is_some()).collect();
        if !left.is_empty() {
            self.layout = session.layout;
            self.side = session.side.min(session.layout.count() - 1);
            self.views = views.into_iter().map(Option::unwrap_or_default).collect();
            let (layout, kept) = self.layout.without_closed(left);
            if layout != self.layout {
                self.arrange(layout, &kept);
            }
        }
        self.show_tab(self.views.get(self.side).copied().unwrap_or(0));
    }

    fn show_file(&mut self, path: &Path) {
        if let Some(i) = self.tabs.iter().position(|t| t.buffer.path() == Some(path)) {
            self.show_tab(i);
            return;
        }
        match self.load(path) {
            Ok(index) => {
                self.show_tab(index);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Couldn't open {}: {e}", path.display())),
        }
    }

    /// Open a file in a new tab, which isn't shown yet.
    fn load(&mut self, path: &Path) -> Result<usize, TextError> {
        if media::is_media(path) {
            // For the same error as other files that can't be opened.
            std::fs::File::open(path)?;
            self.tabs.push(editor::Doc::media(path));
            return Ok(self.tabs.len() - 1);
        }
        let mut buffer = Buffer::open(path)?;
        let shared = self.changes.opened(path, &mut buffer);
        let mut doc = editor::Doc::new(path, buffer);
        doc.shared = shared;
        doc.breakpoints = self.breakpoints.of(path);
        doc.breakpoints.retain(|b| *b < doc.buffer.len_lines());
        doc.set_problems(self.servers.problems(path));
        self.history.keep(&doc);
        self.tabs.push(doc);
        Ok(self.tabs.len() - 1)
    }

    /// Show a tab in the view with the keyboard.
    fn show_tab(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.enter(self.side);
            tab.focus = true;
            self.active = Some(index);
            match self.views.get_mut(self.side) {
                Some(view) => *view = index,
                None => self.views.push(index),
            }
            if let Some(path) = tab.path() {
                self.recent.retain(|r| r != path);
                self.recent.insert(0, path.to_path_buf());
                self.recent.truncate(20);
            }
        }
    }

    /// Show Find anything and do what is picked there.
    fn find_anything(&mut self, ctx: &egui::Context) {
        use search::Go;
        if !self.search.open {
            return;
        }
        if self.pending_close.is_some() || self.tabs.iter().any(|t| t.conflict.is_some()) {
            self.search.close();
            return;
        }
        let scope = search::Scope {
            root: &self.root,
            look: &self.look,
            recent: &self.recent,
            project: self.index.project(),
            open: self.open_texts(),
        };
        let Some(go) = self.search.show(ctx, &self.palette, self.look.corners, &scope) else {
            return;
        };
        ctx.request_repaint();
        match go {
            Go::Command(command) => self.run(command, ctx),
            Go::Theme(name) => self.look.theme.name = name,
            Go::Text(name) => self.look.text.name = name,
            Go::Corners(corners) => self.look.corners = corners,
            Go::File(path) => self.open(&path),
            Go::Place(path, line, col) => self.jump(&path, line, col),
            Go::Line(line) => {
                self.leave();
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    doc.go_to(line, 0);
                }
            }
        }
    }

    /// Do what a shortcut, a menu or Find anything asks for.
    fn run(&mut self, command: Command, ctx: &egui::Context) {
        // The rest is about a project or file, which isn't on screen then.
        let anywhere = matches!(
            command,
            Command::OpenFolder
                | Command::OpenFile
                | Command::NewProject
                | Command::Clone
                | Command::NewWindow
                | Command::Appearance
                | Command::EditorPage
                | Command::Languages
                | Command::ReloadPacks
                | Command::SnippetsFolder
                | Command::ImportTheme
                | Command::CheckUpdates
                | Command::ZoomIn
                | Command::ZoomOut
                | Command::ZoomReset
        );
        if self.at_welcome() && !anywhere {
            return;
        }
        let in_tree = self.in_tree(ctx);
        let doc = self.active.and_then(|i| self.tabs.get_mut(i));
        match command {
            Command::FindAnything => {
                self.search.start();
                if self.watch.is_none() {
                    self.index.rescan();
                }
            }
            Command::Save => {
                if let Some(i) = self.active {
                    self.save_nicely(i, ctx);
                }
            }
            Command::SaveAll => {
                for i in 0..self.tabs.len() {
                    if self.tabs[i].buffer.is_modified() {
                        self.save_nicely(i, ctx);
                    }
                }
            }
            Command::Fixes => self.quick_fixes(ctx),
            Command::Format => self.format(ctx),
            Command::Rename if in_tree => self.rename_picked(ctx),
            Command::Rename => self.start_rename(ctx),
            Command::CloseTab if self.runs.focused() => self.runs.close_active(),
            Command::CloseTab if self.debugs.focused() => self.debugs.close_active(),
            Command::CloseTab if self.terminals.console.focused => {
                if self.terminals.close_active() {
                    self.change_tools(|t| t.hide(Tool::Terminal));
                }
            }
            Command::CloseTab => match self.active {
                Some(i) => self.close(i),
                None => self.close_page(),
            },
            Command::OpenFolder => self.pick = Some(Pick::Folder),
            Command::OpenFile => self.pick = Some(Pick::File),
            Command::CloseFolder => self.change_folder(PathBuf::new(), ctx),
            Command::NewProject => self.new_project(welcome::Section::New),
            Command::Clone => self.new_project(welcome::Section::Clone),
            Command::NewWindow => {
                let started = std::env::current_exe().and_then(|exe| {
                    let mut command = std::process::Command::new(exe);
                    // Those are for this window only.
                    for name in ["CODECRAFT_SCRIPT", "CODECRAFT_CAPTURE", "CODECRAFT_OPEN"] {
                        command.env_remove(name);
                    }
                    command.arg(NEW_WINDOW).spawn()
                });
                if let Err(e) = started {
                    self.error = Some(format!("Couldn't open a new window: {e}"));
                }
            }
            Command::Find | Command::Replace => {
                if let Some(doc) = doc.filter(|d| d.media.is_none()) {
                    self.find.start(doc, command == Command::Replace);
                }
            }
            Command::FindNext | Command::FindPrevious => {
                if let Some(doc) = doc {
                    self.find.step(doc, command == Command::FindPrevious);
                }
            }
            Command::FindInFiles => {
                let (project, open) = (self.index.project(), self.open_texts());
                let scope = results::Scope {
                    project: &project,
                    open: &open,
                    asking: false,
                };
                self.results.find(self.active.and_then(|i| self.tabs.get(i)), &scope, ctx);
                self.show_window(Tool::Find);
            }
            Command::Definition => self.ask(false, ctx),
            Command::Usages => self.ask(true, ctx),
            Command::NextProblem | Command::PreviousProblem => {
                if let Some(doc) = doc {
                    let message = doc.step_problem(command == Command::PreviousProblem);
                    self.say(message.unwrap_or_else(|| "No problems in this file.".to_owned()));
                }
            }
            Command::RestartServers => {
                let saved = self.servers.restart();
                self.languages_saved(saved);
            }
            Command::Back => self.retrace(false),
            Command::Forward => self.retrace(true),
            Command::Split => self.toggle_split(),
            Command::Layout(layout) => self.set_layout(layout),
            Command::SwitchSide => self.next_view(),
            Command::Project => self.toggle_project(ctx),
            Command::Outline => self.toggle_window(Tool::Outline),
            Command::HideTools => self.change_tools(tools::Tools::toggle_all),
            Command::ResetTools => self.change_tools(tools::Tools::reset),
            Command::Results => self.show_window(Tool::Find),
            Command::Run => self.toggle_window(Tool::Run),
            Command::Start => {
                let picked = self.setups.picked.clone();
                self.start_run(&picked, ctx);
            }
            Command::Debug => self.toggle_window(Tool::Debug),
            Command::StartDebug => {
                let picked = self.setups.picked.clone();
                self.start_debug(&picked, ctx);
            }
            Command::DebugFile => self.start_debug(&runs::Target::Current, ctx),
            Command::Resume => self.step(Step::Resume),
            Command::StepOver => self.step(Step::Over),
            Command::StepInto => self.step(Step::Into),
            Command::StepOut => self.step(Step::Out),
            Command::Hold => self.debugs.hold(),
            Command::ShowPaused => self.show_paused(),
            Command::Breakpoint => self.toggle_breakpoint(),
            Command::StartFile => self.start_run(&runs::Target::Current, ctx),
            Command::Rerun => self.rerun(self.on_debug(), ctx),
            Command::Stop => self.stop_run(),
            Command::EditSetups => self.edit_setups(),
            Command::Terminal => self.toggle_terminal(),
            Command::NewTerminal => {
                self.show_window(Tool::Terminal);
                let mut terminals = std::mem::take(&mut self.terminals);
                terminals.add(0, &self.terminal_scope(), ctx);
                self.terminals = terminals;
            }
            Command::Problems => self.show_window(Tool::Problems),
            Command::Git => self.toggle_window(Tool::Git),
            Command::Commit => self.start_commit(ctx),
            Command::Push => self.start_git(vcs::Task::Push(None), ctx),
            Command::Pull => self.start_git(vcs::Task::Pull, ctx),
            Command::Fetch => self.start_git(vcs::Task::Fetch, ctx),
            Command::Branches => self.git.branches.open = self.repo.is_some() && !self.git.branches.open,
            Command::Compare => self.toggle_diff(),
            Command::NextChange | Command::PreviousChange => self.step_change(command == Command::PreviousChange),
            Command::UndoChanges => self.undo_changes(),
            Command::History => self.show_window(Tool::History),
            Command::Appearance => self.open_page(welcome::Section::Appearance),
            Command::ImportTheme => {
                self.open_page(welcome::Section::Appearance);
                self.welcome.look.import(&mut self.look);
            }
            Command::EditorPage => self.open_page(welcome::Section::Editor),
            Command::Languages => self.open_page(welcome::Section::Languages),
            Command::CheckUpdates => {
                self.updates.check(true, ctx);
                self.say("Checking for updates…");
            }
            Command::ReloadPacks => self.reload_packs(),
            Command::ZoomIn => egui::gui_zoom::zoom_in(ctx),
            Command::ZoomOut => egui::gui_zoom::zoom_out(ctx),
            Command::ZoomReset => ctx.set_zoom_factor(1.0),
            Command::Explain => {
                if let Some(doc) = doc {
                    self.complete.close();
                    self.tips.explain(doc);
                }
            }
            Command::Parameters => {
                if let Some(doc) = doc {
                    self.tips.call(doc, None);
                }
            }
            Command::Complete => {
                if let Some(doc) = doc {
                    self.complete.request(doc);
                    ctx.request_repaint();
                }
            }
            Command::Snippets => {
                if let Some(doc) = doc {
                    self.complete.request_snippets(doc);
                    ctx.request_repaint();
                }
            }
            Command::SnippetsFolder => self.open_snippets_folder(),
            Command::Edit(edit) => {
                if let Some(error) = doc.and_then(|d| d.run(edit)) {
                    self.error = Some(error);
                }
            }
        }
    }

    /// What Install all on the Languages page does, for the setup's "Install error checking for all languages".
    fn install_all_languages(&mut self, ctx: &egui::Context) {
        let missing: Vec<setup::Kind> = self
            .servers
            .status()
            .filter(|(_, s)| matches!(s, servers::Status::Missing))
            .map(|(k, _)| k)
            .collect();
        for kind in missing {
            let saved = self.servers.answer(kind, servers::Answer::Install(kind), ctx);
            self.languages_saved(saved);
        }
        self.pop("Installing error checking for all languages. Languages in the settings shows how far it is.");
    }

    fn languages_saved(&mut self, saved: std::io::Result<()>) {
        if let Err(e) = saved {
            self.error = Some(format!("Couldn't save the language settings: {e}"));
        }
    }

    /// Keep the language servers in step, and show what they found.
    fn tick_servers(&mut self, ctx: &egui::Context) {
        let look = if self.at_welcome() {
            self.welcome.section == welcome::Section::Languages
        } else {
            self.page_at == welcome::Section::Languages && self.page.is_some() && self.active.is_none()
        };
        if look && !self.servers.look {
            // The page has just been drawn without knowing anything.
            ctx.request_repaint();
        }
        self.servers.look = look;
        let (changed, note) = self.servers.tick(&self.tabs, ctx);
        for tab in &mut self.tabs {
            if let Some(path) = tab.path().filter(|p| changed.contains(*p)) {
                tab.set_problems(self.servers.problems(path));
            }
        }
        if let Some(note) = note {
            self.say(note);
        }
        let answers = self.servers.take_answers();
        let (names, others): (Vec<_>, Vec<_>) = answers.into_iter().partition(|a| matches!(a.1, Event::Items(..) | Event::Item(..)));
        let (places, about): (Vec<_>, Vec<_>) = others.into_iter().partition(|a| matches!(a.1, Event::Places(..)));
        let (about, changes): (Vec<_>, Vec<_>) = about.into_iter().partition(|a| matches!(a.1, Event::Hover(..) | Event::Calls(..)));
        self.tick_rename(&changes, &places, ctx);
        self.tick_exact(places, ctx);
        self.tick_format(&changes, ctx);
        self.tick_fixes(changes, ctx);
        let doc = self.active.and_then(|i| self.tabs.get_mut(i));
        self.complete.tick(names, doc, &self.servers, &self.index, ctx);
        let doc = self.active.and_then(|i| self.tabs.get(i));
        self.tips.tick(about, doc, &self.tabs, &self.servers, ctx);
    }

    /// Show the active file a second time on the right, or go back to one view.
    fn toggle_split(&mut self) {
        self.set_layout(if self.layout == Layout::One { Layout::Two } else { Layout::One });
    }

    /// Divide the editor another way. The view with the keyboard stays. New ones get files that are open
    /// but not on screen, the latest first; splitting in two starts with the same file twice.
    fn set_layout(&mut self, layout: Layout) {
        let Some(current) = self.views.get(self.side).copied().filter(|_| layout != self.layout) else {
            return;
        };
        let before = self.layout.count();
        self.arrange(layout, &self.layout.keep(layout, self.side));
        let hidden = self.recent.iter().filter_map(|r| self.tabs.iter().position(|t| t.path() == Some(r)));
        let mut hidden: Vec<usize> = hidden.filter(|i| layout != Layout::Two && !self.views.contains(i)).collect();
        hidden.resize(layout.count(), current);
        let free = layout.count().saturating_sub(self.views.len());
        self.views.extend(hidden.into_iter().take(free));
        if layout == Layout::Two && before == 1 {
            self.side = 1;
        }
        self.show_tab(current);
    }

    /// Keep only the views in `kept`, in that order.
    fn arrange(&mut self, layout: Layout, kept: &[usize]) {
        self.layout = layout;
        self.views = kept.iter().filter_map(|k| self.views.get(*k).copied()).collect();
        // When the view with the keyboard closed, the one that took its place gets it.
        self.side = kept.iter().position(|k| *k == self.side).unwrap_or(kept.len().saturating_sub(1));
        for tab in &mut self.tabs {
            tab.rearrange(kept);
        }
    }

    /// Give the keyboard to another view of a split editor.
    fn go_to_view(&mut self, side: usize) {
        if let Some(tab) = self.views.get(side).copied() {
            self.side = side;
            self.show_tab(tab);
        }
    }

    fn next_view(&mut self) {
        if self.active.is_some() && self.layout != Layout::One {
            self.go_to_view((self.side + 1) % self.layout.count());
        }
    }

    /// Open a page of the settings.
    fn open_page(&mut self, at: welcome::Section) {
        if !self.in_use() {
            self.welcome.section = at;
            return;
        }
        self.leave_welcome();
        self.page.get_or_insert_default();
        self.page_at = at;
        self.active = None;
    }

    fn close_page(&mut self) {
        self.page = None;
        if let Some(i) = self.active.or(self.views.get(self.side).copied()) {
            self.show_tab(i);
        }
    }

    /// Close a tab, asking first when it has unsaved changes.
    fn close(&mut self, index: usize) {
        if self.tabs.get(index).is_some_and(|t| t.buffer.is_modified()) {
            match self.views.iter().position(|v| *v == index) {
                Some(view) if self.active != Some(index) => self.go_to_view(view),
                _ => self.show_tab(index),
            }
            self.pending_close = Some(Close::Tab(index));
        } else {
            self.close_now(index);
        }
    }

    fn close_now(&mut self, index: usize) {
        self.keep_breakpoints();
        if index >= self.tabs.len() {
            return;
        }
        // Views with the file close too, unless it is in all of them.
        let left: Vec<usize> = (0..self.views.len()).filter(|v| self.views.get(*v) != Some(&index)).collect();
        if left.is_empty() {
            self.arrange(Layout::One, &[self.side]);
        } else {
            let (layout, kept) = self.layout.without_closed(left);
            if layout != self.layout {
                self.arrange(layout, &kept);
            }
        }
        let tab = self.tabs.remove(index);
        if let Some(path) = tab.path() {
            // Changes closed without saving are the ones most likely to be missed.
            if tab.buffer.is_modified() {
                self.history.keep(&tab);
            }
            self.history.forget(path);
            self.changes.closed(path);
        }
        let Some(last) = self.tabs.len().checked_sub(1) else {
            self.views.clear();
            self.active = None;
            return;
        };
        for view in &mut self.views {
            *view = if *view > index { *view - 1 } else { (*view).min(last) };
        }
        if self.active.is_some() {
            self.go_to_view(self.side);
        }
    }

    /// Re-read Git in the background, e.g. after the window regains focus.
    fn refresh_git(&mut self, ctx: &egui::Context) {
        if self.repo_rx.is_some() {
            // The running refresh may have started too early to see the latest change: go again after it.
            self.git_due = Some(Instant::now());
            return;
        }
        self.git_due = None;
        self.git_last = Instant::now();
        let (tx, rx) = mpsc::channel();
        let (root, ctx) = (self.root.clone(), ctx.clone());
        let files: Vec<PathBuf> = self.tabs.iter().filter_map(|t| t.path().map(Path::to_path_buf)).collect();
        codecraft_text::background::run(move || {
            let repo = Repo::load(&root);
            let heads = files
                .into_iter()
                .map(|file| {
                    let head = git::head_lines(&file);
                    (file, head)
                })
                .collect();
            let _ = tx.send((repo, heads));
            ctx.request_repaint();
        });
        self.repo_rx = Some(rx);
    }

    /// Take finished Git results and start a refresh that is due.
    fn tick_git(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.repo_rx
            && let Ok((repo, heads)) = rx.try_recv()
        {
            self.repo = repo;
            self.repo_rx = None;
            for (path, head) in heads {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.path() == Some(path.as_path())) {
                    tab.set_head(head);
                }
            }
        }
        if let Some(due) = self.git_due
            && self.repo_rx.is_none()
        {
            let wait = due.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.refresh_git(ctx);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
    }

    /// React to what changed in the project folder.
    fn tick_disk(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        while let Some(batch) = self.watch.as_ref().and_then(watch::Watch::next) {
            changed = true;
            self.index.changed(&batch);
            self.servers.files_changed(&batch.files);
            if batch.rescan {
                self.tree.refresh(None);
            } else if !batch.dirs.is_empty() {
                self.tree.refresh(Some(&batch.dirs));
            }
        }
        if changed {
            self.git_due.get_or_insert(self.git_last + GIT_EVERY);
        }
        if changed || self.disk_due.is_some_and(|due| Instant::now() >= due) {
            self.check_files();
        }
        if let Some(due) = self.disk_due {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }

    /// Reload open files that changed on disk. Tabs with unsaved changes ask first.
    fn check_files(&mut self) {
        self.disk_due = None;
        for tab in &mut self.tabs {
            let before = tab.buffer.revision();
            match tab.check_disk() {
                Ok(()) if tab.buffer.revision() != before => self.history.keep(tab),
                Ok(()) => {}
                // Probably still being written.
                Err(TextError::Io(_)) => self.disk_due = Some(Instant::now() + DISK_RETRY),
                Err(e) => self.error = Some(format!("{} changed on disk but can't be reloaded: {e}", tab.name)),
            }
        }
    }

    /// Ask which version wins when a file with unsaved changes also changed on disk.
    fn conflict_dialog(&mut self, ctx: &egui::Context) {
        if self.pending_close.is_some() {
            return;
        }
        let Some(index) = self.tabs.iter().position(|t| t.conflict.is_some()) else {
            return;
        };
        let title = format!("{} changed on disk", self.tabs[index].name);
        let body = "You also have unsaved changes to it. Reloading replaces them with the version on disk; undo brings them back. \
                    If you keep them, saving overwrites the version on disk.";
        // No answer on Enter or Escape: this can pop up in the middle of typing.
        let (choice, _) = self.dialog(ctx, "disk-conflict", &title, body, &["Reload from disk", "Keep my changes"]);
        let Some(choice) = choice else { return };
        let tab = &mut self.tabs[index];
        let Some(version) = tab.conflict.take() else { return };
        if choice == 0 {
            if let Err(e) = tab.reload(version) {
                self.error = Some(format!("Couldn't reload {}: {e}", tab.name));
            }
        } else {
            tab.buffer.keep_mine(version);
        }
        ctx.request_repaint();
    }

    /// Show the system's dialog for a folder or file when asked to, and open what it returns.
    fn tick_pick(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some(pick) = self.pick.take().filter(|_| self.picked.is_none()) {
            let mut dialog = rfd::FileDialog::new()
                .set_title(match pick {
                    Pick::Folder => "Open folder",
                    Pick::File => "Open file",
                    Pick::Parent => "Where to put the project",
                    Pick::RunFile => "File to run",
                    Pick::RunFolder => "Working folder",
                })
                .set_parent(frame);
            // Next to this folder, or the last one that was open.
            let near = if self.has_folder() { Some(&self.root) } else { self.folders.list.first() };
            let from = match pick {
                Pick::File | Pick::RunFile | Pick::RunFolder if self.has_folder() => near.map(PathBuf::as_path),
                _ => near.map(|f| f.parent().unwrap_or(f)),
            };
            if let Some(from) = from {
                dialog = dialog.set_directory(from);
            }
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            // On its own thread so the window keeps drawing; it can't be clicked until the dialog closes.
            std::thread::spawn(move || {
                let _ = tx.send(if matches!(pick, Pick::File | Pick::RunFile) {
                    dialog.pick_file()
                } else {
                    dialog.pick_folder()
                });
                ctx.request_repaint();
            });
            self.picked = Some((pick, rx));
        }
        match self.picked.as_ref().map(|(pick, rx)| (*pick, rx.try_recv())) {
            None | Some((_, Err(mpsc::TryRecvError::Empty))) => {}
            Some((_, Err(mpsc::TryRecvError::Disconnected))) => self.picked = None,
            Some((pick, Ok(path))) => {
                self.picked = None;
                match (pick, path) {
                    (Pick::Folder, Some(path)) => self.open_folder(path, ctx),
                    (Pick::File, Some(path)) => self.open(&path),
                    (Pick::Parent, Some(path)) => self.welcome.set_parent(&path),
                    (Pick::RunFile | Pick::RunFolder, Some(path)) => {
                        if let Some(editor) = &mut self.setup_editor {
                            editor.browsed(&path, &self.root, pick == Pick::RunFile);
                        }
                    }
                    (_, None) => {}
                }
            }
        }
    }

    /// A folder or file is open.
    fn in_use(&self) -> bool {
        self.has_folder() || !self.tabs.is_empty()
    }

    /// The welcome screen fills the window.
    fn at_welcome(&self) -> bool {
        self.welcome.over || !self.in_use()
    }

    /// Back to what is open, or to the list of projects.
    fn leave_welcome(&mut self) {
        self.welcome.over = false;
        self.welcome.section = welcome::Section::Projects;
    }

    /// Show the page to make or clone a project, which goes next to the last one.
    fn new_project(&mut self, section: welcome::Section) {
        let near = self.folders.list.iter().filter_map(|f| f.parent()).find(|f| f.is_dir());
        let home = || std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        let parent = near.map_or_else(|| home().unwrap_or_default().join("CodeCraftProjects"), Path::to_path_buf);
        self.welcome.make(section, &parent);
        self.welcome.over = self.in_use();
    }

    /// Open a project once it has been made or cloned.
    fn tick_welcome(&mut self, ctx: &egui::Context) {
        let Some(done) = self.welcome.tick() else { return };
        let waiting = self.at_welcome() && self.welcome.making();
        match done {
            Ok(made) => {
                let saved = self.servers.trust(&made.folder, made.own);
                self.languages_saved(saved);
                let saved = self.folders.add(&made.folder);
                self.folders_saved(saved);
                if waiting {
                    self.leave_welcome();
                    self.open_folder(made.folder, ctx);
                } else {
                    // Something else was opened in the meantime.
                    self.say(format!("{} is ready to open", start::folder_name(&made.folder)));
                }
                if made.warning.is_some() {
                    self.error = made.warning;
                }
            }
            Err(why) if waiting => self.welcome.error = Some(why),
            Err(why) => self.error = Some(format!("The project couldn't be made: {why}")),
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        use welcome::{Go, Section};
        let (p, radius) = (self.palette, self.radii().control);
        let mut go = None;
        let mut update_now = false;
        egui::Panel::top("welcome-bar")
            .exact_size(32.0)
            .frame(Frame::new().fill(p.shell))
            .show_separator_line(false)
            .show(ui, |ui| {
                self.drag_bar(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.window_buttons(ui));
            });
        egui::Panel::left("welcome-side")
            .exact_size(230.0)
            .frame(Frame::new().fill(p.shell).inner_margin(Margin::symmetric(10, 14)))
            .resizable(false)
            .show_separator_line(self.look.corners.joined())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    self.app_mark(ui);
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new("CodeCraft").font(icons::semibold(14.0)).color(p.text));
                    ui.label(egui::RichText::new(env!("CARGO_PKG_VERSION")).color(p.muted));
                    update_now = self.updates.link(ui, &p);
                });
                ui.add_space(12.0);
                egui::ScrollArea::vertical()
                    .id_salt("welcome-side")
                    .auto_shrink(false)
                    .show(ui, |ui| go = self.welcome.side(ui, &p, radius));
            });
        if let Some(error) = self.error.clone() {
            let frame = Frame::new().fill(p.shell).inner_margin(Margin::symmetric(12, 8));
            egui::Panel::bottom("welcome-error").frame(frame).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icons::icon_button(ui, &p, radius, 24.0, Icon::X, "Dismiss", icons::Tone::Normal).clicked() {
                        self.error = None;
                    }
                    ui.add(egui::Label::new(egui::RichText::new(error).color(p.error)).wrap());
                });
            });
        }
        let section = self.welcome.section;
        egui::CentralPanel::default().frame(self.island(p.editor)).show(ui, |ui| match section {
            // These have their own margins.
            Section::Appearance => self.welcome.look.show(ui, &mut self.look, &p, self.store.dir()),
            Section::Editor => options::show(ui, &mut self.look, &p),
            Section::Languages => self.languages_page(ui),
            Section::Updates => self.updates_page(ui),
            _ => {
                Frame::new().inner_margin(Margin::symmetric(28, 22)).show(ui, |ui| {
                    // Fields and checkboxes are hard to see on this background without one.
                    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
                    if self.welcome.making() {
                        ui.set_max_width(760.0);
                    }
                    go = go.take().or(match section {
                        Section::New => self.welcome.new_project(ui, &p),
                        Section::Clone => self.welcome.clone(ui, &p),
                        _ => self.welcome.projects(ui, &p, radius, &self.folders.list),
                    });
                });
            }
        });
        if self.welcome.making() && !self.dialog_open() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            go = Some(Go::Back);
        }
        self.updates.open |= update_now;
        match go {
            Some(Go::Command(command)) => self.run(command, ui.ctx()),
            Some(Go::Folder(folder)) => self.open_folder(folder, ui.ctx()),
            Some(Go::Forget(folder)) => {
                let saved = self.folders.forget(&folder);
                self.folders_saved(saved);
            }
            Some(Go::Browse) => self.pick = Some(Pick::Parent),
            Some(Go::Back) => self.leave_welcome(),
            None => return,
        }
        ui.ctx().request_repaint();
    }

    fn has_folder(&self) -> bool {
        !self.root.as_os_str().is_empty()
    }

    /// Keep the open folder, or that there is none, for next time.
    fn remember_folder(&mut self) {
        let saved = self.folders.opened(&self.root);
        self.folders_saved(saved);
    }

    fn folders_saved(&mut self, saved: std::io::Result<()>) {
        if let Err(e) = saved {
            self.error = Some(format!("Couldn't save the list of folders: {e}"));
        }
    }

    /// Switch the window to another project folder, asking first when files have unsaved changes.
    fn open_folder(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Err(e) = std::fs::read_dir(&path) {
            if e.kind() == std::io::ErrorKind::NotFound {
                let saved = self.folders.forget(&path);
                self.folders_saved(saved);
            }
            self.error = Some(format!("Couldn't open {}: {e}", path.display()));
            return;
        }
        self.change_folder(path, ctx);
    }

    /// Like `open_folder`; an empty path closes the folder.
    fn change_folder(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.leave_welcome();
        if path == self.root {
            return;
        }
        self.next_root = Some(path);
        if self.tabs.iter().any(|t| t.buffer.is_modified()) {
            self.pending_close = Some(Close::Folder);
        } else {
            self.end_all(Close::Folder, ctx);
        }
    }

    /// Put unsaved changes into local history before they are dropped.
    fn keep_unsaved(&mut self) {
        for tab in self.tabs.iter().filter(|t| t.buffer.is_modified()) {
            self.history.keep(tab);
        }
    }

    fn switch_folder(&mut self, ctx: &egui::Context) {
        let Some(root) = self.next_root.take() else { return };
        self.keep_unsaved();
        self.keep_session();
        self.terminals = terminal::Terminals::default();
        self.runs = runs::Runs::default();
        self.keep_breakpoints();
        self.debugs = runs::Runs::for_debug();
        self.breakpoints = breakpoints::Breakpoints::load(self.store.dir(), &root);
        self.setups = setups::Setups::load(self.store.dir(), &root);
        self.setup_editor = None;
        self.new = None;
        self.explorer = manage::Explorer::default();
        self.fresh = true;
        self.search = search::Search::default();
        self.index = index::Index::new(&root, self.store.dir().map(|d| d.join("index")), ctx);
        self.results = results::Results::default();
        self.servers = servers::Servers::new(&root, self.store.dir().map(Path::to_path_buf));
        self.problems = problems::Window::default();
        self.asked = None;
        self.exact = None;
        self.changes = changes::Changes::default();
        self.fixes = fixes::Fixes::default();
        self.format = format::Format::default();
        self.rename = None;
        self.back.clear();
        self.forward.clear();
        self.recent.clear();
        self.tabs.clear();
        self.views.clear();
        self.layout = Layout::One;
        self.side = 0;
        self.active = None;
        self.error = None;
        self.disk_due = None;
        self.tree = tree::Node::root(&root);
        self.watch = watch::Watch::new(&root, ctx);
        let had_folder = self.has_folder();
        self.root = root;
        if self.has_folder() != had_folder {
            self.first_windows();
        }
        self.remember_folder();
        self.restore_session();
        self.repo = None;
        self.git = commit::Git::default();
        // Drops the answer of a refresh still running for the old folder.
        self.repo_rx = None;
        self.refresh_git(ctx);
        ctx.request_repaint();
    }

    /// A dialog is open and owns the keyboard.
    fn dialog_open(&self) -> bool {
        self.search.open
            || self.git.is_asking()
            || self.terminals.asking().is_some()
            || self.runs.asking().is_some()
            || self.debugs.asking().is_some()
            || self.setup_editor.is_some()
            || self.new.is_some()
            || self.explorer.is_asking()
            || self.changes.is_asking()
            || self.rename.as_ref().is_some_and(rename::Rename::is_open)
            || self.pending_close.is_some()
            || self.ending.is_some()
            || self.updates.open
            || self.tabs.iter().any(|t| t.conflict.is_some())
    }

    /// A dialog with buttons from right to left, the first one highlighted. Returns the clicked button
    /// and whether the dialog was dismissed (Escape or a click outside).
    fn dialog(&self, ctx: &egui::Context, id: &str, title: &str, body: &str, buttons: &[&str]) -> (Option<usize>, bool) {
        let p = self.palette;
        let frame = Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(self.radii().popup)
            .inner_margin(Margin::same(18));
        let mut clicked = None;
        let modal = egui::Modal::new(egui::Id::unique(id)).frame(frame).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(title).font(icons::semibold(15.0)).color(p.text));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(body).color(p.muted));
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (i, label) in buttons.iter().enumerate() {
                    let mut button = egui::Button::new(egui::RichText::new(*label).color(p.text)).min_size(vec2(84.0, 30.0));
                    if i == 0 {
                        button = button.fill(p.select);
                    }
                    if ui.add(button).clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
        (clicked, modal.should_close())
    }

    /// Save one tab. Returns false (and shows why) when it failed.
    fn save(&mut self, index: usize, ctx: &egui::Context) -> bool {
        let Some(tab) = self.tabs.get_mut(index).filter(|t| !t.is_gone() && t.media.is_none()) else {
            return false;
        };
        // Never write over a change nobody has seen yet.
        if let Err(e) = tab.check_disk() {
            self.error = Some(format!("{} wasn't saved. It changed on disk and can't be read: {e}", tab.name));
            return false;
        }
        if tab.conflict.is_some() {
            return false;
        }
        match tab.buffer.save() {
            Ok(()) => {
                self.history.keep(tab);
                if let Some(path) = tab.path() {
                    self.index.saved(path);
                    self.servers.saved(path);
                }
                self.error = None;
                self.refresh_git(ctx);
                true
            }
            Err(e) => {
                self.error = Some(format!("Couldn't save {}: {e}", tab.name));
                false
            }
        }
    }

    fn save_all(&mut self, ctx: &egui::Context) -> bool {
        let mut ok = true;
        for i in 0..self.tabs.len() {
            if self.tabs[i].buffer.is_modified() {
                ok &= self.save(i, ctx);
            }
        }
        ok
    }

    /// Commands work wherever the focus is, except in a dialog. The editor does its own in between the
    /// text that is typed.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Event, PointerButton};
        let find_now = std::mem::take(&mut self.find_now);
        let dialog = self.dialog_open();
        // What is typed goes to a shell or program.
        let terminal = self.terminals.console.focused || self.runs.typing() || self.debugs.typing();
        let paused = self.debugs.is_paused();
        self.fixes_keys(ctx);
        let mut commands = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                let command = match event {
                    Event::Key {
                        key, pressed: true, modifiers, ..
                    } if paused && *key == egui::Key::F7 && modifiers.is_none() => Some(Command::StepInto),
                    Event::Key {
                        key, pressed: true, modifiers, ..
                    } => commands::on_key(*key, *modifiers),
                    _ => None,
                };
                let ours = command.filter(|c| !matches!(c, Command::Edit(_)) && (!dialog || *c == Command::FindAnything));
                let ours = ours.filter(|c| !terminal || dialog || terminal::Terminals::leaves(*c));
                commands.extend(ours);
                ours.is_none()
            });
            for (button, command) in [(PointerButton::Extra1, Command::Back), (PointerButton::Extra2, Command::Forward)] {
                if i.pointer.button_pressed(button) {
                    commands.push(command);
                }
            }
        });
        if find_now {
            commands.push(Command::FindAnything);
        }
        if self.search.open && !find_now && commands.contains(&Command::FindAnything) {
            return self.search.close();
        }
        for command in commands {
            // One may have opened a dialog.
            if !self.dialog_open() {
                self.run(command, ctx);
            }
        }
        if self.dialog_open() {
            return;
        }
        // Escape closes an open menu or colour picker before the find bar.
        if self.find.open
            && !self.results.focused
            && !terminal
            && !self.runs.focused()
            && !self.debugs.focused()
            && !self.in_tree(ctx)
            && let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i))
            && !doc.picker_open()
            && !self.complete.is_open()
            && !self.tips.is_open()
            && !self.fixes.is_open()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.find.close(doc);
        }
    }

    /// Keep the window open while files have unsaved changes or something still runs, and ask.
    fn guard_close(&mut self, ctx: &egui::Context) {
        // A developer capture closes the window itself and must not stop at the dialog.
        let capturing = self.capture.as_ref().is_some_and(|c| c.requested);
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if !self.allow_close && !capturing {
            self.ending = None;
            if self.tabs.iter().any(|t| t.buffer.is_modified()) {
                self.pending_close = Some(Close::Window);
            } else {
                self.end_all(Close::Window, ctx);
            }
        }
        if !self.allow_close && !capturing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Bring the question into view.
            if ctx.input(|i| i.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        } else {
            self.keep_session();
        }
    }

    /// The "save changes?" dialog for a tab or the whole window.
    fn close_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_close else { return };
        let (title, body) = match pending {
            Close::Tab(i) => match self.tabs.get(i) {
                Some(tab) => (
                    format!("Save changes to {}?", tab.name),
                    "Your changes will be lost if you don't save them.".to_owned(),
                ),
                None => {
                    self.pending_close = None;
                    return;
                }
            },
            Close::Window | Close::Folder => {
                let names: Vec<&str> = self.tabs.iter().filter(|t| t.buffer.is_modified()).map(|t| t.name.as_str()).collect();
                let title = if names.len() == 1 {
                    "1 file has unsaved changes".to_owned()
                } else {
                    format!("{} files have unsaved changes", names.len())
                };
                (title, names.join(", "))
            }
        };
        let save_label = if matches!(pending, Close::Tab(_)) { "Save" } else { "Save all" };
        let (clicked, dismissed) = self.dialog(ctx, "unsaved-changes", &title, &body, &[save_label, "Don't save", "Cancel"]);
        let choice = match clicked {
            Some(i) => i,
            None if dismissed => 2,
            None if ctx.input(|i| i.key_pressed(egui::Key::Enter)) => 0,
            None => return,
        };
        self.pending_close = None;
        let go = match (pending, choice) {
            (Close::Tab(i), 0) => self.save(i, ctx),
            (_, 0) => self.save_all(ctx),
            (_, 1) => true,
            _ => false,
        };
        match pending {
            _ if !go => self.next_root = None,
            Close::Tab(i) => self.close_now(i),
            Close::Folder | Close::Window => self.end_all(pending, ctx),
        }
        if !go {
            self.updates.restart = false;
        }
    }

    /// The dialog of an update. Restarting into it saves the files and closes the window, which starts the
    /// installer.
    fn update_dialog(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        if !self.updates.dialog(ctx, &p, self.radii().popup) || !self.updates.begin_restart() {
            return;
        }
        if !self.save_all(ctx) {
            self.updates.restart = false;
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn updates_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.updates.page(ui, &mut self.look, &p);
    }

    fn change(&self, path: &Path) -> Option<Change> {
        self.repo.as_ref().and_then(|r| r.change(path))
    }

    fn radii(&self) -> codecraft_theme::Radii {
        self.look.corners.radii()
    }

    /// Radius for widgets that become pills in the Rounded style.
    fn pill(&self) -> u8 {
        if self.look.corners.pills() { 255 } else { self.radii().control }
    }

    fn island(&self, fill: Color32) -> Frame {
        let r = self.radii();
        let p = self.palette;
        let frame = Frame::new()
            .fill(fill)
            .corner_radius(CornerRadius::same(r.panel))
            .outer_margin(Margin::same(self.gap));
        if self.gap > 0 { frame.stroke(Stroke::new(1.0, p.line_soft)) } else { frame }
    }

    /// Draw a panel's content, then cut its corners round again: egui only clips to rectangles, so
    /// rows and line backgrounds reach into them.
    fn in_island(&mut self, ui: &mut Ui, content: impl FnOnce(&mut App, &mut Ui)) {
        // The frame's 1-point border sits just outside the content.
        let rect = ui.max_rect().expand(1.0);
        content(self, ui);
        let (p, radius) = (self.palette, self.radii().panel);
        if radius == 0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        let r = f32::from(radius);
        for (corner, sx, sy) in [
            (rect.left_top(), 1.0, 1.0),
            (rect.right_top(), -1.0, 1.0),
            (rect.right_bottom(), -1.0, -1.0),
            (rect.left_bottom(), 1.0, -1.0),
        ] {
            // A fan from the corner to the arc.
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(corner, p.shell);
            let steps = 12;
            for i in 0..=steps {
                let a = std::f32::consts::FRAC_PI_2 * i as f32 / steps as f32;
                mesh.colored_vertex(corner + vec2(sx * r * (1.0 - a.cos()), sy * r * (1.0 - a.sin())), p.shell);
                if i > 0 {
                    mesh.add_triangle(0, i, i + 1);
                }
            }
            painter.add(mesh);
        }
        painter.rect_stroke(rect, radius, Stroke::new(1.0, p.line_soft), egui::StrokeKind::Inside);
    }

    fn widget_style(&self, height: f32) -> ChipStyle {
        let p = self.palette;
        ChipStyle {
            height,
            pad: 8.0,
            gap: 6.0,
            radius: self.pill(),
            fill: None,
            stroke: None,
            hover: p.hover,
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // On macOS, Option is how many characters are typed.
        if !cfg!(target_os = "macos") {
            drop_alt_text(&mut raw.events);
        }
        self.script_step(ctx, raw);
        let now = Instant::now();
        for event in &raw.events {
            self.find_now |= self.double_shift.saw(event, now);
        }
    }

    /// Runs before every `ui`, and alone while the window is minimized or covered, when it can still
    /// be closed from the taskbar.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.guard_close(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.keep_breakpoints();
        self.runs.end();
        self.debugs.end();
        // Last, as the installer closes what is left of CodeCraft.
        self.updates.finish(&self.look);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let indexing = timings::on() && self.index.progress().is_some();
        ui.input(|i| self.frames.next(frame.info().cpu_usage, i, indexing));
        self.tick_capture(ui);
        self.palette = self.look.palette();
        self.show_popup(ui);
        let now = (self.palette, self.look.corners);
        if self.applied != Some(now) {
            ui.ctx().set_global_style(codecraft_theme::style(&now.0, now.1));
            self.applied = Some(now);
        }
        if self.code != self.look.code {
            let old = editor::line_h();
            fonts::set_size(&self.look.code);
            if (&self.code.font, self.code.ligatures) != (&self.look.code.font, self.look.code.ligatures) {
                fonts::install(ui.ctx(), &self.look.code);
            }
            self.code = self.look.code.clone();
            for doc in &mut self.tabs {
                doc.new_font(old);
            }
        }
        if !ui.input(|i| i.pointer.any_down()) {
            self.gap = self.radii().gap;
        }
        // Not on every step of a drag.
        if !ui.input(|i| i.pointer.any_down())
            && let Err(e) = self.store.sync(&self.look)
        {
            self.error = Some(format!("Couldn't save the settings: {e}"));
        }
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.focused {
            self.refresh_git(ui.ctx());
            self.servers.check_python();
            self.servers.check_tools();
            // The watcher covers the project folder; this catches open files outside it.
            self.check_files();
            if self.watch.is_none() {
                self.index.rescan();
                self.tree.refresh(None);
            }
        }
        if (self.focused && !focused) || self.session_at.elapsed() > SESSION_EVERY {
            self.keep_session();
        }
        self.focused = focused;
        self.tick_disk(ui.ctx());
        self.tick_git(ui.ctx());
        self.tick_vcs(ui.ctx());
        self.tick_pick(ui.ctx(), frame);
        if let Some(wait) = self.history.tick(&self.tabs) {
            ui.ctx().request_repaint_after(wait);
        }
        self.tick_welcome(ui.ctx());
        if !self.fresh {
            self.index.start();
            self.tick_servers(ui.ctx());
            if let Some(say) = self.updates.tick(&self.look, ui.ctx()) {
                self.pop(say);
            }
        }
        if self.fresh && languages::asked_by_setup() {
            self.install_all_languages(ui.ctx());
        }
        if std::mem::take(&mut self.fresh) {
            ui.ctx().request_repaint();
        }
        self.tick_terminals(ui.ctx());
        self.tick_runs(ui.ctx());
        self.tick_debug(ui.ctx());
        self.shortcuts(ui.ctx());
        self.resize_edges(ui.ctx());
        self.tick_answer();

        let p = self.palette;
        let square = self.look.corners.joined();
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.shell);

        self.updates.updated_note(ui, &p);
        if self.at_welcome() {
            self.welcome(ui);
            self.ending_dialog(ui.ctx());
            self.close_dialog(ui.ctx());
            self.conflict_dialog(ui.ctx());
            self.update_dialog(ui.ctx());
            return;
        }
        egui::Panel::top("toolbar")
            .exact_size(TOOLBAR_H)
            .frame(Frame::new().fill(p.shell).inner_margin(Margin {
                left: 6,
                right: 0,
                top: 0,
                bottom: 0,
            }))
            .show_separator_line(square)
            .show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status")
            .exact_size(STATUS_H)
            .frame(Frame::new().fill(p.shell).inner_margin(Margin::symmetric(8, 0)))
            .show_separator_line(square)
            .show(ui, |ui| self.status(ui));
        self.tick_tree(ui.ctx());
        self.dock(ui);
        self.tick_changes(ui.ctx());
        self.show_fixes(ui.ctx());
        self.show_rename(ui.ctx());
        self.find_anything(ui.ctx());
        self.setups_dialog(ui.ctx());
        self.new_dialog(ui.ctx());
        self.tree_dialog(ui.ctx());
        self.changes_dialog(ui.ctx());
        self.git_dialog(ui.ctx());
        self.running_dialog(ui.ctx());
        self.close_dialog(ui.ctx());
        self.conflict_dialog(ui.ctx());
        self.update_dialog(ui.ctx());
    }
}

impl App {
    /// Play the next step of a developer script.
    fn script_step(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(step) = self.script.as_mut().and_then(script::Script::next) else {
            return;
        };
        match step {
            script::Step::Events(events) => {
                raw.events.extend(events);
            }
            script::Step::Wait(_) => {}
            script::Step::Folder(path) => self.open_folder(path, ctx),
            script::Step::Open(path) => {
                let start = Instant::now();
                self.open(&path);
                timings::note("open", timings::millis(start.elapsed()));
            }
            script::Step::Select(l1, c1, l2, c2) => {
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    let anchor = codecraft_text::cursor::pos(&doc.buffer, l1, c1);
                    let head = codecraft_text::cursor::pos(&doc.buffer, l2, c2);
                    doc.sel = codecraft_text::Selection::new(anchor, head);
                    doc.focus = true;
                }
            }
        }
    }

    fn tick_capture(&mut self, ui: &Ui) {
        let Some(capture) = &mut self.capture else { return };
        if capture.requested {
            return;
        }
        if capture.started.elapsed() < capture.delay {
            ui.ctx().request_repaint();
            return;
        }
        capture.requested = true;
        let (path, ctx) = (capture.path.clone(), ui.ctx().clone());
        ui.ctx().request_screenshot(move |image| {
            let [w, h] = image.size;
            if let Err(e) = image::save_buffer(&path, image.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                eprintln!("capture failed: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let r = self.pill();
        self.drag_bar(ui);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.app_mark(ui);
            ui.add_space(6.0);

            let (project, badge, tip) = if self.has_folder() {
                let name = start::folder_name(&self.root);
                let badge = Part::Initials(initials(&name));
                (name, badge, self.root.display().to_string())
            } else {
                let badge = Part::Icon(Icon::Folder, 16.0, p.muted);
                ("No folder".to_owned(), badge, "No folder is open".to_owned())
            };
            let chip = icons::chip(
                ui,
                &p,
                &self.widget_style(28.0),
                &format!("Project: {project}"),
                vec![
                    badge,
                    Part::Text(project.clone(), icons::semibold(13.0), p.text),
                    Part::Icon(Icon::ChevD, 14.0, p.faint),
                ],
            )
            .on_hover_text(tip);
            egui::Popup::menu(&chip).show(|ui| self.folder_menu(ui));

            if let Some(repo) = &self.repo {
                let branch = if repo.branch.is_empty() {
                    "no branch".to_owned()
                } else {
                    repo.branch.clone()
                };
                let counts = (repo.count(Change::Modified), repo.count(Change::Added), repo.count(Change::Removed));
                let chip = icons::chip(
                    ui,
                    &p,
                    &self.widget_style(28.0),
                    &format!("Branch: {branch}"),
                    vec![
                        Part::Icon(Icon::Branch, 16.0, p.text),
                        Part::Text(runs::shorten(&branch, 30), icons::ui_font(13.0), p.text),
                        Part::Icon(Icon::ChevD, 14.0, p.faint),
                    ],
                )
                .on_hover_text(commands::tip(&format!("Branch {branch}"), Command::Branches));
                self.branch_list(&chip);

                let (m, a, d) = counts;
                if m + a + d > 0 {
                    ui.add_space(6.0);
                    let mut parts = Vec::new();
                    // A narrow window only has room for the numbers.
                    let words = ui.ctx().content_rect().width() >= 1100.0;
                    let counts = [(m, p.modified, "modified"), (a, p.added, "added"), (d, p.removed, "removed")];
                    for (n, color, word) in counts.into_iter().filter(|c| c.0 > 0) {
                        if !parts.is_empty() {
                            parts.push(Part::Gap(10.0));
                        }
                        parts.push(Part::Dot(8.0, color));
                        parts.push(Part::Text(n.to_string(), icons::semibold(13.0), p.text));
                        if words {
                            parts.push(Part::Text(word.to_owned(), icons::ui_font(13.0), p.muted));
                        }
                    }
                    let style = ChipStyle {
                        pad: 10.0,
                        gap: 5.0,
                        ..self.widget_style(28.0)
                    };
                    let label = format!("Local changes: {m} modified, {a} added, {d} removed. Open Git");
                    if icons::chip(ui, &p, &style, &label, parts).on_hover_text(&label).clicked() {
                        self.toggle_window(Tool::Git);
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                self.window_buttons(ui);
                ui.add_space(4.0);
                if icons::icon_button(ui, &p, r, 30.0, Icon::Gear, "Settings", Tone::Normal).clicked() {
                    self.open_page(self.page_at);
                }
                if self.updates.offered() {
                    let style = self.widget_style(28.0);
                    self.updates.button(ui, &p, style);
                    ui.add_space(2.0);
                }
                let tip = commands::tip("Find anything", Command::FindAnything);
                if icons::icon_button(ui, &p, r, 30.0, Icon::Search, &tip, Tone::Normal).clicked() {
                    self.run(Command::FindAnything, ui.ctx());
                }
                let roller = icons::icon_button(ui, &p, r, 30.0, Icon::Roller, "Theme and corners", Tone::Normal);
                egui::Popup::menu(&roller).align(egui::RectAlign::BOTTOM_END).show(|ui| self.theme_menu(ui));
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 18.0), Sense::hover());
                ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0, p.line_soft));
                self.run_widgets(ui);
            });
        });
    }

    /// Without the system's frame there is nothing at the window's edges to grab, so the edges and corners
    /// show the resize cursor and start a resize on a press.
    fn resize_edges(&self, ctx: &egui::Context) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        let (maximized, full) = ctx.input(|i| (i.viewport().maximized, i.viewport().fullscreen));
        if maximized.unwrap_or(false) || full.unwrap_or(false) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let (rect, m) = (ctx.content_rect(), 5.0);
        let (l, r) = (pos.x < rect.left() + m, pos.x > rect.right() - m);
        let (t, b) = (pos.y < rect.top() + m, pos.y > rect.bottom() - m);
        let (dir, cursor) = match (l, r, t, b) {
            (true, _, true, _) => (D::NorthWest, C::ResizeNwSe),
            (_, true, true, _) => (D::NorthEast, C::ResizeNeSw),
            (true, _, _, true) => (D::SouthWest, C::ResizeNeSw),
            (_, true, _, true) => (D::SouthEast, C::ResizeNwSe),
            (true, ..) => (D::West, C::ResizeHorizontal),
            (_, true, ..) => (D::East, C::ResizeHorizontal),
            (_, _, true, _) => (D::North, C::ResizeVertical),
            (_, _, _, true) => (D::South, C::ResizeVertical),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    /// Drag the bar to move the window; a double click maximizes it or puts it back.
    /// Call it before the bar's widgets, so they sit on top and keep their own clicks.
    fn drag_bar(&self, ui: &Ui) {
        let resp = ui.interact(ui.max_rect(), ui.scope_id(), Sense::click_and_drag());
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
    }

    /// Minimize, maximize and close, at the right edge of a bar. Added first in a right-to-left row,
    /// so close is outermost. Each is as tall as the bar.
    fn window_buttons(&self, ui: &mut Ui) {
        use egui::ViewportCommand as Cmd;
        let p = self.palette;
        let height = ui.max_rect().height();
        let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 0.0);
        for (label, danger) in [("Close", true), (if maximized { "Restore" } else { "Maximize" }, false), ("Minimize", false)] {
            let (rect, resp) = ui.allocate_exact_size(vec2(46.0, height), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            let hot = resp.hovered() || resp.has_focus();
            let red = Color32::from_rgb(0xC4, 0x2B, 0x1C);
            if hot {
                ui.painter().rect_filled(rect, 0.0, if danger { red } else { p.hover });
            }
            let color = if danger && hot {
                Color32::WHITE
            } else if hot {
                p.text
            } else {
                p.muted
            };
            let stroke = Stroke::new(1.0, color);
            let (c, h) = (rect.center(), 5.0);
            let painter = ui.painter();
            match label {
                "Close" => {
                    painter.line_segment([c + vec2(-h, -h), c + vec2(h, h)], stroke);
                    painter.line_segment([c + vec2(-h, h), c + vec2(h, -h)], stroke);
                }
                "Maximize" => {
                    painter.rect_stroke(Rect::from_center_size(c, vec2(h * 2.0, h * 2.0)), 0.0, stroke, egui::StrokeKind::Middle);
                }
                "Restore" => {
                    let back = [(-3.0, -2.0), (-3.0, -5.0), (5.0, -5.0), (5.0, 3.0), (3.0, 3.0)].map(|(x, y)| c + vec2(x, y));
                    painter.add(egui::Shape::line(back.to_vec(), stroke));
                    let front = Rect::from_min_max(c + vec2(-5.0, -2.0), c + vec2(3.0, 6.0));
                    painter.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Middle);
                }
                _ => {
                    painter.hline(c.x - h..=c.x + h, c.y, stroke);
                }
            }
            if resp.clicked() {
                let cmd = match label {
                    "Close" => Cmd::Close,
                    "Minimize" => Cmd::Minimized(true),
                    _ => Cmd::Maximized(!maximized),
                };
                ui.ctx().send_viewport_cmd(cmd);
            }
        }
        ui.spacing_mut().item_spacing.x = spacing;
    }

    /// The theme and corner menu under the paint roller: the first three themes (also on keys 1–3),
    /// the current one when it is another, the corner styles (keys 4–6), and the way to the Appearance page.
    fn theme_menu(&mut self, ui: &mut Ui) {
        let p = self.palette;
        drop_typed(ui);
        ui.set_width(212.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3].into_iter().enumerate() {
            if ui.input(|i| i.key_pressed(key))
                && let Some(theme) = THEMES.get(n)
            {
                self.look.theme.name = theme.0.to_owned();
                ui.close();
            }
        }
        for (key, corners) in [egui::Key::Num4, egui::Key::Num5, egui::Key::Num6].into_iter().zip(Corners::PRESETS) {
            if ui.input(|i| i.key_pressed(key)) {
                self.look.corners = corners.1;
                ui.close();
            }
        }
        self.menu_heading(ui, "Theme");
        let themes = self.look.themes().enumerate().filter(|(n, t)| *n < 3 || t.0 == self.look.theme.name);
        let themes: Vec<(usize, String, Palette)> = themes.map(|(n, t)| (n, t.0.to_owned(), *t.1)).collect();
        for (n, name, tp) in themes {
            let swatches = [tp.editor, tp.shell, if name == "Forest" { tp.caret } else { tp.indicator }];
            if self.menu_row(ui, (n < 3).then_some(n + 1), &name, self.look.theme.name == name, |ui, right, y| {
                for (i, c) in swatches.into_iter().rev().enumerate() {
                    let r = Rect::from_center_size(pos2(right - 5.0 - i as f32 * 13.0, y), vec2(10.0, 10.0));
                    ui.painter().rect_filled(r, 3.0, c);
                    ui.painter()
                        .rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(127).gamma_multiply(0.35)), egui::StrokeKind::Inside);
                }
            }) {
                self.look.theme.name = name;
                ui.close();
            }
        }
        self.menu_divider(ui);
        self.menu_heading(ui, "Corners");
        for ((n, (name, corners)), radius) in (4..).zip(Corners::PRESETS).zip([0.0, 5.0, 12.0]) {
            let on = self.look.corners == corners;
            if self.menu_row(ui, Some(n), name, on, |ui, right, y| {
                let color = if on { p.text } else { p.muted };
                corner_glyph(ui.painter(), pos2(right - 14.0, y - 7.0), radius, Stroke::new(1.75, color));
            }) {
                self.look.corners = corners;
                ui.close();
            }
        }
        self.menu_divider(ui);
        if self.menu_row(ui, None, "More…", false, |ui, right, y| {
            icons::paint(ui, Icon::ChevR, pos2(right - 7.0, y), 14.0, p.muted)
        }) {
            self.open_page(welcome::Section::Appearance);
            ui.close();
        }
    }

    fn menu_heading(&self, ui: &mut Ui, text: &str) {
        let color = self.palette.muted;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let g = ui.painter().layout_no_wrap(text.to_owned(), icons::semibold(12.0), color);
        ui.painter().galley(pos2(rect.left() + 8.0, rect.bottom() - 6.0 - g.size().y), g, color);
    }

    fn menu_divider(&self, ui: &mut Ui) {
        ui.add_space(4.0);
        let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        let stroke = Stroke::new(1.0, self.palette.line_soft);
        ui.painter().hline(sep.shrink2(vec2(2.0, 0.0)).x_range(), sep.center().y, stroke);
        ui.add_space(4.0);
    }

    /// The menu under the project's name.
    fn folder_menu(&mut self, ui: &mut Ui) {
        ui.set_width(260.0);
        let size = vec2(260.0, 28.0);
        for (label, command) in [
            ("New project…", Command::NewProject),
            ("Clone repository…", Command::Clone),
            ("Open folder…", Command::OpenFolder),
            ("Open file…", Command::OpenFile),
            ("New window", Command::NewWindow),
            ("Close folder", Command::CloseFolder),
        ] {
            let button = egui::Button::new(label).shortcut_text(commands::keys(command)).min_size(size);
            if (command != Command::CloseFolder || self.has_folder()) && ui.add(button).clicked() {
                self.run(command, ui.ctx());
            }
        }
        let others: Vec<PathBuf> = self.folders.list.iter().filter(|f| **f != self.root).cloned().collect();
        if others.is_empty() {
            return;
        }
        ui.separator();
        for folder in others {
            let button = egui::Button::new(start::folder_name(&folder)).truncate().min_size(size);
            if ui.add(button).on_hover_text(folder.display().to_string()).clicked() {
                self.open_folder(folder, ui.ctx());
            }
        }
    }

    /// The menu under the split button. Keys 1–5 pick a layout too.
    fn layout_menu(&mut self, ui: &mut Ui) {
        let p = self.palette;
        drop_typed(ui);
        ui.set_width(212.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let keys = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5];
        for (n, ((layout, name), key)) in (1..).zip(Layout::ALL.into_iter().zip(keys)) {
            let on = self.layout == layout;
            let picked = self.menu_row(ui, Some(n), name, on, |ui, right, y| {
                let stroke = Stroke::new(1.5, if on { p.text } else { p.muted });
                let area = Rect::from_center_size(pos2(right - 10.0, y), vec2(18.0, 14.0));
                ui.painter().rect_stroke(area, 2.0, stroke, egui::StrokeKind::Middle);
                let (upright, level) = layout.dividers(area, area.center());
                for line in [upright, level].into_iter().flatten() {
                    ui.painter().line_segment([line.min, line.max], stroke);
                }
            });
            if picked || ui.input(|i| i.key_pressed(key)) {
                self.set_layout(layout);
                ui.close();
            }
        }
    }

    /// One row of a menu, such as the theme and layout menus; `extra` draws at the right edge. Returns true when picked.
    fn menu_row(&self, ui: &mut Ui, num: Option<usize>, name: &str, on: bool, extra: impl FnOnce(&Ui, f32, f32)) -> bool {
        let p = self.palette;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let radius = self.radii().control;
        if on {
            ui.painter().rect_filled(rect, radius, p.select);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, radius, p.hover);
        }
        let y = rect.center().y;
        if let Some(n) = num {
            let g = ui
                .painter()
                .layout_no_wrap(n.to_string(), icons::ui_font(13.0), if on { p.text } else { p.muted });
            ui.painter().galley(pos2(rect.left() + 8.0, y - g.size().y / 2.0), g, p.muted);
        }
        let g = ui.painter().layout_no_wrap(name.to_owned(), icons::ui_font(13.0), p.text);
        ui.painter().galley(pos2(rect.left() + 28.0, y - g.size().y / 2.0), g, p.text);
        extra(ui, rect.right() - 8.0, y);
        resp.clicked()
    }

    fn app_mark(&self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        resp.on_hover_text("CodeCraft");
        let tile = brand::texture(ui.ctx(), brand::Mark::Tile);
        egui::Image::from_texture(egui::load::SizedTexture::from_handle(&tile)).paint_at(ui, rect);
    }

    fn project(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if !self.has_folder() {
            Frame::new().inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new("You haven't opened a folder yet.").color(p.muted)).wrap());
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                let size = vec2(ui.available_width(), 30.0);
                for (label, command) in [("Open folder", Command::OpenFolder), ("Open file", Command::OpenFile)] {
                    let fill = if command == Command::OpenFolder { p.select } else { p.panel };
                    if ui.add_sized(size, appearance::plain_button(&p, label).fill(fill)).clicked() {
                        self.run(command, ui.ctx());
                    }
                }
            });
            return;
        }
        self.project_tree(ui);
    }

    /// The active file's classes, functions and methods; a click jumps there.
    fn outline(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let pill = self.look.corners.pills();
        let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) else {
            empty_state(ui, &p, "No file is open.");
            return;
        };
        if doc.symbols.is_empty() {
            let text = if codecraft_model::File::is_code(doc.lang) {
                "Nothing to list in this file."
            } else {
                "Outlines work for TypeScript, JavaScript, Python, Rust, HTML, CSS and JSON."
            };
            empty_state(ui, &p, text);
            return;
        }
        let caret = doc.caret_line_col().0 - 1;
        let current = doc.symbols.iter().rposition(|s| (s.lines.0..=s.lines.1).contains(&caret));
        let mut go = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 24.0, doc.symbols.len(), |ui, range| {
                for i in range {
                    let symbol = &doc.symbols[i];
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let on = current == Some(i);
                    let plate = if pill { rect.shrink2(vec2(8.0, 0.0)) } else { rect };
                    if on || resp.hovered() {
                        ui.painter()
                            .rect_filled(plate, if pill { 255 } else { 0 }, if on { p.select_soft } else { p.hover });
                    }
                    let x = rect.left() + 14.0 + symbol.depth as f32 * 16.0;
                    let y = rect.center().y;
                    icons::symbol_badge(ui, &p, symbol.kind, pos2(x + 8.0, y));
                    let format = egui::TextFormat::simple(icons::ui_font(13.0), p.text);
                    let mut job = egui::text::LayoutJob::single_section(symbol.name.clone(), format);
                    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - x - 30.0).max(0.0));
                    let name = ui.painter().layout_job(job);
                    ui.painter().galley(pos2(x + 22.0, y - name.size().y / 2.0), name, p.text);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, on, format!("{:?} {}", symbol.kind, symbol.name)));
                    if resp.clicked() {
                        go = Some((symbol.line, symbol.col));
                    }
                }
            });
        if let Some((line, col)) = go {
            self.leave();
            if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                doc.go_to(line, col);
            }
        }
    }

    fn find_body(&mut self, ui: &mut Ui) {
        let (project, open) = (self.index.project(), self.open_texts());
        let scope = results::Scope {
            project: &project,
            open: &open,
            asking: self.asked.is_some(),
        };
        match self.results.show(ui, &self.palette, self.radii().small, &scope) {
            Some(results::Go::Jump(jump)) => {
                let (line, col) = jump.line_col();
                self.jump(&jump.path, line, col);
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)).filter(|t| t.path() == Some(&jump.path)) {
                    jump.show(doc);
                }
            }
            Some(results::Go::Editor) => {
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    doc.focus = true;
                }
            }
            None => {}
        }
    }

    fn problems_body(&mut self, ui: &mut Ui) {
        let empty = match () {
            () if !self.has_folder() => "Open a folder to check its code for errors.",
            () if self.servers.busy().is_some() => "Checking the code…",
            () if self.servers.is_running() => "No problems found.",
            () => "Open a file in a language with error checking to see its problems here. Languages in the settings shows what is installed.",
        };
        match self.problems.show(ui, &self.palette, &self.root, &self.servers.all(), empty) {
            Some(problems::Go::Problem(path, problem)) => {
                self.leave();
                self.show_file(&path);
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)).filter(|t| t.path() == Some(&path)) {
                    doc.go_to_problem(&problem);
                }
            }
            Some(problems::Go::Editor) => {
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    doc.focus = true;
                }
            }
            None => {}
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let style = ChipStyle {
            height: 20.0,
            pad: 7.0,
            gap: 5.0,
            radius: self.radii().small,
            fill: None,
            stroke: None,
            hover: p.hover,
        };
        let font = icons::ui_font(12.0);
        let mut show_problems = false;
        let mut show_languages = false;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tab = self.active.and_then(|i| self.tabs.get(i));
            if let Some(path) = tab.and_then(|t| t.buffer.path()) {
                let rel = path.strip_prefix(self.root.parent().unwrap_or(&self.root)).unwrap_or(path);
                let names = path_parts(rel);
                let mut job = egui::text::LayoutJob::default();
                for (i, name) in names.iter().enumerate() {
                    let last = i + 1 == names.len();
                    let (f, c) = if last { (icons::semibold(12.0), p.text) } else { (font.clone(), p.muted) };
                    job.append(name, 0.0, egui::TextFormat::simple(f, c));
                    if !last {
                        job.append(" › ", 0.0, egui::TextFormat::simple(font.clone(), p.faint));
                    }
                }
                let g = ui.painter().layout_job(job);
                let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 14.0, 20.0), Sense::hover());
                ui.painter().galley(pos2(rect.left() + 7.0, rect.center().y - g.size().y / 2.0), g, p.text);
            }
            if let Some(error) = &self.error {
                icons::chip(
                    ui,
                    &p,
                    &style,
                    error,
                    vec![Part::Icon(Icon::Alert, 12.0, p.error), Part::Text(error.clone(), font.clone(), p.error)],
                );
            }
            if let Some((note, since)) = &self.note {
                let left = NOTE_TIME.saturating_sub(since.elapsed());
                if !left.is_zero() {
                    icons::chip(ui, &p, &style, note, vec![Part::Text(note.clone(), font.clone(), p.text)]);
                    ui.ctx().request_repaint_after(left);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if let Some((done, total)) = self.index.progress() {
                    let text = if total == 0 {
                        "Indexing…".to_owned()
                    } else {
                        format!("Indexing {done} of {total}")
                    };
                    icons::chip(ui, &p, &style, &text, vec![Part::Text(text.clone(), font.clone(), p.muted)]);
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
                let busy = self.servers.busy();
                if let Some(busy) = &busy {
                    let text: String = busy.chars().take(48).collect();
                    icons::chip(ui, &p, &style, busy, vec![Part::Text(text, font.clone(), p.muted)]).on_hover_text(busy);
                }
                let count = self.servers.count();
                if count != (0, 0) || (self.servers.is_running() && busy.is_none()) {
                    let text = problems::summary(count);
                    let (icon, color) = match count {
                        (0, 0) => (Icon::Check, p.ok),
                        (0, _) => problems::mark(&p, codecraft_lsp::Severity::Warning),
                        _ => problems::mark(&p, codecraft_lsp::Severity::Error),
                    };
                    let parts = vec![Part::Icon(icon, 12.0, color), Part::Text(text.clone(), font.clone(), p.muted)];
                    let tip = format!(
                        "Show the Problems window. {} goes to the next one in the file.",
                        commands::keys(Command::NextProblem)
                    );
                    show_problems = icons::chip(ui, &p, &style, &text, parts).on_hover_text(tip).clicked();
                }
                if let Some(repo) = &self.repo {
                    icons::chip(
                        ui,
                        &p,
                        &style,
                        &format!("Branch {}", repo.branch),
                        vec![Part::Icon(Icon::Branch, 12.0, p.muted), Part::Text(repo.branch.clone(), font.clone(), p.muted)],
                    );
                }
                if let Some(tab) = tab.filter(|t| t.media.is_none()) {
                    let seg = |ui: &mut Ui, text: String, tip: &str| {
                        icons::chip(ui, &p, &style, &text, vec![Part::Text(text.clone(), font.clone(), p.muted)]).on_hover_text(tip)
                    };
                    show_languages = seg(ui, tab.lang.name().to_owned(), "Language. Click for error checking.").clicked();
                    if let Some(python) = self.servers.python().filter(|_| tab.lang == syntax::Lang::Python) {
                        seg(ui, python.label.clone(), &format!("Packages come from {}", python.path.display()));
                    }
                    seg(ui, tab.indent_label.clone(), "Indentation");
                    seg(ui, "UTF-8".to_owned(), "File encoding");
                    seg(ui, if tab.buffer.line_ending() == "\r\n" { "CRLF" } else { "LF" }.to_owned(), "Line separator");
                    let (line, col) = tab.caret_line_col();
                    seg(ui, format!("{line}:{col}"), "Line and column");
                    if !tab.more.is_empty() {
                        seg(ui, format!("{} carets", tab.more.len() + 1), "Escape goes back to one");
                    }
                }
            });
        });
        if show_problems {
            self.show_window(Tool::Problems);
        }
        if show_languages {
            self.leave();
            self.open_page(welcome::Section::Languages);
        }
    }

    /// The Settings tab: its pages, and buttons to switch between them.
    fn settings(&mut self, ui: &mut Ui) {
        use welcome::Section;
        let p = self.palette;
        Frame::new()
            .inner_margin(Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (name, at) in [
                        ("Appearance", Section::Appearance),
                        ("Editor", Section::Editor),
                        ("Languages", Section::Languages),
                        ("Updates", Section::Updates),
                    ] {
                        let fill = if self.page_at == at { p.select } else { p.panel };
                        let button = ui.add(appearance::plain_button(&p, name).fill(fill));
                        button.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, self.page_at == at, name));
                        if button.clicked() {
                            self.page_at = at;
                        }
                    }
                });
            });
        match self.page_at {
            Section::Languages => self.languages_page(ui),
            Section::Updates => self.updates_page(ui),
            Section::Editor => options::show(ui, &mut self.look, &p),
            _ => {
                if let Some(page) = &mut self.page {
                    page.show(ui, &mut self.look, &p, self.store.dir());
                }
            }
        }
    }

    fn languages_page(&mut self, ui: &mut Ui) {
        let folder = start::folder_name(&self.root);
        let had = self.debugger_installed();
        let mut has = had;
        let picked = languages::show(ui, &self.palette, &self.servers, &folder, self.radii().control, &mut has);
        if had && !has {
            self.remove_debugger();
            ui.ctx().request_repaint();
        }
        for (kind, answer) in picked {
            let saved = self.servers.answer(kind, answer, ui.ctx());
            self.languages_saved(saved);
            ui.ctx().request_repaint();
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.tab_bar(ui);

        let Some(active) = self.active else {
            if self.page.is_some() {
                self.settings(ui);
                return;
            }
            if let Some(command) = start::show(ui, &p, self.radii().control) {
                self.run(command, ui.ctx());
            }
            return;
        };
        if self.layout == Layout::One {
            self.pane(ui, active, self.side, false);
            return;
        }
        let area = ui.available_rect_before_wrap();
        let at = Layout::cross(area, self.split_at);
        let (upright, level) = self.layout.dividers(area, at);
        let mut lines = Vec::new();
        for (line, id, axis) in [(upright, "split-x", 0), (level, "split-y", 1)] {
            let Some(line) = line else { continue };
            let grip = ui.interact(line.expand(3.0), egui::Id::unique(id), Sense::click_and_drag());
            let on = grip.hovered() || grip.dragged();
            if on {
                let icon = [egui::CursorIcon::ResizeHorizontal, egui::CursorIcon::ResizeVertical];
                ui.ctx().set_cursor_icon(icon[axis]);
            }
            if let Some(pos) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
                self.split_at[axis] = ((pos - area.min)[axis] / area.size()[axis]).clamp(0.2, 0.8);
            }
            lines.push((line, if on { p.indicator } else { p.line }));
        }
        // While the keyboard is on its way to the active view, the one it comes from still has it.
        let moving = self.tabs.get_mut(active).is_some_and(|tab| {
            tab.enter(self.side);
            tab.focus
        });
        // The view with the keyboard goes last, so its file is drawn with the latest edits.
        let main = self.side;
        let views: Vec<(usize, usize)> = self.views.iter().copied().enumerate().collect();
        for (side, index) in views.iter().filter(|v| v.0 != main).chain(views.get(main)) {
            let rect = self.layout.rect(area, at, 2.0, *side);
            let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("side", side)).max_rect(rect));
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            self.pane(&mut ui, *index, *side, moving);
        }
        // A file open in several views is left with the caret of the one in use.
        if let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) {
            tab.enter(self.side);
        }
        for (line, color) in lines {
            ui.painter().line_segment([line.min, line.max], Stroke::new(1.0, color));
        }
        ui.advance_cursor_after_rect(area);
    }

    /// One view of the editor: breadcrumbs, the find bar in the one with the keyboard, and the code.
    /// `moving` says that the keyboard is about to go to the active view.
    fn pane(&mut self, ui: &mut Ui, index: usize, side: usize, moving: bool) {
        let p = self.palette;
        let root = self.root.clone();
        let blocked = self.dialog_open();
        // After a dialog the keyboard goes back to a terminal, a program or the tree, when it was there.
        let held = self.terminals.console.had_focus || self.runs.console.had_focus || self.debugs.console.had_focus || self.explorer.had_focus;
        let small = self.radii().small;
        let main = side == self.side;
        let Some(tab) = self.tabs.get_mut(index) else { return };
        tab.enter(side);

        // Breadcrumbs
        let (crumbs, _) = ui.allocate_exact_size(vec2(ui.available_width(), CRUMBS_H), Sense::hover());
        let rel = tab
            .buffer
            .path()
            .map(|path| path.strip_prefix(&root).unwrap_or(path).to_path_buf())
            .unwrap_or_default();
        let names = path_parts(&rel);
        let mut x = crumbs.left() + 12.0;
        for (i, name) in names.iter().enumerate() {
            let last = i + 1 == names.len();
            let g = ui
                .painter()
                .layout_no_wrap(name.clone(), icons::ui_font(12.0), if last && main { p.text } else { p.muted });
            ui.painter().galley(pos2(x, crumbs.center().y - g.size().y / 2.0), g.clone(), p.muted);
            x += g.size().x + 2.0;
            if !last {
                icons::paint(ui, Icon::ChevR, pos2(x + 6.0, crumbs.center().y), 12.0, p.faint);
                x += 14.0;
            }
        }
        ui.painter().hline(crumbs.x_range(), crumbs.bottom(), Stroke::new(1.0, p.line_soft));

        if let Some(mut media) = tab.media.take() {
            let id = editor::view_id(side);
            let wanted = tab.focus;
            let focused = editor::take_keyboard(ui, tab, id, blocked, main);
            if blocked && held {
                tab.focus = wanted;
            }
            media.show(ui, &p, tab.path().unwrap_or(Path::new("")), small, id, focused && !blocked, blocked);
            tab.media = Some(media);
            if focused && !main && !moving {
                self.go_to_view(side);
            }
            return;
        }

        let notice = tab.path().and_then(|path| self.servers.notice(tab.lang, path));
        let mut saved = Ok(());
        if let Some((kind, notice)) = notice {
            let folder = root.file_name().unwrap_or_default().to_string_lossy();
            if let Some(answer) = problems::bar(ui, &p, &notice, &folder) {
                saved = self.servers.answer(kind, answer, ui.ctx());
                tab.focus = main;
                ui.ctx().request_repaint();
            }
        }

        if self.find.open && main {
            self.find.bar(ui, tab, &p, small);
            if let Some(error) = self.find.error.take() {
                self.error = Some(error);
            }
        }
        self.runs.marks.update(tab);
        let matches = if main { self.find.shown() } else { &[] };
        let wanted = tab.focus;
        let mut diff = tab.diff.take();
        let shown = diff.as_mut().filter(|d| d.side == side).map(|d| d.before(ui, tab, &p, small, blocked));
        let place = shown.map_or_else(|| ui.available_rect_before_wrap(), |s| s.0);
        let mut code = ui.new_child(egui::UiBuilder::new().id_salt("code").max_rect(place));
        code.set_clip_rect(place.intersect(ui.clip_rect()));
        let mut outcome = editor::show(
            &mut code,
            tab,
            &p,
            &mut self.clip,
            &mut self.complete,
            &mut self.tips,
            matches,
            self.look.indent_lines,
            blocked,
            main,
        );
        let mut go = None;
        if let Some((place, clicked)) = shown {
            go = clicked;
            let error = diff.as_mut().and_then(|d| d.after(ui, tab, place, &p, small));
            outcome.error = outcome.error.or(error);
        }
        tab.diff = diff;
        if go == Some(diff::Go::Close) {
            tab.close_diff();
            tab.focus = main;
        }
        if blocked && held {
            tab.focus = wanted;
        }
        let test = outcome.test.and_then(|i| Some((tab.path()?.to_path_buf(), tab.tests.get(i)?.names.clone())));
        if outcome.error.is_some() {
            self.error = outcome.error;
        }
        if outcome.focused && !main && !moving {
            self.go_to_view(side);
        }
        if matches!(go, Some(diff::Go::Next | diff::Go::Previous)) {
            self.go_to_view(side);
            self.step_change(go == Some(diff::Go::Previous));
        }
        if outcome.definition {
            self.ask(false, ui.ctx());
        }
        if outcome.fixes {
            self.quick_fixes(ui.ctx());
        }
        if let Some((path, names)) = test {
            self.run_test(&path, names, ui.ctx());
        }
        self.languages_saved(saved);
    }

    fn tab_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let r = self.radii();
        let square = self.look.corners.joined();
        let rounded = self.look.corners.pills();
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), TABS_H), Sense::hover());
        ui.painter().rect_filled(
            bar,
            CornerRadius {
                nw: r.panel,
                ne: r.panel,
                sw: 0,
                se: 0,
            },
            p.panel,
        );
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.line_soft));
        let inset = if square {
            0.0
        } else if rounded {
            6.0
        } else {
            4.0
        };
        let gap = if square { 0.0 } else { 2.0 };
        let mut view = bar.shrink2(vec2(inset, 0.0));
        if self.active.is_some() {
            view.max.x = bar.right() - 38.0;
            let at = Rect::from_center_size(pos2(bar.right() - 20.0, bar.center().y), vec2(26.0, 26.0));
            let tone = if self.layout == Layout::One { Tone::Normal } else { Tone::Active };
            let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("split-button").max_rect(at));
            let button = icons::icon_button(&mut ui, &p, r.small, 26.0, Icon::Split, "Split the editor", tone);
            egui::Popup::menu(&button).align(egui::RectAlign::BOTTOM_END).show(|ui| self.layout_menu(ui));
        }
        let page = self.page.as_ref().map(|_| "Settings");
        let names: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.name.as_str())
            .chain(page)
            .map(|name| ui.painter().layout_no_wrap(name.to_owned(), icons::ui_font(13.0), Color32::PLACEHOLDER))
            .collect();
        // Badge, name and close button with their padding.
        let widths: Vec<f32> = names.iter().map(|g| 12.0 + 15.0 + 7.0 + g.size().x + 7.0 + 18.0 + 10.0).collect();
        if ui.rect_contains_pointer(bar) {
            let wheel = ui.input(|i| i.smooth_scroll_delta());
            self.tab_scroll -= wheel.x + wheel.y;
        }
        // Bring the active tab into view when it, the number of tabs or the room changes, not while
        // the user scrolls.
        let current = self.active.or(page.map(|_| self.tabs.len()));
        let shown = (current, names.len(), view.width());
        let reveal = if self.tab_shown == shown { None } else { current };
        self.tab_shown = shown;
        self.tab_scroll = scroll_tabs(&widths, gap, view.width(), self.tab_scroll, reveal);
        let more_right = widths.iter().map(|w| w + gap).sum::<f32>() - gap - self.tab_scroll > view.width() + 0.5;

        let clip = view.intersect(ui.clip_rect());
        let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt("tabs").max_rect(view));
        ui.set_clip_rect(clip);
        let mut x = view.left() - self.tab_scroll;
        let top = bar.top() + inset;
        let mut close = None;
        let mut pick = None;
        // The last one without a file is the Settings tab.
        let tabs = self.tabs.iter().map(Some).chain(page.map(|_| None));
        for (i, ((tab, g), w)) in tabs.zip(names).zip(widths).enumerate() {
            let active = current == Some(i);
            let name = tab.map_or("Settings", |t| t.name.as_str());
            let modified = tab.is_some_and(|t| t.buffer.is_modified());
            let missing = tab.is_some_and(editor::Doc::is_missing);
            let path = tab.and_then(|t| t.buffer.path()).map(Path::to_path_buf).unwrap_or_default();
            let change = self.change(&path);
            let rect = Rect::from_min_max(pos2(x, top), pos2(x + w, bar.bottom()));
            x += w + gap;
            if !rect.intersects(view) {
                continue;
            }
            let id = ui.scope_id().with(("tab", i));
            let resp = ui.interact(rect, id, Sense::click());
            let x_rect = Rect::from_center_size(pos2(rect.right() - 10.0 - 9.0, rect.center().y), vec2(18.0, 18.0));
            let x_resp = ui.interact(x_rect, id.with("x"), Sense::click()).on_hover_text(format!("Close {name}"));
            let radius = if square {
                CornerRadius::ZERO
            } else {
                CornerRadius {
                    nw: r.control,
                    ne: r.control,
                    sw: 0,
                    se: 0,
                }
            };
            if active {
                ui.painter().rect_filled(rect, radius, p.editor);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, radius, p.hover);
            }
            if square {
                ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, p.line_soft));
            }
            let y = rect.center().y;
            let badge = pos2(rect.left() + 12.0 + 7.5, y);
            if tab.is_some() {
                icons::file_badge(ui, &p, &path, badge);
            } else {
                icons::paint(ui, Icon::Gear, badge, 15.0, p.muted);
            }
            let color = match change {
                Some(Change::Modified) => p.modified_text,
                Some(Change::Added) => p.added_text,
                _ if active || resp.hovered() => p.text,
                _ => p.muted,
            };
            let name_x = rect.left() + 34.0..=rect.left() + 34.0 + g.size().x;
            ui.painter().galley(pos2(rect.left() + 34.0, y - g.size().y / 2.0), g, color);
            if missing {
                ui.painter().hline(name_x, y + 1.0, Stroke::new(1.0, color));
                let again = if tab.is_some_and(|t| t.media.is_some()) {
                    ""
                } else {
                    " Saving creates it again."
                };
                resp.clone().on_hover_text(format!("Deleted from disk.{again}"));
            }
            if x_resp.hovered() {
                ui.painter().rect_filled(x_rect, r.small, p.raised);
            }
            if modified && !x_resp.hovered() {
                // Unsaved changes: a dot where the close button is, until the pointer reaches it.
                ui.painter().circle_filled(x_rect.center(), 4.0, p.text);
            } else {
                icons::paint(ui, Icon::X, x_rect.center(), 12.0, if x_resp.hovered() { p.text } else { p.faint });
            }
            if active {
                let (l, rr) = if square {
                    (rect.left(), rect.right())
                } else {
                    (rect.left() + 8.0, rect.right() - 8.0)
                };
                let underline = Rect::from_min_max(pos2(l, rect.bottom() - 2.0), pos2(rr, rect.bottom()));
                let away = self.tool_focus.is_some_and(|t| self.tools.is_open(t));
                ui.painter()
                    .rect_filled(underline, if square { 0.0 } else { 2.0 }, if away { p.faint } else { p.indicator });
            } else if self.layout != Layout::One && self.views.contains(&i) {
                let underline = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 2.0), pos2(rect.right() - 8.0, rect.bottom()));
                ui.painter().rect_filled(underline, 2.0, p.faint);
            }
            let mut state = change.map(|c| format!(", {}", c.label())).unwrap_or_default();
            if modified {
                state.push_str(", unsaved changes");
            }
            if missing {
                state.push_str(", deleted from disk");
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, format!("{name}{state}")));
            if x_resp.clicked() || resp.middle_clicked() {
                close = Some(i);
            } else if resp.clicked() {
                pick = Some(i);
            }
        }
        // Fade the sides where more tabs are hidden.
        let edge = |left: f32| Rect::from_min_size(pos2(left, top), vec2(24.0, bar.bottom() - 1.0 - top));
        if self.tab_scroll > 0.5 {
            fade(ui.painter(), edge(view.left()), p.panel, Color32::TRANSPARENT);
        }
        if more_right {
            fade(ui.painter(), edge(view.right() - 24.0), Color32::TRANSPARENT, p.panel);
        }
        let files = self.tabs.len();
        match pick {
            Some(i) if i < files => {
                if self.active != Some(i) {
                    self.leave();
                }
                self.show_tab(i);
            }
            Some(_) => self.open_page(self.page_at),
            None => {}
        }
        match close {
            Some(i) if i < files => self.close(i),
            Some(_) => self.close_page(),
            None => {}
        }
    }
}

/// Add a place to go back to, once for every line.
fn remember(trail: &mut Vec<Place>, place: Place) {
    if trail.last().is_some_and(|last| last.0 == place.0 && last.1 == place.1) {
        trail.pop();
    }
    trail.push(place);
    if trail.len() > MAX_TRAIL {
        trail.remove(0);
    }
}

/// Windows also sends the character of an Alt shortcut as typed text: Alt+7 would type a 7. AltGr
/// arrives as Ctrl+Alt and keeps its text.
fn drop_alt_text(events: &mut Vec<egui::Event>) {
    let mut shortcut = false;
    events.retain(|event| {
        let drop = shortcut && matches!(event, egui::Event::Text(_));
        shortcut = matches!(event, egui::Event::Key { pressed: true, modifiers: m, .. } if m.alt && !m.ctrl);
        !drop
    });
}

/// Where the tab bar should be scrolled to: `scroll` kept within the tabs, moved just enough to show
/// tab `reveal` whole, with a margin so the edge fade stays off it.
fn scroll_tabs(widths: &[f32], gap: f32, view: f32, scroll: f32, reveal: Option<usize>) -> f32 {
    const MARGIN: f32 = 28.0;
    let total = widths.iter().map(|w| w + gap).sum::<f32>() - gap;
    let mut scroll = scroll;
    if let Some(i) = reveal
        && let Some(w) = widths.get(i)
    {
        let left = widths.iter().take(i).map(|w| w + gap).sum::<f32>();
        scroll = scroll.max(left + w + MARGIN - view).min(left - MARGIN);
    }
    scroll.min(total - view).max(0.0)
}

/// Fill `rect` with a gradient from `left` to `right`.
fn fade(painter: &egui::Painter, rect: Rect, left: Color32, right: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// A top-left corner drawn with `radius`, its box's top-left at `at`, 14 points a side.
fn corner_glyph(painter: &egui::Painter, at: egui::Pos2, radius: f32, stroke: Stroke) {
    let side = 14.0;
    let r = radius.min(side);
    let mut points = vec![pos2(at.x, at.y + side)];
    let steps = 10;
    for s in 0..=steps {
        let a = std::f32::consts::FRAC_PI_2 * s as f32 / steps as f32;
        points.push(pos2(at.x + r - r * a.cos(), at.y + r - r * a.sin()));
    }
    points.push(pos2(at.x + side, at.y));
    painter.add(egui::Shape::line(points, stroke));
}

fn empty_state(ui: &mut Ui, p: &Palette, text: &str) {
    Frame::new().inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
        // Wrapped: a long line would push a side panel wider.
        ui.add(egui::Label::new(egui::RichText::new(text).color(p.muted)).wrap());
    });
}

/// Two letters for the project badge: the first letters of the first two words, or the first two letters.
fn initials(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        prev_lower = ch.is_lowercase();
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    let letters: String = match words.as_slice() {
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
        [a] => a.chars().take(2).collect(),
        [] => "?".into(),
    };
    letters.to_uppercase()
}

/// The folders and name in a path, without the `\` after a drive.
fn path_parts(path: &Path) -> Vec<String> {
    let parts = path.components().filter(|c| *c != std::path::Component::RootDir);
    parts.map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()
}

/// `C:\Users\me\Dev\x` → `~\Dev\x` when it sits under the home folder.
fn home_relative(path: &Path) -> String {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

/// Keep number keys meant for an open menu from being typed into the code, which is drawn after it.
fn drop_typed(ui: &Ui) {
    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_bar_scrolls_to_the_active_tab_and_stays_in_range() {
        let tabs = [100.0; 10];
        assert_eq!(scroll_tabs(&tabs, 0.0, 400.0, 0.0, Some(1)), 0.0);
        assert_eq!(scroll_tabs(&tabs, 0.0, 400.0, 0.0, Some(9)), 600.0);
        assert_eq!(scroll_tabs(&tabs, 0.0, 400.0, 0.0, Some(5)), 228.0);
        assert_eq!(scroll_tabs(&tabs, 0.0, 400.0, 600.0, Some(0)), 0.0);
        assert_eq!(scroll_tabs(&tabs, 0.0, 400.0, 9000.0, None), 600.0);
        assert_eq!(scroll_tabs(&tabs[..2], 0.0, 400.0, 50.0, None), 0.0);
        assert_eq!(scroll_tabs(&[], 2.0, 400.0, 50.0, None), 0.0);
        // A tab wider than the bar shows its start.
        assert_eq!(scroll_tabs(&[100.0, 500.0, 100.0], 0.0, 300.0, 0.0, Some(1)), 72.0);
    }

    #[test]
    fn alt_shortcuts_type_nothing_but_altgr_does() {
        let typed = |modifiers| {
            let key = egui::Event::Key {
                key: egui::Key::Num7,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            let mut events = vec![key, egui::Event::Text("7".into()), egui::Event::Text("x".into())];
            drop_alt_text(&mut events);
            events.len() - 1
        };
        assert_eq!(typed(egui::Modifiers::ALT), 1);
        assert_eq!(typed(egui::Modifiers::ALT | egui::Modifiers::CTRL), 2);
        assert_eq!(typed(egui::Modifiers::NONE), 2);
    }

    #[test]
    fn project_initials() {
        assert_eq!(initials("fieldnotes"), "FI");
        assert_eq!(initials("CodeCraft"), "CC");
        assert_eq!(initials("my-app"), "MA");
        assert_eq!(initials(""), "?");
    }
}
