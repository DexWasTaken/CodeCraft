//! Running things: the list and buttons in the toolbar, and the Run window with a tab for each run.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_dap::{News, Pause, Session, Step};
use codecraft_terminal::{Ended, Size, Terminal};
use codecraft_theme::Palette;
use egui::{Event, Popup, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::adapters::{Debug, Trouble};
use crate::commands::{self, Command};
use crate::console::{self, Clicked, Console, Place};
use crate::icons::{self, ChipStyle, Icon, Part, Tone};
use crate::launch::{self, Failure, Package, Prepared, Setup, Tests, What};
use crate::links::{Links, To, mark};
use crate::setups::{self, Done, Editor};
use crate::testing::{self, Marks, Open, Results};
use crate::tools::Tool;
use crate::{App, Pick, debug, setup};

/// How long a program has to stop by itself.
const PATIENCE: Duration = Duration::from_secs(2);
/// Finished runs past this many tabs close, the oldest first.
const MAX_TABS: usize = 10;
const MENU_W: f32 = 290.0;
const ONLY_PYTHON: &str = "Only Python files can be debugged for now.";
/// How much of the Debug window its console gets.
const CONSOLE: f32 = 0.4;
/// How much of the window the tree of tests gets. In a window narrower than the second one it goes on top.
const TREE: f32 = 0.36;
const NARROW: f32 = 480.0;

/// Something that can be picked to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// Whatever file is open by then.
    #[default]
    Current,
    File(PathBuf),
    Script {
        folder: String,
        name: String,
    },
    /// One of the user's own, by name.
    Setup(String),
    Tests(Tests),
}

/// The last one is for a program that is being debugged.
type Started = Result<(Terminal, Box<Prepared>, Option<Box<Session>>), Failure>;

enum State {
    Starting(mpsc::Receiver<Started>),
    /// Also after it ended, until the window closes.
    There(Terminal, Box<Prepared>),
    Failed(Failure),
}

struct Tab {
    target: Target,
    setup: Setup,
    state: State,
    since: Instant,
    /// When it was asked to stop, and whether it was made to.
    stopping: Option<(Instant, bool)>,
    /// Start it again once it has stopped.
    again: bool,
    /// How it ended. `None` while it runs.
    worked: Option<bool>,
    /// The user ended it.
    stopped: bool,
    /// How the tests go, when it runs those.
    tests: Option<Box<Results>>,
    /// The debugger, while it runs with one.
    session: Option<Box<Session>>,
    /// The program just paused.
    paused: bool,
    /// Why the debugger gave up.
    trouble: Option<String>,
}

impl Tab {
    fn is_running(&self) -> bool {
        self.worked.is_none()
    }

    fn is_paused(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_paused())
    }

    /// Something runs in it that wasn't told to stop.
    fn would_lose(&self) -> bool {
        self.is_running() && (self.stopping.is_none() || self.again)
    }

    /// Ask the program to stop with Ctrl+C. One that doesn't is ended, also when asked twice.
    fn stop(&mut self) {
        match &mut self.state {
            _ if self.worked.is_some() => {}
            State::Starting(_) => {
                // What still starts is ended, as nobody takes it.
                self.state = State::Failed("It was stopped before it started.".to_owned().into());
                self.worked = Some(false);
            }
            State::There(terminal, _) if self.stopping.is_some() => {
                terminal.kill();
                self.stopping = Some((Instant::now(), true));
            }
            State::There(terminal, _) => {
                // A paused program doesn't notice Ctrl+C.
                match &mut self.session {
                    Some(session) => session.stop(),
                    None => terminal.text("\u{3}"),
                }
                self.stopping = Some((Instant::now(), false));
            }
            State::Failed(_) => {}
        }
    }

    /// Look how it goes. Returns true when something changed.
    fn tick(&mut self, ctx: &egui::Context) -> bool {
        if let State::Starting(rx) = &self.state {
            let state = match rx.try_recv() {
                Ok(Ok((terminal, prepared, session))) => {
                    self.session = session;
                    State::There(terminal, prepared)
                }
                Ok(Err(failure)) => State::Failed(failure),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => State::Failed("It couldn't start.".to_owned().into()),
            };
            if matches!(state, State::Failed(_)) {
                self.worked = Some(false);
            }
            self.since = Instant::now();
            self.state = state;
            return true;
        }
        let State::There(terminal, prepared) = &mut self.state else {
            return false;
        };
        if self.worked.is_some() {
            return false;
        }
        if let Some(session) = &mut self.session {
            for news in session.tick() {
                match news {
                    News::Paused => self.paused = true,
                    News::Failed(why) => {
                        self.trouble = Some(why);
                        terminal.kill();
                    }
                }
            }
            if let Some(wait) = session.waits() {
                ctx.request_repaint_after(wait);
            }
        }
        if let Some(ended) = terminal.ended() {
            self.session = None;
            let code = if let Ended::Exit(code) | Ended::Failed(code) = ended { code } else { 0 };
            let stopped = self.stopping.take().is_some();
            self.stopped = stopped;
            if let Some(why) = self.trouble.take().filter(|_| !stopped) {
                terminal.note(&format!("\x1b[31m{why} The program was ended.\x1b[0m"));
                self.worked = Some(false);
                return true;
            }
            terminal.note(&ending(code, stopped, self.since.elapsed()));
            if code != 0 && !stopped {
                for (text, hint) in &prepared.hints {
                    if terminal.has(text) {
                        terminal.note(&format!("\x1b[33m{hint}\x1b[0m"));
                    }
                }
            }
            self.worked = Some(code == 0 || stopped);
            return true;
        }
        if let Some((since, false)) = self.stopping {
            ctx.request_repaint_after(Duration::from_millis(100));
            if since.elapsed() > PATIENCE || batch_asks(terminal) {
                self.stop();
            }
        }
        false
    }

    /// Read how the tests go. `ended` is for the moment the run ends.
    fn read_tests(&mut self, ended: bool, marks: &mut Marks) {
        let (Some(tests), State::There(_, prepared)) = (&mut self.tests, &self.state) else {
            return;
        };
        if let Some(scratch) = &prepared.scratch {
            tests.read(&scratch.results(), ended, marks);
        }
        if ended {
            tests.end(self.stopped, marks);
        }
    }

    /// The terminal to show, and whether something runs in it.
    fn shown(&self) -> Option<(&Terminal, bool)> {
        let State::There(terminal, _) = &self.state else { return None };
        match self.tests.as_ref().and_then(|t| t.detail()) {
            Some(detail) => Some((detail, false)),
            None => Some((terminal, self.is_running() && !self.is_paused())),
        }
    }
}

