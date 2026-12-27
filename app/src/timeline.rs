//! The time machine page: scrub through the day and watch the windows move.
use crate::app::{Action, Shared};
use crate::gfx::*;
use crate::look;
use crate::map;
use crate::settings::{section, title};
use crate::ui::*;
use crate::util::*;
use orbit_core::history::{day_of, Snapshot};
use std::collections::HashMap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Default)]
pub struct Timeline {
    /// Position in the whole history. None follows the newest entry.
    at: Option<usize>,
    sure: bool,
}

impl Timeline {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn frame(&mut self, ui: &mut Ui, sh: &mut Shared, col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = title(ui, col, y, "Time machine");
        let on = sh.settings.time_machine;
        let all = sh.history.clone().unwrap_or_default();
        if all.is_empty() {
            let r = R::new(col.x, y, col.w, 150.0);
            look::card(ui.p, r, 12.0, &t);
            let (a, b) = match (on, sh.history.is_some()) {
                (_, false) => ("Reading your history", ""),
                (true, _) => ("Nothing remembered yet", "Keep working. Orbit notes each change to your windows, and it shows up here."),
                (false, _) => ("The time machine is off", "Turn it on below and Orbit will remember how your windows were arranged."),
            };
            ui.p.icon(Icon::History, r.x + r.w / 2.0 - 13.0, r.y + 26.0, 26.0, t.muted);
            ui.p.text(a, R::new(r.x, r.y + 66.0, r.w, 24.0), 16.0, Weight::Semibold, Align::Center, t.text);
            ui.p.text(b, R::new(r.x + 20.0, r.y + 92.0, r.w - 40.0, 20.0), 13.0, Weight::Regular, Align::Center, t.muted);
            y = r.bottom() + 24.0;
        } else {
            y = self.scrubber(ui, sh, &all, col, y, acts);
        }

        y = section(ui, col, y, "What is kept", "");
        if ui.toggle("tm-on", R::new(col.x, y, col.w, 50.0), "Remember window layouts", "Kept on this PC for 7 days. Titles of private browser windows are left out.", &mut sh.settings.time_machine) {
            acts.push(Action::SettingsChanged);
        }
        y += 60.0;
        let label = if self.sure { "Forget all 7 days?" } else { "Forget everything" };
        let w = ui.button_width(label, true);
        if ui.button("tm-forget", R::new(col.x, y, w, 34.0), label, Some(Icon::Trash), if self.sure { Look::Plain } else { Look::Quiet }) {
            if self.sure {
                acts.push(Action::ForgetHistory);
                self.at = None;
            }
            self.sure = !self.sure;
        }
        if self.sure && ui.button("tm-keep", R::new(col.x + w + 8.0, y, 70.0, 34.0), "Keep", None, Look::Quiet) {
            self.sure = false;
        }
        y + 44.0
    }

