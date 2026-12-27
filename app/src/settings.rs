//! The main window: workspaces, search sources, appearance and general settings.
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::look;
use crate::map;
use crate::project::{self, ProjectEditor};
use crate::timeline::Timeline;
use crate::triggers::TriggersPage;
use crate::ui::*;
use crate::util::now_secs;
use orbit_core::ai;
use orbit_core::config::*;
use orbit_core::hotkey::{self, Hotkey};
use orbit_core::model::*;
use orbit_core::sites::{host_of, normalize_url};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const MIN_W: f32 = 820.0;
pub const MIN_H: f32 = 560.0;
pub const NAV: f32 = 206.0;
const PAD: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Page {
    #[default]
    Workspaces,
    TimeMachine,
    Triggers,
    Ai,
    Search,
    Appearance,
    General,
}

const PAGES: [(Page, &str, Icon); 7] = [
    (Page::Workspaces, "Workspaces", Icon::Workspace),
    (Page::TimeMachine, "Time machine", Icon::History),
    (Page::Triggers, "Triggers", Icon::Zap),
    (Page::Ai, "AI helper", Icon::Sparkles),
    (Page::Search, "Search", Icon::Search),
    (Page::Appearance, "Appearance", Icon::Palette),
    (Page::General, "General", Icon::Sliders),
];

#[derive(Default)]
pub struct SettingsView {
    pub page: Page,
    scroll: f32,
    content_h: f32,
    new_name: String,
    /// Workspace being renamed, with the text so far.
    rename: Option<(String, String)>,
    expanded: Option<String>,
    site_name: String,
    site_url: String,
    site_error: bool,
    accent_text: Option<String>,
    pub recording: bool,
    record_error: bool,
    last_focus: Option<Id>,
    entered: Option<Page>,
    timeline: Timeline,
    triggers: TriggersPage,
    project: ProjectEditor,
    /// How tall the open card turned out to be.
    open_h: f32,
}

fn ago(then: u64) -> String {
    let s = now_secs().saturating_sub(then);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} min ago", (s + 30) / 60),
        5400..=86_399 => match (s + 1800) / 3600 {
            1 => "1 hour ago".into(),
            h => format!("{h} hours ago"),
        },
        _ => match s / 86_400 {
            1 => "yesterday".into(),
            d => format!("{d} days ago"),
        },
    }
}

pub(crate) fn title(ui: &Ui, col: R, y: f32, s: &str) -> f32 {
    ui.p.text(s, R::new(col.x, y, col.w, 36.0), 25.0, Weight::Semibold, Align::Left, ui.t.text);
    y + 52.0
}

pub(crate) fn section(ui: &Ui, col: R, y: f32, s: &str, hint: &str) -> f32 {
    ui.p.text(s, R::new(col.x, y, col.w, 24.0), 16.0, Weight::Semibold, Align::Left, ui.t.text);
    if hint.is_empty() {
        return y + 32.0;
    }
    y + 25.0 + ui.p.para(hint, col.x, y + 25.0, col.w, 13.0, ui.t.muted) + 11.0
}

impl SettingsView {
    /// Pages that show live data load it again the next time they are drawn.
    pub fn shown(&mut self) {
        self.entered = None;
        self.timeline.reset();
    }

    /// Opens a new routine for a look, ready to be named.
    pub fn review(&mut self, ws: &Workspace, s: &mut UiState) {
        self.expanded = Some(ws.id.clone());
        s.focus = Some(id("rename"));
        s.select_all(id("rename"), &ws.name);
        self.rename = Some((ws.id.clone(), ws.name.clone()));
    }

    pub fn go(&mut self, page: Page) {
        self.page = page;
        self.scroll = 0.0;
        self.recording = false;
    }

