//! Local history: earlier versions of files, kept apart from Git. A version is stored when a file is
//! opened, saved or changed by another program, and now and then while it has unsaved changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codecraft_theme::Palette;
use egui::{Color32, Sense, Stroke, Ui, pos2, vec2};
use similar::{ChangeTag, TextDiff};

use crate::editor::Doc;
use crate::files::follow;
use crate::icons;

/// Unsaved changes are stored this long after the last version.
const EVERY: Duration = Duration::from_secs(60);
/// Larger files are left out.
const MAX_BYTES: usize = 2 * 1024 * 1024;
/// The oldest versions past these limits are deleted.
const MAX_VERSIONS: usize = 100;
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const ROW_H: f32 = 20.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    /// Milliseconds since 1970.
    time: u64,
    file: PathBuf,
}

/// The comparison on show, and the version, file and revision it is for.
struct Compared {
    key: (PathBuf, PathBuf, u64),
    text: String,
    lines: Vec<(ChangeTag, Option<usize>, String)>,
}

pub struct History {
    /// `None` keeps nothing.
    dir: Option<PathBuf>,
    /// The revision stored last for each open file, and when.
    stored: HashMap<PathBuf, (u64, Instant)>,
    /// The file the list is for, and its versions, newest first.
    list: Option<(PathBuf, Vec<Version>)>,
    picked: Option<PathBuf>,
    compared: Option<Compared>,
}

impl History {
    pub fn new(dir: Option<PathBuf>) -> History {
        History {
            dir,
            stored: HashMap::new(),
            list: None,
            picked: None,
            compared: None,
        }
    }

    /// Store the document's text unless it is the newest version already.
    pub fn keep(&mut self, doc: &Doc) {
        let Some(path) = doc.path() else { return };
        self.stored.insert(path.to_path_buf(), (doc.buffer.revision(), Instant::now()));
        if doc.buffer.rope().len_bytes() <= MAX_BYTES && self.store(path, &doc.buffer.text()).is_some() {
            self.list = None;
        }
    }

    /// Store the text of a file that isn't open. Returns false when that can't be.
    pub fn keep_text(&mut self, path: &Path, text: &str) -> bool {
        let fits = self.dir.is_some() && text.len() <= MAX_BYTES && !secret(path);
        if fits && self.store(path, text).is_some() {
            self.list = None;
        }
        fits
    }

    /// Store unsaved changes that are due. Returns how long until the next ones are.
    pub fn tick(&mut self, docs: &[Doc]) -> Option<Duration> {
        self.dir.as_ref()?;
        let mut next = None;
        for doc in docs.iter().filter(|d| !d.is_gone()) {
            let Some(path) = doc.path() else { continue };
            let wait = match self.stored.get(path) {
                Some((revision, _)) if *revision == doc.buffer.revision() => continue,
                Some((_, at)) => EVERY.saturating_sub(at.elapsed()),
                None => Duration::ZERO,
            };
            if wait.is_zero() {
                self.keep(doc);
            } else {
                next = Some(next.map_or(wait, |n: Duration| n.min(wait)));
            }
        }
        next
    }

    pub fn forget(&mut self, path: &Path) {
        self.stored.remove(path);
    }

