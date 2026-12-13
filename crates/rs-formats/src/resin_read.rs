//! Resin settings read back from a print file: GOO, the Chitu family
//! (`.ctb` v2–v4 without encryption, `.cbddlp`, `.photon`), Anycubic
//! Photon Workshop files, Creality Halot `.cxdlp` (version 3) and
//! `.cxdlpv4`, Makerbase, Open SLA, Longer Orange and Anet files, and the
//! zip kinds: Prusa SL1 / SL1S, `.uvj`, Uniformation `.jxs`, Voxeldance
//! `.vdt`, NanoDLP, CWS and Wanhao `.wh`. Voxeldance `.fdg`, Phrozen
//! `.phz` and `.prz`, Anycubic Photon S `.photons`, Vlare `.osf`,
//! FlashForge `.svgx` and SparkMaker `.fhd` and `.wow` are read too. Each
//! kind is known by its contents, not its name.
//!
//! What a file does not hold keeps the `base` profile's value. The field
//! layouts are the ones this crate writes (see [`crate::chitu`],
//! [`crate::anycubic`] and [`crate::images::sl1`]), which other slicers
//! write the same way.

use rs_core::{ResinProfile, StageSettings};

use crate::{FormatError, Result};

/// The kind of print file `data` is, as [`resin_settings`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Goo,
    Chitu,
    Anycubic,
    Sl1,
    Uvj,
    Jxs,
    Cxdlp,
    Makerbase,
    Osla,
    Longer,
    Anet,
    /// Voxeldance Tango `.vdt`.
    Vdt,
    NanoDlp,
    /// A zip of layer images and G-code: CWS or Wanhao `.wh`.
    Cws,
    /// Vlare `.osf`.
    Osf,
    /// FlashForge `.svgx`.
    Svgx,
    /// SparkMaker `.fhd` and `.wow`.
    SparkMaker,
}

/// The resin settings `data` (a whole print file) was sliced with, over
/// `base`, and the kind of file it was.
pub fn resin_settings(data: &[u8], base: &ResinProfile) -> Result<(ResinProfile, Kind)> {
    if data.starts_with(b"ANYCUBIC") {
        return Ok((anycubic(data)?.apply(base), Kind::Anycubic));
    }
    if data.get(4..13) == Some(b"CXSW3DV2\0".as_slice()) {
        return Ok((cxdlp(data)?.apply(base), Kind::Cxdlp));
    }
    if data.starts_with(b"\0\0\0\x07MKSDLP\0") {
        return Ok((makerbase(data)?.apply(base), Kind::Makerbase));
    }
    if data.starts_with(b"V2\0\x07MKSDLP\0") {
        return Ok((gr1_v2(data)?.apply(base), Kind::Makerbase));
    }
    if data.starts_with(b"V2.1\x07MKSDLP\0") {
        return Ok((mdlp_v21(data)?.apply(base), Kind::Makerbase));
    }
    if data.starts_with(b"OSLATiCo") {
        return Ok((osla(data)?.apply(base), Kind::Osla));
    }
    if data.starts_with(b"Longer3D") {
        return Ok((longer(data)?.apply(base), Kind::Longer));
    }
    // Anet: the version "3" as UTF-16BE text after its byte length.
    if data.starts_with(b"\0\0\0\x02\x003") {
        return Ok((anet(data)?.apply(base), Kind::Anet));
    }
    if data.starts_with(PHOTON_S_MAGIC) {
        return Ok((photon_s(data)?.apply(base), Kind::Anycubic));
    }
    if data.starts_with(b"DLP-II 1.1\n") {
        return Ok((svgx(data)?.apply(base), Kind::Svgx));
    }
    if data.starts_with(b"G21;\nG91;\nM17;\n") {
        return Ok((sparkmaker(data)?.apply(base), Kind::SparkMaker));
    }
    if data.get(4..7) == Some(&[0, 4, 2]) {
        return Ok((osf(data)?.apply(base), Kind::Osf));
    }
    if data.starts_with(b"PK") {
        let (found, kind) = zipped(data)?;
        return Ok((found.apply(base), kind));
    }
    match le_u32(data, 0) {
        Ok(crate::chitu::CHITU_V2_MAGIC | crate::chitu::CTB_MAGIC) => {
            return Ok((chitu(data)?.apply(base), Kind::Chitu));
        }
        Ok(crate::chitu::FDG_MAGIC) => {
            return Ok((chitu_family(data, &FDG)?.apply(base), Kind::Chitu));
        }
        Ok(crate::chitu::PHZ_MAGIC) => {
            return Ok((chitu_family(data, &PHZ)?.apply(base), Kind::Chitu));
        }
        Ok(CTB_ENCRYPTED_MAGIC) => {
            return Err(FormatError::BadValue {
                offset: 0,
                what: "CTB file",
                detail: "its settings are encrypted with Chitu's private key, which this app does \
                         not have"
                    .into(),
            });
        }
        _ => {}
    }
    if data.starts_with(&crate::goo::v5::VERSION) {
        let params = crate::goo::v5::read_params(data)?;
        return Ok((params.resin_settings(base), Kind::Goo));
    }
    let goo = crate::goo::GooV3File::parse(data)?;
    Ok((goo.params.resin_settings(base), Kind::Goo))
}

/// CTB files ChiTuBox encrypts (version 4 and on).
const CTB_ENCRYPTED_MAGIC: u32 = 0x12FD_0107;

/// Settings one file kind holds; `None` keeps the base profile's value.
#[derive(Debug, Default)]
struct Found {
    layer_height_mm: f64,
    bottom_layers: u32,
    transition_layers: Option<u32>,
    exposure_s: f64,
    bottom_exposure_s: f64,
    /// Light-off delay, bottom and normal.
    light_off_s: Option<[f64; 2]>,
    /// Lift distance, lift speed and retract speed (mm, mm/min), bottom
    /// and normal; the retract is as long as the lift unless `retract_mm`.
    lift: Option<[[f64; 3]; 2]>,
    /// Second lift stage likewise, when the file has one.
    lift2: Option<[[f64; 3]; 2]>,
    /// The two retract stages' distances, bottom and normal, when the file
    /// keeps them apart from the lifts'.
    retract_mm: Option<[[f64; 2]; 2]>,
    /// Light power, percent, bottom and normal.
    pwm_pct: Option<[f64; 2]>,
}

impl Found {
    fn apply(&self, base: &ResinProfile) -> ResinProfile {
        // f32 in the file: back to the few decimals they were set with.
        let f = |v: f64| (v * 10_000.0).round() / 10_000.0;
        let mut r = base.clone();
        r.bottom_layer_count = self.bottom_layers;
        if let Some(t) = self.transition_layers {
            r.transition_layer_count = t;
        }
        if self.light_off_s.is_some() {
            r.wait_mode_is_light_off_delay = true;
        }
        if let Some(l) = &self.lift {
            r.lift_retract_enabled = l.iter().any(|s| s[0] != 0.0);
        }
        r.two_stage_motion = self.lift2.is_some_and(|l| l.iter().any(|s| s[0] != 0.0))
            || self
                .retract_mm
                .is_some_and(|r| r.iter().any(|s| s[1] != 0.0));
        let height_um = (self.layer_height_mm * 1000.0 * 100.0).round() / 100.0;
        let stage = |s: &mut StageSettings, k: usize, exposure: f64| {
            s.layer_height_um = height_um;
            s.exposure_s = f(exposure);
            if let Some(off) = self.light_off_s {
                s.light_off_delay_s = f(off[k]);
            }
            if let Some(l) = &self.lift {
                let [mm, up, down] = l[k];
                s.lift_mm = f(mm);
                s.lift_speed_mm_min = f(up);
                s.retract_mm = f(self.retract_mm.map_or(mm, |r| r[k][0]));
                s.retract_speed_mm_min = f(down);
            }
            if r.two_stage_motion
                && let Some(l) = &self.lift2
            {
                let [mm, up, down] = l[k];
                s.lift2_mm = f(mm);
                s.lift2_speed_mm_min = f(up);
                s.retract2_mm = f(self.retract_mm.map_or(mm, |r| r[k][1]));
                s.retract2_speed_mm_min = f(down);
            } else if self.lift.is_some() {
                // The file moves in one stage: the base's second stage
                // would leave the moves up and down unequal.
                s.lift2_mm = 0.0;
                s.lift2_speed_mm_min = 0.0;
                s.retract2_mm = 0.0;
                s.retract2_speed_mm_min = 0.0;
            }
            if let Some(p) = self.pwm_pct {
                s.pwm_percent = (p[k] * 10.0).round() / 10.0;
            }
        };
        stage(&mut r.bottom, 0, self.bottom_exposure_s);
        stage(&mut r.normal, 1, self.exposure_s);
        r
    }
}

