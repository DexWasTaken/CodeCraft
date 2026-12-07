//! The Editor page: how the editor shows code.

use codecraft_theme::Palette;
use egui::{Frame, Margin, RichText, Stroke, Ui};

use crate::appearance::section;
use crate::icons;
use crate::look::Look;

pub fn show(ui: &mut Ui, look: &mut Look, p: &Palette) {
    egui::ScrollArea::vertical().id_salt("editor-options").auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(820.0));
            // Checkboxes need an outline in the all-black themes.
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
            ui.label(RichText::new("Editor").font(icons::semibold(20.0)).color(p.text));
            section(ui, p, "Code", "What the editor shows around your code.");
            option(
                ui,
                p,
                &mut look.indent_lines,
                "Indent lines",
                "Thin lines that show where blocks start and end.",
            );
        });
    });
}

/// A checkbox with what it does under it.
fn option(ui: &mut Ui, p: &Palette, on: &mut bool, name: &str, about: &str) {
    ui.checkbox(on, name);
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().icon_width + ui.spacing().icon_spacing);
        ui.add(egui::Label::new(RichText::new(about).color(p.muted)).wrap());
    });
    ui.add_space(8.0);
}
