//! Supports on a grid: the supports standing on the plate gather at the
//! nodes of a square grid fixed to the model. At each node the tallest
//! stands on the node as its pillar and the others branch off the
//! pillar's shaft (a short drop, then a 45° foot), so one column carries
//! several tips; braced to the pillars of the nodes around it
//! ([`crate::brace_supports`]), the columns stand as a lattice. A support
//! that cannot reach its node's pillar (too low for a foot, or the model
//! in the way) takes the nearest free node, and stands where it fell only
//! when none has room for it; so does a node's whole group when no support
//! of it can stand on the node. Round a slender tall part the high
//! supports take a free node each rather than branch
//! ([`GridOptions::own_node_above_mm`]).
//!
//! The grid is fixed to the model ([`GridOptions::origin`]), so the same
//! model gets the same columns wherever it stands on the plate.
//!
//! A support whose straight shaft leans from a high tip to a foot far out
//! on the plate is first bent down beside the model instead
//! ([`bend_beside`]), as a support placed by hand is: its foot then stands
//! near the model rather than spreading the raft out across the plate.

use std::collections::BTreeMap;

use rs_mesh::{Bvh, Vec3};
use rs_scene::ParametricSupport;

use crate::branch::{ParentingOptions, attach_at, make_branch};
use crate::build::{BuildOptions, SupportAxis, SupportBuilder};
use crate::place::{PlateFit, clear_rod, support_fits};

/// How steep a branch's foot runs to its pillar, mm down per mm across:
/// 45° first, then flatter, to 20° from the plate.
const FOOT_SLOPES: [f64; 4] = [1.0, 0.7, 0.5, 0.364];

/// Shafts this thin or thinner may drop only [`SHORT_DROP_MM`] before
/// their foot, mm.
const THIN_SHAFT_MM: f64 = 1.5;
const SHORT_DROP_MM: f64 = 0.5;

/// Lowest a branch meets its pillar: this far above the pillar's foot
/// joint, mm.
const ABOVE_FOOT_MM: f64 = 1.0;

/// Too low to branch with its own tip, a thin support (see
/// [`THIN_SHAFT_MM`]) may branch with a shorter one, this share of its tip's length or more (and at least
/// [`SHORTEST_TIP_MM`]), meeting its foot right at the tip: as a flat
/// roof close to the plate still gathers on a few columns.
const SHORT_TIPS: [f64; 2] = [2.0 / 3.0, 1.0 / 2.0];
const SHORTEST_TIP_MM: f64 = 1.0;

/// A support whose foot stands further than this out from under its tip
/// join, mm, is bent down beside the model when it can be
/// ([`bend_beside`]). Nearer leans are kept: bending them too left rafts
/// smaller than models of the same shape need.
const FAR_LEAN_MM: f64 = 15.0;

/// A bent shaft runs out at 45° from its tip join, in steps of this, mm,
/// up to [`BEND_RUN_MM`], and bends no lower than [`MIN_BEND_Z`] over the
/// plate (as a support placed by hand: see `crate::route`).
const BEND_STEP_MM: f64 = 1.0;
const BEND_RUN_MM: f64 = 25.0;
const MIN_BEND_Z: f64 = 1.0;

/// Where the grid's nodes are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridOptions {
    /// Distance between neighbouring nodes, mm.
    pub pitch_mm: f64,
    /// One node, in the supports' frame, mm: the middle of the model's
    /// footprint, so the grid moves with the model.
    pub origin: [f64; 2],
    /// Supports whose tip joins are higher than this stand on a free node
    /// of their own near their foot, when there is one, instead of
    /// branching off a pillar: a tall part on a narrow footing then stands
    /// among columns on every side, braced to each other.
    pub own_node_above_mm: Option<f64>,
}

impl GridOptions {
    /// The node nearest `(x, y)`.
    pub fn node_of(&self, x: f64, y: f64) -> (i64, i64) {
        let p = self.pitch_mm.max(0.1);
        (
            ((x - self.origin[0]) / p).round() as i64,
            ((y - self.origin[1]) / p).round() as i64,
        )
    }

    /// Where node `(i, j)` is.
    pub fn at(&self, (i, j): (i64, i64)) -> (f64, f64) {
        let p = self.pitch_mm.max(0.1);
        (self.origin[0] + i as f64 * p, self.origin[1] + j as f64 * p)
    }
}

