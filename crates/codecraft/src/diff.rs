//! A file next to how it was in the last commit. The right side is the file's own editor, so it can be
//! changed, undone and saved as always. The left side can only be read and copied from.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use codecraft_text::Buffer;
use codecraft_theme::Palette;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::commands::{self, Command};
use crate::complete::Complete;
use crate::editor::{self, Doc, Later, LineClip, line_h};
use crate::git::{self, Change};
use crate::icons::{self, Icon, Tone};
use crate::tips::Tips;
use crate::{App, vcs};

const HEAD_H: f32 = 30.0;
/// Between the two sides.
const STRIP_W: f32 = 34.0;
/// The view of the left side, apart from those of the files.
const OLD_SIDE: usize = 100;
/// Words are only compared in changes up to this many lines.
const WORD_LINES: usize = 100;

/// A part of a line, in characters.
type Word = (usize, Range<usize>);

/// Lines that changed, and the ones that took their place. Either can be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
    words: [Vec<Word>; 2],
}

impl Hunk {
    fn change(&self) -> Change {
        match () {
            () if self.old.is_empty() => Change::Added,
            () if self.new.is_empty() => Change::Removed,
            () => Change::Modified,
        }
    }
}

/// What to colour in an editor.
pub struct Tint {
    pub lines: Range<usize>,
    pub change: Change,
    pub words: Vec<Word>,
}

pub fn color(p: &Palette, change: Change) -> Color32 {
    match change {
        Change::Modified => p.modified.gamma_multiply(0.13),
        Change::Added => p.added.gamma_multiply(0.15),
        Change::Removed => p.removed.gamma_multiply(0.2),
    }
}

pub struct Diff {
    /// The view it shows in.
    pub side: usize,
    old: Doc,
    /// What that was made from. `None` until it is known, and empty when the file isn't in the last commit.
    head: Option<Option<Arc<Vec<String>>>>,
    hunks: Vec<Hunk>,
    new_hunks: Later<Vec<Hunk>>,
    /// The revision those are for.
    revision: Option<u64>,
    /// Go to the first change once there is one.
    jump: bool,
    /// Where both sides were scrolled to, and for how many frames one is still on its way after the other.
    seen: [Vec2; 2],
    settle: [u8; 2],
}

/// What was clicked above the code.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Next,
    Previous,
    Close,
}

impl Diff {
    pub fn new(doc: &Doc, side: usize) -> Diff {
        Diff {
            side,
            old: old_doc(doc, ""),
            head: None,
            hunks: Vec::new(),
            new_hunks: Later::at(None),
            revision: None,
            jump: true,
            seen: [Vec2::ZERO; 2],
            settle: [0; 2],
        }
    }

    /// The first lines of the changes.
    pub fn starts(&self) -> Vec<usize> {
        self.hunks.iter().map(|h| h.new.start).collect()
    }

