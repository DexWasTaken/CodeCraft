//! The Appearance page: themes, text colours, the code font and corners, with a preview. Everything applies at once.

use std::ops::Range;
use std::path::Path;

use codecraft_syntax::{Kind, Lang, Parsed};
use codecraft_text::Rope;
use codecraft_theme::{Corners, Palette, READABLE, Syntax, contrast};
use egui::text::LayoutJob;
use egui::{Color32, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, TextFormat, Ui, pos2, vec2};

use crate::fonts::{self, Code, List};
use crate::icons::Icon;
use crate::look::{Choice, Colors, Look, MATCH_THEME, hex, parse_hex};
use crate::{editor, icons, options, vscode};

const PREVIEW_W: f32 = 400.0;
/// Below this width the preview goes above the settings.
const WIDE: f32 = 880.0;

const SAMPLE: &str = "// Total up a basket of items
import { load } from './db';

const LIMIT = 20;

export class Basket {
  items: Item[] = [];

  async total(rate = 0.2) {
    const prices = await load(this.items);
    if (prices.length >= LIMIT) {
      throw new Error(`Max ${LIMIT}`);
    }
    return sum(prices) * (1 + rate);
  }
}";

pub struct Page {
    /// The sample's colours, by byte range.
    sample: Vec<(Range<usize>, Kind)>,
    theme: Editing,
    text: Editing,
    fonts: List,
    /// What the last imported theme left out, or why it couldn't be imported.
    imported: Option<(String, Vec<String>)>,
}

impl Default for Page {
    fn default() -> Page {
        let rope = Rope::from_str(SAMPLE);
        let parsed = Parsed::new(Lang::TypeScript, &rope);
        Page {
            sample: parsed.map(|p| p.runs(&rope, 0..SAMPLE.len())).unwrap_or_default(),
            theme: Editing {
                imports: true,
                ..Editing::default()
            },
            text: Editing::default(),
            fonts: List::default(),
            imported: None,
        }
    }
}

impl Page {
    pub fn show(&mut self, ui: &mut Ui, look: &mut Look, p: &Palette, dir: Option<&Path>) {
        let wide = ui.available_width() >= WIDE;
        let frame = Frame::new().inner_margin(Margin::symmetric(20, 18));
        if wide {
            egui::Panel::right("appearance-preview")
                .exact_size(PREVIEW_W)
                .resizable(false)
                .show_separator_line(false)
                .frame(frame)
                .show(ui, |ui| self.preview(ui, look, p, 16));
        } else {
            egui::Panel::top("appearance-preview-top")
                .show_separator_line(true)
                .frame(Frame::new().inner_margin(Margin::symmetric(20, 10)))
                .show(ui, |ui| self.preview(ui, look, p, 5));
        }
        egui::ScrollArea::vertical().id_salt("appearance").auto_shrink(false).show(ui, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Fields need an outline in the all-black themes.
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.line_soft);
                ui.label(RichText::new("Appearance").font(icons::semibold(20.0)).color(p.text));
                // First, as the cards below wrap differently when the gaps between panels change,
                // which would move the sliders away from the pointer.
                section(ui, p, "Corners", "How round the window's parts are.");
                corners(ui, look, p);
                section(
                    ui,
                    p,
                    "Code font",
                    "For the editor and the terminal. The list has the installed fonts with equally wide letters.",
                );
                code_font(ui, p, &mut look.code, &mut self.fonts);
                section(ui, p, "Theme", "The colours of the whole window.");
                let pick = theme_cards(ui, look, p);
                self.theme.pick(&mut look.theme, pick);
                let (from, colors) = (look.theme.name.clone(), look.palette());
                self.imported(ui, p);
                self.theme.show(ui, p, &mut look.theme, &from, colors, dir);
                if std::mem::take(&mut self.theme.import) {
                    self.import(look);
                }
                section(ui, p, "Text colours", "Colours for code. Any set goes with any theme.");
                let pick = text_cards(ui, look, p);
                self.text.pick(&mut look.text, pick);
                // Not the theme's name: "My Dark" would look like a theme.
                let from = if look.text.name == MATCH_THEME { "text colours" } else { &look.text.name };
                let (from, colors) = (from.to_owned(), look.palette().syntax);
                self.text.show(ui, p, &mut look.text, &from, colors, dir);
                ui.add_space(24.0);
            });
        });
    }

    /// Pick a VS Code theme file and make it a theme and a set of text colours of the user's own.
    pub fn import(&mut self, look: &mut Look) {
        let picked = rfd::FileDialog::new()
            .set_title("Import a VS Code theme")
            .add_filter("VS Code theme", &["json"])
            .pick_file();
        let Some(path) = picked else { return };
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        match vscode::import_file(&path) {
            Ok(theme) => {
                self.theme.finish(&mut look.theme);
                self.text.finish(&mut look.text);
                look.theme.add_named(&theme.name, theme.theme);
                look.text.add_named(&theme.name, theme.theme.syntax);
                let title = format!("Imported {file} as the theme and text colours “{}”.", look.theme.name);
                self.imported = Some((title, theme.notes));
            }
            Err(why) => self.imported = Some((format!("{file} wasn't imported."), vec![why])),
        }
    }

    /// What the last import of a theme left out.
    fn imported(&self, ui: &mut Ui, p: &Palette) {
        let Some((title, notes)) = &self.imported else { return };
        ui.add_space(12.0);
        ui.label(RichText::new(title).color(p.text));
        for note in notes {
            ui.add(egui::Label::new(RichText::new(format!("• {note}")).color(p.muted)).wrap());
        }
    }

    /// The first `lines` lines of the sample.
    fn preview(&self, ui: &mut Ui, look: &Look, p: &Palette, lines: usize) {
        let end = SAMPLE.match_indices('\n').nth(lines - 1).map_or(SAMPLE.len(), |m| m.0);
        let radius = look.corners.radii().popup;
        let frame = Frame::new().fill(p.editor).stroke(Stroke::new(1.0, p.line)).corner_radius(radius);
        frame.inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut job = LayoutJob::default();
            for (range, kind) in self.sample.iter().filter(|(r, _)| r.start < end) {
                let mut format = code_format(fonts::size(), editor::color(p, kind));
                format.italics = *kind == Kind::Comment;
                format.line_height = Some(editor::line_h());
                job.append(&SAMPLE[range.start..range.end.min(end)], 0.0, format);
            }
            // Large text is cut off, or it would push the settings aside.
            let size = vec2(ui.available_width(), lines as f32 * editor::line_h());
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let g = ui.painter().layout_job(job);
            ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(rect.min, g, p.text);
        });
        if contrast(p.text, p.editor) < READABLE || contrast(p.text, p.panel) < READABLE {
            ui.add_space(8.0);
            ui.label(RichText::new("The text is hard to read against this background.").color(p.warn));
        }
    }
}

