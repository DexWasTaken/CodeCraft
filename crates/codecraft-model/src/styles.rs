//! Classes, ids, custom properties and animations. They have no scopes, so these go by name.

use codecraft_syntax::{Lang, NONE, Role, style};

use crate::resolve::{Look, Target};
use crate::{Definition, File, Model, Usage, Usages};

impl Model {
    /// The style name at a place and its kind.
    fn style_at(&self, path: &str, line: usize, col: usize) -> Option<(Target, &str, u8)> {
        let (&index, file) = self.by_path.get(path).zip(self.get(path))?;
        let found = file.at(line as u32, col as u32).into_iter();
        found.filter_map(|e| Some((e, file.name(e)?))).find_map(|(name, n)| {
            let own = Target { file: index, name };
            n.role.is_style().then(|| (own, file.word(name), n.bits & style::KIND))
        })
    }

    /// Style names in a file that read `word`.
    fn styled<'f>(&self, file: &'f File, word: &str, kind: u8) -> impl Iterator<Item = (u32, Role, bool)> + 'f {
        let names = file.named(word).iter().filter_map(|e| Some((*e, file.name(*e)?)));
        let names = names.filter(move |(_, n)| n.role.is_style() && n.bits & kind != 0);
        names.map(|(e, n)| (e, n.role, n.bits & style::MAIN != 0))
    }

    /// Where a file defines a style: the main places, or else all that add to it.
    pub(crate) fn defined(&self, file: &File, index: u32, word: &str, kind: u8) -> Vec<Target> {
        let all: Vec<_> = self.styled(file, word, kind).filter(|s| s.1 == Role::StyleDef).collect();
        let any = all.iter().any(|s| s.2);
        all.into_iter().filter(|s| s.2 || !any).map(|s| Target { file: index, name: s.0 }).collect()
    }

    fn is_main(&self, t: Target) -> bool {
        self.target(t).is_some_and(|(_, n)| n.bits & style::MAIN != 0)
    }

    /// What a style name means: in its own file when it's there, or else anywhere.
    fn style_definitions(&self, own: Target, word: &str, kind: u8) -> Vec<Target> {
        let here = self.file(own.file).map(|f| self.defined(f, own.file, word, kind)).unwrap_or_default();
        if here.first().is_some_and(|t| self.is_main(*t)) {
            return here;
        }
        let all: Vec<Target> = (0..).zip(&self.files).flat_map(|(i, f)| self.defined(f, i, word, kind)).collect();
        let main: Vec<Target> = all.iter().copied().filter(|t| self.is_main(*t)).collect();
        if main.is_empty() { all } else { main }
    }

    pub(crate) fn style_definition(&self, path: &str, line: usize, col: usize) -> Option<Definition> {
        let (own, word, kind) = self.style_at(path, line, col)?;
        let found = self.style_definitions(own, word, kind);
        let mut out = Definition {
            name: word.to_owned(),
            here: found.contains(&own),
            ..Definition::default()
        };
        if !out.here {
            out.places = found.into_iter().filter_map(|t| self.place(t)).collect();
            out.places.sort_by(|a, b| (a.path != path, a).cmp(&(b.path != path, b)));
        }
        Some(out)
    }

    pub(crate) fn style_usages(&self, path: &str, line: usize, col: usize) -> Option<Usages> {
        // `styles.box` in a script means the class too.
        let (own, word, kind) = self.style_at(path, line, col).or_else(|| {
            let (&file, f) = self.by_path.get(path).zip(self.get(path))?;
            f.at(line as u32, col as u32).into_iter().find_map(|name| {
                let t = self.style_behind(Target { file, name })?;
                Some((t, self.file(t.file)?.word(t.name), style::CLASS))
            })
        })?;
        let definitions = self.style_definitions(own, word, kind);
        let skip = if definitions.contains(&own) { vec![own] } else { definitions };
        let mut out = Usages {
            name: word.to_owned(),
            ..Usages::default()
        };
        for (i, file) in (0..).zip(&self.files) {
            // Another page with the same id has an element of its own.
            let page = |f: &File, i| self.defined(f, i, word, kind).first().is_some_and(|t| self.is_main(*t));
            if kind == style::ID && i != own.file && page(file, i) && self.file(own.file).is_some_and(|f| page(f, own.file)) {
                continue;
            }
            let mut entries: Vec<u32> = self.styled(file, word, kind).map(|s| s.0).collect();
            if kind == style::CLASS {
                let parts = file.named(word).iter().copied();
                entries.extend(parts.filter(|e| self.style_behind(Target { file: i, name: *e }).is_some()));
            }
            entries.sort_unstable();
            let targets = entries.into_iter().map(|name| Target { file: i, name }).filter(|t| !skip.contains(t));
            out.list
                .extend(targets.filter_map(|t| self.place(t)).map(|place| Usage { place, possible: false }));
        }
        Some(out)
    }

    /// The class that `styles.box` in a script is.
    fn style_behind(&self, t: Target) -> Option<Target> {
        let (_, name) = self.target(t)?;
        if name.role != Role::Attr {
            return None;
        }
        let Look::Is(found) = self.look_at(t) else { return None };
        found
            .into_iter()
            .find(|t| t.name != NONE && self.target(*t).is_some_and(|(f, n)| f.lang == Lang::Css && n.role == Role::StyleDef))
    }
}
