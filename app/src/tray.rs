use crate::util::*;
use orbit_core::model::Workspace;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 1;

pub fn app_icon(size: i32) -> HICON {
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

pub fn add(hwnd: HWND, tip: &str) {
    unsafe {
        let mut d = data(hwnd);
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = app_icon(GetSystemMetrics(SM_CXSMICON));
        copy_wide(&mut d.szTip, tip);
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

pub fn set_tip(hwnd: HWND, tip: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_TIP | NIF_SHOWTIP;
    copy_wide(&mut d.szTip, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

pub fn notify(hwnd: HWND, title: &str, text: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_USER | NIIF_RESPECT_QUIET_TIME;
    copy_wide(&mut d.szInfoTitle, title);
    copy_wide(&mut d.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

pub enum Choice {
    Palette,
    Save,
    Finish,
    Settings,
    Quit,
    Workspace(usize),
}

/// Asks Windows for menus that match the theme. Undocumented but stable since Windows 10 1903; without it the
/// menu is simply light.
pub fn dark_menus(dark: bool) {
    unsafe {
        if let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(135 as _)) {
                let set: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
                set(if dark { 2 } else { 3 });
            }
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(136 as _)) {
                let refresh: extern "system" fn() = std::mem::transmute(f);
                refresh();
            }
        }
    }
}

pub fn menu(hwnd: HWND, workspaces: &[Workspace], hotkey: &str, teaching: bool) -> Option<Choice> {
    unsafe {
        let m = CreatePopupMenu().ok()?;
        let esc = |s: &str| h(&s.replace('&', "&&"));
        let _ = AppendMenuW(m, MF_STRING, 1, &h(&format!("Search\t{hotkey}")));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        if teaching {
            let _ = AppendMenuW(m, MF_STRING, 5, w!("Finish the routine"));
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        }
        for (i, ws) in workspaces.iter().take(12).enumerate() {
            let _ = AppendMenuW(m, MF_STRING, 100 + i, &esc(&format!("{} {}", if ws.routine { "Run" } else { "Restore" }, ws.name)));
        }
        let _ = AppendMenuW(m, MF_STRING, 2, w!("Save current layout"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 3, w!("Settings"));
        let _ = AppendMenuW(m, MF_STRING, 4, w!("Quit Orbit"));
        let _ = SetMenuDefaultItem(m, 1, 0);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu would stay open when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        match id {
            1 => Some(Choice::Palette),
            2 => Some(Choice::Save),
            3 => Some(Choice::Settings),
            4 => Some(Choice::Quit),
            5 => Some(Choice::Finish),
            i if i >= 100 => Some(Choice::Workspace(i as usize - 100)),
            _ => None,
        }
    }
}
