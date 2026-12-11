//! Code completion: the list of names under the caret. The language server fills it, or `words` when that
//! can't. It belongs to the view with the keyboard, and closes when the caret leaves the name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_lsp::{Event, Item, ItemKind, Items, Span};
use codecraft_syntax::{Kind as Colour, Lang};
use codecraft_text::cursor;
use codecraft_theme::Palette;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::docs::{self, paragraphs};
use crate::editor::Doc;
use crate::fit::{Fit, fit};
use crate::icons;
use crate::index::{self, Index};
use crate::servers::Servers;
use crate::setup::Kind;
use crate::snippets::{self, is_snippet};
use crate::words::{self, part};

/// A server that takes longer than this is helped out with the names we know ourselves.
const PATIENCE: Duration = Duration::from_millis(500);
/// Documentation shows once a row has been picked for this long.
const DOCS_DELAY: Duration = Duration::from_millis(500);
/// The server is asked for it after this long, so not for every row on the way to another.
const MORE_DELAY: Duration = Duration::from_millis(40);
const ROWS: usize = 10;
const ROW_H: f32 = 24.0;
const FOOT_H: f32 = 22.0;
const MIN_W: f32 = 300.0;
const MAX_W: f32 = 620.0;
const DOCS_W: f32 = 400.0;
const DOCS_H: f32 = 260.0;
/// Typing one of these puts the picked name in first, when the user went through the list for it.
const FINISH: [char; 4] = ['.', ',', ';', '('];

/// A question to send, and the character that led to it unless that is part of a name.
struct Ask(Option<char>);

struct Hit {
    /// Its place in the list.
    item: usize,
    /// The characters of the label to highlight.
    marks: Vec<usize>,
}

#[derive(Default)]
struct List {
    items: Vec<Item>,
    /// Ask again with every letter.
    incomplete: bool,
    /// What was typed when it was asked for.
    typed: String,
    server: Option<Kind>,
}

/// The list for one name.
struct Open {
    path: PathBuf,
    /// Where the name starts, and the line before it, to notice when the caret or text went elsewhere.
    line: usize,
    col: usize,
    before: String,
    /// What is typed of it.
    typed: String,
    /// Asked for by the user, rather than opened by typing.
    asked: bool,
    /// The question a server has, since when, and what was typed then.
    waiting: Option<(Kind, u64, Instant, String)>,
    /// The same for our own names.
    words: Option<(mpsc::Receiver<Vec<Item>>, String)>,
    /// The server couldn't answer.
    failed: bool,
    list: Option<List>,
    /// Came too late: used from the next letter on, so rows don't move under the user's finger.
    late: Option<List>,
    hits: Vec<Hit>,
    /// `hits` is out of date.
    stale: bool,
    picked: usize,
    picked_at: Instant,
    /// The user went through the list.
    moved: bool,
    reveal: bool,
    scroll: f32,
    width: f32,
    /// Items the server told more about, by place in the list, and the one it was asked about.
    more: HashMap<usize, Item>,
    asking: Option<(u64, usize)>,
    /// The snippets that go in every list here.
    snippets: Vec<Item>,
    /// Only those: no server or index is asked.
    only_snippets: bool,
}

#[derive(Default)]
pub struct Complete {
    open: Option<Open>,
    ask: Option<Ask>,
    /// A question that isn't needed any more.
    forget: Option<(Kind, u64)>,
    /// Characters the server of the open file wants to be asked after.
    after: String,
    /// The import for a name that is already in has to be asked for: at which server, for which file, and
    /// the line of the name.
    need: Option<(Kind, Item, PathBuf, usize)>,
    /// The same, asked for.
    import: Option<(Kind, u64, PathBuf, usize)>,
}

/// The line of the name at the caret, the column it starts at, the line up to there, and what is typed of it.
fn name_start(doc: &Doc) -> (usize, usize, String, String) {
    let (line, col) = cursor::line_col(&doc.buffer, doc.sel.head);
    let lang = doc.lang_at_caret();
    let start = doc.buffer.line_to_char(line);
    let text: Vec<char> = doc.buffer.slice(start..start + col).chars().collect();
    let from = text.iter().rposition(|c| !part(lang, *c)).map_or(0, |i| i + 1);
    (line, from, text[..from].iter().collect(), text[from..].iter().collect())
}

/// How many characters of `text` are in its first `units` UTF-16 units.
pub fn chars_in(text: &str, units: u32) -> usize {
    let mut at = 0;
    let fits = |c: &char| {
        at += c.len_utf16() as u32;
        at <= units
    };
    text.chars().take_while(fits).count()
}

/// Whether our own names may show without being asked for: in code, after at least a letter.
fn words_help(doc: &Doc, typed: &str) -> bool {
    let lang = !matches!(doc.lang_at_caret(), Lang::Plain | Lang::Markdown | Lang::Html | Lang::Xml | Lang::Json);
    lang && !typed.is_empty() && doc.colour_before_caret() != Some(Colour::String)
}

impl Complete {
    pub fn is_open(&self) -> bool {
        self.open.as_ref().is_some_and(Open::shows)
    }

    /// The column the list hangs under.
    pub fn column(&self) -> Option<usize> {
        self.open.as_ref().map(|o| o.col)
    }

    pub fn close(&mut self) {
        self.ask = None;
        if let Some((kind, id, ..)) = self.open.take().and_then(|o| o.waiting) {
            self.forget = Some((kind, id));
        }
    }

