//! A terminal: runs a shell or one program in the background and keeps what it shows. `keys.rs` says what keys and the
//! mouse send to it, and `programs.rs` what runs in it.

mod keys;
mod programs;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line as Row, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode, viewport_to_point};
use alacritty_terminal::vte::ansi::{self, CursorShape, NamedColor};
use codecraft_text::background;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};

pub use keys::{Action, Button, Key, Mods};
pub use programs::READY;

/// Lines kept after they scroll out of sight.
const HISTORY: usize = 5000;
/// A shell that fails this soon never worked, and its tab says so instead of closing.
const TOO_SOON: Duration = Duration::from_secs(3);
/// Programs that were stopped leave the screen the way they used it.
const RESET: &str = "\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?2004l\x1b[?25l\x1b[r\x1b[0m";

/// How to start a shell, or one program.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub folder: PathBuf,
    /// Variables to set.
    pub set: Vec<(String, OsString)>,
    /// Folders to look for programs in before all others.
    pub path: Vec<PathBuf>,
    /// For one program instead of a shell: a line to show above its output. The console closes when the
    /// program ends, and stopping it ends everything it started.
    pub once: Option<String>,
}

impl Launch {
    fn command(&self) -> CommandBuilder {
        let mut command = CommandBuilder::new(&self.program);
        command.args(&self.args);
        command.cwd(&self.folder);
        // Those are for this window, or from an environment that was active where the app was started.
        let ours = std::env::vars_os().map(|v| v.0).filter(|k| k.to_string_lossy().starts_with("CODECRAFT_"));
        for name in ours.chain(["VIRTUAL_ENV".into(), "VIRTUAL_ENV_PROMPT".into()]) {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "CodeCraft");
        for (name, value) in &self.set {
            command.env(name, value);
        }
        if !self.path.is_empty() {
            let old = command.get_env("PATH").map(OsString::from).unwrap_or_default();
            let all = self.path.iter().cloned().chain(std::env::split_paths(&old));
            if let Ok(path) = std::env::join_paths(all) {
                command.env("PATH", path);
            }
        }
        command
    }
}

/// How many characters fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: usize,
    pub rows: usize,
}

impl Size {
    fn pty(self) -> PtySize {
        PtySize {
            rows: self.rows as u16,
            cols: self.columns as u16,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    /// The normal text colour, and the normal background.
    Text,
    Back,
    /// One of the 256 colours. The first 16 are up to the theme.
    Index(u8),
    Rgb(u8, u8, u8),
}

impl Color {
    fn from(color: ansi::Color) -> Color {
        match color {
            ansi::Color::Named(NamedColor::Background) => Color::Back,
            ansi::Color::Named(name) if (name as usize) < 16 => Color::Index(name as u8),
            ansi::Color::Named(_) => Color::Text,
            ansi::Color::Indexed(i) => Color::Index(i),
            ansi::Color::Spec(c) => Color::Rgb(c.r, c.g, c.b),
        }
    }
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub text: Color,
    pub back: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub selected: bool,
}

impl Style {
    fn of(cell: &Cell, selected: bool) -> Style {
        let has = |flags| cell.flags.intersects(flags);
        let (mut text, mut back) = (Color::from(cell.fg), Color::from(cell.bg));
        // Bold text in one of the first colours is bright, as everywhere.
        if let (Color::Index(i @ 0..8), true) = (text, has(Flags::BOLD)) {
            text = Color::Index(i + 8);
        }
        if has(Flags::INVERSE) {
            std::mem::swap(&mut text, &mut back);
        }
        Style {
            text,
            back,
            bold: has(Flags::BOLD),
            dim: has(Flags::DIM),
            italic: has(Flags::ITALIC),
            underline: has(Flags::ALL_UNDERLINES),
            strike: has(Flags::STRIKEOUT),
            selected,
        }
    }
}

/// Text in one style. Anything but plain letters is a run of its own, as it may be wider or narrower
/// than its place.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub row: usize,
    pub column: usize,
    pub width: usize,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Block,
    Bar,
    Line,
}

/// What is on screen.
pub struct Screen {
    pub runs: Vec<Run>,
    /// The row and column of the cursor, how wide the character there is, and the cursor's shape.
    pub cursor: Option<(usize, usize, usize, Shape)>,
    /// How many lines are above it, and how far it is scrolled back into those.
    pub history: usize,
    pub back: usize,
}

/// A line as the program wrote it, which can take up several rows. `cells` has the row and column of each
/// character. Rows above the screen are below zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub text: String,
    pub cells: Vec<(i32, usize)>,
}

