//! Keeps the search index current from one background thread that sleeps until Windows reports
//! a change, so an idle Orbit does no work at all.
use crate::shell::{self, InstalledApp};
use crate::util::*;
use orbit_core::config::Settings;
use orbit_core::search::{Item, Kind};
use orbit_core::sites;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::FOLDERID_LocalAppData;

const MAX_FILES: usize = 60_000;
const MAX_DEPTH: usize = 12;
const SKIP: &[&str] = &["node_modules", "target", "__pycache__", "$recycle.bin", "system volume information", "venv", "appdata"];

#[derive(Clone, Default)]
pub struct Root {
    pub path: String,
    pub items: Arc<Vec<Item>>,
    pub found: bool,
}

#[derive(Clone, Default)]
pub struct Index {
    pub installed: Arc<Vec<InstalledApp>>,
    pub apps: Arc<Vec<Item>>,
    pub bookmarks: Arc<Vec<Item>>,
    pub recent: Arc<Vec<Item>>,
    pub roots: Vec<Root>,
    /// True when the file limit cut the scan short.
    pub capped: bool,
    pub ready: bool,
}

impl Index {
    pub fn file_count(&self) -> usize {
        self.roots.iter().map(|r| r.items.len()).sum()
    }
}

enum Msg {
    Configure(Settings),
    /// The palette opened: catch up on anything that cannot be watched.
    Opened,
    Rescan,
}

pub struct Indexer {
    tx: Sender<Msg>,
    wake: isize,
    pub index: Arc<Mutex<Arc<Index>>>,
}

impl Indexer {
    pub fn start(settings: Settings, notify: impl Fn() + Send + 'static) -> Indexer {
        let (tx, rx) = channel();
        let index = Arc::new(Mutex::new(Arc::new(Index::default())));
        let wake = unsafe { CreateEventW(None, false, false, None) }.map_or(0, |h| h.0 as isize);
        let shared = index.clone();
        std::thread::Builder::new()
            .name("index".into())
            .spawn(move || {
                com_init();
                Worker { settings, rx, wake, shared, notify: Box::new(notify), watches: vec![], apps_at: Instant::now() }.run()
            })
            .expect("the indexing thread could not start");
        Indexer { tx, wake, index }
    }
    fn send(&self, m: Msg) {
        if self.tx.send(m).is_ok() {
            unsafe {
                let _ = SetEvent(HANDLE(self.wake as _));
            }
        }
    }
    pub fn configure(&self, s: &Settings) {
        self.send(Msg::Configure(s.clone()));
    }
    pub fn opened(&self) {
        self.send(Msg::Opened);
    }
    pub fn rescan(&self) {
        self.send(Msg::Rescan);
    }
    pub fn get(&self) -> Arc<Index> {
        self.index.lock().unwrap().clone()
    }
}

#[derive(Clone, PartialEq)]
enum What {
    Apps,
    Recent,
    Folder(String),
}

struct Watch {
    what: What,
    handle: HANDLE,
    due: Option<Instant>,
    /// How long to leave a busy folder alone after scanning it.
    rest_until: Instant,
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.handle);
        }
    }
}

struct Worker {
    settings: Settings,
    rx: Receiver<Msg>,
    wake: isize,
    shared: Arc<Mutex<Arc<Index>>>,
    notify: Box<dyn Fn() + Send>,
    watches: Vec<Watch>,
    apps_at: Instant,
}

impl Worker {
    fn update(&self, f: impl FnOnce(&mut Index)) {
        let mut slot = self.shared.lock().unwrap();
        let mut ix = (**slot).clone();
        f(&mut ix);
        *slot = Arc::new(ix);
        drop(slot);
        (self.notify)();
    }

