//! The project index: every file's names ([`codecraft_syntax::Facts`]) put together, so a name can be
//! followed to its definition in another file and a definition to its uses. It goes by names, scopes and
//! imports. Without types, `a.name` can be any member called `name`; such answers are marked as guesses.

mod config;
mod modules;
mod resolve;
mod store;
mod styles;

pub use config::Config;
pub use store::{load, save};

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use codecraft_syntax::{Facts, Lang, NONE, Name, Role, bits, facts};

use resolve::{Ctx, Look, Target};

pub struct File {
    /// From the project folder, with `/` between the parts.
    pub path: String,
    pub lang: Lang,
    /// When it was last written (milliseconds since 1970) and its size, to tell whether it changed.
    pub modified: u64,
    pub size: u64,
    pub facts: Facts,
    /// `facts.names` by their word.
    order: Vec<u32>,
}

/// Languages that can refer to each other's names. HTML, CSS and JSON go with JavaScript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Js,
    Python,
    Rust,
}

impl File {
    /// `None` when the language has no names to collect.
    pub fn parse(path: String, modified: u64, size: u64, text: &str) -> Option<File> {
        let facts = facts(Lang::from_path(path.as_ref()), text)?;
        Some(File::new(path, modified, size, facts))
    }

    fn new(path: String, modified: u64, size: u64, facts: Facts) -> File {
        let mut order: Vec<u32> = (0..facts.names.len() as u32).collect();
        order.sort_by_key(|i| facts.names[*i as usize].word);
        File {
            lang: Lang::from_path(path.as_ref()),
            path,
            modified,
            size,
            facts,
            order,
        }
    }

    /// Whether files in this language are indexed.
    pub fn is_code(lang: Lang) -> bool {
        matches!(
            lang,
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Python | Lang::Rust | Lang::Html | Lang::Css | Lang::Json
        )
    }

    fn family(&self) -> Family {
        match self.lang {
            Lang::Python => Family::Python,
            Lang::Rust => Family::Rust,
            _ => Family::Js,
        }
    }

    fn name(&self, entry: u32) -> Option<&Name> {
        self.facts.names.get(entry as usize)
    }

    fn word(&self, entry: u32) -> &str {
        let word = self.name(entry).and_then(|n| self.facts.words.get(n.word as usize));
        word.map_or("", String::as_str)
    }

    /// Every name that reads `text`.
    fn named(&self, text: &str) -> &[u32] {
        let Ok(word) = self.facts.words.binary_search_by(|w| w.as_str().cmp(text)) else {
            return &[];
        };
        let key = |i: &u32| self.name(*i).map_or(NONE, |n| n.word);
        let start = self.order.partition_point(|i| key(i) < word as u32);
        let len = self.order[start..].partition_point(|i| key(i) == word as u32);
        &self.order[start..start + len]
    }

    /// The names at a place, also when it is just after one.
    fn at(&self, line: u32, col: u32) -> Vec<u32> {
        let names = &self.facts.names;
        let start = names.partition_point(|n| n.line < line);
        let on_line = (start as u32..).zip(&names[start..]).take_while(|(_, n)| n.line == line);
        let touching = on_line.filter(|(i, n)| (n.col..=n.col + self.len(*i)).contains(&col));
        // The one that starts here goes before the one that ends here.
        let touching: Vec<(u32, u32)> = touching.map(|(i, n)| (i, n.col)).collect();
        let last = touching.last().map(|t| t.1);
        touching.into_iter().filter(|t| Some(t.1) == last).map(|t| t.0).collect()
    }

    fn len(&self, entry: u32) -> u32 {
        self.word(entry).chars().count() as u32
    }
}

/// A place in a file, from line and column 0.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub len: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Definition {
    /// What was asked about. Empty when there is no name there.
    pub name: String,
    pub places: Vec<Place>,
    /// Found by name alone, as the type isn't known.
    pub guess: bool,
    /// The place asked about is the definition.
    pub here: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub place: Place,
    /// It has the right name, but the type to tell for sure isn't known.
    pub possible: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usages {
    pub name: String,
    pub list: Vec<Usage>,
}

/// What only a look at all files together tells.
#[derive(Default)]
struct Links {
    /// Members by name, sorted by what they belong to.
    members: HashMap<String, Vec<Target>>,
    /// Rust macros by name.
    macros: HashMap<String, Vec<Target>>,
    /// By the name of a class: its file, the name, and what it extends there.
    bases: HashMap<String, Vec<(u32, u32, u32)>>,
    /// The file and inline module with the `mod` line for a Rust file.
    parents: HashMap<u32, (u32, u32)>,
    /// Folders with Python files somewhere in them.
    folders: HashSet<String>,
}

