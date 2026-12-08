//! Line icons (the sketch's SVGs, tinted per theme), file-type badges and the small painted parts
//! that toolbar widgets, tabs and status segments are built from.

use std::path::Path;

use codecraft_syntax::SymbolKind;
use codecraft_theme::Palette;
use egui::{Color32, CornerRadius, FontFamily, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    ChevD,
    ChevL,
    ChevR,
    ChevU,
    Folder,
    FolderPlus,
    FilePlus,
    Cut,
    Copy,
    Clipboard,
    Pencil,
    Trash,
    External,
    Branch,
    Play,
    Bug,
    Stop,
    Pause,
    StepOver,
    StepInto,
    StepOut,
    Search,
    Gear,
    Files,
    Struct,
    Term,
    Alert,
    Check,
    Bell,
    Bulb,
    X,
    Xc,
    Rerun,
    More,
    Minus,
    Plus,
    Roller,
    Git,
    ArrowUp,
    ArrowDown,
    Fetch,
    Undo,
    Diff,
    File,
    FileText,
    FileBraces,
    FileConfig,
    FileCode,
    FileImage,
    FileMusic,
    Split,
    History,
}

impl Icon {
    fn source(self) -> egui::ImageSource<'static> {
        match self {
            Icon::ChevD => egui::include_image!("../icons/chev-d.svg"),
            Icon::ChevL => egui::include_image!("../icons/chev-l.svg"),
            Icon::ChevR => egui::include_image!("../icons/chev-r.svg"),
            Icon::ChevU => egui::include_image!("../icons/chev-u.svg"),
            Icon::Folder => egui::include_image!("../icons/folder.svg"),
            Icon::FolderPlus => egui::include_image!("../icons/folder-plus.svg"),
            Icon::FilePlus => egui::include_image!("../icons/file-plus.svg"),
            Icon::Cut => egui::include_image!("../icons/cut.svg"),
            Icon::Copy => egui::include_image!("../icons/copy.svg"),
            Icon::Clipboard => egui::include_image!("../icons/clipboard.svg"),
            Icon::Pencil => egui::include_image!("../icons/pencil.svg"),
            Icon::Trash => egui::include_image!("../icons/trash.svg"),
            Icon::External => egui::include_image!("../icons/external.svg"),
            Icon::Branch => egui::include_image!("../icons/branch.svg"),
            Icon::Play => egui::include_image!("../icons/play.svg"),
            Icon::Bug => egui::include_image!("../icons/bug.svg"),
            Icon::Stop => egui::include_image!("../icons/stop.svg"),
            Icon::Pause => egui::include_image!("../icons/pause.svg"),
            Icon::StepOver => egui::include_image!("../icons/step-over.svg"),
            Icon::StepInto => egui::include_image!("../icons/step-into.svg"),
            Icon::StepOut => egui::include_image!("../icons/step-out.svg"),
            Icon::Search => egui::include_image!("../icons/search.svg"),
            Icon::Gear => egui::include_image!("../icons/gear.svg"),
            Icon::Files => egui::include_image!("../icons/files.svg"),
            Icon::Struct => egui::include_image!("../icons/struct.svg"),
            Icon::Term => egui::include_image!("../icons/term.svg"),
            Icon::Alert => egui::include_image!("../icons/alert.svg"),
            Icon::Check => egui::include_image!("../icons/check.svg"),
            Icon::Bell => egui::include_image!("../icons/bell.svg"),
            Icon::Bulb => egui::include_image!("../icons/bulb.svg"),
            Icon::X => egui::include_image!("../icons/x.svg"),
            Icon::Xc => egui::include_image!("../icons/xc.svg"),
            Icon::Rerun => egui::include_image!("../icons/rerun.svg"),
            Icon::More => egui::include_image!("../icons/more.svg"),
            Icon::Minus => egui::include_image!("../icons/minus.svg"),
            Icon::Plus => egui::include_image!("../icons/plus.svg"),
            Icon::Roller => egui::include_image!("../icons/roller.svg"),
            Icon::Git => egui::include_image!("../icons/git.svg"),
            Icon::ArrowUp => egui::include_image!("../icons/arrow-up.svg"),
            Icon::ArrowDown => egui::include_image!("../icons/arrow-down.svg"),
            Icon::Fetch => egui::include_image!("../icons/fetch.svg"),
            Icon::Undo => egui::include_image!("../icons/undo.svg"),
            Icon::Diff => egui::include_image!("../icons/diff.svg"),
            Icon::File => egui::include_image!("../icons/file.svg"),
            Icon::FileText => egui::include_image!("../icons/file-text.svg"),
            Icon::FileBraces => egui::include_image!("../icons/file-braces.svg"),
            Icon::FileConfig => egui::include_image!("../icons/file-config.svg"),
            Icon::FileCode => egui::include_image!("../icons/file-code.svg"),
            Icon::Split => egui::include_image!("../icons/split.svg"),
            Icon::History => egui::include_image!("../icons/history.svg"),
            Icon::FileImage => egui::include_image!("../icons/file-image.svg"),
            Icon::FileMusic => egui::include_image!("../icons/file-music.svg"),
        }
    }
}

