//! The code editor: one open document and the view that edits it.
//! Keyboard, mouse and clipboard go through `codecraft_text`'s cursor and ops modules; this file
//! draws the text, gutter, selection and caret, and keeps per-line caches in step with edits.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use codecraft_text::{Buffer, DiskCheck, DiskVersion, EditKind, Selection, TextError, cursor, ops};
use codecraft_theme::Palette;
use egui::text::{CCursor, LayoutJob};
use egui::{Color32, Event, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::colors;
use crate::git::{self, LineMark};
use crate::icons::{self, Icon};
use crate::syntax::{self, Kind, Lang};

pub const LINE_H: f32 = 22.0;
// Gutter columns, left to right: line number, breakpoint, fold, change bar.
const NUM_W: f32 = 52.0;
const MARK_W: f32 = 18.0;
const FOLD_W: f32 = 14.0;
const VC_W: f32 = 6.0;
const GUTTER_W: f32 = NUM_W + MARK_W + FOLD_W + VC_W;
const TEXT_PAD: f32 = 10.0;
const TEXT_X: f32 = GUTTER_W + TEXT_PAD;
const TAB_COLUMNS: usize = 4;
const BLINK: Duration = Duration::from_millis(530);
const BREAKPOINT: Color32 = Color32::from_rgb(0xE5, 0x58, 0x4A);
/// Change bars are recomputed this long after the last edit.
const MARKS_DELAY: Duration = Duration::from_millis(300);
/// Files longer than this skip the live comparison with the last commit.
const MARKS_MAX_LINES: usize = 50_000;
/// Room left before a colour value for its colour box, and the box's side.
const SWATCH_SPACE: f32 = 16.0;
const SWATCH_BOX: f32 = 10.0;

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

pub struct Doc {
    pub name: String,
    pub buffer: Buffer,
    pub lang: Lang,
    /// The lexer state each line starts in.
    states: Vec<syntax::State>,
    marks: Vec<Option<LineMark>>,
    /// The file at the last commit, for change bars.
    head: Option<Vec<String>>,
    marks_due: Option<Instant>,
    breakpoints: BTreeSet<usize>,
    pub sel: Selection,
    /// The column vertical moves try to keep.
    preferred: Option<usize>,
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
    scroll: Vec2,
    view: Vec2,
    picker: Option<Picker>,
    /// Another program changed the file while this tab had unsaved changes; the user has to choose.
    pub conflict: Option<DiskVersion>,
}

/// The clipboard text the last whole-line copy put there, so pasting it inserts a line.
#[derive(Default)]
pub struct LineClip(pub Option<String>);

impl Doc {
    pub fn new(path: &Path, buffer: Buffer) -> Doc {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lang = Lang::from_path(path);
        let lines = all_lines(&buffer);
        let states = syntax::line_states(lang, lines.iter().map(|l| expand_tabs(l)).collect::<Vec<_>>().iter().map(String::as_str));
        let (indent_label, indent_unit) = detect_indent(&lines);
        let mut doc = Doc {
            name,
            buffer,
            lang,
            states,
            marks: Vec::new(),
            head: None,
            marks_due: None,
            breakpoints: BTreeSet::new(),
            sel: Selection::caret(0),
            preferred: None,
            indent_label,
            indent_unit,
            reveal: false,
            jump: false,
            focus: true,
            had_focus: false,
            blink_from: Instant::now(),
            scroll: Vec2::ZERO,
            view: Vec2::ZERO,
            picker: None,
            conflict: None,
        };
        doc.set_head(git::head_lines(path));
        doc
    }

    /// Pick up changes other programs made to the file: reload it, or with unsaved changes set
    /// `conflict` instead.
    pub fn check_disk(&mut self) -> Result<(), TextError> {
        self.conflict = None;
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
        self.sel = self.buffer.reload(version, self.sel)?;
        self.preferred = None;
        self.sync();
        Ok(())
    }

    pub fn path(&self) -> Option<&Path> {
        self.buffer.path()
    }

    /// Take the file's committed lines and redo the change bars.
    pub fn set_head(&mut self, head: Option<Vec<String>>) {
        if self.head != head || self.marks.is_empty() {
            self.head = head;
            self.update_marks();
        }
    }

    fn update_marks(&mut self) {
        self.marks_due = None;
        let lines = self.buffer.len_lines();
        self.marks = match &self.head {
            Some(head) if lines <= MARKS_MAX_LINES => git::line_marks(head, &all_lines(&self.buffer)),
            _ => vec![None; lines],
        };
    }

    /// Line and column (from 1) of the caret, counting a tab as four columns.
    pub fn caret_line_col(&self) -> (usize, usize) {
        let (line, col) = cursor::line_col(&self.buffer, self.sel.head);
        let text = self.buffer.line(line).unwrap_or_default();
        (line + 1, display_col(&text, col) + 1)
    }

    /// Bring per-line caches (syntax states, change bars, breakpoints) in step with the buffer.
    fn sync(&mut self) {
        let changes = self.buffer.take_changes();
        if changes.is_empty() {
            return;
        }
        let mut dirty = usize::MAX;
        let mut touched_end = 0;
        for c in changes {
            let end = (c.first + c.removed).min(self.states.len());
            let first = c.first.min(end);
            self.states.splice(first..end, std::iter::repeat_n(syntax::State::Normal, c.added));
            let end = (c.first + c.removed).min(self.marks.len());
            self.marks.splice(c.first.min(end)..end, std::iter::repeat_n(None, c.added));
            let delta = c.added as isize - c.removed as isize;
            self.breakpoints = self
                .breakpoints
                .iter()
                .filter_map(|&b| {
                    if b < c.first + c.added.min(c.removed) {
                        Some(b)
                    } else if b < c.first + c.removed {
                        None
                    } else {
                        Some(b.saturating_add_signed(delta))
                    }
                })
                .collect();
            dirty = dirty.min(first);
            touched_end = touched_end.max(c.first + c.added);
        }
        let lines = self.buffer.len_lines();
        self.states.resize(lines, syntax::State::Normal);
        self.marks.resize(lines, None);
        // Re-lex from the first changed line until the state flowing out matches what was there.
        let mut state = match dirty.checked_sub(1) {
            Some(prev) => syntax::line(self.lang, &expand_tabs(&self.buffer.line(prev).unwrap_or_default()), self.states[prev]).1,
            None => syntax::State::Normal,
        };
        for i in dirty..lines {
            if i >= touched_end && self.states[i] == state {
                break;
            }
            self.states[i] = state;
            state = syntax::line(self.lang, &expand_tabs(&self.buffer.line(i).unwrap_or_default()), state).1;
        }
        self.marks_due = Some(Instant::now() + MARKS_DELAY);
    }

    /// Run a command that edits; afterwards the caret is shown and kept in view.
    fn edit(&mut self, f: impl FnOnce(&mut Buffer, &mut Selection, &ops::Options) -> Result<(), codecraft_text::TextError>) -> Option<String> {
        let indent = self.indent_unit.clone();
        let options = ops::Options {
            indent: &indent,
            colon_opens_block: self.lang == Lang::Python,
            line_comment: self.lang.line_comment(),
        };
        let result = f(&mut self.buffer, &mut self.sel, &options);
        self.after_move(true);
        self.sync();
        result.err().map(|e| e.to_string())
    }

    /// Select `range` and scroll to it.
    pub fn select(&mut self, range: std::ops::Range<usize>) {
        self.sel = Selection::new(range.start, range.end);
        self.buffer.seal();
        self.after_move(false);
        self.jump = true;
    }

    pub fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    fn move_to(&mut self, head: usize, extend: bool) {
        self.sel = if extend {
            Selection::new(self.sel.anchor, head)
        } else {
            Selection::caret(head)
        };
        self.buffer.seal();
        self.after_move(false);
    }

    fn after_move(&mut self, keep_preferred: bool) {
        if !keep_preferred {
            self.preferred = None;
        }
        self.reveal = true;
        self.blink_from = Instant::now();
    }

    /// Undo or redo, restoring the selection from that step.
    pub fn undo(&mut self, redo: bool) {
        let sel = if redo { self.buffer.redo() } else { self.buffer.undo() };
        if let Some(sel) = sel {
            self.sel = Selection::new(sel.anchor.min(self.buffer.len_chars()), sel.head.min(self.buffer.len_chars()));
            self.after_move(false);
            self.sync();
        }
    }
}

/// What the view asks the app to do.
#[derive(Default)]
pub struct Outcome {
    pub error: Option<String>,
}

/// Draw `doc` in the rest of `ui` and apply this frame's input to it. With `blocked` a dialog is
/// open and the keyboard belongs to it. `matches` are the search results to highlight, in order.
pub fn show(ui: &mut Ui, doc: &mut Doc, p: &Palette, clip: &mut LineClip, matches: &[std::ops::Range<usize>], blocked: bool) -> Outcome {
    let mut out = Outcome::default();
    if let Some(due) = doc.marks_due {
        if Instant::now() >= due {
            doc.update_marks();
        } else {
            ui.ctx().request_repaint_after(due - Instant::now());
        }
    }

    let id = egui::Id::unique("code-editor");
    let window_focused = ui.input(|i| i.focused);
    match ui.memory(egui::Memory::focused) {
        _ if blocked => {
            ui.memory_mut(|m| m.surrender_focus(id));
            // Take the keyboard back once the dialog is gone.
            doc.focus = true;
        }
        Some(f) if f == id => doc.had_focus = true,
        Some(_) => doc.had_focus = false,
        None if doc.had_focus && window_focused => doc.focus = true,
        None => {}
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if doc.focus && !blocked {
        ui.memory_mut(|m| m.request_focus(id));
        doc.focus = false;
        doc.blink_from = Instant::now();
    }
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
        keyboard(ui, doc, clip, &mut out);
    }

    let mono = egui::FontId::new(13.5, egui::FontFamily::Monospace);
    let area = ui.available_rect_before_wrap();
    let hovering = ui.rect_contains_pointer(area);
    let lines = doc.buffer.len_lines();
    // `show_rows` adds this to every row's height, which would put lines further and further off.
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut scroll = egui::ScrollArea::both().id_salt(doc.path().map(Path::to_path_buf)).auto_shrink(false);
    if doc.reveal {
        doc.reveal = false;
        scroll = scroll.scroll_offset(reveal_offset(ui, doc, p, &mono));
        doc.jump = false;
    }

    let python = doc.lang == Lang::Python;
    let output = scroll.show_rows(ui, LINE_H, lines, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let clip_rect = ui.clip_rect();
        let top = ui.cursor().top();
        let line0_y = top - range.start as f32 * LINE_H;
        let width = ui.available_width().max(clip_rect.width());
        let rows = Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(width, range.len() as f32 * LINE_H));
        let resp = ui.interact(rows, id, Sense::click_and_drag());
        let gutter_x = clip_rect.left();
        let text_left = rows.left() + TEXT_X;

        // Mouse: pointer position to a buffer position, and the colour box under it (as a picker for
        // that colour) if there is one.
        let hit = |doc: &Doc, pos: egui::Pos2| -> (usize, usize, Option<Picker>) {
            let line = (((pos.y - line0_y) / LINE_H).floor().max(0.0) as usize).min(lines.saturating_sub(1));
            let text = doc.buffer.line(line).unwrap_or_default();
            let state = doc.states.get(line).copied().unwrap_or_default();
            let (job, swatches) = highlight_swatches(p, doc.lang, &expand_tabs(&text), state, &mono);
            let galley = ui.painter().layout_job(job);
            let display: usize = galley.cursor_from_pos(vec2(pos.x - text_left, LINE_H / 2.0)).index.into();
            let line_start = doc.buffer.line_to_char(line);
            let galley_top = line0_y + line as f32 * LINE_H + LINE_H / 2.0 - galley.size().y / 2.0;
            let picker = swatches.into_iter().find_map(|sw| {
                let r = swatch_rect(&galley, sw.range.start).translate(vec2(text_left, galley_top));
                let start = line_start + char_col(&text, sw.range.start);
                r.expand(2.0).contains(pos).then(|| Picker {
                    start,
                    text: doc.buffer.slice(start..start + sw.range.len()),
                    format: sw.format,
                    hsva: egui::ecolor::Hsva::from_srgba_unmultiplied(sw.rgba),
                    anchor: pos2(r.left() - 6.0, r.bottom() + 6.0),
                })
            });
            (line, cursor::pos(&doc.buffer, line, char_col(&text, display)), picker)
        };
        if let Some(pos) = resp.interact_pointer_pos() {
            let in_gutter = pos.x < gutter_x + GUTTER_W;
            let (line, at, swatch) = hit(doc, pos);
            let shift = ui.input(|i| i.modifiers.shift);
            if resp.drag_started() || resp.clicked() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if !in_gutter && resp.clicked() && swatch.is_some() {
                // One undo step for everything picked until the picker closes.
                doc.buffer.seal();
                doc.picker = swatch;
            } else if in_gutter && resp.clicked() {
                if pos.x >= gutter_x + NUM_W {
                    if !doc.breakpoints.remove(&line) {
                        doc.breakpoints.insert(line);
                    }
                } else {
                    let span = cursor::line_span(&doc.buffer, line, line);
                    doc.sel = Selection::new(span.start, span.end);
                    doc.buffer.seal();
                }
            } else if !in_gutter && resp.triple_clicked() {
                let span = cursor::line_span(&doc.buffer, line, line);
                doc.sel = Selection::new(span.start, span.end);
            } else if !in_gutter && resp.double_clicked() {
                let word = cursor::word_at(&doc.buffer, at);
                doc.sel = Selection::new(word.start, word.end);
            } else if resp.drag_started() && !in_gutter {
                doc.move_to(at, shift);
            } else if resp.dragged() && !in_gutter {
                doc.sel = Selection::new(doc.sel.anchor, at);
                doc.reveal = true;
            } else if resp.clicked() && !in_gutter {
                doc.move_to(at, shift);
            }
        }
        if resp.hovered()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let icon = if pos.x < gutter_x + GUTTER_W {
                egui::CursorIcon::Default
            } else if hit(doc, pos).2.is_some() {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Text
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
        for index in range.clone() {
            let row = Rect::from_min_size(pos2(rows.left(), line0_y + index as f32 * LINE_H), vec2(width, LINE_H));
            let y = row.center().y;
            let text = doc.buffer.line(index).unwrap_or_default();
            let shown = expand_tabs(&text);
            let state = doc.states.get(index).copied().unwrap_or_default();
            let (job, swatches) = highlight_swatches(p, doc.lang, &shown, state, &mono);
            let galley = painter.layout_job(job);
            let current = index == caret_line;
            if current {
                painter.rect_filled(Rect::from_x_y_ranges(clip_rect.x_range(), row.y_range()), 0.0, p.caret_line);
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
            let span = |range: &std::ops::Range<usize>| {
                let x = |at: usize| {
                    galley
                        .pos_from_cursor(CCursor::new(display_col(&text, at.saturating_sub(start).min(len))))
                        .min
                        .x
                };
                let past_end = if range.end > start + len { 7.0 } else { 0.0 };
                Rect::from_x_y_ranges(text_left + x(range.start)..=text_left + x(range.end) + past_end, row.y_range())
            };
            let on_line = matches.partition_point(|m| m.end <= start);
            let on_line = matches[on_line..].iter().take_while(|m| m.start < next);
            for m in on_line.clone() {
                painter.rect_filled(span(m).shrink2(vec2(0.0, 1.0)), 2.0, p.select_soft);
            }
            if !sel_range.is_empty() && sel_range.start < next && sel_range.end > start {
                painter.rect_filled(span(&sel_range), 0.0, p.select);
            }
            for m in on_line {
                let color = if *m == sel_range { p.indicator } else { p.indicator.gamma_multiply(0.45) };
                painter.rect_stroke(span(m).shrink2(vec2(0.0, 1.0)), 2.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
            }
            painter.galley(pos2(text_left, y - galley.size().y / 2.0), galley.clone(), p.text);
            for sw in &swatches {
                let rect = swatch_rect(&galley, sw.range.start).translate(vec2(text_left, y - galley.size().y / 2.0));
                paint_swatch(&painter, rect, sw.rgba, p);
            }
            if current && caret_on {
                let col = cursor::line_col(&doc.buffer, doc.sel.head).1;
                let x = text_left + galley.pos_from_cursor(CCursor::new(display_col(&text, col))).min.x;
                painter.rect_filled(Rect::from_min_size(pos2(x - 1.0, y - 9.0), vec2(2.0, 18.0)), 0.0, p.caret);
                ui.ctx().output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        should_interrupt_composition: false,
                        rect: area,
                        cursor_rect: Rect::from_min_size(pos2(x, y - 9.0), vec2(2.0, 18.0)),
                    })
                });
            }

            // The gutter stays put while the text scrolls sideways under it.
            let gutter = Rect::from_x_y_ranges(gutter_x..=gutter_x + GUTTER_W + TEXT_PAD - 4.0, row.y_range());
            painter.rect_filled(gutter, 0.0, if current { p.caret_line } else { p.editor });
            painter.text(
                pos2(gutter_x + NUM_W - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                (index + 1).to_string(),
                mono.clone(),
                if current { p.text } else { p.line_number },
            );
            let mark = Rect::from_min_size(pos2(gutter_x + NUM_W, row.top()), vec2(MARK_W, LINE_H));
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let mark_hover = pointer.is_some_and(|pos| row.y_range().contains(pos.y) && pos.x >= mark.left() && pos.x < mark.right() + FOLD_W);
            if doc.breakpoints.contains(&index) {
                painter.circle_filled(mark.center(), 8.0, BREAKPOINT.gamma_multiply(0.18));
                painter.circle_filled(mark.center(), 6.0, BREAKPOINT);
            } else if mark_hover {
                painter.circle_filled(mark.center(), 6.0, BREAKPOINT.gamma_multiply(0.35));
            }
            let trimmed = shown.trim_end();
            let opens = trimmed.ends_with('{') || trimmed.ends_with('[') || trimmed.ends_with('(') || (python && trimmed.ends_with(':'));
            if hovering && opens {
                icons::paint(ui, Icon::ChevD, pos2(mark.right() + FOLD_W / 2.0, y), 12.0, p.faint);
            }
            let vc = mark.right() + FOLD_W;
            let bar = |color| painter.rect_filled(Rect::from_min_size(pos2(vc + 1.0, row.top()), vec2(4.0, LINE_H)), 1.0, color);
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
            ui.allocate_space(vec2(TEXT_X + galley.size().x + 40.0, LINE_H));
        }
    });
    doc.scroll = output.state.clamped_offset();
    doc.view = output.inner_rect.size();
    color_picker(ui, doc, id, &mut out);
    out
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

