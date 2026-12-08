//! The tests in a file, found by reading it. Nothing of it runs.

use ropey::Rope;
use tree_sitter::Node;

use crate::tree::slice;
use crate::{Lang, Parsed, Snapshot};

/// Code that is nested deeper than this isn't looked at.
const MAX_DEPTH: usize = 40;
/// The same for JavaScript, where a `describe` takes a few steps.
const MAX_STEPS: usize = 120;
/// Stands for any text in the name of a test that is only known when it runs, as with `test.each`.
pub const ANY: char = '\u{fffc}';
/// Files that use these have tests for something other than Vitest and Jest.
const OTHERS: [&str; 5] = ["node:test", "bun:test", "@playwright/", "cypress", "@cypress/"];

/// A test, or a class or `describe` with tests in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Test {
    /// Its name, after those of what is around it. With `ANY` in it for what isn't known yet.
    pub names: Vec<String>,
    /// The line of its name.
    pub line: usize,
}

/// Whether a test with these names is what `wanted` stands for, or is inside of that.
pub fn begins(names: &[String], wanted: &[String]) -> bool {
    names.len() >= wanted.len() && wanted.iter().zip(names).all(|(w, n)| fits(n, w))
}

fn fits(name: &str, wanted: &str) -> bool {
    let Some((first, rest)) = wanted.split_once(ANY) else { return name == wanted };
    let (middle, last) = rest.rsplit_once(ANY).unwrap_or(("", rest));
    let Some(mut left) = name.strip_prefix(first).and_then(|n| n.strip_suffix(last)) else {
        return false;
    };
    for part in middle.split(ANY) {
        let Some(at) = left.find(part) else { return false };
        left = &left[at + part.len()..];
    }
    true
}

/// The tests in a text, when reading it doesn't take long.
pub fn tests(lang: Lang, text: &Rope) -> Vec<Test> {
    Parsed::new(lang, text).map(|p| p.snapshot().tests(text)).unwrap_or_default()
}

