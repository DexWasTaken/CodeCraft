//! Developer input script for checking the editor without touching the real keyboard:
//! `CODECRAFT_SCRIPT="goto:3:0|type:hello|key:Enter|key:ctrl+z"` plays one step per frame
//! once the window has settled. Steps: `type:TEXT`, `key:[ctrl+][shift+][alt+]NAME` (egui key
//! names such as Enter, Tab, ArrowLeft, Z), `paste:TEXT`, `copy`, `cut`, `goto:LINE:COL` and
//! `sel:LINE:COL:LINE:COL` (lines and columns from 0), and `click:X:Y` (a left click at window
//! point X, Y; press and release play on separate steps; `altclick` holds Alt, `ctrlclick` Ctrl and `shiftclick` Shift),
//! `hover:X:Y` (move the pointer there; `ctrlhover` holds Ctrl), `shift` (press and let go of Shift),
//! `wheel:X:Y:DY` (turn the wheel over X, Y), `wait:MS`, and `folder:PATH` (as if PATH was picked in the
//! "Open folder" dialog). `drag:X:Y:X:Y` drags with the left button (`hold` doesn't
//! let go) and `rightclick:X:Y` opens a menu. `open:PATH` shows a file. `repeat` as the first step plays the
//! script over and over.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers};

pub enum Step {
    Events(Vec<Event>),
    Select(usize, usize, usize, usize),
    Wait(Duration),
    Folder(std::path::PathBuf),
    Open(std::path::PathBuf),
}

pub struct Script {
    steps: VecDeque<Step>,
    /// The whole script when it starts with `repeat`, which plays it over and over.
    again: Option<String>,
    start: Instant,
    /// Events reach the app a frame after they are queued, so every other frame is left empty
    /// to keep caret jumps from overtaking the keys before them.
    rest: bool,
}

impl Script {
    pub fn from_env() -> Option<Script> {
        let text = std::env::var("CODECRAFT_SCRIPT").ok()?;
        Some(Script {
            steps: steps(&text),
            again: text.starts_with("repeat|").then_some(text),
            start: Instant::now() + Duration::from_millis(600),
            rest: false,
        })
    }

    /// The next step, once the window has had time to settle.
    pub fn next(&mut self) -> Option<Step> {
        if Instant::now() < self.start {
            return None;
        }
        self.rest = !self.rest;
        if !self.rest {
            return None;
        }
        if self.steps.is_empty() {
            self.steps = steps(self.again.as_deref()?);
        }
        let step = self.steps.pop_front()?;
        if let Step::Wait(time) = step {
            self.start = Instant::now() + time;
            return None;
        }
        Some(step)
    }
}

fn steps(text: &str) -> VecDeque<Step> {
    text.split('|').filter(|s| !s.is_empty()).flat_map(parse).collect()
}

fn parse(step: &str) -> Vec<Step> {
    if let Some(steps) = drag(step) {
        return steps;
    }
    one(step).map_or_else(|| click(step).unwrap_or_default(), |s| vec![s])
}

/// `drag:X:Y:X:Y` as a press, two moves and a release, and `rightclick:X:Y`.
fn drag(step: &str) -> Option<Vec<Step>> {
    let (verb, at) = step.split_once(':')?;
    let n: Vec<f32> = at.split(':').filter_map(|n| n.parse().ok()).collect();
    let button = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
    match (verb, n.as_slice()) {
        ("drag" | "hold", [x1, y1, x2, y2]) => {
            let (from, to) = (egui::pos2(*x1, *y1), egui::pos2(*x2, *y2));
            let mut steps = vec![
                Step::Events(vec![Event::PointerMoved(from), button(from, left, true)]),
                Step::Events(vec![Event::PointerMoved(from.lerp(to, 0.5))]),
                Step::Events(vec![Event::PointerMoved(to)]),
                Step::Events(vec![button(to, left, false)]),
            ];
            steps.truncate(if verb == "hold" { 3 } else { 4 });
            Some(steps)
        }
        ("rightclick", [x, y]) => {
            let pos = egui::pos2(*x, *y);
            Some(vec![
                Step::Events(vec![Event::PointerMoved(pos), button(pos, right, true)]),
                Step::Events(vec![button(pos, right, false)]),
            ])
        }
        _ => None,
    }
}

