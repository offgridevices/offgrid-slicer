//! Trial supports: the final choice between the best few orientations is
//! made by placing automatic supports on each and weighing what printing it
//! would take, not by the estimates the search uses. Suction cups are
//! found by the slicer's own detector ([`rs_hollow::detect_suction_cups`]),
//! the one its warnings come from.

use std::sync::atomic::AtomicBool;

use rs_hollow::SuctionSettings;
use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_supports::{
    AutoSupportOptions, BuildOptions, QualityOptions, SupportBuilder, auto_supports,
    auto_supports_checked,
};

use crate::features::Metrics;
use crate::model::Preset;

/// Layer step and grid cell of the first, quick round of trials, at
/// least, mm: about 6× less work than a real placement's 0.1 mm and, on
/// the benchmark models, the same ranking. The best [`FINAL_TRIALS`] are then tried again
/// at the placement's own step.
pub const QUICK_STEP_MM: f64 = 0.2;

/// Candidates tried again at the placement's own step (with the
/// orientation as given, and the cheapest without a suction cup, when
/// those are not among them).
pub const FINAL_TRIALS: usize = 3;

/// How much smaller a peel pull or a trial cost must be than the
/// orientation as given's to count as measurably less: a tenth, past the
/// estimates' own grid and layer steps.
pub const MEASURABLY_LESS: f64 = 0.9;

/// Settings of the trial step.
#[derive(Debug, Clone, PartialEq)]
pub struct TrialOptions {
    /// The automatic supports the trials place (the user's own settings,
    /// so the choice matches what they will get).
    pub supports: AutoSupportOptions,
    /// What the cost weighs most.
    pub goal: Preset,
}

impl Default for TrialOptions {
    fn default() -> Self {
        Self {
            supports: AutoSupportOptions::default(),
            goal: Preset::Balanced,
        }
    }
}

/// What printing one orientation takes, from supports actually placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trial {
    pub supports: usize,
    /// Supports standing on the model (marks on its surface).
    pub on_model: usize,
    /// Tips the generator could not support.
    pub unsupported: usize,
    /// Volume of the support structures, mm³.
    pub resin_mm3: f64,
    /// Suction cups and their summed largest sealed cross-sections, mm².
    pub cups: usize,
    pub cup_area_mm2: f64,
    /// Weighted cost in "supports' worth" (see [`trial_cost`]); lower is
    /// better.
    pub cost: f64,
    /// How well the supports hold the print, for the final trials.
    pub safety: Option<Safety>,
}

/// How well an orientation's trial supports hold the print, from
/// [`rs_supports::assess`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Safety {
    /// What would likely spoil it: places needing support with no tip in
    /// reach, islands longer than their tips hold, a tip pulled harder
    /// than it holds (one, however many layers) and suction cups.
    pub problems: usize,
    /// The vat film's largest pull on a layer's parts held by tips (a part
    /// on the plate is held by the plate), N.
    pub peak_peel_n: f64,
    /// That pull over what the tips under a part hold, at its worst.
    pub worst_tip_load: f64,
}

