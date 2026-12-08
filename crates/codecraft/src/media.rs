//! Tabs for files that aren't text: pictures to look at, and sound to play.

use std::io::Cursor;
use std::path::Path;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use codecraft_theme::Palette;
use egui::{Align2, Color32, ColorImage, EventFilter, Key, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::icons::{self, Icon, Tone};

const BAR_H: f32 = 36.0;
const MIN_ZOOM: f32 = 0.02;
const MAX_ZOOM: f32 = 64.0;
/// More pixels than this would take too much memory.
const MAX_PIXELS: u64 = 100_000_000;
/// One side of a square behind see-through parts.
const CHECK: f32 = 8.0;
/// What the arrow keys skip.
const SKIP: f32 = 5.0;

/// Whether a file is shown as a picture or played, going by its name.
pub fn is_media(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    is_sound(path) || ["png", "jpg", "jpeg", "gif"].iter().any(|m| ext.eq_ignore_ascii_case(m))
}

fn is_sound(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
}

/// When a file was last written, and its size.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let file = std::fs::metadata(path).ok()?;
    Some((file.modified().ok(), file.len()))
}

#[derive(Default)]
pub struct Media {
    /// `None` when the file is gone.
    stamp: Option<Stamp>,
    /// Read the file on the next frame.
    stale: bool,
    loading: Option<mpsc::Receiver<Result<Loaded, String>>>,
    content: Content,
    /// 1 is a pixel of the picture on a pixel of the screen. `None` fits it in the tab.
    zoom: Option<f32>,
    /// From the middle of the tab to the middle of the picture.
    pan: Vec2,
}

#[derive(Default)]
enum Content {
    #[default]
    Nothing,
    Failed(String),
    Picture(Picture),
    Sound(Box<Sound>),
}

/// What comes from the background.
enum Loaded {
    Still { size: [usize; 2], kind: &'static str, image: ColorImage },
    Moving { size: [usize; 2], frames: mpsc::Receiver<Frame> },
    Sound { bytes: Vec<u8>, length: Option<Duration> },
}

/// A picture of an animation, and how long it shows.
type Frame = (ColorImage, Duration);

struct Picture {
    size: [usize; 2],
    kind: &'static str,
    texture: Option<TextureHandle>,
    checks: TextureHandle,
    /// The rest of an animation, and when the next part is due.
    frames: Option<mpsc::Receiver<Frame>>,
    due: Instant,
}

impl Media {
    pub fn new(path: &Path) -> Media {
        Media {
            stamp: stamp(path),
            stale: true,
            ..Media::default()
        }
    }

    pub fn is_gone(&self) -> bool {
        self.stamp.is_none()
    }

    /// Read the file again when another program changed it. What shows stays when it is gone.
    pub fn check_disk(&mut self, path: &Path) {
        let now = stamp(path);
        self.stale |= now.is_some() && now != self.stamp;
        self.stamp = now;
    }