fn start_debugger(debug: &Debug, prepared: &mut Prepared, ctx: &egui::Context) -> Result<Box<Session>, Failure> {
    if !prepared.python {
        return Err(ONLY_PYTHON.to_owned().into());
    }
    let wake = ctx.clone();
    let session = debug.python(&mut prepared.launch, move || wake.request_repaint());
    session.map(Box::new).map_err(|trouble| match trouble {
        Trouble::Other(why) => why.into(),
        Trouble::Missing => Failure {
            why: "Debugging Python needs debugpy, which isn't installed yet. It is 5.4 MB, comes from PyPI and goes into CodeCraft's own folder, not into your project.".to_owned(),
            get: None,
            debugger: true,
        },
    })
}

/// A part of a window.
fn part(ui: &mut Ui, id: &str, rect: Rect) -> Ui {
    let mut part = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    part.set_clip_rect(rect.intersect(ui.clip_rect()));
    part
}

/// The last line of a run.
fn ending(code: u32, stopped: bool, time: Duration) -> String {
    let time = match time.as_secs_f32() {
        s if s < 60.0 => format!("{s:.1} s"),
        s => format!("{} min {} s", s as u32 / 60, s as u32 % 60),
    };
    // Windows' own codes, such as for a crash, are only known like this.
    let shown = if code > i32::MAX as u32 { format!("0x{code:08X}") } else { code.to_string() };
    match code {
        _ if stopped => format!("Stopped after {time}"),
        0 => format!("\x1b[32mFinished after {time}\x1b[0m"),
        _ => format!("\x1b[31mFailed with exit code {shown} after {time}\x1b[0m"),
    }
}

/// Batch files ask whether to stop after Ctrl+C. By then, the program in them has.
fn batch_asks(terminal: &Terminal) -> bool {
    let lines = terminal.screen_and_lines().1;
    lines.iter().rfind(|l| !l.text.is_empty()).is_some_and(|l| l.text.ends_with("/N)?"))
}

/// Where things run.
pub struct Scope {
    pub root: PathBuf,
    /// The Python that the language server uses.
    pub python: Option<PathBuf>,
    /// To debug it instead of only running it.
    pub debug: Option<Debug>,
}

/// What was clicked in the window.
enum Go {
    Place(PathBuf, usize, usize),
    Rerun,
    Stop,
    Editor,
    /// A test, or where it failed.
    Test(Open),
    /// Run only the failed tests again.
    Failed,
    Step(Step),
    /// Pause the program.
    Hold,
    /// Show one of the calls of a paused program.
    Call(usize),
    /// Install the debugger and go on.
    Install,
}

#[derive(Default)]
pub struct Runs {
    /// This is the Debug window.
    debug: bool,
    tabs: Vec<Tab>,
    active: usize,
    /// Scroll to the active tab.
    reveal: bool,
    links: Links,
    /// What to close once the user says so, as it still runs.
    asking: Option<Target>,
    pub console: Console,
    /// The scripts of the project, from when the list was last opened.
    packages: Vec<Package>,
    /// The folders with tests, from then too.
    suites: Vec<Tests>,
    pub marks: Marks,
    tree: testing::View,
    /// The user said that the debugger may be installed.
    install: bool,
}

impl Runs {
    pub fn for_debug() -> Runs {
        Runs {
            debug: true,
            ..Runs::default()
        }
    }

    fn session(&self) -> Option<&Session> {
        self.tabs.get(self.active)?.session.as_deref()
    }

    fn session_mut(&mut self) -> Option<&mut Session> {
        self.tabs.get_mut(self.active)?.session.as_deref_mut()
    }

    /// Where the program that shows is paused.
    pub fn pause(&self) -> Option<&Pause> {
        self.session()?.pause()
    }

    pub fn is_paused(&self) -> bool {
        self.session().is_some_and(Session::is_paused)
    }

    /// Whether a program just paused. That one shows then.
    pub fn take_paused(&mut self) -> bool {
        let Some(at) = self.tabs.iter().position(|t| t.paused) else { return false };
        for tab in &mut self.tabs {
            tab.paused = false;
        }
        self.reveal |= self.active != at;
        self.active = at;
        true
    }

    pub fn step(&mut self, step: Step) {
        if let Some(session) = self.session_mut() {
            session.step(step);
        }
    }

    pub fn hold(&mut self) {
        if let Some(session) = self.session_mut() {
            session.hold();
        }
    }

    pub fn pick(&mut self, call: usize) {
        if let Some(session) = self.session_mut() {
            session.pick(call);
        }
    }

    /// Tell every program about the breakpoints in a file.
    pub fn set_breakpoints(&mut self, path: &Path, lines: &[usize]) {
        for session in self.tabs.iter_mut().filter_map(|t| t.session.as_mut()) {
            session.set_breakpoints(path, lines.to_vec());
        }
    }

    /// What is typed goes to a program.
    pub fn typing(&self) -> bool {
        self.console.focused && self.tabs.get(self.active).and_then(Tab::shown).is_some_and(|s| s.1)
    }

    /// The keyboard is somewhere in the window.
    pub fn focused(&self) -> bool {
        self.console.focused || self.tree.focused
    }

    /// The window isn't on screen.
    fn hide(&mut self) {
        self.console.hide();
        self.tree.focused = false;
    }

    pub fn is_running(&self, target: &Target) -> bool {
        self.tabs.iter().any(|t| t.target == *target && t.is_running())
    }

