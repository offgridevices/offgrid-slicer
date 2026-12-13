//! Outline points of a raft footprint, taken before a concave hull is
//! wrapped around them.
//!
//! It vectorises the footprint image with an image tracer (imagetracer
//! 1.2.6 with lines and curves allowed one pixel of error), writes each
//! traced outline as an SVG path rounded to 0.1 pixel, reads that back as a
//! shape of lines and curves and takes evenly spaced points along it, one per pixel of
//! length. Each step changes which points the hull can reach, so each is
//! followed here:
//!
//! 1. Walk the edges between filled and empty pixels from corner to
//!    corner, filled pixels touching only at a corner counting as joined.
//!    Outlines with fewer than 8 corners are dropped; holes are walked but
//!    not used.
//! 2. Take the midpoint of each walked edge.
//! 3. Split the midpoints into runs of at most two step directions and fit
//!    each run with a straight line, else a quadratic curve, within one
//!    pixel (squared), splitting at the worst point until it fits.
//! 4. Round the ends and control points to 0.1.
//! 5. Sample the shape at whole pixels of arc length (arc-length
//!    tables, 200 steps a curve), and repeat the first point.
//!
//! Coordinates are pixels: pixel `(i, j)` spans `[i, i+1] × [j, j+1]`.

type P = (f64, f64);

/// Evenly spaced points along the outer outlines of the filled pixels of an
/// `n × n` grid (row-major, row `j` at `y = j`). `concavity` is the hull's
/// concavity per pixel: outlines are sampled at least 5 points per
/// `concavity` pixels, and never sparser than one point a pixel. Points
/// come back rounded to `f32`, as the hull receives them.
pub fn outline_points(grid: &[bool], n: usize, concavity: f64) -> Vec<P> {
    let mut out = Vec::new();
    for corners in outer_outlines(grid, n) {
        let mids = midpoints(&corners);
        let segments = fit(&mids);
        let shape = Shape::from_segments(&segments);
        out.extend(shape.spaced_points(concavity));
    }
    out.into_iter()
        .map(|(x, y)| (f64::from(x as f32), f64::from(y as f32)))
        .collect()
}

// --- 1. Walking pixel edges --------------------------------------------------

/// Directions of travel, and the corner's edges they leave by.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    East,
    North,
    West,
    South,
}

impl Dir {
    fn step(self) -> (isize, isize) {
        match self {
            Dir::East => (1, 0),
            Dir::North => (0, -1),
            Dir::West => (-1, 0),
            Dir::South => (0, 1),
        }
    }

    /// The edge of the next corner this travel arrives by.
    fn arrives_by(self) -> Dir {
        match self {
            Dir::East => Dir::West,
            Dir::North => Dir::South,
            Dir::West => Dir::East,
            Dir::South => Dir::North,
        }
    }
}

// A corner's four pixels, as bits.
const TL: u8 = 1;
const TR: u8 = 2;
const BR: u8 = 4;
const BL: u8 = 8;

/// The two pixels either side of a corner's edge.
fn pixels_by(edge: Dir) -> [u8; 2] {
    match edge {
        Dir::North => [TL, TR],
        Dir::East => [TR, BR],
        Dir::South => [BL, BR],
        Dir::West => [TL, BL],
    }
}

/// Leaving a corner whose filled pixels are `v`, having arrived by edge
/// `by`: the edge to leave by and what is left of the corner for a later
/// walk.
fn turn(v: u8, by: Dir) -> (Dir, u8) {
    let edges = [Dir::North, Dir::East, Dir::South, Dir::West];
    if v == TL | BR || v == TR | BL {
        // Two filled pixels touching at the corner: go round the empty one
        // beside the edge arrived by, so the filled pair stays joined, and
        // leave the other empty pixel's two edges for later.
        let empty = pixels_by(by).into_iter().find(|&p| v & p == 0).unwrap_or(0);
        let out = edges
            .into_iter()
            .find(|&e| e != by && pixels_by(e).contains(&empty))
            .unwrap_or(by);
        return (out, v | empty);
    }
    let boundary = |e: Dir| {
        let [a, b] = pixels_by(e);
        (v & a == 0) != (v & b == 0)
    };
    let out = edges
        .into_iter()
        .find(|&e| e != by && boundary(e))
        .unwrap_or(by);
    (out, 0)
}

