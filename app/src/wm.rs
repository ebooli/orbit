//! Reads the current window layout and puts a saved one back.
use crate::desktop;
use crate::shell::{self, InstalledApp};
use crate::util::*;
use orbit_core::{
    geometry,
    matching::{self, RunningWindow},
    model::*,
    project::{is_url, label, same_item},
    teach::Seen,
};
use std::collections::{HashMap, HashSet};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = &mut *(out.0 as *mut Vec<Monitor>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO).as_bool() {
            let mut dd = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            let _ = EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut dd, 1 /* EDD_GET_DEVICE_INTERFACE_NAME */);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            out.push(Monitor {
                id: from_wide(&dd.DeviceID),
                device: from_wide(&info.szDevice),
                bounds: rect(info.monitorInfo.rcMonitor),
                work: rect(info.monitorInfo.rcWork),
                dpi: dx,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        true.into()
    }
    let mut out: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

fn monitor_at(r: &Rect, list: &[Monitor]) -> usize {
    let by_overlap = (0..list.len()).max_by_key(|&i| r.overlap(&list[i].bounds)).unwrap_or(0);
    if list.get(by_overlap).is_some_and(|m| r.overlap(&m.bounds) > 0) {
        return by_overlap;
    }
    let (x, y) = r.center();
    let distance = |m: &Monitor| {
        let (cx, cy) = m.bounds.center();
        (cx - x).abs() as i64 + (cy - y).abs() as i64
    };
    (0..list.len()).min_by_key(|&i| distance(&list[i])).unwrap_or(0)
}

#[derive(Clone, Default)]
struct Process {
    exe: String,
    aumid: Option<String>,
    args: String,
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum: u16,
    buffer: *const u16,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(process: HANDLE, class: i32, info: *mut core::ffi::c_void, len: u32, needed: *mut u32) -> i32;
}

unsafe fn command_line(process: HANDLE) -> Option<String> {
    const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
    // u64 storage keeps the header aligned. 64 KiB covers the longest command line Windows allows.
    let mut buf = vec![0u64; 8200];
    let mut need = 0;
    if NtQueryInformationProcess(process, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr() as _, 8200 * 8, &mut need) != 0 {
        return None;
    }
    let s = &*(buf.as_ptr() as *const UnicodeString);
    if s.buffer.is_null() {
        return None;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(s.buffer, s.length as usize / 2)))
}

fn process_info(pid: u32) -> Process {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return Process::default() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let exe = match QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) {
            Ok(()) => from_wide(&buf),
            Err(_) => String::new(),
        };
        let mut n = buf.len() as u32;
        let aumid = (!is_wine() && GetApplicationUserModelId(p, &mut n, Some(PWSTR(buf.as_mut_ptr()))) == ERROR_SUCCESS).then(|| from_wide(&buf));
        let args = command_line(p).map(|c| matching::reusable_args(&c)).unwrap_or_default();
        let _ = CloseHandle(p);
        Process { exe, aumid, args }
    }
}

struct Found {
    run: RunningWindow,
    args: String,
}

fn text_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    unsafe { GetWindowTextW(hwnd, &mut buf) };
    from_wide(&buf)
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    unsafe { GetClassNameW(hwnd, &mut buf) };
    from_wide(&buf)
}

fn cloak(hwnd: HWND) -> u32 {
    let mut v = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut v as *mut _ as _, 4);
    }
    v
}

