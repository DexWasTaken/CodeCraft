//! What can be run, and how: a file, a script from `package.json`, or any command. Looking for scripts only
//! reads files. `prepare` may run programs, so that is only for when the user runs something.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use codecraft_terminal::Launch;
use regex::Regex;
use serde_json::Value;

use crate::setup::{self, on_path};
use crate::shells;
use crate::testing::{Only, Scratch};

const NODE: (&str, &str) = ("Get Node.js", "https://nodejs.org/en/download");
const PYTHON: (&str, &str) = ("Get Python", "https://www.python.org/downloads/");
/// Folders that aren't searched for a `package.json`.
const SKIP: [&str; 8] = ["node_modules", "bower_components", "target", "dist", "build", "venv", "env", "__pycache__"];
/// What is in the folder that Python tests run from.
const PYTHON_PROJECT: [&str; 10] = [
    "pytest.ini",
    ".pytest.ini",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
    "setup.py",
    "manage.py",
    "Pipfile",
    ".venv/pyvenv.cfg",
    "venv/pyvenv.cfg",
];
/// Longer lists of files may not fit in a command.
const MAX_ARGS: usize = 8000;
/// How many folders to search for one at most.
const MAX_FOLDERS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// A Python, JavaScript or TypeScript file.
    File(String),
    /// A script in the `package.json` of a folder.
    Script { folder: String, name: String },
    /// A program, with or without arguments.
    Command(String),
    /// Tests, and the only ones of them to run when those are known.
    Tests(Tests, Vec<Only>),
}

/// Which tests to run: all in a folder, all in a file, or a class or test in there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tests {
    /// From the project folder on, and empty for that itself. Only for all tests in there.
    pub folder: String,
    pub file: String,
    pub names: Vec<String>,
}

impl Tests {
    pub fn title(&self) -> String {
        match (self.names.last(), self.file.as_str(), self.folder.as_str()) {
            (Some(name), ..) => name.clone(),
            (_, "", "") => "All tests".to_owned(),
            (_, "", folder) => format!("All tests in {folder}"),
            (_, file, _) => setup::name_of(Path::new(file)),
        }
    }
}

/// Everything there is to know to run something. Paths can start at the project folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub name: String,
    pub what: What,
    pub args: String,
    /// The working folder. Empty for the usual one.
    pub folder: String,
    /// Environment variables, one `NAME=value` on each line.
    pub env: String,
}

impl Setup {
    pub fn new(name: impl Into<String>, what: What) -> Setup {
        Setup {
            name: name.into(),
            what,
            args: String::new(),
            folder: String::new(),
            env: String::new(),
        }
    }

    /// For one file, without anything special.
    pub fn file(path: &Path) -> Setup {
        Setup::new(setup::name_of(path), What::File(path.display().to_string()))
    }
}

/// Why something can't run, and where to get what is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub why: String,
    pub get: Option<(&'static str, &'static str)>,
}

impl From<String> for Failure {
    fn from(why: String) -> Failure {
        Failure { why, get: None }
    }
}

fn missing(why: impl Into<String>, get: (&'static str, &'static str)) -> Failure {
    Failure {
        why: why.into(),
        get: Some(get),
    }
}

