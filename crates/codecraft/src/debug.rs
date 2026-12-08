//! Debugging in the window: breakpoints, the line where a program is paused, its calls and its variables.

use std::path::{Path, PathBuf};

use codecraft_dap::{Pause, Step};
use codecraft_theme::Palette;
use egui::{Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::tools::Tool;
use crate::{App, adapters, icons, setup};

const ROW_H: f32 = 24.0;
/// How much of the panel the calls get.
const CALLS: f32 = 0.38;
/// Longer values are cut off.
const MAX_VALUE: usize = 400;

/// Show where a program is paused. Returns the call that was clicked.
pub fn panel(ui: &mut Ui, p: &Palette, pause: &Pause) -> Option<usize> {
    let area = ui.available_rect_before_wrap();
    let (left, right) = area.split_left_right_at_fraction(CALLS);
    ui.painter().vline(right.left(), area.y_range(), Stroke::new(1.0, p.line_soft));
    let part = |ui: &mut Ui, id: &str, rect: Rect| {
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
        part.set_clip_rect(rect.intersect(ui.clip_rect()));
        part.spacing_mut().item_spacing.y = 0.0;
        part
    };
    let clicked = calls(&mut part(ui, "calls", left), p, pause);
    let mut ui = part(ui, "variables", right);
    if let Some(error) = &pause.error {
        crate::empty_state(&mut ui, p, error);
    } else if pause.variables.is_empty() {
        crate::empty_state(&mut ui, p, "No variables here.");
    } else {
        variables(&mut ui, p, pause);
    }
    clicked
}

fn calls(ui: &mut Ui, p: &Palette, pause: &Pause) -> Option<usize> {
    let mut clicked = None;
    let rows = egui::ScrollArea::vertical().auto_shrink(false);
    rows.show_rows(ui, ROW_H, pause.frames.len(), |ui, shown| {
        for i in shown {
            let frame = &pause.frames[i];
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            let on = i == pause.picked;
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &frame.name));
            if on || resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(rect, 0.0, if on { p.select } else { p.hover });
            }
            let place = frame
                .path
                .as_ref()
                .map(|f| format!("{}:{}", setup::name_of(f), frame.line + 1))
                .unwrap_or_default();
            let quiet = if on { p.text } else { p.muted };
            let place = icons::short(ui, &place, icons::ui_font(12.0), quiet, rect.width() * 0.55);
            let at = rect.right() - 12.0 - place.size().x;
            let name = icons::short(ui, &frame.name, icons::ui_font(13.0), p.text, at - rect.left() - 22.0);
            ui.painter()
                .galley(pos2(rect.left() + 12.0, rect.center().y - name.size().y / 2.0), name, p.text);
            ui.painter().galley(pos2(at, rect.center().y - place.size().y / 2.0), place, quiet);
            let tip = frame.path.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
            if resp.on_hover_text(tip).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

fn variables(ui: &mut Ui, p: &Palette, pause: &Pause) {
    let rows = egui::ScrollArea::vertical().auto_shrink(false);
    rows.show_rows(ui, ROW_H, pause.variables.len(), |ui, shown| {
        for variable in &pause.variables[shown] {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            if resp.hovered() {
                ui.painter().rect_filled(rect, 0.0, p.hover);
            }
            let value = one_line(&variable.value);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, format!("{} = {value}", variable.name)));
            let font = egui::FontId::monospace(12.5);
            let mut x = rect.left() + 12.0;
            let color = match variable.kind.as_str() {
                "str" | "bytes" => p.syntax.string,
                "int" | "float" | "complex" => p.syntax.number,
                "bool" | "NoneType" => p.syntax.keyword,
                _ => p.text,
            };
            for (text, color) in [(variable.name.as_str(), p.syntax.constant), (" = ", p.muted), (&value, color)] {
                let text = icons::short(ui, text, font.clone(), color, rect.right() - 12.0 - x);
                let at = pos2(x, rect.center().y - text.size().y / 2.0);
                x += text.size().x;
                ui.painter().galley(at, text, color);
            }
            if !variable.kind.is_empty() {
                resp.on_hover_text(&variable.kind);
            }
        }
    });
}

