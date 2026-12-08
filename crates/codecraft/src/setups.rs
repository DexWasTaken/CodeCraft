//! The user's own run setups and what is picked to run, kept per project folder in `runs` in the settings
//! folder, and the dialog to change them. They aren't in the project, as variables can hold secrets.

use std::path::{Path, PathBuf};

use codecraft_theme::{Corners, Palette};
use egui::{RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::console::free_name;
use crate::icons::{self, Icon, Tone};
use crate::launch::{self, Package, Runner, Setup, Tests, What};
use crate::runs::Target;
use crate::session;

const LABEL_W: f32 = 112.0;
const LIST_W: f32 = 190.0;

/// What can be run in a folder besides its files and scripts.
#[derive(Default)]
pub struct Setups {
    /// `None` keeps nothing.
    file: Option<PathBuf>,
    pub picked: Target,
    pub all: Vec<Setup>,
}

impl Setups {
    pub fn load(dir: Option<&Path>, root: &Path) -> Setups {
        let file = dir.and_then(|d| session::file_for(&d.join("runs"), root, "json"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Setups {
            file,
            ..Setups::read(&serde_json::from_str(&text).unwrap_or_default())
        }
    }

    fn read(value: &Value) -> Setups {
        let all = value["setups"].as_array().into_iter().flatten().filter_map(read_setup).collect();
        let picked = &value["picked"];
        let picked = match (picked["setup"].as_str(), picked["script"].as_str()) {
            (Some(name), _) => Target::Setup(name.to_owned()),
            (_, Some(name)) => Target::Script {
                folder: picked["folder"].as_str().unwrap_or_default().to_owned(),
                name: name.to_owned(),
            },
            _ => picked["tests"].as_str().map_or(Target::Current, |folder| {
                let runner = Runner::ALL.into_iter().find(|r| picked["runner"] == r.name());
                Target::Tests(Tests {
                    folder: folder.to_owned(),
                    runner: runner.unwrap_or_default(),
                    ..Tests::default()
                })
            }),
        };
        Setups { file: None, picked, all }
    }

    fn write(&self) -> Value {
        let picked = match &self.picked {
            Target::Setup(name) => json!({ "setup": name }),
            Target::Script { folder, name } => json!({ "script": name, "folder": folder }),
            Target::Tests(tests) => json!({ "tests": tests.folder, "runner": tests.runner.name() }),
            Target::Current | Target::File(_) => json!({}),
        };
        json!({ "picked": picked, "setups": self.all.iter().map(write_setup).collect::<Vec<_>>() })
    }

    pub fn save(&self) -> std::io::Result<()> {
        match &self.file {
            Some(file) => session::write_whole(file, &format!("{:#}\n", self.write())),
            None => Ok(()),
        }
    }

    pub fn named(&self, name: &str) -> Option<&Setup> {
        self.all.iter().find(|s| s.name == name)
    }
}

fn write_setup(setup: &Setup) -> Value {
    let (kind, run, package) = match &setup.what {
        What::File(file) => ("file", file, ""),
        What::Script { folder, name } => ("script", name, folder.as_str()),
        What::Command(text) => ("command", text, ""),
        // The dialog doesn't make these.
        What::Tests(tests, _) => ("tests", &tests.file, tests.folder.as_str()),
    };
    json!({
        "name": setup.name, "kind": kind, "run": run, "package": package,
        "arguments": setup.args, "folder": setup.folder, "variables": setup.env,
    })
}

fn read_setup(value: &Value) -> Option<Setup> {
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let run = text("run");
    let what = match value["kind"].as_str()? {
        "file" => What::File(run),
        "script" => What::Script {
            folder: text("package"),
            name: run,
        },
        "command" => What::Command(run),
        _ => return None,
    };
    Some(Setup {
        name: value["name"].as_str()?.to_owned(),
        what,
        args: text("arguments"),
        folder: text("folder"),
        env: text("variables"),
    })
}

/// What the dialog wants.
pub enum Done {
    Save,
    Cancel,
    /// Ask for a file, or for a folder.
    Browse(bool),
}

/// The dialog. It changes copies until they are saved.
pub struct Editor {
    /// Each with the name it has outside of the dialog.
    drafts: Vec<(Option<String>, Setup)>,
    at: usize,
    packages: Vec<Package>,
    /// What a new one starts with.
    first: Setup,
    wrong: Option<String>,
    /// Put the keyboard in the name.
    focus: bool,
}

impl Editor {
    /// `first` is what a new setup starts with. Without any setups there is one right away.
    pub fn new(setups: &Setups, first: Setup, packages: Vec<Package>) -> Editor {
        let drafts: Vec<_> = setups.all.iter().map(|s| (Some(s.name.clone()), s.clone())).collect();
        let at = drafts.iter().position(|d| setups.picked == Target::Setup(d.1.name.clone()));
        let mut editor = Editor {
            at: at.unwrap_or(0),
            drafts,
            packages,
            first,
            wrong: None,
            focus: false,
        };
        if editor.drafts.is_empty() {
            editor.add();
        }
        editor
    }

    fn add(&mut self) {
        let names: Vec<&str> = self.drafts.iter().map(|d| d.1.name.as_str()).collect();
        let name = free_name(&self.first.name, &names);
        self.drafts.push((None, Setup { name, ..self.first.clone() }));
        self.at = self.drafts.len() - 1;
        self.focus = true;
    }

    fn remove(&mut self) {
        if self.at < self.drafts.len() {
            self.drafts.remove(self.at);
            self.at = self.at.min(self.drafts.len().saturating_sub(1));
        }
    }

    /// The user picked a file to run, or a working folder.
    pub fn browsed(&mut self, path: &Path, root: &Path, file: bool) {
        let path = path.strip_prefix(root).unwrap_or(path).display().to_string();
        let Some((_, setup)) = self.drafts.get_mut(self.at) else { return };
        if file {
            setup.what = What::File(path);
        } else {
            // The project folder itself.
            setup.folder = if path.is_empty() { ".".to_owned() } else { path };
        }
    }

    /// Check everything. What is wrong shows in the dialog.
    fn check(&mut self) -> bool {
        self.wrong = None;
        for i in 0..self.drafts.len() {
            let setup = &self.drafts[i].1;
            let name = setup.name.trim().to_owned();
            let run = match &setup.what {
                What::File(run) | What::Command(run) | What::Script { name: run, .. } => run.trim(),
                What::Tests(tests, _) => tests.file.trim(),
            };
            let wrong = match launch::variables(&setup.env).1 {
                _ if name.is_empty() => Some("Every setup needs a name.".to_owned()),
                _ if self.drafts[..i].iter().any(|d| d.1.name == name) => Some(format!("There are two setups called “{name}”.")),
                _ if run.is_empty() => Some(format!("“{name}” has nothing to run yet.")),
                Some(line) => Some(format!("“{line}” isn't a variable. Write it as NAME=value.")),
                None => None,
            };
            self.drafts[i].1.name = name;
            if wrong.is_some() {
                self.at = i;
                self.wrong = wrong;
                return false;
            }
        }
        true
    }

    /// Put the changes in `setups`. Returns the old and new names of those that were renamed.
    pub fn apply(self, setups: &mut Setups) -> Vec<(String, String)> {
        let renamed: Vec<(String, String)> = self
            .drafts
            .iter()
            .filter_map(|(old, s)| Some((old.clone()?, s.name.clone())))
            .filter(|(old, new)| old != new)
            .collect();
        let new = self.drafts.get(self.at).filter(|d| d.0.is_none()).map(|d| d.1.name.clone());
        if let Target::Setup(name) = &mut setups.picked
            && let Some((_, new)) = renamed.iter().find(|r| r.0 == *name)
        {
            name.clone_from(new);
        }
        setups.all = self.drafts.into_iter().map(|d| d.1).collect();
        // One that was just made is most likely to be run next.
        if let Some(new) = new {
            setups.picked = Target::Setup(new);
        }
        if let Target::Setup(name) = &setups.picked
            && setups.named(name).is_none()
        {
            setups.picked = Target::Current;
        }
        renamed
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, corners: Corners) -> Option<Done> {
        let mut done = None;
        let radii = corners.radii();
        let frame = egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(radii.popup)
            .inner_margin(egui::Margin::same(18));
        egui::Modal::new(egui::Id::unique("run-setups")).frame(frame).show(ctx, |ui| {
            let width = 780.0_f32.min(ctx.content_rect().width() - 80.0);
            ui.set_width(width);
            // Fields are hard to see on this background without one.
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
            ui.label(RichText::new("Run setups").font(icons::semibold(15.0)).color(p.text));
            ui.add_space(10.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(LIST_W, 330.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_size(vec2(LIST_W, 330.0));
                    self.list(ui, p, radii.control);
                });
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_width(width - LIST_W - 30.0);
                    ui.set_min_height(330.0);
                    done = self.form(ui, p);
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if let Some(wrong) = &self.wrong {
                    ui.label(RichText::new(wrong).color(p.error));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = |label: &str| egui::Button::new(RichText::new(label).color(p.text)).min_size(vec2(84.0, 30.0));
                    if ui.add(button("Save").fill(p.select)).clicked() && self.check() {
                        done = Some(Done::Save);
                    }
                    if ui.add(button("Cancel")).clicked() {
                        done = Some(Done::Cancel);
                    }
                });
            });
        });
        // Not on a click next to it, which would lose what was typed.
        if !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            done = Some(Done::Cancel);
        }
        done
    }

    fn list(&mut self, ui: &mut Ui, p: &Palette, radius: u8) {
        ui.horizontal(|ui| {
            if icons::icon_button(ui, p, radius, 26.0, Icon::Plus, "Add a run setup", Tone::Normal).clicked() {
                self.add();
            }
            let tone = if self.drafts.is_empty() { Tone::Disabled } else { Tone::Normal };
            if icons::icon_button(ui, p, radius, 26.0, Icon::Minus, "Remove this run setup", tone).clicked() {
                self.remove();
            }
        });
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt("setups").auto_shrink(false).show(ui, |ui| {
            for (i, (_, setup)) in self.drafts.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                let on = i == self.at;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &setup.name));
                if on || resp.hovered() {
                    ui.painter().rect_filled(rect, radius, if on { p.select } else { p.hover });
                }
                badge(ui, p, &setup.what, pos2(rect.left() + 16.0, rect.center().y));
                let name = if setup.name.trim().is_empty() { "No name" } else { &setup.name };
                let text = icons::short(ui, name, icons::ui_font(13.0), p.text, rect.width() - 38.0);
                ui.painter()
                    .galley(pos2(rect.left() + 30.0, rect.center().y - text.size().y / 2.0), text, p.text);
                if resp.clicked() {
                    self.at = i;
                }
            }
        });
    }

    fn form(&mut self, ui: &mut Ui, p: &Palette) -> Option<Done> {
        let focus = std::mem::take(&mut self.focus);
        let (at, packages) = (self.at, &self.packages);
        let Some((_, setup)) = self.drafts.get_mut(at) else {
            ui.label(RichText::new("There are no run setups. Add one with +.").color(p.muted));
            return None;
        };
        let mut done = None;
        ui.spacing_mut().item_spacing.y = 10.0;
        row(ui, p, "Name", |ui| {
            let field = ui.add(field(&mut setup.name, "").id_salt(("name", at)).desired_width(f32::INFINITY));
            if focus {
                field.request_focus();
            }
        });
        row(ui, p, "Kind", |ui| {
            let file = || What::File(String::new());
            let script = || What::Script {
                folder: String::new(),
                name: String::new(),
            };
            let command = || What::Command(String::new());
            let on = std::mem::discriminant(&setup.what);
            let kinds: [(&str, &dyn Fn() -> What); 3] = [("File", &file), ("Script in package.json", &script), ("Command", &command)];
            for (label, what) in kinds {
                let on = on == std::mem::discriminant(&what());
                let fill = if on { p.select } else { p.panel };
                let button = ui.add(crate::appearance::plain_button(p, label).fill(fill));
                button.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
                if button.clicked() && !on {
                    setup.what = what();
                }
            }
        });
        match &mut setup.what {
            What::File(file) => row(ui, p, "File", |ui| {
                if browse(ui, p, field(file, "A Python, JavaScript or TypeScript file").id_salt(("file", at))) {
                    done = Some(Done::Browse(true));
                }
            }),
            What::Script { folder, name } => row(ui, p, "Script", |ui| scripts(ui, p, packages, folder, name)),
            What::Command(text) => row(ui, p, "Command", |ui| {
                ui.add(
                    field(text, "Such as: python -m http.server")
                        .id_salt(("command", at))
                        .desired_width(f32::INFINITY),
                );
            }),
            What::Tests(..) => {}
        }
        row(ui, p, "Arguments", |ui| {
            ui.add(field(&mut setup.args, "").id_salt(("args", at)).desired_width(f32::INFINITY));
        });
        row(ui, p, "Working folder", |ui| {
            let usual = match &setup.what {
                What::File(file) if file.trim().to_ascii_lowercase().ends_with(".py") => "The folder of the file",
                What::File(_) | What::Script { .. } => "The folder of package.json",
                What::Command(_) | What::Tests(..) => "The project folder",
            };
            if browse(ui, p, field(&mut setup.folder, usual).id_salt(("folder", at))) {
                done = Some(Done::Browse(false));
            }
        });
        row(ui, p, "Variables", |ui| {
            let text = TextEdit::multiline(&mut setup.env)
                .id_salt(("env", at))
                .hint_text("NAME=value, one on each line");
            egui::ScrollArea::vertical()
                .id_salt("variables")
                .max_height(92.0)
                .show(ui, |ui| ui.add(text.desired_rows(4).desired_width(f32::INFINITY)));
        });
        done
    }
}

