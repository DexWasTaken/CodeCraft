//! Text buffer for CodeCraft: rope storage, edits by character index, undo/redo,
//! and loading and saving files. Positions are character (not byte) indices.

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};

use ropey::Rope;

/// Files larger than this are refused instead of loaded into memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub enum TextError {
    Io(std::io::Error),
    NotUtf8,
    TooLarge(u64),
    OutOfRange,
    NoPath,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextError::Io(e) => write!(f, "{e}"),
            TextError::NotUtf8 => f.write_str("the file is not UTF-8 text"),
            TextError::TooLarge(n) => write!(f, "the file is too large to open ({} MB)", n / (1024 * 1024)),
            TextError::OutOfRange => f.write_str("the edit is outside the text"),
            TextError::NoPath => f.write_str("the buffer has no file to save to"),
        }
    }
}

impl std::error::Error for TextError {}

impl From<std::io::Error> for TextError {
    fn from(e: std::io::Error) -> Self {
        TextError::Io(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Edit {
    Insert { at: usize, text: String },
    Remove { at: usize, text: String },
}

impl Edit {
    fn inverse(&self) -> Edit {
        match self {
            Edit::Insert { at, text } => Edit::Remove { at: *at, text: text.clone() },
            Edit::Remove { at, text } => Edit::Insert { at: *at, text: text.clone() },
        }
    }
}

/// An editable text document, optionally backed by a file.
#[derive(Debug, Default)]
pub struct Buffer {
    rope: Rope,
    path: Option<PathBuf>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    modified: bool,
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        Buffer {
            rope: Rope::from_str(text),
            ..Default::default()
        }
    }

    /// Load a UTF-8 file. Refuses files over [`MAX_FILE_BYTES`] and non-UTF-8 content.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TextError> {
        let path = path.as_ref();
        let size = std::fs::metadata(path)?.len();
        if size > MAX_FILE_BYTES {
            return Err(TextError::TooLarge(size));
        }
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8(bytes).map_err(|_| TextError::NotUtf8)?;
        Ok(Buffer {
            rope: Rope::from_str(&text),
            path: Some(path.to_path_buf()),
            ..Default::default()
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn is_modified(&self) -> bool {
        self.modified
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Number of lines; an empty buffer has one empty line.
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Line `index` without its line ending (`\n` or `\r\n`), or `None` past the end.
    pub fn line(&self, index: usize) -> Option<String> {
        let line = self.rope.get_line(index)?;
        let mut text = line.to_string();
        if text.ends_with('\n') {
            text.pop();
            if text.ends_with('\r') {
                text.pop();
            }
        }
        Some(text)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn insert(&mut self, at: usize, text: &str) -> Result<(), TextError> {
        if text.is_empty() {
            return Ok(());
        }
        let edit = Edit::Insert { at, text: text.to_owned() };
        self.apply(&edit)?;
        self.undo.push(edit);
        self.redo.clear();
        Ok(())
    }

    pub fn remove(&mut self, range: Range<usize>) -> Result<(), TextError> {
        if range.start > range.end || range.end > self.rope.len_chars() {
            return Err(TextError::OutOfRange);
        }
        if range.is_empty() {
            return Ok(());
        }
        let text = self.rope.slice(range.clone()).to_string();
        let edit = Edit::Remove { at: range.start, text };
        self.apply(&edit)?;
        self.undo.push(edit);
        self.redo.clear();
        Ok(())
    }

    /// Undo the last edit. Returns whether anything changed.
    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.undo.pop() else { return false };
        if self.apply(&edit.inverse()).is_err() {
            return false;
        }
        self.redo.push(edit);
        true
    }

    /// Redo the last undone edit. Returns whether anything changed.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else { return false };
        if self.apply(&edit).is_err() {
            return false;
        }
        self.undo.push(edit);
        true
    }

    pub fn save(&mut self) -> Result<(), TextError> {
        let path = self.path.clone().ok_or(TextError::NoPath)?;
        self.save_as(path)
    }

    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> Result<(), TextError> {
        let path = path.into();
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        self.rope.write_to(&mut file)?;
        std::io::Write::flush(&mut file)?;
        self.path = Some(path);
        self.modified = false;
        Ok(())
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), TextError> {
        match edit {
            Edit::Insert { at, text } => {
                if *at > self.rope.len_chars() {
                    return Err(TextError::OutOfRange);
                }
                self.rope.insert(*at, text);
            }
            Edit::Remove { at, text } => {
                let end = at + text.chars().count();
                if end > self.rope.len_chars() {
                    return Err(TextError::OutOfRange);
                }
                self.rope.remove(*at..end);
            }
        }
        self.modified = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_restore_each_state() {
        let mut b = Buffer::from_text("hello world");
        b.insert(5, ",").unwrap();
        b.remove(6..12).unwrap();
        assert_eq!(b.text(), "hello,");
        assert!(b.undo());
        assert_eq!(b.text(), "hello, world");
        assert!(b.undo());
        assert_eq!(b.text(), "hello world");
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!(b.text(), "hello, world");
    }

    #[test]
    fn a_new_edit_drops_the_redo_history() {
        let mut b = Buffer::from_text("ab");
        b.insert(2, "c").unwrap();
        b.undo();
        b.insert(0, "x").unwrap();
        assert!(!b.redo());
        assert_eq!(b.text(), "xab");
    }

    #[test]
    fn edits_outside_the_text_are_refused_and_change_nothing() {
        let mut b = Buffer::from_text("abc");
        assert!(matches!(b.insert(4, "x"), Err(TextError::OutOfRange)));
        assert!(matches!(b.remove(2..9), Err(TextError::OutOfRange)));
        assert_eq!(b.text(), "abc");
        assert!(!b.is_modified());
    }

    #[test]
    fn lines_come_back_without_their_line_endings() {
        let b = Buffer::from_text("one\r\ntwo\nthree");
        assert_eq!(b.line(0).as_deref(), Some("one"));
        assert_eq!(b.line(1).as_deref(), Some("two"));
        assert_eq!(b.line(2).as_deref(), Some("three"));
        assert_eq!(b.line(3), None);
    }

    #[test]
    fn save_and_open_round_trip_and_clear_modified() {
        let path = std::env::temp_dir().join(format!("codecraft-text-{}.txt", std::process::id()));
        let mut b = Buffer::from_text("é\r\nz");
        b.insert(0, "ä").unwrap();
        assert!(b.is_modified());
        b.save_as(&path).unwrap();
        assert!(!b.is_modified());
        let back = Buffer::open(&path).unwrap();
        assert_eq!(back.text(), b.text());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn non_utf8_files_are_refused() {
        let path = std::env::temp_dir().join(format!("codecraft-bin-{}.bin", std::process::id()));
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(Buffer::open(&path), Err(TextError::NotUtf8)));
        std::fs::remove_file(&path).unwrap();
    }
}
