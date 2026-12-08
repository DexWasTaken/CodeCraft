//! Text buffer for CodeCraft: rope storage, edits by character index, grouped undo/redo that
//! remembers the selection around each step, and loading and saving files.
//! Positions are character (not byte) indices.

pub mod background;
pub mod cursor;
pub mod multi;
pub mod ops;

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use ropey::{Rope, RopeSlice};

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
    before: Vec<Selection>,
    after: Vec<Selection>,
}

/// Edits being collected into one undo step.
#[derive(Debug)]
struct Batch {
    sealed: bool,
    kind: Option<EditKind>,
    line_break: bool,
    edits: Vec<Edit>,
    before: Vec<Selection>,
}

/// Where a change landed, in lines, so views can update what they cache per line.
/// Lines `first..first + removed` were replaced by `first..first + added`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub removed: usize,
    pub added: usize,
}

/// A file's modification time and size: when neither moved, the file isn't read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl Stamp {
    fn of(path: &Path) -> std::io::Result<Stamp> {
        let meta = std::fs::metadata(path)?;
        Ok(Stamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        })
    }
}

/// A version of the file written by another program, as read by [`Buffer::check_disk`].
#[derive(Clone, Debug)]
pub struct DiskVersion {
    stamp: Stamp,
    text: String,
}

