//! More tips under a part the support check finds pulled off the vat film
//! harder than its tips hold.
//!
//! Tips are placed by the model's shape: islands and overhangs flatter
//! than the overhang angle. A part whose sides are all steeper than that,
//! starting from a single point in mid-air (a gear or ring of a mechanism
//! printed in place, turned on its side), gets one tip at that point,
//! however large it grows above it. The check measures the film's pull on
//! it ([`crate::quality`]); where that is more than its tips hold, tips go
//! on the part's undersides, steep ones too, until they hold the pull
//! with [`crate::LoadBudget::strength_margin`] to spare, then the check
//! runs again.
//!
//! A new tip stands on the plate, or on the same piece of the model as the
//! part it holds: never on another piece, which in a mechanism printed in
//! place is another moving part, and a support between the two would join
//! them. A part with no room for such tips keeps the check's warning.

use std::sync::atomic::{AtomicBool, Ordering};

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::auto::{AutoSupportError, Exclusions};
use crate::budget::LoadBudget;
use crate::layers::{Candidate, IslandStart, LayerStack, NumSet, SpatialHash, surface_at};
use crate::place::{place_tip, tip_settings};
use crate::quality::{Overload, QualityOptions, bending_share, measure_overloads};
use crate::{BuildOptions, SupportPreset};

/// Rounds of adding tips and checking again, at most: each round holds a
/// part where it is pulled hardest, and one part joined from many (links
/// of a chain, say) may need tips at several places.
const ROUNDS: usize = 12;

/// Most places tried for one part in one round.
const TRIES: usize = 96;

/// Undersides facing down at least this much (−normal.z) take a tip:
/// all but the walls standing straight up.
const MIN_DOWN: f64 = 0.05;

/// New tips stand this share of the closest tip spacing apart: a part
/// that needs them often has little underside in reach of the plate.
const SPACING_SHARE: f64 = 0.7;

/// How far from a tip's contact the model is searched for the piece it
/// touches, and from a base for the piece it stands on, mm.
const TOUCH_MM: f64 = 0.3;

