//! Teach it once: works out what someone did from how things were before and after.
use crate::model::*;
use crate::project::{is_url, Project};

/// A window along with the handle that identifies it while it is open.
pub type Seen = (isize, SavedWindow);

/// The windows that were opened, moved, resized, minimized or brought back in between.
pub fn changed(before: &[Seen], after: &[Seen]) -> Vec<SavedWindow> {
    let untouched = |now: &Seen| {
        before.iter().any(|(h, w)| {
            // Windows gives a closed window's handle to new ones, so the handle alone is not enough.
            *h == now.0 && w.class == now.1.class && w.app.exe.eq_ignore_ascii_case(&now.1.app.exe) && w.folder == now.1.folder && w.state == now.1.state && w.monitor == now.1.monitor && w.rect.close_to(&now.1.rect, 8)
        })
    };
    after.iter().filter(|n| !untouched(n)).map(|n| n.1.clone()).collect()
}

/// Puts together a routine. `opened` is what Orbit itself opened, `recent` what Windows says was used.
pub fn routine(before: &[Seen], after: &[Seen], monitors: Vec<Monitor>, opened: &[String], recent: &[String]) -> Workspace {
    let windows = changed(before, after);
    let mut project = Project::default();
    for item in opened.iter().chain(recent) {
        let is_app = [".exe", ".lnk", ".url"].iter().any(|x| item.to_lowercase().ends_with(x)) || item.to_lowercase().starts_with("shell:");
        // Apps and folders with a window are already covered by that window.
        let shown = windows.iter().any(|w| w.folder.as_ref().is_some_and(|f| crate::project::same_item(f, item)));
        if !shown && (is_url(item) || !is_app) {
            project.add(item);
        }
    }
    Workspace { monitors, windows, project, routine: true, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn win(h: isize, exe: &str, left: i32) -> Seen {
        (h, SavedWindow { app: AppRef { exe: exe.into(), ..Default::default() }, rect: Rect::new(left, 0, left + 500, 400), ..Default::default() })
    }
    #[test]
    fn only_what_changed_is_kept() {
        let before = [win(1, "a.exe", 0), win(2, "b.exe", 0), win(3, "c.exe", 0), win(9, "gone.exe", 0)];
        let mut small = win(3, "c.exe", 0);
        small.1.state = ShowState::Minimized;
        let after = [win(1, "a.exe", 3), win(2, "b.exe", 600), small, win(4, "d.exe", 0), win(9, "new.exe", 0)];
        let names: Vec<String> = changed(&before, &after).into_iter().map(|w| w.app.exe).collect();
        assert_eq!(names, ["b.exe", "c.exe", "d.exe", "new.exe"]);
        assert!(changed(&before, &before).is_empty());
    }
    #[test]
    fn files_and_sites_are_kept_but_apps_are_not_listed_twice() {
        let mut folder = win(5, "explorer.exe", 0);
        folder.1.folder = Some(r"C:\Work".into());
        let opened = [r"shell:AppsFolder\X!App", r"C:\Menu\Blender.lnk", "https://a.com/", r"C:\work\", r"C:\Work\a.txt"].map(String::from);
        let r = routine(&[], &[folder], vec![], &opened, &[r"c:\work\A.txt".into(), r"C:\Work\b.txt".into()]);
        assert_eq!(r.project.open, ["https://a.com/", r"C:\Work\a.txt", r"C:\Work\b.txt"]);
        assert!(r.routine && r.windows.len() == 1);
    }
}
