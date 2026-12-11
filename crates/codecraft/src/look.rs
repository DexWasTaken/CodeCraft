//! How the app looks: the chosen theme, text colours and corners, the user's own themes and text
//! colours, and the files they are kept in. Every file is `key = "value"` lines, which is also
//! valid TOML.

use std::path::{Path, PathBuf};

use codecraft_theme::{Corners, DARK, Named, Palette, Syntax, TEXT_COLORS, THEMES};
use egui::Color32;

use crate::fonts::{self, Code, Font};

/// The text colours that belong to the theme.
pub const MATCH_THEME: &str = "Match theme";

/// Colours the user can make their own sets of: whole themes, and text colours.
pub trait Colors: Copy + PartialEq {
    /// The folder the user's own sets are in, one file each.
    const FOLDER: &'static str;
    /// Fills in what a file leaves out.
    const BASE: Self;
    /// The names that come with the app, the default first.
    fn built_in() -> Vec<&'static str>;
    /// The colours in the groups they are edited in.
    fn groups(&mut self) -> Vec<(&'static str, Vec<Named<'_>>)>;
    /// Visit every colour a file holds.
    fn each(&mut self, visit: &mut dyn FnMut(&str, &mut Color32)) {
        for (key, _, color) in self.groups().into_iter().flat_map(|group| group.1) {
            visit(key, color);
        }
    }
}

impl Colors for Palette {
    const FOLDER: &'static str = "themes";
    const BASE: Palette = DARK;

    fn built_in() -> Vec<&'static str> {
        THEMES.iter().map(|t| t.0).collect()
    }

    fn groups(&mut self) -> Vec<(&'static str, Vec<Named<'_>>)> {
        self.colors_mut().into()
    }

    fn each(&mut self, visit: &mut dyn FnMut(&str, &mut Color32)) {
        for (key, _, color) in self.groups().into_iter().flat_map(|group| group.1) {
            visit(key, color);
        }
        self.syntax.each(visit);
    }
}

impl Colors for Syntax {
    const FOLDER: &'static str = "text-colours";
    const BASE: Syntax = DARK.syntax;

    fn built_in() -> Vec<&'static str> {
        std::iter::once(MATCH_THEME).chain(TEXT_COLORS.iter().map(|t| t.name)).collect()
    }

    fn groups(&mut self) -> Vec<(&'static str, Vec<Named<'_>>)> {
        vec![("Code", self.colors_mut().into())]
    }
}

/// A set made by the user, in its own file.
#[derive(Clone, Debug, PartialEq)]
pub struct Own<T> {
    pub name: String,
    pub colors: T,
    /// The file's name in the folder. Renaming the set keeps it.
    file: String,
}

/// The name of the set in use, and the user's own sets to choose from besides the built-in ones.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice<T> {
    pub name: String,
    pub own: Vec<Own<T>>,
}

impl<T: Colors> Default for Choice<T> {
    fn default() -> Choice<T> {
        Choice {
            name: T::built_in().first().copied().unwrap_or_default().to_owned(),
            own: Vec::new(),
        }
    }
}

impl<T: Colors> Choice<T> {
    /// The one in use when it is the user's own.
    pub fn current(&mut self) -> Option<&mut Own<T>> {
        self.own.iter_mut().find(|o| o.name == self.name)
    }

    /// Add a set of the user's own, named after `from`, and switch to it.
    pub fn add(&mut self, from: &str, colors: T) {
        self.add_named(&format!("My {}", from.trim_start_matches("My ")), colors);
    }

    /// Add a set of the user's own called `name`, with a number after it when that is taken, and switch to it.
    pub fn add_named(&mut self, name: &str, colors: T) {
        let name = self.free_name(&tidy(name));
        let slug: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        let mut files = (1..).map(|n| if n == 1 { format!("{slug}.toml") } else { format!("{slug}-{n}.toml") });
        let file = files.find(|f| self.own.iter().all(|o| !o.file.eq_ignore_ascii_case(f)));
        self.own.push(Own {
            name: name.clone(),
            colors,
            file: file.unwrap_or_default(),
        });
        self.sort();
        self.name = name;
    }

