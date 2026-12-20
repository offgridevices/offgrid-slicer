//! Automatic supports: every island and every overhang flatter than a set
//! angle gets a support, spaced so the overhang is held.
//!
//! * **Islands** — regions of a layer that touch nothing in the layer below
//!   — are found by slicing the model at every printed layer (`layer_mm`),
//!   filling each layer on an `island_step_mm` grid and comparing
//!   connected regions with the layer below. This copes with the noisy local minima of scanned meshes.
//!   A region holding pieces that the layer's exact outline shows apart
//!   (closer than a grid cell) gives one island per piece.
//! * **Overhangs** come from the same layers: a cell filled for the first
//!   time that lies further from the layer `min_gap_mm` below than
//!   `overhang_angle_deg` lets the model grow sideways over that height.
//!   The tip goes on the underside entered by an upward ray there.
//! * **Ledges** too narrow for that (the underside of raised lettering) get
//!   tips at the same spacing where those can stand on the plate.
//! * Candidates are thinned greedily, islands first and then lowest first.
//!   Every island keeps its own tip; overhang tips stand
//!   `spacing_mm` apart per plate area, so on a slope they sit further
//!   apart along it (up to twice as far at 60° from straight down).
//! * Each tip gets a shaft to the plate, or to the model if the model is in
//!   the way ([`support_at`]). A tip whose contact cone would run into the
//!   model is tried straight down, then tipped 30° each way, then as a
//!   mini support to the model just below, and dropped (with a note) if
//!   none fits.
//!
//! The result depends only on the inputs (no randomness, stable ordering).

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::BuildOptions;
use crate::branch::{ParentingOptions, auto_parent};
use crate::budget::LoadBudget;
use crate::layers::{
    Candidate, IslandStart, LayerStack, SpatialHash, normal_of, sort_low_first, surface_at,
};
use crate::place::{place_tip, support_fits, tip_settings};
use crate::preset::SupportPreset;
use crate::quality::{Quality, QualityOptions, TWO_TIPS_HOLD_MM, one_tip_holds_mm};

/// How to place automatic supports.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoSupportOptions {
    /// Shapes of the supports (usually a preset's).
    pub settings: SupportSettings,
    /// Distance between tips on a flat overhang, mm (further apart along
    /// slopes, see the module notes).
    pub spacing_mm: f64,
    /// Surfaces facing down and flatter than this (degrees from
    /// horizontal) need support. The default is 50: "ignore overhangs
    /// under 40°" measured from vertical is 90 − 40 from horizontal.
    pub overhang_angle_deg: f64,
    /// Support regions that start in mid-air.
    pub support_islands: bool,
    /// Support overhangs (off: islands only).
    pub support_overhangs: bool,
    /// Islands smaller than this in their first layer get no support, mm²
    /// (scan noise and specks that print fine).
    pub min_island_area_mm2: f64,
    /// Shapes for island supports, if different from `settings` (islands
    /// carry a whole region from its first layer, so they are often made
    /// heavier).
    pub island_settings: Option<SupportSettings>,
    /// Closest two island tips may be, mm.
    pub min_tip_spacing_mm: f64,
    /// Air needed below an overhang for a support to fit, and the height
    /// over which sideways growth is measured, mm.
    pub min_gap_mm: f64,
    /// Grid cell of island and overhang detection, and its layer step
    /// unless `layer_mm` is finer, mm.
    pub island_step_mm: f64,
    /// The print's layer height, mm: islands are looked for in every
    /// printed layer, so none that lasts a single layer is missed.
    pub layer_mm: f64,
    /// Merge nearby supports into trees (auto-parenting): short supports
    /// branch off taller neighbours. `None` (the default for the
    /// auto-support presets) leaves every support standing alone.
    /// When set, the result's supports get provisional ids `auto-0`,
    /// `auto-1`, … that parent links refer to; rename them with
    /// [`crate::assign_ids`].
    pub parenting: Option<ParentingOptions>,
    /// Lean shafts that would stand on the model around it to the plate,
    /// at most this many degrees from vertical (35° by default), so the
    /// model is left unmarked. `None` stands them on the model.
    pub max_lean_deg: Option<f64>,
    /// The plate's size, mm, centred on x = y = 0: leaned and snapped
    /// supports keep their base on it. `None`: no limit.
    pub plate_mm: Option<[f64; 2]>,
    /// Stand supports from the plate on a grid this many mm apart, each on
    /// its own grid point (snap on grid). `None` leaves them where
    /// they fall.
    pub grid_mm: Option<f64>,
    /// Tips under broad undersides (facing within about 63° of straight
    /// down, however small) stand this share of the spacing apart: above
    /// 1 spreads them out, below 1 (e.g. 0.6) packs them closer where the
    /// film pulls hardest. `None` spaces them like any overhang.
    pub flat_share: Option<f64>,
    /// Plate-standing supports taller than this many mm are braced to
    /// their neighbours (as the Bracing tool does); `None` braces none.
    pub brace_above_mm: Option<f64>,
    /// Choose each tip's shape by how much it holds (`None`: `settings`,
    /// or `island_settings` for islands).
    pub sizing: Option<LoadSizing>,
    /// Count overhang tips against the load they carry (see
    /// [`LoadBudget`]); `None` spaces tips evenly over every overhang.
    pub budget: Option<LoadBudget>,
    /// More tips under islands whose part grows heavy (secondary
    /// supports); `None`: the island's own tip only.
    pub secondary: Option<SecondaryOptions>,
    /// Sparse ultra-light tips on undersides too steep to need support,
    /// to steady the part (stabilization supports); `None`: none.
    pub steadying: Option<SteadyingOptions>,
    /// Tips already holding the model (world mm), such as supports placed
    /// by hand: new tips keep their spacing from these.
    pub held_tips: Vec<[f64; 3]>,
    /// Support the ceilings of sealed cavities inside the model (shells
    /// wound inward, as a model hollowed elsewhere without drain holes
    /// has). Off: supports there could never be taken out, so none go in.
    pub support_cavities: bool,
    /// Drain holes and other openings, as cylinders (one end, the other,
    /// radius; world mm): no tip goes in one, where it would plug it.
    pub keep_out: Vec<([f64; 3], [f64; 3], f64)>,
    /// How well the resin holds on its supports, as a share of what a
    /// standard resin's tip contact holds ([`crate::quality::TIP_MPA`]):
    /// the strength rule here and the support check both count each tip
    /// as holding this much more (1: a standard resin). The app counts
    /// every resin as standard until test prints show one holds more.
    pub tip_hold: f64,
    /// Rate every tip by how much the model needs it (0–1, kept in
    /// [`ParametricSupport::need`]) and drop those needed less than this,
    /// as far as the support check still passes as well as with every tip
    /// (see [`crate::Thinning`]); used by [`auto_supports_checked`] (plain
    /// [`auto_supports`] rates the tips but drops none). `Some(0.0)` rates
    /// and keeps every tip; `None` (the default) does neither.
    pub keep_needed_above: Option<f64>,
    /// Give each automatic tip as small a contact as still holds what it
    /// holds, down to the Light preset's and never past its own (see
    /// [`crate::size`]); used by [`auto_supports_checked`] when it
    /// repairs, and not when shapes are chosen by load
    /// ([`LoadSizing::overhang_mm3`]).
    pub size_tips: bool,
}

/// How far apart tips stand under broad undersides, as a share of the
/// preset's spacing.
pub const FLAT_SHARE: f64 = 0.6;

impl AutoSupportOptions {
    /// Defaults for a preset: light supports sparse, heavy ones dense.
    ///
    /// Tips stand on an even pattern (under broad undersides [`FLAT_SHARE`]
    /// as far apart: 1.8 mm for Medium when flat, further as they tilt),
    /// with a few steadying steep undersides; island tips are sized by the
    /// island's area ([`LoadSizing::islands_round`]); the supports standing
    /// on the plate gather at the nodes of a 5 mm grid fixed to the model,
    /// one braced column per node; and where a part's tips would not hold
    /// the film's pull, the load budget adds tips.
    pub fn for_preset(preset: SupportPreset) -> Self {
        let (spacing, min_tip, tip_mm2) = match preset {
            SupportPreset::Light => (3.6, 1.5, 24.0),
            SupportPreset::Medium => (3.0, 1.3, 18.0),
            SupportPreset::Heavy => (2.5, 1.3, 10.0),
        };
        Self {
            settings: preset.settings(),
            spacing_mm: spacing,
            overhang_angle_deg: 50.0,
            support_islands: true,
            support_overhangs: true,
            min_island_area_mm2: 0.0,
            island_settings: None,
            min_tip_spacing_mm: min_tip,
            min_gap_mm: 1.0,
            island_step_mm: 0.1,
            layer_mm: 0.05,
            parenting: None,
            max_lean_deg: Some(crate::DEFAULT_MAX_LEAN_DEG),
            plate_mm: None,
            grid_mm: Some(5.0),
            flat_share: Some(FLAT_SHARE),
            brace_above_mm: Some(2.0),
            sizing: Some(LoadSizing::islands_round(preset)),
            budget: Some(LoadBudget {
                by_area: false,
                ..LoadBudget::with_tip_mm2(tip_mm2)
            }),
            secondary: None,
            steadying: Some(SteadyingOptions::default()),
            held_tips: Vec::new(),
            support_cavities: false,
            keep_out: Vec::new(),
            tip_hold: 1.0,
            keep_needed_above: None,
            size_tips: true,
        }
    }
}

/// Support shapes chosen by how much each tip holds (small, medium and
/// large island and overhang supports).
///
/// An island is sized by its area in the layer it starts in. An overhang
/// tip is sized by its load: its share of the underside (one spacing
/// square) times the average height of solid model standing over the
/// model around it, each column counted up to the first gap, since what
/// lies above a gap rests on supports of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadSizing {
    /// Shapes for small, medium and large loads.
    pub shapes: [SupportSettings; 3],
    /// Islands at least this large in their first layer are medium, then
    /// large, mm² (default 2.4 and 3.2).
    pub island_mm2: [f64; 2],
    /// Overhang tips carrying at least this much model are medium, then
    /// large, mm³; `None`: overhang tips keep the support settings, and
    /// only islands are sized.
    pub overhang_mm3: Option<[f64; 2]>,
}

impl Default for LoadSizing {
    fn default() -> Self {
        Self {
            shapes: SupportPreset::ALL.map(SupportPreset::settings),
            island_mm2: [2.4, 3.2],
            overhang_mm3: Some([150.0, 400.0]),
        }
    }
}

impl LoadSizing {
    /// Islands sized by their area round `preset`: small ones (under
    /// 2.4 mm² in their first layer) get the next lighter shape, the rest
    /// the preset's; overhang tips keep the support settings. (A heavier
    /// tip's wide cone would reach past a large island into the model
    /// round it.)
    pub fn islands_round(preset: SupportPreset) -> Self {
        use SupportPreset::{Heavy, Light, Medium};
        let around = match preset {
            Light | Medium => [Light, preset, preset],
            Heavy => [Medium, Heavy, Heavy],
        };
        Self {
            shapes: around.map(SupportPreset::settings),
            overhang_mm3: None,
            ..Self::default()
        }
    }
}

/// One size of secondary supports.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SecondarySize {
    pub on: bool,
    /// How far above its start the island's part is weighed, mm.
    pub height_mm: f64,
    /// The part must reach this volume by then, mm³.
    pub min_volume_mm3: f64,
    /// Distance between the extra tips, mm.
    pub spacing_mm: f64,
}

/// Secondary supports: an island's tip holds it as it starts, but the part
/// that grows from it may outweigh one tip. Each island is followed up its
/// layers; the largest size whose volume it reaches within that size's
/// height gets extra tips over the underside it grew from, at that size's
/// spacing (with the size's shape when sizing by load).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SecondaryOptions {
    /// Small, medium and large (default 0.1, 7 and 12 mm³ within 1.5,
    /// 2.4 and 3.2 mm, 1.8 mm apart).
    pub sizes: [SecondarySize; 3],
    /// Only undersides flatter than this get extra tips, degrees from
    /// horizontal (default 70).
    pub max_slope_deg: f64,
}

impl Default for SecondaryOptions {
    fn default() -> Self {
        let size = |height_mm, min_volume_mm3| SecondarySize {
            on: true,
            height_mm,
            min_volume_mm3,
            spacing_mm: 1.8,
        };
        Self {
            sizes: [size(1.5, 0.1), size(2.4, 7.0), size(3.2, 12.0)],
            max_slope_deg: 70.0,
        }
    }
}

/// Steadying supports: undersides between the overhang angle and
/// `max_slope_deg` hold themselves up, but a tall part leaning out over
/// them can sway; a few ultra-light tips steady it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SteadyingOptions {
    /// Distance between the tips, mm (default 7.9).
    pub spacing_mm: f64,
    /// Patches of such underside smaller than this get none, mm²
    /// (default 3.4).
    pub min_area_mm2: f64,
    /// Steepest underside steadied, degrees from horizontal (default 80).
    pub max_slope_deg: f64,
    /// Their shape.
    pub settings: SupportSettings,
}

impl Default for SteadyingOptions {
    fn default() -> Self {
        Self {
            spacing_mm: 7.9,
            min_area_mm2: 3.4,
            max_slope_deg: 80.0,
            settings: steadying_settings(),
        }
    }
}

/// Ultra-light supports for steadying (a 0.18 mm contact on a 0.9 mm tip, a 4.5 mm base).
pub fn steadying_settings() -> SupportSettings {
    let mut s = SupportPreset::Light.settings();
    if let Some(t) = s.tip.as_mut() {
        t.point_diameter = 0.18;
        t.diameter = 0.9;
    }
    if let Some(b) = s.base.as_mut() {
        b.diameter = 4.5;
    }
    s
}

/// What a chosen tip holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Island,
    Overhang,
    Secondary,
    Steadying,
}

impl Kind {
    const ALL: [Self; 4] = [
        Self::Island,
        Self::Overhang,
        Self::Secondary,
        Self::Steadying,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Island => "island",
            Self::Overhang => "overhang",
            Self::Secondary => "secondary",
            Self::Steadying => "steadying",
        }
    }
}

impl LoadSizing {
    /// 0, 1 or 2: small, medium or large, for a value and its two limits.
    fn class(value: f64, limits: [f64; 2]) -> usize {
        usize::from(value >= limits[0]) + usize::from(value >= limits[1])
    }
}

impl Default for AutoSupportOptions {
    fn default() -> Self {
        Self::for_preset(SupportPreset::Medium)
    }
}

/// Supports placed by [`auto_supports`] (with empty ids for the caller to
/// assign) and what was left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoSupportResult {
    pub supports: Vec<ParametricSupport>,
    /// Of `supports`, how many hold islands.
    pub islands: usize,
    /// With [`AutoSupportOptions::sizing`]: how many supports got the
    /// small, medium and large shape.
    pub sizes: [usize; 3],
    /// Tips left out where the model needed them (they would plug a drain
    /// hole, could never come out of a sealed cavity, or found no room),
    /// and a line for each reason.
    pub left_out_tips: usize,
    pub left_out: Vec<String>,
    /// How the rest was placed.
    pub notes: Vec<String>,
    /// With [`AutoSupportOptions::keep_needed_above`]: the tips dropped
    /// and kept below it.
    pub thinning: Option<crate::Thinning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoSupportError {
    Cancelled,
    EmptyModel,
}

impl std::fmt::Display for AutoSupportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "cancelled"),
            Self::EmptyModel => write!(f, "the model is empty"),
        }
    }
}

impl std::error::Error for AutoSupportError {}

/// Room kept between a tip and a drain hole's edge and ends, mm.
const HOLE_MARGIN_MM: f64 = 0.5;

/// How far off a tip's surface the model is probed to tell a face buried
/// inside it, mm.
const BURIED_PROBE_MM: f64 = 0.05;

