//! The time machine: a week of window layouts, one small file per day.
use crate::matching::{self, same_app, RunningWindow};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub const KEEP_DAYS: u64 = 7;
const DAY: u64 = 86_400;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    /// Seconds since 1970, UTC.
    pub at: u64,
    pub monitors: Vec<Monitor>,
    pub windows: Vec<SavedWindow>,
}

impl Snapshot {
    pub fn from_layout(ws: Workspace) -> Snapshot {
        let mut windows = ws.windows;
        for w in &mut windows {
            if is_private(&w.title) {
                w.title.clear();
                w.args.clear();
            }
        }
        Snapshot { at: ws.saved_at, monitors: ws.monitors, windows }
    }
    pub fn into_workspace(self, name: &str) -> Workspace {
        Workspace { name: name.into(), monitors: self.monitors, windows: self.windows, saved_at: self.at, ..Default::default() }
    }
    /// True when nothing a person would notice has moved, opened or closed. Titles change all the
    /// time and stacking order changes with every click, so neither counts.
    pub fn looks_like(&self, o: &Snapshot) -> bool {
        if self.monitors != o.monitors || self.windows.len() != o.windows.len() {
            return false;
        }
        let mut left: Vec<&SavedWindow> = o.windows.iter().collect();
        self.windows.iter().all(|w| {
            let same = |x: &&SavedWindow| {
                x.app.exe.eq_ignore_ascii_case(&w.app.exe) && x.app.aumid == w.app.aumid && x.folder == w.folder && x.state == w.state && x.rect.close_to(&w.rect, 6)
            };
            left.iter().position(same).map(|i| left.swap_remove(i)).is_some()
        })
    }
}

/// Browsers put these words in the title of private windows, and those titles are never kept.
pub fn is_private(title: &str) -> bool {
    let t = title.to_lowercase();
    ["inprivate", "incognito", "private browsing", "private window"].iter().any(|w| t.contains(w))
}

/// Days since 1970 in local time. `offset` is local time minus UTC, in seconds.
pub fn day_of(at: u64, offset: i64) -> u64 {
    (at as i64 + offset).max(0) as u64 / DAY
}

fn file_day(name: &str) -> Option<u64> {
    name.strip_prefix("day-")?.strip_suffix(".jsonl")?.parse().ok()
}

pub fn append(dir: &Path, s: &Snapshot, offset: i64) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("day-{}.jsonl", day_of(s.at, offset)));
    let mut line = serde_json::to_vec(s)?;
    line.push(b'\n');
    // If the last write was cut short, start on a fresh line so only that one entry is lost.
    if fs::read(&path).is_ok_and(|b| b.last().is_some_and(|&c| c != b'\n')) {
        line.insert(0, b'\n');
    }
    fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(&line)
}

/// Everything remembered, oldest first. Damaged lines are skipped.
pub fn load(dir: &Path) -> Vec<Snapshot> {
    let mut out: Vec<Snapshot> = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if file_day(&e.file_name().to_string_lossy()).is_some() {
            let text = fs::read(e.path()).unwrap_or_default();
            out.extend(text.split(|&c| c == b'\n').filter_map(|l| serde_json::from_slice(l).ok()));
        }
    }
    out.retain(|s| s.at > 0);
    out.sort_by_key(|s| s.at);
    out
}

pub fn prune(dir: &Path, today: u64) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if file_day(&e.file_name().to_string_lossy()).is_some_and(|d| d + KEEP_DAYS <= today) {
            let _ = fs::remove_file(e.path());
        }
    }
}

