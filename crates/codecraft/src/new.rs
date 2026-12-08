//! New files and folders: the window that asks for a name. Also the right-click menu of the project tree.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use codecraft_theme::{Corners, Palette};
use egui::{Align2, Color32, Key, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::App;
use crate::commands::{self, Command};
use crate::icons::{self, Icon};
use crate::manage::Todo;

/// What a new file can be, with how its name ends.
const KINDS: [(&str, &str); 11] = [
    ("TypeScript", ".ts"),
    ("React", ".tsx"),
    ("JavaScript", ".js"),
    ("Python", ".py"),
    ("Rust", ".rs"),
    ("HTML", ".html"),
    ("CSS", ".css"),
    ("JSON", ".json"),
    ("Markdown", ".md"),
    ("Text", ".txt"),
    ("Other", ""),
];
const OTHER: usize = KINDS.len() - 1;
/// Endings that aren't in the list but are complete as well.
const COMPLETE: [&str; 24] = [
    ".jsx", ".mjs", ".cjs", ".mts", ".cts", ".pyi", ".vue", ".svelte", ".scss", ".less", ".toml", ".yaml", ".yml", ".ini", ".cfg", ".xml", ".svg", ".csv",
    ".sql", ".sh", ".ps1", ".bat", ".lock", ".env",
];
const WIDTH: f32 = 480.0;
const TYPE_W: f32 = 180.0;
const FIELD_H: f32 = 34.0;
const ROW_H: f32 = 28.0;
const MENU_W: f32 = 240.0;

/// What was asked for in the tree.
pub enum Act {
    /// Show a file. With `true` the keyboard goes to it.
    Open(PathBuf, bool),
    New(New),
    /// Do something with a file or folder.
    File(Todo, PathBuf),
}

/// A file or folder that has no name yet.
pub struct New {
    /// Where it goes.
    folder: PathBuf,
    file: bool,
    name: String,
    /// The picked kind. What is typed can say otherwise.
    kind: usize,
    wrong: Option<String>,
    /// The name has to get the keyboard.
    focus: bool,
}

enum Done {
    Create,
    Cancel,
}

fn ends(name: &str, ending: &str) -> bool {
    let low = name.to_ascii_lowercase();
    !ending.is_empty() && low.strip_suffix(ending).is_some_and(|rest| !rest.is_empty() && !rest.ends_with(['/', '\\']))
}

/// The kind that a name says it is.
fn kind_of(name: &str) -> Option<usize> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let known = KINDS.iter().position(|k| ends(last, k.1));
    known.or_else(|| (last.starts_with('.') || COMPLETE.iter().any(|e| ends(last, e))).then_some(OTHER))
}

/// What is wrong with a name. It can have folders in it.
pub fn trouble(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Type a name first.");
    }
    for part in name.split(['/', '\\']) {
        let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let port = |s: &str| s.len() == 4 && (s.starts_with("COM") || s.starts_with("LPT")) && s.ends_with(|c: char| c.is_ascii_digit());
        if part.is_empty() || part == "." || part == ".." {
            return Some("A part of the name is missing.");
        } else if part.contains(|c: char| c.is_control() || "<>:\"|?*".contains(c)) {
            return Some("A name can't have < > : \" | ? or * in it.");
        } else if part.ends_with(['.', ' ']) {
            return Some("A name can't end with a dot or a space.");
        } else if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || port(&stem) {
            return Some("Windows keeps that name for itself.");
        }
    }
    None
}

/// A line of the menu below New: what it does, its icon, name and keys, and whether it can be done.
type Item<'a> = (Todo, Option<Icon>, &'a str, &'a str, bool);

