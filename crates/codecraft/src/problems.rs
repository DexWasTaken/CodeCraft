//! What is wrong with the code: the Problems window, the bar that offers language support, and the colours
//! both share with the editor.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use codecraft_lsp::{Problem, Severity};
use codecraft_theme::Palette;
use egui::{Color32, Key, Modifiers, RichText, Sense, Ui, pos2, vec2};

use crate::icons::{self, Icon};
use crate::index;
use crate::results::{self, line};
use crate::servers::{Answer, Bar};

const ROW_H: f32 = 24.0;
/// Yellow means modified, so warnings are orange.
const WARNING: Color32 = Color32::from_rgb(0xE8, 0x8B, 0x35);

/// The icon and colour of a problem.
pub fn mark(p: &Palette, severity: Severity) -> (Icon, Color32) {
    match severity {
        Severity::Error => (Icon::Xc, p.error),
        Severity::Warning => (Icon::Alert, codecraft_theme::readable(WARNING, p.editor)),
        Severity::Info | Severity::Hint => (Icon::Alert, p.muted),
    }
}

/// "1 error, 2 warnings", without what there is none of.
pub fn summary((errors, warnings): (usize, usize)) -> String {
    let part = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let parts: Vec<String> = [part(errors, "error"), part(warnings, "warning")].into_iter().flatten().collect();
    if parts.is_empty() { "No problems".to_owned() } else { parts.join(", ") }
}

pub enum Go {
    Problem(PathBuf, Problem),
    /// Back to the code.
    Editor,
}

#[derive(Default)]
pub struct Window {
    /// Files whose problems are out of sight.
    closed: BTreeSet<PathBuf>,
    /// A row: files and their problems, without those of closed files.
    picked: usize,
    reveal: bool,
    scroll: f32,
    height: f32,
}

impl Window {
    /// Draw the list in the rest of `ui`. `empty` is what to say when there is nothing in it.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, root: &Path, all: &BTreeMap<&Path, Vec<&Problem>>, empty: &str) -> Option<Go> {
        let mut rows: Vec<(&Path, usize, Option<&Problem>)> = Vec::new();
        for (path, list) in all {
            let list: Vec<&Problem> = list.iter().copied().filter(|q| q.severity != Severity::Hint).collect();
            if !list.is_empty() {
                rows.push((path, list.len(), None));
                if !self.closed.contains(*path) {
                    rows.extend(list.iter().map(|q| (*path, 0, Some(*q))));
                }
            }
        }
        if rows.is_empty() {
            crate::empty_state(ui, p, empty);
            return None;
        }
        self.picked = self.picked.min(rows.len() - 1);
        let id = egui::Id::unique("problems");
        ui.interact(ui.available_rect_before_wrap(), id, Sense::focusable_noninteractive());
        let has_keys = ui.memory(|m| m.has_focus(id));
        if has_keys {
            let filter = egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
        let key = |k| has_keys && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            return Some(Go::Editor);
        }
        let page = ((self.height / ROW_H) as usize).max(2) - 1;
        let before = self.picked;
        match () {
            () if key(Key::ArrowDown) => self.picked += 1,
            () if key(Key::ArrowUp) => self.picked = before.saturating_sub(1),
            () if key(Key::PageDown) => self.picked += page,
            () if key(Key::PageUp) => self.picked = before.saturating_sub(page),
            () => {}
        }
        self.picked = self.picked.min(rows.len() - 1);
        self.reveal |= self.picked != before;
        let mut opened = key(Key::Enter).then_some(self.picked);

        let mut scroll = egui::ScrollArea::vertical().id_salt("problems").auto_shrink(false);
        if std::mem::take(&mut self.reveal) {
            let top = self.picked as f32 * ROW_H;
            scroll = scroll.vertical_scroll_offset(self.scroll.clamp((top + ROW_H - self.height).clamp(0.0, top), top));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let out = scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for i in range {
                let (path, count, problem) = rows[i];
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let picked = i == self.picked;
                if picked {
                    ui.painter().rect_filled(rect, 0.0, if has_keys { p.select } else { p.select_soft });
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, p.hover);
                }
                let quiet = if picked { p.text } else { p.muted };
                let label = match problem {
                    Some(problem) => row(ui, p, rect, problem, quiet),
                    None => {
                        let file = results::FileRow {
                            path,
                            rel: &index::relative(root, path),
                            count,
                            closed: self.closed.contains(path),
                        };
                        file.draw(ui, p, rect, quiet)
                    }
                };
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, picked, &label));
                if resp.clicked() {
                    opened = Some(i);
                }
                if let Some(problem) = problem {
                    resp.on_hover_ui_at_pointer(|ui| details(ui, p, &[problem]));
                }
            }
        });
        self.scroll = out.state.clamped_offset().y;
        self.height = out.inner_rect.height();
        self.picked = opened.unwrap_or(self.picked);
        let (path, _, problem) = rows[opened?];
        if let Some(problem) = problem {
            return Some(Go::Problem(path.to_path_buf(), problem.clone()));
        }
        ui.memory_mut(|m| m.request_focus(id));
        if !self.closed.remove(path) {
            self.closed.insert(path.to_path_buf());
        }
        None
    }
}

