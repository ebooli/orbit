//! The miniature of a saved layout: real monitors, real window positions, real icons.
use crate::gfx::*;
use crate::icons::Icons;
use crate::ui::Theme;
use orbit_core::model::*;

/// Where to find the icon for a saved app.
pub fn icon_key(app: &AppRef) -> String {
    match &app.aumid {
        Some(a) if a.contains('!') || a.contains("_crx_") => format!(r"shell:AppsFolder\{a}"),
        _ => app.exe.clone(),
    }
}

pub fn app_icon(p: &Painter, icons: &Icons, app: &AppRef, r: R, t: &Theme) {
    let key = icon_key(app);
    match (!key.is_empty()).then(|| icons.get(&key)).flatten() {
        Some(px) => p.image(&key, &px, r, 1.0),
        None => p.icon(Icon::AppWindow, r.x + r.w * 0.1, r.y + r.h * 0.1, r.w * 0.8, t.muted),
    }
}

pub struct Tiles {
    pub screens: Vec<R>,
    /// Front-most first: index into `Workspace::windows`, and where it goes.
    pub windows: Vec<(usize, R)>,
}

/// Fits the monitors and their windows into `area`.
pub fn tiles(area: R, monitors: &[Monitor], windows: &[SavedWindow]) -> Tiles {
    let mut out = Tiles { screens: vec![], windows: vec![] };
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in monitors {
        (l, t, r, b) = (l.min(m.bounds.left), t.min(m.bounds.top), r.max(m.bounds.right), b.max(m.bounds.bottom));
    }
    if monitors.is_empty() || r <= l || b <= t {
        return out;
    }
    let k = (area.w / (r - l) as f32).min(area.h / (b - t) as f32);
    let ox = area.x + (area.w - (r - l) as f32 * k) / 2.0;
    let oy = area.y + (area.h - (b - t) as f32 * k) / 2.0;
    let map = |q: &Rect| R::new(ox + (q.left - l) as f32 * k, oy + (q.top - t) as f32 * k, q.width() as f32 * k, q.height() as f32 * k);
    out.screens = monitors.iter().map(|m| map(&m.bounds).inset(1.5)).collect();
    for (n, w) in windows.iter().enumerate() {
        let Some(s) = out.screens.get(w.monitor).filter(|_| w.state != ShowState::Minimized) else { continue };
        let full = if w.state == ShowState::Maximized { *s } else { map(&w.rect) };
        // Keep the tile inside its monitor even when the real window hangs over the edge.
        let x = full.x.clamp(s.x, s.right() - 4.0);
        let y = full.y.clamp(s.y, s.bottom() - 4.0);
        let tile = R::new(x, y, full.right().min(s.right()) - x, full.bottom().min(s.bottom()) - y).inset(1.5);
        if tile.w >= 2.0 && tile.h >= 2.0 {
            out.windows.push((n, tile));
        }
    }
    out
}

pub fn draw_screens(p: &Painter, screens: &[R], t: &Theme) {
    for s in screens {
        p.fill(*s, 4.0, t.screen);
        p.stroke(*s, 4.0, 1.0, alpha(t.line, 1.5));
    }
}

pub fn draw_tile(p: &Painter, icons: &Icons, app: &AppRef, tile: R, front: bool, open: f32, t: &Theme) {
    p.fill(tile, 3.0, alpha(t.tile, open));
    p.stroke(tile, 3.0, if front { 1.4 } else { 1.0 }, alpha(if front { t.accent } else { mix(t.accent, t.faint, 0.75) }, open));
    let i = (tile.w.min(tile.h) * 0.5).clamp(8.0, 32.0).min(tile.w - 2.0).min(tile.h - 2.0);
    if i >= 6.0 && open > 0.3 {
        app_icon(p, icons, app, R::new(tile.x + (tile.w - i) / 2.0, tile.y + (tile.h - i) / 2.0, i, i), t);
    }
}

/// Minimised windows wait along the bottom edge, like a taskbar.
pub fn draw_minimized(p: &Painter, icons: &Icons, screens: &[R], windows: &[SavedWindow], t: &Theme) {
    for (m, s) in screens.iter().enumerate() {
        let small: Vec<_> = windows.iter().filter(|w| w.monitor == m && w.state == ShowState::Minimized).take(8).collect();
        let size = (s.h * 0.13).clamp(7.0, 16.0);
        let mut x = s.x + (s.w - small.len() as f32 * (size + 3.0)) / 2.0;
        for w in small {
            app_icon(p, icons, &w.app, R::new(x, s.bottom() - size - 3.0, size, size), t);
            x += size + 3.0;
        }
    }
}

/// `open` runs from 0 to 1 and slides the windows from the centre of their monitor into place.
pub fn draw(p: &Painter, area: R, ws: &Workspace, icons: &Icons, t: &Theme, open: f32) {
    let all = tiles(area, &ws.monitors, &ws.windows);
    draw_screens(p, &all.screens, t);
    for &(n, tile) in all.windows.iter().rev() {
        let w = &ws.windows[n];
        let s = all.screens[w.monitor];
        let z = 0.55 + 0.45 * open;
        let (cx, cy) = (s.x + s.w / 2.0, s.y + s.h / 2.0);
        let tile = R::new(cx + (tile.x - cx) * z, cy + (tile.y - cy) * z, tile.w * z, tile.h * z);
        draw_tile(p, icons, &w.app, tile, n == 0, open, t);
    }
    draw_minimized(p, icons, &all.screens, &ws.windows, t);
}

pub fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

pub fn summary(ws: &Workspace) -> String {
    let mut used: Vec<usize> = ws.windows.iter().map(|w| w.monitor).collect();
    used.sort_unstable();
    used.dedup();
    let w = plural(ws.windows.len(), "window");
    let extra = plural(ws.project.open.len(), "file or site").replace("file or sites", "files or sites");
    let w = match (ws.windows.len(), ws.project.open.len()) {
        (_, 0) => w,
        (0, _) => extra,
        _ => format!("{w}, {extra}"),
    };
    if used.len() > 1 { format!("{w} across {} monitors", used.len()) } else { w }
}
