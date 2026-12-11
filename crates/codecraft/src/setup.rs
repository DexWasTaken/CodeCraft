//! Finding and installing language servers. The ones from npm go into CodeCraft's own folder, in fixed
//! versions with checksums (`servers/*/package-lock.json`). The one for Rust has to match the Rust that
//! is installed, so it comes from rustup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use codecraft_syntax::Lang;
use serde_json::{Value, json};

use crate::download::{self, Program};
use crate::packs::{self, How, Role};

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
    /// A server, formatter or linter that a pack names, by its place among those of all packs.
    Pack(u16),
}

/// A server from npm.
#[derive(Debug)]
pub struct Package {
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

/// For the YAML pack, which comes with CodeCraft.
pub const YAML: Package = Package {
    folder: "yaml-2.0.0",
    script: "node_modules/yaml-language-server/bin/yaml-language-server",
    command: "yaml-language-server",
    files: &[
        ("package.json", include_str!("../servers/yaml/package.json")),
        ("package-lock.json", include_str!("../servers/yaml/package-lock.json")),
    ],
};

/// For the Shell pack, which comes with CodeCraft.
pub const SHELL: Package = Package {
    folder: "bash-5.8.1",
    script: "node_modules/bash-language-server/out/cli.js",
    command: "bash-language-server",
    files: &[
        ("package.json", include_str!("../servers/shell/package.json")),
        ("package-lock.json", include_str!("../servers/shell/package-lock.json")),
    ],
};

/// A server that Go builds from source, for the Go pack, which comes with CodeCraft.
#[derive(Debug)]
pub struct GoTool {
    /// In the servers folder, with the version in its name.
    folder: &'static str,
    module: &'static str,
    version: &'static str,
    /// What the program is called, without `.exe`.
    binary: &'static str,
}

pub const GOPLS: GoTool = GoTool {
    folder: "gopls-v0.25.0",
    module: "golang.org/x/tools/gopls",
    version: "v0.25.0",
    binary: "gopls",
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
pub const DONE: &str = "installed";

/// How to start a server.
#[derive(Clone, Debug)]
pub struct Launch {
    program: PathBuf,
    args: Vec<OsString>,
    /// CodeCraft installed it, so it can remove it.
    pub own: bool,
    /// The Python to use for projects without their own.
    pub python: Option<PathBuf>,
    /// A folder to put in front of `PATH`, for the Go that CodeCraft downloaded.
    path: Option<PathBuf>,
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
const GO: Missing = Missing::Tool("Go", "https://go.dev/dl/");

impl Kind {
    /// Every server: CodeCraft's own, then what the packs name.
    pub fn all() -> Vec<Kind> {
        let packed = (0..=u16::MAX).zip(packs::tools()).map(|(n, _)| Kind::Pack(n));
        let own = [Kind::TypeScript, Kind::Python, Kind::Rust, Kind::Web, Kind::Tools, Kind::Ruff];
        own.into_iter().chain(packed).collect()
    }

    fn packed(self) -> Option<&'static packs::Tool> {
        match self {
            Kind::Pack(n) => packs::tool(n),
            _ => None,
        }
    }

    /// The language whose programs are installed together with this one. `None` for CodeCraft's own.
    pub fn group(self) -> Option<Lang> {
        self.packed().map(|t| t.lang)
    }

    /// What a program of a pack is for. `None` for CodeCraft's own.
    pub fn role(self) -> Option<Role> {
        self.packed().map(|t| t.role)
    }

    /// Runs the whole time and is talked to, unlike a formatter or linter.
    pub fn is_server(self) -> bool {
        matches!(self.role(), None | Some(Role::Server))
    }

    /// Whether this is for files in `lang`, next to the main server of that language.
    pub fn serves(self, lang: Lang) -> bool {
        self.packed().is_some_and(|t| t.lang == lang)
    }

    /// Everything that may do something for a file in `lang`: the project's tool first, then a formatter,
    /// the main server, other servers and a linter.
    pub fn for_lang(lang: Lang) -> Vec<Kind> {
        let tool = Kind::tool(lang).into_iter();
        match lang {
            Lang::Pack(_) => tool.chain(packs::tools_for(lang).map(|(n, _)| Kind::Pack(n))).collect(),
            lang => tool.chain(Kind::of(lang)).collect(),
        }
    }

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
            Lang::Pack(_) => packs::tool_for(lang, Role::Server).map(|(n, _)| Kind::Pack(n)),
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
            Kind::Pack(_) => self.packed().map_or("A language pack", |t| t.name),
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
            Kind::Pack(_) => self.packed().map_or("", |s| s.finds),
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
            Kind::Pack(_) => self.packed().and_then(|s| s.installs).map_or("nothing", |i| i.about),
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
            (Kind::Pack(_), _) => self.packed().map_or("plaintext", |s| s.language),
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
            Kind::Pack(_) => match self.packed()?.installs?.how {
                How::Npm(package) => Some(package),
                How::Go(_) | How::Download(_) => None,
            },
            Kind::Rust | Kind::Tools | Kind::Ruff => None,
        }
    }

