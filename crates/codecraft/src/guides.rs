//! Indent lines: which blocks each line of code is inside of, told by indentation.

use codecraft_text::Rope;

/// How far to look around what is on screen.
const FAR: usize = 5_000;

/// How far a line is indented, and whether it starts by closing a block.
#[derive(Clone, Copy, Debug)]
struct Indent {
    width: usize,
    closes: bool,
}

/// `None` for a blank line.
fn indent(chars: impl Iterator<Item = char>, tab: usize) -> Option<Indent> {
    let mut width = 0;
    let mut chars = chars.peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' => width += 1,
            '\t' => width += tab,
            c if c.is_whitespace() => return None,
            c => {
                let closes = matches!(c, '}' | ')' | ']') || (c == '<' && chars.peek() == Some(&'/'));
                return Some(Indent { width, closes });
            }
        }
    }
    None
}

/// The columns of the lines to draw on each of the `shown` lines, from left to right. Like the blocks
/// themselves they start where a block's first line starts. There is none at the left edge.
pub fn columns(rope: &Rope, shown: &[usize], tab: usize) -> Vec<Vec<usize>> {
    let read = |line: usize| rope.get_line(line).and_then(|l| indent(l.chars(), tab));
    let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
        return Vec::new();
    };
    // The lines above that the first one may be inside of, each further out than the one below it.
    let mut above: Vec<usize> = Vec::new();
    for line in rope.lines_at(*first).reversed().take(FAR) {
        if let Some(i) = indent(line.chars(), tab)
            && above.last().is_none_or(|a| i.width < *a)
        {
            above.push(i.width);
            if i.width == 0 {
                break;
            }
        }
    }
    let mut open = Vec::new();
    for width in above.into_iter().rev() {
        enter(&mut open, width);
    }
    let indents: Vec<Option<Indent>> = shown.iter().map(|line| read(*line)).collect();
    // What comes after each line, for the blank ones.
    let mut next = (last + 1..rope.len_lines().min(last + FAR)).find_map(read);
    let mut after = vec![None; indents.len()];
    for (after, indent) in after.iter_mut().zip(&indents).rev() {
        *after = next;
        next = indent.or(next);
    }
    let inside = |open: &[usize], width: usize| open.iter().copied().filter(|c| (1..width).contains(c)).collect();
    let mut out = Vec::new();
    for (indent, next) in indents.into_iter().zip(after) {
        let width = match (indent, next) {
            (Some(i), _) => enter(&mut open, i.width),
            // A block goes on until what closes it.
            (None, Some(next)) if next.closes => next.width.max(open.last().copied().unwrap_or(0)),
            (None, next) => next.map_or(0, |n| n.width),
        };
        out.push(inside(&open, width));
    }
    out
}

/// Go on to a line. Returns how far it is indented, where one extra space doesn't count: that is how
/// the stars of a comment line up.
fn enter(open: &mut Vec<usize>, width: usize) -> usize {
    while open.pop_if(|o| *o >= width).is_some() {}
    let same = open.pop_if(|o| *o + 1 == width);
    let width = same.unwrap_or(width);
    open.push(width);
    width
}

/// The line to show brighter, as the rows it covers and its column: that of the innermost block around `row`.
pub fn current(columns: &[Vec<usize>], row: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let column = *columns.get(row)?.last()?;
    let has = |c: &&Vec<usize>| c.contains(&column);
    let start = row - columns[..row].iter().rev().take_while(has).count();
    let end = row + columns[row..].iter().take_while(has).count();
    Some((start..end, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Vec<Vec<usize>> {
        let rope = Rope::from_str(text);
        columns(&rope, &(0..text.lines().count()).collect::<Vec<_>>(), 4)
    }

    const NONE: [usize; 0] = [];

    #[test]
    fn lines_start_under_a_block_and_stop_before_its_end() {
        let found = of("class A {\n  b() {\n    if (c) {\n      d\n    }\n\n  }\n}\n");
        assert_eq!(found, [&NONE[..], &[], &[2], &[2, 4], &[2], &[2], &[], &[]]);
    }

    #[test]
    fn blank_lines_belong_to_the_block_around_them() {
        let found = of("class A:\n    def b():\n\n        c\n\n        d\n\n    def e():\n        f\n\ng\n");
        assert_eq!(found, [&NONE[..], &[], &[4], &[4], &[4], &[4], &[], &[], &[4], &[], &[]]);
    }

    #[test]
    fn comment_stars_and_lined_up_arguments_get_none_of_their_own() {
        let found = of("a {\n    /**\n     * b\n     */\n    c(d,\n            e,\n            f)\n}\n");
        assert_eq!(found, [&NONE[..], &[], &[], &[], &[], &[4], &[4], &[]]);
    }

    #[test]
    fn what_is_above_the_screen_counts_and_tabs_are_wide() {
        let rope = Rope::from_str("a {\n\tb {\n\t\tc {\n\t\t\td\n\t\t\te\n");
        assert_eq!(columns(&rope, &[4], 4), [[4, 8]]);
    }

    #[test]
    fn the_block_around_the_caret_is_the_current_one() {
        let found = of("a\n  b\n    c\n      d\n    e\n  f\n    g\n");
        assert_eq!(current(&found, 3), Some((3..4, 4)));
        assert_eq!(current(&found, 4), Some((2..5, 2)));
        assert_eq!(current(&found, 5), None);
    }
}
