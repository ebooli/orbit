//! Windows, messages and the actions behind every button.
use crate::ai::{self, Do};
use crate::gfx::*;
use crate::icons::Icons;
use crate::index::Indexer;
use crate::palette::{self, Ask as Question, AskState, Palette};
use crate::settings::{self, Page, SettingsView};
use crate::tray::{self, WM_TRAY};
use crate::ui::*;
use crate::util::*;
use crate::recorder::{self, Ask, Got};
use crate::shell::Pick;
use crate::{desktop, look, shell, wm};
use orbit_core::ai::{looks_like_key, question, Context, Reply};
use orbit_core::config::{Mode, Settings, Style};
use orbit_core::hotkey::Hotkey;
use orbit_core::model::*;
use orbit_core::search::Usage;
use orbit_core::history::Snapshot;
use orbit_core::matching::same_app;
use orbit_core::project::{label, Project, Sound};
use orbit_core::teach::{self, Seen};
use orbit_core::{share, store};
use orbit_core::triggers::{MonitorWatch, Trigger, TriggerFile, When};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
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
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_WAKE: u32 = WM_APP + 2;
const TIMER_TRIM: usize = 1;
const TIMER_TOAST: usize = 2;
const TIMER_SNAP: usize = 3;
const TIMER_TRIGGER: usize = 4;
const TIMER_DISPLAY: usize = 5;
const TIMER_SAVE: usize = 6;
/// The time machine never looks more often than this.
const SNAP_EVERY: Duration = Duration::from_secs(20);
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
    Undo,
    UndoRestore,
    SaveSnapshot(Box<Snapshot>),
    RestoreSnapshot(Box<Snapshot>),
    RestoreOffer,
    GoTo(u64),
    LoadHistory,
    ForgetHistory,
    TimeMachine,
    AiPage,
    PasteKey,
    RemoveKey,
    CheckKey,
    Ask(String),
    AskDone,
    RunSteps,
    LoadRunning,
    TriggersChanged,
    ShowWorkspaces,
    MinimizeOthers(String, bool),
    RemoveWindow(String, usize),
    AddFolder,
    /// Choose something for a project with a Windows dialog.
    Pick(String, Pick),
    /// A project was edited in place.
    ProjectChanged(String),
    LoadProject,
    UseWallpaper(String),
    Share(String),
    PickSetup,
    AddShared,
    DropShared,
    OpensSetups(bool),
    Teach,
    Learned(Option<String>),
    Forgot,
    RemoveFolder(usize),
    RemoveSite(usize),
    SettingsChanged,
    AppearanceChanged,
    Recording(bool),
    SetHotkey(Hotkey),
    Autostart(bool),
    OpenData,
}

pub struct Toast {
    pub text: String,
    pub details: Vec<String>,
    pub undo: Option<Undo>,
}

pub enum Undo {
    Delete(usize, Workspace),
    Restore,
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
    /// Whether the theme is light right now.
    pub light: bool,
    /// Loaded only while the time machine page is in use.
    pub history: Option<Rc<Vec<Snapshot>>>,
    pub triggers: TriggerFile,
    pub running: Vec<AppRef>,
    /// The layout from before the PC restarted, until it is used.
    pub offer: Option<Snapshot>,
    /// The layout from before the last restore.
    pub undo: Option<Workspace>,
    pub ai_key: bool,
    /// The outcome of the last thing done with the API key.
    pub ai_note: Option<Result<String, String>>,
    /// Output devices, loaded while a project is being edited.
    pub sounds: Vec<Sound>,
    /// A setup from someone else, waiting for a yes.
    pub shared: Option<Workspace>,
    /// Orbit is watching a routine being shown.
    pub teaching: bool,
    pub opens_setups: bool,
}

impl Shared {
    pub fn ai_ready(&self) -> bool {
        self.settings.ai && self.ai_key
    }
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
    /// Another program's window came forward, moved or was minimized.
    Window(isize, bool),
    Display,
    Colors,
    Ending(bool),
}

/// Results from worker threads.
enum Job {
    Progress(usize, usize),
    Restored(wm::Report, Workspace, How),
    History(Got),
    Ended(u32),
    /// An answer, with the number of the question it belongs to and that question itself.
    Answer(u32, serde_json::Value, Context, Result<Reply, String>),
    Checked(Result<(), String>),
    Folder(String),
    Picked(String, Pick, String),
    Saved(Result<String, String>),
    Setup(Result<Workspace, String>),
    Sounds(Vec<Sound>),
    Watching(Lesson),
    Learned(Workspace, String),
    Failed(String, String),
}

/// Why a restore is happening, which decides how it ends.
#[derive(Clone)]
enum How {
    Asked,
    /// Undoing, or returning to the earlier layout once an app has closed.
    Back,
    /// Started by a trigger, with the process to wait for before putting things back.
    Trigger(Option<(u32, AppRef)>),
}

/// How things were when a routine began.
struct Lesson {
    began: std::time::SystemTime,
    windows: Vec<Seen>,
    /// What was opened through Orbit since.
    opened: Vec<String>,
}

struct Pending {
    trigger: Trigger,
    process: Option<(u32, AppRef)>,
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
        scaled_dpi(self.hwnd)
    }
}

/// The size setting works by pretending the monitor has a different scale.
static ZOOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

fn zoomed(dpi: u32) -> u32 {
    dpi * ZOOM.load(std::sync::atomic::Ordering::Relaxed) / 100
}

