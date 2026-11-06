//! What the person at `doppel view` types or clicks, from the terminal's VT input into agent desktop actions.
//! Keys come as characters and escape sequences; mouse reports as SGR (`ESC [ < b ; col ; row M`), asked for only
//! while control is on. Kept free of console calls so it can be tested.

use doppel_proto::{Action, Button};

/// Ctrl+] switches between watching and control (like telnet's escape key: apps rarely need it).
pub const TOGGLE: char = '\x1d';

#[derive(Debug, PartialEq)]
pub enum Event {
    Text(char),
    /// A chord in `doppel_proto::parse_chord` form.
    Key(String),
    Click { button: Button, col: u32, row: u32 },
    /// Wheel notches, positive = down (as the scroll tool).
    Wheel { dy: i32, col: u32, row: u32 },
    Toggle,
}

/// Parse what was read; an escape sequence cut off at the end is returned to be prepended to the next read.
pub fn parse(input: &str) -> (Vec<Event>, String) {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            TOGGLE => out.push(Event::Toggle),
            '\r' => out.push(Event::Key("enter".into())),
            '\n' => {}
            '\t' => out.push(Event::Key("tab".into())),
            '\x7f' | '\x08' => out.push(Event::Key("backspace".into())),
            '\x1b' => {
                match chars.get(i) {
                    None => out.push(Event::Key("esc".into())),
                    Some('[') => {
                        // CSI: parameters, then one final byte in @..~.
                        let start = i + 1;
                        let Some(end) = (start..chars.len()).find(|&j| ('@'..='~').contains(&chars[j])) else {
                            return (out, chars[i - 1..].iter().collect());
                        };
                        let params: String = chars[start..end].iter().collect();
                        out.extend(csi(&params, chars[end]));
                        i = end + 1;
                    }
                    Some('O') => {
                        // SS3: F1-F4, and arrows in application mode.
                        let Some(&f) = chars.get(i + 1) else { return (out, chars[i - 1..].iter().collect()) };
                        let name = match f {
                            'P' => "f1",
                            'Q' => "f2",
                            'R' => "f3",
                            'S' => "f4",
                            'A' => "up",
                            'B' => "down",
                            'C' => "right",
                            'D' => "left",
                            'H' => "home",
                            'F' => "end",
                            _ => "",
                        };
                        if !name.is_empty() {
                            out.push(Event::Key(name.into()));
                        }
                        i += 2;
                    }
                    Some(&next) => {
                        // Alt+key arrives as ESC then the key.
                        out.push(Event::Key(format!("alt+{}", key_name(next))));
                        i += 1;
                    }
                }
            }
            '\x01'..='\x1a' => out.push(Event::Key(format!("ctrl+{}", (b'a' + c as u8 - 1) as char))),
            c if !c.is_control() => out.push(Event::Text(c)),
            _ => {}
        }
    }
    (out, String::new())
}

fn key_name(c: char) -> String {
    match c {
        '\r' => "enter".into(),
        '\x7f' => "backspace".into(),
        _ => c.to_ascii_lowercase().to_string(),
    }
}

/// xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4).
fn with_mods(name: &str, m: Option<u32>) -> String {
    let bits = m.unwrap_or(1).saturating_sub(1);
    let mut s = String::new();
    if bits & 4 != 0 {
        s.push_str("ctrl+");
    }
    if bits & 2 != 0 {
        s.push_str("alt+");
    }
    if bits & 1 != 0 {
        s.push_str("shift+");
    }
    s + name
}

fn csi(params: &str, last: char) -> Option<Event> {
    if let Some(p) = params.strip_prefix('<') {
        // SGR mouse: b;col;row, M = press, m = release (ignored: a press is a whole click for the click tool).
        let n: Vec<u32> = p.split(';').filter_map(|x| x.parse().ok()).collect();
        let [b, col, row] = n[..] else { return None };
        if last != 'M' || b & 32 != 0 {
            return None; // release or motion
        }
        return match b & !(4 | 8 | 16) {
            0 => Some(Event::Click { button: Button::Left, col, row }),
            1 => Some(Event::Click { button: Button::Middle, col, row }),
            2 => Some(Event::Click { button: Button::Right, col, row }),
            64 => Some(Event::Wheel { dy: -1, col, row }),
            65 => Some(Event::Wheel { dy: 1, col, row }),
            _ => None,
        };
    }
    let nums: Vec<Option<u32>> = params.split(';').map(|x| x.parse().ok()).collect();
    let (first, m) = (nums.first().copied().flatten(), nums.get(1).copied().flatten());
    let name = match last {
        'A' => "up",
        'B' => "down",
        'C' => "right",
        'D' => "left",
        'H' => "home",
        'F' => "end",
        'Z' => return Some(Event::Key("shift+tab".into())),
        '~' => match first? {
            1 | 7 => "home",
            2 => "insert",
            3 => "delete",
            4 | 8 => "end",
            5 => "pageup",
            6 => "pagedown",
            15 => "f5",
            17 => "f6",
            18 => "f7",
            19 => "f8",
            20 => "f9",
            21 => "f10",
            23 => "f11",
            24 => "f12",
            _ => return None,
        },
        _ => return None, // focus reports and the like
    };
    Some(Event::Key(with_mods(name, m)))
}

