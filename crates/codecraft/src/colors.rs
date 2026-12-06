//! Colour values in code (`#5BE0B0`, `#fff8`, `rgb(…)`, `rgba(…)`): finding them on a line for the
//! inline colour boxes, and writing a new colour back in the value's own format.

use std::ops::Range;

use crate::syntax::{Kind, Lang};

/// How a colour was written, so a new one can be written the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    /// `#` + 3, 4, 6 or 8 hex digits; `upper` when the digits used capitals.
    Hex { digits: usize, upper: bool },
    /// `rgb(…)` or `rgba(…)`; `compact` when written without spaces after commas.
    Func { alpha: bool, compact: bool },
}

/// A colour on a line: where it is (character columns and bytes), its value as unmultiplied RGBA,
/// and its format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub range: Range<usize>,
    pub bytes: Range<usize>,
    pub rgba: [u8; 4],
    pub format: Format,
}

/// The colour values on `line`, lexing it first. See [`in_runs`].
#[cfg(test)]
pub fn find(lang: Lang, line: &str, state: crate::syntax::State) -> Vec<Swatch> {
    in_runs(lang, line, &crate::syntax::line(lang, line, state).0)
}

/// The colour values on a line, given its syntax runs. Comments never count. In stylesheets and HTML
/// a value outside a string counts too, but a bare hex value needs a `:` before it and no `{` after
/// (so the id selector `#bad {` is not a colour). In other languages only strings count, so
/// `#[derive]` or an issue number `#123` never get a box.
pub fn in_runs(lang: Lang, line: &str, runs: &[(Range<usize>, Kind)]) -> Vec<Swatch> {
    if lang == Lang::Plain || !(line.contains('#') || line.contains("rgb")) {
        return Vec::new();
    }
    let markup = matches!(lang, Lang::Css | Lang::Scss | Lang::Less | Lang::Html | Lang::Xml);
    // (bytes, strict): strings on their own, other code merged so `rgb(1, 2, 3)` stays whole.
    let mut spans: Vec<(Range<usize>, bool)> = Vec::new();
    for (range, kind) in runs {
        match kind {
            Kind::Comment => {}
            Kind::String => spans.push((range.clone(), false)),
            _ if markup => match spans.last_mut() {
                Some((last, true)) if last.end == range.start => last.end = range.end,
                _ => spans.push((range.clone(), true)),
            },
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (span, strict) in spans {
        let Some(text) = line.get(span.clone()) else { continue };
        let mut i = 0;
        while i < text.len() {
            let rest = &text[i..];
            let before = text[..i].chars().next_back();
            let boundary = before.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '&'));
            let at = span.start + i;
            let found = if !boundary {
                None
            } else if rest.starts_with('#') {
                hex(rest).filter(|(len, ..)| !strict || (line[..at].contains(':') && !line[at + len..].trim_start().starts_with('{')))
            } else if rest.starts_with("rgb") {
                func(rest)
            } else {
                None
            };
            match found {
                Some((len, rgba, format)) => {
                    let start = line[..at].chars().count();
                    let chars = rest[..len].chars().count();
                    out.push(Swatch {
                        range: start..start + chars,
                        bytes: at..at + len,
                        rgba,
                        format,
                    });
                    i += len;
                }
                None => i += rest.chars().next().map_or(1, char::len_utf8),
            }
        }
    }
    out
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, not followed by more word characters.
fn hex(s: &str) -> Option<(usize, [u8; 4], Format)> {
    let digits = s[1..].bytes().take_while(u8::is_ascii_hexdigit).count();
    let next = s[1 + digits..].chars().next();
    if !matches!(digits, 3 | 4 | 6 | 8) || next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let h = &s[1..1 + digits];
    let nib = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    let rgba = match digits {
        3 => [nib(0)?, nib(1)?, nib(2)?, 255],
        4 => [nib(0)?, nib(1)?, nib(2)?, nib(3)?],
        6 => [byte(0)?, byte(2)?, byte(4)?, 255],
        _ => [byte(0)?, byte(2)?, byte(4)?, byte(6)?],
    };
    let upper = h.bytes().any(|b| b.is_ascii_uppercase());
    Some((1 + digits, rgba, Format::Hex { digits, upper }))
}

/// `rgb(r, g, b)` / `rgba(r, g, b, a)`, with commas or spaces, alpha as 0–1 or a percentage.
fn func(s: &str) -> Option<(usize, [u8; 4], Format)> {
    let named_alpha = s.starts_with("rgba(");
    let open = if named_alpha {
        5
    } else if s.starts_with("rgb(") {
        4
    } else {
        return None;
    };
    let close = s[open..].find(')')? + open;
    let inner = &s[open..close];
    let compact = inner.contains(',') && !inner.contains(", ");
    let parts: Vec<&str> = inner.split([',', ' ', '/']).map(str::trim).filter(|p| !p.is_empty()).collect();
    if !(parts.len() == 3 || parts.len() == 4) {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        match p.strip_suffix('%') {
            Some(pct) => pct.parse::<f32>().ok().map(|v| (v.clamp(0.0, 100.0) * 2.55).round() as u8),
            None => p.parse::<f32>().ok().filter(|v| (0.0..=255.0).contains(v)).map(|v| v.round() as u8),
        }
    };
    let alpha = |p: &str| -> Option<u8> {
        let v = match p.strip_suffix('%') {
            Some(pct) => pct.parse::<f32>().ok()? / 100.0,
            None => p.parse::<f32>().ok()?,
        };
        (0.0..=1.0).contains(&v).then(|| (v * 255.0).round() as u8)
    };
    let a = match parts.get(3) {
        Some(p) => alpha(p)?,
        None => 255,
    };
    let rgba = [channel(parts[0])?, channel(parts[1])?, channel(parts[2])?, a];
    let format = Format::Func {
        alpha: named_alpha || parts.len() == 4,
        compact,
    };
    Some((close + 1, rgba, format))
}

/// Write `rgba` in `format`, widening it when the old form can't hold the colour
/// (three hex digits that don't repeat, or a new transparency).
pub fn write(format: &Format, rgba: [u8; 4]) -> String {
    let [r, g, b, a] = rgba;
    match *format {
        Format::Hex { digits, upper } => {
            let short = [r, g, b, a].iter().all(|v| v % 17 == 0);
            let want_alpha = a != 255 || digits == 4 || digits == 8;
            let text = match (digits, short, want_alpha) {
                (3 | 4, true, false) => format!("#{:x}{:x}{:x}", r / 17, g / 17, b / 17),
                (3 | 4, true, true) => format!("#{:x}{:x}{:x}{:x}", r / 17, g / 17, b / 17, a / 17),
                (_, _, false) => format!("#{r:02x}{g:02x}{b:02x}"),
                (_, _, true) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            };
            if upper { text.to_uppercase() } else { text }
        }
        Format::Func { alpha, compact } => {
            let sep = if compact { "," } else { ", " };
            if alpha || a != 255 {
                let value = format!("{:.2}", f32::from(a) / 255.0);
                let value = value.trim_end_matches('0').trim_end_matches('.');
                let value = if value.is_empty() { "0" } else { value };
                format!("rgba({r}{sep}{g}{sep}{b}{sep}{value})")
            } else {
                format!("rgb({r}{sep}{g}{sep}{b})")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::State;

    fn found(lang: Lang, line: &str) -> Vec<(String, [u8; 4])> {
        find(lang, line, State::Normal)
            .into_iter()
            .map(|s| (line.chars().skip(s.range.start).take(s.range.len()).collect(), s.rgba))
            .collect()
    }

    #[test]
    fn finds_css_colours() {
        let got = found(Lang::Css, "--shell:#2A2C30; --x:#fff8; c: rgba(2,18,13,.55); d: rgb(10 20 30 / 50%)");
        assert_eq!(
            got,
            [
                ("#2A2C30".into(), [0x2A, 0x2C, 0x30, 255]),
                ("#fff8".into(), [255, 255, 255, 0x88]),
                ("rgba(2,18,13,.55)".into(), [2, 18, 13, 140]),
                ("rgb(10 20 30 / 50%)".into(), [10, 20, 30, 128]),
            ]
        );
    }

    #[test]
    fn skips_things_that_only_look_like_colours() {
        assert!(found(Lang::Css, "a#bad { } #12345 #abcdefg").is_empty());
        assert!(found(Lang::Css, "#bad, a:hover #fab {").is_empty(), "id selectors");
        assert!(found(Lang::Css, "a { color: red } /* color: #fff */").is_empty(), "comments");
        assert!(found(Lang::Markdown, "Fixes #123 and #abc").is_empty());
        assert_eq!(found(Lang::Html, r##"<font color="#f00">"##).len(), 1);
        assert!(found(Lang::Rust, "#[derive(Debug)] // #fff").is_empty(), "outside strings in code");
        assert_eq!(found(Lang::TypeScript, r##"const c = "#5BE0B0";"##).len(), 1);
    }

    #[test]
    fn columns_count_characters() {
        let s = &find(Lang::Css, "/* › */ a:#fff", State::Normal)[0];
        assert_eq!(s.range, 10..14);
    }

    #[test]
    fn writes_back_in_the_same_format() {
        let hex6 = Format::Hex { digits: 6, upper: true };
        assert_eq!(write(&hex6, [0x5B, 0xE0, 0xB0, 255]), "#5BE0B0");
        assert_eq!(write(&hex6, [0x5B, 0xE0, 0xB0, 0x80]), "#5BE0B080", "new transparency widens");
        let hex3 = Format::Hex { digits: 3, upper: false };
        assert_eq!(write(&hex3, [0xff, 0x00, 0x88, 255]), "#f08");
        assert_eq!(write(&hex3, [0xff, 0x01, 0x88, 255]), "#ff0188", "widens when 3 digits can't hold it");
        let func = Format::Func { alpha: true, compact: true };
        assert_eq!(write(&func, [2, 18, 13, 140]), "rgba(2,18,13,0.55)");
        let rgb = Format::Func { alpha: false, compact: false };
        assert_eq!(write(&rgb, [1, 2, 3, 255]), "rgb(1, 2, 3)");
        assert_eq!(write(&rgb, [1, 2, 3, 0]), "rgba(1, 2, 3, 0)");
    }
}
