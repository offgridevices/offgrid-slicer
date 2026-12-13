//! LCD light-uniformity mask: the screen is
//! split into a grid, the light under each cell is measured with a UV
//! meter, and every pixel is dimmed so the whole screen cures like its
//! dimmest cell.

use serde::{Deserialize, Serialize};

/// Meter readings over the screen, in image coordinates: `readings[r *
/// cols + c]` is column `c` (from the first image column) of row `r` (from
/// the first image row). Any unit; only ratios matter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LcdMask {
    pub enabled: bool,
    pub cols: u32,
    pub rows: u32,
    pub readings: Vec<f64>,
}

/// The default grid, 15 × 10.
pub const DEFAULT_COLS: u32 = 15;
pub const DEFAULT_ROWS: u32 = 10;

impl Default for LcdMask {
    fn default() -> Self {
        Self::uniform(DEFAULT_COLS, DEFAULT_ROWS, 100.0)
    }
}

impl LcdMask {
    pub fn uniform(cols: u32, rows: u32, reading: f64) -> Self {
        Self {
            enabled: false,
            cols,
            rows,
            readings: vec![reading; (cols * rows) as usize],
        }
    }

    /// Change the grid size, keeping readings that still fit.
    pub fn resize(&mut self, cols: u32, rows: u32) {
        let (cols, rows) = (cols.clamp(1, 64), rows.clamp(1, 64));
        let fill = self.readings.iter().copied().fold(0.0, f64::max).max(1.0);
        let mut out = vec![fill; (cols * rows) as usize];
        for r in 0..rows.min(self.rows) {
            for c in 0..cols.min(self.cols) {
                out[(r * cols + c) as usize] = self.readings[(r * self.cols + c) as usize];
            }
        }
        (self.cols, self.rows, self.readings) = (cols, rows, out);
    }

    /// Readings from a mask image (`width` × `height` grey pixels, the
    /// first row the top of the layer image): white lets all light
    /// through, black none. Each cell of the grid takes the image's average
    /// over it as a reading dimming it that much, so the cell the image
    /// leaves brightest gets full light.
    pub fn from_mask_image(&mut self, width: u32, height: u32, grey: &[u8]) -> Result<(), String> {
        let (w, h) = (u64::from(width), u64::from(height));
        if w == 0 || h == 0 || grey.len() as u64 != w * h {
            return Err("The mask image has no pixels".into());
        }
        let (cols, rows) = (u64::from(self.cols), u64::from(self.rows));
        let span = |i: u64, n: u64, size: u64| {
            let a = i * size / n;
            (a, ((i + 1) * size / n).max(a + 1))
        };
        let mut means = Vec::with_capacity((cols * rows) as usize);
        for r in 0..rows {
            let (y0, y1) = span(r, rows, h);
            for c in 0..cols {
                let (x0, x1) = span(c, cols, w);
                let sum: u64 = (y0..y1)
                    .flat_map(|y| &grey[(y * w + x0) as usize..(y * w + x1) as usize])
                    .map(|&p| u64::from(p))
                    .sum();
                means.push(sum as f64 / ((y1 - y0) * (x1 - x0)) as f64);
            }
        }
        let top = means.iter().copied().fold(0.0, f64::max);
        if top <= 0.0 {
            return Err("The mask image is all black".into());
        }
        self.readings = means
            .iter()
            .map(|m| crate::limits::MASK_READING.clamp(100.0 * top / m.max(0.5)))
            .collect();
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.cols == 0 || self.rows == 0 {
            return Err("the mask grid needs at least one row and column".into());
        }
        if self.readings.len() != (self.cols * self.rows) as usize {
            return Err(format!(
                "the mask has {} readings for a {} x {} grid",
                self.readings.len(),
                self.cols,
                self.rows
            ));
        }
        if self.readings.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
            return Err("every mask reading must be above zero".into());
        }
        Ok(())
    }

    /// Light kept per cell, 0..=1: the dimmest reading over this one.
    pub fn cell_factors(&self) -> Vec<f64> {
        let min = self.readings.iter().copied().fold(f64::INFINITY, f64::min);
        self.readings
            .iter()
            .map(|v| (min / v).clamp(0.0, 1.0))
            .collect()
    }

    /// The mask at screen resolution (row-major, 255 = full light): cell
    /// factors at cell centres, blended linearly between them and held
    /// flat past the outer centres.
    pub fn screen(&self, width: u32, height: u32) -> Vec<u8> {
        let f = self.cell_factors();
        let (cols, rows) = (self.cols as usize, self.rows as usize);
        // Position in cell units of a pixel centre, minus half a cell.
        let at = |p: u32, n: u32, cells: usize| -> (usize, usize, f64) {
            let x = (f64::from(p) + 0.5) / f64::from(n) * cells as f64 - 0.5;
            let x = x.clamp(0.0, (cells - 1) as f64);
            let i = (x.floor() as usize).min(cells - 1);
            let j = (i + 1).min(cells - 1);
            (i, j, x - i as f64)
        };
        let xs: Vec<(usize, usize, f64)> = (0..width).map(|x| at(x, width, cols)).collect();
        let mut out = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            let (r0, r1, ty) = at(y, height, rows);
            for &(c0, c1, tx) in &xs {
                let top = f[r0 * cols + c0] * (1.0 - tx) + f[r0 * cols + c1] * tx;
                let bot = f[r1 * cols + c0] * (1.0 - tx) + f[r1 * cols + c1] * tx;
                out.push(((top * (1.0 - ty) + bot * ty) * 255.0).round() as u8);
            }
        }
        out
    }
}

