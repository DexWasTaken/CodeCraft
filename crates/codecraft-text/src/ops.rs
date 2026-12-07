//! Editing commands on a buffer and its selection: typing with bracket pairs, Enter with
//! auto-indent, Backspace by indent stops, Tab and Shift+Tab, line comments, duplicating and
//! deleting lines, and the clipboard. Each command is one undo step (typing and deleting runs join).

use crate::cursor::{self, line_col, pos};
use crate::{Buffer, EditKind, Selection, TextError};

/// Per-file settings the commands need.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    /// One level of indentation: some spaces, or `"\t"`.
    pub indent: &'a str,
    /// Python: a line ending in `:` opens a block.
    pub colon_opens_block: bool,
    /// The line-comment token (`//`, `#`), if the language has one.
    pub line_comment: Option<&'a str>,
    /// What goes around a comment otherwise (`/*` and `*/`).
    pub block_comment: Option<(&'a str, &'a str)>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            indent: "    ",
            colon_opens_block: false,
            line_comment: None,
            block_comment: None,
        }
    }
}

type Result = std::result::Result<(), TextError>;

fn closer(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(open),
        _ => None,
    }
}

fn is_closer(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '"' | '\'' | '`')
}

/// Replace the selection with `text` and put the caret after it.
fn replace_selection(b: &mut Buffer, sel: &mut Selection, text: &str, kind: EditKind) -> Result {
    let range = sel.range();
    let after = Selection::caret(range.start + text.chars().count());
    b.replace(range, text, kind, *sel, after)?;
    *sel = after;
    Ok(())
}

/// Type `text` at the selection. Single characters get bracket and quote handling:
/// an opener inserts its pair (or wraps a selection), and typing a closer that is already
/// next to the caret steps over it.
pub fn type_text(b: &mut Buffer, sel: &mut Selection, text: &str) -> Result {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return replace_selection(b, sel, text, EditKind::Typing);
    };
    let next = b.char(sel.head);
    let prev = sel.head.checked_sub(1).and_then(|i| b.char(i));
    if sel.is_empty() && is_closer(c) && next == Some(c) {
        // Step over a closer the editor inserted.
        *sel = Selection::caret(sel.head + 1);
        return Ok(());
    }
    let Some(close) = closer(c) else {
        return replace_selection(b, sel, text, EditKind::Typing);
    };
    if !sel.is_empty() {
        // Wrap the selection and keep it selected inside the pair.
        let range = sel.range();
        let inner = b.slice(range.clone());
        let n = inner.chars().count();
        let after = Selection::new(range.start + 1, range.start + 1 + n);
        b.replace(range, &format!("{c}{inner}{close}"), EditKind::Other, *sel, after)?;
        *sel = after;
        return Ok(());
    }
    let next_free = next.is_none_or(|n| n.is_whitespace() || is_closer(n) || n == ',' || n == ';');
    let quote = c == close;
    let prev_word = prev.is_some_and(|p| p.is_alphanumeric() || p == '_' || p == c);
    if next_free && !(quote && prev_word) {
        let at = sel.head;
        let after = Selection::caret(at + 1);
        b.replace(at..at, &format!("{c}{close}"), EditKind::Typing, *sel, after)?;
        *sel = after;
        return Ok(());
    }
    replace_selection(b, sel, text, EditKind::Typing)
}

/// Enter: a new line keeping the current indentation, one level deeper after an opener.
/// Between a bracket pair the closer moves to its own line.
pub fn newline(b: &mut Buffer, sel: &mut Selection, o: &Options) -> Result {
    newline_at(b, sel, sel.range(), o)
}

/// Shift+Enter: a new line below, which leaves the current one whole.
pub fn newline_below(b: &mut Buffer, sel: &mut Selection, o: &Options) -> Result {
    let end = cursor::end(b, sel.head);
    newline_at(b, sel, end..end, o)
}

fn newline_at(b: &mut Buffer, sel: &mut Selection, range: std::ops::Range<usize>, o: &Options) -> Result {
    let (start, end) = (range.start, range.end);
    let (line, col) = line_col(b, start);
    let text = b.line(line).unwrap_or_default();
    let before: String = text.chars().take(col).collect();
    let indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let last = before.trim_end().chars().last();
    let opens = matches!(last, Some('{' | '[' | '(')) || (o.colon_opens_block && last == Some(':'));
    let next = b.char(end);
    let eol = b.line_ending();
    let deeper = if opens { format!("{indent}{}", o.indent) } else { indent.clone() };
    let pair = opens && last.and_then(closer) == next && next.is_some();
    let insert = if pair {
        format!("{eol}{deeper}{eol}{indent}")
    } else {
        format!("{eol}{deeper}")
    };
    let caret = start + eol.chars().count() + deeper.chars().count();
    let after = Selection::caret(caret);
    b.replace(range, &insert, EditKind::Other, *sel, after)?;
    *sel = after;
    Ok(())
}

