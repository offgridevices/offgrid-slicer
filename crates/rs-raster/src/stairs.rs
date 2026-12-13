//! Stair-step anti-aliasing. It works on the centre-sampled black-and-white
//! layer rather than on measured coverage: every pixel on a stair step of an
//! edge gets a grey ramp along the length of that step, so a shallow slope
//! that the screen draws as long flat steps turns into a smooth gradient.
//!
//! Two separable passes:
//!
//! 1. Along rows. A pixel is on a step when it differs from the pixel above
//!    or below it. From there it walks left and right (up to `size` pixels)
//!    while the pixels still differ from the same neighbour, counting `L`
//!    and `R` including the first pixel that no longer does. With
//!    `n = min(size, L + R − 2)`, the result is the tent-weighted mean of the
//!    original row over `t ∈ [−n, n)`, each read clamped to the step plus
//!    one pixel either side (`t ∈ [−(L−1), R−1]`). Stored at 8 bits.
//! 2. Along columns, the same with left/right and up/down swapped, then
//!    merged with pass 1: below ½ the larger value wins, otherwise the
//!    smaller one. Then the grey offset (pixels above 0.1 only).
//!
//! Supports stay hard-edged unless asked otherwise: a support pixel keeps
//! its value, and a pixel whose walk meets a support keeps the pass input.
//! `size` is twice the chosen level.
//!
//! Only pixels near an edge can change, so the layer is worked on a few
//! rows at a time, straight from its spans: the work follows the length of
//! the outlines, not the area of the plate.

use crate::Spans;
use crate::grey::RunBuilder;

/// Which neighbour is compared with first: the previous row and the next
/// column. The other orders differ only on one-pixel-thin lines.
const ROW_FIRST: isize = -1;
const COL_FIRST: isize = 1;

/// Tent weights `1 − |t| / n` for `t ∈ [−n, n)`, for each `n` up to the
/// pass size, worked out as the pass would.
struct Tents {
    weights: Vec<Vec<f32>>,
    /// Per `n`, the sum a pass makes when every pixel it reads is lit:
    /// the weights added in the same order.
    full: Vec<f32>,
}

impl Tents {
    fn new(size: isize) -> Self {
        let weights: Vec<Vec<f32>> = (0..=size)
            .map(|n| {
                let nf = n as f32;
                (-n..n).map(|t| 1.0 - (t as f32 / nf).abs()).collect()
            })
            .collect();
        let full = weights
            .iter()
            .map(|w| w.iter().fold(0.0f32, |sum, &w| sum + w))
            .collect();
        Self { weights, full }
    }
}

/// One pass at a pixel, along a line through it: `at(t)` is the pixel `t`
/// steps along the line (0 or 1), `near(t)` and `far(t)` the pixels beside
/// that one on the side tried first and on the other side, and `sup(t)`
/// whether it is a support. `diffuse` is the pass input at the pixel.
/// Returns the new value (0–1) and whether the grey offset may apply
/// (not when a walk meets a support).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn walk(
    at: impl Fn(isize) -> u8,
    near: impl Fn(isize) -> u8,
    far: impl Fn(isize) -> u8,
    sup: impl Fn(isize) -> bool,
    size: isize,
    diffuse: f32,
    second: bool,
    tents: &Tents,
) -> (f32, bool) {
    if sup(0) {
        return (f32::from(at(0)), false);
    }
    let o = at(0);
    if o != near(0) {
        steps(&at, &near, &sup, size, diffuse, second, tents)
    } else if o != far(0) {
        steps(&at, &far, &sup, size, diffuse, second, tents)
    } else {
        (diffuse, true)
    }
}

/// The walk's mean over `n` pixels from their weighted `sum`, merged with
/// the pass input `diffuse` on the second pass.
#[inline(always)]
fn mean(sum: f32, n: isize, diffuse: f32, second: bool) -> f32 {
    let c = sum / n as f32;
    if !second {
        c
    } else if c < 0.5 {
        c.max(diffuse)
    } else {
        c.min(diffuse)
    }
}

/// [`walk`] once the pixel is known to differ from `side`: walk both ways
/// while the pixels still differ from theirs, then take the tent-weighted
/// mean of the line over the step.
#[inline(always)]
fn steps(
    at: &impl Fn(isize) -> u8,
    side: &impl Fn(isize) -> u8,
    sup: &impl Fn(isize) -> bool,
    size: isize,
    diffuse: f32,
    second: bool,
    tents: &Tents,
) -> (f32, bool) {
    let (mut l, mut r) = (0isize, 0isize);
    let (mut stop_l, mut stop_r) = (false, false);
    // Whether every pixel walked over has this one's value: those are the
    // pixels the mean reads.
    let o = at(0);
    let mut uniform = true;
    for t in 0..=size {
        if sup(-t) {
            return (diffuse, false);
        }
        if !stop_l {
            l += 1;
            let v = at(-t);
            uniform &= v == o;
            stop_l = v == side(-t);
        }
        if sup(t) {
            return (diffuse, false);
        }
        if !stop_r {
            r += 1;
            let v = at(t);
            uniform &= v == o;
            stop_r = v == side(t);
        }
        if stop_l && stop_r {
            break;
        }
    }
    let n = size.min(l + r - 2);
    if n <= 0 {
        return (diffuse, true);
    }
    let sum = if uniform {
        if o != 0 { tents.full[n as usize] } else { 0.0 }
    } else {
        // A pixel is 0 or 1, so adding weight × pixel adds exactly what
        // adding the weight of each lit pixel would.
        let mut sum = 0.0f32;
        for (t, &w) in (-n..n).zip(&tents.weights[n as usize]) {
            sum += w * f32::from(at(t.clamp(-(l - 1), r - 1)));
        }
        sum
    };
    (mean(sum, n, diffuse, second), true)
}

#[inline]
fn unorm8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A window of a span set: `[x0, x0 + w) × [y0, y0 + h)` of the screen.
#[derive(Clone, Copy)]
struct Frame {
    x0: u32,
    y0: u32,
    w: usize,
    h: usize,
}

impl Frame {
    /// Row `y`'s spans (window row) clipped to the window, in window
    /// columns, into `out`.
    fn row(&self, s: &Spans, y: usize, out: &mut Vec<(usize, usize)>) {
        out.clear();
        let x1 = self.x0 + self.w as u32;
        for &[a, b] in s.row(self.y0 + y as u32) {
            let (a, b) = (a.max(self.x0), b.min(x1));
            if a < b {
                out.push(((a - self.x0) as usize, (b - self.x0) as usize));
            }
        }
    }
}

/// The rows of a span set around the one being worked on, as 0/1 bytes, in
/// a ring of slots (window row `y` in slot `y mod slots`), each padded with
/// zero columns either side so reads near the window edge need no checks.
/// `focus` makes the rows within `reach + 1` of a row readable.
struct RowRing<'a> {
    spans: &'a Spans,
    f: Frame,
    mask: usize,
    /// Zero columns either side of each row.
    pad: usize,
    /// Bytes per slot: `pad + w + pad`.
    stride: usize,
    /// The slots, then one row of zeros for rows outside the window.
    data: Vec<u8>,
    /// The window row each slot holds (-1: none), and its spans.
    held: Vec<isize>,
    held_spans: Vec<Vec<(usize, usize)>>,
    /// The column ranges of each slot written as 1 (its spans where they
    /// may be read).
    written: Vec<Vec<(usize, usize)>>,
    /// Each focused row's offset in `data`, from `reach` rows above the
    /// focus row to `reach` below.
    offs: Vec<usize>,
    reach: isize,
}

