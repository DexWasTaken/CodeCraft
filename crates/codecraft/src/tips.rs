//! Popups that explain code: what a name is (when the mouse rests on it, or with a key), and the
//! parameters of the call around the caret.

use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use codecraft_lsp::{Call, Calls, Event};
use codecraft_theme::Palette;
use egui::text::{LayoutJob, TextFormat};
use egui::{Key, Pos2, Rect, Ui, pos2, vec2};

use crate::docs;
use crate::editor::Doc;
use crate::icons;
use crate::servers::Servers;
use crate::setup::Kind;

/// The mouse has to rest on a name for this long.
const DELAY: Duration = Duration::from_millis(500);
/// The server is asked a little earlier, so the answer is there by then.
const ASK_DELAY: Duration = Duration::from_millis(200);
/// How long the mouse may be elsewhere, such as on its way to the popup.
const AWAY: Duration = Duration::from_millis(250);
const MAX_W: f32 = 560.0;
const MAX_H: f32 = 320.0;
/// More ways to call a function than this are only counted.
const MAX_CALLS: usize = 5;
/// How far back to look for the start of a call.
const FAR: usize = 4_000;

/// What the server said.
enum Answer {
    New,
    Waiting(Kind, u64),
    Is(Option<String>),
}

/// What is under the mouse, or at the caret when a key asked for it.
struct About {
    path: PathBuf,
    /// The view it is in.
    side: usize,
    revision: u64,
    name: Range<usize>,
    /// A key asked for it, so it doesn't follow the mouse.
    asked: bool,
    since: Instant,
    answer: Answer,
    /// Where the popup was drawn.
    shown: Option<Rect>,
    away: Option<Instant>,
}

/// The parameters of a call.
struct Params {
    path: PathBuf,
    /// The revision and caret that the last question was about.
    at: Option<(u64, usize)>,
    typed: Option<char>,
    waiting: Option<(Kind, u64)>,
    calls: Option<Calls>,
    /// The place to show them at: the bracket the call starts with.
    start: usize,
}

#[derive(Default)]
pub struct Tips {
    about: Option<About>,
    params: Option<Params>,
    /// Characters the server of the open file wants to be asked after.
    after: String,
    /// The mouse was here when something else happened. It has to move before anything shows again.
    still: Option<Pos2>,
}

/// The bracket that the call around `at` starts with.
fn call_start(doc: &Doc, at: usize) -> usize {
    let from = at.saturating_sub(FAR);
    let text: Vec<char> = doc.buffer.slice(from..at).chars().collect();
    let mut depth = 0;
    for (i, c) in text.iter().enumerate().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => return from + i,
            _ => {}
        }
    }
    at
}

impl Tips {
    pub fn close(&mut self) {
        self.about = None;
        self.params = None;
    }

    /// Whether Escape closes something here.
    pub fn is_open(&self) -> bool {
        self.params.as_ref().is_some_and(|p| p.calls.is_some()) || self.about.as_ref().is_some_and(|a| a.shown.is_some())
    }

    /// Explain the name at the caret.
    pub fn explain(&mut self, doc: &Doc) {
        let Some(path) = doc.path() else { return };
        self.about = Some(About {
            path: path.to_path_buf(),
            side: doc.side,
            revision: doc.buffer.revision(),
            name: doc.name_at(doc.sel.head).unwrap_or(doc.sel.head..doc.sel.head),
            asked: true,
            since: Instant::now(),
            answer: Answer::New,
            shown: None,
            away: None,
        });
    }

    /// Show the parameters of the call around the caret.
    pub fn call(&mut self, doc: &Doc, typed: Option<char>) {
        match (&mut self.params, doc.path()) {
            (Some(params), _) => params.typed = typed,
            (None, Some(path)) => {
                self.params = Some(Params {
                    path: path.to_path_buf(),
                    at: None,
                    typed,
                    waiting: None,
                    calls: None,
                    start: doc.sel.head,
                });
            }
            (None, None) => {}
        }
    }

    /// A character was typed into `doc`.
    pub fn typed(&mut self, doc: &Doc, c: char) {
        if c != ' ' && self.after.contains(c) && doc.more.is_empty() {
            self.call(doc, Some(c));
        }
    }

    /// Give the popups a key. Returns whether they used it.
    pub fn key(&mut self, key: Key) -> bool {
        if key != Key::Escape || !self.is_open() {
            return false;
        }
        if self.about.take_if(|a| a.shown.is_some()).is_none() {
            self.params = None;
        }
        true
    }

