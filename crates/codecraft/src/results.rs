//! The Find window: text found in the project's files (Ctrl+Shift+F) and the usages of a name (Alt+F7),
//! grouped by file.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, Stroke, Ui, pos2, vec2};

use crate::commands::{self, Command};
use crate::editor::Doc;
use crate::find::Query;
use crate::history::hash;
use crate::icons::{self, Icon, Tone};
use crate::index::{self, Open, Project, Spot};

/// Results past this many are left out.
const MAX_HITS: usize = 10_000;
/// A search starts after a pause in typing.
const PAUSE: Duration = Duration::from_millis(150);
/// How far to look for a line that moved since it was found.
const MOVED: usize = 200;
const ROW_H: f32 = 24.0;
const HEAD_H: f32 = 36.0;

#[derive(Debug)]
struct Hit {
    line: usize,
    /// Where it starts and how long it is, in characters.
    col: usize,
    len: usize,
    /// A hash of the whole line, to find it again.
    print: u64,
    /// The line, cut short: before the match, the match and after it.
    parts: [String; 3],
    possible: bool,
}

impl Hit {
    fn new(line: usize, text: &str, col: usize, len: usize, possible: bool) -> Hit {
        let indent = text.chars().take_while(|c| c.is_whitespace()).count().min(col);
        // Keep the match in view on a very long line.
        let start = if col - indent > 100 { col - 60 } else { indent };
        let cut = |from: usize, len: usize| {
            text.chars()
                .skip(from)
                .take(len)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        };
        let dots = if start > indent { "…" } else { "" };
        Hit {
            line,
            col,
            len,
            print: hash(text),
            parts: [format!("{dots}{}", cut(start, col - start)), cut(col, len.min(200)), cut(col + len, 200)],
            possible,
        }
    }
}

struct Group {
    path: PathBuf,
    rel: String,
    closed: bool,
    hits: Vec<Hit>,
}

#[derive(Default)]
struct List {
    groups: Vec<Group>,
    /// A row: files and their results, without those of closed files.
    picked: usize,
}

impl List {
    fn new(groups: Vec<Group>) -> List {
        // The first result, not its file.
        List { groups, picked: 1 }
    }

    fn rows(&self) -> Vec<(usize, Option<usize>)> {
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            rows.push((g, None));
            if !group.closed {
                rows.extend((0..group.hits.len()).map(|h| (g, Some(h))));
            }
        }
        rows
    }

    fn count(&self) -> usize {
        self.groups.iter().map(|g| g.hits.len()).sum()
    }
}

/// A result to open.
pub struct Jump {
    pub path: PathBuf,
    line: usize,
    col: usize,
    len: usize,
    print: u64,
}

impl Jump {
    pub fn line_col(&self) -> (usize, usize) {
        (self.line, self.col)
    }

    /// Show it in `doc`, also when its line moved a little since.
    pub fn show(&self, doc: &mut Doc) {
        let lines = doc.buffer.len_lines();
        let same = |line: usize| {
            let start = doc.buffer.line_to_char(line);
            line < lines && hash(&doc.buffer.slice(start..start + doc.buffer.line_len(line))) == self.print
        };
        let near = (0..=MOVED).flat_map(|d| [self.line.checked_sub(d), Some(self.line + d)]);
        let found = near.flatten().filter(|l| *l < lines).find(|l| same(*l));
        doc.go_to(found.unwrap_or(self.line), self.col);
        if found.is_some() && self.len > 0 {
            let at = doc.sel.head;
            doc.select(at..(at + self.len).min(doc.buffer.len_chars()));
        }
    }
}

pub enum Go {
    Jump(Jump),
    /// Back to the code.
    Editor,
}

/// What the app knows that the window depends on.
pub struct Scope<'a> {
    pub project: &'a Project,
    pub open: &'a [Open],
    /// Usages are being looked for.
    pub asking: bool,
}

#[derive(Default)]
pub struct Results {
    /// Show usages, not text.
    usages: bool,
    name: String,
    query: Query,
    bad_pattern: bool,
    /// Text found and usages.
    lists: [List; 2],
    /// Goes up with every search, so older ones stop.
    turn: Arc<AtomicU64>,
    searching: Option<mpsc::Receiver<Vec<Group>>>,
    /// The last search was for a project whose files weren't listed yet.
    early: bool,
    /// Take the keyboard on the next frame.
    focus: bool,
    /// The keyboard was here on the last frame.
    pub focused: bool,
    reveal: bool,
    scroll: f32,
    height: f32,
}

