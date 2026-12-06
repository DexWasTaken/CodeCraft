//! Every name in a file: what it is, what it hangs on and which definition in the same file it means.
//! This goes by scopes and imports only; types are not worked out. `codecraft-model` puts the files of a
//! project together.

mod js;
mod python;
mod rust;
mod web;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ropey::Rope;
use tree_sitter::{Node, Parser};

use crate::Lang;
use crate::tree::{self, Snapshot, Symbol, SymbolKind};

/// No name, import or path.
pub const NONE: u32 = u32::MAX;

/// What a name is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A definition other files can get at. `on` is the namespace or inline module around it.
    Top,
    /// Part of a class, struct, enum or object. `on` is the name of that, which can be a use of it.
    Member,
    /// A key in an object whose type isn't known, or an argument by name. `on` is what is called.
    Key,
    /// A variable or parameter, or a definition inside a function. `on` is the function of a Python
    /// parameter.
    Local,
    /// A name on its own. `on` is the namespace it stands in, `to` the definition in this file.
    Use,
    /// `a.name`. `on` is `a`, or the class for `self.name`.
    Attr,
    /// Rust's `a::name`. `on` is `a`.
    Path,
    /// Brought in by the import `to`.
    Import,
    /// A module, by the path `to`.
    Module,
    /// A class, id, custom property or animation where it gets its meaning; see [`style`] for the bits.
    StyleDef,
    /// The same where it is used.
    StyleUse,
}

impl Role {
    const ALL: [Role; 11] = [
        Role::Top,
        Role::Member,
        Role::Key,
        Role::Local,
        Role::Use,
        Role::Attr,
        Role::Path,
        Role::Import,
        Role::Module,
        Role::StyleDef,
        Role::StyleUse,
    ];

    pub fn from_u8(n: u8) -> Option<Role> {
        Role::ALL.get(usize::from(n)).copied()
    }

    /// Whether this is where something is defined.
    pub fn defines(self) -> bool {
        matches!(self, Role::Top | Role::Member | Role::Local)
    }

    pub fn is_style(self) -> bool {
        matches!(self, Role::StyleDef | Role::StyleUse)
    }
}

/// Bits of [`Name::bits`] for style names: which of the four it is.
pub mod style {
    pub const CLASS: u8 = 1;
    pub const ID: u8 = 2;
    pub const PROPERTY: u8 = 4;
    pub const ANIMATION: u8 = 8;
    pub const KIND: u8 = 15;
    /// The place to go to, rather than one that adds to it: `.a` and not `.a:hover`.
    pub const MAIN: u8 = 16;
}

/// Bits of [`Name::bits`]. In Rust a type, a value and a macro can share a name; the first three say
/// which of them a definition is, or a use may mean. Elsewhere all three are set.
pub mod bits {
    pub const TYPE: u8 = 1;
    pub const VALUE: u8 = 2;
    pub const MACRO: u8 = 4;
    pub const ANY: u8 = 7;
    /// Exported (JavaScript).
    pub const PUBLIC: u8 = 8;
    /// Its members are known: a class, struct, enum or object.
    pub const HOLDS: u8 = 16;
    /// An inline module or a namespace.
    pub const SPACE: u8 = 32;
    /// Rust's `mod name;`, which stands for another file.
    pub const FILE: u8 = 64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    /// The text, in [`Facts::words`].
    pub word: u32,
    /// From 0, the column in characters.
    pub line: u32,
    pub col: u32,
    pub on: u32,
    pub to: u32,
    pub role: Role,
    pub bits: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// The module, in [`Facts::paths`]. `NONE` in Rust, where `on` is the name before the last `::`.
    pub path: u32,
    pub on: u32,
    /// What is taken from there: `*` for everything, nothing for the module itself.
    pub name: String,
    /// What it is called here.
    pub alias: String,
    /// The namespace it stands in.
    pub space: u32,
    /// Other files can import it from here.
    pub public: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// Every text in `names` once, sorted.
    pub words: Vec<String>,
    /// In the order they are in the file. Two can share a place: `{ a }` is both a variable and a key.
    pub names: Vec<Name>,
    pub imports: Vec<Import>,
    pub paths: Vec<String>,
    /// JavaScript's `export { a as b }` and `export default a`: what it is called outside, and the name.
    pub exports: Vec<(String, u32)>,
    /// A JavaScript file with `import` or `export` statements: the rest of it is private.
    pub es: bool,
    /// A class and what it extends or implements, both as names.
    pub bases: Vec<(u32, u32)>,
    /// The outline.
    pub symbols: Vec<Symbol>,
}

