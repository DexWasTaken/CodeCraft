//! What the project tree does with files: its keys, cut, copy and paste, dragging, the questions, and making
//! the rest of the app follow a file that got another name or place.

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RichText, Sense, Stroke, Ui, vec2};

use crate::files::{self, follow};
use crate::tools::Tool;
use crate::tree::{self, Pick, Picks, Step};
use crate::{App, appearance, git, home_relative, icons, new};

/// A closed folder under a drag opens after this long.
const HOVER_OPEN: Duration = Duration::from_millis(700);
/// A drag this close to the top or bottom of the tree scrolls it.
const EDGE: f32 = 28.0;
const SCROLL: f32 = 6.0;
/// How many names a question lists.
const NAMED: usize = 8;

/// What has the keyboard when the tree has it.
fn tree_id() -> egui::Id {
    egui::Id::unique("project-tree")
}

/// What the menu of the tree can do with a file or folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Todo {
    Cut,
    Copy,
    CopyPath,
    CopyRelative,
    Paste,
    Rename,
    Delete,
    Reveal,
}

/// The field for a name in a question.
struct Naming {
    name: String,
    wrong: Option<String>,
    /// It has to get the keyboard, with the name selected up to its ending.
    fresh: bool,
    dir: bool,
}

impl Naming {
    fn new(name: String, dir: bool) -> Naming {
        Naming {
            name,
            wrong: None,
            fresh: true,
            dir,
        }
    }

    /// How many characters come before the ending.
    fn stem(&self) -> usize {
        let end = self.name.rfind('.').filter(|at| *at > 0 && !self.dir).unwrap_or(self.name.len());
        self.name[..end].chars().count()
    }
}

/// A question that waits for an answer.
enum Ask {
    Rename {
        path: PathBuf,
        naming: Naming,
    },
    Delete {
        paths: Vec<PathBuf>,
        /// The files and folders in the folders, once they are counted. `None` when only files go.
        count: Option<mpsc::Receiver<(usize, usize)>>,
        counted: Option<(usize, usize)>,
    },
    /// Something was dragged onto a folder.
    Drop {
        from: Vec<PathBuf>,
        into: PathBuf,
        copy: bool,
    },
    /// The name is in use where it goes.
    Taken {
        from: PathBuf,
        into: PathBuf,
        copy: bool,
        naming: Naming,
    },
}

/// What was done in the background.
enum Done {
    Deleted {
        gone: Vec<PathBuf>,
        /// The row to pick afterwards.
        next: Option<PathBuf>,
        /// What to say when all went well.
        said: String,
        result: Result<(), String>,
    },
    /// What had the name is in the Recycle Bin, so `from` can come.
    Cleared {
        from: PathBuf,
        to: PathBuf,
        copy: bool,
        result: Result<(), String>,
    },
    Copied {
        to: PathBuf,
        result: Result<usize, String>,
    },
    /// Git was told that something moved.
    Told(Result<(), String>),
}

/// Files and folders on their way into a folder, one after the other.
struct Transfer {
    rest: VecDeque<PathBuf>,
    into: PathBuf,
    copy: bool,
    /// Where those that went are now.
    done: Vec<PathBuf>,
    /// More than one was sent.
    many: bool,
}

#[derive(Default)]
pub struct Explorer {
    picks: Picks,
    /// The file of the active tab when the row was last picked to match it.
    followed: Option<PathBuf>,
    /// Take the keyboard on the next frame.
    focus: bool,
    /// The tree had the keyboard and nothing else took it since.
    pub had_focus: bool,
    was_blocked: bool,
    /// Scroll to the row the keys are at.
    reveal: bool,
    /// What was cut or copied, and whether it was cut.
    clip: Option<(Vec<PathBuf>, bool)>,
    /// What is being dragged.
    drag: Option<Vec<PathBuf>>,
    /// The folder under a drag, and since when.
    over: Option<(PathBuf, Instant)>,
    ask: Option<Ask>,
    moving: Option<Transfer>,
    /// One thing at a time is done with files.
    job: Option<mpsc::Receiver<Done>>,
}

impl Explorer {
    pub fn is_asking(&self) -> bool {
        self.ask.is_some()
    }

    /// Pick a row and scroll to it.
    pub fn pick(&mut self, path: &Path) {
        self.picks.only(path);
        self.reveal = true;
    }

    /// Give the keyboard back to the tree, if it had it.
    pub fn back(&mut self) {
        self.focus |= self.had_focus;
    }

