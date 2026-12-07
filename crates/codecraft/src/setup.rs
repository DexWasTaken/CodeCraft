//! Finding and installing language servers. The ones from npm go into CodeCraft's own folder, in fixed
//! versions with checksums (`servers/*/package-lock.json`). The one for Rust has to match the Rust that
//! is installed, so it comes from rustup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use codecraft_syntax::Lang;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TypeScript,
    Python,
    Rust,
    /// HTML, CSS and JSON, with a server of our own.
    Web,
}

/// A server from npm.
struct Package {
    folder: &'static str,
    /// Its script in that folder.
    script: &'static str,
    /// What it is called when the user installed it.
    command: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const TYPESCRIPT: Package = Package {
    folder: "typescript-0.3.0",
    script: "node_modules/@vtsls/language-server/bin/vtsls.js",
    command: "vtsls",
    files: &[
        ("package.json", include_str!("../servers/typescript/package.json")),
        ("package-lock.json", include_str!("../servers/typescript/package-lock.json")),
    ],
};

const PYTHON: Package = Package {
    folder: "python-1.40.2",
    script: "node_modules/basedpyright/langserver.index.js",
    command: "basedpyright-langserver",
    files: &[
        ("package.json", include_str!("../servers/python/package.json")),
        ("package-lock.json", include_str!("../servers/python/package-lock.json")),
    ],
};

/// Its version goes up with every change to these files.
const WEB: Package = Package {
    folder: "web-1.1.0",
    script: "server.js",
    command: "",
    files: &[
        ("package.json", include_str!("../servers/web/package.json")),
        ("package-lock.json", include_str!("../servers/web/package-lock.json")),
        ("server.js", include_str!("../servers/web/server.js")),
    ],
};

/// Written once everything else is there.
const DONE: &str = "installed";

/// How to start a server.
#[derive(Clone, Debug)]
pub struct Launch {
    program: PathBuf,
    args: Vec<OsString>,
    /// CodeCraft installed it, so it can remove it.
    pub own: bool,
    /// The Python to use for projects without their own.
    python: Option<PathBuf>,
}

/// Why there is no server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Server,
    /// Something it needs: what it is called and where to get it.
    Tool(&'static str, &'static str),
}

