//! The code editor: one open document and the view that edits it.
//! Keyboard, mouse and clipboard go through `codecraft_text`'s cursor and ops modules; this file
//! draws the text, gutter, selection and caret, and keeps per-line caches in step with edits.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use codecraft_lsp::{Problem, Severity, Span};
use codecraft_syntax::{self as syntax, Folds, Kind, Lang, Parsed, Structure, Symbol, Test};
use codecraft_text::{Buffer, DiskCheck, DiskVersion, EditKind, Selection, TextError, cursor, multi, ops};
use codecraft_theme::Palette;
use egui::text::{CCursor, LayoutJob};
use egui::{Color32, Event, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::colors;
use crate::commands::{self, Command, Edit};
use crate::complete::Complete;
use crate::diff::{self, Diff, Tint};
use crate::edits;
use crate::fonts;
use crate::git::{self, LineMark};
use crate::guides;
use crate::icons::{self, Icon};
use crate::launch;
use crate::media::Media;
use crate::problems;
use crate::session::Spot;
use crate::snippet::Snippet;
use crate::testing::How;
use crate::tips::Tips;

pub use crate::fonts::line_h;

// Gutter columns, left to right: line number, running tests (only in files with tests), breakpoint, fold, change bar.
const RUN_W: f32 = 18.0;
const MARK_W: f32 = 18.0;
const FOLD_W: f32 = 14.0;
const VC_W: f32 = 6.0;
const TEXT_PAD: f32 = 10.0;
/// Space kept on both sides of the caret while the view follows it sideways.
const CARET_ROOM: f32 = 40.0;
/// Space after the widest line. More than `CARET_ROOM`, or the view would jump back while typing at its end.
const END_ROOM: f32 = CARET_ROOM + 20.0;
const TAB_COLUMNS: usize = 4;
const BLINK: Duration = Duration::from_millis(530);
const BREAKPOINT: Color32 = Color32::from_rgb(0xE5, 0x58, 0x4A);
/// Change bars are recomputed this long after the last edit.
const MARKS_DELAY: Duration = Duration::from_millis(300);
/// Folds and the outline are recomputed this long after the last edit.
const STRUCTURE_DELAY: Duration = Duration::from_millis(150);
/// Files longer than this skip the live comparison with the last commit.
const MARKS_MAX_LINES: usize = 500_000;
/// Time the line lexer may take when a file opens, after an edit and per frame. The rest of the file
/// follows over the next frames.
const LEX_OPEN: Duration = Duration::from_millis(20);
const LEX_EDIT: Duration = Duration::from_millis(2);
const LEX_FRAME: Duration = Duration::from_millis(4);
/// Lines with more characters than this are drawn a piece at a time (see `LineView`); lines that are
/// not all ASCII only past the second number, since that squeezes wide characters.
const LONG_LINE: usize = 2_000;
const LONG_LINE_WIDE: usize = 20_000;
/// Longer lines (bytes) are taken to leave the lexer state as it was.
const LEX_MAX_LINE: usize = 20_000;
/// How many lines away a matching bracket is looked for, when the syntax tree can't tell. Colours
/// from a tree cost more per line.
const PAIR_LINES: usize = 5_000;
const PAIR_LINES_TREE: usize = 300;
/// Room left before a colour value for its colour box, and the box's side.
const SWATCH_SPACE: f32 = 16.0;
const SWATCH_BOX: f32 = 10.0;

/// The room for line numbers. They are as large as the code.
fn num_w() -> f32 {
    fonts::scaled(52.0).max(52.0)
}

fn gutter_w() -> f32 {
    num_w() + MARK_W + FOLD_W + VC_W
}

fn text_x() -> f32 {
    gutter_w() + TEXT_PAD
}

/// The open colour picker: which text it rewrites and the colour being picked.
struct Picker {
    /// Where the value starts (character index in the buffer) and the text last written there.
    start: usize,
    text: String,
    format: colors::Format,
    hsva: egui::ecolor::Hsva,
    /// Top-left of the picker window, under the colour box.
    anchor: egui::Pos2,
}

/// Something worked out on another thread once it is due.
pub struct Later<T> {
    due: Option<Instant>,
    rx: Option<mpsc::Receiver<(u64, T)>>,
}

impl<T: Send + 'static> Later<T> {
    pub fn at(due: Option<Instant>) -> Later<T> {
        Later { due, rx: None }
    }

    /// It is due or being worked on.
    pub fn is_busy(&self) -> bool {
        self.due.is_some() || self.rx.is_some()
    }

    /// Start the work `prepare` returns when it is due, and take a finished result. Results for
    /// another `revision` are dropped.
    pub fn tick<W: FnOnce() -> T + Send + 'static>(&mut self, ctx: &egui::Context, revision: u64, prepare: impl FnOnce() -> W) -> Option<T> {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return None,
                Ok((r, result)) if r == revision => {
                    self.rx = None;
                    if self.due.is_some() {
                        ctx.request_repaint();
                    }
                    return Some(result);
                }
                _ => self.rx = None,
            }
        }
        let wait = self.due?.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return None;
        }
        self.due = None;
        let (tx, rx) = mpsc::channel();
        let (work, ctx) = (prepare(), ctx.clone());
        codecraft_text::background::run(move || {
            let _ = tx.send((revision, work()));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
        None
    }
}

/// What belongs to one view of a split editor: the same file can be open in several.
struct Side {
    sel: Selection,
    more: Vec<Selection>,
    preferred: Vec<usize>,
    reveal: bool,
    jump: bool,
    focus: bool,
    had_focus: bool,
    scroll: Vec2,
    restore: bool,
    view: Vec2,
    picker: Option<Picker>,
}

pub struct Doc {
    pub name: String,
    pub buffer: Buffer,
    pub lang: Lang,
    /// The parsed file, for languages with a grammar.
    tree: Option<Parsed>,
    /// Colour runs of lines drawn since the last edit, for parsed files.
    runs: HashMap<usize, Runs>,
    /// The lexer state each line starts in, for files without a tree.
    states: Vec<syntax::State>,
    /// Lexer states from `stale` on may be out of date. Re-lexing can stop at the first line from
    /// `settled` on whose state turns out right.
    stale: usize,
    settled: usize,
    /// The outline.
    pub symbols: Vec<Symbol>,
    /// What can fold, and the first lines of what is folded.
    folds: Folds,
    folded: BTreeSet<usize>,
    /// The lines out of sight, as sorted ranges with at least one visible line between them.
    hidden: Vec<Range<usize>>,
    new_structure: Later<(Structure, Vec<Test>)>,
    /// The bracket at the caret and its partner, and the revision and caret they are for.
    pair: Option<[usize; 2]>,
    pair_for: Option<(u64, Selection, bool)>,
    marks: Vec<Option<LineMark>>,
    new_marks: Later<Vec<Option<LineMark>>>,
    /// The file at the last commit, for change bars.
    pub head: Option<Arc<Vec<String>>>,
    new_head: Later<Option<Vec<String>>>,
    pub breakpoints: BTreeSet<usize>,
    /// The user set or removed one.
    pub toggled: bool,
    /// The line where the program that is being debugged is paused.
    pub paused: Option<usize>,
    /// By its name, the file has tests. Then there is room to run them in the gutter.
    testing: bool,
    pub tests: Vec<Test>,
    /// How each of those went, and what that is from. `None` when it has to be looked up again.
    pub went: Vec<Option<How>>,
    pub went_for: Option<u64>,
    /// What is wrong, in order, and where that is by now.
    problems: Vec<(Range<usize>, Problem)>,
    /// The view the fields from `sel` to `picker` are for, and those of the other views the file was in.
    pub side: usize,
    away: Vec<(usize, Side)>,
    pub sel: Selection,
    /// More carets, oldest first. `sel` is the newest.
    pub more: Vec<Selection>,
    /// Where Tab goes next in what was completed, each place with its copies, and all of that.
    stops: Vec<Vec<Range<usize>>>,
    template: Range<usize>,
    /// "Select next occurrence" started from a bare caret, so it looks for whole words.
    word: bool,
    /// The columns vertical moves try to keep, for `sel` and then `more`.
    preferred: Vec<usize>,
    pub indent_label: String,
    indent_unit: String,
    /// Scroll the caret into view on the next frame.
    reveal: bool,
    /// When the caret is off screen, reveal it a third of the way down, so a jump shows what is around it.
    jump: bool,
    /// Take keyboard focus on the next frame.
    pub focus: bool,
    /// The editor had keyboard focus and nothing else took it since, so it gets it back when the
    /// window does (egui drops widget focus when the window loses it).
    had_focus: bool,
    blink_from: Instant,
    pub scroll: Vec2,
    /// Go back to `scroll` on the next frame.
    pub restore: bool,
    /// The mouse is or was just used in the text, which then stays under the pointer.
    by_mouse: bool,
    /// The widest line seen so far, and since which revision, so the scroll bar doesn't come and go.
    widest: (u64, f32),
    pub view: Vec2,
    picker: Option<Picker>,
    /// Another program changed the file while this tab had unsaved changes; the user has to choose.
    pub conflict: Option<DiskVersion>,
    /// Undo steps that are part of a change to several files.
    pub shared: Vec<u64>,
    /// The user wants to undo one of those, or redo it. The app does that in all the files.
    pub together: Option<bool>,
    /// The line with a quick fix for the problem at the caret.
    pub bulb: Option<usize>,
    /// A place in the text that a popup is at, and where that is on screen, as high as its line.
    pub anchor: Option<usize>,
    pub anchor_at: Option<Rect>,
    /// It shows next to how it was in the last commit, with these lines coloured.
    pub diff: Option<Box<Diff>>,
    pub tints: Vec<Tint>,
    /// The text can be selected and copied, not changed.
    pub read_only: bool,
    /// A picture or sound instead of text. The text is empty then, and is never saved.
    pub media: Option<Box<Media>>,
}

/// Colours for a line, by byte range.
type Runs = Vec<(Range<usize>, Kind)>;

/// The clipboard text the last whole-line copy put there, so pasting it inserts a line.
#[derive(Default)]
pub struct LineClip(pub Option<String>);

impl Doc {
    pub fn new(path: &Path, buffer: Buffer) -> Doc {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lang = Lang::from_path(path);
        let lines = buffer.len_lines();
        let tree = Parsed::new(lang, buffer.rope());
        // Plain text has nothing to carry from line to line.
        let lexed = tree.is_none() && lang != Lang::Plain;
        let first: Vec<String> = (0..lines.min(2000)).map_while(|i| buffer.line(i)).collect();
        let (indent_label, indent_unit) = detect_indent(&first);
        let mut doc = Doc {
            name,
            buffer,
            lang,
            tree,
            runs: HashMap::new(),
            states: if lexed { vec![syntax::State::Normal; lines] } else { Vec::new() },
            stale: 0,
            settled: lines,
            symbols: Vec::new(),
            folds: Folds::new(),
            folded: BTreeSet::new(),
            hidden: Vec::new(),
            new_structure: Later::at(Some(Instant::now())),
            pair: None,
            pair_for: None,
            marks: vec![None; lines],
            new_marks: Later::at(None),
            head: None,
            new_head: Later::at(Some(Instant::now())),
            breakpoints: BTreeSet::new(),
            toggled: false,
            paused: None,
            testing: launch::has_tests(path),
            tests: Vec::new(),
            went: Vec::new(),
            went_for: None,
            problems: Vec::new(),
            side: 0,
            away: Vec::new(),
            sel: Selection::caret(0),
            more: Vec::new(),
            stops: Vec::new(),
            template: 0..0,
            word: false,
            preferred: Vec::new(),
            indent_label,
            indent_unit,
            reveal: false,
            jump: false,
            focus: true,
            had_focus: false,
            blink_from: Instant::now(),
            scroll: Vec2::ZERO,
            restore: false,
            view: Vec2::ZERO,
            picker: None,
            conflict: None,
            shared: Vec::new(),
            together: None,
            bulb: None,
            anchor: None,
            anchor_at: None,
            by_mouse: false,
            widest: (0, 0.0),
            diff: None,
            tints: Vec::new(),
            read_only: false,
            media: None,
        };
        doc.lex(LEX_OPEN);
        doc
    }

    /// The file got another name or place. Text, undo, carets and breakpoints stay.
    pub fn renamed(&mut self, path: &Path) {
        self.buffer.set_path(path);
        self.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lang = Lang::from_path(path);
        if lang != self.lang {
            self.relearn(lang);
        }
        self.testing = launch::has_tests(path);
        self.tests.clear();
        self.went.clear();
        self.went_for = None;
        self.new_structure = Later::at(Some(Instant::now()));
        // The last commit has it under the old name.
        self.close_diff();
        self.head = None;
        self.new_head = Later::at(Some(Instant::now()));
        self.new_marks = Later::at(Some(Instant::now()));
        if self.media.is_some() {
            self.media = Some(Box::new(Media::new(path)));
        }
    }

    /// The language packs were read again, which may change what this file is.
    pub fn repack(&mut self) {
        let Some(lang) = self.path().map(Lang::from_path) else { return };
        if matches!(lang, Lang::Pack(_)) || matches!(self.lang, Lang::Pack(_)) {
            self.relearn(lang);
        }
    }

    /// Start over with the colours and folds of another language.
    fn relearn(&mut self, lang: Lang) {
        let lines = self.buffer.len_lines();
        self.lang = lang;
        self.tree = Parsed::new(lang, self.buffer.rope());
        let lexed = self.tree.is_none() && lang != Lang::Plain;
        self.states = if lexed { vec![syntax::State::Normal; lines] } else { Vec::new() };
        self.stale = 0;
        self.settled = lines;
        self.runs.clear();
        self.symbols.clear();
        self.folds.clear();
        self.folded.clear();
        self.hidden.clear();
        self.pair = None;
        self.pair_for = None;
        self.lex(LEX_OPEN);
    }

    pub fn toggle_breakpoint(&mut self, line: usize) {
        if self.read_only {
            return;
        }
        if !self.breakpoints.remove(&line) {
            self.breakpoints.insert(line);
        }
        self.toggled = true;
    }

    /// A tab for a picture or sound.
    pub fn media(path: &Path) -> Doc {
        // As if the file is gone, which keeps anything from saving or storing its text.
        let mut doc = Doc::new(path, Buffer::missing(path));
        doc.read_only = true;
        doc.media = Some(Box::new(Media::new(path)));
        doc
    }

    /// The file isn't there any more.
    pub fn is_missing(&self) -> bool {
        self.media.as_ref().map_or(self.buffer.is_missing(), |m| m.is_gone())
    }

    /// Pick up changes other programs made to the file: reload it, or with unsaved changes set
    /// `conflict` instead.
    pub fn check_disk(&mut self) -> Result<(), TextError> {
        self.conflict = None;
        if let (Some(media), Some(path)) = (&mut self.media, self.buffer.path()) {
            media.check_disk(path);
            return Ok(());
        }
        if let DiskCheck::Changed(version) = self.buffer.check_disk()? {
            if self.buffer.is_modified() && version.text() != self.buffer.text() {
                self.conflict = Some(version);
            } else {
                self.reload(version)?;
            }
        }
        Ok(())
    }

    /// Replace the text with the version on disk, as one undo step. The view stays where it is.
    pub fn reload(&mut self, version: DiskVersion) -> Result<(), TextError> {
        // The picker's place in the text may be gone.
        self.picker = None;
        self.more.clear();
        self.sel = self.buffer.reload(version, self.sel)?;
        self.preferred.clear();
        self.sync();
        Ok(())
    }