    fn scrubber(&mut self, ui: &mut Ui, sh: &Shared, all: &[Snapshot], col: R, y: f32, acts: &mut Vec<Action>) -> f32 {
        let t = ui.t;
        let mut y = y;
        let off = local_offset();
        let mut at = self.at.unwrap_or(all.len() - 1).min(all.len() - 1);
        let day = day_of(all[at].at, off);

        // One chip per day that has anything in it.
        let mut x = col.x;
        let mut i = 0;
        while i < all.len() {
            let d = day_of(all[i].at, off);
            let next = all[i..].iter().position(|s| day_of(s.at, off) != d).map_or(all.len(), |n| i + n);
            let label = day_name(all[i].at);
            let w = ui.button_width(&label, false);
            if ui.button(&format!("day{d}"), R::new(x, y, w, 32.0), &label, None, if d == day { Look::Plain } else { Look::Quiet }) && d != day {
                at = next - 1;
            }
            x += w + 4.0;
            i = next;
        }
        y += 44.0;

        // Track: the width is the span of the day that has entries, at least an hour.
        let day = day_of(all[at].at, off);
        let first = all.iter().position(|s| day_of(s.at, off) == day).unwrap_or(0);
        let last = all.iter().rposition(|s| day_of(s.at, off) == day).unwrap_or(first);
        let hour = |s: u64| ((s as i64 + off) / 3600 * 3600 - off) as u64;
        let (from, to) = (hour(all[first].at), hour(all[last].at) + 3600);
        let map_r = R::new(col.x, y, col.w, 250.0);
        let track = R::new(col.x, map_r.bottom() + 62.0, col.w, 34.0);
        let pos = |s: u64| track.x + 8.0 + (track.w - 16.0) * (s - from) as f32 / (to - from) as f32;
        let me = id("tm-track");
        ui.hit(me, track);
        if ui.held(me) {
            if let Some((mx, _)) = ui.i.mouse {
                let near = |i: &usize| ((pos(all[*i].at) - mx).abs() * 100.0) as i64;
                at = (first..=last).min_by_key(near).unwrap_or(at);
            }
        }
        // The arrow keys work anywhere on the page unless a text field is in use.
        ui.i.keys.retain(|k| {
            match VIRTUAL_KEY(k.vk as u16) {
                _ if k.ctrl || k.alt => return true,
                VK_LEFT => at = at.saturating_sub(1),
                VK_RIGHT => at = (at + 1).min(all.len() - 1),
                VK_HOME => at = 0,
                VK_END => at = all.len() - 1,
                _ => return true,
            }
            false
        });
        if self.at.is_some() || at != all.len() - 1 {
            self.at = Some(at);
        }
        let s = &all[at];

        // The desk at that moment. Each window glides from where it was in the previous one.
        look::card(ui.p, map_r, 12.0, &t);
        let tiles = map::tiles(map_r.inset(16.0), &s.monitors, &s.windows);
        map::draw_screens(ui.p, &tiles.screens, &t);
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut moving = Vec::new();
        for &(n, r) in &tiles.windows {
            let w = &s.windows[n];
            let key = map::icon_key(&w.app);
            let nth = seen.entry(key.clone()).or_default();
            *nth += 1;
            let name = format!("tm{key}{nth}");
            let mut go = |part: &str, v: f32| ui.s.anim(id(&format!("{name}{part}")), v, 15.0);
            // Positions are kept relative to the map, so scrolling the page does not animate them.
            let r = R::new(map_r.x + go("x", r.x - map_r.x), map_r.y + go("y", r.y - map_r.y), go("w", r.w), go("h", r.h));
            moving.push((n, r));
        }
        for &(n, r) in moving.iter().rev() {
            map::draw_tile(ui.p, &sh.icons, &s.windows[n].app, r, n == 0, 1.0, &t);
        }
        map::draw_minimized(ui.p, &sh.icons, &tiles.screens, &s.windows, &t);

        ui.p.text(&clock(s.at), R::new(col.x, map_r.bottom() + 14.0, 180.0, 36.0), 24.0, Weight::Semibold, Align::Left, t.text);
        let what = changes(at.checked_sub(1).filter(|p| *p >= first).map(|p| &all[p]), s);
        let sw = ui.button_width("Save as workspace", true);
        let rw = ui.button_width("Go back to this", true);
        let by = map_r.bottom() + 15.0;
        ui.p.text(&what, R::new(col.x + 128.0, map_r.bottom() + 17.0, col.w - sw - rw - 146.0, 34.0), 13.0, Weight::Regular, Align::Left, t.muted);
        if ui.button("tm-save", R::new(col.right() - sw, by, sw, 34.0), "Save as workspace", Some(Icon::Save), Look::Quiet) {
            acts.push(Action::SaveSnapshot(Box::new(s.clone())));
        }
        if ui.button("tm-go", R::new(col.right() - sw - rw - 6.0, by, rw, 34.0), "Go back to this", Some(Icon::Undo), Look::Primary) {
            acts.push(Action::RestoreSnapshot(Box::new(s.clone())));
        }

        // Bars stand for changes: the taller, the more windows were open.
        let base = track.bottom() - 4.0;
        ui.p.hline(track.x, base, track.w, t.line);
        let most = all[first..=last].iter().map(|s| s.windows.len()).max().unwrap_or(1).max(1) as f32;
        for e in &all[first..=last] {
            let h = 6.0 + 18.0 * e.windows.len() as f32 / most;
            ui.p.fill(R::new(pos(e.at) - 1.0, base - h, 2.0, h), 1.0, alpha(t.faint, 0.75));
        }
        let px = ui.s.anim(me, pos(s.at) - track.x, 30.0) + track.x;
        ui.p.fill(R::new(px - 1.5, track.y, 3.0, track.h - 4.0), 1.5, t.accent);
        ui.p.fill(R::new(px - 7.0, base - 7.0, 14.0, 14.0), 7.0, t.accent);
        ui.focus_ring(me, track, 6.0);

        // Hour labels, thinned out until they fit.
        let hours = (to - from) / 3600;
        let each = [1, 2, 3, 4, 6, 12, 24].into_iter().find(|n| (hours / n) as f32 * 64.0 <= track.w).unwrap_or(24);
        for h in (0..=hours).step_by(each as usize) {
            let at = from + h * 3600;
            let c = pos(at);
            let (r, al) = if c < track.x + 32.0 {
                (R::new(track.x, track.bottom() + 6.0, 80.0, 18.0), Align::Left)
            } else if c > track.right() - 32.0 {
                (R::new(track.right() - 80.0, track.bottom() + 6.0, 80.0, 18.0), Align::Right)
            } else {
                (R::new(c - 40.0, track.bottom() + 6.0, 80.0, 18.0), Align::Center)
            };
            ui.p.text(&clock(at), r, 12.0, Weight::Regular, al, t.faint);
        }
        track.bottom() + 48.0
    }
}

/// One short sentence on what was different from the entry before.
fn changes(before: Option<&Snapshot>, now: &Snapshot) -> String {
    let count = map::plural(now.windows.len(), "window");
    let Some(b) = before else { return format!("{count} open") };
    let missing_from = |a: &Snapshot, b: &Snapshot| -> Vec<String> {
        let mut left: Vec<&str> = b.windows.iter().map(|w| w.app.name.as_str()).collect();
        let mut out = Vec::new();
        for w in &a.windows {
            match left.iter().position(|n| *n == w.app.name) {
                Some(i) => {
                    left.swap_remove(i);
                }
                None => out.push(w.app.name.clone()),
            }
        }
        out
    };
    let (opened, closed) = (missing_from(now, b), missing_from(b, now));
    let list = |v: &[String]| match v {
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, rest @ ..] => format!("{a} and {} more", rest.len()),
        [] => String::new(),
    };
    match (opened.is_empty(), closed.is_empty()) {
        (true, true) if b.monitors != now.monitors => "Monitors changed".into(),
        (true, true) => format!("{count}, rearranged"),
        (false, true) => format!("Opened {}", list(&opened)),
        (true, false) => format!("Closed {}", list(&closed)),
        (false, false) => format!("Opened {}, closed {}", list(&opened), list(&closed)),
    }
}
