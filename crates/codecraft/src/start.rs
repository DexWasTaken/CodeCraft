//! What the editor area shows without a file: the mark, and what to do next with its keys.

use std::path::Path;

use codecraft_theme::Palette;
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::commands::{self, Command};
use crate::icons::{self, Icon};

const WIDTH: f32 = 400.0;
const ROW: f32 = 34.0;
const MARK: f32 = 150.0;

/// Returns what was picked.
pub fn show(ui: &mut Ui, p: &Palette, radius: u8) -> Option<Command> {
    let rows = [
        (Icon::Search, "Find anything", Command::FindAnything),
        (Icon::FileText, "Find in files", Command::FindInFiles),
        (Icon::File, "Open file", Command::OpenFile),
        (Icon::Folder, "Open folder", Command::OpenFolder),
    ];
    let height = rows.len() as f32 * ROW;
    let mut go = None;
    egui::ScrollArea::vertical().id_salt("start").auto_shrink(false).show(ui, |ui| {
        let room = ui.available_height();
        // The mark goes first when there is little room.
        let mark = if room > height + MARK + 70.0 { MARK + 36.0 } else { 0.0 };
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(((room - height - mark) / 2.0).max(12.0));
        ui.vertical_centered(|ui| {
            if mark > 0.0 {
                let (rect, _) = ui.allocate_exact_size(vec2(MARK, mark), Sense::hover());
                paint_mark(ui, p, Rect::from_min_size(rect.min, vec2(MARK, MARK)));
            }
            for (icon, label, command) in rows {
                if row(ui, p, radius, icon, label, &commands::keys(command)) {
                    go = Some(command);
                }
            }
        });
    });
    go
}

/// What to call a folder. A drive has no name.
pub fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
    name.unwrap_or_else(|| folder.display().to_string())
}

fn row(ui: &mut Ui, p: &Palette, radius: u8, icon: Icon, label: &str, keys: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(WIDTH.min(ui.available_width()), ROW), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let hot = resp.hovered() || resp.has_focus();
    if hot {
        ui.painter().rect_filled(rect, radius, p.hover);
    }
    let y = rect.center().y;
    icons::paint(ui, icon, pos2(rect.left() + 18.0, y), 16.0, p.muted);
    let g = ui.painter().layout_no_wrap(label.to_owned(), icons::ui_font(13.5), p.text);
    ui.painter().galley(pos2(rect.left() + 36.0, y - g.size().y / 2.0), g, p.text);
    // The keys from right to left, each in a box.
    let mut right = rect.right() - 10.0;
    for (i, key) in keys.split('+').filter(|k| !k.is_empty()).rev().enumerate() {
        if i > 0 {
            let plus = ui
                .painter()
                .text(pos2(right, y), egui::Align2::RIGHT_CENTER, "+", icons::ui_font(12.0), p.muted);
            right = plus.left() - 4.0;
        }
        let g = ui.painter().layout_no_wrap(key.to_owned(), icons::ui_font(12.0), p.text);
        let cap = Rect::from_min_max(pos2(right - g.size().x.max(10.0) - 12.0, y - 10.0), pos2(right, y + 10.0));
        ui.painter().rect(cap, radius.min(5), p.panel, Stroke::new(1.0, p.line), StrokeKind::Inside);
        ui.painter().galley(cap.center() - g.size() / 2.0, g, p.text);
        right = cap.left() - 4.0;
    }
    resp.clicked()
}

/// CodeCraft's mark, as a faint shape.
fn paint_mark(ui: &Ui, p: &Palette, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, MARK * 0.27, p.line_soft);
    let window = Rect::from_center_size(rect.center(), vec2(MARK * 0.62, MARK * 0.5));
    painter.rect_filled(window, MARK * 0.115, p.editor);
    for i in 0..3 {
        let x = window.left() + MARK * (0.173 + i as f32 * 0.154);
        painter.circle_filled(pos2(x - MARK * 0.018, window.top() + MARK * 0.173), MARK * 0.05, p.line_soft);
    }
}
