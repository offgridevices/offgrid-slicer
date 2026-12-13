//! Makerbase version 2 print files, made from a sliced GOO file's layers:
//! Wanhao GR1 v2 and v2.1 (`.gr1`) and MKS DLP v2 and v2.1 (`.mdlp`).
//! All are big-endian and keep each layer as runs down the pixel columns.
//!
//! **GR1 v2 and MDLP v2** (one layout, two endings):
//!
//! * `V2\0\x07MKSDLP\0`; the 116² and 290² RGB565 previews, each followed
//!   by `\r\n`.
//! * Settings: `u16` picture count (layers × pictures a layer), resolution
//!   X and Y; screen width and height (two decimals), layer height
//!   (three), exposure, wait before the light and bottom exposure (two
//!   decimals) as UTF-16BE text, each after a `u32` byte length; `u16`
//!   bottom layers, bottom lift (mm), bottom lift speed, lift, lift speed
//!   and retract speed (mm/min), bottom and normal light power (0–255);
//!   `u8` 1; `u32` picture count again and print time (ms).
//! * Each picture: `u16` 0, `u32` 5, its Z, exposure and wait before the
//!   light as text as above, `u16` lift, lift speed, retract speed and
//!   light power; `\r\n`, the runs, `\r\n`. Only a layer's last picture
//!   moves the plate; the others have no wait and no moves.
//! * Runs: `u32` count, then 7 bytes each: `u16` first and last row
//!   (inclusive), column, `u8` grey 1–15.
//! * `\0\0\0\x07MKSDLP\0`.
//!
//! GR1 v2.1 shows each layer as four pictures of a quarter of the
//! exposure each: every pixel of grey 12–15, 8–15, 4–15, then 1–15 (all as
//! grey 15), so dimmer edge pixels cure for less time.
//!
//! **MDLP v2.1**: `V2.1\x07MKSDLP\0`, the previews, a 127-byte settings
//! block (`f32` values and every lift, retract and wait setting), then
//! each layer as a 64-byte settings block, `\r\n`, its runs (grey 0–255),
//! `\r\n`; the same closing mark.
//!
//! Light power is written once scaled to 0–255. These files keep every
//! pixel and the GOO file's orientation, as the other formats here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::creality::wide;
use crate::goo::rle::Run;
use crate::goo::v3::{BIG_PREVIEW_LEN, GooV3File, LayerDefV3, SMALL_PREVIEW_LEN};
use crate::images::{column_pieces, layer_column_runs};
use crate::zips::{dec, thicknesses};
use crate::{FormatError, Result};

/// Which version 2 file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// GR1 v2: one picture a layer, 15 greys.
    Gr1V2,
    /// GR1 v2.1: four pictures a layer.
    Gr1V21,
    /// MDLP v2: the GR1 v2 layout with the `.mdlp` ending.
    MdlpV2,
    /// MDLP v2.1: fixed-size settings blocks.
    MdlpV21,
}

const BREAK: &[u8] = b"\r\n";
const FOOTER: &[u8] = b"\0\0\0\x07MKSDLP\0";
/// Where the first MDLP v2.1 layer starts.
const MDLP_V21_LAYERS_AT: u32 = 195_255;
/// GR1 v2.1 pictures: the dimmest 4-bit grey each lights.
const GR1_V21_LEVELS: [u8; 4] = [12, 8, 4, 1];

