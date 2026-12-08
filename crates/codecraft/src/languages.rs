//! The Languages page: which error checking is installed, with buttons to add and remove it.

use codecraft_theme::Palette;
use egui::{Frame, Margin, RichText, Stroke, Ui, vec2};

use crate::appearance::{button, plain_button, section};
use crate::icons;
use crate::servers::{Answer, Servers, Status};
use crate::setup::Kind;

/// Draw the page. Returns what was picked, and for which language. `debugger` says whether that is installed,
/// and becomes false when it has to go.
pub fn show(ui: &mut Ui, p: &Palette, servers: &Servers, folder: &str, radius: u8, debugger: &mut bool) -> Option<(Kind, Answer)> {
    let mut picked = None;
    egui::ScrollArea::vertical().id_salt("languages").auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(820.0));
            ui.label(RichText::new("Languages").font(icons::semibold(20.0)).color(p.text));
            section(
                ui,
                p,
                "Error checking",
                "Shows errors and warnings as you type. Colours, outlines and definitions are built in and need nothing.",
            );
            if !folder.is_empty() && !servers.is_trusted() {
                card(ui, p, radius, |ui| {
                    ui.horizontal(|ui| {
                        let text = format!("“{folder}” isn't trusted yet, so its code isn't checked. Checking can run parts of it, such as build scripts.");
                        if side(ui, |ui| button(ui, p, "Trust this folder").clicked(), &text, p) {
                            picked = Some((Kind::TypeScript, Answer::Trust));
                        }
                    });
                });
            }
            for (kind, status) in servers.status() {
                card(ui, p, radius, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(kind.name()).font(icons::semibold(14.0)).color(p.text));
                        let (text, color) = words(&status, p);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(answer) = action(ui, p, kind, &status) {
                                picked = Some((kind, answer));
                            }
                            if matches!(status, Status::Looking | Status::Installing | Status::Removing) {
                                ui.add(egui::Spinner::new().size(14.0).color(p.muted));
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(text).color(color));
                        });
                    });
                    ui.add(egui::Label::new(RichText::new(kind.finds()).color(p.muted)).wrap());
                    match &status {
                        Status::Missing | Status::Installing => {
                            ui.add(egui::Label::new(RichText::new(format!("Installs {}.", kind.about())).color(p.muted)).wrap());
                        }
                        Status::Tool(tool, _) => {
                            let text = format!("It needs {tool}, which wasn't found. Restart CodeCraft after installing it.");
                            ui.add(egui::Label::new(RichText::new(text).color(p.warn)).wrap());
                        }
                        Status::Failed(why, _) => {
                            ui.add(egui::Label::new(RichText::new(format!("It {why}")).color(p.warn)).wrap());
                        }
                        Status::Looking | Status::Removing | Status::Installed { .. } => {}
                    }
                });
            }
            section(
                ui,
                p,
                "Debugging",
                "Pauses Python programs at breakpoints. CodeCraft asks before it installs anything for that.",
            );
            card(ui, p, radius, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Python").font(icons::semibold(14.0)).color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let status = if *debugger { "Installed" } else { "Not installed" };
                        if *debugger && button(ui, p, "Remove").clicked() {
                            *debugger = false;
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new(status).color(p.muted));
                    });
                });
                let about = "debugpy, from PyPI. Press Debug in a Python file to install it.";
                ui.add(egui::Label::new(RichText::new(about).color(p.muted)).wrap());
            });
        });
    });
    picked
}

fn card(ui: &mut Ui, p: &Palette, radius: u8, add: impl FnOnce(&mut Ui)) {
    let frame = Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line_soft)).corner_radius(radius);
    frame.inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui);
    });
    ui.add_space(8.0);
}

/// A text with a button on its right.
fn side(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> bool, text: &str, p: &Palette) -> bool {
    let width = (ui.available_width() - 150.0).max(120.0);
    ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(RichText::new(text).color(p.text)).wrap());
    });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add).inner
}

fn words(status: &Status, p: &Palette) -> (&'static str, egui::Color32) {
    match status {
        Status::Looking => ("Looking…", p.muted),
        Status::Missing => ("Not installed", p.muted),
        Status::Tool(..) => ("Can't be installed yet", p.muted),
        Status::Installing => ("Installing…", p.muted),
        Status::Removing => ("Removing…", p.muted),
        Status::Installed { running: true, .. } => ("Installed, running", p.text),
        Status::Installed { own: true, .. } => ("Installed", p.text),
        Status::Installed { .. } => ("Found on this computer", p.text),
        Status::Failed(..) => ("Not working", p.warn),
    }
}

fn action(ui: &mut Ui, p: &Palette, kind: Kind, status: &Status) -> Option<Answer> {
    match status {
        Status::Missing => {
            let install = plain_button(p, "Install").fill(p.select);
            ui.add(install).clicked().then_some(Answer::Install(kind))
        }
        Status::Installed { own: true, .. } => button(ui, p, "Remove").clicked().then_some(Answer::Remove(kind)),
        Status::Failed(_, again) => button(ui, p, "Try again").clicked().then_some(*again),
        Status::Tool(tool, url) => {
            if button(ui, p, &format!("Get {tool}")).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(*url));
            }
            None
        }
        Status::Looking | Status::Installing | Status::Removing | Status::Installed { .. } => None,
    }
}
