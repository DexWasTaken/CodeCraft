//! Find anything (Ctrl+K): files, symbols, actions, settings and text in the project, from one field.
//! The file and symbol lists are made in the background each time it opens; files that didn't change
//! since aren't parsed again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use codecraft_syntax::{Lang, Parsed, Symbol, SymbolKind};
use codecraft_text::Rope;
use codecraft_theme::{Corners, Palette};
use egui::{Key, Modifiers, Sense, Stroke, Ui, pos2, vec2};

use crate::icons::{self, Icon};
use crate::layout::Layout;
use crate::look::Look;
use crate::{git, tree};

const MAX_FILES: usize = 50_000;
/// Larger files are searched for neither symbols nor text.
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_LINES: usize = 30;
/// Text is searched for from this many characters, after a pause in typing.
const MIN_TEXT: usize = 3;
const PAUSE: Duration = Duration::from_millis(150);
const ROW_H: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Save,
    SaveAll,
    CloseTab,
    OpenFolder,
    Find,
    Replace,
    Split,
    Layout(Layout),
    SwitchSide,
    FoldAll,
    UnfoldAll,
    Project,
    Outline,
    Run,
    Terminal,
    Problems,
    Git,
    History,
    Appearance,
}

const ACTIONS: [(Action, &str, &str); 21] = [
    (Action::Save, "Save", "Ctrl+S"),
    (Action::SaveAll, "Save all", "Ctrl+Shift+S"),
    (Action::Find, "Find in file", "Ctrl+F"),
    (Action::Replace, "Replace in file", "Ctrl+R"),
    (Action::Split, "Split the editor, or go back to one view", "Ctrl+\\"),
    (Action::SwitchSide, "Switch to the next view", "F6"),
    (Action::History, "Local history", ""),
    (Action::OpenFolder, "Open folder…", "Ctrl+Shift+O"),
    (Action::Appearance, "Appearance: themes, text colours and corners", ""),
    (Action::CloseTab, "Close tab", "Ctrl+F4"),
    (Action::FoldAll, "Fold all", "Ctrl+Shift+-"),
    (Action::UnfoldAll, "Unfold all", "Ctrl+Shift+="),
    (Action::Layout(Layout::Top), "Split in three: left, right and top", ""),
    (Action::Layout(Layout::Bottom), "Split in three: left, right and bottom", ""),
    (Action::Layout(Layout::Four), "Split in four: one view in each corner", ""),
    (Action::Project, "Show or hide the project tree", ""),
    (Action::Outline, "Show or hide the outline", "Alt+7"),
    (Action::Run, "Run window", ""),
    (Action::Terminal, "Terminal window", ""),
    (Action::Problems, "Problems window", ""),
    (Action::Git, "Git window", ""),
];

/// What the user picked.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Action(Action),
    Theme(String),
    Text(String),
    Corners(Corners),
    File(PathBuf),
    /// A line and column (from 0) in a file.
    Place(PathBuf, usize, usize),
    /// A line (from 0) in the active file.
    Line(usize),
}

#[derive(Clone, Debug)]
struct Hit {
    go: Go,
    title: String,
    detail: String,
    /// At the right edge.
    keys: &'static str,
    symbol: Option<SymbolKind>,
}

impl Hit {
    fn new(go: Go, title: String, detail: String) -> Hit {
        Hit {
            go,
            title,
            detail,
            keys: "",
            symbol: None,
        }
    }

    fn action((action, title, keys): &(Action, &str, &'static str)) -> Hit {
        Hit {
            keys,
            ..Hit::new(Go::Action(*action), (*title).to_owned(), String::new())
        }
    }
}

struct Section {
    title: &'static str,
    hits: Vec<Hit>,
}

/// Paths, with how they look from the project folder.
type Files = Arc<Vec<(PathBuf, String)>>;
/// Symbols with the index of their file.
type Symbols = Arc<Vec<(usize, Symbol)>>;
type Cache = Arc<Mutex<HashMap<PathBuf, (SystemTime, Vec<Symbol>)>>>;

enum Found {
    Files(Files),
    Symbols(Files, Symbols),
    /// Text found, for which search.
    Lines(u64, Vec<Hit>),
}

#[derive(Default)]
pub struct Search {
    pub open: bool,
    query: String,
    picked: usize,
    /// Scroll to the picked row.
    reveal: bool,
    /// `sections` is out of date.
    stale: bool,
    sections: Vec<Section>,
    files: Files,
    symbols: (Files, Symbols),
    lines: Vec<Hit>,
    cache: Cache,
    channel: Option<(mpsc::Sender<Found>, mpsc::Receiver<Found>)>,
    /// Goes up with every text search, so older ones stop.
    turn: Arc<AtomicU64>,
    searching: bool,
}

/// What the app knows that results depend on.
pub struct Scope<'a> {
    pub root: &'a Path,
    pub look: &'a Look,
    /// Recently shown files, the latest first.
    pub recent: &'a [PathBuf],
    /// Open files with unsaved changes: their text wins over what is on disk.
    pub unsaved: Vec<(PathBuf, Rope)>,
}

