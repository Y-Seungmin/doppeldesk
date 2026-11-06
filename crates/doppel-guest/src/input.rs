//! Mouse and keyboard input inside the guest. Never run this on the host: it drives the real cursor and keyboard.

use doppel_proto::{Button, Key, parse_chord};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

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

/// Type text as Unicode key events, so any layout or language works. Newline and tab are sent as the real keys
/// (many controls ignore a Unicode U+000A), and CR is dropped so "\r\n" gives one Enter.
pub fn type_text(text: &str) -> Result<(), String> {
    const ENTER: Key = Key { vk: 0x0D, extended: false };
    const TAB: Key = Key { vk: 0x09, extended: false };
    let mut inputs = Vec::new();
    for c in text.chars() {
        match c {
            '\r' => {}
            '\n' | '\t' => {
                let k = if c == '\n' { ENTER } else { TAB };
                inputs.extend([vk_event(k, false), vk_event(k, true)]);
            }
            _ => {
                let mut units = [0u16; 2];
                for &u in c.encode_utf16(&mut units).iter() {
                    inputs.push(kbd(0, u, KEYEVENTF_UNICODE));
                    inputs.push(kbd(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
            }
        }
    }
    // Small batches with a pause, so slow apps keep up instead of dropping characters.
    for batch in inputs.chunks(64) {
        send_all(batch).map_err(|e| e.to_string())?;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(())
}

/// Steps a drag moves in, 10 ms apart: enough for apps that only start dragging past a threshold.
pub const DRAG_STEPS: i32 = 20;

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
        let (x, y) = (from.0 + (to.0 - from.0) * i / DRAG_STEPS, from.1 + (to.1 - from.1) * i / DRAG_STEPS);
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