impl<'a> RowRing<'a> {
    /// A ring for reading up to `reach` rows and columns either side of a
    /// pixel (plus one for its neighbours).
    fn new(spans: &'a Spans, f: Frame, reach: usize) -> Self {
        let slots = (2 * reach + 3).next_power_of_two();
        let pad = reach + 2;
        let stride = f.w + 2 * pad;
        Self {
            spans,
            f,
            mask: slots - 1,
            pad,
            stride,
            data: vec![0; (slots + 1) * stride],
            held: vec![-1; slots],
            held_spans: vec![Vec::new(); slots],
            written: vec![Vec::new(); slots],
            offs: Vec::with_capacity(2 * reach + 3),
            reach: reach as isize + 1,
        }
    }

    /// Hold window row `y` (rows outside the window read as 0 anyway): its
    /// spans, and its pixels as bytes in the columns of `reads` (where
    /// they may be read; 0 elsewhere).
    fn load(&mut self, y: isize, reads: &mut Zone<'_>) {
        if y < 0 || y >= self.f.h as isize {
            return;
        }
        let slot = y as usize & self.mask;
        let old = self.held[slot];
        if old == y {
            return;
        }
        let base = slot * self.stride + self.pad;
        let written = &mut self.written[slot];
        for &(a, b) in written.iter() {
            self.data[base + a..base + b].fill(0);
        }
        let held = &mut self.held_spans[slot];
        self.f.row(self.spans, y as usize, held);
        written.clear();
        let cols = reads.at(y as usize);
        let mut k = 0;
        for &(a, b) in held.iter() {
            while k < cols.len() && cols[k].1 <= a {
                k += 1;
            }
            let mut j = k;
            while j < cols.len() && cols[j].0 < b {
                let (s, e) = (a.max(cols[j].0), b.min(cols[j].1));
                if s < e {
                    written.push((s, e));
                    self.data[base + s..base + e].fill(1);
                }
                j += 1;
            }
        }
        self.held[slot] = y;
    }

    /// Window row `y`'s spans, once held (empty outside the window).
    fn spans(&self, y: isize) -> &[(usize, usize)] {
        if y < 0 || y >= self.f.h as isize {
            return &[];
        }
        let slot = y as usize & self.mask;
        debug_assert_eq!(self.held[slot], y);
        &self.held_spans[slot]
    }

    /// Hold the rows within `reach + 1` of window row `y` and make them
    /// directly readable.
    fn focus(&mut self, y: isize, reads: &mut Zone<'_>) {
        self.offs.clear();
        let zeros = self.held.len() * self.stride;
        for r in y - self.reach..=y + self.reach {
            self.load(r, reads);
            let off = if r < 0 || r >= self.f.h as isize {
                zeros
            } else {
                (r as usize & self.mask) * self.stride
            };
            self.offs.push(off);
        }
    }

    /// Focused row `dy` rows from the focus row, padded.
    #[inline]
    fn row(&self, dy: isize) -> &[u8] {
        let off = self.offs[(self.reach + dy) as usize];
        &self.data[off..off + self.stride]
    }
}

/// The layer and its supports near the row being worked on.
struct Near<'a> {
    o: RowRing<'a>,
    /// `None` when supports are anti-aliased too (or there are none).
    sup: Option<RowRing<'a>>,
}

impl Near<'_> {
    /// The focus row and the support mask's (if supports stay hard).
    #[inline]
    fn focus_rows(&self) -> (&[u8], Option<&[u8]>) {
        (self.o.row(0), self.sup.as_ref().map(|s| s.row(0)))
    }

    /// Pass 1 (along the row) over the step pixels `[a, b)` of the focus
    /// row, each pushed onto `out` at 8 bits. The same as [`walk`] at each
    /// pixel, with how far each step runs and whether the walk meets a
    /// support worked out once for the whole stretch.
    fn along_row(
        &self,
        (a, b): (usize, usize),
        size: isize,
        tents: &Tents,
        right: &mut Vec<Runs>,
        out: &mut Vec<(usize, u8)>,
    ) {
        let pad = self.o.pad;
        let (row, near, far) = (self.o.row(0), self.o.row(ROW_FIRST), self.o.row(-ROW_FIRST));
        let sup = self.sup.as_ref().map(|s| s.row(0));
        let sz = size as usize;
        let (pa, pb) = (a + pad, b + pad);
        if b - a < SHORT_STRETCH {
            // Too short to pay for counting runs: walk from each pixel.
            for p in pa..pb {
                let at = |t: isize| row[(p as isize + t) as usize];
                let near = |t: isize| near[(p as isize + t) as usize];
                let far = |t: isize| far[(p as isize + t) as usize];
                let src = f32::from(row[p]);
                let (v, ..) = match sup {
                    Some(sup) => {
                        let sup = |t: isize| sup[(p as isize + t) as usize] != 0;
                        walk(at, near, far, sup, size, src, false, tents)
                    }
                    None => walk(at, near, far, |_| false, size, src, false, tents),
                };
                keep(out, p - pad, row[p], unorm8(v));
            }
            return;
        }
        let differs = |side: &[u8], p: usize| row[p] != side[p];
        let is_sup = |p: usize| sup.is_some_and(|s| s[p] != 0);
        // Pixel `p`'s runs one way (`d` = ±1), counted afresh.
        let first = |p: usize, d: isize| {
            let at = |j: usize| (p as isize + d * j as isize) as usize;
            let run = |f: &dyn Fn(usize) -> bool| (1..=sz).take_while(|&j| f(at(j))).count();
            Runs {
                near: run(&|q| differs(near, q)),
                far: run(&|q| differs(far, q)),
                same: run(&|q| row[q] == row[p]),
                sup: (0..=sz).find(|&j| is_sup(at(j))).unwrap_or(sz + 1),
            }
        };
        // Pixel `p`'s runs from those of its neighbour `q` the same way.
        let next = |r: Runs, q: usize, p: usize| {
            let grow = |k: usize, on: bool| if on { (k + 1).min(sz) } else { 0 };
            Runs {
                near: grow(r.near, differs(near, q)),
                far: grow(r.far, differs(far, q)),
                same: grow(r.same, row[q] == row[p]),
                sup: if is_sup(p) {
                    0
                } else {
                    (r.sup + 1).min(sz + 1)
                },
            }
        };
        right.clear();
        right.resize(b - a, Runs::default());
        let mut k = first(pb - 1, 1);
        for p in (pa..pb).rev() {
            if p + 1 < pb {
                k = next(k, p + 1, p);
            }
            right[p - pa] = k;
        }
        let mut kl = first(pa, -1);
        for p in pa..pb {
            if p > pa {
                kl = next(kl, p - 1, p);
            }
            let kr = right[p - pa];
            let src = f32::from(row[p]);
            let sided = if is_sup(p) {
                None
            } else if differs(near, p) {
                Some((kl.near, kr.near))
            } else if differs(far, p) {
                Some((kl.far, kr.far))
            } else {
                None
            };
            let v = match sided {
                None => src,
                Some((sl, sr)) => {
                    // The walk reaches `l − 1` left and `r − 1` right, and
                    // looks for supports `reach` either side.
                    let (l, r) = ((sl + 2).min(sz + 1), (sr + 2).min(sz + 1));
                    let reach = sz.min(sl.max(sr) + 1);
                    let n = (l + r - 2).min(sz);
                    if kl.sup <= reach || kr.sup <= reach || n == 0 {
                        src
                    } else {
                        let sum = if kl.same + 1 >= l && kr.same + 1 >= r {
                            // Every pixel it averages is this one's value.
                            if row[p] != 0 { tents.full[n] } else { 0.0 }
                        } else {
                            let (l, r) = (l as isize, r as isize);
                            let mut sum = 0.0f32;
                            for (t, &w) in (-(n as isize)..n as isize).zip(&tents.weights[n]) {
                                let q = (p as isize + t.clamp(-(l - 1), r - 1)) as usize;
                                sum += w * f32::from(row[q]);
                            }
                            sum
                        };
                        sum / n as f32
                    }
                }
            };
            keep(out, p - pad, row[p], unorm8(v));
        }
    }

    /// Pass 2 at column `x` of the focus row: along the column.
    fn along_column(&self, x: usize, size: isize, diffuse: f32, tents: &Tents) -> (f32, bool) {
        let o = &self.o;
        let p = (o.pad + x) as isize;
        let px = |t: isize, dx: isize| o.data[o.offs[(o.reach + t) as usize] + (p + dx) as usize];
        let at = |t: isize| px(t, 0);
        let near = |t: isize| px(t, COL_FIRST);
        let far = |t: isize| px(t, -COL_FIRST);
        match &self.sup {
            Some(s) => {
                let sup = |t: isize| s.data[s.offs[(s.reach + t) as usize] + p as usize] != 0;
                walk(at, near, far, sup, size, diffuse, true, tents)
            }
            None => walk(at, near, far, |_| false, size, diffuse, true, tents),
        }
    }
}