/// What a press with the mouse selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Letters,
    Word,
    Line,
}

/// A place on screen. `right` is the right half of the character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub row: usize,
    pub column: usize,
    pub right: bool,
}

/// Answers questions of the programs in a terminal, such as where the cursor is.
#[derive(Clone)]
struct Listener(mpsc::Sender<Vec<u8>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let _ = self.0.send(text.into_bytes());
        }
    }
}

type Emulator = Arc<FairMutex<Term<Listener>>>;
/// Gone once the terminal closes.
type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;
type Parser = ansi::Processor<ansi::StdSyncHandler>;

pub struct Terminal {
    term: Emulator,
    size: Size,
    input: mpsc::Sender<Vec<u8>>,
    master: Master,
    /// `None` when there is only text to read.
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    /// The program, when everything it started ends with it.
    tree: Option<u32>,
    /// The program, when it is a shell.
    shell: Option<u32>,
    prompt: Arc<programs::Prompt>,
    ended: Arc<Mutex<Option<Ended>>>,
}

/// How a shell or program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The user left it, or it stopped after a while.
    Done,
    /// It never got going. This is its exit code.
    Failed(u32),
    /// One program ended with this exit code, and all it said is there.
    Exit(u32),
}

impl Terminal {
    /// Start a shell or program. This takes a moment. `wake` is called from another thread when there is something
    /// new to show.
    pub fn start(launch: &Launch, size: Size, wake: impl Fn() + Send + Sync + 'static) -> Result<Terminal, String> {
        let wake = Arc::new(wake);
        let why = |e: &dyn std::fmt::Display| e.to_string();
        let pty = portable_pty::native_pty_system().openpty(size.pty()).map_err(|e| why(&e))?;
        let mut reader = pty.master.try_clone_reader().map_err(|e| why(&e))?;
        let mut writer = pty.master.take_writer().map_err(|e| why(&e))?;
        let (input, typed) = mpsc::channel::<Vec<u8>>();
        // A program that doesn't read what is typed must not hold up the window.
        background::run(move || {
            for bytes in typed {
                if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        });
        let config = Config {
            scrolling_history: HISTORY,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, Listener(input.clone()))));
        if let Some(heading) = &launch.once {
            Parser::new().advance(&mut *term.lock(), format!("{heading}\r\n").as_bytes());
        }
        // Windows asks where the cursor is before it starts anything, so this has to run by then.
        let (shown, tell) = (term.clone(), wake.clone());
        let prompt = Arc::new(programs::Prompt::default());
        let at_prompt = prompt.clone();
        let (output, all_shown) = mpsc::channel::<()>();
        background::run(move || {
            // Dropped with the rest at the end.
            let _output = output;
            let mut parser = Parser::new();
            let mut finder = programs::Finder::default();
            let mut buffer = vec![0; 1 << 16];
            while let Ok(n @ 1..) = reader.read(&mut buffer) {
                parser.advance(&mut *shown.lock(), &buffer[..n]);
                if finder.finds(&buffer[..n]) {
                    at_prompt.shown();
                }
                tell();
            }
            // A program can end while it still holds back what it draws.
            parser.stop_sync(&mut *shown.lock());
        });
        let mut child = pty.slave.spawn_command(launch.command()).map_err(|e| why(&e))?;
        drop(pty.slave);
        let killer = child.clone_killer();
        let once = launch.once.is_some();
        let (tree, shell) = (child.process_id().filter(|_| once), child.process_id().filter(|_| !once));
        let ended = Arc::new(Mutex::new(None));
        let master: Master = Arc::new(Mutex::new(Some(pty.master)));
        let (end, started, open) = (ended.clone(), Instant::now(), master.clone());
        background::run(move || {
            let code = child.wait().map_or(0, |s| s.exit_code());
            let how = if once {
                // This also ends what the program left behind in its console.
                drop(take(&open));
                let _ = all_shown.recv();
                Ended::Exit(code)
            } else if code != 0 && started.elapsed() < TOO_SOON {
                Ended::Failed(code)
            } else {
                Ended::Done
            };
            if let Ok(mut end) = end.lock() {
                *end = Some(how);
            }
            wake();
        });
        Ok(Terminal {
            term,
            size,
            input,
            master,
            killer: Some(killer),
            tree,
            shell,
            prompt,
            ended,
        })
    }

    /// Text to read, with nothing that runs. It starts at the top.
    pub fn reading(text: &str, size: Size) -> Terminal {
        let (input, _) = mpsc::channel();
        let config = Config {
            scrolling_history: HISTORY,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let mut term = Term::new(config, &size, Listener(input.clone()));
        let text = text.lines().collect::<Vec<_>>().join("\r\n");
        let mut parser = Parser::new();
        parser.advance(&mut term, text.as_bytes());
        parser.stop_sync(&mut term);
        parser.advance(&mut term, RESET.as_bytes());
        term.scroll_display(Scroll::Top);
        Terminal {
            term: Arc::new(FairMutex::new(term)),
            size,
            input,
            master: Master::default(),
            killer: None,
            tree: None,
            shell: None,
            prompt: Arc::default(),
            ended: Arc::new(Mutex::new(Some(Ended::Exit(0)))),
        }
    }

    pub fn ended(&self) -> Option<Ended> {
        self.ended.lock().map_or(Some(Ended::Done), |e| *e)
    }

    /// What still runs in a shell and would end with it, or `None` when it waits for a command. This takes a few
    /// milliseconds.
    pub fn running(&self) -> Option<String> {
        let shell = self.shell.filter(|_| self.ended().is_none())?;
        let busy = self.prompt.is_busy() || self.full_screen();
        programs::in_shell(shell).or_else(|| busy.then(|| "A command".to_owned()))
    }

    pub fn resize(&mut self, size: Size) {
        if size == self.size {
            return;
        }
        self.size = size;
        // Nothing may be shown in between, as it would be for the other size.
        let mut term = self.term.lock();
        match self.master.lock().as_deref() {
            Ok(Some(master)) => {
                resize(&mut term, size);
                let _ = master.resize(size.pty());
            }
            _ => term.resize(size),
        }
    }

    /// End the program, and everything it started when it isn't a shell. The result is for waiting until that
    /// is done.
    pub fn kill(&mut self) -> Option<Child> {
        if self.ended().is_some() {
            return None;
        }
        let child = self.tree.and_then(end_tree);
        if let Some(killer) = self.killer.as_mut().filter(|_| child.is_none()) {
            let _ = killer.kill();
        }
        child
    }

    /// Write a line below all the program showed. Only for one that has ended.
    pub fn note(&self, text: &str) {
        let mut term = self.term.lock();
        let mut parser = Parser::new();
        parser.advance(&mut *term, RESET.as_bytes());
        let rows = lines(&term, 0, term.screen_lines() as i32 - 1);
        let last = rows.iter().rev().find(|l| !l.text.is_empty()).and_then(|l| l.cells.last());
        let row = last.map_or(1, |c| c.0 + 1);
        parser.advance(&mut *term, format!("\x1b[{row};1H\r\n\r\n{text}").as_bytes());
    }

    /// Whether `text` is anywhere in what it showed.
    pub fn has(&self, text: &str) -> bool {
        let term = self.term.lock();
        let all = lines(&term, term.topmost_line().0, term.bottommost_line().0);
        all.iter().any(|l| l.text.contains(text))
    }

    /// What is on screen, and the lines it is from.
    pub fn screen_and_lines(&self) -> (Screen, Vec<Line>) {
        let term = self.term.lock();
        let back = term.grid().display_offset() as i32;
        let mut lines = lines(&term, -back, term.screen_lines() as i32 - 1 - back);
        for cell in lines.iter_mut().flat_map(|l| &mut l.cells) {
            cell.0 += back;
        }
        (screen(&term), lines)
    }

    fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.input.send(bytes);
        }
    }

    /// Typed input shows what it does, so it ends scrolling back and the selection.
    fn type_bytes(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let mut term = self.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        drop(term);
        self.prompt.typed(&bytes);
        self.send(bytes);
    }

    pub fn text(&self, text: &str) {
        self.type_bytes(text.as_bytes().to_vec());
    }

    pub fn key(&self, key: Key, mods: Mods) {
        let arrows = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        self.type_bytes(keys::key(key, mods, arrows));
    }

    pub fn paste(&self, text: &str) {
        let whole = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.type_bytes(keys::paste(text, whole));
    }

    /// Tell programs that want to know whether the terminal has the keyboard.
    pub fn focus(&self, on: bool) {
        if self.term.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
            self.send(if on { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
    }

    /// Whether the program in it wants the mouse for itself.
    pub fn wants_mouse(&self) -> bool {
        self.term.lock().mode().intersects(TermMode::MOUSE_MODE)
    }

    /// Whether a program fills the screen, such as an editor. There is nothing to scroll back to then.
    pub fn full_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// A button went down or up, or the mouse moved with it held.
    pub fn mouse(&self, button: Button, action: Action, at: Spot, mods: Mods) {
        let mode = *self.term.lock().mode();
        self.send(keys::mouse(button, action, at, mods, mode));
    }

    /// Turn the wheel by `lines`, up when positive.
    pub fn wheel(&self, lines: i32, at: Spot, mods: Mods) {
        let mode = *self.term.lock().mode();
        let times = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) && !mods.shift {
            let button = if lines > 0 { Button::WheelUp } else { Button::WheelDown };
            self.send(keys::mouse(button, Action::Press, at, mods, mode).repeat(times));
        } else if mode.contains(TermMode::ALT_SCREEN) {
            let key = if lines > 0 { Key::Up } else { Key::Down };
            self.send(keys::key(key, Mods::default(), mode.contains(TermMode::APP_CURSOR)).repeat(times));
        } else {
            self.scroll(lines);
        }
    }

    /// Scroll back by `lines`, or forward when negative.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Scroll so that this many lines are below the screen.
    pub fn scroll_to(&self, back: usize) {
        let mut term = self.term.lock();
        let now = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(back as i32 - now));
    }

    /// Start to select at `at`.
    pub fn select(&self, what: Select, at: Spot) {
        let kind = match what {
            Select::Letters => SelectionType::Simple,
            Select::Word => SelectionType::Semantic,
            Select::Line => SelectionType::Lines,
        };
        let mut term = self.term.lock();
        let (point, side) = place(&term, at);
        term.selection = Some(Selection::new(kind, point, side));
    }

    /// Select up to `at`.
    pub fn select_to(&self, at: Spot) {
        let mut term = self.term.lock();
        let (point, side) = place(&term, at);
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
    }

    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let (top, bottom) = (
            Point::new(term.topmost_line(), Column(0)),
            Point::new(term.bottommost_line(), term.last_column()),
        );
        let mut selection = Selection::new(SelectionType::Simple, top, Side::Left);
        selection.update(bottom, Side::Right);
        term.selection = Some(selection);
    }

    pub fn unselect(&self) {
        self.term.lock().selection = None;
    }

    /// The selected text, without the empty part of each line.
    pub fn selected(&self) -> Option<String> {
        let text = self.term.lock().selection_to_string()?;
        let text = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
        let text = text.trim_end_matches('\n');
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub fn screen(&self) -> Screen {
        screen(&self.term.lock())
    }
}