impl DiskVersion {
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// What [`Buffer::check_disk`] found.
#[derive(Debug)]
pub enum DiskCheck {
    /// The file holds what was last loaded or saved (or the buffer has no file).
    Same,
    /// Another program changed the file: pass this to [`Buffer::reload`] or [`Buffer::keep_mine`].
    Changed(DiskVersion),
    Missing,
}

/// One change in bytes, for parsers: `start..old_end` became `start..new_end`. Points are a line and
/// a byte column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub start_point: (usize, usize),
    pub old_end_point: (usize, usize),
    pub new_end_point: (usize, usize),
    /// The same in characters: where, how many went and how many came.
    pub at: usize,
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
    batch: Option<Batch>,
    next_id: u64,
    /// The id of the undo step that was on top when the file was last loaded or saved.
    saved_id: u64,
    /// The file's text and stamp when last loaded or saved. The rope shares its storage with `rope`.
    disk: Rope,
    stamp: Option<Stamp>,
    missing: bool,
    crlf: bool,
    /// Line changes since the view last asked, oldest first.
    changes: Vec<LineChange>,
    edits: Vec<TextEdit>,
    revision: u64,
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
        // Stamped before reading, so a write that lands in between is noticed later.
        let stamp = Stamp::of(path)?;
        let mut buffer = Buffer::from_text(&read_text(path, stamp)?);
        buffer.path = Some(path.to_path_buf());
        buffer.disk = buffer.rope.clone();
        buffer.stamp = Some(stamp);
        Ok(buffer)
    }

    /// For a file that isn't there. It is empty, and saving it would make one.
    pub fn missing(path: impl Into<PathBuf>) -> Self {
        Buffer {
            path: Some(path.into()),
            missing: true,
            ..Buffer::from_text("")
        }
    }

    /// Look for changes another program made to the file. Content that can't be shown (not UTF-8, too
    /// large) is reported as an error once per change; I/O errors are worth retrying, since the other
    /// program may still be writing.
    pub fn check_disk(&mut self) -> Result<DiskCheck, TextError> {
        let Some(path) = &self.path else { return Ok(DiskCheck::Same) };
        let stamp = match Stamp::of(path) {
            Ok(stamp) => stamp,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.missing = true;
                return Ok(DiskCheck::Missing);
            }
            Err(e) => return Err(e.into()),
        };
        self.missing = false;
        if self.stamp == Some(stamp) {
            return Ok(DiskCheck::Same);
        }
        match read_text(path, stamp) {
            Ok(text) if self.disk == text.as_str() => {
                self.stamp = Some(stamp);
                Ok(DiskCheck::Same)
            }
            Ok(text) => Ok(DiskCheck::Changed(DiskVersion { stamp, text })),
            Err(e @ TextError::Io(_)) => Err(e),
            Err(e) => {
                self.stamp = Some(stamp);
                Err(e)
            }
        }
    }

    /// The file was gone at the last [`Buffer::check_disk`]. Saving creates it again.
    pub fn is_missing(&self) -> bool {
        self.missing
    }

    /// Take over the version on disk as one undo step, touching only the lines between the first and
    /// last difference. Returns `sel` moved along with its text.
    pub fn reload(&mut self, version: DiskVersion, sel: Selection) -> Result<Selection, TextError> {
        let after = self.set_text(&version.text, sel)?;
        self.crlf = detect_crlf(&version.text);
        self.disk = self.rope.clone();
        self.stamp = Some(version.stamp);
        self.saved_id = self.undo.last().map_or(0, |g| g.id);
        self.sealed = true;
        Ok(after)
    }

    /// Change the whole text to `text` as one undo step, touching only the lines between the first
    /// and last difference. Returns `sel` moved along with its text.
    pub fn set_text(&mut self, text: &str, sel: Selection) -> Result<Selection, TextError> {
        let old = self.text();
        let (head, tail) = common_lines(&old, text);
        let start = old[..head].chars().count();
        let end = self.rope.len_chars() - old[old.len() - tail..].chars().count();
        let new = &text[head..text.len() - tail];
        let new_end = start + new.chars().count();
        let places = [sel.anchor, sel.head].map(|at| cursor::line_col(self, at));
        self.replace(start..end, new, EditKind::Other, sel, sel)?;
        // After the changed lines a position moves with its text; inside them it keeps its line and column.
        let moved = |at: usize, (line, col): (usize, usize)| {
            if at < start {
                at
            } else if at >= end {
                at - end + new_end
            } else {
                cursor::pos(self, line, col)
            }
        };
        let after = Selection::new(moved(sel.anchor, places[0]), moved(sel.head, places[1]));
        if (start != end || !new.is_empty())
            && let Some(group) = self.undo.last_mut()
        {
            group.after = vec![after];
        }
        self.sealed = true;
        Ok(after)
    }

    /// Keep this text over the version on disk: the buffer counts as modified until it is saved.
    pub fn keep_mine(&mut self, version: DiskVersion) {
        self.disk = Rope::from_str(&version.text);
        self.stamp = Some(version.stamp);
        // No undo step has this id, so undoing can't make the buffer look saved.
        self.saved_id = u64::MAX;
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file got another name or place. Text, undo steps and unsaved changes stay.
    pub fn set_path(&mut self, path: impl Into<PathBuf>) {
        self.path = Some(path.into());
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
        if let Some(batch) = &mut self.batch {
            batch.line_break |= text.contains('\n');
            batch.kind = Some(if batch.kind.is_none_or(|k| k == kind) { kind } else { EditKind::Other });
            batch.edits.extend(edits);
            return Ok(());
        }
        let sealed = std::mem::take(&mut self.sealed);
        self.push(edits, kind, sealed || text.contains('\n'), vec![before], vec![after]);
        Ok(())
    }

    /// Collect the edits up to [`Buffer::finish`] into one undo step. `sels` are the selections before.
    pub fn begin(&mut self, sels: &[Selection]) {
        self.batch = Some(Batch {
            sealed: std::mem::take(&mut self.sealed),
            kind: None,
            line_break: false,
            edits: Vec::new(),
            before: sels.to_vec(),
        });
    }

    /// End what [`Buffer::begin`] started. `sels` are the selections after.
    pub fn finish(&mut self, sels: &[Selection]) {
        let Some(batch) = self.batch.take() else { return };
        match batch.kind {
            Some(kind) => self.push(batch.edits, kind, batch.sealed || batch.line_break, batch.before, sels.to_vec()),
            None => self.sealed |= batch.sealed,
        }
    }

    /// Record applied edits in the last undo step when they can join it, or as a new one. `apart` rules
    /// out joining.
    fn push(&mut self, edits: Vec<Edit>, kind: EditKind, apart: bool, before: Vec<Selection>, after: Vec<Selection>) {
        self.redo.clear();
        let joins = kind != EditKind::Other && !apart && self.undo.last().is_some_and(|g| g.kind == kind && g.after == before && g.id != self.saved_id);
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
    }

    /// Make the last undo step part of the one before it, unless that one is in the saved file.
    pub fn join(&mut self) {
        let Some(last) = self.undo.pop() else { return };
        match self.undo.last_mut() {
            Some(group) if group.id != self.saved_id => {
                group.edits.extend(last.edits);
                group.after = last.after;
            }
            _ => self.undo.push(last),
        }
    }

    /// The step that is undone next, or redone. Its number never changes.
    pub fn next_step(&self, redo: bool) -> Option<u64> {
        if redo { self.redo.last() } else { self.undo.last() }.map(|g| g.id)
    }

    /// Something else changed the file before it was loaded, and `other` is what it was. Make that a step
    /// to undo, or with `redo` one to redo. Returns its number.
    pub fn adopt(&mut self, other: &str, redo: bool) -> u64 {
        let now = self.text();
        let (old, new) = if redo { (now.as_str(), other) } else { (other, now.as_str()) };
        let (head, tail) = common_lines(old, new);
        let at = old[..head].chars().count();
        let part = |text: &str| text[head..text.len() - tail].to_owned();
        let edits = vec![Edit::Remove { at, text: part(old) }, Edit::Insert { at, text: part(new) }];
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let group = Group {
            id,
            kind: EditKind::Other,
            edits,
            before: vec![Selection::caret(at)],
            after: vec![Selection::caret(at)],
        };
        if redo {
            self.redo.push(group);
        } else {
            if !self.is_modified() {
                self.saved_id = id;
            }
            self.undo.push(group);
        }
        id
    }

    /// Make the next edit start a new undo step (call when the caret moves without editing).
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Undo the last step. Returns the main selection from before it, or `None` when there is nothing
    /// to undo.
    pub fn undo(&mut self) -> Option<Selection> {
        self.undo_all()?.first().copied()
    }

    /// Redo the last undone step. Returns the main selection after it, or `None` when there is nothing
    /// to redo.
    pub fn redo(&mut self) -> Option<Selection> {
        self.redo_all()?.first().copied()
    }

    /// Like [`Buffer::undo`], with every selection.
    pub fn undo_all(&mut self) -> Option<Vec<Selection>> {
        let group = self.undo.pop()?;
        for edit in group.edits.iter().rev() {
            self.apply(&edit.inverse());
        }
        let before = group.before.clone();
        self.redo.push(group);
        self.sealed = true;
        Some(before)
    }

    /// Like [`Buffer::redo`], with every selection.
    pub fn redo_all(&mut self) -> Option<Vec<Selection>> {
        let group = self.redo.pop()?;
        for edit in &group.edits {
            self.apply(edit);
        }
        let after = group.after.clone();
        self.undo.push(group);
        self.sealed = true;
        Some(after)
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Changes in bytes since the last call, oldest first.
    pub fn take_edits(&mut self) -> Vec<TextEdit> {
        std::mem::take(&mut self.edits)
    }

    /// Goes up with every change to the text, so results computed from it know when they are stale.
    pub fn revision(&self) -> u64 {
        self.revision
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
        // The rename keeps the stamp; reading it first means a later write by another program still shows.
        let stamp = Stamp::of(&tmp).ok();
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        self.path = Some(path);
        self.disk = self.rope.clone();
        self.stamp = stamp;
        self.missing = false;
        self.saved_id = self.undo.last().map_or(0, |g| g.id);
        self.sealed = true;
        Ok(())
    }

    /// Apply an edit already checked against the text.
    fn apply(&mut self, edit: &Edit) {
        self.revision += 1;
        let (first, delta) = edit.lines(&self.rope);
        let (Edit::Insert { at, text } | Edit::Remove { at, text }) = edit;
        let at = (*at).min(self.rope.len_chars());
        let start = self.rope.char_to_byte(at);
        let start_point = byte_point(&self.rope, start);
        let mut change = TextEdit {
            start,
            old_end: start,
            new_end: start,
            start_point,
            old_end_point: start_point,
            new_end_point: start_point,
            at,
            removed: 0,
            added: 0,
        };
        if matches!(edit, Edit::Insert { .. }) {
            self.rope.insert(at, text);
            change.added = text.chars().count();
            change.new_end = start + text.len();
            change.new_end_point = byte_point(&self.rope, change.new_end);
        } else {
            let end = (at + text.chars().count()).min(self.rope.len_chars());
            change.removed = end - at;
            change.old_end = self.rope.char_to_byte(end);
            change.old_end_point = byte_point(&self.rope, change.old_end);
            self.rope.remove(at..end);
        }
        self.edits.push(change);
        let (removed, added) = if delta < 0 { (1 + delta.unsigned_abs(), 1) } else { (1, 1 + delta as usize) };
        self.changes.push(LineChange { first, removed, added });
    }
}

fn byte_point(rope: &Rope, byte: usize) -> (usize, usize) {
    let line = rope.byte_to_line(byte);
    (line, byte - rope.line_to_byte(line))
}

fn read_text(path: &Path, stamp: Stamp) -> Result<String, TextError> {
    if stamp.len > MAX_FILE_BYTES {
        return Err(TextError::TooLarge(stamp.len));
    }
    String::from_utf8(std::fs::read(path)?).map_err(|_| TextError::NotUtf8)
}

/// Bytes of whole lines that `a` and `b` share at the start and, after those, at the end.
fn common_lines(a: &str, b: &str) -> (usize, usize) {
    let head: usize = a
        .split_inclusive('\n')
        .zip(b.split_inclusive('\n'))
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len())
        .sum();
    let (a, b) = (&a[head..], &b[head..]);
    let tail = a
        .split_inclusive('\n')
        .rev()
        .zip(b.split_inclusive('\n').rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len())
        .sum();
    (head, tail)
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

    /// A file in the temp folder that is removed again when the test ends.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, text: &str) -> TempFile {
            let path = std::env::temp_dir().join(format!("codecraft-{name}-{}.txt", std::process::id()));
            std::fs::write(&path, text).unwrap();
            TempFile(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn changed(b: &mut Buffer) -> DiskVersion {
        let found = match b.check_disk().unwrap() {
            DiskCheck::Changed(v) => Some(v),
            _ => None,
        };
        found.unwrap()
    }

    #[test]
    fn reloading_is_one_undo_step_and_keeps_the_caret_on_its_text() {
        let file = TempFile::new("reload", "one\ntwo\nthree\n");
        let mut b = Buffer::open(&file.0).unwrap();
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
        std::fs::write(&file.0, "one\nnew\nlines\ntwo\nthree\n").unwrap();
        let version = changed(&mut b);
        // The caret is on the "h" of "three".
        let sel = b.reload(version, Selection::caret(9)).unwrap();
        assert_eq!(b.text(), "one\nnew\nlines\ntwo\nthree\n");
        assert_eq!(b.char(sel.head), Some('h'));
        assert!(!b.is_modified());
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
        assert_eq!(b.undo(), Some(Selection::caret(9)));
        assert_eq!(b.text(), "one\ntwo\nthree\n");
        assert!(b.is_modified());
        assert_eq!(b.redo(), Some(sel));
        assert!(!b.is_modified());
    }

    #[test]
    fn reloading_handles_shrinking_repeated_and_unterminated_lines() {
        for (old, new) in [
            ("a\na\na\n", "a\n"),
            ("a\n", "a\na\na"),
            ("é\r\nb", "é\nb"),
            ("x", ""),
            ("", "x\n"),
            ("a\nb", "b"),
        ] {
            let file = TempFile::new("shapes", old);
            let mut b = Buffer::open(&file.0).unwrap();
            let end = b.len_chars();
            let version = DiskVersion {
                stamp: Stamp { modified: None, len: 0 },
                text: new.to_owned(),
            };
            let sel = b.reload(version, Selection::new(0, end)).unwrap();
            assert_eq!(b.text(), new);
            assert!(sel.head <= b.len_chars() && sel.anchor <= b.len_chars());
            b.undo();
            assert_eq!(b.text(), old);
        }
    }

    #[test]
    fn keeping_mine_stays_modified_until_saved_and_asks_only_once() {
        let file = TempFile::new("keep", "base");
        let mut b = Buffer::open(&file.0).unwrap();
        type_at(&mut b, 4, "!");
        std::fs::write(&file.0, "theirs, longer").unwrap();
        let version = changed(&mut b);
        b.keep_mine(version);
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
        b.undo();
        assert_eq!(b.text(), "base");
        assert!(b.is_modified());
        b.save().unwrap();
        assert!(!b.is_modified());
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
        assert_eq!(std::fs::read_to_string(&file.0).unwrap(), "base");
    }

    #[test]
    fn a_deleted_file_is_noticed_and_saving_brings_it_back() {
        let file = TempFile::new("gone", "text");
        let mut b = Buffer::open(&file.0).unwrap();
        std::fs::remove_file(&file.0).unwrap();
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Missing)));
        assert!(b.is_missing() && !b.is_modified());
        b.save().unwrap();
        assert!(!b.is_missing());
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
    }

    #[test]
    fn unreadable_changes_are_reported_once() {
        let file = TempFile::new("unreadable", "text");
        let mut b = Buffer::open(&file.0).unwrap();
        std::fs::write(&file.0, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(b.check_disk(), Err(TextError::NotUtf8)));
        assert!(matches!(b.check_disk(), Ok(DiskCheck::Same)));
        assert_eq!(b.text(), "text");
    }

    #[test]
    fn non_utf8_files_are_refused() {
        let path = std::env::temp_dir().join(format!("codecraft-bin-{}.bin", std::process::id()));
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(Buffer::open(&path), Err(TextError::NotUtf8)));
        std::fs::remove_file(&path).unwrap();
    }
}