/// Backspace: the selection, or the character before the caret. In leading spaces it goes back to
/// the previous indent stop, and between an empty bracket pair it removes both.
pub fn backspace(b: &mut Buffer, sel: &mut Selection, o: &Options, word: bool) -> Result {
    if !sel.is_empty() {
        return delete_range(b, sel, sel.range(), EditKind::Deleting);
    }
    let at = sel.head;
    if word {
        return delete_range(b, sel, cursor::word_left(b, at)..at, EditKind::Deleting);
    }
    let (line, col) = line_col(b, at);
    let prev = at.checked_sub(1).and_then(|i| b.char(i));
    let next = b.char(at);
    if col > 0 && prev.and_then(closer).is_some_and(|c| Some(c) == next) && prev != Some('\'') {
        return delete_range(b, sel, at - 1..at + 1, EditKind::Deleting);
    }
    let width = o.indent.chars().count();
    let text = b.line(line).unwrap_or_default();
    let leading = text.chars().take(col).all(|c| c == ' ');
    if col > 0 && leading && !o.indent.starts_with('\t') && width > 1 {
        let stop = (col - 1) / width * width;
        return delete_range(b, sel, pos(b, line, stop)..at, EditKind::Deleting);
    }
    delete_range(b, sel, cursor::left(b, at)..at, EditKind::Deleting)
}

/// Delete: the selection, or the character (or word) after the caret.
pub fn delete(b: &mut Buffer, sel: &mut Selection, word: bool) -> Result {
    if !sel.is_empty() {
        return delete_range(b, sel, sel.range(), EditKind::Deleting);
    }
    let at = sel.head;
    let end = if word { cursor::word_right(b, at) } else { cursor::right(b, at) };
    delete_range(b, sel, at..end, EditKind::Deleting)
}

fn delete_range(b: &mut Buffer, sel: &mut Selection, range: std::ops::Range<usize>, kind: EditKind) -> Result {
    let after = Selection::caret(range.start);
    b.replace(range, "", kind, *sel, after)?;
    *sel = after;
    Ok(())
}

/// The lines a selection covers. A selection ending at column 0 doesn't include that last line.
pub(crate) fn selected_lines(b: &Buffer, sel: Selection) -> (usize, usize) {
    let r = sel.range();
    let first = b.char_to_line(r.start);
    let (mut last, col) = line_col(b, r.end);
    if last > first && col == 0 {
        last -= 1;
    }
    (first, last)
}

/// Rewrite whole lines `first..=last` with `f` as one undo step and select the result.
fn rewrite_lines(b: &mut Buffer, sel: &mut Selection, first: usize, last: usize, f: impl Fn(&str) -> String) -> Result {
    let eol = b.line_ending();
    let lines: Vec<String> = (first..=last).map(|l| f(&b.line(l).unwrap_or_default())).collect();
    let start = b.line_to_char(first);
    let end = pos(b, last, usize::MAX);
    let text = lines.join(eol);
    let after = Selection::new(start, start + text.chars().count());
    b.replace(start..end, &text, EditKind::Other, *sel, after)?;
    *sel = after;
    Ok(())
}

/// Tab: indent to the next stop at the caret, or indent every selected line.
pub fn indent(b: &mut Buffer, sel: &mut Selection, o: &Options) -> Result {
    let (first, last) = selected_lines(b, *sel);
    if sel.is_empty() || first == last && !spans_line(b, *sel) {
        let insert = if o.indent.starts_with('\t') {
            "\t".to_owned()
        } else {
            let width = o.indent.chars().count().max(1);
            let (_, col) = line_col(b, sel.range().start);
            " ".repeat(width - col % width)
        };
        return replace_selection(b, sel, &insert, EditKind::Other);
    }
    rewrite_lines(b, sel, first, last, |line| {
        if line.trim().is_empty() {
            line.to_owned()
        } else {
            format!("{}{line}", o.indent)
        }
    })
}

fn spans_line(b: &Buffer, sel: Selection) -> bool {
    let r = sel.range();
    let (line, col) = line_col(b, r.start);
    col == 0 && r.end >= pos(b, line, usize::MAX) && !sel.is_empty()
}

