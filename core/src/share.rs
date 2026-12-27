//! Setups as small files that others can open. Nothing personal goes in, and nothing that
//! comes out is trusted: a setup can only name apps and websites, never a program to run.
use crate::config::parse_color;
use crate::model::*;
use crate::project::{is_url, Project};
use crate::sites::normalize_url;
use serde::{Deserialize, Serialize};

pub const EXTENSION: &str = "orbit";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 512 * 1024;
const MAX_WINDOWS: usize = 60;
const MAX_SITES: usize = 30;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Setup {
    orbit: u32,
    name: String,
    minimize_others: bool,
    routine: bool,
    screens: Vec<Screen>,
    windows: Vec<Window>,
    websites: Vec<String>,
    accent: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Screen {
    bounds: Rect,
    work: Rect,
    dpi: u32,
    primary: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Window {
    app: String,
    /// The program's file name, without where it is installed.
    program: String,
    store_id: Option<String>,
    class: String,
    rect: Rect,
    state: ShowState,
    screen: usize,
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or("")
}

/// Leaves out folders, documents, window titles, wallpaper, sound devices and hardware ids.
pub fn export(ws: &Workspace) -> Vec<u8> {
    let screens = ws.monitors.iter().map(|m| Screen { bounds: m.bounds, work: m.work, dpi: m.dpi, primary: m.primary }).collect();
    let windows = ws
        .windows
        .iter()
        // A File Explorer window is only a place on this PC.
        .filter(|w| w.folder.is_none())
        .map(|w| Window {
            // Store apps of unknown name are called after their title, which may be personal.
            app: if w.app.name == w.title { file_name(&w.app.exe).trim_end_matches(".exe").to_string() } else { w.app.name.clone() },
            program: file_name(&w.app.exe).into(),
            // Other ids can hold a path or the name of a browser profile.
            store_id: w.app.aumid.clone().filter(|a| a.contains('!') && !a.contains('\\')),
            class: crate::matching::stable_class(&w.class).into(),
            rect: w.rect,
            state: w.state,
            screen: w.monitor,
        })
        .collect();
    let websites = ws.project.open.iter().filter(|o| is_url(o)).cloned().collect();
    let s = Setup { orbit: VERSION, name: ws.name.clone(), minimize_others: ws.minimize_others, routine: ws.routine, screens, windows, websites, accent: ws.project.accent.clone() };
    serde_json::to_vec_pretty(&s).unwrap_or_default()
}

fn clean(s: &str, max: usize) -> String {
    let s: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(max).collect();
    s.trim().to_string()
}

fn sane(r: Rect) -> Option<Rect> {
    let ok = [r.left, r.top, r.right, r.bottom].iter().all(|v| (-100_000..=100_000).contains(v));
    (ok && r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Reads a setup someone sent. The error says what is wrong in words for the person.
pub fn import(bytes: &[u8]) -> Result<Workspace, String> {
    let bad = || "This file is not an Orbit setup, or it is damaged.".to_string();
    if bytes.len() > MAX_BYTES {
        return Err(bad());
    }
    let s: Setup = serde_json::from_slice(bytes).map_err(|_| bad())?;
    if s.orbit == 0 {
        return Err(bad());
    }
    if s.orbit > VERSION {
        return Err("This setup was made with a newer Orbit. Update Orbit to use it.".into());
    }
    let monitors: Vec<Monitor> = s
        .screens
        .into_iter()
        .take(16)
        .map(|m| Some(Monitor { bounds: sane(m.bounds)?, work: sane(m.work)?, dpi: m.dpi.clamp(48, 960), primary: m.primary, ..Default::default() }))
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    let windows: Vec<SavedWindow> = s
        .windows
        .into_iter()
        .take(MAX_WINDOWS)
        .filter_map(|w| {
            let program = file_name(&w.program);
            let exe = if program.to_lowercase().ends_with(".exe") && !program.contains(':') { clean(program, 120) } else { String::new() };
            let aumid = w.store_id.map(|a| clean(&a, 200)).filter(|a| a.contains('!') && !a.contains(['\\', '/']));
            let name = clean(&w.app, 80);
            let app = AppRef { name: if name.is_empty() { exe.clone() } else { name }, exe, aumid };
            let known = !app.exe.is_empty() || app.aumid.is_some();
            (known && w.screen < monitors.len()).then_some(())?;
            Some(SavedWindow { app, class: clean(&w.class, 200), rect: sane(w.rect)?, state: w.state, monitor: w.screen, ..Default::default() })
        })
        .collect();
    let mut project = Project { accent: s.accent.filter(|a| parse_color(a).is_some()), ..Default::default() };
    for u in s.websites.iter().filter(|u| is_url(u)).take(MAX_SITES).filter_map(|u| normalize_url(u)) {
        project.add(&u);
    }
    if windows.is_empty() && project.open.is_empty() {
        return Err("This setup has no apps or websites in it.".into());
    }
    let name = Some(clean(&s.name, 60)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Shared setup".into());
    Ok(Workspace { name, monitors, windows, minimize_others: s.minimize_others, routine: s.routine, project, ..Default::default() })
}

/// A file name for a setup that Windows accepts.
pub fn suggested_name(ws: &Workspace) -> String {
    let n: String = ws.name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).take(60).collect();
    let n = n.trim_matches([' ', '.']);
    format!("{}.{EXTENSION}", if n.is_empty() { "Setup" } else { n })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Sound;

    fn setup() -> Workspace {
        let r = Rect::new(0, 0, 1920, 1080);
        let win = |name: &str, exe: &str| SavedWindow {
            app: AppRef { name: name.into(), exe: exe.into(), aumid: None },
            args: r"C:\Users\sam\secret.txt".into(),
            title: "secret.txt - Editor".into(),
            class: "Editor".into(),
            rect: Rect::new(10, 10, 500, 500),
            ..Default::default()
        };
        let mut folder = win("File Explorer", r"C:\Windows\explorer.exe");
        folder.folder = Some(r"C:\Users\sam".into());
        let mut custom = win("Browser", r"C:\Users\sam\b\browser.exe");
        custom.app.aumid = Some(r"Browser.sam.Profile".into());
        Workspace {
            name: "Edit: night".into(),
            id: "x".into(),
            monitors: vec![Monitor { id: r"\\?\DISPLAY#SERIAL".into(), device: r"\\.\DISPLAY1".into(), bounds: r, work: r, dpi: 96, primary: true }],
            windows: vec![win("Editor", r"C:\Users\sam\apps\editor.exe"), folder, custom],
            project: Project {
                open: vec![r"C:\Users\sam\plan.docx".into(), "https://example.com/a".into()],
                wallpaper: Some(r"C:\Users\sam\me.jpg".into()),
                accent: Some("#112233".into()),
                sound: Some(Sound { id: "{sam}".into(), name: "Sam's headphones".into() }),
            },
            ..Default::default()
        }
    }

    #[test]
    fn nothing_personal_leaves() {
        let text = String::from_utf8(export(&setup())).unwrap().to_lowercase();
        for word in ["sam", "secret", "serial", "display", "users", "plan.docx", "explorer"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
        let back = import(text.as_bytes()).unwrap();
        assert_eq!(back.windows.len(), 2);
        assert_eq!((back.windows[0].app.exe.as_str(), back.windows[0].rect), ("editor.exe", Rect::new(10, 10, 500, 500)));
        assert_eq!(back.project.open, ["https://example.com/a"]);
        assert_eq!(back.project.accent.as_deref(), Some("#112233"));
        assert_eq!(suggested_name(&setup()), "Edit- night.orbit");
    }

    #[test]
    fn hostile_files_are_harmless() {
        for junk in ["", "[]", "{}", r#"{"orbit":1}"#, r#"{"orbit":1,"windows":7}"#, r#"{"orbit":9,"websites":["https://a.com"]}"#] {
            assert!(import(junk.as_bytes()).is_err(), "{junk}");
        }
        let screen = r#"{"bounds":{"left":0,"top":0,"right":100,"bottom":100},"work":{"left":0,"top":0,"right":100,"bottom":100},"dpi":0}"#;
        let win = |program: &str, right: i64, screen: u32| {
            format!(r#"{{"app":"A\u202e\u0007b","program":{},"screen":{screen},"rect":{{"left":0,"top":0,"right":{right},"bottom":9}}}}"#, serde_json::to_string(program).unwrap())
        };
        let file = format!(
            r#"{{"orbit":1,"name":"\n","screens":[{screen}],"windows":[{},{},{},{},{}],"websites":["file:///c:/x.exe","C:\\x.exe","javascript:alert(1)","https://ok.com"],"accent":"red"}}"#,
            win(r"\\evil\share\run.exe", 9, 0),
            win("script.bat", 9, 0),
            win("a.exe", 9, 5),
            win("a.exe", 2_000_000_000, 0),
            win("a.txt:b.exe", 9, 0),
        );
        let w = import(file.as_bytes()).unwrap();
        assert_eq!(w.windows.len(), 1);
        assert_eq!((w.windows[0].app.exe.as_str(), w.windows[0].app.name.as_str()), ("run.exe", "Ab"));
        assert!(w.windows[0].args.is_empty() && w.windows[0].folder.is_none());
        assert_eq!((w.project.open.len(), w.project.accent, w.name.as_str()), (1, None, "Shared setup"));
        assert_eq!(w.monitors[0].dpi, 48);
    }
}
