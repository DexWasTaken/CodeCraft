//! The fonts of the window, and the font and size the user picked for code.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};

use egui::{FontData, FontDefinitions, FontFamily};
use fontique::{Collection, CollectionOptions, FontStyle, FontWeight, FontWidth, SourceKind};
use skrifa::MetadataProvider;

use crate::{cells, icons};

/// The code font of CodeCraft itself, when Windows has it.
pub const STANDARD: &str = "Cascadia Code";
pub const SIZE: f32 = 13.5;
pub const MIN_SIZE: f32 = 8.0;
pub const MAX_SIZE: f32 = 28.0;
/// In heights of the letters, which makes lines 22 px high at the standard size.
pub const LINE: f32 = 1.4;
pub const MIN_LINE: f32 = 1.0;
pub const MAX_LINE: f32 = 2.5;
/// How high most code fonts are at size 1.
const LETTERS: f32 = 22.0 / SIZE / LINE;

/// An installed font in which every character is as wide as the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub name: String,
    pub file: PathBuf,
    /// Its place in a file with several fonts.
    pub index: u32,
}

/// What code is written in.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    /// `None` is the standard one.
    pub font: Option<Font>,
    pub size: f32,
    /// How far lines are apart, in heights of the letters.
    pub line: f32,
    /// Draw signs such as => as one, when the font can.
    pub ligatures: bool,
}

impl Default for Code {
    fn default() -> Code {
        Code {
            font: None,
            size: SIZE,
            line: LINE,
            ligatures: true,
        }
    }
}

/// The size and line height in use, as bits. Kept here as places without a window to ask need them too.
static NOW: AtomicU32 = AtomicU32::new(SIZE.to_bits());
static NOW_LINE: AtomicU32 = AtomicU32::new(LINE.to_bits());

pub fn size() -> f32 {
    f32::from_bits(NOW.load(Ordering::Relaxed))
}

/// `length` at the standard size, as long as it has to be at the size in use.
pub fn scaled(length: f32) -> f32 {
    (length * size() / SIZE).round()
}

/// The height of a line of code.
pub fn line_h() -> f32 {
    (size() * LETTERS * f32::from_bits(NOW_LINE.load(Ordering::Relaxed))).round()
}

/// To the nearest half, within what is allowed.
pub fn tidy(size: f32) -> f32 {
    if size.is_finite() {
        ((size * 2.0).round() / 2.0).clamp(MIN_SIZE, MAX_SIZE)
    } else {
        SIZE
    }
}

/// To the nearest tenth, within what is allowed.
pub fn tidy_line(line: f32) -> f32 {
    if line.is_finite() {
        ((line * 10.0).round() / 10.0).clamp(MIN_LINE, MAX_LINE)
    } else {
        LINE
    }
}

pub fn set_size(code: &Code) {
    NOW.store(tidy(code.size).to_bits(), Ordering::Relaxed);
    NOW_LINE.store(tidy_line(code.line).to_bits(), Ordering::Relaxed);
}

/// Segoe UI (regular and semibold) and Cascadia Code from the system when present; otherwise egui's
/// defaults. The user's font goes before Cascadia Code, unless its file is gone or broken.
pub fn install(ctx: &egui::Context, code: &Code) {
    let mut fonts = FontDefinitions::default();
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.insert(FontFamily::Name(icons::SEMIBOLD.into()), proportional);
    let terminal = FontFamily::Name(cells::FAMILY.into());
    let mut add = |name: &str, data: FontData, family: &FontFamily| {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        fonts.families.entry(family.clone()).or_default().insert(0, name.to_owned());
    };
    if let Some(dir) = std::env::var_os("WINDIR").map(|w| PathBuf::from(w).join("Fonts")) {
        for (name, file, family) in [
            ("segoe-ui", "segoeui.ttf", &FontFamily::Proportional),
            ("segoe-ui-semibold", "seguisb.ttf", &FontFamily::Name(icons::SEMIBOLD.into())),
            ("cascadia-code", "CascadiaCode.ttf", &FontFamily::Monospace),
            ("cascadia-mono", "CascadiaMono.ttf", &terminal),
        ] {
            if let Ok(mut bytes) = std::fs::read(dir.join(file)) {
                if *family == FontFamily::Monospace && !code.ligatures {
                    unjoin(&mut bytes, 0);
                }
                add(name, FontData::from_owned(bytes), family);
            }
        }
    }
    if let Some((font, bytes)) = code.font.as_ref().and_then(|f| Some((f, read(f)?))) {
        let mut apart = bytes.clone();
        unjoin(&mut apart, font.index);
        let editor = if code.ligatures { bytes } else { apart.clone() };
        add("picked", picked(editor, font.index), &FontFamily::Monospace);
        add("picked-terminal", picked(apart, font.index), &terminal);
    }
    let code = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let all = fonts.families.entry(terminal).or_default();
    for name in code {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    ctx.set_fonts(fonts);
}

/// egui stops the app on a broken font, so it is looked at first.
fn read(font: &Font) -> Option<Vec<u8>> {
    std::fs::read(&font.file).ok().filter(|bytes| is_even(bytes, font.index))
}

fn picked(bytes: Vec<u8>, index: u32) -> FontData {
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    // Some fonts with a weight to choose start out thin.
    data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", 400.0)]);
    data
}

/// Keep a font from drawing several signs as one. egui has no setting for that, so this hides the table
/// that says how. The new name keeps the tables in order.
fn unjoin(bytes: &mut [u8], index: u32) {
    let number = |bytes: &[u8], at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let start = if bytes.starts_with(b"ttcf") {
        number(bytes, 12 + index as usize * 4)
    } else {
        Some(0)
    };
    // The number of tables is in the upper half.
    let Some((start, count)) = start.and_then(|s| Some((s, number(bytes, s + 4)? >> 16))) else {
        return;
    };
    for at in (0..count).map(|n| start + 12 + n * 16) {
        if let Some(name) = bytes.get_mut(at..at + 4).filter(|name| *name == b"GSUB") {
            name.copy_from_slice(b"GSUA");
        }
    }
}

/// Whether a font has letters, and all of them are equally wide.
fn is_even(bytes: &[u8], index: u32) -> bool {
    let Ok(font) = skrifa::FontRef::from_index(bytes, index) else {
        return false;
    };
    let chars = font.charmap();
    let metrics = font.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default());
    let width = |c: char| chars.map(c).and_then(|glyph| metrics.advance_width(glyph)).filter(|w| *w > 0.0);
    let first = width('0');
    first.is_some() && "ilmW.{=".chars().all(|c| width(c) == first)
}

