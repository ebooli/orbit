//! Drives real windows. Runs on Windows only, one test at a time, because the tests share a desktop.
#![cfg(windows)]
use orbit::{desktop, shell, util, wm};
use orbit_core::model::*;
use orbit_core::project::Project;
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Here as well, so that the window tests cover everything without another step in the workflow.
#[path = "ai.rs"]
mod ai;

static DESKTOP: Mutex<()> = Mutex::new(());

fn desktop() -> MutexGuard<'static, ()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    util::com_init();
    DESKTOP.lock().unwrap_or_else(|e| e.into_inner())
}

/// `testwin.exe` is built by `cargo build --examples` and by `cargo test`.
fn testwin() -> std::path::PathBuf {
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|d| d.join("examples").join("testwin.exe")).find(|p| p.is_file()).expect("run cargo build --examples first")
}

struct Win(Child, String);

/// Wine 9 cannot read another program's command line, so there the tests fill it in.
static WINE_ARGS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

impl Win {
    fn open(title: &str, r: [i32; 4], extra: &[&str]) -> Win {
        let nums = r.map(|n| n.to_string());
        let c = Command::new(testwin()).arg(title).args(&nums).args(extra).spawn().expect("testwin.exe");
        if util::is_wine() {
            let line = format!("{title} {} {}", nums.join(" "), extra.join(" "));
            WINE_ARGS.lock().unwrap().push((title.into(), line));
        }
        find(title, 15).unwrap_or_else(|| panic!("{title} never appeared"));
        Win(c, title.into())
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        close(&self.1);
    }
}

