//! The Git window: the changed files to pick from, the message, and the buttons for what `vcs.rs` does.
//! Also what is asked before something can be lost.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use codecraft_theme::Palette;
use egui::{Event, Key, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::commands::{self, Command};
use crate::git::{Change, Doing, File, Kind, Repo};
use crate::icons::{self, Icon, Tone};
use crate::tools::Tool;
use crate::vcs::{Job, Next, Task, Trouble};
use crate::{App, branches, empty_state};

const ROW_H: f32 = 24.0;
/// From this width on, the message is next to the files.
const WIDE: f32 = 560.0;
/// After this long, Git is probably waiting for the user.
const SLOW: Duration = Duration::from_secs(20);

/// Asked before it is done.
#[derive(Clone, Debug)]
enum Ask {
    /// Local history has what is lost, or it doesn't.
    Undo(File, bool),
    Publish {
        branch: String,
        remote: String,
    },
    Delete(String),
    Cancel(Doing),
}

#[derive(Default)]
pub struct Git {
    message: String,
    /// What Git suggested as the message, so it is put there only once.
    suggested: String,
    /// Files that were ticked or unticked by hand.
    ticks: HashMap<PathBuf, bool>,
    picked: Option<PathBuf>,
    /// Scroll to the picked one.
    reveal: bool,
    /// Give the message the keyboard on the next frame.
    write: bool,
    had_focus: bool,
    job: Option<Job>,
    trouble: Option<Trouble>,
    ask: Option<Ask>,
    pub branches: branches::Branches,
}

impl Git {
    pub fn is_asking(&self) -> bool {
        self.ask.is_some()
    }

    /// Whether a file goes into the next commit.
    fn takes(&self, file: &File, doing: Option<Doing>) -> bool {
        forced(file, doing) || self.ticks.get(&file.path).copied().unwrap_or(file.kind != Kind::New)
    }

    fn tick(&mut self, file: &File, on: bool) {
        self.ticks.insert(file.path.clone(), on);
    }
}

/// What finishes a merge takes everything that is part of it.
fn forced(file: &File, doing: Option<Doing>) -> bool {
    doing.is_some() && (file.staged || file.kind == Kind::Conflict)
}

/// A line in the list.
#[derive(Clone, Copy)]
enum Row {
    /// Above the changed files, or above the new ones.
    Head(bool),
    File(usize),
}

/// What the list wants done.
enum Act {
    Diff(PathBuf),
    Open(PathBuf),
    Undo(File),
    Commit(bool),
}

fn rows(files: &[File]) -> Vec<Row> {
    let mut rows = Vec::new();
    for new in [false, true] {
        let mut part = (0..files.len()).filter(|i| (files[*i].kind == Kind::New) == new).peekable();
        if part.peek().is_some() {
            rows.push(Row::Head(new));
            rows.extend(part.map(Row::File));
        }
    }
    rows
}

impl App {
    /// The changed files, with those that only have unsaved changes.
    fn git_files(&self) -> Vec<File> {
        let Some(repo) = &self.repo else { return Vec::new() };
        let mut files = repo.files.clone();
        for tab in self.tabs.iter().filter(|t| t.buffer.is_modified() && t.head.is_some()) {
            let Some(path) = tab.path().filter(|p| p.starts_with(&repo.top)) else {
                continue;
            };
            if repo.change(path).is_none() {
                files.push(File {
                    path: path.to_path_buf(),
                    change: Change::Modified,
                    kind: Kind::Known,
                    staged: false,
                });
            }
        }
        files
    }

    /// Start something with Git. Unsaved changes are saved first when it is about the files.
    pub fn start_git(&mut self, task: Task, ctx: &egui::Context) {
        let Some(top) = self.repo.as_ref().map(|r| r.top.clone()) else {
            return self.say("This folder isn't in a Git repository.");
        };
        if self.git.job.is_some() {
            return self.say("Git is still busy with something else.");
        }
        if !matches!(task, Task::Push(_) | Task::Fetch | Task::Delete { .. }) && !self.save_all(ctx) {
            return;
        }
        self.git.trouble = None;
        self.git.job = Some(Job::start(&top, task, ctx));
    }

    /// Take what Git is done with.
    pub fn tick_vcs(&mut self, ctx: &egui::Context) {
        let Some(outcome) = self.git.job.as_ref().and_then(Job::done) else {
            if self.git.job.is_some() {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            return;
        };
        let Some(job) = self.git.job.take() else { return };
        if let Task::Commit { files, .. } = &job.task
            && outcome.as_ref().map_or_else(|t| t.committed, |_| true)
        {
            self.git.message.clear();
            for file in files {
                self.git.ticks.remove(&file.path);
            }
        }
        if let (Task::Undo(files), Ok(_)) = (&job.task, &outcome) {
            // Those in the recycle bin.
            for file in files.iter().filter(|f| !f.path.exists()) {
                if let Some(i) = self.tabs.iter().position(|t| t.path() == Some(&file.path) && !t.buffer.is_modified()) {
                    self.close_now(i);
                }
            }
        }
        match outcome {
            Ok(note) => self.say(note),
            Err(trouble) => self.git_trouble(trouble),
        }
        self.refresh_git(ctx);
        self.check_files();
        ctx.request_repaint();
    }

    fn git_trouble(&mut self, mut trouble: Trouble) {
        if trouble.committed {
            trouble.text = format!("Committed, but not pushed: {}", trouble.text);
        }
        match trouble.next.clone() {
            Some(Next::Publish { branch, remote }) => self.git.ask = Some(Ask::Publish { branch, remote }),
            Some(Next::Delete(name)) => self.git.ask = Some(Ask::Delete(name)),
            _ => {
                self.git.trouble = Some(trouble);
                if !self.tools.is_open(Tool::Git) {
                    self.show_window(Tool::Git);
                }
            }
        }
    }

    /// Show the Git window, ready for a message.
    pub fn start_commit(&mut self, ctx: &egui::Context) {
        self.save_all(ctx);
        self.show_window(Tool::Git);
        self.git.write = true;
    }

    fn commit(&mut self, push: bool, ctx: &egui::Context) {
        let doing = self.repo.as_ref().and_then(|r| r.doing);
        let files: Vec<File> = self.git_files().into_iter().filter(|f| self.git.takes(f, doing)).collect();
        let missing = match () {
            () if self.git.message.trim().is_empty() && doing != Some(Doing::Rebase) => "Write what you changed first.",
            () if files.is_empty() && doing.is_none() => "Tick the files to commit first.",
            () => {
                let message = self.git.message.clone();
                let push = push && doing != Some(Doing::Rebase);
                return self.start_git(Task::Commit { message, files, doing, push }, ctx);
            }
        };
        self.git.trouble = Some(Trouble {
            text: missing.to_owned(),
            next: None,
            committed: false,
        });
        self.git.write = self.git.message.trim().is_empty();
    }

    /// Ask to undo what changed in the picked file, or else in the active one.
    pub fn undo_changes(&mut self) {
        let active = || self.active.and_then(|i| self.tabs.get(i)).and_then(|t| t.path());
        let picked = self.git.picked.as_deref().filter(|_| self.git.had_focus && self.tools.is_open(Tool::Git));
        let Some(path) = picked.or_else(active).map(Path::to_path_buf) else { return };
        match self.git_files().into_iter().find(|f| f.path == path) {
            Some(file) => self.ask_undo(file),
            None => self.say("No changes in this file since the last commit."),
        }
    }

    fn ask_undo(&mut self, file: File) {
        if file.kind == Kind::Conflict {
            return self.say("This file has a conflict. Choose between the lines, or cancel the merge in the Git window.");
        }
        if file.path.is_dir() {
            return self.say("This folder has a repository of its own.");
        }
        let mut kept = file.change == Change::Removed && !file.path.exists();
        if let Ok(text) = std::fs::read_to_string(&file.path) {
            kept = self.history.keep_text(&file.path, &text);
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.path() == Some(&file.path) && !t.is_gone()) {
            self.history.keep(tab);
        }
        self.git.ask = Some(Ask::Undo(file, kept));
    }

    /// What is asked before something is lost or shared.
    pub fn git_dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.git.ask.clone() else { return };
        let (title, body, button) = match &ask {
            Ask::Undo(file, kept) => {
                let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                let body = match (file.kind, file.change, kept) {
                    (Kind::New | Kind::Added, ..) => "It isn't in a commit yet, so the file goes to the recycle bin.",
                    (_, Change::Removed, _) => "The file comes back as it was in the last commit.",
                    (_, _, true) => "It goes back to how it was in the last commit. What you have now stays in local history.",
                    _ => "It goes back to how it was in the last commit. Local history doesn't keep this file, so what you have now is lost.",
                };
                (format!("Undo the changes in {name}?"), body.to_owned(), "Undo changes")
            }
            Ask::Publish { branch, remote } => {
                let body = format!("{remote} doesn't have this branch yet. Pushing makes it there, and from then on they belong together.");
                (format!("Push {branch} as a new branch?"), body, "Push")
            }
            Ask::Delete(name) => {
                let body = "It has commits that aren't merged into this branch or its own one on the remote. They would be hard to get back.";
                (format!("Delete {name} anyway?"), body.to_owned(), "Delete")
            }
            Ask::Cancel(doing) => {
                let body = "Everything goes back to how it was before it started. Conflicts you already solved are lost.";
                (format!("Cancel the {}?", doing.name()), body.to_owned(), "Go back")
            }
        };
        let (clicked, dismissed) = self.dialog(ctx, "git-ask", &title, &body, &[button, "Keep it as it is"]);
        // The others can pop up while typing, or lose something for good.
        let enter = matches!(ask, Ask::Undo(_, true)) && ctx.input(|i| i.key_pressed(Key::Enter));
        let yes = clicked == Some(0) || enter;
        if !yes && clicked.is_none() && !dismissed {
            return;
        }
        self.git.ask = None;
        ctx.request_repaint();
        if !yes {
            return;
        }
        let task = match ask {
            Ask::Undo(file, _) => Task::Undo(vec![file]),
            Ask::Publish { remote, .. } => Task::Push(Some(remote)),
            Ask::Delete(name) => Task::Delete { name, force: true },
            Ask::Cancel(doing) => Task::Cancel(doing),
        };
        self.start_git(task, ctx);
    }

    pub fn git_body(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(repo) = self.repo.take() else {
            let looking = self.repo_rx.is_some();
            let none = "This folder is not in a Git repository, or Git is not installed.";
            return empty_state(ui, &p, if looking { "Looking for changes…" } else { none });
        };
        if repo.message != self.git.suggested {
            self.git.suggested = repo.message.clone();
            if self.git.message.trim().is_empty() {
                self.git.message = repo.message.clone();
            }
        }
        self.repo = Some(repo);
        let files = self.git_files();
        let Some(repo) = self.repo.take() else { return };
        let radius = self.radii().small;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut run = self.git.bar(ui, &p, radius, &repo, &files);
        let next = self.git.state(ui, &p, radius, repo.doing);

        let rest = ui.available_rect_before_wrap();
        let wide = rest.width() >= WIDE;
        let (list, below) = if wide {
            let at = rest.right() - (rest.width() * 0.42).clamp(260.0, 460.0);
            (rest.with_max_x(at), rest.with_min_x(at))
        } else {
            // The buttons need two rows when it is narrow.
            let buttons = if rest.width() < 230.0 { 64.0 } else { 34.0 };
            let height = (rest.height() * 0.45).clamp(buttons + 46.0, buttons + 110.0);
            let at = rest.bottom() - height;
            (rest.with_max_y(at), rest.with_min_y(at))
        };
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt("git-files").max_rect(list));
        part.set_clip_rect(list.intersect(ui.clip_rect()));
        let (mut act, in_list) = self.git.list(&mut part, &p, &repo, &files);
        let line = Stroke::new(1.0, p.line_soft);
        if wide {
            ui.painter().vline(below.left(), below.y_range(), line);
        } else {
            ui.painter().hline(below.x_range(), below.top(), line);
        }
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt("git-message").max_rect(below.shrink2(vec2(8.0, 6.0))));
        part.set_clip_rect(below.intersect(ui.clip_rect()));
        let (push, in_message) = self.git.write(&mut part, &p, repo.doing);
        act = push.map(Act::Commit).or(act);
        self.repo = Some(repo);

        let focused = in_list || in_message;
        if self.git.had_focus && !focused && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.focus_editor();
        }
        self.git.had_focus = focused;
        match next {
            Some(Go::Pull) => run = Some(Command::Pull),
            Some(Go::Cancel(doing)) => self.git.ask = Some(Ask::Cancel(doing)),
            None => {}
        }
        match run {
            Some(Command::UndoChanges) => act = files.iter().find(|f| Some(&f.path) == self.git.picked.as_ref()).cloned().map(Act::Undo),
            Some(Command::Compare) => act = self.git.picked.clone().map(Act::Diff),
            Some(command) => self.run(command, ui.ctx()),
            None => {}
        }
        match act {
            Some(Act::Diff(path)) => self.open_diff(&path),
            Some(Act::Open(path)) => self.open(&path),
            Some(Act::Undo(file)) => self.ask_undo(file),
            Some(Act::Commit(push)) => self.commit(push, ui.ctx()),
            None => {}
        }
    }
}

