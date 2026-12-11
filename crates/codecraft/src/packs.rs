//! Language packs: a folder with a `pack.json`, and an `icon.svg` if it likes. Some come with CodeCraft, the others
//! are in `languages` in the settings folder. Never in a project, as a pack can name programs to run. They are read
//! as the app starts, and again on "Reload language packs". See `LANGUAGE-PACKS.md`.

use std::path::Path;
use std::sync::{PoisonError, RwLock};

use codecraft_syntax::{Grammar, Lang, PackLang, set_packs};
use serde_json::{Value, json};

use crate::download::{self, Program};
use crate::setup::{self, GoTool, Package};

/// A pack that comes with CodeCraft.
struct Bundled {
    manifest: &'static str,
    /// What CodeCraft installs for its programs.
    installs: Installable,
    /// Its other files, by name.
    files: &'static [(&'static str, &'static [u8])],
}

const BUILT_IN: &[Bundled] = &[
    Bundled {
        manifest: include_str!("../packs/yaml/pack.json"),
        installs: Installable {
            server: Some(Installs {
                how: How::Npm(&setup::YAML),
                about: "yaml-language-server from npm, 17 MB",
            }),
            ..Installable::NONE
        },
        files: &[],
    },
    Bundled {
        manifest: include_str!("../packs/go/pack.json"),
        installs: Installable {
            server: Some(Installs {
                how: How::Go(&setup::GOPLS),
                about: "gopls 0.25.0, and Go 1.27.5 first if you have none (79 MB)",
            }),
            formatter: Some(Installs {
                how: How::Download(&download::GOFMT),
                about: "gofmt, which comes with that Go",
            }),
            ..Installable::NONE
        },
        files: &[
            ("grammar.wasm", include_bytes!("../packs/go/grammar.wasm")),
            ("highlights.scm", include_bytes!("../packs/go/highlights.scm")),
            ("outline.scm", include_bytes!("../packs/go/outline.scm")),
            ("snippets.json", include_bytes!("../packs/go/snippets.json")),
        ],
    },
    Bundled {
        manifest: include_str!("../packs/c/pack.json"),
        installs: Installable {
            server: Some(Installs {
                how: How::Download(&download::CLANGD),
                about: "clangd 23.1.0 from GitHub, 30 MB",
            }),
            formatter: Some(Installs {
                how: How::Download(&download::CLANG_FORMAT),
                about: "clang-format 23.1.5 from PyPI, 2 MB",
            }),
            linter: None,
        },
        files: &[],
    },
    Bundled {
        manifest: include_str!("../packs/shell/pack.json"),
        installs: Installable {
            server: Some(Installs {
                how: How::Npm(&setup::SHELL),
                about: "bash-language-server from npm, 36 packages",
            }),
            formatter: Some(Installs {
                how: How::Download(&download::SHFMT),
                about: "shfmt 3.15.0 from GitHub, 4 MB",
            }),
            linter: Some(Installs {
                how: How::Download(&download::SHELLCHECK),
                about: "shellcheck 0.12.0 from GitHub, 2 MB",
            }),
        },
        files: &[],
    },
];
/// Where the user's packs are, in the settings folder.
const FOLDER: &str = "languages";
const MANIFEST: &str = "pack.json";
const ICON: &str = "icon.svg";
/// The version of the format that is read.
const FORMAT: u64 = 1;
/// More than any real pack needs.
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_ICON: u64 = 256 * 1024;
const MAX_PACKS: usize = 64;
const MAX_GRAMMAR: u64 = 8 * 1024 * 1024;
const MAX_QUERY: u64 = 256 * 1024;
const HIGHLIGHTS: &str = "highlights.scm";
const OUTLINE: &str = "outline.scm";
const MAX_SERVERS: usize = 4;
const MAX_SNIPPETS: u64 = 1024 * 1024;

pub struct Pack {
    pub lang: Lang,
    /// What its own icon is known as, and the picture.
    pub icon: Option<(&'static str, &'static [u8])>,
    /// The text of its snippets file.
    pub snippets: Option<String>,
}

/// What a program of a pack is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Takes a file as text and gives it back formatted.
    Formatter,
    /// A language server.
    Server,
    /// Takes a file and writes one line for each mistake.
    Linter,
}

/// One program that a pack names.
pub struct Tool {
    pub lang: Lang,
    pub role: Role,
    /// What it is called in the app: the language, with the program for all but its first server.
    pub name: &'static str,
    /// Looked for on `PATH`.
    pub program: &'static str,
    /// `{file}` in one stands for the path of the file.
    pub args: &'static [String],
    /// Where to get it.
    pub get: &'static str,
    /// What it does, for the Languages page.
    pub finds: &'static str,
    /// What CodeCraft installs in one click. Only for packs that come with it.
    pub installs: Option<Installs>,
    /// What a server calls the language.
    pub language: &'static str,
    pub options: Value,
    pub settings: Value,
    /// A linter that reads the saved file itself, not the text it is given.
    pub on_save: bool,
}

/// What CodeCraft installs in one click for a pack: its first server, its formatter and its linter.
#[derive(Clone, Copy, Debug)]
struct Installable {
    server: Option<Installs>,
    formatter: Option<Installs>,
    linter: Option<Installs>,
}

