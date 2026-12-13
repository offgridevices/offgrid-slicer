//! Turning layer contours into printer pixels.
//!
//! Pixels are lit by sampling the cross-section at pixel centres with the
//! non-zero winding rule.
//! Output is a list of lit spans per image row, which converts directly to
//! the run lists used by printer file encoders without building a
//! full-screen image; [`Spans::to_raster`] builds one when needed (previews).
//!
//! Grey images (anti-aliasing by exact area coverage, blur, grey offset)
//! and XY compensation are in [`layer::render_layer`]; they also avoid
//! full-screen images except for blur, which works on a window around the
//! content.

pub mod coverage;
pub mod grey;
pub mod interior;
pub mod layer;
pub mod offset;
pub mod stairs;

pub use coverage::{Coverage, coverage_nonzero};
pub use grey::{GreyImage, GreyMapping, RunBuilder};
pub use interior::{Interior, InteriorFill, WallPattern};
pub use layer::{LayerImage, LayerOptions, render_layer};

/// Affine map from plate millimetres (origin at the plate centre, +X right,
/// +Y to the back) to continuous image coordinates (`u` along a row, `v` row
/// index from the first row in the file). Pixel `(c, r)` covers
/// `[c, c+1) × [r, r+1)`; its centre is at `(c + 0.5, r + 0.5)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelGrid {
    pub width: u32,
    pub height: u32,
    /// `u = m[0]·x + m[1]·y + m[2]`, `v = m[3]·x + m[4]·y + m[5]`.
    pub m: [f64; 6],
}

impl PixelGrid {
    /// Screen of `width × height` pixels covering `size_x_mm × size_y_mm`,
    /// plate centre at the image centre. With no flips, image rows run from
    /// the front of the plate (−Y) and columns from the left (−X); `flip_u`
    /// mirrors columns and `flip_v` mirrors rows.
    pub fn centered(
        width: u32,
        height: u32,
        size_x_mm: f64,
        size_y_mm: f64,
        flip_u: bool,
        flip_v: bool,
    ) -> Self {
        let sx = f64::from(width) / size_x_mm;
        let sy = f64::from(height) / size_y_mm;
        let (a, c) = if flip_u {
            (-sx, f64::from(width) / 2.0)
        } else {
            (sx, f64::from(width) / 2.0)
        };
        let (e, f) = if flip_v {
            (-sy, f64::from(height) / 2.0)
        } else {
            (sy, f64::from(height) / 2.0)
        };
        Self {
            width,
            height,
            m: [a, 0.0, c, 0.0, e, f],
        }
    }

    pub fn map(&self, p: [f64; 2]) -> [f64; 2] {
        let m = &self.m;
        [
            m[0] * p[0] + m[1] * p[1] + m[2],
            m[3] * p[0] + m[4] * p[1] + m[5],
        ]
    }

    pub fn pixel_count(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Lit pixel spans: for each row, sorted non-overlapping `[start, end)` column ranges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spans {
    pub width: u32,
    pub height: u32,
    /// `row_start[r]..row_start[r+1]` indexes `spans` for row `r`.
    pub row_start: Vec<u32>,
    pub spans: Vec<[u32; 2]>,
}

impl Spans {
    pub fn empty(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            row_start: vec![0; height as usize + 1],
            spans: Vec::new(),
        }
    }

    pub fn row(&self, r: u32) -> &[[u32; 2]] {
        &self.spans[self.row_start[r as usize] as usize..self.row_start[r as usize + 1] as usize]
    }

    pub fn lit_pixels(&self) -> u64 {
        self.spans.iter().map(|s| u64::from(s[1] - s[0])).sum()
    }

    /// Row-major runs `(value, length)` covering the whole image, lit = 255.
    pub fn runs(&self) -> Vec<(u8, u64)> {
        let mut out: Vec<(u8, u64)> = Vec::with_capacity(self.spans.len() * 2 + 1);
        let mut push = |v: u8, n: u64| {
            if n == 0 {
                return;
            }
            match out.last_mut() {
                Some(last) if last.0 == v => last.1 += n,
                _ => out.push((v, n)),
            }
        };
        for r in 0..self.height {
            let mut x = 0u32;
            for s in self.row(r) {
                push(0, u64::from(s[0] - x));
                push(255, u64::from(s[1] - s[0]));
                x = s[1];
            }
            push(0, u64::from(self.width - x));
        }
        out
    }

    /// Full image, row-major, lit = 255.
    pub fn to_raster(&self) -> Vec<u8> {
        let mut img = vec![0u8; self.width as usize * self.height as usize];
        for r in 0..self.height {
            let base = r as usize * self.width as usize;
            for s in self.row(r) {
                img[base + s[0] as usize..base + s[1] as usize].fill(255);
            }
        }
        img
    }

    /// Bounding box of lit pixels `(col_min, row_min, col_max_excl, row_max_excl)`.
    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for r in 0..self.height {
            let row = self.row(r);
            if let (Some(first), Some(last)) = (row.first(), row.last()) {
                b = Some(match b {
                    None => (first[0], r, last[1], r + 1),
                    Some((c0, r0, c1, _)) => (c0.min(first[0]), r0, c1.max(last[1]), r + 1),
                });
            }
        }
        b
    }