    /// Compare again when the file or the last commit changed.
    fn tick(&mut self, doc: &mut Doc, ctx: &egui::Context) {
        if !doc.head_known() {
            return;
        }
        if self.head.as_ref() != Some(&doc.head) {
            let text = doc.head.as_ref().map(|h| h.join("\n")).unwrap_or_default();
            let scroll = self.old.scroll;
            self.old = old_doc(doc, &text);
            self.old.side = OLD_SIDE + self.side;
            self.old.scroll = scroll;
            self.old.restore = true;
            self.head = Some(doc.head.clone());
            self.revision = None;
        }
        let revision = doc.buffer.revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.new_hunks = Later::at(Some(Instant::now()));
        }
        let head = doc.head.clone();
        let found = self.new_hunks.tick(ctx, revision, || {
            let rope = doc.buffer.rope().clone();
            move || compare(head.as_deref().map_or(&[], Vec::as_slice), &editor::all_lines(&rope))
        });
        let Some(found) = found else { return };
        self.hunks = found;
        self.old.tints = self.tints(0);
        doc.tints = self.tints(1);
        if std::mem::take(&mut self.jump)
            && let Some(first) = self.hunks.first()
        {
            doc.go_to(first.new.start, 0);
        }
    }

    fn tints(&self, side: usize) -> Vec<Tint> {
        let tint = |h: &Hunk| Tint {
            lines: if side == 0 { h.old.clone() } else { h.new.clone() },
            change: h.change(),
            words: h.words[side].clone(),
        };
        self.hunks.iter().map(tint).collect()
    }

    /// The bar above both sides.
    fn head(&self, ui: &mut Ui, gone: bool, p: &Palette, radius: u8) -> Option<Go> {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
        ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, p.line_soft));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        let mut right = ui.new_child(egui::UiBuilder::new().id_salt("diff-head").max_rect(bar).layout(layout));
        right.spacing_mut().item_spacing.x = 2.0;
        right.add_space(8.0);
        let mut go = None;
        let none = self.hunks.is_empty();
        let tone = if none { Tone::Disabled } else { Tone::Normal };
        for (icon, label, tone, what) in [
            (Icon::X, "Show only the file".to_owned(), Tone::Normal, Go::Close),
            (Icon::ChevD, commands::tip("Next change", Command::NextChange), tone, Go::Next),
            (Icon::ChevU, commands::tip("Previous change", Command::PreviousChange), tone, Go::Previous),
        ] {
            if icons::icon_button(&mut right, p, radius, 24.0, icon, &label, tone).clicked() {
                go = Some(what);
            }
        }
        let text = match () {
            () if self.head.is_none() || self.revision.is_none() || self.new_hunks.is_busy() && none => "Comparing…".to_owned(),
            () if gone => "The file was removed".to_owned(),
            () if none => "No changes".to_owned(),
            () => vcs::count(self.hunks.len(), "change"),
        };
        right.add_space(4.0);
        right.label(egui::RichText::new(text).color(p.text));
        let left = if self.head == Some(None) { "Not in the last commit" } else { "Last commit" };
        let room = right.available_width() - 24.0;
        let text = icons::short(ui, left, icons::ui_font(13.0), p.muted, room);
        ui.painter()
            .galley(pos2(bar.left() + 12.0, bar.center().y - text.size().y / 2.0), text, p.muted);
        go
    }

    /// Draw what is around the file's own editor. Returns the place for that.
    pub fn before(&mut self, ui: &mut Ui, doc: &mut Doc, p: &Palette, radius: u8, blocked: bool) -> (Rect, Option<Go>) {
        self.tick(doc, ui.ctx());
        let go = self.head(ui, doc.is_gone(), p, radius);
        let area = ui.available_rect_before_wrap();
        let half = ((area.width() - STRIP_W) / 2.0).floor().max(0.0);
        let left = area.with_max_x(area.left() + half);
        let right = area.with_min_x(left.right() + STRIP_W);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("diff-old").max_rect(left));
        child.set_clip_rect(left.intersect(ui.clip_rect()));
        let (clip, list, tips) = (&mut LineClip::default(), &mut Complete::default(), &mut Tips::default());
        editor::show(&mut child, &mut self.old, p, clip, list, tips, &[], false, blocked, false);
        (right, go)
    }

    /// Draw the links between both sides, and keep them next to each other.
    pub fn after(&mut self, ui: &mut Ui, doc: &mut Doc, right: Rect, p: &Palette, radius: u8) -> Option<String> {
        let strip = right.with_min_x(right.left() - STRIP_W).with_max_x(right.left());
        let mut back = None;
        let painter = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
        for x in [strip.left(), strip.right()] {
            painter.vline(x, strip.y_range(), Stroke::new(1.0, p.line_soft));
        }
        let y = |doc: &Doc, line: usize| strip.top() + doc.row_of(line) as f32 * line_h() - doc.scroll.y;
        for (i, hunk) in self.hunks.iter().enumerate() {
            // An empty side is a thin line there.
            let span = |doc: &Doc, lines: &Range<usize>| {
                let top = y(doc, lines.start);
                let end = if lines.is_empty() { top + 1.0 } else { y(doc, lines.end - 1) + line_h() };
                (top, end)
            };
            let (a, b) = (span(&self.old, &hunk.old), span(doc, &hunk.new));
            if a.1.max(b.1) < strip.top() || a.0.min(b.0) > strip.bottom() {
                continue;
            }
            let corners = [
                pos2(strip.left(), a.0),
                pos2(strip.right(), b.0),
                pos2(strip.right(), b.1),
                pos2(strip.left(), a.1),
            ];
            painter.add(link(corners, color(p, hunk.change())));
            let at = pos2(strip.center().x, (a.0 + b.0) / 2.0 + line_h() / 2.0);
            if strip.shrink2(vec2(0.0, 8.0)).contains(at) && self.revision == Some(doc.buffer.revision()) && !self.new_hunks.is_busy() {
                let rect = Rect::from_center_size(at, Vec2::splat(20.0));
                let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("put-back", i)).max_rect(rect));
                let label = "Put the old lines back";
                if icons::icon_button(&mut ui, p, radius, 20.0, Icon::ChevR, label, Tone::Normal).clicked() {
                    back = Some(hunk.clone());
                }
            }
        }
        self.keep_together(doc, ui.ctx());
        let hunk = back?;
        let lines = self.head.as_ref()?.as_ref().and_then(|h| h.get(hunk.old.clone())).unwrap_or_default();
        let edit = put_back(&doc.buffer, &hunk.new, lines);
        doc.focus = true;
        doc.replace_all(&[edit]).err().map(|e| e.to_string())
    }

    /// Scroll the side that wasn't moved to the same place in the text.
    fn keep_together(&mut self, doc: &mut Doc, ctx: &egui::Context) {
        let now = [self.old.scroll, doc.scroll];
        let moved = [1, 0].into_iter().find(|s| now[*s] != self.seen[*s] && self.settle[*s] == 0);
        for side in [0, 1] {
            self.settle[side] = self.settle[side].saturating_sub(1);
        }
        self.seen = now;
        let Some(from) = moved else { return };
        let (source, target): (&Doc, &mut Doc) = if from == 1 { (doc, &mut self.old) } else { (&self.old, doc) };
        // What is a third of the way down stays level.
        let third = source.view.y / 3.0;
        let row = (source.scroll.y + third) / line_h();
        let line = source.line_at(row as usize) as f32 + row.fract();
        let line = level(&self.hunks, line, from == 1);
        let row = target.row_of(line as usize) as f32 + line.fract();
        let end = (target.rows_and_room() as f32 * line_h() - target.view.y).max(0.0);
        let to = vec2(source.scroll.x, (row * line_h() - third).clamp(0.0, end).round());
        // The start of one belongs to the start of the other.
        let to = if source.scroll.y <= 0.0 { vec2(to.x, 0.0) } else { to };
        if (to - target.scroll).length() >= 1.0 {
            target.scroll = to;
            target.restore = true;
            self.settle[1 - from] = 3;
            ctx.request_repaint();
        }
    }
}

