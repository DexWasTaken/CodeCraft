//! Names in TypeScript and JavaScript. `let` and `const` belong to their block, `var` to the function.

use tree_sitter::Node;

use super::bits::{ANY, HOLDS, PUBLIC, SPACE};
use super::{Import, Kind, NONE, Role, Walker, is};
use crate::tree::nth;

/// The node with the last name of an expression or type.
fn leaf(node: Node) -> Option<Node> {
    match node.kind() {
        "identifier" | "type_identifier" => Some(node),
        "member_expression" | "nested_identifier" => node.child_by_field_name("property"),
        "nested_type_identifier" | "generic_type" => leaf(node.child_by_field_name("name")?),
        "non_null_expression" => leaf(node.named_child(0)?),
        _ => None,
    }
}

/// What may stand between an object literal or type and what it is the value of.
const WRAPS: [&str; 11] = [
    "as_expression",
    "satisfies_expression",
    "parenthesized_expression",
    "union_type",
    "intersection_type",
    "parenthesized_type",
    "type_arguments",
    "generic_type",
    "readonly_type",
    "array_type",
    "type_annotation",
];

/// The module in `require('x')`, `import('x')` or `await import('x')`.
fn required<'t>(value: Option<Node<'t>>, text: &str) -> Option<Node<'t>> {
    let value = value?;
    let call = if value.kind() == "await_expression" { value.named_child(0)? } else { value };
    let function = call.child_by_field_name("function").filter(|_| call.kind() == "call_expression")?;
    if function.kind() != "import" && text.get(function.byte_range()) != Some("require") {
        return None;
    }
    let string = call.child_by_field_name("arguments")?.named_child(0)?;
    (string.kind() == "string").then_some(string)
}

fn unquoted(text: &str) -> &str {
    text.trim_matches(['"', '\''])
}

/// What a name on its own is in a pattern.
enum Binding<'t> {
    /// Part of a declaration, and whether that is a `var`.
    Variable(Node<'t>, bool),
    Parameter,
    /// Also `[a, b] = …`, which changes variables that are there already.
    No,
}

