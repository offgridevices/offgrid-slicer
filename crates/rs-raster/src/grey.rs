//! Grey layer images: a dense window of the screen, blur, the grey mapping
//! (anti-aliasing steps, grey offset) and conversion to row-major runs.

use crate::coverage::Coverage;

/// A rectangular window of the screen, one byte per pixel, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GreyImage {
    /// Window origin on the screen (column, row).
    pub x0: u32,
    pub y0: u32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl GreyImage {
    pub fn new(x0: u32, y0: u32, width: u32, height: u32) -> Self {
        Self {
            x0,
            y0,
            width,
            height,
            data: vec![0; width as usize * height as usize],
        }
    }

    /// Write `coverage` (clipped to the window) as `map(value)`.
    pub fn draw(&mut self, coverage: &Coverage, map: impl Fn(f32) -> u8) {
        let (x0, x1) = (self.x0, self.x0 + self.width);
        for r in self.y0..(self.y0 + self.height).min(coverage.height) {
            let base = (r - self.y0) as usize * self.width as usize;
            for s in coverage.row(r) {
                let (a, b) = (s.start.max(x0), s.end.min(x1));
                if a < b {
                    let v = map(s.value);
                    self.data[base + (a - x0) as usize..base + (b - x0) as usize].fill(v);
                }
            }
        }
    }

    /// Paint `coverage` white over the image, weighted by coverage.
    pub fn paint_over(&mut self, coverage: &Coverage) {
        let (x0, x1) = (self.x0, self.x0 + self.width);
        for r in self.y0..(self.y0 + self.height).min(coverage.height) {
            let base = (r - self.y0) as usize * self.width as usize;
            for s in coverage.row(r) {
                let (a, b) = (s.start.max(x0), s.end.min(x1));
                let px = &mut self.data[base + (a.min(b) - x0) as usize..base + (b - x0) as usize];
                if s.value >= 1.0 {
                    px.fill(255);
                } else {
                    for p in px {
                        let v = f32::from(*p) / 255.0;
                        *p = to_u8(v + (1.0 - v) * s.value);
                    }
                }
            }
        }
    }

    /// Blur with a separable tent of radius `r` pixels: pixel `k` away
    /// gets the tent's area over `[k − ½, k + ½]` (for `r = 2`: 0.4375 at
    /// the centre, 0.25 one pixel out, 0.03125 two out). X pass, then
    /// Y pass, each rounded to 8 bits; outside the window counts as black.
    pub fn blur(&mut self, r: u32) {
        if r == 0 || self.data.is_empty() {
            return;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let k = tent_weights(r);
        let mut tmp = vec![0u8; w];
        for row in self.data.chunks_exact_mut(w) {
            convolve_row(row, &mut tmp, &k);
            row.copy_from_slice(&tmp);
        }
        let mut out = vec![0u8; w * h];
        convolve_columns(&self.data, &mut out, w, h, &k);
        self.data = out;
    }

    /// Apply `map` to every pixel.
    pub fn map(&mut self, map: impl Fn(u8) -> u8) {
        let mut lut = [0u8; 256];
        for (i, v) in lut.iter_mut().enumerate() {
            *v = map(i as u8);
        }
        for p in &mut self.data {
            *p = lut[*p as usize];
        }
    }

    /// Row-major runs of the whole `screen_w × screen_h` screen (black
    /// outside the window).
    pub fn runs(&self, screen_w: u32, screen_h: u32) -> RunBuilder {
        let mut rb = RunBuilder::new(screen_w);
        rb.push(0, u64::from(self.y0) * u64::from(screen_w));
        let rows = self.data.chunks_exact(self.width.max(1) as usize);
        for row in rows.take(if self.width == 0 {
            0
        } else {
            self.height as usize
        }) {
            rb.push(0, u64::from(self.x0));
            let mut x = 0;
            while x < row.len() {
                let v = row[x];
                let run = row[x..]
                    .iter()
                    .position(|&p| p != v)
                    .unwrap_or(row.len() - x);
                rb.push(v, run as u64);
                x += run;
            }
            rb.push(0, u64::from(screen_w - self.x0 - self.width));
        }
        rb.finish(u64::from(screen_w) * u64::from(screen_h));
        rb
    }
}

/// 16-bit fixed-point weights of [`GreyImage::blur`] for offsets
/// `0..=r`, summing to 1 over `−r..=r`.
fn tent_weights(r: u32) -> Vec<u32> {
    let r = f64::from(r);
    // Area of the tent 1 − |x|/r from 0 to x.
    let area = |x: f64| {
        let x = x.min(r);
        x - x * x / (2.0 * r)
    };
    let n = r.ceil() as usize;
    let raw: Vec<f64> = (0..=n)
        .map(|k| {
            let k = k as f64;
            if k == 0.0 {
                2.0 * area(0.5)
            } else {
                area(k + 0.5) - area(k - 0.5)
            }
        })
        .collect();
    // The whole tent has area r.
    let scale = f64::from(1u32 << 16) / r;
    let mut w: Vec<u32> = raw.iter().map(|v| (v * scale).round() as u32).collect();
    // Put any rounding error on the centre so flat areas stay exact.
    let total: u32 = w[0] + 2 * w[1..].iter().sum::<u32>();
    w[0] = (w[0] + (1 << 16)).saturating_sub(total);
    w
}

/// `out[x] = round(Σ_k w[|k|] · in[x + k])`, zeros outside.
fn convolve_row(input: &[u8], out: &mut [u8], w: &[u32]) {
    let n = input.len();
    for x in 0..n {
        let mut s = w[0] * u32::from(input[x]);
        for (k, &wk) in w.iter().enumerate().skip(1) {
            if x >= k {
                s += wk * u32::from(input[x - k]);
            }
            if x + k < n {
                s += wk * u32::from(input[x + k]);
            }
        }
        out[x] = ((s + (1 << 15)) >> 16).min(255) as u8;
    }
}

/// [`convolve_row`] down every column of a `w × h` image, a row at a time.
fn convolve_columns(input: &[u8], out: &mut [u8], w: usize, h: usize, k: &[u32]) {
    let mut acc = vec![0u32; w];
    for y in 0..h {
        acc.fill(0);
        for (d, &wk) in k.iter().enumerate() {
            let mut add = |yy: usize| {
                for (a, &b) in acc.iter_mut().zip(&input[yy * w..(yy + 1) * w]) {
                    *a += wk * u32::from(b);
                }
            };
            if d == 0 {
                add(y);
                continue;
            }
            if y >= d {
                add(y - d);
            }
            if y + d < h {
                add(y + d);
            }
        }
        for (o, &a) in out[y * w..(y + 1) * w].iter_mut().zip(&acc) {
            *o = ((a + (1 << 15)) >> 16).min(255) as u8;
        }
    }
}

/// Coverage fraction to an 8-bit level (rounded).
pub fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// How coverage becomes the final 8-bit pixel values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GreyMapping {
    /// Anti-aliasing steps: coverage is rounded to multiples of `1/levels`
    /// (1 = no rounding beyond 8 bits).
    pub levels: u8,
    /// Values at or below this become black (drops faint blur halos).
    pub cutoff: u8,
    /// Grey offset `g`, percent: every non-black value `v` becomes
    /// `v·(1−g) + 255·g`, rounded once (in floating point, before the
    /// 8-bit result).
    pub offset_pct: u8,
}

