//! A small SVG reader for the icon pack: it turns an icon file into
//! outlines and filled shapes in the file's own `viewBox` units, ready to be
//! scaled to any button size.
//!
//! It reads what simple line icons use: `svg`, `g` (and `a`), `path` (every
//! command, relative or absolute, with implicit repeats), `line`,
//! `polyline`, `polygon`, `rect` (with rounded corners), `circle` and
//! `ellipse`; `transform` (`matrix`, `translate`, `scale`, `rotate`,
//! `skewX`, `skewY`); `fill`, `stroke`, `stroke-width`,
//! `stroke-linecap`, `stroke-linejoin`, `stroke-dasharray`,
//! `stroke-dashoffset` and `opacity`, as attributes or in `style`. Any
//! colour other than `none` means "the colour of the button's text", so the
//! icons follow the theme. Curves and arcs become short straight pieces,
//! finer than a pixel at icon sizes.
//!
//! Elements it does not draw (`text`, `image`, `use`, gradients, …) are
//! skipped and named in [`Graphic::skipped`]; text it cannot read at all is
//! an error, so a broken file is reported instead of half drawn.

use std::f32::consts::{PI, TAU};

/// How the open ends of a line are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

/// A run of points, joined by straight lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Subpath {
    pub points: Vec<[f32; 2]>,
    /// The last point joins back to the first.
    pub closed: bool,
}

/// The outline of one drawn element.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Width in `viewBox` units.
    pub width: f32,
    pub cap: Cap,
}

/// One drawn element: its pieces, filled, outlined or both.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub subpaths: Vec<Subpath>,
    pub fill: bool,
    pub stroke: Option<Line>,
    /// 0 (invisible) to 1.
    pub opacity: f32,
}

/// A whole icon file.
#[derive(Debug, Clone, PartialEq)]
pub struct Graphic {
    /// `viewBox`: left, top, width, height.
    pub view: [f32; 4],
    pub items: Vec<Item>,
    /// Elements in the file that are not drawn.
    pub skipped: Vec<String>,
}

/// 2-D affine transform `[a, b, c, d, e, f]`: (x, y) becomes
/// (a·x + c·y + e, b·x + d·y + f).
type Affine = [f32; 6];

