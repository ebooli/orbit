use serde::{Deserialize, Serialize};

pub const ACCENTS: &[(&str, &str)] = &[
    ("Sodium", "#F0B45A"),
    ("Coral", "#F0836E"),
    ("Rose", "#E58BB1"),
    ("Iris", "#9A9BF0"),
    ("Glacier", "#6DB9EE"),
    ("Lagoon", "#5CC9B7"),
    ("Moss", "#A3C76D"),
    ("Silver", "#C3C9D6"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hotkey: String,
    pub accent: String,
    pub transparency: bool,
    pub animations: bool,
    /// None until the first run fills in the usual folders.
    pub folders: Option<Vec<String>>,
    pub sites: Vec<Site>,
    pub browser_bookmarks: bool,
    pub recent_files: bool,
    /// Start apps that a workspace needs but that are not running.
    pub launch_missing: bool,
    /// Reopen apps with the command line they had when the workspace was saved.
    pub reuse_arguments: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".into(),
            accent: ACCENTS[0].1.into(),
            transparency: true,
            animations: true,
            folders: None,
            sites: vec![],
            browser_bookmarks: true,
            recent_files: true,
            launch_missing: true,
            reuse_arguments: true,
        }
    }
}

/// `#RGB` or `#RRGGBB`, with or without the hash.
pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    if !h.is_ascii() || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let full = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => h.to_string(),
        _ => return None,
    };
    let v = u32::from_str_radix(&full, 16).ok()?;
    Some([(v >> 16 & 255) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0])
}

pub fn luminance(c: [f32; 3]) -> f32 {
    let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
}

/// Lightens an accent until it is legible on the dark panel, so any custom colour is usable.
pub fn legible_accent(mut c: [f32; 3]) -> [f32; 3] {
    while luminance(c) < 0.18 {
        c = c.map(|v| v + (1.0 - v) * 0.08);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors() {
        assert_eq!(parse_color("#fff"), Some([1.0; 3]));
        assert_eq!(parse_color("FF0000"), Some([1.0, 0.0, 0.0]));
        assert!(parse_color("#12").is_none() && parse_color("#ggg").is_none() && parse_color("ééé").is_none());
        assert!(luminance(legible_accent([0.0, 0.0, 0.2])) >= 0.18);
        for (_, c) in ACCENTS {
            let c = parse_color(c).unwrap();
            assert_eq!(legible_accent(c), c);
        }
    }
    #[test]
    fn old_or_partial_files_load() {
        let s: Settings = serde_json::from_str(r##"{"accent":"#112233","from_the_future":1}"##).unwrap();
        assert_eq!(s.hotkey, "Alt+Space");
        assert_eq!(s.accent, "#112233");
    }
}
