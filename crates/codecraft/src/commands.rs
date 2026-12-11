//! Everything the app can do by name, with its keys: one list for the shortcuts, menus, tooltips and
//! Find anything.

use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers};

use crate::layout::Layout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    FindAnything,
    Save,
    SaveAll,
    CloseTab,
    OpenFolder,
    OpenFile,
    CloseFolder,
    NewProject,
    Clone,
    NewWindow,
    Find,
    Replace,
    FindNext,
    FindPrevious,
    FindInFiles,
    Definition,
    Usages,
    Complete,
    Snippets,
    SnippetsFolder,
    ImportTheme,
    Fixes,
    Format,
    Rename,
    NextProblem,
    PreviousProblem,
    RestartServers,
    ReloadPacks,
    Back,
    Forward,
    Split,
    Layout(Layout),
    SwitchSide,
    Project,
    Outline,
    HideTools,
    ResetTools,
    Results,
    /// The window. `Start` is what runs something.
    Run,
    Start,
    StartFile,
    Rerun,
    Stop,
    EditSetups,
    Terminal,
    NewTerminal,
    Problems,
    Git,
    /// The Git window, ready for a message.
    Commit,
    Push,
    Pull,
    Fetch,
    Branches,
    /// Show the file next to the last commit.
    Compare,
    NextChange,
    PreviousChange,
    UndoChanges,
    History,
    /// The Debug window.
    Debug,
    StartDebug,
    DebugFile,
    Resume,
    Hold,
    StepOver,
    /// F7, but only while a program is paused.
    StepInto,
    StepOut,
    ShowPaused,
    Breakpoint,
    Appearance,
    EditorPage,
    Explain,
    Parameters,
    Languages,
    CheckUpdates,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Edit(Edit),
}

/// What the editor does itself, in between typed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Undo,
    Redo,
    SelectAll,
    Duplicate,
    DeleteLine,
    Comment,
    NextOccurrence,
    DropOccurrence,
    AllOccurrences,
    CaretAbove,
    CaretBelow,
    Bracket,
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
}

type Keys = (Modifiers, Key);

pub struct Entry {
    pub command: Command,
    pub title: &'static str,
    /// The first is the one to show.
    keys: &'static [Keys],
}

const NONE: Modifiers = Modifiers::NONE;
const ALT: Modifiers = Modifiers::ALT;
const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = CTRL.plus(SHIFT);
const CTRL_ALT: Modifiers = CTRL.plus(ALT);
const CTRL_ALT_SHIFT: Modifiers = CTRL_ALT.plus(SHIFT);

const fn entry(command: Command, title: &'static str, keys: &'static [Keys]) -> Entry {
    Entry { command, title, keys }
}

