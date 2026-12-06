//! Names in Python. They belong to the whole function, class body or module, and the first place one is
//! set counts as its definition.

use tree_sitter::Node;

use super::bits::{ANY, HOLDS};
use super::{Import, Kind, NONE, Role, Walker, is};
use crate::tree::nth;

/// The node with the last name of an expression.
fn leaf(node: Node) -> Option<Node> {
    match node.kind() {
        "identifier" => Some(node),
        "attribute" => node.child_by_field_name("attribute"),
        "subscript" => leaf(node.child_by_field_name("value")?),
        "generic_type" | "type" => leaf(node.named_child(0)?),
        _ => None,
    }
}

impl Walker<'_> {
    pub(super) fn python(&mut self, node: Node, above: &[Node]) -> bool {
        match node.kind() {
            "comment" | "future_import_statement" => return false,
            "function_definition" | "lambda" => {
                self.enter(node, Kind::Function);
            }
            "parameters" => self.params = node.end_byte(),
            "list_comprehension" | "set_comprehension" | "dictionary_comprehension" | "generator_expression" => {
                self.enter(node, Kind::Block);
            }
            "block" if above.last().is_some_and(|p| p.kind() == "class_definition") => {
                let name = above.last().and_then(|p| p.child_by_field_name("name"));
                let class = self.python_entry(name);
                self.enter(node, Kind::Class);
                self.classes.push((node.end_byte(), class));
            }
            "class_definition" => {
                let name = node.child_by_field_name("name");
                let list = node.child_by_field_name("superclasses");
                if let (Some(name), Some(list)) = (name, list) {
                    let bases: Vec<Node> = list.named_children(&mut list.walk()).filter_map(leaf).collect();
                    self.bases.extend(bases.iter().map(|b| (name.start_byte(), b.start_byte())));
                }
            }
            "wildcard_import" => {
                let module = above.last().and_then(|p| p.child_by_field_name("module_name"));
                let path = module.map(|m| self.text_of(m)).unwrap_or_default();
                self.python_import(path, "*", "");
            }
            "global_statement" | "nonlocal_statement" => {
                let scope = self.whole(self.scope()) as usize;
                let names: Vec<Node> = node.named_children(&mut node.walk()).collect();
                for name in names {
                    let word = self.word(self.text_of(name));
                    self.scopes[scope].outer.push((word, node.kind() == "global_statement"));
                }
            }
            "identifier" => self.python_name(node, above),
            _ => {}
        }
        true
    }

    fn python_entry(&self, node: Option<Node>) -> u32 {
        node.and_then(leaf).map_or(NONE, |n| self.entry_at(n.start_byte()))
    }

    /// What `node.name` hangs on.
    fn python_owner(&self, node: Option<Node>) -> u32 {
        let Some(node) = node else { return NONE };
        let class = self.class();
        match node.kind() {
            "identifier" if matches!(self.text_of(node), "self" | "cls") && class != NONE => class,
            "call" if node.child_by_field_name("function").is_some_and(|f| self.text_of(f) == "super") => self.base(class),
            _ => self.python_entry(Some(node)),
        }
    }

    fn python_import(&mut self, path: &str, name: &str, alias: &str) -> u32 {
        // Spaces are allowed around the dots.
        let path: String = path.split_whitespace().collect();
        let import = Import {
            path: self.path(&path),
            on: NONE,
            name: name.to_owned(),
            alias: alias.to_owned(),
            space: NONE,
            public: self.at(self.whole(self.scope())).kind == Kind::Module,
        };
        self.imports.push(import);
        self.imports.len() as u32 - 1
    }

    /// A name that stands for an import, and with `local` is what it is called here.
    fn python_imported(&mut self, node: Node, import: u32, local: bool) {
        let scope = self.whole(self.scope());
        self.imported(node, import, local.then_some(scope));
    }

    fn python_module(&mut self, node: Node, path: &str) {
        let path: String = path.split_whitespace().collect();
        let entry = self.add(node, Role::Module, NONE, ANY);
        self.name(entry).to = self.path(&path);
    }

    fn python_name(&mut self, node: Node, above: &[Node]) {
        let Some(&p) = above.last() else { return };
        let text = self.text_of(node);
        if text == "_" {
            return;
        }
        let outer = nth(above, 1).map_or("", |o| o.kind());
        match p.kind() {
            "dotted_name" if matches!(outer, "import_statement" | "import_from_statement" | "aliased_import" | "relative_import") => {
                self.python_import_name(node, p, above);
            }
            "aliased_import" => {
                if let Some(import) = self.imports.len().checked_sub(1) {
                    self.python_imported(node, import as u32, true);
                }
            }
            "dotted_name" if p.named_child(0) != Some(node) => {
                let on = (self.names.len() as u32).checked_sub(1).unwrap_or(NONE);
                self.add(node, Role::Attr, on, ANY);
            }
            "dotted_name" if outer == "case_pattern" && p.named_child_count() == 1 => self.python_set(node, 0),
            "function_definition" | "class_definition" if is(p, "name", node) => {
                let scope = self.python_scope(self.outside(p), text);
                let holds = if p.kind() == "class_definition" { HOLDS } else { 0 };
                self.define(node, scope, NONE, ANY | holds);
            }
            "attribute" if is(p, "attribute", node) => {
                let object = p.child_by_field_name("object");
                let on = self.python_owner(object);
                let entry = self.add(node, Role::Attr, on, ANY);
                let own = on != NONE && on == self.class() && object.is_some_and(|o| o.kind() == "identifier");
                if own && set(p, &above[..above.len() - 1]) {
                    self.assigned.push(entry);
                }
            }
            "keyword_argument" if is(p, "name", node) => {
                let call = nth(above, 2).filter(|c| c.kind() == "call").and_then(|c| c.child_by_field_name("function"));
                let on = self.python_owner(call);
                self.add(node, Role::Key, on, ANY);
            }
            "keyword_pattern" if p.named_child(0) == Some(node) => {
                self.add(node, Role::Key, NONE, ANY);
            }
            "global_statement" | "nonlocal_statement" => {
                let around = self.at(self.whole(self.scope())).parent;
                let scope = if p.kind() == "global_statement" || around == NONE { 0 } else { around };
                self.add_use_in(node, ANY, scope);
            }
            "named_expression" if is(p, "name", node) => self.python_set(node, 0),
            _ if above.iter().rev().take(2).any(|n| n.kind() == "type_alias_statement" && is_left(*n, node)) => self.python_set(node, HOLDS),
            _ if parameter(node, above) => {
                let function = above.iter().rev().find(|n| matches!(n.kind(), "function_definition" | "lambda"));
                let on = self.python_entry(function.and_then(|f| f.child_by_field_name("name")));
                let scope = self.whole(self.scope());
                self.define(node, scope, on, ANY);
            }
            _ if set(node, above) => {
                // The variable of a comprehension stays inside it.
                let around = above.iter().rev().find(|n| !PATTERNS.contains(&n.kind()));
                if around.is_some_and(|n| n.kind() == "for_in_clause") {
                    self.define(node, self.scope(), NONE, ANY);
                } else {
                    self.python_set(node, 0);
                }
            }
            _ => {
                // Types and defaults of parameters are worked out outside the function.
                let scope = self.scope();
                let around = self.at(scope).parent;
                let outside = node.start_byte() < self.params && around != NONE;
                self.add_use_in(node, ANY, if outside { around } else { scope });
            }
        }
    }

    /// Where a name set in `scope` belongs.
    fn python_scope(&self, scope: u32, text: &str) -> u32 {
        let whole = self.whole(scope);
        let word = self.words.get(text).copied();
        match self.at(whole).outer.iter().find(|o| Some(o.0) == word) {
            Some((_, true)) => 0,
            Some((_, false)) => {
                let mut at = self.at(whole).parent;
                while at != NONE && (self.at(at).kind != Kind::Function || self.first(at, text).is_none()) {
                    at = self.at(at).parent;
                }
                if at == NONE { whole } else { at }
            }
            None => whole,
        }
    }

    fn python_set(&mut self, node: Node, bits: u8) {
        let scope = self.python_scope(self.scope(), self.text_of(node));
        self.define(node, scope, NONE, ANY | bits);
    }

    /// A name in `import a.b` or `from a.b import c`.
    fn python_import_name(&mut self, node: Node, dotted: Node, above: &[Node]) {
        let text = self.text_of(node);
        let upto = |from: usize| self.text.get(from..node.end_byte()).unwrap_or_default();
        let aliased = nth(above, 1).filter(|n| n.kind() == "aliased_import");
        let alias = aliased.and_then(|a| a.child_by_field_name("alias")).map(|a| self.text_of(a));
        let statement = above.iter().rev().find(|n| matches!(n.kind(), "import_statement" | "import_from_statement"));
        match statement.and_then(|s| s.child_by_field_name("module_name")) {
            Some(module) if node.start_byte() < module.end_byte() => {
                let path = upto(module.start_byte());
                self.python_module(node, path);
            }
            Some(module) => {
                let import = self.python_import(self.text_of(module), text, alias.unwrap_or(text));
                self.python_imported(node, import, aliased.is_none());
            }
            None if aliased.is_none() && dotted.named_child(0) == Some(node) => {
                let import = self.python_import(text, "", text);
                self.python_imported(node, import, true);
            }
            None => {
                let path = upto(dotted.start_byte());
                // The whole path is there.
                if aliased.is_some() && node.end_byte() == dotted.end_byte() {
                    self.python_import(path, "", alias.unwrap_or_default());
                }
                self.python_module(node, path);
            }
        }
    }
}

