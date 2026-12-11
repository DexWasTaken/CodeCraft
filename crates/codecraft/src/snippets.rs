//! Snippets: text with places to fill in, offered in the completion list. The user's are in `snippets` in the
//! settings folder, in the format of VS Code's snippet files, and packs can bring a file of them too. Never from a
//! project. They are only text: nothing in them runs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use codecraft_lsp::{Item, ItemKind};
use codecraft_syntax::Lang;
use serde_json::Value;

use crate::jsonc;
use crate::packs::{self, Broken, Role};
use crate::snippet::Snippet;

/// Where the user's snippets are, in the settings folder.
pub const FOLDER: &str = "snippets";
/// The file whose snippets are for every language.
const ALL: &str = "all";
const MAX_FILE: u64 = 1024 * 1024;
const MAX_FILES: usize = 64;
const MAX_IN_FILE: usize = 2000;

/// Which languages a snippet is for.
#[derive(Clone, Debug, PartialEq)]
enum Scope {
    All,
    Only(Vec<Lang>),
}

#[derive(Debug)]
struct Entry {
    scope: Scope,
    item: Item,
}

#[derive(Debug, Default)]
struct Loaded {
    entries: Vec<Entry>,
    broken: Vec<Broken>,
}

static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

/// Read the snippets, those in the settings folder `dir` too, unless that has happened. After the packs.
pub fn load(dir: Option<&Path>) {
    let mut loaded = LOADED.write().unwrap_or_else(PoisonError::into_inner);
    if loaded.is_none() {
        *loaded = Some(Arc::new(read_all(dir)));
    }
}

/// Read them again, after the packs.
pub fn reload(dir: Option<&Path>) {
    let fresh = Arc::new(read_all(dir));
    *LOADED.write().unwrap_or_else(PoisonError::into_inner) = Some(fresh);
}

fn loaded() -> Arc<Loaded> {
    let known = LOADED.read().unwrap_or_else(PoisonError::into_inner).clone();
    known.unwrap_or_else(|| {
        load(None);
        loaded()
    })
}

/// The snippets for a file in `lang`, as completion items.
pub fn for_lang(lang: Lang) -> Vec<Item> {
    let fits = |e: &&Entry| match &e.scope {
        Scope::All => true,
        Scope::Only(langs) => langs.contains(&lang),
    };
    loaded().entries.iter().filter(fits).map(|e| e.item.clone()).collect()
}

/// How many there are, for every language together.
pub fn count() -> usize {
    loaded().entries.len()
}

/// Files of snippets that were skipped, or that had some that were.
pub fn broken() -> Vec<Broken> {
    loaded()
        .broken
        .iter()
        .map(|b| Broken {
            folder: b.folder.clone(),
            why: b.why.clone(),
        })
        .collect()
}

/// Whether a completion item is one of these, rather than one from a server or the index.
pub fn is_snippet(item: &Item) -> bool {
    item.kind == ItemKind::Snippet && item.raw.is_null()
}

/// What a variable of a snippet stands for, in a file at `path` in `lang`, on `line` (from 0).
pub fn value(name: &str, path: Option<&Path>, lang: Lang, line: usize) -> Option<String> {
    let text = |part: Option<&std::ffi::OsStr>| part.map(|p| p.to_string_lossy().into_owned());
    match name {
        "TM_FILENAME" => text(path?.file_name()),
        "TM_FILENAME_BASE" => text(path?.file_stem()),
        "TM_DIRECTORY" => text(path?.parent().map(Path::as_os_str)),
        "TM_FILEPATH" => text(path.map(Path::as_os_str)),
        "TM_LINE_NUMBER" => Some((line + 1).to_string()),
        "TM_LINE_INDEX" => Some(line.to_string()),
        "LINE_COMMENT" => lang.line_comment().map(str::to_owned),
        "BLOCK_COMMENT_START" => lang.block_comment().map(|b| b.0.to_owned()),
        "BLOCK_COMMENT_END" => lang.block_comment().map(|b| b.1.to_owned()),
        _ => None,
    }
}

fn read_all(dir: Option<&Path>) -> Loaded {
    let mut loaded = Loaded::default();
    for path in dir.map(|d| files(&d.join(FOLDER))).unwrap_or_default() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = scope_of(&path).and_then(|scope| Ok((scope, text(&path)?)));
        match read {
            Ok((scope, text)) => add(&mut loaded, &name, &text, scope.as_ref()),
            Err(why) => loaded.broken.push(Broken { folder: name, why }),
        }
    }
    for (lang, text) in packs::snippets() {
        let name = format!("Snippets of {}", lang.name());
        add(&mut loaded, &name, text, Some(&Scope::Only(vec![lang])));
    }
    loaded
}

