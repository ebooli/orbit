//! Runs the real program and uses it the way a person would: with the keyboard.
#![cfg(windows)]
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn until(what: &str, ms: u64, mut f: impl FnMut() -> bool) -> Duration {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_millis(ms), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
    t.elapsed()
}

fn window(class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowW(class, None).ok() }
}

fn visible(class: PCWSTR) -> bool {
    window(class).is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

fn send(inputs: &[INPUT]) {
    unsafe { assert_eq!(SendInput(inputs, size_of::<INPUT>() as i32), inputs.len() as u32) };
}

fn input(vk: u16, unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

fn press(keys: &[VIRTUAL_KEY]) {
    let down = keys.iter().map(|k| input(k.0, 0, Default::default()));
    let up = keys.iter().rev().map(|k| input(k.0, 0, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<_>>());
    std::thread::sleep(Duration::from_millis(60));
}

fn type_text(s: &str) {
    for u in s.encode_utf16() {
        send(&[input(0, u, KEYEVENTF_UNICODE), input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
        std::thread::sleep(Duration::from_millis(15));
    }
    std::thread::sleep(Duration::from_millis(250));
}

const HOTKEY: &[VIRTUAL_KEY] = &[VK_CONTROL, VK_MENU, VK_F9];
const MAIN: PCWSTR = w!("OrbitMain");
const PALETTE: PCWSTR = w!("OrbitPalette");
const SETTINGS: PCWSTR = w!("OrbitSettings");

struct Orbit {
    dir: PathBuf,
    child: Child,
}

impl Orbit {
    fn run(dir: &PathBuf, args: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_orbit")).args(args).env("ORBIT_DATA_DIR", dir).spawn().unwrap()
    }
    fn tell(&self, args: &[&str]) {
        assert!(Orbit::run(&self.dir, args).wait().unwrap().success());
    }
    fn json(&self, name: &str) -> serde_json::Value {
        std::fs::read(self.dir.join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn handle(&self) -> HANDLE {
        use std::os::windows::io::AsRawHandle;
        HANDLE(self.child.as_raw_handle())
    }
    fn cpu(&self) -> Duration {
        let (mut a, mut b, mut k, mut u) = Default::default();
        unsafe { GetProcessTimes(self.handle(), &mut a, &mut b, &mut k, &mut u).unwrap() };
        let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        Duration::from_nanos((n(k) + n(u)) * 100)
    }
    fn memory(&self) -> (usize, usize) {
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let n = size_of_val(&m) as u32;
        unsafe { GetProcessMemoryInfo(self.handle(), &mut m as *mut _ as _, n).unwrap() };
        (m.WorkingSetSize >> 10, m.PrivateUsage >> 10)
    }
}

impl Drop for Orbit {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn testwin() -> PathBuf {
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|d| d.join("examples").join("testwin.exe")).find(|p| p.is_file()).expect("run cargo build --examples first")
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

#[test]
fn a_whole_session() {
    assert!(window(MAIN).is_none(), "quit Orbit before running this test");
    let dir = std::env::temp_dir().join(format!("orbit-e2e-{}", std::process::id()));
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("quarterly zebra.txt"), "x").unwrap();
    let settings = serde_json::json!({ "hotkey": "Ctrl+Alt+F9", "folders": [docs], "browser_bookmarks": false, "recent_files": false });
    std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();

    let t = Instant::now();
    let child = Orbit::run(&dir, &["--background"]);
    let o = Orbit { dir: dir.clone(), child };
    until("Orbit to start", 20_000, || window(MAIN).is_some());
    println!("RESULT ready after {:?}", t.elapsed());
    std::thread::sleep(Duration::from_millis(2500));

    // The shortcut opens and closes the palette.
    press(HOTKEY);
    println!("RESULT palette visible {:?} after the shortcut", until("the palette to open", 5000, || visible(PALETTE)));
    std::thread::sleep(Duration::from_millis(400));
    press(&[VK_ESCAPE]);
    until("Escape to close the palette", 3000, || !visible(PALETTE));

    // Save the layout by typing its name.
    let find = || unsafe { FindWindowW(w!("OrbitTestMain"), &HSTRING::from("orbit-e2e")).ok() };
    let _win = Kill(Command::new(testwin()).args(["orbit-e2e", "120", "90", "430", "330"]).spawn().unwrap());
    until("the test window", 10_000, || find().is_some());
    std::thread::sleep(Duration::from_millis(500));
    let place = || {
        let mut r = RECT::default();
        unsafe { GetWindowRect(find().unwrap(), &mut r).unwrap() };
        (r.left, r.top, r.right, r.bottom)
    };
    let home = place();
    press(HOTKEY);
    until("the palette to open again", 3000, || visible(PALETTE));
    type_text("save Zebra desk");
    press(&[VK_RETURN]);
    until("the workspace to be saved", 8000, || o.json("workspaces.json")["workspaces"][0]["name"] == "Zebra desk");
    let ws = o.json("workspaces.json");
    assert!(ws["workspaces"][0]["windows"].as_array().unwrap().iter().any(|w| w["title"] == "orbit-e2e"), "{ws}");

    // Bring it back by searching for it.
    unsafe { SetWindowPos(find().unwrap(), None, 300, 250, 250, 200, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    assert_ne!(place(), home);
    press(HOTKEY);
    until("the palette to open for restoring", 3000, || visible(PALETTE));
    type_text("zebra de");
    press(&[VK_RETURN]);
    println!("RESULT open window back in place after {:?}", until("the window to return", 20_000, || place() == home));
    until("the choice to be remembered", 3000, || o.json("usage.json")["items"].as_object().is_some_and(|m| !m.is_empty()));

    // Changing one's mind puts the window back where it had been.
    std::thread::sleep(Duration::from_millis(1500));
    o.tell(&["--undo"]);
    until("the restore to be undone", 20_000, || (place().0, place().1) == (300, 250));

    // Shown once, a routine holds only the window that was moved, and runs by name.
    std::thread::sleep(Duration::from_millis(1500));
    let other = Kill(Command::new(testwin()).args(["orbit-e2e-other", "700", "90", "300", "200"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(1500));
    o.tell(&["--teach"]);
    std::thread::sleep(Duration::from_millis(1500));
    unsafe { SetWindowPos(find().unwrap(), None, 60, 420, 350, 260, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    o.tell(&["--learned", "Evening"]);
    until("the routine to be saved", 8000, || o.json("workspaces.json")["workspaces"][0]["name"] == "Evening");
    drop(other);
    let all = o.json("workspaces.json");
    let titles: Vec<&str> = all["workspaces"][0]["windows"].as_array().unwrap().iter().filter_map(|w| w["title"].as_str()).filter(|t| t.starts_with("orbit-e2e")).collect();
    assert_eq!((titles, &all["workspaces"][0]["routine"]), (vec!["orbit-e2e"], &serde_json::json!(true)));
    unsafe { PostMessageW(Some(window(SETTINGS).unwrap()), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    until("the settings window to close after teaching", 3000, || !visible(SETTINGS));
    unsafe { SetWindowPos(find().unwrap(), None, 300, 250, 250, 200, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    o.tell(&["--restore", "Evening"]);
    until("the routine to run", 20_000, || place() == (60, 420, 410, 680));
    std::thread::sleep(Duration::from_millis(1500));
    o.tell(&["--undo"]);
    until("the routine to be undone", 20_000, || (place().0, place().1) == (300, 250));

    // A second copy hands over to the first and exits.
    o.tell(&["--palette"]);
    until("the second copy to open the palette", 3000, || visible(PALETTE));
    press(&[VK_ESCAPE]);
    until("the palette to close", 3000, || !visible(PALETTE));
    o.tell(&[]);
    until("the settings window", 3000, || visible(SETTINGS));
    std::thread::sleep(Duration::from_millis(500));
    unsafe { PostMessageW(Some(window(SETTINGS).unwrap()), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    until("the settings window to close", 3000, || !visible(SETTINGS));

    // At rest it must cost next to nothing.
    std::thread::sleep(Duration::from_secs(6));
    let before = o.cpu();
    std::thread::sleep(Duration::from_secs(8));
    let used = o.cpu() - before;
    let (ws_kb, private_kb) = o.memory();
    println!("RESULT idle: {used:?} CPU over 8 s, {ws_kb} KB working set, {private_kb} KB private");
    assert!(used < Duration::from_millis(80), "busy while idle: {used:?}");

    o.tell(&["--quit"]);
    until("Orbit to quit", 5000, || window(MAIN).is_none());

    // The time machine noticed the layouts along the way.
    let days: Vec<String> = std::fs::read_dir(dir.join("history")).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).collect();
    println!("RESULT the time machine kept {} layouts", days.iter().map(|d| d.lines().count()).sum::<usize>());
    assert!(days.iter().any(|d| d.contains("orbit-e2e")), "{days:?}");

    // An app opening arranges the windows, and closing it puts them back.
    let game = dir.join("orbit-e2e-game.exe");
    std::fs::copy(testwin(), &game).unwrap();
    let id = o.json("workspaces.json")["workspaces"].as_array().unwrap().iter().find(|w| w["name"] == "Zebra desk").unwrap()["id"].clone();
    let when = serde_json::json!({ "app_opens": { "name": "Game", "exe": game, "aumid": null } });
    let rule = serde_json::json!({ "triggers": [{ "id": "t", "when": when, "workspace": id, "put_back": true }] });
    std::fs::write(dir.join("triggers.json"), rule.to_string()).unwrap();
    let mut again = Kill(Orbit::run(&dir, &["--background"]));
    until("Orbit to start again", 20_000, || window(MAIN).is_some());
    std::thread::sleep(Duration::from_millis(2500));
    let apart = place();
    assert_ne!(apart, home);
    let playing = Kill(Command::new(&game).args(["orbit-game", "500", "400", "300", "200"]).spawn().unwrap());
    println!("RESULT trigger arranged the windows after {:?}", until("the trigger", 20_000, || place() == home));
    std::thread::sleep(Duration::from_millis(1500));
    drop(playing);
    println!("RESULT everything put back after {:?}", until("the windows to be put back", 20_000, || place() == apart));
    o.tell(&["--quit"]);
    until("Orbit to quit again", 5000, || window(MAIN).is_none());
    let _ = again.0.wait();
}
