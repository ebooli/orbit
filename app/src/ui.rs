//! A tiny immediate-mode toolkit: every control is a function that draws itself and reports
//! what happened to it this frame. Mouse and keyboard reach every control the same way.
use crate::gfx::*;
use crate::look;
use orbit_core::config::Style;
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub use crate::look::Theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Key {
    pub fn is(&self, vk: VIRTUAL_KEY) -> bool {
        self.vk == vk.0 as u32 && !self.ctrl && !self.alt
    }
    pub fn ctrl(&self, c: char) -> bool {
        self.vk == c as u32 && self.ctrl && !self.alt
    }
}

/// What happened since the last frame.
#[derive(Default)]
pub struct Input {
    pub mouse: Option<(f32, f32)>,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub wheel: f32,
    pub keys: Vec<Key>,
    pub chars: Vec<char>,
}

pub type Id = u64;

pub fn id(s: &str) -> Id {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

#[derive(Default, Clone, Copy)]
struct Caret {
    at: usize,
    anchor: usize,
    scroll: f32,
}

pub struct UiState {
    active: Option<Id>,
    pub focus: Option<Id>,
    /// True once Tab has been used, so mouse users never see focus rings.
    pub show_focus: bool,
    order: Vec<Id>,
    anims: HashMap<Id, f32>,
    carets: HashMap<Id, Caret>,
    last: Instant,
    dt: f32,
    pub animating: bool,
    pub animate: bool,
    focus_rect: Option<R>,
    pub hand: bool,
    pub ibeam: bool,
    /// Where the text cursor is, for input method windows.
    pub caret_pos: Option<(f32, f32)>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            active: None,
            focus: None,
            show_focus: false,
            order: vec![],
            anims: Default::default(),
            carets: Default::default(),
            last: Instant::now(),
            dt: 0.0,
            animating: false,
            animate: true,
            focus_rect: None,
            hand: false,
            ibeam: false,
            caret_pos: None,
        }
    }
}

impl UiState {
    pub fn begin(&mut self, animate: bool, speed: f32) {
        let now = Instant::now();
        // After a pause the first step is one frame long, not the length of the pause.
        let gap = (now - self.last).as_secs_f32();
        self.dt = if self.animating { gap.min(0.05) } else { 0.016 };
        self.dt *= speed;
        self.last = now;
        self.animating = false;
        self.animate = animate;
        self.order.clear();
        self.focus_rect = None;
        self.hand = false;
        self.ibeam = false;
        self.caret_pos = None;
    }

    pub fn end(&mut self, inp: &mut Input) {
        for k in &inp.keys {
            if k.vk == VK_TAB.0 as u32 && !k.ctrl && !k.alt && !self.order.is_empty() {
                let n = self.order.len();
                let at = self.focus.and_then(|f| self.order.iter().position(|&o| o == f));
                self.focus = Some(self.order[match (at, k.shift) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), false) => (i + 1) % n,
                    (Some(i), true) => (i + n - 1) % n,
                }]);
                self.show_focus = true;
                self.animating = true;
            }
        }
        if inp.released {
            self.active = None;
        }
        inp.pressed = false;
        inp.released = false;
        inp.wheel = 0.0;
        inp.keys.clear();
        inp.chars.clear();
    }

    pub fn anim(&mut self, id: Id, target: f32, speed: f32) -> f32 {
        let v = self.anims.entry(id).or_insert(target);
        if !self.animate || (*v - target).abs() < 0.002 {
            *v = target;
        } else {
            *v += (target - *v) * (1.0 - (-speed * self.dt).exp());
            self.animating = true;
        }
        *v
    }

    pub fn set_anim(&mut self, id: Id, v: f32) {
        self.anims.insert(id, v);
    }

    pub fn put_caret_at_end(&mut self, id: Id, text: &str) {
        let n = text.chars().count();
        self.carets.insert(id, Caret { at: n, anchor: n, scroll: 0.0 });
    }

    pub fn select_all(&mut self, id: Id, text: &str) {
        self.carets.insert(id, Caret { at: text.chars().count(), anchor: 0, scroll: 0.0 });
    }
}

