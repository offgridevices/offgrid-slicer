//! Fewer tips where the model needs them least.
//!
//! Automatic placement puts a tip wherever a place needing support has
//! none in reach and wherever a part's tips would not hold the film's
//! pull with room to spare. Many of those tips share their work with
//! neighbours; a resin that holds well on its supports, or a print that
//! can take a lighter hold, needs fewer.
//!
//! Each tip gets a need from 0 to 1 ([`crate::quality::tip_needs`]): how
//! close to what the support check allows the model would come without
//! it. With [`AutoSupportOptions::keep_needed_above`] at `x`, tips
//! needed less than `x` are dropped, lowest need first, as long as the
//! tips left keep to `x` of what the check allows, and never to less
//! than the full layout keeps to:
//!
//! * an island's lowest point is never dropped, nor one of the last two
//!   tips under an island too long for one;
//! * every place needing support keeps a tip within `x` of the reach the
//!   check allows there, or as close as the full layout had one (the
//!   reach rule);
//! * no part's tips carry more than `x` of the load tips are planned to
//!   carry (1 over [`crate::LoadBudget::strength_margin`]), or more than
//!   the worst the full layout has; and no place out of reach, island
//!   short of tips, part held by nothing or layer pulled past what its
//!   tips hold that the full layout does not have. Where dropping every
//!   low-need tip would fail that, the tips with the most need are kept
//!   back until it passes.
//!
//! A tip something else stands on (a branch's base) is never dropped.

use rs_mesh::{Bvh, Mesh};
use rs_scene::ParametricSupport;

use crate::auto::AutoSupportOptions;
use crate::build::BuildOptions;
use crate::layers::{Candidate, IslandStart};
use crate::quality::{Quality, QualityOptions, measure, tip_needs};

/// What thinning did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Thinning {
    /// The need tips were to have to stay, 0–1.
    pub above: f64,
    /// Tips needed less than that.
    pub below: usize,
    /// Of those, dropped.
    pub dropped: usize,
    /// Kept as the only tip in reach of some place needing support.
    pub kept_for_reach: usize,
    /// Kept so the tips left hold every part as the full layout does.
    pub kept_for_strength: usize,
    /// Kept as something else stands on them (a branch's base).
    pub kept_carrying: usize,
    /// Why those were kept: what the check found with them dropped too.
    pub why_kept: Vec<Shortfall>,
}

/// One way a layout holds a model less well than another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortfall {
    /// A place needing support would have no tip in reach.
    OutOfReach,
    /// An island would be longer than the tips under it hold.
    IslandShort,
    /// A part would be held by no tip at all.
    NothingHolds,
    /// A part would pull harder than its tips hold.
    Overloaded,
    /// The tips would carry more than the threshold's share of the load
    /// they are planned to carry (and more than with every tip).
    Margin,
    /// The full check, after placement, found a fault with them dropped.
    CheckFailed,
}

/// How `q` holds a model less well than the full layout `base` does
/// (empty: as well), with no part's tips to carry more than `limit` of
/// what they hold, or than they do in `base`.
pub(crate) fn shortfalls(base: &Quality, q: &Quality, limit: f64) -> Vec<Shortfall> {
    let mut out = Vec::new();
    if q.uncovered.len() > base.uncovered.len() {
        out.push(Shortfall::OutOfReach);
    }
    if q.short_of_tips.len() > base.short_of_tips.len() {
        out.push(Shortfall::IslandShort);
    }
    if q.unheld.len() > base.unheld.len() {
        out.push(Shortfall::NothingHolds);
    }
    if q.overloaded_layers > base.overloaded_layers {
        out.push(Shortfall::Overloaded);
    }
    let limit = base.worst_tip_load.ratio.max(limit);
    if q.worst_tip_load.ratio > limit + 1e-9 {
        out.push(Shortfall::Margin);
    }
    out
}