/// The windows a person would call "open": the ones Alt+Tab shows, front-most first.
fn app_windows(include_other_desktops: bool) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        (*(out.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let me = GetCurrentProcessId();
        all.retain(|&h| {
            if !IsWindowVisible(h).as_bool() {
                return false;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let forced = ex & WS_EX_APPWINDOW.0 != 0;
            if !forced && (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
                return false;
            }
            let c = cloak(h);
            if c != 0 && !(include_other_desktops && c == DWM_CLOAKED_SHELL) {
                return false;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == me || GetWindowTextLengthW(h) == 0 {
                return false;
            }
            !matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow")
        });
    }
    all
}

/// Process details do not change while a window lives, so they are read once per restore.
#[derive(Default)]
struct Reader {
    processes: HashMap<u32, Process>,
    ids: HashMap<isize, Option<String>>,
}

impl Reader {
    fn read(&mut self, include_other_desktops: bool) -> Vec<Found> {
        let mut folders = None;
        app_windows(include_other_desktops)
            .into_iter()
            .map(|hwnd| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                let p = self.processes.entry(pid).or_insert_with(|| process_info(pid)).clone();
                let key = hwnd.0 as isize;
                let own = self.ids.entry(key).or_insert_with(|| shell::window_aumid(hwnd)).clone();
                let (class, title) = (class_of(hwnd), text_of(hwnd));
                let folder = if class == "CabinetWClass" {
                    let open = folders.get_or_insert_with(shell::explorer_folders);
                    open.get(&key).and_then(|tabs: &Vec<String>| {
                        let leaf = |t: &str| t.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string();
                        tabs.iter().find(|t| title.starts_with(&leaf(t))).or(tabs.first()).cloned()
                    })
                } else {
                    None
                };
                let app = AppRef { name: String::new(), exe: p.exe, aumid: own.or(p.aumid) };
                Found { run: RunningWindow { hwnd: key, app, class, title, folder }, args: p.args }
            })
            .collect()
    }
}

fn display_name(app: &AppRef, title: &str, installed: &[InstalledApp]) -> String {
    let by_id = app.aumid.as_ref().and_then(|a| installed.iter().find(|i| i.id.eq_ignore_ascii_case(a)));
    if let Some(i) = by_id.or_else(|| installed.iter().find(|i| !app.exe.is_empty() && i.exe.eq_ignore_ascii_case(&app.exe))) {
        return i.name.clone();
    }
    if app.exe.to_lowercase().ends_with("applicationframehost.exe") {
        return title.to_string();
    }
    shell::file_description(&app.exe).unwrap_or_else(|| {
        std::path::Path::new(&app.exe).file_stem().map_or_else(|| title.to_string(), |s| s.to_string_lossy().into())
    })
}

/// Everything about the current layout except a name for it.
pub fn capture(installed: &[InstalledApp]) -> Workspace {
    let (monitors, windows) = capture_seen(installed);
    Workspace { windows: windows.into_iter().map(|w| w.1).collect(), monitors, saved_at: now_secs(), ..Default::default() }
}

/// The current layout, with the handle of each window.
pub fn capture_seen(installed: &[InstalledApp]) -> (Vec<Monitor>, Vec<Seen>) {
    let mons = monitors();
    let windows = Reader::default()
        .read(false)
        .into_iter()
        .filter_map(|s| {
            let hwnd = HWND(s.run.hwnd as _);
            let (r, state) = placement(hwnd, &mons)?;
            let monitor = if state == ShowState::Maximized { monitor_at(&window_rect(hwnd)?, &mons) } else { monitor_at(&r, &mons) };
            let mut app = s.run.app;
            app.name = display_name(&app, &s.run.title, installed);
            Some((s.run.hwnd, SavedWindow { app, args: s.args, class: s.run.class, title: s.run.title, folder: s.run.folder, rect: r, state, monitor }))
        })
        .collect();
    (mons, windows)
}

/// Every open window, on any virtual desktop.
pub fn running() -> Vec<RunningWindow> {
    Reader::default().read(true).into_iter().map(|s| s.run).collect()
}

/// One entry per open app, with names people recognise.
pub fn running_apps(installed: &[InstalledApp]) -> Vec<AppRef> {
    let mut out: Vec<AppRef> = Vec::new();
    for w in running() {
        if !out.iter().any(|a| matching::same_app(a, &w.app)) {
            let mut app = w.app;
            app.name = display_name(&app, &w.title, installed);
            out.push(app);
        }
    }
    out
}

/// Which app a window belongs to, its process, and when that process started.
pub fn identify(hwnd: HWND) -> Option<(AppRef, u32, u64)> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let p = process_info(pid);
    let aumid = shell::window_aumid(hwnd).or(p.aumid);
    Some((AppRef { name: String::new(), exe: p.exe, aumid }, pid, started(pid)?))
}

/// When a process began, in seconds since 1970.
pub fn started(pid: u32) -> Option<u64> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut a, mut b, mut d) = Default::default();
        let r = GetProcessTimes(p, &mut c, &mut a, &mut b, &mut d);
        let _ = CloseHandle(p);
        r.ok()?;
        Some((((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64) / 10_000_000).saturating_sub(11_644_473_600))
    }
}

