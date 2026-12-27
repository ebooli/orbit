//! A small software painter: Direct2D into an off-screen bitmap, then one copy to the window.
//!
//! Rendering in software keeps the graphics driver out of the process, which is worth tens of
//! megabytes at idle, and lets the bitmap's alpha channel reach the desktop compositor.
use crate::shell::Pixels;
use crate::util::h;
use orbit_core::svg::{self, Cmd};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, Interface, Result, BOOL, HSTRING};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows_numerics::{Matrix3x2, Vector2};

pub type Col = [f32; 4];

pub fn alpha(c: Col, a: f32) -> Col {
    [c[0], c[1], c[2], c[3] * a]
}

pub fn mix(a: Col, b: Col, t: f32) -> Col {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn has(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> R {
        R::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($name),* }
        impl Icon {
            fn source(self) -> &'static str {
                match self { $(Icon::$name => include_str!(concat!("../assets/icons/", $file, ".svg"))),* }
            }
        }
    };
}

icons! {
    Search = "search", AppWindow = "app-window", File = "file", Folder = "folder", Globe = "globe",
    Workspace = "panels-top-left", Settings = "settings", Plus = "plus", Trash = "trash-2", Pencil = "pencil",
    Check = "check", X = "x", Palette = "palette", Sliders = "sliders-horizontal", Refresh = "refresh-cw",
    Power = "power", Alert = "triangle-alert", Undo = "undo-2", FolderOpen = "folder-open", Save = "save", History = "history", Zap = "zap", Monitor = "monitor",
    Sparkles = "sparkles", Key = "key-round", Minimize = "minimize-2",
    Sound = "volume-2", Image = "image", Share = "share-2", Download = "download", Record = "circle-dot", FilePlus = "file-plus",
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Weight {
    Regular = 400,
    Medium = 500,
    Semibold = 600,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    round: ID2D1StrokeStyle,
    text_family: HSTRING,
    display_family: HSTRING,
    formats: RefCell<HashMap<(u32, Weight, bool), IDWriteTextFormat>>,
    icons: RefCell<HashMap<Icon, ID2D1PathGeometry>>,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let mut fonts = None;
            dw.GetSystemFontCollection(&mut fonts, false)?;
            let has = |name: &str| {
                let (mut i, mut yes) = (0, BOOL(0));
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(&h(name), &mut i, &mut yes).is_ok()) && yes.as_bool()
            };
            let pick = |names: &[&str]| h(names.iter().copied().find(|n| has(n)).unwrap_or("Segoe UI"));
            Ok(Gfx {
                text_family: pick(&["Segoe UI Variable Text", "Segoe UI", "Open Sans"]),
                display_family: pick(&["Segoe UI Variable Display", "Segoe UI", "Open Sans"]),
                d2d,
                dw,
                round,
                formats: Default::default(),
                icons: Default::default(),
            })
        }
    }

    fn format(&self, size: f32, weight: Weight, wrap: bool) -> Result<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight, wrap);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        unsafe {
            let family = if size >= 18.0 { &self.display_family } else { &self.text_family };
            let f = self.dw.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT(weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            if !wrap {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&f) {
                    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                    let _ = f.SetTrimming(&t, &sign);
                }
            }
            self.formats.borrow_mut().insert(key, f.clone());
            Ok(f)
        }
    }

    fn layout(&self, s: &str, size: f32, weight: Weight, wrap: bool, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        let f = self.format(size, weight, wrap)?;
        let text: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&text, &f, w.max(0.0), h.max(0.0)) }
    }

    pub fn measure(&self, s: &str, size: f32, weight: Weight) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        match self.layout(s, size, weight, false, 1e5, 1e3) {
            Ok(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => m.widthIncludingTrailingWhitespace,
            _ => 0.0,
        }
    }

    fn icon(&self, icon: Icon) -> Result<ID2D1PathGeometry> {
        if let Some(g) = self.icons.borrow().get(&icon) {
            return Ok(g.clone());
        }
        let g = self.geometry(&svg::parse_icon(icon.source()))?;
        self.icons.borrow_mut().insert(icon, g.clone());
        Ok(g)
    }

    fn geometry(&self, cmds: &[Cmd]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.d2d.CreatePathGeometry()?;
            let s = g.Open()?;
            let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
            let mut open = false;
            for c in cmds {
                match *c {
                    Cmd::Move(x, y) => {
                        if open {
                            s.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        s.BeginFigure(v(x, y), D2D1_FIGURE_BEGIN_HOLLOW);
                        open = true;
                    }
                    Cmd::Line(x, y) => s.AddLine(v(x, y)),
                    Cmd::Cubic(p) => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(p[0], p[1]), point2: v(p[2], p[3]), point3: v(p[4], p[5]) }),
                    Cmd::Close => {
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                }
            }
            if open {
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            s.Close()?;
            Ok(g)
        }
    }
}