/// Give each of `supports` (placed for `model` with `opts`, before any
/// are joined into trees; `island` says which hold an island's lowest
/// point) its need, and with [`AutoSupportOptions::keep_needed_above`]
/// above 0 drop the tips needed less, as the module notes say.
/// `islands` and `overhangs` are the places needing support placement
/// found. `None` when `keep_needed_above` is `None`: needs are left
/// unset and nothing is dropped.
pub(crate) fn thin(
    model: &Mesh,
    bvh: &Bvh,
    supports: &mut Vec<ParametricSupport>,
    island: &[bool],
    opts: &AutoSupportOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
) -> Option<Thinning> {
    let above = opts.keep_needed_above?.clamp(0.0, 1.0);
    let mut check = QualityOptions::for_auto(opts.clone());
    check.islands = false;
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let needs = tip_needs(
        model, bvh, supports, island, &build, &check, islands, overhangs,
    );
    for (s, n) in supports.iter_mut().zip(&needs.need) {
        s.need = *n;
    }
    let mut thinning = Thinning {
        above,
        ..Default::default()
    };
    if above <= 0.0 {
        return Some(thinning);
    }
    let margin = opts
        .budget
        .map_or(crate::LoadBudget::default().strength_margin, |b| {
            b.strength_margin
        })
        .max(1.0);
    // No part's tips to carry more than this share of what they hold.
    let limit = above / margin;
    // Something stands on it: a branch's base.
    let carries = |i: usize| {
        let id = &supports[i].id;
        !id.is_empty()
            && supports.iter().any(|s| {
                s.parent_tip_id.is_none() && s.parent_base_id.as_deref() == Some(id.as_str())
            })
    };
    let mut low: Vec<usize> = (0..supports.len())
        .filter(|&i| {
            supports[i].need.is_some_and(|n| n < above) && !island.get(i).copied().unwrap_or(false)
        })
        .collect();
    thinning.below = low.len();
    low.retain(|&i| !carries(i));
    thinning.kept_carrying = thinning.below - low.len();
    low.sort_by(|&a, &b| {
        let n = |i: usize| supports[i].need.unwrap_or(1.0);
        n(a).total_cmp(&n(b)).then(a.cmp(&b))
    });
    // The reach rule: places in reach of each tip, and the last two tips
    // under long islands.
    let mut reaches: Vec<Vec<usize>> = vec![Vec::new(); supports.len()];
    for (p, (tips, _)) in needs.places.iter().enumerate() {
        for &(t, _) in tips {
            if t != usize::MAX {
                reaches[t].push(p);
            }
        }
    }
    let mut in_pairs: Vec<Vec<usize>> = vec![Vec::new(); supports.len()];
    for (k, tips) in needs.pairs.iter().enumerate() {
        for &t in tips {
            in_pairs[t].push(k);
        }
    }
    let mut pair_count: Vec<usize> = needs.pairs.iter().map(Vec::len).collect();
    let mut gone = vec![false; supports.len()];
    let alive = |t: usize, gone: &[bool]| t == usize::MAX || !gone[t];
    // Each part, at the layer where it is loaded most, keeps to the limit
    // (or to the full layout's worst): what the dropped tips under it held,
    // N, by part.
    let worst_load = needs.quality.worst_tip_load.ratio.max(limit);
    let mut lost: std::collections::HashMap<(usize, u32), f64> = std::collections::HashMap::new();
    let mut order = Vec::new();
    for i in low {
        // Each place this is the nearest tip to keeps one as close as the
        // threshold lets it, or as the full layout had.
        let reach_ok = reaches[i].iter().all(|&p| {
            let (tips, reach) = &needs.places[p];
            let mut near = tips.iter().filter(|t| alive(t.0, &gone));
            match near.next() {
                Some(&(t, _)) if t == i => {
                    let full = tips.get(1).map_or(f64::INFINITY, |n| n.1);
                    near.next()
                        .is_some_and(|n| n.1 <= (above * reach).max(full) + 1e-9)
                }
                _ => true,
            }
        });
        let pairs_ok = in_pairs[i].iter().all(|&k| pair_count[k] > 2);
        let strength_ok = needs.worst[i].is_none_or(|w| {
            let rest = w.holds_n - lost.get(&w.piece).copied().unwrap_or(0.0) - w.own_n;
            rest > 1e-12 && w.force_n / rest <= worst_load + 1e-9
        });
        if !strength_ok {
            thinning.kept_for_strength += 1;
        } else if reach_ok && pairs_ok {
            if let Some(w) = needs.worst[i] {
                *lost.entry(w.piece).or_default() += w.own_n;
            }
            gone[i] = true;
            for &k in &in_pairs[i] {
                pair_count[k] -= 1;
            }
            order.push(i);
        } else {
            thinning.kept_for_reach += 1;
        }
    }
    // As far as the check allows. Where it finds the tips left fall
    // short, the dropped tips nearest the trouble come back, a round at a
    // time; failing that, as many of the first dropped as pass.
    let tip = |i: usize| {
        let t = supports[i].tip;
        rs_mesh::Vec3::new(t[0], t[1], t[2])
    };
    let left = |gone: &[bool]| -> Vec<ParametricSupport> {
        supports
            .iter()
            .zip(gone)
            .filter(|(_, g)| !**g)
            .map(|(s, _)| s.clone())
            .collect()
    };
    let check_now = |gone: &[bool]| {
        let q = measure(model, bvh, &left(gone), &build, &check, islands, overhangs);
        let short = shortfalls(&needs.quality, &q, limit);
        (q, short)
    };
    let mut why = Vec::new();
    let mut passed = order.is_empty();
    for _ in 0..RESTORE_ROUNDS {
        if passed {
            break;
        }
        let (q, short) = check_now(&gone);
        if short.is_empty() {
            passed = true;
            break;
        }
        for s in &short {
            if !why.contains(s) {
                why.push(*s);
            }
        }
        let back = to_restore(&q, &needs.quality, worst_load, &gone, &tip, &needs.worst);
        if back.is_empty() {
            break;
        }
        for i in back {
            gone[i] = false;
        }
    }
    if !passed {
        // Dropping fewer tips only lowers each part's load: the most of
        // those still dropped that pass, in the order they were dropped,
        // are found by halving.
        let still: Vec<usize> = order.iter().copied().filter(|&i| gone[i]).collect();
        let first = |k: usize| {
            let mut g = vec![false; supports.len()];
            for &i in &still[..k] {
                g[i] = true;
            }
            g
        };
        let (mut lo, mut hi) = (0, still.len());
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if check_now(&first(mid)).1.is_empty() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        gone = first(lo);
    }
    let all = order.len();
    let keep = gone.iter().filter(|g| **g).count();
    thinning.dropped = keep;
    thinning.kept_for_strength += all - keep;
    if keep < all {
        thinning.why_kept = why;
    }
    *supports = left(&gone);
    Some(thinning)
}