    /// The tabs where something runs.
    pub fn running(&self) -> Vec<usize> {
        (0..self.tabs.len()).filter(|i| self.tabs[*i].is_running()).collect()
    }

    /// Run something in its own tab. What still runs there stops first.
    fn start(&mut self, target: Target, setup: Setup, scope: Scope, ctx: &egui::Context) {
        let at = self.tabs.iter().position(|t| t.target == target);
        let at = at.unwrap_or_else(|| {
            self.make_room();
            self.tabs.push(Tab {
                target,
                setup: setup.clone(),
                state: State::Failed(String::new().into()),
                since: Instant::now(),
                stopping: None,
                again: false,
                worked: Some(true),
                stopped: false,
                tests: None,
                session: None,
                paused: false,
                trouble: None,
            });
            self.tabs.len() - 1
        });
        self.active = at;
        self.reveal = true;
        self.links.forget();
        let size = self.console.size.unwrap_or(Size { columns: 100, rows: 8 });
        let tab = &mut self.tabs[at];
        tab.setup = setup.clone();
        if tab.is_running() && matches!(tab.state, State::There(..)) {
            if tab.stopping.is_none() {
                tab.stop();
            }
            tab.again = true;
            return;
        }
        tab.tests = match &setup.what {
            What::Tests(which, only) => Some(Box::new(Results::new(which, !only.is_empty(), &scope.root, &mut self.marks))),
            _ => None,
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        codecraft_text::background::run(move || {
            let started = launch::prepare(&setup, &scope.root, scope.python.as_deref()).and_then(|mut prepared| {
                let session = match &scope.debug {
                    Some(debug) => Some(start_debugger(debug, &mut prepared, &ctx)?),
                    None => None,
                };
                let wake = ctx.clone();
                let terminal = Terminal::start(&prepared.launch, size, move || wake.request_repaint());
                let why = |e: String| format!("It couldn't start: {}", e.rsplit("failed: ").next().unwrap_or(&e));
                Ok((terminal.map_err(why)?, Box::new(prepared), session))
            });
            let _ = tx.send(started);
            ctx.request_repaint();
        });
        tab.state = State::Starting(rx);
        tab.worked = None;
        tab.stopping = None;
        tab.again = false;
    }

    /// Close the oldest finished runs when there are too many.
    fn make_room(&mut self) {
        while self.tabs.len() >= MAX_TABS
            && let Some(i) = self.tabs.iter().position(|t| !t.is_running())
        {
            self.close(i);
        }
    }

    /// Close a tab and end what runs in it.
    fn close(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active > index || self.active == self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
    }

    /// What would end when everything closes.
    pub fn would_end(&self) -> impl Iterator<Item = String> {
        self.tabs.iter().filter(|t| t.would_lose()).map(|t| t.setup.name.clone())
    }

    /// Close a tab, or ask first when something runs in it that wasn't told to stop.
    fn ask_close(&mut self, index: usize) {
        match self.tabs.get(index) {
            Some(tab) if tab.would_lose() => {
                self.asking = Some(tab.target.clone());
                self.active = index;
            }
            _ => self.close(index),
        }
    }

    pub fn close_active(&mut self) {
        self.ask_close(self.active);
    }

    /// The name of the run that is asked about.
    pub fn asking(&self) -> Option<&str> {
        let target = self.asking.as_ref()?;
        self.tabs.iter().find(|t| t.target == *target).map(|t| t.setup.name.as_str())
    }

    /// The answer to that.
    pub fn answer(&mut self, close: bool) {
        let target = self.asking.take();
        if let Some(i) = self.tabs.iter().position(|t| close && Some(&t.target) == target.as_ref()) {
            self.close(i);
        }
    }

    /// Stop the run that shows, or else the one that started last.
    pub fn stop(&mut self) {
        let running = self.running();
        let at = if running.contains(&self.active) {
            Some(self.active)
        } else {
            running.last().copied()
        };
        if let Some(tab) = at.and_then(|i| self.tabs.get_mut(i)) {
            tab.again = false;
            tab.stop();
        }
    }

    /// End everything and wait for that, as the app closes.
    pub fn end(&mut self) {
        let terminals = self.tabs.iter_mut().filter_map(|t| match &mut t.state {
            State::There(terminal, _) => terminal.kill(),
            _ => None,
        });
        for mut child in terminals.collect::<Vec<_>>() {
            let _ = child.wait();
        }
        self.tabs.clear();
    }

    /// Setups got other names.
    fn rename(&mut self, renamed: &[(String, String)]) {
        for tab in &mut self.tabs {
            if let Target::Setup(name) = &mut tab.target
                && let Some((_, new)) = renamed.iter().find(|r| r.0 == *name)
            {
                name.clone_from(new);
                tab.setup.name.clone_from(new);
            }
        }
    }

    /// Returns what has to start again.
    fn tick(&mut self, ctx: &egui::Context) -> Vec<(Target, Setup)> {
        let mut again = Vec::new();
        for tab in &mut self.tabs {
            let ran = tab.is_running();
            if tab.tick(ctx) {
                ctx.request_repaint();
            }
            if ran && tab.tests.is_some() {
                tab.read_tests(!tab.is_running(), &mut self.marks);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            if !tab.is_running() && std::mem::take(&mut tab.again) {
                again.push((tab.target.clone(), tab.setup.clone()));
            }
        }
        // It may have ended by itself. Then the tab stays, to read how.
        self.asking
            .take_if(|a| !self.tabs.iter().any(|t| t.target == *a && (t.is_running() || t.again)));
        again
    }

    fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, root: &Path, blocked: bool) -> Option<Go> {
        let mut go = None;
        if !self.tabs.is_empty() {
            self.head(ui, p, radius, &mut go);
        }
        if let Some(session) = self.session() {
            let area = ui.available_rect_before_wrap();
            let (left, rest, end) = if area.width() < NARROW {
                let (top, rest) = area.split_top_bottom_at_fraction(0.6);
                (top, rest, rest.right_top())
            } else {
                let (left, rest) = area.split_left_right_at_fraction(1.0 - CONSOLE);
                (left, rest, rest.left_bottom())
            };
            let mut place = part(ui, "debug-panel", left);
            let clicked = match session.pause() {
                Some(pause) => debug::panel(&mut place, p, pause).map(Go::Call),
                None => {
                    crate::empty_state(&mut place, p, "Running. It pauses at a breakpoint, or when you press Pause.");
                    None
                }
            };
            let output = self.output(&mut part(ui, "debug-console", rest), p, root, blocked);
            ui.painter().line_segment([rest.min, end], Stroke::new(1.0, p.line_soft));
            ui.advance_cursor_after_rect(area);
            return clicked.or(output).or(go);
        }
        let tab = self.tabs.get_mut(self.active).filter(|t| matches!(t.state, State::There(..)));
        let running = tab.as_ref().is_some_and(|t| t.is_running());
        let tests = tab.and_then(|t| t.tests.as_mut()).filter(|t| running || t.any());
        let Some(tests) = tests else {
            self.tree.focused = false;
            return self.output(ui, p, root, blocked).or(go);
        };
        let area = ui.available_rect_before_wrap();
        let (tree, rest, end) = if area.width() < NARROW {
            let (tree, rest) = area.split_top_bottom_at_fraction(0.5);
            (tree, rest, rest.right_top())
        } else {
            let (tree, rest) = area.split_left_right_at_fraction(TREE);
            (tree, rest, rest.left_bottom())
        };
        let clicked = tests.show(&mut part(ui, "test-tree", tree), p, radius, &mut self.tree, blocked);
        let clicked = clicked.map(|c| match c {
            testing::Go::Open(open) => Go::Test(open),
            testing::Go::Failed => Go::Failed,
            testing::Go::Editor => Go::Editor,
        });
        let output = self.output(&mut part(ui, "test-output", rest), p, root, blocked);
        ui.painter().line_segment([rest.min, end], Stroke::new(1.0, p.line_soft));
        ui.advance_cursor_after_rect(area);
        clicked.or(output).or(go)
    }

    /// What the active run says, in the rest of `ui`.
    fn output(&mut self, ui: &mut Ui, p: &Palette, root: &Path, blocked: bool) -> Option<Go> {
        let mut go = None;
        let (id, name) = if self.debug {
            ("debug-output", "Debug output")
        } else {
            ("run-output", "Run output")
        };
        let id = egui::Id::unique(id);
        let place = Place::new(ui, id, name);
        let terminal = self.tabs.get(self.active).and_then(Tab::shown).map(|s| s.0);
        self.console.keyboard(ui, id, blocked, terminal);
        if self.console.focused && self.keys(ui) {
            go = Some(Go::Editor);
        }
        self.console.size = Some(place.size);
        match self.tabs.get_mut(self.active).map(|t| (&mut t.state, &mut t.tests)) {
            Some((State::There(terminal, prepared), tests)) => {
                let terminal = tests.as_mut().and_then(|t| t.detail_at(place.size)).unwrap_or(terminal);
                terminal.resize(place.size);
                self.console.mouse(ui, &place, terminal);
                let (mut screen, lines) = terminal.screen_and_lines();
                let links = self.links.find(&lines, &[&prepared.launch.folder, root]);
                mark(&mut screen.runs, &links);
                self.console.draw(ui, p, &place, terminal, &screen);
                let at = self.console.pointing_at(ui, &place, terminal);
                if let Some(link) = at.and_then(|at| links.into_iter().find(|l| l.cells.contains(&at))) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    match link.to {
                        _ if !place.resp.clicked() => {}
                        To::Place(path, line, col) => go = Some(Go::Place(path, line, col)),
                        To::Web(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
                    }
                }
            }
            Some((State::Starting(_), _)) => crate::empty_state(ui, p, "Starting…"),
            Some((State::Failed(failure), _)) => {
                crate::empty_state(ui, p, &failure.why);
                if failure.debugger {
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        if crate::appearance::button(ui, p, "Install and debug").clicked() {
                            go = Some(Go::Install);
                        }
                    });
                }
                if let Some((label, url)) = failure.get {
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        if crate::appearance::button(ui, p, label).on_hover_text(url).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                    });
                }
            }
            None => {
                let text = if self.debug {
                    let keys = commands::keys(Command::StartDebug);
                    format!("Nothing is being debugged. Click next to a line number to set a breakpoint, then press {keys}.")
                } else {
                    format!("Nothing has run yet. {} runs what is picked in the toolbar.", commands::keys(Command::Start))
                };
                crate::empty_state(ui, p, &text);
            }
        }
        go
    }

    /// Rerun and Stop, and the tabs.
    fn head(&mut self, ui: &mut Ui, p: &Palette, radius: u8, go: &mut Option<Go>) {
        let mut bar = console::head(ui, p, if self.debug { "debug-head" } else { "run-head" });
        let running = self.tabs.get(self.active).is_some_and(Tab::is_running);
        let tip = commands::tip(if self.debug { "Debug again" } else { "Run again" }, Command::Rerun);
        if icons::icon_button(&mut bar, p, radius, 24.0, Icon::Rerun, &tip, Tone::Colored(p.ok)).clicked() {
            *go = Some(Go::Rerun);
        }
        let tone = if running { Tone::Colored(p.error) } else { Tone::Disabled };
        let tip = commands::tip("Stop", Command::Stop);
        if icons::icon_button(&mut bar, p, radius, 24.0, Icon::Stop, &tip, tone).clicked() {
            *go = Some(Go::Stop);
        }
        bar.add_space(6.0);
        if self.debug {
            self.steps(&mut bar, p, radius, go);
            bar.add_space(6.0);
        }
        let room = bar.available_width();
        let tabs = self.tabs.iter().map(|t| console::Tab {
            name: &t.setup.name,
            mark: match t.worked {
                None if t.is_paused() => Some(Part::Dot(7.0, p.warn)),
                None => Some(Part::Dot(7.0, p.ok)),
                Some(true) => None,
                Some(false) => Some(Part::Icon(Icon::Xc, 12.0, p.error)),
            },
            tip: match &t.state {
                State::There(_, prepared) => prepared.launch.once.as_deref().unwrap_or_default(),
                _ => "",
            },
        });
        let tabs = tabs.collect();
        let reveal = std::mem::take(&mut self.reveal);
        match console::tabs(&mut bar, p, radius, room, self.active, reveal, tabs) {
            Some(Clicked::Show(i)) => self.active = i,
            Some(Clicked::Close(i)) => self.ask_close(i),
            None => {}
        }
    }

    /// The buttons to go on from a pause.
    fn steps(&self, bar: &mut Ui, p: &Palette, radius: u8, go: &mut Option<Go>) {
        let paused = self.is_paused();
        let mut button = |icon, tip: &str, tone| icons::icon_button(bar, p, radius, 24.0, icon, tip, tone).clicked();
        if paused {
            if button(Icon::Play, &commands::tip("Resume", Command::Resume), Tone::Colored(p.ok)) {
                *go = Some(Go::Step(Step::Resume));
            }
        } else {
            let tone = if self.session().is_some() { Tone::Normal } else { Tone::Disabled };
            if button(Icon::Pause, "Pause", tone) {
                *go = Some(Go::Hold);
            }
        }
        let tone = if paused { Tone::Normal } else { Tone::Disabled };
        let into = "Step into (F7)".to_owned();
        for (icon, tip, step) in [
            (Icon::StepOver, commands::tip("Step over", Command::StepOver), Step::Over),
            (Icon::StepInto, into, Step::Into),
            (Icon::StepOut, commands::tip("Step out", Command::StepOut), Step::Out),
        ] {
            if button(icon, &tip, tone) {
                *go = Some(Go::Step(step));
            }
        }
    }

    /// Send what is typed to the program. Returns true when the keyboard goes to the editor.
    fn keys(&mut self, ui: &Ui) -> bool {
        let (events, held) = ui.input(|i| (i.events.clone(), i.modifiers));
        for event in events {
            self.console.typed(&event);
            let key = match event {
                Event::Key {
                    key, pressed: true, modifiers, ..
                } => Some((key, modifiers)),
                _ => None,
            };
            if let Some(to) = key.and_then(|(key, m)| console::step(key, m, self.active, self.tabs.len())) {
                self.active = to;
                self.reveal = true;
                continue;
            }
            let escape = key.is_some_and(|k| k.0 == egui::Key::Escape);
            match self.tabs.get(self.active).and_then(Tab::shown) {
                Some((terminal, true)) => match key {
                    Some((key, m)) => self.console.press(ui, key, m, terminal),
                    None => console::write(ui, terminal, event, held),
                },
                _ if escape => return true,
                Some((terminal, false)) => self.console.read(ui, &event, terminal),
                None => {}
            }
        }
        false
    }
}