pub fn forget(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if file_day(&e.file_name().to_string_lossy()).is_some() {
            fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

/// What the screen looked like at `t`: the last change before it, or the first one after it
/// if that is within the hour. Older than a day does not count as an answer.
pub fn at(all: &[Snapshot], t: u64) -> Option<&Snapshot> {
    all.iter().rev().find(|s| s.at <= t && t - s.at < DAY).or_else(|| all.iter().find(|s| s.at > t && s.at - t < 3600))
}

/// The layout to offer after a restart. Windows close one by one while a PC shuts down, so a
/// fuller layout from the last three minutes is preferred over the very last one.
pub fn before_restart(all: &[Snapshot]) -> Option<&Snapshot> {
    let last = all.last()?;
    let best = all.iter().rev().take_while(|s| last.at - s.at <= 180).max_by_key(|s| (s.windows.len(), s.at))?;
    Some(if best.windows.len() >= last.windows.len() + 2 { best } else { last })
}

/// Worth offering only if most of those windows are gone.
pub fn mostly_gone(s: &Snapshot, open: &[RunningWindow]) -> bool {
    let here = matching::assign(&s.windows, open).iter().flatten().count();
    s.windows.len() >= 2 && here * 2 < s.windows.len()
}

/// Understands "3pm", "at 15:30", "yesterday 9:15 am", "20 min ago" and "2 hours ago".
pub fn parse_moment(q: &str, now: u64, offset: i64) -> Option<u64> {
    let q = q.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().filter(|w| *w != "at").collect();
    if let [n, unit, "ago"] = words[..] {
        let n: u64 = if n == "an" || n == "a" { 1 } else { n.parse().ok()? };
        let unit = match unit.trim_end_matches('s') {
            "min" | "minute" => 60,
            "hour" | "hr" | "h" => 3600,
            "day" => DAY,
            _ => return None,
        };
        return n.checked_mul(unit).filter(|d| *d <= KEEP_DAYS * DAY).map(|d| now.saturating_sub(d));
    }
    let (back, rest) = match words.split_first()? {
        (&"yesterday", r) => (Some(1), r),
        (&"today", r) => (Some(0), r),
        _ => (None, &words[..]),
    };
    let clock = rest.concat();
    let (digits, pm) = if let Some(d) = clock.strip_suffix("pm") {
        (d, Some(true))
    } else if let Some(d) = clock.strip_suffix("am") {
        (d, Some(false))
    } else {
        (clock.as_str(), None)
    };
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?),
        Some(_) => return None,
        // A bare number is far more likely to be a search than a time.
        None if pm.is_none() => return None,
        None => (digits.parse().ok()?, 0),
    };
    let h = match pm {
        Some(_) if !(1..=12).contains(&h) => return None,
        Some(pm) => h % 12 + if pm { 12 } else { 0 },
        None => h,
    };
    if h > 23 || m > 59 {
        return None;
    }
    let today = day_of(now, offset);
    let when = |back: u64| ((today.saturating_sub(back) * DAY + h * 3600 + m * 60) as i64 - offset).max(0) as u64;
    match back {
        Some(b) => Some(when(b)).filter(|t| *t <= now),
        // "11 pm" said in the morning means last night.
        None => Some(if when(0) <= now { when(0) } else { when(1) }),
    }
}

/// Counts how often each app was part of the layout.
#[derive(Default)]
pub struct Familiar {
    apps: Vec<(AppRef, u32)>,
}

