//! The four materials Orbit can be made of. Pages ask for a card, a button or a field, and this
//! file decides what that means in the current style.
use crate::gfx::*;
use orbit_core::config::*;

#[derive(Clone, Copy)]
pub struct Theme {
    pub style: Style,
    pub light: bool,
    /// For text, icons and thin marks: always legible on the background.
    pub accent: Col,
    /// The accent exactly as chosen, for filled areas.
    pub fill: Col,
    pub on_fill: Col,
    pub text: Col,
    pub muted: Col,
    pub faint: Col,
    pub panel: Col,
    pub raised: Col,
    pub line: Col,
    pub danger: Col,
    /// Monitors and windows in the layout maps.
    pub screen: Col,
    pub tile: Col,
    /// Floating notices, always opaque.
    pub notice: Col,
    pub corner: f32,
}

fn solid(c: [f32; 3]) -> Col {
    [c[0], c[1], c[2], 1.0]
}

fn hex(s: &str) -> Col {
    solid(parse_color(s).unwrap_or_default())
}

const WHITE: Col = [1.0; 4];
const BLACK: Col = [0.0, 0.0, 0.0, 1.0];

impl Theme {
    pub fn new(s: &Settings, light: bool, see_through: bool) -> Theme {
        let chosen = parse_color(&s.accent).unwrap_or([0.94, 0.71, 0.35]);
        let base = match (s.style, light) {
            (Style::Classic, false) => "#14161F",
            (Style::Classic, true) => "#F4F5F9",
            (Style::Glass, false) => "#141627",
            (Style::Glass, true) => "#EFF0FC",
            (Style::Soft, false) => "#262A35",
            (Style::Soft, true) => "#E8EAF0",
            (Style::Liquid, false) => "#10131F",
            (Style::Liquid, true) => "#F1F1FC",
        };
        // Soft shapes are made of shadows on one solid colour, so that style is never see-through.
        let a = if see_through && s.style != Style::Soft { s.opacity.clamp(MIN_OPACITY, 1.0) } else { 1.0 };
        let ink = |v: f32| if light { [0.10, 0.12, 0.24, v] } else { [0.78, 0.83, 1.0, v] };
        Theme {
            style: s.style,
            light,
            accent: solid(legible_accent(chosen, light)),
            fill: solid(chosen),
            on_fill: if luminance(chosen) > 0.24 { hex("#12131A") } else { WHITE },
            text: if light { hex("#191C28") } else { hex("#EDF0F6") },
            muted: if light { hex("#444A5F") } else { hex("#AEB5C6") },
            faint: if light { hex("#5A6076") } else { hex("#8A91A5") },
            panel: alpha(hex(base), a),
            raised: ink(if light { 0.055 } else { 0.065 }),
            line: ink(if light { 0.13 } else { 0.11 }),
            danger: if light { hex("#B3262B") } else { hex("#F5857F") },
            screen: if light { [0.80, 0.82, 0.90, 0.75] } else { [0.035, 0.04, 0.06, 0.75] },
            tile: if light { [0.985, 0.985, 1.0, 0.98] } else { [0.165, 0.18, 0.24, 0.97] },
            notice: if light { hex("#FFFFFF") } else { hex("#2B2F3E") },
            corner: s.corners.clamp(0.0, 2.0) * if s.style == Style::Liquid { 1.7 } else { 1.0 },
        }
    }

    pub fn radius(&self, v: f32, r: R) -> f32 {
        (v * self.corner).min(r.w / 2.0).min(r.h / 2.0)
    }

    /// Everything that changes how the background is drawn.
    pub fn background_key(&self) -> String {
        format!("{:?}{}{:?}{:?}", self.style, self.light, self.panel, self.fill)
    }
}