impl Walker<'_> {
    pub(super) fn js(&mut self, node: Node, above: &[Node]) -> bool {
        let parent = above.last().map_or("", |p| p.kind());
        match node.kind() {
            "comment" | "regex" => return false,
            "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "generator_function"
            | "arrow_function"
            | "method_definition"
            | "function_signature"
            | "method_signature"
            | "abstract_method_signature"
            | "function_type"
            | "constructor_type"
            | "call_signature"
            | "construct_signature"
            | "class_static_block" => {
                self.enter(node, Kind::Function);
            }
            // The keyword `class` is a node too.
            "class_declaration" | "abstract_class_declaration" | "class" | "interface_declaration" | "type_alias_declaration" if node.is_named() => {
                self.enter(node, Kind::Block);
                self.js_bases(node);
            }
            "statement_block" if matches!(parent, "internal_module" | "module") => {
                let name = above.last().and_then(|p| p.child_by_field_name("name"));
                let space = self.js_entry(name);
                let scope = self.enter(node, if space == NONE { Kind::Block } else { Kind::Module });
                self.scopes[scope as usize].space = space;
            }
            "statement_block" | "for_statement" | "for_in_statement" | "catch_clause" | "switch_body" | "conditional_type" | "index_signature" => {
                self.enter(node, Kind::Block);
            }
            "class_body" => {
                let class = above.last().and_then(|p| p.child_by_field_name("name"));
                let class = match class {
                    Some(_) => self.js_entry(class),
                    None => self.js_holder(&above[..above.len() - 1]),
                };
                self.classes.push((node.end_byte(), class));
            }
            "import_statement" => self.es = true,
            "export_statement" => {
                self.es = true;
                self.js_export(node);
            }
            "default" if parent == "export_statement" => self.js_default(node, above),
            "default" if matches!(parent, "export_specifier" | "import_specifier") => self.js_name(node, above),
            "assignment_expression" => self.js_module_exports(node),
            "string" => self.js_string(node, above),
            "identifier"
            | "type_identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern" => self.js_name(node, above),
            _ => {}
        }
        true
    }

    fn js_entry(&self, node: Option<Node>) -> u32 {
        node.and_then(leaf).map_or(NONE, |n| self.entry_at(n.start_byte()))
    }

    fn js_bases(&mut self, node: Node) {
        let Some(name) = node.child_by_field_name("name") else { return };
        let mut bases = Vec::new();
        if node.kind() == "type_alias_declaration" {
            bases.extend(node.child_by_field_name("value"));
        }
        let mut lists: Vec<Node> = node.named_children(&mut node.walk()).collect();
        while let Some(list) = lists.pop() {
            if matches!(list.kind(), "class_heritage" | "extends_clause" | "implements_clause" | "extends_type_clause") {
                let inner: Vec<Node> = list.named_children(&mut list.walk()).collect();
                bases.extend(inner.iter().copied());
                lists.extend(inner);
            }
        }
        // In the order they are written: the first is what `super` means.
        bases.sort_by_key(Node::start_byte);
        self.bases
            .extend(bases.into_iter().filter_map(leaf).map(|b| (name.start_byte(), b.start_byte())));
    }

    /// The definition an object or class is the value of. `above` is what is around it.
    fn js_holder(&self, above: &[Node]) -> u32 {
        let Some(owner) = above.iter().rev().find(|n| !WRAPS.contains(&n.kind())) else {
            return NONE;
        };
        let name = match owner.kind() {
            "variable_declarator" if owner.child_by_field_name("type").is_some() => None,
            "variable_declarator" | "type_alias_declaration" | "property_signature" | "public_field_definition" => owner.child_by_field_name("name"),
            "pair" => owner.child_by_field_name("key"),
            "export_statement" => owner.children(&mut owner.walk()).find(|c| c.kind() == "default"),
            _ => None,
        };
        let entry = name.map_or(NONE, |n| self.entry_at(n.start_byte()));
        match self.names.get(entry as usize) {
            Some(n) if n.role.defines() => entry,
            _ => NONE,
        }
    }

    /// What `node.name` hangs on.
    fn js_owner(&self, node: Option<Node>) -> u32 {
        match node.map_or("", |n| n.kind()) {
            "this" => self.class(),
            "super" => self.base(self.class()),
            _ => self.js_entry(node),
        }
    }

    fn js_import(&mut self, path: &str, name: &str, alias: &str, public: bool) -> u32 {
        let import = Import {
            path: self.path(path),
            on: NONE,
            name: name.to_owned(),
            alias: alias.to_owned(),
            space: NONE,
            public,
        };
        self.imports.push(import);
        self.imports.len() as u32 - 1
    }

    /// `export default a`, and `export * from`.
    fn js_export(&mut self, node: Node) {
        let children: Vec<Node> = node.children(&mut node.walk()).collect();
        let has = |kind| children.iter().any(|c| c.kind() == kind);
        if let Some(source) = node.child_by_field_name("source") {
            if has("*") {
                self.js_import(unquoted(self.text_of(source)), "*", "", true);
            }
        } else if has("default") {
            let declared = node.child_by_field_name("declaration").and_then(|d| d.child_by_field_name("name"));
            let value = node.child_by_field_name("value");
            let value = value.and_then(|v| if v.kind() == "identifier" { Some(v) } else { v.child_by_field_name("name") });
            if let Some(name) = declared.or(value) {
                self.exports.push(("default".into(), name.start_byte()));
            }
        }
    }

    /// A default export without a name of its own is called `default`.
    fn js_default(&mut self, node: Node, above: &[Node]) {
        if self.exports.last().is_some_and(|e| e.0 == "default" && e.1 > node.start_byte()) {
            return;
        }
        let value = above.last().and_then(|p| p.child_by_field_name("value"));
        let holds = if value.is_some_and(holds) { HOLDS } else { 0 };
        self.add(node, Role::Top, NONE, ANY | PUBLIC | holds);
    }

    /// `module.exports = …`
    fn js_module_exports(&mut self, node: Node) {
        let (Some(left), Some(right)) = (node.child_by_field_name("left"), node.child_by_field_name("right")) else {
            return;
        };
        if left.kind() != "member_expression" || self.text_of(left) != "module.exports" {
            return;
        }
        if right.kind() != "object" {
            self.exports.extend(leaf(right).map(|l| ("default".to_owned(), l.start_byte())));
            return;
        }
        let parts: Vec<Node> = right.named_children(&mut right.walk()).collect();
        for part in parts {
            let name = match part.kind() {
                "shorthand_property_identifier" => Some(part),
                "pair" => part.child_by_field_name("key"),
                _ => part.child_by_field_name("name"),
            };
            // What a key is set to says more than the key.
            let value = part.child_by_field_name("value").filter(|v| v.kind() == "identifier");
            if let Some(name) = name {
                self.exports.push((self.text_of(name).to_owned(), value.unwrap_or(name).start_byte()));
            }
        }
    }

    /// A string that names a module leads to its file.
    fn js_string(&mut self, node: Node, above: &[Node]) {
        let Some(&p) = above.last() else { return };
        let source = match p.kind() {
            "import_statement" | "export_statement" | "import_require_clause" => is(p, "source", node),
            "arguments" => required(nth(above, 1), self.text) == Some(node),
            _ => false,
        };
        let path = unquoted(self.text_of(node));
        if source && !path.is_empty() {
            let entry = self.add_text(path, node.start_byte() + 1, node.start_position().row, Role::Module, NONE, ANY);
            self.name(entry).to = self.path(path);
        } else {
            self.js_styles(node, above);
        }
    }

    fn js_name(&mut self, node: Node, above: &[Node]) {
        let Some(&p) = above.last() else { return };
        let text = self.text_of(node);
        if text == "_" {
            return;
        }
        let outer = nth(above, 1);
        match p.kind() {
            "function_declaration" | "generator_function_declaration" | "function_signature" if is(p, "name", node) => {
                self.define(node, self.outside(p), NONE, ANY | exported(above));
            }
            "class_declaration" | "abstract_class_declaration" | "interface_declaration" | "type_alias_declaration" | "enum_declaration"
                if is(p, "name", node) =>
            {
                self.define(node, self.outside(p), NONE, ANY | HOLDS | exported(above));
            }
            "internal_module" | "module" if is(p, "name", node) => {
                self.define(node, self.scope(), NONE, ANY | SPACE | exported(above));
            }
            "function_expression" | "generator_function" | "class" if is(p, "name", node) => {
                let entry = self.add(node, Role::Local, NONE, ANY | if p.kind() == "class" { HOLDS } else { 0 });
                self.declare(self.scope(), entry, 0, usize::MAX);
            }
            "type_parameter" | "mapped_type_clause" if is(p, "name", node) => {
                self.define(node, self.scope(), NONE, ANY);
            }
            "infer_type" if p.named_child(0) == Some(node) => {
                let around = above.iter().rev().find(|n| n.kind() == "conditional_type").map(|n| n.id());
                let scope = self.open.iter().rev().find(|o| Some(self.at(o.1).node) == around);
                self.define(node, scope.map_or(self.scope(), |o| o.1), NONE, ANY);
            }
            "enum_body" | "enum_assignment" if node.kind() == "property_identifier" => {
                let list = above.iter().rev().find(|n| n.kind() == "enum_declaration");
                let on = self.js_entry(list.and_then(|e| e.child_by_field_name("name")));
                self.add(node, Role::Member, on, ANY);
            }
            "method_definition" | "public_field_definition" | "abstract_method_signature" | "method_signature" | "property_signature"
                if is(p, "name", node) =>
            {
                self.js_member(node, p, above);
            }
            "field_definition" if is(p, "property", node) => {
                let class = self.class();
                self.add(node, Role::Member, class, ANY);
            }
            "pair" if is(p, "key", node) => {
                let on = self.js_holder(&above[..above.len() - 2]);
                let holds = if p.child_by_field_name("value").is_some_and(holds) { HOLDS } else { 0 };
                self.add(node, if on == NONE { Role::Key } else { Role::Member }, on, ANY | holds);
            }
            "object" if node.kind() == "shorthand_property_identifier" => {
                let on = self.js_holder(&above[..above.len() - 1]);
                self.add_use(node, ANY);
                self.add(node, if on == NONE { Role::Key } else { Role::Member }, on, ANY);
            }
            "jsx_attribute" => {
                self.add(node, Role::Key, NONE, ANY);
            }
            "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element" if text.starts_with(char::is_lowercase) => {}
            "jsx_namespace_name" => {}
            "index_signature" if is(p, "name", node) => {}
            "member_expression" | "nested_identifier" if is(p, "property", node) => {
                let object = p.child_by_field_name("object");
                let assigned = outer.is_some_and(|o| o.kind() == "assignment_expression" && is(o, "left", p));
                let exports = object.is_some_and(|o| matches!(self.text_of(o), "exports" | "module.exports"));
                if assigned && exports {
                    self.add(node, Role::Top, NONE, ANY | PUBLIC);
                    return;
                }
                let on = self.js_owner(object);
                let entry = self.add(node, Role::Attr, on, ANY);
                if assigned && on != NONE && object.is_some_and(|o| o.kind() == "this") {
                    self.assigned.push(entry);
                }
            }
            "nested_type_identifier" if is(p, "name", node) => {
                let on = self.js_entry(p.child_by_field_name("module"));
                self.add(node, Role::Attr, on, ANY);
            }
            "import_clause" | "namespace_import" | "import_specifier" | "import_require_clause" | "namespace_export" => {
                self.js_import_name(node, p, above);
            }
            "export_specifier" => self.js_export_name(node, p, above),
            "pair_pattern" if is(p, "key", node) => match self.js_required(node, above) {
                Some(path) => {
                    let import = self.js_import(&path, text, "", false);
                    self.imported(node, import, None);
                }
                None => {
                    self.add(node, Role::Attr, NONE, ANY);
                }
            },
            _ => self.js_variable(node, above),
        }
    }

    /// The module `node`, in the pattern of a declaration, comes from.
    fn js_required(&self, node: Node, above: &[Node]) -> Option<String> {
        let declarator = above.iter().rev().find(|n| n.kind() == "variable_declarator")?;
        let inside = declarator.child_by_field_name("name")?.byte_range().contains(&node.start_byte());
        let string = required(declarator.child_by_field_name("value"), self.text).filter(|_| inside)?;
        Some(unquoted(self.text_of(string)).to_owned())
    }

    /// A name on its own: a new variable or parameter, or a use of one.
    fn js_variable(&mut self, node: Node, above: &[Node]) {
        let shorthand = node.kind() == "shorthand_property_identifier_pattern";
        match binding(node, above, self.text) {
            Binding::Variable(declaration, var) => {
                let scope = if var { self.whole(self.scope()) } else { self.scope() };
                if let Some(path) = self.js_required(node, above) {
                    let text = self.text_of(node);
                    let key = above.last().filter(|p| p.kind() == "pair_pattern").and_then(|p| p.child_by_field_name("key"));
                    let name = key.map_or(if shorthand { text } else { "" }, |k| self.text_of(k));
                    let import = self.js_import(&path, name, text, exported(above) != 0);
                    return self.imported(node, import, Some(scope));
                }
                let plain = is(declaration, "name", node) && declaration.child_by_field_name("type").is_none();
                let value = declaration.child_by_field_name("value").filter(|_| plain);
                let holds = if value.is_some_and(holds) { HOLDS } else { 0 };
                self.define(node, scope, NONE, ANY | holds | exported(above));
            }
            Binding::Parameter => {
                self.define(node, self.scope(), NONE, ANY);
                // `constructor(private db: Db)` makes a field as well.
                let modifier = |p: &Node| p.named_children(&mut p.walk()).any(|c| c.kind() == "accessibility_modifier");
                let class = self.class();
                if class != NONE && above.last().is_some_and(modifier) {
                    self.add(node, Role::Member, class, ANY);
                }
            }
            Binding::No => {
                self.add_use(node, ANY);
            }
        }
        if shorthand {
            self.add(node, Role::Attr, NONE, ANY);
        }
    }

    /// The name of a method, field or property.
    fn js_member(&mut self, node: Node, member: Node, above: &[Node]) {
        let around = nth(above, 1).map_or("", |a| a.kind());
        let on = match around {
            "class_body" => self.class(),
            "interface_body" => self.js_entry(nth(above, 2).and_then(|i| i.child_by_field_name("name"))),
            _ => self.js_holder(&above[..above.len().saturating_sub(2)]),
        };
        let key = on == NONE && member.kind() == "method_definition" && around == "object";
        self.add(node, if key { Role::Key } else { Role::Member }, on, ANY);
    }

    fn js_import_name(&mut self, node: Node, p: Node, above: &[Node]) {
        let text = self.text_of(node);
        let source = above.iter().rev().find_map(|n| n.child_by_field_name("source"));
        let path = source.map(|s| unquoted(self.text_of(s))).unwrap_or_default();
        let scope = self.scope();
        let alias = p.child_by_field_name("alias");
        let (name, called, public) = match p.kind() {
            "import_clause" => ("default", text, false),
            "import_specifier" if alias == Some(node) => {
                let name = p.child_by_field_name("name").map(|n| unquoted(self.text_of(n)));
                (name.unwrap_or_default(), text, false)
            }
            "import_specifier" => (text, if alias.is_some() { "" } else { text }, false),
            kind => ("", text, kind == "namespace_export"),
        };
        let import = self.js_import(path, name, called, public);
        self.imported(node, import, (!public && !called.is_empty()).then_some(scope));
    }

    /// `export { a as b }`, with or without `from`.
    fn js_export_name(&mut self, node: Node, p: Node, above: &[Node]) {
        let text = self.text_of(node);
        let name = p.child_by_field_name("name").unwrap_or(node);
        let alias = p.child_by_field_name("alias");
        let source = nth(above, 2).and_then(|e| e.child_by_field_name("source"));
        if let Some(source) = source {
            // With an alias only that is visible from outside.
            let outside = if alias.is_none() || alias == Some(node) { text } else { "" };
            let import = self.js_import(unquoted(self.text_of(source)), self.text_of(name), outside, !outside.is_empty());
            return self.imported(node, import, None);
        }
        if alias == Some(node) {
            let entry = self.add(node, Role::Use, NONE, ANY);
            self.name(entry).to = self.entry_at(name.start_byte());
        } else {
            let outside = alias.map_or(text, |a| self.text_of(a));
            self.exports.push((outside.to_owned(), node.start_byte()));
            self.add_use(node, ANY);
        }
    }
}

