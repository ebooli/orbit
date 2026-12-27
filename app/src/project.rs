//! Editing what else a workspace does, and looking over a setup from someone else.
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::look;
use crate::map;
use crate::shell::{self, Pick};
use crate::ui::*;
use orbit_core::config::{parse_color, ACCENTS};
use orbit_core::model::*;
use orbit_core::project::{is_url, label};
use orbit_core::sites::normalize_url;

#[derive(Default)]
pub struct ProjectEditor {
    url: String,
    wrong: bool,
}

pub fn item_icon(item: &str) -> Icon {
    if is_url(item) {
        Icon::Globe
    } else if label(item).contains('.') {
        Icon::File
    } else {
        Icon::Folder
    }
}

/// "Plan.docx, github.com and 3 more"
pub fn list_items(items: &[String], most: usize) -> String {
    let names: Vec<&str> = items.iter().take(most).map(|i| label(i)).collect();
    match items.len() - names.len() {
        0 => names.join(", "),
        n => format!("{} and {n} more", names.join(", ")),
    }
}

impl ProjectEditor {
    /// Returns the next free line.
    pub fn frame(&mut self, ui: &mut Ui, sh: &mut Shared, ws: &Workspace, area: R, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let n = |s: &str| format!("{s}{}", ws.id);
        let (x, w, mut y) = (area.x, area.w, area.y);
        let mut p = ws.project.clone();
        ui.p.text("Also opens", R::new(x, y, w, 28.0), 14.0, Weight::Semibold, Align::Left, t.text);
        y += 32.0;
        let mut gone = None;
        for (i, item) in p.open.iter().enumerate() {
            ui.p.icon(item_icon(item), x + 1.0, y + 8.0, 18.0, t.muted);
            ui.p.text(label(item), R::new(x + 32.0, y, 180.0, 34.0), 13.0, Weight::Medium, Align::Left, t.text);
            ui.p.text(item, R::new(x + 222.0, y, w - 264.0, 34.0), 12.5, Weight::Regular, Align::Left, t.muted);
            if ui.button(&format!("po{}-{i}", ws.id), R::new(x + w - 28.0, y + 3.0, 28.0, 28.0), "", Some(Icon::X), Look::Quiet) {
                gone = Some(i);
            }
            y += 34.0;
        }
        if let Some(i) = gone {
            p.open.remove(i);
        }
        y += 4.0;
        let (fw, dw) = (ui.button_width("Add file", true), ui.button_width("Add folder", true));
        if ui.button(&n("pfile"), R::new(x, y, fw, 32.0), "Add file", Some(Icon::FilePlus), Look::Plain) {
            acts.push(Action::Pick(ws.id.clone(), Pick::File));
        }
        if ui.button(&n("pfold"), R::new(x + fw + 6.0, y, dw, 32.0), "Add folder", Some(Icon::Folder), Look::Plain) {
            acts.push(Action::Pick(ws.id.clone(), Pick::Folder));
        }
        let ux = x + fw + dw + 16.0;
        let e = ui.text_field(&n("purl"), R::new(ux, y, x + w - ux, 32.0), &mut self.url, "Add a website, then press Enter", 13.0, true);
        self.wrong &= !e.changed;
        if e.submitted && !self.url.trim().is_empty() {
            match normalize_url(&self.url) {
                Some(u) => {
                    p.add(&u);
                    self.url.clear();
                }
                None => self.wrong = true,
            }
        }
        y += 40.0;
        if self.wrong {
            ui.p.text("Enter a web address such as github.com.", R::new(ux, y - 6.0, x + w - ux, 20.0), 12.5, Weight::Regular, Align::Left, t.danger);
            y += 18.0;
        }

        y += 6.0;
        ui.p.text("Also changes", R::new(x, y, w, 28.0), 14.0, Weight::Semibold, Align::Left, t.text);
        y += 34.0;
        let vx = x + 100.0;
        let name = |ui: &Ui, y: f32, s: &str| ui.p.text(s, R::new(x, y, 96.0, 32.0), 13.0, Weight::Regular, Align::Left, t.text);
        // Takes a choice back, so that this part of the PC is left alone again.
        let clear = |ui: &mut Ui, what: &str, y: f32| ui.button(&n(what), R::new(x + w - 30.0, y + 1.0, 30.0, 30.0), "", Some(Icon::X), Look::Quiet);

        name(ui, y, "Wallpaper");
        let (cw, nw) = (ui.button_width("Choose picture", true), ui.button_width("Use current", false));
        if ui.button(&n("pwall"), R::new(vx, y, cw, 32.0), "Choose picture", Some(Icon::Image), Look::Plain) {
            acts.push(Action::Pick(ws.id.clone(), Pick::Picture));
        }
        if ui.button(&n("pnow"), R::new(vx + cw + 6.0, y, nw, 32.0), "Use current", None, Look::Plain) {
            acts.push(Action::UseWallpaper(ws.id.clone()));
        }
        let tx = vx + cw + nw + 18.0;
        let shown = p.wallpaper.as_deref().map_or("Stays the same", label);
        ui.p.text(shown, R::new(tx, y, x + w - tx - 34.0, 32.0), 12.5, Weight::Regular, Align::Left, t.muted);
        if p.wallpaper.is_some() && clear(ui, "pwallx", y) {
            p.wallpaper = None;
        }
        y += 42.0;

        name(ui, y, "Accent color");
        let mut ax = vx;
        for (title, hex) in ACCENTS {
            let r = R::new(ax, y + 3.0, 26.0, 26.0);
            let i = id(&n(title));
            let resp = ui.hit(i, r);
            let on = p.accent.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(hex));
            let k = ui.s.anim(i, if on { 1.0 } else if resp.hover { 0.4 } else { 0.0 }, 22.0);
            let [cr, cg, cb] = parse_color(hex).unwrap_or_default();
            ui.p.fill(r.inset(3.0), 10.0, [cr, cg, cb, 1.0]);
            ui.p.stroke(r, 13.0, 2.0 * k, [cr, cg, cb, k]);
            ui.focus_ring(i, r, 13.0);
            if resp.clicked {
                p.accent = Some(hex.to_string());
            }
            ax += 32.0;
        }
        if p.accent.is_none() {
            ui.p.text("Stays the same", R::new(ax + 8.0, y, 140.0, 32.0), 12.5, Weight::Regular, Align::Left, t.muted);
        } else if clear(ui, "paccx", y) {
            p.accent = None;
        }
        y += 42.0;