    /// Replace the whole text, as one undo step.
    pub fn set_text(&mut self, text: &str) -> Result<(), TextError> {
        self.picker = None;
        self.more.clear();
        self.sel = self.buffer.set_text(text, self.sel)?;
        self.after_move(false);
        self.sync();
        Ok(())
    }

    /// Change the text to `text` as one undo step, touching only what is different. Carets stay with their
    /// text.
    pub fn change_text(&mut self, text: &str) -> Result<(), TextError> {
        let old = self.buffer.rope().clone();
        let changes = edits::differences(&old.to_string(), text);
        if changes.is_empty() {
            return Ok(());
        }
        self.picker = None;
        self.stops.clear();
        let before = self.carets();
        self.buffer.seal();
        self.buffer.begin(&before);
        let mut result = Ok(());
        for (at, text) in changes.iter().rev() {
            let caret = Selection::caret(at.start);
            result = result.and_then(|()| self.buffer.replace(at.clone(), text, EditKind::Other, caret, caret));
        }
        let moved = |at: usize| edits::moved(&old, &changes, at);
        let mut sels: Vec<Selection> = before.iter().map(|s| Selection::new(moved(s.anchor), moved(s.head))).collect();
        multi::merge(&mut sels);
        self.set_carets(&sels);
        self.buffer.finish(&sels);
        self.buffer.seal();
        self.after_move(false);
        self.sync();
        result
    }

    /// How wide an indent is, and whether it is made of spaces.
    pub fn indent(&self) -> (usize, bool) {
        let tabs = self.indent_unit.contains('\t');
        (if tabs { TAB_COLUMNS } else { self.indent_unit.chars().count() }, !tabs)
    }

    /// Switch to the caret and scroll position of a view. One the file wasn't in yet starts where the
    /// current one is.
    pub fn enter(&mut self, side: usize) {
        if self.side == side {
            return;
        }
        let mut away = match self.away.iter().position(|a| a.0 == side) {
            Some(i) => self.away.swap_remove(i).1,
            None => Side {
                sel: self.sel,
                more: Vec::new(),
                preferred: Vec::new(),
                reveal: false,
                jump: false,
                focus: false,
                had_focus: false,
                scroll: self.scroll,
                restore: true,
                view: Vec2::ZERO,
                picker: None,
            },
        };
        use std::mem::swap;
        swap(&mut self.sel, &mut away.sel);
        swap(&mut self.more, &mut away.more);
        swap(&mut self.preferred, &mut away.preferred);
        swap(&mut self.reveal, &mut away.reveal);
        swap(&mut self.jump, &mut away.jump);
        swap(&mut self.focus, &mut away.focus);
        swap(&mut self.had_focus, &mut away.had_focus);
        swap(&mut self.scroll, &mut away.scroll);
        swap(&mut self.restore, &mut away.restore);
        swap(&mut self.view, &mut away.view);
        swap(&mut self.picker, &mut away.picker);
        self.away.push((self.side, away));
        self.side = side;
    }

    /// The editor is divided another way: its views are now the old ones in `kept`, in that order. That
    /// makes the scroll areas new ones, so go on where the old ones were.
    pub fn rearrange(&mut self, kept: &[usize]) {
        let place = |side: usize| kept.iter().position(|k| *k == side);
        if place(self.side).is_none()
            && let Some(side) = self.away.iter().map(|a| a.0).find(|s| place(*s).is_some())
        {
            self.enter(side);
        }
        if let Some(diff) = &mut self.diff {
            match place(diff.side) {
                Some(side) => diff.side = side,
                None => self.close_diff(),
            }
        }
        // In none of the views that stay: the caret is still the one to go on with.
        self.side = place(self.side).unwrap_or(0);
        self.restore = true;
        self.away.retain_mut(|(side, away)| {
            away.restore = true;
            place(*side).map(|new| *side = new).is_some()
        });
    }

    /// The carets and scroll positions to keep for next time, the current one first.
    pub fn spots(&self) -> Vec<Spot> {
        let spot = |view, sel: Selection, scroll: Vec2| Spot {
            view,
            anchor: cursor::line_col(&self.buffer, sel.anchor),
            head: cursor::line_col(&self.buffer, sel.head),
            // Folds don't come back, so go by lines.
            top: self.line_at((scroll.y / line_h()).round().max(0.0) as usize),
            left: scroll.x.round(),
        };
        let away = self.away.iter().map(|(side, a)| spot(*side, a.sel, a.scroll));
        std::iter::once(spot(self.side, self.sel, self.scroll)).chain(away).collect()
    }

    /// Go back to the places `spots` gave, in a file that was just opened.
    pub fn restore_spots(&mut self, spots: &[Spot]) {
        for spot in spots.iter().rev() {
            self.enter(spot.view);
            let at = |(line, col)| cursor::pos(&self.buffer, line, col);
            self.sel = Selection::new(at(spot.anchor), at(spot.head));
            let top = spot.top.min(self.buffer.len_lines().saturating_sub(1));
            self.scroll = vec2(spot.left, top as f32 * line_h());
            self.restore = true;
        }
        self.away.retain(|(side, _)| spots.iter().any(|s| s.view == *side));
        self.focus = false;
    }

    /// The code font changed, and lines were `old` high: keep the same lines in view.
    pub fn new_font(&mut self, old: f32) {
        let by = line_h() / old;
        self.scroll.y *= by;
        self.restore = true;
        for (_, away) in &mut self.away {
            away.scroll.y *= by;
            away.restore = true;
        }
        self.widest.1 = 0.0;
    }

    pub fn path(&self) -> Option<&Path> {
        self.buffer.path()
    }

    /// Take the file's committed lines and redo the change bars.
    pub fn set_head(&mut self, head: Option<Vec<String>>) {
        self.new_head = Later::at(None);
        if self.head.as_deref() != head.as_ref() {
            self.head = head.map(Arc::new);
            self.new_marks = Later::at(Some(Instant::now()));
        }
    }

    /// Whether `head` was looked up.
    pub fn head_known(&self) -> bool {
        !self.new_head.is_busy()
    }

    pub fn close_diff(&mut self) {
        self.diff = None;
        self.tints.clear();
    }

    /// Only here to show what was in a removed file. Saving it would make an empty one.
    pub fn is_gone(&self) -> bool {
        self.buffer.is_missing() && !self.buffer.is_modified() && self.buffer.len_chars() == 0
    }

    /// Go to the next or previous change since the last commit. `None` when there are none, and false when
    /// there are no more that way.
    pub fn step_change(&mut self, back: bool) -> Option<bool> {
        let starts = match &self.diff {
            Some(diff) => diff.starts(),
            None => {
                let first = |(i, m): &(usize, &Option<LineMark>)| m.is_some() && (*i == 0 || self.marks[i - 1].is_none());
                self.marks.iter().enumerate().filter(first).map(|m| m.0).collect()
            }
        };
        let last = self.buffer.len_lines().saturating_sub(1);
        let line = self.buffer.char_to_line(self.sel.head);
        let mut lines = starts.iter().map(|s| *s.min(&last));
        let next = if back { lines.rfind(|s| *s < line) } else { lines.find(|s| *s > line) };
        if let Some(next) = next {
            self.go_to(next, 0);
        }
        (!starts.is_empty()).then_some(next.is_some())
    }

    /// Carry on with whatever is worked out in the background or a bit per frame: the syntax tree,
    /// lexer states, folds and outline, and change bars.
    fn tick(&mut self, ctx: &egui::Context) {
        let revision = self.buffer.revision();
        if let Some(path) = self.buffer.path().map(Path::to_path_buf)
            && let Some(head) = self.new_head.tick(ctx, 0, || move || git::head_lines(&path))
        {
            self.set_head(head);
        }
        let marks = self.new_marks.tick(ctx, revision, || {
            let (head, rope) = (self.head.clone(), self.buffer.rope().clone());
            move || match head {
                Some(head) if rope.len_lines() <= MARKS_MAX_LINES => git::line_marks(&head, &all_lines(&rope)),
                _ => vec![None; rope.len_lines()],
            }
        });
        if let Some(marks) = marks {
            self.marks = marks;
        }
        if let Some(tree) = &mut self.tree {
            if tree.poll(self.buffer.rope()) {
                self.runs.clear();
                self.pair_for = None;
            }
            if !tree.is_current() {
                ctx.request_repaint_after(Duration::from_millis(8));
                return;
            }
        }
        if self.stale < self.states.len() {
            self.lex(LEX_FRAME);
            self.pair_for = None;
            ctx.request_repaint();
        }
        let structure = self.new_structure.tick(ctx, revision, || {
            let (tree, text, lang) = (self.tree.as_ref().map(Parsed::snapshot), self.buffer.rope().clone(), self.lang);
            let testing = self.testing;
            move || {
                let tests = tree.as_ref().filter(|_| testing).map(|t| t.tests(&text));
                (structure(tree, &text, lang), tests.unwrap_or_default())
            }
        });
        if let Some((structure, tests)) = structure {
            self.set_structure(structure);
            self.tests = tests;
            self.went_for = None;
        }
    }

    /// Line and column (from 1) of the caret, counting a tab as four columns.
    pub fn caret_line_col(&self) -> (usize, usize) {
        let (line, col) = cursor::line_col(&self.buffer, self.sel.head);
        if self.is_long(line) {
            return (line + 1, col + 1);
        }
        let text = self.buffer.line(line).unwrap_or_default();
        (line + 1, display_col(&text, col) + 1)
    }

    /// The room in the gutter for running tests.
    fn run_w(&self) -> f32 {
        if self.testing && !self.read_only { RUN_W } else { 0.0 }
    }

    /// Whether a line is drawn a piece at a time.
    fn is_long(&self, line: usize) -> bool {
        self.buffer.rope().get_line(line).is_some_and(|l| {
            let chars = l.len_chars();
            chars > LONG_LINE_WIDE || (chars > LONG_LINE && chars == l.len_bytes())
        })
    }

    /// Bring per-line caches (syntax states, change bars, breakpoints) in step with the buffer.
    fn sync(&mut self) {
        let edits = self.buffer.take_edits();
        let changes = self.buffer.take_changes();
        if changes.is_empty() {
            return;
        }
        self.move_problems(&edits);
        for edit in &edits {
            self.template = edit.moved(self.template.start, false)..edit.moved(self.template.end, true);
            for stop in self.stops.iter_mut().flatten() {
                *stop = edit.moved(stop.start, true)..edit.moved(stop.end, true);
            }
        }
        for (_, away) in &mut self.away {
            for edit in &edits {
                away.sel = edit.moved_selection(away.sel, false);
                for sel in &mut away.more {
                    *sel = edit.moved_selection(*sel, false);
                }
            }
            multi::merge(&mut away.more);
            away.preferred.clear();
        }
        if let Some(tree) = &mut self.tree {
            tree.edit(&edits, self.buffer.rope());
            self.runs.clear();
        }
        for c in &changes {
            self.breakpoints = self.breakpoints.iter().filter_map(|&b| moved(b, c)).collect();
            self.tests.retain_mut(|t| moved(t.line, c).map(|line| t.line = line).is_some());
            self.went_for = None;
            if c.added != c.removed {
                // Keeps folds in place until the next full pass.
                self.folded = self.folded.iter().filter_map(|&f| moved(f, c)).collect();
                let end = |e: usize| moved(e, c).unwrap_or(c.first + c.added - 1);
                self.folds = self.folds.iter().filter_map(|(&s, &e)| Some((moved(s, c)?, end(e)))).collect();
            }
            let end = (c.first + c.removed).min(self.marks.len());
            self.marks.splice(c.first.min(end)..end, std::iter::repeat_n(None, c.added));
        }
        self.marks.resize(self.buffer.len_lines(), None);
        self.new_marks.due = Some(Instant::now() + MARKS_DELAY);
        self.new_structure.due = Some(Instant::now() + STRUCTURE_DELAY);
        self.update_hidden();
        if !self.states.is_empty() {
            for c in &changes {
                self.states_changed(c);
            }
            self.lex(LEX_EDIT);
        }
    }

    /// Make room for changed lines in the lexer states and note that they are out of date.
    fn states_changed(&mut self, c: &codecraft_text::LineChange) {
        // An unfinished pass has to get past where it was before it may stop.
        self.settled = if self.stale < self.states.len() {
            self.settled.max(self.stale + 1)
        } else {
            0
        };
        let end = (c.first + c.removed).min(self.states.len());
        let first = c.first.min(end);
        self.states.splice(first..end, std::iter::repeat_n(syntax::State::Normal, c.added));
        self.settled = self.settled.max(c.first + c.removed) - c.removed + c.added;
        self.stale = self.stale.min(first);
    }

    /// Bring the lexer states up to date, for at most `limit`: from the first stale line until the
    /// state flowing out matches what is there.
    fn lex(&mut self, limit: Duration) {
        let lines = self.states.len();
        if self.stale >= lines {
            return;
        }
        let end = Instant::now() + limit;
        let after = |i: usize, state| match self.buffer.rope().get_line(i) {
            Some(l) if l.len_bytes() <= LEX_MAX_LINE => syntax::line(self.lang, &self.buffer.line(i).unwrap_or_default(), state).1,
            _ => state,
        };
        let mut state = match self.stale.checked_sub(1) {
            Some(prev) => after(prev, self.states[prev]),
            None => syntax::State::Normal,
        };
        for i in self.stale..lines {
            if i >= self.settled && self.states[i] == state {
                break;
            }
            self.states[i] = state;
            if i % 32 == 31 && Instant::now() >= end {
                self.stale = i + 1;
                return;
            }
            state = after(i, state);
        }
        self.stale = lines;
    }

    fn set_structure(&mut self, structure: Structure) {
        self.symbols = structure.symbols;
        self.folds = structure.folds;
        self.update_hidden();
    }

    fn update_hidden(&mut self) {
        self.folded.retain(|f| self.folds.contains_key(f));
        self.hidden.clear();
        let lines = self.buffer.len_lines();
        for start in &self.folded {
            let range = start + 1..(self.folds.get(start).map_or(0, |e| e + 1)).min(lines);
            match self.hidden.last_mut() {
                // Also joins a fold whose own header is hidden.
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ if range.is_empty() => {}
                _ => self.hidden.push(range),
            }
        }
    }

    /// Lines on show, and how lines map to the rows they are drawn on. A hidden line maps to the row
    /// of the line it is folded under.
    pub fn rows(&self) -> usize {
        self.buffer.len_lines() - self.hidden.iter().map(Range::len).sum::<usize>()
    }

    /// Rows with the empty ones at the end.
    pub fn rows_and_room(&self) -> usize {
        self.rows() + self.room_below()
    }

    /// Empty rows that keep the last line off the bottom edge: five, or fewer in a low view.
    fn room_below(&self) -> usize {
        ((self.view.y / line_h() / 3.0) as usize).min(5)
    }

    pub fn row_of(&self, line: usize) -> usize {
        let above = self.hidden.iter().take_while(|h| h.start <= line);
        above.fold(line, |row, h| row - h.len().min(line + 1 - h.start))
    }

    pub fn line_at(&self, row: usize) -> usize {
        let mut line = row;
        for h in &self.hidden {
            if line < h.start {
                break;
            }
            line += h.len();
        }
        line
    }

    /// Fold or unfold the region starting on `line`. Returns false when nothing starts there.
    fn toggle_fold(&mut self, line: usize) -> bool {
        if !self.folds.contains_key(&line) {
            return false;
        }
        if !self.folded.remove(&line) {
            self.folded.insert(line);
        }
        self.folds_changed();
        true
    }