    /// Rename the one in use when it is the user's own.
    pub fn rename(&mut self, name: &str) {
        let name = tidy(name);
        let name = name.trim();
        if name.is_empty() || name == self.name {
            return;
        }
        let name = self.free_name(name);
        if let Some(own) = self.current() {
            own.name.clone_from(&name);
            self.name = name;
            self.sort();
        }
    }

    /// Delete the one in use when it is the user's own, and go back to the default.
    pub fn delete(&mut self) {
        if self.current().is_some() {
            self.own.retain(|o| o.name != self.name);
            self.name = Choice::<T>::default().name;
        }
    }

    fn sort(&mut self) {
        self.own.sort_by_key(|o| o.name.to_lowercase());
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        T::built_in().into_iter().chain(self.own.iter().map(|o| o.name.as_str()))
    }

    /// `name`, with a number after it when another set has it.
    fn free_name(&self, name: &str) -> String {
        let mut free = name.to_owned();
        let mut n = 2;
        while self.names().any(|taken| taken.eq_ignore_ascii_case(&free)) {
            free = format!("{name} {n}");
            n += 1;
        }
        free
    }

    fn load(dir: &Path) -> Choice<T> {
        let mut choice = Choice::default();
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join(T::FOLDER))
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        for path in files.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("toml"))) {
            let (Ok(text), Some(file)) = (std::fs::read_to_string(path), path.file_name()) else {
                continue;
            };
            let values = read(&text);
            let stem = path.file_stem().unwrap_or(file).to_string_lossy();
            let name = find(&values, "name").filter(|n| !n.is_empty()).unwrap_or(&stem);
            let mut colors = T::BASE;
            colors.each(&mut |key, color| {
                if let Some(c) = find(&values, key).and_then(parse_hex) {
                    *color = c;
                }
            });
            choice.own.push(Own {
                name: choice.free_name(name),
                colors,
                file: file.to_string_lossy().into_owned(),
            });
        }
        choice.sort();
        choice
    }

    /// Write the sets that differ from `saved`.
    fn save(&self, saved: &Choice<T>, dir: &Path) -> std::io::Result<()> {
        let dir = dir.join(T::FOLDER);
        std::fs::create_dir_all(&dir)?;
        for own in self.own.iter().filter(|o| !saved.own.contains(o)) {
            let mut text = line("name", &own.name);
            let mut colors = own.colors;
            colors.each(&mut |key, color| text += &line(key, &hex(*color)));
            write(&dir.join(&own.file), &text)?;
        }
        for gone in saved.own.iter().filter(|s| self.own.iter().all(|o| o.file != s.file)) {
            match std::fs::remove_file(dir.join(&gone.file)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

/// A name that fits in a settings file: no quotes, backslashes or control characters, at most 40 letters.
fn tidy(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '\\')).take(40).collect();
    name.trim().to_owned()
}

/// Everything that is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub theme: Choice<Palette>,
    pub text: Choice<Syntax>,
    pub corners: Corners,
    pub code: Code,
    /// Lines in the code that show its blocks.
    pub indent_lines: bool,
    /// Format files when they are saved.
    pub format_on_save: bool,
    /// Let ESLint and Ruff fix what they can then.
    pub fix_on_save: bool,
    /// Ask GitHub once a day whether there is a newer CodeCraft.
    pub check_updates: bool,
    /// Download a newer CodeCraft by itself and install it when the last window closes.
    pub install_updates: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            theme: Choice::default(),
            text: Choice::default(),
            corners: Corners::STANDARD,
            code: Code::default(),
            indent_lines: true,
            format_on_save: false,
            fix_on_save: false,
            check_updates: true,
            install_updates: false,
        }
    }
}

impl Look {
    pub fn themes(&self) -> impl Iterator<Item = (&str, &Palette)> {
        let own = self.theme.own.iter().map(|o| (o.name.as_str(), &o.colors));
        THEMES.iter().map(|(name, palette)| (*name, palette)).chain(own)
    }

    /// The text colour sets by name, as they look on the chosen theme.
    pub fn texts(&self) -> Vec<(&str, Syntax)> {
        let theme = self.theme_colors();
        self.text.names().map(|name| (name, self.text_colors(name, &theme))).collect()
    }

