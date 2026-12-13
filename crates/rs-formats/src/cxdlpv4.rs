//! Creality Halot Mage and Mage Pro `.cxdlpv4` print files (CXDLP
//! version 4), made from a sliced GOO file's layers.
//!
//! The start is big-endian: `u32` 9, `CXSW3DV2\0`, `u16` version 4, the
//! printer's model code (`u32` length with the closing zero, text, zero).
//! Everything after it is little-endian, each block straight after the
//! last:
//!
//! * Header: `u16` resolution X and Y; `f32` bed X, Y, Z, model height and
//!   layer height; `u32` bottom layers, thumbnail offset, layer table
//!   offset, layer count, preview offset, print time (s), projector type
//!   0, print-settings offset and size (68), anti-aliasing 0; `u16` light
//!   power and bottom light power (0–255); `u32` key 0, slice-settings
//!   offset and size (76).
//! * Thumbnail 120² and preview 300²: `u32` width, height, data offset,
//!   data size, four zeros, then the picture as 16-bit colour runs.
//! * Print settings (17 values): bottom lift, its speed, lift, its speed,
//!   retract speed, volume (ml), weight (g), cost, bottom and normal
//!   light-off waits, `u32` bottom layers, exposure, bottom exposure, three
//!   slow-section values, `u32` 0.
//! * Slice settings (19 values): the second lift stage (bottom height and
//!   speed, height and speed, retract height and speed), the wait after the
//!   lift, `u32` per-layer flag, minutes since 1970, anti-aliasing and
//!   software version, the waits after the retract and before the lift,
//!   the wait after the second lift, bottom and normal exposure, `u32`
//!   transition layers and two zeros.
//! * Layer table, 40 bytes a layer: `f32` Z, exposure, light-off wait;
//!   `u32` where the layer starts, its size, data type, centroid distance,
//!   lit pixel count, two zeros.
//! * Each layer: 11 `f32` (lift, its speed, second lift, its speed,
//!   retract speed, second retract height and speed, waits before the
//!   lift, after it and after the retract, light power 0–255), then the
//!   whole screen as CTB's 7-bit grey runs, row after row.
//! * A CRC-32 of everything before it (as `.cxdlp`), big-endian.
//!
//! Units are mm, mm/min and seconds. The layer image keeps the GOO file's
//! orientation, as the other formats here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::chitu::rle_ctb;
use crate::creality::{crc, model_code};
use crate::goo::v3::GooV3File;
use crate::images::layer_runs;
use crate::zips::{file_time_epoch_s, preview_rgb};
use crate::{FormatError, Result};

const MAGIC: &[u8] = b"CXSW3DV2\0";
const VERSION: u16 = 4;
const PRINT_LEN: u32 = 68;
const SLICE_LEN: u32 = 76;
const LAYER_DEF_LEN: usize = 40;
const LAYER_HEAD_LEN: usize = 44;
const PICTURE_HEAD_LEN: usize = 32;

/// The models that read version 4.
const V4_MODELS: &[&str] = &["CL-103L", "CL-103"];

struct Le(Vec<u8>);

impl Le {
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn at(&self) -> u32 {
        self.0.len() as u32
    }
}

