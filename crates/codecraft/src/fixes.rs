//! Quick fixes: one list with what the language server and the project's own tools can do about the
//! problem at the caret, or to the code there. A bulb next to the line shows that there is something.

use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use codecraft_lsp::{Event, Fix, Problem};
use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, pos2, vec2};
use serde_json::Value;

use crate::changes::Seen;
use crate::editor::Doc;
use crate::icons::{self, Icon};
use crate::servers::Servers;
use crate::setup::Kind;
use crate::{App, results};

/// The list opens without the servers that take longer.
const WAIT: Duration = Duration::from_secs(2);
/// Until then, nothing shows.
const SOON: Duration = Duration::from_millis(300);
/// How long the caret has to rest before the bulb shows.
const REST: Duration = Duration::from_millis(400);
/// How long a fix may take.
const FIX_WAIT: Duration = Duration::from_secs(10);
/// More problems in one place than this are not asked about.
const MAX_PROBLEMS: usize = 5;
const ROW_H: f32 = 26.0;
const MAX_ROWS: f32 = 10.0;
const MIN_W: f32 = 320.0;
const MAX_W: f32 = 620.0;

/// The kinds of things in the list, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Preferred,
    Fix,
    Rewrite,
    /// Only stops the problem from being shown.
    Hide,
}

/// Where a fix goes in the list. Moving code around comes later, and whole-file ones have their own keys.
fn group(fix: &Fix) -> Option<Group> {
    let title = fix.title.to_lowercase();
    let hides = [
        "pyright: ignore",
        "type: ignore",
        "@ts-ignore",
        "@ts-expect-error",
        "disable for this line",
        "eslint: allow",
    ];
    match fix.kind.as_str() {
        _ if hides.iter().any(|h| title.contains(h)) => Some(Group::Hide),
        _ if fix.preferred && !fix.kind.starts_with("refactor") && !fix.kind.starts_with("source") => Some(Group::Preferred),
        "" | "refactor" => Some(Group::Rewrite),
        kind if kind.starts_with("quickfix") => Some(Group::Fix),
        kind if kind.starts_with("refactor.rewrite") => Some(Group::Rewrite),
        _ => None,
    }
}

/// A question to a server: its number, and which of the problems it is about. Those about the code in
/// general come after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    kind: Kind,
    id: u64,
    about: usize,
}

/// Take the question that was answered out of `waiting`.
fn answered(waiting: &mut Vec<Asked>, kind: Kind, id: u64) -> Option<Asked> {
    let at = waiting.iter().position(|w| (w.kind, w.id) == (kind, id))?;
    Some(waiting.remove(at))
}

/// Put fixes in order, each once.
fn add(list: &mut Vec<(Asked, Fix)>, asked: Asked, found: Vec<Fix>) {
    for fix in found.into_iter().filter(|f| group(f).is_some()) {
        match list.iter_mut().find(|(_, f)| f.title == fix.title) {
            Some(same) if asked.about < same.0.about => *same = (asked, fix),
            Some(_) => {}
            None => list.push((asked, fix)),
        }
    }
    list.sort_by_key(|(asked, f)| {
        let group = group(f);
        (group.max(Some(Group::Fix)), asked.about, group, !asked.kind.is_tool())
    });
}

struct List {
    /// The file, revision and caret it is for.
    place: (PathBuf, u64, usize),
    seen: Seen,
    /// What is wrong there.
    reason: Option<String>,
    waiting: Vec<Asked>,
    since: Instant,
    found: Vec<(Asked, Fix)>,
    picked: usize,
    reveal: bool,
    /// All that is going to be in it is.
    ready: bool,
}

/// The fix that was picked, while a server is working on it.
struct Work {
    kind: Kind,
    id: u64,
    title: String,
    seen: Seen,
    until: Instant,
}

/// What the bulb is about: the file, its revision, and the problems at the caret.
type Spot = (PathBuf, u64, Vec<(usize, String)>);

#[derive(Default)]
pub struct Fixes {
    list: Option<List>,
    work: Option<Work>,
    spot: Option<Spot>,
    since: Option<Instant>,
    /// Questions about `spot`.
    waiting: Vec<Asked>,
}

/// Ask every server of a file about the problems at the caret.
fn ask_about(servers: &Servers, doc: &Doc, problems: &[(Range<usize>, Problem)]) -> Vec<Asked> {
    let mut asked = Vec::new();
    for kind in servers.kinds(doc) {
        for (about, (at, problem)) in problems.iter().take(MAX_PROBLEMS).enumerate() {
            asked.extend(servers.fixes(kind, doc, at, Some(problem), None).map(|id| Asked { kind, id, about }));
        }
    }
    asked
}

