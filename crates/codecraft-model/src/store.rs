//! The index on disk. Any surprise in the file means there is none, and it is made again.

use std::path::Path;

use codecraft_syntax::{Facts, Import, Name, Role, Symbol, SymbolKind};

use crate::File;

/// Goes up whenever the format or what is collected changes.
const VERSION: &[u8] = b"CodeCraft index 2\n";

const KINDS: [SymbolKind; 13] = [
    SymbolKind::Class,
    SymbolKind::Struct,
    SymbolKind::Impl,
    SymbolKind::Interface,
    SymbolKind::Enum,
    SymbolKind::Type,
    SymbolKind::Namespace,
    SymbolKind::Function,
    SymbolKind::Method,
    SymbolKind::Variable,
    SymbolKind::Element,
    SymbolKind::Rule,
    SymbolKind::Key,
];

/// Write the index of the project in the folder `root`, through a second file so a crash never leaves
/// half of one.
pub fn save<'a>(to: &Path, root: &str, files: impl ExactSizeIterator<Item = &'a File>) -> std::io::Result<()> {
    let mut out = Writer(Vec::new());
    out.text(root);
    out.list(files, |out, file| {
        out.text(&file.path);
        out.number(file.modified);
        out.number(file.size);
        out.facts(&file.facts);
    });
    let sum = hash(&out.0);
    let mut bytes = VERSION.to_vec();
    bytes.extend(sum.to_le_bytes());
    bytes.append(&mut out.0);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = to.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, to)
}

/// The files in a saved index, when it is one for `root` from this version of the app.
pub fn load(from: &Path, root: &str) -> Option<Vec<File>> {
    let bytes = std::fs::read(from).ok()?;
    let (sum, rest) = bytes.strip_prefix(VERSION)?.split_at_checked(8)?;
    if hash(rest).to_le_bytes() != sum {
        return None;
    }
    let mut input = Reader(rest);
    if input.text()? != root {
        return None;
    }
    input.list(|input| {
        let path = input.text()?;
        let (modified, size) = (input.number()?, input.number()?);
        Some(File::new(path, modified, size, input.facts()?))
    })
}

/// FNV-1a over eight bytes at a time.
fn hash(bytes: &[u8]) -> u64 {
    let word = |chunk: &[u8]| chunk.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b));
    bytes
        .chunks(8)
        .fold(0xcbf2_9ce4_8422_2325, |h: u64, c| (h ^ word(c)).wrapping_mul(0x0100_0000_01b3).rotate_left(23))
}

struct Writer(Vec<u8>);

impl Writer {
    /// Seven bits a byte, so small numbers stay small.
    fn number(&mut self, mut n: u64) {
        while n > 127 {
            self.0.push(n as u8 | 128);
            n >>= 7;
        }
        self.0.push(n as u8);
    }

    /// An index, where `NONE` is the smallest.
    fn index(&mut self, n: u32) {
        self.number(u64::from(n.wrapping_add(1)));
    }

    /// One that is usually close to `from`.
    fn near(&mut self, n: u32, from: u32) {
        self.index(if n == u32::MAX { n } else { from.wrapping_sub(n) & 0x7fff_ffff });
    }

    fn text(&mut self, text: &str) {
        self.number(text.len() as u64);
        self.0.extend(text.as_bytes());
    }

    fn list<T>(&mut self, items: impl ExactSizeIterator<Item = T>, mut each: impl FnMut(&mut Writer, T)) {
        self.number(items.len() as u64);
        items.for_each(|item| each(self, item));
    }