/// The installed fonts for code, by name.
fn find() -> Vec<Font> {
    let mut all = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let names: Vec<String> = all.family_names().map(str::to_owned).collect();
    let mut found: Vec<Font> = names
        .into_iter()
        .filter_map(|name| {
            let family = all.family_by_name(&name)?;
            let font = family.match_font(FontWidth::NORMAL, FontStyle::Normal, FontWeight::NORMAL, false)?;
            let SourceKind::Path(file) = font.source().kind() else {
                return None;
            };
            let even = is_even(font.load(None)?.as_ref(), font.index());
            // Such names can't be kept in the settings file.
            let fits = !name.contains(['"', '\n']);
            (even && fits).then(|| Font {
                name,
                file: Path::to_path_buf(file),
                index: font.index(),
            })
        })
        .collect();
    found.sort_by_key(|f| f.name.to_lowercase());
    found.dedup_by(|a, b| a.name == b.name);
    found
}

/// The installed fonts, looked up in the background.
#[derive(Default)]
pub struct List {
    found: Option<Vec<Font>>,
    rx: Option<mpsc::Receiver<Vec<Font>>>,
}

impl List {
    /// `None` while still looking. The first call starts that.
    pub fn get(&mut self, ctx: &egui::Context) -> Option<&[Font]> {
        if self.found.is_none() {
            let rx = self.rx.get_or_insert_with(|| {
                let (tx, rx) = mpsc::channel();
                let ctx = ctx.clone();
                codecraft_text::background::run(move || {
                    let _ = tx.send(find());
                    ctx.request_repaint();
                });
                rx
            });
            self.found = match rx.try_recv() {
                Ok(found) => Some(found),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Vec::new()),
            };
        }
        self.found.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_go_by_halves_and_stay_in_range() {
        assert_eq!([13.5, 13.3, 2.0, 400.0, f32::NAN].map(tidy), [13.5, 13.5, MIN_SIZE, MAX_SIZE, SIZE]);
    }

    #[test]
    fn lines_are_as_high_as_before_until_that_is_changed() {
        assert_eq!(line_h(), 22.0);
        assert_eq!([1.4, 1.24, 0.1, 9.0, f32::NAN].map(tidy_line), [1.4, 1.2, MIN_LINE, MAX_LINE, LINE]);
    }

    #[test]
    fn a_font_without_ligatures_still_works() {
        let fonts = FontDefinitions::default();
        let mut bytes = fonts.font_data["Hack"].bytes().to_vec();
        let has = |bytes: &[u8]| skrifa::raw::TableProvider::gsub(&skrifa::FontRef::new(bytes).unwrap()).is_ok();
        assert!(has(&bytes));
        unjoin(&mut bytes, 0);
        assert!(!has(&bytes) && is_even(&bytes, 0));
        unjoin(&mut b"ttcf".to_vec(), 7);
        unjoin(&mut [], 0);
    }

    #[test]
    fn only_fonts_with_equally_wide_letters_are_for_code() {
        let fonts = FontDefinitions::default();
        let even = |name: &str| is_even(fonts.font_data[name].bytes(), 0);
        assert!(even("Hack"));
        assert!(!even("Ubuntu-Light"));
        assert!(!is_even(b"not a font", 0));
    }

    #[test]
    fn a_font_that_is_gone_is_left_out() {
        let font = Font {
            name: "Gone".into(),
            file: "/none/gone.ttf".into(),
            index: 0,
        };
        assert!(read(&font).is_none());
    }
}