#[derive(Debug)]
pub struct Prepared {
    pub launch: Launch,
    /// What to say when it fails and the first text is in its output.
    pub hints: Vec<(&'static str, String)>,
    /// Where tests tell how they go.
    pub scratch: Option<Scratch>,
}

impl Prepared {
    fn new(launch: Launch, hints: Vec<(&'static str, String)>) -> Prepared {
        Prepared { launch, hints, scratch: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Python,
    JavaScript,
    TypeScript,
    /// With tags in it, which Node can't read.
    Tags,
}

fn kind(path: &Path) -> Option<Kind> {
    let end = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match end.as_str() {
        "py" | "pyw" => Kind::Python,
        "js" | "mjs" | "cjs" => Kind::JavaScript,
        "ts" | "mts" | "cts" => Kind::TypeScript,
        "jsx" | "tsx" => Kind::Tags,
        _ => return None,
    })
}

/// Whether a file can be run by itself.
pub fn can_run(path: &Path) -> bool {
    kind(path).is_some()
}

/// Work out how to run something in the project `root`. `python` is the one the language server uses. This may
/// ask programs for their version, and takes a moment.
pub fn prepare(what: &Setup, root: &Path, python: Option<&Path>) -> Result<Prepared, Failure> {
    let args = split(&what.args);
    let python = python.filter(|p| p.is_file());
    let mut ready = match &what.what {
        What::File(file) if file.trim().is_empty() => return Err(nothing(what)),
        What::File(file) => {
            let path = plain(root, file);
            if !path.is_file() {
                return Err(format!("{} doesn't exist.", path.display()).into());
            }
            match kind(&path) {
                Some(Kind::Python) => python_file(&path, args, root, python)?,
                Some(kind) => node_file(&path, kind, args, root)?,
                None => {
                    return Err(format!(
                        "{} can't run by itself. Only Python, JavaScript and TypeScript files can.",
                        setup::name_of(&path)
                    )
                    .into());
                }
            }
        }
        What::Script { folder, name } => script(&plain(root, folder), name, args, root)?,
        What::Command(text) => command(text, args, what, root, python)?,
        What::Tests(which, only) => pytest(which, only, args, root, python)?,
    };
    if !what.folder.trim().is_empty() {
        ready.launch.folder = plain(root, &what.folder);
    }
    if !ready.launch.folder.is_dir() {
        return Err(format!("The working folder {} doesn't exist.", ready.launch.folder.display()).into());
    }
    ready.launch.set.extend(variables(&what.env).0);
    let heading = ready.launch.once.take().unwrap_or_else(|| shown(&ready.launch));
    ready.launch.once = Some(heading.replace(char::is_control, " "));
    Ok(ready)
}

fn nothing(what: &Setup) -> Failure {
    format!("“{}” has nothing to run yet.", what.name).into()
}

/// A path the user typed, from `root` on when it isn't a whole one.
fn plain(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim().trim_matches('"')).components().collect()
}

fn python_file(path: &Path, args: Vec<OsString>, root: &Path, python: Option<&Path>) -> Result<Prepared, Failure> {
    let environment = setup::environment_near(path, root).or_else(|| setup::environment_to_use(root, python));
    let program = find_python(environment.as_deref(), python)?;
    let mut launch = start(program, path.parent().unwrap_or(root));
    launch.args.push(path.into());
    launch.args.extend(args);
    shells::activate(&mut launch, environment.as_deref());
    python_path(&mut launch, &[root], None);
    Ok(Prepared::new(launch, Vec::new()))
}

/// So that a file in a folder finds the modules of the project, as the editor does. `last` comes after all others.
fn python_path(launch: &mut Launch, roots: &[&Path], last: Option<&Path>) {
    let old = std::env::var_os("PYTHONPATH").unwrap_or_default();
    let own = roots.iter().flat_map(|r| [r.to_path_buf(), r.join("src")]).filter(|f| f.is_dir());
    let old = std::env::split_paths(&old).filter(|f| !f.as_os_str().is_empty());
    if let Ok(all) = std::env::join_paths(own.chain(old).chain(last.map(Path::to_path_buf))) {
        launch.set.push(("PYTHONPATH".to_owned(), all));
    }
    launch.set.push(("PYTHONUNBUFFERED".to_owned(), "1".into()));
}

/// Whether a file has tests, going by its name.
pub fn has_tests(path: &Path) -> bool {
    let name = setup::name_of(path).to_lowercase();
    let stem = name.strip_suffix(".py");
    stem.is_some_and(|s| s.starts_with("test_") || s.ends_with("_test") || s == "tests")
}

/// The folder that the tests in a file run from: that of the closest Python project around it.
fn tests_folder(file: &Path, root: &Path) -> PathBuf {
    let mut around = file.ancestors().skip(1).take_while(|f| f.starts_with(root));
    let found = around.find(|f| PYTHON_PROJECT.iter().any(|p| f.join(p).is_file()));
    let outside = || file.parent().filter(|_| !file.starts_with(root)).unwrap_or(root);
    found.unwrap_or_else(outside).to_path_buf()
}

/// The folders with tests to run all at once, out of the files in a project. This only looks.
pub fn suites<'a>(files: impl Iterator<Item = &'a Path>, root: &Path) -> Vec<String> {
    let mut near: Vec<&Path> = files.filter(|f| has_tests(f)).filter_map(Path::parent).collect();
    near.sort_unstable();
    near.dedup();
    let folder = |near: &Path| tests_folder(&near.join("x"), root).strip_prefix(root).map(|f| f.display().to_string());
    let mut all: Vec<String> = near.into_iter().filter_map(|n| folder(n).ok()).collect();
    all.sort();
    all.dedup();
    all
}

fn pytest(which: &Tests, only: &[Only], args: Vec<OsString>, root: &Path, python: Option<&Path>) -> Result<Prepared, Failure> {
    let file = (!which.file.is_empty()).then(|| plain(root, &which.file));
    if let Some(file) = file.as_ref().filter(|f| !f.is_file()) {
        return Err(format!("{} doesn't exist.", file.display()).into());
    }
    let folder = file.as_ref().map_or_else(|| plain(root, &which.folder), |f| tests_folder(f, root));
    let near = file.clone().unwrap_or_else(|| folder.join("x"));
    let environment = setup::environment_near(&near, root).or_else(|| setup::environment_to_use(root, python));
    let mut launch = start(find_python(environment.as_deref(), python)?, &folder);
    launch.args = vec!["-m".into(), "pytest".into()];
    launch.args.extend(args);
    launch.args.extend(to_test(which, only, file.as_deref(), &folder));
    let line = Launch {
        program: "python".into(),
        ..launch.clone()
    };
    launch.once = Some(shown(&line));
    let scratch = Scratch::new(only).map_err(|e| format!("CodeCraft couldn't make a folder for the results: {e}"))?;
    launch.args.splice(2..2, ["-p".into(), "codecraft_pytest".into()]);
    // First, as this starts with no variables at all.
    shells::activate(&mut launch, environment.as_deref());
    launch.set.push(("CODECRAFT_RESULTS".to_owned(), scratch.results().into()));
    if !only.is_empty() {
        launch.set.push(("CODECRAFT_ONLY".to_owned(), scratch.only().into()));
    }
    let roots = if folder == root { vec![root] } else { vec![&folder, root] };
    python_path(&mut launch, &roots, Some(&scratch.0));
    let hints = vec![("No module named pytest", no_pytest(&folder, &launch.program))];
    Ok(Prepared {
        scratch: Some(scratch),
        ..Prepared::new(launch, hints)
    })
}

/// What to test, for pytest: files, or a class or test in one.
fn to_test(which: &Tests, only: &[Only], file: Option<&Path>, folder: &Path) -> Vec<OsString> {
    let short = |path: &Path| path.strip_prefix(folder).unwrap_or(path).as_os_str().to_owned();
    if !only.is_empty() {
        let mut files: Vec<OsString> = only.iter().map(|o| short(&o.0)).collect();
        files.sort();
        files.dedup();
        // Without them it looks through all tests, and still only runs the right ones.
        let fits = files.iter().map(|f| f.len() + 3).sum::<usize>() < MAX_ARGS;
        return if fits { files } else { Vec::new() };
    }
    let Some(mut test) = file.map(short) else { return Vec::new() };
    for name in &which.names {
        test.push(format!("::{name}"));
    }
    vec![test]
}

/// What to say when pytest isn't there.
fn no_pytest(folder: &Path, python: &Path) -> String {
    let has = |name: &str| folder.join(name).is_file();
    let add = match () {
        () if has("uv.lock") => "uv add --dev pytest".to_owned(),
        () if has("poetry.lock") => "poetry add --group dev pytest".to_owned(),
        () if has("Pipfile") => "pipenv install --dev pytest".to_owned(),
        () => format!("& \"{}\" -m pip install pytest", python.display()),
    };
    format!("pytest isn't installed for this project. Run this in the Terminal window first: {add}")
}

/// The Python of an environment, or else the one of this computer. Never Windows' shortcut to the Store.
fn find_python(environment: Option<&Path>, python: Option<&Path>) -> Result<PathBuf, Failure> {
    let own = environment.map(setup::python_in).filter(|p| p.is_file());
    own.or_else(|| python.map(Path::to_path_buf))
        .or_else(setup::python)
        .ok_or_else(|| missing("Python isn't installed, or CodeCraft can't find it.", PYTHON))
}

fn find_node() -> Result<PathBuf, Failure> {
    on_path("node").ok_or_else(|| missing("Node.js isn't installed, or it isn't on the PATH.", NODE))
}

fn start(program: PathBuf, folder: &Path) -> Launch {
    Launch {
        program,
        folder: folder.to_path_buf(),
        ..Launch::default()
    }
}

fn node_file(path: &Path, kind: Kind, args: Vec<OsString>, root: &Path) -> Result<Prepared, Failure> {
    let node = find_node()?;
    let near = path.parent().unwrap_or(root);
    let package = near.ancestors().take_while(|f| f.starts_with(root)).find(|f| f.join("package.json").is_file());
    let mut launch = start(node.clone(), package.unwrap_or(root));
    let mut hints = Vec::new();
    if kind != Kind::JavaScript {
        let version = setup::output(&node, &["--version"]).unwrap_or_default();
        let way = typescript(path, kind, &version)?;
        if !matches!(way, Way::Tool(_)) {
            let text = "Node.js only leaves out the types. Code with enums and the like needs tsx: npm install -D tsx";
            hints.push(("ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX", text.to_owned()));
        }
        launch.args.extend(way.args());
    }
    launch.args.push(path.into());
    launch.args.extend(args);
    if let Some(hint) = package.and_then(|p| not_installed(p, manager(p))) {
        hints.push(("Cannot find", hint));
    }
    Ok(Prepared::new(launch, hints))
}

/// How to run TypeScript with Node.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// A script of the project around it: tsx or ts-node.
    Tool(PathBuf),
    /// Node does it, when asked to.
    Flag,
    Plain,
}

