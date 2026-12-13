//! Longer Orange print files (`.lgs` for the Orange 10, `.lgs30`,
//! `.lgs120`), made from a sliced GOO file's layers.
//!
//! Layout, little-endian:
//!
//! * Header, 180 bytes: `Longer3D`; `u32` 1, 1, the model number (10, 30
//!   or 120), 0, 34; then `f32` pixels per mm across and down, resolution
//!   X and Y, layer height, exposure and bottom exposure (ms), 10, the
//!   light-off wait and bottom wait (ms), the bottom layers' height, 0.6,
//!   bottom lift and lift (mm), lift speed twice and bottom lift speed
//!   twice (mm/min), twelve constants found in every file of the format
//!   ([`CONSTANTS`]), the machine's height; `u32` 0, 0, 0, the layer count,
//!   4, and the preview's width and height (120, 150).
//! * The preview, 120 × 150 RGB565 big-endian.
//! * For the Orange 120 only: a 1200 × 1600 PNG preview (`u32` length,
//!   the PNG, two zero bytes).
//! * Each layer: `u32` length, then runs over the image row by row. A run
//!   of one grey (its top four bits) is written as its length in base 16,
//!   most significant digit first, one byte per digit with the grey in the
//!   high four bits; a reader joins neighbouring bytes of the same grey.
//!
//! The layer image keeps the GOO file's orientation, as the other formats
//! here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::goo::v3::{BIG_PREVIEW_LEN, BIG_PREVIEW_SIDE, GooV3File, rgb565_to_rgb};
use crate::images::layer_pixels;
use crate::{FormatError, Result};

const NAME: &[u8; 8] = b"Longer3D";
/// The header's unexplained numbers after the lift speeds, as every file
/// of the format holds them.
const CONSTANTS: [f32; 12] = [
    5.0, 60.0, 10.0, 600.0, 600.0, 2.0, 0.2, 60.0, 1.0, 6.0, 150.0, 1001.0,
];
const PREVIEW: [usize; 2] = [120, 150];
const BIG_PNG: [usize; 2] = [1200, 1600];

/// Every file ending [`lgs`] writes, with the model number and height.
pub const ENDINGS: &[(&str, u32, f32)] = &[
    ("lgs", 10, 140.0),
    ("lgs30", 30, 170.0),
    ("lgs120", 120, 150.0),
];

/// A Longer Orange file for the ending `ext` (`"lgs"`, `"lgs30"`,
/// `"lgs120"`). Layers are encoded on all cores; `progress` hears 0..=1.
pub fn lgs(goo: &GooV3File, ext: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let &(_, model, height) = ENDINGS.iter().find(|e| e.0 == ext).ok_or_else(|| {
        bad(
            "file ending",
            format!("'{ext}' is not a Longer ending; use lgs, lgs30 or lgs120"),
        )
    })?;
    if goo.layers.is_empty() {
        return Err(bad("layer count", "nothing to print".into()));
    }
    if goo.big_preview.len() != BIG_PREVIEW_LEN {
        return Err(bad("preview", "the GOO preview is the wrong size".into()));
    }
    let p = &goo.params;
    let (w, h) = (usize::from(p.resolution_x), usize::from(p.resolution_y));
    let done = AtomicUsize::new(0);
    let n = goo.layers.len();
    let layers: Vec<Vec<u8>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(runs(&px))
        })
        .collect::<Result<_>>()?;

    let mut out =
        Vec::with_capacity(256 * 1024 + layers.iter().map(|l| l.len() + 4).sum::<usize>());
    let u32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let f32 = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(NAME);
    for v in [1, 1, model, 0, 34] {
        u32(&mut out, v);
    }
    f32(&mut out, w as f32 / p.platform_x_mm);
    f32(&mut out, h as f32 / p.platform_y_mm);
    f32(&mut out, w as f32);
    f32(&mut out, h as f32);
    f32(&mut out, p.layer_thickness_mm);
    f32(&mut out, p.exposure_s * 1000.0);
    f32(&mut out, p.bottom_exposure_s * 1000.0);
    f32(&mut out, 10.0);
    f32(&mut out, p.light_off_delay_s * 1000.0);
    f32(&mut out, p.light_off_delay_s * 1000.0);
    f32(&mut out, p.bottom_layers as f32 * p.layer_thickness_mm);
    f32(&mut out, 0.6);
    f32(&mut out, p.bottom_lift_mm);
    f32(&mut out, p.lift_mm);
    for v in [
        p.lift_speed_mm_min,
        p.lift_speed_mm_min,
        p.bottom_lift_speed_mm_min,
        p.bottom_lift_speed_mm_min,
    ] {
        f32(&mut out, v);
    }
    for v in CONSTANTS {
        f32(&mut out, v);
    }
    f32(&mut out, height);
    for v in [0, 0, 0, n as u32, 4, PREVIEW[0] as u32, PREVIEW[1] as u32] {
        u32(&mut out, v);
    }
    debug_assert_eq!(out.len(), 180);

    for px in fit(&goo.big_preview, PREVIEW) {
        out.extend_from_slice(&px);
    }
    if model == 120 {
        let rgb: Vec<u8> = fit(&goo.big_preview, BIG_PNG)
            .into_iter()
            .flat_map(|px| rgb565_to_rgb(&px))
            .collect();
        let png = crate::png::encode_rgb(BIG_PNG[0] as u32, BIG_PNG[1] as u32, &rgb, 6);
        u32(&mut out, png.len() as u32);
        out.extend_from_slice(&png);
        out.extend_from_slice(&[0, 0]);
    }
    for l in &layers {
        u32(&mut out, l.len() as u32);
        out.extend_from_slice(l);
    }
    if u32::try_from(out.len()).is_err() {
        return Err(bad(
            "file size",
            format!("{} bytes; at most 4 GiB", out.len()),
        ));
    }
    Ok(out)
}

