//! The command palette.
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::map;
use crate::ui::*;
use crate::util::now_secs;
use orbit_core::search::{self, Hit, Item, Kind, Scope};
use orbit_core::sites::normalize_url;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const W: f32 = 740.0;
pub const H: f32 = 524.0;
const HEAD: f32 = 66.0;
const FOOT: f32 = 38.0;
const ROW: f32 = 50.0;
const SIDE: f32 = 272.0;
const VISIBLE: usize = 8;

#[derive(Default)]
pub struct Palette {
    pub query: String,
    scope: Scope,
    hits: Vec<Hit>,
    sel: usize,
    top: usize,
    /// Mouse position when the list last changed: a resting pointer must not steal the selection.
    rest: Option<(f32, f32)>,
}

const FIELD: &str = "palette-query";

impl Palette {
    pub fn open(&mut self, s: &mut UiState, sh: &Shared) {
        self.query.clear();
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
            .map(|w| Item::new(Kind::Workspace, &w.name, map::summary(w), &format!("ws:{}", w.id)))
            .collect();
        own.extend(sh.settings.sites.iter().map(|s| Item::new(Kind::Site, &s.name, orbit_core::sites::host_of(&s.url), &s.url)));
        let hint = "Type a name, then press Enter";
        own.push(Item::new(Kind::Command, "Save current layout as a workspace", hint, "cmd:save"));
        own.push(Item::new(Kind::Command, "Open Orbit settings", "Command", "cmd:settings"));
        own.push(Item::new(Kind::Command, "Refresh search", "Look for new apps and files now", "cmd:rescan"));
        own.push(Item::new(Kind::Command, "Quit Orbit", "Command", "cmd:quit"));

        let all = own
            .iter()
            .chain(ix.apps.iter())
            .chain(ix.bookmarks.iter())
            .chain(ix.recent.iter())
            .chain(ix.roots.iter().flat_map(|r| r.items.iter()));
        self.hits = search::search(all, q, self.scope, &sh.usage, now_secs(), 40);

        let extra = |title: String, detail: &str, target: String| Hit { item: Item::new(Kind::Command, &title, detail, &target), score: 0, marks: vec![] };
        if self.scope == Scope::All || self.scope == Scope::Workspaces {
            if let Some(name) = q.get(..5).filter(|p| p.eq_ignore_ascii_case("save ")).map(|_| q[5..].trim()).filter(|n| !n.is_empty()) {
                let exists = sh.workspaces.workspaces.iter().any(|w| w.name.eq_ignore_ascii_case(name));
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
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
        self.top = self.top.min(self.sel);
    }

    /// The text cursor, for input method windows, is reported through `UiState`.
    pub fn frame(&mut self, ui: &mut Ui, sh: &Shared) -> Vec<Action> {
        let mut acts = Vec::new();
        let t = ui.t;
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
                VK_NEXT => self.sel = (self.sel + VISIBLE).min(last),
                VK_PRIOR => self.sel = self.sel.saturating_sub(VISIBLE),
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
        ui.p.fill(R::new(cur, (HEAD - 28.0) / 2.0, cur_w, 28.0), 7.0, alpha(t.raised, 1.7));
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
        if ui.i.wheel != 0.0 && n > VISIBLE {
            let step = (-ui.i.wheel * 3.0).round() as i64;
            self.top = (self.top as i64 + step).clamp(0, (n - VISIBLE) as i64) as usize;
            self.sel = self.sel.clamp(self.top, self.top + VISIBLE - 1);
            self.rest = ui.i.mouse;
        }
        if self.sel < self.top {
            self.top = self.sel;
        } else if self.sel >= self.top + VISIBLE {
            self.top = self.sel + 1 - VISIBLE;
        }
        let list_y = HEAD + 9.0;
        let chosen = self.hits.get(self.sel).and_then(|h| h.item.target().strip_prefix("ws:").map(str::to_string));
        let ws = chosen.and_then(|i| sh.workspaces.workspaces.iter().find(|w| w.id == i));
        let side = ui.s.anim(id("side"), ws.is_some() as u8 as f32, 20.0);
        let list_w = W - 18.0 - SIDE * side;

        let slot = (self.sel - self.top) as f32;
        let bar = ui.s.anim(id("bar"), slot, 34.0);
        if n > 0 {
            let r = R::new(9.0, list_y + bar * ROW, list_w, ROW);
            ui.p.fill(r, 9.0, alpha(t.raised, 1.5));
            ui.p.fill(R::new(r.x, r.y + 14.0, 3.0, ROW - 28.0), 1.5, t.accent);
        }
        for (k, h) in self.hits.iter().enumerate().skip(self.top).take(VISIBLE) {
            let r = R::new(9.0, list_y + (k - self.top) as f32 * ROW, list_w, ROW);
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
            draw_icon(ui, sh, &h.item, R::new(r.x + 14.0, r.y + 12.0, 26.0, 26.0));
            let tw = r.w - 56.0 - label_w - 26.0;
            let detail: &str = if matches!(&*h.item.detail, "App" | "Command") { "" } else { &h.item.detail };
            let ty = if detail.is_empty() { r.y + (ROW - 21.0) / 2.0 } else { r.y + 6.0 };
            ui.p.text_marked(&h.item.title, R::new(r.x + 54.0, ty, tw, 21.0), 14.5, Weight::Regular, Align::Left, t.text, &h.marks, t.accent);
            ui.p.text(detail, R::new(r.x + 54.0, r.y + 26.0, tw, 17.0), 12.0, Weight::Regular, Align::Left, t.muted);
            if side < 0.5 {
                ui.p.text(label, R::new(r.right() - label_w - 14.0, r.y, label_w, r.h), 12.0, Weight::Regular, Align::Right, alpha(t.faint, 1.0 - side * 2.0));
            }
        }
        if n > VISIBLE {
            let track = VISIBLE as f32 * ROW;
            let len = (track * VISIBLE as f32 / n as f32).max(24.0);
            let y = list_y + (track - len) * self.top as f32 / (n - VISIBLE) as f32;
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
        let mut key = |k: &str, what: &str| {
            let kw = ui.p.g.measure(k, 11.5, Weight::Semibold).ceil() + 12.0;
            let r = R::new(x, y + (FOOT - 20.0) / 2.0, kw, 20.0);
            ui.p.fill(r, 5.0, alpha(t.raised, 1.6));
            ui.p.text(k, r, 11.5, Weight::Semibold, Align::Center, t.muted);
            let w = ui.p.g.measure(what, 12.0, Weight::Regular).ceil();
            ui.p.text(what, R::new(x + kw + 7.0, y, w + 4.0, FOOT), 12.0, Weight::Regular, Align::Left, t.muted);
            x += kw + w + 27.0;
        };
        match sel {
            Some(Kind::Workspace) => key("Enter", "Restore"),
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
        acts.push(Action::HidePalette);
        if let Some(name) = target.strip_prefix("cmd:save:") {
            acts.push(Action::Save(name.to_string()));
            return;
        }
        acts.push(Action::Used(target.clone()));
        acts.push(match target.as_str() {
            "cmd:settings" => Action::Settings,
            "cmd:rescan" => Action::Rescan,
            "cmd:quit" => Action::Quit,
            t => match t.strip_prefix("ws:") {
                Some(i) => Action::Restore(i.to_string()),
                None if alt && matches!(item.kind, Kind::File | Kind::Folder | Kind::Recent) => Action::Reveal(target),
                None => Action::Open(target),
            },
        });
    }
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
        Kind::Workspace => glyph(Icon::Workspace, t.accent),
        Kind::Site => glyph(Icon::Globe, t.muted),
        Kind::Command => {
            let target = item.target();
            glyph(
                match target.as_str() {
                    "cmd:settings" => Icon::Settings,
                    "cmd:quit" => Icon::Power,
                    "cmd:rescan" => Icon::Refresh,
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
