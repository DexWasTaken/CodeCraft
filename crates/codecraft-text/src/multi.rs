//! Several carets at once. A list of selections has the main one first; edits at all of them are one
//! undo step, and each edit moves the other selections along with their text.

use std::ops::Range;

use crate::ops::selected_lines;
use crate::{Buffer, Selection, TextEdit, TextError, cursor};

/// "Select all occurrences" stops at this many.
pub const MAX_CARETS: usize = 2_000;

impl TextEdit {
    /// Where a position ends up. Text inserted right at it goes before it when `after` is set.
    pub fn moved(&self, at: usize, after: bool) -> usize {
        if at < self.at || (at == self.at && !after) {
            at
        } else {
            at.saturating_sub(self.removed).max(self.at) + self.added
        }
    }

    pub fn moved_selection(&self, sel: Selection, after: bool) -> Selection {
        Selection::new(self.moved(sel.anchor, after), self.moved(sel.head, after))
    }
}

/// Run an editing command at every selection, from the top down, as one undo step. `f` also gets the
/// selection's place in that order. With `by_line`, lines shared by several selections are edited
/// once.
pub fn each(
    b: &mut Buffer,
    sels: &mut Vec<Selection>,
    by_line: bool,
    mut f: impl FnMut(&mut Buffer, &mut Selection, usize) -> Result<(), TextError>,
) -> Result<(), TextError> {
    let mut order: Vec<usize> = (0..sels.len()).collect();
    order.sort_by_key(|i| sels[*i].range().start);
    let mut skip = vec![false; order.len()];
    if by_line {
        let mut done = None;
        for (rank, i) in order.iter().enumerate() {
            let (first, last) = selected_lines(b, sels[*i]);
            skip[rank] = done.is_some_and(|d| first <= d);
            done = done.max(Some(last));
        }
    }
    b.begin(sels);
    let mut result = Ok(());
    for (rank, &i) in order.iter().enumerate() {
        if skip[rank] {
            continue;
        }
        let from = b.edits.len();
        result = f(b, &mut sels[i], rank);
        if result.is_err() {
            break;
        }
        for (other, &j) in order.iter().enumerate().filter(|o| o.0 != rank) {
            for edit in &b.edits[from..] {
                sels[j] = edit.moved_selection(sels[j], other > rank);
            }
        }
    }
    merge(sels);
    b.finish(sels);
    result
}

/// Join selections that overlap or touch at a caret. The main one stays first.
pub fn merge(sels: &mut Vec<Selection>) {
    if sels.len() < 2 {
        return;
    }
    let mut order: Vec<usize> = (0..sels.len()).collect();
    order.sort_by_key(|i| (sels[*i].range().start, sels[*i].range().end));
    let mut gone = vec![false; sels.len()];
    let mut last = order[0];
    for &i in &order[1..] {
        let (a, c) = (sels[last].range(), sels[i].range());
        let touch = c.start < a.end || (c.start == a.end && (a.is_empty() || c.is_empty()));
        if !touch {
            last = i;
            continue;
        }
        let (start, end) = (a.start, a.end.max(c.end));
        let (keep, drop) = (last.min(i), last.max(i));
        let backwards = sels[keep].head < sels[keep].anchor;
        sels[keep] = if backwards { Selection::new(end, start) } else { Selection::new(start, end) };
        gone[drop] = true;
        last = keep;
    }
    let mut gone = gone.into_iter();
    sels.retain(|_| !gone.next().unwrap_or(false));
}

/// The places `text` occurs in, at most `MAX_CARETS`, optionally as whole words.
pub fn occurrences(b: &Buffer, text: &str, word: bool) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let all = b.text();
    let len = text.chars().count();
    let (mut byte, mut char) = (0, 0);
    let found = all.match_indices(text).map(|(at, _)| {
        char += all[byte..at].chars().count();
        byte = at;
        char..char + len
    });
    found.filter(|r| !word || cursor::word_at(b, r.start) == *r).take(MAX_CARETS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;

    fn carets(at: &[usize]) -> Vec<Selection> {
        at.iter().map(|a| Selection::caret(*a)).collect()
    }

    #[test]
    fn typing_at_several_carets_is_one_step() {
        let mut b = Buffer::from_text("a\na\na");
        let mut s = carets(&[5, 1, 3]);
        for c in ["x", "y"] {
            each(&mut b, &mut s, false, |b, s, _| ops::type_text(b, s, c)).unwrap();
        }
        assert_eq!(b.text(), "axy\naxy\naxy");
        assert_eq!(s, carets(&[11, 3, 7]));
        assert_eq!(b.undo_all(), Some(carets(&[5, 1, 3])));
        assert_eq!(b.text(), "a\na\na");
        assert_eq!(b.redo_all(), Some(carets(&[11, 3, 7])));
        assert_eq!(b.text(), "axy\naxy\naxy");
    }

    #[test]
    fn neighbours_stay_apart_when_replaced() {
        let mut b = Buffer::from_text("aabb");
        let mut s = vec![Selection::new(0, 2), Selection::new(2, 4)];
        each(&mut b, &mut s, false, |b, s, _| ops::type_text(b, s, "x")).unwrap();
        assert_eq!((b.text().as_str(), s), ("xx", carets(&[1, 2])));
    }

    #[test]
    fn deleting_joins_carets_that_meet() {
        let mut b = Buffer::from_text("abc");
        let mut s = carets(&[1, 2]);
        each(&mut b, &mut s, false, |b, s, o| ops::backspace(b, s, &Default::default(), o > 9)).unwrap();
        assert_eq!((b.text().as_str(), s), ("c", carets(&[0])));
    }

    #[test]
    fn line_commands_run_once_per_line() {
        let mut b = Buffer::from_text("ab\ncd\n");
        let mut s = carets(&[0, 1, 4]);
        each(&mut b, &mut s, true, |b, s, _| ops::duplicate(b, s)).unwrap();
        assert_eq!(b.text(), "ab\nab\ncd\ncd\n");
    }

    #[test]
    fn merging_keeps_the_main_one_first() {
        let mut s = vec![Selection::new(8, 5), Selection::new(0, 6), Selection::caret(20)];
        merge(&mut s);
        assert_eq!(s, [Selection::new(8, 0), Selection::caret(20)]);
    }

    #[test]
    fn occurrences_by_character_and_word() {
        let b = Buffer::from_text("é foo foobar foo");
        assert_eq!(occurrences(&b, "foo", false).len(), 3);
        assert_eq!(occurrences(&b, "foo", true), [2..5, 13..16]);
    }
}