/// Both retract stages' distances, for a file that keeps the second one
/// and retracts the rest of the way in the first, bottom and normal.
fn retract_rest(lift: [[f64; 3]; 2], lift2: [[f64; 3]; 2], second: [f64; 2]) -> [[f64; 2]; 2] {
    [0, 1].map(|k| {
        let total = lift[k][0].max(0.0) + lift2[k][0].max(0.0);
        let second = second[k].clamp(0.0, total);
        [total - second, second]
    })
}

/// The `N` bytes of `data` at `at`, else how far short it falls.
fn take<const N: usize>(data: &[u8], at: usize) -> Result<[u8; N]> {
    data.get(at..at.saturating_add(N))
        .map(|b| b.try_into().expect("N bytes"))
        .ok_or(FormatError::Truncated {
            offset: at,
            needed: N,
            available: data.len().saturating_sub(at),
        })
}

fn le_u32(data: &[u8], at: usize) -> Result<u32> {
    take(data, at).map(u32::from_le_bytes)
}

fn le_f32(data: &[u8], at: usize) -> Result<f64> {
    le_u32(data, at).map(|v| f64::from(f32::from_bits(v)))
}

fn le_u16(data: &[u8], at: usize) -> Result<u16> {
    take(data, at).map(u16::from_le_bytes)
}

/// Light power stored 0–255 as a percent; 0 (an older file that leaves
/// it out) as full power.
fn pwm_pct(v: u16) -> f64 {
    if v == 0 {
        100.0
    } else {
        f64::from(v.min(255)) / 2.55
    }
}

/// Where a Chitu-family file keeps its settings (see [`crate::chitu`]):
/// header offsets, and in the print-parameter block the bottom and normal
/// light-off times and the five motion values (bottom lift, its speed,
/// lift, its speed, retract speed).
struct ChituLayout {
    layer_height: usize,
    exposure: usize,
    bottom_exposure: usize,
    bottom_layers: usize,
    pwm: usize,
    bottom_pwm: usize,
    /// Where the print parameters start; `None` when the header points to
    /// them (at 84).
    params: Option<usize>,
    light_off: usize,
    motion: usize,
}

/// ChiTu V2 and CTB; the header points to the print parameters.
const CHITU: ChituLayout = ChituLayout {
    layer_height: 32,
    exposure: 36,
    bottom_exposure: 40,
    bottom_layers: 48,
    pwm: 96,
    bottom_pwm: 98,
    params: None,
    light_off: 32,
    motion: 0,
};

/// Voxelab FDG.
const FDG: ChituLayout = ChituLayout {
    layer_height: 32,
    exposure: 36,
    bottom_exposure: 40,
    bottom_layers: 12,
    pwm: 64,
    bottom_pwm: 66,
    params: Some(76),
    light_off: 48,
    motion: 60,
};

/// Phrozen PHZ.
const PHZ: ChituLayout = ChituLayout {
    layer_height: 8,
    exposure: 12,
    bottom_exposure: 16,
    bottom_layers: 20,
    pwm: 60,
    bottom_pwm: 62,
    params: Some(72),
    light_off: 20,
    motion: 36,
};

/// The settings of a Chitu-family file laid out as `l`. They hold one
/// lift, retracted at one speed.
fn chitu_family(d: &[u8], l: &ChituLayout) -> Result<Found> {
    let params = match l.params {
        Some(at) => at,
        None => le_u32(d, 84)? as usize,
    };
    let p = |k: usize| le_f32(d, params + l.motion + 4 * k);
    let [bottom_lift, bottom_speed, lift, speed, retract] = [p(0)?, p(1)?, p(2)?, p(3)?, p(4)?];
    let off = |k: usize| le_f32(d, params + l.light_off + 4 * k);
    Ok(Found {
        layer_height_mm: le_f32(d, l.layer_height)?,
        exposure_s: le_f32(d, l.exposure)?,
        bottom_exposure_s: le_f32(d, l.bottom_exposure)?,
        bottom_layers: le_u32(d, l.bottom_layers)?,
        transition_layers: None,
        light_off_s: Some([off(0)?, off(1)?]),
        lift: Some([[bottom_lift, bottom_speed, retract], [lift, speed, retract]]),
        lift2: None,
        retract_mm: None,
        pwm_pct: Some([
            pwm_pct(le_u16(d, l.bottom_pwm)?),
            pwm_pct(le_u16(d, l.pwm)?),
        ]),
    })
}

/// The first bytes of an Anycubic Photon S (`.photons`) file.
const PHOTON_S_MAGIC: &[u8] = &[0, 0, 0, 2, 0, 0x31];

/// Anycubic Photon S: big-endian f64 settings after the 6-byte mark (see
/// [`crate::anycubic`]): pixel size, layer height, exposure, light-off,
/// bottom exposure, u32 bottom layers, lift, lift and retract speeds
/// (mm/s). One light-off time and one lift serve every layer.
fn photon_s(d: &[u8]) -> Result<Found> {
    let f = |at: usize| take(d, at).map(f64::from_be_bytes);
    let off = f(30)?;
    let lift = [f(50)?, f(58)? * 60.0, f(66)? * 60.0];
    Ok(Found {
        layer_height_mm: f(14)?,
        exposure_s: f(22)?,
        bottom_exposure_s: f(38)?,
        bottom_layers: be_u32(d, 46)?,
        transition_layers: None,
        light_off_s: Some([off, off]),
        lift: Some([lift, lift]),
        lift2: None,
        retract_mm: None,
        pwm_pct: None,
    })
}

/// ChiTu V2 and CTB: the header and the print-parameter block it points
/// to, and in CTB the transition layers in the slicer block.
fn chitu(d: &[u8]) -> Result<Found> {
    let mut found = chitu_family(d, &CHITU)?;
    if le_u32(d, 0)? == crate::chitu::CTB_MAGIC {
        let slicer = le_u32(d, 104)? as usize;
        let len = le_u32(d, 108)? as usize;
        if len >= 64 {
            found.transition_layers = Some(le_u32(d, slicer + 60)?);
        }
    }
    Ok(found)
}

/// Photon Workshop: the `HEADER` section the file mark points to, and in
/// version 516 on the `EXTRA` section's bottom and two-stage moves.
fn anycubic(d: &[u8]) -> Result<Found> {
    let version = le_u32(d, 12)?;
    let header = le_u32(d, 20)? as usize;
    if d.get(header..header + 6) != Some(b"HEADER".as_slice()) {
        return Err(FormatError::BadMarker {
            offset: header,
            what: "Anycubic HEADER section",
            found: d
                .get(header..(header + 6).min(d.len()))
                .unwrap_or(&[])
                .to_vec(),
        });
    }
    let h = |k: usize| le_f32(d, header + 16 + 4 * k);
    let per_min = |v: f64| v * 60.0;
    let lift = [h(6)?, per_min(h(7)?), per_min(h(8)?)];
    let mut found = Found {
        layer_height_mm: h(1)?,
        exposure_s: h(2)?,
        light_off_s: Some([h(3)?, h(3)?]),
        bottom_exposure_s: h(4)?,
        bottom_layers: h(5)?.round().max(0.0) as u32,
        lift: Some([lift, lift]),
        ..Found::default()
    };
    if version >= 516 {
        // After the 17 common fields: print time, then transition layers.
        found.transition_layers = Some(le_u32(d, header + 16 + 4 * 18)?);
        // File mark: header, software, preview, grey table, layer
        // definitions, then `EXTRA`.
        let extra = le_u32(d, 40)? as usize;
        if d.get(extra..extra + 5) == Some(b"EXTRA".as_slice()) {
            // Two groups (bottom, normal) of a count and six values.
            let group = |g: usize| -> Result<[[f64; 3]; 2]> {
                let v = |k: usize| le_f32(d, extra + 20 + g * 28 + 4 * k);
                Ok([
                    [v(0)?, per_min(v(1)?), per_min(v(2)?)],
                    [v(3)?, per_min(v(4)?), per_min(v(5)?)],
                ])
            };
            let [bottom, normal] = [group(0)?, group(1)?];
            found.lift = Some([bottom[0], normal[0]]);
            found.lift2 = Some([bottom[1], normal[1]]);
        }
    }
    Ok(found)
}

fn be_u24(d: &[u8], at: usize) -> Result<f64> {
    take::<3>(d, at).map(|[a, b, c]| f64::from(u32::from_be_bytes([0, a, b, c])))
}