/// Paint `icon` centred on `center` at `size` points, in `color`.
pub fn paint(ui: &Ui, icon: Icon, center: egui::Pos2, size: f32, color: Color32) {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    egui::Image::new(icon.source()).tint(color).paint_at(ui, rect);
}

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Text on one line, cut off with … when it is wider than `width`.
pub fn short(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Segoe UI Semibold where installed, otherwise the regular face.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub const SEMIBOLD: &str = "semibold";

/// How an icon button should look.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    /// Tinted with a fixed colour (run in green, errors in red).
    Colored(Color32),
    /// Pressed: a raised plate behind it.
    Active,
    Disabled,
}

/// A square icon button of `side` points.
pub fn icon_button(ui: &mut Ui, p: &Palette, radius: u8, side: f32, icon: Icon, label: &str, tone: Tone) -> egui::Response {
    let sense = if tone == Tone::Disabled { Sense::hover() } else { Sense::click() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), sense);
    let resp = resp.on_hover_text(label);
    let selected = tone == Tone::Active;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, tone != Tone::Disabled, selected, label));
    let hot = tone != Tone::Disabled && (resp.hovered() || resp.has_focus());
    if selected {
        ui.painter().rect_filled(rect, radius, p.plate());
    } else if hot {
        ui.painter().rect_filled(rect, radius, p.hover);
    }
    let color = match tone {
        Tone::Colored(c) => c,
        Tone::Active => p.text,
        Tone::Disabled => p.muted.gamma_multiply(0.45),
        Tone::Normal if hot => p.text,
        Tone::Normal => p.muted,
    };
    let size = if side >= 28.0 { 16.0 } else { 14.0 };
    paint(ui, icon, rect.center(), size, color);
    resp
}

/// A small count bubble pinned to the top-right of a button.
pub fn count_badge(ui: &Ui, p: &Palette, anchor: Rect, count: usize) {
    let text = ui.painter().layout_no_wrap(count.to_string(), semibold(9.0), p.editor);
    let w = (text.size().x + 6.0).max(13.0);
    let rect = Rect::from_min_size(pos2(anchor.right() - w - 1.0, anchor.top() + 1.0), vec2(w, 13.0));
    ui.painter().rect_filled(rect, 7.0, p.error);
    ui.painter().galley(rect.center() - text.size() / 2.0, text, p.editor);
}

/// What kind of file a path is: a filled letter badge for code languages, a tinted line icon for
/// everything else.
pub fn file_badge(ui: &Ui, p: &Palette, path: &Path, center: egui::Pos2) {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    // (label, fill, ink) for the code languages.
    let badge = match ext.as_str() {
        "ts" | "tsx" | "mts" | "cts" => Some(("TS", Color32::from_rgb(0x2F, 0x74, 0xC0), Color32::WHITE)),
        "js" | "jsx" | "mjs" | "cjs" => Some(("JS", Color32::from_rgb(0xE9, 0xCF, 0x4B), Color32::from_rgb(0x2B, 0x25, 0x00))),
        "py" | "pyi" => Some(("PY", Color32::from_rgb(0x3B, 0x6F, 0xA3), Color32::from_rgb(0xFF, 0xE8, 0x73))),
        "rs" => Some(("RS", Color32::from_rgb(0xB8, 0x55, 0x2E), Color32::WHITE)),
        _ => None,
    };
    if let Some((label, fill, ink)) = badge {
        let rect = Rect::from_center_size(center, Vec2::splat(15.0));
        ui.painter().rect_filled(rect, 3.0, fill);
        let galley = ui.painter().layout_no_wrap(label.to_owned(), semibold(8.5), ink);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
        return;
    }
    let (icon, color) = match ext.as_str() {
        "md" | "markdown" | "txt" | "rst" => (Icon::FileText, p.syntax.type_name),
        "json" | "jsonc" => (Icon::FileBraces, p.syntax.string),
        "toml" | "yaml" | "yml" | "lock" | "ini" | "cfg" | "env" => (Icon::FileConfig, p.syntax.number),
        "html" | "htm" | "svg" | "xml" => (Icon::FileCode, p.syntax.keyword),
        "css" | "scss" | "less" => (Icon::FileCode, p.syntax.constant),
        "png" | "jpg" | "jpeg" | "gif" | "ico" | "webp" => (Icon::FileImage, p.ok),
        "mp3" => (Icon::FileMusic, p.syntax.constant),
        _ if name.starts_with('.') => (Icon::FileConfig, p.faint),
        _ => (Icon::File, p.faint),
    };
    paint(ui, icon, center, 17.0, color);
}