impl Results {
    /// Show the search field, with the selected text in it when that sits on one line.
    pub fn find(&mut self, doc: Option<&Doc>, scope: &Scope, ctx: &egui::Context) {
        let selected = doc.map(|d| d.buffer.slice(d.sel.range())).unwrap_or_default();
        if !selected.is_empty() && !selected.contains('\n') {
            self.query.text = selected;
        }
        self.usages = false;
        self.focus = true;
        self.search(scope, ctx);
    }

    /// Get ready for usages that are still being looked for.
    pub fn wait(&mut self) {
        self.usages = true;
        self.name.clear();
        self.lists[1] = List::default();
    }

    pub fn show_usages(&mut self, name: String, spots: Vec<Spot>) {
        let mut groups: Vec<Group> = Vec::new();
        for spot in spots.into_iter().take(MAX_HITS) {
            // A whole file is used where it is imported, with nothing to select.
            let hit = Hit::new(spot.line, &spot.text, spot.col, spot.len, spot.possible);
            match groups.last_mut().filter(|g| g.rel == spot.rel) {
                Some(group) => group.hits.push(hit),
                None => groups.push(Group {
                    path: spot.path,
                    rel: spot.rel,
                    closed: false,
                    hits: vec![hit],
                }),
            }
        }
        self.lists[1] = List::new(groups);
        self.name = name;
        self.usages = true;
        self.focus = true;
        self.reveal = true;
    }

    fn search(&mut self, scope: &Scope, ctx: &egui::Context) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        self.searching = None;
        self.bad_pattern = false;
        self.early = scope.project.files.is_empty() && !scope.project.ready;
        if self.query.text.is_empty() {
            self.lists[0] = List::default();
            return;
        }
        let Ok(regex) = self.query.compile() else {
            self.bad_pattern = true;
            self.lists[0] = List::default();
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (files, open, now, ctx) = (scope.project.files.clone(), scope.open.to_vec(), self.turn.clone(), ctx.clone());
        codecraft_text::background::run(move || {
            std::thread::sleep(PAUSE);
            let count = AtomicUsize::new(0);
            let current = || now.load(Ordering::Relaxed) == turn;
            let stopped = || !current() || count.load(Ordering::Relaxed) >= MAX_HITS;
            let mut groups = index::each(&files, &stopped, |(path, rel)| {
                let text = match open.iter().find(|o| o.0 == *path) {
                    Some(o) => o.1.to_string(),
                    None => index::read_text(path)?,
                };
                let hits = matches(&regex, &text);
                count.fetch_add(hits.len(), Ordering::Relaxed);
                (!hits.is_empty()).then(|| Group {
                    path: path.clone(),
                    rel: rel.clone(),
                    closed: false,
                    hits,
                })
            });
            if current() {
                let mut room = MAX_HITS;
                for group in &mut groups {
                    group.hits.truncate(room);
                    room -= group.hits.len();
                }
                groups.retain(|g| !g.hits.is_empty());
                let _ = tx.send(groups);
                ctx.request_repaint();
            }
        });
        self.searching = Some(rx);
    }

