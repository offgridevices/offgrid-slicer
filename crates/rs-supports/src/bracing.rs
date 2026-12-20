//! Bracing: thin diagonal supports between neighbouring support shafts.
//!
//! Plate-standing supports are snapped to a virtual grid of `step_mm`;
//! the support nearest each node is its main support. Main supports are
//! braced to the next node's in X and Y (and diagonally if asked); other
//! supports on a node are braced to its main one. Between two supports the
//! shared height (from `z_start_mm` to the lower tip join) is cut into a
//! bottom, middle and top band; each `step_mm` of height gets one diagonal
//! (single) or an X (double), alternating direction. Braces flatter than
//! `min_angle_deg` or running into the model are left out.
//!
//! Braces are ordinary parametric supports with both `parent_tip_id` and
//! `parent_base_id` set; [`crate::SupportBuilder`] draws them with the
//! supports they join (so the app slices them as supports).

use std::collections::{BTreeMap, HashSet};

use rs_mesh::{Bvh, Vec3};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::build::{BuildOptions, SupportAxis, SupportBuilder};
use crate::place::clear_rod;

/// One diagonal per step, or an X.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BracePattern {
    /// One diagonal.
    Single,
    /// Both diagonals.
    Double,
}

/// Which diagonal neighbours on the grid are braced too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BraceDiagonals {
    None,
    /// On every other node (a checkerboard of X's).
    Single,
    /// On every node.
    Double,
}

/// Bracing settings (the "Default Bracing" preset by default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BracingOptions {
    /// Height each brace climbs, and the grid supports are snapped to for
    /// finding neighbours, mm (default 5).
    pub step_mm: f64,
    /// Height of the lowest brace end, mm.
    pub z_start_mm: f64,
    /// Supports further apart than this are not braced, mm.
    pub max_distance_mm: f64,
    /// Braces are at most this thick (and no thicker than the support's
    /// tip), mm.
    pub max_diameter_mm: f64,
    /// Steps at the bottom, braced with `bottom_pattern`.
    pub bottom_steps: usize,
    pub bottom_pattern: BracePattern,
    /// Steps at the top (ending at the lower tip join).
    pub top_steps: usize,
    pub top_pattern: BracePattern,
    /// Pattern of the steps in between.
    pub middle_pattern: BracePattern,
    pub diagonals: BraceDiagonals,
    /// Braces flatter than this (degrees from horizontal) are left out
    /// (default 20).
    pub min_angle_deg: f64,
    /// One node of the grid supports are snapped to, mm (default the
    /// plate's centre; automatic supports put it where their own grid is).
    pub origin: [f64; 2],
}

impl Default for BracingOptions {
    fn default() -> Self {
        Self {
            step_mm: 5.0,
            z_start_mm: 1.0,
            max_distance_mm: 10.0,
            max_diameter_mm: 0.9,
            bottom_steps: 1,
            bottom_pattern: BracePattern::Single,
            top_steps: 1,
            top_pattern: BracePattern::Double,
            middle_pattern: BracePattern::Single,
            diagonals: BraceDiagonals::None,
            min_angle_deg: 20.0,
            origin: [0.0, 0.0],
        }
    }
}

/// The brace's settings: `settings` with the tip and foot no thicker than
/// `max_diameter`.
fn brace_settings(settings: &SupportSettings, max_diameter: f64) -> SupportSettings {
    let mut s = settings.clone();
    for t in [s.tip.as_mut(), s.base_tip.as_mut()].into_iter().flatten() {
        t.diameter = t.diameter.min(max_diameter);
        t.point_diameter = t.point_diameter.min(t.diameter);
    }
    s
}

/// A brace from `at_a` on `a`'s shaft to `at_b` on `b`'s (empty id).
pub(crate) fn brace_between(
    a: &ParametricSupport,
    at_a: Vec3,
    b: &ParametricSupport,
    at_b: Vec3,
    fallback: &SupportSettings,
    max_diameter: f64,
) -> ParametricSupport {
    let n = (at_b - at_a).normalized();
    ParametricSupport {
        object_id_tip: a.object_id_tip.clone(),
        object_id_base: b.object_id_tip.clone(),
        tip: [at_a.x, at_a.y, at_a.z],
        tip_normal: [n.x, n.y, n.z],
        base: [at_b.x, at_b.y, at_b.z],
        base_normal: [-n.x, -n.y, -n.z],
        base_on_model: true,
        parent_tip_id: Some(a.id.clone()),
        parent_base_id: Some(b.id.clone()),
        settings: Some(brace_settings(
            a.settings.as_ref().unwrap_or(fallback),
            max_diameter,
        )),
        ..Default::default()
    }
}

