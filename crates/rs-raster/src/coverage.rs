//! Exact area coverage ("true" anti-aliasing) with the non-zero winding rule.
//!
//! Every polygon edge is split at pixel boundaries; each piece adds its
//! signed height (`cover`) and the part of the pixel to its right that it
//! encloses (`area`) to the cell it crosses. Sweeping a row from left to
//! right, a pixel's winding-weighted coverage is the running sum of `cover`
//! of the cells to its left plus its own `area`; non-zero filling clamps the
//! magnitude to 1. Work is proportional to the outline length in pixels, not
//! to the image area, and the result is stored sparsely per row.
//!
//! Partially covered pixels where two separate shapes overlap count both
//! (clamped to full), as in other area-coverage rasterisers.

use crate::{PixelGrid, Spans};

/// Coverage below this is treated as empty.
const EPS: f32 = 1e-5;

/// A run of pixels `[start, end)` in one row with the same coverage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seg {
    pub start: u32,
    pub end: u32,
    /// Fraction of each pixel that is covered, in `(0, 1]`.
    pub value: f32,
}

/// Per-row pixel coverage: for each row, sorted non-overlapping segments.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coverage {
    pub width: u32,
    pub height: u32,
    /// `row_start[r]..row_start[r+1]` indexes `segs` for row `r`.
    pub row_start: Vec<u32>,
    pub segs: Vec<Seg>,
}

impl Coverage {
    pub fn empty(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            row_start: vec![0; height as usize + 1],
            segs: Vec::new(),
        }
    }

    pub fn row(&self, r: u32) -> &[Seg] {
        &self.segs[self.row_start[r as usize] as usize..self.row_start[r as usize + 1] as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    /// Binary coverage (lit = 1) from centre-sampled spans.
    pub fn from_spans(spans: &Spans) -> Self {
        Self {
            width: spans.width,
            height: spans.height,
            row_start: spans.row_start.clone(),
            segs: spans
                .spans
                .iter()
                .map(|s| Seg {
                    start: s[0],
                    end: s[1],
                    value: 1.0,
                })
                .collect(),
        }
    }

    /// Bounding box of covered pixels `(col_min, row_min, col_max_excl, row_max_excl)`.
    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for r in 0..self.height {
            let row = self.row(r);
            if let (Some(first), Some(last)) = (row.first(), row.last()) {
                b = Some(match b {
                    None => (first.start, r, last.end, r + 1),
                    Some((c0, r0, c1, _)) => (c0.min(first.start), r0, c1.max(last.end), r + 1),
                });
            }
        }
        b
    }

    /// Combine coverages of the same size pixel by pixel. `f` gets each
    /// input's coverage at a pixel (0 where it has none) and must return 0
    /// when all inputs are 0.
    pub fn merge(inputs: &[&Coverage], f: impl Fn(&[f32]) -> f32) -> Coverage {
        assert!(!inputs.is_empty() && inputs.len() <= MAX_MERGE);
        let (w, h) = (inputs[0].width, inputs[0].height);
        assert!(inputs.iter().all(|c| (c.width, c.height) == (w, h)));
        let mut out = Coverage {
            width: w,
            height: h,
            row_start: Vec::with_capacity(h as usize + 1),
            segs: Vec::new(),
        };
        out.row_start.push(0);
        let mut rows: [&[Seg]; MAX_MERGE] = [&[]; MAX_MERGE];
        let mut idx = [0usize; MAX_MERGE];
        let mut vals = [0f32; MAX_MERGE];
        let n = inputs.len();
        for r in 0..h {
            for k in 0..n {
                rows[k] = inputs[k].row(r);
                idx[k] = 0;
            }
            let mut x = 0u32;
            loop {
                // Next position where any input changes value.
                let mut next = u32::MAX;
                let mut any = false;
                for k in 0..n {
                    if let Some(s) = rows[k].get(idx[k]) {
                        any = true;
                        let b = if s.start > x { s.start } else { s.end };
                        next = next.min(b);
                    }
                }
                if !any {
                    break;
                }
                let mut covered = false;
                for k in 0..n {
                    vals[k] = match rows[k].get(idx[k]) {
                        Some(s) if s.start <= x => {
                            covered = true;
                            s.value
                        }
                        _ => 0.0,
                    };
                }
                if covered {
                    let v = f(&vals[..n]);
                    if v > EPS {
                        push_seg(&mut out.segs, out.row_start[r as usize], x, next, v);
                    }
                }
                x = next;
                for k in 0..n {
                    if rows[k].get(idx[k]).is_some_and(|s| s.end <= x) {
                        idx[k] += 1;
                    }
                }
            }
            out.row_start.push(out.segs.len() as u32);
        }
        out
    }
}

