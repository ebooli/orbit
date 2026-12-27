use std::fmt;

pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const SHIFT: u32 = 4;
pub const WIN: u32 = 8;

/// Modifier bits match RegisterHotKey; `vk` is a Windows virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

const NAMED: &[(&str, u32)] = &[
    ("Space", 0x20), ("Tab", 0x09), ("Enter", 0x0D), ("Backspace", 0x08), ("Insert", 0x2D), ("Delete", 0x2E),
    ("Home", 0x24), ("End", 0x23), ("PageUp", 0x21), ("PageDown", 0x22), ("Left", 0x25), ("Up", 0x26),
    ("Right", 0x27), ("Down", 0x28), ("Pause", 0x13), (";", 0xBA), ("=", 0xBB), (",", 0xBC), ("-", 0xBD),
    (".", 0xBE), ("/", 0xBF), ("`", 0xC0), ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
];

pub fn key_name(vk: u32) -> Option<String> {
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if (0x70..=0x87).contains(&vk) {
        return Some(format!("F{}", vk - 0x6F));
    }
    NAMED.iter().find(|n| n.1 == vk).map(|n| n.0.to_string())
}

impl Hotkey {
    pub fn parse(s: &str) -> Option<Hotkey> {
        let (mut mods, mut vk) = (0, None);
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "alt" => mods |= ALT,
                "ctrl" | "control" => mods |= CTRL,
                "shift" => mods |= SHIFT,
                "win" => mods |= WIN,
                p => {
                    let code = (0x08..=0xDE).find(|&c| key_name(c).is_some_and(|n| n.eq_ignore_ascii_case(p)))?;
                    if vk.replace(code).is_some() {
                        return None;
                    }
                }
            }
        }
        let hk = Hotkey { mods, vk: vk? };
        hk.is_safe().then_some(hk)
    }

    /// A shortcut must not swallow ordinary typing.
    pub fn is_safe(&self) -> bool {
        key_name(self.vk).is_some()
            && (self.mods & (ALT | CTRL | WIN) != 0 || (0x70..=0x87).contains(&self.vk))
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (bit, name) in [(CTRL, "Ctrl"), (WIN, "Win"), (ALT, "Alt"), (SHIFT, "Shift")] {
            if self.mods & bit != 0 {
                write!(f, "{name}+")?;
            }
        }
        write!(f, "{}", key_name(self.vk).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trips() {
        for s in ["Alt+Space", "Ctrl+Shift+K", "Win+Alt+F5", "F9", "Ctrl+;", "Ctrl+PageUp"] {
            assert_eq!(Hotkey::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(Hotkey::parse("control + alt + p").unwrap().to_string(), "Ctrl+Alt+P");
    }
    #[test]
    fn rejects_unsafe_or_broken() {
        for s in ["", "A", "Shift+A", "Ctrl", "Ctrl+A+B", "Ctrl+Nope", "Space"] {
            assert!(Hotkey::parse(s).is_none(), "{s}");
        }
    }
}
