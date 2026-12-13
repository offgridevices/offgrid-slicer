//! Makerbase print files: `.mdlp` (MKS DLP boards) and `.gr1` (GR1
//! Workshop), made from a sliced GOO file's layers. Both share one
//! layout, big-endian:
//!
//! * Header: `u32` 7 and `MKSDLP\0`.
//! * Two previews, 116² and 290² RGB565, each followed by `\r\n`.
//! * Settings: `u16` layer count, resolution X and Y; screen width and
//!   height (two decimals) and layer height (three) as UTF-16BE text, each
//!   after a `u32` byte length;
//!   `u16` exposure, light-off wait and bottom exposure (whole seconds:
//!   the whole part, see [`exposure_word`]) and
//!   bottom layers. A `.gr1` goes on with `u16` bottom lift (mm) and speed
//!   (mm/min), lift, lift speed, retract speed, bottom and normal light
//!   power.
//! * Each layer: `u32` line count, the lines, `\r\n`. A line is one lit
//!   run down a pixel column: `u16` start Y, end Y (inclusive) and X.
//!   There is no grey: a pixel is lit from half brightness up.
//! * Footer: the header again.
//!
//! The layer image keeps the GOO file's orientation, as the other formats
//! here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::creality::wide;
use crate::goo::rle::Run;
use crate::goo::v3::{BIG_PREVIEW_LEN, GooV3File, SMALL_PREVIEW_LEN};
use crate::images::{column_pieces, layer_column_runs};
use crate::{FormatError, Result};

/// Which Makerbase-layout file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mdlp,
    /// Adds lift, speed and light power settings.
    Gr1,
}

const MAGIC: &[u8] = b"MKSDLP\0";

const BREAK: &[u8] = b"\r\n";
/// The dimmest grey a Makerbase layer lights.
const LIT: u8 = 128;

/// A Makerbase-layout file of `kind`. Layers are encoded on all cores;
/// `progress` hears 0..=1.
pub fn makerbase(goo: &GooV3File, kind: Kind, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let count = u16::try_from(goo.layers.len())
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            bad(
                "layer count",
                format!("{}; a Makerbase file holds 1 to 65535", goo.layers.len()),
            )
        })?;
    if goo.small_preview.len() != SMALL_PREVIEW_LEN || goo.big_preview.len() != BIG_PREVIEW_LEN {
        return Err(bad("preview", "the GOO previews are the wrong size".into()));
    }
    let h = usize::from(p.resolution_y);
    let done = AtomicUsize::new(0);
    let n = goo.layers.len();
    let layers: Vec<(u32, Vec<u8>)> = (0..n)
        .into_par_iter()
        .map(|i| {
            let lines = column_lines(&layer_column_runs(goo, i)?, h);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(lines)
        })
        .collect::<Result<_>>()?;

    let mut out =
        BeWriter::with_capacity(256 * 1024 + layers.iter().map(|l| l.1.len() + 6).sum::<usize>());
    let magic = MAGIC;
    out.u32(magic.len() as u32);
    out.bytes(magic);
    for preview in [&goo.small_preview, &goo.big_preview] {
        out.bytes(preview);
        out.bytes(BREAK);
    }
    out.u16(count);
    out.u16(p.resolution_x);
    out.u16(p.resolution_y);
    wide(&mut out, &format!("{:.2}", p.platform_x_mm));
    wide(&mut out, &format!("{:.2}", p.platform_y_mm));
    wide(&mut out, &format!("{:.3}", p.layer_thickness_mm));
    out.u16(exposure_word(p.exposure_s));
    out.u16(word(p.light_off_delay_s));
    out.u16(exposure_word(p.bottom_exposure_s));
    out.u16(u16::try_from(p.bottom_layers).unwrap_or(u16::MAX));
    if kind == Kind::Gr1 {
        let (bottom, normal) = (p.bottom_one_stage(), p.one_stage());
        out.u16(word(bottom.lift_mm));
        out.u16(word(bottom.lift_speed_mm_min));
        out.u16(word(normal.lift_mm));
        out.u16(word(normal.lift_speed_mm_min));
        out.u16(word(p.shared_retract_speed_mm_min()));
        out.u16(p.bottom_pwm.min(255));
        out.u16(p.pwm.min(255));
    }
    for (lines, data) in &layers {
        out.u32(*lines);
        out.bytes(data);
        out.bytes(BREAK);
    }
    out.u32(magic.len() as u32);
    out.bytes(magic);
    Ok(out.buf)
}

