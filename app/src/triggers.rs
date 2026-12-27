//! The triggers page.
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::look;
use crate::map;
use crate::settings::{section, title};
use crate::ui::*;
use crate::util::now_secs;
use orbit_core::model::AppRef;
use orbit_core::search::fold;
use orbit_core::triggers::{Trigger, When};

pub struct TriggersPage {
    monitors: bool,
    count: usize,
    app_text: String,
    app: Option<AppRef>,
    workspace: Option<String>,
    put_back: bool,
}

impl Default for TriggersPage {
    fn default() -> Self {
        Self { monitors: false, count: 2, app_text: String::new(), app: None, workspace: None, put_back: true }
    }
}

pub fn describe(w: &When) -> String {
    match w {
        When::AppOpens(a) => format!("When {} opens", a.name),
        When::Monitors(1) => "When only one monitor is connected".into(),
        When::Monitors(n) => format!("When {n} monitors are connected"),
    }
}

impl TriggersPage {
    /// Buttons that wrap, of which one is chosen. Returns the clicked one and the new bottom edge.
    fn chips(ui: &mut Ui, key: &str, x: f32, y: f32, right: f32, labels: &[&str], on: Option<usize>) -> (Option<usize>, f32) {
        let (mut cx, mut cy, mut hit) = (x, y, None);
        for (i, l) in labels.iter().enumerate() {
            let w = ui.button_width(l, false).min(right - x);
            if cx + w > right {
                cx = x;
                cy += 38.0;
            }
            if ui.button(&format!("{key}{i}"), R::new(cx, cy, w, 32.0), l, None, if on == Some(i) { Look::Primary } else { Look::Plain }) {
                hit = Some(i);
            }
            cx += w + 6.0;
        }
        (hit, cy + 32.0)
    }

    pub fn frame(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "Triggers");
        let name_of = |i: &str| sh.workspaces.workspaces.iter().find(|w| w.id == i).map(|w| w.name.clone());

        let list = sh.triggers.triggers.clone();
        for tr in &list {
            let r = R::new(col.x, y, col.w, 60.0);
            look::card(ui.p, r, 10.0, &t);
            match &tr.when {
                When::AppOpens(a) => map::app_icon(ui.p, &sh.icons, a, R::new(r.x + 16.0, r.y + 17.0, 26.0, 26.0), &t),
                When::Monitors(_) => ui.p.icon(Icon::Monitor, r.x + 18.0, r.y + 19.0, 22.0, t.muted),
            }
            let mut on = tr.enabled;
            let ws = name_of(&tr.workspace);
            let then = match (&ws, tr.put_back && matches!(tr.when, When::AppOpens(_))) {
                (Some(w), true) => format!("Restore {w}, and put things back when it closes"),
                (Some(w), false) => format!("Restore {w}"),
                (None, _) => "Its workspace was deleted, so it does nothing".into(),
            };
            let row = R::new(r.x + 58.0, r.y + 5.0, r.w - 58.0 - 58.0, 50.0);
            if ui.toggle(&format!("tr{}", tr.id), row, &describe(&tr.when), &then, &mut on) {
                if let Some(x) = sh.triggers.triggers.iter_mut().find(|x| x.id == tr.id) {
                    x.enabled = on;
                }
                acts.push(Action::TriggersChanged);
            }
            if ui.button(&format!("trx{}", tr.id), R::new(r.right() - 44.0, r.y + 16.0, 28.0, 28.0), "", Some(Icon::X), Look::Quiet) {
                sh.triggers.triggers.retain(|x| x.id != tr.id);
                acts.push(Action::TriggersChanged);
            }
            y += 68.0;
        }
        if !list.is_empty() {
            y += 12.0;
        }

        y = section(ui, col, y, "New trigger", "Arrange your windows automatically. The app you are using keeps the focus.");
        if sh.workspaces.workspaces.is_empty() {
            ui.p.text("Save a workspace first. A trigger needs one to restore.", R::new(col.x, y, col.w, 24.0), 13.5, Weight::Regular, Align::Left, t.text);
            let w = ui.button_width("Go to workspaces", true);
            if ui.button("tr-ws", R::new(col.x, y + 34.0, w, 34.0), "Go to workspaces", Some(Icon::Workspace), Look::Plain) {
                acts.push(Action::ShowWorkspaces);
            }
            return y + 80.0;
        }