    /// Combine two span sets row by row with a boolean rule.
    pub fn combine(&self, other: &Spans, op: fn(bool, bool) -> bool) -> Spans {
        assert_eq!((self.width, self.height), (other.width, other.height));
        let mut out = Spans {
            width: self.width,
            height: self.height,
            row_start: Vec::with_capacity(self.height as usize + 1),
            spans: Vec::new(),
        };
        out.row_start.push(0);
        // The `k`-th span end of a row: starts at even `k`, ends at odd.
        let end = |row: &[[u32; 2]], k: usize| row.get(k / 2).map_or(u32::MAX, |s| s[k % 2]);
        for r in 0..self.height {
            let (ra, rb) = (self.row(r), other.row(r));
            let (mut i, mut j) = (0, 0);
            let (mut a, mut b) = (false, false);
            let mut open: Option<u32> = None;
            // Each row's ends are in order already: merge them, applying all
            // ends at one column together, a start before an end.
            loop {
                let x = end(ra, i).min(end(rb, j));
                if x == u32::MAX {
                    break;
                }
                let step = |inside: &mut bool, k: &mut usize, row: &[[u32; 2]]| {
                    let (mut starts, mut ends) = (false, false);
                    while end(row, *k) == x {
                        if k.is_multiple_of(2) {
                            starts = true;
                        } else {
                            ends = true;
                        }
                        *k += 1;
                    }
                    if ends {
                        *inside = false;
                    } else if starts {
                        *inside = true;
                    }
                };
                step(&mut a, &mut i, ra);
                step(&mut b, &mut j, rb);
                let inside = op(a, b);
                match (open, inside) {
                    (None, true) => open = Some(x),
                    (Some(s), false) => {
                        if x > s {
                            out.spans.push([s, x]);
                        }
                        open = None;
                    }
                    _ => {}
                }
            }
            out.row_start.push(out.spans.len() as u32);
        }
        out
    }
}

