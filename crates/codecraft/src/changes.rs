//! Changes to several files at once, such as a new name for something used everywhere. Undoing one in a
//! file undoes it in all of them.

use std::path::{Path, PathBuf};

use codecraft_lsp::Edits;
use codecraft_text::{Buffer, Selection, TextError};

use crate::{App, edits};

/// Changes past this many can only be undone in each file.
const MAX: usize = 20;

/// What a file was before a change, and after it.
#[derive(Debug, PartialEq, Eq)]
pub struct Changed {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

struct Part {
    file: Changed,
    /// The undo step in the file's tab, if it has one.
    step: Option<u64>,
}

/// A change to several files.
struct Change {
    /// What it was, such as `Rename to total`.
    title: String,
    parts: Vec<Part>,
    undone: bool,
}

/// The changes to several files so far, and the one that the user has to decide about.
#[derive(Default)]
pub struct Changes {
    list: Vec<Change>,
    asking: Option<Asking>,
}

struct Asking {
    /// The file it was undone in.
    path: PathBuf,
    redo: bool,
    title: String,
    /// Files that changed again since.
    others: Vec<String>,
}

/// The revision of every open file when a server was asked something.
pub type Seen = Vec<(PathBuf, u64)>;

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Change a file that isn't open.
fn write(path: &Path, text: &str) -> Result<(), TextError> {
    let mut buffer = Buffer::open(path)?;
    buffer.set_text(text, Selection::caret(0))?;
    buffer.save()
}

impl Changes {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// The change that a step in a file is part of.
    fn find(&self, path: &Path, step: u64) -> Option<usize> {
        let is = |p: &Part| p.file.path == path && p.step == Some(step);
        self.list.iter().position(|c| c.parts.iter().any(is))
    }

    /// A file was opened. Let its tab undo the last change that was made to it, if nothing else was.
    pub fn opened(&mut self, path: &Path, buffer: &mut Buffer) -> Vec<u64> {
        let text = buffer.text();
        let mut parts = self.list.iter_mut().rev().flat_map(|c| c.parts.iter_mut().map(|p| (c.undone, p)));
        let Some((undone, part)) = parts.find(|(_, p)| p.file.path == path) else {
            return Vec::new();
        };
        let (now, other) = if undone {
            (&part.file.before, &part.file.after)
        } else {
            (&part.file.after, &part.file.before)
        };
        if *now != text {
            return Vec::new();
        }
        let step = buffer.adopt(other, undone);
        part.step = Some(step);
        vec![step]
    }

    /// A file or folder got another name or place. Changes to what is in it can still be undone together.
    pub fn moved(&mut self, old: &Path, new: &Path) {
        for part in self.list.iter_mut().flat_map(|c| &mut c.parts) {
            if let Some(path) = crate::files::follow(&part.file.path, old, new) {
                part.file.path = path;
            }
        }
        if let Some(asking) = &mut self.asking
            && let Some(path) = crate::files::follow(&asking.path, old, new)
        {
            asking.path = path;
        }
    }

    /// The tab of a file was closed, and its undo steps went with it.
    pub fn closed(&mut self, path: &Path) {
        for part in self.list.iter_mut().flat_map(|c| &mut c.parts).filter(|p| p.file.path == path) {
            part.step = None;
        }
    }
}

impl App {
    /// What the open files look like now.
    pub fn seen(&self) -> Seen {
        let seen = |t: &crate::editor::Doc| Some((t.path()?.to_path_buf(), t.buffer.revision()));
        self.tabs.iter().filter_map(seen).collect()
    }

    fn tab_of(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| t.path() == Some(path))
    }

    /// The text of a file, as it is on screen if it is open, and how its lines end.
    fn text_of(&self, path: &Path) -> Result<(codecraft_text::Rope, &'static str), TextError> {
        let of = |b: &Buffer| (b.rope().clone(), b.line_ending());
        match self.tab_of(path) {
            Some(i) => Ok(of(&self.tabs[i].buffer)),
            None => Buffer::open(path).map(|b| of(&b)),
        }
    }

