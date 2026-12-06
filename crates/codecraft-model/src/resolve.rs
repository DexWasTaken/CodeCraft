//! Following a name to what it means.

use std::collections::HashMap;

use codecraft_syntax::{Lang, NONE, Name, Role, bits, style};

use crate::{Family, File, Model};

/// A name, or with `NONE` a whole file as a module. An inline module is the name it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub file: u32,
    pub name: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    /// One of these; nearly always there is just one.
    Is(Vec<Target>),
    /// Any member with this name, as the type isn't known.
    Any,
    /// A folder that is a Python package without a file of its own.
    Folder(String),
    /// Not from this project, or not there.
    Nothing,
}

/// What looking for a name inside something gave.
enum Inside {
    Found(Look),
    /// Its members aren't known.
    Unknown,
    Missing,
}

/// One search. Imports can go round in circles, so it keeps track of where it has been.
#[derive(Default)]
pub struct Ctx {
    active: Vec<(u32, u32, u8)>,
    modules: HashMap<(Target, String, u8), Option<Look>>,
    classes: Vec<(Target, String)>,
}

const DEEPEST: usize = 60;

impl Model {
    pub(crate) fn look_at(&self, t: Target) -> Look {
        let bits = self.target(t).map_or(bits::ANY, |(_, n)| n.bits & bits::ANY);
        self.look(&mut Ctx::default(), t.file, t.name, bits)
    }

    /// What a name means, as one of the kinds in `bits`.
    fn look(&self, c: &mut Ctx, file: u32, entry: u32, bits: u8) -> Look {
        let Some((f, name)) = self.target(Target { file, name: entry }) else {
            return Look::Nothing;
        };
        let here = (file, entry, bits);
        if c.active.len() > DEEPEST || c.active.contains(&here) {
            return Look::Nothing;
        }
        c.active.push(here);
        let found = self.follow(c, file, f, entry, name, bits);
        c.active.pop();
        found
    }

    fn follow(&self, c: &mut Ctx, file: u32, f: &File, entry: u32, name: &Name, bits: u8) -> Look {
        let own = || Look::Is(vec![Target { file, name: entry }]);
        match name.role {
            Role::Top if name.bits & bits::FILE != 0 => match self.rust_child(f, entry) {
                Some(child) => Look::Is(vec![Target { file: child, name: NONE }]),
                None => own(),
            },
            Role::Top | Role::Member | Role::Local => own(),
            Role::Import => self.import(c, file, name.to, bits),
            Role::Module => match f.facts.paths.get(name.to as usize) {
                Some(path) => self.module(f, path),
                None => Look::Nothing,
            },
            Role::Use if name.to != NONE => self.look(c, file, name.to, bits),
            Role::Use => self.unbound(c, file, f, entry, name, bits),
            Role::Key if name.on == NONE => Look::Any,
            Role::Key => self.argument(c, file, f.word(entry), name.on),
            Role::Attr | Role::Path => self.part(c, file, f, entry, name, bits),
            // Those go by name only; see `styles`.
            Role::StyleDef | Role::StyleUse => Look::Nothing,
        }
    }

    /// A name without a definition in its file.
    fn unbound(&self, c: &mut Ctx, file: u32, f: &File, entry: u32, name: &Name, bits: u8) -> Look {
        let word = f.word(entry);
        let space = Target { file, name: name.on };
        if f.family() == Family::Rust {
            match word {
                "crate" => return self.rust_root(file),
                "self" => return Look::Is(vec![space]),
                "super" => return self.rust_parent(space),
                _ => {}
            }
        }
        if f.family() != Family::Js
            && let Some(found) = self.in_module(c, space, word, bits)
        {
            return found;
        }
        if f.family() != Family::Rust {
            return Look::Nothing;
        }
        if bits & bits::MACRO != 0 {
            // `#[macro_use]` and `#[macro_export]` make these visible far and wide.
            let found = self.links().macros.get(word);
            return found.map_or(Look::Nothing, |f| Look::Is(f.clone()));
        }
        if bits & bits::TYPE != 0 { self.rust_crate(word) } else { Look::Nothing }
    }