/// Add tips to `placed` (supports for `model`, fitted among `room`) under
/// every part the check (`check`, with the places needing support found
/// by placement, `islands` and `overhangs`) finds loaded past what its
/// tips hold, in rounds until none is or nothing more fits. Each tip has
/// the preset's shape with the strongest preset's contact point where
/// that fits (as wide as the cone allows), else the preset's own.
/// Returns how many were added.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hold_overloaded(
    model: &Mesh,
    bvh: &Bvh,
    room: &Mesh,
    room_bvh: &Bvh,
    check: &QualityOptions,
    build: &BuildOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
    placed: &mut Vec<ParametricSupport>,
    object_id: &Option<String>,
    cancel: &AtomicBool,
) -> Result<usize, AutoSupportError> {
    let opts = &check.auto;
    let Some(stack) = LayerStack::new(model, check.peel_layer_mm, check.peel_cell_mm, &|| false)
    else {
        return Ok(0);
    };
    // Islands left in mid-air are measured once, by the caller, at the end.
    let mut fast = check.clone();
    fast.islands = false;
    let margin = opts
        .budget
        .map_or(LoadBudget::default().strength_margin, |b| b.strength_margin)
        .max(1.0);
    // Each triangle's piece of the model (triangles sharing corners).
    let all: Vec<u32> = (0..model.triangles.len() as u32).collect();
    let (piece, _) = crate::layers::patches(model, &all);
    let piece_at = |p: Vec3| {
        bvh.closest_point(p, TOUCH_MM)
            .map(|c| piece[c.triangle as usize])
    };
    let exclusions = Exclusions::new(model, bvh, opts);
    let spacing = (SPACING_SHARE * opts.min_tip_spacing_mm).max(0.5);
    let strong = {
        let mut tip = tip_settings(&opts.settings);
        let widest = tip_settings(&SupportPreset::Heavy.settings()).point_diameter;
        tip.point_diameter = widest.min(tip.diameter).max(tip.point_diameter);
        SupportSettings {
            tip: Some(tip),
            ..opts.settings.clone()
        }
    };
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let mut added = 0;
    for _ in 0..ROUNDS {
        if cancel.load(Ordering::Relaxed) {
            return Err(AutoSupportError::Cancelled);
        }
        let (_, overloads) =
            measure_overloads(model, bvh, placed, build, &fast, islands, overhangs, &stack);
        if overloads.is_empty() {
            break;
        }
        let mut tips = SpatialHash::new(spacing);
        for s in placed.iter().filter(|s| s.parent_tip_id.is_none()) {
            tips.insert(v(s.tip));
        }
        for &p in &opts.held_tips {
            tips.insert(v(p));
        }
        let mut new = Vec::new();
        for o in &overloads {
            // What the part's tips should hold, less what they do, N.
            let mut short = o.force_n * margin - o.holds_n;
            let mut tries = 0;
            for c in undersides(model, bvh, &stack, o, spacing) {
                if short <= 0.0 || tries >= TRIES {
                    break;
                }
                if tips.any_within(c.point, spacing) {
                    continue;
                }
                // Over a gap too narrow for a tip to another piece of the
                // model (the clearance of a mechanism printed in place):
                // no tip fits, and none may cross it.
                let own = piece_at(c.point);
                if let Some(hit) =
                    bvh.ray_cast(c.point + c.normal * 0.05, -Vec3::Z, opts.min_gap_mm)
                    && Some(piece[hit.triangle as usize]) != own
                {
                    continue;
                }
                if exclusions.check(room_bvh, &c).is_some() {
                    continue;
                }
                tries += 1;
                let fit = |settings: &SupportSettings| {
                    place_tip(
                        c,
                        object_id.clone(),
                        settings,
                        room,
                        room_bvh,
                        opts.max_lean_deg,
                        opts.plate_mm,
                    )
                };
                let Some(s) = fit(&strong).or_else(|| fit(&opts.settings)) else {
                    continue;
                };
                // On the model only on the piece it holds.
                if (s.base_on_model || s.mini) && (own.is_none() || piece_at(v(s.base)) != own) {
                    continue;
                }
                let settings = s.settings.as_ref().unwrap_or(&build.fallback);
                let d = tip_settings(settings).point_diameter.max(0.0);
                let contact = std::f64::consts::PI * d * d / 4.0;
                short -= check.tip_mpa * contact / bending_share(&s, settings);
                tips.insert(c.point);
                new.push(s);
            }
        }
        if new.is_empty() {
            break;
        }
        added += new.len();
        placed.extend(new);
    }
    Ok(added)
}