/// The menu for a right click on `path`. The project folder itself, the `root`, can't be cut, renamed or
/// deleted. `paste` says that there is something to paste, and `many` that the click was on one of several
/// picked rows, so that what takes only one is off.
pub fn menu(ui: &mut Ui, p: &Palette, path: &Path, dir: bool, root: bool, paste: bool, many: bool) -> Option<Act> {
    let mut act = None;
    ui.set_width(MENU_W);
    ui.spacing_mut().item_spacing.y = 1.0;
    for (file, icon, label) in [(true, Icon::FilePlus, "New file…"), (false, Icon::FolderPlus, "New folder…")] {
        let color = if many { p.faint } else { p.muted };
        if row(ui, p, label, "", false, !many, |ui, at| icons::paint(ui, icon, at, 16.0, color)) {
            act = Some(Act::New(New::at(path, dir, file)));
        }
    }
    let rename = commands::keys(Command::Rename);
    let groups: [&[Item]; 3] = [
        &[
            (Todo::Cut, Some(Icon::Cut), "Cut", "Ctrl+X", !root),
            (Todo::Copy, Some(Icon::Copy), "Copy", "Ctrl+C", !root),
            (Todo::CopyPath, None, "Copy path", "Ctrl+Shift+C", true),
            (Todo::CopyRelative, None, "Copy relative path", "", !root),
            (Todo::Paste, Some(Icon::Clipboard), "Paste", "Ctrl+V", paste),
        ],
        &[
            (Todo::Rename, Some(Icon::Pencil), "Rename…", &rename, !root && !many),
            (Todo::Delete, Some(Icon::Trash), "Delete…", "Delete", !root),
        ],
        &[(Todo::Reveal, Some(Icon::External), "Show in Explorer", "", !many)],
    ];
    for group in groups {
        ui.separator();
        for &(todo, icon, label, keys, on) in group {
            let color = if on { p.muted } else { p.faint };
            let paint = |ui: &Ui, at| {
                if let Some(icon) = icon {
                    icons::paint(ui, icon, at, 16.0, color);
                }
            };
            if row(ui, p, label, keys, false, on, paint) {
                act = Some(Act::File(todo, path.to_path_buf()));
            }
        }
    }
    act
}

/// A line in a menu, with `end` at its right. Returns true when it is clicked, which it can't be when it
/// isn't `enabled`.
fn row(ui: &mut Ui, p: &Palette, label: &str, end: &str, on: bool, enabled: bool, icon: impl FnOnce(&Ui, egui::Pos2)) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, label));
    if on || (enabled && (resp.hovered() || resp.has_focus())) {
        let fill = if on { p.select } else { p.hover };
        ui.painter().rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, fill);
    }
    let colors = if enabled { (p.text, p.muted) } else { (p.faint, p.faint) };
    kind_label(ui, colors, rect.shrink2(vec2(8.0, 0.0)), label, end, icon);
    enabled && resp.clicked()
}

/// An icon with a name on the left, and an ending on the right, in these two colours.
fn kind_label(ui: &Ui, colors: (Color32, Color32), rect: Rect, label: &str, end: &str, icon: impl FnOnce(&Ui, egui::Pos2)) {
    let (y, font) = (rect.center().y, icons::ui_font(13.0));
    icon(ui, pos2(rect.left() + 8.0, y));
    ui.painter()
        .text(pos2(rect.left() + 25.0, y), Align2::LEFT_CENTER, label, font.clone(), colors.0);
    ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, end, font, colors.1);
}

fn badge(ui: &Ui, p: &Palette, kind: usize, at: egui::Pos2) {
    icons::file_badge(ui, p, Path::new(&format!("a{}", KINDS[kind].1)), at);
}

impl New {
    /// Something new in a folder, or next to a file.
    fn at(path: &Path, dir: bool, file: bool) -> New {
        let folder = if dir { Some(path) } else { path.parent() };
        New {
            folder: folder.unwrap_or(path).to_path_buf(),
            file,
            name: String::new(),
            kind: if dir { 0 } else { kind_of(&path.to_string_lossy()).unwrap_or(0) },
            wrong: None,
            focus: true,
        }
    }

    fn kind(&self) -> usize {
        kind_of(self.name.trim()).unwrap_or(self.kind)
    }

    /// Pick a kind. An ending that says otherwise goes.
    fn pick(&mut self, kind: usize) {
        let name = self.name.trim();
        if self.kind() != kind
            && let Some(end) = KINDS.iter().map(|k| k.1).chain(COMPLETE).find(|e| ends(name, e))
        {
            self.name = name[..name.len() - end.len()].to_owned();
        }
        self.kind = kind;
        self.wrong = None;
    }

    /// The name with its ending.
    fn full(&self) -> String {
        let name = self.name.trim();
        let end = if self.file && !name.is_empty() && kind_of(name).is_none() {
            KINDS[self.kind].1
        } else {
            ""
        };
        format!("{name}{end}")
    }

