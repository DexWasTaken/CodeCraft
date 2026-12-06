//! Names in Rust. Every `let` is a new variable, usable after its statement. Macro arguments are loose
//! tokens, so there a name goes by what is written around it.

use tree_sitter::Node;

use super::bits::{ANY, FILE, HOLDS, MACRO, SPACE, TYPE, VALUE};
use super::{Import, Kind, NONE, Role, Walker, is};
use crate::tree::nth;

/// The node with the last name of a path or type.
fn leaf(node: Node) -> Option<Node> {
    match node.kind() {
        "identifier" | "type_identifier" | "field_identifier" | "self" | "super" | "crate" => Some(node),
        "scoped_identifier" | "scoped_type_identifier" => node.child_by_field_name("name"),
        "generic_type" | "generic_type_with_turbofish" | "reference_type" | "pointer_type" => leaf(node.child_by_field_name("type")?),
        "dynamic_type" | "abstract_type" => leaf(node.child_by_field_name("trait")?),
        "generic_function" => leaf(node.child_by_field_name("function")?),
        "field_expression" => node.child_by_field_name("field"),
        _ => None,
    }
}

impl Walker<'_> {
    pub(super) fn rust(&mut self, node: Node, above: &[Node]) -> bool {
        match node.kind() {
            "lifetime" | "label" | "visibility_modifier" | "token_tree_pattern" | "line_comment" | "block_comment" => return false,
            "attribute_item" | "inner_attribute_item" => self.attribute = node.end_byte(),
            "use_declaration" => self.used = node.byte_range(),
            "use_wildcard" => self.rust_wildcard(node, above),
            "mod_item" if node.child_by_field_name("body").is_some() => {
                self.enter(node, Kind::Module);
            }
            "function_item" | "function_signature_item" | "closure_expression" => {
                self.enter(node, Kind::Function);
            }
            "impl_item" | "trait_item" | "struct_item" | "enum_item" | "union_item" | "type_item" | "block" | "match_arm" | "if_expression"
            | "while_expression" | "for_expression" => {
                self.enter(node, Kind::Block);
                self.rust_bases(node);
            }
            "declaration_list" | "field_declaration_list" | "enum_variant_list" => {
                let class = above
                    .last()
                    .and_then(|p| p.child_by_field_name(if p.kind() == "impl_item" { "type" } else { "name" }));
                if above
                    .last()
                    .is_some_and(|p| !matches!(p.kind(), "enum_variant" | "mod_item" | "foreign_mod_item"))
                {
                    let class = self.rust_entry(class);
                    self.classes.push((node.end_byte(), class));
                }
            }
            "string_content" if nth(above, 1).is_some_and(|n| n.kind() == "token_tree") => self.rust_format(node),
            "identifier" | "type_identifier" | "field_identifier" | "shorthand_field_identifier" | "self" | "super" | "crate" => {
                self.rust_name(node, above);
            }
            _ => {}
        }
        true
    }

    fn rust_entry(&self, node: Option<Node>) -> u32 {
        node.and_then(leaf).map_or(NONE, |n| self.entry_at(n.start_byte()))
    }

    fn rust_bases(&mut self, node: Node) {
        let name = node
            .child_by_field_name(if node.kind() == "impl_item" { "type" } else { "name" })
            .and_then(leaf);
        let Some(name) = name else { return };
        let base = node.child_by_field_name(if node.kind() == "impl_item" { "trait" } else { "type" });
        let mut bases: Vec<Node> = if matches!(node.kind(), "impl_item" | "type_item") {
            base.into_iter().collect()
        } else {
            Vec::new()
        };
        if let Some(bounds) = node.child_by_field_name("bounds") {
            bases.extend(bounds.named_children(&mut bounds.walk()));
        }
        self.bases
            .extend(bases.into_iter().filter_map(leaf).map(|b| (name.start_byte(), b.start_byte())));
    }

    /// Define `node`, the name of the item `item`.
    fn rust_item(&mut self, node: Node, item: Node, bits: u8) -> u32 {
        let scope = self.outside(item);
        let top = self.at(scope).kind == Kind::Module;
        let (role, on) = if top { (Role::Top, self.at(scope).space) } else { (Role::Local, NONE) };
        let entry = self.add(node, role, on, bits);
        self.declare(scope, entry, 0, usize::MAX);
        entry
    }

    fn rust_name(&mut self, node: Node, above: &[Node]) {
        let Some(&p) = above.last() else { return };
        let text = self.text_of(node);
        if text == "_" {
            return;
        }
        let upper = text.starts_with(char::is_uppercase);
        // `#[cfg(test)]` is no use of something called `test`; `#[derive(Name)]` is one of `Name`.
        if node.start_byte() < self.attribute {
            if upper {
                self.add_use(node, ANY);
            }
            return;
        }
        if self.used.contains(&node.start_byte()) {
            return self.rust_use(node, p, above);
        }
        if matches!(p.kind(), "token_tree" | "token_repetition") {
            return self.rust_token(node, text);
        }
        if matches!(text, "self" | "super" | "crate") {
            match p.kind() {
                "scoped_identifier" | "scoped_type_identifier" if is(p, "name", node) => {
                    let on = self.rust_entry(p.child_by_field_name("path"));
                    self.add(node, Role::Path, on, TYPE);
                }
                "scoped_identifier" | "scoped_type_identifier" => {
                    self.add_use(node, TYPE);
                }
                _ => {}
            }
            return;
        }
        let outer = nth(above, 2);
        let member = outer.is_some_and(|o| matches!(o.kind(), "impl_item" | "trait_item"));
        let class = self.class();
        match p.kind() {
            "mod_item" => {
                let body = p.child_by_field_name("body").is_some();
                let entry = self.rust_item(node, p, TYPE | if body { SPACE } else { FILE });
                if body {
                    let scope = self.scope() as usize;
                    self.scopes[scope].space = entry;
                }
            }
            "function_item" | "function_signature_item" | "const_item" | "static_item" if is(p, "name", node) => {
                if member {
                    self.add(node, Role::Member, class, VALUE);
                } else {
                    self.rust_item(node, p, VALUE);
                }
            }
            "type_item" | "associated_type" if is(p, "name", node) => {
                if member {
                    self.add(node, Role::Member, class, TYPE);
                } else {
                    self.rust_item(node, p, TYPE | HOLDS);
                }
            }
            "struct_item" | "union_item" | "enum_item" | "trait_item" if is(p, "name", node) => {
                self.rust_item(node, p, TYPE | VALUE | HOLDS);
            }
            "macro_definition" => {
                self.rust_item(node, p, MACRO);
            }
            "enum_variant" if is(p, "name", node) => {
                self.add(node, Role::Member, class, TYPE | VALUE | HOLDS);
            }
            "field_declaration" if is(p, "name", node) => {
                let variant = outer.filter(|o| o.kind() == "enum_variant").and_then(|o| o.child_by_field_name("name"));
                let on = if variant.is_some() { self.rust_entry(variant) } else { class };
                self.add(node, Role::Member, on, VALUE);
            }
            "type_parameter" | "const_parameter" if is(p, "name", node) => {
                let entry = self.add(node, Role::Local, NONE, if p.kind() == "type_parameter" { TYPE } else { TYPE | VALUE });
                self.declare(self.scope(), entry, 0, usize::MAX);
            }
            "type_binding" if is(p, "name", node) => {}
            "field_expression" if is(p, "field", node) => {
                let value = p.child_by_field_name("value");
                let on = if value.is_some_and(|v| v.kind() == "self") {
                    class
                } else {
                    self.rust_entry(value)
                };
                self.add(node, Role::Attr, on, VALUE);
            }
            "field_initializer" if is(p, "field", node) => {
                let on = self.rust_entry(outer.and_then(|o| o.child_by_field_name("name")));
                self.add(node, Role::Attr, on, VALUE);
            }
            "shorthand_field_initializer" => {
                let on = self.rust_entry(outer.and_then(|o| o.child_by_field_name("name")));
                self.add_use(node, VALUE);
                self.add(node, Role::Attr, on, VALUE);
            }
            "field_pattern" if is(p, "name", node) => {
                let on = self.rust_entry(nth(above, 1).and_then(|s| s.child_by_field_name("type")));
                if node.kind() == "shorthand_field_identifier" {
                    self.rust_binding(node, above);
                }
                self.add(node, Role::Attr, on, VALUE);
            }
            "macro_invocation" => {
                self.add_use(node, MACRO);
            }
            "scoped_identifier" | "scoped_type_identifier" if is(p, "name", node) => {
                let on = self.rust_entry(p.child_by_field_name("path"));
                let bits = match nth(above, 1) {
                    Some(o) if is(o, "path", p) => TYPE,
                    Some(o) if o.kind() == "macro_invocation" => MACRO,
                    _ if node.kind() == "type_identifier" => TYPE,
                    _ => VALUE,
                };
                self.add(node, Role::Path, on, bits);
            }
            "extern_crate_declaration" => {
                let alias = p.child_by_field_name("alias").unwrap_or(node);
                if is(p, "name", node) {
                    self.rust_import(node, NONE, text, alias);
                } else {
                    self.rust_alias(node);
                }
            }
            _ if text == "Self" => {
                let entry = self.add(node, Role::Use, NONE, TYPE);
                self.name(entry).to = class;
            }
            _ if !upper && self.rust_binding(node, above) => {}
            "scoped_identifier" | "scoped_type_identifier" | "generic_type" | "generic_type_with_turbofish" => {
                self.add_use(node, TYPE);
            }
            _ => {
                self.add_use(node, if node.kind() == "type_identifier" { TYPE } else { VALUE });
            }
        }
    }

    /// Define `node` when it is a new variable in a pattern.
    fn rust_binding(&mut self, node: Node, above: &[Node]) -> bool {
        let mut inner = node;
        let mut place = None;
        for (i, &outer) in above.iter().enumerate().rev() {
            let always = (0, usize::MAX);
            place = match outer.kind() {
                "tuple_struct_pattern" | "struct_pattern" if is(outer, "type", inner) => return false,
                "field_pattern"
                | "tuple_struct_pattern"
                | "struct_pattern"
                | "tuple_pattern"
                | "slice_pattern"
                | "or_pattern"
                | "captured_pattern"
                | "ref_pattern"
                | "reference_pattern"
                | "mut_pattern" => {
                    inner = outer;
                    continue;
                }
                "let_declaration" if is(outer, "pattern", inner) => Some((outer.end_byte(), usize::MAX)),
                "parameter" if is(outer, "pattern", inner) => Some(always),
                "closure_parameters" => Some(always),
                "match_pattern" if !is(outer, "condition", inner) => Some((outer.start_byte(), usize::MAX)),
                "for_expression" if is(outer, "pattern", inner) => Some((outer.child_by_field_name("value").map_or(0, |v| v.end_byte()), usize::MAX)),
                "let_condition" if is(outer, "pattern", inner) => {
                    // Not in the `else` of an `if let`.
                    let branch = above[..i]
                        .iter()
                        .rev()
                        .find(|n| matches!(n.kind(), "if_expression" | "while_expression" | "match_arm"));
                    let until = branch.and_then(|b| b.child_by_field_name("consequence")).map_or(usize::MAX, |c| c.end_byte());
                    Some((outer.end_byte(), until))
                }
                _ => None,
            };
            break;
        }
        let Some((from, until)) = place else { return false };
        let scope = self.scope();
        let word = self.word(self.text_of(node));
        // `A(x) | B(x)` is one variable.
        let same = self.defs.get(&(scope, word)).and_then(|d| d.iter().find(|d| d.from == from && from > 0));
        if let Some(same) = same.map(|d| d.entry) {
            let entry = self.add(node, Role::Use, NONE, VALUE);
            self.name(entry).to = same;
        } else {
            let entry = self.add(node, Role::Local, NONE, VALUE);
            self.declare(scope, entry, from, until);
        }
        true
    }

    /// A name among the loose tokens of a macro call.
    fn rust_token(&mut self, node: Node, text: &str) {
        let before = self.text[..node.start_byte()].trim_end();
        let after = self.text[node.end_byte()..].trim_start();
        let path = after.starts_with("::");
        let bits = if path {
            TYPE
        } else if after.starts_with('!') && !after.starts_with("!=") {
            MACRO
        } else {
            TYPE | VALUE
        };
        let (role, rest) = match before.strip_suffix("::") {
            Some(rest) => (Role::Path, rest),
            None => (Role::Attr, before.strip_suffix('.').filter(|b| !b.ends_with('.')).unwrap_or_default()),
        };
        let rest = rest.trim_end();
        if rest.is_empty() {
            if text == "Self" {
                let class = self.class();
                let entry = self.add(node, Role::Use, NONE, TYPE);
                self.name(entry).to = class;
            } else if path || !matches!(text, "self" | "super" | "crate") {
                self.add_use(node, bits);
            }
            return;
        }
        let last = self.starts.len().checked_sub(1);
        let ends = last.map(|i| self.starts[i] + self.word_at(i as u32).len());
        let on = match last {
            _ if role == Role::Attr && word_before(rest) == "self" => self.class(),
            Some(i) if ends == Some(rest.len()) => i as u32,
            _ => NONE,
        };
        self.add(node, role, on, bits);
    }

    /// Variables written inside a format string: `"{name:?}"`.
    fn rust_format(&mut self, node: Node) {
        let text = self.text_of(node);
        let mut at = 0;
        while let Some(open) = text[at..].find('{').map(|o| at + o + 1) {
            at = open;
            if text[at..].starts_with('{') {
                at += 1;
                continue;
            }
            let len = text[at..].find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(text.len() - at);
            let name = &text[at..at + len];
            let Some(word) = self.words.get(name).copied().filter(|_| text[at + len..].starts_with(['}', ':'])) else {
                continue;
            };
            let byte = node.start_byte() + at;
            if let Some(def) = self.find(self.scope(), word, byte, VALUE, &(0..0)) {
                let row = node.start_position().row + text[..at].matches('\n').count();
                let entry = self.add_text(name, byte, row, Role::Use, NONE, VALUE);
                self.name(entry).to = def;
            }
        }
    }

    /// The path in front of the braces a name in a `use` stands in: `a::b` for `c` in `a::b::{c}`.
    fn rust_use_base(&self, node: Node, above: &[Node]) -> Option<usize> {
        let mut around = above.iter().rev().take_while(|n| n.kind() != "use_declaration");
        around.find_map(|n| {
            let path = n
                .child_by_field_name("path")
                .filter(|p| n.kind() == "scoped_use_list" && p.end_byte() <= node.start_byte())?;
            leaf(path).map(|l| l.start_byte())
        })
    }

    fn rust_use(&mut self, node: Node, p: Node, above: &[Node]) {
        let text = self.text_of(node);
        let outer = nth(above, 1);
        let scoped = p.kind() == "scoped_identifier";
        if p.kind() == "use_as_clause" && is(p, "alias", node) {
            return self.rust_alias(node);
        }
        let base = match p.child_by_field_name("path") {
            Some(path) if scoped && is(p, "name", node) => leaf(path).map(|l| l.start_byte()),
            _ => self.rust_use_base(node, above),
        };
        let on = base.map_or(NONE, |b| self.entry_at(b));
        // The last name of a path that isn't followed by more.
        let whole = if scoped { p } else { node };
        let around = if scoped { outer } else { Some(p) };
        let last = (!scoped || is(p, "name", node))
            && around.is_some_and(|a| match a.kind() {
                "use_as_clause" => is(a, "path", whole),
                kind => matches!(kind, "use_list" | "use_declaration"),
            });
        if last {
            let alias = around.and_then(|a| a.child_by_field_name("alias")).unwrap_or(node);
            let name = if text == "self" { "" } else { text };
            self.rust_import(node, on, name, alias);
        } else if on == NONE {
            let entry = self.add_use(node, TYPE);
            self.in_use.insert(entry, self.used.clone());
        } else {
            self.add(node, Role::Path, on, TYPE);
        }
    }

    fn rust_import(&mut self, node: Node, on: u32, name: &str, alias: Node) {
        let entry = self.add(node, Role::Import, on, ANY);
        self.name(entry).to = self.imports.len() as u32;
        // `a::b::{self}` is called `b` here.
        let named = alias != node || !name.is_empty();
        let called = if named { self.text_of(alias) } else { self.word_at(on) };
        let space = self.at(self.scope()).space;
        self.imports.push(Import {
            path: NONE,
            on,
            name: name.to_owned(),
            alias: called.to_owned(),
            space,
            public: true,
        });
        if alias == node {
            let word = self.word(called);
            self.declare_as(self.scope(), word, entry, 0, usize::MAX);
        }
    }

    /// The new name in `use a as b`, for the import before it.
    fn rust_alias(&mut self, node: Node) {
        let Some(import) = self.imports.len().checked_sub(1) else { return };
        let entry = self.add(node, Role::Import, NONE, ANY);
        self.name(entry).to = import as u32;

        self.declare(self.scope(), entry, 0, usize::MAX);
    }

    fn rust_wildcard(&mut self, node: Node, above: &[Node]) {
        let path = node.named_child(0).and_then(leaf).map(|l| l.start_byte());
        if let Some(byte) = path.or_else(|| self.rust_use_base(node, above)) {
            self.wild.push((self.imports.len(), byte));
            self.imports.push(Import {
                path: NONE,
                on: NONE,
                name: "*".into(),
                alias: String::new(),
                space: self.at(self.scope()).space,
                public: true,
            });
        }
    }
}

/// The word `text` ends with.
fn word_before(text: &str) -> &str {
    let start = text
        .rfind(|c: char| !c.is_alphanumeric() && c != '_')
        .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    &text[start..]
}
