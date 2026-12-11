//! Grammars that packs bring as WebAssembly, and the queries that colour them and make their outline.
//!
//! The grammar runs in a box (Wasmtime) that comes with tree-sitter. Each file gets a parser with a box of its own, which
//! only that thread uses. The trees and queries can go anywhere, as with the grammars that are built in.

use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ropey::{Rope, RopeSlice};
use tree_sitter::wasmtime::Engine;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator, TextProvider, Tree, WasmStore};

use crate::packs::{self, Grammar};
use crate::tree::{SymbolKind, slice, walk};
use crate::{Folds, Kind, Lang, Structure, Symbol};

/// The longest name in the outline.
const MAX_NAME: usize = 120;

static ENGINE: OnceLock<Engine> = OnceLock::new();
/// Packs whose grammar couldn't be used, by name, and why.
static PROBLEMS: Mutex<Vec<(&'static str, String)>> = Mutex::new(Vec::new());

/// A parser with the grammar of a pack, and what it needs to colour and outline.
pub(crate) struct Loaded {
    pub parser: Parser,
    pub language: Language,
    pub queries: Arc<Queries>,
}

/// What the queries of a pack say.
pub(crate) struct Queries {
    highlights: Option<Query>,
    /// The colour for each capture of `highlights`.
    colours: Vec<Option<Kind>>,
    outline: Option<Query>,
    /// For each capture of `outline`: what it names, or the kind of definition it is.
    parts: Vec<Part>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Nothing,
    Name,
    Definition(SymbolKind),
}

/// The packs whose grammar couldn't be used, and why. A grammar is tried when the first file for it opens.
pub fn problems() -> Vec<(&'static str, String)> {
    PROBLEMS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn note(name: &'static str, why: String) {
    let mut all = PROBLEMS.lock().unwrap_or_else(PoisonError::into_inner);
    if !all.iter().any(|p| p.0 == name) {
        all.push((name, why));
    }
}

/// Forget what went wrong, as the packs are read again.
pub(crate) fn forget_problems() {
    PROBLEMS.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The grammar of the pack for `lang`, if it has one that works.
pub(crate) fn load(lang: Lang) -> Option<Loaded> {
    let Lang::Pack(n) = lang else { return None };
    let pack = packs::get(n)?;
    let grammar = pack.grammar.as_ref()?;
    match open(grammar) {
        Ok(loaded) => Some(loaded),
        Err(why) => {
            note(pack.name, why);
            None
        }
    }
}

fn open(grammar: &Grammar) -> Result<Loaded, String> {
    let engine = ENGINE.get_or_init(Engine::default);
    let mut store = WasmStore::new(engine).map_err(|e| format!("The grammar can't be started: {}", e.message))?;
    let language = store
        .load_language(grammar.name, grammar.wasm)
        .map_err(|e| format!("The grammar can't be loaded: {}", e.message))?;
    let mut parser = Parser::new();
    parser.set_wasm_store(store).map_err(|e| format!("The grammar can't be used: {e}"))?;
    parser.set_language(&language).map_err(|e| format!("The grammar can't be used: {e}"))?;
    let queries = Queries::new(&language, grammar)?;
    Ok(Loaded {
        parser,
        language,
        queries: Arc::new(queries),
    })
}

fn compile(language: &Language, source: &str, file: &str) -> Result<Option<Query>, String> {
    if source.trim().is_empty() {
        return Ok(None);
    }
    Query::new(language, source)
        .map(Some)
        .map_err(|e| format!("{file} is wrong at line {}: {}", e.row + 1, e.message))
}

impl Queries {
    fn new(language: &Language, grammar: &Grammar) -> Result<Queries, String> {
        let highlights = compile(language, grammar.highlights, "The colour query")?;
        let outline = compile(language, grammar.outline, "The outline query")?;
        let names = |query: &Option<Query>| query.iter().flat_map(|q| q.capture_names().iter().map(|n| n.to_string())).collect::<Vec<_>>();
        Ok(Queries {
            colours: names(&highlights).iter().map(|n| colour(n)).collect(),
            parts: names(&outline).iter().map(|n| part(n)).collect(),
            highlights,
            outline,
        })
    }

    /// Set the colour of every byte of `range` that the colour query names. Later patterns win over earlier ones.
    pub fn paint(&self, tree: Option<&Tree>, text: &Rope, range: &Range<usize>, kinds: &mut [Kind]) {
        let (Some(tree), Some(query)) = (tree, &self.highlights) else { return };
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let mut found = cursor.captures(query, tree.root_node(), Chunks(text));
        while let Some((matched, at)) = found.next() {
            let capture = matched.captures()[*at];
            let Some(kind) = self.colours.get(capture.index as usize).copied().flatten() else {
                continue;
            };
            let (start, end) = (capture.node.start_byte().max(range.start), capture.node.end_byte().min(range.end));
            if start < end {
                kinds[start - range.start..end - range.start].fill(kind);
            }
        }
    }

    /// Foldable lines, and the outline from the outline query.
    pub fn structure(&self, tree: Option<&Tree>, text: &Rope) -> Structure {
        let mut out = Structure::default();
        let Some(tree) = tree else { return out };
        folds(tree, &mut out.folds);
        out.symbols = self.symbols(tree, text);
        out
    }

    fn symbols(&self, tree: &Tree, text: &Rope) -> Vec<Symbol> {
        let Some(query) = &self.outline else { return Vec::new() };
        let mut cursor = QueryCursor::new();
        let mut found: Vec<(Node, Node, SymbolKind, usize)> = Vec::new();
        let mut matches = cursor.matches(query, tree.root_node(), Chunks(text));
        while let Some(matched) = matches.next() {
            let part = |wanted: fn(&Part) -> bool| matched.captures().iter().find(|c| self.parts.get(c.index as usize).is_some_and(wanted));
            let name = part(|p| *p == Part::Name).map(|c| c.node);
            let whole = part(|p| matches!(p, Part::Definition(_)));
            if let (Some(name), Some(whole)) = (name, whole)
                && let Some(Part::Definition(kind)) = self.parts.get(whole.index as usize)
            {
                found.push((whole.node, name, *kind, matched.pattern_index));
            }
        }
        // Outer definitions first. The first pattern for a definition is the one that counts.
        found.sort_by_key(|(whole, _, _, pattern)| (whole.start_byte(), std::cmp::Reverse(whole.end_byte()), *pattern));
        found.dedup_by_key(|(whole, ..)| whole.byte_range());
        let mut ends: Vec<usize> = Vec::new();
        let mut symbols = Vec::new();
        for (whole, name, kind, _) in found {
            ends.retain(|e| *e > whole.start_byte());
            let row = name.start_position().row;
            let byte = text.line_to_byte(row)..name.start_byte();
            symbols.push(Symbol {
                name: slice(text, name).chars().take(MAX_NAME).collect(),
                kind,
                depth: ends.len(),
                line: row,
                col: text.byte_slice(byte).len_chars(),
                lines: (whole.start_position().row, whole.end_position().row),
            });
            ends.push(whole.end_byte());
        }
        symbols
    }
}

/// What a capture in a colour query stands for. Names that start with `_` or say nothing are left alone.
pub(crate) fn colour(name: &str) -> Option<Kind> {
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match first {
        "comment" => Some(Kind::Comment),
        "string" if rest.first() == Some(&"escape") => Some(Kind::Constant),
        "string" | "character" => Some(Kind::String),
        "escape" | "constant" | "boolean" => Some(Kind::Constant),
        "variable" if rest.first() == Some(&"builtin") => Some(Kind::Constant),
        "number" | "float" => Some(Kind::Number),
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "storage" => Some(Kind::Keyword),
        "function" | "method" | "constructor" | "macro" => Some(Kind::Function),
        "type" | "class" | "struct" | "interface" | "enum" | "namespace" | "module" | "label" => Some(Kind::Type),
        "operator" | "punctuation" | "delimiter" => Some(Kind::Punct),
        _ => None,
    }
}

fn part(name: &str) -> Part {
    let kind = match name.strip_prefix("definition.").or_else(|| name.strip_prefix("symbol.")) {
        Some("function" | "macro") => SymbolKind::Function,
        Some("method") => SymbolKind::Method,
        Some("class") => SymbolKind::Class,
        Some("struct") => SymbolKind::Struct,
        Some("interface" | "trait") => SymbolKind::Interface,
        Some("enum") => SymbolKind::Enum,
        Some("type") => SymbolKind::Type,
        Some("module" | "namespace") => SymbolKind::Namespace,
        Some("constant" | "variable" | "field" | "property") => SymbolKind::Variable,
        _ if name == "name" => return Part::Name,
        _ => return Part::Nothing,
    };
    Part::Definition(kind)
}

/// The text under a node, in pieces, for the queries that look at it.
struct Chunks<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for Chunks<'a> {
    type I = std::iter::Map<ropey::iter::Chunks<'a>, fn(&'a str) -> &'a [u8]>;

    fn text(&mut self, node: Node) -> Self::I {
        let slice: RopeSlice<'a> = self.0.get_byte_slice(node.byte_range()).unwrap_or_else(|| self.0.byte_slice(0..0));
        slice.chunks().map(str::as_bytes)
    }
}

/// Lines that fold: what is between brackets, and comments and strings of several lines. A closing line stays.
fn folds(tree: &Tree, out: &mut Folds) {
    let mut fold = |start: usize, end: usize| {
        if end > start {
            let last = out.entry(start).or_insert(end);
            *last = end.max(*last);
        }
    };
    walk(Some(tree), 0..usize::MAX, |node, _| {
        let (start, end) = (node.start_position().row, node.end_position().row);
        // Nothing inside a node of one line can fold.
        if !node.is_named() || start == end {
            return false;
        }
        let kind = node.kind();
        if kind.contains("comment") || kind.contains("string") {
            fold(start, end - 1);
            return false;
        }
        let mut open = Vec::new();
        let mut inner = node.walk();
        for child in node.children(&mut inner) {
            match child.kind() {
                "{" | "[" | "(" => open.push(child.start_position().row),
                "}" | "]" | ")" => {
                    if let Some(row) = open.pop() {
                        fold(row, child.start_position().row.saturating_sub(1));
                    }
                }
                _ => {}
            }
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const GO: &[u8] = include_bytes!("../../codecraft/packs/go/grammar.wasm");

    /// A pack with a grammar, which the grammar errors are told apart by.
    fn pack(name: &'static str, wasm: &'static [u8], highlights: &'static str, outline: &'static str) -> Lang {
        let grammar = Grammar {
            name: "go",
            wasm,
            highlights,
            outline,
        };
        let lang = crate::PackLang {
            name,
            grammar: Some(grammar),
            ..crate::PackLang::default()
        };
        packs::add(lang).unwrap()
    }

    fn why(name: &str) -> String {
        problems().into_iter().find(|p| p.0 == name).map(|p| p.1).unwrap_or_default()
    }

    #[test]
    fn a_grammar_that_cannot_be_used_is_left_to_the_line_lexer_and_says_why() {
        let text = Rope::from_str("package main\n");
        let broken = pack("Broken wasm", b"\0asm\x01\0\0\0", "", "");
        assert!(crate::Parsed::new(broken, &text).is_none());
        assert!(why("Broken wasm").starts_with("The grammar can't be loaded"), "{}", why("Broken wasm"));
        let colours = pack("Bad colours", GO, "(comment) @comment\n(no_such_node) @keyword", "");
        assert!(crate::Parsed::new(colours, &text).is_none());
        assert!(why("Bad colours").starts_with("The colour query is wrong at line 2"), "{}", why("Bad colours"));
        let outline = pack("Bad outline", GO, "", "(function_declaration name: (nothing) @name)");
        assert!(crate::Parsed::new(outline, &text).is_none());
        assert!(why("Bad outline").starts_with("The outline query is wrong at line 1"), "{}", why("Bad outline"));
    }

    #[test]
    fn names_of_captures_stand_for_colours_and_kinds_of_definitions() {
        assert_eq!(colour("keyword.control"), Some(Kind::Keyword));
        assert_eq!(colour("string.escape"), Some(Kind::Constant));
        assert_eq!(colour("string.special"), Some(Kind::String));
        assert_eq!(colour("variable.builtin"), Some(Kind::Constant));
        assert_eq!((colour("variable"), colour("_private"), colour("spell")), (None, None, None));
        assert_eq!(part("name"), Part::Name);
        assert_eq!(part("definition.method"), Part::Definition(SymbolKind::Method));
        assert_eq!((part("reference.call"), part("definition.odd")), (Part::Nothing, Part::Nothing));
    }
}
