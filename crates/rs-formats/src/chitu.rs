//! Chitu-family print files made from a sliced GOO file: the classic
//! ChiTu V2 container (`.cbddlp` / `.photon`: older Elegoo Mars, Anycubic
//! Photon, EPAX …), classic CTB v2 and v3 (`.ctb`: Elegoo Mars 2, Mars C,
//! Mars Pro, Mars RGB V2 …), Voxelab's `.fdg` and older Phrozen printers'
//! `.phz`. CTB v4, which only Chitu's own library writes, is not.
//!
//! All are little-endian and built the same way: a header, a
//! print-parameter block, two RGB15 previews (each behind a 32-byte
//! header), the machine name (CTB / FDG / PHZ only), one 36-byte
//! definition per layer, then the layer images back to back.
//!
//! **Orientation.** These printers' images are the *transpose* of the GOO
//! frame: image row `j` is GOO column `j`, read top to bottom. The header's
//! resolution and bed size are swapped to match (`ResolutionX` = GOO rows).
//! This is for non-rotated printers (the screen is walked column by
//! column); rotated printers are not supported by the slicer. This writer
//! transposes exactly: every row is kept.
//!
//! **ChiTu V2** (`.cbddlp` / `.photon`, magic `0x12FD0019`):
//!
//! | Offset | Size | Content |
//! |---|---|---|
//! | 0 | 8 | magic, version 2 |
//! | 8 | 104 | header (see [`chitu_v2`]) |
//! | 112 | 32 + 600·600·2 | large preview |
//! | … | 32 + 200·200·2 | small preview |
//! | … | 60 | print parameters |
//! | … | 36 · layers · AA | layer definitions, one table per AA level |
//! | … | … | layer images: per layer, its AA levels in order |
//!
//! Each AA level of a layer is a 1-bit run stream: one byte per run, bit 7
//! = lit, bits 0–6 = length 1…125. Level `a` of `n` lights a pixel brighter
//! than `trunc(255 − (a + 1) · 255 / n)`, so with one level any non-black
//! pixel is lit.
//!
//! **CTB** (`.ctb`, magic `0x12FD0086`, version 2 or 3): see [`ctb`].
//!
//! **FDG** (`.fdg`, magic `0xBD3C7AC8`) and **PHZ** (`.phz`, magic
//! `0x9FDA83AE`): header (76 / 72 bytes), print parameters (140 / 144),
//! two 200×106 previews, machine name, one layer table, images. Images are
//! 7-bit grey runs: a byte with bit 7 set starts a run of grey `b & 0x7F`
//! (pixel ÷ 2, at most 124), each following byte below 0x80 adds that many
//! more pixels (at most 125 per byte). FDG images are not encrypted; PHZ
//! images are XOR-encrypted per layer with key [`PHZ_SEED`] (see
//! [`phz_crypt`]).
//!
//! Values with no GOO counterpart: weight is written as the volume
//! (1 g/ml); the "light-off" time is the larger of the GOO wait after
//! retract and the GOO light-off delay; lift distance is the sum of both
//! lift stages, at the first stage's speed.

use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::goo::rle::Run;
use crate::goo::v3::GooV3File;
use crate::images::{keyed_runs, layer_column_runs};
use crate::zips::{file_time_epoch_s, preview_rgb};
use crate::{FormatError, Result};

/// File endings written here. `.cbddlp` and `.photon` are the same format
/// ([`chitu_v2`]); `.fdg` is [`fdg`], `.phz` is [`phz`].
pub const ENDINGS: &[&str] = &["cbddlp", "photon", "ctb", "fdg", "phz"];

pub const CHITU_V2_MAGIC: u32 = 0x12FD_0019;
pub const CTB_MAGIC: u32 = 0x12FD_0086;
/// The key CTB layer images are encrypted with (ASCII "mngo"; 0 would
/// mean unencrypted).
pub const CTB_SEED: u32 = 0x6F67_6E6D;
pub const FDG_MAGIC: u32 = 0xBD3C_7AC8;
pub const PHZ_MAGIC: u32 = 0x9FDA_83AE;
const VERSION: u32 = 2;
/// Key PHZ layer images are encrypted with (stored in the print parameters).
pub const PHZ_SEED: u32 = 0x6F67_6E6D;
/// Most anti-aliasing levels a ChiTu V2 file may hold.
pub const MAX_AA_LEVELS: u8 = 16;

/// Preview sizes (large, small) of a ChiTu V2 file.
pub const V2_PREVIEWS: [(usize, usize); 2] = [(600, 600), (200, 200)];
/// Preview sizes of FDG and PHZ files.
pub const FDG_PHZ_PREVIEWS: [(usize, usize); 2] = [(200, 106), (200, 106)];
/// CTB v2 and v3 preview sizes (large, small).
pub const CTB_PREVIEWS: [[(usize, usize); 2]; 2] =
    [[(210, 210), (200, 200)], [(400, 300), (200, 125)]];

const V2_HEADER_END: usize = 8 + 104;
const V2_PARAMS_LEN: usize = 60;
const CTB_SLICER_LEN: usize = 76;
/// The per-layer settings CTB v3 puts before each image.
const CTB_LAYER_EX_LEN: usize = 84;
const FDG_HEADER_LEN: usize = 76;
const FDG_PARAMS_LEN: usize = 140;
const PHZ_HEADER_LEN: usize = 72;
const PHZ_PARAMS_LEN: usize = 144;
const PREVIEW_HEADER_LEN: usize = 32;
const LAYER_DEF_LEN: usize = 36;
/// Projection type 1: LCD with X mirror (0 would be a cast/DLP machine).
const PROJECTOR_LCD: u32 = 1;
/// Longest run one byte holds in all three image encodings.
const MAX_RUN: usize = 125;
/// Brightest 7-bit grey FDG / PHZ store.
const MAX_GREY7: u8 = 124;

/// Little-endian writer.
struct Le(Vec<u8>);

impl Le {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn zeros(&mut self, words: usize) {
        self.0.resize(self.0.len() + 4 * words, 0);
    }
    fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
}

