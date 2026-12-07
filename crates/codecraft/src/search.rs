//! Find anything (Shift twice): files, symbols, actions, settings and text in the project, from one field.
//! The files and symbols come from the project index. The same window is used to pick one of several
//! definitions.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use codecraft_syntax::SymbolKind;
use codecraft_theme::{Corners, Palette};
use egui::{Key, Modifiers, Sense, Stroke, Ui, pos2, vec2};

use crate::commands::{self, Command, Entry};
use crate::icons::{self, Icon};
use crate::index::{self, Open, Project, Spot};
use crate::look::Look;

const MAX_LINES: usize = 30;
/// More definitions than this aren't listed until the filter narrows them down.
const MAX_CHOICES: usize = 200;
/// Text is searched for from this many characters, after a pause in typing.
const MIN_TEXT: usize = 3;
const PAUSE: Duration = Duration::from_millis(150);
const ROW_H: f32 = 30.0;

/// What the user picked.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Command(Command),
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
    keys: String,
    symbol: Option<SymbolKind>,
}

impl Hit {
    fn new(go: Go, title: String, detail: String) -> Hit {
        Hit {
            go,
            title,
            detail,
            keys: String::new(),
            symbol: None,
        }
    }

    fn command(entry: &Entry) -> Hit {
        Hit {
            keys: entry.keys(),
            ..Hit::new(Go::Command(entry.command), entry.title.to_owned(), String::new())
        }
    }
}

struct Section {
    title: String,
    hits: Vec<Hit>,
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
    /// What `sections` was made from.
    project: Arc<Project>,
    lines: Vec<Hit>,
    /// Text that is being looked for arrives here.
    searching: Option<mpsc::Receiver<Vec<Hit>>>,
    /// Goes up with every text search, so older ones stop.
    turn: Arc<AtomicU64>,
    /// Pick one of these, under this title, rather than find anything.
    choices: Option<(String, Vec<Hit>)>,
}

/// What the app knows that results depend on.
pub struct Scope<'a> {
    pub root: &'a Path,
    pub look: &'a Look,
    /// Recently shown files, the latest first.
    pub recent: &'a [PathBuf],
    pub project: Arc<Project>,
    /// Open files: their text wins over what is on disk.
    pub open: Vec<Open>,
}

impl Search {
    pub fn start(&mut self) {
        self.open = true;
        self.query.clear();
        self.lines.clear();
        self.searching = None;
        self.choices = None;
        self.picked = 0;
        self.stale = true;
        self.reveal = true;
    }

    /// Let the user pick one of several places.
    pub fn choose(&mut self, title: String, spots: Vec<Spot>) {
        self.start();
        let hit = |s: Spot| {
            let title = crate::editor::expand_tabs(s.text.trim()).chars().take(160).collect::<String>();
            let title = if title.is_empty() { s.rel.clone() } else { title };
            Hit::new(Go::Place(s.path, s.line, s.col), title, format!("{}:{}", s.rel, s.line + 1))
        };
        self.choices = Some((title, spots.into_iter().map(hit).collect()));
    }

    pub fn close(&mut self) {
        self.open = false;
        self.turn.fetch_add(1, Ordering::Relaxed);
        self.searching = None;
        self.choices = None;
    }