    fn facts(&mut self, facts: &Facts) {
        self.list(facts.words.iter(), |out, w| out.text(w));
        let mut line = 0;
        self.list((0..facts.names.len() as u32).zip(&facts.names), |out, (i, n)| {
            out.number(u64::from(n.word));
            out.number(u64::from(n.line - line));
            line = n.line;
            out.number(u64::from(n.col));
            out.near(n.on, i);
            out.near(n.to, i);
            out.0.extend([n.role as u8, n.bits]);
        });
        self.list(facts.imports.iter(), |out, i| {
            out.index(i.path);
            out.index(i.on);
            out.text(&i.name);
            out.text(&i.alias);
            out.index(i.space);
            out.0.push(u8::from(i.public));
        });
        self.list(facts.paths.iter(), |out, p| out.text(p));
        self.list(facts.exports.iter(), |out, e| {
            out.text(&e.0);
            out.index(e.1);
        });
        self.0.push(u8::from(facts.es));
        self.list(facts.bases.iter(), |out, b| {
            out.index(b.0);
            out.index(b.1);
        });
        self.list(facts.symbols.iter(), |out, s| {
            out.text(&s.name);
            out.0.push(KINDS.iter().position(|k| *k == s.kind).unwrap_or(0) as u8);
            for n in [s.depth, s.line, s.col, s.lines.0, s.lines.1] {
                out.number(n as u64);
            }
        });
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    fn number(&mut self) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            n |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Some(n);
            }
        }
        None
    }

    fn small(&mut self) -> Option<u32> {
        u32::try_from(self.number()?).ok()
    }

    fn index(&mut self) -> Option<u32> {
        Some(self.small()?.wrapping_sub(1))
    }

    fn near(&mut self, from: u32) -> Option<u32> {
        let n = self.index()?;
        Some(if n == u32::MAX { n } else { from.wrapping_sub(n) & 0x7fff_ffff })
    }

    fn text(&mut self) -> Option<String> {
        let len = usize::try_from(self.number()?).ok()?;
        let (text, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        String::from_utf8(text.to_vec()).ok()
    }

    fn list<T>(&mut self, mut each: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let len = self.number()?;
        // Every item takes at least a byte.
        if len > self.0.len() as u64 {
            return None;
        }
        (0..len).map(|_| each(self)).collect()
    }

    fn facts(&mut self) -> Option<Facts> {
        let words = self.list(Self::text)?;
        let (mut line, mut i) = (0u32, 0);
        let names = self.list(|input| {
            let word = input.small()?;
            line = line.checked_add(input.small()?)?;
            let name = Name {
                word,
                line,
                col: input.small()?,
                on: input.near(i)?,
                to: input.near(i)?,
                role: Role::from_u8(input.byte()?)?,
                bits: input.byte()?,
            };
            i += 1;
            Some(name)
        })?;
        let imports = self.list(|input| {
            Some(Import {
                path: input.index()?,
                on: input.index()?,
                name: input.text()?,
                alias: input.text()?,
                space: input.index()?,
                public: input.byte()? != 0,
            })
        })?;
        Some(Facts {
            words,
            names,
            imports,
            paths: self.list(Self::text)?,
            exports: self.list(|input| Some((input.text()?, input.index()?)))?,
            es: self.byte()? != 0,
            bases: self.list(|input| Some((input.index()?, input.index()?)))?,
            symbols: self.list(|input| {
                let name = input.text()?;
                let kind = *KINDS.get(usize::from(input.byte()?))?;
                let mut number = || input.number().map(|n| n as usize);
                Some(Symbol {
                    name,
                    kind,
                    depth: number()?,
                    line: number()?,
                    col: number()?,
                    lines: (number()?, number()?),
                })
            })?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_the_same_and_notices_damage() {
        let text = "import { a as b } from './a';\nexport default class K extends b { x = () => this.y; é = 1 }\nconst c = { d: K };\n";
        let files = [
            File::parse("src/k.ts".into(), u64::MAX, 300, text).unwrap(),
            File::parse("a.rs".into(), 0, 0, "use super::*;").unwrap(),
        ];
        let dir = std::env::temp_dir().join(format!("codecraft-index-{}", std::process::id()));
        let path = dir.join("x.idx");
        save(&path, "C:/p", files.iter()).unwrap();
        let back = load(&path, "C:/p").unwrap();
        for (a, b) in files.iter().zip(&back) {
            assert_eq!(
                (&a.path, a.modified, a.size, &a.facts, &a.order),
                (&b.path, b.modified, b.size, &b.facts, &b.order)
            );
        }
        assert_eq!(back.len(), 2);
        assert!(load(&path, "C:/other").is_none());
        let mut bytes = std::fs::read(&path).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(load(&path, "C:/p").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