impl Search {
    pub fn start(&mut self, root: &Path, ctx: &egui::Context) {
        self.open = true;
        self.query.clear();
        self.lines.clear();
        self.searching = false;
        self.picked = 0;
        self.stale = true;
        let (tx, rx) = mpsc::channel();
        self.channel = Some((tx.clone(), rx));
        let (root, ctx, cache) = (root.to_path_buf(), ctx.clone(), self.cache.clone());
        std::thread::spawn(move || {
            let files: Files = Arc::new(list_files(&root));
            let _ = tx.send(Found::Files(files.clone()));
            ctx.request_repaint();
            let symbols = list_symbols(&files, &cache);
            let _ = tx.send(Found::Symbols(files, Arc::new(symbols)));
            ctx.request_repaint();
        });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.turn.fetch_add(1, Ordering::Relaxed);
        self.channel = None;
    }

    fn poll(&mut self) {
        while let Some(found) = self.channel.as_ref().and_then(|c| c.1.try_recv().ok()) {
            match found {
                Found::Files(files) => self.files = files,
                Found::Symbols(files, symbols) => self.symbols = (files, symbols),
                Found::Lines(turn, lines) if turn == self.turn.load(Ordering::Relaxed) => {
                    self.lines = lines;
                    self.searching = false;
                }
                Found::Lines(..) => {}
            }
            self.stale = true;
        }
    }