/// Vlare `.osf` (see [`crate::osf`]): after the 7-byte head and four
/// previews, a big-endian settings block. Each lift is a slow first part
/// and a total, each retract a fast part and a slow last part, each with
/// its own speed: the slow parts are the first lift and the second
/// retract stage here.
fn osf(d: &[u8]) -> Result<Found> {
    let mut s = 7;
    for _ in 0..4 {
        s += 3 + be_u24(d, s)? as usize;
    }
    let u24 = |o: usize| be_u24(d, s + o);
    let byte = |o: usize| take::<1>(d, s + o).map(|[b]| b);
    let speed = |o: usize| be_u16(d, s + o).map(f64::from);
    // Bottom, then normal: slow lift, total lift, and the speeds of the
    // slow and fast lift and of the fast and slow retract.
    let stages = [[52, 55, 79, 81, 95, 93], [58, 61, 86, 88, 102, 100]].map(
        |[slow, total, up, up_fast, down, down_slow]| -> Result<[[f64; 3]; 2]> {
            let slow_mm = u24(slow)? / 1000.0;
            Ok([
                [slow_mm, speed(up)?, speed(down)?],
                [
                    (u24(total)? / 1000.0 - slow_mm).max(0.0),
                    speed(up_fast)?,
                    speed(down_slow)?,
                ],
            ])
        },
    );
    let [bottom, normal] = stages;
    let (bottom, normal) = (bottom?, normal?);
    let (lift, lift2) = ([bottom[0], normal[0]], [bottom[1], normal[1]]);
    let slow_retract = [u24(64)? / 1000.0, u24(70)? / 1000.0];
    Ok(Found {
        layer_height_mm: u24(22)? / 100_000.0,
        bottom_layers: u32::from(byte(25)?),
        exposure_s: u24(26)? / 100.0,
        bottom_exposure_s: u24(29)? / 100.0,
        transition_layers: Some(u32::from(byte(38)?)),
        light_off_s: None,
        lift: Some(lift),
        lift2: Some(lift2),
        retract_mm: Some(retract_rest(lift, lift2, slow_retract)),
        pwm_pct: Some([pwm_pct(u16::from(byte(7)?)), pwm_pct(u16::from(byte(8)?))]),
    })
}

/// FlashForge `.svgx` (see [`crate::svgx`]): the SVG text the header's
/// third offset points to opens with `printparams`, which holds the layer
/// height and a `projectiontime` with the bottom and transition layers
/// and both exposures (seconds).
fn svgx(d: &[u8]) -> Result<Found> {
    let at = le_u32(d, 24)? as usize;
    let text = d.get(at..).unwrap_or_default();
    // The settings come before the first layer.
    let end = text
        .windows(14)
        .position(|w| w == b"</printparams>")
        .ok_or_else(|| FormatError::BadValue {
            offset: at,
            what: "SVGX file",
            detail: "its SVG text has no printparams".into(),
        })?;
    let text = String::from_utf8_lossy(&text[..end]);
    let attr = |name: &str| -> Result<f64> {
        let key = format!(" {name}=\"");
        text.split_once(key.as_str())
            .and_then(|(_, rest)| rest.split('"').next()?.trim().parse().ok())
            .ok_or_else(|| FormatError::BadValue {
                offset: at,
                what: "SVGX file",
                detail: format!("its printparams have no number for {name}"),
            })
    };
    Ok(Found {
        layer_height_mm: attr("layerheight")?,
        bottom_layers: attr("attachlayer")?.max(0.0) as u32,
        transition_layers: Some(attr("buildinlayer")?.max(0.0) as u32),
        bottom_exposure_s: attr("attachtime")?,
        exposure_s: attr("basetime")?,
        ..Found::default()
    })
}

/// One SparkMaker layer: lift (mm), its speed, the way down (mm), its
/// speed (mm/min), and the exposure (s).
struct SparkLayer {
    lift: [f64; 4],
    exposure_s: f64,
}

/// SparkMaker `.fhd` and `.wow` (see [`crate::sparkmaker`]): G-code with
/// both exposures in its head and each layer's lift and exposure around
/// its picture. The pictures are stepped over by size: the FHD's
/// `;dataSize:`, or a `.wow`'s bit a pixel. Bottom layers are those lit
/// for the bottom exposure. The last transition layer is lit for the
/// normal exposure (see `rs_core::exposure_for_layer`), so transition
/// layers are those between the bottom and normal exposures and one more;
/// a single one would be lit as a normal layer and is not told apart. The
/// layer height is how much less a normal layer comes back down than it
/// went up.
fn sparkmaker(d: &[u8]) -> Result<Found> {
    let bad = |at: usize, detail: String| FormatError::BadValue {
        offset: at,
        what: "SparkMaker file",
        detail,
    };
    let field = |line: &str, key: &str| -> Option<f64> {
        line.strip_prefix(key)?
            .trim()
            .trim_end_matches(';')
            .parse()
            .ok()
    };
    let (mut head, mut layers): (Vec<(String, f64)>, Vec<SparkLayer>) = (Vec::new(), Vec::new());
    let mut at = 0usize;
    let mut lift: Option<[f64; 2]> = None;
    let mut size: Option<usize> = None;
    while at < d.len() {
        let end = d[at..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(d.len(), |k| at + k);
        let line = String::from_utf8_lossy(&d[at..end]);
        let line = line.trim();
        let line_at = at;
        at = end + 1;
        if line == "{{" {
            let px = |key: &str| head.iter().find(|(k, _)| k == key).map(|&(_, v)| v);
            let bytes = match size.take() {
                Some(n) => n,
                None => {
                    let (w, h) = px("W").zip(px("H")).ok_or_else(|| {
                        bad(line_at, "a layer comes before the screen size".into())
                    })?;
                    ((w * h).max(0.0) as usize).div_ceil(8)
                }
            };
            // The picture, then the newline that ends it.
            at = at.saturating_add(bytes).saturating_add(1);
        } else if let Some(v) = line.strip_prefix(";dataSize:") {
            size = v.trim().parse().ok();
        } else if let Some(rest) = line.strip_prefix("G1 Z") {
            let mut parts = rest.trim_end_matches(';').split(" F");
            let mm: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let speed: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
            lift = match lift {
                Some([up, up_speed]) if mm < 0.0 => {
                    layers.push(SparkLayer {
                        lift: [up, up_speed, -mm, speed],
                        exposure_s: f64::NAN,
                    });
                    None
                }
                _ => Some([mm, speed]),
            };
        } else if let Some(e) = field(line, "G4 S") {
            if let Some(l) = layers.last_mut() {
                l.exposure_s = e;
            }
        } else if layers.is_empty()
            && let Some((k, v)) = line.trim_start_matches(';').split_once(':')
            && let Ok(v) = v.trim().trim_end_matches(';').parse::<f64>()
        {
            head.push((k.to_string(), v));
        }
    }
    let px = |key: &str| {
        head.iter()
            .find(|(k, _)| k == key)
            .map(|&(_, v)| v)
            .ok_or_else(|| bad(0, format!("its head has no {key}: value")))
    };
    let (be, ne) = (px("BE")?, px("NE")?);
    let near = |a: f64, b: f64| (a - b).abs() < 0.006;
    let bottom = layers.iter().take_while(|l| near(l.exposure_s, be)).count();
    let between = layers[bottom..]
        .iter()
        .take_while(|l| !near(l.exposure_s, ne))
        .count();
    let transition = if between > 0 { between + 1 } else { 0 };
    let (first, normal) = match (layers.first(), layers.get(bottom + transition)) {
        (Some(f), Some(n)) => (f, n),
        (Some(f), None) => (f, f),
        _ => return Err(bad(0, "it has no layers".into())),
    };
    let stage = |l: &SparkLayer| [l.lift[0], l.lift[1], l.lift[3]];
    Ok(Found {
        layer_height_mm: ((normal.lift[0] - normal.lift[2]) * 100.0).round() / 100.0,
        bottom_layers: bottom as u32,
        transition_layers: Some(transition as u32),
        exposure_s: ne,
        bottom_exposure_s: be,
        lift: Some([stage(first), stage(normal)]),
        ..Found::default()
    })
}

fn be_u16(d: &[u8], at: usize) -> Result<u16> {
    le_u16(d, at).map(u16::swap_bytes)
}

fn be_u32(d: &[u8], at: usize) -> Result<u32> {
    le_u32(d, at).map(u32::swap_bytes)
}

/// Creality Halot: version 3 keeps whole-number settings after its three
/// previews; version 4 keeps print and slice settings blocks the header
/// points to (see [`crate::creality`] and [`crate::cxdlpv4`]).
fn cxdlp(d: &[u8]) -> Result<Found> {
    let version = be_u16(d, 13)?;
    // After the model code (length with its closing zero, then text).
    let b = 19 + be_u32(d, 15)? as usize;
    if version >= 4 {
        let print = le_u32(d, b + 0x34)? as usize;
        let slice = le_u32(d, b + 0x48)? as usize;
        let pf = |k: usize| le_f32(d, print + 4 * k);
        let sf = |k: usize| le_f32(d, slice + 4 * k);
        let pwm = |at: usize| le_u16(d, b + at).map(pwm_pct);
        let retract = pf(4)?;
        return Ok(Found {
            layer_height_mm: le_f32(d, b + 0x14)?,
            bottom_layers: le_u32(d, b + 0x18)?,
            transition_layers: Some(le_u32(d, slice + 64)?),
            exposure_s: pf(11)?,
            bottom_exposure_s: pf(12)?,
            light_off_s: Some([pf(8)?, pf(9)?]),
            lift: Some([[pf(0)?, pf(1)?, retract], [pf(2)?, pf(3)?, retract]]),
            lift2: Some([[sf(0)?, sf(1)?, sf(5)?], [sf(2)?, sf(3)?, sf(5)?]]),
            retract_mm: None,
            pwm_pct: Some([pwm(0x42)?, pwm(0x40)?]),
        });
    }
    // Layer count, resolution, 64 zeros, then the previews (116² and
    // twice 290², 16-bit, each with a line break).
    let mut at = b
        + 6
        + 64
        + crate::goo::v3::SMALL_PREVIEW_LEN
        + 2 * crate::goo::v3::BIG_PREVIEW_LEN
        + 3 * 2;
    // Screen width, height and layer height as UTF-16 text.
    let mut texts = Vec::new();
    for _ in 0..3 {
        let (t, end) = wide_text(d, at)?;
        texts.push(t);
        at = end;
    }
    let layer_height_mm = number(&texts[2], at, "CXDLP layer height")?;
    let w = |k: usize| be_u16(d, at + 2 * k).map(f64::from);
    let per_min = |v: f64| v * 60.0;
    let retract = per_min(w(8)?);
    Ok(Found {
        layer_height_mm,
        exposure_s: w(0)? / 10.0,
        light_off_s: Some([w(1)?, w(1)?]),
        bottom_exposure_s: w(2)?,
        bottom_layers: w(3)? as u32,
        lift: Some([
            [w(4)?, per_min(w(5)?), retract],
            [w(6)?, per_min(w(7)?), retract],
        ]),
        pwm_pct: Some([pwm_pct(w(9)? as u16), pwm_pct(w(10)? as u16)]),
        ..Found::default()
    })
}

/// UTF-16BE text after a `u32` byte length at `at`, and where it ends.
fn wide_text(d: &[u8], at: usize) -> Result<(String, usize)> {
    let len = be_u32(d, at)? as usize;
    let bytes = d.get(at + 4..at + 4 + len).ok_or(FormatError::Truncated {
        offset: at + 4,
        needed: len,
        available: d.len().saturating_sub(at + 4),
    })?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes(*c))
        .collect();
    Ok((String::from_utf16_lossy(&units), at + 4 + len))
}

