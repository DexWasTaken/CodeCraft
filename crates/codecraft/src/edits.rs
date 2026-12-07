//! Changes worked out by a language server, as text: putting them into a file's text, and finding the
//! small differences between two texts.

use std::ops::Range;
use std::time::Duration;

use codecraft_lsp::Span;
use codecraft_text::Rope;
use similar::{Algorithm, DiffOp, TextDiff};

/// After this long, differences may be found larger than they are.
const DIFF_TIME: Duration = Duration::from_millis(150);

/// Where a language server's position is: a line, and a column in UTF-16 units. Never inside a line break.
pub fn place(rope: &Rope, (line, col): (u32, u32)) -> usize {
    let line = line as usize;
    let Some(text) = rope.get_line(line) else { return rope.len_chars() };
    let mut left = col as usize;
    let end = text.len_chars()
        - text
            .chars_at(text.len_chars())
            .reversed()
            .take(2)
            .take_while(|c| matches!(c, '\n' | '\r'))
            .count();
    let chars = text.chars().take(end).take_while(|c| {
        let fits = left >= c.len_utf16();
        left = left.saturating_sub(c.len_utf16());
        fits
    });
    rope.line_to_char(line) + chars.count()
}

/// The text with `edits` in it, whose lines end with `ending`. `None` when they get in each other's way.
pub fn applied(rope: &Rope, edits: &[(Span, String)], ending: &str) -> Option<String> {
    let mut places: Vec<(Range<usize>, &str)> = Vec::new();
    for (span, text) in edits {
        let start = place(rope, span.0);
        places.push((start..place(rope, span.1).max(start), text));
    }
    // Several at one place stay in order.
    places.sort_by_key(|p| (p.0.start, p.0.end));
    let mut out = String::with_capacity(rope.len_bytes());
    let mut at = 0;
    for (range, text) in places {
        if range.start < at {
            return None;
        }
        rope.slice(at..range.start).chunks().for_each(|c| out.push_str(c));
        out.push_str(&text.replace("\r\n", "\n").replace('\n', ending));
        at = range.end;
    }
    rope.slice(at..).chunks().for_each(|c| out.push_str(c));
    Some(out)
}

/// What to replace in `old` (in characters), and with what, to get `new`.
pub fn differences(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    let diff = TextDiff::configure().algorithm(Algorithm::Myers).timeout(DIFF_TIME).diff_lines(old, new);
    let (before, after) = (diff.old_slices(), diff.new_slices());
    let mut found = Vec::new();
    let (mut line, mut at) = (0, 0);
    let mut goto = |to: usize| {
        at += before[line..to].iter().map(|l| l.chars().count()).sum::<usize>();
        line = to;
        at
    };
    for op in diff.ops().iter().filter(|op| !matches!(op, DiffOp::Equal { .. })) {
        let start = goto(op.old_range().start);
        let (a, b) = (before[op.old_range()].concat(), after[op.new_range()].concat());
        // Only what is different within the lines.
        let head: usize = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        let (x, y) = (&a[head..], &b[head..]);
        let tail: usize = x
            .chars()
            .rev()
            .zip(y.chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let start = start + a[..head].chars().count();
        let gone = x[..x.len() - tail].chars().count();
        found.push((start..start + gone, y[..y.len() - tail].to_owned()));
    }
    found
}

/// Where a caret at `at` goes when `changes` (in order) are made to `old`. In changed text it stays after
/// the same characters, not counting blanks.
pub fn moved(old: &Rope, changes: &[(Range<usize>, String)], at: usize) -> usize {
    let mut shift = 0isize;
    for (range, text) in changes {
        if at <= range.start {
            break;
        }
        if at < range.end {
            let before = old.slice(range.start..at).chars().filter(|c| !c.is_whitespace()).count();
            let mut seen = 0;
            let within = text.chars().take_while(|c| {
                let more = seen < before;
                seen += usize::from(!c.is_whitespace());
                more
            });
            return (range.start + within.count()).saturating_add_signed(shift);
        }
        shift += text.chars().count() as isize - range.len() as isize;
    }
    at.saturating_add_signed(shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_go_in_by_utf16_place_and_keep_the_line_endings() {
        let rope = Rope::from_str("😀a = 1\r\nb\r\n");
        let edit = |from, to, text: &str| ((from, to), text.to_owned());
        let edits = [
            edit((0, 2), (0, 3), "x"),
            edit((1, 0), (1, 0), "1\n"),
            edit((1, 0), (1, 0), "2\n"),
            edit((1, 99), (1, 99), ";"),
        ];
        assert_eq!(applied(&rope, &edits, "\r\n").unwrap(), "😀x = 1\r\n1\r\n2\r\nb;\r\n");
        let across = [edit((0, 0), (0, 5), ""), edit((0, 4), (0, 6), "")];
        assert_eq!(applied(&rope, &across, "\r\n"), None);
        assert_eq!(applied(&rope, &[edit((0, 0), (9, 0), "c")], "\n").unwrap(), "c");
    }

    #[test]
    fn differences_are_small_and_lead_to_the_new_text() {
        let texts = ["", "a\n", "a\nb\nc\n", "a\nB\nc\n", "é x\r\ny\r\n", "é  x\r\ny", "c\nb\n", "a\n\nb \nc"];
        for old in texts {
            for new in texts {
                let mut rope = Rope::from_str(old);
                for (range, text) in differences(old, new).into_iter().rev() {
                    rope.remove(range.clone());
                    rope.insert(range.start, &text);
                }
                assert_eq!(rope, new, "{old:?} to {new:?}");
            }
        }
        assert_eq!(differences("a\nlet b = 1\nc\n", "a\nlet bc = 1\nc\n"), [(7..7, "c".to_owned())]);
    }

    #[test]
    fn carets_stay_with_their_text() {
        let (old, new) = ("f( a,b )\nx\n", "f(a, b)\nx\n");
        let changes = differences(old, new);
        let moved = |at: usize| moved(&Rope::from_str(old), &changes, at);
        assert_eq!((moved(1), moved(6), moved(9)), (1, 6, 8), "before it, after b, and on the next line");
    }
}