/// The text of the last commit, which can't be changed.
fn old_doc(doc: &Doc, text: &str) -> Doc {
    let mut old = Doc::new(doc.path().unwrap_or(Path::new("")), Buffer::from_text(text));
    old.read_only = true;
    old.focus = false;
    old.restore = true;
    old
}

/// Two triangles, as the sides can cross.
fn link([a, b, c, d]: [Pos2; 4], color: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    for at in [a, b, c, d] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

/// The place in one side for a line in the other one, which is the new one with `from_new`.
fn level(hunks: &[Hunk], line: f32, from_new: bool) -> f32 {
    // Where the same lines go on after the last change above.
    let (mut source, mut target) = (0.0, 0.0);
    for hunk in hunks {
        let (a, b) = if from_new { (&hunk.new, &hunk.old) } else { (&hunk.old, &hunk.new) };
        if line < a.start as f32 {
            break;
        }
        if line < a.end as f32 {
            return b.start as f32 + (line - a.start as f32) / a.len() as f32 * b.len() as f32;
        }
        (source, target) = (a.end as f32, b.end as f32);
    }
    line - source + target
}

/// What to replace in the text, and with what, to have `old` in place of `lines`.
fn put_back(buffer: &Buffer, lines: &Range<usize>, old: &[String]) -> (Range<usize>, String) {
    let ending = buffer.line_ending();
    let (count, end) = (buffer.len_lines(), buffer.len_chars());
    if lines.end < count {
        let text = old.iter().flat_map(|l| [l.as_str(), ending]).collect();
        return (buffer.line_to_char(lines.start)..buffer.line_to_char(lines.end), text);
    }
    // The last line has no line break of its own, so the one before these lines comes or goes.
    let text = old.join(ending);
    match lines.start.checked_sub(1) {
        Some(before) if lines.is_empty() || old.is_empty() => {
            let start = buffer.line_to_char(before) + buffer.line_len(before);
            let text = if old.is_empty() { text } else { format!("{ending}{text}") };
            (start..end, text)
        }
        _ => (buffer.line_to_char(lines.start).min(end)..end, text),
    }
}

/// What changed from `old` to `new`.
fn compare(old: &[String], new: &[String]) -> Vec<Hunk> {
    let hunk = |(a, b): (Range<usize>, Range<usize>)| {
        let small = !a.is_empty() && !b.is_empty() && a.len().max(b.len()) <= WORD_LINES;
        let words = small.then(|| words(&old[a.clone()], &new[b.clone()])).flatten().unwrap_or_default();
        let place = |from: usize, words: Vec<Word>| words.into_iter().map(|(line, at)| (line + from, at)).collect();
        let [left, right] = words;
        Hunk {
            words: [place(a.start, left), place(b.start, right)],
            old: a,
            new: b,
        }
    };
    git::differences(old, new).into_iter().map(hunk).collect()
}

/// The parts that differ, when enough is the same to make that useful.
fn words(old: &[String], new: &[String]) -> Option<[Vec<Word>; 2]> {
    if old.iter().chain(new).map(String::len).sum::<usize>() > 20_000 {
        return None;
    }
    let (a, b) = (pieces(old), pieces(new));
    let texts = |all: &[(String, Word)]| all.iter().map(|p| p.0.clone()).collect::<Vec<_>>();
    let deadline = Instant::now() + std::time::Duration::from_millis(100);
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &texts(&a), &texts(&b), Some(deadline));
    let mut found: [Vec<Word>; 2] = [Vec::new(), Vec::new()];
    let mut same = 0;
    for op in ops {
        if let similar::DiffOp::Equal { old_index, len, .. } = op {
            let kept = a[old_index..old_index + len].iter().filter(|p| !p.0.trim().is_empty());
            same += kept.map(|p| p.1.1.len()).sum::<usize>();
            continue;
        }
        for (side, (all, range)) in [(&a, op.old_range()), (&b, op.new_range())].into_iter().enumerate() {
            for (_, (line, at)) in &all[range] {
                match found[side].last_mut() {
                    Some((l, last)) if l == line && last.end == at.start => last.end = at.end,
                    _ => found[side].push((*line, at.clone())),
                }
            }
        }
    }
    let length = |all: &[(String, Word)]| all.iter().filter(|p| !p.0.trim().is_empty()).map(|p| p.1.1.len()).sum::<usize>();
    (same * 3 >= length(&a).max(length(&b))).then_some(found)
}