impl Runs {
    /// What to call tests. All tests in a folder get the name of what runs them when there are others in there.
    fn title(&self, which: &Tests) -> String {
        let same = |s: &&Tests| which.file.is_empty() && s.folder == which.folder && s.runner != which.runner;
        match self.suites.iter().find(same) {
            Some(_) => format!("{} ({})", which.title(), which.runner.name()),
            None => which.title(),
        }
    }
}

impl App {
    /// The setup behind something to run. For the current file it is the one that is open now.
    fn setup_for(&self, target: &Target) -> Result<(Target, Setup), String> {
        let setup = match target {
            Target::Current => {
                let doc = self.active.and_then(|i| self.tabs.get(i));
                let path = doc.and_then(|t| t.path());
                let path = path.ok_or("Open a file to run it, or pick something else in the list next to Run.")?;
                if !launch::can_run(path) {
                    let name = setup::name_of(path);
                    return Err(format!("{name} can't run by itself. Pick something else in the list next to Run."));
                }
                if doc.is_some_and(|d| !d.tests.is_empty()) {
                    return self.setup_for(&Target::Tests(in_file(path, Vec::new())));
                }
                return Ok((Target::File(path.to_path_buf()), Setup::file(path)));
            }
            Target::File(path) => Setup::file(path),
            Target::Script { folder, name } => Setup::new(
                name,
                What::Script {
                    folder: folder.clone(),
                    name: name.clone(),
                },
            ),
            Target::Setup(name) => self.setups.named(name).cloned().ok_or("This run setup is gone.")?,
            Target::Tests(which) => Setup::new(self.runs.title(which), What::Tests(which.clone(), Vec::new())),
        };
        Ok((target.clone(), setup))
    }

