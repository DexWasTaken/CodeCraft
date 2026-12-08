//! Draws the tool windows around the editor, with their icons at the edges, and moves them: by dragging an
//! icon, or from the menu of a window.

use egui::{CursorIcon, Id, Key, Modifiers, Order, Popup, PopupCloseBehavior, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::commands::{self, Command};
use crate::icons::{self, ChipStyle, Icon, Part, Tone};
use crate::tools::{Drop, STEP, Side, Slot, Tool, Tools};
use crate::{App, HEAD_H, STRIPE_W};

const MENU_W: f32 = 270.0;

/// What is drawn and dragged, as opposed to how the windows are arranged.
#[derive(Default)]
pub struct Dock {
    /// Where the icons are on this frame.
    icons: Vec<(Tool, Rect)>,
    /// The window whose icon is being dragged.
    dragged: Option<Tool>,
}

impl App {
    /// Change the tool windows. The editor gets the keyboard when the terminal goes and nothing takes its
    /// place, or when the Run window goes that had it.
    pub fn change_tools(&mut self, change: impl FnOnce(&mut Tools)) {
        let slot = self.tools.slot(Tool::Terminal);
        let had = self.tools.is_open(Tool::Terminal);
        change(&mut self.tools);
        let terminal = had && self.tools.shown(slot).is_none() && !self.tools.is_open(Tool::Terminal);
        let run = (self.runs.console.had_focus && !self.tools.is_open(Tool::Run)) || (self.debugs.console.had_focus && !self.tools.is_open(Tool::Debug));
        let tree = self.explorer.had_focus && !self.tools.is_open(Tool::Project);
        if tree {
            self.explorer.let_go();
        }
        if (terminal || run || tree)
            && let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i))
        {
            doc.focus = true;
        }
    }

    /// Show a tool window, with the keyboard when it is the terminal.
    pub fn show_window(&mut self, tool: Tool) {
        self.change_tools(|t| t.show(tool));
        if tool == Tool::Terminal {
            self.terminals.open(true);
        }
    }

    /// Show a tool window, or hide it when it already shows.
    pub fn toggle_window(&mut self, tool: Tool) {
        if self.tools.is_open(tool) {
            self.change_tools(|t| t.hide(tool));
        } else {
            self.show_window(tool);
        }
    }

    /// The tool windows and the editor, with the icons at both edges.
    pub fn dock(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let joined = self.look.corners.joined();
        let whole = ui.available_rect_before_wrap();
        let area = whole.shrink2(vec2(STRIPE_W, 0.0));
        if self.dock.dragged.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.dock.dragged = None;
        }
        self.dock.icons.clear();
        self.stripe(ui, whole.with_max_x(area.left()), Side::Left);
        self.stripe(ui, whole.with_min_x(area.right()), Side::Right);

        let areas = self.tools.areas(area);
        let mut lines = Vec::new();
        for (side, rect) in Side::ALL.into_iter().zip(areas.sides) {
            let Some(rect) = rect else { continue };
            self.part(ui, side as usize, rect, p.panel, |app, ui| app.side(ui, side));
            let line = match side {
                Side::Left => rect.with_min_x(rect.right()),
                Side::Bottom => rect.with_max_y(rect.top()),
                Side::Right => rect.with_max_x(rect.left()),
            };
            lines.push((side, line));
        }
        self.part(ui, Side::ALL.len(), areas.editor, p.editor, Self::editor);
        // After the windows, so their edges win from what is next to them.
        for (side, line) in lines {
            let (on, pos) = grip(ui, ("dock-edge", side as usize), line, 1 - side.axis());
            if let Some(pos) = pos {
                self.tools.resize(side, area, pos);
            }
            if on || joined {
                let color = if on { p.indicator } else { p.line };
                ui.painter().line_segment([line.min, line.max], Stroke::new(1.0, color));
            }
        }
        if joined {
            for x in [area.left(), area.right()] {
                ui.painter().vline(x, area.y_range(), Stroke::new(1.0, p.line));
            }
        }
        self.drag_icon(ui, area);
        ui.advance_cursor_after_rect(whole);
        if !ui.input(|i| i.pointer.any_down())
            && let Err(e) = self.tools.save()
        {
            self.error = Some(format!("Couldn't save where the tool windows are: {e}"));
        }
    }

    /// One of the areas with rounded corners.
    fn part(&mut self, ui: &mut Ui, id: usize, rect: Rect, fill: egui::Color32, content: impl FnOnce(&mut App, &mut Ui)) {
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("dock", id)).max_rect(rect));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.island(fill).show(&mut ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.in_island(ui, content);
        });
    }

    /// The windows that show on a side: one, or two with a divider.
    fn side(&mut self, ui: &mut Ui, side: Side) {
        let area = ui.max_rect();
        let [first, second] = side.slots().map(|s| self.tools.shown(s));
        if let (Some(first), Some(second)) = (first, second) {
            let [a, b] = self.tools.halves(side, area);
            self.window(ui, a, first);
            self.window(ui, b, second);
            let axis = side.axis();
            let line = if axis == 0 { a.with_min_x(a.right()) } else { a.with_min_y(a.bottom()) };
            let (on, pos) = grip(ui, ("dock-split", side as usize), line, axis);
            if let Some(pos) = pos {
                self.tools.split(side, area, pos);
            }
            let color = if on { self.palette.indicator } else { self.palette.line };
            ui.painter().line_segment([line.min, line.max], Stroke::new(1.0, color));
        } else if let Some(tool) = first.or(second) {
            self.window(ui, area, tool);
        }
    }

    fn window(&mut self, ui: &mut Ui, rect: Rect, tool: Tool) {
        let p = self.palette;
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(tool.name()).max_rect(rect).layout(layout));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.window_head(&mut ui, tool);
        let body = ui.available_rect_before_wrap();
        if !matches!(tool, Tool::Project | Tool::Outline) {
            ui.painter().hline(body.x_range(), body.top(), Stroke::new(1.0, p.line_soft));
        }
        self.window_body(&mut ui, tool);
        // Only its place: asking for its response can take the keyboard away.
        let focused = ui.memory(|m| m.focused());
        let place = focused.and_then(|id| ui.ctx().viewport(|v| v.this_pass.widgets.get(id).map(|w| w.rect)));
        if place.is_some_and(|r| body.contains(r.center())) {
            self.tool_focus = Some(tool);
            // The same line as under the tab of a file that has the keyboard.
            let line = body.with_max_y(body.top() + 2.0);
            ui.painter().rect_filled(line, 0.0, p.indicator);
        } else if self.tool_focus == Some(tool) {
            self.tool_focus = None;
        }
    }

    fn window_body(&mut self, ui: &mut Ui, tool: Tool) {
        match tool {
            Tool::Project => self.project(ui),
            Tool::Outline => self.outline(ui),
            Tool::Find => self.find_body(ui),
            Tool::Run => self.run_body(ui, false),
            Tool::Debug => self.run_body(ui, true),
            Tool::Terminal => self.terminal_body(ui),
            Tool::Problems => self.problems_body(ui),
            Tool::Git => self.git_body(ui),
            Tool::History => {
                let doc = self.active.and_then(|i| self.tabs.get_mut(i));
                if let Some(error) = self.history.show(ui, doc, &self.palette) {
                    self.error = Some(error);
                }
            }
        }
    }

    /// The name of a window with the others in its place next to it, as tabs or in a menu when there is no
    /// room for those.
    fn window_head(&mut self, ui: &mut Ui, tool: Tool) {
        let (p, radius) = (self.palette, self.radii().small);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("head").max_rect(rect).layout(layout));
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(6.0);
        let all = self.tools.icons(self.tools.slot(tool));
        let width = |t: &Tool| {
            let text = format!("{} {}", t.name(), self.count(*t).map(|n| n.to_string()).unwrap_or_default());
            ui.painter().layout_no_wrap(text, icons::ui_font(13.0), p.text).size().x + 46.0
        };
        let room = all.iter().map(width).sum::<f32>() < rect.width() - 70.0;
        let mut picked = None;
        if all.len() > 1 && room {
            for t in &all {
                if self.window_tab(&mut ui, *t, *t == tool).clicked() {
                    picked = Some(*t);
                }
            }
        } else {
            let mut parts = vec![Part::Text(tool.name().into(), icons::semibold(13.0), p.text)];
            parts.extend(self.count(tool).map(|n| Part::Text(n.to_string(), icons::ui_font(11.0), p.muted)));
            if all.len() > 1 {
                parts.push(Part::Icon(Icon::ChevD, 14.0, p.faint));
                let style = ChipStyle {
                    pad: 6.0,
                    ..self.widget_style(26.0)
                };
                let title = icons::chip(&mut ui, &p, &style, &format!("{}: other windows in this place", tool.name()), parts);
                Popup::menu(&title).show(|ui| {
                    ui.set_width(170.0);
                    for t in &all {
                        let button = egui::Button::new(t.name()).selected(*t == tool).min_size(vec2(170.0, 28.0));
                        if ui.add(button).clicked() {
                            picked = Some(*t);
                        }
                    }
                });
            } else {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                for part in parts {
                    if let Part::Text(text, font, color) = part {
                        ui.label(egui::RichText::new(text).font(font).color(color));
                    }
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let label = format!("Hide {}", tool.name());
            if icons::icon_button(ui, &p, radius, 24.0, Icon::Minus, &label, Tone::Normal).clicked() {
                self.change_tools(|t| t.hide(tool));
            }
            let more = icons::icon_button(ui, &p, radius, 24.0, Icon::More, "Move or hide this window", Tone::Normal);
            Popup::menu(&more).align(egui::RectAlign::BOTTOM_END).show(|ui| self.window_menu(ui, tool));
        });
        if let Some(t) = picked {
            self.show_window(t);
        }
    }

    fn window_tab(&self, ui: &mut Ui, tool: Tool, on: bool) -> Response {
        let p = self.palette;
        let color = if on { p.text } else { p.muted };
        let mut parts = vec![
            Part::Icon(tool.icon(), 16.0, color),
            Part::Text(tool.name().into(), icons::ui_font(13.0), color),
        ];
        parts.extend(self.count(tool).map(|n| Part::Text(n.to_string(), icons::ui_font(11.0), p.muted)));
        let style = ChipStyle {
            pad: 10.0,
            fill: on.then_some(p.plate()),
            ..self.widget_style(28.0)
        };
        icons::chip(ui, &p, &style, tool.name(), parts)
    }

    /// The number next to a window's name.
    fn count(&self, tool: Tool) -> Option<usize> {
        let count = match tool {
            Tool::Git => self.repo.as_ref().map_or(0, |r| r.files.len()),
            Tool::Problems => {
                let (errors, warnings) = self.servers.count();
                errors + warnings
            }
            _ => 0,
        };
        (count > 0).then_some(count)
    }

    /// The icons at one edge: those of its two places at the top, and half of those of the bottom side.
    fn stripe(&mut self, ui: &mut Ui, rect: Rect, side: Side) {
        let p = self.palette;
        let layout = egui::Layout::top_down(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("stripe", side as usize)).max_rect(rect).layout(layout));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing.y = STEP - 30.0;
        ui.add_space(8.0);
        if side == Side::Right {
            let bell = icons::icon_button(ui, &p, self.pill(), 30.0, Icon::Bell, "Notifications", Tone::Normal);
            if self.error.is_some() {
                icons::count_badge(ui, &p, bell.rect, 1);
            }
        }
        let [top, low] = side.slots();
        self.stripe_icons(ui, top);
        if !self.tools.icons(low).is_empty() {
            let (line, _) = ui.allocate_exact_size(vec2(20.0, 5.0), Sense::hover());
            ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, p.line));
            self.stripe_icons(ui, low);
        }
        if side == Side::Left {
            let more = icons::icon_button(ui, &p, self.pill(), 30.0, Icon::More, "Tool windows", Tone::Normal);
            Popup::menu(&more)
                .align(egui::RectAlign::RIGHT_START)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.icons_menu(ui));
        }
        let bottom = if side == Side::Left { Slot::BottomLeft } else { Slot::BottomRight };
        let count = self.tools.icons(bottom).len();
        ui.add_space((ui.available_height() - count as f32 * STEP - 4.0).max(0.0));
        self.stripe_icons(ui, bottom);
    }

    fn stripe_icons(&mut self, ui: &mut Ui, slot: Slot) {
        for tool in self.tools.icons(slot) {
            let tone = if self.tools.is_open(tool) { Tone::Active } else { Tone::Normal };
            let tip = match tool {
                Tool::Terminal => commands::tip(tool.name(), Command::Terminal),
                Tool::Outline => commands::tip(tool.name(), Command::Outline),
                Tool::Run => commands::tip(tool.name(), Command::Run),
                Tool::Debug => commands::tip(tool.name(), Command::Debug),
                Tool::Project => commands::tip(tool.name(), Command::Project),
                Tool::Git => commands::tip(tool.name(), Command::Git),
                _ => tool.name().to_owned(),
            };
            // Its own id, so the rest of a drag isn't lost when the icons change places.
            let button = ui.push_id(tool.name(), |ui| {
                icons::icon_button(ui, &self.palette, self.pill(), 30.0, tool.icon(), &tip, tone)
            });
            let button = button.inner.interact(Sense::click_and_drag());
            let busy = match tool {
                Tool::Run => !self.runs.running().is_empty(),
                Tool::Debug => !self.debugs.running().is_empty(),
                _ => false,
            };
            if busy {
                ui.painter().circle_filled(button.rect.right_top() + vec2(-6.0, 6.0), 3.5, self.palette.ok);
            }
            self.dock.icons.push((tool, button.rect));
            if button.clicked() {
                self.toggle_window(tool);
            }
            if button.drag_started_by(egui::PointerButton::Primary) {
                self.dock.dragged = Some(tool);
            }
            button.context_menu(|ui| self.window_menu(ui, tool));
        }
    }

    /// Show where the dragged icon goes, and move its window once it is let go.
    fn drag_icon(&mut self, ui: &Ui, area: Rect) {
        let Some(tool) = self.dock.dragged else { return };
        let pos = ui.input(|i| i.pointer.interact_pos());
        let whole = area.expand2(vec2(STRIPE_W, 0.0));
        let pos = pos.filter(|p| whole.contains(*p));
        let to = pos.and_then(|pos| self.tools.drop_at(tool, pos, area, &self.dock.icons));
        // Dropped on the side it is on already, it keeps its place among the icons.
        let same = |(slot, _): &Drop| pos.is_some_and(|p| area.contains(p)) && *slot == self.tools.slot(tool);
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dock.dragged = None;
            if let Some(to) = to.filter(|t| !same(t)) {
                self.change_tools(|t| t.put(tool, to));
                if pos.is_some_and(|p| area.contains(p)) {
                    self.show_window(tool);
                }
                ui.ctx().request_repaint();
            }
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let p = self.palette;
        let painter = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("dock-drag")));
        if let Some((slot, before)) = to {
            let rect = self.tools.preview(tool, slot, area).shrink(f32::from(self.gap) + 1.0);
            painter.rect_filled(rect, self.radii().panel, p.indicator.gamma_multiply(0.18));
            let stroke = Stroke::new(2.0, p.indicator);
            painter.rect_stroke(rect, self.radii().panel, stroke, egui::StrokeKind::Inside);
            if let Some((_, icon)) = self.dock.icons.iter().find(|i| Some(i.0) == before) {
                painter.hline(icon.x_range(), icon.top() - 2.0, stroke);
            }
        }
        if let Some(pos) = pos {
            let text = painter.layout_no_wrap(tool.name().to_owned(), icons::ui_font(13.0), p.text);
            let plate = Rect::from_min_size(pos + vec2(12.0, 12.0), text.size() + vec2(20.0, 10.0));
            // Not off the right or bottom of the window.
            let plate = plate.translate((whole.max - plate.max).min(vec2(0.0, 0.0)));
            painter.rect(plate, self.radii().control, p.panel, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            painter.galley(plate.min + vec2(10.0, 5.0), text, p.text);
        }
    }

    /// Where a window goes, and its icon.
    fn window_menu(&mut self, ui: &mut Ui, tool: Tool) {
        ui.set_width(MENU_W);
        ui.spacing_mut().item_spacing.y = 0.0;
        let p = self.palette;
        self.menu_heading(ui, &format!("Move {} to", tool.name()));
        for choice in self.tools.choices(tool) {
            let on = choice.on;
            if self.menu_row(ui, None, &choice.label, on, |ui, right, y| {
                let window = Rect::from_center_size(pos2(right - 10.0, y), vec2(20.0, 14.0));
                let color = if on { p.text } else { p.muted };
                ui.painter().rect_stroke(window, 2.0, Stroke::new(1.5, color), egui::StrokeKind::Middle);
                ui.painter().rect_filled(corner(choice.slot, choice.whole, window), 0.0, color);
            }) {
                if !on {
                    self.change_tools(|t| t.put(tool, (choice.slot, None)));
                }
                // A move nobody can see looks like it didn't work.
                self.show_window(tool);
                ui.close();
            }
        }
        self.menu_divider(ui);
        let icon = self.tools.has_icon(tool);
        let label = if icon { "Hide the window and its icon" } else { "Keep its icon" };
        if self.menu_row(ui, None, label, false, |_, _, _| {}) {
            self.change_tools(|t| t.set_icon(tool, !icon));
            ui.close();
        }
        self.menu_ends(ui);
    }

    /// Which windows have an icon.
    fn icons_menu(&mut self, ui: &mut Ui) {
        ui.set_width(MENU_W);
        ui.spacing_mut().item_spacing.y = 0.0;
        let p = self.palette;
        self.menu_heading(ui, "Icons to show");
        for tool in Tool::ALL {
            let icon = self.tools.has_icon(tool);
            if self.menu_row(ui, None, tool.name(), false, |ui, right, y| {
                icons::paint(ui, tool.icon(), pos2(right - MENU_W + 24.0, y), 16.0, if icon { p.text } else { p.faint });
                if icon {
                    icons::paint(ui, Icon::Check, pos2(right - 7.0, y), 14.0, p.text);
                }
            }) {
                self.change_tools(|t| t.set_icon(tool, !icon));
            }
        }
        self.menu_divider(ui);
        self.menu_ends(ui);
    }

    /// The last rows of both menus, for all windows.
    fn menu_ends(&mut self, ui: &mut Ui) {
        let p = self.palette;
        for (label, command) in [("Hide all windows", Command::HideTools), ("Restore the default places", Command::ResetTools)] {
            if self.menu_row(ui, None, label, false, |ui, right, y| {
                let keys = commands::keys(command);
                ui.painter()
                    .text(pos2(right, y), egui::Align2::RIGHT_CENTER, keys, icons::ui_font(12.0), p.muted);
            }) {
                self.run(command, ui.ctx());
                ui.close();
            }
        }
    }
}