impl GreyMapping {
    /// Coverage → 8-bit value with the anti-aliasing steps applied.
    pub fn quantize(&self, v: f32) -> u8 {
        if self.levels > 1 {
            let l = f32::from(self.levels);
            to_u8((v * l).round() / l)
        } else {
            to_u8(v)
        }
    }

    /// Cutoff and grey offset on an 8-bit value.
    pub fn finish(&self, v: u8) -> u8 {
        if v == 0 || v <= self.cutoff {
            return 0;
        }
        let g = u32::from(self.offset_pct.min(100));
        ((u32::from(v) * (100 - g) + 255 * g + 50) / 100) as u8
    }
}

/// Builds row-major `(value, length)` runs, merging equal neighbours and
/// tracking lit pixels and their bounding box.
#[derive(Debug, Clone, Default)]
pub struct RunBuilder {
    width: u32,
    pos: u64,
    pub runs: Vec<(u8, u64)>,
    /// Pixels with a non-zero value.
    pub lit: u64,
    /// `(col_min, row_min, col_max_excl, row_max_excl)` of non-zero pixels.
    pub bounds: Option<(u32, u32, u32, u32)>,
    /// The row a lit push last started in, and its first pixel.
    row: u64,
    row_start: u64,
}

impl RunBuilder {
    pub fn new(width: u32) -> Self {
        Self {
            width,
            ..Self::default()
        }
    }

    pub fn push(&mut self, v: u8, n: u64) {
        if n == 0 {
            return;
        }
        if v != 0 {
            self.lit += n;
            let w = u64::from(self.width);
            // `pos` only grows: divide only when it has left the row.
            if self.pos - self.row_start >= w {
                self.row = self.pos / w;
                self.row_start = self.row * w;
            }
            let (r0, c0) = (self.row, self.pos - self.row_start);
            let end = self.pos + n - 1;
            let (r1, c1) = if end - self.row_start < w {
                (r0, end - self.row_start)
            } else {
                (end / w, end % w)
            };
            let (cmin, cmax) = if r0 == r1 { (c0, c1 + 1) } else { (0, w) };
            let nb = (cmin as u32, r0 as u32, cmax as u32, r1 as u32 + 1);
            self.bounds = Some(match self.bounds {
                None => nb,
                Some(b) => (b.0.min(nb.0), b.1.min(nb.1), b.2.max(nb.2), b.3.max(nb.3)),
            });
        }
        self.pos += n;
        match self.runs.last_mut() {
            Some(last) if last.0 == v => last.1 += n,
            _ => self.runs.push((v, n)),
        }
    }

