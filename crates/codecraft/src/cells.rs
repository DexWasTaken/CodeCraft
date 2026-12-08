//! Draws what a terminal shows: text on a grid, in colours from the theme.

use codecraft_terminal::{Color, Run, Screen, Shape, Style};
use codecraft_theme::{Palette, READABLE, contrast, readable};
use egui::{Color32, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::fonts;

/// The font of the editor, but without signs that are drawn as one: in a terminal every sign counts.
pub const FAMILY: &str = "terminal";

pub fn font() -> FontId {
    FontId::new(fonts::size() - 0.5, egui::FontFamily::Name(FAMILY.into()))
}

/// The size of one character.
pub fn cell(painter: &Painter) -> Vec2 {
    vec2(painter.fonts_mut(|f| f.glyph_width(&font(), '0')), fonts::scaled(18.0))
}

/// Draw `screen` from `min` on. `cursor` says whether to draw it, and whether it is filled.
pub fn draw(painter: &Painter, p: &Palette, min: Pos2, screen: &Screen, cursor: Option<bool>) {
    let cell = cell(painter);
    let colors = p.terminal();
    for run in &screen.runs {
        draw_run(painter, p, &colors, place(min, cell, run.row, run.column, run.width), run, None);
    }
    let (Some((row, column, width, shape)), Some(filled)) = (screen.cursor, cursor) else {
        return;
    };
    let at = place(min, cell, row, column, width);
    match shape {
        Shape::Block if !filled => {
            painter.rect_stroke(at, 0.0, Stroke::new(1.0, p.caret), StrokeKind::Inside);
        }
        Shape::Bar => {
            painter.rect_filled(at.with_max_x(at.left() + 2.0), 0.0, p.caret);
        }
        Shape::Line => {
            painter.rect_filled(at.with_min_y(at.bottom() - 2.0), 0.0, p.caret);
        }
        Shape::Block => {
            painter.rect_filled(at, 0.0, p.caret);
            // The character again, as it is hidden now.
            let under = |r: &&Run| r.row == row && (r.column..r.column + r.width).contains(&column);
            if let Some(run) = screen.runs.iter().find(under) {
                let text = if run.text.is_ascii() {
                    run.text.get(column - run.column..=column - run.column).unwrap_or_default().to_owned()
                } else {
                    run.text.clone()
                };
                draw_run(painter, p, &colors, at, &Run { text, ..run.clone() }, Some(p.caret));
            }
        }
    }
}

fn place(min: Pos2, cell: Vec2, row: usize, column: usize, width: usize) -> Rect {
    Rect::from_min_size(min + cell * vec2(column as f32, row as f32), vec2(cell.x * width as f32, cell.y))
}

/// `on` is the cursor's colour when that is behind the text.
fn draw_run(painter: &Painter, p: &Palette, colors: &[Color32; 16], at: Rect, run: &Run, on: Option<Color32>) {
    let style = run.style;
    let (color, back) = look(p, colors, &style, on);
    if back != p.panel && on.is_none() {
        // Up to whole pixels, so there are no seams between two of them.
        let scale = painter.pixels_per_point();
        let snap = |x: f32| (x * scale).round() / scale;
        painter.rect_filled(Rect::from_x_y_ranges(snap(at.left())..=snap(at.right()), at.y_range()), 0.0, back);
    }
    let text = run.text.trim_end();
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && sign(painter, at, c, color)
    {
        return;
    }
    let stroke = Stroke::new(1.0, color);
    if style.underline {
        painter.hline(at.x_range(), at.bottom() - 2.5, stroke);
    }
    if style.strike {
        painter.hline(at.x_range(), at.center().y, stroke);
    }
    if text.is_empty() {
        return;
    }
    let layout = |size: f32| {
        let format = egui::TextFormat {
            italics: style.italic,
            ..egui::TextFormat::simple(FontId { size, ..font() }, color)
        };
        painter.layout_job(egui::text::LayoutJob::single_section(text.to_owned(), format))
    };
    let mut galley = layout(font().size);
    // From another font, and too wide for its place.
    if !text.is_ascii() && galley.size().x > at.width() + 0.5 {
        galley = layout(font().size * at.width() / galley.size().x);
    }
    let from = pos2(at.left(), at.center().y - galley.size().y / 2.0);
    if style.bold {
        // There is no bold font for code.
        painter.galley(from + vec2(0.5, 0.0), galley.clone(), color);
    }
    painter.galley(from, galley, color);
}

/// The colours of the text and behind it. Programs pick colours for a dark window, so text that would be
/// hard to read is made lighter or darker.
fn look(p: &Palette, colors: &[Color32; 16], style: &Style, on: Option<Color32>) -> (Color32, Color32) {
    let back = match on {
        Some(on) => on,
        None if style.selected => p.select,
        None => color(p, colors, style.back),
    };
    let text = color(p, colors, style.text);
    let text = if contrast(text, back) < READABLE { readable(text, back) } else { text };
    (if style.dim { text.lerp_to_gamma(back, 0.3) } else { text }, back)
}

fn color(p: &Palette, colors: &[Color32; 16], color: Color) -> Color32 {
    match color {
        Color::Text => p.text,
        Color::Back => p.panel,
        Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        Color::Index(i @ 0..16) => colors[usize::from(i)],
        // Six steps of red, green and blue, then greys.
        Color::Index(i @ 16..232) => {
            let step = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            let i = i - 16;
            Color32::from_rgb(step(i / 36), step(i / 6 % 6), step(i % 6))
        }
        Color::Index(i) => Color32::from_gray(8 + 10 * (i - 232)),
    }
}

/// Draw the signs that boxes and bars are made of. Those in a font are only as high as its letters, which
/// leaves gaps between the rows. Returns false for any other character.
fn sign(painter: &Painter, at: Rect, c: char, color: Color32) -> bool {
    let part = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(at.lerp_inside(vec2(x0, y0)), at.lerp_inside(vec2(x1, y1)));
    let fill = |r: Rect, color| {
        painter.rect_filled(r, 0.0, color);
    };
    if let Some((up, down, left, right, wide)) = arms(c) {
        let scale = painter.pixels_per_point();
        let half = (if wide { 2.0 } else { 1.0 } * scale).round() / scale / 2.0;
        // On whole pixels, or lines are blurred.
        let on = |v: f32| ((v - half) * scale).round() / scale + half;
        let (x, y) = (on(at.center().x), on(at.center().y));
        if up || down {
            let (top, bottom) = (if up { at.top() } else { y - half }, if down { at.bottom() } else { y + half });
            fill(Rect::from_x_y_ranges(x - half..=x + half, top..=bottom), color);
        }
        if left || right {
            let (from, to) = (if left { at.left() } else { x - half }, if right { at.right() } else { x + half });
            fill(Rect::from_x_y_ranges(from..=to, y - half..=y + half), color);
        }
        return true;
    }
    match c {
        '▀' => fill(part(0.0, 0.0, 1.0, 0.5), color),
        // Blocks from the bottom up, and from the right to the left side.
        '▁'..='█' => fill(part(0.0, 1.0 - (c as u32 - 0x2580) as f32 / 8.0, 1.0, 1.0), color),
        '▉'..='▏' => fill(part(0.0, 0.0, (0x2590 - c as u32) as f32 / 8.0, 1.0), color),
        '▐' => fill(part(0.5, 0.0, 1.0, 1.0), color),
        '░'..='▓' => fill(at, color.gamma_multiply((c as u32 - 0x2590) as f32 / 4.0)),
        '▔' => fill(part(0.0, 0.0, 1.0, 0.125), color),
        '▕' => fill(part(0.875, 0.0, 1.0, 1.0), color),
        '▖'..='▟' => {
            // Which quarters are filled: top left, top right, bottom left, bottom right.
            const QUARTERS: [u8; 10] = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111];
            let set = QUARTERS[(c as usize - 0x2596).min(9)];
            for (bit, x, y) in [(8, 0.0, 0.0), (4, 0.5, 0.0), (2, 0.0, 0.5), (1, 0.5, 0.5)] {
                if set & bit != 0 {
                    fill(part(x, y, x + 0.5, y + 0.5), color);
                }
            }
        }
        _ => return false,
    }
    true
}

