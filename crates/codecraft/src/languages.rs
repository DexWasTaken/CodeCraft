//! The Languages page: which error checking is installed, with buttons to add and remove it.

use codecraft_theme::Palette;
use egui::{Frame, Margin, RichText, Stroke, Ui, vec2};

use crate::appearance::{button, plain_button, section};
use crate::icons;
use crate::packs::Role;
use crate::servers::{Answer, Servers, Status};
use crate::setup::Kind;

/// Draw the page. Returns what was picked, and for which language: several at once for Install all. `debugger` says
/// whether that is installed, and becomes false when it has to go.
pub fn show(ui: &mut Ui, p: &Palette, servers: &Servers, folder: &str, radius: u8, debugger: &mut bool) -> Vec<(Kind, Answer)> {
    let mut picked = Vec::new();
    egui::ScrollArea::vertical().id_salt("languages").auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(820.0));
            let status: Vec<_> = servers.status().collect();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Languages").font(icons::semibold(20.0)).color(p.text));
                ui.add_space(8.0);
                let missing: Vec<Kind> = status.iter().filter(|(_, s)| matches!(s, Status::Missing)).map(|(k, _)| *k).collect();
                if !missing.is_empty() && ui.add(plain_button(p, "Install all").fill(p.select)).clicked() {
                    picked.extend(missing.into_iter().map(|kind| (kind, Answer::Install(kind))));
                }
            });
            section(
                ui,
                p,
                "Error checking",
                "Shows errors and warnings as you type. Colours, outlines and definitions are built in and need nothing. Language packs add rows for their servers, formatters and linters.",
            );
            if !folder.is_empty() && !servers.is_trusted() {
                card(ui, p, radius, |ui| {
                    ui.horizontal(|ui| {
                        let text = format!("“{folder}” isn't trusted yet, so its code isn't checked. Checking can run parts of it, such as build scripts.");
                        if side(ui, |ui| button(ui, p, "Trust this folder").clicked(), &text, p) {
                            picked.push((Kind::TypeScript, Answer::Trust));
                        }
                    });
                });
            }
            for rows in groups(status) {
                group_card(ui, p, radius, &rows, &mut picked);
            }
            let grammars = codecraft_syntax::grammar_problems();
            let snippets = crate::snippets::broken();
            if !crate::packs::broken().is_empty() || !grammars.is_empty() || !snippets.is_empty() {
                section(
                    ui,
                    p,
                    "Packs and snippets with problems",
                    "Language packs that were skipped, grammars that can't be used, and files of snippets with mistakes.",
                );
                let skipped = crate::packs::broken().iter().chain(&snippets).map(|pack| (pack.folder.as_str(), pack.why.as_str()));
                for (name, why) in skipped.chain(grammars.iter().map(|(name, why)| (*name, why.as_str()))) {
                    card(ui, p, radius, |ui| {
                        ui.label(RichText::new(name).font(icons::semibold(14.0)).color(p.text));
                        ui.add(egui::Label::new(RichText::new(why).color(p.warn)).wrap());
                    });
                }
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

fn state_text(status: &Status) -> &'static str {
    match status {
        Status::Looking => "Looking…",
        Status::Missing => "Not installed",
        Status::Tool(..) => "Can't be installed yet",
        Status::Installing => "Installing…",
        Status::Removing => "Removing…",
        Status::Installed { running: true, .. } => "Installed, running",
        Status::Installed { own: true, .. } => "Installed",
        Status::Installed { .. } => "Found on this computer",
        Status::Failed(..) => "Not working",
    }
}

/// Good news is in the text colour, trouble in the warning colour.
fn tone(text: &str, p: &Palette) -> egui::Color32 {
    match text {
        "Not working" => p.warn,
        "Installed" | "Installed, running" | "Found on this computer" => p.text,
        _ => p.muted,
    }
}

fn words(status: &Status, p: &Palette) -> (&'static str, egui::Color32) {
    let text = state_text(status);
    (text, tone(text, p))
}

/// Rows that belong together: the server, formatter and linter of one language, the server first.
fn groups(status: Vec<(Kind, Status)>) -> Vec<Vec<(Kind, Status)>> {
    let mut all: Vec<Vec<(Kind, Status)>> = Vec::new();
    for row in status {
        let lang = row.0.group();
        match all.iter_mut().find(|g| lang.is_some() && g[0].0.group() == lang) {
            Some(group) => group.push(row),
            None => all.push(vec![row]),
        }
    }
    let order = |kind: &Kind| match kind.role() {
        None | Some(Role::Server) => 0,
        Some(Role::Formatter) => 1,
        Some(Role::Linter) => 2,
    };
    all.iter_mut().for_each(|g| g.sort_by_key(|(kind, _)| order(kind)));
    all
}