    /// Start looking for the query in the project's files.
    fn search_text(&mut self, scope: &Scope, ctx: &egui::Context) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        self.lines.clear();
        let query = self.query.trim().to_owned();
        self.searching = query.chars().count() >= MIN_TEXT && !query.starts_with(':');
        let Some((tx, _)) = self.channel.as_ref().filter(|_| self.searching) else {
            return;
        };
        let (tx, files, unsaved, ctx, now) = (tx.clone(), self.files.clone(), scope.unsaved.clone(), ctx.clone(), self.turn.clone());
        let root = scope.root.to_path_buf();
        std::thread::spawn(move || {
            std::thread::sleep(PAUSE);
            let current = || now.load(Ordering::Relaxed) == turn;
            let files = if files.is_empty() && current() { Arc::new(list_files(&root)) } else { files };
            if let Some(lines) = find_lines(&files, &unsaved, &query, current) {
                let _ = tx.send(Found::Lines(turn, lines));
                ctx.request_repaint();
            }
        });
    }

    fn update(&mut self, scope: &Scope) {
        self.stale = false;
        let query = self.query.trim().to_lowercase();
        let file = |path: &Path| {
            let rel = path.strip_prefix(scope.root).unwrap_or(path);
            let folder = rel.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Hit::new(Go::File(path.to_path_buf()), name, folder)
        };
        let mut parts: Vec<(&'static str, Vec<Hit>)> = Vec::new();
        if query.is_empty() {
            // The latest is the one on screen.
            parts.push(("Recent files", scope.recent.iter().skip(1).take(6).map(|p| file(p)).collect()));
            parts.push(("Actions", ACTIONS.iter().take(9).map(Hit::action).collect()));
        } else if let Some(line) = query.strip_prefix(':') {
            let line = line.trim().parse::<usize>().ok().filter(|l| *l > 0);
            let hit = line.map(|l| Hit::new(Go::Line(l - 1), format!("Go to line {l}"), String::new()));
            parts.push(("Line", hit.into_iter().collect()));
        } else {
            let files = best(6, self.files.iter(), |(_, rel)| file_score(&query, rel));
            let files = (files.0, "Files", files.1.into_iter().map(|(path, _)| file(path)).collect());
            let symbols = best(6, self.symbols.1.iter(), |(_, s)| score(&query, &s.name));
            let place = |(i, s): &(usize, Symbol)| {
                let (path, rel) = self.symbols.0.get(*i)?;
                let go = Go::Place(path.clone(), s.line, s.col);
                Some(Hit {
                    symbol: Some(s.kind),
                    ..Hit::new(go, s.name.clone(), format!("{rel}:{}", s.line + 1))
                })
            };
            let symbols = (symbols.0, "Symbols", symbols.1.into_iter().filter_map(place).collect());
            let setting = |go: Go, title: String| Hit::new(go, title, String::new());
            let mut all: Vec<Hit> = ACTIONS.iter().map(Hit::action).collect();
            all.extend(scope.look.themes().map(|t| setting(Go::Theme(t.0.to_owned()), format!("Theme: {}", t.0))));
            let texts = scope.look.texts();
            all.extend(texts.iter().map(|t| setting(Go::Text(t.0.to_owned()), format!("Text colours: {}", t.0))));
            all.extend(Corners::PRESETS.map(|c| setting(Go::Corners(c.1), format!("Corners: {}", c.0))));
            let actions = best(6, all.iter(), |h| score(&query, &h.title));
            let actions = (actions.0, "Actions and settings", actions.1.into_iter().cloned().collect());
            let mut sorted = [files, symbols, actions];
            sorted.sort_by_key(|s| std::cmp::Reverse(s.0));
            parts.extend(sorted.map(|(_, title, hits)| (title, hits)));
            parts.push(("Text in files", self.lines.clone()));
        }
        let parts = parts.into_iter().filter(|p| !p.1.is_empty());
        self.sections = parts.map(|(title, hits)| Section { title, hits }).collect();
        self.picked = self.picked.min(self.count().saturating_sub(1));
    }

    fn count(&self) -> usize {
        self.sections.iter().map(|s| s.hits.len()).sum()
    }

    /// Draw the window. Returns what was picked, and closes it then.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, corners: Corners, scope: &Scope) -> Option<Go> {
        self.poll();
        if self.stale {
            self.update(scope);
        }
        let count = self.count();
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if count > 0 {
            if key(Key::ArrowDown) {
                self.picked = (self.picked + 1) % count;
                self.reveal = true;
            } else if key(Key::ArrowUp) {
                self.picked = (self.picked + count - 1) % count;
                self.reveal = true;
            }
        }
        let mut go = if key(Key::Enter) {
            self.sections.iter().flat_map(|s| &s.hits).nth(self.picked).map(|h| h.go.clone())
        } else {
            None
        };
        let id = egui::Id::unique("find-anything");
        let frame = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(corners.radii().popup)
            .inner_margin(egui::Margin::same(8));
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 80.0));
        let modal = egui::Modal::new(id).area(area).frame(frame).show(ctx, |ui| {
            let window = ctx.content_rect().size();
            ui.set_width(640.0_f32.min(window.x - 60.0));
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Find files, symbols, actions, settings and text, or :12 for a line")
                    .font(icons::ui_font(15.0))
                    .margin(egui::Margin::symmetric(10, 8))
                    .background_color(p.panel)
                    .desired_width(f32::INFINITY),
            );
            if !field.has_focus() {
                field.request_focus();
            }
            if field.changed() {
                self.picked = 0;
                self.stale = true;
                self.reveal = true;
                self.search_text(scope, ctx);
                ctx.request_repaint();
            }
            ui.add_space(6.0);
            let height = (window.y - 220.0).clamp(120.0, 460.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(ui.available_width());
                if let Some(clicked) = self.rows(ui, p, corners) {
                    go = Some(clicked);
                }
                if count == 0 && !self.stale {
                    let busy = self.searching || self.files.is_empty();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(if busy { "  Searching…" } else { "  Nothing found." }).color(p.muted));
                    ui.add_space(8.0);
                }
            });
        });
        if go.is_some() || modal.should_close() {
            self.close();
        }
        go
    }

    fn rows(&mut self, ui: &mut Ui, p: &Palette, corners: Corners) -> Option<Go> {
        let mut go = None;
        let mut index = 0;
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        for section in &self.sections {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let at = head.left_bottom() + vec2(10.0, -5.0);
            ui.painter().text(at, egui::Align2::LEFT_BOTTOM, section.title, icons::semibold(12.0), p.muted);
            for hit in &section.hits {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                if resp.hovered() && moved {
                    self.picked = index;
                }
                let on = self.picked == index;
                if on {
                    ui.painter().rect_filled(rect, corners.radii().control, p.select);
                    if std::mem::take(&mut self.reveal) {
                        ui.scroll_to_rect(rect.expand2(vec2(0.0, 26.0)), None);
                    }
                }
                let y = rect.center().y;
                let icon = pos2(rect.left() + 20.0, y);
                match (&hit.go, hit.symbol) {
                    (_, Some(kind)) => icons::symbol_badge(ui, p, kind, icon),
                    (Go::File(path) | Go::Place(path, ..), None) => icons::file_badge(ui, p, path, icon),
                    (Go::Theme(_) | Go::Text(_) | Go::Corners(_), None) => icons::paint(ui, Icon::Roller, icon, 15.0, p.muted),
                    _ => icons::paint(ui, Icon::ChevR, icon, 14.0, p.muted),
                }
                // Muted text doesn't clear the selection colour.
                let quiet = if on { p.text } else { p.muted };
                let keys = ui.painter().layout_no_wrap(hit.keys.to_owned(), icons::ui_font(12.0), quiet);
                let right = rect.right() - 12.0 - keys.size().x;
                ui.painter().galley(pos2(right, y - keys.size().y / 2.0), keys, quiet);
                // A long title is cut short before the place it was found in is.
                let room = (right - rect.left() - 50.0).max(0.0);
                let cut = |text: &str, size: f32, color, width: f32| {
                    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), icons::ui_font(size), color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
                    ui.painter().layout_job(job)
                };
                let detail = cut(&hit.detail, 12.0, quiet, room * 0.6);
                let title = cut(&hit.title, 13.0, p.text, room - detail.size().x - 12.0);
                let x = rect.left() + 38.0;
                let after = x + title.size().x + 12.0;
                ui.painter().galley(pos2(x, y - title.size().y / 2.0), title, p.text);
                ui.painter().galley(pos2(after, y - detail.size().y / 2.0), detail, quiet);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &hit.title));
                if resp.clicked() {
                    go = Some(hit.go.clone());
                }
                index += 1;
            }
        }
        go
    }
}

