//! The welcome screen: projects opened before, a page to make a new one and a page to clone one. It fills
//! the window when nothing is open, and can be put over a project.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use codecraft_theme::Palette;
use egui::{Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::appearance::{self, button, plain_button};
use crate::commands::Command;
use crate::create::{self, Plan, Template};
use crate::icons::{self, Icon, Tone};
use crate::start::folder_name;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Projects,
    Appearance,
    Editor,
    Languages,
    Updates,
    New,
    Clone,
}

/// What was picked.
pub enum Go {
    Command(Command),
    Folder(PathBuf),
    Forget(PathBuf),
    /// Pick the folder that the new one goes in.
    Browse,
    /// Leave the New project or Clone page.
    Back,
}

/// A project being made or cloned.
struct Job {
    folder: PathBuf,
    /// Made here, so there is nothing in it to be careful about.
    own: bool,
    done: mpsc::Receiver<Result<Option<String>, String>>,
}

/// A project that is ready to open.
pub struct Made {
    pub folder: PathBuf,
    pub own: bool,
    /// What went wrong after it was made.
    pub warning: Option<String>,
}

pub struct Welcome {
    pub section: Section,
    /// Over a project that is open.
    pub over: bool,
    /// The Appearance page.
    pub look: appearance::Page,
    filter: String,
    template: Template,
    typescript: bool,
    git: bool,
    extra: bool,
    url: String,
    /// The folder to make.
    location: String,
    job: Option<Job>,
    /// Why the last one couldn't be made.
    pub error: Option<String>,
}

impl Default for Welcome {
    fn default() -> Welcome {
        Welcome {
            section: Section::Projects,
            over: false,
            look: appearance::Page::default(),
            filter: String::new(),
            template: Template::Empty,
            typescript: true,
            git: true,
            extra: true,
            url: String::new(),
            location: String::new(),
            job: None,
            error: None,
        }
    }
}

impl Welcome {
    /// Go to the New project or Clone page. New folders go in `parent`.
    pub fn make(&mut self, section: Section, parent: &Path) {
        if let Some(job) = &self.job {
            // One at a time: show how that is going.
            self.section = if job.own { Section::New } else { Section::Clone };
            return;
        }
        self.section = section;
        self.error = None;
        self.url.clear();
        self.location = match section {
            Section::New => unused(parent, "untitled").display().to_string(),
            _ => parent.join("").display().to_string(),
        };
    }

    /// Put the new folder in `parent`.
    pub fn set_parent(&mut self, parent: &Path) {
        let name = if self.section == Section::Clone {
            create::repo_name(&self.url).to_owned()
        } else {
            let name = Path::new(&self.location).file_name();
            name.map_or("untitled".to_owned(), |n| n.to_string_lossy().into_owned())
        };
        self.location = parent.join(name).display().to_string();
    }

    /// At the New project or Clone page.
    pub fn making(&self) -> bool {
        matches!(self.section, Section::New | Section::Clone)
    }