/// A version 2 Makerbase file of `kind`. Layers are encoded on all
/// cores; `progress` hears 0..=1.
pub fn makerbase_v2(
    goo: &GooV3File,
    kind: Kind,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let p = &goo.params;
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let n = goo.layers.len();
    let per_layer = if kind == Kind::Gr1V21 { 4 } else { 1 };
    let pictures = u16::try_from(n * per_layer)
        .ok()
        .filter(|c| *c > 0)
        .ok_or_else(|| {
            bad(
                "layer count",
                format!(
                    "{n}; this file holds 1 to {} layers",
                    usize::from(u16::MAX) / per_layer
                ),
            )
        })?;
    if goo.small_preview.len() != SMALL_PREVIEW_LEN || goo.big_preview.len() != BIG_PREVIEW_LEN {
        return Err(bad("preview", "the GOO previews are the wrong size".into()));
    }
    let h = usize::from(p.resolution_y);
    let done = AtomicUsize::new(0);
    // Each layer's run lists, one a picture.
    let layers: Vec<Vec<Vec<u8>>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_column_runs(goo, i)?;
            let runs = match kind {
                Kind::Gr1V2 | Kind::MdlpV2 => vec![column_runs(&px, h, |v| v >> 4)],
                Kind::Gr1V21 => GR1_V21_LEVELS
                    .iter()
                    .map(|&least| column_runs(&px, h, |v| if v >> 4 >= least { 15 } else { 0 }))
                    .collect(),
                Kind::MdlpV21 => vec![column_runs(&px, h, |v| v)],
            };
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(runs)
        })
        .collect::<Result<_>>()?;

    let mut out = BeWriter::with_capacity(
        256 * 1024
            + layers
                .iter()
                .flatten()
                .map(|r| r.len() + 128)
                .sum::<usize>(),
    );
    out.bytes(if kind == Kind::MdlpV21 {
        b"V2.1\x07MKSDLP\0"
    } else {
        b"V2\0\x07MKSDLP\0"
    });
    for preview in [&goo.small_preview, &goo.big_preview] {
        out.bytes(preview);
        out.bytes(BREAK);
    }
    let pwm = |v: u16| v.min(255);
    let time_ms = p.print_time_s.saturating_mul(1000);
    if kind == Kind::MdlpV21 {
        debug_assert_eq!(out.buf.len(), 195_128);
        mdlp_v21_settings(&mut out, goo, time_ms);
        for (l, runs) in goo.layers.iter().zip(&layers) {
            let d = &l.def;
            out.u16(0);
            out.f32(20.0);
            out.f32(d.z_mm);
            out.f32(round2(d.exposure_s));
            out.f32(round2(wait_before_light(d)));
            for v in [
                d.wait_before_lift_s,
                d.wait_after_lift_s,
                d.wait_after_retract_s,
                d.lift_mm,
                d.lift_speed_mm_min,
                d.lift2_mm,
                d.lift2_speed_mm_min,
                d.retract_mm,
                d.retract_speed_mm_min,
                d.retract2_mm,
                d.retract2_speed_mm_min,
            ] {
                out.f32(v);
            }
            out.u16(pwm(d.pwm));
            out.bytes(BREAK);
            out.bytes(&runs[0]);
            out.bytes(BREAK);
        }
    } else {
        let word = |v: f32| v.round().clamp(0.0, f32::from(u16::MAX)) as u16;
        let text = |out: &mut BeWriter, v: f32| wide(out, &format!("{:.2}", dec(v)));
        out.u16(pictures);
        out.u16(p.resolution_x);
        out.u16(p.resolution_y);
        text(&mut out, p.platform_x_mm);
        text(&mut out, p.platform_y_mm);
        wide(&mut out, &format!("{:.3}", dec(p.layer_thickness_mm)));
        text(&mut out, p.exposure_s);
        text(&mut out, p.wait_after_retract_s.max(p.light_off_delay_s));
        text(&mut out, p.bottom_exposure_s);
        out.u16(u16::try_from(p.bottom_layers).unwrap_or(u16::MAX));
        let (bottom, normal) = (p.bottom_one_stage(), p.one_stage());
        for v in [
            bottom.lift_mm,
            bottom.lift_speed_mm_min,
            normal.lift_mm,
            normal.lift_speed_mm_min,
            p.shared_retract_speed_mm_min(),
        ] {
            out.u16(word(v));
        }
        out.u16(pwm(p.bottom_pwm));
        out.u16(pwm(p.pwm));
        out.u8(1);
        out.u32(u32::from(pictures));
        out.u32(time_ms);
        for (l, runs) in goo.layers.iter().zip(&layers) {
            let d = &l.def;
            for (k, picture) in runs.iter().enumerate() {
                let last = k + 1 == runs.len();
                out.u16(0);
                out.u32(5);
                text(&mut out, d.z_mm);
                text(&mut out, d.exposure_s / runs.len() as f32);
                text(&mut out, if last { wait_before_light(d) } else { 0.0 });
                let m = d.one_stage();
                for v in [m.lift_mm, m.lift_speed_mm_min, m.retract_speed_mm_min] {
                    out.u16(if last { word(v) } else { 0 });
                }
                out.u16(pwm(d.pwm));
                out.bytes(BREAK);
                out.bytes(picture);
                out.bytes(BREAK);
            }
        }
    }
    out.bytes(FOOTER);
    if u32::try_from(out.buf.len()).is_err() {
        return Err(bad(
            "file size",
            format!("{} bytes; at most 4 GiB", out.buf.len()),
        ));
    }
    Ok(out.buf)
}

