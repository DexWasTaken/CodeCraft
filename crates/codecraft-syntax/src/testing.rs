//! The tests in a file, found by reading it. Nothing of it runs.

use ropey::Rope;
use tree_sitter::Node;

use crate::tree::slice;
use crate::{Lang, Parsed, Snapshot};

/// Code that is nested deeper than this isn't looked at.
const MAX_DEPTH: usize = 40;

/// A test, or a class with tests in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Test {
    /// Its name, after those of the classes around it.
    pub names: Vec<String>,
    /// The line of its name.
    pub line: usize,
}

/// The tests in a text, when reading it doesn't take long.
pub fn tests(lang: Lang, text: &Rope) -> Vec<Test> {
    Parsed::new(lang, text).map(|p| p.snapshot().tests(text)).unwrap_or_default()
}

impl Snapshot {
    /// The tests in here, for a file that is known to have some. Only pytest for now.
    pub fn tests(&self, text: &Rope) -> Vec<Test> {
        let mut all = Vec::new();
        if let Some(tree) = self.tree.as_ref().filter(|_| self.lang == Lang::Python) {
            python(text, tree.root_node(), &mut Vec::new(), 0, &mut all);
        }
        all
    }
}

/// Add the tests right in `node`, which is a file, a class or a block such as `if`.
fn python(text: &Rope, node: Node, around: &mut Vec<String>, depth: usize, all: &mut Vec<Test>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let inner = match child.kind() {
            "decorated_definition" if is_fixture(text, child) => None,
            "decorated_definition" => child.child_by_field_name("definition"),
            _ => Some(child),
        };
        let Some(inner) = inner else { continue };
        let name = inner.child_by_field_name("name");
        match (inner.kind(), name) {
            ("function_definition", Some(name)) => {
                let word = slice(text, name);
                if word.starts_with("test") {
                    all.push(test(around, word, name));
                }
            }
            ("class_definition", Some(name)) => class(text, inner, name, around, depth, all),
            ("if_statement" | "elif_clause" | "else_clause" | "try_statement" | "except_clause" | "finally_clause" | "with_statement" | "block", _) => {
                python(text, inner, around, depth + 1, all)
            }
            _ => {}
        }
    }
}

fn class(text: &Rope, node: Node, name: Node, around: &mut Vec<String>, depth: usize, all: &mut Vec<Test>) {
    let word = slice(text, name);
    let bases = node.child_by_field_name("superclasses").map(|b| slice(text, b)).unwrap_or_default();
    let inherits = bases.contains("Test");
    // Other names only count for unittest, which goes by the class it is based on.
    if !word.starts_with("Test") && !inherits {
        return;
    }
    let at = all.len();
    all.push(test(around, word.clone(), name));
    around.push(word);
    if let Some(body) = node.child_by_field_name("body") {
        python(text, body, around, depth + 1, all);
    }
    around.pop();
    // Just a class that is called like this, unless its tests are in the one it is based on.
    if all.len() == at + 1 && !inherits {
        all.pop();
    }
}

fn test(around: &[String], word: String, name: Node) -> Test {
    Test {
        names: around.iter().cloned().chain([word]).collect(),
        line: name.start_position().row,
    }
}

fn is_fixture(text: &Rope, node: Node) -> bool {
    let mut cursor = node.walk();
    let mut decorators = node.named_children(&mut cursor).filter(|c| c.kind() == "decorator");
    decorators.any(|d| {
        let text = slice(text, d);
        let name = text.trim_start_matches('@').split('(').next().unwrap_or_default().trim();
        name.rsplit('.').next() == Some("fixture")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(usize, String)> {
        let all = tests(Lang::Python, &Rope::from_str(text));
        all.into_iter().map(|t| (t.line, t.names.join("::"))).collect()
    }

    #[test]
    fn python_tests_are_found_with_the_classes_around_them() {
        let text = "import pytest\n\ndef helper(): pass\n\n@pytest.mark.parametrize('a', [1])\nasync def test_one(a):\n    def test_inner(): pass\n\nclass TestCart:\n    def test_add(self): pass\n    def total(self): pass\n    class TestDeep:\n        def test_it(self): pass\n\nif True:\n    def test_two(): pass\n";
        let is = [
            (5, "test_one"),
            (8, "TestCart"),
            (9, "TestCart::test_add"),
            (11, "TestCart::TestDeep"),
            (12, "TestCart::TestDeep::test_it"),
            (15, "test_two"),
        ];
        assert_eq!(found(text), is.map(|(line, name)| (line, name.to_owned())));
    }

    #[test]
    fn classes_without_tests_and_fixtures_are_left_out() {
        assert_eq!(
            found("class TestData:\n    x = 1\n\n@pytest.fixture()\ndef test_db(): pass\n\nclass Cart:\n    def test_x(self): pass\n"),
            []
        );
        let unit = found("class CartCase(unittest.TestCase):\n    def test_x(self): pass\n\nclass TestMore(BaseTests): pass\n");
        let is = [(0, "CartCase"), (1, "CartCase::test_x"), (3, "TestMore")];
        assert_eq!(unit, is.map(|(line, name)| (line, name.to_owned())));
    }
}
