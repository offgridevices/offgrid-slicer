//! Layer pictures (for agents): decode one encoded layer straight into a
//! downscaled crop, without expanding the full printer screen.

use rs_formats::goo::rle;

/// Screen-pixel rectangle `[col0, row0, col1, row1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub col0: u32,
    pub row0: u32,
    pub col1: u32,
    pub row1: u32,
}

impl Crop {
    /// Union of per-layer lit bounds, grown by `margin` and clamped to the screen.
    pub fn around(
        bounds: impl Iterator<Item = (u32, u32, u32, u32)>,
        width: u32,
        height: u32,
        margin: u32,
    ) -> Option<Self> {
        let mut c: Option<Self> = None;
        for (c0, r0, c1, r1) in bounds {
            c = Some(match c {
                None => Self {
                    col0: c0,
                    row0: r0,
                    col1: c1,
                    row1: r1,
                },
                Some(a) => Self {
                    col0: a.col0.min(c0),
                    row0: a.row0.min(r0),
                    col1: a.col1.max(c1),
                    row1: a.row1.max(r1),
                },
            });
        }
        c.map(|a| Self {
            col0: a.col0.saturating_sub(margin),
            row0: a.row0.saturating_sub(margin),
            col1: (a.col1 + margin).min(width),
            row1: (a.row1 + margin).min(height),
        })
    }

    pub fn cols(&self) -> u32 {
        self.col1 - self.col0
    }

    pub fn rows(&self) -> u32 {
        self.row1 - self.row0
    }
}

/// Average-downscale factor so the picture fits in `max_dim` pixels.
pub fn factor_for(crop: &Crop, max_dim: u32) -> u32 {
    crop.cols().max(crop.rows()).div_ceil(max_dim.max(1)).max(1)
}

/// Grey levels (0..=255) of `crop`, shrunk by `factor`, from a GOO V3 layer.
pub fn layer_grey(
    encoded: &[u8],
    screen_width: u32,
    crop: Crop,
    factor: u32,
) -> Result<(Vec<u8>, [usize; 2]), String> {
    let runs = rle::decode_runs(encoded).map_err(|e| format!("{e:?}"))?;
    let f = u64::from(factor.max(1));
    let out_w = (u64::from(crop.cols())).div_ceil(f) as usize;
    let out_h = (u64::from(crop.rows())).div_ceil(f) as usize;
    let mut acc = vec![0u64; out_w * out_h];
    let w = u64::from(screen_width);
    let mut p: u64 = 0;
    for run in runs {
        let len = u64::from(run.length);
        if run.value > 0 {
            let (start, end) = (p, p + len);
            let first_row = (start / w).max(u64::from(crop.row0));
            let last_row = ((end - 1) / w).min(u64::from(crop.row1).saturating_sub(1));
            let mut row = first_row;
            while row <= last_row && row >= start / w {
                let row_start = row * w;
                let c0 = start.max(row_start) - row_start;
                let c1 = end.min(row_start + w) - row_start;
                let (c0, c1) = (c0.max(u64::from(crop.col0)), c1.min(u64::from(crop.col1)));
                if c0 < c1 {
                    let oy = ((row - u64::from(crop.row0)) / f) as usize;
                    let mut c = c0;
                    while c < c1 {
                        let cell = (c - u64::from(crop.col0)) / f;
                        let cell_end = (u64::from(crop.col0) + (cell + 1) * f).min(c1);
                        acc[oy * out_w + cell as usize] += (cell_end - c) * u64::from(run.value);
                        c = cell_end;
                    }
                }
                row += 1;
            }
        }
        p += len;
    }
    let full = f * f * 255;
    let grey = acc
        .iter()
        .map(|&a| ((a * 255 + full / 2) / full).min(255) as u8)
        .collect();
    Ok((grey, [out_w, out_h]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_formats::goo::rle::{EncodeOptions, Run, encode_runs};

    #[test]
    fn square_lands_in_the_right_cells() {
        // 8×4 screen, lit block cols 2..6 of rows 1..3.
        let w = 8u32;
        let run = |value, length| Run { value, length };
        let runs = vec![
            run(0, w + 2),
            run(255, 4),
            run(0, 4),
            run(255, 4),
            run(0, 2 + w),
        ];
        let enc = encode_runs(&runs, EncodeOptions::default()).data;
        let crop = Crop {
            col0: 0,
            row0: 0,
            col1: 8,
            row1: 4,
        };
        let (g, size) = layer_grey(&enc, w, crop, 1).unwrap();
        assert_eq!(size, [8, 4]);
        let lit: Vec<usize> = g
            .iter()
            .enumerate()
            .filter(|(_, v)| **v == 255)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(lit, vec![10, 11, 12, 13, 18, 19, 20, 21]);
        let (g2, size2) = layer_grey(&enc, w, crop, 2).unwrap();
        assert_eq!(size2, [4, 2]);
        // Each 2×2 cell over the block is half or fully lit.
        assert_eq!(g2, vec![0, 128, 128, 0, 0, 128, 128, 0]);
    }

    #[test]
    fn crop_union_and_margin() {
        let c = Crop::around([(10, 10, 20, 20), (5, 15, 12, 30)].into_iter(), 100, 100, 3).unwrap();
        assert_eq!(
            c,
            Crop {
                col0: 2,
                row0: 7,
                col1: 23,
                row1: 33
            }
        );
        assert_eq!(factor_for(&c, 10), 3);
    }
}