    /// Save everything and run something.
    pub fn start_run(&mut self, target: &Target, ctx: &egui::Context) {
        match self.setup_for(target) {
            Ok((target, setup)) => self.start_setup(target, setup, false, ctx),
            Err(why) => self.say(why),
        }
    }

    /// Save everything and debug something.
    pub fn start_debug(&mut self, target: &Target, ctx: &egui::Context) {
        match self.setup_for(target) {
            Ok((_, setup)) if !launch::can_debug(&setup) => self.say(ONLY_PYTHON),
            Ok((target, setup)) => self.start_setup(target, setup, true, ctx),
            Err(why) => self.say(why),
        }
    }

    fn window_of(&mut self, debug: bool) -> &mut Runs {
        if debug { &mut self.debugs } else { &mut self.runs }
    }

    /// Whether Run again and Stop are about the Debug window.
    pub fn on_debug(&self) -> bool {
        self.debugs.focused() || (self.last_debug && !self.runs.focused())
    }

    /// Stop what runs in the window that was used last, or else in the other one.
    pub fn stop_run(&mut self) {
        let debug = self.on_debug();
        let debug = debug == !self.window_of(debug).running().is_empty();
        self.window_of(debug).stop();
    }

    fn start_setup(&mut self, target: Target, setup: Setup, debug: bool, ctx: &egui::Context) {
        if !self.save_all(ctx) {
            // Why is in the status bar, or in a question about the file.
            return;
        }
        self.keep_breakpoints();
        self.last_debug = debug;
        self.show_window(if debug { Tool::Debug } else { Tool::Run });
        let scope = self.run_scope(&setup, debug);
        self.window_of(debug).start(target, setup, scope, ctx);
        ctx.request_repaint();
    }