impl Familiar {
    pub fn count(&mut self, s: &Snapshot) {
        let mut seen: Vec<usize> = Vec::new();
        for w in &s.windows {
            let n = self.apps.iter().position(|a| same_app(&a.0, &w.app)).unwrap_or_else(|| {
                self.apps.push((w.app.clone(), 0));
                self.apps.len() - 1
            });
            if !seen.contains(&n) {
                seen.push(n);
                self.apps[n].1 += 1;
            }
        }
    }
    /// The most used first.
    pub fn ranked(&self) -> Vec<AppRef> {
        let mut all = self.apps.clone();
        all.sort_by_key(|a| std::cmp::Reverse(a.1));
        all.into_iter().map(|a| a.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(exe: &str, x: i32) -> SavedWindow {
        SavedWindow { app: AppRef { exe: exe.into(), ..Default::default() }, rect: Rect::new(x, 0, x + 100, 100), title: exe.into(), ..Default::default() }
    }
    fn snap(at: u64, w: &[SavedWindow]) -> Snapshot {
        Snapshot { at, windows: w.to_vec(), monitors: vec![] }
    }

    #[test]
    fn only_visible_changes_count() {
        let a = snap(1, &[win("a", 0), win("b", 200)]);
        let mut b = snap(2, &[win("b", 203), win("a", 0)]);
        b.windows[0].title = "changed".into();
        assert!(a.looks_like(&b));
        b.windows[1].rect = Rect::new(50, 0, 150, 100);
        assert!(!a.looks_like(&b));
        assert!(!a.looks_like(&snap(3, &[win("a", 0)])));
        assert!(!snap(1, &[win("a", 0), win("a", 0)]).looks_like(&snap(1, &[win("a", 0), win("a", 500)])));
    }

    #[test]
    fn files_survive_damage_and_expire() {
        let dir = std::env::temp_dir().join(format!("orbit-history-{}", std::process::id()));
        for d in 0..9 {
            append(&dir, &snap(d * DAY + 100, &[win("a", 0)]), 0).unwrap();
        }
        let f = dir.join("day-8.jsonl");
        fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"{\"at\":5,\"win").unwrap();
        append(&dir, &snap(8 * DAY + 200, &[]), 0).unwrap();
        assert_eq!(load(&dir).len(), 10);
        fs::write(dir.join("keep.txt"), "x").unwrap();
        prune(&dir, 8);
        assert_eq!(load(&dir)[0].at, 2 * DAY + 100);
        forget(&dir).unwrap();
        assert!(load(&dir).is_empty() && dir.join("keep.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_moment() {
        let all = [snap(1000, &[]), snap(5000, &[]), snap(200_000, &[])];
        assert_eq!(at(&all, 4999).unwrap().at, 1000);
        assert_eq!(at(&all, 5000).unwrap().at, 5000);
        assert_eq!(at(&all, 10).unwrap().at, 1000);
        assert!(at(&all, 150_000).is_none());
        assert!(at(&[], 5).is_none());
    }

    #[test]
    fn restart_ignores_the_shutdown_itself() {
        let full = [win("a", 0), win("b", 0), win("c", 0), win("d", 0)];
        let all = [snap(1000, &full), snap(1100, &full[..1])];
        assert_eq!(before_restart(&all).unwrap().at, 1000);
        // Closing things long before the restart was deliberate.
        let all = [snap(1000, &full), snap(9000, &full[..1])];
        assert_eq!(before_restart(&all).unwrap().at, 9000);
        assert!(mostly_gone(&snap(1, &full), &[]));
        let open: Vec<RunningWindow> = full.iter().map(|w| RunningWindow { app: w.app.clone(), ..Default::default() }).collect();
        assert!(!mostly_gone(&snap(1, &full), &open));
    }

    #[test]
    fn spoken_times() {
        // 14:00 local on day 100, five hours behind UTC.
        let off = -5 * 3600;
        let local = |d: u64, h: u64, m: u64| ((d * DAY + h * 3600 + m * 60) as i64 - off) as u64;
        let now = local(100, 14, 0);
        let p = |s: &str| parse_moment(s, now, off);
        assert_eq!(p("9am"), Some(local(100, 9, 0)));
        assert_eq!(p("at 1:30 pm"), Some(local(100, 13, 30)));
        assert_eq!(p("15:00"), Some(local(99, 15, 0)));
        assert_eq!(p("yesterday 12 am"), Some(local(99, 0, 0)));
        assert_eq!(p("20 min ago"), Some(now - 1200));
        assert_eq!(p("an hour ago"), Some(now - 3600));
        for s in ["", "3", "today 11pm", "13pm", "25:00", "3:5", "report 3pm", "90 days ago", "yesterday", "99999999999999999999 min ago"] {
            assert_eq!(p(s), None, "{s}");
        }
    }

    #[test]
    fn private_titles_are_not_kept() {
        let mut w = win("msedge.exe", 0);
        w.title = "Secret page - [InPrivate] - Microsoft Edge".into();
        let s = Snapshot::from_layout(Workspace { windows: vec![w], ..Default::default() });
        assert_eq!(s.windows[0].title, "");
    }
}