/// The `n` best of `items` and the score of the first.
fn best<'a, T>(n: usize, items: impl Iterator<Item = &'a T>, score: impl Fn(&T) -> Option<i32>) -> (i32, Vec<&'a T>) {
    let mut scored: Vec<(i32, &T)> = items.filter_map(|i| Some((score(i)?, i))).collect();
    scored.sort_by_key(|s| std::cmp::Reverse(s.0));
    let first = scored.first().map_or(i32::MIN, |s| s.0);
    (first, scored.into_iter().take(n).map(|s| s.1).collect())
}

/// How well `name` fits the lower-case `query`: every word of it has to be in there, whole or as
/// letters in order. `None` when it doesn't.
fn score(query: &str, name: &str) -> Option<i32> {
    let lower = name.to_lowercase();
    let mut total = 0;
    for word in query.split_whitespace() {
        total += if lower == word {
            1_000
        } else if lower.starts_with(word) {
            800
        } else if let Some(at) = lower.find(word) {
            let before = lower[..at].chars().next_back();
            if before.is_some_and(char::is_alphanumeric) { 400 } else { 600 }
        } else {
            letters(word, name)?
        };
    }
    let words = query.split_whitespace().count().max(1) as i32;
    Some(total / words - (name.chars().count() as i32).min(90))
}

/// Letters in order, where each starts a part of the name or follows the one before: "fb" or "fibar"
/// for `find_bar` and `FindBar`.
fn letters(word: &str, name: &str) -> Option<i32> {
    let chars: Vec<char> = name.chars().collect();
    let starts =
        |i: usize| i == 0 || (!chars[i - 1].is_alphanumeric() && chars[i].is_alphanumeric()) || (chars[i].is_uppercase() && !chars[i - 1].is_uppercase());
    let mut at = 0;
    for c in word.chars() {
        let same = |i: &usize| chars[*i].to_lowercase().eq(c.to_lowercase());
        let next = Some(at).filter(|i| *i > 0 && *i < chars.len()).filter(same);
        at = next.or_else(|| (at..chars.len()).filter(|i| starts(*i)).find(same))? + 1;
    }
    Some(300)
}

