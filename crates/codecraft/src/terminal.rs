//! The Terminal window: shells in tabs, and what the keyboard and mouse do in them.
//!
//! With the keyboard in a terminal, nearly every key goes to the shell. `Terminals::leaves` says which
//! commands stay with the app, and `press` has the few keys that are for the window itself.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_terminal::{Action, Button, Ended, Key, Mods, Select, Size, Spot, Terminal};
use codecraft_theme::Palette;
use egui::{Event, Modifiers, PointerButton, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::cells;
use crate::commands::Command;
use crate::icons::{self, ChipStyle, Icon, Part, Tone};
use crate::shells::{self, Shell};

const HEAD_H: f32 = 32.0;
const BLINK: Duration = Duration::from_millis(530);
/// How far one step of the wheel goes, for programs that count steps.
const WHEEL_STEP: f32 = 40.0;

enum State {
    Starting(mpsc::Receiver<Result<Terminal, String>>),
    Running(Terminal),
    Failed(String),
}

struct Tab {
    name: String,
    state: State,
}

/// Where new terminals start.
pub struct Scope<'a> {
    /// The project folder, or an empty path.
    pub root: &'a Path,
    /// Only then may the Python environment of the project be used.
    pub trusted: bool,
    /// The Python that the language server uses.
    pub python: Option<PathBuf>,
    /// A dialog has the keyboard.
    pub blocked: bool,
}

#[derive(Default)]
pub struct Terminals {
    tabs: Vec<Tab>,
    active: usize,
    shells: Vec<Shell>,
    /// The user asked for the window, so a shell may start in it.
    wanted: bool,
    /// Take the keyboard on the next frame.
    focus: bool,
    /// The keyboard was here on the last frame.
    pub focused: bool,
    /// It was, and nothing else took it since.
    pub had_focus: bool,
    size: Option<Size>,
    /// The button that went down in the terminal. The program in it gets to know when it has the mouse.
    held: Option<(PointerButton, bool)>,
    /// Where the mouse was last, for programs that follow it.
    spot: Option<Spot>,
    /// What the wheel turned without making up a whole line.
    wheel: f32,
    blink_from: Option<Instant>,
}

impl Terminals {
    /// The window is opened by the user, or for a trusted folder: with the first shell in it.
    pub fn open(&mut self, focus: bool) {
        self.wanted = true;
        self.focus |= focus;
    }

    /// The window isn't on screen.
    pub fn hide(&mut self) {
        self.focus = false;
        self.focused = false;
        self.had_focus = false;
        self.held = None;
    }

    /// Whether a command still works while the keyboard is here. Its keys go to the shell otherwise.
    pub fn leaves(command: Command) -> bool {
        matches!(
            command,
            Command::Terminal
                | Command::CloseTab
                | Command::Outline
                | Command::HideTools
                | Command::SaveAll
                | Command::FindInFiles
                | Command::OpenFolder
                | Command::NewWindow
                | Command::Back
                | Command::Forward
                | Command::ZoomIn
                | Command::ZoomOut
                | Command::ZoomReset
        )
    }

    /// Take shells that have started, and close those that ended. Returns true when the last one did.
    pub fn tick(&mut self, ctx: &egui::Context) -> bool {
        for tab in &mut self.tabs {
            let state = match &mut tab.state {
                State::Starting(rx) => match rx.try_recv() {
                    Ok(Ok(terminal)) => State::Running(terminal),
                    Ok(Err(why)) => State::Failed(format!("{} couldn't start: {why}", tab.name)),
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => State::Failed(format!("{} couldn't start.", tab.name)),
                },
                State::Running(terminal) => match terminal.ended() {
                    Some(Ended::Failed(code)) => State::Failed(format!("{} stopped right away, with code {code}.", tab.name)),
                    _ => continue,
                },
                State::Failed(_) => continue,
            };
            tab.state = state;
            ctx.request_repaint();
        }
        let ended = |t: &Tab| matches!(&t.state, State::Running(t) if t.ended().is_some());
        let mut closed = false;
        while let Some(i) = self.tabs.iter().position(ended) {
            closed = self.close(i);
        }
        closed
    }

    /// Close a tab and end what runs in it. Returns true when it was the last one.
    fn close(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active > index || self.active == self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
        if self.tabs.is_empty() {
            self.wanted = false;
        }
        self.tabs.is_empty()
    }

    pub fn close_active(&mut self) -> bool {
        self.close(self.active)
    }

