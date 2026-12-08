//! The project tree: folders load their children the first time they are opened.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use codecraft_theme::Palette;
use egui::{Sense, Ui, pos2, vec2};

use crate::git::{Change, Repo};
use crate::icons::{self, Icon};
use crate::new::{self, Act};

/// Folders that are never worth listing in the tree.
pub const SKIP: [&str; 4] = [".git", "target", "node_modules", "__pycache__"];
const ROW_H: f32 = 24.0;
const INDENT: f32 = 16.0;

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
    pub selected: Option<&'a Path>,
    /// Rounded corners: rows become inset pills.
    pub pill: bool,
    /// Shown after the root's name, like `~\Dev\project`.
    pub root_hint: &'a str,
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

    /// Draw this node and its open descendants. What was clicked is written to `act`.
    pub fn show(&mut self, ui: &mut Ui, look: &Look, depth: usize, act: &mut Option<Act>) {
        let p = look.p;
        let is_selected = look.selected == Some(self.path.as_path());
        let change = look.repo.and_then(|r| r.change(&self.path));
        let color = match change {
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
        let resp = ui.interact(rect, resp.id.with("row"), Sense::click());
        let plate = if look.pill { rect.shrink2(vec2(8.0, 0.0)) } else { rect };
        let radius = if look.pill { 255 } else { 0 };
        if is_selected {
            ui.painter().rect_filled(plate, radius, p.select_soft);
        } else if resp.hovered() || resp.context_menu_opened() {
            ui.painter().rect_filled(plate, radius, p.hover);
        }
        let mut x = place.left() + start;
        let y = rect.center().y;
        if self.dir {
            let chev = if self.open { Icon::ChevD } else { Icon::ChevR };
            icons::paint(ui, chev, pos2(x + 7.0, y), 14.0, if is_selected { p.muted } else { p.faint });
        }
        x += 14.0 + 5.0;
        if self.dir {
            icons::paint(ui, Icon::Folder, pos2(x + 8.0, y), 15.0, p.muted);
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

        if resp.clicked() {
            if self.dir {
                self.open = !self.open;
            } else {
                *act = Some(Act::Open(self.path.clone()));
            }
        }
        resp.context_menu(|ui| {
            if let Some(new) = new::menu(ui, p, &self.path, self.dir) {
                *act = Some(new);
            }
        });
        if self.dir && self.open {
            if self.children.is_none() {
                self.children = Some(self.read());
            }
            for child in self.children.iter_mut().flatten() {
                child.show(ui, look, depth + 1, act);
            }
        }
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
