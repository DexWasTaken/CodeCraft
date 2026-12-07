//! What the Terminal and Run windows share: the keyboard and mouse in a terminal, drawing it, and the tabs
//! above it.

use std::time::{Duration, Instant};

use codecraft_terminal::{Action, Button, Key, Mods, Screen, Select, Size, Spot, Terminal};
use codecraft_theme::Palette;
use egui::{Event, Modifiers, PointerButton, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::cells;
use crate::icons::{self, ChipStyle, Icon, Part, Tone};

const HEAD_H: f32 = 32.0;
const BLINK: Duration = Duration::from_millis(530);
/// How far one step of the wheel goes, for programs that count steps.
const WHEEL_STEP: f32 = 40.0;

/// Where the text goes.
pub struct Place {
    pub area: Rect,
    inner: Rect,
    cell: Vec2,
    pub size: Size,
    pub resp: egui::Response,
}

impl Place {
    /// The rest of `ui`.
    pub fn new(ui: &Ui, id: egui::Id, name: &str) -> Place {
        let area = ui.available_rect_before_wrap();
        let resp = ui.interact(area, id, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, name));
        let inner = Rect::from_min_max(area.min + vec2(12.0, 6.0), area.max - vec2(14.0, 4.0));
        let cell = cells::cell(ui.painter());
        let size = Size {
            columns: ((inner.width() / cell.x) as usize).clamp(2, 1000),
            rows: ((inner.height() / cell.y) as usize).clamp(1, 1000),
        };
        Place { area, inner, cell, size, resp }
    }
}

#[derive(Default)]
pub struct Console {
    /// Take the keyboard on the next frame.
    pub focus: bool,
    /// The keyboard was here on the last frame.
    pub focused: bool,
    /// It was, and nothing else took it since.
    pub had_focus: bool,
    pub size: Option<Size>,
    /// The button that went down in the terminal. The program in it gets to know when it has the mouse.
    held: Option<(PointerButton, bool)>,
    /// Where the mouse was last, for programs that follow it.
    spot: Option<Spot>,
    /// What the wheel turned without making up a whole line.
    wheel: f32,
    blink_from: Option<Instant>,
}

impl Console {
    /// The window isn't on screen.
    pub fn hide(&mut self) {
        self.focus = false;
        self.focused = false;
        self.had_focus = false;
        self.held = None;
    }

