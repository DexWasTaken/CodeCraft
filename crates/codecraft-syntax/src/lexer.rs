//! A small line lexer for languages without a tree-sitter grammar here, and files too large to parse.
//! Knows comments, strings, numbers, keywords, constants, types and calls for a handful of languages.

use std::ops::Range;
use std::path::Path;

use crate::packs::{self, PackLang};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Rust,
    Toml,
    Json,
    Markdown,
    Html,
    Css,
    /// These three have colours by line only.
    Scss,
    Less,
    Xml,
    /// One from a pack, by its number.
    Pack(u8),
    Plain,
}

impl Lang {
    pub fn from_path(path: &Path) -> Lang {
        match Lang::built_in(path) {
            Lang::Plain => packs::find(path).unwrap_or(Lang::Plain),
            lang => lang,
        }
    }

    /// The language of a file, leaving packs aside.
    pub fn built_in(path: &Path) -> Lang {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
            "py" | "pyi" => Lang::Python,
            "rs" => Lang::Rust,
            "toml" | "lock" => Lang::Toml,
            "json" | "jsonc" => Lang::Json,
            "md" | "markdown" => Lang::Markdown,
            "html" | "htm" => Lang::Html,
            "svg" | "xml" => Lang::Xml,
            "css" => Lang::Css,
            "scss" => Lang::Scss,
            "less" => Lang::Less,
            _ => Lang::Plain,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::TypeScript => "TypeScript",
            Lang::Tsx => "TypeScript JSX",
            Lang::JavaScript => "JavaScript",
            Lang::Python => "Python",
            Lang::Rust => "Rust",
            Lang::Toml => "TOML",
            Lang::Json => "JSON",
            Lang::Markdown => "Markdown",
            Lang::Html => "HTML",
            Lang::Css => "CSS",
            Lang::Scss => "SCSS",
            Lang::Less => "Less",
            Lang::Xml => "XML",
            Lang::Pack(_) => self.pack().map_or("Plain text", |p| p.name),
            Lang::Plain => "Plain text",
        }
    }

    fn pack(self) -> Option<&'static PackLang> {
        match self {
            Lang::Pack(n) => packs::get(n),
            _ => None,
        }
    }

    /// What stands after the name of a setting, in languages from packs that are about settings.
    pub fn keys(self) -> Option<&'static str> {
        self.pack()?.keys
    }

    /// Whether a line ending in `:` opens a block.
    pub fn colon_opens_block(self) -> bool {
        self == Lang::Python || self.keys() == Some(":")
    }

    pub fn line_comment(self) -> Option<&'static str> {
        match self {
            Lang::Pack(_) => self.pack()?.line_comment,
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Rust | Lang::Json | Lang::Scss | Lang::Less => Some("//"),
            Lang::Python | Lang::Toml => Some("#"),
            _ => None,
        }
    }

    /// What goes around a comment, for languages without line comments.
    pub fn block_comment(self) -> Option<(&'static str, &'static str)> {
        match self {
            Lang::Pack(_) => self.pack()?.block_comment,
            Lang::Css => Some(("/*", "*/")),
            Lang::Html | Lang::Xml | Lang::Markdown => Some(("<!--", "-->")),
            _ => None,
        }
    }

    /// The words the language itself has.
    pub fn words(self) -> impl Iterator<Item = &'static str> {
        self.keywords().iter().chain(self.constants()).copied()
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Lang::Pack(_) => self.pack().map_or(&[], |p| &p.keywords),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => &[
                "abstract",
                "as",
                "async",
                "await",
                "break",
                "case",
                "catch",
                "class",
                "const",
                "continue",
                "declare",
                "default",
                "delete",
                "do",
                "else",
                "enum",
                "export",
                "extends",
                "finally",
                "for",
                "from",
                "function",
                "get",
                "if",
                "implements",
                "import",
                "in",
                "instanceof",
                "interface",
                "keyof",
                "let",
                "namespace",
                "new",
                "of",
                "private",
                "protected",
                "public",
                "readonly",
                "return",
                "set",
                "static",
                "switch",
                "throw",
                "try",
                "type",
                "typeof",
                "var",
                "void",
                "while",
                "yield",
            ],
            Lang::Python => &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from",
                "global", "if", "import", "in", "is", "lambda", "match", "case", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
                "yield",
            ],
            Lang::Rust => &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop",
                "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "super", "trait", "type", "unsafe", "use", "where", "while",
            ],
            _ => &[],
        }
    }

    fn constants(self) -> &'static [&'static str] {
        match self {
            Lang::Pack(_) => self.pack().map_or(&[], |p| &p.constants),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => &["true", "false", "null", "undefined", "this", "super", "NaN", "Infinity"],
            Lang::Python => &["True", "False", "None", "self", "cls"],
            Lang::Rust => &["true", "false", "self", "Self", "None", "Some", "Ok", "Err"],
            Lang::Toml | Lang::Json => &["true", "false", "null"],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Keyword,
    String,
    Type,
    Number,
    Comment,
    Function,
    Constant,
    Punct,
}

/// What an unfinished construct carries into the next line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    BlockComment,
    /// A string that may span lines: JS template, Python triple quote, Rust or TOML multi-line.
    LongString(Quote),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quote {
    Backtick,
    TripleDouble,
    TripleSingle,
    Double,
}

impl Quote {
    fn close(self) -> &'static str {
        match self {
            Quote::Backtick => "`",
            Quote::TripleDouble => "\"\"\"",
            Quote::TripleSingle => "'''",
            Quote::Double => "\"",
        }
    }
}