/// What [`stand_on_grid`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridReport {
    /// Supports now standing on a node.
    pub pillars: usize,
    /// Supports now branching off a pillar.
    pub branches: usize,
    /// Plate-standing supports left where they fell.
    pub alone: usize,
    /// Supports bent down beside the model instead of leaning far out.
    pub bent: usize,
}

/// Gathers the plate-standing supports of `supports` at the nodes of
/// `grid`, in place: a support leaning to a foot more than
/// [`FAR_LEAN_MM`] out from under its tip join is bent down nearer the model when
/// it can be ([`bend_beside`]); then each joins the node nearest its foot; the tallest of
/// a node that reaches it leaning at most `max_lean_deg` from vertical,
/// with room (on a `plate_mm` plate when given), stands on it; the others
/// branch off that pillar — or, failing that, the nearest other pillar
/// within `parenting`'s reach — where their foot clears the model (with
/// `parenting`'s drops and clearance, at 45° or flatter, to 20°) — or,
/// with no such pillar, stand on the nearest free node that has room; those
/// above [`GridOptions::own_node_above_mm`] try the free nodes first.
/// Minis, supports on the model, branches and
/// braces are left as they are; supports need unique, non-empty ids (ones
/// without are left too). Deterministic: nodes in order, a node's
/// supports tallest first.
pub fn stand_on_grid(
    supports: &mut [ParametricSupport],
    bvh: &Bvh,
    options: &BuildOptions,
    grid: &GridOptions,
    max_lean_deg: f64,
    plate_mm: Option<[f64; 2]>,
    parenting: &ParentingOptions,
) -> GridReport {
    let mut report = GridReport::default();
    {
        let axes: Vec<_> = {
            let b = SupportBuilder::new(supports, options);
            (0..supports.len()).map(|i| b.axis(i)).collect()
        };
        for (s, axis) in supports.iter_mut().zip(&axes) {
            let Some(axis) = axis else {
                continue;
            };
            let out = (s.base[0] - axis.tip_join.x).hypot(s.base[1] - axis.tip_join.y);
            if s.mini
                || s.base_on_model
                || s.parent_base_id.is_some()
                || s.parent_tip_id.is_some()
                || out <= FAR_LEAN_MM
            {
                continue;
            }
            if let Some(b) = bend_beside(s, axis, bvh, options, plate_mm) {
                *s = b;
                report.bent += 1;
            }
        }
    }
    let axes: Vec<_> = {
        let b = SupportBuilder::new(supports, options);
        (0..supports.len()).map(|i| b.axis(i)).collect()
    };
    let lean = max_lean_deg.clamp(0.0, 80.0).to_radians().tan();
    let mut nodes: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, s) in supports.iter().enumerate() {
        if axes[i].is_none()
            || s.id.is_empty()
            || s.mini
            || s.base_on_model
            || s.parent_base_id.is_some()
            || s.parent_tip_id.is_some()
        {
            continue;
        }
        // By where it stands: a support leaning around the model belongs
        // to the node under its foot, not under its tip.
        nodes
            .entry(grid.node_of(s.base[0], s.base[1]))
            .or_default()
            .push(i);
    }
    let safe = parenting.safe_distance_mm.max(0.3);
    let drops: Vec<f64> = {
        let (lo, hi) = (
            parenting.min_vertical_mm.max(0.2),
            parenting.max_vertical_mm,
        );
        let mut d = vec![lo];
        while d[d.len() - 1] + 1.0 <= hi + 1e-9 {
            d.push(d[d.len() - 1] + 1.0);
        }
        d
    };
    let height = |i: usize| axes[i].as_ref().map_or(f64::NEG_INFINITY, |a| a.tip_join.z);
    // A support standing at a node, if it reaches it and has room there.
    let stand_at = |s: &ParametricSupport, fit: &PlateFit, (x, y): (f64, f64)| {
        let off = (fit.join.x - x).hypot(fit.join.y - y);
        if off > fit.drop() * lean + 1e-9 || !fit.clear(bvh, x, y) {
            return None;
        }
        let stood = fit.stand(s, x, y);
        support_fits(&stood, bvh, plate_mm).then_some(stood)
    };
    // Each node's pillar: its tallest support that can stand on it.
    let mut pillars: BTreeMap<(i64, i64), (usize, SupportAxis)> = BTreeMap::new();
    let mut rest: Vec<usize> = Vec::new();
    for (&key, members) in &mut nodes {
        members.sort_by(|&a, &b| height(b).total_cmp(&height(a)).then(a.cmp(&b)));
        let (x, y) = grid.at(key);
        let pillar = members.iter().position(|&m| {
            let Some(fit) = PlateFit::of(&supports[m], plate_mm) else {
                return false;
            };
            let Some(stood) = stand_at(&supports[m], &fit, (x, y)) else {
                return false;
            };
            supports[m] = stood;
            true
        });
        let axis = pillar.and_then(|k| {
            SupportBuilder::new(std::slice::from_ref(&supports[members[k]]), options).axis(0)
        });
        match (pillar, axis) {
            (Some(k), Some(axis)) => {
                pillars.insert(key, (members[k], axis));
                rest.extend(members.iter().copied().filter(|&m| m != members[k]));
            }
            _ => rest.extend(members.iter().copied()),
        }
    }
    report.pillars = pillars.len();
    // The others branch off their own node's pillar, else off the nearest
    // other pillar within reach.
    let reach = parenting.max_horizontal_mm.max(0.0);
    let rings = (reach / grid.pitch_mm.max(0.1)).ceil() as i64 + 1;
    // Turns `c` into a branch of a pillar; false when none can take it.
    let branch_off = |supports: &mut [ParametricSupport],
                      pillars: &BTreeMap<(i64, i64), (usize, SupportAxis)>,
                      c: usize|
     -> bool {
        let Some(axis) = &axes[c] else {
            return false;
        };
        let join = axis.tip_join;
        let own = grid.node_of(supports[c].base[0], supports[c].base[1]);
        let mut near: Vec<(bool, f64, usize, &SupportAxis)> = (-rings..=rings)
            .flat_map(|di| (-rings..=rings).map(move |dj| (own.0 + di, own.1 + dj)))
            .filter_map(|key| pillars.get(&key).map(|(p, a)| (key, *p, a)))
            .map(|(key, p, a)| {
                let d = (join.x - a.base.x).hypot(join.y - a.base.y);
                (key != own, d, p, a)
            })
            .filter(|&(other, d, ..)| !other || d <= reach)
            .collect();
        near.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        let radius = axis.shaft_diameter_top / 2.0 + safe;
        // A thin shaft may drop less before its foot (a short support then
        // still branches); a wide one keeps the full drop, or its bottom
        // hangs out past the foot.
        let short = (axis.shaft_diameter_top <= THIN_SHAFT_MM).then_some(SHORT_DROP_MM);
        let drops: Vec<f64> = short
            .into_iter()
            .filter(|&d| d < drops[0])
            .chain(drops.iter().copied())
            .collect();
        // The shortest drop first, at 45°, then flatter feet down to the
        // flattest a branch may lean.
        let search = |join: Vec3, drops: &[f64]| {
            near.iter().find_map(|&(_, _, p, paxis)| {
                FOOT_SLOPES.iter().find_map(|&slope| {
                    drops.iter().find_map(|&drop| {
                        let (at, kink) = attach_at(join, paxis, drop, slope, true)?;
                        (at.z >= paxis.base_join.z + ABOVE_FOOT_MM
                            && clear_rod(bvh, join, kink, radius)
                            && clear_rod(bvh, kink, at, radius))
                        .then_some((p, (at, kink)))
                    })
                })
            })
        };
        let s = &supports[c];
        let mut settings = s
            .settings
            .clone()
            .unwrap_or_else(|| options.fallback.clone());
        let mut found = search(join, &drops);
        if found.is_none()
            && short.is_some()
            && let Some(length) = settings.tip.as_ref().map(|t| t.length)
        {
            // Too low: a shorter tip, its foot right below it.
            for share in SHORT_TIPS {
                let shorter = (length * share).max(SHORTEST_TIP_MM);
                if shorter >= length {
                    continue;
                }
                let mut trial = settings.clone();
                if let Some(t) = trial.tip.as_mut() {
                    t.length = shorter;
                }
                let one = ParametricSupport {
                    settings: Some(trial.clone()),
                    ..s.clone()
                };
                let Some(a) = SupportBuilder::new(std::slice::from_ref(&one), options).axis(0)
                else {
                    continue;
                };
                found = search(a.tip_join, &[0.0]);
                if found.is_some() {
                    settings = trial;
                    break;
                }
            }
        }
        let Some((p, at)) = found else {
            return false;
        };
        let parent = supports[p].clone();
        let s = &supports[c];
        let mut b = make_branch(
            Vec3::new(s.tip[0], s.tip[1], s.tip[2]),
            Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]),
            s.object_id_tip.clone(),
            settings,
            at,
            &parent,
        );
        b.id = s.id.clone();
        b.kind = s.kind;
        b.extra = s.extra.clone();
        b.auto = s.auto;
        b.need = s.need;
        supports[c] = b;
        true
    };
    // Stands `c` on the free node nearest its foot that has room for it.
    let stand_free = |supports: &mut [ParametricSupport],
                      pillars: &mut BTreeMap<(i64, i64), (usize, SupportAxis)>,
                      c: usize|
     -> bool {
        let foot = supports[c].base;
        let own = grid.node_of(foot[0], foot[1]);
        let mut free: Vec<(f64, (i64, i64))> = (-rings..=rings)
            .flat_map(|di| (-rings..=rings).map(move |dj| (own.0 + di, own.1 + dj)))
            .filter(|key| !pillars.contains_key(key))
            .map(|key| {
                let (x, y) = grid.at(key);
                ((x - foot[0]).hypot(y - foot[1]), key)
            })
            .filter(|&(d, _)| d <= reach)
            .collect();
        free.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((key, stood)) = PlateFit::of(&supports[c], plate_mm).and_then(|fit| {
            free.iter()
                .find_map(|&(_, key)| Some((key, stand_at(&supports[c], &fit, grid.at(key))?)))
        }) else {
            return false;
        };
        let Some(axis) = SupportBuilder::new(std::slice::from_ref(&stood), options).axis(0) else {
            return false;
        };
        supports[c] = stood;
        pillars.insert(key, (c, axis));
        true
    };
    // Tallest first: those get the nodes of their own nearest them.
    rest.sort_by(|&a, &b| height(b).total_cmp(&height(a)).then(a.cmp(&b)));
    let mut alone: Vec<usize> = Vec::new();
    for c in rest {
        if grid.own_node_above_mm.is_some_and(|h| height(c) > h)
            && stand_free(supports, &mut pillars, c)
        {
            report.pillars += 1;
        } else if branch_off(supports, &pillars, c) {
            report.branches += 1;
        } else {
            alone.push(c);
        }
    }
    // One no pillar can carry stands on a free node near its foot, where
    // it is braced to the columns round it like any other, rather than
    // between nodes on its own.
    for c in alone {
        if stand_free(supports, &mut pillars, c) {
            report.pillars += 1;
        } else {
            report.alone += 1;
        }
    }
    report
}