    fn start(&mut self, doc: &Doc, asked: bool, typed: Option<char>) {
        self.close();
        if let Some(path) = doc.path() {
            self.open = Some(Open::new(doc, path.to_path_buf(), asked));
            self.ask = Some(Ask(typed));
        }
    }

    /// The user wants the list.
    pub fn request(&mut self, doc: &Doc) {
        if doc.sel.is_empty() {
            self.start(doc, true, None);
        }
    }

    /// The user wants a list of only the snippets.
    pub fn request_snippets(&mut self, doc: &Doc) {
        self.close();
        let Some(path) = doc.path().filter(|_| doc.sel.is_empty()) else { return };
        let mut open = Open::new(doc, path.to_path_buf(), true);
        open.only_snippets = true;
        open.snippets = snippets::for_lang(doc.lang_at_caret());
        let typed = open.typed.clone();
        open.set(List { typed, ..List::default() });
        open.sift(doc);
        self.open = Some(open);
    }

    /// A character was typed into `doc`.
    pub fn typed(&mut self, doc: &Doc, c: char) {
        self.refresh(doc);
        if self.open.is_some() || !doc.sel.is_empty() || doc.colour_before_caret() == Some(Colour::Comment) {
            return;
        }
        if part(doc.lang_at_caret(), c) {
            if !name_start(doc).3.starts_with(char::is_numeric) {
                self.start(doc, false, None);
            }
        } else if c != ' ' && self.after.contains(c) {
            // A quote that opens something has its partner after it.
            if !matches!(c, '"' | '\'' | '`') || doc.buffer.char(doc.sel.head) == Some(c) {
                self.start(doc, false, Some(c));
            }
        }
    }

    /// Follow the caret and the text: close when they left the name, and fit the list to what is typed.
    pub fn refresh(&mut self, doc: &Doc) {
        let Some(open) = &mut self.open else { return };
        let (line, col, before, typed) = name_start(doc);
        if doc.path() != Some(&open.path) || !doc.sel.is_empty() || (line, col) != (open.line, open.col) || before != open.before {
            return self.close();
        }
        if typed != open.typed {
            // Deleting the last letter ends a list that a letter opened.
            if typed.is_empty() && !open.asked && open.list.as_ref().is_some_and(|l| !l.typed.is_empty()) {
                return self.close();
            }
            open.typed = typed;
            open.stale = true;
            if let Some(late) = open.late.take() {
                open.set(late);
            }
            if !open.only_snippets && open.list.as_ref().is_some_and(|l| l.is_old(&open.typed)) {
                self.ask = Some(Ask(None));
            }
        }
        if open.stale && open.list.is_some() {
            open.sift(doc);
            let over = open.hits.is_empty() && !open.asked && self.ask.is_none() && !open.is_waiting();
            if over || open.is_done(doc) {
                self.close();
            }
        }
    }

    /// Talk to the language server and the index. `doc` is the file with the keyboard.
    pub fn tick(&mut self, answers: Vec<(Kind, Event)>, doc: Option<&mut Doc>, servers: &Servers, index: &Index, ctx: &egui::Context) {
        let Some(doc) = doc else { return self.close() };
        self.after = servers.completes(doc).map(|c| c.after.clone()).unwrap_or_default();
        for (kind, event) in answers {
            match event {
                Event::Items(id, found) => self.answered(kind, id, found, servers.is_busy(kind)),
                Event::Item(id, item) => {
                    if let Some((_, _, path, line)) = self.import.take_if(|i| (i.0, i.1) == (kind, id)) {
                        if doc.path() == Some(&path) {
                            doc.add_import(&item.extra, line);
                        }
                    } else if let Some(open) = &mut self.open
                        && let Some((_, at)) = open.asking.take_if(|a| a.0 == id)
                    {
                        open.more.insert(at, *item);
                    }
                }
                _ => {}
            }
        }
        if let Some((kind, id)) = self.forget.take() {
            servers.forget(kind, id);
        }
        if let Some((kind, item, path, line)) = self.need.take()
            && let Some(id) = servers.resolve(kind, &item)
        {
            self.import = Some((kind, id, path, line));
        }
        let ask = self.ask.take();
        let Some(open) = &mut self.open else { return };
        if let Some(Ask(typed)) = ask {
            if let Some((kind, id, ..)) = open.waiting.take() {
                servers.forget(kind, id);
            }
            match servers.complete(doc, typed) {
                Some((kind, id)) => open.waiting = Some((kind, id, Instant::now(), open.typed.clone())),
                None => open.failed = true,
            }
        }
        if std::mem::take(&mut open.failed) {
            if !open.asked && !words_help(doc, &open.typed) {
                return self.close();
            }
            open.find_words(doc, index, ctx);
        }
        if let Some((_, _, since, _)) = &open.waiting
            && open.list.is_none()
            && open.words.is_none()
            && words_help(doc, &open.typed)
        {
            let left = PATIENCE.saturating_sub(since.elapsed());
            if left.is_zero() {
                open.find_words(doc, index, ctx);
            } else {
                ctx.request_repaint_after(left);
            }
        }
        if let Some(Ok(items)) = open.words.as_ref().map(|w| w.0.try_recv())
            && let Some((_, typed)) = open.words.take()
        {
            open.set(List {
                items,
                typed,
                ..List::default()
            });
        }
        open.ask_more(servers, ctx);
    }