/// A scroll offset that keeps the caret on screen, moving as little as possible.
fn reveal_offset(ui: &Ui, doc: &Doc, p: &Palette, mono: &egui::FontId) -> Vec2 {
    let mut off = doc.scroll;
    if doc.view == Vec2::ZERO {
        return off;
    }
    let (line, col) = cursor::line_col(&doc.buffer, doc.sel.head);
    let y = line as f32 * LINE_H;
    if doc.jump && (y < off.y || y + LINE_H > off.y + doc.view.y) {
        off.y = (y - doc.view.y / 3.0).max(0.0);
    } else if y < off.y {
        off.y = y;
    } else if y + LINE_H > off.y + doc.view.y {
        off.y = y + LINE_H - doc.view.y;
    }
    let text = doc.buffer.line(line).unwrap_or_default();
    let galley = ui.painter().layout_job(highlight(
        p,
        doc.lang,
        &expand_tabs(&text),
        doc.states.get(line).copied().unwrap_or_default(),
        mono,
    ));
    let x = TEXT_X + galley.pos_from_cursor(CCursor::new(display_col(&text, col))).min.x;
    if x < off.x + TEXT_X {
        off.x = (x - TEXT_X - 40.0).max(0.0);
    } else if x > off.x + doc.view.x - 12.0 {
        off.x = x - doc.view.x + 60.0;
    }
    off
}