fn row(ui: &Ui, p: &Palette, rect: egui::Rect, problem: &Problem, quiet: Color32) -> String {
    let y = rect.center().y;
    let (icon, color) = mark(p, problem.severity);
    icons::paint(ui, icon, pos2(rect.left() + 42.0, y), 14.0, color);
    let first = problem.message.lines().next().unwrap_or_default();
    let small = egui::TextFormat::simple(icons::ui_font(12.0), quiet);
    let place = format!("line {}", problem.start.0 + 1);
    let mut job = egui::text::LayoutJob::default();
    job.append(first, 0.0, egui::TextFormat::simple(icons::ui_font(13.0), p.text));
    job.append(&place, 10.0, small.clone());
    job.append(&problem.source, 10.0, small);
    line(ui, rect, 56.0, 12.0, job);
    format!("{:?}, {place}: {first}", problem.severity)
}

/// The full messages, for a tooltip.
pub fn details(ui: &mut Ui, p: &Palette, list: &[&Problem]) {
    ui.set_max_width(520.0);
    for problem in list {
        ui.label(RichText::new(&problem.message).color(p.text));
        ui.label(RichText::new(&problem.source).size(12.0).color(p.muted));
    }
}

/// The bar above the code. `folder` is the project's name. Returns what was clicked.
pub fn bar(ui: &mut Ui, p: &Palette, bar: &Bar, folder: &str) -> Option<Answer> {
    let (text, buttons) = match bar {
        Bar::Install(kind) => (
            format!(
                "{} support isn't installed. It shows errors and completes code as you type. ({})",
                kind.name(),
                kind.about()
            ),
            vec![
                ("Install", Answer::Install(*kind)),
                ("Not now", Answer::NotNow),
                ("Don't ask again", Answer::Never(*kind)),
            ],
        ),
        Bar::Installing(kind) => (format!("Installing {} support…", kind.name()), Vec::new()),
        Bar::Tool(kind, tool, _) => (
            format!(
                "{} support needs {tool}, which wasn't found. Restart CodeCraft after installing it.",
                kind.name()
            ),
            vec![("Not now", Answer::NotNow), ("Don't ask again", Answer::Never(*kind))],
        ),
        Bar::Failed(kind, why) => (
            format!("{} support {why}", kind.name()),
            vec![("Try again", Answer::Retry(*kind)), ("Not now", Answer::NotNow)],
        ),
        Bar::Trust => (
            format!("Do you trust the code in “{folder}”? Checking it for errors can run parts of it, such as build scripts."),
            vec![("Trust this folder", Answer::Trust), ("Not now", Answer::NotNow)],
        ),
    };
    let mut picked = None;
    let frame = egui::Frame::new().fill(p.raised).inner_margin(egui::Margin::symmetric(12, 6));
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            if matches!(bar, Bar::Installing(_)) {
                ui.add(egui::Spinner::new().size(14.0).color(p.muted));
            }
            ui.label(RichText::new(text).color(p.text));
            if let Bar::Tool(_, tool, url) = bar
                && ui.button(format!("Get {tool}")).clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(*url));
            }
            for (i, (label, answer)) in buttons.into_iter().enumerate() {
                let mut button = egui::Button::new(RichText::new(label).color(p.text));
                if i == 0 && !matches!(bar, Bar::Tool(..)) {
                    button = button.fill(p.select);
                }
                if ui.add(button).clicked() {
                    picked = Some(answer);
                }
            }
        });
    });
    let rect = shown.response.rect;
    ui.painter().hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, p.line_soft));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_well() {
        let texts = [(0, 0), (1, 0), (0, 2), (3, 1)].map(summary);
        assert_eq!(texts, ["No problems", "1 error", "2 warnings", "3 errors, 1 warning"]);
    }
}