/// Shift+Tab: remove one level of indentation from the caret's line or every selected line.
pub fn outdent(b: &mut Buffer, sel: &mut Selection, o: &Options) -> Result {
    let (first, last) = selected_lines(b, *sel);
    let width = o.indent.chars().count().max(1);
    let strip = |line: &str| -> String {
        if let Some(rest) = line.strip_prefix('\t') {
            return rest.to_owned();
        }
        let n = line.chars().take(width).take_while(|c| *c == ' ').count();
        line.chars().skip(n).collect()
    };
    if sel.is_empty() {
        let (line, col) = line_col(b, sel.head);
        let text = b.line(line).unwrap_or_default();
        let removed = text.chars().count() - strip(&text).chars().count();
        if removed == 0 {
            return Ok(());
        }
        let start = b.line_to_char(line);
        let after = Selection::caret(pos(b, line, col.saturating_sub(removed)).min(start + text.chars().count() - removed));
        b.replace(start..start + removed, "", EditKind::Other, *sel, after)?;
        *sel = after;
        return Ok(());
    }
    rewrite_lines(b, sel, first, last, strip)
}

/// Ctrl+/: comment or uncomment the selected lines (the caret's line when nothing is selected).
/// With no selection the caret then moves down a line, ready for the next.
pub fn toggle_comment(b: &mut Buffer, sel: &mut Selection, o: &Options) -> Result {
    let (token, close) = match (o.line_comment, o.block_comment) {
        (Some(token), _) => (token, ""),
        (None, Some(around)) => around,
        (None, None) => return Ok(()),
    };
    // A comment inside the line would end the one around it, so its end is written with a space.
    let hidden = close.char_indices().next_back().map_or(String::new(), |(i, c)| format!("{} {c}", &close[..i]));
    let (first, last) = selected_lines(b, *sel);
    let lines: Vec<String> = (first..=last).map(|l| b.line(l).unwrap_or_default()).collect();
    let filled: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
    if filled.is_empty() {
        return Ok(());
    }
    let commented = filled.iter().all(|l| l.trim_start().starts_with(token) && l.trim_end().ends_with(close));
    let min_indent = filled.iter().map(|l| l.chars().take_while(|c| c.is_whitespace()).count()).min().unwrap_or(0);
    let was_empty = sel.is_empty();
    let (caret_line, caret_col) = line_col(b, sel.head);
    rewrite_lines(b, sel, first, last, |line| {
        if line.trim().is_empty() {
            return line.to_owned();
        }
        if commented {
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            let rest = &line[indent.len()..];
            let rest = rest.strip_prefix(token).unwrap_or(rest);
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if close.is_empty() {
                return format!("{indent}{rest}");
            }
            let rest = rest.trim_end();
            let rest = rest.strip_suffix(close).unwrap_or(rest);
            format!("{indent}{}", rest.strip_suffix(' ').unwrap_or(rest).replace(&hidden, close))
        } else {
            let head: String = line.chars().take(min_indent).collect();
            let rest: String = line.chars().skip(min_indent).collect();
            if close.is_empty() {
                return format!("{head}{token} {rest}");
            }
            format!("{head}{token} {} {close}", rest.replace(close, &hidden))
        }
    })?;
    if was_empty {
        *sel = Selection::caret(pos(b, caret_line + 1, caret_col));
        b.seal();
    }
    Ok(())
}

/// Ctrl+D: duplicate the selection, or the caret's line when nothing is selected.
pub fn duplicate(b: &mut Buffer, sel: &mut Selection) -> Result {
    if !sel.is_empty() {
        let r = sel.range();
        let text = b.slice(r.clone());
        let n = text.chars().count();
        let after = Selection::new(r.end, r.end + n);
        b.replace(r.end..r.end, &text, EditKind::Other, *sel, after)?;
        *sel = after;
        return Ok(());
    }
    let (line, col) = line_col(b, sel.head);
    let text = b.line(line).unwrap_or_default();
    let end = pos(b, line, usize::MAX);
    let insert = format!("{}{text}", b.line_ending());
    let after = Selection::caret(end + b.line_ending().chars().count() + col);
    b.replace(end..end, &insert, EditKind::Other, *sel, after)?;
    *sel = after;
    Ok(())
}