fn number(text: &str, at: usize, what: &'static str) -> Result<f64> {
    text.trim()
        .parse::<f64>()
        .map_err(|_| FormatError::BadValue {
            offset: at,
            what,
            detail: format!("{text:?} is not a number"),
        })
}

/// Makerbase `.mdlp` and `.gr1`: whole-second exposures, the
/// light-off wait and bottom layers after the layer height text (see
/// [`crate::makerbase`]). Lift and light are left as they were: only
/// `.gr1` holds them, and nothing in the file says which kind it is.
fn makerbase(d: &[u8]) -> Result<Found> {
    let big_side = 290;
    let mut at = 11 + (116 * 116 + big_side * big_side) * 2 + 2 * 2 + 6;
    let mut texts = Vec::new();
    for _ in 0..3 {
        let (t, end) = wide_text(d, at)?;
        texts.push(t);
        at = end;
    }
    let w = |k: usize| be_u16(d, at + 2 * k).map(f64::from);
    let off = w(1)?;
    Ok(Found {
        layer_height_mm: number(&texts[2], at, "Makerbase layer height")?,
        exposure_s: w(0)?,
        light_off_s: Some([off, off]),
        bottom_exposure_s: w(2)?,
        bottom_layers: w(3)? as u32,
        ..Found::default()
    })
}

/// GR1 v2 and MDLP v2: text settings after the previews (see
/// [`crate::makerbase_v2`]).
fn gr1_v2(d: &[u8]) -> Result<Found> {
    use crate::goo::v3::{BIG_PREVIEW_LEN, SMALL_PREVIEW_LEN};
    let mut at = 11 + SMALL_PREVIEW_LEN + BIG_PREVIEW_LEN + 2 * 2 + 6;
    let mut texts = Vec::new();
    for _ in 0..6 {
        let (t, end) = wide_text(d, at)?;
        texts.push(t);
        at = end;
    }
    let w = |k: usize| be_u16(d, at + 2 * k).map(f64::from);
    let retract = w(5)?;
    Ok(Found {
        layer_height_mm: number(&texts[2], at, "GR1 layer height")?,
        exposure_s: number(&texts[3], at, "GR1 exposure")?,
        bottom_exposure_s: number(&texts[5], at, "GR1 bottom exposure")?,
        bottom_layers: w(0)? as u32,
        lift: Some([[w(1)?, w(2)?, retract], [w(3)?, w(4)?, retract]]),
        pwm_pct: Some([pwm_pct(w(6)? as u16), pwm_pct(w(7)? as u16)]),
        ..Found::default()
    })
}

/// MDLP v2.1: the 127-byte settings block after the previews.
fn mdlp_v21(d: &[u8]) -> Result<Found> {
    use crate::goo::v3::{BIG_PREVIEW_LEN, SMALL_PREVIEW_LEN};
    let s = 12 + SMALL_PREVIEW_LEN + BIG_PREVIEW_LEN + 2 * 2;
    let f = |at: usize| be_u32(d, s + at).map(|v| f64::from(f32::from_bits(v)));
    let off = f(25)?;
    Ok(Found {
        layer_height_mm: f(16)?,
        exposure_s: f(20)?,
        bottom_exposure_s: f(41)?,
        bottom_layers: be_u32(d, s + 45)?,
        light_off_s: (d.get(s + 24) == Some(&0)).then_some([off, off]),
        lift: Some([[f(49)?, f(53)?, f(69)?], [f(57)?, f(61)?, f(77)?]]),
        lift2: Some([[f(81)?, f(85)?, f(101)?], [f(89)?, f(93)?, f(109)?]]),
        retract_mm: Some([[f(65)?, f(97)?], [f(73)?, f(105)?]]),
        pwm_pct: Some([pwm_pct(be_u16(d, s + 113)?), pwm_pct(be_u16(d, s + 115)?)]),
        ..Found::default()
    })
}

/// Open SLA: the layer height and bottom layers from the header, the rest
/// from the first layer's record (bottom) and the last's (normal).
fn osla(d: &[u8]) -> Result<Found> {
    let h = 150;
    let n = le_u32(d, h + 71)? as usize;
    let size = le_u32(d, h + 75)? as usize;
    let records = le_u32(d, h + 79)? as usize;
    if n == 0 {
        return Err(FormatError::BadValue {
            offset: h + 71,
            what: "OSLA layer count",
            detail: "the file has no layers".into(),
        });
    }
    let record = |i: usize| -> Result<([f64; 12], f64)> {
        let at = records + i * size;
        let mut v = [0.0; 12];
        for (k, x) in v.iter_mut().enumerate() {
            *x = le_f32(d, at + 4 + 4 * k)?;
        }
        let pwm = d.get(at + 52).copied().ok_or(FormatError::Truncated {
            offset: at + 52,
            needed: 1,
            available: 0,
        })?;
        Ok((v, pwm_pct(u16::from(pwm))))
    };
    let (bottom, bottom_pwm) = record(0)?;
    let (normal, pwm) = record(n - 1)?;
    // Z, lift and speed, second lift and speed, wait after lift, retract
    // speed, second retract height and speed, wait before cure, exposure,
    // wait after cure.
    let lift = [&bottom, &normal].map(|v| [v[1], v[2], v[6]]);
    let lift2 = [&bottom, &normal].map(|v| [v[3], v[4], v[8]]);
    Ok(Found {
        layer_height_mm: le_f32(d, h + 65)?,
        bottom_layers: u32::from(le_u16(d, h + 69)?),
        exposure_s: normal[10],
        bottom_exposure_s: bottom[10],
        lift: Some(lift),
        lift2: Some(lift2),
        retract_mm: Some(retract_rest(lift, lift2, [bottom[7], normal[7]])),
        pwm_pct: Some([bottom_pwm, pwm]),
        ..Found::default()
    })
}

/// Longer Orange: the 180-byte header (times in ms, one lift speed).
fn longer(d: &[u8]) -> Result<Found> {
    let f = |k: usize| le_f32(d, 28 + 4 * k);
    let height = f(4)?;
    let bottom_layers = if height > 0.0 {
        (f(10)? / height).round().max(0.0) as u32
    } else {
        0
    };
    let off = f(8)? / 1000.0;
    Ok(Found {
        layer_height_mm: height,
        exposure_s: f(5)? / 1000.0,
        bottom_exposure_s: f(6)? / 1000.0,
        bottom_layers,
        light_off_s: Some([f(9)? / 1000.0, off]),
        lift: Some([[f(12)?, f(16)?, f(16)?], [f(13)?, f(14)?, f(14)?]]),
        ..Found::default()
    })
}

