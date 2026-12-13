//! Creality Halot `.cxdlp` print files (version 3), made from a sliced
//! GOO file's layers.
//!
//! Layout, big-endian unless noted:
//!
//! * Header: `u32` 9 and `CXSW3DV2\0`; `u16` version 3; the printer's
//!   model code (`u32` length with the closing zero, text, zero); `u16`
//!   layer count, resolution X and Y; 64 zero bytes.
//! * Three previews, 116², 290² and 290² RGB565, each followed by `\r\n`.
//! * Settings: screen width, height and layer height as UTF-16BE text,
//!   each after a `u32` byte length; then `u16` exposure (tenths of a
//!   second), light-off wait (seconds, at least 1), bottom exposure
//!   (seconds), bottom layers, bottom lift (mm) and speed (mm/s), lift,
//!   lift speed, retract speed, bottom and normal light power.
//! * One `u32` per layer: its largest lit piece, mm² × 1000; `\r\n`.
//! * Slicer block: software and material names (as the model code), then
//!   compensation and anti-aliasing switches, its numbers little-endian;
//!   `\r\n`.
//! * Each layer: `u32` area as above, `u32` line count, the lines, `\r\n`.
//!   A line is one run of a single grey down a pixel column: start Y and
//!   end Y (inclusive, 13 bits each) and X (14 bits) packed in five bytes,
//!   then the grey byte.
//! * Footer: `u32` 9 and `CXSW3DV2\0`, then a `u32` CRC-32 (table
//!   0xEDB88320, starting from 0, no final inversion) of everything
//!   before it.
//!
//! The layer image keeps the GOO file's orientation, as the other formats
//! here do.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::goo::v3::{BIG_PREVIEW_LEN, GooV3File, SMALL_PREVIEW_LEN};
use crate::images::layer_pixels;
use crate::{FormatError, Result};

const MAGIC: &[u8] = b"CXSW3DV2\0";
const VERSION: u16 = 3;
const BREAK: &[u8] = b"\r\n";

/// Halot printers by model code: words in the printer's name that pick
/// one, and its screen in pixels.
const MODELS: &[(&str, &[&str], [u16; 2])] = &[
    ("CL-103", &["mage pro"], [7680, 4320]),
    ("CL-103L", &["mage"], [7680, 4320]),
    ("CL-92", &["sky plus"], [5760, 3600]),
    ("CL925", &["ray"], [5760, 3600]),
    ("CL-89", &["sky"], [3840, 2400]),
    ("CL-89L", &["lite"], [3840, 2400]),
    ("CL-79", &["one plus"], [4320, 2560]),
    ("CL-70", &["one pro"], [2560, 2400]),
    ("CL-60", &["one"], [1620, 2560]),
    ("CL-133", &["max"], [3840, 2160]),
    ("HALOT-X1", &["x1"], [15120, 6230]),
];

/// The Halot model code for a printer called `name` with a screen of
/// `res` pixels: a printer named by its code keeps it; otherwise the words
/// of its name pick among the models with that screen, else the first.
pub fn model_code(name: &str, res: [u16; 2]) -> Option<&'static str> {
    if let Some(m) = MODELS
        .iter()
        .find(|m| m.0.eq_ignore_ascii_case(name.trim()))
    {
        return Some(m.0);
    }
    let lower = name.to_lowercase();
    let fits = |r: [u16; 2]| r == res || [r[1], r[0]] == res;
    MODELS
        .iter()
        .find(|(_, words, r)| fits(*r) && words.iter().any(|w| lower.contains(w)))
        .or_else(|| MODELS.iter().find(|(_, _, r)| fits(*r)))
        .map(|m| m.0)
}

