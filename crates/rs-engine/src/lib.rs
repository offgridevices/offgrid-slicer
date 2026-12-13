//! Slicing pipeline: scene meshes → per-layer images → printer file.
//!
//! The default ("classic") engine:
//! * layers are planned from the resin profile up to the highest model or
//!   support (hole objects only paint black, so they add no layers);
//! * each layer is sampled [`rs_slice::CLASSIC_SAMPLE_OFFSET_MM`] below its
//!   top, and a layer whose sample lies at or above the highest point (it
//!   could light nothing) is not planned;
//! * a pixel is lit when its centre is inside the cross-section (non-zero winding);
//! * paint order: models white, hole objects black, supports white;
//! * images are not mirrored: the printer's mirror flags only go into the
//!   file header (the printer applies them). Plate +X runs along increasing
//!   columns and plate +Y along increasing rows;
//! * [`SliceSettings::gpu_pack_shift`] can shift every image by the two
//!   columns some printers' files expect (each output pixel read from two
//!   columns to its right).
//!
//! Optional quality settings: shrink compensation scales the scene about the
//! plate centre and the plate surface before slicing; XY compensation
//! offsets every contour per layer (bottom/elephant-foot value ramping to
//! the normal value, see [`ResinProfile::xy_compensation_for_layer`]);
//! [`ImageEffects`] adds area-coverage anti-aliasing, blur and a grey offset.
//! With all of them off the output is byte-identical to the plain path.
//!
//! Layers are processed in parallel; each worker keeps a sweep over the
//! triangles of every object, and encodes its layers straight from pixel
//! spans, so no full-screen image is ever allocated.

pub mod preview;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rayon::prelude::*;
use rs_core::time::PrintTimeBreakdown;
use rs_core::{ImageEffects, LayerParams, PlannedLayer, PrinterProfile, ResinProfile};
use rs_formats::goo::rle;
use rs_formats::goo::v3::{
    BIG_PREVIEW_LEN, GooV3File, HeaderV3, LayerDefV3, LayerV3, ParamsV3, PrintTotals,
    SMALL_PREVIEW_LEN,
};
use rs_mesh::Mesh;
use rs_raster::{LayerImage, LayerOptions, LayerShapes, PixelGrid, Spans};
use rs_slice::{SliceHealth, SliceIndex, Sweep};

/// How an object's cross-sections are painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Model,
    /// A model kept solid inside: painted like [`ObjectKind::Model`], but
    /// the settings' interior effect (dimmed or hollowed inside) leaves it
    /// alone, like a per-model "2D hollowing" switched off.
    SolidModel,
    /// Painted black over models (drain holes, user hole objects).
    Hole,
    /// Supports and rafts: painted white last.
    Support,
}

impl ObjectKind {
    /// A model, kept solid inside or not.
    pub fn is_model(self) -> bool {
        matches!(self, Self::Model | Self::SolidModel)
    }
}

