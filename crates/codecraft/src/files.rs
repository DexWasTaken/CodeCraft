//! Moving, copying and counting files and folders for the project tree. Nothing here replaces what is there.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Counting a folder stops here.
pub const MOST: usize = 100_000;

/// `path` as it is after `old` became `new`. `None` when it isn't `old` or in it.
pub fn follow(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    // Joining nothing would add a separator.
    Some(if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) })
}

/// Something is there, also a link that points nowhere.
pub fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The same name in other letters, which Windows takes for the same file.
fn only_case(from: &Path, to: &Path) -> bool {
    let low = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    from.parent() == to.parent() && low(from) == low(to) && from.canonicalize().ok() == to.canonicalize().ok()
}

/// Something other than `from` is in the way at `to`.
pub fn taken(from: &Path, to: &Path) -> bool {
    exists(to) && !only_case(from, to)
}

/// `path` is `folder` or somewhere in it, however either is written.
pub fn within(folder: &Path, path: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    path.starts_with(folder) || real(path).starts_with(real(folder))
}

/// Give a file or folder another name or place. `to` must be free.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    if taken(from, to) {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

/// Copy a file or folder to `to`, which must not be there yet. Links aren't followed: returns how many
/// were left out.
pub fn copy(from: &Path, to: &Path) -> Result<usize> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        return Err(Error::other("a link can't be copied"));
    }
    if !kind.is_dir() {
        // Takes the name first, as `fs::copy` alone would replace what is there.
        std::fs::File::create_new(to)?;
        return std::fs::copy(from, to).map(|_| 0).inspect_err(|_| {
            // Only the empty file that was just made.
            let _ = std::fs::remove_file(to);
        });
    }
    if to.parent().is_some_and(|p| within(from, p)) {
        return Err(Error::other("a folder can't go into itself"));
    }
    std::fs::create_dir(to)?;
    let mut left = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            left += 1;
        } else {
            left += copy(&entry.path(), &to.join(entry.file_name()))?;
        }
    }
    Ok(left)
}

/// How many files and folders are in a folder. Links count as files and aren't followed.
pub fn count(folder: &Path) -> (usize, usize) {
    let (mut files, mut folders) = (0, 0);
    let mut left = vec![folder.to_path_buf()];
    while let Some(next) = left.pop().filter(|_| files + folders < MOST) {
        for entry in std::fs::read_dir(next).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders += 1;
                left.push(entry.path());
            } else {
                files += 1;
            }
        }
    }
    (files, folders)
}

/// A name that is free in `folder` for a copy: `user copy.py`, `user copy 2.py`.
pub fn free_name(folder: &Path, name: &str, dir: bool) -> String {
    let split = name.rfind('.').filter(|at| *at > 0 && !dir).unwrap_or(name.len());
    let (stem, end) = name.split_at(split);
    let with = |n: usize| match n {
        1 => format!("{stem} copy{end}"),
        n => format!("{stem} copy {n}{end}"),
    };
    let free = (1..1000).map(with).find(|n| !exists(&folder.join(n)));
    free.unwrap_or_else(|| name.to_owned())
}

/// Show a file or folder in Explorer, selected in the folder it is in. With `inside`, show what is in it.
#[cfg(windows)]
pub fn show_in_explorer(path: &Path, inside: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer reads its command line its own way, so it is written as it expects.
    let select = if inside { "" } else { "/select," };
    let mut explorer = std::process::Command::new("explorer.exe");
    explorer.raw_arg(format!("{select}\"{}\"", path.display())).spawn().map(drop)
}

#[cfg(not(windows))]
pub fn show_in_explorer(path: &Path, inside: bool) -> Result<()> {
    let folder = path.parent().filter(|_| !inside).unwrap_or(path);
    std::process::Command::new("xdg-open").arg(folder).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("codecraft-files-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn what_is_in_a_moved_folder_follows_it() {
        let (old, new) = (Path::new("p").join("a"), Path::new("p").join("b"));
        assert_eq!(follow(&old, &old, &new), Some(new.clone()));
        assert_eq!(follow(&old.join("x").join("y.py"), &old, &new), Some(new.join("x").join("y.py")));
        assert_eq!(follow(&Path::new("p").join("ab"), &old, &new), None);
    }

    #[test]
    fn renaming_and_copying_never_replace_what_is_there() {
        let root = folder("replace");
        let (one, two) = (root.join("one.txt"), root.join("two.txt"));
        std::fs::write(&one, "1").unwrap();
        std::fs::write(&two, "2").unwrap();
        assert_eq!(rename(&one, &two).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(copy(&one, &two).unwrap_err().kind(), ErrorKind::AlreadyExists);
        std::fs::create_dir(root.join("dir")).unwrap();
        assert!(copy(&one, &root.join("dir")).is_err());
        assert!(rename(&one, &root.join("dir")).is_err());
        assert_eq!(
            (std::fs::read_to_string(&one).unwrap(), std::fs::read_to_string(&two).unwrap()),
            ("1".into(), "2".into())
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_name_can_change_only_its_letters() {
        let root = folder("case");
        std::fs::write(root.join("a.txt"), "x").unwrap();
        rename(&root.join("a.txt"), &root.join("A.txt")).unwrap();
        let names: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["A.txt"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_is_copied_whole_but_not_into_itself() {
        let root = folder("copy");
        let from = root.join("from");
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("sub").join("a.txt"), "a").unwrap();
        std::fs::write(from.join("b.txt"), "b").unwrap();
        assert_eq!(count(&from), (2, 1));
        assert_eq!(copy(&from, &root.join("to")).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(root.join("to").join("sub").join("a.txt")).unwrap(), "a");
        assert!(copy(&from, &from.join("sub").join("again")).is_err());
        assert!(!from.join("sub").join("again").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_copy_gets_a_free_name_with_the_same_ending() {
        let root = folder("names");
        assert_eq!(free_name(&root, "user.test.py", false), "user.test copy.py");
        assert_eq!(free_name(&root, ".env", false), ".env copy");
        assert_eq!(free_name(&root, "v1.2", true), "v1.2 copy");
        std::fs::write(root.join("a copy.py"), "").unwrap();
        assert_eq!(free_name(&root, "a.py", false), "a copy 2.py");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