/// A `.cxdlp` file of `goo`'s layers. Layers are encoded on all cores;
/// `progress` hears 0..=1.
pub fn cxdlp(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let name = goo.header.printer_name.text();
    let model = model_code(&name, [p.resolution_x, p.resolution_y]).ok_or_else(|| {
        bad(
            "printer",
            format!(
                "'{name}' ({} × {} pixels) is not a Creality Halot printer",
                p.resolution_x, p.resolution_y
            ),
        )
    })?;
    let count = u16::try_from(goo.layers.len())
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            bad(
                "layer count",
                format!("{}; a .cxdlp holds 1 to 65535", goo.layers.len()),
            )
        })?;
    if p.resolution_x >= 1 << 14 || p.resolution_y >= 1 << 13 {
        return Err(bad(
            "resolution",
            format!(
                "{} × {}; a .cxdlp reaches 16383 × 8191",
                p.resolution_x, p.resolution_y
            ),
        ));
    }
    if goo.small_preview.len() != SMALL_PREVIEW_LEN || goo.big_preview.len() != BIG_PREVIEW_LEN {
        return Err(bad("preview", "the GOO previews are the wrong size".into()));
    }

    let (w, h) = (usize::from(p.resolution_x), usize::from(p.resolution_y));
    let pixel_mm2 = f64::from(p.platform_x_mm) / w as f64 * f64::from(p.platform_y_mm) / h as f64;
    let done = AtomicUsize::new(0);
    let n = goo.layers.len();
    let layers: Vec<(u32, Vec<u8>)> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let (lines, largest) = column_runs(&px, w, h);
            let area = (largest as f64 * pixel_mm2 * 1000.0)
                .round()
                .min(f64::from(u32::MAX)) as u32;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok((area, lines))
        })
        .collect::<Result<_>>()?;

    let mut out =
        BeWriter::with_capacity(64 * 1024 + layers.iter().map(|l| l.1.len() + 10).sum::<usize>());
    out.u32(MAGIC.len() as u32);
    out.bytes(MAGIC);
    out.u16(VERSION);
    text(&mut out, model);
    out.u16(count);
    out.u16(p.resolution_x);
    out.u16(p.resolution_y);
    out.bytes(&[0; 64]);
    for preview in [&goo.small_preview, &goo.big_preview, &goo.big_preview] {
        out.bytes(preview);
        out.bytes(BREAK);
    }
    wide(&mut out, &decimal(p.platform_x_mm));
    wide(&mut out, &decimal(p.platform_y_mm));
    wide(&mut out, &decimal(p.layer_thickness_mm));
    let [bottom_exposure, exposure] = exposure_words(p.bottom_exposure_s, p.exposure_s);
    out.u16(exposure);
    out.u16(word(p.light_off_delay_s).max(1));
    out.u16(bottom_exposure);
    out.u16(u16::try_from(p.bottom_layers).unwrap_or(u16::MAX));
    let (bottom, normal) = (p.bottom_one_stage(), p.one_stage());
    out.u16(word(bottom.lift_mm));
    out.u16(word(bottom.lift_speed_mm_min / 60.0));
    out.u16(word(normal.lift_mm));
    out.u16(word(normal.lift_speed_mm_min / 60.0));
    out.u16(word(p.shared_retract_speed_mm_min() / 60.0));
    out.u16(p.bottom_pwm.min(255));
    out.u16(p.pwm.min(255));
    for (area, _) in &layers {
        out.u32(*area);
    }
    out.bytes(BREAK);

    // The slicer block; its numbers are little-endian.
    text(&mut out, "OffGrid Slicer");
    text(&mut out, &goo.header.profile_name.text());
    out.u8(0); // distortion compensation off
    out.bytes(&600u32.to_le_bytes());
    out.bytes(&300_000u32.to_le_bytes());
    out.u8(0); // XY compensation off
    out.bytes(&0u16.to_le_bytes());
    out.u8(0); // Z compensation off
    out.bytes(&1000u16.to_le_bytes());
    out.u8(u8::from(goo.header.anti_aliasing_level > 1));
    out.u8(1);
    out.u8(255);
    out.u8(u8::from(goo.header.blur_level > 0));
    out.u8(u8::try_from(goo.header.blur_level).unwrap_or(u8::MAX));
    out.bytes(BREAK);

    for (area, lines) in &layers {
        out.u32(*area);
        out.u32((lines.len() / 6) as u32);
        out.bytes(lines);
        out.bytes(BREAK);
    }
    out.u32(MAGIC.len() as u32);
    out.bytes(MAGIC);
    let mut data = out.buf;
    let sum = crc(&data);
    data.extend_from_slice(&sum.to_be_bytes());
    if u32::try_from(data.len()).is_err() {
        return Err(bad(
            "file size",
            format!("{} bytes; at most 4 GiB", data.len()),
        ));
    }
    Ok(data)
}