/// Lines cut into words, white space and single signs.
fn pieces(lines: &[String]) -> Vec<(String, Word)> {
    let kind = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut all: Vec<(String, Word)> = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        let mut last = 2;
        for (col, c) in text.chars().enumerate() {
            let now = kind(c);
            match all.last_mut() {
                Some((piece, (_, at))) if col > 0 && now == last && now != 2 => {
                    piece.push(c);
                    at.end = col + 1;
                }
                _ => all.push((c.to_string(), (line, col..col + 1))),
            }
            last = now;
        }
    }
    all
}

impl App {
    /// Show a file next to how it was in the last commit. One that was removed has an empty right side.
    pub fn open_diff(&mut self, path: &Path) {
        // A tab can still have the text of a removed file.
        let tab = self.tabs.iter().position(|t| t.path() == Some(path));
        let gone = !path.exists() && tab.is_none_or(|i| !self.tabs[i].buffer.is_modified());
        if let Some(tab) = tab.filter(|_| gone) {
            self.close_now(tab);
        }
        if gone {
            self.leave_welcome();
            self.tabs.push(Doc::new(path, Buffer::missing(path)));
            self.show_tab(self.tabs.len() - 1);
        } else {
            self.open(path);
        }
        let side = self.side;
        if let Some(tab) = self
            .active
            .and_then(|i| self.tabs.get_mut(i))
            .filter(|t| t.path() == Some(path) && t.media.is_none())
        {
            tab.diff = Some(Box::new(Diff::new(tab, side)));
        }
    }

