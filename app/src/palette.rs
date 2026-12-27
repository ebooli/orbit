//! The command palette.
use crate::ai::Planned;
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::look;
use crate::map;
use crate::ui::*;
use crate::util::*;
use orbit_core::search::{self, Hit, Item, Kind, Scope};
use orbit_core::sites::normalize_url;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const W: f32 = 740.0;
pub const H: f32 = 524.0;
const HEAD: f32 = 66.0;
const FOOT: f32 = 38.0;
const SIDE: f32 = 272.0;

/// A question to the AI helper and what came of it.
pub struct Ask {
    pub said: String,
    pub state: AskState,
    /// What went along with the question, in words.
    pub sent: String,
    pub since: Instant,
    scroll: f32,
    content: f32,
}

pub enum AskState {
    Waiting,
    Failed(String),
    Ready { reply: String, steps: Vec<Planned> },
}

impl Ask {
    pub fn new(said: String) -> Ask {
        Ask { said, state: AskState::Waiting, sent: String::new(), since: Instant::now(), scroll: 0.0, content: 0.0 }
    }
}

#[derive(Default)]
pub struct Palette {
    pub ask: Option<Ask>,
    pub query: String,
    scope: Scope,
    hits: Vec<Hit>,
    sel: usize,
    top: usize,
    /// Mouse position when the list last changed: a resting pointer must not steal the selection.
    rest: Option<(f32, f32)>,
}

const FIELD: &str = "palette-query";
const FINISH: &str = "Finish the routine";
const OFFER: &str = "Restore windows from before the restart";

impl Palette {
    pub fn open(&mut self, s: &mut UiState, sh: &Shared) {
        self.query.clear();
        // An answer that was still being waited for or read is there again after a glance elsewhere.
        self.ask = self.ask.take().filter(|a| a.since.elapsed() < Duration::from_secs(300));
        self.scope = Scope::All;
        self.sel = 0;
        self.top = 0;
        self.rest = None;
        s.focus = Some(id(FIELD));
        s.show_focus = false;
        s.put_caret_at_end(id(FIELD), "");
        s.set_anim(id("open"), 0.0);
        s.set_anim(id("bar"), 0.0);
        s.set_anim(id("side"), 0.0);
        s.set_anim(id("scope"), 0.0);
        self.refresh(sh);
    }

