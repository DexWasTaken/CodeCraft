//! Importing a VS Code colour theme, its `.json` file, as a theme and a set of text colours. Only colours are
//! read: nothing in the file runs.

use std::path::{Component, Path};

use codecraft_theme::{DARK, LIGHT, Palette, Syntax, is_dark};
use egui::Color32;
use serde_json::{Map, Value};

use crate::jsonc;

/// More than any real theme needs.
const MAX_FILE: u64 = 2 * 1024 * 1024;
/// How many files deep `include` is followed.
const MAX_INCLUDES: usize = 4;

/// A theme made from a VS Code theme, and what of it couldn't be used.
#[derive(Debug)]
pub struct Imported {
    pub name: String,
    /// With its text colours as `syntax`.
    pub theme: Palette,
    /// What couldn't be mapped, one sentence each.
    pub notes: Vec<String>,
}

/// One rule of `tokenColors`: the scopes it is for, and its colour.
struct Rule {
    selectors: Vec<String>,
    /// As written, as it may be see-through.
    color: Option<String>,
    styled: bool,
}

/// What is known while the window colours are read.
struct Window<'a> {
    colors: &'a Map<String, Value>,
    /// What see-through colours are put on.
    under: Color32,
    used: usize,
    guessed: Vec<&'static str>,
}

impl Window<'_> {
    /// The first of `keys` that the theme has, or `fallback`, which counts as guessed.
    fn pick(&mut self, label: &'static str, keys: &[&str], fallback: Color32) -> Color32 {
        let found = keys.iter().find_map(|k| color(self.colors.get(*k)?.as_str()?, self.under));
        match found {
            Some(c) => {
                self.used += 1;
                c
            }
            None => {
                self.guessed.push(label);
                fallback
            }
        }
    }
}

/// Make a theme from a VS Code theme file, and the files next to it that it includes.
pub fn import_file(path: &Path) -> Result<Imported, String> {
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let text = read(path).map_err(|why| format!("It can't be read: {why}."))?;
    let folder = path.parent().unwrap_or(Path::new(""));
    import(&text, &file, &|name| read(&folder.join(name)).ok())
}

/// A file of at most `MAX_FILE` bytes.
fn read(path: &Path) -> Result<String, String> {
    match path.metadata() {
        Ok(about) if about.len() > MAX_FILE => Err(format!("it is larger than {} KB", MAX_FILE / 1024)),
        _ => std::fs::read_to_string(path).map_err(|e| e.to_string()),
    }
}

/// Make a theme from the text of a VS Code theme file called `file`. `read` gives the text of a file next to it.
pub fn import(text: &str, file: &str, read: &dyn Fn(&str) -> Option<String>) -> Result<Imported, String> {
    let mut missing = None;
    let all = with_includes(text, read, MAX_INCLUDES, &mut missing)?;
    let empty = Map::new();
    let colors = all["colors"].as_object().unwrap_or(&empty);
    let rules = rules(&all);
    if colors.is_empty() && rules.is_empty() {
        return Err("It has no \"colors\" or \"tokenColors\", so it isn't a VS Code colour theme.".to_owned());
    }
    let editor = colors.get("editor.background").and_then(Value::as_str).and_then(|c| color(c, Color32::BLACK));
    let name = name(&all, file);
    let dark = match all["type"].as_str() {
        Some("light" | "hcLight") => false,
        Some("dark" | "hc" | "hcDark") => true,
        _ => editor.map_or(!name.to_lowercase().contains("light"), is_dark),
    };
    let base = if dark { DARK } else { LIGHT };
    let mut window = Window {
        colors,
        under: editor.unwrap_or(base.editor),
        used: 0,
        guessed: Vec::new(),
    };
    let mut theme = palette(&mut window, base, &rules);
    let mut notes = Vec::new();
    if !window.guessed.is_empty() {
        notes.push(format!("It has no colour for these, so they were worked out: {}.", window.guessed.join(", ")));
    }
    if colors.len() > window.used {
        notes.push(format!(
            "{} of its {} window colours are for parts CodeCraft doesn't have, or has fewer colours for.",
            colors.len() - window.used,
            colors.len()
        ));
    }
    let (syntax, syntax_notes) = syntax(&rules, &theme, &base);
    theme.syntax = syntax;
    notes.extend(syntax_notes);
    if let Some(other) = missing.as_deref().or(all["tokenColors"].as_str()) {
        notes.push(format!("It takes colours from {other}, which couldn't be read, so they are missing."));
    }
    if all["semanticTokenColors"].as_object().is_some_and(|m| !m.is_empty()) {
        notes.push("Its colours for semantic tokens aren't used.".to_owned());
    }
    Ok(Imported { name, theme, notes })
}

