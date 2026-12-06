//! What project files say about where modules are: `paths` in `tsconfig.json`, the names of packages in
//! `package.json`, and the names of crates in `Cargo.toml`.

use std::collections::HashMap;

use serde_json::Value;

use crate::modules::{folder, join};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// By the folder of a `tsconfig.json`: an import, perhaps with a `*`, and the paths to try for it.
    aliases: HashMap<String, Vec<(String, Vec<String>)>>,
    /// The name of a package, its folder and its main files.
    packages: Vec<(String, String, Vec<String>)>,
    /// The main file of a crate by its name in code.
    crates: HashMap<String, String>,
}

impl Config {
    /// Whether a file can have something to say.
    pub fn is_config(name: &str) -> bool {
        matches!(name, "package.json" | "Cargo.toml") || ((name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json"))
    }

    /// From the paths and texts of all such files.
    pub fn new(files: &[(String, String)]) -> Config {
        let mut config = Config::default();
        let json: HashMap<&str, Value> = files
            .iter()
            .filter_map(|(path, text)| Some((path.as_str(), serde_json::from_str(&plain_json(text)).ok()?)))
            .collect();
        for (path, text) in files {
            let dir = folder(path);
            match path.rsplit('/').next().unwrap_or_default() {
                "Cargo.toml" => config.crates.extend(cargo(dir, text)),
                "package.json" => {
                    let Some(value) = json.get(path.as_str()) else { continue };
                    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
                    let main = ["source", "types", "module", "main"].iter().filter_map(|k| text(k)).collect();
                    config.packages.extend(text("name").map(|name| (name, dir.to_owned(), main)));
                }
                _ => {
                    let found = aliases(&json, path, 0);
                    config.aliases.entry(dir.to_owned()).or_default().extend(found);
                }
            }
        }
        config
    }

    /// Where the settings in `dir` say that the import `path` can be.
    pub fn aliases(&self, dir: &str, path: &str) -> impl Iterator<Item = String> {
        let all = self.aliases.get(dir).into_iter().flatten();
        all.flat_map(move |(pattern, places)| {
            let rest = match pattern.split_once('*') {
                Some((start, end)) => path.strip_prefix(start).and_then(|p| p.strip_suffix(end)),
                None => (path == pattern).then_some(""),
            };
            rest.into_iter().flat_map(|rest| places.iter().map(|p| p.replacen('*', rest, 1)))
        })
    }

    /// Where the import `path` can be when it names a package of this project.
    pub fn package(&self, path: &str) -> impl Iterator<Item = String> {
        self.packages.iter().flat_map(move |(name, dir, main)| {
            let rest = path.strip_prefix(name.as_str()).filter(|r| r.is_empty() || r.starts_with('/'));
            let rest = rest.map(|r| r.trim_start_matches('/'));
            let places: Vec<String> = match rest {
                Some("") => main.iter().cloned().chain(["src/index".into(), "index".into()]).collect(),
                Some(rest) => vec![rest.to_owned(), format!("src/{rest}")],
                None => Vec::new(),
            };
            places.into_iter().filter_map(|p| join(dir, &p))
        })
    }

    pub fn crate_root(&self, name: &str) -> Option<&str> {
        self.crates.get(name).map(String::as_str)
    }
}

/// The aliases in a `tsconfig.json`, or in the one it extends.
fn aliases(json: &HashMap<&str, Value>, path: &str, depth: usize) -> Vec<(String, Vec<String>)> {
    let Some(value) = json.get(path) else { return Vec::new() };
    let dir = folder(path);
    let options = value.get("compilerOptions");
    let option = |key: &str| options.and_then(|o| o.get(key));
    let base = option("baseUrl").and_then(Value::as_str);
    let from = join(dir, base.unwrap_or(".")).unwrap_or_default();
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    for (pattern, places) in option("paths").and_then(Value::as_object).into_iter().flatten() {
        let places = places.as_array().into_iter().flatten().filter_map(Value::as_str);
        found.push((pattern.clone(), places.filter_map(|p| join(&from, p)).collect()));
    }
    if base.is_some() {
        found.push(("*".into(), join(&from, "*").into_iter().collect()));
    }
    if found.is_empty() && depth < 10 {
        let extends = value.get("extends");
        let several = extends.and_then(Value::as_array).into_iter().flatten();
        for other in several.chain(extends).filter_map(Value::as_str).filter(|e| e.starts_with('.')) {
            let other = if other.ends_with(".json") {
                other.to_owned()
            } else {
                format!("{other}.json")
            };
            found.extend(join(dir, &other).map(|p| aliases(json, &p, depth + 1)).unwrap_or_default());
        }
    }
    found
}

/// The name a crate has in code, and its main file.
fn cargo(dir: &str, text: &str) -> Option<(String, String)> {
    let mut section = "";
    let (mut name, mut path) = (None, "src/lib.rs");
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if let Some((key, value)) = line.split_once('=') {
            let value = value.split('#').next().unwrap_or_default().trim().trim_matches(['"', '\'']);
            match (section, key.trim()) {
                ("[package]", "name") => name = name.or(Some(value)),
                ("[lib]", "name") => name = Some(value),
                ("[lib]", "path") => path = value,
                _ => {}
            }
        }
    }
    Some((name?.replace('-', "_"), join(dir, path)?))
}

/// JSON without the comments and trailing commas that `tsconfig.json` may have.
fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut string = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if string => {
                out.push(c);
                out.extend(chars.next());
            }
            '"' => {
                string = !string;
                out.push(c);
            }
            '/' if !string && chars.peek() == Some(&'/') => while chars.next_if(|c| *c != '\n').is_some() {},
            '/' if !string && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            '}' | ']' if !string => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_with_comments() {
        let text = "{ // a\n \"a\": \"x // y /* \\\" */\", /* b, */ \"b\": [1, 2,], }";
        assert_eq!(
            serde_json::from_str::<Value>(&plain_json(text)).unwrap(),
            serde_json::json!({ "a": "x // y /* \" */", "b": [1, 2] })
        );
    }

    #[test]
    fn reads_aliases_packages_and_crates() {
        let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
        let config = Config::new(&[
            file(
                "tsconfig.base.json",
                r#"{"compilerOptions":{"paths":{"@/*":["./web/src/*"],"db":["db/main.ts"]}}}"#,
            ),
            file("web/tsconfig.json", r#"{"extends":"../tsconfig.base.json",}"#),
            file("lib/package.json", r#"{"name":"@me/lib","main":"./dist/index.js"}"#),
            file("crates/a-b/Cargo.toml", "[package]\nname = \"a-b\" # x\n[dependencies]\nname = \"1\"\n"),
        ]);
        assert_eq!(config.aliases("web", "@/x/y").collect::<Vec<_>>(), ["web/src/x/y"]);
        assert_eq!(config.aliases("web", "db").collect::<Vec<_>>(), ["db/main.ts"]);
        assert_eq!(
            config.package("@me/lib").collect::<Vec<_>>(),
            ["lib/dist/index.js", "lib/src/index", "lib/index"]
        );
        assert_eq!(config.package("@me/lib/x").collect::<Vec<_>>(), ["lib/x", "lib/src/x"]);
        assert_eq!(config.package("@me/library").count(), 0);
        assert_eq!(config.crate_root("a_b"), Some("crates/a-b/src/lib.rs"));
    }
}