fn scaled_dpi(hwnd: HWND) -> u32 {
    zoomed(unsafe { GetDpiForWindow(hwnd) }.max(96))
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
    recorder: Sender<Ask>,
    /// The conversation with the AI helper so far, and the number of the latest question.
    chat: Vec<serde_json::Value>,
    asked: u32,
    /// Steps still to run. Restores take time, so each waits for the one before.
    todo: VecDeque<Do>,
    lesson: Option<Lesson>,
    /// From the time machine, or from what is open when that is off.
    apps_in_use: Vec<AppRef>,
    save_due: bool,
    snap_waiting: bool,
    last_snap: Option<Instant>,
    /// Windows is shutting down, so closing windows are not a new layout.
    ending: bool,
    began: u64,
    displays: MonitorWatch,
    pending: Vec<Pending>,
    /// Processes already checked against the triggers.
    known: HashSet<u32>,
    /// Layouts to return to when a process ends.
    returns: Vec<(u32, AppRef, Workspace)>,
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

fn windows_is_light() -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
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

/// Applies the wallpaper and sound of a project and notes in `old` what they replace.
fn surroundings(p: &Project, old: &mut Project, dir: &std::path::Path) -> Vec<String> {
    let mut trouble = Vec::new();
    if let Some(new) = p.wallpaper.as_ref() {
        let now = desktop::wallpaper();
        if now.as_ref().is_none_or(|n| !n.eq_ignore_ascii_case(new)) {
            if !std::path::Path::new(new).is_file() {
                trouble.push(format!("The wallpaper {} is no longer there.", label(new)));
            } else {
                let kept = desktop::keep_wallpaper(dir);
                match desktop::set_wallpaper(new) {
                    Ok(()) => old.wallpaper = kept,
                    Err(e) => trouble.push(format!("The wallpaper could not be changed: {}", e.message())),
                }
            }
        }
    }
    if let Some(new) = p.sound.as_ref() {
        let now = desktop::sound();
        if now.as_ref().is_none_or(|n| n.id != new.id) {
            if !desktop::sounds().iter().any(|s| s.id == new.id) {
                trouble.push(format!("{} is not connected, so the sound output stayed the same.", new.name));
            } else if desktop::set_sound(&new.id).is_ok() {
                old.sound = now;
            } else {
                trouble.push("Windows did not let Orbit change the sound output.".into());
            }
        }
    }
    trouble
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

    fn toast(&mut self, text: &str, details: Vec<String>, undo: Option<Undo>) {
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
        let s = &self.sh.settings;
        let on = s.transparency && s.style != Style::Soft && windows_allows_transparency();
        let light = match s.mode {
            Mode::Dark => false,
            Mode::Light => true,
            Mode::System => windows_is_light(),
        };
        if light != self.sh.light {
            tray::dark_menus(!light);
        }
        self.sh.light = light;
        let corner = if s.corners < 0.25 { DWMWCP_DONOTROUND } else if s.corners < 0.75 { DWMWCP_ROUNDSMALL } else { DWMWCP_ROUND };
        attr(self.palette_view.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, corner.0);
        for h in [self.palette_view.hwnd, self.settings_view.hwnd] {
            if !h.is_invalid() {
                attr(h, DWMWA_USE_IMMERSIVE_DARK_MODE, !light as i32);
            }
        }
        let zoom = (s.zoom.clamp(0.8, 1.6) * 100.0).round() as u32;
        if ZOOM.swap(zoom, std::sync::atomic::Ordering::Relaxed) != zoom {
            self.fit_settings();
        }
        let a = set_backdrop(self.palette_view.hwnd, on, DWMSBT_TRANSIENTWINDOW);
        if !self.settings_view.hwnd.is_invalid() {
            let blurred = set_backdrop(self.settings_view.hwnd, on, DWMSBT_MAINWINDOW);
            // Without the blur, the title bar takes the colour of the window below it.
            let c = Theme::new(&self.sh.settings, light, false).panel.map(|v| (v * 255.0).round() as u32);
            attr(self.settings_view.hwnd, DWMWA_CAPTION_COLOR, if blurred && on { 0xFFFF_FFFF } else { c[2] << 16 | c[1] << 8 | c[0] });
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

    /// Gives the settings window the size its content needs at the current scale.
    fn fit_settings(&mut self) {
        let h = self.settings_view.hwnd;
        if h.is_invalid() || unsafe { IsZoomed(h) }.as_bool() {
            return;
        }
        let k = self.settings_view.dpi() as f32 / 96.0;
        unsafe {
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let a = mi.rcWork;
            let (w, ht) = (((1000.0 * k) as i32).min(a.right - a.left), ((710.0 * k) as i32).min(a.bottom - a.top));
            let _ = SetWindowPos(h, None, a.left + (a.right - a.left - w) / 2, a.top + (a.bottom - a.top - ht) / 2, w, ht, SWP_NOZORDER | SWP_NOACTIVATE);
        }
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
            None if self.sh.teaching => "Orbit: learning a routine".into(),
            None if self.sh.hotkey_ok => format!("Orbit ({})", self.sh.settings.hotkey),
            None => "Orbit".into(),
        }
    }

    fn show_palette(&mut self, query: Option<&str>) {
        if !self.sh.settings.time_machine {
            let installed = self.sh.indexer.get().installed.clone();
            self.work(move || Some(Job::History(Got::Apps(wm::running_apps(&installed)))));
        }
        self.familiar();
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
            let k = zoomed(dx) as f32 / 96.0;
            let (pw, ph) = ((palette::W * k).round() as i32, (palette::H * k).round() as i32);
            let a = mi.rcWork;
            let x = a.left + (a.right - a.left - pw) / 2;
            let y = a.top + ((a.bottom - a.top - ph) as f32 * if self.sh.settings.centered { 0.5 } else { 0.36 }) as i32;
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
                self.fit_settings();
                self.apply_appearance();
            }
            if !self.settings_view.visible {
                self.settings.shown();
            }
            let h = self.settings_view.hwnd;
            self.settings_view.visible = true;
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            self.frame(Which::Settings);
            let _ = SetForegroundWindow(h);
        }
        self.sh.autostart = autostart_enabled();
        self.sh.opens_setups = desktop::opens_setups();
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
        let theme = Theme::new(&self.sh.settings, self.sh.light, see_through);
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
        v.ui.begin(animate, self.sh.settings.motion.clamp(0.25, 4.0));
        let mut acts = Vec::new();
        let all = R::new(0.0, 0.0, w as f32 / k, h as f32 / k);
        let edge = 8.0 * self.sh.settings.corners.clamp(0.0, 1.0);
        let behind = |p: &Painter| {
            look::background(p, all, 0.0, &theme);
            match which {
                Which::Palette => look::window_edge(p, all, edge, &theme),
                Which::Settings => look::sidebar(p, R::new(0.0, 0.0, settings::NAV, all.h), &theme),
            }
        };
        let drawn = surface.paint(&self.gfx, &theme.background_key(), behind, |p| {
            let mut ui = Ui { p, i: &mut v.input, s: &mut v.ui, t: theme, view: None };
            acts = match which {
                Which::Palette => self.palette.frame(&mut ui, &self.sh),
                Which::Settings => self.settings.frame(&mut ui, &mut self.sh, (w as f32 / k, h as f32 / k)),
            };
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

    fn new_id() -> String {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("{nanos:x}")
    }

    fn options(&self) -> wm::Options {
        wm::Options { launch_missing: self.sh.settings.launch_missing, reuse_arguments: self.sh.settings.reuse_arguments, ..Default::default() }
    }

    /// Restores a layout on a worker thread. The layout it replaces comes back with the result.
    fn restore(&mut self, ws: Workspace, opt: wm::Options, how: How) {
        if self.sh.restoring.is_some() {
            return;
        }
        if matches!(how, How::Asked) {
            // Choosing a layout by hand outranks whatever a trigger meant to put back.
            self.returns.clear();
        }
        let installed = self.sh.indexer.get().installed.clone();
        self.sh.restoring = Some((0, ws.windows.len()));
        self.sh.restoring_id = Some(ws.id.clone()).filter(|i| !i.is_empty());
        let (tx, main, dir) = (self.tx.clone(), self.main.0 as isize, self.dir.clone());
        let mut old = Project::default();
        if let Some(accent) = ws.project.accent.clone().filter(|a| !a.eq_ignore_ascii_case(&self.sh.settings.accent)) {
            old.accent = Some(std::mem::replace(&mut self.sh.settings.accent, accent));
            self.act(Action::AppearanceChanged);
        }
        std::thread::spawn(move || {
            com_init();
            let mut before = wm::capture(&installed);
            let trouble = surroundings(&ws.project, &mut old, &dir);
            before.project = old;
            let mut report = wm::restore(&ws, &installed, opt, &|d, t| {
                let _ = tx.send(Job::Progress(d, t));
                wake(main);
            });
            report.trouble.extend(trouble);
            let _ = tx.send(Job::Restored(report, before, how));
            wake(main);
        });
    }

    fn restored(&mut self, r: wm::Report, mut before: Workspace, how: How) {
        self.sh.restoring = None;
        self.sh.restoring_id = None;
        tray::set_tip(self.main, &self.tip());
        before.name = "The earlier layout".into();
        match how {
            How::Asked => {
                self.sh.undo = Some(before);
                self.toast(&r.headline(), r.problems(), Some(Undo::Restore));
            }
            // Nobody is waiting for these two, so they never interrupt.
            How::Back => self.toast(&r.headline(), vec![], None),
            How::Trigger(process) => {
                self.sh.undo = Some(before.clone());
                self.toast(&r.headline(), vec![], Some(Undo::Restore));
                if let Some((pid, app)) = process {
                    before.windows.retain(|w| !same_app(&w.app, &app));
                    self.returns.push((pid, app, before));
                    let (tx, main) = (self.tx.clone(), self.main.0 as isize);
                    std::thread::spawn(move || unsafe {
                        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                            WaitForSingleObject(p, INFINITE);
                            let _ = CloseHandle(p);
                            let _ = tx.send(Job::Ended(pid));
                            wake(main);
                        }
                    });
                }
            }
        }
        self.schedule_snapshot(Duration::from_secs(3));
        self.advance();
    }

    fn ask(&mut self, text: String) {
        self.asked += 1;
        self.palette.ask = Some(Question::new(text.clone()));
        self.palette_view.dirty = true;
        if self.chat.len() > 20 {
            self.chat.clear();
        }
        let installed = self.sh.indexer.get().installed.clone();
        let workspaces = self.sh.workspaces.workspaces.iter().map(|w| w.name.clone()).collect();
        let (titles, model, dir, mut chat, n) = (self.sh.settings.ai_titles, self.sh.settings.ai_model, self.dir.clone(), self.chat.clone(), self.asked);
        let (tx, main) = (self.tx.clone(), self.main.0 as isize);
        std::thread::spawn(move || {
            com_init();
            let context = ai::context(&installed, workspaces, titles);
            let q = question(&context, &text);
            chat.push(q.clone());
            let r = ai::ask(&dir, model, &chat);
            let _ = tx.send(Job::Answer(n, q, context, r));
            wake(main);
        });
    }

    fn answered(&mut self, n: u32, q: serde_json::Value, c: Context, r: Result<Reply, String>) {
        // The question may have been cancelled or replaced in the meantime.
        if n != self.asked {
            return;
        }
        let Some(ask) = &mut self.palette.ask else { return };
        ask.since = Instant::now();
        ask.sent = format!("Sent: {}.", c.summary());
        ask.state = match r {
            Ok(r) => {
                ask.sent += &format!(" Used {} tokens.", r.tokens);
                self.chat.extend([q, r.turn]);
                AskState::Ready { reply: r.answer.reply, steps: ai::plan(&r.answer.steps, &c, &self.sh) }
            }
            Err(e) => AskState::Failed(e),
        };
        self.palette_view.dirty = true;
    }

    fn end_chat(&mut self) {
        self.asked += 1;
        self.chat.clear();
        self.palette.ask = None;
    }

    /// Runs the steps the person agreed to.
    fn run_steps(&mut self) {
        let Some(AskState::Ready { steps, .. }) = self.palette.ask.take().map(|a| a.state) else { return };
        self.end_chat();
        let steps: Vec<Do> = steps.into_iter().filter(|s| s.on).filter_map(|s| s.what).collect();
        if let [Do::Search(text)] = &steps[..] {
            self.palette.query = text.clone();
            self.palette_view.ui.put_caret_at_end(id("palette-query"), text);
            self.palette.refresh(&self.sh);
            self.palette_view.dirty = true;
            return;
        }
        self.hide_palette(true);
        self.todo.extend(steps);
        self.advance();
    }

    fn advance(&mut self) {
        while self.sh.restoring.is_none() {
            let Some(step) = self.todo.pop_front() else { return };
            match step {
                Do::Open(t) => self.act(Action::Open(t)),
                Do::Place(w) => {
                    // Windows placed one after another belong to one arrangement.
                    let mut windows = vec![w];
                    while let Some(Do::Place(w)) = self.todo.front() {
                        windows.push(w.clone());
                        self.todo.pop_front();
                    }
                    let ws = Workspace { name: "Your new layout".into(), monitors: wm::monitors(), windows, ..Default::default() };
                    self.restore(ws, wm::Options { launch_missing: true, ..self.options() }, How::Asked);
                }
                Do::Restore(name) => {
                    if let Some(w) = self.sh.workspaces.workspaces.iter().find(|w| w.name.eq_ignore_ascii_case(&name)) {
                        let i = w.id.clone();
                        self.act(Action::Restore(i));
                    }
                }
                Do::Save(name) => self.act(Action::Save(name)),
                Do::GoBack(at) => {
                    // The layout is read from disk first, so whatever comes next has to wait for it.
                    self.act(Action::GoTo(at));
                    return;
                }
                Do::Trigger { app, workspace, put_back } => {
                    if let Some(w) = self.sh.workspaces.workspaces.iter().find(|w| w.name.eq_ignore_ascii_case(&workspace)) {
                        let when = When::AppOpens(app);
                        self.sh.triggers.triggers.retain(|t| t.when != when);
                        self.sh.triggers.triggers.push(Trigger { id: Self::new_id(), when, workspace: w.id.clone(), put_back, enabled: true });
                        self.act(Action::TriggersChanged);
                    }
                }
                Do::Look { style, mode, accent } => {
                    let s = &mut self.sh.settings;
                    s.style = style.unwrap_or(s.style);
                    s.mode = mode.unwrap_or(s.mode);
                    s.accent = accent.unwrap_or(std::mem::take(&mut s.accent));
                    self.act(Action::AppearanceChanged);
                }
                Do::Search(text) => self.show_palette(Some(&text)),
            }
        }
    }

    /// Runs something slow away from the window, then handles its result there.
    fn work(&self, f: impl FnOnce() -> Option<Job> + Send + 'static) {
        let (tx, main) = (self.tx.clone(), self.main.0 as isize);
        std::thread::spawn(move || {
            com_init();
            if let Some(j) = f() {
                let _ = tx.send(j);
                wake(main);
            }
        });
    }

    fn read_setup(&mut self, path: String) {
        self.work(move || {
            let read = || -> Result<Workspace, String> {
                let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
                let bytes = if size > 1 << 20 { Vec::new() } else { std::fs::read(&path).map_err(|e| e.to_string())? };
                share::import(&bytes)
            };
            Some(Job::Setup(read()))
        });
    }

    /// Ranks the apps that are used most, for the suggestions in an empty search.
    fn familiar(&mut self) {
        let ix = self.sh.indexer.get();
        let mut map = std::collections::HashMap::new();
        let saved = self.sh.workspaces.workspaces.iter().flat_map(|w| &w.windows).map(|w| &w.app);
        for app in self.apps_in_use.iter().chain(saved) {
            if let Some(i) = shell::installed(app, &ix.installed) {
                let next = (100 - map.len() as i32 * 6).max(10);
                map.entry(i.target()).or_insert(next);
            }
        }
        self.sh.usage.familiar = map;
    }

    fn teach(&mut self) {
        self.hide_palette(true);
        if self.sh.teaching {
            return;
        }
        self.sh.teaching = true;
        tray::set_tip(self.main, &self.tip());
        let text = "Open apps, files and websites, and put windows where they belong. Then open Orbit and choose Finish.";
        tray::notify(self.main, "Show Orbit what to do", text);
        let installed = self.sh.indexer.get().installed.clone();
        self.work(move || {
            // The palette is still on its way out, and the clock on files is coarse.
            let began = std::time::SystemTime::now() - Duration::from_secs(1);
            Some(Job::Watching(Lesson { began, windows: wm::capture_seen(&installed).1, opened: Vec::new() }))
        });
    }

    fn stop_teaching(&mut self) -> Option<Lesson> {
        self.sh.teaching = false;
        tray::set_tip(self.main, &self.tip());
        self.lesson.take()
    }

    fn learned(&mut self, name: Option<String>) {
        let Some(l) = self.stop_teaching() else { return };
        // Shown right away, while Windows still lets Orbit come to the front.
        self.hide_palette(false);
        self.show_settings(Some(Page::Workspaces));
        let taken = |n: &str| self.sh.workspaces.workspaces.iter().any(|w| w.name.eq_ignore_ascii_case(n));
        let name = name.unwrap_or_else(|| (1..).map(|n| format!("Routine {n}")).find(|n| !taken(n)).unwrap_or_default());
        let installed = self.sh.indexer.get().installed.clone();
        self.work(move || {
            let (monitors, now) = wm::capture_seen(&installed);
            // Opening a document also lists its folder as recent, which nobody asked to have opened.
            let recent: Vec<String> = shell::recent_since(l.began, 20).into_iter().rev().filter(|p| !p.is_dir()).map(|p| p.to_string_lossy().into()).collect();
            Some(Job::Learned(teach::routine(&l.windows, &now, monitors, &l.opened, &recent), name))
        });
    }

    fn keep_routine(&mut self, mut ws: Workspace, name: String) {
        if ws.windows.is_empty() && ws.project.is_empty() {
            self.toast("Nothing to remember", vec!["No app, file or window changed while Orbit was watching.".into()], None);
            return;
        }
        ws.name = name;
        ws.saved_at = now_secs();
        let list = &mut self.sh.workspaces.workspaces;
        ws.id = match list.iter().position(|w| w.routine && w.name.eq_ignore_ascii_case(&ws.name)) {
            Some(n) => list.remove(n).id,
            None => Self::new_id(),
        };
        self.settings.review(&ws, &mut self.settings_view.ui);
        list.insert(0, ws);
        self.save_workspaces();
        self.act(Action::LoadProject);
    }

    fn timer(&self, id: usize, after: Duration) {
        unsafe { SetTimer(Some(self.main), id, after.as_millis() as u32, None) };
    }

    /// Plans one look at the windows. Asking again while one is planned changes nothing, so a
    /// busy minute costs no more than a quiet one.
    fn schedule_snapshot(&mut self, after: Duration) {
        if self.snap_waiting || self.ending || !self.sh.settings.time_machine {
            return;
        }
        self.snap_waiting = true;
        let rest = self.last_snap.map_or(Duration::ZERO, |t| SNAP_EVERY.saturating_sub(t.elapsed()));
        self.timer(TIMER_SNAP, after.max(rest));
    }

    fn snapshot(&mut self) {
        self.snap_waiting = false;
        if self.sh.restoring.is_some() {
            self.schedule_snapshot(Duration::from_secs(5));
        } else if !self.ending && self.sh.settings.time_machine {
            self.last_snap = Some(Instant::now());
            let _ = self.recorder.send(Ask::Snap(self.sh.indexer.get().installed.clone()));
            if self.sh.history.is_some() {
                let _ = self.recorder.send(Ask::Load);
            }
        }
    }

    /// A window came forward: if its app has only just started, a trigger may be waiting for it.
    fn check_triggers(&mut self, hwnd: isize) {
        if !self.sh.triggers.watches_apps() {
            return;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid)) };
        if pid == 0 || self.known.contains(&pid) {
            return;
        }
        let Some((app, pid, started)) = wm::identify(HWND(hwnd as _)) else { return };
        if self.known.len() > 2000 {
            self.known.clear();
        }
        self.known.insert(pid);
        // Apps that Orbit itself is opening for a workspace are not somebody starting an app.
        if started < self.began || self.sh.restoring.is_some() {
            return;
        }
        if let Some(t) = self.sh.triggers.for_app(&app).cloned() {
            let process = t.put_back.then_some((pid, app));
            self.pending.push(Pending { trigger: t, process });
            self.timer(TIMER_TRIGGER, Duration::from_millis(2500));
        }
    }

    fn fire(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if self.sh.restoring.is_some() {
            self.timer(TIMER_TRIGGER, Duration::from_secs(2));
            return;
        }
        let p = self.pending.remove(0);
        if let Some(n) = self.find(&p.trigger.workspace) {
            let mut ws = self.sh.workspaces.workspaces[n].clone();
            // Minimizing would hide the very app that was just opened.
            ws.minimize_others = false;
            let opt = wm::Options { focus: false, ..self.options() };
            self.restore(ws, opt, How::Trigger(p.process));
        }
        if !self.pending.is_empty() {
            self.timer(TIMER_TRIGGER, Duration::from_secs(2));
        }
    }

    fn history(&mut self, g: Got) {
        match g {
            Got::All(v) => {
                if self.settings_view.visible {
                    self.sh.history = Some(Rc::new(v));
                }
            }
            Got::Apps(v) => {
                self.apps_in_use = v;
                self.familiar();
            }
            Got::Moment(_, Some(s)) => self.act(Action::RestoreSnapshot(Box::new(s))),
            Got::Moment(t, None) => {
                self.todo.clear();
                self.toast("Nothing remembered from then", vec![format!("Orbit has no window layout from around {}, {}.", clock(t), day_name(t))], None)
            }
            Got::Restart(s) => {
                let n = crate::map::plural(s.windows.len(), "window");
                tray::notify(self.main, "Pick up where you left off?", &format!("{n} from before the restart can be put back. Click here to choose."));
                self.sh.offer = Some(s);
            }
            Got::Forgotten => {
                self.sh.history = Some(Rc::default());
                self.sh.offer = None;
                self.toast("Everything was forgotten", vec![], None);
            }
            Got::Failed(e) => self.toast("The time machine could not save", vec![e], None),
        }
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::HidePalette => self.hide_palette(true),
            Action::Settings => {
                self.hide_palette(false);
                self.show_settings(None);
            }
            Action::Open(t) => {
                if let Some(l) = &mut self.lesson {
                    l.opened.push(t.clone());
                }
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
                        ws.project = std::mem::take(&mut old.project);
                        *old = ws.clone();
                    }
                    None => {
                        ws.id = Self::new_id();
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
                    *old = Workspace { id: old.id.clone(), name: old.name.clone(), minimize_others: old.minimize_others, project: old.project.clone(), ..new };
                    let text = format!("Updated {}", old.name);
                    self.settings_view.ui.set_anim(id(&format!("card{i}")), 0.0);
                    self.save_workspaces();
                    self.toast(&text, vec![], None);
                }
            }
            Action::Restore(i) => {
                if let Some(n) = self.find(&i) {
                    let ws = self.sh.workspaces.workspaces[n].clone();
                    self.restore(ws, self.options(), How::Asked);
                }
            }
            Action::UndoRestore => {
                if self.sh.restoring.is_none() {
                    if let Some(ws) = self.sh.undo.take() {
                        self.returns.clear();
                        // Apps the restore opened stay open: closing them could lose work.
                        self.restore(ws, wm::Options { launch_missing: false, ..self.options() }, How::Back);
                    }
                }
            }
            Action::RestoreSnapshot(s) => {
                let name = format!("{}, {}", clock(s.at), day_name(s.at));
                self.restore(s.into_workspace(&name), self.options(), How::Asked);
            }
            Action::RestoreOffer => {
                if let Some(s) = self.sh.offer.take() {
                    self.act(Action::RestoreSnapshot(Box::new(s)));
                }
            }
            Action::SaveSnapshot(s) => {
                let name = format!("{}, {}", day_name(s.at), clock(s.at));
                let mut ws = s.into_workspace(&name);
                ws.id = Self::new_id();
                self.sh.workspaces.workspaces.insert(0, ws);
                self.save_workspaces();
                self.toast(&format!("Saved {name} to your workspaces"), vec![], None);
            }
            Action::GoTo(t) => {
                let _ = self.recorder.send(Ask::Go(t));
            }
            Action::LoadHistory => {
                let _ = self.recorder.send(Ask::Load);
            }
            Action::ForgetHistory => {
                let _ = self.recorder.send(Ask::Forget);
            }
            Action::TimeMachine => {
                self.hide_palette(false);
                self.show_settings(Some(Page::TimeMachine));
            }
            Action::AiPage => {
                self.hide_palette(false);
                self.show_settings(Some(Page::Ai));
            }
            Action::PasteKey => {
                let text = crate::clipboard::get().unwrap_or_default();
                let key = text.trim();
                self.sh.ai_note = Some(if !looks_like_key(key) {
                    Err("The clipboard does not hold an API key. Copy one that starts with sk-ant-, then try again.".into())
                } else {
                    ai::save_key(&self.dir, key).map(|_| "Testing the key".to_string())
                });
                self.sh.ai_key = ai::has_key(&self.dir);
                if let Some(Ok(_)) = &self.sh.ai_note {
                    // The clipboard may be synced or kept in a history, so the key should not linger there.
                    crate::clipboard::set("");
                    self.act(Action::CheckKey);
                }
            }
            Action::RemoveKey => {
                self.sh.ai_note = ai::remove_key(&self.dir).err().map(Err);
                self.sh.ai_key = ai::has_key(&self.dir);
            }
            Action::CheckKey => {
                self.sh.ai_note = Some(Ok("Testing the key".into()));
                let (tx, main, dir, model) = (self.tx.clone(), self.main.0 as isize, self.dir.clone(), self.sh.settings.ai_model);
                std::thread::spawn(move || {
                    let _ = tx.send(Job::Checked(ai::check(&dir, model)));
                    wake(main);
                });
            }
            Action::Ask(text) => self.ask(text),
            Action::AskDone => self.end_chat(),
            Action::RunSteps => self.run_steps(),
            Action::LoadRunning => self.sh.running = wm::running_apps(&self.sh.indexer.get().installed),
            Action::TriggersChanged => self.write("triggers.json", |a| store::save(&a.dir.join("triggers.json"), &a.sh.triggers)),
            Action::ShowWorkspaces => self.settings.go(Page::Workspaces),
            Action::AppearanceChanged => {
                self.apply_appearance();
                // Dragging a slider would otherwise write the file many times a second.
                self.save_due = true;
                self.timer(TIMER_SAVE, Duration::from_millis(500));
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
                    self.toast(&text, vec![], Some(Undo::Delete(n, ws)));
                }
            }
            Action::Undo => match self.sh.toast.take().and_then(|t| t.undo) {
                Some(Undo::Delete(n, ws)) => {
                    let list = &mut self.sh.workspaces.workspaces;
                    list.insert(n.min(list.len()), ws);
                    self.save_workspaces();
                }
                Some(Undo::Restore) => self.act(Action::UndoRestore),
                None => {}
            },
            Action::MinimizeOthers(i, on) => {
                if let Some(n) = self.find(&i) {
                    self.sh.workspaces.workspaces[n].minimize_others = on;
                    self.save_workspaces();
                }
            }
            Action::RemoveWindow(i, k) => {
                if let Some(n) = self.find(&i) {
                    let ws = &mut self.sh.workspaces.workspaces[n];
                    let last = ws.windows.len() == 1 && ws.project.open.is_empty();
                    let list = &mut ws.windows;
                    if k < list.len() && !last {
                        list.remove(k);
                        self.save_workspaces();
                    } else {
                        self.act(Action::Delete(i));
                    }
                }
            }
            Action::AddFolder => {
                let owner = self.settings_view.hwnd.0 as isize;
                // Away from this thread, so that the rest of Orbit keeps working behind the dialog.
                self.work(move || shell::pick(Some(HWND(owner as _)), Pick::Folder, w!("Choose a folder to search")).map(Job::Folder));
            }
            Action::Pick(i, what) => {
                let owner = self.settings_view.hwnd.0 as isize;
                self.work(move || {
                    let title = match what {
                        Pick::Folder => w!("Choose a folder to open"),
                        Pick::Picture => w!("Choose a wallpaper"),
                        _ => w!("Choose a file to open"),
                    };
                    shell::pick(Some(HWND(owner as _)), what, title).map(|p| Job::Picked(i, what, p))
                });
            }
            Action::ProjectChanged(i) => {
                if self.find(&i).is_some() {
                    self.save_workspaces();
                }
            }
            Action::LoadProject => self.work(|| Some(Job::Sounds(desktop::sounds()))),
            Action::UseWallpaper(i) => match (self.find(&i), desktop::keep_wallpaper(&self.dir)) {
                (Some(n), Some(p)) => {
                    // A project needs its own copy, because the shared one is replaced now and then.
                    let own = self.dir.join(format!("wallpaper-{i}.jpg"));
                    let p = if std::path::Path::new(&p).starts_with(&self.dir) && std::fs::copy(&p, &own).is_ok() { own.to_string_lossy().into() } else { p };
                    self.sh.workspaces.workspaces[n].project.wallpaper = Some(p);
                    self.save_workspaces();
                }
                _ => self.toast("No wallpaper to use", vec!["The desktop shows a plain color now. Choose a picture instead.".into()], None),
            },
            Action::Share(i) => {
                if let Some(ws) = self.find(&i).map(|n| self.sh.workspaces.workspaces[n].clone()) {
                    let owner = self.settings_view.hwnd.0 as isize;
                    self.work(move || {
                        let path = shell::pick_save(Some(HWND(owner as _)), &share::suggested_name(&ws))?;
                        let name = label(&path).to_string();
                        Some(Job::Saved(std::fs::write(&path, share::export(&ws)).map(|_| name).map_err(|e| e.to_string())))
                    });
                }
            }
            Action::PickSetup => {
                let owner = self.settings_view.hwnd.0 as isize;
                let picked = |p: String| Job::Picked(String::new(), Pick::Setup, p);
                self.work(move || shell::pick(Some(HWND(owner as _)), Pick::Setup, w!("Choose a setup")).map(picked));
            }
            Action::AddShared => {
                if let Some(mut ws) = self.sh.shared.take() {
                    let taken = |n: &str| self.sh.workspaces.workspaces.iter().any(|w| w.name.eq_ignore_ascii_case(n));
                    if taken(&ws.name) {
                        ws.name = (2..).map(|n| format!("{} {n}", ws.name)).find(|n| !taken(n)).unwrap_or_default();
                    }
                    ws.id = Self::new_id();
                    ws.saved_at = now_secs();
                    let text = format!("Added {}", ws.name);
                    self.sh.workspaces.workspaces.insert(0, ws);
                    self.save_workspaces();
                    self.toast(&text, vec![], None);
                }
            }
            Action::DropShared => self.sh.shared = None,
            Action::OpensSetups(on) => {
                if !desktop::set_opens_setups(on) {
                    self.toast("The file type could not be changed", vec!["Windows refused the change.".into()], None);
                }
                self.sh.opens_setups = desktop::opens_setups();
            }
            Action::Teach => self.teach(),
            Action::Learned(name) => self.learned(name),
            Action::Forgot => {
                self.hide_palette(true);
                self.stop_teaching();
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
            "undo" => self.act(Action::UndoRestore),
            "background" => {}
            "import" if !rest.is_empty() => {
                self.show_settings(Some(Page::Workspaces));
                self.read_setup(rest.into());
            }
            "teach" => self.teach(),
            "learned" => self.learned(Some(rest.trim().to_string()).filter(|r| !r.is_empty())),
            "save" if !rest.is_empty() => self.act(Action::Save(rest.into())),
            "restore" => match self.sh.workspaces.workspaces.iter().find(|w| w.name.eq_ignore_ascii_case(rest)).map(|w| w.id.clone()) {
                Some(i) => self.act(Action::Restore(i)),
                None => self.toast("Workspace not found", vec![format!("There is no workspace called {rest}.")], None),
            },
            "palette" => self.show_palette(None),
            _ => self.show_settings(None),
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
                WM_LBUTTONUP | NIN_BALLOONUSERCLICK => self.show_palette(None),
                WM_CONTEXTMENU => match tray::menu(self.main, &self.sh.workspaces.workspaces, &self.sh.settings.hotkey, self.sh.teaching) {
                    Some(tray::Choice::Palette) => self.show_palette(None),
                    Some(tray::Choice::Save) => self.show_palette(Some("save ")),
                    Some(tray::Choice::Finish) => self.learned(None),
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
            Ev::Timer(i) => {
                unsafe {
                    let _ = KillTimer(Some(self.main), i);
                }
                match i {
                    TIMER_SNAP => self.snapshot(),
                    TIMER_TRIGGER => self.fire(),
                    TIMER_SAVE if self.save_due => {
                        self.save_due = false;
                        self.save_settings();
                    }
                    TIMER_DISPLAY => {
                        let n = wm::monitors().len();
                        if self.displays.changed(n) {
                            if let Some(t) = self.sh.triggers.for_monitors(n).cloned() {
                                self.pending.push(Pending { trigger: t, process: None });
                                self.fire();
                            }
                        }
                        self.schedule_snapshot(Duration::from_secs(5));
                    }
                    _ => {}
                }
            }
            Ev::Window(h, front) => {
                self.schedule_snapshot(Duration::from_secs(3));
                if front {
                    self.check_triggers(h);
                }
            }
            // Windows takes a moment to move everything after a monitor comes or goes.
            Ev::Display => self.timer(TIMER_DISPLAY, Duration::from_secs(3)),
            Ev::Colors => self.apply_appearance(),
            Ev::Ending(on) => self.ending = on,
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
                Job::Restored(r, before, how) => self.restored(r, before, how),
                Job::History(g) => self.history(g),
                Job::Answer(n, q, c, r) => self.answered(n, q, c, r),
                Job::Checked(r) => self.sh.ai_note = self.sh.ai_key.then(|| r.map(|_| "The key works.".into())),
                Job::Ended(pid) => {
                    if self.sh.restoring.is_some() {
                        // Rare enough that trying again shortly is simpler than a queue.
                        let (tx, main) = (self.tx.clone(), self.main.0 as isize);
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(1));
                            let _ = tx.send(Job::Ended(pid));
                            wake(main);
                        });
                    } else if let Some(i) = self.returns.iter().position(|r| r.0 == pid) {
                        let (_, _, ws) = self.returns.remove(i);
                        self.known.remove(&pid);
                        self.restore(ws, wm::Options { launch_missing: false, focus: false, ..self.options() }, How::Back);
                    }
                }
                Job::Folder(f) => {
                    let list = self.sh.settings.folders.get_or_insert_with(Vec::new);
                    if !list.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
                        list.push(f);
                        self.act(Action::SettingsChanged);
                    }
                }
                Job::Picked(_, Pick::Setup, p) => self.read_setup(p),
                Job::Picked(i, what, p) => {
                    if let Some(n) = self.find(&i) {
                        let project = &mut self.sh.workspaces.workspaces[n].project;
                        if what == Pick::Picture {
                            project.wallpaper = Some(p);
                        } else {
                            project.add(&p);
                        }
                        self.save_workspaces();
                    }
                }
                Job::Saved(Ok(name)) => self.toast(&format!("Saved {name}, ready to send"), vec![], None),
                Job::Saved(Err(e)) => self.toast("The setup could not be saved", vec![e], None),
                Job::Setup(Ok(mut ws)) => {
                    shell::find_apps(&mut ws, &self.sh.indexer.get().installed);
                    self.sh.shared = Some(ws);
                    self.show_settings(Some(Page::Workspaces));
                }
                Job::Setup(Err(e)) => self.toast("This setup could not be opened", vec![e], None),
                Job::Sounds(s) => self.sh.sounds = s,
                Job::Watching(l) => self.lesson = self.sh.teaching.then_some(l),
                Job::Learned(ws, name) => self.keep_routine(ws, name),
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
            self.sh.history = None;
            self.sh.running = Vec::new();
            self.sh.sounds = Vec::new();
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
                let k = scaled_dpi(hwnd) as f32 / 96.0;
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
        WM_DISPLAYCHANGE => push(Ev::Display),
        WM_SETTINGCHANGE if lp.0 != 0 && PCWSTR(lp.0 as _).to_string().is_ok_and(|s| s == "ImmersiveColorSet") => push(Ev::Colors),
        WM_QUERYENDSESSION => {
            push(Ev::Ending(true));
            return LRESULT(1);
        }
        WM_ENDSESSION if wp.0 == 0 => push(Ev::Ending(false)),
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

