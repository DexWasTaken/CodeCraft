//! Caret movement over a [`Buffer`]: by character, word, line and page. Positions are character
//! indices; a caret never lands inside a line ending.

use std::ops::Range;

use crate::Buffer;

/// Line and column (both from 0) of `at`, with the column clamped to the line's text.
pub fn line_col(b: &Buffer, at: usize) -> (usize, usize) {
    let line = b.char_to_line(at);
    let col = at.saturating_sub(b.line_to_char(line)).min(b.line_len(line));
    (line, col)
}

/// The position of `line`, `col`, clamped to the text.
pub fn pos(b: &Buffer, line: usize, col: usize) -> usize {
    let line = line.min(b.len_lines().saturating_sub(1));
    b.line_to_char(line) + col.min(b.line_len(line))
}

pub fn left(b: &Buffer, at: usize) -> usize {
    let (line, col) = line_col(b, at);
    match (line, col) {
        (_, c) if c > 0 => pos(b, line, c - 1),
        (0, _) => at.min(pos(b, 0, 0)),
        (l, _) => pos(b, l - 1, usize::MAX),
    }
}

pub fn right(b: &Buffer, at: usize) -> usize {
    let (line, col) = line_col(b, at);
    if col < b.line_len(line) {
        pos(b, line, col + 1)
    } else if line + 1 < b.len_lines() {
        pos(b, line + 1, 0)
    } else {
        pos(b, line, col)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else if c.is_whitespace() {
        Class::Space
    } else {
        Class::Punct
    }
}

/// Past the end of the word (or run of punctuation) after the caret, skipping spaces first.
pub fn word_right(b: &Buffer, at: usize) -> usize {
    let (line, col) = line_col(b, at);
    let len = b.line_len(line);
    if col >= len {
        return right(b, at);
    }
    let text: Vec<char> = b.line(line).unwrap_or_default().chars().collect();
    let mut c = col;
    while c < len && class(text[c]) == Class::Space {
        c += 1;
    }
    if let Some(&first) = text.get(c) {
        let k = class(first);
        while c < len && class(text[c]) == k {
            c += 1;
        }
    }
    pos(b, line, c)
}

/// To the start of the word (or run of punctuation) before the caret, skipping spaces first.
pub fn word_left(b: &Buffer, at: usize) -> usize {
    let (line, col) = line_col(b, at);
    if col == 0 {
        return left(b, at);
    }
    let text: Vec<char> = b.line(line).unwrap_or_default().chars().collect();
    let mut c = col;
    while c > 0 && class(text[c - 1]) == Class::Space {
        c -= 1;
    }
    if c > 0 {
        let k = class(text[c - 1]);
        while c > 0 && class(text[c - 1]) == k {
            c -= 1;
        }
    }
    pos(b, line, c)
}

/// The word (or run of punctuation, or spaces) around `at`, for double-click.
pub fn word_at(b: &Buffer, at: usize) -> Range<usize> {
    let (line, col) = line_col(b, at);
    let text: Vec<char> = b.line(line).unwrap_or_default().chars().collect();
    if text.is_empty() {
        return at..at;
    }
    // Prefer the character after the caret, or the one before it at the end of the line.
    let probe = if col < text.len() { col } else { col - 1 };
    let k = class(text[probe]);
    let (mut s, mut e) = (probe, probe + 1);
    while s > 0 && class(text[s - 1]) == k {
        s -= 1;
    }
    while e < text.len() && class(text[e]) == k {
        e += 1;
    }
    pos(b, line, s)..pos(b, line, e)
}

/// Column of the first non-blank character in `line` (the line length when it is all blank).
pub fn first_non_blank(b: &Buffer, line: usize) -> usize {
    let text = b.line(line).unwrap_or_default();
    text.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

/// Smart Home: to the first non-blank character, or to column 0 when already there.
pub fn home(b: &Buffer, at: usize) -> usize {
    let (line, col) = line_col(b, at);
    let indent = first_non_blank(b, line);
    if col == indent { pos(b, line, 0) } else { pos(b, line, indent) }
}

pub fn end(b: &Buffer, at: usize) -> usize {
    let (line, _) = line_col(b, at);
    pos(b, line, usize::MAX)
}

/// Move `lines` up (negative) or down, keeping `column` where the line is long enough.
pub fn vertical(b: &Buffer, at: usize, lines: isize, column: usize) -> usize {
    let (line, _) = line_col(b, at);
    let last = b.len_lines().saturating_sub(1);
    let target = line.saturating_add_signed(lines).min(last);
    if lines < 0 && line == 0 {
        return pos(b, 0, 0);
    }
    if lines > 0 && line == last {
        return pos(b, last, usize::MAX);
    }
    pos(b, target, column)
}

/// The whole of lines `first..=last`, including the final line ending when there is one.
pub fn line_span(b: &Buffer, first: usize, last: usize) -> Range<usize> {
    b.line_to_char(first)..b.line_to_char(last + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_by_character_across_line_endings() {
        let b = Buffer::from_text("ab\r\ncd");
        assert_eq!(right(&b, 2), 4, "skips the whole CRLF");
        assert_eq!(left(&b, 4), 2);
        assert_eq!(left(&b, 0), 0);
        assert_eq!(right(&b, 6), 6);
        assert_eq!(line_col(&b, 3), (0, 2), "inside CRLF clamps to the line end");
    }

    #[test]
    fn moves_by_word() {
        let b = Buffer::from_text("let foo_bar = baz(1);");
        assert_eq!(word_right(&b, 0), 3);
        assert_eq!(word_right(&b, 3), 11);
        assert_eq!(word_right(&b, 11), 13);
        assert_eq!(word_left(&b, 11), 4);
        assert_eq!(word_left(&b, 4), 0);
        assert_eq!(word_at(&b, 6), 4..11);
    }

    #[test]
    fn smart_home_and_vertical_moves() {
        let b = Buffer::from_text("    x = 1\nab\nlonger line");
        assert_eq!(home(&b, 7), 4);
        assert_eq!(home(&b, 4), 0);
        assert_eq!(home(&b, 0), 4);
        // From column 8 on line 0, down to the short line clamps, then on keeps column 8.
        assert_eq!(line_col(&b, vertical(&b, 8, 1, 8)), (1, 2));
        assert_eq!(line_col(&b, vertical(&b, 8, 2, 8)), (2, 8));
        assert_eq!(vertical(&b, 3, -1, 3), 0, "up from the first line goes to its start");
    }
}
