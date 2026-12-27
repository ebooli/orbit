use std::path::PathBuf;
use windows::core::{GUID, HSTRING, PWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};

pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

/// Reads a NUL-terminated buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Copies and frees a string allocated by the shell.
pub fn take_pwstr(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(|p| take_pwstr(p).into()) }
}

pub fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// Copies `s` into a fixed-size buffer, always leaving room for the terminator.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let mut n = 0;
    for c in s.chars() {
        let mut b = [0u16; 2];
        let e = c.encode_utf16(&mut b);
        if n + e.len() >= dst.len() {
            break;
        }
        dst[n..n + e.len()].copy_from_slice(e);
        n += e.len();
    }
    dst[n] = 0;
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where Orbit keeps its files. `ORBIT_DATA_DIR` overrides it for tests and portable use.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ORBIT_DATA_DIR") {
        return d.into();
    }
    known_folder(&windows::Win32::UI::Shell::FOLDERID_RoamingAppData).unwrap_or_else(std::env::temp_dir).join("Orbit")
}

/// True under Wine, which aborts programs that call the few functions it lacks. Lets the test
/// suite run on Linux; real Windows never exports this name.
pub fn is_wine() -> bool {
    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe { GetModuleHandleW(w!("ntdll.dll")).is_ok_and(|m| GetProcAddress(m, s!("wine_get_version")).is_some()) }
}

/// Local time minus UTC, in seconds.
pub fn local_offset() -> i64 {
    use windows::Win32::System::Time::*;
    let mut z = TIME_ZONE_INFORMATION::default();
    let season = match unsafe { GetTimeZoneInformation(&mut z) } {
        2 => z.DaylightBias,
        1 => z.StandardBias,
        _ => 0,
    };
    -((z.Bias + season) as i64) * 60
}

fn local_parts(at: u64) -> windows::Win32::Foundation::SYSTEMTIME {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::FileTimeToSystemTime;
    let ticks = ((at as i64 + local_offset()).max(0) as u64 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut st = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut st);
    }
    st
}

/// The time of day, written the way this PC is set up to write it.
pub fn clock(at: u64) -> String {
    use windows::Win32::Globalization::*;
    let mut buf = [0u16; 32];
    unsafe { GetTimeFormatEx(windows::core::PCWSTR::null(), TIME_NOSECONDS, Some(&local_parts(at)), None, Some(&mut buf)) };
    from_wide(&buf)
}

/// "Today", "Yesterday" or the name of the weekday.
pub fn day_name(at: u64) -> String {
    use orbit_core::history::day_of;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Globalization::*;
    let off = local_offset();
    match day_of(now_secs(), off).saturating_sub(day_of(at, off)) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let mut buf = [0u16; 32];
            unsafe { GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&local_parts(at)), w!("dddd"), Some(&mut buf), None) };
            from_wide(&buf)
        }
    }
}