/// The corners of each outer outline with at least 8 of them, in the order
/// a row-by-row scan meets them, each walked from its top-left corner.
fn outer_outlines(grid: &[bool], n: usize) -> Vec<Vec<(i64, i64)>> {
    let filled = |x: isize, y: isize| {
        x >= 0
            && y >= 0
            && (x as usize) < n
            && (y as usize) < n
            && grid[y as usize * n + x as usize]
    };
    // Corner (x, y) of the image is at index (x + 1, y + 1); the extra row
    // and column above and left are always empty.
    let w = n + 2;
    let mut corners = vec![0u8; w * w];
    for j in 1..w {
        for i in 1..w {
            let (x, y) = (i as isize - 1, j as isize - 1);
            let bit = |on: bool, b: u8| if on { b } else { 0 };
            corners[j * w + i] = bit(filled(x - 1, y - 1), TL)
                | bit(filled(x, y - 1), TR)
                | bit(filled(x, y), BR)
                | bit(filled(x - 1, y), BL);
        }
    }
    let mut outlines = Vec::new();
    for j in 0..w {
        for i in 0..w {
            let start = corners[j * w + i];
            // An outline starts at the top-left corner of a filled pixel
            // with nothing above or left of it; a hole at the top-left
            // corner of an empty pixel with filled pixels round it.
            let outer = start == BR;
            if !outer && start != TL | TR | BL {
                continue;
            }
            let (mut x, mut y) = (i, j);
            let mut dir = Dir::North;
            let mut walked = Vec::new();
            loop {
                walked.push((x as i64 - 1, y as i64 - 1));
                let (out, left) = turn(corners[y * w + x], dir.arrives_by());
                corners[y * w + x] = left;
                dir = out;
                let (dx, dy) = dir.step();
                x = (x as isize + dx) as usize;
                y = (y as isize + dy) as usize;
                if (x, y) == (i, j) {
                    break;
                }
            }
            if outer && walked.len() >= 8 {
                outlines.push(walked);
            }
        }
    }
    outlines
}

// --- 2. Edge midpoints -------------------------------------------------------

/// A midpoint and the direction to the next one (imagetracer's codes: 0
/// east, 1 south-east, 2 south, 3 south-west, 4 west, 5 north-west, 6
/// north, 7 north-east, 8 none).
struct Mid {
    p: P,
    dir: u8,
}

fn midpoints(corners: &[(i64, i64)]) -> Vec<Mid> {
    let n = corners.len();
    let mid = |k: usize| {
        let (a, b) = (corners[k % n], corners[(k + 1) % n]);
        ((a.0 + b.0) as f64 / 2.0, (a.1 + b.1) as f64 / 2.0)
    };
    (0..n)
        .map(|k| {
            let (p, q) = (mid(k), mid(k + 1));
            Mid {
                p,
                dir: direction(p, q),
            }
        })
        .collect()
}

fn direction(a: P, b: P) -> u8 {
    use std::cmp::Ordering::{Equal, Greater, Less};
    match (a.0.total_cmp(&b.0), a.1.total_cmp(&b.1)) {
        (Less, Less) => 1,
        (Less, Greater) => 7,
        (Less, Equal) => 0,
        (Greater, Less) => 3,
        (Greater, Greater) => 5,
        (Greater, Equal) => 4,
        (Equal, Less) => 2,
        (Equal, Greater) => 6,
        (Equal, Equal) => 8,
    }
}

// --- 3. Fitting lines and curves ---------------------------------------------

/// A fitted piece: from `a` to `b`, through control point `c` if curved.
#[derive(Clone, Copy)]
struct Segment {
    a: P,
    c: Option<P>,
    b: P,
}

/// One pixel, squared: how far a fitted line or curve may pass from a
/// midpoint.
const TOLERANCE: f64 = 1.0;

fn fit(mids: &[Mid]) -> Vec<Segment> {
    let len = mids.len();
    let mut out = Vec::new();
    let mut start = 0;
    while start < len {
        // A run continues while its steps take at most two directions; the
        // last run closes back to the first midpoint.
        let first = mids[start].dir;
        let mut second = None;
        let mut end = start + 1;
        while end < len - 1 {
            let d = mids[end].dir;
            if d != first && second.is_some_and(|s| s != d) {
                break;
            }
            if d != first && second.is_none() {
                second = Some(d);
            }
            end += 1;
        }
        if end == len - 1 {
            end = 0;
        }
        fit_run(mids, start, end, &mut out);
        start = if end > 0 { end } else { len };
    }
    out
}