/// The theme in `text`, on top of the one it includes. The first file that can't be read goes in `missing`.
fn with_includes(text: &str, read: &dyn Fn(&str) -> Option<String>, depth: usize, missing: &mut Option<String>) -> Result<Value, String> {
    let mut all = jsonc::parse(text).map_err(|e| format!("It can't be read: {e}."))?;
    let Some(include) = all["include"].as_str().map(str::to_owned) else {
        return Ok(all);
    };
    // Only a file in the same folder, or one below it.
    let near = Path::new(&include).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    let base = read(&include)
        .filter(|_| near && depth > 0)
        .and_then(|text| with_includes(&text, read, depth - 1, missing).ok());
    let Some(mut base) = base else {
        missing.get_or_insert(include);
        return Ok(all);
    };
    if let (Some(under), Some(over)) = (base["colors"].as_object_mut(), all["colors"].as_object()) {
        under.extend(over.clone());
        all["colors"] = Value::Object(under.clone());
    } else if all["colors"].is_null() {
        all["colors"] = base["colors"].take();
    }
    // Later rules win, so the file's own go last.
    let mut rules = base["tokenColors"].as_array().cloned().unwrap_or_default();
    rules.extend(all["tokenColors"].as_array().cloned().unwrap_or_default());
    all["tokenColors"] = Value::Array(rules);
    if all["type"].is_null() {
        all["type"] = base["type"].take();
    }
    Ok(all)
}