fn keyboard(ui: &mut Ui, doc: &mut Doc, clip: &mut LineClip, out: &mut Outcome) {
    let events = ui.input(|i| i.events.clone());
    let page = ((doc.view.y / LINE_H).floor() as isize - 1).max(1);
    for event in events {
        match event {
            Event::Text(text) if !text.chars().any(char::is_control) => {
                out.error = doc.edit(|b, s, _| ops::type_text(b, s, &text)).or(out.error.take());
            }
            Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty() => {
                out.error = doc.edit(|b, s, _| ops::type_text(b, s, &text)).or(out.error.take());
            }
            Event::Copy => {
                let (text, line) = ops::copy(&doc.buffer, doc.sel);
                clip.0 = line.then(|| text.clone());
                ui.ctx().copy_text(text);
            }
            Event::Cut => {
                let mut copied = None;
                out.error = doc
                    .edit(|b, s, _| {
                        copied = Some(ops::cut(b, s)?);
                        Ok(())
                    })
                    .or(out.error.take());
                if let Some((text, line)) = copied {
                    clip.0 = line.then(|| text.clone());
                    ui.ctx().copy_text(text);
                }
            }
            Event::Paste(text) => {
                let line = clip.0.as_deref().is_some_and(|c| c.replace("\r\n", "\n") == text.replace("\r\n", "\n"));
                out.error = doc.edit(|b, s, _| ops::paste(b, s, &text, line)).or(out.error.take());
            }
            Event::Key {
                key, pressed: true, modifiers, ..
            } => key_press(doc, key, modifiers, page, out),
            _ => {}
        }
    }
}