/// A ChiTu V2 file (`.cbddlp` / `.photon`) with `aa_levels` (1…16)
/// anti-aliasing levels; `progress` hears 0..=1 while layers are encoded.
///
/// Header after magic and version: bed X, Y, Z (mm), 2 × 0, total height,
/// layer height, exposure, bottom exposure, light-off (s), bottom layers,
/// resolution X, Y, offsets of the large preview, the layer table, layer
/// count, small preview offset, print time (s), projector type 1, print
/// parameter offset and size (60), AA levels, u16 PWM and bottom PWM,
/// 3 × 0. Print parameters: bottom lift (mm), bottom lift speed (mm/min),
/// lift, lift speed, retract speed, volume (ml), weight (g), price,
/// bottom light-off, light-off (s), bottom layers, 4 × 0. Layer
/// definition: Z (mm), exposure, light-off (s), image offset, image size,
/// 4 × 0.
pub fn chitu_v2(
    goo: &GooV3File,
    aa_levels: u8,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    if !(1..=MAX_AA_LEVELS).contains(&aa_levels) {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "anti-aliasing levels",
            detail: format!("{aa_levels}; expected 1 to {MAX_AA_LEVELS}"),
        });
    }
    let aa = usize::from(aa_levels);
    // Per layer: every AA level's runs, and where each level starts and ends.
    let images = encode_layers(goo, progress, |_, px| {
        let mut out = Vec::new();
        let mut bounds = Vec::with_capacity(aa + 1);
        for a in 0..aa {
            bounds.push(out.len());
            rle_mono(px, v2_threshold(a, aa), &mut out);
        }
        bounds.push(out.len());
        (out, bounds)
    })?;
    let p = &goo.params;
    let n = images.len();
    let [large, small] = V2_PREVIEWS.map(|(w, h)| PREVIEW_HEADER_LEN + w * h * 2);
    let small_at = V2_HEADER_END + large;
    let params_at = small_at + small;
    let defs_at = params_at + V2_PARAMS_LEN;
    let data_at = defs_at + LAYER_DEF_LEN * n * aa;
    let total = data_at + images.iter().map(|i| i.0.len()).sum::<usize>();
    check_size(total)?;

    let mut w = Le(Vec::with_capacity(total));
    w.u32(CHITU_V2_MAGIC);
    w.u32(VERSION);
    let [bed_x, bed_y, bed_z] = bed(goo);
    w.f32(bed_x);
    w.f32(bed_y);
    w.f32(bed_z);
    w.zeros(2);
    w.f32(total_height(goo));
    w.f32(p.layer_thickness_mm);
    w.f32(p.exposure_s);
    w.f32(p.bottom_exposure_s);
    w.f32(p.wait_after_retract_s.max(p.light_off_delay_s));
    w.u32(p.bottom_layers);
    let [res_x, res_y] = resolution(goo);
    w.u32(res_x);
    w.u32(res_y);
    w.u32(V2_HEADER_END as u32);
    w.u32(defs_at as u32);
    w.u32(n as u32);
    w.u32(small_at as u32);
    w.u32(p.print_time_s);
    w.u32(PROJECTOR_LCD);
    w.u32(params_at as u32);
    w.u32(V2_PARAMS_LEN as u32);
    w.u32(u32::from(aa_levels));
    w.u16(p.pwm);
    w.u16(p.bottom_pwm);
    w.zeros(3);
    debug_assert_eq!(w.0.len(), V2_HEADER_END);

    let mut at = V2_HEADER_END;
    for (pw, ph) in V2_PREVIEWS {
        let block = preview_block(goo, at, pw, ph);
        at += block.len();
        w.bytes(&block);
    }

    print_params(&mut w, goo);
    debug_assert_eq!(w.0.len(), defs_at);

    for a in 0..aa {
        let mut at = data_at;
        for (i, (image, bounds)) in images.iter().enumerate() {
            layer_def(&mut w, goo, i, at + bounds[a], bounds[a + 1] - bounds[a]);
            at += image.len();
        }
    }
    for (image, _) in &images {
        w.bytes(image);
    }
    debug_assert_eq!(w.0.len(), total);
    Ok(w.0)
}