impl Way {
    fn args(self) -> Option<OsString> {
        match self {
            Way::Tool(script) => Some(script.into()),
            Way::Flag => Some("--experimental-strip-types".into()),
            Way::Plain => None,
        }
    }
}

fn typescript(path: &Path, kind: Kind, version: &str) -> Result<Way, Failure> {
    let mut numbers = version.trim_start_matches('v').split('.').map_while(|n| n.parse::<u32>().ok());
    let (major, minor) = (numbers.next().unwrap_or_default(), numbers.next().unwrap_or_default());
    let own = match (major, minor) {
        (24.., _) | (23, 6..) | (22, 18..) => Some(Way::Plain),
        (23, _) | (22, 6..) => Some(Way::Flag),
        _ => None,
    };
    let own = own.filter(|_| kind == Kind::TypeScript);
    if let Some(tsx) = tool(path, "tsx", "tsx") {
        return Ok(Way::Tool(tsx));
    }
    // It has another script for modules, which breaks with newer versions of Node.
    let module = is_module(path);
    let ts_node = tool(path, "ts-node", if module { "ts-node-esm" } else { "ts-node" });
    if let Some(ts_node) = ts_node.filter(|_| !module || own.is_none()) {
        return Ok(Way::Tool(ts_node));
    }
    own.ok_or_else(|| {
        let end = path.extension().unwrap_or_default().to_string_lossy();
        let why = match kind {
            Kind::Tags => format!("Node.js can't run .{end} files. Add"),
            _ => format!(
                "Node.js {} can't run TypeScript. Version 22.18 and newer can. Or add",
                version.trim_start_matches('v')
            ),
        };
        format!("{why} tsx to the project: npm install -D tsx").into()
    })
}