fn field<'a>(text: &'a mut String, hint: &str) -> TextEdit<'a> {
    TextEdit::singleline(text).hint_text(hint.to_owned()).margin(vec2(8.0, 5.0))
}

/// A field with a Browse button. Returns true when that is clicked.
fn browse(ui: &mut Ui, p: &Palette, field: TextEdit) -> bool {
    ui.add(field.desired_width(ui.available_width() - 100.0));
    crate::appearance::button(ui, p, "Browse…").clicked()
}

fn row(ui: &mut Ui, p: &Palette, label: &str, content: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, 28.0), Sense::hover());
        ui.painter()
            .text(rect.left_center(), egui::Align2::LEFT_CENTER, label, icons::ui_font(13.0), p.muted);
        content(ui);
    });
}

/// A button with the script, and a menu of all of them.
fn scripts(ui: &mut Ui, p: &Palette, packages: &[Package], folder: &mut String, name: &mut String) {
    if packages.is_empty() {
        ui.add_space(0.0);
        ui.label(RichText::new("This project has no package.json with scripts.").color(p.muted));
        return;
    }
    let shown = match (name.as_str(), folder.as_str()) {
        ("", _) => "Pick a script".to_owned(),
        (name, "") => name.to_owned(),
        (name, folder) => format!("{name}  ({folder})"),
    };
    let button = crate::appearance::button(ui, p, &format!("{shown}  ▾"));
    egui::Popup::menu(&button).show(|ui| {
        ui.set_width(260.0);
        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            for package in packages {
                if packages.len() > 1 {
                    ui.label(RichText::new(package.title()).font(icons::semibold(12.0)).color(p.muted));
                }
                for script in &package.scripts {
                    let on = (&package.folder, script) == (&*folder, &*name);
                    let button = egui::Button::new(script).selected(on).truncate().min_size(vec2(250.0, 26.0));
                    if ui.add(button).clicked() {
                        folder.clone_from(&package.folder);
                        name.clone_from(script);
                    }
                }
            }
        });
    });
}