/// A mesh ready for slicing: plate coordinates in mm, origin at the plate
/// centre, build plate at z = 0.
#[derive(Debug, Clone)]
pub struct SliceObject {
    pub mesh: Arc<Mesh>,
    pub kind: ObjectKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceSettings {
    /// How far below each layer's top it is sampled.
    pub sample_offset_mm: f64,
    /// Shift images by the columns some printers' files expect: output
    /// column `c` shows column `c + 2`, so every image lands 2 pixels
    /// toward -X. On by default; off places the model exactly.
    pub gpu_pack_shift: bool,
    /// Anti-aliasing, blur and grey offset (all off by default).
    pub effects: ImageEffects,
}

/// Columns images are shifted by (see
/// [`SliceSettings::gpu_pack_shift`]).
pub const GPU_PACK_SHIFT_PX: f64 = 2.0;

impl Default for SliceSettings {
    fn default() -> Self {
        Self {
            sample_offset_mm: rs_slice::CLASSIC_SAMPLE_OFFSET_MM,
            gpu_pack_shift: true,
            effects: ImageEffects::default(),
        }
    }
}

/// The printer screen for a profile: plate centre at the screen centre, plate
/// +X along increasing columns, plate +Y along increasing rows.
pub fn printer_grid(printer: &PrinterProfile, settings: &SliceSettings) -> PixelGrid {
    let mut grid = PixelGrid::centered(
        printer.resolution_x,
        printer.resolution_y,
        printer.size_x_mm,
        printer.size_y_mm,
        false,
        false,
    );
    if settings.gpu_pack_shift {
        grid.m[2] -= GPU_PACK_SHIFT_PX;
    }
    grid
}

/// One finished layer.
#[derive(Debug, Clone)]
pub struct SlicedLayer {
    pub planned: PlannedLayer,
    /// GOO V3 encoded image.
    pub image: Vec<u8>,
    pub lit_pixels: u64,
    /// Lit-pixel bounding box `(col_min, row_min, col_max_excl, row_max_excl)`.
    pub bounds: Option<(u32, u32, u32, u32)>,
    pub health: SliceHealth,
}

#[derive(Debug, Clone)]
pub struct SliceOutput {
    pub layers: Vec<SlicedLayer>,
    /// Resin volume (every non-black pixel counts fully).
    pub volume_mm3: f64,
    /// The print-time estimate, as written into the file header.
    pub print_time_s: u32,
    /// Time from the per-layer values the printer will execute
    /// ([`rs_core::time::printer_time`]).
    pub printer_time: PrintTimeBreakdown,
    /// Resin cost in the profile's currency (0 without a price).
    pub resin_cost: f64,
    /// Image effects used (the GOO header records them).
    pub effects: ImageEffects,
    pub grid: PixelGrid,
}

impl SliceOutput {
    /// Layers whose contours did not close cleanly.
    pub fn unhealthy_layers(&self) -> impl Iterator<Item = &SlicedLayer> {
        self.layers.iter().filter(|l| !l.health.is_clean())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    NothingToSlice,
    Cancelled,
    InvalidMesh(String),
    /// A slicing setting or profile value is out of range.
    InvalidSettings(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NothingToSlice => write!(
                f,
                "nothing to slice: the plate is empty or everything is below the plate"
            ),
            Self::Cancelled => write!(f, "slicing was cancelled"),
            Self::InvalidMesh(m) => write!(f, "invalid mesh: {m}"),
            Self::InvalidSettings(m) => write!(f, "invalid settings: {m}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Progress reporting and cancellation for a slicing run.
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    /// Called with (layers done, total layers); may be called from any thread.
    pub progress: &'a (dyn Fn(usize, usize) + Sync),
}

fn validate(objects: &[SliceObject]) -> Result<(), EngineError> {
    for o in objects {
        if o.mesh
            .positions
            .iter()
            .any(|p| !p.iter().all(|v| v.is_finite()))
        {
            return Err(EngineError::InvalidMesh(
                "non-finite vertex coordinates".into(),
            ));
        }
        if let Some(t) = o
            .mesh
            .triangles
            .iter()
            .find(|t| t.iter().any(|&i| i as usize >= o.mesh.positions.len()))
        {
            return Err(EngineError::InvalidMesh(format!(
                "triangle {t:?} indexes a missing vertex"
            )));
        }
    }
    Ok(())
}

/// Highest point of the objects that print (models and supports), mm
/// above the plate. Hole objects only paint black, so they add no layers.
pub fn highest_point(objects: &[SliceObject]) -> f64 {
    objects
        .iter()
        .filter(|o| o.kind != ObjectKind::Hole)
        .map(|o| o.mesh.bounds().max.z)
        .fold(0.0, f64::max)
}

/// The layers to print: planned up to the highest point (after shrink
/// compensation), without the last ones when their sample plane lies at
/// or above that point. Planning until a layer's top reaches the highest
/// point and sampling it 0.01 mm below its top often leaves the last layer
/// empty (for any model whose top, stored in single precision, lies a hair
/// above a whole layer). Such a layer can light nothing yet costs a full
/// exposure and lift; every layer kept is sampled as usual.
fn planned_layers(
    resin: &ResinProfile,
    objects: &[SliceObject],
    settings: &SliceSettings,
    scale_z: f64,
) -> Vec<PlannedLayer> {
    let highest = highest_point(objects) * scale_z;
    let mut planned = rs_core::plan_layers(resin, highest);
    while planned
        .last()
        .is_some_and(|l| l.top_z_mm - settings.sample_offset_mm >= highest)
    {
        planned.pop();
    }
    planned
}

/// Check the settings that change geometry or images.
fn validate_settings(resin: &ResinProfile, settings: &SliceSettings) -> Result<(), EngineError> {
    settings
        .effects
        .validate()
        .map_err(|e| EngineError::InvalidSettings(e.to_string()))?;
    use rs_core::limits::{Limit, SHRINK_PCT, XY_COMPENSATION_MM};
    let check = |name: &str, v: f64, lim: Limit, unit: &str| {
        if lim.contains(v) {
            Ok(())
        } else {
            Err(EngineError::InvalidSettings(format!(
                "{name}: {v} {unit} is out of range (allowed {} to {} {unit})",
                lim.min, lim.max
            )))
        }
    };
    check("shrink_x_pct", resin.shrink_x_pct, SHRINK_PCT, "%")?;
    check("shrink_y_pct", resin.shrink_y_pct, SHRINK_PCT, "%")?;
    check("shrink_z_pct", resin.shrink_z_pct, SHRINK_PCT, "%")?;
    let xy = resin.bottom.xy_compensation_mm;
    check("bottom.xy_compensation_mm", xy, XY_COMPENSATION_MM, "mm")?;
    let xy = resin.normal.xy_compensation_mm;
    check("normal.xy_compensation_mm", xy, XY_COMPENSATION_MM, "mm")?;
    Ok(())
}

/// What every layer of one job shares.
struct Job<'a> {
    resin: &'a ResinProfile,
    settings: &'a SliceSettings,
    grid: &'a PixelGrid,
    /// Shrink compensation scale `(x, y, z)`.
    scale: [f64; 3],
    /// Screen mask at screen resolution, when the printer has one on.
    mask: Option<Vec<u8>>,
}

/// Slice and encode every layer for a GOO V3 printer.
pub fn slice(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    objects: &[SliceObject],
    settings: &SliceSettings,
    control: &Control<'_>,
) -> Result<SliceOutput, EngineError> {
    validate(objects)?;
    validate_settings(resin, settings)?;
    let scale = resin.shrink_scale();
    // Shrink compensation scales the scene about the plate (z = 0).
    let planned = planned_layers(resin, objects, settings, scale[2]);
    if planned.is_empty() || objects.iter().all(|o| o.mesh.is_empty()) {
        return Err(EngineError::NothingToSlice);
    }
    let grid = printer_grid(printer, settings);
    let job = Job {
        resin,
        settings,
        grid: &grid,
        scale,
        mask: screen_mask(printer, &grid)?,
    };
    let indexes: Vec<(SliceIndex<'_>, ObjectKind)> = objects
        .iter()
        .map(|o| (SliceIndex::new(&o.mesh), o.kind))
        .collect();
    let done = AtomicUsize::new(0);
    let total = planned.len();
    let threads = rayon::current_num_threads().max(1);
    // Small contiguous chunks: sweeps stay cheap and work stays balanced.
    let chunk = total.div_ceil(threads * 8).max(1);
    let layers: Vec<Result<Vec<SlicedLayer>, EngineError>> = planned
        .par_chunks(chunk)
        .map(|part| {
            let mut sweeps = Sweeps::new(&indexes, &job);
            let mut out = Vec::with_capacity(part.len());
            for layer in part {
                if control.cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                out.push(render_layer(layer, &job, &mut sweeps));
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                (control.progress)(n, total);
            }
            Ok(out)
        })
        .collect();
    let mut all = Vec::with_capacity(total);
    for part in layers {
        all.extend(part?);
    }
    let pixel_area = printer.pixel_area_mm2();
    let volume_mm3 = all
        .iter()
        .map(|l| l.lit_pixels as f64 * pixel_area * l.planned.height_mm)
        .sum();
    let print_time_s = rs_core::time::print_time_s(resin, &planned);
    let printer_time =
        rs_core::time::printer_time(&rs_core::layer_params(printer, resin, &planned));
    Ok(SliceOutput {
        layers: all,
        volume_mm3,
        print_time_s,
        printer_time,
        resin_cost: resin.cost_for_volume(volume_mm3),
        effects: settings.effects,
        grid,
    })
}

/// The printer's screen mask at screen resolution, when it has one on.
fn screen_mask(printer: &PrinterProfile, grid: &PixelGrid) -> Result<Option<Vec<u8>>, EngineError> {
    if !printer.lcd_mask.enabled {
        return Ok(None);
    }
    printer
        .lcd_mask
        .validate()
        .map_err(|e| EngineError::InvalidSettings(format!("screen mask: {e}")))?;
    Ok(Some(printer.lcd_mask.screen(grid.width, grid.height)))
}

/// The one layer printed at height `z_mm` (the first whose top is at or
/// above it), exactly as [`slice`] makes it; `None` above the last layer.
pub fn slice_layer_at(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    objects: &[SliceObject],
    settings: &SliceSettings,
    z_mm: f64,
) -> Result<Option<SlicedLayer>, EngineError> {
    validate(objects)?;
    validate_settings(resin, settings)?;
    let scale = resin.shrink_scale();
    let planned = planned_layers(resin, objects, settings, scale[2]);
    let Some(layer) = planned.iter().find(|l| l.top_z_mm >= z_mm - 1e-9) else {
        return Ok(None);
    };
    let grid = printer_grid(printer, settings);
    let job = Job {
        resin,
        settings,
        grid: &grid,
        scale,
        mask: screen_mask(printer, &grid)?,
    };
    let indexes: Vec<(SliceIndex<'_>, ObjectKind)> = objects
        .iter()
        .map(|o| (SliceIndex::new(&o.mesh), o.kind))
        .collect();
    let mut sweeps = Sweeps::new(&indexes, &job);
    Ok(Some(render_layer(layer, &job, &mut sweeps)))
}

/// Sweeps through the objects for a run of rising layers: one per object
/// at the layer's height, and, for an interior effect, one per model at
/// each of [`NEAR_SKIN`]'s heights around it, so none starts again from
/// the bottom.
struct Sweeps<'a, 'm> {
    at: Vec<(Sweep<'a, 'm>, ObjectKind)>,
    near: Vec<Vec<Sweep<'a, 'm>>>,
}

/// Where the interior effect looks above and below a layer, in skins.
const NEAR_SKIN: [f64; 4] = [-1.0, -0.5, 0.5, 1.0];

impl<'a, 'm> Sweeps<'a, 'm> {
    fn new(indexes: &'a [(SliceIndex<'m>, ObjectKind)], job: &Job<'_>) -> Self {
        let models = || {
            indexes
                .iter()
                .filter(|(_, k)| *k == ObjectKind::Model)
                .map(|(ix, _)| Sweep::new(ix))
                .collect()
        };
        let near = interior_of(&job.settings.effects).map_or(0, |_| NEAR_SKIN.len());
        Self {
            at: indexes.iter().map(|(ix, k)| (Sweep::new(ix), *k)).collect(),
            near: (0..near).map(|_| models()).collect(),
        }
    }
}

fn render_layer(layer: &PlannedLayer, job: &Job<'_>, sweeps: &mut Sweeps<'_, '_>) -> SlicedLayer {
    let [sx, sy, sz] = job.scale;
    let z = (layer.top_z_mm - job.settings.sample_offset_mm) / sz;
    let scaled = |contours: Vec<rs_slice::Contour>| {
        contours.into_iter().map(move |mut c| {
            if sx != 1.0 || sy != 1.0 {
                for p in &mut c.points {
                    *p = [p[0] * sx, p[1] * sy];
                }
            }
            c.points
        })
    };
    let mut shapes = LayerShapes {
        z_mm: layer.top_z_mm,
        ..LayerShapes::default()
    };
    let mut health = SliceHealth::default();
    for (sweep, kind) in sweeps.at.iter_mut() {
        let s = sweep.slice(z);
        health.bridged_gaps += s.health.bridged_gaps;
        health.open_chains += s.health.open_chains;
        let rings = scaled(s.contours);
        match kind {
            ObjectKind::Model => shapes.body.extend(rings),
            ObjectKind::SolidModel => {
                let rings: Vec<_> = rings.collect();
                shapes.solid.extend(rings.iter().cloned());
                shapes.body.extend(rings);
            }
            ObjectKind::Hole => shapes.holes.extend(rings),
            ObjectKind::Support => shapes.supports.extend(rings),
        }
    }
    let effects = &job.settings.effects;
    let interior = interior_of(effects);
    if let Some(inside) = &interior {
        // The model a skin's thickness (and half of one) above and below.
        let skin = inside.skin_mm / sz;
        for (share, models) in NEAR_SKIN.iter().zip(&mut sweeps.near) {
            if skin == 0.0 {
                continue;
            }
            let mut rings = Vec::new();
            for sweep in models {
                rings.extend(scaled(sweep.slice(z + share * skin).contours));
            }
            shapes.body_near.push(rings);
        }
    }
    let options = layer_options(effects, job.resin, layer.index);
    let image = rs_raster::render_layer(&shapes, job.grid, &options);
    let enc = match (&image, &job.mask) {
        (_, Some(mask)) => encode_runs(&rs_core::mask::apply(&image.runs(), mask)),
        (LayerImage::Binary(spans), None) => encode_spans(spans),
        (LayerImage::Grey(g), None) => encode_runs(&g.runs),
    };
    SlicedLayer {
        planned: *layer,
        image: enc.data,
        lit_pixels: enc.lit_pixels,
        bounds: image.bounds(),
        health,
    }
}

/// How layer `index` is drawn, from the image effects and the resin's
/// compensation (the settings cards draw their pictures with it too).
pub fn layer_options(
    effects: &rs_core::ImageEffects,
    resin: &ResinProfile,
    index: u32,
) -> LayerOptions {
    let comp = resin.xy_compensation_for_layer(index);
    LayerOptions {
        compensation_mm: comp.offset_mm,
        rim_grey: comp.rim_grey as f32,
        compensate_supports: resin.compensate_supports,
        aa_levels: effects.anti_aliasing.level(),
        hd_aa: effects.hd_anti_aliasing,
        blur_px: effects.blur_px,
        dilate_blur: effects.dilate_blur,
        grey_offset_pct: effects.grey_offset_pct.min(100),
        effects_on_supports: effects.effects_on_supports,
        interior: interior_of(effects),
    }
}

/// The interior effect the settings ask for, if any.
fn interior_of(e: &rs_core::ImageEffects) -> Option<rs_raster::Interior> {
    let fill = match e.interior {
        rs_core::InteriorMode::Solid => return None,
        rs_core::InteriorMode::Dim => {
            return Some(rs_raster::Interior {
                wall_mm: f64::from(e.interior_wall_um) / 1000.0,
                skin_mm: f64::from(e.interior_skin_um) / 1000.0,
                fill: rs_raster::InteriorFill::Dim(f32::from(e.interior_dim_pct.min(100)) / 100.0),
            });
        }
        rs_core::InteriorMode::Grid => rs_raster::WallPattern::Grid,
        rs_core::InteriorMode::Diagonal => rs_raster::WallPattern::Diagonal,
        rs_core::InteriorMode::Lattice => rs_raster::WallPattern::Lattice,
        rs_core::InteriorMode::Gyroid => rs_raster::WallPattern::Gyroid,
    };
    let fill = rs_raster::InteriorFill::Walls {
        pattern: fill,
        pitch_mm: f64::from(e.infill_pitch_um) / 1000.0,
        line_mm: f64::from(e.infill_line_um) / 1000.0,
    };
    Some(rs_raster::Interior {
        wall_mm: f64::from(e.interior_wall_um) / 1000.0,
        skin_mm: f64::from(e.interior_skin_um) / 1000.0,
        fill,
    })
}

/// GOO V3 encode a binary layer straight from its spans.
pub fn encode_spans(spans: &Spans) -> rle::EncodedLayer {
    encode_runs(&spans.runs())
}

/// GOO V3 encode a layer from row-major `(value, length)` runs.
pub fn encode_runs(runs: &[(u8, u64)]) -> rle::EncodedLayer {
    rle::encode_pairs(
        runs.iter().copied(),
        runs.len(),
        rle::EncodeOptions::default(),
    )
}

/// Text written into the file header.
#[derive(Debug, Clone)]
pub struct FileInfo {
    pub software_name: String,
    pub software_version: String,
    /// UTC `YYYY-MM-DDTHH:MM:SS.mmmZ`.
    pub created_iso: String,
    /// 116×116 and 290×290 RGB565 big-endian previews; black when `None`.
    pub small_preview: Option<Vec<u8>>,
    pub big_preview: Option<Vec<u8>>,
}

/// Assemble a GOO V3 file from sliced layers.
pub fn build_goo_v3(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    out: &SliceOutput,
    info: &FileInfo,
) -> GooV3File {
    let mut file = goo_v3_head(printer, resin, out, info);
    for (l, s) in file.layers.iter_mut().zip(&out.layers) {
        l.data = s.image.clone();
    }
    file
}

/// The GOO V3 file of `out` as bytes, written straight from its layer
/// images (no copy of them in between), and where each layer's image lies
/// in the bytes.
pub fn goo_v3_bytes(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    out: &SliceOutput,
    info: &FileInfo,
) -> (Vec<u8>, Vec<std::ops::Range<usize>>) {
    goo_v3_head(printer, resin, out, info).to_bytes_with(|k| &out.layers[k].image)
}

/// [`goo_v3_bytes`] written to `w` as it is made, without the whole file
/// in memory.
pub fn write_goo_v3(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    out: &SliceOutput,
    info: &FileInfo,
    w: &mut impl std::io::Write,
) -> std::io::Result<()> {
    goo_v3_head(printer, resin, out, info)
        .write_with(w, |k| &out.layers[k].image)
        .map(|_| ())
}

/// [`build_goo_v3`] with the layer images left empty.
fn goo_v3_head(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    out: &SliceOutput,
    info: &FileInfo,
) -> GooV3File {
    let planned: Vec<PlannedLayer> = out.layers.iter().map(|l| l.planned).collect();
    let params: Vec<LayerParams> = rs_core::layer_params(printer, resin, &planned);
    let fit = |p: &Option<Vec<u8>>, len: usize| match p {
        Some(v) if v.len() == len => v.clone(),
        _ => vec![0; len],
    };
    let mut header = HeaderV3::from_profiles(
        &info.software_name,
        &info.software_version,
        &info.created_iso,
        printer,
        resin,
    );
    // Plain images write the fixed 8 / 1 / 1; the real settings are
    // recorded when effects are used.
    if out.effects.is_active() {
        header.anti_aliasing_level = u16::from(out.effects.anti_aliasing.level());
        header.grey_level = 1;
        header.blur_level = out.effects.blur_px as u16;
    }
    GooV3File {
        header,
        small_preview: fit(&info.small_preview, SMALL_PREVIEW_LEN),
        big_preview: fit(&info.big_preview, BIG_PREVIEW_LEN),
        params: ParamsV3::from_profiles(
            printer,
            resin,
            PrintTotals {
                layer_count: out.layers.len() as u32,
                print_time_s: out.print_time_s,
                volume_mm3: out.volume_mm3,
            },
        ),
        layers: out
            .layers
            .iter()
            .zip(&params)
            .map(|(_, p)| LayerV3 {
                def: LayerDefV3::from_layer(p),
                data: Vec::new(),
            })
            .collect(),
    }
}

/// Current UTC time as `YYYY-MM-DDTHH:MM:SS.mmmZ` (no time-zone database needed).
pub fn now_iso_utc() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    iso_utc(d.as_secs() as i64, d.subsec_millis())
}

/// Today's date where the user is, `YYYY-MM-DD` (UTC where the time zone
/// cannot be read).
pub fn today_local() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    iso_utc(secs + local_offset_s(), 0)[..10].to_string()
}

/// How far the user's clock is ahead of UTC now, seconds (0 where it
/// cannot be read).
#[cfg(target_os = "macos")]
pub fn local_offset_s() -> i64 {
    objc2_foundation::NSTimeZone::localTimeZone().secondsFromGMT() as i64
}

#[cfg(windows)]
pub fn local_offset_s() -> i64 {
    rs_windows::utc_offset_s().unwrap_or(0)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn local_offset_s() -> i64 {
    0
}

/// Format seconds since 1970 (UTC) plus milliseconds.
pub fn iso_utc(secs: i64, millis: u32) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (proleptic Gregorian), after Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod bench_dump;

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::{Vec3, cuboid};

    fn quiet() -> (AtomicBool, impl Fn(usize, usize) + Sync) {
        (AtomicBool::new(false), |_: usize, _: usize| {})
    }

    #[test]
    fn iso_time_format() {
        assert_eq!(iso_utc(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(1_796_418_966, 931), "2026-12-04T21:16:06.931Z");
        // Local time is never more than 14 hours from UTC.
        assert!(local_offset_s().abs() <= 14 * 3600);
        assert_eq!(today_local().len(), 10);
    }

    #[test]
    fn cube_slices_to_expected_pixels_and_volume() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        // 1.9 × 2.4 × 1.0 mm block = 100 × 100 pixels, 20 layers.
        let mesh = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.9, 2.4, 1.0));
        let objects = [SliceObject {
            mesh: Arc::new(mesh),
            kind: ObjectKind::Model,
        }];
        let (cancel, progress) = quiet();
        let out = slice(
            &printer,
            &resin,
            &objects,
            &SliceSettings::default(),
            &Control {
                cancel: &cancel,
                progress: &progress,
            },
        )
        .unwrap();
        assert_eq!(out.layers.len(), 20);
        for l in &out.layers {
            assert_eq!(l.lit_pixels, 100 * 100, "layer {}", l.planned.index);
            assert!(l.health.is_clean());
        }
        assert!(
            (out.volume_mm3 - 1.9 * 2.4 * 1.0).abs() < 1e-6,
            "{}",
            out.volume_mm3
        );
        // Plate centre is the image centre; +X → columns, +Y → rows; the
        // default GPU packing shift moves it 2 columns toward -X.
        let (c0, r0, c1, r1) = out.layers[0].bounds.unwrap();
        assert_eq!((c0, c1), (5758, 5858));
        assert_eq!((r0, r1), (2560, 2660));
        let exact = SliceSettings {
            gpu_pack_shift: false,
            ..SliceSettings::default()
        };
        let out_exact = slice(
            &printer,
            &resin,
            &objects,
            &exact,
            &Control {
                cancel: &cancel,
                progress: &progress,
            },
        )
        .unwrap();
        assert_eq!(
            out_exact.layers[0].bounds.unwrap(),
            (5760, 2560, 5860, 2660)
        );
        // Every layer round-trips through the GOO codec.
        let file = build_goo_v3(
            &printer,
            &resin,
            &out,
            &FileInfo {
                software_name: "OffGrid Slicer".into(),
                software_version: "0.1.0".into(),
                created_iso: iso_utc(0, 0),
                small_preview: None,
                big_preview: None,
            },
        );
        let back = GooV3File::parse(&file.to_bytes()).unwrap();
        assert_eq!(back.check_layers(4).unwrap(), vec![10_000; 20]);
    }

    #[test]
    fn holes_and_supports_paint_order() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let model = cuboid(Vec3::new(-1.9, -2.4, 0.0), Vec3::new(1.9, 2.4, 0.5)); // 200 × 200 px
        let hole = cuboid(Vec3::new(-0.95, -1.2, 0.0), Vec3::new(0.95, 1.2, 0.5)); // 100 × 100 px
        let support = cuboid(Vec3::new(-0.19, -0.24, 0.0), Vec3::new(0.19, 0.24, 0.5)); // 20 × 20 px
        let objects = [
            SliceObject {
                mesh: Arc::new(model),
                kind: ObjectKind::Model,
            },
            SliceObject {
                mesh: Arc::new(hole),
                kind: ObjectKind::Hole,
            },
            SliceObject {
                mesh: Arc::new(support),
                kind: ObjectKind::Support,
            },
        ];
        let (cancel, progress) = quiet();
        let out = slice(
            &printer,
            &resin,
            &objects,
            &SliceSettings::default(),
            &Control {
                cancel: &cancel,
                progress: &progress,
            },
        )
        .unwrap();
        assert_eq!(out.layers[3].lit_pixels, 40_000 - 10_000 + 400);
    }

    fn run(resin: &ResinProfile, objects: &[SliceObject], settings: &SliceSettings) -> SliceOutput {
        let (cancel, progress) = quiet();
        slice(
            &PrinterProfile::elegoo_saturn_4_ultra(),
            resin,
            objects,
            settings,
            &Control {
                cancel: &cancel,
                progress: &progress,
            },
        )
        .unwrap()
    }

    fn model(mesh: rs_mesh::Mesh) -> Vec<SliceObject> {
        vec![SliceObject {
            mesh: Arc::new(mesh),
            kind: ObjectKind::Model,
        }]
    }

    fn decode(layer: &SlicedLayer) -> Vec<u8> {
        rs_formats::goo::rle::decode(&layer.image, 11520 * 5120).unwrap()
    }

    #[test]
    fn anti_aliasing_greys_edges_and_keeps_area() {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        // Block whose sides fall mid-pixel: 1.9 × 2.4 mm shifted by a third of a pixel.
        let objects = model(cuboid(
            Vec3::new(0.0063, 0.008, 0.0),
            Vec3::new(1.9063, 2.408, 0.5),
        ));
        let plain = run(&resin, &objects, &SliceSettings::default());
        let mut settings = SliceSettings::default();
        settings.effects.anti_aliasing = rs_core::AntiAliasing::X8;
        // A straight-sided block has no stair steps: the default ramps
        // leave its sides alone (only the corners soften).
        let stairs = run(&resin, &objects, &settings);
        let sides = decode(&stairs.layers[5]);
        let soft = sides.iter().filter(|&&v| v != 0 && v != 255).count();
        assert!(soft > 0 && soft < 200, "{soft}");
        // HD measures coverage.
        settings.effects.hd_anti_aliasing = true;
        let aa = run(&resin, &objects, &settings);
        let img = decode(&aa.layers[5]);
        let grey: Vec<u8> = img
            .iter()
            .copied()
            .filter(|&v| v != 0 && v != 255)
            .collect();
        assert!(!grey.is_empty());
        // Coverage of the 1/3-pixel edges rounds to 3/8 or 5/8 (96 or 159).
        assert!(
            grey.iter()
                .all(|&v| [32u8, 64, 96, 128, 159, 191, 223].contains(&v))
        );
        let area: f64 = img.iter().map(|&v| f64::from(v) / 255.0).sum();
        assert!((area - 100.0 * 100.0).abs() < 60.0, "{area}");
        // Grey pixels count fully towards the volume.
        assert!(aa.volume_mm3 > plain.volume_mm3);
        // The header records the effects; the default keeps the fixed constants.
        let info = FileInfo {
            software_name: "OffGrid Slicer".into(),
            software_version: "0.1.0".into(),
            created_iso: iso_utc(0, 0),
            small_preview: None,
            big_preview: None,
        };
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let h = build_goo_v3(&printer, &resin, &aa, &info).header;
        assert_eq!(
            (h.anti_aliasing_level, h.grey_level, h.blur_level),
            (8, 1, 0)
        );
        let h = build_goo_v3(&printer, &resin, &plain, &info).header;
        assert_eq!(
            (h.anti_aliasing_level, h.grey_level, h.blur_level),
            (8, 1, 1)
        );
        // Encoded grey layers round-trip through the codec.
        let file = build_goo_v3(&printer, &resin, &aa, &info);
        let back = GooV3File::parse(&file.to_bytes()).unwrap();
        let lit = back.check_layers(4).unwrap();
        assert_eq!(lit[5], aa.layers[5].lit_pixels);
    }

    #[test]
    fn interior_dims_or_hollows_between_skins() {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let objects = model(cuboid(Vec3::new(-5.0, -5.0, 0.0), Vec3::new(5.0, 5.0, 4.0)));
        let solid = run(&resin, &objects, &SliceSettings::default());
        let n = solid.layers.len();
        let (mid, top) = (n / 2, n - 1);
        let mut settings = SliceSettings::default();
        settings.effects.interior = rs_core::InteriorMode::Grid;
        let grid = run(&resin, &objects, &settings);
        // Bottom and top skins stay solid; the middle keeps walls only.
        for k in [0, 5, top - 5, top] {
            assert_eq!(
                grid.layers[k].lit_pixels, solid.layers[k].lit_pixels,
                "layer {k}"
            );
        }
        let share = grid.layers[mid].lit_pixels as f64 / solid.layers[mid].lit_pixels as f64;
        assert!(share > 0.3 && share < 0.8, "{share}");
        assert!(grid.volume_mm3 < solid.volume_mm3 * 0.9);
        // Patterns that change with height: a lattice has floors of grid
        // between layers of bare beams; a gyroid differs layer to layer.
        settings.effects.infill_pitch_um = 1000;
        settings.effects.infill_line_um = 300;
        for mode in [
            rs_core::InteriorMode::Lattice,
            rs_core::InteriorMode::Gyroid,
        ] {
            settings.effects.interior = mode;
            let out = run(&resin, &objects, &settings);
            // Only the layers clear of the skins, where the grid hollows.
            let hollow: Vec<usize> = (0..n)
                .filter(|&k| grid.layers[k].lit_pixels * 10 < solid.layers[k].lit_pixels * 9)
                .collect();
            let lit = |k: usize| out.layers[k].lit_pixels;
            let lo = hollow.iter().map(|&k| lit(k)).min().unwrap();
            let hi = hollow.iter().map(|&k| lit(k)).max().unwrap();
            assert!(hi < solid.layers[mid].lit_pixels, "{mode:?}");
            // 0.25 mm up, a quarter of the pattern on: not the same image.
            let k = hollow[0];
            assert!(hollow.contains(&(k + 5)), "{hollow:?}");
            assert_ne!(
                decode(&out.layers[k]),
                decode(&out.layers[k + 5]),
                "{mode:?}"
            );
            if mode == rs_core::InteriorMode::Lattice {
                assert!(lo * 11 < hi * 10, "{lo}..{hi}");
            }
        }
        // Dimming lights the inside at 70 %.
        settings.effects.interior = rs_core::InteriorMode::Dim;
        let dim = run(&resin, &objects, &settings);
        let img = decode(&dim.layers[mid]);
        let dimmed = img.iter().filter(|&&v| v == 179).count();
        // 10 mm square less a 1.5 mm wall each side: about 7 × 7 mm.
        let expected = 7.0 * 7.0 / (0.019 * 0.024);
        assert!(
            (dimmed as f64 - expected).abs() < expected * 0.03,
            "{dimmed} vs {expected}"
        );
        assert_eq!(
            decode(&dim.layers[top])
                .iter()
                .filter(|&&v| v == 179)
                .count(),
            0
        );
    }

    #[test]
    fn xy_compensation_per_layer_and_elephant_foot() {
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        // 100 × 100 px block; bottom layers shrink 0.095 mm (5 px in X, ≈4 px
        // in Y), ramping to a normal grow of 0.038 mm (2 px in X).
        resin.bottom.xy_compensation_mm = -0.095;
        resin.normal.xy_compensation_mm = 0.038;
        let objects = model(cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.9, 2.4, 1.0)));
        let out = run(&resin, &objects, &SliceSettings::default());
        let size = |l: &SlicedLayer| {
            let (c0, r0, c1, r1) = l.bounds.unwrap();
            (c1 - c0, r1 - r0)
        };
        assert_eq!(size(&out.layers[0]), (90, 92));
        assert_eq!(size(&out.layers[3]), (90, 92));
        // Last transition layer and later: +0.038 mm.
        assert_eq!(size(&out.layers[9]), (104, 104));
        assert_eq!(size(&out.layers[19]), (104, 104));
        // In between it ramps.
        let w: Vec<u32> = (3..=9).map(|i| size(&out.layers[i]).0).collect();
        assert!(w.windows(2).all(|p| p[0] <= p[1]), "{w:?}");
    }

    #[test]
    fn shrink_compensation_scales_the_scene() {
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        resin.shrink_x_pct = 110.0;
        resin.shrink_y_pct = 104.0;
        resin.shrink_z_pct = 102.0;
        let objects = model(cuboid(
            Vec3::new(-0.95, -1.2, 0.0),
            Vec3::new(0.95, 1.2, 1.0),
        ));
        let out = run(&resin, &objects, &SliceSettings::default());
        // 1.02 mm in 50 µm layers: a 21st, sampled at 1.04 mm, would be
        // above the top.
        assert_eq!(out.layers.len(), 20);
        let (c0, r0, c1, r1) = out.layers[10].bounds.unwrap();
        assert_eq!((c1 - c0, r1 - r0), (110, 104));
        resin.shrink_z_pct = 10.0;
        let (cancel, progress) = quiet();
        let err = slice(
            &PrinterProfile::elegoo_saturn_4_ultra(),
            &resin,
            &objects,
            &SliceSettings::default(),
            &Control {
                cancel: &cancel,
                progress: &progress,
            },
        )
        .unwrap_err();
        assert!(matches!(err, EngineError::InvalidSettings(_)), "{err}");
    }

    #[test]
    fn screen_mask_dims_bright_areas() {
        let mut printer = PrinterProfile::elegoo_saturn_4_ultra();
        printer.lcd_mask = rs_core::mask::LcdMask {
            enabled: true,
            cols: 2,
            rows: 1,
            // The first half of the screen is twice as bright.
            readings: vec![100.0, 50.0],
        };
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let objects = model(cuboid(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.5)));
        let (cancel, progress) = quiet();
        let control = Control {
            cancel: &cancel,
            progress: &progress,
        };
        let out = slice(
            &printer,
            &resin,
            &objects,
            &SliceSettings::default(),
            &control,
        )
        .unwrap();
        let img = decode(&out.layers[5]);
        let lit: Vec<u8> = img.iter().copied().filter(|&v| v > 0).collect();
        // Mid-screen the two cells blend to 75 % (191); the block is
        // 2 mm wide, so it stays within a few levels of that and gets
        // brighter toward the dim half.
        assert!(
            lit.iter().all(|&v| (186..=196).contains(&v)),
            "{:?}",
            (lit.iter().min(), lit.iter().max())
        );
        let row = img
            .chunks(11520)
            .find(|r| r.iter().any(|&v| v > 0))
            .unwrap();
        let cols: Vec<usize> = (0..11520).filter(|&c| row[c] > 0).collect();
        assert!(row[cols[0]] < row[*cols.last().unwrap()]);
        // Same pixels lit as without the mask.
        printer.lcd_mask.enabled = false;
        let plain = slice(
            &printer,
            &resin,
            &objects,
            &SliceSettings::default(),
            &control,
        )
        .unwrap();
        assert_eq!(plain.layers[5].lit_pixels, out.layers[5].lit_pixels);
        // An enabled mask with a bad reading is refused.
        printer.lcd_mask.enabled = true;
        printer.lcd_mask.readings[1] = 0.0;
        let err = slice(
            &printer,
            &resin,
            &objects,
            &SliceSettings::default(),
            &control,
        )
        .unwrap_err();
        assert!(matches!(err, EngineError::InvalidSettings(_)), "{err}");
    }

    #[test]
    fn blur_and_grey_offset() {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let objects = model(cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.9, 2.4, 0.5)));
        let mut settings = SliceSettings::default();
        settings.effects.blur_px = 2;
        settings.effects.grey_offset_pct = 20;
        let out = run(&resin, &objects, &settings);
        let img = decode(&out.layers[5]);
        let vals: std::collections::BTreeSet<u8> = img.iter().copied().collect();
        // Nothing between black and the 20 % floor (51).
        assert!(vals.iter().all(|&v| v == 0 || v >= 51), "{vals:?}");
        assert!(vals.len() > 4);
    }

    #[test]
    fn models_kept_solid_skip_the_interior_effect() {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let a = cuboid(Vec3::new(-12.0, -5.0, 0.0), Vec3::new(-2.0, 5.0, 4.0));
        let b = cuboid(Vec3::new(2.0, -5.0, 0.0), Vec3::new(12.0, 5.0, 4.0));
        let objects = |b_kind| {
            [
                SliceObject {
                    mesh: Arc::new(a.clone()),
                    kind: ObjectKind::Model,
                },
                SliceObject {
                    mesh: Arc::new(b.clone()),
                    kind: b_kind,
                },
            ]
        };
        let mut settings = SliceSettings::default();
        settings.effects.interior = rs_core::InteriorMode::Dim;
        let both = run(&resin, &objects(ObjectKind::Model), &settings);
        let one = run(&resin, &objects(ObjectKind::SolidModel), &settings);
        let mid = both.layers.len() / 2;
        let dimmed = |out: &SliceOutput| {
            decode(&out.layers[mid])
                .iter()
                .filter(|&&v| v == 179)
                .count()
        };
        // Only the left box is dimmed; the right one is lit through.
        assert_eq!(dimmed(&one) * 2, dimmed(&both));
        let lit = |out: &SliceOutput| {
            decode(&out.layers[mid])
                .iter()
                .filter(|&&v| v == 255)
                .count()
        };
        assert_eq!(lit(&one) - lit(&both), dimmed(&one));
        // With no interior effect, a model kept solid slices like any other.
        let plain = SliceSettings::default();
        assert_eq!(
            run(&resin, &objects(ObjectKind::Model), &plain).layers[mid].image,
            run(&resin, &objects(ObjectKind::SolidModel), &plain).layers[mid].image
        );
    }

    #[test]
    fn one_layer_matches_the_whole_slice() {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let objects = model(cuboid(Vec3::new(-3.0, -2.0, 0.0), Vec3::new(4.0, 5.0, 2.0)));
        let mut settings = SliceSettings::default();
        settings.effects.interior = rs_core::InteriorMode::Dim;
        let all = run(&resin, &objects, &settings);
        for k in [0, 7, all.layers.len() - 1] {
            let top = all.layers[k].planned.top_z_mm;
            // Anywhere in the layer gives that layer.
            for z in [top, top - 0.02] {
                let one = slice_layer_at(&printer, &resin, &objects, &settings, z)
                    .unwrap()
                    .expect("a layer");
                assert_eq!(one.planned.index as usize, k);
                assert_eq!(one.image, all.layers[k].image, "layer {k}");
            }
        }
        assert!(
            slice_layer_at(&printer, &resin, &objects, &settings, 2.5)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cost_and_printer_time() {
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        resin.price = 40.0;
        let objects = model(cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.9, 2.4, 1.0)));
        let out = run(&resin, &objects, &SliceSettings::default());
        assert!((out.resin_cost - 40.0 * out.volume_mm3 / 1e6).abs() < 1e-12);
        let file = build_goo_v3(
            &PrinterProfile::elegoo_saturn_4_ultra(),
            &resin,
            &out,
            &FileInfo {
                software_name: "OffGrid Slicer".into(),
                software_version: "0.1.0".into(),
                created_iso: iso_utc(0, 0),
                small_preview: None,
                big_preview: None,
            },
        );
        assert_eq!(file.params.price, out.resin_cost as f32);
        // 20 layers: 4 × 25 s + ramp + 10 × 3.15 s, rests 4 × 3 s + 16 × 1 s.
        let t = out.printer_time;
        assert!((t.waits_s - 28.0).abs() < 1e-9);
        assert_eq!(t.moves_s, 0.0);
        assert!(t.total_s() > 200.0);
    }

    #[test]
    fn cancellation_and_empty_plate() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let (cancel, progress) = quiet();
        let ctl = Control {
            cancel: &cancel,
            progress: &progress,
        };
        assert_eq!(
            slice(&printer, &resin, &[], &SliceSettings::default(), &ctl).unwrap_err(),
            EngineError::NothingToSlice
        );
        cancel.store(true, Ordering::Relaxed);
        let objects = [SliceObject {
            mesh: Arc::new(cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0))),
            kind: ObjectKind::Model,
        }];
        assert_eq!(
            slice(&printer, &resin, &objects, &SliceSettings::default(), &ctl).unwrap_err(),
            EngineError::Cancelled
        );
    }
}