/// The files of a project at one moment.
#[derive(Default)]
pub struct Model {
    files: Vec<Arc<File>>,
    by_path: HashMap<String, u32>,
    config: Arc<Config>,
    links: OnceLock<Links>,
}

impl Model {
    pub fn new(mut files: Vec<Arc<File>>, config: Arc<Config>) -> Model {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let by_path = (0..).zip(&files).map(|(i, f)| (f.path.clone(), i)).collect();
        Model {
            files,
            by_path,
            config,
            links: OnceLock::new(),
        }
    }

    pub fn files(&self) -> &[Arc<File>] {
        &self.files
    }

    pub fn config(&self) -> &Arc<Config> {
        &self.config
    }

    pub fn get(&self, path: &str) -> Option<&Arc<File>> {
        self.files.get(*self.by_path.get(path)? as usize)
    }

    /// The same project with some files changed, added or (without one) gone.
    pub fn with(&self, changed: Vec<(String, Option<File>)>) -> Model {
        let gone: HashSet<&str> = changed.iter().map(|c| c.0.as_str()).collect();
        let kept = self.files.iter().filter(|f| !gone.contains(f.path.as_str())).cloned();
        let mut files: Vec<Arc<File>> = kept.collect();
        files.extend(changed.into_iter().filter_map(|c| c.1).map(Arc::new));
        Model::new(files, self.config.clone())
    }

    fn file(&self, file: u32) -> Option<&File> {
        self.files.get(file as usize).map(Arc::as_ref)
    }

    fn target(&self, t: Target) -> Option<(&File, &Name)> {
        let file = self.file(t.file)?;
        Some((file, file.name(t.name)?))
    }

    fn links(&self) -> &Links {
        self.links.get_or_init(|| {
            let mut links = Links::default();
            for (i, file) in (0..).zip(&self.files) {
                for (entry, name) in (0..).zip(&file.facts.names) {
                    let target = Target { file: i, name: entry };
                    if name.role == Role::Member {
                        links.members.entry(file.word(entry).to_owned()).or_default().push(target);
                    } else if name.role == Role::Top && name.bits & bits::MACRO != 0 && file.lang == Lang::Rust {
                        links.macros.entry(file.word(entry).to_owned()).or_default().push(target);
                    } else if name.role == Role::Top
                        && name.bits & bits::FILE != 0
                        && let Some(child) = self.rust_child(file, entry)
                    {
                        links.parents.entry(child).or_insert((i, name.on));
                    }
                }
                for (class, base) in &file.facts.bases {
                    links.bases.entry(file.word(*class).to_owned()).or_default().push((i, *class, *base));
                }
                if file.lang == Lang::Python {
                    let mut folder = file.path.as_str();
                    while let Some((parent, _)) = folder.rsplit_once('/') {
                        links.folders.insert(parent.to_owned());
                        folder = parent;
                    }
                }
            }
            for members in links.members.values_mut() {
                members.sort_by_key(|t| self.owner(*t));
            }
            links
        })
    }

    /// The name of what a member belongs to.
    fn owner(&self, t: Target) -> &str {
        self.target(t).map_or("", |(file, name)| file.word(name.on))
    }

    /// Members called `word` of anything called `owner`.
    fn members_of(&self, owner: &str, word: &str) -> &[Target] {
        let all = self.links().members.get(word).map_or(&[][..], Vec::as_slice);
        let start = all.partition_point(|t| self.owner(*t) < owner);
        let len = all[start..].partition_point(|t| self.owner(*t) == owner);
        &all[start..start + len]
    }

    fn place(&self, t: Target) -> Option<Place> {
        let file = self.file(t.file)?;
        let name = file.name(t.name);
        Some(Place {
            path: file.path.clone(),
            line: name.map_or(0, |n| n.line as usize),
            col: name.map_or(0, |n| n.col as usize),
            len: if name.is_some() { file.len(t.name) as usize } else { 0 },
        })
    }

    /// Members called `word` in files that `file` can refer to.
    fn members(&self, file: &File, word: &str) -> Vec<Target> {
        let all = self.links().members.get(word).into_iter().flatten().copied();
        all.filter(|t| self.file(t.file).is_some_and(|f| f.family() == file.family())).collect()
    }

    /// Where the name at a line and column (from 0) is defined.
    pub fn definition(&self, path: &str, line: usize, col: usize) -> Definition {
        if let Some(found) = self.style_definition(path, line, col) {
            return found;
        }
        let mut out = Definition::default();
        let Some((&index, file)) = self.by_path.get(path).zip(self.get(path)) else {
            return out;
        };
        let mut found = Vec::new();
        let mut guess = false;
        for entry in file.at(line as u32, col as u32) {
            out.name = file.word(entry).to_owned();
            let own = Target { file: index, name: entry };
            match self.look_at(own) {
                Look::Is(targets) => {
                    out.here |= targets.contains(&own);
                    found.extend(targets.into_iter().filter(|t| *t != own));
                }
                Look::Any => guess = true,
                Look::Folder(_) | Look::Nothing => {}
            }
        }
        if found.is_empty() && !out.here && guess {
            found = self.members(file, &out.name);
            out.guess = true;
        }
        if !found.is_empty() {
            out.here = false;
        }
        out.places = found.into_iter().filter_map(|t| self.place(t)).collect();
        out.places.sort_by(|a, b| (a.path != path, a).cmp(&(b.path != path, b)));
        out.places.dedup();
        out
    }