    /// Draw the tab. `keys` says that `id`, which is this tab, has the keyboard.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, path: &Path, radius: u8, id: egui::Id, keys: bool, blocked: bool) {
        self.load(ui.ctx(), path);
        let area = ui.available_rect_before_wrap();
        let resp = ui.interact(area, id, Sense::click_and_drag());
        // Also for a click on one of the buttons.
        if !blocked && ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.any_released()) {
            resp.request_focus();
        }
        if keys {
            let arrows = EventFilter {
                horizontal_arrows: true,
                ..EventFilter::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, arrows));
        }
        match &mut self.content {
            Content::Nothing => {}
            Content::Failed(why) => {
                let text = format!("This file can't be shown: {why}");
                let g = ui.painter().layout(text, icons::ui_font(13.0), p.muted, (area.width() - 40.0).max(80.0));
                ui.painter().galley(area.center() - g.size() / 2.0, g, p.muted);
            }
            Content::Sound(sound) => sound.show(ui, p, area, path, keys),
            Content::Picture(picture) => {
                picture.tick(ui.ctx());
                let (bar, canvas) = area.split_top_bottom_at_y(area.top() + BAR_H);
                let view = View {
                    size: vec2(picture.size[0] as f32, picture.size[1] as f32) / ui.ctx().pixels_per_point(),
                    room: canvas.size(),
                };
                let mut zoom = self.zoom;
                let old = view.zoom(zoom);
                if keys {
                    zoom = zoom_key(ui, zoom, old);
                }
                let bytes = self.stamp.map_or(0, |s| s.1);
                zoom = picture.bar(ui, p, bar, radius, zoom, old, bytes);
                // Where the zoom holds still.
                let mut at = Vec2::ZERO;
                if let Some(pos) = resp.hover_pos().filter(|pos| canvas.contains(*pos) && !blocked) {
                    let (wheel, by) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
                    self.pan += wheel;
                    if by != 1.0 {
                        zoom = Some(old * by);
                        at = pos - canvas.center();
                    }
                }
                if resp.dragged() {
                    self.pan += resp.drag_delta();
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                self.zoom = zoom.map(|z| z.clamp(MIN_ZOOM, MAX_ZOOM));
                let new = view.zoom(self.zoom);
                self.pan = view.keep_in(at - (at - self.pan) * (new / old), new);
                picture.draw(ui, canvas, Rect::from_center_size(canvas.center() + self.pan, view.size * new));
            }
        }
    }

    fn load(&mut self, ctx: &egui::Context, path: &Path) {
        if std::mem::take(&mut self.stale) {
            let (tx, rx) = mpsc::channel();
            let (path, ctx) = (path.to_path_buf(), ctx.clone());
            let side = ctx.input(|i| i.max_texture_side);
            codecraft_text::background::run(move || {
                let _ = tx.send(read(&path, side));
                ctx.request_repaint();
            });
            self.loading = Some(rx);
        }
        let loaded = match self.loading.as_ref().map(mpsc::Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(loaded)) => loaded,
            Some(Err(TryRecvError::Disconnected)) => Err("it is damaged.".to_owned()),
        };
        self.loading = None;
        self.content = match loaded {
            Err(why) => Content::Failed(why),
            Ok(Loaded::Sound { bytes, length }) => Content::Sound(Box::new(Sound::new(bytes, length))),
            Ok(Loaded::Still { size, kind, image }) => {
                // Smooth when it is made smaller, and whole pixels when it is made larger.
                let options = TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))
                };
                let texture = ctx.load_texture("picture", image, options);
                Content::Picture(Picture::new(ctx, size, kind, Some(texture), None))
            }
            Ok(Loaded::Moving { size, frames }) => Content::Picture(Picture::new(ctx, size, "GIF", None, Some(frames))),
        };
    }
}

/// A picture's size at zoom 1 and the room for it, in points.
struct View {
    size: Vec2,
    room: Vec2,
}

impl View {
    /// `None` is as large as fits, but never larger than the picture is.
    fn zoom(&self, zoom: Option<f32>) -> f32 {
        let fit = (self.room - Vec2::splat(24.0)) / self.size;
        zoom.unwrap_or_else(|| fit.min_elem().min(1.0)).clamp(MIN_ZOOM / 10.0, MAX_ZOOM)
    }

    /// Only as far as there is more of the picture to see.
    fn keep_in(&self, pan: Vec2, zoom: f32) -> Vec2 {
        let more = ((self.size * zoom - self.room) / 2.0).max(Vec2::ZERO);
        pan.clamp(-more, more)
    }
}

/// The zoom after a key: + and -, 0 to fit it and 1 for its real size.
fn zoom_key(ui: &Ui, zoom: Option<f32>, now: f32) -> Option<f32> {
    let pressed = |key| ui.input(|i| i.key_pressed(key) && !i.modifiers.alt && !i.modifiers.command && !i.modifiers.ctrl);
    if pressed(Key::Plus) || pressed(Key::Equals) {
        Some(now * 1.25)
    } else if pressed(Key::Minus) {
        Some(now / 1.25)
    } else if pressed(Key::Num0) {
        None
    } else if pressed(Key::Num1) {
        Some(1.0)
    } else {
        zoom
    }
}

impl Picture {
    fn new(ctx: &egui::Context, size: [usize; 2], kind: &'static str, texture: Option<TextureHandle>, frames: Option<mpsc::Receiver<Frame>>) -> Picture {
        let (a, b) = (Color32::from_gray(0x9A), Color32::from_gray(0x7A));
        let checks = ColorImage::new([2, 2], vec![a, b, b, a]);
        Picture {
            size,
            kind,
            texture,
            checks: ctx.load_texture("checks", checks, TextureOptions::NEAREST_REPEAT),
            frames,
            due: Instant::now(),
        }
    }

