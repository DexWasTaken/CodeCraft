//! All breakpoints of a project, also in files that aren't open. Every folder has a small text file for them
//! in `breakpoints` in the settings folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::session::{file_for, write_whole};

#[derive(Default)]
pub struct Breakpoints {
    /// `None` keeps nothing.
    file: Option<PathBuf>,
    /// Lines from 0. There are no files without any.
    all: BTreeMap<PathBuf, BTreeSet<usize>>,
    changed: bool,
}

impl Breakpoints {
    pub fn load(dir: Option<&Path>, root: &Path) -> Breakpoints {
        let file = dir.and_then(|d| file_for(&d.join("breakpoints"), root, "txt"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut all: BTreeMap<PathBuf, BTreeSet<usize>> = BTreeMap::new();
        for (line, path) in text.lines().filter_map(|l| l.split_once(' ')) {
            if let Ok(line) = line.parse() {
                all.entry(path.into()).or_default().insert(line);
            }
        }
        Breakpoints { file, all, changed: false }
    }

    pub fn of(&self, path: &Path) -> BTreeSet<usize> {
        self.all.get(path).cloned().unwrap_or_default()
    }

    /// Take over what an open file has.
    pub fn set(&mut self, path: &Path, lines: &BTreeSet<usize>) {
        if self.all.get(path).map_or(lines.is_empty(), |l| l == lines) {
            return;
        }
        self.changed = true;
        if lines.is_empty() {
            self.all.remove(path);
        } else {
            self.all.insert(path.to_path_buf(), lines.clone());
        }
    }

    /// Those in files that are still there.
    pub fn for_run(&self) -> BTreeMap<PathBuf, Vec<usize>> {
        let there = self.all.iter().filter(|f| f.0.is_file());
        there.map(|(path, lines)| (path.clone(), lines.iter().copied().collect())).collect()
    }

    /// Keep them, when something changed.
    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(file) = self.file.as_ref().filter(|_| std::mem::take(&mut self.changed)) else {
            return Ok(());
        };
        let lines = self
            .all
            .iter()
            .flat_map(|(path, lines)| lines.iter().map(move |l| format!("{l} {}\n", path.display())));
        write_whole(file, &lines.collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoints_come_back_for_their_folder() {
        let dir = std::env::temp_dir().join(format!("codecraft-breakpoints-{}", std::process::id()));
        let (one, two) = (Path::new("C:/my project/a b.py"), Path::new("C:/c.py"));
        let mut all = Breakpoints::load(Some(&dir), Path::new("one"));
        all.set(one, &BTreeSet::from([4, 11]));
        all.set(two, &BTreeSet::from([0]));
        all.set(two, &BTreeSet::new());
        all.save().unwrap();
        let back = Breakpoints::load(Some(&dir), Path::new("one"));
        assert_eq!((back.of(one), back.of(two)), (BTreeSet::from([4, 11]), BTreeSet::new()));
        assert!(back.for_run().is_empty(), "the file isn't there");
        assert!(Breakpoints::load(Some(&dir), Path::new("other")).all.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