const NODE: Missing = Missing::Tool("Node.js", "https://nodejs.org/en/download");
const RUSTUP: Missing = Missing::Tool("Rust", "https://www.rust-lang.org/tools/install");

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::TypeScript, Kind::Python, Kind::Rust, Kind::Web];

    pub fn of(lang: Lang) -> Option<Kind> {
        match lang {
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => Some(Kind::TypeScript),
            Lang::Python => Some(Kind::Python),
            Lang::Rust => Some(Kind::Rust),
            Lang::Html | Lang::Css | Lang::Scss | Lang::Less | Lang::Json => Some(Kind::Web),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::TypeScript => "TypeScript and JavaScript",
            Kind::Python => "Python",
            Kind::Rust => "Rust",
            Kind::Web => "HTML, CSS and JSON",
        }
    }

    /// What it finds.
    pub fn finds(self) -> &'static str {
        match self {
            Kind::TypeScript => "Mistakes and wrong types in .ts, .tsx, .js and .jsx files.",
            Kind::Python => "Mistakes and wrong types in .py files.",
            Kind::Rust => "Mistakes as you type, and everything the compiler finds when you save.",
            Kind::Web => {
                "Mistakes in HTML, CSS, SCSS, Less and JSON files. What belongs in a package.json or tsconfig.json, or in a file with a $schema, is looked up online."
            }
        }
    }

    /// What installing it gets, and from where.
    pub fn about(self) -> &'static str {
        match self {
            Kind::TypeScript => "vtsls from npm, 28 MB",
            Kind::Python => "basedpyright from npm, 28 MB",
            Kind::Rust => "rust-analyzer and rust-src, added to your Rust by rustup, 16 MB",
            Kind::Web => "html-validate and the checkers from VS Code, from npm, 22 MB",
        }
    }

    /// What the server calls the language of a file.
    pub fn language(self, path: &Path) -> &'static str {
        let end = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        match (self, end.as_str()) {
            (Kind::Web, "html" | "htm") => "html",
            (Kind::Web, "css") => "css",
            (Kind::Web, "scss") => "scss",
            (Kind::Web, "less") => "less",
            // Those may have comments in them.
            (Kind::Web, "jsonc") => "jsonc",
            (Kind::Web, _) if name.starts_with("tsconfig") || name.starts_with("jsconfig") => "jsonc",
            (Kind::Web, _) if path.parent().is_some_and(|p| p.ends_with(".vscode")) => "jsonc",
            (Kind::Web, _) => "json",
            (Kind::Python, _) => "python",
            (Kind::Rust, _) => "rust",
            (_, "tsx") => "typescriptreact",
            (_, "jsx") => "javascriptreact",
            (_, "js" | "mjs" | "cjs") => "javascript",
            _ => "typescript",
        }
    }

    fn package(self) -> Option<&'static Package> {
        match self {
            Kind::TypeScript => Some(&TYPESCRIPT),
            Kind::Python => Some(&PYTHON),
            Kind::Web => Some(&WEB),
            Kind::Rust => None,
        }
    }

    /// Look for the server: ours in the folder `dir`, or one the user has. Takes a moment.
    pub fn find(self, dir: Option<&Path>) -> Result<Launch, Missing> {
        let launch = |program: PathBuf, args: &[&str]| Launch {
            program,
            args: args.iter().map(OsString::from).collect(),
            own: false,
            python: if self == Kind::Python { python() } else { None },
        };
        let Some(package) = self.package() else {
            let rustup = on_path("rustup");
            // The `rust-analyzer` next to rustup is there even when the real one isn't.
            let real = rustup.as_ref().and_then(|r| output(r, &["which", "rust-analyzer"])).map(PathBuf::from);
            return match (real.filter(|r| r.is_file()), rustup) {
                (Some(server), _) => Ok(launch(server, &[])),
                (None, Some(_)) => Err(Missing::Server),
                (None, None) => on_path("rust-analyzer").map(|s| launch(s, &[])).ok_or(RUSTUP),
            };
        };
        let own = dir.map(|d| d.join(package.folder)).filter(|d| d.join(DONE).is_file());
        match (own, on_path("node")) {
            (Some(own), Some(node)) => {
                let mut launch = launch(node, &["--stdio"]);
                launch.args.insert(0, own.join(package.script).into());
                launch.own = true;
                Ok(launch)
            }
            (_, node) => match Some(package.command).filter(|c| !c.is_empty()).and_then(on_path) {
                Some(server) => Ok(launch(server, &["--stdio"])),
                None if node.is_none() => Err(NODE),
                None => Err(Missing::Server),
            },
        }
    }

    /// Install the server, into the folder `dir` if it goes there. Takes a while.
    pub fn install(self, dir: Option<&Path>) -> Result<(), String> {
        let Some(package) = self.package() else {
            let rustup = on_path("rustup").ok_or("rustup wasn't found")?;
            let mut command = quiet(&rustup);
            command
                .args(["component", "add", "rust-analyzer", "rust-src"])
                .current_dir(std::env::temp_dir());
            return run(command);
        };
        let dir = dir.ok_or("there is no settings folder to put it in")?.join(package.folder);
        let npm = on_path("npm").ok_or("npm wasn't found")?;
        let write = || {
            std::fs::create_dir_all(&dir)?;
            package.files.iter().try_for_each(|(name, text)| std::fs::write(dir.join(name), text))
        };
        write().map_err(|e| e.to_string())?;
        let mut command = quiet(&npm);
        // `ci` takes exactly what the lock file says and checks it.
        command.args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"]).current_dir(&dir);
        run(command)?;
        std::fs::write(dir.join(DONE), "").map_err(|e| e.to_string())
    }

    /// Delete what `install` put in the folder `dir`. The server may need a moment to stop.
    pub fn remove(self, dir: Option<&Path>) -> Result<(), String> {
        let Some((package, dir)) = self.package().zip(dir) else { return Ok(()) };
        let dir = dir.join(package.folder);
        let mut result = Ok(());
        for _ in 0..10 {
            // First the mark, so half of it never counts as installed.
            result = std::fs::remove_file(dir.join(DONE)).or_else(gone);
            result = result.and_then(|()| std::fs::remove_dir_all(&dir).or_else(gone));
            if result.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        result.map_err(|e| e.to_string())
    }

    /// For the server's first message.
    pub fn options(self) -> Value {
        match self {
            // A folder of its own for checks, so they never block the user's builds.
            Kind::Rust => json!({
                "cargo": { "targetDir": true },
                "files": { "watcher": "client" },
                "completion": { "callable": { "snippets": "add_parentheses" } }
            }),
            _ => Value::Null,
        }
    }

    pub fn settings(self, launch: &Launch, root: &Path) -> Value {
        match self {
            Kind::TypeScript => json!({ "vtsls": { "autoUseWorkspaceTsdk": false }, "typescript": {}, "javascript": {} }),
            Kind::Rust => json!({ "rust-analyzer": self.options() }),
            Kind::Web => json!({}),
            Kind::Python => {
                let inside = if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" };
                let own = [".venv", "venv"].iter().map(|v| root.join(v).join(inside)).find(|p| p.is_file());
                // The project's own settings still win over the kind of checking.
                json!({
                    "python": { "pythonPath": own.or(launch.python.clone()) },
                    "basedpyright": { "analysis": { "typeCheckingMode": "standard", "diagnosticMode": "openFilesOnly" } }
                })
            }
        }
    }
}