/// Parse a file and collect its names, or `None` when its language has no grammar here.
pub fn facts(lang: Lang, text: &str) -> Option<Facts> {
    let mut parser = Parser::new();
    parser.set_language(&tree::grammar(lang)?).ok()?;
    let tree = parser.parse(text, None)?;
    let mut w = Walker::new(lang, text);
    if lang == Lang::Json {
        w.json(&tree);
    } else {
        tree::walk(Some(&tree), 0..usize::MAX, |node, above| {
            w.close(node.start_byte());
            match lang {
                Lang::Rust => w.rust(node, above),
                Lang::Python => w.python(node, above),
                Lang::Html => w.html(node, above),
                Lang::Css => w.css(node, above),
                _ => w.js(node, above),
            }
        });
    }
    let mut facts = w.finish();
    // Every key in every JSON file would be too much to search in, and so would every `<section>`.
    if lang != Lang::Json {
        let snapshot = Snapshot { tree: Some(tree), lang };
        facts.symbols = snapshot.structure(&Rope::from_str(text)).symbols;
        facts.symbols.retain(|s| match s.kind {
            SymbolKind::Element => s.name.contains('#'),
            SymbolKind::Key => false,
            _ => true,
        });
    }
    Some(facts)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The file, or an inline module or namespace.
    Module,
    /// A Python class body.
    Class,
    Function,
    Block,
}

struct Scope {
    parent: u32,
    kind: Kind,
    node: usize,
    /// The namespace its definitions are in.
    space: u32,
    /// Names a Python function declared `global` or `nonlocal`, and whether it is the first.
    outer: Vec<(u32, bool)>,
}

/// A definition in a scope and the bytes it can be used in.
struct Def {
    entry: u32,
    from: usize,
    until: usize,
}

struct Walker<'s> {
    lang: Lang,
    text: &'s str,
    words: HashMap<String, u32>,
    names: Vec<Name>,
    /// Where each name starts, in bytes.
    starts: Vec<usize>,
    /// The scope to look each `Use` up in.
    scope_of: Vec<u32>,
    scopes: Vec<Scope>,
    defs: HashMap<(u32, u32), Vec<Def>>,
    /// The scopes around the current node, and the classes, each with where it ends.
    open: Vec<(usize, u32)>,
    classes: Vec<(usize, u32)>,
    imports: Vec<Import>,
    paths: Vec<String>,
    exports: Vec<(String, usize)>,
    es: bool,
    bases: Vec<(usize, usize)>,
    /// Members assigned through `self`: the first of each defines it.
    assigned: Vec<u32>,
    /// Rust imports of everything, by entry of the import and the byte of what they are from.
    wild: Vec<(usize, usize)>,
    /// The Rust attribute and `use` declaration, or the Python parameter list, around the current node.
    attribute: usize,
    used: Range<usize>,
    /// Names that start a path in a Rust `use`, with the bytes of that declaration.
    in_use: HashMap<u32, Range<usize>>,
    params: usize,
    /// The last name's line start, byte and column, to count characters on from.
    last: (usize, usize, usize),
}

impl<'s> Walker<'s> {
    fn new(lang: Lang, text: &'s str) -> Walker<'s> {
        Walker {
            lang,
            text,
            words: HashMap::new(),
            names: Vec::new(),
            starts: Vec::new(),
            scope_of: Vec::new(),
            scopes: vec![Scope {
                parent: NONE,
                kind: Kind::Module,
                node: 0,
                space: NONE,
                outer: Vec::new(),
            }],
            defs: HashMap::new(),
            open: vec![(usize::MAX, 0)],
            classes: Vec::new(),
            imports: Vec::new(),
            paths: Vec::new(),
            exports: Vec::new(),
            es: false,
            bases: Vec::new(),
            assigned: Vec::new(),
            wild: Vec::new(),
            attribute: 0,
            used: 0..0,
            in_use: HashMap::new(),
            params: 0,
            last: (0, 0, 0),
        }
    }

    /// Leave what ends before `byte`.
    fn close(&mut self, byte: usize) {
        while self.open.pop_if(|o| o.0 <= byte).is_some() {}
        while self.classes.pop_if(|c| c.0 <= byte).is_some() {}
    }

    fn text_of(&self, node: Node) -> &'s str {
        self.text.get(node.byte_range()).unwrap_or_default()
    }