/// The name in the file, or else the file's name without `.json` and `-color-theme`.
fn name(all: &Value, file: &str) -> String {
    let named = all["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
    let stem = file.trim_end_matches(".json").trim_end_matches("-color-theme");
    // The settings tidy it up further.
    let name = named.unwrap_or(stem).trim();
    if name.is_empty() { "Imported".to_owned() } else { name.to_owned() }
}

/// The window's colours. What the theme leaves out comes from the colours it has, or from `base`.
fn palette(w: &mut Window<'_>, base: Palette, rules: &[Rule]) -> Palette {
    let editor = w.pick("Editor", &["editor.background"], base.editor);
    // Old themes put the text colour in a rule without a scope.
    let plain = rules.iter().find(|r| r.selectors.is_empty()).and_then(|r| color(r.color.as_deref()?, w.under));
    let plain = plain.unwrap_or(base.text);
    let text = w.pick("Text", &["editor.foreground", "foreground"], plain);
    let mix = |amount| editor.lerp_to_gamma(text, amount);
    let fade = |amount| text.lerp_to_gamma(editor, amount);
    let panel = w.pick("Tool windows", &["sideBar.background", "panel.background"], editor);
    let indicator = w.pick(
        "Accent",
        &["focusBorder", "tab.activeBorder", "activityBarBadge.background", "button.background"],
        base.indicator,
    );
    let select = w.pick("Selection", &["editor.selectionBackground"], indicator.lerp_to_gamma(editor, 0.6));
    Palette {
        shell: w.pick(
            "Window frame",
            &["titleBar.activeBackground", "activityBar.background", "statusBar.background"],
            panel,
        ),
        panel,
        editor,
        raised: w.pick(
            "Menus",
            &["editorWidget.background", "menu.background", "quickInput.background", "dropdown.background"],
            panel.lerp_to_gamma(text, 0.06),
        ),
        hover: w.pick("Hover", &["list.hoverBackground", "toolbar.hoverBackground"], mix(0.1)),
        line: w.pick(
            "Borders",
            &[
                "panel.border",
                "sideBar.border",
                "editorGroup.border",
                "editorWidget.border",
                "widget.border",
                "contrastBorder",
            ],
            mix(0.18),
        ),
        line_soft: w.pick(
            "Dividers",
            &["editorIndentGuide.background1", "editorIndentGuide.background", "tree.indentGuidesStroke"],
            mix(0.1),
        ),
        text,
        muted: w.pick("Labels", &["descriptionForeground", "tab.inactiveForeground"], fade(0.35)),
        faint: w.pick("Small icons", &["icon.foreground", "disabledForeground"], fade(0.45)),
        select,
        select_soft: w.pick(
            "Soft selection",
            &[
                "editor.inactiveSelectionBackground",
                "editor.selectionHighlightBackground",
                "list.inactiveSelectionBackground",
            ],
            select.lerp_to_gamma(editor, 0.5),
        ),
        caret_line: w.pick("Current line", &["editor.lineHighlightBackground"], mix(0.04)),
        indicator,
        line_number: w.pick("Line numbers", &["editorLineNumber.foreground"], fade(0.55)),
        caret: w.pick("Caret", &["editorCursor.foreground"], text),
        link: w.pick(
            "Links",
            &["textLink.foreground", "textLink.activeForeground", "editorLink.activeForeground"],
            base.link,
        ),
        ok: w.pick(
            "Success and run",
            &[
                "testing.iconPassed",
                "terminal.ansiGreen",
                "gitDecoration.addedResourceForeground",
                "charts.green",
            ],
            base.ok,
        ),
        warn: w.pick(
            "Warning",
            &[
                "editorWarning.foreground",
                "list.warningForeground",
                "problemsWarningIcon.foreground",
                "terminal.ansiYellow",
            ],
            base.warn,
        ),
        error: w.pick(
            "Error",
            &["editorError.foreground", "errorForeground", "list.errorForeground", "terminal.ansiRed"],
            base.error,
        ),
        modified: w.pick(
            "Changed lines",
            &["editorGutter.modifiedBackground", "gitDecoration.modifiedResourceForeground"],
            base.modified,
        ),
        modified_text: w.pick(
            "Changed files",
            &["gitDecoration.modifiedResourceForeground", "editorGutter.modifiedBackground"],
            base.modified_text,
        ),
        added: w.pick(
            "New lines",
            &[
                "editorGutter.addedBackground",
                "gitDecoration.addedResourceForeground",
                "gitDecoration.untrackedResourceForeground",
            ],
            base.added,
        ),
        added_text: w.pick(
            "New files",
            &[
                "gitDecoration.untrackedResourceForeground",
                "gitDecoration.addedResourceForeground",
                "editorGutter.addedBackground",
            ],
            base.added_text,
        ),
        removed: w.pick(
            "Removed",
            &["editorGutter.deletedBackground", "gitDecoration.deletedResourceForeground"],
            base.removed,
        ),
        syntax: base.syntax,
    }
}

/// The rules of `tokenColors`, or of `settings` in older themes.
fn rules(all: &Value) -> Vec<Rule> {
    let list = all["tokenColors"].as_array().or(all["settings"].as_array());
    let rule = |r: &Value| {
        let selectors = match &r["scope"] {
            Value::String(s) => s.split(',').map(str::to_owned).collect(),
            Value::Array(list) => list.iter().filter_map(Value::as_str).flat_map(|s| s.split(',')).map(str::to_owned).collect(),
            _ => Vec::new(),
        };
        let selectors = selectors.into_iter().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        let settings = &r["settings"];
        Rule {
            selectors,
            color: settings["foreground"]
                .as_str()
                .filter(|c| color(c, Color32::BLACK).is_some())
                .map(str::to_owned),
            styled: settings["fontStyle"].as_str().is_some_and(|s| !s.trim().is_empty()),
        }
    };
    list.map(|l| l.iter().map(rule).collect()).unwrap_or_default()
}

/// The text colours: for each, the rule that fits the scopes VS Code gives that kind of code best.
fn syntax(rules: &[Rule], theme: &Palette, base: &Palette) -> (Syntax, Vec<String>) {
    let mut used = vec![false; rules.len()];
    let mut guessed = Vec::new();
    let mut pick = |label: &'static str, scopes: &[&str], fallback: Color32| {
        let found = scopes.iter().find_map(|scope| best(rules, scope));
        // Rules for these kinds of code count as used, also when a more exact one won.
        for (rule, used) in rules.iter().zip(used.iter_mut()) {
            *used |= scopes.iter().any(|scope| depth(rule, scope).is_some());
        }
        match found.and_then(|i| color(rules[i].color.as_deref()?, theme.editor)) {
            Some(c) => c,
            None => {
                guessed.push(label);
                fallback
            }
        }
    };
    let syntax = Syntax {
        plain: pick("Variables", &["variable.other.readwrite", "variable"], theme.text),
        punct: pick("Punctuation", &["punctuation.separator", "punctuation", "meta.brace"], theme.muted),
        keyword: pick("Keywords", &["keyword.control", "storage.type", "keyword"], base.syntax.keyword),
        string: pick("Strings", &["string.quoted.double", "string"], base.syntax.string),
        type_name: pick(
            "Types",
            &["entity.name.type", "entity.name.class", "support.type", "support.class"],
            base.syntax.type_name,
        ),
        number: pick("Numbers", &["constant.numeric"], base.syntax.number),
        comment: pick("Comments", &["comment.line.double-slash", "comment"], base.syntax.comment),
        function: pick(
            "Functions",
            &["entity.name.function", "support.function", "meta.function-call"],
            base.syntax.function,
        ),
        constant: pick(
            "Constants",
            &["constant.language", "variable.other.constant", "support.constant", "constant"],
            base.syntax.constant,
        ),
    };
    let mut notes = Vec::new();
    // Variables and punctuation are often left to the text colour on purpose.
    guessed.retain(|g| !matches!(*g, "Variables" | "Punctuation"));
    if !guessed.is_empty() {
        notes.push(format!(
            "It has no text colour for these, so they come from a built-in theme: {}.",
            guessed.join(", ")
        ));
    }
    let scoped = rules.iter().zip(&used).filter(|(r, _)| !r.selectors.is_empty() && r.color.is_some());
    let unused: Vec<&Rule> = scoped.filter(|(_, u)| !**u).map(|(r, _)| r).collect();
    if !unused.is_empty() {
        let some: Vec<&str> = unused.iter().flat_map(|r| r.selectors.first()).take(3).map(String::as_str).collect();
        notes.push(format!(
            "{} of its colours for code are for kinds CodeCraft doesn't colour apart, such as {}.",
            unused.len(),
            some.join(", ")
        ));
    }
    if rules.iter().any(|r| r.styled) {
        notes.push("Italic, bold and underlined code are left out: only the colours are taken.".to_owned());
    }
    (syntax, notes)
}