    /// The project that was being made, once it is there, or why it isn't.
    pub fn tick(&mut self) -> Option<Result<Made, String>> {
        let result = match self.job.as_ref()?.done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("It stopped without saying why.".to_owned()),
        };
        let job = self.job.take()?;
        Some(result.map(|warning| Made {
            folder: job.folder,
            own: job.own,
            warning,
        }))
    }

    /// The folder to make, without a `\` at the end.
    fn folder(&self) -> PathBuf {
        Path::new(self.location.trim()).components().collect()
    }

    fn start(&mut self, own: bool, folder: PathBuf, ctx: &egui::Context, work: impl FnOnce() -> Result<Option<String>, String> + Send + 'static) {
        let (tx, done) = mpsc::channel();
        let ctx = ctx.clone();
        codecraft_text::background::run(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        self.error = None;
        self.job = Some(Job { folder, own, done });
    }

    /// The list on the left: pages, or templates on the New project page.
    pub fn side(&mut self, ui: &mut Ui, p: &Palette, radius: u8) -> Option<Go> {
        ui.spacing_mut().item_spacing.y = 2.0;
        if self.making() {
            self.side_make(ui, p, radius)
        } else {
            for (section, name, icon) in [
                (Section::Projects, "Projects", Icon::Folder),
                (Section::Appearance, "Appearance", Icon::Roller),
                (Section::Editor, "Editor", Icon::FileText),
                (Section::Languages, "Languages", Icon::FileCode),
                (Section::Updates, "Updates", Icon::ArrowDown),
            ] {
                if item(ui, p, radius, name, self.section == section, |ui, at| icons::paint(ui, icon, at, 16.0, p.muted)) {
                    self.section = section;
                }
            }
            None
        }
    }

    fn side_make(&mut self, ui: &mut Ui, p: &Palette, radius: u8) -> Option<Go> {
        let mut go = None;
        if item(ui, p, radius, "Back", false, |ui, at| icons::paint(ui, Icon::ChevL, at, 16.0, p.muted)) {
            go = Some(Go::Back);
        }
        if self.section == Section::Clone {
            return go;
        }
        if self.job.is_some() {
            ui.disable();
        }
        for (title, list) in [("Start from", &Template::OWN[..]), ("Generators", &Template::GENERATED[..])] {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(RichText::new(title).font(icons::semibold(12.0)).color(p.muted));
            });
            for template in list {
                let icon = |ui: &Ui, at| match *template {
                    Template::Empty => icons::paint(ui, Icon::Folder, at, 16.0, p.muted),
                    _ => icons::file_badge(ui, p, template.icon(self.typescript), at),
                };
                if item(ui, p, radius, template.name(), self.template == *template, icon) {
                    self.template = *template;
                    self.error = None;
                }
            }
        }
        go
    }

    /// The projects opened before, or without any the ways to get one.
    pub fn projects(&mut self, ui: &mut Ui, p: &Palette, radius: u8, recent: &[PathBuf]) -> Option<Go> {
        let ways = [
            ("New project", Icon::Plus, Command::NewProject),
            ("Open folder", Icon::Folder, Command::OpenFolder),
            ("Clone repository", Icon::Branch, Command::Clone),
            ("Open file", Icon::File, Command::OpenFile),
        ];
        let mut go = None;
        if recent.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.28).max(20.0));
                ui.label(RichText::new("Welcome to CodeCraft").font(icons::semibold(26.0)).color(p.text));
                ui.add_space(10.0);
                ui.label(RichText::new("Make a new project, or open one from this computer or from Git.").color(p.muted));
                ui.add_space(32.0);
                let width = 4.0 * 120.0;
                let (rect, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
                for (i, (label, icon, command)) in ways.into_iter().enumerate() {
                    let cell = Rect::from_min_size(rect.min + vec2(i as f32 * 120.0, 0.0), vec2(120.0, 100.0));
                    if tile(ui, p, radius, cell, label, icon) {
                        go = Some(Go::Command(command));
                    }
                }
            });
            return go;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let width = (ui.available_width() - 490.0).clamp(160.0, 420.0);
            let field = egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Search projects")
                .margin(egui::Margin::symmetric(8, 6))
                .background_color(p.panel);
            ui.add_sized(vec2(width, 28.0), field);
            for (i, (label, _, command)) in ways.into_iter().enumerate() {
                let fill = if i == 0 { p.select } else { p.panel };
                if ui.add(plain_button(p, label).fill(fill)).clicked() {
                    go = Some(Go::Command(command));
                }
            }
        });
        ui.add_space(14.0);
        let filter = self.filter.trim().to_lowercase();
        let found: Vec<&PathBuf> = recent.iter().filter(|f| f.to_string_lossy().to_lowercase().contains(&filter)).collect();
        if found.is_empty() {
            ui.label(RichText::new("No project matches this.").color(p.muted));
        }
        egui::ScrollArea::vertical().id_salt("projects").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for folder in found {
                match project(ui, p, radius, folder) {
                    Some(true) => go = Some(Go::Folder(folder.clone())),
                    Some(false) => go = Some(Go::Forget(folder.clone())),
                    None => {}
                }
            }
        });
        go
    }

    /// The New project page.
    pub fn new_project(&mut self, ui: &mut Ui, p: &Palette) -> Option<Go> {
        let template = self.template;
        heading(ui, p, template.name(), template.about());
        let mut go = None;
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            go = self.location(ui, p);
            if template.has_types() {
                field(ui, p, "Language", |ui| {
                    for (name, typescript) in [("TypeScript", true), ("JavaScript", false)] {
                        let fill = if self.typescript == typescript { p.select } else { p.panel };
                        if ui.add(plain_button(p, name).fill(fill)).clicked() {
                            self.typescript = typescript;
                        }
                    }
                });
            }
            field(ui, p, "", |ui| ui.checkbox(&mut self.git, "Create a Git repository"));
            if let Some(extra) = template.extra(self.typescript) {
                field(ui, p, "", |ui| ui.checkbox(&mut self.extra, extra));
            }
            if let Some(command) = template.generator(self.typescript) {
                let text = format!("Downloads and runs the official generator: npm {}", command.join(" "));
                field(ui, p, "", |ui| ui.add(egui::Label::new(RichText::new(text).color(p.muted)).wrap()));
            }
        });
        let folder = self.folder();
        if self.finish(ui, p, "Create", "Creating the project…", create::blocked(&folder)) {
            let plan = Plan {
                template,
                folder: folder.clone(),
                typescript: self.typescript,
                git: self.git,
                extra: self.extra,
            };
            self.start(true, folder, ui.ctx(), move || create::make(&plan));
        }
        go
    }

    /// The Clone page.
    pub fn clone(&mut self, ui: &mut Ui, p: &Palette) -> Option<Go> {
        heading(ui, p, "Clone repository", "Get a project from GitHub or another Git server.");
        let mut go = None;
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            field(ui, p, "Address", |ui| {
                let before = create::repo_name(&self.url).to_owned();
                let edit = text_field(&mut self.url, p).hint_text("https://github.com/name/project");
                if ui.add_sized(vec2(ui.available_width(), 28.0), edit).changed() {
                    // The folder follows the address, unless it was given another name.
                    let path = PathBuf::from(&self.location);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let parent = if self.location.ends_with(['/', '\\']) {
                        Some(path.as_path())
                    } else {
                        path.parent().filter(|_| name == before)
                    };
                    if let Some(parent) = parent {
                        self.location = parent.join(create::repo_name(&self.url)).display().to_string();
                    }
                }
            });
            go = self.location(ui, p);
        });
        let folder = self.folder();
        let blocked = if self.url.trim().is_empty() { Some("") } else { create::blocked(&folder) };
        if self.finish(ui, p, "Clone", "Cloning the repository…", blocked) {
            let (url, to) = (self.url.clone(), folder.clone());
            self.start(false, folder, ui.ctx(), move || create::clone(&url, &to));
        }
        go
    }

    fn location(&mut self, ui: &mut Ui, p: &Palette) -> Option<Go> {
        let mut go = None;
        field(ui, p, "Location", |ui| {
            let room = vec2(ui.available_width(), 28.0);
            ui.allocate_ui_with_layout(room, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, p, "Browse…").clicked() {
                    go = Some(Go::Browse);
                }
                ui.add_sized(vec2(ui.available_width(), 28.0), text_field(&mut self.location, p));
            });
        });
        go
    }

    /// The button at the end of a page, or how it is going. `blocked` says why it can't be used.
    fn finish(&mut self, ui: &mut Ui, p: &Palette, label: &str, busy: &str, blocked: Option<&str>) -> bool {
        ui.add_space(10.0);
        let mut clicked = false;
        field(ui, p, "", |ui| {
            if self.job.is_some() {
                ui.add(egui::Spinner::new().size(16.0).color(p.muted));
                ui.label(RichText::new(busy).color(p.text));
                return;
            }
            let main = plain_button(p, label).fill(p.select).min_size(vec2(90.0, 30.0));
            clicked = ui.add_enabled(blocked.is_none(), main).clicked();
            if let Some(why) = blocked {
                ui.label(RichText::new(why).color(p.warn));
            }
        });
        if let Some(error) = &self.error {
            field(ui, p, "", |ui| ui.add(egui::Label::new(RichText::new(error).color(p.error)).wrap()));
        }
        clicked
    }
}