/// The colours light picks up along the edge of thick glass.
fn iridescent(light: bool, a: f32) -> [(f32, Col); 6] {
    let c = |s: &str, k: f32| alpha(hex(s), a * k);
    if light {
        [(0.0, c("#8FA8FF", 1.0)), (0.2, c("#FFFFFF", 1.0)), (0.42, c("#C9A2F2", 0.9)), (0.6, c("#FFFFFF", 1.0)), (0.8, c("#FFB08A", 0.9)), (1.0, c("#7DB8FF", 1.0))]
    } else {
        [(0.0, c("#7C97FF", 0.9)), (0.2, c("#E9F0FF", 0.95)), (0.42, c("#B98AF0", 0.6)), (0.6, c("#F2D9FF", 0.7)), (0.8, c("#FF9E86", 0.65)), (1.0, c("#8CC4FF", 0.95))]
    }
}

/// Fills a whole window, or a preview of one.
pub fn background(p: &Painter, r: R, corner: f32, t: &Theme) {
    let a = t.panel[3];
    p.fill(r, corner, t.panel);
    if matches!(t.style, Style::Classic | Style::Soft) {
        return;
    }
    let k = if t.style == Style::Liquid { 1.0 } else { 0.8 } * a;
    let tint = |s: &str, mixin: f32, v: f32| alpha(mix(hex(s), t.fill, mixin), v * k);
    let reach = r.w.max(r.h);
    let blobs: [(f32, f32, f32, Col); 3] = if t.light {
        [(0.06, 0.42, 0.60, tint("#A6A0F8", 0.18, 0.62)), (0.46, 0.02, 0.52, tint("#9AD6FF", 0.0, 0.62)), (0.98, 0.86, 0.62, tint("#FFAEC4", 0.12, 0.62))]
    } else {
        [(0.04, 0.46, 0.62, tint("#5750C8", 0.18, 0.50)), (0.48, 0.0, 0.52, tint("#1E6FA8", 0.0, 0.50)), (0.98, 0.90, 0.60, tint("#9A3A62", 0.15, 0.48))]
    };
    for (x, y, size, c) in blobs {
        p.glow(r, corner, (r.x + r.w * x, r.y + r.h * y), reach * size, c);
    }
    // A broad band of light falling across the pane.
    let sheen = if t.light { 0.34 } else { 0.055 };
    let band = [(0.30, alpha(WHITE, 0.0)), (0.46, alpha(WHITE, sheen * a)), (0.52, alpha(WHITE, sheen * 0.35 * a)), (0.62, alpha(WHITE, 0.0))];
    p.gradient(r, corner, (r.right(), r.y), (r.x + r.w * 0.25, r.bottom()), &band);
}

/// The edge of the palette or of a preview.
pub fn window_edge(p: &Painter, r: R, radius: f32, t: &Theme) {
    let (a, b) = ((r.x, r.y), (r.right(), r.bottom()));
    match t.style {
        Style::Classic => p.stroke(r, radius, 1.0, t.line),
        Style::Soft => p.stroke(r, radius, 1.0, alpha(if t.light { WHITE } else { t.line }, 0.9)),
        Style::Glass => {
            let v = if t.light { 0.95 } else { 0.42 };
            p.stroke_gradient(r, radius, 1.5, a, b, &[(0.0, alpha(WHITE, v)), (0.5, alpha(WHITE, v * 0.35)), (1.0, alpha(WHITE, v * 0.7))]);
        }
        Style::Liquid => {
            p.stroke_gradient(r, radius, 3.0, a, b, &iridescent(t.light, 0.95));
            p.stroke(r.inset(3.5), (radius - 3.0).max(0.0), 1.0, alpha(WHITE, if t.light { 0.7 } else { 0.16 }));
        }
    }
}

fn shadow(p: &Painter, r: R, radius: f32, shift: f32, blur: f32, c: Col) {
    // Stacked outlines stand in for a blur, which software drawing cannot afford on every frame.
    let steps = 6;
    for i in 0..steps {
        let grow = blur * (1.0 - i as f32 / steps as f32);
        let s = R::new(r.x + shift - grow, r.y + shift - grow, r.w + 2.0 * grow, r.h + 2.0 * grow);
        p.fill(s, radius + grow, alpha(c, 1.0 / steps as f32));
    }
}

