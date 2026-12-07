//! Giving something in the code another name, everywhere it is used. The language server works out where
//! that is. When it is in more than one file, the changes are shown first.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codecraft_lsp::{Edits, Event, Location, Span};
use codecraft_syntax::Lang;
use codecraft_text::{Buffer, Rope};
use codecraft_theme::Palette;
use egui::text::{LayoutJob, TextFormat};
use egui::{Key, Modifiers, Sense, Stroke, pos2, vec2};

use crate::changes::{Changed, Seen};
use crate::setup::Kind;
use crate::{App, edits, fixes, icons, index, results, words};

/// How long the server may take to find the name.
const ASK_WAIT: Duration = Duration::from_secs(5);
/// How long it may take to find every place.
const WAIT: Duration = Duration::from_secs(60);
const ROW_H: f32 = 24.0;
/// More files that may use a name than this are left to the server to find.
const MAX_FILES: usize = 500;
/// A line shows this much before the name.
const BEFORE: usize = 40;

enum Stage {
    /// The server says whether there is something to rename.
    Asking(u64),
    /// The new name is being typed.
    Typing,
    /// Looking for where it is defined, as TypeScript only finds every place from there.
    Defining(u64),
    /// The server hears about the files it needs first, and is then asked about this place.
    Ready(PathBuf, (u32, u32)),
    Renaming(u64),
    /// The user looks at what will change.
    Preview(Preview),
}

pub struct Rename {
    kind: Kind,
    stage: Stage,
    until: Instant,
    /// The file, revision and caret it started at.
    place: (PathBuf, u64, usize),
    /// Where the name is in that file.
    name: Range<usize>,
    old: String,
    new: String,
    error: Option<String>,
    seen: Seen,
    /// The text field has been given the keyboard.
    started: bool,
}

/// One place that changes.
struct Spot {
    line: usize,
    /// The line around it: what is before the change, what goes, what comes, and what is after it.
    parts: [String; 4],
    on: bool,
}

struct Preview {
    edits: Edits,
    /// The places of each file.
    files: Vec<(PathBuf, String, Vec<Spot>)>,
    picked: usize,
    reveal: bool,
}

/// What is wrong with a new name.
fn problem(lang: Lang, name: &str) -> Option<&'static str> {
    // These mean something in some places only.
    let soft = [
        "abstract",
        "any",
        "as",
        "async",
        "auto",
        "boolean",
        "case",
        "declare",
        "from",
        "get",
        "global",
        "infer",
        "is",
        "keyof",
        "match",
        "module",
        "namespace",
        "never",
        "number",
        "object",
        "of",
        "override",
        "readonly",
        "satisfies",
        "set",
        "string",
        "symbol",
        "type",
        "undefined",
        "union",
        "unique",
        "unknown",
        "_",
    ];
    if name.is_empty() {
        Some("Type a name.")
    } else if !words::is_name(lang, name.trim_start_matches(['#', '\''])) {
        Some("A name has letters, digits and _, and doesn't start with a digit.")
    } else if lang.words().any(|w| w == name) && !soft.contains(&name) {
        Some("The language uses this word itself.")
    } else {
        None
    }
}