    /// Take the keyboard when asked to, and get it back after a dialog or another window had it.
    pub fn keyboard(&mut self, ui: &Ui, id: egui::Id, blocked: bool, terminal: Option<&Terminal>) {
        let window = ui.input(|i| i.focused);
        match ui.memory(egui::Memory::focused) {
            _ if blocked => {
                ui.memory_mut(|m| m.surrender_focus(id));
                self.focus = self.had_focus;
            }
            Some(f) if f == id => self.had_focus = true,
            Some(_) => self.had_focus = false,
            None if self.had_focus && window => self.focus = true,
            None => {}
        }
        let clicked = ui.input(|i| i.pointer.any_pressed()) && ui.ctx().is_pointer_over_egui() && pressed_in(ui, id);
        if self.focus && !blocked && ui.memory(|m| m.top_modal_layer().is_some()) {
            // A dialog that just closed still keeps the keyboard for this frame.
            ui.ctx().request_repaint();
        } else if (self.focus || clicked) && !blocked {
            ui.memory_mut(|m| m.request_focus(id));
            self.focus = false;
            self.blink_from = Some(Instant::now());
        }
        let focused = !blocked && ui.memory(|m| m.has_focus(id));
        if focused != self.focused
            && let Some(terminal) = terminal
        {
            terminal.focus(focused);
        }
        self.focused = focused;
        if focused {
            let filter = egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
    }

    /// Something was typed, so the cursor shows.
    pub fn typed(&mut self, event: &Event) {
        if matches!(event, Event::Text(_) | Event::Paste(_) | Event::Key { pressed: true, .. }) {
            self.blink_from = Some(Instant::now());
        }
    }

    /// The keys for the window itself. All others go to the program.
    pub fn press(&self, ui: &Ui, key: egui::Key, m: Modifiers, terminal: &Terminal) {
        use egui::Key as K;
        let ctrl_shift = m.command && m.shift && !m.alt;
        let page = self.page();
        match key {
            K::C if ctrl_shift => copy(ui, terminal),
            K::V if ctrl_shift => ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            K::PageUp | K::PageDown if m.shift && !m.command && !m.alt && !terminal.full_screen() => {
                terminal.scroll(if key == K::PageUp { page } else { -page });
            }
            _ => {
                if let Some(key) = to_key(key) {
                    terminal.key(key, mods(m));
                }
            }
        }
    }

    /// The same once the program has ended, when there is only text to look at and copy.
    pub fn read(&self, ui: &Ui, event: &Event, terminal: &Terminal) {
        use egui::Key as K;
        match event {
            Event::Copy => copy(ui, terminal),
            Event::Key {
                key, pressed: true, modifiers, ..
            } => match key {
                K::C if modifiers.command && modifiers.shift => copy(ui, terminal),
                K::A if modifiers.command => terminal.select_all(),
                K::PageUp => terminal.scroll(self.page()),
                K::PageDown => terminal.scroll(-self.page()),
                K::ArrowUp => terminal.scroll(1),
                K::ArrowDown => terminal.scroll(-1),
                K::Home => terminal.scroll_to(usize::MAX >> 33),
                K::End => terminal.scroll_to(0),
                _ => {}
            },
            _ => {}
        }
    }

    fn page(&self) -> i32 {
        self.size.map_or(8, |s| s.rows).saturating_sub(1).max(1) as i32
    }

    /// Where the pointer is, when it is on the text and not for the program.
    pub fn pointing_at(&self, ui: &Ui, place: &Place, terminal: &Terminal) -> Option<(i32, usize)> {
        let pos = ui.input(|i| i.pointer.latest_pos()).filter(|p| place.inner.contains(*p))?;
        let free = place.resp.hovered() && !terminal.wants_mouse();
        let at = pos - place.inner.min;
        free.then_some(((at.y / place.cell.y) as i32, (at.x / place.cell.x) as usize))
    }

    /// Select with the mouse, or tell the program in the terminal about it when that wants to know. Shift
    /// always selects.
    pub fn mouse(&mut self, ui: &Ui, place: &Place, terminal: &Terminal) {
        let Place { inner, cell, size, resp, .. } = place;
        let (pos, m, scroll, wheel) = ui.input(|i| {
            let step = i.events.iter().map(|e| match e {
                Event::MouseWheel { unit, delta, .. } if *unit == egui::MouseWheelUnit::Point => delta.y / WHEEL_STEP,
                Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            });
            (i.pointer.latest_pos(), i.modifiers, i.smooth_scroll_delta().y, step.sum::<f32>())
        });
        let Some(pos) = pos else { return };
        let x = (pos.x - inner.left()).max(0.0) / cell.x;
        let row = ((pos.y - inner.top()).max(0.0) / cell.y) as usize;
        let spot = Spot {
            row: row.min(size.rows - 1),
            column: (x as usize).min(size.columns - 1),
            right: x.fract() > 0.5 || x as usize >= size.columns,
        };
        let theirs = terminal.wants_mouse() && !m.shift;
        if resp.hovered() && !m.command {
            self.wheel += if theirs { wheel } else { scroll / cell.y };
            let lines = self.wheel.trunc();
            self.wheel -= lines;
            if lines != 0.0 {
                terminal.wheel(lines as i32, spot, mods(m));
            }
        }
        for (button, name) in [
            (PointerButton::Primary, Button::Left),
            (PointerButton::Middle, Button::Middle),
            (PointerButton::Secondary, Button::Right),
        ] {
            let (pressed, released) = ui.input(|i| (i.pointer.button_pressed(button), i.pointer.button_released(button)));
            if pressed && resp.contains_pointer() && inner.expand2(vec2(12.0, 6.0)).contains(pos) {
                self.held = Some((button, theirs));
                if theirs {
                    terminal.mouse(name, Action::Press, spot, mods(m));
                } else if button == PointerButton::Primary && m.shift && terminal.selected().is_some() {
                    terminal.select_to(spot);
                } else if button == PointerButton::Primary {
                    terminal.select(Select::Letters, spot);
                }
            }
            if self.held.is_some_and(|h| h.0 == button) {
                if released {
                    if self.held.take().is_some_and(|h| h.1) {
                        terminal.mouse(name, Action::Release, spot, mods(m));
                    }
                } else if self.held == Some((button, true)) && self.spot != Some(spot) {
                    terminal.mouse(name, Action::Move, spot, mods(m));
                } else if self.held == Some((PointerButton::Primary, false)) && resp.dragged() {
                    // Past the edge, go on with what is out of sight.
                    let past = if pos.y < inner.top() { 1 } else { -i32::from(pos.y > inner.bottom()) };
                    if past != 0 {
                        terminal.scroll(past);
                        ui.ctx().request_repaint();
                    }
                    terminal.select_to(spot);
                }
            }
        }
        if self.held.is_none() && theirs && resp.hovered() && self.spot != Some(spot) {
            terminal.mouse(Button::None, Action::Move, spot, mods(m));
        }
        self.spot = Some(spot);
        if !theirs && resp.triple_clicked() {
            terminal.select(Select::Line, spot);
        } else if !theirs && resp.double_clicked() {
            terminal.select(Select::Word, spot);
        }
        if resp.hovered() && !theirs {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        self.menu(resp, terminal, theirs);
    }

    fn menu(&mut self, resp: &egui::Response, terminal: &Terminal, theirs: bool) {
        let menu = resp.context_menu_opened();
        if !menu && theirs {
            return;
        }
        let selected = resp.secondary_clicked() || menu;
        let selected = if selected { terminal.selected() } else { None };
        let mut back = false;
        resp.context_menu(|ui| {
            ui.set_width(180.0);
            let row = |label: &str, keys: &str| egui::Button::new(label.to_owned()).shortcut_text(keys.to_owned()).min_size(vec2(180.0, 28.0));
            if ui.add_enabled(selected.is_some(), row("Copy", "Ctrl+C")).clicked() {
                copy(ui, terminal);
                back = true;
            }
            if ui.add_enabled(terminal.ended().is_none(), row("Paste", "Ctrl+V")).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                back = true;
            }
            if ui.add(row("Select all", "")).clicked() {
                terminal.select_all();
                back = true;
            }
        });
        self.focus |= back;
    }

    /// Draw `screen`, which is from `terminal`, and its scroll bar.
    pub fn draw(&self, ui: &Ui, p: &Palette, place: &Place, terminal: &Terminal, screen: &Screen) {
        let Place { area, inner, size, resp, .. } = place;
        let (focused, since) = (self.focused, self.blink_from.map_or(Duration::ZERO, |b| b.elapsed()));
        let on = !focused || (since.as_millis() / BLINK.as_millis()).is_multiple_of(2);
        if focused && terminal.ended().is_none() {
            let left = since.as_millis() % BLINK.as_millis();
            ui.ctx().request_repaint_after(BLINK - Duration::from_millis(left as u64));
        }
        // On whole pixels, or lines and letters are blurred.
        let scale = ui.pixels_per_point();
        let min = pos2((inner.left() * scale).round() / scale, (inner.top() * scale).round() / scale);
        cells::draw(
            &ui.painter().with_clip_rect(area.intersect(ui.clip_rect())),
            p,
            min,
            screen,
            on.then_some(focused),
        );
        if screen.history == 0 || terminal.full_screen() {
            return;
        }
        // The scroll bar.
        let track = Rect::from_min_max(pos2(area.right() - 12.0, area.top() + 2.0), area.max - vec2(2.0, 2.0));
        let bar = ui.interact(track, resp.id.with("bar"), Sense::click_and_drag());
        let all = (screen.history + size.rows) as f32;
        let height = (track.height() * size.rows as f32 / all).max(20.0).min(track.height());
        let free = track.height() - height;
        let top = free * (1.0 - screen.back as f32 / screen.history as f32);
        if let Some(pos) = bar.interact_pointer_pos().filter(|_| free > 0.0) {
            let share = ((pos.y - track.top() - height / 2.0) / free).clamp(0.0, 1.0);
            terminal.scroll_to(((1.0 - share) * screen.history as f32).round() as usize);
            ui.ctx().request_repaint();
        }
        if resp.hovered() || bar.hovered() || bar.dragged() || screen.back > 0 {
            let thumb = Rect::from_min_size(pos2(track.left() + 3.0, track.top() + top), vec2(6.0, height));
            let color = if bar.hovered() || bar.dragged() {
                p.muted
            } else {
                p.faint.gamma_multiply(0.6)
            };
            ui.painter().rect_filled(thumb, 3.0, color);
        }
    }
}

/// A button went down on the terminal itself.
fn pressed_in(ui: &Ui, id: egui::Id) -> bool {
    ui.ctx().read_response(id).is_some_and(|r| r.is_pointer_button_down_on())
}

/// The row above a terminal, for tabs and buttons.
pub fn head(ui: &mut Ui, p: &Palette, id: &str) -> Ui {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line_soft));
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut bar = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect.shrink2(vec2(8.0, 0.0))).layout(layout));
    bar.spacing_mut().item_spacing.x = 2.0;
    bar
}

