//! Vlare Open File Format (`.osf`) print files, made from a sliced GOO
//! file's layers. Big-endian throughout.
//!
//! * Header: `u32` header length (everything before the first layer),
//!   `u16` version 4, `u8` 2.
//! * Four previews, 148 × 80, 300 × 140, 208 × 116 and 404 × 240, each a
//!   `u24` byte length then RGB565 (little-endian pixels).
//! * Settings: resolution, pixel size (µm × 100), mirror (1 across, 2
//!   down, 3 both), bottom and normal light power, anti-aliasing,
//!   distortion and delayed-exposure switches, layer count, one parameter
//!   set, the last layer's index, then (`u24` unless noted) layer height
//!   (mm × 100 000), `u8` bottom layers, exposure and bottom exposure
//!   (s × 100), two support delays, `u8` transition layers and type, the
//!   transition step, the waits after cure, after lift and before cure
//!   (s × 100), lift and retract heights as their slow part and total
//!   (mm × 1000) for bottom and normal layers, then per move (bottom lift,
//!   lift, bottom retract, retract) a start, slow and fast speed (`u16`
//!   mm/min) and an acceleration step, the end speeds with deceleration
//!   steps, and the bottom waits (`u16`, s × 100).
//! * Each layer: `\r\n`, `u32` token count, `u16` first row with light,
//!   then grey runs from that row's start to the end of the row with the
//!   last lit pixel. A token is the grey with its low bit as the "run"
//!   flag: alone it is one pixel; flagged, a length follows in one to four
//!   bytes (high bits `0`, `10`, `110`, `1110` mark the size).
//!
//! The layer image keeps the GOO file's orientation, as the other formats
//! here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::goo::v3::GooV3File;
use crate::images::layer_pixels;
use crate::zips::preview_rgb;
use crate::{FormatError, Result};

const PREVIEWS: [[usize; 2]; 4] = [[148, 80], [300, 140], [208, 116], [404, 240]];
/// A layer starts with these two bytes; a run token must not look like it.
const MARK: [u8; 2] = [0x0D, 0x0A];

/// One encoded layer: first row with light, token count, tokens.
struct Layer {
    start_row: u16,
    tokens: u32,
    data: Vec<u8>,
}

/// A Vlare `.osf` file. Layers are encoded on all cores; `progress` hears
/// 0..=1.
pub fn osf(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    if goo.layers.is_empty() {
        return Err(bad("layer count", "the file has no layers".into()));
    }
    let w = usize::from(p.resolution_x);
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let layers: Vec<Layer> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(encode(&px, w))
        })
        .collect::<Result<_>>()?;

    let previews: Vec<Vec<u8>> = PREVIEWS
        .iter()
        .map(|&[pw, ph]| {
            preview_rgb(goo, pw, ph)
                .chunks(3)
                .flat_map(|c| {
                    let v = (u16::from(c[0] >> 3) << 11)
                        | (u16::from(c[1] >> 2) << 5)
                        | u16::from(c[2] >> 3);
                    v.to_le_bytes()
                })
                .collect()
        })
        .collect();
    let settings = settings(goo);
    let head_len = 4 + 2 + 1 + previews.iter().map(|v| 3 + v.len()).sum::<usize>() + settings.len();

    let mut out =
        BeWriter::with_capacity(head_len + layers.iter().map(|l| l.data.len() + 8).sum::<usize>());
    out.u32(head_len as u32);
    out.u16(4);
    out.u8(2);
    for v in &previews {
        u24(&mut out, v.len() as f64);
        out.bytes(v);
    }
    out.bytes(&settings);
    debug_assert_eq!(out.buf.len(), head_len);
    for l in &layers {
        out.bytes(&MARK);
        out.u32(l.tokens);
        out.u16(l.start_row);
        out.bytes(&l.data);
    }
    Ok(out.buf)
}

/// A `u24`, rounded and held to its range.
fn u24(out: &mut BeWriter, v: f64) {
    let v = v.round().clamp(0.0, f64::from(0xFF_FFFF)) as u32;
    out.bytes(&v.to_be_bytes()[1..]);
}

fn word(v: f64) -> u16 {
    v.round().clamp(0.0, f64::from(u16::MAX)) as u16
}