fn key_press(doc: &mut Doc, key: Key, m: Modifiers, page: isize, out: &mut Outcome) {
    let b = &doc.buffer;
    let head = doc.sel.head;
    let shift = m.shift;
    let word = m.command;
    let mut err = None;
    match key {
        Key::ArrowLeft if !m.alt => {
            let to = if !shift && !doc.sel.is_empty() && !word {
                doc.sel.range().start
            } else if word {
                cursor::word_left(b, head)
            } else {
                cursor::left(b, head)
            };
            doc.move_to(to, shift);
        }
        Key::ArrowRight if !m.alt => {
            let to = if !shift && !doc.sel.is_empty() && !word {
                doc.sel.range().end
            } else if word {
                cursor::word_right(b, head)
            } else {
                cursor::right(b, head)
            };
            doc.move_to(to, shift);
        }
        Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown if !m.alt && !m.command => {
            let lines = match key {
                Key::ArrowUp => -1,
                Key::ArrowDown => 1,
                Key::PageUp => -page,
                _ => page,
            };
            let column = doc.preferred.unwrap_or_else(|| cursor::line_col(b, head).1);
            let to = cursor::vertical(b, head, lines, column);
            doc.move_to(to, shift);
            doc.preferred = Some(column);
        }
        Key::Home => {
            let to = if word { 0 } else { cursor::home(b, head) };
            doc.move_to(to, shift);
        }
        Key::End => {
            let to = if word { b.len_chars() } else { cursor::end(b, head) };
            doc.move_to(to, shift);
        }
        Key::A if m.command => {
            doc.sel = Selection::new(0, b.len_chars());
            doc.buffer.seal();
        }
        Key::Escape => {
            if !doc.sel.is_empty() {
                doc.move_to(head, false);
            }
        }
        Key::Enter => err = doc.edit(ops::newline),
        Key::Backspace => err = doc.edit(|b, s, o| ops::backspace(b, s, o, word)),
        Key::Delete => err = doc.edit(|b, s, _| ops::delete(b, s, word)),
        Key::Tab if shift => err = doc.edit(ops::outdent),
        Key::Tab => err = doc.edit(ops::indent),
        Key::Z if m.command => doc.undo(shift),
        Key::D if m.command => err = doc.edit(|b, s, _| ops::duplicate(b, s)),
        Key::Y if m.command => err = doc.edit(|b, s, _| ops::delete_lines(b, s)),
        Key::Slash if m.command => err = doc.edit(ops::toggle_comment),
        _ => {}
    }
    if err.is_some() {
        out.error = err;
    }
}

