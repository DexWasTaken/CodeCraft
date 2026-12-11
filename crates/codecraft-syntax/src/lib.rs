//! Syntax for the editor: colours, foldable lines and the outline.
//! TypeScript, TSX, JavaScript, Python, Rust, HTML, CSS and JSON are parsed with tree-sitter ([`Parsed`]); other languages
//! use the line lexer ([`line`]) and fold by indentation ([`indent_folds`]). Packs add more of those ([`set_packs`]).

mod grammars;
mod lexer;
mod names;
mod packs;
mod testing;
mod tree;

pub use grammars::problems as grammar_problems;
pub use lexer::{Kind, Lang, Quote, State, line};
pub use names::{Facts, Import, NONE, Name, Role, bits, facts, style};
pub use packs::{Grammar, PackLang, set as set_packs};
pub use testing::{ANY, Test, begins, tests};
pub use tree::{Parsed, Snapshot, Structure, Symbol, SymbolKind};

use std::collections::BTreeMap;

/// Foldable regions: the line that stays visible → the last line hidden under it.
pub type Folds = BTreeMap<usize, usize>;

/// Fold regions by indentation: a line folds the deeper-indented lines after it.
pub fn indent_folds<'a>(lines: impl Iterator<Item = &'a str>) -> Folds {
    let mut folds = Folds::new();
    // Lines whose region is still open, with their indentation.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    let mut close = |open: &mut Vec<(usize, usize)>, indent: usize, last: usize| {
        while let Some((line, _)) = open.pop_if(|(_, i)| *i >= indent) {
            if last > line {
                folds.insert(line, last);
            }
        }
    };
    for (i, text) in lines.enumerate() {
        let trimmed = text.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let indent = text[..text.len() - trimmed.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        close(&mut open, indent, last);
        open.push((i, indent));
        last = i;
    }
    close(&mut open, 0, last);
    folds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_by_indentation_keeps_the_closing_line_and_skips_trailing_blanks() {
        let text = "fn a() {\n    if x {\n        y\n    }\n\n}\n\nb:\n\tc\n\n";
        assert_eq!(indent_folds(text.lines()), Folds::from([(0, 3), (1, 2), (7, 8)]));
        assert!(indent_folds("a\nb\n".lines()).is_empty());
    }
}