/// Supports for `model` (world coordinates, plate at z = 0, `bvh` built
/// over it). `progress` gets 0..=1; set `cancel` to stop early.
pub fn auto_supports(
    model: &Mesh,
    bvh: &Bvh,
    object_id: Option<String>,
    opts: &AutoSupportOptions,
    progress: &(dyn Fn(f64) + Sync),
    cancel: &AtomicBool,
) -> Result<AutoSupportResult, AutoSupportError> {
    auto_supports_among(model, bvh, None, object_id, opts, progress, cancel)
}

/// [`auto_supports`] for one model of several on a plate: tips are found
/// on `model` alone, while cones, shafts, bases, branches and braces are
/// fitted among everything in `among` (the world mesh of every model on
/// the plate, this one included, with its BVH), so no support runs
/// through a neighbour or stands on one unseen.
pub fn auto_supports_among(
    model: &Mesh,
    bvh: &Bvh,
    among: Option<(&Mesh, &Bvh)>,
    object_id: Option<String>,
    opts: &AutoSupportOptions,
    progress: &(dyn Fn(f64) + Sync),
    cancel: &AtomicBool,
) -> Result<AutoSupportResult, AutoSupportError> {
    place(model, bvh, among, object_id, opts, progress, cancel, None)
}

/// [`auto_supports_among`], then the supports placed measured as
/// [`crate::assess`] measures them (with `check.auto` as the placement's
/// options), reusing the placement's own scan of where the model needs
/// support.
#[allow(clippy::too_many_arguments)]
pub fn auto_supports_checked(
    model: &Mesh,
    bvh: &Bvh,
    among: Option<(&Mesh, &Bvh)>,
    object_id: Option<String>,
    check: &QualityOptions,
    build: &BuildOptions,
    progress: &(dyn Fn(f64) + Sync),
    cancel: &AtomicBool,
) -> Result<(AutoSupportResult, Quality), AutoSupportError> {
    let mut found = None;
    let opts = &check.auto;
    let r = place(
        model,
        bvh,
        among,
        object_id.clone(),
        opts,
        progress,
        cancel,
        Some(&mut found),
    );
    let mut r = r?;
    let (islands, overhangs) = found.unwrap_or_default();
    let mut q =
        crate::quality::measure(model, bvh, &r.supports, build, check, &islands, &overhangs);
    let rated = opts.keep_needed_above.is_some();
    let placed = r.supports.len();
    // Whatever the check still finds unheld gets a tip of its own, and is
    // measured again: the placement and the check see the model on
    // different grids, so a narrow island or a thin underside can fall
    // between them.
    let (room, room_bvh) = among.unwrap_or((model, bvh));
    let mut repaired = 0;
    let rounds = if check.repair { REPAIR_ROUNDS } else { 0 };
    for _ in 0..rounds {
        if cancel.load(Ordering::Relaxed) {
            return Err(AutoSupportError::Cancelled);
        }
        let changed = repair(
            model,
            bvh,
            room,
            room_bvh,
            &q,
            &overhangs,
            &mut r.supports,
            opts,
            &object_id,
        );
        if changed == 0 {
            break;
        }
        repaired += changed;
        q = crate::quality::measure(model, bvh, &r.supports, build, check, &islands, &overhangs);
    }
    // A part still pulled harder than its tips hold gets tips on its
    // undersides, steep ones too.
    let mut held = 0;
    if check.repair && q.overloaded_layers > 0 {
        held = crate::overload::hold_overloaded(
            model,
            bvh,
            room,
            room_bvh,
            check,
            build,
            &islands,
            &overhangs,
            &mut r.supports,
            &object_id,
            cancel,
        )?;
        if held > 0 {
            q = crate::quality::measure(
                model,
                bvh,
                &r.supports,
                build,
                check,
                &islands,
                &overhangs,
            );
        }
    }
    // Each tip as small a contact as still holds its part.
    let by_shape = opts
        .sizing
        .as_ref()
        .is_some_and(|z| z.overhang_mm3.is_some());
    let mut sized = 0;
    if check.repair && opts.size_tips && !by_shape {
        if cancel.load(Ordering::Relaxed) {
            return Err(AutoSupportError::Cancelled);
        }
        let (n, after) = crate::size::size_tips(
            model,
            bvh,
            &mut r.supports,
            check,
            build,
            &islands,
            &overhangs,
            &q,
        );
        if let Some(after) = after {
            q = after;
            sized = n;
        }
    }
    if rated {
        // Tips the check asked for are needed.
        for s in &mut r.supports[placed..] {
            s.need = Some(1.0);
        }
    }
    // With fewer tips the check still finds a fault: every tip, as the
    // support check judged the full layout, so dropping never spoils a
    // print that would have held.
    if let Some(t) = r.thinning.clone().filter(|t| t.dropped > 0 && !q.sound()) {
        let mut full = check.clone();
        full.auto.keep_needed_above = Some(0.0);
        let (mut again, q_again) =
            auto_supports_checked(model, bvh, among, object_id, &full, build, progress, cancel)?;
        again.thinning = Some(crate::Thinning {
            dropped: 0,
            kept_for_strength: t.dropped + t.kept_for_strength,
            why_kept: vec![crate::thin::Shortfall::CheckFailed],
            ..t
        });
        again
            .notes
            .push("Every tip kept: with fewer, the support check found a problem".into());
        return Ok((again, q_again));
    }
    if repaired > 0 {
        r.notes.push(format!(
            "{repaired} more or stronger tips where the check found a place held too little"
        ));
    }
    if held > 0 {
        r.notes.push(format!(
            "{held} more tips under parts the film pulled harder than their tips held"
        ));
    }
    if sized > 0 {
        r.notes.push(format!(
            "{sized} tips with smaller contacts, as they hold less"
        ));
    }
    Ok((r, q))
}

/// Rounds of [`repair`] after automatic placement.
const REPAIR_ROUNDS: usize = 3;

/// How far below an overloaded layer [`repair`] looks for overhang places
/// to hold it, mm.
const OVERLOAD_BAND_MM: f64 = 3.0;

/// Tips added to `placed` for what the check `q` found unheld: islands
/// left in mid-air, places out of reach of a tip (their candidates among
/// `overhangs`, or islands), pieces nothing holds (at the model's
/// underside under their centre) and the piece whose tips are loaded most
/// past what they hold. That piece gets tips at its overhang places in
/// the [`OVERLOAD_BAND_MM`] below that layer, within twice the tip spacing
/// of its centre and half the closest tip spacing from any tip (enough
/// for the load); with none there, its own tips get the strongest
/// preset's contact point, where it fits. Each new tip is placed as
/// automatic tips are, else a mini across a thin gap. Returns how many
/// tips were added or strengthened.
#[allow(clippy::too_many_arguments)]
fn repair(
    model: &Mesh,
    bvh: &Bvh,
    room: &Mesh,
    room_bvh: &Bvh,
    q: &Quality,
    overhangs: &[Candidate],
    placed: &mut Vec<ParametricSupport>,
    opts: &AutoSupportOptions,
    object_id: &Option<String>,
) -> usize {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let mut wanted: Vec<Candidate> = Vec::new();
    for i in &q.islands_left_at {
        wanted.push(Candidate::on_surface(v(i.point), v(i.normal)));
    }
    for u in &q.uncovered {
        let p = v(u.point);
        let c = overhangs
            .iter()
            .find(|c| (c.point - p).length() < 1e-6)
            .copied()
            .unwrap_or_else(|| Candidate::on_surface(p, -Vec3::Z));
        wanted.push(c);
    }
    let mut strengthened = 0;
    let w = &q.worst_tip_load;
    if q.overloaded_layers > 0 && w.ratio > 1.0 {
        let at = v(w.at);
        let mut tips = SpatialHash::new(opts.min_tip_spacing_mm.max(0.5));
        for s in placed.iter().filter(|s| s.parent_tip_id.is_none()) {
            tips.insert(v(s.tip));
        }
        let mut free: Vec<&Candidate> = overhangs
            .iter()
            .filter(|c| c.point.z <= at.z && c.point.z >= at.z - OVERLOAD_BAND_MM)
            .filter(|c| {
                Vec3::new(c.point.x - at.x, c.point.y - at.y, 0.0).length() <= 2.0 * opts.spacing_mm
            })
            .filter(|c| !tips.any_within(c.point, opts.min_tip_spacing_mm / 2.0))
            .collect();
        let flat = |c: &Candidate| Vec3::new(c.point.x - at.x, c.point.y - at.y, 0.0).length();
        free.sort_by(|a, b| flat(a).total_cmp(&flat(b)));
        // Each new tip holds about what one already there does.
        let more = ((w.ratio - 1.0) * w.tips as f64).ceil() as usize + 1;
        if free.is_empty() {
            strengthened = strengthen(placed, &q.worst_held_by, bvh, opts.plate_mm);
        }
        let mut taken = SpatialHash::new(opts.min_tip_spacing_mm.max(0.5));
        for c in free {
            if wanted.len() >= more + q.islands_left_at.len() + q.uncovered.len() {
                break;
            }
            if !taken.any_within(c.point, opts.min_tip_spacing_mm / 2.0) {
                taken.insert(c.point);
                wanted.push(*c);
            }
        }
    }
    for u in &q.unheld {
        // The piece's underside under its centre: where a ray down from
        // inside it leaves the model. A scanned piece may have its faces
        // turned inside out; its underside faces down all the same.
        let p = v(u.at);
        if let Some(hit) = bvh.ray_cast(p, -Vec3::Z, 1.0) {
            let n = normal_of(model, hit.triangle);
            let n = if n.z > 0.0 { -n } else { n };
            wanted.push(Candidate::on_surface(hit.point, n));
        }
    }
    let mut kept = SpatialHash::new(opts.min_tip_spacing_mm.max(0.5));
    let island_settings = opts.island_settings.as_ref().unwrap_or(&opts.settings);
    let mut out = Vec::new();
    for c in wanted {
        if kept.any_within(c.point, opts.min_tip_spacing_mm / 4.0) {
            continue;
        }
        let s = place_tip(
            c,
            object_id.clone(),
            island_settings,
            room,
            room_bvh,
            opts.max_lean_deg,
            opts.plate_mm,
        )
        .or_else(|| {
            crate::place::gap_mini_at(c, object_id.clone(), island_settings, room, room_bvh)
        });
        if let Some(s) = s {
            kept.insert(c.point);
            out.push(s);
        }
    }
    let added = out.len();
    placed.extend(out);
    added + strengthened
}

/// The tips of `placed` touching at `points` with the strongest preset's
/// contact point (no wider than the tip), each kept only where the
/// support still fits. Returns how many changed.
fn strengthen(
    placed: &mut [ParametricSupport],
    points: &[[f64; 3]],
    bvh: &Bvh,
    plate_mm: Option<[f64; 2]>,
) -> usize {
    let strongest = tip_settings(&SupportPreset::Heavy.settings()).point_diameter;
    let mut changed = 0;
    for s in placed.iter_mut() {
        if s.parent_tip_id.is_some() || !points.contains(&s.tip) {
            continue;
        }
        let Some(settings) = s.settings.clone() else {
            continue;
        };
        let mut tip = tip_settings(&settings);
        let point = strongest.min(tip.diameter);
        if point <= tip.point_diameter + 1e-6 {
            continue;
        }
        tip.point_diameter = point;
        let was = s.settings.replace(SupportSettings {
            tip: Some(tip),
            ..settings
        });
        if support_fits(s, bvh, plate_mm) {
            changed += 1;
        } else {
            s.settings = was;
        }
    }
    changed
}

/// Where the model needs support, as placement found it.
type Needs = (Vec<IslandStart>, Vec<Candidate>);