/// The script of a command that the project has installed at or above a file.
fn tool(path: &Path, package: &str, command: &str) -> Option<PathBuf> {
    let mut folders = path.ancestors().skip(1).map(|f| f.join("node_modules").join(package));
    let folder = folders.find(|f| f.join("package.json").is_file())?;
    let bin = &read(&folder.join("package.json"))?["bin"];
    let script = bin.as_str().or_else(|| bin[command].as_str())?;
    Some(folder.join(script).components().collect()).filter(|s: &PathBuf| s.is_file())
}

/// Whether Node reads a TypeScript file as a module.
fn is_module(path: &Path) -> bool {
    let end = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let package = || path.ancestors().skip(1).map(|f| f.join("package.json")).find(|f| f.is_file());
    end == "mts" || (end != "cts" && package().and_then(|p| read(&p)).is_some_and(|p| p["type"] == "module"))
}

fn read(package: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(package).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// The package manager of the project: what the lock file is from, at or above `folder`.
fn manager(folder: &Path) -> &'static str {
    const LOCKS: [(&str, &str); 7] = [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("package-lock.json", "npm"),
        ("npm-shrinkwrap.json", "npm"),
        ("pnpm-workspace.yaml", "pnpm"),
    ];
    for folder in folder.ancestors() {
        if let Some(lock) = LOCKS.iter().find(|l| folder.join(l.0).is_file()) {
            return lock.1;
        }
        // Before anything is installed, only this can say it.
        let package = read(&folder.join("package.json")).unwrap_or_default();
        let named = package["packageManager"].as_str().unwrap_or_default();
        if let Some(name) = ["pnpm", "yarn", "bun", "npm"].into_iter().find(|n| named.starts_with(&format!("{n}@"))) {
            return name;
        }
        if folder.join(".git").exists() {
            break;
        }
    }
    "npm"
}

/// What to say when a package needs others and none are there.
fn not_installed(folder: &Path, manager: &str) -> Option<String> {
    let package = read(&folder.join("package.json"))?;
    let needs = ["dependencies", "devDependencies"]
        .iter()
        .any(|d| package[*d].as_object().is_some_and(|d| !d.is_empty()));
    let there = folder.ancestors().any(|f| f.join("node_modules").is_dir() || f.join(".pnp.cjs").is_file());
    (needs && !there).then(|| format!("The packages of this project aren't installed yet. Run this in the Terminal window first: {manager} install"))
}

