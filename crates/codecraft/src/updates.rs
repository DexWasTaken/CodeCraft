//! The updater in the window: a check once a day, the "Update CodeCraft" button, its dialog with the release
//! notes, the Updates page, and a note after an update.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use codecraft_theme::Palette;
use egui::{Frame, Margin, RichText, Stroke, Ui, vec2};

use crate::appearance::{button, plain_button, section};
use crate::icons::{self, ChipStyle, Icon, Part, Tone};
use crate::look::Look;
use crate::options::option;
use crate::update::{self, Release, Saved, Version};

/// After a check failed, how long to wait before the next one.
const RETRY: Duration = Duration::from_secs(60 * 60);
/// How long "Updated to …" shows.
const UPDATED_TIME: Duration = Duration::from_secs(12);

type Answer = Result<serde_json::Value, String>;

pub struct Updates {
    /// The settings folder. Without one nothing is kept or downloaded.
    dir: Option<PathBuf>,
    saved: Saved,
    /// A release newer than this CodeCraft.
    newer: Option<Release>,
    /// This copy came from the setup file.
    installed: bool,
    /// A developer stand-in for GitHub is in use.
    stand_in: bool,
    /// Developer captures and long scripts don't ask GitHub by themselves.
    automatic: bool,
    /// The answer on its way, and whether the user asked for it.
    checking: Option<(mpsc::Receiver<Answer>, bool)>,
    /// When the last check failed.
    failed: Option<Instant>,
    downloading: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    /// The installer, downloaded and checked.
    ready: Option<PathBuf>,
    error: Option<String>,
    /// The dialog with the release notes.
    pub open: bool,
    /// Start the installer when the window closes, and CodeCraft again after it.
    pub restart: bool,
    /// Since when "Updated to …" shows.
    updated: Option<Instant>,
}

impl Updates {
    /// What is known from last time, and whether this is the first start of a new version.
    pub fn load(dir: Option<&Path>, look: &Look) -> Updates {
        let saved = dir.map(Saved::load).unwrap_or_default();
        let stand_in = std::env::var_os(update::FEED).is_some();
        let developer = ["CODECRAFT_CAPTURE", "CODECRAFT_ASIDE"].iter().any(|v| std::env::var_os(v).is_some());
        let mut updates = Updates {
            dir: dir.map(Path::to_path_buf),
            newer: None,
            installed: update::installed(),
            stand_in,
            automatic: stand_in || !developer,
            checking: None,
            failed: None,
            downloading: None,
            ready: None,
            error: None,
            open: false,
            restart: false,
            updated: None,
            saved,
        };
        if look.check_updates {
            updates.newer = updates.saved.answer.as_ref().and_then(|a| update::read(a).ok()).filter(newer);
        }
        updates.note_version();
        updates
    }

    /// Remember the newest version that ran, and after an update say so once and drop the old installer.
    fn note_version(&mut self) {
        let current = Version::current();
        match &self.saved.ran {
            Some(ran) if *ran >= current => return,
            Some(_) => {
                self.updated = Some(Instant::now());
                if let Some(dir) = &self.dir {
                    let _ = std::fs::remove_dir_all(dir.join(update::FOLDER));
                }
            }
            None => {}
        }
        self.saved.ran = Some(current);
        self.keep();
    }