    /// A file or folder got another name or place, and the versions of what is in it go along.
    pub fn moved(&mut self, old: &Path, new: &Path) {
        let stored = std::mem::take(&mut self.stored).into_iter();
        self.stored = stored.map(|(path, kept)| (follow(&path, old, new).unwrap_or(path), kept)).collect();
        self.list = None;
        self.picked = None;
        let Some(dir) = &self.dir else { return };
        for from in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let Ok(was) = std::fs::read_to_string(from.join("path")) else { continue };
            let Some(now) = follow(Path::new(&was), old, new) else { continue };
            let Some(to) = self.folder(&now) else { continue };
            // There can be versions under the new name already, from a file that had it before.
            if to != from && std::fs::rename(&from, &to).is_err() {
                for version in versions(&from) {
                    let Some(name) = version.file.file_name() else { continue };
                    let _ = std::fs::rename(&version.file, to.join(name));
                }
            }
            let _ = std::fs::write(to.join("path"), now.to_string_lossy().as_bytes());
        }
    }

    /// Where a file's versions are.
    fn folder(&self, path: &Path) -> Option<PathBuf> {
        let name = path.to_string_lossy();
        let name = if cfg!(windows) { name.to_lowercase() } else { name.into_owned() };
        Some(self.dir.as_ref()?.join(format!("{:016x}", hash(&name))))
    }

    /// A failed write only means there is no version: history must never get in the way of editing.
    fn store(&self, path: &Path, text: &str) -> Option<()> {
        if secret(path) {
            return None;
        }
        let folder = self.folder(path)?;
        let mark = format!("-{:016x}.txt", hash(text));
        let versions = versions(&folder);
        let newest = versions.first().map(|v| v.file.to_string_lossy().ends_with(&mark));
        if newest == Some(true) {
            return None;
        }
        std::fs::create_dir_all(&folder).ok()?;
        // Says whose versions these are, for people looking in the folder.
        let _ = std::fs::write(folder.join("path"), path.to_string_lossy().as_bytes());
        let time = now().max(versions.first().map_or(0, |v| v.time + 1));
        std::fs::write(folder.join(format!("{time}{mark}")), text).ok()?;
        let oldest = now().saturating_sub(MAX_AGE.as_millis() as u64);
        for (_, old) in versions.iter().enumerate().filter(|(i, v)| i + 1 >= MAX_VERSIONS || v.time < oldest) {
            let _ = std::fs::remove_file(&old.file);
        }
        Some(())
    }

    /// The tool window: versions on the left, what changed since then on the right. Returns an error
    /// for the status bar.
    pub fn show(&mut self, ui: &mut Ui, doc: Option<&mut Doc>, p: &Palette) -> Option<String> {
        let note = |ui: &mut Ui, text: &str| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).color(p.muted)).wrap());
            });
        };
        let Some((doc, path)) = doc.and_then(|d| d.path().map(Path::to_path_buf).map(|path| (d, path))) else {
            note(ui, "Open a file to see its earlier versions.");
            return None;
        };
        if self.list.as_ref().is_none_or(|l| l.0 != path) {
            let list = self.folder(&path).map(|f| versions(&f)).unwrap_or_default();
            self.list = Some((path.clone(), list));
        }
        let list = self.list.as_ref().map(|l| l.1.clone()).unwrap_or_default();
        if list.is_empty() {
            let text = if secret(&path) {
                "Files that usually hold passwords or keys are not kept in local history."
            } else {
                "No earlier versions yet. One is kept each time you save, and every minute while you type."
            };
            note(ui, text);
            return None;
        }
        let picked = self.picked.take().filter(|f| list.iter().any(|v| v.file == *f));
        let mut picked = picked.unwrap_or_else(|| list[0].file.clone());

        let area = ui.available_rect_before_wrap();
        // Under each other when there is no room side by side.
        let split = area.left_top() + vec2(190.0, (area.height() * 0.4).round());
        let narrow = area.width() < 440.0;
        let (first, second) = if narrow {
            (area.with_max_y(split.y), area.with_min_y(split.y + 1.0))
        } else {
            (area.with_max_x(split.x), area.with_min_x(split.x + 1.0))
        };
        let mut left = ui.new_child(egui::UiBuilder::new().id_salt("versions").max_rect(first));
        left.set_clip_rect(first.intersect(ui.clip_rect()));
        left.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt(&path)
            .auto_shrink(false)
            .show_rows(&mut left, 24.0, list.len(), |ui, rows| {
                for version in &list[rows] {
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let on = version.file == picked;
                    if on || resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, if on { p.select_soft } else { p.hover });
                    }
                    let text = ago(now().saturating_sub(version.time) / 1000);
                    ui.painter().text(
                        rect.left_center() + vec2(14.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        &text,
                        icons::ui_font(13.0),
                        p.text,
                    );
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &text));
                    if resp.clicked() {
                        picked.clone_from(&version.file);
                    }
                }
            });
        let line = Stroke::new(1.0, p.line_soft);
        if narrow {
            ui.painter().hline(area.x_range(), split.y, line);
        } else {
            ui.painter().vline(split.x, area.y_range(), line);
        }

        self.picked = Some(picked.clone());
        let key = (picked, path, doc.buffer.revision());
        if self.compared.as_ref().is_none_or(|c| c.key != key) {
            let text = std::fs::read_to_string(&key.0).unwrap_or_default();
            let lines = compare(&text, &doc.buffer.text());
            self.compared = Some(Compared { key, text, lines });
        }
        let compared = self.compared.as_ref()?;
        let mut right = ui.new_child(egui::UiBuilder::new().id_salt("changes").max_rect(second));
        right.set_clip_rect(second.intersect(ui.clip_rect()));
        if compared.lines.is_empty() {
            note(&mut right, "The same as the file now.");
            return None;
        }
        let mut restore = false;
        right.horizontal(|ui| {
            ui.set_height(34.0);
            ui.add_space(12.0);
            let button = egui::Button::new(egui::RichText::new("Restore this version").color(p.text)).fill(p.select);
            restore = ui.add(button).clicked();
            ui.add_space(6.0);
            if ui.available_width() > 120.0 {
                ui.label(egui::RichText::new("Changes since then").color(p.muted));
            }
        });
        right.spacing_mut().item_spacing.y = 0.0;
        let mono = egui::FontId::monospace(12.5);
        egui::ScrollArea::both()
            .id_salt(&compared.key.0)
            .auto_shrink(false)
            .show_rows(&mut right, ROW_H, compared.lines.len(), |ui, rows| {
                let clip = ui.clip_rect();
                for (tag, number, text) in &compared.lines[rows] {
                    let (sign, color, back) = match tag {
                        ChangeTag::Insert => ("+", p.added_text, p.added.gamma_multiply(0.14)),
                        ChangeTag::Delete => ("−", p.error, p.error.gamma_multiply(0.14)),
                        ChangeTag::Equal => (" ", p.muted, Color32::TRANSPARENT),
                    };
                    let g = ui.painter().layout_no_wrap(text.clone(), mono.clone(), p.text);
                    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 90.0, ROW_H), Sense::hover());
                    let y = rect.center().y;
                    ui.painter().rect_filled(egui::Rect::from_x_y_ranges(clip.x_range(), rect.y_range()), 0.0, back);
                    if let Some(n) = number {
                        ui.painter().text(
                            pos2(rect.left() + 48.0, y),
                            egui::Align2::RIGHT_CENTER,
                            n.to_string(),
                            mono.clone(),
                            p.line_number,
                        );
                    }
                    ui.painter()
                        .text(pos2(rect.left() + 58.0, y), egui::Align2::LEFT_CENTER, sign, mono.clone(), color);
                    ui.painter().galley(pos2(rect.left() + 74.0, y - g.size().y / 2.0), g, p.text);
                }
            });
        if !restore {
            return None;
        }
        let text = compared.text.clone();
        self.keep(doc);
        doc.focus = true;
        doc.set_text(&text).err().map(|e| format!("Couldn't restore that version: {e}"))
    }
}