const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(m: &Affine, n: &Affine) -> Affine {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn apply(m: &Affine, [x, y]: [f32; 2]) -> [f32; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

/// How much `m` scales lengths (on average over directions).
fn scale_of(m: &Affine) -> f32 {
    (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
}

/// Presentation settings, passed from a group to what it holds.
#[derive(Debug, Clone)]
struct Style {
    fill: bool,
    stroke: bool,
    width: f32,
    cap: Cap,
    dash: Vec<f32>,
    dash_offset: f32,
    opacity: f32,
    transform: Affine,
}

impl Default for Style {
    fn default() -> Self {
        // SVG's own defaults: filled black, no outline.
        Self {
            fill: true,
            stroke: false,
            width: 1.0,
            cap: Cap::Butt,
            dash: Vec::new(),
            dash_offset: 0.0,
            opacity: 1.0,
            transform: IDENTITY,
        }
    }
}

/// Read an SVG file.
pub fn parse(src: &str) -> Result<Graphic, String> {
    let tags = tags(src)?;
    let mut out = Graphic {
        view: [0.0, 0.0, 24.0, 24.0],
        items: Vec::new(),
        skipped: Vec::new(),
    };
    // Open elements: (name, style, inside something not drawn).
    let mut stack: Vec<(&str, Style, bool)> = Vec::new();
    let mut seen_root = false;
    // Curves are cut into pieces no further than this from the true curve.
    let mut tolerance = 0.02;
    for tag in tags {
        match tag {
            Tag::Close(name) => match stack.pop() {
                Some((open, ..)) if open == name => {}
                Some((open, ..)) => return Err(format!("</{name}> closes <{open}>")),
                None => return Err(format!("</{name}> closes nothing")),
            },
            Tag::Open { name, attrs, empty } => {
                let (parent, hidden) = match stack.last() {
                    Some((_, s, h)) => (s.clone(), *h),
                    None => {
                        if name != "svg" {
                            return Err(format!("the file starts with <{name}>, not <svg>"));
                        }
                        if seen_root {
                            return Err(r"more than one <svg> at the top".into());
                        }
                        seen_root = true;
                        out.view = view_box(&attrs)?;
                        tolerance = out.view[2].max(out.view[3]) / 1200.0;
                        (Style::default(), false)
                    }
                };
                let style = if hidden {
                    parent
                } else {
                    styled(&parent, &attrs)?
                };
                let container = matches!(name, "svg" | "g" | "a" | "switch");
                let hidden = hidden || !(container || is_shape(name));
                if !hidden && is_shape(name) {
                    let local = tolerance / scale_of(&style.transform).max(1e-6);
                    let subpaths = shape(name, &attrs, local)?;
                    out.items.extend(items(subpaths, &style));
                } else if hidden
                    && !matches!(name, "title" | "desc" | "metadata" | "defs")
                    && !stack.iter().any(|(_, _, h)| *h)
                {
                    out.skipped.push(name.to_string());
                }
                if !empty {
                    stack.push((name, style, hidden));
                }
            }
        }
    }
    if let Some((open, ..)) = stack.last() {
        return Err(format!("<{open}> is never closed"));
    }
    if !seen_root {
        return Err(r"no <svg> in the file".into());
    }
    Ok(out)
}

fn is_shape(name: &str) -> bool {
    matches!(
        name,
        "path" | "line" | "polyline" | "polygon" | "rect" | "circle" | "ellipse"
    )
}

fn attr<'a>(attrs: &'a [(&str, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

fn view_box(attrs: &[(&str, String)]) -> Result<[f32; 4], String> {
    if let Some(v) = attr(attrs, "viewBox") {
        let n = numbers(v)?;
        return match n[..] {
            [x, y, w, h] if w > 0.0 && h > 0.0 => Ok([x, y, w, h]),
            _ => Err(format!("viewBox {v:?} is not four numbers with a size")),
        };
    }
    let w = attr(attrs, "width")
        .map(length)
        .transpose()?
        .unwrap_or(24.0);
    let h = attr(attrs, "height")
        .map(length)
        .transpose()?
        .unwrap_or(24.0);
    if w > 0.0 && h > 0.0 {
        Ok([0.0, 0.0, w, h])
    } else {
        Err(r"the icon has no size".into())
    }
}

/// `parent`'s style with this element's own settings.
fn styled(parent: &Style, attrs: &[(&str, String)]) -> Result<Style, String> {
    let mut s = parent.clone();
    // The element's own opacity does not pass on as-is: it multiplies.
    let mut props: Vec<(&str, &str)> = attrs
        .iter()
        .map(|(n, v)| (*n, v.as_str()))
        .filter(|(n, _)| *n != "style")
        .collect();
    if let Some(css) = attr(attrs, "style") {
        for decl in css.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                props.push((k.trim(), v.trim()));
            }
        }
    }
    for (name, value) in props {
        let value = value.trim();
        match name {
            "fill" => s.fill = paint(value),
            "stroke" => s.stroke = paint(value),
            "stroke-width" => s.width = length(value)?.max(0.0),
            "stroke-linecap" => {
                s.cap = match value {
                    "round" => Cap::Round,
                    "square" => Cap::Square,
                    _ => Cap::Butt,
                }
            }
            "stroke-dasharray" => {
                s.dash = if value == "none" {
                    Vec::new()
                } else {
                    numbers(value)?
                }
            }
            "stroke-dashoffset" => s.dash_offset = length(value)?,
            "opacity" => s.opacity *= number(value)?.clamp(0.0, 1.0),
            "transform" => s.transform = mul(&s.transform, &transform(value)?),
            _ => {}
        }
    }
    Ok(s)
}

/// Whether a paint value draws: every colour is the theme's text colour.
fn paint(value: &str) -> bool {
    !matches!(value, "none" | "transparent")
}

/// The drawn items of one element: its fill, then its outline.
fn items(subpaths: Vec<Subpath>, style: &Style) -> Vec<Item> {
    let m = &style.transform;
    let subpaths: Vec<Subpath> = subpaths
        .into_iter()
        .map(|p| Subpath {
            points: p.points.iter().map(|&q| apply(m, q)).collect(),
            closed: p.closed,
        })
        .collect();
    let scale = scale_of(m);
    let stroke = (style.stroke && style.width > 0.0).then_some(Line {
        width: style.width * scale,
        cap: style.cap,
    });
    let opacity = style.opacity;
    let dashed = stroke.as_ref().and_then(|_| {
        let pattern: Vec<f32> = style.dash.iter().map(|d| d * scale).collect();
        dash(&subpaths, &pattern, style.dash_offset * scale)
    });
    match dashed {
        None if style.fill || stroke.is_some() => vec![Item {
            subpaths,
            fill: style.fill,
            stroke,
            opacity,
        }],
        None => Vec::new(),
        Some(dashes) => {
            let mut out = Vec::new();
            if style.fill {
                out.push(Item {
                    subpaths,
                    fill: true,
                    stroke: None,
                    opacity,
                });
            }
            out.push(Item {
                subpaths: dashes,
                fill: false,
                stroke,
                opacity,
            });
            out
        }
    }
}

/// `subpaths` cut into dashes by `pattern` (dash, gap, …) starting
/// `offset` into it; `None` when the pattern makes no dashes.
fn dash(subpaths: &[Subpath], pattern: &[f32], offset: f32) -> Option<Vec<Subpath>> {
    if pattern.is_empty() || pattern.iter().any(|d| *d < 0.0) {
        return None;
    }
    let mut pattern = pattern.to_vec();
    if pattern.len() % 2 == 1 {
        pattern.extend_from_within(..);
    }
    let period: f32 = pattern.iter().sum();
    if period <= 0.0 {
        return None;
    }
    let mut out = Vec::new();
    for p in subpaths {
        let mut pts = p.points.clone();
        if p.closed && pts.len() > 1 {
            pts.push(pts[0]);
        }
        // Where in the pattern the outline starts.
        let mut k = 0;
        let mut left = pattern[0];
        let mut skip = offset.rem_euclid(period);
        while skip > 0.0 {
            if skip >= left {
                skip -= left;
                k = (k + 1) % pattern.len();
                left = pattern[k];
            } else {
                left -= skip;
                skip = 0.0;
            }
        }
        let mut cur: Vec<[f32; 2]> = Vec::new();
        if k % 2 == 0
            && let Some(&first) = pts.first()
        {
            cur.push(first);
        }
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            let mut t = 0.0;
            while len - t > left {
                t += left;
                let q = lerp(a, b, t / len);
                if k % 2 == 0 {
                    if cur.last() != Some(&q) {
                        cur.push(q);
                    }
                    out.push(Subpath {
                        points: std::mem::take(&mut cur),
                        closed: false,
                    });
                } else {
                    cur = vec![q];
                }
                k = (k + 1) % pattern.len();
                left = pattern[k];
            }
            left -= len - t;
            if k % 2 == 0 {
                cur.push(b);
            }
        }
        if k % 2 == 0 && cur.len() > 1 {
            out.push(Subpath {
                points: cur,
                closed: false,
            });
        }
    }
    Some(out)
}

fn lerp(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The outline of a shape element, in its own coordinates.
fn shape(name: &str, attrs: &[(&str, String)], tol: f32) -> Result<Vec<Subpath>, String> {
    let num = |n: &str| -> Result<f32, String> {
        attr(attrs, n)
            .map(length)
            .transpose()
            .map(|v| v.unwrap_or(0.0))
    };
    let mut b = Builder::new(tol);
    match name {
        "path" => path(attr(attrs, "d").unwrap_or(""), &mut b)?,
        "line" => {
            b.move_to([num("x1")?, num("y1")?]);
            b.line_to([num("x2")?, num("y2")?]);
        }
        "polyline" | "polygon" => {
            let n = numbers(attr(attrs, "points").unwrap_or(""))?;
            if n.len() % 2 == 1 {
                return Err(format!("<{name}> has an odd number of coordinates"));
            }
            for (i, p) in n.as_chunks::<2>().0.iter().enumerate() {
                if i == 0 {
                    b.move_to([p[0], p[1]]);
                } else {
                    b.line_to([p[0], p[1]]);
                }
            }
            if name == "polygon" {
                b.close();
            }
        }
        "rect" => {
            let (x, y, w, h) = (num("x")?, num("y")?, num("width")?, num("height")?);
            if w <= 0.0 || h <= 0.0 {
                return Ok(Vec::new());
            }
            let (rx, ry) = match (attr(attrs, "rx"), attr(attrs, "ry")) {
                (None, None) => (0.0, 0.0),
                (Some(_), None) => (num("rx")?, num("rx")?),
                (None, Some(_)) => (num("ry")?, num("ry")?),
                _ => (num("rx")?, num("ry")?),
            };
            let (rx, ry) = (rx.clamp(0.0, w / 2.0), ry.clamp(0.0, h / 2.0));
            if rx > 0.0 && ry > 0.0 {
                b.move_to([x + rx, y]);
                b.line_to([x + w - rx, y]);
                b.arc_to(rx, ry, 0.0, false, true, [x + w, y + ry]);
                b.line_to([x + w, y + h - ry]);
                b.arc_to(rx, ry, 0.0, false, true, [x + w - rx, y + h]);
                b.line_to([x + rx, y + h]);
                b.arc_to(rx, ry, 0.0, false, true, [x, y + h - ry]);
                b.line_to([x, y + ry]);
                b.arc_to(rx, ry, 0.0, false, true, [x + rx, y]);
            } else {
                b.move_to([x, y]);
                b.line_to([x + w, y]);
                b.line_to([x + w, y + h]);
                b.line_to([x, y + h]);
            }
            b.close();
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (num("cx")?, num("cy")?);
            let (rx, ry) = if name == "circle" {
                (num("r")?, num("r")?)
            } else {
                (num("rx")?, num("ry")?)
            };
            if rx <= 0.0 || ry <= 0.0 {
                return Ok(Vec::new());
            }
            // A multiple of four, so the outline reaches the extremes.
            let n = steps(rx.max(ry), TAU, tol).max(8).next_multiple_of(4);
            b.move_to([cx + rx, cy]);
            for k in 1..n {
                let a = TAU * k as f32 / n as f32;
                b.line_to([cx + rx * a.cos(), cy + ry * a.sin()]);
            }
            b.close();
        }
        _ => {}
    }
    Ok(b.finish())
}

/// How many straight pieces an arc of `radius` over `angle` needs.
fn steps(radius: f32, angle: f32, tol: f32) -> usize {
    let step = if radius <= tol {
        PI / 2.0
    } else {
        2.0 * (1.0 - tol / radius).clamp(-1.0, 1.0).acos()
    };
    ((angle.abs() / step.max(1e-3)).ceil() as usize).clamp(1, 512)
}

/// Collects subpaths, cutting curves into straight pieces.
struct Builder {
    done: Vec<Subpath>,
    cur: Vec<[f32; 2]>,
    tol: f32,
    /// Where drawing goes on after a close without a move.
    reopen: Option<[f32; 2]>,
}

impl Builder {
    fn new(tol: f32) -> Self {
        Self {
            done: Vec::new(),
            cur: Vec::new(),
            tol,
            reopen: None,
        }
    }

    fn end(&mut self, closed: bool) {
        if !self.cur.is_empty() {
            self.done.push(Subpath {
                points: std::mem::take(&mut self.cur),
                closed,
            });
        }
    }

    fn move_to(&mut self, p: [f32; 2]) {
        self.end(false);
        self.reopen = None;
        self.cur.push(p);
    }

    /// The current point, starting a new subpath after a close.
    fn last(&mut self) -> [f32; 2] {
        if self.cur.is_empty() {
            self.cur.push(self.reopen.unwrap_or([0.0, 0.0]));
        }
        self.cur[self.cur.len() - 1]
    }

    fn line_to(&mut self, p: [f32; 2]) {
        self.last();
        self.cur.push(p);
    }

    fn close(&mut self) {
        // Drawing on after a close starts again at the same start.
        self.reopen = self.cur.first().copied().or(self.reopen);
        self.end(true);
    }

    fn quad_to(&mut self, c: [f32; 2], p: [f32; 2]) {
        let p0 = self.last();
        let d = [p0[0] - 2.0 * c[0] + p[0], p0[1] - 2.0 * c[1] + p[1]];
        let n = wang(0.25 * (d[0].hypot(d[1])), self.tol);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            self.cur.push([
                u * u * p0[0] + 2.0 * u * t * c[0] + t * t * p[0],
                u * u * p0[1] + 2.0 * u * t * c[1] + t * t * p[1],
            ]);
        }
    }

    fn cubic_to(&mut self, c1: [f32; 2], c2: [f32; 2], p: [f32; 2]) {
        let p0 = self.last();
        let d1 = [p0[0] - 2.0 * c1[0] + c2[0], p0[1] - 2.0 * c1[1] + c2[1]];
        let d2 = [c1[0] - 2.0 * c2[0] + p[0], c1[1] - 2.0 * c2[1] + p[1]];
        let n = wang(0.75 * d1[0].hypot(d1[1]).max(d2[0].hypot(d2[1])), self.tol);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.cur.push([
                a * p0[0] + b * c1[0] + c * c2[0] + d * p[0],
                a * p0[1] + b * c1[1] + c * c2[1] + d * p[1],
            ]);
        }
    }

    /// SVG's elliptical arc from the current point to `p`.
    fn arc_to(&mut self, rx: f32, ry: f32, angle_deg: f32, large: bool, sweep: bool, p: [f32; 2]) {
        let p0 = self.last();
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if p0 == p {
            return;
        }
        if rx == 0.0 || ry == 0.0 {
            self.line_to(p);
            return;
        }
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        let (hx, hy) = ((p0[0] - p[0]) / 2.0, (p0[1] - p[1]) / 2.0);
        let x1 = cos * hx + sin * hy;
        let y1 = -sin * hx + cos * hy;
        let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
        if lambda > 1.0 {
            rx *= lambda.sqrt();
            ry *= lambda.sqrt();
        }
        let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
        let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
        let mut coef = (num / den).max(0.0).sqrt();
        if large == sweep {
            coef = -coef;
        }
        let cx1 = coef * rx * y1 / ry;
        let cy1 = -coef * ry * x1 / rx;
        let cx = cos * cx1 - sin * cy1 + (p0[0] + p[0]) / 2.0;
        let cy = sin * cx1 + cos * cy1 + (p0[1] + p[1]) / 2.0;
        let angle =
            |u: [f32; 2], v: [f32; 2]| (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]);
        let u = [(x1 - cx1) / rx, (y1 - cy1) / ry];
        let v = [(-x1 - cx1) / rx, (-y1 - cy1) / ry];
        let theta = angle([1.0, 0.0], u);
        let mut delta = angle(u, v);
        if !sweep && delta > 0.0 {
            delta -= TAU;
        } else if sweep && delta < 0.0 {
            delta += TAU;
        }
        let n = steps(rx.max(ry), delta, self.tol);
        for k in 1..n {
            let t = theta + delta * k as f32 / n as f32;
            let (ex, ey) = (rx * t.cos(), ry * t.sin());
            self.cur
                .push([cos * ex - sin * ey + cx, sin * ex + cos * ey + cy]);
        }
        // End exactly where the file says.
        self.cur.push(p);
    }

    fn finish(mut self) -> Vec<Subpath> {
        self.end(false);
        self.done
    }
}