    /// Fold (or unfold) the innermost region around the caret, or with `all` every region.
    pub fn fold(&mut self, fold: bool, all: bool) {
        let line = self.buffer.char_to_line(self.sel.head);
        match (fold, all) {
            (true, true) => self.folded = self.folds.keys().copied().collect(),
            (false, true) => self.folded.clear(),
            (false, false) => {
                self.folded.remove(&line);
            }
            (true, false) => {
                // The line after the hidden ones is usually the closing bracket, so it counts as inside.
                let inner = self
                    .folds
                    .iter()
                    .rev()
                    .find(|(s, e)| (**s..=**e + 1).contains(&line) && !self.folded.contains(s));
                self.folded.extend(inner.map(|(s, _)| *s));
            }
        }
        self.folds_changed();
    }

    /// Redo what is hidden, keeping the caret on a visible line.
    fn folds_changed(&mut self) {
        self.update_hidden();
        self.more.clear();
        let line = self.buffer.char_to_line(self.sel.head);
        if let Some(h) = self.hidden.iter().find(|h| h.contains(&line)) {
            self.sel = Selection::caret(cursor::pos(&self.buffer, h.start - 1, usize::MAX));
            self.buffer.seal();
        }
        self.after_move(false);
    }

    /// Open whatever hides the caret after a jump or an edit.
    fn unfold_caret(&mut self) {
        let line = self.buffer.char_to_line(self.sel.head);
        if self.hidden.iter().any(|h| h.contains(&line)) {
            let folds = &self.folds;
            self.folded.retain(|f| !(*f < line && folds.get(f).is_some_and(|e| line <= *e)));
            self.update_hidden();
        }
    }

    /// `cursor::vertical`, stepping over folded lines.
    fn vertical(&self, head: usize, rows: isize, column: usize) -> usize {
        let b = &self.buffer;
        let row = self.row_of(b.char_to_line(head));
        let last = self.rows().saturating_sub(1);
        if rows < 0 && row == 0 {
            return 0;
        }
        if rows > 0 && row == last {
            return cursor::pos(b, self.line_at(last), usize::MAX);
        }
        cursor::pos(b, self.line_at(row.saturating_add_signed(rows).min(last)), column)
    }

    /// Make sure the colours of `lines` (sorted) are cached.
    fn color_lines(&mut self, lines: &[usize]) {
        let (Some(tree), Some(first), Some(last)) = (&self.tree, lines.first(), lines.last()) else {
            return;
        };
        if lines.iter().all(|l| self.runs.contains_key(l) || self.is_long(*l)) {
            return;
        }
        let rope = self.buffer.rope();
        let bytes = |line: usize| {
            let start = rope.line_to_byte(line);
            start..start + self.buffer.line(line).unwrap_or_default().len()
        };
        // Kept while a split editor shows two parts of the file.
        if self.runs.len() > 1_000 {
            self.runs.clear();
        }
        // One pass over the screen; line by line only when a fold or a long line puts far more than
        // that in between.
        let (from, end) = (rope.line_to_byte(*first), rope.line_to_byte(last + 1));
        if last - first > 4 * lines.len() + 100 || end - from > 100_000 {
            let lines = lines.iter().filter(|l| !self.is_long(**l));
            self.runs.extend(lines.map(|&l| (l, tree.runs(rope, bytes(l)))).collect::<Vec<_>>());
            return;
        }
        let all = tree.runs(rope, from..end);
        for &line in lines {
            let b = bytes(line);
            let (start, end) = (b.start - from, b.end - from);
            let skip = all.partition_point(|(r, _)| r.end <= start);
            let runs = all[skip..].iter().take_while(|(r, _)| r.start < end);
            let cut = |(r, k): &(Range<usize>, Kind)| (r.start.max(start) - start..r.end.min(end) - start, *k);
            self.runs.insert(line, runs.map(cut).filter(|(r, _)| !r.is_empty()).collect());
        }
    }

    /// Colour runs for `line`; `text` is the line and `shown` the same with tabs expanded.
    fn line_runs(&self, line: usize, text: &str, shown: &str) -> Runs {
        let Some(tree) = &self.tree else {
            return syntax::line(self.lang, shown, self.states.get(line).copied().unwrap_or_default()).0;
        };
        let start = self.buffer.rope().line_to_byte(line.min(self.buffer.len_lines()));
        let mut runs = match self.runs.get(&line) {
            Some(runs) => runs.clone(),
            None => tree.runs(self.buffer.rope(), start..start + text.len()),
        };
        if text.contains('\t') {
            let wide = |at: usize| at + (TAB_COLUMNS - 1) * text.as_bytes()[..at].iter().filter(|b| **b == b'\t').count();
            for (r, _) in &mut runs {
                *r = wide(r.start)..wide(r.end);
            }
        }
        runs
    }

    /// Lay out a line; `visible` is the part on screen, measured from the start of the text.
    fn view(&self, painter: &egui::Painter, line: usize, visible: &Range<f32>, p: &Palette, font: &egui::FontId) -> LineView {
        let advance = painter.fonts_mut(|f| f.glyph_width(font, '0'));
        let len = self.buffer.line_len(line);
        if !self.is_long(line) {
            let text = self.buffer.line(line).unwrap_or_default();
            let shown = expand_tabs(&text);
            let (job, swatches) = highlight(p, self.lang, &shown, self.line_runs(line, &text, &shown), font);
            let galley = painter.layout_job(job);
            return LineView {
                width: galley.size().x,
                galley,
                left: 0.0,
                swatches,
                text: Some(text),
                advance,
                len,
            };
        }
        let first = ((visible.start / advance).max(0.0) as usize).min(len);
        let last = ((visible.end / advance).max(0.0) as usize + 1).clamp(first, len);
        let start = self.buffer.line_to_char(line) + first;
        let rope = self.buffer.rope();
        let text = self.buffer.slice(start..start + last - first);
        let byte = rope.char_to_byte(start);
        let runs = match &self.tree {
            Some(tree) => tree.runs(rope, byte..byte + text.len()),
            // Lexing would have to start over from the beginning of the line each time.
            None => std::iter::once((0..text.len(), Kind::Text)).collect(),
        };
        LineView {
            galley: painter.layout_job(grid(painter, p, &text, runs, font, advance)),
            left: first as f32 * advance,
            width: len as f32 * advance,
            swatches: Vec::new(),
            text: None,
            advance,
            len,
        }
    }

    /// Find the bracket at the caret and its partner again when the caret or the text changed.
    fn update_pair(&mut self) {
        let now = (self.buffer.revision(), self.sel, self.more.is_empty());
        if self.pair_for != Some(now) {
            self.pair_for = Some(now);
            self.pair = if self.sel.is_empty() && self.more.is_empty() {
                self.bracket_pair()
            } else {
                None
            };
        }
    }

    /// The bracket the caret touches and its partner. A pair the caret is outside of goes first.
    fn bracket_pair(&self) -> Option<[usize; 2]> {
        let head = self.sel.head;
        let rope = self.buffer.rope();
        let at = |at: usize| Some((at, bracket(self.buffer.char(at)?)?));
        let (before, after) = (head.checked_sub(1).and_then(at), at(head));
        let opens = |b: &(usize, (char, char, bool))| b.1.2;
        let outside = [before.filter(|b| !opens(b)), after.filter(opens)];
        let inside = [before.filter(opens), after.filter(|b| !opens(b))];
        outside.into_iter().chain(inside).flatten().find_map(|(at, (open, close, forward))| {
            let by_tree = self.tree.as_ref().and_then(|t| t.bracket(rope, rope.char_to_byte(at)));
            // The tree can be behind the text for a moment.
            let by_tree = by_tree
                .and_then(|b| rope.try_byte_to_char(b).ok())
                .filter(|b| rope.get_char(*b) == Some(if forward { close } else { open }));
            Some([at, by_tree.or_else(|| self.scan_pair(at, open, close, forward))?])
        })
    }

    /// Look for the partner of the bracket at `at` line by line, counting only brackets in the same
    /// kind of text (code, not strings or comments).
    fn scan_pair(&self, at: usize, open: char, close: char, forward: bool) -> Option<usize> {
        let home = self.buffer.char_to_line(at);
        let reach = if self.tree.is_some() { PAIR_LINES_TREE } else { PAIR_LINES };
        let mut kind = None;
        let mut depth = 0usize;
        for step in 0..reach {
            let line = if forward { home + step } else { home.checked_sub(step)? };
            if self.is_long(line) {
                return None;
            }
            // A single space for a tab, so the runs need no shifting.
            let text = self.buffer.line(line)?.replace('\t', " ");
            if !text.contains([open, close]) {
                continue;
            }
            let runs = self.line_runs(line, &text, &text);
            let kind_at = |byte: usize| runs.get(runs.partition_point(|(r, _)| r.end <= byte)).map(|r| r.1);
            let start = self.buffer.line_to_char(line);
            let chars = text.char_indices().enumerate().filter(|(_, (_, c))| *c == open || *c == close);
            let mut brackets: Vec<_> = chars.map(|(i, (byte, c))| (start + i, kind_at(byte), c)).collect();
            if step == 0 {
                kind = brackets.iter().find(|b| b.0 == at)?.1;
                if matches!(kind, None | Some(Kind::String | Kind::Comment)) {
                    return None;
                }
                brackets.retain(|b| if forward { b.0 >= at } else { b.0 <= at });
            }
            if !forward {
                brackets.reverse();
            }
            for (i, _, c) in brackets.into_iter().filter(|b| b.1 == kind) {
                if (c == open) == forward {
                    depth += 1;
                } else if depth == 1 {
                    return Some(i);
                } else {
                    depth -= 1;
                }
            }
        }
        None
    }

    /// Move the caret from the bracket it touches to the partner, ending up outside the pair.
    fn jump_to_pair(&mut self) {
        if let Some([at, other]) = self.bracket_pair() {
            self.move_to(if other > at { other + 1 } else { other }, false);
            self.jump = true;
        }
    }

    /// A language server's position: a line, and a column in UTF-16 units.
    fn place(&self, at: (u32, u32)) -> usize {
        edits::place(self.buffer.rope(), at)
    }

    /// The other way around: where `at` is for a language server.
    pub fn server_place(&self, at: usize) -> (u32, u32) {
        let line = self.buffer.char_to_line(at);
        let before = self.buffer.slice(self.buffer.line_to_char(line)..at);
        (line as u32, before.encode_utf16().count() as u32)
    }

    /// The language at the caret: that of the script or style it is in, for HTML.
    pub fn lang_at_caret(&self) -> Lang {
        let rope = self.buffer.rope();
        // Right after the text, the caret can be outside of it already.
        let byte = rope.char_to_byte(self.sel.head.saturating_sub(1).min(rope.len_chars()));
        self.tree.as_ref().map_or(self.lang, |t| t.lang_at(rope, byte))
    }

    /// What the character before the caret is part of.
    pub fn colour_before_caret(&self) -> Option<Kind> {
        let (line, col) = cursor::line_col(&self.buffer, self.sel.head);
        if col == 0 || self.is_long(line) {
            return None;
        }
        // A single space for a tab, so the runs need no shifting.
        let text = self.buffer.line(line)?.replace('\t', " ");
        let byte = text.char_indices().nth(col - 1)?.0;
        let runs = self.line_runs(line, &text, &text);
        runs.into_iter().find(|r| r.0.contains(&byte)).map(|r| r.1)
    }

    /// A server's edits as places in the text, with the file's line endings.
    fn changes(&self, edits: &[(Span, String)]) -> Vec<(Range<usize>, String)> {
        let ending = self.buffer.line_ending();
        let change = |(span, text): &(Span, String)| {
            let start = self.place(span.0);
            (start..self.place(span.1).max(start), text.replace("\r\n", "\n").replace('\n', ending))
        };
        edits.iter().map(change).collect()
    }

    /// Put a completed name in place of `range`, which the caret is in, with the `extra` changes elsewhere
    /// as part of the same undo step. Other carets after the same letters get it too. With `finish` the
    /// caret goes to its end.
    pub fn insert_name(&mut self, range: Range<usize>, text: &str, snippet: bool, extra: &[(Span, String)], finish: bool) -> Option<String> {
        let line = self.buffer.char_to_line(range.start);
        let start = self.buffer.line_to_char(line);
        let indent = self.buffer.slice(start..start + cursor::first_non_blank(&self.buffer, line));
        let text = text.replace("\r\n", "\n").replace('\t', &self.indent_unit);
        let text = text.replace('\n', &format!("{}{indent}", self.buffer.line_ending()));
        let made = if snippet {
            let (path, lang) = (self.path(), self.lang_at_caret());
            Snippet::parse_with(&text, &|name| crate::snippets::value(name, path, lang, line))
        } else {
            Snippet { text, stops: Vec::new() }
        };
        let before = self.carets();
        let head = self.sel.head;
        let (typed, rest) = (self.buffer.slice(range.start..head), self.buffer.slice(head..range.end));
        let place = |sel: &Selection| {
            let (at, back, past) = (sel.head, head - range.start, range.end - head);
            if !sel.is_empty() || at < back || self.buffer.slice(at - back..at) != typed {
                return sel.range();
            }
            let same = self.buffer.slice(at..at + past) == rest;
            at - back..if same { at + past } else { at }
        };
        // What to replace, with what, and the caret it is for.
        let names = before.iter().enumerate().map(|(i, s)| (place(s), made.text.as_str(), Some(i)));
        let mut edits: Vec<(Range<usize>, &str, Option<usize>)> = names.collect();
        let extra = self.changes(extra);
        edits.extend(extra.iter().map(|(at, text)| (at.clone(), text.as_str(), None)));
        edits.sort_by_key(|e| (e.0.start, e.0.end, e.2.is_some()));
        if edits.windows(2).any(|w| w[0].0.end > w[1].0.start) {
            edits.retain(|e| e.2 == Some(0));
        }
        let inside = !self.stops.is_empty() && self.template.contains(&head);
        self.buffer.seal();
        self.buffer.begin(&before);
        let mut result = Ok(());
        for (at, text, _) in edits.iter().rev() {
            let caret = Selection::caret(at.start);
            result = result.and_then(|()| self.buffer.replace(at.clone(), text, EditKind::Other, caret, caret));
        }
        let len = made.text.chars().count();
        let first = made.stops.first().filter(|_| !finish);
        // Where each name ended up, by caret.
        let mut starts = Vec::new();
        let mut shift = 0isize;
        for (at, text, caret) in &edits {
            starts.extend(caret.map(|i| (i, at.start.saturating_add_signed(shift))));
            shift += text.chars().count() as isize - at.len() as isize;
        }
        starts.sort_unstable();
        // With one caret, every copy of the first place gets one.
        let one = starts.len() == 1;
        let copies = first.map_or(&[][..], |c| if one { c } else { &c[..1] });
        let places = |at: usize| copies.iter().map(move |r| Selection::new(at + r.start, at + r.end));
        let sels: Vec<Selection> = if copies.is_empty() {
            starts.iter().map(|s| Selection::caret(s.1 + len)).collect()
        } else {
            starts.iter().flat_map(|s| places(s.1)).collect()
        };
        self.set_carets(&sels);
        self.buffer.finish(&sels);
        self.buffer.seal();
        self.after_move(false);
        self.sync();
        let start = starts.first().map_or(0, |s| s.1);
        if !inside {
            self.stops.clear();
            self.template = start..start + len;
        }
        if !finish && one {
            let next = made.stops.iter().skip(1).map(|c| c.iter().map(|s| start + s.start..start + s.end).collect());
            self.stops.splice(0..0, next);
        }
        result.err().map(|e| e.to_string())
    }