    /// Something else was opened on purpose, and gets the keyboard.
    pub fn let_go(&mut self) {
        self.had_focus = false;
        self.focus = false;
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// What is wrong with a new name for a file or folder.
fn trouble(name: &str) -> Option<&'static str> {
    if name.contains(['/', '\\']) {
        return Some("A name can't have a slash in it.");
    }
    new::trouble(name)
}

/// Whether dropping `from` on the folder `into` would do anything.
fn can_drop(from: &[PathBuf], into: &Path, copy: bool) -> bool {
    !from.iter().any(|f| into.starts_with(f)) && from.iter().any(|f| copy || f.parent() != Some(into))
}

/// Those that can be moved or deleted: not the project folder, and nothing that is in another of them.
fn movable(paths: &[PathBuf], root: &Path) -> Vec<PathBuf> {
    let paths: Vec<&PathBuf> = paths.iter().filter(|p| *p != root).collect();
    let inside = |p: &PathBuf| paths.iter().any(|other| *other != p && p.starts_with(other));
    paths.iter().filter(|p| !inside(p)).map(|p| (*p).clone()).collect()
}

/// The row after the first that goes, or else the one before it.
fn row_after(rows: &[PathBuf], gone: &[PathBuf]) -> Option<PathBuf> {
    let goes = |row: &PathBuf| gone.iter().any(|g| row.starts_with(g));
    let first = rows.iter().position(goes)?;
    rows[first..].iter().find(|r| !goes(r)).or_else(|| rows[..first].last()).cloned()
}

fn is_folder(path: &Path) -> bool {
    // A link goes by itself, not with what it points to.
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// The name of the only one in quotes, or else how many files and folders there are.
fn what(paths: &[PathBuf]) -> String {
    if let [one] = paths {
        return format!("\"{}\"", name_of(one));
    }
    let folders = paths.iter().filter(|p| is_folder(p)).count();
    contents((paths.len() - folders, folders))
}

/// "a, b and c", with only so many of them named.
fn names(paths: &[PathBuf]) -> String {
    let mut all: Vec<String> = paths.iter().take(NAMED).map(|p| name_of(p)).collect();
    if paths.len() > NAMED {
        all.push(format!("{} more", paths.len() - NAMED));
    }
    match all.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => all.concat(),
    }
}

/// One path on each line.
fn lines<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> String {
    paths.into_iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")
}

/// "3 files and 1 folder", or nothing for an empty folder.
fn contents((files, folders): (usize, usize)) -> String {
    let part = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut parts = Vec::new();
    if files > 0 {
        parts.push(part(files, "file"));
    }
    if folders > 0 {
        parts.push(part(folders, "folder"));
    }
    let more = if files + folders >= files::MOST { "more than " } else { "" };
    if parts.is_empty() {
        String::new()
    } else {
        format!("{more}{}", parts.join(" and "))
    }
}

impl App {
    /// Whether the tree has the keyboard, so that keys such as Escape and Shift+F6 are about it.
    pub fn in_tree(&self, ctx: &egui::Context) -> bool {
        self.tools.is_open(Tool::Project) && ctx.memory(|m| m.has_focus(tree_id()))
    }

    /// Go to the project tree, or hide it when the keyboard is there.
    pub fn toggle_project(&mut self, ctx: &egui::Context) {
        if self.in_tree(ctx) {
            self.change_tools(|t| t.hide(Tool::Project));
        } else {
            self.show_window(Tool::Project);
            self.explorer.focus = true;
        }
    }

    /// Rename the picked row.
    pub fn rename_picked(&mut self, ctx: &egui::Context) {
        if self.explorer.picks.many() {
            self.say("Only one file or folder can be renamed at a time.");
        } else if let Some(path) = self.explorer.picks.main().map(Path::to_path_buf) {
            self.tree_do(Todo::Rename, &path, ctx);
        }
    }

    /// What a command on the row `at` is about: all that is picked when it is one of them, or else only it.
    fn targets(&self, at: &Path) -> Vec<PathBuf> {
        let picked = self.explorer.picks.all();
        if picked.contains(at) {
            picked.iter().cloned().collect()
        } else {
            vec![at.to_path_buf()]
        }
    }

    /// The tree, with what its keyboard and mouse do.
    pub fn project_tree(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        let body = ui.available_rect_before_wrap();
        let blocked = self.dialog_open();
        let focused = self.hold_keyboard(ui, body, blocked);
        self.follow_editor();
        // Nothing out of sight is deleted or moved along with the rest.
        if self.explorer.picks.many() {
            let rows = self.tree.rows();
            self.explorer.picks.keep(&rows);
        }
        if focused && !blocked && !egui::Popup::is_any_open(&ctx) {
            self.tree_keys(&ctx);
        }

        let mut out = tree::Out::default();
        let (root, paste) = (self.root.clone(), self.explorer.clip.is_some());
        // The room below the rows stands for the project folder.
        let below = ui.interact(body, ui.scope_id().with("below"), Sense::click());
        below.context_menu(|ui| out.act = new::menu(ui, &p, &root, true, true, paste, false));
        let hint = home_relative(&self.root);
        let e = &self.explorer;
        let copy = ctx.input(|i| i.modifiers.command);
        let over = e.over.as_ref().map(|o| o.0.as_path());
        let look = tree::Look {
            p: &p,
            repo: self.repo.as_ref(),
            selected: e.picks.all(),
            lead: e.picks.lead(),
            focused: focused || (blocked && e.had_focus),
            reveal: e.reveal,
            cut: e.clip.as_ref().filter(|c| c.1).map_or(&[], |c| c.0.as_slice()),
            dragging: e.drag.is_some(),
            drop: e.drag.as_ref().zip(over).filter(|(from, into)| can_drop(from, into, copy)).map(|d| d.1),
            paste,
            pill: self.look.corners.pills(),
            root_hint: &hint,
        };
        let dragging = look.dragging;
        egui::ScrollArea::both().id_salt("project").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(2.0);
            self.tree.show(ui, &look, 0, &mut out);
            // Keeps the last row clear of the scroll bar.
            ui.add_space(32.0);
            if dragging && let Some(at) = ui.input(|i| i.pointer.latest_pos()).filter(|at| body.contains(*at)) {
                let up = if at.y < body.top() + EDGE { SCROLL } else { 0.0 };
                let down = if at.y > body.bottom() - EDGE { SCROLL } else { 0.0 };
                if up != down {
                    ui.scroll_with_delta(vec2(0.0, up - down));
                    ui.ctx().request_repaint();
                }
            }
        });
        self.explorer.reveal = false;

