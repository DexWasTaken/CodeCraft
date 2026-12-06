//! CodeCraft desktop app: the main window with the JetBrains-style layout.
//! M0 so far: themes and corner styles, project tree, tabs, an editor with syntax colours and colour boxes,
//! Git status in the tree, tabs, gutter and toolbar.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod colors;
mod editor;
mod git;
mod icons;
mod script;
mod syntax;
mod tree;

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use codecraft_text::Buffer;
use codecraft_theme::{Corners, Palette, Theme};
use egui::{Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};

use git::{Change, Repo};
use icons::{ChipStyle, Icon, Part, Tone};

const TOOLBAR_H: f32 = 40.0;
const STATUS_H: f32 = 24.0;
const STRIPE_W: f32 = 40.0;
const HEAD_H: f32 = 34.0;
const TABS_H: f32 = 36.0;
const CRUMBS_H: f32 = 28.0;
fn main() -> eframe::Result {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let root = std::path::absolute(&root).unwrap_or(root);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CodeCraft")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([800.0, 500.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon/icon-tile.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native("CodeCraft", options, Box::new(move |cc| Ok(Box::new(App::new(cc, root).with_capture_env()))))
}

/// A close the user has to confirm because of unsaved changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    Tab(usize),
    Window,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bottom {
    Run,
    Terminal,
    Problems,
    Git,
}

impl Bottom {
    const ALL: [Bottom; 4] = [Bottom::Run, Bottom::Terminal, Bottom::Problems, Bottom::Git];

    fn name(self) -> &'static str {
        match self {
            Bottom::Run => "Run",
            Bottom::Terminal => "Terminal",
            Bottom::Problems => "Problems",
            Bottom::Git => "Git",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Bottom::Run => Icon::Play,
            Bottom::Terminal => Icon::Term,
            Bottom::Problems => Icon::Alert,
            Bottom::Git => Icon::Git,
        }
    }
}

struct App {
    root: PathBuf,
    tree: tree::Node,
    tabs: Vec<editor::Doc>,
    clip: editor::LineClip,
    pending_close: Option<Close>,
    /// The user chose to discard unsaved changes and quit.
    allow_close: bool,
    active: Option<usize>,
    theme: Theme,
    corners: Corners,
    applied: Option<(Theme, Corners)>,
    show_project: bool,
    show_bottom: bool,
    bottom: Bottom,
    repo: Option<Repo>,
    /// A Git refresh running in the background.
    repo_rx: Option<mpsc::Receiver<Option<Repo>>>,
    focused: bool,
    mark: egui::TextureHandle,
    error: Option<String>,
    capture: Option<Capture>,
    script: Option<script::Script>,
}