    /// Make it, with the folders that its name asks for. Nothing that is there is ever replaced.
    fn create(&self) -> Result<PathBuf, String> {
        let name = self.full();
        if let Some(wrong) = trouble(&name) {
            return Err(wrong.to_owned());
        }
        let path = name.split(['/', '\\']).fold(self.folder.clone(), |path, part| path.join(part));
        let there = || format!("{name} already exists.");
        if path.symlink_metadata().is_ok() {
            return Err(there());
        }
        let parent = path.parent().unwrap_or(&self.folder);
        let made = std::fs::create_dir_all(parent).and_then(|()| {
            if self.file {
                std::fs::File::create_new(&path).map(drop)
            } else {
                std::fs::create_dir(&path)
            }
        });
        match made {
            Ok(()) => Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(there()),
            Err(e) => Err(format!("Couldn't make {name}: {e}")),
        }
    }

    fn show(&mut self, ctx: &egui::Context, p: &Palette, corners: Corners, root: &Path) -> Option<Done> {
        // Escape and Enter are for the list of kinds while that is open.
        let free = !egui::Popup::is_any_open(ctx);
        let key = |key| free && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let mut done = None;
        if key(Key::Escape) {
            done = Some(Done::Cancel);
        }
        let radii = corners.radii();
        let frame = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(radii.popup)
            .inner_margin(egui::Margin::same(18));
        egui::Modal::new(egui::Id::unique("new-file")).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH.min(ctx.content_rect().width() - 80.0));
            let title = if self.file { "New file" } else { "New folder" };
            ui.label(RichText::new(title).font(icons::semibold(15.0)).color(p.text));
            ui.add_space(8.0);
            if self.field(ui, p, radii.control) && key(Key::Enter) {
                done = Some(Done::Create);
            }
            ui.add_space(4.0);
            let (note, color) = match &self.wrong {
                Some(wrong) => (wrong.clone(), p.error),
                None => {
                    let folder = self.folder.strip_prefix(root).unwrap_or(&self.folder);
                    (
                        folder.join(self.full()).display().to_string().replace('/', std::path::MAIN_SEPARATOR_STR),
                        p.muted,
                    )
                }
            };
            ui.add(egui::Label::new(RichText::new(note).color(color)).truncate());
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = |label: &str| egui::Button::new(RichText::new(label).color(p.text)).min_size(vec2(84.0, 30.0));
                if ui.add(button("Create").fill(p.select)).clicked() {
                    done = Some(Done::Create);
                }
                if ui.add(button("Cancel")).clicked() {
                    done = Some(Done::Cancel);
                }
            });
        });
        done
    }

    /// The name, with the kind at its right. Returns whether the name has, or just lost, the keyboard.
    fn field(&mut self, ui: &mut Ui, p: &Palette, radius: u8) -> bool {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), FIELD_H), Sense::hover());
        let (left, right) = if self.file {
            rect.split_left_right_at_x(rect.right() - TYPE_W)
        } else {
            (rect, Rect::NOTHING)
        };
        ui.painter().rect_filled(rect, radius, p.panel);
        let hint = if self.file { "Name" } else { "Folder name" };
        let name = ui.put(
            left.shrink2(vec2(10.0, 7.0)),
            TextEdit::singleline(&mut self.name)
                .hint_text(hint)
                .frame(egui::Frame::NONE)
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus) {
            name.request_focus();
        }
        if name.changed() {
            self.wrong = None;
        }
        if self.file {
            self.kinds(ui, p, right);
        }
        let line = if name.has_focus() { p.indicator } else { p.line };
        ui.painter().rect_stroke(rect, radius, Stroke::new(1.0, line), egui::StrokeKind::Inside);
        name.has_focus() || name.lost_focus()
    }

    /// The kind in `rect`, with a list of all of them.
    fn kinds(&mut self, ui: &mut Ui, p: &Palette, rect: Rect) {
        let kind = self.kind();
        let (label, end) = KINDS[kind];
        let resp = ui.interact(rect, ui.scope_id().with("kind"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Type: {label}")));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect.shrink(2.0), 4.0, p.hover);
        }
        ui.painter().vline(rect.left(), rect.y_range(), Stroke::new(1.0, p.line));
        let inner = Rect::from_min_max(rect.min + vec2(10.0, 0.0), rect.max - vec2(30.0, 0.0));
        kind_label(ui, (p.text, p.muted), inner, label, end, |ui, at| badge(ui, p, kind, at));
        icons::paint(ui, Icon::ChevD, pos2(rect.right() - 16.0, rect.center().y), 14.0, p.muted);
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_width(TYPE_W - 14.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, (label, end)) in KINDS.iter().enumerate() {
                if row(ui, p, label, end, i == kind, true, |ui, at| badge(ui, p, i, at)) {
                    self.pick(i);
                    self.focus = true;
                }
            }
        });
    }
}