    /// Show the next part of an animation when it is time.
    fn tick(&mut self, ctx: &egui::Context) {
        let Some(frames) = &self.frames else { return };
        let now = Instant::now();
        if now >= self.due {
            match frames.try_recv() {
                Ok((image, wait)) => {
                    // After a while out of sight it goes on from there, instead of catching up.
                    let late = now - self.due > Duration::from_millis(250);
                    self.due = if late { now } else { self.due } + wait;
                    match &mut self.texture {
                        Some(texture) => texture.set(image, TextureOptions::LINEAR),
                        None => self.texture = Some(ctx.load_texture("animation", image, TextureOptions::LINEAR)),
                    }
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(5));
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.frames = None;
                    return;
                }
            }
        }
        ctx.request_repaint_after(self.due.saturating_duration_since(now));
    }

    /// What it is, and buttons to zoom.
    #[allow(clippy::too_many_arguments)]
    fn bar(&self, ui: &mut Ui, p: &Palette, bar: Rect, radius: u8, mut zoom: Option<f32>, now: f32, bytes: u64) -> Option<f32> {
        ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, p.line_soft));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("picture-bar").max_rect(bar.shrink2(vec2(12.0, 4.0))));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let tone = |on| if on { p.text } else { p.muted };
            let text = |ui: &mut Ui, label: &str, on: bool, tip: &str| {
                let label = egui::RichText::new(label).color(tone(on));
                ui.add(egui::Button::new(label).min_size(vec2(0.0, 26.0))).on_hover_text(tip).clicked()
            };
            if text(ui, "Fit", zoom.is_none(), "Fit in the tab (0)") {
                zoom = None;
            }
            if text(ui, "Real size", zoom == Some(1.0), "One pixel of the picture on one of the screen (1)") {
                zoom = Some(1.0);
            }
            if icons::icon_button(ui, p, radius, 26.0, Icon::Plus, "Larger (+)", Tone::Normal).clicked() {
                zoom = Some(now * 1.25);
            }
            let percent = format!("{:.0}%", now * 100.0);
            ui.add_sized(vec2(46.0, 26.0), egui::Label::new(egui::RichText::new(percent).color(p.text)).selectable(false));
            if icons::icon_button(ui, p, radius, 26.0, Icon::Minus, "Smaller (-)", Tone::Normal).clicked() {
                zoom = Some(now / 1.25);
            }
            let about = format!("{} × {} px   {}   {}", self.size[0], self.size[1], self.kind, size_text(bytes));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(about).color(p.muted)).truncate().selectable(false));
            });
        });
        zoom
    }

    fn draw(&self, ui: &Ui, canvas: Rect, place: Rect) {
        let Some(texture) = &self.texture else { return };
        let painter = ui.painter().with_clip_rect(canvas.intersect(ui.clip_rect()));
        // On whole pixels, or it is blurred at its real size.
        let scale = ui.ctx().pixels_per_point();
        let min = (place.min.to_vec2() * scale).round() / scale;
        let place = Rect::from_min_size(min.to_pos2(), place.size());
        let squares = Rect::from_min_size(egui::Pos2::ZERO, place.size() / (CHECK * 2.0));
        painter.image(self.checks.id(), place, squares, Color32::WHITE);
        painter.image(texture.id(), place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

/// Read and decode a file. Pictures with a side longer than `side` are made smaller, as the graphics card
/// can't show them.
fn read(path: &Path, side: usize) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if is_sound(path) {
        let length = {
            let sound = decode(bytes.clone()).map_err(|_| "it isn't an MP3.")?;
            rodio::Source::total_duration(&sound)
        };
        return Ok(Loaded::Sound { bytes, length });
    }
    // By what is in it: names are sometimes wrong.
    match image::guess_format(&bytes) {
        Ok(ImageFormat::Gif) => moving(bytes, side),
        Ok(format) => still(bytes, format, side).map_err(|e| e.to_string()),
        Err(_) => Err("it isn't a picture.".to_owned()),
    }
}

fn still(bytes: Vec<u8>, format: ImageFormat, side: usize) -> image::ImageResult<Loaded> {
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format).into_decoder()?;
    // Photos can be stored on their side.
    let turn = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turn);
    Ok(Loaded::Still {
        size: [picture.width() as usize, picture.height() as usize],
        kind: if format == ImageFormat::Jpeg { "JPEG" } else { "PNG" },
        image: for_screen(picture, side),
    })
}