/// Step stretches shorter than this are walked pixel by pixel.
const SHORT_STRETCH: usize = 4;

/// Keep pass 1's value `v` at column `x` unless it is the pixel's own (`o`,
/// 0 or 1): there it changes nothing, as pass 2 starts from the pixel when
/// pass 1 left none and the grey offset keeps 0 and 255.
fn keep(out: &mut Vec<(usize, u8)>, x: usize, o: u8, v: u8) {
    if v != o * 255 {
        out.push((x, v));
    }
}

/// From a pixel of a stretch, looking one way and counting from the next
/// pixel: how many still differ from the nearer and the farther side, and
/// have the pixel's value (each up to the pass size), and how far the
/// nearest support is (0: the pixel itself; up to the size + 1).
#[derive(Clone, Copy, Default)]
struct Runs {
    near: usize,
    far: usize,
    same: usize,
    sup: usize,
}

/// Columns where span list `a` differs from `b` or from `c`, as sorted,
/// disjoint, non-touching ranges, into `out`.
fn differ(
    a: &[(usize, usize)],
    b: &[(usize, usize)],
    c: &[(usize, usize)],
    out: &mut Vec<(usize, usize)>,
) {
    /// Whether list `l` covers `x` and where that next changes.
    fn at(l: &[(usize, usize)], i: &mut usize, x: usize) -> (bool, usize) {
        while *i < l.len() && l[*i].1 <= x {
            *i += 1;
        }
        match l.get(*i) {
            Some(&(s, e)) if s <= x => (true, e),
            Some(&(s, _)) => (false, s),
            None => (false, usize::MAX),
        }
    }
    out.clear();
    let (mut i, mut j, mut k) = (0, 0, 0);
    let mut x = 0;
    loop {
        let (va, na) = at(a, &mut i, x);
        let (vb, nb) = at(b, &mut j, x);
        let (vc, nc) = at(c, &mut k, x);
        if !(va || vb || vc) {
            // Outside all three, the same next span in each (a support
            // column, a wall) holds no difference: skip past it.
            let mut skipped = false;
            while let (Some(&sa), Some(&sb), Some(&sc)) = (a.get(i), b.get(j), c.get(k)) {
                if sa != sb || sa != sc {
                    break;
                }
                x = sa.1;
                (i, j, k) = (i + 1, j + 1, k + 1);
                skipped = true;
            }
            if skipped {
                continue;
            }
        }
        let next = na.min(nb).min(nc);
        if next == usize::MAX {
            break;
        }
        if va != vb || va != vc {
            match out.last_mut() {
                Some(last) if last.1 == x => last.1 = next,
                _ => out.push((x, next)),
            }
        }
        x = next;
    }
}

/// Where a pixel may change: per window row, the columns within `reach`
/// (rows and columns) of a pixel of `src`, as sorted, disjoint,
/// non-touching ranges. Worked out for [`ZONE_ROWS`] rows at a time (the
/// columns near `src` in any of them), so a row's zone may be a little
/// wider than it needs to be.
struct Zone<'a> {
    src: &'a Spans,
    f: Frame,
    /// Rows and columns.
    reach: (usize, usize),
    /// Window rows that hold any of `src`.
    rows: Option<(usize, usize)>,
    /// The block of rows `out` is for.
    block: usize,
    row: Vec<(usize, usize)>,
    out: Vec<(usize, usize)>,
}

/// Rows that share one [`Zone`].
const ZONE_ROWS: usize = 16;

impl<'a> Zone<'a> {
    fn new(src: &'a Spans, f: Frame, rows: usize, cols: usize) -> Self {
        let reach = (rows, cols);
        let rows = src.bounds().and_then(|(_, r0, _, r1)| {
            let lo = r0.max(f.y0);
            let hi = r1.min(f.y0 + f.h as u32);
            (lo < hi).then(|| ((lo - f.y0) as usize, (hi - f.y0) as usize))
        });
        Self {
            src,
            f,
            reach,
            rows,
            block: usize::MAX,
            row: Vec::new(),
            out: Vec::new(),
        }
    }

    /// The columns of window row `y` near `src`.
    fn at(&mut self, y: usize) -> &[(usize, usize)] {
        let block = y / ZONE_ROWS;
        if block == self.block {
            return &self.out;
        }
        self.block = block;
        self.out.clear();
        let Some((r0, r1)) = self.rows else {
            return &self.out;
        };
        let first = block * ZONE_ROWS;
        let (rows, cols) = self.reach;
        let lo = first.saturating_sub(rows).max(r0);
        let hi = (first + ZONE_ROWS + rows).min(r1);
        let w = self.f.w;
        for r in lo..hi {
            self.f.row(self.src, r, &mut self.row);
            for &(a, b) in &self.row {
                self.out.push((a.saturating_sub(cols), (b + cols).min(w)));
            }
        }
        self.out.sort_unstable();
        let mut n = 0;
        for i in 0..self.out.len() {
            let (a, b) = self.out[i];
            if n > 0 && a <= self.out[n - 1].1 {
                self.out[n - 1].1 = self.out[n - 1].1.max(b);
            } else {
                self.out[n] = (a, b);
                n += 1;
            }
        }
        self.out.truncate(n);
        &self.out
    }
}