/// The 127-byte MDLP v2.1 settings block.
fn mdlp_v21_settings(out: &mut BeWriter, goo: &GooV3File, time_ms: u32) {
    let p = &goo.params;
    let start = out.buf.len();
    out.u32(goo.layers.len() as u32);
    out.u16(p.resolution_x);
    out.u16(p.resolution_y);
    for v in [
        p.platform_x_mm,
        p.platform_y_mm,
        p.layer_thickness_mm,
        p.exposure_s,
    ] {
        out.f32(v);
    }
    // 0: the light-off delay times the wait; 1: the three waits do.
    let light_off_mode = p.light_off_delay_s > 0.0
        && p.wait_before_lift_s == 0.0
        && p.wait_after_lift_s == 0.0
        && p.wait_after_retract_s == 0.0;
    out.u8(u8::from(!light_off_mode));
    for v in [
        p.light_off_delay_s,
        p.wait_before_lift_s,
        p.wait_after_lift_s,
        p.wait_after_retract_s,
        p.bottom_exposure_s,
    ] {
        out.f32(v);
    }
    out.u32(p.bottom_layers);
    for v in [
        p.bottom_lift_mm,
        p.bottom_lift_speed_mm_min,
        p.lift_mm,
        p.lift_speed_mm_min,
        p.bottom_retract_mm,
        p.bottom_retract_speed_mm_min,
        p.retract_mm,
        p.retract_speed_mm_min,
        p.bottom_lift2_mm,
        p.bottom_lift2_speed_mm_min,
        p.lift2_mm,
        p.lift2_speed_mm_min,
        p.bottom_retract2_mm,
        p.bottom_retract2_speed_mm_min,
        p.retract2_mm,
        p.retract2_speed_mm_min,
    ] {
        out.f32(v);
    }
    out.u16(p.bottom_pwm.min(255));
    out.u16(p.pwm.min(255));
    // Advance mode 0 when the layers are not all one height.
    let t = thicknesses(goo);
    let same = t.iter().all(|v| (v - t[0]).abs() < 1e-6);
    out.u8(u8::from(same));
    out.u32(time_ms);
    out.u32(MDLP_V21_LAYERS_AT);
    out.u8(1);
    debug_assert_eq!(out.buf.len() - start, 127);
}

/// The wait before the light comes on: the wait after the retract, or the
/// light-off delay when that is what the slice used.
fn wait_before_light(d: &LayerDefV3) -> f32 {
    d.wait_after_retract_s.max(d.light_off_delay_s)
}

fn round2(v: f32) -> f32 {
    (dec(v) * 100.0).round() as f32 / 100.0
}

