//! CodeCraft's design tokens (see DESIGN.md): three themes on one token set, three
//! corner styles, and how they map onto egui's [`egui::Style`].

use egui::{Color32, CornerRadius, Shadow, Stroke};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Neutral charcoal; brand green only on accents. The default.
    #[default]
    Dark,
    /// Pale mint planes.
    Light,
    /// The app icon's green window.
    Forest,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::Forest];

    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::Forest => "Forest",
        }
    }

    pub fn is_dark(self) -> bool {
        !matches!(self, Theme::Light)
    }

    pub fn palette(self) -> Palette {
        match self {
            Theme::Dark => DARK,
            Theme::Light => LIGHT,
            Theme::Forest => FOREST,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corners {
    /// Sharp corners; panels joined edge to edge.
    Square,
    /// Floating panels with soft corners. The default.
    #[default]
    Standard,
    /// Large radii and pill-shaped selections.
    Rounded,
}

impl Corners {
    pub const ALL: [Corners; 3] = [Corners::Square, Corners::Standard, Corners::Rounded];

    pub fn name(self) -> &'static str {
        match self {
            Corners::Square => "Square",
            Corners::Standard => "Standard",
            Corners::Rounded => "Rounded",
        }
    }

    pub fn radii(self) -> Radii {
        match self {
            Corners::Square => Radii {
                small: 0,
                control: 0,
                popup: 0,
                panel: 0,
                gap: 0,
            },
            Corners::Standard => Radii {
                small: 4,
                control: 6,
                popup: 8,
                panel: 8,
                gap: 5,
            },
            Corners::Rounded => Radii {
                small: 8,
                control: 12,
                popup: 16,
                panel: 16,
                gap: 8,
            },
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
    /// Space around each tool window; 0 joins panels edge to edge.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syntax {
    pub keyword: Color32,
    pub string: Color32,
    pub type_name: Color32,
    pub number: Color32,
    pub comment: Color32,
    pub function: Color32,
    pub constant: Color32,
}

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const DARK: Palette = Palette {
    shell: c(0x2A2C30),
    panel: c(0x222327),
    editor: c(0x1C1D20),
    raised: c(0x2B2D31),
    hover: c(0x33353A),
    line: c(0x3A3C41),
    line_soft: c(0x303236),
    text: c(0xDFE1E5),
    muted: c(0xA3A7AF),
    faint: c(0x9A9EA6),
    select: c(0x1E5A45),
    select_soft: c(0x1F4337),
    caret_line: c(0x232528),
    indicator: c(0x5BE0B0),
    line_number: c(0x82868E),
    caret: c(0xFFD54A),
    link: c(0x7FDDBA),
    ok: c(0x5BD6A2),
    warn: c(0xE8BE4E),
    error: c(0xF28B82),
    modified: c(0xE2B33C),
    modified_text: c(0xE8BE4E),
    added: c(0x4FCB97),
    added_text: c(0x5BD6A2),
    removed: c(0x8E939B),
    syntax: Syntax {
        keyword: c(0x6FD3AA),
        string: c(0xE2C27A),
        type_name: c(0x7DC4E4),
        number: c(0xE59A73),
        comment: c(0x878C95),
        function: c(0xF0F1F3),
        constant: c(0xC4A7F0),
    },
};

pub const LIGHT: Palette = Palette {
    shell: c(0xDCEDE5),
    panel: c(0xEAF5F0),
    editor: c(0xFAFDFB),
    raised: c(0xFFFFFF),
    hover: c(0xD4E9DF),
    line: c(0xBCD8CC),
    line_soft: c(0xCFE3DA),
    text: c(0x0E3328),
    muted: c(0x3F6457),
    faint: c(0x4F7366),
    select: c(0xBDE7D6),
    select_soft: c(0xD0EEE2),
    caret_line: c(0xEEF7F2),
    indicator: c(0x0E8C60),
    line_number: c(0x557A6D),
    caret: c(0xA06A00),
    link: c(0x0B7350),
    ok: c(0x0B7A54),
    warn: c(0x8A5A00),
    error: c(0xC2362B),
    modified: c(0xC08A00),
    modified_text: c(0x8F5E00),
    added: c(0x16A472),
    added_text: c(0x0B7350),
    removed: c(0x8C9A95),
    syntax: Syntax {
        keyword: c(0x0A6E4C),
        string: c(0x8A5A00),
        type_name: c(0x1D6A94),
        number: c(0xA64B17),
        comment: c(0x52766A),
        function: c(0x0E3328),
        constant: c(0x6A48B0),
    },
};

pub const FOREST: Palette = Palette {
    shell: c(0x03130D),
    panel: c(0x082A20),
    editor: c(0x0F3D30),
    raised: c(0x14493A),
    hover: c(0x17513F),
    line: c(0x1E5C48),
    line_soft: c(0x174D3C),
    text: c(0xE8F3EE),
    muted: c(0x9CC2B3),
    faint: c(0x94BCAC),
    select: c(0x1F6B52),
    select_soft: c(0x185A45),
    caret_line: c(0x123F33),
    indicator: c(0xA8EAD3),
    line_number: c(0x86B09F),
    caret: c(0xFFD54A),
    link: c(0xA8EAD3),
    ok: c(0x5BE0B0),
    warn: c(0xFFD54A),
    error: c(0xFF9384),
    modified: c(0xFFD54A),
    modified_text: c(0xFFD54A),
    added: c(0x5BE0B0),
    added_text: c(0x5BE0B0),
    removed: c(0xE3E9E7),
    syntax: Syntax {
        keyword: c(0x7FDDBA),
        string: c(0xF2D16B),
        type_name: c(0x9AD9EE),
        number: c(0xF5B48A),
        comment: c(0x86AE9E),
        function: c(0xFFFFFF),
        constant: c(0xD9C7FF),
    },
};

/// Build the egui style for a theme and corner style.
pub fn style(theme: Theme, corners: Corners) -> egui::Style {
    let p = theme.palette();
    let r = corners.radii();
    let mut style = egui::Style::default();
    let mut v = if theme.is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() };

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
    let shadow_color = if theme.is_dark() {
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

    fn luminance(c: Color32) -> f64 {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Text colours must stay readable (4.5:1) on every plane they are drawn on,
    /// in every theme; this guards palette edits.
    #[test]
    fn text_is_readable_on_every_plane_in_every_theme() {
        for theme in Theme::ALL {
            let p = theme.palette();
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
                    assert!(ratio >= 4.5, "{} {role} on {plane}: {ratio:.2}", theme.name());
                }
            }
            let s = p.syntax;
            for (role, fg) in [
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
                assert!(ratio >= 4.5, "{} {role} on editor: {ratio:.2}", theme.name());
            }
        }
    }

    /// The three planes must stay visibly distinct, or the layout reads as one surface.
    #[test]
    fn the_three_planes_are_distinct_in_every_theme() {
        for theme in Theme::ALL {
            let p = theme.palette();
            for (a, b) in [(p.shell, p.panel), (p.panel, p.editor)] {
                assert!(contrast(a, b) > 1.04, "{} planes too close", theme.name());
            }
        }
    }

    #[test]
    fn rounder_corner_styles_never_shrink_a_radius() {
        let [square, standard, rounded] = Corners::ALL.map(Corners::radii);
        for (a, b) in [(square, standard), (standard, rounded)] {
            assert!(a.small <= b.small && a.control <= b.control && a.popup <= b.popup && a.panel <= b.panel && a.gap <= b.gap);
        }
    }
}
