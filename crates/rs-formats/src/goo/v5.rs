//! ELEGOO GOO V5.1 printer file (used by the Jupiter 2), made from a sliced
//! GOO V3 file.
//!
//! GOO V5.1 keeps the GOO V3 header, previews and parameter block, but
//! stores every number **little-endian**, groups all layer definitions
//! together and all layer images together, finds them through offset
//! tables, cuts each layer image into vertical bands ("partitions") encoded
//! with 3-bit pixels, and ends with an MD5 of the whole file.
//!
//! Layout (N = layer count, P = [`PARTITIONS`]):
//!
//! | Offset    | Size  | Content                                            |
//! |-----------|-------|----------------------------------------------------|
//! | 0         | 194   | header (V3 fields, `"V5.1"`, LE, AA/grey/blur = 0)  |
//! | 194       | …     | 116×116 and 290×290 previews, RGB565 LE, CRLF each |
//! | 195 310   | 167   | print parameters (V3 field order, LE)              |
//! | 195 477   | 15    | extra header: P, LDT/IEDT/RDT offsets, AA, bits     |
//! | 195 492   | 1+8N  | LDT: `A1`, then (definition offset, 66) per layer  |
//! | IEDT      | 1+8NP | IEDT: `A2`, then (image offset, length) per band   |
//! | RDT       | 13    | RDT: `A3`, count 1, resin block offset, 142        |
//! | RDT+13    | 66N   | layer definitions (V3 fields, LE, then CRLF)       |
//! | …         | …     | every image band, layer by layer, band by band     |
//! | …         | 142   | resin block                                        |
//! | end−32    | 32    | MD5 of everything before it, lowercase hex ASCII   |
//!
//! Each band is encoded with the "VUF" codec: pixels are quantised to
//! `2^bits − 1` levels and written as runs of levels, framed as `0x55`,
//! chunks, checksum, CRLF (see [`decode_partition`]).
//!
//! Where the format leaves a point open, the choice made here is written
//! next to the code that makes it.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeReader;
use crate::bytes::FixedStr;
use crate::goo::rle;
use crate::goo::v3::{
    CRLF, GooV3File, HeaderV3, LAYER_CONTENT_OFFSET, LayerDefV3, MAGIC, PARAMS_LEN, PARAMS_OFFSET,
    ParamsV3,
};
use crate::{FormatError, Result};

pub const VERSION: [u8; 4] = *b"V5.1";
/// Vertical bands each layer image is cut into (the value for the
/// Jupiter 2).
pub const PARTITIONS: usize = 2;
/// Bits per stored pixel: 8 quantisation levels.
pub const PIXEL_BITS: u8 = 3;

/// Start of the V5 extra header; the parameter block's "layer content
/// offset" points here.
pub const EXTRA_HEADER_OFFSET: usize = LAYER_CONTENT_OFFSET;
pub const EXTRA_HEADER_LEN: usize = 15;
/// Where the layer definition table (LDT) marker byte sits.
pub const LDT_OFFSET: usize = EXTRA_HEADER_OFFSET + EXTRA_HEADER_LEN;
pub const LDT_MAGIC: u8 = 0xA1;
pub const IEDT_MAGIC: u8 = 0xA2;
pub const RDT_MAGIC: u8 = 0xA3;
pub const RESIN_MAGIC: u8 = 0x66;
/// Bytes per LDT or IEDT entry: an offset and a length, both u32.
pub const TABLE_ENTRY_LEN: usize = 8;
pub const RDT_LEN: usize = 13;
/// A layer definition: the 64 V3 bytes plus CRLF.
pub const LAYER_DEF_LEN: usize = 66;
pub const RESIN_BLOCK_LEN: usize = 142;
/// Length of the MD5 trailer (lowercase hex).
pub const MD5_HEX_LEN: usize = 32;
/// First byte of every encoded image band.
pub const BAND_MAGIC: u8 = 0x55;

/// Resin name room in the resin block (bytes 1–131); at most 130 are
/// filled so the name always ends with a NUL.
const RESIN_NAME_FIELD: usize = 131;
const RESIN_NAME_MAX: usize = 130;
/// Density stored in the resin block (g/ml).
const RESIN_DENSITY: f32 = 1.15;
/// The weight is computed as volume × 0.0015 g/mm³ (1.5 g/ml), even
/// though the resin block stores a density of 1.15.
const WEIGHT_G_PER_MM3: f32 = 0.0015;
/// Pause height stored on every layer definition (200, the usual value).
const PAUSE_Z_MM: f32 = 200.0;
/// The Jupiter 2 expects this exact printer name in the header.
const JUPITER_2_NAME: &str = "ELEGOO Jupiter 2";

/// Little-endian writer into a growing buffer.
struct LeWriter {
    buf: Vec<u8>,
}

impl LeWriter {
    fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.bytes(&v.to_le_bytes());
    }
}

