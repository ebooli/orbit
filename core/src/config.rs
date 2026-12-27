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

/// The least solid a window may be and still keep text readable over any wallpaper.
pub const MIN_OPACITY: f32 = 0.7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Glass,
    Soft,
    Liquid,
    #[default]
    #[serde(other)]
    Classic,
}

impl Style {
    pub const LIST: [(Style, &'static str); 4] = [(Style::Classic, "Classic"), (Style::Glass, "Glass"), (Style::Soft, "Soft"), (Style::Liquid, "Liquid glass")];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Light,
    /// Follow the Windows setting.
    System,
    #[default]
    #[serde(other)]
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    Compact,
    Roomy,
    #[default]
    #[serde(other)]
    Regular,
}

impl Spacing {
    /// Height of a palette row, and how many fit.
    pub fn rows(self) -> (f32, usize) {
        match self {
            Spacing::Compact => (44.0, 9),
            Spacing::Regular => (50.0, 8),
            Spacing::Roomy => (57.0, 7),
        }
    }
}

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
    pub style: Style,
    pub mode: Mode,
    /// How solid the background is when transparency is on.
    pub opacity: f32,
    /// 0 is square, 1 is normal, 2 is very round.
    pub corners: f32,
    /// Size of everything, 1 is normal.
    pub zoom: f32,
    pub spacing: Spacing,
    /// Animation speed, 1 is normal.
    pub motion: f32,
    /// Open the palette in the middle of the screen rather than the upper third.
    pub centered: bool,
    pub transparency: bool,
    pub animations: bool,
    /// None until the first run fills in the usual folders.
    pub folders: Option<Vec<String>>,
    pub sites: Vec<Site>,
    pub browser_bookmarks: bool,
    pub recent_files: bool,
    /// Remember window layouts for a week.
    pub time_machine: bool,
    /// The AI helper. Nothing is ever sent while this is off.
    pub ai: bool,
    pub ai_model: crate::ai::Model,
    /// Send window titles along with questions.
    pub ai_titles: bool,
    /// Start apps that a workspace needs but that are not running.
    pub launch_missing: bool,
    /// Reopen apps with the command line they had when the workspace was saved.
    pub reuse_arguments: bool,
}

impl Settings {
    pub fn reset_appearance(&mut self) {
        let d = Settings::default();
        *self = Settings {
            hotkey: std::mem::take(&mut self.hotkey),
            folders: self.folders.take(),
            sites: std::mem::take(&mut self.sites),
            browser_bookmarks: self.browser_bookmarks,
            recent_files: self.recent_files,
            launch_missing: self.launch_missing,
            reuse_arguments: self.reuse_arguments,
            time_machine: self.time_machine,
            ai: self.ai,
            ai_model: self.ai_model,
            ai_titles: self.ai_titles,
            ..d
        };
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".into(),
            accent: ACCENTS[0].1.into(),
            style: Style::Classic,
            mode: Mode::Dark,
            opacity: 0.8,
            corners: 1.0,
            zoom: 1.0,
            spacing: Spacing::Regular,
            motion: 1.0,
            centered: false,
            transparency: true,
            animations: true,
            folders: None,
            sites: vec![],
            browser_bookmarks: true,
            recent_files: true,
            time_machine: true,
            ai: false,
            ai_model: Default::default(),
            ai_titles: false,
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

/// Shifts an accent until it is legible on the background, so any custom colour is usable.
pub fn legible_accent(mut c: [f32; 3], on_light: bool) -> [f32; 3] {
    while on_light && luminance(c) > 0.2 {
        c = c.map(|v| v * 0.94);
    }
    while !on_light && luminance(c) < 0.18 {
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
        assert!(luminance(legible_accent([0.0, 0.0, 0.2], false)) >= 0.18);
        assert!(luminance(legible_accent([1.0, 1.0, 0.4], true)) <= 0.2);
        for (_, c) in ACCENTS {
            let c = parse_color(c).unwrap();
            assert_eq!(legible_accent(c, false), c);
        }
    }
    #[test]
    fn old_or_partial_files_load() {
        let s: Settings = serde_json::from_str(r##"{"accent":"#112233","style":"holographic","mode":"light","from_the_future":1}"##).unwrap();
        assert_eq!(s.hotkey, "Alt+Space");
        assert_eq!(s.accent, "#112233");
        assert_eq!((s.style, s.mode), (Style::Classic, Mode::Light));
    }
}