impl Installable {
    const NONE: Installable = Installable {
        server: None,
        formatter: None,
        linter: None,
    };
}

/// A program that CodeCraft installs in one click.
#[derive(Clone, Copy, Debug)]
pub struct Installs {
    pub how: How,
    /// What that gets, and from where.
    pub about: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub enum How {
    /// From npm, from a lock file with checksums.
    Npm(&'static Package),
    /// Built from source by the Go that is installed, at a fixed version that Go checks against its checksum database.
    Go(&'static GoTool),
    /// A release that is downloaded from a fixed address and checked against a fixed checksum.
    Download(&'static Program),
}

/// A pack that isn't used, and why.
#[derive(Debug)]
pub struct Broken {
    pub folder: String,
    pub why: String,
}

#[derive(Default)]
struct Loaded {
    packs: Vec<Pack>,
    tools: Vec<Tool>,
    broken: Vec<Broken>,
}

static LOADED: RwLock<Option<&'static Loaded>> = RwLock::new(None);

/// Read the packs, those in the settings folder `dir` too, unless that has happened.
pub fn load(dir: Option<&Path>) {
    let mut loaded = LOADED.write().unwrap_or_else(PoisonError::into_inner);
    if loaded.is_none() {
        *loaded = Some(read_all(dir));
    }
}

/// Read them again. What was read before stays in memory, as parts of it may still be in use.
pub fn reload(dir: Option<&Path>) {
    let mut loaded = LOADED.write().unwrap_or_else(PoisonError::into_inner);
    *loaded = Some(read_all(dir));
}

fn loaded() -> &'static Loaded {
    let known = *LOADED.read().unwrap_or_else(PoisonError::into_inner);
    known.unwrap_or_else(|| {
        load(None);
        loaded()
    })
}

/// How many packs are in use.
pub fn count() -> usize {
    loaded().packs.len()
}

pub fn broken() -> &'static [Broken] {
    &loaded().broken
}

/// The programs of all packs. Each is known by its place here, until the packs are read again.
pub fn tools() -> &'static [Tool] {
    &loaded().tools
}

pub fn tool(n: u16) -> Option<&'static Tool> {
    tools().get(usize::from(n))
}

/// The programs for a language, with their places: formatter first, then the servers, then the linter.
pub fn tools_for(lang: Lang) -> impl Iterator<Item = (u16, &'static Tool)> {
    (0..=u16::MAX).zip(tools()).filter(move |(_, t)| t.lang == lang)
}

/// The first of a language that is for `role`.
pub fn tool_for(lang: Lang, role: Role) -> Option<(u16, &'static Tool)> {
    tools_for(lang).find(|(_, t)| t.role == role)
}

/// Whether a pack has a server for a language.
pub fn has_server(lang: Lang) -> bool {
    tool_for(lang, Role::Server).is_some()
}

pub fn packs() -> &'static [Pack] {
    &loaded().packs
}

/// The languages of the packs, with what is in their snippets files.
pub fn snippets() -> impl Iterator<Item = (Lang, &'static str)> {
    loaded().packs.iter().filter_map(|p| Some((p.lang, p.snippets.as_deref()?)))
}

/// The icon that the pack of a language brings.
pub fn icon(lang: Lang) -> Option<(&'static str, &'static [u8])> {
    loaded().packs.iter().find(|p| p.lang == lang)?.icon
}

/// What `pack.json` says.
#[derive(Debug)]
struct Definition {
    name: String,
    extensions: Vec<String>,
    files: Vec<String>,
    comment: Option<String>,
    block_comment: Option<(String, String)>,
    keys: Option<String>,
    keywords: Vec<String>,
    constants: Vec<String>,
    formatter: Option<ProgramDefinition>,
    servers: Vec<ProgramDefinition>,
    linter: Option<ProgramDefinition>,
    grammar: Option<GrammarSpec>,
    /// The files of the grammar, once they are read.
    grammar_files: Option<GrammarFiles>,
    /// The name of its snippets file, and then what is in it.
    snippets: Option<String>,
    snippets_text: Option<String>,
    /// Never read from `pack.json`.
    installs: Installable,
}

/// What `pack.json` says about a grammar: the names of its files.
#[derive(Debug)]
struct GrammarSpec {
    file: String,
    /// What it is called inside the file.
    name: String,
    highlights: Option<String>,
    outline: Option<String>,
}

#[derive(Debug)]
struct GrammarFiles {
    wasm: Vec<u8>,
    highlights: String,
    outline: String,
}

/// A server, formatter or linter. The last three only matter for some of them.
#[derive(Debug)]
struct ProgramDefinition {
    program: String,
    args: Vec<String>,
    get: String,
    language: String,
    note: String,
    options: Value,
    settings: Value,
    on_save: bool,
}

type Found = (Definition, Option<Vec<u8>>);

fn read_all(dir: Option<&Path>) -> &'static Loaded {
    let (found, broken) = gather(dir);
    let (langs, rest): (Vec<_>, Vec<_>) = found.into_iter().map(language).unzip();
    let mut loaded = Loaded { broken, ..Loaded::default() };
    for (lang, (pack, icon)) in set_packs(langs).into_iter().zip(rest) {
        if let Some(lang) = lang {
            add(&mut loaded, lang, pack, icon);
        }
    }
    Box::leak(Box::new(loaded))
}

