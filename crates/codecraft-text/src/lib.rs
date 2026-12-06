//! Text buffer for CodeCraft: rope storage, edits by character index, grouped undo/redo that
//! remembers the selection around each step, and loading and saving files.
//! Positions are character (not byte) indices.

pub mod cursor;
pub mod ops;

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

/// A selection: `anchor` stays put while `head` (the caret) moves. Empty when they are equal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Selection {
        Selection { anchor: at, head: at }
    }

    pub fn new(anchor: usize, head: usize) -> Selection {
        Selection { anchor, head }
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// What an edit was, so that runs of typing or deleting undo as one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Deleting,
    Other,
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

    /// The first line the edit touches, and how many lines it adds (negative: removes).
    fn lines(&self, rope: &Rope) -> (usize, isize) {
        match self {
            Edit::Insert { at, text } => (rope.char_to_line((*at).min(rope.len_chars())), newlines(text) as isize),
            Edit::Remove { at, text } => (rope.char_to_line((*at).min(rope.len_chars())), -(newlines(text) as isize)),
        }
    }
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

/// One undo step: the edits in order and the selection before and after them.
#[derive(Debug)]
struct Group {
    id: u64,
    kind: EditKind,
    edits: Vec<Edit>,
    before: Selection,
    after: Selection,
}

/// Where a change landed, in lines, so views can update what they cache per line.
/// Lines `first..first + removed` were replaced by `first..first + added`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub removed: usize,
    pub added: usize,
}

/// An editable text document, optionally backed by a file.
#[derive(Debug, Default)]
pub struct Buffer {
    rope: Rope,
    path: Option<PathBuf>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// The next edit starts a new undo step even if it could join the last one.
    sealed: bool,
    next_id: u64,
    /// The id of the undo step that was on top when the file was last loaded or saved.
    saved_id: u64,
    crlf: bool,
    /// Line changes since the view last asked, oldest first.
    changes: Vec<LineChange>,
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        Buffer {
            rope: Rope::from_str(text),
            crlf: detect_crlf(text),
            next_id: 1,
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
        let mut buffer = Buffer::from_text(&text);
        buffer.path = Some(path.to_path_buf());
        Ok(buffer)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether the text differs from the last load or save (undoing back to it counts as unchanged).
    pub fn is_modified(&self) -> bool {
        self.undo.last().map_or(0, |g| g.id) != self.saved_id
    }

    /// The file's line ending: `"\r\n"` when its first line ends that way, otherwise `"\n"`.
    pub fn line_ending(&self) -> &'static str {
        if self.crlf { "\r\n" } else { "\n" }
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

    /// Characters in line `index`, not counting its line ending. 0 past the end.
    pub fn line_len(&self, index: usize) -> usize {
        let Some(line) = self.rope.get_line(index) else { return 0 };
        let mut n = line.len_chars();
        if n > 0 && line.char(n - 1) == '\n' {
            n -= 1;
            if n > 0 && line.char(n - 1) == '\r' {
                n -= 1;
            }
        }
        n
    }

    /// Where line `index` starts; the end of the text past the last line.
    pub fn line_to_char(&self, index: usize) -> usize {
        if index >= self.rope.len_lines() {
            return self.rope.len_chars();
        }
        self.rope.line_to_char(index)
    }

    pub fn char_to_line(&self, at: usize) -> usize {
        self.rope.char_to_line(at.min(self.rope.len_chars()))
    }

    pub fn char(&self, at: usize) -> Option<char> {
        self.rope.get_char(at)
    }

    /// The text in `range`, clamped to the buffer.
    pub fn slice(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.rope.len_chars());
        let start = range.start.min(end);
        self.rope.slice(start..end).to_string()
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Insert `text` at `at` as its own undo step.
    pub fn insert(&mut self, at: usize, text: &str) -> Result<(), TextError> {
        self.replace(at..at, text, EditKind::Other, Selection::caret(at), Selection::caret(at + text.chars().count()))
    }

    /// Remove `range` as its own undo step.
    pub fn remove(&mut self, range: Range<usize>) -> Result<(), TextError> {
        let start = range.start;
        self.replace(range, "", EditKind::Other, Selection::caret(start), Selection::caret(start))
    }

    /// Replace `range` with `text`. `before` and `after` are the selections to restore on undo and redo.
    /// Typing and deleting join the previous step of the same kind unless the caret moved in between
    /// ([`Buffer::seal`]) or the text holds a line break.
    pub fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind, before: Selection, after: Selection) -> Result<(), TextError> {
        if range.start > range.end || range.end > self.rope.len_chars() {
            return Err(TextError::OutOfRange);
        }
        let mut edits = Vec::with_capacity(2);
        if !range.is_empty() {
            edits.push(Edit::Remove {
                at: range.start,
                text: self.rope.slice(range.clone()).to_string(),
            });
        }
        if !text.is_empty() {
            edits.push(Edit::Insert {
                at: range.start,
                text: text.to_owned(),
            });
        }
        if edits.is_empty() {
            return Ok(());
        }
        for edit in &edits {
            self.apply(edit);
        }
        self.redo.clear();
        let joins = kind != EditKind::Other
            && !self.sealed
            && !text.contains('\n')
            && self.undo.last().is_some_and(|g| g.kind == kind && g.after == before && g.id != self.saved_id);
        match self.undo.last_mut() {
            Some(group) if joins => {
                group.edits.extend(edits);
                group.after = after;
            }
            _ => {
                let id = self.next_id.max(1);
                self.next_id = id + 1;
                self.undo.push(Group {
                    id,
                    kind,
                    edits,
                    before,
                    after,
                });
            }
        }
        self.sealed = false;
        Ok(())
    }

