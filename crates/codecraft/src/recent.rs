//! The folders opened before, kept in `folders.txt` in the settings folder.

use std::path::{Path, PathBuf};

const FILE: &str = "folders.txt";
const MOST: usize = 10;

#[derive(Default)]
pub struct Recent {
    /// The settings folder. `None` keeps everything in memory.
    dir: Option<PathBuf>,
    /// The latest first.
    pub list: Vec<PathBuf>,
    /// The folder to start with next time, unless it was closed.
    pub last: Option<PathBuf>,
}

impl Recent {
    pub fn load(dir: Option<PathBuf>) -> Recent {
        let mut recent = Recent { dir, ..Recent::default() };
        recent.read();
        recent
    }

    /// Other windows write the file too.
    fn read(&mut self) {
        let Some(text) = self.dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok()) else {
            return;
        };
        let all = |key: &str| text.lines().filter_map(|l| l.strip_prefix(key)).map(PathBuf::from).collect::<Vec<_>>();
        self.list = all("folder ");
        self.last = all("last ").pop();
    }

    fn write(&self) -> std::io::Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let last = self.last.iter().map(|f| format!("last {}\n", f.display()));
        let list = self.list.iter().map(|f| format!("folder {}\n", f.display()));
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(FILE), last.chain(list).collect::<String>())
    }

    /// `folder` was opened. An empty path means that the folder was closed.
    pub fn opened(&mut self, folder: &Path) -> std::io::Result<()> {
        self.read();
        self.last = None;
        if !folder.as_os_str().is_empty() {
            self.list.retain(|f| f != folder);
            self.list.insert(0, folder.to_path_buf());
            self.list.truncate(MOST);
            self.last = Some(folder.to_path_buf());
        }
        self.write()
    }

    /// Put `folder` on the list without opening it.
    pub fn add(&mut self, folder: &Path) -> std::io::Result<()> {
        self.read();
        self.list.retain(|f| f != folder);
        self.list.insert(0, folder.to_path_buf());
        self.list.truncate(MOST);
        self.write()
    }

    /// Take `folder` off the list.
    pub fn forget(&mut self, folder: &Path) -> std::io::Result<()> {
        self.read();
        self.list.retain(|f| f != folder);
        self.last.take_if(|l| l == folder);
        self.write()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_remembered() {
        let dir = std::env::temp_dir().join(format!("codecraft-folders-{}", std::process::id()));
        let open = || Recent::load(Some(dir.clone()));
        let (a, b) = (PathBuf::from("a b"), PathBuf::from("c"));
        let mut one = open();
        let mut two = open();
        one.opened(&a).unwrap();
        two.opened(&b).unwrap();
        one.opened(&a).unwrap();
        assert_eq!((open().list, open().last), (vec![a.clone(), b.clone()], Some(a.clone())));
        two.opened(Path::new("")).unwrap();
        assert_eq!((open().list.len(), open().last), (2, None));
        one.forget(&a).unwrap();
        assert_eq!(open().list, [b]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