    /// Add the import for a name that was just completed on `line`, as part of that undo step.
    pub fn add_import(&mut self, edits: &[(Span, String)], line: usize) {
        if edits.is_empty() || edits.iter().any(|e| e.0.1 > (line as u32, 0)) {
            return;
        }
        let mut changes = self.changes(edits);
        changes.sort_by_key(|c| c.0.start);
        let mut sels = self.carets();
        self.buffer.begin(&sels);
        for (at, text) in changes.iter().rev() {
            let caret = Selection::caret(at.start);
            if self.buffer.replace(at.clone(), text, EditKind::Other, caret, caret).is_ok() {
                let by = text.chars().count() as isize - at.len() as isize;
                let moved = |p: usize| if p >= at.end { p.saturating_add_signed(by) } else { p };
                sels = sels.iter().map(|s| Selection::new(moved(s.anchor), moved(s.head))).collect();
            }
        }
        self.set_carets(&sels);
        self.buffer.finish(&sels);
        self.buffer.join();
        self.after_move(false);
        self.sync();
    }

    /// Go to the next place in what was completed. Not from the start of a line, where Tab indents.
    fn next_stop(&mut self) -> bool {
        let at = self.sel.range();
        let outside = |s: &Selection| s.range().start < self.template.start || s.range().end > self.template.end;
        if self.stops.is_empty() || self.carets().iter().any(outside) {
            self.stops.clear();
            return false;
        }
        let (line, col) = cursor::line_col(&self.buffer, at.start);
        if at.is_empty() && col <= cursor::first_non_blank(&self.buffer, line) {
            return false;
        }
        let stop = self.stops.remove(0);
        let sels: Vec<Selection> = stop.iter().map(|r| Selection::new(r.start, r.end)).collect();
        self.set_carets(&sels);
        self.buffer.seal();
        self.after_move(false);
        true
    }

    /// The problems that touch a range.
    pub fn problems_in(&self, range: &Range<usize>) -> Vec<&Problem> {
        let touches = |at: &Range<usize>| at.start < range.end.max(range.start + 1) && at.end.max(at.start + 1) > range.start;
        self.problems.iter().filter(|q| touches(&q.0)).map(|q| &q.1).collect()
    }

    /// The problems at the caret or selection, or else the nearest one on the caret's line, with where each
    /// is by now. The worst come first, and then those about the least code.
    pub fn problems_here(&self) -> Vec<(Range<usize>, Problem)> {
        let sel = self.sel.range();
        let touches = |q: &&(Range<usize>, Problem)| q.0.start <= sel.end && q.0.end >= sel.start;
        let mut here: Vec<_> = self.problems.iter().filter(touches).cloned().collect();
        if !here.is_empty() {
            here.sort_by_key(|q| (q.1.severity, q.0.len()));
            return here;
        }
        let line = self.buffer.char_to_line(sel.end);
        let on_line = self
            .problems
            .iter()
            .filter(|q| q.1.severity != Severity::Hint && self.buffer.char_to_line(q.0.start) == line);
        on_line.min_by_key(|q| q.0.start.abs_diff(sel.end)).cloned().into_iter().collect()
    }

    pub fn set_problems(&mut self, list: Vec<Problem>) {
        let placed = list.into_iter().map(|q| {
            let start = self.place(q.start);
            (start..self.place(q.end).max(start), q)
        });
        self.problems = placed.collect();
        self.problems.sort_by_key(|q| q.0.start);
    }

    /// Keep problems with their text until the next ones come. Those whose text is gone go too.
    fn move_problems(&mut self, edits: &[codecraft_text::TextEdit]) {
        for edit in edits {
            self.problems.retain_mut(|(at, _)| {
                let start = edit.moved(at.start, true);
                let next = start..edit.moved(at.end, false).max(start);
                let gone = next.start == next.end && at.start < at.end;
                *at = next;
                !gone
            });
        }
    }

    pub fn go_to_problem(&mut self, problem: &Problem) {
        let at = self.problems.iter().find(|q| q.1 == *problem).map(|q| q.0.start);
        let at = at.unwrap_or_else(|| self.place(problem.start));
        self.select(at..at);
        self.focus = true;
    }

    /// Go to the next or previous problem, around the end of the file. Returns its message.
    pub fn step_problem(&mut self, back: bool) -> Option<String> {
        let here = self.sel.head;
        let all = || self.problems.iter().filter(|q| q.1.severity != Severity::Hint);
        let found = if back {
            all().rfind(|q| q.0.start < here).or(all().next_back())
        } else {
            all().find(|q| q.0.start > here).or(all().next())
        };
        let (at, message) = found.map(|q| (q.0.start, q.1.message.lines().next().unwrap_or_default().to_owned()))?;
        self.select(at..at);
        self.focus = true;
        Some(message)
    }

    /// Put the caret at a line and column, in view and with the keyboard.
    pub fn go_to(&mut self, line: usize, col: usize) {
        let at = cursor::pos(&self.buffer, line, col);
        self.select(at..at);
        self.focus = true;
    }

    /// Run a command that edits; afterwards the caret is shown and kept in view.
    fn edit(&mut self, f: impl FnMut(&mut Buffer, &mut Selection, &ops::Options) -> Result<(), TextError>) -> Option<String> {
        self.edit_each(false, f)
    }

    /// Every selection, the main one first.
    fn carets(&self) -> Vec<Selection> {
        std::iter::once(self.sel).chain(self.more.iter().rev().copied()).collect()
    }

    fn set_carets(&mut self, sels: &[Selection]) {
        let max = self.buffer.len_chars();
        let mut sels = sels.iter().map(|s| Selection::new(s.anchor.min(max), s.head.min(max)));
        self.sel = sels.next().unwrap_or_default();
        self.more = sels.rev().collect();
    }

    /// Add a caret or selection, which becomes the main one.
    fn add_caret(&mut self, sel: Selection) {
        let mut sels = self.carets();
        sels.insert(0, sel);
        multi::merge(&mut sels);
        self.set_carets(&sels);
        self.buffer.seal();
        self.after_move(false);
    }

    /// Select the next place the selected text occurs in, as well. From a bare caret, select its word.
    fn select_next(&mut self) {
        if self.sel.is_empty() {
            let word = cursor::word_at(&self.buffer, self.sel.head);
            if !self.buffer.slice(word.clone()).trim().is_empty() {
                self.sel = Selection::new(word.start, word.end);
                self.buffer.seal();
                self.after_move(false);
                self.word = true;
            }
            return;
        }
        let text = self.buffer.slice(self.sel.range());
        let found = multi::occurrences(&self.buffer, &text, self.word);
        let carets = self.carets();
        let after = found.partition_point(|r| r.start < self.sel.range().end);
        let free = |r: &&Range<usize>| carets.iter().all(|s| s.range().end <= r.start || r.end <= s.range().start);
        if let Some(next) = found[after..].iter().chain(&found[..after]).find(free) {
            self.add_caret(Selection::new(next.start, next.end));
            self.jump = true;
        }
    }

    /// Let go of the caret added last.
    fn drop_caret(&mut self) {
        if let Some(sel) = self.more.pop() {
            self.sel = sel;
            self.buffer.seal();
            self.after_move(false);
            self.jump = true;
        }
    }

    /// Select every place the selected text or the caret's word occurs in.
    fn select_all_occurrences(&mut self) -> Option<String> {
        if self.sel.is_empty() {
            self.select_next();
        }
        let text = self.buffer.slice(self.sel.range());
        let found = multi::occurrences(&self.buffer, &text, self.word);
        let main = self.sel.range();
        let rest = found.iter().filter(|r| r.end <= main.start || main.end <= r.start);
        self.more = rest.map(|r| Selection::new(r.start, r.end)).collect();
        self.buffer.seal();
        (found.len() == multi::MAX_CARETS).then(|| format!("Only the first {} places are selected", multi::MAX_CARETS))
    }

    /// Like `edit`; with `by_line`, a line with several carets is edited once.
    fn edit_each(&mut self, by_line: bool, mut f: impl FnMut(&mut Buffer, &mut Selection, &ops::Options) -> Result<(), TextError>) -> Option<String> {
        if self.read_only {
            return None;
        }
        let indent = self.indent_unit.clone();
        // A script or style in HTML has its own comments. Lines start with white space that can be outside of it.
        let rope = self.buffer.rope();
        let line = rope.char_to_line(self.sel.range().start);
        let start = rope.line_to_char(line) + rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let lang = self.tree.as_ref().map_or(self.lang, |t| t.lang_at(rope, rope.char_to_byte(start)));
        let options = ops::Options {
            indent: &indent,
            colon_opens_block: self.lang.colon_opens_block(),
            line_comment: lang.line_comment(),
            block_comment: lang.block_comment(),
        };
        let result = if self.more.is_empty() {
            f(&mut self.buffer, &mut self.sel, &options)
        } else {
            let mut sels = self.carets();
            let result = multi::each(&mut self.buffer, &mut sels, by_line, |b, s, _| f(b, s, &options));
            self.set_carets(&sels);
            result
        };
        self.after_move(true);
        self.sync();
        result.err().map(|e| e.to_string())
    }

    /// Select `range` and scroll to it.
    pub fn select(&mut self, range: Range<usize>) {
        self.sel = Selection::new(range.start, range.end);
        self.more.clear();
        self.word = false;
        self.buffer.seal();
        self.after_move(false);
        self.jump = true;
    }

    /// Replace ranges (in order, apart from each other) as one undo step. The caret ends up after the
    /// last one.
    pub fn replace_all(&mut self, edits: &[(Range<usize>, String)]) -> Result<(), TextError> {
        let before = self.carets();
        self.buffer.begin(&before);
        let mut result = Ok(());
        let mut end = self.sel.head;
        for (n, (range, text)) in edits.iter().rev().enumerate() {
            let caret = Selection::caret(range.start);
            result = self.buffer.replace(range.clone(), text, EditKind::Other, caret, caret);
            if result.is_err() {
                break;
            }
            let len = text.chars().count();
            end = if n == 0 { range.start + len } else { end + len - range.len() };
        }
        self.more.clear();
        self.sel = Selection::caret(end);
        self.buffer.finish(&[self.sel]);
        self.after_move(false);
        self.sync();
        result
    }

    pub fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    /// Move every caret to where `to` says, given its place in `carets`.
    fn travel(&mut self, extend: bool, to: impl Fn(&Doc, Selection, usize) -> usize) {
        let place = |(i, s): (usize, &Selection)| {
            let head = to(self, *s, i);
            if extend { Selection::new(s.anchor, head) } else { Selection::caret(head) }
        };
        let mut sels: Vec<Selection> = self.carets().iter().enumerate().map(place).collect();
        multi::merge(&mut sels);
        self.set_carets(&sels);
        self.word = false;
        self.buffer.seal();
        self.after_move(false);
    }

    fn move_to(&mut self, head: usize, extend: bool) {
        self.more.clear();
        self.word = false;
        self.sel = if extend {
            Selection::new(self.sel.anchor, head)
        } else {
            Selection::caret(head)
        };
        self.buffer.seal();
        self.after_move(false);
    }

    /// Find out where a place near the caret is on screen, for a popup. The first call scrolls there. `None`
    /// until it is known.
    pub fn anchor_to(&mut self, at: usize) -> Option<Rect> {
        if self.anchor != Some(at) {
            self.anchor = Some(at);
            self.anchor_at = None;
            self.reveal = true;
        }
        self.anchor_at
    }

    fn after_move(&mut self, keep_preferred: bool) {
        if !keep_preferred {
            self.preferred.clear();
        }
        self.reveal = true;
        self.blink_from = Instant::now();
    }

    /// Do one of the editor's commands. Returns what went wrong.
    pub fn run(&mut self, edit: Edit) -> Option<String> {
        match edit {
            Edit::Undo => self.undo(false),
            Edit::Redo => self.undo(true),
            Edit::SelectAll => {
                self.more.clear();
                self.sel = Selection::new(0, self.buffer.len_chars());
                self.buffer.seal();
            }
            Edit::Duplicate => {
                let lines = self.carets().iter().all(|s| s.is_empty());
                return self.edit_each(lines, |b, s, _| ops::duplicate(b, s));
            }
            Edit::DeleteLine => return self.edit_each(true, |b, s, _| ops::delete_lines(b, s)),
            Edit::Comment => return self.edit_each(true, ops::toggle_comment),
            Edit::NextOccurrence => self.select_next(),
            Edit::DropOccurrence => self.drop_caret(),
            Edit::AllOccurrences => return self.select_all_occurrences(),
            Edit::CaretAbove => self.caret_beside(-1),
            Edit::CaretBelow => self.caret_beside(1),
            Edit::Bracket => self.jump_to_pair(),
            Edit::Fold => self.fold(true, false),
            Edit::Unfold => self.fold(false, false),
            Edit::FoldAll => self.fold(true, true),
            Edit::UnfoldAll => self.fold(false, true),
        }
        None
    }

    /// Add a caret on the line above or below.
    fn caret_beside(&mut self, lines: isize) {
        let column = cursor::line_col(&self.buffer, self.sel.head).1;
        let column = self.preferred.first().copied().unwrap_or(column);
        let to = self.vertical(self.sel.head, lines, column);
        if self.buffer.char_to_line(to) != self.buffer.char_to_line(self.sel.head) {
            self.add_caret(Selection::caret(to));
            self.preferred = vec![column];
        }
    }

    /// The name around `at`, in languages where its definition can be looked up: by CodeCraft, or by the server of a pack.
    pub fn name_at(&self, at: usize) -> Option<Range<usize>> {
        let mut word = cursor::word_at(&self.buffer, at);
        if matches!(self.lang, Lang::Html | Lang::Css) {
            // `nav-bar` is one name there.
            let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
            while word.start > 0 && part(self.buffer.char(word.start - 1)) {
                word.start -= 1;
            }
            while part(self.buffer.char(word.end)) {
                word.end += 1;
            }
        }
        let name = self.buffer.slice(word.clone());
        let named = name.trim_start_matches('-').starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'));
        let known = codecraft_model::File::is_code(self.lang) || crate::packs::has_server(self.lang);
        (named && known).then_some(word)
    }

    /// Undo or redo. A step that is part of a change to several files is left to the app.
    pub fn undo(&mut self, redo: bool) {
        match self.buffer.next_step(redo) {
            Some(step) if self.shared.contains(&step) => self.together = Some(redo),
            _ => self.undo_here(redo),
        }
    }

    /// Undo or redo in this file, restoring the selection from that step.
    pub fn undo_here(&mut self, redo: bool) {
        self.stops.clear();
        let sel = if redo { self.buffer.redo_all() } else { self.buffer.undo_all() };
        if let Some(sels) = sel {
            self.set_carets(&sels);
            self.after_move(false);
            self.sync();
        }
    }
}

/// A line laid out for drawing. Very long lines only lay out the part on screen, on a grid with one
/// cell per character (also for tabs) and without colour boxes.
struct LineView {
    galley: Arc<egui::Galley>,
    /// Where the galley starts, from the start of the text.
    left: f32,
    /// The whole line.
    width: f32,
    swatches: Vec<colors::Swatch>,
    /// The line's text; `None` for a long line.
    text: Option<String>,
    advance: f32,
    len: usize,
}

impl LineView {
    /// Where the character at column `col` starts.
    fn x(&self, col: usize) -> f32 {
        match &self.text {
            Some(text) => self.galley.pos_from_cursor(CCursor::new(display_col(text, col))).min.x,
            None => col as f32 * self.advance,
        }
    }