/// Whether a value is an object or class, whose members are then known.
fn holds(value: Node) -> bool {
    match value.kind() {
        "object" | "class" => true,
        "as_expression" | "satisfies_expression" => value.named_child(0).is_some_and(holds),
        _ => false,
    }
}

/// `PUBLIC` for what stands in an `export`, also with `declare` or `const` in between.
fn exported(above: &[Node]) -> u8 {
    let mut near = above.iter().rev().take_while(|n| !matches!(n.kind(), "statement_block" | "program"));
    if near.any(|n| n.kind() == "export_statement") { PUBLIC } else { 0 }
}

fn binding<'t>(node: Node<'t>, above: &[Node<'t>], text: &str) -> Binding<'t> {
    let mut inner = node;
    for (i, &outer) in above.iter().enumerate().rev() {
        match outer.kind() {
            "assignment_pattern" | "object_assignment_pattern" if !is(outer, "left", inner) => return Binding::No,
            "array_pattern" | "object_pattern" | "rest_pattern" | "assignment_pattern" | "object_assignment_pattern" | "pair_pattern" => inner = outer,
            "variable_declarator" if is(outer, "name", inner) => {
                return Binding::Variable(outer, i > 0 && above[i - 1].kind() == "variable_declaration");
            }
            "for_in_statement" if is(outer, "left", inner) => {
                return match outer.child_by_field_name("kind") {
                    Some(kind) => Binding::Variable(outer, text.get(kind.byte_range()) == Some("var")),
                    None => Binding::No,
                };
            }
            "required_parameter" | "optional_parameter" if is(outer, "pattern", inner) || is(outer, "name", inner) => return Binding::Parameter,
            "formal_parameters" => return Binding::Parameter,
            "arrow_function" | "catch_clause" if is(outer, "parameter", inner) => return Binding::Parameter,
            _ => return Binding::No,
        }
    }
    Binding::No
}