/// The layer's lines (six bytes each, column by column), and the pixel
/// count of its largest lit piece.
fn column_runs(px: &[u8], w: usize, h: usize) -> (Vec<u8>, usize) {
    let mut lines = Vec::new();
    // Lit runs of the column before and this one, for the pieces:
    // (start, end inclusive, piece).
    let mut pieces = Pieces::default();
    let mut before: Vec<(usize, usize, usize)> = Vec::new();
    let mut now: Vec<(usize, usize, usize)> = Vec::new();
    for x in 0..w {
        now.clear();
        let mut y = 0;
        while y < h {
            let g = px[y * w + x];
            if g == 0 {
                y += 1;
                continue;
            }
            let start = y;
            // One line per grey.
            while y < h && px[y * w + x] == g {
                y += 1;
            }
            put_line(&mut lines, start, y - 1, x, g);
            // Lit runs of any grey join into one piece.
            match now.last_mut() {
                Some(r) if r.1 + 1 == start => r.1 = y - 1,
                _ => now.push((start, y - 1, usize::MAX)),
            }
        }
        // Each run joins the runs it touches in the column before.
        let mut j = 0;
        for r in &mut now {
            let mut id = None;
            while j < before.len() && before[j].1 < r.0 {
                j += 1;
            }
            let mut k = j;
            while k < before.len() && before[k].0 <= r.1 {
                let b = before[k].2;
                id = Some(match id {
                    None => pieces.find(b),
                    Some(a) => pieces.join(a, b),
                });
                k += 1;
            }
            let id = id.unwrap_or_else(|| pieces.add());
            pieces.size[id] += r.1 + 1 - r.0;
            r.2 = id;
        }
        std::mem::swap(&mut before, &mut now);
    }
    let largest = (0..pieces.size.len())
        .filter(|&i| pieces.parent[i] == i)
        .map(|i| pieces.size[i])
        .max()
        .unwrap_or(0);
    (lines, largest)
}

/// Union-find over the lit pieces of a layer, with their pixel counts.
#[derive(Default)]
pub(crate) struct Pieces {
    pub(crate) parent: Vec<usize>,
    pub(crate) size: Vec<usize>,
}

impl Pieces {
    pub(crate) fn add(&mut self) -> usize {
        self.parent.push(self.parent.len());
        self.size.push(0);
        self.parent.len() - 1
    }

    pub(crate) fn find(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) -> usize {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[b] = a;
            self.size[a] += self.size[b];
            self.size[b] = 0;
        }
        a
    }
}

fn put_line(out: &mut Vec<u8>, y0: usize, y1: usize, x: usize, grey: u8) {
    let (y0, y1, x) = (y0 as u32, y1 as u32, x as u32);
    // y0: 13 bits, y1: 13 bits, x: 14 bits, packed big-endian.
    let packed: u64 = (u64::from(y0) << 27) | (u64::from(y1) << 14) | u64::from(x);
    out.extend_from_slice(&packed.to_be_bytes()[3..]);
    out.push(grey);
}

/// `u32` length (with the closing zero), the text, a zero.
fn text(out: &mut BeWriter, s: &str) {
    out.u32(s.len() as u32 + 1);
    out.bytes(s.as_bytes());
    out.u8(0);
}

/// `u32` byte length, then the text as UTF-16BE.
pub(crate) fn wide(out: &mut BeWriter, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    out.u32(units.len() as u32 * 2);
    for u in units {
        out.u16(u);
    }
}

/// A number with at most three decimals and no trailing zeros.
pub(crate) fn decimal(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// CRC-32 with the reflected 0xEDB88320 table, from 0 and not inverted
/// at the end (as Halot printers check it).
pub fn crc(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 == 0 {
                    c >> 1
                } else {
                    (c >> 1) ^ 0xEDB8_8320
                };
            }
            *v = c;
        }
        t
    });
    data.iter()
        .fold(0u32, |c, &b| table[usize::from((c as u8) ^ b)] ^ (c >> 8))
}

