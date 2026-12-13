//! Zip-packaged print files made from a sliced GOO file: NanoDLP plates
//! (`.nanodlp`, PNG layers and JSON), NanoDLP-style `.zip` of PNG layers,
//! CWS (`.cws`: Wanhao D7 / D8, NOVA and other G-code driven printers) and
//! "zip + G-code" (`.zip`: Kelant S400, Zortrax Inkspire, Sonic XL 4K).
//!
//! **`.zip` is ambiguous.** [`crate::images::png_zip`] (our layer-image
//! zip), [`nanodlp_zip`] and [`zip_gcode`] all write `.zip` files, so the app
//! must map an explicit format choice (e.g. "Layer images (.zip)", "NanoDLP
//! (.zip)", "ZIP + G-code (.zip)") to the function, never the file ending.
//! [`ENDINGS`] lists only the endings that name one format here.
//!
//! | Function | Ending | Contents |
//! |---|---|---|
//! | [`nanodlp_zip`] | `.zip` | `N.png` layers, `preview.png` 854×480, `preview_cropping.png` 472×240 |
//! | [`nanodlp`] | `.nanodlp` | `N.png` layers, `profile.json`, `info.json`, `meta.json`, `plate.json`, `3d.png` 200×160 |
//! | [`cws`] | `.cws` | `<job>N.png` layers, `<job>.gcode`, `manifest.xml` or `slice.conf`, `preview.png` 1000², `preview_mini.png` 250² |
//! | [`zip_gcode`] | `.zip` | `N.png` layers (unpadded), `run.gcode`, `preview.png` 1000², `preview_mini.png` 250² |
//!
//! Layer images are the GOO frame as is (like [`crate::images::png_zip`]),
//! as 8-bit grey PNGs, or RGB when three screen pixels are packed into one
//! RGB pixel for mono screens driven through an RGB panel (R, G, B = three
//! neighbours along the packed axis).
//! Previews are the GOO file's 290×290 preview, fitted and centred on black.
//!
//! The G-code ([`cws`], [`zip_gcode`]) is a default NanoDLP-style
//! template (`;<Slice>`, `;<Delay>` ms, `M106` UV on/off,
//! relative `G1 Z` moves) filled with each layer's own settings from the GOO
//! file. A printer's own G-code templates ([`GcodeTemplate`], with
//! `[[name]]` placeholders) replace the parts they set;
//! arithmetic (`(…)`, `{{…}}`) and `***` blocks that return a value are
//! worked out by a calculator ([`crate::template_math`]); other code in
//! templates is not run.
//!
//! ZCODE (Uniz `.zcode`) is not written: its G-code lines must be RSA-signed
//! with a vendor key, which needs both that key and an RSA implementation.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;
use rs_core::GcodeTemplate;
use rs_mesh::zip::{ZipArchive, ZipWriter};

use crate::goo::v3::{BIG_PREVIEW_SIDE, GooV3File, rgb565_to_rgb};
use crate::images::{layer_pixels, layer_pngs};
use crate::{FormatError, Result};

/// Endings that name exactly one format here (see the module notes for
/// the `.zip` formats).
pub const ENDINGS: &[&str] = &["cws", "jxs", "nanodlp", "uvj", "vdt"];

/// zlib level for layer images: fast, they are mostly long runs.
const LAYER_LEVEL: u8 = 1;
const PREVIEW_LEVEL: u8 = 6;
/// Speed used for a move whose speed the file leaves at 0 (mm/min).
const FALLBACK_SPEED_MM_MIN: f64 = 60.0;
/// How far the end of the G-code raises the plate (less if the printer is
/// not that tall).
const FINAL_LIFT_MM: f64 = 40.0;

pub(crate) fn zip_err(e: impl std::fmt::Display) -> FormatError {
    FormatError::Io(e.to_string())
}

/// How layer images are numbered: the first layer is `first`; numbers are
/// zero-padded to `min_digits` or the digits of the layer count, whichever
/// is more (`min_digits` 0: no padding). The default (0, 1) is the usual one:
/// `0` … `n−1` padded to the digits of `n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbering {
    pub first: u32,
    pub min_digits: u32,
}

impl Default for Numbering {
    fn default() -> Self {
        Self {
            first: 0,
            min_digits: 1,
        }
    }
}

impl Numbering {
    /// The number of layer `i` of `count`.
    pub fn number(&self, i: usize, count: usize) -> String {
        let n = i + self.first as usize;
        if self.min_digits == 0 {
            return n.to_string();
        }
        let width = (self.min_digits as usize).max(count.to_string().len());
        format!("{n:0width$}")
    }
}

/// What a `.cws` file holds besides the layers, G-code and previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CwsVariant {
    /// `manifest.xml` listing the slices and the G-code (most CWS printers).
    Manifest,
    /// `slice.conf` with the screen and exposure settings instead.
    SliceConf,
    /// `slice.conf`; each RGB pixel carries three horizontally adjacent
    /// screen pixels (the screen width must be a multiple of 3).
    SliceConfMonoWidth,
    /// `slice.conf`; each RGB pixel carries three vertically adjacent
    /// screen pixels (the screen height must be a multiple of 3).
    SliceConfMonoHeight,
}

impl CwsVariant {
    fn pack(self) -> Pack {
        match self {
            Self::Manifest | Self::SliceConf => Pack::Grey,
            Self::SliceConfMonoWidth => Pack::MonoWidth,
            Self::SliceConfMonoHeight => Pack::MonoHeight,
        }
    }
}