    /// Talk to the language servers. `doc` is the file with the keyboard.
    pub fn tick(&mut self, answers: Vec<(Kind, Event)>, doc: Option<&Doc>, tabs: &[Doc], servers: &Servers, ctx: &egui::Context) {
        self.after = doc.and_then(|d| servers.can(d)?.calls.clone()).unwrap_or_default();
        for (kind, event) in answers {
            match event {
                Event::Hover(id, text) => {
                    if let Some(about) = &mut self.about
                        && matches!(about.answer, Answer::Waiting(k, i) if (k, i) == (kind, id))
                    {
                        about.answer = Answer::Is(text);
                    }
                }
                Event::Calls(id, calls) => self.called(kind, id, calls, doc),
                _ => {}
            }
        }
        self.ask_about(tabs, servers, ctx);
        let Some(params) = &mut self.params else { return };
        let Some(doc) = doc.filter(|d| d.path() == Some(&params.path) && d.sel.is_empty() && d.more.is_empty()) else {
            self.params = None;
            return;
        };
        let now = (doc.buffer.revision(), doc.sel.head);
        if params.waiting.is_none() && params.at != Some(now) {
            params.at = Some(now);
            params.waiting = servers.calls(doc, params.typed.take(), params.calls.is_some());
            if params.waiting.is_none() {
                self.params = None;
            }
        }
    }

    /// The server told the parameters. Nothing means that the caret isn't in a call.
    fn called(&mut self, kind: Kind, id: u64, calls: Option<Calls>, doc: Option<&Doc>) {
        let Some((params, doc)) = self.params.as_mut().zip(doc) else { return };
        if params.waiting.take_if(|w| *w == (kind, id)).is_none() {
            return;
        }
        let now = (doc.buffer.revision(), doc.sel.head);
        match calls {
            Some(_) => {
                params.calls = calls;
                params.start = call_start(doc, doc.sel.head);
            }
            // Something was typed since: the next answer tells.
            None if params.at != Some(now) => {}
            None => self.params = None,
        }
    }

    fn ask_about(&mut self, tabs: &[Doc], servers: &Servers, ctx: &egui::Context) {
        let Some(about) = &mut self.about else { return };
        if !matches!(about.answer, Answer::New) {
            return;
        }
        let left = if about.asked {
            Duration::ZERO
        } else {
            ASK_DELAY.saturating_sub(about.since.elapsed())
        };
        if !left.is_zero() {
            return ctx.request_repaint_after(left);
        }
        let doc = tabs.iter().find(|d| d.path() == Some(&about.path) && d.buffer.revision() == about.revision);
        let asked = doc.and_then(|d| servers.hover(d, about.name.start));
        about.answer = asked.map_or(Answer::Is(None), |(kind, id)| Answer::Waiting(kind, id));
    }

    /// The places in `doc` that popups are shown at: the name, and the start of the call.
    pub fn places(&self, doc: &Doc, main: bool) -> [Option<usize>; 2] {
        let about = self.about.as_ref().filter(|a| a.is_in(doc)).map(|a| a.name.start);
        let params = self.params.as_ref().filter(|p| main && doc.path() == Some(&p.path)).map(|p| p.start);
        [about, params]
    }