    pub fn frame(&mut self, ui: &mut Ui, sh: &mut Shared, size: (f32, f32)) -> Vec<Action> {
        let mut acts = Vec::new();
        let t = ui.t;
        let (w, h) = size;

        if self.recording {
            self.record(ui, &mut acts);
        }

        // Ctrl+1 to Ctrl+7 jump between pages.
        ui.i.keys.retain(|k| {
            if k.ctrl && !k.alt && (0x31..=0x37).contains(&k.vk) {
                self.go(PAGES[(k.vk - 0x31) as usize].0);
                return false;
            }
            true
        });

        if self.entered != Some(self.page) {
            self.entered = Some(self.page);
            match self.page {
                Page::TimeMachine => acts.push(Action::LoadHistory),
                Page::Triggers => acts.push(Action::LoadRunning),
                _ => {}
            }
        }

        let slot = PAGES.iter().position(|p| p.0 == self.page).unwrap_or(0) as f32;
        let bar = ui.s.anim(id("nav-bar"), slot, 28.0);
        let row = R::new(10.0, 16.0 + bar * 42.0, NAV - 20.0, 38.0);
        look::chosen(ui.p, row, 8.0, &t);
        ui.p.fill(R::new(row.x, row.y + 11.0, 3.0, 16.0), 1.5, t.accent);
        for (n, (page, label, icon)) in PAGES.iter().enumerate() {
            let r = R::new(10.0, 16.0 + n as f32 * 42.0, NAV - 20.0, 38.0);
            let i = id(label);
            let resp = ui.hit(i, r);
            if resp.clicked {
                self.go(*page);
            }
            let on = self.page == *page;
            let c = if on || resp.hover { t.text } else { t.muted };
            ui.p.icon(*icon, r.x + 14.0, r.y + 10.0, 18.0, if on { t.accent } else { c });
            ui.p.text(label, R::new(r.x + 43.0, r.y, r.w - 50.0, r.h), 14.0, if on { Weight::Medium } else { Weight::Regular }, Align::Left, c);
            ui.focus_ring(i, r, 8.0);
        }
        let ix = sh.indexer.get();
        let status = if ix.ready { format!("{} apps, {} files", ix.apps.len(), ix.file_count()) } else { "Reading your files".to_string() };
        ui.p.text(&status, R::new(24.0, h - 40.0, NAV - 34.0, 20.0), 12.0, Weight::Regular, Align::Left, t.faint);

        // Content, scrolled.
        let area = R::new(NAV, 0.0, w - NAV, h);
        let max = (self.content_h - h).max(0.0);
        if ui.i.wheel != 0.0 && ui.hovering(area) {
            self.scroll -= ui.i.wheel * 90.0;
        }
        self.scroll = self.scroll.clamp(0.0, max);
        let sc = ui.s.anim(id("scroll"), self.scroll, 30.0).clamp(0.0, max);
        ui.view = Some(area);
        let col = R::new(NAV + PAD, 0.0, (w - NAV - 2.0 * PAD).min(760.0), 0.0);
        let mut y = 26.0 - sc;
        let p = ui.p;
        p.clip(area, || {
            y = match self.page {
                Page::Workspaces => self.workspaces(ui, sh, col, y, &mut acts),
                Page::TimeMachine => self.timeline.frame(ui, sh, col, y, &mut acts),
                Page::Triggers => self.triggers.frame(ui, sh, col, y, &mut acts),
                Page::Ai => self.ai(ui, sh, col, y, &mut acts),
                Page::Search => self.search(ui, sh, col, y, &mut acts),
                Page::Appearance => self.appearance(ui, sh, col, y, &mut acts),
                Page::General => self.general(ui, sh, col, y, &mut acts),
            };
        });
        self.content_h = y + sc + 40.0;
        ui.view = None;
        if max > 0.0 {
            let len = (h * h / self.content_h).max(30.0);
            ui.p.fill(R::new(w - 7.0, 4.0 + (h - len - 8.0) * sc / max, 3.0, len), 1.5, alpha(t.faint, 0.6));
        }
        // Keep keyboard focus visible.
        if ui.s.focus != self.last_focus {
            self.last_focus = ui.s.focus;
            if let Some(f) = ui.focused_area().filter(|f| f.x >= NAV) {
                if f.y < 20.0 {
                    self.scroll = (self.scroll + f.y - 60.0).max(0.0);
                } else if f.bottom() > h - 20.0 {
                    self.scroll = (self.scroll + f.bottom() - h + 60.0).min(max);
                }
                ui.s.animating = true;
            }
        }

        // Notices.
        let shown = ui.s.anim(id("toast"), sh.toast.is_some() as u8 as f32, 18.0);
        if let Some(toast) = &sh.toast {
            let undo = toast.undo.is_some();
            let tw = ui.p.g.measure(&toast.text, 13.0, Weight::Regular).min(w - 200.0);
            let bw = tw + if undo { 140.0 } else { 60.0 };
            let lines = &toast.details;
            let bh = 44.0 + lines.len().min(4) as f32 * 19.0 + if lines.is_empty() { 0.0 } else { 6.0 };
            let widest = lines.iter().take(4).map(|l| ui.p.g.measure(l, 12.0, Weight::Regular) + 64.0).fold(bw, f32::max).min(w - 60.0);
            let r = R::new((w + NAV - widest) / 2.0, h - (bh + 20.0) * shown, widest, bh);
            let corner = t.radius(10.0, r);
            ui.p.fill(r, corner, t.notice);
            ui.p.stroke(r, corner, 1.0, alpha(t.line, 1.6));
            let (icon, c) = if lines.is_empty() { (Icon::Check, t.accent) } else { (Icon::Alert, t.danger) };
            ui.p.icon(icon, r.x + 15.0, r.y + 13.0, 18.0, c);
            ui.p.text(&toast.text, R::new(r.x + 44.0, r.y, tw + 4.0, 44.0), 13.0, Weight::Regular, Align::Left, t.text);
            for (n, l) in lines.iter().take(4).enumerate() {
                ui.p.text(l, R::new(r.x + 44.0, r.y + 40.0 + n as f32 * 19.0, r.w - 60.0, 18.0), 12.0, Weight::Regular, Align::Left, t.muted);
            }
            if undo && ui.button("toast-undo", R::new(r.right() - 82.0, r.y + 7.0, 72.0, 30.0), "Undo", None, Look::Plain) {
                acts.push(Action::Undo);
            }
        }
        acts
    }

