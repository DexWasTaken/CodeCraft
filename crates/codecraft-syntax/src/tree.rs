//! A parsed file: kept in step with edits, and walked for colours, folds and the outline.

use std::ops::{ControlFlow, Range};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_text::TextEdit;
use ropey::Rope;
use tree_sitter::{InputEdit, Language, Node, ParseOptions, Parser, Point, Tree};

use crate::{Folds, Kind, Lang};

/// Larger files are left to the line lexer: a tree takes many times the memory of its text.
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// How long opening a file and catching up with an edit may hold up the caller. Parsing that takes
/// longer moves to another thread.
const OPEN_LIMIT: Duration = Duration::from_millis(30);
const EDIT_LIMIT: Duration = Duration::from_millis(3);

pub struct Parsed {
    parser: Parser,
    language: Language,
    /// The last finished tree, moved along with the edits since. `None` until the first one is done.
    tree: Option<Tree>,
    job: Option<Job>,
    lang: Lang,
}

/// A parse running on another thread, and the edits made since it started.
struct Job {
    result: mpsc::Receiver<Option<Tree>>,
    later: Vec<TextEdit>,
}

/// The tree at one moment, cheap to take and free to go to another thread.
pub struct Snapshot {
    pub(crate) tree: Option<Tree>,
    pub(crate) lang: Lang,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Struct,
    /// A Rust `impl` block.
    Impl,
    /// Also a Rust trait.
    Interface,
    Enum,
    Type,
    Namespace,
    Function,
    Method,
    Variable,
}

/// An entry in the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// How many other symbols it sits in.
    pub depth: usize,
    /// The line and column (in characters) of its name.
    pub line: usize,
    pub col: usize,
    /// The first and last line of the whole definition.
    pub lines: (usize, usize),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Structure {
    pub folds: Folds,
    pub symbols: Vec<Symbol>,
}

impl Parsed {
    /// Parse a file, or `None` when its language has no grammar here or it is too large.
    pub fn new(lang: Lang, text: &Rope) -> Option<Parsed> {
        let language = grammar(lang)?;
        if text.len_bytes() > MAX_BYTES {
            return None;
        }
        let mut parser = Parser::new();
        parser.set_language(&language).ok()?;
        let mut parsed = Parsed {
            parser,
            language,
            tree: None,
            job: None,
            lang,
        };
        parsed.parse(text, OPEN_LIMIT);
        Some(parsed)
    }

    /// Catch up with `edits`; `text` is the text after all of them. Only what they touched is parsed
    /// again, and when that takes long it finishes in [`Parsed::poll`].
    pub fn edit(&mut self, edits: &[TextEdit], text: &Rope) {
        if let Some(tree) = &mut self.tree {
            move_along(tree, edits);
        }
        match &mut self.job {
            Some(job) => job.later.extend_from_slice(edits),
            None => self.parse(text, EDIT_LIMIT),
        }
    }