pub struct Tab<'a> {
    pub name: &'a str,
    /// In front of the name.
    pub mark: Option<Part>,
    pub tip: &'a str,
}

/// What was clicked in the tabs.
pub enum Clicked {
    Show(usize),
    Close(usize),
}

/// Draw the tabs in a head, at most `room` wide. `reveal` scrolls to the active one.
pub fn tabs(bar: &mut Ui, p: &Palette, radius: u8, room: f32, active: usize, reveal: bool, all: Vec<Tab>) -> Option<Clicked> {
    let mut clicked = None;
    egui::ScrollArea::horizontal()
        .id_salt("tabs")
        .max_width(room.max(0.0))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(bar, |ui| {
            for (i, tab) in all.into_iter().enumerate() {
                let on = i == active;
                let color = if on { p.text } else { p.muted };
                let style = ChipStyle {
                    height: 24.0,
                    pad: 8.0,
                    gap: 5.0,
                    radius,
                    fill: on.then_some(p.plate()),
                    stroke: None,
                    hover: p.hover,
                };
                let mut parts: Vec<Part> = tab.mark.into_iter().collect();
                parts.push(Part::Text(tab.name.to_owned(), icons::ui_font(12.0), color));
                let mut chip = icons::chip(ui, p, &style, tab.name, parts);
                if !tab.tip.is_empty() {
                    chip = chip.on_hover_text(tab.tip);
                }
                if chip.clicked() {
                    clicked = Some(Clicked::Show(i));
                }
                if on && reveal {
                    chip.scroll_to_me(None);
                }
                let label = format!("Close {}", tab.name);
                if chip.middle_clicked() || icons::icon_button(ui, p, radius, 20.0, Icon::X, &label, Tone::Normal).clicked() {
                    clicked = Some(Clicked::Close(i));
                }
                ui.add_space(4.0);
            }
        });
    clicked
}

