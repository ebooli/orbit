//! A plain window for the restore tests.
//! testwin TITLE X Y W H [splash|delay=MS|jump|fixed]
#![windows_subsystem = "windows"]
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::{GetSysColorBrush, COLOR_WINDOW};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_DESTROY && GetWindowTextLengthW(h) > 0 && class(h) == "OrbitTestMain" {
            PostQuitMessage(0);
        }
        DefWindowProcW(h, m, w, l)
    }
    unsafe fn class(h: HWND) -> String {
        let mut b = [0u16; 64];
        let n = GetClassNameW(h, &mut b);
        String::from_utf16_lossy(&b[..n as usize])
    }
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize, d: i32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let title = HSTRING::from(a.first().map_or("Orbit test", |s| s));
    let has = |f: &str| a.iter().any(|x| x == f);
    let delay = a.iter().find_map(|x| x.strip_prefix("delay=")?.parse().ok()).unwrap_or(0u64);
    unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        for name in [w!("OrbitTestMain"), w!("OrbitTestSplash")] {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: name, hbrBackground: GetSysColorBrush(COLOR_WINDOW), ..Default::default() });
        }
        if has("splash") {
            let s = CreateWindowExW(Default::default(), w!("OrbitTestSplash"), w!("Loading"), WS_POPUP | WS_VISIBLE, 300, 300, 300, 200, None, None, Some(inst.into()), None).unwrap();
            pump(1500);
            let _ = DestroyWindow(s);
        }
        pump(delay);
        let style = if has("fixed") { WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU } else { WS_OVERLAPPEDWINDOW };
        let h = CreateWindowExW(Default::default(), w!("OrbitTestMain"), &title, style | WS_VISIBLE, n(1, 100), n(2, 100), n(3, 500), n(4, 400), None, None, Some(inst.into()), None).unwrap();
        if has("jump") {
            // Like programs that restore their own remembered position after starting.
            pump(600);
            let _ = SetWindowPos(h, None, 11, 13, 444, 333, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    unsafe fn pump(ms: u64) {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
