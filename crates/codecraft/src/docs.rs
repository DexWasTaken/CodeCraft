//! Documentation from a language server, as code and text.

use codecraft_syntax::{self as syntax, Lang};
use codecraft_theme::Palette;
use egui::Ui;
use egui::text::{LayoutJob, TextFormat};

use crate::editor;

/// Longer documentation is cut off.
const MAX_DOCS: usize = 4_000;

/// Draw what [`paragraphs`] returned, with the code in `lang`.
pub fn show(ui: &mut Ui, p: &Palette, lang: Lang, parts: &[(bool, String)]) {
    for (code, text) in parts {
        if *code {
            ui.label(coloured(p, lang, text));
        } else {
            ui.label(egui::RichText::new(text).color(p.text));
        }
    }
}

fn coloured(p: &Palette, lang: Lang, text: &str) -> LayoutJob {
    let font = egui::FontId::new(12.5, egui::FontFamily::Monospace);
    let mut job = LayoutJob::default();
    let mut state = syntax::State::Normal;
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            job.append("\n", 0.0, TextFormat::simple(font.clone(), p.text));
        }
        let (runs, next) = syntax::line(lang, line, state);
        state = next;
        for (range, kind) in runs {
            job.append(&line[range], 0.0, TextFormat::simple(font.clone(), editor::color(p, &kind)));
        }
    }
    job
}

/// The text without pictures, and with links as their text only.
fn without_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("](") {
        let (Some(open), Some((_, next))) = (before.rfind('['), after.split_once(')')) else {
            out.push_str(before);
            out.push_str("](");
            rest = after;
            continue;
        };
        match before[..open].strip_suffix('!') {
            Some(start) => out.push_str(start),
            None => {
                out.push_str(&before[..open]);
                out.push_str(&before[open + 1..]);
            }
        }
        rest = next;
    }
    out + rest
}

/// A line of text without its Markdown marks. Code in it stays as it is.
fn plain(line: &str) -> String {
    let line = line.trim_start_matches('#').trim();
    let line = line.strip_prefix('_').and_then(|l| l.strip_suffix('_')).unwrap_or(line);
    let mut out = String::new();
    for (i, part) in line.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str(part);
            continue;
        }
        let part = part.replace("**", "").replace("*@", "@").replace("* — ", " — ");
        let mut chars = part.chars().peekable();
        while let Some(c) = chars.next() {
            // A backslash keeps the mark after it.
            let kept = chars.next_if(|next| c == '\\' && next.is_ascii_punctuation());
            out.push(kept.unwrap_or(c));
        }
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    out.replace("&quot;", "\"").replace("&amp;", "&")
}

/// Split documentation into code and text, without most of its Markdown marks.
pub fn paragraphs(detail: &str, docs: &str) -> Vec<(bool, String)> {
    let detail = detail.trim();
    let mut all = vec![(true, detail.to_owned())];
    let docs: String = without_links(docs).chars().take(MAX_DOCS).collect();
    for (i, text) in docs.split("```").enumerate() {
        let code = i % 2 == 1;
        let text = if code {
            // The first line names the language.
            text.split_once('\n').map_or("", |t| t.1).to_owned()
        } else {
            let lines = text.lines().filter(|l| l.trim() != "---");
            let lines = lines.map(plain);
            lines.collect::<Vec<_>>().join("\n")
        };
        all.push((code, text.trim().to_owned()));
    }
    let mut first = true;
    all.retain(|(_, text)| !text.is_empty() && (std::mem::take(&mut first) || text != detail));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documentation_loses_its_marks() {
        assert_eq!(without_links("a ![b](data:x) [c d](https://e.f) g](h"), "a  c d g](h");
        let got = paragraphs("", "```python\ndef a() -> int\n```\n---\n## Does `a`\n**now**");
        assert_eq!(got, [(true, "def a() -> int".to_owned()), (false, "Does a\nnow".to_owned())]);
        assert_eq!(plain(r"_Since 2015\._"), "Since 2015.");
        assert_eq!(plain(r"&lt;'top'&gt;\{1,4\} `\.` C:\a"), r"<'top'>{1,4} \. C:\a");
    }
}