/// A raised shape made only of light from the upper left. `h` is its height.
fn soft_raised(p: &Painter, r: R, radius: f32, h: f32, t: &Theme) {
    let (hi, lo) = if t.light { (alpha(WHITE, 0.95), [0.45, 0.49, 0.62, 0.42]) } else { ([0.36, 0.40, 0.50, 0.32], alpha(BLACK, 0.45)) };
    shadow(p, r, radius, -h * 0.7, h, hi);
    shadow(p, r, radius, h * 0.7, h, lo);
    let (a, b) = if t.light { (hex("#F4F5F9"), hex("#E3E5EC")) } else { (hex("#2C303C"), hex("#232731")) };
    p.gradient(r, radius, (r.x, r.y), (r.x + r.w.min(r.h * 3.0), r.bottom()), &[(0.0, a), (1.0, b)]);
}

/// The same light on a shape pressed into the surface.
fn soft_pressed(p: &Painter, r: R, radius: f32, t: &Theme) {
    p.fill(r, radius, if t.light { hex("#E1E4EB") } else { hex("#20232D") });
    let (lo, hi) = if t.light { ([0.45, 0.49, 0.62, 0.30], alpha(WHITE, 0.9)) } else { (alpha(BLACK, 0.34), [0.42, 0.46, 0.56, 0.20]) };
    for i in 0..4 {
        let k = 1.0 - i as f32 / 4.0;
        let (a, b) = ((r.x, r.y), (r.x + r.w.min(r.h * 2.0), r.bottom()));
        p.stroke_gradient(r.inset(i as f32), (radius - i as f32).max(0.0), 1.2, a, b, &[(0.0, alpha(lo, k)), (0.5, alpha(lo, 0.0)), (0.55, alpha(hi, 0.0)), (1.0, alpha(hi, k))]);
    }
}

fn glass(p: &Painter, r: R, radius: f32, strength: f32, t: &Theme) {
    let (top, bottom) = if t.light { (0.62, 0.30) } else { (0.13, 0.05) };
    let (a, b) = ((r.x, r.y), (r.x + r.w * 0.35, r.bottom()));
    p.gradient(r, radius, a, b, &[(0.0, alpha(WHITE, (top * strength).min(0.92))), (1.0, alpha(WHITE, (bottom * strength).min(0.8)))]);
    let e = if t.light { 0.95 } else { 0.34 };
    p.stroke_gradient(r, radius, 1.0, a, (r.right(), r.bottom()), &[(0.0, alpha(WHITE, e)), (0.6, alpha(WHITE, e * 0.25)), (1.0, alpha(WHITE, e * 0.6))]);
}

fn liquid(p: &Painter, r: R, radius: f32, strength: f32, t: &Theme) {
    glass(p, r, radius, strength * 0.8, t);
    if t.light {
        // The white parts of the rim need something to stand out against.
        p.stroke(r, radius, 1.4, [0.42, 0.45, 0.78, 0.26]);
    }
    p.stroke_gradient(r, radius, 1.6, (r.x, r.y), (r.right(), r.bottom()), &iridescent(t.light, if t.light { 0.75 } else { 0.55 }));
    // A bright lip just inside the upper edge, where thick glass gathers light.
    if r.h > 16.0 && r.w > radius * 2.0 {
        let lip = R::new(r.x + radius * 0.7, r.y + 2.2, r.w - radius * 1.4, 1.2);
        let v = if t.light { 0.95 } else { 0.40 };
        p.gradient(lip, 0.6, (lip.x, 0.0), (lip.right(), 0.0), &[(0.0, alpha(WHITE, 0.0)), (0.25, alpha(WHITE, v)), (0.7, alpha(WHITE, v * 0.4)), (1.0, alpha(WHITE, 0.0))]);
    }
}