/// What a group is called: its server, or the language of its first program.
fn title(rows: &[(Kind, Status)]) -> &'static str {
    let first = rows.iter().find(|(kind, _)| kind.is_server()).or(rows.first());
    first.map_or("", |(kind, _)| kind.name().split(" (").next().unwrap_or_default())
}

/// What the one button of a group does.
#[derive(Debug, PartialEq)]
enum Move {
    Pick(Kind, Answer),
    Get(&'static str, &'static str),
}

fn main_move(rows: &[(Kind, Status)]) -> Option<Move> {
    let busy = |s: &Status| matches!(s, Status::Looking | Status::Installing | Status::Removing);
    if rows.iter().any(|(_, s)| busy(s)) {
        return None;
    }
    // Installing a language installs its formatter and linter with it.
    let first = |found: fn(&Status) -> bool| rows.iter().find(|(_, s)| found(s));
    if let Some((kind, _)) = first(|s| matches!(s, Status::Missing)) {
        return Some(Move::Pick(*kind, Answer::Install(*kind)));
    }
    if let Some((kind, Status::Failed(_, again))) = first(|s| matches!(s, Status::Failed(..))) {
        return Some(Move::Pick(*kind, *again));
    }
    if let Some((_, Status::Tool(tool, url))) = first(|s| matches!(s, Status::Tool(..))) {
        return Some(Move::Get(tool, url));
    }
    first(|s| matches!(s, Status::Installed { own: true, .. })).map(|(kind, _)| Move::Pick(*kind, Answer::Remove(*kind)))
}

/// How far a whole group is.
fn summary(rows: &[(Kind, Status)], p: &Palette) -> (&'static str, egui::Color32) {
    let text = summary_text(rows);
    (text, tone(text, p))
}

fn summary_text(rows: &[(Kind, Status)]) -> &'static str {
    if let [(_, only)] = rows {
        return state_text(only);
    }
    let any = |found: fn(&Status) -> bool| rows.iter().any(|(_, s)| found(s));
    let installed = rows.iter().filter(|(_, s)| matches!(s, Status::Installed { .. })).count();
    if any(|s| matches!(s, Status::Installing)) {
        "Installing…"
    } else if any(|s| matches!(s, Status::Removing)) {
        "Removing…"
    } else if any(|s| matches!(s, Status::Looking)) {
        "Looking…"
    } else if any(|s| matches!(s, Status::Failed(..))) {
        "Not working"
    } else if installed == rows.len() && any(|s| matches!(s, Status::Installed { running: true, .. })) {
        "Installed, running"
    } else if installed == rows.len() {
        let own = rows.iter().all(|(_, s)| matches!(s, Status::Installed { own: true, .. }));
        if own { "Installed" } else { "Found on this computer" }
    } else if installed > 0 {
        "Partly installed"
    } else if any(|s| matches!(s, Status::Missing)) {
        "Not installed"
    } else {
        "Can't be installed yet"
    }
}

/// One language: its server, formatter and linter, with one button for all of them.
fn group_card(ui: &mut Ui, p: &Palette, radius: u8, rows: &[(Kind, Status)], picked: &mut Vec<(Kind, Answer)>) {
    card(ui, p, radius, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title(rows)).font(icons::semibold(14.0)).color(p.text));
            let (text, color) = summary(rows, p);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match main_move(rows) {
                    Some(Move::Pick(kind, answer)) => {
                        let clicked = match answer {
                            Answer::Install(_) => ui.add(plain_button(p, "Install").fill(p.select)).clicked(),
                            Answer::Remove(_) => button(ui, p, "Remove").clicked(),
                            _ => button(ui, p, "Try again").clicked(),
                        };
                        if clicked {
                            picked.push((kind, answer));
                        }
                    }
                    Some(Move::Get(tool, url)) if button(ui, p, &format!("Get {tool}")).clicked() => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
                    Some(Move::Get(..)) | None => {}
                }
                if rows.iter().any(|(_, s)| matches!(s, Status::Looking | Status::Installing | Status::Removing)) {
                    ui.add(egui::Spinner::new().size(14.0).color(p.muted));
                }
                ui.add_space(4.0);
                ui.label(RichText::new(text).color(color));
            });
        });
        for (kind, status) in rows {
            tool_lines(ui, p, *kind, status, rows.len() > 1);
        }
        let about: Vec<&str> = rows
            .iter()
            .filter(|(_, s)| matches!(s, Status::Missing | Status::Installing))
            .map(|(k, _)| k.about())
            .collect();
        if !about.is_empty() {
            ui.add(egui::Label::new(RichText::new(format!("Installs {}.", about.join("; "))).color(p.muted)).wrap());
        }
    });
}