    fn poll(&mut self, scope: &Scope, ctx: &egui::Context) {
        match self.searching.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(lines)) => {
                self.lines = lines;
                self.searching = None;
                self.stale = true;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.searching = None,
            _ => {}
        }
        if !Arc::ptr_eq(&self.project, &scope.project) {
            let first = self.project.files.is_empty() && !scope.project.files.is_empty();
            self.project = scope.project.clone();
            self.stale = true;
            if first {
                self.search_text(scope, ctx);
            }
        }
    }

    /// Start looking for the query in the project's files.
    fn search_text(&mut self, scope: &Scope, ctx: &egui::Context) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        self.lines.clear();
        self.searching = None;
        let query = self.query.trim().to_owned();
        if query.chars().count() < MIN_TEXT || query.starts_with(':') || self.choices.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.searching = Some(rx);
        let (files, open, ctx, now) = (scope.project.files.clone(), scope.open.clone(), ctx.clone(), self.turn.clone());
        codecraft_text::background::run(move || {
            std::thread::sleep(PAUSE);
            let current = || now.load(Ordering::Relaxed) == turn;
            if let Some(lines) = find_lines(&files, &open, &query, current) {
                let _ = tx.send(lines);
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
        let mut parts: Vec<(&str, Vec<Hit>)> = Vec::new();
        if let Some((title, hits)) = &self.choices {
            let fits = |h: &&Hit| query.is_empty() || file_score(&query, &h.title).or_else(|| file_score(&query, &h.detail)).is_some();
            parts.push((title, hits.iter().filter(fits).take(MAX_CHOICES).cloned().collect()));
        } else if query.is_empty() {
            // The latest is the one on screen.
            parts.push(("Recent files", scope.recent.iter().skip(1).take(6).map(|p| file(p)).collect()));
            parts.push(("Actions", commands::ALL.iter().take(commands::SUGGESTED).map(Hit::command).collect()));
        } else if let Some(line) = query.strip_prefix(':') {
            let line = line.trim().parse::<usize>().ok().filter(|l| *l > 0);
            let hit = line.map(|l| Hit::new(Go::Line(l - 1), format!("Go to line {l}"), String::new()));
            parts.push(("Line", hit.into_iter().collect()));
        } else {
            let files = best(6, self.project.files.iter(), |(_, rel)| file_score(&query, rel));
            let files = (files.0, "Files", files.1.into_iter().map(|(path, _)| file(path)).collect());
            let all = self.project.model.files().iter();
            let all = all.flat_map(|f| f.facts.symbols.iter().map(move |s| (f, s)));
            let found = best(6, all, |(_, s)| score(&query, &s.name));
            let symbols = found.1.into_iter().map(|(f, s)| Hit {
                symbol: Some(s.kind),
                ..Hit::new(
                    Go::Place(index::absolute(scope.root, &f.path), s.line, s.col),
                    s.name.clone(),
                    format!("{}:{}", f.path, s.line + 1),
                )
            });
            let symbols = (found.0, "Symbols", symbols.collect());
            let setting = |go: Go, title: String| Hit::new(go, title, String::new());
            let mut all: Vec<Hit> = commands::ALL.iter().map(Hit::command).collect();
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
        let section = |(title, hits): (&str, Vec<Hit>)| Section { title: title.to_owned(), hits };
        self.sections = parts.map(section).collect();
        self.picked = self.picked.min(self.count().saturating_sub(1));
    }

    fn count(&self) -> usize {
        self.sections.iter().map(|s| s.hits.len()).sum()
    }

    /// Draw the window. Returns what was picked, and closes it then.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, corners: Corners, scope: &Scope) -> Option<Go> {
        self.poll(scope, ctx);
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
            let hint = match self.choices {
                Some(_) => "Filter by code or path",
                None => "Find files, symbols, actions, settings and text, or :12 for a line",
            };
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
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
                    let busy = self.choices.is_none() && (self.searching.is_some() || !self.project.ready);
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
            ui.painter().text(at, egui::Align2::LEFT_BOTTOM, &section.title, icons::semibold(12.0), p.muted);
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
                let keys = ui.painter().layout_no_wrap(hit.keys.clone(), icons::ui_font(12.0), quiet);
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
fn best<T>(n: usize, items: impl Iterator<Item = T>, score: impl Fn(&T) -> Option<i32>) -> (i32, Vec<T>) {
    let mut scored: Vec<(i32, T)> = items.filter_map(|i| Some((score(&i)?, i))).collect();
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

/// Lines with `query` in them, ignoring case. `None` when `current` says another search took over.
fn find_lines(files: &[(PathBuf, String)], open: &[Open], query: &str, current: impl Fn() -> bool) -> Option<Vec<Hit>> {
    let regex = regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(true).build().ok()?;
    let mut hits = Vec::new();
    for (path, rel) in files {
        if !current() {
            return None;
        }
        let text = open.iter().find(|o| o.0 == *path).map(|o| o.1.to_string());
        let Some(text) = text.or_else(|| index::read_text(path)) else { continue };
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
    use codecraft_text::Rope;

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
        let unsaved = [(path.clone(), Rope::from_str("x\n  é Hello"), true)];

        let hits = find_lines(&files, &unsaved, "hello", || true).unwrap();
        assert_eq!(hits[0].go, Go::Place(path, 1, 4));
        assert_eq!(hits[0].title, "é Hello");
        assert!(find_lines(&files, &unsaved, "hello", || false).is_none());
    }
}