    /// The server answered. One that is still getting ready may not know much yet.
    fn answered(&mut self, kind: Kind, id: u64, found: Option<Items>, busy: bool) {
        let Some(open) = &mut self.open else { return };
        let Some((.., typed)) = open.waiting.take_if(|w| (w.0, w.1) == (kind, id)) else {
            return;
        };
        let Some(found) = found.filter(|f| !busy || !f.list.is_empty()) else {
            open.failed = open.list.is_none() && open.words.is_none();
            return;
        };
        let list = List {
            items: found.list,
            incomplete: found.incomplete,
            typed,
            server: Some(kind),
        };
        if list.is_old(&open.typed) {
            self.ask = Some(Ask(None));
        }
        open.words = None;
        // Our own names are on screen: leave them there until the next letter.
        if !open.hits.is_empty() && open.list.as_ref().is_some_and(|l| l.server.is_none()) {
            open.late = Some(list);
        } else {
            open.set(list);
        }
    }

    /// Give the list a key. Returns whether it used it.
    pub fn key(&mut self, doc: &mut Doc, key: Key, m: Modifiers, error: &mut Option<String>) -> bool {
        self.refresh(doc);
        let Some(open) = self.open.as_mut().filter(|o| o.shows() && m.is_none()) else {
            return false;
        };
        if key == Key::Escape {
            self.close();
            return true;
        }
        let count = open.hits.len();
        let Some(last) = count.checked_sub(1) else { return false };
        let to = match key {
            Key::ArrowDown => (open.picked + 1) % count,
            Key::ArrowUp => (open.picked + last) % count,
            Key::PageDown => (open.picked + ROWS - 1).min(last),
            Key::PageUp => open.picked.saturating_sub(ROWS - 1),
            Key::Enter | Key::Tab => {
                *error = self.accept(doc, key == Key::Tab, None).or(error.take());
                return true;
            }
            _ => return false,
        };
        open.pick(to);
        open.reveal = true;
        true
    }

    /// Put the picked name in when `c` is about to be typed after the user went through the list.
    pub fn finish(&mut self, doc: &mut Doc, c: char, error: &mut Option<String>) {
        self.refresh(doc);
        if FINISH.contains(&c) && self.open.as_ref().is_some_and(|o| o.moved && !o.hits.is_empty()) {
            *error = self.accept(doc, false, Some(c)).or(error.take());
        }
    }

    /// Put the picked name in. With `rest` it replaces the rest of the word too. `next` is typed after it.
    fn accept(&mut self, doc: &mut Doc, rest: bool, next: Option<char>) -> Option<String> {
        let open = self.open.take()?;
        if let Some((kind, id, ..)) = &open.waiting {
            self.forget = Some((*kind, *id));
        }
        self.ask = None;
        let (at, list) = (open.hits.get(open.picked)?.item, open.list?);
        let item = list.items.get(at)?;
        let known = open.more.get(&at);
        let lang = doc.lang_at_caret();
        let line_start = doc.buffer.line_to_char(open.line);
        let head = doc.sel.head;
        let after = doc.buffer.slice(head..line_start + doc.buffer.line_len(open.line));
        let word = after.chars().take_while(|c| part(lang, *c)).count();
        let (start, past) = match &item.range {
            Some((insert, replace)) => {
                let start = line_start + chars_in(&doc.buffer.slice(line_start..head), insert.0.1);
                // Columns are from when the server was asked. What comes after the caret is still the same.
                let asked = (open.before.encode_utf16().count() + list.typed.encode_utf16().count()) as u32;
                let past = |span: &Span| chars_in(&after, span.1.1.saturating_sub(asked));
                (start, past(if rest { replace } else { insert }))
            }
            None => (line_start + open.col, if rest { word } else { 0 }),
        };
        // Enter leaves the rest of the word alone, but not a quote the new text brings along.
        let past = if !rest && past <= word { 0 } else { past };
        let end = head + past;
        let mut text = item.text.clone();
        let mut snippet = item.snippet;
        if next == Some('(') {
            // Its own brackets are about to be typed.
            let dot = text.len() - bare(&text).len();
            let name = bare(&text).find(|c| !part(lang, c)).unwrap_or(text.len() - dot);
            text.truncate(dot + name);
            snippet = false;
        } else if !snippet && wants_brackets(doc, item, start, end) {
            snippet = !known.is_some_and(|k| takes_nothing(k, bare(&item.text)));
            text.push_str(if snippet { "($1)$0" } else { "()" });
        } else if snippet && text.ends_with("($0)") {
            // So that Tab goes out of the brackets.
            text.truncate(text.len() - 4);
            text.push_str("($1)$0");
        }
        let extra = known.map(|k| &k.extra).filter(|e| !e.is_empty()).unwrap_or(&item.extra);
        let result = doc.insert_name(start..end, &text, snippet, extra, next.is_some());
        // The server wants to be asked what comes next, such as the value of a CSS property.
        if next.is_none() && item.raw["command"]["command"] == "editor.action.triggerSuggest" {
            self.start(doc, false, None);
        }
        if known.is_none()
            && extra.is_empty()
            && !is_snippet(item)
            && let Some(kind) = list.server
        {
            self.need = Some((kind, item.clone(), open.path, open.line));
        }
        result
    }