fn for_screen(picture: DynamicImage, side: usize) -> ColorImage {
    let longest = picture.width().max(picture.height()) as usize;
    let side = u32::try_from(side).unwrap_or(u32::MAX);
    let picture = if longest > side as usize { picture.thumbnail(side, side) } else { picture };
    let picture = picture.into_rgba8();
    ColorImage::from_rgba_unmultiplied([picture.width() as usize, picture.height() as usize], picture.as_raw())
}

/// Decode an animation bit by bit while it plays: all of a long one at once can take gigabytes. It stops
/// when nobody takes the pictures any more.
fn moving(bytes: Vec<u8>, side: usize) -> Result<Loaded, String> {
    let open = move || {
        let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes.clone()))?;
        decoder.set_limits(Limits::default())?;
        image::ImageResult::Ok(decoder)
    };
    let (width, height) = open().map_err(|e| e.to_string())?.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("it is too large.".to_owned());
    }
    let (tx, frames) = mpsc::sync_channel(2);
    let play = move || {
        loop {
            let Ok(decoder) = open() else { return };
            let mut count = 0;
            // A damaged one plays up to where it goes wrong.
            for frame in decoder.into_frames().map_while(Result::ok) {
                count += 1;
                let wait = pause(Duration::from(frame.delay()));
                let image = for_screen(DynamicImage::ImageRgba8(frame.into_buffer()), side);
                if tx.send((image, wait)).is_err() {
                    return;
                }
            }
            if count < 2 {
                return;
            }
        }
    };
    std::thread::Builder::new().name("animation".into()).spawn(play).map_err(|e| e.to_string())?;
    Ok(Loaded::Moving {
        size: [width as usize, height as usize],
        frames,
    })
}

/// Browsers slow down animations that ask for no pause at all, so many of those are made that way.
fn pause(wait: Duration) -> Duration {
    if wait <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        wait
    }
}

type Decoded = rodio::Decoder<Cursor<Vec<u8>>>;

fn decode(bytes: Vec<u8>) -> Result<Decoded, rodio::decoder::DecoderError> {
    let length = bytes.len() as u64;
    let sound = rodio::Decoder::builder().with_data(Cursor::new(bytes)).with_byte_len(length);
    sound.with_hint("mp3").with_seekable(true).with_coarse_seek(true).build()
}

struct Sound {
    bytes: Vec<u8>,
    length: Option<Duration>,
    /// The way to the speakers, from the first time it plays. The first part has to stay for the second.
    out: Option<(rodio::MixerDeviceSink, rodio::Player)>,
    volume: f32,
    /// Where the time bar is dragged to, from 0 to 1.
    drag: Option<f32>,
    error: Option<String>,
}

impl Sound {
    fn new(bytes: Vec<u8>, length: Option<Duration>) -> Sound {
        Sound {
            bytes,
            length,
            out: None,
            volume: 0.8,
            drag: None,
            error: None,
        }
    }

    fn player(&self) -> Option<&rodio::Player> {
        self.out.as_ref().map(|o| &o.1)
    }

    /// `None` also after the end.
    fn loaded(&self) -> Option<&rodio::Player> {
        self.player().filter(|p| !p.empty())
    }

    fn is_playing(&self) -> bool {
        self.loaded().is_some_and(|p| !p.is_paused())
    }

    fn at(&self) -> f32 {
        self.loaded().map_or(0.0, |p| p.get_pos().as_secs_f32())
    }