/// Fits midpoints `start` to `end` (wrapping round): a line if every point
/// is within tolerance of it, else a curve through the worst one, else both
/// halves split there. Positions along the run are counted in points, as
/// imagetracer does (including its unwrapped count for the curve when a run
/// wraps past the first point).
fn fit_run(mids: &[Mid], start: usize, end: usize, out: &mut Vec<Segment>) {
    let len = mids.len();
    let span = if end >= start {
        end - start
    } else {
        end + len - start
    } as f64;
    let (a, b) = (mids[start].p, mids[end].p);
    let step = ((b.0 - a.0) / span, (b.1 - a.1) / span);
    let mut worst = start;
    let mut worst_err = 0.0;
    let mut fits = true;
    let mut k = (start + 1) % len;
    while k != end {
        let along = if k >= start {
            k - start
        } else {
            k + len - start
        } as f64;
        let p = mids[k].p;
        let err = (p.0 - (a.0 + step.0 * along)).powi(2) + (p.1 - (a.1 + step.1 * along)).powi(2);
        if err > TOLERANCE {
            fits = false;
        }
        if err > worst_err {
            worst = k;
            worst_err = err;
        }
        k = (k + 1) % len;
    }
    if fits {
        out.push(Segment { a, c: None, b });
        return;
    }
    let bend = worst;
    let weights = |t: f64| ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
    let t = (bend as f64 - start as f64) / span;
    let (t1, t2, t3) = weights(t);
    let q = mids[bend].p;
    let c = (
        (t1 * a.0 + t3 * b.0 - q.0) / -t2,
        (t1 * a.1 + t3 * b.1 - q.1) / -t2,
    );
    fits = true;
    worst_err = 0.0;
    let mut k = start + 1;
    while k != end {
        let t = (k as f64 - start as f64) / span;
        let (t1, t2, t3) = weights(t);
        let p = mids[k % len].p;
        let (x, y) = (
            t1 * a.0 + t2 * c.0 + t3 * b.0,
            t1 * a.1 + t2 * c.1 + t3 * b.1,
        );
        let err = (p.0 - x).powi(2) + (p.1 - y).powi(2);
        if err > TOLERANCE {
            fits = false;
        }
        if err > worst_err {
            worst_err = err;
        }
        k = (k + 1) % len;
    }
    if fits {
        out.push(Segment { a, c: Some(c), b });
        return;
    }
    fit_run(mids, start, bend, out);
    fit_run(mids, bend, end, out);
}

// --- 4 and 5. The shape and its spaced points --------------------------------

/// `x` to one decimal as JavaScript's `toFixed(1)` writes it (halves
/// rounded up), read back as a number.
fn tenth(x: f64) -> f64 {
    if x < 0.0 {
        return -tenth(-x);
    }
    let y = x * 10.0;
    let exact = x.mul_add(10.0, -y) == 0.0;
    let r = if exact && (y - y.floor()) == 0.5 {
        y.ceil()
    } else {
        // Nearest, from the exact value.
        let s = format!("{x:.1}");
        return s.parse().unwrap_or(x);
    };
    format!("{:.1}", r / 10.0).parse().unwrap_or(x)
}

enum Curve {
    Line(P, P),
    Quad(P, P, P),
}

impl Curve {
    fn point(&self, t: f64) -> P {
        match *self {
            Curve::Line(a, b) => {
                if t == 1.0 {
                    b
                } else {
                    ((b.0 - a.0) * t + a.0, (b.1 - a.1) * t + a.1)
                }
            }
            Curve::Quad(a, c, b) => {
                let k = 1.0 - t;
                (
                    k * k * a.0 + 2.0 * k * t * c.0 + t * t * b.0,
                    k * k * a.1 + 2.0 * k * t * c.1 + t * t * b.1,
                )
            }
        }
    }

    /// Lengths along the curve at 200 even steps of its parameter.
    fn lengths(&self) -> Vec<f64> {
        let mut out = Vec::with_capacity(ARC_STEPS + 1);
        let mut last = self.point(0.0);
        let mut sum = 0.0;
        out.push(0.0);
        for p in 1..=ARC_STEPS {
            let cur = self.point(p as f64 / ARC_STEPS as f64);
            sum += ((cur.0 - last.0).powi(2) + (cur.1 - last.1).powi(2)).sqrt();
            out.push(sum);
            last = cur;
        }
        out
    }

    /// The point `u` of the way along by length (a line by parameter).
    fn point_at(&self, u: f64, lengths: &[f64]) -> P {
        if let Curve::Line(..) = self {
            return self.point(u);
        }
        let last = lengths.len() - 1;
        let target = u * lengths[last];
        let (mut low, mut high) = (0isize, last as isize);
        while low <= high {
            let i = low + (high - low) / 2;
            let cmp = lengths[i as usize] - target;
            if cmp < 0.0 {
                low = i + 1;
            } else if cmp > 0.0 {
                high = i - 1;
            } else {
                high = i;
                break;
            }
        }
        let i = high.max(0) as usize;
        let t = if lengths[i] == target || i == last {
            i as f64 / last as f64
        } else {
            let (before, after) = (lengths[i], lengths[i + 1]);
            (i as f64 + (target - before) / (after - before)) / last as f64
        };
        self.point(t)
    }
}