    pub fn refresh(&mut self, sh: &Shared) {
        let ix = sh.indexer.get();
        let q = self.query.trim();
        let mut own: Vec<Item> = sh
            .workspaces
            .workspaces
            .iter()
            .map(|w| Item::new(Kind::Workspace, &w.name, if w.routine { format!("Routine, {}", map::summary(w)) } else { map::summary(w) }, &format!("ws:{}", w.id)))
            .collect();
        own.extend(sh.settings.sites.iter().map(|s| Item::new(Kind::Site, &s.name, orbit_core::sites::host_of(&s.url), &s.url)));
        if sh.undo.is_some() {
            own.push(Item::new(Kind::Command, "Undo last restore", "Put every window back where it was", "cmd:undo"));
        }
        if sh.offer.is_some() {
            own.push(Item::new(Kind::Command, OFFER, "Reopens what was open and where", "cmd:offer"));
        }
        if !sh.ai_ready() {
            own.push(Item::new(Kind::Command, "Set up the AI helper", "Ask for things in your own words", "cmd:ai"));
        }
        own.push(Item::new(Kind::Command, "Open time machine", "See how your windows were earlier", "cmd:time"));
        if sh.teaching {
            own.push(Item::new(Kind::Command, FINISH, "Saves what you did, to run again by name", "cmd:learned:"));
            own.push(Item::new(Kind::Command, "Stop teaching without saving", "Command", "cmd:forgot"));
        } else {
            own.push(Item::new(Kind::Command, "Teach Orbit a routine", "Do it once, then run it by name", "cmd:teach"));
        }
        own.push(Item::new(Kind::Command, "Open a shared setup", "Choose an .orbit file", "cmd:setup"));
        let hint = "Type a name, then press Enter";
        own.push(Item::new(Kind::Command, "Save current layout as a workspace", hint, "cmd:save"));
        own.push(Item::new(Kind::Command, "Orbit settings", "Orbit's own window: workspaces, themes, shortcut", "cmd:settings"));
        own.push(Item::new(Kind::Command, "Refresh search", "Look for new apps and files now", "cmd:rescan"));
        own.push(Item::new(Kind::Command, "Quit Orbit", "Command", "cmd:quit"));

        let all = own
            .iter()
            .chain(ix.apps.iter())
            .chain(ix.bookmarks.iter())
            .chain(ix.recent.iter())
            .chain(ix.roots.iter().flat_map(|r| r.items.iter()));
        self.hits = search::search(all, q, self.scope, &sh.usage, now_secs(), 40);
        if self.scope != Scope::All && !q.is_empty() {
            // Orbit's own commands belong to no filter, so none of them may hide a good match.
            let commands = own.iter().filter(|i| i.kind == Kind::Command);
            self.hits.extend(search::search(commands, q, Scope::All, &sh.usage, now_secs(), 3).into_iter().filter(|h| h.score > 700));
        }

        let extra = |title: String, detail: &str, target: String| Hit { item: Item::new(Kind::Command, &title, detail, &target), score: 0, marks: vec![] };
        if self.scope == Scope::All || self.scope == Scope::Workspaces {
            if let Some(name) = q.get(..5).filter(|p| p.eq_ignore_ascii_case("save ")).map(|_| q[5..].trim()).filter(|n| !n.is_empty()) {
                let exists = sh.workspaces.workspaces.iter().any(|w| w.name.eq_ignore_ascii_case(name));
                if sh.teaching {
                    self.hits.insert(0, extra(format!("Finish and save as \u{201c}{name}\u{201d}"), "Saves what you did, to run again by name", format!("cmd:learned:{name}")));
                    return;
                }
                let detail = if exists { "Replaces the saved layout with the windows open now" } else { "Remembers the windows open now and where they are" };
                self.hits.insert(0, extra(format!("Save layout as \u{201c}{name}\u{201d}"), detail, format!("cmd:save:{name}")));
            }
        }
        if self.scope == Scope::All || self.scope == Scope::Sites {
            if let Some(url) = normalize_url(q).filter(|_| q.contains('.') || q.contains("://")) {
                let strong = self.hits.first().is_some_and(|h| h.score > 800);
                let at = if strong { self.hits.len().min(1) } else { 0 };
                let mut h = extra(format!("Open {q}"), "Website", String::new());
                h.item = Item::new(Kind::Site, &h.item.title, "Website", &url);
                self.hits.insert(at, h);
            }
        }
        if self.scope == Scope::All {
            let now = now_secs();
            if let Some(at) = orbit_core::history::parse_moment(q, now, local_offset()).filter(|_| sh.settings.time_machine) {
                let title = format!("Go back to {}, {}", clock(at), day_name(at));
                self.hits.insert(0, extra(title, "Puts your windows back the way they were then", format!("cmd:go:{at}")));
            }
            if q.is_empty() && sh.offer.is_some() {
                self.hits.retain(|h| h.item.target() != "cmd:offer");
                self.hits.insert(0, extra(OFFER.into(), "Reopens what was open and where", "cmd:offer".into()));
            }
            if q.is_empty() && sh.teaching {
                self.hits.insert(0, extra("Stop teaching without saving".into(), "", "cmd:forgot".into()));
                self.hits.insert(0, extra(FINISH.into(), "Saves what you did, to run again by name", "cmd:learned:".into()));
            }
        }
        if self.scope == Scope::All && sh.ai_ready() {
            let direct = q.strip_prefix('?').or_else(|| q.get(..4).filter(|p| p.eq_ignore_ascii_case("ask ")).map(|_| &q[4..])).map(str::trim);
            let text = direct.unwrap_or(q);
            if text.chars().count() > 2 {
                let item = extra(format!("Ask AI: {text}"), "Shows you what it would do first", format!("cmd:ask:{text}"));
                // Several words that match nothing well read like a request.
                let sentence = text.split_whitespace().count() > 2 && self.hits.first().is_none_or(|h| h.score < 500);
                let end = if direct.is_some() || sentence { 0 } else { self.hits.len() };
                self.hits.insert(end, item);
            }
        }
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
        self.top = self.top.min(self.sel);
    }

