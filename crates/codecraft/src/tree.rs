//! The project tree: folders load their children the first time they are opened.

use std::path::{Path, PathBuf};

use codecraft_theme::Palette;
use egui::{Sense, Ui, pos2, vec2};

use crate::git::{Change, Repo};
use crate::icons::{self, Icon};

/// Folders that are never worth listing in the tree.
const SKIP: [&str; 4] = [".git", "target", "node_modules", "__pycache__"];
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

    fn load(&mut self) {
        if self.children.is_some() {
            return;
        }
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
        self.children = Some(list);
    }

    /// Draw this node and its open descendants. A clicked file is written to `open`.
    pub fn show(&mut self, ui: &mut Ui, look: &Look, depth: usize, open: &mut Option<PathBuf>) {
        let p = look.p;
        let is_selected = look.selected == Some(self.path.as_path());
        let width = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
        let plate = if look.pill { rect.shrink2(vec2(8.0, 0.0)) } else { rect };
        let radius = if look.pill { 255 } else { 0 };
        if is_selected {
            ui.painter().rect_filled(plate, radius, p.select_soft);
        } else if resp.hovered() {
            ui.painter().rect_filled(plate, radius, p.hover);
        }
        let mut x = rect.left() + 8.0 + depth as f32 * INDENT + if look.pill { 6.0 } else { 0.0 };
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
        x += 16.0 + 6.0;

        let change = look.repo.and_then(|r| r.change(&self.path));
        let color = match change {
            Some(Change::Modified) => p.modified_text,
            Some(Change::Added) => p.added_text,
            Some(Change::Removed) | None => p.text,
        };
        if matches!(change, Some(Change::Modified | Change::Added)) {
            ui.painter().circle_filled(pos2(x + 3.0, y + 0.5), 3.0, color);
            x += 12.0;
        }
        let font = if depth == 0 { icons::semibold(13.0) } else { icons::ui_font(13.0) };
        let mut job = egui::text::LayoutJob::single_section(self.name.clone(), egui::TextFormat::simple(font, color));
        if depth == 0 && !look.root_hint.is_empty() {
            job.append(&format!("  {}", look.root_hint), 0.0, egui::TextFormat::simple(icons::ui_font(13.0), p.muted));
        }
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - x - 8.0).max(0.0));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(pos2(x, y - galley.size().y / 2.0), galley, p.text);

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
                *open = Some(self.path.clone());
            }
        }
        if self.dir && self.open {
            self.load();
            if let Some(children) = &mut self.children {
                for child in children {
                    child.show(ui, look, depth + 1, open);
                }
            }
        }
    }
}