/// Convert a sliced GOO V3 file into a GOO V5.1 file for the Jupiter 2.
/// Layers are re-encoded on all cores; `progress` hears 0..=1.
///
/// The screen width must divide into [`PARTITIONS`] equal bands. The
/// parameters keep what the V3 file says, with the V5 differences
/// (see [`write_params`] and [`write_layer_def`]).
pub fn goo_v5(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let width = usize::from(p.resolution_x);
    if width == 0 || !width.is_multiple_of(PARTITIONS) || p.resolution_y == 0 {
        return Err(FormatError::BadValue {
            offset: PARAMS_OFFSET + 4,
            what: "screen",
            detail: format!(
                "{} x {} cannot be cut into {PARTITIONS} equal bands",
                p.resolution_x, p.resolution_y
            ),
        });
    }
    let n = goo.layers.len();
    if p.layer_count as usize != n {
        return Err(FormatError::BadValue {
            offset: PARAMS_OFFSET,
            what: "layer count",
            detail: format!("{} in the parameters, {n} layers present", p.layer_count),
        });
    }

    let done = AtomicUsize::new(0);
    let bands: Vec<Vec<Vec<u8>>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let b = encode_layer(goo, i, PARTITIONS, PIXEL_BITS)?;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok(b)
        })
        .collect::<Result<_>>()?;

    // Offsets of every region, computed in u64 then checked to fit the
    // file's u32 fields.
    let n64 = n as u64;
    let entry = TABLE_ENTRY_LEN as u64;
    let iedt_at = LDT_OFFSET as u64 + 1 + entry * n64;
    let rdt_at = iedt_at + 1 + entry * n64 * PARTITIONS as u64;
    let defs_at = rdt_at + RDT_LEN as u64;
    let images_at = defs_at + LAYER_DEF_LEN as u64 * n64;
    let image_bytes: u64 = bands.iter().flatten().map(|b| b.len() as u64).sum();
    let resin_at = images_at + image_bytes;
    let body_len = resin_at + RESIN_BLOCK_LEN as u64;
    // Every offset is below `body_len`, so checking it covers them all.
    if u32::try_from(body_len).is_err() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "file size",
            detail: format!("{body_len} bytes is more than a GOO V5 file can address (4 GiB)"),
        });
    }
    let u32_of = |v: u64| v as u32;

    let mut w = LeWriter {
        buf: Vec::with_capacity(body_len as usize + MD5_HEX_LEN),
    };
    write_header(&mut w, &goo.header);
    w.bytes(&swap_rgb565(&goo.small_preview));
    w.bytes(&CRLF);
    w.bytes(&swap_rgb565(&goo.big_preview));
    w.bytes(&CRLF);
    debug_assert_eq!(w.buf.len(), PARAMS_OFFSET);
    write_params(&mut w, p);
    debug_assert_eq!(w.buf.len(), EXTRA_HEADER_OFFSET);

    // Extra header.
    w.u8(PARTITIONS as u8);
    w.u32(LDT_OFFSET as u32);
    w.u32(u32_of(iedt_at));
    w.u32(u32_of(rdt_at));
    w.u8(0); // anti-aliasing on supports: off
    w.u8(PIXEL_BITS);

    // Layer definition table.
    w.u8(LDT_MAGIC);
    for i in 0..n64 {
        w.u32(u32_of(defs_at + i * LAYER_DEF_LEN as u64));
        w.u32(LAYER_DEF_LEN as u32);
    }
    // Image table: one entry per band, layer-major.
    debug_assert_eq!(w.buf.len() as u64, iedt_at);
    w.u8(IEDT_MAGIC);
    let mut at = images_at;
    for b in bands.iter().flatten() {
        w.u32(u32_of(at));
        w.u32(u32_of(b.len() as u64));
        at += b.len() as u64;
    }
    // Resin data table: one resin block.
    debug_assert_eq!(w.buf.len() as u64, rdt_at);
    w.u8(RDT_MAGIC);
    w.u32(1);
    w.u32(u32_of(resin_at));
    w.u32(RESIN_BLOCK_LEN as u32);

    debug_assert_eq!(w.buf.len() as u64, defs_at);
    for l in &goo.layers {
        write_layer_def(&mut w, &l.def, p.layer_thickness_mm);
    }
    debug_assert_eq!(w.buf.len() as u64, images_at);
    for b in bands.iter().flatten() {
        w.bytes(b);
    }
    debug_assert_eq!(w.buf.len() as u64, resin_at);
    write_resin_block(&mut w, &goo.header);
    debug_assert_eq!(w.buf.len() as u64, body_len);

    let digest = rs_core::hash::md5(&w.buf);
    w.bytes(rs_core::hash::hex(&digest).as_bytes());
    Ok(w.buf)
}

/// Header block: the V3 fields with the V5 version, time format, printer
/// name and zeroed AA/grey/blur levels.
fn write_header(w: &mut LeWriter, h: &HeaderV3) {
    w.bytes(&VERSION);
    w.bytes(&MAGIC);
    w.bytes(&h.software_name.0);
    w.bytes(&h.software_version.0);
    w.bytes(&FixedStr::<24>::from_text(&v5_time(&h.file_time.text())).0);
    let printer = FixedStr::<32>::from_text(&v5_printer_name(&h.printer_name.text()));
    w.bytes(&printer.0);
    // Printer type: the printer name again.
    w.bytes(&printer.0);
    w.bytes(&FixedStr::<32>::from_text(&ascii(&h.profile_name.text())).0);
    w.u16(0); // anti-aliasing level
    w.u16(0); // grey level
    w.u16(0); // blur level
}

/// The V5 file time, `YYYY-MM-DD HH:MM:SS`, from the V3 file's
/// `YYYY-MM-DDTHH:MM:SS.mmmZ`.
///
/// The local time would be the natural choice, but a
/// V3 file only records UTC and this crate has no time-zone database, so
/// the UTC time is written. The printer only displays it.
fn v5_time(iso: &str) -> String {
    iso.chars()
        .take(19)
        .map(|c| if c == 'T' { ' ' } else { c })
        .collect()
}