/// A classic CTB file, `version` 2 or 3; `progress` hears 0..=1 while
/// layers are encoded.
///
/// The header is [`chitu_v2`]'s with magic `0x12FD0086`, AA level 1, the
/// encryption key [`CTB_SEED`] in place of its first trailing zero, then
/// the slicer block's offset and size (76). After the print parameters
/// come the slicer block (7 × 0, machine name offset and length, flags
/// 7 (v2) or `0x2000000F` (v3: per-layer settings), file time in minutes,
/// 1 (v2) or 4 (v3), version bytes `00 03 06 01`, 2 × 0, transition
/// layers, 3 × 0), the machine name, the layer table and the images.
///
/// Images are 7-bit grey runs: a lone pixel is its grey (`pixel >> 1`);
/// a longer run is `0x80 | grey` then its length in 1 to 4 bytes (below
/// 0x80: one byte; below 2¹⁴: `0x80 | n >> 8`, `n & 0xFF`; below 2²¹: `0xC0
/// | n >> 16` and two bytes; else `0xE0 | n >> 24` and three bytes). Each
/// image is then encrypted ([`ctb_crypt`]). In v3 each image is preceded
/// by 84 bytes of its layer's settings: the 36-byte definition, the size
/// with these bytes, lift distance and speed, 2 × 0, retract speed, 5 × 0
/// and the light power (0–255).
pub fn ctb(goo: &GooV3File, version: u32, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    if !(2..=3).contains(&version) {
        return Err(FormatError::BadValue {
            offset: 4,
            what: "CTB version",
            detail: format!("{version}; expected 2 or 3"),
        });
    }
    let v3 = version == 3;
    let images = encode_layers(goo, progress, |i, px| {
        let mut out = rle_ctb(px);
        ctb_crypt(&mut out, CTB_SEED, i as u32);
        out
    })?;
    let p = &goo.params;
    let n = images.len();
    let name = goo.header.printer_name.text();
    let ex = if v3 { CTB_LAYER_EX_LEN } else { 0 };
    let [large, small] = CTB_PREVIEWS[usize::from(v3)].map(|(w, h)| PREVIEW_HEADER_LEN + w * h * 2);
    let small_at = V2_HEADER_END + large;
    let params_at = small_at + small;
    let slicer_at = params_at + V2_PARAMS_LEN;
    let name_at = slicer_at + CTB_SLICER_LEN;
    let defs_at = name_at + name.len();
    let data_at = defs_at + LAYER_DEF_LEN * n;
    let total = data_at + images.iter().map(|i| ex + i.len()).sum::<usize>();
    check_size(total)?;

    let mut w = Le(Vec::with_capacity(total));
    w.u32(CTB_MAGIC);
    w.u32(version);
    let [bed_x, bed_y, bed_z] = bed(goo);
    w.f32(bed_x);
    w.f32(bed_y);
    w.f32(bed_z);
    w.zeros(2);
    w.f32(total_height(goo));
    w.f32(p.layer_thickness_mm);
    w.f32(p.exposure_s);
    w.f32(p.bottom_exposure_s);
    w.f32(p.wait_after_retract_s.max(p.light_off_delay_s));
    w.u32(p.bottom_layers);
    let [res_x, res_y] = resolution(goo);
    w.u32(res_x);
    w.u32(res_y);
    w.u32(V2_HEADER_END as u32);
    w.u32(defs_at as u32);
    w.u32(n as u32);
    w.u32(small_at as u32);
    w.u32(p.print_time_s);
    w.u32(PROJECTOR_LCD);
    w.u32(params_at as u32);
    w.u32(V2_PARAMS_LEN as u32);
    w.u32(1); // anti-aliasing level: the grey runs carry it
    w.u16(p.pwm);
    w.u16(p.bottom_pwm);
    w.u32(CTB_SEED);
    w.u32(slicer_at as u32);
    w.u32(CTB_SLICER_LEN as u32);
    debug_assert_eq!(w.0.len(), V2_HEADER_END);

    let mut at = V2_HEADER_END;
    for (pw, ph) in CTB_PREVIEWS[usize::from(v3)] {
        let block = preview_block(goo, at, pw, ph);
        at += block.len();
        w.bytes(&block);
    }
    print_params(&mut w, goo);
    debug_assert_eq!(w.0.len(), slicer_at);

    w.zeros(7);
    w.u32(name_at as u32);
    w.u32(name.len() as u32);
    w.u32(if v3 { 0x2000_000F } else { 7 });
    w.u32(file_minutes(goo));
    w.u32(if v3 { 4 } else { 1 });
    w.bytes(&[0, 3, 6, 1]); // ChiTuBox version 1.6.3
    w.zeros(2);
    w.u32(u32::from(p.transition_layers));
    w.zeros(3);
    debug_assert_eq!(w.0.len(), name_at);
    w.bytes(name.as_bytes());

    let defs = |w: &mut Le, i: usize, at: usize, size: usize| {
        layer_def(w, goo, i, at, size);
        if v3 {
            // The table size field of the definition.
            let end = w.0.len();
            w.0[end - 12..end - 8].copy_from_slice(&(CTB_LAYER_EX_LEN as u32).to_le_bytes());
        }
    };
    let mut at = data_at;
    for (i, image) in images.iter().enumerate() {
        defs(&mut w, i, at + ex, image.len());
        at += ex + image.len();
    }
    let mut at = data_at;
    for (i, image) in images.iter().enumerate() {
        if v3 {
            let d = &goo.layers[i].def;
            let m = d.one_stage();
            defs(&mut w, i, at + ex, image.len());
            w.u32((ex + image.len()) as u32);
            w.f32(m.lift_mm);
            w.f32(m.lift_speed_mm_min);
            w.zeros(2);
            w.f32(m.retract_speed_mm_min);
            w.zeros(5);
            w.f32(f32::from(d.pwm));
        }
        w.bytes(image);
        at += ex + image.len();
    }
    debug_assert_eq!(w.0.len(), total);
    Ok(w.0)
}

/// Encrypt (or decrypt: XOR is its own inverse) one CTB layer image.
/// Byte `i` is XORed with byte `i mod 4` (low first) of a 32-bit key made
/// from the seed and the layer index, which grows by a seed-made step after
/// every 4 bytes. Seed 0 leaves the data unchanged.
pub fn ctb_crypt(data: &mut [u8], seed: u32, layer: u32) {
    if seed == 0 {
        return;
    }
    let step = seed.wrapping_mul(0x2D83_CDAC).wrapping_add(0xD8A8_3423);
    let mut key = layer
        .wrapping_mul(0x1E15_30CD)
        .wrapping_add(0xEC3D_47CD)
        .wrapping_mul(step);
    for chunk in data.chunks_mut(4) {
        for (b, k) in chunk.iter_mut().zip(key.to_le_bytes()) {
            *b ^= k;
        }
        key = key.wrapping_add(step);
    }
}