    /// The mouse is on `name` in `doc`, or on nothing that can be explained.
    pub fn over(&mut self, ui: &Ui, doc: &Doc, name: Option<Range<usize>>) {
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let shown = self.about.as_ref().filter(|a| a.is_in(doc)).and_then(|a| a.shown);
        let inside = pointer.zip(shown).is_some_and(|(pos, rect)| rect.contains(pos));
        let (typed, moved) = ui.input(|i| {
            let held = |key: &Key| {
                matches!(
                    key,
                    Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight
                )
            };
            let typed = |e: &egui::Event| match e {
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut => true,
                egui::Event::Key { key, pressed, .. } => *pressed && !held(key),
                _ => false,
            };
            let wheel = |e: &egui::Event| matches!(e, egui::Event::MouseWheel { .. });
            (i.events.iter().any(typed), i.pointer.any_down() || i.events.iter().any(wheel))
        });
        if typed || (moved && !inside) {
            self.still = pointer;
            // The key that asked for it is still among the events on the first frame.
            self.about.take_if(|a| a.is_in(doc) && !(typed && a.asked && a.shown.is_none()));
        }
        if self.still.zip(pointer).is_some_and(|(a, b)| a.distance(b) > 2.0) {
            self.still = None;
        }
        self.about.take_if(|a| a.is_in(doc) && a.revision != doc.buffer.revision());
        if inside || self.about.as_ref().is_some_and(|a| a.asked) {
            if let Some(about) = &mut self.about {
                about.away = None;
            }
            return;
        }
        let name = name.filter(|_| self.still.is_none());
        match (&mut self.about, name.zip(doc.path())) {
            (Some(about), Some((name, _))) if about.is_in(doc) && about.name == name => about.away = None,
            (_, Some((name, path))) => {
                self.about = Some(About {
                    path: path.to_path_buf(),
                    side: doc.side,
                    revision: doc.buffer.revision(),
                    name,
                    asked: false,
                    since: Instant::now(),
                    answer: Answer::New,
                    shown: None,
                    away: None,
                });
                ui.ctx().request_repaint_after(ASK_DELAY);
            }
            (Some(about), None) if about.is_in(doc) => {
                let since = *about.away.get_or_insert_with(Instant::now);
                let left = AWAY.saturating_sub(since.elapsed());
                if left.is_zero() || about.shown.is_none() {
                    self.about = None;
                } else {
                    ui.ctx().request_repaint_after(left);
                }
            }
            _ => {}
        }
    }

    /// Draw the popups of `doc`. `places` are where [`Tips::places`] are on screen, as high as their lines.
    pub fn show(&mut self, ui: &Ui, doc: &Doc, p: &Palette, places: [Option<Rect>; 2], quiet: bool) {
        let [about_at, params_at] = places;
        let calls = self.params.as_ref().and_then(|p| p.calls.as_ref());
        if let Some((calls, at)) = calls.zip(params_at) {
            show_calls(ui, p, calls, at);
        }
        if let Some(about) = self.about.as_mut().filter(|a| a.is_in(doc)) {
            match about_at {
                Some(at) if !quiet => about.show(ui, doc, p, at),
                // New ones have no place until the next frame.
                None if about.shown.is_none() && !quiet => ui.ctx().request_repaint(),
                _ => self.about = None,
            }
        }
    }
}

/// A popup above the line at `at`, or below it when there is more room.
fn popup(id: &'static str, p: &Palette, ui: &Ui, at: Rect, above: bool) -> (egui::Area, egui::Frame) {
    let (pivot, pos) = if above {
        (egui::Align2::LEFT_BOTTOM, pos2(at.left() - 8.0, at.top() - 2.0))
    } else {
        (egui::Align2::LEFT_TOP, pos2(at.left() - 8.0, at.bottom() + 2.0))
    };
    let area = egui::Area::new(egui::Id::unique(id))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(pos)
        .constrain(true);
    (area, egui::Frame::popup(ui.style()).fill(p.raised).inner_margin(egui::Margin::symmetric(10, 8)))
}

impl About {
    fn is_in(&self, doc: &Doc) -> bool {
        doc.path() == Some(&self.path) && doc.side == self.side
    }

    fn show(&mut self, ui: &Ui, doc: &Doc, p: &Palette, at: Rect) {
        let left = if self.asked {
            Duration::ZERO
        } else {
            DELAY.saturating_sub(self.since.elapsed())
        };
        if !left.is_zero() {
            return ui.ctx().request_repaint_after(left);
        }
        let problems = doc.problems_in(&self.name);
        let mut parts = match &self.answer {
            Answer::Is(Some(text)) => docs::paragraphs("", text),
            _ => Vec::new(),
        };
        if parts.is_empty() && problems.is_empty() {
            if !self.asked || !matches!(self.answer, Answer::Is(_)) {
                return;
            }
            parts.push((false, "Nothing is known about this.".to_owned()));
        }
        let screen = ui.ctx().content_rect();
        let above = screen.bottom() - at.bottom() < MAX_H + 30.0 && at.top() - screen.top() > screen.bottom() - at.bottom();
        let (area, frame) = popup("about", p, ui, at, above);
        let shown = area.show(ui.ctx(), |ui| {
            frame.show(ui, |ui| {
                ui.set_max_width(MAX_W.min(screen.width() - 40.0));
                ui.spacing_mut().scroll.fade.strength = 0.0;
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(("about", self.name.start, self.revision))
                    .max_height(MAX_H);
                scroll.show(ui, |ui| {
                    crate::problems::details(ui, p, &problems);
                    if !problems.is_empty() && !parts.is_empty() {
                        ui.add_space(4.0);
                        let (line, _) = ui.allocate_exact_size(vec2(ui.min_rect().width(), 1.0), egui::Sense::hover());
                        ui.painter().rect_filled(line, 0.0, p.line);
                        ui.add_space(4.0);
                    }
                    docs::show(ui, p, doc.lang, &parts);
                });
            });
        });
        // With the gap to the name, so the mouse can cross it.
        self.shown = Some(shown.response.rect.expand(3.0));
    }
}