    fn run_scope(&self, setup: &Setup, debug: bool) -> Scope {
        // Without a folder, there can still be a file.
        let root = match &setup.what {
            What::File(file) | What::Tests(Tests { file, .. }, _) if !self.has_folder() => Path::new(file).parent().map(Path::to_path_buf).unwrap_or_default(),
            _ => self.root.clone(),
        };
        Scope {
            root,
            python: self.servers.python().map(|p| p.path.clone()),
            debug: debug.then(|| Debug {
                dir: self.adapters(),
                install: self.debugs.install,
                breakpoints: self.breakpoints.for_run(),
            }),
        }
    }

    /// Run what the window shows again, or what is picked when that is empty.
    pub fn rerun(&mut self, debug: bool, ctx: &egui::Context) {
        let runs = self.window_of(debug);
        let Some(tab) = runs.tabs.get(runs.active) else {
            let picked = self.setups.picked.clone();
            return if debug {
                self.start_debug(&picked, ctx)
            } else {
                self.start_run(&picked, ctx)
            };
        };
        // With the latest changes to the setup, unless it was removed.
        let old = (tab.target.clone(), tab.setup.clone());
        let (target, setup) = self.setup_for(&old.0).unwrap_or(old);
        self.start_setup(target, setup, debug, ctx);
    }

    /// Run a test from the gutter, or all tests in a class.
    pub fn run_test(&mut self, path: &Path, names: Vec<String>, ctx: &egui::Context) {
        self.start_run(&Target::Tests(in_file(path, names)), ctx);
    }

    /// Run only the tests that failed again, in the same tab.
    fn rerun_failed(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.runs.tabs.get(self.runs.active) else { return };
        if let (Some(tests), Target::Tests(which)) = (&tab.tests, &tab.target) {
            let (target, what) = (tab.target.clone(), What::Tests(which.clone(), tests.failed()));
            let setup = Setup { what, ..tab.setup.clone() };
            self.start_setup(target, setup, false, ctx);
        }
    }

    /// Go to a test, also when it moved since it ran.
    fn open_test(&mut self, open: &Open) {
        let doc = self.tabs.iter().find(|t| t.path() == Some(&open.path));
        let line = open.find(doc.map(|d| d.buffer.rope().clone()));
        self.jump(&open.path, line, 0);
    }

    /// Keep the runs in step, also when they aren't on screen.
    pub fn tick_runs(&mut self, ctx: &egui::Context) {
        for (debug, tool) in [(false, Tool::Run), (true, Tool::Debug)] {
            for (target, setup) in self.window_of(debug).tick(ctx) {
                let scope = self.run_scope(&setup, debug);
                let runs = self.window_of(debug);
                let active = runs.active;
                runs.start(target, setup, scope, ctx);
                runs.active = active;
            }
            if !self.tools.is_open(tool) || self.at_welcome() {
                self.window_of(debug).hide();
            }
        }
    }