fn script(folder: &Path, name: &str, args: Vec<OsString>, root: &Path) -> Result<Prepared, Failure> {
    let file = folder.join("package.json");
    let package = read(&file).ok_or_else(|| Failure::from(format!("{} is missing or has a mistake in it.", file.display())))?;
    if package["scripts"][name].as_str().is_none() {
        return Err(format!("There is no script “{name}” in {}.", file.display()).into());
    }
    let manager = manager(folder);
    let program = match (on_path(manager), manager) {
        (Some(program), _) => program,
        (None, "npm") => return Err(missing("npm isn't installed. It comes with Node.js.", NODE)),
        (None, _) => {
            let get = match manager {
                "pnpm" => ("Get pnpm", "https://pnpm.io/installation"),
                "yarn" => ("Get Yarn", "https://yarnpkg.com/getting-started/install"),
                _ => ("Get Bun", "https://bun.sh/docs/installation"),
            };
            return Err(missing(format!("This project uses {manager}, which isn't installed."), get));
        }
    };
    let mut launch = start(program, folder);
    launch.args = vec!["run".into(), name.into()];
    if manager == "npm" && !args.is_empty() {
        launch.args.push("--".into());
    }
    launch.args.extend(args);
    let line = Launch {
        program: manager.into(),
        ..launch.clone()
    };
    launch.once = Some(shown(&line));
    skip_batch(&mut launch);
    shells::activate(&mut launch, setup::environment(root).as_deref());
    let hints = not_installed(folder, manager).map(|h| ("", h)).into_iter().collect();
    Ok(Prepared::new(launch, hints))
}

fn command(text: &str, args: Vec<OsString>, what: &Setup, root: &Path, python: Option<&Path>) -> Result<Prepared, Failure> {
    let folder = if what.folder.trim().is_empty() {
        root.to_path_buf()
    } else {
        plain(root, &what.folder)
    };
    // A path with spaces in it may be there without quotes.
    let whole = text.trim();
    let mut parts = if !whole.is_empty() && folder.join(whole).is_file() {
        vec![whole.into()]
    } else {
        split(whole)
    };
    if parts.is_empty() {
        return Err(nothing(what));
    }
    let name = parts.remove(0).to_string_lossy().into_owned();
    let environment = setup::environment_to_use(root, python);
    let mut launch = start(PathBuf::new(), &folder);
    shells::activate(&mut launch, environment.as_deref());
    launch.path.extend(
        folder
            .ancestors()
            .take_while(|f| f.starts_with(root))
            .map(|f| f.join("node_modules").join(".bin"))
            .filter(|f| f.is_dir()),
    );
    let is_python = ["python", "python3", "python.exe"].contains(&name.to_ascii_lowercase().as_str());
    launch.program = if is_python {
        find_python(environment.as_deref(), python)?
    } else {
        let found = if name.contains(['/', '\\']) {
            [&folder, root].iter().find_map(|f| program_at(&f.join(&name)))
        } else {
            launch.path.iter().find_map(|f| program_at(&f.join(&name))).or_else(|| {
                let path = std::env::var_os("PATH")?;
                std::env::split_paths(&path)
                    .filter(|f| f.is_absolute())
                    .find_map(|f| program_at(&f.join(&name)))
            })
        };
        found.ok_or_else(|| Failure::from(format!("“{name}” wasn't found. Check the spelling, or install it.")))?
    };
    launch.args = parts;
    launch.args.extend(args);
    let line = Launch {
        program: name.into(),
        ..launch.clone()
    };
    launch.once = Some(shown(&line));
    skip_batch(&mut launch);
    Ok(Prepared::new(launch, Vec::new()))
}

/// The program at a path, which may leave out how its name ends.
fn program_at(path: &Path) -> Option<PathBuf> {
    let plain: PathBuf = path.components().collect();
    if !cfg!(windows) {
        return Some(plain).filter(|p| p.is_file());
    }
    let ends = ["exe", "com", "bat", "cmd"];
    let has = plain
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ends.contains(&e.to_ascii_lowercase().as_str()));
    if has && plain.is_file() {
        return Some(plain);
    }
    let with = |end: &&str| {
        let mut name = plain.clone().into_os_string();
        name.push(format!(".{end}"));
        PathBuf::from(name)
    };
    ends.iter().map(with).find(|p| p.is_file())
}