/// Developer capture: `CODECRAFT_CAPTURE=out.png` saves the window once it has settled, then quits.
/// `CODECRAFT_THEME`, `CODECRAFT_CORNERS`, `CODECRAFT_OPEN` (files, `;`-separated, the last is active)
/// and `CODECRAFT_BOTTOM` (a bottom tab name) set up the scene.
struct Capture {
    path: PathBuf,
    started: std::time::Instant,
    /// How long to let the window settle first: `CODECRAFT_CAPTURE_MS`, 2000 by default.
    delay: std::time::Duration,
    requested: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Self {
        install_fonts(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let tree = tree::Node::root(&root);
        // The mark's 135° gradient, from a 2×2 texture stretched with linear filtering.
        let (a, m, b) = ([0x5B, 0xE0, 0xB0, 0xFF], [0x34, 0xB6, 0x88, 0xFF], [0x0E, 0x8C, 0x60, 0xFF]);
        let pixels: Vec<u8> = [a, m, m, b].concat();
        let mark = cc
            .egui_ctx
            .load_texture("mark", egui::ColorImage::from_rgba_unmultiplied([2, 2], &pixels), egui::TextureOptions::LINEAR);
        let mut app = App {
            root,
            tree,
            tabs: Vec::new(),
            clip: editor::LineClip::default(),
            pending_close: None,
            allow_close: false,
            active: None,
            theme: Theme::default(),
            corners: Corners::default(),
            applied: None,
            show_project: true,
            show_bottom: true,
            bottom: Bottom::Run,
            repo: None,
            repo_rx: None,
            focused: true,
            mark,
            error: None,
            capture: None,
            script: None,
        };
        // The first Git read happens up front so the first frame already shows the branch and colours.
        app.repo = Repo::load(&app.root);
        app
    }

    fn with_capture_env(mut self) -> Self {
        if let Some(theme) = std::env::var("CODECRAFT_THEME")
            .ok()
            .and_then(|t| Theme::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(&t)))
        {
            self.theme = theme;
        }
        if let Some(corners) = std::env::var("CODECRAFT_CORNERS")
            .ok()
            .and_then(|t| Corners::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(&t)))
        {
            self.corners = corners;
        }
        if let Some(bottom) = std::env::var("CODECRAFT_BOTTOM")
            .ok()
            .and_then(|t| Bottom::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(&t)))
        {
            self.bottom = bottom;
        }
        if let Ok(files) = std::env::var("CODECRAFT_OPEN") {
            for file in files.split(';').filter(|f| !f.is_empty()) {
                let path = self.root.join(file);
                self.open(&path);
            }
        }
        self.script = script::Script::from_env();
        if let Some(path) = std::env::var_os("CODECRAFT_CAPTURE") {
            self.capture = Some(Capture {
                path: PathBuf::from(path),
                started: std::time::Instant::now(),
                delay: std::time::Duration::from_millis(std::env::var("CODECRAFT_CAPTURE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2000)),
                requested: false,
            });
        }
        self
    }

    fn open(&mut self, path: &Path) {
        if let Some(i) = self.tabs.iter().position(|t| t.buffer.path() == Some(path)) {
            self.active = Some(i);
            self.tabs[i].focus = true;
            return;
        }
        match Buffer::open(path) {
            Ok(buffer) => {
                self.tabs.push(editor::Doc::new(path, buffer));
                self.active = Some(self.tabs.len() - 1);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Couldn't open {}: {e}", path.display())),
        }
    }

    /// Close a tab, asking first when it has unsaved changes.
    fn close(&mut self, index: usize) {
        if self.tabs.get(index).is_some_and(|t| t.buffer.is_modified()) {
            self.active = Some(index);
            self.pending_close = Some(Close::Tab(index));
        } else {
            self.close_now(index);
        }
    }

    fn close_now(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) => Some(a.min(self.tabs.len() - 1)),
            None => None,
        };
    }

    /// Re-read Git in the background, e.g. after the window regains focus.
    fn refresh_git(&mut self, ctx: &egui::Context) {
        if self.repo_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (root, ctx) = (self.root.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Repo::load(&root));
            ctx.request_repaint();
        });
        self.repo_rx = Some(rx);
        for tab in &mut self.tabs {
            tab.reload_head();
        }
    }

    /// Save one tab. Returns false (and shows why) when it failed.
    fn save(&mut self, index: usize, ctx: &egui::Context) -> bool {
        let Some(tab) = self.tabs.get_mut(index) else { return false };
        match tab.buffer.save() {
            Ok(()) => {
                self.error = None;
                self.refresh_git(ctx);
                true
            }
            Err(e) => {
                self.error = Some(format!("Couldn't save {}: {e}", tab.name));
                false
            }
        }
    }

    fn save_all(&mut self, ctx: &egui::Context) -> bool {
        let mut ok = true;
        for i in 0..self.tabs.len() {
            if self.tabs[i].buffer.is_modified() {
                ok &= self.save(i, ctx);
            }
        }
        ok
    }

    /// Ctrl+S, Ctrl+Shift+S and Ctrl+F4 work wherever the focus is.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let save_all = ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::S)));
        let save = ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S)));
        let close = ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F4)));
        if save_all {
            self.save_all(ctx);
        } else if save && let Some(i) = self.active {
            self.save(i, ctx);
        }
        if close && let Some(i) = self.active {
            self.close(i);
        }
    }

    /// Keep the window open while files have unsaved changes, and ask.
    fn guard_close(&mut self, ctx: &egui::Context) {
        // A developer capture closes the window itself and must not stop at the dialog.
        let capturing = self.capture.as_ref().is_some_and(|c| c.requested);
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && !capturing && self.tabs.iter().any(|t| t.buffer.is_modified()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_close = Some(Close::Window);
        }
    }

    /// The "save changes?" dialog for a tab or the whole window.
    fn close_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_close else { return };
        let p = self.theme.palette();
        let (title, body) = match pending {
            Close::Tab(i) => match self.tabs.get(i) {
                Some(tab) => (
                    format!("Save changes to {}?", tab.name),
                    "Your changes will be lost if you don't save them.".to_owned(),
                ),
                None => {
                    self.pending_close = None;
                    return;
                }
            },
            Close::Window => {
                let names: Vec<&str> = self.tabs.iter().filter(|t| t.buffer.is_modified()).map(|t| t.name.as_str()).collect();
                let title = if names.len() == 1 {
                    "1 file has unsaved changes".to_owned()
                } else {
                    format!("{} files have unsaved changes", names.len())
                };
                (title, names.join(", "))
            }
        };
        #[derive(PartialEq)]
        enum Choice {
            Save,
            Discard,
            Cancel,
        }
        let mut choice = None;
        let frame = Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(self.radii().popup)
            .inner_margin(Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("unsaved-changes")).frame(frame).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(egui::RichText::new(title).font(icons::semibold(15.0)).color(p.text));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(body).color(p.muted));
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save_label = if pending == Close::Window { "Save all" } else { "Save" };
                let save = ui.add(
                    egui::Button::new(egui::RichText::new(save_label).color(Color32::WHITE))
                        .fill(p.select)
                        .min_size(vec2(84.0, 30.0)),
                );
                if ui.add(egui::Button::new("Don't save").min_size(vec2(84.0, 30.0))).clicked() {
                    choice = Some(Choice::Discard);
                }
                if ui.add(egui::Button::new("Cancel").min_size(vec2(84.0, 30.0))).clicked() {
                    choice = Some(Choice::Cancel);
                }
                if save.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    choice = Some(Choice::Save);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(Choice::Cancel);
        }
        let Some(choice) = choice else { return };
        self.pending_close = None;
        match (pending, choice) {
            (_, Choice::Cancel) => {}
            (Close::Tab(i), Choice::Save) => {
                if self.save(i, ctx) {
                    self.close_now(i);
                }
            }
            (Close::Tab(i), Choice::Discard) => self.close_now(i),
            (Close::Window, Choice::Save) => {
                if self.save_all(ctx) {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            (Close::Window, Choice::Discard) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn change(&self, path: &Path) -> Option<Change> {
        self.repo.as_ref().and_then(|r| r.change(path))
    }

    fn radii(&self) -> codecraft_theme::Radii {
        self.corners.radii()
    }

    /// Radius for widgets that become pills in the Rounded style.
    fn pill(&self) -> u8 {
        if self.corners == Corners::Rounded { 255 } else { self.radii().control }
    }

    fn island(&self, fill: Color32) -> Frame {
        let r = self.radii();
        let p = self.theme.palette();
        let frame = Frame::new()
            .fill(fill)
            .corner_radius(CornerRadius::same(r.panel))
            .outer_margin(Margin::same(r.gap));
        if r.gap > 0 { frame.stroke(Stroke::new(1.0, p.line_soft)) } else { frame }
    }

    fn widget_style(&self, height: f32) -> ChipStyle {
        let p = self.theme.palette();
        ChipStyle {
            height,
            pad: 8.0,
            gap: 6.0,
            radius: self.pill(),
            fill: None,
            stroke: None,
            hover: p.hover,
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(step) = self.script.as_mut().and_then(script::Script::next) else {
            return;
        };
        match step {
            script::Step::Events(events) => raw.events.extend(events),
            script::Step::Select(l1, c1, l2, c2) => {
                if let Some(doc) = self.active.and_then(|i| self.tabs.get_mut(i)) {
                    let anchor = codecraft_text::cursor::pos(&doc.buffer, l1, c1);
                    let head = codecraft_text::cursor::pos(&doc.buffer, l2, c2);
                    doc.sel = codecraft_text::Selection::new(anchor, head);
                    doc.focus = true;
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.tick_capture(ui);
        if self.applied != Some((self.theme, self.corners)) {
            ui.ctx().set_global_style(codecraft_theme::style(self.theme, self.corners));
            self.applied = Some((self.theme, self.corners));
        }
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.focused {
            self.refresh_git(ui.ctx());
        }
        self.focused = focused;
        self.shortcuts(ui.ctx());
        self.guard_close(ui.ctx());
        if let Some(rx) = &self.repo_rx
            && let Ok(repo) = rx.try_recv()
        {
            self.repo = repo;
            self.repo_rx = None;
        }

        let p = self.theme.palette();
        let square = self.corners == Corners::Square;
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.shell);

        egui::Panel::top("toolbar")
            .exact_size(TOOLBAR_H)
            .frame(Frame::new().fill(p.shell).inner_margin(Margin {
                left: 6,
                right: 8,
                top: 0,
                bottom: 0,
            }))
            .show_separator_line(square)
            .show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status")
            .exact_size(STATUS_H)
            .frame(Frame::new().fill(p.shell).inner_margin(Margin::symmetric(8, 0)))
            .show_separator_line(square)
            .show(ui, |ui| self.status(ui));
        egui::Panel::left("stripe-left")
            .exact_size(STRIPE_W)
            .frame(Frame::new().fill(p.shell))
            .resizable(false)
            .show_separator_line(square)
            .show(ui, |ui| self.stripe_left(ui));
        egui::Panel::right("stripe-right")
            .exact_size(STRIPE_W)
            .frame(Frame::new().fill(p.shell))
            .resizable(false)
            .show_separator_line(square)
            .show(ui, |ui| self.stripe_right(ui));
        if self.show_bottom {
            egui::Panel::bottom("bottom")
                .default_size(232.0)
                .size_range(120.0..=600.0)
                .resizable(true)
                .frame(self.island(p.panel))
                .show_separator_line(square)
                .show(ui, |ui| self.bottom_window(ui));
        }
        if self.show_project {
            egui::Panel::left("project")
                .default_size(264.0)
                .size_range(160.0..=600.0)
                .resizable(true)
                .frame(self.island(p.panel))
                .show_separator_line(square)
                .show(ui, |ui| self.project(ui));
        }
        egui::CentralPanel::default().frame(self.island(p.editor)).show(ui, |ui| self.editor(ui));
        self.close_dialog(ui.ctx());
    }
}

impl App {
    fn tick_capture(&mut self, ui: &Ui) {
        let Some(capture) = &mut self.capture else { return };
        if capture.requested {
            return;
        }
        if capture.started.elapsed() < capture.delay {
            ui.ctx().request_repaint();
            return;
        }
        capture.requested = true;
        let (path, ctx) = (capture.path.clone(), ui.ctx().clone());
        ui.ctx().request_screenshot(move |image| {
            let [w, h] = image.size;
            if let Err(e) = image::save_buffer(&path, image.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                eprintln!("capture failed: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let r = self.pill();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.app_mark(ui);
            ui.add_space(6.0);

            let project = self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.root.display().to_string());
            icons::chip(
                ui,
                &p,
                &self.widget_style(28.0),
                &format!("Project: {project}"),
                vec![
                    Part::Initials(initials(&project)),
                    Part::Text(project.clone(), icons::semibold(13.0), p.text),
                    Part::Icon(Icon::ChevD, 14.0, p.faint),
                ],
            )
            .on_hover_text(self.root.display().to_string());

            if let Some(repo) = &self.repo {
                let branch = if repo.branch.is_empty() {
                    "no branch".to_owned()
                } else {
                    repo.branch.clone()
                };
                icons::chip(
                    ui,
                    &p,
                    &self.widget_style(28.0),
                    &format!("Branch: {branch}"),
                    vec![
                        Part::Icon(Icon::Branch, 16.0, p.text),
                        Part::Text(branch.clone(), icons::ui_font(13.0), p.text),
                        Part::Icon(Icon::ChevD, 14.0, p.faint),
                    ],
                )
                .on_hover_text("Branches arrive with the Git tool window in M6");

                let (m, a, d) = (repo.count(Change::Modified), repo.count(Change::Added), repo.count(Change::Removed));
                if m + a + d > 0 {
                    ui.add_space(6.0);
                    let mut parts = Vec::new();
                    for (n, color) in [(m, p.modified), (a, p.added), (d, p.removed)].into_iter().filter(|(n, _)| *n > 0) {
                        if !parts.is_empty() {
                            parts.push(Part::Gap(10.0));
                        }
                        parts.push(Part::Dot(8.0, color));
                        parts.push(Part::Text(n.to_string(), icons::semibold(13.0), p.text));
                    }
                    let style = ChipStyle {
                        pad: 10.0,
                        gap: 5.0,
                        ..self.widget_style(28.0)
                    };
                    let label = format!("Local changes: {m} modified, {a} added, {d} removed. Open Git");
                    if icons::chip(ui, &p, &style, &label, parts).on_hover_text(&label).clicked() {
                        self.show_tool(Bottom::Git);
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                icons::icon_button(ui, &p, r, 30.0, Icon::Gear, "Settings (arrive in M9)", Tone::Normal);
                icons::icon_button(ui, &p, r, 30.0, Icon::Search, "Find anything (arrives in M2)", Tone::Normal);
                let roller = icons::icon_button(ui, &p, r, 30.0, Icon::Roller, "Theme and corners", Tone::Normal);
                egui::Popup::menu(&roller).align(egui::RectAlign::BOTTOM_END).show(|ui| self.theme_menu(ui));
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 18.0), Sense::hover());
                ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0, p.line_soft));
                icons::icon_button(ui, &p, r, 30.0, Icon::Stop, "Stop", Tone::Disabled);
                icons::icon_button(ui, &p, r, 30.0, Icon::Bug, "Debug (arrives in M7)", Tone::Colored(p.indicator));
                icons::icon_button(ui, &p, r, 30.0, Icon::Play, "Run (arrives in M5)", Tone::Colored(p.ok));
                let mut parts = Vec::new();
                if let Some(path) = self.active.and_then(|i| self.tabs.get(i)).and_then(|t| t.buffer.path()) {
                    parts.push(Part::File(path.to_path_buf()));
                }
                parts.push(Part::Text("Current File".into(), icons::ui_font(13.0), p.text));
                parts.push(Part::Icon(Icon::ChevD, 14.0, p.faint));
                let style = ChipStyle {
                    fill: Some(p.panel),
                    stroke: Some(p.line_soft),
                    ..self.widget_style(28.0)
                };
                icons::chip(ui, &p, &style, "Run configuration: Current File", parts).on_hover_text("Run configurations arrive in M5");
            });
        });
    }

    /// The theme and corner-style menu under the paint roller. Keys 1–3 pick a theme.
    fn theme_menu(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        ui.set_width(212.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3].into_iter().enumerate() {
            if ui.input(|i| i.key_pressed(key))
                && let Some(theme) = Theme::ALL.get(n)
            {
                self.theme = *theme;
                ui.close();
            }
        }
        let heading = |ui: &mut Ui, text: &str| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            let g = ui.painter().layout_no_wrap(text.to_owned(), icons::semibold(12.0), p.muted);
            ui.painter().galley(pos2(rect.left() + 8.0, rect.bottom() - 6.0 - g.size().y), g, p.muted);
        };
        heading(ui, "Theme");
        for (n, theme) in Theme::ALL.into_iter().enumerate() {
            let tp = theme.palette();
            let swatches = [tp.editor, tp.shell, if theme == Theme::Forest { tp.caret } else { tp.indicator }];
            if self.menu_row(ui, Some(n + 1), theme.name(), self.theme == theme, |ui, right, y| {
                for (i, c) in swatches.into_iter().rev().enumerate() {
                    let r = Rect::from_center_size(pos2(right - 5.0 - i as f32 * 13.0, y), vec2(10.0, 10.0));
                    ui.painter().rect_filled(r, 3.0, c);
                    ui.painter()
                        .rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(127).gamma_multiply(0.35)), egui::StrokeKind::Inside);
                }
            }) {
                self.theme = theme;
                ui.close();
            }
        }
        ui.add_space(4.0);
        let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .hline(sep.shrink2(vec2(2.0, 0.0)).x_range(), sep.center().y, Stroke::new(1.0, p.line_soft));
        ui.add_space(4.0);
        heading(ui, "Corners");
        for corners in Corners::ALL {
            let on = self.corners == corners;
            if self.menu_row(ui, None, corners.name(), on, |ui, right, y| {
                let color = if on { p.text } else { p.muted };
                let radius = match corners {
                    Corners::Square => 0.0,
                    Corners::Standard => 5.0,
                    Corners::Rounded => 12.0,
                };
                corner_glyph(ui.painter(), pos2(right - 14.0, y - 7.0), radius, Stroke::new(1.75, color));
            }) {
                self.corners = corners;
                ui.close();
            }
        }
    }

    /// One radio row of the theme menu; `extra` draws at the right edge. Returns true when picked.
    fn menu_row(&self, ui: &mut Ui, num: Option<usize>, name: &str, on: bool, extra: impl FnOnce(&Ui, f32, f32)) -> bool {
        let p = self.theme.palette();
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let radius = self.radii().control;
        if on {
            ui.painter().rect_filled(rect, radius, p.select);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, radius, p.hover);
        }
        let y = rect.center().y;
        if let Some(n) = num {
            let g = ui
                .painter()
                .layout_no_wrap(n.to_string(), icons::ui_font(13.0), if on { p.text } else { p.muted });
            ui.painter().galley(pos2(rect.left() + 8.0, y - g.size().y / 2.0), g, p.muted);
        }
        let g = ui.painter().layout_no_wrap(name.to_owned(), icons::ui_font(13.0), p.text);
        ui.painter().galley(pos2(rect.left() + 28.0, y - g.size().y / 2.0), g, p.text);
        extra(ui, rect.right() - 8.0, y);
        resp.clicked()
    }

    fn app_mark(&self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        resp.on_hover_text("CodeCraft");
        let uv = Rect::from_min_max(pos2(0.25, 0.25), pos2(0.75, 0.75));
        egui::Image::from_texture(egui::load::SizedTexture::from_handle(&self.mark))
            .uv(uv)
            .corner_radius(7)
            .paint_at(ui, rect);
        let painter = ui.painter();
        let window = Rect::from_center_size(rect.center(), vec2(16.0, 13.0));
        painter.rect_filled(window, 3.0, Color32::from_rgb(0x0F, 0x3D, 0x30));
        for (i, color) in [
            Color32::from_rgb(0xFF, 0xD5, 0x4A),
            Color32::from_rgb(0xA8, 0xEA, 0xD3),
            Color32::from_rgb(0xD0, 0xD7, 0xD5),
        ]
        .into_iter()
        .enumerate()
        {
            painter.circle_filled(pos2(window.left() + 4.5 + i as f32 * 4.0, window.top() + 4.5), 1.5, color);
        }
    }

    /// Open a bottom tool window, or hide it when it is already the one showing.
    fn show_tool(&mut self, tool: Bottom) {
        if self.show_bottom && self.bottom == tool {
            self.show_bottom = false;
        } else {
            self.bottom = tool;
            self.show_bottom = true;
        }
    }

    fn stripe_left(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let r = self.pill();
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add_space(8.0);
            let tone = |on: bool| if on { Tone::Active } else { Tone::Normal };
            if icons::icon_button(ui, &p, r, 30.0, Icon::Files, "Project", tone(self.show_project)).clicked() {
                self.show_project = !self.show_project;
            }
            let git_on = self.show_bottom && self.bottom == Bottom::Git;
            if icons::icon_button(ui, &p, r, 30.0, Icon::Commit, "Commit (changes are listed in Git)", tone(git_on)).clicked() {
                self.show_tool(Bottom::Git);
            }
            icons::icon_button(ui, &p, r, 30.0, Icon::Struct, "Structure (arrives in M1)", Tone::Normal);
            let tools = Bottom::ALL.len() as f32;
            ui.add_space((ui.available_height() - tools * 34.0 - 4.0).max(0.0));
            for tool in Bottom::ALL {
                let on = self.show_bottom && self.bottom == tool;
                if icons::icon_button(ui, &p, r, 30.0, tool.icon(), tool.name(), tone(on)).clicked() {
                    self.show_tool(tool);
                }
            }
        });
    }

    fn stripe_right(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let r = self.pill();
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add_space(8.0);
            let bell = icons::icon_button(ui, &p, r, 30.0, Icon::Bell, "Notifications", Tone::Normal);
            if self.error.is_some() {
                icons::count_badge(ui, &p, bell.rect, 1);
            }
            icons::icon_button(ui, &p, r, 30.0, Icon::Db, "Database (not planned for v1)", Tone::Normal);
            icons::icon_button(ui, &p, r, 30.0, Icon::Struct, "Outline (arrives in M1)", Tone::Normal);
        });
    }

    fn panel_head(&self, ui: &mut Ui, title: &str) -> bool {
        let p = self.theme.palette();
        let mut hide = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), HEAD_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(12.0);
            let g = ui.painter().layout_no_wrap(title.to_owned(), icons::semibold(13.0), p.text);
            let (rect, _) = ui.allocate_exact_size(vec2(g.size().x, HEAD_H), Sense::hover());
            ui.painter().galley(pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, p.text);
            let (chev, _) = ui.allocate_exact_size(vec2(14.0, HEAD_H), Sense::hover());
            icons::paint(ui, Icon::ChevD, chev.center(), 14.0, p.faint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                icons::icon_button(ui, &p, self.radii().small, 24.0, Icon::More, "More options", Tone::Normal);
                hide = icons::icon_button(ui, &p, self.radii().small, 24.0, Icon::Minus, "Hide", Tone::Normal).clicked();
            });
        });
        hide
    }

    fn project(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        if self.panel_head(ui, "Project") {
            self.show_project = false;
        }
        let mut open = None;
        let selected = self.active.and_then(|i| self.tabs.get(i)).and_then(|t| t.buffer.path().map(Path::to_path_buf));
        let hint = home_relative(&self.root);
        let look = tree::Look {
            p: &p,
            repo: self.repo.as_ref(),
            selected: selected.as_deref(),
            pill: self.corners == Corners::Rounded,
            root_hint: &hint,
        };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(2.0);
            self.tree.show(ui, &look, 0, &mut open);
            ui.add_space(8.0);
        });
        if let Some(path) = open {
            self.open(&path);
        }
    }

    fn bottom_window(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let changes = self.repo.as_ref().map_or(0, |r| r.files.len());
        let mut hide = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), HEAD_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            for tool in Bottom::ALL {
                let on = self.bottom == tool;
                let color = if on { p.text } else { p.muted };
                let mut parts = vec![
                    Part::Icon(tool.icon(), 16.0, color),
                    Part::Text(tool.name().into(), icons::ui_font(13.0), color),
                ];
                if tool == Bottom::Git && changes > 0 {
                    parts.push(Part::Text(changes.to_string(), icons::ui_font(11.0), p.muted));
                }
                let style = ChipStyle {
                    pad: 10.0,
                    fill: on.then_some(p.raised),
                    ..self.widget_style(28.0)
                };
                let resp = icons::chip(ui, &p, &style, tool.name(), parts);
                if resp.clicked() {
                    self.bottom = tool;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                hide = icons::icon_button(ui, &p, self.radii().small, 24.0, Icon::Minus, "Hide tool window", Tone::Normal).clicked();
                icons::icon_button(ui, &p, self.radii().small, 24.0, Icon::More, "More options", Tone::Normal);
            });
        });
        if hide {
            self.show_bottom = false;
        }
        // The body gets exactly the rest of the panel. The panel takes its next size from what its
        // content used, so the body must claim no more and no less than this rect, or the panel
        // shrinks to the content or creeps taller every frame.
        let body = ui.available_rect_before_wrap();
        ui.painter().hline(body.x_range(), body.top(), Stroke::new(1.0, p.line_soft));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        match self.bottom {
            Bottom::Run => self.run_body(&mut child),
            Bottom::Terminal => empty_state(&mut child, &p, "The terminal arrives in milestone M5 (see PLAN.md), with run configurations."),
            Bottom::Problems => empty_state(
                &mut child,
                &p,
                "Inspections and quick fixes arrive in milestone M3 (see PLAN.md). Problems will be listed here.",
            ),
            Bottom::Git => self.git_body(&mut child),
        }
        ui.advance_cursor_after_rect(body);
    }

    fn run_body(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let r = self.radii().small;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let tools = ui.available_rect_before_wrap();
            ui.allocate_ui_with_layout(vec2(40.0, tools.height()), egui::Layout::top_down(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                icons::icon_button(ui, &p, r, 28.0, Icon::Rerun, "Rerun", Tone::Disabled);
                icons::icon_button(ui, &p, r, 28.0, Icon::Xc, "Rerun failed tests", Tone::Disabled);
                icons::icon_button(ui, &p, r, 28.0, Icon::Stop, "Stop", Tone::Disabled);
            });
            ui.painter().vline(tools.left() + 40.0, tools.y_range(), Stroke::new(1.0, p.line_soft));
            ui.vertical(|ui| {
                empty_state(
                    ui,
                    &p,
                    "Nothing has run yet. Run configurations and test results arrive in milestone M5 (see PLAN.md).",
                )
            });
        });
    }

    fn git_body(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let Some(repo) = &self.repo else {
            empty_state(ui, &p, "This folder is not in a Git repository, or Git is not installed.");
            return;
        };
        if repo.files.is_empty() {
            empty_state(ui, &p, &format!("No local changes on {}.", repo.branch));
            return;
        }
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(6.0);
            for (path, change) in &repo.files {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, p.hover);
                }
                let color = match change {
                    Change::Modified => p.modified_text,
                    Change::Added => p.added_text,
                    Change::Removed => p.removed,
                };
                let y = rect.center().y;
                icons::file_badge(ui, &p, path, pos2(rect.left() + 22.0, y));
                let rel = path.strip_prefix(&repo.top).unwrap_or(path).display().to_string();
                let g = ui.painter().layout_no_wrap(rel.clone(), icons::ui_font(13.0), color);
                ui.painter().galley(pos2(rect.left() + 38.0, y - g.size().y / 2.0), g, color);
                let tag = ui.painter().layout_no_wrap(change.label().to_owned(), icons::ui_font(12.0), p.faint);
                ui.painter()
                    .galley(pos2(rect.right() - 14.0 - tag.size().x, y - tag.size().y / 2.0), tag, p.faint);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{rel}, {}", change.label())));
                if resp.clicked() && *change != Change::Removed {
                    open = Some(path.clone());
                }
            }
        });
        if let Some(path) = open {
            self.open(&path);
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let style = ChipStyle {
            height: 20.0,
            pad: 7.0,
            gap: 5.0,
            radius: self.radii().small,
            fill: None,
            stroke: None,
            hover: p.hover,
        };
        let font = icons::ui_font(12.0);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tab = self.active.and_then(|i| self.tabs.get(i));
            if let Some(path) = tab.and_then(|t| t.buffer.path()) {
                let rel = path.strip_prefix(self.root.parent().unwrap_or(&self.root)).unwrap_or(path);
                let names: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                let mut job = egui::text::LayoutJob::default();
                for (i, name) in names.iter().enumerate() {
                    let last = i + 1 == names.len();
                    let (f, c) = if last { (icons::semibold(12.0), p.text) } else { (font.clone(), p.muted) };
                    job.append(name, 0.0, egui::TextFormat::simple(f, c));
                    if !last {
                        job.append(" › ", 0.0, egui::TextFormat::simple(font.clone(), p.faint));
                    }
                }
                let g = ui.painter().layout_job(job);
                let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 14.0, 20.0), Sense::hover());
                ui.painter().galley(pos2(rect.left() + 7.0, rect.center().y - g.size().y / 2.0), g, p.text);
            }
            if let Some(error) = &self.error {
                icons::chip(
                    ui,
                    &p,
                    &style,
                    error,
                    vec![Part::Icon(Icon::Alert, 12.0, p.error), Part::Text(error.clone(), font.clone(), p.error)],
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if let Some(repo) = &self.repo {
                    icons::chip(
                        ui,
                        &p,
                        &style,
                        &format!("Branch {}", repo.branch),
                        vec![Part::Icon(Icon::Branch, 12.0, p.muted), Part::Text(repo.branch.clone(), font.clone(), p.muted)],
                    );
                }
                if let Some(tab) = tab {
                    let seg = |ui: &mut Ui, text: String, tip: &str| {
                        icons::chip(ui, &p, &style, &text, vec![Part::Text(text.clone(), font.clone(), p.muted)]).on_hover_text(tip);
                    };
                    seg(ui, tab.lang.name().to_owned(), "Language. Language servers arrive in M3.");
                    seg(ui, tab.indent_label.clone(), "Indentation");
                    seg(ui, "UTF-8".to_owned(), "File encoding");
                    seg(ui, if tab.buffer.line_ending() == "\r\n" { "CRLF" } else { "LF" }.to_owned(), "Line separator");
                    let (line, col) = tab.caret_line_col();
                    seg(ui, format!("{line}:{col}"), "Line and column");
                }
            });
        });
    }

    fn editor(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        self.tab_bar(ui);

        let Some(active) = self.active else {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("Open a file from the Project tool window").color(p.muted));
            });
            return;
        };
        let root = self.root.clone();
        let Some(tab) = self.tabs.get_mut(active) else { return };

        // Breadcrumbs
        let (crumbs, _) = ui.allocate_exact_size(vec2(ui.available_width(), CRUMBS_H), Sense::hover());
        let rel = tab
            .buffer
            .path()
            .map(|path| path.strip_prefix(&root).unwrap_or(path).to_path_buf())
            .unwrap_or_default();
        let names: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut x = crumbs.left() + 12.0;
        for (i, name) in names.iter().enumerate() {
            let last = i + 1 == names.len();
            let g = ui
                .painter()
                .layout_no_wrap(name.clone(), icons::ui_font(12.0), if last { p.text } else { p.muted });
            ui.painter().galley(pos2(x, crumbs.center().y - g.size().y / 2.0), g.clone(), p.muted);
            x += g.size().x + 2.0;
            if !last {
                icons::paint(ui, Icon::ChevR, pos2(x + 6.0, crumbs.center().y), 12.0, p.faint);
                x += 14.0;
            }
        }
        ui.painter().hline(crumbs.x_range(), crumbs.bottom(), Stroke::new(1.0, p.line_soft));

        let outcome = editor::show(ui, tab, &p, &mut self.clip);
        if outcome.error.is_some() {
            self.error = outcome.error;
        }
    }

    fn tab_bar(&mut self, ui: &mut Ui) {
        let p = self.theme.palette();
        let r = self.radii();
        let square = self.corners == Corners::Square;
        let rounded = self.corners == Corners::Rounded;
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), TABS_H), Sense::hover());
        ui.painter().rect_filled(
            bar,
            CornerRadius {
                nw: r.panel,
                ne: r.panel,
                sw: 0,
                se: 0,
            },
            p.panel,
        );
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.line_soft));
        let inset = if square {
            0.0
        } else if rounded {
            6.0
        } else {
            4.0
        };
        let mut x = bar.left() + inset;
        let top = bar.top() + inset;
        let mut close = None;
        let mut pick = None;
        for (i, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(i);
            let path = tab.buffer.path().map(Path::to_path_buf).unwrap_or_default();
            let change = self.change(&path);
            let name_font = icons::ui_font(13.0);
            let g = ui.painter().layout_no_wrap(tab.name.clone(), name_font, Color32::PLACEHOLDER);
            let w = 12.0 + 15.0 + 7.0 + g.size().x + 7.0 + 18.0 + 10.0;
            let rect = Rect::from_min_max(pos2(x, top), pos2(x + w, bar.bottom()));
            if rect.left() > bar.right() {
                break;
            }
            let id = ui.scope_id().with(("tab", i));
            let resp = ui.interact(rect, id, Sense::click());
            let x_rect = Rect::from_center_size(pos2(rect.right() - 10.0 - 9.0, rect.center().y), vec2(18.0, 18.0));
            let x_resp = ui.interact(x_rect, id.with("x"), Sense::click()).on_hover_text(format!("Close {}", tab.name));
            let radius = if square {
                CornerRadius::ZERO
            } else {
                CornerRadius {
                    nw: r.control,
                    ne: r.control,
                    sw: 0,
                    se: 0,
                }
            };
            if active {
                ui.painter().rect_filled(rect, radius, p.editor);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, radius, p.hover);
            }
            if square {
                ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, p.line_soft));
            }
            let y = rect.center().y;
            icons::file_badge(ui, &p, &path, pos2(rect.left() + 12.0 + 7.5, y));
            let color = match change {
                Some(Change::Modified) => p.modified_text,
                Some(Change::Added) => p.added_text,
                _ if active || resp.hovered() => p.text,
                _ => p.muted,
            };
            ui.painter().galley(pos2(rect.left() + 34.0, y - g.size().y / 2.0), g, color);
            if x_resp.hovered() {
                ui.painter().rect_filled(x_rect, r.small, p.raised);
            }
            if tab.buffer.is_modified() && !x_resp.hovered() {
                // Unsaved changes: a dot where the close button is, until the pointer reaches it.
                ui.painter().circle_filled(x_rect.center(), 4.0, p.text);
            } else {
                icons::paint(ui, Icon::X, x_rect.center(), 12.0, if x_resp.hovered() { p.text } else { p.faint });
            }
            if active {
                let (l, rr) = if square {
                    (rect.left(), rect.right())
                } else {
                    (rect.left() + 8.0, rect.right() - 8.0)
                };
                let underline = Rect::from_min_max(pos2(l, rect.bottom() - 2.0), pos2(rr, rect.bottom()));
                ui.painter().rect_filled(underline, if square { 0.0 } else { 2.0 }, p.indicator);
            }
            let mut state = change.map(|c| format!(", {}", c.label())).unwrap_or_default();
            if tab.buffer.is_modified() {
                state.push_str(", unsaved changes");
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, format!("{}{state}", tab.name)));
            if x_resp.clicked() || resp.middle_clicked() {
                close = Some(i);
            } else if resp.clicked() {
                pick = Some(i);
            }
            x += w + if square { 0.0 } else { 2.0 };
        }
        if let Some(i) = pick {
            self.active = Some(i);
            self.tabs[i].focus = true;
        }
        if let Some(i) = close {
            self.close(i);
        }
    }
}