fn settings(goo: &GooV3File) -> Vec<u8> {
    let p = &goo.params;
    let f = |v: f32| f64::from(v);
    let mut s = BeWriter::with_capacity(160);
    let pixel_um = (f(p.platform_x_mm) / f64::from(p.resolution_x.max(1)))
        .max(f(p.platform_y_mm) / f64::from(p.resolution_y.max(1)))
        * 1000.0;
    s.u16(p.resolution_x);
    s.u16(p.resolution_y);
    s.u16(word(pixel_um * 100.0));
    s.u8(u8::from(p.mirror_x != 0) | (u8::from(p.mirror_y != 0) << 1));
    s.u8(p.bottom_pwm.min(255) as u8);
    s.u8(p.pwm.min(255) as u8);
    s.u8(u8::from(goo.header.anti_aliasing_level > 1));
    s.u8(0); // distortion compensation off
    s.u8(0); // delayed exposure off
    let n = goo.layers.len() as u32;
    s.u32(n);
    s.u16(1);
    s.u32(n - 1);
    u24(&mut s, f(p.layer_thickness_mm) * 100_000.0);
    s.u8(p.bottom_layers.min(255) as u8);
    u24(&mut s, f(p.exposure_s) * 100.0);
    u24(&mut s, f(p.bottom_exposure_s) * 100.0);
    u24(&mut s, 50.0);
    u24(&mut s, 50.0);
    s.u8(p.transition_layers.min(255) as u8);
    s.u8(0);
    let step = if p.transition_layers > 0 {
        f(p.bottom_exposure_s - p.exposure_s) / f64::from(p.transition_layers + 1)
    } else {
        0.0
    };
    u24(&mut s, step * 100.0);
    u24(&mut s, f(p.wait_before_lift_s) * 100.0);
    u24(&mut s, f(p.wait_after_lift_s) * 100.0);
    u24(&mut s, f(p.wait_after_retract_s) * 100.0);
    // Lifts: the slow first part and the total; retracts: the slow last
    // part and the total (all the way back).
    let lift_total = |a: f32, b: f32| f(a) + f(b.max(0.0));
    let bottom_total = lift_total(p.bottom_lift_mm, p.bottom_lift2_mm);
    let total = lift_total(p.lift_mm, p.lift2_mm);
    for v in [
        f(p.bottom_lift_mm),
        bottom_total,
        f(p.lift_mm),
        total,
        f(p.bottom_retract2_mm).min(bottom_total),
        bottom_total,
        f(p.retract2_mm).min(total),
        total,
    ] {
        u24(&mut s, v * 1000.0);
    }
    s.u8(0); // acceleration type
    let speed = |v: f32| word(f(v));
    let fast = |a: f32, b: f32| if b > 0.0 { speed(b) } else { speed(a) };
    for (slow, fastest) in [
        (
            speed(p.bottom_lift_speed_mm_min),
            fast(p.bottom_lift_speed_mm_min, p.bottom_lift2_speed_mm_min),
        ),
        (
            speed(p.lift_speed_mm_min),
            fast(p.lift_speed_mm_min, p.lift2_speed_mm_min),
        ),
        (
            fast(
                p.bottom_retract_speed_mm_min,
                p.bottom_retract2_speed_mm_min,
            ),
            speed(p.bottom_retract_speed_mm_min),
        ),
        (
            fast(p.retract_speed_mm_min, p.retract2_speed_mm_min),
            speed(p.retract_speed_mm_min),
        ),
    ] {
        s.u16(80);
        s.u16(slow);
        s.u16(fastest);
        s.u8(5);
    }
    for _ in 0..4 {
        s.u16(7);
        s.u8(5);
    }
    s.u16(word(f(p.bottom_wait_before_lift_s) * 100.0));
    s.u16(word(f(p.bottom_wait_after_lift_s) * 100.0));
    s.u16(word(f(p.bottom_wait_after_retract_s) * 100.0));
    s.u16(0);
    s.u8(0); // protocol
    s.buf
}

/// The layer's runs from the start of its first lit row to the end of its
/// last lit row.
fn encode(px: &[u8], w: usize) -> Layer {
    let (Some(first), Some(last)) = (
        px.iter().position(|&v| v != 0),
        px.iter().rposition(|&v| v != 0),
    ) else {
        return Layer {
            start_row: 0,
            tokens: 0,
            data: Vec::new(),
        };
    };
    let w = w.max(1);
    let start_row = first / w;
    let end = (last / w + 1) * w;
    let mut data = Vec::new();
    let mut tokens = 0u32;
    let span = &px[start_row * w..end.min(px.len())];
    let mut i = 0;
    while i < span.len() {
        let g = span[i];
        let from = i;
        while i < span.len() && span[i] == g {
            i += 1;
        }
        tokens += put(&mut data, g, i - from);
    }
    Layer {
        start_row: start_row as u16,
        tokens,
        data,
    }
}