    /// Compare the active file with the last commit, or go back to just the file.
    pub fn toggle_diff(&mut self) {
        let side = self.side;
        let tab = self.active.and_then(|i| self.tabs.get_mut(i));
        let Some(tab) = tab.filter(|t| t.media.is_none()) else { return };
        if tab.diff.as_ref().is_some_and(|d| d.side == side) {
            tab.close_diff();
        } else {
            tab.diff = Some(Box::new(Diff::new(tab, side)));
        }
        tab.focus = true;
    }

    /// Go to the next or previous change in the active file.
    pub fn step_change(&mut self, back: bool) {
        let Some(tab) = self.active.and_then(|i| self.tabs.get_mut(i)) else { return };
        match tab.step_change(back) {
            Some(true) => {}
            Some(false) if back => self.say("This is the first change in the file."),
            Some(false) => self.say("This is the last change in the file."),
            None => self.say("No changes in this file since the last commit."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(|l| l.trim_end_matches('\r').to_owned()).collect()
    }

    #[test]
    fn every_change_can_be_put_back() {
        let texts = ["a\nb\nc", "a\nb\nc\n", "", "x", "a\nc\n", "a\nb\nc\nd", "b\nc", "a\nB\nnew\nc\n", "\n\n"];
        for old in texts {
            for new in texts {
                for ending in ["\n", "\r\n"] {
                    let mut buffer = Buffer::from_text(&new.replace('\n', ending));
                    // From the last one up, so the lines above keep their numbers.
                    for hunk in compare(&lines(old), &lines(new)).iter().rev() {
                        let (range, text) = put_back(&buffer, &hunk.new, &lines(old)[hunk.old.clone()]);
                        let caret = codecraft_text::Selection::caret(0);
                        buffer.replace(range, &text, codecraft_text::EditKind::Other, caret, caret).unwrap();
                    }
                    assert_eq!(buffer.text().replace("\r\n", "\n"), old, "from {new:?}");
                }
            }
        }
    }

    #[test]
    fn changed_words_are_found_when_most_is_the_same() {
        let found = compare(&lines("x\nlet total = add(one);"), &lines("x\nlet sum = add(one, two);"));
        assert_eq!(found[0].words, [vec![(1, 4..9)], vec![(1, 4..7), (1, 17..22)]]);
        let found = compare(&lines("return first + second;"), &lines("if (!ready) { wait(); }"));
        assert_eq!(found[0].words, [vec![], vec![]]);
    }

    #[test]
    fn both_sides_scroll_to_the_same_text() {
        let hunk = |old, new| Hunk {
            old,
            new,
            words: Default::default(),
        };
        // Four lines were added at 2, and two became one at 10.
        let hunks = [hunk(2..2, 2..6), hunk(10..12, 14..15)];
        let old = |line| level(&hunks, line, true);
        assert_eq!([old(1.0), old(4.0), old(6.0), old(14.5), old(15.0)], [1.0, 2.0, 2.0, 11.0, 12.0]);
        let new = |line| level(&hunks, line, false);
        assert_eq!([new(1.0), new(2.0), new(11.0), new(12.0)], [1.0, 6.0, 14.5, 15.0]);
    }
}
