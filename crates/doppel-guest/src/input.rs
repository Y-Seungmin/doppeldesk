//! Mouse and keyboard input inside the guest. Never run this on the host: it drives the real cursor and keyboard.

use doppel_proto::{Button, Key, parse_chord};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    GetKeyState, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, SetCursorPos};

fn send_all(inputs: &[INPUT]) -> windows::core::Result<()> {
    if unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } as usize != inputs.len() {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

fn send(flags: MOUSE_EVENT_FLAGS) -> windows::core::Result<()> {
    send_all(&[mouse(flags, 0)])
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, mouseData: data as u32, ..Default::default() } } }
}

fn kbd(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn vk_event(k: Key, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(k.vk as u32, MAPVK_VK_TO_VSC) } as u16; // some apps read the scan code
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if k.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    kbd(k.vk, scan, flags)
}

/// Press a chord such as "ctrl+s": keys down in order, then up in reverse.
pub fn key(chord: &str) -> Result<(), String> {
    let keys = parse_chord(chord)?;
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| vk_event(k, false)).collect();
    inputs.extend(keys.iter().rev().map(|&k| vk_event(k, true)));
    send_all(&inputs).map_err(|e| e.to_string())
}

/// Type text as Unicode key events, so any layout or language works (in a console, as real keys where the layout has
/// them: see console_in_front). Newline and tab are sent as the real keys
/// (many controls ignore a Unicode U+000A), and CR is dropped so "\r\n" gives one Enter.
pub fn type_text(text: &str) -> Result<(), String> {
    const ENTER: Key = Key { vk: 0x0D, extended: false };
    const TAB: Key = Key { vk: 0x09, extended: false };
    let console = console_in_front();
    let mut inputs = Vec::new();
    for c in text.chars() {
        match c {
            '\r' => {}
            '\n' | '\t' => {
                let k = if c == '\n' { ENTER } else { TAB };
                inputs.extend([vk_event(k, false), vk_event(k, true)]);
            }
            _ if console => match layout_key(c) {
                Some((vk, shift)) => {
                    const SHIFT: Key = Key { vk: 0x10, extended: false };
                    let k = Key { vk, extended: false };
                    if shift {
                        inputs.push(vk_event(SHIFT, false));
                    }
                    inputs.extend([vk_event(k, false), vk_event(k, true)]);
                    if shift {
                        inputs.push(vk_event(SHIFT, true));
                    }
                }
                None => push_unicode(&mut inputs, c),
            },
            _ => push_unicode(&mut inputs, c),
        }
    }
    // Small batches with a pause, so slow apps keep up instead of dropping characters.
    for batch in inputs.chunks(64) {
        send_all(batch).map_err(|e| e.to_string())?;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(())
}

fn push_unicode(inputs: &mut Vec<INPUT>, c: char) {
    let mut units = [0u16; 2];
    for &u in c.encode_utf16(&mut units).iter() {
        inputs.push(kbd(0, u, KEYEVENTF_UNICODE));
        inputs.push(kbd(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
}

/// A console window in front. PowerShell's line editor (PSReadLine) drops Unicode key events (VK_PACKET), so
/// there text goes in as the layout's real keys where it can.
fn console_in_front() -> bool {
    let mut name = [0u16; 32];
    let n = unsafe { GetClassNameW(GetForegroundWindow(), &mut name) } as usize;
    String::from_utf16_lossy(&name[..n]) == "ConsoleWindowClass"
}

/// The key and Shift state that type `c` on the current layout, or None if it needs Ctrl/Alt or is not on it.
fn layout_key(c: char) -> Option<(u16, bool)> {
    let mut units = [0u16; 2];
    let [u] = c.encode_utf16(&mut units) else { return None };
    let caps = unsafe { GetKeyState(0x14) } & 1 != 0;
    plan_key(unsafe { VkKeyScanW(*u) }, caps && c.is_ascii_alphabetic())
}

/// VkKeyScanW's answer to (vk, shift): -1 is "not on the layout", modifier bits above Shift need Ctrl/Alt.
/// Caps Lock flips Shift for letters.
fn plan_key(scan: i16, caps_letter: bool) -> Option<(u16, bool)> {
    if scan == -1 || (scan >> 8) & !1 != 0 {
        return None;
    }
    Some(((scan & 0xff) as u16, ((scan >> 8) & 1 != 0) ^ caps_letter))
}

/// Steps a drag moves in, 10 ms apart: enough for apps that only start dragging past a threshold.
pub const DRAG_STEPS: i32 = 20;

/// Step `i` of `steps` on the way from `a` to `b`. (The numbers are an agent's: far apart, their difference is
/// none an i32 holds.)
pub fn along(a: i32, b: i32, i: i32, steps: i32) -> i32 {
    (a as i64 + (b as i64 - a as i64) * i as i64 / steps.max(1) as i64) as i32
}

/// Press, move the real cursor in steps, release.
pub fn drag(from: (i32, i32), to: (i32, i32), button: Button) -> windows::core::Result<()> {
    let (down, up) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    unsafe { SetCursorPos(from.0, from.1)? };
    send(down)?;
    for i in 1..=DRAG_STEPS {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let (x, y) = (along(from.0, to.0, i, DRAG_STEPS), along(from.1, to.1, i, DRAG_STEPS));
        unsafe { SetCursorPos(x, y)? };
    }
    std::thread::sleep(std::time::Duration::from_millis(40));
    send(up)
}

/// Wheel at (x, y), one WHEEL_DELTA (120) event per notch like a real wheel: controls such as the Edit box scroll
/// at most a page per event, so one big delta would be cut short. Positive `dy` scrolls down (negative delta).
pub fn scroll(x: i32, y: i32, dy: i32) -> windows::core::Result<()> {
    unsafe { SetCursorPos(x, y)? };
    let notch = if dy > 0 { -120 } else { 120 };
    for _ in 0..dy.unsigned_abs().min(100) {
        send_all(&[mouse(MOUSEEVENTF_WHEEL, notch)])?;
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

/// Click at screen pixel (x, y). Press and release are 40 ms apart, as in the PowerShell spike, so slow apps
/// see the press; a double click repeats it 60 ms later, well inside the default 500 ms double-click time.
pub fn click(x: i32, y: i32, button: Button, double: bool) -> windows::core::Result<()> {
    let (down, up) = match button {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    unsafe { SetCursorPos(x, y)? };
    // An app can hold the cursor in a rectangle (ClipCursor): then the press would land somewhere else.
    let mut at = windows::Win32::Foundation::POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut at)? };
    if (at.x, at.y) != (x, y) {
        return Err(windows::core::Error::new(
            windows::Win32::Foundation::E_FAIL,
            format!("nothing was clicked: the pointer cannot reach {x},{y} (an app holds it in an area; it stopped at {},{})", at.x, at.y),
        ));
    }
    for i in 0..if double { 2 } else { 1 } {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        send(down)?;
        std::thread::sleep(std::time::Duration::from_millis(40));
        send(up)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::plan_key;

    #[test]
    fn the_steps_of_a_drag_do_not_overflow() {
        use super::along;
        assert_eq!((along(100, 300, 5, 20), along(100, 300, 20, 20), along(300, 100, 10, 20)), (150, 300, 200));
        assert_eq!((along(300, i32::MIN, 20, 20), along(i32::MIN, i32::MAX, 10, 20)), (i32::MIN, -1));
    }

    #[test]
    fn plans_layout_keys() {
        assert_eq!(plan_key(0x41, false), Some((0x41, false))); // a
        assert_eq!(plan_key(0x141, false), Some((0x41, true))); // A
        assert_eq!(plan_key(0x41, true), Some((0x41, true))); // a with Caps Lock on needs Shift
        assert_eq!(plan_key(0x131, false), Some((0x31, true))); // !
        assert_eq!(plan_key(0x631, false), None); // needs Ctrl+Alt (AltGr)
        assert_eq!(plan_key(-1, false), None);
    }
}