/// The first ones are what Find anything suggests before anything is typed.
pub const ALL: &[Entry] = &[
    entry(Command::Save, "Save", &[(CTRL, Key::S)]),
    entry(Command::SaveAll, "Save all", &[(CTRL_SHIFT, Key::S)]),
    entry(Command::Commit, "Commit…", &[(CTRL, Key::K)]),
    entry(Command::Find, "Find in file", &[(CTRL, Key::F)]),
    entry(Command::Replace, "Replace in file", &[(CTRL, Key::R), (CTRL, Key::H)]),
    entry(Command::FindInFiles, "Find in files", &[(CTRL_SHIFT, Key::F)]),
    entry(Command::Definition, "Go to definition", &[(CTRL, Key::B)]),
    entry(Command::Usages, "Find usages", &[(ALT, Key::F7)]),
    entry(Command::Complete, "Complete code", &[(CTRL, Key::Space)]),
    entry(Command::Snippets, "Insert snippet", &[(CTRL, Key::J)]),
    entry(Command::SnippetsFolder, "Open the folder of your snippets", &[]),
    entry(Command::Fixes, "Quick fixes", &[(ALT, Key::Enter)]),
    entry(Command::Format, "Format code", &[(CTRL_ALT, Key::L)]),
    entry(Command::Rename, "Rename", &[(SHIFT, Key::F6)]),
    entry(Command::Start, "Run what is picked in the toolbar", &[(SHIFT, Key::F10)]),
    entry(Command::Split, "Split the editor, or go back to one view", &[(CTRL, Key::Backslash)]),
    entry(Command::OpenFolder, "Open folder…", &[(CTRL_SHIFT, Key::O)]),
    entry(Command::OpenFile, "Open file…", &[(CTRL, Key::O)]),
    entry(Command::Appearance, "Appearance: themes, text colours, code font and corners", &[]),
    entry(Command::ImportTheme, "Import a VS Code theme…", &[]),
    entry(Command::Languages, "Languages: install or remove error checking", &[]),
    entry(Command::FindAnything, "Find anything", &[(CTRL_SHIFT, Key::A)]),
    entry(Command::Explain, "Show documentation", &[(CTRL, Key::Q)]),
    entry(Command::Parameters, "Show parameters", &[(CTRL, Key::P)]),
    entry(Command::Back, "Go back", &[(CTRL_ALT, Key::ArrowLeft)]),
    entry(Command::Forward, "Go forward", &[(CTRL_ALT, Key::ArrowRight)]),
    entry(Command::FindNext, "Next match in file", &[(NONE, Key::F3)]),
    entry(Command::FindPrevious, "Previous match in file", &[(SHIFT, Key::F3)]),
    entry(Command::NextProblem, "Next problem in file", &[(NONE, Key::F2)]),
    entry(Command::PreviousProblem, "Previous problem in file", &[(SHIFT, Key::F2)]),
    entry(Command::RestartServers, "Restart language support, and ask again what to install", &[]),
    entry(Command::ReloadPacks, "Reload language packs", &[]),
    entry(Command::CheckUpdates, "Check for updates", &[]),
    entry(Command::EditorPage, "Editor settings: indent lines, formatting when saving", &[]),
    entry(Command::NewProject, "New project…", &[]),
    entry(Command::Clone, "Clone repository…", &[]),
    entry(Command::CloseFolder, "Close folder", &[]),
    entry(Command::NewWindow, "New window", &[(CTRL_SHIFT, Key::N)]),
    entry(Command::History, "Local history", &[]),
    entry(Command::SwitchSide, "Switch to the next view", &[(NONE, Key::F6)]),
    entry(Command::CloseTab, "Close tab", &[(CTRL, Key::F4)]),
    entry(Command::Edit(Edit::Undo), "Undo", &[(CTRL, Key::Z)]),
    entry(Command::Edit(Edit::Redo), "Redo", &[(CTRL_SHIFT, Key::Z)]),
    entry(Command::Edit(Edit::SelectAll), "Select all", &[(CTRL, Key::A)]),
    entry(Command::Edit(Edit::Duplicate), "Duplicate line or selection", &[(CTRL, Key::D)]),
    entry(Command::Edit(Edit::DeleteLine), "Delete line", &[(CTRL, Key::Y)]),
    entry(Command::Edit(Edit::Comment), "Comment or uncomment lines", &[(CTRL, Key::Slash)]),
    entry(Command::Edit(Edit::NextOccurrence), "Select the next occurrence as well", &[(ALT, Key::J)]),
    entry(
        Command::Edit(Edit::DropOccurrence),
        "Let go of the last occurrence",
        &[(ALT.plus(SHIFT), Key::J)],
    ),
    entry(Command::Edit(Edit::AllOccurrences), "Select all occurrences", &[(CTRL_ALT_SHIFT, Key::J)]),
    entry(Command::Edit(Edit::CaretAbove), "Add a caret above", &[(CTRL_ALT, Key::ArrowUp)]),
    entry(Command::Edit(Edit::CaretBelow), "Add a caret below", &[(CTRL_ALT, Key::ArrowDown)]),
    entry(Command::Edit(Edit::Bracket), "Go to the matching bracket", &[(CTRL_SHIFT, Key::M)]),
    entry(Command::Edit(Edit::Fold), "Fold", &[(CTRL, Key::Minus)]),
    entry(Command::Edit(Edit::Unfold), "Unfold", &[(CTRL, Key::Equals), (CTRL, Key::Plus)]),
    entry(Command::Edit(Edit::FoldAll), "Fold all", &[(CTRL_SHIFT, Key::Minus)]),
    entry(
        Command::Edit(Edit::UnfoldAll),
        "Unfold all",
        &[(CTRL_SHIFT, Key::Equals), (CTRL_SHIFT, Key::Plus)],
    ),
    entry(Command::Layout(Layout::Top), "Split in three: left, right and top", &[]),
    entry(Command::Layout(Layout::Bottom), "Split in three: left, right and bottom", &[]),
    entry(Command::Layout(Layout::Four), "Split in four: one view in each corner", &[]),
    entry(Command::Project, "Show or hide the project tree", &[(ALT, Key::Num1)]),
    entry(Command::Outline, "Show or hide the outline", &[(ALT, Key::Num7)]),
    entry(Command::HideTools, "Hide all tool windows, or bring them back", &[(CTRL_SHIFT, Key::F12)]),
    entry(Command::ResetTools, "Restore the default places of the tool windows", &[]),
    entry(Command::Results, "Find window", &[]),
    entry(Command::Run, "Run window", &[(ALT, Key::Num4)]),
    entry(Command::StartFile, "Run the current file", &[(CTRL_SHIFT, Key::F10)]),
    entry(Command::StartDebug, "Debug what is picked in the toolbar", &[(SHIFT, Key::F9)]),
    entry(Command::DebugFile, "Debug the current file", &[(CTRL_SHIFT, Key::F9)]),
    entry(Command::Debug, "Debug window", &[(ALT, Key::Num5)]),
    entry(Command::Resume, "Resume the paused program", &[(NONE, Key::F9)]),
    entry(Command::Hold, "Pause the program that is being debugged", &[]),
    entry(Command::StepOver, "Step over", &[(NONE, Key::F8)]),
    entry(Command::StepInto, "Step into", &[]),
    entry(Command::StepOut, "Step out", &[(SHIFT, Key::F8)]),
    entry(Command::ShowPaused, "Go to the paused line", &[(ALT, Key::F10)]),
    entry(Command::Breakpoint, "Set or remove a breakpoint", &[(CTRL, Key::F8)]),
    entry(Command::Rerun, "Run again", &[(CTRL, Key::F5)]),
    entry(Command::Stop, "Stop what runs", &[(CTRL, Key::F2)]),
    entry(Command::EditSetups, "Edit run setups…", &[]),
    entry(Command::Terminal, "Terminal window", &[(ALT, Key::F12)]),
    entry(Command::NewTerminal, "New terminal", &[]),
    entry(Command::Problems, "Problems window", &[]),
    entry(Command::Git, "Git window", &[(ALT, Key::Num9), (ALT, Key::Num0)]),
    entry(Command::Push, "Push", &[(CTRL_SHIFT, Key::K)]),
    entry(Command::Pull, "Pull", &[(CTRL, Key::T)]),
    entry(Command::Fetch, "Fetch", &[]),
    entry(Command::Branches, "Branches…", &[(CTRL_SHIFT, Key::Backtick)]),
    entry(Command::Compare, "Compare with the last commit, or go back to just the file", &[]),
    entry(Command::NextChange, "Next change in file", &[(NONE, Key::F7), (CTRL_ALT_SHIFT, Key::ArrowDown)]),
    entry(
        Command::PreviousChange,
        "Previous change in file",
        &[(SHIFT, Key::F7), (CTRL_ALT_SHIFT, Key::ArrowUp)],
    ),
    entry(Command::UndoChanges, "Undo the changes in this file…", &[(CTRL_ALT, Key::Z)]),
    entry(Command::ZoomIn, "Zoom in", &[(CTRL_ALT, Key::Equals), (CTRL_ALT, Key::Plus)]),
    entry(Command::ZoomOut, "Zoom out", &[(CTRL_ALT, Key::Minus)]),
    entry(Command::ZoomReset, "Zoom back to normal", &[(CTRL_ALT, Key::Num0)]),
];