/// What is under way in the row of controls for the user's own themes, or text colours.
#[derive(Default)]
struct Editing {
    /// The name while it is being typed.
    name: Option<String>,
    /// The delete button was clicked once.
    confirm: bool,
    /// Offers to import a VS Code theme.
    imports: bool,
    /// That was clicked.
    import: bool,
}

impl Editing {
    /// Before another one is chosen: finish a name still being typed.
    fn finish<T: Colors>(&mut self, choice: &mut Choice<T>) {
        self.confirm = false;
        if let Some(name) = self.name.take() {
            choice.rename(&name);
        }
    }

    fn pick<T: Colors>(&mut self, choice: &mut Choice<T>, name: Option<String>) {
        if let Some(name) = name
            && name != choice.name
        {
            self.finish(choice);
            choice.name = name;
        }
    }

    /// Make, rename and delete the user's own, and edit its colours. A new one starts from
    /// `colors` and is named after `from`.
    fn show<T: Colors>(&mut self, ui: &mut Ui, p: &Palette, choice: &mut Choice<T>, from: &str, colors: T, dir: Option<&Path>) {
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, p, "Make my own from this").clicked() {
                self.finish(choice);
                choice.add(from, colors);
            }
            let hint = "The theme's .json file, not the extension";
            if self.imports && button(ui, p, "Import a VS Code theme…").on_hover_text(hint).clicked() {
                self.finish(choice);
                self.import = true;
            }
            let Some(own) = choice.current() else { return };
            let mut name = self.name.take().unwrap_or_else(|| own.name.clone());
            let field = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .id(egui::Id::unique("own-name").with(T::FOLDER))
                    .desired_width(160.0)
                    .background_color(p.panel),
            );
            let field = field.on_hover_text("Name");
            if field.has_focus() {
                self.name = Some(name);
            } else if field.lost_focus() {
                choice.rename(&name);
            }
            let delete = button(ui, p, if self.confirm { "Delete for good?" } else { "Delete" });
            if delete.clicked() {
                if self.confirm {
                    choice.delete();
                }
                self.confirm = !self.confirm;
            } else if delete.clicked_elsewhere() {
                self.confirm = false;
            }
        });
        let Some(own) = choice.current() else { return };
        for (group, colors) in own.colors.groups() {
            ui.add_space(14.0);
            ui.label(RichText::new(group).font(icons::semibold(12.0)).color(p.muted));
            ui.add_space(4.0);
            color_grid(ui, p, colors);
        }
        if let Some(dir) = dir {
            ui.add_space(12.0);
            let text = format!(
                "Yours are files in {}. Copy one there from someone else and restart to use it.",
                dir.join(T::FOLDER).display()
            );
            ui.add(egui::Label::new(RichText::new(text).color(p.muted)).wrap());
        }
    }
}