/// The packs that can be used, and the user's ones that can't.
fn gather(dir: Option<&Path>) -> (Vec<Found>, Vec<Broken>) {
    let mut folders: Vec<_> = dir.map(|d| setup::folders(&d.join(FOLDER))).unwrap_or_default();
    folders.truncate(MAX_PACKS);
    let (mut found, mut broken) = (Vec::<Found>::new(), Vec::new());
    for folder in folders {
        let pack = read(&folder).and_then(|(pack, icon)| clash(&pack, &found).map_or(Ok((pack, icon)), Err));
        match pack {
            Ok(pack) => found.push(pack),
            Err(why) => broken.push(Broken {
                folder: setup::name_of(&folder),
                why,
            }),
        }
    }
    // The user's packs come first, so that they can take the place of one that comes with CodeCraft.
    for bundled in BUILT_IN {
        match bundled_pack(bundled) {
            Ok(pack) if clash(&pack, &found).is_none() => found.push((pack, None)),
            Ok(_) => {}
            Err(why) => broken.push(Broken {
                folder: "CodeCraft".to_owned(),
                why,
            }),
        }
    }
    (found, broken)
}

fn bundled_pack(bundled: &Bundled) -> Result<Definition, String> {
    let mut pack = parse(bundled.manifest)?;
    pack.installs = bundled.installs;
    let find = |name: &str, _: u64| Ok(bundled.files.iter().find(|f| f.0 == name).map(|f| f.1.to_vec()));
    pack.read_grammar(find)?;
    pack.read_snippets(find)?;
    Ok(pack)
}

/// Why a pack can't be used next to CodeCraft's own languages and the packs before it.
fn clash(pack: &Definition, before: &[Found]) -> Option<String> {
    let taken = |name: &str| Lang::built_in(Path::new(name)) != Lang::Plain;
    let languages = [
        "TypeScript",
        "JavaScript",
        "Python",
        "Rust",
        "TOML",
        "JSON",
        "Markdown",
        "HTML",
        "CSS",
        "SCSS",
        "Less",
        "XML",
    ];
    let servers = ["TypeScript and JavaScript", "HTML, CSS and JSON", "ESLint and Prettier", "Ruff", "Plain text"];
    let same_name = |n: &str| n.eq_ignore_ascii_case(&pack.name);
    if languages.iter().chain(&servers).any(|n| same_name(n)) || before.iter().any(|(p, _)| same_name(&p.name)) {
        return Some(format!("There is already a language called {}.", pack.name));
    }
    let extension = pack
        .extensions
        .iter()
        .find(|e| taken(&format!("x.{e}")) || before.iter().any(|(p, _)| p.extensions.contains(e)));
    if let Some(extension) = extension {
        return Some(format!(".{extension} files already have a language."));
    }
    let file = pack.files.iter().find(|f| taken(f) || before.iter().any(|(p, _)| p.files.contains(f)));
    file.map(|file| format!("{file} already has a language."))
}

/// A pack in a folder of the user.
fn read(folder: &Path) -> Result<Found, String> {
    let manifest = bytes(&folder.join(MANIFEST), MAX_MANIFEST)?.ok_or_else(|| format!("There is no {MANIFEST} in it."))?;
    let text = String::from_utf8(manifest).map_err(|_| format!("{MANIFEST} isn't UTF-8 text."))?;
    // Notepad may put a mark at the start.
    let mut pack = parse(text.trim_start_matches('\u{feff}'))?;
    pack.read_grammar(|name, max| bytes(&folder.join(name), max))?;
    pack.read_snippets(|name, max| bytes(&folder.join(name), max))?;
    Ok((pack, bytes(&folder.join(ICON), MAX_ICON)?))
}

/// A file of at most `max` bytes. `None` when there is none.
fn bytes(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Ok(about) = path.metadata() else { return Ok(None) };
    if about.len() > max {
        return Err(format!("{name} is larger than {} KB.", max / 1024));
    }
    std::fs::read(path).map(Some).map_err(|e| format!("{name} can't be read: {e}."))
}

impl Definition {
    /// Read the snippets file it names with `read`, as for the grammar.
    fn read_snippets(&mut self, read: impl Fn(&str, u64) -> Result<Option<Vec<u8>>, String>) -> Result<(), String> {
        let Some(file) = &self.snippets else { return Ok(()) };
        let bytes = read(file, MAX_SNIPPETS)?.ok_or_else(|| format!("There is no {file} in it."))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{file} isn't UTF-8 text."))?;
        self.snippets_text = Some(text);
        Ok(())
    }