/// How many of `ALL` to suggest.
pub const SUGGESTED: usize = 18;

impl Entry {
    /// Its keys as text, or nothing when it has none.
    pub fn keys(&self) -> String {
        let Some((m, key)) = self.keys.first() else { return String::new() };
        let held = [(m.command, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")];
        let held: String = held.into_iter().filter(|h| h.0).map(|h| h.1).collect();
        let key = match key {
            Key::Minus => "-",
            Key::Equals => "=",
            Key::Slash => "/",
            Key::Backtick => "`",
            Key::Backslash => "\\",
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            key => key.name(),
        };
        held + key
    }
}

/// `label` with the keys of `command`, for a tooltip.
pub fn tip(label: &str, command: Command) -> String {
    match keys(command) {
        keys if keys.is_empty() => label.to_owned(),
        keys => format!("{label} ({keys})"),
    }
}

pub fn keys(command: Command) -> String {
    ALL.iter().find(|e| e.command == command).map(Entry::keys).unwrap_or_default()
}

/// The command on a key.
pub fn on_key(key: Key, m: Modifiers) -> Option<Command> {
    let is = |(want, k): &Keys| {
        // Some keyboards need Shift to get at these two.
        let m = if matches!(k, Key::Slash | Key::Backslash) {
            Modifiers { shift: want.shift, ..m }
        } else {
            m
        };
        *k == key && m.matches_exact(*want)
    };
    ALL.iter().find(|e| e.keys.iter().any(is)).map(|e| e.command)
}

/// Notices Shift pressed twice in a row with nothing in between.
#[derive(Default)]
pub struct DoubleShift {
    /// How often it went down or up so far, and when it last did.
    steps: u8,
    at: Option<Instant>,
}

impl DoubleShift {
    const PAUSE: Duration = Duration::from_millis(350);

    /// Returns true when Shift is let go of for the second time.
    pub fn saw(&mut self, event: &Event, now: Instant) -> bool {
        match event {
            Event::ModifiersChanged(m) => {
                let down = m.matches_exact(SHIFT);
                let quick = self.at.is_some_and(|at| now.duration_since(at) < Self::PAUSE);
                let next = match (down, m.is_none()) {
                    (true, _) if self.steps == 2 && quick => 3,
                    (true, _) => 1,
                    (_, true) if self.steps % 2 == 1 && quick => self.steps + 1,
                    _ => 0,
                };
                self.at = Some(now);
                self.steps = next % 4;
                return next == 4;
            }
            Event::Key {
                key: Key::ShiftLeft | Key::ShiftRight,
                ..
            }
            | Event::PointerMoved(_)
            | Event::MouseMoved(_)
            | Event::PointerGone => {}
            // Any other key or button, the wheel, or leaving the window.
            _ => self.steps = 0,
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_commands_share_a_key() {
        let all: Vec<&Keys> = ALL.iter().flat_map(|e| e.keys).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a), "{a:?}");
        }
    }

    #[test]
    fn keys_match_exactly() {
        let ctrl = Modifiers { ctrl: true, ..CTRL };
        assert_eq!(on_key(Key::S, ctrl), Some(Command::Save));
        assert_eq!(on_key(Key::S, ctrl | SHIFT), Some(Command::SaveAll));
        assert_eq!(on_key(Key::S, ctrl | ALT), None);
        assert_eq!(on_key(Key::S, NONE), None);
        // Ctrl+Shift+7 on many keyboards. Ctrl+Alt is AltGr, which types.
        assert_eq!(on_key(Key::Slash, ctrl | SHIFT), Some(Command::Edit(Edit::Comment)));
        assert_eq!(on_key(Key::Backslash, ctrl | ALT), None);
        assert_eq!(keys(Command::Edit(Edit::UnfoldAll)), "Ctrl+Shift+=");
        assert_eq!(tip("Outline", Command::Outline), "Outline (Alt+7)");
        assert_eq!(tip("Fetch", Command::Fetch), "Fetch");
    }

    #[test]
    fn double_shift_needs_two_quick_presses_and_nothing_else() {
        let held = Event::ModifiersChanged;
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: SHIFT,
        };
        // How often it fires when `ms` pass before each event.
        let count = |ms: u64, events: &[Event]| {
            let (mut shift, mut now) = (DoubleShift::default(), Instant::now());
            let fires = events.iter().filter(|e| {
                now += Duration::from_millis(ms);
                shift.saw(e, now)
            });
            fires.count()
        };
        let twice = [held(SHIFT), key(Key::ShiftLeft), held(NONE), held(SHIFT), held(NONE)];
        assert_eq!(count(80, &twice), 1);
        assert_eq!(count(400, &twice), 0);
        assert_eq!(count(80, &twice[..4]), 0);
        assert_eq!(count(80, &[twice.clone(), twice.clone()].concat()), 2);
        assert_eq!(count(80, &[held(SHIFT), key(Key::A), held(NONE), held(SHIFT), held(NONE)]), 0);
        assert_eq!(count(80, &[held(SHIFT), held(NONE), Event::Text("a".into()), held(SHIFT), held(NONE)]), 0);
        assert_eq!(count(80, &[held(SHIFT), held(SHIFT | CTRL), held(SHIFT), held(NONE)]), 0);
        assert_eq!(count(80, &[held(SHIFT), held(NONE), held(CTRL), held(NONE), held(SHIFT), held(NONE)]), 0);
    }
}
