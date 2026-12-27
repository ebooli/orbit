//! Installed apps, recent files, icons and launching, through the Windows shell.
use crate::util::*;
use orbit_core::model::{AppRef, Workspace};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, WIN32_FIND_DATAW};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

#[derive(Clone, Debug, Default)]
pub struct InstalledApp {
    pub name: String,
    /// What to launch: an AppUserModelID, or the path of a Start menu shortcut.
    pub id: String,
    pub exe: String,
}

impl InstalledApp {
    pub fn target(&self) -> String {
        if self.id.to_ascii_lowercase().ends_with(".lnk") {
            self.id.clone()
        } else {
            format!(r"shell:AppsFolder\{}", self.id)
        }
    }
}

fn is_clutter(name: &str) -> bool {
    let n = name.to_lowercase();
    n.is_empty() || n.starts_with("uninstall") || n.ends_with("uninstall") || n.contains("readme") || n.contains("release notes")
}

/// The same list the Start menu shows, including Store apps.
pub fn installed_apps() -> Vec<InstalledApp> {
    let mut apps = apps_folder().unwrap_or_default();
    if apps.is_empty() {
        apps = start_menu_shortcuts();
    }
    apps.retain(|a| !is_clutter(&a.name) && !a.id.starts_with("http"));
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}

fn apps_folder() -> windows::core::Result<Vec<InstalledApp>> {
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let list: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut got = [None];
            let mut n = 0;
            if list.Next(&mut got, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(item) = got[0].take() else { break };
            let text = |kind| item.GetDisplayName(kind).map(take_pwstr).unwrap_or_default();
            let exe = item
                .cast::<IShellItem2>()
                .and_then(|i| i.GetString(&PKEY_Link_TargetParsingPath))
                .map(take_pwstr)
                .unwrap_or_default();
            out.push(InstalledApp { name: text(SIGDN_NORMALDISPLAY), id: text(SIGDN_PARENTRELATIVEPARSING), exe });
        }
    }
    Ok(out)
}

pub fn start_menu_dirs() -> Vec<PathBuf> {
    [&FOLDERID_Programs, &FOLDERID_CommonPrograms].into_iter().filter_map(known_folder).collect()
}

fn start_menu_shortcuts() -> Vec<InstalledApp> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<InstalledApp>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && depth < 6 {
                walk(&p, depth + 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                out.push(InstalledApp {
                    name: p.file_stem().unwrap_or_default().to_string_lossy().into(),
                    id: p.to_string_lossy().into(),
                    exe: shortcut_target(&p).unwrap_or_default(),
                });
            }
        }
    }
    let mut out = Vec::new();
    start_menu_dirs().iter().for_each(|d| walk(d, 0, &mut out));
    out
}

/// Reads where a shortcut points without asking Windows to go looking for a moved file.
pub fn shortcut_target(lnk: &Path) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let mut fd = WIN32_FIND_DATAW::default();
        link.GetPath(&mut buf, &mut fd, 0).ok()?;
        Some(from_wide(&buf)).filter(|s| !s.is_empty())
    }
}

pub fn create_shortcut(lnk: &Path, target: &Path, args: &str) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        link.SetArguments(&h(args))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk), true)
    }
}

pub fn recent_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Recent)
}

/// Most recent first.
pub fn recent_files(limit: usize) -> Vec<PathBuf> {
    recent_since(std::time::SystemTime::UNIX_EPOCH, limit)
}

/// Documents used after a moment, most recent first.
pub fn recent_since(start: std::time::SystemTime, limit: usize) -> Vec<PathBuf> {
    let Some(dir) = recent_dir() else { return vec![] };
    let mut links: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.retain(|l| l.0 >= start);
    links.sort_by_key(|l| std::cmp::Reverse(l.0));
    links
        .into_iter()
        .take(limit)
        .filter_map(|(_, p)| shortcut_target(&p))
        // Checking a network path could hang for many seconds, so those are trusted as they are.
        .filter(|t| t.starts_with(r"\\") || Path::new(t).exists())
        .map(Into::into)
        .collect()
}