    /// Read the files of the grammar with `read`, which gives a file of at most so many bytes, or nothing.
    fn read_grammar(&mut self, read: impl Fn(&str, u64) -> Result<Option<Vec<u8>>, String>) -> Result<(), String> {
        let Some(spec) = &self.grammar else { return Ok(()) };
        let wasm = read(&spec.file, MAX_GRAMMAR)?.ok_or_else(|| format!("There is no {} in it.", spec.file))?;
        if !wasm.starts_with(b"\0asm") {
            return Err(format!("{} isn't a WebAssembly file.", spec.file));
        }
        // A query that isn't named may be left out. One that is named has to be there.
        let query = |named: &Option<String>, default: &str| {
            let file = named.as_deref().unwrap_or(default);
            match read(file, MAX_QUERY)? {
                Some(bytes) => String::from_utf8(bytes).map_err(|_| format!("{file} isn't UTF-8 text.")),
                None if named.is_some() => Err(format!("There is no {file} in it.")),
                None => Ok(String::new()),
            }
        };
        let (highlights, outline) = (query(&spec.highlights, HIGHLIGHTS)?, query(&spec.outline, OUTLINE)?);
        self.grammar_files = Some(GrammarFiles { wasm, highlights, outline });
        Ok(())
    }
}

fn parse(text: &str) -> Result<Definition, String> {
    let all: Value = serde_json::from_str(text).map_err(|e| format!("{MANIFEST} isn't right: {e}."))?;
    match all["format"].as_u64() {
        Some(FORMAT) => {}
        Some(n) if n > FORMAT => return Err("It needs a newer CodeCraft.".to_owned()),
        _ => return Err(format!("It needs \"format\": {FORMAT}.")),
    }
    let name = word(&all, "name")?.ok_or("It needs a \"name\".")?;
    if name.chars().count() > 40 {
        return Err("Its \"name\" is longer than 40 letters.".to_owned());
    }
    let endings = |key| Ok::<_, String>(words(&all, key)?.into_iter().map(|e| e.trim_start_matches('.').to_lowercase()));
    let extensions: Vec<String> = endings("extensions")?.collect();
    let files: Vec<String> = words(&all, "files")?.into_iter().map(|f| f.to_lowercase()).collect();
    // A file such as `.bashrc` keeps its dot, so only endings lose it.
    if extensions.is_empty() && files.is_empty() {
        return Err("It needs \"extensions\" or \"files\".".to_owned());
    }
    if extensions.iter().chain(&files).any(|f| f.is_empty() || f.contains(['/', '\\'])) {
        return Err("\"extensions\" and \"files\" are names, not paths.".to_owned());
    }
    let block_comment = match words(&all, "block_comment")?.as_slice() {
        [] => None,
        [open, close] => Some((open.clone(), close.clone())),
        _ => return Err("\"block_comment\" is a start and an end.".to_owned()),
    };
    let one = |key: &str| match &all[key] {
        Value::Null => Ok(None),
        program => parse_program(program, key, &name).map(Some),
    };
    Ok(Definition {
        comment: word(&all, "comment")?,
        keys: word(&all, "keys")?,
        keywords: words(&all, "keywords")?,
        constants: words(&all, "constants")?,
        formatter: one("formatter")?,
        servers: parse_servers(&all, &name)?,
        linter: one("linter")?,
        grammar: parse_grammar(&all, &name)?,
        grammar_files: None,
        snippets: file_name(&all, "snippets")?,
        snippets_text: None,
        name,
        extensions,
        files,
        block_comment,
        installs: Installable::NONE,
    })
}

/// A name of a file next to `pack.json`.
fn file_name(from: &Value, key: &str) -> Result<Option<String>, String> {
    match word(from, key)? {
        Some(name) if name.contains(['/', '\\', ':']) || name.starts_with('.') => {
            Err(format!("\"{key}\" is the name of a file next to {MANIFEST}, not a path."))
        }
        name => Ok(name),
    }
}

fn parse_grammar(all: &Value, pack: &str) -> Result<Option<GrammarSpec>, String> {
    let from = &all["grammar"];
    match from {
        Value::Null => return Ok(None),
        Value::Object(_) => {}
        _ => return Err("\"grammar\" is a list of names and values in { }.".to_owned()),
    }
    let file = file_name(from, "file")?.ok_or("Its grammar needs a \"file\".")?;
    // The name the grammar exports its parser with, as in `tree_sitter_go`.
    let default: String = pack.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let name = word(from, "name")?.unwrap_or(default);
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("The \"name\" of a grammar has letters, digits and _ only.".to_owned());
    }
    Ok(Some(GrammarSpec {
        file,
        name,
        highlights: file_name(from, "highlights")?,
        outline: file_name(from, "outline")?,
    }))
}

/// `server` for one, or `servers` for a list of them.
fn parse_servers(all: &Value, name: &str) -> Result<Vec<ProgramDefinition>, String> {
    let list: Vec<&Value> = match (&all["server"], &all["servers"]) {
        (Value::Null, Value::Null) => Vec::new(),
        (one, Value::Null) => vec![one],
        (Value::Null, Value::Array(list)) => list.iter().collect(),
        (Value::Null, _) => return Err("\"servers\" is a list.".to_owned()),
        _ => return Err("It has both \"server\" and \"servers\".".to_owned()),
    };
    if list.len() > MAX_SERVERS {
        return Err(format!("It has more than {MAX_SERVERS} servers."));
    }
    list.into_iter().map(|server| parse_program(server, "server", name)).collect()
}