/// Rounds of putting dropped tips back before falling back to halving.
const RESTORE_ROUNDS: usize = 12;

/// Dropped tips (`gone`) to put back for what the check `q` found worse
/// than the full layout `base`: for a part loaded past `limit`, the
/// dropped tips under it nearest its middle, enough to bring it back;
/// for each place newly out of reach, part held by nothing or island
/// short of tips, the dropped tip nearest it.
fn to_restore(
    q: &Quality,
    base: &Quality,
    limit: f64,
    gone: &[bool],
    tip: &dyn Fn(usize) -> rs_mesh::Vec3,
    worst: &[Option<crate::quality::Worst>],
) -> Vec<usize> {
    use rs_mesh::Vec3;
    let dropped: Vec<usize> = (0..gone.len()).filter(|&i| gone[i]).collect();
    let mut back: Vec<usize> = Vec::new();
    let flat = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, a.y - b.y, 0.0).length();
    let nearest = |p: Vec3, below: bool, back: &[usize]| {
        dropped
            .iter()
            .copied()
            .filter(|i| !back.contains(i) && (!below || tip(*i).z <= p.z + 0.1))
            .min_by(|&a, &b| {
                let d = |i: usize| (tip(i) - p).length();
                d(a).total_cmp(&d(b))
            })
    };
    let w = &q.worst_tip_load;
    if w.ratio > limit + 1e-9 && w.ratio > 0.0 {
        let at = Vec3::new(w.at[0], w.at[1], w.at[2]);
        let holds = w.force_n / w.ratio;
        let mut wanted = w.force_n / limit.max(1e-9) - holds;
        let mut under: Vec<usize> = dropped
            .iter()
            .copied()
            .filter(|&i| tip(i).z <= at.z + 0.1)
            .collect();
        under.sort_by(|&a, &b| flat(tip(a), at).total_cmp(&flat(tip(b), at)));
        for i in under {
            if wanted <= 0.0 {
                break;
            }
            back.push(i);
            wanted -= worst[i].map_or(0.0, |w| w.own_n).max(1e-6);
        }
    }
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    for u in &q.uncovered {
        if base.uncovered.iter().any(|b| b.point == u.point) {
            continue;
        }
        if let Some(i) = nearest(v(u.point), false, &back) {
            back.push(i);
        }
    }
    if q.unheld.len() > base.unheld.len() {
        for u in &q.unheld {
            if let Some(i) = nearest(v(u.at), true, &back) {
                back.push(i);
            }
        }
    }
    if q.short_of_tips.len() > base.short_of_tips.len() {
        for s in &q.short_of_tips {
            for _ in 0..2 {
                if let Some(i) = nearest(v(s.point), false, &back) {
                    back.push(i);
                }
            }
        }
    }
    back
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AutoSupportOptions, SupportPreset, auto_supports_checked};
    use rs_mesh::{Bvh, Vec3, cuboid};
    use std::sync::atomic::AtomicBool;

    /// A 30 × 30 mm roof 10 mm up on a thin post: a broad underside.
    fn roof() -> Mesh {
        let mut m = cuboid(Vec3::new(-15.0, -15.0, 10.0), Vec3::new(15.0, 15.0, 13.0));
        m.append(&cuboid(
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(1.0, 1.0, 10.0),
        ));
        m
    }

    fn run(model: &Mesh, above: Option<f64>, hold: f64) -> (crate::AutoSupportResult, Quality) {
        let bvh = Bvh::build(model);
        let mut auto = AutoSupportOptions::for_preset(SupportPreset::Medium);
        auto.keep_needed_above = above;
        auto.tip_hold = hold;
        let check = QualityOptions::for_auto(auto);
        let build = BuildOptions {
            fallback: check.auto.settings.clone(),
            ..BuildOptions::default()
        };
        auto_supports_checked(
            model,
            &bvh,
            None,
            None,
            &check,
            &build,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn tips(r: &crate::AutoSupportResult) -> usize {
        r.supports
            .iter()
            .filter(|s| s.parent_tip_id.is_none())
            .count()
    }

    #[test]
    fn at_zero_every_tip_stays_and_each_has_a_need() {
        let model = roof();
        let (plain, _) = run(&model, None, 1.0);
        let (rated, q) = run(&model, Some(0.0), 1.0);
        assert_eq!(tips(&plain), tips(&rated));
        let tips_of = |r: &crate::AutoSupportResult| -> Vec<[f64; 3]> {
            r.supports.iter().map(|s| s.tip).collect()
        };
        assert_eq!(tips_of(&plain), tips_of(&rated));
        assert!(plain.supports.iter().all(|s| s.need.is_none()));
        for s in rated.supports.iter().filter(|s| s.parent_tip_id.is_none()) {
            let n = s.need.expect("a tip holding the model has a need");
            assert!((0.0..=1.0).contains(&n), "{n}");
        }
        assert!(q.sound(), "{q:?}");
        let t = rated.thinning.expect("rated");
        assert_eq!((t.dropped, t.kept_for_strength), (0, 0));
    }

    #[test]
    fn a_higher_threshold_drops_tips_and_the_check_still_passes() {
        let model = roof();
        let (full, _) = run(&model, Some(0.0), 1.0);
        let mut last = tips(&full);
        for above in [0.3, 0.6, 0.9] {
            let (r, q) = run(&model, Some(above), 1.0);
            let t = r.thinning.clone().unwrap();
            assert!(tips(&r) <= last, "{above}: {} > {last}", tips(&r));
            assert!(q.sound(), "{above}: {q:?}");
            assert!(
                q.worst_tip_load.ratio <= 0.5 + 1e-9,
                "{above}: {}",
                q.worst_tip_load.ratio
            );
            assert_eq!(
                t.below,
                t.dropped + t.kept_for_reach + t.kept_for_strength + t.kept_carrying
            );
            last = tips(&r);
        }
        assert!(last < tips(&full), "{last} vs {}", tips(&full));
    }

    #[test]
    fn island_lowest_points_are_never_dropped() {
        // A hanging block: an island held only by supports.
        let model = cuboid(Vec3::new(-6.0, -6.0, 8.0), Vec3::new(6.0, 6.0, 10.0));
        let (full, _) = run(&model, Some(0.0), 1.0);
        let (thin, q) = run(&model, Some(1.0), 1.0);
        assert!(full.islands > 0);
        assert_eq!(full.islands, thin.islands);
        let ones = |r: &crate::AutoSupportResult| {
            r.supports
                .iter()
                .filter(|s| s.need == Some(1.0))
                .map(|s| s.tip)
                .collect::<Vec<_>>()
        };
        for t in ones(&full) {
            assert!(thin.supports.iter().any(|s| s.tip == t), "{t:?} dropped");
        }
        assert!(q.sound(), "{q:?}");
    }

    #[test]
    fn a_resin_that_holds_better_keeps_fewer_tips() {
        let model = roof();
        let (standard, _) = run(&model, Some(0.6), 1.0);
        let (tough, q) = run(&model, Some(0.6), 1.5);
        assert!(tips(&tough) <= tips(&standard));
        assert!(q.sound(), "{q:?}");
    }

    #[test]
    fn shortfalls_name_what_got_worse() {
        let base = Quality {
            worst_tip_load: crate::TipLoad {
                ratio: 0.3,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut q = base.clone();
        assert!(shortfalls(&base, &q, 0.5).is_empty());
        q.worst_tip_load.ratio = 0.49;
        assert!(shortfalls(&base, &q, 0.5).is_empty());
        q.worst_tip_load.ratio = 0.51;
        assert_eq!(shortfalls(&base, &q, 0.5), [Shortfall::Margin]);
        // Never held to less than the full layout's own worst.
        assert!(shortfalls(&base, &Quality { ..base.clone() }, 0.1).is_empty());
        q.overloaded_layers = 1;
        assert_eq!(
            shortfalls(&base, &q, 0.5),
            [Shortfall::Overloaded, Shortfall::Margin]
        );
    }
}
