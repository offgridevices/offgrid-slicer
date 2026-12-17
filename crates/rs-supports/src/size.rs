//! Tip contacts sized by what each tip holds.
//!
//! Automatic tips are placed with the support settings' contact point,
//! which is meant for tips standing the preset's spacing apart. Many hold
//! less: one of many close tips under an underside, or a tip under a small
//! part. Each such tip gets a smaller contact, which leaves a smaller mark
//! on the model, by two measures, whichever asks for more:
//!
//! * the underside it holds: a tip whose nearest neighbour stands closer
//!   than the spacing holds that much less, and its contact is as much
//!   narrower (area for area);
//! * the film's pull on its part: the contact still holds it with the
//!   load budget's [`crate::LoadBudget::strength_margin`] to spare, as the
//!   support check measures it ([`crate::quality`]).
//!
//! A contact is never smaller than the Light preset's and never larger
//! than the tip's own (the preset's, or the user's own value). The support
//! check then runs again: where the part loaded most no longer holds the
//! pull with the margin to spare, its tips get their full contact back;
//! where the check finds anything new, the margin grows, and failing that
//! every tip keeps its full contact.

use rs_mesh::{Bvh, Mesh};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::BuildOptions;
use crate::SupportPreset;
use crate::layers::{Candidate, IslandStart};
use crate::place::tip_settings;
use crate::quality::{Quality, QualityOptions, tip_needs};

/// Margins tried, as multiples of the budget's strength margin, before
/// every tip keeps its full contact.
const MARGIN_STEPS: [f64; 3] = [1.0, 1.5, 2.25];

/// The smallest contact point a tip is sized down to, mm: the Light
/// preset's.
pub(crate) fn smallest_contact_mm() -> f64 {
    tip_settings(&SupportPreset::Light.settings()).point_diameter
}

/// The contact for a tip whose part is pulled at `ratio` of what its tips
/// hold with contacts of `full` mm, so that it holds the pull `margin`
/// times over: the contact area scales with the load, kept between
/// `smallest` and `full`.
pub(crate) fn contact_for(ratio: f64, margin: f64, full: f64, smallest: f64) -> f64 {
    if full <= smallest {
        return full;
    }
    let share = (ratio.max(0.0) * margin).min(1.0);
    (full * share.sqrt()).clamp(smallest, full)
}

/// The contact for a tip whose nearest neighbour stands `nearest` mm
/// away, where the settings' contact `full` is meant for tips `spacing`
/// apart: it holds that much less of the underside, and its contact is as
/// much narrower (area for area), kept between `smallest` and `full`.
pub(crate) fn contact_for_area(nearest: f64, spacing: f64, full: f64, smallest: f64) -> f64 {
    if full <= smallest || spacing <= 0.0 {
        return full;
    }
    (full * (nearest / spacing).min(1.0)).clamp(smallest, full)
}

/// Whether `after` finds anything `before` did not: more islands left,
/// places out of reach, islands short of tips, pieces unheld or
/// overloaded layers.
fn faults(after: &Quality, before: &Quality) -> bool {
    after.islands_left > before.islands_left
        || after.uncovered.len() > before.uncovered.len()
        || after.short_of_tips.len() > before.short_of_tips.len()
        || after.unheld.len() > before.unheld.len()
        || after.overloaded_layers > before.overloaded_layers
}

/// Whether the tips loaded most in `after` still hold their part `margin`
/// times over, or at least as well as they did in `before`.
fn holds(after: &Quality, before: &Quality, margin: f64) -> bool {
    after.worst_tip_load.ratio <= before.worst_tip_load.ratio.max(1.0 / margin) + 1e-9
}

/// Rounds of giving the tips under the part loaded most their full
/// contact back, at each margin.
const RESTORE_ROUNDS: usize = 8;