impl Snapshot {
    /// The tests in here, for a file that is known to have some: for pytest, Vitest and Jest.
    pub fn tests(&self, text: &Rope) -> Vec<Test> {
        let mut all = Vec::new();
        let Some(root) = self.tree.as_ref().map(|t| t.root_node()) else { return all };
        match self.lang {
            Lang::Python => python(text, root, &mut Vec::new(), 0, &mut all),
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx if !for_others(text, root) => script(text, root, &mut Vec::new(), 0, &mut all),
            _ => {}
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

/// Whether a script has its tests from something we can't run.
fn for_others(text: &Rope, root: Node) -> bool {
    let mut cursor = root.walk();
    root.named_children(&mut cursor).any(|child| {
        let from = match child.kind() {
            "import_statement" => child.child_by_field_name("source").map(|s| slice(text, s)),
            "lexical_declaration" | "variable_declaration" => required(text, child),
            _ => None,
        };
        let from = from.unwrap_or_default();
        let from = from.trim_matches(['"', '\'']);
        OTHERS.iter().any(|o| if o.ends_with('/') { from.starts_with(o) } else { from == *o })
    })
}

/// What `const x = require("…")` gets.
fn required(text: &Rope, node: Node) -> Option<String> {
    let value = node.named_child(0)?.child_by_field_name("value").filter(|v| v.kind() == "call_expression")?;
    let is = value.child_by_field_name("function").is_some_and(|f| slice(text, f) == "require");
    let from = value.child_by_field_name("arguments").filter(|_| is)?.named_child(0)?;
    Some(slice(text, from))
}

/// Add the tests in `node`, also those in loops and callbacks.
fn script(text: &Rope, node: Node, around: &mut Vec<String>, depth: usize, all: &mut Vec<Test>) {
    if depth > MAX_STEPS {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        // What is in a function of its own belongs to whoever calls that.
        if matches!(child.kind(), "function_declaration" | "class_declaration" | "class") {
            continue;
        }
        let Some((group, name)) = call(text, child) else {
            script(text, child, around, depth + 1, all);
            continue;
        };
        around.push(name);
        all.push(Test {
            names: around.clone(),
            line: child.start_position().row,
        });
        if group {
            script(text, child, around, depth + 1, all);
        }
        around.pop();
    }
}

/// Whether a call makes a group or a test, and the name of that.
fn call(text: &Rope, node: Node) -> Option<(bool, String)> {
    if node.kind() != "call_expression" {
        return None;
    }
    let arguments = node.child_by_field_name("arguments").filter(|a| a.kind() == "arguments")?;
    let mut each = false;
    let mut at = node.child_by_field_name("function")?;
    // From `describe.skip.each([1, 2])` to `describe`.
    loop {
        match at.kind() {
            "identifier" => break,
            "member_expression" => {
                let word = slice(text, at.child_by_field_name("property")?);
                match word.as_str() {
                    "only" | "skip" | "concurrent" | "sequential" | "shuffle" | "fails" | "failing" => {}
                    _ => return None,
                }
                at = at.child_by_field_name("object")?;
            }
            "call_expression" => {
                let made = at.child_by_field_name("function").filter(|f| f.kind() == "member_expression")?;
                match slice(text, made.child_by_field_name("property")?).as_str() {
                    "each" | "for" => each = true,
                    "skipIf" | "runIf" => {}
                    _ => return None,
                }
                at = made.child_by_field_name("object")?;
            }
            _ => return None,
        }
    }
    let group = match slice(text, at).as_str() {
        "describe" | "fdescribe" | "xdescribe" | "suite" => true,
        "test" | "it" | "fit" | "xit" | "xtest" => false,
        _ => return None,
    };
    let mut cursor = arguments.walk();
    let mut given = arguments.named_children(&mut cursor).filter(|a| a.kind() != "comment");
    let name = title(text, given.next()?, each);
    // Without anything to run it is no test.
    given.next().map(|_| (group, name))
}

/// The name in the first argument of a test.
fn title(text: &Rope, node: Node, each: bool) -> String {
    let any = || ANY.to_string();
    match node.kind() {
        "string" | "template_string" => {}
        // A class goes by its name. Anything else can be a text.
        "identifier" => {
            let word = slice(text, node);
            let class = word.starts_with(char::is_uppercase) && word.contains(char::is_lowercase);
            return if class { word } else { any() };
        }
        _ => return any(),
    }
    let mut name = String::new();
    let mut at = node.start_byte() + 1;
    let end = node.end_byte().saturating_sub(1);
    let part = |from: usize, to: usize| text.get_byte_slice(from..to.max(from)).map(|s| s.to_string()).unwrap_or_default();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let with = match child.kind() {
            "template_substitution" => any(),
            "escape_sequence" => escaped(&slice(text, child)),
            _ => continue,
        };
        name.push_str(&part(at, child.start_byte()));
        name.push_str(&with);
        at = child.end_byte();
    }
    name.push_str(&part(at, end));
    if each { open(&name) } else { name }
}

fn escaped(text: &str) -> String {
    match text.trim_start_matches('\\') {
        "" => "\\".to_owned(),
        "n" => "\n".to_owned(),
        "t" => "\t".to_owned(),
        quote @ ("\"" | "'" | "`" | "$") => quote.to_owned(),
        _ => ANY.to_string(),
    }
}

/// With `ANY` for the values that `each` puts in a name: `%s` and `$name.first`.
fn open(name: &str) -> String {
    let mut open = String::new();
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '%' if chars.next_if(|n| n.is_ascii_alphabetic() || ['#', '$', '%'].contains(n)).is_some() => open.push(ANY),
            '$' if chars.peek().is_some_and(|n| n.is_alphanumeric() || ['_', '#'].contains(n)) => {
                while chars.next_if(|n| n.is_alphanumeric() || ['_', '#', '.', '$'].contains(n)).is_some() {}
                open.push(ANY);
            }
            c => open.push(c),
        }
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scripts(text: &str) -> Vec<(usize, String)> {
        let all = tests(Lang::TypeScript, &Rope::from_str(text));
        all.into_iter().map(|t| (t.line, t.names.join(" > ").replace(ANY, "*"))).collect()
    }

    #[test]
    fn script_tests_are_found_with_what_is_around_them() {
        let text = r#"import { it } from "vitest";
describe("Cart", () => {
  it('it\'s "new"', () => { test("inner", () => {}); });
  describe.skip(Cart, function () { test.only("a", async () => {}); });
});
test.each([[1, 2]])("adds %i to $b.c!", () => {});
it.each`a | b`("t $a", () => {});
for (const name of names) { test(name, () => {}); test(`x ${name} y`, () => {}); }
/x/.test("no"); test.todo("later"); it("later"); test.extend({}); test.skipIf(a)("b", () => {});
function shared() { it("not here", () => {}); }
"#;
        let is = [
            (1, "Cart"),
            (2, "Cart > it's \"new\""),
            (3, "Cart > Cart"),
            (3, "Cart > Cart > a"),
            (5, "adds * to *!"),
            (6, "t *"),
            (7, "*"),
            (7, "x * y"),
            (8, "b"),
        ];
        assert_eq!(scripts(text), is.map(|(line, name)| (line, name.to_owned())));
    }

    #[test]
    fn scripts_with_tests_for_something_else_are_left_out() {
        assert_eq!(scripts("import { test } from '@playwright/test';\ntest('a', () => {});"), []);
        assert_eq!(scripts("const test = require('node:test');\ntest('a', () => {});"), []);
    }

    #[test]
    fn names_can_have_parts_that_are_not_known_yet() {
        let fit = |name: &str, wanted: &str| fits(name, &wanted.replace('*', &ANY.to_string()));
        assert!(fit("adds 1 to 2!", "adds * to *!") && fit("x", "*") && fit("a-b-c", "a*b*c") && fit("é", "*é*"));
        assert!(!fit("adds 1 to 2", "adds * to *!") && !fit("aa", "aa*a") && !fit("x", "y") && !fit("ac", "a*b*c"));
        let names = |all: &[&str]| all.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert!(begins(&names(&["a", "b"]), &names(&["a"])) && !begins(&names(&["a"]), &names(&["a", "b"])));
    }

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