/// Colour runs for one line, and the state the next line starts in.
pub fn line(lang: Lang, text: &str, state: State) -> (Vec<(Range<usize>, Kind)>, State) {
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut push = |range: Range<usize>, kind: Kind| {
        if range.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, k)) if *k == kind && last.end == range.start => last.end = range.end,
            _ => out.push((range, kind)),
        }
    };
    let b = text.as_bytes();
    let mut i = 0;

    // Finish whatever the previous line left open.
    match state {
        State::BlockComment => match text.find("*/") {
            Some(end) => {
                push(0..end + 2, Kind::Comment);
                i = end + 2;
            }
            None => {
                push(0..b.len(), Kind::Comment);
                return (out, State::BlockComment);
            }
        },
        State::LongString(q) => match find_close(text, 0, q.close()) {
            Some(end) => {
                push(0..end, Kind::String);
                i = end;
            }
            None => {
                push(0..b.len(), Kind::String);
                return (out, state);
            }
        },
        State::Normal => {}
    }

    if lang == Lang::Markdown {
        let trimmed = text.trim_start();
        let kind = if trimmed.starts_with('#') {
            Kind::Keyword
        } else if trimmed.starts_with("```") {
            Kind::String
        } else if trimmed.starts_with('>') {
            Kind::Comment
        } else {
            Kind::Text
        };
        if kind != Kind::Text {
            push(0..b.len(), kind);
            return (out, State::Normal);
        }
        // Inline code spans.
        while i < b.len() {
            if b[i] == b'`' {
                let end = text[i + 1..].find('`').map_or(b.len(), |e| i + 1 + e + 1);
                push(i..end, Kind::String);
                i = end;
            } else {
                let next = text[i..].find('`').map_or(b.len(), |e| i + e);
                push(i..next, Kind::Text);
                i = next;
            }
        }
        return (out, State::Normal);
    }
    if lang == Lang::Plain {
        push(i..b.len(), Kind::Text);
        return (out, State::Normal);
    }

    let packed = lang.pack().is_some();
    let keys = lang.keys();
    let key = keys.filter(|_| i == 0).and_then(|mark| key_at(text, mark));
    let comment = lang.line_comment();
    let css = matches!(lang, Lang::Css | Lang::Scss | Lang::Less);
    let slashed = lang.pack().is_some_and(|p| p.block_comment == Some(("/*", "*/")));
    let block = css || slashed || matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Rust | Lang::Json);
    // Names there may hold dashes.
    let dashed = css || keys.is_some();
    let mut prev_word: &str = "";
    while i < b.len() {
        let rest = &text[i..];
        let c = b[i];
        if let Some(key) = key.as_ref().filter(|k| k.start == i) {
            push(key.clone(), Kind::Keyword);
            i = key.end;
            continue;
        }
        // In a pack's language, a `#` right after something else is part of it, as in a web address.
        let apart = || text[..i].chars().next_back().is_none_or(char::is_whitespace);
        if let Some(lc) = comment
            && rest.starts_with(lc)
            && (!packed || lc != "#" || apart())
        {
            push(i..b.len(), Kind::Comment);
            return (out, State::Normal);
        }
        if block && rest.starts_with("/*") {
            match rest[2..].find("*/") {
                Some(e) => {
                    push(i..i + 2 + e + 2, Kind::Comment);
                    i += 2 + e + 2;
                    continue;
                }
                None => {
                    push(i..b.len(), Kind::Comment);
                    return (out, State::BlockComment);
                }
            }
        }
        if matches!(lang, Lang::Html | Lang::Xml) && rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(b.len(), |e| i + e + 3);
            push(i..end, Kind::Comment);
            i = end;
            continue;
        }
        // In a pack's language, a `'` right after a letter is an apostrophe.
        if packed && c == b'\'' && text[..i].chars().next_back().is_some_and(char::is_alphanumeric) {
            push(i..i + 1, Kind::Punct);
            i += 1;
            continue;
        }
        if c == b'"' || c == b'\'' || c == b'`' {
            let long = match (lang, c) {
                (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, b'`') => Some(Quote::Backtick),
                (Lang::Python | Lang::Toml, b'"') if rest.starts_with("\"\"\"") => Some(Quote::TripleDouble),
                (Lang::Python | Lang::Toml, b'\'') if rest.starts_with("'''") => Some(Quote::TripleSingle),
                (Lang::Rust, b'"') => Some(Quote::Double),
                _ => None,
            };
            // A Rust lifetime or char like 'a is not a string start unless it closes quickly.
            if lang == Lang::Rust && c == b'\'' && !rest.get(2..3).is_some_and(|s| s == "'") && !rest.starts_with("'\\") {
                push(i..i + 1, Kind::Punct);
                i += 1;
                continue;
            }
            let (open_len, close) = match long {
                Some(q) => (q.close().len(), q.close()),
                None => (1, &rest[..1]),
            };
            match find_close(text, i + open_len, close) {
                Some(end) => {
                    push(i..end, Kind::String);
                    i = end;
                }
                None => {
                    push(i..b.len(), Kind::String);
                    return (out, long.map_or(State::Normal, State::LongString));
                }
            }
            continue;
        }
        // A CSS hex colour reads as one number.
        if css && c == b'#' && rest[1..].starts_with(|ch: char| ch.is_ascii_hexdigit()) {
            let end = i + 1 + rest[1..].bytes().take_while(u8::is_ascii_alphanumeric).count();
            push(i..end, Kind::Number);
            i = end;
            continue;
        }
        if c.is_ascii_digit() {
            let end = i + rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.').count();
            push(i..end, Kind::Number);
            i = end;
            continue;
        }
        // Only a letter, `_` or `$` starts a word. (Testing the first byte alone let any non-ASCII
        // character in, such as `›`, which then matched zero characters and never advanced.)
        let first = rest.chars().next().unwrap_or(' ');
        // CSS names may hold and start with dashes (`--shell-bg`, `-webkit-x`).
        let css_word = css && first == '-' && rest[1..].starts_with(|ch: char| ch.is_alphabetic() || ch == '-');
        if first.is_alphabetic() || first == '_' || first == '$' || css_word {
            let len: usize = rest
                .char_indices()
                .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_' || *ch == '$' || (dashed && *ch == '-')))
                .map_or(rest.len(), |(n, _)| n);
            let word = &rest[..len];
            let after = rest[len..].trim_start();
            let kind = if lang == Lang::Toml || lang == Lang::Json {
                if lang.constants().contains(&word) {
                    Kind::Constant
                } else if lang == Lang::Toml && after.starts_with('=') {
                    Kind::Keyword
                } else {
                    Kind::Text
                }
            } else if css {
                if after.starts_with('(') {
                    Kind::Function
                } else if after.starts_with(':') && !after.starts_with("::") && prev_word != ":" {
                    Kind::Keyword
                } else {
                    Kind::Text
                }
            } else if keys.is_some() {
                // Settings: only the pack's own words stand out.
                if lang.constants().contains(&word) {
                    Kind::Constant
                } else if lang.keywords().contains(&word) {
                    Kind::Keyword
                } else {
                    Kind::Text
                }
            } else if matches!(lang, Lang::Html | Lang::Xml) {
                if prev_word == "<" || prev_word == "</" { Kind::Keyword } else { Kind::Text }
            } else if lang.keywords().contains(&word) {
                Kind::Keyword
            } else if lang.constants().contains(&word) {
                Kind::Constant
            } else if after.starts_with('(') || (lang == Lang::Rust && after.starts_with('!')) {
                Kind::Function
            } else if word.chars().next().is_some_and(char::is_uppercase) && word.chars().any(char::is_lowercase) {
                Kind::Type
            } else if word.len() > 1 && word.chars().all(|ch| ch.is_uppercase() || ch == '_' || ch.is_ascii_digit()) {
                Kind::Constant
            } else {
                Kind::Text
            };
            push(i..i + len, kind);
            prev_word = word;
            i += len;
            continue;
        }
        let len = rest.chars().next().map_or(1, char::len_utf8);
        let kind = if c.is_ascii_whitespace() { Kind::Text } else { Kind::Punct };
        if !c.is_ascii_whitespace() {
            prev_word = if rest.starts_with("</") { "</" } else { &rest[..len] };
        }
        push(i..i + len, kind);
        i += len;
    }
    (out, State::Normal)
}