/// A Voxelab `.fdg` file (unencrypted 7-bit grey layers).
///
/// Header: magic, version 2, layer count, bottom layers, projector type 1,
/// bottom layers again, resolution X, Y, layer height, exposure, bottom
/// exposure, offsets of both previews and the layer table, print time,
/// AA level 1, u16 PWM and bottom PWM, 2 × 0. Print parameters: total
/// height, bed X, Y, Z, encryption key 0, the constants 1 and 76, volume,
/// weight, price, machine name offset and length, bottom light-off,
/// light-off, 0, the five motion values of [`chitu_v2`], 7 × 0, file time
/// (minutes since 1970), version bytes `00 00 07 01`, 6 × 0.
pub fn fdg(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let images = encode_layers(goo, progress, |_, px| rle_grey7(px))?;
    let p = &goo.params;
    let name = goo.header.printer_name.text();
    let at = TailOffsets::new(FDG_HEADER_LEN + FDG_PARAMS_LEN, name.len(), images.len());
    let total = at.data + images.iter().map(Vec::len).sum::<usize>();
    check_size(total)?;

    let mut w = Le(Vec::with_capacity(total));
    w.u32(FDG_MAGIC);
    w.u32(VERSION);
    w.u32(images.len() as u32);
    w.u32(p.bottom_layers);
    w.u32(PROJECTOR_LCD);
    w.u32(p.bottom_layers);
    let [res_x, res_y] = resolution(goo);
    w.u32(res_x);
    w.u32(res_y);
    w.f32(p.layer_thickness_mm);
    w.f32(p.exposure_s);
    w.f32(p.bottom_exposure_s);
    w.u32(at.previews[0] as u32);
    w.u32(at.previews[1] as u32);
    w.u32(at.defs as u32);
    w.u32(p.print_time_s);
    w.u32(1); // anti-aliasing level
    w.u16(p.pwm);
    w.u16(p.bottom_pwm);
    w.zeros(2);
    debug_assert_eq!(w.0.len(), FDG_HEADER_LEN);

    let [bed_x, bed_y, bed_z] = bed(goo);
    w.f32(total_height(goo));
    w.f32(bed_x);
    w.f32(bed_y);
    w.f32(bed_z);
    w.u32(0); // encryption key: none
    // Two constants of unknown meaning, present in every file.
    w.u32(1);
    w.u32(76);
    w.f32(volume_ml(goo));
    w.f32(volume_ml(goo));
    w.f32(p.price);
    w.u32(at.name as u32);
    w.u32(name.len() as u32);
    w.f32(p.bottom_wait_after_retract_s.max(p.light_off_delay_s));
    w.f32(p.wait_after_retract_s.max(p.light_off_delay_s));
    w.u32(0);
    motion_params(&mut w, goo);
    w.zeros(7);
    w.u32(file_minutes(goo));
    w.bytes(&[0, 0, 7, 1]); // ChiTuBox version 1.7.0
    w.zeros(6);
    debug_assert_eq!(w.0.len(), FDG_HEADER_LEN + FDG_PARAMS_LEN);

    write_tail(&mut w, goo, name.as_bytes(), &images, &at);
    debug_assert_eq!(w.0.len(), total);
    Ok(w.0)
}

/// An older Phrozen `.phz` file (7-bit grey layers, encrypted with
/// [`PHZ_SEED`]).
///
/// Header: magic, version 2, layer height, exposure, bottom exposure,
/// bottom layers, resolution X, Y, large preview offset, layer table
/// offset, layer count, small preview offset, print time, projector type 1,
/// AA level 1, u16 PWM and bottom PWM, 2 × 0. Print parameters: total
/// height, bed X, Y, Z, encryption key, bottom light-off, light-off,
/// bottom layers, 0, the five motion values of [`chitu_v2`], volume,
/// weight, price, 0, machine name offset and length, 6 × 0, the constant
/// 28, file time (minutes since 1970), AA level 1, version bytes
/// `00 03 06 01`, 6 × 0.
pub fn phz(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let images = encode_layers(goo, progress, |i, px| {
        let mut out = rle_grey7(px);
        phz_crypt(&mut out, PHZ_SEED, i as u32);
        out
    })?;
    let p = &goo.params;
    let name = goo.header.printer_name.text();
    let at = TailOffsets::new(PHZ_HEADER_LEN + PHZ_PARAMS_LEN, name.len(), images.len());
    let total = at.data + images.iter().map(Vec::len).sum::<usize>();
    check_size(total)?;

    let mut w = Le(Vec::with_capacity(total));
    w.u32(PHZ_MAGIC);
    w.u32(VERSION);
    w.f32(p.layer_thickness_mm);
    w.f32(p.exposure_s);
    w.f32(p.bottom_exposure_s);
    w.u32(p.bottom_layers);
    let [res_x, res_y] = resolution(goo);
    w.u32(res_x);
    w.u32(res_y);
    w.u32(at.previews[0] as u32);
    w.u32(at.defs as u32);
    w.u32(images.len() as u32);
    w.u32(at.previews[1] as u32);
    w.u32(p.print_time_s);
    w.u32(PROJECTOR_LCD);
    w.u32(1); // anti-aliasing level
    w.u16(p.pwm);
    w.u16(p.bottom_pwm);
    w.zeros(2);
    debug_assert_eq!(w.0.len(), PHZ_HEADER_LEN);

    let [bed_x, bed_y, bed_z] = bed(goo);
    w.f32(total_height(goo));
    w.f32(bed_x);
    w.f32(bed_y);
    w.f32(bed_z);
    w.u32(PHZ_SEED);
    w.f32(p.bottom_wait_after_retract_s.max(p.light_off_delay_s));
    w.f32(p.wait_after_retract_s.max(p.light_off_delay_s));
    w.u32(p.bottom_layers);
    w.u32(0);
    motion_params(&mut w, goo);
    w.f32(volume_ml(goo));
    w.f32(volume_ml(goo));
    w.f32(p.price);
    w.u32(0);
    w.u32(at.name as u32);
    w.u32(name.len() as u32);
    w.zeros(6);
    w.u32(28); // constant of unknown meaning, present in every file
    w.u32(file_minutes(goo));
    w.u32(1); // anti-aliasing level
    w.bytes(&[0, 3, 6, 1]); // ChiTuBox version 1.6.3
    w.zeros(6);
    debug_assert_eq!(w.0.len(), PHZ_HEADER_LEN + PHZ_PARAMS_LEN);

    write_tail(&mut w, goo, name.as_bytes(), &images, &at);
    debug_assert_eq!(w.0.len(), total);
    Ok(w.0)
}

/// Encrypt (or decrypt: XOR is its own inverse) one PHZ layer image.
/// Byte `i` is XORed with byte `i mod 4` (low first) of a 32-bit key that
/// starts from the seed and layer index and advances after every 4 bytes.
/// Seed 0 leaves the data unchanged.
pub fn phz_crypt(data: &mut [u8], seed: u32, layer: u32) {
    if seed == 0 {
        return;
    }
    let s = seed % 0x4324;
    let step = s.wrapping_mul(0x34A3_2231);
    let mut key = s
        .wrapping_mul(layer ^ 0x3FAD_2212)
        .wrapping_mul(0x4910_913D);
    for chunk in data.chunks_mut(4) {
        for (b, k) in chunk.iter_mut().zip(key.to_le_bytes()) {
            *b ^= k;
        }
        key = key.wrapping_add(step);
    }
}