fn theme_cards(ui: &mut Ui, look: &Look, p: &Palette) -> Option<String> {
    let radius = look.corners.radii().control;
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for (name, theme) in look.themes() {
            if card(ui, p, radius, vec2(128.0, 76.0), name, look.theme.name == name, |ui, rect| {
                mini_window(ui, theme, rect)
            }) {
                pick = Some(name.to_owned());
            }
        }
    });
    pick
}

fn text_cards(ui: &mut Ui, look: &Look, p: &Palette) -> Option<String> {
    let radius = look.corners.radii().control;
    let mut pick = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for (name, colors) in look.texts() {
            if card(ui, p, radius, vec2(152.0, 52.0), name, look.text.name == name, |ui, rect| {
                snippet(ui, p, &colors, rect)
            }) {
                pick = Some(name.to_owned());
            }
        }
    });
    pick
}

fn corners(ui: &mut Ui, look: &mut Look, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (name, preset) in Corners::PRESETS {
            let fill = if look.corners == preset { p.select } else { p.panel };
            if ui.add(plain_button(p, name).fill(fill)).clicked() {
                look.corners = preset;
            }
        }
    });
    ui.add_space(10.0);
    let round = look.corners.control;
    let Corners { panel, control } = &mut look.corners;
    for (label, value, max) in [
        ("Panels", panel, Corners::MAX_PANEL),
        ("Buttons, tabs and menus", control, Corners::MAX_CONTROL),
    ] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (rect, _) = ui.allocate_exact_size(vec2(160.0, 28.0), Sense::hover());
            let g = ui.painter().layout_no_wrap(label.to_owned(), icons::ui_font(13.0), p.text);
            ui.painter().galley(pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, p.text);
            slider(ui, p, round, value, max, label);
            ui.add(egui::DragValue::new(value).range(0..=max).suffix(" px"));
        });
    }
}

/// The font of code, its size, the height of lines and ligatures.
fn code_font(ui: &mut Ui, p: &Palette, code: &mut Code, list: &mut List) {
    let found = list.get(ui.ctx());
    let has_standard = found.is_some_and(|all| all.iter().any(|f| f.name == fonts::STANDARD));
    let standard = if has_standard {
        format!("{} (default)", fonts::STANDARD)
    } else {
        "Default".to_owned()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let name = code.font.as_ref().map_or(&standard, |f| &f.name);
        let label = egui::Button::new(RichText::new(name).color(p.text)).truncate();
        let label = label.fill(p.panel).stroke(Stroke::new(1.0, p.line)).min_size(vec2(240.0, 28.0));
        let open = ui.add_sized(vec2(240.0, 28.0), label.right_text(""));
        icons::paint(ui, Icon::ChevD, open.rect.right_center() - vec2(14.0, 0.0), 14.0, p.muted);
        egui::Popup::menu(&open).width(240.0).show(|ui| {
            ui.set_min_width(230.0);
            let Some(found) = found else {
                ui.label(RichText::new("Looking for fonts…").color(p.muted));
                return;
            };
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let fonts = found.iter().filter(|f| f.name != fonts::STANDARD);
                for font in std::iter::once(None).chain(fonts.map(Some)) {
                    let on = code.font.as_ref() == font;
                    let name = font.map_or(&standard, |f| &f.name);
                    let row = egui::Button::selectable(on, RichText::new(name).color(p.text)).truncate();
                    if ui.add_sized(vec2(ui.available_width(), 28.0), row.right_text("")).clicked() {
                        code.font = font.cloned();
                    }
                }
            });
        });
        if *code != Code::default() && button(ui, p, "Reset").clicked() {
            *code = Code::default();
        }
    });
    ui.add_space(8.0);
    // As high as the buttons, or the first label sits higher than the rest.
    let row = vec2(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new("Size").color(p.text));
        let size = egui::DragValue::new(&mut code.size).range(fonts::MIN_SIZE..=fonts::MAX_SIZE).suffix(" px");
        code.size = fonts::tidy(steps(ui, p, size.speed(0.1), "size") * 0.5 + code.size);
        ui.add_space(12.0);
        ui.label(RichText::new("Line height").color(p.text))
            .on_hover_text("In the editor. The terminal keeps its own.");
        let line = egui::DragValue::new(&mut code.line).range(fonts::MIN_LINE..=fonts::MAX_LINE);
        code.line = fonts::tidy_line(steps(ui, p, line.speed(0.02), "line height") * 0.1 + code.line);
    });
    ui.add_space(8.0);
    let about = "Draw signs such as => and != as one in the editor, if the font can.";
    options::option(ui, p, &mut code.ligatures, "Ligatures", about);
}