/// Most inputs [`Coverage::merge`] accepts.
pub const MAX_MERGE: usize = 6;

/// Append a segment, joining it to the previous one in the same row when it
/// continues it with the same value.
fn push_seg(segs: &mut Vec<Seg>, row_first: u32, start: u32, end: u32, value: f32) {
    if segs.len() as u32 > row_first
        && let Some(last) = segs.last_mut()
        && last.end == start
        && last.value == value
    {
        last.end = end;
        return;
    }
    segs.push(Seg { start, end, value });
}

/// One cell touched by the outline.
#[derive(Clone, Copy)]
struct Cell {
    row: u32,
    col: u32,
    cover: f32,
    area: f32,
}

struct CellSink {
    w: f64,
    h: f64,
    cells: Vec<Cell>,
}

impl CellSink {
    fn deposit(&mut self, row: u32, col: u32, cover: f64, area: f64) {
        self.cells.push(Cell {
            row,
            col,
            cover: cover as f32,
            area: area as f32,
        });
    }

    /// An edge from `p` to `q` in pixel coordinates.
    fn line(&mut self, p: [f64; 2], q: [f64; 2]) {
        if p[1] == q[1] || !(p.iter().chain(&q).all(|v| v.is_finite())) {
            return;
        }
        // Walk with increasing v; `sign` restores the edge direction.
        let (a, b, sign) = if p[1] < q[1] {
            (p, q, 1.0)
        } else {
            (q, p, -1.0)
        };
        let (v0, v1) = (a[1].max(0.0), b[1].min(self.h));
        if v0 >= v1 {
            return;
        }
        let dxdv = (b[0] - a[0]) / (b[1] - a[1]);
        let x_at = |v: f64| a[0] + (v - a[1]) * dxdv;
        let mut v = v0;
        let mut r = v0.floor();
        while v < v1 {
            let v_next = (r + 1.0).min(v1);
            self.row_piece(r as u32, x_at(v), v - r, x_at(v_next), v_next - r, sign);
            v = v_next;
            r += 1.0;
        }
    }

    /// Part of an edge inside row `r`, from `(xs, ys)` to `(xe, ye)` with
    /// `ys < ye` in row-local coordinates.
    fn row_piece(&mut self, r: u32, xs: f64, ys: f64, xe: f64, ye: f64, sign: f64) {
        // Split where the piece crosses the left (0) and right (w) screen edges.
        let mut cuts = [(xs, ys), (0.0, 0.0), (0.0, 0.0), (xe, ye)];
        let mut n = 1;
        let y_at = |x: f64| ys + (x - xs) * (ye - ys) / (xe - xs);
        let mut bounds = [0.0, self.w];
        if xe < xs {
            bounds.reverse();
        }
        for bx in bounds {
            if (xs < bx && bx < xe) || (xe < bx && bx < xs) {
                cuts[n] = (bx, y_at(bx));
                n += 1;
            }
        }
        cuts[n] = (xe, ye);
        for i in 0..n {
            let ((x0, y0), (x1, y1)) = (cuts[i], cuts[i + 1]);
            let dy = (y1 - y0) * sign;
            if dy == 0.0 {
                continue;
            }
            let xm = 0.5 * (x0 + x1);
            if xm >= self.w {
                continue; // right of the screen: covers nothing visible
            }
            if xm <= 0.0 {
                // Left of the screen: the whole row to the right is covered.
                self.deposit(r, 0, dy, dy);
                continue;
            }
            self.columns(r, x0, y0, x1, y1, sign);
        }
    }