    /// The column nearest to `x`.
    fn col(&self, x: f32) -> usize {
        match &self.text {
            Some(text) => char_col(text, self.galley.cursor_from_pos(vec2(x, line_h() / 2.0)).index.into()),
            None => ((x / self.advance).round().max(0.0) as usize).min(self.len),
        }
    }
}

/// The pair a bracket belongs to, and whether it is the opening one.
fn bracket(c: char) -> Option<(char, char, bool)> {
    let (open, close) = [('(', ')'), ('[', ']'), ('{', '}')].into_iter().find(|p| c == p.0 || c == p.1)?;
    Some((open, close, c == open))
}

/// Where a line ends up after a change, or `None` when it was removed.
fn moved(line: usize, c: &codecraft_text::LineChange) -> Option<usize> {
    if line < c.first + c.added.min(c.removed) {
        Some(line)
    } else if line < c.first + c.removed {
        None
    } else {
        Some(line + c.added - c.removed)
    }
}

/// Folds and outline from the syntax tree, or folds by indentation for code without one.
fn structure(tree: Option<syntax::Snapshot>, text: &codecraft_text::Rope, lang: Lang) -> Structure {
    match tree {
        Some(tree) => tree.structure(text),
        None if matches!(lang, Lang::Plain | Lang::Markdown) => Structure::default(),
        None => Structure {
            folds: syntax::indent_folds(text.to_string().lines()),
            symbols: Vec::new(),
        },
    }
}

/// What the view asks the app to do.
#[derive(Default)]
pub struct Outcome {
    pub error: Option<String>,
    /// The view has the keyboard.
    pub focused: bool,
    /// Go to the definition of the name at the caret.
    pub definition: bool,
    /// Show what can be done about the problem at the caret.
    pub fixes: bool,
    /// Run one of the tests.
    pub test: Option<usize>,
}

/// Draw `doc` in the rest of `ui` and apply this frame's input to it. With `blocked` a dialog is
/// open and the keyboard belongs to it; `main` is the side that gets it back. `matches` are the search
/// results to highlight, in order. `list` completes names in the main side, `tips` explains them, and `guides` shows indent lines.
#[expect(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    doc: &mut Doc,
    p: &Palette,
    clip: &mut LineClip,
    list: &mut Complete,
    tips: &mut Tips,
    matches: &[Range<usize>],
    guides: bool,
    blocked: bool,
    main: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let id = view_id(doc.side);
    let window_focused = ui.input(|i| i.focused);
    let focused = take_keyboard(ui, doc, id, blocked, main);
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        keyboard(ui, doc, clip, list, tips, &mut out);
    }
    if main && (blocked || !window_focused || ui.memory(|m| m.focused().is_some_and(|f| f != id))) {
        list.close();
        tips.close();
    }
    // Where the name being completed starts.
    let mut name = None;
    // Where the popups of `tips` go.
    let mut tip_at = [None; 2];

    let mono = egui::FontId::monospace(fonts::size());
    let area = ui.available_rect_before_wrap();
    let hovering = ui.rect_contains_pointer(area);
    // Where the gutter ends, and where the breakpoints in it start.
    let (gutter_w, mark_x) = (gutter_w() + doc.run_w(), num_w() + doc.run_w());
    doc.tick(ui.ctx());
    doc.unfold_caret();
    let lines = doc.buffer.len_lines();
    if doc.widest.0 != doc.buffer.revision() && doc.scroll.x <= 0.0 {
        doc.widest = (doc.buffer.revision(), 0.0);
    }
    // `show_rows` adds this to every row's height, which would put lines further and further off.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut scroll = egui::ScrollArea::both()
        .id_salt((doc.path().map(Path::to_path_buf), doc.side))
        .scroll_bar_rect(area.with_min_x((area.left() + gutter_w + TEXT_PAD).min(area.right())))
        .auto_shrink(false);
    if std::mem::take(&mut doc.restore) {
        scroll = scroll.scroll_offset(doc.scroll);
        // The size of the new place isn't known until it was drawn once.
        ui.ctx().request_repaint();
    } else if doc.reveal && doc.view == Vec2::ZERO {
        // A file that was only just opened: the same goes for it.
        ui.ctx().request_repaint();
    } else if doc.reveal {
        doc.reveal = false;
        scroll = scroll.scroll_offset(reveal_offset(ui, doc, p, &mono));
        doc.jump = false;
    }

    let output = scroll.show_rows(ui, line_h(), doc.rows_and_room(), |ui, range| {
        let range = range.start.min(doc.rows())..range.end.min(doc.rows());
        let shown_lines: Vec<usize> = range.clone().map(|row| doc.line_at(row)).collect();
        doc.color_lines(&shown_lines);
        ui.spacing_mut().item_spacing.y = 0.0;
        let clip_rect = ui.clip_rect();
        let top = ui.cursor().top();
        let line0_y = top - range.start as f32 * line_h();
        // Up to the right edge of what is on screen, however far the text is scrolled sideways.
        let width = clip_rect.right() - ui.cursor().left();
        let rows = Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(width, range.len() as f32 * line_h()));
        // The empty part below the last line takes clicks too.
        let below = rows.with_max_y(rows.bottom().max(clip_rect.bottom()));
        let resp = ui.interact(below, id, Sense::click_and_drag());
        let gutter_x = clip_rect.left();
        let text_left = rows.left() + gutter_w + TEXT_PAD;
        let visible = clip_rect.left() - text_left..clip_rect.right() - text_left;

        // Mouse: pointer position to a buffer position, and the colour box under it (as a picker for
        // that colour) if there is one.
        // The last part says whether it is on the "…" of a folded line.
        let hit = |doc: &Doc, pos: egui::Pos2| -> (usize, usize, Option<Picker>, bool) {
            let row = (((pos.y - line0_y) / line_h()).floor().max(0.0) as usize).min(doc.rows().saturating_sub(1));
            let line = doc.line_at(row);
            let view = doc.view(ui.painter(), line, &visible, p, &mono);
            let (galley, text) = (&view.galley, view.text.as_deref().unwrap_or_default());
            let line_start = doc.buffer.line_to_char(line);
            let galley_top = line0_y + row as f32 * line_h() + line_h() / 2.0 - galley.size().y / 2.0;
            let picker = view.swatches.iter().find_map(|sw| {
                let r = swatch_rect(galley, sw.range.start).translate(vec2(text_left, galley_top));
                let start = line_start + char_col(text, sw.range.start);
                r.expand(2.0).contains(pos).then(|| Picker {
                    start,
                    text: doc.buffer.slice(start..start + sw.range.len()),
                    format: sw.format.clone(),
                    hsva: egui::ecolor::Hsva::from_srgba_unmultiplied(sw.rgba),
                    anchor: pos2(r.left() - 6.0, r.bottom() + 6.0),
                })
            });
            let dots = doc.folded.contains(&line) && fold_dots(text_left + view.width, pos.y).contains(pos);
            (line, cursor::pos(&doc.buffer, line, view.col(pos.x - text_left)), picker, dots)
        };
        if let Some(pos) = resp.interact_pointer_pos() {
            let in_gutter = pos.x < gutter_x + gutter_w && pos.y < rows.bottom();
            let (line, at, swatch, dots) = hit(doc, pos);
            let in_fold = in_gutter && pos.x >= gutter_x + mark_x + MARK_W;
            let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt && !i.modifiers.ctrl));
            let link = !in_gutter && ui.input(|i| i.modifiers.matches_exact(Modifiers::COMMAND)) && doc.name_at(at).is_some();
            if resp.drag_started() || resp.clicked() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if resp.clicked() && ((!in_gutter && dots) || (in_fold && doc.folds.contains_key(&line))) {
                let caret = doc.sel;
                doc.toggle_fold(line);
                // Folding with the mouse leaves the view where it is, unless the caret had to move.
                doc.reveal = doc.sel != caret;
            } else if !in_gutter && resp.clicked() && swatch.is_some() && !doc.read_only {
                // One undo step for everything picked until the picker closes.
                doc.buffer.seal();
                doc.picker = swatch;
            } else if in_gutter && resp.clicked() {
                let bulb = main && doc.bulb == Some(line) && !doc.breakpoints.contains(&line);
                let in_run = (gutter_x + num_w()..gutter_x + mark_x).contains(&pos.x);
                let test = doc.tests.iter().position(|t| in_run && t.line == line);
                if test.is_some() {
                    out.test = test;
                } else if pos.x >= gutter_x + mark_x && bulb {
                    out.fixes = true;
                } else if pos.x >= gutter_x + num_w() {
                    doc.toggle_breakpoint(line);
                } else {
                    let span = cursor::line_span(&doc.buffer, line, line);
                    doc.more.clear();
                    doc.sel = Selection::new(span.start, span.end);
                    doc.buffer.seal();
                }
            } else if link && resp.clicked() {
                doc.move_to(at, false);
                out.definition = true;
            } else if !in_gutter && resp.triple_clicked() {
                let span = cursor::line_span(&doc.buffer, line, line);
                doc.sel = Selection::new(span.start, span.end);
            } else if !in_gutter && resp.double_clicked() {
                let word = cursor::word_at(&doc.buffer, at);
                doc.sel = Selection::new(word.start, word.end);
            } else if !in_gutter && alt && (resp.drag_started() || resp.clicked()) {
                let caret = Selection::caret(at);
                if doc.more.contains(&caret) {
                    doc.more.retain(|s| *s != caret);
                } else {
                    doc.add_caret(caret);
                }
            } else if resp.drag_started() && !in_gutter {
                doc.move_to(at, shift);
            } else if resp.dragged() && !in_gutter {
                doc.sel = Selection::new(doc.sel.anchor, at);
                doc.reveal = true;
            } else if resp.clicked() && !in_gutter {
                doc.move_to(at, shift);
            }
        }
        doc.by_mouse = resp.is_pointer_button_down_on() || resp.clicked();
        // With Ctrl held, the name under the pointer is a link to its definition.
        let mut link = None;
        let mut over = None;
        if resp.hovered()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let icon = if pos.x < gutter_x + gutter_w {
                egui::CursorIcon::Default
            } else {
                let (line, at, swatch, dots) = hit(doc, pos);
                over = doc.name_at(at).filter(|name| {
                    // Past the end of a line, the name at its end is still the nearest.
                    let view = doc.view(ui.painter(), line, &visible, p, &mono);
                    let x = |at: usize| text_left + view.x(at.saturating_sub(doc.buffer.line_to_char(line)));
                    pos.y < rows.bottom() && (x(name.start)..x(name.end)).contains(&pos.x)
                });
                if ui.input(|i| i.modifiers.matches_exact(Modifiers::COMMAND)) {
                    link = doc.name_at(at);
                }
                if dots || swatch.is_some() || link.is_some() {
                    egui::CursorIcon::PointingHand
                } else {
                    egui::CursorIcon::Text
                }
            };
            ui.ctx().set_cursor_icon(icon);
        }

        let focused = ui.memory(|m| m.has_focus(id));
        let caret_on = focused && (doc.blink_from.elapsed().as_millis() / BLINK.as_millis()).is_multiple_of(2);
        if focused {
            let since = doc.blink_from.elapsed().as_millis() % BLINK.as_millis();
            ui.ctx().request_repaint_after(BLINK - Duration::from_millis(since as u64));
        }
        let painter = ui.painter().clone();
        // Read the selection after this frame's clicks so it never lags a frame behind.
        let caret_line = doc.buffer.char_to_line(doc.sel.head);
        let sel_range = doc.sel.range();
        let more: Vec<Selection> = doc.more.clone();
        doc.update_pair();
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mut under_pointer: Vec<&Problem> = Vec::new();
        let mut over_test = None;
        let guides = if guides {
            guides::columns(doc.buffer.rope(), &shown_lines, TAB_COLUMNS)
        } else {
            Vec::new()
        };
        let around = shown_lines.iter().position(|l| *l == caret_line);
        let around = around.and_then(|row| guides::current(&guides, row));
        let tips_for = tips.places(doc, main);
        if main {
            doc.anchor_at = None;
        }
        for (at, (row, index)) in range.clone().zip(shown_lines).enumerate() {
            let row = Rect::from_min_size(pos2(rows.left(), line0_y + row as f32 * line_h()), vec2(width, line_h()));
            let y = row.center().y;
            let view = doc.view(&painter, index, &visible, p, &mono);
            let galley = &view.galley;
            let current = index == caret_line;
            if current {
                painter.rect_filled(Rect::from_x_y_ranges(clip_rect.x_range(), row.y_range()), 0.0, p.caret_line);
            }
            if doc.paused == Some(index) {
                painter.rect_filled(Rect::from_x_y_ranges(clip_rect.x_range(), row.y_range()), 0.0, p.select);
            }
            for tint in doc.tints.iter().filter(|t| t.lines.contains(&index)) {
                painter.rect_filled(Rect::from_x_y_ranges(clip_rect.x_range(), row.y_range()), 0.0, diff::color(p, tint.change));
            }
            // Selection on this line, including its line break when the selection runs past it.
            let start = doc.buffer.line_to_char(index);
            let next = if index + 1 < lines {
                doc.buffer.line_to_char(index + 1)
            } else {
                doc.buffer.len_chars() + 1
            };
            let len = doc.buffer.line_len(index);
            // Where the part of a character range on this line is drawn.
            let span = |range: &Range<usize>| {
                let x = |at: usize| view.x(at.saturating_sub(start).min(len));
                let past_end = if range.end > start + len { 7.0 } else { 0.0 };
                Rect::from_x_y_ranges(text_left + x(range.start)..=text_left + x(range.end) + past_end, row.y_range())
            };
            let words = doc.tints.iter().filter(|t| t.lines.contains(&index)).flat_map(|t| &t.words);
            for (_, word) in words.filter(|w| w.0 == index) {
                painter.rect_filled(span(&(start + word.start..start + word.end.min(len))), 2.0, p.modified.gamma_multiply(0.25));
            }
            let on_line = matches.partition_point(|m| m.end <= start);
            let on_line = matches[on_line..].iter().take_while(|m| m.start < next);
            let on_line = on_line.filter(|m| span(m).intersects(clip_rect));
            for m in on_line.clone() {
                painter.rect_filled(span(m).shrink2(vec2(0.0, 1.0)), 2.0, p.select_soft);
            }
            for sel in more.iter().map(|s| s.range()).chain([sel_range.clone()]) {
                if !sel.is_empty() && sel.start < next && sel.end > start {
                    painter.rect_filled(span(&sel), 0.0, p.select);
                }
            }
            for col in guides.get(at).into_iter().flatten() {
                let current = around.as_ref().is_some_and(|(rows, c)| c == col && rows.contains(&at));
                let color = if current { p.line_number.gamma_multiply(0.7) } else { p.line_soft };
                let x = painter.round_to_pixel_center(text_left + *col as f32 * view.advance);
                painter.vline(x, row.y_range(), Stroke::new(1.0, color));
            }
            for m in on_line {
                let color = if *m == sel_range { p.indicator } else { p.indicator.gamma_multiply(0.45) };
                painter.rect_stroke(span(m).shrink2(vec2(0.0, 1.0)), 2.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
            }
            for at in doc.pair.into_iter().flatten().filter(|at| (start..next).contains(at)) {
                let cell = span(&(at..at + 1)).shrink2(vec2(0.0, 2.0));
                painter.rect_filled(cell, 2.0, p.select_soft);
                painter.rect_stroke(cell, 2.0, Stroke::new(1.0, p.muted), egui::StrokeKind::Outside);
            }
            painter.galley(pos2(text_left + view.left, y - galley.size().y / 2.0), galley.clone(), p.text);
            let on_line = |at: &Range<usize>| (start..next).contains(&at.start) || (at.start < start && at.end > start);
            let mut waves = Vec::new();
            for (at, problem) in doc.problems.iter().filter(|q| on_line(&q.0)) {
                // Not under the indentation of a problem's later lines.
                let from = if at.start < start {
                    start + cursor::first_non_blank(&doc.buffer, index)
                } else {
                    at.start
                };
                let mut place = span(&(from..at.end.min(start + len).max(from)));
                place.max.x = place.max.x.max(place.left() + 7.0);
                if problem.unused && !current {
                    painter.rect_filled(place, 0.0, p.editor.gamma_multiply(0.45));
                }
                if problem.severity != Severity::Hint {
                    waves.push((place, problems::mark(p, problem.severity).1));
                }
                if over.is_none() && resp.hovered() && pointer.is_some_and(|pos| place.contains(pos) && pos.x > gutter_x + gutter_w) {
                    over = Some(at.clone());
                }
            }
            // On top of what is faded.
            for (place, color) in waves {
                wave(&painter, place, y + fonts::scaled(8.0).min(line_h() / 2.0 - 2.0), color);
            }
            // The worst problem that starts here.
            let starts = doc
                .problems
                .iter()
                .filter(|q| q.1.severity != Severity::Hint && (start..next).contains(&q.0.start));
            let worst = starts.clone().map(|q| q.1.severity).min().map(|s| problems::mark(p, s));
            if let Some(name) = link.as_ref().filter(|l| (start..next).contains(&l.start)) {
                painter.hline(span(name).x_range(), y + fonts::scaled(8.0).min(line_h() / 2.0 - 2.0), Stroke::new(1.0, p.text));
            }
            let folded = doc.folded.contains(&index);
            if folded {
                let dots = fold_dots(text_left + view.width, y);
                painter.rect_filled(dots, 3.0, p.hover);
                painter.text(dots.center(), egui::Align2::CENTER_CENTER, "…", mono.clone(), p.muted);
            }
            for sw in &view.swatches {
                let rect = swatch_rect(galley, sw.range.start).translate(vec2(text_left, y - galley.size().y / 2.0));
                paint_swatch(&painter, rect, sw.rgba, p);
            }
            if caret_on {
                for caret in more.iter().filter(|s| (start..next).contains(&s.head)) {
                    let x = text_left + view.x((caret.head - start).min(len));
                    let caret = Rect::from_center_size(pos2(x, y), vec2(2.0, fonts::scaled(18.0).min(line_h())));
                    painter.rect_filled(caret, 0.0, p.caret);
                }
            }
            for (place, at) in tip_at.iter_mut().zip(tips_for) {
                if let Some(at) = at.filter(|at| (start..next).contains(at) && clip_rect.y_range().contains(y)) {
                    let x = text_left + view.x((at - start).min(len));
                    *place = Some(Rect::from_x_y_ranges(x..=x, row.y_range()));
                }
            }
            if let Some(at) = doc.anchor.filter(|at| main && (start..next).contains(at) && clip_rect.y_range().contains(y)) {
                let x = text_left + view.x((at - start).min(len));
                doc.anchor_at = Some(Rect::from_x_y_ranges(x..=x, row.y_range()));
            }
            if current && main && clip_rect.y_range().contains(y) {
                let x = list.column().map(|col| text_left + view.x(col));
                name = x.map(|x| Rect::from_x_y_ranges(x..=x, row.y_range()));
            }
            if current && caret_on {
                let col = cursor::line_col(&doc.buffer, doc.sel.head).1;
                let x = text_left + view.x(col);
                let caret = Rect::from_center_size(pos2(x, y), vec2(2.0, fonts::scaled(18.0).min(line_h())));
                painter.rect_filled(caret, 0.0, p.caret);
                ui.ctx().output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        should_interrupt_composition: false,
                        rect: area,
                        cursor_rect: caret,
                    })
                });
            }

            // The gutter stays put while the text scrolls sideways under it.
            let gutter = Rect::from_x_y_ranges(gutter_x..=gutter_x + gutter_w + TEXT_PAD - 4.0, row.y_range());
            painter.rect_filled(gutter, 0.0, if current { p.caret_line } else { p.editor });
            painter.text(
                pos2(gutter_x + num_w() - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                (index + 1).to_string(),
                mono.clone(),
                match worst {
                    Some((_, color)) => color,
                    None if current => p.text,
                    None => p.line_number,
                },
            );
            if let Some((icon, color)) = worst {
                // Longer numbers need the room.
                if index < 9_999 {
                    icons::paint(ui, icon, pos2(gutter_x + 8.0, y), 12.0, color);
                }
                if pointer.is_some_and(|pos| row.y_range().contains(pos.y) && pos.x < gutter_x + num_w()) {
                    under_pointer.extend(starts.map(|q| &q.1));
                }
            }
            // Where lines are only on the other side.
            for tint in doc.tints.iter().filter(|t| t.lines.is_empty()) {
                let y = match tint.lines.start {
                    at if at == index => row.top(),
                    at if at == index + 1 && at == lines => row.bottom() - 1.0,
                    _ => continue,
                };
                painter.hline(clip_rect.x_range(), y, Stroke::new(1.0, diff::color(p, tint.change).gamma_multiply(3.0)));
            }
            if let Some(at) = doc.tests.iter().position(|t| doc.run_w() > 0.0 && t.line == index) {
                let place = Rect::from_min_size(pos2(gutter_x + num_w(), row.top()), vec2(RUN_W, line_h()));
                let hover = pointer.is_some_and(|pos| place.contains(pos)) && resp.hovered();
                if hover {
                    painter.rect_filled(place.shrink2(vec2(0.0, 2.0)), 4.0, p.hover);
                    over_test = Some(at);
                }
                let (icon, color) = match doc.went.get(at).copied().flatten() {
                    Some(How::Passed) if !hover => (Icon::Check, p.ok),
                    Some(How::Failed) if !hover => (Icon::Xc, p.error),
                    Some(How::Running) if !hover => (Icon::More, p.muted),
                    _ => (Icon::Play, p.ok),
                };
                icons::paint(ui, icon, place.center(), 15.0, color);
            }
            let mark = Rect::from_min_size(pos2(gutter_x + mark_x, row.top()), vec2(MARK_W, line_h()));
            let mark_hover = pointer.is_some_and(|pos| row.y_range().contains(pos.y) && pos.x >= mark.left() && pos.x < mark.right());
            if doc.breakpoints.contains(&index) {
                painter.circle_filled(mark.center(), 8.0, BREAKPOINT.gamma_multiply(0.18));
                painter.circle_filled(mark.center(), 6.0, BREAKPOINT);
            } else if main && doc.bulb == Some(index) {
                let fill = if mark_hover { p.hover } else { Color32::TRANSPARENT };
                painter.rect_filled(mark.shrink2(vec2(0.0, 2.0)), 4.0, fill);
                icons::paint(ui, Icon::Bulb, mark.center(), 14.0, p.modified_text);
            } else if mark_hover && !doc.read_only {
                painter.circle_filled(mark.center(), 6.0, BREAKPOINT.gamma_multiply(0.35));
            }
            if folded || (hovering && doc.folds.contains_key(&index)) {
                let chev = if folded { Icon::ChevR } else { Icon::ChevD };
                icons::paint(ui, chev, pos2(mark.right() + FOLD_W / 2.0, y), 12.0, p.faint);
            }
            let vc = mark.right() + FOLD_W;
            let bar = |color| painter.rect_filled(Rect::from_min_size(pos2(vc + 1.0, row.top()), vec2(4.0, line_h())), 1.0, color);
            match doc.marks.get(index).copied().flatten() {
                Some(LineMark::Modified) => {
                    bar(p.modified);
                }
                Some(LineMark::Added) => {
                    bar(p.added);
                }
                Some(LineMark::RemovedBelow) => {
                    let b = row.bottom();
                    let wedge = vec![pos2(vc, b - 5.0), pos2(vc + 9.0, b), pos2(vc, b + 5.0)];
                    painter.add(egui::Shape::convex_polygon(wedge, p.removed, Stroke::NONE));
                }
                None => {}
            }
            // Room for the widest line so horizontal scrolling reaches it.
            doc.widest.1 = doc.widest.1.max(view.width);
            ui.allocate_space(vec2(gutter_w + TEXT_PAD + doc.widest.1 + END_ROOM, line_h()));
        }
        // Between the numbers and the code.
        let x = gutter_x + gutter_w + TEXT_PAD - 4.0;
        painter.vline(x, clip_rect.y_range(), Stroke::new(1.0, p.muted.gamma_multiply(0.22)));
        tips.over(ui, doc, over.filter(|_| window_focused && !blocked));
        if let Some(name) = over_test.and_then(|i| doc.tests.get(i)).and_then(|t| t.names.last()) {
            resp.on_hover_text_at_pointer(format!("Run {}", name.replace(codecraft_syntax::ANY, "…")));
        } else if !under_pointer.is_empty() {
            resp.on_hover_ui_at_pointer(|ui| problems::details(ui, p, &under_pointer));
        }
    });
    doc.scroll = output.state.clamped_offset();
    doc.view = output.inner_rect.size();
    problem_strip(ui, doc, p, output.inner_rect);
    color_picker(ui, doc, id, &mut out);
    if main {
        let before = doc.buffer.revision();
        list.show(ui, doc, p, name, &mut out.error);
        after_name(doc, before, tips);
    }
    tips.show(ui, doc, p, tip_at, list.is_open());
    out.focused = ui.memory(|m| m.has_focus(id));
    out
}