/// Ctrl+Y: delete the selected lines (or the caret's line), keeping the caret's column.
pub fn delete_lines(b: &mut Buffer, sel: &mut Selection) -> Result {
    let (first, last) = selected_lines(b, *sel);
    let (_, col) = line_col(b, sel.head);
    let (span, caret) = if last + 1 < b.len_lines() {
        // Take the lines with their endings; the caret lands on the line that moves up.
        let span = cursor::line_span(b, first, last);
        let caret = span.start + col.min(b.line_len(last + 1));
        (span, caret)
    } else if first > 0 {
        // The last line has no ending of its own: take the one before it instead.
        (pos(b, first - 1, usize::MAX)..b.len_chars(), pos(b, first - 1, col))
    } else {
        (0..b.len_chars(), 0)
    };
    let after = Selection::caret(caret);
    b.replace(span, "", EditKind::Other, *sel, after)?;
    *sel = after;
    b.seal();
    Ok(())
}

/// What Copy puts on the clipboard: the selection, or the whole line (with its ending) when nothing
/// is selected. The flag says it was a whole line.
pub fn copy(b: &Buffer, sel: Selection) -> (String, bool) {
    if !sel.is_empty() {
        return (b.slice(sel.range()), false);
    }
    let (line, _) = line_col(b, sel.head);
    (format!("{}{}", b.line(line).unwrap_or_default(), b.line_ending()), true)
}

/// Cut: copy, then remove the selection or the whole line.
pub fn cut(b: &mut Buffer, sel: &mut Selection) -> std::result::Result<(String, bool), TextError> {
    let copied = copy(b, *sel);
    if copied.1 {
        delete_lines(b, sel)?;
    } else {
        delete_range(b, sel, sel.range(), EditKind::Other)?;
    }
    Ok(copied)
}

