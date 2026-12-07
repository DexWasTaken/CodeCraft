//! Finds the places in what a program says: files with a line, as in Python and Node errors and those of
//! TypeScript, and web addresses.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use codecraft_terminal::{Color, Line, Run};
use regex::{Captures, Regex};

/// What was looked up before is forgotten past this many.
const MAX_KNOWN: usize = 2000;
/// Anything longer isn't text for people.
const MAX_LINE: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    /// A file, with a line and column from 0.
    Place(PathBuf, usize, usize),
    Web(String),
}

/// A link, and the row and column of each of its characters.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub cells: Vec<(i32, usize)>,
    pub to: To,
}

/// Where files are written, with the surest first. Each has the parts `path`, `line` and maybe `col`.
static PLACES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // Python: File "C:\a b.py", line 3
        r#"File "(?P<path>[^"]+)", line (?P<line>\d+)"#,
        // Node: at run (C:\a b.js:3:5), and the same without a name
        r"\bat .*?\((?P<path>[^()]*(?:\([^()]*\)[^()]*)*):(?P<line>\d+):(?P<col>\d+)\)",
        r"^\s*at (?:async )?(?P<path>\S.*):(?P<line>\d+):(?P<col>\d+)$",
        // TypeScript: src/a b.ts(3,5): error, and src/a b.ts:3:5 - error
        r"^(?P<path>[^\s:][^:]*?)\((?P<line>\d+),(?P<col>\d+)\): ",
        r"^(?P<path>[^\s:][^:]*?):(?P<line>\d+):(?P<col>\d+) - ",
        // A whole path, with spaces or without
        r#"(?P<path>\b[A-Za-z]:[\\/][^:*?"<>|]+):(?P<line>\d+)(?::(?P<col>\d+))?"#,
        r"(?P<path>file:///[^\s:]+(?::[^\s:]+)?):(?P<line>\d+)(?::(?P<col>\d+))?",
        // Any other
        r#"(?P<path>[^\s:*?"'`<>|,=]*[^\s:*?"'`<>|,=()]\.\w+):(?P<line>\d+)(?::(?P<col>\d+))?"#,
        r#"(?P<path>[^\s:*?"'`<>|,=]*[^\s:*?"'`<>|,=()]\.\w+)\((?P<line>\d+),(?P<col>\d+)\)"#,
    ]
    .iter()
    .filter_map(|r| Regex::new(r).ok())
    .collect()
});

static WEB: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"\bhttps?://[^\s"'`<>|\\^{}│]+"#).ok());

#[derive(Default)]
pub struct Links {
    /// The files that paths are for, if there are any.
    known: HashMap<String, Option<PathBuf>>,
}

impl Links {
    /// The links in `lines`. Paths can start at any of `folders`.
    pub fn find(&mut self, lines: &[Line], folders: &[&Path]) -> Vec<Link> {
        let mut all = Vec::new();
        for line in lines.iter().filter(|l| l.text.len() <= MAX_LINE) {
            for (range, to) in self.in_text(&line.text, folders) {
                let count = |to: usize| line.text.get(..to).map_or(0, |t| t.chars().count());
                let cells = line.cells.get(count(range.start)..count(range.end)).unwrap_or_default().to_vec();
                all.push(Link { cells, to });
            }
        }
        all
    }

    fn in_text(&mut self, text: &str, folders: &[&Path]) -> Vec<(Range<usize>, To)> {
        let mut all: Vec<(Range<usize>, To)> = Vec::new();
        if !text.contains([':', '(', '"']) {
            return all;
        }
        for found in WEB.iter().flat_map(|w| w.find_iter(text)) {
            let url = trim_url(found.as_str());
            // Servers listen there, but no browser can go there.
            let to = url.replacen("://0.0.0.0", "://localhost", 1).replacen("://[::]", "://localhost", 1);
            all.push((found.start()..found.start() + url.len(), To::Web(to)));
        }
        for places in PLACES.iter() {
            for found in places.captures_iter(text) {
                if let Some((range, to)) = self.place(text, &found, folders)
                    && all.iter().all(|(r, _)| r.end <= range.start || range.end <= r.start)
                {
                    all.push((range, to));
                }
            }
        }
        all
    }

    fn place(&mut self, text: &str, found: &Captures, folders: &[&Path]) -> Option<(Range<usize>, To)> {
        let (path, line) = (found.name("path")?, found.name("line")?);
        let number = |text: &str| Some(text.parse::<usize>().ok()?.saturating_sub(1));
        let col = found.name("col");
        // One in brackets without the other.
        let skip = if path.as_str().starts_with('(') && !path.as_str().contains(')') {
            1
        } else {
            0
        };
        let file = self.file(&path.as_str()[skip..], folders)?;
        let mut range = path.start() + skip..col.map_or(line.end(), |c| c.end());
        // The other half of `(3,5)`.
        range.end += usize::from(text[..line.start()].ends_with('(') && text[range.end..].starts_with(')'));
        let to = To::Place(file, number(line.as_str())?, col.and_then(|c| number(c.as_str())).unwrap_or(0));
        Some((range, to))
    }

    fn file(&mut self, path: &str, folders: &[&Path]) -> Option<PathBuf> {
        if let Some(known) = self.known.get(path) {
            return known.clone();
        }
        if self.known.len() > MAX_KNOWN {
            self.known.clear();
        }
        let file = look(path, folders);
        self.known.insert(path.to_owned(), file.clone());
        file
    }