pub fn card(p: &Painter, r: R, radius: f32, t: &Theme) {
    let k = t.radius(radius, r);
    match t.style {
        Style::Classic => p.fill(r, k, alpha(t.raised, 0.8)),
        Style::Glass => {
            if t.light {
                shadow(p, r, k, 2.0, 6.0, [0.35, 0.33, 0.62, 0.10]);
            }
            glass(p, r, k, 1.0, t)
        }
        Style::Soft => soft_raised(p, r, k, 5.0, t),
        Style::Liquid => liquid(p, r, k, 1.0, t),
    }
}

/// `glow` is 0 at rest, 1 under the pointer and more while pressed.
pub fn control(p: &Painter, r: R, radius: f32, primary: bool, glow: f32, t: &Theme) {
    let k = t.radius(radius, r);
    let down = glow > 1.05;
    if primary {
        let c = mix(t.fill, WHITE, 0.12 * glow.min(1.6));
        match t.style {
            Style::Classic => p.fill(r, k, c),
            Style::Soft => {
                if !down {
                    let (hi, lo) = if t.light { (alpha(WHITE, 0.9), alpha(mix(t.fill, BLACK, 0.35), 0.45)) } else { ([0.36, 0.40, 0.50, 0.25], alpha(BLACK, 0.5)) };
                    shadow(p, r, k, -2.5, 3.5, hi);
                    shadow(p, r, k, 2.5, 4.0, lo);
                }
                let (a, b) = (mix(c, WHITE, 0.16), mix(c, BLACK, 0.06));
                p.gradient(r, k, (r.x, r.y), (r.x + r.h, r.bottom()), &[(0.0, if down { b } else { a }), (1.0, if down { a } else { b })]);
            }
            Style::Glass | Style::Liquid => {
                p.gradient(r, k, (r.x, r.y), (r.x, r.bottom()), &[(0.0, mix(c, WHITE, 0.22)), (1.0, c)]);
                p.stroke(r, k, 1.0, alpha(WHITE, 0.45));
                if t.style == Style::Liquid {
                    p.stroke_gradient(r, k, 1.6, (r.x, r.y), (r.right(), r.bottom()), &iridescent(t.light, if t.light { 0.3 } else { 0.6 }));
                }
            }
        }
        return;
    }
    match t.style {
        Style::Classic => p.fill(r, k, alpha(t.raised, 1.35 + glow * 0.9)),
        Style::Glass => glass(p, r, k, 1.25 + glow * 0.5, t),
        Style::Soft if down => soft_pressed(p, r, k, t),
        Style::Soft => soft_raised(p, r, k, 3.0, t),
        Style::Liquid => liquid(p, r, k, 1.3 + glow * 0.5, t),
    }
}

/// The highlighted row in a list.
pub fn chosen(p: &Painter, r: R, radius: f32, t: &Theme) {
    let k = t.radius(radius, r);
    match t.style {
        Style::Classic => p.fill(r, k, alpha(t.raised, 1.5)),
        Style::Glass => glass(p, r, k, 1.5, t),
        Style::Soft => soft_pressed(p, r, k, t),
        Style::Liquid => liquid(p, r, k, 1.5, t),
    }
}

/// Somewhere to type, or a groove.
pub fn well(p: &Painter, r: R, radius: f32, t: &Theme) {
    let k = t.radius(radius, r);
    match t.style {
        Style::Soft => soft_pressed(p, r, k, t),
        Style::Classic => p.fill(r, k, alpha(t.raised, 1.1)),
        _ => p.fill(r, k, if t.light { alpha(WHITE, 0.55) } else { alpha(BLACK, 0.22) }),
    }
}

/// The navigation strip of the settings window.
pub fn sidebar(p: &Painter, r: R, t: &Theme) {
    let c = match (t.style, t.light) {
        (Style::Soft, _) => return p.fill(R::new(r.right() - 1.0, r.y, 1.0, r.h), 0.0, t.line),
        (Style::Classic, false) => alpha(BLACK, 0.16),
        (Style::Classic, true) => [0.16, 0.19, 0.36, 0.05],
        (_, false) => alpha(WHITE, 0.035),
        (_, true) => alpha(WHITE, 0.38),
    };
    p.fill(r, 0.0, c);
}