    fn workspaces(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "Workspaces");
        let bw = ui.button_width("Save current layout", true);
        let f = ui.text_field("new-ws", R::new(col.x, y, col.w - bw - 10.0, 36.0), &mut self.new_name, "Name this layout, for example Writing", 14.0, true);
        if ui.button("save-ws", R::new(col.right() - bw, y, bw, 36.0), "Save current layout", Some(Icon::Save), Look::Primary) || f.submitted {
            let name = self.new_name.trim();
            let name = if name.is_empty() { next_name(&sh.workspaces.workspaces) } else { name.to_string() };
            acts.push(Action::Save(name));
            self.new_name.clear();
        }
        y += 46.0;
        let (tw, ow) = (ui.button_width("Teach a routine", true), ui.button_width("Open a shared setup", true));
        if sh.teaching {
            ui.p.icon(Icon::Record, col.x + 2.0, y + 8.0, 16.0, t.accent);
            ui.p.text("Watching what you do", R::new(col.x + 28.0, y, 170.0, 32.0), 13.0, Weight::Medium, Align::Left, t.text);
            let fw = ui.button_width("Finish", false);
            if ui.button("teach-done", R::new(col.x + 180.0, y, fw, 32.0), "Finish", None, Look::Primary) {
                acts.push(Action::Learned(None));
            }
            if ui.button("teach-stop", R::new(col.x + 186.0 + fw, y, ui.button_width("Stop without saving", false), 32.0), "Stop without saving", None, Look::Quiet) {
                acts.push(Action::Forgot);
            }
        } else {
            if ui.button("teach", R::new(col.x, y, tw, 32.0), "Teach a routine", Some(Icon::Record), Look::Quiet) {
                acts.push(Action::Teach);
            }
            if ui.button("setup", R::new(col.x + tw + 6.0, y, ow, 32.0), "Open a shared setup", Some(Icon::Download), Look::Quiet) {
                acts.push(Action::PickSetup);
            }
        }
        y += 46.0;
        if let Some(ws) = &sh.shared {
            y = project::shared(ui, sh, ws, col, y, acts);
        } else {
            ui.s.set_anim(id("shared-map"), 0.0);
        }

        if sh.workspaces.workspaces.is_empty() {
            let r = R::new(col.x, y, col.w, 236.0);
            // An invented two-monitor desk shows what a workspace is better than a sentence can.
            let demo = demo();
            let open = ui.s.anim(id("demo"), 1.0, 5.0);
            look::card(ui.p, r, 12.0, &t);
            map::draw(ui.p, R::new(r.x, r.y + 28.0, r.w, 104.0), &demo, &sh.icons, &t, open);
            ui.p.text("Arrange your windows, then save them here", R::new(r.x, r.y + 150.0, r.w, 24.0), 16.0, Weight::Semibold, Align::Center, t.text);
            let tip = format!("Restore any layout later from here, the tray, or {}.", sh.settings.hotkey);
            ui.p.text(&tip, R::new(r.x, r.y + 178.0, r.w, 20.0), 13.0, Weight::Regular, Align::Center, t.muted);
            return r.bottom();
        }