fn parse_program(from: &Value, what: &str, name: &str) -> Result<ProgramDefinition, String> {
    let program = word(from, "program")?.ok_or_else(|| format!("Its {what} needs a \"program\"."))?;
    // Only a name to look for on `PATH`: no folder, drive or way up.
    if program.contains(['/', '\\', ':']) || program.starts_with('.') {
        return Err("\"program\" is the name of a program on PATH, not a path.".to_owned());
    }
    let get = word(from, "get")?.ok_or_else(|| format!("Its {what} needs \"get\", where to get it."))?;
    if !get.starts_with("https://") {
        return Err("\"get\" is an address that starts with https://.".to_owned());
    }
    let object = |key: &str| match &from[key] {
        Value::Null => Ok(json!({})),
        value if value.is_object() => Ok(value.clone()),
        _ => Err(format!("\"{key}\" is a list of names and values in {{ }}.")),
    };
    let on_save = match &from["on_save"] {
        Value::Null => false,
        Value::Bool(yes) => *yes,
        _ => return Err("\"on_save\" is true or false.".to_owned()),
    };
    Ok(ProgramDefinition {
        args: words(from, "args")?,
        language: word(from, "language")?.unwrap_or_else(|| name.to_lowercase()),
        note: word(from, "note")?.unwrap_or_default(),
        options: object("options")?,
        settings: object("settings")?,
        program,
        get,
        on_save,
    })
}

/// A text of one line, or nothing.
fn word(from: &Value, key: &str) -> Result<Option<String>, String> {
    match &from[key] {
        Value::Null => Ok(None),
        Value::String(text) if !text.is_empty() && !text.chars().any(char::is_control) => Ok(Some(text.clone())),
        _ => Err(format!("\"{key}\" is a text of one line.")),
    }
}

/// A list of such texts, or nothing.
fn words(from: &Value, key: &str) -> Result<Vec<String>, String> {
    let wrong = || format!("\"{key}\" is a list of texts.");
    match &from[key] {
        Value::Null => Ok(Vec::new()),
        Value::Array(all) => all
            .iter()
            .map(|v| v.as_str().filter(|t| !t.is_empty() && !t.contains('\0')).map(str::to_owned).ok_or_else(wrong))
            .collect(),
        _ => Err(wrong()),
    }
}

/// Keep a text for as long as the app runs.
fn keep(text: String) -> &'static str {
    text.leak()
}

fn keep_all(texts: Vec<String>) -> Vec<&'static str> {
    texts.into_iter().map(keep).collect()
}

/// What the editor needs to know about a pack, and the rest of it.
fn language((mut pack, icon): Found) -> (PackLang, (Definition, Option<Vec<u8>>)) {
    let lang = PackLang {
        name: keep(pack.name.clone()),
        extensions: keep_all(pack.extensions.clone()),
        files: keep_all(std::mem::take(&mut pack.files)),
        line_comment: pack.comment.take().map(keep),
        block_comment: pack.block_comment.take().map(|(open, close)| (keep(open), keep(close))),
        keys: pack.keys.take().map(keep),
        keywords: keep_all(std::mem::take(&mut pack.keywords)),
        constants: keep_all(std::mem::take(&mut pack.constants)),
        grammar: pack.grammar.take().zip(pack.grammar_files.take()).map(|(spec, files)| Grammar {
            name: keep(spec.name),
            wasm: files.wasm.leak(),
            highlights: keep(files.highlights),
            outline: keep(files.outline),
        }),
    };
    (lang, (pack, icon))
}

fn add(loaded: &mut Loaded, lang: Lang, pack: Definition, icon: Option<Vec<u8>>) {
    let files = endings(&pack.extensions);
    let name = keep(pack.name);
    // A reloaded icon needs another name, or the old picture stays.
    let uri = |svg: &[u8]| keep(format!("bytes://packs/{name}-{:p}.svg", svg.as_ptr()));
    let icon = icon.map(|svg| {
        let svg: &'static [u8] = svg.leak();
        (uri(svg), svg)
    });
    loaded.packs.push(Pack {
        lang,
        icon,
        snippets: pack.snippets_text,
    });
    let formatter = pack.formatter.map(|p| (Role::Formatter, p));
    let servers = pack.servers.into_iter().map(|p| (Role::Server, p));
    let linter = pack.linter.map(|p| (Role::Linter, p));
    let mut first = true;
    for (role, program) in formatter.into_iter().chain(servers).chain(linter) {
        let main = role == Role::Server && std::mem::take(&mut first);
        let tool_name = if main { name } else { keep(format!("{name} ({})", program.program)) };
        let finds = match role {
            Role::Formatter => format!("Formats {files} files. {}", program.note),
            Role::Server => format!("Mistakes in {files} files. {}", program.note),
            Role::Linter => format!("Mistakes in {files} files, found by {}. {}", program.program, program.note),
        };
        loaded.tools.push(Tool {
            lang,
            role,
            name: tool_name,
            // Only a pack's first server is one CodeCraft may know how to install.
            installs: match role {
                Role::Server => pack.installs.server.filter(|_| main),
                Role::Formatter => pack.installs.formatter,
                Role::Linter => pack.installs.linter,
            },
            finds: keep(finds.trim_end().to_owned()),
            program: keep(program.program),
            args: program.args.leak(),
            get: keep(program.get),
            language: keep(program.language),
            options: program.options,
            settings: program.settings,
            on_save: program.on_save,
        });
    }
}