    /// Work out what files look like after `edits`, which are about the files as they were `seen`. The
    /// error says why not.
    pub fn changed(&self, edits: &Edits, seen: &Seen) -> Result<Vec<Changed>, String> {
        if edits.partial {
            return Err("This also adds, moves or deletes files, which isn't possible yet. Nothing was changed.".to_owned());
        }
        let mut all = Vec::new();
        for (path, edits) in &edits.files {
            if !path.starts_with(&self.root) || path.components().any(|c| c.as_os_str() == "node_modules") {
                return Err(format!("This would change {}, which isn't part of the project.", path.display()));
            }
            let revision = self.tab_of(path).map(|i| self.tabs[i].buffer.revision());
            if revision != seen.iter().find(|s| s.0 == *path).map(|s| s.1) {
                return Err(format!("{} changed in the meantime. Try again.", name(path)));
            }
            let (rope, ending) = self.text_of(path).map_err(|e| format!("Couldn't read {}: {e}", name(path)))?;
            let after = edits::applied(&rope, edits, ending).ok_or("The changes don't fit together. Nothing was changed.")?;
            let before = rope.to_string();
            if before != after {
                all.push(Changed {
                    path: path.clone(),
                    before,
                    after,
                });
            }
        }
        Ok(all)
    }

    /// Change files. One that is open is only changed on screen when it is the only one. Otherwise the
    /// files that had no unsaved changes are saved. Returns whether it worked.
    pub fn change_files(&mut self, title: &str, files: Vec<Changed>, ctx: &egui::Context) -> bool {
        if let [file] = files.as_slice()
            && let Some(i) = self.tab_of(&file.path)
        {
            let result = self.tabs[i].change_text(&file.after);
            return self.told(&file.path, result);
        }
        let mut parts = Vec::new();
        let total = files.len();
        for file in files {
            let result = self.put(&file.path, &file.after, None, ctx);
            if self.told(&file.path, result) {
                let tab = self.tab_of(&file.path).and_then(|i| self.tabs.get_mut(i));
                let step = tab.and_then(|tab| {
                    let step = tab.buffer.next_step(false)?;
                    tab.shared.push(step);
                    Some(step)
                });
                parts.push(Part { file, step });
            }
        }
        let done = parts.len();
        if done > 0 {
            self.say(format!("{title}: changed {done} {}", if done == 1 { "file" } else { "files" }));
            self.changes.list.push(Change {
                title: title.to_owned(),
                parts,
                undone: false,
            });
            let old = self.changes.list.len().saturating_sub(MAX);
            self.changes.list.drain(..old);
        }
        done == total
    }

    /// Show what went wrong with a file. Returns whether nothing did.
    fn told(&mut self, path: &Path, result: Result<(), TextError>) -> bool {
        if let Err(e) = &result {
            self.error = Some(format!("Couldn't change {}: {e}", name(path)));
        }
        result.is_ok()
    }

    /// Give a file another text, in its tab or on disk. With `step`, by undoing or redoing that one if it
    /// is next.
    fn put(&mut self, path: &Path, text: &str, step: Option<(u64, bool)>, ctx: &egui::Context) -> Result<(), TextError> {
        let Some(i) = self.tab_of(path) else {
            if let Some(old) = crate::index::read_text(path) {
                self.history.keep_text(path, &old);
            }
            write(path, text)?;
            self.history.keep_text(path, text);
            return Ok(());
        };
        let tab = &mut self.tabs[i];
        let saved = !tab.buffer.is_modified();
        self.history.keep(tab);
        match step {
            Some((step, redo)) if tab.buffer.next_step(redo) == Some(step) => tab.undo_here(redo),
            _ => tab.change_text(text)?,
        }
        if saved {
            self.save(i, ctx);
        }
        Ok(())
    }