/// A function that was just completed shows its parameters. `before` is the revision without it.
fn after_name(doc: &Doc, before: u64, tips: &mut Tips) {
    if doc.buffer.revision() != before && doc.sel.head > 0 && doc.buffer.char(doc.sel.head - 1) == Some('(') {
        tips.call(doc, Some('('));
    }
}

/// A wavy line under `place`, as far as that is on screen.
fn wave(painter: &egui::Painter, place: Rect, y: f32, color: Color32) {
    let shown = painter.clip_rect();
    let last = ((place.right().min(shown.right()) - place.left()) / 2.0).ceil().max(0.0) as usize;
    let first = ((shown.left() - place.left()) / 2.0).floor().max(0.0) as usize;
    let point = |i: usize| pos2(place.left() + i as f32 * 2.0, y + if i.is_multiple_of(2) { 1.0 } else { -1.0 });
    if first < last {
        painter.add(egui::Shape::line((first..=last).map(point).collect(), Stroke::new(1.2, color)));
    }
}

/// Marks on the right edge for the problems of the whole file, errors on top.
fn problem_strip(ui: &Ui, doc: &Doc, p: &Palette, area: Rect) {
    let scale = (area.height() / (doc.rows_and_room() as f32 * line_h())).min(1.0);
    for severity in [Severity::Info, Severity::Warning, Severity::Error] {
        let color = problems::mark(p, severity).1;
        let mut last = None;
        for (at, _) in doc.problems.iter().filter(|q| q.1.severity == severity) {
            let row = doc.row_of(doc.buffer.char_to_line(at.start));
            let y = (area.top() + (row as f32 + 0.5) * line_h() * scale).round();
            // Many can end up on the same spot.
            if last.replace(y) != Some(y) {
                let mark = Rect::from_center_size(pos2(area.right() - 3.0, y), vec2(6.0, 3.0));
                ui.painter().rect_filled(mark, 0.0, color);
            }
        }
    }
}

/// The "…" after a folded line whose text ends at `x`, on the row around `y`.
fn fold_dots(x: f32, y: f32) -> Rect {
    Rect::from_center_size(pos2(x + 20.0, y), vec2(24.0, line_h().min(16.0)))
}

/// The colour picker window, while one is open: each change rewrites the value in its own format.
fn color_picker(ui: &Ui, doc: &mut Doc, editor: egui::Id, out: &mut Outcome) {
    use egui::widgets::color_picker::{Alpha, color_picker_hsva_2d};
    let Some(mut pk) = doc.picker.take() else { return };
    let len = pk.text.chars().count();
    // The value changed some other way (typing, undo): the picker no longer points at it.
    if doc.buffer.slice(pk.start..pk.start + len) != pk.text {
        return;
    }
    let shown = egui::Area::new(editor.with("color-picker"))
        .order(egui::Order::Foreground)
        .fixed_pos(pk.anchor)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .show(ui, |ui| {
                    // As wide as the row of channel numbers above it.
                    ui.spacing_mut().slider_width = 200.0;
                    color_picker_hsva_2d(ui, &mut pk.hsva, Alpha::OnlyBlend)
                })
                .inner
        });
    if shown.inner {
        let new = colors::write(&pk.format, pk.hsva.to_srgba_unmultiplied());
        if new != pk.text {
            let range = pk.start..pk.start + len;
            let delta = new.chars().count() as isize - len as isize;
            let shift = |i: usize| {
                if i >= range.end { i.saturating_add_signed(delta) } else { i.min(range.start) }
            };
            doc.more.clear();
            let before = doc.sel;
            let after = Selection::new(shift(before.anchor), shift(before.head));
            // Typing-kind edits with an unchanged selection join into one undo step.
            match doc.buffer.replace(range, &new, EditKind::Typing, before, after) {
                Ok(()) => {
                    doc.sel = after;
                    pk.text = new;
                }
                Err(e) => out.error = Some(e.to_string()),
            }
            doc.sync();
        }
    }
    let (escape, pressed_outside) = ui.input(|i| {
        let outside = i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pos| !shown.response.rect.contains(pos));
        (i.key_pressed(Key::Escape), outside)
    });
    if escape || pressed_outside {
        doc.buffer.seal();
        doc.focus = true;
    } else {
        doc.picker = Some(pk);
    }
}

/// A scroll offset that keeps the caret on screen with a line around it, moving as little as possible.
fn reveal_offset(ui: &Ui, doc: &Doc, p: &Palette, mono: &egui::FontId) -> Vec2 {
    let mut off = doc.scroll;
    let (line, col) = cursor::line_col(&doc.buffer, doc.sel.head);
    let row = doc.row_of(line);
    let y = row as f32 * line_h();
    let around = if doc.by_mouse || doc.view.y < 4.0 * line_h() { 0.0 } else { line_h() };
    let last = row + 1 == doc.rows() && !doc.by_mouse;
    let below = if last { doc.room_below() as f32 * line_h() } else { around };
    if doc.jump && (y < off.y || y + line_h() > off.y + doc.view.y) {
        off.y = (y - doc.view.y / 3.0).max(0.0);
    } else if y - around < off.y {
        off.y = (y - around).max(0.0);
    } else if y + line_h() + below > off.y + doc.view.y {
        off.y = y + line_h() + below - doc.view.y;
    }
    let x = text_x() + doc.view(ui.painter(), line, &(0.0..0.0), p, mono).x(col);
    off.x = follow(x, off.x, doc.view.x - doc.run_w(), if doc.by_mouse { 2.0 } else { CARET_ROOM });
    off
}

/// How far to scroll sideways so the caret at `x` has `room` on both sides, moving as little as possible.
fn follow(x: f32, off: f32, width: f32, room: f32) -> f32 {
    let room = room.min((width - text_x()) / 3.0).max(0.0);
    let off = off.max(x + room - width);
    off.min(x - room - text_x()).max(0.0)
}