    /// Draw the list. `name` is where the name starts on screen, as high as its line.
    pub fn show(&mut self, ui: &Ui, doc: &mut Doc, p: &Palette, name: Option<Rect>, error: &mut Option<String>) {
        self.refresh(doc);
        // The only answer to a question goes in right away.
        if self.open.as_ref().is_some_and(Open::is_only) {
            *error = self.accept(doc, false, None).or(error.take());
        }
        if self.ask.is_some() || self.need.is_some() || self.forget.is_some() {
            ui.ctx().request_repaint();
        }
        let Some(open) = self.open.as_mut().filter(|o| o.shows()) else { return };
        let Some(name) = name else { return self.close() };
        let (list, accepted) = open.draw(ui, p, name);
        let docs = open.draw_docs(ui, p, doc.lang, list);
        let pressed = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if accepted {
            *error = self.accept(doc, false, None).or(error.take());
            doc.focus = true;
            ui.ctx().request_repaint();
        } else if pressed.is_some_and(|pos| !list.contains(pos) && !docs.is_some_and(|d| d.contains(pos))) {
            self.close();
        }
    }
}

/// The name without the dot that TypeScript's server puts in again with it.
fn bare(text: &str) -> &str {
    text.trim_start_matches(['?', '.'])
}

/// Whether a function gets brackets: not when it has them, is only named, or is a tag.
fn wants_brackets(doc: &Doc, item: &Item, start: usize, end: usize) -> bool {
    let lang = doc.lang_at_caret();
    let code = matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Python | Lang::Rust);
    if !code || !item.kind.is_callable() || !bare(&item.text).chars().all(|c| part(lang, c)) || doc.buffer.char(end) == Some('(') {
        return false;
    }
    let line = doc.buffer.line_to_char(doc.buffer.char_to_line(start));
    let before = doc.buffer.slice(line..start);
    let first = before.trim_start();
    let named = ["import ", "import{", "from ", "use ", "pub use ", "export {", "def ", "function ", "fn "];
    let named = !first.contains('(') && named.iter().any(|n| first.starts_with(n));
    let tag = matches!(lang, Lang::Tsx | Lang::JavaScript) && ["<", "</", "={"].iter().any(|t| before.ends_with(t));
    !named && !tag && !before.ends_with('@')
}

/// Whether the function in `item` is known to have no parameters.
fn takes_nothing(item: &Item, name: &str) -> bool {
    let call = format!("{name}(");
    let after = [&item.detail, &item.docs].into_iter().find_map(|text| Some(text.split_once(&call)?.1));
    after.is_some_and(|a| a.trim_start().starts_with(')') && !a.contains("overload"))
}

impl List {
    /// Whether it has to be asked for again now that `typed` is there.
    fn is_old(&self, typed: &str) -> bool {
        self.typed != typed && (self.incomplete || !typed.starts_with(&self.typed))
    }
}

impl Open {
    fn new(doc: &Doc, path: PathBuf, asked: bool) -> Open {
        let (line, col, before, typed) = name_start(doc);
        // Not after a dot, where a member goes.
        let member = before.ends_with('.') || before.ends_with("::") || before.ends_with("->");
        let snippets = if member { Vec::new() } else { snippets::for_lang(doc.lang_at_caret()) };
        Open {
            path,
            line,
            col,
            before,
            typed,
            asked,
            waiting: None,
            words: None,
            failed: false,
            list: None,
            late: None,
            hits: Vec::new(),
            stale: false,
            picked: 0,
            picked_at: Instant::now(),
            moved: false,
            reveal: true,
            scroll: 0.0,
            width: MIN_W,
            more: HashMap::new(),
            asking: None,
            snippets,
            only_snippets: false,
        }
    }

    fn is_waiting(&self) -> bool {
        self.waiting.is_some() || self.words.is_some() || self.failed
    }

    /// There is something to see, if only that nothing was found.
    fn shows(&self) -> bool {
        self.list.is_some() && (!self.hits.is_empty() || (self.asked && !self.is_waiting()))
    }

    /// The user asked, nothing was typed since, and there is one answer.
    fn is_only(&self) -> bool {
        let fresh = self.list.as_ref().is_some_and(|l| l.typed == self.typed);
        self.asked && fresh && !self.moved && !self.is_waiting() && self.hits.len() == 1
    }

    /// The only name that fits is already there, with nothing to add to it.
    fn is_done(&self, doc: &Doc) -> bool {
        let (1, Some(item)) = (self.hits.len(), self.picked_item()) else {
            return false;
        };
        let start = doc.sel.head.saturating_sub(self.typed.chars().count());
        !self.asked && !self.typed.is_empty() && item.text == self.typed && item.from.is_empty() && !wants_brackets(doc, item, start, doc.sel.head)
    }

    fn picked_item(&self) -> Option<&Item> {
        self.list.as_ref()?.items.get(self.hits.get(self.picked)?.item)
    }

    fn pick(&mut self, to: usize) {
        self.picked = to;
        self.moved = true;
        self.picked_at = Instant::now();
    }

    /// Take a new list. A name the user went to stays picked.
    fn set(&mut self, mut list: List) {
        list.items.extend(self.snippets.iter().cloned());
        let picked = self.picked_item().filter(|_| self.moved).map(|i| i.label.clone());
        let same = picked.and_then(|label| list.items.iter().position(|i| i.label == label));
        self.hits = same.map(|item| Hit { item, marks: Vec::new() }).into_iter().collect();
        self.moved = same.is_some();
        self.picked = 0;
        self.list = Some(list);
        self.stale = true;
        self.more.clear();
        self.asking = None;
    }

