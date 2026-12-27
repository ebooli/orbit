//! Moves saved window rectangles onto whatever monitors are connected now.
use crate::model::{Monitor, Rect};

/// For each saved monitor, the index of the current monitor that should stand in for it.
///
/// A monitor is recognised by its hardware id first, then by device name with the same
/// resolution, then by resolution alone. Anything left over goes to an unused monitor on the
/// same side of the primary, and finally to the primary.
pub fn map_monitors(saved: &[Monitor], current: &[Monitor]) -> Vec<usize> {
    let mut out: Vec<Option<usize>> = vec![None; saved.len()];
    let mut used = vec![false; current.len()];
    if current.is_empty() {
        return vec![0; saved.len()];
    }
    let same_size = |a: &Monitor, b: &Monitor| {
        a.bounds.width() == b.bounds.width() && a.bounds.height() == b.bounds.height()
    };
    type Rule<'a> = Box<dyn Fn(&Monitor, &Monitor) -> bool + 'a>;
    let rules: Vec<Rule> = vec![
        // Identical monitors can share an id, so position breaks the tie first.
        Box::new(|s, c| !s.id.is_empty() && s.id == c.id && s.bounds == c.bounds),
        Box::new(|s, c| !s.id.is_empty() && s.id == c.id),
        Box::new(|s, c| !s.device.is_empty() && s.device == c.device && same_size(s, c)),
        Box::new(|s, c| same_size(s, c) && s.primary == c.primary),
        Box::new(same_size),
        Box::new(|s, c| s.primary && c.primary),
    ];
    for rule in &rules {
        for (i, s) in saved.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            if let Some(j) = (0..current.len()).find(|&j| !used[j] && rule(s, &current[j])) {
                out[i] = Some(j);
                used[j] = true;
            }
        }
    }
    let primary = current.iter().position(|m| m.primary).unwrap_or(0);
    for i in 0..saved.len() {
        if out[i].is_none() {
            // Prefer a spare monitor in roughly the same place.
            let (sx, sy) = saved[i].bounds.center();
            let spare = (0..current.len()).filter(|&j| !used[j]).min_by_key(|&j| {
                let (cx, cy) = current[j].bounds.center();
                (cx - sx).abs() as i64 + (cy - sy).abs() as i64
            });
            if let Some(j) = spare {
                used[j] = true;
            }
            out[i] = Some(spare.unwrap_or(primary));
        }
    }
    out.into_iter().map(|o| o.unwrap_or(primary)).collect()
}

/// Moves `rect` from monitor `from` to monitor `to`.
pub fn place(rect: Rect, from: &Monitor, to: &Monitor) -> Rect {
    let (fw, tw) = (from.work, to.work);
    let same = fw.width() == tw.width() && fw.height() == tw.height() && from.dpi == to.dpi;
    let moved = if same || fw.width() <= 0 || fw.height() <= 0 {
        let (dx, dy) = (tw.left - fw.left, tw.top - fw.top);
        Rect::new(rect.left + dx, rect.top + dy, rect.right + dx, rect.bottom + dy)
    } else {
        let sx = tw.width() as f64 / fw.width() as f64;
        let sy = tw.height() as f64 / fw.height() as f64;
        let x = |v: i32| tw.left + ((v - fw.left) as f64 * sx).round() as i32;
        let y = |v: i32| tw.top + ((v - fw.top) as f64 * sy).round() as i32;
        Rect::new(x(rect.left), y(rect.top), x(rect.right), y(rect.bottom))
    };
    keep_reachable(moved, to)
}