    pub fn add(&mut self, which: usize, scope: &Scope, ctx: &egui::Context) {
        let shells = self.shells();
        let Some(shell) = shells.get(which).cloned() else { return };
        let names: Vec<&str> = self.tabs.iter().map(|t| t.name.as_str()).collect();
        let name = free_name(shell.name, &names);
        let (tx, rx) = mpsc::channel();
        let size = self.size.unwrap_or(Size { columns: 100, rows: 8 });
        let (root, trusted, python, ctx) = (scope.root.to_path_buf(), scope.trusted, scope.python.clone(), ctx.clone());
        // Poetry takes a moment to say where its environment is.
        std::thread::spawn(move || {
            let home = || std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
            let project = !root.as_os_str().is_empty();
            let folder = if project { root } else { home().unwrap_or_default() };
            let environment = (project && trusted)
                .then(|| crate::setup::environment_to_use(&folder, python.as_deref()))
                .flatten();
            let wake = ctx.clone();
            let launch = shell.launch(&folder, environment.as_deref());
            let _ = tx.send(Terminal::start(&launch, size, move || wake.request_repaint()));
            ctx.request_repaint();
        });
        self.tabs.push(Tab {
            name,
            state: State::Starting(rx),
        });
        self.active = self.tabs.len() - 1;
        self.focus = true;
    }

    fn shells(&mut self) -> &[Shell] {
        if self.shells.is_empty() {
            self.shells = shells::all();
        }
        &self.shells
    }

    fn step(&mut self, by: usize) {
        self.active = (self.active + by) % self.tabs.len().max(1);
    }

