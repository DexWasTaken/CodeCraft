//! The project tree: folders load their children the first time they are opened.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use codecraft_theme::Palette;
use egui::{Key, Sense, Ui, pos2, vec2};

use crate::files::follow;
use crate::git::{Change, Repo};
use crate::icons::{self, Icon};
use crate::new::{self, Act};

/// Folders that are never worth listing in the tree.
pub const SKIP: [&str; 4] = [".git", "target", "node_modules", "__pycache__"];
const ROW_H: f32 = 24.0;
const INDENT: f32 = 16.0;
/// How far PageUp and PageDown go.
const PAGE: usize = 15;

pub struct Node {
    path: PathBuf,
    name: String,
    dir: bool,
    open: bool,
    children: Option<Vec<Node>>,
}

/// What every row needs to draw itself.
pub struct Look<'a> {
    pub p: &'a Palette,
    pub repo: Option<&'a Repo>,
    /// The rows that are picked, and the one the keys are at.
    pub selected: &'a BTreeSet<PathBuf>,
    pub lead: Option<&'a Path>,
    /// The tree has the keyboard.
    pub focused: bool,
    /// Scroll to the row the keys are at.
    pub reveal: bool,
    /// What was cut and not pasted yet.
    pub cut: &'a [PathBuf],
    /// A row is being dragged, and the folder it would go into.
    pub dragging: bool,
    pub drop: Option<&'a Path>,
    /// Something was cut or copied.
    pub paste: bool,
    /// Rounded corners: rows become inset pills.
    pub pill: bool,
    /// Shown after the root's name, like `~\Dev\project`.
    pub root_hint: &'a str,
}

/// What happened in the tree.
#[derive(Default)]
pub struct Out {
    pub act: Option<Act>,
    /// A row that was clicked.
    pub picked: Option<(PathBuf, Pick)>,
    /// A row that started to be dragged.
    pub dragged: Option<PathBuf>,
    /// The folder under the pointer during a drag.
    pub over: Option<PathBuf>,
}

/// How a click picks a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Only,
    /// Ctrl: add the row, or take it away.
    Toggle,
    /// Shift: from the row picked before to this one. With Ctrl as well, the others stay.
    Range(bool),
    /// A right click leaves what is picked alone when it is on one of them.
    Menu,
}

/// The rows that are picked.
#[derive(Default)]
pub struct Picks {
    all: BTreeSet<PathBuf>,
    /// Where the keys are.
    lead: Option<PathBuf>,
    /// Where Shift picks from.
    anchor: Option<PathBuf>,
}

impl Picks {
    pub fn all(&self) -> &BTreeSet<PathBuf> {
        &self.all
    }

    pub fn many(&self) -> bool {
        self.all.len() > 1
    }

    pub fn lead(&self) -> Option<&Path> {
        self.lead.as_deref()
    }

    /// The row that a key is about: the one the keys are at if it is picked, or else another picked one.
    pub fn main(&self) -> Option<&Path> {
        let lead = self.lead.as_ref().filter(|l| self.all.contains(*l));
        lead.or_else(|| self.all.first()).map(PathBuf::as_path)
    }

    pub fn only(&mut self, path: &Path) {
        self.set(&[path.to_path_buf()]);
    }

    /// Pick these, with the keys at the last of them.
    pub fn set(&mut self, paths: &[PathBuf]) {
        self.all = paths.iter().cloned().collect();
        self.lead = paths.last().cloned();
        self.anchor = self.lead.clone();
    }

    pub fn click(&mut self, rows: &[Row], path: &Path, how: Pick) {
        match how {
            Pick::Menu if self.all.contains(path) => self.lead = Some(path.to_path_buf()),
            Pick::Only | Pick::Menu => self.only(path),
            Pick::Toggle => {
                if !self.all.remove(path) {
                    self.all.insert(path.to_path_buf());
                }
                self.lead = Some(path.to_path_buf());
                self.anchor = self.lead.clone();
            }
            Pick::Range(add) => {
                let at = |path: Option<&Path>| rows.iter().position(|r| Some(r.path.as_path()) == path);
                let (Some(from), Some(to)) = (at(self.anchor.as_deref()), at(Some(path))) else {
                    return self.only(path);
                };
                if !add {
                    self.all.clear();
                }
                self.all.extend(rows[from.min(to)..=from.max(to)].iter().map(|r| r.path.clone()));
                self.lead = Some(path.to_path_buf());
            }
        }
    }

    /// Forget what doesn't show any more.
    pub fn keep(&mut self, rows: &[Row]) {
        let shown: BTreeSet<&Path> = rows.iter().map(|r| r.path.as_path()).collect();
        self.all.retain(|p| shown.contains(p.as_path()));
    }

