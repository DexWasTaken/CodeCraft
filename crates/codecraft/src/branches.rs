//! The list under the branch in the toolbar: switch to a branch, make one or delete one.

use std::sync::mpsc;

use codecraft_theme::Palette;
use egui::{Key, Modifiers, Sense, TextEdit, Ui, pos2, vec2};

use crate::commands::{self, Command};
use crate::git::{self, Branch};
use crate::icons::{self, Icon, Tone};
use crate::vcs::Task;
use crate::{App, Repo};

const WIDTH: f32 = 320.0;
const ROW_H: f32 = 28.0;

#[derive(Default)]
pub struct Branches {
    pub open: bool,
    /// It was open on the last frame.
    was_open: bool,
    /// Filters the list, or names a new branch.
    text: String,
    at: Option<usize>,
    all: Option<Vec<Branch>>,
    rx: Option<mpsc::Receiver<Vec<Branch>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    Do(Command),
    Branch(Branch),
    New(String),
}

/// What is typed as a name Git takes.
fn name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join("-")
}

/// What fits what is typed. A new branch comes last, unless it is there already.
fn picks(all: &[Branch], text: &str) -> Vec<Pick> {
    let new = name(text);
    let low = new.to_lowercase();
    let fits = all.iter().filter(|b| b.name.to_lowercase().contains(&low)).cloned().map(Pick::Branch);
    if new.is_empty() {
        let commands = [Command::Fetch, Command::Pull, Command::Push].map(Pick::Do);
        return commands.into_iter().chain(fits).collect();
    }
    let taken = all.iter().any(|b| !b.remote && b.name == new);
    fits.chain((!taken).then_some(Pick::New(new))).collect()
}

impl Branches {
    fn start(&mut self, repo: &Repo, ctx: &egui::Context) {
        *self = Branches {
            open: true,
            was_open: true,
            ..Branches::default()
        };
        let (tx, rx) = mpsc::channel();
        let (top, ctx) = (repo.top.clone(), ctx.clone());
        codecraft_text::background::run(move || {
            let _ = tx.send(git::branches(&top));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    /// Returns what to do.
    fn show(&mut self, ui: &mut Ui, p: &Palette, radius: u8, current: &str) -> Option<Act> {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(all) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.all = Some(all);
            self.rx = None;
        }
        let rows = picks(self.all.as_deref().unwrap_or_default(), &self.text);
        let press = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let step = isize::from(press(Key::ArrowDown)) - isize::from(press(Key::ArrowUp));
        let enter = press(Key::Enter);
        if step != 0 && !rows.is_empty() {
            self.at = Some(self.at.map_or(0, |a| a.saturating_add_signed(step).min(rows.len() - 1)));
        }
        let field = TextEdit::singleline(&mut self.text).hint_text("Find a branch, or name a new one");
        let field = ui.add(field.margin(vec2(8.0, 6.0)).desired_width(WIDTH).background_color(p.panel));
        if !ui.memory(|m| m.has_focus(field.id)) {
            field.request_focus();
        }
        if field.changed() {
            // Enter takes the first one that fits. Without text it does nothing yet.
            self.at = (!name(&self.text).is_empty()).then_some(0);
        }
        ui.add_space(4.0);
        // An Enter right after typing is about the new rows, which come on the next frame.
        let mut act = None;
        if enter && !field.changed() && self.all.is_some() {
            act = self.at.and_then(|a| rows.get(a)).cloned().map(Act::Pick);
        }
        let height = (ui.ctx().content_rect().height() - 180.0).clamp(120.0, 420.0);
        egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
            let mut remote = None;
            for (i, pick) in rows.iter().enumerate() {
                if let Pick::Branch(branch) = pick
                    && remote != Some(branch.remote)
                {
                    remote = Some(branch.remote);
                    heading(ui, p, if branch.remote { "Only on the remote" } else { "Branches" });
                }
                let on = self.at == Some(i);
                if let Some(wanted) = row(ui, p, radius, pick, current, on, on && step != 0) {
                    act = Some(wanted);
                }
            }
            if self.all.is_none() {
                heading(ui, p, "Looking for branches…");
            }
        });
        act
    }
}

enum Act {
    Pick(Pick),
    Delete(String),
}

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(text.to_owned(), icons::semibold(12.0), p.muted);
    ui.painter().galley(pos2(rect.left() + 8.0, rect.bottom() - 5.0 - g.size().y), g, p.muted);
}