/// The tab that Alt+Left and Alt+Right go to, when there are several.
pub fn step(key: egui::Key, m: Modifiers, active: usize, count: usize) -> Option<usize> {
    let by = match key {
        egui::Key::ArrowLeft => count.checked_sub(1)?,
        egui::Key::ArrowRight => 1,
        _ => return None,
    };
    (count > 1 && m.alt && !m.command && !m.shift).then(|| (active + by) % count)
}

/// `name`, or with a number when there is one already.
pub fn free_name(name: &str, taken: &[&str]) -> String {
    let numbered = (2..).map(|n| format!("{name} ({n})"));
    let mut all = std::iter::once(name.to_owned()).chain(numbered);
    all.find(|n| !taken.contains(&n.as_str())).unwrap_or_default()
}

/// Typed text and the clipboard keys.
pub fn write(ui: &Ui, terminal: &Terminal, event: Event, held: Modifiers) {
    let ctrl = Mods { ctrl: true, ..Mods::default() };
    match event {
        Event::Text(text) if !text.chars().any(char::is_control) => terminal.text(&text),
        Event::Ime(egui::ImeEvent::Commit(text)) => terminal.text(&text),
        Event::Paste(text) => terminal.paste(&text),
        Event::Copy if terminal.selected().is_some() => copy(ui, terminal),
        // Without a selection, Ctrl+C stops what runs.
        Event::Copy => terminal.key(Key::Char('c'), ctrl),
        // Shift+Delete also arrives as this.
        Event::Cut if held.shift && !held.ctrl => terminal.key(Key::Delete, mods(held)),
        Event::Cut => terminal.key(Key::Char('x'), ctrl),
        _ => {}
    }
}

/// Copy what is selected, and let go of it, so that the next Ctrl+C stops what runs.
fn copy(ui: &Ui, terminal: &Terminal) {
    if let Some(text) = terminal.selected() {
        ui.ctx().copy_text(text);
        terminal.unselect();
    }
}

fn mods(m: Modifiers) -> Mods {
    Mods {
        shift: m.shift,
        alt: m.alt,
        ctrl: m.ctrl || m.command,
    }
}

fn to_key(key: egui::Key) -> Option<Key> {
    use egui::Key as K;
    const F: [K; 12] = [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F11, K::F12];
    Some(match key {
        K::Enter => Key::Enter,
        K::Tab => Key::Tab,
        K::Backspace => Key::Backspace,
        K::Escape => Key::Escape,
        K::ArrowUp => Key::Up,
        K::ArrowDown => Key::Down,
        K::ArrowLeft => Key::Left,
        K::ArrowRight => Key::Right,
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::Insert => Key::Insert,
        K::Delete => Key::Delete,
        K::Space => Key::Char(' '),
        K::Minus => Key::Char('-'),
        key => match F.iter().position(|f| *f == key) {
            Some(i) => Key::F(i as u8 + 1),
            None => {
                let mut sign = key.symbol_or_name().chars();
                let c = sign.next().filter(|c| c.is_ascii() && sign.next().is_none())?;
                Key::Char(c.to_ascii_lowercase())
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_get_different_names() {
        assert_eq!(free_name("PowerShell", &[]), "PowerShell");
        assert_eq!(free_name("PowerShell", &["PowerShell", "PowerShell (3)"]), "PowerShell (2)");
    }

    #[test]
    fn keys_of_the_keyboard_become_keys_of_the_terminal() {
        assert_eq!(to_key(egui::Key::C), Some(Key::Char('c')));
        assert_eq!(to_key(egui::Key::F12), Some(Key::F(12)));
        assert_eq!(to_key(egui::Key::Period), Some(Key::Char('.')));
        assert_eq!(to_key(egui::Key::ShiftLeft), None);
    }
}
