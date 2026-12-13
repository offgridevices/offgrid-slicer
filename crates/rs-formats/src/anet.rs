//! Anet N4 and N7 print files (`.n4`, `.n7`), made from a sliced GOO
//! file's layers. Big-endian throughout.
//!
//! * Header: `i32` byte length then UTF-16BE text for the version (`"3"`),
//!   the job name and an empty description (the printer is known to fail
//!   on a non-empty one); `f64` pixel size and layer height (mm); `u32`
//!   base layers and filled base layers (both 0), exposure and bottom
//!   exposure (whole seconds), bottom layers, lift speed (mm/s) and lift
//!   height (mm); the preview's width (260), height (140) and byte length;
//!   the preview, a 16-bit BMP; `f64` resin volume (µl); `u32` print time
//!   (s) and layer count.
//! * Each layer: `u32` lit pixels, `i32` bounds (left, top, right, bottom,
//!   inclusive), `u32` bit count, then the bits. A pixel brighter than 127
//!   is lit; there is no anti-aliasing. The bits start with the width and
//!   height (16 bits each) and the first pixel (1 lit, 0 dark), then each
//!   run, alternately lit and dark, as a 5-bit size `k` and the length in
//!   `k + 1` bits. Values go most significant bit first, filling each byte
//!   from its lowest bit.
//! * Four zero bytes end the file.
//!
//! Each printer takes only its own screen: 1440 × 2560 for the N4 and
//! 2560 × 1600 for the N7. The layer image keeps the GOO file's
//! orientation, as the other formats here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::goo::v3::GooV3File;
use crate::images::layer_pixels;
use crate::zips::preview_rgb;
use crate::{FormatError, Result};

/// Every file ending [`anet`] writes, with the printer's screen.
pub const ENDINGS: &[(&str, [u16; 2])] = &[("n4", [1440, 2560]), ("n7", [2560, 1600])];
const PREVIEW: [usize; 2] = [260, 140];
const BMP_HEADER_LEN: usize = 66;

/// One encoded layer.
struct Layer {
    lit: u32,
    bounds: [i32; 4],
    bits: u32,
    data: Vec<u8>,
}

/// An Anet file for the ending `ext` (`"n4"` or `"n7"`). Layers are
/// encoded on all cores; `progress` hears 0..=1.
pub fn anet(
    goo: &GooV3File,
    ext: &str,
    job: &str,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let &(_, screen) = ENDINGS.iter().find(|e| e.0 == ext).ok_or_else(|| {
        bad(
            "file ending",
            format!("'{ext}' is not an Anet ending; use n4 or n7"),
        )
    })?;
    let p = &goo.params;
    if [p.resolution_x, p.resolution_y] != screen {
        return Err(bad(
            "resolution",
            format!(
                "the Anet {} takes only {} × {} layers; this file is {} × {}",
                ext.to_ascii_uppercase(),
                screen[0],
                screen[1],
                p.resolution_x,
                p.resolution_y
            ),
        ));
    }
    if goo.layers.is_empty() {
        return Err(bad("layer count", "the file has no layers".into()));
    }
    let (w, h) = (usize::from(p.resolution_x), usize::from(p.resolution_y));
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let layers: Vec<Layer> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(encode(&px, w, h))
        })
        .collect::<Result<_>>()?;

    let mut out = BeWriter::with_capacity(
        80 * 1024 + layers.iter().map(|l| l.data.len() + 24).sum::<usize>(),
    );
    let text = |out: &mut BeWriter, s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.u32((units.len() * 2) as u32);
        for u in units {
            out.u16(u);
        }
    };
    let f64 = |out: &mut BeWriter, v: f64| out.bytes(&v.to_be_bytes());
    let f = |v: f32| f64::from(v);
    let whole = |v: f64| v.round().clamp(0.0, f64::from(u32::MAX)) as u32;
    text(&mut out, "3");
    text(&mut out, job.trim());
    text(&mut out, "");
    let pixel_mm = (f(p.platform_x_mm) / w as f64).max(f(p.platform_y_mm) / h as f64);
    f64(&mut out, (pixel_mm * 1000.0).round() / 1000.0);
    f64(&mut out, crate::zips::dec(p.layer_thickness_mm));
    for v in [
        0,
        0,
        exposure_word(p.exposure_s),
        exposure_word(p.bottom_exposure_s),
        p.bottom_layers,
        whole(f(p.lift_speed_mm_min) / 60.0),
        whole(f(p.lift_mm)),
    ] {
        out.u32(v);
    }
    let preview = preview_bmp(goo);
    out.u32(PREVIEW[0] as u32);
    out.u32(PREVIEW[1] as u32);
    out.u32(preview.len() as u32);
    out.bytes(&preview);
    f64(
        &mut out,
        (f64::from(p.volume_mm3) * 1000.0).round() / 1000.0,
    );
    out.u32(p.print_time_s);
    out.u32(n as u32);
    for l in &layers {
        out.u32(l.lit);
        for v in l.bounds {
            out.u32(v as u32);
        }
        out.u32(l.bits);
        out.bytes(&l.data);
    }
    out.u32(0); // supports, never used
    Ok(out.buf)
}

