/// A key with modifiers, written like `Ctrl+Shift+F9`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows virtual key code.
    pub key: u32,
}

const NAMED: [(&str, u32); 11] = [
    ("Insert", 0x2d),
    ("Delete", 0x2e),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Up", 0x26),
    ("Down", 0x28),
    ("Left", 0x25),
    ("Right", 0x27),
    ("Pause", 0x13),
];

impl Hotkey {
    pub fn parse(text: &str) -> Option<Self> {
        let mut out = Self::default();
        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => out.ctrl = true,
                "alt" => out.alt = true,
                "shift" => out.shift = true,
                _ if out.key != 0 => return None,
                _ => out.key = Self::key(part)?,
            }
        }
        // A bare letter would be taken away from every other program.
        let safe = out.ctrl || out.alt || (0x70..=0x87).contains(&out.key) || out.key == 0x13;
        (out.key != 0 && safe).then_some(out)
    }

    fn key(name: &str) -> Option<u32> {
        if let Some((_, code)) = NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Some(*code);
        }
        match name.as_bytes() {
            [c] if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u32),
            // Windows keeps F12 for debuggers.
            [b'F' | b'f', rest @ ..] => std::str::from_utf8(rest)
                .ok()?
                .parse()
                .ok()
                .filter(|n| (1..=24).contains(n) && *n != 12)
                .map(|n: u32| 0x6f + n),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        let key = |ctrl, alt, shift, key| {
            Some(Hotkey {
                ctrl,
                alt,
                shift,
                key,
            })
        };
        assert_eq!(Hotkey::parse("Alt+F10"), key(false, true, false, 0x79));
        assert_eq!(
            Hotkey::parse("ctrl + shift + s"),
            key(true, false, true, 0x53)
        );
        assert_eq!(Hotkey::parse("F9"), key(false, false, false, 0x78));
        for bad in [
            "", "S", "Shift+S", "Alt", "Ctrl+A+B", "F12", "F25", "Alt+?", "Fé",
        ] {
            assert_eq!(Hotkey::parse(bad), None, "{bad}");
        }
    }
}