/// Anet N4 / N7: whole seconds and one lift after the three texts.
fn anet(d: &[u8]) -> Result<Found> {
    let mut at = 0;
    for _ in 0..3 {
        at = wide_text(d, at)?.1;
    }
    let height =
        f64::from_bits(u64::from(be_u32(d, at + 8)?) << 32 | u64::from(be_u32(d, at + 12)?));
    let w = |k: usize| be_u32(d, at + 16 + 4 * k).map(f64::from);
    let lift = [w(6)?, w(5)? * 60.0, w(5)? * 60.0];
    Ok(Found {
        layer_height_mm: height,
        exposure_s: w(2)?,
        bottom_exposure_s: w(3)?,
        bottom_layers: w(4)? as u32,
        lift: Some([lift, lift]),
        ..Found::default()
    })
}

fn bad_zip(detail: String) -> FormatError {
    FormatError::BadValue {
        offset: 0,
        what: "zipped print file",
        detail,
    }
}

/// A zipped print file, known by what it holds: `config.json` (UVJ),
/// `manifest.json` (Voxeldance Tango), `profile.json` (NanoDLP),
/// `slice.conf` or a `.gcode` (CWS, Wanhao), `config.ini` with
/// `FirstLayerTime` (Uniformation) or another `config.ini` (Prusa).
fn zipped(d: &[u8]) -> Result<(Found, Kind)> {
    let z = rs_mesh::zip::ZipArchive::parse(d).map_err(|e| bad_zip(e.to_string()))?;
    if let Ok(json) = z.read("config.json") {
        return Ok((uvj(&json)?, Kind::Uvj));
    }
    if let Ok(json) = z.read("manifest.json") {
        return Ok((vdt(&json)?, Kind::Vdt));
    }
    if let Ok(json) = z.read("profile.json") {
        return Ok((nanodlp(&json)?, Kind::NanoDlp));
    }
    if let Ok(json) = z.read(ANYCUBIC_RESINS) {
        return Ok((anycubic_zip(&json)?, Kind::Anycubic));
    }
    let named = |what: &str| {
        z.entries()
            .iter()
            .find(|e| !e.is_dir() && e.name.to_ascii_lowercase().ends_with(what))
            .and_then(|e| z.read(&e.name).ok())
    };
    if let Some(conf) = named("slice.conf") {
        return Ok((slice_conf(&String::from_utf8_lossy(&conf))?, Kind::Cws));
    }
    let Ok(text) = z.read("config.ini") else {
        if let Some(g) = named(".gcode") {
            return Ok((gcode_header(&String::from_utf8_lossy(&g))?, Kind::Cws));
        }
        return Err(bad_zip(
            "it holds no settings this app knows (config.ini, config.json, manifest.json, \
             profile.json, slice.conf or G-code): not a print file this app reads"
                .into(),
        ));
    };
    let text = String::from_utf8_lossy(&text);
    let value = |key: &str| conf_value(&text, key, "config.ini");
    if text.lines().any(|l| l.starts_with("FirstLayerTime=")) {
        Ok((jxs(&value)?, Kind::Jxs))
    } else {
        Ok((sl1(&value)?, Kind::Sl1))
    }
}

/// Uniformation `.jxs`: `config.ini`, times in ms, speeds mm/min. The
/// retract after either lift stage runs at the one retract speed.
fn jxs(value: &dyn Fn(&str) -> Result<f64>) -> Result<Found> {
    let s = |key: &str| value(key).map(|v| v / 1000.0);
    let retract = value("RetractFeedrate")?;
    let lift = value("LiftDistance1")?;
    let lift2 = [value("LiftDistance2")?, value("LiftFeedrate2")?, retract];
    Ok(Found {
        layer_height_mm: value("layerHeight")?,
        exposure_s: s("LayerTime")?,
        bottom_exposure_s: s("FirstLayerTime")?,
        bottom_layers: value("NumBottomLayers")?.max(0.0) as u32,
        transition_layers: Some(value("NumFade")?.max(0.0) as u32),
        lift: Some([
            [lift, value("BottomLiftFeedrate")?, retract],
            [lift, value("LiftFeedrate1")?, retract],
        ]),
        lift2: Some([lift2, lift2]),
        ..Found::default()
    })
}

/// A `.uvj` file's `config.json`: the print's normal and bottom
/// exposure settings (seconds, mm, mm/min, light 0–255).
fn uvj(json: &[u8]) -> Result<Found> {
    let v: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| bad_zip(format!("config.json: {e}")))?;
    let props = &v["Properties"];
    let num = |at: &serde_json::Value, key: &str| -> Result<f64> {
        at[key]
            .as_f64()
            .ok_or_else(|| bad_zip(format!("config.json has no number for {key}")))
    };
    let (normal, bottom) = (&props["Exposure"], &props["Bottom"]);
    let stage = |s: &serde_json::Value, a: &str, b: &str, c: &str| -> Result<[f64; 3]> {
        Ok([num(s, a)?, num(s, b)?, num(s, c)?])
    };
    let lift = |s| stage(s, "LiftHeight", "LiftSpeed", "RetractSpeed");
    let lift2 = |s| stage(s, "LiftHeight2", "LiftSpeed2", "RetractSpeed2");
    let pwm = |s| num(s, "LightPWM").map(|p| pwm_pct(p.clamp(0.0, 255.0) as u16));
    let retract =
        |s| -> Result<[f64; 2]> { Ok([num(s, "RetractHeight")?, num(s, "RetractHeight2")?]) };
    Ok(Found {
        layer_height_mm: num(&props["Size"], "LayerHeight")?,
        exposure_s: num(normal, "LightOnTime")?,
        bottom_exposure_s: num(bottom, "LightOnTime")?,
        bottom_layers: num(bottom, "Count")?.max(0.0) as u32,
        transition_layers: None,
        light_off_s: Some([num(bottom, "LightOffTime")?, num(normal, "LightOffTime")?]),
        lift: Some([lift(bottom)?, lift(normal)?]),
        lift2: Some([lift2(bottom)?, lift2(normal)?]),
        retract_mm: Some([retract(bottom)?, retract(normal)?]),
        pwm_pct: Some([pwm(bottom)?, pwm(normal)?]),
    })
}

/// Where Anycubic's zip files (`.pwsz`, `.pm7`, …) keep their settings.
const ANYCUBIC_RESINS: &str = "anycubic_photon_resins.pwsp";

/// An Anycubic zip file: the active resin's print settings in
/// [`ANYCUBIC_RESINS`] (seconds, mm, mm/s; see [`crate::anycubic_zip`]).
fn anycubic_zip(json: &[u8]) -> Result<Found> {
    let v: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| bad_zip(format!("{ANYCUBIC_RESINS}: {e}")))?;
    let num = |at: &serde_json::Value, key: &str| json_num(at, key, ANYCUBIC_RESINS);
    let machine = &v["machine_extern"];
    let active = machine["active_resins"][0].as_str();
    let resins = machine["user_resins"].as_array();
    let resin = resins
        .and_then(|all| {
            all.iter()
                .find(|r| active.is_some() && r["property"]["name"].as_str() == active)
                .or_else(|| all.first())
        })
        .ok_or_else(|| bad_zip(format!("{ANYCUBIC_RESINS} holds no resin")))?;
    let (slice, ext) = (&resin["slicepara"], &resin["slice_extpara"]);
    let stage = |name: &str| -> Result<[f64; 3]> {
        let s = &ext["multi_state_paras"][name];
        Ok([
            num(s, "height")?,
            num(s, "up_speed")? * 60.0,
            num(s, "down_speed")? * 60.0,
        ])
    };
    let two_stage = num(ext, "multi_state_used")? != 0.0;
    Ok(Found {
        layer_height_mm: num(slice, "zthick")?,
        exposure_s: num(slice, "exposure_time")?,
        bottom_exposure_s: num(slice, "bott_time")?,
        bottom_layers: num(slice, "bott_layers")?.max(0.0) as u32,
        transition_layers: Some(num(ext, "transition_layercount")?.max(0.0) as u32),
        lift: Some([stage("bott_0")?, stage("normal_0")?]),
        lift2: if two_stage {
            Some([stage("bott_1")?, stage("normal_1")?])
        } else {
            None
        },
        ..Found::default()
    })
}

/// A number at `key` in `v`, else a zip error naming `file`.
fn json_num(v: &serde_json::Value, key: &str, file: &str) -> Result<f64> {
    v[key]
        .as_f64()
        .ok_or_else(|| bad_zip(format!("{file} has no number for {key}")))
}