impl Fixes {
    pub fn is_open(&self) -> bool {
        self.list.is_some()
    }

    /// Show the bulb once the caret has rested at a problem that has a fix.
    fn tick_bulb(&mut self, answers: &[(Kind, Event)], doc: Option<&mut Doc>, servers: &Servers, ctx: &egui::Context) {
        let Some(doc) = doc else { return };
        let problems = doc.problems_here();
        let starts = problems.iter().map(|q| (q.0.start, q.1.message.clone())).collect();
        let spot = doc.path().map(|path| (path.to_path_buf(), doc.buffer.revision(), starts));
        if self.spot != spot {
            doc.bulb = None;
            self.spot = spot;
            self.waiting.clear();
            self.since = (!problems.is_empty()).then(Instant::now);
        }
        for (kind, event) in answers {
            if let Event::Fixes(id, found) = event
                && answered(&mut self.waiting, *kind, *id).is_some()
                && found.iter().any(|f| group(f).is_some_and(|g| g <= Group::Fix))
            {
                doc.bulb = Some(doc.buffer.char_to_line(doc.sel.head));
                self.waiting.clear();
            }
        }
        // The caret may have gone to another line of the same problem.
        if doc.bulb.is_some() {
            doc.bulb = Some(doc.buffer.char_to_line(doc.sel.head));
        }
        if let Some(since) = self.since {
            let left = REST.saturating_sub(since.elapsed());
            if left.is_zero() {
                self.since = None;
                self.waiting = ask_about(servers, doc, &problems);
            } else {
                ctx.request_repaint_after(left);
            }
        }
    }
}

