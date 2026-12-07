//! What was open in a project folder, to show it again next time: files, views, carets and tool windows.
//! Every folder has a small text file for it in `sessions` in the settings folder.

use std::path::{Path, PathBuf};

use crate::history;
use crate::layout::Layout;

/// The caret and scroll position of a file in one view. Lines and columns are from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub view: usize,
    pub anchor: (usize, usize),
    pub head: (usize, usize),
    /// The line at the top, and how far it is scrolled sideways.
    pub top: usize,
    pub left: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// The open files in the order of their tabs, each with the view it was in last first.
    pub files: Vec<(PathBuf, Vec<Spot>)>,
    pub layout: Layout,
    /// The file in each view, as a place in `files`.
    pub views: Vec<usize>,
    /// The view with the keyboard.
    pub side: usize,
    /// Where the dividers are.
    pub split: (f32, f32),
    /// The tool windows that show.
    pub tools: Vec<String>,
}

impl Session {
    pub fn write(&self) -> String {
        let layout = Layout::ALL.iter().position(|l| l.0 == self.layout).unwrap_or_default();
        let mut out = format!("layout {layout} {} {} {}\n", self.side, self.split.0, self.split.1);
        for tool in &self.tools {
            out += &format!("tool {tool}\n");
        }
        for view in &self.views {
            out += &format!("view {view}\n");
        }
        for (path, spots) in &self.files {
            out += &format!("file {}\n", path.display());
            for s in spots {
                let ((a, b), (c, d)) = (s.anchor, s.head);
                out += &format!("spot {} {a} {b} {c} {d} {} {}\n", s.view, s.top, s.left);
            }
        }
        out
    }

    /// Read what `write` made. Lines that make no sense are left out.
    pub fn read(text: &str) -> Option<Session> {
        let mut session = Session::default();
        let mut found = false;
        for line in text.lines() {
            let Some((key, value)) = line.split_once(' ') else { continue };
            let n: Vec<f32> = value.split(' ').filter_map(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
            let whole: Vec<usize> = value.split(' ').map_while(|v| v.parse().ok()).collect();
            match (key, whole.as_slice()) {
                ("layout", [layout, side, ..]) => {
                    session.layout = Layout::ALL.get(*layout)?.0;
                    session.side = *side;
                    session.split = match n.as_slice() {
                        [_, _, x, y] => (x.clamp(0.2, 0.8), y.clamp(0.2, 0.8)),
                        _ => (0.5, 0.5),
                    };
                    found = true;
                }
                ("tool", _) => session.tools.push(value.to_owned()),
                // From before windows could be moved: project, outline, and one at the bottom.
                ("tools", _) => {
                    let parts: Vec<&str> = value.splitn(4, ' ').collect();
                    let names = ["Project", "Outline", parts.get(3).copied().unwrap_or_default()];
                    let shown = names.iter().zip(&parts).filter(|(_, on)| **on == "true");
                    session.tools.extend(shown.map(|(name, _)| (*name).to_owned()));
                }
                ("view", [view]) => session.views.push(*view),
                ("file", _) => session.files.push((PathBuf::from(value), Vec::new())),
                ("spot", [view, a, b, c, d, top, ..]) => {
                    if let Some((_, spots)) = session.files.last_mut() {
                        spots.push(Spot {
                            view: *view,
                            anchor: (*a, *b),
                            head: (*c, *d),
                            top: *top,
                            left: n.get(6).copied().unwrap_or_default().max(0.0),
                        });
                    }
                }
                _ => {}
            }
        }
        found.then_some(session)
    }
}

/// Where the sessions are kept, and what was last written there.
#[derive(Default)]
pub struct Store {
    /// `None` keeps nothing.
    dir: Option<PathBuf>,
    saved: String,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Store {
        Store { dir, ..Store::default() }
    }

    fn file(&self, root: &Path) -> Option<PathBuf> {
        file_for(self.dir.as_ref()?, root, "txt")
    }

    pub fn load(&mut self, root: &Path) -> Option<Session> {
        self.saved = std::fs::read_to_string(self.file(root)?).unwrap_or_default();
        Session::read(&self.saved)
    }

    /// Keep the session of `root`, when it changed.
    pub fn save(&mut self, root: &Path, session: &Session) -> std::io::Result<()> {
        let Some(file) = self.file(root) else { return Ok(()) };
        let text = session.write();
        if text == self.saved {
            return Ok(());
        }
        write_whole(&file, &text)?;
        self.saved = text;
        Ok(())
    }
}

/// The file in `dir` for a project folder. There is none without a folder.
pub fn file_for(dir: &Path, root: &Path, end: &str) -> Option<PathBuf> {
    // The same folder can be written in several ways.
    let root: PathBuf = root.components().collect();
    let name = root.to_string_lossy();
    let name = if cfg!(windows) { name.to_lowercase() } else { name.into_owned() };
    (!name.is_empty()).then(|| dir.join(format!("{:016x}.{end}", history::hash(&name))))
}

/// Write a file, with its folder. A crash halfway must not lose the old one.
pub fn write_whole(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = file.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let spot = |view, line| Spot {
            view,
            anchor: (line, 0),
            head: (line, 7),
            top: line / 2,
            left: 12.5,
        };
        Session {
            files: vec![("C:/my project/a b.ts".into(), vec![spot(1, 40), spot(0, 3)]), ("C:/c.py".into(), vec![])],
            layout: Layout::Two,
            views: vec![1, 0],
            side: 1,
            split: (0.25, 0.5),
            tools: vec!["Project".to_owned(), "Local history".to_owned()],
        }
    }

    #[test]
    fn a_session_comes_back_as_it_was() {
        assert_eq!(Session::read(&session().write()), Some(session()));
        assert_eq!(Session::read(""), None);
        assert_eq!(Session::read("layout 9 0 0.5 0.5"), None);
        assert_eq!(Session::read("layout 0 0 NaN 7\nspot 1 2").map(|s| s.split), Some((0.5, 0.5)));
    }

    #[test]
    fn tool_windows_come_back_from_older_files() {
        let tools = |text: &str| Session::read(text).map(|s| s.tools).unwrap_or_default();
        assert_eq!(tools("layout 0 0 0.5 0.5\ntools true false true Local history"), ["Project", "Local history"]);
        assert_eq!(tools("layout 0 0 0.5 0.5\ntools false true false Run"), ["Outline"]);
    }

    #[test]
    fn every_folder_has_its_own_session() {
        let dir = std::env::temp_dir().join(format!("codecraft-sessions-{}", std::process::id()));
        let mut store = Store::new(Some(dir.clone()));
        store.save(Path::new("one"), &session()).unwrap();
        store.save(Path::new(""), &Session::default()).unwrap();
        assert_eq!(Store::new(Some(dir.clone())).load(Path::new("one")), Some(session()));
        assert_eq!(store.load(Path::new("one/")), Some(session()));
        assert_eq!(store.load(Path::new("two")), None);
        assert_eq!(store.load(Path::new("")), None);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(Store::new(None).save(Path::new("one"), &session()).is_ok());
    }
}