    fn run(mut self) {
        self.scan_apps();
        self.scan_recent();
        self.scan_bookmarks();
        self.scan_all_folders();
        self.update(|i| i.ready = true);
        self.watch();
        loop {
            let now = Instant::now();
            let wait = self.watches.iter().filter_map(|w| w.due).min().map_or(INFINITE, |d| d.saturating_duration_since(now).as_millis() as u32 + 1);
            let handles: Vec<HANDLE> = std::iter::once(HANDLE(self.wake as _)).chain(self.watches.iter().map(|w| w.handle)).collect();
            let r = unsafe { WaitForMultipleObjects(&handles, false, wait) }.0;
            if r == WAIT_FAILED.0 {
                // A watched drive went away. Start the watches again rather than spin.
                std::thread::sleep(Duration::from_secs(5));
                self.watch();
            } else if r > WAIT_OBJECT_0.0 && (r as usize) < handles.len() {
                let w = &mut self.watches[r as usize - 1];
                // Wait for things to calm down: one save often causes several notifications.
                w.due.get_or_insert((Instant::now() + Duration::from_secs(1)).max(w.rest_until));
                if unsafe { FindNextChangeNotification(w.handle) }.is_err() {
                    self.watches.remove(r as usize - 1);
                }
            }
            loop {
                match self.rx.try_recv() {
                    Ok(Msg::Configure(s)) => {
                        let old = std::mem::replace(&mut self.settings, s);
                        if old.recent_files != self.settings.recent_files {
                            self.scan_recent();
                        }
                        if old.browser_bookmarks != self.settings.browser_bookmarks {
                            self.scan_bookmarks();
                        }
                        if old.folders != self.settings.folders {
                            self.scan_all_folders();
                            self.watch();
                        }
                    }
                    Ok(Msg::Opened) => {
                        // Store apps arrive without touching the Start menu folders.
                        if self.apps_at.elapsed() > Duration::from_secs(600) {
                            self.scan_apps();
                            self.scan_bookmarks();
                        }
                    }
                    Ok(Msg::Rescan) => {
                        self.scan_apps();
                        self.scan_recent();
                        self.scan_bookmarks();
                        self.scan_all_folders();
                        self.watch();
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => return,
                }
            }
            let now = Instant::now();
            for i in 0..self.watches.len() {
                if self.watches[i].due.is_some_and(|d| d <= now) {
                    self.watches[i].due = None;
                    let started = Instant::now();
                    match self.watches[i].what.clone() {
                        What::Apps => self.scan_apps(),
                        What::Recent => self.scan_recent(),
                        What::Folder(f) => self.scan_folder(&f),
                    }
                    let rest = (started.elapsed() * 30).max(Duration::from_secs(5));
                    self.watches[i].rest_until = Instant::now() + rest;
                }
            }
        }
    }

    fn watch(&mut self) {
        self.watches.clear();
        let names = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
        let mut add = |what: What, dir: &Path, deep: bool, filter| {
            // Windows can wait on 64 handles at once, and one is taken by the wake event.
            if self.watches.len() >= 60 || !dir.is_dir() {
                return;
            }
            if let Ok(handle) = unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir), deep, filter) } {
                self.watches.push(Watch { what, handle, due: None, rest_until: Instant::now() });
            }
        };
        for d in shell::start_menu_dirs() {
            add(What::Apps, &d, true, names);
        }
        if let Some(d) = shell::recent_dir() {
            add(What::Recent, &d, false, names | FILE_NOTIFY_CHANGE_LAST_WRITE);
        }
        for f in self.settings.folders.iter().flatten() {
            add(What::Folder(f.clone()), Path::new(f), true, names);
        }
    }

    fn scan_apps(&mut self) {
        self.apps_at = Instant::now();
        let installed = shell::installed_apps();
        let none: Arc<str> = "App".into();
        let items = installed.iter().map(|a| Item::new(Kind::App, &a.name, none.clone(), &a.target())).collect();
        self.update(|i| {
            i.installed = Arc::new(installed);
            i.apps = Arc::new(items);
        });
    }

    fn scan_recent(&self) {
        let mut items = Vec::new();
        if self.settings.recent_files {
            for p in shell::recent_files(150) {
                let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
                let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                let kind = if p.extension().is_none() && p.is_dir() { Kind::Folder } else { Kind::Recent };
                items.push(Item::new(kind, &name, dir, &p.to_string_lossy()));
            }
        }
        self.update(|i| i.recent = Arc::new(items));
    }

    fn scan_bookmarks(&self) {
        let mut items = Vec::new();
        if self.settings.browser_bookmarks {
            for file in bookmark_files() {
                let Ok(json) = std::fs::read_to_string(file) else { continue };
                for (name, url) in sites::chromium_bookmarks(&json).into_iter().take(5000) {
                    items.push(Item::new(Kind::Site, &name, sites::host_of(&url), &url));
                }
            }
        }
        self.update(|i| i.bookmarks = Arc::new(items));
    }

    fn scan_all_folders(&self) {
        let folders: Vec<String> = self.settings.folders.iter().flatten().cloned().collect();
        self.update(|i| {
            i.roots.retain(|r| folders.contains(&r.path));
            i.capped = false;
        });
        folders.iter().for_each(|f| self.scan_folder(f));
    }

    fn scan_folder(&self, path: &str) {
        let others: usize = self.shared.lock().unwrap().roots.iter().filter(|r| r.path != path).map(|r| r.items.len()).sum();
        let root = PathBuf::from(path);
        let found = root.is_dir();
        let (items, capped) = if found { list_files(&root, MAX_FILES.saturating_sub(others)) } else { (vec![], false) };
        let new = Root { path: path.to_string(), items: Arc::new(items), found };
        self.update(|i| {
            i.capped |= capped;
            match i.roots.iter_mut().find(|r| r.path == path) {
                Some(r) => *r = new,
                None => i.roots.push(new),
            }
        });
    }
}

/// Breadth first, so that a limit drops the most deeply buried files.
pub fn list_files(root: &Path, limit: usize) -> (Vec<Item>, bool) {
    let mut out = Vec::new();
    let mut level = vec![root.to_path_buf()];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let parent: Arc<str> = dir.to_string_lossy().into();
            for e in entries.flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                let Ok(meta) = e.metadata() else { continue };
                let attrs = std::os::windows::fs::MetadataExt::file_attributes(&meta);
                if attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 || name.starts_with('.') || name.starts_with("~$") {
                    continue;
                }
                if out.len() >= limit {
                    return (out, true);
                }
                // OneDrive folders are fine to enter; links could lead in circles.
                let is_dir = meta.is_dir();
                if is_dir && !meta.file_type().is_symlink() && !SKIP.contains(&name.to_lowercase().as_str()) {
                    next.push(e.path());
                }
                out.push(Item::file(if is_dir { Kind::Folder } else { Kind::File }, &name, parent.clone()));
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    out.shrink_to_fit();
    (out, false)
}

fn bookmark_files() -> Vec<PathBuf> {
    let Some(local) = known_folder(&FOLDERID_LocalAppData) else { return vec![] };
    let mut out = Vec::new();
    for browser in [r"Google\Chrome", r"Microsoft\Edge", r"BraveSoftware\Brave-Browser", "Vivaldi", "Chromium"] {
        for e in std::fs::read_dir(local.join(browser).join("User Data")).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name == "Default" || name.starts_with("Profile ") {
                let f = e.path().join("Bookmarks");
                if f.is_file() {
                    out.push(f);
                }
            }
        }
    }
    out
}