    /// Something has another name or place.
    pub fn moved(&mut self, old: &Path, new: &Path) {
        let now = |path: &PathBuf| follow(path, old, new).unwrap_or_else(|| path.clone());
        self.all = self.all.iter().map(now).collect();
        self.lead = self.lead.as_ref().map(now);
        self.anchor = self.anchor.as_ref().map(now);
    }
}

/// A row that shows, for the keys.
pub struct Row {
    pub path: PathBuf,
    pub dir: bool,
    pub open: bool,
    depth: usize,
}

/// What a key in the tree does.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Pick(PathBuf),
    /// Open or close a folder.
    Fold(PathBuf, bool),
}

/// The arrows, Home, End and the page keys, from the row of `at`.
pub fn step(rows: &[Row], at: Option<&Path>, key: Key) -> Option<Step> {
    let last = rows.len().checked_sub(1)?;
    // A row in a closed folder counts as that folder.
    let found = at.and_then(|at| at.ancestors().find_map(|a| rows.iter().position(|r| r.path == a)));
    let Some(i) = found else {
        return Some(Step::Pick(rows[0].path.clone()));
    };
    let row = &rows[i];
    let to = match key {
        Key::ArrowDown => i + 1,
        Key::ArrowUp => i.saturating_sub(1),
        Key::PageDown => i + PAGE,
        Key::PageUp => i.saturating_sub(PAGE),
        Key::Home => 0,
        Key::End => last,
        Key::ArrowRight if row.dir && !row.open => return Some(Step::Fold(row.path.clone(), true)),
        Key::ArrowRight => rows.get(i + 1).filter(|next| next.depth > row.depth).map(|_| i + 1)?,
        Key::ArrowLeft if row.dir && row.open => return Some(Step::Fold(row.path.clone(), false)),
        Key::ArrowLeft => rows[..i].iter().rposition(|r| r.depth < row.depth)?,
        _ => return None,
    };
    Some(Step::Pick(rows[to.min(last)].path.clone()))
}

impl Node {
    pub fn root(path: &Path) -> Node {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Node {
            path: path.to_path_buf(),
            name,
            dir: true,
            open: true,
            children: None,
        }
    }

    /// Re-read the folders already listed, only those in `dirs` when given. Open folders stay open.
    pub fn refresh(&mut self, dirs: Option<&BTreeSet<PathBuf>>) {
        let Some(mut list) = self.children.take() else { return };
        if dirs.is_none_or(|d| d.contains(&self.path)) {
            let mut known: HashMap<(String, bool), Node> = list.into_iter().map(|n| ((n.name.clone(), n.dir), n)).collect();
            let fresh = self.read().into_iter();
            list = fresh.map(|n| known.remove(&(n.name.clone(), n.dir)).unwrap_or(n)).collect();
        }
        for child in &mut list {
            child.refresh(dirs);
        }
        self.children = Some(list);
    }

    /// Open the folders that `path` is in.
    pub fn reveal(&mut self, path: &Path) {
        if !self.dir || self.path == path || !path.starts_with(&self.path) {
            return;
        }
        self.open = true;
        if self.children.is_none() {
            self.children = Some(self.read());
        }
        for child in self.children.iter_mut().flatten() {
            child.reveal(path);
        }
    }

    /// Every row that shows, from the top.
    pub fn rows(&mut self) -> Vec<Row> {
        let mut all = Vec::new();
        self.add_rows(0, &mut all);
        all
    }

    fn add_rows(&mut self, depth: usize, all: &mut Vec<Row>) {
        all.push(Row {
            path: self.path.clone(),
            dir: self.dir,
            open: self.open,
            depth,
        });
        if self.dir && self.open {
            if self.children.is_none() {
                self.children = Some(self.read());
            }
            for child in self.children.iter_mut().flatten() {
                child.add_rows(depth + 1, all);
            }
        }
    }

    /// Open or close a folder that is listed.
    pub fn set_open(&mut self, path: &Path, open: bool) {
        if self.path == path {
            self.open = open && self.dir;
        } else if path.starts_with(&self.path) {
            for child in self.children.iter_mut().flatten() {
                child.set_open(path, open);
            }
        }
    }