    fn theme_colors(&self) -> Palette {
        self.themes().find(|t| t.0 == self.theme.name).map_or(DARK, |t| *t.1)
    }

    /// The chosen theme with the chosen text colours.
    pub fn palette(&self) -> Palette {
        let mut palette = self.theme_colors();
        palette.syntax = self.text_colors(&self.text.name, &palette);
        palette
    }

    fn text_colors(&self, name: &str, theme: &Palette) -> Syntax {
        if let Some(own) = self.text.own.iter().find(|o| o.name == name) {
            return own.colors;
        }
        TEXT_COLORS.iter().find(|t| t.name == name).map_or(theme.syntax, |t| t.on(theme.editor))
    }

    fn load(dir: &Path) -> Look {
        let mut look = Look {
            theme: Choice::load(dir),
            text: Choice::load(dir),
            ..Look::default()
        };
        let settings = std::fs::read_to_string(dir.join(SETTINGS)).unwrap_or_default();
        let values = read(&settings);
        if let Some(theme) = find(&values, "theme").filter(|name| look.theme.names().any(|n| n == *name)) {
            look.theme.name = theme.to_owned();
        }
        if let Some(text) = find(&values, "text_colors").filter(|name| look.text.names().any(|n| n == *name)) {
            look.text.name = text.to_owned();
        }
        let number = |key, max: u8| find(&values, key).and_then(|v| v.parse::<u8>().ok()).map(|v| v.min(max));
        if let Some(panel) = number("corners_panel", Corners::MAX_PANEL) {
            look.corners.panel = panel;
        }
        if let Some(control) = number("corners_control", Corners::MAX_CONTROL) {
            look.corners.control = control;
        }
        if let Some(size) = find(&values, "code_size").and_then(|v| v.parse().ok()) {
            look.code.size = fonts::tidy(size);
        }
        if let Some(height) = find(&values, "code_line_height").and_then(|v| v.parse().ok()) {
            look.code.line = fonts::tidy_line(height);
        }
        look.code.ligatures = find(&values, "code_ligatures") != Some("false");
        if let (Some(name), Some(file)) = (find(&values, "code_font"), find(&values, "code_font_file")) {
            look.code.font = Some(Font {
                name: name.to_owned(),
                file: file.into(),
                index: find(&values, "code_font_index").and_then(|v| v.parse().ok()).unwrap_or(0),
            });
        }
        look.indent_lines = find(&values, "indent_lines") != Some("false");
        look.format_on_save = find(&values, "format_on_save") == Some("true");
        look.fix_on_save = find(&values, "fix_on_save") == Some("true");
        look.check_updates = find(&values, "check_updates") != Some("false");
        look.install_updates = find(&values, "install_updates") == Some("true");
        look
    }

    /// Write what differs from `saved`.
    fn save(&self, saved: &Look, dir: &Path) -> std::io::Result<()> {
        self.theme.save(&saved.theme, dir)?;
        self.text.save(&saved.text, dir)?;
        let mut text = line("theme", &self.theme.name) + &line("text_colors", &self.text.name);
        text += &line("corners_panel", &self.corners.panel.to_string());
        text += &line("corners_control", &self.corners.control.to_string());
        text += &line("code_size", &self.code.size.to_string());
        text += &line("code_line_height", &self.code.line.to_string());
        text += &line("code_ligatures", &self.code.ligatures.to_string());
        if let Some(font) = &self.code.font {
            text += &line("code_font", &font.name);
            // Finding it by name again would slow down every start.
            text += &line("code_font_file", &font.file.to_string_lossy());
            text += &line("code_font_index", &font.index.to_string());
        }
        text += &line("indent_lines", &self.indent_lines.to_string());
        text += &line("format_on_save", &self.format_on_save.to_string());
        text += &line("fix_on_save", &self.fix_on_save.to_string());
        text += &line("check_updates", &self.check_updates.to_string());
        text += &line("install_updates", &self.install_updates.to_string());
        write(&dir.join(SETTINGS), &text)
    }
}