    fn keep(&self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::create_dir_all(dir).and_then(|()| self.saved.save(dir));
        }
    }

    /// There is a newer version, and this copy can install it.
    pub fn offered(&self) -> bool {
        self.newer.is_some() && (self.installed || self.stand_in)
    }

    /// Ask GitHub for the newest release, in the background.
    pub fn check(&mut self, by_hand: bool, ctx: &egui::Context) {
        if let Some((_, asked)) = &mut self.checking {
            *asked |= by_hand;
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        codecraft_text::background::run(move || {
            let _ = tx.send(update::latest());
            ctx.request_repaint();
        });
        self.checking = Some((rx, by_hand));
    }

    /// Every frame: take in what the background found, and check or download when it is time. Returns
    /// something to tell the user.
    pub fn tick(&mut self, look: &Look, ctx: &egui::Context) -> Option<String> {
        let mut say = None;
        if let Some((rx, by_hand)) = &self.checking {
            let by_hand = *by_hand;
            match rx.try_recv() {
                Ok(answer) => {
                    self.checking = None;
                    say = self.answered(answer, by_hand);
                }
                Err(TryRecvError::Disconnected) => {
                    self.checking = None;
                    self.failed = Some(Instant::now());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        self.tick_download(ctx);
        if look.check_updates && self.due() {
            self.check(false, ctx);
        }
        let idle = self.ready.is_none() && self.downloading.is_none() && self.error.is_none();
        if look.install_updates && self.installed && self.newer.is_some() && idle {
            self.download(ctx);
        }
        say
    }

    fn due(&self) -> bool {
        self.automatic && self.checking.is_none() && !self.saved.fresh(update::now()) && self.failed.is_none_or(|at| at.elapsed() > RETRY)
    }

    fn answered(&mut self, answer: Answer, by_hand: bool) -> Option<String> {
        let read = answer.and_then(|a| update::read(&a).map(|release| (release, a)));
        let (release, answer) = match read {
            Ok(found) => found,
            Err(why) => {
                self.failed = Some(Instant::now());
                return by_hand.then(|| format!("Couldn't check for updates: {why}."));
            }
        };
        self.failed = None;
        self.saved.checked = update::now();
        self.saved.answer = Some(answer);
        self.keep();
        if self.newer.as_ref().map(|r| &r.version) != Some(&release.version) {
            // An installer of another version is no use any more.
            self.ready = None;
            self.error = None;
        }
        self.newer = Some(release).filter(newer);
        match (by_hand, &self.newer) {
            (true, Some(_)) => {
                self.open = true;
                None
            }
            (true, None) => Some(format!("CodeCraft {} is the newest version.", Version::current())),
            (false, _) => None,
        }
    }

    /// Download the installer of the newer release, in the background.
    pub fn download(&mut self, ctx: &egui::Context) {
        if self.downloading.is_some() {
            return;
        }
        let Some(release) = &self.newer else { return };
        let Some(dir) = &self.dir else {
            self.error = Some("There is no settings folder to download the update to.".to_owned());
            return;
        };
        self.error = None;
        let installer = release.installer.clone();
        let folder = dir.join(update::FOLDER);
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        codecraft_text::background::run(move || {
            let _ = tx.send(update::download(&installer, &folder));
            ctx.request_repaint();
        });
        self.downloading = Some(rx);
    }

    fn tick_download(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.downloading else { return };
        match rx.try_recv() {
            Ok(Ok(file)) => self.ready = Some(file),
            Ok(Err(why)) => self.error = Some(format!("The update {why}.")),
            Err(TryRecvError::Disconnected) => self.error = Some("The download stopped without saying why.".to_owned()),
            Err(TryRecvError::Empty) => {
                // For the progress bar.
                ctx.request_repaint_after(Duration::from_millis(250));
                return;
            }
        }
        self.downloading = None;
    }

    /// How much of the installer is there, while it downloads.
    fn progress(&self) -> Option<f32> {
        self.downloading.as_ref()?;
        let installer = &self.newer.as_ref()?.installer;
        let part = update::partial(installer, &self.dir.as_ref()?.join(update::FOLDER));
        let size = std::fs::metadata(part).map_or(0, |m| m.len());
        Some((size as f32 / installer.size.max(1) as f32).clamp(0.0, 1.0))
    }

    /// Get ready to install when the window closes, which the caller then does. False, with the reason in
    /// the dialog, when it can't.
    pub fn begin_restart(&mut self) -> bool {
        if !self.installed || self.ready.is_none() {
            self.error = Some("There is no update ready to install.".to_owned());
            return false;
        }
        let why = match update::windows_open() {
            Ok(n) if n <= 1 => {
                self.restart = true;
                self.open = false;
                return true;
            }
            Ok(_) => "Close the other CodeCraft windows first. The update can't replace CodeCraft while they are open.".to_owned(),
            Err(why) => format!("Couldn't see which CodeCraft windows are open: {why}."),
        };
        self.error = Some(why);
        false
    }

    /// As the window closes: start the installer when the user asked for it, or when updates install by
    /// themselves and this is the last window.
    pub fn finish(&self, look: &Look) {
        let (Some(release), Some(file)) = (&self.newer, &self.ready) else { return };
        if !self.installed {
            return;
        }
        let by_itself = look.install_updates && update::windows_open().is_ok_and(|n| n <= 1);
        if self.restart || by_itself {
            // There is no window left to say it in if this fails. The next start offers the update again.
            let _ = update::install(&release.installer, file, self.restart);
        }
    }

    /// The button in the toolbar, at the left of the settings.
    pub fn button(&mut self, ui: &mut Ui, p: &Palette, style: ChipStyle) {
        let Some(release) = &self.newer else { return };
        let tip = match self.progress() {
            Some(share) => format!("Downloading CodeCraft {}: {:.0}%", release.version, share * 100.0),
            None if self.ready.is_some() => format!("CodeCraft {} is ready to install", release.version),
            None => format!("CodeCraft {} is out. You have {}.", release.version, Version::current()),
        };
        let style = ChipStyle {
            fill: Some(p.select_soft),
            stroke: Some(p.select),
            ..style
        };
        let parts = vec![
            Part::Icon(Icon::ArrowDown, 15.0, p.text),
            Part::Text("Update CodeCraft".to_owned(), icons::ui_font(13.0), p.text),
        ];
        if icons::chip(ui, p, &style, "Update CodeCraft", parts).on_hover_text(tip).clicked() {
            self.open = true;
        }
    }

    /// A small link next to the version on the welcome screen. True when it was clicked.
    pub fn link(&self, ui: &mut Ui, p: &Palette) -> bool {
        let Some(release) = self.newer.as_ref().filter(|_| self.offered()) else {
            return false;
        };
        let tip = format!("CodeCraft {} is out", release.version);
        let link = egui::Button::new(RichText::new("Update").color(p.link)).frame(false);
        ui.add(link).on_hover_text(tip).clicked()
    }

    /// The dialog with what is new. Returns true when the user wants to restart and install.
    pub fn dialog(&mut self, ctx: &egui::Context, p: &Palette, radius: u8) -> bool {
        if !self.open {
            return false;
        }
        let Some(release) = self.newer.clone() else {
            self.open = false;
            return false;
        };
        let frame = Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(radius)
            .inner_margin(Margin::same(18));
        let mut restart = false;
        let modal = egui::Modal::new(egui::Id::unique("update-dialog")).frame(frame).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new(format!("CodeCraft {}", release.version))
                    .font(icons::semibold(16.0))
                    .color(p.text),
            );
            ui.label(RichText::new(format!("You have {}.", Version::current())).color(p.muted));
            ui.add_space(10.0);
            Frame::new()
                .fill(p.editor)
                .stroke(Stroke::new(1.0, p.line_soft))
                .corner_radius(radius.min(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("update-notes")
                        .max_height(320.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| notes(ui, p, &release.notes));
                });
            ui.add_space(8.0);
            ui.hyperlink_to("The release on GitHub", &release.page);
            if !self.installed {
                ui.add_space(6.0);
                let words = "This copy wasn't installed, so it doesn't update itself.";
                ui.add(egui::Label::new(RichText::new(words).color(p.muted)).wrap());
            }
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(error).color(p.error)).wrap());
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| restart = self.dialog_buttons(ui, p));
        });
        if modal.should_close() {
            self.open = false;
        }
        restart
    }

    fn dialog_buttons(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        let wide = |label: &str| egui::Button::new(RichText::new(label).color(p.text)).min_size(vec2(84.0, 30.0));
        let mut restart = false;
        if !self.installed {
            if ui.add(wide("Close").fill(p.select)).clicked() {
                self.open = false;
            }
            return false;
        }
        if let Some(share) = self.progress() {
            let text = format!("Downloading {:.0}%", share * 100.0);
            ui.add(egui::ProgressBar::new(share).desired_width(170.0).desired_height(30.0).text(text));
        } else if self.ready.is_some() {
            restart = ui.add(wide("Restart and install").fill(p.select)).clicked();
        } else {
            let label = if self.error.is_some() { "Try again" } else { "Download and install" };
            if ui.add(wide(label).fill(p.select)).clicked() {
                self.download(ui.ctx());
            }
        }
        if ui.add(wide("Later")).clicked() {
            self.open = false;
        }
        restart
    }

    /// The Updates page of the settings.
    pub fn page(&mut self, ui: &mut Ui, look: &mut Look, p: &Palette) {
        egui::ScrollArea::vertical().id_salt("updates-page").auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
                ui.set_width(ui.available_width().min(820.0));
                // Checkboxes need an outline in the all-black themes.
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
                ui.label(RichText::new("Updates").font(icons::semibold(20.0)).color(p.text));
                ui.add_space(4.0);
                ui.label(RichText::new(format!("This is CodeCraft {}.", Version::current())).color(p.muted));
                ui.add_space(14.0);
                self.state(ui, p);
                section(
                    ui,
                    p,
                    "Settings",
                    "A check asks GitHub for the newest release, and sends nothing about you or your projects.",
                );
                option(ui, p, &mut look.check_updates, "Check for updates", "Once a day. Check now always works.");
                option(
                    ui,
                    p,
                    &mut look.install_updates,
                    "Install updates automatically",
                    "A new version downloads in the background, and installs when you close the last CodeCraft window.",
                );
            });
        });
    }

    /// Whether there is something newer, and the button to look.
    fn state(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.installed {
            let words = "This copy wasn't installed, so it doesn't update itself. The setup file on GitHub installs one that does.";
            ui.add(egui::Label::new(RichText::new(words).color(p.warn)).wrap());
            ui.add_space(10.0);
        }
        let now = update::now();
        let line = match &self.newer {
            _ if self.checking.is_some() => "Checking…".to_owned(),
            Some(release) => format!("CodeCraft {} is out.", release.version),
            None if self.saved.checked == 0 => "Not checked yet.".to_owned(),
            None => format!("This is the newest version. Checked {}.", update::ago(now.saturating_sub(self.saved.checked))),
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new(line).color(p.text));
            if self.newer.is_some() && ui.add(plain_button(p, "What's new").fill(p.select)).clicked() {
                self.open = true;
            }
            if self.checking.is_none() && button(ui, p, "Check now").clicked() {
                self.check(true, ui.ctx());
            }
        });
        if let Some(error) = &self.error {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(error).color(p.error)).wrap());
        }
    }

    /// "Updated to 0.4.0" low in the window for a while after an update, with a link to what is new.
    pub fn updated_note(&mut self, ui: &Ui, p: &Palette) {
        let Some(since) = self.updated else { return };
        let left = UPDATED_TIME.saturating_sub(since.elapsed());
        if left.is_zero() {
            self.updated = None;
            return;
        }
        ui.ctx().request_repaint_after(left);
        let version = Version::current();
        let at = ui.ctx().content_rect().center_bottom() - vec2(0.0, 48.0);
        let frame = Frame::popup(ui.style())
            .fill(p.raised)
            .stroke(Stroke::new(1.0, p.indicator))
            .inner_margin(Margin::symmetric(16, 10));
        let mut dismissed = false;
        egui::Area::new(ui.scope_id().with("updated"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(at)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(RichText::new(format!("Updated to {version}.")).color(p.text));
                        ui.hyperlink_to("What's new", format!("{}tag/v{version}", update::RELEASES));
                        dismissed = icons::icon_button(ui, p, 4, 22.0, Icon::X, "Dismiss", Tone::Normal).clicked();
                    });
                });
            });
        if dismissed {
            self.updated = None;
        }
    }
}