/// A file by its name first, then by its path.
fn file_score(query: &str, rel: &str) -> Option<i32> {
    let name = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    let query = query.replace('\\', "/");
    let path = || {
        let rel = rel.replace('\\', "/").to_lowercase();
        query.split_whitespace().all(|w| rel.contains(w)).then(|| 250 - (rel.len() as i32).min(200))
    };
    score(&query, name).or_else(path)
}

/// The project's files: what Git tracks or would track, or else everything outside build folders.
fn list_files(root: &Path) -> Vec<(PathBuf, String)> {
    let named = |path: PathBuf| {
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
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
                return files;
            }
        }
    }
    files
}

fn list_symbols(files: &[(PathBuf, String)], cache: &Cache) -> Vec<(usize, Symbol)> {
    let mut all = Vec::new();
    for (i, (path, _)) in files.iter().enumerate() {
        let lang = Lang::from_path(path);
        if !matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Python | Lang::Rust) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(path) else { continue };
        if meta.len() > MAX_BYTES {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let known = cache.lock().ok().and_then(|c| c.get(path).filter(|c| c.0 == modified).map(|c| c.1.clone()));
        let symbols = known.unwrap_or_else(|| {
            let symbols = parse(path, lang).unwrap_or_default();
            if let Ok(mut cache) = cache.lock() {
                cache.insert(path.clone(), (modified, symbols.clone()));
            }
            symbols
        });
        all.extend(symbols.into_iter().map(|s| (i, s)));
    }
    all
}

fn parse(path: &Path, lang: Lang) -> Option<Vec<Symbol>> {
    let text = Rope::from_str(&std::fs::read_to_string(path).ok()?);
    let mut parsed = Parsed::new(lang, &text)?;
    // A slow parse carries on in the background.
    for _ in 0..200 {
        if parsed.is_current() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        parsed.poll(&text);
    }
    Some(parsed.snapshot().structure(&text).symbols)
}

/// Lines with `query` in them, ignoring case. `None` when `current` says another search took over.
fn find_lines(files: &[(PathBuf, String)], unsaved: &[(PathBuf, Rope)], query: &str, current: impl Fn() -> bool) -> Option<Vec<Hit>> {
    let regex = regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(true).build().ok()?;
    let mut hits = Vec::new();
    for (path, rel) in files {
        if !current() {
            return None;
        }
        let text = match unsaved.iter().find(|u| u.0 == *path) {
            Some((_, rope)) => rope.to_string(),
            None if std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_BYTES) => match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(_) => continue,
            },
            None => continue,
        };
        // Most files have no match at all.
        if !regex.is_match(&text) {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            let Some(m) = regex.find(line) else { continue };
            let shown = if m.start() > 120 { &line[m.start()..] } else { line.trim_start() };
            let shown: String = shown.chars().take(160).collect();
            let go = Go::Place(path.clone(), n, line[..m.start()].chars().count());
            hits.push(Hit::new(go, crate::editor::expand_tabs(&shown), format!("{rel}:{}", n + 1)));
            if hits.len() == MAX_LINES {
                return Some(hits);
            }
        }
    }
    Some(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closer_names_score_higher() {
        let order = ["find", "find_bar", "show_find", "pathfinder"];
        let scores: Vec<i32> = order.iter().map(|n| score("find", n).unwrap()).collect();
        assert!(scores.is_sorted_by(|a, b| a > b), "{scores:?}");
        assert!(score("fb", "find_bar").is_some() && score("fibar", "FindBar").is_some());
        assert!(score("fr", "find_bar").is_none());
        assert!(score("save all", "Save all").is_some());
        assert!(score("save none", "Save all").is_none());
    }

    #[test]
    fn files_match_by_name_before_path() {
        assert!(file_score("main", r"src\main.rs") > file_score("main", r"main\lib.rs"));
        assert!(file_score("src/ma", r"app\src\main.rs").is_some());
    }

    #[test]
    fn text_is_found_with_unsaved_changes() {
        let path = PathBuf::from("/nowhere/a.txt");
        let files = [(path.clone(), "a.txt".to_owned())];
        let unsaved = [(path.clone(), Rope::from_str("x\n  é Hello"))];
        let hits = find_lines(&files, &unsaved, "hello", || true).unwrap();
        assert_eq!(hits[0].go, Go::Place(path, 1, 4));
        assert_eq!(hits[0].title, "é Hello");
        assert!(find_lines(&files, &unsaved, "hello", || false).is_none());
    }
}