        if below.clicked() || below.secondary_clicked() || out.picked.is_some() || out.dragged.is_some() {
            ui.memory_mut(|m| m.request_focus(tree_id()));
            self.explorer.had_focus = true;
        }
        if let Some((path, how)) = out.picked.take() {
            let rows = if matches!(how, Pick::Range(_)) { self.tree.rows() } else { Vec::new() };
            self.explorer.picks.click(&rows, &path, how);
            ctx.request_repaint();
        }
        if let Some(path) = out.dragged.take() {
            // Dragging one of the picked rows takes them all.
            if !self.explorer.picks.all().contains(&path) {
                self.explorer.picks.only(&path);
            }
            self.explorer.drag = Some(movable(&self.targets(&path), &root));
        }
        // Below the rows is the project folder.
        let in_body = ui.rect_contains_pointer(body);
        self.drag_tick(ui, out.over.or_else(|| in_body.then(|| root.clone())));
        match out.act {
            Some(new::Act::Open(path, keyboard)) => self.open_from_tree(&path, keyboard),
            Some(new::Act::New(new)) => self.new = Some(new),
            Some(new::Act::File(todo, path)) => self.tree_do(todo, &path, &ctx),
            None => {}
        }
    }

    /// Keep or take the keyboard, and say whether the tree has it.
    fn hold_keyboard(&mut self, ui: &mut Ui, body: egui::Rect, blocked: bool) -> bool {
        let id = tree_id();
        ui.interact(body, id, Sense::focusable_noninteractive());
        let e = &mut self.explorer;
        if blocked {
            e.was_blocked = true;
            ui.memory_mut(|m| m.surrender_focus(id));
            return false;
        }
        if std::mem::take(&mut e.was_blocked) {
            e.back();
        } else {
            match ui.memory(egui::Memory::focused) {
                Some(f) if f == id => e.had_focus = true,
                Some(_) => e.had_focus = false,
                // The window lost it, or a click on a button.
                None if e.had_focus && ui.input(|i| i.focused) => e.focus = true,
                None => {}
            }
        }
        if e.focus && ui.memory(|m| m.top_modal_layer().is_some()) {
            // A dialog that just closed still keeps the keyboard for this frame.
            ui.ctx().request_repaint();
        } else if std::mem::take(&mut e.focus) {
            ui.memory_mut(|m| m.request_focus(id));
            e.had_focus = true;
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            let filter = egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
        focused
    }

    /// The row of the active file is picked when another file becomes active.
    fn follow_editor(&mut self) {
        let active = self.active.and_then(|i| self.tabs.get(i)).and_then(|t| t.path());
        if active == self.explorer.followed.as_deref() {
            return;
        }
        let active = active.map(Path::to_path_buf);
        if let Some(active) = &active {
            self.explorer.picks.only(active);
        }
        self.explorer.followed = active;
    }

    /// Show a file. The keyboard stays in the tree unless `keyboard` says that it goes along.
    fn open_from_tree(&mut self, path: &Path, keyboard: bool) {
        self.open(path);
        if !keyboard {
            self.stay_in_tree();
        }
    }

    /// Take the keyboard back from a tab that asks for it.
    fn stay_in_tree(&mut self) {
        if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
            doc.focus = false;
        }
        self.explorer.focus = true;
        self.explorer.had_focus = true;
    }

    /// The keys that only work while the tree has the keyboard.
    fn tree_keys(&mut self, ctx: &egui::Context) {
        let mut asked = Vec::new();
        let mut pasted = None;
        ctx.input_mut(|i| {
            let shift = i.modifiers.shift;
            i.events.retain(|event| match event {
                Event::Copy => {
                    asked.push(if shift { Todo::CopyPath } else { Todo::Copy });
                    false
                }
                Event::Cut => {
                    asked.push(Todo::Cut);
                    false
                }
                Event::Paste(text) => {
                    pasted = Some(text.clone());
                    false
                }
                _ => true,
            });
        });
        let key = |key| ctx.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key));
        // With Shift first, as a key without it matches with it held too.
        for k in [Key::ArrowDown, Key::ArrowUp, Key::PageDown, Key::PageUp, Key::Home, Key::End] {
            for _ in 0..ctx.input_mut(|i| i.count_and_consume_key(Modifiers::SHIFT, k)) {
                self.walk(k, true);
            }
        }
        for k in [
            Key::ArrowDown,
            Key::ArrowUp,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::PageDown,
            Key::PageUp,
            Key::Home,
            Key::End,
        ] {
            for _ in 0..key(k) {
                self.walk(k, false);
            }
        }
        if key(Key::Enter) > 0 {
            self.enter_row();
        }
        if key(Key::Escape) > 0 {
            self.leave_tree(ctx);
        }
        if key(Key::Delete) > 0 {
            asked.push(Todo::Delete);
        }
        // Only what was cut or copied here, and still is what the clipboard holds.
        if pasted.is_some_and(|text| self.explorer.clip.as_ref().is_some_and(|c| lines(&c.0) == text.replace("\r\n", "\n"))) {
            asked.push(Todo::Paste);
        }
        let picked = self.explorer.picks.main().map_or_else(|| self.root.clone(), Path::to_path_buf);
        for todo in asked {
            self.tree_do(todo, &picked, ctx);
        }
    }

    /// Move with a key. With `extend`, which is Shift, the rows on the way are picked.
    fn walk(&mut self, key: Key, extend: bool) {
        let rows = self.tree.rows();
        match tree::step(&rows, self.explorer.picks.lead(), key) {
            Some(Step::Pick(path)) if extend => {
                self.explorer.picks.click(&rows, &path, Pick::Range(false));
                self.explorer.reveal = true;
            }
            Some(Step::Pick(path)) => self.explorer.pick(&path),
            Some(Step::Fold(path, open)) => {
                self.explorer.picks.only(&path);
                self.tree.set_open(&path, open);
            }
            None => {}
        }
    }

    /// Enter: open or close a folder, or go to a file. With several rows picked, open their files.
    fn enter_row(&mut self) {
        if self.explorer.picks.many() {
            let lead = self.explorer.picks.main().map(Path::to_path_buf);
            let mut files: Vec<PathBuf> = self.explorer.picks.all().iter().filter(|p| p.is_file()).cloned().collect();
            // The one the keys are at comes last, so that it is the one in front.
            files.sort_by_key(|f| Some(f) == lead.as_ref());
            for file in files {
                self.open_from_tree(&file, true);
            }
            return;
        }
        let rows = self.tree.rows();
        let Some(row) = rows.iter().find(|r| Some(r.path.as_path()) == self.explorer.picks.main()) else {
            return;
        };
        if row.dir {
            self.tree.set_open(&row.path, !row.open);
        } else {
            self.open_from_tree(&row.path, true);
        }
    }

    /// Escape: forget what was cut, or go back to the code.
    fn leave_tree(&mut self, ctx: &egui::Context) {
        if self.explorer.clip.as_ref().is_some_and(|c| c.1) {
            self.explorer.clip = None;
            return;
        }
        self.explorer.let_go();
        ctx.memory_mut(|m| m.surrender_focus(tree_id()));
        self.focus_editor();
    }

    fn tree_do(&mut self, todo: Todo, path: &Path, ctx: &egui::Context) {
        // The project folder itself stays where it is.
        let root = path == self.root;
        let all = self.targets(path);
        let some = movable(&all, &self.root);
        match todo {
            Todo::Cut | Todo::Copy if !some.is_empty() => {
                // Also so that Ctrl+V arrives, which takes text on the clipboard.
                ctx.copy_text(lines(&some));
                self.explorer.clip = Some((some, todo == Todo::Cut));
            }
            Todo::CopyPath => ctx.copy_text(lines(&all)),
            Todo::CopyRelative => {
                let relative = all.iter().filter(|p| **p != self.root);
                let relative: Vec<String> = relative
                    .map(|p| p.strip_prefix(&self.root).unwrap_or(p).display().to_string().replace('\\', "/"))
                    .collect();
                if !relative.is_empty() {
                    ctx.copy_text(relative.join("\n"));
                }
            }
            Todo::Paste => self.paste(path, ctx),
            Todo::Rename if !root => self.ask_rename(path),
            Todo::Delete if !some.is_empty() => self.ask_delete(some, ctx),
            Todo::Reveal => {
                if let Err(e) = files::show_in_explorer(path, root) {
                    self.error = Some(format!("Couldn't open Explorer: {e}"));
                }
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    /// Whether something is still being done with files, which is then said.
    fn busy(&mut self) -> bool {
        let busy = self.explorer.job.is_some() || self.explorer.moving.is_some();
        if busy {
            self.say("Still busy with the files from before.");
        }
        busy
    }

    /// Whether `path` is there, saying so when it isn't.
    fn still_there(&mut self, path: &Path) -> bool {
        let there = files::exists(path);
        if !there {
            self.error = Some(format!("{} isn't there any more.", name_of(path)));
        }
        there
    }

    /// Do something with files in the background.
    fn work(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        codecraft_text::background::run(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        self.explorer.job = Some(rx);
    }

    fn ask_rename(&mut self, path: &Path) {
        if self.busy() || !self.still_there(path) {
            return;
        }
        let naming = Naming::new(name_of(path), path.is_dir());
        self.explorer.ask = Some(Ask::Rename {
            path: path.to_path_buf(),
            naming,
        });
    }

    fn ask_delete(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if self.busy() || !paths.iter().all(|p| self.still_there(p)) {
            return;
        }
        let folders: Vec<PathBuf> = paths.iter().filter(|p| is_folder(p)).cloned().collect();
        let count = (!folders.is_empty()).then(|| {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            codecraft_text::background::run(move || {
                let found = folders.iter().map(|f| files::count(f));
                let _ = tx.send(found.fold((0, 0), |all, one| (all.0 + one.0, all.1 + one.1)));
                ctx.request_repaint();
            });
            rx
        });
        self.explorer.ask = Some(Ask::Delete { paths, count, counted: None });
    }

    fn paste(&mut self, at: &Path, ctx: &egui::Context) {
        let Some((from, cut)) = self.explorer.clip.clone() else { return };
        // Pasting a folder onto itself puts the copy next to it.
        let folder = if at.is_dir() && !from.iter().any(|f| f == at) {
            Some(at)
        } else {
            at.parent()
        };
        if let Some(into) = folder {
            self.transfer(from, into, !cut, ctx);
        }
    }

    /// Move or copy each of `from` into the folder `into`, asking when a name is in use there.
    fn transfer(&mut self, from: Vec<PathBuf>, into: &Path, copy: bool, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        self.explorer.moving = Some(Transfer {
            many: from.len() > 1,
            rest: from.into(),
            into: into.to_path_buf(),
            copy,
            done: Vec::new(),
        });
        self.next_transfer(ctx);
    }

    /// Send what waits, until there is a question or something to wait for.
    fn next_transfer(&mut self, ctx: &egui::Context) {
        while self.explorer.ask.is_none() && self.explorer.job.is_none() {
            let Some(moving) = &mut self.explorer.moving else { return };
            let Some(from) = moving.rest.pop_front() else {
                return self.end_transfer();
            };
            let (into, copy) = (moving.into.clone(), moving.copy);
            self.send(&from, &into, copy, ctx);
        }
    }

    /// Everything that was sent is picked.
    fn end_transfer(&mut self) {
        let Some(done) = self.explorer.moving.take().map(|m| m.done) else { return };
        if done.len() > 1 {
            done.iter().for_each(|path| self.tree.reveal(path));
            self.explorer.picks.set(&done);
            self.explorer.reveal = true;
        }
    }

    /// Move or copy `from` into the folder `into`.
    fn send(&mut self, from: &Path, into: &Path, copy: bool, ctx: &egui::Context) {
        if !self.still_there(from) {
            self.explorer.clip = None;
            self.explorer.moving = None;
            return;
        }
        let (name, dir) = (name_of(from), is_folder(from));
        if dir && files::within(from, into) {
            self.error = Some(format!("{name} can't go into itself."));
            self.explorer.moving = None;
            return;
        }
        if from.parent() == Some(into) && !copy {
            return;
        }
        let to = into.join(&name);
        if files::exists(&to) {
            let naming = Naming::new(files::free_name(into, &name, dir), dir);
            self.explorer.ask = Some(Ask::Taken {
                from: from.to_path_buf(),
                into: into.to_path_buf(),
                copy,
                naming,
            });
        } else {
            self.carry(from, &to, copy, ctx);
        }
    }

    /// Move or copy `from` to `to`, which is free.
    fn carry(&mut self, from: &Path, to: &Path, copy: bool, ctx: &egui::Context) {
        if let Some(moving) = &mut self.explorer.moving {
            moving.done.push(to.to_path_buf());
        }
        if copy {
            let (from, to) = (from.to_path_buf(), to.to_path_buf());
            self.work(ctx, move || {
                let result = files::copy(&from, &to).map_err(|e| e.to_string());
                Done::Copied { to, result }
            });
            return;
        }
        // What was cut is pasted now, and the rest of it still waits.
        let before = self.explorer.clip.clone();
        if let Some((cut, true)) = &mut self.explorer.clip {
            cut.retain(|c| c != from);
        }
        if let Err(e) = self.relocate(from, to, ctx) {
            self.explorer.clip = before;
            self.explorer.moving = None;
            self.error = Some(e);
            return;
        }
        match &self.explorer.clip {
            Some((cut, true)) if cut.is_empty() => self.explorer.clip = None,
            // The clipboard keeps holding what is left, for Ctrl+V.
            Some((cut, true)) if before.is_some_and(|b| b.0.len() > cut.len()) => ctx.copy_text(lines(cut)),
            _ => {}
        }
    }

    /// The tabs of what is at or in `path`, the last first, so that closing one doesn't move the rest.
    fn tabs_in(&self, path: &Path) -> Vec<usize> {
        let in_it = |i: &usize| self.tabs[*i].path().is_some_and(|p| p.starts_with(path));
        (0..self.tabs.len()).rev().filter(in_it).collect()
    }

    /// Give a file or folder another name or place. Open tabs, breakpoints, history and the rest go along.
    fn relocate(&mut self, old: &Path, new: &Path, ctx: &egui::Context) -> Result<(), String> {
        let name = name_of(new);
        if files::taken(old, new) {
            return Err(format!("{name} is already there."));
        }
        // Tabs can be left from a file that had the new name before.
        let left: Vec<usize> = self
            .tabs_in(new)
            .into_iter()
            .filter(|i| !self.tabs[*i].path().is_some_and(|p| p.starts_with(old)))
            .collect();
        if left.iter().any(|i| self.tabs[*i].buffer.is_modified()) {
            return Err(format!("{name} is open with unsaved changes. Save or close that tab first."));
        }
        for i in left {
            self.close_now(i);
        }
        self.keep_breakpoints();
        // Read before the move, as only those of files that are there are listed.
        let points: Vec<(PathBuf, PathBuf, BTreeSet<usize>)> = self
            .breakpoints
            .for_run()
            .into_iter()
            .filter_map(|(was, lines)| Some((follow(&was, old, new)?, was, lines)))
            .map(|(now, was, lines)| (was, now, lines.into_iter().collect()))
            .collect();
        let open = self.tree.open_folders(old);
        files::rename(old, new).map_err(|e| format!("Couldn't move {}: {e}", name_of(old)))?;
        for (was, now, lines) in points {
            self.breakpoints.set(&was, &BTreeSet::new());
            self.breakpoints.set(&now, &lines);
        }
        if let Err(e) = self.breakpoints.save() {
            self.error = Some(format!("Couldn't save the breakpoints: {e}"));
        }
        self.follow_move(old, new);
        self.show_moved(old, new, open, ctx);
        let (old, new) = (old.to_path_buf(), new.to_path_buf());
        self.work(ctx, move || Done::Told(git::moved(&old, &new)));
        Ok(())
    }

    /// Everything in the app that goes by the old path now goes by the new one.
    fn follow_move(&mut self, old: &Path, new: &Path) {
        for tab in &mut self.tabs {
            if let Some(path) = tab.path().and_then(|p| follow(p, old, new)) {
                tab.renamed(&path);
                tab.set_problems(self.servers.problems(&path));
            }
        }
        self.history.moved(old, new);
        self.changes.moved(old, new);
        let moved = |path: &mut PathBuf| {
            if let Some(now) = follow(path, old, new) {
                *path = now;
            }
        };
        self.recent.iter_mut().for_each(moved);
        self.back.iter_mut().chain(&mut self.forward).for_each(|place| moved(&mut place.0));
        let e = &mut self.explorer;
        e.followed.iter_mut().for_each(moved);
        e.picks.moved(old, new);
        e.clip.iter_mut().flat_map(|c| &mut c.0).for_each(moved);
        self.complete.close();
        self.tips.close();
    }

    /// Show the tree as it is after a move, with the folders still open that were.
    fn show_moved(&mut self, old: &Path, new: &Path, open: Vec<PathBuf>, ctx: &egui::Context) {
        let folders: BTreeSet<PathBuf> = [old, new].iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
        self.tree.refresh(Some(&folders));
        self.tree.reveal(new);
        for folder in open.iter().filter_map(|f| follow(f, old, new)) {
            self.tree.reveal(&folder);
            self.tree.set_open(&folder, true);
        }
        self.explorer.pick(new);
        self.files_moved(ctx);
    }

    /// Files came or went.
    fn files_moved(&mut self, ctx: &egui::Context) {
        if self.watch.is_none() {
            self.index.rescan();
        }
        self.check_files();
        self.refresh_git(ctx);
    }

    /// Save what isn't saved in `path`, so that the Recycle Bin gets all of it. Returns whether that worked.
    fn save_in(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        let unsaved: Vec<usize> = self.tabs_in(path).into_iter().filter(|i| self.tabs[*i].buffer.is_modified()).collect();
        let saved = unsaved.into_iter().all(|i| self.save(i, ctx));
        self.keep_breakpoints();
        saved
    }

    /// Close the tabs of what is gone. Those typed in since stay.
    fn close_gone(&mut self, path: &Path) {
        let had = self.explorer.had_focus;
        for i in self.tabs_in(path) {
            if !self.tabs[i].buffer.is_modified() {
                self.close_now(i);
            }
        }
        if had {
            self.stay_in_tree();
        }
    }

    /// Move to the Recycle Bin, never delete for good.
    fn delete(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if !paths.iter().all(|p| self.save_in(p, ctx)) {
            return;
        }
        let rows: Vec<PathBuf> = self.tree.rows().into_iter().map(|r| r.path).collect();
        let next = row_after(&rows, &paths);
        let said = match paths.as_slice() {
            [one] => format!("{} is in the Recycle Bin.", name_of(one)),
            more => format!("{} are in the Recycle Bin.", what(more)),
        };
        self.work(ctx, move || {
            let mut gone = Vec::new();
            let mut result = Ok(());
            for path in paths {
                if let Err(e) = trash::delete(&path) {
                    result = Err(format!("Couldn't move {} to the Recycle Bin: {e}", name_of(&path)));
                    break;
                }
                gone.push(path);
            }
            Done::Deleted { gone, next, said, result }
        });
    }

    /// Move what has the name to the Recycle Bin, then move or copy `from` there.
    fn replace(&mut self, from: &Path, to: &Path, copy: bool, ctx: &egui::Context) {
        if !self.still_there(from) || !self.save_in(to, ctx) {
            self.explorer.moving = None;
            return;
        }
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        self.work(ctx, move || {
            let result = trash::delete(&to).map_err(|e| e.to_string());
            Done::Cleared { from, to, copy, result }
        });
    }

    /// Take what was done in the background.
    pub fn tick_tree(&mut self, ctx: &egui::Context) {
        if let Some(Ask::Delete {
            count: Some(count), counted, ..
        }) = &mut self.explorer.ask
            && let Ok(found) = count.try_recv()
        {
            *counted = Some(found);
        }
        let Some(done) = self.explorer.job.as_ref().and_then(|j| j.try_recv().ok()) else {
            self.next_transfer(ctx);
            return;
        };
        self.explorer.job = None;
        match done {
            Done::Deleted { gone, next, said, result } => self.deleted(&gone, next, said, result, ctx),
            Done::Cleared {
                from,
                to,
                copy,
                result: Ok(()),
            } => {
                self.close_gone(&to);
                self.carry(&from, &to, copy, ctx);
            }
            Done::Cleared { to, result: Err(e), .. } => {
                self.explorer.moving = None;
                self.error = Some(format!("Nothing was replaced. {} couldn't go to the Recycle Bin: {e}", name_of(&to)));
            }
            Done::Copied { to, result } => self.copied(&to, result, ctx),
            Done::Told(result) => {
                if let Err(e) = result {
                    self.error = Some(format!("Git wasn't told about the move: {e}"));
                }
                self.refresh_git(ctx);
            }
        }
        self.next_transfer(ctx);
        ctx.request_repaint();
    }

    fn deleted(&mut self, gone: &[PathBuf], next: Option<PathBuf>, said: String, result: Result<(), String>, ctx: &egui::Context) {
        for path in gone {
            self.close_gone(path);
            if let Some((clip, _)) = &mut self.explorer.clip {
                clip.retain(|c| !c.starts_with(path));
            }
        }
        self.explorer.clip.take_if(|c| c.0.is_empty());
        match result {
            Ok(()) => {
                if let Some(next) = next {
                    self.explorer.pick(&next);
                    // The tab that is in front now doesn't take the picked row away.
                    self.explorer.followed = self.active.and_then(|i| self.tabs.get(i)).and_then(|t| t.path()).map(Path::to_path_buf);
                }
                self.say(said);
            }
            Err(e) => self.error = Some(e),
        }
        self.tree.refresh(None);
        self.files_moved(ctx);
    }

    fn copied(&mut self, to: &Path, result: Result<usize, String>, ctx: &egui::Context) {
        match result {
            Ok(0) => {}
            Ok(left) => self.say(format!("Copied. {left} {} left out.", if left == 1 { "link was" } else { "links were" })),
            Err(e) => {
                self.explorer.moving = None;
                self.error = Some(format!("Couldn't copy to {}: {e}", name_of(to)));
            }
        }
        self.tree.refresh(None);
        self.tree.reveal(to);
        if files::exists(to) {
            self.explorer.pick(to);
        }
        self.files_moved(ctx);
    }

    /// Follow a drag, and ask about the move when it is let go of over a folder.
    fn drag_tick(&mut self, ui: &Ui, over: Option<PathBuf>) {
        if self.explorer.drag.is_none() {
            return;
        }
        let copy = ui.input(|i| i.modifiers.command);
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.explorer.drag = None;
            self.explorer.over = None;
            return;
        }
        match &over {
            Some(folder) if self.explorer.over.as_ref().is_none_or(|o| o.0 != *folder) => {
                self.explorer.over = Some((folder.clone(), Instant::now()));
            }
            Some(_) => {}
            None => self.explorer.over = None,
        }
        if let Some((folder, since)) = &self.explorer.over {
            match HOVER_OPEN.checked_sub(since.elapsed()) {
                Some(wait) => ui.ctx().request_repaint_after(wait),
                None => self.tree.set_open(folder, true),
            }
        }
        if ui.input(|i| i.pointer.primary_down()) {
            self.drag_label(ui, over.as_deref(), copy);
            return;
        }
        let from = self.explorer.drag.take();
        self.explorer.over = None;
        if let (Some(from), Some(into)) = (from, over)
            && can_drop(&from, &into, copy)
        {
            // A copy next to the original asks for its name anyway.
            if from.iter().all(|f| f.parent() == Some(into.as_path())) {
                self.transfer(from, &into, copy, ui.ctx());
            } else {
                self.explorer.ask = Some(Ask::Drop { from, into, copy });
            }
        }
        ui.ctx().request_repaint();
    }

    /// What is being dragged, next to the pointer.
    fn drag_label(&self, ui: &Ui, over: Option<&Path>, copy: bool) {
        let (Some(from), Some(at)) = (&self.explorer.drag, ui.input(|i| i.pointer.latest_pos())) else {
            return;
        };
        let p = self.palette;
        let fits = over.is_some_and(|into| can_drop(from, into, copy));
        let cursor = if !fits {
            egui::CursorIcon::NoDrop
        } else if copy {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::Grabbing
        };
        ui.ctx().set_cursor_icon(cursor);
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tree-drag"));
        let painter = ui.ctx().layer_painter(layer);
        let label = match from.as_slice() {
            [one] => name_of(one),
            more => what(more),
        };
        let galley = painter.layout_no_wrap(label, icons::ui_font(13.0), p.text);
        let rect = egui::Rect::from_min_size(at + vec2(14.0, 8.0), galley.size() + vec2(16.0, 8.0));
        painter.rect(rect, self.radii().control, p.raised, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        painter.galley(rect.min + vec2(8.0, 4.0), galley, p.text);
    }

    /// How a folder is named in a question.
    fn folder_name(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.root) {
            Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
            _ => name_of(folder),
        }
    }

    /// The question that waits, if any.
    pub fn tree_dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.explorer.ask.take() else { return };
        self.explorer.ask = match ask {
            Ask::Rename { path, naming } => self.rename_window(path, naming, ctx),
            Ask::Delete { paths, count, counted } => self.delete_window(paths, count, counted, ctx),
            Ask::Drop { from, into, copy } => self.drop_window(from, into, copy, ctx),
            Ask::Taken { from, into, copy, naming } => self.taken_window(from, into, copy, naming, ctx),
        };
        if self.explorer.ask.is_none() {
            ctx.request_repaint();
        }
    }

    fn rename_window(&mut self, path: PathBuf, mut naming: Naming, ctx: &egui::Context) -> Option<Ask> {
        let title = if naming.dir { "Rename folder" } else { "Rename file" };
        let about = format!("A new name for {}", name_of(&path));
        match self.name_window(ctx, title, &about, &mut naming, &["Rename", "Cancel"]) {
            Some(0) => {
                let name = naming.name.clone();
                let to = path.parent()?.join(&name);
                let done = match trouble(&name) {
                    Some(wrong) => Err(wrong.to_owned()),
                    None if to == path => Ok(()),
                    None => self.relocate(&path, &to, ctx),
                };
                if let Err(wrong) = done {
                    naming.wrong = Some(wrong);
                    naming.fresh = true;
                    return Some(Ask::Rename { path, naming });
                }
                None
            }
            Some(_) => None,
            None => Some(Ask::Rename { path, naming }),
        }
    }

    fn delete_window(
        &mut self,
        paths: Vec<PathBuf>,
        count: Option<mpsc::Receiver<(usize, usize)>>,
        counted: Option<(usize, usize)>,
        ctx: &egui::Context,
    ) -> Option<Ask> {
        let (title, mut body) = match paths.as_slice() {
            [_] => {
                let kind = if count.is_some() { "folder" } else { "file" };
                let body = match (&count, counted.map(contents)) {
                    (None, _) => "It goes to the Recycle Bin.".to_owned(),
                    (_, None) => "It goes to the Recycle Bin, with everything in it.".to_owned(),
                    (_, Some(inside)) if inside.is_empty() => "It is empty. It goes to the Recycle Bin.".to_owned(),
                    (_, Some(inside)) => format!("It goes to the Recycle Bin, with the {inside} in it."),
                };
                (format!("Delete the {kind} {}?", what(&paths)), body)
            }
            _ => {
                let goes = match (&count, counted.map(contents)) {
                    (None, _) => "They go to the Recycle Bin.".to_owned(),
                    (_, None) => "They go to the Recycle Bin, with everything in the folders.".to_owned(),
                    (_, Some(inside)) if inside.is_empty() => "They go to the Recycle Bin.".to_owned(),
                    (_, Some(inside)) => format!("They go to the Recycle Bin, with the {inside} in them."),
                };
                (format!("Delete {}?", what(&paths)), format!("{}.\n\n{goes}", names(&paths)))
            }
        };
        let unsaved: Vec<String> = paths
            .iter()
            .flat_map(|path| self.tabs_in(path).into_iter().rev())
            .map(|i| &self.tabs[i])
            .filter(|t| t.buffer.is_modified())
            .map(|t| t.name.clone())
            .collect();
        match unsaved.as_slice() {
            [] => {}
            [one] => body.push_str(&format!("\n\n{one} has unsaved changes. They are saved into it first.")),
            more => body.push_str(&format!("\n\nThese have unsaved changes, which are saved first: {}.", more.join(", "))),
        }
        let (clicked, dismissed) = self.dialog(ctx, "delete-file", &title, &body, &["Delete", "Cancel"]);
        let choice = match clicked {
            Some(i) => i,
            None if dismissed => 1,
            None if ctx.input(|i| i.key_pressed(Key::Enter)) => 0,
            None => return Some(Ask::Delete { paths, count, counted }),
        };
        if choice == 0 {
            self.delete(paths, ctx);
        }
        None
    }

    fn drop_window(&mut self, from: Vec<PathBuf>, into: PathBuf, copy: bool, ctx: &egui::Context) -> Option<Ask> {
        let verb = if copy { "Copy" } else { "Move" };
        let title = format!("{verb} {}?", what(&from));
        let folder = self.folder_name(&into);
        let body = match from.as_slice() {
            [_] => format!("Into the folder {folder}."),
            more => format!("{}.\n\nInto the folder {folder}.", names(more)),
        };
        let (clicked, dismissed) = self.dialog(ctx, "drop-file", &title, &body, &[verb, "Cancel"]);
        let choice = match clicked {
            Some(i) => i,
            None if dismissed => 1,
            None if ctx.input(|i| i.key_pressed(Key::Enter)) => 0,
            None => return Some(Ask::Drop { from, into, copy }),
        };
        if choice == 0 {
            self.transfer(from, &into, copy, ctx);
        }
        // The name can be in use, which is the next question.
        self.explorer.ask.take()
    }

    fn taken_window(&mut self, from: PathBuf, into: PathBuf, copy: bool, mut naming: Naming, ctx: &egui::Context) -> Option<Ask> {
        let name = name_of(&from);
        let to = into.join(&name);
        // Not the file itself, and not a folder that it is in.
        let itself = to == from;
        let replaceable = !from.starts_with(&to);
        let verb = if copy { "Copy" } else { "Move" };
        let (title, about) = if replaceable {
            let folder = self.folder_name(&into);
            let about = format!("There is one in {folder}. Give this one another name, or replace that one, which then goes to the Recycle Bin.");
            (format!("\"{name}\" is already there"), about)
        } else {
            let about = if itself {
                "The name of the copy"
            } else {
                "The name is in use by a folder that it is in. Give it another one."
            };
            (format!("{verb} \"{name}\""), about.to_owned())
        };
        // With several on their way, one can be left out and the others still go.
        let many = self.explorer.moving.as_ref().is_some_and(|m| m.many);
        let buttons: &[&str] = match (replaceable, many) {
            (true, true) => &[verb, "Replace", "Skip", "Cancel"],
            (true, false) => &[verb, "Replace", "Cancel"],
            (false, true) => &[verb, "Skip", "Cancel"],
            (false, false) => &[verb, "Cancel"],
        };
        let clicked = self.name_window(ctx, &title, &about, &mut naming, buttons);
        let Some(button) = clicked.map(|i| buttons[i]) else {
            return Some(Ask::Taken { from, into, copy, naming });
        };
        match button {
            "Cancel" => self.explorer.moving = None,
            "Skip" => {}
            "Replace" => self.replace(&from, &to, copy, ctx),
            _ => {
                let new = into.join(&naming.name);
                let wrong = trouble(&naming.name).map(str::to_owned);
                let wrong = wrong.or_else(|| files::exists(&new).then(|| format!("{} is already there.", naming.name)));
                if wrong.is_some() {
                    naming.wrong = wrong;
                    naming.fresh = true;
                    return Some(Ask::Taken { from, into, copy, naming });
                }
                if self.still_there(&from) {
                    self.carry(&from, &new, copy, ctx);
                }
            }
        }
        None
    }

    /// A window with a field for a name, and buttons from right to left. Enter is the first button and
    /// Escape the last. Returns the one that was picked.
    fn name_window(&self, ctx: &egui::Context, title: &str, about: &str, naming: &mut Naming, buttons: &[&str]) -> Option<usize> {
        let p = self.palette;
        let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let mut picked = None;
        if key(Key::Escape) {
            picked = Some(buttons.len() - 1);
        }
        if key(Key::Enter) {
            picked = Some(0);
        }
        let frame = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(self.radii().popup)
            .inner_margin(egui::Margin::same(18));
        egui::Modal::new(egui::Id::unique("tree-name")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.label(RichText::new(title).font(icons::semibold(15.0)).color(p.text));
            ui.add_space(6.0);
            ui.label(RichText::new(about).color(p.muted));
            ui.add_space(8.0);
            let id = egui::Id::unique("tree-name-field");
            let mut field = egui::TextEdit::singleline(&mut naming.name)
                .id(id)
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(10, 7))
                .show(ui);
            if std::mem::take(&mut naming.fresh) {
                field.response.request_focus();
                let stem = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(naming.stem()));
                field.state.cursor.set_char_range(Some(stem));
                field.state.store(ui.ctx(), id);
            }
            if field.response.changed() {
                naming.wrong = None;
            }
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(naming.wrong.as_deref().unwrap_or_default()).color(p.error)).truncate());
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (i, label) in buttons.iter().enumerate() {
                    let mut button = appearance::plain_button(&p, label).min_size(vec2(84.0, 30.0));
                    if i == 0 {
                        button = button.fill(p.select);
                    }
                    if ui.add(button).clicked() {
                        picked = Some(i);
                    }
                }
            });
        });
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_has_to_go_somewhere_else() {
        let (root, a) = (Path::new("p"), Path::new("p").join("a"));
        let (file, other) = ([a.join("x.py")], root.join("y.py"));
        assert!(can_drop(&file, root, false));
        assert!(!can_drop(&file, &a, false) && can_drop(&file, &a, true));
        let folder = [a.clone()];
        assert!(!can_drop(&folder, &a, true) && !can_drop(&folder, &a.join("b"), false));
        // One of them is there already, and the other one still moves.
        assert!(can_drop(&[file[0].clone(), other], &a, false));
    }

    #[test]
    fn what_is_in_a_picked_folder_goes_with_it() {
        let path = |p: &str| PathBuf::from(p);
        let picked = ["p", "p/a", "p/a/x", "p/ab", "p/b/y"].map(path);
        assert_eq!(movable(&picked, Path::new("p")), ["p/a", "p/ab", "p/b/y"].map(path));
    }

    #[test]
    fn the_row_after_what_goes_is_picked() {
        let path = |p: &str| PathBuf::from(p);
        let rows = ["p", "p/a", "p/a/x", "p/b", "p/c"].map(path);
        assert_eq!(row_after(&rows, &["p/a", "p/c"].map(path)), Some(path("p/b")));
        assert_eq!(row_after(&rows, &["p/b", "p/c"].map(path)), Some(path("p/a/x")));
    }

    #[test]
    fn the_names_in_a_question_end_with_and() {
        let paths: Vec<PathBuf> = (1..=10).map(|n| PathBuf::from(n.to_string())).collect();
        assert_eq!(names(&paths[..1]), "1");
        assert_eq!(names(&paths[..3]), "1, 2 and 3");
        assert_eq!(names(&paths), "1, 2, 3, 4, 5, 6, 7, 8 and 2 more");
    }

    #[test]
    fn the_name_is_selected_up_to_its_ending() {
        let stem = |name: &str, dir| Naming::new(name.to_owned(), dir).stem();
        assert_eq!(
            (stem("user.test.py", false), stem(".env", false), stem("v1.2", true), stem("héllo.ts", false)),
            (9, 4, 4, 5)
        );
    }

    #[test]
    fn what_goes_is_said_in_words() {
        assert_eq!(contents((3, 1)), "3 files and 1 folder");
        assert_eq!(contents((1, 0)), "1 file");
        assert_eq!(contents((0, 2)), "2 folders");
        assert_eq!(contents((0, 0)), "");
    }
}