/// Brace ends between two shafts up to `max_z`: `(tip on the first?, z
/// on the first, z on the second)` per brace (the second brace of an X
/// has its tip on the second shaft).
fn brace_heights(max_z: f64, o: &BracingOptions) -> Vec<(bool, f64, f64)> {
    let s = o.step_mm.max(0.1);
    let total = max_z - o.z_start_mm;
    if total <= 0.0 {
        return Vec::new();
    }
    let steps = |x: f64| (x / s + 1e-9).floor().max(0.0) as usize;
    let (bottom, top, middle) = if total < o.bottom_steps as f64 * s {
        (steps(total), 0, 0)
    } else {
        let rest = total - o.bottom_steps as f64 * s;
        if rest < o.top_steps as f64 * s {
            (o.bottom_steps, steps(rest), 0)
        } else {
            (
                o.bottom_steps,
                o.top_steps,
                steps(rest - o.top_steps as f64 * s),
            )
        }
    };
    let mut out = Vec::new();
    let mut add = |lower: f64, invert: bool, pattern: BracePattern, from_top: bool| {
        // From the plate the first end is the upper one, from the top the
        // lower one; `invert` swaps them, a double adds the swap too.
        let (za, zb) = if from_top {
            (lower, lower + s)
        } else {
            (lower + s, lower)
        };
        let (za, zb) = if invert { (zb, za) } else { (za, zb) };
        out.push((true, za, zb));
        if pattern == BracePattern::Double {
            out.push((false, zb, za));
        }
    };
    for i in 0..bottom.max(top).max(middle) {
        if i < bottom {
            let lower = o.z_start_mm + i as f64 * s;
            add(lower, i % 2 == 0, o.bottom_pattern, false);
        }
        if i < top {
            let lower = max_z - (i + 1) as f64 * s;
            add(lower, i % 2 != 0, o.top_pattern, true);
        }
        if i < middle {
            let lower = o.z_start_mm + (bottom + i) as f64 * s;
            add(lower, i % 2 != 0, o.middle_pattern, false);
        }
    }
    out
}