    /// The text cursor, for input method windows, is reported through `UiState`.
    pub fn frame(&mut self, ui: &mut Ui, sh: &Shared) -> Vec<Action> {
        if self.ask.is_some() {
            return self.ask_frame(ui, sh);
        }
        let mut acts = Vec::new();
        let t = ui.t;
        let (row, visible) = sh.settings.spacing.rows();
        let n = self.hits.len();
        if self.rest.is_none() {
            // Wherever the pointer happens to be when the palette opens does not count as pointing.
            self.rest = ui.i.mouse;
        }

        // Navigation keys never reach the text field.
        let mut run: Option<(usize, bool)> = None;
        let mut close = false;
        let before = self.sel;
        let old_scope = self.scope;
        ui.i.keys.retain(|k| {
            let vk = VIRTUAL_KEY(k.vk as u16);
            let last = n.saturating_sub(1);
            match vk {
                VK_DOWN => self.sel = if n == 0 || self.sel == last { 0 } else { self.sel + 1 },
                VK_UP => self.sel = if self.sel == 0 { last } else { self.sel - 1 },
                _ if k.ctrl('N') => self.sel = if self.sel >= last { 0 } else { self.sel + 1 },
                _ if k.ctrl('P') => self.sel = if self.sel == 0 { last } else { self.sel - 1 },
                VK_NEXT => self.sel = (self.sel + visible).min(last),
                VK_PRIOR => self.sel = self.sel.saturating_sub(visible),
                VK_TAB => {
                    let i = Scope::LIST.iter().position(|&s| s == self.scope).unwrap_or(0);
                    self.scope = Scope::LIST[(i + if k.shift { 4 } else { 1 }) % 5];
                }
                VK_RETURN => run = Some((self.sel, k.ctrl)),
                VK_ESCAPE => close = true,
                _ if k.ctrl && !k.alt && (0x31..=0x38).contains(&k.vk) => run = Some((self.top + (k.vk - 0x31) as usize, false)),
                _ if k.ctrl(',') || (k.ctrl && k.vk == VK_OEM_COMMA.0 as u32) => acts.push(Action::Settings),
                _ => return true,
            }
            false
        });

        let open = ui.s.anim(id("open"), 1.0, 24.0);
        ui.p.group(open, 0.0, (1.0 - open) * -8.0);

        // Header: the query and the filters.
        ui.p.icon(Icon::Search, 23.0, (HEAD - 21.0) / 2.0, 21.0, t.accent);
        let chips: Vec<f32> = Scope::LIST.iter().map(|s| ui.p.g.measure(s.label(), 12.5, Weight::Medium).ceil() + 18.0).collect();
        let chips_w: f32 = chips.iter().sum();
        let field = R::new(58.0, 0.0, W - 58.0 - chips_w - 30.0, HEAD);
        let edit = ui.text_field(FIELD, field, &mut self.query, "Search or run anything", 20.0, false);
        let mut x = W - chips_w - 16.0;
        let target = x + chips[..Scope::LIST.iter().position(|&s| s == self.scope).unwrap_or(0)].iter().sum::<f32>();
        let cur = ui.s.anim(id("scope"), target - x, 26.0) + x;
        let cur_w = chips[Scope::LIST.iter().position(|&s| s == self.scope).unwrap_or(0)];
        look::chosen(ui.p, R::new(cur, (HEAD - 28.0) / 2.0, cur_w, 28.0), 7.0, &t);
        for (s, w) in Scope::LIST.iter().zip(&chips) {
            let r = R::new(x, (HEAD - 28.0) / 2.0, *w, 28.0);
            let on = *s == self.scope;
            let hover = ui.hovering(r);
            if hover {
                ui.s.hand = true;
                if ui.i.pressed {
                    self.scope = *s;
                }
            }
            ui.p.text(s.label(), r, 12.5, Weight::Medium, Align::Center, if on || hover { t.text } else { t.muted });
            x += w;
        }
        ui.p.hline(0.0, HEAD, W, t.line);

        if edit.changed || self.scope != old_scope {
            self.sel = 0;
            self.top = 0;
            self.rest = ui.i.mouse;
            self.refresh(sh);
        }
        let n = self.hits.len();

        // Results.
        if before != self.sel {
            self.rest = ui.i.mouse;
        }
        if ui.i.wheel != 0.0 && n > visible {
            let step = (-ui.i.wheel * 3.0).round() as i64;
            self.top = (self.top as i64 + step).clamp(0, (n - visible) as i64) as usize;
            self.sel = self.sel.clamp(self.top, self.top + visible - 1);
            self.rest = ui.i.mouse;
        }
        if self.sel < self.top {
            self.top = self.sel;
        } else if self.sel >= self.top + visible {
            self.top = self.sel + 1 - visible;
        }
        let list_y = HEAD + 9.0;
        let chosen = self.hits.get(self.sel).and_then(|h| h.item.target().strip_prefix("ws:").map(str::to_string));
        let ws = chosen.and_then(|i| sh.workspaces.workspaces.iter().find(|w| w.id == i));
        let side = ui.s.anim(id("side"), ws.is_some() as u8 as f32, 20.0);
        let list_w = W - 18.0 - SIDE * side;

        let slot = (self.sel - self.top) as f32;
        let bar = ui.s.anim(id("bar"), slot, 34.0);
        if n > 0 {
            let r = R::new(9.0, list_y + bar * row, list_w, row);
            look::chosen(ui.p, r, 9.0, &t);
            ui.p.fill(R::new(r.x, r.y + 14.0, 3.0, row - 28.0), 1.5, t.accent);
        }
        for (k, h) in self.hits.iter().enumerate().skip(self.top).take(visible) {
            let r = R::new(9.0, list_y + (k - self.top) as f32 * row, list_w, row);
            if ui.hovering(r) {
                ui.s.hand = true;
                if ui.i.mouse != self.rest && self.sel != k {
                    self.sel = k;
                    self.rest = ui.i.mouse;
                    ui.s.animating = true;
                }
                if ui.i.released {
                    run = Some((k, false));
                }
            }
            let label = kind_label(h.item.kind);
            let label_w = ui.p.g.measure(label, 12.0, Weight::Regular) + 4.0;
            draw_icon(ui, sh, &h.item, R::new(r.x + 14.0, r.y + (row - 26.0) / 2.0, 26.0, 26.0));
            let tw = r.w - 56.0 - label_w - 26.0;
            let detail: &str = if matches!(&*h.item.detail, "App" | "Command") { "" } else { &h.item.detail };
            let ty = if detail.is_empty() { r.y + (row - 21.0) / 2.0 } else { r.y + (row - 38.0) / 2.0 };
            ui.p.text_marked(&h.item.title, R::new(r.x + 54.0, ty, tw, 21.0), 14.5, Weight::Regular, Align::Left, t.text, &h.marks, t.accent);
            ui.p.text(detail, R::new(r.x + 54.0, ty + 20.0, tw, 17.0), 12.0, Weight::Regular, Align::Left, t.muted);
            if side < 0.5 {
                ui.p.text(label, R::new(r.right() - label_w - 14.0, r.y, label_w, r.h), 12.0, Weight::Regular, Align::Right, alpha(t.faint, 1.0 - side * 2.0));
            }
        }
        if n > visible {
            let track = visible as f32 * row;
            let len = (track * visible as f32 / n as f32).max(24.0);
            let y = list_y + (track - len) * self.top as f32 / (n - visible) as f32;
            ui.p.fill(R::new(W - 6.0, y, 3.0, len), 1.5, alpha(t.faint, 0.6 * (1.0 - side)));
        }
        if n == 0 {
            let ready = sh.indexer.get().ready;
            let (a, b) = if !ready {
                ("Still reading your files", "Results appear here as they are found.".to_string())
            } else if self.query.trim().is_empty() {
                match self.scope {
                    Scope::Sites => ("No websites saved yet", "Type an address to open it, or add sites in settings.".into()),
                    Scope::Workspaces => ("No workspaces yet", "Arrange your windows, then type \u{201c}save\u{201d} and a name.".into()),
                    _ => ("Nothing here yet", "Choose which folders to search in settings.".into()),
                }
            } else if self.scope != Scope::All {
                ("Nothing found", format!("Press Tab to look beyond {}.", self.scope.label().to_lowercase()))
            } else {
                ("Nothing found", "Check the spelling, or add more folders in settings.".into())
            };
            ui.p.text(a, R::new(0.0, 236.0, W, 24.0), 16.0, Weight::Semibold, Align::Center, t.text);
            ui.p.text(&b, R::new(0.0, 262.0, W, 20.0), 13.0, Weight::Regular, Align::Center, t.muted);
        }

        // The selected workspace, drawn to scale.
        if let Some(ws) = ws {
            let x = W - SIDE * side + 6.0;
            ui.p.group(open * side, 0.0, 0.0);
            let grow = ui.s.anim(id(&format!("map{}", ws.id)), 1.0, 13.0);
            let r = R::new(x, list_y + 4.0, SIDE - 22.0, 168.0);
            map::draw(ui.p, r, ws, &sh.icons, &t, grow);
            let mut y = r.bottom() + 14.0;
            ui.p.text(&ws.name, R::new(x + 2.0, y, r.w, 24.0), 16.0, Weight::Semibold, Align::Left, t.text);
            y += 30.0;
            let mut names: Vec<&str> = Vec::new();
            for w in &ws.windows {
                if !names.contains(&w.app.name.as_str()) {
                    names.push(&w.app.name);
                    if names.len() <= 6 {
                        map::app_icon(ui.p, &sh.icons, &w.app, R::new(x + 2.0, y + 2.0, 16.0, 16.0), &t);
                        ui.p.text(&w.app.name, R::new(x + 26.0, y, r.w - 26.0, 20.0), 12.5, Weight::Regular, Align::Left, t.muted);
                        y += 24.0;
                    }
                }
            }
            if names.len() > 6 {
                ui.p.text(&format!("and {} more", names.len() - 6), R::new(x + 26.0, y, r.w - 26.0, 20.0), 12.5, Weight::Regular, Align::Left, t.faint);
                y += 24.0;
            }
            // Whatever still fits of what else it opens.
            for item in ws.project.open.iter().take(((H - FOOT - 8.0 - y) / 24.0).max(0.0) as usize) {
                ui.p.icon(crate::project::item_icon(item), x + 2.0, y + 2.0, 16.0, t.muted);
                ui.p.text(orbit_core::project::label(item), R::new(x + 26.0, y, r.w - 26.0, 20.0), 12.5, Weight::Regular, Align::Left, t.muted);
                y += 24.0;
            }
            ui.p.group(open, 0.0, 0.0);
        } else {
            for w in &sh.workspaces.workspaces {
                ui.s.set_anim(id(&format!("map{}", w.id)), 0.0);
            }
        }

        // Footer: what the keys do for this result.
        let y = H - FOOT;
        ui.p.hline(0.0, y, W, t.line);
        let sel = self.hits.get(self.sel).map(|h| h.item.kind);
        let mut x = 20.0;
        let mut key = |k: &str, what: &str| key_hint(ui, &mut x, y, k, what);
        match sel {
            Some(Kind::Workspace) => key("Enter", if ws.is_some_and(|w| w.routine) { "Run" } else { "Restore" }),
            Some(Kind::Command) => key("Enter", "Run"),
            Some(_) => key("Enter", "Open"),
            None => {}
        }
        if matches!(sel, Some(Kind::File | Kind::Folder | Kind::Recent)) {
            key("Ctrl Enter", "Show in folder");
        }
        key("Tab", "Filter");
        key("Esc", if self.query.is_empty() { "Close" } else { "Clear" });
        if let Some((done, total)) = sh.restoring {
            ui.p.text(&format!("Restoring {done} of {total}"), R::new(W - 220.0, y, 200.0, FOOT), 12.0, Weight::Medium, Align::Right, t.accent);
        } else {
            // The way to the rest of Orbit for anyone who does not know its shortcut.
            let label = "Open Orbit";
            let w = ui.p.g.measure(label, 12.0, Weight::Medium).ceil() + 40.0;
            let r = R::new(W - w - 10.0, y + 5.0, w, FOOT - 10.0);
            let over = ui.hovering(r);
            if over {
                ui.s.hand = true;
                ui.p.fill(r, t.radius(6.0, r), t.raised);
                if ui.i.released {
                    acts.push(Action::Settings);
                }
            }
            let c = if over { t.text } else { t.muted };
            ui.p.icon(Icon::Settings, r.x + 9.0, r.y + 6.5, 15.0, c);
            ui.p.text(label, R::new(r.x + 30.0, r.y, w - 34.0, r.h), 12.0, Weight::Medium, Align::Left, c);
        }

        if close {
            if self.query.is_empty() {
                acts.push(Action::HidePalette);
            } else {
                self.query.clear();
                self.sel = 0;
                self.top = 0;
                self.refresh(sh);
                ui.s.animating = true;
            }
        }
        if let Some((k, alt)) = run {
            if let Some(h) = self.hits.get(k) {
                self.choose(h.item.clone(), alt, ui.s, sh, &mut acts);
            }
        }
        if ui.s.focus != Some(id(FIELD)) {
            ui.s.focus = Some(id(FIELD));
        }
        acts
    }

