//! The inside of a layer, away from every surface: pixels at least a wall
//! thickness inside the outline in the layer itself, and inside the model
//! at the heights a skin thickness above and below too. Slicing can dim
//! them (less light where no surface shows) or leave them out except for
//! a grid of walls (a hollow print without hollowing the mesh).
//!
//! The in-layer wall is an erosion of the lit spans by an ellipse of the
//! wall's size in pixels (pixels need not be square), done row by row on
//! spans, so it needs no full-screen buffer.

use crate::{PixelGrid, Spans};

/// What happens inside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InteriorFill {
    /// Inside pixels at this fraction of full light (0–1).
    Dim(f32),
    /// Inside pixels are off except walls `line_mm` thick every `pitch_mm`
    /// in a pattern fixed to the plate, so layers stack into walls.
    Walls {
        pattern: WallPattern,
        pitch_mm: f64,
        line_mm: f64,
    },
}

/// The shape of the walls left inside a hollow layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallPattern {
    /// Upright walls on a square grid.
    Grid,
    /// Upright walls on a square grid turned 45°.
    Diagonal,
    /// Square beams along x, y and z: a cubic lattice.
    Lattice,
    /// A gyroid surface: one connected wall that lets resin drain.
    Gyroid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interior {
    /// Solid kept inside the outline, mm.
    pub wall_mm: f64,
    /// Solid kept below top and above bottom surfaces, mm (the slicer
    /// samples the model this far above and below each layer).
    pub skin_mm: f64,
    pub fill: InteriorFill,
}

/// Pixel size of `grid` in mm, `(x, y)` (the grid has no rotation).
fn pixel_mm(grid: &PixelGrid) -> (f64, f64) {
    (1.0 / grid.m[0].abs(), 1.0 / grid.m[4].abs())
}