    /// The server that Go builds, for a pack.
    fn go_tool(self) -> Option<&'static GoTool> {
        match self.packed()?.installs?.how {
            How::Go(tool) => Some(tool),
            How::Npm(_) | How::Download(_) => None,
        }
    }

    /// The program that CodeCraft downloads, for a pack.
    fn download(self) -> Option<&'static Program> {
        match self.packed()?.installs?.how {
            How::Download(program) => Some(program),
            How::Npm(_) | How::Go(_) => None,
        }
    }

    /// The folder in `servers` that what CodeCraft installed goes in.
    fn own_folder(self) -> Option<&'static str> {
        let own = self.package().map(|p| p.folder).or_else(|| self.go_tool().map(|g| g.folder));
        own.or_else(|| self.download().map(|d| d.folder))
    }

    /// What the server is started with, besides its script.
    fn start_with(self) -> Vec<&'static str> {
        match self.packed() {
            Some(tool) => tool.args.iter().map(String::as_str).collect(),
            None => vec!["--stdio"],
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
            path: None,
        };
        if self == Kind::Tools {
            return on_path("node").map(|node| launch(node, &["-e", TOOLS])).ok_or(NODE);
        }
        if self == Kind::Ruff {
            let ruff = own_ruff(root).or_else(|| on_path("ruff"));
            return ruff.map(|ruff| launch(ruff, &["server"])).ok_or(Missing::Server);
        }
        if let Some(tool) = self.go_tool() {
            return self.find_go(tool, dir, launch);
        }
        if let Some(program) = self.download() {
            return self.find_download(program, dir, launch);
        }
        if let Kind::Pack(_) = self
            && self.package().is_none()
        {
            let server = self.packed().ok_or(Missing::Server)?;
            let args: Vec<&str> = server.args.iter().map(String::as_str).collect();
            // A formatter or linter gets the path in place of `{file}` each time it runs.
            let found = on_path(server.program).map(|program| launch(program, &args));
            return found.ok_or(Missing::Tool(server.program, server.get));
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
                let mut launch = launch(node, &self.start_with());
                launch.args.insert(0, own.join(package.script).into());
                launch.own = true;
                Ok(launch)
            }
            (_, node) => match Some(package.command).filter(|c| !c.is_empty()).and_then(on_path) {
                Some(server) => Ok(launch(server, &self.start_with())),
                None if node.is_none() => Err(NODE),
                None => Err(Missing::Server),
            },
        }
    }

    /// A program that CodeCraft downloads: the one it downloaded, or one on `PATH`.
    fn find_download(self, program: &Program, dir: Option<&Path>, launch: impl Fn(PathBuf, &[&str]) -> Launch) -> Result<Launch, Missing> {
        let tool = self.packed().ok_or(Missing::Server)?;
        let args: Vec<&str> = tool.args.iter().map(String::as_str).collect();
        if let Some(own) = dir.and_then(|d| program.installed(d)) {
            let mut launch = launch(own, &args);
            launch.own = true;
            return Ok(launch);
        }
        match on_path(tool.program) {
            Some(found) => Ok(launch(found, &args)),
            None if crate::download::SUPPORTED => Err(Missing::Server),
            None => Err(Missing::Tool(tool.program, tool.get)),
        }
    }

    /// A server that Go builds: the one CodeCraft built, or one that is in a folder of Go's, or on `PATH`.
    fn find_go(self, tool: &GoTool, dir: Option<&Path>, launch: impl Fn(PathBuf, &[&str]) -> Launch) -> Result<Launch, Missing> {
        let args = self.start_with();
        let own = dir.map(|d| d.join(tool.folder)).filter(|d| d.join(DONE).is_file());
        if let Some(own) = own {
            let mut launch = launch(own.join("bin").join(executable(tool.binary)), &args);
            launch.own = true;
            // It asks for Go when it reads a project, and may have to take the one that CodeCraft downloaded.
            if on_path("go").is_none() {
                launch.path = dir.and_then(|d| download::GO.installed(d)).and_then(|go| go.parent().map(Path::to_path_buf));
            }
            return Ok(launch);
        }
        // `go install` puts it in a folder that may not be on `PATH`.
        let found = on_path(tool.binary).or_else(|| go_folders().into_iter().map(|f| f.join(executable(tool.binary))).find(|f| f.is_file()));
        match (found, on_path("go")) {
            (Some(server), _) => Ok(launch(server, &args)),
            (None, Some(_)) => Err(Missing::Server),
            // Installing it downloads Go first.
            (None, None) if download::SUPPORTED => Err(Missing::Server),
            (None, None) => Err(GO),
        }
    }

    /// Have Go build the server into the folder `dir`. Go checks what it fetches against its own checksums. With no
    /// Go on this computer, the one that CodeCraft downloads does it, and its caches are cleaned up afterwards.
    fn install_go(tool: &GoTool, dir: Option<&Path>) -> Result<(), String> {
        let settings = dir.ok_or("there is no settings folder to put it in")?;
        let dir = settings.join(tool.folder);
        let found = on_path("go");
        let go = match found.clone().or_else(|| download::GO.installed(settings)) {
            Some(go) => go,
            None => {
                download::GO.install(Some(settings))?;
                download::GO.installed(settings).ok_or("Go wasn't in the download")?
            }
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let own = found.is_none().then(|| (dir.join("gopath"), dir.join("cache")));
        let mut command = quiet(&go);
        if let Some((path, cache)) = &own {
            command.env("GOPATH", path).env("GOCACHE", cache);
        }
        // Never fetch another Go, and don't let a `go.work` or the folder we are in change what is built.
        command
            .args(["install", &format!("{}@{}", tool.module, tool.version)])
            .env("GOBIN", dir.join("bin"))
            .env("GOTOOLCHAIN", "local")
            .env("GOWORK", "off")
            .current_dir(std::env::temp_dir());
        let built = run(command);
        if let Some((path, cache)) = own {
            clean_go(&go, &path, &cache);
        }
        built?;
        if !dir.join("bin").join(executable(tool.binary)).is_file() {
            return Err("Go built nothing".to_owned());
        }
        std::fs::write(dir.join(DONE), "").map_err(|e| e.to_string())
    }

    /// Install the server, into the folder `dir` if it goes there. Takes a while.
    pub fn install(self, dir: Option<&Path>) -> Result<(), String> {
        if let Some(tool) = self.go_tool() {
            return Kind::install_go(tool, dir);
        }
        if let Some(program) = self.download() {
            return program.install(dir);
        }
        if let Kind::Pack(_) = self
            && self.package().is_none()
        {
            return Err("CodeCraft only installs what comes with it".to_owned());
        }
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
        let Some((folder, dir)) = self.own_folder().zip(dir) else { return Ok(()) };
        let dir = dir.join(folder);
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
            Kind::Pack(_) => self.packed().map_or(Value::Null, |s| s.options.clone()),
            _ => Value::Null,
        }
    }

    /// `python` is the one the project uses.
    pub fn settings(self, python: Option<&Path>) -> Value {
        match self {
            Kind::TypeScript => json!({ "vtsls": { "autoUseWorkspaceTsdk": false }, "typescript": {}, "javascript": {} }),
            Kind::Rust => json!({ "rust-analyzer": self.options() }),
            Kind::Web | Kind::Tools | Kind::Ruff => json!({}),
            Kind::Pack(_) => self.packed().map_or(Value::Null, |s| s.settings.clone()),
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
        if let Some(first) = &self.path {
            let rest = std::env::var_os("PATH").unwrap_or_default();
            if let Ok(joined) = std::env::join_paths(std::iter::once(first.clone()).chain(std::env::split_paths(&rest))) {
                command.env("PATH", joined);
            }
        }
        command
    }

    /// To run a program on `file`, whose path takes the place of `{file}`.
    pub fn command_for(&self, root: &Path, file: &Path) -> Command {
        let file_name = file.to_string_lossy();
        let args = self.args.iter().map(|a| match a.to_str() {
            Some(text) if text.contains("{file}") => OsString::from(text.replace("{file}", &file_name)),
            _ => a.clone(),
        });
        let mut command = quiet(&self.program);
        // Where the file is, so a formatter finds its settings.
        command.args(args).current_dir(file.parent().filter(|f| f.starts_with(root)).unwrap_or(root));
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

/// Give back the space that building took: the modules and the build cache, which Go keeps read-only.
fn clean_go(go: &Path, path: &Path, cache: &Path) {
    let mut command = quiet(go);
    command
        .args(["clean", "-modcache", "-cache"])
        .env("GOPATH", path)
        .env("GOCACHE", cache)
        .current_dir(std::env::temp_dir());
    let _ = run(command);
    for folder in [path, cache] {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// `name` as the program is called on this system.
fn executable(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() }
}

/// Where Go puts the programs from `go install`.
fn go_folders() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("USERPROFILE").or_else(|| var("HOME")).map(|h| h.join("go"));
    let paths = var("GOPATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).map(|f| f.join("bin")).collect::<Vec<_>>());
    var("GOBIN")
        .into_iter()
        .chain(paths)
        .chain(home.map(|h| h.join("bin")))
        .filter(|f| f.is_absolute())
        .collect()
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
    fn only_the_servers_of_a_pack_run_the_whole_time() {
        packs::load(None);
        let lang = Lang::from_path(Path::new("run.sh"));
        let all = Kind::for_lang(lang);
        let who: Vec<_> = all.iter().map(|k| (k.name(), k.is_server())).collect();
        assert_eq!(who, [("Shell (shfmt)", false), ("Shell", true), ("Shell (shellcheck)", false)]);
        assert_eq!(Kind::of(lang), Some(all[1]), "the server answers questions");
    }

    #[test]
    fn the_path_of_the_file_takes_the_place_of_its_mark() {
        let launch = Launch {
            program: "shfmt".into(),
            args: vec!["--filename={file}".into(), "-".into()],
            own: false,
            python: None,
            path: None,
        };
        let command = launch.command_for(Path::new("project"), Path::new("a b.sh"));
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["--filename=a b.sh", "-"]);
    }

    #[test]
    fn a_pack_with_a_server_gets_one_like_the_others() {
        packs::load(None);
        let file = Path::new("ci.yml");
        let kind = Kind::of(Lang::from_path(file)).unwrap();
        assert!(matches!(kind, Kind::Pack(_)));
        assert!(Kind::all().contains(&kind));
        assert_eq!((kind.name(), kind.language(file)), ("YAML", "yaml"));
        assert_eq!(kind.settings(None)["yaml"]["schemaStore"]["enable"], true);
        assert_eq!(kind.package().map(|p| p.folder), Some(YAML.folder), "installed in one click");
    }

    #[test]
    fn the_shell_and_go_servers_are_installed_in_one_click_too() {
        packs::load(None);
        let shell = Kind::of(Lang::from_path(Path::new("run.sh"))).unwrap();
        assert_eq!(shell.package().map(|p| p.folder), Some(SHELL.folder));
        assert_eq!(shell.start_with(), ["start"], "its own way to start, not --stdio");
        let go_tools = Kind::for_lang(Lang::from_path(Path::new("main.go")));
        let go_folders: Vec<_> = go_tools.iter().map(|k| k.own_folder()).collect();
        assert_eq!(go_folders, [Some("go-1.27.5"), Some(GOPLS.folder)], "gofmt comes with Go");
        let tools = Kind::for_lang(Lang::from_path(Path::new("run.sh")));
        let folders: Vec<_> = tools.iter().map(|k| k.own_folder()).collect();
        assert_eq!(folders, [Some("shfmt-v3.15.0"), Some(SHELL.folder), Some("shellcheck-v0.12.0")]);
        let c = Kind::of(Lang::from_path(Path::new("a.cpp"))).unwrap();
        assert_eq!(c.own_folder(), Some("clangd-23.1.0"));
        assert!(c.about().contains("clangd 23.1.0"));
        assert_eq!(Kind::TypeScript.start_with(), ["--stdio"]);
        let go = Kind::of(Lang::from_path(Path::new("main.go"))).unwrap();
        assert_eq!((go.package().is_none(), go.own_folder()), (true, Some(GOPLS.folder)));
        assert!(go.about().contains("0.25.0"));
        let version = GOPLS.folder.strip_prefix("gopls-").unwrap();
        assert_eq!(version, GOPLS.version, "the folder has the version in it");
    }

    #[test]
    fn locked_versions_match_the_folders_they_go_in() {
        for package in [TYPESCRIPT, PYTHON, WEB, YAML, SHELL] {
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