        let label = |ui: &Ui, y: f32, s: &str| ui.p.text(s, R::new(col.x, y, 80.0, 32.0), 14.0, Weight::Regular, Align::Left, t.muted);
        let x = col.x + 84.0;
        label(ui, y, "When");
        let (hit, b) = Self::chips(ui, "tr-kind", x, y, col.right(), &["An app opens", "Monitors change"], Some(self.monitors as usize));
        if let Some(h) = hit {
            self.monitors = h == 1;
        }
        y = b + 10.0;
        if self.monitors {
            let (hit, b) = Self::chips(ui, "tr-mon", x, y, col.right(), &["1 monitor", "2 monitors", "3 monitors", "4 monitors"], Some(self.count - 1));
            if let Some(h) = hit {
                self.count = h + 1;
            }
            y = b + 16.0;
        } else {
            let f = R::new(x, y, col.right() - x, 34.0);
            let e = ui.text_field("tr-app", f, &mut self.app_text, "Type an app's name", 13.5, true);
            if e.changed {
                self.app = None;
            }
            y += 40.0;
            if self.app.is_none() {
                let found = self.candidates(sh);
                if found.is_empty() {
                    let hint = if self.app_text.trim().is_empty() { "Open apps are listed here. You can also type a name." } else { "No match. Start the app once, then come back here." };
                    ui.p.text(hint, R::new(x, y, f.w, 24.0), 12.5, Weight::Regular, Align::Left, t.muted);
                    y += 28.0;
                }
                for (i, a) in found.iter().enumerate() {
                    let r = R::new(x, y, f.w, 36.0);
                    let me = id(&format!("tr-pick{i}"));
                    let resp = ui.hit(me, r);
                    if resp.hover {
                        ui.p.fill(r, 7.0, t.raised);
                    }
                    ui.focus_ring(me, r, 7.0);
                    map::app_icon(ui.p, &sh.icons, a, R::new(r.x + 9.0, r.y + 8.0, 20.0, 20.0), &t);
                    ui.p.text(&a.name, R::new(r.x + 40.0, r.y, r.w - 50.0, r.h), 13.5, Weight::Regular, Align::Left, t.text);
                    if resp.clicked || (e.submitted && i == 0 && !self.app_text.trim().is_empty()) {
                        self.app_text = a.name.clone();
                        ui.s.put_caret_at_end(id("tr-app"), &a.name);
                        self.app = Some(a.clone());
                    }
                    y += 38.0;
                }
            }
            y += 10.0;
        }

        label(ui, y, "Restore");
        let names: Vec<&str> = sh.workspaces.workspaces.iter().map(|w| w.name.as_str()).collect();
        let on = self.workspace.as_ref().and_then(|i| sh.workspaces.workspaces.iter().position(|w| w.id == *i));
        let (hit, b) = Self::chips(ui, "tr-w", x, y, col.right(), &names, on);
        if let Some(h) = hit {
            self.workspace = Some(sh.workspaces.workspaces[h].id.clone());
        }
        y = b + 14.0;
        if !self.monitors {
            ui.toggle("tr-back", R::new(x, y, col.right() - x, 50.0), "Put things back afterwards", "When the app closes, your windows return to where they were.", &mut self.put_back);
            y += 62.0;
        }
        let when = if self.monitors { Some(When::Monitors(self.count)) } else { self.app.clone().map(When::AppOpens) };
        let ready = when.is_some() && on.is_some();
        let w = ui.button_width("Add trigger", true);
        if ui.button("tr-add", R::new(x, y, w, 36.0), "Add trigger", Some(Icon::Plus), if ready { Look::Primary } else { Look::Plain }) {
            if let (Some(when), Some(workspace), true) = (when, self.workspace.clone(), ready) {
                let id = format!("{:x}-{}", now_secs(), sh.triggers.triggers.len());
                // The newest rule for the same event wins, so the older one goes.
                sh.triggers.triggers.retain(|t| t.when != when);
                sh.triggers.triggers.push(Trigger { id, when, workspace, put_back: self.put_back && !self.monitors, enabled: true });
                acts.push(Action::TriggersChanged);
                *self = Self::default();
            }
        }
        if !ready {
            let need = if !self.monitors && self.app.is_none() { "Choose an app first." } else { "Choose a workspace." };
            ui.p.text(need, R::new(x + w + 14.0, y, 240.0, 36.0), 12.5, Weight::Regular, Align::Left, t.muted);
        }
        y + 50.0
    }

    /// Open apps first, since those can be recognised for certain, then installed ones.
    fn candidates(&self, sh: &Shared) -> Vec<AppRef> {
        let q = fold(self.app_text.trim());
        let ix = sh.indexer.get();
        let installed = ix.installed.iter().filter_map(crate::ai::app_ref);
        let mut out: Vec<AppRef> = Vec::new();
        for a in sh.running.iter().cloned().chain(installed.filter(|_| !q.is_empty())) {
            if fold(&a.name).contains(&q) && !out.iter().any(|o| o.name == a.name) {
                out.push(a);
                if out.len() == 5 {
                    break;
                }
            }
        }
        out
    }
}