/// Programs from npm start with a batch file. Those change some arguments, and ask whether to stop. So start
/// the script that is in there.
fn skip_batch(launch: &mut Launch) {
    static SCRIPT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"(?i)%(?:~dp0|dp0%)\\?([^"%*\r\n]+\.[cm]?js)\b"#).ok());
    let batch = launch.program.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
    let Some((folder, node)) = launch.program.parent().filter(|_| batch).zip(on_path("node")) else {
        return;
    };
    let text = std::fs::read_to_string(&launch.program).unwrap_or_default();
    let found = SCRIPT.as_ref().and_then(|s| s.captures_iter(&text).last());
    let script = found.map(|f| tidy(&folder.join(&f[1]))).filter(|s| s.is_file());
    if let Some(script) = script {
        launch.args.insert(0, script.into());
        launch.program = node;
    }
}

/// A path without `..` in it.
pub fn tidy(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                tidy.pop();
            }
            part => tidy.push(part),
        }
    }
    tidy
}

/// A program and its arguments, for the user to read.
fn shown(launch: &Launch) -> String {
    let parts = std::iter::once(launch.program.as_os_str()).chain(launch.args.iter().map(OsString::as_os_str));
    let quoted = parts.map(|p| {
        let p = p.to_string_lossy();
        if p.is_empty() || p.contains(' ') {
            format!("\"{p}\"")
        } else {
            p.into_owned()
        }
    });
    quoted.collect::<Vec<_>>().join(" ")
}

/// Cut a line into arguments. Quotes keep spaces, and a backslash only counts before a double quote, as paths
/// are full of them.
fn split(text: &str) -> Vec<OsString> {
    let mut all = Vec::new();
    let mut current: Option<String> = None;
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') && quote != Some('\'') => current.get_or_insert_default().extend(chars.next()),
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                current.get_or_insert_default();
            }
            c if c.is_whitespace() && quote.is_none() => all.extend(current.take().map(OsString::from)),
            c => current.get_or_insert_default().push(c),
        }
    }
    all.extend(current.map(OsString::from));
    all
}

/// The variables in a text, and the first line that isn't one.
pub fn variables(text: &str) -> (Vec<(String, OsString)>, Option<String>) {
    let (mut all, mut wrong) = (Vec::new(), None);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match line.split_once('=').map(|(name, value)| (name.trim(), value.trim())) {
            Some((name, value)) if !name.is_empty() && !line.contains('\0') => all.push((name.to_owned(), value.into())),
            _ => wrong = wrong.or(Some(line.to_owned())),
        }
    }
    (all, wrong)
}

/// The scripts of one `package.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// From the project folder on, and empty for that itself.
    pub folder: String,
    pub scripts: Vec<String>,
}

