//! What changed between two versions of a text, the way servers want to hear it.

use serde_json::{Value, json};

/// The one stretch that differs, as a content change.
pub fn change(old: &str, new: &str) -> Value {
    // Servers also end a line at a `\r` alone, which would put every place after it off.
    if odd_ends(old) || odd_ends(new) {
        return json!({ "text": new });
    }
    let (start, old_end, new_end) = differs(old, new);
    json!({
        "range": { "start": place(old, start), "end": place(old, old_end) },
        "text": &new[start..new_end]
    })
}

fn odd_ends(text: &str) -> bool {
    text.contains('\r') && text.split('\r').skip(1).any(|after| !after.starts_with('\n'))
}

/// Where two texts start to differ, and where that ends in each, in bytes.
fn differs(old: &str, new: &str) -> (usize, usize, usize) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut same = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(a.len() - same) || !new.is_char_boundary(b.len() - same) {
        same -= 1;
    }
    // No place is between the two parts of a line break.
    if start > 0 && a[start - 1] == b'\r' {
        start -= 1;
    }
    let (old_end, new_end) = (a.len() - same, b.len() - same);
    let split = |bytes: &[u8], at: usize| at > 0 && bytes[at - 1] == b'\r';
    if same > 0 && a[old_end] == b'\n' && (split(a, old_end) || split(b, new_end)) {
        return (start, old_end + 1, new_end + 1);
    }
    (start, old_end, new_end)
}

fn place(text: &str, byte: usize) -> Value {
    let line = text[..byte].bytes().filter(|b| *b == b'\n').count();
    let start = text[..byte].rfind('\n').map_or(0, |n| n + 1);
    json!({ "line": line, "character": text[start..byte].encode_utf16().count() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply the change to `old`, the way a server does.
    fn applied(old: &str, new: &str) -> String {
        let change = change(old, new);
        let text = change["text"].as_str().unwrap();
        let Some(range) = change.get("range") else { return text.to_owned() };
        let byte = |at: &Value| {
            let line = at["line"].as_u64().unwrap() as usize;
            let start: usize = old.split_inclusive('\n').take(line).map(str::len).sum();
            let mut units = at["character"].as_u64().unwrap() as usize;
            let mut byte = start;
            for c in old[start..].chars() {
                if units == 0 {
                    break;
                }

                assert!(c != '\n' && c != '\r', "inside a line break");
                units = units.saturating_sub(c.len_utf16());
                byte += c.len_utf8();
            }
            byte
        };
        format!("{}{text}{}", &old[..byte(&range["start"])], &old[byte(&range["end"])..])
    }

    #[test]
    fn a_change_gives_the_new_text() {
        let texts = [
            "",
            "a",
            "a\r\nb\r\n",
            "a\r\n\r\nb\r\n",
            "a\nb\n",
            "\r\n",
            "é😀x\r\ny",
            "é😁x\r\ny",
            "😀😀",
            "😀",
            "a\rb",
            "aab",
            "ab",
            "x\r\nb\r\n\r\n",
        ];
        for old in texts {
            for new in texts {
                assert_eq!(applied(old, new), new, "{old:?} to {new:?}");
            }
        }
    }

    #[test]
    fn places_count_utf16_units() {
        let change = change("x\n😀a", "x\n😀b");
        assert_eq!(change["range"]["start"], json!({ "line": 1, "character": 2 }));
        assert_eq!(change["text"], "b");
    }
}