    /// `a.name` and `a::name`.
    fn part(&self, c: &mut Ctx, file: u32, f: &File, entry: u32, name: &Name, bits: u8) -> Look {
        let Some(owner) = f.name(name.on) else { return Look::Any };
        let word = f.word(entry);
        let rust = f.family() == Family::Rust;
        let path = name.role == Role::Path;
        match self.look(c, file, name.on, if path { bits::TYPE } else { bits::VALUE | bits::TYPE }) {
            Look::Is(_) if rust && path && word == "super" => match self.look(c, file, name.on, bits::TYPE) {
                Look::Is(of) if of.len() == 1 => self.rust_parent(of[0]),
                _ => Look::Nothing,
            },
            Look::Is(of) => {
                let mut found = Vec::new();
                let mut unknown = false;
                for t in of {
                    match self.inside(c, t, word, bits) {
                        Inside::Found(Look::Is(more)) => found.extend(more),
                        Inside::Found(Look::Nothing) | Inside::Missing => {}
                        Inside::Found(Look::Folder(folder)) => return Look::Folder(folder),
                        Inside::Found(Look::Any) | Inside::Unknown => unknown = true,
                    }
                }
                // `self.name` can come from a trait, a mixin or a class outside the project.
                let own = !path && (rust || owner.role.defines());
                match found.is_empty() {
                    false => Look::Is(found),
                    true if unknown || own => Look::Any,
                    true => Look::Nothing,
                }
            }
            Look::Folder(folder) => self.python_at(&format!("{folder}/{word}")),
            // A variable made by a macro.
            Look::Nothing if rust && !path && owner.role == Role::Use && owner.to == NONE => Look::Any,
            Look::Nothing => Look::Nothing,
            Look::Any => Look::Any,
        }
    }

    /// The parameter or field that `word` sets in the call of `callee`: `f(word=1)`.
    fn argument(&self, c: &mut Ctx, file: u32, word: &str, callee: u32) -> Look {
        let of = match self.look(c, file, callee, bits::ANY) {
            Look::Is(of) => of,
            Look::Any => return Look::Any,
            Look::Folder(_) | Look::Nothing => return Look::Nothing,
        };
        let parameter = |t: Target| {
            let f = self.file(t.file)?;
            let mut named = f.named(word).iter().copied();
            let name = named.find(|e| f.name(*e).is_some_and(|n| n.role == Role::Local && n.on == t.name))?;
            Some(Target { file: t.file, name })
        };
        for t in of {
            let holds = self.target(t).is_some_and(|(_, n)| n.bits & bits::HOLDS != 0);
            if !holds {
                return parameter(t).map_or(Look::Nothing, |t| Look::Is(vec![t]));
            }
            if let Inside::Found(Look::Is(made)) = self.inside(c, t, "__init__", bits::ANY)
                && let Some(t) = made.into_iter().find_map(parameter)
            {
                return Look::Is(vec![t]);
            }
            if let Inside::Found(found) = self.inside(c, t, word, bits::ANY) {
                return found;
            }
        }
        Look::Nothing
    }

    /// Look for `word` in a module, class or whatever `t` is.
    fn inside(&self, c: &mut Ctx, t: Target, word: &str, bits: u8) -> Inside {
        let kind = self.target(t).map_or(bits::SPACE, |(_, n)| n.bits);
        if kind & bits::SPACE != 0 {
            return self.in_module(c, t, word, bits).map_or(Inside::Missing, Inside::Found);
        }
        if kind & bits::HOLDS == 0 {
            return Inside::Unknown;
        }
        let found = self.in_class(c, t, word);
        if found.is_empty() { Inside::Missing } else { Inside::Found(Look::Is(found)) }
    }

    fn in_class(&self, c: &mut Ctx, class: Target, word: &str) -> Vec<Target> {
        let key = (class, word.to_owned());
        let Some((f, _)) = self.target(class).filter(|_| !c.classes.contains(&key)) else {
            return Vec::new();
        };
        let called = f.word(class.name);
        c.classes.push(key);
        let mut found = Vec::new();
        for &t in self.members_of(called, word) {
            let Some((of, name)) = self.target(t) else { continue };
            let own = t.file == class.file && name.on == class.name;
            // A Rust `impl` can be in another file than its type.
            if own || (of.family() == f.family() && self.look_is(c, t.file, name.on, class)) {
                found.push(t);
            }
        }
        if found.is_empty() {
            for &(file, child, base) in self.links().bases.get(called).into_iter().flatten() {
                let own = file == class.file && child == class.name;
                if (own || self.look_is(c, file, child, class))
                    && let Look::Is(bases) = self.look(c, file, base, bits::TYPE)
                {
                    for base in bases.into_iter().filter(|b| b.name != NONE) {
                        found.extend(self.in_class(c, base, word));
                    }
                }
            }
        }
        c.classes.pop();
        found
    }

    fn look_is(&self, c: &mut Ctx, file: u32, entry: u32, want: Target) -> bool {
        matches!(self.look(c, file, entry, bits::TYPE), Look::Is(found) if found.contains(&want))
    }