/// A `.cxdlpv4` file of `goo`'s layers, for a Halot Mage or Mage Pro.
/// Layers are encoded on all cores; `progress` hears 0..=1.
pub fn cxdlp_v4(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let name = goo.header.printer_name.text();
    let model = model_code(&name, [p.resolution_x, p.resolution_y])
        .filter(|m| V4_MODELS.contains(m))
        .ok_or_else(|| {
            bad(
                "printer",
                format!(
                    "'{name}' ({} × {} pixels) is not a Creality Halot Mage or Mage Pro",
                    p.resolution_x, p.resolution_y
                ),
            )
        })?;
    let n = goo.layers.len();
    if n == 0 {
        return Err(bad("layer count", "the file has no layers".into()));
    }
    let done = AtomicUsize::new(0);
    // Each layer's runs and lit pixel count.
    let layers: Vec<(Vec<u8>, u32)> = (0..n)
        .into_par_iter()
        .map(|i| {
            let runs = layer_runs(goo, i)?;
            let lit: u64 = runs
                .iter()
                .filter(|r| r.value != 0)
                .map(|r| u64::from(r.length))
                .sum();
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok((rle_ctb(&runs), u32::try_from(lit).unwrap_or(u32::MAX)))
        })
        .collect::<Result<_>>()?;
    let total = 4096 + layers.iter().map(|l| l.0.len() + 84).sum::<usize>();
    if u32::try_from(total).is_err() {
        return Err(bad(
            "file size",
            format!("about {total} bytes; at most 4 GiB"),
        ));
    }

    let mut w = Le(Vec::with_capacity(total));
    w.0.extend_from_slice(&(MAGIC.len() as u32).to_be_bytes());
    w.0.extend_from_slice(MAGIC);
    w.0.extend_from_slice(&VERSION.to_be_bytes());
    w.0.extend_from_slice(&(model.len() as u32 + 1).to_be_bytes());
    w.0.extend_from_slice(model.as_bytes());
    w.0.push(0);

    let first = &goo.layers[0].def;
    let top = goo.layers.last().map_or(0.0, |l| l.def.z_mm);
    let pwm = |v: u16| v.min(255);
    let volume_ml = p.volume_mm3 / 1000.0;
    let thumbnail = picture(&preview_rgb(goo, 120, 120), 120, 120);
    let preview = picture(&preview_rgb(goo, 300, 300), 300, 300);
    // Where each block starts: straight after the header.
    let head_end = w.at() + 0x50;
    let thumbnail_at = head_end;
    let preview_at = thumbnail_at + (PICTURE_HEAD_LEN + thumbnail.len()) as u32;
    let print_at = preview_at + (PICTURE_HEAD_LEN + preview.len()) as u32;
    let slice_at = print_at + PRINT_LEN;
    let table_at = slice_at + SLICE_LEN;
    let layers_at = table_at + (n * LAYER_DEF_LEN) as u32;

    w.u16(p.resolution_x);
    w.u16(p.resolution_y);
    for v in [
        p.platform_x_mm,
        p.platform_y_mm,
        p.platform_z_mm,
        top,
        p.layer_thickness_mm,
    ] {
        w.f32(v);
    }
    w.u32(p.bottom_layers);
    w.u32(thumbnail_at);
    w.u32(table_at);
    w.u32(n as u32);
    w.u32(preview_at);
    w.u32(p.print_time_s);
    w.u32(0); // projector type
    w.u32(print_at);
    w.u32(PRINT_LEN);
    w.u32(0); // anti-aliasing
    w.u16(pwm(p.pwm));
    w.u16(pwm(p.bottom_pwm));
    w.u32(0); // no encryption
    w.u32(slice_at);
    w.u32(SLICE_LEN);
    debug_assert_eq!(w.at(), head_end);

    for (at, (data, side)) in [
        (thumbnail_at, (&thumbnail, 120)),
        (preview_at, (&preview, 300)),
    ] {
        w.u32(side);
        w.u32(side);
        w.u32(at + PICTURE_HEAD_LEN as u32);
        w.u32(data.len() as u32);
        for _ in 0..4 {
            w.u32(0);
        }
        w.0.extend_from_slice(data);
    }

    debug_assert_eq!(w.at(), print_at);
    for v in [
        p.bottom_lift_mm,
        p.bottom_lift_speed_mm_min,
        p.lift_mm,
        p.lift_speed_mm_min,
        // One retract speed for bottom and normal layers alike.
        p.shared_retract_speed_mm_min(),
        volume_ml,
        p.weight_g,
        p.price,
        first.light_off_delay_s,
        p.light_off_delay_s,
    ] {
        w.f32(v);
    }
    w.u32(p.bottom_layers);
    for v in [p.exposure_s, p.bottom_exposure_s, 0.0, 0.0, 0.0] {
        w.f32(v);
    }
    w.u32(0);

    debug_assert_eq!(w.at(), slice_at);
    for v in [
        p.bottom_lift2_mm,
        p.bottom_lift2_speed_mm_min,
        p.lift2_mm,
        p.lift2_speed_mm_min,
        p.retract2_mm,
        p.retract2_speed_mm_min,
        p.wait_after_lift_s,
    ] {
        w.f32(v);
    }
    let minutes = file_time_epoch_s(goo).map_or(0, |s| u32::try_from(s / 60).unwrap_or(0));
    for v in [0, minutes, 0, 0] {
        w.u32(v);
    }
    for v in [
        p.wait_after_retract_s,
        p.wait_before_lift_s,
        0.0,
        p.bottom_exposure_s,
        p.exposure_s,
    ] {
        w.f32(v);
    }
    for v in [u32::from(p.transition_layers), 0, 0] {
        w.u32(v);
    }

    debug_assert_eq!(w.at(), table_at);
    let mut at = layers_at;
    for (l, (data, lit)) in goo.layers.iter().zip(&layers) {
        let d = &l.def;
        let size = (LAYER_HEAD_LEN + data.len()) as u32;
        w.f32(d.z_mm);
        w.f32(d.exposure_s);
        w.f32(d.light_off_delay_s);
        for v in [at, size, 0, 0, *lit, 0, 0] {
            w.u32(v);
        }
        at += size;
    }

    debug_assert_eq!(w.at(), layers_at);
    for (l, (data, _)) in goo.layers.iter().zip(&layers) {
        let d = &l.def;
        for v in [
            d.lift_mm,
            d.lift_speed_mm_min,
            d.lift2_mm,
            d.lift2_speed_mm_min,
            d.retract_speed_mm_min,
            d.retract2_mm,
            d.retract2_speed_mm_min,
            d.wait_before_lift_s,
            d.wait_after_lift_s,
            d.wait_after_retract_s,
            f32::from(pwm(d.pwm)),
        ] {
            w.f32(v);
        }
        w.0.extend_from_slice(data);
    }
    let sum = crc(&w.0);
    w.0.extend_from_slice(&sum.to_be_bytes());
    Ok(w.0)
}