/// Place supports on `mesh` turned by `rotation` and lifted `lift_mm` off
/// the plate, scanning overhangs at least `step_mm` apart; with `check`,
/// measure how well they hold it too. `None` when cancelled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_trial(
    mesh: &Mesh,
    rotation: &Mat4,
    lift_mm: f64,
    metrics: &Metrics,
    opts: &TrialOptions,
    step_mm: f64,
    check: bool,
    cancel: &AtomicBool,
) -> Option<Trial> {
    let mut placed = mesh.transformed(rotation);
    let low = placed.bounds().min.z;
    placed.transform(&Mat4::translation(Vec3::new(0.0, 0.0, lift_mm - low)));
    let bvh = Bvh::build(&placed);
    let mut supports = opts.supports.clone();
    supports.island_step_mm = supports.island_step_mm.max(step_mm);
    let build = BuildOptions {
        fallback: opts.supports.settings.clone(),
        ..BuildOptions::default()
    };
    // Fails only for an empty model or when cancelled.
    let (r, quality) = if check {
        // Islands left in mid-air are left out: rare after automatic
        // supports, and the slowest part of the check.
        // Each orientation is scored by its supports as placed, before
        // any repair after the check.
        let mut q = QualityOptions::for_auto(supports);
        q.islands = false;
        q.repair = false;
        let (r, quality) =
            auto_supports_checked(&placed, &bvh, None, None, &q, &build, &|_| {}, cancel).ok()?;
        (r, Some(quality))
    } else {
        let r = auto_supports(&placed, &bvh, None, &supports, &|_| {}, cancel).ok()?;
        (r, None)
    };
    let unsupported = r.left_out_tips;
    let resin_mm3 = SupportBuilder::new(&r.supports, &build)
        .combined_mesh()
        .signed_volume()
        .abs();
    // A model too large for the detector's grid keeps the search's
    // estimate of the cup area.
    let (cups, cup_area_mm2) = suction_cups(&placed).unwrap_or((0, metrics.suction_cup_area_mm2));
    let mut t = Trial {
        // Tips, not braces: a brace is a thin rod between two supports,
        // its cost in the resin it takes.
        supports: r
            .supports
            .iter()
            .filter(|s| s.parent_tip_id.is_none())
            .count(),
        on_model: r.supports.iter().filter(|s| s.stands_on_model()).count(),
        unsupported,
        resin_mm3,
        cups,
        cup_area_mm2,
        cost: 0.0,
        safety: quality.map(|q| Safety {
            problems: q.uncovered.len()
                + q.short_of_tips.len()
                + usize::from(q.overloaded_layers > 0)
                + q.unheld.len()
                + cups,
            peak_peel_n: q.peak_held_peel_n,
            worst_tip_load: q.worst_tip_load.ratio,
        }),
    };
    t.cost = trial_cost(opts.goal, metrics, &t);
    Some(t)
}

/// Suction cups of `placed` (on the plate, Z up) by the slicer's own
/// detector, and their summed largest sealed cross-sections, mm². `None`
/// when the model is too large for the detector's grid.
pub(crate) fn suction_cups(placed: &Mesh) -> Option<(usize, f64)> {
    rs_hollow::detect_suction_cups(&[placed], &[], &SuctionSettings::default())
        .ok()
        .map(|c| (c.len(), c.iter().fold(0.0, |a, c| a + c.max_area_mm2)))
}

/// The cost of printing an orientation, in supports' worth: each support
/// counts 1 (× the goal's weight), a support standing on the model more (it
/// marks the surface), a tip left unsupported 25 (a likely failed print),
/// a suction cup [`CUP_COST`] (it pulls on the part every layer, or needs a
/// drain hole), then resin, peel force (largest cross-section), height
/// (print time) and the cups' sealed area converted at the goal's rates.
pub fn trial_cost(goal: Preset, m: &Metrics, t: &Trial) -> f64 {
    // supports, on model, per mm³ resin, per mm² peel, per mm height,
    // per mm² suction
    let w = match goal {
        Preset::Balanced => [1.0, 2.0, 1.0 / 50.0, 1.0 / 50.0, 0.5, 0.1],
        Preset::MinimiseSupports => [1.5, 1.0, 1.0 / 25.0, 1.0 / 100.0, 0.2, 0.1],
        Preset::Fastest => [0.5, 1.0, 1.0 / 100.0, 1.0 / 25.0, 2.0, 0.1],
        Preset::BestSurface => [1.0, 6.0, 1.0 / 50.0, 1.0 / 50.0, 0.3, 0.1],
    };
    w[0] * t.supports as f64
        + w[1] * t.on_model as f64
        + 25.0 * t.unsupported as f64
        + CUP_COST * t.cups as f64
        + w[2] * t.resin_mm3
        + w[3] * m.peak_cross_section_mm2
        + w[4] * m.height_mm
        + w[5] * t.cup_area_mm2
}

/// What one suction cup costs, in supports' worth.
pub const CUP_COST: f64 = 15.0;
