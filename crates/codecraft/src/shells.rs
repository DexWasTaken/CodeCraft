//! The shells a terminal can run, and how they start with the Python environment of the project.

use std::path::{Path, PathBuf};

use codecraft_terminal::{Launch, READY};

use crate::setup::{self, on_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    PowerShell,
    Cmd,
    Other,
}

#[derive(Clone, Debug)]
pub struct Shell {
    pub name: &'static str,
    program: PathBuf,
    args: &'static [&'static str],
    kind: Kind,
}

/// Puts the name of the environment in front of the prompt and adds `deactivate`, as the environment's own
/// script would. Windows doesn't let that one run unless the user changed a setting.
const ACTIVATE: &str = "$global:CodeCraftPrompt = $function:prompt; \
    function global:prompt { \
        if ($env:VIRTUAL_ENV_PROMPT -and !$env:VIRTUAL_ENV_DISABLE_PROMPT) { \
            Write-Host -NoNewline -ForegroundColor Green ('(' + $env:VIRTUAL_ENV_PROMPT + ') ') \
        }; \
        & $global:CodeCraftPrompt \
    }; \
    function global:deactivate { \
        $at = $env:VIRTUAL_ENV + $env:CONDA_PREFIX; \
        $env:PATH = ($env:PATH -split ';' | Where-Object { !$_.StartsWith($at) }) -join ';'; \
        Remove-Item Env:VIRTUAL_ENV, Env:CONDA_PREFIX, Env:VIRTUAL_ENV_PROMPT -ErrorAction Ignore; \
        Remove-Item Function:deactivate \
    }";

/// Tells with every prompt that PowerShell waits for a command. The user's own prompt comes first, as it may
/// show how the last command ended. `Write-Host` also works where a company has locked PowerShell down.
const TELL: &str = "$global:CodeCraftTold = $function:prompt; \
    function global:prompt { \
        & $global:CodeCraftTold; \
        Write-Host -NoNewline ([string][char]27 + 'READY' + [char]7) \
    }";

/// The shells on this computer. The first one is the default.
pub fn all() -> Vec<Shell> {
    let shell = |name, program, args, kind| Shell { name, program, args, kind };
    if !cfg!(windows) {
        let program = std::env::var_os("SHELL").map_or_else(|| PathBuf::from("/bin/sh"), PathBuf::from);
        return vec![shell("Terminal", program, &["-l"], Kind::Other)];
    }
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let system = system.join("System32");
    let quiet: &[&str] = &["-NoLogo"];
    let mut all = vec![shell(
        "PowerShell",
        system.join("WindowsPowerShell\\v1.0\\powershell.exe"),
        quiet,
        Kind::PowerShell,
    )];
    if let Some(new) = on_path("pwsh") {
        all.push(shell("PowerShell 7", new, quiet, Kind::PowerShell));
    }
    all.push(shell("Command Prompt", system.join("cmd.exe"), &[], Kind::Cmd));
    // Not the `bash` in Windows' own folder, which is for Linux. Git is in `cmd` or `mingw64\bin`, near it.
    let git = on_path("git");
    let near = git.iter().flat_map(|g| g.ancestors().skip(2).take(2));
    if let Some(bash) = near.map(|f| f.join("bin\\bash.exe")).find(|b| b.is_file()) {
        all.push(shell("Git Bash", bash, &["--login", "-i"], Kind::Other));
    }
    all
}

impl Shell {
    /// How to start it in `folder`, with the programs of `environment` first.
    pub fn launch(&self, folder: &Path, environment: Option<&Path>) -> Launch {
        let mut launch = Launch {
            program: self.program.clone(),
            args: self.args.iter().map(Into::into).collect(),
            folder: folder.to_path_buf(),
            ..Launch::default()
        };
        activate(&mut launch, environment);
        let ready = READY.trim_start_matches('\x1b');
        match self.kind {
            Kind::PowerShell => {
                let tell = TELL.replace("READY", ready);
                let command = if environment.is_some() { format!("{ACTIVATE}; {tell}") } else { tell };
                launch.args.extend(["-NoExit".into(), "-Command".into(), command.into()]);
            }
            Kind::Cmd => {
                let own = std::env::var("PROMPT").unwrap_or_else(|_| "$P$G".to_owned());
                let shown = environment.map_or(own, |e| format!("({}) $P$G", setup::name_of(e)));
                launch.set.push(("PROMPT".to_owned(), format!("$E{ready}$E\\{shown}").into()));
            }
            // For Bash. Others leave it alone.
            Kind::Other => {
                let tell = format!("printf '\\033{ready}\\007'");
                launch.set.push(("PROMPT_COMMAND".to_owned(), tell.into()));
            }
        }
        launch
    }
}