/// `name` in `parent`, with a number when that is taken.
fn unused(parent: &Path, name: &str) -> PathBuf {
    let numbered = (2..1000).map(|n| parent.join(format!("{name}{n}")));
    let mut all = std::iter::once(parent.join(name)).chain(numbered);
    all.find(|f| !f.exists()).unwrap_or_else(|| parent.join(name))
}

fn heading(ui: &mut Ui, p: &Palette, title: &str, about: &str) {
    ui.label(RichText::new(title).font(icons::semibold(20.0)).color(p.text));
    ui.add_space(2.0);
    ui.label(RichText::new(about).color(p.muted));
    ui.add_space(18.0);
}

/// A row with a label in front.
fn field<T>(ui: &mut Ui, p: &Palette, label: &str, add: impl FnOnce(&mut Ui) -> T) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(vec2(80.0, 28.0), Sense::hover());
        let at = pos2(rect.left(), rect.center().y);
        ui.painter().text(at, egui::Align2::LEFT_CENTER, label, icons::ui_font(13.0), p.text);
        add(ui);
    });
    ui.add_space(6.0);
}

fn text_field<'t>(text: &'t mut String, p: &Palette) -> egui::TextEdit<'t> {
    egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(8, 6)).background_color(p.panel)
}

/// A row of the list on the left.
fn item(ui: &mut Ui, p: &Palette, radius: u8, label: &str, on: bool, icon: impl FnOnce(&Ui, egui::Pos2)) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), on, label));
    if on {
        ui.painter().rect_filled(rect, radius, p.select);
    } else if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, radius, p.hover);
    }
    icon(ui, pos2(rect.left() + 18.0, rect.center().y));
    let at = pos2(rect.left() + 36.0, rect.center().y);
    ui.painter().text(at, egui::Align2::LEFT_CENTER, label, icons::ui_font(13.0), p.text);
    resp.clicked()
}