    /// Take a finished background parse. Returns whether the tree changed.
    pub fn poll(&mut self, text: &Rope) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            result => result.ok().flatten(),
        };
        let later = self.job.take().map(|j| j.later).unwrap_or_default();
        let Some(mut tree) = result else { return false };
        move_along(&mut tree, &later);
        let old = self.tree.replace(tree);
        // Freeing a large tree takes milliseconds too.
        std::thread::spawn(move || drop(old));
        if !later.is_empty() {
            self.parse(text, EDIT_LIMIT);
        }
        true
    }

    /// Whether the tree has caught up with every edit.
    pub fn is_current(&self) -> bool {
        self.job.is_none()
    }

    /// Parse `text`, on another thread when it takes longer than `limit`.
    fn parse(&mut self, text: &Rope, limit: Duration) {
        if let Some(tree) = parse(&mut self.parser, text, self.tree.as_ref(), Some(Instant::now() + limit)) {
            self.tree = Some(tree);
            return;
        }
        // Forget where it stopped, or the next parse would carry on from there.
        self.parser.reset();
        let (language, text, old) = (self.language.clone(), text.clone(), self.tree.clone());
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            let mut parser = Parser::new();
            let tree = parser.set_language(&language).ok().and_then(|()| parse(&mut parser, &text, old.as_ref(), None));
            let _ = tx.send(tree);
        });
        self.job = Some(Job { result, later: Vec::new() });
    }

    /// The bracket that pairs with the one at `byte`, by its position.
    pub fn bracket(&self, byte: usize) -> Option<usize> {
        let node = self.tree.as_ref()?.root_node().descendant_for_byte_range(byte, byte + 1)?;
        let (open, close) = match node.kind() {
            "(" | ")" => (["(", "("], ")"),
            "[" | "]" => (["[", "["], "]"),
            "{" | "${" | "}" => (["{", "${"], "}"),
            _ => return None,
        };
        let parent = node.parent()?;
        let (first, last) = (parent.child(0)?, parent.child(parent.child_count().checked_sub(1)?)?);
        // An opening `${` counts by its brace. Brackets the parser made up have no text.
        let pair = |a: Node, b: Node| (!a.is_missing() && !b.is_missing()).then(|| (a.end_byte() - 1, b.start_byte()));
        let other = |(a, b): (usize, usize)| if node.kind() == close { a } else { b };
        // Nearly always the ends of the node around them, which can have a great many other children.
        if open.contains(&first.kind()) && last.kind() == close && (node == first || node == last) {
            return pair(first, last).map(other);
        }
        let mut opened = Vec::new();
        let mut cursor = parent.walk();
        for child in parent.children(&mut cursor) {
            if open.contains(&child.kind()) {
                opened.push(child);
            } else if child.kind() == close
                && let Some(start) = opened.pop()
                && (start == node || child == node)
            {
                return pair(start, child).map(other);
            }
        }
        None
    }

    /// Colour runs covering `range` (bytes of `text`) without gaps, relative to its start.
    pub fn runs(&self, text: &Rope, range: Range<usize>) -> Vec<(Range<usize>, Kind)> {
        // Outer nodes paint first and inner ones over them, so `${…}` shows as code inside its string.
        let mut kinds = vec![Kind::Text; range.len()];
        walk(self.tree.as_ref(), range.clone(), |node, above| {
            if node.end_byte() <= range.start || node.start_byte() >= range.end {
                return false;
            }
            let (kind, inside) = self.kind(node, above, text);
            if let Some(kind) = kind {
                let start = node.start_byte().max(range.start) - range.start;
                let end = node.end_byte().min(range.end) - range.start;
                kinds[start..end].fill(kind);
            }
            inside
        });
        let mut runs: Vec<(Range<usize>, Kind)> = Vec::new();
        for (i, kind) in kinds.into_iter().enumerate() {
            match runs.last_mut() {
                Some((run, k)) if *k == kind => run.end = i + 1,
                _ => runs.push((i..i + 1, kind)),
            }
        }
        runs
    }

    /// The colour for a node, if it has one, and whether to look inside it.
    fn kind(&self, node: Node, above: &[Node], text: &Rope) -> (Option<Kind>, bool) {
        let name = node.kind();
        if !node.is_named() {
            let word = name == "macro_rules!" || name.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ');
            // Quotes keep the string's colour.
            let quote = matches!(name, "\"" | "'" | "`");
            return (if word { Some(Kind::Keyword) } else { (!quote).then_some(Kind::Punct) }, false);
        }
        match name {
            "comment" | "html_comment" | "hash_bang_line" | "line_comment" | "block_comment" | "shebang" => (Some(Kind::Comment), false),
            "string" | "template_string" | "template_literal_type" | "string_literal" | "char_literal" => (Some(Kind::String), true),
            "regex" | "raw_string_literal" => (Some(Kind::String), false),
            "interpolation" | "template_substitution" | "template_type" => (Some(Kind::Text), true),
            "escape_sequence" | "format_specifier" | "type_conversion" | "html_character_reference" => (Some(Kind::Constant), true),
            "number" | "integer" | "float" | "integer_literal" | "float_literal" => (Some(Kind::Number), false),
            "super" if self.lang == Lang::Rust => (Some(Kind::Keyword), false),
            "true" | "false" | "null" | "undefined" | "none" | "this" | "super" | "ellipsis" | "self" | "boolean_literal" => (Some(Kind::Constant), false),
            "import" | "crate" | "mutable_specifier" => (Some(Kind::Keyword), false),
            "optional_chain" => (Some(Kind::Punct), false),
            "type_identifier" | "predefined_type" | "primitive_type" | "fragment_specifier" | "lifetime" | "label" => (Some(Kind::Type), false),
            "identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "field_identifier"
            | "shorthand_field_identifier" => (self.name_kind(node, above, text), false),
            _ => (None, true),
        }
    }

    /// The colour for an identifier, from where it stands and then from how it is written.
    fn name_kind(&self, node: Node, above: &[Node], text: &Rope) -> Option<Kind> {
        let word = slice(text, node);
        let mixed = word.starts_with(char::is_uppercase) && word.contains(char::is_lowercase);
        let parent = *above.last()?;
        let is = |outer: Node, field: &str, inner: Node| outer.child_by_field_name(field) == Some(inner);
        if self.lang == Lang::Rust {
            return self.rust_name_kind(node, above, text, &word);
        }
        match parent.kind() {
            "class_declaration" | "class" | "class_definition" if is(parent, "name", node) => return Some(Kind::Type),
            "new_expression" if is(parent, "constructor", node) => return Some(Kind::Type),
            "type" | "generic_type" | "union_type" => return Some(Kind::Type),
            "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element" if !mixed => return Some(Kind::Keyword),
            "decorator" => return Some(Kind::Function),
            k if k.starts_with("function") || k.starts_with("generator_function") || k.starts_with("method") || k == "abstract_method_signature" => {
                if is(parent, "name", node) {
                    return Some(Kind::Function);
                }
            }
            "variable_declarator" | "public_field_definition" | "field_definition"
                if function_value(parent).is_some() && (is(parent, "name", node) || is(parent, "property", node)) =>
            {
                return Some(Kind::Function);
            }
            _ => {}
        }
        // `f(…)` and `a.f(…)`, also in decorators.
        let (callee, call) = match parent.kind() {
            "member_expression" if is(parent, "property", node) => (parent, nth(above, 1)),
            "attribute" if is(parent, "attribute", node) => (parent, nth(above, 1)),
            _ => (node, Some(parent)),
        };
        let called = call.is_some_and(|call| matches!(call.kind(), "call_expression" | "call") && is(call, "function", callee));
        if self.lang == Lang::Python && (word == "self" || word == "cls") {
            Some(Kind::Constant)
        } else if mixed {
            Some(Kind::Type)
        } else if called {
            Some(Kind::Function)
        } else if word.len() > 1 && word.starts_with(char::is_uppercase) {
            Some(Kind::Constant)
        } else {
            None
        }
    }

    fn rust_name_kind(&self, node: Node, above: &[Node], text: &Rope, word: &str) -> Option<Kind> {
        if matches!(word, "Some" | "None" | "Ok" | "Err") {
            return Some(Kind::Constant);
        }
        if word.starts_with(char::is_uppercase) {
            let mixed = word.contains(char::is_lowercase);
            return if mixed {
                Some(Kind::Type)
            } else {
                (word.len() > 1).then_some(Kind::Constant)
            };
        }
        // `f(…)`, `a.f(…)`, `a::f(…)`, `f::<T>(…)` and `f!(…)`: step out to what is called.
        let mut callee = node;
        for &outer in above.iter().rev() {
            let is = |field: &str| outer.child_by_field_name(field) == Some(callee);
            let function = match outer.kind() {
                "field_expression" if is("field") => false,
                "scoped_identifier" if is("name") => false,
                "generic_function" if is("function") => false,
                "call_expression" => is("function"),
                "macro_invocation" => is("macro"),
                "function_item" | "function_signature_item" | "macro_definition" => is("name"),
                "attribute" => !is("value"),
                // Inside a macro call there are only loose tokens, so go by what comes next.
                "token_tree" => {
                    let next = |i: usize| text.get_byte(node.end_byte() + i);
                    next(0) == Some(b'(') || (next(0) == Some(b'!') && next(1) != Some(b'='))
                }
                _ => return None,
            };
            if function {
                return Some(Kind::Function);
            }
            callee = outer;
        }
        None
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            tree: self.tree.clone(),
            lang: self.lang,
        }
    }
}