/// Pieces for a curve whose second differences are `dd` long (Wang's
/// formula).
fn wang(dd: f32, tol: f32) -> usize {
    ((dd / tol).sqrt().ceil() as usize).clamp(1, 256)
}

/// Read path data (`d`) into `b`.
fn path(d: &str, b: &mut Builder) -> Result<(), String> {
    let mut s = Scanner::new(d);
    let mut cmd: Option<u8> = None;
    let mut cur = [0.0f32, 0.0];
    let mut start = [0.0f32, 0.0];
    // The last control point, for the smooth curve commands.
    let mut last_cubic: Option<[f32; 2]> = None;
    let mut last_quad: Option<[f32; 2]> = None;
    let mut first = true;
    loop {
        s.skip_space();
        let Some(c) = s.peek() else { break };
        let c = if c.is_ascii_alphabetic() {
            s.i += 1;
            cmd = Some(c);
            c
        } else {
            match cmd {
                None => return Err(format!("path {d:?} does not start with a command")),
                Some(b'Z' | b'z') => {
                    return Err(format!("path {d:?} has numbers after Z"));
                }
                Some(c) => c,
            }
        };
        if first && !matches!(c, b'M' | b'm') {
            return Err(format!("path {d:?} does not start with M"));
        }
        first = false;
        let rel = c.is_ascii_lowercase();
        let base = if rel { cur } else { [0.0, 0.0] };
        let at = |p: [f32; 2]| [p[0] + base[0], p[1] + base[1]];
        let point =
            |s: &mut Scanner| -> Result<[f32; 2], String> { Ok(at([s.need(d)?, s.need(d)?])) };
        let (mut cubic, mut quad) = (None, None);
        match c.to_ascii_uppercase() {
            b'M' => {
                cur = point(&mut s)?;
                start = cur;
                b.move_to(cur);
                // Numbers after a move draw lines.
                cmd = Some(if rel { b'l' } else { b'L' });
            }
            b'L' => {
                cur = point(&mut s)?;
                b.line_to(cur);
            }
            b'H' => {
                cur[0] = s.need(d)? + base[0];
                b.line_to(cur);
            }
            b'V' => {
                cur[1] = s.need(d)? + base[1];
                b.line_to(cur);
            }
            b'C' => {
                let (c1, c2, p) = (point(&mut s)?, point(&mut s)?, point(&mut s)?);
                b.cubic_to(c1, c2, p);
                (cubic, cur) = (Some(c2), p);
            }
            b'S' => {
                let c1 = reflect(last_cubic, cur);
                let (c2, p) = (point(&mut s)?, point(&mut s)?);
                b.cubic_to(c1, c2, p);
                (cubic, cur) = (Some(c2), p);
            }
            b'Q' => {
                let (c1, p) = (point(&mut s)?, point(&mut s)?);
                b.quad_to(c1, p);
                (quad, cur) = (Some(c1), p);
            }
            b'T' => {
                let c1 = reflect(last_quad, cur);
                let p = point(&mut s)?;
                b.quad_to(c1, p);
                (quad, cur) = (Some(c1), p);
            }
            b'A' => {
                let (rx, ry, rot) = (s.need(d)?, s.need(d)?, s.need(d)?);
                let (large, sweep) = (s.flag(d)?, s.flag(d)?);
                let p = point(&mut s)?;
                b.arc_to(rx, ry, rot, large, sweep, p);
                cur = p;
            }
            b'Z' => {
                b.close();
                cur = start;
            }
            other => {
                return Err(format!(
                    "path {d:?} has an unknown command {:?}",
                    other as char
                ));
            }
        }
        (last_cubic, last_quad) = (cubic, quad);
    }
    Ok(())
}