/// Such as `.sh and .bash`, for a sentence about files.
fn endings(extensions: &[String]) -> String {
    let files: Vec<String> = extensions.iter().map(|e| format!(".{e}")).collect();
    match files.split_last() {
        None => "its".to_owned(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use codecraft_text::Rope;

    use super::*;

    /// A settings folder with these packs.
    fn folder(name: &str, packs: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("codecraft-packs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (pack, manifest) in packs {
            let folder = dir.join(FOLDER).join(pack);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(MANIFEST), manifest).unwrap();
        }
        dir
    }

    const LUA: &str = r#"{ "format": 1, "name": "Lua", "extensions": [".LUA"], "comment": "--",
        "servers": [{ "program": "lua-language-server", "get": "https://luals.github.io/" }],
        "linter": { "program": "luacheck", "args": ["-"], "get": "https://github.com/mpeterv/luacheck" } }"#;

    fn names(found: &[Found]) -> Vec<&str> {
        found.iter().map(|(pack, _)| pack.name.as_str()).collect()
    }

    #[test]
    fn the_packs_that_come_with_codecraft_are_right() {
        let (found, broken) = gather(None);
        assert!(broken.is_empty(), "{broken:?}");
        assert_eq!(names(&found), ["YAML", "Go", "C and C++", "Shell"]);
        let yaml = &found[0].0;
        assert_eq!((yaml.keys.as_deref(), yaml.servers[0].program.as_str()), (Some(":"), "yaml-language-server"));
        assert!(yaml.installs.server.is_some());
        let one_click = |n: usize| found[n].0.installs.server.map(|i| i.how);
        assert!(
            matches!(one_click(1), Some(How::Go(_))) && matches!(one_click(3), Some(How::Npm(_))),
            "Go and Shell too"
        );
        assert!(matches!(one_click(2), Some(How::Download(_))), "clangd is downloaded");
        let shell = found[3].0.installs;
        assert!(matches!(
            (shell.formatter, shell.linter),
            (Some(Installs { how: How::Download(_), .. }), Some(Installs { how: How::Download(_), .. }))
        ));
        assert!(
            matches!(found[2].0.installs.formatter.map(|i| i.how), Some(How::Download(_))),
            "clang-format too"
        );
        assert!(found[3].0.formatter.is_some() && found[3].0.linter.is_some());
    }

    #[test]
    fn a_pack_in_the_settings_folder_is_read() {
        let dir = folder("read", &[("lua", &format!("\u{feff}{LUA}"))]);
        std::fs::write(dir.join(FOLDER).join("lua").join(ICON), "<svg/>").unwrap();
        let (found, broken) = gather(Some(&dir));
        assert!(broken.is_empty(), "{broken:?}");
        let (lua, icon) = &found[0];
        assert_eq!(lua.extensions, ["lua"]);
        assert_eq!(lua.servers[0].language, "lua");
        assert_eq!(lua.servers[0].settings, json!({}));
        assert!(lua.formatter.is_none() && !lua.linter.as_ref().unwrap().on_save);
        let none = |i: Installable| i.server.is_none() && i.formatter.is_none() && i.linter.is_none();
        assert!(none(lua.installs), "only packs inside CodeCraft are installed");
        assert_eq!(icon.as_deref(), Some(b"<svg/>".as_slice()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pack_of_the_user_takes_the_place_of_one_from_codecraft() {
        let mine = r#"{ "format": 1, "name": "My YAML", "extensions": ["yml"] }"#;
        let dir = folder("own", &[("yaml", mine)]);
        let (found, broken) = gather(Some(&dir));
        assert!(broken.is_empty(), "{broken:?}");
        assert_eq!(names(&found), ["My YAML", "Go", "C and C++", "Shell"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn broken_packs_are_skipped_with_the_reason() {
        let one = |rest: &str| format!(r#"{{ "format": 1, "name": "A", "extensions": ["aa"], {rest} }}"#);
        let program = |rest: &str| format!(r#"{{ "program": "a", "get": "https://a.dev"{rest} }}"#);
        let packs = [
            ("1-text", "not json".to_owned()),
            ("2-newer", r#"{ "format": 2 }"#.to_owned()),
            ("3-nothing", r#"{ "format": 1, "name": "A" }"#.to_owned()),
            ("4-taken", r#"{ "format": 1, "name": "A", "extensions": ["ts"] }"#.to_owned()),
            ("5-name", r#"{ "format": 1, "name": "python", "extensions": ["aa"] }"#.to_owned()),
            ("6-path", one(r#""server": { "program": "..\\run", "get": "https://a.dev" }"#)),
            ("7-address", one(r#""formatter": { "program": "a", "get": "file:///c:/windows" }"#)),
            ("8-both", one(&format!(r#""server": {0}, "servers": [{0}]"#, program("")))),
            ("9-save", one(&format!(r#""linter": {}"#, program(r#", "on_save": 1"#)))),
        ];
        let packs: Vec<(&str, &str)> = packs.iter().map(|(n, m)| (*n, m.as_str())).collect();
        let dir = folder("broken", &packs);
        std::fs::create_dir_all(dir.join(FOLDER).join("a-empty")).unwrap();
        let (found, broken) = gather(Some(&dir));
        assert_eq!(found.len(), BUILT_IN.len());
        let why = |folder: &str| &broken.iter().find(|b| b.folder == folder).unwrap().why;
        assert!(why("1-text").starts_with("pack.json isn't right"));
        assert_eq!(why("2-newer"), "It needs a newer CodeCraft.");
        assert!(why("3-nothing").contains("extensions"));
        assert_eq!(why("4-taken"), ".ts files already have a language.");
        assert!(why("5-name").contains("already a language called"));
        assert!(why("6-path").contains("not a path"));
        assert!(why("7-address").contains("https://"));
        assert!(why("8-both").contains("both"));
        assert!(why("9-save").contains("on_save"));
        assert!(why("a-empty").contains("no pack.json"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_grammar_has_to_be_there_be_webassembly_and_have_names_that_are_not_paths() {
        let grammar = |rest: &str| format!(r#"{{ "format": 1, "name": "A", "extensions": ["aa"], "grammar": {rest} }}"#);
        let packs = [
            ("1-missing", grammar(r#"{ "file": "grammar.wasm" }"#)),
            ("2-text", grammar(r#"{ "file": "text.wasm" }"#)),
            ("3-path", grammar(r#"{ "file": "..\\x.wasm" }"#)),
            ("4-name", grammar(r#"{ "file": "ok.wasm", "name": "go-x" }"#)),
            ("5-list", grammar("3")),
            ("6-query", grammar(r#"{ "file": "ok.wasm", "highlights": "nope.scm" }"#)),
            ("7-file", grammar(r#"{ "name": "x" }"#)),
        ];
        let packs: Vec<(&str, &str)> = packs.iter().map(|(n, m)| (*n, m.as_str())).collect();
        let dir = folder("grammar", &packs);
        std::fs::write(dir.join(FOLDER).join("2-text").join("text.wasm"), "not wasm").unwrap();
        std::fs::write(dir.join(FOLDER).join("6-query").join("ok.wasm"), b"\0asm\x01\0\0\0").unwrap();
        let (found, broken) = gather(Some(&dir));
        assert_eq!(found.len(), BUILT_IN.len());
        let why = |folder: &str| &broken.iter().find(|b| b.folder == folder).unwrap().why;
        assert_eq!(why("1-missing"), "There is no grammar.wasm in it.");
        assert_eq!(why("2-text"), "text.wasm isn't a WebAssembly file.");
        assert!(why("3-path").contains("not a path"));
        assert!(why("4-name").contains("letters, digits and _"));
        assert!(why("5-list").contains("list of names"));
        assert_eq!(why("6-query"), "There is no nope.scm in it.");
        assert!(why("7-file").contains("needs a \"file\""));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_grammar_with_its_queries_is_read_and_the_names_default() {
        let manifest = r#"{ "format": 1, "name": "Lua 5", "extensions": ["lua"], "grammar": { "file": "g.wasm" } }"#;
        let dir = folder("grammar-ok", &[("lua", manifest)]);
        let pack = dir.join(FOLDER).join("lua");
        std::fs::write(pack.join("g.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(pack.join(HIGHLIGHTS), "(comment) @comment").unwrap();
        let (found, broken) = gather(Some(&dir));
        assert!(broken.is_empty(), "{broken:?}");
        let (lua, _) = &found[0];
        assert_eq!(lua.grammar.as_ref().map(|g| g.name.as_str()), Some("lua_5"));
        let files = lua.grammar_files.as_ref().unwrap();
        assert_eq!(
            (files.highlights.as_str(), files.outline.as_str()),
            ("(comment) @comment", ""),
            "an outline query may be left out"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_language_has_its_formatter_server_and_linter_in_that_order() {
        load(None);
        let lang = Lang::from_path(Path::new("run.sh"));
        let tools: Vec<_> = tools_for(lang).map(|(n, t)| (tool(n).unwrap().program, t.role, t.name)).collect();
        assert_eq!(
            tools,
            [
                ("shfmt", Role::Formatter, "Shell (shfmt)"),
                ("bash-language-server", Role::Server, "Shell"),
                ("shellcheck", Role::Linter, "Shell (shellcheck)"),
            ]
        );
        assert_eq!(
            tool_for(lang, Role::Linter).unwrap().1.finds,
            "Mistakes in .sh and .bash files, found by shellcheck."
        );
    }

    const GO: &str = "package main\n\n// Greeter says hello.\ntype Greeter struct {\n\tName string\n}\n\ntype Sayer interface {\n\tSay() string\n}\n\nconst Limit = 3\n\nvar (\n\tfirst = 1\n\tsecond = 2\n)\n\nfunc (g *Greeter) Say() string {\n\tif g.Name == \"\" {\n\t\treturn fmt.Sprintf(\"hi %s\\n\", g.Name)\n\t}\n\treturn \"x\"\n}\n\nfunc main() {\n\tx := 42\n\tprintln(x, true)\n}\n";

    /// The parse of a Go file, finished.
    fn parse_go(text: &Rope) -> codecraft_syntax::Parsed {
        load(None);
        let lang = Lang::from_path(Path::new("main.go"));
        let mut parsed = codecraft_syntax::Parsed::new(lang, text).expect("the grammar of the Go pack loads");
        while !parsed.is_current() {
            parsed.poll(text);
        }
        parsed
    }

    /// The colours of the first line that has `word`, as the words with their kind.
    fn kind_of(parsed: &codecraft_syntax::Parsed, text: &Rope, word: &str) -> Option<codecraft_syntax::Kind> {
        let at = text.to_string().find(word)?;
        let runs = parsed.runs(text, 0..text.len_bytes());
        runs.into_iter().find(|(run, _)| run.contains(&at)).map(|(_, kind)| kind)
    }

    #[test]
    fn go_files_are_coloured_by_their_grammar_and_its_query() {
        use codecraft_syntax::Kind;
        let text = Rope::from_str(GO);
        let parsed = parse_go(&text);
        let kind = |word| kind_of(&parsed, &text, word);
        assert_eq!(kind("package"), Some(Kind::Keyword));
        assert_eq!(kind("// Greeter"), Some(Kind::Comment));
        assert_eq!(kind("Greeter struct"), Some(Kind::Type));
        assert_eq!(kind("string\n}"), Some(Kind::Type));
        assert_eq!(kind("Say() string"), Some(Kind::Function));
        assert_eq!(kind("42"), Some(Kind::Number));
        assert_eq!(kind("true"), Some(Kind::Constant));
        assert_eq!(kind("\"hi"), Some(Kind::String));
        assert_eq!(kind("\\n\""), Some(Kind::Constant), "an escape inside a string");
        assert_eq!(kind("println"), Some(Kind::Function));
        assert_eq!(kind(":="), Some(Kind::Punct));
        let imports = Rope::from_str("package main\n\nimport (\n\t\"fmt\"\n\t\"net/http\"\n)\n\nimport \"os\"\n");
        let parsed = parse_go(&imports);
        for word in ["\"fmt", "\"net", "\"os"] {
            assert_eq!(kind_of(&parsed, &imports, word), Some(Kind::String), "{word}");
        }
    }

    #[test]
    fn go_files_have_an_outline_and_folds_from_their_grammar() {
        let text = Rope::from_str(GO);
        let structure = parse_go(&text).snapshot().structure(&text);
        let outline: Vec<_> = structure.symbols.iter().map(|s| (s.name.as_str(), s.kind, s.depth, s.line)).collect();
        use codecraft_syntax::SymbolKind::{Function, Interface, Method, Struct, Variable};
        assert_eq!(
            outline,
            [
                ("Greeter", Struct, 0, 3),
                ("Sayer", Interface, 0, 7),
                ("Limit", Variable, 0, 11),
                ("first", Variable, 0, 14),
                ("second", Variable, 0, 15),
                ("Say", Method, 0, 18),
                ("main", Function, 0, 25),
            ]
        );
        // The line with the opening bracket stays, and so does the closing one.
        assert_eq!(structure.folds.get(&3), Some(&4));
        assert_eq!(structure.folds.get(&18), Some(&22));
    }

    #[test]
    fn typing_in_a_go_file_keeps_its_colours_and_a_big_file_finishes_over_several_frames() {
        let mut text = Rope::from_str(GO);
        let mut parsed = parse_go(&text);
        let at = text.to_string().find("42").unwrap();
        let (row, column) = (text.byte_to_line(at), at - text.line_to_byte(text.byte_to_line(at)));
        let edit = codecraft_text::TextEdit {
            start: at,
            old_end: at + 2,
            new_end: at + 1,
            start_point: (row, column),
            old_end_point: (row, column + 2),
            new_end_point: (row, column + 1),
            at: text.byte_to_char(at),
            removed: 2,
            added: 1,
        };
        text.remove(text.byte_to_char(at)..text.byte_to_char(at + 2));
        text.insert(text.byte_to_char(at), "4");
        parsed.edit(&[edit], &text);
        while !parsed.is_current() {
            parsed.poll(&text);
        }
        assert_eq!(kind_of(&parsed, &text, "4\n"), Some(codecraft_syntax::Kind::Number));
        let big = Rope::from_str(&GO.repeat(400));
        let mut frames = 0;
        let mut parsed = codecraft_syntax::Parsed::new(Lang::from_path(Path::new("main.go")), &big).unwrap();
        while !parsed.is_current() {
            frames += 1;
            assert!(frames < 4000, "it never finishes");
            parsed.poll(&big);
        }
        assert!(!parsed.runs(&big, 0..200).is_empty());
    }

    #[test]
    fn yaml_files_get_the_pack_that_comes_with_codecraft() {
        load(None);
        let lang = Lang::from_path(Path::new("ci.yml"));
        let (_, server) = tool_for(lang, Role::Server).unwrap();
        assert_eq!((server.name, server.installs.is_some()), ("YAML", true));
        assert_eq!(server.finds.split(". ").next(), Some("Mistakes in .yaml and .yml files"));
    }
}