/// The printer name the V5 header carries: the Jupiter 2 has a fixed
/// spelling, any other printer keeps its own name.
fn v5_printer_name(name: &str) -> String {
    if name.trim().eq_ignore_ascii_case(JUPITER_2_NAME) {
        JUPITER_2_NAME.into()
    } else {
        name.into()
    }
}

/// Text for the fields stored as ASCII (profile and resin names).
///
/// Characters outside ASCII are dropped. Keeping only the low byte of each
/// character would turn e.g. the "♕" official-resin mark into a stray "U".
fn ascii(text: &str) -> String {
    text.chars().filter(char::is_ascii).collect()
}

/// RGB565 big-endian (V3) to little-endian (V5): swap each byte pair.
/// Pixel order is unchanged (both writers use the same order).
fn swap_rgb565(pixels: &[u8]) -> Vec<u8> {
    pixels
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|px| [px[1], px[0]])
        .collect()
}

/// GOO V5 retract distance from the V3 one: the layer height is
/// subtracted (GOO V5 retract distances include the layer height).
///
/// Assumption: a retract of 0 (no Z moves) stays 0, and the result is never
/// negative: `−layer height` in the first case is a move no printer can
/// execute.
fn v5_retract(retract_mm: f32, layer_height_mm: f32) -> f32 {
    if retract_mm > 0.0 {
        (retract_mm - layer_height_mm).max(0.0)
    } else {
        0.0
    }
}

/// Parameter block, 167 bytes: the V3 field order, little-endian.
///
/// Differences from V3: retract
/// distances are shortened by the layer height ([`v5_retract`]); weight is
/// volume × 0.0015; the layer content offset points at the extra header.
///
/// Assumptions where a V3 file does not record what is needed:
/// * Lift, retract and two-stage values are taken as the slicer resolved
///   them for the V3 file. The two-stage ("-2") values depend on the
///   resin's two-stage switch, which a V3 file does not record; for the Jupiter 2 (no tilt release) the values agree
///   whenever two-stage motion is on.
/// * The print time keeps the V3 value (V3 truncates it; the fraction
///   needed to round it is not in the V3 file).
fn write_params(w: &mut LeWriter, p: &ParamsV3) {
    let lh = p.layer_thickness_mm;
    w.u32(p.layer_count);
    w.u16(p.resolution_x);
    w.u16(p.resolution_y);
    w.u8(u8::from(p.mirror_x != 0));
    w.u8(u8::from(p.mirror_y != 0));
    for v in [
        p.platform_x_mm,
        p.platform_y_mm,
        p.platform_z_mm,
        p.layer_thickness_mm,
        p.exposure_s,
    ] {
        w.f32(v);
    }
    w.u8(p.delay_mode);
    for v in [
        p.light_off_delay_s,
        p.bottom_wait_before_lift_s,
        p.bottom_wait_after_lift_s,
        p.bottom_wait_after_retract_s,
        p.wait_before_lift_s,
        p.wait_after_lift_s,
        p.wait_after_retract_s,
        p.bottom_exposure_s,
    ] {
        w.f32(v);
    }
    w.u32(p.bottom_layers);
    for v in [
        p.bottom_lift_mm,
        p.bottom_lift_speed_mm_min,
        p.lift_mm,
        p.lift_speed_mm_min,
        v5_retract(p.bottom_retract_mm, lh),
        p.bottom_retract_speed_mm_min,
        v5_retract(p.retract_mm, lh),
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
        w.f32(v);
    }
    w.u16(p.bottom_pwm);
    w.u16(p.pwm);
    w.u8(p.advance_mode);
    w.u32(p.print_time_s);
    w.f32(p.volume_mm3);
    w.f32(p.volume_mm3 * WEIGHT_G_PER_MM3);
    w.f32(p.price);
    w.bytes(&p.currency.0);
    w.u32(EXTRA_HEADER_OFFSET as u32);
    w.u8(p.grey_scale_level);
    w.u16(p.transition_layers);
}

/// One layer definition, 66 bytes: the V3 fields little-endian, then CRLF.
/// The pause height is 200 mm unless the layer really pauses, and the
/// retract distance is shortened as in the parameter block.
fn write_layer_def(w: &mut LeWriter, d: &LayerDefV3, layer_height_mm: f32) {
    w.u16(d.pause);
    w.f32(if d.pause != 0 {
        d.pause_z_mm
    } else {
        PAUSE_Z_MM
    });
    for v in [
        d.z_mm,
        d.exposure_s,
        d.light_off_delay_s,
        d.wait_before_lift_s,
        d.wait_after_lift_s,
        d.wait_after_retract_s,
        d.lift_mm,
        d.lift_speed_mm_min,
        d.lift2_mm,
        d.lift2_speed_mm_min,
        v5_retract(d.retract_mm, layer_height_mm),
        d.retract_speed_mm_min,
        d.retract2_mm,
        d.retract2_speed_mm_min,
    ] {
        w.f32(v);
    }
    w.u16(d.pwm);
    w.bytes(&CRLF);
}

/// Field widths of the parameter block in order (see [`write_params`]);
/// the 8-byte currency is text, kept as it is.
const PARAM_WIDTHS: [usize; 47] = [
    4, 2, 2, 1, 1, // layers, resolution, mirrors
    4, 4, 4, 4, 4, 1, // plate, layer height, exposure, delay mode
    4, 4, 4, 4, 4, 4, 4, 4, // waits, bottom exposure
    4, // bottom layers
    4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, // lift and retract stages
    2, 2, 1, 4, 4, 4, 4, 8, 4, 1, 2, // light, totals, currency, offset, grey, transition
];