/// What one program does, how far it is when it is not alone, and what is wrong with it.
fn tool_lines(ui: &mut Ui, p: &Palette, kind: Kind, status: &Status, shared: bool) {
    ui.horizontal(|ui| {
        if shared {
            let (text, color) = words(status, p);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(text).color(color));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(kind.finds()).color(p.muted)).wrap());
                });
            });
        } else {
            ui.add(egui::Label::new(RichText::new(kind.finds()).color(p.muted)).wrap());
        }
    });
    match status {
        Status::Tool(tool, _) => {
            let text = format!("It needs {tool}, which wasn't found. Restart CodeCraft after installing it.");
            ui.add(egui::Label::new(RichText::new(text).color(p.warn)).wrap());
        }
        Status::Failed(why, _) => {
            ui.add(egui::Label::new(RichText::new(format!("It {why}")).color(p.warn)).wrap());
        }
        _ => {}
    }
}

/// The setup leaves this file next to CodeCraft when "Install error checking for all languages" was ticked.
const SETUP_ASKED: &str = "install-languages";

/// The setup asked for every language to be installed. Says so once: the file goes away.
pub fn asked_by_setup() -> bool {
    let exe = std::env::current_exe().ok();
    exe.as_deref().and_then(std::path::Path::parent).is_some_and(|dir| took(&dir.join(SETUP_ASKED)))
}

fn took(file: &std::path::Path) -> bool {
    file.is_file() && std::fs::remove_file(file).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use codecraft_syntax::Lang;
    use std::path::Path;

    /// The formatter, server and linter of Shell.
    fn shell() -> [Kind; 3] {
        crate::packs::load(None);
        let all = Kind::for_lang(Lang::from_path(Path::new("run.sh")));
        [all[0], all[1], all[2]]
    }

    fn rows(shell: [Kind; 3], status: [Status; 3]) -> Vec<(Kind, Status)> {
        shell.into_iter().zip(status).collect()
    }

    fn own() -> Status {
        Status::Installed { own: true, running: false }
    }

    #[test]
    fn the_programs_of_one_language_are_one_row_with_the_server_first() {
        let [fmt, server, lint] = shell();
        let status = vec![
            (fmt, Status::Missing),
            (server, Status::Missing),
            (lint, Status::Missing),
            (Kind::Python, Status::Missing),
        ];
        let all = groups(status);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].iter().map(|r| r.0).collect::<Vec<_>>(), [server, fmt, lint]);
        assert_eq!((title(&all[0]), title(&all[1])), ("Shell", "Python"));
    }

    #[test]
    fn one_button_installs_all_that_is_missing_and_then_removes_all() {
        let [_, server, _] = shell();
        let missing = rows(shell(), [Status::Missing, Status::Missing, Status::Missing]);
        let mut all = groups(missing);
        assert_eq!(main_move(&all[0]), Some(Move::Pick(server, Answer::Install(server))));
        assert_eq!(summary_text(&all[0]), "Not installed");
        all = groups(rows(shell(), [own(), Status::Missing, own()]));
        assert_eq!(main_move(&all[0]), Some(Move::Pick(server, Answer::Install(server))), "the rest is still to do");
        assert_eq!(summary_text(&all[0]), "Partly installed");
        all = groups(rows(shell(), [own(), own(), own()]));
        assert_eq!(
            (summary_text(&all[0]), main_move(&all[0])),
            ("Installed", Some(Move::Pick(server, Answer::Remove(server))))
        );
        let busy = groups(rows(shell(), [own(), Status::Installing, Status::Missing]));
        assert_eq!((summary_text(&busy[0]), main_move(&busy[0])), ("Installing…", None));
        let failed = groups(rows(shell(), [own(), Status::Failed("stopped".into(), Answer::Install(server)), own()]));
        assert_eq!(
            (summary_text(&failed[0]), main_move(&failed[0])),
            ("Not working", Some(Move::Pick(server, Answer::Install(server))))
        );
        let found = groups(rows(shell(), [Status::Installed { own: false, running: false }, own(), own()]));
        assert_eq!(summary_text(&found[0]), "Found on this computer", "one of them is not from CodeCraft");
    }

    #[test]
    fn a_missing_tool_gets_a_link_and_a_language_alone_is_worded_as_before() {
        let tool = Status::Tool("Node.js", "https://nodejs.org");
        let all = groups(rows(shell(), [own(), tool, own()]));
        assert_eq!(main_move(&all[0]), Some(Move::Get("Node.js", "https://nodejs.org")));
        let alone = groups(vec![(Kind::Python, Status::Installed { own: false, running: true })]);
        assert_eq!(summary_text(&alone[0]), "Installed, running");
        assert_eq!(main_move(&alone[0]), None, "not CodeCraft's own, so nothing to remove");
    }

    #[test]
    fn the_setups_request_is_taken_once() {
        let file = std::env::temp_dir().join(format!("codecraft-install-languages-{}", std::process::id()));
        std::fs::write(&file, "").unwrap();
        assert!(took(&file));
        assert!(!took(&file));
    }
}
