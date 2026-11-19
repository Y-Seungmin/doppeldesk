//! Keys pressed in the `doppel watch` window, while the person has control, as chords for the agent desktop.

/// The chord for a key-down (virtual key `vk` with the modifiers held), or None when the key is better sent as the
/// character it types (letters, digits, punctuation without ctrl or alt: those come as WM_CHAR).
pub fn chord(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<String> {
    let name: String = match vk {
        0x08 => "backspace".into(),
        0x09 => "tab".into(),
        0x0D => "enter".into(),
        0x1B => "esc".into(),
        0x20 if ctrl || alt => "space".into(),
        0x21 => "pageup".into(),
        0x22 => "pagedown".into(),
        0x23 => "end".into(),
        0x24 => "home".into(),
        0x25 => "left".into(),
        0x26 => "up".into(),
        0x27 => "right".into(),
        0x28 => "down".into(),
        0x2D => "insert".into(),
        0x2E => "delete".into(),
        0x70..=0x7B => format!("f{}", vk - 0x6F),
        // Letters and digits as chords only with ctrl or alt (ctrl+s, alt+f); plain ones type as characters.
        0x30..=0x39 | 0x41..=0x5A if ctrl || alt => char::from(vk as u8).to_ascii_lowercase().to_string(),
        _ => return None,
    };
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl".to_string());
    }
    if alt {
        parts.push("alt".to_string());
    }
    // Shift matters for keys that type nothing (shift+tab, shift+arrows); with a letter it is part of the chord too.
    if shift {
        parts.push("shift".to_string());
    }
    parts.push(name);
    let c = parts.join("+");
    doppel_proto::parse_chord(&c).ok().map(|_| c)
}

#[cfg(test)]
mod tests {
    use super::chord;

    #[test]
    fn keys_become_chords_the_guest_understands() {
        assert_eq!(chord(0x0D, false, false, false).as_deref(), Some("enter"));
        assert_eq!(chord(0x09, false, true, false).as_deref(), Some("shift+tab"));
        assert_eq!(chord(0x53, true, false, false).as_deref(), Some("ctrl+s"));
        assert_eq!(chord(0x73, false, false, true).as_deref(), Some("alt+f4"));
        assert_eq!(chord(0x5A, true, true, false).as_deref(), Some("ctrl+shift+z"));
        assert_eq!(chord(0x25, false, false, false).as_deref(), Some("left"));
        assert_eq!(chord(0x41, false, false, false), None); // plain "a" types as a character
        assert_eq!(chord(0x20, false, false, false), None); // so does a plain space
        assert_eq!(chord(0x10, false, true, false), None); // shift alone
    }
}