/// The print parameters of a GOO V5.1 file, as the V3 block they were
/// made from: each number turned back to big-endian, and the retract
/// distances given back the layer height [`v5_retract`] took off.
pub fn read_params(data: &[u8]) -> Result<ParamsV3> {
    if data.get(..4) != Some(VERSION.as_slice()) {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "GOO version",
            detail: format!("{:?}, not V5.1", data.get(..4).unwrap_or(data)),
        });
    }
    let block =
        data.get(PARAMS_OFFSET..PARAMS_OFFSET + PARAMS_LEN)
            .ok_or(FormatError::Truncated {
                offset: PARAMS_OFFSET,
                needed: PARAMS_LEN,
                available: data.len().saturating_sub(PARAMS_OFFSET),
            })?;
    let mut be = Vec::with_capacity(PARAMS_LEN);
    let mut at = 0;
    for w in PARAM_WIDTHS {
        let field = &block[at..at + w];
        if w == 8 {
            be.extend_from_slice(field);
        } else {
            be.extend(field.iter().rev());
        }
        at += w;
    }
    debug_assert_eq!(at, PARAMS_LEN);
    let mut p = ParamsV3::read(&mut BeReader::new(&be))?;
    let lh = p.layer_thickness_mm;
    for r in [&mut p.bottom_retract_mm, &mut p.retract_mm] {
        if *r > 0.0 {
            *r += lh;
        }
    }
    Ok(p)
}

/// Resin block, 142 bytes: magic, ASCII name, density, "stickiness" 0, CRLF.
///
/// Assumption: the field has room for the full resin display name (up to
/// 130 characters); a V3 file only keeps its first 32 bytes (the
/// profile name), so that is what is written.
fn write_resin_block(w: &mut LeWriter, h: &HeaderV3) {
    w.u8(RESIN_MAGIC);
    let name = ascii(&h.profile_name.text());
    let name = &name.as_bytes()[..name.len().min(RESIN_NAME_MAX)];
    let mut field = [0u8; RESIN_NAME_FIELD];
    field[..name.len()].copy_from_slice(name);
    w.bytes(&field);
    w.f32(RESIN_DENSITY);
    w.u32(0);
    w.bytes(&CRLF);
}

/// Highest level for `bits`-bit pixels.
fn max_level(bits: u8) -> u8 {
    debug_assert!((1..=8).contains(&bits));
    ((1u16 << bits) - 1) as u8
}

/// Quantise an 8-bit pixel to `0..=max`, rounding to nearest.
fn quantise(pixel: u8, max: u8) -> u8 {
    ((u16::from(pixel) * u16::from(max) + 127) / 255) as u8
}

/// Encode layer `i` of a V3 file as `parts` framed VUF bands.
///
/// Works from the V3 runs without expanding the full screen: each run is
/// quantised and cut at band edges, and each band gets its own run list.
///
/// The V3 raster is taken as the printer's screen, row-major and `width`
/// wide; bands are cut from it as is. (The V3 file is already in screen
/// order, so no further turn is applied for printers that rotate the
/// image.)
fn encode_layer(goo: &GooV3File, i: usize, parts: usize, bits: u8) -> Result<Vec<Vec<u8>>> {
    let runs = goo.layer_runs(i)?;
    let width = usize::from(goo.params.resolution_x);
    Ok(band_runs(&runs, width, parts, max_level(bits))
        .iter()
        .map(|b| encode_band(b, bits))
        .collect())
}

/// Split a full-screen run list (row-major, `width` wide) into `parts`
/// vertical bands, each a row-major list of (level, length) runs with
/// equal neighbours merged.
fn band_runs(runs: &[rle::Run], width: usize, parts: usize, max: u8) -> Vec<Vec<(u8, u64)>> {
    let band_width = (width / parts) as u64;
    let width = width as u64;
    let mut bands: Vec<Vec<(u8, u64)>> = vec![Vec::new(); parts];
    let mut pos = 0u64;
    for r in runs {
        let level = quantise(r.value, max);
        let mut left = u64::from(r.length);
        while left > 0 {
            let col = pos % width;
            let band = (col / band_width) as usize;
            let take = left.min(band_width - col % band_width);
            match bands[band].last_mut() {
                Some((l, n)) if *l == level => *n += take,
                _ => bands[band].push((level, take)),
            }
            pos += take;
            left -= take;
        }
    }
    bands
}

