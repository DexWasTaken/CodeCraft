//! Names in HTML, CSS and JSON: classes, ids, custom properties, animations and links to files. Scripts
//! use these too, in strings such as `className="box"` and `getElementById("box")`.

use std::collections::HashMap;

use tree_sitter::{Node, Tree};

use super::{NONE, Role, Walker, bits, style};
use crate::Lang;
use crate::tree::{self, nth};

/// Words in `animation:` that are not the name of one.
const ANIMATION_WORDS: [&str; 24] = [
    "none",
    "initial",
    "inherit",
    "unset",
    "revert",
    "auto",
    "linear",
    "ease",
    "ease-in",
    "ease-out",
    "ease-in-out",
    "step-start",
    "step-end",
    "infinite",
    "normal",
    "reverse",
    "alternate",
    "alternate-reverse",
    "forwards",
    "backwards",
    "both",
    "running",
    "paused",
    "revert-layer",
];

/// Attributes that hold ids of other elements.
const ID_LISTS: [&str; 8] = [
    "for",
    "form",
    "list",
    "headers",
    "popovertarget",
    "aria-labelledby",
    "aria-describedby",
    "aria-controls",
];

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

/// The name `text` starts with.
fn name_in(text: &str) -> &str {
    &text[..text.find(|c| !in_name(c)).unwrap_or(text.len())]
}

/// A file of this project in `src`, `href` or `@import`, as it is written, and as an import would have it.
fn link(value: &str) -> Option<(&str, String)> {
    let path = &value[..value.find(['?', '#']).unwrap_or(value.len())];
    if path.is_empty() || path.starts_with("//") || path.contains([':', '{', '<', '\n']) {
        return None;
    }
    let relative = !path.starts_with(['/', '.']);
    Some((path, if relative { format!("./{path}") } else { path.to_owned() }))
}