#[allow(clippy::too_many_arguments)]
fn place(
    model: &Mesh,
    bvh: &Bvh,
    among: Option<(&Mesh, &Bvh)>,
    object_id: Option<String>,
    opts: &AutoSupportOptions,
    progress: &(dyn Fn(f64) + Sync),
    cancel: &AtomicBool,
    keep: Option<&mut Option<Needs>>,
) -> Result<AutoSupportResult, AutoSupportError> {
    let (room, room_bvh) = among.unwrap_or((model, bvh));
    if model.triangles.is_empty() {
        return Err(AutoSupportError::EmptyModel);
    }
    let stop = || cancel.load(Ordering::Relaxed);
    let mut notes = Vec::new();
    progress(0.0);
    let (mut islands, mut overhangs, stack) = find_candidates(model, bvh, opts, &stop);
    if stop() {
        return Err(AutoSupportError::Cancelled);
    }
    // Tips are dropped only where the check runs after placement.
    let thinning_allowed = keep.is_some();
    // Where the model needs support, as the support check sees it.
    let found: Option<Needs> = (keep.is_some() || opts.keep_needed_above.is_some())
        .then(|| (islands.clone(), overhangs.clone()));
    if let Some(keep) = keep {
        *keep = found.clone();
    }
    // Near the plate, where the model already stands on it close by, a
    // support would be a stub shorter than its own tip.
    let foot = PlateContact::of(model);
    let tip_len = |s: &SupportSettings| crate::place::tip_settings(s).length;
    let held = |c: &Candidate, settings: &SupportSettings| {
        let len = tip_len(settings);
        c.point.z < len && foot.holds(c.point, opts.overhang_angle_deg, len)
    };
    let before = overhangs.len() + islands.len();
    overhangs.retain(|c| !held(c, &opts.settings));
    // An "island" there is the model's edge on the plate, too thin for the
    // layers to show.
    let island_settings = opts.island_settings.as_ref().unwrap_or(&opts.settings);
    islands.retain(|i| !held(&i.tip, island_settings));
    let near_plate = before - overhangs.len() - islands.len();
    progress(0.7);

    // Thin out: islands first, then the lowest overhang points.
    let mut kept = SpatialHash::new(
        (2.0 * opts.spacing_mm)
            .max(opts.min_tip_spacing_mm)
            .max(0.1),
    );
    for &[x, y, z] in &opts.held_tips {
        kept.insert(rs_mesh::Vec3::new(x, y, z));
    }
    // (tip, what it holds, size class)
    let mut chosen: Vec<(Candidate, Kind, usize)> = Vec::new();
    // A face buried inside the model, where two of its parts overlap,
    // holds nothing up: a tip there would print inside the solid, and its
    // shaft through it. Checked only for tips about to be kept.
    let exclusions = Exclusions::new(model, bvh, opts);
    let (mut buried, mut in_cavity, mut in_hole) = (0, 0, 0);
    let mut open = |c: &Candidate| match exclusions.check(room_bvh, c) {
        None => true,
        Some(Excluded::Hole) => {
            in_hole += 1;
            false
        }
        Some(Excluded::Cavity) => {
            in_cavity += 1;
            false
        }
        Some(Excluded::Buried) => {
            buried += 1;
            false
        }
    };
    // Tips other than islands' keep off edges where the model turns up.
    let edge = |c: &Candidate| on_top_edge(model, bvh, c.point);
    // Every island keeps its own tip, however close to another: without
    // one it starts on the vat film, even if it joins a neighbour higher up.
    // One too long for a single tip to hold (see [`one_tip_holds_mm`]) gets
    // a second at its far end; longer than two hold, it is held by tips
    // spaced as for overhangs.
    let spacing = opts.min_tip_spacing_mm;
    let held_by_hand = |c: &Candidate| {
        opts.held_tips
            .iter()
            .any(|&[x, y, z]| (rs_mesh::Vec3::new(x, y, z) - c.point).length() <= spacing)
    };
    let mut long = 0;
    for island in &islands {
        let (c, area) = (island.tip, island.area_mm2);
        if held_by_hand(&c) || !open(&c) {
            continue;
        }
        kept.insert(c.point);
        let class = opts
            .sizing
            .as_ref()
            .map_or(0, |z| LoadSizing::class(area, z.island_mm2));
        chosen.push((c, Kind::Island, class));
        let tip = opts
            .sizing
            .as_ref()
            .map_or(island_settings, |z| &z.shapes[class]);
        let d = crate::place::tip_settings(tip).point_diameter.max(0.0);
        let length = island.length_mm();
        if length <= one_tip_holds_mm(std::f64::consts::PI * d * d / 4.0)
            || length > TWO_TIPS_HOLD_MM
        {
            continue;
        }
        // The spacing less one contact's width apart, the contacts never
        // touching: a short island's far end is often closer than the
        // spacing, yet two contacts there hold it.
        let apart = (spacing - d).max(d + 0.4);
        if let Some(far) = island
            .far
            .filter(|f| (f.point - c.point).length() >= apart && !held_by_hand(f) && open(f))
        {
            kept.insert(far.point);
            chosen.push((far, Kind::Secondary, class));
            long += 1;
        }
    }
    if long > 0 {
        notes.push(format!(
            "{long} islands too long for one tip get a second at their far end"
        ));
    }
    if let (Some(sec), Some(stack)) = (&opts.secondary, &stack) {
        let starts: Vec<Candidate> = chosen
            .iter()
            .filter(|c| c.1 == Kind::Island)
            .map(|c| c.0)
            .collect();
        let mut n = 0;
        let overhang = opts.overhang_angle_deg;
        for (c, class, spacing) in secondary_candidates(model, bvh, stack, &starts, sec, overhang) {
            if !kept.any_within(c.point, spacing) && !edge(&c) && open(&c) {
                kept.insert(c.point);
                chosen.push((c, Kind::Secondary, class));
                n += 1;
            }
        }
        if n > 0 {
            notes.push(format!(
                "{n} more tips under islands whose part grows heavy"
            ));
        }
    }
    // Under broad undersides (facing within about 63° of straight down),
    // tips stand the flat spacing apart, further as they tilt
    // ([`tilt_spread`]): closer than the spacing under any of them, however
    // small, but further apart only under large ones, which hold
    // themselves. Elsewhere spacing holds per plate area: tips on a slope
    // sit further apart along it (up to twice the spacing at 60° from
    // straight down).
    let share = opts.flat_share.map_or(1.0, |s| s.clamp(0.2, 2.0));
    let large = opts.flat_share.map(|_| {
        let pitch = opts.island_step_mm.max(0.01) * candidate_square(opts) as f64;
        large_flat(&overhangs, opts.spacing_mm, pitch, model.bounds().min)
    });
    let mut on_flats = 0;
    let flat_at = |k: usize| {
        opts.flat_share.is_some()
            && overhangs[k].down > BROAD
            && (share <= 1.0 || large.as_ref().is_none_or(|l| l[k]))
    };
    let spacing_at = |k: usize, c: &Candidate| {
        if flat_at(k) {
            opts.spacing_mm * share * tilt_spread(c.down, large.as_ref().is_some_and(|l| l[k]))
        } else {
            opts.spacing_mm / c.down.max(0.5)
        }
    };
    // Spaced evenly, unless the budget counts overhang tips by area.
    if !opts.budget.as_ref().is_some_and(|b| b.by_area) {
        for (k, c) in overhangs.iter().enumerate() {
            if !kept.any_within(c.point, spacing_at(k, c)) && !edge(c) && open(c) {
                kept.insert(c.point);
                chosen.push((*c, Kind::Overhang, 0));
                on_flats += usize::from(flat_at(k));
            }
        }
    }
    // The support a tip would get where it would go, if it has room.
    let stands = |c: &Candidate, settings: &SupportSettings| {
        place_tip(
            *c,
            None,
            settings,
            room,
            room_bvh,
            opts.max_lean_deg,
            opts.plate_mm,
        )
    };
    // Steadying tips first: the load budget counts what they hold, so only
    // those with room are kept. Around a place without, the next ones have
    // none either.
    if let Some(st) = &opts.steadying {
        let mut n = 0;
        // Their own spacing apart, over the whole patch: an island or a rim
        // held along its middle does not steady its sides. From tips that
        // hold something up they keep as far as those do from each other.
        let mut steadying = SpatialHash::new(st.spacing_mm.max(0.1));
        let mut tried = SpatialHash::new(opts.min_tip_spacing_mm.max(0.1));
        for c in steadying_candidates(model, st, opts) {
            if held(&c, &st.settings)
                || steadying.any_within(c.point, st.spacing_mm)
                || kept.any_within(c.point, opts.spacing_mm.min(st.spacing_mm))
                || tried.any_within(c.point, opts.min_tip_spacing_mm)
                || edge(&c)
                || !open(&c)
            {
                continue;
            }
            if stands(&c, &st.settings).is_none() {
                tried.insert(c.point);
                continue;
            }
            steadying.insert(c.point);
            kept.insert(c.point);
            chosen.push((c, Kind::Steadying, 0));
            n += 1;
        }
        if n > 0 {
            notes.push(format!("{n} ultra-light tips steady steep undersides"));
        }
    }
    // Ledges the layers miss: sideways growth is measured over
    // `min_gap_mm` of height, so the underside of raised lettering or a
    // narrow rim never shows as an overhang, however long it runs. Each
    // gets tips where they can stand on the plate; one that small is not
    // worth marking the model below for.
    if opts.support_overhangs && opts.steadying.is_some() {
        let mut n = 0;
        let mut tried = SpatialHash::new(opts.min_tip_spacing_mm.max(0.1));
        for c in ledge_candidates(model, opts) {
            if held(&c, &opts.settings)
                || kept.any_within(c.point, opts.spacing_mm / c.down.max(0.5))
                || tried.any_within(c.point, opts.min_tip_spacing_mm)
                || edge(&c)
                || !open(&c)
            {
                continue;
            }
            // A tip that fits only leaning has the wall beside the ledge in
            // its way: it would print into the wall before the ledge.
            let upright = |n: [f64; 3]| {
                let n = rs_mesh::Vec3::new(n[0], n[1], n[2]);
                [c.normal, -rs_mesh::Vec3::Z]
                    .into_iter()
                    .any(|d| (n - d).length() < 1e-6)
            };
            if stands(&c, &opts.settings).is_some_and(|s| !s.base_on_model && upright(s.tip_normal))
            {
                kept.insert(c.point);
                chosen.push((c, Kind::Overhang, 0));
                n += 1;
            } else {
                tried.insert(c.point);
            }
        }
        if n > 0 {
            notes.push(format!("{n} tips under narrow ledges"));
        }
    }
    if let Some(budget) = &opts.budget {
        // What a tip carries as the load spreads, and what its contact
        // point holds against the film's pull (as the support check
        // measures it); a tip leaning off vertical does both less, as the
        // film's straight pull bends it. Tips placed by hand count as
        // straight Medium ones.
        let peel = crate::quality::PEEL_KPA * 1e-3;
        let load = |n: rs_mesh::Vec3, settings: &SupportSettings| -> crate::budget::Load {
            let bend = crate::quality::bending_share_at(n, settings);
            let d = crate::place::tip_settings(settings).point_diameter.max(0.0);
            let contact = std::f64::consts::PI * d * d / 4.0;
            [
                budget.tip_mm2 / bend,
                crate::quality::TIP_MPA * opts.tip_hold * contact / bend / peel,
            ]
        };
        let fixed: Vec<(rs_mesh::Vec3, crate::budget::Load)> = chosen
            .iter()
            .map(|c| {
                let settings = match (c.1, &opts.steadying, &opts.sizing) {
                    (Kind::Overhang, _, _) => &opts.settings,
                    (Kind::Steadying, Some(st), _) => &st.settings,
                    (_, _, Some(z))
                        if opts.island_settings.is_none() || z.overhang_mm3.is_some() =>
                    {
                        &z.shapes[c.2]
                    }
                    _ => island_settings,
                };
                (c.0.point, load(c.0.normal, settings))
            })
            .chain(opts.held_tips.iter().map(|&[x, y, z]| {
                (
                    rs_mesh::Vec3::new(x, y, z),
                    load(-rs_mesh::Vec3::Z, &opts.settings),
                )
            }))
            .collect();
        // Undersides too steep for overhang tips but not for a tip to
        // hold, for pieces their other tips cannot hold.
        let steep: Vec<Candidate> = underside_points(
            model,
            (
                opts.overhang_angle_deg.clamp(0.0, 90.0),
                SecondaryOptions::default().max_slope_deg,
            ),
            0.0,
            // Sampled a third of the closest tips may stand apart.
            opts.min_tip_spacing_mm.max(0.3) / 3.0,
            opts,
        )
        .into_iter()
        .filter(|c| !held(c, &opts.settings) && !edge(c))
        .collect();
        let (picked, picked_steep) = crate::budget::choose(
            model,
            budget,
            &fixed,
            &overhangs,
            &steep,
            &|c: &Candidate| load(c.normal, &opts.settings),
            &spacing_at,
            opts.min_tip_spacing_mm,
            &mut open,
            &mut kept,
            &stop,
        );
        if !picked_steep.is_empty() {
            notes.push(format!(
                "{} tips on steep undersides hold parts their other tips could not",
                picked_steep.len()
            ));
        }
        for k in picked_steep {
            chosen.push((steep[k], Kind::Overhang, 0));
        }
        if !budget.by_area && !picked.is_empty() {
            notes.push(format!(
                "{} more tips hold parts their evenly spaced tips could not",
                picked.len()
            ));
        }
        for k in picked {
            chosen.push((overhangs[k], Kind::Overhang, 0));
            on_flats += usize::from(flat_at(k));
        }
    }
    if on_flats > 0 && share != 1.0 {
        notes.push(format!(
            "{on_flats} tips under flat overhangs stand {:.1} mm apart",
            opts.spacing_mm * share
        ));
    }
    if near_plate > 0 {
        notes.push(format!(
            "{near_plate} points left out just above the plate, where the model stands on it"
        ));
    }
    if buried > 0 {
        notes.push(format!(
            "{buried} points on faces buried inside the model, where its parts overlap, need no tip"
        ));
    }
    let mut left_out = Vec::new();
    let mut left_out_tips = in_hole + in_cavity;
    if in_hole > 0 {
        left_out.push(format!(
            "{in_hole} tips left out in drain holes, which they would plug"
        ));
    }
    if in_cavity > 0 {
        left_out.push(format!(
            "{in_cavity} tips left out inside a sealed cavity, where supports could never be taken out"
        ));
    }
    if stop() {
        return Err(AutoSupportError::Cancelled);
    }
    if let (Some(limits), Some(stack)) = (opts.sizing.as_ref().and_then(|z| z.overhang_mm3), &stack)
    {
        let overhang = |c: &&mut (Candidate, Kind, usize)| c.1 == Kind::Overhang;
        let loads = loads(
            stack,
            chosen
                .iter()
                .filter(|c| c.1 == Kind::Overhang)
                .map(|c| c.0.point)
                .collect(),
            opts.spacing_mm,
        );
        for (c, load) in chosen.iter_mut().filter(overhang).zip(loads) {
            c.2 = LoadSizing::class(load, limits);
        }
    }
    progress(0.8);

    let built: Vec<Option<(ParametricSupport, Kind, usize)>> = chosen
        .par_iter()
        .map(|&(c, kind, class)| {
            let island = matches!(kind, Kind::Island | Kind::Secondary);
            let settings = match (&opts.sizing, &opts.island_settings, &opts.steadying) {
                (_, _, Some(st)) if kind == Kind::Steadying => &st.settings,
                // Sized by load: every tip. A chosen island shape comes
                // before islands sized by their area.
                (Some(z), _, _) if z.overhang_mm3.is_some() => &z.shapes[class],
                (_, Some(s), _) if island => s,
                (Some(z), _, _) if island => &z.shapes[class],
                _ => &opts.settings,
            };
            place_tip(
                c,
                object_id.clone(),
                settings,
                room,
                room_bvh,
                opts.max_lean_deg,
                opts.plate_mm,
            )
            .or_else(|| {
                // An island just above the model: a mini across the gap.
                island
                    .then(|| {
                        crate::place::gap_mini_at(c, object_id.clone(), settings, room, room_bvh)
                    })
                    .flatten()
            })
            .map(|s| (s, kind, class))
        })
        .collect();
    for kind in Kind::ALL {
        let dropped: Vec<String> = built
            .iter()
            .zip(&chosen)
            .filter(|(b, c)| b.is_none() && c.1 == kind)
            .map(|(_, c)| {
                format!(
                    "({:.1}, {:.1}, {:.1})",
                    c.0.point.x, c.0.point.y, c.0.point.z
                )
            })
            .collect();
        if !dropped.is_empty() {
            left_out_tips += dropped.len();
            left_out.push(format!(
                "{} {} tips left out, no room for the contact cone or a mini support: {}",
                dropped.len(),
                kind.name(),
                dropped.join(", ")
            ));
        }
    }
    let mut result = AutoSupportResult {
        left_out_tips,
        left_out,
        notes,
        ..Default::default()
    };
    let all_sized = opts
        .sizing
        .as_ref()
        .is_some_and(|z| z.overhang_mm3.is_some());
    let mut island_tips = Vec::new();
    for (s, kind, class) in built.into_iter().flatten() {
        result.islands += usize::from(kind == Kind::Island);
        island_tips.push(kind == Kind::Island);
        let sized = match kind {
            Kind::Island | Kind::Secondary => {
                opts.sizing.is_some() && (all_sized || opts.island_settings.is_none())
            }
            Kind::Overhang => all_sized,
            _ => false,
        };
        if sized {
            result.sizes[class] += 1;
        }
        result.supports.push(s);
    }
    if opts.sizing.is_some() {
        let [l, m, h] = result.sizes;
        result.notes.push(if all_sized {
            format!("Sized by load: {l} small, {m} medium, {h} large")
        } else {
            format!("Island tips sized by the island: {l} small, {m} medium, {h} large")
        });
    }
    // Rated, and the tips needed least dropped, before they are joined
    // into trees and braced.
    if let Some((found_islands, found_overhangs)) =
        found.as_ref().filter(|_| opts.keep_needed_above.is_some())
    {
        if stop() {
            return Err(AutoSupportError::Cancelled);
        }
        let mut dropped_ok = opts.clone();
        if !thinning_allowed {
            dropped_ok.keep_needed_above = Some(0.0);
        }
        result.thinning = crate::thin::thin(
            model,
            bvh,
            &mut result.supports,
            &island_tips,
            &dropped_ok,
            found_islands,
            found_overhangs,
        );
        if let Some(t) = result.thinning.as_ref().filter(|t| t.dropped > 0) {
            result.notes.push(format!(
                "{} tips needed less than {:.0} % left out",
                t.dropped,
                t.above * 100.0
            ));
        }
    }
    // The grid is fixed to the model: the middle of its footprint.
    let origin = {
        let b = model.bounds();
        [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0]
    };
    if let Some(pitch) = opts.grid_mm {
        for (k, s) in result.supports.iter_mut().enumerate() {
            s.id = format!("auto-{k}");
        }
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            ..BuildOptions::default()
        };
        // Under their tips: some already lean out around the part.
        let under: Vec<(f64, f64)> = result
            .supports
            .iter()
            .filter(|s| !s.base_on_model && !s.mini)
            .map(|s| (s.tip[0], s.tip[1]))
            .collect();
        let r = crate::grid::stand_on_grid(
            &mut result.supports,
            room_bvh,
            &build,
            &crate::GridOptions {
                pitch_mm: pitch,
                origin,
                own_node_above_mm: narrow_footing(&under, model)
                    .filter(|f| {
                        let height = model.bounds().max.z;
                        f.hi - f.lo < THIN_SHARE * height && f.long < SLENDER_SHARE * height
                    })
                    .map(|_| TALL_PART_MM),
            },
            opts.max_lean_deg.unwrap_or(crate::DEFAULT_MAX_LEAN_DEG),
            opts.plate_mm,
            &opts.parenting.unwrap_or_default(),
        );
        if r.pillars > 0 {
            result.notes.push(format!(
                "{} columns stand on the {pitch} mm grid, {} tips branching off them, {} standing apart",
                r.pillars, r.branches, r.alone
            ));
        }
    }
    if let Some(parenting) = opts.parenting.as_ref().filter(|_| opts.grid_mm.is_none()) {
        if stop() {
            return Err(AutoSupportError::Cancelled);
        }
        progress(0.9);
        for (k, s) in result.supports.iter_mut().enumerate() {
            s.id = format!("auto-{k}");
        }
        let mut next = result.supports.len();
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            ..BuildOptions::default()
        };
        let r = auto_parent(
            &mut result.supports,
            room_bvh,
            &build,
            parenting,
            &mut || {
                next += 1;
                format!("auto-{}", next - 1)
            },
        );
        if r.branched > 0 {
            result.notes.push(format!(
                "{} supports branch off a neighbour ({} second links)",
                r.branched, r.second_links
            ));
        }
    }
    if let Some(tall) = opts.brace_above_mm {
        let grid = opts.grid_mm.map(|pitch| (pitch, origin));
        brace_tall(&mut result, room_bvh, opts, tall, grid);
        let legs = widen_footing(&mut result, model, room_bvh, opts);
        if legs > 0 {
            result.notes.push(format!(
                "{legs} legs widen the footing of a tall part standing on a narrow line of supports"
            ));
        }
    }
    for s in &mut result.supports {
        s.auto = true;
    }
    progress(1.0);
    Ok(result)
}