/// A number between buttons for less and more. Returns how many steps those change it by.
fn steps(ui: &mut Ui, p: &Palette, number: egui::DragValue<'_>, name: &str) -> f32 {
    let less = button(ui, p, "−").on_hover_text(format!("Smaller {name}")).clicked();
    ui.add(number.fixed_decimals(1));
    let more = button(ui, p, "+").on_hover_text(format!("Larger {name}")).clicked();
    f32::from(i8::from(more) - i8::from(less))
}

/// A slider whose knob stays inside its bar. egui handles the input but draws nothing: its knob is
/// taller than the bar, and its fill comes out on the other side of the knob.
fn slider(ui: &mut Ui, p: &Palette, round: u8, value: &mut u8, max: u8, label: &str) {
    let resp = ui.scope(|ui| {
        ui.spacing_mut().slider_width = 220.0;
        let w = &mut ui.visuals_mut().widgets;
        for look in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            look.bg_fill = egui::Color32::TRANSPARENT;
            look.fg_stroke = Stroke::NONE;
        }
        let slider = egui::Slider::new(value, 0..=max).show_value(false).trailing_fill(false);
        ui.add(slider.handle_shape(egui::style::HandleShape::Circle))
    });
    let resp = resp.inner;
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), label));
    // How far egui keeps the middle of the knob from the ends.
    let half = resp.rect.height() / 2.5;
    let bar = Rect::from_center_size(resp.rect.center(), vec2(resp.rect.width(), half * 2.0));
    let x = egui::lerp(bar.left() + half..=bar.right() - half, f32::from(*value) / f32::from(max));
    let radius = f32::from(round).min(half);
    let ring = if resp.has_focus() { p.indicator } else { p.line };
    ui.painter().rect(bar, radius, p.line, Stroke::new(1.0, ring), egui::StrokeKind::Outside);
    let fill = Rect::from_min_max(bar.min, pos2(x + half, bar.bottom()));
    ui.painter().rect_filled(fill, radius, p.select);
    let knob = Rect::from_center_size(pos2(x, bar.center().y), egui::Vec2::splat(half * 2.0 - 4.0));
    let color = if resp.hovered() || resp.dragged() { p.text } else { p.muted };
    ui.painter().rect_filled(knob, (radius - 2.0).max(0.0), color);
}

pub fn section(ui: &mut Ui, p: &Palette, title: &str, about: &str) {
    ui.add_space(24.0);
    ui.label(RichText::new(title).font(icons::semibold(15.0)).color(p.text));
    ui.label(RichText::new(about).color(p.muted));
    ui.add_space(10.0);
}

pub fn plain_button(p: &Palette, label: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).color(p.text))
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .min_size(vec2(0.0, 28.0))
}

pub fn button(ui: &mut Ui, p: &Palette, label: &str) -> egui::Response {
    ui.add(plain_button(p, label))
}

/// A picture with its name below, one of a group to pick from. Returns true when picked.
fn card(ui: &mut Ui, p: &Palette, radius: u8, size: egui::Vec2, name: &str, on: bool, picture: impl FnOnce(&Ui, Rect)) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size + vec2(0.0, 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    let top = Rect::from_min_size(rect.min, size);
    picture(ui, top);
    let hot = resp.hovered() || resp.has_focus();
    let stroke = if on {
        Stroke::new(2.0, p.indicator)
    } else {
        Stroke::new(1.0, if hot { p.muted } else { p.line })
    };
    ui.painter().rect_stroke(top, radius.min(10), stroke, StrokeKind::Outside);
    let mut job = LayoutJob::single_section(
        name.to_owned(),
        TextFormat::simple(
            if on { icons::semibold(12.5) } else { icons::ui_font(12.5) },
            if on || hot { p.text } else { p.muted },
        ),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(size.x);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.left() + 1.0, top.bottom() + 6.0), g, p.text);
    resp.clicked()
}