/// A `width`×`height` RGB picture as 16-bit colour runs (red in bits
/// 11–15, green 6–10, blue 0–4, little-endian): a pixel alone or twice
/// as itself, three or more as the colour with bit 5 set then
/// `0x3000 | (count − 1)`, at most 4095 a run.
fn picture(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
    let colours: Vec<u16> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .take(width * height)
        .map(|&[r, g, b]| (u16::from(r & 0xF8) << 8) | (u16::from(g >> 3) << 6) | u16::from(b >> 3))
        .collect();
    let mut out = Vec::new();
    for run in colours
        .chunk_by(|a, b| a == b)
        .flat_map(|r| r.chunks(0xFFF))
    {
        let c = run[0];
        match run.len() {
            1 => out.extend_from_slice(&c.to_le_bytes()),
            2 => {
                out.extend_from_slice(&c.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            k => {
                out.extend_from_slice(&(c | 0x20).to_le_bytes());
                out.extend_from_slice(&((k as u16 - 1) | 0x3000).to_le_bytes());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }
    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    /// CTB 7-bit runs back to pixel values (×2).
    fn decode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            i += 1;
            if b & 0x80 == 0 {
                out.push(b << 1);
                continue;
            }
            let first = data[i];
            let (extra, mut n) = match first {
                0..0x80 => (0, u32::from(first)),
                0x80..0xC0 => (1, u32::from(first & 0x3F)),
                0xC0..0xE0 => (2, u32::from(first & 0x1F)),
                _ => (3, u32::from(first & 0x0F)),
            };
            i += 1;
            for _ in 0..extra {
                n = n << 8 | u32::from(data[i]);
                i += 1;
            }
            out.extend(std::iter::repeat_n((b & 0x7F) << 1, n as usize));
        }
        out
    }

    #[test]
    fn mage_files_hold_settings_layers_and_a_checksum() {
        let printer = PrinterProfile::custom(
            "Halot Mage",
            [7680, 4320],
            [29.7, 29.7],
            230.0,
            [true, false],
        );
        let n = 7680 * 4320;
        let mut a = vec![0u8; n];
        a[7680 * 10 + 20..7680 * 10 + 60].fill(255);
        a[7680 * 11 + 5] = 128;
        let goo = test_goo(&printer, vec![a.clone(), vec![0; n]]);
        let d = cxdlp_v4(&goo, &|_| ()).unwrap();
        assert_eq!(&d[..4], &[0, 0, 0, 9]);
        assert_eq!(&d[4..13], MAGIC);
        assert_eq!(&d[13..15], &[0, 4]);
        assert_eq!(&d[15..19], &[0, 0, 0, 8]);
        assert_eq!(&d[19..27], b"CL-103L\0");
        let b = 27;
        assert_eq!(&d[b..b + 4], &[0x00, 0x1E, 0xE0, 0x10]);
        assert_eq!(u32_at(&d, b + 0x24), 2, "layer count");
        assert_eq!(u32_at(&d, b + 0x38), 68);
        assert_eq!(u32_at(&d, b + 0x4C), 76);
        let thumbnail_at = u32_at(&d, b + 0x1C) as usize;
        assert_eq!(thumbnail_at, b + 0x50);
        assert_eq!(u32_at(&d, thumbnail_at), 120);
        assert_eq!(u32_at(&d, thumbnail_at + 8) as usize, thumbnail_at + 32);
        let preview_at = u32_at(&d, b + 0x28) as usize;
        assert_eq!(
            preview_at,
            thumbnail_at + 32 + u32_at(&d, thumbnail_at + 12) as usize
        );
        assert_eq!(u32_at(&d, preview_at), 300);
        let print_at = u32_at(&d, b + 0x34) as usize;
        let p = &goo.params;
        assert_eq!(f32_at(&d, print_at + 8), p.lift_mm);
        assert_eq!(u32_at(&d, print_at + 40), p.bottom_layers);
        assert_eq!(f32_at(&d, print_at + 44), p.exposure_s);
        let slice_at = u32_at(&d, b + 0x48) as usize;
        assert_eq!(slice_at, print_at + 68);
        assert_eq!(f32_at(&d, slice_at + 60), p.exposure_s);
        assert_eq!(u32_at(&d, slice_at + 64), u32::from(p.transition_layers));
        let table_at = u32_at(&d, b + 0x20) as usize;
        assert_eq!(table_at, slice_at + 76);
        // Each layer decodes back to its pixels (7 bits) and is counted.
        for (i, want) in [a, vec![0; n]].iter().enumerate() {
            let rec = table_at + 40 * i;
            assert_eq!(f32_at(&d, rec), goo.layers[i].def.z_mm);
            let (at, size) = (u32_at(&d, rec + 12) as usize, u32_at(&d, rec + 16) as usize);
            assert_eq!(u32_at(&d, rec + 28), if i == 0 { 41 } else { 0 });
            assert_eq!(f32_at(&d, at), goo.layers[i].def.lift_mm);
            let got = decode(&d[at + 44..at + size]);
            assert!(got.iter().zip(want).all(|(g, w)| *g == w & 0xFE) && got.len() == n);
            if i == 1 {
                assert_eq!(at + size, d.len() - 4);
            }
        }
        let end = d.len() - 4;
        assert_eq!(&d[end..], &crc(&d[..end]).to_be_bytes());
        // Another printer is refused.
        let other = PrinterProfile::custom("Saturn", [8, 4], [50.0, 50.0], 30.0, [false; 2]);
        let goo = test_goo(&other, vec![vec![0; 32]]);
        assert!(cxdlp_v4(&goo, &|_| ()).is_err());
    }

    #[test]
    fn pictures_are_colour_runs() {
        let mut rgb = vec![0u8; 3 * 5000];
        rgb[0..3].copy_from_slice(&[255, 255, 255]);
        let d = picture(&rgb, 5000, 1);
        // White alone, then 4999 black pixels as 4095 + 904.
        assert_eq!(
            d,
            [0xDF, 0xFF, 0x20, 0x00, 0xFE, 0x3F, 0x20, 0x00, 0x87, 0x33]
        );
    }
}
