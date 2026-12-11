//! CodeCraft's design tokens (see DESIGN.md): themes on one token set, text colour sets, corner
//! rounding, and how they map onto egui's [`egui::Style`].

mod presets;

use egui::{Color32, CornerRadius, Shadow, Stroke};

pub use presets::{DARK, LIGHT, TEXT_COLORS, THEMES, TextColors};

/// How round things are, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corners {
    /// Tool windows and the editor. 0 also joins them edge to edge.
    pub panel: u8,
    /// Buttons, tabs and menus. At the maximum, buttons and selections are pills.
    pub control: u8,
}

impl Corners {
    pub const MAX_PANEL: u8 = 24;
    pub const MAX_CONTROL: u8 = 12;
    pub const STANDARD: Corners = Corners { panel: 8, control: 6 };
    pub const PRESETS: [(&str, Corners); 3] = [
        ("Square", Corners { panel: 0, control: 0 }),
        ("Standard", Corners::STANDARD),
        (
            "Rounded",
            Corners {
                panel: 16,
                control: Corners::MAX_CONTROL,
            },
        ),
    ];

    /// Panels are joined edge to edge instead of floating.
    pub fn joined(self) -> bool {
        self.panel == 0
    }

    /// Buttons and selected rows are pills.
    pub fn pills(self) -> bool {
        self.control >= Corners::MAX_CONTROL
    }

    pub fn radii(self) -> Radii {
        let panel = self.panel.min(Corners::MAX_PANEL);
        let control = self.control.min(Corners::MAX_CONTROL);
        Radii {
            small: control * 2 / 3,
            control,
            popup: control * 4 / 3,
            panel,
            gap: if panel == 0 { 0 } else { 1 + (panel / 8) as i8 },
        }
    }
}

/// Corner radii and the gap between floating panels, in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Radii {
    pub small: u8,
    pub control: u8,
    pub popup: u8,
    pub panel: u8,
    /// Space around each tool window, so there is twice as much between two; 0 joins panels edge to edge.
    pub gap: i8,
}

/// One theme's colours. Every field has a value in every theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Toolbar, tool-window stripes, status bar.
    pub shell: Color32,
    /// Tool windows and the tab bar.
    pub panel: Color32,
    /// The editor surface.
    pub editor: Color32,
    /// Popups and menus.
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub line_soft: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub select: Color32,
    pub select_soft: Color32,
    pub caret_line: Color32,
    /// Active tab underline, focus ring.
    pub indicator: Color32,
    pub line_number: Color32,
    pub caret: Color32,
    pub link: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub error: Color32,
    /// Change colours (the icon's three dots): marks and text.
    pub modified: Color32,
    pub modified_text: Color32,
    pub added: Color32,
    pub added_text: Color32,
    pub removed: Color32,
    pub syntax: Syntax,
}

/// Colours for code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syntax {
    /// Variables and everything without a colour of its own.
    pub plain: Color32,
    pub punct: Color32,
    pub keyword: Color32,
    pub string: Color32,
    pub type_name: Color32,
    pub number: Color32,
    pub comment: Color32,
    pub function: Color32,
    pub constant: Color32,
}

/// A colour's key in theme files, its label, and the colour.
pub type Named<'a> = (&'static str, &'static str, &'a mut Color32);

impl Palette {
    /// The plate behind a selected tool button. It has to show on the frame
    /// and on tool windows, so themes whose menus match either use another.
    pub fn plate(&self) -> Color32 {
        let shows = |c: &Color32| contrast(*c, self.shell) > 1.08 && contrast(*c, self.panel) > 1.08;
        [self.raised, self.hover]
            .into_iter()
            .find(shows)
            .unwrap_or_else(|| self.shell.lerp_to_gamma(self.text, 0.2))
    }

    /// The 16 basic colours of a terminal: black, red, green, yellow, blue, magenta, cyan and white, and
    /// those again but brighter. Text in them still has to be made readable on what is behind it.
    pub fn terminal(&self) -> [Color32; 16] {
        let dark = is_dark(self.panel);
        let on = |r, g, b| readable(Color32::from_rgb(r, g, b), self.panel);
        let (black, white) = if dark { (self.panel, self.text) } else { (self.text, self.panel) };
        let bright = |c: Color32| c.lerp_to_gamma(if dark { Color32::WHITE } else { Color32::BLACK }, 0.2);
        let colors = [
            readable(self.error, self.panel),
            readable(self.ok, self.panel),
            on(0xD9, 0xB4, 0x4A),
            readable(self.link, self.panel),
            on(0xC5, 0x86, 0xC0),
            on(0x4F, 0xB8, 0xC4),
        ];
        let [red, green, yellow, blue, magenta, cyan] = colors;
        let [red2, green2, yellow2, blue2, magenta2, cyan2] = colors.map(bright);
        let (grey, light) = (black.lerp_to_gamma(white, 0.45), black.lerp_to_gamma(white, 0.85));
        let black = black.lerp_to_gamma(white, 0.12);
        [
            black, red, green, yellow, blue, magenta, cyan, light, grey, red2, green2, yellow2, blue2, magenta2, cyan2, white,
        ]
    }