/// Fill polygons (any number of rings, any orientation mix) with the non-zero
/// winding rule, sampling at pixel centres. Rings are implicitly closed.
pub fn fill_nonzero<'a>(
    rings: impl IntoIterator<Item = &'a [[f64; 2]]>,
    grid: &PixelGrid,
) -> Spans {
    let h = grid.height as usize;
    // Crossings of row-centre lines: (row, u, winding direction).
    let mut crossings: Vec<(u32, f64, i8)> = Vec::new();
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for ring in rings {
        let n = ring.len();
        if n < 2 {
            continue;
        }
        pts.clear();
        pts.extend(ring.iter().map(|p| grid.map(*p)));
        for i in 0..n {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            if p[1] == q[1] || !(p[1].is_finite() && q[1].is_finite()) {
                continue;
            }
            let (lo, hi, dir) = if p[1] < q[1] {
                (p, q, 1i8)
            } else {
                (q, p, -1i8)
            };
            // Rows whose centre r + 0.5 lies in [lo.v, hi.v).
            let r0 = (lo[1] - 0.5).ceil().max(0.0);
            let r1 = (hi[1] - 0.5).ceil().min(h as f64);
            if r0 >= r1 {
                continue;
            }
            let slope = (hi[0] - lo[0]) / (hi[1] - lo[1]);
            let (r0, r1) = (r0 as u32, r1 as u32);
            crossings.reserve((r1 - r0) as usize);
            for r in r0..r1 {
                let v = f64::from(r) + 0.5;
                crossings.push((r, lo[0] + (v - lo[1]) * slope, dir));
            }
        }
    }
    // Bucket by row (counting sort over the rows used), then sort each
    // row's few crossings along it. Crossings at the same place may come
    // in any order: the lit pixels depend only on the winding at each
    // pixel centre.
    let (r_lo, r_hi) = crossings
        .iter()
        .fold((u32::MAX, 0u32), |(lo, hi), c| (lo.min(c.0), hi.max(c.0)));
    let rows = if crossings.is_empty() {
        0
    } else {
        (r_hi - r_lo) as usize + 1
    };
    let mut first = vec![0u32; rows + 1];
    for c in &crossings {
        first[(c.0 - r_lo) as usize + 1] += 1;
    }
    for i in 1..first.len() {
        first[i] += first[i - 1];
    }
    let mut sorted: Vec<(f64, i8)> = vec![(0.0, 0); crossings.len()];
    let mut next = first.clone();
    for &(r, u, d) in &crossings {
        let slot = &mut next[(r - r_lo) as usize];
        sorted[*slot as usize] = (u, d);
        *slot += 1;
    }
    drop(crossings);
    let w = grid.width;
    let mut out = Spans {
        width: w,
        height: grid.height,
        row_start: Vec::with_capacity(h + 1),
        spans: Vec::new(),
    };
    for r in 0..grid.height {
        out.row_start.push(out.spans.len() as u32);
        let row = match r.checked_sub(r_lo).map(|i| i as usize) {
            Some(i) if i < rows => &mut sorted[first[i] as usize..first[i + 1] as usize],
            _ => continue,
        };
        row.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut wind = 0i32;
        let mut start = 0.0f64;
        for &(u, d) in row.iter() {
            let before = wind;
            wind += i32::from(d);
            if before == 0 && wind != 0 {
                start = u;
            } else if before != 0 && wind == 0 {
                // Lit columns: centres c + 0.5 in [start, u).
                let c0 = (start - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
                let c1 = (u - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
                if c1 > c0 {
                    let row_has_spans = out.spans.len() as u32 > out.row_start[r as usize];
                    match out.spans.last_mut() {
                        Some(last) if row_has_spans && last[1] >= c0 => last[1] = last[1].max(c1),
                        _ => out.spans.push([c0, c1]),
                    }
                }
            }
        }
    }
    out.row_start.push(out.spans.len() as u32);
    out
}

/// The shapes of one layer, by paint class, in plate millimetres.
#[derive(Debug, Clone, Default)]
pub struct LayerShapes {
    /// Model cross-sections (painted white).
    pub body: Vec<Vec<[f64; 2]>>,
    /// Hole objects (painted black over the body).
    pub holes: Vec<Vec<[f64; 2]>>,
    /// Supports and rafts (painted white last, over holes).
    pub supports: Vec<Vec<[f64; 2]>>,
    /// Cross-sections of models kept solid inside (also in `body`): the
    /// interior effect leaves them alone.
    pub solid: Vec<Vec<[f64; 2]>>,
    /// Model cross-sections a skin's thickness above and below, for
    /// [`LayerOptions::interior`] (empty otherwise).
    pub body_near: Vec<Vec<Vec<[f64; 2]>>>,
    /// Height of the layer on the plate, mm (for interior patterns that
    /// change with height).
    pub z_mm: f64,
}

/// Rasterise a layer: body, minus hole objects, plus supports.
pub fn rasterize_layer(shapes: &LayerShapes, grid: &PixelGrid) -> Spans {
    let fill = |rings: &Vec<Vec<[f64; 2]>>| fill_nonzero(rings.iter().map(Vec::as_slice), grid);
    let mut s = fill(&shapes.body);
    if !shapes.holes.is_empty() {
        s = s.combine(&fill(&shapes.holes), |a, b| a && !b);
    }
    if !shapes.supports.is_empty() {
        s = s.combine(&fill(&shapes.supports), |a, b| a || b);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first `combine`, sorting each row's span ends.
    fn combine_sorted(this: &Spans, other: &Spans, op: fn(bool, bool) -> bool) -> Spans {
        assert_eq!((this.width, this.height), (other.width, other.height));
        let mut out = Spans {
            width: this.width,
            height: this.height,
            row_start: Vec::with_capacity(this.height as usize + 1),
            spans: Vec::new(),
        };
        out.row_start.push(0);
        let mut events: Vec<(u32, u8)> = Vec::new();
        for r in 0..this.height {
            events.clear();
            for s in this.row(r) {
                events.push((s[0], 0));
                events.push((s[1], 1));
            }
            for s in other.row(r) {
                events.push((s[0], 2));
                events.push((s[1], 3));
            }
            events.sort_unstable();
            let (mut a, mut b) = (false, false);
            let mut open: Option<u32> = None;
            let mut i = 0;
            while i < events.len() {
                let x = events[i].0;
                while i < events.len() && events[i].0 == x {
                    match events[i].1 {
                        0 => a = true,
                        1 => a = false,
                        2 => b = true,
                        _ => b = false,
                    }
                    i += 1;
                }
                let inside = op(a, b);
                match (open, inside) {
                    (None, true) => open = Some(x),
                    (Some(s), false) => {
                        if x > s {
                            out.spans.push([s, x]);
                        }
                        open = None;
                    }
                    _ => {}
                }
            }
            out.row_start.push(out.spans.len() as u32);
        }
        out
    }

    /// `combine` against sorting each row's ends, on rows with spans that
    /// touch, coincide, overlap the other list's and are empty.
    #[test]
    fn combine_matches_sorting_the_ends() {
        let mut seed = 17u64;
        let mut next = |n: u32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32 % n
        };
        let ops: [fn(bool, bool) -> bool; 4] =
            [|a, b| a || b, |a, b| a && b, |a, b| a && !b, |a, b| a != b];
        for case in 0..3000 {
            let (w, h) = (40, 6);
            let make = |next: &mut dyn FnMut(u32) -> u32| {
                let mut s = Spans::empty(w, h);
                for y in 0..h {
                    let mut x = next(4);
                    while x < w {
                        let e = (x + next(6)).min(w);
                        s.spans.push([x, e]);
                        x = e + next(4);
                    }
                    s.row_start[y as usize + 1] = s.spans.len() as u32;
                }
                s
            };
            let (a, b) = (make(&mut next), make(&mut next));
            let op = ops[case % 4];
            let (got, want) = (a.combine(&b, op), combine_sorted(&a, &b, op));
            assert_eq!(
                (got.spans, got.row_start),
                (want.spans, want.row_start),
                "case {case}"
            );
        }
    }

    fn grid() -> PixelGrid {
        // 10 × 10 pixels of 1 mm, plate centre at pixel (5, 5).
        PixelGrid::centered(10, 10, 10.0, 10.0, false, false)
    }

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    #[test]
    fn centre_sampling() {
        // Covers pixel centres 0.5 and 1.5 in plate mm along x → columns 5, 6.
        let s = fill_nonzero([square(0.2, 0.2, 1.6, 1.6).as_slice()], &grid());
        assert_eq!(s.lit_pixels(), 4);
        assert_eq!(s.row(5), &[[5, 7]]);
        assert_eq!(s.row(6), &[[5, 7]]);
        assert_eq!(s.bounds(), Some((5, 5, 7, 7)));
        // Touching a centre from the right/top excludes it (half-open).
        let s = fill_nonzero([square(0.5, 0.5, 1.5, 1.5).as_slice()], &grid());
        assert_eq!(s.lit_pixels(), 1);
    }

    #[test]
    fn nonzero_rule_unions_overlaps_and_respects_holes() {
        let a = square(-4.0, -4.0, 1.0, 1.0);
        let b = square(-1.0, -1.0, 4.0, 4.0);
        let s = fill_nonzero([a.as_slice(), b.as_slice()], &grid());
        assert_eq!(s.lit_pixels(), 25 + 25 - 4);
        let mut hole = square(-2.0, -2.0, 2.0, 2.0);
        hole.reverse();
        let outer = square(-4.0, -4.0, 4.0, 4.0);
        let s = fill_nonzero([outer.as_slice(), hole.as_slice()], &grid());
        assert_eq!(s.lit_pixels(), 64 - 16);
    }

    #[test]
    fn layer_paint_order() {
        let shapes = LayerShapes {
            body: vec![square(-4.0, -4.0, 4.0, 4.0)],
            holes: vec![square(-2.0, -2.0, 2.0, 2.0)],
            supports: vec![square(-1.0, -1.0, 1.0, 1.0)],
            ..LayerShapes::default()
        };
        let s = rasterize_layer(&shapes, &grid());
        assert_eq!(s.lit_pixels(), 64 - 16 + 4);
        let runs = s.runs();
        assert_eq!(runs.iter().map(|r| r.1).sum::<u64>(), 100);
        assert_eq!(s.to_raster().iter().filter(|&&v| v == 255).count(), 52);
    }

    #[test]
    fn flips_mirror_the_image() {
        let g = PixelGrid::centered(10, 10, 10.0, 10.0, true, false);
        let s = fill_nonzero([square(0.2, 0.2, 1.6, 1.6).as_slice()], &g);
        assert_eq!(s.row(5), &[[3, 5]]);
    }

    #[test]
    fn clipped_to_the_screen() {
        let s = fill_nonzero([square(-50.0, -50.0, 50.0, 50.0).as_slice()], &grid());
        assert_eq!(s.lit_pixels(), 100);
    }

    /// The first implementation: every crossing of the layer sorted at
    /// once by row, then along it.
    fn fill_reference(rings: &[Vec<[f64; 2]>], grid: &PixelGrid) -> Spans {
        let h = grid.height as usize;
        let mut crossings: Vec<(u32, f64, i8)> = Vec::new();
        for ring in rings {
            let n = ring.len();
            if n < 2 {
                continue;
            }
            let pts: Vec<[f64; 2]> = ring.iter().map(|p| grid.map(*p)).collect();
            for i in 0..n {
                let (p, q) = (pts[i], pts[(i + 1) % n]);
                if p[1] == q[1] || !(p[1].is_finite() && q[1].is_finite()) {
                    continue;
                }
                let (lo, hi, dir) = if p[1] < q[1] {
                    (p, q, 1i8)
                } else {
                    (q, p, -1i8)
                };
                let r0 = (lo[1] - 0.5).ceil().max(0.0);
                let r1 = (hi[1] - 0.5).ceil().min(h as f64);
                if r0 >= r1 {
                    continue;
                }
                let slope = (hi[0] - lo[0]) / (hi[1] - lo[1]);
                for r in r0 as u32..r1 as u32 {
                    let v = f64::from(r) + 0.5;
                    crossings.push((r, lo[0] + (v - lo[1]) * slope, dir));
                }
            }
        }
        crossings.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let w = grid.width;
        let mut out = Spans {
            width: w,
            height: grid.height,
            row_start: Vec::new(),
            spans: Vec::new(),
        };
        let mut k = 0usize;
        for r in 0..grid.height {
            out.row_start.push(out.spans.len() as u32);
            let (mut wind, mut start) = (0i32, 0.0f64);
            while k < crossings.len() && crossings[k].0 == r {
                let (_, u, d) = crossings[k];
                let before = wind;
                wind += i32::from(d);
                if before == 0 && wind != 0 {
                    start = u;
                } else if before != 0 && wind == 0 {
                    let c0 = (start - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
                    let c1 = (u - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
                    if c1 > c0 {
                        let has = out.spans.len() as u32 > out.row_start[r as usize];
                        match out.spans.last_mut() {
                            Some(last) if has && last[1] >= c0 => last[1] = last[1].max(c1),
                            _ => out.spans.push([c0, c1]),
                        }
                    }
                }
                k += 1;
            }
        }
        out.row_start.push(out.spans.len() as u32);
        out
    }

    /// Bucketing crossings by row gives exactly the first implementation's
    /// spans, also with vertices on pixel centres, repeated points,
    /// overlapping and reversed rings and shapes off the screen.
    #[test]
    fn matches_the_reference_fill() {
        let mut seed = 11u64;
        let mut rnd = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let g = PixelGrid::centered(37, 29, 37.0, 29.0, false, false);
        for case in 0..400 {
            let rings: Vec<Vec<[f64; 2]>> = (0..1 + rnd(5))
                .map(|_| {
                    (0..rnd(9))
                        .map(|_| {
                            // Whole and half millimetres hit pixel edges and centres.
                            let mut c =
                                |n: u64| (rnd(2 * n) as f64 - n as f64) / [1.0, 2.0, 7.3][case % 3];
                            [c(48), c(40)]
                        })
                        .collect()
                })
                .collect();
            assert_eq!(
                fill_nonzero(rings.iter().map(Vec::as_slice), &g),
                fill_reference(&rings, &g),
                "case {case}"
            );
        }
    }
}