impl App {
    /// Look for what can be done at the caret.
    pub fn quick_fixes(&mut self, ctx: &egui::Context) {
        self.complete.close();
        self.tips.close();
        let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) else { return };
        doc.anchor = None;
        let doc = &*doc;
        let Some(path) = doc.path().map(std::path::Path::to_path_buf) else { return };
        let kinds = self.servers.kinds(doc);
        if !kinds.iter().any(|k| self.servers.can_in(*k, doc).is_some_and(|c| c.fixes)) {
            let starting = kinds.iter().any(|k| self.servers.is_starting(*k, doc));
            return self.say(if starting {
                "The language support for this file is still starting. Try again in a moment."
            } else {
                "There are no quick fixes for this kind of file, or its language isn't installed."
            });
        }
        let problems = doc.problems_here();
        let mut waiting = ask_about(&self.servers, doc, &problems);
        for kind in kinds {
            let about = problems.len();
            waiting.extend(self.servers.fixes(kind, doc, &doc.sel.range(), None, None).map(|id| Asked { kind, id, about }));
        }
        // Ruff goes on with what to do about it, which is in the list.
        let reason = |message: &str| message.trim().split("\n\n").next().unwrap_or_default().to_owned();
        self.fixes.list = Some(List {
            place: (path, doc.buffer.revision(), doc.sel.head),
            seen: self.seen(),
            reason: problems.first().map(|q| reason(&q.1.message)),
            waiting,
            since: Instant::now(),
            found: Vec::new(),
            picked: 0,
            reveal: false,
            ready: false,
        });
        ctx.request_repaint_after(SOON);
    }

    /// Take what the servers said about fixes.
    pub fn tick_fixes(&mut self, answers: Vec<(Kind, Event)>, ctx: &egui::Context) {
        let doc = self.active.and_then(|i| self.tabs.get_mut(i));
        self.fixes.tick_bulb(&answers, doc, &self.servers, ctx);
        for (kind, event) in answers {
            match event {
                Event::Fixes(id, found) => {
                    if let Some(list) = &mut self.fixes.list
                        && let Some(asked) = answered(&mut list.waiting, kind, id)
                    {
                        // It must not change under someone who is picking.
                        if !list.ready {
                            add(&mut list.found, asked, found);
                        }
                    }
                }
                Event::Apply(id, edits) => {
                    // Servers may only change files when they were told to do something.
                    let work = self.fixes.work.as_ref().filter(|w| w.kind == kind);
                    let done = match work.map(|w| (w.title.clone(), self.changed(&edits, &w.seen))) {
                        Some((title, Ok(files))) => {
                            let done = self.change_files(&title, files, ctx);
                            let seen = self.seen();
                            if let Some(work) = &mut self.fixes.work {
                                work.seen = seen;
                            }
                            done
                        }
                        Some((_, Err(why))) => {
                            self.say(why);
                            false
                        }
                        None => false,
                    };
                    self.servers.applied(kind, id, done);
                }
                Event::Fix(id, _) | Event::Ran(id, _) => {
                    let Some(work) = self.fixes.work.take_if(|w| (w.kind, w.id) == (kind, id)) else {
                        continue;
                    };
                    match event {
                        Event::Fix(_, Ok(fix)) => self.apply_fix(kind, *fix, work.title, work.seen, true, ctx),
                        Event::Fix(_, Err(why)) | Event::Ran(_, Err(why)) => self.say(why),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if self.fixes.work.take_if(|w| Instant::now() > w.until).is_some() {
            self.say("The fix took too long, so it was dropped.");
        }
        let gone = self.fixes.list.as_ref().is_some_and(|l| self.moved_from(&l.place));
        if gone || self.dialog_open() {
            self.fixes.list = None;
        }
        let Some(list) = self.fixes.list.as_mut().filter(|l| !l.ready) else { return };
        let left = WAIT.saturating_sub(list.since.elapsed());
        if !list.waiting.is_empty() && !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        list.ready = true;
        if list.found.is_empty() {
            let problem = list.reason.is_some();
            self.fixes.list = None;
            self.say(if problem {
                "There is no quick fix for this problem."
            } else {
                "Nothing to fix or change here."
            });
        }
    }

    /// Do what was picked: ask the server for the changes if it keeps them back, make them, or let it run
    /// its command.
    fn apply_fix(&mut self, kind: Kind, fix: Fix, title: String, seen: Seen, resolved: bool, ctx: &egui::Context) {
        let id = match (&fix.edits, &fix.command) {
            (Some(edits), _) if !edits.files.is_empty() || edits.partial => {
                return match self.changed(edits, &seen) {
                    Ok(files) => {
                        self.change_files(&title, files, ctx);
                    }
                    Err(why) => self.say(why),
                };
            }
            _ if !resolved && let Some(id) = self.servers.resolve_fix(kind, &fix) => Some(id),
            (_, Some((name, arguments))) => self.servers.run(kind, name, arguments),
            _ => None,
        };
        let Some(id) = id else {
            return self.say(format!("“{title}” didn't change anything."));
        };
        let until = Instant::now() + FIX_WAIT;
        ctx.request_repaint_after(FIX_WAIT + Duration::from_millis(50));
        self.fixes.work = Some(Work { kind, id, title, seen, until });
    }

    fn pick_fix(&mut self, at: usize, ctx: &egui::Context) {
        let Some(mut list) = self.fixes.list.take().filter(|l| at < l.found.len()) else {
            return;
        };
        let (asked, fix) = list.found.swap_remove(at);
        let title = fix.title.clone();
        self.apply_fix(asked.kind, fix, title, list.seen, false, ctx);
        ctx.request_repaint();
    }

    /// Keys for the list. They must not reach the editor.
    pub fn fixes_keys(&mut self, ctx: &egui::Context) {
        let Some(list) = &mut self.fixes.list else { return };
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            self.fixes.list = None;
            return;
        }
        let count = list.found.len();
        if !list.ready || count == 0 {
            return;
        }
        if key(Key::ArrowDown) {
            list.picked = (list.picked + 1) % count;
            list.reveal = true;
        } else if key(Key::ArrowUp) {
            list.picked = (list.picked + count - 1) % count;
            list.reveal = true;
        } else if key(Key::Enter) {
            let at = list.picked;
            self.pick_fix(at, ctx);
        }
    }

    /// Draw the list below the caret.
    pub fn show_fixes(&mut self, ctx: &egui::Context) {
        let (p, radius) = (self.palette, self.radii().control);
        let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) else { return };
        let Some(list) = &mut self.fixes.list else { return };
        if doc.anchor != Some(doc.sel.head) {
            ctx.request_repaint();
        }
        let Some(at) = doc.anchor_to(doc.sel.head) else { return };
        if !list.ready && list.since.elapsed() < SOON {
            return;
        }
        let mut picked = None;
        let area = egui::Area::new(egui::Id::unique("quick-fixes"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(at.left() - 8.0, at.bottom() + 2.0))
            .constrain(true)
            .show(ctx, |ui| {
                let frame = egui::Frame::popup(ui.style()).fill(p.raised).inner_margin(egui::Margin::same(6));
                frame.show(ui, |ui| picked = list.show(ui, &p, radius));
            });
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(at) = picked {
            self.pick_fix(at, ctx);
            if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                doc.focus = true;
            }
        } else if pressed.is_some_and(|pos| !area.response.rect.contains(pos)) {
            self.fixes.list = None;
        }
    }
}

impl List {
    /// Returns the one that was clicked.
    fn show(&mut self, ui: &mut egui::Ui, p: &Palette, radius: u8) -> Option<usize> {
        let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), icons::ui_font(13.0), p.text).size().x;
        let widest = self.found.iter().map(|(_, f)| width(&f.title) + 60.0).fold(MIN_W, f32::max);
        ui.set_width(widest.min(MAX_W).min(ui.ctx().content_rect().width() - 40.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(reason) = &self.reason {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                let mut job = egui::text::LayoutJob::simple(reason.clone(), icons::ui_font(12.0), p.muted, ui.available_width());
                job.wrap.max_rows = 3;
                ui.add(egui::Label::new(job));
            });
            line(ui, p);
        }
        if !self.ready {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            let at = rect.left_center() + vec2(8.0, 0.0);
            ui.painter()
                .text(at, egui::Align2::LEFT_CENTER, "Looking for fixes…", icons::ui_font(13.0), p.muted);
            return None;
        }
        let mut clicked = None;
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        egui::ScrollArea::vertical().max_height(ROW_H * MAX_ROWS).show(ui, |ui| {
            for (n, (_, fix)) in self.found.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                if resp.hovered() && moved {
                    self.picked = n;
                }
                let on = self.picked == n;
                if on {
                    ui.painter().rect_filled(rect, radius, p.select);
                    if std::mem::take(&mut self.reveal) {
                        ui.scroll_to_rect(rect, None);
                    }
                }
                let quiet = if on { p.text } else { p.muted };
                let (icon, color) = match group(fix) {
                    Some(Group::Preferred | Group::Fix) => (Icon::Bulb, if on { p.text } else { p.modified_text }),
                    Some(Group::Hide) => (Icon::Minus, quiet),
                    _ => (Icon::FileCode, quiet),
                };
                icons::paint(ui, icon, pos2(rect.left() + 16.0, rect.center().y), 14.0, color);
                let format = egui::TextFormat::simple(icons::ui_font(13.0), p.text);
                results::line(ui, rect, 32.0, 10.0, egui::text::LayoutJob::single_section(fix.title.clone(), format));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &fix.title));
                if resp.clicked() {
                    clicked = Some(n);
                }
            }
        });
        line(ui, p);
        hint(ui, p, "Enter to apply, Escape to close");
        clicked
    }
}

