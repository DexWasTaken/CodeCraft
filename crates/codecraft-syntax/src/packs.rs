//! Languages that come from packs. The app sets them as it starts, and again when the packs are reloaded. The
//! line lexer colours them.

use std::path::Path;
use std::sync::{PoisonError, RwLock};

use crate::Lang;

/// What the editor knows about a language from a pack.
#[derive(Debug, Default)]
pub struct PackLang {
    pub name: &'static str,
    /// Endings of its files, in lower case and without the dot.
    pub extensions: Vec<&'static str>,
    /// Whole file names, in lower case.
    pub files: Vec<&'static str>,
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    /// What stands after the name of a setting, such as `:` or `=`.
    pub keys: Option<&'static str>,
    pub keywords: Vec<&'static str>,
    pub constants: Vec<&'static str>,
    /// A grammar, for colours and an outline that follow the structure of the code.
    pub grammar: Option<Grammar>,
}

/// A grammar as WebAssembly, with the queries that use it.
#[derive(Debug)]
pub struct Grammar {
    /// What the grammar is called inside the file, as in `tree_sitter_go`.
    pub name: &'static str,
    pub wasm: &'static [u8],
    /// Which parts get which colour, as a tree-sitter query. Empty for none.
    pub highlights: &'static str,
    /// The definitions of the outline, as a tree-sitter query. Empty for none.
    pub outline: &'static str,
}

static PACKS: RwLock<Vec<&'static PackLang>> = RwLock::new(Vec::new());

/// Replace the languages of the packs. Returns what each is known as, in the same order; `None` when there are
/// too many. The old ones stay in memory, as their names may still be shown somewhere.
pub fn set(langs: Vec<PackLang>) -> Vec<Option<Lang>> {
    let mut all = PACKS.write().unwrap_or_else(PoisonError::into_inner);
    all.clear();
    crate::grammars::forget_problems();
    langs.into_iter().map(|lang| push(&mut all, lang)).collect()
}

fn push(all: &mut Vec<&'static PackLang>, lang: PackLang) -> Option<Lang> {
    let n = u8::try_from(all.len()).ok()?;
    all.push(Box::leak(Box::new(lang)));
    Some(Lang::Pack(n))
}

/// Add one next to the others, for tests that run side by side.
#[cfg(test)]
pub(crate) fn add(lang: PackLang) -> Option<Lang> {
    push(&mut PACKS.write().unwrap_or_else(PoisonError::into_inner), lang)
}

pub(crate) fn get(n: u8) -> Option<&'static PackLang> {
    PACKS.read().unwrap_or_else(PoisonError::into_inner).get(usize::from(n)).copied()
}

/// The language a pack has for a file: by its whole name, then by its ending. The first one added wins.
pub(crate) fn find(path: &Path) -> Option<Lang> {
    let name = path.file_name()?.to_str()?.to_lowercase();
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let all = PACKS.read().unwrap_or_else(PoisonError::into_inner);
    let named = all.iter().position(|p| p.files.contains(&name.as_str()));
    let n = named.or_else(|| all.iter().position(|p| p.extensions.contains(&end.as_str())))?;
    u8::try_from(n).ok().map(Lang::Pack)
}
