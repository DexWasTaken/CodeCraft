//! What keys, pasted text and the mouse send to the program in a terminal.

use alacritty_terminal::term::TermMode;

use crate::Spot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A letter or sign, without what Shift makes of it.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left = 0,
    Middle = 1,
    Right = 2,
    /// The mouse moves with no button held.
    None = 3,
    WheelUp = 64,
    WheelDown = 65,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Press,
    Release,
    Move,
}

/// The bytes for a key. `arrows` says that the program asked for the other kind of arrow keys.
pub fn key(key: Key, mods: Mods, arrows: bool) -> Vec<u8> {
    let held = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
    let letter = |end: char| match held {
        1 if arrows => format!("\x1bO{end}"),
        1 => format!("\x1b[{end}"),
        _ => format!("\x1b[1;{held}{end}"),
    };
    let number = |n: u8| if held == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{held}~") };
    let alt = if mods.alt { "\x1b" } else { "" };
    let text = match key {
        Key::Char(c) => return char_key(c, mods),
        // These look like Enter alone otherwise.
        Key::Enter if cfg!(windows) && (mods.shift || mods.ctrl) && !mods.alt => windows(13, 28, if mods.ctrl { 10 } else { 13 }, mods),
        // Once Windows got a key that way, it takes a plain Escape for the start of the next one.
        Key::Escape if cfg!(windows) && !mods.alt => windows(27, 1, 27, mods),
        Key::Enter => format!("{alt}\r"),
        Key::Tab if mods.shift => "\x1b[Z".to_owned(),
        Key::Tab => format!("{alt}\t"),
        Key::Backspace => format!("{alt}{}", if mods.ctrl { '\x08' } else { '\x7f' }),
        Key::Escape => format!("{alt}\x1b"),
        Key::Up => letter('A'),
        Key::Down => letter('B'),
        Key::Right => letter('C'),
        Key::Left => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::F(n @ 1..=4) if held == 1 => format!("\x1bO{}", char::from(b'O' + n)),
        Key::F(n @ 1..=4) => format!("\x1b[1;{held}{}", char::from(b'O' + n)),
        Key::F(5) => number(15),
        Key::F(n @ 6..=10) => number(n + 11),
        Key::F(n @ 11..=12) => number(n + 12),
        Key::F(_) => String::new(),
    };
    text.into_bytes()
}

/// A key pressed and let go of, the way Windows describes it: its two codes and the sign it types.
fn windows(key: u8, scan: u8, sign: u8, mods: Mods) -> String {
    let held = 16 * u8::from(mods.shift) + 8 * u8::from(mods.ctrl);
    let half = |down: u8| format!("\x1b[{key};{scan};{sign};{down};{held};1_");
    half(1) + &half(0)
}

/// A letter or sign with Ctrl or Alt. Without those it is typed text, which comes another way.
fn char_key(c: char, mods: Mods) -> Vec<u8> {
    match (mods.ctrl, mods.alt) {
        (true, false) => match c.to_ascii_lowercase() {
            // With Shift, these are for the app.
            c @ 'a'..='z' if !mods.shift => vec![c as u8 & 0x1f],
            ' ' | '2' | '@' => vec![0],
            '[' => vec![0x1b],
            '\\' => vec![0x1c],
            ']' => vec![0x1d],
            '6' | '^' => vec![0x1e],
            '/' | '-' | '_' => vec![0x1f],
            _ => Vec::new(),
        },
        (false, true) => {
            let c = if mods.shift { c.to_ascii_uppercase() } else { c };
            format!("\x1b{c}").into_bytes()
        }
        // Ctrl and Alt together are AltGr, which types.
        _ => Vec::new(),
    }
}

/// Pasted text. `whole` says that the program can tell it from typed text.
pub fn paste(text: &str, whole: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    // Text from anywhere must not press keys.
    let text: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
    if whole { format!("\x1b[200~{text}\x1b[201~") } else { text }.into_bytes()
}

/// What to tell the program about the mouse, when it wants to know.
pub fn mouse(button: Button, action: Action, at: Spot, mods: Mods, mode: TermMode) -> Vec<u8> {
    let wanted = match (action, button) {
        (Action::Move, Button::None) => TermMode::MOUSE_MOTION,
        (Action::Move, _) => TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG,
        _ => TermMode::MOUSE_MODE,
    };
    if !mode.intersects(wanted) {
        return Vec::new();
    }
    let held = 8 * u8::from(mods.alt) + 16 * u8::from(mods.ctrl);
    let code = button as u8 + held + if action == Action::Move { 32 } else { 0 };
    let (x, y) = (at.column + 1, at.row + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if action == Action::Release { 'm' } else { 'M' };
        return format!("\x1b[<{code};{x};{y}{end}").into_bytes();
    }
    let code = if action == Action::Release { 3 + held } else { code };
    match (u8::try_from(x + 32), u8::try_from(y + 32)) {
        (Ok(x), Ok(y)) => vec![0x1b, b'[', b'M', code + 32, x, y],
        // Further right or down than this can say.
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods {
        shift: false,
        alt: false,
        ctrl: false,
    };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const ALT: Mods = Mods { alt: true, ..NONE };
    const SHIFT: Mods = Mods { shift: true, ..NONE };

    #[test]
    fn keys_send_what_shells_expect() {
        let text = |k, mods| String::from_utf8(key(k, mods, false)).unwrap();
        assert_eq!(text(Key::Char('c'), CTRL), "\x03");
        assert_eq!(text(Key::Char('.'), ALT), "\x1b.");
        assert_eq!(text(Key::Char('c'), Mods { shift: true, ..CTRL }), "");
        // AltGr types a sign by itself.
        assert_eq!(text(Key::Char('q'), Mods { alt: true, ..CTRL }), "");
        assert_eq!(text(Key::Enter, NONE), "\r");
        assert_eq!(text(Key::Tab, SHIFT), "\x1b[Z");
        assert_eq!(text(Key::Up, NONE), "\x1b[A");
        assert_eq!(text(Key::Left, CTRL), "\x1b[1;5D");
        assert_eq!(text(Key::F(1), NONE), "\x1bOP");
        assert_eq!(text(Key::F(5), NONE), "\x1b[15~");
        assert_eq!(text(Key::F(12), SHIFT), "\x1b[24;2~");
        assert_eq!(key(Key::Up, NONE, true), b"\x1bOA");
    }

    #[test]
    fn pasted_text_presses_no_keys() {
        assert_eq!(paste("a\r\nb\nc\x1b[201~\x03", false), b"a\rb\rc[201~");
        assert_eq!(paste("a\x1b[201~b", true), b"\x1b[200~a[201~b\x1b[201~");
    }

    #[test]
    fn programs_hear_about_the_mouse_when_they_ask() {
        let at = Spot {
            row: 2,
            column: 4,
            right: false,
        };
        let clicks = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse(Button::Left, Action::Press, at, NONE, TermMode::empty()), b"");
        assert_eq!(mouse(Button::Left, Action::Press, at, NONE, clicks), b"\x1b[<0;5;3M");
        assert_eq!(mouse(Button::Right, Action::Release, at, CTRL, clicks), b"\x1b[<18;5;3m");
        assert_eq!(mouse(Button::Left, Action::Move, at, NONE, clicks), b"");
        assert_eq!(mouse(Button::Left, Action::Press, at, NONE, TermMode::MOUSE_REPORT_CLICK), b"\x1b[M %#");
    }
}