/// Where the edits are, for the preview.
fn spots(rope: &Rope, edits: &[(Span, String)]) -> Vec<Spot> {
    let spot = |(span, new): &(Span, String)| {
        let (start, end) = (edits::place(rope, span.0), edits::place(rope, span.1));
        let line = rope.char_to_line(start);
        let before = rope.slice(rope.line_to_char(line)..start).to_string();
        let before = before.trim_start();
        let cut = before.chars().count().saturating_sub(BEFORE);
        let shown: String = before.chars().skip(cut).collect();
        let after = rope.slice(end.max(start)..).lines().next().map(|l| l.to_string()).unwrap_or_default();
        let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        Spot {
            line,
            parts: [
                if cut > 0 { format!("…{shown}") } else { shown },
                one_line(&rope.slice(start..end.max(start)).to_string()),
                one_line(new),
                after.trim_end().to_owned(),
            ],
            on: true,
        }
    };
    edits.iter().map(spot).collect()
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl Rename {
    /// It is on screen and has the keyboard.
    pub fn is_open(&self) -> bool {
        matches!(self.stage, Stage::Typing | Stage::Preview(_))
    }
}

impl App {
    /// Start to rename what is at the caret.
    pub fn start_rename(&mut self, ctx: &egui::Context) {
        self.complete.close();
        self.tips.close();
        let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) else { return };
        doc.anchor = None;
        let doc = &*doc;
        let Some((kind, path)) = Kind::of(doc.lang).filter(|k| *k != Kind::Web).zip(doc.path()) else {
            return self.say("Rename works for TypeScript, JavaScript, Python and Rust.");
        };
        let Some(name) = doc.name_at(doc.sel.head) else {
            return self.say("There is no name at the caret.");
        };
        if self.servers.can(doc).is_none_or(|c| !c.rename) {
            let starting = self.servers.is_starting(kind, doc);
            return self.say(if starting {
                "The language support for this file is still starting. Try again in a moment."
            } else {
                "Rename needs the language support for this file. Languages in the settings shows what is installed."
            });
        }
        let asked = self.servers.can_rename(doc);
        let old = doc.buffer.slice(name.clone());
        self.rename = Some(Rename {
            kind,
            stage: asked.map_or(Stage::Typing, |(_, id)| Stage::Asking(id)),
            until: Instant::now() + ASK_WAIT,
            place: (path.to_path_buf(), doc.buffer.revision(), doc.sel.head),
            name,
            new: old.clone(),
            old,
            error: None,
            seen: Vec::new(),
            started: false,
        });
        ctx.request_repaint_after(ASK_WAIT);
    }

    /// Carry on with what the server said. Runs right after it heard about the latest text.
    pub fn tick_rename(&mut self, answers: &[(Kind, Event)], places: &[(Kind, Event)], ctx: &egui::Context) {
        let Some(mut rename) = self.rename.take() else { return };
        if matches!(rename.stage, Stage::Preview(_)) {
            self.rename = Some(rename);
            return;
        }
        if self.moved_from(&rename.place) {
            self.end_rename();
            // The answer would be about code that is gone.
            if !matches!(rename.stage, Stage::Asking(_) | Stage::Typing) {
                self.say("The rename was dropped because you went on with something else.");
            }
            return;
        }
        if !rename.is_open() && Instant::now() > rename.until {
            self.end_rename();
            return self.say("The rename took too long, so it was dropped.");
        }
        let ours = |all: &&(Kind, Event)| all.0 == rename.kind;
        match &rename.stage {
            Stage::Asking(id) => {
                let answer = answers.iter().filter(ours).find_map(|a| match &a.1 {
                    Event::Named(n, found) if n == id => Some(found.clone()),
                    _ => None,
                });
                match answer {
                    Some(Err(why)) => return self.say(why),
                    Some(Ok(span)) => {
                        let doc = self.active.and_then(|i| self.tabs.get(i));
                        if let Some((doc, span)) = doc.zip(span) {
                            let rope = doc.buffer.rope();
                            rename.name = edits::place(rope, span.0)..edits::place(rope, span.1);
                            rename.old = doc.buffer.slice(rename.name.clone());
                            rename.new.clone_from(&rename.old);
                        }
                        rename.stage = Stage::Typing;
                        ctx.request_repaint();
                    }
                    None => {}
                }
            }
            Stage::Defining(id) => {
                let answer = places.iter().filter(ours).find_map(|a| match &a.1 {
                    Event::Places(n, found) if n == id => Some(found.clone().unwrap_or_default()),
                    _ => None,
                });
                if let Some(found) = answer {
                    self.prepare(&mut rename, &found);
                    ctx.request_repaint();
                }
            }
            Stage::Ready(path, at) => {
                rename.seen = self.seen();
                match self.servers.rename(rename.kind, path, *at, &rename.new) {
                    Some(id) => rename.stage = Stage::Renaming(id),
                    None => return self.end_rename(),
                }
            }
            Stage::Renaming(id) => {
                let answer = answers.iter().filter(ours).find_map(|a| match &a.1 {
                    Event::Renamed(n, found) if n == id => Some(found.clone()),
                    _ => None,
                });
                match answer {
                    Some(Ok(edits)) => return self.renamed(rename, edits, ctx),
                    Some(Err(why)) => {
                        self.end_rename();
                        return self.say(why);
                    }
                    None => {}
                }
            }
            Stage::Typing | Stage::Preview(_) => {}
        }
        self.rename = Some(rename);
    }

    fn end_rename(&mut self) {
        self.servers.know(None);
        self.rename = None;
    }

    /// The new name was typed.
    fn go_rename(&mut self, rename: &mut Rename, ctx: &egui::Context) {
        let Some(doc) = self.active.and_then(|i| self.tabs.get(i)) else { return };
        rename.until = Instant::now() + WAIT;
        ctx.request_repaint_after(WAIT);
        self.note = None;
        let asked = if rename.kind == Kind::TypeScript {
            self.servers.definition(doc)
        } else {
            None
        };
        match asked {
            Some((_, id)) => rename.stage = Stage::Defining(id),
            None => rename.stage = Stage::Ready(rename.place.0.clone(), doc.server_place(rename.name.start)),
        }
        ctx.request_repaint();
    }

    /// Find the place to rename from, and let the server know the files it needs for that.
    fn prepare(&mut self, rename: &mut Rename, defined: &[Location]) {
        let mut files = BTreeMap::new();
        let here = &rename.place.0;
        let elsewhere = |l: &&Location| {
            let ours = l.path.starts_with(&self.root) && !l.path.components().any(|c| c.as_os_str() == "node_modules");
            // An import may have given it another name, which is only used here.
            ours && l.path != *here && self.text_at(l).is_some_and(|text| text == rename.old)
        };
        let target = match defined {
            [one] if elsewhere(&one) => Some((one.path.clone(), one.span.0)),
            _ => None,
        };
        files.extend(target.iter().map(|t| t.0.clone()).chain(self.loose_files(rename)).filter_map(|path| {
            let closed = !self.tabs.iter().any(|t| t.path() == Some(&path));
            let text = closed.then(|| Buffer::open(&path).ok())??.rope().clone();
            Some((path, text))
        }));
        let doc = self.active.and_then(|i| self.tabs.get(i));
        let at = doc.map(|d| d.server_place(rename.name.start)).unwrap_or_default();
        rename.stage = match target {
            Some((path, at)) => Stage::Ready(path, at),
            None => Stage::Ready(here.clone(), at),
        };
        self.servers.know((!files.is_empty()).then_some((rename.kind, files)));
    }

    fn text_at(&self, at: &Location) -> Option<String> {
        let open = self.tabs.iter().find(|t| t.path() == Some(&at.path)).map(|t| t.buffer.rope().clone());
        let rope = open.or_else(|| Some(Buffer::open(&at.path).ok()?.rope().clone()))?;
        let (start, end) = (edits::place(&rope, at.span.0), edits::place(&rope, at.span.1));
        Some(rope.get_slice(start..end)?.to_string())
    }

    /// Without a tsconfig.json or jsconfig.json, TypeScript only knows the files that are open. These have
    /// the name in them.
    fn loose_files(&self, rename: &Rename) -> Vec<PathBuf> {
        let mut up = rename.place.0.ancestors().skip(1).take_while(|f| f.starts_with(&self.root));
        if up.any(|f| f.join("tsconfig.json").is_file() || f.join("jsconfig.json").is_file()) {
            return Vec::new();
        }
        let project = self.index.project();
        let script = |lang| Kind::of(lang) == Some(Kind::TypeScript);
        let all: Vec<PathBuf> = project
            .model
            .files()
            .iter()
            .filter(|f| script(f.lang))
            .map(|f| index::absolute(&self.root, &f.path))
            .collect();
        let mut found = index::each(&all, &|| false, |path| index::read_text(path)?.contains(&rename.old).then(|| path.clone()));
        found.truncate(MAX_FILES);
        found
    }

    /// The server knows what has to change.
    fn renamed(&mut self, mut rename: Rename, edits: Edits, ctx: &egui::Context) {
        self.end_rename();
        let files = match self.changed(&edits, &rename.seen) {
            Ok(files) if files.is_empty() => return self.say(format!("Nothing to rename: “{}” isn't used anywhere.", rename.old)),
            Ok(files) => files,
            Err(why) => return self.say(why),
        };
        if files.len() == 1 && files[0].path == rename.place.0 {
            self.apply_rename(&rename, files, ctx);
            return;
        }
        let mut preview = Vec::new();
        let mut edits = edits;
        // The file it started in comes first, and the places in each from top to bottom.
        edits.files.sort_by_key(|f| (f.0 != rename.place.0, f.0.clone()));
        for (path, list) in &mut edits.files {
            list.sort_by_key(|e| e.0);
            let before = files.iter().find(|f| f.path == *path).map(|f| Rope::from_str(&f.before)).unwrap_or_default();
            preview.push((path.clone(), index::relative(&self.root, path), spots(&before, list)));
        }
        rename.stage = Stage::Preview(Preview {
            edits,
            files: preview,
            picked: 0,
            reveal: false,
        });
        self.rename = Some(rename);
        ctx.request_repaint();
    }

    fn apply_rename(&mut self, rename: &Rename, files: Vec<Changed>, ctx: &egui::Context) {
        self.change_files(&format!("Rename {} to {}", rename.old, rename.new), files, ctx);
        self.focus_editor();
        ctx.request_repaint();
    }

    pub fn focus_editor(&mut self) {
        if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
            doc.focus = true;
        }
    }

    /// Draw the field for the name, or the preview.
    pub fn show_rename(&mut self, ctx: &egui::Context) {
        let Some(mut rename) = self.rename.take() else { return };
        match &mut rename.stage {
            Stage::Typing => match self.name_field(&mut rename, ctx) {
                Some(true) => {
                    self.go_rename(&mut rename, ctx);
                    self.focus_editor();
                }
                Some(false) => return self.focus_editor(),
                None => {}
            },
            Stage::Preview(preview) => {
                let title = format!("Rename {} to {}", rename.old, rename.new);
                match preview.show(ctx, &self.palette, self.look.corners, &title) {
                    Some(true) => {
                        return match self.changed(&preview.picked_edits(), &rename.seen) {
                            Ok(files) => self.apply_rename(&rename, files, ctx),
                            Err(why) => {
                                self.focus_editor();
                                self.say(why);
                            }
                        };
                    }
                    Some(false) => return self.focus_editor(),
                    None => {}
                }
            }
            _ => {}
        }
        self.rename = Some(rename);
    }

    /// The field at the name. Returns true to go on and false to stop.
    fn name_field(&mut self, rename: &mut Rename, ctx: &egui::Context) -> Option<bool> {
        let p = self.palette;
        let doc = self.active.and_then(|i| self.tabs.get_mut(i))?;
        if doc.anchor != Some(rename.name.start) {
            ctx.request_repaint();
        }
        // Scrolled away when it was there before.
        let Some(at) = doc.anchor_to(rename.name.start) else {
            return rename.started.then_some(false);
        };
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            return Some(false);
        }
        let enter = key(Key::Enter);
        let area = egui::Area::new(egui::Id::unique("rename"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(at.left() - 13.0, at.bottom() + 2.0))
            .constrain(true)
            .show(ctx, |ui| {
                let frame = egui::Frame::popup(ui.style()).fill(p.raised).inner_margin(egui::Margin::same(6));
                frame.show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let id = egui::Id::unique("rename-field");
                    let mut field = egui::TextEdit::singleline(&mut rename.new)
                        .id(id)
                        .font(egui::FontId::monospace(13.0))
                        .margin(egui::Margin::symmetric(8, 6))
                        .background_color(p.panel)
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    if !field.response.has_focus() {
                        field.response.request_focus();
                    }
                    if !std::mem::replace(&mut rename.started, true) {
                        // Typing replaces the old name.
                        let end = egui::text::CCursor::new(rename.new.chars().count());
                        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
                        field.state.cursor.set_char_range(Some(all));
                        field.state.store(ui.ctx(), id);
                    }
                    if field.response.changed() {
                        rename.error = None;
                    }
                    match &rename.error {
                        Some(error) => {
                            ui.add(egui::Label::new(egui::RichText::new(error).font(icons::ui_font(12.0)).color(p.error)).wrap());
                        }
                        None => fixes::hint(ui, &p, "Enter to rename, Escape to cancel"),
                    }
                });
            });
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if pressed.is_some_and(|pos| !area.response.rect.contains(pos)) {
            return Some(false);
        }
        if !enter {
            return None;
        }
        rename.new = rename.new.trim().to_owned();
        if rename.new == rename.old {
            return Some(false);
        }
        rename.error = problem(doc.lang, &rename.new).map(str::to_owned);
        rename.error.is_none().then_some(true)
    }
}

