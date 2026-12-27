//! Pairs saved windows with windows that are open now.
use crate::model::{AppRef, SavedWindow};

#[derive(Clone, Debug, Default)]
pub struct RunningWindow {
    pub hwnd: isize,
    pub app: AppRef,
    pub class: String,
    pub title: String,
    pub folder: Option<String>,
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn same_app(a: &AppRef, b: &AppRef) -> bool {
    // Store apps all live in ApplicationFrameHost.exe, so an equal id settles it.
    if let (Some(x), Some(y)) = (&a.aumid, &b.aumid) {
        if x.eq_ignore_ascii_case(y) {
            return true;
        }
    }
    // Store apps and installed web apps share a host program, so for them only the id counts.
    let own_id = |a: &AppRef| a.aumid.as_ref().is_some_and(|i| i.contains('!') || i.contains("_crx_"));
    if own_id(a) || own_id(b) {
        return false;
    }
    let (x, y) = (file_name(&a.exe), file_name(&b.exe));
    if x.is_empty() || x.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        return false;
    }
    // Compare the file name only: many apps move to a new versioned folder on each update.
    x.eq_ignore_ascii_case(y)
}

/// Removes the parts of a class name that change on every run (WPF and Windows Forms).
pub fn stable_class(class: &str) -> &str {
    if class.starts_with("HwndWrapper[") {
        return class.split(';').next().unwrap_or(class);
    }
    if class.starts_with("WindowsForms10.") {
        return class.split(".app.").next().unwrap_or(class);
    }
    class
}

pub fn same_class(a: &str, b: &str) -> bool {
    stable_class(a) == stable_class(b)
}

fn title_score(a: &str, b: &str) -> i32 {
    if a == b {
        return 60;
    }
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(|w| w.to_lowercase()).collect()
    };
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0;
    }
    let shared = wa.iter().filter(|w| wb.contains(w)).count();
    (40 * shared / wa.len().max(wb.len())) as i32
}

/// None when the windows cannot stand in for each other.
pub fn score(saved: &SavedWindow, now: &RunningWindow) -> Option<i32> {
    if !same_app(&saved.app, &now.app) {
        return None;
    }
    let mut s = 10;
    if let Some(folder) = &saved.folder {
        // A different Explorer folder is a different window; opening the right one is better.
        if !now.folder.as_ref().is_some_and(|f| f.eq_ignore_ascii_case(folder)) {
            return None;
        }
        s += 60;
    }
    if same_class(&saved.class, &now.class) {
        s += 30;
    }
    Some(s + title_score(&saved.title, &now.title))
}