    /// What a name reads.
    fn word_at(&self, entry: u32) -> &'s str {
        let text = self.starts.get(entry as usize).and_then(|s| self.text.get(*s..)).unwrap_or_default();
        let end = text.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(text.len());
        &text[..end]
    }

    fn scope(&self) -> u32 {
        self.open.last().map_or(0, |o| o.1)
    }

    fn at(&self, scope: u32) -> &Scope {
        &self.scopes[scope as usize]
    }

    fn enter(&mut self, node: Node, kind: Kind) -> u32 {
        let parent = self.scope();
        let scope = self.scopes.len() as u32;
        let space = self.at(parent).space;
        self.scopes.push(Scope {
            parent,
            kind,
            node: node.id(),
            space,
            outer: Vec::new(),
        });
        self.open.push((node.end_byte(), scope));
        scope
    }

    /// The scope `node` itself stands in, also after it opened one.
    fn outside(&self, node: Node) -> u32 {
        let own = self.open.iter().rposition(|o| self.at(o.1).node == node.id());
        own.map_or(self.scope(), |i| self.at(self.open[i].1).parent)
    }

    /// The function, module or class body around `scope`, for names that belong to all of it.
    fn whole(&self, mut scope: u32) -> u32 {
        while self.at(scope).kind == Kind::Block {
            scope = self.at(scope).parent;
        }
        scope
    }

    fn class(&self) -> u32 {
        self.classes.last().map_or(NONE, |c| c.1)
    }

    fn word(&mut self, text: &str) -> u32 {
        if let Some(word) = self.words.get(text) {
            return *word;
        }
        let word = self.words.len() as u32;
        self.words.insert(text.to_owned(), word);
        word
    }

    fn add(&mut self, node: Node, role: Role, on: u32, bits: u8) -> u32 {
        let start = node.start_byte();
        self.add_text(self.text_of(node), start, node.start_position().row, role, on, bits)
    }

    fn add_text(&mut self, text: &str, start: usize, row: usize, role: Role, on: u32, bits: u8) -> u32 {
        // Names come in order, so only the text since the last one has to be counted. Lines can be very long.
        let (mut line, mut byte, mut col) = self.last;
        if line != row || start < byte {
            byte = self.text[..start].rfind('\n').map_or(0, |n| n + 1);
            (line, col) = (row, 0);
        }
        col += self.text[byte..start].chars().count();
        self.last = (line, start, col);
        let name = Name {
            word: self.word(text),
            line: row as u32,
            col: col as u32,
            on,
            to: NONE,
            role,
            bits,
        };
        self.names.push(name);
        self.starts.push(start);
        self.scope_of.push(NONE);
        self.names.len() as u32 - 1
    }

    fn add_use(&mut self, node: Node, bits: u8) -> u32 {
        self.add_use_in(node, bits, self.scope())
    }

    fn add_use_in(&mut self, node: Node, bits: u8, scope: u32) -> u32 {
        let entry = self.add(node, Role::Use, self.at(scope).space, bits);
        self.scope_of[entry as usize] = scope;
        entry
    }

    fn name(&mut self, entry: u32) -> &mut Name {
        &mut self.names[entry as usize]
    }

    /// The first name starting at `byte`.
    fn entry_at(&self, byte: usize) -> u32 {
        let i = self.starts.partition_point(|s| *s < byte);
        if self.starts.get(i) == Some(&byte) { i as u32 } else { NONE }
    }

    fn declare(&mut self, scope: u32, entry: u32, from: usize, until: usize) {
        let word = self.names[entry as usize].word;
        self.declare_as(scope, word, entry, from, until);
    }

    fn declare_as(&mut self, scope: u32, word: u32, entry: u32, from: usize, until: usize) {
        self.defs.entry((scope, word)).or_default().push(Def { entry, from, until });
    }

    /// The definition of a name in `scope` itself.
    fn first(&self, scope: u32, text: &str) -> Option<u32> {
        let word = self.words.get(text)?;
        self.defs.get(&(scope, *word))?.first().map(|d| d.entry)
    }

    /// Define `node` in a scope where only the first definition of a name counts; later ones use it.
    fn define(&mut self, node: Node, scope: u32, on: u32, bits: u8) -> u32 {
        if let Some(first) = self.first(scope, self.text_of(node)) {
            let entry = self.add(node, Role::Use, self.at(scope).space, bits);
            self.name(entry).to = first;
            return entry;
        }
        let (role, on) = match self.at(scope).kind {
            Kind::Module => (Role::Top, self.at(scope).space),
            Kind::Class => (Role::Member, self.class()),
            _ => (Role::Local, on),
        };
        let entry = self.add(node, role, on, bits);
        self.declare(scope, entry, 0, usize::MAX);
        entry
    }

    /// The first thing a class extends.
    fn base(&self, class: u32) -> u32 {
        let start = self.starts.get(class as usize);
        let base = self.bases.iter().find(|b| Some(&b.0) == start);
        base.map_or(NONE, |b| self.entry_at(b.1))
    }

    /// A name that stands for an import, and in `scope` is what it is called.
    fn imported(&mut self, node: Node, import: u32, scope: Option<u32>) {
        let entry = self.add(node, Role::Import, NONE, bits::ANY);
        self.name(entry).to = import;
        if let Some(scope) = scope.filter(|s| self.first(*s, self.text_of(node)).is_none()) {
            self.declare(scope, entry, 0, usize::MAX);
        }
    }

    fn path(&mut self, path: &str) -> u32 {
        if let Some(i) = self.paths.iter().position(|p| p == path) {
            return i as u32;
        }
        self.paths.push(path.to_owned());
        self.paths.len() as u32 - 1
    }

    /// The definition a name at `byte` means, looking outwards from `scope`. Those that start in `own`
    /// are left out.
    fn find(&self, scope: u32, word: u32, byte: usize, bits: u8, own: &Range<usize>) -> Option<u32> {
        let mut at = scope;
        loop {
            let here = self.at(at);
            // Methods don't see the names in the class around them.
            if here.kind != Kind::Class || at == scope {
                let mut best: Option<&Def> = None;
                for def in self.defs.get(&(at, word)).into_iter().flatten() {
                    let own = own.contains(&self.starts[def.entry as usize]);
                    let fits = self.names[def.entry as usize].bits & bits & bits::ANY != 0;
                    if fits && !own && (def.from..def.until).contains(&byte) && best.is_none_or(|b| def.from > b.from) {
                        best = Some(def);
                    }
                }
                if let Some(best) = best {
                    return Some(best.entry);
                }
            }
            // A Rust module doesn't see what is around it.
            if here.parent == NONE || (self.lang == Lang::Rust && here.kind == Kind::Module) {
                return None;
            }
            at = here.parent;
        }
    }

    fn finish(mut self) -> Facts {
        let mut known: HashSet<(u32, u32)> = self.names.iter().filter(|n| n.role == Role::Member).map(|n| (n.on, n.word)).collect();
        for entry in std::mem::take(&mut self.assigned) {
            let name = self.name(entry);
            if known.insert((name.on, name.word)) {
                name.role = Role::Member;
            }
        }
        for i in 0..self.names.len() {
            let name = self.names[i];
            if name.role == Role::Use && name.to == NONE && self.scope_of[i] != NONE {
                // A path in a Rust `use` doesn't start with what that `use` brings in.
                let own = self.in_use.get(&(i as u32)).cloned().unwrap_or_default();
                let found = self.find(self.scope_of[i], name.word, self.starts[i], name.bits, &own);
                self.names[i].to = found.unwrap_or(NONE);
            }
        }
        for (import, byte) in std::mem::take(&mut self.wild) {
            self.imports[import].on = self.entry_at(byte);
        }
        let exports = self.exports.iter().map(|(name, byte)| (name.clone(), self.entry_at(*byte)));
        let exports = exports.filter(|e| e.1 != NONE).collect();
        let bases = self.bases.iter().map(|(a, b)| (self.entry_at(*a), self.entry_at(*b)));
        let bases = bases.filter(|b| b.0 != NONE && b.1 != NONE && b.0 != b.1).collect();

        let mut words: Vec<(String, u32)> = self.words.into_iter().collect();
        words.sort_unstable();
        let mut place = vec![0; words.len()];
        for (new, (_, old)) in words.iter().enumerate() {
            place[*old as usize] = new as u32;
        }
        for name in &mut self.names {
            name.word = place[name.word as usize];
        }
        Facts {
            words: words.into_iter().map(|w| w.0).collect(),
            names: self.names,
            imports: self.imports,
            paths: self.paths,
            exports,
            es: self.es,
            bases,
            symbols: Vec::new(),
        }
    }
}

fn is(outer: Node, field: &str, inner: Node) -> bool {
    outer.child_by_field_name(field) == Some(inner)
}

#[cfg(test)]
mod tests;
