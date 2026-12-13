//! Anycubic Photon print files, made from a sliced GOO file's layers.
//!
//! Three containers, chosen by file ending (see [`ENDINGS`]):
//!
//! * **Photon Workshop version 1** (`.pws .pw0 .pwx .pwmo .pwms .pwmx`):
//!   `ANYCUBIC` file mark, then `HEADER`, `PREVIEW` (224×168) and
//!   `LAYERDEF` sections, then the layer images. Little-endian.
//! * **Photon Workshop 515–518** (`.pmsq .dlp`, `.pwma .pwmb .pm3 …`,
//!   `.pm5 .pm3n .px6s .pm4n`, `.pm5s .m5sp`): the same plus a grey-level
//!   table; from 516 on `EXTRA` (two-stage moves) and `MACHINE`, from 517
//!   on a software block and `MODEL` (bounding box), from 518 on `SUBIMGS`
//!   and `PREVIEW2` (320×190). The file mark lists every section's address.
//! * **Photon S** (`.photons`): a big-endian header, a raw preview and
//!   1-bit layer images.
//!
//! Layer images:
//!
//! * `pw0` (every Photon Workshop file but `.pws`): 4-bit grey
//!   (`value >> 4`) runs over the whole screen. Colour 0 or 15: two bytes
//!   `c << 12 | n` (big-endian, n ≤ 4095); other colours one byte
//!   `c << 4 | n` (n ≤ 15). Two check bytes follow (see [`pw0_check`]).
//! * `.pws`: one 1-bit pass per anti-aliasing level, concatenated; one byte
//!   per run, bit 7 = lit, low 7 bits = length (≤ 125).
//! * `.photons`: 1-bit runs, one byte each, `lit << 7 | (n − 1)` (n ≤ 125)
//!   stored bit-reversed.
//!
//! The layer image keeps the GOO file's orientation: rows are
//! `resolution_x` long and the first pixel is the GOO image's first pixel.
//! The printer profile that sliced the GOO file decides how that maps onto
//! the screen.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::bytes::BeWriter;
use crate::goo::rle::Run;
use crate::goo::v3::{BIG_PREVIEW_LEN, BIG_PREVIEW_SIDE, GooV3File, rgb565_to_rgb};
use crate::images::{keyed_runs, layer_runs};
use crate::{FormatError, Result};

/// Every file ending [`photon`] can write (lower case, without the dot).
pub const ENDINGS: &[&str] = &[
    "pws", "pw0", "pwx", "pwmo", "pwms", "pwmx", "pmsq", "dlp", "pwma", "pwmb", "pm3", "pm3m",
    "pm3r", "dl2p", "pmx2", "pm5", "pm3n", "px6s", "pm4n", "pm5s", "m5sp", "photons",
];

/// An Anycubic print file for the ending `ext` (`"pwmx"`, `".pwma"`, …;
/// any case). Layers are encoded on all cores; `progress` hears 0..=1.
pub fn photon(goo: &GooV3File, ext: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let v = variant(ext).ok_or_else(|| FormatError::BadValue {
        offset: 0,
        what: "file ending",
        detail: format!(
            "'{ext}' is not an Anycubic Photon ending; use one of {}",
            ENDINGS.join(", ")
        ),
    })?;
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let aa = crate::images::anti_aliasing_levels(goo)?;
    let width = usize::from(goo.params.resolution_x);
    let encoder = match v.kind {
        Kind::Pws { pw0: true } | Kind::Pwm(_) => Encoder::Pw0,
        Kind::Pws { pw0: false } => Encoder::Pws(aa),
        Kind::PhotonS => Encoder::PhotonS,
    };
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let layers = (0..n)
        .into_par_iter()
        .map(|i| {
            let enc = encoder.encode(&layer_runs(goo, i)?, width);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(enc)
        })
        .collect::<Result<Vec<_>>>()?;
    match v.kind {
        Kind::Pws { .. } => pws_file(goo, &layers, aa),
        Kind::Pwm(version) => pwm_file(goo, &layers, aa, version, machine_name(goo, v)),
        Kind::PhotonS => photons_file(goo, &layers),
    }
}

// ---------------------------------------------------------------------------
// Variants

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Photon Workshop version 1; `pw0` false = the `.pws` 1-bit passes.
    Pws {
        pw0: bool,
    },
    /// Photon Workshop 515, 516, 517 or 518.
    Pwm(u32),
    PhotonS,
}

struct Variant {
    ending: &'static str,
    kind: Kind,
    /// Machine names for the `MACHINE` section; the first is the default,
    /// another is used when the GOO printer name names its model.
    machines: &'static [&'static str],
}

const fn v(ending: &'static str, kind: Kind, machines: &'static [&'static str]) -> Variant {
    Variant {
        ending,
        kind,
        machines,
    }
}

const V1: Kind = Kind::Pws { pw0: true };
const VARIANTS: &[Variant] = &[
    v("pws", Kind::Pws { pw0: false }, &["Photon S"]),
    v("pw0", V1, &["Photon Zero"]),
    v("pwx", V1, &["Photon X"]),
    v("pwmo", V1, &["Photon Mono"]),
    v("pwms", V1, &["Photon Mono SE"]),
    v("pwmx", V1, &["Photon Mono X"]),
    v("pmsq", Kind::Pwm(515), &["Photon Mono SQ"]),
    v("dlp", Kind::Pwm(515), &["Photon Ultra"]),
    v("pwma", Kind::Pwm(516), &["Photon Mono 4K"]),
    v(
        "pwmb",
        Kind::Pwm(516),
        &["Photon Mono X 6K", "Photon Mono M3 Plus"],
    ),
    v("pm3", Kind::Pwm(516), &["Photon Mono M3"]),
    v("pm3m", Kind::Pwm(516), &["Photon Mono M3 Max"]),
    v("pm3r", Kind::Pwm(516), &["Photon Mono M3 Premium"]),
    v("dl2p", Kind::Pwm(516), &["Photon D2"]),
    v("pmx2", Kind::Pwm(516), &["Photon Mono X2"]),
    v("pm5", Kind::Pwm(517), &["Photon Mono M5"]),
    v("pm3n", Kind::Pwm(517), &["Photon Mono 2"]),
    v("px6s", Kind::Pwm(517), &["Photon Mono X 6Ks"]),
    v("pm4n", Kind::Pwm(517), &["Photon Mono 4"]),
    v("pm5s", Kind::Pwm(518), &["Photon Mono M5S"]),
    v("m5sp", Kind::Pwm(518), &["Photon Mono M5Pro"]),
    v("photons", Kind::PhotonS, &["Photon S"]),
];

fn variant(ext: &str) -> Option<&'static Variant> {
    let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    VARIANTS.iter().find(|v| v.ending == ext)
}