/// Syntax-coloured layout for one line of code.
pub fn highlight(p: &Palette, lang: Lang, text: &str, state: syntax::State, font: &egui::FontId) -> LayoutJob {
    highlight_swatches(p, lang, text, state, font).0
}

/// Syntax-coloured layout for one (tab-expanded) line, with room left before each colour value for
/// its colour box, and those colours (columns are display columns).
fn highlight_swatches(p: &Palette, lang: Lang, text: &str, state: syntax::State, font: &egui::FontId) -> (LayoutJob, Vec<colors::Swatch>) {
    let s = p.syntax;
    let mut job = LayoutJob::default();
    let (runs, _) = syntax::line(lang, text, state);
    let swatches = colors::in_runs(lang, text, &runs);
    // Split runs where a colour starts, so that piece can carry the leading space.
    let mut pieces: Vec<(std::ops::Range<usize>, Kind, f32)> = Vec::with_capacity(runs.len() + swatches.len());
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
        let color = match kind {
            Kind::Text => p.text,
            Kind::Keyword => s.keyword,
            Kind::String => s.string,
            Kind::Type => s.type_name,
            Kind::Number => s.number,
            Kind::Comment => s.comment,
            Kind::Function => s.function,
            Kind::Constant => s.constant,
            Kind::Punct => p.muted,
        };
        let mut format = egui::TextFormat::simple(font.clone(), color);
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

fn all_lines(buffer: &Buffer) -> Vec<String> {
    (0..buffer.len_lines()).map(|i| buffer.line(i).unwrap_or_default()).collect()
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
    // The smallest step most lines are a multiple of.
    let unit = [2, 4, 3, 8]
        .into_iter()
        .find(|u| {
            let fit: usize = widths.iter().enumerate().filter(|(w, _)| *w % u == 0).map(|(_, c)| c).sum();
            spaces > 0 && widths[*u] > 0 && fit * 10 >= spaces * 9
        })
        .unwrap_or(4);
    (format!("{unit} spaces"), " ".repeat(unit))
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
        let path = std::env::temp_dir().join(format!("codecraft-doc-{}.ts", std::process::id()));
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
}