/// A line to drag, along `axis` (0 is sideways). Tells whether it is in use, and where it is dragged to.
fn grip(ui: &Ui, id: (&str, usize), line: Rect, axis: usize) -> (bool, Option<egui::Pos2>) {
    let grip = ui.interact(line.expand(4.0), Id::unique(id), Sense::click_and_drag());
    let on = grip.hovered() || grip.dragged();
    if on {
        ui.ctx().set_cursor_icon([CursorIcon::ResizeHorizontal, CursorIcon::ResizeVertical][axis]);
    }
    (on, grip.interact_pointer_pos().filter(|_| grip.dragged()))
}

/// The part of a small drawing of the window that stands for `slot`, or for its `whole` side.
fn corner(slot: Slot, whole: bool, window: Rect) -> Rect {
    let side = match slot.side() {
        Side::Left => window.with_max_x(window.left() + 6.0),
        Side::Bottom => window.with_min_y(window.bottom() - 5.0),
        Side::Right => window.with_min_x(window.right() - 6.0),
    };
    if whole {
        return side;
    }
    let (a, b) = if slot.side().axis() == 0 {
        side.split_left_right_at_fraction(0.5)
    } else {
        side.split_top_bottom_at_fraction(0.5)
    };
    if slot.side().slots()[0] == slot { a } else { b }
}