/// Files that usually hold passwords or keys.
fn secret(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.starts_with(".env")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || [".pem", ".key", ".pfx", ".p12"].iter().any(|e| name.ends_with(e))
}

/// A file's stored versions, newest first.
fn versions(folder: &Path) -> Vec<Version> {
    let mut list: Vec<Version> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let time = name.split_once('-')?.0.parse().ok()?;
            Some(Version { time, file: entry.path() })
        })
        .collect();
    list.sort_by_key(|v| std::cmp::Reverse(v.time));
    list
}

/// The changed lines from `old` to `new` with some around them. Line numbers are those in `new`; a
/// row of dots stands for what is left out.
fn compare(old: &str, new: &str) -> Vec<(ChangeTag, Option<usize>, String)> {
    let diff = TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(old, new);
    let mut lines = Vec::new();
    for (i, group) in diff.grouped_ops(3).iter().enumerate() {
        if i > 0 {
            lines.push((ChangeTag::Equal, None, "…".to_owned()));
        }
        for change in group.iter().flat_map(|op| diff.iter_changes(op)) {
            let text: String = change.value().trim_end_matches(['\r', '\n']).chars().take(500).collect();
            lines.push((change.tag(), change.new_index().map(|n| n + 1), crate::editor::expand_tabs(&text)));
        }
    }
    lines
}

fn ago(seconds: u64) -> String {
    let some = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match seconds {
        0..60 => "Just now".into(),
        60..3_600 => some(seconds / 60, "minute"),
        3_600..86_400 => some(seconds / 3_600, "hour"),
        _ => some(seconds / 86_400, "day"),
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// FNV-1a: the same in every version of the app, unlike the standard library's.
pub fn hash(text: &str) -> u64 {
    text.bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_changed_versions_but_no_secrets() {
        let dir = std::env::temp_dir().join(format!("codecraft-history-{}", std::process::id()));
        let history = History::new(Some(dir.clone()));
        let file = Path::new("/x/a.rs");
        for text in ["one", "one", "two", "one"] {
            history.store(file, text);
        }
        let list = versions(&history.folder(file).unwrap());
        let texts: Vec<String> = list.iter().map(|v| std::fs::read_to_string(&v.file).unwrap()).collect();
        assert_eq!(texts, ["one", "two", "one"]);
        for n in 0..MAX_VERSIONS + 5 {
            history.store(file, &n.to_string());
        }
        assert_eq!(versions(&history.folder(file).unwrap()).len(), MAX_VERSIONS);
        assert!(history.store(Path::new("/x/.env.local"), "KEY=1").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_follow_a_renamed_folder() {
        let dir = std::env::temp_dir().join(format!("codecraft-history-moved-{}", std::process::id()));
        let mut history = History::new(Some(dir.clone()));
        let (old, new) = (Path::new("/x/old"), Path::new("/x/new"));
        history.store(&old.join("a.rs"), "one");
        history.store(&new.join("a.rs"), "before");
        history.moved(old, new);
        assert_eq!(versions(&history.folder(&new.join("a.rs")).unwrap()).len(), 2);
        assert!(versions(&history.folder(&old.join("a.rs")).unwrap()).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn compares_with_context() {
        let lines = compare("a\nb\nc\n", "a\nx\nc\n");
        let tags: Vec<_> = lines.iter().map(|l| (l.0, l.1, l.2.as_str())).collect();
        use ChangeTag::{Delete, Equal, Insert};
        assert_eq!(
            tags,
            [(Equal, Some(1), "a"), (Delete, None, "b"), (Insert, Some(2), "x"), (Equal, Some(3), "c")]
        );
        assert!(compare("a", "a").is_empty());
    }
}