    /// Have the sound ready at its start, without playing it.
    fn prepare(&mut self) -> Result<(), String> {
        if self.loaded().is_some() {
            return Ok(());
        }
        // Also after the end, as the speakers may be others by now.
        let mut device = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| format!("Couldn't play sound: {e}"))?;
        device.log_on_drop(false);
        let player = rodio::Player::connect_new(device.mixer());
        player.pause();
        player.set_volume(self.volume);
        player.append(decode(self.bytes.clone()).map_err(|e| e.to_string())?);
        self.out = Some((device, player));
        Ok(())
    }

    fn toggle(&mut self) {
        let play = !self.is_playing();
        self.error = self.prepare().err();
        match self.player() {
            Some(player) if play => player.play(),
            Some(player) => player.pause(),
            None => {}
        }
    }

    fn seek(&mut self, to: f32) {
        self.error = self.prepare().err();
        // Just before the end, as there is nothing to play at the end itself.
        let last = self.length.map_or(0.0, |l| l.as_secs_f32() - 0.1);
        let to = Duration::from_secs_f32(to.min(last).max(0.0));
        if let Some(Err(e)) = self.player().map(|p| p.try_seek(to)) {
            self.error = Some(format!("Couldn't go there: {e}"));
        }
    }

    fn show(&mut self, ui: &mut Ui, p: &Palette, area: Rect, path: &Path, keys: bool) {
        if keys {
            let pressed = |key| ui.input(|i| i.key_pressed(key) && i.modifiers.is_none());
            // Once, also when it is held down.
            if pressed(Key::Space) && !ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { repeat: true, .. }))) {
                self.toggle();
            }
            for (key, by) in [(Key::ArrowLeft, -SKIP), (Key::ArrowRight, SKIP)] {
                if pressed(key) && self.length.is_some() {
                    self.seek(self.at() + by);
                }
            }
        }
        let card = Rect::from_center_size(area.center(), vec2((area.width() - 32.0).min(460.0), 150.0));
        ui.painter().rect(card, 8.0, p.panel, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        let inner = card.shrink(20.0);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = icons::short(ui, &name, icons::semibold(14.0), p.text, inner.width());
        ui.painter().galley(inner.min, name, p.text);

        let y = inner.top() + 52.0;
        let playing = self.is_playing();
        let button = Rect::from_center_size(pos2(inner.left() + 20.0, y), Vec2::splat(40.0));
        let resp = ui.interact(button, ui.scope_id().with("play"), Sense::click());
        let label = if playing { "Pause" } else { "Play" };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        ui.painter()
            .circle_filled(button.center(), 20.0, if resp.hovered() { p.hover } else { p.select });
        if resp.has_focus() {
            ui.painter().circle_stroke(button.center(), 20.0, Stroke::new(2.0, p.indicator));
        }
        if playing {
            for x in [-5.0, 5.0] {
                let bar = Rect::from_center_size(button.center() + vec2(x, 0.0), vec2(4.0, 14.0));
                ui.painter().rect_filled(bar, 1.0, p.text);
            }
        } else {
            icons::paint(ui, Icon::Play, button.center() + vec2(1.0, 0.0), 18.0, p.text);
        }
        if resp.on_hover_text(format!("{label} (Space)")).clicked() {
            self.toggle();
        }

        let length = self.length.map(|l| l.as_secs_f32()).filter(|l| *l > 0.0);
        let at = match (self.drag, length) {
            (Some(drag), Some(length)) => drag * length,
            _ => self.at(),
        };
        let time = length.map_or_else(|| clock(at), |l| format!("{} / {}", clock(at), clock(l)));
        let font = icons::ui_font(12.5);
        let right = ui.painter().text(pos2(inner.right(), y), Align2::RIGHT_CENTER, time, font.clone(), p.muted);
        // As wide as it gets, so the bar doesn't move while it plays.
        let bar = Rect::from_x_y_ranges(button.right() + 16.0..=right.left().min(inner.right() - 84.0) - 12.0, y - 10.0..=y + 10.0);
        if let Some(length) = length {
            let (to, done) = track(ui, p, bar, "Time", at / length);
            self.drag = to.filter(|_| !done);
            if let Some(to) = to.filter(|_| done) {
                self.seek(to * length);
            }
        }

        let y = inner.bottom() - 8.0;
        let label = ui.painter().text(pos2(inner.left(), y), Align2::LEFT_CENTER, "Volume", font.clone(), p.muted);
        let bar = Rect::from_min_size(pos2(label.right() + 12.0, y - 10.0), vec2(120.0, 20.0));
        if let (Some(volume), _) = track(ui, p, bar, "Volume", self.volume) {
            self.volume = volume;
            if let Some(player) = self.player() {
                player.set_volume(volume);
            }
        }
        if let Some(error) = &self.error {
            let g = ui.painter().layout(error.clone(), font, p.error, card.width());
            ui.painter().galley(card.left_bottom() + vec2(0.0, 10.0), g, p.error);
        }
        if self.is_playing() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
}