impl Snapshot {
    /// Foldable lines and the outline; `text` is what the tree was parsed from. Takes tens of
    /// milliseconds on very long files.
    pub fn structure(&self, text: &Rope) -> Structure {
        let mut out = Structure::default();
        let mut fold = |start: usize, end: usize| {
            if end > start {
                let last = out.folds.entry(start).or_insert(end);
                *last = end.max(*last);
            }
        };
        // Definitions around the current node, by where they end.
        let mut around: Vec<usize> = Vec::new();
        walk(self.tree.as_ref(), 0..usize::MAX, |node, above| {
            let (start, end) = (node.start_position().row, node.end_position().row);
            if !node.is_named() {
                return false;
            }
            around.retain(|e| *e > node.start_byte());
            if let Some((kind, name)) = symbol(node, above, around.len()) {
                let row = name.start_position().row;
                let byte = text.line_to_byte(row)..name.start_byte();
                out.symbols.push(Symbol {
                    name: if kind == SymbolKind::Impl { impl_name(text, node) } else { slice(text, name) },
                    kind,
                    depth: around.len(),
                    line: row,
                    col: text.byte_slice(byte).len_chars(),
                    lines: (start, end),
                });
                around.push(node.end_byte());
            }
            // Nothing inside a one-line node can fold. Only look through what may wrap a definition.
            if start == end {
                return match node.kind() {
                    "export_statement" | "lexical_declaration" | "variable_declaration" => true,
                    "expression_statement" => self.lang == Lang::Python,
                    _ => false,
                };
            }
            if matches!(
                node.kind(),
                "comment" | "block_comment" | "jsx_element" | "string" | "string_literal" | "raw_string_literal" | "template_string"
            ) {
                fold(start, end - 1);
            }
            // Brackets fold what is between them; the closing line stays.
            let mut open = Vec::new();
            let mut header = start;
            let mut inner = node.walk();
            for child in node.children(&mut inner) {
                match child.kind() {
                    // A Python block has no closing line: everything under its header folds.
                    ":" => header = child.start_position().row,
                    "block" if self.lang == Lang::Python => fold(header, child.end_position().row),
                    "{" | "[" | "(" | "${" => open.push(child.start_position().row),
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
        out
    }
}

pub(crate) fn grammar(lang: Lang) -> Option<Language> {
    let grammar = match lang {
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE,
        Lang::Python => tree_sitter_python::LANGUAGE,
        Lang::Rust => tree_sitter_rust::LANGUAGE,
        _ => return None,
    };
    Some(grammar.into())
}

fn move_along(tree: &mut Tree, edits: &[TextEdit]) {
    let point = |(row, column)| Point { row, column };
    for e in edits {
        tree.edit(&InputEdit {
            start_byte: e.start,
            old_end_byte: e.old_end,
            new_end_byte: e.new_end,
            start_position: point(e.start_point),
            old_end_position: point(e.old_end_point),
            new_end_position: point(e.new_end_point),
        });
    }
}

/// `None` when it isn't done by `deadline`.
fn parse(parser: &mut Parser, text: &Rope, old: Option<&Tree>, deadline: Option<Instant>) -> Option<Tree> {
    let mut chunk = |byte: usize, _: Point| -> &[u8] {
        if byte >= text.len_bytes() {
            return &[];
        }
        let (chunk, start, ..) = text.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    let mut progress = |_: &_| match deadline {
        Some(deadline) if Instant::now() >= deadline => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    };
    parser.parse_with_options(&mut chunk, old, Some(ParseOptions::new().progress_callback(&mut progress)))
}

/// Visit the nodes in `range` (bytes) top-down, each with the nodes around it, outermost first (`Node::parent` searches from
/// the root each time). `visit` says whether to go inside.
pub(crate) fn walk<'t>(tree: Option<&'t Tree>, range: Range<usize>, mut visit: impl FnMut(Node<'t>, &[Node<'t>]) -> bool) {
    let Some(tree) = tree else { return };
    let mut cursor = tree.walk();
    let mut above = Vec::new();
    loop {
        let node = cursor.node();
        // Everything after this one under the same parent is past the range too.
        let mut past = node.start_byte() >= range.end;
        let inside = !past && visit(node, &above);
        if inside
            && (if range.start == 0 {
                cursor.goto_first_child()
            } else {
                cursor.goto_first_child_for_byte(range.start).is_some()
            })
        {
            above.push(node);
            continue;
        }
        while std::mem::take(&mut past) || !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            above.pop();
        }
    }
}

/// The `n`th node around the current one, 0 being its parent.
pub(crate) fn nth<'t>(above: &[Node<'t>], n: usize) -> Option<Node<'t>> {
    above.iter().rev().nth(n).copied()
}