/// The name of the setting that a line starts with, in a language with `mark` after those.
fn key_at(text: &str, mark: &str) -> Option<Range<usize>> {
    let mut start = text.len() - text.trim_start().len();
    // Past the dashes of a list.
    while let Some(rest) = text[start..].strip_prefix("- ") {
        start = text.len() - rest.trim_start().len();
    }
    let rest = &text[start..];
    // A `:` only ends a name with space or nothing after it, so a web address isn't one.
    let ends = |(at, _): &(usize, &str)| mark != ":" || rest[at + 1..].chars().next().is_none_or(char::is_whitespace);
    let (end, _) = rest.match_indices(mark).find(ends)?;
    let name = rest[..end].trim_end();
    let plain = !name.is_empty() && !name.starts_with(['[', '{', '&', '*', '|', '>']) && !name.contains(['"', '\'', '#']);
    plain.then(|| start..start + name.len())
}

/// End (exclusive) of a string closed by `close`, skipping backslash escapes.
fn find_close(text: &str, from: usize, close: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i] == b'\\' {
            // Skip the backslash and the whole character it escapes.
            i += 1 + text[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if text[i..].starts_with(close) {
            return Some(i + close.len());
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_states<'a>(lang: Lang, lines: impl Iterator<Item = &'a str>) -> Vec<State> {
        let mut state = State::Normal;
        let mut next = |text| {
            let next = line(lang, text, state).1;
            std::mem::replace(&mut state, next)
        };
        lines.map(&mut next).collect()
    }

    fn kinds(lang: Lang, text: &str) -> Vec<(&str, Kind)> {
        line(lang, text, State::Normal)
            .0
            .into_iter()
            .filter(|(_, k)| *k != Kind::Text)
            .map(|(r, k)| (&text[r], k))
            .collect()
    }

    #[test]
    fn typescript() {
        let got = kinds(Lang::TypeScript, r#"import { db } from "./db"; // hi"#);
        assert!(got.contains(&("import", Kind::Keyword)));
        assert!(got.contains(&("\"./db\"", Kind::String)));
        assert!(got.contains(&("// hi", Kind::Comment)));
        assert!(kinds(Lang::TypeScript, "await pushOrder(order)").contains(&("pushOrder", Kind::Function)));
        assert!(kinds(Lang::TypeScript, "let x: Promise<Sync> = 8_000").contains(&("8_000", Kind::Number)));
    }

    #[test]
    fn multi_line_states() {
        let states = line_states(Lang::TypeScript, ["a /* start", "middle", "end */ b"].into_iter());
        assert_eq!(states, [State::Normal, State::BlockComment, State::BlockComment]);
        let py = line_states(Lang::Python, ["x = '''doc", "more", "'''", "y"].into_iter());
        assert_eq!(py[3], State::Normal);
        assert_eq!(py[1], State::LongString(Quote::TripleSingle));
    }

    #[test]
    fn every_language_covers_lines_with_any_characters() {
        let langs = [
            Lang::TypeScript,
            Lang::Tsx,
            Lang::JavaScript,
            Lang::Python,
            Lang::Rust,
            Lang::Toml,
            Lang::Json,
            Lang::Markdown,
            Lang::Html,
            Lang::Css,
            Lang::Plain,
        ];
        let samples = [
            "a › b · c",
            "✓ 😀 é_1 “x” ‘y’ —",
            "<p>fieldnotes › <b>orders.ts</b></p>",
            "x = '€' # ±",
            "'\u{301}",
        ];
        for lang in langs {
            for text in samples {
                let (runs, _) = line(lang, text, State::Normal);
                let mut at = 0;
                for (range, _) in runs {
                    assert_eq!(range.start, at, "{lang:?} left a gap in {text:?}");
                    at = range.end;
                }
                assert_eq!(at, text.len(), "{lang:?} stopped early in {text:?}");
            }
        }
    }

    /// A language of settings, as a pack for YAML has it.
    fn settings() -> Lang {
        crate::packs::add(PackLang {
            name: "Settings",
            extensions: vec!["settings-test", "ts"],
            line_comment: Some("#"),
            keys: Some(":"),
            constants: vec!["true"],
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn a_pack_language_colours_names_comments_and_constants() {
        let lang = settings();
        assert_eq!(
            kinds(lang, "  - runs-on: true # why"),
            [
                ("-", Kind::Punct),
                ("runs-on", Kind::Keyword),
                (":", Kind::Punct),
                ("true", Kind::Constant),
                ("# why", Kind::Comment)
            ]
        );
        assert_eq!(kinds(lang, "url: http://x.dev/#part")[0], ("url", Kind::Keyword));
        assert!(
            !kinds(lang, "url: http://x.dev/#part").iter().any(|(_, k)| *k == Kind::Comment),
            "no space before the #"
        );
        assert!(!kinds(lang, "name: Dex's list").iter().any(|(_, k)| *k == Kind::String), "an apostrophe");
        assert!(kinds(lang, "name: 'a list'").contains(&("'a list'", Kind::String)));
        assert!(kinds(lang, "http://x.dev").iter().all(|(_, k)| *k == Kind::Punct), "not a name");
        let (runs, _) = line(lang, "- é: x › y", State::Normal);
        assert_eq!(runs.iter().map(|r| r.0.len()).sum::<usize>(), "- é: x › y".len(), "no gaps");
    }

    #[test]
    fn a_pack_cannot_take_over_a_built_in_language() {
        let lang = settings();
        assert_eq!(Lang::from_path(Path::new("a.ts")), Lang::TypeScript);
        assert!(matches!(Lang::from_path(Path::new("a.SETTINGS-TEST")), Lang::Pack(_)));
        assert_eq!(lang.name(), "Settings");
        assert!(lang.colon_opens_block());
    }

    #[test]
    fn css() {
        let got = kinds(Lang::Css, ".a { --shell-bg: #2A2C30; color: rgba(1, 2, 3, .5); } /* x */");
        assert!(got.contains(&("--shell-bg", Kind::Keyword)));
        assert!(got.contains(&("#2A2C30", Kind::Number)));
        assert!(got.contains(&("color", Kind::Keyword)));
        assert!(got.contains(&("rgba", Kind::Function)));
        assert!(got.contains(&("/* x */", Kind::Comment)));
    }

    #[test]
    fn rust_lifetimes_are_not_strings() {
        let got = kinds(Lang::Rust, "fn f<'a>(x: &'a str) -> char { 'z' }");
        assert!(got.contains(&("'z'", Kind::String)));
        assert!(!got.iter().any(|(s, k)| *k == Kind::String && s.contains("a>")));
    }
}