/// [`differ`] inside the ranges of `zone` only (sorted, disjoint,
/// non-touching), into `out`; `part` is scratch.
fn differ_in(
    a: &[(usize, usize)],
    b: &[(usize, usize)],
    c: &[(usize, usize)],
    zone: &[(usize, usize)],
    out: &mut Vec<(usize, usize)>,
    part: &mut Vec<(usize, usize)>,
) {
    // The spans of `l` that reach into `[s, e)`.
    fn within(l: &[(usize, usize)], s: usize, e: usize) -> &[(usize, usize)] {
        let i = l.partition_point(|p| p.1 <= s);
        let j = i + l[i..].partition_point(|p| p.0 < e);
        &l[i..j]
    }
    out.clear();
    for &(s, e) in zone {
        differ(within(a, s, e), within(b, s, e), within(c, s, e), part);
        for &(x, y) in part.iter() {
            let (x, y) = (x.max(s), y.min(e));
            if x < y {
                out.push((x, y));
            }
        }
    }
}

/// Columns `x` (ascending) kept only inside `zone`.
fn keep_in(x: &mut Vec<usize>, zone: &[(usize, usize)]) {
    let mut k = 0;
    x.retain(|&x| {
        while k < zone.len() && zone[k].1 <= x {
            k += 1;
        }
        k < zone.len() && zone[k].0 <= x
    });
}

/// Columns where a row with spans `row` (window width `w`) differs from
/// its left or right neighbour, ascending.
fn row_edges(row: &[(usize, usize)], w: usize, out: &mut Vec<usize>) {
    out.clear();
    let mut push = |x: usize| {
        if out.last() != Some(&x) {
            out.push(x);
        }
    };
    for &(a, b) in row {
        if a > 0 {
            push(a - 1);
        }
        push(a);
        push(b - 1);
        if b < w {
            push(b);
        }
    }
}

/// Push columns `[from, to)` of a 0/1 row (lit where `row`'s spans are) as
/// black and white; `k` is the first span that may still matter.
fn push_plain(rb: &mut RunBuilder, row: &[(usize, usize)], k: &mut usize, from: usize, to: usize) {
    let mut x = from;
    while *k < row.len() && row[*k].1 <= x {
        *k += 1;
    }
    while x < to {
        match row.get(*k) {
            Some(&(a, b)) if a < to => {
                if a > x {
                    rb.push(0, (a - x) as u64);
                    x = a;
                }
                let e = b.min(to);
                rb.push(255, (e - x) as u64);
                x = e;
                if b <= to {
                    *k += 1;
                }
            }
            _ => {
                rb.push(0, (to - x) as u64);
                x = to;
            }
        }
    }
}

/// Render `main` (models, compensated) and `supports` with stair-step
/// anti-aliasing of the given level (2, 4, 8 or 16) and grey offset.
pub fn stair_layer(
    main: &Spans,
    supports: &Spans,
    level: u8,
    grey_offset_pct: u8,
    effects_on_supports: bool,
) -> RunBuilder {
    let (sw, sh) = (main.width, main.height);
    let all = main.combine(supports, |a, b| a || b);
    let Some((c0, r0, c1, r1)) = all.bounds() else {
        let mut rb = RunBuilder::new(sw);
        rb.finish(u64::from(sw) * u64::from(sh));
        return rb;
    };
    let size = isize::from(level) * 2;
    // Pixels further than `size + 1` from the content never change.
    let m = level as u32 * 2 + 2;
    let (x0, y0) = (c0.saturating_sub(m), r0.saturating_sub(m));
    let (x1, y1) = ((c1 + m).min(sw), (r1 + m).min(sh));
    let f = Frame {
        x0,
        y0,
        w: (x1 - x0) as usize,
        h: (y1 - y0) as usize,
    };
    let (w, h) = (f.w, f.h);
    // A pass reads at most `size` rows above and below the pixel.
    let reach = size as usize;
    let mut near = Near {
        o: RowRing::new(&all, f, reach),
        sup: (!effects_on_supports && supports.lit_pixels() > 0)
            .then(|| RowRing::new(supports, f, reach)),
    };
    let tents = Tents::new(size);
    let g = f32::from(grey_offset_pct.min(100)) / 100.0;
    let offset = |v: f32, apply: bool| {
        let mut v = v.clamp(0.0, 1.0);
        if apply && g > 0.0 {
            v = if v > 0.1 { v * (1.0 - g) + g } else { 0.0 };
        }
        unorm8(v)
    };
    // With hard supports only the model's pixels are smoothed: a pixel
    // changes only when a model pixel (not a support) lies within `size` of
    // it along its row or column, as each pass reads no further and stops
    // at a support. Elsewhere (most of a forest of supports) the row is
    // copied as it is.
    let src = if near.sup.is_some() { main } else { &all };
    let mut zone = Zone::new(src, f, reach + 1, reach + 1);
    // A row is read `reach` rows and columns around the pixels worked on,
    // which lie in the zones of the rows within `reach` of it.
    let mut reads = Zone::new(src, f, 2 * reach + 1 + ZONE_ROWS, 2 * reach + 1);
    let mut rb = RunBuilder::new(sw);
    rb.push(0, u64::from(y0) * u64::from(sw));
    let mut steps = Vec::new();
    let mut edges = Vec::new();
    let mut firsts: Vec<(usize, u8)> = Vec::new();
    let mut seconds: Vec<(usize, u8)> = Vec::new();
    let mut over: Vec<(usize, u8)> = Vec::new();
    let mut right = Vec::new();
    let mut plain_row = Vec::new();
    let mut part = Vec::new();
    for y in 0..h {
        let yi = y as isize;
        let around = zone.at(y);
        if around.is_empty() {
            rb.push(0, u64::from(x0));
            let mut k = 0;
            f.row(&all, y, &mut plain_row);
            push_plain(&mut rb, &plain_row, &mut k, 0, w);
            rb.push(0, u64::from(sw - x1));
            continue;
        }
        near.o.focus(yi, &mut reads);
        if let Some(s) = &mut near.sup {
            s.focus(yi, &mut reads);
        }
        let (up, row, down) = (near.o.spans(yi - 1), near.o.spans(yi), near.o.spans(yi + 1));
        // Pass 1 along rows, stored at 8 bits: the pixels on a step
        // (differing from the row above or below), left to right.
        firsts.clear();
        differ_in(row, up, down, around, &mut steps, &mut part);
        for &stretch in &steps {
            near.along_row(stretch, size, &tents, &mut right, &mut firsts);
        }
        let (focus, focus_sup) = near.focus_rows();
        let pad = near.o.pad;
        // Pass 2 along columns, merged with pass 1, then the grey offset
        // (support pixels keep their value without it).
        seconds.clear();
        row_edges(row, w, &mut edges);
        keep_in(&mut edges, around);
        let mut k = 0;
        for &x in &edges {
            while k < firsts.len() && firsts[k].0 < x {
                k += 1;
            }
            let first = firsts.get(k).filter(|f| f.0 == x).map(|f| f.1);
            let plain = focus[pad + x] * 255;
            // A support pixel's pass 2 is its own value, without the offset.
            let v = if focus_sup.is_some_and(|s| s[pad + x] != 0) {
                plain
            } else {
                let diffuse = f32::from(first.unwrap_or(plain)) / 255.0;
                let (v, apply) = near.along_column(x, size, diffuse, &tents);
                offset(v, apply)
            };
            // Where pass 1 left nothing, the plain pixel needs no writing.
            if first.is_some() || v != plain {
                seconds.push((x, v));
            }
        }
        // Pass 1's pixels, then pass 2's in their place where both are.
        over.clear();
        let (mut i, mut j) = (0, 0);
        while i < firsts.len() || j < seconds.len() {
            let fx = firsts.get(i).map_or(usize::MAX, |f| f.0);
            let sx = seconds.get(j).map_or(usize::MAX, |s| s.0);
            if sx <= fx {
                over.push(seconds[j]);
                j += 1;
                i += usize::from(sx == fx);
            } else {
                let (x, f) = firsts[i];
                over.push((
                    x,
                    if focus_sup.is_some_and(|s| s[pad + x] != 0) {
                        f
                    } else {
                        offset(f32::from(f) / 255.0, true)
                    },
                ));
                i += 1;
            }
        }
        // The row: black left of the window, the original pixels with
        // the step pixels written over them, black to its right.
        rb.push(0, u64::from(x0));
        let (mut x, mut k) = (0, 0);
        for &(ox, v) in &over {
            push_plain(&mut rb, row, &mut k, x, ox);
            rb.push(v, 1);
            x = ox + 1;
        }
        push_plain(&mut rb, row, &mut k, x, w);
        rb.push(0, u64::from(sw - x1));
    }
    rb.finish(u64::from(sw) * u64::from(sh));
    rb
}