/// The snippet files in a folder, in order of their names.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    found.retain(|p| p.is_file() && matches!(extension(p).as_str(), "json" | "code-snippets"));
    found.sort();
    found.truncate(MAX_FILES);
    found
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// The languages of a file, from its name. `None` when each snippet says, as in a `.code-snippets` file.
fn scope_of(path: &Path) -> Result<Option<Scope>, String> {
    if extension(path) == "code-snippets" {
        return Ok(None);
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    if stem.eq_ignore_ascii_case(ALL) {
        return Ok(Some(Scope::All));
    }
    let lang = lang_for(&stem).ok_or_else(|| format!("No language is called “{stem}”. Name the file after one, such as python.json, or all.json."))?;
    Ok(Some(Scope::Only(vec![lang])))
}

fn text(path: &Path) -> Result<String, String> {
    let about = path.metadata().map_err(|e| format!("It can't be read: {e}."))?;
    if about.len() > MAX_FILE {
        return Err(format!("It is larger than {} KB.", MAX_FILE / 1024));
    }
    std::fs::read_to_string(path).map_err(|e| format!("It can't be read as text: {e}."))
}

/// The language a name stands for: VS Code's name for it, an ending of its files, or the name of a pack.
pub fn lang_for(id: &str) -> Option<Lang> {
    let id = id.trim().to_lowercase();
    let known = match id.as_str() {
        "typescript" => Some(Lang::TypeScript),
        "typescriptreact" => Some(Lang::Tsx),
        "javascript" | "javascriptreact" => Some(Lang::JavaScript),
        "python" => Some(Lang::Python),
        "rust" => Some(Lang::Rust),
        "toml" => Some(Lang::Toml),
        "json" | "jsonc" => Some(Lang::Json),
        "markdown" => Some(Lang::Markdown),
        "html" => Some(Lang::Html),
        "css" => Some(Lang::Css),
        "scss" => Some(Lang::Scss),
        "less" => Some(Lang::Less),
        "xml" => Some(Lang::Xml),
        "plaintext" => Some(Lang::Plain),
        _ => None,
    };
    let by_ending = || Some(Lang::from_path(Path::new(&format!("x.{id}")))).filter(|l| *l != Lang::Plain);
    known.or_else(by_ending).or_else(|| {
        packs::packs().iter().map(|p| p.lang).find(|lang| {
            let name = lang.name().to_lowercase();
            let server = packs::tool_for(*lang, Role::Server).map(|t| t.1.language);
            name == id || name.replace(' ', "") == id || server == Some(id.as_str())
        })
    })
}

/// Add the snippets in `text`. Without a `scope`, each snippet names its own languages.
fn add(loaded: &mut Loaded, name: &str, text: &str, scope: Option<&Scope>) {
    match parse(text, scope) {
        Ok((entries, skipped)) => {
            loaded.entries.extend(entries);
            if skipped > 0 {
                let count = if skipped == 1 {
                    "One of its snippets was".to_owned()
                } else {
                    format!("{skipped} of its snippets were")
                };
                let why = format!("{count} skipped. Each needs a \"prefix\" and a \"body\".");
                loaded.broken.push(Broken { folder: name.to_owned(), why });
            }
        }
        Err(why) => loaded.broken.push(Broken { folder: name.to_owned(), why }),
    }
}

/// The snippets of a file, and how many were left out.
fn parse(text: &str, scope: Option<&Scope>) -> Result<(Vec<Entry>, usize), String> {
    let all = jsonc::parse(text).map_err(|e| format!("It isn't right: {e}."))?;
    let Value::Object(all) = all else {
        return Err("It needs to be an object, with a snippet for each name.".to_owned());
    };
    let (mut entries, mut skipped) = (Vec::new(), 0);
    for (name, snippet) in all.iter().take(MAX_IN_FILE) {
        let scope = match scope {
            Some(scope) => scope.clone(),
            None => scope_named(&snippet["scope"]),
        };
        match items(name, snippet) {
            Some(items) => entries.extend(items.into_iter().map(|item| Entry { scope: scope.clone(), item })),
            None => skipped += 1,
        }
    }
    Ok((entries, skipped))
}

/// The languages in `"scope": "javascript,typescript"`. Every language when it is left out.
fn scope_named(scope: &Value) -> Scope {
    match scope.as_str().map(str::trim) {
        None | Some("") => Scope::All,
        Some(ids) => Scope::Only(ids.split(',').filter_map(lang_for).collect()),
    }
}

/// One item for each prefix of a snippet. `None` when it has no prefix or no body.
fn items(name: &str, snippet: &Value) -> Option<Vec<Item>> {
    let prefixes = strings(&snippet["prefix"])?;
    let body = strings(&snippet["body"])?.join("\n");
    if prefixes.is_empty() || body.is_empty() {
        return None;
    }
    let description = snippet["description"].as_str().unwrap_or_default().to_owned();
    let preview = Snippet::parse(&body).text;
    let make = |prefix: String| Item {
        label: prefix.clone(),
        from: name.to_owned(),
        detail: description.clone(),
        docs: format!("```\n{preview}\n```"),
        kind: ItemKind::Snippet,
        // After names that fit as well.
        sort: format!("~{prefix}"),
        filter: prefix,
        text: body.clone(),
        snippet: true,
        ..Item::default()
    };
    Some(prefixes.into_iter().filter(|p| !p.trim().is_empty()).map(make).collect())
}

/// A string, or a list of them.
fn strings(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(one) => Some(vec![one.clone()]),
        Value::Array(list) => list.iter().map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str, scope: Option<&Scope>) -> (Vec<Entry>, usize) {
        parse(text, scope).unwrap_or_default()
    }

    #[test]
    fn a_snippet_has_an_item_for_each_prefix() {
        let text = r#"{
            // Comments are fine.
            "For loop": { "prefix": ["fori", "for"], "body": ["for (let ${1:i} = 0; $1 < $2; $1++) {", "\t$0", "}"], "description": "A loop" },
        }"#;
        let (entries, skipped) = parsed(text, Some(&Scope::All));
        assert_eq!(skipped, 0);
        let labels: Vec<&str> = entries.iter().map(|e| e.item.label.as_str()).collect();
        assert_eq!(labels, ["fori", "for"]);
        let item = &entries[0].item;
        assert_eq!(item.text, "for (let ${1:i} = 0; $1 < $2; $1++) {\n\t$0\n}");
        assert_eq!((item.from.as_str(), item.detail.as_str()), ("For loop", "A loop"));
        assert_eq!(item.docs, "```\nfor (let i = 0; i < ; i++) {\n\t\n}\n```");
        assert!(item.snippet && is_snippet(item));
    }

    #[test]
    fn snippets_without_a_prefix_or_body_are_counted_as_skipped() {
        let text = r#"{ "a": { "body": "x" }, "b": { "prefix": "b" }, "c": { "prefix": "c", "body": "c" } }"#;
        let (entries, skipped) = parsed(text, Some(&Scope::All));
        assert_eq!((entries.len(), skipped), (1, 2));
    }

    #[test]
    fn a_file_that_isnt_an_object_is_broken() {
        assert!(parse("[1, 2]", None).is_err());
        assert!(parse("{ \"a\": ", None).is_err());
    }

    #[test]
    fn languages_go_by_vs_code_names_and_endings() {
        assert_eq!(lang_for("typescriptreact"), Some(Lang::Tsx));
        assert_eq!(lang_for("Python"), Some(Lang::Python));
        assert_eq!(lang_for("py"), Some(Lang::Python));
        assert_eq!(lang_for("klingon"), None);
    }

    #[test]
    fn variables_stand_for_the_file_and_its_language() {
        let path = Some(Path::new("src/main.py"));
        let value = |name| value(name, path, Lang::Python, 4);
        assert_eq!(value("TM_FILENAME").as_deref(), Some("main.py"));
        assert_eq!(value("TM_FILENAME_BASE").as_deref(), Some("main"));
        assert_eq!(value("TM_LINE_NUMBER").as_deref(), Some("5"));
        assert_eq!(value("LINE_COMMENT").as_deref(), Some("#"));
        assert_eq!(value("CLIPBOARD"), None);
    }

    #[test]
    fn a_code_snippets_file_names_the_languages_of_each() {
        let text = r#"{ "a": { "prefix": "a", "body": "a", "scope": "python, rust" }, "b": { "prefix": "b", "body": "b" } }"#;
        let (entries, _) = parsed(text, None);
        assert_eq!(entries[0].scope, Scope::Only(vec![Lang::Python, Lang::Rust]));
        assert_eq!(entries[1].scope, Scope::All);
    }

    #[test]
    fn files_in_the_settings_folder_are_read_by_language() {
        let dir = std::env::temp_dir().join(format!("codecraft-snippets-{}", std::process::id()));
        let folder = dir.join(FOLDER);
        let _ = std::fs::create_dir_all(&folder);
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).is_ok();
        assert!(write(
            "python.json",
            r#"{ "Main": { "prefix": "ifmain", "body": "if __name__ == \"__main__\":\n\t$0" } }"#
        ));
        assert!(write("all.json", r#"{ "Todo": { "prefix": "todo", "body": "TODO: $0" } }"#));
        assert!(write("klingon.json", "{}"));
        let loaded = read_all(Some(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        let for_lang = |lang| {
            let labels = loaded.entries.iter().filter(|e| e.scope == Scope::All || e.scope == Scope::Only(vec![lang]));
            labels.map(|e| e.item.label.clone()).collect::<Vec<_>>()
        };
        assert_eq!(for_lang(Lang::Python), ["todo", "ifmain"]);
        assert_eq!(for_lang(Lang::Rust), ["todo"]);
        assert_eq!(loaded.broken.len(), 1);
        assert_eq!(loaded.broken[0].folder, "klingon.json");
    }
}