fn show_calls(ui: &Ui, p: &Palette, calls: &Calls, at: Rect) {
    let room = at.top() - ui.ctx().content_rect().top();
    let (area, frame) = popup("parameters", p, ui, at, room > 160.0);
    // The best one is always among those shown.
    let first = (calls.best + 1).saturating_sub(MAX_CALLS);
    area.interactable(false).show(ui.ctx(), |ui| {
        frame.show(ui, |ui| {
            ui.set_max_width(MAX_W + 80.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            for (i, call) in calls.list.iter().enumerate().skip(first).take(MAX_CALLS) {
                ui.label(call_text(call, p, i == calls.best));
                let about = call.params.get(call.at).map_or("", |c| c.1.as_str());
                if i == calls.best && !about.is_empty() {
                    let about = docs::paragraphs("", about).into_iter().next().unwrap_or_default().1;
                    ui.label(egui::RichText::new(about.chars().take(300).collect::<String>()).size(12.5).color(p.muted));
                }
            }
            let more = calls.list.len().saturating_sub(MAX_CALLS);
            if more > 0 {
                ui.label(egui::RichText::new(format!("and {more} more")).size(12.0).color(p.muted));
            }
        });
    });
}

/// The parameters, with the one the caret is at marked when this is the `best` way to call it.
fn call_text(call: &Call, p: &Palette, best: bool) -> LayoutJob {
    let font = egui::FontId::new(13.0, egui::FontFamily::Monospace);
    let mut job = LayoutJob::default();
    job.wrap.max_width = MAX_W;
    let quiet = TextFormat::simple(font.clone(), p.muted);
    let used: Vec<&Range<usize>> = call.params.iter().map(|c| &c.0).filter(|r| !r.is_empty()).collect();
    let Some((first, last)) = used.first().zip(used.last()) else {
        job.append("No parameters", 0.0, TextFormat::simple(icons::ui_font(13.0), p.muted));
        return job;
    };
    let mark = call.params.get(call.at).map(|c| c.0.clone()).filter(|m| best && !m.is_empty());
    let mark = mark.unwrap_or(last.end..last.end);
    let mut on = TextFormat::simple(font, p.text);
    on.underline = egui::Stroke::new(1.0, p.indicator);
    for (part, look) in [(first.start..mark.start, quiet.clone()), (mark.clone(), on), (mark.end..last.end, quiet)] {
        if let Some(text) = call.label.get(part).filter(|t| !t.is_empty()) {
            job.append(text, 0.0, look);
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use codecraft_text::Buffer;

    #[test]
    fn a_call_starts_at_the_bracket_around_the_caret() {
        let start = |text: &str| call_start(&Doc::new("a.ts".as_ref(), Buffer::from_text(text)), text.chars().count());
        assert_eq!(start("é(a, b(1), [2, 3], "), 1);
        assert_eq!(start("a(b(1, "), 3);
        assert_eq!(start("a(1) "), 5, "not in a call");
    }

    #[test]
    fn only_the_parameters_are_shown() {
        let call = |at: usize| Call {
            label: "f(a: A, b: B): C".into(),
            params: vec![(2..6, String::new()), (8..12, String::new())],
            at,
        };
        let text = |at: usize, best: bool| {
            let job = call_text(&call(at), &codecraft_theme::DARK, best);
            let parts = job.sections.iter().map(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned());
            parts.collect::<Vec<_>>()
        };
        assert_eq!(text(0, true), ["a: A", ", b: B"]);
        assert_eq!(text(1, true), ["a: A, ", "b: B"]);
        assert_eq!(text(1, false), ["a: A, b: B"]);
        assert_eq!(text(7, true), ["a: A, b: B"], "too many");
        assert_eq!(call_text(&Call::default(), &codecraft_theme::DARK, true).text, "No parameters");
    }
}