/// Where the lines of a box sign go from its middle (up, down, left, right), and whether they are wide.
fn arms(c: char) -> Option<(bool, bool, bool, bool, bool)> {
    const THIN: &str = "│─┌┐└┘├┤┬┴┼╵╷╴╶";
    const WIDE: &str = "┃━┏┓┗┛┣┫┳┻╋╹╻╸╺";
    const ROUND: &str = "││╭╮╰╯";
    // Up, down, left and right for each of those.
    const ARMS: [u8; 15] = [
        0b1100, 0b0011, 0b0101, 0b0110, 0b1001, 0b1010, 0b1101, 0b1110, 0b0111, 0b1011, 0b1111, 0b1000, 0b0100, 0b0010, 0b0001,
    ];
    let find = |set: &str| set.chars().position(|s| s == c);
    let (at, wide) = match find(THIN).or_else(|| find(ROUND)) {
        Some(at) => (at, false),
        None => (find(WIDE)?, true),
    };
    let arms = ARMS.get(at)?;
    Some((arms & 8 != 0, arms & 4 != 0, arms & 2 != 0, arms & 1 != 0, wide))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_signs_have_their_lines() {
        assert_eq!(arms('│'), Some((true, true, false, false, false)));
        assert_eq!(arms('╭'), Some((false, true, false, true, false)));
        assert_eq!(arms('┗'), Some((true, false, false, true, true)));
        assert_eq!(arms('┤'), Some((true, true, true, false, false)));
        assert_eq!(arms('a'), None);
    }

    #[test]
    fn text_is_readable_whatever_colour_a_program_picks() {
        for (theme, p) in codecraft_theme::THEMES {
            let colors = p.terminal();
            for i in 0..=255 {
                let style = Style {
                    text: Color::Index(i),
                    back: Color::Back,
                    bold: false,
                    dim: false,
                    italic: false,
                    underline: false,
                    strike: false,
                    selected: i % 2 == 0,
                };
                let (text, back) = look(&p, &colors, &style, None);
                assert!(contrast(text, back) >= READABLE, "{i} on {theme}");
            }
        }
    }
}