/// The scripts in the project folder, and in the folders up to two deep in there. This only reads.
pub fn packages(root: &Path) -> Vec<Package> {
    if root.as_os_str().is_empty() {
        return Vec::new();
    }
    let mut folders = vec![root.to_path_buf()];
    let mut from = 0;
    for _ in 0..2 {
        let to = folders.len();
        for i in from..to {
            let inside = setup::folders(&folders[i]).into_iter().filter(|f| {
                let name = setup::name_of(f);
                !name.starts_with('.') && !SKIP.contains(&name.as_str())
            });
            let room = MAX_FOLDERS.saturating_sub(folders.len());
            folders.extend(inside.take(room));
        }
        from = to;
    }
    let mut all: Vec<Package> = folders
        .iter()
        .filter_map(|folder| {
            let package = read(&folder.join("package.json"))?;
            let scripts: Vec<String> = package["scripts"].as_object()?.keys().cloned().collect();
            let folder = folder.strip_prefix(root).ok()?.display().to_string();
            (!scripts.is_empty()).then_some(Package { folder, scripts })
        })
        .collect();
    all.sort_by(|a, b| a.folder.cmp(&b.folder));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Project(PathBuf);

    impl Project {
        fn new(name: &str) -> Project {
            let root = std::env::temp_dir().join(format!("codecraft-launch-{name}-{}", std::process::id()));
            // Nothing above it counts.
            std::fs::create_dir_all(root.join(".git")).unwrap();
            Project(root)
        }

        fn put(&self, name: &str, text: &str) -> PathBuf {
            let path: PathBuf = self.0.join(name).components().collect();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn arguments_keep_spaces_in_quotes_and_backslashes_in_paths() {
        assert_eq!(
            split(r#"--in "C:\my files\a.txt" 'x y'z "" --say \"hi\""#),
            [r"--in", r"C:\my files\a.txt", "x yz", "", "--say", "\"hi\""]
        );
        assert!(split("  ").is_empty());
    }

    #[test]
    fn variables_are_one_on_each_line() {
        let (all, wrong) = variables("PORT = 3000\n\n# not now\nURL=http://x/?a=b\noops\n=1");
        assert_eq!(all, [("PORT".to_owned(), "3000".into()), ("URL".to_owned(), "http://x/?a=b".into())]);
        assert_eq!(wrong.as_deref(), Some("oops"));
    }

    #[test]
    fn typescript_runs_with_what_the_project_and_node_have() {
        let project = Project::new("ts");
        let file = project.put("src/a.ts", "");
        let way = |version| typescript(&file, Kind::TypeScript, version);
        assert_eq!(way("v24.19.0"), Ok(Way::Plain));
        assert_eq!(way("v22.18.0"), Ok(Way::Plain));
        assert_eq!(way("v22.10.0"), Ok(Way::Flag));
        assert_eq!(
            way("v20.11.1").unwrap_err().why,
            "Node.js 20.11.1 can't run TypeScript. Version 22.18 and newer can. Or add tsx to the project: npm install -D tsx"
        );
        let tags = typescript(&project.0.join("a.tsx"), Kind::Tags, "v24.0.0").unwrap_err();
        assert_eq!(tags.why, "Node.js can't run .tsx files. Add tsx to the project: npm install -D tsx");
        project.put(
            "node_modules/ts-node/package.json",
            r#"{"bin": {"ts-node": "dist/bin.js", "ts-node-esm": "dist/esm.js"}}"#,
        );
        let ts_node = project.put("node_modules/ts-node/dist/bin.js", "");
        project.put("node_modules/ts-node/dist/esm.js", "");
        assert_eq!(way("v24.0.0"), Ok(Way::Tool(ts_node)));
        project.put("package.json", r#"{"type": "module"}"#);
        assert_eq!(way("v24.0.0"), Ok(Way::Plain));
        project.put("node_modules/tsx/package.json", r#"{"bin": "./dist/cli.mjs"}"#);
        let tsx = project.put("node_modules/tsx/dist/cli.mjs", "");
        assert_eq!(way("v20.0.0"), Ok(Way::Tool(tsx)));
    }

    #[test]
    fn the_lock_file_says_which_package_manager_to_use() {
        let project = Project::new("locks");
        let web = project.0.join("web");
        assert_eq!(manager(&web), "npm");
        project.put("package.json", r#"{"packageManager": "bun@1.2.0"}"#);
        assert_eq!(manager(&web), "bun");
        project.put("yarn.lock", "");
        assert_eq!(manager(&web), "yarn");
        project.put("web/pnpm-lock.yaml", "");
        assert_eq!((manager(&web), manager(&project.0)), ("pnpm", "yarn"));
    }

    #[test]
    fn scripts_are_found_in_the_order_of_the_file() {
        let project = Project::new("scripts");
        project.put("package.json", "\u{feff}{\"scripts\": {\"dev\": \"vite\", \"build\": \"tsc\"}}");
        project.put("apps/web/package.json", r#"{"scripts": {"start": "x"}}"#);
        project.put("apps/web/deep/package.json", r#"{"scripts": {"start": "x"}}"#);
        project.put("node_modules/a/package.json", r#"{"scripts": {"start": "x"}}"#);
        project.put("broken/package.json", "{");
        let package = |folder: &str, scripts: &[&str]| Package {
            folder: folder.replace('/', std::path::MAIN_SEPARATOR_STR),
            scripts: scripts.iter().map(|s| (*s).to_owned()).collect(),
        };
        assert_eq!(packages(&project.0), [package("", &["dev", "build"]), package("apps/web", &["start"])]);
        assert!(packages(Path::new("")).is_empty());
    }

    #[test]
    fn what_is_missing_is_said() {
        let project = Project::new("missing");
        project.put("package.json", r#"{"scripts": {"dev": "vite"}, "devDependencies": {"vite": "7"}}"#);
        project.put("page.html", "");
        let why = |what: What| prepare(&Setup::new("x", what), &project.0, None).map(|_| ()).unwrap_err().why;
        assert!(why(What::File("gone.py".into())).ends_with("gone.py doesn't exist."));
        assert!(why(What::File("page.html".into())).starts_with("page.html can't run by itself."));
        assert!(why(What::Command("no-such-program-here --x".into())).starts_with("“no-such-program-here” wasn't found."));
        assert_eq!(why(What::Command(" ".into())), "“x” has nothing to run yet.");
        let script = |name: &str| What::Script {
            folder: String::new(),
            name: name.to_owned(),
        };
        assert!(why(script("build")).starts_with("There is no script “build” in "));
        assert!(not_installed(&project.0, "pnpm").unwrap().ends_with("pnpm install"));
        std::fs::create_dir(project.0.join("node_modules")).unwrap();
        assert_eq!(not_installed(&project.0, "pnpm"), None);
        let mut away = Setup::new("x", script("dev"));
        away.folder = "nowhere".into();
        assert!(prepare(&away, &project.0, None).unwrap_err().why.ends_with("nowhere doesn't exist."));
    }

    #[test]
    #[cfg(windows)]
    fn batch_files_from_npm_are_left_out() {
        let project = Project::new("batch");
        let text = "IF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=node\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\..\\vite\\bin\\vite.js\" %*\r\n";
        project.put("node_modules/.bin/vite.cmd", text);
        let script = project.put("node_modules/vite/bin/vite.js", "");
        let mut vite = Setup::new("x", What::Command("vite --open".into()));
        vite.args = "--port 3000".into();
        let launch = prepare(&vite, &project.0, None).unwrap().launch;
        assert_eq!(launch.program, on_path("node").unwrap());
        assert_eq!(launch.args, [script.as_os_str(), "--open".as_ref(), "--port".as_ref(), "3000".as_ref()]);
        assert_eq!(launch.once.as_deref(), Some("vite --open --port 3000"));
        // Any other batch file runs as it is.
        let own = project.put("tools/go.bat", "@echo off");
        let launch = prepare(&Setup::new("x", What::Command("tools/go".into())), &project.0, None).unwrap().launch;
        assert_eq!(launch.program, own);
    }

    #[test]
    fn tests_run_from_the_python_project_around_them() {
        let project = Project::new("tests");
        let python = if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" };
        project.put("api/.venv/pyvenv.cfg", "");
        project.put(&format!("api/.venv/{python}"), "");
        let file = project.put("api/tests/unit/test_cart.py", "");
        let files = [&file, &project.put("tools/check_test.py", ""), &project.put("api/cart.py", "")];
        assert_eq!(suites(files.into_iter().map(PathBuf::as_path), &project.0), ["", "api"]);
        let which = Tests {
            file: file.display().to_string(),
            names: vec!["TestCart".to_owned(), "test_add".to_owned()],
            ..Tests::default()
        };
        assert_eq!(which.title(), "test_add");
        let ready = |only: Vec<Only>| prepare(&Setup::new("x", What::Tests(which.clone(), only)), &project.0, None).unwrap();
        let one = ready(Vec::new());
        let test: PathBuf = ["tests", "unit", "test_cart.py::TestCart::test_add"].iter().collect();
        assert_eq!(one.launch.folder, project.0.join("api"));
        assert_eq!(
            one.launch.args[1..],
            ["pytest".as_ref(), "-p".as_ref(), "codecraft_pytest".as_ref(), test.as_os_str()]
        );
        assert_eq!(one.launch.once, Some(format!("python -m pytest {}", test.display())));
        assert!(one.launch.set.iter().any(|s| s.0 == "CODECRAFT_RESULTS"));
        let scratch = one.scratch.as_ref().unwrap().0.clone();
        assert!(scratch.join("codecraft_pytest.py").is_file());
        drop(one);
        assert!(!scratch.exists());
        // Only the failed ones, which the reporter picks out.
        let some = ready(vec![(file.clone(), "test_a[1]".to_owned()), (file.clone(), "test_a[2]".to_owned())]);
        assert_eq!(some.launch.args.len(), 5);
        assert!(std::fs::read_to_string(some.scratch.as_ref().unwrap().only()).unwrap().contains("test_a[2]"));
    }

    #[test]
    fn test_files_are_known_by_their_names() {
        let is = |name: &str| has_tests(Path::new(name));
        assert!(is("a/test_cart.py") && is("cart_test.py") && is("shop/tests.py"));
        assert!(!is("tests/cart.py") && !is("latest.py") && !is("test_cart.txt") && !is("conftest.py"));
    }

    #[test]
    fn files_run_with_their_own_environment_and_folder() {
        let project = Project::new("files");
        let python = if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" };
        for folder in ["api", "ml"] {
            project.put(&format!("{folder}/.venv/pyvenv.cfg"), "");
            project.put(&format!("{folder}/.venv/{python}"), "");
        }
        let file = project.put("ml/train/run.py", "");
        let mut run = Setup::file(&file);
        run.env = "PYTHONPATH=mine".into();
        let launch = prepare(&run, &project.0, None).unwrap().launch;
        assert!(launch.program.starts_with(project.0.join("ml").join(".venv")));
        assert_eq!(
            (launch.folder.as_path(), &launch.args[0]),
            (file.parent().unwrap(), &file.clone().into_os_string())
        );
        assert_eq!(launch.set.iter().rfind(|s| s.0 == "PYTHONPATH").unwrap().1, "mine");
    }
}