    /// The conversation with the AI helper takes the place of the results.
    fn ask_frame(&mut self, ui: &mut Ui, sh: &Shared) -> Vec<Action> {
        let mut acts = Vec::new();
        let t = ui.t;
        let Some(mut ask) = self.ask.take() else { return acts };
        let (mut go, mut close, mut toggle) = (false, false, None);
        ui.i.keys.retain(|k| {
            match VIRTUAL_KEY(k.vk as u16) {
                VK_RETURN => go = true,
                VK_ESCAPE => close = true,
                VK_DOWN => ask.scroll += 40.0,
                VK_UP => ask.scroll -= 40.0,
                VK_TAB => {}
                _ if k.ctrl && !k.alt && (0x31..=0x39).contains(&k.vk) => toggle = Some((k.vk - 0x31) as usize),
                _ => return true,
            }
            false
        });
        let open = ui.s.anim(id("open"), 1.0, 24.0);
        ui.p.group(open, 0.0, (1.0 - open) * -8.0);
        ui.p.icon(Icon::Sparkles, 23.0, (HEAD - 21.0) / 2.0, 21.0, t.accent);
        let hint = match &ask.state {
            AskState::Waiting => "",
            AskState::Failed(_) => "Ask again",
            AskState::Ready { steps, .. } if steps.is_empty() => "Reply or ask something else",
            AskState::Ready { .. } => "Ask for a change, or press Enter to run",
        };
        ui.text_field(FIELD, R::new(58.0, 0.0, W - 84.0, HEAD), &mut self.query, hint, 20.0, false);
        ui.p.hline(0.0, HEAD, W, t.line);

        let area = R::new(0.0, HEAD + 1.0, W, H - HEAD - FOOT - 2.0);
        ask.scroll = (ask.scroll - ui.i.wheel * 70.0).clamp(0.0, (ask.content - area.h).max(0.0));
        let (x, w) = (30.0, W - 60.0);
        let top = area.y + 20.0 - ask.scroll;
        let mut y = top;
        let p = ui.p;
        p.clip(area, || {
            y += p.para(&ask.said, x, y, w, 13.5, t.muted) + 16.0;
            match &mut ask.state {
                AskState::Waiting => {
                    let beat = ask.since.elapsed().as_secs_f32() * 4.0;
                    for i in 0..3 {
                        let up = if ui.s.animate { (beat - i as f32 * 0.7).sin().max(0.0) } else { 0.5 };
                        p.fill(R::new(x + i as f32 * 14.0, y + 8.0 - 4.0 * up, 7.0, 7.0), 3.5, alpha(t.accent, 0.35 + 0.65 * up));
                    }
                    p.text("Thinking", R::new(x + 52.0, y, 200.0, 22.0), 14.5, Weight::Regular, Align::Left, t.text);
                    ui.s.animating |= ui.s.animate;
                    y += 30.0;
                }
                AskState::Failed(why) => {
                    p.icon(Icon::Alert, x, y + 1.0, 18.0, t.danger);
                    y += p.para(why, x + 30.0, y, w - 30.0, 14.5, t.text) + 10.0;
                }
                AskState::Ready { reply, steps } => {
                    y += p.para(reply, x, y, w, 15.0, t.text) + 18.0;
                    if !steps.is_empty() {
                        let card = R::new(x - 8.0, y, w + 16.0, steps.len() as f32 * 44.0 + 12.0);
                        look::card(p, card, 12.0, &t);
                        y += 6.0;
                    }
                    for (n, s) in steps.iter_mut().enumerate() {
                        let r = R::new(x - 2.0, y, w + 4.0, 44.0);
                        let can = s.what.is_some();
                        if can && ui.hovering(r) && ui.hovering(area) {
                            ui.s.hand = true;
                            p.fill(r, t.radius(8.0, r), alpha(t.raised, 0.8));
                            if ui.i.released {
                                toggle = Some(n);
                            }
                        }
                        if toggle == Some(n) && can {
                            s.on = !s.on;
                            ui.s.animating = true;
                        }
                        let dim = if s.on { 1.0 } else { 0.55 };
                        p.icon(s.icon, r.x + 12.0, r.y + 13.0, 18.0, alpha(if can { t.accent } else { t.danger }, dim));
                        p.text(&s.text, R::new(r.x + 44.0, r.y, r.w - 90.0, r.h), 14.0, Weight::Regular, Align::Left, alpha(t.text, dim));
                        if can {
                            let tick = R::new(r.right() - 34.0, r.y + 12.0, 20.0, 20.0);
                            p.fill(tick, 6.0, if s.on { t.fill } else { t.raised });
                            if s.on {
                                p.icon(Icon::Check, tick.x + 3.0, tick.y + 3.0, 14.0, t.on_fill);
                            }
                        }
                        y += 44.0;
                    }
                    if !steps.is_empty() {
                        y += 20.0;
                    }
                }
            }
            if !ask.sent.is_empty() {
                y += p.para(&ask.sent, x, y, w, 12.0, t.faint) + 10.0;
            }
        });
        ask.content = y - top + 26.0;

        let ready = match &ask.state {
            AskState::Ready { steps, .. } => steps.iter().filter(|s| s.on && s.what.is_some()).count(),
            _ => 0,
        };
        let y = H - FOOT;
        ui.p.hline(0.0, y, W, t.line);
        let mut kx = 20.0;
        let typed = !self.query.trim().is_empty();
        let waiting = matches!(ask.state, AskState::Waiting);
        if typed && !waiting {
            key_hint(ui, &mut kx, y, "Enter", "Ask");
        } else if ready > 0 {
            key_hint(ui, &mut kx, y, "Enter", &format!("Run {}", map::plural(ready, "step")));
            key_hint(ui, &mut kx, y, "Ctrl 1\u{2013}9", "Leave a step out");
        }
        key_hint(ui, &mut kx, y, "Esc", if typed { "Clear" } else if waiting { "Cancel" } else { "Back to search" });

        ui.s.focus = Some(id(FIELD));
        if close {
            if typed {
                self.query.clear();
            } else {
                acts.push(Action::AskDone);
                self.sel = 0;
                self.top = 0;
                self.refresh(sh);
                ui.s.animating = true;
                return acts;
            }
        } else if go && typed && !waiting {
            acts.push(Action::Ask(std::mem::take(&mut self.query).trim().to_string()));
            ui.s.put_caret_at_end(id(FIELD), "");
        } else if go && ready > 0 {
            acts.push(Action::RunSteps);
        }
        self.ask = Some(ask);
        acts
    }