/// The first, dense implementation (a whole-window image per layer), kept
/// to check the one above against it pixel for pixel.
#[cfg(test)]
mod dense {
    use super::{COL_FIRST, ROW_FIRST, unorm8};
    use crate::Spans;
    use crate::grey::RunBuilder;

    /// What the passes read, in window coordinates: the layer's pixels (0 or
    /// 1) and whether a pixel is a support, both 0 / false outside the window.
    trait Pixels {
        fn o(&self, x: isize, y: isize) -> u8;
        fn sup(&self, x: isize, y: isize) -> bool;
    }

    /// One pass at pixel `(x, y)`. `(ax, ay)` is the walking axis, `(cx, cy)`
    /// the cross axis (first neighbour tried). `diffuse` is the pass input at
    /// this pixel. Returns the new value (0–1) and whether the grey offset may
    /// apply (not when a walk meets a support).
    #[allow(clippy::too_many_arguments)]
    fn pass_pixel(
        win: &impl Pixels,
        x: isize,
        y: isize,
        (ax, ay): (isize, isize),
        (cx, cy): (isize, isize),
        size: isize,
        diffuse: f32,
        second: bool,
    ) -> (f32, bool) {
        if win.sup(x, y) {
            return (f32::from(win.o(x, y)), false);
        }
        let o = win.o(x, y);
        let d = if o != win.o(x + cx, y + cy) {
            1
        } else if o != win.o(x - cx, y - cy) {
            -1
        } else {
            return (diffuse, true);
        };
        let (dx, dy) = (cx * d, cy * d);
        let (mut l, mut r) = (0isize, 0isize);
        let (mut stop_l, mut stop_r) = (false, false);
        for t in 0..=size {
            let (lx, ly) = (x - ax * t, y - ay * t);
            if win.sup(lx, ly) {
                return (diffuse, false);
            }
            if !stop_l {
                l += 1;
                stop_l = win.o(lx, ly) == win.o(lx + dx, ly + dy);
            }
            let (rx, ry) = (x + ax * t, y + ay * t);
            if win.sup(rx, ry) {
                return (diffuse, false);
            }
            if !stop_r {
                r += 1;
                stop_r = win.o(rx, ry) == win.o(rx + dx, ry + dy);
            }
            if stop_l && stop_r {
                break;
            }
        }
        let n = size.min(l + r - 2);
        if n <= 0 {
            return (diffuse, true);
        }
        let nf = n as f32;
        let mut sum = 0.0f32;
        for t in -n..n {
            let k = t.clamp(-(l - 1), r - 1);
            if win.o(x + ax * k, y + ay * k) != 0 {
                sum += 1.0 - (t as f32 / nf).abs();
            }
        }
        let mut c = sum / nf;
        if second {
            c = if c < 0.5 {
                c.max(diffuse)
            } else {
                c.min(diffuse)
            };
        }
        (c, true)
    }

    /// Dense 0/1 window of the layer with a support mask.
    struct Window {
        w: usize,
        h: usize,
        /// Original values, 0 or 1.
        o: Vec<u8>,
        /// Support pixels (empty when effects apply to supports too).
        sup: Vec<bool>,
    }

    impl Pixels for Window {
        #[inline]
        fn o(&self, x: isize, y: isize) -> u8 {
            if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
                0
            } else {
                self.o[y as usize * self.w + x as usize]
            }
        }

