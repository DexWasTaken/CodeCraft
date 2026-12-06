use super::*;

/// A project from paths and texts. Every `‹` marks a place to ask about, in order.
struct Project {
    model: Model,
    marks: Vec<(String, usize, usize)>,
}

fn project(files: &[(&str, &str)]) -> Project {
    let mut marks = Vec::new();
    let (mut code, mut config) = (Vec::new(), Vec::new());
    for (path, text) in files {
        for (n, line) in text.split('\n').enumerate() {
            let cols = line.chars().enumerate().filter(|c| c.1 == '‹').enumerate();
            marks.extend(cols.map(|(before, (col, _))| ((*path).to_owned(), n, col - before)));
        }
        let text = text.replace('‹', "");
        if Config::is_config(path.rsplit('/').next().unwrap()) {
            config.push(((*path).to_owned(), text.clone()));
        }
        code.extend(File::parse((*path).to_owned(), 0, 0, &text).map(Arc::new));
    }
    Project {
        model: Model::new(code, Arc::new(Config::new(&config))),
        marks,
    }
}

fn short(p: &Place) -> String {
    format!("{}:{}", p.path, p.line + 1)
}

impl Project {
    /// The definition for every mark, as `file:line`. `?` goes before guesses, `here` is the mark itself.
    fn definitions(&self) -> Vec<String> {
        let show = |(path, line, col): &(String, usize, usize)| {
            let d = self.model.definition(path, *line, *col);
            let places: Vec<String> = d.places.iter().map(short).collect();
            match () {
                () if d.here => "here".to_owned(),
                () if d.guess => format!("?{}", places.join(" ")),
                () => places.join(" "),
            }
        };
        self.marks.iter().map(show).collect()
    }

    /// The usages of the first mark. `?` goes before possible ones.
    fn usages(&self) -> Vec<String> {
        let (path, line, col) = &self.marks[0];
        let found = self.model.usages(path, *line, *col).list;
        found
            .iter()
            .map(|u| format!("{}{}", if u.possible { "?" } else { "" }, short(&u.place)))
            .collect()
    }
}