/// Put the programs of an environment first, the way its own script would.
pub fn activate(launch: &mut Launch, environment: Option<&Path>) {
    let Some(environment) = environment else { return };
    let conda = environment.join("conda-meta").is_dir();
    let inside: &[&str] = match (cfg!(windows), conda) {
        (true, true) => &["", "Library\\bin", "Scripts"],
        (true, false) => &["Scripts"],
        _ => &["bin"],
    };
    // Without an empty last part, which would leave a slash at the end.
    launch.path = inside.iter().map(|i| environment.join(i).components().collect()).collect();
    let at = if conda { "CONDA_PREFIX" } else { "VIRTUAL_ENV" };
    let name = setup::name_of(environment);
    launch.set = vec![(at.to_owned(), environment.into()), ("VIRTUAL_ENV_PROMPT".to_owned(), name.into())];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shells_start_with_the_environment_of_the_project() {
        let shell = all().remove(0);
        let root = std::env::temp_dir();
        let plain = shell.launch(&root, None);
        assert!(plain.path.is_empty() && plain.set.iter().all(|s| s.0.starts_with("PROMPT")));
        let env = root.join(".venv");
        let launch = shell.launch(&root, Some(&env));
        assert_eq!(launch.path, [env.join(if cfg!(windows) { "Scripts" } else { "bin" })]);
        assert_eq!(launch.set[0], ("VIRTUAL_ENV".to_owned(), env.into()));
        assert_eq!(launch.set[1].1, ".venv");
        // Quotes of this kind would need care on the command line.
        assert!(!ACTIVATE.contains('"') && !TELL.contains('"'));
    }

    /// Every shell here: idle at first, busy with a command of its own and with a program, then idle again.
    #[test]
    #[cfg(windows)]
    fn a_shell_tells_whether_something_runs_in_it() {
        use codecraft_terminal::{Size, Terminal};
        use std::time::{Duration, Instant};
        let check = |shell: Shell| {
            let (own, program) = match shell.kind {
                Kind::PowerShell => ("Start-Sleep 3", "ping -n 4 127.0.0.1"),
                Kind::Cmd => ("pause", "ping -n 4 127.0.0.1"),
                Kind::Other => ("sleep 3", "ping -n 4 127.0.0.1"),
            };
            let launch = shell.launch(&std::env::temp_dir(), None);
            let terminal = Terminal::start(&launch, Size { columns: 100, rows: 20 }, || ()).unwrap();
            let wait = |what: &str, done: &dyn Fn(Option<String>) -> bool| {
                let start = Instant::now();
                while !done(terminal.running()) {
                    assert!(start.elapsed() < Duration::from_secs(30), "{}: {what}, {:?}", shell.name, terminal.running());
                    std::thread::sleep(Duration::from_millis(50));
                }
            };
            terminal.text("echo rea''dy\r");
            // Until its first prompt, nothing is known.
            std::thread::sleep(Duration::from_secs(4));
            wait("idle at first", &|r| r.is_none());
            terminal.text(&format!("{own}\r"));
            std::thread::sleep(Duration::from_secs(1));
            wait("its own command", &|r| r.is_some());
            if shell.kind == Kind::Cmd {
                terminal.text(" ");
            }
            wait("idle again", &|r| r.is_none());
            terminal.text(&format!("{program}\r"));
            wait("a program", &|r| r.is_some_and(|r| r.eq_ignore_ascii_case("ping")));
            wait("idle at last", &|r| r.is_none());
        };
        std::thread::scope(|s| {
            for shell in all() {
                s.spawn(move || check(shell));
            }
        });
    }
}