        #[inline]
        fn sup(&self, x: isize, y: isize) -> bool {
            !self.sup.is_empty()
                && x >= 0
                && y >= 0
                && x < self.w as isize
                && y < self.h as isize
                && self.sup[y as usize * self.w + x as usize]
        }
    }

    /// Calls `f(x)` for each `x` where `row` differs from `a` or `b`, skipping
    /// eight equal pixels at a time.
    fn each_step(row: &[u8], a: &[u8], b: &[u8], mut f: impl FnMut(usize)) {
        let word =
            |s: &[u8], k: usize| u64::from_ne_bytes(s[k..k + 8].try_into().expect("8 bytes"));
        let full = row.len() / 8 * 8;
        for k in (0..full).step_by(8) {
            let r = word(row, k);
            if r ^ word(a, k) | r ^ word(b, k) != 0 {
                (k..k + 8)
                    .filter(|&x| row[x] != a[x] || row[x] != b[x])
                    .for_each(&mut f);
            }
        }
        (full..row.len())
            .filter(|&x| row[x] != a[x] || row[x] != b[x])
            .for_each(f);
    }

    /// Render `main` (models, compensated) and `supports` with stair-step
    /// anti-aliasing of the given level (2, 4, 8 or 16) and grey offset.
    pub(super) fn stair_layer(
        main: &Spans,
        supports: &Spans,
        level: u8,
        grey_offset_pct: u8,
        effects_on_supports: bool,
    ) -> RunBuilder {
        let (sw, sh) = (main.width, main.height);
        let all = main.combine(supports, |a, b| a || b);
        let Some((c0, r0, c1, r1)) = all.bounds() else {
            let mut rb = RunBuilder::new(sw);
            rb.finish(u64::from(sw) * u64::from(sh));
            return rb;
        };
        let size = isize::from(level) * 2;
        // Pixels further than `size + 1` from the content never change.
        let m = level as u32 * 2 + 2;
        let (x0, y0) = (c0.saturating_sub(m), r0.saturating_sub(m));
        let (x1, y1) = ((c1 + m).min(sw), (r1 + m).min(sh));
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let paint = |s: &Spans, out: &mut Vec<u8>| {
            for y in 0..h {
                for &[a, b] in s.row(y0 + y as u32) {
                    let (a, b) = (a.max(x0), b.min(x1));
                    if a < b {
                        out[y * w + (a - x0) as usize..y * w + (b - x0) as usize].fill(1);
                    }
                }
            }
        };
        let mut o = vec![0u8; w * h];
        paint(&all, &mut o);
        let sup = if effects_on_supports || supports.lit_pixels() == 0 {
            Vec::new()
        } else {
            let mut v = vec![0u8; w * h];
            paint(supports, &mut v);
            v.into_iter().map(|p| p != 0).collect()
        };
        let win = Window { w, h, o, sup };
        // Only a pixel on a step (differing from a neighbour across the walk)
        // can change; every other one keeps its value, so the layer is the
        // original one with the step pixels written over it.
        let zero = vec![0u8; w];
        let (mut left, mut right) = (vec![0u8; w], vec![0u8; w]);
        // Pass 1 along rows, stored at 8 bits: per row, (x, value) of its
        // step pixels, left to right.
        let first: Vec<Vec<(usize, u8)>> = (0..h)
            .map(|y| {
                let row = &win.o[y * w..(y + 1) * w];
                let up = if y > 0 {
                    &win.o[(y - 1) * w..y * w]
                } else {
                    &zero[..]
                };
                let down = if y + 1 < h {
                    &win.o[(y + 1) * w..(y + 2) * w]
                } else {
                    &zero[..]
                };
                let mut out = Vec::new();
                each_step(row, up, down, |x| {
                    let src = f32::from(row[x]);
                    let at = (x as isize, y as isize);
                    let (v, _) =
                        pass_pixel(&win, at.0, at.1, (1, 0), (0, ROW_FIRST), size, src, false);
                    out.push((x, unorm8(v)));
                });
                out
            })
            .collect();
        // Pass 2 along columns, merged with pass 1, then the grey offset
        // (support pixels keep their value without it).
        let g = f32::from(grey_offset_pct.min(100)) / 100.0;
        let offset = |v: f32, apply: bool| {
            let mut v = v.clamp(0.0, 1.0);
            if apply && g > 0.0 {
                v = if v > 0.1 { v * (1.0 - g) + g } else { 0.0 };
            }
            unorm8(v)
        };
        let mut rb = RunBuilder::new(sw);
        rb.push(0, u64::from(y0) * u64::from(sw));
        let mut over: Vec<(usize, u8)> = Vec::new();
        for (y, firsts) in first.iter().enumerate() {
            let row = &win.o[y * w..(y + 1) * w];
            left[1..].copy_from_slice(&row[..w - 1]);
            right[..w - 1].copy_from_slice(&row[1..]);
            // Pass 1's pixels, then pass 2's in their place where both are.
            over.clear();
            let mut k = 0;
            let at_first = |k: &mut usize, x: usize| {
                while *k < firsts.len() && firsts[*k].0 < x {
                    *k += 1;
                }
                firsts.get(*k).filter(|f| f.0 == x).map(|f| f.1)
            };
            let mut seconds = Vec::new();
            each_step(row, &left, &right, |x| {
                let f = at_first(&mut k, x).unwrap_or(row[x] * 255);
                let diffuse = f32::from(f) / 255.0;
                let at = (x as isize, y as isize);
                let (v, apply) = pass_pixel(
                    &win,
                    at.0,
                    at.1,
                    (0, 1),
                    (COL_FIRST, 0),
                    size,
                    diffuse,
                    true,
                );
                seconds.push((x, offset(v, apply)));
            });
            let (mut i, mut j) = (0, 0);
            while i < firsts.len() || j < seconds.len() {
                let fx = firsts.get(i).map_or(usize::MAX, |f| f.0);
                let sx = seconds.get(j).map_or(usize::MAX, |s| s.0);
                if sx <= fx {
                    over.push(seconds[j]);
                    j += 1;
                    i += usize::from(sx == fx);
                } else {
                    let (x, f) = firsts[i];
                    let support = win.sup.get(y * w + x).copied().unwrap_or(false);
                    over.push((
                        x,
                        if support {
                            f
                        } else {
                            offset(f32::from(f) / 255.0, true)
                        },
                    ));
                    i += 1;
                }
            }
            // The row: black left of the window, the original pixels with
            // the step pixels written over them, black to its right.
            rb.push(0, u64::from(x0));
            let mut x = 0;
            for &(ox, v) in &over {
                push_row(&mut rb, &row[x..ox]);
                rb.push(v, 1);
                x = ox + 1;
            }
            push_row(&mut rb, &row[x..]);
            rb.push(0, u64::from(sw - x1));
        }
        rb.finish(u64::from(sw) * u64::from(sh));
        rb
    }

    /// Runs of 0/1 pixels, as black and white.
    fn push_row(rb: &mut RunBuilder, row: &[u8]) {
        let mut x = 0;
        while x < row.len() {
            let v = row[x];
            let n = row[x..]
                .iter()
                .position(|&p| p != v)
                .unwrap_or(row.len() - x);
            rb.push(v * 255, n as u64);
            x += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(w: u32, h: u32, lit: impl Fn(u32, u32) -> bool) -> Spans {
        let mut s = Spans::empty(w, h);
        for y in 0..h {
            let mut x = 0;
            while x < w {
                if lit(x, y) {
                    let a = x;
                    while x < w && lit(x, y) {
                        x += 1;
                    }
                    s.spans.push([a, x]);
                } else {
                    x += 1;
                }
            }
            s.row_start[y as usize + 1] = s.spans.len() as u32;
        }
        s
    }

    /// `differ` against a pixel-by-pixel comparison, on rows that are often
    /// the same span for span (as support columns and walls are).
    #[test]
    fn differ_matches_a_pixel_comparison() {
        let mut seed = 5u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let w = 64usize;
        let mut out = Vec::new();
        for _ in 0..3000 {
            let base: Vec<bool> = (0..w).map(|_| next(3) == 0).collect();
            let mut rows = [base.clone(), base.clone(), base];
            for row in &mut rows {
                for _ in 0..next(3) {
                    let x = next(w as u64) as usize;
                    row[x] = !row[x];
                }
            }
            let spans: Vec<Vec<(usize, usize)>> = rows
                .iter()
                .map(|r| {
                    let mut v: Vec<(usize, usize)> = Vec::new();
                    for (x, &on) in r.iter().enumerate() {
                        match v.last_mut() {
                            Some(last) if on && last.1 == x => last.1 = x + 1,
                            _ if on => v.push((x, x + 1)),
                            _ => {}
                        }
                    }
                    v
                })
                .collect();
            differ(&spans[0], &spans[1], &spans[2], &mut out);
            let mut want: Vec<(usize, usize)> = Vec::new();
            for x in 0..w {
                if rows[0][x] != rows[1][x] || rows[0][x] != rows[2][x] {
                    match want.last_mut() {
                        Some(last) if last.1 == x => last.1 = x + 1,
                        _ => want.push((x, x + 1)),
                    }
                }
            }
            assert_eq!(out, want, "rows {rows:?}");
        }
    }

    /// Straight steps down columns (bars of different lengths side by side,
    /// supports at and near their ends) against the dense rendering.
    #[test]
    fn matches_the_dense_rendering_on_bars() {
        let mut seed = 13u64;
        let mut next = |n: u32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32 % n
        };
        for case in 0..1500 {
            let (w, h) = (20 + next(12), 30 + next(40));
            let bar = |next: &mut dyn FnMut(u32) -> u32, long: u32| {
                let (x, y) = (next(w), next(h));
                (x, x + 1 + next(4), y, y + 1 + next(long))
            };
            let bars: Vec<_> = (0..1 + next(5)).map(|_| bar(&mut next, h)).collect();
            let sups: Vec<_> = (0..next(4))
                .map(|_| {
                    // Often right at a bar's end or beside it.
                    let (x0, x1, y0, y1) = bars[next(bars.len() as u32) as usize];
                    let x = [x0, x1, x0.saturating_sub(1), x0 + next(x1 - x0)][next(4) as usize];
                    let y = [y0, y1, y1.saturating_sub(1), y0 + next(y1 - y0)][next(4) as usize];
                    (x, x + 1 + next(2), y, y + 1 + next(3))
                })
                .collect();
            let inside = |r: &[(u32, u32, u32, u32)], x: u32, y: u32| {
                r.iter()
                    .any(|&(x0, x1, y0, y1)| (x0..x1).contains(&x) && (y0..y1).contains(&y))
            };
            let main = spans(w, h, |x, y| inside(&bars, x, y));
            let sup = spans(w, h, |x, y| inside(&sups, x, y));
            let level = 1 + (case % 4) as u8;
            let a = stair_layer(&main, &sup, level, 20, case % 2 == 0);
            let b = dense::stair_layer(&main, &sup, level, 20, case % 2 == 0);
            assert_eq!(a.runs, b.runs, "case {case}");
        }
    }

    /// Not a check: times one large layer (big shapes and a forest of
    /// support circles), `cargo test --release -p rs-raster stair_speed
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn stair_speed() {
        let (w, h) = (7000u32, 3600u32);
        let mut seed = 21u64;
        let main = random_spans(&mut seed, w, h, 8);
        let grid = crate::PixelGrid::centered(w, h, f64::from(w), f64::from(h), false, false);
        let circles: Vec<Vec<[f64; 2]>> = (0..60)
            .flat_map(|i| (0..30).map(move |j| (i, j)))
            .map(|(i, j)| {
                let (cx, cy) = (
                    -3400.0 + 113.0 * f64::from(i),
                    -1750.0 + 117.0 * f64::from(j),
                );
                (0..24)
                    .map(|k| {
                        let a = f64::from(k) / 24.0 * std::f64::consts::TAU;
                        [cx + 5.5 * a.cos(), cy + 5.5 * a.sin()]
                    })
                    .collect()
            })
            .collect();
        let sup = crate::fill_nonzero(circles.iter().map(Vec::as_slice), &grid);
        let mut best = std::time::Duration::MAX;
        let mut lit = 0;
        let rounds = std::env::var("STAIR_ROUNDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5);
        for _ in 0..rounds {
            let t = std::time::Instant::now();
            let rb = stair_layer(&main, &sup, 4, 20, false);
            best = best.min(t.elapsed());
            lit = rb.lit;
        }
        eprintln!(
            "stair_speed: best {best:?}, lit {lit}, main {} sup {}",
            main.lit_pixels(),
            sup.lit_pixels()
        );
    }

    fn pixels(rb: &RunBuilder, w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h) as usize);
        for &(val, n) in &rb.runs {
            v.extend(std::iter::repeat_n(val, n as usize));
        }
        assert_eq!(v.len(), (w * h) as usize);
        v
    }

    #[test]
    fn straight_edges_stay_sharp_away_from_corners() {
        let inside = |x: u32, y: u32| (10..50).contains(&x) && (10..50).contains(&y);
        let s = spans(60, 60, inside);
        let none = Spans::empty(60, 60);
        let px = pixels(&stair_layer(&s, &none, 8, 0, false), 60, 60);
        // More than 16 pixels from a corner nothing changes; at a corner
        // the edge ramps like the end of a step.
        for y in 0..60u32 {
            for x in 0..60u32 {
                let near_corner = [10u32, 49].iter().any(|&cx| x.abs_diff(cx) < 17)
                    && [10u32, 49].iter().any(|&cy| y.abs_diff(cy) < 17);
                if !near_corner {
                    let want = if inside(x, y) { 255 } else { 0 };
                    assert_eq!(px[(y * 60 + x) as usize], want, "({x}, {y})");
                }
            }
        }
        assert_eq!(px[(10 * 60 + 10) as usize], 135);
        assert_eq!(px[(30 * 60 + 30) as usize], 255);
    }

    #[test]
    fn a_shallow_step_becomes_a_ramp() {
        // Lit below a line that drops one row every 8 columns.
        let (w, h) = (64u32, 32u32);
        let s = spans(w, h, |x, y| y >= 12 + x / 8);
        let none = Spans::empty(w, h);
        let px = pixels(&stair_layer(&s, &none, 8, 0, false), w, h);
        // Along a step the lit row ramps down and the dark row ramps up.
        let row = |y: u32| -> Vec<u8> { (16..24).map(|x| px[(y * w + x) as usize]).collect() };
        let lit = row(14); // lit for x < 24 (y ≥ 12 + 2)
        let dark = row(13);
        assert!(lit.windows(2).all(|p| p[0] >= p[1]), "{lit:?}");
        assert!(dark.windows(2).all(|p| p[0] >= p[1]), "{dark:?}");
        assert!(lit[0] > 200 && lit[7] < 160, "{lit:?}");
        assert!(dark[0] > 60 && dark[7] < 20, "{dark:?}");
        // Area roughly kept.
        let before = s.lit_pixels() as f64;
        let after: f64 = px.iter().map(|&v| f64::from(v) / 255.0).sum();
        assert!((after - before).abs() / before < 0.03, "{before} → {after}");
    }

    #[test]
    fn supports_stay_hard() {
        let (w, h) = (64u32, 32u32);
        let none = Spans::empty(w, h);
        let sup = spans(w, h, |x, y| y >= 12 + x / 8);
        let px = pixels(&stair_layer(&none, &sup, 8, 20, false), w, h);
        assert!(px.iter().all(|&v| v == 0 || v == 255));
        let soft = pixels(&stair_layer(&none, &sup, 8, 20, true), w, h);
        assert!(soft.iter().any(|&v| v != 0 && v != 255));
    }

    /// Random polygons (some off the screen's edges) as spans.
    fn random_spans(seed: &mut u64, w: u32, h: u32, shapes: usize) -> Spans {
        let mut rnd = |lo: f64, hi: f64| {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            lo + (hi - lo) * ((*seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let grid = crate::PixelGrid::centered(w, h, f64::from(w), f64::from(h), false, false);
        let (hw, hh) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let rings: Vec<Vec<[f64; 2]>> = (0..shapes)
            .map(|_| {
                let (cx, cy) = (rnd(-hw - 5.0, hw + 5.0), rnd(-hh - 5.0, hh + 5.0));
                let n = 3 + (rnd(0.0, 9.0) as usize);
                let r = rnd(1.0, hw * 0.6);
                let turn = if rnd(0.0, 1.0) < 0.3 { -1.0 } else { 1.0 };
                (0..n)
                    .map(|k| {
                        let a = turn * k as f64 / n as f64 * std::f64::consts::TAU;
                        let rr = r * rnd(0.3, 1.0);
                        [cx + rr * a.cos(), cy + rr * a.sin()]
                    })
                    .collect()
            })
            .collect();
        crate::fill_nonzero(rings.iter().map(Vec::as_slice), &grid)
    }

    /// Random boxes square to the pixels, thin bars and long, shallow
    /// slopes: straight steps longer than a pass reaches.
    fn random_boxes(seed: &mut u64, w: u32, h: u32, shapes: usize) -> Spans {
        let mut rnd = |lo: f64, hi: f64| {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            lo + (hi - lo) * ((*seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let grid = crate::PixelGrid::centered(w, h, f64::from(w), f64::from(h), false, false);
        let (hw, hh) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let rings: Vec<Vec<[f64; 2]>> = (0..shapes)
            .map(|_| {
                let (x0, y0) = (rnd(-hw - 3.0, hw), rnd(-hh - 3.0, hh));
                // Whole, half or any pixel sizes; bars one to three wide.
                let snap = |v: f64, kind: f64| {
                    if kind < 0.4 {
                        v.round()
                    } else if kind < 0.6 {
                        v.round() + 0.5
                    } else {
                        v
                    }
                };
                let kind = rnd(0.0, 1.0);
                let (bw, bh) = if rnd(0.0, 1.0) < 0.3 {
                    (rnd(1.0, 3.0), rnd(10.0, hh * 2.0))
                } else {
                    (rnd(3.0, hw * 1.5), rnd(1.0, hh))
                };
                let (bw, bh) = if rnd(0.0, 1.0) < 0.5 {
                    (bw, bh)
                } else {
                    (bh, bw)
                };
                let (x0, y0) = (snap(x0, kind), snap(y0, kind));
                let (x1, y1) = (snap(x0 + bw, kind), snap(y0 + bh, kind));
                // A shallow slope along the top on some.
                let lean = if rnd(0.0, 1.0) < 0.4 {
                    rnd(-0.25, 0.25) * (x1 - x0)
                } else {
                    0.0
                };
                vec![[x0, y0], [x1, y0], [x1, y1 + lean], [x0, y1]]
            })
            .collect();
        crate::fill_nonzero(rings.iter().map(Vec::as_slice), &grid)
    }

    /// The same on boxes, bars and shallow slopes, with box supports
    /// beside and over them.
    #[test]
    fn matches_the_dense_rendering_on_boxes() {
        let mut seed = 11u64;
        for case in 0..300 {
            let (w, h) = (50 + (case % 6) as u32 * 31, 40 + (case % 4) as u32 * 27);
            let main = random_boxes(&mut seed, w, h, 1 + case % 6);
            let sup = if case % 4 == 0 {
                Spans::empty(w, h)
            } else {
                random_boxes(&mut seed, w, h, case % 5)
            };
            let level = [2u8, 4, 8, 16][case % 4];
            let offset = [0u8, 20, 100][case % 3];
            let soft = case % 5 < 2;
            let a = stair_layer(&main, &sup, level, offset, soft);
            let b = dense::stair_layer(&main, &sup, level, offset, soft);
            assert_eq!(a.runs, b.runs, "case {case}");
            assert_eq!((a.lit, a.bounds), (b.lit, b.bounds), "case {case}");
        }
    }

    /// A forest of small supports, some far from the models and some
    /// against or inside them, on a plate large enough for most of it to be
    /// away from the models: the same as the dense rendering, at every
    /// level, with and without a grey offset and anti-aliased supports.
    #[test]
    fn matches_the_dense_rendering_in_a_forest_of_supports() {
        let mut seed = 5u64;
        for case in 0..48 {
            let (w, h) = (300 + (case % 3) as u32 * 70, 220 + (case % 4) as u32 * 40);
            let main = random_spans(&mut seed, w / 3, h / 3, 1 + case % 3);
            // The models in one part of the plate.
            let main = {
                let mut m = Spans::empty(w, h);
                m.row_start.clear();
                m.row_start.push(0);
                let (dx, dy) = ((case % 2) as u32 * w / 2, (case % 3) as u32 * h / 4);
                for r in 0..h {
                    if r >= dy && r - dy < main.height {
                        for &[a, b] in main.row(r - dy) {
                            m.spans.push([a + dx, b + dx]);
                        }
                    }
                    m.row_start.push(m.spans.len() as u32);
                }
                m
            };
            let mut rnd = |n: u32| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (seed >> 33) as u32 % n
            };
            let discs: Vec<(u32, u32, u32)> =
                (0..60).map(|_| (rnd(w), rnd(h), 1 + rnd(5))).collect();
            let sup = spans(w, h, |x, y| {
                discs.iter().any(|&(cx, cy, r)| {
                    let (dx, dy) = (x.abs_diff(cx), y.abs_diff(cy));
                    dx * dx + dy * dy <= r * r
                })
            });
            let level = [2u8, 4, 8, 16][case % 4];
            let offset = [0u8, 20, 100][case % 3];
            let soft = case % 5 == 0;
            let a = stair_layer(&main, &sup, level, offset, soft);
            let b = dense::stair_layer(&main, &sup, level, offset, soft);
            assert_eq!(a.runs, b.runs, "case {case}");
            assert_eq!((a.lit, a.bounds), (b.lit, b.bounds), "case {case}");
        }
    }

    /// The edge-only rendering matches the dense one pixel for pixel, run
    /// for run, on random shapes and supports, at every level, with and
    /// without a grey offset and anti-aliased supports.
    #[test]
    fn matches_the_dense_rendering() {
        let mut seed = 7u64;
        for case in 0..240 {
            let (w, h) = (40 + (case % 7) as u32 * 23, 30 + (case % 5) as u32 * 19);
            let main = random_spans(&mut seed, w, h, 1 + case % 4);
            let sup = if case % 3 == 0 {
                Spans::empty(w, h)
            } else {
                random_spans(&mut seed, w, h, case % 5)
            };
            let level = [2u8, 4, 8, 16][case % 4];
            let offset = [0u8, 20, 100][case % 3];
            let soft = case % 2 == 0;
            let a = stair_layer(&main, &sup, level, offset, soft);
            let b = dense::stair_layer(&main, &sup, level, offset, soft);
            assert_eq!(a.runs, b.runs, "case {case}");
            assert_eq!((a.lit, a.bounds), (b.lit, b.bounds), "case {case}");
        }
    }
}