    fn choose(&mut self, item: Item, alt: bool, s: &mut UiState, sh: &Shared, acts: &mut Vec<Action>) {
        let target = item.target();
        if target == "cmd:save" {
            // Saving needs a name, so put the cursor where it goes.
            self.query = "save ".into();
            self.scope = Scope::All;
            self.sel = 0;
            s.put_caret_at_end(id(FIELD), &self.query);
            s.animating = true;
            self.refresh(sh);
            return;
        }
        if let Some(text) = target.strip_prefix("cmd:ask:") {
            self.query.clear();
            s.put_caret_at_end(id(FIELD), "");
            s.animating = true;
            acts.push(Action::Ask(text.to_string()));
            return;
        }
        acts.push(Action::HidePalette);
        if let Some(name) = target.strip_prefix("cmd:save:") {
            acts.push(Action::Save(name.to_string()));
            return;
        }
        if let Some(name) = target.strip_prefix("cmd:learned:") {
            acts.push(Action::Learned(Some(name.to_string()).filter(|n| !n.is_empty())));
            return;
        }
        if let Some(at) = target.strip_prefix("cmd:go:").and_then(|t| t.parse().ok()) {
            acts.push(Action::GoTo(at));
            return;
        }
        if target != "cmd:forgot" && target != "cmd:offer" && target != "cmd:undo" {
            acts.push(Action::Used(target.clone()));
        }
        acts.push(match target.as_str() {
            "cmd:settings" => Action::Settings,
            "cmd:rescan" => Action::Rescan,
            "cmd:undo" => Action::UndoRestore,
            "cmd:offer" => Action::RestoreOffer,
            "cmd:time" => Action::TimeMachine,
            "cmd:ai" => Action::AiPage,
            "cmd:teach" => Action::Teach,
            "cmd:forgot" => Action::Forgot,
            "cmd:setup" => Action::PickSetup,
            "cmd:quit" => Action::Quit,
            t => match t.strip_prefix("ws:") {
                Some(i) => Action::Restore(i.to_string()),
                None if alt && matches!(item.kind, Kind::File | Kind::Folder | Kind::Recent) => Action::Reveal(target),
                None => Action::Open(target),
            },
        });
    }
}

