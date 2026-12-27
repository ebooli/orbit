//! Windows, messages and the actions behind every button.
use crate::gfx::*;
use crate::icons::Icons;
use crate::index::Indexer;
use crate::palette::{self, Palette};
use crate::settings::{self, Page, SettingsView};
use crate::tray::{self, WM_TRAY};
use crate::ui::*;
use crate::util::*;
use crate::{shell, wm};
use orbit_core::config::Settings;
use orbit_core::hotkey::Hotkey;
use orbit_core::model::*;
use orbit_core::search::Usage;
use orbit_core::store;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_WAKE: u32 = WM_APP + 2;
const TIMER_TRIM: usize = 1;
const TIMER_TOAST: usize = 2;
const HOTKEY_ID: i32 = 1;
const FALLBACK_HOTKEY: &str = "Ctrl+Shift+Space";
pub const MAIN_CLASS: PCWSTR = w!("OrbitMain");
const PALETTE_CLASS: PCWSTR = w!("OrbitPalette");
const SETTINGS_CLASS: PCWSTR = w!("OrbitSettings");

#[derive(Debug)]
pub enum Action {
    HidePalette,
    Settings,
    Open(String),
    Reveal(String),
    Used(String),
    Rescan,
    Quit,
    Save(String),
    Update(String),
    Restore(String),
    Rename(String, String),
    Delete(String),
    UndoDelete,
    MinimizeOthers(String, bool),
    RemoveWindow(String, usize),
    AddFolder,
    RemoveFolder(usize),
    RemoveSite(usize),
    SettingsChanged,
    Recording(bool),
    SetHotkey(Hotkey),
    Autostart(bool),
    OpenData,
}

pub struct Toast {
    pub text: String,
    pub details: Vec<String>,
    pub undo: Option<(usize, Workspace)>,
}

/// Everything both windows can see.
pub struct Shared {
    pub settings: Settings,
    pub workspaces: WorkspaceFile,
    pub usage: Usage,
    pub indexer: Indexer,
    pub icons: Icons,
    pub restoring: Option<(usize, usize)>,
    pub restoring_id: Option<String>,
    pub toast: Option<Toast>,
    pub hotkey_ok: bool,
    pub autostart: bool,
    pub backdrop: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Which {
    Palette,
    Settings,
}

enum Ev {
    Paint(Which),
    Size(Which),
    Dpi(Which, RECT),
    Active(Which, bool),
    Close(Which),
    Key(Which, Key),
    Char(Which, char),
    Move(Which, (i32, i32)),
    Leave(Which),
    Down(Which),
    Up(Which),
    Wheel(Which, f32),
    Hotkey,
    Tray(u32),
    TrayGone,
    Wake,
    Timer(usize),
    Command(String),
}

/// Results from worker threads.
enum Job {
    Progress(usize, usize),
    Restored(wm::Report),
    Folder(String),
    Failed(String, String),
}

struct View {
    hwnd: HWND,
    surface: Option<Surface>,
    ui: UiState,
    input: Input,
    visible: bool,
    dirty: bool,
}

impl View {
    fn new() -> View {
        View { hwnd: HWND::default(), surface: None, ui: UiState::default(), input: Input::default(), visible: false, dirty: false }
    }
    fn dpi(&self) -> u32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96)
    }
}

pub struct App {
    main: HWND,
    gfx: Gfx,
    sh: Shared,
    palette_view: View,
    settings_view: View,
    palette: Palette,
    settings: SettingsView,
    dir: PathBuf,
    jobs: Receiver<Job>,
    tx: Sender<Job>,
    previous: HWND,
    quit: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static SURROGATE: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

/// Window procedures only queue events. Windows calls them again from inside many API calls,
/// and handling events here, one at a time, keeps that from ever touching half-updated state.
fn drain() {
    APP.with(|a| {
        let Ok(mut a) = a.try_borrow_mut() else { return };
        let Some(app) = a.as_mut() else { return };
        while let Some(e) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
            app.handle(e);
        }
        if app.quit {
            unsafe { PostQuitMessage(0) };
        }
    })
}

fn push(e: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_back(e));
    drain();
}

fn wake(main: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(main as _)), WM_WAKE, WPARAM(0), LPARAM(0));
    }
}

fn windows_build() -> u32 {
    let mut v = [0u16; 16];
    let mut n = 32u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(v.as_mut_ptr() as _),
            Some(&mut n),
        )
    };
    if r == ERROR_SUCCESS { from_wide(&v).parse().unwrap_or(0) } else { 0 }
}

/// The "Transparency effects" switch in Windows settings.
fn windows_allows_transparency() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        );
    }
    v != 0
}

fn windows_animates() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default());
    }
    on.as_bool()
}

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