impl Launch {
    pub fn command(&self, root: &Path) -> Command {
        let mut command = quiet(&self.program);
        command.args(&self.args).current_dir(root);
        command
    }
}

/// Something that isn't there doesn't have to be deleted.
fn gone(e: std::io::Error) -> std::io::Result<()> {
    if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }
}

/// A command that opens no console window.
pub fn quiet(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.stdin(std::process::Stdio::null());
    command
}

/// The first line a command prints, when it works. It runs outside the project, which may not be trusted.
fn output(program: &Path, args: &[&str]) -> Option<String> {
    let out = quiet(program).args(args).current_dir(std::env::temp_dir()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// Run a command to the end. The error is the last thing it said.
pub fn run(mut command: Command) -> Result<(), String> {
    let out = command.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    // Git goes on with advice after what is wrong.
    if let Some(fatal) = text.lines().find_map(|l| l.strip_prefix("fatal: ")) {
        return Err(fatal.chars().take(200).collect());
    }
    // npm ends with where its log is, which doesn't help.
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("complete log") && !l.contains("-debug-"));
    Err(lines.next_back().unwrap_or("it stopped without saying why").chars().take(200).collect())
}

/// The newest Python on this computer. The `python` in Windows' own folder may only open the Store.
pub fn python() -> Option<PathBuf> {
    let ask = |program: PathBuf| output(&program, &["-c", "import sys; print(sys.executable)"]);
    let found = ["py", "python3", "python"].iter().filter_map(|p| on_path(p)).find_map(ask)?;
    Some(found.into())
}

/// Find a program the way a terminal does, but never in the current folder.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
    let path = std::env::var_os("PATH")?;
    let folders = std::env::split_paths(&path).filter(|f| f.is_absolute());
    let mut files = folders.flat_map(|f| ends.iter().map(move |end| f.join(format!("{name}{end}"))));
    files.find(|f| f.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_versions_match_the_folders_they_go_in() {
        for package in [TYPESCRIPT, PYTHON, WEB] {
            let version = package.folder.split_once('-').unwrap().1;
            let lock: Value = serde_json::from_str(package.files[1].1).unwrap();
            // Our own script has the version of the package around it.
            let all = lock["packages"].as_object().unwrap();
            let main = all.iter().find(|(k, _)| !k.is_empty() && package.script.starts_with(&format!("{k}/")));
            assert_eq!(main.map_or(&all[""], |m| m.1)["version"], version, "{}", package.folder);
            let mut all = lock["packages"].as_object().unwrap().iter().filter(|(k, _)| !k.is_empty());
            assert!(all.all(|(_, p)| p["integrity"].is_string() && p["resolved"].as_str().unwrap().starts_with("https://registry.npmjs.org/")));
        }
    }

    #[test]
    fn files_have_the_language_the_server_knows() {
        let language = |path: &str| Kind::TypeScript.language(path.as_ref());
        assert_eq!(
            ["a.ts", "a.TSX", "a.jsx", "a.mjs", "a.d.mts"].map(language),
            ["typescript", "typescriptreact", "javascriptreact", "javascript", "typescript"]
        );
        let language = |path: &str| Kind::Web.language(path.as_ref());
        assert_eq!(
            ["a.HTM", "a.less", "a.json", "x/tsconfig.app.json", ".vscode/a.json"].map(language),
            ["html", "less", "json", "jsonc", "jsonc"]
        );
    }
}