/// Brace the plate-standing supports taller than `tall` mm to their
/// neighbours, with the Bracing tool's defaults.
/// On a grid (`(pitch, origin)`) the pillars are braced to the pillars of
/// the nodes around them.
fn brace_tall(
    result: &mut AutoSupportResult,
    bvh: &Bvh,
    opts: &AutoSupportOptions,
    tall: f64,
    grid: Option<(f64, [f64; 2])>,
) {
    // Bracing joins supports by id: name any still unnamed.
    let mut next = result.supports.len();
    for s in &mut result.supports {
        if s.id.is_empty() {
            s.id = format!("auto-{next}");
            next += 1;
        }
    }
    let high: Vec<ParametricSupport> = result
        .supports
        .iter()
        .filter(|s| !s.base_on_model && !s.mini && s.tip[2] - s.base[2] > tall)
        .cloned()
        .collect();
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let bracing = match grid {
        Some((pitch, origin)) => crate::BracingOptions {
            step_mm: pitch,
            origin,
            ..crate::BracingOptions::default()
        },
        None => crate::BracingOptions::default(),
    };
    let mut braces = crate::brace_supports(&high, bvh, &build, &bracing);
    for b in &mut braces {
        b.id = format!("auto-{next}");
        next += 1;
    }
    if !braces.is_empty() {
        result.notes.push(format!(
            "{} braces hold the supports taller than {tall} mm",
            braces.len()
        ));
    }
    result.supports.extend(braces);
}

/// A part at least this tall, mm, whose supports' feet stand in a band
/// narrower than [`NARROW_SHARE`] of its height gets legs either side
/// ([`widen_footing`]).
pub const TALL_PART_MM: f64 = 30.0;
pub const NARROW_SHARE: f64 = 1.0 / 8.0;

/// Steepest a leg leans from upright, degrees.
const LEG_LEAN_DEG: f64 = 30.0;

/// A tall part whose footing is shorter than this share of its height, and
/// narrower than [`THIN_SHARE`] of it, is slender: it sways every way, so
/// its high supports stand on columns of their own around it rather than
/// share a few ([`crate::GridOptions::own_node_above_mm`]).
const SLENDER_SHARE: f64 = 0.5;

/// See [`SLENDER_SHARE`]: a quarter of [`NARROW_SHARE`]. A stockier part
/// stands firmly enough on shared columns.
const THIN_SHARE: f64 = NARROW_SHARE / 4.0;

/// The line a tall part's feet stand along: its direction, the one across
/// it, how far the feet reach across (along `across`, from the plate's
/// centre) and how long the line is, mm.
struct Footing {
    along: (f64, f64),
    across: (f64, f64),
    lo: f64,
    hi: f64,
    long: f64,
}

/// The footing of supports standing at `feet`, when the part they hold is
/// tall ([`TALL_PART_MM`]) and the feet stand in a band narrower than
/// [`NARROW_SHARE`] of its height; `None` for a short part or a broad
/// spread of supports.
fn narrow_footing(feet: &[(f64, f64)], model: &Mesh) -> Option<Footing> {
    let height = model.bounds().max.z;
    if model.triangles.is_empty() || height < TALL_PART_MM || feet.is_empty() {
        return None;
    }
    // The line the feet stand along: their main axis.
    let n = feet.len() as f64;
    let (mx, my) = feet
        .iter()
        .fold((0.0, 0.0), |a, f| (a.0 + f.0 / n, a.1 + f.1 / n));
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for &(x, y) in feet {
        sxx += (x - mx) * (x - mx);
        sxy += (x - mx) * (y - my);
        syy += (y - my) * (y - my);
    }
    let along = if sxx + syy < 1e-9 {
        // One spot: across the model's narrower side.
        let b = model.bounds();
        if b.max.x - b.min.x >= b.max.y - b.min.y {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        }
    } else {
        let t = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        (t.cos(), t.sin())
    };
    let across = (-along.1, along.0);
    let on = |f: (f64, f64), d: (f64, f64)| f.0 * d.0 + f.1 * d.1;
    let reach = |d: (f64, f64)| {
        feet.iter()
            .map(|&f| on(f, d))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |a, x| {
                (a.0.min(x), a.1.max(x))
            })
    };
    let (lo, hi) = reach(across);
    let ends = reach(along);
    (hi - lo < NARROW_SHARE * height).then_some(Footing {
        along,
        across,
        lo,
        hi,
        long: ends.1 - ends.0,
    })
}

/// Legs for a tall part standing on a narrow line of supports: its
/// columns, braced to each other along the line, stand stiff along it
/// but can rock across it as the film peels each layer off. The columns
/// at both ends of the line (and one in the middle of a long line) get a
/// leg either side: a support from the column's shaft, leaning no more
/// than [`LEG_LEAN_DEG`], to the plate half of [`NARROW_SHARE`] of the
/// part's height out from the line's middle. Column, leg and raft make a
/// triangle, and the raft widens to the legs' feet. A part standing on a
/// broad spread of supports, or a short one, gets none. Returns how many
/// legs it added.
fn widen_footing(
    result: &mut AutoSupportResult,
    model: &Mesh,
    bvh: &Bvh,
    opts: &AutoSupportOptions,
) -> usize {
    let height = model.bounds().max.z;
    if model.triangles.is_empty() || height < TALL_PART_MM {
        return 0;
    }
    let columns: Vec<usize> = (0..result.supports.len())
        .filter(|&i| {
            let s = &result.supports[i];
            !s.base_on_model && !s.mini && s.parent_tip_id.is_none() && s.parent_base_id.is_none()
        })
        .collect();
    if columns.is_empty() {
        return 0;
    }
    let feet: Vec<(f64, f64)> = columns
        .iter()
        .map(|&i| (result.supports[i].base[0], result.supports[i].base[1]))
        .collect();
    let Some(Footing {
        along,
        across,
        lo,
        hi,
        ..
    }) = narrow_footing(&feet, model)
    else {
        return 0;
    };
    let on = |f: (f64, f64), d: (f64, f64)| f.0 * d.0 + f.1 * d.1;
    let mid = (lo + hi) / 2.0;
    let reach = NARROW_SHARE * height / 2.0;
    // Both ends of the line, and its middle when it is long.
    let mut order: Vec<usize> = (0..columns.len()).collect();
    order.sort_by(|&a, &b| on(feet[a], along).total_cmp(&on(feet[b], along)));
    let mut chosen = vec![order[0], order[order.len() - 1]];
    let span = on(feet[chosen[1]], along) - on(feet[chosen[0]], along);
    if span > 4.0 * opts.grid_mm.unwrap_or(5.0) {
        chosen.insert(1, order[order.len() / 2]);
    }
    chosen.dedup();
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let lean = LEG_LEAN_DEG.to_radians().tan();
    let mut next = result.supports.len();
    let mut legs = Vec::new();
    for &k in &chosen {
        let column = &result.supports[columns[k]];
        let axis = crate::support_axis(column, &build);
        let foot = feet[k];
        for side in [-1.0, 1.0] {
            let out = mid + side * reach - on(foot, across);
            let base = Vec3::new(foot.0 + across.0 * out, foot.1 + across.1 * out, 0.0);
            // High enough on the column to lean no more than allowed,
            // below its contact cone.
            let z = axis.base_join.z + out.abs() / lean;
            if z > axis.tip_join.z - 1.0 {
                continue;
            }
            let Some(tip) = axis.point_at_z(z) else {
                continue;
            };
            let leg = ParametricSupport {
                id: format!("auto-{next}"),
                tip: [tip.x, tip.y, tip.z],
                tip_normal: {
                    let d = (base - tip).normalized();
                    [d.x, d.y, d.z]
                },
                base: [base.x, base.y, 0.0],
                base_normal: [0.0, 0.0, 1.0],
                base_on_model: false,
                parent_tip_id: Some(column.id.clone()),
                parent_base_id: None,
                ..column.clone()
            };
            // Its shaft, foot and base disc clear of the model and on the
            // plate.
            let room = crate::place::PlateFit::of(&leg, opts.plate_mm)
                .is_some_and(|f| f.clear(bvh, base.x, base.y));
            if room && support_fits(&leg, bvh, opts.plate_mm) {
                next += 1;
                legs.push(leg);
            }
        }
    }
    let added = legs.len();
    result.supports.extend(legs);
    added
}

/// How much further apart than under a flat roof tips stand on an
/// underside facing `down` (the cosine of its angle from straight down):
/// 1 when flat, and under a `large` one about 1.3 at 15°, 1.5 at 30°, 1.7
/// at 45° and 2 at 60°, then as the plate area shrinks: each layer of a
/// tilted underside is held by the one before it, the more the further it
/// tilts. A small one, which has only a few tips, keeps them closer (1.1,
/// 1.2, 1.5 and 2).
fn tilt_spread(down: f64, large: bool) -> f64 {
    const DEG: [f64; 5] = [0.0, 15.0, 30.0, 45.0, 60.0];
    const LARGE: [f64; 5] = [1.0, 1.27, 1.48, 1.7, 2.05];
    const SMALL: [f64; 5] = [1.0, 1.12, 1.22, 1.54, 2.05];
    let at = if large { LARGE } else { SMALL };
    let deg = down.clamp(-1.0, 1.0).acos().to_degrees();
    if deg >= 60.0 {
        return at[4] * 0.5 / down.max(0.25);
    }
    let k = DEG.iter().rposition(|&a| a <= deg).unwrap_or(0).min(3);
    at[k] + (at[k + 1] - at[k]) * (deg - DEG[k]) / (DEG[k + 1] - DEG[k])
}

/// Undersides facing down at least this much (−normal.z, about 63° from
/// straight down) are broad: tips stand the flat spacing apart there.
const BROAD: f64 = 0.45;

/// Which overhang candidates lie inside a broad underside: facing within
/// about 63° of straight down, with at least half the plate area round
/// them (bins `2 × spacing` wide, three each way; less on slopes steeper
/// than 45°, which cross less of it) overhanging too. Candidates stand
/// one per `cell` mm square.
fn large_flat(
    overhangs: &[Candidate],
    spacing: f64,
    cell: f64,
    origin: rs_mesh::Vec3,
) -> Vec<bool> {
    // A slope steeper than 45° crosses less of the bins' plate area.
    let slope_room = |d: f64| (d / (1.0 - d * d).max(1e-9).sqrt()).min(1.0);
    let bin = (2.0 * spacing).max(cell);
    // Bins fixed to the model (`origin`), so it gets the same tips
    // wherever it stands.
    let key = |c: &Candidate| {
        let p = c.point - origin;
        (
            (p.x / bin).floor() as i64,
            (p.y / bin).floor() as i64,
            (p.z / bin).floor() as i64,
        )
    };
    let mut count: std::collections::HashMap<(i64, i64, i64), usize> =
        std::collections::HashMap::new();
    for c in overhangs.iter().filter(|c| c.down > BROAD) {
        *count.entry(key(c)).or_default() += 1;
    }
    let needed = 0.5 * 9.0 * bin * bin / (cell * cell);
    overhangs
        .iter()
        .map(|c| {
            if c.down <= BROAD {
                return false;
            }
            let (x, y, z) = key(c);
            let around: usize = (-1..=1)
                .flat_map(|dx| (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| (dx, dy, dz))))
                .filter_map(|(dx, dy, dz)| count.get(&(x + dx, y + dy, z + dz)))
                .sum();
            around as f64 >= needed * slope_room(c.down)
        })
        .collect()
}

/// Overhang candidates stand at most one per square of this many grid
/// cells a side in each layer. Tips end up at least the spacing (or the
/// closer spacing under broad undersides) apart, so a square an eighth of that wide is plenty, where one
/// candidate per cell under a large flat roof would be millions. Every
/// square with an overhang cell keeps one, so thin overhangs are not
/// missed.
fn candidate_square(opts: &AutoSupportOptions) -> usize {
    let closest = opts.spacing_mm * opts.flat_share.map_or(1.0, |s| s.clamp(0.2, 1.0));
    ((closest / 8.0 / opts.island_step_mm.max(0.01)).floor() as usize).max(1)
}

/// Island tips with their regions' areas (mm²), and overhang tips.
type Found = (Vec<IslandStart>, Vec<Candidate>);

/// Least share of its footprint a model's faces lying on the plate cover
/// for it to stand flat on the plate ([`wants_lift`]).
pub const STANDS_FLAT_SHARE: f64 = 0.1;

/// Least area of a model's faces lying on the plate for it to stand flat
/// on the plate whatever its footprint ([`wants_lift`]), mm²: a figure on
/// a round base 12 mm across, say.
pub const STANDS_FLAT_MM2: f64 = 100.0;

/// Whether `model`, resting on the plate, wants lifting before automatic
/// supports: it rests there without standing flat (on a corner, an edge,
/// a point or a curve), so its undersides next to the plate have no room
/// for a tip and a sliver of contact holds it up. It stands flat when its
/// faces lying on the plate cover [`STANDS_FLAT_SHARE`] of its footprint
/// or [`STANDS_FLAT_MM2`]: then it prints on its base and stays. So does
/// a model already off the plate, or with nothing on it.
pub fn wants_lift(model: &Mesh) -> bool {
    let on = PlateContact::ON_PLATE_MM;
    let b = model.bounds();
    if model.triangles.is_empty() || b.min.z > on {
        return false;
    }
    let flat: f64 = (0..model.triangles.len())
        .map(|t| model.triangle(t))
        .filter(|&[p, q, r]| p.z <= on && q.z <= on && r.z <= on)
        .map(|[p, q, r]| (q - p).cross(r - p))
        .filter(|n| n.length() > 0.0 && -n.z / n.length() > 0.99)
        .map(|n| n.length() / 2.0)
        .sum();
    let footprint = (b.max.x - b.min.x) * (b.max.y - b.min.y);
    flat < (STANDS_FLAT_SHARE * footprint).min(STANDS_FLAT_MM2)
}

/// Where a model touches the plate: the edges of its faces lying on it.
pub(crate) struct PlateContact {
    edges: Vec<(rs_mesh::Vec3, rs_mesh::Vec3)>,
}

impl PlateContact {
    /// Highest a point counts as on the plate, mm.
    pub(crate) const ON_PLATE_MM: f64 = 0.05;