#[test]
fn typescript_imports() {
    let p = project(&[
        ("tsconfig.json", r##"{"compilerOptions":{"paths":{"#lib/*":["lib/*"]}}}"##),
        (
            "src/a.ts",
            "export function load() {}\nfunction hidden() {}\nexport default class A { run() {} static make() {} }\nexport enum E { One }",
        ),
        (
            "src/index.ts",
            "export * from './a';\nexport { load as fetch } from './a.js';\nexport * as all from './a';",
        ),
        ("lib/util.ts", "export const util = { go() {} };\nconst inner = 1;\nexport { inner as outer };"),
        (
            "src/ui/b.tsx",
            "import ‹Thing, { ‹load as l, E } from '‹../a';
import { fetch, all, hidden } from '..';
import { util, outer } from '#lib/util';
import { outer as o2 } from '@/ui/c';
import React from 'react';
‹l(); ‹fetch(); all.‹load(); ‹hidden();
‹Thing.‹make(); E.‹One; util.‹go(); ‹outer; ‹o2;
React.‹run(); x().‹run(); Thing.‹nope(); console.‹run();
const ‹mine = <Thing ‹go={1} />;",
        ),
        ("src/ui/c.ts", "export { outer } from '#lib/util';"),
    ]);
    let want = [
        "src/a.ts:3",
        "src/a.ts:1",
        "src/a.ts:1",
        "src/a.ts:1",
        "src/a.ts:1",
        "src/a.ts:1",
        "",
        "src/a.ts:3",
        "src/a.ts:3",
        "src/a.ts:4",
        "lib/util.ts:1",
        "lib/util.ts:2",
        "lib/util.ts:2",
        "",
        "?src/a.ts:3",
        "",
        "",
        "here",
        "?lib/util.ts:1",
    ];
    assert_eq!(p.definitions(), want);
}

#[test]
fn typescript_usages_follow_other_names() {
    let p = project(&[
        ("a.ts", "export function ‹load() {}\nload();"),
        ("b.ts", "export { load as fetch } from './a';"),
        ("c.ts", "import { fetch as f } from './b';\nf();\nfunction load() {}\nload();"),
        ("d.ts", "import * as a from './a';\na.load();\nx.load();"),
    ]);
    assert_eq!(p.usages(), ["a.ts:2", "b.ts:1", "b.ts:1", "c.ts:1", "c.ts:1", "c.ts:2", "d.ts:2"]);
    let p = project(&[
        ("a.ts", "export default class A { ‹run() {} go() { this.run(); } }"),
        (
            "b.ts",
            "import B from './a';\nclass C extends B { x() { this.run(); super.run(); } }\nfunction f(y) { y.run(); }",
        ),
        ("c.ts", "class D { run() {} x() { this.run(); } }"),
    ]);
    assert_eq!(p.usages(), ["a.ts:1", "b.ts:2", "b.ts:2", "?b.ts:3"]);
}

#[test]
fn commonjs() {
    let p = project(&[
        ("a.js", "function load() {}\nmodule.exports = { load, go: load };"),
        ("b.js", "exports.save = () => {};"),
        (
            "c.js",
            "const a = require('./a');\nconst { save } = require('./b');\na.‹load(); ‹save(); a.‹go();",
        ),
    ]);
    assert_eq!(p.definitions(), ["a.js:1", "b.js:1", "a.js:1"]);
}

#[test]
fn python_imports() {
    let p = project(&[
        ("app/__init__.py", "from .core import run as start"),
        (
            "app/core.py",
            "def run(fast=False): pass\nclass Base:\n    def hello(self): self.name = 1\nLIMIT = 1",
        ),
        ("app/plain/util.py", "def helper(): pass"),
        (
            "app/main.py",
            "import os
import app.core
import app.plain.util as u
from app import ‹start, core
from ..nowhere import x
from .core import *
from app.plain import util
‹start(); app.core.‹run(‹fast=True); u.‹helper(); core.‹LIMIT; ‹LIMIT; util.‹helper()
os.‹run(); ‹x; ‹print()
class K(core.Base):
    def go(self): self.‹hello(); super().‹hello(); self.‹name
thing = go()
thing.‹hello()",
        ),
        ("tests/test_main.py", "from app.‹core import ‹run"),
    ]);
    let want = [
        "app/core.py:1",
        "app/core.py:1",
        "app/core.py:1",
        "app/core.py:1",
        "app/plain/util.py:1",
        "app/core.py:4",
        "app/core.py:4",
        "app/plain/util.py:1",
        "",
        "",
        "",
        "app/core.py:3",
        "app/core.py:3",
        "app/core.py:3",
        "?app/core.py:3",
        "app/core.py:1",
        "app/core.py:1",
    ];
    assert_eq!(p.definitions(), want);
}

#[test]
fn python_parameters_are_used_by_name() {
    let p = project(&[
        ("a.py", "def f(‹size):\n    return size\ndef g(size): pass\n"),
        ("b.py", "from a import f, g\nf(size=1)\ng(size=2)\nsize = 3"),
    ]);
    assert_eq!(p.usages(), ["a.py:2", "b.py:2"]);
}

#[test]
fn rust_paths() {
    let p = project(&[
        ("crates/a/Cargo.toml", "[package]\nname = \"my-a\""),
        ("crates/a/src/lib.rs", "mod tree;\npub use tree::{Node, grow};\npub mod deep;"),
        (
            "crates/a/src/tree.rs",
            "pub struct Node { pub size: u8 }\npub fn grow() {}\npub enum Kind { Leaf, Twig { n: u8 } }\npub trait Cut { fn cut(&self) {} }",
        ),
        (
            "crates/a/src/deep/mod.rs",
            "pub mod inner { pub fn f() { super::super::‹grow() } }\nimpl crate::Node { pub fn new() -> Self { Self::‹new() } }",
        ),
        (
            "crates/b/src/main.rs",
            "mod tree;
use my_a::{Node, deep::inner, ‹deep};
use std::fs;
fn main() {
    let tree = Node::‹new();
    tree.‹size; tree::‹local(); inner::‹f(); my_a::‹grow(); fs::‹new(); String::‹new();
    Node { ‹size: 1 };
    deep::inner::‹f();
    println!(\"{}\", tree::‹local());
}
#[cfg(test)]
mod tests { use super::*; fn t() { ‹main(); ‹tree::local(); ‹Node::new(); } }",
        ),
        ("crates/b/src/tree.rs", "use my_a::Node;\npub fn local() {}\nuse crate::‹main;\nfn size() {}"),
        (
            "crates/a/src/extra.rs",
            "use super::tree::Kind::{self, *};\nuse crate::tree::Cut;\nimpl Cut for crate::Node {}\nfn f() { ‹Leaf; Kind::‹Leaf; match x { Twig { ‹n } => n }; crate::Node::‹cut() }",
        ),
    ]);
    // `extra.rs` has no `mod` line, so nothing leads out of it.
    let mut got = p.definitions();
    assert_eq!(got.split_off(got.len() - 4), ["", "", "here", ""]);
    let want = [
        "crates/a/src/tree.rs:2",
        "crates/a/src/deep/mod.rs:2",
        "crates/a/src/deep/mod.rs:1",
        "crates/a/src/deep/mod.rs:2",
        "?crates/a/src/tree.rs:1",
        "crates/b/src/tree.rs:2",
        "crates/a/src/deep/mod.rs:1",
        "crates/a/src/tree.rs:2",
        "",
        "",
        "crates/a/src/tree.rs:1",
        "crates/a/src/deep/mod.rs:1",
        "crates/b/src/tree.rs:2",
        "crates/b/src/main.rs:4",
        "crates/b/src/tree.rs:1",
        "crates/a/src/tree.rs:1",
        "crates/b/src/main.rs:4",
    ];
    assert_eq!(got, want);
}

#[test]
fn rust_enums_and_traits() {
    let p = project(&[
        ("src/lib.rs", "mod a;\nmod b;"),
        (
            "src/a.rs",
            "pub enum Kind { Leaf, Twig { n: u8 } }\npub trait Cut { fn cut(&self) {} }\nimpl Cut for Kind {}",
        ),
        (
            "src/b.rs",
            "use super::a::Kind::{self, *};\nfn f() { ‹Leaf; Kind::‹Leaf; match x { Twig { ‹n } => n }; Kind::‹cut(x) }",
        ),
    ]);
    assert_eq!(p.definitions(), ["src/a.rs:1", "src/a.rs:1", "src/a.rs:1", "src/a.rs:2"]);
}

#[test]
fn rust_usages() {
    let p = project(&[
        ("src/lib.rs", "mod a;\nmod b;"),
        ("src/a.rs", "pub struct ‹S { x: u8 }\nimpl S { fn x(&self) -> Self { S { x: self.x } } }"),
        ("src/b.rs", "use crate::a::S as T;\nfn f(t: T) { t.x(); }\nstruct S;\nfn g(s: S) {}"),
    ]);
    assert_eq!(p.usages(), ["src/a.rs:2", "src/a.rs:2", "src/b.rs:1", "src/b.rs:1", "src/b.rs:2"]);
}

#[test]
fn names_from_outside_are_matched_by_name() {
    let p = project(&[
        ("src/lib.rs", "use std::fs;\nfn f() { ‹fs::read(); }"),
        ("src/b.rs", "fn fs() {}\nfn g() { std::fs::read(); }"),
    ]);
    assert_eq!(p.usages(), ["?src/b.rs:2", "?src/lib.rs:1", "?src/lib.rs:2"]);
}

#[test]
fn circles_end() {
    let p = project(&[
        ("a.ts", "export * from './b';\nexport { x } from './b';\nexport { x as y } from './a';"),
        ("b.ts", "export * from './a';\nexport { x } from './a';\nimport { ‹x, ‹y, ‹z } from './a';"),
        ("src/lib.rs", "mod m;\npub use m::*;\npub use self::n::n;\nfn f() { ‹gone(); ‹n(); }"),
        ("src/m.rs", "pub use crate::*;\ntype A = B;\ntype B = A;\nfn f() { A::‹x(); }"),
        (
            "a.py",
            "from b import *\nfrom b import q\n‹q\n‹r\nclass A(B): pass\nclass B(A):\n    def f(self): self.‹x()",
        ),
        ("b.py", "from a import *\nfrom a import q"),
    ]);
    assert_eq!(p.definitions(), ["", "", "", "", "", "", "", "", "?"]);
}

#[test]
fn unsaved_text_replaces_a_file() {
    let p = project(&[("a.ts", "export const x = 1;"), ("b.ts", "import { ‹x } from './a';")]);
    let file = File::parse("a.ts".into(), 0, 0, "\n\nexport const x = 1;");
    let changed = p.model.with(vec![("a.ts".into(), file)]);
    assert_eq!(changed.definition("b.ts", 0, 9).places.iter().map(short).collect::<Vec<_>>(), ["a.ts:3"]);
    assert!(p.model.with(vec![("a.ts".into(), None)]).definition("b.ts", 0, 9).places.is_empty());
}

/// `cargo test --release -p codecraft-model -- --ignored --nocapture`, with a folder in `CODECRAFT_PROJECT`.
#[test]
#[ignore = "timing, run by hand"]
fn timing() {
    let root = std::path::PathBuf::from(std::env::var("CODECRAFT_PROJECT").unwrap());
    let mut folders = vec![root.clone()];
    let mut texts = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if let (true, Ok(text)) = (File::is_code(Lang::from_path(&path)), std::fs::read_to_string(&path)) {
                let rel = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                texts.push((rel, text));
            }
        }
    }
    let lines: usize = texts.iter().map(|t| t.1.lines().count()).sum();
    let t = std::time::Instant::now();
    let files: Vec<_> = texts
        .into_iter()
        .filter(|t| t.1.len() < 1 << 20)
        .filter_map(|t| File::parse(t.0, 0, 0, &t.1))
        .map(Arc::new)
        .collect();
    let names: usize = files.iter().map(|f| f.facts.names.len()).sum();
    println!("{} files, {lines} lines, {names} names: parsed in {:?} on one thread", files.len(), t.elapsed());
    let saved = std::env::temp_dir().join("codecraft-timing.idx");
    let t = std::time::Instant::now();
    save(&saved, "", files.iter().map(Arc::as_ref)).unwrap();
    println!("saved {} bytes in {:?}", std::fs::metadata(&saved).unwrap().len(), t.elapsed());
    let t = std::time::Instant::now();
    load(&saved, "").unwrap();
    println!("loaded in {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let model = Model::new(files, Arc::default());
    model.links();
    println!("linked in {:?}", t.elapsed());
    let mut slowest = (std::time::Duration::ZERO, String::new());
    let (mut found, mut guesses, mut asked) = (0, 0, 0);
    for file in model.files().iter().step_by(7) {
        for n in file.facts.names.iter().step_by(11) {
            let t = std::time::Instant::now();
            let d = model.definition(&file.path, n.line as usize, n.col as usize);
            asked += 1;
            found += usize::from(!d.guess && (d.here || !d.places.is_empty()));
            guesses += usize::from(d.guess);
            if t.elapsed() > slowest.0 {
                slowest = (t.elapsed(), format!("{} {}:{}", d.name, file.path, n.line + 1));
            }
        }
    }
    println!("{asked} definitions: {found} found, {guesses} guessed, slowest {slowest:?}");
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for file in model.files().iter().step_by(model.files().len() / 40 + 1) {
        for n in file.facts.names.iter().filter(|n| n.role.defines()).step_by(17) {
            let t = std::time::Instant::now();
            let u = model.usages(&file.path, n.line as usize, n.col as usize);
            if t.elapsed() > slowest.0 {
                slowest = (t.elapsed(), format!("{} ({} usages)", u.name, u.list.len()));
            }
        }
    }
    println!("slowest usages {slowest:?}");
}

#[test]
fn html_css_and_json_definitions() {
    let p = project(&[
        (
            "web/index.html",
            "<link href=\"‹css/site.css?v=1\"><a href=\"‹/about\">a</a><a href=\"#‹top\">b</a><a href=\"https://x.y\">c</a>
<div id=\"‹top\" class=\"card ‹nav-bar ‹local\" style=\"color: var(‹--ink)\" onclick=\"‹go()\"></div>
<style>.local { animation: ‹spin 1s infinite }</style>
<script src=\"‹./app.js\"></script>
<script>function go() { document.getElementById('‹top'); ‹go(); }</script>",
        ),
        ("web/public/about.html", "<p id=\"top\"></p>"),
        (
            "web/css/site.css",
            "@import '‹base.css';\n.nav-bar:hover { }\n.‹nav-bar { color: var(‹--ink) }\n@media print { .‹nav-bar { } }\n@keyframes spin { }\n#‹lone { }",
        ),
        (
            "web/css/base.css",
            ":root { ‹--ink: red }\n[data-dark] { ‹--ink: blue }\n.a .only { }\n.two-b { }",
        ),
        (
            "web/app.jsx",
            "import s from './css/base.css';\nconst x = <b className={on ? '‹nav-bar' : `x`} id=\"k\">{s.‹only}</b>;\nel.classList.add('‹two-b'); el.querySelector('p.‹nav-bar[a=\".b\"] > #‹k');\nif (x === 'nav-bar') {}",
        ),
        ("web/app.js", ""),
        (
            "api.json",
            "{\"$defs\": {\n\"‹User\": {\"next\": {\"$ref\": \"#/$defs/‹User\"}}\n}, \"x\": \"‹./web/app.js\", \"$ref\": \"‹./b.json#/a\"}",
        ),
        ("b.json", "{}"),
    ]);
    let want = [
        "web/css/site.css:1",
        "web/public/about.html:1",
        "web/index.html:2",
        "here",
        "web/css/site.css:3",
        "web/index.html:3",
        "web/css/base.css:1",
        "web/index.html:5",
        "web/css/site.css:5",
        "web/app.js:1",
        "web/index.html:2",
        "web/index.html:5",
        "web/css/base.css:1",
        "here",
        "web/css/base.css:1",
        "web/css/site.css:3",
        "here",
        "here",
        "web/css/base.css:1",
        "web/css/site.css:3",
        "web/css/base.css:3",
        "web/css/base.css:4",
        "web/css/site.css:3",
        "web/app.jsx:2",
        "here",
        "api.json:2",
        "web/app.js:1",
        "b.json:1",
    ];
    assert_eq!(p.definitions(), want);
}

#[test]
fn style_usages() {
    let css = ".‹box { }\n.box:hover { }\n.a .box { }";
    let files = |css| {
        [
            ("a.css", css),
            ("b.html", "<p class=\"x box\" id=\"box\"></p>"),
            ("c.js", "import s from './a.css';\nconst box = s.box;\nuse(box);"),
        ]
    };
    assert_eq!(project(&files(css)).usages(), ["a.css:2", "a.css:3", "b.html:1", "c.js:2"]);
    let p = project(&[
        ("a.html", "<p id=\"‹x\"></p><a href=\"#x\"></a>"),
        ("b.html", "<p id=\"x\"></p><a href=\"#x\"></a>"),
        ("c.css", "#x { }"),
    ]);
    assert_eq!(p.usages(), ["a.html:1", "c.css:1"]);
    let p = project(&[("a.json", "{\"d\": {\"‹T\": 1}, \"$ref\":\n\"#/d/T\"}")]);
    assert_eq!(p.usages(), ["a.json:2"]);
}