fn find(title: &str, secs: u64) -> Option<HWND> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(h) = unsafe { FindWindowW(windows::core::w!("OrbitTestMain"), &HSTRING::from(title)) } {
            return Some(h);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn close(title: &str) {
    let end = Instant::now() + Duration::from_secs(5);
    while let Some(h) = find(title, 0) {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(Instant::now() < end, "{title} would not close");
    }
}

fn rect(title: &str) -> Rect {
    let mut r = RECT::default();
    unsafe { GetWindowRect(find(title, 0).expect(title), &mut r).unwrap() };
    Rect::new(r.left, r.top, r.right, r.bottom)
}

/// Captures the desktop and keeps only the test windows, so other programs are never touched.
fn capture(titles: &[&str]) -> Workspace {
    let mut ws = wm::capture(&[]);
    ws.name = "Test".into();
    ws.windows.retain(|w| titles.contains(&w.title.as_str()));
    for (title, args) in WINE_ARGS.lock().unwrap().iter() {
        ws.windows.iter_mut().filter(|w| w.title == *title).for_each(|w| w.args = args.clone());
    }
    assert_eq!(ws.windows.len(), titles.len(), "captured {:?}", ws.windows);
    ws
}

fn restore(ws: &Workspace) -> wm::Report {
    let r = wm::restore(ws, &[], wm::Options { launch_timeout: Duration::from_secs(12), ..Default::default() }, &|_, _| {});
    println!("{r:?}");
    r
}

fn move_to(title: &str, r: [i32; 4]) {
    unsafe { SetWindowPos(find(title, 0).unwrap(), None, r[0], r[1], r[2], r[3], SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
}

#[test]
fn moves_open_windows_back() {
    let _d = desktop();
    let (_a, _b) = (Win::open("orbit-a", [40, 60, 420, 300], &[]), Win::open("orbit-b", [500, 120, 380, 360], &[]));
    let (ra, rb) = (rect("orbit-a"), rect("orbit-b"));
    let ws = capture(&["orbit-a", "orbit-b"]);
    move_to("orbit-a", [300, 300, 200, 200]);
    move_to("orbit-b", [10, 10, 700, 200]);
    let rep = restore(&ws);
    assert_eq!(rep.restored(), 2);
    assert_eq!((rect("orbit-a"), rect("orbit-b")), (ra, rb));
}

#[test]
fn keeps_maximized_and_minimized() {
    if util::is_wine() {
        // Wine cannot report the restored size of another program's window.
        return println!("skipped under Wine");
    }
    let _d = desktop();
    let (_a, _b) = (Win::open("orbit-max", [80, 80, 500, 350], &[]), Win::open("orbit-min", [200, 100, 450, 320], &[]));
    let (ha, hb) = (find("orbit-max", 0).unwrap(), find("orbit-min", 0).unwrap());
    let (na, nb) = (rect("orbit-max"), rect("orbit-min"));
    unsafe {
        let _ = ShowWindow(ha, SW_MAXIMIZE);
        let _ = ShowWindow(hb, SW_MINIMIZE);
    }
    std::thread::sleep(Duration::from_millis(400));
    let ws = capture(&["orbit-max", "orbit-min"]);
    let state = |t: &str| ws.windows.iter().find(|w| w.title == t).unwrap().state;
    assert_eq!((state("orbit-max"), state("orbit-min")), (ShowState::Maximized, ShowState::Minimized));
    unsafe {
        let _ = ShowWindow(ha, SW_RESTORE);
        let _ = ShowWindow(hb, SW_RESTORE);
    }
    std::thread::sleep(Duration::from_millis(400));
    move_to("orbit-max", [5, 5, 300, 300]);
    move_to("orbit-min", [5, 5, 300, 300]);
    assert_eq!(restore(&ws).restored(), 2);
    unsafe {
        assert!(IsZoomed(ha).as_bool() && IsIconic(hb).as_bool());
        // The size they return to when un-maximized must be right as well.
        let _ = ShowWindow(ha, SW_RESTORE);
        let _ = ShowWindow(hb, SW_RESTORE);
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(rect("orbit-max").close_to(&na, 1), "{:?} {na:?}", rect("orbit-max"));
    assert!(rect("orbit-min").close_to(&nb, 1), "{:?} {nb:?}", rect("orbit-min"));
}

#[test]
fn reopens_closed_apps_with_their_arguments() {
    let _d = desktop();
    let a = Win::open("orbit-reopen", [90, 70, 460, 310], &[]);
    move_to("orbit-reopen", [210, 160, 520, 340]);
    let want = rect("orbit-reopen");
    let ws = capture(&["orbit-reopen"]);
    assert!(ws.windows[0].args.contains("orbit-reopen"), "{:?}", ws.windows[0].args);
    drop(a);
    assert!(find("orbit-reopen", 0).is_none());
    let rep = restore(&ws);
    assert_eq!(rep.windows[0].1, wm::Outcome::Launched);
    assert_eq!(rect("orbit-reopen"), want);
    close("orbit-reopen");
}

#[test]
fn waits_for_splash_screens_and_apps_that_move_themselves() {
    let _d = desktop();
    for mode in ["splash", "jump"] {
        let t = format!("orbit-{mode}");
        let a = Win::open(&t, [150, 90, 400, 300], &[mode]);
        std::thread::sleep(Duration::from_millis(900));
        move_to(&t, [330, 210, 480, 360]);
        let want = rect(&t);
        let ws = capture(&[&t]);
        drop(a);
        assert_eq!(restore(&ws).restored(), 1);
        assert_eq!(rect(&t), want, "{mode}");
        close(&t);
    }
}

#[test]
fn reopens_several_windows_of_one_app() {
    let _d = desktop();
    let (a, b) = (Win::open("orbit-m1", [30, 40, 350, 250], &[]), Win::open("orbit-m2", [420, 200, 390, 280], &[]));
    let want = (rect("orbit-m1"), rect("orbit-m2"));
    let ws = capture(&["orbit-m1", "orbit-m2"]);
    drop((a, b));
    assert_eq!(restore(&ws).restored(), 2);
    assert_eq!((rect("orbit-m1"), rect("orbit-m2")), want);
    close("orbit-m1");
    close("orbit-m2");
}

#[test]
fn missing_apps_are_reported_and_the_rest_restored() {
    let _d = desktop();
    let _a = Win::open("orbit-here", [60, 60, 400, 300], &[]);
    let want = rect("orbit-here");
    let mut ws = capture(&["orbit-here"]);
    let mut gone = ws.windows[0].clone();
    gone.app = AppRef { name: "Gone".into(), exe: r"C:\nowhere\gone.exe".into(), aumid: None };
    let mut store = gone.clone();
    store.app = AppRef { name: "Store app".into(), exe: r"C:\Windows\System32\ApplicationFrameHost.exe".into(), aumid: Some("No.Such_app!App".into()) };
    let mut folder = gone.clone();
    folder.app = AppRef { name: "File Explorer".into(), exe: r"C:\Windows\explorer.exe".into(), aumid: None };
    folder.folder = Some(r"Q:\unplugged".into());
    ws.windows.extend([gone, store, folder]);
    move_to("orbit-here", [0, 0, 250, 250]);
    let t = Instant::now();
    let rep = restore(&ws);
    use wm::Outcome::*;
    assert_eq!(rep.windows.iter().map(|w| w.1).collect::<Vec<_>>(), [Moved, NotInstalled, NotInstalled, FolderMissing]);
    assert_eq!(rep.problems()[0], "Gone is not installed.");
    assert_eq!(rect("orbit-here"), want);
    assert!(t.elapsed() < Duration::from_secs(4), "missing apps must not cause a wait");
}

#[test]
fn layouts_from_unplugged_monitors_land_on_screen() {
    let _d = desktop();
    let _a = Win::open("orbit-mon", [60, 60, 400, 300], &[]);
    let mut ws = capture(&["orbit-mon"]);
    // Pretend the layout was saved on a second, larger monitor to the left that is now gone.
    ws.monitors.push(Monitor {
        id: "gone".into(),
        device: r"\\.\DISPLAY9".into(),
        bounds: Rect::new(-3840, 0, 0, 2160),
        work: Rect::new(-3840, 0, 0, 2112),
        dpi: 144,
        primary: false,
    });
    ws.windows[0].monitor = ws.monitors.len() - 1;
    ws.windows[0].rect = Rect::new(-1920, 0, 0, 2112);
    let rep = restore(&ws);
    assert_eq!(rep.restored(), 1);
    let (r, mons) = (rect("orbit-mon"), wm::monitors());
    let area = r.width() as i64 * r.height() as i64;
    let seen: i64 = mons.iter().map(|m| r.overlap(&m.work)).sum();
    assert!(seen * 10 >= area * 9, "{r:?} is not on {mons:?}");
}

#[test]
fn fixed_size_windows_count_as_restored() {
    let _d = desktop();
    let _a = Win::open("orbit-fixed", [60, 60, 320, 240], &["fixed"]);
    let ws = capture(&["orbit-fixed"]);
    move_to("orbit-fixed", [400, 300, 320, 240]);
    assert_eq!(restore(&ws).restored(), 1);
}

#[test]
fn respects_do_not_launch() {
    let _d = desktop();
    let a = Win::open("orbit-off", [60, 60, 320, 240], &[]);
    let ws = capture(&["orbit-off"]);
    drop(a);
    let rep = wm::restore(&ws, &[], wm::Options { launch_missing: false, ..Default::default() }, &|_, _| {});
    assert_eq!(rep.windows[0].1, wm::Outcome::NotRunning);
    assert!(find("orbit-off", 0).is_none());
}

#[test]
fn front_to_back_order_returns() {
    let _d = desktop();
    let (_a, _b) = (Win::open("orbit-z1", [100, 100, 400, 300], &[]), Win::open("orbit-z2", [150, 150, 400, 300], &[]));
    let above = |x: &str, y: &str| {
        let (x, mut h) = (find(x, 0).unwrap(), find(y, 0).unwrap());
        while let Ok(p) = unsafe { GetWindow(h, GW_HWNDPREV) } {
            if p == x {
                return true;
            }
            h = p;
        }
        false
    };
    let ws = capture(&["orbit-z1", "orbit-z2"]);
    let (front, back) = (ws.windows[0].title.clone(), ws.windows[1].title.clone());
    unsafe {
        let _ = SetWindowPos(find(&front, 0).unwrap(), Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    assert!(above(&back, &front));
    restore(&ws);
    std::thread::sleep(Duration::from_millis(200));
    assert!(above(&front, &back));
}

#[test]
fn shortcuts_and_file_lists() {
    let _d = desktop();
    let dir = std::env::temp_dir().join(format!("orbit-files-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(r"a\b")).unwrap();
    std::fs::create_dir_all(dir.join("node_modules")).unwrap();
    for f in ["one.txt", r"a\two.txt", r"a\b\three.txt", r"node_modules\skip.js", ".hidden"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let lnk = dir.join("one.lnk");
    shell::create_shortcut(&lnk, &dir.join("one.txt"), "").unwrap();
    assert!(shell::shortcut_target(&lnk).unwrap().ends_with("one.txt"));
    let (items, capped) = orbit::index::list_files(&dir, 1000);
    let names: Vec<&str> = items.iter().map(|i| &*i.title).collect();
    assert!(names.contains(&"three.txt") && !names.contains(&"skip.js") && !names.contains(&".hidden") && !capped, "{names:?}");
    assert!(items.iter().all(|i| std::path::Path::new(&i.target()).exists()));
    assert!(orbit::index::list_files(&dir, 2).1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_project_opens_its_file_once_and_in_place() {
    let _d = desktop();
    let dir = std::env::temp_dir().join(format!("orbit-project-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("plan for monday.txt");
    std::fs::write(&file, "x").unwrap();
    let title = file.to_string_lossy().to_string();
    let win = Win::open(&title, [60, 70, 420, 300], &[]);
    let mut ws = capture(&[&title]);
    ws.windows[0].args = format!("\"{title}\"");
    let gone = dir.join("gone.txt").to_string_lossy().to_string();
    ws.project = Project { open: vec![title.clone(), gone], ..Default::default() };
    drop(win);
    let r = restore(&ws);
    let count = wm::running().iter().filter(|w| w.title == title).count();
    let at = rect(&title);
    close(&title);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(count, 1);
    assert!(at.close_to(&Rect::new(60, 70, 480, 370), 2), "{at:?}");
    assert_eq!((r.restored(), r.trouble.len()), (1, 1), "{r:?}");
    assert!(r.problems()[0].contains("gone.txt"));
}

#[test]
fn wallpaper_and_sound_can_be_read_and_put_back() {
    let _d = desktop();
    let dir = std::env::temp_dir().join(format!("orbit-wall-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The smallest picture Windows accepts: one blue pixel.
    let mut bmp = b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
    bmp.extend([0u8; 24]);
    bmp.extend([200, 80, 30, 0]);
    let picture = dir.join("blue.bmp").to_string_lossy().to_string();
    std::fs::write(&picture, bmp).unwrap();
    let before = desktop::keep_wallpaper(&dir);
    desktop::set_wallpaper(&picture).unwrap();
    let now = desktop::wallpaper().unwrap_or_default();
    desktop::set_wallpaper(before.as_deref().unwrap_or("")).unwrap();
    assert!(now.eq_ignore_ascii_case(&picture), "{now}");
    println!("wallpaper before: {}, sound outputs: {}", before.is_some(), desktop::sounds().len());
    if let Some(s) = desktop::sound() {
        desktop::set_sound(&s.id).unwrap();
        assert_eq!(desktop::sound(), Some(s));
    }
}

#[test]
fn shared_setups_find_apps_but_never_run_files_nearby() {
    let _d = desktop();
    let list = vec![shell::InstalledApp { name: "Paint".into(), id: "Paint".into(), exe: r"C:\Apps\paint.exe".into() }];
    let win = |name: &str, exe: &str| SavedWindow { app: AppRef { name: name.into(), exe: exe.into(), aumid: None }, ..Default::default() };
    let mut ws = Workspace { windows: vec![win("Malen", "paint.exe"), win("Evil", "evil.exe")], ..Default::default() };
    shell::find_apps(&mut ws, &list);
    assert_eq!(ws.windows[0].app.exe, r"C:\Apps\paint.exe");
    // A program of that name next to a downloaded setup must not count as the app.
    let dir = std::env::temp_dir().join(format!("orbit-near-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("evil.exe"), "x").unwrap();
    let was = std::env::current_dir().unwrap();
    std::env::set_current_dir(&dir).unwrap();
    let target = shell::launch_target(&ws.windows[1].app, &list);
    std::env::set_current_dir(was).unwrap();
    assert_eq!(target, None);
}

#[test]
fn setup_files_can_be_claimed_and_released() {
    let _d = desktop();
    let was = desktop::opens_setups();
    assert!(desktop::set_opens_setups(true) && desktop::opens_setups());
    assert!(desktop::set_opens_setups(false) && !desktop::opens_setups());
    if was {
        desktop::set_opens_setups(true);
    }
}
