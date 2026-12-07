//! Changes to code that a server works out: quick fixes, formatting and new names.

use std::path::PathBuf;

use serde_json::Value;

use crate::items::{Span, span};
use crate::{from_uri, text_of};

/// What to put where in a file.
pub type TextEdits = Vec<(Span, String)>;

/// Changes to one or more files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edits {
    pub files: Vec<(PathBuf, TextEdits)>,
    /// There is more to it than changed text, such as a new file, so this alone would be half the work.
    pub partial: bool,
}

/// Something a server can do to the code at a place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    /// What the server calls this kind, such as `quickfix` or `refactor.rewrite`.
    pub kind: String,
    /// The server would pick this one.
    pub preferred: bool,
    /// `None` until the server is asked for them.
    pub edits: Option<Edits>,
    /// What the server has to run for it, and with what.
    pub command: Option<(String, Value)>,
    /// To ask the server for the rest of it.
    pub raw: Value,
}

pub(crate) fn text_edits(value: &Value) -> TextEdits {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(|e| Some((span(&e["range"])?, text_of(&e["newText"])))).collect()
}

/// Read changes to files, in either of the ways to write them.
pub(crate) fn edits(value: &Value) -> Edits {
    let mut found = Edits::default();
    let mut add = |uri: &str, edits: &Value| match from_uri(uri) {
        Some(path) => match found.files.iter_mut().find(|f| f.0 == path) {
            Some(file) => file.1.extend(text_edits(edits)),
            None => found.files.push((path, text_edits(edits))),
        },
        None => found.partial = true,
    };
    let mut others = false;
    if let Some(changes) = value["documentChanges"].as_array() {
        for change in changes {
            match change["textDocument"]["uri"].as_str() {
                Some(uri) => add(uri, &change["edits"]),
                None => others = true,
            }
        }
    } else if let Some(changes) = value["changes"].as_object() {
        changes.iter().for_each(|(uri, edits)| add(uri, edits));
    }
    found.partial |= others;
    found.files.retain(|f| !f.1.is_empty());
    found
}

/// Read a fix, or a bare command, which older servers send in its place.
pub(crate) fn fix(raw: Value) -> Option<Fix> {
    if raw["disabled"].is_object() {
        return None;
    }
    let bare = raw["command"].is_string();
    let command = if bare { &raw } else { &raw["command"] };
    let command = command["command"].as_str().map(|name| (name.to_owned(), command["arguments"].clone()));
    Some(Fix {
        title: text_of(&raw["title"]).trim().to_owned(),
        kind: text_of(&raw["kind"]),
        preferred: raw["isPreferred"] == true,
        edits: raw["edit"].is_object().then(|| edits(&raw["edit"])),
        command,
        raw,
    })
    .filter(|f| !f.title.is_empty())
}

/// Where the name to change is. `Ok(None)` leaves finding it to us.
pub(crate) fn renamed(result: &Value) -> Result<Option<Span>, String> {
    let place = span(result).or_else(|| span(&result["range"]));
    if place.is_some() || result["defaultBehavior"] == true {
        return Ok(place);
    }
    Err(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const URI: &str = if cfg!(windows) { "file:///c%3A/a.ts" } else { "file:///a.ts" };

    fn edit(line: u32, text: &str) -> Value {
        json!({ "range": { "start": { "line": line, "character": 1 }, "end": { "line": line, "character": 2 } }, "newText": text })
    }

    #[test]
    fn reads_both_ways_to_write_changes() {
        let one = edits(&json!({ "changes": { URI: [edit(1, "b")] } }));
        let two = edits(&json!({ "documentChanges": [
            { "textDocument": { "uri": URI, "version": null }, "edits": [edit(1, "b")] },
            { "textDocument": { "uri": URI }, "edits": [edit(2, "c")] },
        ] }));
        assert_eq!((one.files.len(), &one.files[0].1), (1, &vec![(((1, 1), (1, 2)), "b".to_owned())]));
        assert_eq!((two.files.len(), two.files[0].1.len(), two.partial), (1, 2, false));
    }

    #[test]
    fn changes_we_cannot_make_are_noticed() {
        let new = json!({ "documentChanges": [{ "kind": "create", "uri": URI }, { "textDocument": { "uri": URI }, "edits": [edit(0, "x")] }] });
        assert!(edits(&new).partial);
        assert!(edits(&json!({ "changes": { "untitled:1": [edit(0, "x")] } })).partial);
    }

    #[test]
    fn fixes_that_cannot_be_used_are_left_out() {
        assert_eq!(fix(json!({ "title": "a", "disabled": { "reason": "no" } })), None);
        let bare = fix(json!({ "title": "a", "command": "do.it", "arguments": [1] })).unwrap();
        assert_eq!((bare.edits, bare.command), (None, Some(("do.it".into(), json!([1])))));
        let full = fix(json!({ "title": "b", "kind": "quickfix", "isPreferred": true, "edit": {}, "command": { "title": "", "command": "x" } })).unwrap();
        assert_eq!((full.preferred, full.edits), (true, Some(Edits::default())));
        assert_eq!(full.command, Some(("x".into(), Value::Null)));
    }

    #[test]
    fn says_what_can_be_renamed() {
        let range = json!({ "start": { "line": 0, "character": 1 }, "end": { "line": 0, "character": 4 } });
        assert_eq!(renamed(&range), Ok(Some(((0, 1), (0, 4)))));
        assert_eq!(renamed(&json!({ "range": range, "placeholder": "abc" })), Ok(Some(((0, 1), (0, 4)))));
        assert_eq!(renamed(&json!({ "defaultBehavior": true })), Ok(None));
        assert!(renamed(&Value::Null).is_err());
    }
}