fn keyboard(ui: &mut Ui, doc: &mut Doc, clip: &mut LineClip, list: &mut Complete, tips: &mut Tips, out: &mut Outcome) {
    let events = ui.input(|i| i.events.clone());
    let page = ((doc.view.y / line_h()).floor() as isize - 1).max(1);
    for event in events {
        let before = doc.buffer.revision();
        match event {
            Event::Text(text) if !text.chars().any(char::is_control) => {
                if let Some(c) = text.chars().next() {
                    list.finish(doc, c, &mut out.error);
                }
                out.error = doc.edit(|b, s, _| ops::type_text(b, s, &text)).or(out.error.take());
                if let Some(c) = text.chars().last() {
                    list.typed(doc, c);
                    tips.typed(doc, c);
                }
            }
            Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty() => {
                out.error = doc.edit(|b, s, _| ops::type_text(b, s, &text)).or(out.error.take());
            }
            Event::Copy => {
                let (text, line) = copy(doc);
                clip.0 = line.then(|| text.clone());
                ui.ctx().copy_text(text);
            }
            Event::Cut => {
                let (text, line) = copy(doc);
                out.error = doc
                    .edit_each(line, |b, s, _| {
                        // With several selections, bare carets among them have nothing to cut.
                        if line || !s.is_empty() { ops::cut(b, s).map(|_| ()) } else { Ok(()) }
                    })
                    .or(out.error.take());
                clip.0 = line.then(|| text.clone());
                ui.ctx().copy_text(text);
            }
            Event::Paste(text) => {
                let line = clip.0.as_deref().is_some_and(|c| c.replace("\r\n", "\n") == text.replace("\r\n", "\n"));
                // As many lines as carets: one each, in order (edits run from the top down).
                let pieces: Vec<&str> = text.lines().collect();
                let mut pieces = (!doc.more.is_empty() && pieces.len() == doc.more.len() + 1).then(|| pieces.into_iter());
                out.error = doc
                    .edit(|b, s, _| match pieces.as_mut().and_then(Iterator::next) {
                        Some(piece) if line => ops::paste(b, s, &format!("{piece}\n"), true),
                        Some(piece) => ops::paste(b, s, piece, false),
                        None => ops::paste(b, s, &text, line),
                    })
                    .or(out.error.take());
            }
            Event::Key {
                key, pressed: true, modifiers, ..
            } if list.key(doc, key, modifiers, &mut out.error) => after_name(doc, before, tips),
            Event::Key { key, pressed: true, .. } if tips.key(key) => {}
            Event::Key {
                key, pressed: true, modifiers, ..
            } => key_press(doc, key, modifiers, page, out),
            _ => {}
        }
    }
}

/// What copying puts on the clipboard, a line for each selection, and whether it is whole lines
/// (nothing is selected).
fn copy(doc: &Doc) -> (String, bool) {
    if doc.more.is_empty() {
        return ops::copy(&doc.buffer, doc.sel);
    }
    let mut sels = doc.carets();
    sels.sort_by_key(|s| s.range().start);
    if sels.iter().all(|s| s.is_empty()) {
        sels.dedup_by_key(|s| doc.buffer.char_to_line(s.head));
        return (sels.iter().map(|s| ops::copy(&doc.buffer, *s).0).collect(), true);
    }
    let parts: Vec<String> = sels.iter().filter(|s| !s.is_empty()).map(|s| doc.buffer.slice(s.range())).collect();
    (parts.join(doc.buffer.line_ending()), false)
}

fn key_press(doc: &mut Doc, key: Key, m: Modifiers, page: isize, out: &mut Outcome) {
    let shift = m.shift;
    let word = m.command;
    let mut err = None;
    match key {
        _ if let Some(Command::Edit(edit)) = commands::on_key(key, m) => err = doc.run(edit),
        Key::ArrowLeft if !m.alt => doc.travel(shift, |d, s, _| match () {
            () if !shift && !s.is_empty() && !word => s.range().start,
            () if word => cursor::word_left(&d.buffer, s.head),
            () => cursor::left(&d.buffer, s.head),
        }),
        Key::ArrowRight if !m.alt => doc.travel(shift, |d, s, _| match () {
            () if !shift && !s.is_empty() && !word => s.range().end,
            () if word => cursor::word_right(&d.buffer, s.head),
            () => cursor::right(&d.buffer, s.head),
        }),
        Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown if !m.alt && !m.command => {
            let lines = match key {
                Key::ArrowUp => -1,
                Key::ArrowDown => 1,
                Key::PageUp => -page,
                _ => page,
            };
            let carets = doc.carets();
            let columns = if doc.preferred.len() == carets.len() {
                doc.preferred.clone()
            } else {
                carets.iter().map(|s| cursor::line_col(&doc.buffer, s.head).1).collect()
            };
            doc.travel(shift, |d, s, i| d.vertical(s.head, lines, columns[i]));
            if doc.more.len() + 1 == columns.len() {
                doc.preferred = columns;
            }
        }
        Key::Home => doc.travel(shift, |d, s, _| if word { 0 } else { cursor::home(&d.buffer, s.head) }),
        Key::End => doc.travel(shift, |d, s, _| if word { d.buffer.len_chars() } else { cursor::end(&d.buffer, s.head) }),
        Key::Escape => {
            doc.stops.clear();
            // First back to one caret, then to no selection.
            if !doc.more.is_empty() {
                doc.more.clear();
                doc.buffer.seal();
            } else if !doc.sel.is_empty() {
                doc.move_to(doc.sel.head, false);
            }
        }
        Key::Enter if shift && !word => err = doc.edit(ops::newline_below),
        Key::Enter => err = doc.edit(ops::newline),
        Key::Backspace => err = doc.edit(|b, s, o| ops::backspace(b, s, o, word)),
        Key::Delete => err = doc.edit(|b, s, _| ops::delete(b, s, word)),
        Key::Tab if shift => err = doc.edit_each(true, ops::outdent),
        Key::Tab if doc.next_stop() => {}
        Key::Tab => err = doc.edit_each(doc.carets().iter().any(|s| !s.is_empty()), ops::indent),
        _ => {}
    }
    if err.is_some() {
        out.error = err;
    }
}

pub fn color(p: &Palette, kind: &Kind) -> Color32 {
    let s = p.syntax;
    match kind {
        Kind::Text => s.plain,
        Kind::Keyword => s.keyword,
        Kind::String => s.string,
        Kind::Type => s.type_name,
        Kind::Number => s.number,
        Kind::Comment => s.comment,
        Kind::Function => s.function,
        Kind::Constant => s.constant,
        Kind::Punct => s.punct,
    }
}

/// Layout for a piece of a long line where every character takes exactly `advance`: wider ones (from
/// a fallback font) are scaled down to fit.
fn grid(painter: &egui::Painter, p: &Palette, text: &str, runs: Runs, font: &egui::FontId, advance: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut leading = 0.0;
    for (range, kind) in runs {
        let mut plain = String::new();
        let mut add = |text: &str, size: f32, leading: f32| {
            let font = egui::FontId::new(size, font.family.clone());
            job.append(text, leading, egui::TextFormat::simple(font, color(p, &kind)));
        };
        for c in text.get(range).unwrap_or_default().chars() {
            let c = match c {
                c if c.is_control() => ' ',
                c if c.is_ascii() || painter.fonts_mut(|f| f.has_glyph(font, c)) => c,
                // egui measures characters no font has as 0 but still draws something.
                _ => '?',
            };
            let width = if c.is_ascii() {
                advance
            } else {
                painter.fonts_mut(|f| f.glyph_width(font, c))
            };
            if (width - advance).abs() < 0.01 {
                plain.push(c);
                continue;
            }
            if !plain.is_empty() {
                add(&std::mem::take(&mut plain), font.size, std::mem::take(&mut leading));
            }
            let scale = (advance / width.max(0.01)).min(1.0);
            add(&c.to_string(), font.size * scale, leading);
            leading = advance - width * scale;
        }
        if !plain.is_empty() {
            add(&plain, font.size, std::mem::take(&mut leading));
        }
    }
    if job.sections.is_empty() {
        job.append("", 0.0, egui::TextFormat::simple(font.clone(), p.text));
    }
    job
}

/// Syntax-coloured layout for one (tab-expanded) line, with room left before each colour value for
/// its colour box, and those colours (columns are display columns).
fn highlight(p: &Palette, lang: Lang, text: &str, runs: Runs, font: &egui::FontId) -> (LayoutJob, Vec<colors::Swatch>) {
    let mut job = LayoutJob::default();
    let swatches = colors::in_runs(lang, text, &runs);
    // Split runs where a colour starts, so that piece can carry the leading space.
    let mut pieces: Vec<(Range<usize>, Kind, f32)> = Vec::with_capacity(runs.len() + swatches.len());
    for (range, kind) in runs {
        let (mut from, mut leading) = (range.start, 0.0);
        for sw in swatches.iter().filter(|sw| range.contains(&sw.bytes.start)) {
            if sw.bytes.start > from {
                pieces.push((from..sw.bytes.start, kind, leading));
            }
            (from, leading) = (sw.bytes.start, SWATCH_SPACE);
        }
        pieces.push((from..range.end, kind, leading));
    }
    for (range, kind, leading) in pieces {
        // Prose is not a variable.
        let prose = kind == Kind::Text && matches!(lang, Lang::Plain | Lang::Markdown);
        let mut format = egui::TextFormat::simple(font.clone(), if prose { p.text } else { color(p, &kind) });
        format.italics = kind == Kind::Comment;
        if let Some(piece) = text.get(range) {
            job.append(piece, leading, format);
        }
    }
    if job.sections.is_empty() {
        // An empty line still needs a height for caret placement.
        job.append("", 0.0, egui::TextFormat::simple(font.clone(), p.text));
    }
    (job, swatches)
}

/// The box for the colour starting at display column `start`, in galley coordinates.
fn swatch_rect(galley: &egui::Galley, start: usize) -> Rect {
    let x = galley.pos_from_cursor(CCursor::new(start)).min.x;
    Rect::from_center_size(pos2(x - SWATCH_SPACE / 2.0 - 1.0, galley.size().y / 2.0), Vec2::splat(SWATCH_BOX))
}

/// Paint one colour box: a checkerboard under see-through colours, and a thin outline so dark
/// colours show on a dark editor and light ones on a light editor.
fn paint_swatch(painter: &egui::Painter, rect: Rect, rgba: [u8; 4], p: &Palette) {
    let [r, g, b, a] = rgba;
    if a < 255 {
        painter.rect_filled(rect, 2.0, Color32::WHITE);
        let half = rect.width() / 2.0;
        let grey = Color32::from_gray(0xB8);
        painter.rect_filled(
            Rect::from_min_size(rect.min, Vec2::splat(half)),
            egui::CornerRadius { nw: 2, ..Default::default() },
            grey,
        );
        painter.rect_filled(
            Rect::from_min_size(rect.center(), Vec2::splat(half)),
            egui::CornerRadius { se: 2, ..Default::default() },
            grey,
        );
    }
    painter.rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(r, g, b, a));
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, p.muted.gamma_multiply(0.6)), egui::StrokeKind::Outside);
}

/// Every line without its line ending.
pub fn all_lines(rope: &codecraft_text::Rope) -> Vec<String> {
    let line = |l: codecraft_text::RopeSlice| {
        let mut text = l.to_string();
        text.truncate(text.strip_suffix('\n').map_or(text.len(), |t| t.strip_suffix('\r').unwrap_or(t).len()));
        text
    };
    rope.lines().map(line).collect()
}

pub fn expand_tabs(line: &str) -> String {
    line.replace('\t', &" ".repeat(TAB_COLUMNS))
}

/// Character column → column in the tab-expanded text.
fn display_col(line: &str, col: usize) -> usize {
    line.chars().take(col).map(|c| if c == '\t' { TAB_COLUMNS } else { 1 }).sum()
}

/// Column in the tab-expanded text → character column (a click inside a tab lands before it).
fn char_col(line: &str, display: usize) -> usize {
    let mut shown = 0;
    for (i, c) in line.chars().enumerate() {
        let w = if c == '\t' { TAB_COLUMNS } else { 1 };
        if shown + w > display {
            return if display - shown > w / 2 { i + 1 } else { i };
        }
        shown += w;
    }
    line.chars().count()
}

/// The status-bar label ("2 spaces", "Tab") and one indent level, from the first indented lines.
fn detect_indent(lines: &[String]) -> (String, String) {
    let mut tabs = 0;
    let mut widths = [0usize; 9];
    for line in lines.iter().take(2000) {
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let n = line.len() - line.trim_start_matches(' ').len();
        if n > 0 && n < line.len() && n <= 8 {
            widths[n] += 1;
        }
    }
    let spaces: usize = widths.iter().sum();
    if tabs > spaces {
        return ("Tab".into(), "\t".into());
    }
    // The smallest step most lines are a multiple of, ignoring the odd line indented by less.
    let unit = [2, 4, 3, 8]
        .into_iter()
        .find(|u| {
            let fit: usize = widths.iter().enumerate().filter(|(w, _)| *w % u == 0).map(|(_, c)| c).sum();
            spaces > 0 && widths[*u] * 20 >= spaces && fit * 10 >= spaces * 9
        })
        .unwrap_or(4);
    (format!("{unit} spaces"), " ".repeat(unit))
}

/// What has the keyboard in a view of the editor.
pub fn view_id(side: usize) -> egui::Id {
    egui::Id::unique("code-editor").with(side)
}