/// A key and what it does, in the footer.
fn key_hint(ui: &Ui, x: &mut f32, y: f32, k: &str, what: &str) {
    let t = ui.t;
    let kw = ui.p.g.measure(k, 11.5, Weight::Semibold).ceil() + 12.0;
    let r = R::new(*x, y + (FOOT - 20.0) / 2.0, kw, 20.0);
    ui.p.fill(r, 5.0, alpha(t.raised, 1.6));
    ui.p.text(k, r, 11.5, Weight::Semibold, Align::Center, t.muted);
    let w = ui.p.g.measure(what, 12.0, Weight::Regular).ceil();
    ui.p.text(what, R::new(*x + kw + 7.0, y, w + 4.0, FOOT), 12.0, Weight::Regular, Align::Left, t.muted);
    *x += kw + w + 27.0;
}

fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Workspace => "Workspace",
        Kind::App => "App",
        Kind::Site => "Website",
        Kind::Recent => "Recent",
        Kind::File => "File",
        Kind::Folder => "Folder",
        Kind::Command => "Command",
    }
}

fn draw_icon(ui: &Ui, sh: &Shared, item: &Item, r: R) {
    let t = ui.t;
    let glyph = |i: Icon, c: Col| ui.p.icon(i, r.x + 2.0, r.y + 2.0, r.w - 4.0, c);
    match item.kind {
        Kind::Workspace => {
            let target = item.target();
            let routine = sh.workspaces.workspaces.iter().any(|w| w.routine && target.strip_prefix("ws:") == Some(&w.id));
            glyph(if routine { Icon::Record } else { Icon::Workspace }, t.accent)
        }
        Kind::Site => glyph(Icon::Globe, t.muted),
        Kind::Command => {
            let target = item.target();
            // Orbit's own icon tells its settings apart from the Settings app of Windows.
            let me = (target == "cmd:settings").then(|| std::env::current_exe().ok()).flatten().map(|p| p.to_string_lossy().to_string());
            if let Some((key, px)) = me.and_then(|k| sh.icons.get(&k).map(|px| (k, px))) {
                return ui.p.image(&key, &px, r, 1.0);
            }
            glyph(
                match target.as_str() {
                    "cmd:settings" => Icon::Settings,
                    "cmd:quit" => Icon::Power,
                    "cmd:rescan" => Icon::Refresh,
                    "cmd:undo" => Icon::Undo,
                    "cmd:forgot" => Icon::X,
                    "cmd:setup" => Icon::Download,
                    t if t == "cmd:teach" || t.starts_with("cmd:learned:") => Icon::Record,
                    t if t == "cmd:ai" || t.starts_with("cmd:ask:") => Icon::Sparkles,
                    t if t == "cmd:time" || t == "cmd:offer" || t.starts_with("cmd:go:") => Icon::History,
                    _ => Icon::Save,
                },
                t.muted,
            )
        }
        kind => {
            let key = item.target();
            // Asking for a network file's icon could block, so those get a drawn one.
            let px = if key.starts_with(r"\\") { None } else { sh.icons.get(&key) };
            match px {
                Some(px) => ui.p.image(&key, &px, r, 1.0),
                None => glyph(
                    match kind {
                        Kind::App => Icon::AppWindow,
                        Kind::Folder => Icon::Folder,
                        _ => Icon::File,
                    },
                    t.faint,
                ),
            }
        }
    }
}