/// Paste `text` with the buffer's line endings. A whole copied line goes in above the caret's line.
pub fn paste(b: &mut Buffer, sel: &mut Selection, text: &str, whole_line: bool) -> Result {
    let eol = b.line_ending();
    let text = text.replace("\r\n", "\n");
    let text = if eol == "\n" { text } else { text.replace('\n', eol) };
    if whole_line && sel.is_empty() {
        let (line, col) = line_col(b, sel.head);
        let start = b.line_to_char(line);
        let n = text.chars().count();
        let after = Selection::caret(start + n + col);
        b.replace(start..start, &text, EditKind::Other, *sel, after)?;
        *sel = after;
        b.seal();
        return Ok(());
    }
    replace_selection(b, sel, &text, EditKind::Other)?;
    b.seal();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, at: usize, f: impl FnOnce(&mut Buffer, &mut Selection)) -> (String, usize) {
        let mut b = Buffer::from_text(text);
        let mut sel = Selection::caret(at);
        f(&mut b, &mut sel);
        (b.text(), sel.head)
    }

    #[test]
    fn brackets_pair_and_step_over() {
        let (t, at) = run("x", 1, |b, s| {
            type_text(b, s, "(").unwrap();
            type_text(b, s, "a").unwrap();
            type_text(b, s, ")").unwrap();
        });
        assert_eq!((t.as_str(), at), ("x(a)", 4));
        // No pair before a word character, and no quote pair right after a word.
        assert_eq!(run("ab", 0, |b, s| type_text(b, s, "(").unwrap()).0, "(ab");
        assert_eq!(run("it", 2, |b, s| type_text(b, s, "'").unwrap()).0, "it'");
    }

    #[test]
    fn a_line_below_leaves_the_current_one_whole() {
        let o = Options::default();
        let below = |text: &str, at| run(text, at, |b, s| newline_below(b, s, &o).unwrap());
        assert_eq!(
            below(
                "  one two
x",
                5
            ),
            (
                "  one two
  
x"
                .into(),
                12
            )
        );
        assert_eq!(
            below(
                "if (a) {
}",
                3
            ),
            (
                "if (a) {
    
}"
                .into(),
                13
            )
        );
        // Undo puts the caret back where it was.
        let mut b = Buffer::from_text("one");
        let mut s = Selection::caret(1);
        newline_below(&mut b, &mut s, &o).unwrap();
        assert_eq!((b.undo().map(|s| s.head), b.text()), (Some(1), "one".into()));
    }

    #[test]
    fn wrapping_a_selection() {
        let mut b = Buffer::from_text("a foo b");
        let mut s = Selection::new(2, 5);
        type_text(&mut b, &mut s, "\"").unwrap();
        assert_eq!(b.text(), "a \"foo\" b");
        assert_eq!(s, Selection::new(3, 6));
    }

    #[test]
    fn enter_keeps_and_deepens_indentation() {
        let o = Options::default();
        assert_eq!(run("    x", 5, |b, s| newline(b, s, &o).unwrap()), ("    x\n    ".into(), 10));
        assert_eq!(run("f() {}", 5, |b, s| newline(b, s, &o).unwrap()), ("f() {\n    \n}".into(), 10));
        let py = Options { colon_opens_block: true, ..o };
        assert_eq!(run("def f():", 8, |b, s| newline(b, s, &py).unwrap()).0, "def f():\n    ");
        assert_eq!(run("a\r\nb", 1, |b, s| newline(b, s, &o).unwrap()).0, "a\r\n\r\nb", "keeps CRLF");
    }

    #[test]
    fn backspace_by_indent_stops_and_pairs() {
        let o = Options::default();
        assert_eq!(run("        x", 8, |b, s| backspace(b, s, &o, false).unwrap()), ("    x".into(), 4));
        assert_eq!(run("()", 1, |b, s| backspace(b, s, &o, false).unwrap()).0, "");
        assert_eq!(run("a\r\nb", 3, |b, s| backspace(b, s, &o, false).unwrap()).0, "ab", "CRLF goes as one");
        assert_eq!(run("let foo", 7, |b, s| backspace(b, s, &o, true).unwrap()).0, "let ");
    }

    #[test]
    fn tab_and_shift_tab() {
        let o = Options {
            indent: "  ",
            ..Options::default()
        };
        assert_eq!(run("abc", 1, |b, s| indent(b, s, &o).unwrap()).0, "a bc");
        let mut b = Buffer::from_text("a\nb\n\nc");
        let mut s = Selection::new(0, 6);
        indent(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "  a\n  b\n\n  c");
        outdent(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "a\nb\n\nc");
        assert_eq!(run("    x", 5, |b, s| outdent(b, s, &o).unwrap()), ("  x".into(), 3));
    }

    #[test]
    fn line_comments_toggle() {
        let o = Options {
            line_comment: Some("//"),
            ..Options::default()
        };
        let mut b = Buffer::from_text("  a\n    b\nc");
        let mut s = Selection::new(0, 9);
        toggle_comment(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "  // a\n  //   b\nc");
        toggle_comment(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "  a\n    b\nc");
        let (t, at) = run("x\ny", 0, |b, s| toggle_comment(b, s, &o).unwrap());
        assert_eq!((t.as_str(), at), ("// x\ny", 5), "caret moves to the next line");
    }

    #[test]
    fn block_comments_toggle() {
        let o = Options {
            block_comment: Some(("/*", "*/")),
            ..Options::default()
        };
        let mut b = Buffer::from_text("a {\n  b /* x */\n}");
        let mut s = Selection::new(0, 10);
        toggle_comment(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "/* a { */\n/*   b /* x * / */\n}");
        toggle_comment(&mut b, &mut s, &o).unwrap();
        assert_eq!(b.text(), "a {\n  b /* x */\n}");
    }

    #[test]
    fn duplicate_delete_and_line_clipboard() {
        assert_eq!(run("ab\ncd", 1, |b, s| duplicate(b, s).unwrap()), ("ab\nab\ncd".into(), 4));
        assert_eq!(run("ab\ncd\nef", 4, |b, s| delete_lines(b, s).unwrap()), ("ab\nef".into(), 4));
        assert_eq!(run("ab\ncd", 4, |b, s| delete_lines(b, s).unwrap()), ("ab".into(), 1));
        let b = Buffer::from_text("ab\ncd");
        assert_eq!(copy(&b, Selection::caret(4)), ("cd\n".into(), true));
        assert_eq!(run("ab\ncd", 4, |b, s| paste(b, s, "xy\n", true).unwrap()), ("ab\nxy\ncd".into(), 7));
        assert_eq!(run("ab", 1, |b, s| paste(b, s, "1\r\n2", false).unwrap()).0, "a1\n2b");
    }

    #[test]
    fn one_undo_step_per_command() {
        let mut b = Buffer::from_text("x");
        let mut s = Selection::caret(1);
        for c in ["a", "b"] {
            type_text(&mut b, &mut s, c).unwrap();
        }
        newline(&mut b, &mut s, &Options::default()).unwrap();
        type_text(&mut b, &mut s, "c").unwrap();
        assert_eq!(b.undo(), Some(Selection::caret(4)));
        assert_eq!(b.undo(), Some(Selection::caret(3)));
        assert_eq!(b.text(), "xab");
        assert_eq!(b.undo(), Some(Selection::caret(1)));
        assert_eq!(b.text(), "x");
    }
}