/// Where the picture is and what it shows: cell size in pixels, the picture's size, the agent desktop's size.
#[derive(Clone, Copy)]
pub struct Geometry {
    pub cell: (u32, u32),
    pub picture: (u32, u32),
    pub screen: (u32, u32),
}

impl Geometry {
    /// Agent desktop pixel under the middle of a 1-based terminal cell, or None off the picture.
    pub fn desktop_point(&self, col: u32, row: u32) -> Option<(i32, i32)> {
        let px = (col.max(1) - 1) * self.cell.0 + self.cell.0 / 2;
        let py = (row.max(1) - 1) * self.cell.1 + self.cell.1 / 2;
        if px >= self.picture.0 || py >= self.picture.1 || self.picture.0 == 0 || self.picture.1 == 0 {
            return None;
        }
        let x = px as u64 * self.screen.0 as u64 / self.picture.0 as u64;
        let y = py as u64 * self.screen.1 as u64 / self.picture.1 as u64;
        Some((x as i32, y as i32))
    }
}

/// Events (toggles already taken out) to actions; runs of typed characters become one type_text.
pub fn to_actions(events: Vec<Event>, g: &Geometry) -> Vec<Action> {
    let mut out = Vec::new();
    for e in events {
        match e {
            Event::Text(c) => {
                if let Some(Action::TypeText { text }) = out.last_mut() {
                    text.push(c);
                } else {
                    out.push(Action::TypeText { text: c.to_string() });
                }
            }
            Event::Key(keys) => {
                if doppel_proto::parse_chord(&keys).is_ok() {
                    out.push(Action::Key { keys });
                }
            }
            Event::Click { button, col, row } => {
                if let Some((x, y)) = g.desktop_point(col, row) {
                    out.push(Action::Click { x, y, button, double: false });
                }
            }
            Event::Wheel { dy, col, row } => {
                if let Some((x, y)) = g.desktop_point(col, row) {
                    out.push(Action::Scroll { x, y, dy });
                }
            }
            Event::Toggle => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(s: &str) -> Vec<Event> {
        parse(s).0
    }

    #[test]
    fn text_and_control_keys() {
        assert_eq!(keys("hi\r"), [Event::Text('h'), Event::Text('i'), Event::Key("enter".into())]);
        assert_eq!(keys("\x7f\t\x01\x13"), [Event::Key("backspace".into()), Event::Key("tab".into()), Event::Key("ctrl+a".into()), Event::Key("ctrl+s".into())]);
        assert_eq!(keys("한😀"), [Event::Text('한'), Event::Text('😀')]);
        assert_eq!(keys("\x1d"), [Event::Toggle]);
    }

    #[test]
    fn escape_sequences() {
        assert_eq!(keys("\x1b[A\x1b[1;5C\x1b[3~\x1b[6~\x1b[Z"), [
            Event::Key("up".into()),
            Event::Key("ctrl+right".into()),
            Event::Key("delete".into()),
            Event::Key("pagedown".into()),
            Event::Key("shift+tab".into()),
        ]);
        assert_eq!(keys("\x1bOP\x1b[24~"), [Event::Key("f1".into()), Event::Key("f12".into())]);
        assert_eq!(keys("\x1b"), [Event::Key("esc".into())]);
        assert_eq!(keys("\x1bx"), [Event::Key("alt+x".into())]);
        assert_eq!(keys("\x1b[I\x1b[O"), []); // focus in/out
    }

    #[test]
    fn mouse_reports() {
        assert_eq!(keys("\x1b[<0;10;5M\x1b[<0;10;5m"), [Event::Click { button: Button::Left, col: 10, row: 5 }]);
        assert_eq!(keys("\x1b[<2;1;1M"), [Event::Click { button: Button::Right, col: 1, row: 1 }]);
        assert_eq!(keys("\x1b[<64;3;4M\x1b[<65;3;4M"), [Event::Wheel { dy: -1, col: 3, row: 4 }, Event::Wheel { dy: 1, col: 3, row: 4 }]);
        assert_eq!(keys("\x1b[<32;3;4M"), []); // motion
    }

    #[test]
    fn cut_off_sequence_is_kept() {
        let (ev, rest) = parse("a\x1b[<0;10");
        assert_eq!((ev, rest.as_str()), (vec![Event::Text('a')], "\x1b[<0;10"));
        let (ev, rest) = parse(&(rest + ";5M"));
        assert_eq!((ev, rest.as_str()), (vec![Event::Click { button: Button::Left, col: 10, row: 5 }], ""));
    }

    #[test]
    fn cells_map_to_desktop_pixels() {
        // 10x20 cells, a 960x600 picture of a 1920x1200 desktop.
        let g = Geometry { cell: (10, 20), picture: (960, 600), screen: (1920, 1200) };
        assert_eq!(g.desktop_point(1, 1), Some((10, 20)));
        assert_eq!(g.desktop_point(48, 15), Some((950, 580)));
        assert_eq!(g.desktop_point(97, 1), None); // right of the picture
        let acts = to_actions(keys("ab\x1b[<0;1;1M\rc"), &g);
        assert_eq!(acts, [
            Action::TypeText { text: "ab".into() },
            Action::Click { x: 10, y: 20, button: Button::Left, double: false },
            Action::Key { keys: "enter".into() },
            Action::TypeText { text: "c".into() },
        ]);
    }
}