/// A square with an icon and its name below.
fn tile(ui: &Ui, p: &Palette, radius: u8, cell: Rect, label: &str, icon: Icon) -> bool {
    let resp = ui.interact(cell.shrink2(vec2(8.0, 0.0)), ui.scope_id().with(label), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let hot = resp.hovered() || resp.has_focus();
    let square = Rect::from_center_size(pos2(cell.center().x, cell.top() + 30.0), vec2(56.0, 56.0));
    let stroke = Stroke::new(1.0, if hot { p.indicator } else { p.line_soft });
    let fill = if hot { p.hover } else { p.panel };
    ui.painter().rect(square, radius, fill, stroke, StrokeKind::Inside);
    icons::paint(ui, icon, square.center(), 22.0, p.indicator);
    let at = pos2(cell.center().x, square.bottom() + 12.0);
    ui.painter().text(at, egui::Align2::CENTER_TOP, label, icons::ui_font(13.0), p.text);
    resp.clicked()
}

/// A project opened before. `Some(true)` opens it and `Some(false)` takes it off the list.
fn project(ui: &mut Ui, p: &Palette, radius: u8, folder: &Path) -> Option<bool> {
    let name = folder_name(folder);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let inside = ui.rect_contains_pointer(rect);
    if inside || resp.has_focus() {
        ui.painter().rect_filled(rect, radius, p.hover);
    }
    let badge = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(30.0, 30.0));
    icons::initials_badge(ui, &crate::initials(&name), badge, radius.min(8), 13.0);
    let x = rect.left() + 54.0;
    let g = ui.painter().layout_no_wrap(name, icons::semibold(13.5), p.text);
    ui.painter().galley(pos2(x, rect.center().y - g.size().y), g, p.text);
    let format = egui::TextFormat::simple(icons::ui_font(12.0), p.muted);
    let mut job = egui::text::LayoutJob::single_section(crate::home_relative(folder), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 44.0 - x).max(0.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(x, rect.center().y + 2.0), g, p.muted);
    if inside {
        let at = Rect::from_center_size(pos2(rect.right() - 24.0, rect.center().y), vec2(26.0, 26.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("forget", folder)).max_rect(at));
        if icons::icon_button(&mut ui, p, radius, 26.0, Icon::X, "Remove from this list (the folder stays)", Tone::Normal).clicked() {
            return Some(false);
        }
    }
    resp.clicked().then_some(true)
}