fn reflect(control: Option<[f32; 2]>, cur: [f32; 2]) -> [f32; 2] {
    control.map_or(cur, |c| [2.0 * cur[0] - c[0], 2.0 * cur[1] - c[1]])
}

/// Reads numbers and flags from path data and number lists.
struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Scanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s: s.as_bytes(),
            i: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_space(&mut self) {
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_whitespace() || c == b',')
        {
            self.i += 1;
        }
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_space();
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let digits = |sc: &mut Self| {
            let from = sc.i;
            while sc.peek().is_some_and(|c| c.is_ascii_digit()) {
                sc.i += 1;
            }
            sc.i > from
        };
        let whole = digits(self);
        let mut frac = false;
        if self.peek() == Some(b'.') {
            self.i += 1;
            frac = digits(self);
        }
        if !whole && !frac {
            self.i = start;
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                self.i = mark;
            }
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()
            .filter(|v: &f32| v.is_finite())
    }

    /// A number, or an error naming `what`.
    fn need(&mut self, what: &str) -> Result<f32, String> {
        self.number()
            .ok_or_else(|| format!("path {what:?} is missing a number at {}", self.i))
    }

    /// An arc flag: a single 0 or 1 (which may touch the next number).
    fn flag(&mut self, what: &str) -> Result<bool, String> {
        self.skip_space();
        match self.peek() {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => Err(format!("path {what:?} has a bad arc flag at {}", self.i)),
        }
    }
}