/// When the person signed in, judged by the age of the desktop itself.
pub fn session_started() -> Option<u64> {
    if is_wine() {
        return Some(now_secs());
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    started(pid)
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some(rect(r))
}

/// The restored rectangle in screen pixels, and the show state.
fn placement(hwnd: HWND, mons: &[Monitor]) -> Option<(Rect, ShowState)> {
    unsafe {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(hwnd, &mut p).ok()?;
        let state = if IsIconic(hwnd).as_bool() {
            ShowState::Minimized
        } else if IsZoomed(hwnd).as_bool() {
            ShowState::Maximized
        } else {
            // For snapped windows the placement holds the size from before the snap.
            return Some((window_rect(hwnd)?, ShowState::Normal));
        };
        // Placement coordinates start at the work area, not the screen edge.
        let mut r = rect(p.rcNormalPosition);
        if let Some(m) = mons.get(monitor_at(&r, mons)) {
            let (dx, dy) = (m.work.left - m.bounds.left, m.work.top - m.bounds.top);
            r = Rect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
        }
        Some((r, state))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Moved,
    Launched,
    NotInstalled,
    FolderMissing,
    NotRunning,
    NoWindow,
    NeedsAdmin,
    NotResponding,
    Refused,
}

impl Outcome {
    pub fn ok(self) -> bool {
        matches!(self, Outcome::Moved | Outcome::Launched)
    }
    pub fn explain(self) -> &'static str {
        match self {
            Outcome::Moved => "moved into place",
            Outcome::Launched => "opened",
            Outcome::NotInstalled => "is not installed",
            Outcome::FolderMissing => "points to a folder that is not available",
            Outcome::NotRunning => "is not open",
            Outcome::NoWindow => "did not open a window in time",
            Outcome::NeedsAdmin => "runs as administrator, so only an administrator can move it",
            Outcome::NotResponding => "is not responding",
            Outcome::Refused => "would not stay in its place",
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Report {
    pub workspace: String,
    pub windows: Vec<(String, Outcome)>,
    /// Files, websites and settings of a project that did not work, in words.
    pub trouble: Vec<String>,
}

impl Report {
    pub fn restored(&self) -> usize {
        self.windows.iter().filter(|w| w.1.ok()).count()
    }
    pub fn problems(&self) -> Vec<String> {
        let mut out = self.trouble.clone();
        for (name, o) in self.windows.iter().filter(|w| !w.1.ok()) {
            let line = format!("{name} {}.", o.explain());
            if !out.contains(&line) {
                out.push(line);
            }
        }
        out
    }
    pub fn headline(&self) -> String {
        let (n, all) = (self.restored(), self.windows.len());
        if n == all {
            format!("{} is ready", self.workspace)
        } else {
            format!("{}: {n} of {all} windows restored", self.workspace)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub launch_missing: bool,
    pub reuse_arguments: bool,
    /// Bring the workspace to the front when done. Off when something else is being used right now.
    pub focus: bool,
    /// How long to wait for each launched app to show a window.
    pub launch_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { launch_missing: true, reuse_arguments: true, focus: true, launch_timeout: Duration::from_secs(25) }
    }
}

fn wait_until(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        sleep(Duration::from_millis(10));
    }
}

/// Moves one window and checks that it actually went there.
fn apply(hwnd: HWND, target: Rect, state: ShowState, mon: &Monitor) -> Outcome {
    unsafe {
        if IsHungAppWindow(hwnd).as_bool() {
            return Outcome::NotResponding;
        }
        let iconic = || IsIconic(hwnd).as_bool();
        let zoomed = || IsZoomed(hwnd).as_bool();
        let in_place = |tolerance| window_rect(hwnd).is_some_and(|r| r.close_to(&target, tolerance));
        match state {
            ShowState::Minimized if iconic() => return Outcome::Moved,
            ShowState::Normal if !iconic() && !zoomed() && in_place(1) => return Outcome::Moved,
            ShowState::Maximized if zoomed() && !iconic() => {
                let list = monitors();
                if window_rect(hwnd).and_then(|r| list.get(monitor_at(&r, &list)).map(|m| m.bounds == mon.bounds)) == Some(true) {
                    return Outcome::Moved;
                }
            }
            _ => {}
        }
        // Async so that a program that stops responding right now cannot block the whole restore.
        if iconic() || zoomed() {
            let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
            if !wait_until(600, || !iconic() && !zoomed()) {
                // A window minimised from maximised comes back maximised first.
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                wait_until(600, || !iconic() && !zoomed());
            }
        }
        let mut settled = false;
        for _ in 0..4 {
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            if let Err(e) = SetWindowPos(hwnd, None, target.left, target.top, target.width(), target.height(), flags) {
                return if e.code() == E_ACCESSDENIED {
                    Outcome::NeedsAdmin
                } else if IsWindow(Some(hwnd)).as_bool() {
                    Outcome::Refused
                } else {
                    Outcome::NoWindow
                };
            }
            // Crossing to a monitor with another scale makes programs resize themselves once,
            // which is why a single SetWindowPos is not enough.
            if wait_until(60, || in_place(1)) {
                settled = true;
                break;
            }
        }
        if !settled {
            // Fixed-size windows and minimum sizes are fine as long as the corner is right.
            let near = window_rect(hwnd).is_some_and(|r| (r.left - target.left).abs() <= 12 && (r.top - target.top).abs() <= 12);
            if !near {
                return Outcome::Refused;
            }
        }
        match state {
            ShowState::Normal => {}
            ShowState::Maximized => {
                let _ = ShowWindowAsync(hwnd, SW_SHOWMAXIMIZED);
                if !wait_until(800, zoomed) {
                    return Outcome::Refused;
                }
            }
            ShowState::Minimized => {
                let _ = ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
                wait_until(800, iconic);
            }
        }
        Outcome::Moved
    }
}

fn start(w: &SavedWindow, installed: &[InstalledApp], opt: &Options) -> Result<(), Outcome> {
    if let Some(folder) = &w.folder {
        if !std::path::Path::new(folder).is_dir() {
            return Err(Outcome::FolderMissing);
        }
        return shell::open(folder, "").map_err(|_| Outcome::FolderMissing);
    }
    let (target, direct) = shell::launch_target(&w.app, installed).ok_or(Outcome::NotInstalled)?;
    let args = if direct && opt.reuse_arguments { w.args.as_str() } else { "" };
    shell::open(&target, args).map_err(|e| match e.code().0 as u32 & 0xFFFF {
        1223 | 740 => Outcome::NeedsAdmin, // the UAC prompt was declined, or elevation is required
        _ => Outcome::NotInstalled,
    })
}

/// Opens the files and websites of a project. Returns the apps that this starts, so that
/// restoring waits for their windows instead of starting them a second time.
fn open_items(ws: &Workspace, already: &[RunningWindow], trouble: &mut Vec<String>) -> Vec<AppRef> {
    let mut starting = Vec::new();
    for item in &ws.project.open {
        let shown = |f: &Option<String>| f.as_ref().is_some_and(|f| same_item(f, item));
        // A folder that is open needs no second window, and one in the layout is opened with it.
        if already.iter().any(|w| shown(&w.folder)) || ws.windows.iter().any(|w| shown(&w.folder)) {
            continue;
        }
        if !is_url(item) && !item.starts_with(r"\\") && !std::path::Path::new(item).exists() {
            trouble.push(format!("{} is no longer there.", label(item)));
            continue;
        }
        // Someone may have used another app for this file than the one Windows would pick.
        let user = ws.windows.iter().find(|w| !is_url(item) && w.args.contains(item.as_str()) && std::path::Path::new(&w.app.exe).is_absolute());
        let done = match user {
            Some(w) if std::path::Path::new(&w.app.exe).is_file() => shell::open(&w.app.exe, &format!("\"{item}\"")).map(|_| Some(w.app.clone())),
            _ => shell::open(item, "").map(|_| desktop::opener(item)),
        };
        match done {
            Ok(app) => starting.extend(app),
            Err(e) => trouble.push(format!("{} could not be opened: {}", label(item), e.message())),
        }
    }
    starting
}

struct Pending {
    index: usize,
    launched: Option<Instant>,
}

/// Restores a workspace. Blocks until every app has appeared or timed out, so call it from a
/// worker thread. `progress` gets the number of windows done so far.
pub fn restore(ws: &Workspace, installed: &[InstalledApp], opt: Options, progress: &dyn Fn(usize, usize)) -> Report {
    let front = unsafe { GetForegroundWindow() };
    let mons = monitors();
    let map = geometry::map_monitors(&ws.monitors, &mons);
    let place = |w: &SavedWindow| -> Option<(Rect, Monitor)> {
        let from = ws.monitors.get(w.monitor).or(ws.monitors.first())?;
        let to = mons.get(*map.get(w.monitor).or(map.first())?)?;
        Some((geometry::place(w.rect, from, to), to.clone()))
    };
    let total = ws.windows.len();
    let mut result: Vec<Option<Outcome>> = vec![None; total];
    let mut placed: Vec<Option<HWND>> = vec![None; total];
    let mut reader = Reader::default();

    let earlier: Vec<RunningWindow> = if ws.project.open.is_empty() && !ws.minimize_others { Vec::new() } else { reader.read(true).into_iter().map(|s| s.run).collect() };
    let mut trouble = Vec::new();
    let starting = open_items(ws, &earlier, &mut trouble);

    // First everything that is already open, back to front so the stacking stays familiar.
    let open = reader.read(true);
    let running: Vec<RunningWindow> = open.iter().map(|s| s.run.clone()).collect();
    let matches = matching::assign(&ws.windows, &running);
    let mut taken: HashSet<isize> = running.iter().map(|r| r.hwnd).collect();
    for i in (0..total).rev() {
        let (Some(j), Some((r, m))) = (matches[i], place(&ws.windows[i])) else { continue };
        let hwnd = HWND(running[j].hwnd as _);
        result[i] = Some(apply(hwnd, r, ws.windows[i].state, &m));
        placed[i] = Some(hwnd);
        progress(result.iter().flatten().count(), total);
    }

    // Then start what is missing. Windows of one app are opened one at a time, because many
    // programs reopen all their windows by themselves after the first launch.
    let mut groups: Vec<Vec<Pending>> = Vec::new();
    for i in 0..total {
        if result[i].is_some() {
            continue;
        }
        if !opt.launch_missing {
            result[i] = Some(Outcome::NotRunning);
            continue;
        }
        let p = Pending { index: i, launched: None };
        let same = |g: &Vec<Pending>| {
            let o = &ws.windows[g[0].index];
            ws.windows[i].folder.is_none() && o.folder.is_none() && matching::same_app(&o.app, &ws.windows[i].app)
        };
        match groups.iter_mut().find(|g| same(g)) {
            Some(g) => g.push(p),
            None => groups.push(vec![p]),
        }
    }
    let mut first_seen: HashMap<isize, Instant> = HashMap::new();
    let mut recheck: Vec<(usize, Instant)> = Vec::new();
    let mut opened: HashSet<usize> = HashSet::new();
    let mut quiet: Vec<Instant> = vec![Instant::now(); groups.len()];
    while groups.iter().any(|g| !g.is_empty()) || !recheck.is_empty() {
        let mut launched = false;
        for (g, group) in groups.iter_mut().enumerate() {
            // Launch the head of each group once the previous window has had time to settle.
            while let Some(p) = group.first_mut() {
                if p.launched.is_some() || Instant::now() < quiet[g] {
                    break;
                }
                let w = &ws.windows[p.index];
                // One of the project's files is already starting this app.
                let coming = !opened.contains(&g) && w.folder.is_none() && starting.iter().any(|a| matching::same_app(a, &w.app));
                opened.insert(g);
                match if coming { Ok(()) } else { start(w, installed, &opt) } {
                    Ok(()) => {
                        p.launched = Some(Instant::now());
                        launched = true;
                        break;
                    }
                    Err(o) => {
                        // Every other window of this app would fail the same way.
                        for p in group.drain(..) {
                            result[p.index] = Some(o);
                        }
                    }
                }
            }
        }
        sleep(Duration::from_millis(if launched { 60 } else { 120 }));

        if groups.iter().any(|g| !g.is_empty()) {
            let fresh: Vec<RunningWindow> = reader.read(false).into_iter().map(|s| s.run).filter(|r| !taken.contains(&r.hwnd)).collect();
            for (g, group) in groups.iter_mut().enumerate() {
                let wanted: Vec<SavedWindow> = group.iter().map(|p| ws.windows[p.index].clone()).collect();
                let got = matching::assign(&wanted, &fresh);
                for k in (0..group.len()).rev() {
                    let i = group[k].index;
                    if let Some(j) = got[k] {
                        let seen = *first_seen.entry(fresh[j].hwnd).or_insert_with(Instant::now);
                        // A different kind of window is probably a splash screen: give the real one a chance.
                        let sure = matching::same_class(&wanted[k].class, &fresh[j].class);
                        if taken.contains(&fresh[j].hwnd) || (!sure && seen.elapsed() < Duration::from_millis(2500)) {
                            continue;
                        }
                        let hwnd = HWND(fresh[j].hwnd as _);
                        if let Some((r, m)) = place(&ws.windows[i]) {
                            let o = apply(hwnd, r, ws.windows[i].state, &m);
                            result[i] = Some(if o == Outcome::Moved { Outcome::Launched } else { o });
                        } else {
                            result[i] = Some(Outcome::Launched);
                        }
                        placed[i] = Some(hwnd);
                        taken.insert(fresh[j].hwnd);
                        recheck.push((i, Instant::now() + Duration::from_millis(1200)));
                        quiet[g] = Instant::now() + Duration::from_millis(1200);
                        group.remove(k);
                    }
                }
                if group.first().is_some_and(|p| p.launched.is_some_and(|t| t.elapsed() > opt.launch_timeout)) {
                    for p in group.drain(..) {
                        result[p.index] = Some(Outcome::NoWindow);
                    }
                }
            }
            progress(result.iter().flatten().count(), total);
        }

        // Many programs move themselves to their own remembered place shortly after opening.
        let due: Vec<usize> = recheck.iter().filter(|r| Instant::now() >= r.1).map(|r| r.0).collect();
        recheck.retain(|r| !due.contains(&r.0));
        for i in due {
            let (Some(hwnd), Some((r, m))) = (placed[i], place(&ws.windows[i])) else { continue };
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                let o = apply(hwnd, r, ws.windows[i].state, &m);
                result[i] = Some(if o == Outcome::Moved { Outcome::Launched } else { o });
            } else {
                // It was a splash screen after all. Wait for the window that replaces it.
                placed[i] = None;
                result[i] = None;
                groups.push(vec![Pending { index: i, launched: Some(Instant::now()) }]);
                quiet.push(Instant::now());
            }
        }
    }

    let mine: HashSet<isize> = placed.iter().flatten().map(|h| h.0 as isize).collect();
    if ws.minimize_others {
        for h in app_windows(false) {
            let id = h.0 as isize;
            // Windows that the project's own files opened in are part of it.
            let ours = mine.contains(&id) || earlier.iter().find(|w| w.hwnd == id).is_none_or(|w| starting.iter().any(|a| matching::same_app(a, &w.app)));
            if !ours {
                unsafe {
                    let _ = ShowWindowAsync(h, SW_SHOWMINNOACTIVE);
                }
            }
        }
    }
    if opt.focus {
        restack(&placed);
    } else {
        unsafe {
            let now = GetForegroundWindow();
            if now != front && IsWindow(Some(front)).as_bool() {
                // Only the program in front may hand the focus on, so act as part of it for a moment.
                let (me, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(now, None));
                let joined = !IsHungAppWindow(now).as_bool() && AttachThreadInput(me, them, true).as_bool();
                let _ = SetForegroundWindow(front);
                if joined {
                    let _ = AttachThreadInput(me, them, false);
                }
            }
        }
    }
    Report {
        trouble,
        workspace: ws.name.clone(),
        windows: ws.windows.iter().zip(result).map(|(w, o)| (w.app.name.clone(), o.unwrap_or(Outcome::NoWindow))).collect(),
    }
}

/// Puts the windows back in their saved front-to-back order and focuses the front one.
fn restack(front_to_back: &[Option<HWND>]) {
    unsafe {
        let stack: Vec<HWND> = front_to_back
            .iter()
            .flatten()
            .copied()
            .filter(|&h| IsWindow(Some(h)).as_bool() && !IsIconic(h).as_bool() && !IsHungAppWindow(h).as_bool())
            .filter(|&h| GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0)
            .collect();
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
        if let Some(&front) = stack.first() {
            let _ = SetWindowPos(front, Some(HWND_TOP), 0, 0, 0, 0, flags);
            let _ = SetForegroundWindow(front);
        }
        for pair in stack.windows(2) {
            let _ = SetWindowPos(pair[1], Some(pair[0]), 0, 0, 0, 0, flags);
        }
    }
}
