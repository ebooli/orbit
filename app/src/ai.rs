//! The AI helper's Windows side: keeping the key, talking to the service, and turning proposed
//! steps into things Orbit can do.
use crate::app::Shared;
use crate::gfx::Icon;
use crate::shell::{self, InstalledApp};
use crate::util::*;
use crate::wm;
use orbit_core::ai::{self, Context, Model, Reply, Step};
use orbit_core::config::{parse_color, Mode, Style};
use orbit_core::model::*;
use orbit_core::sites::{host_of, normalize_url};
use serde_json::Value;
use std::ffi::c_void;
use std::path::Path;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;

pub const KEYS_PAGE: &str = "https://platform.claude.com/settings/keys";
const KEY_FILE: &str = "ai-key.bin";

/// Encrypts or decrypts with a key only this Windows account has.
fn protect(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    unsafe {
        let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
        let mut to = CRYPT_INTEGER_BLOB::default();
        if lock {
            CryptProtectData(&from, w!("Orbit"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        } else {
            CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to).ok()?;
        }
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(to.pbData as _)));
        Some(out)
    }
}

pub fn has_key(dir: &Path) -> bool {
    dir.join(KEY_FILE).is_file()
}

pub fn save_key(dir: &Path, key: &str) -> Result<(), String> {
    let locked = protect(key.as_bytes(), true).ok_or("Windows could not encrypt the key.")?;
    std::fs::write(dir.join(KEY_FILE), locked).map_err(|e| e.to_string())
}

pub fn remove_key(dir: &Path) -> Result<(), String> {
    std::fs::remove_file(dir.join(KEY_FILE)).map_err(|e| e.to_string())
}

fn key(dir: &Path) -> Result<String, String> {
    let read = std::fs::read(dir.join(KEY_FILE)).ok().and_then(|b| protect(&b, false)).and_then(|b| String::from_utf8(b).ok());
    read.ok_or_else(|| "Your API key could not be read. Add it again in Orbit's settings.".into())
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// One request to the service, using Windows' own HTTP so proxies and certificates just work.
fn call(verb: PCWSTR, path: &str, key: &str, beta: Option<&str>, body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    // Tests stand in for the service on this same PC. Nothing else can redirect the key.
    let local = std::env::var("ORBIT_AI_TEST_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let (host, port, flags) = match local {
        Some(p) => (w!("127.0.0.1"), p, WINHTTP_OPEN_REQUEST_FLAGS(0)),
        None => (w!("api.anthropic.com"), 443, WINHTTP_FLAG_SECURE),
    };
    let offline = || "The AI service could not be reached. Check your internet connection.".to_string();
    let open = |p: *mut c_void| if p.is_null() { Err(offline()) } else { Ok(Handle(p)) };
    unsafe {
        let session = open(WinHttpOpen(w!("Orbit"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        let _ = WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 150_000);
        let server = open(WinHttpConnect(session.0, host, port, 0))?;
        let request = open(WinHttpOpenRequest(server.0, verb, &h(path), None, None, std::ptr::null(), flags))?;
        // A redirect would carry the key along to wherever it points.
        let _ = WinHttpSetOption(Some(request.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()));
        let beta = beta.map_or(String::new(), |b| format!("anthropic-beta: {b}\r\n"));
        let headers: Vec<u16> = format!("content-type: application/json\r\nx-api-key: {key}\r\nanthropic-version: {}\r\n{beta}", ai::VERSION).encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), Some(body.as_ptr() as _), body.len() as u32, body.len() as u32, 0).map_err(|_| offline())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| "The AI service took too long to answer. Try again.".to_string())?;
        let (mut status, mut size) = (0u32, 4u32);
        let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut status as *mut _ as _), &mut size, std::ptr::null_mut());
        let mut out = Vec::new();
        let mut part = vec![0u8; 16 * 1024];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut n).map_err(|_| "The connection broke before the answer was complete. Try again.".to_string())?;
            if n == 0 || out.len() > 4_000_000 {
                return Ok((status, out));
            }
            out.extend_from_slice(&part[..n as usize]);
        }
    }
}

/// Asks for the model by name, which costs nothing and proves that the key works.
pub fn check(dir: &Path, model: Model) -> Result<(), String> {
    let (status, body) = call(w!("GET"), &format!("/v1/models/{}", model.id()), &key(dir)?, None, &[])?;
    if status == 200 { Ok(()) } else { Err(ai::explain(status, &serde_json::from_slice(&body).unwrap_or_default())) }
}

pub fn ask(dir: &Path, model: Model, chat: &[Value]) -> Result<Reply, String> {
    let body = ai::request(model, chat).to_string();
    let beta = model.falls_back().then_some(ai::FALLBACK_BETA);
    let (status, answer) = call(w!("POST"), "/v1/messages", &key(dir)?, beta, body.as_bytes())?;
    ai::read(status, &answer)
}

pub fn context(installed: &[InstalledApp], workspaces: Vec<String>, titles: bool) -> Context {
    Context { layout: wm::capture(installed), apps: installed.iter().map(|i| i.name.clone()).collect(), workspaces, titles }
}

/// Something Orbit can carry out.
#[derive(Clone, Debug)]
pub enum Do {
    Open(String),
    Place(SavedWindow),
    Restore(String),
    Save(String),
    GoBack(u64),
    Trigger { app: AppRef, workspace: String, put_back: bool },
    Look { style: Option<Style>, mode: Option<Mode>, accent: Option<String> },
    Search(String),
}

/// One proposed step as the person sees it.
#[derive(Clone, Debug)]
pub struct Planned {
    pub icon: Icon,
    pub text: String,
    /// None when Orbit cannot do this. The text then says why.
    pub what: Option<Do>,
    pub on: bool,
}