/// A list of numbers separated by spaces or commas.
fn numbers(s: &str) -> Result<Vec<f32>, String> {
    let mut sc = Scanner::new(s);
    let mut out = Vec::new();
    loop {
        sc.skip_space();
        if sc.peek().is_none() {
            return Ok(out);
        }
        out.push(
            sc.number()
                .ok_or_else(|| format!("{s:?} is not a list of numbers"))?,
        );
    }
}

fn number(s: &str) -> Result<f32, String> {
    match numbers(s)?[..] {
        [v] => Ok(v),
        _ => Err(format!("{s:?} is not a number")),
    }
}

/// A length in user units (`px` is the same).
fn length(s: &str) -> Result<f32, String> {
    number(s.trim().strip_suffix("px").unwrap_or(s))
}

/// A `transform` attribute.
fn transform(s: &str) -> Result<Affine, String> {
    let mut m = IDENTITY;
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest
            .find('(')
            .ok_or_else(|| format!("transform {s:?} is missing '('"))?;
        let close = rest
            .find(')')
            .ok_or_else(|| format!("transform {s:?} is missing ')'"))?;
        if close < open {
            return Err(format!("transform {s:?} is not readable"));
        }
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let n = numbers(&rest[open + 1..close])?;
        let t: Affine = match (name, n.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => [a, b, c, d, e, f],
            ("translate", &[x]) => [1.0, 0.0, 0.0, 1.0, x, 0.0],
            ("translate", &[x, y]) => [1.0, 0.0, 0.0, 1.0, x, y],
            ("scale", &[k]) => [k, 0.0, 0.0, k, 0.0, 0.0],
            ("scale", &[x, y]) => [x, 0.0, 0.0, y, 0.0, 0.0],
            ("rotate", &[a]) => rotation(a),
            ("rotate", &[a, x, y]) => mul(
                &mul(&[1.0, 0.0, 0.0, 1.0, x, y], &rotation(a)),
                &[1.0, 0.0, 0.0, 1.0, -x, -y],
            ),
            ("skewX", &[a]) => [1.0, 0.0, a.to_radians().tan(), 1.0, 0.0, 0.0],
            ("skewY", &[a]) => [1.0, a.to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return Err(format!("transform {s:?} has an unknown part {name:?}")),
        };
        m = mul(&m, &t);
        rest = rest[close + 1..].trim_start_matches([',', ' ', '\t', '\n', '\r']);
    }
    Ok(m)
}

fn rotation(deg: f32) -> Affine {
    let (sin, cos) = deg.to_radians().sin_cos();
    [cos, sin, -sin, cos, 0.0, 0.0]
}