/// Size the contacts of the automatic tips among `supports` (as placed
/// for `model`, checked as `before`) by what each holds, checking the
/// result: where the part loaded most no longer holds the pull with the
/// margin to spare, its tips get their full contact back, and where the
/// check finds a new fault, the sizing starts again with a larger margin.
/// Returns how many tips kept a smaller contact and the check of the
/// layout kept.
#[allow(clippy::too_many_arguments)]
pub(crate) fn size_tips(
    model: &Mesh,
    bvh: &Bvh,
    supports: &mut [ParametricSupport],
    check: &QualityOptions,
    build: &BuildOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
    before: &Quality,
) -> (usize, Option<Quality>) {
    let smallest = smallest_contact_mm();
    let needs = tip_needs(model, bvh, supports, &[], build, check, islands, overhangs);
    let margin = check
        .auto
        .budget
        .map_or(crate::LoadBudget::default().strength_margin, |b| {
            b.strength_margin
        })
        .max(1.0);
    // Each tip's nearest neighbour among the tips holding the model.
    let spacing = check.auto.spacing_mm.max(0.1);
    let nearest = nearest_tips(supports, spacing);
    for step in MARGIN_STEPS {
        let mut sized: Vec<(usize, SupportSettings)> = Vec::new();
        for (i, s) in supports.iter().enumerate() {
            if s.parent_tip_id.is_some() || s.mini || !s.auto {
                continue;
            }
            let Some(w) = needs.worst.get(i).copied().flatten() else {
                continue;
            };
            if w.holds_n <= 0.0 {
                continue;
            }
            let Some(settings) = s.settings.as_ref() else {
                continue;
            };
            let mut tip = tip_settings(settings);
            let full = tip.point_diameter;
            let pull = contact_for(w.force_n / w.holds_n, margin * step, full, smallest);
            let d = pull.max(contact_for_area(nearest[i], spacing, full, smallest));
            if d < full - 1e-6 {
                tip.point_diameter = d;
                sized.push((
                    i,
                    SupportSettings {
                        tip: Some(tip),
                        ..settings.clone()
                    },
                ));
            }
        }
        if sized.is_empty() {
            return (0, None);
        }
        let mut was: Vec<(usize, Option<SupportSettings>)> = sized
            .into_iter()
            .map(|(i, s)| (i, supports[i].settings.replace(s)))
            .collect();
        for _ in 0..RESTORE_ROUNDS {
            let after =
                crate::quality::measure(model, bvh, supports, build, check, islands, overhangs);
            if faults(&after, before) {
                break;
            }
            if holds(&after, before, margin) {
                return (was.len(), Some(after));
            }
            // The tips under the part loaded most: full contacts again.
            let worst = &after.worst_tip_load;
            let (back, keep): (Vec<_>, Vec<_>) = was
                .into_iter()
                .partition(|(i, _)| after.worst_held_by.contains(&supports[*i].tip));
            was = keep;
            if back.is_empty() || worst.tips == 0 {
                break;
            }
            for (i, s) in back {
                supports[i].settings = s;
            }
        }
        for (i, s) in was {
            supports[i].settings = s;
        }
    }
    (0, None)
}

/// Per support, the distance from its tip to the nearest other tip
/// holding the model, at most `reach` mm (`reach` when none is closer;
/// braces count as far).
fn nearest_tips(supports: &[ParametricSupport], reach: f64) -> Vec<f64> {
    use std::collections::HashMap;
    let key = |p: [f64; 3]| {
        (
            (p[0] / reach).floor() as i64,
            (p[1] / reach).floor() as i64,
            (p[2] / reach).floor() as i64,
        )
    };
    let mut cells: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (i, s) in supports.iter().enumerate() {
        if s.parent_tip_id.is_none() {
            cells.entry(key(s.tip)).or_default().push(i);
        }
    }
    supports
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if s.parent_tip_id.is_some() {
                return reach;
            }
            let (x, y, z) = key(s.tip);
            let mut best = reach;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &j in cells.get(&(x + dx, y + dy, z + dz)).into_iter().flatten() {
                            if j != i {
                                let t = supports[j].tip;
                                let d = ((t[0] - s.tip[0]).powi(2)
                                    + (t[1] - s.tip[1]).powi(2)
                                    + (t[2] - s.tip[2]).powi(2))
                                .sqrt();
                                best = best.min(d);
                            }
                        }
                    }
                }
            }
            best
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_stay_between_light_and_the_tips_own() {
        let light = smallest_contact_mm();
        assert!((light - 0.3).abs() < 1e-9);
        // Barely loaded: the Light contact.
        assert!((contact_for(0.01, 2.0, 0.6, light) - light).abs() < 1e-9);
        // Loaded to half of what full contacts hold, with a margin of 2:
        // the full contact.
        assert!((contact_for(0.5, 2.0, 0.6, light) - 0.6).abs() < 1e-9);
        // In between: the area scales with the load.
        let d = contact_for(0.2, 2.0, 0.6, light);
        assert!((d * d - 0.36 * 0.4).abs() < 1e-9);
        // Never larger than the tip's own, never smaller than Light's.
        assert!((contact_for(3.0, 2.0, 0.6, light) - 0.6).abs() < 1e-9);
        // A contact already at or below Light's stays as it is.
        assert!((contact_for(0.0, 2.0, 0.18, light) - 0.18).abs() < 1e-9);
    }
}