    /// Where the thing named at a line and column (from 0) is used, without its definition.
    pub fn usages(&self, path: &str, line: usize, col: usize) -> Usages {
        if let Some(found) = self.style_usages(path, line, col) {
            return found;
        }
        let mut out = Usages::default();
        let Some((&index, file)) = self.by_path.get(path).zip(self.get(path)) else {
            return out;
        };
        let mut targets = Vec::new();
        let mut guess = false;
        for entry in file.at(line as u32, col as u32) {
            out.name = file.word(entry).to_owned();
            match self.look_at(Target { file: index, name: entry }) {
                Look::Is(found) => targets.extend(found),
                Look::Any => guess = true,
                Look::Folder(_) | Look::Nothing => {}
            }
        }
        if out.name.is_empty() {
            return out;
        }
        if targets.is_empty() && guess {
            targets = self.members(file, &out.name);
        }
        let member = guess && targets.is_empty() || targets.iter().any(|t| self.target(*t).is_some_and(|t| t.1.role == Role::Member));
        let modules: Vec<Target> = targets.iter().copied().filter(|t| t.name == NONE).collect();
        // Nothing outside its file can use a variable, except the name of a Python parameter in a call.
        let local = !targets.is_empty() && targets.iter().all(|t| self.target(*t).is_some_and(|t| t.1.role == Role::Local));
        let called = local && targets.iter().any(|t| self.target(*t).is_some_and(|t| t.1.on != NONE));
        let words = if local {
            HashSet::from([out.name.clone()])
        } else {
            self.called(&targets, &out.name)
        };

        for (i, other) in (0..).zip(&self.files) {
            if other.family() != file.family() || (local && !called && !targets.iter().any(|t| t.file == i)) {
                continue;
            }
            let mut entries: Vec<u32> = words.iter().flat_map(|w| other.named(w)).copied().collect();
            if !modules.is_empty() {
                let names = (0..).zip(&other.facts.names);
                entries.extend(names.filter(|(_, n)| matches!(n.role, Role::Module | Role::Import)).map(|(i, _)| i));
            }
            entries.sort_unstable();
            entries.dedup();
            for entry in entries {
                let own = Target { file: i, name: entry };
                if targets.contains(&own) || other.name(entry).is_some_and(|n| n.role.is_style()) {
                    continue;
                }
                let possible = match self.look_at(own) {
                    Look::Is(found) if found.iter().any(|t| targets.contains(t)) => false,
                    Look::Any if member => true,
                    // Something from outside the project: go by the name.
                    Look::Nothing if targets.is_empty() && !guess => true,
                    _ => continue,
                };
                let Some(place) = self.place(own) else { continue };
                match out.list.last_mut().filter(|u| u.place == place) {
                    Some(same) => same.possible &= possible,
                    None => out.list.push(Usage { place, possible }),
                }
            }
        }
        out
    }

    /// What `targets` are called in the project: imports and exports can give them other names.
    fn called(&self, targets: &[Target], name: &str) -> HashSet<String> {
        let mut words = HashSet::from([name.to_owned()]);
        words.extend(targets.iter().filter_map(|t| match self.target(*t) {
            Some(_) => Some(self.file(t.file)?.word(t.name).to_owned()),
            None => Some(modules::module_name(&self.file(t.file)?.path).to_owned()),
        }));
        let meant = |look: Look| matches!(look, Look::Is(found) if found.iter().any(|t| targets.contains(t)));
        loop {
            let mut new = Vec::new();
            for (i, file) in (0..).zip(&self.files) {
                for (n, import) in (0..).zip(&file.facts.imports) {
                    let known = import.alias.is_empty() || words.contains(&import.alias);
                    if !known && (import.name.is_empty() || words.contains(&import.name)) && meant(self.import(&mut Ctx::default(), i, n, bits::ANY)) {
                        new.push(import.alias.clone());
                    }
                }
                for (outside, entry) in &file.facts.exports {
                    if !words.contains(outside) && words.contains(file.word(*entry)) && meant(self.look_at(Target { file: i, name: *entry })) {
                        new.push(outside.clone());
                    }
                }
            }
            if new.is_empty() {
                return words;
            }
            words.extend(new);
        }
    }
}

#[cfg(test)]
mod tests;
