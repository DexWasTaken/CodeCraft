//! What runs in a shell: the programs it started, and whether it waits for a command.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// A shell that shows this with its prompt tells that it waits for a command. It is invisible, and other
/// terminals don't know it. `\x1b\\` or `\x07` has to follow.
pub const READY: &str = "\x1b]7717;ready";

/// Whether a shell is at its prompt. Its own commands, such as `Start-Sleep`, aren't programs, so they can't be
/// found in another way.
#[derive(Default)]
pub struct Prompt {
    /// It told at least once. Some shells never do.
    tells: AtomicBool,
    /// Enter was pressed since it told last.
    entered: AtomicBool,
}

impl Prompt {
    pub fn typed(&self, bytes: &[u8]) {
        // What is pasted as a whole only runs after Enter.
        if bytes.contains(&b'\r') && !bytes.starts_with(b"\x1b[200~") {
            self.entered.store(true, Ordering::SeqCst);
        }
    }

    pub fn shown(&self) {
        self.entered.store(false, Ordering::SeqCst);
        self.tells.store(true, Ordering::SeqCst);
    }

    pub fn is_busy(&self) -> bool {
        self.tells.load(Ordering::SeqCst) && self.entered.load(Ordering::SeqCst)
    }
}

/// Finds `READY` in what a shell shows, also when it comes in two pieces.
#[derive(Default)]
pub struct Finder(Vec<u8>);

impl Finder {
    pub fn finds(&mut self, bytes: &[u8]) -> bool {
        let ready = READY.as_bytes();
        self.0.extend_from_slice(bytes);
        let found = self.0.windows(ready.len()).any(|w| w == ready);
        let done = self.0.len().saturating_sub(ready.len() - 1);
        self.0.drain(..done);
        found
    }
}

/// The name of a program that runs in a shell and would end with it.
pub fn in_shell(shell: u32) -> Option<String> {
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(ProcessesToUpdate::All, false, ProcessRefreshKind::nothing());
    let mut shell = Pid::from_u32(shell);
    // Git's `bin\bash.exe` only starts the real one.
    if is_bash(system.process(shell)?)
        && let Some(real) = children(&system, shell).into_iter().find(|c| system.process(*c).is_some_and(is_bash))
    {
        shell = real;
    }
    let found = children(&system, shell);
    let exe = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&found), false, exe);
    let ends = |p: &&Process| !p.exe().is_some_and(has_windows);
    let program = found.into_iter().filter_map(|c| system.process(c)).find(ends)?;
    // Bash starts programs through a copy of itself.
    let inner = children(&system, program.pid()).into_iter().filter_map(|c| system.process(c)).next();
    let program = inner.filter(|_| is_bash(program)).unwrap_or(program);
    let name = program.name().to_string_lossy();
    Some(name.strip_suffix(".exe").or(name.strip_suffix(".EXE")).unwrap_or(&name).to_owned())
}

fn is_bash(program: &Process) -> bool {
    program.name().eq_ignore_ascii_case("bash.exe")
}

/// The programs that one started. Windows gives numbers out again, so older ones were started by another.
fn children(system: &System, parent: Pid) -> Vec<Pid> {
    let since = system.process(parent).map_or(0, Process::start_time);
    let all = system.processes().values();
    let own = all.filter(|p| p.parent() == Some(parent) && p.start_time() >= since && p.thread_kind().is_none());
    // Windows' own part of a console.
    own.filter(|p| !p.name().eq_ignore_ascii_case("conhost.exe")).map(Process::pid).collect()
}

/// Whether a program has windows of its own instead of a console. Those stay when the terminal closes.
fn has_windows(exe: &Path) -> bool {
    const WINDOWS: u16 = 2;
    subsystem(exe) == Some(WINDOWS)
}

/// What a Windows program says it is, from the start of its file.
fn subsystem(exe: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(exe).ok()?;
    let mut start = [0; 0x40];
    file.read_exact(&mut start).ok()?;
    if !start.starts_with(b"MZ") {
        return None;
    }
    let at = u32::from_le_bytes(start[0x3C..].try_into().ok()?);
    let mut kind = [0; 2];
    file.seek(SeekFrom::Start(u64::from(at) + 0x5C)).ok()?;
    file.read_exact(&mut kind).ok()?;
    Some(u16::from_le_bytes(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_found_in_two_pieces() {
        let mut finder = Finder::default();
        assert!(!finder.finds(b"text \x1b]77"));
        assert!(finder.finds(b"17;ready\x07PS> "));
        assert!(!finder.finds(b"more text"));
    }

    #[test]
    fn a_shell_is_busy_from_enter_to_its_next_prompt() {
        let prompt = Prompt::default();
        prompt.typed(b"\r");
        assert!(!prompt.is_busy(), "this shell may never tell");
        prompt.shown();
        prompt.typed(b"Start-Sleep 9");
        prompt.typed(b"\x1b[200~a\rb\x1b[201~");
        assert!(!prompt.is_busy());
        prompt.typed(b"\r");
        assert!(prompt.is_busy());
        prompt.shown();
        assert!(!prompt.is_busy());
    }

    #[test]
    #[cfg(windows)]
    fn programs_with_windows_are_told_from_those_in_a_console() {
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(has_windows(&system.join("explorer.exe")));
        assert!(!has_windows(&system.join("System32\\cmd.exe")));
        assert!(!has_windows(&system.join("win.ini")) && !has_windows(&system.join("none")));
    }
}