    /// Draw the window in the rest of `ui`. `radius` rounds the buttons.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope) -> Option<Go> {
        match self.searching.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(groups)) => {
                self.lists[0] = List::new(groups);
                self.searching = None;
                self.scroll = 0.0;
                self.reveal = !self.usages;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.searching = None,
            _ => {}
        }
        if self.early && !scope.project.files.is_empty() {
            self.search(scope, ui.ctx());
        }
        let field = egui::Id::unique("find-in-files");
        let list = egui::Id::unique("find-results");
        if self.usages && std::mem::take(&mut self.focus) {
            ui.memory_mut(|m| m.request_focus(list));
        }
        let holder = ui.memory(egui::Memory::focused);
        let focused = holder == Some(field) || holder == Some(list);
        let mut go = None;
        // Escape takes the keyboard from a text field before it gets here.
        if focused || (self.focused && holder.is_none()) {
            go = self.keys(ui, holder == Some(list));
        }
        self.focused = focused;

        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("find-head")
                .max_rect(head.shrink2(vec2(12.0, 0.0)))
                .layout(layout),
        );
        bar.spacing_mut().item_spacing.x = 4.0;
        if self.usages {
            self.usages_head(&mut bar, p, radius, scope);
        } else {
            self.text_head(&mut bar, p, radius, scope, field);
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, p.line_soft));
        let body = ui.available_rect_before_wrap();
        ui.interact(body, list, Sense::focusable_noninteractive());
        if holder == Some(list) {
            let filter = egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(list, filter));
        }
        self.body(ui, p, scope, list).or(go)
    }

    /// Arrows, Enter and Escape. Left and Right belong to the search field when it has the keyboard.
    fn keys(&mut self, ui: &Ui, in_list: bool) -> Option<Go> {
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            return Some(Go::Editor);
        }
        let list = &mut self.lists[usize::from(self.usages)];
        let rows = list.rows();
        let (group, hit) = *rows.get(list.picked)?;
        let page = ((self.height / ROW_H) as usize).max(2) - 1;
        let last = rows.len() - 1;
        let to = match () {
            () if key(Key::ArrowDown) => (list.picked + 1).min(last),
            () if key(Key::ArrowUp) => list.picked.saturating_sub(1),
            () if key(Key::PageDown) => (list.picked + page).min(last),
            () if key(Key::PageUp) => list.picked.saturating_sub(page),
            () if in_list && key(Key::ArrowLeft) => {
                list.groups[group].closed = true;
                rows.iter().position(|r| *r == (group, None)).unwrap_or(0)
            }
            () if in_list && key(Key::ArrowRight) => {
                list.groups[group].closed = false;
                list.picked
            }
            () if key(Key::Enter) => return self.open(group, hit),
            () => return None,
        };
        list.picked = to;
        self.reveal = true;
        None
    }

    /// Open a result, or open or close a file's results.
    fn open(&mut self, group: usize, hit: Option<usize>) -> Option<Go> {
        let group = self.lists[usize::from(self.usages)].groups.get_mut(group)?;
        let Some(hit) = hit else {
            group.closed = !group.closed;
            return None;
        };
        let hit = group.hits.get(hit)?;
        Some(Go::Jump(Jump {
            path: group.path.clone(),
            line: hit.line,
            col: hit.col,
            // A usage gets the caret, so the next command works on it right away.
            len: if self.usages { 0 } else { hit.len },
            print: hit.print,
        }))
    }

    fn text_head(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope, id: egui::Id) {
        let icon = ui.max_rect().left_center() + vec2(8.0, 0.0);
        icons::paint(ui, Icon::Search, icon, 14.0, p.muted);
        ui.add_space(22.0);
        let before = self.query.clone();
        let mut field = egui::TextEdit::singleline(&mut self.query.text)
            .id(id)
            .hint_text("Find in files")
            .desired_width((ui.available_width() - if ui.available_width() < 410.0 { 122.0 } else { 330.0 }).clamp(80.0, 420.0))
            .show(ui);
        if std::mem::take(&mut self.focus) {
            field.response.request_focus();
            let end = egui::text::CCursor::new(self.query.text.chars().count());
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
            field.state.cursor.set_char_range(Some(all));
            field.state.store(ui.ctx(), id);
        }
        self.query.chips(ui, p, radius);
        if icons::icon_button(ui, p, radius, 24.0, Icon::Rerun, "Search again", Tone::Normal).clicked() || self.query != before {
            self.search(scope, ui.ctx());
        }
        let (text, color) = match () {
            () if self.bad_pattern => ("Invalid pattern".to_owned(), p.error),
            () if self.searching.is_some() || self.early => ("Searching…".to_owned(), p.muted),
            () if self.query.text.is_empty() => (String::new(), p.muted),
            () if self.lists[0].groups.is_empty() => ("No matches".to_owned(), p.error),
            () => (self.summary(0, "match", "matches"), p.muted),
        };
        ui.add_space(4.0);
        ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(color)).truncate());
    }

    fn usages_head(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope) {
        if scope.asking || self.name.is_empty() {
            let text = if scope.asking && !scope.project.ready {
                "Indexing the project…"
            } else {
                "Usages"
            };
            ui.label(egui::RichText::new(text).color(p.muted));
        } else {
            ui.label(egui::RichText::new("Usages of").color(p.muted));
            ui.add(egui::Label::new(egui::RichText::new(&self.name).font(icons::semibold(13.0)).color(p.text)).truncate());
            let possible = self.lists[1].groups.iter().flat_map(|g| &g.hits).filter(|h| h.possible).count();
            let mut text = self.summary(1, "usage", "usages");
            if possible > 0 {
                text += &format!(", {possible} possible");
            }
            ui.add_space(4.0);
            let label = ui.label(egui::RichText::new(text).size(12.0).color(p.muted));
            if possible > 0 {
                label.on_hover_text("Possible usages have the right name, but the type that would tell for sure isn't known.");
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = commands::tip("Find in files", Command::FindInFiles);
            if icons::icon_button(ui, p, radius, 24.0, Icon::Search, &tip, Tone::Normal).clicked() {
                self.usages = false;
                self.focus = true;
                self.scroll = 0.0;
            }
        });
    }

    /// "12 matches in 3 files".
    fn summary(&self, list: usize, one: &str, many: &str) -> String {
        let (hits, files) = (self.lists[list].count(), self.lists[list].groups.len());
        let more = if hits >= MAX_HITS { "+" } else { "" };
        let files_word = if files == 1 { "file" } else { "files" };
        format!("{hits}{more} {} in {files} {files_word}", if hits == 1 { one } else { many })
    }

    fn body(&mut self, ui: &mut Ui, p: &Palette, scope: &Scope, id: egui::Id) -> Option<Go> {
        let list = &self.lists[usize::from(self.usages)];
        let rows = list.rows();
        if rows.is_empty() {
            let text = match () {
                () if self.usages && scope.asking => "",
                () if self.usages => "No other place in the project uses this name.",
                () if self.query.text.is_empty() => "Type to search the text of every file in the project.",
                () => "",
            };
            crate::empty_state(ui, p, text);
            return None;
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt(("results", self.usages)).auto_shrink(false);
        // How tall the list is isn't known until it was drawn once.
        if self.reveal && self.height == 0.0 {
            ui.ctx().request_repaint();
        } else if std::mem::take(&mut self.reveal) {
            let top = list.picked as f32 * ROW_H;
            // The first result keeps its file in view.
            let above = if list.picked == 1 { 0.0 } else { top };
            scroll = scroll.vertical_scroll_offset(self.scroll.clamp((top + ROW_H - self.height).max(0.0).min(above), above));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut clicked = None;
        let has_keys = self.focused;
        let out = scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for i in range {
                let (g, h) = rows[i];
                let group = &list.groups[g];
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                if i == list.picked {
                    ui.painter().rect_filled(rect, 0.0, if has_keys { p.select } else { p.select_soft });
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, p.hover);
                }
                let quiet = if i == list.picked { p.text } else { p.muted };
                let label = match h.and_then(|h| group.hits.get(h)) {
                    Some(hit) => hit_row(ui, p, rect, hit, quiet),
                    None => {
                        let file = FileRow {
                            path: &group.path,
                            rel: &group.rel,
                            count: group.hits.len(),
                            closed: group.closed,
                        };
                        file.draw(ui, p, rect, quiet)
                    }
                };
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, i == list.picked, &label));
                if resp.clicked() {
                    clicked = Some((i, g, h));
                }
            }
        });
        self.scroll = out.state.clamped_offset().y;
        self.height = out.inner_rect.height();
        let (row, group, hit) = clicked?;
        self.lists[usize::from(self.usages)].picked = row;
        if hit.is_none() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        self.open(group, hit)
    }
}