fn autostart_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Orbit"), RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

fn set_autostart(on: bool) -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None) != ERROR_SUCCESS {
            return false;
        }
        let r = if on {
            let exe = std::env::current_exe().unwrap_or_default();
            let cmd: Vec<u8> = format!("\"{}\" --background\0", exe.display()).encode_utf16().flat_map(u16::to_le_bytes).collect();
            RegSetValueExW(key, w!("Orbit"), None, REG_SZ, Some(&cmd))
        } else {
            RegDeleteValueW(key, w!("Orbit"))
        };
        let _ = RegCloseKey(key);
        r == ERROR_SUCCESS
    }
}

fn attr<T>(hwnd: HWND, a: DWMWINDOWATTRIBUTE, v: T) -> bool {
    unsafe { DwmSetWindowAttribute(hwnd, a, &v as *const _ as _, size_of::<T>() as u32).is_ok() }
}

/// Asks the compositor for a blurred backdrop. Only Windows 11 22H2 and later can do it.
fn set_backdrop(hwnd: HWND, on: bool, kind: DWM_SYSTEMBACKDROP_TYPE) -> bool {
    if windows_build() < 22621 {
        return false;
    }
    let ok = attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, if on { kind.0 } else { DWMSBT_NONE.0 });
    let m = if on { -1 } else { 0 };
    let margins = MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m };
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins).is_ok() && ok }
}

impl App {
    fn view(&mut self, w: Which) -> &mut View {
        match w {
            Which::Palette => &mut self.palette_view,
            Which::Settings => &mut self.settings_view,
        }
    }

    fn save_settings(&mut self) {
        self.write("settings.json", |a| store::save(&a.dir.join("settings.json"), &a.sh.settings));
    }
    fn save_workspaces(&mut self) {
        self.write("workspaces.json", |a| store::save(&a.dir.join("workspaces.json"), &a.sh.workspaces));
    }
    fn write(&mut self, name: &str, f: impl Fn(&App) -> std::io::Result<()>) {
        if let Err(e) = f(self) {
            self.toast("Your change could not be saved", vec![format!("Writing {name} failed: {e}")], None);
        }
    }

    fn toast(&mut self, text: &str, details: Vec<String>, undo: Option<(usize, Workspace)>) {
        // Someone looking at the settings window sees it there; otherwise only problems interrupt.
        if !self.settings_view.visible && !details.is_empty() {
            tray::notify(self.main, text, &details.join("\n"));
        }
        let ms = 5000 + details.len() as u32 * 2500;
        self.sh.toast = Some(Toast { text: text.into(), details, undo });
        self.settings_view.ui.set_anim(id("toast"), 0.0);
        self.settings_view.dirty = true;
        unsafe { SetTimer(Some(self.main), TIMER_TOAST, ms, None) };
    }

