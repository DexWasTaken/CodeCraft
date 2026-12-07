//! Finding and installing language servers. The ones from npm go into CodeCraft's own folder, in fixed
//! versions with checksums (`servers/*/package-lock.json`). The one for Rust has to match the Rust that
//! is installed, so it comes from rustup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use codecraft_syntax::Lang;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    TypeScript,
    Python,
    Rust,
    /// HTML, CSS and JSON, with a server of our own.
    Web,
    /// The ESLint and Prettier of the project, with a server of our own around them.
    Tools,
    /// The Ruff of the project.
    Ruff,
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
    folder: "web-1.3.0",
    script: "server.js",
    command: "",
    files: &[
        ("package.json", include_str!("../servers/web/package.json")),
        ("package-lock.json", include_str!("../servers/web/package-lock.json")),
        ("server.js", include_str!("../servers/web/server.js")),
    ],
};

/// It only needs what comes with Node.
const TOOLS: &str = include_str!("../servers/tools/server.js");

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
    pub python: Option<PathBuf>,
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
    pub const ALL: [Kind; 6] = [Kind::TypeScript, Kind::Python, Kind::Rust, Kind::Web, Kind::Tools, Kind::Ruff];

    /// Comes with the project, not with CodeCraft.
    pub fn is_tool(self) -> bool {
        matches!(self, Kind::Tools | Kind::Ruff)
    }

    /// What may check and format files in a language next to its server.
    pub fn tool(lang: Lang) -> Option<Kind> {
        match lang {
            Lang::Python => Some(Kind::Ruff),
            Lang::Markdown => Some(Kind::Tools),
            lang => Kind::of(lang).filter(|k| matches!(k, Kind::TypeScript | Kind::Web)).map(|_| Kind::Tools),
        }
    }

    /// Whether the project in `root` uses the tool for files in `folder`.
    pub fn used(self, root: &Path, folder: &Path) -> bool {
        let mut up = folder.ancestors().take_while(|f| f.starts_with(root));
        match self {
            Kind::Tools => up.any(|f| ["eslint", "prettier"].iter().any(|t| f.join("node_modules").join(t).is_dir())),
            Kind::Ruff => {
                let has = |f: &Path| {
                    let project = std::fs::read_to_string(f.join("pyproject.toml")).unwrap_or_default();
                    f.join("ruff.toml").is_file() || f.join(".ruff.toml").is_file() || project.contains("[tool.ruff")
                };
                up.any(has) || own_ruff(root).is_some()
            }
            _ => true,
        }
    }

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
            Kind::Tools => "ESLint and Prettier",
            Kind::Ruff => "Ruff",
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
            Kind::Tools | Kind::Ruff => "What the project has set up.",
        }
    }

    /// What installing it gets, and from where.
    pub fn about(self) -> &'static str {
        match self {
            Kind::TypeScript => "vtsls from npm, 28 MB",
            Kind::Python => "basedpyright from npm, 28 MB",
            Kind::Rust => "rust-analyzer and rust-src, added to your Rust by rustup, 16 MB",
            Kind::Web => "html-validate and the checkers from VS Code, from npm, 22 MB",
            Kind::Tools | Kind::Ruff => "nothing",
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
            // It goes by the name of the file.
            (Kind::Tools, _) => "plaintext",
            (Kind::Python | Kind::Ruff, _) => "python",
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
            Kind::Rust | Kind::Tools | Kind::Ruff => None,
        }
    }

    /// Look for the server: ours in the folder `dir`, or one the user or the project in `root` has. Takes a
    /// moment.
    pub fn find(self, dir: Option<&Path>, root: &Path) -> Result<Launch, Missing> {
        let launch = |program: PathBuf, args: &[&str]| Launch {
            program,
            args: args.iter().map(OsString::from).collect(),
            own: false,
            python: if self == Kind::Python { python() } else { None },
        };
        if self == Kind::Tools {
            return on_path("node").map(|node| launch(node, &["-e", TOOLS])).ok_or(NODE);
        }
        if self == Kind::Ruff {
            let ruff = own_ruff(root).or_else(|| on_path("ruff"));
            return ruff.map(|ruff| launch(ruff, &["server"])).ok_or(Missing::Server);
        }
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

    /// `python` is the one the project uses.
    pub fn settings(self, python: Option<&Path>) -> Value {
        match self {
            Kind::TypeScript => json!({ "vtsls": { "autoUseWorkspaceTsdk": false }, "typescript": {}, "javascript": {} }),
            Kind::Rust => json!({ "rust-analyzer": self.options() }),
            Kind::Web | Kind::Tools | Kind::Ruff => json!({}),
            // The project's own settings still win over the kind of checking.
            Kind::Python => json!({
                "python": { "pythonPath": python },
                "basedpyright": { "analysis": { "typeCheckingMode": "standard", "diagnosticMode": "openFilesOnly" } }
            }),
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

/// The Python a project uses.
#[derive(Clone, Debug)]
pub struct Python {
    pub path: PathBuf,
    /// Such as `Python 3.13 (.venv)`.
    pub label: String,
}

impl Python {
    /// Look for it: an environment in the project, then one that Poetry or Pipenv keeps elsewhere, then
    /// `other`. This runs programs and takes a moment, so only for trusted folders.
    pub fn find(root: &Path, other: Option<PathBuf>) -> Option<Python> {
        let own = environment(root).map(|e| (python_in(&e), name_of(&e)));
        let found = own.or_else(|| managed(root)).or_else(|| Some((other?, String::new())));
        let (path, from) = found?;
        let version = output(&path, &["-c", "import sys; print('%d.%d' % sys.version_info[:2])"]).unwrap_or_default();
        let from = if from.is_empty() { from } else { format!("({from})") };
        let label = ["Python", &version, &from].into_iter().filter(|t| !t.is_empty());
        Some(Python {
            label: label.collect::<Vec<_>>().join(" "),
            path,
        })
    }
}

/// The Ruff in the environment of a project.
fn own_ruff(root: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "Scripts/ruff.exe" } else { "bin/ruff" };
    environment(root).map(|e| e.join(name)).filter(|r| r.is_file())
}

pub fn name_of(folder: &Path) -> String {
    folder.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The Python in an environment. Conda puts it somewhere else.
pub fn python_in(environment: &Path) -> PathBuf {
    let places = if cfg!(windows) {
        ["Scripts/python.exe", "python.exe"]
    } else {
        ["bin/python", "bin/python3"]
    };
    let all = places.map(|p| environment.join(p));
    let found = all.iter().find(|p| p.is_file()).unwrap_or(&all[0]);
    // With the same slashes throughout, as it is shown.
    found.components().collect()
}

/// The environment right in a folder.
fn inside(folder: &Path) -> Option<PathBuf> {
    let is = |folder: &PathBuf| (folder.join("pyvenv.cfg").is_file() || folder.join("conda-meta").is_dir()) && python_in(folder).is_file();
    let usual = [".venv", "venv", ".conda"].map(|n| folder.join(n)).into_iter().find(is);
    usual.or_else(|| folders(folder).into_iter().find(is))
}

/// The environment closest to a file, from its folder up to `root`. A project can have several.
pub fn environment_near(file: &Path, root: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).take_while(|f| f.starts_with(root)).find_map(inside)
}

/// The environment in a project: in its folder, or in one of the folders in there.
pub fn environment(root: &Path) -> Option<PathBuf> {
    inside(root).or_else(|| {
        let parts = folders(root).into_iter().filter(|f| !f.ends_with("node_modules") && !f.ends_with(".git"));
        parts.take(50).find_map(|f| inside(&f))
    })
}

/// The environment for a terminal in a project: one in there, the one `python` is from, or one that Poetry or
/// Pipenv made. This may run programs, so only for trusted folders.
pub fn environment_to_use(root: &Path, python: Option<&Path>) -> Option<PathBuf> {
    environment(root)
        .or_else(|| environment_of(python?))
        .or_else(|| environment_of(&managed(root)?.0))
}

/// The environment a Python is in, when it is in one.
fn environment_of(python: &Path) -> Option<PathBuf> {
    let folders = python.ancestors().skip(1).take(2);
    let mut found = folders.filter(|f| f.join("pyvenv.cfg").is_file() || f.join("conda-meta").is_dir());
    found.next().map(Path::to_path_buf)
}

/// The folders in a folder, by name.
pub fn folders(folder: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = all.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    all.sort();
    all
}

/// When packages were last added to an environment or removed.
pub fn packages_changed(environment: &Path) -> Option<std::time::SystemTime> {
    let mut places = vec![environment.join("Lib")];
    places.extend(folders(&environment.join("lib")));
    places.iter().find_map(|p| std::fs::metadata(p.join("site-packages")).ok()?.modified().ok())
}

/// The environment that a tool made for the project outside of it.
fn managed(root: &Path) -> Option<(PathBuf, String)> {
    let poetry = || {
        let project = std::fs::read_to_string(root.join("pyproject.toml")).unwrap_or_default();
        root.join("poetry.lock").is_file() || project.contains("[tool.poetry]")
    };
    let (tool, args, name): (_, &[&str], _) = match () {
        () if poetry() => ("poetry", &["env", "info", "--path"], "Poetry"),
        () if root.join("Pipfile").is_file() => ("pipenv", &["--venv"], "Pipenv"),
        () => return None,
    };
    let out = quiet(&on_path(tool)?).args(args).current_dir(root).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let python = python_in(Path::new(text.lines().next()?.trim()));
    (out.status.success() && python.is_absolute() && python.is_file()).then(|| (python, name.to_owned()))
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
pub fn output(program: &Path, args: &[&str]) -> Option<String> {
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
    fn environments_are_found_by_what_is_in_them() {
        let root = std::env::temp_dir().join(format!("codecraft-python-{}", std::process::id()));
        let make = |name: &str| {
            let python = root.join(name).join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
            std::fs::create_dir_all(python.parent().unwrap()).unwrap();
            std::fs::write(&python, "").unwrap();
            std::fs::write(root.join(name).join("pyvenv.cfg"), "").unwrap();
        };
        std::fs::create_dir_all(root.join(".venv")).unwrap();
        assert_eq!(environment(&root), None, "nothing in it");
        make("backend/.venv");
        assert_eq!(environment(&root), Some(root.join("backend").join(".venv")));
        make("my-env");
        assert_eq!(environment(&root), Some(root.join("my-env")));
        make(".venv");
        assert_eq!(environment(&root), Some(root.join(".venv")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tools_are_used_where_the_project_has_them() {
        let root = std::env::temp_dir().join(format!("codecraft-tools-{}", std::process::id()));
        let (web, src) = (root.join("web"), root.join("web").join("src"));
        std::fs::create_dir_all(web.join("node_modules/prettier")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        assert!(Kind::Tools.used(&root, &src) && !Kind::Tools.used(&root, &root));
        assert!(!Kind::Tools.used(&src, &src), "outside the project");
        std::fs::write(root.join("pyproject.toml"), "[project]\n").unwrap();
        assert!(!Kind::Ruff.used(&root, &src));
        std::fs::write(root.join("pyproject.toml"), "[tool.ruff.lint]\n").unwrap();
        assert!(Kind::Ruff.used(&root, &src));
        std::fs::remove_dir_all(&root).unwrap();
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