    pub(crate) fn of(model: &Mesh) -> Self {
        let low = |p: rs_mesh::Vec3| p.z <= Self::ON_PLATE_MM;
        let mut edges = Vec::new();
        for t in 0..model.triangles.len() {
            let [a, b, c] = model.triangle(t);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if low(p) && low(q) {
                    edges.push((p, q));
                } else if low(p) {
                    edges.push((p, p));
                }
            }
        }
        Self { edges }
    }

    /// The model stands on the plate below `p` within the overhang angle
    /// (degrees from horizontal), or within `span` mm sideways: what prints
    /// above it grows out of that, a short span off the first layers.
    pub(crate) fn holds(&self, p: rs_mesh::Vec3, overhang_angle_deg: f64, span: f64) -> bool {
        let slope = overhang_angle_deg.clamp(1.0, 89.0).to_radians().tan();
        let reach = (p.z / slope).max(span);
        self.edges.iter().any(|&(a, b)| {
            let (ax, ay, bx, by) = (a.x - p.x, a.y - p.y, b.x - p.x, b.y - p.y);
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = dx * dx + dy * dy;
            let t = if len2 < 1e-18 {
                0.0
            } else {
                (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0)
            };
            (ax + dx * t).hypot(ay + dy * t) <= reach
        })
    }
}

/// Why automatic supports leave a place out on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Excluded {
    /// In a drain hole, which a tip would plug.
    Hole,
    /// Inside a sealed cavity, where a support could never be taken out.
    Cavity,
    /// On a face buried inside the model, where two of its parts overlap.
    Buried,
}

/// The places automatic supports leave out on purpose (shared by placing
/// and by [`crate::quality`], so both judge a place alike).
pub(crate) struct Exclusions<'a> {
    bvh: &'a Bvh,
    keep_out: &'a [([f64; 3], [f64; 3], f64)],
    /// Faces lining a sealed cavity, when those get no supports.
    cavity: Option<Vec<bool>>,
}

impl<'a> Exclusions<'a> {
    pub(crate) fn new(model: &Mesh, bvh: &'a Bvh, opts: &'a AutoSupportOptions) -> Self {
        let cavity = (!opts.support_cavities)
            .then(|| rs_mesh::sealed_cavity_faces(model))
            .filter(|f| f.contains(&true));
        Self {
            bvh,
            keep_out: &opts.keep_out,
            cavity,
        }
    }

    fn plugs(&self, p: rs_mesh::Vec3) -> bool {
        self.keep_out.iter().any(|&(a, b, r)| {
            let v = |q: [f64; 3]| rs_mesh::Vec3::new(q[0], q[1], q[2]);
            let (a, b) = (v(a), v(b));
            let len = (b - a).length();
            let w = (b - a) / len.max(1e-12);
            let t = (p - a).dot(w);
            // A margin for the tip's contact, past either end too.
            t > -HOLE_MARGIN_MM
                && t < len + HOLE_MARGIN_MM
                && (p - a - w * t).length() < r + HOLE_MARGIN_MM
        })
    }

    /// Why a tip at `c` is left out, if it is; `room_bvh` holds every
    /// model a face may be buried in.
    pub(crate) fn check(&self, room_bvh: &Bvh, c: &Candidate) -> Option<Excluded> {
        if self.plugs(c.point) {
            return Some(Excluded::Hole);
        }
        if let Some(faces) = &self.cavity
            && self
                .bvh
                .closest_point(c.point, 0.05)
                .is_some_and(|h| faces[h.triangle as usize])
        {
            return Some(Excluded::Cavity);
        }
        // Solid off the surface, or just below it where a tip comes up
        // from (a face of an inner shell that faces up, its normal tipped
        // to 60°, can look clear along that normal).
        let mut hits = Vec::new();
        let p = c.point;
        (room_bvh.contains(p + c.normal * BURIED_PROBE_MM, &mut hits)
            || room_bvh.contains(p - rs_mesh::Vec3::Z * BURIED_PROBE_MM, &mut hits))
        .then_some(Excluded::Buried)
    }
}

