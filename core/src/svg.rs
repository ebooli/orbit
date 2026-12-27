//! Just enough SVG to turn stroke icons into drawing commands.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Cubic([f32; 6]),
    Close,
}

struct Scan<'a> {
    b: &'a [u8],
    i: usize,
}

impl Scan<'_> {
    fn skip(&mut self) {
        while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace() || self.b[self.i] == b',') {
            self.i += 1;
        }
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let s = self.i;
        if self.i < self.b.len() && (self.b[self.i] == b'-' || self.b[self.i] == b'+') {
            self.i += 1;
        }
        let mut dot = false;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                b'e' | b'E' => {
                    if matches!(self.b.get(self.i + 1), Some(b'-' | b'+')) {
                        self.i += 1;
                    }
                }
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.b[s..self.i]).ok()?.parse().ok()
    }
    /// Arc flags may be written without separators ("a1 1 0 01.5.5").
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.b.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Converts an SVG arc to curves (SVG 1.1 appendix F.6), so renderers need not support arcs.
fn arc(out: &mut Vec<Cmd>, from: (f32, f32), r: (f32, f32), rot: f32, large: bool, sweep: bool, to: (f32, f32)) {
    let (x1, y1, x2, y2) = (from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
    let (mut rx, mut ry) = (r.0.abs() as f64, r.1.abs() as f64);
    if from == to {
        return;
    }
    if rx < 1e-6 || ry < 1e-6 {
        out.push(Cmd::Line(to.0, to.1));
        return;
    }
    let (sin, cos) = (rot as f64).to_radians().sin_cos();
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (px, py) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let grow = (px * px / (rx * rx) + py * py / (ry * ry)).sqrt();
    if grow > 1.0 {
        rx *= grow;
        ry *= grow;
    }
    let den = rx * rx * py * py + ry * ry * px * px;
    let k = ((rx * rx * ry * ry - den).max(0.0) / den).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (qx, qy) = (k * rx * py / ry, -k * ry * px / rx);
    let (cx, cy) = (cos * qx - sin * qy + (x1 + x2) / 2.0, sin * qx + cos * qy + (y1 + y2) / 2.0);
    let start = ((py - qy) / ry).atan2((px - qx) / rx);
    let mut turn = ((-py - qy) / ry).atan2((-px - qx) / rx) - start;
    let full = std::f64::consts::TAU;
    if sweep && turn < 0.0 {
        turn += full;
    } else if !sweep && turn > 0.0 {
        turn -= full;
    }
    let n = (turn.abs() / (full / 4.0) - 1e-6).ceil().max(1.0);
    let step = turn / n;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |ux: f64, uy: f64| ((cx + cos * rx * ux - sin * ry * uy) as f32, (cy + sin * rx * ux + cos * ry * uy) as f32);
    for i in 0..n as usize {
        let (a, b) = (start + step * i as f64, start + step * (i + 1) as f64);
        let c1 = at(a.cos() - h * a.sin(), a.sin() + h * a.cos());
        let c2 = at(b.cos() + h * b.sin(), b.sin() - h * b.cos());
        let end = if i + 1 == n as usize { to } else { at(b.cos(), b.sin()) };
        out.push(Cmd::Cubic([c1.0, c1.1, c2.0, c2.1, end.0, end.1]));
    }
}

pub fn parse_path(d: &str) -> Vec<Cmd> {
    let mut out = Vec::new();
    let mut s = Scan { b: d.as_bytes(), i: 0 };
    let (mut x, mut y, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    let (mut cx, mut cy) = (0f32, 0f32); // last control point
    let mut op = b' ';
    let mut prev = b' ';
    loop {
        s.skip();
        let Some(&c) = s.b.get(s.i) else { break };
        if c.is_ascii_alphabetic() {
            op = c;
            s.i += 1;
        }
        let rel = op.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let step = (|| -> Option<()> {
            match op.to_ascii_lowercase() {
                b'm' => {
                    x = ox + s.number()?;
                    y = oy + s.number()?;
                    (sx, sy) = (x, y);
                    out.push(Cmd::Move(x, y));
                    op = if rel { b'l' } else { b'L' };
                }
                b'l' => {
                    x = ox + s.number()?;
                    y = oy + s.number()?;
                    out.push(Cmd::Line(x, y));
                }
                b'h' => {
                    x = ox + s.number()?;
                    out.push(Cmd::Line(x, y));
                }
                b'v' => {
                    y = oy + s.number()?;
                    out.push(Cmd::Line(x, y));
                }
                k @ (b'c' | b's') => {
                    let (x1, y1) = if k == b'c' {
                        (ox + s.number()?, oy + s.number()?)
                    } else if matches!(prev, b'c' | b's') {
                        (2.0 * x - cx, 2.0 * y - cy)
                    } else {
                        (x, y)
                    };
                    (cx, cy) = (ox + s.number()?, oy + s.number()?);
                    x = ox + s.number()?;
                    y = oy + s.number()?;
                    out.push(Cmd::Cubic([x1, y1, cx, cy, x, y]));
                }
                k @ (b'q' | b't') => {
                    let (qx, qy) = if k == b'q' {
                        (ox + s.number()?, oy + s.number()?)
                    } else if matches!(prev, b'q' | b't') {
                        (2.0 * x - cx, 2.0 * y - cy)
                    } else {
                        (x, y)
                    };
                    let (ex, ey) = (ox + s.number()?, oy + s.number()?);
                    let m = |a: f32, b: f32| a + (b - a) * 2.0 / 3.0;
                    out.push(Cmd::Cubic([m(x, qx), m(y, qy), m(ex, qx), m(ey, qy), ex, ey]));
                    (cx, cy, x, y) = (qx, qy, ex, ey);
                }
                b'a' => {
                    let (rx, ry, rot) = (s.number()?, s.number()?, s.number()?);
                    let (large, sweep) = (s.flag()?, s.flag()?);
                    let from = (x, y);
                    x = ox + s.number()?;
                    y = oy + s.number()?;
                    arc(&mut out, from, (rx, ry), rot, large, sweep, (x, y));
                }
                b'z' => {
                    (x, y) = (sx, sy);
                    out.push(Cmd::Close);
                    op = b' ';
                }
                _ => return None,
            }
            Some(())
        })();
        if step.is_none() {
            break;
        }
        prev = op.to_ascii_lowercase();
    }
    out
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Cmd> {
    let mut out = vec![Cmd::Move(cx - rx, cy)];
    arc(&mut out, (cx - rx, cy), (rx, ry), 0.0, false, true, (cx + rx, cy));
    arc(&mut out, (cx + rx, cy), (rx, ry), 0.0, false, true, (cx - rx, cy));
    out.push(Cmd::Close);
    out
}

/// Reads a whole icon file.
pub fn parse_icon(svg: &str) -> Vec<Cmd> {
    let mut out = Vec::new();
    let body = svg.split_once("<svg").map_or("", |x| x.1);
    let body = body.split_once('>').map_or("", |x| x.1);
    for el in body.split('<').skip(1) {
        let attr = |name: &str| -> Option<&str> {
            let key = format!(" {name}=\"");
            let s = el.find(&key)? + key.len();
            el[s..].split('"').next()
        };
        let n = |name: &str| attr(name).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        match el.split([' ', '\n', '/', '>']).next().unwrap_or("") {
            "path" => out.extend(parse_path(attr("d").unwrap_or(""))),
            "circle" => out.extend(ellipse(n("cx"), n("cy"), n("r"), n("r"))),
            "ellipse" => out.extend(ellipse(n("cx"), n("cy"), n("rx"), n("ry"))),
            "line" => out.extend([Cmd::Move(n("x1"), n("y1")), Cmd::Line(n("x2"), n("y2"))]),
            k @ ("polyline" | "polygon") => {
                out.extend(parse_path(&format!("M{}{}", attr("points").unwrap_or(""), if k == "polygon" { "z" } else { "" })))
            }
            "rect" => {
                let (x, y, w, h) = (n("x"), n("y"), n("width"), n("height"));
                let r = n("rx").max(n("ry")).min(w / 2.0).min(h / 2.0);
                out.extend(parse_path(&format!(
                    "M{} {y}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h{}a{r} {r} 0 0 1 -{r} -{r}v{}a{r} {r} 0 0 1 {r} -{r}z",
                    x + r, w - 2.0 * r, h - 2.0 * r, -(w - 2.0 * r), -(h - 2.0 * r)
                )));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(parse_path("m21 21-4.34-4.34"), vec![Cmd::Move(21.0, 21.0), Cmd::Line(16.66, 16.66)]);
        assert_eq!(parse_path("M1 1h2v2H1z").len(), 5);
        // Compact arc flags, and an arc that passes through its known midpoint.
        assert!(matches!(parse_path("M0 0a1 1 0 01.5.5")[1], Cmd::Cubic([.., x, y]) if (x, y) == (0.5, 0.5)));
        let half = parse_path("M0 0a1 1 0 0 1 2 0");
        assert!(matches!(half[1], Cmd::Cubic([.., x, y]) if (x - 1.0).abs() < 1e-4 && (y + 1.0).abs() < 1e-4), "{half:?}");
        assert!(parse_path("garbage").is_empty());
        assert_eq!(parse_path("M1 1zjunk").len(), 2);
    }
    #[test]
    fn shapes() {
        let i = parse_icon(r#"<svg a="b"><rect width="7" height="7" x="3" y="3" rx="1" /><circle cx="11" cy="11" r="8"/></svg>"#);
        assert_eq!(i.iter().filter(|c| matches!(c, Cmd::Close)).count(), 2);
        assert_eq!(i[0], Cmd::Move(4.0, 3.0));
    }
}