/// A NanoDLP-style zip: one PNG per layer and two previews.
pub fn nanodlp_zip(
    goo: &GooV3File,
    numbering: Numbering,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let n = goo.layers.len();
    let mut z = ZipWriter::new();
    z.add("preview.png", &preview_png(goo, 854, 480), false)
        .map_err(zip_err)?;
    z.add("preview_cropping.png", &preview_png(goo, 472, 240), false)
        .map_err(zip_err)?;
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        z.add(&format!("{}.png", numbering.number(i, n)), png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// A NanoDLP plate (`.nanodlp`): one PNG per layer, the resin profile,
/// per-layer areas, plate and program details as JSON, and a preview.
/// With `mono_width`, three horizontally adjacent pixels share one RGB
/// pixel (the screen width must be a multiple of 3). `job` names the plate.
pub fn nanodlp(
    goo: &GooV3File,
    job: &str,
    mono_width: bool,
    numbering: Numbering,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let pack = if mono_width {
        Pack::MonoWidth
    } else {
        Pack::Grey
    };
    let images = layer_images(goo, pack, progress)?;
    let n = images.len();
    let mut z = ZipWriter::new();
    let (profile, info, plate) = nanodlp_json(goo, job, &images);
    for (name, json) in [
        ("profile.json", profile),
        ("info.json", info),
        ("meta.json", nanodlp_meta(goo)),
        ("plate.json", plate),
    ] {
        z.add(name, json.text().as_bytes(), true).map_err(zip_err)?;
    }
    z.add("3d.png", &preview_png(goo, 200, 160), false)
        .map_err(zip_err)?;
    for (i, image) in images.iter().enumerate() {
        z.add(
            &format!("{}.png", numbering.number(i, n)),
            &image.png,
            false,
        )
        .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// A CWS archive. `job` (letters, digits, `_` and `-` kept) prefixes the
/// layer images and names the G-code.
pub fn cws(
    goo: &GooV3File,
    job: &str,
    variant: CwsVariant,
    numbering: Numbering,
    template: &GcodeTemplate,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let prefix = job_name(job);
    let n = goo.layers.len();
    let pngs: Vec<Vec<u8>> = match variant.pack() {
        Pack::Grey => layer_pngs(goo, progress)?,
        pack => layer_images(goo, pack, progress)?
            .into_iter()
            .map(|l| l.png)
            .collect(),
    };
    let names: Vec<String> = (0..n)
        .map(|i| format!("{prefix}{}.png", numbering.number(i, n)))
        .collect();
    let mut z = ZipWriter::new();
    z.add(
        &format!("{prefix}.gcode"),
        gcode(goo, numbering.first, template).as_bytes(),
        true,
    )
    .map_err(zip_err)?;
    match variant {
        CwsVariant::Manifest => z.add("manifest.xml", manifest(&prefix, &names).as_bytes(), true),
        _ => z.add("slice.conf", slice_conf(goo).as_bytes(), true),
    }
    .map_err(zip_err)?;
    z.add("preview.png", &preview_png(goo, 1000, 1000), false)
        .map_err(zip_err)?;
    z.add("preview_mini.png", &preview_png(goo, 250, 250), false)
        .map_err(zip_err)?;
    for (name, png) in names.iter().zip(&pngs) {
        z.add(name, png, false).map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// A Wanhao D8 `.wh` zip: the CWS G-code as `wd8w.gcode`, one grey PNG
/// per layer named by its number (at least four digits, from
/// `numbering.first`), and a 600 × 600 `preview.png`.
pub fn wh(
    goo: &GooV3File,
    numbering: Numbering,
    template: &GcodeTemplate,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let numbering = Numbering {
        min_digits: numbering.min_digits.max(4),
        ..numbering
    };
    let n = goo.layers.len();
    let pngs = layer_pngs(goo, progress)?;
    let mut z = ZipWriter::new();
    z.add(
        "wd8w.gcode",
        gcode(goo, numbering.first, template).as_bytes(),
        true,
    )
    .map_err(zip_err)?;
    z.add("preview.png", &preview_png(goo, 600, 600), false)
        .map_err(zip_err)?;
    for (i, png) in pngs.iter().enumerate() {
        z.add(&format!("{}.png", numbering.number(i, n)), png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// A vendor-neutral `.uvj` zip: `config.json` (the print's settings, then
/// each layer's own), `preview/tiny.png` 400 × 400, `preview/huge.png`
/// 800 × 480, and one grey PNG per layer, `slice/00000000.png` on.
/// Times are seconds, heights mm, speeds mm/min.
pub fn uvj(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let n = |v: f32| Json::Num(dec(v));
    #[allow(clippy::too_many_arguments)]
    let stage = |before: f32,
                 off: f32,
                 on: f32,
                 pwm: u16,
                 after: f32,
                 lift: [f32; 4],
                 after_lift: f32,
                 retract: [f32; 4]| {
        vec![
            ("WaitTimeBeforeCure", n(before)),
            ("LightOffTime", n(off)),
            ("LightOnTime", n(on)),
            ("LightPWM", Json::Num(f64::from(pwm.min(255)))),
            ("WaitTimeAfterCure", n(after)),
            ("LiftHeight", n(lift[0])),
            ("LiftSpeed", n(lift[1])),
            ("LiftHeight2", n(lift[2])),
            ("LiftSpeed2", n(lift[3])),
            ("WaitTimeAfterLift", n(after_lift)),
            ("RetractHeight", n(retract[0])),
            ("RetractSpeed", n(retract[1])),
            ("RetractHeight2", n(retract[2])),
            ("RetractSpeed2", n(retract[3])),
        ]
    };
    let normal = stage(
        p.wait_after_retract_s,
        p.light_off_delay_s,
        p.exposure_s,
        p.pwm,
        p.wait_before_lift_s,
        [
            p.lift_mm,
            p.lift_speed_mm_min,
            p.lift2_mm,
            p.lift2_speed_mm_min,
        ],
        p.wait_after_lift_s,
        [
            p.retract_mm,
            p.retract_speed_mm_min,
            p.retract2_mm,
            p.retract2_speed_mm_min,
        ],
    );
    let mut bottom = stage(
        p.bottom_wait_after_retract_s,
        p.light_off_delay_s,
        p.bottom_exposure_s,
        p.bottom_pwm,
        p.bottom_wait_before_lift_s,
        [
            p.bottom_lift_mm,
            p.bottom_lift_speed_mm_min,
            p.bottom_lift2_mm,
            p.bottom_lift2_speed_mm_min,
        ],
        p.bottom_wait_after_lift_s,
        [
            p.bottom_retract_mm,
            p.bottom_retract_speed_mm_min,
            p.bottom_retract2_mm,
            p.bottom_retract2_speed_mm_min,
        ],
    );
    bottom.push(("Count", Json::Num(f64::from(p.bottom_layers))));
    let layers = goo
        .layers
        .iter()
        .map(|l| {
            let d = &l.def;
            Json::Obj(vec![
                ("Z", n(d.z_mm)),
                (
                    "Exposure",
                    Json::Obj(stage(
                        d.wait_after_retract_s,
                        d.light_off_delay_s,
                        d.exposure_s,
                        d.pwm,
                        d.wait_before_lift_s,
                        [
                            d.lift_mm,
                            d.lift_speed_mm_min,
                            d.lift2_mm,
                            d.lift2_speed_mm_min,
                        ],
                        d.wait_after_lift_s,
                        [
                            d.retract_mm,
                            d.retract_speed_mm_min,
                            d.retract2_mm,
                            d.retract2_speed_mm_min,
                        ],
                    )),
                ),
            ])
        })
        .collect();
    let config = Json::Obj(vec![
        (
            "Properties",
            Json::Obj(vec![
                (
                    "Size",
                    Json::Obj(vec![
                        ("X", Json::Num(f64::from(p.resolution_x))),
                        ("Y", Json::Num(f64::from(p.resolution_y))),
                        (
                            "Millimeter",
                            Json::Obj(vec![("X", n(p.platform_x_mm)), ("Y", n(p.platform_y_mm))]),
                        ),
                        ("Layers", Json::Num(goo.layers.len() as f64)),
                        ("LayerHeight", n(p.layer_thickness_mm)),
                    ]),
                ),
                ("Exposure", Json::Obj(normal)),
                ("Bottom", Json::Obj(bottom)),
                ("Vendor", Json::Obj(Vec::new())),
                (
                    "AntiAliasLevel",
                    Json::Num(f64::from(goo.header.anti_aliasing_level.clamp(1, 16))),
                ),
            ]),
        ),
        ("Layers", Json::Arr(layers)),
    ]);
    let mut z = ZipWriter::new();
    z.add("config.json", config.text().as_bytes(), true)
        .map_err(zip_err)?;
    z.add("preview/tiny.png", &preview_png(goo, 400, 400), false)
        .map_err(zip_err)?;
    z.add("preview/huge.png", &preview_png(goo, 800, 480), false)
        .map_err(zip_err)?;
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        z.add(&format!("slice/{i:08}.png"), png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// The GOO file's time as `YYYY-MM-DD HH:MM:SSZ`, if it reads as one.
pub(crate) fn when(goo: &GooV3File) -> String {
    let t = goo.header.file_time.text();
    let t = t.trim();
    if t.len() >= 19 && file_time_epoch_s(goo).is_some() {
        format!("{}Z", t[..19].replace('T', " "))
    } else {
        String::new()
    }
}

/// A Voxeldance Tango `.vdt` zip: `manifest.json` (machine, print
/// settings in seconds, mm and mm/min, statistics, and each layer's own
/// settings), ten previews (`Preview_FLT.png`, `Preview_FLT_48.png`, … for
/// the Top, Right, Left and Front views, 200 × 200 and 48 × 48) and one
/// grey PNG per layer from `0.png`.
pub fn vdt(goo: &GooV3File, job: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    use Json::{Arr, Bool, Num, Obj};
    let p = &goo.params;
    let n = |v: f32| Num(dec(v));
    let s = |v: String| Json::str(v);
    let ml = f64::from(p.volume_mm3) / 1000.0;
    let layers = goo
        .layers
        .iter()
        .map(|l| {
            let d = &l.def;
            Obj(vec![
                ("height", n(d.z_mm)),
                ("light_off_delay", n(d.light_off_delay_s)),
                ("wait_time_before_cure", n(d.wait_after_retract_s)),
                ("exposure_time", n(d.exposure_s)),
                ("wait_time_after_cure", n(d.wait_before_lift_s)),
                ("lift_distance", n(d.lift_mm)),
                ("lift_speed", n(d.lift_speed_mm_min)),
                ("lift_distance2", n(d.lift2_mm)),
                ("lift_speed2", n(d.lift2_speed_mm_min)),
                ("wait_time_after_lift", n(d.wait_after_lift_s)),
                ("retract_speed", n(d.retract_speed_mm_min)),
                ("retract_distance2", n(d.retract2_mm)),
                ("retract_speed2", n(d.retract2_speed_mm_min)),
                ("light_pwm", Num(f64::from(d.pwm.min(255)))),
            ])
        })
        .collect();
    let manifest = Obj(vec![
        ("application_name", Json::str("OffGrid Slicer")),
        ("application_version", Json::str(env!("CARGO_PKG_VERSION"))),
        ("create_datetime", s(when(goo))),
        ("file_version", Num(1.0)),
        ("project_name", s(job_name(job))),
        (
            "machine",
            Obj(vec![
                ("name", s(goo.header.printer_name.text().trim().into())),
                ("type", Json::str("Default")),
                ("lcd_width", n(p.platform_x_mm)),
                ("lcd_height", n(p.platform_y_mm)),
                ("z_height", n(p.platform_z_mm)),
                ("resolution_x", Num(f64::from(p.resolution_x))),
                ("resolution_y", Num(f64::from(p.resolution_y))),
                ("x_mirror", Bool(p.mirror_x != 0)),
                ("y_mirror", Bool(p.mirror_y != 0)),
                ("notes", Json::str("")),
            ]),
        ),
        (
            "advanced_parameters",
            Obj(vec![
                (
                    "antialasing_level",
                    Num(f64::from(goo.header.anti_aliasing_level.clamp(1, 16))),
                ),
                ("grey_level", Num(0.0)),
                ("image_blur_level", Num(f64::from(goo.header.blur_level))),
                ("bottom_light_pwm", Num(f64::from(p.bottom_pwm.min(255)))),
                ("light_pwm", Num(f64::from(p.pwm.min(255)))),
                ("beam_compensation", Num(0.0)),
            ]),
        ),
        (
            "resin",
            Obj(vec![
                ("name", s(goo.header.profile_name.text().trim().into())),
                ("cost", n(p.price)),
                ("density", Num(RESIN_G_PER_ML)),
                ("notes", Json::str("")),
            ]),
        ),
        (
            "print",
            Obj(vec![
                ("layer_thickness", n(p.layer_thickness_mm)),
                ("bottom_layers", Num(f64::from(p.bottom_layers))),
                ("transition_layer", Num(f64::from(p.transition_layers))),
                ("bottom_light_off_delay", n(p.light_off_delay_s)),
                ("light_off_delay", n(p.light_off_delay_s)),
                (
                    "bottom_wait_time_before_cure",
                    n(p.bottom_wait_after_retract_s),
                ),
                ("wait_time_before_cure", n(p.wait_after_retract_s)),
                ("bottom_exposure_time", n(p.bottom_exposure_s)),
                ("exposure_time", n(p.exposure_s)),
                (
                    "bottom_wait_time_after_cure",
                    n(p.bottom_wait_before_lift_s),
                ),
                ("wait_time_after_cure", n(p.wait_before_lift_s)),
                ("bottom_lift_distance", n(p.bottom_lift_mm)),
                ("bottom_lift_speed", n(p.bottom_lift_speed_mm_min)),
                ("lift_distance", n(p.lift_mm)),
                ("lift_speed", n(p.lift_speed_mm_min)),
                ("bottom_lift_distance2", n(p.bottom_lift2_mm)),
                ("bottom_lift_speed2", n(p.bottom_lift2_speed_mm_min)),
                ("lift_distance2", n(p.lift2_mm)),
                ("lift_speed2", n(p.lift2_speed_mm_min)),
                ("bottom_wait_time_after_lift", n(p.bottom_wait_after_lift_s)),
                ("wait_time_after_lift", n(p.wait_after_lift_s)),
                ("bottom_retract_speed", n(p.bottom_retract_speed_mm_min)),
                ("retract_speed", n(p.retract_speed_mm_min)),
                ("bottom_retract_distance2", n(p.bottom_retract2_mm)),
                ("bottom_retract_speed2", n(p.bottom_retract2_speed_mm_min)),
                ("retract_distance2", n(p.retract2_mm)),
                ("retract_speed2", n(p.retract2_speed_mm_min)),
            ]),
        ),
        (
            "print_statistics",
            Obj(vec![
                ("price", n(p.price)),
                ("price_currency", Json::str(currency_sign(goo))),
                ("estimated_time", Num(f64::from(p.print_time_s))),
                ("volume", Num((ml * 1000.0).round() / 1000.0)),
                (
                    "weight",
                    Num((ml * RESIN_G_PER_ML * 1000.0).round() / 1000.0),
                ),
            ]),
        ),
        ("layers", Arr(layers)),
    ]);
    let mut z = ZipWriter::new();
    z.add("manifest.json", manifest.text().as_bytes(), true)
        .map_err(zip_err)?;
    let big = preview_png(goo, 200, 200);
    let small = preview_png(goo, 48, 48);
    for view in ["FLT", "Top", "Right", "Left", "Front"] {
        z.add(&format!("Preview_{view}.png"), &big, false)
            .map_err(zip_err)?;
        z.add(&format!("Preview_{view}_48.png"), &small, false)
            .map_err(zip_err)?;
    }
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        z.add(&format!("{i}.png"), png, false).map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// The currency sign the GOO file carries, else "€".
pub(crate) fn currency_sign(goo: &GooV3File) -> String {
    let c = goo.params.currency.text();
    let c = c.trim();
    if c.is_empty() { "€".into() } else { c.into() }
}

/// The Uniformation GKone's screen; JXS files are made for it alone.
pub const GKONE_SCREEN: [u16; 2] = [4920, 2880];

/// A Uniformation GKone `.jxs` zip:
///
/// * `00000.png`, `00001.png`, …: each layer with three neighbouring
///   pixels of a row packed into one RGB pixel (the screen's subpixels).
/// * `config.ini`: `Key=Value` lines with the job and its settings
///   (exposures in ms, lifts in mm and mm/min, the waits before cure).
/// * `control.json`: print time, layer count, resin used and the
///   `action_list` the printer runs: G-code lines (relative moves), delays
///   (ms) and the layer images to show. A move is followed by a delay for
///   its own travel time plus 0.75 s, since the printer does not wait for
///   moves on its own.
pub fn jxs(goo: &GooV3File, job: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    if [p.resolution_x, p.resolution_y] != GKONE_SCREEN {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "resolution",
            detail: format!(
                "JXS files are for the Uniformation GKone's {} × {} screen; this file is {} × {}",
                GKONE_SCREEN[0], GKONE_SCREEN[1], p.resolution_x, p.resolution_y
            ),
        });
    }
    jxs_zip(goo, job, progress)
}

fn jxs_zip(goo: &GooV3File, job: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let images = layer_images(goo, Pack::MonoWidth, progress)?;
    let (actions, footer) = jxs_actions(goo);
    let p = &goo.params;
    let ml = f64::from(p.volume_mm3) / 1000.0;
    let n = goo.layers.len();
    let f = |v: f32| num(dec(v));
    // Two lift stages, each back down as far as it went, at one speed.
    let [stage1, stage2] = p.paired();
    let mut ini = String::new();
    for (k, v) in [
        ("Action", "print".to_string()),
        ("FirstLayerTime", ms(p.bottom_exposure_s).to_string()),
        ("LayerTime", ms(p.exposure_s).to_string()),
        ("NumFade", p.transition_layers.to_string()),
        ("NumLayers", n.to_string()),
        ("UsedMaterial", num(ml)),
        ("layerHeight", f(p.layer_thickness_mm)),
        ("nJobName", job.trim().to_string()),
        ("NumBottomLayers", p.bottom_layers.to_string()),
        ("LiftDistance1", f(stage1.mm)),
        ("LiftFeedrate1", f(stage1.up_mm_min)),
        ("LiftDistance2", f(stage2.mm.max(0.0))),
        ("LiftFeedrate2", f(stage2.up_mm_min.max(0.0))),
        ("BottomLiftFeedrate", f(p.bottom_paired()[0].up_mm_min)),
        ("RetractFeedrate", f(p.shared_retract_speed_mm_min())),
        (
            "ZMoveTimeCompensation",
            ms(p.wait_after_retract_s).to_string(),
        ),
        (
            "ZMoveTimeCompensationBottom",
            ms(p.bottom_wait_after_retract_s).to_string(),
        ),
        ("OnLightCode", "M106 S255".into()),
        ("OffLightCode", "M106 S0".into()),
        ("GcodeHeader", "G21|G91|M17|M106 S0".into()),
        ("GcodeFooter", footer),
        (
            "ApplicationName",
            format!("OffGrid Slicer {}", env!("CARGO_PKG_VERSION")),
        ),
    ] {
        let _ = writeln!(ini, "{k}={}", v.replace(['\r', '\n'], " "));
    }
    let control = Json::Obj(vec![
        ("total_time", Json::Num(f64::from(p.print_time_s))),
        ("total_slices", Json::Num(n as f64)),
        ("used_material", Json::Num((ml * 1000.0).round() / 1000.0)),
        ("action_list", Json::Arr(actions)),
    ]);
    let mut z = ZipWriter::new();
    for (i, l) in images.iter().enumerate() {
        z.add(&format!("{i:05}.png"), &l.png, false)
            .map_err(zip_err)?;
    }
    z.add("config.ini", ini.as_bytes(), true).map_err(zip_err)?;
    z.add("control.json", control.text().as_bytes(), true)
        .map_err(zip_err)?;
    z.finish().map_err(zip_err)
}

/// The GKone's action list, and its last move (the config's footer).
fn jxs_actions(goo: &GooV3File) -> (Vec<Json>, String) {
    let p = &goo.params;
    let mut acts = Vec::new();
    let mut last_move = String::new();
    let pair = |kind: &str, v: Json| Json::Arr(vec![Json::str(kind), v]);
    let gcode = |acts: &mut Vec<Json>, line: String| acts.push(pair("gcode", Json::Str(line)));
    let delay = |acts: &mut Vec<Json>, ms: u64| {
        if ms > 0 {
            acts.push(pair("delay", Json::Num(ms as f64)));
        }
    };
    // Moves as (relative distance, speed mm/min); then the wait for them.
    let mut moves = |acts: &mut Vec<Json>, list: &[(f64, f64)]| {
        let mut seconds = 0.0;
        for &(d, speed) in list {
            if d == 0.0 || speed <= 0.0 {
                continue;
            }
            let line = format!("G0 Z{} F{}", num(d), num(speed));
            gcode(acts, line.clone());
            last_move = line;
            seconds += d.abs() / (speed / 60.0);
        }
        if seconds > 0.0 {
            delay(acts, ((seconds + 0.75) * 1000.0).round() as u64);
        }
    };
    for line in ["G21", "G91", "M106 S0", "M17", "G28 Z0"] {
        gcode(&mut acts, line.into());
    }
    let mut last_z = 0.0;
    for (i, l) in goo.layers.iter().enumerate() {
        let d = &l.def;
        let z = dec(d.z_mm);
        acts.push(pair("layerno", Json::Num((i + 1) as f64)));
        acts.push(pair("slice", Json::str(format!("{{PWD}}/{i:05}.png"))));
        // The GKone moves relative to where it is.
        let m = lift_plan(d, last_z);
        let relative = |list: &[ZMove], from: f64| {
            let mut at = from;
            list.iter()
                .map(|v| {
                    let step = (v.z - at, v.speed);
                    at = v.z;
                    step
                })
                .collect::<Vec<_>>()
        };
        moves(&mut acts, &relative(&m.up, last_z));
        if m.lifted {
            delay(&mut acts, ms(d.wait_after_lift_s));
            let top = m.up.last().map_or(last_z, |v| v.z);
            moves(&mut acts, &relative(&m.down, top));
        }
        delay(&mut acts, ms(d.wait_after_retract_s));
        if d.exposure_s > 0.0 && d.pwm > 0 {
            gcode(&mut acts, format!("M106 S{}", d.pwm.min(255)));
            delay(&mut acts, ms(d.exposure_s));
            gcode(&mut acts, "M106 S0".into());
        }
        delay(&mut acts, ms(d.wait_before_lift_s));
        last_z = z;
    }
    // Lift clear of the resin and up to the top, then motors off.
    gcode(&mut acts, "M106 S0".into());
    let machine = dec(p.platform_z_mm);
    let last_lift = goo
        .layers
        .last()
        .map_or(0.0, |l| dec(l.def.lift_mm))
        .max(4.0);
    let clear = last_lift.min((machine - last_z).max(0.0));
    let up = dec(p.lift_speed_mm_min);
    moves(&mut acts, &[(clear, up)]);
    moves(&mut acts, &[((machine - last_z - clear).max(0.0), up)]);
    gcode(&mut acts, "M18".into());
    (acts, last_move)
}

/// A Voxeldance Additive zip: grey PNG layers `0001.png` on and
/// `{job}.xml`, which gives the screen (resolution as `W*HP`, pixel size
/// in µm, size in mm), the layer height and each layer's Z and image.
pub fn vda(goo: &GooV3File, job: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    let name = job_name(job);
    let um = |mm: f32, px: u16| num(dec(mm) / f64::from(px.max(1)) * 1000.0);
    let first = goo.layers.first().map_or(0.0, |l| dec(l.def.z_mm));
    let last = goo.layers.last().map_or(0.0, |l| dec(l.def.z_mm));
    let file = |i: usize| format!("{:04}.png", i + 1);
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root>\n");
    let _ = write!(
        x,
        "  <FileInfo>\n    <Version>\n      <Major>1</Major>\n      <Minor>2</Minor>\n    </Version>\n    \
         <Written>\n      <By ApplicationName=\"OffGrid Slicer\" ApplicationVersion=\"{}\" />\n      \
         <When>{}</When>\n    </Written>\n  </FileInfo>\n",
        env!("CARGO_PKG_VERSION"),
        xml_text(&when(goo))
    );
    let _ = write!(
        x,
        "  <Slices>\n    <Count>1</Count>\n    <thickness>{}</thickness>\n    \
         <startHeight>{}</startHeight>\n    <endHeight>{}</endHeight>\n    \
         <layersCount>{}</layersCount>\n  </Slices>\n",
        num(dec(p.layer_thickness_mm)),
        num(first),
        num(last),
        goo.layers.len()
    );
    let _ = write!(
        x,
        "  <Machines>\n    <FileType>ZIP File</FileType>\n    <Resolution>{}*{}P</Resolution>\n    \
         <PixelXSize>{}um</PixelXSize>\n    <PixelYSize>{}um</PixelYSize>\n    \
         <Anti-Aliasing>{}</Anti-Aliasing>\n    <XLength>{}</XLength>\n    <YWidth>{}</YWidth>\n    \
         <ZHeight>{}</ZHeight>\n  </Machines>\n  <Layers>\n",
        p.resolution_x,
        p.resolution_y,
        um(p.platform_x_mm, p.resolution_x),
        um(p.platform_y_mm, p.resolution_y),
        goo.header.anti_aliasing_level.clamp(1, 16),
        num(dec(p.platform_x_mm)),
        num(dec(p.platform_y_mm)),
        num(dec(p.platform_z_mm))
    );
    for (i, l) in goo.layers.iter().enumerate() {
        let _ = write!(
            x,
            "    <VDALayer>\n      <Index>{i}</Index>\n      <zvalue>{}</zvalue>\n      \
             <filename>{}</filename>\n    </VDALayer>\n",
            num(dec(l.def.z_mm)),
            file(i)
        );
    }
    x.push_str("  </Layers>\n</root>\n");
    let mut z = ZipWriter::new();
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        z.add(&file(i), png, false).map_err(zip_err)?;
    }
    z.add(&format!("{name}.xml"), x.as_bytes(), true)
        .map_err(zip_err)?;
    z.finish().map_err(zip_err)
}

/// Text for XML: `&`, `<`, `>` and `"` escaped.
pub(crate) fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Resin density for weights from volumes, g/ml, where a file wants both.
pub(crate) const RESIN_G_PER_ML: f64 = 1.2;

/// A Klipper resin-printer zip: an empty `.klipper` marker, `{name}.gcode`,
/// `preview.png` (32 × 32) and `preview_cropping.png` (400 × 300), and one
/// grey PNG per layer, `1.png` on.
///
/// The G-code starts with `;Key:Value` settings, then `MSLA_DISPLAY_VALIDATE`,
/// `SET_PRINT_STATS_INFO` and `PRINT_START` (the printer's macros set up
/// the rest); each layer reports itself (`BEFORE_LAYER_CHANGE` with its
/// height, lit pixels, bounds, area and volume), shows its image
/// (`M1451 F"n.png"`), lifts and retracts in up to two stages each
/// (`G1 Z… F…` mm/min, absolute, `M400` to finish), waits, exposes with
/// `M1400 S{power} P{ms}` and reports the resin it used; `PRINT_END` closes.
pub fn klipper(goo: &GooV3File, job: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let images = layer_images(goo, Pack::Grey, progress)?;
    let name = job_name(job);
    let mut z = ZipWriter::new();
    z.add(".klipper", b"", false).map_err(zip_err)?;
    z.add(
        &format!("{name}.gcode"),
        klipper_gcode(goo, &name, &images).as_bytes(),
        true,
    )
    .map_err(zip_err)?;
    z.add("preview.png", &preview_png(goo, 32, 32), false)
        .map_err(zip_err)?;
    z.add("preview_cropping.png", &preview_png(goo, 400, 300), false)
        .map_err(zip_err)?;
    for (i, l) in images.iter().enumerate() {
        z.add(&format!("{}.png", i + 1), &l.png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

fn klipper_gcode(goo: &GooV3File, name: &str, images: &[LayerImage]) -> String {
    let p = &goo.params;
    let n = goo.layers.len();
    let px = [
        dec(p.platform_x_mm) / f64::from(p.resolution_x.max(1)),
        dec(p.platform_y_mm) / f64::from(p.resolution_y.max(1)),
    ];
    let pixel_area = px[0] * px[1];
    let thick = thicknesses(goo);
    let ml = f64::from(p.volume_mm3) / 1000.0;
    let mm_box = |b: Option<[usize; 4]>| {
        let [x, y, w, h] = b.map_or([0.0; 4], |[x0, y0, x1, y1]| {
            [x0, y0, x1 + 1 - x0, y1 + 1 - y0].map(|v| v as f64)
        });
        format!(
            "{},{},{},{}",
            num(x * px[0]),
            num(y * px[1]),
            num(w * px[0]),
            num(h * px[1])
        )
    };
    let all = images.iter().filter_map(|l| l.bounds).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    let top = dec(goo.layers[n - 1].def.z_mm);
    let solid: f64 = images
        .iter()
        .zip(&thick)
        .map(|(l, t)| l.lit * pixel_area * t)
        .sum();
    let mut g = String::new();
    let _ = writeln!(
        g,
        "; generated by OffGrid Slicer {}",
        env!("CARGO_PKG_VERSION")
    );
    let f = |v: f32| num(dec(v));
    let pairs: Vec<(&str, String)> = vec![
        ("FileName", format!("{name}.gcode")),
        (
            "MachineName",
            goo.header.printer_name.text().trim().to_string(),
        ),
        ("PrintTime", p.print_time_s.to_string()),
        ("Volume", num(solid)),
        (
            "MaterialName",
            goo.header.profile_name.text().trim().to_string(),
        ),
        ("MaterialGrams", num(ml * RESIN_G_PER_ML)),
        ("MaterialMl", num(ml)),
        ("Price", f(p.price)),
        ("LayerHeight", f(p.layer_thickness_mm)),
        ("ResolutionX", p.resolution_x.to_string()),
        ("ResolutionY", p.resolution_y.to_string()),
        ("MachineX", f(p.platform_x_mm)),
        ("DisplayHeight", f(p.platform_y_mm)),
        ("MachineZ", f(p.platform_z_mm)),
        (
            "Mirror",
            (u8::from(p.mirror_x != 0) | (u8::from(p.mirror_y != 0) << 1)).to_string(),
        ),
        ("LayerCount", n.to_string()),
        ("BottomLayerCount", p.bottom_layers.to_string()),
        ("TransitionLayerCount", p.transition_layers.to_string()),
        ("BottomWaitTimeBeforeCure", f(p.bottom_wait_after_retract_s)),
        ("WaitTimeBeforeCure", f(p.wait_after_retract_s)),
        ("BottomExposureTime", f(p.bottom_exposure_s)),
        ("ExposureTime", f(p.exposure_s)),
        ("BottomWaitTimeAfterCure", f(p.bottom_wait_before_lift_s)),
        ("WaitTimeAfterCure", f(p.wait_before_lift_s)),
        ("BottomLiftHeight", f(p.bottom_lift_mm)),
        ("BottomLiftSpeed", f(p.bottom_lift_speed_mm_min)),
        ("BottomLiftHeight2", f(p.bottom_lift2_mm)),
        ("BottomLiftSpeed2", f(p.bottom_lift2_speed_mm_min)),
        ("BottomRetractSpeed", f(p.bottom_retract_speed_mm_min)),
        ("BottomRetractHeight2", f(p.bottom_retract2_mm)),
        ("BottomRetractSpeed2", f(p.bottom_retract2_speed_mm_min)),
        ("LiftHeight", f(p.lift_mm)),
        ("LiftSpeed", f(p.lift_speed_mm_min)),
        ("LiftHeight2", f(p.lift2_mm)),
        ("LiftSpeed2", f(p.lift2_speed_mm_min)),
        ("RetractSpeed", f(p.retract_speed_mm_min)),
        ("RetractHeight2", f(p.retract2_mm)),
        ("RetractSpeed2", f(p.retract2_speed_mm_min)),
        ("BottomWaitTimeAfterLift", f(p.bottom_wait_after_lift_s)),
        ("WaitTimeAfterLift", f(p.wait_after_lift_s)),
        ("BottomLightPWM", p.bottom_pwm.min(255).to_string()),
        ("LightPWM", p.pwm.min(255).to_string()),
        (
            "AntiAliasing",
            goo.header.anti_aliasing_level.max(1).to_string(),
        ),
    ];
    for (k, v) in pairs {
        let _ = writeln!(g, ";{k}:{v}");
    }
    g.push('\n');
    let _ = writeln!(
        g,
        "MSLA_DISPLAY_VALIDATE RESOLUTION={},{} PIXEL={},{}",
        p.resolution_x,
        p.resolution_y,
        num(px[0]),
        num(px[1])
    );
    let _ = writeln!(
        g,
        "SET_PRINT_STATS_INFO TOTAL_LAYER={n} LAYER=1 MATERIAL_TOTAL={}",
        num(ml)
    );
    let _ = writeln!(
        g,
        "PRINT_START LAYERS={n} HEIGHT={} BOUNDS={} VOLUME={} MATERIALML={}",
        num(top),
        mm_box(all),
        num(solid),
        num(ml)
    );
    g.push('\n');

    let total_min = f64::from(p.print_time_s) / 60.0;
    let mut last_z = 0.0;
    for (i, (l, img)) in goo.layers.iter().zip(images).enumerate() {
        let d = &l.def;
        let z = dec(d.z_mm);
        let area = img.lit * pixel_area;
        let volume = area * thick[i];
        let _ = writeln!(g, ";LAYER_START:{i}\n;PositionZ:{}mm", num(z));
        let _ = writeln!(g, "SET_PRINT_STATS_INFO CURRENT_LAYER={}", i + 1);
        let _ = writeln!(
            g,
            "BEFORE_LAYER_CHANGE LAYER={} HEIGHT={} PIXELS={} BOUNDS={} AREA={} VOLUME={} MATERIALML={}",
            i + 1,
            num(z),
            img.lit.round(),
            mm_box(img.bounds),
            num(area),
            num(volume),
            num(volume / 1000.0)
        );
        let done = i as f64 / n as f64;
        let _ = writeln!(
            g,
            "M73 P{} R{}",
            num((done * 10_000.0).round() / 100.0),
            num((total_min * (1.0 - done) * 100.0).round() / 100.0)
        );
        if d.pause != 0 {
            g.push_str("M25\n");
        }
        let _ = writeln!(g, "M1451 F\"{}.png\"", i + 1);
        let m = lift_plan(d, last_z);
        let line = |g: &mut String, v: &ZMove| {
            let _ = write!(g, "G1 Z{} F{}", num(v.z), num(v.speed));
            if !v.what.is_empty() {
                let _ = write!(g, ";{}", v.what);
            }
            g.push('\n');
        };
        for v in &m.up {
            line(&mut g, v);
        }
        if !m.up.is_empty() {
            g.push_str("M400\n");
        }
        if m.lifted {
            if d.wait_after_lift_s > 0.0 {
                let _ = writeln!(g, "G4 P{};Wait after lift", ms(d.wait_after_lift_s));
            }
            for v in &m.down {
                line(&mut g, v);
            }
            g.push_str("M400\n");
        }
        let _ = writeln!(g, "G4 P{};Wait before cure", ms(d.wait_after_retract_s));
        if d.exposure_s > 0.0 && d.pwm > 0 {
            let _ = writeln!(
                g,
                "M1400 S{} P{};Exposure for {}s",
                d.pwm.min(255),
                ms(d.exposure_s),
                num(dec(d.exposure_s))
            );
        }
        if d.wait_before_lift_s > 0.0 {
            let _ = writeln!(g, "G4 P{};Wait after cure", ms(d.wait_before_lift_s));
        }
        let _ = writeln!(
            g,
            "SET_PRINT_STATS_INFO CONSUME_MATERIAL={}",
            num(volume / 1000.0)
        );
        g.push_str("AFTER_LAYER_CHANGE\n;LAYER_END\n\n");
        last_z = z;
    }
    g.push_str("PRINT_END\n\n");
    let _ = writeln!(g, "; total layers count = {n}");
    let _ = writeln!(g, "; layer_height = {}", num(dec(p.layer_thickness_mm)));
    let _ = writeln!(g, "; resin used [ml] = {}", num(ml));
    let _ = writeln!(g, "; estimated printing time = {}s", p.print_time_s);
    g
}

/// A zip of `run.gcode`, two previews and one PNG per layer named by its
/// unpadded number from `first_layer`.
pub fn zip_gcode(
    goo: &GooV3File,
    first_layer: u32,
    template: &GcodeTemplate,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let mut z = ZipWriter::new();
    z.add(
        "run.gcode",
        gcode(goo, first_layer, template).as_bytes(),
        true,
    )
    .map_err(zip_err)?;
    z.add("preview.png", &preview_png(goo, 1000, 1000), false)
        .map_err(zip_err)?;
    z.add("preview_mini.png", &preview_png(goo, 250, 250), false)
        .map_err(zip_err)?;
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        let k = i + first_layer as usize;
        z.add(&format!("{k}.png"), png, false).map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// The GOO file's large preview fitted into `width`×`height` (aspect kept,
/// centred on black, box-filtered), as 8-bit RGB rows.
pub(crate) fn preview_rgb(goo: &GooV3File, width: usize, height: usize) -> Vec<u8> {
    let src = rgb565_to_rgb(&goo.big_preview);
    let side = BIG_PREVIEW_SIDE;
    let fit = width.min(height);
    let mut out = vec![0u8; width * height * 3];
    if fit == 0 || src.len() < side * side * 3 {
        return out;
    }
    let (ox, oy) = ((width - fit) / 2, (height - fit) / 2);
    // Source pixels covered by output pixel `d` (at least one).
    let span = |d: usize| {
        let a = d * side / fit;
        (a, ((d + 1) * side).div_ceil(fit).clamp(a + 1, side))
    };
    for y in 0..fit {
        let (y0, y1) = span(y);
        for x in 0..fit {
            let (x0, x1) = span(x);
            let mut sum = [0u32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = (sy * side + sx) * 3;
                    for (s, v) in sum.iter_mut().zip(&src[p..p + 3]) {
                        *s += u32::from(*v);
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u32;
            let o = ((oy + y) * width + ox + x) * 3;
            for (d, s) in out[o..o + 3].iter_mut().zip(sum) {
                *d = ((s + count / 2) / count) as u8;
            }
        }
    }
    out
}

pub(crate) fn preview_png(goo: &GooV3File, width: usize, height: usize) -> Vec<u8> {
    crate::png::encode_rgb(
        width as u32,
        height as u32,
        &preview_rgb(goo, width, height),
        PREVIEW_LEVEL,
    )
}

/// Seconds since 1970 (UTC) of the GOO file's time
/// (`YYYY-MM-DD[THH:MM:SS…]`), if it reads as one.
pub(crate) fn file_time_epoch_s(goo: &GooV3File) -> Option<i64> {
    let t = goo.header.file_time.text();
    let num = |at: usize, len: usize| -> Option<i64> {
        let s = t.get(at..at + len)?;
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    let (y, m, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hh, mm, ss) = if t.len() >= 19 {
        (num(11, 2)?, num(14, 2)?, num(17, 2)?)
    } else {
        (0, 0, 0)
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from 1970-01-01 to the date (proleptic Gregorian calendar).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

/// Letters, digits, `_` and `-` of `job` (at most 40), or "print".
fn job_name(job: &str) -> String {
    let name: String = job
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(40)
        .collect();
    if name.is_empty() {
        "print".into()
    } else {
        name
    }
}

/// How layer pixels become PNG pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pack {
    Grey,
    /// RGB = three horizontally adjacent pixels.
    MonoWidth,
    /// RGB = three vertically adjacent pixels.
    MonoHeight,
}

/// A layer's PNG and what NanoDLP wants to know about it.
struct LayerImage {
    png: Vec<u8>,
    /// Lit pixels, grey-weighted (a 50 % grey pixel counts half).
    lit: f64,
    /// Lit pixel bounds `[min x, min y, max x, max y]`, if any.
    bounds: Option<[usize; 4]>,
}

/// Every layer as a PNG with its statistics, made on all cores;
/// `progress` hears 0..=1.
fn layer_images(
    goo: &GooV3File,
    pack: Pack,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<LayerImage>> {
    let (w, h) = (
        usize::from(goo.params.resolution_x),
        usize::from(goo.params.resolution_y),
    );
    let (pw, ph) = match pack {
        Pack::Grey => (w, h),
        Pack::MonoWidth => (w / 3, h),
        Pack::MonoHeight => (w, h / 3),
    };
    let side = match pack {
        Pack::MonoWidth if w % 3 != 0 => Some("width"),
        Pack::MonoHeight if h % 3 != 0 => Some("height"),
        _ => None,
    };
    if let Some(side) = side {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "screen",
            detail: format!(
                "{w} x {h}: packing three pixels into one RGB pixel needs the {side} \
                 to be a multiple of 3"
            ),
        });
    }
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let (lit, bounds) = layer_stats(&px, w);
            let (pw32, ph32) = (pw as u32, ph as u32);
            let png = match pack {
                Pack::Grey => crate::png::encode_grey(pw32, ph32, &px, LAYER_LEVEL),
                // Row-major triples along a row are already R, G, B.
                Pack::MonoWidth => crate::png::encode_rgb(pw32, ph32, &px, LAYER_LEVEL),
                Pack::MonoHeight => {
                    crate::png::encode_rgb(pw32, ph32, &pack_rows(&px, w, ph), LAYER_LEVEL)
                }
            };
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok(LayerImage { png, lit, bounds })
        })
        .collect()
}

/// RGB rows from triples of `w`-wide grey rows: pixel (x, y) = rows 3y,
/// 3y + 1, 3y + 2 at column x.
fn pack_rows(px: &[u8], w: usize, out_h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * out_h * 3);
    for rows in px.chunks_exact(3 * w).take(out_h) {
        let (r, rest) = rows.split_at(w);
        let (g, b) = rest.split_at(w);
        for x in 0..w {
            out.extend_from_slice(&[r[x], g[x], b[x]]);
        }
    }
    out
}

/// Grey-weighted lit pixel count and lit bounds of a `w`-wide layer.
fn layer_stats(px: &[u8], w: usize) -> (f64, Option<[usize; 4]>) {
    let mut sum = 0u64;
    let mut bounds: Option<[usize; 4]> = None;
    for (y, row) in px.chunks_exact(w.max(1)).enumerate() {
        let Some(x0) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let x1 = row.iter().rposition(|&v| v != 0).unwrap_or(x0);
        sum += row[x0..=x1].iter().map(|&v| u64::from(v)).sum::<u64>();
        bounds = Some(match bounds {
            None => [x0, y, x1, y],
            Some([a, b, c, _]) => [a.min(x0), b, c.max(x1), y],
        });
    }
    (sum as f64 / 255.0, bounds)
}

/// A file value to a few decimals (f32 fields read back as f64 otherwise
/// show their binary noise, e.g. 0.05 → 0.05000000074505806).
pub(crate) fn dec(v: f32) -> f64 {
    (f64::from(v) * 1e6).round() / 1e6
}

/// One Z move: where to (mm, absolute), how fast (mm/min), and what it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ZMove {
    pub z: f64,
    pub speed: f64,
    pub what: &'static str,
}

/// A layer's Z moves before it is cured, as every G-code-driven format
/// here makes them: lift in one or two stages, then back down in a fast
/// and a slow stage to the layer; or, with no lift, one move to the layer.
pub(crate) struct LiftPlan {
    /// Whether the layer lifts (a wait after lift belongs between `up`
    /// and `down`).
    pub lifted: bool,
    pub up: Vec<ZMove>,
    pub down: Vec<ZMove>,
}

pub(crate) fn lift_plan(d: &crate::goo::v3::LayerDefV3, last_z: f64) -> LiftPlan {
    let speed = |v: f32, or: f32| dec(if v > 0.0 { v } else { or });
    let z = dec(d.z_mm);
    let lift = dec(d.lift_mm).max(0.0);
    let lift2 = dec(d.lift2_mm).max(0.0);
    let mv = |z, speed, what| ZMove { z, speed, what };
    if lift + lift2 <= 0.0 {
        let up = if z == last_z {
            Vec::new()
        } else {
            vec![mv(
                z,
                speed(d.lift_speed_mm_min, d.retract_speed_mm_min),
                "",
            )]
        };
        return LiftPlan {
            lifted: false,
            up,
            down: Vec::new(),
        };
    }
    let (top1, top2) = (z + lift, z + lift + lift2);
    let mut up = Vec::new();
    if lift > 0.0 {
        up.push(mv(
            top1,
            speed(d.lift_speed_mm_min, d.lift_speed_mm_min),
            "Z Lift (1)",
        ));
    }
    if lift2 > 0.0 {
        up.push(mv(
            top2,
            speed(d.lift2_speed_mm_min, d.lift_speed_mm_min),
            "Z Lift (2)",
        ));
    }
    // Back down: the fast stage, then the slow one to the layer.
    let slow = dec(d.retract2_mm).clamp(0.0, top2 - z);
    let mid = z + slow;
    let mut down = Vec::new();
    if mid < top2 {
        down.push(mv(
            mid,
            speed(d.retract_speed_mm_min, d.lift_speed_mm_min),
            "Retract (1)",
        ));
    }
    if mid > z {
        down.push(mv(
            z,
            speed(d.retract2_speed_mm_min, d.retract_speed_mm_min),
            "Retract (2)",
        ));
    }
    LiftPlan {
        lifted: true,
        up,
        down,
    }
}

pub(crate) fn ms(seconds: f32) -> u64 {
    (f64::from(seconds) * 1000.0).round().max(0.0) as u64
}

/// A number with at most 3 decimals and no trailing zeros.
pub(crate) fn num(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Each layer's thickness: its Z minus the previous layer's (µm-rounded).
pub(crate) fn thicknesses(goo: &GooV3File) -> Vec<f64> {
    let mut prev = 0.0;
    goo.layers
        .iter()
        .map(|l| {
            let z = dec(l.def.z_mm);
            let t = ((z - prev) * 1000.0).round() / 1000.0;
            prev = z;
            t
        })
        .collect()
}

/// The values a layer's G-code is written from.
struct LayerMoves {
    /// Slice number as numbered in the file.
    k: usize,
    thick: f64,
    /// Lift stages up: distance, speed (mm/min).
    ups: [(f64, f64); 2],
    /// Retract stages down: distance, speed.
    downs: [(f64, f64); 2],
}

fn layer_moves(goo: &GooV3File, first: u32) -> Vec<LayerMoves> {
    let speed = |v: f32| {
        if v > 0.0 {
            dec(v)
        } else {
            FALLBACK_SPEED_MM_MIN
        }
    };
    goo.layers
        .iter()
        .enumerate()
        .zip(thicknesses(goo))
        .map(|((i, l), thick)| {
            let d = &l.def;
            let ups = [
                (dec(d.lift_mm), speed(d.lift_speed_mm_min)),
                (dec(d.lift2_mm), speed(d.lift2_speed_mm_min)),
            ];
            let up: f64 = ups.iter().map(|m| m.0.max(0.0)).sum();
            // Come back down to one layer above the last one: stage-1
            // retract first, the rest at the stage-2 (slow, near the film)
            // speed.
            let down = ((up - thick) * 1000.0).round() / 1000.0;
            let fast = if d.retract2_mm > 0.0 && down > 0.0 {
                dec(d.retract_mm).clamp(0.0, down)
            } else {
                down
            };
            LayerMoves {
                k: i + first as usize,
                thick,
                ups,
                downs: [
                    (fast, speed(d.retract_speed_mm_min)),
                    (down - fast, speed(d.retract2_speed_mm_min)),
                ],
            }
        })
        .collect()
}

/// The speed of the first of two stages that moves at all.
fn moving(stages: &[(f64, f64); 2]) -> f64 {
    if stages[0].0 != 0.0 {
        stages[0].1
    } else {
        stages[1].1
    }
}

/// Time of a move, ms.
fn takes(dist: f64, speed: f64) -> u64 {
    (dist.abs() / speed * 60_000.0).round() as u64
}

/// The milliseconds to wait before exposing layer `d`.
fn wait_before(d: &crate::goo::v3::LayerDefV3) -> u64 {
    ms(d.wait_after_retract_s.max(d.light_off_delay_s))
}

/// G-code for the whole print (relative Z, times in ms); slices are
/// numbered from `first`. Each part `template` sets replaces the built-in
/// part (see [`fill`] for its placeholders).
fn gcode(goo: &GooV3File, first: u32, template: &GcodeTemplate) -> String {
    let p = &goo.params;
    let h = &goo.header;
    let n = goo.layers.len();
    let moves = layer_moves(goo, first);
    let statics = static_values(goo);
    let mut g = String::new();
    let mut last_move = 0;
    macro_rules! line {
        ($($t:tt)*) => { let _ = writeln!(g, $($t)*); };
    }
    if template.header.trim().is_empty() {
        let setting = |g: &mut String, label: &str, value: String| {
            let _ = writeln!(g, ";{label:<44}= {value}");
        };
        line!(";****Build and Slicing Parameters****");
        let software = format!("{} {}", h.software_name.text(), h.software_version.text());
        setting(&mut g, "Software", software);
        setting(&mut g, "Printer", h.printer_name.text());
        setting(&mut g, "Resin", h.profile_name.text().trim().to_string());
        let res = format!("{} x {}", p.resolution_x, p.resolution_y);
        setting(&mut g, "Resolution", res);
        setting(&mut g, "Number of Layers", n.to_string());
        setting(&mut g, "Number of Slices", n.to_string());
        setting(
            &mut g,
            "Burn In Layers Number of Layers",
            p.bottom_layers.to_string(),
        );
        let bottom_ms = format!("{} ms", ms(p.bottom_exposure_s));
        setting(&mut g, "Burn In Layers Cure Time", bottom_ms);
        let thickness = format!("{} mm", num(dec(p.layer_thickness_mm)));
        setting(&mut g, "Normal Layers Layer Thickness", thickness);
        setting(
            &mut g,
            "Normal Layers Cure Time",
            format!("{} ms", ms(p.exposure_s)),
        );
        let one = p.one_stage();
        let lift = format!("{} mm", num(dec(one.lift_mm)));
        setting(&mut g, "Normal Layers Lift After Print", lift);
        let lift_speed = format!("{} mm/mn", num(dec(one.lift_speed_mm_min)));
        setting(&mut g, "Normal Layers Lift Speed", lift_speed);
        let down_speed = format!("{} mm/mn", num(dec(one.retract_speed_mm_min)));
        setting(&mut g, "Normal Layers Bottom Speed", down_speed);
        setting(
            &mut g,
            "Estimated Print Time",
            format!("{} s", p.print_time_s),
        );
    } else {
        fill(&mut g, &template.header, &|k| statics(k), &mut last_move);
    }
    if template.start.trim().is_empty() {
        line!(";********** Start ******");
        line!("G21 ; Set units to be mm");
        line!("G91 ; Relative Positioning");
        line!("M17 ; Enable motors");
        line!("G28 Z ; Auto-home on print");
    } else {
        fill(&mut g, &template.start, &|k| statics(k), &mut last_move);
    }
    for ((i, l), m) in goo.layers.iter().enumerate().zip(&moves) {
        let d = &l.def;
        let k = m.k;
        if !template.layer.trim().is_empty() {
            let up: f64 = m.ups.iter().map(|u| u.0.max(0.0)).sum();
            let down: f64 = m.downs.iter().map(|u| u.0).sum();
            let value = |name: &str| -> Option<String> {
                Some(match name {
                    "layerNumber" | "sliceNumber" => k.to_string(),
                    "layerPosition" | "layerheight" => num(dec(d.z_mm)),
                    "layerthickness" => num(m.thick),
                    "layerPwm" => d.pwm.min(255).to_string(),
                    "exposureTime" => ms(d.exposure_s).to_string(),
                    "WaitBeforePrint" => wait_before(d).to_string(),
                    "WaitAfterPrint" => ms(d.wait_before_lift_s).to_string(),
                    "WaitAfterLift" => ms(d.wait_after_lift_s).to_string(),
                    "liftDistance" => num(up),
                    "liftSpeed" => num(moving(&m.ups)),
                    "bottomDistance" => num(-down),
                    "bottomSpeed" => num(moving(&m.downs)),
                    // True and false are written 1 and 0, so
                    // templates can calculate with them.
                    "isFirstLayers" => u8::from(i < p.bottom_layers as usize).to_string(),
                    "isInSlowSection" => "0".into(),
                    // Several exposures per layer are not made.
                    "subLayer" | "subLayerName" => String::new(),
                    _ => return statics(name),
                })
            };
            fill(&mut g, &template.layer, &value, &mut last_move);
            continue;
        }
        line!(";********** Pre-Slice {k} ******");
        line!("G4 P0 ; Make sure any previous relative moves are complete");
        line!(";<Delay> {}", wait_before(d));
        line!(";********** Layer {k} ******");
        line!(";<Slice> {k}");
        line!("M106 S{} ; UV on", d.pwm.min(255));
        line!(";<Delay> {}", ms(d.exposure_s));
        line!("M106 S0 ; UV off");
        line!(";<Slice> Blank");
        line!(";<Delay> {}", ms(d.wait_before_lift_s));
        line!(";********** Lift Sequence {k} ******");
        for (dist, f) in m.ups.into_iter().filter(|u| u.0 > 0.0) {
            line!("G1 Z{} F{}", num(dist), num(f));
            line!(";<Takes> {}", takes(dist, f));
        }
        line!("G4 P0 ; Wait for lift rise to complete");
        line!(";<Delay> {}", ms(d.wait_after_lift_s));
        for (dist, f) in m.downs.into_iter().filter(|u| u.0 != 0.0) {
            line!("G1 Z{} F{}", num(-dist), num(f));
            line!(";<Takes> {}", takes(dist, f));
        }
    }
    if template.end.trim().is_empty() {
        let top = goo.layers.last().map_or(0.0, |l| dec(l.def.z_mm));
        let clear = (dec(p.platform_z_mm) - top).clamp(0.0, FINAL_LIFT_MM);
        line!(";********** Footer ******");
        line!("M106 S0 ; UV off");
        line!("G4 P0 ; wait for last lift to complete");
        line!("G1 Z{} F150 ; lift model clear of resin", num(clear));
        line!("G4 P0 ; sync");
        line!("M18 ; Disable Motors");
        line!(";<Completed>");
    } else {
        fill(&mut g, &template.end, &|k| statics(k), &mut last_move);
    }
    g
}

/// Templates that write what the built-in G-code writes, with one lift
/// and one retract move per layer: a start for editing a printer's own.
pub fn built_in_template() -> GcodeTemplate {
    GcodeTemplate {
        header: ";****Build and Slicing Parameters****
;Printer = [[printer]]
;Resin = [[resin]]
;Number of Layers = [[totalLayers]]
;Burn In Layers Number of Layers = [[burnLayerNumber]]
;Burn In Layers Cure Time = [[burnLayerExposureTime]] ms
;Normal Layers Layer Thickness = [[normalLayerHeight]] mm
;Normal Layers Cure Time = [[normalLayerExposureTime]] ms
;Normal Layers Lift After Print = [[normalLayerZLiftDistance]] mm
;Normal Layers Lift Speed = [[normalLayerLiftSpeed]] mm/mn
;Normal Layers Bottom Speed = [[normalLayerBottomSpeed]] mm/mn"
            .into(),
        start: ";********** Start ******
G21 ; Set units to be mm
G91 ; Relative Positioning
M17 ; Enable motors
G28 Z ; Auto-home on print"
            .into(),
        layer: ";********** Pre-Slice [[layerNumber]] ******
G4 P0 ; Make sure any previous relative moves are complete
;<Delay> [[WaitBeforePrint]]
;********** Layer [[layerNumber]] ******
;<Slice> [[sliceNumber]]
M106 S[[layerPwm]] ; UV on
;<Delay> [[exposureTime]]
M106 S0 ; UV off
;<Slice> Blank
;<Delay> [[WaitAfterPrint]]
;********** Lift Sequence [[layerNumber]] ******
G1 Z[[liftDistance]] F[[liftSpeed]]
;<Takes> [[lastMovementTime]]
G4 P0 ; Wait for lift rise to complete
;<Delay> [[WaitAfterLift]]
G1 Z[[bottomDistance]] F[[bottomSpeed]]
;<Takes> [[lastMovementTime]]"
            .into(),
        end: ";********** Footer ******
M106 S0 ; UV off
G4 P0 ; wait for last lift to complete
G1 Z40 F150 ; lift model clear of resin
G4 P0 ; sync
M18 ; Disable Motors
;<Completed>"
            .into(),
        stop: ";********** Stop ******
M106 S0 ; UV off
G4 P0 ; wait for the last move to finish
G1 Z40 F150 ; lift the model clear of the resin
G4 P0 ; sync
M18 ; Disable Motors"
            .into(),
    }
}

/// The G-code sent when a print over USB is stopped: the printer's own,
/// or the built-in one.
pub fn stop_gcode(template: &GcodeTemplate) -> String {
    if template.stop.trim().is_empty() {
        built_in_template().stop
    } else {
        template.stop.clone()
    }
}

/// A CWS file read for printing over USB: its G-code, and the image of
/// each slice number the G-code shows (`;<Slice> n` shows `slices[n]`; an
/// empty name is a number with no image).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CwsPrint {
    pub gcode: String,
    pub slices: Vec<String>,
}

/// Highest slice number taken from image names (a file cannot make the
/// list huge).
const MAX_SLICE_NUMBER: usize = 1_000_000;

fn not_cws(detail: &str) -> FormatError {
    FormatError::BadValue {
        offset: 0,
        what: "CWS file",
        detail: detail.into(),
    }
}

/// Read a CWS file: with `manifest.xml` the slices are numbered in its
/// order; without one, by the number at the end of each image's name.
pub fn read_cws(data: &[u8]) -> Result<CwsPrint> {
    let z = ZipArchive::parse(data).map_err(zip_err)?;
    let text = |name: &str| -> Result<String> {
        let bytes = z.read(name).map_err(zip_err)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let tag = |block: &str, name: &str| -> Vec<String> {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        block
            .split(open.as_str())
            .skip(1)
            .filter_map(|rest| Some(rest[..rest.find(close.as_str())?].trim().to_string()))
            .collect()
    };
    if let Some(m) = z.find_ignore_case("manifest.xml") {
        let manifest = text(&m.name.clone())?;
        let section = |name: &str| tag(&manifest, name).into_iter().next().unwrap_or_default();
        let slices = tag(&section("Slices"), "name");
        let gcode_name = tag(&section("GCode"), "name").into_iter().next();
        let gcode_name = gcode_name.ok_or_else(|| not_cws("the manifest names no G-code"))?;
        return Ok(CwsPrint {
            gcode: text(&gcode_name)?,
            slices,
        });
    }
    let names: Vec<String> = z
        .entries()
        .iter()
        .filter(|e| !e.is_dir())
        .map(|e| e.name.clone())
        .collect();
    let gcode_name = names
        .iter()
        .find(|n| n.to_ascii_lowercase().ends_with(".gcode"))
        .ok_or_else(|| not_cws("it holds no G-code"))?;
    let mut slices: Vec<String> = Vec::new();
    for name in &names {
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".png") else {
            continue;
        };
        if stem
            .rsplit('/')
            .next()
            .is_some_and(|s| s.starts_with("preview"))
        {
            continue;
        }
        let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let Ok(n) = stem[stem.len() - digits..].parse::<usize>() else {
            continue;
        };
        if n > MAX_SLICE_NUMBER {
            continue;
        }
        if slices.len() <= n {
            slices.resize(n + 1, String::new());
        }
        slices[n] = name.clone();
    }
    Ok(CwsPrint {
        gcode: text(gcode_name)?,
        slices,
    })
}

/// Placeholder names a layer template can use; the print's own (the
/// [`STATIC_NAMES`]) can be used in every part.
pub const LAYER_NAMES: &[&str] = &[
    "layerNumber",
    "sliceNumber",
    "layerPosition",
    "layerheight",
    "layerthickness",
    "layerPwm",
    "exposureTime",
    "WaitBeforePrint",
    "WaitAfterPrint",
    "WaitAfterLift",
    "liftDistance",
    "liftSpeed",
    "bottomDistance",
    "bottomSpeed",
    "lastMovementTime",
    "isFirstLayers",
    "isInSlowSection",
    "subLayer",
    "subLayerName",
];

/// Placeholder names for values of the whole print.
pub const STATIC_NAMES: &[&str] = &[
    "totalLayers",
    "totalSlices",
    "resin",
    "printer",
    "burnLayerNumber",
    "burnLayerHeight",
    "burnLayerExposureTime",
    "burnLayerDecreasing",
    "burnLayerWaitBeforePrint",
    "burnLayerWaitAfterPrint",
    "burnLayerWaitAfterLift",
    "burnLayerZLiftDistance",
    "normalLayerHeight",
    "normalLayerExposureTime",
    "normalLayerWaitBeforePrint",
    "normalLayerWaitAfterPrint",
    "normalLayerWaitAfterLift",
    "normalLayerZLiftDistance",
    "normalLayerLiftSpeed",
    "normalLayerBottomSpeed",
    "burnSupportsEnabled",
    "slowSection",
    "slowSectionHeight",
    "slowSectionZLiftDistance",
    "slowSectionLiftSpeed",
    "slowSectionBottomSpeed",
];

/// The print's own placeholder values (times in ms, lengths in mm, speeds
/// in mm/min). The slow section is the GOO file's second retract stage,
/// slow near the film.
fn static_values(goo: &GooV3File) -> impl Fn(&str) -> Option<String> + '_ {
    let p = &goo.params;
    let h = &goo.header;
    move |name| {
        Some(match name {
            "totalLayers" | "totalSlices" => goo.layers.len().to_string(),
            "resin" => h.profile_name.text().trim().to_string(),
            "printer" => h.printer_name.text().trim().to_string(),
            "burnLayerNumber" => p.bottom_layers.to_string(),
            "burnLayerHeight" | "normalLayerHeight" => num(dec(p.layer_thickness_mm)),
            "burnLayerExposureTime" => ms(p.bottom_exposure_s).to_string(),
            "burnLayerDecreasing" => "0".into(),
            "burnLayerWaitBeforePrint" => ms(p.bottom_wait_after_retract_s).to_string(),
            "burnLayerWaitAfterPrint" => ms(p.bottom_wait_before_lift_s).to_string(),
            "burnLayerWaitAfterLift" => ms(p.bottom_wait_after_lift_s).to_string(),
            "burnLayerZLiftDistance" => num(dec(p.bottom_lift_mm + p.bottom_lift2_mm)),
            "normalLayerExposureTime" => ms(p.exposure_s).to_string(),
            "normalLayerWaitBeforePrint" => ms(p.wait_after_retract_s).to_string(),
            "normalLayerWaitAfterPrint" => ms(p.wait_before_lift_s).to_string(),
            "normalLayerWaitAfterLift" => ms(p.wait_after_lift_s).to_string(),
            "normalLayerZLiftDistance" => num(dec(p.lift_mm + p.lift2_mm)),
            "normalLayerLiftSpeed" => num(dec(p.lift_speed_mm_min)),
            "normalLayerBottomSpeed" => num(dec(p.retract_speed_mm_min)),
            "burnSupportsEnabled" => "0".into(),
            "slowSection" => u8::from(p.retract2_mm > 0.0).to_string(),
            "slowSectionHeight" => num(dec(p.retract2_mm)),
            "slowSectionZLiftDistance" => num(dec(p.lift_mm)),
            "slowSectionLiftSpeed" => num(dec(p.lift_speed_mm_min)),
            "slowSectionBottomSpeed" => num(dec(p.retract2_speed_mm_min)),
            _ => return None,
        })
    }
}

/// The placeholder `name` stands for, matched regardless of capitals.
fn canonical(name: &str) -> Option<&'static str> {
    LAYER_NAMES
        .iter()
        .chain(STATIC_NAMES)
        .copied()
        .find(|n| n.eq_ignore_ascii_case(name))
}

/// `line` with `[[name]]` and `$name` replaced by `value(name)`.
/// `lastMovementTime` is the time (ms) of the last `G0`/`G1` Z move
/// written so far. An unknown name is left as written, so a mistake shows
/// in the file.
fn placeholders(line: &str, value: &dyn Fn(&str) -> Option<String>, last_move: u64) -> String {
    let lookup = |name: &str| match canonical(name) {
        Some("lastMovementTime") => Some(last_move.to_string()),
        Some(n) => value(n),
        None => None,
    };
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find("[[") {
        let Some(close) = rest[open + 2..].find("]]") else {
            break;
        };
        out.push_str(&rest[..open]);
        let name = rest[open + 2..open + 2 + close].trim();
        let plain = name.chars().all(|c| c.is_ascii_alphabetic());
        match lookup(name).filter(|_| plain) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[open..open + 4 + close]),
        }
        rest = &rest[open + 4 + close..];
    }
    out.push_str(rest);
    // `$name`: the letters after a dollar sign.
    let mut done = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find('$') {
        done.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let len = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        match lookup(&after[..len]).filter(|_| len > 0) {
            Some(v) => done.push_str(&v),
            None => done.push_str(&rest[at..at + 1 + len]),
        }
        rest = &after[len..];
    }
    done.push_str(rest);
    done
}

/// Append `template` to `g`, filled in: each line's
/// placeholders replaced (see [`placeholders`]) and its arithmetic worked
/// out (see [`crate::template_math`]), trimmed, empty lines left out. A
/// block between `***` lines is code: one that returns a value gives that
/// value, any other becomes a comment, unrun.
fn fill(
    g: &mut String,
    template: &str,
    value: &dyn Fn(&str) -> Option<String>,
    last_move: &mut u64,
) {
    use crate::template_math::{block_value, expand, number_text};
    let mut code: Option<String> = None;
    for line in template.lines() {
        let filled = placeholders(line, value, *last_move);
        let out = match (&mut code, filled.trim()) {
            (None, "***") => {
                code = Some(String::new());
                continue;
            }
            (Some(_), "***") => match block_value(&code.take().unwrap_or_default()) {
                Some(v) => number_text(v),
                None => ";(code block not run: only `return <arithmetic>` is worked out)".into(),
            },
            (Some(c), text) => {
                c.push_str(text);
                c.push('\n');
                continue;
            }
            (None, text) => expand(text).trim().to_string(),
        };
        if out.is_empty() {
            continue;
        }
        if let Some(t) = move_time(&out) {
            *last_move = t;
        }
        g.push_str(&out);
        g.push('\n');
    }
}

/// The time (ms) of a `G0`/`G1` line moving Z at a feed rate F (mm/min).
fn move_time(line: &str) -> Option<u64> {
    let code = line.split(';').next()?.trim();
    let mut words = code.split_whitespace();
    if !matches!(words.next()?, "G0" | "G1" | "G00" | "G01") {
        return None;
    }
    let (mut z, mut f) = (None, None);
    for w in words {
        let (letter, v) = w.split_at(1);
        match letter {
            "Z" | "z" => z = v.parse::<f64>().ok(),
            "F" | "f" => f = v.parse::<f64>().ok(),
            _ => {}
        }
    }
    match (z, f) {
        (Some(z), Some(f)) if f > 0.0 => Some(takes(z, f)),
        _ => None,
    }
}

/// The CWS manifest: every slice image, then the G-code.
fn manifest(prefix: &str, names: &[String]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest FileVersion=\"1\">\n  <Slices>\n",
    );
    for name in names {
        let _ = writeln!(s, "    <Slice>\n      <name>{name}</name>\n    </Slice>");
    }
    let _ = write!(
        s,
        "  </Slices>\n  <GCode>\n    <name>{prefix}.gcode</name>\n  </GCode>\n</manifest>\n"
    );
    s
}

/// The CWS `slice.conf`. Like the Chitu formats it names the screen
/// transposed: `xres` is the GOO row count.
fn slice_conf(goo: &GooV3File) -> String {
    let p = &goo.params;
    let one = p.one_stage();
    let h = &goo.header;
    let per_mm = |px: u16, mm: f32| {
        if mm > 0.0 {
            f64::from(px) / dec(mm)
        } else {
            0.0
        }
    };
    format!(
        "# {} {} {}\n\
         # conf version 1.0\n\
         \n\
         xppm                = {:.3}\n\
         yppm                = {:.3}\n\
         xres                = {}\n\
         yres                = {}\n\
         thickness           = {}\n\
         layers_num          = {}\n\
         head_layers_num     = {}\n\
         layers_expo_ms      = {}\n\
         head_layers_expo_ms = {}\n\
         wait_before_expo_ms = {}\n\
         lift_distance       = {}\n\
         lift_up_speed       = {}\n\
         lift_down_speed     = {}\n\
         lift_when_finished  = {}\n",
        h.software_name.text(),
        h.software_version.text(),
        h.file_time.text(),
        per_mm(p.resolution_y, p.platform_y_mm),
        per_mm(p.resolution_x, p.platform_x_mm),
        p.resolution_y,
        p.resolution_x,
        num(dec(p.layer_thickness_mm)),
        goo.layers.len(),
        p.bottom_layers,
        ms(p.exposure_s),
        ms(p.bottom_exposure_s),
        ms(p.wait_after_retract_s.max(p.light_off_delay_s)),
        num(dec(one.lift_mm)),
        num(dec(one.lift_speed_mm_min)),
        num(dec(one.retract_speed_mm_min)),
        num(dec(one.lift_speed_mm_min)),
    )
}

/// A JSON value, written like `JSON.stringify(v, null, "\t")`.
pub(crate) enum Json {
    Num(f64),
    Str(String),
    Bool(bool),
    Obj(Vec<(&'static str, Json)>),
    Arr(Vec<Json>),
}

impl Json {
    pub(crate) fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub(crate) fn text(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, 0);
        s
    }

    fn write(&self, out: &mut String, depth: usize) {
        let indent = |out: &mut String, d: usize| out.extend(std::iter::repeat_n('\t', d));
        match self {
            Self::Num(v) if v.is_finite() => {
                let _ = write!(out, "{v}");
            }
            Self::Num(_) => out.push_str("null"),
            Self::Str(s) => quote(s, out),
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::Obj(fields) if fields.is_empty() => out.push_str("{}"),
            Self::Arr(items) if items.is_empty() => out.push_str("[]"),
            Self::Obj(fields) => {
                out.push_str("{\n");
                for (k, (key, value)) in fields.iter().enumerate() {
                    indent(out, depth + 1);
                    quote(key, out);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                    out.push_str(if k + 1 < fields.len() { ",\n" } else { "\n" });
                }
                indent(out, depth);
                out.push('}');
            }
            Self::Arr(items) => {
                out.push_str("[\n");
                for (k, value) in items.iter().enumerate() {
                    indent(out, depth + 1);
                    value.write(out, depth + 1);
                    out.push_str(if k + 1 < items.len() { ",\n" } else { "\n" });
                }
                indent(out, depth);
                out.push(']');
            }
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// NanoDLP's `profile.json`, `info.json` and `plate.json`.
fn nanodlp_json(goo: &GooV3File, job: &str, images: &[LayerImage]) -> (Json, Json, Json) {
    use Json::{Arr, Bool, Num, Obj};
    let p = &goo.params;
    let pixel_mm = [
        dec(p.platform_x_mm) / f64::from(p.resolution_x.max(1)),
        dec(p.platform_y_mm) / f64::from(p.resolution_y.max(1)),
    ];
    let pixel_area = pixel_mm[0] * pixel_mm[1];
    let date = file_time_epoch_s(goo).unwrap_or(0) as f64;
    let volume_l = f64::from(p.volume_mm3) / 1e6;
    let price_per_l = if volume_l > 0.0 {
        dec(p.price) / volume_l
    } else {
        0.0
    };
    let depth_um = (dec(p.layer_thickness_mm) * 1000.0 * 1000.0).round() / 1000.0;
    let n = |v: f32| Num(dec(v));
    let s = |v: &str| Json::str(v);
    let pwm = format!(
        "{}",
        (f64::from(p.pwm.min(255)) / 255.0 * 1000.0).round() / 1000.0
    );
    let profile = Obj(vec![
        ("ResinID", Num(0.0)),
        ("ProfileID", Num(0.0)),
        ("Title", s(goo.header.profile_name.text().trim())),
        ("Desc", s("")),
        ("Color", s("")),
        ("ResinPrice", Num((price_per_l * 1000.0).round() / 1000.0)),
        ("OptimumTemperature", Num(0.0)),
        ("Depth", Num(depth_um)),
        ("SupportTopWait", n(p.bottom_wait_after_lift_s)),
        ("SupportWaitHeight", n(p.bottom_lift_mm + p.bottom_lift2_mm)),
        ("SupportDepth", Num(depth_um)),
        ("SupportWaitBeforePrint", n(p.bottom_wait_after_retract_s)),
        ("SupportWaitAfterPrint", n(p.bottom_wait_before_lift_s)),
        ("Type", Num(0.0)),
        ("TransitionalLayer", Num(f64::from(p.transition_layers))),
        ("Updated", Num(date)),
        (
            "CustomValues",
            Obj(vec![
                ("CdThreshold", s("2000")),
                ("DwFlowEndSlope", s("10")),
                ("PdPeelEndSlope", s("10")),
                ("PdPeelStartSlope", s("15")),
                ("ResinPreheatTemperature", s("0")),
                ("RlThreshold", s("-5")),
                ("UvPwmValue", Json::str(pwm)),
            ]),
        ),
        ("ZStepWait", Num(5000.0)),
        ("TopWait", n(p.wait_after_lift_s)),
        ("WaitHeight", n(p.lift_mm + p.lift2_mm)),
        ("CureTime", n(p.exposure_s)),
        ("WaitBeforePrint", n(p.wait_after_retract_s)),
        ("WaitAfterPrint", n(p.wait_before_lift_s)),
        ("SupportCureTime", n(p.bottom_exposure_s)),
        ("SupportLayerNumber", Num(f64::from(p.bottom_layers))),
        ("AdaptSlicing", Num(0.0)),
        ("AdaptSlicingMin", Num(0.0)),
        ("AdaptSlicingMax", Num(0.0)),
        ("SupportOffset", Num(0.0)),
        ("Offset", Num(0.0)),
        ("FillColor", s("#ffffff")),
        ("BlankColor", s("#000000")),
        ("DimAmount", Num(0.0)),
        ("DimWall", Num(0.0)),
        ("DimSkip", Num(0.0)),
        ("PixelDiming", Num(0.0)),
        ("HatchingType", Num(0.0)),
        ("ElephantMidExposure", Num(1.0)),
        ("ElephantType", Num(0.0)),
        ("ElephantAmount", Num(0.0)),
        ("ElephantWall", Num(0.0)),
        ("ElephantLayers", Num(0.0)),
        ("HatchingWall", Num(20.0)),
        ("HatchingGap", Num(20.0)),
        ("HatchingOuterWall", Num(20.0)),
        ("HatchingTopCap", Num(10.0)),
        ("HatchingBottomCap", Num(10.0)),
        ("MultiCureGap", Num(0.0)),
        ("AntiAliasThreshold", Num(0.0)),
        ("AntiAlias", Num(0.0)),
        ("AntiAlias3D", Num(0.0)),
        ("ImageRotate", Num(0.0)),
        ("IgnoreMask", Num(1.0)),
        ("XYRes", Num(0.0)),
        ("YRes", Num(0.0)),
        ("ZResPerc", Num(0.0)),
        ("DynamicCureTime", s("")),
        ("DynamicSpeed", s("")),
        ("ShieldBeforeLayer", s("")),
        ("ShieldAfterLayer", s("")),
        ("ShieldDuringCure", s("")),
        ("ShieldStart", s("")),
        ("ShieldResume", s("")),
        ("ShieldFinish", s("")),
        ("LaserCode", s("")),
        ("ShutterOpenGcode", s("")),
        ("ShutterCloseGcode", s("")),
        ("SeparationDetection", s("")),
        ("ResinLevelDetection", s("")),
        ("CrashDetection", s("")),
        ("DynamicWait", s("")),
        ("SlowSectionHeight", Num(0.0)),
        ("SlowSectionStepWait", Num(40.0)),
        ("JumpPerLayer", Num(0.0)),
        ("DynamicWaitAfterLift", s("")),
        ("DynamicLift", s("")),
        ("JumpHeight", Num(0.0)),
        ("LowQualityCureTime", Num(0.0)),
        ("LowQualitySkipPerLayer", Num(0.0)),
        ("XYResPerc", Num(0.0)),
    ]);

    let areas: Vec<f64> = images
        .iter()
        .map(|l| (l.lit * pixel_area * 1e6).round() / 1e6)
        .collect();
    let info = Arr(areas
        .iter()
        .map(|&a| {
            Obj(vec![
                ("TotalSolidArea", Num(a)),
                ("LargestArea", Num(a)),
                ("SmallestArea", Num(a)),
                // Unknown island bounds, as NanoDLP marks them.
                ("MinX", Num(f64::from(i32::MIN))),
                ("MinY", Num(f64::from(i32::MIN))),
                ("MaxX", Num(f64::from(i32::MAX))),
                ("MaxY", Num(f64::from(i32::MAX))),
                ("AreaCount", Num(1.0)),
            ])
        })
        .collect());

    let solid_volume: f64 = areas.iter().zip(thicknesses(goo)).map(|(a, t)| a * t).sum();
    // Lit bounds over all layers, in mm from the screen centre.
    let bounds = images.iter().filter_map(|l| l.bounds).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    let mm = |px: usize, axis: usize, res: u16| {
        let v = (px as f64 - f64::from(res) / 2.0) * pixel_mm[axis];
        Num((v * 1000.0).round() / 1000.0)
    };
    let [x_min, y_min, x_max, y_max] = match bounds {
        Some([x0, y0, x1, y1]) => [
            mm(x0, 0, p.resolution_x),
            mm(y0, 1, p.resolution_y),
            mm(x1 + 1, 0, p.resolution_x),
            mm(y1 + 1, 1, p.resolution_y),
        ],
        None => [Num(0.0), Num(0.0), Num(0.0), Num(0.0)],
    };
    let top = goo.layers.last().map_or(0.0, |l| dec(l.def.z_mm));
    let path = if job.trim().is_empty() {
        "print"
    } else {
        job.trim()
    };
    let plate = Obj(vec![
        ("PlateID", Num(0.0)),
        ("ProfileID", Num(0.0)),
        ("CreatedDate", Num(date)),
        ("StopLayers", s("")),
        ("Path", s(path)),
        ("LowQualityLayerNumber", Num(0.0)),
        ("AutoCenter", Num(0.0)),
        ("Updated", Num(0.0)),
        ("LastPrint", Num(0.0)),
        ("PrintTime", Num(0.0)),
        ("PrintEst", Num(f64::from(p.print_time_s))),
        ("ImageRotate", Num(0.0)),
        ("MaskEffect", Num(0.0)),
        ("XRes", Num(0.0)),
        ("YRes", Num(0.0)),
        ("ZRes", Num(0.0)),
        ("MultiCure", s("")),
        ("MultiThickness", s("")),
        ("CureTimes", Arr(Vec::new())),
        ("Offset", Num(0.0)),
        ("Risky", Bool(false)),
        ("IsFaulty", Bool(false)),
        ("Repaired", Bool(false)),
        ("Corrupted", Bool(false)),
        // NanoDLP calls it an area; it is the solid volume (mm³).
        ("TotalSolidArea", Num((solid_volume * 1e6).round() / 1e6)),
        ("BlackoutData", s("")),
        ("LayersCount", Num(images.len() as f64)),
        ("Processed", Bool(true)),
        ("Feedback", Bool(false)),
        ("ReSliceNeeded", Bool(false)),
        ("MultiMaterial", Bool(false)),
        ("PrintID", Num(0.0)),
        ("XMin", x_min),
        ("XMax", x_max),
        ("YMin", y_min),
        ("YMax", y_max),
        ("ZMin", Num(0.0)),
        ("ZMax", Num(top)),
    ]);
    (profile, info, plate)
}

/// NanoDLP's `meta.json`: which program made the plate, on what system
/// (named the way Node.js names them, as NanoDLP expects).
fn nanodlp_meta(goo: &GooV3File) -> Json {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    };
    Json::Obj(vec![
        ("FormatVersion", Json::Num(1.0)),
        ("Distro", Json::str("athena")),
        ("Program", Json::str(goo.header.software_name.text())),
        ("Version", Json::str(goo.header.software_version.text())),
        ("OS", Json::str(os)),
        ("Arch", Json::str(arch)),
        ("Profile", Json::Bool(false)),
    ])
}

/// A GOO file of the given layer images (row-major, `printer`'s screen),
/// with one bottom layer, no transition and Z moves on every layer.
#[cfg(test)]
pub(crate) fn test_goo(printer: &rs_core::PrinterProfile, layers: Vec<Vec<u8>>) -> GooV3File {
    use crate::goo::rle;
    use crate::goo::v3::{
        BIG_PREVIEW_LEN, HeaderV3, LayerDefV3, LayerV3, ParamsV3, PrintTotals, SMALL_PREVIEW_LEN,
    };
    let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
    resin.bottom_layer_count = 1;
    resin.transition_layer_count = 0;
    resin.normal.lift_mm = 5.0;
    resin.normal.lift_speed_mm_min = 90.0;
    resin.normal.retract_mm = 5.0;
    resin.normal.retract_speed_mm_min = 180.0;
    let count = layers.len() as u32;
    let planned = rs_core::plan_layer_count(&resin, count);
    let params = rs_core::layer_params(printer, &resin, &planned);
    GooV3File {
        header: HeaderV3::from_profiles(
            "OffGrid Slicer",
            "0.1.0",
            "2026-12-05T10:20:30.000Z",
            printer,
            &resin,
        ),
        small_preview: vec![0; SMALL_PREVIEW_LEN],
        big_preview: vec![0xFF; BIG_PREVIEW_LEN],
        params: ParamsV3::from_profiles(
            printer,
            &resin,
            PrintTotals {
                layer_count: count,
                print_time_s: 60,
                volume_mm3: 1000.0,
            },
        ),
        layers: params
            .iter()
            .zip(layers)
            .map(|(p, px)| LayerV3 {
                def: LayerDefV3::from_layer(p),
                data: rle::encode(&px, rle::EncodeOptions::default()).data,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_core::PrinterProfile;
    use rs_mesh::zip::ZipArchive;

    /// 6 × 3 screen; layer k lights its first 3(k + 1) pixels, the last
    /// one at grey 51 (0.2).
    fn sample(layers: usize) -> GooV3File {
        let printer = PrinterProfile::custom("Tiny", [6, 3], [50.0, 50.0], 10.0, [false; 2]);
        let images = (0..layers)
            .map(|k| {
                let mut px = vec![0u8; 18];
                let lit = (3 * (k + 1)).min(18);
                px[..lit].fill(255);
                px[lit - 1] = 51;
                px
            })
            .collect();
        test_goo(&printer, images)
    }

    /// (width, height, colour type, raw rows with filter bytes) of a PNG.
    fn png_of(png: &[u8]) -> (u32, u32, u8, Vec<u8>) {
        let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let len = be(at - 4) as usize;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png[at + 4..at + 4 + len]).unwrap();
        (be(16), be(20), png[25], raw)
    }

    fn text(z: &ZipArchive<'_>, name: &str) -> String {
        String::from_utf8(z.read(name).unwrap()).unwrap()
    }

    #[test]
    fn cws_files_read_back_for_printing_over_usb() {
        let goo = sample(3);
        for (variant, first) in [(CwsVariant::Manifest, 0), (CwsVariant::SliceConf, 1)] {
            let numbering = Numbering {
                first,
                min_digits: 4,
            };
            let bytes = cws(
                &goo,
                "Part",
                variant,
                numbering,
                &GcodeTemplate::default(),
                &|_| {},
            )
            .unwrap();
            let p = read_cws(&bytes).unwrap();
            assert!(p.gcode.contains(";<Slice> Blank"), "{variant:?}");
            let shown: Vec<usize> = p
                .gcode
                .lines()
                .filter_map(|l| l.strip_prefix(";<Slice> ")?.parse().ok())
                .collect();
            assert_eq!(shown.len(), 3);
            let z = ZipArchive::parse(&bytes).unwrap();
            for n in shown {
                let name = &p.slices[n];
                assert!(z.find(name).is_some(), "{variant:?} slice {n} -> {name}");
            }
        }
        assert!(read_cws(b"not a zip").is_err());
        let mut z = ZipWriter::new();
        z.add("a.png", b"x", false).unwrap();
        let e = read_cws(&z.finish().unwrap()).unwrap_err();
        assert!(e.to_string().contains("no G-code"), "{e}");
        assert!(stop_gcode(&GcodeTemplate::default()).contains("M106 S0"));
        let own = GcodeTemplate {
            stop: "M112".into(),
            ..Default::default()
        };
        assert_eq!(stop_gcode(&own), "M112");
    }

    #[test]
    fn klipper_zips_drive_the_printer_macros() {
        let mut goo = sample(3);
        goo.layers[1].def.pause = 1;
        for l in &mut goo.layers {
            l.def.lift_mm = 2.0;
            l.def.lift2_mm = 3.0;
            l.def.retract2_mm = 1.0;
        }
        let bytes = klipper(&goo, "My part!", &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        assert!(z.find(".klipper").is_some());
        for name in ["preview.png", "preview_cropping.png", "1.png", "3.png"] {
            assert!(z.find(name).is_some(), "{name}");
        }
        let g = text(&z, "Mypart.gcode");
        assert!(g.contains(";LayerCount:3\n"), "{g}");
        assert!(g.contains("MSLA_DISPLAY_VALIDATE RESOLUTION=6,3 PIXEL="));
        assert!(g.contains("PRINT_START LAYERS=3 "));
        assert_eq!(g.matches("BEFORE_LAYER_CHANGE LAYER=").count(), 3);
        assert_eq!(g.matches("AFTER_LAYER_CHANGE").count(), 3);
        assert!(g.contains("M1451 F\"2.png\""));
        assert_eq!(g.matches("\nM25\n").count(), 1, "one pause");
        // Layer 1: up 2 then 3 more, back down to 1 above, then onto it.
        let z1 = dec(goo.layers[0].def.z_mm);
        let at = |v: f64| format!("G1 Z{}", num(v));
        for want in [at(z1 + 2.0), at(z1 + 5.0), at(z1 + 1.0), at(z1)] {
            assert!(g.contains(&want), "{want} in {g}");
        }
        let exposure = ms(goo.layers[2].def.exposure_s);
        assert!(g.contains(&format!(
            "M1400 S{} P{exposure}",
            goo.layers[2].def.pwm.min(255)
        )));
        assert!(g.trim_end().ends_with("s"), "summary at the end");
        assert!(g.contains("PRINT_END"));
    }

    #[test]
    fn voxeldance_files_hold_manifests_and_layers() {
        let goo = sample(3);
        let bytes = vdt(&goo, "Part", &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let m = text(&z, "manifest.json");
        for want in [
            "\"project_name\": \"Part\"",
            "\"resolution_x\": 6",
            "\"layer_thickness\"",
            "\"retract_speed2\"",
            "\"price_currency\"",
        ] {
            assert!(m.contains(want), "{want} in {m}");
        }
        assert_eq!(
            m.matches("\"light_pwm\"").count(),
            1 + 3,
            "print + each layer"
        );
        for name in ["Preview_FLT.png", "Preview_Front_48.png", "0.png", "2.png"] {
            assert!(z.find(name).is_some(), "{name}");
        }
        let (w, h, _, _) = png_of(&z.read("Preview_Top_48.png").unwrap());
        assert_eq!((w, h), (48, 48));

        let bytes = vda(&goo, "Part", &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let x = text(&z, "Part.xml");
        assert!(x.starts_with("<?xml"));
        assert!(x.contains("<Resolution>6*3P</Resolution>"), "{x}");
        assert!(x.contains("<layersCount>3</layersCount>"));
        assert_eq!(x.matches("<VDALayer>").count(), 3);
        assert!(x.contains("<filename>0003.png</filename>"));
        assert!(z.find("0001.png").is_some() && z.find("0003.png").is_some());
        assert_eq!(xml_text("a<b & \"c\">"), "a&lt;b &amp; &quot;c&quot;&gt;");
    }

    #[test]
    fn jxs_files_pack_subpixels_and_list_the_printer_actions() {
        let goo = sample(3);
        let err = jxs(&goo, "Part", &|_| {}).unwrap_err().to_string();
        assert!(err.contains("4920 × 2880"), "{err}");
        let bytes = jxs_zip(&goo, "Part", &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        // 6 × 3 pixels become 2 × 3 RGB pixels, left to right.
        let (w, h, colour, raw) = png_of(&z.read("00000.png").unwrap());
        assert_eq!((w, h, colour), (2, 3, 2));
        assert_eq!(&raw[..7], &[0, 255, 255, 51, 0, 0, 0]);
        assert!(z.find("00002.png").is_some());
        let ini = text(&z, "config.ini");
        let p = &goo.params;
        for want in [
            "Action=print\n".to_string(),
            format!("LayerTime={}\n", ms(p.exposure_s)),
            "NumLayers=3\n".into(),
            "nJobName=Part\n".into(),
            "GcodeHeader=G21|G91|M17|M106 S0\n".into(),
        ] {
            assert!(ini.contains(&want), "{want} in {ini}");
        }
        assert!(ini.contains("GcodeFooter=G0 Z"), "{ini}");
        let c = text(&z, "control.json");
        assert!(c.contains("\"total_slices\": 3"), "{c}");
        assert_eq!(c.matches("\"layerno\"").count(), 3);
        assert!(c.contains("\"{PWD}/00002.png\""), "{c}");
        assert!(c.contains("\"G28 Z0\""), "{c}");
        assert_eq!(c.matches("\"M106 S255\"").count(), 3, "{c}");
        // Every layer's moves add up to its height.
        let (acts, _) = jxs_actions(&goo);
        let mut z_now = 0.0;
        let mut at_layer = Vec::new();
        for a in &acts {
            let Json::Arr(v) = a else { unreachable!() };
            match (&v[0], &v[1]) {
                (Json::Str(k), Json::Str(line)) if k == "gcode" && line.starts_with("G0 Z") => {
                    let d: f64 = line[4..].split(' ').next().unwrap().parse().unwrap();
                    z_now += d;
                }
                (Json::Str(k), _) if k == "slice" => at_layer.push(z_now),
                _ => {}
            }
        }
        let tops: Vec<f64> = goo.layers.iter().map(|l| dec(l.def.z_mm)).collect();
        assert!(
            (z_now - dec(p.platform_z_mm)).abs() < 1e-6,
            "ends at the top: {z_now}"
        );
        // Each image is shown where the previous layer ended.
        assert!((at_layer[1] - tops[0]).abs() < 1e-6 && (at_layer[2] - tops[1]).abs() < 1e-6);
    }

    #[test]
    fn wanhao_d8_files_hold_gcode_padded_layers_and_a_preview() {
        let goo = sample(3);
        let bytes = wh(
            &goo,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        )
        .unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let g = text(&z, "wd8w.gcode");
        assert_eq!(g, gcode(&goo, 0, &GcodeTemplate::default()));
        for name in ["0000.png", "0002.png"] {
            assert!(z.find(name).is_some(), "{name}");
        }
        let (w, h, _, _) = png_of(&z.read("preview.png").unwrap());
        assert_eq!((w, h), (600, 600));
    }

    #[test]
    fn uvj_files_hold_settings_previews_and_layers() {
        let goo = sample(3);
        let bytes = uvj(&goo, &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let config = text(&z, "config.json");
        assert!(config.starts_with("{\n\t\"Properties\": {"), "{config}");
        for key in [
            "\"Size\"",
            "\"Millimeter\"",
            "\"LayerHeight\"",
            "\"Bottom\"",
            "\"Count\"",
            "\"Vendor\": {}",
            "\"LightOnTime\"",
            "\"RetractSpeed2\"",
        ] {
            assert!(config.contains(key), "{key} in {config}");
        }
        assert_eq!(config.matches("\"Z\":").count(), 3);
        assert!(config.contains("\"X\": 6") && config.contains("\"Y\": 3"));
        let (w, h, _, _) = png_of(&z.read("preview/tiny.png").unwrap());
        assert_eq!((w, h), (400, 400));
        let (w, h, _, _) = png_of(&z.read("preview/huge.png").unwrap());
        assert_eq!((w, h), (800, 480));
        for k in 0..3 {
            let (w, h, colour, raw) = png_of(&z.read(&format!("slice/{k:08}.png")).unwrap());
            assert_eq!((w, h, colour), (6, 3, 0));
            let lit = raw.iter().filter(|&&v| v == 255).count();
            assert_eq!(lit, 3 * (k + 1) - 1, "layer {k}");
        }
        assert!(z.find("slice/00000003.png").is_none());
    }

    #[test]
    fn numbering_pads_to_the_layer_count() {
        let d = Numbering::default();
        assert_eq!(
            (d.number(0, 9), d.number(3, 10), d.number(7, 100)),
            ("0".into(), "03".into(), "007".into())
        );
        let four = Numbering {
            first: 1,
            min_digits: 4,
        };
        assert_eq!(four.number(0, 10), "0001");
        let plain = Numbering {
            first: 1,
            min_digits: 0,
        };
        assert_eq!(plain.number(9, 100), "10");
    }

    #[test]
    fn cws_with_manifest_gcode_and_layers() {
        let goo = sample(3);
        let bytes = cws(
            &goo,
            "My Part!",
            CwsVariant::Manifest,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        )
        .unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        for name in [
            "MyPart.gcode",
            "manifest.xml",
            "preview.png",
            "preview_mini.png",
        ] {
            assert!(z.find(name).is_some(), "{name}");
        }
        let manifest = text(&z, "manifest.xml");
        assert_eq!(manifest.matches("<Slice>").count(), 3);
        assert!(manifest.contains("<name>MyPart0.png</name>"));
        assert!(manifest.contains("<name>MyPart2.png</name>"));
        assert!(manifest.contains("<name>MyPart.gcode</name>"));
        // Layer 1 (second): six lit pixels, the last at grey 51.
        let (w, h, colour, raw) = png_of(&z.read("MyPart1.png").unwrap());
        assert_eq!((w, h, colour), (6, 3, 0));
        assert_eq!(&raw[..7], &[0, 255, 255, 255, 255, 255, 51]);
        assert!(z.find("MyPart3.png").is_none());
        let (pw, ph, pc, _) = png_of(&z.read("preview.png").unwrap());
        assert_eq!((pw, ph, pc), (1000, 1000, 2));

        let g = text(&z, "MyPart.gcode");
        let layers = format!(";{:<44}= 3\n", "Number of Layers");
        assert!(g.contains(&layers), "{g}");
        assert_eq!(g.matches(";<Slice> ").count(), 3 + 3, "3 slices + 3 blanks");
        assert!(
            g.contains(";<Slice> 0\nM106 S255 ; UV on\n;<Delay> 25000\n"),
            "{g}"
        );
        assert!(
            g.contains(";<Slice> 1\nM106 S255 ; UV on\n;<Delay> 3150\n"),
            "{g}"
        );
        // Bottom layer: lift 3 mm at 60, back down by 3 − 0.05 at the
        // second-stage speed (its first retract stage is 0 mm).
        assert!(g.contains("G1 Z3 F60\n;<Takes> 3000\n"), "{g}");
        assert!(g.contains("G1 Z-2.95 F60\n;<Takes> 2950\n"), "{g}");
        // Normal layers: lift 5 at 90, back 4.95 at 180.
        assert!(g.contains("G1 Z5 F90\n;<Takes> 3333\n"), "{g}");
        assert!(g.contains("G1 Z-4.95 F180\n"), "{g}");
        assert!(g.contains("G28 Z") && g.trim_end().ends_with(";<Completed>"));
        // Footer lift stays inside the 10 mm build height.
        assert!(g.contains("G1 Z9.85 F150"), "{g}");
    }

    #[test]
    fn templates_calculate() {
        let goo = sample(3);
        let template = GcodeTemplate {
            header: "; $totalLayers layers\n\n   \n; ({{[[totalLayers]] * 2}})".into(),
            start: String::new(),
            layer: "G1 Z(2 * [[liftDistance]]) F[[LIFTSPEED]]\n\
                    M106 S{{[[isFirstLayers]] ? 255 : 128}}\n\
                    ***\n\
                    return [[exposureTime]] / 1000;\n\
                    ***\n\
                    ***\n\
                    require('child_process')\n\
                    ***\n\
                    G28 (home)"
                .into(),
            ..Default::default()
        };
        let g = gcode(&goo, 0, &template);
        // `$name`, names in any capitals, empty lines left out.
        assert!(g.starts_with("; 3 layers\n; (6)\n"), "{g}");
        // Bottom layer: lift 3, so Z6; full power; 25 s from the block.
        assert!(g.contains("G1 Z6 F60\nM106 S255\n25\n"), "{g}");
        assert!(g.contains("G1 Z10 F90\nM106 S128\n3.15\n"), "{g}");
        // Other code is not run, and says so; G-code comments stay.
        assert!(g.contains(";(code block not run"), "{g}");
        assert!(
            !g.contains("child_process") && g.contains("G28 (home)\n"),
            "{g}"
        );
    }

    #[test]
    fn printer_templates_replace_the_parts_they_set() {
        let goo = sample(3);
        let template = GcodeTemplate {
            header: "; [[totalLayers]] layers, [[burnLayerExposureTime]] ms bottom".into(),
            start: String::new(),
            layer: "G1 Z[[liftDistance]] F[[liftSpeed]]\n;<Takes> [[lastMovementTime]]\n\
                    G1 Z[[bottomDistance]] F[[ bottomSpeed ]]\n;<Takes> [[lastMovementTime]]\n\
                    ;<Slice> [[sliceNumber]] [[exposureTime]] [[isFirstLayers]] [[nope]]"
                .into(),
            end: "M18 ; done".into(),
            ..Default::default()
        };
        let g = gcode(&goo, 0, &template);
        assert!(g.starts_with("; 3 layers, 25000 ms bottom\n"), "{g}");
        // The start part was left empty: built in.
        assert!(g.contains("G28 Z ; Auto-home on print\n"), "{g}");
        assert!(
            g.contains(
                "G1 Z3 F60\n;<Takes> 3000\nG1 Z-2.95 F60\n;<Takes> 2950\n\
                 ;<Slice> 0 25000 1 [[nope]]\n"
            ),
            "{g}"
        );
        assert!(
            g.contains("G1 Z5 F90\n;<Takes> 3333\nG1 Z-4.95 F180\n;<Takes> 1650\n"),
            "{g}"
        );
        assert!(g.contains(";<Slice> 2 3150 0 [[nope]]\n"), "{g}");
        assert!(
            g.ends_with("M18 ; done\n") && !g.contains("Pre-Slice"),
            "{g}"
        );
        // The template offered for editing writes the built-in layers.
        let b = gcode(&goo, 0, &built_in_template());
        let layers = gcode(&goo, 0, &GcodeTemplate::default());
        let part = |g: &str| {
            let a = g.find(";********** Pre-Slice 0").unwrap();
            g[a..g.find(";********** Footer").unwrap()].to_string()
        };
        assert_eq!(part(&b), part(&layers));
    }

    #[test]
    fn cws_slice_conf_and_mono_packing() {
        let goo = sample(2);
        let bytes = cws(
            &goo,
            "",
            CwsVariant::SliceConf,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        )
        .unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        assert!(z.find("manifest.xml").is_none() && z.find("print.gcode").is_some());
        let conf = text(&z, "slice.conf");
        for want in [
            "xres                = 3\n",
            "yres                = 6\n",
            "xppm                = 20.000\n",
            "thickness           = 0.05\n",
            "layers_num          = 2\n",
            "head_layers_num     = 1\n",
            "layers_expo_ms      = 3150\n",
            "head_layers_expo_ms = 25000\n",
            "lift_distance       = 5\n",
            "lift_up_speed       = 90\n",
            "lift_down_speed     = 180\n",
        ] {
            assert!(conf.contains(want), "{want:?} in\n{conf}");
        }

        let bytes = cws(
            &goo,
            "j",
            CwsVariant::SliceConfMonoWidth,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        )
        .unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let (w, h, colour, raw) = png_of(&z.read("j1.png").unwrap());
        assert_eq!((w, h, colour), (2, 3, 2));
        // Row 0: [255 255 255] [255 255 51].
        assert_eq!(&raw[..7], &[0, 255, 255, 255, 255, 255, 51]);

        let bytes = cws(
            &goo,
            "j",
            CwsVariant::SliceConfMonoHeight,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        )
        .unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let (w, h, colour, raw) = png_of(&z.read("j1.png").unwrap());
        assert_eq!((w, h, colour), (6, 1, 2));
        // Column 0 is rows 0, 1, 2 = 255, 0, 0; column 5 = 51, 0, 0.
        assert_eq!(&raw[1..4], &[255, 0, 0]);
        assert_eq!(&raw[16..19], &[51, 0, 0]);

        // Seven columns cannot be packed in threes.
        let odd = test_goo(
            &PrinterProfile::custom("Odd", [7, 3], [50.0, 50.0], 10.0, [false; 2]),
            vec![vec![0; 21]],
        );
        let packed = cws(
            &odd,
            "j",
            CwsVariant::SliceConfMonoWidth,
            Numbering::default(),
            &GcodeTemplate::default(),
            &|_| {},
        );
        assert!(packed.is_err());
    }

    #[test]
    fn zip_gcode_names_layers_unpadded() {
        let goo = sample(11);
        let bytes = zip_gcode(&goo, 1, &GcodeTemplate::default(), &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        for name in [
            "run.gcode",
            "preview.png",
            "preview_mini.png",
            "1.png",
            "11.png",
        ] {
            assert!(z.find(name).is_some(), "{name}");
        }
        assert!(z.find("0.png").is_none() && z.find("01.png").is_none());
        let g = text(&z, "run.gcode");
        assert!(g.contains(";<Slice> 1\n") && g.contains(";<Slice> 11\n"));
        assert!(!g.contains(";<Slice> 0\n"));
        let (_, _, _, raw) = png_of(&z.read("11.png").unwrap());
        // Layer 10 lights the whole 6 × 3 screen (the last pixel grey).
        assert_eq!(&raw[..7], &[0, 255, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn nanodlp_zip_has_layers_and_previews() {
        let goo = sample(2);
        let bytes = nanodlp_zip(&goo, Numbering::default(), &|_| {}).unwrap();
        let z = ZipArchive::parse(&bytes).unwrap();
        let (w, h, _, _) = png_of(&z.read("preview.png").unwrap());
        assert_eq!((w, h), (854, 480));
        let (w, h, _, _) = png_of(&z.read("preview_cropping.png").unwrap());
        assert_eq!((w, h), (472, 240));
        let (_, _, _, raw) = png_of(&z.read("0.png").unwrap());
        assert_eq!(&raw[..7], &[0, 255, 255, 51, 0, 0, 0]);
        assert!(z.find("1.png").is_some() && z.find("2.png").is_none());
    }

    #[test]
    fn nanodlp_plate_json() {
        let goo = sample(2);
        let done = std::sync::Mutex::new(0.0f64);
        let bytes = nanodlp(&goo, "Part \"A\"", false, Numbering::default(), &|f| {
            let mut d = done.lock().unwrap();
            *d = d.max(f);
        })
        .unwrap();
        assert_eq!(*done.lock().unwrap(), 1.0);
        let z = ZipArchive::parse(&bytes).unwrap();
        for name in [
            "profile.json",
            "info.json",
            "meta.json",
            "plate.json",
            "3d.png",
            "0.png",
            "1.png",
        ] {
            assert!(z.find(name).is_some(), "{name}");
        }
        let profile = text(&z, "profile.json");
        for want in [
            "\t\"CureTime\": 3.15,\n",
            "\t\"SupportCureTime\": 25,\n",
            "\t\"SupportLayerNumber\": 1,\n",
            "\t\"Depth\": 50,\n",
            "\t\"WaitHeight\": 5,\n",
            "\t\"SupportWaitHeight\": 3,\n",
            "\t\t\"UvPwmValue\": \"1\"\n",
        ] {
            assert!(profile.contains(want), "{want:?} in\n{profile}");
        }
        let plate = text(&z, "plate.json");
        assert!(plate.contains("\t\"LayersCount\": 2,\n"), "{plate}");
        assert!(
            plate.contains("\t\"Path\": \"Part \\\"A\\\"\",\n"),
            "{plate}"
        );
        assert!(plate.contains("\t\"PrintEst\": 60,\n"), "{plate}");
        assert!(plate.contains("\t\"ZMax\": 0.1\n"), "{plate}");
        // 2.2 then 5.2 lit pixels of 0.0025 mm², each 0.05 mm thick.
        assert!(
            plate.contains("\t\"TotalSolidArea\": 0.000925,\n"),
            "{plate}"
        );
        // Lit columns 0–5 of a 6 × 3 screen of 50 µm pixels: −0.15…0.15 mm.
        assert!(
            plate.contains("\t\"XMin\": -0.15,\n\t\"XMax\": 0.15,\n"),
            "{plate}"
        );
        let info = text(&z, "info.json");
        assert_eq!(info.matches("\"TotalSolidArea\"").count(), 2);
        assert!(info.contains("\"TotalSolidArea\": 0.0055,"), "{info}");
        assert!(info.contains("\"TotalSolidArea\": 0.013,"), "{info}");
        let meta = text(&z, "meta.json");
        assert!(meta.contains("\"Program\": \"OffGrid Slicer\""), "{meta}");

        let mono = nanodlp(&goo, "x", true, Numbering::default(), &|_| {}).unwrap();
        let z = ZipArchive::parse(&mono).unwrap();
        let (w, h, colour, _) = png_of(&z.read("0.png").unwrap());
        assert_eq!((w, h, colour), (2, 3, 2));
    }

    #[test]
    fn previews_fit_centred_on_black() {
        let goo = sample(1);
        let rgb = preview_rgb(&goo, 10, 4);
        // A white square of 4 × 4 in the middle of 10 × 4.
        let row: Vec<u8> = rgb[..30].to_vec();
        assert_eq!(&row[..9], &[0; 9]);
        assert_eq!(&row[9..21], &[255; 12]);
        assert_eq!(&row[21..], &[0; 9]);
    }

    #[test]
    fn file_time_reads_iso_dates() {
        let goo = sample(1);
        // 2026-12-05T10:20:30Z.
        assert_eq!(file_time_epoch_s(&goo), Some(1_796_466_030));
        let mut other = goo.clone();
        other.header.file_time = crate::bytes::FixedStr::from_text("1970-01-01");
        assert_eq!(file_time_epoch_s(&other), Some(0));
        other.header.file_time = crate::bytes::FixedStr::from_text("2000-03-01");
        assert_eq!(file_time_epoch_s(&other), Some(951_868_800));
        other.header.file_time = crate::bytes::FixedStr::from_text("not a date");
        assert_eq!(file_time_epoch_s(&other), None);
    }
}