impl Walker<'_> {
    pub(super) fn html(&mut self, node: Node, above: &[Node]) -> bool {
        match node.kind() {
            "attribute" => self.html_attribute(node),
            "raw_text" => {
                let text = self.text;
                let read = |n: Node| text.get(n.byte_range()).unwrap_or_default().to_owned();
                match above.last().and_then(|p| tree::embedded(node, *p, read)) {
                    Some(Lang::Css) => self.inner(node, Lang::Css),
                    Some(Lang::Json) | None => {}
                    Some(lang) => self.inner(node, lang),
                }
            }
            _ => return true,
        }
        false
    }

    /// The names in a script or style.
    fn inner(&mut self, node: Node, lang: Lang) {
        let parsed = tree::inner_parser(lang, node).and_then(|mut p| p.parse(self.text, None));
        tree::walk(parsed.as_ref(), 0..usize::MAX, |node, above| {
            self.close(node.start_byte());
            if lang == Lang::Css { self.css(node, above) } else { self.js(node, above) }
        });
    }

    fn html_attribute(&mut self, node: Node) {
        let Some((name, value)) = node.named_child(0).zip(node.named_child(1)) else {
            return;
        };
        // Without its quotes; there is nothing in them when the value is empty.
        let value = if value.kind() == "quoted_attribute_value" {
            value.named_child(0)
        } else {
            Some(value)
        };
        let Some(value) = value else { return };
        let (text, start) = (self.text_of(value), value.start_byte());
        let name = self.text_of(name).to_ascii_lowercase();
        match name.as_str() {
            "class" => self.styles(text, start, Role::StyleUse, style::CLASS),
            "id" => self.styles(text, start, Role::StyleDef, style::ID | style::MAIN),
            "style" => self.variables(text, start, true),
            "src" | "href" => match text.strip_prefix('#') {
                Some(id) => self.styles(id, start + 1, Role::StyleUse, style::ID),
                None => self.link(text, start),
            },
            n if ID_LISTS.contains(&n) => self.styles(text, start, Role::StyleUse, style::ID),
            n if n.starts_with("on") && !text.contains("{{") => self.inner(value, Lang::JavaScript),
            _ => {}
        }
    }

    /// Add a name in the middle of some text.
    fn spot(&mut self, text: &str, start: usize, role: Role, bits: u8) -> u32 {
        // A string can go over several lines.
        let (mut row, from) = if self.last.1 <= start { (self.last.0, self.last.1) } else { (0, 0) };
        row += self.text[from..start].matches('\n').count();
        self.add_text(text, start, row, role, NONE, bits)
    }

    /// Every name in a list with spaces between them.
    fn styles(&mut self, text: &str, start: usize, role: Role, bits: u8) {
        let mut at = 0;
        for word in text.split(char::is_whitespace) {
            // Not the parts a template fills in.
            if !word.is_empty() && !word.contains(['{', '}', '<', '>', '$', '%', '"', '\'']) {
                self.spot(word, start + at, role, bits);
            }
            // Every kind of white space HTML has is one byte, but not every kind there is.
            at += word.len() + text[at + word.len()..].chars().next().map_or(0, char::len_utf8);
        }
    }

    /// The custom properties in some CSS in a string: `var(--x)`, and with `set` also `--x: …`.
    fn variables(&mut self, text: &str, start: usize, set: bool) {
        for (at, _) in text.match_indices("--") {
            let before = text[..at].trim_end();
            let name = name_in(&text[at..]);
            if name.len() <= 2 || text[..at].ends_with(in_name) {
                continue;
            }
            if before.ends_with("var(") {
                self.spot(name, start + at, Role::StyleUse, style::PROPERTY);
            } else if set && (before.is_empty() || before.ends_with(';')) {
                self.spot(name, start + at, Role::StyleDef, style::PROPERTY);
            }
        }
    }

    fn link(&mut self, text: &str, start: usize) {
        if let Some((shown, path)) = link(text) {
            let entry = self.spot(shown, start, Role::Module, bits::ANY);
            self.name(entry).to = self.path(&path);
        }
    }

    pub(super) fn css(&mut self, node: Node, above: &[Node]) -> bool {
        let parent = above.last().map_or("", |p| p.kind());
        match node.kind() {
            "comment" | "js_comment" => return false,
            "class_name" if parent == "class_selector" => {
                let main = if bare(above) { style::MAIN } else { 0 };
                self.add(node, Role::StyleDef, NONE, style::CLASS | main);
                return false;
            }
            "id_name" => {
                self.add(node, Role::StyleDef, NONE, style::ID);
            }
            "keyframes_name" => {
                self.add(node, Role::StyleDef, NONE, style::ANIMATION | style::MAIN);
            }
            "property_name" if self.text_of(node).starts_with("--") => {
                let main = if self.everywhere(above) { style::MAIN } else { 0 };
                self.add(node, Role::StyleDef, NONE, style::PROPERTY | main);
            }
            "plain_value" => {
                let text = self.text_of(node);
                if text.starts_with("--") {
                    self.add(node, Role::StyleUse, NONE, style::PROPERTY);
                } else if parent == "declaration" && !ANIMATION_WORDS.contains(&text) && self.animates(above) {
                    self.add(node, Role::StyleUse, NONE, style::ANIMATION);
                }
            }
            "string_value" if above.iter().any(|n| n.kind() == "import_statement") => {
                let text = self.text_of(node);
                self.link(text.trim_matches(['"', '\'']), node.start_byte() + 1);
            }
            _ => {}
        }
        true
    }

    /// Whether the declaration around a value is an animation.
    fn animates(&self, above: &[Node]) -> bool {
        let property = above.last().and_then(|d| d.named_child(0)).map_or("", |n| self.text_of(n));
        property.ends_with("animation") || property.ends_with("animation-name")
    }

    /// Whether the rule around a property is for the whole page.
    fn everywhere(&self, above: &[Node]) -> bool {
        let rule = nth(above, 2).filter(|r| r.kind() == "rule_set");
        let selectors = rule.and_then(|r| r.named_child(0)).map_or("", |s| self.text_of(s));
        let whole = selectors.split(',').all(|s| matches!(s.trim(), ":root" | "html" | ":host" | "body" | "*"));
        whole && !above.iter().any(|n| matches!(n.kind(), "media_statement" | "supports_statement"))
    }

    /// Style names in a string of a script.
    pub(super) fn js_styles(&mut self, node: Node, above: &[Node]) {
        let (text, start) = (self.text_of(node), node.start_byte() + 1);
        let Some(inner) = text.get(1..text.len().saturating_sub(1)).filter(|t| !t.is_empty()) else {
            return;
        };
        if inner.contains("var(") {
            return self.variables(inner, start, false);
        }
        if let Some(call) = nth(above, 1).filter(|c| c.kind() == "call_expression") {
            let function = call.child_by_field_name("function");
            let called = function.map_or("", |f| self.text_of(f));
            let method = called.rsplit('.').next().unwrap_or_default();
            match method {
                "getElementById" => return self.styles(inner, start, Role::StyleUse, style::ID),
                "getElementsByClassName" => return self.styles(inner, start, Role::StyleUse, style::CLASS),
                "add" | "remove" | "toggle" | "contains" | "replace" if called.contains("classList") => {
                    return self.styles(inner, start, Role::StyleUse, style::CLASS);
                }
                "setProperty" | "getPropertyValue" | "removeProperty" if inner.starts_with("--") => {
                    return self.styles(inner, start, Role::StyleUse, style::PROPERTY);
                }
                "querySelector" | "querySelectorAll" | "closest" | "matches" => return self.selector(inner, start),
                _ => {}
            }
        }
        // `className="a b"`, and the strings in `className={on ? "a" : clsx("b")}`.
        for (i, outer) in above.iter().enumerate().rev() {
            match outer.kind() {
                "jsx_attribute" => {
                    let name = outer.named_child(0).map_or("", |n| self.text_of(n));
                    let direct = i + 1 == above.len();
                    match name {
                        "className" | "class" => self.styles(inner, start, Role::StyleUse, style::CLASS),
                        "id" if direct => self.styles(inner, start, Role::StyleDef, style::ID | style::MAIN),
                        "htmlFor" if direct => self.styles(inner, start, Role::StyleUse, style::ID),
                        _ => {}
                    }
                    return;
                }
                // Those compare with something or are an index.
                "binary_expression" if !matches!(outer.child_by_field_name("operator").map(|o| o.kind()), Some("&&" | "||" | "??" | "+")) => return,
                "subscript_expression" | "statement_block" | "jsx_element" | "program" => return,
                _ => {}
            }
        }
    }

    /// The classes and ids in a selector.
    fn selector(&mut self, text: &str, start: usize) {
        let mut inside = false;
        for (at, c) in text.char_indices() {
            match c {
                '[' => inside = true,
                ']' => inside = false,
                '.' | '#' if !inside => {
                    let name = name_in(&text[at + 1..]);
                    if !name.is_empty() {
                        let kind = if c == '.' { style::CLASS } else { style::ID };
                        self.spot(name, start + at + 1, Role::StyleUse, kind);
                    }
                }
                _ => {}
            }
        }
    }

    /// Links to files, and keys with the `$ref`s that lead to them.
    pub(super) fn json(&mut self, tree: &Tree) {
        let refs = self.text.contains("\"$ref\"");
        let mut keys: HashMap<String, u32> = HashMap::new();
        let mut uses: Vec<(u32, String)> = Vec::new();
        // The keys around the current one, with where their values end.
        let mut around: Vec<(usize, String)> = Vec::new();
        tree::walk(Some(tree), 0..usize::MAX, |node, above| {
            while around.pop_if(|a| a.0 <= node.start_byte()).is_some() {}
            if node.kind() == "array" {
                around.push((node.end_byte(), "[]".to_owned()));
            }
            if node.kind() != "string" {
                return true;
            }
            let Some(text) = self.text_of(node).strip_prefix('"').and_then(|t| t.strip_suffix('"')) else {
                return false;
            };
            let start = node.start_byte() + 1;
            let pair = above.last().filter(|p| p.kind() == "pair");
            let key = pair.and_then(|p| p.child_by_field_name("key"));
            if let Some(pair) = pair.filter(|_| key == Some(node)) {
                if refs && !text.is_empty() {
                    let mut path = around.last().map_or(String::new(), |a| a.1.clone());
                    if !path.ends_with("[]") {
                        path = format!("{path}/{text}");
                        let entry = self.spot(text, start, Role::Local, bits::ANY);
                        keys.entry(path.clone()).or_insert(entry);
                    }
                    around.push((pair.end_byte(), path));
                }
            } else if let Some(path) = text.strip_prefix('#').filter(|_| key.is_some_and(|k| self.text_of(k) == "\"$ref\"")) {
                if let Some((_, last)) = path.rsplit_once('/').filter(|p| !p.1.is_empty()) {
                    let entry = self.spot(last, start + text.len() - last.len(), Role::Use, bits::ANY);
                    uses.push((entry, path.replace("~1", "/").replace("~0", "~")));
                }
            } else if text.starts_with("./") || text.starts_with("../") {
                self.link(text, start);
            }
            false
        });
        for (entry, path) in uses {
            if let Some(key) = keys.get(&path) {
                self.name(entry).to = *key;
            }
        }
    }
}

/// Whether the class here is all there is to a selector: `.a`, not `.a:hover` or `.b .a`.
fn bare(above: &[Node]) -> bool {
    let mut up = above.iter().rev();
    let alone = up.next().is_some_and(|s| s.named_child_count() == 1) && up.next().is_some_and(|s| s.kind() == "selectors");
    let top = up.skip(1).all(|n| !matches!(n.kind(), "media_statement" | "supports_statement" | "rule_set"));
    alone && top
}