/// Voxeldance Tango `.vdt`: `manifest.json`'s `print` block (seconds,
/// mm, mm/min) and the light (0–255) in `advanced_parameters`.
fn vdt(json: &[u8]) -> Result<Found> {
    let v: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| bad_zip(format!("manifest.json: {e}")))?;
    let (p, adv) = (&v["print"], &v["advanced_parameters"]);
    let num = |at: &serde_json::Value, key: &str| json_num(at, key, "manifest.json");
    let stage = |pre: &str, two: &str| -> Result<[f64; 3]> {
        Ok([
            num(p, &format!("{pre}lift_distance{two}"))?,
            num(p, &format!("{pre}lift_speed{two}"))?,
            num(p, &format!("{pre}retract_speed{two}"))?,
        ])
    };
    let pwm = |key: &str| num(adv, key).map(|v| pwm_pct(v.clamp(0.0, 255.0) as u16));
    let lift = [stage("bottom_", "")?, stage("", "")?];
    let lift2 = [stage("bottom_", "2")?, stage("", "2")?];
    let second = [
        num(p, "bottom_retract_distance2")?,
        num(p, "retract_distance2")?,
    ];
    Ok(Found {
        layer_height_mm: num(p, "layer_thickness")?,
        exposure_s: num(p, "exposure_time")?,
        bottom_exposure_s: num(p, "bottom_exposure_time")?,
        bottom_layers: num(p, "bottom_layers")?.max(0.0) as u32,
        transition_layers: Some(num(p, "transition_layer")?.max(0.0) as u32),
        light_off_s: Some([
            num(p, "bottom_light_off_delay")?,
            num(p, "light_off_delay")?,
        ]),
        lift: Some(lift),
        lift2: Some(lift2),
        retract_mm: Some(retract_rest(lift, lift2, second)),
        pwm_pct: Some([pwm("bottom_light_pwm")?, pwm("light_pwm")?]),
    })
}

/// NanoDLP `.nanodlp`: `profile.json` (layer height in µm, times in
/// seconds). It keeps no lift speeds, so the lift stays as it was.
fn nanodlp(json: &[u8]) -> Result<Found> {
    let v: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| bad_zip(format!("profile.json: {e}")))?;
    let num = |key: &str| json_num(&v, key, "profile.json");
    Ok(Found {
        layer_height_mm: num("Depth")? / 1000.0,
        exposure_s: num("CureTime")?,
        bottom_exposure_s: num("SupportCureTime")?,
        bottom_layers: num("SupportLayerNumber")?.max(0.0) as u32,
        transition_layers: Some(num("TransitionalLayer")?.max(0.0) as u32),
        ..Found::default()
    })
}

/// A `key = value` number in `text` (`slice.conf`), else an error.
fn conf_value(text: &str, key: &str, file: &str) -> Result<f64> {
    text.lines()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().parse::<f64>().ok())?
        })
        .ok_or_else(|| bad_zip(format!("{file} has no number for {key}")))
}

/// A CWS `slice.conf`: times in ms, speeds mm/min; one lift for every
/// layer, and the wait before each exposure as the light-off delay.
fn slice_conf(text: &str) -> Result<Found> {
    let v = |key: &str| conf_value(text, key, "slice.conf");
    let lift = [
        v("lift_distance")?,
        v("lift_up_speed")?,
        v("lift_down_speed")?,
    ];
    let off = v("wait_before_expo_ms")? / 1000.0;
    Ok(Found {
        layer_height_mm: v("thickness")?,
        exposure_s: v("layers_expo_ms")? / 1000.0,
        bottom_exposure_s: v("head_layers_expo_ms")? / 1000.0,
        bottom_layers: v("head_layers_num")?.max(0.0) as u32,
        light_off_s: Some([off, off]),
        lift: Some([lift, lift]),
        ..Found::default()
    })
}

/// The settings block at the top of CWS-style G-code
/// (`;Normal Layers Cure Time = 2500 ms` and the like): times in ms,
/// speeds mm/min; one lift for every layer.
fn gcode_header(text: &str) -> Result<Found> {
    let v = |key: &str| -> Result<f64> {
        text.lines()
            .take_while(|l| l.starts_with(';') || l.trim().is_empty())
            .find_map(|l| {
                let (k, rest) = l.trim_start_matches(';').split_once('=')?;
                (k.trim() == key).then(|| rest.split_whitespace().next()?.parse::<f64>().ok())?
            })
            .ok_or_else(|| {
                bad_zip(format!(
                    "its G-code has no \"{key}\" setting at the top, so its resin settings \
                     cannot be read"
                ))
            })
    };
    let lift = [
        v("Normal Layers Lift After Print")?,
        v("Normal Layers Lift Speed")?,
        v("Normal Layers Bottom Speed")?,
    ];
    Ok(Found {
        layer_height_mm: v("Normal Layers Layer Thickness")?,
        exposure_s: v("Normal Layers Cure Time")? / 1000.0,
        bottom_exposure_s: v("Burn In Layers Cure Time")? / 1000.0,
        bottom_layers: v("Burn In Layers Number of Layers")?.max(0.0) as u32,
        lift: Some([lift, lift]),
        ..Found::default()
    })
}