/// The box at the start of a row.
fn tick_box(ui: &mut Ui, p: &Palette, row: Rect, id: impl std::hash::Hash + std::fmt::Debug, check: egui::Checkbox, enabled: bool) -> egui::Response {
    let place = Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(16.0, 16.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(place));
    ui.spacing_mut().interact_size = vec2(16.0, 16.0);
    ui.spacing_mut().icon_width = 16.0;
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.faint);
    ui.add_enabled(enabled, check)
}

/// What was clicked in what went wrong.
enum Go {
    Pull,
    Cancel(Doing),
}

impl Git {
    /// The buttons at the top.
    fn bar(&self, ui: &mut Ui, p: &Palette, radius: u8, repo: &Repo, files: &[File]) -> Option<Command> {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("git-bar").max_rect(bar).layout(layout));
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(6.0);
        let picked = files.iter().find(|f| Some(&f.path) == self.picked.as_ref());
        let on = |yes: bool| if yes { Tone::Normal } else { Tone::Disabled };
        let free = on(self.job.is_none());
        let far = |word: &str, join: &str| repo.upstream.as_ref().map_or(word.to_owned(), |u| format!("{word} {join} {u}"));
        let (pull, push) = (far("Pull", "from"), far("Push", "to"));
        let mut run = None;
        for (icon, label, command, tone) in [
            (Icon::Fetch, "Fetch: see what is new on the remote", Command::Fetch, free),
            (Icon::ArrowDown, &pull, Command::Pull, free),
            (Icon::ArrowUp, &push, Command::Push, free),
            (Icon::Diff, "Show changes", Command::Compare, on(picked.is_some())),
            (
                Icon::Undo,
                "Undo the changes in this file",
                Command::UndoChanges,
                on(picked.is_some() && self.job.is_none()),
            ),
        ] {
            if icons::icon_button(&mut ui, p, radius, 24.0, icon, &commands::tip(label, command), tone).clicked() {
                run = Some(command);
            }
        }
        let words = match (repo.ahead, repo.behind) {
            (0, 0) => return run,
            (n, 0) => format!("{n} to push"),
            (0, n) => format!("{n} to pull"),
            (a, b) => format!("{a} to push, {b} to pull"),
        };
        ui.add_space(6.0);
        let room = ui.available_width() - 6.0;
        if room > 50.0 {
            let text = icons::short(&ui, &words, icons::ui_font(12.0), p.muted, room);
            let (rect, resp) = ui.allocate_exact_size(text.size(), Sense::hover());
            ui.painter().galley(rect.min, text, p.muted);
            resp.on_hover_text(words);
        }
        run
    }

    /// What Git is busy with, what went wrong, and what isn't finished.
    fn state(&mut self, ui: &mut Ui, p: &Palette, radius: u8, doing: Option<Doing>) -> Option<Go> {
        let mut go = None;
        let frame = egui::Frame::new().fill(p.raised).inner_margin(egui::Margin::symmetric(10, 6));
        if let Some(job) = &self.job {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.muted));
                    ui.add(egui::Label::new(RichText::new(job.task.label()).color(p.text)).truncate());
                    if job.task.can_stop() && ui.small_button("Stop").clicked() {
                        job.stop();
                    }
                });
                if job.task.can_stop() && job.since.elapsed() > SLOW {
                    let hint = "This takes long. Git may be waiting for you in a sign-in window.";
                    ui.label(RichText::new(hint).size(12.0).color(p.muted));
                }
            });
        }
        let mut close = false;
        if let Some(trouble) = &self.trouble {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let width = ui.available_width() - 24.0;
                    let area = egui::ScrollArea::vertical().id_salt("git-trouble").max_height(120.0).max_width(width);
                    area.show(ui, |ui| {
                        ui.set_width(width);
                        ui.add(egui::Label::new(RichText::new(&trouble.text).color(p.text)).wrap().selectable(true));
                    });
                    close = icons::icon_button(ui, p, radius, 20.0, Icon::X, "Close", Tone::Normal).clicked();
                });
                if trouble.next == Some(Next::Pull) {
                    ui.add_space(4.0);
                    if crate::appearance::button(ui, p, "Pull").clicked() {
                        go = Some(Go::Pull);
                    }
                }
            });
            ui.painter().hline(ui.min_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, p.line_soft));
        }
        if close {
            self.trouble = None;
        }
        if let Some(doing) = doing {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                let text = format!("A {} isn't finished. Solve the conflicts if there are any, then commit.", doing.name());
                ui.add(egui::Label::new(RichText::new(text).color(p.modified_text)).wrap());
                ui.add_space(4.0);
                if self.job.is_none() && crate::appearance::button(ui, p, "Cancel it…").clicked() {
                    go = Some(Go::Cancel(doing));
                }
            });
        }
        go
    }

    /// The files. Returns what to do, and whether the keyboard is here.
    fn list(&mut self, ui: &mut Ui, p: &Palette, repo: &Repo, files: &[File]) -> (Option<Act>, bool) {
        let id = egui::Id::unique("git-files-keys");
        if files.is_empty() {
            let on = if repo.branch.is_empty() {
                String::new()
            } else {
                format!(" on {}", repo.branch)
            };
            empty_state(ui, p, &format!("No local changes{on}."));
            return (None, false);
        }
        ui.interact(ui.max_rect(), id, Sense::focusable_noninteractive());
        let focused = ui.memory(|m| m.has_focus(id));
        let rows = rows(files);
        let mut act = None;
        if focused {
            let filter = egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: false,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
            act = self.keys(ui, &rows, files, repo.doing);
        }
        let mut area = egui::ScrollArea::vertical().id_salt("git-list").auto_shrink(false);
        if std::mem::take(&mut self.reveal) {
            let at = rows
                .iter()
                .position(|r| matches!(r, Row::File(i) if Some(&files[*i].path) == self.picked.as_ref()));
            let place = ui.scope_id().with("git-list-offset");
            let old: f32 = ui.data(|d| d.get_temp(place)).unwrap_or(0.0);
            let y = at.unwrap_or(0) as f32 * ROW_H;
            area = area.vertical_scroll_offset(old.clamp((y + ROW_H - ui.available_height()).max(0.0), y));
        }
        let out = area.show_rows(ui, ROW_H, rows.len(), |ui, shown| {
            for row in &rows[shown] {
                match row {
                    Row::Head(new) => self.head(ui, p, *new, files, repo.doing),
                    Row::File(i) => {
                        let (resp, wanted) = self.row(ui, p, repo, &files[*i], focused);
                        if resp.clicked() || resp.secondary_clicked() {
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                        act = wanted.or(act.take());
                    }
                }
            }
        });
        let place = ui.scope_id().with("git-list-offset");
        ui.data_mut(|d| d.insert_temp(place, out.state.clamped_offset().y));
        (act, focused)
    }

    fn keys(&mut self, ui: &Ui, rows: &[Row], files: &[File], doing: Option<Doing>) -> Option<Act> {
        let order: Vec<&File> = rows.iter().filter_map(|r| if let Row::File(i) = r { files.get(*i) } else { None }).collect();
        let at = order.iter().position(|f| Some(&f.path) == self.picked.as_ref());
        let press = |m, key| ui.input_mut(|i| i.consume_key(m, key));
        if press(Modifiers::COMMAND, Key::Enter) {
            return Some(Act::Commit(false));
        }
        if press(Modifiers::COMMAND | Modifiers::ALT, Key::K) {
            return Some(Act::Commit(true));
        }
        let step = isize::from(press(Modifiers::NONE, Key::ArrowDown)) - isize::from(press(Modifiers::NONE, Key::ArrowUp));
        if step != 0 {
            let to = at.map_or(0, |a| a.saturating_add_signed(step).min(order.len() - 1));
            self.picked = order.get(to).map(|f| f.path.clone());
            self.reveal = true;
            return None;
        }
        let file = *order.get(at?)?;
        if press(Modifiers::NONE, Key::Space) {
            self.tick(file, !self.takes(file, doing));
        }
        if press(Modifiers::NONE, Key::F4) && file.path.is_file() {
            return Some(Act::Open(file.path.clone()));
        }
        (press(Modifiers::NONE, Key::Enter) || press(Modifiers::COMMAND, Key::D)).then(|| Act::Diff(file.path.clone()))
    }

    /// The name of a group, with a tick for all in it.
    fn head(&mut self, ui: &mut Ui, p: &Palette, new: bool, files: &[File], doing: Option<Doing>) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let part: Vec<&File> = files.iter().filter(|f| (f.kind == Kind::New) == new).collect();
        let ticked = part.iter().filter(|f| self.takes(f, doing)).count();
        let mut all = ticked == part.len();
        let name = if new { "New files" } else { "Changes" };
        let check = egui::Checkbox::without_text(&mut all).indeterminate(ticked > 0 && ticked < part.len());
        let clicked = tick_box(ui, p, rect, name, check, true);
        if clicked.on_hover_text("Tick or untick all of these").clicked() || resp.clicked() {
            let on = ticked < part.len();
            for file in part.iter().copied() {
                self.tick(file, on);
            }
        }
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let text = painter.layout_no_wrap(name.to_owned(), icons::semibold(12.5), p.text);
        let x = rect.left() + 30.0;
        let count = painter.layout_no_wrap(part.len().to_string(), icons::ui_font(12.0), p.faint);
        let at = pos2(x + text.size().x + 6.0, rect.center().y - count.size().y / 2.0);
        painter.galley(pos2(x, rect.center().y - text.size().y / 2.0), text, p.text);
        painter.galley(at, count, p.faint);
    }

    fn row(&mut self, ui: &mut Ui, p: &Palette, repo: &Repo, file: &File, focused: bool) -> (egui::Response, Option<Act>) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let picked = self.picked.as_ref() == Some(&file.path);
        if picked {
            ui.painter().rect_filled(rect, 0.0, if focused { p.select } else { p.plate() });
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, p.hover);
        }
        let mut on = self.takes(file, repo.doing);
        let must = forced(file, repo.doing);
        if tick_box(ui, p, rect, &file.path, egui::Checkbox::without_text(&mut on), !must).changed() {
            self.tick(file, on);
        }
        let (word, color) = match (file.kind, file.change) {
            (Kind::Conflict, _) => ("conflict", p.error),
            (Kind::New, _) => ("new", p.added_text),
            (_, Change::Modified) => ("modified", p.modified_text),
            (_, Change::Added) => ("added", p.added_text),
            (_, Change::Removed) => ("removed", p.removed),
        };
        let y = rect.center().y;
        icons::file_badge(ui, p, &file.path, pos2(rect.left() + 38.0, y));
        let rel = file.path.strip_prefix(&repo.top).unwrap_or(&file.path);
        // Just the first letter when it is narrow.
        let tag = if rect.width() < 240.0 { word[..1].to_uppercase() } else { word.to_owned() };
        let tag = ui
            .painter()
            .layout_no_wrap(tag, icons::ui_font(12.0), if file.kind == Kind::Conflict { color } else { p.faint });
        let left = rect.left() + 52.0;
        let right = rect.right() - 12.0 - tag.size().x;
        ui.painter().galley(pos2(right, y - tag.size().y / 2.0), tag, p.faint);
        let name = rel.file_name().unwrap_or_default().to_string_lossy();
        let name = icons::short(ui, &name, icons::ui_font(13.0), color, right - left - 6.0);
        let after = left + name.size().x + 8.0;
        ui.painter().galley(pos2(left, y - name.size().y / 2.0), name, color);
        let folder = rel.parent().unwrap_or(Path::new("")).display().to_string();
        if right - after > 36.0 {
            let folder = icons::short(ui, &folder, icons::ui_font(12.0), p.faint, right - after - 6.0);
            ui.painter().galley(pos2(after, y - folder.size().y / 2.0), folder, p.faint);
        }
        let label = format!("{}, {word}", rel.display());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, &label));
        if resp.clicked() || resp.secondary_clicked() {
            self.picked = Some(file.path.clone());
        }
        let mut act = resp.double_clicked().then(|| Act::Diff(file.path.clone()));
        resp.context_menu(|ui| {
            let button = |label: &str, command| {
                let keys = commands::keys(command);
                egui::Button::new(label.to_owned()).shortcut_text(keys).min_size(vec2(220.0, 28.0))
            };
            if ui.add(button("Show changes", Command::Compare)).clicked() {
                act = Some(Act::Diff(file.path.clone()));
            }
            if file.path.is_file() && ui.add(button("Open file", Command::Compare).shortcut_text("F4")).clicked() {
                act = Some(Act::Open(file.path.clone()));
            }
            if ui.add(button("Undo changes…", Command::UndoChanges)).clicked() {
                act = Some(Act::Undo(file.clone()));
            }
        });
        (resp.on_hover_text(label), act)
    }

    /// The message and its buttons. Returns whether to push too when it has to be committed, and whether
    /// the keyboard is here.
    fn write(&mut self, ui: &mut Ui, p: &Palette, doing: Option<Doing>) -> (Option<bool>, bool) {
        let id = egui::Id::unique("commit-message");
        let mut go = None;
        if ui.memory(|m| m.has_focus(id)) {
            let press = |m, key| ui.input_mut(|i| i.consume_key(m, key));
            if press(Modifiers::COMMAND, Key::Enter) {
                go = Some(false);
            } else if press(Modifiers::COMMAND | Modifiers::ALT, Key::K) {
                go = Some(true);
                // Some keyboards type a letter with it.
                ui.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_))));
            }
        }
        let area = ui.max_rect();
        let width = area.width();
        let stacked = width < 214.0;
        let buttons = if stacked { 60.0 } else { 30.0 };
        let height = (area.height() - buttons - 6.0).max(24.0);
        let rebase = doing == Some(Doing::Rebase);
        let place = area.with_max_y(area.top() + height);
        let mut field = ui.new_child(egui::UiBuilder::new().id_salt("field").max_rect(place));
        let focused = egui::ScrollArea::vertical()
            .id_salt("message-scroll")
            .max_height(height)
            .show(&mut field, |ui| {
                let hint = if rebase { "The messages stay as they were" } else { "Message" };
                let text = TextEdit::multiline(&mut self.message).id(id).hint_text(hint).margin(vec2(8.0, 5.0));
                let text = text
                    .min_size(vec2(0.0, height))
                    .desired_rows(1)
                    .desired_width(f32::INFINITY)
                    .background_color(p.panel);
                let resp = ui.add_enabled(!rebase, text);
                if std::mem::take(&mut self.write) {
                    resp.request_focus();
                }
                ui.memory(|m| m.has_focus(id))
            });
        let free = self.job.is_none();
        let place = area.with_min_y(place.bottom() + 6.0);
        let mut row = ui.new_child(egui::UiBuilder::new().id_salt("buttons").max_rect(place));
        let layout = if stacked {
            egui::Layout::top_down_justified(egui::Align::Center)
        } else {
            egui::Layout::left_to_right(egui::Align::Min)
        };
        row.with_layout(layout, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            let label = if rebase { "Continue rebase" } else { "Commit" };
            let main = crate::appearance::plain_button(p, label).fill(p.select);
            if ui.add_enabled(free, main).on_hover_text("Ctrl+Enter").clicked() {
                go = Some(false);
            }
            let both = crate::appearance::plain_button(p, "Commit and push");
            if !rebase && ui.add_enabled(free, both).on_hover_text("Ctrl+Alt+K").clicked() {
                go = Some(true);
            }
        });
        (go, focused.inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, kind: Kind, staged: bool) -> File {
        File {
            path: name.into(),
            change: Change::Modified,
            kind,
            staged,
        }
    }

    #[test]
    fn new_files_come_last_and_are_not_ticked() {
        let files = [file("new", Kind::New, false), file("old", Kind::Known, false)];
        let order: Vec<Option<usize>> = rows(&files).iter().map(|r| if let Row::File(i) = r { Some(*i) } else { None }).collect();
        assert_eq!(order, [None, Some(1), None, Some(0)]);
        let mut git = Git::default();
        assert!(!git.takes(&files[0], None) && git.takes(&files[1], None));
        git.tick(&files[0], true);
        git.tick(&files[1], false);
        assert!(git.takes(&files[0], None) && !git.takes(&files[1], None));
    }

    #[test]
    fn a_merge_takes_all_that_belongs_to_it() {
        let files = [
            file("staged", Kind::Known, true),
            file("both", Kind::Conflict, false),
            file("own", Kind::Known, false),
        ];
        let mut git = Git::default();
        for f in &files {
            git.tick(f, false);
        }
        assert_eq!(files.each_ref().map(|f| git.takes(f, Some(Doing::Merge))), [true, true, false]);
        assert_eq!(files.each_ref().map(|f| git.takes(f, None)), [false; 3]);
    }
}