/// Runs of one grey down each column (`grey` of each pixel; 0 is dark),
/// columns left to right: `u32` count, then `u16` first row, last row,
/// column and `u8` grey each.
fn column_runs(px: &[Run], h: usize, grey: impl Fn(u8) -> u8) -> Vec<u8> {
    let pieces = column_pieces(px, h, grey);
    let mut out = Vec::with_capacity(4 + pieces.len() * 7);
    out.extend_from_slice(
        &u32::try_from(pieces.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    for (x, start, end, g) in pieces {
        for v in [start, end, x] {
            out.extend_from_slice(&(v as u16).to_be_bytes());
        }
        out.push(g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::BeReader;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Run lists back to pixels (grey per run), from `r`.
    fn runs(r: &mut BeReader, w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0u8; w * h];
        for _ in 0..r.u32().unwrap() {
            let (y0, y1, x) = (r.u16().unwrap(), r.u16().unwrap(), r.u16().unwrap());
            let g = r.u8().unwrap();
            for y in y0..=y1 {
                px[usize::from(y) * w + usize::from(x)] = g;
            }
        }
        px
    }

    fn text(r: &mut BeReader) -> String {
        let len = r.u32().unwrap() as usize;
        let b = r.take(len).unwrap();
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    fn sample() -> (GooV3File, Vec<u8>) {
        let printer = PrinterProfile::custom("MKS", [6, 4], [50.0, 50.0], 30.0, [false; 2]);
        let mut a = vec![0u8; 24];
        a[1] = 255;
        a[7] = 255; // (1, 0) and (1, 1): one run
        a[6 * 3 + 4] = 100; // grey 6
        a[6 * 2 + 5] = 200; // grey 12
        (test_goo(&printer, vec![a.clone(), vec![0; 24]]), a)
    }

    #[test]
    fn gr1_v2_files_hold_text_settings_and_grey_runs() {
        let (goo, a) = sample();
        for (kind, per) in [(Kind::Gr1V2, 1), (Kind::MdlpV2, 1), (Kind::Gr1V21, 4)] {
            let d = makerbase_v2(&goo, kind, &|_| ()).unwrap();
            assert!(d.starts_with(b"V2\0\x07MKSDLP\0"));
            assert!(d.ends_with(FOOTER));
            let mut r = BeReader::at(&d, 11 + SMALL_PREVIEW_LEN + BIG_PREVIEW_LEN + 4);
            assert_eq!(r.u16().unwrap(), 2 * per);
            assert_eq!([r.u16().unwrap(), r.u16().unwrap()], [6, 4]);
            assert_eq!(text(&mut r), "0.30");
            assert_eq!(text(&mut r), "0.20");
            for _ in 0..4 {
                text(&mut r);
            }
            r.take(2 * 8 + 1).unwrap();
            assert_eq!(r.u32().unwrap(), u32::from(2 * per));
            r.u32().unwrap();
            let mut first = Vec::new();
            for k in 0..per {
                assert_eq!((r.u16().unwrap(), r.u32().unwrap()), (0, 5));
                let z = text(&mut r);
                assert_eq!(z, format!("{:.2}", dec(goo.layers[0].def.z_mm)));
                text(&mut r);
                text(&mut r);
                let lift = r.u16().unwrap();
                assert_eq!(lift == 0, k + 1 < per, "only the last picture moves");
                r.take(6 + 2).unwrap();
                first.push(runs(&mut r, 6, 4));
                r.take(2).unwrap();
            }
            if per == 1 {
                let want: Vec<u8> = a.iter().map(|v| v >> 4).collect();
                assert!(first[0] == want, "{kind:?}");
            } else {
                // Grey 12 is in all four pictures, grey 6 in the last two.
                let count = |k: usize| first[k].iter().filter(|&&v| v == 15).count();
                assert_eq!((0..4).map(count).collect::<Vec<_>>(), [3, 3, 4, 4]);
            }
        }
    }

    #[test]
    fn mdlp_v21_files_hold_fixed_settings_blocks() {
        let (goo, a) = sample();
        let d = makerbase_v2(&goo, Kind::MdlpV21, &|_| ()).unwrap();
        assert!(d.starts_with(b"V2.1\x07MKSDLP\0"));
        assert!(d.ends_with(FOOTER));
        let mut r = BeReader::at(&d, 195_128);
        assert_eq!(r.u32().unwrap(), 2);
        assert_eq!([r.u16().unwrap(), r.u16().unwrap()], [6, 4]);
        let p = &goo.params;
        assert_eq!(r.f32().unwrap(), p.platform_x_mm);
        let mut r = BeReader::at(&d, 195_128 + 113);
        assert_eq!(r.u16().unwrap(), p.bottom_pwm.min(255));
        let mut r = BeReader::at(&d, 195_128 + 122);
        assert_eq!(r.u32().unwrap(), MDLP_V21_LAYERS_AT);
        assert_eq!(r.u8().unwrap(), 1);
        assert_eq!(r.pos(), MDLP_V21_LAYERS_AT as usize);
        assert_eq!(r.u16().unwrap(), 0);
        assert_eq!(r.f32().unwrap(), 20.0);
        assert_eq!(r.f32().unwrap(), goo.layers[0].def.z_mm);
        r.take(4 * 13).unwrap();
        r.u16().unwrap();
        assert_eq!(r.take(2).unwrap(), BREAK);
        assert!(runs(&mut r, 6, 4) == a);
        assert_eq!(r.take(2).unwrap(), BREAK);
    }
}