/// A top-left corner drawn with `radius`, its box's top-left at `at`, 14 points a side.
fn corner_glyph(painter: &egui::Painter, at: egui::Pos2, radius: f32, stroke: Stroke) {
    let side = 14.0;
    let r = radius.min(side);
    let mut points = vec![pos2(at.x, at.y + side)];
    let steps = 10;
    for s in 0..=steps {
        let a = std::f32::consts::FRAC_PI_2 * s as f32 / steps as f32;
        points.push(pos2(at.x + r - r * a.cos(), at.y + r - r * a.sin()));
    }
    points.push(pos2(at.x + side, at.y));
    painter.add(egui::Shape::line(points, stroke));
}

fn empty_state(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(egui::RichText::new(text).color(p.muted));
    });
}

/// Two letters for the project badge: the first letters of the first two words, or the first two letters.
fn initials(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        prev_lower = ch.is_lowercase();
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    let letters: String = match words.as_slice() {
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
        [a] => a.chars().take(2).collect(),
        [] => "?".into(),
    };
    letters.to_uppercase()
}

/// `C:\Users\me\Dev\x` → `~\Dev\x` when it sits under the home folder.
fn home_relative(path: &Path) -> String {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

/// Segoe UI (regular and semibold) and Cascadia Code from the system when present; otherwise egui's defaults.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let proportional = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.insert(egui::FontFamily::Name(icons::SEMIBOLD.into()), proportional);
    if let Some(dir) = std::env::var_os("WINDIR").map(|w| PathBuf::from(w).join("Fonts")) {
        let mut add = |name: &str, file: &str, family: egui::FontFamily| {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                fonts.families.entry(family).or_default().insert(0, name.to_owned());
            }
        };
        add("segoe-ui", "segoeui.ttf", egui::FontFamily::Proportional);
        add("segoe-ui-semibold", "seguisb.ttf", egui::FontFamily::Name(icons::SEMIBOLD.into()));
        add("cascadia-code", "CascadiaCode.ttf", egui::FontFamily::Monospace);
    }
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_initials() {
        assert_eq!(initials("fieldnotes"), "FI");
        assert_eq!(initials("CodeCraft"), "CC");
        assert_eq!(initials("my-app"), "MA");
        assert_eq!(initials(""), "?");
    }
}