/// Keeps the look and its files in step.
pub struct Store {
    /// `None` keeps everything in memory.
    dir: Option<PathBuf>,
    saved: Look,
}

impl Store {
    /// The look from last time. `CODECRAFT_CONFIG` names another folder for the files. Developer
    /// captures without one neither read nor change the user's.
    pub fn open() -> (Store, Look) {
        let dir = std::env::var_os("CODECRAFT_CONFIG").map(|d| crate::whole(d.into()));
        let dir = dir.or_else(|| {
            if std::env::var_os("CODECRAFT_CAPTURE").is_some() {
                None
            } else {
                config_dir()
            }
        });
        Store::at(dir)
    }

    fn at(dir: Option<PathBuf>) -> (Store, Look) {
        let look = dir.as_deref().map(Look::load).unwrap_or_default();
        (Store { dir, saved: look.clone() }, look)
    }

    /// Write `look` when it changed. A failed write isn't tried again until the next change.
    pub fn sync(&mut self, look: &Look) -> std::io::Result<()> {
        if *look == self.saved {
            return Ok(());
        }
        let saved = std::mem::replace(&mut self.saved, look.clone());
        self.dir.as_deref().map_or(Ok(()), |dir| look.save(&saved, dir))
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }
}

const SETTINGS: &str = "appearance.toml";

/// `%APPDATA%\CodeCraft`, or `~/.config/codecraft` elsewhere.
fn config_dir() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        return Some(var("APPDATA")?.join("CodeCraft"));
    }
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("codecraft"))
}

/// Through a second file, so a crash never leaves half of one.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

fn line(key: &str, value: &str) -> String {
    format!("{key} = \"{value}\"\n")
}

fn read(text: &str) -> Vec<(&str, &str)> {
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
    lines
        .filter_map(|l| l.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim().trim_matches('"')))
        .collect()
}

fn find<'a>(values: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    values.iter().find(|v| v.0 == key).map(|v| v.1)
}

pub fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// `#RRGGBB`, also without the `#`.
pub fn parse_hex(text: &str) -> Option<Color32> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(Color32::from_rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("codecraft-look-{}", std::process::id()));
        let open = || Store::at(Some(dir.clone()));
        let (mut store, mut look) = open();
        assert_eq!(look, Look::default());
        look.theme.add("Ocean", look.palette());
        look.theme.add("My Ocean", look.palette());
        assert_eq!(look.theme.own.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["My Ocean", "My Ocean 2"]);
        look.theme.rename("dark");
        assert_eq!(look.theme.name, "dark 2", "built-in names are taken");
        look.theme.current().unwrap().colors.panel = Color32::from_rgb(1, 2, 250);
        look.text.add("Neon", look.text_colors("Neon", &DARK));
        look.text.add("Neon", DARK.syntax);
        look.text.rename("Café");
        look.text.current().unwrap().colors.keyword = Color32::from_rgb(9, 8, 7);
        look.corners = Corners { panel: 11, control: 3 };
        look.indent_lines = false;
        look.code = Code {
            font: Some(Font {
                name: "Some Mono".into(),
                file: r"C:\Fonts\some = mono.ttc".into(),
                index: 2,
            }),
            size: 15.5,
            line: 1.2,
            ligatures: false,
        };
        store.sync(&look).unwrap();
        assert_eq!(open().1, look);
        assert_eq!(look.palette().syntax.keyword, Color32::from_rgb(9, 8, 7));

        look.theme.delete();
        look.text.delete();
        store.sync(&look).unwrap();
        let again = open().1;
        assert_eq!((again.theme.own.len(), again.theme.name.as_str()), (1, "Dark"));
        assert_eq!((again.text.own.len(), again.text.name.as_str()), (1, MATCH_THEME));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hex_colours() {
        assert_eq!(parse_hex("#0a1B2c"), Some(Color32::from_rgb(10, 27, 44)));
        assert_eq!(parse_hex("0A1B2C").map(hex).as_deref(), Some("#0A1B2C"));
        assert_eq!(parse_hex("#é1234"), None);
        assert_eq!(parse_hex("#12345"), None);
    }
}