/// Opens an app, file, folder or web address the way a double-click would.
pub fn open(target: &str, args: &str) -> windows::core::Result<()> {
    let dir = Path::new(target).parent().filter(|p| p.is_dir()).map(|p| p.to_path_buf()).unwrap_or_default();
    let (file, args, dir) = (h(target), h(args), HSTRING::from(dir.as_path()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// Opens the containing folder with the item selected.
pub fn reveal(path: &str) -> windows::core::Result<()> {
    unsafe {
        let pidl = ILCreateFromPathW(&h(path));
        if pidl.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let r = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
        r
    }
}

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA.
    pub data: Vec<u8>,
}

pub fn icon(target: &str, size: i32) -> Option<Pixels> {
    shell_icon(target, size).or_else(|| {
        let real = target.ends_with(".lnk").then(|| shortcut_target(target.as_ref())).flatten();
        file_icon(real.as_deref().unwrap_or(target))
    })
}

/// The older way to get an icon, for the rare item the shell has no image for.
fn file_icon(path: &str) -> Option<Pixels> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(&h(path), Default::default(), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if info.hIcon.is_invalid() {
            return None;
        }
        let mut parts = ICONINFO::default();
        let px = GetIconInfo(info.hIcon, &mut parts).ok().and_then(|_| bitmap_pixels(parts.hbmColor));
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
        let _ = DestroyIcon(info.hIcon);
        px
    }
}

fn shell_icon(target: &str, size: i32) -> Option<Pixels> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&h(target), None).ok()?;
        let bmp = item.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let px = bitmap_pixels(bmp);
        let _ = DeleteObject(bmp.into());
        px
    }
}

unsafe fn bitmap_pixels(bmp: HBITMAP) -> Option<Pixels> {
    let mut b = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) == 0 || b.bmWidth <= 0 || b.bmHeight <= 0 {
        return None;
    }
    let (w, ht) = (b.bmWidth, b.bmHeight);
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -ht,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0u8; (w * ht * 4) as usize];
    let dc = CreateCompatibleDC(None);
    let lines = GetDIBits(dc, bmp, 0, ht as u32, Some(data.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    if lines == 0 || data.iter().all(|&b| b == 0) {
        return None;
    }
    // Old icons have no alpha channel at all; anything else needs premultiplied, in-range colour.
    if data.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    } else if data.as_chunks::<4>().0.iter().any(|p| p[..3].iter().any(|&c| c > p[3])) {
        for p in data.as_chunks_mut::<4>().0 {
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|c| *c = (*c as u32 * a / 255) as u8);
        }
    }
    Some(Pixels { width: w as u32, height: ht as u32, data })
}