/// The off-screen bitmap behind one window. Dropped while the window is hidden.
pub struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub px: (i32, i32),
    pub dpi: u32,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    bits: *const u8,
    /// The finished background, so that its gradients are only computed when it changes.
    background: RefCell<Option<(String, ID2D1Bitmap)>>,
    images: RefCell<HashMap<String, ID2D1Bitmap>>,
}

impl Surface {
    pub fn new(g: &Gfx, w: i32, h: i32, dpi: u32) -> Result<Surface> {
        unsafe {
            let (w, h) = (w.max(1), h.max(1));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let make = |kind| {
                g.d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: kind,
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    ..Default::default()
                })
            };
            let rt = make(D2D1_RENDER_TARGET_TYPE_SOFTWARE).or_else(|_| make(D2D1_RENDER_TARGET_TYPE_DEFAULT))?;
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let old = SelectObject(dc, bmp.into());
            let black = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
            let brush = rt.CreateSolidColorBrush(&black, None)?;
            Ok(Surface { dc, bmp, old, px: (w, h), dpi, rt, brush, bits: bits as _, background: Default::default(), images: Default::default() })
        }
    }

    pub fn paint(&self, g: &Gfx, key: &str, background: impl Fn(&Painter), draw: impl FnOnce(&Painter)) -> Result<()> {
        if !self.background.borrow().as_ref().is_some_and(|b| b.0 == key) {
            self.pass(g, &background)?;
            unsafe {
                let _ = GdiFlush();
                let size = D2D_SIZE_U { width: self.px.0 as u32, height: self.px.1 as u32 };
                let made = self.rt.CreateBitmap(size, Some(self.bits as _), size.width * 4, &BITMAP_KIND)?;
                *self.background.borrow_mut() = Some((key.to_string(), made));
            }
        }
        self.pass(g, |p| {
            if let Some((_, b)) = &*self.background.borrow() {
                let k = 96.0 / self.dpi as f32;
                let r = R::new(0.0, 0.0, self.px.0 as f32 * k, self.px.1 as f32 * k);
                unsafe { self.rt.DrawBitmap(b, Some(&r.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None) };
            }
            draw(p)
        })
    }

    fn pass(&self, g: &Gfx, draw: impl FnOnce(&Painter)) -> Result<()> {
        unsafe {
            self.rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: self.px.0, bottom: self.px.1 })?;
            self.rt.SetDpi(self.dpi as f32, self.dpi as f32);
            self.rt.BeginDraw();
            self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.rt.SetTransform(&Matrix3x2::identity());
            self.rt.Clear(Some(&color([0.0; 4])));
            draw(&Painter { g, s: self, fade: std::cell::Cell::new(1.0), shift: std::cell::Cell::new((0.0, 0.0)) });
            self.rt.EndDraw(None, None)
        }
    }

    pub fn present(&self, to: HDC) {
        unsafe {
            let _ = GdiFlush();
            let _ = BitBlt(to, 0, 0, self.px.0, self.px.1, Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    pub fn present_to(&self, hwnd: HWND) {
        unsafe {
            let dc = GetDC(Some(hwnd));
            self.present(dc);
            ReleaseDC(Some(hwnd), dc);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

const BITMAP_KIND: D2D1_BITMAP_PROPERTIES = D2D1_BITMAP_PROPERTIES {
    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
    dpiX: 96.0,
    dpiY: 96.0,
};

fn color(c: Col) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }
}

pub struct Painter<'a> {
    pub g: &'a Gfx,
    s: &'a Surface,
    fade: std::cell::Cell<f32>,
    shift: std::cell::Cell<(f32, f32)>,
}

impl Painter<'_> {
    fn ink(&self, c: Col) -> &ID2D1SolidColorBrush {
        unsafe { self.s.brush.SetColor(&color(alpha(c, self.fade.get()))) };
        &self.s.brush
    }

    /// Everything drawn until the next call is faded and moved by this much.
    pub fn group(&self, fade: f32, dx: f32, dy: f32) {
        self.fade.set(fade);
        self.shift.set((dx, dy));
        unsafe { self.s.rt.SetTransform(&Matrix3x2::translation(dx, dy)) };
    }

    /// Rounds to whole device pixels so that hairlines stay sharp at any scale.
    pub fn snap(&self, v: f32) -> f32 {
        let k = self.s.dpi as f32 / 96.0;
        (v * k).round() / k
    }

    pub fn fill(&self, r: R, radius: f32, c: Col) {
        unsafe {
            if radius <= 0.0 {
                self.s.rt.FillRectangle(&r.d2d(), self.ink(c));
            } else {
                let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
                self.s.rt.FillRoundedRectangle(&rr, self.ink(c));
            }
        }
    }

    pub fn stroke(&self, r: R, radius: f32, width: f32, c: Col) {
        let rr = D2D1_ROUNDED_RECT { rect: r.inset(width / 2.0).d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.s.rt.DrawRoundedRectangle(&rr, self.ink(c), width, None) };
    }

    fn stops(&self, stops: &[(f32, Col)]) -> Option<ID2D1GradientStopCollection> {
        let f = self.fade.get();
        // Wine forgets to multiply gradient colours by their alpha, which would make them glow.
        let fix = |c: Col| if crate::util::is_wine() { [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]] } else { c };
        let s: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, c)| D2D1_GRADIENT_STOP { position, color: color(fix(alpha(c, f))) }).collect();
        unsafe { self.s.rt.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok() }
    }

    fn linear(&self, a: (f32, f32), b: (f32, f32), stops: &[(f32, Col)]) -> Option<ID2D1LinearGradientBrush> {
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: a.0, Y: a.1 }, endPoint: Vector2 { X: b.0, Y: b.1 } };
        unsafe { self.s.rt.CreateLinearGradientBrush(&ends, None, &self.stops(stops)?).ok() }
    }

    /// Fills with a gradient running from `a` to `b`.
    pub fn gradient(&self, r: R, radius: f32, a: (f32, f32), b: (f32, f32), stops: &[(f32, Col)]) {
        if let Some(brush) = self.linear(a, b, stops) {
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.s.rt.FillRoundedRectangle(&rr, &brush) };
        }
    }

    pub fn stroke_gradient(&self, r: R, radius: f32, width: f32, a: (f32, f32), b: (f32, f32), stops: &[(f32, Col)]) {
        if let Some(brush) = self.linear(a, b, stops) {
            let rr = D2D1_ROUNDED_RECT { rect: r.inset(width / 2.0).d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.s.rt.DrawRoundedRectangle(&rr, &brush, width, None) };
        }
    }

    /// A round, soft patch of colour inside `r`.
    pub fn glow(&self, r: R, corner: f32, centre: (f32, f32), radius: f32, c: Col) {
        // Eased stops hide the rim that a plain two-stop falloff leaves.
        let ease: Vec<(f32, Col)> = (0..=6).map(|i| i as f32 / 6.0).map(|x| (x, alpha(c, 1.0 - x * x * (3.0 - 2.0 * x)))).collect();
        let shape = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: centre.0, Y: centre.1 }, gradientOriginOffset: Default::default(), radiusX: radius, radiusY: radius };
        unsafe {
            if let Some(b) = self.stops(&ease).and_then(|s| self.s.rt.CreateRadialGradientBrush(&shape, None, &s).ok()) {
                self.s.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: corner, radiusY: corner }, &b);
            }
        }
    }

    pub fn hline(&self, x: f32, y: f32, w: f32, c: Col) {
        self.fill(R::new(x, self.snap(y), w, self.snap(1.0).max(0.5)), 0.0, c);
    }

    pub fn icon(&self, icon: Icon, x: f32, y: f32, size: f32, c: Col) {
        if let Ok(g) = self.g.icon(icon) {
            let k = size / 24.0;
            let (dx, dy) = self.shift.get();
            unsafe {
                self.s.rt.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: self.snap(x + dx), M32: self.snap(y + dy) });
                self.s.rt.DrawGeometry(&g, self.ink(c), 1.6 / k, &self.g.round);
                self.s.rt.SetTransform(&Matrix3x2::translation(dx, dy));
            }
        }
    }

    /// One line, vertically centred, with an ellipsis when it does not fit. Returns its width.
    pub fn text(&self, s: &str, r: R, size: f32, weight: Weight, align: Align, c: Col) -> f32 {
        self.text_marked(s, r, size, weight, align, c, &[], c)
    }

    /// Like `text`, with the characters at `marks` drawn heavier and in another colour.
    #[allow(clippy::too_many_arguments)]
    pub fn text_marked(&self, s: &str, r: R, size: f32, weight: Weight, align: Align, c: Col, marks: &[usize], mark: Col) -> f32 {
        let Ok(l) = self.g.layout(s, size, weight, false, r.w, r.h) else { return 0.0 };
        unsafe {
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = l.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if !marks.is_empty() {
                let brush = self.s.rt.CreateSolidColorBrush(&color(alpha(mark, self.fade.get())), None).ok();
                let mut at = 0u32;
                for (i, ch) in s.chars().enumerate() {
                    let n = ch.len_utf16() as u32;
                    if marks.binary_search(&i).is_ok() {
                        let range = DWRITE_TEXT_RANGE { startPosition: at, length: n };
                        let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range);
                        if let Some(b) = brush.as_ref().and_then(|b| b.cast::<windows::core::IUnknown>().ok()) {
                            let _ = l.SetDrawingEffect(&b, range);
                        }
                    }
                    at += n;
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            self.s.rt.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            m.widthIncludingTrailingWhitespace
        }
    }

    /// Wrapped text. Returns its height.
    pub fn para(&self, s: &str, x: f32, y: f32, w: f32, size: f32, c: Col) -> f32 {
        let Ok(l) = self.g.layout(s, size, Weight::Regular, true, w, 1e4) else { return 0.0 };
        unsafe {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            self.s.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_NONE);
            m.height
        }
    }

    pub fn image(&self, key: &str, px: &Pixels, r: R, opacity: f32) {
        unsafe {
            let mut cache = self.s.images.borrow_mut();
            if !cache.contains_key(key) {
                let made = self.s.rt.CreateBitmap(
                    D2D_SIZE_U { width: px.width, height: px.height },
                    Some(px.data.as_ptr() as _),
                    px.width * 4,
                    &BITMAP_KIND,
                );
                match made {
                    Ok(b) => cache.insert(key.to_string(), b),
                    Err(_) => return,
                };
            }
            let r = R::new(self.snap(r.x), self.snap(r.y), r.w, r.h);
            self.s.rt.DrawBitmap(&cache[key], Some(&r.d2d()), opacity * self.fade.get(), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }

    pub fn clip(&self, r: R, draw: impl FnOnce()) {
        unsafe {
            self.s.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            draw();
            self.s.rt.PopAxisAlignedClip();
        }
    }
}