impl App {
    /// The window for a new file or folder.
    pub fn new_dialog(&mut self, ctx: &egui::Context) {
        let Some(new) = &mut self.new else { return };
        match new.show(ctx, &self.palette, self.look.corners, &self.root) {
            Some(Done::Create) => match new.create() {
                Ok(path) => {
                    let file = new.file;
                    self.new = None;
                    self.made(&path, file, ctx);
                }
                Err(why) => {
                    new.wrong = Some(why);
                    new.focus = true;
                }
            },
            Some(Done::Cancel) => {
                self.new = None;
                self.explorer.back();
            }
            None => return,
        }
        ctx.request_repaint();
    }

    /// Show what was just made.
    fn made(&mut self, path: &Path, file: bool, ctx: &egui::Context) {
        self.explorer.pick(path);
        let folders: BTreeSet<PathBuf> = path.ancestors().skip(1).map(Path::to_path_buf).collect();
        self.tree.refresh(Some(&folders));
        self.tree.reveal(path);
        if self.watch.is_none() {
            self.index.rescan();
        }
        self.refresh_git(ctx);
        if file {
            self.open(path);
        } else {
            self.explorer.back();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(folder: &Path, name: &str, kind: usize) -> New {
        New {
            name: name.to_owned(),
            kind,
            ..New::at(folder, true, true)
        }
    }

    #[test]
    fn the_kind_adds_its_ending_unless_the_name_has_one() {
        let full = |name| file(Path::new("p"), name, 3).full();
        assert_eq!(full("server"), "server.py");
        assert_eq!(full(" server.py "), "server.py");
        assert_eq!(full("app.TSX"), "app.TSX");
        assert_eq!(full("user.test"), "user.test.py");
        assert_eq!(full("api/user"), "api/user.py");
        assert_eq!(full("App.vue"), "App.vue");
        assert_eq!(full(".gitignore"), ".gitignore");
        assert_eq!(full("a.b/c"), "a.b/c.py");
        assert_eq!(full(""), "");
    }

    #[test]
    fn picking_a_kind_takes_the_old_ending_away() {
        let mut new = file(Path::new("p"), "server.py", 0);
        assert_eq!(KINDS[new.kind()].0, "Python");
        new.pick(3);
        assert_eq!(new.full(), "server.py");
        new.pick(2);
        assert_eq!(new.full(), "server.js");
        new.pick(OTHER);
        assert_eq!(new.full(), "server");
    }

    #[test]
    fn next_to_a_file_the_kind_is_the_same() {
        let new = New::at(&Path::new("src").join("main.rs"), false, true);
        assert_eq!((new.folder.as_path(), KINDS[new.kind].0), (Path::new("src"), "Rust"));
    }

    #[test]
    fn names_that_windows_refuses_are_caught() {
        for bad in ["", "a:b", "a?", "../a", "/a", "a//b", "a.", "a/b ", "nul.txt", "x/COM1"] {
            assert!(trouble(bad).is_some(), "{bad}");
        }
        for good in ["a", ".env", "a b.txt", "x/y.ts", "com.ts", "console.ts", "[id].tsx"] {
            assert_eq!(trouble(good), None, "{good}");
        }
    }

    #[test]
    fn making_something_never_replaces_what_is_there() {
        let root = std::env::temp_dir().join(format!("codecraft-new-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = file(&root, "api/user", 3).create().unwrap();
        assert_eq!(path, root.join("api").join("user.py"));
        std::fs::write(&path, "x = 1").unwrap();
        assert!(file(&root, "api/user.py", 0).create().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x = 1");
        let folder = |name| New {
            file: false,
            ..file(&root, name, 0)
        };
        assert!(folder("lib").create().unwrap().is_dir());
        assert!(folder("api").create().is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