/// Writes a run of `len` pixels of grey `g`; returns the tokens written.
fn put(out: &mut Vec<u8>, g: u8, mut len: usize) -> u32 {
    let mut tokens = 0;
    while len > 0 {
        if len == 1 {
            out.push(g & 0xFE);
            return tokens + 1;
        }
        let mut take = len.min(0x0FFF_FFFF);
        // A run of 10 or 11 at grey 13 would read as the next layer's
        // mark: split it.
        if g | 1 == MARK[0] && (take == 10 || take == 11) {
            take = 9;
        }
        out.push(g | 1);
        let t = take as u32;
        match t {
            0..=0x7F => out.push(t as u8),
            0x80..=0x3FFF => out.extend_from_slice(&[(t >> 8) as u8 | 0x80, t as u8]),
            0x4000..=0x1F_FFFF => {
                out.extend_from_slice(&[(t >> 16) as u8 | 0xC0, (t >> 8) as u8, t as u8]);
            }
            _ => out.extend_from_slice(&[
                (t >> 24) as u8 | 0xE0,
                (t >> 16) as u8,
                (t >> 8) as u8,
                t as u8,
            ]),
        }
        tokens += 1;
        len -= take;
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::BeReader;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Tokens back to pixels, stopping at the next layer's mark as a
    /// reader does.
    fn decode(d: &[u8], at: &mut usize) -> Vec<u8> {
        let mut out = Vec::new();
        while *at < d.len() {
            let b = d[*at];
            if b & 1 == 0 {
                out.push(b);
                *at += 1;
                continue;
            }
            let s = d[*at + 1];
            if b == MARK[0] && (s == 0x0A || s == 0x0B) {
                break;
            }
            let (len, size) = match s {
                0x00..=0x7F => (usize::from(s), 1),
                0x80..=0xBF => ((usize::from(s & 0x3F) << 8) | usize::from(d[*at + 2]), 2),
                0xC0..=0xDF => (
                    (usize::from(s & 0x1F) << 16)
                        | (usize::from(d[*at + 2]) << 8)
                        | usize::from(d[*at + 3]),
                    3,
                ),
                _ => panic!("unexpected length byte {s:#x}"),
            };
            out.extend(std::iter::repeat_n(b & 0xFE, len));
            *at += 1 + size;
        }
        out
    }

    #[test]
    fn osf_files_hold_settings_previews_and_layer_runs() {
        let printer = PrinterProfile::custom("Vlare", [200, 4], [50.0, 50.0], 100.0, [false; 2]);
        let mut a = vec![0u8; 800];
        // Row 1 on: a lone pixel, a run of 10 at grey 13 (must not look
        // like a layer mark), a long lit run over the row's end.
        a[205] = 0x80;
        a[210..220].fill(0x0D);
        a[250..550].fill(255);
        let goo = test_goo(&printer, vec![a.clone(), vec![0; 800]]);
        let d = osf(&goo, &|_| ()).unwrap();
        let mut r = BeReader::new(&d);
        let head = r.u32().unwrap() as usize;
        assert_eq!((r.u16().unwrap(), r.u8().unwrap()), (4, 2));
        for [w, h] in PREVIEWS {
            let len = r.take(3).unwrap();
            let len = usize::from(len[0]) << 16 | usize::from(len[1]) << 8 | usize::from(len[2]);
            assert_eq!(len, w * h * 2);
            r.take(len).unwrap();
        }
        assert_eq!([r.u16().unwrap(), r.u16().unwrap()], [200, 4]);
        assert_eq!(r.u16().unwrap(), 5000, "pixel µm × 100");
        r.take(6).unwrap();
        assert_eq!(r.u32().unwrap(), 2, "layers");

        let mut at = head;
        assert_eq!(&d[at..at + 2], &MARK);
        let tokens = u32::from_be_bytes(d[at + 2..at + 6].try_into().unwrap());
        let row = u16::from_be_bytes([d[at + 6], d[at + 7]]);
        assert_eq!(row, 1);
        at += 8;
        let px = decode(&d, &mut at);
        // Rows 1 to 2 (the last lit row), greys with their low bit cleared.
        let want: Vec<u8> = a[200..600].iter().map(|v| v & 0xFE).collect();
        assert_eq!(px, want);
        assert!(tokens >= 6, "{tokens}");
        // The empty layer: no tokens.
        assert_eq!(&d[at..], &[0x0D, 0x0A, 0, 0, 0, 0, 0, 0]);
        // Lengths take more bytes as they grow.
        let mut v = Vec::new();
        assert_eq!(put(&mut v, 0xFF, 0x4000), 1);
        assert_eq!(v, vec![0xFF, 0xC0, 0x40, 0x00]);
    }
}