    /// Look for names ourselves.
    fn find_words(&mut self, doc: &Doc, index: &Index, ctx: &egui::Context) {
        let question = words::Question {
            text: doc.buffer.rope().clone(),
            lang: doc.lang_at_caret(),
            path: index::relative(index.root(), &self.path).replace('\\', "/"),
            typed: self.typed.clone(),
            at: doc.sel.head,
            member: self.before.ends_with('.'),
        };
        let (tx, rx) = mpsc::channel();
        let (project, ctx) = (index.project(), ctx.clone());
        codecraft_text::background::run(move || {
            let _ = tx.send(question.answer(&project.model));
            ctx.request_repaint();
        });
        self.words = Some((rx, self.typed.clone()));
    }

    /// Ask the server for the rest of the picked item: its documentation and import.
    fn ask_more(&mut self, servers: &Servers, ctx: &egui::Context) {
        let Some(kind) = self.list.as_ref().and_then(|l| l.server) else { return };
        let Some(at) = self.hits.get(self.picked).map(|h| h.item) else { return };
        if self.stale || self.more.contains_key(&at) || self.asking.is_some_and(|a| a.1 == at) {
            return;
        }
        let left = MORE_DELAY.saturating_sub(self.picked_at.elapsed());
        if !left.is_zero() {
            return ctx.request_repaint_after(left);
        }
        let Some(item) = self.picked_item() else { return };
        let asked = if is_snippet(item) { None } else { servers.resolve(kind, item) };
        match asked {
            Some(id) => self.asking = Some((id, at)),
            // This is all there is.
            None => {
                let item = item.clone();
                self.more.insert(at, item);
            }
        }
    }

    /// Find and order what fits the typed text.
    fn sift(&mut self, doc: &Doc) {
        self.stale = false;
        let Some(list) = &self.list else { return };
        let keep = self.hits.get(self.picked).map(|h| h.item).filter(|_| self.moved);
        let line = format!("{}{}", self.before, self.typed);
        let in_string = doc.colour_before_caret() == Some(Colour::String);
        // Most items start at the same place.
        let mut last = (u32::MAX, "");
        let mut found: Vec<(Fit, bool, Hit)> = Vec::new();
        for (i, item) in list.items.iter().enumerate() {
            // Servers put every word of the file in there.
            if in_string && item.kind == ItemKind::Text && list.server.is_some() {
                continue;
            }
            // A list that opened by itself, before a letter, has no snippets.
            if is_snippet(item) && self.typed.is_empty() && !self.asked {
                continue;
            }
            let typed = match &item.range {
                None => self.typed.as_str(),
                Some((insert, _)) if insert.0.0 as usize != self.line => continue,
                Some((insert, _)) => {
                    if last.0 != insert.0.1 {
                        let from = chars_in(&line, insert.0.1);
                        last = (insert.0.1, line.char_indices().nth(from).map_or("", |c| &line[c.0..]));
                    }
                    last.1
                }
            };
            // Without a dot or quote that the name itself doesn't start with.
            let typed = typed.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_' && !item.filter.starts_with(c));
            let Some((how, marks)) = fit(typed, &item.filter) else { continue };
            let marks = if item.label == item.filter {
                marks
            } else {
                fit(&self.typed, &item.label).map(|f| f.1).unwrap_or_default()
            };
            found.push((how, !item.likely, Hit { item: i, marks }));
        }
        let order = |h: &Hit| (&list.items[h.item].sort, &list.items[h.item].label);
        found.sort_by(|a, b| (a.0, a.1, order(&a.2)).cmp(&(b.0, b.1, order(&b.2))));
        self.hits = found.into_iter().map(|f| f.2).collect();
        let kept = keep.and_then(|k| self.hits.iter().position(|h| h.item == k));
        self.moved = kept.is_some();
        self.picked = kept.unwrap_or(0);
        self.picked_at = Instant::now();
        self.reveal = true;
    }