    /// Piece inside `[0, w]`: deposit into each column it crosses.
    fn columns(&mut self, r: u32, x0: f64, y0: f64, x1: f64, y1: f64, sign: f64) {
        let last = self.w - 1.0;
        let col = |x: f64| x.clamp(0.0, last) as u32;
        if x0.floor() == x1.floor() || x0 == x1 {
            let c = x0.min(x1).floor();
            let dy = (y1 - y0) * sign;
            self.deposit(r, col(c), dy, dy * (c + 1.0 - 0.5 * (x0 + x1)));
            return;
        }
        let dydx = (y1 - y0) / (x1 - x0);
        let (mut x, mut y) = (x0, y0);
        if x1 > x0 {
            let mut c = x0.floor();
            while x < x1 {
                let nx = (c + 1.0).min(x1);
                let ny = y0 + (nx - x0) * dydx;
                let dy = (ny - y) * sign;
                self.deposit(r, col(c), dy, dy * (c + 1.0 - 0.5 * (x + nx)));
                x = nx;
                y = ny;
                c += 1.0;
            }
        } else {
            let mut c = x0.ceil() - 1.0;
            while x > x1 {
                let nx = c.max(x1);
                let ny = y0 + (nx - x0) * dydx;
                let dy = (ny - y) * sign;
                self.deposit(r, col(c), dy, dy * (c + 1.0 - 0.5 * (x + nx)));
                x = nx;
                y = ny;
                c -= 1.0;
            }
        }
    }
}