/// Letters and digits only, lower case: "Photon M3 Plus" → "photonm3plus".
fn squash(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The machine name for `v`: an alternative whose model part ("M3 Plus")
/// is in the GOO file's printer name, else the default.
fn machine_name(goo: &GooV3File, v: &Variant) -> &'static str {
    let printer = squash(&goo.header.printer_name.text());
    v.machines
        .iter()
        .skip(1)
        .find(|m| {
            let model = m
                .trim_start_matches("Photon")
                .trim_start()
                .trim_start_matches("Mono");
            printer.contains(&squash(model))
        })
        .unwrap_or(&v.machines[0])
}

// ---------------------------------------------------------------------------
// Layer images

#[derive(Clone, Copy)]
enum Encoder {
    Pw0,
    /// `.pws` with this many anti-aliasing passes.
    Pws(u32),
    PhotonS,
}

/// One encoded layer.
struct Encoded {
    data: Vec<u8>,
    /// Pixels the printer lights.
    lit: u32,
    /// Lit pixels' columns and rows: `[min_x, min_y, max_x, max_y]`.
    bounds: Option<[u32; 4]>,
}

impl Encoder {
    fn encode(self, runs: &[Run], width: usize) -> Encoded {
        let (data, lit): (Vec<u8>, fn(u8) -> bool) = match self {
            Self::Pw0 => (encode_pw0(runs), |p| p >> 4 != 0),
            Self::Pws(aa) => (encode_pws(runs, aa), |p| p != 0),
            Self::PhotonS => (encode_photons(runs), |p| p >= PHOTONS_LIT),
        };
        let (lit, bounds) = lit_stats(runs, width, lit);
        Encoded { data, lit, bounds }
    }
}

/// How many pixels of a row-by-row layer are `lit`, and their bounds.
fn lit_stats(runs: &[Run], width: usize, lit: fn(u8) -> bool) -> (u32, Option<[u32; 4]>) {
    let w = width.max(1);
    let mut count = 0u64;
    let mut bounds: Option<[usize; 4]> = None;
    let mut at = 0usize;
    for r in runs {
        let n = r.length as usize;
        if n > 0 && lit(r.value) {
            count += n as u64;
            let (first, last) = (at, at + n - 1);
            let (y0, y1) = (first / w, last / w);
            // A run over more than one row covers every column.
            let (x0, x1) = if y0 == y1 {
                (first % w, last % w)
            } else {
                (0, w - 1)
            };
            bounds = Some(match bounds {
                None => [x0, y0, x1, y1],
                Some([a, b, c, d]) => [a.min(x0), b.min(y0), c.max(x1), d.max(y1)],
            });
        }
        at += n;
    }
    let word = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    (
        u32::try_from(count).unwrap_or(u32::MAX),
        bounds.map(|b| b.map(word)),
    )
}

/// The `pw0` layer image: 4-bit runs, then two check bytes.
fn encode_pw0(runs: &[Run]) -> Vec<u8> {
    let mut out = pw0_runs(runs);
    let check = pw0_check(&out);
    out.extend_from_slice(&check);
    out
}

/// The `pw0` runs alone, as the zip-based files store each layer.
pub(crate) fn pw0_runs(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    for (c, mut n) in keyed_runs(runs, |p| p >> 4) {
        if c == 0 || c == 15 {
            while n > 0 {
                let k = n.min(0xFFF);
                let word = (u16::from(c) << 12) | k as u16;
                out.extend_from_slice(&word.to_be_bytes());
                n -= k;
            }
        } else {
            while n > 0 {
                let k = n.min(15);
                out.push((c << 4) | k as u8);
                n -= k;
            }
        }
    }
    out
}

/// The CRC-16/ARC table (reflected polynomial 0xA001).
const CRC16_TABLE: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xA001
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// The two bytes after every `pw0` layer image.
///
/// With the CRC-16/ARC table `T`: a CRC-16 from 0 over the
/// run bytes where each byte enters through the *low byte of its own table
/// entry*, `crc = T[lo(T[b]) ^ (crc >> 8)] ^ (crc << 8)`; then the bytes
/// `hi(T[crc >> 8]) + lo(T[crc & 0xFF])` (mod 256) and `lo(T[crc >> 8])`.
/// Unusual, but kept exactly; printers stop reading a layer after its
/// last pixel, so the bytes are only a check.
pub(crate) fn pw0_check(data: &[u8]) -> [u8; 2] {
    let t = &CRC16_TABLE;
    let mut crc = 0u16;
    for &b in data {
        let idx = (t[usize::from(b)] as u8) ^ (crc >> 8) as u8;
        crc = t[usize::from(idx)] ^ (crc << 8);
    }
    let hi = t[usize::from(crc >> 8)];
    let lo = t[usize::from(crc & 0xFF)];
    [((hi >> 8) as u8).wrapping_add(lo as u8), hi as u8]
}

/// Threshold of anti-aliasing pass `a` of `aa`: a pixel above it is lit.
fn pws_threshold(a: u32, aa: u32) -> u8 {
    // Double precision, truncated.
    (f64::from(a + 1) * (-255.0 / f64::from(aa)) + 255.0) as u8
}

/// The `.pws` layer image: `aa` 1-bit passes, highest threshold first.
fn encode_pws(runs: &[Run], aa: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for a in 0..aa {
        let t = pws_threshold(a, aa);
        for (lit, mut n) in keyed_runs(runs, |p| u8::from(p > t)) {
            while n > 0 {
                let k = n.min(125);
                out.push((lit << 7) | k as u8);
                n -= k;
            }
        }
    }
    out
}

/// Grey level from which a `.photons` pixel is lit (the format has no grey).
const PHOTONS_LIT: u8 = 128;

