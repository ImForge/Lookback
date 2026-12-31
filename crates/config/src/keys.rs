//! The keys that people talk with.

/// Each name with the number that Windows gives the key.
const NAMED: [(&str, u16); 31] = [
    ("Ctrl", 0x11),
    ("Shift", 0x10),
    ("Alt", 0x12),
    ("Space", 0x20),
    ("Tab", 0x09),
    ("Caps Lock", 0x14),
    ("Enter", 0x0D),
    ("Backspace", 0x08),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Middle mouse button", 0x04),
    ("Mouse button 4", 0x05),
    ("Mouse button 5", 0x06),
    ("Semicolon", 0xBA),
    ("Equals", 0xBB),
    ("Comma", 0xBC),
    ("Minus", 0xBD),
    ("Period", 0xBE),
    ("Slash", 0xBF),
    ("Backtick", 0xC0),
    ("OpenBracket", 0xDB),
    ("Backslash", 0xDC),
    ("CloseBracket", 0xDD),
];

/// The number that Windows gives the key with this name, such as `V` or
/// `Mouse button 4`.
pub fn talk_key(name: &str) -> Option<u16> {
    if let [letter] = name.as_bytes()
        && letter.is_ascii_alphanumeric()
    {
        return Some(letter.to_ascii_uppercase().into());
    }
    if let Some(number) = name.strip_prefix(['F', 'f'])
        && let Ok(number @ 1..=24) = number.parse::<u16>()
    {
        return Some(0x6F + number);
    }
    let named = |(known, _): &&(&str, u16)| known.eq_ignore_ascii_case(name);
    NAMED.iter().find(named).map(|(_, number)| *number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_keys_and_mouse_buttons() {
        assert_eq!(talk_key("V"), Some(0x56));
        assert_eq!(talk_key("v"), Some(0x56));
        assert_eq!(talk_key("7"), Some(0x37));
        assert_eq!(talk_key("F1"), Some(0x70));
        assert_eq!(talk_key("F24"), Some(0x87));
        assert_eq!(talk_key("mouse button 5"), Some(0x06));
        for unknown in ["", "F0", "F25", "Left mouse button", "é"] {
            assert_eq!(talk_key(unknown), None, "{unknown}");
        }
    }
}