/// A thin bar to click or drag on. Returns where that is, from 0 to 1, and whether the button was let go.
fn track(ui: &Ui, p: &Palette, rect: Rect, name: &str, value: f32) -> (Option<f32>, bool) {
    let resp = ui.interact(rect, ui.scope_id().with(name), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(value), name));
    let to = |x: f32| ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    let done = resp.clicked() || resp.drag_stopped();
    let pointer = resp.interact_pointer_pos().filter(|_| done || resp.dragged());
    let moved = pointer.map(|pos| to(pos.x));
    let value = moved.unwrap_or(value).clamp(0.0, 1.0);
    let line = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    let x = egui::lerp(line.x_range(), value);
    ui.painter().rect_filled(line, 2.0, p.line);
    ui.painter().rect_filled(line.with_max_x(x), 2.0, p.indicator);
    let hot = resp.hovered() || resp.dragged() || resp.has_focus();
    ui.painter().circle_filled(pos2(x, line.center().y), if hot { 7.0 } else { 5.0 }, p.text);
    (moved, done)
}

/// Minutes and seconds.
fn clock(seconds: f32) -> String {
    let s = seconds as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(width, height).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn pictures_and_sound_go_by_their_names() {
        for name in ["a.png", "A.JPG", "a.jpeg", "a.gif", "a.mp3"] {
            assert!(is_media(Path::new(name)), "{name}");
        }
        for name in ["a.ts", "png", "a.svg", "a.mp4"] {
            assert!(!is_media(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn pictures_too_large_for_the_screen_keep_their_real_size() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let Ok(Loaded::Still { size, image, .. }) = still(written(format, 40, 20), format, 10) else {
                unreachable!("{format:?} didn't open");
            };
            assert_eq!((size, image.size), ([40, 20], [10, 5]));
        }
    }

    #[test]
    fn animations_start_over_and_still_ones_end() {
        let gif = |count: usize| {
            let mut out = Vec::new();
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
            encoder
                .encode_frames((0..count).map(|_| image::Frame::new(image::RgbaImage::new(3, 2))))
                .unwrap();
            drop(encoder);
            let Ok(Loaded::Moving { size, frames }) = moving(out, 100) else {
                unreachable!("the GIF didn't open");
            };
            assert_eq!(size, [3, 2]);
            frames
        };
        assert_eq!(gif(1).iter().take(5).count(), 1);
        assert_eq!(gif(2).iter().take(5).count(), 5);
    }

    #[test]
    fn damaged_files_give_an_error() {
        assert!(moving(b"GIF89a".to_vec(), 100).is_err());
        assert!(still(written(ImageFormat::Png, 9, 9)[..40].to_vec(), ImageFormat::Png, 100).is_err());
        assert!(decode(b"not a song".to_vec()).is_err());
    }

    #[test]
    fn small_pictures_arent_made_larger_to_fit() {
        let view = |w, h| View {
            size: vec2(w, h),
            room: vec2(224.0, 124.0),
        };
        assert_eq!(view(20.0, 20.0).zoom(None), 1.0);
        assert_eq!(view(400.0, 100.0).zoom(None), 0.5);
        assert_eq!(view(20.0, 20.0).keep_in(vec2(50.0, 50.0), 1.0), Vec2::ZERO);
        assert_eq!(view(424.0, 20.0).keep_in(vec2(500.0, 50.0), 1.0), vec2(100.0, 0.0));
    }

    #[test]
    fn times_and_sizes_are_short() {
        assert_eq!([5.9, 65.0, 3725.0].map(clock), ["0:05", "1:05", "1:02:05"]);
        assert_eq!([12, 2048, 3_145_728].map(size_text), ["12 bytes", "2 KB", "3.0 MB"]);
    }
}