/// A setting as the file's whole-number word: its whole part (a `u16`
/// holds no fraction).
fn word(v: f32) -> u16 {
    v.trunc().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// The whole seconds a Makerbase file holds for an exposure of `s`
/// seconds: its whole part, but never 0, which would
/// leave the layer unlit.
fn exposure_word(s: f32) -> u16 {
    word(s).max(1)
}

/// The bottom and normal exposures, s, a Makerbase file holds for these.
pub(crate) fn stored_exposures(bottom_s: f32, normal_s: f32) -> [f32; 2] {
    [bottom_s, normal_s].map(|s| f32::from(exposure_word(s)))
}

/// The layer's lit runs down each column, six bytes each, and their count,
/// from the layer read column by column.
fn column_lines(runs: &[Run], h: usize) -> (u32, Vec<u8>) {
    let lines = column_pieces(runs, h, |p| u8::from(p >= LIT));
    let mut out = Vec::with_capacity(lines.len() * 6);
    for &(x, start, end, _) in &lines {
        for v in [start, end, x] {
            out.extend_from_slice(&(v as u16).to_be_bytes());
        }
    }
    (u32::try_from(lines.len()).unwrap_or(u32::MAX), out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::BeReader;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Read the file back: the settings words, and each layer as pixels.
    fn read(data: &[u8], kind: Kind, w: usize, h: usize) -> (Vec<String>, Vec<u16>, Vec<Vec<u8>>) {
        let mut r = BeReader::new(data);
        assert_eq!(r.u32().unwrap(), 7);
        r.expect(MAGIC, "magic").unwrap();
        for side in [116, 290] {
            r.take(side * side * 2).unwrap();
            r.expect(BREAK, "break").unwrap();
        }
        let count = usize::from(r.u16().unwrap());
        assert_eq!([r.u16().unwrap(), r.u16().unwrap()], [w as u16, h as u16]);
        let texts = (0..3)
            .map(|_| {
                let n = r.u32().unwrap() as usize;
                let u: Vec<u16> = r
                    .take(n)
                    .unwrap()
                    .chunks(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16(&u).unwrap()
            })
            .collect();
        let words = (0..if kind == Kind::Gr1 { 11 } else { 4 })
            .map(|_| r.u16().unwrap())
            .collect();
        let mut layers = Vec::new();
        for _ in 0..count {
            let lines = r.u32().unwrap();
            let mut px = vec![0u8; w * h];
            for _ in 0..lines {
                let (y0, y1, x) = (r.u16().unwrap(), r.u16().unwrap(), r.u16().unwrap());
                for y in y0..=y1 {
                    px[usize::from(y) * w + usize::from(x)] = 255;
                }
            }
            r.expect(BREAK, "break").unwrap();
            layers.push(px);
        }
        assert_eq!(r.u32().unwrap(), 7);
        r.expect(MAGIC, "footer").unwrap();
        assert!(r.take(1).is_err(), "nothing after the footer");
        (texts, words, layers)
    }

    #[test]
    fn makerbase_files_hold_settings_and_lit_columns() {
        let printer = PrinterProfile::custom("MKS", [20, 10], [2500.0, 2500.0], 100.0, [false; 2]);
        let mut a = vec![0u8; 200];
        // A lit block, a dim edge (left out) and a half-bright one (kept).
        for y in 2..6 {
            a[y * 20 + 3..y * 20 + 9].fill(255);
        }
        a[2 * 20 + 2] = 100;
        a[2 * 20 + 9] = 128;
        let goo = test_goo(&printer, vec![a.clone(), vec![0; 200]]);
        let p = &goo.params;
        let mut want = a.clone();
        want[2 * 20 + 2] = 0;
        want[2 * 20 + 9] = 255;
        for kind in [Kind::Mdlp, Kind::Gr1] {
            let d = makerbase(&goo, kind, &|_| ()).unwrap();
            let (texts, words, layers) = read(&d, kind, 20, 10);
            assert_eq!(
                texts,
                ["50.00", "25.00", &format!("{:.3}", p.layer_thickness_mm)]
            );
            assert_eq!(words[0], (p.exposure_s.trunc() as u16).max(1));
            assert_eq!(words[3], p.bottom_layers as u16);
            if kind == Kind::Gr1 {
                assert_eq!(words[6], p.lift_mm.trunc() as u16);
                assert_eq!(words[10], p.pwm.min(255));
            }
            assert_eq!(layers, vec![want.clone(), vec![0; 200]]);
        }
        let column: Vec<Run> = [255, 0, 255, 255]
            .map(|value| Run { value, length: 1 })
            .to_vec();
        assert_eq!(column_lines(&column, 4).0, 2);
    }
}