    /// The open folders at and in `under`.
    pub fn open_folders(&self, under: &Path) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self.children.iter().flatten().flat_map(|c| c.open_folders(under)).collect();
        if self.dir && self.open && self.path.starts_with(under) {
            all.insert(0, self.path.clone());
        }
        all
    }

    fn read(&self) -> Vec<Node> {
        let mut list: Vec<Node> = std::fs::read_dir(&self.path)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let dir = entry.file_type().ok()?.is_dir();
                if dir && SKIP.contains(&name.as_str()) {
                    return None;
                }
                Some(Node {
                    path: entry.path(),
                    name,
                    dir,
                    open: false,
                    children: None,
                })
            })
            .collect();
        list.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        list
    }

    /// Draw this node and its open descendants. What was done with them is written to `out`.
    pub fn show(&mut self, ui: &mut Ui, look: &Look, depth: usize, out: &mut Out) {
        let p = look.p;
        let is_selected = look.selected.contains(&self.path);
        let change = look.repo.and_then(|r| r.change(&self.path));
        let cut = look.cut.iter().any(|c| self.path.starts_with(c));
        let color = match change {
            _ if cut => p.faint,
            Some(Change::Modified) => p.modified_text,
            Some(Change::Added) => p.added_text,
            Some(Change::Removed) | None => p.text,
        };
        let dot = matches!(change, Some(Change::Modified | Change::Added));
        let font = if depth == 0 { icons::semibold(13.0) } else { icons::ui_font(13.0) };
        let mut job = egui::text::LayoutJob::single_section(self.name.clone(), egui::TextFormat::simple(font, color));
        if depth == 0 && !look.root_hint.is_empty() {
            job.append(&format!("  {}", look.root_hint), 0.0, egui::TextFormat::simple(icons::ui_font(13.0), p.muted));
        }
        let galley = ui.painter().layout_job(job);
        let start = 8.0 + depth as f32 * INDENT + if look.pill { 6.0 } else { 0.0 };
        let text = start + 41.0 + if dot { 12.0 } else { 0.0 };
        // As wide as its text, so the window scrolls sideways, but it lights up from edge to edge.
        let (place, resp) = ui.allocate_exact_size(vec2(text + galley.size().x + 12.0, ROW_H), Sense::hover());
        let rect = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), place.y_range());
        let resp = ui.interact(rect, resp.id.with("row"), Sense::click_and_drag());
        let plate = if look.pill { rect.shrink2(vec2(8.0, 0.0)) } else { rect };
        let radius = if look.pill { 255 } else { 0 };
        if look.drop == Some(self.path.as_path()) {
            ui.painter().rect_filled(plate, radius, p.select);
        } else if is_selected {
            let fill = if look.focused { p.select } else { p.select_soft };
            ui.painter().rect_filled(plate, radius, fill);
        } else if (resp.hovered() && !look.dragging) || resp.context_menu_opened() {
            ui.painter().rect_filled(plate, radius, p.hover);
        }
        if look.reveal && look.lead == Some(self.path.as_path()) {
            ui.scroll_to_rect(rect, None);
        }
        let mut x = place.left() + start;
        let y = rect.center().y;
        if self.dir {
            let chev = if self.open { Icon::ChevD } else { Icon::ChevR };
            icons::paint(ui, chev, pos2(x + 7.0, y), 14.0, if is_selected { p.muted } else { p.faint });
        }
        x += 14.0 + 5.0;
        if self.dir {
            icons::folder_badge(ui, p, &self.path, self.open, pos2(x + 8.0, y));
        } else {
            icons::file_badge(ui, p, &self.path, pos2(x + 8.0, y));
        }
        if dot {
            ui.painter().circle_filled(pos2(x + 25.0, y + 0.5), 3.0, color);
        }
        ui.painter().galley(pos2(place.left() + text, y - galley.size().y / 2.0), galley, p.text);

        let state = change.map(|c| format!(", {}", c.label())).unwrap_or_default();
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::TreeItem,
                true,
                is_selected || (self.dir && self.open),
                format!("{}{state}", self.name),
            )
        });

        self.react(&resp, look, depth, out);
        if look.dragging && ui.rect_contains_pointer(rect) {
            let folder = if self.dir { Some(self.path.as_path()) } else { self.path.parent() };
            out.over = folder.map(Path::to_path_buf);
        }
        if self.dir && self.open {
            if self.children.is_none() {
                self.children = Some(self.read());
            }
            for child in self.children.iter_mut().flatten() {
                child.show(ui, look, depth + 1, out);
            }
        }
    }

    /// What the mouse does with this row.
    fn react(&mut self, resp: &egui::Response, look: &Look, depth: usize, out: &mut Out) {
        let held = resp.ctx.input(|i| i.modifiers);
        let how = match (held.shift, held.command) {
            _ if resp.secondary_clicked() => Some(Pick::Menu),
            _ if !resp.clicked() => None,
            (true, add) => Some(Pick::Range(add)),
            (false, true) => Some(Pick::Toggle),
            (false, false) => Some(Pick::Only),
        };
        out.picked = how.map(|how| (self.path.clone(), how)).or_else(|| out.picked.take());
        // With Shift or Ctrl a click only picks.
        if how == Some(Pick::Only) {
            if self.dir {
                self.open = !self.open;
            } else {
                // A second click takes the keyboard along to the file.
                out.act = Some(Act::Open(self.path.clone(), resp.double_clicked()));
            }
        }
        // The project folder stays where it is.
        if depth > 0 && resp.drag_started_by(egui::PointerButton::Primary) {
            out.dragged = Some(self.path.clone());
        }
        resp.context_menu(|ui| {
            let many = look.selected.len() > 1 && look.selected.contains(&self.path);
            if let Some(act) = new::menu(ui, look.p, &self.path, self.dir, depth == 0, look.paste, many) {
                out.act = Some(act);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_follows_the_disk_and_keeps_folders_open() {
        let root = std::env::temp_dir().join(format!("codecraft-tree-{}", std::process::id()));
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(root.join("old.txt"), "").unwrap();
        let mut node = Node::root(&root);
        node.children = Some(node.read());
        let folder = &mut node.children.as_mut().unwrap()[0];
        folder.open = true;
        folder.children = Some(folder.read());

        std::fs::remove_file(root.join("old.txt")).unwrap();
        std::fs::write(root.join("new.txt"), "").unwrap();
        std::fs::write(sub.join("inner.txt"), "").unwrap();
        let names = |n: &Node| n.children.iter().flatten().map(|c| c.name.clone()).collect::<Vec<_>>();
        node.refresh(Some(&BTreeSet::from([root.clone()])));
        assert_eq!(names(&node), ["sub", "new.txt"]);
        let folder = &node.children.as_ref().unwrap()[0];
        assert!(folder.open);
        assert!(names(folder).is_empty());
        node.refresh(None);
        assert_eq!(names(&node.children.as_ref().unwrap()[0]), ["inner.txt"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_arrows_walk_and_fold_the_rows() {
        let row = |path: &str, dir, open, depth| Row {
            path: path.into(),
            dir,
            open,
            depth,
        };
        let rows = [
            row("p", true, true, 0),
            row("p/a", true, true, 1),
            row("p/a/x", false, false, 2),
            row("p/b", true, false, 1),
        ];
        let go = |at: &str, key| step(&rows, Some(Path::new(at)), key);
        let pick = |p: &str| Some(Step::Pick(p.into()));
        assert_eq!(go("p/a", Key::ArrowDown), pick("p/a/x"));
        assert_eq!(go("p/b", Key::ArrowDown), pick("p/b"));
        assert_eq!(go("p", Key::ArrowUp), pick("p"));
        assert_eq!(go("p/a", Key::ArrowRight), pick("p/a/x"));
        assert_eq!(go("p/b", Key::ArrowRight), Some(Step::Fold("p/b".into(), true)));
        assert_eq!(go("p/a", Key::ArrowLeft), Some(Step::Fold("p/a".into(), false)));
        assert_eq!(go("p/a/x", Key::ArrowLeft), pick("p/a"));
        assert_eq!(go("p/a/x", Key::ArrowRight), None);
        assert_eq!(go("p/b/hidden", Key::ArrowUp), pick("p/a/x"));
        assert_eq!(step(&rows, None, Key::ArrowDown), pick("p"));
        assert_eq!(go("p", Key::End), pick("p/b"));
    }

    #[test]
    fn shift_picks_a_stretch_and_ctrl_picks_one_by_one() {
        let row = |path: &str| Row {
            path: path.into(),
            dir: false,
            open: false,
            depth: 1,
        };
        let rows = ["a", "b", "c", "d", "e"].map(row);
        let mut picks = Picks::default();
        let mut click = |at: &str, how| {
            picks.click(&rows, Path::new(at), how);
            picks.all().iter().map(|p| p.display().to_string()).collect::<String>()
        };
        assert_eq!(click("b", Pick::Only), "b");
        assert_eq!(click("d", Pick::Range(false)), "bcd");
        // Shift again picks from the same row.
        assert_eq!(click("a", Pick::Range(false)), "ab");
        assert_eq!(click("d", Pick::Toggle), "abd");
        assert_eq!(click("e", Pick::Range(true)), "abde");
        assert_eq!(click("a", Pick::Toggle), "bde");
        assert_eq!(click("d", Pick::Menu), "bde");
        assert_eq!(click("c", Pick::Menu), "c");
    }

    #[test]
    fn revealing_a_file_opens_only_its_folders() {
        let root = std::env::temp_dir().join(format!("codecraft-reveal-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        std::fs::create_dir_all(root.join("c")).unwrap();
        let mut node = Node::root(&root);
        node.reveal(&root.join("a").join("b").join("x.txt"));
        let [a, c] = node.children.as_deref().unwrap() else { unreachable!() };
        assert!(a.open && a.children.as_ref().unwrap()[0].open && !c.open);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
