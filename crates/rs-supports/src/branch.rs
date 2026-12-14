//! Supports standing on other supports: branches placed by hand,
//! auto-parenting (short supports branch off taller neighbours, with an
//! optional second link for stability) and renaming ids in a batch.
//!
//! A branch is a support whose base sits on another support's shaft
//! (`base_on_model` with `parent_base_id`). Its shaft drops straight down from the tip join to a kink, and its foot
//! runs from there to the parent at 45° (`base_normal` along the foot,
//! the foot's length stored as the branch's own `base_tip.length`); the
//! builder draws exactly that.

use std::collections::{HashMap, HashSet};

use rs_mesh::{Bvh, Vec3};
use rs_scene::{ParametricSupport, SupportKind, SupportSettings};

use crate::bracing::brace_between;
use crate::build::{BuildOptions, SupportAxis, SupportBuilder, support_axis};
use crate::place::{blend_down, clear_rod, tip_settings};

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn a(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn flat(p: Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

/// Lowest point of a parent's shaft a branch may land on: above the base
/// join, mm.
const ABOVE_BASE_JOIN: f64 = 0.5;

/// Shortest vertical piece a branch keeps under its tip join, mm.
const MIN_DROP: f64 = 0.2;

/// Where a branch from tip join `join` meets `axis` (`base`) and where
/// its vertical shaft turns into the foot (`kink`, under the join): the
/// shaft drops `drop`, then the foot runs at 45° — so the parent is met at
/// `z = join.z − drop − horizontal distance`, clamped to its shaft. With
/// `steep_only`, `None` when that is below the shaft (the foot would be
/// flatter than 45°); otherwise the foot then gets as steep as the room
/// under the join allows. `None` when the shaft is not below the join.
pub(crate) fn attach(
    join: Vec3,
    axis: &SupportAxis,
    drop: f64,
    steep_only: bool,
) -> Option<(Vec3, Vec3)> {
    attach_at(join, axis, drop, 1.0, steep_only)
}

/// [`attach`] with the foot falling `slope` mm per mm across (1 is 45°).
pub(crate) fn attach_at(
    join: Vec3,
    axis: &SupportAxis,
    drop: f64,
    slope: f64,
    steep_only: bool,
) -> Option<(Vec3, Vec3)> {
    let lo = axis.base_join.z.min(axis.tip_join.z) + ABOVE_BASE_JOIN;
    let hi = axis.tip_join.z.max(axis.base_join.z);
    if lo > hi {
        return None;
    }
    // Fixed point for slanted shafts (one step for vertical ones).
    let mut z = join.z - drop;
    for _ in 0..4 {
        let p = axis.point_at_z(z.clamp(lo, hi))?;
        z = join.z - drop - slope * (flat(join) - flat(p)).length();
    }
    if steep_only && z < lo - 1e-9 {
        return None;
    }
    let base = axis.point_at_z(z.clamp(lo, hi))?;
    let d = slope * (flat(join) - flat(base)).length();
    let mut kink_z = join.z - drop.max(MIN_DROP);
    if kink_z < base.z + d {
        kink_z = (join.z - MIN_DROP).min(base.z + d);
    }
    if kink_z <= base.z + 0.05 {
        return None;
    }
    Some((base, Vec3::new(join.x, join.y, kink_z)))
}

pub(crate) fn make_branch(
    tip: Vec3,
    tip_normal: Vec3,
    object_id: Option<String>,
    mut settings: SupportSettings,
    (base, kink): (Vec3, Vec3),
    parent: &ParametricSupport,
) -> ParametricSupport {
    let foot = kink - base;
    if let Some(bt) = settings.base_tip.as_mut() {
        bt.length = foot.length();
    }
    let n = foot.normalized();
    ParametricSupport {
        object_id_tip: object_id,
        object_id_base: parent.object_id_tip.clone(),
        tip: a(tip),
        tip_normal: a(tip_normal),
        base: a(base),
        base_normal: a(n),
        base_on_model: true,
        parent_base_id: Some(parent.id.clone()),
        settings: Some(settings),
        ..Default::default()
    }
}

/// A support whose base stands on `parent`'s shaft (support → support,
/// ⌥-click): the tip leans along the surface normal as
/// [`crate::support_at`]'s does, the shaft drops 2 mm, then a 45° foot
/// runs to the parent, meeting it no higher than its tip join and no
/// lower than just above its base join (steeper or flatter there).
/// `options` gives the parent's shapes if it has no settings of its own;
/// the branch's settings must have a `base_tip` (the presets do), whose
/// length is set to the foot's. `None` when the parent's shaft is not
/// below the new tip join. The returned support has an empty `id`; it
/// does not check the model for collisions.
pub fn support_on_support(
    tip: [f64; 3],
    tip_normal: [f64; 3],
    object_id: Option<String>,
    settings: SupportSettings,
    parent: &ParametricSupport,
    options: &BuildOptions,
) -> Option<ParametricSupport> {
    let t = v(tip);
    let n0 = v(tip_normal).normalized();
    let ts = tip_settings(&settings);
    let join = t + blend_down(n0, ts.angle) * ts.length;
    let axis = support_axis(parent, options);
    let at = attach(
        join,
        &axis,
        ParentingOptions::default().min_vertical_mm,
        false,
    )?;
    Some(make_branch(t, n0, object_id, settings, at, parent))
}

/// How [`auto_parent`] merges supports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParentingOptions {
    /// Farthest a parent's shaft may be from a branch's tip join,
    /// horizontally, mm (default 10).
    pub max_horizontal_mm: f64,
    /// Straight drop a branch keeps below its tip join before its 45°
    /// foot runs to the parent, mm: the shortest tried first, then longer
    /// ones 1 mm apart up to `max_vertical_mm` if the model is in the way
    /// (default 2 … 5).
    pub min_vertical_mm: f64,
    pub max_vertical_mm: f64,
    /// Also link each branch to a second neighbour at least 45° around
    /// from the first, by a brace.
    pub second_parent: bool,
    /// Most branches and second-parent links one support carries
    /// (default 3).
    pub max_children: usize,
    /// A parent's shaft thickens by this much per child, % …
    pub growth_per_child_pct: f64,
    /// … up to this much in all, % (default 10 / 30).
    pub max_growth_pct: f64,
    /// Clearance kept from the model around new shafts, mm (at least
    /// 0.3).
    pub safe_distance_mm: f64,
    /// Grow trees: a support carrying branches may itself become a branch
    /// of a neighbour, below its own branches, level on level; each
    /// support then thickens by the pipe rule (its shaft's cross-section
    /// is its own plus that of everything standing on it), up to
    /// [`TRUNK_MAX_MM`], instead of by `growth_per_child_pct`.
    pub tree: bool,
}

/// Thickest shaft a tree's trunk grows to, mm: the Heavy preset's.
pub const TRUNK_MAX_MM: f64 = 3.0;

/// Room a trunk keeps between the lowest branch landing on it and the kink
/// where it turns toward its own parent, mm.
const TRUNK_CLEAR_MM: f64 = 0.5;

impl Default for ParentingOptions {
    fn default() -> Self {
        Self {
            max_horizontal_mm: 10.0,
            min_vertical_mm: 2.0,
            max_vertical_mm: 5.0,
            second_parent: true,
            max_children: 3,
            growth_per_child_pct: 10.0,
            max_growth_pct: 30.0,
            safe_distance_mm: 0.3,
            tree: false,
        }
    }
}

/// Distance from a branch's tip join to a candidate parent:
/// horizontally, to the nearest of its tip join, base join and their
/// midpoint.
fn reach(join: Vec3, parent: &SupportAxis) -> f64 {
    let mid = (parent.tip_join + parent.base_join) * 0.5;
    [parent.tip_join, parent.base_join, mid]
        .into_iter()
        .map(|q| (flat(join) - flat(q)).length())
        .fold(f64::INFINITY, f64::min)
}

/// Parenting clusters: supports (in order) join the first
/// cluster with room (`MAX_IN_CLUSTER`) whose centre — the running mean of
/// its tip joins — is within `CLUSTER_RADIUS_MM`, else start one; clusters
/// of fewer than three then join the nearest cluster if its centre is
/// within 1.5 × that radius. Each cluster is returned ordered by distance
/// from its centre, nearest first.
fn clusters(axes: &[SupportAxis], eligible: &[bool]) -> Vec<Vec<usize>> {
    struct Cluster {
        members: Vec<usize>,
        center: Vec3,
    }
    impl Cluster {
        fn add(&mut self, i: usize, p: Vec3) {
            self.members.push(i);
            let n = self.members.len() as f64;
            self.center = (self.center * (n - 1.0) + p) / n;
        }
    }
    let mut cs: Vec<Cluster> = Vec::new();
    for i in (0..axes.len()).filter(|&i| eligible[i]) {
        let p = axes[i].tip_join;
        match cs.iter_mut().find(|c| {
            c.members.len() < MAX_IN_CLUSTER && (c.center - p).length() < CLUSTER_RADIUS_MM
        }) {
            Some(c) => c.add(i, p),
            None => cs.push(Cluster {
                members: vec![i],
                center: p,
            }),
        }
    }
    for k in 0..cs.len() {
        if cs[k].members.is_empty() || cs[k].members.len() >= 3 {
            continue;
        }
        let near = (0..cs.len())
            .filter(|&j| j != k && !cs[j].members.is_empty())
            .min_by(|&a, &b| {
                let d = |j: usize| (cs[j].center - cs[k].center).length();
                d(a).total_cmp(&d(b))
            });
        if let Some(j) = near
            && (cs[j].center - cs[k].center).length() < CLUSTER_RADIUS_MM * 1.5
        {
            for i in std::mem::take(&mut cs[k].members) {
                cs[j].add(i, axes[i].tip_join);
            }
        }
    }
    cs.into_iter()
        .filter(|c| !c.members.is_empty())
        .map(|c| {
            let mut m = c.members;
            m.sort_by(|&a, &b| {
                (axes[a].tip_join - c.center)
                    .length()
                    .total_cmp(&(axes[b].tip_join - c.center).length())
                    .then(a.cmp(&b))
            });
            m
        })
        .collect()
}

/// Most supports in one parenting cluster.
const MAX_IN_CLUSTER: usize = 13;
/// Farthest a support's tip join may be from its cluster's centre, mm.
const CLUSTER_RADIUS_MM: f64 = 15.0;

/// What [`auto_parent`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParentingReport {
    /// Supports that now stand on a neighbour.
    pub branched: usize,
    /// Second-parent braces added.
    pub second_links: usize,
    /// Parents made thicker for their children.
    pub grown: usize,
    /// Supports carrying branches that became branches themselves (trees).
    pub trunks_joined: usize,
}

