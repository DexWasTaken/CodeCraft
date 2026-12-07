//! Developer timings: with `CODECRAFT_TIMINGS=file`, what took how long is added to that file, one line each:
//! the time in milliseconds since 1970, what it is, and a number. `tools/measure.mjs` reads it.

use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static LOG: OnceLock<Option<Mutex<File>>> = OnceLock::new();

fn open() -> Option<Mutex<File>> {
    let path = std::env::var_os("CODECRAFT_TIMINGS")?;
    File::options().create(true).append(true).open(path).ok().map(Mutex::new)
}

/// Called once before the app leaves its current folder, so the path can be a relative one.
pub fn start() {
    note("main", 0.0);
}

pub fn on() -> bool {
    LOG.get_or_init(open).is_some()
}

pub fn note(what: &str, number: f64) {
    if let Some(log) = LOG.get_or_init(open)
        && let Ok(mut log) = log.lock()
    {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let _ = writeln!(log, "{:.1} {what} {number:.2}", millis(now));
    }
}

pub fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// What the frames cost, with the drawing but without waiting for the screen.
#[derive(Default)]
pub struct Frames {
    count: usize,
    /// What the last frame was about.
    last: &'static str,
}

impl Frames {
    /// Called at the start of a frame, with the cost of the one before it.
    pub fn next(&mut self, cost: Option<f32>, input: &egui::InputState, indexing: bool) {
        if !on() {
            return;
        }
        if self.count == 0 {
            note("first", 0.0);
        }
        if self.count == 1 {
            note("shown", 0.0);
        }
        if let Some(cost) = cost
            && !self.last.is_empty()
        {
            note(self.last, f64::from(cost) * 1000.0);
        }
        self.count += 1;
        let typed = input.events.iter().any(|e| matches!(e, egui::Event::Text(_)));
        let scrolled = input.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. }));
        self.last = match (typed, scrolled, indexing) {
            (true, _, true) => "key-while-indexing",
            (true, _, false) => "key",
            (_, true, _) => "scroll",
            _ => "",
        };
    }
}