/// A file above its results.
pub struct FileRow<'a> {
    pub path: &'a Path,
    pub rel: &'a str,
    pub count: usize,
    pub closed: bool,
}

impl FileRow<'_> {
    pub fn draw(&self, ui: &Ui, p: &Palette, rect: egui::Rect, quiet: egui::Color32) -> String {
        let FileRow { path, rel, count, closed } = *self;
        let y = rect.center().y;
        let chev = if closed { Icon::ChevR } else { Icon::ChevD };
        icons::paint(ui, chev, pos2(rect.left() + 16.0, y), 12.0, quiet);
        icons::file_badge(ui, p, path, pos2(rect.left() + 34.0, y));
        let name = Path::new(rel).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folder = rel.strip_suffix(&name).unwrap_or_default().trim_end_matches('/');
        let mut job = egui::text::LayoutJob::default();
        job.append(&name, 0.0, egui::TextFormat::simple(icons::semibold(13.0), p.text));
        let small = egui::TextFormat::simple(icons::ui_font(12.0), quiet);
        if !folder.is_empty() {
            job.append(folder, 10.0, small.clone());
        }
        job.append(&count.to_string(), 10.0, small);
        line(ui, rect, 50.0, 12.0, job);
        format!("{rel}, {count} results")
    }
}