    /// Look for `word` in a file or an inline module, as another file sees it.
    fn in_module(&self, c: &mut Ctx, module: Target, word: &str, bits: u8) -> Option<Look> {
        let key = (module, word.to_owned(), bits);
        if let Some(known) = c.modules.get(&key) {
            return known.clone();
        }
        c.modules.insert(key.clone(), None);
        let found = self.search_module(c, module, word, bits);
        c.modules.insert(key, found.clone());
        found
    }

    fn search_module(&self, c: &mut Ctx, module: Target, word: &str, bits: u8) -> Option<Look> {
        let f = self.file(module.file)?;
        let js = f.family() == Family::Js;
        let whole = module.name == NONE;
        // `styles.box`, with `styles` from a CSS file.
        if f.lang == Lang::Css && word != "default" {
            let found = self.defined(f, module.file, word, style::CLASS);
            return (!found.is_empty()).then_some(Look::Is(found));
        }
        if let Some((_, entry)) = f.facts.exports.iter().find(|e| whole && e.0 == word) {
            return Some(self.look(c, module.file, *entry, bits));
        }
        let mut found = Vec::new();
        for &entry in f.named(word) {
            let Some(n) = f.name(entry) else { continue };
            let seen = !js || !f.facts.es || n.bits & bits::PUBLIC != 0;
            if n.role == Role::Top
                && n.on == module.name
                && n.bits & bits & bits::ANY != 0
                && seen
                && let Look::Is(more) = self.look(c, module.file, entry, bits)
            {
                found.extend(more);
            }
        }
        if !found.is_empty() {
            return Some(Look::Is(found));
        }
        let imports = || (0..).zip(&f.facts.imports).filter(|(_, i)| i.public && i.space == module.name);
        let mut named = None;
        for (i, _) in imports().filter(|(_, i)| i.alias == word && i.name != "*") {
            match self.import(c, module.file, i, bits) {
                Look::Nothing => named = Some(Look::Nothing),
                found => return Some(found),
            }
        }
        if named.is_some() {
            return named;
        }
        if f.family() == Family::Python
            && let Some(folder) = f.path.strip_suffix("/__init__.py").or(f.path.strip_suffix("/__init__.pyi"))
        {
            match self.python_at(&format!("{folder}/{word}")) {
                Look::Nothing => {}
                found => return Some(found),
            }
        }
        for (i, _) in imports().filter(|(_, i)| i.name == "*" && word != "default") {
            if let Look::Is(of) = self.import(c, module.file, i, bits) {
                for t in of {
                    if let Inside::Found(found @ Look::Is(_)) = self.inside(c, t, word, bits) {
                        return Some(found);
                    }
                }
            }
        }
        // Without a default export it is the module itself, as in `const x = require('x')`.
        (js && whole && word == "default" && !f.facts.es).then(|| Look::Is(vec![module]))
    }

    /// What an import brings in; for `*` the module.
    pub(crate) fn import(&self, c: &mut Ctx, file: u32, import: u32, bits: u8) -> Look {
        let Some(f) = self.file(file) else { return Look::Nothing };
        let Some(import) = f.facts.imports.get(import as usize) else {
            return Look::Nothing;
        };
        let name = import.name.as_str();
        let from = match f.facts.paths.get(import.path as usize) {
            Some(path) => self.module(f, path),
            None if import.on == NONE => return self.rust_crate(name),
            None => self.look(c, file, import.on, bits::TYPE),
        };
        if matches!(name, "" | "*") {
            // `const x = require('./x')` is what that file sets `module.exports` to.
            if name.is_empty()
                && let Look::Is(of) = &from
                && let [of] = of.as_slice()
                && self.file(of.file).is_some_and(|f| f.family() == Family::Js && !f.facts.es)
                && let Some(found @ Look::Is(_)) = self.in_module(c, *of, "default", bits)
            {
                return found;
            }
            return from;
        }
        match from {
            Look::Is(of) => {
                let mut found = Vec::new();
                for t in of {
                    match self.inside(c, t, name, bits) {
                        Inside::Found(Look::Is(more)) => found.extend(more),
                        Inside::Found(Look::Folder(folder)) => return Look::Folder(folder),
                        _ => {}
                    }
                }
                if found.is_empty() { Look::Nothing } else { Look::Is(found) }
            }
            Look::Folder(folder) => self.python_at(&format!("{folder}/{name}")),
            Look::Any | Look::Nothing => Look::Nothing,
        }
    }
}