fn slice(text: &Rope, node: Node) -> String {
    text.get_byte_slice(node.byte_range()).map(|s| s.to_string()).unwrap_or_default()
}

/// `impl Trait for Type`, without the generics of the `impl` itself and on one line.
fn impl_name(text: &Rope, node: Node) -> String {
    let part = |field| {
        let part = node.child_by_field_name(field).map(|n| slice(text, n))?;
        Some(part.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let of = part("type").unwrap_or_default();
    match part("trait") {
        Some(name) => format!("impl {name} for {of}"),
        None => format!("impl {of}"),
    }
}

/// The function a variable or field holds: `const f = () => …`.
fn function_value(node: Node) -> Option<Node> {
    node.child_by_field_name("value")
        .filter(|v| matches!(v.kind(), "arrow_function" | "function_expression" | "generator_function"))
}

/// What `node` defines for the outline, and the node holding its name.
fn symbol<'t>(node: Node<'t>, above: &[Node<'t>], depth: usize) -> Option<(SymbolKind, Node<'t>)> {
    let around = |n| nth(above, n).map_or("", |a| a.kind());
    let name = || node.child_by_field_name("name");
    let kind = match node.kind() {
        "class_declaration" | "abstract_class_declaration" | "class_definition" => SymbolKind::Class,
        "struct_item" | "union_item" => SymbolKind::Struct,
        "impl_item" => return Some((SymbolKind::Impl, node.child_by_field_name("type")?)),
        "interface_declaration" | "trait_item" => SymbolKind::Interface,
        "enum_declaration" | "enum_item" => SymbolKind::Enum,
        "type_alias_declaration" | "type_item" => SymbolKind::Type,
        "internal_module" | "module" => SymbolKind::Namespace,
        // `mod x;` only points at another file.
        "mod_item" if node.child_by_field_name("body").is_some() => SymbolKind::Namespace,
        "function_item" | "function_signature_item" if matches!(around(1), "impl_item" | "trait_item") => SymbolKind::Method,
        "function_item" | "function_signature_item" | "macro_definition" => SymbolKind::Function,
        "const_item" | "static_item" if matches!(around(0), "source_file" | "declaration_list") => SymbolKind::Variable,
        "function_declaration" | "generator_function_declaration" | "function_signature" => SymbolKind::Function,
        "method_definition" | "abstract_method_signature" if around(0) == "class_body" => SymbolKind::Method,
        "function_definition" => {
            // A decorated method sits one level deeper.
            let skip = usize::from(around(0) == "decorated_definition");
            if around(skip) == "block" && around(skip + 1) == "class_definition" {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            }
        }
        "public_field_definition" | "field_definition" if function_value(node).is_some() => {
            return Some((SymbolKind::Method, name().or_else(|| node.child_by_field_name("property"))?));
        }
        "variable_declarator" => {
            let name = name().filter(|n| n.kind() == "identifier")?;
            if function_value(node).is_some() {
                return Some((SymbolKind::Function, name));
            }
            let top = matches!(around(1), "program" | "export_statement");
            return (top && depth == 0).then_some((SymbolKind::Variable, name));
        }
        // A Python module-level `NAME = …`.
        "assignment" if around(1) == "module" => {
            let name = node.child_by_field_name("left").filter(|n| n.kind() == "identifier")?;
            return Some((SymbolKind::Variable, name));
        }
        _ => return None,
    };
    Some((kind, name()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codecraft_text::Buffer;

    /// Parse to the end, however long it takes.
    fn parsed(lang: Lang, text: &Rope) -> Parsed {
        let mut parsed = Parsed::new(lang, text).unwrap();
        finish(&mut parsed, text);
        parsed
    }

    fn finish(parsed: &mut Parsed, text: &Rope) {
        while !parsed.is_current() {
            parsed.poll(text);
            std::thread::yield_now();
        }
    }

    fn kinds(lang: Lang, text: &str) -> Vec<(&str, Kind)> {
        let rope = Rope::from_str(text);
        let runs = parsed(lang, &rope).runs(&rope, 0..text.len());
        assert_eq!(runs.iter().map(|(r, _)| r.len()).sum::<usize>(), text.len());
        runs.into_iter().map(|(r, k)| (text[r].trim(), k)).collect()
    }

    fn has(got: &[(&str, Kind)], want: &[(&str, Kind)]) {
        for w in want {
            assert!(got.contains(w), "{w:?} is missing from {got:?}");
        }
    }

    #[test]
    fn typescript_colours() {
        let got = kinds(
            Lang::TypeScript,
            "import { db } from './db'; // hi\nconst load = async (id: string): Promise<Row> => db.get(`a ${id + 1} b`);\nnew Map(); this.x = null; LIMIT;",
        );
        has(
            &got,
            &[
                ("import", Kind::Keyword),
                ("'./db'", Kind::String),
                ("// hi", Kind::Comment),
                ("load", Kind::Function),
                ("string", Kind::Type),
                ("Promise", Kind::Type),
                ("get", Kind::Function),
                ("`a", Kind::String),
                ("id", Kind::Text),
                ("1", Kind::Number),
                ("b`", Kind::String),
                ("Map", Kind::Type),
                ("null", Kind::Constant),
                ("LIMIT", Kind::Constant),
            ],
        );
    }

    #[test]
    fn jsx_colours() {
        for lang in [Lang::Tsx, Lang::JavaScript] {
            let got = kinds(lang, "const a = <div id=\"x\">it's <Row/> {n}</div>;");
            has(
                &got,
                &[
                    ("div", Kind::Keyword),
                    ("\"x\"", Kind::String),
                    ("id", Kind::Text),
                    ("it's", Kind::Text),
                    ("Row", Kind::Type),
                ],
            );
        }
    }

    #[test]
    fn python_colours() {
        let got = kinds(
            Lang::Python,
            "@app.get('/x')\nasync def load(self, n: int = 3) -> Row:\n    '''Doc\n    # still doc'''\n    if n is not None:\n        return f'a {n!r} b'  # c\n",
        );
        has(
            &got,
            &[
                ("get", Kind::Function),
                ("def", Kind::Keyword),
                ("load", Kind::Function),
                ("self", Kind::Constant),
                ("int", Kind::Type),
                ("3", Kind::Number),
                ("Row", Kind::Type),
                ("'''Doc\n    # still doc'''", Kind::String),
                ("is not", Kind::Keyword),
                ("None", Kind::Constant),
                ("f'a", Kind::String),
                ("n", Kind::Text),
                ("b'", Kind::String),
                ("# c", Kind::Comment),
            ],
        );
    }

    #[test]
    fn rust_colours() {
        let got = kinds(
            Lang::Rust,
            "#[derive(Debug)]\n/// Doc\npub fn load<'a>(x: &'a mut str) -> Option<u8> {\n    let y = crate::db::get(1, 'c', r#\"raw \" x\"#);\n    println!(\"a\\n{}\", self.run(y), vec![z]);\n    it.sum::<u8>(); /* a /* b */ c */ Some(LIMIT) != b.field\n}",
        );
        has(
            &got,
            &[
                ("derive", Kind::Function),
                ("Debug", Kind::Type),
                ("/// Doc", Kind::Comment),
                ("load", Kind::Function),
                ("'a", Kind::Type),
                ("mut", Kind::Keyword),
                ("u8", Kind::Type),
                ("crate", Kind::Keyword),
                ("get", Kind::Function),
                ("1", Kind::Number),
                ("'c'", Kind::String),
                ("r#\"raw \" x\"#", Kind::String),
                ("println", Kind::Function),
                ("\\n", Kind::Constant),
                ("self", Kind::Constant),
                ("run", Kind::Function),
                ("vec", Kind::Function),
                ("z", Kind::Text),
                ("sum", Kind::Function),
                ("/* a /* b */ c */", Kind::Comment),
                ("Some", Kind::Constant),
                ("LIMIT", Kind::Constant),
                ("field", Kind::Text),
            ],
        );
    }

    #[test]
    fn rust_structure() {
        let s = structure(
            Lang::Rust,
            "mod other;\nconst A: u8 = 1;\nstruct S<T> {\n    x: T,\n}\nimpl<T: Copy> fmt::Display for S<T> {\n    const B: u8 = 2;\n    fn run(\n        &self,\n    ) {\n        const IN: u8 = 1;\n        if x {\n            y\n        }\n    }\n}\nimpl S<u8> {}\ntrait R { }\nmod tests {\n    fn go() {}\n}\nmacro_rules! m {\n    () => {};\n}\n",
        );
        assert_eq!(
            outline(&s),
            [
                (0, "A", SymbolKind::Variable),
                (0, "S", SymbolKind::Struct),
                (0, "impl fmt::Display for S<T>", SymbolKind::Impl),
                (1, "B", SymbolKind::Variable),
                (1, "run", SymbolKind::Method),
                (0, "impl S<u8>", SymbolKind::Impl),
                (0, "R", SymbolKind::Interface),
                (0, "tests", SymbolKind::Namespace),
                (1, "go", SymbolKind::Function),
                (0, "m", SymbolKind::Function),
            ]
        );
        assert_eq!(s.folds, Folds::from([(2, 3), (5, 14), (7, 8), (9, 13), (11, 12), (18, 19), (21, 22)]));
    }

    fn structure(lang: Lang, text: &str) -> Structure {
        let rope = Rope::from_str(text);
        parsed(lang, &rope).snapshot().structure(&rope)
    }

    fn outline(s: &Structure) -> Vec<(usize, &str, SymbolKind)> {
        s.symbols.iter().map(|s| (s.depth, s.name.as_str(), s.kind)).collect()
    }

    #[test]
    fn typescript_structure() {
        let s = structure(
            Lang::TypeScript,
            "export const LIMIT = 3;\nexport class A {\n  run() {\n    go({\n      a: 1,\n    });\n  }\n  onClick = () => 1;\n}\ninterface B { x: 1 }\nconst f = () => {\n  const inner = 1;\n};\n/*\n x\n*/\n",
        );
        assert_eq!(
            outline(&s),
            [
                (0, "LIMIT", SymbolKind::Variable),
                (0, "A", SymbolKind::Class),
                (1, "run", SymbolKind::Method),
                (1, "onClick", SymbolKind::Method),
                (0, "B", SymbolKind::Interface),
                (0, "f", SymbolKind::Function),
            ]
        );
        assert_eq!((s.symbols[1].line, s.symbols[1].col, s.symbols[1].lines), (1, 13, (1, 8)));
        assert_eq!(s.folds, Folds::from([(1, 7), (2, 5), (3, 4), (10, 11), (13, 14)]));
    }

    #[test]
    fn python_structure() {
        let s = structure(
            Lang::Python,
            "LIMIT = 3\n\nclass A:\n    x = 1\n\n    @property\n    def run(\n        self,\n    ):\n        if x:\n            return [\n                1,\n            ]\n        else:\n            pass\n\n\ndef f(): pass\n",
        );
        assert_eq!(
            outline(&s),
            [
                (0, "LIMIT", SymbolKind::Variable),
                (0, "A", SymbolKind::Class),
                (1, "run", SymbolKind::Method),
                (0, "f", SymbolKind::Function),
            ]
        );
        assert_eq!(s.folds, Folds::from([(2, 14), (6, 7), (8, 14), (9, 12), (10, 11), (13, 14)]));
    }

    #[test]
    fn edits_give_the_same_tree_as_parsing_afresh() {
        let mut b = Buffer::from_text("const é = 1;\nfunction f() {\n  return `x`;\n}\n");
        let mut parsed = parsed(Lang::TypeScript, b.rope());
        b.take_edits();
        b.insert(13, "/* a\n").unwrap();
        b.insert(0, "let ü = '\u{2028}😀';\r\n").unwrap();
        b.remove(5..9).unwrap();
        b.undo();
        let at = b.text().find("function").unwrap();
        let at = b.text()[..at].chars().count();
        b.insert(at, "*/ class K {}\n").unwrap();
        let check = |parsed: &mut Parsed, b: &mut Buffer| {
            let edits = b.take_edits();
            parsed.edit(&edits, b.rope());
            finish(parsed, b.rope());
            let fresh = self::parsed(Lang::TypeScript, b.rope());
            let all = 0..b.rope().len_bytes();
            assert_eq!(parsed.runs(b.rope(), all.clone()), fresh.runs(b.rope(), all));
            assert_eq!(parsed.snapshot().structure(b.rope()), fresh.snapshot().structure(b.rope()));
        };
        check(&mut parsed, &mut b);
        while b.undo().is_some() {
            check(&mut parsed, &mut b);
        }
    }

    #[test]
    fn broken_code_still_parses() {
        for lang in [Lang::TypeScript, Lang::Tsx, Lang::JavaScript, Lang::Python, Lang::Rust] {
            for text in ["", "\n", "def f(:\n  '''", "class { ` ${ <a", "é › 😀 \t )}]", "if x:\n"] {
                let rope = Rope::from_str(text);
                let parsed = parsed(lang, &rope);
                parsed.snapshot().structure(&rope);
                assert_eq!(parsed.runs(&rope, 0..text.len()).iter().map(|(r, _)| r.len()).sum::<usize>(), text.len());
            }
        }
    }

    #[test]
    fn slow_parses_finish_in_the_background_with_the_edits_made_meanwhile() {
        let mut b = Buffer::from_text(&"function f(a) {\n  return [a, (1)];\n}\n".repeat(3000));
        let mut parsed = parsed(Lang::JavaScript, b.rope());
        b.take_edits();
        // No time at all, so it has to go to the background.
        b.insert(0, "/*").unwrap();
        move_along(parsed.tree.as_mut().unwrap(), &b.take_edits());
        parsed.parse(b.rope(), Duration::ZERO);
        assert!(!parsed.is_current());
        b.insert(40, "*/ class K {}\n").unwrap();
        parsed.edit(&b.take_edits(), b.rope());
        assert!(!parsed.is_current());
        b.remove(0..1).unwrap();
        parsed.edit(&b.take_edits(), b.rope());
        finish(&mut parsed, b.rope());
        let fresh = self::parsed(Lang::JavaScript, b.rope());
        let all = 0..b.rope().len_bytes();
        assert_eq!(parsed.runs(b.rope(), all.clone()), fresh.runs(b.rope(), all));
    }

    #[test]
    fn brackets_pair_up_outside_strings_and_comments() {
        let check = |lang, text: &str, pairs: &[(usize, usize)]| {
            let parsed = parsed(lang, &Rope::from_str(text));
            for (i, _) in text.match_indices(['(', ')', '[', ']', '{', '}']) {
                let want = pairs.iter().find_map(|&(a, b)| if a == i { Some(b) } else { (b == i).then_some(a) });
                assert_eq!(parsed.bracket(i), want, "{text:?} at {i}");
            }
        };
        check(Lang::TypeScript, "f(a[0], `(${b}`); // (", &[(1, 15), (3, 5), (11, 13)]);
        check(Lang::TypeScript, "for (;;) { x(')') }", &[(4, 7), (9, 18), (12, 16)]);
        check(Lang::Python, "x = {1: (2, [')'])}", &[(4, 18), (8, 17), (12, 16)]);
        check(Lang::Python, "def f(a): # )", &[(5, 7)]);
        check(Lang::Rust, "fn f() { m!(a[0], ')') }", &[(4, 5), (7, 23), (11, 21), (13, 15)]);
    }

    /// `cargo test --release -p codecraft-syntax -- --ignored --nocapture`
    #[test]
    #[ignore = "timing, run by hand"]
    fn timing_on_50k_lines() {
        let one = "export function load(id: string) {\n  if (id) {\n    return db.get(`a ${id}`, { x: 1, y: [1, 2] });\n  }\n}\n";
        let mut b = Buffer::from_text(&one.repeat(10_000));
        let t = std::time::Instant::now();
        let mut parsed = parsed(Lang::TypeScript, b.rope());
        println!("parse {:?}", t.elapsed());
        let mid = b.len_chars() / 2;
        b.take_edits();
        b.insert(mid, "x").unwrap();
        let t = std::time::Instant::now();
        parsed.edit(&b.take_edits(), b.rope());
        println!("reparse after a keypress {:?}", t.elapsed());
        let half = parsed.runs(b.rope(), mid..mid + 3000);
        let all = parsed.runs(b.rope(), 0..b.rope().len_bytes());
        let kind = |runs: &[(Range<usize>, Kind)], at: usize| runs.iter().find(|(r, _)| r.contains(&at)).map(|r| r.1);
        assert!((0..3000).step_by(7).all(|i| kind(&half, i) == kind(&all, mid + i)));
        b.insert(mid, " ").unwrap();
        let t = std::time::Instant::now();
        parsed.edit(&b.take_edits(), b.rope());
        println!("reparse after a second keypress {:?}", t.elapsed());
        let t = std::time::Instant::now();
        parsed.runs(b.rope(), mid..mid + 3000);
        println!("colours for one screen {:?}", t.elapsed());
        let t = std::time::Instant::now();
        parsed.snapshot().structure(b.rope());
        println!("structure {:?}", t.elapsed());
    }
}