    fn apply_appearance(&mut self) {
        let on = self.sh.settings.transparency && windows_allows_transparency();
        let a = set_backdrop(self.palette_view.hwnd, on, DWMSBT_TRANSIENTWINDOW);
        if !self.settings_view.hwnd.is_invalid() {
            set_backdrop(self.settings_view.hwnd, on, DWMSBT_MAINWINDOW);
        }
        self.sh.backdrop = a;
        // Before Windows 11 there is no blur to ask for, so the whole palette is made faintly clear.
        let h = self.palette_view.hwnd;
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let layered = WS_EX_LAYERED.0 as isize;
            if on && !a {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex | layered);
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 245, LWA_ALPHA);
            } else if ex & layered != 0 {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !layered);
            }
        }
        self.palette_view.dirty = true;
        self.settings_view.dirty = true;
    }

    fn register_hotkey(&mut self) -> bool {
        unsafe {
            let _ = UnregisterHotKey(Some(self.main), HOTKEY_ID);
            self.sh.hotkey_ok = Hotkey::parse(&self.sh.settings.hotkey)
                .is_some_and(|k| RegisterHotKey(Some(self.main), HOTKEY_ID, HOT_KEY_MODIFIERS(k.mods) | MOD_NOREPEAT, k.vk).is_ok());
        }
        tray::set_tip(self.main, &self.tip());
        self.sh.hotkey_ok
    }

    fn tip(&self) -> String {
        match self.sh.restoring {
            Some((d, n)) => format!("Orbit: restoring {d} of {n}"),
            None if self.sh.hotkey_ok => format!("Orbit ({})", self.sh.settings.hotkey),
            None => "Orbit".into(),
        }
    }

    fn show_palette(&mut self, query: Option<&str>) {
        unsafe {
            let _ = KillTimer(Some(self.main), TIMER_TRIM);
            let front = GetForegroundWindow();
            if front != self.palette_view.hwnd {
                self.previous = front;
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let k = dx as f32 / 96.0;
            let (pw, ph) = ((palette::W * k).round() as i32, (palette::H * k).round() as i32);
            let a = mi.rcWork;
            let x = a.left + (a.right - a.left - pw) / 2;
            let y = a.top + ((a.bottom - a.top - ph) as f32 * 0.36) as i32;
            let h = self.palette_view.hwnd;
            // Twice, because the first move can cross to a monitor with a different scale.
            for _ in 0..2 {
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE);
            }
            self.palette.open(&mut self.palette_view.ui, &self.sh);
            if let Some(q) = query {
                self.palette.query = q.into();
                self.palette_view.ui.put_caret_at_end(id("palette-query"), q);
                self.palette.refresh(&self.sh);
            }
            self.palette_view.input = Input::default();
            self.palette_view.visible = true;
            let _ = ShowWindow(h, SW_SHOW);
            self.frame(Which::Palette);
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(Some(h));
        }
        self.sh.indexer.opened();
    }

    fn hide_palette(&mut self, give_back: bool) {
        if !self.palette_view.visible {
            return;
        }
        self.palette_view.visible = false;
        unsafe {
            if give_back && IsWindow(Some(self.previous)).as_bool() {
                let _ = SetForegroundWindow(self.previous);
            }
            let _ = ShowWindow(self.palette_view.hwnd, SW_HIDE);
            SetTimer(Some(self.main), TIMER_TRIM, 4000, None);
        }
    }

    fn show_settings(&mut self, page: Option<Page>) {
        if let Some(p) = page {
            self.settings.go(p);
        }
        unsafe {
            let _ = KillTimer(Some(self.main), TIMER_TRIM);
            if self.settings_view.hwnd.is_invalid() {
                let inst = GetModuleHandleW(None).unwrap_or_default();
                let Ok(h) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    SETTINGS_CLASS,
                    w!("Orbit"),
                    WS_OVERLAPPEDWINDOW,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    960,
                    680,
                    None,
                    None,
                    Some(inst.into()),
                    None,
                ) else {
                    return;
                };
                self.settings_view.hwnd = h;
                attr(h, DWMWA_USE_IMMERSIVE_DARK_MODE, 1i32);
                let k = self.settings_view.dpi() as f32 / 96.0;
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
                let a = mi.rcWork;
                let (w, ht) = (((980.0 * k) as i32).min(a.right - a.left), ((690.0 * k) as i32).min(a.bottom - a.top));
                let _ = SetWindowPos(h, None, a.left + (a.right - a.left - w) / 2, a.top + (a.bottom - a.top - ht) / 2, w, ht, SWP_NOZORDER | SWP_NOACTIVATE);
                self.apply_appearance();
            }
            let h = self.settings_view.hwnd;
            self.settings_view.visible = true;
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            self.frame(Which::Settings);
            let _ = SetForegroundWindow(h);
        }
        self.sh.autostart = autostart_enabled();
    }

    fn close_settings(&mut self) {
        if self.settings.recording {
            self.settings.recording = false;
            self.register_hotkey();
        }
        self.settings_view.visible = false;
        unsafe {
            let _ = ShowWindow(self.settings_view.hwnd, SW_HIDE);
            SetTimer(Some(self.main), TIMER_TRIM, 1500, None);
        }
    }

    /// Draws one window and carries out whatever was clicked or typed.
    fn frame(&mut self, which: Which) {
        let animate = self.sh.settings.animations && windows_animates();
        let see_through = self.sh.backdrop && self.sh.settings.transparency;
        let theme = Theme::new(&self.sh.settings, see_through);
        let v = match which {
            Which::Palette => &mut self.palette_view,
            Which::Settings => &mut self.settings_view,
        };
        if !v.visible || v.hwnd.is_invalid() {
            return;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(v.hwnd, &mut rc);
        }
        let (w, h, dpi) = (rc.right, rc.bottom, v.dpi());
        if w <= 0 || h <= 0 {
            return;
        }
        if v.surface.as_ref().is_none_or(|s| s.px != (w, h) || s.dpi != dpi) {
            v.surface = Surface::new(&self.gfx, w, h, dpi).ok();
        }
        let Some(surface) = &v.surface else { return };
        let k = dpi as f32 / 96.0;
        let busy = v.input.pressed || v.input.released || v.input.wheel != 0.0 || !v.input.keys.is_empty() || !v.input.chars.is_empty();
        v.dirty = false;
        v.ui.begin(animate);
        let mut acts = Vec::new();
        let drawn = surface.paint(&self.gfx, theme.panel, |p| {
            let mut ui = Ui { p, i: &mut v.input, s: &mut v.ui, t: theme, view: None };
            acts = match which {
                Which::Palette => self.palette.frame(&mut ui, &self.sh),
                Which::Settings => self.settings.frame(&mut ui, &mut self.sh, (w as f32 / k, h as f32 / k)),
            };
            if which == Which::Palette {
                p.group(1.0, 0.0, 0.0);
                p.stroke(R::new(0.0, 0.0, w as f32 / k, h as f32 / k), 8.0, 1.0, theme.line);
            }
        });
        v.ui.end(&mut v.input);
        // A click or key changes state while the frame is being drawn, so draw once more.
        v.ui.animating |= busy;
        if drawn.is_err() {
            // The device was lost. Build everything again next time.
            v.surface = None;
            v.dirty = true;
        } else {
            surface.present_to(v.hwnd);
        }
        unsafe {
            if v.input.mouse.is_some() {
                let c = if v.ui.ibeam { IDC_IBEAM } else if v.ui.hand { IDC_HAND } else { IDC_ARROW };
                SetCursor(LoadCursorW(None, c).ok());
            }
            if let Some((x, y)) = v.ui.caret_pos.filter(|_| busy) {
                let imc = ImmGetContext(v.hwnd);
                if !imc.is_invalid() {
                    let form = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x: (x * k) as i32, y: ((y - 26.0) * k) as i32 }, ..Default::default() };
                    let _ = ImmSetCompositionWindow(imc, &form);
                    let _ = ImmReleaseContext(v.hwnd, imc);
                }
            }
        }
        for a in acts {
            self.act(a);
        }
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.sh.workspaces.workspaces.iter().position(|w| w.id == id)
    }

    fn capture(&mut self) -> Workspace {
        let mut ws = wm::capture(&self.sh.indexer.get().installed);
        // Orbit's own windows never belong to a workspace.
        ws.windows.retain(|w| !w.app.exe.is_empty() || w.app.aumid.is_some());
        ws
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::HidePalette => self.hide_palette(true),
            Action::Settings => {
                self.hide_palette(false);
                self.show_settings(None);
            }
            Action::Open(t) => {
                let tx = self.tx.clone();
                let main = self.main.0 as isize;
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                std::thread::spawn(move || {
                    com_init();
                    if let Err(e) = shell::open(&t, "") {
                        let name = t.rsplit('\\').next().unwrap_or(&t).to_string();
                        let _ = tx.send(Job::Failed(format!("{name} could not be opened"), e.message()));
                        wake(main);
                    }
                });
            }
            Action::Reveal(t) => {
                std::thread::spawn(move || {
                    com_init();
                    let _ = shell::reveal(&t);
                });
            }
            Action::Used(t) => {
                self.sh.usage.record(&t, now_secs());
                let _ = store::save(&self.dir.join("usage.json"), &self.sh.usage);
            }
            Action::Rescan => self.sh.indexer.rescan(),
            Action::Quit => self.quit = true,
            Action::Save(name) => {
                let mut ws = self.capture();
                if ws.windows.is_empty() {
                    self.toast("Nothing to save", vec!["Open the windows you want to remember first.".into()], None);
                    return;
                }
                ws.name = name;
                let count = crate::map::plural(ws.windows.len(), "window");
                match self.sh.workspaces.workspaces.iter_mut().find(|w| w.name.eq_ignore_ascii_case(&ws.name)) {
                    Some(old) => {
                        ws.id = old.id.clone();
                        ws.minimize_others = old.minimize_others;
                        *old = ws.clone();
                    }
                    None => {
                        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
                        ws.id = format!("{nanos:x}");
                        self.sh.workspaces.workspaces.insert(0, ws.clone());
                    }
                }
                self.save_workspaces();
                let text = format!("Saved {} with {count}", ws.name);
                if !self.settings_view.visible {
                    tray::notify(self.main, &text, "Restore it from the palette or the tray.");
                }
                self.toast(&text, vec![], None);
            }
            Action::Update(i) => {
                if let Some(n) = self.find(&i) {
                    let new = self.capture();
                    let old = &mut self.sh.workspaces.workspaces[n];
                    if new.windows.is_empty() {
                        self.toast("Nothing to save", vec!["Open the windows you want to remember first.".into()], None);
                        return;
                    }
                    *old = Workspace { id: old.id.clone(), name: old.name.clone(), minimize_others: old.minimize_others, ..new };
                    let text = format!("Updated {}", old.name);
                    self.settings_view.ui.set_anim(id(&format!("card{i}")), 0.0);
                    self.save_workspaces();
                    self.toast(&text, vec![], None);
                }
            }
            Action::Restore(i) => {
                if self.sh.restoring.is_some() {
                    return;
                }
                let Some(n) = self.find(&i) else { return };
                let ws = self.sh.workspaces.workspaces[n].clone();
                let installed = self.sh.indexer.get().installed.clone();
                let opt = wm::Options { launch_missing: self.sh.settings.launch_missing, reuse_arguments: self.sh.settings.reuse_arguments, ..Default::default() };
                self.sh.restoring = Some((0, ws.windows.len()));
                self.sh.restoring_id = Some(i);
                let (tx, main) = (self.tx.clone(), self.main.0 as isize);
                std::thread::spawn(move || {
                    com_init();
                    let report = wm::restore(&ws, &installed, opt, &|d, t| {
                        let _ = tx.send(Job::Progress(d, t));
                        wake(main);
                    });
                    let _ = tx.send(Job::Restored(report));
                    wake(main);
                });
            }
            Action::Rename(i, name) => {
                if let Some(n) = self.find(&i) {
                    self.sh.workspaces.workspaces[n].name = name;
                    self.save_workspaces();
                }
            }
            Action::Delete(i) => {
                if let Some(n) = self.find(&i) {
                    let ws = self.sh.workspaces.workspaces.remove(n);
                    self.save_workspaces();
                    let text = format!("Deleted {}", ws.name);
                    self.toast(&text, vec![], Some((n, ws)));
                }
            }
            Action::UndoDelete => {
                if let Some((n, ws)) = self.sh.toast.take().and_then(|t| t.undo) {
                    let list = &mut self.sh.workspaces.workspaces;
                    list.insert(n.min(list.len()), ws);
                    self.save_workspaces();
                }
            }
            Action::MinimizeOthers(i, on) => {
                if let Some(n) = self.find(&i) {
                    self.sh.workspaces.workspaces[n].minimize_others = on;
                    self.save_workspaces();
                }
            }
            Action::RemoveWindow(i, k) => {
                if let Some(n) = self.find(&i) {
                    let list = &mut self.sh.workspaces.workspaces[n].windows;
                    if k < list.len() && list.len() > 1 {
                        list.remove(k);
                        self.save_workspaces();
                    } else {
                        self.act(Action::Delete(i));
                    }
                }
            }
            Action::AddFolder => {
                let (tx, main, owner) = (self.tx.clone(), self.main.0 as isize, self.settings_view.hwnd.0 as isize);
                // On its own thread, so that the rest of Orbit keeps working behind the dialog.
                std::thread::spawn(move || {
                    com_init();
                    if let Some(f) = shell::pick_folder(Some(HWND(owner as _))) {
                        let _ = tx.send(Job::Folder(f));
                        wake(main);
                    }
                });
            }
            Action::RemoveFolder(i) => {
                if let Some(f) = self.sh.settings.folders.as_mut().filter(|f| i < f.len()) {
                    f.remove(i);
                    self.act(Action::SettingsChanged);
                }
            }
            Action::RemoveSite(i) => {
                if i < self.sh.settings.sites.len() {
                    self.sh.settings.sites.remove(i);
                    self.act(Action::SettingsChanged);
                }
            }
            Action::SettingsChanged => {
                self.save_settings();
                self.sh.indexer.configure(&self.sh.settings);
                self.apply_appearance();
            }
            Action::Recording(on) => {
                if on {
                    unsafe {
                        let _ = UnregisterHotKey(Some(self.main), HOTKEY_ID);
                    }
                } else {
                    self.register_hotkey();
                }
            }
            Action::SetHotkey(k) => {
                let old = std::mem::replace(&mut self.sh.settings.hotkey, k.to_string());
                if self.register_hotkey() {
                    self.save_settings();
                } else {
                    self.sh.settings.hotkey = old.clone();
                    self.register_hotkey();
                    self.toast(&format!("{k} is taken"), vec![format!("Another program already uses it, so the shortcut is still {old}.")], None);
                }
            }
            Action::Autostart(on) => {
                if !set_autostart(on) {
                    self.toast("Startup could not be changed", vec!["Windows refused the change.".into()], None);
                }
                self.sh.autostart = autostart_enabled();
            }
            Action::OpenData => self.act(Action::Open(self.dir.to_string_lossy().to_string())),
        }
        self.settings_view.dirty = true;
    }

    fn command(&mut self, c: &str) {
        let (verb, rest) = c.split_once('\n').unwrap_or((c, ""));
        match verb {
            "settings" => self.show_settings(None),
            "quit" => self.quit = true,
            "background" => {}
            "save" if !rest.is_empty() => self.act(Action::Save(rest.into())),
            "restore" => match self.sh.workspaces.workspaces.iter().find(|w| w.name.eq_ignore_ascii_case(rest)).map(|w| w.id.clone()) {
                Some(i) => self.act(Action::Restore(i)),
                None => self.toast("Workspace not found", vec![format!("There is no workspace called {rest}.")], None),
            },
            _ => self.show_palette(None),
        }
    }

    fn handle(&mut self, e: Ev) {
        match e {
            Ev::Paint(w) => self.frame(w),
            Ev::Size(w) => self.frame(w),
            Ev::Dpi(w, r) => {
                if w == Which::Settings {
                    unsafe {
                        let _ = SetWindowPos(self.settings_view.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
                self.view(w).dirty = true;
            }
            Ev::Active(Which::Palette, false) => self.hide_palette(false),
            Ev::Active(w, on) => {
                if !on && w == Which::Settings && self.settings.recording {
                    self.settings.recording = false;
                    self.register_hotkey();
                }
                self.view(w).dirty = true;
            }
            Ev::Close(Which::Palette) => self.hide_palette(true),
            Ev::Close(Which::Settings) => self.close_settings(),
            Ev::Key(w, k) => {
                if w == Which::Settings && k.is(VK_ESCAPE) && !self.settings.recording && self.settings_view.ui.focus.is_none() {
                    self.close_settings();
                    return;
                }
                self.view(w).input.keys.push(k);
                self.frame(w);
            }
            Ev::Char(w, c) => {
                self.view(w).input.chars.push(c);
                self.frame(w);
            }
            Ev::Move(w, (x, y)) => {
                let v = self.view(w);
                let k = v.dpi() as f32 / 96.0;
                v.input.mouse = Some((x as f32 / k, y as f32 / k));
                v.dirty = true;
            }
            Ev::Leave(w) => {
                let v = self.view(w);
                if !v.input.down {
                    v.input.mouse = None;
                }
                v.dirty = true;
            }
            Ev::Down(w) => {
                let v = self.view(w);
                v.input.down = true;
                v.input.pressed = true;
                self.frame(w);
            }
            Ev::Up(w) => {
                let v = self.view(w);
                v.input.down = false;
                v.input.released = true;
                self.frame(w);
            }
            Ev::Wheel(w, d) => {
                let v = self.view(w);
                v.input.wheel += d;
                v.dirty = true;
            }
            Ev::Hotkey => {
                if self.palette_view.visible {
                    self.hide_palette(true);
                } else {
                    self.show_palette(None);
                }
            }
            Ev::Tray(m) => match m {
                WM_LBUTTONUP => self.show_palette(None),
                WM_CONTEXTMENU => match tray::menu(self.main, &self.sh.workspaces.workspaces, &self.sh.settings.hotkey) {
                    Some(tray::Choice::Palette) => self.show_palette(None),
                    Some(tray::Choice::Save) => self.show_palette(Some("save ")),
                    Some(tray::Choice::Settings) => self.show_settings(None),
                    Some(tray::Choice::Quit) => self.quit = true,
                    Some(tray::Choice::Workspace(i)) => {
                        if let Some(i) = self.sh.workspaces.workspaces.get(i).map(|w| w.id.clone()) {
                            self.act(Action::Restore(i));
                        }
                    }
                    None => {}
                },
                _ => {}
            },
            Ev::TrayGone => tray::add(self.main, &self.tip()),
            Ev::Wake => self.woken(),
            Ev::Timer(TIMER_TOAST) => {
                unsafe {
                    let _ = KillTimer(Some(self.main), TIMER_TOAST);
                }
                self.sh.toast = None;
                self.settings_view.dirty = true;
            }
            Ev::Timer(TIMER_TRIM) => {
                unsafe {
                    let _ = KillTimer(Some(self.main), TIMER_TRIM);
                }
                self.trim();
            }
            Ev::Timer(_) => {}
            Ev::Command(c) => self.command(&c),
        }
    }

    fn woken(&mut self) {
        self.sh.icons.collect();
        while let Ok(j) = self.jobs.try_recv() {
            match j {
                Job::Progress(d, t) => {
                    self.sh.restoring = Some((d, t));
                    tray::set_tip(self.main, &self.tip());
                }
                Job::Restored(r) => {
                    self.sh.restoring = None;
                    self.sh.restoring_id = None;
                    tray::set_tip(self.main, &self.tip());
                    self.toast(&r.headline(), r.problems(), None);
                }
                Job::Folder(f) => {
                    let list = self.sh.settings.folders.get_or_insert_with(Vec::new);
                    if !list.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
                        list.push(f);
                        self.act(Action::SettingsChanged);
                    }
                }
                Job::Failed(title, why) => self.toast(&title, vec![why], None),
            }
        }
        if self.palette_view.visible {
            self.palette.refresh(&self.sh);
            self.palette_view.dirty = true;
        } else if !self.settings_view.visible {
            unsafe { SetTimer(Some(self.main), TIMER_TRIM, 3000, None) };
        }
        self.settings_view.dirty = true;
    }

    /// Gives memory back once both windows are out of sight.
    fn trim(&mut self) {
        if !self.palette_view.visible {
            self.palette_view.surface = None;
        }
        if !self.settings_view.visible {
            self.settings_view.surface = None;
        }
        if !self.palette_view.visible && !self.settings_view.visible {
            self.sh.icons.clear();
            unsafe {
                let _ = K32EmptyWorkingSet(GetCurrentProcess());
            }
        }
    }

    /// Draws windows that need it. Returns false when there is nothing left to do.
    fn tick(&mut self) -> bool {
        let mut any = false;
        for w in [Which::Palette, Which::Settings] {
            let v = self.view(w);
            if v.visible && (v.dirty || v.ui.animating) && !unsafe { IsIconic(v.hwnd) }.as_bool() {
                any = true;
                self.frame(w);
            }
        }
        any
    }
}

fn key(vk: usize) -> Key {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    Key { vk: vk as u32, ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) }
}