    /// Draw the window in the rest of `ui`. Returns true when its last terminal was closed.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope) -> bool {
        if self.tabs.is_empty() && self.wanted {
            let focus = self.focus;
            self.add(0, scope, ui.ctx());
            // Not when it is only there from last time.
            self.focus = focus;
        }
        if self.head(ui, p, radius, scope) {
            return true;
        }
        let area = ui.available_rect_before_wrap();
        let id = egui::Id::unique("terminal");
        let resp = ui.interact(area, id, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, "Terminal"));
        self.keyboard_focus(ui, id, scope.blocked);
        if self.focused {
            self.keys(ui, scope);
        }
        let inner = Rect::from_min_max(area.min + vec2(12.0, 6.0), area.max - vec2(14.0, 4.0));
        let cell = cells::cell(ui.painter());
        let size = Size {
            columns: ((inner.width() / cell.x) as usize).clamp(2, 1000),
            rows: ((inner.height() / cell.y) as usize).clamp(1, 1000),
        };
        self.size = Some(size);
        match self.tabs.get_mut(self.active).map(|t| &mut t.state) {
            Some(State::Running(terminal)) => {
                terminal.resize(size);
                self.mouse(ui, &resp, inner, cell, size);
                self.draw(ui, p, area, inner, size, &resp);
            }
            Some(State::Starting(_)) => crate::empty_state(ui, p, "Starting…"),
            Some(State::Failed(why)) => crate::empty_state(ui, p, why),
            None => {
                crate::empty_state(ui, p, "You haven't said that you trust this folder, so no terminal starts by itself.");
                if ui
                    .horizontal(|ui| {
                        ui.add_space(14.0);
                        crate::appearance::button(ui, p, "Open a terminal").clicked()
                    })
                    .inner
                {
                    self.open(true);
                }
            }
        }
        false
    }

    /// The tabs, with buttons to add one.
    fn head(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope) -> bool {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line_soft));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("terminal-head")
                .max_rect(rect.shrink2(vec2(8.0, 0.0)))
                .layout(layout),
        );
        bar.spacing_mut().item_spacing.x = 2.0;
        let (mut show, mut close, mut add) = (None, None, None);
        let names: Vec<&'static str> = self.shells().iter().map(|s| s.name).collect();
        // Room for the buttons after the tabs.
        let room = (bar.available_width() - 56.0).max(0.0);
        egui::ScrollArea::horizontal()
            .id_salt("terminal-tabs")
            .max_width(room)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut bar, |ui| {
                for (i, tab) in self.tabs.iter().enumerate() {
                    let on = i == self.active;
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
                    let chip = icons::chip(ui, p, &style, &tab.name, vec![Part::Text(tab.name.clone(), icons::ui_font(12.0), color)]);
                    if chip.clicked() {
                        show = Some(i);
                    }
                    let label = format!("Close {}", tab.name);
                    if chip.middle_clicked() || icons::icon_button(ui, p, radius, 20.0, Icon::X, &label, Tone::Normal).clicked() {
                        close = Some(i);
                    }
                    ui.add_space(4.0);
                }
            });
        if icons::icon_button(&mut bar, p, radius, 24.0, Icon::Plus, "New terminal (Ctrl+Shift+T)", Tone::Normal).clicked() {
            add = Some(0);
        }
        let more = icons::icon_button(&mut bar, p, radius, 24.0, Icon::ChevD, "New terminal with another shell", Tone::Normal);
        egui::Popup::menu(&more).show(|ui| {
            ui.set_width(170.0);
            for (i, name) in names.iter().enumerate() {
                if ui.add(egui::Button::new(*name).min_size(vec2(170.0, 28.0))).clicked() {
                    add = Some(i);
                }
            }
        });
        if let Some(i) = show {
            self.active = i;
            self.focus = true;
        }
        if let Some(which) = add {
            self.add(which, scope, ui.ctx());
        }
        if let Some(i) = close {
            self.focus = true;
            return self.close(i);
        }
        false
    }

    /// Take the keyboard when asked to, and get it back after a dialog or another window had it.
    fn keyboard_focus(&mut self, ui: &Ui, id: egui::Id, blocked: bool) {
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
        let clicked = ui.input(|i| i.pointer.any_pressed()) && ui.ctx().is_pointer_over_egui() && self.pressed_in(ui, id);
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
            && let Some(terminal) = self.running()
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

    /// A button went down on the terminal itself.
    fn pressed_in(&self, ui: &Ui, id: egui::Id) -> bool {
        ui.ctx().read_response(id).is_some_and(|r| r.is_pointer_button_down_on())
    }

    fn running(&self) -> Option<&Terminal> {
        match &self.tabs.get(self.active)?.state {
            State::Running(terminal) => Some(terminal),
            _ => None,
        }
    }

    /// Send what is typed to the shell.
    fn keys(&mut self, ui: &Ui, scope: &Scope) {
        let (events, held) = ui.input(|i| (i.events.clone(), i.modifiers));
        for event in events {
            let typed = matches!(event, Event::Text(_) | Event::Paste(_) | Event::Key { pressed: true, .. });
            if typed {
                self.blink_from = Some(Instant::now());
            }
            match event {
                Event::Key {
                    key, pressed: true, modifiers, ..
                } => self.press(ui, key, modifiers, scope),
                event => {
                    if let Some(terminal) = self.running() {
                        write(ui, terminal, event, held);
                    }
                }
            }
        }
    }

    /// The keys for the window itself. All others go to the shell.
    fn press(&mut self, ui: &Ui, key: egui::Key, m: Modifiers, scope: &Scope) {
        use egui::Key as K;
        let ctrl_shift = m.command && m.shift && !m.alt;
        if ctrl_shift && key == K::T {
            return self.add(0, scope, ui.ctx());
        }
        if self.tabs.len() > 1 && m.alt && !m.command && !m.shift && matches!(key, K::ArrowLeft | K::ArrowRight) {
            let by = if key == K::ArrowRight { 1 } else { self.tabs.len() - 1 };
            return self.step(by);
        }
        let page = self.size.map_or(8, |s| s.rows).saturating_sub(1).max(1) as i32;
        let Some(terminal) = self.running() else { return };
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

    /// Select with the mouse, or tell the program in the terminal about it when that wants to know. Shift
    /// always selects.
    fn mouse(&mut self, ui: &Ui, resp: &egui::Response, inner: Rect, cell: Vec2, size: Size) {
        let Some(State::Running(terminal)) = self.tabs.get(self.active).map(|t| &t.state) else {
            return;
        };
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
        let menu = resp.context_menu_opened();
        if menu || !theirs {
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
                if ui.add(row("Paste", "Ctrl+V")).clicked() {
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
    }

    fn draw(&mut self, ui: &Ui, p: &Palette, area: Rect, inner: Rect, size: Size, resp: &egui::Response) {
        let (focused, since) = (self.focused, self.blink_from.map_or(Duration::ZERO, |b| b.elapsed()));
        let Some(terminal) = self.running() else { return };
        let screen = terminal.screen();
        let on = !focused || (since.as_millis() / BLINK.as_millis()).is_multiple_of(2);
        if focused {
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
            &screen,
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

/// `name`, or with a number when there is one already.
fn free_name(name: &str, taken: &[&str]) -> String {
    let numbered = (2..).map(|n| format!("{name} ({n})"));
    let mut all = std::iter::once(name.to_owned()).chain(numbered);
    all.find(|n| !taken.contains(&n.as_str())).unwrap_or_default()
}

/// Typed text and the clipboard keys.
fn write(ui: &Ui, terminal: &Terminal, event: Event, held: Modifiers) {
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
    fn terminals_get_different_names() {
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

    #[test]
    fn shell_keys_beat_the_editor_but_not_the_windows() {
        for command in [Command::Find, Command::Replace, Command::Save, Command::FindAnything, Command::Definition] {
            assert!(!Terminals::leaves(command), "{command:?}");
        }
        assert!(Terminals::leaves(Command::Terminal));
    }
}