    /// Draw the list. Returns its place, and whether a name was double-clicked.
    fn draw(&mut self, ui: &Ui, p: &Palette, name: Rect) -> (Rect, bool) {
        let screen = ui.ctx().content_rect();
        let rows = self.hits.len().clamp(1, ROWS) as f32 * ROW_H;
        let height = rows + if self.hits.is_empty() { 0.0 } else { FOOT_H } + 10.0;
        let x = (name.left() - 32.0).min(screen.right() - 8.0 - self.width).max(screen.left() + 4.0);
        let above = name.bottom() + 2.0 + height > screen.bottom() && name.top() - 2.0 - height > screen.top();
        let y = if above { name.top() - 2.0 - height } else { name.bottom() + 2.0 };
        let area = egui::Area::new(egui::Id::unique("completion"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(x, y))
            .constrain(true);
        let frame = egui::Frame::popup(ui.style()).fill(p.raised).inner_margin(egui::Margin::same(4));
        let shown = area.show(ui.ctx(), |ui| {
            let inner = frame.show(ui, |ui| {
                ui.set_width(self.width - 10.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                if !self.hits.is_empty() {
                    return self.rows(ui, p, rows);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                let at = rect.left_center() + vec2(8.0, 0.0);
                ui.painter()
                    .text(at, egui::Align2::LEFT_CENTER, "No suggestions", icons::ui_font(13.0), p.muted);
                false
            });
            inner.inner
        });
        (shown.response.rect, shown.inner)
    }

    fn rows(&mut self, ui: &mut Ui, p: &Palette, height: f32) -> bool {
        // The last row is as readable as the others.
        ui.spacing_mut().scroll.fade.strength = 0.0;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("completion-rows")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink(false);
        if std::mem::take(&mut self.reveal) {
            let top = self.picked as f32 * ROW_H;
            scroll = scroll.vertical_scroll_offset(self.scroll.clamp((top + ROW_H - height).max(0.0), top));
        }
        let mut wide = self.width;
        let (mut clicked, mut accepted) = (None, false);
        let items = self.list.as_ref().map_or(&[][..], |l| &l.items);
        let out = scroll.show_rows(ui, ROW_H, self.hits.len(), |ui, range| {
            for i in range {
                let Some((hit, item)) = self.hits.get(i).and_then(|h| Some((h, items.get(h.item)?))) else {
                    continue;
                };
                let (resp, needs) = row(ui, p, item, &hit.marks, i == self.picked);
                wide = wide.max(needs.min(MAX_W));
                if resp.clicked() {
                    clicked = Some(i);
                }
                accepted |= resp.double_clicked();
            }
        });
        self.scroll = out.state.clamped_offset().y;
        let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOT_H), Sense::hover());
        ui.painter().hline(foot.x_range(), foot.top() + 2.0, Stroke::new(1.0, p.line_soft));
        let at = foot.left_center() + vec2(8.0, 2.0);
        let hint = "Enter to insert, Tab to replace";
        ui.painter().text(at, egui::Align2::LEFT_CENTER, hint, icons::ui_font(11.5), p.muted);
        if wide > self.width {
            self.width = wide;
            ui.ctx().request_repaint();
        }
        if let Some(i) = clicked {
            self.pick(i);
        }
        accepted
    }

    /// Draw what is known about the picked name, beside the list.
    fn draw_docs(&self, ui: &Ui, p: &Palette, lang: Lang, list: Rect) -> Option<Rect> {
        let at = self.hits.get(self.picked)?.item;
        let item = self.more.get(&at).or_else(|| self.picked_item())?;
        let parts = paragraphs(&item.detail, &item.docs);
        if parts.is_empty() {
            return None;
        }
        let left = DOCS_DELAY.saturating_sub(self.picked_at.elapsed());
        if !left.is_zero() {
            ui.ctx().request_repaint_after(left);
            return None;
        }
        let screen = ui.ctx().content_rect();
        let sides = [list.right() + 4.0, list.left() - 4.0 - DOCS_W];
        let x = sides.into_iter().find(|x| *x >= screen.left() && x + DOCS_W <= screen.right())?;
        let area = egui::Area::new(egui::Id::unique("completion-docs"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(x, list.top()))
            .constrain(true);
        let frame = egui::Frame::popup(ui.style()).fill(p.raised).inner_margin(egui::Margin::same(10));
        let shown = area.show(ui.ctx(), |ui| {
            frame.show(ui, |ui| {
                ui.set_width(DOCS_W - 22.0);
                let scroll = egui::ScrollArea::vertical().id_salt(("completion-docs", at)).max_height(DOCS_H);
                scroll.show(ui, |ui| {
                    docs::show(ui, p, lang, &parts);
                });
            });
        });
        Some(shown.response.rect)
    }
}

/// Draw a name. Returns how wide the list has to be for all of it, too.
fn row(ui: &mut Ui, p: &Palette, item: &Item, marks: &[usize], on: bool) -> (egui::Response, f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    if on {
        ui.painter().rect_filled(rect, radius, p.select);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, radius, p.hover);
    }
    // Muted text doesn't clear the selection colour.
    let quiet = if on { p.text } else { p.muted };
    badge(ui, p, item, rect.left_center() + vec2(13.0, 0.0));
    let y = rect.center().y;
    let layout = |mut job: LayoutJob, width: f32| {
        job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
        ui.painter().layout_job(job)
    };
    let from = LayoutJob::simple_singleline(item.from.clone(), icons::ui_font(12.0), quiet);
    let needs = {
        let label = layout(label(item, marks, p, on), f32::INFINITY).size().x;
        let from = layout(from.clone(), f32::INFINITY).size().x;
        27.0 + label + 16.0 + from + 12.0 + 18.0
    };
    let room = rect.width() - 27.0 - 12.0;
    let name = layout(label(item, marks, p, on), room);
    let left = room - name.size().x - 16.0;
    ui.painter().galley(pos2(rect.left() + 27.0, y - name.size().y / 2.0), name, p.text);
    if left > 30.0 {
        let from = layout(from, left);
        ui.painter()
            .galley(pos2(rect.right() - 12.0 - from.size().x, y - from.size().y / 2.0), from, quiet);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &item.label));
    (resp, needs)
}

/// The name with the typed letters marked, and what comes right after it.
fn label(item: &Item, marks: &[usize], p: &Palette, on: bool) -> LayoutJob {
    let font = egui::FontId::new(13.0, egui::FontFamily::Monospace);
    let mut job = LayoutJob::default();
    for (i, c) in item.label.chars().enumerate() {
        let mut look = TextFormat::simple(font.clone(), p.text);
        if item.deprecated {
            look.strikethrough = Stroke::new(1.0, p.text);
        }
        if marks.contains(&i) {
            // The accent doesn't clear the selection colour in every theme, the line does its work there.
            look.color = if on { p.text } else { p.indicator };
            look.underline = Stroke::new(1.0, look.color);
        }
        job.append(c.encode_utf8(&mut [0; 4]), 0.0, look);
    }
    let quiet = if on { p.text } else { p.muted };
    job.append(&item.tail, 0.0, TextFormat::simple(font, quiet));
    job
}