    /// What is in the Run window, or the Debug window.
    pub fn run_body(&mut self, ui: &mut Ui, debug: bool) {
        let (p, radius, blocked) = (self.palette, self.radii().small, self.dialog_open());
        let root = self.root.clone();
        match self.window_of(debug).show(ui, &p, radius, &root, blocked) {
            Some(Go::Place(path, line, col)) => self.jump(&path, line, col),
            Some(Go::Rerun) => self.rerun(debug, ui.ctx()),
            Some(Go::Stop) => self.window_of(debug).stop(),
            Some(Go::Step(step)) => self.step(step),
            Some(Go::Hold) => self.debugs.hold(),
            Some(Go::Call(call)) => self.show_call(call),
            Some(Go::Install) => {
                self.debugs.install = true;
                self.rerun(true, ui.ctx());
                // Only this once.
                self.debugs.install = false;
            }
            Some(Go::Test(open)) => self.open_test(&open),
            Some(Go::Failed) => self.rerun_failed(ui.ctx()),
            Some(Go::Editor) => {
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    doc.focus = true;
                }
            }
            None => {}
        }
    }

    fn pick_run(&mut self, target: Target) {
        self.setups.picked = target;
        self.setups_saved();
    }

    fn setups_saved(&mut self) {
        if let Err(e) = self.setups.save() {
            self.error = Some(format!("Couldn't save the run setups: {e}"));
        }
    }

    /// Show the dialog. A new setup starts with what is picked now.
    pub fn edit_setups(&mut self) {
        let picked = match &self.setups.picked {
            Target::Setup(_) => &Target::Current,
            other => other,
        };
        let mut first = self
            .setup_for(picked)
            .ok()
            .map(|s| s.1)
            .filter(|s| !matches!(s.what, What::Tests(..)))
            .unwrap_or_else(|| Setup::new("New setup", What::Command(String::new())));
        if let What::File(file) = &mut first.what
            && let Ok(short) = Path::new(file).strip_prefix(&self.root)
        {
            *file = short.display().to_string();
        }
        self.setup_editor = Some(Editor::new(&self.setups, first, launch::packages(&self.root)));
    }

    pub fn setups_dialog(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.setup_editor else { return };
        match editor.show(ctx, &self.palette, self.look.corners) {
            Some(Done::Browse(file)) => self.pick = Some(if file { Pick::RunFile } else { Pick::RunFolder }),
            Some(Done::Cancel) => self.setup_editor = None,
            Some(Done::Save) => {
                if let Some(editor) = self.setup_editor.take() {
                    let renamed = editor.apply(&mut self.setups);
                    self.runs.rename(&renamed);
                    self.debugs.rename(&renamed);
                    self.setups_saved();
                }
            }
            None => return,
        }
        ctx.request_repaint();
    }

    /// Stop, Debug, Run and the list of what to run, from right to left.
    pub fn run_widgets(&mut self, ui: &mut Ui) {
        let (p, r) = (self.palette, self.pill());
        let list = |runs: &Runs, debug| runs.running().into_iter().map(move |i| (debug, i)).collect::<Vec<_>>();
        let running = [list(&self.runs, false), list(&self.debugs, true)].concat();
        let tone = if running.is_empty() { Tone::Disabled } else { Tone::Colored(p.error) };
        let stop = icons::icon_button(ui, &p, r, 30.0, Icon::Stop, &commands::tip("Stop", Command::Stop), tone);
        if running.len() > 1 {
            Popup::menu(&stop).align(egui::RectAlign::BOTTOM_END).show(|ui| self.stop_menu(ui, &running));
        } else if stop.clicked() {
            self.stop_run();
        }
        let picked = self.setups.picked.clone();
        let found = self.setup_for(&picked);
        let can = found.as_ref().is_ok_and(|f| launch::can_debug(&f.1));
        let tip = commands::tip("Debug", Command::StartDebug);
        let tip = if can { tip } else { format!("{tip}. {ONLY_PYTHON}") };
        let tone = if can { Tone::Colored(p.ok) } else { Tone::Disabled };
        if icons::icon_button(ui, &p, r, 30.0, Icon::Bug, &tip, tone).clicked() {
            self.start_debug(&picked, ui.ctx());
        }

        let name = match (&found, &picked) {
            (Ok((_, setup)), _) => setup.name.clone(),
            (_, Target::Setup(name)) => name.clone(),
            _ => "the current file".to_owned(),
        };
        let runs = found.as_ref().is_ok_and(|f| self.runs.is_running(&f.0));
        let (icon, verb) = if runs { (Icon::Rerun, "Run again:") } else { (Icon::Play, "Run") };
        let tip = commands::tip(&format!("{verb} {name}"), Command::Start);
        let tone = if found.is_ok() { Tone::Colored(p.ok) } else { Tone::Normal };
        if icons::icon_button(ui, &p, r, 30.0, icon, &tip, tone).clicked() {
            self.start_run(&picked, ui.ctx());
        }

        let mut parts = Vec::new();
        match &found {
            Ok((Target::File(path), _)) => parts.push(Part::File(path.clone())),
            Ok((_, setup)) => match &setup.what {
                What::File(file) => parts.push(Part::File(file.into())),
                What::Script { .. } => parts.push(Part::Icon(Icon::FileBraces, 15.0, p.syntax.string)),
                What::Command(_) => parts.push(Part::Icon(Icon::Term, 15.0, p.muted)),
                What::Tests(tests, _) if !tests.file.is_empty() => parts.push(Part::File((&tests.file).into())),
                What::Tests(..) => parts.push(Part::Icon(Icon::Check, 15.0, p.ok)),
            },
            Err(_) => {}
        }
        let label = if picked == Target::Current {
            "Current File".to_owned()
        } else {
            shorten(&name, 24)
        };
        parts.push(Part::Text(label, icons::ui_font(13.0), p.text));
        parts.push(Part::Icon(Icon::ChevD, 14.0, p.faint));
        let style = ChipStyle {
            fill: Some(p.panel),
            stroke: Some(p.line_soft),
            ..self.widget_style(28.0)
        };
        let chip = icons::chip(ui, &p, &style, &format!("What to run: {name}"), parts).on_hover_text("What to run");
        if chip.clicked() {
            self.runs.packages = launch::packages(&self.root);
            let project = self.index.project();
            self.runs.suites = launch::suites(project.files.iter().map(|f| f.0.as_path()), &self.root);
        }
        Popup::menu(&chip).align(egui::RectAlign::BOTTOM_END).show(|ui| self.run_menu(ui));
    }

    /// What runs, with whether that is in the Debug window.
    fn stop_menu(&mut self, ui: &mut Ui, running: &[(bool, usize)]) {
        ui.set_width(200.0);
        let button = |label: &str| egui::Button::new(label.to_owned()).truncate().min_size(vec2(200.0, 28.0));
        for (debug, i) in running {
            let Some(tab) = self.window_of(*debug).tabs.get_mut(*i) else { continue };
            let how = if *debug { " (debugging)" } else { "" };
            if ui.add(button(&format!("Stop {}{how}", tab.setup.name))).clicked() {
                tab.again = false;
                tab.stop();
            }
        }
        ui.separator();
        if ui.add(button("Stop all")).clicked() {
            for tab in self.runs.tabs.iter_mut().chain(&mut self.debugs.tabs) {
                tab.again = false;
                tab.stop();
            }
        }
    }

    /// The list of what to run. A click picks, and the button at the right runs it too.
    fn run_menu(&mut self, ui: &mut Ui) {
        ui.set_width(MENU_W);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut rows = vec![(None, Target::Current)];
        rows.extend(self.runs.suites.iter().map(|s| (None, Target::Tests(s.clone()))));
        let own = self.setups.all.iter().map(|s| Target::Setup(s.name.clone()));
        rows.extend(own.enumerate().map(|(i, t)| ((i == 0).then(|| "Run setups".to_owned()), t)));
        for package in &self.runs.packages {
            for (i, script) in package.scripts.iter().enumerate() {
                let target = Target::Script {
                    folder: package.folder.clone(),
                    name: script.clone(),
                };
                rows.push(((i == 0).then(|| package.title()), target));
            }
        }
        let mut picked = None;
        let height = (ui.ctx().content_rect().height() - 200.0).clamp(150.0, 460.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            for (heading, target) in rows {
                if let Some(heading) = heading {
                    self.menu_heading(ui, &heading);
                }
                if let Some(run) = self.run_row(ui, &target) {
                    picked = Some((target, run));
                }
            }
        });
        self.menu_divider(ui);
        if self.menu_row(ui, None, "Edit run setups…", false, |_, _, _| {}) {
            self.edit_setups();
            ui.close();
        }
        if let Some((target, run)) = picked {
            self.pick_run(target.clone());
            if run {
                self.start_run(&target, ui.ctx());
            }
            ui.close();
        }
    }

    /// One thing to run. Returns whether to run it when it was clicked.
    fn run_row(&self, ui: &mut Ui, target: &Target) -> Option<bool> {
        let (p, radius) = (self.palette, self.radii().control);
        let found = self.setup_for(target);
        let (name, hint) = match (target, &found) {
            (Target::Current, Ok((_, setup))) => ("Current File", setup.name.as_str()),
            (Target::Current, Err(_)) => ("Current File", ""),
            (_, Ok((_, setup))) => (setup.name.as_str(), ""),
            (_, Err(_)) => return None,
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
        let on = self.setups.picked == *target;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let play = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), vec2(26.0, 26.0));
        let go = ui.interact(play, resp.id.with("run"), Sense::click()).on_hover_text(format!("Run {name}"));
        if on || resp.hovered() || go.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, radius, if on { p.select } else { p.hover });
        }
        let y = rect.center().y;
        match &found {
            Ok((_, setup)) => setups::badge(ui, &p, &setup.what, pos2(rect.left() + 17.0, y)),
            Err(_) => icons::paint(ui, Icon::File, pos2(rect.left() + 17.0, y), 15.0, p.faint),
        }
        let text = icons::short(ui, name, icons::ui_font(13.0), p.text, rect.width() - 72.0);
        let end = rect.left() + 34.0 + text.size().x;
        ui.painter().galley(pos2(rect.left() + 34.0, y - text.size().y / 2.0), text, p.text);
        let quiet = if on { p.text } else { p.muted };
        let hint = icons::short(ui, hint, icons::ui_font(12.0), quiet, (play.left() - end - 12.0).max(0.0));
        ui.painter().galley(pos2(end + 8.0, y - hint.size().y / 2.0), hint, quiet);
        if go.hovered() {
            ui.painter().rect_filled(play, radius, p.raised);
        }
        if found.is_ok() {
            icons::paint(ui, Icon::Play, play.center(), 14.0, if on && !go.hovered() { p.text } else { p.ok });
        }
        (resp.clicked() || go.clicked()).then(|| go.clicked())
    }
}

