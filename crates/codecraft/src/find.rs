//! Find in the active file: the bar above the code, the matches it highlights and stepping through them.

use std::ops::Range;
use std::path::PathBuf;

use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, Stroke, Ui, vec2};

use crate::editor::Doc;
use crate::icons::{self, ChipStyle, Icon, Part, Tone};

pub const BAR_H: f32 = 36.0;
/// Matches past this many are neither listed nor highlighted.
const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Query {
    text: String,
    case: bool,
    word: bool,
    regex: bool,
}

impl Query {
    /// Character ranges of the matches in `text`, in order. Empty matches don't count.
    fn find(&self, text: &str) -> Result<Vec<Range<usize>>, regex::Error> {
        if self.text.is_empty() {
            return Ok(Vec::new());
        }
        let mut pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.word {
            pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
        }
        let regex = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .build()?;
        let (mut byte, mut char) = (0, 0);
        let mut to_char = |at: usize| {
            char += text[byte..at].chars().count();
            byte = at;
            char
        };
        let found = regex.find_iter(text).filter(|m| !m.is_empty()).take(MAX_MATCHES);
        Ok(found.map(|m| to_char(m.start())..to_char(m.end())).collect())
    }
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    query: Query,
    /// Put the keyboard in the field, with its text selected, on the next frame.
    focus: bool,
    /// Typing jumps to the first match from here.
    origin: usize,
    matches: Vec<Range<usize>>,
    bad_pattern: bool,
    /// What `matches` was computed for: the query, the file and its revision.
    done: Option<(Query, Option<PathBuf>, u64)>,
}

impl Find {
    /// Show the bar, searching for the selected text when it sits on one line.
    pub fn start(&mut self, doc: &Doc) {
        let selected = doc.buffer.slice(doc.sel.range());
        if !selected.is_empty() && !selected.contains('\n') {
            self.query.text = selected;
        }
        self.open = true;
        self.focus = true;
        self.origin = doc.sel.range().start;
    }

    /// The matches to highlight.
    pub fn shown(&self) -> &[Range<usize>] {
        if self.open { &self.matches } else { &[] }
    }

    /// Select the next (or previous) match, wrapping around the file.
    pub fn step(&mut self, doc: &mut Doc, back: bool) {
        self.update(doc);
        let sel = doc.sel.range();
        let found = if back {
            self.matches.iter().rev().find(|m| m.end <= sel.start).or(self.matches.last())
        } else {
            self.matches.iter().find(|m| m.start >= sel.end).or(self.matches.first())
        };
        if let Some(m) = found {
            self.origin = m.start;
            doc.select(m.clone());
        }
    }

    fn update(&mut self, doc: &Doc) {
        let now = (self.query.clone(), doc.path().map(PathBuf::from), doc.buffer.revision());
        if self.done.as_ref() == Some(&now) {
            return;
        }
        if self.done.as_ref().is_some_and(|d| d.1 != now.1) {
            self.origin = doc.sel.range().start;
        }
        let found = self.query.find(&doc.buffer.text());
        self.bad_pattern = found.is_err();
        self.matches = found.unwrap_or_default();
        self.done = Some(now);
    }