/// The rule that fits `scope` best: the one whose selector names most of it, the later one if two do.
fn best(rules: &[Rule], scope: &str) -> Option<usize> {
    let mut found: Option<(usize, usize)> = None;
    for (i, rule) in rules.iter().enumerate().filter(|(_, r)| r.color.is_some()) {
        if let Some(depth) = depth(rule, scope)
            && found.is_none_or(|(_, d)| depth >= d)
        {
            found = Some((i, depth));
        }
    }
    found.map(|f| f.0)
}

/// How many parts of `scope` the most exact selector of `rule` that fits it names.
fn depth(rule: &Rule, scope: &str) -> Option<usize> {
    let fitting = rule.selectors.iter().filter_map(|selector| {
        // In `source.js string`, only the last part is about the text itself; `-` leaves things out.
        let last = selector.split_whitespace().last().filter(|_| !selector.contains(" -"))?;
        let fits = scope == last || scope.strip_prefix(last).is_some_and(|rest| rest.starts_with('.'));
        fits.then(|| last.split('.').count())
    });
    fitting.max()
}

/// A colour as `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, put on `under` when it is see-through.
fn color(text: &str, under: Color32) -> Option<Color32> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long: String = match digits.len() {
        3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => digits.to_owned(),
        _ => return None,
    };
    let value = u32::from_str_radix(&long, 16).ok()?;
    let [r, g, b, a] = if long.len() == 6 {
        (value << 8 | 0xFF).to_be_bytes()
    } else {
        value.to_be_bytes()
    };
    Some(under.lerp_to_gamma(Color32::from_rgb(r, g, b), f32::from(a) / 255.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = r##"{
        // A small theme, as VS Code writes them.
        "name": "Tiny Night",
        "type": "dark",
        "colors": {
            "editor.background": "#101010",
            "editor.foreground": "#e0e0e0",
            "sideBar.background": "#181818",
            "editor.selectionBackground": "#ffffff40",
            "minimap.background": "#000000",
        },
        "tokenColors": [
            { "scope": "comment", "settings": { "foreground": "#808080", "fontStyle": "italic" } },
            { "scope": ["string", "string.quoted"], "settings": { "foreground": "#a0e0a0" } },
            { "scope": "keyword, storage.type", "settings": { "foreground": "#ff8000" } },
            { "scope": "keyword.control", "settings": { "foreground": "#ff0000" } },
            { "scope": "markup.heading", "settings": { "foreground": "#00ffff" } },
        ],
    }"##;

    fn imported() -> Imported {
        import(THEME, "tiny.json", &|_| None).unwrap_or_else(|e| Imported {
            name: e,
            theme: DARK,
            notes: Vec::new(),
        })
    }

    fn rgb(hex: u32) -> Color32 {
        let [_, r, g, b] = hex.to_be_bytes();
        Color32::from_rgb(r, g, b)
    }

    #[test]
    fn window_colours_come_from_their_vs_code_names() {
        let t = imported();
        assert_eq!(t.name, "Tiny Night");
        assert_eq!((t.theme.editor, t.theme.panel, t.theme.text), (rgb(0x101010), rgb(0x181818), rgb(0xE0E0E0)));
        // A see-through selection is put on the editor's background.
        assert_eq!(t.theme.select, rgb(0x101010).lerp_to_gamma(Color32::WHITE, 64.0 / 255.0));
    }

    #[test]
    fn the_most_exact_scope_gives_the_text_colour() {
        let s = imported().theme.syntax;
        assert_eq!(s.keyword, rgb(0xFF0000));
        assert_eq!(s.string, rgb(0xA0E0A0));
        assert_eq!(s.comment, rgb(0x808080));
    }

    #[test]
    fn what_cant_be_used_is_said() {
        let notes = imported().notes.join("\n");
        assert!(notes.contains("Menus"), "{notes}");
        assert!(notes.contains("1 of its 5 window colours"), "{notes}");
        assert!(notes.contains("markup.heading"), "{notes}");
        assert!(notes.contains("Italic"), "{notes}");
        assert!(notes.contains("Numbers"), "{notes}");
    }

    #[test]
    fn a_light_theme_fills_its_gaps_from_light() {
        let t = import(
            r##"{ "type": "light", "colors": { "editor.background": "#ffffff" } }"##,
            "paper-color-theme.json",
            &|_| None,
        );
        let t = t.map(|t| (t.name, t.theme.error)).ok();
        assert_eq!(t, Some(("paper".to_owned(), LIGHT.error)));
    }

    #[test]
    fn an_included_theme_is_underneath() {
        let base = r##"{ "type": "light", "colors": { "editor.background": "#ffffff", "editor.foreground": "#000000" },
            "tokenColors": [{ "scope": "string", "settings": { "foreground": "#aa0000" } }] }"##;
        let top = r##"{ "name": "Top", "include": "./base.json", "colors": { "editor.foreground": "#333333" } }"##;
        let read = |name: &str| (name == "./base.json").then(|| base.to_owned());
        let t = import(top, "top.json", &read)
            .map(|t| (t.theme.editor, t.theme.text, t.theme.syntax.string))
            .ok();
        assert_eq!(t, Some((rgb(0xFFFFFF), rgb(0x333333), rgb(0xAA0000))));
    }

    #[test]
    fn an_include_outside_the_folder_isnt_read() {
        let top = r##"{ "include": "../secret.json", "colors": { "editor.background": "#000000" } }"##;
        let t = import(top, "top.json", &|_| Some("{}".to_owned())).map(|t| t.notes.join(" ")).ok();
        assert!(t.is_some_and(|notes| notes.contains("../secret.json, which couldn't be read")));
    }

    #[test]
    fn a_file_without_colours_isnt_a_theme() {
        assert!(import(r#"{ "name": "x" }"#, "x.json", &|_| None).is_err());
        assert!(import("not json", "x.json", &|_| None).is_err());
    }

    #[test]
    fn colours_can_be_short_or_see_through() {
        assert_eq!(color("#abc", Color32::BLACK), Some(rgb(0xAABBCC)));
        assert_eq!(color("#00000000", Color32::WHITE), Some(Color32::WHITE));
        assert_eq!(color("red", Color32::BLACK), None);
    }
}
