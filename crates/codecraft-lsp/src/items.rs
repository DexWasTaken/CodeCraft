//! What a server suggests to complete a name with.

use serde_json::Value;

/// Lines, and columns in UTF-16 units, both from 0.
pub type Span = ((u32, u32), (u32, u32));

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemKind {
    #[default]
    Other,
    /// A word that is in the text somewhere.
    Text,
    Method,
    Function,
    Field,
    Variable,
    Constant,
    Class,
    Interface,
    Struct,
    Enum,
    Type,
    Module,
    Keyword,
    Snippet,
    Value,
    File,
    Folder,
}

impl ItemKind {
    fn from_lsp(kind: Option<u64>) -> ItemKind {
        match kind {
            Some(1) => ItemKind::Text,
            Some(2) => ItemKind::Method,
            Some(3 | 4) => ItemKind::Function,
            Some(5 | 10) => ItemKind::Field,
            Some(6) => ItemKind::Variable,
            Some(21) => ItemKind::Constant,
            Some(7) => ItemKind::Class,
            Some(8) => ItemKind::Interface,
            Some(22) => ItemKind::Struct,
            Some(13) => ItemKind::Enum,
            Some(25) => ItemKind::Type,
            Some(9) => ItemKind::Module,
            Some(14) => ItemKind::Keyword,
            Some(15) => ItemKind::Snippet,
            Some(11 | 12 | 16 | 20) => ItemKind::Value,
            Some(17) => ItemKind::File,
            Some(19) => ItemKind::Folder,
            _ => ItemKind::Other,
        }
    }