pub struct Resp {
    pub hover: bool,
    pub clicked: bool,
}

#[derive(Default)]
pub struct Edit {
    pub changed: bool,
    pub submitted: bool,
    pub cancelled: bool,
    pub focused: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Plain,
    Quiet,
}

pub struct Ui<'a> {
    pub p: &'a Painter<'a>,
    pub i: &'a mut Input,
    pub s: &'a mut UiState,
    pub t: Theme,
    /// Controls outside this area cannot be clicked (they are scrolled out of view).
    pub view: Option<R>,
}

impl Ui<'_> {
    pub fn hovering(&self, r: R) -> bool {
        self.i.mouse.is_some_and(|m| r.has(m) && self.view.is_none_or(|v| v.has(m)))
    }

    /// Makes an area clickable and reachable with Tab.
    pub fn hit(&mut self, id: Id, r: R) -> Resp {
        self.s.order.push(id);
        let hover = self.hovering(r) && self.s.active.is_none_or(|a| a == id);
        let mut clicked = false;
        if hover {
            self.s.hand = true;
            if self.i.pressed {
                self.s.active = Some(id);
                self.s.focus = Some(id);
                self.s.show_focus = false;
            }
            clicked = self.i.released && self.s.active == Some(id);
        }
        if self.s.focus == Some(id) {
            self.s.focus_rect = Some(r);
            let n = self.i.keys.len();
            self.i.keys.retain(|k| !(k.is(VK_RETURN) || k.is(VK_SPACE)));
            clicked |= self.i.keys.len() < n;
        }
        Resp { hover, clicked }
    }

    /// True from pressing a control until the button is let go, wherever the pointer goes.
    pub fn held(&self, id: Id) -> bool {
        self.s.active == Some(id)
    }

    pub fn focus_ring(&mut self, id: Id, r: R, radius: f32) {
        if self.s.show_focus && self.s.focus == Some(id) {
            self.p.stroke(r.inset(-3.0), radius + 3.0, 2.0, self.t.accent);
        }
    }

    pub fn button_width(&self, label: &str, icon: bool) -> f32 {
        self.p.g.measure(label, 13.0, Weight::Medium).ceil() + if icon { 50.0 } else { 28.0 }
    }

    pub fn button(&mut self, name: &str, r: R, label: &str, icon: Option<Icon>, look: Look) -> bool {
        let i = id(name);
        let resp = self.hit(i, r);
        let held = resp.hover && self.i.down;
        let glow = self.s.anim(i, if held { 1.6 } else if resp.hover { 1.0 } else { 0.0 }, 22.0);
        let t = self.t;
        let fg = match look {
            Look::Primary => t.on_fill,
            Look::Plain => t.text,
            Look::Quiet => mix(t.muted, t.text, glow.min(1.0)),
        };
        let corner = t.radius(7.0, r);
        match look {
            Look::Quiet => self.p.fill(r, corner, alpha(t.raised, glow)),
            _ => look::control(self.p, r, 7.0, look == Look::Primary, glow, &t),
        }
        self.focus_ring(i, r, corner);
        let icon_size = 16.0;
        if label.is_empty() {
            if let Some(ic) = icon {
                self.p.icon(ic, r.x + (r.w - icon_size) / 2.0, r.y + (r.h - icon_size) / 2.0, icon_size, fg);
            }
        } else {
            let mut tr = r;
            if let Some(ic) = icon {
                self.p.icon(ic, r.x + 13.0, r.y + (r.h - icon_size) / 2.0, icon_size, fg);
                tr = R::new(r.x + 36.0, r.y, r.w - 48.0, r.h);
            }
            let al = if icon.is_some() { Align::Left } else { Align::Center };
            self.p.text(label, tr, 13.0, Weight::Medium, al, fg);
        }
        resp.clicked
    }

    /// A labelled switch that fills the row. Returns true when flipped.
    pub fn toggle(&mut self, name: &str, r: R, label: &str, hint: &str, on: &mut bool) -> bool {
        let i = id(name);
        let resp = self.hit(i, r);
        if resp.clicked {
            *on = !*on;
        }
        let k = self.s.anim(i, *on as u8 as f32, 20.0);
        let t = self.t;
        self.p.text(label, R::new(r.x, r.y + 6.0, r.w - 60.0, 20.0), 14.0, Weight::Regular, Align::Left, t.text);
        self.p.text(hint, R::new(r.x, r.y + 26.0, r.w - 60.0, 18.0), 12.0, Weight::Regular, Align::Left, t.muted);
        let sw = R::new(r.right() - 40.0, r.y + (r.h - 22.0) / 2.0, 40.0, 22.0);
        self.switch(sw, k);
        self.focus_ring(i, sw, 11.0);
        resp.clicked
    }

    fn switch(&self, sw: R, k: f32) {
        let t = self.t;
        let off = if t.light { [0.64, 0.67, 0.75, 1.0] } else { [0.30, 0.325, 0.40, 1.0] };
        if t.style == Style::Soft {
            look::well(self.p, sw, 11.0, &Theme { corner: 1.0, ..t });
            self.p.fill(sw.inset(2.0), 9.0, alpha(t.fill, k));
        } else {
            self.p.fill(sw, 11.0, mix(off, t.fill, k));
        }
        let knob = R::new(sw.x + 3.0 + 18.0 * k, sw.y + 3.0, 16.0, 16.0);
        let c = if t.style == Style::Soft && !t.light { [0.62, 0.66, 0.75, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
        self.p.fill(knob, 8.0, mix(c, t.on_fill, k));
    }

    /// A track to drag along. The arrow keys move it one step. Returns true when it changed.
    pub fn slider(&mut self, name: &str, r: R, v: &mut f32, min: f32, max: f32, step: f32) -> bool {
        let i = id(name);
        self.hit(i, r);
        let old = *v;
        if self.held(i) {
            if let Some((x, _)) = self.i.mouse {
                *v = min + (max - min) * ((x - r.x - 9.0) / (r.w - 18.0)).clamp(0.0, 1.0);
            }
        }
        if self.s.focus == Some(i) {
            self.i.keys.retain(|k| {
                match VIRTUAL_KEY(k.vk as u16) {
                    VK_LEFT => *v -= step,
                    VK_RIGHT => *v += step,
                    _ => return true,
                }
                false
            });
        }
        *v = ((*v / step).round() * step).clamp(min, max);
        let t = self.t;
        let groove = R::new(r.x, r.y + r.h / 2.0 - 3.0, r.w, 6.0);
        look::well(self.p, groove, 3.0, &Theme { corner: 1.0, ..t });
        let x = r.x + 9.0 + (r.w - 18.0) * (*v - min) / (max - min);
        self.p.fill(R::new(groove.x, groove.y, x - groove.x, 6.0), 3.0, t.fill);
        let knob = R::new(x - 9.0, r.y + r.h / 2.0 - 9.0, 18.0, 18.0);
        self.p.fill(knob.inset(-1.0), 10.0, alpha([0.0, 0.0, 0.0, 1.0], 0.18));
        self.p.fill(knob, 9.0, [1.0; 4]);
        self.p.fill(knob.inset(5.0), 4.0, t.fill);
        self.focus_ring(i, knob, 9.0);
        *v != old
    }

    /// A row of choices of which one is on. Returns the one just clicked.
    pub fn segments(&mut self, name: &str, x: f32, y: f32, labels: &[&str], on: usize) -> Option<usize> {
        let t = self.t;
        let widths: Vec<f32> = labels.iter().map(|l| self.p.g.measure(l, 13.0, Weight::Medium).ceil() + 26.0).collect();
        let r = R::new(x, y, widths.iter().sum::<f32>() + 6.0, 36.0);
        look::well(self.p, r, 9.0, &t);
        let to: f32 = widths[..on.min(labels.len())].iter().sum();
        let at = self.s.anim(id(name), to, 26.0);
        let pill = R::new(x + 3.0 + at, y + 3.0, widths[on.min(labels.len() - 1)], 30.0);
        look::control(self.p, pill, 7.0, false, 0.6, &t);
        let (mut cx, mut hit) = (x + 3.0, None);
        for (n, (l, w)) in labels.iter().zip(&widths).enumerate() {
            let seg = R::new(cx, y + 3.0, *w, 30.0);
            let me = id(&format!("{name}{n}"));
            let resp = self.hit(me, seg);
            if resp.clicked {
                hit = Some(n);
            }
            self.p.text(l, seg, 13.0, Weight::Medium, Align::Center, if n == on || resp.hover { t.text } else { t.muted });
            self.focus_ring(me, seg, t.radius(7.0, seg));
            cx += w;
        }
        hit
    }

    pub fn text_field(&mut self, name: &str, r: R, value: &mut String, placeholder: &str, size: f32, framed: bool) -> Edit {
        let me = id(name);
        self.s.order.push(me);
        let mut out = Edit::default();
        let pad = if framed { 11.0 } else { 0.0 };
        let inner = R::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h);
        let mut chars: Vec<char> = value.chars().collect();
        let mut c = self.s.carets.get(&me).copied().unwrap_or_default();
        c.at = c.at.min(chars.len());
        c.anchor = c.anchor.min(chars.len());
        let g = self.p.g;
        let width = |chars: &[char]| g.measure(&chars.iter().collect::<String>(), size, Weight::Regular);

        if self.hovering(r) {
            self.s.ibeam = true;
        }
        if self.i.pressed && self.hovering(r) {
            self.s.active = Some(me);
            self.s.focus = Some(me);
            self.s.show_focus = false;
        }
        let focused = self.s.focus == Some(me);
        out.focused = focused;
        if self.s.active == Some(me) && self.i.down {
            if let Some((mx, _)) = self.i.mouse {
                let x = mx - inner.x + c.scroll;
                // Widths grow with length, so the nearest gap can be found by bisection.
                let (mut lo, mut hi) = (0, chars.len());
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if (width(&chars[..mid]) + width(&chars[..mid + 1])) / 2.0 < x {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                c.at = lo;
                if self.i.pressed {
                    c.anchor = lo;
                }
            }
        }
        if focused {
            let word = |chars: &[char], mut i: usize, dir: i32| {
                let at = |i: usize| chars.get(if dir < 0 { i.wrapping_sub(1) } else { i }).copied();
                let step = |i: usize| if dir < 0 { i - 1 } else { i + 1 };
                while at(i).is_some_and(|c| !c.is_alphanumeric()) {
                    i = step(i);
                }
                while at(i).is_some_and(|c| c.is_alphanumeric()) {
                    i = step(i);
                }
                i
            };
            let cut = |chars: &mut Vec<char>, c: &mut Caret| {
                let (a, b) = (c.at.min(c.anchor), c.at.max(c.anchor));
                chars.drain(a..b);
                (c.at, c.anchor) = (a, a);
                a != b
            };
            for k in std::mem::take(&mut self.i.keys) {
                let mut go = None;
                let vk = VIRTUAL_KEY(k.vk as u16);
                match vk {
                    _ if k.alt => self.i.keys.push(k),
                    VK_LEFT if !k.shift && !k.ctrl && c.at != c.anchor => go = Some(c.at.min(c.anchor)),
                    VK_RIGHT if !k.shift && !k.ctrl && c.at != c.anchor => go = Some(c.at.max(c.anchor)),
                    VK_LEFT => go = Some(if k.ctrl { word(&chars, c.at, -1) } else { c.at.saturating_sub(1) }),
                    VK_RIGHT => go = Some(if k.ctrl { word(&chars, c.at, 1) } else { (c.at + 1).min(chars.len()) }),
                    VK_HOME if !k.ctrl => go = Some(0),
                    VK_END if !k.ctrl => go = Some(chars.len()),
                    VK_BACK | VK_DELETE => {
                        if c.at == c.anchor {
                            c.anchor = match (vk == VK_BACK, k.ctrl) {
                                (true, true) => word(&chars, c.at, -1),
                                (true, false) => c.at.saturating_sub(1),
                                (false, true) => word(&chars, c.at, 1),
                                (false, false) => (c.at + 1).min(chars.len()),
                            };
                        }
                        out.changed |= cut(&mut chars, &mut c);
                    }
                    VK_RETURN if !k.ctrl => out.submitted = true,
                    VK_ESCAPE => {
                        out.cancelled = true;
                        self.i.keys.push(k);
                    }
                    _ if k.ctrl('A') => (c.anchor, c.at) = (0, chars.len()),
                    _ if (k.ctrl('C') || k.ctrl('X')) && c.at != c.anchor => {
                        let (a, b) = (c.at.min(c.anchor), c.at.max(c.anchor));
                        crate::clipboard::set(&chars[a..b].iter().collect::<String>());
                        if k.ctrl('X') {
                            out.changed |= cut(&mut chars, &mut c);
                        }
                    }
                    _ if k.ctrl('V') => {
                        if let Some(s) = crate::clipboard::get() {
                            cut(&mut chars, &mut c);
                            let s: Vec<char> = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(2000).collect();
                            let s: Vec<char> = s.iter().collect::<String>().trim().chars().collect();
                            chars.splice(c.at..c.at, s.iter().copied());
                            c.at += s.len();
                            c.anchor = c.at;
                            out.changed = true;
                        }
                    }
                    _ => self.i.keys.push(k),
                }
                if let Some(to) = go {
                    c.at = to;
                    if !k.shift {
                        c.anchor = to;
                    }
                }
            }
            for ch in std::mem::take(&mut self.i.chars) {
                if !ch.is_control() && chars.len() < 2000 {
                    cut(&mut chars, &mut c);
                    chars.insert(c.at, ch);
                    c.at += 1;
                    c.anchor = c.at;
                    out.changed = true;
                }
            }
        }
        if out.changed {
            *value = chars.iter().collect();
        }

        let t = self.t;
        if framed {
            look::well(self.p, r, 7.0, &t);
            let k = self.s.anim(me, focused as u8 as f32, 22.0);
            self.p.stroke(r, t.radius(7.0, r), 1.0 + 0.5 * k, mix(t.line, t.accent, k));
        }
        let caret = width(&chars[..c.at]);
        if caret - c.scroll > inner.w - 2.0 {
            c.scroll = caret - inner.w + 2.0;
        }
        c.scroll = c.scroll.min(caret).max(0.0);
        self.p.clip(R::new(inner.x - 1.0, r.y, inner.w + 2.0, r.h), || {
            let line = size * 1.45;
            let top = r.y + (r.h - line) / 2.0;
            if focused && c.at != c.anchor {
                let (a, b) = (width(&chars[..c.at.min(c.anchor)]), width(&chars[..c.at.max(c.anchor)]));
                self.p.fill(R::new(inner.x - c.scroll + a, top, b - a, line), 3.0, alpha(t.fill, 0.36));
            }
            if chars.is_empty() {
                self.p.text(placeholder, inner, size, Weight::Regular, Align::Left, t.faint);
            } else {
                self.p.text(value, R::new(inner.x - c.scroll, r.y, 1e5, r.h), size, Weight::Regular, Align::Left, t.text);
            }
            if focused {
                let x = self.p.snap(inner.x - c.scroll + caret);
                self.p.fill(R::new(x, top + 1.0, 1.6, line - 2.0), 0.8, t.accent);
                self.s.caret_pos = Some((x, top + line));
            }
        });
        if focused {
            self.s.focus_rect = Some(r);
        }
        self.s.carets.insert(me, c);
        out
    }

    /// The rectangle that has keyboard focus, for scrolling it into view.
    pub fn focused_area(&self) -> Option<R> {
        self.s.focus_rect.filter(|_| self.s.show_focus)
    }
}
