//! The shells a terminal can run, and how they start with the Python environment of the project.

use std::path::{Path, PathBuf};

use codecraft_terminal::Launch;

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
        let Some(environment) = environment else { return launch };
        activate(&mut launch, Some(environment));
        let name = setup::name_of(environment);
        match self.kind {
            Kind::PowerShell => launch.args.extend(["-NoExit", "-Command", ACTIVATE].map(Into::into)),
            Kind::Cmd => launch.set.push(("PROMPT".to_owned(), format!("({name}) $P$G").into())),
            Kind::Other => {}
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
        assert!(plain.path.is_empty() && plain.set.is_empty());
        let env = root.join(".venv");
        let launch = shell.launch(&root, Some(&env));
        assert_eq!(launch.path, [env.join(if cfg!(windows) { "Scripts" } else { "bin" })]);
        assert_eq!(launch.set[0], ("VIRTUAL_ENV".to_owned(), env.into()));
        assert_eq!(launch.set[1].1, ".venv");
        // Quotes of this kind would need care on the command line.
        assert!(!ACTIVATE.contains('"'));
    }
}