    /// Undo or redo a change to several files that the user undid or redid in one of them.
    pub fn tick_changes(&mut self, ctx: &egui::Context) {
        let Some((i, redo)) = self.tabs.iter_mut().enumerate().find_map(|(i, t)| Some((i, t.together.take()?))) else {
            return;
        };
        let tab = &self.tabs[i];
        let Some((path, step)) = tab.path().map(Path::to_path_buf).zip(tab.buffer.next_step(redo)) else {
            return;
        };
        let Some(change) = self.changes.find(&path, step) else {
            // Too long ago.
            return self.tabs[i].undo_here(redo);
        };
        ctx.request_repaint();
        let change = &self.changes.list[change];
        let is_now = |p: &&Part| {
            let expected = if redo { &p.file.before } else { &p.file.after };
            self.text_of(&p.file.path).is_ok_and(|(text, _)| text == *expected)
        };
        let others: Vec<String> = change
            .parts
            .iter()
            .filter(|p| p.file.path != path && !is_now(p))
            .map(|p| name(&p.file.path))
            .collect();
        if others.is_empty() {
            return self.undo_together(&path, step, redo, ctx);
        }
        self.changes.asking = Some(Asking {
            path,
            redo,
            title: change.title.clone(),
            others,
        });
    }

    fn undo_together(&mut self, path: &Path, step: u64, redo: bool, ctx: &egui::Context) {
        let Some(at) = self.changes.find(path, step) else { return };
        let mut change = self.changes.list.remove(at);
        for part in &change.parts {
            let text = if redo { &part.file.after } else { &part.file.before };
            let result = self.put(&part.file.path, text, part.step.map(|s| (s, redo)), ctx);
            self.told(&part.file.path, result);
        }
        change.undone = !redo;
        let (done, files) = (if redo { "Redid" } else { "Undid" }, change.parts.len());
        self.say(format!("{done} “{}” in {files} {}", change.title, if files == 1 { "file" } else { "files" }));
        self.changes.list.insert(at, change);
    }

    /// Ask what to do when a change to several files can't be undone in all of them.
    pub fn changes_dialog(&mut self, ctx: &egui::Context) {
        let Some(asking) = &self.changes.asking else { return };
        let word = if asking.redo { "Redo" } else { "Undo" };
        let title = format!("{word} “{}” only in {}?", asking.title, name(&asking.path));
        let body = format!(
            "It changed several files, and these were changed again since: {}. Undo those changes first to {} it everywhere.",
            asking.others.join(", "),
            word.to_lowercase()
        );
        let (clicked, dismissed) = self.dialog(ctx, "undo-together", &title, &body, &["Only this file", "Cancel"]);
        if clicked.is_none() && !dismissed {
            return;
        }
        let Some(asking) = self.changes.asking.take() else { return };
        if let Some(tab) = self.tab_of(&asking.path).and_then(|i| self.tabs.get_mut(i)) {
            if clicked == Some(0) {
                tab.undo_here(asking.redo);
            }
            tab.focus = true;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_opened_after_a_change_can_undo_it() {
        let path = std::env::temp_dir().join(format!("codecraft-changed-{}.txt", std::process::id()));
        std::fs::write(&path, "a\r\nold\r\nc\r\n").unwrap();
        let (before, after) = ("a\r\nold\r\nc\r\n".to_owned(), "a\r\nnew\r\nc\r\n".to_owned());
        write(&path, &after).unwrap();
        let file = Changed {
            path: path.clone(),
            before: before.clone(),
            after,
        };
        let mut changes = Changes::default();
        changes.list.push(Change {
            title: String::new(),
            parts: vec![Part { file, step: None }],
            undone: false,
        });
        let mut buffer = Buffer::open(&path).unwrap();
        let steps = changes.opened(&path, &mut buffer);
        assert!(!buffer.is_modified());
        assert_eq!(buffer.next_step(false), steps.first().copied());
        assert_eq!(changes.find(&path, steps[0]), Some(0));
        buffer.undo();
        assert_eq!((buffer.text(), buffer.is_modified()), (before, true));
        buffer.redo();
        assert!(!buffer.is_modified());
        changes.closed(&path);
        assert_eq!(changes.find(&path, steps[0]), None);
        std::fs::write(&path, "other").unwrap();
        assert!(changes.opened(&path, &mut Buffer::open(&path).unwrap()).is_empty(), "changed since");
        std::fs::remove_file(&path).unwrap();
    }
}