impl Drop for Terminal {
    /// Everything that runs in the terminal ends with it.
    fn drop(&mut self) {
        let child = self.kill();
        let master = self.master.clone();
        background::run(move || {
            if let Some(mut child) = child {
                let _ = child.wait();
            }
            // Windows may wait for the last output here.
            drop(take(&master));
        });
    }
}

fn take(master: &Master) -> Option<Box<dyn MasterPty + Send>> {
    master.lock().ok()?.take()
}

/// End a program with all the programs it started, and those they started. A browser that was opened on the
/// way stays, as what opened it is gone by then.
pub fn end_tree(program: u32) -> Option<Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        let mut command = std::process::Command::new(system.join("System32\\taskkill.exe"));
        command.args(["/T", "/F", "/PID", &program.to_string()]).creation_flags(CREATE_NO_WINDOW);
        let none = std::process::Stdio::null;
        command.stdin(none()).stdout(none()).stderr(none()).spawn().ok()
    }
    #[cfg(not(windows))]
    {
        // Closing the terminal tells all of them.
        let _ = program;
        None
    }
}

/// The lines in rows `from` to `to`, with the rest of those that start before or go on after them.
fn lines<T: EventListener>(term: &Term<T>, from: i32, to: i32) -> Vec<Line> {
    // Enough for a path in a narrow window.
    const MORE: i32 = 40;
    let grid = term.grid();
    let goes_on = |row: i32| grid[Row(row)][term.last_column()].flags.contains(Flags::WRAPLINE);
    let mut first = from;
    while first > term.topmost_line().0 && from - first < MORE && goes_on(first - 1) {
        first -= 1;
    }
    let mut all = Vec::new();
    let mut line = Line::default();
    for row in first..=term.bottommost_line().0.min(to + MORE) {
        for column in 0..term.columns() {
            let cell = &grid[Row(row)][Column(column)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            line.text.push(if cell.c.is_control() { ' ' } else { cell.c });
            line.cells.push((row, column));
        }
        if goes_on(row) {
            continue;
        }
        line.text.truncate(line.text.trim_end().len());
        line.cells.truncate(line.text.chars().count());
        all.push(std::mem::take(&mut line));
        if row >= to {
            break;
        }
    }
    if !line.text.is_empty() {
        all.push(line);
    }
    all
}

fn place(term: &Term<Listener>, at: Spot) -> (Point, Side) {
    let column = Column(at.column.min(term.columns() - 1));
    let row = at.row.min(term.screen_lines() - 1);
    let point = viewport_to_point(term.grid().display_offset(), Point::new(row, column));
    (point, if at.right { Side::Right } else { Side::Left })
}

/// Windows keeps the text at the top when there are more lines, and goes by where it thinks that is. The
/// emulator fills up with lines from before instead, so move those out again.
fn resize<T: EventListener>(term: &mut Term<T>, size: Size) {
    let (rows, history) = (term.screen_lines(), term.history_size());
    let (more, full) = (size.rows.saturating_sub(rows), term.mode().contains(TermMode::ALT_SCREEN));
    term.resize(size);
    let pulled = more.min(history);
    if cfg!(windows) && pulled > 0 && !full {
        let grid = term.grid_mut();
        grid.scroll_up(&(Row(0)..Row(size.rows as i32)), pulled);
        for cursor in [&mut grid.cursor, &mut grid.saved_cursor] {
            cursor.point.line = (cursor.point.line - pulled as i32).max(Row(0));
        }
    }
}

fn screen<T: EventListener>(term: &Term<T>) -> Screen {
    let content = term.renderable_content();
    let back = content.display_offset;
    let mut runs: Vec<Run> = Vec::new();
    for cell in content.display_iter {
        let flags = cell.flags;
        let row = (cell.point.line.0 + back as i32).max(0) as usize;
        let column = cell.point.column.0;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let selected = content.selection.is_some_and(|s| s.contains(cell.point));
        let style = Style::of(&cell, selected);
        let c = if flags.contains(Flags::HIDDEN) || cell.c.is_control() { ' ' } else { cell.c };
        if c == ' ' && style.back == Color::Back && !selected && !style.underline && !style.strike {
            // Within a run, so that one line isn't one run per word.
            if let Some(last) = runs
                .last_mut()
                .filter(|r| follows(r, row, column) && r.style.back == Color::Back && !r.style.selected)
                && !last.style.underline
                && !last.style.strike
                && last.text.is_ascii()
            {
                last.text.push(' ');
                last.width += 1;
            }
            continue;
        }
        if c.is_ascii()
            && let Some(last) = runs.last_mut().filter(|r| follows(r, row, column) && r.style == style && r.text.is_ascii())
        {
            last.text.push(c);
            last.width += 1;
            continue;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        let text = std::iter::once(c).chain(cell.zerowidth().into_iter().flatten().copied()).collect();
        runs.push(Run {
            row,
            column,
            width,
            text,
            style,
        });
    }
    let cursor = content.cursor;
    let row = cursor.point.line.0 + back as i32;
    let shape = match cursor.shape {
        CursorShape::Hidden => None,
        CursorShape::Beam => Some(Shape::Bar),
        CursorShape::Underline => Some(Shape::Line),
        CursorShape::Block | CursorShape::HollowBlock => Some(Shape::Block),
    };
    let wide = term.grid()[cursor.point].flags.contains(Flags::WIDE_CHAR);
    Screen {
        runs,
        cursor: shape
            .filter(|_| (0..term.screen_lines() as i32).contains(&row))
            .map(|s| (row as usize, cursor.point.column.0, if wide { 2 } else { 1 }, s)),
        history: term.history_size(),
        back,
    }
}

/// Whether a cell comes right after a run.
fn follows(run: &Run, row: usize, column: usize) -> bool {
    run.row == row && run.column + run.width == column
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;

    use super::*;

    fn shown(size: Size, text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &size, VoidListener);
        ansi::Processor::<ansi::StdSyncHandler>::new().advance(&mut term, text.as_bytes());
        term
    }

    fn rows(screen: &Screen) -> Vec<(usize, String)> {
        let row = |r: &Run| (r.row, r.text.trim_end().to_owned());
        screen.runs.iter().map(row).filter(|r| !r.1.is_empty()).collect()
    }

    #[test]
    fn text_is_cut_into_runs_by_style_and_width() {
        let term = shown(Size { columns: 20, rows: 3 }, "ab \x1b[31mred\x1b[0m\r\n日x\x1b[1;32m!");
        let runs = screen(&term).runs;
        let parts: Vec<_> = runs.iter().map(|r| (r.row, r.column, r.width, r.text.trim_end())).collect();
        assert_eq!(parts, [(0, 0, 3, "ab"), (0, 3, 17, "red"), (1, 0, 2, "日"), (1, 2, 1, "x"), (1, 3, 17, "!")]);
        assert_eq!(runs[1].style.text, Color::Index(1));
        // Bold makes it bright.
        assert_eq!(runs[4].style.text, Color::Index(10));
        assert_eq!(screen(&term).cursor, Some((1, 4, 1, Shape::Block)));
    }

    #[test]
    #[cfg(windows)]
    fn more_rows_leave_the_text_where_windows_thinks_it_is() {
        let mut term = shown(Size { columns: 10, rows: 3 }, "1\r\n2\r\n3\r\n4\r\n5");
        let before = rows(&screen(&term));
        assert_eq!(before[0], (0, "3".to_owned()));
        resize(&mut term, Size { columns: 10, rows: 6 });
        let after = screen(&term);
        assert_eq!((rows(&after), after.history), (before, 2));
        assert_eq!(after.cursor.map(|c| (c.0, c.1)), Some((2, 1)));
    }

    #[test]
    #[cfg(windows)]
    fn a_shell_runs_what_is_typed_and_ends() {
        let cmd = std::env::var_os("ComSpec").unwrap();
        let launch = Launch {
            program: cmd.into(),
            folder: std::env::temp_dir(),
            set: vec![("GREETING".to_owned(), "hello".into())],
            ..Launch::default()
        };
        let mut terminal = Terminal::start(&launch, Size { columns: 80, rows: 10 }, || ()).unwrap();
        let wait = |what: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !what() {
                assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let has = |t: &Terminal, text: &str| rows(&t.screen()).iter().any(|r| r.1 == text);
        terminal.text("echo %GREETING% you\r");
        wait(&|| has(&terminal, "hello you"));
        terminal.resize(Size { columns: 60, rows: 14 });
        terminal.text("echo %GREETING% again\r");
        wait(&|| has(&terminal, "hello again"));
        // The line after it may take a moment.
        wait(&|| {
            terminal.select_all();
            terminal.selected().unwrap().contains("\nhello again\n")
        });
        terminal.text("exit\r");
        wait(&|| terminal.ended() == Some(Ended::Done));
    }

    #[test]
    fn text_to_read_starts_at_the_top() {
        let terminal = Terminal::reading("one\ntwo\nthree\n\x1b[?1049h\x1b[?1000h", Size { columns: 10, rows: 2 });
        let shown = terminal.screen();
        assert_eq!(rows(&shown), [(0, "one".to_owned()), (1, "two".to_owned())]);
        assert_eq!((shown.cursor, terminal.wants_mouse(), terminal.ended()), (None, false, Some(Ended::Exit(0))));
    }

    #[test]
    fn lines_over_several_rows_are_one_again() {
        let term = shown(Size { columns: 4, rows: 3 }, "abcdefghij\r\n\r\n日x");
        let all = lines(&term, 0, 2);
        let texts: Vec<_> = all.iter().map(|l| l.text.as_str()).collect();
        // The first two rows are out of sight.
        assert_eq!(texts, ["abcdefghij", "", "日x"]);
        assert_eq!((all[0].cells[0], all[0].cells[9]), ((-2, 0), (0, 1)));
        assert_eq!(all[2].cells, [(2, 0), (2, 2)]);
    }

    #[cfg(windows)]
    fn once(args: &[&str], size: Size) -> Terminal {
        let launch = Launch {
            program: std::env::var_os("ComSpec").unwrap().into(),
            args: args.iter().map(Into::into).collect(),
            folder: std::env::temp_dir(),
            once: Some("what runs".to_owned()),
            ..Launch::default()
        };
        Terminal::start(&launch, size, || ()).unwrap()
    }

    #[cfg(windows)]
    fn end(terminal: &Terminal) -> Ended {
        let start = Instant::now();
        loop {
            match terminal.ended() {
                Some(how) => return how,
                None => std::thread::sleep(Duration::from_millis(20)),
            }
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
        }
    }

    #[test]
    #[cfg(windows)]
    fn one_program_shows_everything_until_it_ends() {
        let size = Size { columns: 30, rows: 5 };
        let terminal = once(
            &[
                "/d",
                "/c",
                "(for /L %i in (1,1,300) do @echo line %i of a text that is too wide for it) & exit 3",
            ],
            size,
        );
        assert_eq!(end(&terminal), Ended::Exit(3));
        terminal.note("the end");
        let term = terminal.term.lock();
        let all = lines(&term, term.topmost_line().0, term.bottommost_line().0);
        let texts: Vec<_> = all.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts[..2], ["what runs", "line 1 of a text that is too wide for it"]);
        assert_eq!(texts[texts.len() - 3..], ["line 300 of a text that is too wide for it", "", "the end"]);
        assert_eq!(texts.len(), 303);
    }

    #[test]
    #[cfg(windows)]
    fn stopping_a_program_ends_what_it_started() {
        // The inner one would go on for a minute.
        let mut terminal = once(&["/d", "/c", "cmd /d /c ping -n 60 127.0.0.1"], Size { columns: 80, rows: 10 });
        let start = Instant::now();
        while !terminal.has("127.0.0.1:") {
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid = terminal.tree.unwrap();
        // By name too: Windows soon uses the number of a program that ended for another one, and old programs
        // keep the number of what started them.
        let inner = |parent: u32, name: &str| {
            let query = format!("(Get-CimInstance Win32_Process -Filter \"ParentProcessId={parent} and Name='{name}'\").ProcessId");
            let out = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &query])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse::<u32>().ok()).next()
        };
        let cmd = inner(pid, "cmd.exe").unwrap();
        assert!(inner(cmd, "ping.exe").is_some());
        terminal.kill().unwrap().wait().unwrap();
        assert!(matches!(end(&terminal), Ended::Exit(_)));
        assert_eq!((inner(pid, "cmd.exe"), inner(cmd, "ping.exe")), (None, None));
    }
}