fn line(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, p.line_soft));
}

/// The keys of a popup, at its bottom.
pub fn hint(ui: &mut egui::Ui, p: &Palette, keys: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let at = rect.left_center() + vec2(8.0, 0.0);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, keys, icons::ui_font(12.0), p.muted);
}

/// The changes of the first fix that has any, or the one to ask for them.
pub fn fix_all(found: Vec<Fix>) -> Option<Fix> {
    found.into_iter().find(|f| f.edits.is_some() || f.raw != Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(title: &str, kind: &str, preferred: bool) -> Fix {
        Fix {
            title: title.into(),
            kind: kind.into(),
            preferred,
            ..Default::default()
        }
    }

    #[test]
    fn the_best_fix_comes_first_and_hiding_the_problem_last() {
        let mut list = Vec::new();
        let language = vec![
            fix("Turn into an arrow function", "refactor.rewrite.arrow", false),
            fix("Move to a new file", "refactor.move", false),
            fix("Fix everything", "source.fixAll", true),
            fix("Remove it", "quickfix", false),
            fix("Add an import", "quickfix", true),
        ];
        let asked = |kind, about| Asked { kind, id: 0, about };
        add(&mut list, asked(Kind::TypeScript, 1), language);
        let tools = vec![
            fix("ESLint: allow no-unused-vars on this line", "quickfix", false),
            fix("ESLint: fix prefer-const", "quickfix", true),
            fix("Remove it", "quickfix", false),
        ];
        add(&mut list, asked(Kind::Tools, 0), tools);
        let titles: Vec<&str> = list.iter().map(|(_, f)| f.title.as_str()).collect();
        let expected = [
            "ESLint: fix prefer-const",
            "Remove it",
            "Add an import",
            "Turn into an arrow function",
            "ESLint: allow no-unused-vars on this line",
        ];
        assert_eq!(titles, expected);
    }
}