    /// Files may have come or gone.
    pub fn forget(&mut self) {
        self.known.clear();
    }
}

fn look(path: &str, folders: &[&Path]) -> Option<PathBuf> {
    let path = if path.starts_with("file:") {
        codecraft_lsp::from_uri(path)?
    } else {
        PathBuf::from(path)
    };
    // Only looking at one of these already signs in to another computer, and any program can print it.
    if path.to_string_lossy().replace('/', "\\").starts_with("\\\\") {
        return None;
    }
    let mut all = folders.iter().map(|f| crate::launch::tidy(&f.join(&path)));
    all.find(|f| f.is_file())
}

/// Without what belongs to the sentence around an address.
fn trim_url(url: &str) -> &str {
    let mut url = url;
    while let Some(last) = url.chars().last() {
        let open = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' => None,
            ')' => Some('('),
            ']' => Some('['),
            _ => break,
        };
        let count = |c: char| url.matches(c).count();
        if open.is_some_and(|open| count(open) >= count(last)) {
            break;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
    url
}

/// Show the links: in the link colour, with a line under them.
pub fn mark(runs: &mut Vec<Run>, links: &[Link]) {
    if links.is_empty() {
        return;
    }
    let linked: std::collections::HashSet<(i32, usize)> = links.iter().flat_map(|l| l.cells.iter().copied()).collect();
    let on = |run: &Run, i: usize| linked.contains(&(run.row as i32, run.column + i));
    for run in std::mem::take(runs) {
        if !run.text.is_ascii() || (0..run.width).all(|i| on(&run, i) == on(&run, 0)) {
            let link = on(&run, 0);
            runs.push(styled(run, link));
            continue;
        }
        let mut from = 0;
        for to in 1..=run.width {
            if to < run.width && on(&run, to) == on(&run, from) {
                continue;
            }
            let part = Run {
                column: run.column + from,
                width: to - from,
                text: run.text.get(from..to).unwrap_or_default().to_owned(),
                ..run.clone()
            };
            let link = on(&run, from);
            runs.push(styled(part, link));
            from = to;
        }
    }
}

fn styled(mut run: Run, link: bool) -> Run {
    if link {
        // Blue, which the theme makes the colour of links.
        run.style.text = Color::Index(4);
        run.style.dim = false;
        run.style.underline = true;
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_errors_are_links() {
        let root = std::env::temp_dir().join(format!("codecraft links {}", std::process::id()));
        let files = ["main.py", "src/a b.ts", "app/(shop)/page.tsx", "c.js"].map(|f| root.join(f).components().collect::<PathBuf>());
        for file in &files {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let [py, ts, tsx, js] = &files;
        let mut links = Links::default();
        let mut check = |text: &str, part: &str, file: &PathBuf, line: usize, col: usize| {
            let found = links.in_text(text, &[&root]);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert_eq!((&text[found[0].0.clone()], &found[0].1), (part, &To::Place(file.clone(), line, col)), "{text}");
        };
        let whole = |file: &PathBuf, end: &str| format!("{}{end}", file.display());
        check(
            &format!("  File \"{}\", line 12, in <module>", py.display()),
            &whole(py, "\", line 12"),
            py,
            11,
            0,
        );
        check(&format!("    at run ({}:3:5)", js.display()), &whole(js, ":3:5"), js, 2, 4);
        check(&format!("    at {}:3:5", js.display()), &whole(js, ":3:5"), js, 2, 4);
        check(&format!("{}:7", js.display()), &whole(js, ":7"), js, 6, 0);
        let uri = format!(
            "file:///{}",
            js.display().to_string().replace('\\', "/").trim_start_matches('/').replace(' ', "%20")
        );
        check(&format!("    at async {uri}:3:5"), &format!("{uri}:3:5"), js, 2, 4);
        check(&format!("{uri}:3"), &format!("{uri}:3"), js, 2, 0);
        check("src/a b.ts(3,5): error TS2322: Type", "src/a b.ts(3,5)", ts, 2, 4);
        check("src/a b.ts:3:5 - error TS2322: Type", "src/a b.ts:3:5", ts, 2, 4);
        check("main.py:4: AssertionError", "main.py:4", py, 3, 0);
        check("see (./c.js:9:1)", "./c.js:9:1", js, 8, 0);
        check("    at Page (app/(shop)/page.tsx:2:3)", "app/(shop)/page.tsx:2:3", tsx, 1, 2);
        for text in [
            "12:30:45 ready",
            "gone.py:3",
            "    at node:internal/main:3:5",
            r"\\server\share\c.js:3:1",
            "c.js",
        ] {
            assert_eq!(links.in_text(text, &[&root]), [], "{text}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn web_addresses_are_links_without_the_sentence_around_them() {
        let web = |text: &str| match Links::default().in_text(text, &[]).as_slice() {
            [(range, To::Web(url))] => (text[range.clone()].to_owned(), url.clone()),
            other => unreachable!("{other:?}"),
        };
        assert_eq!(web("  Local: http://localhost:5173/").1, "http://localhost:5173/");
        assert_eq!(web("(see https://x.dev/a_(b)).").1, "https://x.dev/a_(b)");
        let (shown, to) = web("on http://0.0.0.0:8000, stop with Ctrl+C");
        assert_eq!((shown.as_str(), to.as_str()), ("http://0.0.0.0:8000", "http://localhost:8000"));
    }
}