unsafe extern "system" fn view_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let which = if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_POPUP.0 != 0 { Which::Palette } else { Which::Settings };
    let at = || ((lp.0 & 0xFFFF) as i16 as i32, (lp.0 >> 16 & 0xFFFF) as i16 as i32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            push(Ev::Paint(which));
        }
        WM_ERASEBKGND => return LRESULT(1),
        // The palette draws its own edge. Keeping the frame style is what earns it a shadow and blur.
        WM_NCCALCSIZE if which == Which::Palette => {}
        WM_NCPAINT if which == Which::Palette => {}
        WM_NCACTIVATE if which == Which::Palette => return LRESULT(1),
        WM_NCHITTEST if which == Which::Palette => return LRESULT(HTCLIENT as isize),
        WM_GETMINMAXINFO => {
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            if which == Which::Palette {
                info.ptMinTrackSize = POINT { x: 1, y: 1 };
            } else {
                let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                info.ptMinTrackSize = POINT { x: (settings::MIN_W * k) as i32, y: (settings::MIN_H * k) as i32 };
            }
        }
        WM_SIZE => push(Ev::Size(which)),
        WM_DPICHANGED => push(Ev::Dpi(which, *(lp.0 as *const RECT))),
        WM_ACTIVATE => {
            push(Ev::Active(which, wp.0 & 0xFFFF != 0));
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CLOSE => push(Ev::Close(which)),
        WM_KEYDOWN => push(Ev::Key(which, key(wp.0))),
        WM_SYSKEYDOWN => {
            // Alt+F4 and friends still work; everything is also reported, for the shortcut recorder.
            push(Ev::Key(which, key(wp.0)));
            if wp.0 as u16 == VK_F4.0 {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        // Alt alone or Alt+Space must not open the hidden window menu.
        WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_KEYMENU as usize => {}
        WM_SYSCHAR => {}
        WM_CHAR => {
            let u = wp.0 as u16;
            let hi = SURROGATE.replace(0);
            if (0xD800..0xDC00).contains(&u) {
                SURROGATE.set(u);
            } else {
                let units = if hi != 0 { vec![hi, u] } else { vec![u] };
                for c in char::decode_utf16(units).flatten().filter(|c| !c.is_control()) {
                    push(Ev::Char(which, c));
                }
            }
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            push(Ev::Move(which, at()));
        }
        WM_MOUSELEAVE => push(Ev::Leave(which)),
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            push(Ev::Move(which, at()));
            push(Ev::Down(which));
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            push(Ev::Move(which, at()));
            push(Ev::Up(which));
        }
        WM_MOUSEWHEEL => push(Ev::Wheel(which, (wp.0 >> 16) as u16 as i16 as f32 / 120.0)),
        WM_SETCURSOR if lp.0 as u32 & 0xFFFF == HTCLIENT => return LRESULT(1),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => push(Ev::Hotkey),
        WM_TRAY => push(Ev::Tray(lp.0 as u32 & 0xFFFF)),
        WM_WAKE => push(Ev::Wake),
        WM_TIMER => push(Ev::Timer(wp.0)),
        WM_COPYDATA => {
            let d = &*(lp.0 as *const COPYDATASTRUCT);
            if !d.lpData.is_null() && d.cbData < 4096 {
                let text = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
                push(Ev::Command(String::from_utf8_lossy(text).into()));
            }
            return LRESULT(1);
        }
        m if m != 0 && m == TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed) => push(Ev::TrayGone),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

fn first_run_folders() -> Vec<String> {
    [&FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads]
        .into_iter()
        .filter_map(known_folder)
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

/// Turns command-line arguments into one of the commands `App::command` understands.
pub fn parse_command(args: &[String]) -> String {
    let rest = args.get(1..).unwrap_or_default().join(" ");
    match args.first().map(String::as_str) {
        Some("--settings") => "settings".into(),
        Some("--quit") => "quit".into(),
        Some("--background") => "background".into(),
        Some("--save") => format!("save\n{rest}"),
        Some("--restore") => format!("restore\n{rest}"),
        _ => "palette".into(),
    }
}

/// Hands the command to an Orbit that is already running.
fn forward(command: &str) -> bool {
    unsafe {
        // The other copy may still be starting.
        for _ in 0..40 {
            if let Ok(h) = FindWindowW(MAIN_CLASS, None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let d = COPYDATASTRUCT { dwData: 1, cbData: command.len() as u32, lpData: command.as_ptr() as _ };
                SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 5000, None);
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    false
}

pub fn run(args: &[String]) -> windows::core::Result<()> {
    let command = parse_command(args);
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex = CreateMutexW(None, false, w!(r"Local\OrbitSingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            forward(&command);
            return Ok(());
        }
        if command == "quit" {
            return Ok(());
        }
        com_init();
        tray::dark_menus();
        let inst = GetModuleHandleW(None)?;
        let class = |name: PCWSTR, proc: WNDPROC| {
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: proc,
                hInstance: inst.into(),
                hIcon: tray::app_icon(GetSystemMetrics(SM_CXICON)),
                hIconSm: tray::app_icon(GetSystemMetrics(SM_CXSMICON)),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: name,
                ..Default::default()
            })
        };
        class(MAIN_CLASS, Some(main_proc));
        class(PALETTE_CLASS, Some(view_proc));
        class(SETTINGS_CLASS, Some(view_proc));
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), std::sync::atomic::Ordering::Relaxed);

        // A hidden top-level window rather than a message-only one, which would miss TaskbarCreated.
        let main = CreateWindowExW(WS_EX_TOOLWINDOW, MAIN_CLASS, w!("Orbit"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None)?;
        let ph = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PALETTE_CLASS,
            w!("Orbit search"),
            WS_POPUP | WS_THICKFRAME,
            0,
            0,
            palette::W as i32,
            palette::H as i32,
            None,
            None,
            Some(inst.into()),
            None,
        )?;
        attr(ph, DWMWA_USE_IMMERSIVE_DARK_MODE, 1i32);
        attr(ph, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
        attr(ph, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);

        let dir = data_dir();
        let mut settings: Settings = store::load(&dir.join("settings.json"));
        let first_run = settings.folders.is_none();
        if first_run {
            settings.folders = Some(first_run_folders());
        }
        let raw = main.0 as isize;
        let (tx, jobs) = channel();
        let mut app = App {
            main,
            gfx: Gfx::new()?,
            sh: Shared {
                indexer: Indexer::start(settings.clone(), move || wake(raw)),
                icons: Icons::start(move || wake(raw)),
                settings,
                workspaces: store::load(&dir.join("workspaces.json")),
                usage: store::load(&dir.join("usage.json")),
                restoring: None,
                restoring_id: None,
                toast: None,
                hotkey_ok: false,
                autostart: false,
                backdrop: false,
            },
            palette_view: View::new(),
            settings_view: View::new(),
            palette: Palette::default(),
            settings: SettingsView::default(),
            dir,
            jobs,
            tx,
            previous: HWND::default(),
            quit: false,
        };
        app.palette_view.hwnd = ph;
        app.apply_appearance();
        tray::add(main, "Orbit");
        if !app.register_hotkey() {
            let wanted = app.sh.settings.hotkey.clone();
            if first_run {
                app.sh.settings.hotkey = FALLBACK_HOTKEY.into();
                app.register_hotkey();
            }
            let now = if app.sh.hotkey_ok { format!("Orbit uses {} instead.", app.sh.settings.hotkey) } else { "Choose another shortcut in settings.".into() };
            tray::notify(main, &format!("{wanted} is used by another program"), &now);
        }
        if first_run {
            app.save_settings();
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        push(Ev::Command(if first_run && command != "background" { "settings".into() } else { command }));

        let mut msg = MSG::default();
        'run: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let started = Instant::now();
            let drew = APP.with(|a| a.borrow_mut().as_mut().is_some_and(|a| a.tick()));
            drain();
            if drew {
                // Wait for the screen to refresh. Without a compositor, or on a very fast
                // display, a short sleep keeps this from using a whole core.
                let _ = DwmFlush();
                let spent = started.elapsed();
                if spent < Duration::from_millis(7) {
                    std::thread::sleep(Duration::from_millis(7) - spent);
                }
            } else {
                let _ = WaitMessage();
            }
        }
        tray::remove(main);
        APP.with(|a| a.borrow_mut().take());
        let _ = CloseHandle(mutex);
    }
    Ok(())
}