/// Best one-to-one assignment, highest scores first. Returns an index into `running` per saved window.
pub fn assign(saved: &[SavedWindow], running: &[RunningWindow]) -> Vec<Option<usize>> {
    let mut pairs = Vec::new();
    for (i, s) in saved.iter().enumerate() {
        for (j, r) in running.iter().enumerate() {
            if let Some(v) = score(s, r) {
                pairs.push((v, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out = vec![None; saved.len()];
    let mut used = vec![false; running.len()];
    for (_, i, j) in pairs {
        if out[i].is_none() && !used[j] {
            out[i] = Some(j);
            used[j] = true;
        }
    }
    out
}

/// The part of a command line worth repeating when an app is reopened.
///
/// Flags that make a program start hidden, belong to a helper process, or carry credentials are
/// not saved: the first two would stop its window from appearing, and the last must not be
/// written to disk.
pub fn reusable_args(command_line: &str) -> String {
    let s = command_line.trim_start();
    let rest = if let Some(q) = s.strip_prefix('"') {
        q.split_once('"').map_or("", |x| x.1)
    } else {
        s.split_once(char::is_whitespace).map_or("", |x| x.1)
    };
    let rest = rest.trim();
    let low = rest.to_ascii_lowercase();
    const HIDDEN: &[&str] = &[
        "-embedding", "/factory", "--type=", "hidden", "minimized", "minimised", "autostart", "autorun", "background",
        "startup", "no-startup-window", "silent", "systray", "--tray", "/tray",
    ];
    const SECRET: &[&str] = &["password", "passwd", "secret", "token", "apikey", "api-key", "api_key", "auth", "://", "bearer", "credential"];
    if low.split_whitespace().any(|w| (w.starts_with('-') || w.starts_with('/')) && HIDDEN.iter().any(|h| w.contains(h)))
        || SECRET.iter().any(|h| low.contains(h))
        || rest.len() > 2000
    {
        return String::new();
    }
    rest.to_string()
}

#[cfg(test)]
mod arg_tests {
    use super::reusable_args as a;
    #[test]
    fn keeps_documents_and_drops_the_rest() {
        assert_eq!(a(r#""C:\Program Files\x.exe" "C:\my file.txt""#), r#""C:\my file.txt""#);
        assert_eq!(a(r"C:\x.exe notes.txt"), "notes.txt");
        assert_eq!(a(r"C:\x.exe"), "");
        assert_eq!(a(r#""C:\x.exe" --hidden"#), "");
        assert_eq!(a(r"explorer.exe /factory,{75} -Embedding"), "");
        assert_eq!(a(r"C:\ssh.exe --token=abc"), "");
        assert_eq!(a(r"C:\x.exe C:\startup\plan.txt"), r"C:\startup\plan.txt");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(exe: &str, aumid: Option<&str>) -> AppRef {
        AppRef { name: exe.into(), exe: exe.into(), aumid: aumid.map(Into::into) }
    }
    fn saved(exe: &str, title: &str) -> SavedWindow {
        SavedWindow { app: app(exe, None), title: title.into(), class: "C".into(), ..Default::default() }
    }
    fn run(exe: &str, title: &str) -> RunningWindow {
        RunningWindow { app: app(exe, None), title: title.into(), class: "C".into(), ..Default::default() }
    }

    #[test]
    fn titles_separate_windows_of_one_app() {
        let s = [saved(r"C:\code.exe", "api - Code"), saved(r"C:\code.exe", "web - Code")];
        let r = [run(r"C:\code.exe", "web - Code"), run(r"C:\code.exe", "api - Code")];
        assert_eq!(assign(&s, &r), vec![Some(1), Some(0)]);
    }

    #[test]
    fn changed_titles_still_match_one_to_one() {
        let s = [saved("a.exe", "one"), saved("a.exe", "two")];
        let r = [run("a.exe", "three")];
        let m = assign(&s, &r);
        assert_eq!(m.iter().flatten().count(), 1);
    }

    #[test]
    fn updated_app_in_new_folder_matches() {
        assert!(same_app(&app(r"C:\Discord\app-1.0.1\Discord.exe", None), &app(r"C:\Discord\app-1.0.2\discord.exe", None)));
    }

    #[test]
    fn store_apps_need_the_same_id() {
        let host = r"C:\Windows\System32\ApplicationFrameHost.exe";
        assert!(!same_app(&app(host, Some("Calc_x!App")), &app(host, Some("Photos_y!App"))));
        assert!(same_app(&app(host, Some("Calc_x!App")), &app(host, Some("calc_x!App"))));
        assert!(!same_app(&app(host, None), &app(host, None)));
    }

    #[test]
    fn explorer_needs_the_same_folder() {
        let mut s = saved("explorer.exe", "Docs");
        s.folder = Some(r"C:\Docs".into());
        let mut r = run("explorer.exe", "Docs");
        r.folder = Some(r"D:\Docs".into());
        assert_eq!(score(&s, &r), None);
        r.folder = Some(r"c:\docs".into());
        assert!(score(&s, &r).is_some());
    }

    #[test]
    fn framework_class_names_are_normalised() {
        assert!(same_class("HwndWrapper[App;;aaaa]", "HwndWrapper[App;;bbbb]"));
        assert!(same_class("WindowsForms10.Window.8.app.0.141b42a_r6_ad1", "WindowsForms10.Window.8.app.0.2bf8098_r8_ad1"));
        assert!(!same_class("Splash", "Main"));
    }
}