/// What an outline entry is: its first letter in an outlined box, tinted like the name in code.
pub fn symbol_badge(ui: &Ui, p: &Palette, kind: SymbolKind, center: egui::Pos2) {
    let (letter, color) = match kind {
        SymbolKind::Class => ("C", p.syntax.type_name),
        SymbolKind::Struct => ("S", p.syntax.type_name),
        SymbolKind::Impl => ("{}", p.muted),
        SymbolKind::Interface => ("I", p.syntax.type_name),
        SymbolKind::Enum => ("E", p.syntax.type_name),
        SymbolKind::Type => ("T", p.syntax.type_name),
        SymbolKind::Namespace => ("N", p.syntax.type_name),
        SymbolKind::Function => ("F", p.syntax.keyword),
        SymbolKind::Method => ("M", p.syntax.keyword),
        SymbolKind::Variable => ("V", p.syntax.constant),
        SymbolKind::Element => ("<>", p.syntax.keyword),
        SymbolKind::Rule => ("#", p.syntax.function),
        SymbolKind::Key => ("K", p.syntax.type_name),
    };
    letter_badge(ui, letter, color, center);
}

/// A letter in an outlined box.
pub fn letter_badge(ui: &Ui, letter: &str, color: Color32, center: egui::Pos2) {
    let rect = Rect::from_center_size(center, Vec2::splat(16.0));
    ui.painter()
        .rect_stroke(rect, 4.0, Stroke::new(1.0, color.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    let g = ui.painter().layout_no_wrap(letter.to_owned(), semibold(11.0), color);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, color);
}

/// Project initials on a green square.
pub fn initials_badge(ui: &Ui, text: &str, rect: Rect, radius: u8, size: f32) {
    ui.painter().rect_filled(rect, radius, Color32::from_rgb(0x0B, 0x7A, 0x54));
    let g = ui.painter().layout_no_wrap(text.to_owned(), semibold(size), Color32::WHITE);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
}

/// One piece of a [`chip`]: the toolbar widgets, bottom tabs and status segments are rows of these.
pub enum Part {
    Icon(Icon, f32, Color32),
    Text(String, FontId, Color32),
    File(std::path::PathBuf),
    /// Project initials on a green square.
    Initials(String),
    Dot(f32, Color32),
    Gap(f32),
}

pub struct ChipStyle {
    pub height: f32,
    pub pad: f32,
    pub gap: f32,
    pub radius: u8,
    pub fill: Option<Color32>,
    pub stroke: Option<Color32>,
    pub hover: Color32,
}

/// A clickable row of parts with a hover plate, like the sketch's `.widget`.
pub fn chip(ui: &mut Ui, p: &Palette, style: &ChipStyle, label: &str, parts: Vec<Part>) -> egui::Response {
    let mut galleys = Vec::with_capacity(parts.len());
    let mut width = style.pad * 2.0;
    for (i, part) in parts.iter().enumerate() {
        let (w, galley) = match part {
            Part::Icon(_, size, _) => (*size, None),
            Part::Text(text, font, color) => {
                let g = ui.painter().layout_no_wrap(text.clone(), font.clone(), *color);
                (g.size().x, Some(g))
            }
            Part::File(_) => (16.0, None),
            Part::Initials(_) => (20.0, None),
            Part::Dot(d, _) => (*d, None),
            Part::Gap(g) => (*g - style.gap, None),
        };
        width += w + if i > 0 { style.gap } else { 0.0 };
        galleys.push((w, galley));
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(width, style.height), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let radius = CornerRadius::same(style.radius);
    if resp.hovered() {
        ui.painter().rect_filled(rect, radius, style.hover);
    } else if let Some(fill) = style.fill {
        ui.painter().rect_filled(rect, radius, fill);
    }
    if let Some(stroke) = style.stroke {
        ui.painter().rect_stroke(rect, radius, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    }
    let mut x = rect.left() + style.pad;
    let cy = rect.center().y;
    for (i, (part, (w, galley))) in parts.into_iter().zip(galleys).enumerate() {
        if i > 0 {
            x += style.gap;
        }
        let center = pos2(x + w / 2.0, cy);
        match part {
            Part::Icon(icon, size, color) => paint(ui, icon, center, size, color),
            Part::Text(_, _, color) => {
                if let Some(g) = galley {
                    ui.painter().galley(pos2(x, cy - g.size().y / 2.0), g, color);
                }
            }
            Part::File(path) => file_badge(ui, p, &path, center),
            Part::Initials(text) => {
                let r = Rect::from_center_size(center, Vec2::splat(20.0));
                initials_badge(ui, &text, r, style.radius.min(6), 10.5);
            }
            Part::Dot(d, color) => {
                ui.painter().circle_filled(center, d / 2.0, color);
            }
            Part::Gap(_) => {}
        }
        x += w;
    }
    resp
}