    pub fn is_callable(self) -> bool {
        matches!(self, ItemKind::Function | ItemKind::Method)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub label: String,
    /// Right after the label, such as its parameters.
    pub tail: String,
    /// The module or type it is from.
    pub from: String,
    /// Its type or signature.
    pub detail: String,
    pub docs: String,
    pub kind: ItemKind,
    /// What typed text is compared with, and how the server orders it.
    pub filter: String,
    pub sort: String,
    pub text: String,
    /// `text` has places in it for the caret to go to.
    pub snippet: bool,
    /// What it replaces: up to the caret, and with the rest of the word. `None` for the name at the caret.
    pub range: Option<(Span, Span)>,
    /// Changes elsewhere in the file, such as an import.
    pub extra: Vec<(Span, String)>,
    pub deprecated: bool,
    /// The server thinks it is this one.
    pub likely: bool,
    /// To ask the server for the rest of it.
    pub raw: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Items {
    pub list: Vec<Item>,
    /// More typed text can bring up others.
    pub incomplete: bool,
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn span(range: &Value) -> Option<Span> {
    let place = |at: &Value| Some((at["line"].as_u64()? as u32, at["character"].as_u64()? as u32));
    Some((place(&range["start"])?, place(&range["end"])?))
}

/// What an edit replaces, with one range or with two.
fn spans(range: &Value) -> Option<(Span, Span)> {
    span(range)
        .map(|s| (s, s))
        .or_else(|| Some((span(&range["insert"])?, span(&range["replace"])?)))
}

/// Read the answer to a completion request.
pub(crate) fn items(answer: Value) -> Items {
    let (list, incomplete, defaults) = match answer {
        Value::Array(list) => (list, false, Value::Null),
        Value::Object(mut all) => {
            let list = match all.remove("items") {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            let incomplete = all.get("isIncomplete").and_then(Value::as_bool).unwrap_or(false);
            (list, incomplete, all.remove("itemDefaults").unwrap_or_default())
        }
        _ => return Items::default(),
    };
    let with_defaults = |mut raw: Value| {
        for key in ["insertTextFormat", "data"] {
            if raw.get(key).is_none()
                && let (Some(raw), Some(value)) = (raw.as_object_mut(), defaults.get(key))
            {
                raw.insert(key.to_owned(), value.clone());
            }
        }
        raw
    };
    let range = spans(&defaults["editRange"]);
    let list = list.into_iter().map(with_defaults).map(|raw| item(raw, range));
    Items {
        list: list.filter(|i| !i.label.is_empty()).collect(),
        incomplete,
    }
}

pub(crate) fn item(raw: Value, range: Option<(Span, Span)>) -> Item {
    let label = text_of(&raw["label"]).trim().to_owned();
    let or_label = |key: &str| raw[key].as_str().unwrap_or(&label).to_owned();
    let edit = &raw["textEdit"];
    let (text, range) = match edit["newText"].as_str() {
        Some(text) => (text.to_owned(), spans(&edit["range"]).or_else(|| spans(edit))),
        None => (
            raw["textEditText"]
                .as_str()
                .filter(|_| range.is_some())
                .map_or_else(|| or_label("insertText"), str::to_owned),
            range,
        ),
    };
    let extra = raw["additionalTextEdits"].as_array().into_iter().flatten();
    let docs = &raw["documentation"];
    Item {
        tail: text_of(&raw["labelDetails"]["detail"]),
        from: text_of(&raw["labelDetails"]["description"]),
        detail: text_of(&raw["detail"]),
        docs: docs.as_str().or_else(|| docs["value"].as_str()).unwrap_or_default().trim().to_owned(),
        kind: ItemKind::from_lsp(raw["kind"].as_u64()),
        filter: or_label("filterText"),
        sort: or_label("sortText"),
        text,
        snippet: raw["insertTextFormat"] == 2,
        range,
        extra: extra.filter_map(|e| Some((span(&e["range"])?, text_of(&e["newText"])))).collect(),
        deprecated: raw["deprecated"] == true || raw["tags"].as_array().is_some_and(|t| t.contains(&Value::from(1))),
        likely: raw["preselect"] == true,
        label,
        raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn range(from: u32, to: u32) -> Value {
        json!({ "start": { "line": 2, "character": from }, "end": { "line": 2, "character": to } })
    }

    #[test]
    fn reads_both_kinds_of_answer() {
        assert_eq!(items(Value::Null), Items::default());
        let plain = items(json!([{ "label": "a", "kind": 3 }, { "nothing": 1 }]));
        assert_eq!((plain.list.len(), plain.incomplete), (1, false));
        let a = &plain.list[0];
        assert_eq!(
            (a.text.as_str(), a.filter.as_str(), a.sort.as_str(), a.kind),
            ("a", "a", "a", ItemKind::Function)
        );
        let list = items(json!({
            "isIncomplete": true,
            "itemDefaults": { "editRange": { "insert": range(1, 3), "replace": range(1, 5) }, "insertTextFormat": 2, "data": 7 },
            "items": [{ "label": "b", "textEditText": "b($1)" }, { "label": "c", "insertTextFormat": 1, "textEdit": { "range": range(0, 2), "newText": "d" } }]
        }));
        assert!(list.incomplete);
        let (b, c) = (&list.list[0], &list.list[1]);
        assert_eq!((b.text.as_str(), b.snippet, b.raw["data"].as_u64()), ("b($1)", true, Some(7)));
        assert_eq!(b.range, Some((((2, 1), (2, 3)), ((2, 1), (2, 5)))));
        assert_eq!((c.text.as_str(), c.snippet, c.range), ("d", false, Some((((2, 0), (2, 2)), ((2, 0), (2, 2))))));
    }

    #[test]
    fn reads_imports_and_documentation() {
        let one = item(
            json!({
                "label": "a", "tags": [1], "documentation": { "kind": "markdown", "value": "Does *a*.\n" },
                "additionalTextEdits": [{ "range": range(0, 0), "newText": "import a\n" }]
            }),
            None,
        );
        assert_eq!((one.docs.as_str(), one.deprecated), ("Does *a*.", true));
        assert_eq!(one.extra, [(((2, 0), (2, 0)), "import a\n".to_owned())]);
    }
}