fn newer(release: &Release) -> bool {
    release.version > Version::current()
}

/// Release notes, with headings and lists drawn simply.
fn notes(ui: &mut Ui, p: &Palette, text: &str) {
    if text.trim().is_empty() {
        ui.label(RichText::new("This release has no notes.").color(p.muted));
        return;
    }
    for line in text.trim().lines().map(str::trim_end) {
        let item = line.trim_start().strip_prefix("- ").or_else(|| line.trim_start().strip_prefix("* "));
        if line.starts_with('#') {
            ui.add_space(2.0);
            let heading = update::plain(line.trim_start_matches('#').trim());
            ui.label(RichText::new(heading).font(icons::semibold(14.0)).color(p.text));
            ui.add_space(2.0);
        } else if let Some(item) = item {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(p.muted));
                ui.add(egui::Label::new(RichText::new(update::plain(item)).color(p.text)).wrap());
            });
        } else if line.is_empty() {
            ui.add_space(6.0);
        } else {
            ui.add(egui::Label::new(RichText::new(update::plain(line)).color(p.text)).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(version: &str) -> String {
        format!("v{version}")
    }

    #[test]
    fn a_newer_release_found_by_hand_opens_the_dialog() {
        let mut updates = Updates::load(None, &Look::default());
        assert_eq!(updates.answered(Ok(update::sample("v99.0.0")), true), None);
        assert!(updates.open);
        assert_eq!(updates.newer.as_ref().map(|r| r.version.to_string()), Some("99.0.0".to_owned()));
        assert_ne!(updates.saved.checked, 0);
    }

    #[test]
    fn the_same_version_is_not_offered_and_a_check_by_hand_says_so() {
        let mut updates = Updates::load(None, &Look::default());
        let said = updates.answered(Ok(update::sample(&tag(env!("CARGO_PKG_VERSION")))), true);
        assert_eq!(said, Some(format!("CodeCraft {} is the newest version.", env!("CARGO_PKG_VERSION"))));
        assert!(updates.newer.is_none() && !updates.open && !updates.offered());
        // Nor an older one.
        assert_eq!(updates.answered(Ok(update::sample("v0.0.1")), false), None);
        assert!(updates.newer.is_none());
    }

    #[test]
    fn a_failed_check_only_speaks_when_asked_and_waits_before_the_next() {
        let mut updates = Updates::load(None, &Look::default());
        assert_eq!(updates.answered(Err("no network".to_owned()), false), None);
        assert!(updates.failed.is_some() && !updates.due());
        let said = updates.answered(Err("no network".to_owned()), true);
        assert_eq!(said.as_deref(), Some("Couldn't check for updates: no network."));
    }

    #[test]
    fn after_an_update_the_new_version_is_said_once_and_the_old_installer_goes() {
        let dir = std::env::temp_dir().join(format!("codecraft-updates-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(update::FOLDER)).unwrap();
        let before = Saved {
            checked: 0,
            ran: Version::parse("0.0.1"),
            answer: Some(update::sample("v99.0.0")),
        };
        before.save(&dir).unwrap();
        let updates = Updates::load(Some(&dir), &Look::default());
        assert!(updates.updated.is_some());
        assert!(!dir.join(update::FOLDER).exists());
        assert_eq!(Saved::load(&dir).ran, Some(Version::current()));
        // What was found last time is still there, until checks are turned off.
        assert!(updates.newer.is_some());
        let off = Look {
            check_updates: false,
            ..Look::default()
        };
        let again = Updates::load(Some(&dir), &off);
        assert!(again.updated.is_none() && again.newer.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_installs_or_restarts_without_a_checked_installer() {
        let mut updates = Updates::load(None, &Look::default());
        updates.answered(Ok(update::sample("v99.0.0")), false);
        assert!(!updates.begin_restart());
        assert!(!updates.restart);
        assert_eq!(updates.error.as_deref(), Some("There is no update ready to install."));
    }
}