    /// The colours apart from code, in the groups they are edited in.
    pub fn colors_mut(&mut self) -> [(&'static str, Vec<Named<'_>>); 4] {
        [
            (
                "Surfaces",
                vec![
                    ("shell", "Window frame", &mut self.shell),
                    ("panel", "Tool windows", &mut self.panel),
                    ("editor", "Editor", &mut self.editor),
                    ("raised", "Menus", &mut self.raised),
                    ("hover", "Hover", &mut self.hover),
                    ("caret_line", "Current line", &mut self.caret_line),
                    ("line", "Borders", &mut self.line),
                    ("line_soft", "Dividers", &mut self.line_soft),
                ],
            ),
            (
                "Text",
                vec![
                    ("text", "Text", &mut self.text),
                    ("muted", "Labels", &mut self.muted),
                    ("faint", "Small icons", &mut self.faint),
                    ("line_number", "Line numbers", &mut self.line_number),
                    ("link", "Links", &mut self.link),
                ],
            ),
            (
                "Accents",
                vec![
                    ("indicator", "Accent", &mut self.indicator),
                    ("select", "Selection", &mut self.select),
                    ("select_soft", "Soft selection", &mut self.select_soft),
                    ("caret", "Caret", &mut self.caret),
                    ("ok", "Success and run", &mut self.ok),
                    ("warn", "Warning", &mut self.warn),
                    ("error", "Error", &mut self.error),
                ],
            ),
            (
                "Changes",
                vec![
                    ("modified", "Changed lines", &mut self.modified),
                    ("modified_text", "Changed files", &mut self.modified_text),
                    ("added", "New lines", &mut self.added),
                    ("added_text", "New files", &mut self.added_text),
                    ("removed", "Removed", &mut self.removed),
                ],
            ),
        ]
    }
}

impl Syntax {
    pub fn colors_mut(&mut self) -> [Named<'_>; 9] {
        [
            ("code_plain", "Variables", &mut self.plain),
            ("code_punct", "Punctuation", &mut self.punct),
            ("code_keyword", "Keywords", &mut self.keyword),
            ("code_string", "Strings", &mut self.string),
            ("code_type", "Types", &mut self.type_name),
            ("code_number", "Numbers", &mut self.number),
            ("code_comment", "Comments", &mut self.comment),
            ("code_function", "Functions", &mut self.function),
            ("code_constant", "Constants", &mut self.constant),
        ]
    }
}

fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

/// How well two colours stand apart, from 1 to 21. Text needs [`READABLE`].
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub const READABLE: f32 = 4.5;

/// Whether light text reads better than dark text on `background`.
pub fn is_dark(background: Color32) -> bool {
    contrast(Color32::WHITE, background) > contrast(Color32::BLACK, background)
}

/// `color`, mixed with white or black until it is readable on `background`.
pub fn readable(color: Color32, background: Color32) -> Color32 {
    let end = if is_dark(background) { 255.0 } else { 0.0 };
    for step in 0..20u8 {
        let t = f32::from(step) / 20.0;
        let mix = |v: u8| (f32::from(v) * (1.0 - t) + end * t).round() as u8;
        let mixed = Color32::from_rgb(mix(color.r()), mix(color.g()), mix(color.b()));
        if contrast(mixed, background) >= READABLE {
            return mixed;
        }
    }
    Color32::from_gray(end as u8)
}