/// Get the keyboard when the tab asks for it, and back after a dialog or a click on a button. Returns
/// whether it has it.
pub fn take_keyboard(ui: &Ui, doc: &mut Doc, id: egui::Id, blocked: bool, main: bool) -> bool {
    let window_focused = ui.input(|i| i.focused);
    match ui.memory(egui::Memory::focused) {
        _ if blocked => {
            ui.memory_mut(|m| m.surrender_focus(id));
            // Take the keyboard back once the dialog is gone.
            doc.focus = main;
        }
        Some(f) if f == id => doc.had_focus = true,
        Some(_) => doc.had_focus = false,
        None if doc.had_focus && window_focused => doc.focus = true,
        None => {}
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if doc.focus && !blocked && ui.memory(|m| m.top_modal_layer().is_some()) {
        // A dialog that just closed still keeps the keyboard for this frame.
        ui.ctx().request_repaint();
    } else if doc.focus && !blocked {
        ui.memory_mut(|m| m.request_focus(id));
        doc.focus = false;
        doc.blink_from = Instant::now();
    }
    focused
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indent_detection() {
        let two: Vec<String> = ["a {", "  b", "    c", "  d", "}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(detect_indent(&two).0, "2 spaces");
        let four: Vec<String> = ["def f():", "    x", "        y"].iter().map(|s| s.to_string()).collect();
        assert_eq!(detect_indent(&four), ("4 spaces".into(), "    ".into()));
        let mut stray = vec!["    x".to_string(); 40];
        stray.push("  x".into());
        assert_eq!(detect_indent(&stray).0, "4 spaces");
        let tabs: Vec<String> = ["fn x() {", "\ty", "}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(detect_indent(&tabs).1, "\t");
    }

    #[test]
    fn tab_columns_map_both_ways() {
        assert_eq!(display_col("\tab", 1), 4);
        assert_eq!(display_col("\tab", 2), 5);
        assert_eq!(char_col("\tab", 5), 2);
        assert_eq!(char_col("\tab", 1), 0);
        assert_eq!(char_col("\tab", 3), 1);
        assert_eq!(char_col("ab", 9), 2);
    }

    #[test]
    fn caches_follow_edits() {
        let path = std::env::temp_dir().join(format!("codecraft-doc-{}.scss", std::process::id()));
        std::fs::write(&path, "a\n/* x\ny */\nb").unwrap();
        let mut doc = Doc::new(&path, Buffer::open(&path).unwrap());
        assert_eq!(doc.states[2], syntax::State::BlockComment);
        doc.breakpoints.insert(3);
        // Close the comment early: line 2 is no longer inside it.
        doc.sel = Selection::caret(6);
        doc.edit(|b, s, _| ops::type_text(b, s, "*/\n"));
        assert_eq!(doc.buffer.text(), "a\n/* x*/\n\ny */\nb");
        assert_eq!(doc.states.len(), 5);
        assert_eq!(doc.states[2], syntax::State::Normal);
        assert_eq!(doc.states[3], syntax::State::Normal);
        assert!(doc.breakpoints.contains(&4), "a breakpoint below moves down with its line");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn typing_in_a_place_of_a_snippet_types_in_its_copies_and_tab_goes_on() {
        let mut doc = doc("a.go", "fo");
        doc.sel = Selection::caret(2);
        let error = doc.insert_name(0..2, "for ${1:i} := 0; $1 < ${2:n}; $1++ {$0}", true, &[], false);
        assert_eq!(error, None);
        assert_eq!(doc.carets().len(), 3);
        doc.edit(|b, s, _| ops::type_text(b, s, "k"));
        assert_eq!(doc.buffer.text(), "for k := 0; k < n; k++ {}");
        assert!(doc.next_stop());
        assert_eq!((doc.carets().len(), doc.sel.range()), (1, 16..17));
        assert!(doc.next_stop());
        assert_eq!(doc.sel.range(), 24..24);
    }

    fn doc(name: &str, text: &str) -> Doc {
        let mut doc = Doc::new(Path::new(name), Buffer::from_text(text));
        restructure(&mut doc);
        doc
    }

    fn restructure(doc: &mut Doc) {
        doc.set_structure(structure(doc.tree.as_ref().map(Parsed::snapshot), doc.buffer.rope(), doc.lang));
    }

    #[test]
    fn folded_lines_leave_the_rows_and_the_caret_steps_over_them() {
        let mut d = doc("/none/a.ts", "a;\nfunction f() {\n  if (x) {\n    y;\n  }\n}\nb;\nfunction g() {\n  z;\n}");
        assert!(d.toggle_fold(2) && d.toggle_fold(1) && d.toggle_fold(7) && !d.toggle_fold(0));
        assert_eq!(d.hidden, [2..5, 8..9]);
        assert_eq!(d.rows(), 6);
        assert_eq!((0..6).map(|r| d.line_at(r)).collect::<Vec<_>>(), [0, 1, 5, 6, 7, 9]);
        assert_eq!((0..10).map(|l| d.row_of(l)).collect::<Vec<_>>(), [0, 1, 1, 1, 1, 2, 3, 4, 4, 5]);
        d.go_to(1, 0);
        assert_eq!(d.buffer.char_to_line(d.vertical(d.sel.head, 1, 0)), 5);
        // Jumping into a fold opens everything around that line, and nothing else.
        d.go_to(3, 0);
        d.unfold_caret();
        assert_eq!(d.hidden, [Range { start: 8, end: 9 }]);
        d.fold(true, false);
        assert_eq!(d.buffer.char_to_line(d.sel.head), 2);
        d.fold(true, true);
        assert_eq!(d.buffer.char_to_line(d.sel.head), 1);
        d.fold(false, true);
        assert_eq!(d.rows(), 10);
    }

    #[test]
    fn folds_follow_edits_above_them_before_the_next_pass() {
        let mut d = doc("/none/a.py", "x = 1\ndef f():\n    a\n    b\ny = 2\n");
        assert!(d.toggle_fold(1));
        d.sel = Selection::caret(0);
        d.edit(|b, s, _| ops::paste(b, s, "new\nlines\n", false));
        let before = d.hidden.clone();
        assert_eq!(before, [Range { start: 4, end: 6 }]);
        restructure(&mut d);
        assert_eq!(d.hidden, before);
        // Removing the folded function takes its fold along.
        let span = cursor::line_span(&d.buffer, 3, 5);
        d.sel = Selection::new(span.start, span.end);
        d.edit(|b, s, _| ops::delete(b, s, false));
        assert_eq!(d.buffer.text(), "new\nlines\nx = 1\ny = 2\n");
        assert!(d.hidden.is_empty());
    }

    #[test]
    fn problems_stay_with_their_text() {
        let mut doc = doc("a.rs", "// 😀 bad\nlet x = 1;\n");
        let problem = |start, end, message: &str| Problem {
            start,
            end,
            severity: Severity::Error,
            message: message.to_owned(),
            source: String::new(),
            unused: false,
            raw: serde_json::Value::Null,
        };
        let (x, bad) = (problem((1, 4), (1, 5), "x"), problem((0, 6), (0, 9), "bad"));
        doc.set_problems(vec![x.clone(), bad, problem((9, 0), (9, 4), "past the end")]);
        let texts = |doc: &Doc| doc.problems.iter().map(|q| doc.buffer.slice(q.0.clone())).collect::<Vec<_>>();
        assert_eq!(texts(&doc), ["bad", "x", ""]);
        assert_eq!(doc.step_problem(false).as_deref(), Some("bad"));
        assert_eq!(doc.step_problem(false).as_deref(), Some("x"));
        assert_eq!(doc.step_problem(true).as_deref(), Some("bad"));
        assert_eq!(doc.step_problem(true).as_deref(), Some("past the end"));
        doc.sel = Selection::caret(0);
        doc.edit(|b, s, _| ops::type_text(b, s, "new "));
        assert_eq!(texts(&doc), ["bad", "x", ""]);
        doc.go_to_problem(&x);
        assert_eq!(cursor::line_col(&doc.buffer, doc.sel.head), (1, 4));
        doc.edit(|b, s, _| ops::delete(b, s, false));
        assert_eq!(texts(&doc), ["bad", ""], "its text is gone");
    }

    #[test]
    fn brackets_at_the_caret_find_their_partner() {
        // `|` is the caret; positions are in the text without it.
        let check = |name: &str, text: &str, want: Option<[usize; 2]>| {
            let mut d = doc(name, &text.replace('|', ""));
            d.sel = Selection::caret(text.chars().position(|c| c == '|').unwrap());
            d.update_pair();
            assert_eq!(d.pair, want, "{name} {text:?}");
        };
        check("/none/a.rs", "f|(a(1), \")\", ')')", Some([1, 16]));
        check("/none/a.rs", "é {\n\t// }\n\tx\n}|", Some([13, 2]));
        check("/none/a.rs", "\"|(a)\"", None);
        // Without a tree.
        check("/none/a.scss", "a |{\n\tb: c(\"}\"); /* } */\n}", Some([2, 24]));
        check("/none/a.scss", "/* |(a) */", None);
        check("/none/a.rs", "f|(a", None);
        // Outside of one pair and inside another.
        check("/none/a.rs", "(|(a))", Some([1, 3]));
        check("/none/a.txt", "(see [1]|)", Some([7, 5]));
        check("/none/a.ts", "é(`${a}|)`)", Some([6, 4]));
        // Broken code.
        check("/none/a.ts", "if |(a { } ) ] (", Some([3, 10]));

        let mut d = doc("/none/a.rs", "f(a) + 1");
        d.sel = Selection::caret(1);
        d.jump_to_pair();
        assert_eq!(d.sel, Selection::caret(4));
        d.jump_to_pair();
        assert_eq!(d.sel, Selection::caret(1));
    }

    #[test]
    fn lexer_states_come_out_right_however_the_work_is_split() {
        let finish = |d: &mut Doc| {
            while d.stale < d.states.len() {
                d.lex(Duration::ZERO);
            }
        };
        let mut d = doc("/none/a.scss", &"a\n/* b\nc */ d\n\"e\nf\" /*\n*/\n".repeat(60));
        let mut random = 7usize;
        for round in 0..300 {
            random = (random * 1_103_515_245 + 12_345) % (1 << 31);
            let at = random % (d.buffer.len_chars() - 40);
            let new = ["/*", "*/", "\n", "\"", "x\ny /*\n"][round % 5];
            d.buffer.replace(at..at + (round % 4) * 3, new, EditKind::Other, d.sel, d.sel).unwrap();
            for c in d.buffer.take_changes() {
                d.states_changed(&c);
            }
            // Often leaves the pass unfinished.
            d.lex(Duration::ZERO);
            if round % 7 == 0 {
                finish(&mut d);
                let mut fresh = doc("/none/a.scss", &d.buffer.text());
                finish(&mut fresh);
                assert_eq!(d.states, fresh.states, "round {round}");
            }
        }
    }

    #[test]
    fn pictures_have_no_text_to_save() {
        let path = std::env::temp_dir().join(format!("codecraft-media-{}.png", std::process::id()));
        std::fs::write(&path, b"picture").unwrap();
        let mut d = Doc::media(&path);
        d.check_disk().unwrap();
        assert!(d.is_gone() && !d.is_missing() && !d.buffer.is_modified());
        std::fs::remove_file(&path).unwrap();
        d.check_disk().unwrap();
        assert!(d.is_gone() && d.is_missing());
    }

    #[test]
    fn long_lines_sit_on_a_grid() {
        let d = doc("/none/a.js", &format!("f('{}');\té漢 end\nshort", "x".repeat(LONG_LINE_WIDE)));
        assert!(d.is_long(0) && !d.is_long(1));
        let ctx = egui::Context::default();
        let font = egui::FontId::monospace(13.5);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let p = &codecraft_theme::DARK;
            let end = d.view(ui.painter(), 0, &(0.0..0.0), p, &font).width;
            let view = d.view(ui.painter(), 0, &(end - 400.0..end + 400.0), p, &font);
            assert!(view.galley.text().ends_with("x'); é? end"));
            let drawn = view.left + view.galley.size().x;
            assert!((drawn - end).abs() < 1.0, "{drawn} {end}");
            assert_eq!(view.col(view.x(20_010) + 1.0), 20_010);
            assert_eq!(view.col(f32::MAX), d.buffer.line_len(0));
        });
        // egui checks in debug builds that textures were dealt with.
        out.textures_delta.clear();
    }

    /// How long opening, typing and scrolling take on large files:
    /// `cargo test --release -p codecraft -- --ignored --nocapture`
    #[test]
    #[ignore = "timing, run by hand"]
    fn timing_on_large_files() {
        let ts = "export function load(id: string) {
  if (id) {
    return db.get(`a ${id}`, { x: 1, y: [1, 2] });
  }
}
";
        let rs = "pub fn load(id: &str) -> Row {
    if id.is_empty() {
        return db.get(\"a\", Row { x: 1 });
    }
}
";
        let files = [
            ("50k lines of TypeScript", "/none/a.ts", ts.repeat(10_000)),
            ("50k lines of Rust", "/none/a.rs", rs.repeat(10_000)),
            (
                "50k lines of CSS",
                "/none/a.scss",
                "a {\n  color: #fff;\n  /* b */\n  margin: 0 1px;\n}\n".repeat(10_000),
            ),
            (
                "a 400k-line log",
                "/none/a.txt",
                "2026-12-06 12:00:00 INFO request served in 12 ms
"
                .repeat(400_000),
            ),
            (
                "a 1 MB line of JSON",
                "/none/a.json",
                format!("[{}0]", "{\"id\":1,\"name\":\"x\"},".repeat(45_000)),
            ),
            ("a 1 MB line of JavaScript", "/none/a.js", "function a(b){return b+1}".repeat(40_000)),
        ];
        for (name, path, text) in files {
            println!("{name}");
            let buffer = Buffer::from_text(&text);
            let start = Instant::now();
            let mut doc = Doc::new(Path::new(path), buffer);
            println!("  open            {:>8.1?}", start.elapsed());
            let ctx = egui::Context::default();
            let mut clip = LineClip::default();
            let mut frame = |doc: &mut Doc, events: Vec<Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))),
                    events,
                    ..Default::default()
                };
                let start = Instant::now();
                let mut out = ctx.run_ui(input, |ui| {
                    show(
                        ui,
                        doc,
                        &codecraft_theme::DARK,
                        &mut clip,
                        &mut Complete::default(),
                        &mut Tips::default(),
                        &[],
                        true,
                        false,
                        true,
                    );
                });
                let took = start.elapsed();
                out.textures_delta.clear();
                took
            };
            println!("  first frame     {:>8.1?}", frame(&mut doc, vec![]));
            let settle = |doc: &mut Doc, frame: &mut dyn FnMut(&mut Doc, Vec<Event>) -> Duration| {
                let end = Instant::now() + Duration::from_millis(1500);
                let mut worst = Duration::ZERO;
                while Instant::now() < end {
                    worst = worst.max(frame(doc, vec![]));
                    std::thread::sleep(Duration::from_millis(5));
                }
                worst
            };
            println!("  worst settling  {:>8.1?}", settle(&mut doc, &mut frame));
            println!("  idle frame      {:>8.1?}", frame(&mut doc, vec![]));
            doc.go_to(doc.buffer.len_lines() / 2, 0);
            println!("  jump to middle  {:>8.1?}", frame(&mut doc, vec![]).max(frame(&mut doc, vec![])));
            let keys: Vec<Duration> = (0..20).map(|_| frame(&mut doc, vec![Event::Text("x".into())])).collect();
            println!("  worst keypress  {:>8.1?}", keys.iter().max().unwrap());
            let open = frame(&mut doc, vec![Event::Text("/".into()), Event::Text("*".into())]);
            println!("  open a comment  {open:>8.1?}");
            // Something to compare with, as if it was committed.
            let head = text.lines().enumerate().filter(|(i, _)| i % 7 != 0).map(|(_, l)| l.to_owned()).collect();
            let start = Instant::now();
            doc.set_head(Some(head));
            println!("  compare to head {:>8.1?}", start.elapsed());
            println!("  worst settling  {:>8.1?}", settle(&mut doc, &mut frame));
            doc.fold(true, true);
            println!("  all folded      {:>8.1?}", frame(&mut doc, vec![]).max(frame(&mut doc, vec![])));
        }
    }

    #[test]
    fn cached_colours_match_each_line_on_its_own_with_tabs_expanded() {
        let text = "\tconst é = `a\r\n\tb ${c}`; // x\r\n\r\nlast()";
        let mut d = doc("/none/a.ts", text);
        let runs = |d: &Doc| {
            let line = |i| {
                let text = d.buffer.line(i).unwrap();
                let shown = expand_tabs(&text);
                let runs = d.line_runs(i, &text, &shown);
                assert_eq!(runs.last().map_or(0, |(r, _)| r.end), shown.len());
                runs
            };
            (0..4).map(line).collect::<Vec<_>>()
        };
        let alone = runs(&d);
        d.color_lines(&[0, 1, 2, 3]);
        assert_eq!(d.runs.len(), 4);
        assert_eq!(runs(&d), alone);
    }

    #[test]
    fn typing_at_the_end_of_a_long_line_scrolls_evenly() {
        let (width, letter) = (500.0, 8.0);
        let mut off = 0.0;
        for n in 0..200 {
            let x = text_x() + n as f32 * letter;
            let next = follow(x, off, width, CARET_ROOM);
            assert!(next >= off && next - off <= letter, "{off} to {next}");
            assert!(next + width <= x + END_ROOM || next == 0.0, "past the end of the line");
            off = next;
        }
        assert!(off > 0.0);
        // Back to the start, also in a view that has hardly any room.
        assert_eq!(follow(text_x(), off, width, CARET_ROOM), 0.0);
        assert_eq!(follow(text_x(), off, text_x(), CARET_ROOM), 0.0);
    }
}