fn word(v: f32) -> u16 {
    v.round().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// The words a CXDLP file holds for the bottom and normal exposures:
/// whole seconds and tenths of a second.
fn exposure_words(bottom_s: f32, normal_s: f32) -> [u16; 2] {
    [word(bottom_s), word(normal_s * 10.0)]
}

/// The bottom and normal exposures, s, a CXDLP file holds for these.
pub(crate) fn stored_exposures(bottom_s: f32, normal_s: f32) -> [f32; 2] {
    let [bottom, normal] = exposure_words(bottom_s, normal_s);
    [f32::from(bottom), f32::from(normal) / 10.0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::BeReader;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Read the file back: the settings, and each layer as pixels.
    fn read(data: &[u8], w: usize, h: usize) -> (Vec<u16>, Vec<u32>, Vec<Vec<u8>>) {
        let (body, sum) = data.split_at(data.len() - 4);
        assert_eq!(crc(body), u32::from_be_bytes(sum.try_into().unwrap()));
        let mut r = BeReader::new(data);
        assert_eq!(r.u32().unwrap(), 9);
        r.expect(MAGIC, "magic").unwrap();
        assert_eq!(r.u16().unwrap(), 3);
        let len = r.u32().unwrap() as usize;
        assert_eq!(r.take(len).unwrap(), b"CL-60\0");
        let count = usize::from(r.u16().unwrap());
        assert_eq!([r.u16().unwrap(), r.u16().unwrap()], [w as u16, h as u16]);
        r.take(64).unwrap();
        for side in [116, 290, 290] {
            r.take(side * side * 2).unwrap();
            r.expect(BREAK, "break").unwrap();
        }
        let wide = |r: &mut BeReader| {
            let n = r.u32().unwrap() as usize;
            let b = r.take(n).unwrap();
            let u: Vec<u16> = b
                .chunks(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&u).unwrap()
        };
        assert_eq!(
            [wide(&mut r), wide(&mut r), wide(&mut r)],
            ["81".to_string(), "128".to_string(), "0.05".to_string()]
        );
        let settings: Vec<u16> = (0..11).map(|_| r.u16().unwrap()).collect();
        let areas: Vec<u32> = (0..count).map(|_| r.u32().unwrap()).collect();
        r.expect(BREAK, "break").unwrap();
        for _ in 0..2 {
            let n = r.u32().unwrap() as usize;
            r.take(n).unwrap();
        }
        r.take(1 + 4 + 4 + 1 + 2 + 1 + 2 + 5).unwrap();
        r.expect(BREAK, "break").unwrap();
        let mut layers = Vec::new();
        for &area in &areas {
            assert_eq!(r.u32().unwrap(), area);
            let lines = r.u32().unwrap();
            let mut px = vec![0u8; w * h];
            for _ in 0..lines {
                let b = r.take(6).unwrap();
                let v = u64::from_be_bytes([0, 0, 0, b[0], b[1], b[2], b[3], b[4]]);
                let (y0, y1, x) = (
                    (v >> 27) as usize,
                    ((v >> 14) & 0x1FFF) as usize,
                    (v & 0x3FFF) as usize,
                );
                for y in y0..=y1 {
                    px[y * w + x] = b[5];
                }
            }
            r.expect(BREAK, "break").unwrap();
            layers.push(px);
        }
        assert_eq!(r.u32().unwrap(), 9);
        r.expect(MAGIC, "footer").unwrap();
        assert_eq!(r.remaining(), 4);
        (settings, areas, layers)
    }

    #[test]
    fn halot_file_holds_every_pixel_and_its_settings() {
        // A small screen, named by its model code; 1 mm pixels.
        let printer =
            PrinterProfile::custom("CL-60", [81, 128], [1000.0, 1000.0], 160.0, [false; 2]);
        let (w, h) = (81, 128);
        // Two pieces of 10 and 30 pixels in a grey ramp, and an empty layer.
        let mut a = vec![0u8; w * h];
        for y in 0..10 {
            a[y * w + 3] = 255;
        }
        for x in 20..23 {
            for y in 40..50 {
                a[y * w + x] = (100 + y) as u8;
            }
        }
        let goo = test_goo(&printer, vec![a.clone(), vec![0; w * h]]);
        let data = cxdlp(&goo, &|_| ()).unwrap();
        let (settings, areas, layers) = read(&data, w, h);
        assert_eq!(layers, vec![a, vec![0; w * h]]);
        let p = &goo.params;
        assert_eq!(settings[0], (p.exposure_s * 10.0).round() as u16);
        assert_eq!(settings[3], p.bottom_layers as u16);
        // 1 mm pixels: the bigger piece, 30 mm².
        assert_eq!(areas, vec![30_000, 0]);

        // A printer that is no Halot is refused, by name and screen.
        let other = PrinterProfile::custom("Saturn", [20, 10], [20.0, 10.0], 100.0, [false; 2]);
        let goo = test_goo(&other, vec![vec![0; 200]]);
        let err = cxdlp(&goo, &|_| ()).unwrap_err().to_string();
        assert!(err.contains("not a Creality Halot"), "{err}");
    }

    #[test]
    fn model_codes_follow_name_then_screen() {
        assert_eq!(
            model_code("Creality Halot Mage Pro", [7680, 4320]),
            Some("CL-103")
        );
        assert_eq!(
            model_code("Creality Halot Mage", [7680, 4320]),
            Some("CL-103L")
        );
        assert_eq!(model_code("Halot Ray", [3600, 5760]), Some("CL925"));
        assert_eq!(model_code("Halot Lite", [3840, 2400]), Some("CL-89L"));
        assert_eq!(model_code("Some printer", [3840, 2400]), Some("CL-89"));
        assert_eq!(model_code("Creality Halot One", [81, 128]), None);
        // The Halot One's real screen.
        assert_eq!(
            model_code("Creality Halot One", [1620, 2560]),
            Some("CL-60")
        );
        // CRC-32 of "123456789" from 0, not inverted.
        assert_eq!(crc(b"123456789"), 0x2DFD_2D88);
    }
}