/// The square GOO preview scaled to fit `size`, centred on black, pixel
/// by pixel (RGB565 big-endian).
fn fit(preview: &[u8], size: [usize; 2]) -> Vec<[u8; 2]> {
    let side = BIG_PREVIEW_SIDE;
    let scale = (size[0].min(size[1])) as f64 / side as f64;
    let inner = (side as f64 * scale).round() as usize;
    let (x0, y0) = ((size[0] - inner) / 2, (size[1] - inner) / 2);
    let mut out = vec![[0u8; 2]; size[0] * size[1]];
    for y in 0..inner {
        let sy = ((y as f64 / scale) as usize).min(side - 1);
        for x in 0..inner {
            let sx = ((x as f64 / scale) as usize).min(side - 1);
            let at = (sy * side + sx) * 2;
            out[(y0 + y) * size[0] + x0 + x] = [preview[at], preview[at + 1]];
        }
    }
    out
}

/// The layer's runs of one grey (top four bits), each length in base 16.
fn runs(px: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |grey: u8, mut len: usize| {
        let mut digits = [0u8; 16];
        let mut k = digits.len();
        while len > 0 {
            k -= 1;
            digits[k] = grey | (len & 0xF) as u8;
            len >>= 4;
        }
        out.extend_from_slice(&digits[k..]);
    };
    let mut i = 0;
    while i < px.len() {
        let g = px[i] & 0xF0;
        let start = i;
        while i < px.len() && px[i] & 0xF0 == g {
            i += 1;
        }
        put(g, i - start);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    /// Runs back to pixels, as a printer reads them.
    fn decode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let g = data[i] >> 4;
            let mut len = usize::from(data[i] & 0xF);
            while i + 1 < data.len() && data[i + 1] >> 4 == g {
                i += 1;
                len = (len << 4) | usize::from(data[i] & 0xF);
            }
            out.extend(std::iter::repeat_n(g << 4 | g, len));
            i += 1;
        }
        out
    }

    #[test]
    fn longer_files_hold_settings_previews_and_layers() {
        let printer = PrinterProfile::custom("Orange", [20, 40], [50.0, 50.0], 100.0, [false; 2]);
        let mut a = vec![0u8; 800];
        a[10..300].fill(255);
        a[300..320].fill(0x87);
        let goo = test_goo(&printer, vec![a.clone(), vec![0; 800]]);
        let p = &goo.params;
        for (ext, model) in [("lgs", 10), ("lgs120", 120)] {
            let d = lgs(&goo, ext, &|_| ()).unwrap();
            assert_eq!(&d[..8], b"Longer3D");
            assert_eq!(u32_at(&d, 16), model);
            assert_eq!(f32_at(&d, 28), 20.0 / 1.0, "pixels per mm");
            assert_eq!(f32_at(&d, 48), p.exposure_s * 1000.0);
            assert_eq!(u32_at(&d, 164), 2, "layers");
            assert_eq!([u32_at(&d, 172), u32_at(&d, 176)], [120, 150]);
            let mut at = 180 + 120 * 150 * 2;
            if model == 120 {
                let len = u32_at(&d, at) as usize;
                assert_eq!(&d[at + 5..at + 8], b"PNG");
                at += 4 + len + 2;
            }
            let mut layers = Vec::new();
            while at < d.len() {
                let len = u32_at(&d, at) as usize;
                layers.push(decode(&d[at + 4..at + 4 + len]));
                at += 4 + len;
            }
            // The greys keep their top four bits.
            let mut want = a.clone();
            for v in &mut want {
                *v = (*v & 0xF0) | (*v >> 4);
            }
            assert_eq!(layers, vec![want, vec![0; 800]]);
        }
        let err = lgs(&goo, "lgs4k", &|_| ()).unwrap_err().to_string();
        assert!(err.contains("not a Longer ending"), "{err}");
        // A run over 15 pixels takes several digits.
        assert_eq!(runs(&[0xFF; 0x123]), vec![0xF1, 0xF2, 0xF3]);
    }
}