/// `s`, standing on the plate under a shaft leaning from its tip join,
/// bent instead: its shaft runs 45° down from the tip join, along its
/// lean first and then in the other seven headings around, to the nearest
/// point from which it drops straight to the plate with room for its
/// foot; the bend nearest under the tip join is kept. `None` when no bend
/// stands at least a millimetre nearer under the tip join than the lean.
fn bend_beside(
    s: &ParametricSupport,
    axis: &SupportAxis,
    bvh: &Bvh,
    options: &BuildOptions,
    plate_mm: Option<[f64; 2]>,
) -> Option<ParametricSupport> {
    let join = axis.tip_join;
    let (dx, dy) = (s.base[0] - join.x, s.base[1] - join.y);
    let lean = dx.hypot(dy);
    let heading = dy.atan2(dx);
    let settings = s
        .settings
        .clone()
        .unwrap_or_else(|| options.fallback.clone());
    let base = settings
        .base
        .clone()
        .or_else(|| options.fallback.base.clone())
        .unwrap_or_default();
    let tip_d = settings.tip.as_ref().map_or(0.0, |t| t.diameter);
    let radius = tip_d.max(base.join_diameter) / 2.0 + 0.2;
    let bent_at = |p: Vec3| {
        let mut b = base.clone();
        b.join_length = p.z;
        ParametricSupport {
            base: [p.x, p.y, 0.0],
            base_normal: [0.0, 0.0, 1.0],
            base_on_model: false,
            settings: Some(rs_scene::SupportSettings {
                base: Some(b),
                ..settings.clone()
            }),
            ..s.clone()
        }
    };
    let slope = std::f64::consts::FRAC_1_SQRT_2;
    let mut best: Option<(f64, ParametricSupport)> = None;
    for k in [0, 1, -1, 2, -2, 3, -3, 4] {
        let h = heading + f64::from(k) * std::f64::consts::FRAC_PI_4;
        let dir = Vec3::new(h.cos() * slope, h.sin() * slope, -slope);
        let steps = (BEND_RUN_MM / BEND_STEP_MM) as usize;
        for step in 1..=steps {
            let run = step as f64 * BEND_STEP_MM;
            let across = run * slope;
            if best.as_ref().is_some_and(|(d, _)| across >= *d) {
                break;
            }
            let p = join + dir * run;
            // Lower down, or through the model, a longer run only gets
            // worse.
            if p.z < MIN_BEND_Z || !clear_rod(bvh, join, p, radius) {
                break;
            }
            let bent = bent_at(p);
            let fits = PlateFit::of(&bent, plate_mm).is_some_and(|fit| fit.clear(bvh, p.x, p.y))
                && support_fits(&bent, bvh, plate_mm);
            if fits {
                best = Some((across, bent));
                break;
            }
        }
    }
    best.filter(|(d, _)| *d + 1.0 <= lean).map(|(_, b)| b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SupportPreset, support_at};
    use rs_mesh::cuboid;

    /// A roof 20 mm up held by tips 1.8 mm apart: the tips gather on a
    /// 5 mm grid, one pillar standing on each node and the others
    /// branching off it; fixed to the model, moving the model moves the
    /// columns with it, and nothing else changes.
    #[test]
    fn tips_gather_on_pillars_at_grid_nodes() {
        let place = |dx: f64| {
            let m = cuboid(Vec3::new(dx, 0.0, 20.0), Vec3::new(dx + 12.0, 6.0, 22.0));
            let bvh = Bvh::build(&m);
            let s = SupportPreset::Medium.settings();
            let mut supports: Vec<ParametricSupport> = (0..7)
                .flat_map(|i| (0..4).map(move |j| (i, j)))
                .map(|(i, j)| {
                    let tip = [dx + 0.6 + i as f64 * 1.8, 0.3 + j as f64 * 1.8, 20.0];
                    support_at(tip, [0.0, 0.0, -1.0], None, s.clone(), &m, &bvh)
                })
                .collect();
            for (k, s) in supports.iter_mut().enumerate() {
                s.id = format!("s{k}");
            }
            let grid = GridOptions {
                pitch_mm: 5.0,
                origin: [dx + 6.0, 3.0],
                own_node_above_mm: None,
            };
            let r = stand_on_grid(
                &mut supports,
                &bvh,
                &BuildOptions::default(),
                &grid,
                35.0,
                None,
                &ParentingOptions::default(),
            );
            (r, supports)
        };
        let (r, here) = place(0.0);
        assert_eq!(r.pillars + r.branches + r.alone, 28, "{r:?}");
        assert_eq!(r.bent, 0, "{r:?}");
        assert!(r.pillars <= 9 && r.branches >= 14, "{r:?}");
        for s in here.iter().filter(|s| s.parent_base_id.is_none()) {
            let node = (s.base[0] - 6.0) / 5.0;
            assert!(
                (node - node.round()).abs() < 1e-9 || r.alone > 0,
                "{:?}",
                s.base
            );
        }
        let (r2, there) = place(37.3);
        assert_eq!(r, r2);
        for (a, b) in here.iter().zip(&there) {
            assert!((a.base[0] + 37.3 - b.base[0]).abs() < 1e-9);
            assert_eq!(a.parent_base_id, b.parent_base_id);
        }
    }

    /// Two tips over the same node: the second branches off the first's
    /// pillar, or stands on the free node next to it when it is higher
    /// than supports with a node of their own. One too low to branch takes
    /// a free node either way.
    #[test]
    fn supports_take_free_nodes() {
        let m = cuboid(Vec3::new(-10.0, -10.0, 40.0), Vec3::new(10.0, 10.0, 42.0));
        let bvh = Bvh::build(&m);
        let place = |z: f64, own: Option<f64>| {
            let s = SupportPreset::Medium.settings();
            let mut supports: Vec<ParametricSupport> =
                [([0.0, 0.0, 40.0], "a"), ([1.8, 0.5, z], "b")]
                    .into_iter()
                    .map(|(tip, id)| {
                        let mut s = support_at(tip, [0.0, 0.0, -1.0], None, s.clone(), &m, &bvh);
                        s.base = [tip[0], tip[1], 0.0];
                        s.id = id.into();
                        s
                    })
                    .collect();
            let r = stand_on_grid(
                &mut supports,
                &bvh,
                &BuildOptions::default(),
                &GridOptions {
                    pitch_mm: 5.0,
                    origin: [0.0, 0.0],
                    own_node_above_mm: own,
                },
                35.0,
                None,
                &ParentingOptions::default(),
            );
            (r.pillars, r.branches, r.alone, supports[1].base)
        };
        let (pillars, branches, alone, _) = place(40.0, None);
        assert_eq!((pillars, branches, alone), (1, 1, 0));
        let (pillars, branches, alone, base) = place(40.0, Some(30.0));
        assert_eq!((pillars, branches, alone, base), (2, 0, 0, [5.0, 0.0, 0.0]));
        let (pillars, branches, alone, _) = place(40.0, Some(50.0));
        assert_eq!((pillars, branches, alone), (1, 1, 0));
    }

    /// A tip high under a roof, a block below it in the way: leaning
    /// straight past the block's top edge puts the foot far out; bent, the
    /// shaft runs out at 45° and drops straight down just past the block,
    /// its foot clear of it, so the raft stays close around the model.
    #[test]
    fn a_far_leaning_support_bends_down_beside_the_model() {
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 45.0), Vec3::new(10.0, 10.0, 47.0));
        m.append(&cuboid(
            Vec3::new(-8.0, -8.0, 0.0),
            Vec3::new(8.0, 8.0, 25.0),
        ));
        let bvh = Bvh::build(&m);
        let settings = SupportPreset::Medium.settings();
        let down = support_at([0.0, 0.0, 45.0], [0.0, 0.0, -1.0], None, settings, &m, &bvh);
        let mut leaning = crate::place::route_to_plate(&down, &bvh, 35.0, None).expect("a lean");
        leaning.id = "s".into();
        let out = |s: &ParametricSupport| s.base[0].hypot(s.base[1]);
        let before = out(&leaning);
        assert!(
            before > FAR_LEAN_MM + 3.0 && !leaning.base_on_model,
            "{before} {leaning:?}"
        );
        let mut supports = vec![leaning];
        let options = BuildOptions::default();
        let r = stand_on_grid(
            &mut supports,
            &bvh,
            &options,
            &GridOptions {
                pitch_mm: 5.0,
                origin: [0.0, 0.0],
                own_node_above_mm: None,
            },
            35.0,
            None,
            &ParentingOptions::default(),
        );
        assert_eq!(r.bent, 1, "{r:?}");
        let s = &supports[0];
        let after = out(s);
        // Past the block's side (8 mm) by the foot disc's 4.5 mm and its
        // margin, well inside the lean.
        assert!(
            after > 12.5 && after < 14.5 && after + 3.0 < before,
            "{after} vs {before}"
        );
        assert!(!s.base_on_model && s.base[2] == 0.0, "{s:?}");
        assert!(support_fits(s, &bvh, None));
        // The builder bends the shaft where it was found room, below the
        // tip join by as much as it runs out.
        let a = crate::support_axis(s, &options);
        assert!((a.base_join.x - s.base[0]).abs() < 1e-9, "{a:?}");
        let run = (a.tip_join - a.base_join).length();
        assert!(
            ((a.tip_join.z - a.base_join.z) - run * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6
        );
        assert!(a.base_join.z > 25.0, "{a:?}");
    }
}