const ARC_STEPS: usize = 200;

struct Shape {
    curves: Vec<(Curve, Vec<f64>)>,
}

impl Shape {
    /// The fitted segments as written to, and read back from, an SVG path.
    fn from_segments(segments: &[Segment]) -> Self {
        let r = |p: P| (tenth(p.0), tenth(p.1));
        let mut curves = Vec::new();
        if let Some(first) = segments.first() {
            let start = r(first.a);
            let mut at = start;
            for s in segments {
                let b = r(s.b);
                curves.push(match s.c {
                    None => Curve::Line(at, b),
                    Some(c) => Curve::Quad(at, r(c), b),
                });
                at = b;
            }
            if at != start {
                curves.push(Curve::Line(at, start));
            }
        }
        Self {
            curves: curves
                .into_iter()
                .map(|c| {
                    let l = c.lengths();
                    (c, l)
                })
                .collect(),
        }
    }

    /// Points at whole multiples of the length over the sample count, the
    /// first repeated at the end.
    fn spaced_points(&self, concavity: f64) -> Vec<P> {
        let mut sums = Vec::with_capacity(self.curves.len());
        let mut total = 0.0;
        for (_, l) in &self.curves {
            total += l[ARC_STEPS];
            sums.push(total);
        }
        if self.curves.is_empty() {
            return Vec::new();
        }
        let count = total.max(total / concavity * 5.0);
        let mut out = Vec::new();
        let mut k = 0.0;
        while k <= count {
            let d = k / count * total;
            if let Some(i) = sums.iter().position(|&s| s >= d) {
                let (curve, lengths) = &self.curves[i];
                let own = lengths[ARC_STEPS];
                let u = if own == 0.0 {
                    0.0
                } else {
                    1.0 - (sums[i] - d) / own
                };
                out.push(curve.point_at(u, lengths));
            }
            k += 1.0;
        }
        if let Some(&first) = out.first() {
            out.push(first);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: &[&str]) -> (Vec<bool>, usize) {
        let n = rows.len();
        let g = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| b == b'#'))
            .collect();
        (g, n)
    }

    #[test]
    fn a_square_is_walked_clockwise_from_its_top_left_corner() {
        let (g, n) = grid(&["....", ".##.", ".##.", "...."]);
        let o = outer_outlines(&g, n);
        assert_eq!(
            o,
            [vec![
                (1, 1),
                (2, 1),
                (3, 1),
                (3, 2),
                (3, 3),
                (2, 3),
                (1, 3),
                (1, 2)
            ]]
        );
    }

    #[test]
    fn small_specks_and_holes_are_left_out() {
        // A 1-pixel speck has 4 corners, under the 8 kept; the ring's hole
        // is walked but not returned.
        let (g, n) = grid(&["#.....", "......", ".####.", ".#..#.", ".####.", "......"]);
        let o = outer_outlines(&g, n);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0][0], (1, 2));
        assert_eq!(o[0].len(), 14);
    }

    #[test]
    fn pixels_touching_at_a_corner_are_one_outline() {
        let (g, n) = grid(&["......", ".##...", ".##...", "...##.", "...##.", "......"]);
        let o = outer_outlines(&g, n);
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!(o[0].len(), 16);
    }

    #[test]
    fn halves_round_up_like_to_fixed() {
        assert_eq!(tenth(0.25), 0.3);
        assert_eq!(tenth(0.75), 0.8);
        assert_eq!(tenth(2.04), 2.0);
        assert_eq!(tenth(1.06), 1.1);
        assert_eq!(tenth(3.0), 3.0);
    }

    #[test]
    fn a_square_outline_is_sampled_a_pixel_apart() {
        let rows: Vec<String> = (0..20)
            .map(|j| {
                (0..20)
                    .map(|i| {
                        if (5..15).contains(&i) && (5..15).contains(&j) {
                            '#'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        let (g, n) = grid(&refs);
        let p = outline_points(&g, n, 100.0);
        // About 38 pixels round (the midpoints cut the corners), a point a
        // pixel, the first repeated at the end.
        assert!((38..=41).contains(&p.len()), "{}", p.len());
        assert_eq!(p.first(), p.last());
        for w in p.windows(2) {
            let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            assert!(d <= 1.0 + 1e-6, "{d}");
        }
        // All on or inside the square of midpoints.
        assert!(
            p.iter()
                .all(|&(x, y)| (5.0..=15.0).contains(&x) && (5.0..=15.0).contains(&y))
        );
    }
}