pub fn app_ref(i: &InstalledApp) -> Option<AppRef> {
    let store = i.id.contains('!');
    (store || i.exe.to_lowercase().ends_with(".exe")).then(|| AppRef { name: i.name.clone(), exe: i.exe.clone(), aumid: store.then(|| i.id.clone()) })
}

/// Checks every step against what is really on this PC and puts it into words.
pub fn plan(steps: &[Step], c: &Context, sh: &Shared) -> Vec<Planned> {
    let ix = sh.indexer.get();
    let monitors = &c.layout.monitors;
    let installed = |name: &str| ix.installed.iter().find(|i| i.name.eq_ignore_ascii_case(name.trim()));
    let mut names: Vec<String> = c.workspaces.clone();
    let mut out = Vec::new();
    for s in steps {
        let mut add = |icon: Icon, text: String, what: Option<Do>| out.push(Planned { icon, text, on: what.is_some(), what });
        match s {
            Step::OpenApp { app, place } => match installed(app) {
                None => add(Icon::Alert, format!("{app} is not installed, so it is skipped"), None),
                Some(i) => {
                    let spot = place.and_then(|p| Some((p, p.rect(monitors)?, app_ref(i)?))).filter(|s| shell::launch_target(&s.2, &ix.installed).is_some());
                    match spot {
                        Some((p, rect, app)) => {
                            let state = if p.full() { ShowState::Maximized } else { ShowState::Normal };
                            let text = format!("Open {} in {}", i.name, p.describe(monitors.len()));
                            add(Icon::AppWindow, text, Some(Do::Place(SavedWindow { app, rect, state, monitor: p.monitor, ..Default::default() })));
                        }
                        None => add(Icon::AppWindow, format!("Open {}", i.name), Some(Do::Open(i.target()))),
                    }
                }
            },
            Step::MoveWindow { window, place } => match (c.layout.windows.get(*window), place.rect(monitors)) {
                (Some(w), Some(rect)) => {
                    let state = if place.full() { ShowState::Maximized } else { ShowState::Normal };
                    let text = format!("Move {} to {}", w.app.name, place.describe(monitors.len()));
                    add(Icon::Workspace, text, Some(Do::Place(SavedWindow { rect, state, monitor: place.monitor, ..w.clone() })));
                }
                _ => add(Icon::Alert, "A window or monitor in this step does not exist, so it is skipped".into(), None),
            },
            Step::MinimizeWindow { window } => match c.layout.windows.get(*window) {
                Some(w) => add(Icon::Minimize, format!("Minimize {}", w.app.name), Some(Do::Place(SavedWindow { state: ShowState::Minimized, ..w.clone() }))),
                None => add(Icon::Alert, "A window in this step does not exist, so it is skipped".into(), None),
            },
            Step::OpenWebsite { url } => match normalize_url(url) {
                // The whole address is shown, so there are no surprises about where it leads.
                Some(u) => add(Icon::Globe, format!("Open {}", if u.len() < 70 { u.as_str() } else { host_of(&u) }), Some(Do::Open(u.clone()))),
                None => add(Icon::Alert, "The web address in this step is not valid, so it is skipped".into(), None),
            },
            Step::SearchFiles { text } => add(Icon::Search, format!("Search your files for \u{201c}{text}\u{201d}"), Some(Do::Search(text.clone()))),
            Step::RestoreWorkspace { name } => match names.iter().find(|n| n.eq_ignore_ascii_case(name)) {
                Some(n) => add(Icon::Workspace, format!("Restore {n}"), Some(Do::Restore(n.clone()))),
                None => add(Icon::Alert, format!("There is no workspace called {name}, so it is skipped"), None),
            },
            Step::SaveWorkspace { name } => {
                let again = names.iter().any(|n| n.eq_ignore_ascii_case(name));
                add(Icon::Save, format!("{} {name}", if again { "Replace the workspace" } else { "Save the layout as" }), Some(Do::Save(name.clone())));
                names.push(name.clone());
            }
            Step::GoBack { minutes } => {
                let at = now_secs().saturating_sub(minutes * 60);
                add(Icon::History, format!("Put windows back to how they were at {}", clock(at)), Some(Do::GoBack(at)))
            }
            Step::AddTrigger { app, workspace, put_back } => {
                let found = installed(app).and_then(app_ref);
                match (found, names.iter().find(|n| n.eq_ignore_ascii_case(workspace))) {
                    (Some(a), Some(w)) => {
                        let end = if *put_back { ", then put things back when it closes" } else { "" };
                        let text = format!("From now on, restore {w} when {} opens{end}", a.name);
                        add(Icon::Zap, text, Some(Do::Trigger { app: a, workspace: w.clone(), put_back: *put_back }))
                    }
                    _ => add(Icon::Alert, format!("A trigger for {app} needs an app and a workspace that exist, so it is skipped"), None),
                }
            }
            Step::ChangeLook { style, mode, accent } => {
                let accent = accent.clone().filter(|a| parse_color(a).is_some());
                let style_name = style.and_then(|s| Style::LIST.iter().find(|l| l.0 == s)).map(|l| l.1.to_string());
                let mode_name = mode.map(|m| match m {
                    Mode::Dark => "dark".to_string(),
                    Mode::Light => "light".to_string(),
                    Mode::System => "the same mode as Windows".to_string(),
                });
                let parts: Vec<String> = [style_name, mode_name, accent.as_ref().map(|a| format!("accent {a}"))].into_iter().flatten().collect();
                if !parts.is_empty() {
                    add(Icon::Palette, format!("Change Orbit's look: {}", parts.join(", ")), Some(Do::Look { style: *style, mode: *mode, accent }));
                }
            }
        }
    }
    out
}