/// Intersection of two sorted span lists.
fn intersect(a: &[[u32; 2]], b: &[[u32; 2]], out: &mut Vec<[u32; 2]>) {
    out.clear();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let s = a[i][0].max(b[j][0]);
        let e = a[i][1].min(b[j][1]);
        if s < e {
            out.push([s, e]);
        }
        if a[i][1] < b[j][1] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

fn from_rows(width: u32, height: u32, rows: Vec<Vec<[u32; 2]>>) -> Spans {
    let mut s = Spans::empty(width, height);
    s.row_start.clear();
    s.row_start.push(0);
    for r in rows {
        s.spans.extend(r);
        s.row_start.push(s.spans.len() as u32);
    }
    s
}

/// Pixels of `body` at least `wall_mm` from every unlit pixel (and from
/// the image edge), as an ellipse of that size in pixels reaches.
pub fn erode(body: &Spans, grid: &PixelGrid, wall_mm: f64) -> Spans {
    let (px, py) = pixel_mm(grid);
    let (rx, ry) = (wall_mm / px, wall_mm / py);
    let reach_y = ry.floor() as i64;
    // Half-width of the ellipse at each row offset, pixels.
    let half: Vec<u32> = (-reach_y..=reach_y)
        .map(|dy| {
            let t = dy as f64 / ry.max(1e-9);
            (rx * (1.0 - t * t).max(0.0).sqrt()).floor() as u32
        })
        .collect();
    let (w, h) = (body.width, body.height);
    let mut rows = Vec::with_capacity(h as usize);
    let (mut cur, mut tmp, mut shrunk) = (Vec::new(), Vec::new(), Vec::new());
    for r in 0..i64::from(h) {
        cur.clear();
        cur.extend_from_slice(body.row(r as u32));
        for (k, &hw) in half.iter().enumerate() {
            if cur.is_empty() {
                break;
            }
            let y = r + k as i64 - reach_y;
            if y < 0 || y >= i64::from(h) {
                cur.clear();
                break;
            }
            shrunk.clear();
            shrunk.extend(body.row(y as u32).iter().filter_map(|s| {
                let (a, b) = (s[0] + hw, s[1].saturating_sub(hw));
                (a < b).then_some([a, b])
            }));
            intersect(&cur, &shrunk, &mut tmp);
            std::mem::swap(&mut cur, &mut tmp);
        }
        rows.push(cur.clone());
    }
    from_rows(w, h, rows)
}

/// The inside of a layer: `body` eroded by the wall, kept only where every
/// `near` layer (the model a skin's thickness above and below) is lit too.
pub fn interior(body: &Spans, near: &[Spans], grid: &PixelGrid, wall_mm: f64) -> Spans {
    let mut inside = erode(body, grid, wall_mm);
    for n in near {
        inside = inside.combine(n, |a, b| a && b);
    }
    inside
}

/// Wall columns of one row: `[period, width, shift]` families in mm,
/// where a pixel whose centre is at `x` is on a wall when
/// `(x + shift) mod period < width`; or the whole row.
enum RowWalls {
    All,
    Some(Vec<[f64; 3]>),
}

/// Pixel column runs `[start, end)` on a wall of `family`, added to `out`.
fn family_runs(family: [f64; 3], px: f64, ox: f64, width: u32, out: &mut Vec<[u32; 2]>) {
    let [period, wide, shift] = family;
    // A centre `(c + 0.5)·px − ox` lies in `[lo, hi)` for `c` in this range.
    let col = |x: f64| ((x + ox) / px - 0.5).ceil().clamp(0.0, f64::from(width)) as u32;
    let first = ((-ox + shift) / period).floor() as i64 - 1;
    let last = ((f64::from(width) * px - ox + shift) / period).ceil() as i64 + 1;
    for k in first..=last {
        let lo = k as f64 * period - shift;
        let (a, b) = (col(lo), col(lo + wide));
        if a < b {
            out.push([a, b]);
        }
    }
}

/// The pixels of `inside` a wall pattern leaves out: everything but the
/// walls. Walls sit at fixed plate positions (and heights, for the
/// patterns that change with `z_mm`), so layers line up.
pub fn wall_holes(
    inside: &Spans,
    grid: &PixelGrid,
    pattern: WallPattern,
    pitch_mm: f64,
    line_mm: f64,
    z_mm: f64,
) -> Spans {
    let (px, py) = pixel_mm(grid);
    let pitch = pitch_mm.max(line_mm + px.max(py));
    let near = |mm: f64| mm.rem_euclid(pitch) < line_mm;
    let (ox, oy) = (
        f64::from(grid.width) * px / 2.0,
        f64::from(grid.height) * py / 2.0,
    );
    let width = inside.width;
    let (mut walls, mut gaps, mut out) = (Vec::new(), Vec::new(), Vec::new());
    let gyroid =
        (pattern == WallPattern::Gyroid).then(|| Gyroid::new(width, px, ox, pitch, line_mm, z_mm));
    let rows = (0..inside.height)
        .map(|r| {
            let row = inside.row(r);
            if row.is_empty() {
                return Vec::new();
            }
            let y = (f64::from(r) + 0.5) * py - oy;
            if let Some(g) = &gyroid {
                return g.holes(row, y);
            }
            let straight = [pitch, line_mm, 0.0];
            let walled = match pattern {
                WallPattern::Grid if near(y) => RowWalls::All,
                WallPattern::Grid => RowWalls::Some(vec![straight]),
                WallPattern::Diagonal => {
                    // Walls along x + y and x − y, `pitch` apart square on.
                    let (p, w) = (
                        pitch * std::f64::consts::SQRT_2,
                        line_mm * std::f64::consts::SQRT_2,
                    );
                    RowWalls::Some(vec![[p, w, y], [p, w, -y]])
                }
                // A beam needs two of x, y and z on a lattice plane.
                WallPattern::Lattice => match (near(y), near(z_mm)) {
                    (true, true) => RowWalls::All,
                    (false, false) => RowWalls::Some(Vec::new()),
                    _ => RowWalls::Some(vec![straight]),
                },
                WallPattern::Gyroid => unreachable!(),
            };
            let RowWalls::Some(families) = walled else {
                return Vec::new();
            };
            walls.clear();
            for f in families {
                family_runs(f, px, ox, width, &mut walls);
            }
            walls.sort_unstable_by_key(|w| w[0]);
            gaps.clear();
            let mut at = 0;
            for w in &walls {
                if w[0] > at {
                    gaps.push([at, w[0]]);
                }
                at = at.max(w[1]);
            }
            if at < width {
                gaps.push([at, width]);
            }
            intersect(row, &gaps, &mut out);
            out.clone()
        })
        .collect();
    from_rows(inside.width, inside.height, rows)
}

/// `sin x·cos y + sin y·cos z + sin z·cos x` at plate scale, with the
/// per-column terms worked out once.
struct Gyroid {
    sin_x: Vec<f64>,
    cos_x: Vec<f64>,
    k: f64,
    sin_z: f64,
    cos_z: f64,
    /// Values below this (in size) are wall; the wall is about `line_mm`
    /// thick where the surface's slope is average.
    level: f64,
}

impl Gyroid {
    fn new(width: u32, px: f64, ox: f64, pitch: f64, line_mm: f64, z_mm: f64) -> Gyroid {
        let k = std::f64::consts::TAU / pitch;
        let (sin_x, cos_x) = (0..width)
            .map(|c| (k * ((f64::from(c) + 0.5) * px - ox)).sin_cos())
            .unzip();
        let (sin_z, cos_z) = (k * z_mm).sin_cos();
        Gyroid {
            sin_x,
            cos_x,
            k,
            sin_z,
            cos_z,
            level: std::f64::consts::PI * line_mm / pitch,
        }
    }

    fn holes(&self, row: &[[u32; 2]], y: f64) -> Vec<[u32; 2]> {
        let (sin_y, cos_y) = (self.k * y).sin_cos();
        let fixed = sin_y * self.cos_z;
        let mut out = Vec::new();
        for s in row {
            let mut start = None;
            for c in s[0]..s[1] {
                let i = c as usize;
                let f = self.sin_x[i] * cos_y + fixed + self.sin_z * self.cos_x[i];
                match (f.abs() >= self.level, start) {
                    (true, None) => start = Some(c),
                    (false, Some(a)) => {
                        out.push([a, c]);
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(a) = start {
                out.push([a, s[1]]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fill_nonzero;

    /// 100 × 100 pixels of 0.1 mm.
    fn grid() -> PixelGrid {
        PixelGrid::centered(100, 100, 10.0, 10.0, false, false)
    }

    fn square(lo: f64, hi: f64) -> Vec<[f64; 2]> {
        vec![[lo, lo], [hi, lo], [hi, hi], [lo, hi]]
    }

    #[test]
    fn erosion_keeps_a_wall() {
        let g = grid();
        let body = fill_nonzero([square(-4.0, 4.0).as_slice()], &g);
        assert_eq!(body.lit_pixels(), 80 * 80);
        let inside = erode(&body, &g, 1.0);
        // 1 mm = 10 px each side: 60 × 60 left.
        assert_eq!(inside.lit_pixels(), 60 * 60);
        assert_eq!(inside.bounds(), Some((20, 20, 80, 80)));
        // Corners are rounded by the ellipse, so a thin bar disappears.
        let bar = fill_nonzero(
            [vec![[-4.0, -0.5], [4.0, -0.5], [4.0, 0.5], [-4.0, 0.5]].as_slice()],
            &g,
        );
        assert_eq!(erode(&bar, &g, 1.0).lit_pixels(), 0);
        // Skins: nothing is inside where the layer above is empty.
        let none = Spans::empty(100, 100);
        assert_eq!(interior(&body, &[none], &g, 1.0).lit_pixels(), 0);
        assert_eq!(
            interior(&body, std::slice::from_ref(&body), &g, 1.0),
            inside
        );
    }

    #[test]
    fn grid_leaves_walls() {
        let g = grid();
        let body = fill_nonzero([square(-4.0, 4.0).as_slice()], &g);
        let inside = erode(&body, &g, 1.0);
        let holes = wall_holes(&inside, &g, WallPattern::Grid, 2.0, 0.4, 0.0);
        // Walls 0.4 mm of every 2 mm each way: (1.6/2)² of the inside open.
        let share = holes.lit_pixels() as f64 / inside.lit_pixels() as f64;
        assert!((share - 0.64).abs() < 0.05, "{share}");
        // Lined up: the same in another layer.
        assert_eq!(
            wall_holes(&inside, &g, WallPattern::Grid, 2.0, 0.4, 3.3),
            holes
        );
    }

    /// Share of `inside` a pattern leaves open at height `z`.
    fn open(pattern: WallPattern, z: f64) -> f64 {
        let g = grid();
        let body = fill_nonzero([square(-4.0, 4.0).as_slice()], &g);
        let inside = erode(&body, &g, 0.5);
        let holes = wall_holes(&inside, &g, pattern, 2.0, 0.4, z);
        assert!(holes.combine(&inside, |h, i| h && !i).lit_pixels() == 0);
        holes.lit_pixels() as f64 / inside.lit_pixels() as f64
    }

    #[test]
    fn patterns_leave_their_own_walls() {
        // A grid turned 45° leaves the same share open as a square one.
        let d = open(WallPattern::Diagonal, 0.0);
        assert!((d - 0.64).abs() < 0.06, "{d}");
        // A lattice is open but for beams between its floors, and mostly
        // walls at a floor (the grid, 1 − 0.64 of it).
        let between = open(WallPattern::Lattice, 1.0);
        assert!((between - (1.0 - 0.2 * 0.2)).abs() < 0.03, "{between}");
        let floor = open(WallPattern::Lattice, 0.1);
        assert!((floor - 0.64).abs() < 0.05, "{floor}");
        // A gyroid changes with height and leaves most of the inside open.
        let (a, b) = (
            open(WallPattern::Gyroid, 0.0),
            open(WallPattern::Gyroid, 0.5),
        );
        assert!(a > 0.5 && a < 0.95 && b > 0.5 && b < 0.95, "{a} {b}");
        let g = grid();
        let body = fill_nonzero([square(-4.0, 4.0).as_slice()], &g);
        let at = |z| wall_holes(&body, &g, WallPattern::Gyroid, 2.0, 0.4, z);
        assert_ne!(at(0.0), at(0.5));
        assert_eq!(at(0.0), at(2.0));
    }
}