/// Where the parts FDG and PHZ share start.
struct TailOffsets {
    previews: [usize; 2],
    name: usize,
    defs: usize,
    data: usize,
}

impl TailOffsets {
    fn new(start: usize, name_len: usize, layers: usize) -> Self {
        let [a, b] = FDG_PHZ_PREVIEWS.map(|(w, h)| PREVIEW_HEADER_LEN + w * h * 2);
        let name = start + a + b;
        let defs = name + name_len;
        Self {
            previews: [start, start + a],
            name,
            defs,
            data: defs + LAYER_DEF_LEN * layers,
        }
    }
}

/// Previews, machine name, layer table and images (FDG and PHZ).
fn write_tail(w: &mut Le, goo: &GooV3File, name: &[u8], images: &[Vec<u8>], at: &TailOffsets) {
    for ((pw, ph), start) in FDG_PHZ_PREVIEWS.into_iter().zip(at.previews) {
        debug_assert_eq!(w.0.len(), start);
        w.bytes(&preview_block(goo, start, pw, ph));
    }
    w.bytes(name);
    let mut data = at.data;
    for (i, image) in images.iter().enumerate() {
        layer_def(w, goo, i, data, image.len());
        data += image.len();
    }
    for image in images {
        w.bytes(image);
    }
}

/// The 60-byte print parameters of ChiTu V2 and CTB: the motion values,
/// volume (ml), weight (g, as the volume), price, bottom light-off and
/// light-off (s), bottom layers, 4 × 0.
fn print_params(w: &mut Le, goo: &GooV3File) {
    let p = &goo.params;
    motion_params(w, goo);
    w.f32(volume_ml(goo));
    w.f32(volume_ml(goo));
    w.f32(p.price);
    w.f32(p.bottom_wait_after_retract_s.max(p.light_off_delay_s));
    w.f32(p.wait_after_retract_s.max(p.light_off_delay_s));
    w.u32(p.bottom_layers);
    w.zeros(4);
}

/// Bottom lift, bottom lift speed, lift, lift speed, retract speed.
fn motion_params(w: &mut Le, goo: &GooV3File) {
    let p = &goo.params;
    let (bottom, normal) = (p.bottom_one_stage(), p.one_stage());
    w.f32(bottom.lift_mm);
    w.f32(bottom.lift_speed_mm_min);
    w.f32(normal.lift_mm);
    w.f32(normal.lift_speed_mm_min);
    w.f32(p.shared_retract_speed_mm_min());
}

/// One 36-byte layer definition whose image is `size` bytes at `at`.
fn layer_def(w: &mut Le, goo: &GooV3File, i: usize, at: usize, size: usize) {
    let d = &goo.layers[i].def;
    w.f32(d.z_mm);
    w.f32(d.exposure_s);
    w.f32(d.wait_after_retract_s.max(d.light_off_delay_s));
    w.u32(at as u32);
    w.u32(size as u32);
    w.zeros(4);
}

/// A preview header (width, height, image offset, image size, 4 × 0)
/// for a block starting at `at`, then the image as raw RGB15.
fn preview_block(goo: &GooV3File, at: usize, width: usize, height: usize) -> Vec<u8> {
    let mut w = Le(Vec::with_capacity(PREVIEW_HEADER_LEN + width * height * 2));
    w.u32(width as u32);
    w.u32(height as u32);
    w.u32((at + PREVIEW_HEADER_LEN) as u32);
    w.u32((width * height * 2) as u32);
    w.zeros(4);
    for px in preview_rgb(goo, width, height).as_chunks::<3>().0 {
        w.u16(rgb15(*px));
    }
    w.0
}

/// Chitu's 16-bit preview pixel: red in bits 11–15, green 6–10, blue 0–4;
/// bit 5 (the "repeat" flag of the run-length form) is left clear.
fn rgb15([r, g, b]: [u8; 3]) -> u16 {
    let c = |v: u8| (u16::from(v) * 31 + 127) / 255;
    (c(r) << 11) | (c(g) << 6) | c(b)
}

/// The layer images in the Chitu frame: (width, height) = (GOO rows, GOO columns).
fn resolution(goo: &GooV3File) -> [u32; 2] {
    let p = &goo.params;
    [u32::from(p.resolution_y), u32::from(p.resolution_x)]
}

/// Bed size in the Chitu frame (X and Y swapped like the resolution).
fn bed(goo: &GooV3File) -> [f32; 3] {
    let p = &goo.params;
    [p.platform_y_mm, p.platform_x_mm, p.platform_z_mm]
}

fn total_height(goo: &GooV3File) -> f32 {
    goo.layers.last().map_or(0.0, |l| l.def.z_mm)
}

fn volume_ml(goo: &GooV3File) -> f32 {
    goo.params.volume_mm3 / 1000.0
}

/// Minutes since 1970 of the GOO file's time (0 if it cannot be read).
fn file_minutes(goo: &GooV3File) -> u32 {
    file_time_epoch_s(goo).map_or(0, |s| u32::try_from(s / 60).unwrap_or(0))
}

/// Offsets are 32-bit: refuse files that would not fit.
fn check_size(total: usize) -> Result<()> {
    if u32::try_from(total).is_err() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "file size",
            detail: format!("{total} bytes; this format holds at most 4 GiB"),
        });
    }
    Ok(())
}

/// Each layer read in the Chitu frame (the GOO image transposed, see
/// [`layer_column_runs`]) and passed to `encode` as runs, on all cores,
/// in layer order; `progress` hears 0..=1.
fn encode_layers<T: Send>(
    goo: &GooV3File,
    progress: &(dyn Fn(f64) + Sync),
    encode: impl Fn(usize, &[Run]) -> T + Sync,
) -> Result<Vec<T>> {
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    (0..n)
        .into_par_iter()
        .map(|i| {
            let out = encode(i, &layer_column_runs(goo, i)?);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok(out)
        })
        .collect()
}