/// Braces between neighbouring supports of `supports` (the ones to brace;
/// they need unique, non-empty ids). Only plate-standing supports that
/// are not minis, branches or braces take part; pairs already joined by a
/// brace in `supports` are skipped. `options.fallback` gives the shapes of
/// supports without settings. Returns new braces with empty ids, in grid
/// order (deterministic); add them to the scene and build them with
/// [`SupportBuilder`].
pub fn brace_supports(
    supports: &[ParametricSupport],
    bvh: &Bvh,
    options: &BuildOptions,
    opts: &BracingOptions,
) -> Vec<ParametricSupport> {
    let builder = SupportBuilder::new(supports, options);
    let axes: Vec<Option<SupportAxis>> = (0..supports.len()).map(|i| builder.axis(i)).collect();
    let braced: HashSet<(&str, &str)> = supports
        .iter()
        .filter_map(|s| Some((s.parent_tip_id.as_deref()?, s.parent_base_id.as_deref()?)))
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .collect();
    let step = opts.step_mm.max(0.1);
    // Nodes in a stable order; per node the supports, nearest first.
    let mut nodes: BTreeMap<(i64, i64), Vec<(f64, usize)>> = BTreeMap::new();
    for (i, s) in supports.iter().enumerate() {
        if s.id.is_empty()
            || s.mini
            || s.base_on_model
            || s.parent_base_id.is_some()
            || s.parent_tip_id.is_some()
        {
            continue;
        }
        let (x, y) = (
            (s.base[0] - opts.origin[0]) / step,
            (s.base[1] - opts.origin[1]) / step,
        );
        let key = (x.round() as i64, y.round() as i64);
        let d = (x - key.0 as f64).hypot(y - key.1 as f64);
        nodes.entry(key).or_default().push((d, i));
    }
    for list in nodes.values_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    let main = |k: (i64, i64)| nodes.get(&k).map(|l| l[0].1);
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (&(i, j), list) in &nodes {
        let m = list[0].1;
        let mut link = |other: Option<usize>, alternate: bool| {
            if let Some(o) = other {
                pairs.push(if alternate { (o, m) } else { (m, o) });
            }
        };
        let x_alt = i.rem_euclid(2) == 0;
        let y_alt = j.rem_euclid(2) == 0;
        link(main((i + 1, j)), x_alt);
        link(main((i, j + 1)), y_alt);
        let diag = match opts.diagonals {
            BraceDiagonals::None => false,
            BraceDiagonals::Single => x_alt == y_alt,
            BraceDiagonals::Double => true,
        };
        if diag {
            link(main((i + 1, j - 1)), x_alt);
            link(main((i + 1, j + 1)), x_alt);
        }
        for &(_, other) in &list[1..] {
            pairs.push((other, m));
        }
    }

    let min_slope = opts.min_angle_deg.to_radians().tan();
    let mut out = Vec::new();
    for (a, b) in pairs {
        let (sa, sb) = (&supports[a], &supports[b]);
        let (Some(xa), Some(xb)) = (axes[a], axes[b]) else {
            continue;
        };
        if braced.contains(&(sa.id.as_str(), sb.id.as_str()))
            || Vec3::new(xa.base.x - xb.base.x, xa.base.y - xb.base.y, 0.0).length()
                > opts.max_distance_mm
        {
            continue;
        }
        let tip_d = |s: &ParametricSupport| {
            s.settings
                .as_ref()
                .unwrap_or(&options.fallback)
                .tip
                .as_ref()
                .map_or(opts.max_diameter_mm, |t| t.diameter)
        };
        let diameter = opts.max_diameter_mm.min(tip_d(sa)).min(tip_d(sb));
        let max_z = xa.tip_join.z.min(xb.tip_join.z);
        for (tip_on_a, za, zb) in brace_heights(max_z, opts) {
            let (Some(pa), Some(pb)) = (xa.point_at_z(za), xb.point_at_z(zb)) else {
                continue;
            };
            let d = pb - pa;
            let h = Vec3::new(d.x, d.y, 0.0).length();
            if d.z.abs() < h * min_slope || !clear_rod(bvh, pa, pb, diameter) {
                continue;
            }
            out.push(if tip_on_a {
                brace_between(sa, pa, sb, pb, &options.fallback, diameter)
            } else {
                brace_between(sb, pb, sa, pa, &options.fallback, diameter)
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SupportPreset, support_at};
    use rs_mesh::cuboid;

    #[test]
    fn band_heights_are_bottom_middle_and_top() {
        // 1 → 28.39 mm: bottom step (inverted), three middle steps
        // alternating, then an X at the top.
        let h = brace_heights(28.39, &BracingOptions::default());
        let r: Vec<(bool, f64, f64)> = h
            .iter()
            .map(|&(t, a, b)| (t, (a * 100.0).round() / 100.0, (b * 100.0).round() / 100.0))
            .collect();
        assert_eq!(
            r,
            vec![
                (true, 1.0, 6.0),
                (true, 23.39, 28.39),
                (false, 28.39, 23.39),
                (true, 11.0, 6.0),
                (true, 11.0, 16.0),
                (true, 21.0, 16.0)
            ]
        );
        assert!(brace_heights(0.5, &BracingOptions::default()).is_empty());
        assert_eq!(brace_heights(7.0, &BracingOptions::default()).len(), 1);
    }

    /// Braces from either side meet a column at the same heights, in a row
    /// along X or along Y.
    #[test]
    fn braces_meet_in_hubs_along_both_axes() {
        let m = cuboid(Vec3::new(-12.0, -12.0, 30.0), Vec3::new(12.0, 12.0, 32.0));
        let bvh = Bvh::build(&m);
        for dir in [[5.0, 0.0], [0.0, 5.0]] {
            let supports: Vec<ParametricSupport> = [-1.0, 0.0, 1.0]
                .into_iter()
                .enumerate()
                .map(|(k, t)| {
                    let mut s = support_at(
                        [dir[0] * t, dir[1] * t, 30.0],
                        [0.0, 0.0, -1.0],
                        None,
                        SupportPreset::Medium.settings(),
                        &m,
                        &bvh,
                    );
                    s.id = format!("s{k}");
                    s
                })
                .collect();
            let braces = brace_supports(
                &supports,
                &bvh,
                &BuildOptions::default(),
                &BracingOptions::default(),
            );
            // Where the braces to each side reach the middle column.
            let at = |side: &str| -> Vec<i64> {
                let mut z: Vec<i64> = braces
                    .iter()
                    .filter_map(|b| {
                        let (t, f) = (b.parent_tip_id.as_deref()?, b.parent_base_id.as_deref()?);
                        match (t, f) {
                            ("s1", o) if o == side => Some(b.tip[2]),
                            (o, "s1") if o == side => Some(b.base[2]),
                            _ => None,
                        }
                    })
                    .map(|z| (z * 100.0).round() as i64)
                    .collect();
                z.sort_unstable();
                z
            };
            assert!(at("s0").len() >= 5);
            assert_eq!(at("s0"), at("s2"), "{dir:?}");
        }
    }

    #[test]
    fn braces_join_neighbours_and_avoid_the_model() {
        // A slab 30 mm up held by a 3 × 2 grid of supports 5 mm apart, and
        // a block in the way between two of them.
        let mut m = cuboid(Vec3::new(-2.0, -2.0, 30.0), Vec3::new(12.0, 7.0, 32.0));
        let bvh_slab = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let mut supports = Vec::new();
        for i in 0..3 {
            for j in 0..2 {
                let mut sp = support_at(
                    [5.0 * f64::from(i), 5.0 * f64::from(j), 30.0],
                    [0.0, 0.0, -1.0],
                    None,
                    s.clone(),
                    &m,
                    &bvh_slab,
                );
                sp.id = format!("s{i}{j}");
                supports.push(sp);
            }
        }
        let o = BuildOptions::default();
        let opts = BracingOptions::default();
        let free = brace_supports(&supports, &bvh_slab, &o, &opts);
        // 7 neighbour pairs (4 in X, 3 in Y), each braced several times.
        let pairs: HashSet<(String, String)> = free
            .iter()
            .map(|b| {
                let (a, c) = (
                    b.parent_tip_id.clone().unwrap(),
                    b.parent_base_id.clone().unwrap(),
                );
                if a < c { (a, c) } else { (c, a) }
            })
            .collect();
        assert_eq!(pairs.len(), 7, "{pairs:?}");
        assert!(free.len() >= 7 * 5, "{}", free.len());
        for b in &free {
            assert!(b.base_on_model && b.id.is_empty());
            let d = b
                .settings
                .as_ref()
                .unwrap()
                .base_tip
                .as_ref()
                .unwrap()
                .diameter;
            assert!(d <= 0.9 + 1e-12);
        }
        // Built with their supports: closed parts, no notes.
        let mut all = supports.clone();
        for (k, mut b) in free.clone().into_iter().enumerate() {
            b.id = format!("b{k}");
            all.push(b);
        }
        let builder = SupportBuilder::new(&all, &o);
        assert!(builder.notes.is_empty(), "{:?}", builder.notes);
        for i in 0..all.len() {
            let r = rs_mesh::analyze(&builder.support_mesh(i));
            assert_eq!((r.open_edges, r.non_manifold_edges), (0, 0), "{i}");
        }
        // Bracing again adds nothing.
        assert!(brace_supports(&all, &bvh_slab, &o, &opts).is_empty());

        // A wall between the x = 0 and x = 5 columns blocks those braces.
        m.append(&cuboid(
            Vec3::new(2.0, -1.0, 0.0),
            Vec3::new(3.0, 1.0, 25.0),
        ));
        let bvh = Bvh::build(&m);
        let blocked = brace_supports(&supports, &bvh, &o, &opts);
        let crosses = |b: &ParametricSupport| {
            (b.tip[0] - b.base[0]).abs() > 1.0
                && b.tip[0].min(b.base[0]) < 1.0
                && b.tip[1].abs() < 1.0
                && b.base[1].abs() < 1.0
        };
        assert!(free.iter().any(crosses));
        assert!(!blocked.iter().any(crosses));
    }
}