/// The preview as the printer reads it: a 66-byte BMP header with the
/// values the printer expects (including its two size fields, which do not
/// match the picture), then the rows top to bottom, each pixel 16 bits
/// little-endian with blue in the top five bits and red in the lowest.
fn preview_bmp(goo: &GooV3File) -> Vec<u8> {
    let [pw, ph] = PREVIEW;
    let mut b = Vec::with_capacity(BMP_HEADER_LEN + pw * ph * 2);
    let le32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let le16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(b"BM");
    le32(&mut b, 1186); // file size, as the printer expects
    le32(&mut b, 0);
    le32(&mut b, BMP_HEADER_LEN as u32);
    le32(&mut b, 40); // info header size
    le32(&mut b, pw as u32);
    le32(&mut b, ph as u32);
    le16(&mut b, 1); // planes
    le16(&mut b, 16); // bits per pixel
    le32(&mut b, 3); // bit fields
    le32(&mut b, 1120); // image size, as the printer expects
    le32(&mut b, 2834); // 72 dpi across
    le32(&mut b, 2834); // and down
    le32(&mut b, 0);
    le32(&mut b, 0);
    for mask in [0xF800, 0x07E0, 0x001F] {
        le32(&mut b, mask);
    }
    debug_assert_eq!(b.len(), BMP_HEADER_LEN);
    for c in preview_rgb(goo, pw, ph).chunks(3) {
        let v = (u16::from(c[2] >> 3) << 11) | (u16::from(c[1] >> 2) << 5) | u16::from(c[0] >> 3);
        le16(&mut b, v);
    }
    b
}

/// Bits written most significant first, each byte filled from its lowest
/// bit.
struct Bits {
    data: Vec<u8>,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, width: u32) {
        for k in (0..width).rev() {
            let at = self.count as usize;
            if at / 8 == self.data.len() {
                self.data.push(0);
            }
            if value >> k & 1 == 1 {
                self.data[at / 8] |= 1 << (at % 8);
            }
            self.count += 1;
        }
    }
}

fn encode(px: &[u8], w: usize, h: usize) -> Layer {
    let lit = |v: u8| v > 127;
    let mut bits = Bits {
        data: Vec::new(),
        count: 0,
    };
    bits.put(w as u32, 16);
    bits.put(h as u32, 16);
    bits.put(u32::from(px.first().is_some_and(|&v| lit(v))), 1);
    let mut count = 0u32;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    let mut i = 0;
    while i < px.len() {
        let on = lit(px[i]);
        let start = i;
        while i < px.len() && lit(px[i]) == on {
            i += 1;
        }
        let run = (i - start) as u32;
        if on {
            count += run;
            for at in [start, i - 1] {
                y0 = y0.min(at / w);
                y1 = y1.max(at / w);
            }
            // A run spanning rows touches every column in between.
            if start / w != (i - 1) / w {
                x0 = 0;
                x1 = w - 1;
            } else {
                x0 = x0.min(start % w);
                x1 = x1.max((i - 1) % w);
            }
        }
        let size = 32 - (run - 1).leading_zeros();
        bits.put(size, 5);
        bits.put(run, size + 1);
    }
    let bounds = if count == 0 {
        [0; 4]
    } else {
        [x0 as i32, y0 as i32, x1 as i32, y1 as i32]
    };
    Layer {
        lit: count,
        bounds,
        bits: bits.count,
        data: bits.data,
    }
}

