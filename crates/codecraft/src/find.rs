//! Find and replace in the active file: the bar above the code, the matches it highlights and stepping
//! through them.

use std::ops::Range;
use std::path::PathBuf;

use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, Stroke, Ui, vec2};

use crate::commands::{self, Command};
use crate::editor::Doc;

use crate::icons::{self, ChipStyle, Icon, Part, Tone};

pub const BAR_H: f32 = 36.0;
/// Matches past this many are neither listed nor highlighted.
const MAX_MATCHES: usize = 10_000;
/// Replacing more places than this rewrites the text between the first and the last in one go.
const MANY: usize = 1_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    /// Character ranges of the matches in `text`, in order. Empty matches don't count.
    fn find(&self, text: &str) -> Result<Vec<Range<usize>>, regex::Error> {
        if self.text.is_empty() {
            return Ok(Vec::new());
        }
        let regex = self.compile()?;
        let mut to_char = char_counter(text);
        let found = regex.find_iter(text).filter(|m| !m.is_empty()).take(MAX_MATCHES);
        Ok(found.map(|m| to_char(m.start())..to_char(m.end())).collect())
    }

    /// What replaces each match in `text`, in order, for all of them or only the one at character
    /// `only`. A regular expression can use `$1` and `\n` or `\t` in `with`.
    fn replacements(&self, text: &str, with: &str, eol: &str, only: Option<usize>) -> Vec<(Range<usize>, String)> {
        let Ok(regex) = self.compile() else { return Vec::new() };
        if self.text.is_empty() {
            return Vec::new();
        }
        let template = if self.regex { unescape(with, eol) } else { with.to_owned() };
        let mut to_char = char_counter(text);
        let from = only.map_or(0, |at| text.char_indices().nth(at).map_or(text.len(), |c| c.0));
        let mut found = Vec::new();
        let mut at = from;
        while at <= text.len()
            && let Some(caps) = regex.captures_at(text, at)
            && let Some(m) = caps.get(0)
        {
            if m.is_empty() {
                at = m.end() + text[m.end()..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let mut new = String::new();
            if self.regex {
                caps.expand(&template, &mut new);
            } else {
                new.clone_from(&template);
            }
            found.push((to_char(m.start())..to_char(m.end()), new));
            if only.is_some() {
                break;
            }
            at = m.end();
        }
        found
    }

    /// The buttons for match case, whole words and regular expressions.
    pub fn chips(&mut self, ui: &mut Ui, p: &Palette, radius: u8) {
        for (label, tip, on) in [
            ("Cc", "Match case", &mut self.case),
            ("W", "Whole words", &mut self.word),
            (".*", "Regular expression", &mut self.regex),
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
    }

    pub fn compile(&self) -> Result<regex::Regex, regex::Error> {
        let mut pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.word {
            pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
        }
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .build()
    }
}

/// Turns byte positions in `text`, asked for in order, into character positions.
fn char_counter(text: &str) -> impl FnMut(usize) -> usize {
    let (mut byte, mut char) = (0, 0);
    move |at| {
        char += text[byte..at].chars().count();
        byte = at;
        char
    }
}

/// `\n`, `\t` and `\\` in a replacement.
fn unescape(text: &str, eol: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, if c == '\\' { chars.next() } else { None }) {
            ('\\', Some('n')) => out.push_str(eol),
            ('\\', Some('t')) => out.push('\t'),
            ('\\', Some('\\')) => out.push('\\'),
            (_, next) => {
                out.push(c);
                out.extend(next);
            }
        }
    }
    out
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    query: Query,
    /// The second row is open, and what to put in place of matches.
    replacing: bool,
    with: String,
    /// How many places the last "Replace all" changed, until the search changes.
    replaced: Option<usize>,
    /// For the status bar.
    pub error: Option<String>,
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
    pub fn start(&mut self, doc: &Doc, replace: bool) {
        self.replacing = replace;
        self.replaced = None;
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

    /// Replace the selected match and go to the next one, or just go to one when none is selected.
    fn replace(&mut self, doc: &mut Doc) {
        self.update(doc);
        let sel = doc.sel.range();
        if self.matches.binary_search_by_key(&sel.start, |m| m.start).is_ok_and(|i| self.matches[i] == sel) {
            let edits = self
                .query
                .replacements(&doc.buffer.text(), &self.with, doc.buffer.line_ending(), Some(sel.start));
            self.apply(doc, &edits);
        }
        self.step(doc, false);
    }

    fn replace_all(&mut self, doc: &mut Doc) {
        let text = doc.buffer.text();
        let mut edits = self.query.replacements(&text, &self.with, doc.buffer.line_ending(), None);
        let count = edits.len();
        if count > MANY
            && let (Some(first), Some(last)) = (edits.first(), edits.last())
        {
            let span = first.0.start..last.0.end;
            let mut new = String::new();
            let mut chars = text.chars().skip(span.start);
            let mut at = span.start;
            for (range, with) in &edits {
                new.extend(chars.by_ref().take(range.start - at));
                new.push_str(with);
                if !range.is_empty() {
                    chars.nth(range.len() - 1);
                }
                at = range.end;
            }
            edits = vec![(span, new)];
        }
        if count > 0 {
            self.apply(doc, &edits);
        }
        self.replaced = Some(count);
    }

    fn apply(&mut self, doc: &mut Doc, edits: &[(Range<usize>, String)]) {
        if let Err(e) = doc.replace_all(edits) {
            self.error = Some(format!("Couldn't replace: {e}"));
        }
    }

    /// The second row: what to replace with, and the buttons for it.
    fn replace_row(&mut self, ui: &mut Ui, doc: &mut Doc, p: &Palette, row: egui::Rect) {
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("replace").max_rect(row).layout(layout));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(22.0);
        let id = egui::Id::unique("replace-field");
        if ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.replace(doc);
        }
        egui::TextEdit::singleline(&mut self.with)
            .id(id)
            .hint_text("Replace with")
            .desired_width(field_width(ui))
            .show(ui);
        for (label, tip) in [
            ("Replace", "Replace this match and go to the next (Enter)"),
            ("Replace all", "Replace every match in the file, as one undo step"),
        ] {
            let button = egui::Button::new(egui::RichText::new(label).size(12.0).color(p.text)).fill(p.raised);
            if ui.add(button).on_hover_text(tip).clicked() {
                if label == "Replace" { self.replace(doc) } else { self.replace_all(doc) }
            }
        }
    }

    /// Draw the bar and apply its input to `doc`. `radius` rounds the buttons.
    pub fn bar(&mut self, ui: &mut Ui, doc: &mut Doc, p: &Palette, radius: u8) {
        let height = if self.replacing { BAR_H * 2.0 - 4.0 } else { BAR_H };
        let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let bar = whole.with_max_y(whole.top() + BAR_H);
        ui.painter().rect_filled(whole, 0.0, p.panel);
        ui.painter().hline(whole.x_range(), whole.bottom(), Stroke::new(1.0, p.line_soft));
        if self.replacing {
            self.replace_row(ui, doc, p, whole.with_min_y(bar.bottom() - 4.0).shrink2(vec2(12.0, 0.0)));
        }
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
            } else if self.replacing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
                ui.memory_mut(|m| m.request_focus(egui::Id::unique("replace-field")));
            }
        }
        icons::paint(ui, Icon::Search, bar.left_center() + vec2(20.0, 0.0), 14.0, p.muted);
        ui.add_space(22.0);
        let mut field = egui::TextEdit::singleline(&mut self.query.text)
            .id(id)
            .hint_text("Find in file")
            .desired_width(field_width(ui))
            .show(ui);
        if std::mem::take(&mut self.focus) {
            field.response.request_focus();
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.query.text.chars().count()));
            field.state.cursor.set_char_range(Some(all));
            field.state.store(ui.ctx(), id);
        }

        self.query.chips(ui, p, radius);

        self.update(doc);
        if self.query != before {
            self.replaced = None;
            let first = self.matches.iter().find(|m| m.start >= self.origin).or(self.matches.first());
            match first {
                Some(m) => doc.select(m.clone()),
                None => doc.select(self.origin.min(doc.buffer.len_chars())..self.origin.min(doc.buffer.len_chars())),
            }
        }

        let tip = commands::tip("Previous match", Command::FindPrevious);
        if icons::icon_button(ui, p, radius, 24.0, Icon::ChevU, &tip, Tone::Normal).clicked() {
            self.step(doc, true);
        }
        let tip = commands::tip("Next match", Command::FindNext);
        if icons::icon_button(ui, p, radius, 24.0, Icon::ChevD, &tip, Tone::Normal).clicked() {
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
        } else if let Some(n) = self.replaced {
            (format!("Replaced {n}"), p.muted)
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

fn field_width(ui: &Ui) -> f32 {
    (ui.available_width() - 330.0).clamp(80.0, 320.0)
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
    fn replacements_expand_only_in_patterns() {
        let q = |text: &str, regex| Query {
            text: text.into(),
            regex,
            ..Default::default()
        };
        let new = |q: Query, with: &str, only| q.replacements("é a1 b2", with, "\r\n", only);
        assert_eq!(
            new(q(r"([a-z])(\d)", true), r"$2\n$1", None),
            [(2..4, "1\r\na".into()), (5..7, "2\r\nb".into())]
        );
        assert_eq!(new(q("a1", false), r"$0\n", None), [(2..4, r"$0\n".into())]);
        assert_eq!(new(q(r"\d", true), "x", Some(6)), [(6..7, "x".into())]);
        assert!(new(q("x*", true), "y", None).is_empty());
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