fn badge(ui: &Ui, p: &Palette, item: &Item, at: egui::Pos2) {
    let (letter, color) = match item.kind {
        ItemKind::Method => ("M", p.syntax.keyword),
        ItemKind::Function => ("F", p.syntax.keyword),
        ItemKind::Field => ("P", p.syntax.constant),
        ItemKind::Variable => ("V", p.syntax.constant),
        ItemKind::Constant => ("C", p.syntax.constant),
        ItemKind::Class => ("C", p.syntax.type_name),
        ItemKind::Interface => ("I", p.syntax.type_name),
        ItemKind::Struct => ("S", p.syntax.type_name),
        ItemKind::Enum => ("E", p.syntax.type_name),
        ItemKind::Type => ("T", p.syntax.type_name),
        ItemKind::Module => ("N", p.syntax.type_name),
        ItemKind::Value => ("#", p.syntax.function),
        ItemKind::Snippet => ("…", p.syntax.function),
        ItemKind::File => return icons::file_badge(ui, p, Path::new(&item.label), at),
        ItemKind::Folder => return icons::folder_badge(ui, p, Path::new(&item.label), false, at),
        ItemKind::Keyword | ItemKind::Text | ItemKind::Other => return,
    };
    icons::letter_badge(ui, letter, color, at);
}

#[cfg(test)]
mod tests {
    use super::*;
    use codecraft_text::{Buffer, Selection};

    /// A file with the caret at `|`.
    fn doc(name: &str, text: &str) -> Doc {
        let at = text.find('|').map_or(0, |b| text[..b].chars().count());
        let mut doc = Doc::new(name.as_ref(), Buffer::from_text(&text.replace('|', "")));
        doc.sel = Selection::caret(at);
        doc
    }

    /// The text with `|` at the caret.
    fn state(doc: &Doc) -> String {
        let end = doc.buffer.len_chars();
        format!("{}|{}", doc.buffer.slice(0..doc.sel.head), doc.buffer.slice(doc.sel.head..end))
    }

    fn named(label: &str, kind: ItemKind) -> Item {
        Item {
            label: label.into(),
            filter: label.into(),
            sort: label.into(),
            text: label.into(),
            kind,
            ..Item::default()
        }
    }

    /// The list as it is right after it came.
    fn open(doc: &Doc, items: Vec<Item>) -> Complete {
        let mut open = Open::new(doc, PathBuf::new(), false);
        open.set(List {
            items,
            typed: open.typed.clone(),
            ..List::default()
        });
        open.sift(doc);
        Complete {
            open: Some(open),
            ..Complete::default()
        }
    }

    fn accepted(name: &str, text: &str, item: Item, rest: bool) -> String {
        let mut doc = doc(name, text);
        let error = open(&doc, vec![item]).accept(&mut doc, rest, None);
        assert_eq!(error, None);
        state(&doc)
    }

    #[test]
    fn enter_inserts_and_tab_replaces_the_rest_of_the_word() {
        let plain = named("length", ItemKind::Field);
        // The same when the server says what to replace.
        let placed = Item {
            range: Some((((0, 2), (0, 4)), ((0, 2), (0, 6)))),
            ..plain.clone()
        };
        for item in [plain, placed] {
            assert_eq!(accepted("a.ts", "a.le|ft;", item.clone(), false), "a.length|ft;");
            assert_eq!(accepted("a.ts", "a.le|ft;", item, true), "a.length|;");
        }
    }

    #[test]
    fn closing_quotes_the_server_wants_gone_are_replaced() {
        let range = ((0, 1), (0, 5));
        let item = Item {
            text: "\"name\": $1".into(),
            filter: "\"name\"".into(),
            snippet: true,
            range: Some((range, range)),
            ..named("name", ItemKind::Field)
        };
        assert_eq!(accepted("a.json", "{\"na|\"}", item, false), "{\"name\": |}");
    }

    #[test]
    fn functions_get_brackets_where_they_are_called() {
        let load = || named("load", ItemKind::Function);
        assert_eq!(accepted("a.ts", "x = lo|", load(), false), "x = load(|)");
        assert_eq!(accepted("a.ts", "x = lo|()", load(), false), "x = load|()");
        assert_eq!(accepted("a.ts", "import { lo| }", load(), false), "import { load| }");
        assert_eq!(accepted("a.tsx", "x = <lo|", load(), false), "x = <load|");
        let known = |detail: &str| Item {
            detail: detail.into(),
            ..load()
        };
        assert!(takes_nothing(&known("function load(): void"), "load"));
        assert!(!takes_nothing(&known("function load(a: string): void"), "load"));
        assert!(!takes_nothing(&known("function load(): void (+1 overload)"), "load"));
    }