    /// Make the next edit start a new undo step (call when the caret moves without editing).
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Undo the last step. Returns the selection from before it, or `None` when there is nothing to undo.
    pub fn undo(&mut self) -> Option<Selection> {
        let group = self.undo.pop()?;
        for edit in group.edits.iter().rev() {
            self.apply(&edit.inverse());
        }
        let before = group.before;
        self.redo.push(group);
        self.sealed = true;
        Some(before)
    }

    /// Redo the last undone step. Returns the selection after it, or `None` when there is nothing to redo.
    pub fn redo(&mut self) -> Option<Selection> {
        let group = self.redo.pop()?;
        for edit in &group.edits {
            self.apply(edit);
        }
        let after = group.after;
        self.undo.push(group);
        self.sealed = true;
        Some(after)
    }

    /// Line changes since the last call, oldest first.
    pub fn take_changes(&mut self) -> Vec<LineChange> {
        std::mem::take(&mut self.changes)
    }

    pub fn save(&mut self) -> Result<(), TextError> {
        let path = self.path.clone().ok_or(TextError::NoPath)?;
        self.save_as(path)
    }

    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> Result<(), TextError> {
        let path = path.into();
        // Write next to the file first, then swap it in, so a failed save never leaves half a file.
        let tmp = path.with_file_name(format!(".{}.codecraft-save", path.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
        {
            let mut file = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            self.rope.write_to(&mut file)?;
            std::io::Write::flush(&mut file)?;
        }
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        self.path = Some(path);
        self.saved_id = self.undo.last().map_or(0, |g| g.id);
        self.sealed = true;
        Ok(())
    }

    /// Apply an edit already checked against the text.
    fn apply(&mut self, edit: &Edit) {
        let (first, delta) = edit.lines(&self.rope);
        match edit {
            Edit::Insert { at, text } => {
                let at = (*at).min(self.rope.len_chars());
                self.rope.insert(at, text);
            }
            Edit::Remove { at, text } => {
                let end = (at + text.chars().count()).min(self.rope.len_chars());
                self.rope.remove((*at).min(end)..end);
            }
        }
        let (removed, added) = if delta < 0 { (1 + delta.unsigned_abs(), 1) } else { (1, 1 + delta as usize) };
        self.changes.push(LineChange { first, removed, added });
    }
}

fn detect_crlf(text: &str) -> bool {
    text.find('\n').is_some_and(|i| i > 0 && text.as_bytes().get(i - 1) == Some(&b'\r'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_at(b: &mut Buffer, at: usize, text: &str) {
        let n = text.chars().count();
        b.replace(at..at, text, EditKind::Typing, Selection::caret(at), Selection::caret(at + n))
            .unwrap();
    }

    #[test]
    fn undo_and_redo_restore_each_state() {
        let mut b = Buffer::from_text("hello world");
        b.insert(5, ",").unwrap();
        b.remove(6..12).unwrap();
        assert_eq!(b.text(), "hello,");
        assert!(b.undo().is_some());
        assert_eq!(b.text(), "hello, world");
        assert!(b.undo().is_some());
        assert_eq!(b.text(), "hello world");
        assert!(b.undo().is_none());
        assert!(b.redo().is_some());
        assert_eq!(b.text(), "hello, world");
    }

    #[test]
    fn typing_joins_one_undo_step_until_the_caret_moves() {
        let mut b = Buffer::from_text("");
        for (i, c) in ["a", "b", "c"].into_iter().enumerate() {
            type_at(&mut b, i, c);
        }
        b.seal();
        type_at(&mut b, 3, "d");
        assert_eq!(b.undo(), Some(Selection::caret(3)));
        assert_eq!(b.text(), "abc");
        assert_eq!(b.undo(), Some(Selection::caret(0)));
        assert_eq!(b.text(), "");
    }

    #[test]
    fn undoing_back_to_the_saved_text_is_unmodified() {
        let path = std::env::temp_dir().join(format!("codecraft-saved-{}.txt", std::process::id()));
        let mut b = Buffer::from_text("x");
        type_at(&mut b, 1, "y");
        b.save_as(&path).unwrap();
        assert!(!b.is_modified());
        type_at(&mut b, 2, "z");
        assert!(b.is_modified());
        b.undo();
        assert!(!b.is_modified());
        b.undo();
        assert!(b.is_modified());
        b.redo();
        assert!(!b.is_modified());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_new_edit_drops_the_redo_history() {
        let mut b = Buffer::from_text("ab");
        b.insert(2, "c").unwrap();
        b.undo();
        b.insert(0, "x").unwrap();
        assert!(b.redo().is_none());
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
        assert_eq!((b.line_len(0), b.line_len(1), b.line_len(2)), (3, 3, 5));
        assert_eq!(b.line_ending(), "\r\n");
    }

    #[test]
    fn line_changes_report_where_lines_moved() {
        let mut b = Buffer::from_text("a\nb\nc");
        b.take_changes();
        b.insert(2, "x\ny\n").unwrap();
        assert_eq!(
            b.take_changes(),
            [LineChange {
                first: 1,
                removed: 1,
                added: 3
            }]
        );
        b.remove(0..4).unwrap();
        assert_eq!(
            b.take_changes(),
            [LineChange {
                first: 0,
                removed: 3,
                added: 1
            }]
        );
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
