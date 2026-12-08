//! The Terminal window: shells in tabs.
//!
//! With the keyboard in a terminal, nearly every key goes to the shell. `Terminals::leaves` says which
//! commands stay with the app, and `press` has the few keys that are for the window itself.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use codecraft_terminal::{Ended, Size, Terminal};
use codecraft_theme::Palette;
use egui::{Event, Modifiers, Ui, vec2};

use crate::commands::Command;
use crate::console::{self, Clicked, Console, Place};
use crate::icons::{self, Icon, Tone};
use crate::shells::{self, Shell};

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
    /// The tab to close once the user says so, and what runs in it.
    asking: Option<(String, String)>,
    pub console: Console,
}

impl Terminals {
    /// The window is opened by the user, or for a trusted folder: with the first shell in it.
    pub fn open(&mut self, focus: bool) {
        self.wanted = true;
        self.console.focus |= focus;
    }

    /// Whether a command still works while the keyboard is here. Its keys go to the shell otherwise.
    pub fn leaves(command: Command) -> bool {
        matches!(
            command,
            Command::Terminal
                | Command::CloseTab
                | Command::Project
                | Command::Outline
                | Command::Git
                | Command::HideTools
                | Command::Run
                | Command::Start
                | Command::StartFile
                | Command::Debug
                | Command::StartDebug
                | Command::DebugFile
                | Command::Rerun
                | Command::Stop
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
        // Its shell may have ended in the meantime.
        self.asking.take_if(|a| !self.tabs.iter().any(|t| t.name == a.0));
        closed
    }

    /// Close a tab, or ask first when something runs in it. Returns true when the last one closed.
    fn ask_close(&mut self, index: usize) -> bool {
        if let Some(Tab {
            name,
            state: State::Running(terminal),
        }) = self.tabs.get(index)
            && let Some(program) = terminal.running()
        {
            self.asking = Some((name.clone(), program));
            self.active = index;
            return false;
        }
        self.close(index)
    }

    /// What would end when everything closes.
    pub fn would_end(&self) -> impl Iterator<Item = String> {
        self.tabs.iter().filter_map(|t| match &t.state {
            State::Running(terminal) => Some(format!("{} in {}", terminal.running()?, t.name)),
            _ => None,
        })
    }

    /// The tab that is asked about, and what runs in it.
    pub fn asking(&self) -> Option<&(String, String)> {
        self.asking.as_ref()
    }

    /// The answer to that. Returns true when the last tab closed.
    pub fn answer(&mut self, close: bool) -> bool {
        let Some((name, _)) = self.asking.take() else { return false };
        self.console.focus = true;
        let at = self.tabs.iter().position(|t| t.name == name);
        at.filter(|_| close).is_some_and(|i| self.close(i))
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
        self.ask_close(self.active)
    }

    pub fn add(&mut self, which: usize, scope: &Scope, ctx: &egui::Context) {
        let shells = self.shells();
        let Some(shell) = shells.get(which).cloned() else { return };
        let names: Vec<&str> = self.tabs.iter().map(|t| t.name.as_str()).collect();
        let name = console::free_name(shell.name, &names);
        let (tx, rx) = mpsc::channel();
        let size = self.console.size.unwrap_or(Size { columns: 100, rows: 8 });
        let (root, trusted, python, ctx) = (scope.root.to_path_buf(), scope.trusted, scope.python.clone(), ctx.clone());
        // Poetry takes a moment to say where its environment is.
        codecraft_text::background::run(move || {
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
        self.console.focus = true;
    }

    fn shells(&mut self) -> &[Shell] {
        if self.shells.is_empty() {
            self.shells = shells::all();
        }
        &self.shells
    }

    /// Draw the window in the rest of `ui`. Returns true when its last terminal was closed.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, scope: &Scope) -> bool {
        if self.tabs.is_empty() && self.wanted {
            let focus = self.console.focus;
            self.add(0, scope, ui.ctx());
            // Not when it is only there from last time.
            self.console.focus = focus;
        }
        if self.head(ui, p, radius, scope) {
            return true;
        }
        let id = egui::Id::unique("terminal");
        let place = Place::new(ui, id, "Terminal");
        let running = match self.tabs.get(self.active).map(|t| &t.state) {
            Some(State::Running(terminal)) => Some(terminal),
            _ => None,
        };
        self.console.keyboard(ui, id, scope.blocked, running);
        if self.console.focused {
            self.keys(ui, scope);
        }
        self.console.size = Some(place.size);
        match self.tabs.get_mut(self.active).map(|t| &mut t.state) {
            Some(State::Running(terminal)) => {
                terminal.resize(place.size);
                self.console.mouse(ui, &place, terminal);
                self.console.draw(ui, p, &place, terminal, &terminal.screen());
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
        let mut bar = console::head(ui, p, "terminal-head");
        let mut add = None;
        let names: Vec<&'static str> = self.shells().iter().map(|s| s.name).collect();
        // Room for the buttons after the tabs.
        let room = bar.available_width() - 56.0;
        let tabs = self.tabs.iter().map(|t| console::Tab {
            name: &t.name,
            mark: None,
            tip: "",
        });
        let tabs = tabs.collect();
        let clicked = console::tabs(&mut bar, p, radius, room, self.active, false, tabs);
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
        if let Some(Clicked::Show(i)) = clicked {
            self.active = i;
            self.console.focus = true;
        }
        if let Some(which) = add {
            self.add(which, scope, ui.ctx());
        }
        if let Some(Clicked::Close(i)) = clicked {
            self.console.focus = true;
            return self.ask_close(i);
        }
        false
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
            self.console.typed(&event);
            match event {
                Event::Key {
                    key, pressed: true, modifiers, ..
                } => self.press(ui, key, modifiers, scope),
                event => {
                    if let Some(terminal) = self.running() {
                        console::write(ui, terminal, event, held);
                    }
                }
            }
        }
    }

    /// The keys for the window itself. All others go to the shell.
    fn press(&mut self, ui: &Ui, key: egui::Key, m: Modifiers, scope: &Scope) {
        if m.command && m.shift && !m.alt && key == egui::Key::T {
            return self.add(0, scope, ui.ctx());
        }
        if let Some(to) = console::step(key, m, self.active, self.tabs.len()) {
            self.active = to;
            return;
        }
        if let Some(terminal) = self.running() {
            self.console.press(ui, key, m, terminal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_keys_beat_the_editor_but_not_the_windows() {
        for command in [Command::Find, Command::Replace, Command::Save, Command::FindAnything, Command::Definition] {
            assert!(!Terminals::leaves(command), "{command:?}");
        }
        assert!(Terminals::leaves(Command::Terminal) && Terminals::leaves(Command::Stop));
    }

    #[test]
    #[cfg(windows)]
    fn only_a_busy_terminal_asks_before_it_closes() {
        use std::time::{Duration, Instant};
        let cmd = shells::all().into_iter().find(|s| s.name == "Command Prompt").unwrap();
        let launch = cmd.launch(&std::env::temp_dir(), None);
        let tab = |name: &str| Tab {
            name: name.to_owned(),
            state: State::Running(Terminal::start(&launch, Size { columns: 80, rows: 10 }, || ()).unwrap()),
        };
        let mut all = Terminals {
            tabs: vec![tab("busy"), tab("idle")],
            active: 0,
            ..Terminals::default()
        };
        let busy = all.running().unwrap();
        busy.text("ping -n 60 127.0.0.1\r");
        let start = Instant::now();
        while !busy.has("127.0.0.1:") {
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
        // The idle one isn't in the list for closing the window.
        let ends: Vec<String> = all.would_end().collect();
        assert!(ends.len() == 1 && ends[0].ends_with(" in busy"), "{ends:?}");
        all.active = 1;
        assert!(!all.close_active() && all.asking().is_none());
        assert_eq!(all.tabs.len(), 1);
        assert!(!all.close_active());
        assert_eq!(all.asking().unwrap().0, "busy");
        assert!(!all.answer(false) && all.asking().is_none());
        assert_eq!(all.tabs.len(), 1);
        all.close_active();
        assert!(all.answer(true) && all.tabs.is_empty());
    }
}
