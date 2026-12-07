//! What a server knows about a place in the code: documentation, the parameters of a call, and where a
//! name is defined or used.

use std::ops::Range;
use std::path::PathBuf;

use serde_json::Value;

use crate::items::{Span, span};
use crate::{from_uri, text_of};

/// A place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub span: Span,
}

/// One way to call a function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    pub label: String,
    /// Where each parameter is in the label, and what is known about it.
    pub params: Vec<(Range<usize>, String)>,
    /// The parameter the caret is at. There may be none for it.
    pub at: usize,
}

/// The ways to call a function, and which one fits best.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Calls {
    pub list: Vec<Call>,
    pub best: usize,
}

/// Text or Markdown, in any of the ways to write it.
fn markdown(value: &Value) -> String {
    match value {
        Value::Array(parts) => {
            let parts = parts.iter().map(markdown).filter(|p| !p.is_empty());
            parts.collect::<Vec<_>>().join("\n\n")
        }
        Value::Object(part) => match (part.get("language"), part.get("value")) {
            (Some(language), Some(code)) => format!("```{}\n{}\n```", text_of(language), text_of(code)),
            (_, Some(text)) => text_of(text),
            _ => String::new(),
        },
        text => text_of(text),
    }
}

/// Documentation as Markdown, or `None` when there is none.
pub fn hover(result: &Value) -> Option<String> {
    let text = markdown(&result["contents"]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

pub fn locations(result: &Value) -> Vec<Location> {
    let one = |at: &Value| {
        // A link names the place of the whole definition too, which starts with its comments.
        let (uri, range) = match at["targetUri"].as_str() {
            Some(uri) => (uri, &at["targetSelectionRange"]),
            None => (at["uri"].as_str()?, &at["range"]),
        };
        Some(Location {
            path: from_uri(uri)?,
            span: span(range)?,
        })
    };
    match result {
        Value::Array(all) => all.iter().filter_map(one).collect(),
        result => one(result).into_iter().collect(),
    }
}

/// The byte that `units` UTF-16 units lead to.
fn byte(text: &str, units: u64) -> usize {
    let mut at = 0;
    let past = text.char_indices().find(|(_, c)| {
        let here = at >= units;
        at += c.len_utf16() as u64;
        here
    });
    past.map_or(text.len(), |(i, _)| i)
}

pub fn calls(result: &Value) -> Option<Calls> {
    let shared = result["activeParameter"].as_u64();
    let call = |raw: &Value| {
        let label = text_of(&raw["label"]);
        let mut from = 0;
        let mut params = Vec::new();
        for param in raw["parameters"].as_array().into_iter().flatten() {
            let place = match &param["label"] {
                Value::String(name) => label[from..].find(name.as_str()).map(|i| from + i..from + i + name.len()),
                at => at[0].as_u64().zip(at[1].as_u64()).map(|(a, b)| byte(&label, a)..byte(&label, b.max(a))),
            };
            let place = place.unwrap_or(from..from);
            from = place.end.max(from);
            params.push((place, markdown(&param["documentation"]).trim().to_owned()));
        }
        Call {
            at: raw["activeParameter"].as_u64().or(shared).unwrap_or(0) as usize,
            label,
            params,
        }
    };
    let list: Vec<Call> = result["signatures"].as_array()?.iter().map(call).collect();
    let best = result["activeSignature"].as_u64().unwrap_or(0) as usize;
    (!list.is_empty()).then(|| Calls {
        best: best.min(list.len() - 1),
        list,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn documentation_comes_in_many_shapes() {
        let hover = |contents: Value| hover(&json!({ "contents": contents }));
        assert_eq!(hover(json!({ "kind": "markdown", "value": " a \n" })).as_deref(), Some("a"));
        assert_eq!(
            hover(json!([{ "language": "ts", "value": "let a" }, "", "b"])).as_deref(),
            Some("```ts\nlet a\n```\n\nb")
        );
        assert_eq!(hover(json!("")), None);
        assert_eq!(super::hover(&Value::Null), None);
    }

    #[test]
    fn places_and_links_to_places() {
        let range = |line: u32| json!({ "start": { "line": line, "character": 1 }, "end": { "line": line, "character": 4 } });
        let found = locations(&json!([
            { "uri": "file:///C:/a.ts", "range": range(1) },
            { "targetUri": "file:///C:/b.ts", "targetRange": range(2), "targetSelectionRange": range(3) },
            { "uri": "untitled:x", "range": range(1) }
        ]));
        assert_eq!(found.iter().map(|l| l.span.0).collect::<Vec<_>>(), [(1, 1), (3, 1)]);
        assert_eq!(locations(&json!({ "uri": "file:///C:/a.ts", "range": range(5) })).len(), 1);
        assert!(locations(&Value::Null).is_empty());
    }

    #[test]
    fn parameters_are_found_in_the_label() {
        let found = calls(&json!({
            "activeSignature": 1, "activeParameter": 1,
            "signatures": [
                { "label": "f(a: a, a: b)", "parameters": [{ "label": "a: a" }, { "label": "a: b", "documentation": "B." }] },
                { "label": "🎉f(é, b)", "parameters": [{ "label": [4, 5] }, { "label": [7, 8] }], "activeParameter": 0 }
            ]
        }))
        .unwrap();
        let text = |c: &Call| c.params.iter().map(|p| c.label[p.0.clone()].to_owned()).collect::<Vec<_>>();
        assert_eq!(
            (text(&found.list[0]), text(&found.list[1])),
            (vec!["a: a".into(), "a: b".into()], vec!["é".into(), "b".into()])
        );
        assert_eq!((found.best, found.list[0].at, found.list[1].at), (1, 1, 0));
        assert_eq!(found.list[0].params[1].1, "B.");
        assert_eq!(calls(&json!({ "signatures": [] })), None);
        assert_eq!(calls(&Value::Null), None);
    }
}