/// One XML tag.
#[derive(Debug)]
enum Tag<'a> {
    Open {
        name: &'a str,
        attrs: Vec<(&'a str, String)>,
        /// Written `<name … />`.
        empty: bool,
    },
    Close(&'a str),
}

/// The tags of an XML file, skipping comments, declarations and text.
fn tags(src: &str) -> Result<Vec<Tag<'_>>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    let skip_to = |i: usize, end: &str, what: &str| -> Result<usize, String> {
        src[i..]
            .find(end)
            .map(|k| i + k + end.len())
            .ok_or_else(|| format!("{what} never ends"))
    };
    while let Some(k) = src[i..].find('<') {
        i += k;
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i = skip_to(i, "-->", r"a comment")?;
        } else if rest.starts_with("<![CDATA[") {
            i = skip_to(i, "]]>", r"a CDATA section")?;
        } else if rest.starts_with("<?") {
            i = skip_to(i, "?>", r"a declaration")?;
        } else if rest.starts_with("<!") {
            i = skip_to(i, ">", r"a declaration")?;
        } else if let Some(r) = rest.strip_prefix("</") {
            let end = r.find('>').ok_or(r"a closing tag never ends")?;
            out.push(Tag::Close(r[..end].trim()));
            i += 2 + end + 1;
        } else {
            let (tag, len) = open_tag(rest)?;
            out.push(tag);
            i += len;
        }
    }
    Ok(out)
}