fn row(ui: &mut Ui, p: &Palette, radius: u8, pick: &Pick, current: &str, on: bool, reveal: bool) -> Option<Act> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if reveal {
        resp.scroll_to_me(None);
    }
    let here = matches!(pick, Pick::Branch(b) if !b.remote && b.name == current);
    let hot = resp.contains_pointer();
    if on || hot {
        ui.painter().rect_filled(rect, radius, if on { p.select } else { p.hover });
    }
    let (icon, text, side) = match pick {
        Pick::Do(Command::Fetch) => (Icon::Fetch, "Fetch".to_owned(), commands::keys(Command::Fetch)),
        Pick::Do(Command::Pull) => (Icon::ArrowDown, "Pull".to_owned(), commands::keys(Command::Pull)),
        Pick::Do(command) => (Icon::ArrowUp, "Push".to_owned(), commands::keys(*command)),
        Pick::Branch(b) => (if here { Icon::Check } else { Icon::Branch }, b.name.clone(), b.age.clone()),
        Pick::New(name) => (Icon::Plus, format!("New branch {name}"), String::new()),
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &text));
    let y = rect.center().y;
    icons::paint(ui, icon, pos2(rect.left() + 16.0, y), 14.0, p.muted);
    let mut right = rect.right() - 8.0;
    let mut act = None;
    if let Pick::Branch(branch) = pick
        && !branch.remote
        && !here
        && hot
    {
        let place = egui::Rect::from_center_size(pos2(right - 10.0, y), vec2(22.0, 22.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(&branch.name).max_rect(place));
        if icons::icon_button(&mut ui, p, radius, 22.0, Icon::X, "Delete this branch", Tone::Normal).clicked() {
            act = Some(Act::Delete(branch.name.clone()));
        }
        right -= 26.0;
    } else {
        let side = ui.painter().layout_no_wrap(side, icons::ui_font(12.0), p.faint);
        right -= side.size().x;
        ui.painter().galley(pos2(right, y - side.size().y / 2.0), side, p.faint);
    }
    let left = rect.left() + 30.0;
    let name = icons::short(ui, &text, icons::ui_font(13.0), p.text, right - left - 8.0);
    ui.painter().galley(pos2(left, y - name.size().y / 2.0), name, p.text);
    act.or_else(|| resp.clicked().then(|| Act::Pick(pick.clone())))
}

impl App {
    /// The list under `chip`, while it is open.
    pub fn branch_list(&mut self, chip: &egui::Response) {
        let ctx = chip.ctx.clone();
        if chip.clicked() {
            self.git.branches.open = !self.git.branches.open;
        }
        let was_open = self.git.branches.was_open;
        let Some(repo) = self.repo.as_ref().filter(|_| self.git.branches.open) else {
            self.git.branches.was_open = false;
            if was_open {
                self.focus_editor();
            }
            return;
        };
        if !was_open {
            self.git.branches.start(repo, &ctx);
        }
        let (p, radius, current) = (self.palette, self.radii().small, repo.branch.clone());
        let mut open = true;
        let mut list = std::mem::take(&mut self.git.branches);
        let shown = egui::Popup::from_response(chip)
            .open_bool(&mut open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| list.show(ui, &p, radius, &current));
        self.git.branches = list;
        let act = shown.and_then(|s| s.inner);
        self.git.branches.open = open && act.is_none();
        if !self.git.branches.open {
            ctx.request_repaint();
        }
        match act {
            Some(Act::Pick(Pick::Do(command))) => self.run(command, &ctx),
            Some(Act::Pick(Pick::Branch(branch))) if branch.remote || branch.name != current => {
                let Branch { name, remote, .. } = branch;
                self.start_git(Task::Switch { name, remote }, &ctx);
            }
            Some(Act::Pick(Pick::New(name))) => self.start_git(Task::Create(name), &ctx),
            Some(Act::Delete(name)) => self.start_git(Task::Delete { name, force: false }, &ctx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_finds_branches_and_names_a_new_one() {
        let branch = |name: &str, remote| Branch {
            name: name.into(),
            remote,
            age: String::new(),
        };
        let all = [branch("main", false), branch("fix-login", false), branch("origin/Fix-menu", true)];
        assert_eq!(picks(&all, " ").len(), 6);
        assert_eq!(
            picks(&all, "fix"),
            [Pick::Branch(all[1].clone()), Pick::Branch(all[2].clone()), Pick::New("fix".into())]
        );
        assert_eq!(picks(&all, "main"), [Pick::Branch(all[0].clone())]);
        assert_eq!(picks(&all, " my new  idea "), [Pick::New("my-new-idea".into())]);
    }
}