unsafe extern "system" fn window_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && !hwnd.is_invalid() {
        push(Ev::Window(hwnd.0 as isize, matches!(event, EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_SHOW)));
    }
}

fn first_run_folders() -> Vec<String> {
    [&FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads]
        .into_iter()
        .filter_map(known_folder)
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

/// The copy of Orbit that reads the file may have another current folder.
fn full_path(p: &str) -> String {
    std::path::absolute(p).map_or_else(|_| p.into(), |p| p.to_string_lossy().into())
}

/// Turns command-line arguments into one of the commands `App::command` understands.
pub fn parse_command(args: &[String]) -> String {
    let rest = args.get(1..).unwrap_or_default().join(" ");
    match args.first().map(String::as_str) {
        Some("--palette") => "palette".into(),
        Some("--quit") => "quit".into(),
        Some("--background") => "background".into(),
        Some("--undo") => "undo".into(),
        Some("--import") => format!("import\n{}", full_path(&rest)),
        Some("--teach") => "teach".into(),
        Some("--learned") => format!("learned\n{rest}"),
        // Dropping a setup on the program, or choosing it under "Open with".
        Some(p) if args.len() == 1 && p.to_lowercase().ends_with(".orbit") => format!("import\n{}", full_path(p)),
        Some("--save") => format!("save\n{rest}"),
        Some("--restore") => format!("restore\n{rest}"),
        // Starting Orbit by hand means wanting to see it.
        _ => "settings".into(),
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
        tray::dark_menus(true);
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
        attr(ph, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);

        let dir = data_dir();
        let mut settings: Settings = store::load(&dir.join("settings.json"));
        let first_run = settings.folders.is_none();
        if first_run {
            settings.folders = Some(first_run_folders());
        }
        let raw = main.0 as isize;
        let (tx, jobs) = channel();
        let recorder = {
            let tx = tx.clone();
            recorder::start(dir.join("history"), move |g| {
                let _ = tx.send(Job::History(g));
                wake(raw);
            })
        };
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
                light: false,
                history: None,
                triggers: store::load(&dir.join("triggers.json")),
                running: Vec::new(),
                offer: None,
                undo: None,
                ai_key: ai::has_key(&dir),
                ai_note: None,
                sounds: Vec::new(),
                shared: None,
                teaching: false,
                opens_setups: false,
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
            recorder,
            chat: Vec::new(),
            asked: 0,
            todo: VecDeque::new(),
            lesson: None,
            apps_in_use: Vec::new(),
            save_due: false,
            snap_waiting: false,
            last_snap: None,
            ending: false,
            began: now_secs(),
            displays: MonitorWatch::new(wm::monitors().len()),
            pending: Vec::new(),
            known: HashSet::new(),
            returns: Vec::new(),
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
        app.schedule_snapshot(Duration::from_secs(5));
        APP.with(|a| *a.borrow_mut() = Some(app));
        // Windows reports these as they happen, so nothing here ever has to poll.
        for (from, to) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)] {
            // Wine never reports a window coming forward, so there a window appearing stands in for it.
            let (from, to) = if from == EVENT_SYSTEM_FOREGROUND && is_wine() { (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW) } else { (from, to) };
            SetWinEventHook(from, to, None, Some(window_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        push(Ev::Command(command));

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
        APP.with(|a| {
            if let Some(a) = a.borrow_mut().as_mut().filter(|a| a.save_due) {
                a.save_settings();
            }
        });
        APP.with(|a| a.borrow_mut().take());
        let _ = CloseHandle(mutex);
    }
    Ok(())
}