/// What kind of thing a setup runs.
pub fn badge(ui: &Ui, p: &Palette, what: &What, center: egui::Pos2) {
    match what {
        What::File(file) => icons::file_badge(ui, p, Path::new(file), center),
        What::Script { .. } => icons::paint(ui, Icon::FileBraces, center, 15.0, p.syntax.string),
        What::Command(_) => icons::paint(ui, Icon::Term, center, 15.0, p.muted),
        What::Tests(tests, _) if !tests.file.is_empty() => icons::file_badge(ui, p, Path::new(&tests.file), center),
        What::Tests(..) => icons::paint(ui, Icon::Check, center, 15.0, p.ok),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setups() -> Setups {
        let script = What::Script {
            folder: "web".into(),
            name: "dev".into(),
        };
        let mut server = Setup::new("server", What::Command("uvicorn app:app".into()));
        server.args = "--reload --port \"80\"".into();
        server.folder = "api".into();
        server.env = "A=1\nB=é".into();
        Setups {
            file: None,
            picked: Target::Setup("server".into()),
            all: vec![Setup::new("main", What::File(r"src\main.py".into())), Setup::new("web", script), server],
        }
    }

    #[test]
    fn run_setups_come_back_as_they_were() {
        let dir = std::env::temp_dir().join(format!("codecraft-runs-{}", std::process::id()));
        let root = Path::new("one");
        let before = Setups {
            file: Setups::load(Some(&dir), root).file,
            ..setups()
        };
        before.save().unwrap();
        let after = Setups::load(Some(&dir), root);
        assert_eq!((&after.picked, &after.all), (&before.picked, &before.all));
        assert!(Setups::load(Some(&dir), Path::new("two")).all.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        for picked in [
            Target::Current,
            Target::Tests(Tests {
                folder: "api".into(),
                runner: Runner::Jest,
                ..Tests::default()
            }),
            Target::Script {
                folder: "web".into(),
                name: "dev".into(),
            },
        ] {
            let setups = Setups { picked, ..setups() };
            assert_eq!(Setups::read(&setups.write()).picked, setups.picked);
        }
    }

    #[test]
    fn what_is_picked_follows_changes() {
        let first = Setup::new("new", What::Command("x".into()));
        let mut all = setups();
        let mut editor = Editor::new(&all, first.clone(), Vec::new());
        assert_eq!(editor.at, 2);
        editor.drafts[2].1.name = " api ".into();
        assert!(editor.check());
        assert_eq!(editor.apply(&mut all), [("server".to_owned(), "api".to_owned())]);
        assert_eq!(all.picked, Target::Setup("api".into()));
        let mut editor = Editor::new(&all, first.clone(), Vec::new());
        editor.remove();
        editor.apply(&mut all);
        assert_eq!((&all.picked, all.all.len()), (&Target::Current, 2));
        let mut editor = Editor::new(&all, first, Vec::new());
        editor.add();
        editor.apply(&mut all);
        assert_eq!(all.picked, Target::Setup("new".into()));
    }

    #[test]
    fn mistakes_are_shown_before_saving() {
        let wrong = |change: &dyn Fn(&mut Editor)| {
            let mut editor = Editor::new(&setups(), Setup::new("new", What::File(String::new())), Vec::new());
            change(&mut editor);
            assert!(!editor.check());
            editor.wrong.unwrap_or_default()
        };
        assert_eq!(wrong(&|e| e.drafts[0].1.name = " ".into()), "Every setup needs a name.");
        assert_eq!(wrong(&|e| e.drafts[1].1.name = "main ".into()), "There are two setups called “main”.");
        assert_eq!(wrong(&Editor::add), "“new” has nothing to run yet.");
        assert_eq!(
            wrong(&|e| e.drafts[0].1.env = "PORT 80".into()),
            "“PORT 80” isn't a variable. Write it as NAME=value."
        );
    }
}
