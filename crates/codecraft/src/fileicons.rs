//! The icons of files and folders: found from the name of the file, then from its extension, and drawn in their own colours.

mod table;

use egui::{Pos2, Rect, Ui, Vec2};

/// Plain icons, for what has no icon of its own.
const FILE: &str = "file";
const FOLDER: &str = "folder";
const FOLDER_OPEN: &str = "folder-open";

/// What an icon is looked up for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    OpenFolder,
}

/// The icon for a file or folder `name`, in the drawing for light or dark themes. Upper and lower case count the same.
/// A whole file name such as `package.json` comes first, then the extension, the longest one first (`d.ts` before `ts`).
pub fn lookup(name: &str, kind: Kind, light: bool) -> &'static str {
    let name = name.to_ascii_lowercase();
    match kind {
        Kind::File => {
            let icon = find_name(&name).or_else(|| find_extension(&name)).unwrap_or(FILE);
            if light { lighter(icon) } else { icon }
        }
        Kind::Folder => folder(&name).map_or(FOLDER, |f| f.1),
        Kind::OpenFolder => folder(&name).map_or(FOLDER_OPEN, |f| f.2),
    }
}

fn find_name(name: &str) -> Option<&'static str> {
    let i = table::NAMES.binary_search_by_key(&name, |e| e.0).ok()?;
    Some(table::NAMES[i].1)
}

/// The icon of the longest extension in `name`: for `a.test.ts` first `test.ts`, then `ts`.
fn find_extension(name: &str) -> Option<&'static str> {
    name.match_indices('.').find_map(|(dot, _)| {
        let extension = &name[dot + 1..];
        let i = table::EXTENSIONS.binary_search_by_key(&extension, |e| e.0).ok()?;
        Some(table::EXTENSIONS[i].1)
    })
}

fn folder(name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let i = table::FOLDERS.binary_search_by_key(&name, |e| e.0).ok()?;
    table::FOLDERS.get(i)
}

/// The drawing of `icon` for light themes, when it has one.
fn lighter(icon: &'static str) -> &'static str {
    match table::LIGHT.binary_search_by_key(&icon, |e| e.0) {
        Ok(i) => table::LIGHT[i].1,
        Err(_) => icon,
    }
}

fn source(icon: &str) -> Option<egui::ImageSource<'static>> {
    let i = table::ICONS.binary_search_by_key(&icon, |e| e.0).ok()?;
    let (_, uri, bytes) = table::ICONS[i];
    Some(egui::ImageSource::Bytes {
        uri: uri.into(),
        bytes: bytes.into(),
    })
}

/// Paint a picture that isn't one of ours, known as `uri`.
pub fn paint_svg(ui: &Ui, uri: &'static str, svg: &'static [u8], center: Pos2, size: f32) {
    let source = egui::ImageSource::Bytes {
        uri: uri.into(),
        bytes: svg.into(),
    };
    egui::Image::new(source).paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

/// Paint `icon` (a name from [`lookup`]) centred on `center`, `size` points wide, in its own colours.
pub fn paint(ui: &Ui, icon: &str, center: Pos2, size: f32) {
    if let Some(source) = source(icon) {
        egui::Image::new(source).paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> &'static str {
        lookup(name, Kind::File, false)
    }

    #[test]
    fn common_languages_get_their_own_icon() {
        assert_eq!(file("main.py"), "python");
        assert_eq!(file("app.js"), "javascript");
        assert_eq!(file("lib.rs"), "rust");
        assert_eq!(file("Main.java"), "java");
        assert_eq!(file("song.mp3"), "audio");
        assert_eq!(file("photo.png"), "image");
    }

    #[test]
    fn typescript_and_its_react_files_differ() {
        assert_eq!(file("index.ts"), "typescript");
        assert_eq!(file("view.tsx"), "react_ts");
    }

    #[test]
    fn a_whole_file_name_wins_over_its_extension() {
        assert_eq!(file("package.json"), "nodejs");
        assert_eq!(file("Dockerfile"), "docker");
        assert_eq!(file(".gitignore"), "git");
        assert_ne!(file("package.json"), file("data.json"));
    }

    #[test]
    fn the_longest_extension_wins() {
        assert_eq!(file("types.d.ts"), "typescript-def");
        assert_eq!(file("app.test.ts"), "test-ts");
        assert_ne!(file("app.test.ts"), file("app.ts"));
    }

    #[test]
    fn upper_case_names_are_found_too() {
        assert_eq!(file("README.MD"), file("readme.md"));
        assert_eq!(file("MAIN.PY"), "python");
    }

    #[test]
    fn unknown_files_and_names_without_extension_get_the_plain_file() {
        assert_eq!(file("notes.zzzz"), FILE);
        assert_eq!(file("whatever"), FILE);
        assert_eq!(file(""), FILE);
    }

    #[test]
    fn folders_have_a_closed_and_an_open_icon() {
        assert_eq!(lookup("src", Kind::Folder, false), "folder-src");
        assert_eq!(lookup("src", Kind::OpenFolder, false), "folder-src-open");
        assert_eq!(lookup("node_modules", Kind::Folder, false), "folder-node");
        assert_eq!(lookup("SRC", Kind::Folder, false), "folder-src");
    }

    #[test]
    fn unknown_folders_get_the_plain_folder() {
        assert_eq!(lookup("my stuff", Kind::Folder, false), FOLDER);
        assert_eq!(lookup("my stuff", Kind::OpenFolder, false), FOLDER_OPEN);
    }

    #[test]
    fn light_themes_get_the_light_drawing_where_there_is_one() {
        assert_eq!(lookup("a.toml", Kind::File, false), "toml");
        assert_eq!(lookup("a.toml", Kind::File, true), "toml_light");
        assert_eq!(lookup("a.py", Kind::File, true), "python");
    }

    #[test]
    fn every_icon_in_the_tables_exists() {
        let known = |name: &str| table::ICONS.binary_search_by_key(&name, |e| e.0).is_ok();
        for (key, icon) in table::NAMES.iter().chain(table::EXTENSIONS).chain(table::LIGHT) {
            assert!(known(icon), "{key} points at {icon}, which is missing");
        }
        for (key, closed, open) in table::FOLDERS {
            assert!(known(closed) && known(open), "{key} points at {closed} or {open}, which is missing");
        }
        assert!(known(FILE) && known(FOLDER) && known(FOLDER_OPEN));
    }

    #[test]
    fn the_tables_are_sorted_so_that_they_can_be_searched() {
        fn sorted<T>(rows: &[T], key: impl Fn(&T) -> &str) -> bool {
            rows.windows(2).all(|w| key(&w[0]) < key(&w[1]))
        }
        assert!(sorted(table::NAMES, |e| e.0));
        assert!(sorted(table::EXTENSIONS, |e| e.0));
        assert!(sorted(table::FOLDERS, |e| e.0));
        assert!(sorted(table::LIGHT, |e| e.0));
        assert!(sorted(table::ICONS, |e| e.0));
    }

    #[test]
    fn every_icon_can_be_loaded() {
        assert!(table::ICONS.iter().all(|(name, ..)| source(name).is_some()));
        assert!(source("no such icon").is_none());
    }
}