fn is_left(statement: Node, node: Node) -> bool {
    statement.child_by_field_name("left").is_some_and(|l| l.byte_range() == node.byte_range())
}

const PATTERNS: [&str; 5] = ["pattern_list", "tuple_pattern", "list_pattern", "list_splat_pattern", "as_pattern_target"];

/// Whether `node` is given a value where it stands: in an assignment, a `for`, a `with`, an `except` or a
/// `case`.
fn set(node: Node, above: &[Node]) -> bool {
    let mut inner = node;
    for &outer in above.iter().rev() {
        match outer.kind() {
            kind if PATTERNS.contains(&kind) => inner = outer,
            "assignment" | "for_statement" | "for_in_clause" => return is(outer, "left", inner),
            "as_pattern" => return is(outer, "alias", inner) || outer.named_child(0) != Some(inner),
            "except_clause" => return is(outer, "alias", inner),
            "splat_pattern" => return true,
            _ => return false,
        }
    }
    false
}

fn parameter(node: Node, above: &[Node]) -> bool {
    let mut inner = node;
    for &outer in above.iter().rev() {
        match outer.kind() {
            "default_parameter" | "typed_default_parameter" if !is(outer, "name", inner) => return false,
            "typed_parameter" if is(outer, "type", inner) => return false,
            "default_parameter" | "typed_default_parameter" | "typed_parameter" | "list_splat_pattern" | "dictionary_splat_pattern" | "tuple_pattern" => {
                inner = outer;
            }
            "parameters" | "lambda_parameters" => return true,
            _ => return false,
        }
    }
    false
}