/// Exact area coverage of polygons (any number of rings, implicitly closed)
/// with the non-zero winding rule.
pub fn coverage_nonzero<'a>(
    rings: impl IntoIterator<Item = &'a [[f64; 2]]>,
    grid: &PixelGrid,
) -> Coverage {
    let (w, h) = (grid.width, grid.height);
    let mut sink = CellSink {
        w: f64::from(w),
        h: f64::from(h),
        cells: Vec::new(),
    };
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for ring in rings {
        if ring.len() < 2 {
            continue;
        }
        pts.clear();
        pts.extend(ring.iter().map(|p| grid.map(*p)));
        for i in 0..pts.len() {
            sink.line(pts[i], pts[(i + 1) % pts.len()]);
        }
    }
    let mut out = Coverage {
        width: w,
        height: h,
        row_start: Vec::with_capacity(h as usize + 1),
        segs: Vec::new(),
    };
    if sink.cells.is_empty() {
        out.row_start.resize(h as usize + 1, 0);
        return out;
    }
    // Bucket the cells by row (counting sort), then sort each row by column.
    let mut start = vec![0u32; h as usize + 1];
    for c in &sink.cells {
        start[c.row as usize + 1] += 1;
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    let mut fill = start.clone();
    let mut sorted = vec![
        Cell {
            row: 0,
            col: 0,
            cover: 0.0,
            area: 0.0
        };
        sink.cells.len()
    ];
    for c in &sink.cells {
        let slot = &mut fill[c.row as usize];
        sorted[*slot as usize] = *c;
        *slot += 1;
    }
    drop(sink);
    let clamp = |v: f64| (v.abs() as f32).min(1.0);
    for r in 0..h as usize {
        out.row_start.push(out.segs.len() as u32);
        let row_first = out.segs.len() as u32;
        let cells = &mut sorted[start[r] as usize..start[r + 1] as usize];
        if cells.is_empty() {
            continue;
        }
        cells.sort_unstable_by_key(|c| c.col);
        let mut acc = 0f64;
        let mut x = 0u32; // first pixel not yet emitted
        let mut i = 0;
        while i < cells.len() {
            let c = cells[i].col;
            let (mut cover, mut area) = (0f64, 0f64);
            while i < cells.len() && cells[i].col == c {
                cover += f64::from(cells[i].cover);
                area += f64::from(cells[i].area);
                i += 1;
            }
            let span = clamp(acc);
            if c > x && span > EPS {
                push_seg(&mut out.segs, row_first, x, c, span);
            }
            let v = clamp(acc + area);
            if v > EPS {
                push_seg(&mut out.segs, row_first, c, c + 1, v);
            }
            acc += cover;
            x = c + 1;
        }
        let span = clamp(acc);
        if x < w && span > EPS {
            push_seg(&mut out.segs, row_first, x, w, span);
        }
    }
    out.row_start.push(out.segs.len() as u32);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> PixelGrid {
        PixelGrid::centered(10, 10, 10.0, 10.0, false, false)
    }

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    fn dense(c: &Coverage) -> Vec<f32> {
        let mut img = vec![0f32; (c.width * c.height) as usize];
        for r in 0..c.height {
            for s in c.row(r) {
                for x in s.start..s.end {
                    img[(r * c.width + x) as usize] = s.value;
                }
            }
        }
        img
    }

    fn total(c: &Coverage) -> f64 {
        c.segs
            .iter()
            .map(|s| f64::from(s.value) * f64::from(s.end - s.start))
            .sum()
    }

    #[test]
    fn area_of_axis_aligned_square() {
        // 1.4 × 1.4 mm square from (0.2, 0.2): pixels 5..7 partly covered.
        let c = coverage_nonzero([square(0.2, 0.2, 1.6, 1.6).as_slice()], &grid());
        let img = dense(&c);
        assert!((img[5 * 10 + 5] - 0.64).abs() < 1e-5); // 0.8 × 0.8
        assert!((img[5 * 10 + 6] - 0.48).abs() < 1e-5); // 0.6 × 0.8
        assert!((img[6 * 10 + 6] - 0.36).abs() < 1e-5);
        assert!((total(&c) - 1.96).abs() < 1e-5);
        assert_eq!(c.bounds(), Some((5, 5, 7, 7)));
        // Either orientation gives the same coverage.
        let mut rev = square(0.2, 0.2, 1.6, 1.6);
        rev.reverse();
        assert_eq!(coverage_nonzero([rev.as_slice()], &grid()), c);
    }

    #[test]
    fn diagonal_edges_and_holes() {
        // Triangle with legs of 4 mm: area 8 mm² = 8 px.
        let tri = vec![[-2.0, -2.0], [2.0, -2.0], [-2.0, 2.0]];
        let c = coverage_nonzero([tri.as_slice()], &grid());
        assert!((total(&c) - 8.0).abs() < 1e-4, "{}", total(&c));
        // Pixels cut by the hypotenuse are half covered.
        let img = dense(&c);
        assert!((img[3 * 10 + 6] - 0.5).abs() < 1e-5);
        // Hole (reversed ring) and overlapping union (non-zero).
        let outer = square(-4.0, -4.0, 4.0, 4.0);
        let mut hole = square(-1.5, -1.5, 1.5, 1.5);
        hole.reverse();
        let c = coverage_nonzero([outer.as_slice(), hole.as_slice()], &grid());
        assert!((total(&c) - (64.0 - 9.0)).abs() < 1e-4);
        let a = square(-4.0, -4.0, 1.0, 1.0);
        let b = square(-1.0, -1.0, 4.0, 4.0);
        let c = coverage_nonzero([a.as_slice(), b.as_slice()], &grid());
        assert!((total(&c) - 46.0).abs() < 1e-4);
    }

    #[test]
    fn clipped_to_the_screen() {
        let c = coverage_nonzero([square(-50.0, -0.5, 50.0, 0.5).as_slice()], &grid());
        assert!((total(&c) - 10.0).abs() < 1e-5);
        assert_eq!(
            c.row(4),
            &[Seg {
                start: 0,
                end: 10,
                value: 0.5
            }]
        );
        // Shapes entirely off screen.
        let c = coverage_nonzero([square(20.0, 0.0, 30.0, 1.0).as_slice()], &grid());
        assert!(c.is_empty());
    }

    #[test]
    fn matches_centre_sampling_on_whole_pixels() {
        let s = square(-3.0, -2.0, 2.0, 1.0);
        let c = coverage_nonzero([s.as_slice()], &grid());
        let spans = crate::fill_nonzero([s.as_slice()], &grid());
        assert_eq!(c, Coverage::from_spans(&spans));
    }

    #[test]
    fn merge_combines_rows() {
        let a = coverage_nonzero([square(-3.0, -3.0, 1.0, 1.0).as_slice()], &grid());
        let b = coverage_nonzero([square(-1.0, -1.0, 3.0, 3.0).as_slice()], &grid());
        let union = Coverage::merge(&[&a, &b], |v| v[0].max(v[1]));
        assert!((total(&union) - 28.0).abs() < 1e-5);
        let diff = Coverage::merge(&[&a, &b], |v| v[0] * (1.0 - v[1]));
        assert!((total(&diff) - 12.0).abs() < 1e-5);
    }
}