/// `click:X:Y` as a move-and-press step and a release step.
fn click(step: &str) -> Option<Vec<Step>> {
    let (step, modifiers) = match (step.strip_prefix("alt"), step.strip_prefix("ctrl"), step.strip_prefix("shift")) {
        (Some(step), ..) => (step, Modifiers::ALT),
        (_, Some(step), _) => (step, Modifiers::COMMAND | Modifiers::CTRL),
        (.., Some(step)) => (step, Modifiers::SHIFT),
        _ => (step, Modifiers::NONE),
    };
    let (x, y) = step.strip_prefix("click:")?.split_once(':')?;
    let pos = egui::pos2(x.parse().ok()?, y.parse().ok()?);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    Some(vec![
        Step::Events(vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(pos), button(true)]),
        Step::Events(vec![button(false)]),
        Step::Events(vec![Event::ModifiersChanged(Modifiers::NONE)]),
    ])
}

fn one(step: &str) -> Option<Step> {
    let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
    let nums = || arg.split(':').map(|n| n.parse::<usize>().unwrap_or(0)).collect::<Vec<_>>();
    match verb {
        "type" => Some(Step::Events(vec![Event::Text(arg.to_owned())])),
        "shift" => Some(Step::Events(vec![
            Event::ModifiersChanged(Modifiers::SHIFT),
            Event::ModifiersChanged(Modifiers::NONE),
        ])),
        "hover" => {
            let (x, y) = arg.split_once(':')?;
            Some(Step::Events(vec![Event::PointerMoved(egui::pos2(x.parse().ok()?, y.parse().ok()?))]))
        }
        "ctrlhover" => {
            let (x, y) = arg.split_once(':')?;
            Some(Step::Events(vec![
                Event::ModifiersChanged(Modifiers::COMMAND | Modifiers::CTRL),
                Event::PointerMoved(egui::pos2(x.parse().ok()?, y.parse().ok()?)),
            ]))
        }
        "paste" => Some(Step::Events(vec![Event::Paste(arg.to_owned())])),
        "wait" => Some(Step::Wait(Duration::from_millis(arg.parse().ok()?))),
        "wheel" => {
            let n: Vec<f32> = arg.split(':').filter_map(|n| n.parse().ok()).collect();
            let [x, y, dy] = n.as_slice() else { return None };
            Some(Step::Events(vec![
                Event::PointerMoved(egui::pos2(*x, *y)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, *dy),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                },
            ]))
        }
        "open" => Some(Step::Open(arg.into())),
        "folder" => Some(Step::Folder(arg.into())),
        "copy" => Some(Step::Events(vec![Event::Copy])),
        "cut" => Some(Step::Events(vec![Event::Cut])),
        "goto" => {
            let n = nums();
            let (l, c) = (n.first().copied().unwrap_or(0), n.get(1).copied().unwrap_or(0));
            Some(Step::Select(l, c, l, c))
        }
        "sel" => {
            let n = nums();
            let at = |i: usize| n.get(i).copied().unwrap_or(0);
            Some(Step::Select(at(0), at(1), at(2), at(3)))
        }
        "key" => {
            let mut modifiers = Modifiers::NONE;
            let mut name = arg;
            while let Some((m, rest)) = name.split_once('+') {
                match m {
                    "ctrl" => modifiers |= Modifiers::COMMAND,
                    "shift" => modifiers |= Modifiers::SHIFT,
                    "alt" => modifiers |= Modifiers::ALT,
                    _ => {}
                }
                name = rest;
            }
            let key = Key::from_name(name)?;
            let press = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            Some(Step::Events(vec![press(true), press(false)]))
        }
        _ => None,
    }
}
