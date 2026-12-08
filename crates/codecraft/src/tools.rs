//! The tool windows around the editor: where each one goes, which ones show and how big they are. Every
//! side has room for two. Where they go is the same for every folder, and is kept in `windows.txt` in the
//! settings folder.

use std::path::PathBuf;

use egui::{Pos2, Rect, pos2, vec2};

use crate::icons::Icon;

const FILE: &str = "windows.txt";
/// The smallest a side can be: its width, or the height of the bottom one.
const LEAST: [f32; 3] = [160.0, 120.0, 160.0];
/// What stays for the editor.
const EDITOR: (f32, f32) = (240.0, 120.0);
const SIZES: [f32; 3] = [264.0, 232.0, 240.0];
/// From one icon at the edge to the next.
pub const STEP: f32 = 34.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Project,
    Outline,
    Find,
    Run,
    Debug,
    Terminal,
    Problems,
    Git,
    History,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Project,
        Tool::Outline,
        Tool::Find,
        Tool::Run,
        Tool::Debug,
        Tool::Terminal,
        Tool::Problems,
        Tool::Git,
        Tool::History,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Project => "Project",
            Tool::Outline => "Outline",
            Tool::Find => "Find",
            Tool::Run => "Run",
            Tool::Debug => "Debug",
            Tool::Terminal => "Terminal",
            Tool::Problems => "Problems",
            Tool::Git => "Git",
            Tool::History => "Local history",
        }
    }

    pub fn named(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(name))
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Project => Icon::Files,
            Tool::Outline => Icon::Struct,
            Tool::Find => Icon::Search,
            Tool::Run => Icon::Play,
            Tool::Debug => Icon::Bug,
            Tool::Terminal => Icon::Term,
            Tool::Problems => Icon::Alert,
            Tool::Git => Icon::Git,
            Tool::History => Icon::History,
        }
    }

    /// Where it is until the user moves it.
    fn home(self) -> Slot {
        match self {
            Tool::Project | Tool::Git => Slot::LeftTop,
            Tool::Outline => Slot::RightTop,
            _ => Slot::BottomLeft,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Bottom,
    Right,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Left, Side::Bottom, Side::Right];

    pub fn slots(self) -> [Slot; 2] {
        match self {
            Side::Left => [Slot::LeftTop, Slot::LeftLow],
            Side::Bottom => [Slot::BottomLeft, Slot::BottomRight],
            Side::Right => [Slot::RightTop, Slot::RightLow],
        }
    }

    /// The direction its two windows follow each other in: 0 is left to right and 1 is top to bottom.
    pub fn axis(self) -> usize {
        usize::from(self != Side::Bottom)
    }
}

/// A place for tool windows. One of those in it can show at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    LeftTop,
    LeftLow,
    BottomLeft,
    BottomRight,
    RightTop,
    RightLow,
}

impl Slot {
    /// Their numbers in the file are from this order.
    const ALL: [Slot; 6] = [
        Slot::LeftTop,
        Slot::LeftLow,
        Slot::BottomLeft,
        Slot::BottomRight,
        Slot::RightTop,
        Slot::RightLow,
    ];

    pub fn side(self) -> Side {
        match self {
            Slot::LeftTop | Slot::LeftLow => Side::Left,
            Slot::BottomLeft | Slot::BottomRight => Side::Bottom,
            Slot::RightTop | Slot::RightLow => Side::Right,
        }
    }

    /// The one it shares its side with.
    fn other(self) -> Slot {
        let [a, b] = self.side().slots();
        if a == self { b } else { a }
    }
}

/// Where a dragged icon lands: a place, and the icon it goes in front of.
pub type Drop = (Slot, Option<Tool>);

/// A place to move a window to, for a menu.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub slot: Slot,
    pub label: String,
    /// The window is there now.
    pub on: bool,
    /// It would have the side to itself.
    pub whole: bool,
}