/// The tests in a file, or the one with these names.
fn in_file(path: &Path, names: Vec<String>) -> Tests {
    Tests {
        file: path.display().to_string(),
        names,
        ..Tests::default()
    }
}

impl Package {
    /// For above its scripts.
    pub fn title(&self) -> String {
        Path::new(&self.folder).join("package.json").display().to_string()
    }
}

pub fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    text.chars().take(most - 1).chain(['…']).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_says_how_it_ended() {
        let end = |code, stopped, ms| ending(code, stopped, Duration::from_millis(ms));
        assert_eq!(end(0, false, 1240), "\x1b[32mFinished after 1.2 s\x1b[0m");
        assert_eq!(end(1, false, 61_000), "\x1b[31mFailed with exit code 1 after 1 min 1 s\x1b[0m");
        assert!(end(0xC000_0005, false, 0).contains("0xC0000005"));
        assert_eq!(end(1, true, 500), "Stopped after 0.5 s");
    }

    /// Wait until the first tab is done.
    fn finish(runs: &mut Runs) -> Vec<(Target, Setup)> {
        let start = Instant::now();
        loop {
            let again = runs.tick(&egui::Context::default());
            if runs.tabs.iter().all(|t| !t.is_running()) {
                return again;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn scope() -> Scope {
        Scope {
            root: std::env::temp_dir(),
            python: None,
            debug: None,
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_run_has_its_own_tab_and_starts_again_in_it() {
        let ctx = egui::Context::default();
        let mut runs = Runs::default();
        let target = Target::Setup("wait".into());
        let wait = Setup::new("wait", What::Command("ping -n 60 127.0.0.1".into()));
        runs.start(target.clone(), wait, scope(), &ctx);
        let start = Instant::now();
        while !matches!(&runs.tabs[0].state, State::There(t, _) if t.has("127.0.0.1:")) {
            runs.tick(&ctx);
            assert!(start.elapsed() < Duration::from_secs(30), "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(runs.is_running(&target));
        assert!(runs.would_end().eq(["wait"]));
        // Closing it asks first.
        runs.close_active();
        assert_eq!(runs.asking(), Some("wait"));
        runs.answer(false);
        assert_eq!((runs.asking(), runs.tabs.len()), (None, 1));
        // The setup was changed in the meantime.
        let short = Setup::new("wait", What::Command("cmd /c exit 4".into()));
        runs.start(target.clone(), short, scope(), &ctx);
        let again = finish(&mut runs);
        assert_eq!(again.len(), 1);
        assert_eq!(runs.tabs[0].worked, Some(true), "stopped by the user");
        for (target, setup) in again {
            runs.start(target, setup, scope(), &ctx);
        }
        assert!(finish(&mut runs).is_empty());
        assert_eq!((runs.tabs.len(), runs.tabs[0].worked), (1, Some(false)));
        assert_eq!(runs.would_end().count(), 0);
        // Now that it has ended, closing doesn't ask.
        runs.close_active();
        assert!(runs.asking().is_none() && runs.tabs.is_empty());
        let wait = Setup::new("wait", What::Command("ping -n 60 127.0.0.1".into()));
        runs.start(target, wait, scope(), &ctx);
        runs.close_active();
        runs.answer(true);
        assert!(runs.tabs.is_empty());
    }

    #[test]
    fn old_runs_make_room_for_new_ones() {
        let ctx = egui::Context::default();
        let mut runs = Runs::default();
        for i in 0..MAX_TABS + 2 {
            let name = format!("no-such-program-{i}");
            runs.start(Target::Setup(name.clone()), Setup::new(&name, What::Command(name.clone())), scope(), &ctx);
            finish(&mut runs);
        }
        assert_eq!((runs.tabs.len(), runs.active), (MAX_TABS, MAX_TABS - 1));
        assert_eq!(runs.tabs[0].setup.name, "no-such-program-2");
    }
}