/// The grey a pixel must exceed to be lit in AA level `a` of `levels`.
fn v2_threshold(a: usize, levels: usize) -> u8 {
    (255.0 - (a + 1) as f64 * 255.0 / levels as f64) as u8
}

/// 1-bit runs of `pixel > threshold`: bit 7 = lit, bits 0–6 = length.
fn rle_mono(runs: &[Run], threshold: u8, out: &mut Vec<u8>) {
    for (lit, mut left) in keyed_runs(runs, |p| u8::from(p > threshold)) {
        while left > 0 {
            let k = left.min(MAX_RUN as u64);
            out.push((lit << 7) | k as u8);
            left -= k;
        }
    }
}

/// CTB's 7-bit grey runs (see [`ctb`]).
pub(crate) fn rle_ctb(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    for (grey, len) in keyed_runs(runs, |p| p >> 1) {
        let mut left = len;
        while left > 0 {
            // Runs longer than 4 length bytes hold are split.
            let n = left.min(0x0FFF_FFFF) as u32;
            left -= u64::from(n);
            if n == 1 {
                out.push(grey);
                continue;
            }
            out.push(0x80 | grey);
            let b = n.to_be_bytes();
            match n {
                0..0x80 => out.push(b[3]),
                0x80..0x4000 => out.extend_from_slice(&[0x80 | b[2], b[3]]),
                0x4000..0x20_0000 => out.extend_from_slice(&[0xC0 | b[1], b[2], b[3]]),
                _ => out.extend_from_slice(&[0xE0 | b[0], b[1], b[2], b[3]]),
            }
        }
    }
    out
}