/// Places on the undersides of the part `o` describes, below its worst
/// layer, about `spacing` / 2 apart: where a cell of the part has nothing
/// under it. The part is followed down from that layer as the check joins
/// layers (one cell of tolerance). Flattest first (a steep tip bends under
/// the pull and holds less), then lowest.
fn undersides(
    model: &Mesh,
    bvh: &Bvh,
    stack: &LayerStack,
    o: &Overload,
    spacing: f64,
) -> Vec<Candidate> {
    let g = &stack.grid;
    let (w, h) = (g.w, g.h);
    let stride = ((spacing / 2.0 / g.cell).round() as usize).max(1);
    let layers = ((spacing / 2.0 / stack.z_step).round() as usize).max(1);
    let mut seen: NumSet<(usize, usize, usize)> = NumSet::default();
    let mut out = Vec::new();
    let mut region = o.cells.clone();
    for j in (0..=o.layer.min(stack.zs.len() - 1)).rev() {
        let below = (j > 0).then(|| &stack.filled[j - 1]);
        for &c in &region {
            if below.is_some_and(|b| b[c]) {
                continue;
            }
            let (x, y) = (c % w, c / w);
            if !seen.insert((x / stride, y / stride, j / layers)) {
                continue;
            }
            let depth = 2.0 * stack.z_step;
            if let Some(t) = surface_at(model, bvh, g, (x, y), stack.zs[j], depth)
                && t.down >= MIN_DOWN
                && (t.point.z - stack.zs[j]).abs() <= depth
            {
                out.push(t);
            }
        }
        let Some(below) = below else { break };
        let mut seeds = Vec::new();
        for &c in &region {
            let (ci, cj) = (c % w, c / w);
            for y in cj.saturating_sub(1)..=(cj + 1).min(h - 1) {
                for x in ci.saturating_sub(1)..=(ci + 1).min(w - 1) {
                    if below[y * w + x] {
                        seeds.push(y * w + x);
                    }
                }
            }
        }
        region = stack.grow(j - 1, &seeds);
        if region.is_empty() {
            break;
        }
    }
    let flat = |c: &Candidate| (c.down * 10.0).round() as i64;
    out.sort_by(|a, b| {
        flat(b)
            .cmp(&flat(a))
            .then(a.point.z.total_cmp(&b.point.z))
            .then(a.point.x.total_cmp(&b.point.x))
            .then(a.point.y.total_cmp(&b.point.y))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto::{AutoSupportOptions, find_candidates};
    use crate::support_at;
    use rs_mesh::cuboid;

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
        Mesh::new(pos, tris)
    }

    /// `placed` for `model` (one tip under its part at `tip`), then tips
    /// added where the check finds a part overloaded: the check before
    /// and after, and how many were added.
    fn hold(
        model: &Mesh,
        tip: [f64; 3],
    ) -> (
        crate::Quality,
        crate::Quality,
        usize,
        Vec<ParametricSupport>,
    ) {
        let bvh = Bvh::build(model);
        let mut auto = AutoSupportOptions::for_preset(SupportPreset::Medium);
        auto.plate_mm = Some([200.0, 120.0]);
        let mut check = QualityOptions::for_auto(auto);
        check.islands = false;
        let build = BuildOptions {
            fallback: check.auto.settings.clone(),
            ..BuildOptions::default()
        };
        let (islands, overhangs, _) = find_candidates(model, &bvh, &check.auto, &|| false);
        let mut placed = vec![support_at(
            tip,
            [0.0, 0.0, -1.0],
            None,
            check.auto.settings.clone(),
            model,
            &bvh,
        )];
        let measure = |p: &[ParametricSupport]| crate::assess(model, &bvh, p, &build, &check);
        let before = measure(&placed);
        let added = hold_overloaded(
            model,
            &bvh,
            model,
            &bvh,
            &check,
            &build,
            &islands,
            &overhangs,
            &mut placed,
            &None,
            &AtomicBool::new(false),
        )
        .unwrap();
        let after = measure(&placed);
        (before, after, added, placed)
    }

    /// A cone hanging point down, its sides too steep to count as an
    /// overhang: one tip at its point, however wide it grows. The film
    /// pulls on its top harder than that tip holds, so it gets tips on
    /// its sides, standing on the plate, until they hold with the margin.
    #[test]
    fn a_part_pulled_harder_than_its_tips_hold_gets_more() {
        let model = cone_down(Vec3::new(0.0, 0.0, 5.0), 8.0, 12.0);
        let (before, after, added, placed) = hold(&model, [0.0, 0.0, 5.0]);
        assert!(before.overloaded_layers > 0, "{before:?}");
        assert!(added > 0);
        assert_eq!(placed.len(), 1 + added);
        assert!(placed[1..].iter().all(|s| !s.stands_on_model()));
        assert_eq!(after.overloaded_layers, 0, "{after:?}");
        assert!(after.worst_tip_load.ratio <= 0.5, "{after:?}");
    }

    /// A part hanging 0.3 mm over another (the clearance of a mechanism
    /// printed in place), the lower one wider: no tip from the plate
    /// reaches it, and none may cross the gap, so it keeps its warning.
    #[test]
    fn no_tip_crosses_the_gap_to_another_part() {
        let mut model = cuboid(Vec3::new(-10.0, -10.0, 1.0), Vec3::new(10.0, 10.0, 5.0));
        model.append(&cuboid(
            Vec3::new(-6.0, -6.0, 5.3),
            Vec3::new(6.0, 6.0, 10.0),
        ));
        let (before, after, added, placed) = hold(&model, [0.0, 0.0, 5.3]);
        assert!(before.overloaded_layers > 0, "{before:?}");
        assert_eq!((added, placed.len()), (0, 1));
        assert_eq!(after.overloaded_layers, before.overloaded_layers);
    }
}
