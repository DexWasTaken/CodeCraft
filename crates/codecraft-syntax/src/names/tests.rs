use super::*;

/// Where each name after a `‹` in `text` leads: the line (from 1) of its definition in the file, or else
/// its role and what it hangs on.
fn marked(lang: Lang, text: &str) -> Vec<String> {
    let plain = text.replace('‹', "");
    let marks = text.match_indices('‹').enumerate().map(|(n, (at, mark))| at - n * mark.len());
    let facts = facts(lang, &plain).unwrap();
    let word = |entry: u32| facts.words[facts.names[entry as usize].word as usize].as_str();
    let show = |byte: usize| {
        let before = plain[..byte].rsplit('\n').next().unwrap_or_default();
        let place = (plain[..byte].matches('\n').count() as u32, before.chars().count() as u32);
        let found = facts.names.iter().find(|n| (n.line, n.col) == place);
        assert!(found.is_some(), "nothing after {before:?}");
        let mut name = *found.unwrap();
        while name.role == Role::Use && name.to != NONE {
            name = facts.names[name.to as usize];
        }
        match name.role {
            role if role.defines() => format!("{}", name.line + 1),
            role if name.on != NONE => format!("{role:?} {}", word(name.on)),
            role => format!("{role:?}"),
        }
    };
    marks.map(show).collect()
}

#[test]
fn rust_scopes() {
    let got = marked(
        Lang::Rust,
        "fn f(x: u8) {
    let x = ‹x + 1;
    let y = ‹x;
    if let Some(x) = Some(‹x) { ‹x; } else { ‹x; }
    match y { A(z) | B(‹z) => ‹z, n if ‹n > 1 => 0 }
    for y in ‹y { ‹y }
    let c = |x| ‹x;
    println!(\"{‹y:?} {}\", ‹x, self.‹a);
    ‹later();
    fn later() {}
}
mod x { fn g() { ‹f() } }
fn g() { let x = 1; ‹x::g(); ‹x }",
    );
    let want = [
        "1", "2", "2", "4", "2", "5", "5", "5", "3", "6", "7", "3", "2", "Attr", "10", "Use x", "12", "13",
    ];
    assert_eq!(got, want);
}

#[test]
fn rust_members_and_paths() {
    let got = marked(
        Lang::Rust,
        "struct S<T> { ‹a: T }
enum E { V { b: u8 } }
impl<T> S<T> {
    fn new(a: T) -> ‹Self { ‹Self::‹make(); S { ‹a } }
    fn run(&self) { self.‹a; self.a.‹len(); assert!(self.‹run(), E::‹V { b: 1 }) }
}
fn g(e: E) { let E::V { ‹b } = e; ‹b; crate::‹x::‹y(); h().‹z }",
    );
    let want = [
        "1",
        "1",
        "1",
        "Path Self",
        "4",
        "Attr S",
        "Attr a",
        "Attr S",
        "Path E",
        "7",
        "7",
        "Path crate",
        "Path x",
        "Attr",
    ];
    assert_eq!(got, want);
}

#[test]
fn rust_imports() {
    let text = "use crate::a::{self, b::{C as D, *}, e};\nuse look::look;\nuse super::*;\nfn f() { D; a::x; look(); }";
    let f = facts(Lang::Rust, text).unwrap();
    let word = |n: u32| f.names.get(n as usize).map_or("-", |n| f.words[n.word as usize].as_str());
    let got: Vec<_> = f.imports.iter().map(|i| (word(i.on), i.name.as_str(), i.alias.as_str())).collect();
    let want = [
        ("a", "", "a"),
        ("b", "C", "D"),
        ("b", "*", ""),
        ("a", "e", "e"),
        ("look", "look", "look"),
        ("super", "*", ""),
    ];
    assert_eq!(got, want);
    let uses = |w: &str| {
        let uses = f.names.iter().filter(|n| f.words[n.word as usize] == w && n.role == Role::Use);
        uses.map(|n| n.to != NONE).collect::<Vec<_>>()
    };
    assert_eq!((uses("D"), uses("a"), uses("look")), (vec![true], vec![true], vec![false, true]));
}

#[test]
fn typescript_scopes() {
    let got = marked(
        Lang::TypeScript,
        "const a = 1;
function f(b: ‹T, { c, d: e = ‹a }: P, ...r) {
  { const a = ‹b; ‹a; var v = 1; }
  ‹a; ‹v; ‹c; ‹e; ‹r; ‹d;
  a => ‹a;
  for (const i of ‹a) ‹i;
  try {} catch (x) { ‹x }
  [‹a] = [2];
}
type T = { ‹p: string };
type L<K> = K extends Array<infer U> ? ‹U : ‹K;
import type { P } from './p';
‹P; ({ ‹a }); f().‹g; a.‹h;",
    );
    let want = [
        "10", "1", "2", "3", "1", "3", "2", "2", "2", "Use", "5", "1", "6", "7", "1", "10", "11", "11", "Import", "1", "Attr", "Attr a",
    ];
    assert_eq!(got, want);
}