/// The product name stored inside a program file.
pub fn file_description(exe: &str) -> Option<String> {
    unsafe {
        let path = h(exe);
        let n = GetFileVersionInfoSizeW(&path, None);
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&path, None, n, buf.as_mut_ptr() as _).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(buf.as_ptr() as _, w!(r"\VarFileInfo\Translation"), &mut p, &mut len).as_bool() || len < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(p as *const u16, 2);
        let key = h(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", lang[0], lang[1]));
        if !VerQueryValueW(buf.as_ptr() as _, &key, &mut p, &mut len).as_bool() || len < 2 {
            return None;
        }
        let s = from_wide(std::slice::from_raw_parts(p as *const u16, len as usize));
        Some(s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// Folders open in File Explorer, by window. A window has several when it has tabs.
pub fn explorer_folders() -> HashMap<isize, Vec<String>> {
    let mut out: HashMap<isize, Vec<String>> = HashMap::new();
    unsafe {
        let Ok(list) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else { return out };
        for i in 0..list.Count().unwrap_or(0) {
            let Ok(view) = list.Item(&VARIANT::from(i)).and_then(|d| d.cast::<IWebBrowser2>()) else { continue };
            let (Ok(hwnd), Ok(url)) = (view.HWND(), view.LocationURL()) else { continue };
            let mut buf = [0u16; 2048];
            let mut n = buf.len() as u32;
            if url.is_empty() || PathCreateFromUrlW(PCWSTR(url.as_ptr()), windows::core::PWSTR(buf.as_mut_ptr()), &mut n, 0).is_err() {
                continue;
            }
            out.entry(hwnd.0).or_default().push(from_wide(&buf));
        }
    }
    out
}

pub const PKEY_AUMID: PROPERTYKEY =
    PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

/// The id a window declares for itself on the taskbar.
pub fn window_aumid(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: PropertiesSystem::IPropertyStore = PropertiesSystem::SHGetPropertyStoreForWindow(hwnd).ok()?;
        let v = store.GetValue(&PKEY_AUMID).ok()?;
        Some(v.to_string()).filter(|s| !s.is_empty())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Folder,
    File,
    Picture,
    Setup,
}

/// Lets the person choose one existing file or folder.
pub fn pick(owner: Option<HWND>, what: Pick, title: PCWSTR) -> Option<String> {
    let types = match what {
        Pick::Folder | Pick::File => None,
        Pick::Picture => Some(COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: w!("*.jpg;*.jpeg;*.png;*.bmp;*.webp;*.heic") }),
        Pick::Setup => Some(COMDLG_FILTERSPEC { pszName: w!("Orbit setups"), pszSpec: w!("*.orbit") }),
    };
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetOptions(FOS_FORCEFILESYSTEM | if what == Pick::Folder { FOS_PICKFOLDERS } else { FOS_FILEMUSTEXIST }).ok()?;
        if let Some(t) = types {
            dlg.SetFileTypes(&[t]).ok()?;
        }
        dlg.SetTitle(title).ok()?;
        dlg.Show(owner).ok()?;
        dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_pwstr)
    }
}

/// Asks where to save a setup. Windows itself asks before replacing a file.
pub fn pick_save(owner: Option<HWND>, name: &str) -> Option<String> {
    unsafe {
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetOptions(FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST).ok()?;
        dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Orbit setups"), pszSpec: w!("*.orbit") }]).ok()?;
        dlg.SetDefaultExtension(w!("orbit")).ok()?;
        dlg.SetFileName(&h(name)).ok()?;
        dlg.SetTitle(w!("Share this setup")).ok()?;
        dlg.Show(owner).ok()?;
        dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_pwstr)
    }
}

/// Finds a way to start `app` now, even if it has moved since it was saved.
pub fn launch_target(app: &AppRef, installed: &[InstalledApp]) -> Option<(String, bool)> {
    let own_id = app.aumid.as_ref().filter(|a| a.contains('!') || a.contains("_crx_"));
    if let Some(id) = own_id {
        return installed.iter().find(|i| i.id.eq_ignore_ascii_case(id)).map(|i| (i.target(), false));
    }
    // A shared setup only knows a file name, which must never be looked up in the current folder.
    if Path::new(&app.exe).is_absolute() && Path::new(&app.exe).is_file() {
        return Some((app.exe.clone(), true));
    }
    self::installed(app, installed).map(|i| (i.target(), false))
}

/// The Start menu entry for an app, even if the app has moved since.
pub fn installed<'a>(app: &AppRef, list: &'a [InstalledApp]) -> Option<&'a InstalledApp> {
    let file = |p: &str| p.rsplit('\\').next().unwrap_or(p).to_lowercase();
    let exe = file(&app.exe);
    list.iter()
        .find(|i| app.aumid.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(&i.id)))
        .or_else(|| list.iter().find(|i| !exe.is_empty() && i.exe.eq_ignore_ascii_case(&app.exe)))
        .or_else(|| list.iter().find(|i| !exe.is_empty() && file(&i.exe) == exe))
        .or_else(|| list.iter().find(|i| !app.name.is_empty() && i.name.eq_ignore_ascii_case(&app.name)))
}

/// Fills in where the apps of a shared setup live on this PC. Those that are missing keep only a name.
pub fn find_apps(ws: &mut Workspace, list: &[InstalledApp]) {
    for w in &mut ws.windows {
        if let Some(i) = installed(&w.app, list) {
            w.app.name = i.name.clone();
            if !i.exe.is_empty() {
                w.app.exe = i.exe.clone();
            }
            w.app.aumid = i.id.contains('!').then(|| i.id.clone());
        }
    }
}