/// Turns supports into trees, in place: supports
/// are grouped into clusters (see [`clusters`]) and taken nearest the
/// cluster centre first; each becomes a branch of the first support in
/// that same order that is within `max_horizontal_mm`, carries fewer than
/// `max_children`, and whose shaft its own can reach — dropping
/// `min_vertical_mm` (or up to `max_vertical_mm`) and then at 45°, clear
/// of the model. Parents never become branches and branches never become
/// parents, unless `tree` is set (see [`ParentingOptions::tree`]); minis,
/// supports on the model, branches and braces are left as they are. With `second_parent`, each new branch also gets a brace (kind
/// `SecondParent`) from just above its kink, at 45° down, to the first
/// support in the order with no children yet, at least 45° around from the
/// first parent (appended to `supports`, ids from `new_id`). Parents then thicken per child unless that would touch the
/// model. Supports need unique, non-empty ids (empty ones are skipped).
pub fn auto_parent(
    supports: &mut Vec<ParametricSupport>,
    bvh: &Bvh,
    options: &BuildOptions,
    opts: &ParentingOptions,
    new_id: &mut dyn FnMut() -> String,
) -> ParentingReport {
    let mut report = ParentingReport::default();
    let axes: Vec<SupportAxis> = {
        let b = SupportBuilder::new(supports, options);
        (0..supports.len()).filter_map(|i| b.axis(i)).collect()
    };
    let eligible: Vec<bool> = supports
        .iter()
        .map(|s| {
            !s.id.is_empty()
                && !s.mini
                && !s.base_on_model
                && s.parent_base_id.is_none()
                && s.parent_tip_id.is_none()
        })
        .collect();
    let clusters = clusters(&axes, &eligible);
    let safe = opts.safe_distance_mm.max(0.3);
    let mut is_child = vec![false; supports.len()];
    let mut children = vec![0usize; supports.len()];
    let mut branches: Vec<Branch> = Vec::new();
    // (child, second parent, from, to)
    let mut links: Vec<(usize, usize, Vec3, Vec3)> = Vec::new();
    let drops: Vec<f64> = {
        let (lo, hi) = (opts.min_vertical_mm.max(MIN_DROP), opts.max_vertical_mm);
        let mut d = vec![lo];
        while d[d.len() - 1] + 1.0 <= hi + 1e-9 {
            d.push(d[d.len() - 1] + 1.0);
        }
        d
    };
    let max_d = crate::BracingOptions::default().max_diameter_mm;
    // Within each cluster, supports nearest its centre go
    // first, both as children and as candidate parents, and a child takes
    // the first candidate that works.
    for order in &clusters {
        for &c in order {
            if children[c] > 0 || is_child[c] {
                continue;
            }
            let join = axes[c].tip_join;
            let radius = axes[c].shaft_diameter_top / 2.0 + safe;
            let mut found: Option<(usize, (Vec3, Vec3))> = None;
            for &p in order {
                if p == c
                    || is_child[p]
                    || children[p] >= opts.max_children
                    || reach(join, &axes[p]) > opts.max_horizontal_mm
                {
                    continue;
                }
                for &drop in &drops {
                    let Some((at, kink)) = attach(join, &axes[p], drop, true) else {
                        break;
                    };
                    if (flat(join) - flat(at)).length() > opts.max_horizontal_mm
                        || at.z < axes[p].base_join.z + 1.0
                    {
                        break;
                    }
                    if clear_rod(bvh, join, kink, radius) && clear_rod(bvh, kink, at, radius) {
                        found = Some((p, (at, kink)));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            let Some((p1, (at, kink))) = found else {
                continue;
            };
            is_child[c] = true;
            children[p1] += 1;
            branches.push((c, p1, (at, kink)));
            if !opts.second_parent {
                continue;
            }
            // A second link, from just above the kink at 45° down, to the
            // first support in the same order that has no children yet and
            // lies at least 45° around from the first parent.
            let from = kink + Vec3::Z * (0.5f64).min((join.z - kink.z) / 2.0);
            let first = flat(at) - flat(join);
            for &p in order {
                if p == c || p == p1 || is_child[p] || children[p] > 0 {
                    continue;
                }
                let to = flat(axes[p].base) - flat(join);
                if to.length() > opts.max_horizontal_mm
                    || first.length() < 1e-9
                    || to.length() < 1e-9
                    || first.normalized().dot(to.normalized()) > std::f64::consts::FRAC_1_SQRT_2
                {
                    continue;
                }
                let Some((end, _)) = attach(from, &axes[p], 0.0, true) else {
                    continue;
                };
                if (flat(from) - flat(end)).length() >= opts.max_horizontal_mm
                    || !clear_rod(bvh, from, end, max_d / 2.0 + safe)
                {
                    continue;
                }
                children[p] += 1;
                links.push((c, p, from, end));
                break;
            }
        }
    }
    if opts.tree {
        report.trunks_joined = join_trunks(
            &axes,
            &eligible,
            bvh,
            opts,
            safe,
            &mut is_child,
            &mut children,
            &mut branches,
            &links,
        );
    }
    for &(c, p, at) in &branches {
        let parent = supports[p].clone();
        let s = &supports[c];
        let settings = s
            .settings
            .clone()
            .unwrap_or_else(|| options.fallback.clone());
        let mut b = make_branch(
            v(s.tip),
            v(s.tip_normal),
            s.object_id_tip.clone(),
            settings,
            at,
            &parent,
        );
        b.id = s.id.clone();
        b.kind = s.kind;
        b.extra = s.extra.clone();
        b.need = s.need;
        supports[c] = b;
        report.branched += 1;
    }
    let braces: Vec<ParametricSupport> = links
        .iter()
        .map(|&(c, p2, from, end)| {
            let mut brace = brace_between(
                &supports[c],
                from,
                &supports[p2],
                end,
                &options.fallback,
                max_d,
            );
            brace.kind = SupportKind::SecondParent;
            brace.id = new_id();
            brace
        })
        .collect();
    report.second_links = braces.len();
    supports.extend(braces);

    // Parents grow with their children: in trees by the pipe rule, each
    // shaft's cross-section its own plus all standing on it (braces left
    // out), else by a share per child.
    let width = |i: usize| {
        axes[i]
            .shaft_diameter_top
            .max(axes[i].shaft_diameter_bottom)
    };
    let mut carried = vec![0.0; axes.len()];
    if opts.tree {
        let parent: HashMap<usize, usize> = branches.iter().map(|&(c, p, _)| (c, p)).collect();
        for &(c, _, _) in &branches {
            let mut at = c;
            while let Some(&p) = parent.get(&at) {
                carried[p] += width(c).powi(2);
                at = p;
            }
        }
    }
    for p in 0..axes.len() {
        if children[p] == 0 {
            continue;
        }
        let d = width(p);
        let ks: Vec<f64> = if opts.tree {
            let k = ((d * d + carried[p]).sqrt() / d).min(TRUNK_MAX_MM / d);
            // Where the model leaves no room, half as much.
            vec![k, (1.0 + k) / 2.0]
        } else {
            let pct = (opts.growth_per_child_pct * children[p] as f64).min(opts.max_growth_pct);
            vec![1.0 + pct / 100.0]
        };
        let ax = &axes[p];
        let Some(k) = ks
            .into_iter()
            .filter(|&k| k > 1.0 + 1e-9)
            .find(|&k| clear_rod(bvh, ax.tip_join, ax.base_join, d * k / 2.0 + safe))
        else {
            continue;
        };
        let s = &mut supports[p];
        let mut settings = s
            .settings
            .clone()
            .unwrap_or_else(|| options.fallback.clone());
        if let Some(t) = settings.tip.as_mut() {
            t.diameter *= k;
        }
        if let Some(b) = settings.base.as_mut() {
            b.join_diameter *= k;
        }
        s.settings = Some(settings);
        report.grown += 1;
    }
    report
}

/// A branch from tip join to a kink and on to its parent:
/// (child, parent, (where it lands, kink)).
type Branch = (usize, usize, (Vec3, Vec3));

/// Trees (see [`ParentingOptions::tree`]): free-standing supports that
/// carry branches, lowest first, become branches of the nearest support
/// they can reach with their kink below every landing on them, level on
/// level until none can. A support only stops taking branches once it is
/// one, so its kink is always below them. Returns how many joined.
#[allow(clippy::too_many_arguments)]
fn join_trunks(
    axes: &[SupportAxis],
    eligible: &[bool],
    bvh: &Bvh,
    opts: &ParentingOptions,
    safe: f64,
    is_child: &mut [bool],
    children: &mut [usize],
    branches: &mut Vec<Branch>,
    links: &[(usize, usize, Vec3, Vec3)],
) -> usize {
    let mut lowest = vec![f64::INFINITY; axes.len()];
    for &(_, p, (at, _)) in branches.iter() {
        lowest[p] = lowest[p].min(at.z);
    }
    for &(_, p, _, end) in links {
        lowest[p] = lowest[p].min(end.z);
    }
    let mut joined = 0;
    loop {
        let mut trunks: Vec<usize> = (0..axes.len())
            .filter(|&p| children[p] > 0 && !is_child[p] && eligible[p])
            .collect();
        trunks.sort_by(|&a, &b| {
            axes[a]
                .tip_join
                .z
                .total_cmp(&axes[b].tip_join.z)
                .then(a.cmp(&b))
        });
        let mut more = false;
        for p in trunks {
            let ax = &axes[p];
            let join = ax.tip_join;
            // Its branches stand on a straight shaft, which as a branch it
            // keeps down to its kink.
            if (flat(join) - flat(ax.base_join)).length() > 0.05 {
                continue;
            }
            let below = lowest[p] - TRUNK_CLEAR_MM;
            let drop = (join.z - below).max(MIN_DROP);
            let radius = ax.shaft_diameter_top.max(ax.shaft_diameter_bottom) / 2.0 + safe;
            let mut near: Vec<(f64, usize)> = (0..axes.len())
                .filter(|&q| {
                    q != p && eligible[q] && !is_child[q] && children[q] < opts.max_children
                })
                .map(|q| (reach(join, &axes[q]), q))
                .filter(|&(r, _)| r <= opts.max_horizontal_mm)
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for (_, q) in near {
                let Some((at, kink)) = attach(join, &axes[q], drop, true) else {
                    continue;
                };
                if kink.z > below + 1e-9
                    || (flat(join) - flat(at)).length() > opts.max_horizontal_mm
                    || at.z < axes[q].base_join.z + 1.0
                    || !clear_rod(bvh, kink, at, radius)
                {
                    continue;
                }
                is_child[p] = true;
                children[q] += 1;
                lowest[q] = lowest[q].min(at.z);
                branches.push((p, q, (at, kink)));
                joined += 1;
                more = true;
                break;
            }
        }
        if !more {
            return joined;
        }
    }
}

/// Give every support in `supports` a new id from `new_id`, rewriting
/// parent links between them (links to supports outside the batch are
/// kept). Use it when adding a batch whose supports refer to each other,
/// such as [`crate::auto_supports`] with parenting.
pub fn assign_ids(supports: &mut [ParametricSupport], mut new_id: impl FnMut() -> String) {
    let mut map: HashMap<String, String> = HashMap::new();
    let mut seen = HashSet::new();
    for s in supports.iter_mut() {
        let id = new_id();
        if !s.id.is_empty() && seen.insert(s.id.clone()) {
            map.insert(std::mem::take(&mut s.id), id.clone());
        }
        s.id = id;
    }
    for s in supports.iter_mut() {
        for p in [&mut s.parent_tip_id, &mut s.parent_base_id] {
            if let Some(new) = p.as_ref().and_then(|old| map.get(old)) {
                *p = Some(new.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SupportPreset, support_at};
    use rs_mesh::{Mesh, cuboid};

    fn closed(m: &Mesh) {
        let r = rs_mesh::analyze(m);
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0),
            "{r:?}"
        );
    }

    #[test]
    fn branch_lands_on_parent_shaft() {
        // A slab 20 mm up; a parent under one end, a branch 4 mm away.
        let m = cuboid(Vec3::new(-10.0, -10.0, 20.0), Vec3::new(10.0, 10.0, 22.0));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let mut parent = support_at(
            [0.0, 0.0, 20.0],
            [0.0, 0.0, -1.0],
            None,
            s.clone(),
            &m,
            &bvh,
        );
        parent.id = "p".into();
        let o = BuildOptions::default();
        let b = support_on_support(
            [4.0, 0.0, 20.0],
            [0.0, 0.0, -1.0],
            None,
            s.clone(),
            &parent,
            &o,
        )
        .unwrap();
        assert_eq!(b.parent_base_id.as_deref(), Some("p"));
        assert!(b.base_on_model);
        // Tip join at z 17, 4 mm from the shaft: drops 2 mm, then 45° to
        // 17 − 2 − 4 = 11 on it.
        assert!(
            (b.base[0]).abs() < 1e-9 && (b.base[2] - 11.0).abs() < 1e-6,
            "{b:?}"
        );
        // The foot runs 45° up toward the branch to under its tip join.
        assert!((b.base_normal[0] - b.base_normal[2]).abs() < 1e-9);
        let foot = b
            .settings
            .as_ref()
            .unwrap()
            .base_tip
            .as_ref()
            .unwrap()
            .length;
        assert!((foot - 4.0 * 2f64.sqrt()).abs() < 1e-9);
        let mut b = b;
        b.id = "b".into();
        let all = [parent.clone(), b];
        let builder = SupportBuilder::new(&all, &o);
        assert!(builder.notes.is_empty(), "{:?}", builder.notes);
        closed(&builder.support_mesh(1));
        // A parent whose shaft is above the new join cannot hold it.
        assert!(
            support_on_support([4.0, 0.0, 2.0], [0.0, 0.0, -1.0], None, s, &parent, &o).is_none()
        );
    }

    #[test]
    fn a_support_carries_at_most_three_branches() {
        // Nine pads at one height, one in the middle of a ring of eight,
        // all one cluster: the first support in its order would take more
        // than three branches, but carries only three.
        let mut m = cuboid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(1.0, 1.0, 20.5));
        let ring: Vec<(f64, f64)> = (0..8)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
                (5.0 * a.cos(), 5.0 * a.sin())
            })
            .collect();
        for &(x, y) in &ring {
            m.append(&cuboid(
                Vec3::new(x - 0.5, y - 0.5, 20.0),
                Vec3::new(x + 0.5, y + 0.5, 20.5),
            ));
        }
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Light.settings();
        let mut supports = vec![support_at(
            [0.0, 0.0, 20.0],
            [0.0, 0.0, -1.0],
            None,
            s.clone(),
            &m,
            &bvh,
        )];
        supports[0].id = "post".into();
        for (k, &(x, y)) in ring.iter().enumerate() {
            let mut sp = support_at([x, y, 20.0], [0.0, 0.0, -1.0], None, s.clone(), &m, &bvh);
            sp.id = format!("low{k}");
            supports.push(sp);
        }
        let o = BuildOptions {
            fallback: s,
            ..Default::default()
        };
        let opts = ParentingOptions {
            second_parent: false,
            ..Default::default()
        };
        let most_children = |supports: &[ParametricSupport]| {
            let mut n: HashMap<&str, usize> = HashMap::new();
            for s in supports {
                for p in [&s.parent_base_id, &s.parent_tip_id].into_iter().flatten() {
                    *n.entry(p.as_str()).or_default() += 1;
                }
            }
            n.into_values().max().unwrap_or(0)
        };
        let fresh = supports.clone();
        let r = auto_parent(&mut supports, &bvh, &o, &opts, &mut || "x".into());
        assert!(r.branched >= 3, "{r:?}");
        assert_eq!(most_children(&supports), 3, "{r:?}");
        // Without the cap the first support in the cluster's order takes
        // more.
        let mut uncapped = fresh;
        let opts = ParentingOptions {
            max_children: usize::MAX,
            ..opts
        };
        auto_parent(&mut uncapped, &bvh, &o, &opts, &mut || "x".into());
        assert!(most_children(&uncapped) > 3);
    }

    #[test]
    fn auto_parenting_makes_trees() {
        // A tall slab and a lower ledge beside it, four supports under
        // each.
        let mut m = cuboid(Vec3::new(0.0, 0.0, 30.0), Vec3::new(4.0, 20.0, 32.0));
        m.append(&cuboid(
            Vec3::new(4.5, 0.0, 15.0),
            Vec3::new(7.5, 20.0, 16.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Light.settings();
        let mut supports = Vec::new();
        for (k, &(x, z)) in [(2.0, 30.0), (5.5, 15.0)].iter().enumerate() {
            for j in 0..4 {
                let y = 2.0 + 5.0 * f64::from(j);
                let mut sp = support_at([x, y, z], [0.0, 0.0, -1.0], None, s.clone(), &m, &bvh);
                sp.id = format!("s{k}{j}");
                supports.push(sp);
            }
        }
        let o = BuildOptions {
            fallback: s.clone(),
            ..Default::default()
        };
        let mut n = 0;
        let r = auto_parent(
            &mut supports,
            &bvh,
            &o,
            &ParentingOptions::default(),
            &mut || {
                n += 1;
                format!("x{n}")
            },
        );
        // Clusters go by 3-D distance, so each row is its own cluster
        // and becomes a tree around the support nearest its centre (the
        // third of four, by index order on the tie); the outer ends link
        // back by a second parent.
        let parent_of = |id: &str| {
            supports
                .iter()
                .find(|s| s.id == id)
                .and_then(|s| s.parent_base_id.clone())
        };
        for row in ["s0", "s1"] {
            assert_eq!(parent_of(&format!("{row}1")), Some(format!("{row}2")));
            assert_eq!(parent_of(&format!("{row}3")), Some(format!("{row}2")));
            assert_eq!(parent_of(&format!("{row}2")), None);
            assert_eq!(parent_of(&format!("{row}0")), None);
        }
        assert_eq!(r.branched, 4, "{r:?}");
        assert_eq!(r.second_links, 2, "{r:?}");
        for row in ["s02", "s12"] {
            let s = supports.iter().find(|s| s.id == row).unwrap();
            // Grown by 10 % per child.
            let d = s.settings.as_ref().unwrap().tip.as_ref().unwrap().diameter;
            assert!(d > 1.0 && d <= 1.3 + 1e-9, "{d}");
        }
        let b = SupportBuilder::new(&supports, &o);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        for i in 0..supports.len() {
            closed(&b.support_mesh(i));
        }
        // Renaming keeps the links.
        let mut k = 100;
        assign_ids(&mut supports, || {
            k += 1;
            format!("n{k}")
        });
        let ids: HashSet<&str> = supports.iter().map(|s| s.id.as_str()).collect();
        for s in &supports {
            for p in [&s.parent_tip_id, &s.parent_base_id].into_iter().flatten() {
                assert!(ids.contains(p.as_str()), "{p}");
            }
        }
    }

    #[test]
    fn trees_grow_branches_on_branches() {
        // The slab and ledge of `auto_parenting_makes_trees`, 20 mm
        // higher: the ledge's tree then stands on the slab's.
        let mut m = cuboid(Vec3::new(0.0, 0.0, 50.0), Vec3::new(4.0, 20.0, 52.0));
        m.append(&cuboid(
            Vec3::new(4.5, 0.0, 35.0),
            Vec3::new(7.5, 20.0, 36.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Light.settings();
        let mut supports = Vec::new();
        for (k, &(x, z)) in [(2.0, 50.0), (5.5, 35.0)].iter().enumerate() {
            for j in 0..4 {
                let y = 2.0 + 5.0 * f64::from(j);
                let mut sp = support_at([x, y, z], [0.0, 0.0, -1.0], None, s.clone(), &m, &bvh);
                sp.id = format!("s{k}{j}");
                supports.push(sp);
            }
        }
        let o = BuildOptions {
            fallback: s.clone(),
            ..Default::default()
        };
        let mut n = 0;
        let r = auto_parent(
            &mut supports,
            &bvh,
            &o,
            &ParentingOptions {
                tree: true,
                ..Default::default()
            },
            &mut || {
                n += 1;
                format!("x{n}")
            },
        );
        let get = |id: &str| supports.iter().find(|s| s.id == id).unwrap();
        let parent_of = |id: &str| get(id).parent_base_id.clone();
        assert!(r.trunks_joined >= 1, "{r:?}");
        assert_eq!(parent_of("s11").as_deref(), Some("s12"));
        assert_eq!(parent_of("s12").as_deref(), Some("s02"));
        // The ledge's trunk turns toward the slab's below every branch on it.
        let t = get("s12");
        let len = t
            .settings
            .as_ref()
            .unwrap()
            .base_tip
            .as_ref()
            .unwrap()
            .length;
        let kink_z = t.base[2] + t.base_normal[2] * len;
        for c in supports
            .iter()
            .filter(|c| c.parent_base_id.as_deref() == Some("s12"))
        {
            assert!(
                c.base[2] > kink_z,
                "{} lands at {} under the kink {kink_z}",
                c.id,
                c.base[2]
            );
        }
        // Pipe rule: the slab's trunk carries the most, up to the Heavy
        // preset's shaft.
        let d = |id: &str| {
            get(id)
                .settings
                .as_ref()
                .unwrap()
                .tip
                .as_ref()
                .unwrap()
                .diameter
        };
        let own = s.tip.as_ref().unwrap().diameter;
        assert!(
            d("s02") > d("s12") && d("s12") > own,
            "{} {} {own}",
            d("s02"),
            d("s12")
        );
        assert!(d("s02") <= TRUNK_MAX_MM + 1e-9);
        let b = SupportBuilder::new(&supports, &o);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        for i in 0..supports.len() {
            closed(&b.support_mesh(i));
        }
    }
}