    /// Pad with black up to `total` pixels.
    pub fn finish(&mut self, total: u64) {
        let rest = total.saturating_sub(self.pos);
        self.push(0, rest);
    }
}

/// Runs of `coverage` mapped through `map`, for the whole screen.
pub fn coverage_runs(coverage: &Coverage, map: impl Fn(f32) -> u8) -> RunBuilder {
    let w = coverage.width;
    let mut rb = RunBuilder::new(w);
    for r in 0..coverage.height {
        let mut x = 0;
        for s in coverage.row(r) {
            rb.push(0, u64::from(s.start - x));
            rb.push(map(s.value), u64::from(s.end - s.start));
            x = s.end;
        }
        rb.push(0, u64::from(w - x));
    }
    rb
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lit pixels and their bounds against a pixel-by-pixel count, for
    /// pushes of every length (within a row, across rows, many rows).
    #[test]
    fn run_builder_bounds_match_the_pixels() {
        let mut seed = 3u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for case in 0..2000 {
            let w = 1 + next(9) as u32;
            let mut rb = RunBuilder::new(w);
            let mut px = Vec::new();
            for _ in 0..next(12) {
                let v = [0u8, 0, 7, 255][next(4) as usize];
                let n = [0u64, 1, 2, u64::from(w), 3 * u64::from(w) + 1][next(5) as usize];
                rb.push(v, n);
                px.extend(std::iter::repeat_n(v, n as usize));
            }
            let lit = px.iter().filter(|&&v| v != 0).count() as u64;
            let w = w as usize;
            let bounds = px
                .iter()
                .enumerate()
                .filter(|p| *p.1 != 0)
                .fold(None, |b, (i, _)| {
                    let (c, r) = ((i % w) as u32, (i / w) as u32);
                    Some(match b {
                        None => (c, r, c + 1, r + 1),
                        Some((c0, r0, c1, r1)) => {
                            (c.min(c0), r.min(r0), (c + 1).max(c1), (r + 1).max(r1))
                        }
                    })
                });
            assert_eq!((rb.lit, rb.bounds), (lit, bounds), "case {case}");
        }
    }

    #[test]
    fn blur_kernel_has_the_expected_weights() {
        // r = 2: 0.4375 / 0.25 / 0.03125 per axis (65536ths).
        assert_eq!(tent_weights(2), vec![28672, 16384, 2048]);
        // r = 1: 0.75 / 0.125.
        assert_eq!(tent_weights(1), vec![49152, 8192]);
        for r in 1..=30 {
            let w = tent_weights(r);
            assert_eq!(w[0] + 2 * w[1..].iter().sum::<u32>(), 1 << 16, "r = {r}");
        }
        let mut img = GreyImage::new(0, 0, 9, 9);
        img.data[4 * 9 + 4] = 255;
        img.blur(1);
        let at = |x: usize, y: usize| img.data[y * 9 + x];
        // 255·0.75 = 191 after X; ·0.75 = 143 after Y.
        assert_eq!(at(4, 4), 143);
        assert_eq!(at(3, 4), 24);
        assert_eq!(at(2, 4), 0);
        // A flat area stays flat; an edge gets a symmetric ramp.
        let mut img = GreyImage::new(0, 0, 20, 9);
        for y in 0..9 {
            img.data[y * 20 + 10..y * 20 + 20].fill(255);
        }
        img.blur(2);
        let row: Vec<u8> = img.data[4 * 20..5 * 20].to_vec();
        assert_eq!(&row[..8], &[0; 8]);
        assert_eq!(&row[8..12], &[8, 72, 183, 247]);
        assert_eq!(row[13..18], [255; 5]);
    }

    #[test]
    fn grey_mapping() {
        let m = GreyMapping {
            levels: 4,
            cutoff: 0,
            offset_pct: 0,
        };
        assert_eq!(m.quantize(0.1), 0);
        assert_eq!(m.quantize(0.2), 64);
        assert_eq!(m.quantize(0.6), 128);
        assert_eq!(m.quantize(0.95), 255);
        let m = GreyMapping {
            levels: 1,
            cutoff: 25,
            offset_pct: 30,
        };
        assert_eq!(m.finish(0), 0);
        assert_eq!(m.finish(25), 0);
        // 26·0.7 + 76.5 = 94.7: the faintest blur grey at 30 %.
        assert_eq!(m.finish(26), 95);
        assert_eq!(m.finish(255), 255);
    }

    #[test]
    fn runs_and_bounds() {
        let mut img = GreyImage::new(2, 1, 3, 2);
        img.data.copy_from_slice(&[0, 128, 128, 255, 0, 0]);
        let rb = img.runs(6, 4);
        assert_eq!(rb.runs.iter().map(|r| r.1).sum::<u64>(), 24);
        assert_eq!(rb.lit, 3);
        assert_eq!(rb.bounds, Some((2, 1, 5, 3)));
        assert_eq!(&rb.runs[..3], &[(0, 9), (128, 2), (0, 3)]);
    }
}