/// The `.photons` layer image: bit-reversed 1-bit run bytes.
fn encode_photons(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    for (lit, mut n) in keyed_runs(runs, |p| u8::from(p >= PHOTONS_LIT)) {
        while n > 0 {
            let k = n.min(125);
            out.push(((lit << 7) | (k as u8 - 1)).reverse_bits());
            n -= k;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Containers

fn too_big(what: &'static str) -> FormatError {
    FormatError::BadValue {
        offset: 0,
        what,
        detail: "the file would pass 4 GiB, more than the format can address".into(),
    }
}

fn addr(v: usize) -> Result<u32> {
    u32::try_from(v).map_err(|_| too_big("address"))
}

/// Little-endian writer.
#[derive(Default)]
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
    fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
    fn zeros(&mut self, n: usize) {
        self.0.resize(self.0.len() + n, 0);
    }
    /// `s` cut to `n` bytes and zero-filled to `n`.
    fn text(&mut self, s: &str, n: usize) {
        let b = &s.as_bytes()[..s.len().min(n)];
        self.bytes(b);
        self.zeros(n - b.len());
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

const PREVIEW_W: usize = 224;
const PREVIEW_H: usize = 168;
const PREVIEW2_W: usize = 320;
const PREVIEW2_H: usize = 190;
/// Section name (12) + length + width + resolution + height.
const PREVIEW_HEAD: usize = 28;
/// `LAYERDEF` name (12) + length + count.
const LAYERDEF_HEAD: usize = 20;
const LAYERDEF_LEN: usize = 32;
const COLOR_TABLE_LEN: usize = 28;
const EXTRA_LEN: usize = 72;
const SOFTWARE_LEN: usize = 164;
const MODEL_LEN: usize = 48;
const SUBIMG_HEAD: usize = 24;
const SUBIMG_LEN: usize = 44;

/// The GOO big preview fitted into `w`×`h` (centred, black bars), as
/// RGB565 little-endian words.
fn preview(goo: &GooV3File, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 2];
    if goo.big_preview.len() != BIG_PREVIEW_LEN {
        return out;
    }
    let rgb = rgb565_to_rgb(&goo.big_preview);
    let src = BIG_PREVIEW_SIDE;
    let side = w.min(h);
    let (ox, oy) = ((w - side) / 2, (h - side) / 2);
    // Source pixels [a, b) that output pixel `i` covers.
    let span = |i: usize| {
        let a = i * src / side;
        (a, ((i + 1) * src / side).max(a + 1))
    };
    for y in 0..side {
        let (sy0, sy1) = span(y);
        for x in 0..side {
            let (sx0, sx1) = span(x);
            let mut sum = [0u32; 3];
            for sy in sy0..sy1 {
                for p in rgb[(sy * src + sx0) * 3..(sy * src + sx1) * 3]
                    .as_chunks::<3>()
                    .0
                {
                    for (s, &c) in sum.iter_mut().zip(p) {
                        *s += u32::from(c);
                    }
                }
            }
            let count = ((sy1 - sy0) * (sx1 - sx0)) as u32;
            let [r, g, b] = sum.map(|s| (s + count / 2) / count);
            let word = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3);
            let at = ((oy + y) * w + ox + x) * 2;
            out[at..at + 2].copy_from_slice(&(word as u16).to_le_bytes());
        }
    }
    out
}

/// Per-layer values the layer definitions hold.
struct LayerRow {
    lift_mm: f32,
    lift_speed_mm_s: f32,
    exposure_s: f32,
    thickness_mm: f32,
}

fn layer_rows(goo: &GooV3File) -> Vec<LayerRow> {
    let mut below = 0.0f32;
    goo.layers
        .iter()
        .map(|l| {
            let d = &l.def;
            let step = d.z_mm - below;
            below = d.z_mm;
            let t = if step.is_finite() && step > 0.0 {
                step
            } else {
                goo.params.layer_thickness_mm
            };
            LayerRow {
                lift_mm: d.lift_mm,
                lift_speed_mm_s: d.lift_speed_mm_min / 60.0,
                exposure_s: d.exposure_s,
                // Z is stored as f32: back to the 0.1 µm it was set with.
                thickness_mm: (t * 10_000.0).round() / 10_000.0,
            }
        })
        .collect()
}

/// Pixel pitch along X in micrometres.
fn pixel_um(goo: &GooV3File) -> f32 {
    let p = &goo.params;
    p.platform_x_mm * 1000.0 / f32::from(p.resolution_x.max(1))
}

/// The 17 header fields both Photon Workshop containers start with.
fn common_header(w: &mut Le, goo: &GooV3File, aa: u32, off_time_s: f32, currency: u32) {
    let p = &goo.params;
    let ml = p.volume_mm3 / 1000.0;
    w.f32(pixel_um(goo));
    w.f32(p.layer_thickness_mm);
    w.f32(p.exposure_s);
    w.f32(off_time_s);
    w.f32(p.bottom_exposure_s);
    w.f32(p.bottom_layers as f32);
    let normal = p.one_stage();
    w.f32(normal.lift_mm);
    w.f32(normal.lift_speed_mm_min / 60.0);
    w.f32(p.shared_retract_speed_mm_min() / 60.0);
    w.f32(ml);
    w.u32(aa);
    w.u32(u32::from(p.resolution_x));
    w.u32(u32::from(p.resolution_y));
    // Weight in grams: the GOO file has no density, so 1 g/ml.
    w.f32(ml);
    w.f32(p.price);
    w.u32(currency);
    w.u32(0); // per-layer settings override: off
}

fn layer_def_head(w: &mut Le, n: usize) -> Result<()> {
    w.text("LAYERDEF", 12);
    w.u32(addr(n * LAYERDEF_LEN + 4)?);
    w.u32(addr(n)?);
    Ok(())
}

/// One 32-byte layer definition; `lit` goes in the seventh field (515 on).
fn layer_def(w: &mut Le, at: usize, l: &Encoded, row: &LayerRow, lit: Option<u32>) -> Result<()> {
    w.u32(addr(at)?);
    w.u32(addr(l.data.len())?);
    w.f32(row.lift_mm);
    w.f32(row.lift_speed_mm_s);
    w.f32(row.exposure_s);
    w.f32(row.thickness_mm);
    w.u32(lit.unwrap_or(0));
    w.u32(0);
    Ok(())
}

/// Layer definitions for `layers` stored one after another from `image_addr`.
fn layer_defs(
    w: &mut Le,
    goo: &GooV3File,
    layers: &[Encoded],
    image_addr: usize,
    with_lit: bool,
) -> Result<()> {
    layer_def_head(w, layers.len())?;
    let mut at = image_addr;
    for (l, row) in layers.iter().zip(layer_rows(goo)) {
        layer_def(w, at, l, &row, with_lit.then_some(l.lit))?;
        at += l.data.len();
    }
    Ok(())
}

fn preview_section(w: &mut Le, goo: &GooV3File, length: usize, resolution: u32) {
    w.text("PREVIEW", 12);
    w.u32(length as u32);
    w.u32(PREVIEW_W as u32);
    w.u32(resolution);
    w.u32(PREVIEW_H as u32);
    w.bytes(&preview(goo, PREVIEW_W, PREVIEW_H));
}

fn with_images(head_len: usize, layers: &[Encoded]) -> Le {
    Le(Vec::with_capacity(
        head_len + layers.iter().map(|l| l.data.len()).sum::<usize>(),
    ))
}

fn finish(mut w: Le, layers: &[Encoded]) -> Result<Vec<u8>> {
    for l in layers {
        w.bytes(&l.data);
    }
    addr(w.len())?;
    Ok(w.0)
}

/// Photon Workshop version 1 (`.pws`, `.pw0`, `.pwmx`, …):
///
/// | Offset | Content |
/// |---|---|
/// | 0 | `ANYCUBIC`, version 1, 4 areas, addresses: header, 0, preview, 0, layer definitions, 0, images |
/// | 48 | `HEADER`, length 80, 20 fields |
/// | 144 | `PREVIEW`, length, 224, 42, 168, image |
/// | 75 436 | `LAYERDEF`, length, count, 32 bytes per layer |
/// | … | layer images |
fn pws_file(goo: &GooV3File, layers: &[Encoded], aa: u32) -> Result<Vec<u8>> {
    let header_addr = 48;
    let preview_addr = header_addr + 96;
    let preview_len = PREVIEW_HEAD + PREVIEW_W * PREVIEW_H * 2;
    let layer_def_addr = preview_addr + preview_len;
    let image_addr = layer_def_addr + LAYERDEF_HEAD + layers.len() * LAYERDEF_LEN;
    let mut w = with_images(image_addr, layers);
    w.text("ANYCUBIC", 12);
    for v in [
        1,
        4,
        header_addr,
        0,
        preview_addr,
        0,
        layer_def_addr,
        0,
        image_addr,
    ] {
        w.u32(addr(v)?);
    }
    w.text("HEADER", 12);
    w.u32(80);
    common_header(&mut w, goo, aa, goo.params.wait_after_retract_s, 32);
    w.zeros(12);
    debug_assert_eq!(w.len(), preview_addr);
    preview_section(&mut w, goo, preview_len - 16, 42);
    debug_assert_eq!(w.len(), layer_def_addr);
    layer_defs(&mut w, goo, layers, image_addr, false)?;
    debug_assert_eq!(w.len(), image_addr);
    finish(w, layers)
}

/// Section sizes of a Photon Workshop 515–518 file.
struct PwmLayout {
    mark: usize,
    header: usize,
    /// The header's length field.
    header_field: u32,
    areas: u32,
    machine: usize,
}

impl PwmLayout {
    fn of(version: u32) -> Self {
        let (mark, header, header_field, areas, machine) = match version {
            515 => (48, 108, 80, 5, 0),
            516 => (52, 100, 84, 8, 156),
            517 => (56, 108, 92, 9, 156),
            _ => (64, 112, 92, 11, 224),
        };
        Self {
            mark,
            header,
            header_field,
            areas,
            machine,
        }
    }
}

/// Photon Workshop 515–518 (`.pwma`, `.pwmb`, `.pm5`, …). The sections
/// follow one another in this order and the file mark holds their
/// addresses:
///
/// file mark · `HEADER` · `PREVIEW` (224×168) · grey table · `LAYERDEF` ·
/// `EXTRA`, `MACHINE` (516+) · software, `MODEL` (517+) · `SUBIMGS`,
/// `PREVIEW2` (518) · layer images.
fn pwm_file(
    goo: &GooV3File,
    layers: &[Encoded],
    aa: u32,
    version: u32,
    machine: &str,
) -> Result<Vec<u8>> {
    let p = &goo.params;
    let n = layers.len();
    let s = PwmLayout::of(version);
    let preview_len = PREVIEW_HEAD + PREVIEW_W * PREVIEW_H * 2;
    let preview2_len = PREVIEW_HEAD + PREVIEW2_W * PREVIEW2_H * 2;

    let header_addr = s.mark;
    let preview_addr = header_addr + s.header;
    let color_addr = preview_addr + preview_len;
    let layer_def_addr = color_addr + COLOR_TABLE_LEN;
    let extra_addr = layer_def_addr + LAYERDEF_HEAD + n * LAYERDEF_LEN;
    let (machine_addr, software_addr) = if version > 515 {
        (extra_addr + EXTRA_LEN, extra_addr + EXTRA_LEN + s.machine)
    } else {
        (extra_addr, extra_addr)
    };
    let model_addr = software_addr + SOFTWARE_LEN;
    let subimg_addr = model_addr + MODEL_LEN;
    let preview2_addr = subimg_addr + SUBIMG_HEAD + n * SUBIMG_LEN;
    let image_addr = match version {
        515 | 516 => software_addr,
        517 => subimg_addr,
        _ => preview2_addr + preview2_len,
    };
    let mut w = with_images(image_addr, layers);

    // File mark. In 515 the fields after the layer definitions both hold
    // the image address.
    w.text("ANYCUBIC", 12);
    w.u32(version);
    w.u32(s.areas);
    w.u32(addr(header_addr)?);
    // 515 has no software block; this constant goes there.
    w.u32(if version > 515 {
        addr(software_addr)?
    } else {
        1_718_973_279
    });
    for v in [
        preview_addr,
        color_addr,
        layer_def_addr,
        extra_addr,
        machine_addr,
    ] {
        w.u32(addr(v)?);
    }
    if version > 515 {
        w.u32(addr(image_addr)?);
    }
    if version > 516 {
        w.u32(addr(model_addr)?);
    }
    if version > 517 {
        w.u32(addr(subimg_addr)?);
        w.u32(addr(preview2_addr)?);
    }
    debug_assert_eq!(w.len(), header_addr);

    w.text("HEADER", 12);
    w.u32(s.header_field);
    common_header(&mut w, goo, aa, p.light_off_delay_s, 36);
    w.u32(p.print_time_s);
    if version > 515 {
        w.u32(u32::from(p.transition_layers));
    }
    w.u32(0); // transition type
    let two_stage = [
        p.lift2_mm,
        p.retract2_mm,
        p.bottom_lift2_mm,
        p.bottom_retract2_mm,
    ]
    .iter()
    .any(|v| *v != 0.0);
    // "Advanced mode": fixed constants up to 516, then
    // two-stage motion on or off.
    w.u32(match version {
        515 => 0,
        516 => 1,
        _ => u32::from(two_stage),
    });
    if version > 516 {
        w.u16(0); // grey
        w.u16(0); // blur
        w.u32(22); // resin code
        if version > 517 {
            w.u32(2);
        }
    }
    w.zeros(preview_addr - w.len());

    preview_section(&mut w, goo, preview_len, 120);
    debug_assert_eq!(w.len(), color_addr);
    w.u32(0); // full greyscale: off
    w.u32(16);
    w.bytes(&std::array::from_fn::<u8, 16, _>(|c| c as u8 * 16 + 15));
    w.u32(0);

    debug_assert_eq!(w.len(), layer_def_addr);
    layer_defs(&mut w, goo, layers, image_addr, true)?;

    if version > 515 {
        debug_assert_eq!(w.len(), extra_addr);
        w.text("EXTRA", 12);
        w.u32(24);
        // Each group: a count, then each stage's distance and its speeds
        // up and down (mm/s); a stage goes back down as far as it went up.
        for stages in [p.bottom_paired(), p.paired()] {
            w.u32(2);
            for st in stages {
                w.f32(st.mm);
                w.f32(st.up_mm_min / 60.0);
                w.f32(st.down_mm_min / 60.0);
            }
        }

        debug_assert_eq!(w.len(), machine_addr);
        w.text("MACHINE", 12);
        w.u32(156);
        w.text(machine, 96);
        w.text("pw0Img", 16);
        w.u32(16); // most anti-aliasing levels
        w.u32(15); // property fields
        w.f32(p.platform_x_mm);
        w.f32(p.platform_y_mm);
        w.f32(p.platform_z_mm);
        w.u32(version);
        w.u32(6_506_241);
        if version > 517 {
            w.f32(pixel_um(goo));
            w.f32(p.platform_y_mm * 1000.0 / f32::from(p.resolution_y.max(1)));
            for v in [0, 0, 0, 0, 0, 0, 0, 0, 1, 0] {
                w.u32(v);
            }
            w.u16(p.resolution_x);
            w.u16(p.resolution_y);
        }
        w.zeros(machine_addr + s.machine - w.len());
    }

    if version > 516 {
        debug_assert_eq!(w.len(), software_addr);
        w.text(&goo.header.software_name.text(), 32);
        w.u32(SOFTWARE_LEN as u32);
        w.text(&goo.header.software_version.text(), 32);
        w.zeros(64 + 32); // operating system, OpenGL version

        debug_assert_eq!(w.len(), model_addr);
        w.text("MODEL", 12);
        for v in model_box(goo, layers) {
            w.f32(v);
        }
        w.zeros(12);
    }

    if version > 517 {
        debug_assert_eq!(w.len(), subimg_addr);
        w.text("SUBIMGS", 12);
        w.u32(addr(n * SUBIMG_LEN + SUBIMG_HEAD)?);
        w.u32(addr(n)?);
        w.u32(1);
        let mut at = image_addr;
        for l in layers {
            w.u32(addr(at)?);
            w.u32(addr(l.data.len())?);
            w.u32(l.lit);
            w.zeros(SUBIMG_LEN - 12);
            at += l.data.len();
        }
        debug_assert_eq!(w.len(), preview2_addr);
        w.text("PREVIEW2", 12);
        w.u32(preview2_len as u32);
        w.u32(PREVIEW2_W as u32);
        w.u32(4293);
        w.u32(PREVIEW2_H as u32);
        w.bytes(&preview(goo, PREVIEW2_W, PREVIEW2_H));
    }

    debug_assert_eq!(w.len(), image_addr);
    finish(w, layers)
}

/// The lit volume's box in mm, `[min_x, min_y, min_z, max_x, max_y, max_z]`:
/// X and Y about the screen centre (image top = +Y), Z from the plate.
fn model_box(goo: &GooV3File, layers: &[Encoded]) -> [f32; 6] {
    let p = &goo.params;
    let (rx, ry) = (f32::from(p.resolution_x), f32::from(p.resolution_y));
    let (sx, sy) = (p.platform_x_mm / rx.max(1.0), p.platform_y_mm / ry.max(1.0));
    let mut b: Option<[u32; 4]> = None;
    let (mut z0, mut z1) = (f32::MAX, 0.0f32);
    for (i, l) in layers.iter().enumerate() {
        let Some([x0, y0, x1, y1]) = l.bounds else {
            continue;
        };
        z0 = z0.min(if i == 0 {
            0.0
        } else {
            goo.layers[i - 1].def.z_mm
        });
        z1 = z1.max(goo.layers[i].def.z_mm);
        b = Some(match b {
            None => [x0, y0, x1, y1],
            Some([a, c, d, e]) => [a.min(x0), c.min(y0), d.max(x1), e.max(y1)],
        });
    }
    let Some([x0, y0, x1, y1]) = b else {
        return [0.0; 6];
    };
    [
        (x0 as f32 - rx / 2.0) * sx,
        (ry / 2.0 - (y1 + 1) as f32) * sy,
        z0,
        ((x1 + 1) as f32 - rx / 2.0) * sx,
        (ry / 2.0 - y0 as f32) * sy,
        z1,
    ]
}

/// Photon S (`.photons`), big-endian:
///
/// | Size | Content |
/// |---|---|
/// | 6 | `00 00 00 02 00 31` |
/// | 92 | pixel size (mm), layer height, exposure, off time, bottom exposure (f64); bottom layers (u32); lift, lift speed, retract speed (mm/s), volume (ml) (f64); 224, 42, 168, 10 |
/// | 75 264 | 224×168 preview, RGB565 little-endian |
/// | 4 | layer count |
/// | 28 + … | per layer: lit pixels, 0, 0, width, height, (length + 4) × 8, width & height (little-endian); image |
fn photons_file(goo: &GooV3File, layers: &[Encoded]) -> Result<Vec<u8>> {
    let p = &goo.params;
    let f = |v: f32| f64::from(v).to_be_bytes();
    let mut w = BeWriter::with_capacity(
        6 + 92
            + PREVIEW_W * PREVIEW_H * 2
            + 4
            + layers.iter().map(|l| 28 + l.data.len()).sum::<usize>(),
    );
    w.bytes(&[0, 0, 0, 2, 0, 0x31]);
    w.bytes(&f(pixel_um(goo) / 1000.0));
    w.bytes(&f(p.layer_thickness_mm));
    w.bytes(&f(p.exposure_s));
    w.bytes(&f(p.wait_after_retract_s));
    w.bytes(&f(p.bottom_exposure_s));
    w.u32(p.bottom_layers);
    let normal = p.one_stage();
    w.bytes(&f(normal.lift_mm));
    w.bytes(&f(normal.lift_speed_mm_min / 60.0));
    w.bytes(&f(p.shared_retract_speed_mm_min() / 60.0));
    w.bytes(&f(p.volume_mm3 / 1000.0));
    w.u32(PREVIEW_W as u32);
    w.u32(42);
    w.u32(PREVIEW_H as u32);
    w.u32(10);
    w.bytes(&preview(goo, PREVIEW_W, PREVIEW_H));
    w.u32(addr(layers.len())?);
    let (rx, ry) = (u32::from(p.resolution_x), u32::from(p.resolution_y));
    for l in layers {
        w.u32(l.lit);
        w.u32(0);
        w.u32(0);
        w.u32(rx);
        w.u32(ry);
        let bits = addr(l.data.len() + 4)?
            .checked_mul(8)
            .ok_or_else(|| too_big("layer size"))?;
        w.u32(bits);
        w.bytes(&(rx & ry).to_le_bytes());
        w.bytes(&l.data);
    }
    addr(w.buf.len())?;
    Ok(w.buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goo::rle;
    use crate::goo::v3::{HeaderV3, LayerDefV3, LayerV3, ParamsV3, PrintTotals, SMALL_PREVIEW_LEN};
    use rs_core::PrinterProfile;

    const W: u32 = 160;
    const H: u32 = 40;
    const N: usize = (W * H) as usize;

    /// Layer `k`: a grey ramp, black, a white run longer than 4095 pixels,
    /// black, and one grey pixel at the end.
    fn pixels(k: usize) -> Vec<u8> {
        let mut px = vec![0u8; N];
        for (i, p) in px[..256].iter_mut().enumerate() {
            *p = (i + k) as u8;
        }
        px[1000..5500].fill(255);
        px[N - 1] = 200 + k as u8;
        px
    }

    /// A file of `layers` layers of [`pixels`] (thresholded at 128 when not
    /// `grey`), its header claiming anti-aliasing level `aa`.
    fn file_with(layers: u32, aa: u16, grey: bool) -> GooV3File {
        let printer = PrinterProfile::custom(
            "Anycubic Photon Mono M3 Plus",
            [W, H],
            [50.0, 50.0],
            100.0,
            [false, false],
        );
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let planned = rs_core::plan_layer_count(&resin, layers);
        let params = rs_core::layer_params(&printer, &resin, &planned);
        let mut header =
            HeaderV3::from_profiles("OffGrid Slicer", "0.1.0", "2026-12-05", &printer, &resin);
        header.anti_aliasing_level = aa;
        GooV3File {
            header,
            small_preview: vec![0; SMALL_PREVIEW_LEN],
            // Pure red, RGB565 big-endian.
            big_preview: [0xF8, 0x00].repeat(BIG_PREVIEW_LEN / 2),
            params: ParamsV3::from_profiles(
                &printer,
                &resin,
                PrintTotals {
                    layer_count: layers,
                    print_time_s: 321,
                    volume_mm3: 2500.0,
                },
            ),
            layers: params
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let mut px = pixels(k);
                    if !grey {
                        px.iter_mut()
                            .for_each(|v| *v = if *v >= 128 { 255 } else { 0 });
                    }
                    LayerV3 {
                        def: LayerDefV3::from_layer(p),
                        data: rle::encode(&px, rle::EncodeOptions::default()).data,
                    }
                })
                .collect(),
        }
    }

    fn file(layers: u32) -> GooV3File {
        file_with(layers, 8, true)
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }
    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }
    fn be_u32(b: &[u8], at: usize) -> u32 {
        u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
    }
    /// The zero-padded 12-byte section name at `at`.
    fn name_at(b: &[u8], at: usize) -> String {
        let s = &b[at..at + 12];
        let end = s.iter().position(|&c| c == 0).unwrap_or(12);
        String::from_utf8_lossy(&s[..end]).into_owned()
    }

    /// Decodes a `pw0` image into 4-bit values and checks its check bytes.
    fn decode_pw0(data: &[u8], n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n);
        let mut i = 0;
        while out.len() < n {
            let b = data[i];
            let c = b >> 4;
            let len = if c == 0 || c == 15 {
                i += 2;
                (usize::from(b & 0xF) << 8) | usize::from(data[i - 1])
            } else {
                i += 1;
                usize::from(b & 0xF)
            };
            assert!(len > 0, "empty run before byte {i}");
            out.extend(std::iter::repeat_n(c, len));
        }
        assert_eq!(out.len(), n, "runs overshoot the screen");
        assert_eq!(data.len(), i + 2, "two check bytes follow the runs");
        assert_eq!(data[i..], pw0_check(&data[..i]));
        out
    }

    /// Decodes `.pws` passes into how many passes light each pixel.
    fn decode_pws(data: &[u8], n: usize, aa: u32) -> Vec<u32> {
        let mut out = vec![0u32; n];
        let mut i = 0;
        for _ in 0..aa {
            let mut at = 0;
            while at < n {
                let b = data[i];
                i += 1;
                let len = usize::from(b & 0x7F);
                assert!((1..=125).contains(&len));
                if b & 0x80 != 0 {
                    out[at..at + len].iter_mut().for_each(|v| *v += 1);
                }
                at += len;
            }
            assert_eq!(at, n, "a pass ends with the screen");
        }
        assert_eq!(i, data.len());
        out
    }

    fn decode_photons(data: &[u8], n: usize) -> Vec<bool> {
        let mut out = Vec::with_capacity(n);
        for &b in data {
            let b = b.reverse_bits();
            out.extend(std::iter::repeat_n(
                b & 0x80 != 0,
                usize::from(b & 0x7F) + 1,
            ));
        }
        assert_eq!(out.len(), n);
        out
    }

    #[test]
    fn crc_table_and_check_have_the_expected_words() {
        // Expected words of the CRC-16/ARC table.
        assert_eq!(&CRC16_TABLE[..4], &[0x0000, 0xC0C1, 0xC181, 0x0140]);
        assert_eq!(CRC16_TABLE[0x90], 0x6C00);
        assert_eq!(CRC16_TABLE[0xC1], 0x90C1);
        assert_eq!(CRC16_TABLE[255], 0x4040);
        // Worked by hand from those words: byte 1 enters as lo(T[1]) = 0xC1,
        // so crc = T[0xC1] = 0x90C1; out = [hi(T[0x90]) + lo(T[0xC1]), lo(T[0x90])].
        assert_eq!(pw0_check(&[0x01]), [0x2D, 0x00]);
        assert_eq!(pw0_check(&[]), [0, 0]);
    }

    #[test]
    fn pw0_runs_round_trip_quantised_to_4_bits() {
        let px = pixels(3);
        let runs: Vec<Run> = px.iter().map(|&value| Run { value, length: 1 }).collect();
        let data = encode_pw0(&runs);
        let want: Vec<u8> = px.iter().map(|p| p >> 4).collect();
        assert_eq!(decode_pw0(&data, N), want);
        // The 4500-pixel white run takes two words: 4095 + 405.
        assert!(data.windows(4).any(|w| w == [0xFF, 0xFF, 0xF1, 0x95]));
    }

    #[test]
    fn every_ending_converts() {
        let goo = file(3);
        for ext in ENDINGS {
            let done = std::sync::Mutex::new(0.0f64);
            let bytes = photon(&goo, ext, &|f| {
                let mut d = done.lock().unwrap();
                *d = d.max(f);
            })
            .unwrap_or_else(|e| panic!("{ext}: {e}"));
            assert_eq!(*done.lock().unwrap(), 1.0, "{ext}");
            if *ext == "photons" {
                assert_eq!(&bytes[..6], &[0, 0, 0, 2, 0, 0x31]);
            } else {
                assert_eq!(name_at(&bytes, 0), "ANYCUBIC", "{ext}");
            }
        }
        assert!(photon(&goo, ".PWMX", &|_| {}).is_ok());
        assert!(photon(&goo, "ctb", &|_| {}).is_err());
        assert_eq!(VARIANTS.len(), ENDINGS.len());
        assert!(VARIANTS.iter().zip(ENDINGS).all(|(v, e)| v.ending == *e));
    }

    /// Walks a Photon Workshop file from its file mark and returns the
    /// layer images after checking the header, preview and layer table.
    fn check_workshop(bytes: &[u8], goo: &GooV3File, version: u32, aa: u32) -> Vec<Vec<u8>> {
        let n = goo.layers.len();
        assert_eq!(name_at(bytes, 0), "ANYCUBIC");
        assert_eq!(u32_at(bytes, 12), version);
        let mark = |k: usize| u32_at(bytes, 12 + 4 * k) as usize;
        let (header, preview, layer_def) = (mark(2), mark(4), mark(6));
        assert_eq!(name_at(bytes, header), "HEADER");
        assert_eq!(name_at(bytes, preview), "PREVIEW");
        assert_eq!(name_at(bytes, layer_def), "LAYERDEF");
        assert_eq!(u32_at(bytes, layer_def + 12) as usize, n * 32 + 4);
        assert_eq!(u32_at(bytes, layer_def + 16) as usize, n);
        let h = header + 16;
        assert_eq!(f32_at(bytes, h), 50.0, "pixel size µm");
        assert_eq!(f32_at(bytes, h + 4), goo.params.layer_thickness_mm);
        assert_eq!(f32_at(bytes, h + 20), goo.params.bottom_layers as f32);
        assert_eq!(f32_at(bytes, h + 36), 2.5, "volume ml");
        assert_eq!(u32_at(bytes, h + 40), aa);
        assert_eq!((u32_at(bytes, h + 44), u32_at(bytes, h + 48)), (W, H));
        // A red square with black bars at the sides.
        assert_eq!(
            (u32_at(bytes, preview + 16), u32_at(bytes, preview + 24)),
            (224, 168)
        );
        let word = |x: usize, y: usize| {
            let at = preview + 28 + (y * 224 + x) * 2;
            u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
        };
        assert_eq!((word(0, 0), word(112, 84), word(223, 167)), (0, 0xF800, 0));

        let mut next = if version <= 515 { mark(8) } else { mark(9) };
        let mut images = Vec::new();
        for i in 0..n {
            let d = layer_def + 20 + 32 * i;
            let (at, len) = (u32_at(bytes, d) as usize, u32_at(bytes, d + 4) as usize);
            assert_eq!(at, next, "layer {i} follows the one before");
            let def = &goo.layers[i].def;
            assert_eq!(f32_at(bytes, d + 8), def.lift_mm);
            assert_eq!(f32_at(bytes, d + 16), def.exposure_s);
            assert!((f32_at(bytes, d + 20) - goo.params.layer_thickness_mm).abs() < 1e-6);
            images.push(bytes[at..at + len].to_vec());
            next = at + len;
        }
        assert_eq!(next, bytes.len(), "the last image ends the file");
        images
    }

    #[test]
    fn pwmx_is_a_version_1_file_with_pw0_layers() {
        let goo = file(3);
        let bytes = photon(&goo, "pwmx", &|_| {}).unwrap();
        assert_eq!(u32_at(&bytes, 16), 4, "area count");
        assert_eq!(u32_at(&bytes, 20), 48, "header address");
        assert_eq!(u32_at(&bytes, 28), 144, "preview address");
        assert_eq!(u32_at(&bytes, 36), 75_436, "layer definitions address");
        let images = check_workshop(&bytes, &goo, 1, 8);
        for (k, img) in images.iter().enumerate() {
            let want: Vec<u8> = pixels(k).iter().map(|p| p >> 4).collect();
            assert_eq!(decode_pw0(img, N), want, "layer {k}");
        }
        // Version 1 layer definitions carry no lit-pixel count.
        assert_eq!(u32_at(&bytes, 75_436 + 20 + 24), 0);
    }

    #[test]
    fn pws_layers_are_anti_aliasing_passes() {
        assert_eq!([0, 1, 2, 3].map(|a| pws_threshold(a, 4)), [191, 127, 63, 0]);
        let goo = file_with(2, 4, true);
        let bytes = photon(&goo, "pws", &|_| {}).unwrap();
        for (k, img) in check_workshop(&bytes, &goo, 1, 4).iter().enumerate() {
            let px = pixels(k);
            let got = decode_pws(img, N, 4);
            for (i, (&p, &g)) in px.iter().zip(&got).enumerate() {
                let want = (0..4).filter(|&a| p > pws_threshold(a, 4)).count() as u32;
                assert_eq!(g, want, "layer {k} pixel {i} grey {p}");
            }
        }
        // Black-and-white layers: one pass, and the header says 1.
        let bw = file_with(2, 8, false);
        let bytes = photon(&bw, "pws", &|_| {}).unwrap();
        for (k, img) in check_workshop(&bytes, &bw, 1, 1).iter().enumerate() {
            let want: Vec<u32> = pixels(k).iter().map(|&p| u32::from(p >= 128)).collect();
            assert_eq!(decode_pws(img, N, 1), want);
        }
    }

    #[test]
    fn pwm_versions_place_every_section_at_its_address() {
        let goo = file(3);
        let n = goo.layers.len();
        for (ext, version, mark_len) in [
            ("pmsq", 515, 48),
            ("pwmb", 516, 52),
            ("pm5", 517, 56),
            ("pm5s", 518, 64),
        ] {
            let bytes = photon(&goo, ext, &|_| {}).unwrap();
            let mark = |k: usize| u32_at(&bytes, 12 + 4 * k) as usize;
            assert_eq!(mark(2), mark_len, "{ext}: header follows the file mark");
            for (k, img) in check_workshop(&bytes, &goo, version, 8).iter().enumerate() {
                let want: Vec<u8> = pixels(k).iter().map(|p| p >> 4).collect();
                assert_eq!(decode_pw0(img, N), want, "{ext} layer {k}");
                let lit = want.iter().filter(|&&c| c != 0).count() as u32;
                assert_eq!(u32_at(&bytes, mark(6) + 20 + 32 * k + 24), lit);
            }
            let table = mark(5);
            assert_eq!(
                table,
                mark(4) + 28 + 224 * 168 * 2,
                "grey table after preview"
            );
            assert_eq!(u32_at(&bytes, table + 4), 16);
            assert_eq!((bytes[table + 8], bytes[table + 23]), (15, 255));
            let header = mark(2) + 16;
            assert_eq!(u32_at(&bytes, header + 68), 321, "{ext} print time");
            if version == 515 {
                assert_eq!(mark(7), mark(6) + 20 + 32 * n);
                assert_eq!(mark(8), mark(7), "no extra section: images follow");
                continue;
            }
            assert_eq!(
                u32_at(&bytes, header + 72),
                u32::from(goo.params.transition_layers)
            );
            let (extra, machine) = (mark(7), mark(8));
            assert_eq!(name_at(&bytes, extra), "EXTRA");
            assert_eq!(f32_at(&bytes, extra + 20), goo.params.bottom_lift_mm);
            assert_eq!(name_at(&bytes, machine), "MACHINE");
            let name = &bytes[machine + 16..machine + 112];
            assert!(name.starts_with(b"Photon Mono"), "{ext}");
            if ext == "pwmb" {
                assert!(
                    name.starts_with(b"Photon Mono M3 Plus\0"),
                    "picked by printer name"
                );
            }
            assert_eq!(&bytes[machine + 112..machine + 118], b"pw0Img");
            assert_eq!(u32_at(&bytes, machine + 148), version);
            if version == 516 {
                assert_eq!(mark(3), mark(9), "516: software address = image address");
                continue;
            }
            let (software, model) = (mark(3), mark(10));
            assert!(bytes[software..].starts_with(b"OffGrid Slicer\0"));
            assert_eq!(u32_at(&bytes, software + 32), 164);
            assert_eq!(model, software + 164);
            assert_eq!(name_at(&bytes, model), "MODEL");
            // The lit box spans every column and the plate up to the top layer.
            let b: Vec<f32> = (0..6).map(|k| f32_at(&bytes, model + 12 + 4 * k)).collect();
            assert_eq!((b[0], b[3]), (-4.0, 4.0), "±80 px × 0.05 mm");
            assert_eq!((b[1], b[4]), (-1.0, 1.0), "±20 px × 0.05 mm");
            assert_eq!(b[2], 0.0);
            assert!((b[5] - goo.layers[n - 1].def.z_mm).abs() < 1e-6);
            if version == 517 {
                assert_eq!(mark(9), model + 48);
                continue;
            }
            let (subimg, preview2) = (mark(11), mark(12));
            assert_eq!(subimg, model + 48);
            assert_eq!(name_at(&bytes, subimg), "SUBIMGS");
            assert_eq!(u32_at(&bytes, subimg + 16) as usize, n);
            for k in 0..n {
                let (s, d) = (subimg + 24 + 44 * k, mark(6) + 20 + 32 * k);
                assert_eq!(bytes[s..s + 8], bytes[d..d + 8], "same address and length");
                assert_eq!(
                    u32_at(&bytes, s + 8),
                    u32_at(&bytes, d + 24),
                    "same lit count"
                );
            }
            assert_eq!(name_at(&bytes, preview2), "PREVIEW2");
            assert_eq!(
                (u32_at(&bytes, preview2 + 16), u32_at(&bytes, preview2 + 24)),
                (320, 190)
            );
            assert_eq!(mark(9), preview2 + 28 + 320 * 190 * 2);
            // Screen resolution closes the 518 machine block's fields.
            let res = machine + 156 + 48;
            assert_eq!(&bytes[res..res + 4], &[160, 0, 40, 0]);
        }
    }

    #[test]
    fn photons_has_bit_reversed_1_bit_runs() {
        let goo = file(2);
        let bytes = photon(&goo, "photons", &|_| {}).unwrap();
        assert_eq!(be_u32(&bytes, 6 + 40), goo.params.bottom_layers);
        assert_eq!((be_u32(&bytes, 6 + 76), be_u32(&bytes, 6 + 84)), (224, 168));
        let mut at = 6 + 92 + 224 * 168 * 2;
        assert_eq!(be_u32(&bytes, at) as usize, goo.layers.len());
        at += 4;
        for k in 0..goo.layers.len() {
            let want: Vec<bool> = pixels(k).iter().map(|&p| p >= 128).collect();
            let lit = want.iter().filter(|&&l| l).count() as u32;
            assert_eq!(be_u32(&bytes, at), lit);
            assert_eq!((be_u32(&bytes, at + 12), be_u32(&bytes, at + 16)), (W, H));
            let len = be_u32(&bytes, at + 20) as usize / 8 - 4;
            assert_eq!(decode_photons(&bytes[at + 28..at + 28 + len], N), want);
            at += 28 + len;
        }
        assert_eq!(at, bytes.len());
    }
}