/// Where the parts of the window go.
#[derive(Debug, PartialEq)]
pub struct Areas {
    /// The sides that show something, in the order of `Side::ALL`.
    pub sides: [Option<Rect>; 3],
    pub editor: Rect,
}

pub struct Tools {
    /// Every window once, in the order of the icons.
    places: Vec<(Tool, Slot)>,
    /// Those without an icon at the edge.
    tucked: Vec<Tool>,
    /// One for each place at most.
    open: Vec<Tool>,
    /// What to bring back after everything was hidden.
    away: Vec<Tool>,
    sizes: [f32; 3],
    /// Where the divider between two windows on a side is.
    shares: [f32; 3],
    /// `None` keeps nothing.
    dir: Option<PathBuf>,
    changed: bool,
}

impl Tools {
    pub fn load(dir: Option<PathBuf>) -> Tools {
        let text = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok());
        Tools {
            dir,
            ..Tools::read(&text.unwrap_or_default())
        }
    }

    fn read(text: &str) -> Tools {
        let mut tools = Tools {
            places: Vec::new(),
            tucked: Vec::new(),
            open: Vec::new(),
            away: Vec::new(),
            sizes: SIZES,
            shares: [0.5; 3],
            dir: None,
            changed: false,
        };
        for line in text.lines() {
            let mut parts = line.splitn(4, ' ');
            let key = parts.next().unwrap_or_default();
            let rest: Vec<&str> = parts.collect();
            let numbers: Vec<f32> = rest.iter().filter_map(|n| n.parse().ok()).filter(|n: &f32| n.is_finite()).collect();
            match (key, rest.as_slice(), numbers.as_slice()) {
                ("window", [slot, icon, name], _) => {
                    let slot = slot.parse().ok().and_then(|s: usize| Slot::ALL.get(s));
                    let Some((tool, slot)) = Tool::named(name).zip(slot) else { continue };
                    if tools.places.iter().all(|p| p.0 != tool) {
                        tools.places.push((tool, *slot));
                        tools.tucked.extend((*icon == "hidden").then_some(tool));
                    }
                }
                ("size", _, [a, b, c]) => tools.sizes = [*a, *b, *c],
                ("share", _, [a, b, c]) => tools.shares = [*a, *b, *c].map(|s| s.clamp(0.15, 0.85)),
                _ => {}
            }
        }
        // All of them without a file, and those from newer versions with one.
        for tool in Tool::ALL {
            if tools.places.iter().all(|p| p.0 != tool) {
                tools.places.push((tool, tool.home()));
            }
        }
        tools
    }

    fn write(&self) -> String {
        let three = |n: [f32; 3]| format!("{} {} {}", n[0], n[1], n[2]);
        let mut out = format!("size {}\nshare {}\n", three(self.sizes), three(self.shares));
        for (tool, slot) in &self.places {
            let slot = Slot::ALL.iter().position(|s| s == slot).unwrap_or_default();
            let icon = if self.tucked.contains(tool) { "hidden" } else { "icon" };
            out += &format!("window {slot} {icon} {}\n", tool.name());
        }
        out
    }

    /// Keep where the windows are, when that changed.
    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(dir) = self.dir.as_ref().filter(|_| std::mem::take(&mut self.changed)) else {
            return Ok(());
        };
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(FILE), self.write())
    }

    pub fn slot(&self, tool: Tool) -> Slot {
        self.places.iter().find(|p| p.0 == tool).map_or(tool.home(), |p| p.1)
    }

    /// The windows with an icon in `slot`. One without still has it while it shows.
    pub fn icons(&self, slot: Slot) -> Vec<Tool> {
        let here = self.places.iter().filter(|p| p.1 == slot).map(|p| p.0);
        here.filter(|t| self.has_icon(*t) || self.is_open(*t)).collect()
    }

    pub fn has_icon(&self, tool: Tool) -> bool {
        !self.tucked.contains(&tool)
    }

    /// Give a window an icon at the edge, or take that and the window away.
    pub fn set_icon(&mut self, tool: Tool, on: bool) {
        self.tucked.retain(|t| *t != tool);
        if !on {
            self.tucked.push(tool);
            self.hide(tool);
        }
        self.changed = true;
    }

    pub fn is_open(&self, tool: Tool) -> bool {
        self.open.contains(&tool)
    }

    /// Those that show.
    pub fn open(&self) -> &[Tool] {
        &self.open
    }

    pub fn shown(&self, slot: Slot) -> Option<Tool> {
        self.open.iter().copied().find(|t| self.slot(*t) == slot)
    }

    /// Show a window in place of the one that is there.
    pub fn show(&mut self, tool: Tool) {
        let slot = self.slot(tool);
        if let Some(there) = self.shown(slot) {
            self.hide(there);
        }
        self.open.push(tool);
    }

    pub fn hide(&mut self, tool: Tool) {
        self.open.retain(|t| *t != tool);
    }

    /// Show just these.
    pub fn set_open(&mut self, tools: impl IntoIterator<Item = Tool>) {
        self.open.clear();
        self.away.clear();
        for tool in tools {
            self.show(tool);
        }
    }

    /// Hide every window, or bring them back.
    pub fn toggle_all(&mut self) {
        if !self.open.is_empty() {
            self.away = std::mem::take(&mut self.open);
            return;
        }
        let back = std::mem::take(&mut self.away);
        self.set_open(if back.is_empty() { vec![Tool::Project] } else { back });
    }

    /// Move a window to a place, in front of another one there or after all of them. When it shows, it
    /// takes the place of the one that shows there.
    pub fn put(&mut self, tool: Tool, (slot, before): Drop) {
        self.places.retain(|p| p.0 != tool);
        let at = self.places.iter().position(|p| Some(p.0) == before).unwrap_or(self.places.len());
        self.places.insert(at, (tool, slot));
        if self.is_open(tool) {
            self.open.retain(|t| *t == tool || self.places.iter().all(|p| *p != (*t, slot)));
        }
        self.changed = true;
    }

    /// Where `tool` can go: one choice for a side, or two when another window shows there.
    pub fn choices(&self, tool: Tool) -> Vec<Choice> {
        let mut all = Vec::new();
        let now = self.slot(tool);
        for (side, name) in [(Side::Left, "Left"), (Side::Bottom, "Bottom"), (Side::Right, "Right")] {
            let slots = side.slots();
            let there = slots.map(|s| self.shown(s).filter(|t| *t != tool));
            if there == [None, None] {
                let on = now.side() == side;
                all.push(Choice {
                    slot: if on { now } else { slots[0] },
                    label: name.to_owned(),
                    on,
                    whole: true,
                });
                continue;
            }
            for (i, slot) in slots.into_iter().enumerate() {
                let next_to = match (side, i) {
                    (Side::Bottom, 0) => "left of",
                    (Side::Bottom, _) => "right of",
                    (_, 0) => "above",
                    _ => "below",
                };
                let label = match (there[i], there[1 - i]) {
                    (Some(t), _) => format!("{name}, in place of {}", t.name()),
                    (None, Some(t)) => format!("{name}, {next_to} {}", t.name()),
                    (None, None) => continue,
                };
                let on = now == slot;
                all.push(Choice { slot, label, on, whole: false });
            }
        }
        all
    }

    /// Every window back in its first place and size, with an icon.
    pub fn reset(&mut self) {
        let open = std::mem::take(&mut self.open);
        let dir = self.dir.take();
        *self = Tools { dir, ..Tools::read("") };
        self.set_open(open);
        self.changed = true;
    }

    /// Where the sides and the editor go. The sides get smaller when the window is too small for them.
    pub fn areas(&self, area: Rect) -> Areas {
        let on = Side::ALL.map(|s| s.slots().into_iter().any(|slot| self.shown(slot).is_some()));
        self.areas_with(area, on)
    }

    fn areas_with(&self, area: Rect, on: [bool; 3]) -> Areas {
        let want = |i: usize| if on[i] { self.sizes[i].max(LEAST[i]) } else { 0.0 };
        let mut editor = area;
        let height = want(1).min((area.height() - EDITOR.1).max(LEAST[1]));
        editor.max.y -= height.round();
        let bottom = Rect::from_min_max(pos2(area.left(), editor.bottom()), area.max);
        let room = (area.width() - EDITOR.0).max(0.0);
        let shrink = (room / (want(0) + want(2)).max(1.0)).min(1.0);
        editor.min.x += (want(0) * shrink).round();
        editor.max.x -= (want(2) * shrink).round();
        let left = Rect::from_min_max(area.min, editor.left_bottom());
        let right = Rect::from_min_max(editor.right_top(), pos2(area.right(), editor.bottom()));
        let sides = [(0, left), (1, bottom), (2, right)].map(|(i, rect)| on[i].then_some(rect));
        Areas { sides, editor }
    }

    /// Drag the edge of a side to `pos`.
    pub fn resize(&mut self, side: Side, area: Rect, pos: Pos2) {
        let now = self.areas(area).sides.map(|r| r.map_or(0.0, |r| r.width()));
        let i = side as usize;
        let (size, most) = match side {
            Side::Left => (pos.x - area.left(), area.width() - EDITOR.0 - now[2]),
            Side::Bottom => (area.bottom() - pos.y, area.height() - EDITOR.1),
            Side::Right => (area.right() - pos.x, area.width() - EDITOR.0 - now[0]),
        };
        // The other one may have been made smaller to fit, and must not jump back.
        if side != Side::Bottom && now[2 - i] > 0.0 {
            self.sizes[2 - i] = now[2 - i];
        }
        self.sizes[i] = size.clamp(LEAST[i], most.max(LEAST[i]));
        self.changed = true;
    }

    /// The two halves of a side.
    pub fn halves(&self, side: Side, area: Rect) -> [Rect; 2] {
        let at = (area.min + area.size() * self.shares[side as usize]).round();
        if side.axis() == 0 {
            [area.with_max_x(at.x), area.with_min_x(at.x + 1.0)]
        } else {
            [area.with_max_y(at.y), area.with_min_y(at.y + 1.0)]
        }
    }

    /// Drag the divider between the two windows of a side to `pos`.
    pub fn split(&mut self, side: Side, area: Rect, pos: Pos2) {
        let axis = side.axis();
        self.shares[side as usize] = ((pos - area.min)[axis] / area.size()[axis]).clamp(0.15, 0.85);
        self.changed = true;
    }

    /// Where `tool` would show in `slot`.
    pub fn preview(&self, tool: Tool, slot: Slot, area: Rect) -> Rect {
        let used = |slot: Slot| self.shown(slot).is_some_and(|t| t != tool);
        let side = slot.side();
        let on = Side::ALL.map(|s| s == side || s.slots().into_iter().any(used));
        let Some(rect) = self.areas_with(area, on).sides[side as usize] else {
            return area;
        };
        if !used(slot.other()) {
            return rect;
        }
        self.halves(side, rect)[usize::from(side.slots()[1] == slot)]
    }

    /// Where an icon dropped at `pos` goes: among the icons at an edge, which are `icons`, or onto a side of
    /// `area`, which lies between them. `None` in the middle and outside.
    pub fn drop_at(&self, tool: Tool, pos: Pos2, area: Rect, icons: &[(Tool, Rect)]) -> Option<Drop> {
        let edge = match pos.x {
            x if x < area.left() => Some((Side::Left, Slot::BottomLeft)),
            x if x >= area.right() => Some((Side::Right, Slot::BottomRight)),
            _ => None,
        };
        let Some((side, bottom)) = edge else {
            return area.contains(pos).then(|| self.side_at(pos, area)).flatten().map(|slot| (slot, None));
        };
        let here = |slot: Slot| icons.iter().filter(move |i| i.0 != tool && self.slot(i.0) == slot);
        let [top, low] = side.slots();
        let top_end = here(top).map(|i| i.1.bottom()).fold(area.top() + 8.0 + STEP, f32::max) + STEP / 2.0;
        let bottom_start = here(bottom).map(|i| i.1.top()).fold(area.bottom() - STEP / 2.0, f32::min) - STEP / 2.0;
        let slot = match pos.y {
            y if y < top_end => top,
            y if y > bottom_start => bottom,
            _ => low,
        };
        Some((slot, here(slot).find(|i| i.1.center().y > pos.y).map(|i| i.0)))
    }

    fn side_at(&self, pos: Pos2, area: Rect) -> Option<Slot> {
        let at = (pos - area.min) / vec2(area.width().max(1.0), area.height().max(1.0));
        let side = match () {
            () if at.y > 0.7 => Side::Bottom,
            () if at.x < 0.25 => Side::Left,
            () if at.x > 0.75 => Side::Right,
            () => return None,
        };
        let second = if side == Side::Bottom { at.x > 0.5 } else { at.y > 0.35 };
        Some(side.slots()[usize::from(second)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::from_min_max(pos2(40.0, 40.0), pos2(1040.0, 840.0))
    }

    #[test]
    fn a_place_shows_one_window_and_a_side_two() {
        let mut tools = Tools::read("");
        tools.set_open([Tool::Project, Tool::Run, Tool::Problems]);
        assert_eq!(tools.open(), [Tool::Project, Tool::Problems]);
        tools.put(Tool::Terminal, (Slot::BottomRight, None));
        tools.show(Tool::Terminal);
        assert_eq!(tools.open(), [Tool::Project, Tool::Problems, Tool::Terminal]);
        tools.put(Tool::Terminal, (Slot::LeftTop, None));
        assert_eq!(tools.open(), [Tool::Problems, Tool::Terminal]);
        assert_eq!(tools.icons(Slot::LeftTop), [Tool::Project, Tool::Git, Tool::Terminal]);
        tools.put(Tool::Terminal, (Slot::LeftTop, Some(Tool::Project)));
        assert_eq!(tools.icons(Slot::LeftTop), [Tool::Terminal, Tool::Project, Tool::Git]);
    }

    #[test]
    fn a_side_has_two_choices_only_next_to_another_window() {
        let mut tools = Tools::read("");
        tools.set_open([Tool::Project]);
        let labels = |tools: &Tools, tool| tools.choices(tool).into_iter().map(|c| c.label).collect::<Vec<_>>();
        assert_eq!(labels(&tools, Tool::Project), ["Left", "Bottom", "Right"]);
        assert_eq!(
            labels(&tools, Tool::Problems),
            ["Left, in place of Project", "Left, below Project", "Bottom", "Right"]
        );
        tools.put(Tool::Problems, (Slot::LeftLow, None));
        tools.show(Tool::Problems);
        assert_eq!(
            labels(&tools, Tool::Project),
            ["Left, above Problems", "Left, in place of Problems", "Bottom", "Right"]
        );
        tools.hide(Tool::Project);
        // Alone on its side, it is there whichever half it is in.
        let left = tools.choices(Tool::Problems).remove(0);
        assert_eq!((left.slot, left.on, left.whole), (Slot::LeftLow, true, true));
    }

    #[test]
    fn hiding_everything_brings_the_same_windows_back() {
        let mut tools = Tools::read("");
        tools.set_open([Tool::Outline, Tool::Find]);
        tools.toggle_all();
        assert!(tools.open().is_empty());
        tools.toggle_all();
        assert_eq!(tools.open(), [Tool::Outline, Tool::Find]);
        tools.set_open([]);
        tools.toggle_all();
        assert_eq!(tools.open(), [Tool::Project]);
    }

    #[test]
    fn a_window_without_an_icon_has_one_while_it_shows() {
        let mut tools = Tools::read("");
        tools.show(Tool::Outline);
        tools.set_icon(Tool::Outline, false);
        assert!(!tools.is_open(Tool::Outline) && tools.icons(Slot::RightTop).is_empty());
        tools.show(Tool::Outline);
        assert_eq!(tools.icons(Slot::RightTop), [Tool::Outline]);
    }

    #[test]
    fn the_arrangement_comes_back_as_it_was() {
        let mut tools = Tools::read("");
        tools.put(Tool::History, (Slot::RightLow, None));
        tools.put(Tool::Git, (Slot::LeftTop, Some(Tool::Project)));
        tools.set_icon(Tool::Run, false);
        tools.show(Tool::Project);
        tools.resize(Side::Left, area(), pos2(340.0, 100.0));
        let again = Tools::read(&tools.write());
        assert_eq!((&again.places, &again.tucked), (&tools.places, &tools.tucked));
        assert_eq!(again.sizes, [300.0, 232.0, 240.0]);
        // Nonsense, and a window this version doesn't have.
        let odd = Tools::read("size 1 NaN 2\nwindow 9 icon Git\nwindow 0 icon Moon\nwindow 4 icon Git\nwindow 1 icon Git");
        assert_eq!((odd.places.len(), odd.slot(Tool::Git), odd.sizes), (Tool::ALL.len(), Slot::RightTop, SIZES));
    }

    #[test]
    fn sides_fit_around_the_editor_without_overlap() {
        let mut tools = Tools::read("size 900 900 900");
        tools.set_open([Tool::Project, Tool::Run, Tool::Outline]);
        for size in [vec2(720.0, 436.0), vec2(1360.0, 836.0), vec2(4000.0, 2000.0)] {
            let area = Rect::from_min_size(pos2(40.0, 40.0), size);
            let areas = tools.areas(area);
            let all: Vec<Rect> = areas.sides.into_iter().flatten().chain([areas.editor]).collect();
            assert_eq!(all.len(), 4);
            assert!((all.iter().map(|r| r.area()).sum::<f32>() - area.area()).abs() < 1.0);
            assert!(areas.editor.width() >= EDITOR.0 - 1.0 && areas.editor.height() >= EDITOR.1);
        }
        tools.set_open([]);
        assert_eq!(tools.areas(area()).editor, area());
    }

    #[test]
    fn an_icon_lands_where_it_is_dropped() {
        let tools = Tools::read("");
        let icon = |tool, x: f32, y: f32| (tool, Rect::from_center_size(pos2(x, y), vec2(30.0, 30.0)));
        let icons = [icon(Tool::Project, 20.0, 63.0), icon(Tool::Find, 20.0, 780.0), icon(Tool::Run, 20.0, 814.0)];
        let at = |x, y| tools.drop_at(Tool::Git, pos2(x, y), area(), &icons);
        assert_eq!(at(20.0, 50.0), Some((Slot::LeftTop, Some(Tool::Project))));
        assert_eq!(at(20.0, 90.0), Some((Slot::LeftTop, None)));
        assert_eq!(at(20.0, 400.0), Some((Slot::LeftLow, None)));
        assert_eq!(at(20.0, 800.0), Some((Slot::BottomLeft, Some(Tool::Run))));
        assert_eq!(at(1060.0, 60.0), Some((Slot::RightTop, None)));
        assert_eq!(at(1060.0, 830.0), Some((Slot::BottomRight, None)));
        assert_eq!(at(900.0, 800.0), Some((Slot::BottomRight, None)));
        assert_eq!(at(100.0, 500.0), Some((Slot::LeftLow, None)));
        assert_eq!(at(540.0, 300.0), None);
    }
}