impl Preview {
    /// The edits that are ticked.
    fn picked_edits(&self) -> Edits {
        let files = self.edits.files.iter().zip(&self.files).map(|((path, list), (_, _, spots))| {
            let on = list.iter().zip(spots).filter(|(_, s)| s.on).map(|(e, _)| e.clone());
            (path.clone(), on.collect::<Vec<_>>())
        });
        Edits {
            files: files.filter(|f| !f.1.is_empty()).collect(),
            partial: false,
        }
    }

    /// Every row: a file, or a place in it.
    fn rows(&self) -> Vec<(usize, Option<usize>)> {
        let rows = |(f, file): (usize, &(PathBuf, String, Vec<Spot>))| std::iter::once((f, None)).chain((0..file.2.len()).map(move |s| (f, Some(s))));
        self.files.iter().enumerate().flat_map(rows).collect()
    }

    fn toggle(&mut self, (file, spot): (usize, Option<usize>)) {
        let spots = &mut self.files[file].2;
        match spot {
            Some(spot) => spots[spot].on = !spots[spot].on,
            None => {
                let on = !spots.iter().all(|s| s.on);
                spots.iter_mut().for_each(|s| s.on = on);
            }
        }
    }

    /// Returns true to go on and false to stop.
    fn show(&mut self, ctx: &egui::Context, p: &Palette, corners: codecraft_theme::Corners, title: &str) -> Option<bool> {
        let rows = self.rows();
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowDown) {
            self.picked = (self.picked + 1) % rows.len().max(1);
            self.reveal = true;
        } else if key(Key::ArrowUp) {
            self.picked = (self.picked + rows.len().saturating_sub(1)) % rows.len().max(1);
            self.reveal = true;
        } else if key(Key::Space)
            && let Some(row) = rows.get(self.picked)
        {
            self.toggle(*row);
        }
        let on = |files: &[(PathBuf, String, Vec<Spot>)]| {
            let each = files.iter().map(|f| f.2.iter().filter(|s| s.on).count());
            (each.clone().sum::<usize>(), each.filter(|n| *n > 0).count())
        };
        let (places, files) = on(&self.files);
        let mut done = (key(Key::Enter) && places > 0).then_some(true);
        let frame = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(corners.radii().popup)
            .inner_margin(egui::Margin::same(14));
        let id = egui::Id::unique("rename-preview");
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 80.0));
        let modal = egui::Modal::new(id).area(area).frame(frame).show(ctx, |ui| {
            let window = ctx.content_rect().size();
            ui.set_width(760.0_f32.min(window.x - 60.0));
            ui.label(egui::RichText::new(title).font(icons::semibold(15.0)).color(p.text));
            let text = format!("{} in {} will change.", count(places, "place"), count(files, "file"));
            ui.label(egui::RichText::new(text).color(p.muted));
            ui.add_space(8.0);
            let height = (window.y - 280.0).clamp(120.0, 420.0).min(rows.len() as f32 * ROW_H);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut scroll = egui::ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .auto_shrink([false, true]);
                if std::mem::take(&mut self.reveal) {
                    scroll = scroll.vertical_scroll_offset((self.picked as f32 * ROW_H - height / 2.0).max(0.0));
                }
                scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                    for n in range {
                        self.row(ui, p, corners.radii().small, n, rows[n]);
                    }
                });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let keys = "Space to leave one out";
                ui.label(egui::RichText::new(keys).font(icons::ui_font(12.0)).color(p.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = |label: &str| egui::Button::new(egui::RichText::new(label).color(p.text)).min_size(vec2(84.0, 30.0));
                    if ui.add_enabled(places > 0, button("Rename").fill(p.select)).clicked() {
                        done = Some(true);
                    }
                    if ui.add(button("Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
        });
        done.or(modal.should_close().then_some(false))
    }

    fn row(&mut self, ui: &mut egui::Ui, p: &Palette, radius: u8, n: usize, row: (usize, Option<usize>)) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let picked = self.picked == n;
        if picked || resp.hovered() {
            ui.painter().rect_filled(rect, radius, if picked { p.select_soft } else { p.hover });
        }
        let (path, rel, spots) = &self.files[row.0];
        let quiet = if picked { p.text } else { p.muted };
        let left = if row.1.is_some() { 30.0 } else { 6.0 };
        let on = row.1.map_or(spots.iter().all(|s| s.on), |s| spots[s].on);
        let tick = egui::Rect::from_center_size(pos2(rect.left() + left + 8.0, rect.center().y), vec2(14.0, 14.0));
        ui.painter().rect_stroke(tick, 3.0, Stroke::new(1.0, quiet), egui::StrokeKind::Inside);
        if on {
            let points = [vec2(-3.5, 0.0), vec2(-1.0, 2.5), vec2(3.5, -2.5)].map(|v| tick.center() + v);
            ui.painter().line(points.to_vec(), Stroke::new(1.75, p.text));
        }
        let label = match row.1 {
            None => {
                icons::file_badge(ui, p, path, pos2(rect.left() + 38.0, rect.center().y));
                let name = Path::new(rel).file_name().unwrap_or_default().to_string_lossy().into_owned();
                let mut job = LayoutJob::default();
                job.append(&name, 0.0, TextFormat::simple(icons::semibold(13.0), p.text));
                let folder = rel.strip_suffix(&name).unwrap_or_default().trim_end_matches('/');
                for text in [folder.to_owned(), spots.len().to_string()].iter().filter(|t| !t.is_empty()) {
                    job.append(text, 10.0, TextFormat::simple(icons::ui_font(12.0), quiet));
                }
                results::line(ui, rect, 54.0, 12.0, job);
                rel.clone()
            }
            Some(s) => {
                let Spot { line, parts, on } = &spots[s];
                let mono = egui::FontId::monospace(12.5);
                let number = (line + 1).to_string();
                ui.painter().text(
                    pos2(rect.left() + 92.0, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    &number,
                    mono.clone(),
                    quiet,
                );
                let plain = TextFormat::simple(mono, if *on { p.text } else { quiet });
                let gone = TextFormat {
                    strikethrough: Stroke::new(1.0, quiet),
                    color: quiet,
                    ..plain.clone()
                };
                let new = TextFormat {
                    background: p.indicator.gamma_multiply(0.3),
                    ..plain.clone()
                };
                let mut job = LayoutJob::default();
                job.append(&parts[0], 0.0, plain.clone());
                if *on {
                    job.append(&parts[1], 0.0, gone);
                    job.append(&parts[2], if parts[1].is_empty() { 0.0 } else { 4.0 }, new);
                } else {
                    job.append(&parts[1], 0.0, plain.clone());
                }
                job.append(&parts[3], 0.0, plain);
                results::line(ui, rect, 104.0, 12.0, job);
                format!("Line {number}: {}{}{}", parts[0], parts[2], parts[3])
            }
        };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &label));
        if resp.clicked() {
            self.picked = n;
            self.toggle(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_have_to_be_names() {
        let fine = |lang, name| problem(lang, name).is_none();
        assert!(fine(Lang::TypeScript, "$total") && fine(Lang::TypeScript, "type") && fine(Lang::TypeScript, "#secret"));
        assert!(fine(Lang::Python, "größe") && fine(Lang::Rust, "'a"));
        for name in ["", "2nd", "a b", "a-b", "class"] {
            assert!(!fine(Lang::TypeScript, name) && !fine(Lang::Python, name), "{name}");
        }
    }

    #[test]
    fn only_what_is_ticked_changes() {
        let rope = Rope::from_str("let a = 1;\n  f(a, a)\n");
        let edits = vec![(((0, 4), (0, 5)), "b".to_owned()), (((1, 4), (1, 5)), "b".to_owned())];
        let places = spots(&rope, &edits);
        assert_eq!((places[1].line, places[1].parts.join("|")), (1, "f(|a|b|, a)".to_owned()));
        let path = PathBuf::from("a.ts");
        let mut preview = Preview {
            edits: Edits {
                files: vec![(path.clone(), edits.clone())],
                partial: false,
            },
            files: vec![(path.clone(), "a.ts".to_owned(), places)],
            picked: 0,
            reveal: false,
        };
        preview.toggle((0, Some(0)));
        assert_eq!(preview.picked_edits().files, [(path, edits[1..].to_vec())]);
        preview.toggle((0, None));
        assert_eq!(preview.picked_edits(), preview.edits, "a file with some left out gets all of them");
        preview.toggle((0, None));
        assert!(preview.picked_edits().files.is_empty());
    }
}