        name(ui, y, "Sound output");
        let mut choices = sh.sounds.clone();
        if let Some(s) = p.sound.clone().filter(|s| !choices.iter().any(|c| c.id == s.id)) {
            choices.push(s);
        }
        let end = x + w - 36.0;
        let mut sx = vx;
        for (i, s) in choices.iter().enumerate() {
            let bw = ui.button_width(&s.name, true).min(end - vx);
            if sx > vx && sx + bw > end {
                sx = vx;
                y += 38.0;
            }
            let on = p.sound.as_ref().is_some_and(|c| c.id == s.id);
            if ui.button(&format!("ps{}-{i}", ws.id), R::new(sx, y, bw, 32.0), &s.name, Some(if on { Icon::Check } else { Icon::Sound }), if on { Look::Primary } else { Look::Plain }) {
                p.sound = Some(s.clone());
            }
            sx += bw + 6.0;
        }
        if choices.is_empty() {
            ui.p.text("No speakers or headphones were found", R::new(vx, y, w - 140.0, 32.0), 12.5, Weight::Regular, Align::Left, t.muted);
        } else if p.sound.is_some() && clear(ui, "psndx", y) {
            p.sound = None;
        }
        y += 42.0;

        if p != ws.project {
            if let Some(w) = sh.workspaces.workspaces.iter_mut().find(|w| w.id == ws.id) {
                w.project = p;
                acts.push(Action::ProjectChanged(ws.id.clone()));
            }
        }
        y
    }
}

/// Shows what is in a setup before it is added. Returns the next free line.
pub fn shared(ui: &mut Ui, sh: &Shared, ws: &Workspace, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
    let t = ui.t;
    let installed = sh.indexer.get().installed.clone();
    let mut apps: Vec<(&str, bool)> = Vec::new();
    for w in &ws.windows {
        if !apps.iter().any(|a| a.0 == w.app.name) {
            apps.push((&w.app.name, shell::installed(&w.app, &installed).is_some()));
        }
    }
    let here = apps.iter().filter(|a| a.1).count();
    let missing: Vec<&str> = apps.iter().filter(|a| !a.1).map(|a| a.0).collect();
    let mut lines = Vec::new();
    if !apps.is_empty() {
        lines.push((if here == apps.len() { format!("You have all of its {}", map::plural(here, "app")) } else { format!("You have {here} of its {}", map::plural(apps.len(), "app")) }, t.muted));
    }
    if !missing.is_empty() {
        let more = if missing.len() > 4 { format!(" and {} more", missing.len() - 4) } else { String::new() };
        lines.push((format!("Not on this PC: {}{more}", missing[..missing.len().min(4)].join(", ")), t.danger));
    }
    if !ws.project.open.is_empty() {
        lines.push((format!("Opens {}", list_items(&ws.project.open, 5)), t.muted));
    }
    let r = R::new(col.x, y, col.w, (96.0 + lines.len() as f32 * 21.0).max(140.0));
    look::card(ui.p, r, 12.0, &t);
    ui.p.stroke(r, t.radius(12.0, r), 1.4, t.accent);
    let grow = ui.s.anim(id("shared-map"), 1.0, 9.0);
    map::draw(ui.p, R::new(r.x + 14.0, r.y + 14.0, 164.0, 112.0), ws, &sh.icons, &t, grow);
    let x = r.x + 198.0;
    ui.p.text(&format!("Shared setup: {}", ws.name), R::new(x, r.y + 14.0, r.right() - x - 14.0, 24.0), 17.0, Weight::Semibold, Align::Left, t.text);
    let mut ly = r.y + 40.0;
    for (s, c) in &lines {
        ui.p.text(s, R::new(x, ly, r.right() - x - 14.0, 20.0), 12.5, Weight::Regular, Align::Left, *c);
        ly += 21.0;
    }
    let aw = ui.button_width("Add to my workspaces", true);
    let by = r.bottom() - 46.0;
    if ui.button("shared-add", R::new(x, by, aw, 32.0), "Add to my workspaces", Some(Icon::Plus), Look::Primary) {
        acts.push(Action::AddShared);
    }
    let nw = ui.button_width("Not now", false);
    if ui.button("shared-no", R::new(x + aw + 6.0, by, nw, 32.0), "Not now", None, Look::Plain) {
        acts.push(Action::DropShared);
    }
    r.bottom() + 12.0
}