/// Prusa SL1: `config.ini`. The printer lights its first layer for the
/// first exposure and fades to the normal one over `numFade` layers.
fn sl1(value: &dyn Fn(&str) -> Result<f64>) -> Result<Found> {
    Ok(Found {
        layer_height_mm: value("layerHeight")?,
        exposure_s: value("expTime")?,
        bottom_exposure_s: value("expTimeFirst")?,
        bottom_layers: 1,
        transition_layers: Some(value("numFade")?.max(0.0) as u32),
        ..Found::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_core::PrinterProfile;

    /// A sliced GOO file for `printer` with settings unlike the base's.
    fn sliced(printer: &PrinterProfile) -> (crate::goo::GooV3File, ResinProfile) {
        sliced_with(printer, |_| {})
    }

    /// [`sliced`] with the resin changed by `edit` first.
    fn sliced_with(
        printer: &PrinterProfile,
        edit: impl Fn(&mut ResinProfile),
    ) -> (crate::goo::GooV3File, ResinProfile) {
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        resin.bottom_layer_count = 4;
        resin.transition_layer_count = 3;
        resin.bottom.exposure_s = 31.5;
        resin.normal.exposure_s = 2.25;
        resin.lift_retract_enabled = true;
        resin.two_stage_motion = true;
        for (s, k) in [(&mut resin.bottom, 1.0), (&mut resin.normal, 2.0)] {
            s.lift_mm = 4.0 * k;
            s.lift_speed_mm_min = 60.0 * k;
            s.lift2_mm = 1.0 * k;
            s.lift2_speed_mm_min = 120.0 * k;
            s.retract_mm = s.lift_mm;
            s.retract_speed_mm_min = 150.0 * k;
            s.retract2_mm = s.lift2_mm;
            s.retract2_speed_mm_min = 90.0 * k;
            s.pwm_percent = 80.0;
        }
        edit(&mut resin);
        let planned = rs_core::plan_layer_count(&resin, 12);
        let params = rs_core::layer_params(printer, &resin, &planned);
        let n = printer.pixel_count();
        let goo = crate::goo::GooV3File {
            header: crate::goo::v3::HeaderV3::from_profiles("t", "1", "2026", printer, &resin),
            small_preview: vec![0; crate::goo::v3::SMALL_PREVIEW_LEN],
            big_preview: vec![0; crate::goo::v3::BIG_PREVIEW_LEN],
            params: crate::goo::v3::ParamsV3::from_profiles(
                printer,
                &resin,
                crate::goo::v3::PrintTotals {
                    layer_count: 12,
                    print_time_s: 60,
                    volume_mm3: 1.0,
                },
            ),
            layers: params
                .iter()
                .map(|p| {
                    let px: Vec<u8> = (0..n).map(|i| if i < 3 { 255 } else { 0 }).collect();
                    crate::goo::v3::LayerV3 {
                        def: crate::goo::v3::LayerDefV3::from_layer(p),
                        data: crate::goo::rle::encode(
                            &px,
                            crate::goo::rle::EncodeOptions::default(),
                        )
                        .data,
                    }
                })
                .collect(),
        };
        (goo, resin)
    }

    #[test]
    fn every_format_reads_back_as_a_valid_profile_when_moves_are_split_unevenly() {
        // As the Saturn 4 Ultra's profiles move: up in the first stage,
        // back down in the second.
        let printer = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        // A base moving in two stages, as the app's default profile does.
        let base = rs_core::fixtures::abs_like_v3_black_50um();
        let edit = |r: &mut ResinProfile| {
            for s in [&mut r.bottom, &mut r.normal] {
                (s.lift_mm, s.lift_speed_mm_min) = (3.0, 60.0);
                (s.lift2_mm, s.lift2_speed_mm_min) = (0.0, 0.0);
                (s.retract_mm, s.retract_speed_mm_min) = (0.0, 0.0);
                (s.retract2_mm, s.retract2_speed_mm_min) = (3.0, 90.0);
            }
        };
        let (goo, _) = sliced_with(&printer, edit);
        let bytes = goo.to_bytes();
        // Files this app writes but has no reader for.
        const UNREAD: [&str; 5] = ["zip", "nanodlp_zip", "vda", "klipper", "qdt"];
        let builtin = rs_core::profiles::builtin_printers();
        let mut failed = Vec::new();
        for f in crate::print_file::FORMATS {
            let name = std::path::PathBuf::from(format!("t.{}", f.ending));
            // Formats for one printer's screen refuse the tiny one: slice
            // for a built-in printer of that format instead.
            let file = match crate::print_file::bytes_as(*f, &name, &bytes, &printer, &|_| {}) {
                Ok(file) => file.into_owned(),
                Err(_) => {
                    let Some(own) = builtin
                        .iter()
                        .find(|p| crate::print_file::format_of(p).id == f.id)
                    else {
                        failed.push(format!("{}: no built-in printer writes it", f.id));
                        continue;
                    };
                    let (goo, _) = sliced_with(own, edit);
                    match crate::print_file::bytes_as(*f, &name, &goo.to_bytes(), own, &|_| {}) {
                        Ok(file) => file.into_owned(),
                        Err(e) => {
                            failed.push(format!("{} for the {}: {e}", f.id, own.name));
                            continue;
                        }
                    }
                }
            };
            match (resin_settings(&file, &base), UNREAD.contains(&f.id)) {
                (Ok((r, _)), false) => {
                    if let Err(e) = r.validate() {
                        failed.push(format!("{}: {e}", f.id));
                    }
                }
                (Err(_), true) => {}
                (Ok(_), true) => failed.push(format!("{} is read now: take it off UNREAD", f.id)),
                (Err(e), false) => failed.push(format!("{} unread: {e}", f.id)),
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn chitu_and_anycubic_files_give_back_their_settings() {
        let printer = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let (goo, resin) = sliced(&printer);
        let base = ResinProfile::default();
        let ctb = crate::chitu::ctb(&goo, 3, &|_| {}).unwrap();
        let (r, kind) = resin_settings(&ctb, &base).unwrap();
        assert_eq!(kind, Kind::Chitu);
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (4, 3));
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert_eq!(r.normal.layer_height_um, resin.normal.layer_height_um);
        // Chitu stores one lift: both stages' length at the first speed.
        assert_eq!(
            (r.normal.lift_mm, r.normal.lift_speed_mm_min),
            (10.0, 120.0)
        );
        assert_eq!(r.bottom.lift_mm, 5.0);
        assert!(r.wait_mode_is_light_off_delay && !r.two_stage_motion);
        assert!((r.normal.pwm_percent - 80.0).abs() < 0.1);
        // Voxelab FDG and Phrozen PHZ, Chitu's relatives, likewise.
        for bytes in [
            crate::chitu::fdg(&goo, &|_| {}).unwrap(),
            crate::chitu::phz(&goo, &|_| {}).unwrap(),
        ] {
            let (o, kind) = resin_settings(&bytes, &base).unwrap();
            assert_eq!(kind, Kind::Chitu);
            assert_eq!(o.bottom_layer_count, 4);
            assert_eq!((o.bottom.exposure_s, o.normal.exposure_s), (31.5, 2.25));
            assert_eq!(o.normal.layer_height_um, resin.normal.layer_height_um);
            assert_eq!(
                (o.normal.lift_mm, o.normal.lift_speed_mm_min),
                (10.0, 120.0)
            );
            assert_eq!(o.bottom.lift_mm, 5.0);
            assert_eq!(o.bottom.light_off_delay_s, r.bottom.light_off_delay_s);
            assert_eq!(o.normal.light_off_delay_s, r.normal.light_off_delay_s);
            assert_eq!(o.normal.pwm_percent, r.normal.pwm_percent);
            assert_eq!(o.bottom.pwm_percent, r.bottom.pwm_percent);
        }
        // Phrozen PRZ is the GOO container; Photon S (.photons) is
        // Photon Workshop.
        let prz = crate::goo::v3::prz(&goo, &|_| {}).unwrap();
        assert_eq!(resin_settings(&prz, &base).unwrap().1, Kind::Goo);
        let photons = crate::anycubic::photon(&goo, "photons", &|_| {}).unwrap();
        let (o, kind) = resin_settings(&photons, &base).unwrap();
        assert_eq!(kind, Kind::Anycubic);
        assert_eq!(o.bottom_layer_count, 4);
        assert_eq!((o.bottom.exposure_s, o.normal.exposure_s), (31.5, 2.25));
        assert_eq!(o.normal.layer_height_um, resin.normal.layer_height_um);
        assert!(
            (o.normal.lift_speed_mm_min - f64::from(goo.params.lift_speed_mm_min)).abs() < 0.01
        );
        // Photon Workshop 518 keeps both stages of each lift.
        let pwm = crate::anycubic::photon(&goo, "pwma", &|_| {}).unwrap();
        let (r, kind) = resin_settings(&pwm, &base).unwrap();
        assert_eq!(kind, Kind::Anycubic);
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (4, 3));
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert!(r.two_stage_motion);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm
            ],
            [8.0, 120.0, 2.0]
        );
        assert_eq!(r.bottom.retract_speed_mm_min, 150.0);
        // GOO stays read as before.
        let (_, kind) = resin_settings(&goo.to_bytes(), &base).unwrap();
        assert_eq!(kind, Kind::Goo);
        // A locked CTB says why.
        let mut locked = ctb.clone();
        locked[..4].copy_from_slice(&CTB_ENCRYPTED_MAGIC.to_le_bytes());
        let e = resin_settings(&locked, &base).unwrap_err().to_string();
        assert!(e.contains("encrypted"), "{e}");
        assert!(resin_settings(b"not a print file", &base).is_err());
    }

    #[test]
    fn sl1_files_give_back_their_exposures_and_fade() {
        let prusa = PrinterProfile::from_pixel_pitch(
            "Original Prusa SL1",
            "sl1",
            [1440, 2560],
            [68.04, 120.96, 150.0],
            [true, false],
            true,
        );
        let (goo, _) = sliced(&prusa);
        let file = crate::images::sl1(&goo, "p", &rs_core::Sl1Tilt::default(), &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &ResinProfile::default()).unwrap();
        assert_eq!(kind, Kind::Sl1);
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        // One first layer, then the fade over the rest of the bottom and
        // the transition: it ends where the slice's own transition ends.
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (1, 6));
    }

    #[test]
    fn uvj_and_jxs_files_give_back_their_settings() {
        let printer = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let (goo, resin) = sliced(&printer);
        let base = ResinProfile::default();
        let file = crate::zips::uvj(&goo, &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Uvj);
        assert_eq!(r.bottom_layer_count, 4);
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert_eq!(r.normal.layer_height_um, resin.normal.layer_height_um);
        assert!(r.two_stage_motion && r.wait_mode_is_light_off_delay);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm,
                r.normal.lift2_speed_mm_min,
                r.normal.retract_speed_mm_min,
                r.bottom.retract2_speed_mm_min,
            ],
            [8.0, 120.0, 2.0, 240.0, 300.0, 90.0]
        );
        assert!((r.bottom.pwm_percent - 80.0).abs() < 0.1);

        let gkone = PrinterProfile::from_pixel_pitch(
            "GKone",
            "gkone",
            crate::zips::GKONE_SCREEN.map(u32::from),
            [164.0, 96.0, 200.0],
            [false, true],
            false,
        );
        let (goo, _) = sliced(&gkone);
        let file = crate::zips::jxs(&goo, "j", &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Jxs);
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (4, 3));
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert_eq!(
            [r.bottom.lift_speed_mm_min, r.normal.lift_speed_mm_min],
            [60.0, 120.0]
        );
        assert!(r.two_stage_motion);
        assert_eq!(r.normal.lift2_mm, 2.0);
        // A zip that is no print file says so.
        let mut z = rs_mesh::zip::ZipWriter::new();
        z.add("a.txt", b"hi", true).unwrap();
        let e = resin_settings(&z.finish().unwrap(), &base)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no settings"), "{e}");
    }

    #[test]
    fn vdt_nanodlp_cws_and_wh_files_give_back_their_settings() {
        use crate::zips::{CwsVariant, Numbering, built_in_template};
        let printer = PrinterProfile::custom("Tiny", [9, 3], [50.0, 50.0], 10.0, [false, false]);
        let (goo, resin) = sliced(&printer);
        let base = ResinProfile::default();
        let read = |file: Vec<u8>, want: Kind| {
            let (r, kind) = resin_settings(&file, &base).unwrap();
            assert_eq!(kind, want);
            assert_eq!(r.bottom_layer_count, 4);
            assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
            assert_eq!(r.normal.layer_height_um, resin.normal.layer_height_um);
            r
        };

        let r = read(crate::zips::vdt(&goo, "v", &|_| {}).unwrap(), Kind::Vdt);
        assert_eq!(r.transition_layer_count, 3);
        assert!(r.two_stage_motion);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm,
                r.normal.retract_speed_mm_min,
                r.bottom.lift_speed_mm_min,
            ],
            [8.0, 120.0, 2.0, 300.0, 60.0]
        );
        assert!((r.normal.pwm_percent - 80.0).abs() < 0.1);

        let nano = crate::zips::nanodlp(&goo, "n", false, Numbering::default(), &|_| {});
        let r = read(nano.unwrap(), Kind::NanoDlp);
        assert_eq!(r.transition_layer_count, 3);
        // NanoDLP keeps no lift speeds: those stay the base profile's.
        assert_eq!(r.normal.lift_speed_mm_min, base.normal.lift_speed_mm_min);

        // One lift each layer, as far as both stages went.
        let template = built_in_template();
        for variant in [CwsVariant::Manifest, CwsVariant::SliceConf] {
            let file =
                crate::zips::cws(&goo, "c", variant, Numbering::default(), &template, &|_| {});
            let r = read(file.unwrap(), Kind::Cws);
            assert!(!r.two_stage_motion);
            assert_eq!(
                [
                    r.normal.lift_mm,
                    r.normal.lift_speed_mm_min,
                    r.bottom.lift_mm
                ],
                [10.0, 120.0, 10.0]
            );
        }
        let wh = crate::zips::wh(&goo, Numbering::default(), &template, &|_| {});
        read(wh.unwrap(), Kind::Cws);

        // G-code whose template left out the settings block says which
        // setting is missing.
        let mut z = rs_mesh::zip::ZipWriter::new();
        z.add("a.gcode", b"G28 Z\nM18\n", true).unwrap();
        let e = resin_settings(&z.finish().unwrap(), &base)
            .unwrap_err()
            .to_string();
        assert!(e.contains("Normal Layers Lift After Print"), "{e}");
    }

    #[test]
    fn osf_svgx_and_sparkmaker_files_give_back_their_settings() {
        let printer = PrinterProfile::custom("Tiny", [9, 3], [50.0, 50.0], 10.0, [false, false]);
        let (goo, resin) = sliced(&printer);
        let base = ResinProfile::default();
        let read = |file: Vec<u8>, want: Kind| {
            let (r, kind) = resin_settings(&file, &base).unwrap();
            assert_eq!(kind, want);
            assert_eq!(
                (r.bottom_layer_count, r.transition_layer_count),
                (4, 3),
                "{want:?}"
            );
            assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
            assert_eq!(r.normal.layer_height_um, resin.normal.layer_height_um);
            r
        };

        let r = read(crate::osf::osf(&goo, &|_| {}).unwrap(), Kind::Osf);
        assert!(r.two_stage_motion);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm,
                r.normal.lift2_speed_mm_min,
                r.normal.retract_speed_mm_min,
                r.normal.retract2_speed_mm_min,
                r.bottom.lift_mm,
            ],
            [8.0, 120.0, 2.0, 240.0, 300.0, 180.0, 4.0]
        );
        assert!((r.bottom.pwm_percent - 80.0).abs() < 0.5);

        read(crate::svgx::svgx(&goo, &|_| {}).unwrap(), Kind::Svgx);

        // One lift each layer, as far as both stages went, at the slower
        // stage's speed each way.
        for file in [
            crate::sparkmaker::fhd(&goo, &|_| {}).unwrap(),
            crate::sparkmaker::wow(&goo, &|_| {}).unwrap(),
        ] {
            let r = read(file, Kind::SparkMaker);
            assert!(!r.two_stage_motion);
            assert_eq!(
                [
                    r.normal.lift_mm,
                    r.normal.lift_speed_mm_min,
                    r.normal.retract_speed_mm_min,
                    r.bottom.lift_mm,
                    r.bottom.lift_speed_mm_min,
                ],
                [10.0, 120.0, 180.0, 5.0, 60.0]
            );
        }
        // A file cut short says so rather than reading past its end.
        let osf = crate::osf::osf(&goo, &|_| {}).unwrap();
        assert!(resin_settings(&osf[..40], &base).is_err());
    }

    #[test]
    fn halot_files_give_back_their_settings() {
        let base = ResinProfile::default();
        let mage = PrinterProfile::from_pixel_pitch(
            "Creality Halot Mage",
            "CL-103L",
            [7680, 4320],
            [228.096, 128.304, 230.0],
            [true, false],
            false,
        );
        let (goo, _) = sliced(&mage);
        let file = crate::cxdlpv4::cxdlp_v4(&goo, &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Cxdlp);
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (4, 3));
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert!(r.two_stage_motion);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm
            ],
            [8.0, 120.0, 2.0]
        );
        assert!((r.normal.pwm_percent - 80.0).abs() < 0.1);
        // Version 3 keeps whole numbers: exposure in tenths, the rest whole.
        let file = crate::creality::cxdlp(&goo, &|_| {}).unwrap();
        let (r, _) = resin_settings(&file, &base).unwrap();
        assert_eq!(r.bottom_layer_count, 4);
        assert_eq!(r.normal.exposure_s, 2.3);
        assert_eq!(r.bottom.exposure_s, 32.0);
        // One stage each way: both stages' 8 + 2 mm.
        assert_eq!(r.normal.lift_mm, 10.0);
        assert_eq!(r.normal.layer_height_um, 50.0);
        assert!(!r.two_stage_motion);
        // Makerbase files keep whole seconds too: the whole part.
        let tiny = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let (goo, _) = sliced(&tiny);
        for kind in [crate::makerbase::Kind::Mdlp, crate::makerbase::Kind::Gr1] {
            let file = crate::makerbase::makerbase(&goo, kind, &|_| {}).unwrap();
            let (r, k) = resin_settings(&file, &base).unwrap();
            assert_eq!(k, Kind::Makerbase);
            assert_eq!(r.bottom_layer_count, 4, "{kind:?}");
            assert_eq!(
                (r.bottom.exposure_s, r.normal.exposure_s),
                (31.0, 2.0),
                "{kind:?}"
            );
            assert_eq!(r.normal.layer_height_um, 50.0);
        }
        // Version 2: GR1 keeps two decimals, MDLP v2.1 every setting.
        use crate::makerbase_v2::{Kind as V2, makerbase_v2};
        for kind in [V2::Gr1V2, V2::Gr1V21, V2::MdlpV2, V2::MdlpV21] {
            let file = makerbase_v2(&goo, kind, &|_| {}).unwrap();
            let (r, k) = resin_settings(&file, &base).unwrap();
            assert_eq!(k, Kind::Makerbase);
            assert_eq!(r.bottom_layer_count, 4, "{kind:?}");
            assert_eq!(
                (r.bottom.exposure_s, r.normal.exposure_s),
                (31.5, 2.25),
                "{kind:?}"
            );
            assert_eq!(r.normal.layer_height_um, 50.0);
            // One stage each way but in MDLP v2.1: both stages' 8 + 2 mm.
            let lift = if kind == V2::MdlpV21 { 8.0 } else { 10.0 };
            assert_eq!(
                [r.normal.lift_mm, r.normal.lift_speed_mm_min],
                [lift, 120.0],
                "{kind:?}"
            );
            assert!((r.normal.pwm_percent - 80.0).abs() < 0.1, "{kind:?}");
            assert_eq!(r.two_stage_motion, kind == V2::MdlpV21, "{kind:?}");
        }
    }

    #[test]
    fn osla_longer_and_anet_files_give_back_their_settings() {
        let base = ResinProfile::default();
        let tiny = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let (goo, _) = sliced(&tiny);
        let file = crate::osla::osla(&goo, &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Osla);
        assert_eq!(r.bottom_layer_count, 4);
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert_eq!(r.normal.layer_height_um, 50.0);
        assert!(r.two_stage_motion);
        assert_eq!(
            [
                r.normal.lift_mm,
                r.normal.lift_speed_mm_min,
                r.normal.lift2_mm,
                r.normal.retract_speed_mm_min,
                r.bottom.retract2_speed_mm_min,
            ],
            [8.0, 120.0, 2.0, 300.0, 90.0]
        );
        assert!((r.normal.pwm_percent - 80.0).abs() < 0.1);

        let file = crate::longer::lgs(&goo, "lgs", &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Longer);
        assert_eq!(r.bottom_layer_count, 4);
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (31.5, 2.25));
        assert_eq!([r.normal.lift_mm, r.normal.lift_speed_mm_min], [8.0, 120.0]);
        assert_eq!(r.bottom.lift_speed_mm_min, 60.0);

        let n4 = PrinterProfile::custom("Anet N4", [1440, 2560], [50.0, 50.0], 10.0, [true, false]);
        let (goo, _) = sliced(&n4);
        let file = crate::anet::anet(&goo, "n4", "job", &|_| {}).unwrap();
        let (r, kind) = resin_settings(&file, &base).unwrap();
        assert_eq!(kind, Kind::Anet);
        assert_eq!(r.bottom_layer_count, 4);
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (32.0, 2.0));
        assert_eq!(r.normal.layer_height_um, 50.0);
        assert_eq!([r.normal.lift_mm, r.normal.lift_speed_mm_min], [8.0, 120.0]);
    }
}