/// 7-bit grey runs: `0x80 | grey`, then the extra length in bytes ≤ 125.
fn rle_grey7(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    for (grey, len) in keyed_runs(runs, |p| (p >> 1).min(MAX_GREY7)) {
        out.push(0x80 | grey);
        let mut left = len - 1;
        while left > 0 {
            let k = left.min(MAX_RUN as u64);
            out.push(k as u8);
            left -= k;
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

    /// 6 × 4 screen, three layers: a grey ramp, black, full white.
    fn sample() -> GooV3File {
        let printer = PrinterProfile::custom("Tiny Chitu", [6, 4], [50.0, 50.0], 10.0, [false; 2]);
        let ramp: Vec<u8> = (0..24).map(|i| (i * 11) as u8).collect();
        test_goo(&printer, vec![ramp, vec![0; 24], vec![255; 24]])
    }

    /// `w`×`h` row-major pixels → `h`×`w` (output row `x` = input column `x`).
    fn transpose(px: &[u8], w: usize, h: usize) -> Vec<u8> {
        (0..w)
            .flat_map(|x| (0..h).map(move |y| px[y * w + x]))
            .collect()
    }

    /// The GOO layer in the Chitu frame (4 wide, 6 tall).
    fn chitu_frame(goo: &GooV3File, i: usize) -> Vec<u8> {
        transpose(&crate::images::layer_pixels(goo, i).unwrap(), 6, 4)
    }

    /// Pixels as runs, one a pixel.
    fn runs_of(px: &[u8]) -> Vec<Run> {
        px.iter().map(|&value| Run { value, length: 1 }).collect()
    }

    fn decode_mono(data: &[u8]) -> Vec<bool> {
        let mut out = Vec::new();
        for &b in data {
            let n = usize::from(b & 0x7F);
            assert!((1..=MAX_RUN).contains(&n), "run byte {b:#x}");
            out.extend(std::iter::repeat_n(b & 0x80 != 0, n));
        }
        out
    }

    fn decode_grey7(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut grey = None;
        for &b in data {
            if b & 0x80 != 0 {
                grey = Some(b & 0x7F);
                out.push(b & 0x7F);
            } else {
                let g = grey.expect("count before grey");
                out.extend(std::iter::repeat_n(g, b.into()));
            }
        }
        out
    }

    #[test]
    fn transpose_swaps_rows_and_columns() {
        // 3 × 2: rows [1 2 3], [4 5 6] → 2 × 3: rows [1 4], [2 5], [3 6].
        assert_eq!(transpose(&[1, 2, 3, 4, 5, 6], 3, 2), [1, 4, 2, 5, 3, 6]);
    }

    #[test]
    fn long_runs_split_at_125() {
        let mut out = Vec::new();
        rle_mono(&runs_of(&[255; 300]), 0, &mut out);
        assert_eq!(out, [0x80 | 125, 0x80 | 125, 0x80 | 50]);
        // One grey byte for the first pixel, then 251 more: 125 + 125 + 1.
        assert_eq!(rle_grey7(&runs_of(&[255; 252])), [0x80 | 124, 125, 125, 1]);
    }

    #[test]
    fn chitu_v2_header_tables_and_every_aa_level_round_trip() {
        let goo = sample();
        for aa in [1u8, 2, 4] {
            let a = usize::from(aa);
            let done = std::sync::Mutex::new(0.0f64);
            let b = chitu_v2(&goo, aa, &|f| {
                let mut d = done.lock().unwrap();
                *d = d.max(f);
            })
            .unwrap();
            assert_eq!(*done.lock().unwrap(), 1.0);
            assert_eq!(u32_at(&b, 0), CHITU_V2_MAGIC);
            assert_eq!(u32_at(&b, 4), 2);
            // Bed and resolution are swapped into the Chitu frame.
            assert_eq!(f32_at(&b, 8), goo.params.platform_y_mm);
            assert_eq!(f32_at(&b, 12), goo.params.platform_x_mm);
            assert_eq!(f32_at(&b, 28), goo.layers[2].def.z_mm);
            assert_eq!(f32_at(&b, 36), goo.params.exposure_s);
            assert_eq!((u32_at(&b, 52), u32_at(&b, 56)), (4, 6));
            assert_eq!(u32_at(&b, 60), 112);
            assert_eq!(u32_at(&b, 68), 3);
            assert_eq!(u32_at(&b, 92), u32::from(aa));
            // Previews: header + raw RGB15, the small one right after.
            assert_eq!((u32_at(&b, 112), u32_at(&b, 116)), (600, 600));
            assert_eq!(u32_at(&b, 120), 144);
            let small = u32_at(&b, 72) as usize;
            assert_eq!(small, 112 + 32 + 600 * 600 * 2);
            assert_eq!((u32_at(&b, small), u32_at(&b, small + 4)), (200, 200));
            let params = u32_at(&b, 84) as usize;
            assert_eq!(params, small + 32 + 200 * 200 * 2);
            assert_eq!(u32_at(&b, 88), 60);
            assert_eq!(u32_at(&b, params + 40), goo.params.bottom_layers);
            let defs = u32_at(&b, 64) as usize;
            assert_eq!(defs, params + 60);
            let mut end = defs + 36 * 3 * a;
            for level in 0..a {
                let t = v2_threshold(level, a);
                for layer in 0..3 {
                    let d = defs + 36 * (level * 3 + layer);
                    assert_eq!(f32_at(&b, d), goo.layers[layer].def.z_mm);
                    assert_eq!(f32_at(&b, d + 4), goo.layers[layer].def.exposure_s);
                    let (at, size) = (u32_at(&b, d + 12) as usize, u32_at(&b, d + 16) as usize);
                    let lit = decode_mono(&b[at..at + size]);
                    let want: Vec<bool> = chitu_frame(&goo, layer).iter().map(|&p| p > t).collect();
                    assert_eq!(lit, want, "AA {aa}, level {level}, layer {layer}");
                    end = end.max(at + size);
                }
            }
            assert_eq!(end, b.len());
        }
        // Level 0 of 4 needs more than 191, the last level any light.
        assert_eq!((v2_threshold(0, 4), v2_threshold(3, 4)), (191, 0));
        assert!(chitu_v2(&goo, 0, &|_| {}).is_err());
        assert!(chitu_v2(&goo, 17, &|_| {}).is_err());
    }

    /// CTB's 7-bit grey runs back to one grey per pixel.
    fn decode_ctb(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            i += 1;
            if b & 0x80 == 0 {
                out.push(b);
                continue;
            }
            let c = usize::from(data[i]);
            let (extra, top) = match c {
                0..0x80 => (0, c),
                0x80..0xC0 => (1, c & 0x3F),
                0xC0..0xE0 => (2, c & 0x1F),
                _ => (3, c & 0x0F),
            };
            let n = data[i + 1..=i + extra]
                .iter()
                .fold(top, |n, &d| n << 8 | usize::from(d));
            i += 1 + extra;
            assert!(n >= 2, "a run of {n}");
            out.extend(std::iter::repeat_n(b & 0x7F, n));
        }
        out
    }

    #[test]
    fn ctb_run_lengths_take_one_to_four_bytes() {
        assert_eq!(rle_ctb(&runs_of(&[200])), [100]);
        assert_eq!(rle_ctb(&runs_of(&[0, 1, 255])), [0x80, 2, 127]);
        for n in [127usize, 128, 0x3FFF, 0x4000, 0x1F_FFFF, 0x20_0000] {
            let px = vec![9u8; n];
            assert_eq!(decode_ctb(&rle_ctb(&runs_of(&px))), vec![4u8; n], "{n}");
        }
        assert_eq!(
            rle_ctb(&runs_of(&[0; 0x4000]))[..4],
            [0x80, 0xC0, 0x40, 0x00]
        );
        // Encrypting twice gives the data back; seed 0 leaves it alone.
        let mut d: Vec<u8> = (0..=255).collect();
        ctb_crypt(&mut d, CTB_SEED, 7);
        assert_ne!(d, (0..=255).collect::<Vec<u8>>());
        ctb_crypt(&mut d, CTB_SEED, 7);
        assert_eq!(d, (0..=255).collect::<Vec<u8>>());
        ctb_crypt(&mut d, 0, 7);
        assert_eq!(d, (0..=255).collect::<Vec<u8>>());
    }

    #[test]
    fn ctb_v2_and_v3_read_back_layer_by_layer() {
        let goo = sample();
        for version in [2u32, 3] {
            let v3 = version == 3;
            let b = ctb(&goo, version, &|_| {}).unwrap();
            assert_eq!((u32_at(&b, 0), u32_at(&b, 4)), (CTB_MAGIC, version));
            assert_eq!(f32_at(&b, 8), goo.params.platform_y_mm);
            assert_eq!((u32_at(&b, 52), u32_at(&b, 56)), (4, 6));
            assert_eq!((u32_at(&b, 68), u32_at(&b, 92)), (3, 1));
            assert_eq!(u32_at(&b, 100), CTB_SEED);
            let [(lw, lh), (sw, sh)] = CTB_PREVIEWS[usize::from(v3)];
            assert_eq!((u32_at(&b, 112), u32_at(&b, 116)), (lw as u32, lh as u32));
            let small = u32_at(&b, 72) as usize;
            assert_eq!(small, 112 + 32 + lw * lh * 2);
            assert_eq!(
                (u32_at(&b, small), u32_at(&b, small + 4)),
                (sw as u32, sh as u32)
            );
            let params = u32_at(&b, 84) as usize;
            assert_eq!(params, small + 32 + sw * sh * 2);
            assert_eq!(u32_at(&b, params + 40), goo.params.bottom_layers);
            let slicer = u32_at(&b, 104) as usize;
            assert_eq!((slicer, u32_at(&b, 108)), (params + 60, 76));
            let (name_at, name_len) = (
                u32_at(&b, slicer + 28) as usize,
                u32_at(&b, slicer + 32) as usize,
            );
            let name = goo.header.printer_name.text();
            assert_eq!(&b[name_at..name_at + name_len], name.as_bytes());
            assert_eq!(u32_at(&b, slicer + 36), if v3 { 0x2000_000F } else { 7 });
            assert_eq!(&b[slicer + 48..slicer + 52], &[0, 3, 6, 1]);
            let defs = u32_at(&b, 64) as usize;
            assert_eq!(defs, name_at + name_len);
            let mut end = defs + 36 * 3;
            for layer in 0..3 {
                let d = defs + 36 * layer;
                let def = &goo.layers[layer].def;
                assert_eq!(f32_at(&b, d), def.z_mm);
                assert_eq!(f32_at(&b, d + 4), def.exposure_s);
                let (at, size) = (u32_at(&b, d + 12) as usize, u32_at(&b, d + 16) as usize);
                assert_eq!(u32_at(&b, d + 24), if v3 { 84 } else { 0 });
                if v3 {
                    // The layer's settings, then its image.
                    let ex = at - 84;
                    assert_eq!(ex, end);
                    assert_eq!(b[ex..ex + 36], b[d..d + 36]);
                    assert_eq!(u32_at(&b, ex + 36) as usize, size + 84);
                    let one = def.one_stage();
                    assert_eq!(f32_at(&b, ex + 40), def.lift_mm + def.lift2_mm);
                    assert_eq!(f32_at(&b, ex + 56), one.retract_speed_mm_min);
                    // The plate comes back down at a speed, even when its
                    // first retract stage does not move.
                    assert!(one.retract_mm == 0.0 || one.retract_speed_mm_min > 0.0);
                    assert_eq!(f32_at(&b, ex + 80), f32::from(def.pwm));
                } else {
                    assert_eq!(at, end);
                }
                let mut image = b[at..at + size].to_vec();
                ctb_crypt(&mut image, CTB_SEED, layer as u32);
                let want: Vec<u8> = chitu_frame(&goo, layer).iter().map(|p| p >> 1).collect();
                assert_eq!(decode_ctb(&image), want, "v{version} layer {layer}");
                end = at + size;
            }
            assert_eq!(end, b.len());
        }
        assert!(ctb(&goo, 4, &|_| {}).is_err());
    }

    /// Check the part FDG and PHZ share and return each layer's image bytes.
    fn tail_images(b: &[u8], goo: &GooV3File, previews: [usize; 2], defs: usize) -> Vec<Vec<u8>> {
        assert_eq!(previews[0], 216);
        assert_eq!((u32_at(b, 216), u32_at(b, 220)), (200, 106));
        assert_eq!(u32_at(b, 224), 216 + 32);
        assert_eq!(previews[1], 216 + 32 + 200 * 106 * 2);
        let name = goo.header.printer_name.text();
        assert_eq!(&b[defs - name.len()..defs], name.as_bytes());
        let mut end = defs + 36 * 3;
        let images = (0..3)
            .map(|i| {
                let d = defs + 36 * i;
                assert_eq!(f32_at(b, d), goo.layers[i].def.z_mm);
                let (at, size) = (u32_at(b, d + 12) as usize, u32_at(b, d + 16) as usize);
                assert_eq!(at, end);
                end += size;
                b[at..at + size].to_vec()
            })
            .collect();
        assert_eq!(end, b.len());
        images
    }

    fn grey7(goo: &GooV3File, i: usize) -> Vec<u8> {
        chitu_frame(goo, i)
            .iter()
            .map(|&p| (p >> 1).min(124))
            .collect()
    }

    #[test]
    fn fdg_layout_and_grey_round_trip() {
        let goo = sample();
        let b = fdg(&goo, &|_| {}).unwrap();
        assert_eq!(u32_at(&b, 0), FDG_MAGIC);
        assert_eq!(u32_at(&b, 8), 3);
        assert_eq!((u32_at(&b, 24), u32_at(&b, 28)), (4, 6));
        assert_eq!(f32_at(&b, 76), goo.layers[2].def.z_mm);
        assert_eq!(u32_at(&b, 76 + 16), 0, "no encryption");
        let defs = u32_at(&b, 52) as usize;
        let name_at = u32_at(&b, 76 + 40) as usize;
        assert_eq!(name_at + u32_at(&b, 76 + 44) as usize, defs);
        let previews = [u32_at(&b, 44) as usize, u32_at(&b, 48) as usize];
        for (i, image) in tail_images(&b, &goo, previews, defs).iter().enumerate() {
            assert_eq!(decode_grey7(image), grey7(&goo, i), "layer {i}");
        }
    }

    #[test]
    fn phz_layout_and_encrypted_grey_round_trip() {
        let goo = sample();
        let b = phz(&goo, &|_| {}).unwrap();
        assert_eq!(u32_at(&b, 0), PHZ_MAGIC);
        assert_eq!(u32_at(&b, 40), 3);
        assert_eq!((u32_at(&b, 24), u32_at(&b, 28)), (4, 6));
        assert_eq!(u32_at(&b, 72 + 16), PHZ_SEED);
        let defs = u32_at(&b, 36) as usize;
        let previews = [u32_at(&b, 32) as usize, u32_at(&b, 44) as usize];
        for (i, image) in tail_images(&b, &goo, previews, defs).iter().enumerate() {
            let mut plain = image.clone();
            phz_crypt(&mut plain, PHZ_SEED, i as u32);
            assert_ne!(&plain, image, "layer {i} is encrypted");
            assert_eq!(decode_grey7(&plain), grey7(&goo, i), "layer {i}");
        }
    }

    #[test]
    fn phz_key_schedule() {
        // The key for layer 0 and its 4-byte step, worked out by hand.
        let s = PHZ_SEED % 0x4324;
        let key = s.wrapping_mul(0x3FAD_2212).wrapping_mul(0x4910_913D);
        let step = s.wrapping_mul(0x34A3_2231);
        let mut data = [0u8; 6];
        phz_crypt(&mut data, PHZ_SEED, 0);
        let (k, next) = (key.to_le_bytes(), key.wrapping_add(step).to_le_bytes());
        assert_eq!(data, [k[0], k[1], k[2], k[3], next[0], next[1]]);
        let mut same = [7u8; 3];
        phz_crypt(&mut same, 0, 5);
        assert_eq!(same, [7; 3]);
    }

    #[test]
    fn preview_pixels_are_chitu_rgb15() {
        assert_eq!(rgb15([255, 0, 0]), 0xF800);
        assert_eq!(rgb15([0, 255, 0]), 0x07C0);
        assert_eq!(rgb15([0, 0, 255]), 0x001F);
        assert_eq!(rgb15([255, 255, 255]) & 0x20, 0, "repeat bit clear");
    }
}