    /// Draw the bar and apply its input to `doc`. `radius` rounds the buttons.
    pub fn bar(&mut self, ui: &mut Ui, doc: &mut Doc, p: &Palette, radius: u8) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
        ui.painter().rect_filled(bar, 0.0, p.panel);
        ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, p.line_soft));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("find").max_rect(bar.shrink2(vec2(12.0, 0.0))).layout(layout));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing.x = 4.0;

        let id = egui::Id::unique("find-field");
        let before = self.query.clone();
        if ui.memory(|m| m.has_focus(id)) {
            // Taken before the field sees Enter, which would make it let go of the keyboard.
            if ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter)) {
                self.step(doc, true);
            } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                self.step(doc, false);
            }
        }
        icons::paint(ui, Icon::Search, bar.left_center() + vec2(20.0, 0.0), 14.0, p.muted);
        ui.add_space(22.0);
        let mut field = egui::TextEdit::singleline(&mut self.query.text)
            .id(id)
            .hint_text("Find in file")
            .desired_width((ui.available_width() - 330.0).clamp(80.0, 320.0))
            .show(ui);
        if std::mem::take(&mut self.focus) {
            field.response.request_focus();
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.query.text.chars().count()));
            field.state.cursor.set_char_range(Some(all));
            field.state.store(ui.ctx(), id);
        }

        for (label, tip, on) in [
            ("Cc", "Match case", &mut self.query.case),
            ("W", "Whole words", &mut self.query.word),
            (".*", "Regular expression", &mut self.query.regex),
        ] {
            let style = ChipStyle {
                height: 24.0,
                pad: 6.0,
                gap: 0.0,
                radius,
                fill: on.then_some(p.select),
                stroke: None,
                hover: p.hover,
            };
            let color = if *on { p.text } else { p.muted };
            let chip = icons::chip(ui, p, &style, tip, vec![Part::Text(label.into(), icons::semibold(12.0), color)]);
            chip.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, tip));
            if chip.on_hover_text(tip).clicked() {
                *on = !*on;
            }
        }

        self.update(doc);
        if self.query != before {
            let first = self.matches.iter().find(|m| m.start >= self.origin).or(self.matches.first());
            match first {
                Some(m) => doc.select(m.clone()),
                None => doc.select(self.origin.min(doc.buffer.len_chars())..self.origin.min(doc.buffer.len_chars())),
            }
        }

        if icons::icon_button(ui, p, radius, 24.0, Icon::ChevU, "Previous match (Shift+F3)", Tone::Normal).clicked() {
            self.step(doc, true);
        }
        if icons::icon_button(ui, p, radius, 24.0, Icon::ChevD, "Next match (F3)", Tone::Normal).clicked() {
            self.step(doc, false);
        }
        let (text, color) = self.status(doc, p);
        ui.add_space(4.0);
        ui.label(egui::RichText::new(text).size(12.0).color(color));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::icon_button(ui, p, radius, 24.0, Icon::X, "Close (Escape)", Tone::Normal).clicked() {
                self.close(doc);
            }
        });
    }

    pub fn close(&mut self, doc: &mut Doc) {
        self.open = false;
        doc.focus = true;
    }

    /// "3 of 12", and its colour.
    fn status(&self, doc: &Doc, p: &Palette) -> (String, egui::Color32) {
        let n = self.matches.len();
        let more = if n == MAX_MATCHES { "+" } else { "" };
        let sel = doc.sel.range();
        if self.bad_pattern {
            ("Invalid pattern".into(), p.error)
        } else if self.query.text.is_empty() {
            (String::new(), p.muted)
        } else if n == 0 {
            ("No matches".into(), p.error)
        } else if let Ok(i) = self.matches.binary_search_by_key(&sel.start, |m| m.start)
            && self.matches[i] == sel
        {
            (format!("{} of {n}{more}", i + 1), p.muted)
        } else if n == 1 {
            ("1 match".into(), p.muted)
        } else {
            (format!("{n}{more} matches"), p.muted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, query: &str, flags: &str) -> Vec<(usize, usize)> {
        let q = Query {
            text: query.into(),
            case: flags.contains('c'),
            word: flags.contains('w'),
            regex: flags.contains('r'),
        };
        q.find(text).unwrap().into_iter().map(|m| (m.start, m.end)).collect()
    }

    #[test]
    fn matches_are_character_ranges() {
        assert_eq!(find("é Foo\nfoo", "foo", ""), [(2, 5), (6, 9)]);
        assert_eq!(find("é Foo\nfoo", "foo", "c"), [(6, 9)]);
        assert_eq!(find("a.b axb", "a.b", ""), [(0, 3)]);
        assert!(find("abc", "", "").is_empty());
    }

    #[test]
    fn whole_words_work_for_text_that_ends_in_punctuation() {
        assert_eq!(find("foo foobar foo", "foo", "w"), [(0, 3), (11, 14)]);
        assert_eq!(find("xfoo( foo( ", "foo(", "w"), [(6, 10)]);
    }

    #[test]
    fn patterns_anchor_to_lines_with_either_ending_and_bad_ones_fail() {
        assert_eq!(find("ab\r\ncb\n", "b$", "r"), [(1, 2), (5, 6)]);
        assert!(find("abc", "x*", "r").is_empty());
        let bad = Query {
            text: "(".into(),
            regex: true,
            ..Default::default()
        };
        assert!(bad.find("(").is_err());
    }
}