/// The window in small, in `t`'s colours.
fn mini_window(ui: &Ui, t: &Palette, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, t.shell);
    let inner = Rect::from_min_max(rect.min + vec2(6.0, 12.0), rect.max - vec2(6.0, 6.0));
    let (side, code) = inner.split_left_right_at_x(inner.left() + 32.0);
    let code = Rect::from_min_max(code.min + vec2(4.0, 0.0), code.max);
    for (part, fill) in [(side, t.panel), (code, t.editor)] {
        painter.rect(part, 3.0, fill, Stroke::new(1.0, t.line_soft), StrokeKind::Inside);
    }
    let bar = |x: f32, y: f32, w: f32, color: Color32| {
        painter.rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, 3.0)), 1.5, color);
    };
    bar(rect.left() + 8.0, rect.top() + 5.0, 14.0, t.indicator);
    painter.rect_filled(Rect::from_min_size(side.min + vec2(3.0, 5.0), vec2(26.0, 9.0)), 2.0, t.select);
    for (i, w) in [18.0, 14.0, 20.0, 12.0].into_iter().enumerate() {
        bar(side.left() + 6.0, side.top() + 8.0 + i as f32 * 11.0, w, if i == 0 { t.text } else { t.muted });
    }
    let s = t.syntax;
    for (i, parts) in [
        [(0.0, 14.0, s.keyword), (17.0, 22.0, s.function)],
        [(6.0, 18.0, s.plain), (27.0, 20.0, s.string)],
        [(6.0, 12.0, s.type_name), (21.0, 12.0, s.number)],
        [(0.0, 34.0, s.comment), (37.0, 8.0, s.comment)],
    ]
    .into_iter()
    .enumerate()
    {
        for (x, w, color) in parts {
            bar(code.left() + 8.0 + x, code.top() + 8.0 + i as f32 * 11.0, w, color);
        }
    }
}

/// Two short lines of code in `s`, on the editor's background.
fn snippet(ui: &Ui, p: &Palette, s: &Syntax, rect: Rect) {
    ui.painter().rect_filled(rect, 5.0, p.editor);
    let mut job = LayoutJob::default();
    for (text, color) in [
        ("let ", s.keyword),
        ("row", s.plain),
        (": ", s.punct),
        ("Row", s.type_name),
        (" = ", s.punct),
        ("12", s.number),
        ("\n", s.plain),
        ("load", s.function),
        ("(", s.punct),
        ("'a'", s.string),
        (") ", s.punct),
        ("// go", s.comment),
    ] {
        job.append(text, 0.0, code_format(11.5, color));
    }
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, s.plain);
}

fn code_format(size: f32, color: Color32) -> TextFormat {
    TextFormat::simple(egui::FontId::monospace(size), color)
}

/// Colours to change, each with its name, a picker and its hex value.
fn color_grid(ui: &mut Ui, p: &Palette, colors: Vec<codecraft_theme::Named<'_>>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(20.0, 6.0);
        for (key, label, color) in colors {
            ui.allocate_ui_with_layout(vec2(236.0, 26.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(236.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.push_id(key, |ui| {
                    let mut edited = *color;
                    egui::color_picker::color_edit_button_srgba(ui, &mut edited, egui::color_picker::Alpha::Opaque).on_hover_text(label);
                    if edited != *color {
                        *color = edited;
                    }
                });
                hex_field(ui, p, key, color);
                ui.add(egui::Label::new(RichText::new(label).color(p.text)).truncate().selectable(false));
            });
        }
    });
}

/// A text field for a colour's hex value. What is typed counts as soon as it is a colour.
fn hex_field(ui: &mut Ui, p: &Palette, key: &str, color: &mut Color32) {
    let id = egui::Id::unique("hex").with(key);
    let typed = ui.data(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| hex(*color));
    let field = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .font(egui::FontId::monospace(12.0))
            .desired_width(64.0)
            .background_color(p.panel),
    );
    if field.changed()
        && let Some(new) = parse_hex(&text)
    {
        *color = new;
    }
    // Asked first: inside `data_mut` it would wait for itself forever.
    let typing = field.has_focus();
    ui.data_mut(|d| {
        if typing {
            d.insert_temp(id, text);
        } else {
            d.remove::<String>(id);
        }
    });
}