/// The start of a value, on one line.
fn one_line(value: &str) -> String {
    let short: String = value.chars().take(MAX_VALUE).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if short.len() < value.len() { short + "…" } else { short }
}

/// Windows doesn't care about capitals in paths.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || (cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b))
}

impl App {
    /// Where adapters go.
    pub fn adapters(&self) -> Option<PathBuf> {
        self.store.dir().map(|d| d.join("servers"))
    }

    pub fn debugger_installed(&self) -> bool {
        adapters::is_installed(self.adapters().as_deref())
    }

    pub fn remove_debugger(&mut self) {
        if let Err(e) = adapters::remove(self.adapters().as_deref()) {
            self.error = Some(format!("The debugger couldn't be removed: {e}. Stop what is being debugged first."));
        }
    }

    /// Set a breakpoint where the caret is, or take it away.
    pub fn toggle_breakpoint(&mut self) {
        if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
            let line = codecraft_text::cursor::line_col(&doc.buffer, doc.sel.head).0;
            doc.toggle_breakpoint(line);
        }
    }

    /// Keep the breakpoints of open files, and tell running programs about new ones.
    pub fn keep_breakpoints(&mut self) {
        for tab in &mut self.tabs {
            let toggled = std::mem::take(&mut tab.toggled);
            let Some(path) = tab.buffer.path().map(Path::to_path_buf) else { continue };
            // The lines of a file that isn't saved don't match the one on disk.
            if toggled || !(tab.buffer.is_modified() || tab.is_gone()) {
                self.breakpoints.set(&path, &tab.breakpoints);
            }
            if toggled {
                self.debugs.set_breakpoints(&path, &tab.breakpoints.iter().copied().collect::<Vec<_>>());
            }
        }
        if let Err(e) = self.breakpoints.save() {
            self.error = Some(format!("Couldn't save the breakpoints: {e}"));
        }
    }

    /// Follow a program that was paused, and mark its line.
    pub fn tick_debug(&mut self, ctx: &egui::Context) {
        self.keep_breakpoints();
        if self.debugs.take_paused() && !self.at_welcome() {
            if !self.tools.is_open(Tool::Debug) {
                self.show_window(Tool::Debug);
            }
            self.show_paused();
            // Not for tests in a window off the screen.
            if !ctx.input(|i| i.focused) && std::env::var_os("CODECRAFT_ASIDE").is_none() {
                if ctx.input(|i| i.viewport().minimized == Some(true)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            ctx.request_repaint();
        }
        let place = self
            .debugs
            .pause()
            .and_then(|p| p.frames.get(p.picked))
            .and_then(|f| Some((f.path.as_ref()?, f.line)));
        for tab in &mut self.tabs {
            let path = tab.buffer.path();
            tab.paused = place.filter(|(at, _)| path.is_some_and(|path| same_file(at, path))).map(|p| p.1);
        }
    }

    /// Go to the line where the program is paused.
    pub fn show_paused(&mut self) {
        let frame = self.debugs.pause().and_then(|p| p.frames.get(p.picked));
        let Some((path, line)) = frame.and_then(|f| Some((f.path.clone()?, f.line))) else {
            return;
        };
        // The tab that is open already, also when its path is written in another way.
        let open = self.tabs.iter().filter_map(|t| t.path()).find(|t| same_file(t, &path));
        let path = open.map_or(path.clone(), Path::to_path_buf);
        if path.is_file() {
            self.jump(&path, line, 0);
        }
    }

    /// Show one of the calls that led to where the program is.
    pub fn show_call(&mut self, call: usize) {
        self.debugs.pick(call);
        self.show_paused();
    }

    pub fn step(&mut self, step: Step) {
        self.debugs.step(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_fit_on_a_line() {
        assert_eq!(one_line("a\nb"), "a b");
        assert_eq!(one_line(&"é".repeat(MAX_VALUE + 1)).chars().count(), MAX_VALUE + 1);
        assert_eq!(one_line(&"é".repeat(MAX_VALUE)).chars().last(), Some('é'));
    }
}