    #[test]
    fn methods_that_come_with_their_dot_get_brackets_too() {
        let range = ((0, 1), (0, 2));
        let item = Item {
            text: ".load".into(),
            filter: ".load".into(),
            range: Some((range, range)),
            ..named("load", ItemKind::Method)
        };
        assert_eq!(accepted("a.ts", "a.|", item.clone(), false), "a.load(|)");
        for (next, got) in [('.', "a.load()|"), ('(', "a.load|")] {
            let mut doc = doc("a.ts", "a.|");
            open(&doc, vec![item.clone()]).accept(&mut doc, false, Some(next));
            assert_eq!(state(&doc), got);
        }
    }

    #[test]
    fn imports_and_name_are_one_undo_step() {
        let mut doc = doc("a.ts", "// é\r\nlo|");
        let item = Item {
            extra: vec![(((1, 0), (1, 0)), "import { load } from './b';\n".into())],
            ..named("load", ItemKind::Variable)
        };
        open(&doc, vec![item]).accept(&mut doc, false, None);
        assert_eq!(state(&doc), "// é\r\nimport { load } from './b';\r\nload|");
        doc.undo(false);
        assert_eq!(state(&doc), "// é\r\nlo|");
    }

    #[test]
    fn an_import_that_comes_later_joins_the_step() {
        let mut doc = doc("a.ts", "\nlo|");
        open(&doc, vec![named("load", ItemKind::Variable)]).accept(&mut doc, false, None);
        doc.add_import(&[(((0, 0), (0, 0)), "import b\n".into())], 1);
        assert_eq!(state(&doc), "import b\n\nload|");
        doc.undo(false);
        assert_eq!(state(&doc), "\nlo|");
    }

    #[test]
    fn every_caret_gets_the_name() {
        let mut doc = doc("a.ts", "lo\nlo|\nx");
        doc.more = vec![Selection::caret(2)];
        open(&doc, vec![named("load", ItemKind::Function)]).accept(&mut doc, false, None);
        assert_eq!(doc.buffer.text(), "load()\nload()\nx");
        assert_eq!((doc.sel, doc.more[0]), (Selection::caret(12), Selection::caret(5)));
    }

    #[test]
    fn closer_names_go_first_and_the_server_orders_the_rest() {
        let doc = doc("a.ts", "us|");
        let item = |label: &str, sort: &str| Item {
            sort: sort.into(),
            ..named(label, ItemKind::Variable)
        };
        let all = [("getUser", "1"), ("userB", "3"), ("userA", "2"), ("User", "1"), ("other", "0")];
        let complete = open(&doc, all.map(|(label, sort)| item(label, sort)).into());
        let open = complete.open.unwrap();
        let items = &open.list.as_ref().unwrap().items;
        let labels: Vec<&str> = open.hits.iter().map(|h| items[h.item].label.as_str()).collect();
        assert_eq!(labels, ["userA", "userB", "User", "getUser"]);
    }

    fn snippet(prefix: &str, body: &str) -> Item {
        Item {
            sort: format!("~{prefix}"),
            text: body.into(),
            snippet: true,
            ..named(prefix, ItemKind::Snippet)
        }
    }

    /// The list with `snippets` in it.
    fn with_snippets(doc: &Doc, items: Vec<Item>, snippets: Vec<Item>, asked: bool) -> Open {
        let mut open = Open::new(doc, PathBuf::new(), asked);
        open.snippets = snippets;
        open.set(List {
            items,
            typed: open.typed.clone(),
            ..List::default()
        });
        open.sift(doc);
        open
    }

    fn labels(open: &Open) -> Vec<&str> {
        let items = open.list.as_ref().map_or(&[][..], |l| &l.items);
        open.hits.iter().map(|h| items[h.item].label.as_str()).collect()
    }

    #[test]
    fn snippets_come_after_names_that_fit_as_well() {
        let doc = doc("a.ts", "fo|");
        let open = with_snippets(&doc, vec![named("foo", ItemKind::Variable)], vec![snippet("fori", "for")], false);
        assert_eq!(labels(&open), ["foo", "fori"]);
    }

    #[test]
    fn a_list_that_opened_by_itself_has_no_snippets_before_a_letter() {
        let doc = doc("a.ts", "x = |");
        let items = || vec![named("foo", ItemKind::Variable)];
        assert_eq!(labels(&with_snippets(&doc, items(), vec![snippet("fori", "for")], false)), ["foo"]);
        assert_eq!(labels(&with_snippets(&doc, items(), vec![snippet("fori", "for")], true)), ["foo", "fori"]);
    }

    #[test]
    fn a_snippet_goes_in_with_its_places_and_the_name_of_the_file() {
        let mut doc = doc("a.ts", "  fo|");
        doc.buffer.set_path("src/a.ts");
        let item = snippet("fori", "if ${1:x} {\n// $TM_FILENAME_BASE$0\n}");
        let mut list = Complete {
            open: Some(with_snippets(&doc, Vec::new(), vec![item], false)),
            ..Complete::default()
        };
        assert_eq!(list.accept(&mut doc, false, None), None);
        assert_eq!(state(&doc), "  if x| {\n  // a\n  }");
    }

    #[test]
    fn ctrl_j_lists_only_the_snippets_of_the_language() {
        crate::packs::load(None);
        let mut doc = doc("a.go", "|");
        doc.buffer.set_path("a.go");
        let mut list = Complete::default();
        list.request_snippets(&doc);
        let open = list.open.as_ref();
        assert!(list.is_open());
        assert_eq!(open.map(labels), Some(vec!["fori", "forr", "iferr", "main", "test"]));
    }
}