fn hit_row(ui: &Ui, p: &Palette, rect: egui::Rect, hit: &Hit, quiet: egui::Color32) -> String {
    let y = rect.center().y;
    let number = (hit.line + 1).to_string();
    let mono = egui::FontId::new(12.5, egui::FontFamily::Monospace);
    ui.painter()
        .text(pos2(rect.left() + 76.0, y), egui::Align2::RIGHT_CENTER, &number, mono.clone(), quiet);
    let mut right = 12.0;
    if hit.possible {
        let tag = ui.painter().layout_no_wrap("possible".into(), icons::ui_font(12.0), quiet);
        right += tag.size().x + 10.0;
        ui.painter().galley(pos2(rect.right() - right + 10.0, y - tag.size().y / 2.0), tag, quiet);
    }
    let plain = egui::TextFormat::simple(mono, p.text);
    let found = egui::TextFormat {
        background: p.indicator.gamma_multiply(0.3),
        ..plain.clone()
    };
    let mut job = egui::text::LayoutJob::default();
    for (text, format) in hit.parts.iter().zip([&plain, &found, &plain]) {
        job.append(text, 0.0, format.clone());
    }
    line(ui, rect, 88.0, right, job);
    format!("Line {number}: {}{}", hit.parts.concat(), if hit.possible { ", possible" } else { "" })
}

/// Draw `job` on one line between `left` and `right` of the row's edges, cut short when it is longer.
pub fn line(ui: &Ui, rect: egui::Rect, left: f32, right: f32, mut job: egui::text::LayoutJob) {
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - left - right).max(0.0));
    let galley = ui.painter().layout_job(job);
    let at = pos2(rect.left() + left, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, egui::Color32::PLACEHOLDER);
}

/// Every match in `text`. Empty ones don't count.
fn matches(regex: &regex::Regex, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    // The line the last match was on, and where that starts.
    let (mut line, mut start) = (0, 0);
    for m in regex.find_iter(text).filter(|m| !m.is_empty()).take(MAX_HITS) {
        let between = &text[start..m.start()];
        line += between.matches('\n').count();
        start += between.rfind('\n').map_or(0, |n| n + 1);
        let whole = text[start..].split('\n').next().unwrap_or_default();
        let col = text[start..m.start()].chars().count();
        hits.push(Hit::new(line, whole.trim_end_matches('\r'), col, m.as_str().chars().count(), false));
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, text: &str) -> Vec<(usize, usize, usize, String)> {
        let query = Query {
            text: pattern.into(),
            regex: true,
            ..Default::default()
        };
        let hits = matches(&query.compile().unwrap(), text);
        hits.into_iter().map(|h| (h.line, h.col, h.len, h.parts.join("|"))).collect()
    }

    #[test]
    fn matches_know_their_line_and_column() {
        assert_eq!(
            found("foo", "é foo foo\r\n\r\n\tfoo()"),
            [(0, 2, 3, "é |foo| foo".into()), (0, 6, 3, "é foo |foo|".into()), (2, 1, 3, "|foo|()".into())]
        );
        assert_eq!(found(r"a\nb", "xa\nb\nb"), [(0, 1, 3, "x|a|".into())]);
        assert!(found("x*", "abc").is_empty());
    }

    #[test]
    fn a_long_line_is_cut_around_the_match() {
        let text = format!("{}foo{}", "a".repeat(500), "b".repeat(500));
        let hit = &matches(&regex::Regex::new("foo").unwrap(), &text)[0];
        assert_eq!((hit.col, hit.parts[0].chars().count(), hit.parts[2].len()), (500, 61, 200));
    }

    #[test]
    fn a_result_is_found_again_after_its_line_moved() {
        let path = Path::new("a.txt");
        let dir = std::env::temp_dir().join(format!("codecraft-results-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(path), "one\r\ntwo\r\n  a foo\r\n").unwrap();
        let mut doc = Doc::new(path, codecraft_text::Buffer::open(dir.join(path)).unwrap());
        let jump = Jump {
            path: path.into(),
            line: 0,
            col: 4,
            len: 3,
            print: hash("  a foo"),
        };
        jump.show(&mut doc);
        assert_eq!(doc.buffer.slice(doc.sel.range()), "foo");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
