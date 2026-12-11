//! Names to complete with when no language server can help: those in the file, those the project index
//! knows, and the words of the language. They go by name alone.

use std::collections::HashSet;

use codecraft_lsp::{Item, ItemKind};
use codecraft_model::Model;
use codecraft_syntax::{Lang, Role, SymbolKind};
use codecraft_text::Rope;

use crate::fit::fit;

const MAX: usize = 3_000;
/// Larger files are left out, as finding their words takes too long.
const MAX_TEXT: usize = 4 * 1024 * 1024;

pub struct Question {
    pub text: Rope,
    pub lang: Lang,
    /// The file, from the project folder.
    pub path: String,
    /// What is typed so far, and where it ends in the text.
    pub typed: String,
    pub at: usize,
    /// It comes after a dot.
    pub member: bool,
}

/// Whether `c` can be in a name.
pub fn part(lang: Lang, c: char) -> bool {
    let more = match lang {
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => c == '$',
        Lang::Html | Lang::Xml | Lang::Css | Lang::Scss | Lang::Less | Lang::Toml => c == '-',
        Lang::Pack(_) => c == '-' && lang.keys().is_some(),
        _ => false,
    };
    c.is_alphanumeric() || c == '_' || more
}

pub fn is_name(lang: Lang, word: &str) -> bool {
    word.chars().all(|c| part(lang, c)) && !word.starts_with(|c: char| c.is_numeric()) && word.chars().any(char::is_alphabetic)
}

fn is_style(lang: Lang) -> bool {
    matches!(lang, Lang::Html | Lang::Css | Lang::Scss | Lang::Less)
}

/// Whether names from a file in `other` make sense in one in `lang`.
fn related(lang: Lang, other: Lang) -> bool {
    let js = |l| matches!(l, Lang::JavaScript | Lang::TypeScript | Lang::Tsx);
    lang == other || (js(lang) && js(other)) || (is_style(lang) && is_style(other))
}

fn kind(kind: SymbolKind) -> ItemKind {
    match kind {
        SymbolKind::Class | SymbolKind::Impl => ItemKind::Class,
        SymbolKind::Struct => ItemKind::Struct,
        SymbolKind::Interface => ItemKind::Interface,
        SymbolKind::Enum => ItemKind::Enum,
        SymbolKind::Type => ItemKind::Type,
        SymbolKind::Namespace => ItemKind::Module,
        SymbolKind::Function => ItemKind::Function,
        SymbolKind::Method => ItemKind::Method,
        SymbolKind::Variable => ItemKind::Variable,
        SymbolKind::Element | SymbolKind::Rule | SymbolKind::Key => ItemKind::Value,
    }
}

impl Question {
    /// The names that fit, the closest first.
    pub fn answer(&self, model: &Model) -> Vec<Item> {
        let first: String = self.typed.chars().take(1).collect();
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        let mut add = |word: &str, kind: ItemKind, from: &str, rank: char| {
            if list.len() < MAX && word != self.typed && is_name(self.lang, word) && fit(&first, word).is_some() && seen.insert(word.to_owned()) {
                list.push(Item {
                    label: word.to_owned(),
                    filter: word.to_owned(),
                    text: word.to_owned(),
                    sort: format!("{rank}{word}"),
                    from: from.to_owned(),
                    kind,
                    ..Item::default()
                });
            }
        };
        let files = || model.files().iter().filter(|f| related(self.lang, f.lang));
        let here = model.get(&self.path);
        if !self.member {
            for symbol in here.iter().flat_map(|f| &f.facts.symbols).filter(|s| s.kind != SymbolKind::Method) {
                add(&symbol.name, kind(symbol.kind), "", '0');
            }
        }
        for word in self.words() {
            add(&word, ItemKind::Text, "", '0');
        }
        if !self.member {
            self.lang.words().for_each(|w| add(w, ItemKind::Keyword, "", '1'));
        }
        // Without a letter to go by, the whole project would be too much.
        if first.is_empty() {
            return list;
        }
        for file in files().filter(|f| f.path != self.path) {
            let name = file.path.rsplit('/').next().unwrap_or_default();
            let word = |n: &codecraft_syntax::Name| file.facts.words.get(n.word as usize).map_or("", String::as_str);
            if is_style(self.lang) {
                let styles = file.facts.names.iter().filter(|n| n.role == Role::StyleDef);
                styles.for_each(|n| add(word(n), ItemKind::Value, name, '2'));
            } else if self.member {
                let members = file.facts.names.iter().filter(|n| n.role == Role::Member);
                members.for_each(|n| add(word(n), ItemKind::Field, name, '2'));
            } else {
                let symbols = file.facts.symbols.iter().filter(|s| s.kind != SymbolKind::Method);
                symbols.for_each(|s| add(&s.name, kind(s.kind), name, '2'));
            }
        }
        list
    }

    /// The names in the file, apart from the one being typed. After a dot only those that follow one too.
    fn words(&self) -> Vec<String> {
        if self.text.len_bytes() > MAX_TEXT {
            return Vec::new();
        }
        let mut words = Vec::new();
        let mut word = String::new();
        let (mut before, mut last) = (' ', ' ');
        for (i, c) in self.text.chars().chain([' ']).enumerate() {
            if part(self.lang, c) {
                if word.is_empty() {
                    before = last;
                }
                word.push(c);
            } else if !word.is_empty() {
                let typing = i >= self.at && i - word.chars().count() < self.at;
                if !typing && (!self.member || before == '.') {
                    words.push(std::mem::take(&mut word));
                }
                word.clear();
            }
            last = c;
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codecraft_model::{Config, File};
    use std::sync::Arc;

    fn labels(text: &str, member: bool) -> Vec<String> {
        let at = text.find('|').unwrap();
        let typed = text[..at].rsplit(|c| !part(Lang::TypeScript, c)).next().unwrap().to_owned();
        let other = File::parse("lib/b.ts".into(), 0, 0, "export function load() {}\nexport class Lamp { lumen = 1 }").unwrap();
        let python = File::parse("c.py".into(), 0, 0, "def later(): pass").unwrap();
        let model = Model::new(vec![Arc::new(other), Arc::new(python)], Arc::new(Config::default()));
        let question = Question {
            text: Rope::from_str(&text.replace('|', "")),
            lang: Lang::TypeScript,
            path: "a.ts".into(),
            typed,
            at,
            member,
        };
        question.answer(&model).into_iter().map(|i| i.label).collect()
    }

    #[test]
    fn names_come_from_the_file_the_language_and_the_project() {
        assert_eq!(labels("const list = 1, other = 2;\nl|", false), ["list", "let", "load", "Lamp"]);
        let all = labels("const list = 1;\n|", false);
        assert!(all.contains(&"const".to_owned()) && !all.contains(&"load".to_owned()), "{all:?}");
    }

    #[test]
    fn after_a_dot_only_members() {
        assert_eq!(labels("let large = a.left;\na.l|", true), ["left", "lumen"]);
    }
}