#[test]
fn typescript_members() {
    let got = marked(
        Lang::TypeScript,
        "class A extends B {
  constructor(private db: Db) { super(); this.‹late = 1; }
  x = 1;
  run() { this.‹x; this.‹db; super.‹run(); this.late = 2; }
}
enum E { One }
const api = { ‹get() {}, deep: { ‹er: 1 } };
call({ ‹key: 1 });
namespace N { export const ‹inner = 1; }",
    );
    assert_eq!(got, ["2", "Attr A", "Attr A", "Attr B", "7", "7", "Key", "9"]);
}

#[test]
fn javascript_modules() {
    let text = "import D, { a as b, c } from './m';
import * as ns from 'ns';
export { b as x } ;
export { y as z } from './y';
export * from './all';
export * as all from './all';
export default D;
const { p, q: r } = require('./cjs');
const whole = require('./cjs');";
    let f = facts(Lang::JavaScript, text).unwrap();
    let import = |i: &Import| (f.paths[i.path as usize].clone(), i.name.clone(), i.alias.clone(), i.public);
    let got: Vec<_> = f.imports.iter().map(import).collect();
    let want = [
        ("./m", "default", "D", false),
        ("./m", "a", "", false),
        ("./m", "a", "b", false),
        ("./m", "c", "c", false),
        ("ns", "", "ns", false),
        ("./y", "y", "", false),
        ("./y", "y", "z", true),
        ("./all", "*", "", true),
        ("./all", "", "all", true),
        ("./cjs", "p", "p", false),
        ("./cjs", "q", "", false),
        ("./cjs", "q", "r", false),
        ("./cjs", "", "whole", false),
    ];
    assert_eq!(got, want.map(|w| (w.0.into(), w.1.into(), w.2.into(), w.3)));
    let exports = f
        .exports
        .iter()
        .map(|(n, e)| (n.as_str(), f.words[f.names[*e as usize].word as usize].as_str()));
    assert_eq!(exports.collect::<Vec<_>>(), [("x", "b"), ("default", "D")]);
}

#[test]
fn python_scopes() {
    let got = marked(
        Lang::Python,
        "date = 1
def f(date: ‹date, b=‹date, *rest):
    ‹date; ‹rest
    x = 1
    x = ‹x
    [‹y for y in x]
    def g():
        nonlocal x
        global top
        ‹x = 2
        top = 3
    with open() as h: ‹h
    try: pass
    except E as e: ‹e
    for i, (j, k) in x: ‹k
    match x:
        case [a, *more]: ‹a; ‹more
        case C(p=1) as whole: ‹whole
    if (w := 1): ‹w
‹top
class C(B):
    size = 1
    def run(self):
        ‹size; self.‹size; self.‹new = 1; super().‹run(); self.new = 2
    other = ‹size
f(‹b=1)",
    );
    let want = [
        "1", "1", "2", "2", "4", "6", "4", "12", "14", "15", "17", "17", "18", "19", "11", "Use", "Attr C", "24", "Attr B", "22", "Key f",
    ];
    assert_eq!(got, want);
}

#[test]
fn python_imports() {
    let text = "import a.b\nimport a.c as d\nfrom . import e\nfrom ..p.q import r as s, t\nfrom u import *\n";
    let f = facts(Lang::Python, text).unwrap();
    let import = |i: &Import| (f.paths[i.path as usize].clone(), i.name.clone(), i.alias.clone());
    let got: Vec<_> = f.imports.iter().map(import).collect();
    let want = [
        ("a", "", "a"),
        ("a.c", "", "d"),
        (".", "e", "e"),
        ("..p.q", "r", "s"),
        ("..p.q", "t", "t"),
        ("u", "*", ""),
    ];
    assert_eq!(got, want.map(|w| (w.0.into(), w.1.into(), w.2.into())));
    let modules = f.names.iter().filter(|n| n.role == Role::Module).map(|n| f.paths[n.to as usize].as_str());
    assert_eq!(modules.collect::<Vec<_>>(), ["a.b", "a", "a.c", "..p", "..p.q", "u"]);
}

#[test]
fn broken_code_still_gives_names() {
    let texts = [
        "",
        "use as b;",
        "use {",
        "extern crate as x",
        "import as x",
        "import {a as",
        "from . import",
        "def f(:",
        "class { ` ${ <a",
        "é.ü::ö › 😀 \t )}]",
        "export default",
        "m!(\"{é} {\", é.ö, ::x, .y)",
        "impl { fn self.x }",
        "global x\nx = 1",
        "const {a: {b}} = require(",
        "enum { A",
    ];
    for lang in [Lang::TypeScript, Lang::Tsx, Lang::JavaScript, Lang::Python, Lang::Rust] {
        for text in texts {
            facts(lang, text).unwrap();
        }
    }
}
