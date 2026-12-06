//! Which file a module is.

use codecraft_syntax::{Lang, NONE};

use crate::resolve::{Look, Target};
use crate::{Family, File, Model};

const JS_ENDINGS: [&str; 9] = [".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"];

/// The folder of a path; empty at the top.
pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

/// `path` as seen from `from`, with `.` and `..` worked out. `None` when it leaves the project.
pub fn join(from: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// `path` and every folder above it, up to the project's own.
pub fn upwards(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |p| (!p.is_empty()).then(|| folder(p)))
}

/// What a file is called as a module: that of its folder for `mod.rs`, `index.ts` and the like.
pub fn module_name(path: &str) -> &str {
    let stem = |path: &str| path.rsplit('/').next().map_or(0, |n| n.find('.').unwrap_or(n.len()));
    let name = path.rsplit('/').next().unwrap_or_default();
    match &name[..stem(path)] {
        "mod" | "index" | "__init__" | "lib" | "main" if path.contains('/') => {
            let mut above = folder(path).rsplit('/');
            let first = above.next().unwrap_or_default();
            if first == "src" { above.next().unwrap_or(first) } else { first }
        }
        stem => stem,
    }
}

impl Model {
    fn is_file(&self, path: &str) -> Option<Look> {
        let file = *self.by_path.get(path)?;
        Some(Look::Is(vec![Target { file, name: NONE }]))
    }

    /// The module that `path` means in an import in `from`.
    pub(crate) fn module(&self, from: &File, path: &str) -> Look {
        match from.family() {
            Family::Python => self.python(from, path),
            Family::Js => self.js(from, path).unwrap_or(Look::Nothing),
            Family::Rust => Look::Nothing,
        }
    }

    fn js(&self, from: &File, path: &str) -> Option<Look> {
        let dir = folder(&from.path);
        if path.starts_with('.') {
            let path = join(dir, path)?;
            return self.js_at(&path).or_else(|| self.page_at(&path));
        }
        // From the top of a website, which can be any folder above.
        if let Some(rest) = path.strip_prefix('/') {
            return upwards(dir).find_map(|up| {
                ["", "public", "static"].iter().find_map(|top| {
                    let path = join(up, &format!("{top}/{rest}"))?;
                    self.js_at(&path).or_else(|| self.page_at(&path))
                })
            });
        }
        for up in upwards(dir) {
            if let Some(found) = self.config.aliases(up, path).find_map(|p| self.js_at(&p)) {
                return Some(found);
            }
        }
        if let Some(found) = self.config.package(path).find_map(|p| self.js_at(&p)) {
            return Some(found);
        }
        // What `@/` and `~/` usually mean, when no settings say so.
        let rest = path.strip_prefix("@/").or_else(|| path.strip_prefix("~/"))?;
        upwards(dir).find_map(|up| self.js_at(&join(up, &format!("src/{rest}"))?).or_else(|| self.js_at(&join(up, rest)?)))
    }

    /// A page without its ending, or that of a folder.
    fn page_at(&self, path: &str) -> Option<Look> {
        let index = join(path, "index.html")?;
        self.is_file(&format!("{path}.html")).or_else(|| self.is_file(&index))
    }

    fn js_at(&self, path: &str) -> Option<Look> {
        if Lang::from_path(path.as_ref()) != Lang::Plain
            && let Some(found) = self.is_file(path)
        {
            return Some(found);
        }
        let with = |path: &str| JS_ENDINGS.iter().find_map(|e| self.is_file(&format!("{path}{e}")));
        // TypeScript imports `x.ts` as `x.js`.
        let compiled = path
            .strip_suffix(".js")
            .or_else(|| path.strip_suffix(".jsx"))
            .or_else(|| path.strip_suffix(".mjs"));
        let index = join(path, "index").unwrap_or_default();
        with(path).or_else(|| with(compiled?)).or_else(|| with(&index))
    }

    fn python(&self, from: &File, path: &str) -> Look {
        let dir = folder(&from.path);
        let name = path.trim_start_matches('.');
        let dots = path.len() - name.len();
        let name = name.replace('.', "/");
        if dots > 0 {
            let up = "../".repeat(dots - 1);
            return join(dir, &format!("{up}{name}")).map_or(Look::Nothing, |p| self.python_at(&p));
        }
        // The folder the outermost package is in, the ones above that, `src`, and then next to the file.
        let package = |d: &&str| ["py", "pyi"].iter().any(|e| self.by_path.contains_key(&format!("{d}/__init__.{e}")));
        let top = upwards(dir).find(|d| !package(d)).unwrap_or_default();
        let places = upwards(top).chain(["src", dir]).filter_map(|d| join(d, &name));
        let mut folder = Look::Nothing;
        for place in places {
            match self.python_at(&place) {
                Look::Is(found) => return Look::Is(found),
                Look::Folder(f) if folder == Look::Nothing => folder = Look::Folder(f),
                _ => {}
            }
        }
        folder
    }

    /// The Python module at a path without its ending.
    pub(crate) fn python_at(&self, path: &str) -> Look {
        let inside = join(path, "__init__").unwrap_or_default();
        let endings = [format!("{inside}.py"), format!("{path}.py"), format!("{inside}.pyi"), format!("{path}.pyi")];
        if let Some(found) = endings.iter().find_map(|p| self.is_file(p)) {
            return found;
        }
        if self.links().folders.contains(path) {
            Look::Folder(path.to_owned())
        } else {
            Look::Nothing
        }
    }

    /// The file for a `mod name;` line.
    pub(crate) fn rust_child(&self, file: &File, entry: u32) -> Option<u32> {
        let mut path = file.word(entry).to_owned();
        let mut around = file.name(entry)?.on;
        // Inline modules around it are folders. They can't nest deeper than there are names.
        for _ in 0..file.facts.names.len() {
            let Some(outer) = file.name(around) else { break };
            path = format!("{}/{path}", file.word(around));
            around = outer.on;
        }
        let dir = folder(&file.path);
        let stem = file.path.strip_suffix(".rs")?;
        let name = stem.rsplit('/').next().unwrap_or_default();
        let root = matches!(name, "mod" | "lib" | "main" | "build") || matches!(dir.rsplit('/').next(), Some("tests" | "examples" | "benches" | "bin"));
        let dirs = if root { vec![dir] } else { vec![stem, dir] };
        let own = self.by_path.get(&file.path);
        dirs.into_iter().find_map(|dir| {
            let path = join(dir, &path)?;
            let found = self
                .by_path
                .get(&format!("{path}.rs"))
                .or_else(|| self.by_path.get(&format!("{path}/mod.rs")))?;
            (Some(found) != own).then_some(*found)
        })
    }

    pub(crate) fn rust_root(&self, mut file: u32) -> Look {
        for _ in 0..100 {
            match self.links().parents.get(&file) {
                Some(parent) => file = parent.0,
                None => break,
            }
        }
        Look::Is(vec![Target { file, name: NONE }])
    }

    /// The module around a module.
    pub(crate) fn rust_parent(&self, module: Target) -> Look {
        let parent = match self.target(module) {
            Some((_, name)) => Some((module.file, name.on)),
            None => self.links().parents.get(&module.file).copied(),
        };
        parent.map_or(Look::Nothing, |(file, name)| Look::Is(vec![Target { file, name }]))
    }

    /// A crate of this workspace.
    pub(crate) fn rust_crate(&self, name: &str) -> Look {
        self.config.crate_root(name).and_then(|p| self.is_file(p)).unwrap_or(Look::Nothing)
    }
}
