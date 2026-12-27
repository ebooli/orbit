//! The parts of the PC a project can change: wallpaper, sound output, and what opens a file.
use crate::util::*;
use orbit_core::model::AppRef;
use orbit_core::project::{is_url, Sound};
use std::ffi::c_void;
use std::path::Path;
use windows::core::{w, Interface, Result, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wallpaper() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr() as _), Default::default()).ok()? };
    Some(from_wide(&buf)).filter(|s| !s.is_empty())
}

/// The current picture in a form that is still there after another one replaces it.
pub fn keep_wallpaper(dir: &Path) -> Option<String> {
    let now = wallpaper()?;
    // For slideshows and downloaded pictures Windows reuses one file of its own for whatever is shown.
    if !now.to_lowercase().contains(r"\microsoft\windows\themes\") {
        return Some(now);
    }
    let copy = dir.join("earlier-wallpaper.jpg");
    std::fs::copy(&now, &copy).ok()?;
    Some(copy.to_string_lossy().into())
}

pub fn set_wallpaper(path: &str) -> Result<()> {
    let p = h(path);
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(p.as_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }
}

unsafe fn describe(d: &IMMDevice) -> Result<Sound> {
    let id = take_pwstr(d.GetId()?);
    let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
    Ok(Sound { id, name })
}

fn devices() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Speakers and headphones that are connected now.
pub fn sounds() -> Vec<Sound> {
    let list = || -> Result<Vec<Sound>> {
        unsafe {
            let all = devices()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            Ok((0..all.GetCount()?).filter_map(|i| describe(&all.Item(i).ok()?).ok()).collect())
        }
    };
    list().unwrap_or_default()
}

pub fn sound() -> Option<Sound> {
    unsafe { describe(&devices().ok()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?).ok() }
}

/// Windows has no documented way to choose the output device. This is the interface its own
/// sound settings use, unchanged since Windows 7, and what every audio switcher relies on.
pub fn set_sound(id: &str) -> Result<()> {
    const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    const SET_DEFAULT_ENDPOINT: usize = 13;
    type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
    let id = h(id);
    unsafe {
        let base: windows::core::IUnknown = CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)?;
        let mut p = std::ptr::null_mut();
        base.query(&IPOLICY_CONFIG, &mut p).ok()?;
        // Releases the reference that query added, whatever happens below.
        let _owned = windows::core::IUnknown::from_raw(p);
        let table = *(p as *const *const *const c_void);
        let set: SetDefault = std::mem::transmute(*table.add(SET_DEFAULT_ENDPOINT));
        for role in [eConsole, eMultimedia, eCommunications] {
            set(p, PCWSTR(id.as_ptr()), role).ok()?;
        }
    }
    Ok(())
}

/// The program that opens a file or website, if Windows says so.
pub fn opener(item: &str) -> Option<AppRef> {
    let kind = if is_url(item) { "https".to_string() } else { format!(".{}", Path::new(item).extension()?.to_string_lossy()) };
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &h(&kind), w!("open"), Some(PWSTR(buf.as_mut_ptr())), &mut n).ok().ok()? };
    Some(AppRef { exe: from_wide(&buf), ..Default::default() }).filter(|a| !a.exe.is_empty())
}

const EXTENSION_KEY: PCWSTR = w!(r"Software\Classes\.orbit");
const TYPE_KEY: PCWSTR = w!(r"Software\Classes\Orbit.Setup");

pub fn opens_setups() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, TYPE_KEY, None, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

/// Makes double-clicking a shared setup open Orbit, for this Windows account only.
pub fn set_opens_setups(on: bool) -> bool {
    let set = |key: PCWSTR, v: &str| unsafe {
        let v = h(v);
        RegSetKeyValueW(HKEY_CURRENT_USER, key, None, REG_SZ.0, Some(v.as_ptr() as _), (v.len() as u32 + 1) * 2) == ERROR_SUCCESS
    };
    let ok = if on {
        let exe = std::env::current_exe().unwrap_or_default();
        set(EXTENSION_KEY, "Orbit.Setup")
            && set(w!(r"Software\Classes\Orbit.Setup\DefaultIcon"), &format!("\"{}\",0", exe.display()))
            && set(w!(r"Software\Classes\Orbit.Setup\shell\open\command"), &format!("\"{}\" --import \"%1\"", exe.display()))
            && set(TYPE_KEY, "Orbit setup")
    } else {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, EXTENSION_KEY);
            RegDeleteTreeW(HKEY_CURRENT_USER, TYPE_KEY) == ERROR_SUCCESS
        }
    };
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    ok
}
