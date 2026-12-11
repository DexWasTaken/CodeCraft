//! JSON as VS Code writes it for snippets and themes: with comments and commas before a closing bracket.

use serde_json::Value;

/// Read `text`, leaving out comments, trailing commas and a byte order mark.
pub fn parse(text: &str) -> serde_json::Result<Value> {
    serde_json::from_str(&clean(text.trim_start_matches('\u{feff}')))
}

/// The text without comments and trailing commas. Strings stay as they are.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // Where a comma was put, while only space and comments followed it.
    let mut comma: Option<usize> = None;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                comma = None;
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => while chars.next_if(|c| *c != '\n').is_some() {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            ',' => {
                comma = Some(out.len());
                out.push(c);
            }
            '}' | ']' => {
                if let Some(at) = comma.take() {
                    out.replace_range(at..=at, " ");
                }
                out.push(c);
            }
            c if c.is_whitespace() => out.push(c),
            c => {
                comma = None;
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comments_and_trailing_commas_are_left_out() {
        let text = "{\n  // a note\n  \"a\": [1, 2, /* two */],\n  \"b\": { \"c\": true, },\n}";
        assert_eq!(parse(text).ok(), Some(json!({ "a": [1, 2], "b": { "c": true } })));
    }

    #[test]
    fn strings_keep_slashes_commas_and_quotes() {
        let text = r#"{ "url": "https://x//y", "list": "a,]", "q": "say \"hi\" // not a comment" }"#;
        let value = parse(text).ok();
        assert_eq!(value.as_ref().and_then(|v| v["url"].as_str()), Some("https://x//y"));
        assert_eq!(value.as_ref().and_then(|v| v["list"].as_str()), Some("a,]"));
        assert_eq!(value.as_ref().and_then(|v| v["q"].as_str()), Some("say \"hi\" // not a comment"));
    }

    #[test]
    fn a_byte_order_mark_is_skipped() {
        assert_eq!(parse("\u{feff}[1]").ok(), Some(json!([1])));
    }

    #[test]
    fn broken_json_is_an_error() {
        assert!(parse("{ \"a\": }").is_err());
    }
}