        let list = sh.workspaces.workspaces.clone();
        for ws in &list {
            let open = self.expanded.as_ref() == Some(&ws.id);
            let k = ui.s.anim(id(&format!("exp{}", ws.id)), open as u8 as f32, 22.0);
            let full = if open && self.open_h > 0.0 { self.open_h } else { ws.windows.len() as f32 * 34.0 + 330.0 };
            let extra = full * k;
            let r = R::new(col.x, y, col.w, 118.0 + extra);
            look::card(ui.p, r, 12.0, &t);
            let shown = ui.s.anim(id(&format!("card{}", ws.id)), 1.0, 9.0);
            map::draw(ui.p, R::new(r.x + 14.0, r.y + 14.0, 164.0, 90.0), ws, &sh.icons, &t, shown);

            let x = r.x + 198.0;
            let renaming = self.rename.as_ref().is_some_and(|n| n.0 == ws.id);
            if renaming {
                let mut text = self.rename.take().map(|n| n.1).unwrap_or_default();
                let e = ui.text_field("rename", R::new(x - 8.0, r.y + 12.0, r.right() - x - 6.0, 32.0), &mut text, "Name", 15.0, true);
                if e.submitted || (!e.focused && !text.trim().is_empty()) {
                    if !text.trim().is_empty() {
                        acts.push(Action::Rename(ws.id.clone(), text.trim().to_string()));
                    }
                } else if !e.cancelled && e.focused {
                    self.rename = Some((ws.id.clone(), text));
                }
                ui.i.keys.retain(|k| !k.is(VK_ESCAPE));
            } else {
                ui.p.text(&ws.name, R::new(x, r.y + 14.0, r.right() - x - 14.0, 24.0), 17.0, Weight::Semibold, Align::Left, t.text);
            }
            let info = match sh.restoring_id.as_ref().filter(|i| **i == ws.id).and(sh.restoring) {
                Some((done, total)) => format!("Restoring {done} of {total}"),
                None => format!("{}{}, saved {}", if ws.routine { "Routine, " } else { "" }, map::summary(ws), ago(ws.saved_at)),
            };
            ui.p.text(&info, R::new(x, r.y + 40.0, r.right() - x - 14.0, 20.0), 12.5, Weight::Regular, Align::Left, t.muted);

            let by = r.y + 72.0;
            let mut bx = x;
            let n = |s: &str| format!("{s}{}", ws.id);
            let mut button = |ui: &mut Ui, name: &str, label: &str, icon: Option<Icon>, look: Look| {
                let w = if label.is_empty() { 32.0 } else { ui.button_width(label, icon.is_some()) };
                let hit = ui.button(&n(name), R::new(bx, by, w, 32.0), label, icon, look);
                bx += w + 6.0;
                hit
            };
            if button(ui, "restore", if ws.routine { "Run" } else { "Restore" }, None, Look::Primary) {
                acts.push(Action::Restore(ws.id.clone()));
            }
            // Updating saves every window, which is not what a routine is.
            if !ws.routine && button(ui, "update", "Update", None, Look::Plain) {
                acts.push(Action::Update(ws.id.clone()));
            }
            if button(ui, "more", if open { "Done" } else { "Edit" }, None, Look::Plain) {
                self.expanded = if open { None } else { Some(ws.id.clone()) };
                self.open_h = 0.0;
                self.project = Default::default();
                acts.push(Action::LoadProject);
            }
            if button(ui, "share", "", Some(Icon::Share), Look::Quiet) {
                acts.push(Action::Share(ws.id.clone()));
            }
            if button(ui, "ren", "", Some(Icon::Pencil), Look::Quiet) {
                ui.s.focus = Some(id("rename"));
                ui.s.select_all(id("rename"), &ws.name);
                self.rename = Some((ws.id.clone(), ws.name.clone()));
            }
            if button(ui, "del", "", Some(Icon::Trash), Look::Quiet) {
                acts.push(Action::Delete(ws.id.clone()));
            }

            if k > 0.01 {
                let clip = R::new(r.x, r.y + 112.0, r.w, extra);
                let p = ui.p;
                p.clip(clip, || {
                    let mut wy = r.y + 118.0;
                    ui.p.hline(r.x + 14.0, wy - 4.0, r.w - 28.0, t.line);
                    let mut on = ws.minimize_others;
                    if ui.toggle(&n("min"), R::new(r.x + 18.0, wy, r.w - 36.0, 52.0), "Minimize everything else", "Clears other windows out of the way when this workspace is restored.", &mut on) {
                        acts.push(Action::MinimizeOthers(ws.id.clone(), on));
                    }
                    wy += 54.0;
                    for (i, w) in ws.windows.iter().enumerate() {
                        map::app_icon(ui.p, &sh.icons, &w.app, R::new(r.x + 18.0, wy + 7.0, 20.0, 20.0), &t);
                        ui.p.text(&w.app.name, R::new(r.x + 50.0, wy, 180.0, 34.0), 13.0, Weight::Medium, Align::Left, t.text);
                        let detail = w.folder.as_deref().unwrap_or(&w.title);
                        ui.p.text(detail, R::new(r.x + 240.0, wy, r.w - 300.0, 34.0), 12.5, Weight::Regular, Align::Left, t.muted);
                        if ui.button(&format!("rm{}-{i}", ws.id), R::new(r.right() - 46.0, wy + 3.0, 28.0, 28.0), "", Some(Icon::X), Look::Quiet) {
                            acts.push(Action::RemoveWindow(ws.id.clone(), i));
                        }
                        wy += 34.0;
                    }
                    wy += 8.0;
                    ui.p.hline(r.x + 14.0, wy, r.w - 28.0, t.line);
                    wy = self.project.frame(ui, sh, ws, R::new(r.x + 18.0, wy + 6.0, r.w - 36.0, 0.0), acts);
                    if open {
                        self.open_h = wy - r.y - 112.0;
                    }
                });
            }
            y = r.bottom() + 12.0;
        }
        y
    }

    fn ai(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "AI helper");
        let intro = "Type a request in the search, such as \u{201c}put my browser on the left and my notes on the right\u{201d}. Orbit shows the steps it would take, and nothing happens until you press Enter.";
        y += ui.p.para(intro, col.x, y, col.w, 14.0, t.muted) + 18.0;
        let was = sh.settings.ai;
        let hint = if sh.ai_key { "While this is off, nothing is ever sent." } else { "Add your API key below to use it. While this is off, nothing is ever sent." };
        let mut changed = ui.toggle("ai-on", R::new(col.x, y, col.w, 50.0), "Use the AI helper", hint, &mut sh.settings.ai);
        y += 74.0;

        y = section(ui, col, y, "Your API key", "The helper runs on Claude, made by Anthropic, and each request is billed to your own API account. The key is encrypted by Windows and stays on this PC.");
        let state = if sh.ai_key { "A key is saved" } else { "No key yet" };
        let r = R::new(col.x, y, col.w, 58.0);
        look::card(ui.p, r, 10.0, &t);
        ui.p.icon(Icon::Key, r.x + 18.0, r.y + 19.0, 20.0, if sh.ai_key { t.accent } else { t.muted });
        ui.p.text(state, R::new(r.x + 52.0, r.y, 200.0, r.h), 14.0, Weight::Medium, Align::Left, t.text);
        let mut bx = r.right() - 12.0;
        let mut button = |ui: &mut Ui, name: &str, label: &str, look: Look| {
            let w = ui.button_width(label, false);
            bx -= w;
            let hit = ui.button(name, R::new(bx, r.y + 12.0, w, 34.0), label, None, look);
            bx -= 8.0;
            hit
        };
        if sh.ai_key {
            if button(ui, "ai-del", "Remove", Look::Quiet) {
                acts.push(Action::RemoveKey);
            }
            if button(ui, "ai-paste", "Replace", Look::Plain) {
                acts.push(Action::PasteKey);
            }
            if button(ui, "ai-check", "Test key", Look::Plain) {
                acts.push(Action::CheckKey);
            }
        } else {
            if button(ui, "ai-paste", "Paste copied key", Look::Primary) {
                acts.push(Action::PasteKey);
            }
            if button(ui, "ai-get", "Get a key", Look::Plain) {
                acts.push(Action::Open(crate::ai::KEYS_PAGE.into()));
            }
        }
        y = r.bottom() + 10.0;
        if let Some(note) = &sh.ai_note {
            let (text, c) = match note {
                Ok(s) => (s, t.muted),
                Err(s) => (s, t.danger),
            };
            y += ui.p.para(text, col.x, y, col.w, 13.0, c) + 6.0;
        }
        y += 18.0;

        y = section(ui, col, y, "Model", "Opus is the most capable and costs the most. Haiku is the quickest and cheapest.");
        let models = ai::Model::LIST.map(|m| m.0);
        if let Some(n) = ui.segments("ai-model", col.x, y, &ai::Model::LIST.map(|m| m.1), at(&models, sh.settings.ai_model)) {
            sh.settings.ai_model = models[n];
            changed = true;
        }
        y += 62.0;

        let sent = "Your message, which apps are open and where, monitor sizes, and the names of your installed apps and workspaces go to Anthropic. File contents and your history never do.";
        y = section(ui, col, y, "What gets sent when you ask", sent);
        changed |= ui.toggle("ai-titles", R::new(col.x, y, col.w, 50.0), "Include window titles", "Helps tell two windows of one app apart. Titles often show the name of a file or page. Private browser windows are left out.", &mut sh.settings.ai_titles);
        if changed {
            if sh.settings.ai && !was && !sh.ai_key {
                sh.ai_note = Some(Err("Add your API key to finish setting this up.".into()));
            }
            acts.push(Action::SettingsChanged);
        }
        y + 60.0
    }

    fn search(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "Search");
        let ix = sh.indexer.get();

        y = section(ui, col, y, "Folders", "File and folder names inside these are searchable. Orbit never reads what is in the files.");
        let folders = sh.settings.folders.clone().unwrap_or_default();
        for (i, f) in folders.iter().enumerate() {
            let r = R::new(col.x, y, col.w, 42.0);
            look::card(ui.p, r, 8.0, &t);
            let root = ix.roots.iter().find(|r| r.path == *f);
            let (note, c) = match root {
                Some(r) if !r.found => ("Not found".to_string(), t.danger),
                Some(r) => (map::plural(r.items.len(), "item"), t.muted),
                None => ("Reading".to_string(), t.muted),
            };
            ui.p.icon(Icon::Folder, r.x + 14.0, r.y + 12.0, 18.0, t.muted);
            ui.p.text(f, R::new(r.x + 44.0, r.y, r.w - 200.0, r.h), 13.5, Weight::Regular, Align::Left, t.text);
            ui.p.text(&note, R::new(r.right() - 150.0, r.y, 100.0, r.h), 12.5, Weight::Regular, Align::Right, c);
            if ui.button(&format!("rmf{f}"), R::new(r.right() - 38.0, r.y + 7.0, 28.0, 28.0), "", Some(Icon::X), Look::Quiet) {
                acts.push(Action::RemoveFolder(i));
            }
            y += 48.0;
        }
        let bw = ui.button_width("Add folder", true);
        if ui.button("add-folder", R::new(col.x, y + 2.0, bw, 34.0), "Add folder", Some(Icon::Plus), Look::Plain) {
            acts.push(Action::AddFolder);
        }
        let rw = ui.button_width("Refresh now", true);
        if ui.button("rescan", R::new(col.x + bw + 8.0, y + 2.0, rw, 34.0), "Refresh now", Some(Icon::Refresh), Look::Quiet) {
            acts.push(Action::Rescan);
        }
        if ix.capped {
            ui.p.text("Only the first 60,000 items are searchable.", R::new(col.x + bw + rw + 22.0, y + 2.0, 320.0, 34.0), 12.5, Weight::Regular, Align::Left, t.danger);
        }
        y += 48.0;
        let mut changed = ui.toggle("recent", R::new(col.x, y, col.w, 50.0), "Recent files", "Include documents you opened lately, wherever they are.", &mut sh.settings.recent_files);
        y += 72.0;

        y = section(ui, col, y, "Websites", "");
        let sites = sh.settings.sites.clone();
        for (i, s) in sites.iter().enumerate() {
            let r = R::new(col.x, y, col.w, 42.0);
            look::card(ui.p, r, 8.0, &t);
            ui.p.icon(Icon::Globe, r.x + 14.0, r.y + 12.0, 18.0, t.muted);
            ui.p.text(&s.name, R::new(r.x + 44.0, r.y, r.w * 0.4 - 50.0, r.h), 13.5, Weight::Regular, Align::Left, t.text);
            ui.p.text(&s.url, R::new(r.x + r.w * 0.4, r.y, r.w * 0.6 - 50.0, r.h), 12.5, Weight::Regular, Align::Left, t.muted);
            if ui.button(&format!("rms{}{i}", s.url), R::new(r.right() - 38.0, r.y + 7.0, 28.0, 28.0), "", Some(Icon::X), Look::Quiet) {
                acts.push(Action::RemoveSite(i));
            }
            y += 48.0;
        }
        let aw = ui.button_width("Add website", true);
        let left = col.w - aw - 20.0;
        let a = ui.text_field("site-url", R::new(col.x, y, left * 0.55, 34.0), &mut self.site_url, "Address, for example github.com", 13.5, true);
        let b = ui.text_field("site-name", R::new(col.x + left * 0.55 + 10.0, y, left * 0.45, 34.0), &mut self.site_name, "Name (optional)", 13.5, true);
        if a.changed {
            self.site_error = false;
        }
        if ui.button("add-site", R::new(col.right() - aw, y, aw, 34.0), "Add website", Some(Icon::Plus), Look::Plain) || a.submitted || b.submitted {
            match normalize_url(&self.site_url) {
                Some(url) => {
                    let name = if self.site_name.trim().is_empty() { host_of(&url).to_string() } else { self.site_name.trim().to_string() };
                    sh.settings.sites.push(Site { name, url });
                    changed = true;
                    self.site_url.clear();
                    self.site_name.clear();
                    ui.s.focus = Some(id("site-url"));
                }
                None => self.site_error = true,
            }
        }
        y += 40.0;
        if self.site_error {
            ui.p.text("Enter a web address such as github.com or https://example.com/page.", R::new(col.x, y, col.w, 20.0), 12.5, Weight::Regular, Align::Left, t.danger);
            y += 22.0;
        }
        y += 6.0;
        changed |= ui.toggle("bookmarks", R::new(col.x, y, col.w, 50.0), "Browser bookmarks", "Read bookmarks from Chrome, Edge, Brave and Vivaldi on this PC.", &mut sh.settings.browser_bookmarks);
        if changed {
            acts.push(Action::SettingsChanged);
        }
        y + 60.0
    }

    fn appearance(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let before = sh.settings.clone();
        let mut y = title(ui, col, y, "Appearance");

        // Each style is shown as a small window made of it.
        let gap = 12.0;
        let w = (col.w - 3.0 * gap) / 4.0;
        for (n, (style, name)) in Style::LIST.iter().enumerate() {
            let r = R::new(col.x + n as f32 * (w + gap), y, w, 132.0);
            let i = id(name);
            let resp = ui.hit(i, r);
            let on = sh.settings.style == *style;
            let k = ui.s.anim(i, if on { 1.0 } else if resp.hover { 0.35 } else { 0.0 }, 22.0);
            let shot = R::new(r.x + 4.0, r.y + 4.0, r.w - 8.0, 98.0);
            let corner = t.radius(12.0, shot);
            ui.p.stroke(shot.inset(-4.0), corner + 4.0, 2.0, alpha(t.accent, k));
            preview(ui.p, shot, &Theme::new(&Settings { style: *style, ..sh.settings.clone() }, t.light, false));
            ui.p.text(name, R::new(r.x, shot.bottom() + 8.0, r.w, 20.0), 13.0, Weight::Medium, Align::Center, if on { t.text } else { t.muted });
            ui.focus_ring(i, r, 8.0);
            if resp.clicked {
                sh.settings.style = *style;
            }
        }
        y += 150.0;

        let x = col.x + 150.0;
        let label = |ui: &Ui, y: f32, s: &str| ui.p.text(s, R::new(col.x, y, 146.0, 36.0), 14.0, Weight::Regular, Align::Left, t.text);
        label(ui, y, "Mode");
        let modes = [Mode::Dark, Mode::Light, Mode::System];
        if let Some(n) = ui.segments("mode", x, y, &["Dark", "Light", "Match Windows"], at(&modes, sh.settings.mode)) {
            sh.settings.mode = modes[n];
        }
        y += 60.0;

        y = section(ui, col, y, "Accent color", "");
        let mut ax = col.x;
        for (name, hex) in ACCENTS {
            let r = R::new(ax, y, 72.0, 70.0);
            let i = id(name);
            let resp = ui.hit(i, r);
            let on = sh.settings.accent.eq_ignore_ascii_case(hex);
            let c = parse_color(hex).unwrap_or_default();
            let k = ui.s.anim(i, if on { 1.0 } else if resp.hover { 0.4 } else { 0.0 }, 22.0);
            let d = 34.0;
            let dot = R::new(r.x + (r.w - d) / 2.0, r.y + 6.0, d, d);
            ui.p.stroke(dot.inset(-4.5 * k), d, 2.0 * k, [c[0], c[1], c[2], k]);
            ui.p.fill(dot, d / 2.0, [c[0], c[1], c[2], 1.0]);
            ui.p.text(name, R::new(r.x, r.y + 48.0, r.w, 18.0), 12.0, Weight::Regular, Align::Center, if on { t.text } else { t.muted });
            ui.focus_ring(i, r, 8.0);
            if resp.clicked {
                sh.settings.accent = hex.to_string();
                self.accent_text = None;
            }
            ax += 76.0;
            if ax + 72.0 > col.right() {
                ax = col.x;
                y += 76.0;
            }
        }
        if ax > col.x {
            y += 84.0;
        }
        label(ui, y, "Custom");
        let mut text = self.accent_text.clone().unwrap_or_else(|| sh.settings.accent.clone());
        let e = ui.text_field("accent", R::new(x, y, 130.0, 34.0), &mut text, "#F0B45A", 13.5, true);
        let ok = parse_color(&text);
        if e.changed {
            if ok.is_some() {
                sh.settings.accent = format!("#{}", text.trim().trim_start_matches('#').to_uppercase());
            }
            self.accent_text = Some(text.clone());
        } else if !e.focused {
            self.accent_text = None;
        }
        if let Some(c) = ok {
            ui.p.fill(R::new(x + 142.0, y + 5.0, 24.0, 24.0), 12.0, [c[0], c[1], c[2], 1.0]);
        } else {
            ui.p.text("Use six digits, such as #6DB9EE.", R::new(x + 142.0, y, 260.0, 34.0), 12.5, Weight::Regular, Align::Left, t.danger);
        }
        y += 60.0;

        y = section(ui, col, y, "Surface", "");
        if sh.settings.style == Style::Soft {
            y += ui.p.para("Soft is shaped by its own shadows, so it is always solid.", col.x, y, col.w, 13.0, t.muted) + 16.0;
        } else {
            let hint = if sh.backdrop { "Let a blurred hint of the desktop through." } else { "Let a hint of the desktop through. Blur needs Windows 11." };
            ui.toggle("transparency", R::new(col.x, y, col.w, 50.0), "Transparency", hint, &mut sh.settings.transparency);
            y += 58.0;
            if sh.settings.transparency && sh.backdrop {
                let mut clear = 1.0 - sh.settings.opacity;
                y = percent(ui, col, x, y, "Strength", &mut clear, (0.0, 1.0 - MIN_OPACITY, 0.02));
                sh.settings.opacity = 1.0 - clear;
            }
        }
        y = percent(ui, col, x, y, "Roundness", &mut sh.settings.corners, (0.0, 2.0, 0.1));
        y += 14.0;

        y = section(ui, col, y, "Size and place", "");
        label(ui, y, "Size");
        let zooms = [0.9, 1.0, 1.1, 1.25, 1.4];
        let near = (0..zooms.len()).min_by_key(|&n| ((zooms[n] - sh.settings.zoom).abs() * 1000.0) as i32).unwrap_or(1);
        if let Some(n) = ui.segments("zoom", x, y, &["90%", "100%", "110%", "125%", "140%"], near) {
            sh.settings.zoom = zooms[n];
        }
        y += 48.0;
        label(ui, y, "Result spacing");
        let spacings = [Spacing::Compact, Spacing::Regular, Spacing::Roomy];
        if let Some(n) = ui.segments("spacing", x, y, &["Compact", "Regular", "Roomy"], at(&spacings, sh.settings.spacing)) {
            sh.settings.spacing = spacings[n];
        }
        y += 48.0;
        label(ui, y, "Palette opens");
        if let Some(n) = ui.segments("place", x, y, &["Near the top", "In the middle"], sh.settings.centered as usize) {
            sh.settings.centered = n == 1;
        }
        y += 62.0;

        y = section(ui, col, y, "Motion", "");
        ui.toggle("animations", R::new(col.x, y, col.w, 50.0), "Animations", "Also off when Windows animation effects are off.", &mut sh.settings.animations);
        y += 58.0;
        if sh.settings.animations {
            label(ui, y, "Speed");
            let speeds = [0.55, 1.0, 1.8];
            let near = (0..3).min_by_key(|&n| ((speeds[n] - sh.settings.motion).abs() * 1000.0) as i32).unwrap_or(1);
            if let Some(n) = ui.segments("motion", x, y, &["Gentle", "Normal", "Quick"], near) {
                sh.settings.motion = speeds[n];
            }
            y += 56.0;
        }
        let rw = ui.button_width("Reset appearance", true);
        if ui.button("look-reset", R::new(col.x, y, rw, 34.0), "Reset appearance", Some(Icon::Undo), Look::Quiet) {
            sh.settings.reset_appearance();
            self.accent_text = None;
        }
        if sh.settings != before {
            acts.push(Action::AppearanceChanged);
        }
        y + 50.0
    }

    fn record(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        for k in std::mem::take(&mut ui.i.keys) {
            let vk = VIRTUAL_KEY(k.vk as u16);
            if matches!(vk, VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN | VK_LCONTROL | VK_RCONTROL | VK_LSHIFT | VK_RSHIFT | VK_LMENU | VK_RMENU) {
                continue;
            }
            if k.is(VK_ESCAPE) {
                self.recording = false;
                acts.push(Action::Recording(false));
                return;
            }
            let win = unsafe { GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 };
            let mods = [(k.ctrl, hotkey::CTRL), (k.alt, hotkey::ALT), (k.shift, hotkey::SHIFT), (win, hotkey::WIN)];
            let hk = Hotkey { mods: mods.iter().filter(|m| m.0).fold(0, |a, m| a | m.1), vk: k.vk };
            self.record_error = !hk.is_safe();
            if hk.is_safe() {
                self.recording = false;
                acts.push(Action::SetHotkey(hk));
            }
        }
        ui.i.chars.clear();
        if ui.i.pressed {
            self.recording = false;
            acts.push(Action::Recording(false));
        }
    }

    fn general(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "General");
        y = section(ui, col, y, "Palette shortcut", "Opens search from anywhere in Windows.");
        let r = R::new(col.x, y, 230.0, 42.0);
        let label = if self.recording { "Press the new keys" } else { sh.settings.hotkey.as_str() };
        look::well(ui.p, r, 8.0, &t);
        ui.p.stroke(r, t.radius(8.0, r), if self.recording { 1.6 } else { 1.0 }, if self.recording { t.accent } else { t.line });
        ui.p.text(label, r, 15.0, Weight::Medium, Align::Center, if self.recording { t.accent } else { t.text });
        let was = self.recording;
        let cw = ui.button_width(if was { "Cancel" } else { "Change" }, false);
        if ui.button("record", R::new(r.right() + 10.0, y + 4.0, cw, 34.0), if was { "Cancel" } else { "Change" }, None, Look::Plain) && !was {
            self.recording = true;
            self.record_error = false;
            acts.push(Action::Recording(true));
        }
        y += 50.0;
        let warn = if self.recording && self.record_error {
            Some("Include Ctrl, Alt or the Windows key.".to_string())
        } else if !sh.hotkey_ok && !self.recording {
            Some(format!("Another program is using {}. Choose different keys.", sh.settings.hotkey))
        } else {
            None
        };
        if let Some(msg) = warn {
            ui.p.icon(Icon::Alert, col.x, y + 1.0, 16.0, t.danger);
            ui.p.text(&msg, R::new(col.x + 24.0, y, col.w - 24.0, 18.0), 12.5, Weight::Regular, Align::Left, t.danger);
            y += 24.0;
        }
        y += 18.0;

        y = section(ui, col, y, "Startup", "");
        let mut auto = sh.autostart;
        if ui.toggle("autostart", R::new(col.x, y, col.w, 50.0), "Start with Windows", "Orbit waits quietly in the tray until you call it.", &mut auto) {
            acts.push(Action::Autostart(auto));
        }
        y += 70.0;

        y = section(ui, col, y, "Shared setups", "A setup holds app names, window places, websites and the accent color. Your files, folders and window titles are never in it.");
        let mut opens = sh.opens_setups;
        if ui.toggle("setups", R::new(col.x, y, col.w, 50.0), "Open .orbit files with Orbit", "Double-click a setup to look at it before adding it.", &mut opens) {
            acts.push(Action::OpensSetups(opens));
        }
        y += 74.0;

        y = section(ui, col, y, "Restoring workspaces", "");
        let mut changed = ui.toggle("launch", R::new(col.x, y, col.w, 50.0), "Open apps that are closed", "When off, only windows that are already open are moved.", &mut sh.settings.launch_missing);
        y += 58.0;
        changed |= ui.toggle("args", R::new(col.x, y, col.w, 50.0), "Reopen documents", "Start apps with the same file or options they had when you saved.", &mut sh.settings.reuse_arguments);
        if changed {
            acts.push(Action::SettingsChanged);
        }
        y += 74.0;

        y = section(ui, col, y, "Your data", "Settings and workspaces are stored only on this PC.");
        let bw = ui.button_width("Open data folder", true);
        if ui.button("data", R::new(col.x, y, bw, 34.0), "Open data folder", Some(Icon::FolderOpen), Look::Plain) {
            acts.push(Action::OpenData);
        }
        ui.p.text(concat!("Orbit ", env!("CARGO_PKG_VERSION")), R::new(col.right() - 160.0, y, 160.0, 34.0), 12.5, Weight::Regular, Align::Right, t.faint);
        y + 44.0
    }
}