/// Dim row-major `(value, length)` runs covering the screen by `mask`
/// (same size, 255 = unchanged), merging equal neighbours. Black stays
/// black; lit pixels never drop to black (a dimmed pixel still cures).
pub fn apply(runs: &[(u8, u64)], mask: &[u8]) -> Vec<(u8, u64)> {
    let mut out: Vec<(u8, u64)> = Vec::with_capacity(runs.len());
    let mut push = |v: u8, n: u64| match out.last_mut() {
        Some(last) if last.0 == v => last.1 += n,
        _ => out.push((v, n)),
    };
    let mut p = 0usize;
    for &(v, n) in runs {
        if v == 0 {
            push(0, n);
        } else {
            for &m in &mask[p..p + n as usize] {
                let d = (u16::from(v) * u16::from(m) + 127) / 255;
                push((d as u8).max(1), 1);
            }
        }
        p += n as usize;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_image_becomes_readings_that_dim_as_it_does() {
        // 4 × 2 pixels: the left half white, the right half at half grey.
        let grey = [255, 255, 128, 128, 255, 255, 128, 128];
        let mut m = LcdMask::uniform(2, 1, 100.0);
        m.from_mask_image(4, 2, &grey).unwrap();
        let f = m.cell_factors();
        assert!(
            (f[0] - 1.0).abs() < 1e-9 && (f[1] - 128.0 / 255.0).abs() < 1e-9,
            "{f:?}"
        );
        // A grid finer than the image still gets a reading per cell.
        let mut fine = LcdMask::uniform(8, 4, 100.0);
        fine.from_mask_image(4, 2, &grey).unwrap();
        assert_eq!(fine.readings.len(), 32);
        assert!(fine.validate().is_ok());
        assert!(m.from_mask_image(2, 2, &[0; 4]).is_err());
        assert!(m.from_mask_image(3, 2, &grey).is_err());
    }

    #[test]
    fn brighter_cells_are_dimmed_to_the_dimmest() {
        let mut m = LcdMask::uniform(2, 1, 100.0);
        m.readings = vec![80.0, 100.0];
        assert_eq!(m.cell_factors(), vec![1.0, 0.8]);
        let s = m.screen(4, 1);
        // Pixel centres at 0.125, 0.375, 0.625, 0.875 of the width; cell
        // centres at 0.25 and 0.75.
        assert_eq!(s, vec![255, 242, 217, 204]);
    }

    #[test]
    fn runs_are_dimmed_and_merged() {
        let mask = [255, 255, 128, 128, 0, 255];
        let runs = [(0u8, 1u64), (255, 4), (200, 1)];
        assert_eq!(
            apply(&runs, &mask),
            vec![(0, 1), (255, 1), (128, 2), (1, 1), (200, 1)]
        );
    }

    #[test]
    fn resize_keeps_readings() {
        let mut m = LcdMask::uniform(2, 2, 90.0);
        m.readings[3] = 70.0;
        m.resize(3, 2);
        assert_eq!(m.readings, vec![90.0, 90.0, 90.0, 90.0, 70.0, 90.0]);
        assert!(m.validate().is_ok());
    }
}