/// Build the egui style for a palette and corner rounding.
pub fn style(p: &Palette, corners: Corners) -> egui::Style {
    let dark = is_dark(p.editor);
    let r = corners.radii();
    let mut style = egui::Style::default();
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };

    v.override_text_color = Some(p.text);
    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.extreme_bg_color = p.editor;
    v.faint_bg_color = p.hover;
    v.code_bg_color = p.hover;
    v.hyperlink_color = p.link;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.select;
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.window_corner_radius = CornerRadius::same(r.popup);
    v.menu_corner_radius = CornerRadius::same(r.popup);
    let shadow_color = if dark {
        Color32::from_black_alpha(110)
    } else {
        Color32::from_rgba_unmultiplied(14, 51, 40, 40)
    };
    let shadow = Shadow {
        offset: [0, 10],
        blur: 26,
        spread: 0,
        color: shadow_color,
    };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.slider_trailing_fill = true;
    // Always there when something scrolls, over the content.
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 10.0,
        floating_width: 8.0,
        bar_outer_margin: 2.0,
        handle_min_length: 32.0,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.4,
        dormant_handle_opacity: 0.4,
        active_handle_opacity: 0.5,
        interact_handle_opacity: 0.75,
        // It takes text that was only just typed for scrolling past the end, and springs back.
        kinetic: egui::style::KineticScrollStyle {
            rubber_band: false,
            ..Default::default()
        },
        ..egui::style::ScrollStyle::floating()
    };
    v.text_cursor.stroke = Stroke::new(2.0, p.caret);

    let control = CornerRadius::same(r.control);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line_soft);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = control;
    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.muted);
    w.inactive.corner_radius = control;
    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = control;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = p.select;
    w.active.weak_bg_fill = p.select;
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = control;
    w.active.expansion = 0.0;
    w.open.bg_fill = p.hover;
    w.open.weak_bg_fill = p.hover;
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = control;

    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(6.0, 2.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.menu_margin = egui::Margin::same(4);
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text colours must stay readable (4.5:1) on every plane they are drawn on,
    /// in every theme; this guards palette edits.
    #[test]
    fn text_is_readable_on_every_plane_in_every_theme() {
        for (theme, p) in THEMES {
            let planes = [
                ("shell", p.shell),
                ("panel", p.panel),
                ("editor", p.editor),
                ("raised", p.raised),
                ("select", p.select),
            ];
            for (plane, bg) in planes {
                // Muted labels switch to `text` on selected rows (DESIGN.md), so only `text` must clear the selection tint.
                let roles: &[(&str, Color32)] = if plane == "select" {
                    &[("text", p.text)]
                } else {
                    &[("text", p.text), ("muted", p.muted)]
                };
                for &(role, fg) in roles {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= READABLE, "{} {role} on {plane}: {ratio:.2}", theme);
                }
            }
            let s = p.syntax;
            for (role, fg) in [
                ("plain", s.plain),
                ("punctuation", s.punct),
                ("keyword", s.keyword),
                ("string", s.string),
                ("type", s.type_name),
                ("number", s.number),
                ("comment", s.comment),
                ("function", s.function),
                ("constant", s.constant),
                ("line number", p.line_number),
                ("modified", p.modified_text),
                ("added", p.added_text),
            ] {
                let ratio = contrast(fg, p.editor);
                assert!(ratio >= READABLE, "{} {role} on editor: {ratio:.2}", theme);
            }
        }
    }

    #[test]
    fn every_text_colour_set_is_readable_on_every_theme() {
        for (theme, p) in THEMES {
            for set in &TEXT_COLORS {
                for (key, _, color) in set.on(p.editor).colors_mut() {
                    let ratio = contrast(*color, p.editor);
                    assert!(ratio >= READABLE, "{} {key} on {theme}: {ratio:.2}", set.name);
                }
            }
        }
    }

    /// The three planes must stay visibly distinct, or the layout reads as one surface.
    #[test]
    fn selected_tool_buttons_show_in_every_theme() {
        for (theme, p) in THEMES {
            for under in [p.shell, p.panel] {
                assert!(contrast(p.plate(), under) > 1.08, "{theme} plate is hidden");
            }
        }
    }

    #[test]
    fn the_three_planes_are_distinct_in_every_theme() {
        for (theme, p) in THEMES {
            // Or have a line around them, on the all-black themes.
            if contrast(p.line_soft, p.shell) > 1.35 && p.shell == p.panel && p.panel == p.editor {
                continue;
            }
            for (a, b) in [(p.shell, p.panel), (p.panel, p.editor)] {
                assert!(contrast(a, b) > 1.04, "{} planes too close", theme);
            }
        }
    }

    #[test]
    fn rounder_corner_styles_never_shrink_a_radius() {
        for n in 0..Corners::MAX_PANEL {
            let [a, b] = [n, n + 1].map(|n| Corners { panel: n, control: n }.radii());
            assert!(a.small <= b.small && a.control <= b.control && a.popup <= b.popup && a.panel <= b.panel && a.gap <= b.gap);
        }
    }
}