/// The whole seconds an Anet file holds for an exposure of `s` seconds.
fn exposure_word(s: f32) -> u32 {
    s.round().clamp(0.0, u32::MAX as f32) as u32
}

/// The bottom and normal exposures, s, an Anet file holds for these.
pub(crate) fn stored_exposures(bottom_s: f32, normal_s: f32) -> [f32; 2] {
    [bottom_s, normal_s].map(|s| exposure_word(s) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Bits back to pixels, as a printer reads them.
    fn decode(data: &[u8], bits: u32) -> (u32, u32, Vec<u8>) {
        let get = |pos: u32, count: u32| {
            (pos..pos + count).fold(0u32, |v, i| {
                v << 1 | u32::from(data[(i / 8) as usize] >> (i % 8) & 1)
            })
        };
        let (w, h) = (get(0, 16), get(16, 16));
        let mut v = if get(32, 1) == 1 { 255 } else { 0 };
        let mut at = 33;
        let mut out = Vec::new();
        while at < bits {
            let k = get(at, 5);
            let run = get(at + 5, k + 1);
            at += k + 6;
            out.extend(std::iter::repeat_n(v, run as usize));
            v = !v;
        }
        (w, h, out)
    }

    #[test]
    fn anet_files_hold_settings_preview_and_bit_runs() {
        let printer = PrinterProfile::custom("N4", [1440, 2560], [50.0, 50.0], 135.0, [false; 2]);
        let (w, h) = (1440, 2560);
        let mut a = vec![0u8; w * h];
        for y in 100..200 {
            a[y * w + 300..y * w + 700].fill(255);
        }
        a[150 * w + 299] = 100; // dim: dark
        a[150 * w + 700] = 128; // just lit
        let goo = test_goo(&printer, vec![a.clone(), vec![0; w * h]]);
        let p = &goo.params;
        let d = anet(&goo, "n4", "cube", &|_| ()).unwrap();
        let mut r = crate::bytes::BeReader::new(&d);
        let mut text = || {
            let len = r.u32().unwrap() as usize;
            let b = r.take(len).unwrap();
            String::from_utf16(
                &b.chunks(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        assert_eq!([text(), text(), text()], ["3", "cube", ""]);
        let f64 = |r: &mut crate::bytes::BeReader| f64::from_be_bytes(r.array().unwrap());
        assert_eq!(f64(&mut r), 0.05);
        assert_eq!(f64(&mut r), crate::zips::dec(p.layer_thickness_mm));
        let words: Vec<u32> = (0..7).map(|_| r.u32().unwrap()).collect();
        assert_eq!(words[2], p.exposure_s.round() as u32);
        assert_eq!(words[4], p.bottom_layers);
        assert_eq!([r.u32().unwrap(), r.u32().unwrap()], [260, 140]);
        let len = r.u32().unwrap() as usize;
        assert_eq!(len, 72866);
        assert_eq!(&r.take(len).unwrap()[..2], b"BM");
        f64(&mut r);
        r.u32().unwrap();
        assert_eq!(r.u32().unwrap(), 2, "layers");
        let mut want = a.clone();
        want[150 * w + 299] = 0;
        want[150 * w + 700] = 255;
        for (i, image) in [want, vec![0; w * h]].into_iter().enumerate() {
            let lit = r.u32().unwrap();
            let bounds: Vec<u32> = (0..4).map(|_| r.u32().unwrap()).collect();
            let bits = r.u32().unwrap();
            let data = r.take(bits.div_ceil(8) as usize).unwrap();
            let (dw, dh, got) = decode(data, bits);
            assert_eq!((dw, dh), (w as u32, h as u32));
            assert!(got == image, "layer {i} differs");
            if i == 0 {
                assert_eq!(lit, 100 * 400 + 1);
                assert_eq!(bounds, [300, 100, 700, 199]);
            } else {
                assert_eq!((lit, bounds), (0, vec![0; 4]));
            }
        }
        assert_eq!(r.u32().unwrap(), 0);
        assert_eq!(r.remaining(), 0);

        let err = anet(&goo, "n7", "cube", &|_| ()).unwrap_err().to_string();
        assert!(err.contains("2560 × 1600"), "{err}");
        let err = anet(&goo, "n5", "cube", &|_| ()).unwrap_err().to_string();
        assert!(err.contains("not an Anet ending"), "{err}");
    }
}