/// The opening tag at the start of `s` and its length.
fn open_tag(s: &str) -> Result<(Tag<'_>, usize), String> {
    let b = s.as_bytes();
    let name_end = s[1..]
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .map(|k| k + 1)
        .ok_or(r"a tag never ends")?;
    let name = &s[1..name_end];
    if name.is_empty() {
        return Err(r"a tag has no name".into());
    }
    let mut attrs = Vec::new();
    let mut i = name_end;
    loop {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        match b.get(i) {
            None => return Err(format!("<{name}> never ends")),
            Some(b'>') => {
                return Ok((
                    Tag::Open {
                        name,
                        attrs,
                        empty: false,
                    },
                    i + 1,
                ));
            }
            Some(b'/') if b.get(i + 1) == Some(&b'>') => {
                return Ok((
                    Tag::Open {
                        name,
                        attrs,
                        empty: true,
                    },
                    i + 2,
                ));
            }
            _ => {}
        }
        let key_end = s[i..]
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .map(|k| k + i)
            .ok_or_else(|| format!("<{name}> never ends"))?;
        let key = &s[i..key_end];
        i = key_end;
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if b.get(i) != Some(&b'=') || key.is_empty() {
            return Err(format!("<{name}> has an attribute {key:?} without a value"));
        }
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let quote = match b.get(i) {
            Some(&q @ (b'\x22' | b'\x27')) => q as char,
            _ => return Err(format!("<{name}>'s {key} value is not in quotes")),
        };
        let end = s[i + 1..]
            .find(quote)
            .map(|k| k + i + 1)
            .ok_or_else(|| format!("<{name}>'s {key} value never ends"))?;
        attrs.push((key, unescape(&s[i + 1..end])));
        i = end + 1;
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">"#;

    fn icon(body: &str) -> Graphic {
        parse(&format!("{HEAD}{body}</svg>")).unwrap_or_else(|e| panic!("{body}: {e}"))
    }

    /// The subpaths of one path.
    fn path_of(d: &str) -> Vec<Subpath> {
        let g = icon(&format!(r#"<path d="{d}"/>"#));
        assert_eq!(g.items.len(), 1, "{d}");
        g.items[0].subpaths.clone()
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    fn last(p: &Subpath) -> [f32; 2] {
        *p.points.last().expect("points")
    }

    #[test]
    fn path_lines_absolute_relative_and_repeated() {
        // L, l, H, h, V, v and numbers repeating the last command.
        let p = path_of("M1 1 L3 1 l0 2 H5 h1 V5 v1 4 4");
        assert_eq!(p.len(), 1);
        let want = [
            [1.0, 1.0],
            [3.0, 1.0],
            [3.0, 3.0],
            [5.0, 3.0],
            [6.0, 3.0],
            [6.0, 5.0],
            [6.0, 6.0],
            [6.0, 10.0],
            [6.0, 14.0],
        ];
        assert_eq!(p[0].points, want);
        assert!(!p[0].closed);
        // Numbers after a move are lines, relative after a relative move;
        // numbers may run together.
        let p = path_of("m2 2 3 0 0 3");
        assert_eq!(p[0].points, [[2.0, 2.0], [5.0, 2.0], [5.0, 5.0]]);
        let p = path_of("M1.5.5-1 2e0");
        assert_eq!(p[0].points, [[1.5, 0.5], [-1.0, 2.0]]);
    }

    #[test]
    fn path_close_and_new_subpaths() {
        let p = path_of("M1 1h4v4zm2 0h1M10 10l1 1z l2 0");
        assert_eq!(p.len(), 4);
        assert!(p[0].closed);
        assert_eq!(p[0].points, [[1.0, 1.0], [5.0, 1.0], [5.0, 5.0]]);
        // A relative move after Z starts from the closed subpath's start.
        assert_eq!(p[1].points, [[3.0, 1.0], [4.0, 1.0]]);
        assert!(p[2].closed);
        // Drawing on after Z (no move) starts at the closed one's start.
        assert_eq!(p[3].points, [[10.0, 10.0], [12.0, 10.0]]);
    }

    #[test]
    fn path_curves_end_where_they_should() {
        for (d, end) in [
            ("M0 0C0 4 4 4 4 0", [4.0, 0.0]),
            ("M0 0c0 4 4 4 4 0", [4.0, 0.0]),
            ("M0 0C0 4 4 4 4 0S8 -4 8 0", [8.0, 0.0]),
            ("M0 0c0 4 4 4 4 0s4 -4 4 0", [8.0, 0.0]),
            ("M0 0Q2 4 4 0", [4.0, 0.0]),
            ("M0 0q2 4 4 0", [4.0, 0.0]),
            ("M0 0Q2 4 4 0T8 0", [8.0, 0.0]),
            ("M0 0q2 4 4 0t4 0", [8.0, 0.0]),
            ("M0 0Q2 4 4 0 6 4 8 0", [8.0, 0.0]),
        ] {
            let p = path_of(d);
            assert_eq!(p.len(), 1, "{d}");
            assert!(near(last(&p[0]), end), "{d} ends at {:?}", last(&p[0]));
            assert!(p[0].points.len() > 4, "{d} is cut into pieces");
        }
        // The cubic bulges to y = 3 at its middle.
        let p = path_of("M0 0C0 4 4 4 4 0");
        let top = p[0].points.iter().map(|q| q[1]).fold(0.0f32, f32::max);
        assert!((top - 3.0).abs() < 0.03, "{top}");
        // S mirrors the last control point: the second half bulges the
        // other way.
        let p = path_of("M0 0C0 4 4 4 4 0S8 -4 8 0");
        let low = p[0].points.iter().map(|q| q[1]).fold(0.0f32, f32::min);
        assert!((low + 3.0).abs() < 0.03, "{low}");
        // T mirrors the quadratic's control point the same way.
        let p = path_of("M0 0Q2 4 4 0T8 0");
        let low = p[0].points.iter().map(|q| q[1]).fold(0.0f32, f32::min);
        assert!((low + 2.0).abs() < 0.03, "{low}");
    }

    #[test]
    fn arcs_follow_their_flags_and_grow_when_too_small() {
        let radius = |p: &Subpath, c: [f32; 2]| {
            p.points
                .iter()
                .map(|q| (q[0] - c[0]).hypot(q[1] - c[1]))
                .fold((f32::MAX, 0.0f32), |(lo, hi), r| (lo.min(r), hi.max(r)))
        };
        // Sweep 1 goes the positive way: through the top (y down).
        let p = path_of("M0 0A5 5 0 0 1 10 0");
        let (lo, hi) = radius(&p[0], [5.0, 0.0]);
        assert!(lo > 4.98 && hi < 5.02, "{lo} {hi}");
        assert!(
            p[0].points
                .iter()
                .any(|q| near(*q, [5.0, -5.0]) || q[1] < -4.99)
        );
        assert!(near(last(&p[0]), [10.0, 0.0]));
        // Sweep 0 through the bottom.
        let p = path_of("M0 0a5 5 0 0 0 10 0");
        assert!(p[0].points.iter().all(|q| q[1] >= -1e-3));
        // A radius too small for the ends grows to fit.
        let p = path_of("M0 0A1 1 0 0 1 10 0");
        let (lo, hi) = radius(&p[0], [5.0, 0.0]);
        assert!(lo > 4.98 && hi < 5.02, "{lo} {hi}");
        // The large arc: three quarters of a circle around (5, 0), through
        // the top; flags may touch the next number.
        let p = path_of("M0 0A5 5 0 1 1 5 5");
        let (lo, hi) = radius(&p[0], [5.0, 0.0]);
        assert!(p[0].points.iter().any(|q| q[1] < -4.99));
        assert!(lo > 4.98 && hi < 5.02, "{lo} {hi}");
        let p2 = path_of("M0 0A5 5 0 115 5");
        assert_eq!(p, p2);
        // A zero radius is a straight line.
        assert_eq!(path_of("M0 0A0 5 0 0 1 10 0")[0].points.len(), 2);
    }

    #[test]
    fn shapes_and_their_outlines() {
        let g = icon(
            r#"<line x1="1" y1="2" x2="3" y2="4"/>
            <polyline points="1,1 2,2 3,1"/>
            <polygon points="1 1 4 1 4 4"/>
            <rect x="2" y="2" width="10" height="6"/>
            <rect x="2" y="2" width="10" height="6" rx="2"/>
            <circle cx="12" cy="12" r="5"/>
            <ellipse cx="12" cy="12" rx="6" ry="3"/>"#,
        );
        assert_eq!(g.items.len(), 7);
        let s = |i: usize| &g.items[i].subpaths[0];
        assert_eq!(s(0).points, [[1.0, 2.0], [3.0, 4.0]]);
        assert!(!s(1).closed && s(1).points.len() == 3);
        assert!(s(2).closed && s(2).points.len() == 3);
        assert!(s(3).closed && s(3).points.len() == 4);
        // Rounded corners stay inside the box and miss its corners.
        let r = &s(4).points;
        assert!(r.len() > 8);
        assert!(
            r.iter()
                .all(|q| (2.0..=12.0).contains(&q[0]) && (2.0..=8.0).contains(&q[1]))
        );
        assert!(!r.iter().any(|q| near(*q, [2.0, 2.0])));
        let bounds = |p: &Subpath| {
            p.points
                .iter()
                .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, q| {
                    [
                        b[0].min(q[0]),
                        b[1].min(q[1]),
                        b[2].max(q[0]),
                        b[3].max(q[1]),
                    ]
                })
        };
        let b = bounds(s(5));
        assert!(
            near([b[0], b[1]], [7.0, 7.0]) && near([b[2], b[3]], [17.0, 17.0]),
            "{b:?}"
        );
        let b = bounds(s(6));
        assert!(
            near([b[0], b[1]], [6.0, 9.0]) && near([b[2], b[3]], [18.0, 15.0]),
            "{b:?}"
        );
        // Everything is outlined, nothing filled (the file says fill none).
        assert!(g.items.iter().all(|i| !i.fill && i.stroke.is_some()));
    }

    #[test]
    fn styles_pass_from_groups_and_style_attributes_win() {
        let g = icon(
            r#"<g stroke-linecap="round" stroke-width="3">
                <path d="M0 0h1"/>
                <path d="M0 0h1" style="stroke-width: 1.5; stroke-linecap: square"/>
                <circle cx="5" cy="5" r="1" fill="black" stroke="none"/>
                <path d="M0 0h1" opacity="0.5"/>
            </g>
            <path d="M0 0h1" stroke-width="0"/>"#,
        );
        let line = |i: usize| g.items[i].stroke.clone();
        assert_eq!(
            line(0),
            Some(Line {
                width: 3.0,
                cap: Cap::Round
            })
        );
        assert_eq!(
            line(1),
            Some(Line {
                width: 1.5,
                cap: Cap::Square
            })
        );
        assert!(g.items[2].fill && line(2).is_none());
        assert_eq!(g.items[3].opacity, 0.5);
        // A zero-width outline without fill draws nothing at all.
        assert_eq!(g.items.len(), 4);
        // Without fill="none", shapes are filled, as in any SVG.
        let g = parse(r#"<svg viewBox="0 0 10 10"><rect width="4" height="4"/></svg>"#).unwrap();
        assert!(g.items[0].fill && g.items[0].stroke.is_none());
    }

    #[test]
    fn transforms_move_points_and_scale_widths() {
        let g = icon(
            r#"<g transform="translate(10 0) scale(2)"><path d="M1 1h1"/></g>
            <path d="M12 2h0" transform="rotate(90 12 12)"/>
            <path d="M0 0h1" transform="matrix(1 0 0 1 3 4)"/>
            <path d="M0 2h0" transform="skewX(45)"/>
            <path d="M2 0h0" transform="skewY(45)"/>
            <g transform="scale(2, 3)"><path d="M1 1h0"/></g>"#,
        );
        let first = |i: usize| g.items[i].subpaths[0].points[0];
        assert_eq!(g.items[0].subpaths[0].points, [[12.0, 2.0], [14.0, 2.0]]);
        assert_eq!(g.items[0].stroke.as_ref().map(|l| l.width), Some(4.0));
        assert!(near(first(1), [22.0, 12.0]), "{:?}", first(1));
        assert!(near(first(2), [3.0, 4.0]));
        assert!(near(first(3), [2.0, 2.0]));
        assert!(near(first(4), [2.0, 2.0]));
        assert!(near(first(5), [2.0, 3.0]));
    }

    #[test]
    fn dashes_cut_outlines() {
        let g = icon(r#"<path d="M0 0h10" stroke-dasharray="2 3"/>"#);
        let d: Vec<_> = g.items[0]
            .subpaths
            .iter()
            .map(|p| p.points.clone())
            .collect();
        assert_eq!(
            d,
            [vec![[0.0, 0.0], [2.0, 0.0]], vec![[5.0, 0.0], [7.0, 0.0]]]
        );
        // A dash may turn a corner; the offset shifts the pattern.
        let g = icon(r#"<path d="M0 0h2v2" stroke-dasharray="3" stroke-dashoffset="1"/>"#);
        let d: Vec<_> = g.items[0]
            .subpaths
            .iter()
            .map(|p| p.points.clone())
            .collect();
        assert_eq!(d, [vec![[0.0, 0.0], [2.0, 0.0]]]);
        let g = icon(r#"<path d="M0 0h2v4" stroke-dasharray="3"/>"#);
        let d: Vec<_> = g.items[0]
            .subpaths
            .iter()
            .map(|p| p.points.clone())
            .collect();
        assert_eq!(d, [vec![[0.0, 0.0], [2.0, 0.0], [2.0, 1.0]]]);
    }

    #[test]
    fn files_from_other_tools_read() {
        let src = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- made by hand -->
<!DOCTYPE svg>
<svg width="48px" height="48px" xmlns="http://www.w3.org/2000/svg">
  <title>A &amp; B</title>
  <defs><linearGradient id="g"><stop offset="0"/></linearGradient></defs>
  <path d='M4 4 L44 44' stroke="black" fill="none"/>
  <text x="1" y="1">hi</text>
</svg>"#;
        let g = parse(src).unwrap();
        assert_eq!(g.view, [0.0, 0.0, 48.0, 48.0]);
        assert_eq!(g.items.len(), 1);
        assert_eq!(g.skipped, ["text"]);
    }

    #[test]
    fn broken_files_are_errors() {
        for bad in [
            "",
            "just words",
            "<svg viewBox='0 0 24 24'><path d='M1 1L2'/></svg>",
            "<svg viewBox='0 0 24 24'><path d='L1 1'/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1 X 2 2'/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1 A 1 1 0 2 1 3 3'/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1z 2 2'/></svg>",
            "<svg viewBox='0 0 24 24'><g><path d='M1 1h2'/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1h2'/>",
            "<svg viewBox='0 0 24 24'><path d='M1 1h2'></g></svg>",
            "<svg viewBox='0 0 24'><path d='M1 1h2'/></svg>",
            "<svg viewBox='0 0 24 24'><path d=M1/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1h2/></svg>",
            "<svg viewBox='0 0 24 24'><path d='M1 1h2' transform='spin(3)'/></svg>",
            "<svg viewBox='0 0 24 24'><polygon points='1 2 3'/></svg>",
            "<svg viewBox='0 0 24 24'><circle r='ten'/></svg>",
            "<svg viewBox='0 0 24 24'><!-- never ends </svg>",
            "<path d='M1 1h2'/>",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} reads");
        }
    }
}