/// Encode one band's level runs and frame it: `0x55`, chunks, checksum
/// (NOT of the low byte of the chunk sum; `0xFF` when empty), CRLF.
fn encode_band(runs: &[(u8, u64)], bits: u8) -> Vec<u8> {
    let max = max_level(bits);
    let mut out = vec![BAND_MAGIC];
    let mut prev = 0u8;
    for &(level, n) in runs {
        write_chunks(&mut out, n, level, prev, bits, max);
        prev = level;
    }
    let sum = out[1..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    out.push(!sum);
    out.extend_from_slice(&CRLF);
    out
}

/// Chunks for a run of `n` pixels at `level`, after a run at `prev` (the
/// level before the first run of a band is 0).
///
/// The choice of chunks: repeat the previous level
/// with a run chunk; one pixel as a difference chunk; with 3-bit pixels,
/// 2–7 pixels as one grey byte and longer runs as a difference chunk plus a
/// run chunk. Wider pixels fall back to grey chunks when the step is too
/// big for a difference chunk.
fn write_chunks(out: &mut Vec<u8>, n: u64, level: u8, prev: u8, bits: u8, max: u8) {
    let d = i32::from(level) - i32::from(prev);
    // A step of +32 does not fit the 6-bit difference field. That only
    // happens with 6 or more bits per pixel; such steps go as grey chunks.
    let small = (-32..=31).contains(&d);
    if d == 0 {
        write_run_chunk(out, n);
    } else if n == 1 && small {
        write_diff_chunk(out, d);
    } else if n >= 8 || bits > 3 {
        if n > 1 && small {
            write_diff_chunk(out, d);
            write_run_chunk(out, n - 1);
        } else if (level == 0 || level == max) && n > 7 {
            // The one-byte grey form holds at most 7 pixels.
            write_grey_chunk(out, 7, level, max);
            write_run_chunk(out, n - 7);
        } else {
            let first = n.min(8);
            write_grey_chunk(out, first, level, max);
            if n > first {
                write_run_chunk(out, n - first);
            }
        }
    } else {
        write_grey_chunk(out, n, level, max);
    }
}

/// `00 nnn lll`: `n` (1–7) pixels at `level`, where `lll = 7` stands for the
/// top level. Other cases use the escape `00000ccc` + level byte for
/// `ccc + 1` (1–8) pixels.
fn write_grey_chunk(out: &mut Vec<u8>, n: u64, level: u8, max: u8) {
    debug_assert!((1..=8).contains(&n));
    if n < 8 && (level <= 6 || level == max) {
        out.push(((n as u8) << 3) | level.min(7));
    } else {
        out.push(n as u8 - 1);
        out.push(level);
    }
}

/// `10 dddddd`: one pixel at the previous level + (`dddddd` − 32).
fn write_diff_chunk(out: &mut Vec<u8>, d: i32) {
    debug_assert!((-32..=31).contains(&d) && d != 0);
    out.push(0x80 | (d + 32) as u8);
}

/// `01 kk mmmm` (+ `kk` bytes): `m + 1` more pixels at the previous level.
/// `m`'s low 4 bits are in the header, then bits 4–11, 12–19, 20–27 in
/// that order; the shortest form is used. Runs over 2^28 are split.
fn write_run_chunk(out: &mut Vec<u8>, mut n: u64) {
    while n > 0 {
        let k = n.min(1 << 28);
        let m = (k - 1) as u32;
        let extra: u8 = match k {
            ..=0x10 => 0,
            0x11..=0x1000 => 1,
            0x1001..=0x10_0000 => 2,
            _ => 3,
        };
        out.push(0x40 | (extra << 4) | (m & 0xF) as u8);
        for j in 0..extra {
            out.push((m >> (4 + 8 * u32::from(j))) as u8);
        }
        n -= k;
    }
}

/// Decode one framed VUF band (as stored in a GOO V5 file) into
/// `pixel_count` quantised levels (`0..=2^bits − 1`), checking the magic,
/// checksum, CRLF, levels and pixel count. Offsets in errors are within
/// `band`.
pub fn decode_partition(band: &[u8], pixel_count: usize, bits: u8) -> Result<Vec<u8>> {
    if !(1..=8).contains(&bits) {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "pixel bit width",
            detail: bits.to_string(),
        });
    }
    let max = max_level(bits);
    if band.len() < 4 {
        return Err(FormatError::Truncated {
            offset: 0,
            needed: 4,
            available: band.len(),
        });
    }
    if band[0] != BAND_MAGIC {
        return Err(FormatError::BadMarker {
            offset: 0,
            what: "image band magic",
            found: vec![band[0]],
        });
    }
    let end = band.len() - 2;
    if band[end..] != CRLF {
        return Err(FormatError::BadMarker {
            offset: end,
            what: "image band end",
            found: band[end..].to_vec(),
        });
    }
    let body = &band[1..end - 1];
    let stored = band[end - 1];
    let computed = !body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if stored != computed {
        return Err(FormatError::BadValue {
            offset: end - 1,
            what: "image band checksum",
            detail: format!("stored {stored:#04x}, computed {computed:#04x}"),
        });
    }
    let byte = |i: usize| {
        body.get(i).copied().ok_or(FormatError::Truncated {
            offset: 1 + i,
            needed: 1,
            available: 0,
        })
    };
    let mut out = Vec::with_capacity(pixel_count);
    let mut prev = 0u8;
    let mut i = 0;
    while i < body.len() {
        let at = 1 + i;
        let h = body[i];
        i += 1;
        let (level, n) = match h >> 6 {
            0b00 => {
                let count = (h >> 3) & 7;
                if count == 0 {
                    let level = byte(i)?;
                    i += 1;
                    (i32::from(level), u64::from(h & 7) + 1)
                } else {
                    let l = h & 7;
                    (i32::from(if l == 7 { max } else { l }), u64::from(count))
                }
            }
            0b01 => {
                let mut m = u64::from(h & 0xF);
                for j in 0..(h >> 4) & 3 {
                    m |= u64::from(byte(i)?) << (4 + 8 * u32::from(j));
                    i += 1;
                }
                (i32::from(prev), m + 1)
            }
            0b10 => (i32::from(prev) + i32::from(h & 0x3F) - 32, 1),
            _ => {
                return Err(FormatError::BadValue {
                    offset: at,
                    what: "image band chunk",
                    detail: format!("unknown chunk {h:#04x}"),
                });
            }
        };
        if !(0..=i32::from(max)).contains(&level) {
            return Err(FormatError::BadValue {
                offset: at,
                what: "image band level",
                detail: format!("{level} is outside 0..={max}"),
            });
        }
        if n > (pixel_count - out.len()) as u64 {
            return Err(FormatError::BadValue {
                offset: at,
                what: "image band",
                detail: format!("more than {pixel_count} pixels"),
            });
        }
        out.resize(out.len() + n as usize, level as u8);
        prev = level as u8;
    }
    if out.len() != pixel_count {
        return Err(FormatError::BadValue {
            offset: band.len(),
            what: "image band",
            detail: format!("{} pixels, expected {pixel_count}", out.len()),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goo::v3::{BIG_PREVIEW_LEN, LayerV3, PrintTotals, SMALL_PREVIEW_LEN};
    use rs_core::PrinterProfile;

    /// A file of `layers` layers on a `res` screen named `name`, pixel `j`
    /// of layer `k` being `pixel(k, j)`.
    fn file(
        name: &str,
        res: [u32; 2],
        layers: u32,
        pixel: impl Fn(usize, usize) -> u8,
    ) -> GooV3File {
        let printer = PrinterProfile::custom(name, res, [50.0, 50.0], 10.0, [false, true]);
        // The fixture is a tilt-printer resin without Z moves; give it lift
        // and retract moves, as a Jupiter 2 profile has.
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        resin.lift_retract_enabled = true;
        for (s, mm) in [(&mut resin.bottom, 6.0), (&mut resin.normal, 5.0)] {
            s.lift_mm = mm;
            s.lift_speed_mm_min = 60.0;
            s.retract_mm = mm;
            s.retract_speed_mm_min = 150.0;
        }
        let planned = rs_core::plan_layer_count(&resin, layers);
        let params = rs_core::layer_params(&printer, &resin, &planned);
        let n = printer.pixel_count();
        // A preview pixel whose two bytes differ, so the byte swap shows.
        let mut small = vec![0u8; SMALL_PREVIEW_LEN];
        small[..2].copy_from_slice(&[0x12, 0x34]);
        GooV3File {
            header: HeaderV3::from_profiles(
                "OffGrid Slicer",
                "0.1.0",
                "2026-12-05T10:20:30.123Z",
                &printer,
                &resin,
            ),
            small_preview: small,
            big_preview: vec![0xFF; BIG_PREVIEW_LEN],
            params: ParamsV3::from_profiles(
                &printer,
                &resin,
                PrintTotals {
                    layer_count: layers,
                    print_time_s: 60,
                    volume_mm3: 1000.0,
                },
            ),
            layers: params
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let px: Vec<u8> = (0..n).map(|j| pixel(k, j)).collect();
                    LayerV3 {
                        def: LayerDefV3::from_layer(p),
                        data: rle::encode(&px, rle::EncodeOptions::default()).data,
                    }
                })
                .collect(),
        }
    }

    /// Anti-aliased-looking layers: grey ramps, single pixels, short and
    /// long runs, black and white, crossing rows and band edges.
    fn grey_file() -> GooV3File {
        file("Elegoo Jupiter 2", [16, 6], 4, |k, j| {
            match (j * 7 + k * 13) % 23 {
                0..=6 => 0,
                7 => 255,
                8 => 30,
                9 => 200,
                10..=12 => 120,
                v => ((v * 17 + k * 40) % 256) as u8,
            }
        })
    }

    fn u32_at(b: &[u8], at: usize) -> usize {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
    }
    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    /// The quantised levels of each band of layer `i`, from the full raster.
    fn expected_bands(goo: &GooV3File, i: usize) -> Vec<Vec<u8>> {
        let px = crate::images::layer_pixels(goo, i).unwrap();
        let w = usize::from(goo.params.resolution_x);
        let bw = w / PARTITIONS;
        (0..PARTITIONS)
            .map(|p| {
                px.chunks(w)
                    .flat_map(|row| &row[p * bw..(p + 1) * bw])
                    .map(|&v| quantise(v, 7))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn quantisation_rounds_to_nearest_level() {
        let q: Vec<u8> = [0, 18, 19, 54, 55, 91, 92, 236, 237, 255]
            .iter()
            .map(|&p| quantise(p, 7))
            .collect();
        assert_eq!(q, [0, 0, 1, 1, 2, 2, 3, 6, 7, 7]);
    }

    #[test]
    fn chunk_bytes() {
        let chunks = |n: u64, level: u8, prev: u8| {
            let mut out = Vec::new();
            write_chunks(&mut out, n, level, prev, 3, 7);
            out
        };
        // Repeat of the starting level 0: run chunk.
        assert_eq!(chunks(5, 0, 0), [0x44]);
        // One pixel: difference chunk, up and down.
        assert_eq!(chunks(1, 3, 0), [0xA3]);
        assert_eq!(chunks(1, 2, 5), [0x9D]);
        // 2–7 pixels: one grey byte, top level stored as 7.
        assert_eq!(chunks(5, 3, 0), [0x2B]);
        assert_eq!(chunks(7, 7, 0), [0x3F]);
        assert_eq!(chunks(3, 0, 4), [0x18]);
        // 8 or more: difference then a run of the rest.
        assert_eq!(chunks(20, 7, 0), [0xA7, 0x52, 0x01]);
        assert_eq!(chunks(8, 1, 0), [0xA1, 0x46]);

        let run = |n: u64| {
            let mut out = Vec::new();
            write_run_chunk(&mut out, n);
            out
        };
        assert_eq!(run(1), [0x40]);
        assert_eq!(run(16), [0x4F]);
        assert_eq!(run(17), [0x50, 0x01]);
        assert_eq!(run(4096), [0x5F, 0xFF]);
        assert_eq!(run(4097), [0x60, 0x00, 0x01]);
        assert_eq!(run(5000), [0x67, 0x38, 0x01]);
        assert_eq!(run(1 << 20), [0x6F, 0xFF, 0xFF]);
        assert_eq!(run((1 << 20) + 1), [0x70, 0x00, 0x00, 0x01]);
        assert_eq!(run((1 << 28) + 1), [0x7F, 0xFF, 0xFF, 0xFF, 0x40]);

        // Empty band: magic, checksum 0xFF, CRLF.
        assert_eq!(encode_band(&[], 3), [0x55, 0xFF, 0x0D, 0x0A]);
    }

    #[test]
    fn other_pixel_widths_round_trip() {
        // Files always use 3 bits, but the codec handles the grey escape
        // and steps too big for a difference chunk at any width.
        let pixels: Vec<u8> = (0..300u32)
            .map(|i| match i % 37 {
                0..=9 => 200,
                10..=11 => 7,
                12..=25 => 255,
                26 => 3,
                _ => ((i * 31) % 256) as u8,
            })
            .collect();
        for bits in [1u8, 2, 3, 4, 5, 8] {
            let max = max_level(bits);
            let q: Vec<u8> = pixels.iter().map(|&v| quantise(v, max)).collect();
            let mut runs: Vec<(u8, u64)> = Vec::new();
            for &l in &q {
                match runs.last_mut() {
                    Some((x, n)) if *x == l => *n += 1,
                    _ => runs.push((l, 1)),
                }
            }
            let band = encode_band(&runs, bits);
            assert_eq!(
                decode_partition(&band, q.len(), bits).unwrap(),
                q,
                "{bits} bits"
            );
        }
    }

    #[test]
    fn tables_point_at_their_blocks() {
        let goo = grey_file();
        let n = goo.layers.len();
        let b = goo_v5(&goo, &|_| {}).unwrap();

        // Header.
        assert_eq!(&b[..4], b"V5.1");
        assert_eq!(&b[4..12], &MAGIC);
        assert_eq!(&b[68..92], b"2026-12-05 10:20:30\0\0\0\0\0");
        assert_eq!(&b[92..109], b"ELEGOO Jupiter 2\0");
        assert_eq!(&b[124..141], b"ELEGOO Jupiter 2\0");
        assert_eq!(&b[188..194], &[0; 6]);
        // Previews: little-endian RGB565, CRLF after each.
        assert_eq!(&b[194..196], &[0x34, 0x12]);
        let crlf = 194 + SMALL_PREVIEW_LEN;
        assert_eq!(&b[crlf..crlf + 2], &CRLF);
        assert_eq!(&b[PARAMS_OFFSET - 2..PARAMS_OFFSET], &CRLF);

        // Parameter block (absolute offsets from the format notes).
        let p = &goo.params;
        assert_eq!(u32_at(&b, PARAMS_OFFSET), n);
        assert_eq!(
            &b[PARAMS_OFFSET + 4..PARAMS_OFFSET + 10],
            &[16, 0, 6, 0, 0, 1]
        );
        assert_eq!(f32_at(&b, 195_332), p.layer_thickness_mm);
        assert_eq!(f32_at(&b, 195_385), p.lift_mm);
        assert!(p.retract_mm > p.layer_thickness_mm);
        assert_eq!(f32_at(&b, 195_401), p.retract_mm - p.layer_thickness_mm);
        assert_eq!(f32_at(&b, 195_450), p.volume_mm3);
        assert_eq!(f32_at(&b, 195_454), p.volume_mm3 * 0.0015);
        assert_eq!(u32_at(&b, 195_470), EXTRA_HEADER_OFFSET);
        assert_eq!(
            u16::from_le_bytes([b[195_475], b[195_476]]),
            p.transition_layers
        );

        // Extra header.
        let x = EXTRA_HEADER_OFFSET;
        assert_eq!(x, 195_477);
        assert_eq!(b[x], 2);
        let ldt = u32_at(&b, x + 1);
        let iedt = u32_at(&b, x + 5);
        let rdt = u32_at(&b, x + 9);
        assert_eq!((b[x + 13], b[x + 14]), (0, 3));
        assert_eq!(ldt, 195_492);
        assert_eq!(b[ldt], LDT_MAGIC);
        assert_eq!(iedt, ldt + 1 + 8 * n);
        assert_eq!(b[iedt], IEDT_MAGIC);
        assert_eq!(rdt, iedt + 1 + 8 * n * PARTITIONS);
        assert_eq!(b[rdt], RDT_MAGIC);
        assert_eq!(u32_at(&b, rdt + 1), 1);
        let resin = u32_at(&b, rdt + 5);
        assert_eq!(u32_at(&b, rdt + 9), RESIN_BLOCK_LEN);

        // Layer definitions: right after the RDT, back to back, each with
        // its layer's values and CRLF at the end.
        let mut next = rdt + RDT_LEN;
        for (i, l) in goo.layers.iter().enumerate() {
            let at = u32_at(&b, ldt + 1 + 8 * i);
            assert_eq!(at, next, "definition {i}");
            assert_eq!(u32_at(&b, ldt + 5 + 8 * i), LAYER_DEF_LEN);
            assert_eq!(f32_at(&b, at + 2), 200.0);
            assert_eq!(f32_at(&b, at + 6), l.def.z_mm);
            assert_eq!(f32_at(&b, at + 10), l.def.exposure_s);
            assert_eq!(f32_at(&b, at + 46), l.def.retract_mm - p.layer_thickness_mm);
            assert_eq!(u16::from_le_bytes([b[at + 62], b[at + 63]]), l.def.pwm);
            assert_eq!(&b[at + 64..at + 66], &CRLF);
            next += LAYER_DEF_LEN;
        }
        // Image bands: right after the definitions, back to back, each
        // framed; then the resin block.
        for e in 0..n * PARTITIONS {
            let at = u32_at(&b, iedt + 1 + 8 * e);
            let len = u32_at(&b, iedt + 5 + 8 * e);
            assert_eq!(at, next, "band {e}");
            assert_eq!(b[at], BAND_MAGIC);
            assert_eq!(&b[at + len - 2..at + len], &CRLF);
            next += len;
        }
        assert_eq!(resin, next);
        assert_eq!(b[resin], RESIN_MAGIC);
        let name = goo.header.profile_name.text();
        let name = ascii(&name);
        assert_eq!(&b[resin + 1..resin + 1 + name.len()], name.as_bytes());
        assert_eq!(b[resin + 1 + name.len()], 0);
        assert_eq!(f32_at(&b, resin + 132), 1.15);
        assert_eq!(u32_at(&b, resin + 136), 0);
        assert_eq!(&b[resin + 140..resin + 142], &CRLF);

        // MD5 trailer over everything before it.
        let body = resin + RESIN_BLOCK_LEN;
        assert_eq!(b.len(), body + MD5_HEX_LEN);
        assert_eq!(
            &b[body..],
            rs_core::hash::hex(&rs_core::hash::md5(&b[..body])).as_bytes()
        );
    }

    #[test]
    fn layer_pixels_round_trip_quantised() {
        let goo = grey_file();
        let done = std::sync::Mutex::new(0.0f64);
        let b = goo_v5(&goo, &|f| {
            let mut d = done.lock().unwrap();
            *d = d.max(f);
        })
        .unwrap();
        assert_eq!(*done.lock().unwrap(), 1.0);
        let iedt = u32_at(&b, EXTRA_HEADER_OFFSET + 5);
        let band_px = goo.pixel_count() / PARTITIONS;
        let mut saw_grey = false;
        for i in 0..goo.layers.len() {
            for (p, want) in expected_bands(&goo, i).iter().enumerate() {
                let e = iedt + 1 + 8 * (i * PARTITIONS + p);
                let (at, len) = (u32_at(&b, e), u32_at(&b, e + 4));
                let got = decode_partition(&b[at..at + len], band_px, PIXEL_BITS).unwrap();
                assert_eq!(&got, want, "layer {i} band {p}");
                saw_grey |= got.iter().any(|&l| l != 0 && l != 7);
            }
        }
        assert!(saw_grey);
    }

    #[test]
    fn long_runs_use_wide_run_chunks() {
        // An empty 160 x 64 layer: each band is one run of 80 x 64 = 5120.
        let goo = file("Tiny", [160, 64], 1, |_, _| 0);
        let b = goo_v5(&goo, &|_| {}).unwrap();
        let iedt = u32_at(&b, EXTRA_HEADER_OFFSET + 5);
        let (at, len) = (u32_at(&b, iedt + 1), u32_at(&b, iedt + 5));
        let m = 5119u32;
        let chunk = [0x60 | (m & 0xF) as u8, (m >> 4) as u8, (m >> 12) as u8];
        let sum = chunk.iter().fold(0u8, |a, &c| a.wrapping_add(c));
        assert_eq!(
            &b[at..at + len],
            &[0x55, chunk[0], chunk[1], chunk[2], !sum, 0x0D, 0x0A]
        );
        // Not the Jupiter 2: the printer's own name is kept.
        assert_eq!(&b[92..97], b"Tiny\0");
    }

    #[test]
    fn rejects_what_it_cannot_write() {
        let odd = file("Tiny", [9, 4], 1, |_, _| 0);
        assert!(matches!(
            goo_v5(&odd, &|_| {}),
            Err(FormatError::BadValue { what: "screen", .. })
        ));
        let mut short = file("Tiny", [8, 4], 1, |_, _| 0);
        short.layers[0].data = rle::encode(&[0u8; 31], rle::EncodeOptions::default()).data;
        assert!(matches!(
            goo_v5(&short, &|_| {}),
            Err(FormatError::Layer { layer: 0, .. })
        ));
    }

    #[test]
    fn decoder_rejects_damaged_bands() {
        let band = encode_band(&[(0, 10), (5, 3), (7, 20)], 3);
        assert_eq!(decode_partition(&band, 33, 3).unwrap().len(), 33);
        let mut bad = band.clone();
        bad[1] ^= 1;
        assert!(decode_partition(&bad, 33, 3).is_err());
        assert!(decode_partition(&band, 32, 3).is_err());
        assert!(decode_partition(&band, 34, 3).is_err());
        assert!(decode_partition(&band[..band.len() - 1], 33, 3).is_err());
        // A step below level 0.
        let low = [0x55, 0x9F, !0x9Fu8, 0x0D, 0x0A];
        assert!(decode_partition(&low, 1, 3).is_err());
    }
}