fn at<T: PartialEq>(list: &[T], v: T) -> usize {
    list.iter().position(|x| *x == v).unwrap_or(0)
}

/// A labelled slider that shows its value. Returns the next free line.
fn percent(ui: &mut Ui, col: R, x: f32, y: f32, label: &str, v: &mut f32, (min, max, step): (f32, f32, f32)) -> f32 {
    let t = ui.t;
    ui.p.text(label, R::new(col.x, y, 146.0, 36.0), 14.0, Weight::Regular, Align::Left, t.text);
    let w = (col.right() - x - 60.0).min(300.0);
    ui.slider(label, R::new(x, y, w, 36.0), v, min, max, step);
    ui.p.text(&format!("{:.0}%", *v * 100.0), R::new(x + w + 14.0, y, 50.0, 36.0), 13.0, Weight::Regular, Align::Left, t.muted);
    y + 48.0
}

/// A small window in the given theme.
fn preview(p: &Painter, r: R, t: &Theme) {
    let corner = t.radius(10.0, r);
    look::background(p, r, corner, t);
    look::window_edge(p, r, corner, t);
    let x = r.x + 14.0;
    let w = r.w - 28.0;
    p.fill(R::new(x, r.y + 15.0, w * 0.46, 6.0), 3.0, t.text);
    p.fill(R::new(r.right() - 26.0, r.y + 12.0, 12.0, 12.0), 6.0, t.fill);
    look::card(p, R::new(x, r.y + 33.0, w, 25.0), 7.0, t);
    p.fill(R::new(x + 9.0, r.y + 43.0, w * 0.55, 5.0), 2.5, t.muted);
    look::control(p, R::new(x, r.y + 68.0, w * 0.44, 18.0), 6.0, true, 0.0, t);
    look::control(p, R::new(x + w * 0.52, r.y + 68.0, w * 0.44, 18.0), 6.0, false, 0.0, t);
}

pub fn next_name(list: &[Workspace]) -> String {
    (1..).map(|n| format!("Workspace {n}")).find(|n| !list.iter().any(|w| w.name.eq_ignore_ascii_case(n))).unwrap_or_default()
}

fn demo() -> Workspace {
    let mon = |l, w, h, primary| Monitor { bounds: Rect::new(l, 0, l + w, h), work: Rect::new(l, 0, l + w, h), dpi: 96, primary, ..Default::default() };
    let win = |monitor, l, t, r, b| SavedWindow { rect: Rect::new(l, t, r, b), monitor, ..Default::default() };
    Workspace {
        monitors: vec![mon(0, 2560, 1440, true), mon(2560, 1440, 1440, false)],
        windows: vec![win(0, 40, 40, 1560, 1400), win(0, 1620, 40, 2520, 700), win(0, 1620, 760, 2520, 1400), win(1, 2600, 40, 3960, 1400)],
        ..Default::default()
    }
}