/// Places that need tips: the lowest points of islands, and the cells
/// where the model grows sideways faster than the overhang angle allows
/// (measured over `min_gap_mm` of height, so narrower gaps bridge), both
/// lowest first.
pub(crate) fn find_candidates<'m>(
    model: &'m Mesh,
    bvh: &Bvh,
    opts: &AutoSupportOptions,
    stop: &(dyn Fn() -> bool + Sync),
) -> (Vec<IslandStart>, Vec<Candidate>, Option<LayerStack<'m>>) {
    let cell = opts.island_step_mm.max(0.01);
    let step = opts.layer_mm.max(0.01).min(cell);
    let Some(stack) = LayerStack::new(model, step, cell, stop) else {
        return (Vec::new(), Vec::new(), None);
    };
    let grid = &stack.grid;
    let back = ((opts.min_gap_mm / step).round() as usize).max(1);
    let slope = opts.overhang_angle_deg.clamp(1.0, 89.0).to_radians().tan();
    // Allowed sideways growth since `back` layers down, in cells (half a
    // cell for the fill's rounding), and the cell offsets within it.
    let reach = back as f64 * step / cell / slope + 0.5;
    let r = reach.floor() as isize;
    let disk: Vec<(isize, isize)> = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| ((dx * dx + dy * dy) as f64) <= reach * reach)
        .collect();
    let square = candidate_square(opts);
    let found: Vec<Found> = (0..stack.zs.len())
        .into_par_iter()
        .map(|k| {
            let (mut islands, mut overhangs) = (Vec::new(), Vec::new());
            if stop() {
                return (islands, overhangs);
            }
            let below = stack.below(k);
            if opts.support_islands {
                islands = stack
                    .islands(k, model, bvh)
                    .into_iter()
                    .filter(|i| i.area_mm2 >= opts.min_island_area_mm2)
                    .collect();
            }
            if !opts.support_overhangs {
                islands.retain(|i| i.tip.point.z >= opts.min_gap_mm);
                return (islands, overhangs);
            }
            // New area this layer: filled here, not in the layer below.
            let new: Vec<usize> = stack.filled[k].not_in(below);
            // A new cell needs a tip when nothing `back` layers down lies
            // within `reach` cells. Looking around each new cell is cheaper
            // than a distance map of the whole layer unless the new area
            // is large.
            let far: Vec<bool> = if k < back || new.is_empty() {
                vec![true; new.len()]
            } else if new.len() * disk.len() < 4 * stack.filled[k].len() {
                let old = &stack.filled[k - back];
                new.iter()
                    .map(|&c| {
                        let (x, y) = ((c % grid.w) as isize, (c / grid.w) as isize);
                        !disk.iter().any(|&(dx, dy)| {
                            let (nx, ny) = (x + dx, y + dy);
                            nx >= 0
                                && ny >= 0
                                && (nx as usize) < grid.w
                                && (ny as usize) < grid.h
                                && old[ny as usize * grid.w + nx as usize]
                        })
                    })
                    .collect()
            } else {
                let d = grid.distance_sq(&stack.filled[k - back]);
                new.iter().map(|&c| d[c] > reach * reach).collect()
            };
            let mut taken = std::collections::HashSet::new();
            for (&c, far) in new.iter().zip(far) {
                let cell = (c % grid.w, c / grid.w);
                let key = (cell.0 / square, cell.1 / square);
                if far
                    && !taken.contains(&key)
                    && let Some(found) = surface_at(
                        model,
                        bvh,
                        grid,
                        cell,
                        stack.zs[k],
                        (back + 1) as f64 * step,
                    )
                {
                    taken.insert(key);
                    overhangs.push(found);
                }
            }
            // Regions standing on the plate hold themselves.
            islands.retain(|i| i.tip.point.z >= opts.min_gap_mm);
            overhangs.retain(|c| c.point.z >= opts.min_gap_mm);
            (islands, overhangs)
        })
        .collect();
    let (mut islands, mut overhangs): Found = (Vec::new(), Vec::new());
    for (i, o) in found {
        islands.extend(i);
        overhangs.extend(o);
    }
    islands.sort_by(|a, b| {
        let (a, b) = (a.tip.point, b.tip.point);
        a.z.total_cmp(&b.z)
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    sort_low_first(&mut overhangs);
    (islands, overhangs, Some(stack))
}

/// Extra tips under islands whose part grows heavy (see
/// [`SecondaryOptions`]): for each island tip in `starts`, the tips found
/// on the steep part of the underside it grows from (steeper than the
/// overhang angle; flatter parts get overhang tips), with their size
/// class and spacing.
fn secondary_candidates(
    model: &Mesh,
    bvh: &Bvh,
    stack: &LayerStack,
    starts: &[Candidate],
    sec: &SecondaryOptions,
    overhang_angle_deg: f64,
) -> Vec<(Candidate, usize, f64)> {
    let g = &stack.grid;
    // Undersides flatter than the overhang angle get overhang tips spaced
    // for what they hold; extra tips go only on the steeper ones.
    let overhang = overhang_angle_deg.clamp(0.0, 90.0).to_radians().cos();
    let cell_volume = g.cell * g.cell * stack.z_step;
    let flat = sec.max_slope_deg.clamp(0.0, 90.0).to_radians().cos();
    let layers = |h: f64| (h / stack.z_step).round().max(1.0) as usize;
    let reach = sec
        .sizes
        .iter()
        .filter(|s| s.on)
        .map(|s| layers(s.height_mm))
        .max()
        .unwrap_or(0);
    if reach == 0 {
        return Vec::new();
    }
    // The heights of the undersides extra tips may go on; an island with
    // none over its reach needs no weighing.
    let steep: Vec<(f64, f64)> = (0..model.triangles.len())
        .filter(|&t| {
            let down = -crate::layers::normal_of(model, t as u32).z;
            down >= flat && down < overhang
        })
        .map(|t| {
            let [a, b, c] = model.triangle(t);
            (a.z.min(b.z).min(c.z), a.z.max(b.z).max(c.z))
        })
        .collect();
    let span = reach as f64 * stack.z_step;
    // Each start's island: its layer and its cells there (under its tip,
    // or the nearest filled cell around it). Tips on one island weigh the
    // same part, so it is followed up once.
    let mut islands: Vec<(usize, f64, Vec<usize>)> = starts
        .par_iter()
        .filter_map(|c| {
            let (z0, z1) = (c.point.z - stack.z_step, c.point.z + span + stack.z_step);
            if !steep.iter().any(|&(lo, hi)| hi >= z0 && lo <= z1) {
                return None;
            }
            let k0 = stack.layer_at(c.point.z);
            let cx = ((c.point.x - g.x0) / g.cell).floor() as isize;
            let cy = ((c.point.y - g.y0) / g.cell).floor() as isize;
            let seed = (0..=2isize)
                .flat_map(|r| {
                    (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| (cx + dx, cy + dy)))
                })
                .filter(|&(x, y)| x >= 0 && y >= 0 && (x as usize) < g.w && (y as usize) < g.h)
                .map(|(x, y)| y as usize * g.w + x as usize)
                .find(|&i| stack.filled[k0][i])?;
            let mut region = stack.grow(k0, &[seed]);
            region.sort_unstable();
            Some((k0, c.point.z, region))
        })
        .collect();
    // The lowest tip of each island stands for it.
    islands.sort_by(|a, b| {
        (a.0, a.2.first())
            .cmp(&(b.0, b.2.first()))
            .then(a.1.total_cmp(&b.1))
    });
    islands.dedup_by(|b, a| a.0 == b.0 && a.2.first() == b.2.first());
    let mut found: Vec<Vec<(Candidate, usize, f64)>> = islands
        .par_iter()
        .map(|(k0, z, island)| {
            let k0 = *k0;
            // Follow it up, weighing it at each size's height.
            let mut region = island.clone();
            let mut volume = region.len() as f64 * cell_volume;
            let mut at: [Option<(f64, Vec<usize>, usize)>; 3] = [None, None, None];
            for k in k0 + 1..=(k0 + reach).min(stack.zs.len() - 1) {
                region = stack.grow(k, &region);
                if region.is_empty() {
                    break;
                }
                volume += region.len() as f64 * cell_volume;
                for (i, s) in sec.sizes.iter().enumerate() {
                    if s.on && k - k0 == layers(s.height_mm) {
                        at[i] = Some((volume, region.clone(), k));
                    }
                }
            }
            let Some((class, (_, footprint, top))) = (0..3).rev().find_map(|i| {
                let s = &sec.sizes[i];
                at[i]
                    .as_ref()
                    .filter(|(v, _, _)| *v >= s.min_volume_mm3)
                    .map(|a| (i, a))
            }) else {
                return Vec::new();
            };
            let spacing = sec.sizes[class].spacing_mm.max(g.cell);
            let stride = ((spacing / 3.0 / g.cell).floor() as usize).max(1);
            let (z0, z1) = (*z, stack.zs[*top]);
            // Only the underside grown out of the island: no farther from
            // it than a side at the overhang angle reaches over the size's
            // height (once the island joins a larger part, the rest of
            // that part's underside is not what it carries).
            let out = ((z1 - z0) / overhang_angle_deg.clamp(5.0, 85.0).to_radians().tan()
                + spacing)
                / g.cell;
            let (mut lo, mut hi) = ((usize::MAX, usize::MAX), (0, 0));
            for &i in island {
                let (x, y) = (i % g.w, i / g.w);
                lo = (lo.0.min(x), lo.1.min(y));
                hi = (hi.0.max(x), hi.1.max(y));
            }
            let near = |i: usize| {
                let (x, y) = ((i % g.w) as f64, (i / g.w) as f64);
                x >= lo.0 as f64 - out
                    && x <= hi.0 as f64 + out
                    && y >= lo.1 as f64 - out
                    && y <= hi.1 as f64 + out
            };
            footprint
                .iter()
                .filter(|&&i| near(i))
                .filter(|&&i| (i % g.w).is_multiple_of(stride) && (i / g.w).is_multiple_of(stride))
                .filter_map(|&i| {
                    surface_at(
                        model,
                        bvh,
                        g,
                        (i % g.w, i / g.w),
                        z1,
                        z1 - z0 + stack.z_step,
                    )
                })
                .filter(|t| t.down >= flat && t.down < overhang && t.point.z >= z0 - stack.z_step)
                .map(|t| (t, class, spacing))
                .collect()
        })
        .collect();
    let mut out: Vec<(Candidate, usize, f64)> = found.drain(..).flatten().collect();
    out.sort_by(|a, b| {
        let (a, b) = (a.0.point, b.0.point);
        a.z.total_cmp(&b.z)
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    out
}

/// `p` is on an edge where the model also faces up (within 0.03 mm of a
/// face turned up more than about 15°): half a tip's contact there would
/// press on a face that needs no support.
fn on_top_edge(model: &Mesh, bvh: &Bvh, p: rs_mesh::Vec3) -> bool {
    let mut near = Vec::new();
    bvh.query_sphere(p, 0.03, &mut near);
    near.iter()
        .any(|&t| model.face_normal(t as usize).normalized().z > 0.25)
}

/// Least distance steadying points keep in from their face's corners, mm.
const INSET_MM: f64 = 0.5;

/// Tips steadying steep undersides (see [`SteadyingOptions`]): points over
/// each large enough patch of underside between the overhang angle and
/// `max_slope_deg`, lowest first.
fn steadying_candidates(
    model: &Mesh,
    st: &SteadyingOptions,
    opts: &AutoSupportOptions,
) -> Vec<Candidate> {
    let lo = opts.overhang_angle_deg.clamp(0.0, 90.0);
    let hi = st.max_slope_deg.clamp(lo, 90.0);
    // Sampled finely, or tips end up well past their spacing apart.
    underside_points(model, (lo, hi), st.min_area_mm2, st.spacing_mm / 10.0, opts)
}

/// Places under ledges: points over each large enough patch of underside
/// flatter than the overhang angle (as large as steadied patches, see
/// [`SteadyingOptions::min_area_mm2`]), lowest first.
fn ledge_candidates(model: &Mesh, opts: &AutoSupportOptions) -> Vec<Candidate> {
    let hi = opts.overhang_angle_deg.clamp(0.0, 90.0);
    let min_area = opts.steadying.as_ref().map_or(0.0, |s| s.min_area_mm2);
    underside_points(model, (0.0, hi), min_area, opts.spacing_mm / 10.0, opts)
}

/// Points about `fine` mm apart over each patch of underside of at least
/// `min_area` mm² whose slope is in `lo..hi` degrees from horizontal,
/// lowest first.
fn underside_points(
    model: &Mesh,
    (lo, hi): (f64, f64),
    min_area: f64,
    fine: f64,
    opts: &AutoSupportOptions,
) -> Vec<Candidate> {
    let tris: Vec<u32> = (0..model.triangles.len() as u32)
        .filter(|&t| {
            let n = crate::layers::normal_of(model, t);
            let slope = (-n.z).clamp(-1.0, 1.0).acos().to_degrees();
            n.z < 0.0 && slope >= lo && slope < hi
        })
        .collect();
    let (patch, n) = crate::layers::patches(model, &tris);
    let mut area = vec![0.0; n];
    for (&t, &p) in tris.iter().zip(&patch) {
        let [a, b, c] = model.triangle(t as usize);
        area[p] += (b - a).cross(c - a).length() / 2.0;
    }
    let fine = fine.max(0.1);
    let mut out: Vec<Candidate> = tris
        .iter()
        .zip(&patch)
        .filter(|(_, p)| area[**p] >= min_area)
        .flat_map(|(&t, _)| {
            let [p0, p1, p2] = model.triangle(t as usize);
            let normal = crate::layers::normal_of(model, t);
            let longest = (p1 - p0)
                .length()
                .max((p2 - p1).length())
                .max((p0 - p2).length());
            let k = (longest / fine).ceil().max(1.0) as usize;
            // Points a little inside the face — a tenth of the way to its
            // middle, and at least `INSET_MM` — so none sits on an edge
            // shared with a face that holds nothing up.
            let mid = (p0 + p1 + p2) / 3.0;
            let mut pts = vec![mid];
            for i in 0..=k {
                for j in 0..=k - i {
                    let (u, w) = (i as f64 / k as f64, j as f64 / k as f64);
                    let q = p0 + (p1 - p0) * u + (p2 - p0) * w;
                    let d = (q - mid).length();
                    let keep = if d > 1e-9 {
                        (1.0 - INSET_MM / d).clamp(0.0, 0.9)
                    } else {
                        0.0
                    };
                    pts.push(mid + (q - mid) * keep);
                }
            }
            pts.into_iter()
                .filter(|p| p.z >= opts.min_gap_mm)
                .map(move |p| Candidate::on_surface(p, normal))
        })
        .collect();
    sort_low_first(&mut out);
    out
}

/// The load on each tip at `tips`, mm³: `spacing`² times the average
/// height of solid model over the model's cells in a square `spacing`
/// wide round it, each column counted from the tip's layer up to its
/// first gap (see [`LoadSizing`]). One sweep down the layers keeps every
/// cell's solid run above the current layer.
fn loads(stack: &LayerStack, tips: Vec<rs_mesh::Vec3>, spacing: f64) -> Vec<f64> {
    let g = &stack.grid;
    let layer_of = |z: f64| stack.layer_at(z);
    // Tips by layer, highest first.
    let mut order: Vec<usize> = (0..tips.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(layer_of(tips[i].z)));
    let half = ((spacing.max(g.cell) / 2.0) / g.cell).round() as isize;
    let share = spacing.max(g.cell).powi(2);
    let mut run = vec![0u32; g.w * g.h];
    let mut out = vec![0.0; tips.len()];
    let mut next = 0;
    for k in (0..stack.zs.len()).rev() {
        for (r, on) in run.iter_mut().zip(stack.filled[k].iter()) {
            *r = if on { *r + 1 } else { 0 };
        }
        while next < order.len() && layer_of(tips[order[next]].z) == k {
            let p = tips[order[next]];
            let cx = ((p.x - g.x0) / g.cell).floor() as isize;
            let cy = ((p.y - g.y0) / g.cell).floor() as isize;
            let (mut layers, mut cells) = (0u64, 0u64);
            for y in (cy - half).max(0)..=(cy + half).min(g.h as isize - 1) {
                for x in (cx - half).max(0)..=(cx + half).min(g.w as isize - 1) {
                    let r = run[y as usize * g.w + x as usize];
                    layers += u64::from(r);
                    cells += u64::from(r > 0);
                }
            }
            if cells > 0 {
                out[order[next]] = layers as f64 / cells as f64 * stack.z_step * share;
            }
            next += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::{Mat4, Vec3, cuboid};

    fn run(model: &Mesh, opts: &AutoSupportOptions) -> AutoSupportResult {
        let bvh = Bvh::build(model);
        auto_supports(model, &bvh, None, opts, &|_| {}, &AtomicBool::new(false)).unwrap()
    }

    /// A preset placing one way at a time, as tests of each rule need:
    /// overhang tips counted by the load they carry (tips farther apart,
    /// closer under flat roofs), each standing where it falls, with no
    /// grid, braces, extra tips under heavy islands or steadying tips.
    fn by_area(preset: SupportPreset) -> AutoSupportOptions {
        let (spacing, min_tip, flat_share, tip_mm2) = match preset {
            SupportPreset::Light => (4.0, 1.5, 1.5, 24.0),
            SupportPreset::Medium => (3.0, 2.0, 5.0 / 3.0, 18.0),
            SupportPreset::Heavy => (2.5, 3.5, 2.0, 10.0),
        };
        AutoSupportOptions {
            spacing_mm: spacing,
            min_tip_spacing_mm: min_tip,
            flat_share: Some(flat_share),
            grid_mm: None,
            brace_above_mm: None,
            budget: Some(LoadBudget::with_tip_mm2(tip_mm2)),
            secondary: None,
            steadying: None,
            ..AutoSupportOptions::for_preset(preset)
        }
    }

    /// A thin plate tilted up from the plate grows a narrow band of new
    /// area each layer, held by the layers already cured: counting tips by
    /// the load they carry gives it fewer than spacing them evenly over
    /// its whole underside, and leaves nothing in mid-air or out of reach.
    /// A flat roof, which no layer below reaches, keeps its spacing.
    #[test]
    fn tilted_plate_gets_tips_by_load_not_by_area() {
        let medium = by_area(SupportPreset::Medium);
        let even = AutoSupportOptions {
            budget: None,
            ..medium.clone()
        };
        for deg in [0.0, 15.0, 30.0, 45.0] {
            let mut m = cuboid(Vec3::new(-25.0, -5.0, -1.0), Vec3::new(25.0, 5.0, 1.0));
            m.transform(&rs_mesh::Mat4::rotation(Vec3::Y, f64::to_radians(deg)));
            let b = m.bounds();
            m.transform(&rs_mesh::Mat4::translation(Vec3::new(
                0.0,
                0.0,
                5.0 - b.min.z,
            )));
            let bvh = Bvh::build(&m);
            let by_load = run(&m, &medium).supports.len();
            let spread = run(&m, &even).supports.len();
            if deg == 0.0 {
                assert_eq!(by_load, spread, "a flat roof keeps its spacing");
            } else {
                assert!(
                    4 * by_load <= 3 * spread && by_load <= 18,
                    "{deg}°: {by_load} tips by load, {spread} spread evenly"
                );
            }
            let check = crate::QualityOptions::for_auto(medium.clone());
            let placed = run(&m, &medium).supports;
            let q = crate::assess(&m, &bvh, &placed, &crate::BuildOptions::default(), &check);
            assert!(
                q.islands_left == 0 && q.uncovered.is_empty() && q.overloaded_layers == 0,
                "{deg}°: {} left, {} out of reach, {} overloaded",
                q.islands_left,
                q.uncovered.len(),
                q.overloaded_layers
            );
        }
    }

    /// A slab pushed through a block, as models built from overlapping
    /// parts are: the slab's underside inside the block holds nothing up
    /// and gets no tip, and no shaft runs through the block.
    #[test]
    fn faces_buried_in_overlapping_parts_get_no_supports() {
        let mut m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 20.0));
        m.append(&cuboid(
            Vec3::new(-10.0, 0.0, 8.0),
            Vec3::new(20.0, 10.0, 10.0),
        ));
        let bvh = Bvh::build(&m);
        let r = run(&m, &AutoSupportOptions::for_preset(SupportPreset::Medium));
        let buried = |p: [f64; 3]| (0.5..9.5).contains(&p[0]) && (p[2] - 8.0).abs() < 0.5;
        assert!(
            !r.supports.iter().any(|s| buried(s.tip)),
            "{:?}",
            r.supports
        );
        let wings = |x0: f64, x1: f64| r.supports.iter().any(|s| (x0..x1).contains(&s.tip[0]));
        assert!(
            wings(-10.0, 0.0) && wings(10.0, 20.0),
            "the slab's wings are held"
        );
        let mut hits = Vec::new();
        for s in &r.supports {
            let a = crate::support_axis(s, &crate::BuildOptions::default());
            for k in 0..=40 {
                let q = a.tip_join.lerp(a.base_join, f64::from(k) / 40.0);
                assert!(
                    !bvh.contains(q, &mut hits),
                    "{} runs through at {q:?}",
                    s.id
                );
            }
        }
    }

    #[test]
    fn supports_are_sized_by_what_they_hold() {
        // Overhangs 10 mm up on a post: a 1 mm thin shelf, a 30 mm block
        // and a 50 mm one; and a tiny and a wider floating island.
        let mut m = cuboid(Vec3::new(-2.0, -2.0, 0.0), Vec3::new(2.0, 2.0, 10.0));
        m.append(&cuboid(
            Vec3::new(-20.0, -2.0, 10.0),
            Vec3::new(-2.0, 2.0, 11.0),
        ));
        m.append(&cuboid(
            Vec3::new(2.0, -2.0, 10.0),
            Vec3::new(20.0, 2.0, 40.0),
        ));
        m.append(&cuboid(
            Vec3::new(-2.0, 2.0, 10.0),
            Vec3::new(2.0, 20.0, 60.0),
        ));
        m.append(&cuboid(
            Vec3::new(-1.0, 20.0, 5.0),
            Vec3::new(0.0, 21.0, 6.0),
        ));
        m.append(&cuboid(
            Vec3::new(-2.0, 30.0, 5.0),
            Vec3::new(2.0, 34.0, 6.0),
        ));
        let mut opts = by_area(SupportPreset::Medium);
        opts.sizing = Some(LoadSizing::default());
        let r = run(&m, &opts);
        let shapes = LoadSizing::default().shapes;
        // Tips low over the plate are shortened to fit: the shape is the
        // rest.
        let shape = |s: &SupportSettings| SupportSettings {
            tip: s
                .tip
                .clone()
                .map(|t| rs_scene::support::TipSettings { length: 0.0, ..t }),
            ..s.clone()
        };
        let size = |s: &ParametricSupport| {
            shapes
                .iter()
                .position(|x| Some(shape(x)) == s.settings.as_ref().map(shape))
                .expect("a sized shape")
        };
        let under = |x0: f64, x1: f64, y0: f64, y1: f64| -> Vec<usize> {
            r.supports
                .iter()
                .filter(|s| (x0..=x1).contains(&s.tip[0]) && (y0..=y1).contains(&s.tip[1]))
                .map(size)
                .collect()
        };
        let shelf = under(-20.0, -3.0, -2.0, 2.0);
        let block = under(3.0, 20.0, -2.0, 2.0);
        let tall = under(-2.0, 2.0, 3.0, 20.0);
        assert!(!shelf.is_empty() && !block.is_empty() && !tall.is_empty());
        // About 3 × 3 mm each: 9, 270 and 450 mm³, edges as the middle.
        assert!(shelf.iter().all(|&c| c == 0), "{shelf:?}");
        assert!(block.iter().all(|&c| c == 1), "{block:?}");
        assert!(tall.iter().all(|&c| c == 2), "{tall:?}");
        // 1 mm² island small, 16 mm² large.
        assert_eq!(under(-1.0, 0.0, 20.0, 21.0), [0]);
        assert!(under(-2.0, 2.0, 30.0, 34.0).contains(&2));
        assert_eq!(r.sizes.iter().sum::<usize>(), r.supports.len());
        assert!(r.notes.iter().any(|n| n.starts_with("Sized by load")));
    }

    /// An upside-down pyramid floating 10 mm up, its sides 60° from
    /// horizontal: too steep for overhang tips, so one island tip at its
    /// point holds it all.
    fn hanging_pyramid() -> Mesh {
        let s = 10.0 * 30f64.to_radians().tan();
        let mut pos = vec![[0.0f32, 0.0, 10.0]];
        for (x, y) in [(-s, -s), (s, -s), (s, s), (-s, s)] {
            pos.push([x as f32, y as f32, 20.0]);
        }
        let mut tri = vec![[1, 2, 3], [1, 3, 4]];
        for k in 1..=4u32 {
            tri.push([0, k % 4 + 1, k]);
        }
        Mesh::new(pos, tri)
    }

    #[test]
    fn close_islands_each_keep_their_own_tip() {
        // Two fingertips 3 mm apart hanging 5 mm up, joined only by a bar
        // 6 mm higher; two bumps 1.5 mm apart that join 0.2 mm above them;
        // and two blocks 0.05 mm apart, closer than the detection grid.
        let mut fingers = cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 1.0, 12.0));
        fingers.append(&cuboid(Vec3::new(3.0, 0.0, 5.0), Vec3::new(4.0, 1.0, 12.0)));
        fingers.append(&cuboid(
            Vec3::new(0.0, 0.0, 12.0),
            Vec3::new(4.0, 1.0, 13.0),
        ));
        let mut opts = by_area(SupportPreset::Heavy);
        opts.support_overhangs = false;
        assert!(opts.min_tip_spacing_mm > 3.2, "the old rule would drop one");
        let r = run(&fingers, &opts);
        assert_eq!(r.islands, 2, "{:?}", r.supports);
        let mut bumps = cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.6, 1.0, 5.2));
        bumps.append(&cuboid(Vec3::new(1.5, 0.0, 5.0), Vec3::new(2.1, 1.0, 5.2)));
        bumps.append(&cuboid(Vec3::new(0.0, 0.0, 5.2), Vec3::new(2.1, 1.0, 7.0)));
        let r = run(&bumps, &opts);
        assert_eq!(r.islands, 2, "{:?}", r.supports);
        let mut blocks = cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.5, 1.5, 6.0));
        blocks.append(&cuboid(
            Vec3::new(1.55, 0.0, 5.0),
            Vec3::new(3.05, 1.5, 6.0),
        ));
        assert!(opts.island_step_mm > 0.05);
        let r = run(&blocks, &opts);
        assert_eq!(r.islands, 2, "{:?}", r.supports);
    }

    #[test]
    fn heavy_islands_get_secondary_tips() {
        let m = hanging_pyramid();
        // Overhang tips spaced evenly: the load budget gives a part this
        // steep more tips of its own, for the film's pull.
        let mut opts = AutoSupportOptions {
            budget: None,
            ..by_area(SupportPreset::Medium)
        };
        let alone = run(&m, &opts);
        assert_eq!(alone.supports.len(), 1, "{alone:?}");
        opts.secondary = Some(SecondaryOptions::default());
        let r = run(&m, &opts);
        // Within 3.2 mm it holds about 15 mm³, the large size: more tips
        // over the underside it grew from, 1.8 mm apart.
        assert!(r.supports.len() >= 3, "{:?}", r.supports);
        for s in &r.supports {
            assert!(s.tip[2] <= 10.0 + 3.3, "{:?}", s.tip);
        }
        for (i, a) in r.supports.iter().enumerate() {
            for b in &r.supports[i + 1..] {
                let d = (0..3).map(|k| (a.tip[k] - b.tip[k]).powi(2)).sum::<f64>();
                assert!(d.sqrt() >= 1.8 - 1e-9);
            }
        }
        assert!(
            r.notes.iter().any(|n| n.contains("grows heavy")),
            "{:?}",
            r.notes
        );
        // Too light for any size: none.
        let mut light = SecondaryOptions::default();
        for size in &mut light.sizes {
            size.min_volume_mm3 = 1e6;
        }
        opts.secondary = Some(light);
        assert_eq!(run(&m, &opts).supports.len(), 1);
    }

    #[test]
    fn steep_undersides_get_sparse_steadying_tips() {
        let m = hanging_pyramid();
        // Overhang tips spaced evenly: the load budget gives a part this
        // steep more tips of its own, for the film's pull.
        let mut opts = AutoSupportOptions {
            budget: None,
            ..by_area(SupportPreset::Medium)
        };
        opts.steadying = Some(SteadyingOptions::default());
        let r = run(&m, &opts);
        let ultra = steadying_settings();
        let steady: Vec<_> = r
            .supports
            .iter()
            .filter(|s| s.settings.as_ref() == Some(&ultra))
            .collect();
        // About 120 mm² of 60° sides at 7.9 mm.
        assert!(steady.len() >= 2, "{:?}", r.supports);
        assert_eq!(r.supports.len(), steady.len() + 1);
        assert_eq!(r.islands, 1);
        // Sides steeper than the limit are left alone.
        opts.steadying = Some(SteadyingOptions {
            max_slope_deg: 55.0,
            ..SteadyingOptions::default()
        });
        assert_eq!(run(&m, &opts).supports.len(), 1);
    }

    /// A tall wedge, its side 75° steep, held along its low edge: the side
    /// is steadied over its whole height, tips the steadying spacing
    /// apart, an island's tip close by or not.
    #[test]
    fn steadying_tips_keep_their_spacing_from_each_other() {
        let mut m = cuboid(Vec3::new(0.0, -10.0, 0.0), Vec3::new(60.0, 10.0, 2.0));
        m.transform(&Mat4::rotation(Vec3::Y, -75f64.to_radians()));
        let b = m.bounds();
        m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, 10.0 - b.min.z)));
        let opts = AutoSupportOptions {
            budget: None,
            steadying: Some(SteadyingOptions::default()),
            ..by_area(SupportPreset::Medium)
        };
        let tips = |opts: &AutoSupportOptions| -> Vec<Vec3> {
            run(&m, opts)
                .supports
                .iter()
                .filter(|s| s.settings.as_ref() == Some(&steadying_settings()))
                .map(|s| Vec3::new(s.tip[0], s.tip[1], s.tip[2]))
                .collect()
        };
        let free = tips(&opts);
        let closest = |t: &[Vec3]| {
            let mut d = f64::INFINITY;
            for (i, a) in t.iter().enumerate() {
                for b in &t[..i] {
                    d = d.min((*a - *b).length());
                }
            }
            d
        };
        assert!(closest(&free) >= 7.9 - 1e-6, "{free:?}");
        // 1200 mm² of side: at least one tip for every 100 mm².
        assert!(free.len() >= 12, "{}", free.len());
        // Tips already holding the side every 8 mm up its middle take none
        // of these away from its edges.
        let held = AutoSupportOptions {
            held_tips: free
                .iter()
                .map(|t| [t.x, t.y, t.z])
                .filter(|t| t[1].abs() < 3.0)
                .collect(),
            ..opts.clone()
        };
        let beside = tips(&held);
        assert!(beside.len() >= free.len() / 2, "{beside:?}");
        assert!(beside.iter().all(|t| {
            held.held_tips
                .iter()
                .all(|&[x, y, z]| (*t - Vec3::new(x, y, z)).length() >= held.spacing_mm - 1e-6)
        }));
    }

    /// A sign standing upright with a bar raised 0.6 mm off its face: the
    /// bar's underside is too narrow for the layers to show as an overhang,
    /// and gets tips along it all the same, standing on the plate. One
    /// over a wide shelf, where they would mark the model, gets none.
    #[test]
    fn narrow_ledges_get_tips_that_stand_on_the_plate() {
        let sign = |shelf: bool| {
            let mut m = cuboid(Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, 5.0, 40.0));
            m.append(&cuboid(
                Vec3::new(-15.0, -0.6, 30.0),
                Vec3::new(15.0, 0.1, 33.0),
            ));
            if shelf {
                m.append(&cuboid(
                    Vec3::new(-60.0, -60.0, 0.0),
                    Vec3::new(60.0, 0.1, 3.0),
                ));
            }
            m
        };
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let under = |r: &AutoSupportResult| {
            r.supports
                .iter()
                .filter(|s| s.parent_tip_id.is_none() && (s.tip[2] - 30.0).abs() < 0.01)
                .count()
        };
        // 30 mm of ledge at 3 mm.
        let r = run(&sign(false), &opts);
        assert!((8..=11).contains(&under(&r)), "{:?}", r.notes);
        assert!(r.supports.iter().all(|s| !s.mini), "{:?}", r.notes);
        let r = run(&sign(true), &opts);
        assert_eq!(under(&r), 0, "{:?}", r.notes);
    }

    /// Tips stand further apart the more an underside tilts, and more so
    /// under a large one.
    #[test]
    fn tips_spread_out_as_undersides_tilt() {
        let at = |deg: f64, large: bool| tilt_spread(deg.to_radians().cos(), large);
        for large in [false, true] {
            assert!((at(0.0, large) - 1.0).abs() < 1e-9);
            for d in 1..=60 {
                assert!(at(f64::from(d), large) >= at(f64::from(d - 1), large));
            }
        }
        assert!((at(30.0, true) - 1.48).abs() < 1e-9 && (at(30.0, false) - 1.22).abs() < 1e-9);
        assert!((at(60.0, true) - at(60.0, false)).abs() < 1e-9);
    }

    #[test]
    fn flat_overhangs_get_their_own_spacing_and_tall_ones_braces() {
        // A slab 25 mm up, 30 × 30 mm of flat underside; and a thin bar.
        let slab = cuboid(Vec3::new(0.0, 0.0, 25.0), Vec3::new(30.0, 30.0, 27.0));
        let medium = by_area(SupportPreset::Medium);
        let plain = run(&slab, &medium);
        let opts = AutoSupportOptions {
            flat_share: Some(0.7),
            brace_above_mm: Some(20.0),
            ..medium.clone()
        };
        let r = run(&slab, &opts);
        let tips = |r: &AutoSupportResult| {
            r.supports
                .iter()
                .filter(|s| s.parent_tip_id.is_none() && s.parent_base_id.is_none())
                .count()
        };
        // Medium spreads tips on a broad roof to 5 mm (its edges keep
        // 3 mm): well under the tips of spacing it like
        // any overhang.
        let even = AutoSupportOptions {
            flat_share: None,
            ..medium.clone()
        };
        let (e, a) = (tips(&run(&slab, &even)), tips(&plain));
        assert!(a * 10 <= e * 6, "{e} -> {a}");
        // 0.7 of the spacing: about twice the tips per area of `even`.
        let b = tips(&r);
        assert!(b * 10 >= e * 16, "{e} -> {b}");
        assert!(
            r.notes.iter().any(|n| n.contains("2.1 mm apart")),
            "{:?}",
            r.notes
        );
        // Braces join pairs of the tall supports, by their ids.
        let braces: Vec<_> = r
            .supports
            .iter()
            .filter(|s| s.parent_tip_id.is_some() && s.parent_base_id.is_some())
            .collect();
        assert!(!braces.is_empty(), "{:?}", r.notes);
        let ids: std::collections::HashSet<&str> =
            r.supports.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), r.supports.len());
        assert!(
            braces
                .iter()
                .all(|b| ids.contains(b.parent_tip_id.as_deref().unwrap()))
        );
        // Under 20 mm nothing is braced.
        let low = cuboid(Vec3::new(0.0, 0.0, 10.0), Vec3::new(30.0, 30.0, 12.0));
        assert_eq!(run(&low, &opts).supports.len(), tips(&run(&low, &opts)));
        // A narrow bar's underside is flat too: its tips stand as close
        // as under the broad roof, more of them than spaced like any
        // overhang.
        let bar = cuboid(Vec3::new(0.0, 0.0, 10.0), Vec3::new(30.0, 1.0, 12.0));
        let (e, b) = (tips(&run(&bar, &even)), tips(&run(&bar, &opts)));
        assert!(b > e, "{e} -> {b}");
    }

    /// A slab 10 mm up: the tips stay where they are, the supports
    /// gather on a 5 mm grid fixed to the middle of the slab — one column
    /// standing on each node, the other tips branching off it — and moved
    /// on the plate, the slab gets the same supports moved with it.
    /// A slab 10 mm up: the tips stay where they are, the supports
    /// gather on a 5 mm grid fixed to the middle of the slab — one column
    /// standing on each node, the other tips branching off it — and moved
    /// on the plate, the slab gets the same supports moved with it.
    #[test]
    fn zz_position_probe() {
        for (dx, dy) in [
            (0.0, 0.0),
            (37.25, -11.5),
            (0.0, -11.5),
            (37.25, 0.0),
            (1.0, 0.0),
            (0.0, 1.0),
        ] {
            let m = cuboid(
                Vec3::new(dx, dy, 10.0),
                Vec3::new(dx + 20.0, dy + 10.0, 12.0),
            );
            for (name, o) in [
                (
                    "loose",
                    AutoSupportOptions {
                        grid_mm: None,
                        brace_above_mm: None,
                        secondary: None,
                        steadying: None,
                        budget: None,
                        ..AutoSupportOptions::for_preset(SupportPreset::Medium)
                    },
                ),
                (
                    "budget",
                    AutoSupportOptions {
                        grid_mm: None,
                        brace_above_mm: None,
                        secondary: None,
                        steadying: None,
                        ..AutoSupportOptions::for_preset(SupportPreset::Medium)
                    },
                ),
                (
                    "sec",
                    AutoSupportOptions {
                        grid_mm: None,
                        brace_above_mm: None,
                        steadying: None,
                        ..AutoSupportOptions::for_preset(SupportPreset::Medium)
                    },
                ),
                (
                    "all",
                    AutoSupportOptions {
                        grid_mm: None,
                        brace_above_mm: None,
                        ..AutoSupportOptions::for_preset(SupportPreset::Medium)
                    },
                ),
            ] {
                let r = run(&m, &o);
                eprintln!("{dx} {dy} {name}: {} {:?}", r.supports.len(), r.notes);
            }
        }
    }

    #[test]
    fn supports_stand_on_a_grid_fixed_to_the_model() {
        let at = |dx: f64, dy: f64| {
            cuboid(
                Vec3::new(dx, dy, 10.0),
                Vec3::new(dx + 20.0, dy + 10.0, 12.0),
            )
        };
        let opts = AutoSupportOptions {
            brace_above_mm: None,
            ..AutoSupportOptions::for_preset(SupportPreset::Medium)
        };
        let loose = AutoSupportOptions {
            grid_mm: None,
            ..opts.clone()
        };
        let r = run(&at(0.0, 0.0), &opts);
        let plain = run(&at(0.0, 0.0), &loose);
        let tip = |s: &ParametricSupport| s.tip.map(|v| (v * 1e6).round() as i64);
        let mut tips: Vec<_> = r.supports.iter().map(tip).collect();
        let mut was: Vec<_> = plain.supports.iter().map(tip).collect();
        tips.sort();
        was.sort();
        assert_eq!(tips, was);
        let node = |v: f64, mid: f64| {
            let k = (v - mid) / 5.0;
            ((k - k.round()).abs() < 1e-9).then_some(k.round() as i64)
        };
        let mut nodes = std::collections::HashSet::new();
        let (mut pillars, mut branches) = (0, 0);
        for s in &r.supports {
            if let Some(parent) = &s.parent_base_id {
                assert!(
                    r.supports
                        .iter()
                        .any(|p| &p.id == parent && p.parent_base_id.is_none())
                );
                branches += 1;
            } else if let (Some(i), Some(j)) = (node(s.base[0], 10.0), node(s.base[1], 5.0)) {
                assert_eq!(s.base[2], 0.0);
                assert!(nodes.insert((i, j)), "two on {i},{j}");
                pillars += 1;
            }
        }
        assert!(
            pillars >= 6 && branches > pillars,
            "{pillars} columns, {branches} branches"
        );
        assert_eq!(run(&at(0.0, 0.0), &opts), r, "deterministic");
        let moved = run(&at(37.25, -11.5), &opts);
        assert_eq!(moved.supports.len(), r.supports.len());
        for (a, b) in r.supports.iter().zip(&moved.supports) {
            assert!((a.base[0] + 37.25 - b.base[0]).abs() < 1e-6, "{a:?} {b:?}");
            assert!((a.base[1] - 11.5 - b.base[1]).abs() < 1e-6, "{a:?} {b:?}");
            assert_eq!(a.parent_base_id, b.parent_base_id);
        }
    }

    #[test]
    fn flat_slab_is_held_at_spacing() {
        // A 20 × 10 mm slab 5 mm up: its underside needs a grid of tips.
        let model = cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(20.0, 10.0, 7.0));
        let opts = by_area(SupportPreset::Medium);
        let r = run(&model, &opts);
        let tips: Vec<Vec3> = r
            .supports
            .iter()
            .map(|s| Vec3::new(s.tip[0], s.tip[1], s.tip[2]))
            .collect();
        assert!(tips.iter().all(|t| (t.z - 5.0).abs() < 1e-6), "{tips:?}");
        assert!(r.supports.iter().all(|s| !s.base_on_model));
        // Every point of the underside is within one spacing of a tip (plus
        // the sampling grid's half diagonal at the very corners).
        for i in 0..=20 {
            for j in 0..=10 {
                let p = Vec3::new(f64::from(i), f64::from(j), 5.0);
                let d = tips
                    .iter()
                    .map(|t| (*t - p).length())
                    .fold(f64::INFINITY, f64::min);
                assert!(d <= opts.spacing_mm + 0.6, "{p:?} is {d} mm from a tip");
            }
        }
        // …and no two tips are closer than the spacing.
        for (a, ta) in tips.iter().enumerate() {
            for tb in &tips[a + 1..] {
                assert!((*ta - *tb).length() >= opts.spacing_mm - 1e-9);
            }
        }
        // Deterministic.
        assert_eq!(run(&model, &opts), r);
    }

    #[test]
    fn islands_only_their_own_shapes_and_smallest() {
        let mut model = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 10.0));
        model.append(&cuboid(
            Vec3::new(2.0, 0.0, 15.0),
            Vec3::new(12.0, 4.0, 17.0),
        ));
        let mut opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let all = run(&model, &opts);
        assert!(
            all.islands >= 1 && all.supports.len() > all.islands,
            "{all:?}"
        );
        opts.support_overhangs = false;
        opts.island_settings = Some(SupportPreset::Heavy.settings());
        let only = run(&model, &opts);
        assert_eq!(only.supports.len(), only.islands, "{only:?}");
        assert!(only.islands >= 1);
        let heavy = SupportPreset::Heavy.settings();
        assert!(
            only.supports
                .iter()
                .all(|s| s.settings.as_ref() == Some(&heavy))
        );
        // The island is 10 × 4 mm: a 50 mm² floor leaves it out.
        opts.min_island_area_mm2 = 50.0;
        assert!(run(&model, &opts).supports.is_empty());
        opts.min_island_area_mm2 = 30.0;
        assert!(!run(&model, &opts).supports.is_empty());
    }

    #[test]
    fn islands_and_shadows() {
        // A tower on the plate with a block floating over its side: the
        // block is an island; its underside over the tower lands on the
        // tower, the rest on the plate. The tower's top needs nothing.
        let mut model = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 10.0));
        model.append(&cuboid(
            Vec3::new(2.0, 0.0, 15.0),
            Vec3::new(12.0, 4.0, 17.0),
        ));
        let mut opts = by_area(SupportPreset::Light);
        opts.max_lean_deg = None;
        let r = run(&model, &opts);
        assert!(r.islands >= 1, "{r:?}");
        assert!(
            r.supports.iter().all(|s| (s.tip[2] - 15.0).abs() < 1e-6),
            "{:?}",
            r.supports
        );
        assert!(
            r.supports.iter().any(|s| s.base_on_model)
                && r.supports.iter().any(|s| !s.base_on_model)
        );
        // Leaning (the default), those over the tower go round it.
        let r = run(&model, &by_area(SupportPreset::Light));
        assert!(r.supports.iter().all(|s| !s.base_on_model), "{r:?}");
        // A cone hanging point down: steep everywhere, held at its point.
        let cone = cone_down(Vec3::new(0.0, 0.0, 8.0), 3.0, 6.0);
        let r = run(&cone, &by_area(SupportPreset::Medium));
        assert_eq!(r.islands, 1, "{r:?}");
        assert!(r.supports[0].tip[2] < 8.2, "{:?}", r.supports[0].tip);
    }

    #[test]
    fn tight_gap_gets_mini_supports() {
        // A block floating 1 mm over a ledge, too close for a 3 mm tip.
        let mut model = cuboid(Vec3::new(-5.0, -5.0, 0.0), Vec3::new(10.0, 10.0, 4.0));
        model.append(&cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(4.0, 4.0, 7.0)));
        let r = run(
            &model,
            &AutoSupportOptions::for_preset(SupportPreset::Medium),
        );
        assert!(r.left_out.is_empty(), "{:?}", r.left_out);
        assert!(r.islands >= 1, "{r:?}");
        for s in &r.supports {
            assert!(
                s.mini && s.base_on_model && (s.base[2] - 4.0).abs() < 1e-6,
                "{s:?}"
            );
            let m = crate::build_support_mesh(s, &crate::BuildOptions::default());
            let a = rs_mesh::analyze(&m);
            assert_eq!(
                (a.open_edges, a.non_manifold_edges, a.inconsistent_edges),
                (0, 0, 0),
                "{a:?}"
            );
        }
    }

    /// An island 0.3 mm over a ledge, too close even for a mini of the
    /// usual length, gets a mini across the gap: without it the island
    /// would start on the vat film.
    /// A cube tipped onto one corner, or a cone on its point, rests on the
    /// plate without standing flat and wants lifting; standing flat on a
    /// face, or already off the plate, it stays where it is.
    /// Legs of automatic supports: support from a column's shaft to the
    /// plate (its tip on the column, its base on the plate).
    fn legs(r: &AutoSupportResult) -> Vec<&ParametricSupport> {
        r.supports
            .iter()
            .filter(|s| s.parent_tip_id.is_some() && s.parent_base_id.is_none() && !s.base_on_model)
            .collect()
    }

    fn supported(model: &Mesh) -> AutoSupportResult {
        let bvh = Bvh::build(model);
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        auto_supports(model, &bvh, None, &opts, &|_| {}, &AtomicBool::new(false)).unwrap()
    }

    /// A long thin bar leaning 35° stands on one line of columns as tall
    /// as itself: the columns get legs out either side, leaning no more
    /// than 30°, their feet half an eighth of the part's height out.
    #[test]
    fn a_tall_part_on_a_narrow_line_of_supports_gets_legs_either_side() {
        let mut bar = cuboid(Vec3::new(0.0, -1.0, 0.0), Vec3::new(60.0, 1.0, 2.0));
        bar.transform(&Mat4::rotation(Vec3::Y, -35f64.to_radians()));
        let b = bar.bounds();
        bar.transform(&Mat4::translation(Vec3::new(-30.0, 0.0, 5.0 - b.min.z)));
        let height = bar.bounds().max.z;
        let r = supported(&bar);
        let legs = legs(&r);
        assert!(legs.len() >= 2, "{:?}", r.notes);
        assert!(r.notes.iter().any(|n| n.contains("legs widen the footing")));
        let ids: Vec<&str> = r.supports.iter().map(|s| s.id.as_str()).collect();
        for leg in &legs {
            assert!(ids.contains(&leg.parent_tip_id.as_deref().unwrap()));
            let out = leg.base[1].abs();
            assert!((out - NARROW_SHARE * height / 2.0).abs() < 0.5, "{out}");
            let lean = (leg.tip[0] - leg.base[0]).hypot(leg.tip[1] - leg.base[1]) / leg.tip[2];
            assert!(lean <= LEG_LEAN_DEG.to_radians().tan() + 0.05, "{lean}");
        }
        assert!(legs.iter().any(|l| l.base[1] > 0.0) && legs.iter().any(|l| l.base[1] < 0.0));
    }

    /// A slender part held up high stands among columns of its own, one
    /// for nearly every tip, braced together all round it; one as long as
    /// it is tall shares its columns.
    #[test]
    fn a_slender_tall_part_gets_a_column_for_each_high_tip() {
        let post = |long: f64| {
            // A post with a plate across its top.
            let mut m = cuboid(Vec3::new(-1.5, -1.5, 5.0), Vec3::new(1.5, 1.5, 81.0));
            m.append(&cuboid(
                Vec3::new(-2.0, -long / 2.0, 80.0),
                Vec3::new(2.0, long / 2.0, 83.0),
            ));
            m
        };
        let counts = |long: f64| {
            let r = supported(&post(long));
            let high = |s: &&ParametricSupport| s.tip[2] > TALL_PART_MM;
            let own = |s: &&ParametricSupport| s.parent_tip_id.is_none();
            let tips = r.supports.iter().filter(high).filter(own).count();
            let columns = r
                .supports
                .iter()
                .filter(high)
                .filter(own)
                .filter(|s| !s.base_on_model)
                .count();
            (tips, columns)
        };
        let (tips, columns) = counts(16.0);
        assert!(columns * 3 >= tips * 2, "{columns} of {tips}");
        let (tips, columns) = counts(80.0);
        assert!(columns * 3 < tips * 2, "{columns} of {tips}");
    }

    /// A block standing on a broad spread of supports, and a short thin
    /// bar, get no legs.
    #[test]
    fn a_broad_or_short_part_gets_no_legs() {
        let block = cuboid(Vec3::new(-15.0, -15.0, 5.0), Vec3::new(15.0, 15.0, 45.0));
        assert!(legs(&supported(&block)).is_empty());
        let mut bar = cuboid(Vec3::new(0.0, -1.0, 0.0), Vec3::new(30.0, 1.0, 2.0));
        bar.transform(&Mat4::rotation(Vec3::Y, -35f64.to_radians()));
        let b = bar.bounds();
        bar.transform(&Mat4::translation(Vec3::new(-15.0, 0.0, 5.0 - b.min.z)));
        assert!(bar.bounds().max.z < TALL_PART_MM);
        assert!(legs(&supported(&bar)).is_empty());
    }

    #[test]
    fn a_part_resting_tilted_on_the_plate_wants_lifting_and_a_flat_one_not() {
        let on_plate = |mut m: Mesh, z: f64| {
            let b = m.bounds();
            m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, z - b.min.z)));
            m
        };
        let cube = || cuboid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0));
        let mut tilted = cube();
        tilted.transform(&Mat4::rotation(Vec3::X, 35f64.to_radians()));
        tilted.transform(&Mat4::rotation(Vec3::Y, 30f64.to_radians()));
        assert!(wants_lift(&on_plate(tilted.clone(), 0.0)));
        assert!(!wants_lift(&on_plate(tilted, 5.0)));
        assert!(!wants_lift(&on_plate(cube(), 0.0)));
        let mut cone = rs_mesh::shapes::frustum(15.0, 0.0, 36.0, 64, 0.0);
        cone.transform(&Mat4::rotation(Vec3::X, std::f64::consts::PI));
        assert!(wants_lift(&on_plate(cone, 0.0)));
        // A wide figure on a small round base stands on it.
        let mut figure = rs_mesh::shapes::frustum(7.0, 7.0, 3.0, 64, 0.0);
        figure.append(&cuboid(
            Vec3::new(-40.0, -40.0, 3.0),
            Vec3::new(40.0, 40.0, 30.0),
        ));
        assert!(!wants_lift(&on_plate(figure, 0.0)));
    }

    /// What the check still finds after placing gets a tip of its own,
    /// and the tips of a piece pulled harder than they hold the strongest
    /// contact point when no overhang place near it is free.
    #[test]
    /// A loose piece of a scan with its faces turned inside out still
    /// gets a tip under it.
    fn repair_holds_a_loose_piece_turned_inside_out() {
        let mut model = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 10.0));
        let mut piece = cuboid(Vec3::new(6.0, 0.0, 6.0), Vec3::new(8.0, 2.0, 6.5));
        for t in &mut piece.triangles {
            t.swap(1, 2);
        }
        model.append(&piece);
        let bvh = Bvh::build(&model);
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let q = Quality {
            unheld: vec![crate::quality::Unheld {
                at: [7.0, 1.0, 6.25],
                area_mm2: 4.0,
                force_n: 0.1,
            }],
            ..Quality::default()
        };
        let mut placed = Vec::new();
        let n = repair(
            &model,
            &bvh,
            &model,
            &bvh,
            &q,
            &[],
            &mut placed,
            &opts,
            &None,
        );
        assert_eq!((n, placed.len()), (1, 1));
        let [x, y, z] = placed[0].tip;
        assert!((x - 7.0).abs() < 1e-6 && (y - 1.0).abs() < 1e-6 && (z - 6.0).abs() < 1e-6);
        assert!(placed[0].tip_normal[2] < 0.0);
    }

    #[test]
    fn repair_holds_what_the_check_found() {
        let mut model = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 10.0));
        model.append(&cuboid(Vec3::new(6.0, 0.0, 6.0), Vec3::new(8.0, 2.0, 8.0)));
        let bvh = Bvh::build(&model);
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let mut placed = Vec::new();
        let island = crate::Island {
            point: [7.0, 1.0, 6.0],
            normal: [0.0, 0.0, -1.0],
            layer_z: 6.0,
            area_mm2: 4.0,
        };
        let q = Quality {
            islands_left_at: vec![island],
            islands_left: 1,
            ..Quality::default()
        };
        let n = repair(
            &model,
            &bvh,
            &model,
            &bvh,
            &q,
            &[],
            &mut placed,
            &opts,
            &None,
        );
        assert_eq!((n, placed.len()), (1, 1));
        assert_eq!(placed[0].tip, [7.0, 1.0, 6.0]);
        let before = tip_settings(placed[0].settings.as_ref().unwrap()).point_diameter;
        let q = Quality {
            overloaded_layers: 1,
            worst_tip_load: crate::TipLoad {
                ratio: 2.0,
                force_n: 1.0,
                tips: 1,
                at: [7.0, 1.0, 7.0],
            },
            worst_held_by: vec![[7.0, 1.0, 6.0]],
            ..Quality::default()
        };
        let n = repair(
            &model,
            &bvh,
            &model,
            &bvh,
            &q,
            &[],
            &mut placed,
            &opts,
            &None,
        );
        let after = tip_settings(placed[0].settings.as_ref().unwrap()).point_diameter;
        assert_eq!((n, placed.len()), (1, 1));
        assert!(after > before, "{before} -> {after}");
        assert!(support_fits(&placed[0], &bvh, None));
    }

    /// Where two shells overlap, the top of the lower one lies inside the
    /// upper one: a place there is buried even when its tipped normal
    /// points out of the model.
    #[test]
    fn a_place_on_a_face_inside_an_upper_shell_is_buried() {
        let mut model = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0));
        model.append(&cuboid(
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(10.0, 10.0, 15.0),
        ));
        let bvh = Bvh::build(&model);
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let ex = Exclusions::new(&model, &bvh, &opts);
        let c = Candidate::on_surface(Vec3::new(9.98, 5.0, 10.0), Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(ex.check(&bvh, &c), Some(Excluded::Buried));
        // An underside in the open is not.
        let c = Candidate::on_surface(Vec3::new(5.0, 5.0, 0.0), -Vec3::Z);
        assert_eq!(ex.check(&bvh, &c), None);
    }

    #[test]
    fn island_just_above_the_model_gets_a_mini_across_the_gap() {
        let mut model = cuboid(Vec3::new(-5.0, -5.0, 0.0), Vec3::new(10.0, 10.0, 4.0));
        model.append(&cuboid(Vec3::new(0.0, 0.0, 4.3), Vec3::new(4.0, 4.0, 6.0)));
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let r = run(&model, &opts);
        assert!(r.left_out.is_empty(), "{:?}", r.left_out);
        assert!(!r.supports.is_empty());
        for s in &r.supports {
            assert!(
                s.mini && s.base_on_model && (s.base[2] - 4.0).abs() < 1e-6,
                "{s:?}"
            );
            let m = crate::build_support_mesh(s, &crate::BuildOptions::default());
            let a = rs_mesh::analyze(&m);
            assert_eq!(
                (a.open_edges, a.non_manifold_edges, a.inconsistent_edges),
                (0, 0, 0),
                "{a:?}"
            );
        }
        let bvh = Bvh::build(&model);
        let check = crate::QualityOptions::for_auto(opts);
        let q = crate::assess(
            &model,
            &bvh,
            &r.supports,
            &crate::BuildOptions::default(),
            &check,
        );
        assert!(
            q.islands_left == 0 && q.uncovered.is_empty() && q.unheld.is_empty(),
            "{q:?}"
        );
    }

    #[test]
    fn parenting_links_resolve() {
        // A high slab and a lower ledge beside it.
        let mut model = cuboid(Vec3::new(0.0, 0.0, 30.0), Vec3::new(6.0, 20.0, 32.0));
        model.append(&cuboid(
            Vec3::new(8.0, 0.0, 12.0),
            Vec3::new(12.0, 20.0, 13.0),
        ));
        let mut opts = by_area(SupportPreset::Light);
        let plain = run(&model, &opts);
        assert!(plain.supports.iter().all(|s| s.id.is_empty()));
        opts.parenting = Some(ParentingOptions::default());
        let r = run(&model, &opts);
        let branched = r
            .supports
            .iter()
            .filter(|s| s.parent_base_id.is_some())
            .count();
        assert!(branched > 0, "{:?}", r.notes);
        let ids: std::collections::HashSet<&str> =
            r.supports.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), r.supports.len());
        for s in &r.supports {
            for p in [&s.parent_tip_id, &s.parent_base_id].into_iter().flatten() {
                assert!(ids.contains(p.as_str()));
            }
        }
        let o = crate::BuildOptions {
            fallback: opts.settings.clone(),
            ..Default::default()
        };
        assert!(crate::SupportBuilder::new(&r.supports, &o).notes.is_empty());
        assert_eq!(run(&model, &opts), r);
    }

    #[test]
    fn cancel_stops() {
        let model = cuboid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(20.0, 10.0, 7.0));
        let bvh = Bvh::build(&model);
        let r = auto_supports(
            &model,
            &bvh,
            None,
            &AutoSupportOptions::default(),
            &|_| {},
            &AtomicBool::new(true),
        );
        assert_eq!(r.unwrap_err(), AutoSupportError::Cancelled);
    }

    /// A closed cone, apex at `apex`, opening upward.
    fn cone_down(apex: Vec3, radius: f64, height: f64) -> Mesh {
        let n = 24u32;
        let mut pos = vec![apex.to_f32(), (apex + Vec3::Z * height).to_f32()];
        for k in 0..n {
            let a = std::f64::consts::TAU * f64::from(k) / f64::from(n);
            pos.push((apex + Vec3::new(radius * a.cos(), radius * a.sin(), height)).to_f32());
        }
        let mut tris = Vec::new();
        for k in 0..n {
            let (a, b) = (2 + k, 2 + (k + 1) % n);
            tris.push([0, b, a]);
            tris.push([1, a, b]);
        }
        let m = Mesh::new(pos, tris);
        assert!(m.signed_volume() > 0.0);
        m
    }
}