/// Guarantees the title bar can be seen and grabbed, without disturbing windows that merely
/// overhang an edge (snapped windows have invisible borders that do).
pub fn keep_reachable(r: Rect, m: &Monitor) -> Rect {
    let w = m.work;
    let dpi = if m.dpi == 0 { 96 } else { m.dpi } as i32;
    let border = 16 * dpi / 96;
    let grab = 120 * dpi / 96;
    let width = r.width().clamp(1, w.width() + 2 * border);
    let height = r.height().clamp(1, w.height() + 2 * border);
    let grab_w = grab.min(width);
    let left = r.left.clamp(w.left - width + grab_w, (w.right - grab_w).max(w.left - width + grab_w));
    let top = r.top.clamp(w.top - border, (w.bottom - grab / 2).max(w.top - border));
    Rect::new(left, top, left + width, top + height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, l: i32, t: i32, w: i32, h: i32, dpi: u32, primary: bool) -> Monitor {
        Monitor {
            id: id.into(),
            device: format!(r"\\.\{id}"),
            bounds: Rect::new(l, t, l + w, t + h),
            work: Rect::new(l, t, l + w, t + h - 48),
            dpi,
            primary,
        }
    }

    #[test]
    fn unchanged_setup_is_identity() {
        let m = vec![mon("a", 0, 0, 1920, 1080, 96, true), mon("b", 1920, 0, 2560, 1440, 144, false)];
        assert_eq!(map_monitors(&m, &m), vec![0, 1]);
        let r = Rect::new(2000, 50, 3000, 900);
        assert_eq!(place(r, &m[1], &m[1]), r);
    }

    #[test]
    fn follows_hardware_when_windows_renumbers_displays() {
        let saved = vec![mon("a", 0, 0, 1920, 1080, 96, true), mon("b", 1920, 0, 1920, 1080, 96, false)];
        let mut now = vec![mon("b", 1920, 0, 1920, 1080, 96, false), mon("a", 0, 0, 1920, 1080, 96, true)];
        now[0].device = r"\\.\a".into();
        now[1].device = r"\\.\b".into();
        assert_eq!(map_monitors(&saved, &now), vec![1, 0]);
    }

    #[test]
    fn identical_ids_are_told_apart_by_position() {
        let saved = vec![mon("x", 0, 0, 1920, 1080, 96, true), mon("x", 1920, 0, 1920, 1080, 96, false)];
        let now = vec![saved[1].clone(), saved[0].clone()];
        assert_eq!(map_monitors(&saved, &now), vec![1, 0]);
    }

    #[test]
    fn unplugged_monitor_falls_back_to_primary_and_stays_visible() {
        let saved = vec![mon("a", 0, 0, 1920, 1080, 96, true), mon("b", -2560, 0, 2560, 1440, 96, false)];
        let now = vec![mon("a", 0, 0, 1920, 1080, 96, true)];
        let map = map_monitors(&saved, &now);
        assert_eq!(map, vec![0, 0]);
        let r = place(Rect::new(-2560, 0, -1280, 1392), &saved[1], &now[0]);
        assert_eq!(r, Rect::new(0, 0, 960, 1032));
    }

    #[test]
    fn docked_laptop_moves_to_the_spare_monitor() {
        let saved = vec![mon("lap", 0, 0, 1920, 1200, 120, true), mon("old", 1920, 0, 2560, 1440, 96, false)];
        let now = vec![mon("lap", 0, 0, 1920, 1200, 120, true), mon("new", 1920, 0, 3840, 2160, 144, false)];
        assert_eq!(map_monitors(&saved, &now), vec![0, 1]);
    }

    #[test]
    fn snapped_borders_are_kept() {
        let m = mon("a", 0, 0, 1920, 1080, 96, true);
        let snapped = Rect::new(-7, 0, 967, 1039);
        assert_eq!(place(snapped, &m, &m), snapped);
    }

    #[test]
    fn far_offscreen_is_pulled_back() {
        let m = mon("a", 0, 0, 1920, 1080, 96, true);
        for r in [Rect::new(9000, 9000, 9800, 9600), Rect::new(-32000, -32000, -31000, -31500), Rect::new(0, 0, 99999, 99999)] {
            let p = keep_reachable(r, &m);
            assert!(p.overlap(&m.work) > 0, "{p:?}");
            assert!(p.top >= m.work.top - 16 && p.top < m.work.bottom);
        }
    }

    #[test]
    fn no_monitors_does_not_panic() {
        assert_eq!(map_monitors(&[mon("a", 0, 0, 10, 10, 96, true)], &[]), vec![0]);
        assert!(map_monitors(&[], &[]).is_empty());
    }
}
