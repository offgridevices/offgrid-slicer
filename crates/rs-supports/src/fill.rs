//! Supports spread over an area: the support grid (one support per node
//! of a regular XY lattice under the model) and painted / projected areas
//! (a set of model triangles filled at a spacing, and the support brush).

use std::collections::HashMap;

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::layers::{Candidate, SpatialHash, normal_of};
use crate::place::{blend_down, clear_cone, place_tip, support_fits, tip_settings};
use crate::preset::support_at;

/// Support grid settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportGridOptions {
    /// Distance between grid nodes, mm (default 5, allowed 1–15).
    pub gap_mm: f64,
    /// Undersides flatter than this (degrees from horizontal) get a
    /// support; steeper ones hold themselves. The default is the
    /// printer profile's overhang angle, 45 when unset.
    pub overhang_angle_deg: f64,
    /// Undersides lower than this rest on the plate, mm.
    pub min_height_mm: f64,
}

impl Default for SupportGridOptions {
    fn default() -> Self {
        Self {
            gap_mm: 5.0,
            overhang_angle_deg: 45.0,
            min_height_mm: 1.0,
        }
    }
}

/// One support per node of an XY lattice under the model's footprint
/// (every multiple of `gap_mm` from the plate's origin, so the nodes are
/// those of the plate grid automatic supports snap to) where the model's lowest surface above the
/// node faces down: the tip on that surface (contact cone along its normal
/// if clear, else straight down), the base on the plate at the node, or on
/// the model if the model is in the way. World coordinates, plate z = 0;
/// supports in node order (X, then Y), with empty ids.
pub fn support_grid(
    model: &Mesh,
    bvh: &Bvh,
    object_id: Option<String>,
    settings: &SupportSettings,
    opts: &SupportGridOptions,
) -> Vec<ParametricSupport> {
    if model.triangles.is_empty() {
        return Vec::new();
    }
    let b = model.bounds();
    let gap = opts.gap_mm.max(0.1);
    let range = |lo: f64, hi: f64| (lo / gap).ceil() as i64..=(hi / gap).floor() as i64;
    let nodes: Vec<(f64, f64)> = range(b.min.x, b.max.x)
        .flat_map(|i| range(b.min.y, b.max.y).map(move |j| (i, j)))
        .map(|(i, j)| (i as f64 * gap, j as f64 * gap))
        .collect();
    let cos_flat = (90.0 - opts.overhang_angle_deg.clamp(0.0, 90.0))
        .to_radians()
        .sin();
    let tip = tip_settings(settings);
    let height = b.max.z - b.min.z + 2.0;
    nodes
        .par_iter()
        .filter_map(|&(x, y)| {
            let hit = bvh
                .ray_cast(Vec3::new(x, y, b.min.z - 1.0), Vec3::Z, height)
                .filter(|h| h.front_face && h.point.z >= opts.min_height_mm)?;
            let n = normal_of(model, hit.triangle);
            if -n.z < cos_flat - 1e-9 {
                return None;
            }
            let normal = if clear_cone(
                bvh,
                hit.point,
                blend_down(n, tip.angle),
                tip.length,
                tip.diameter / 2.0,
            ) {
                n
            } else {
                -Vec3::Z
            };
            let p = hit.point;
            let mut s = support_at(
                [p.x, p.y, p.z],
                [normal.x, normal.y, normal.z],
                object_id.clone(),
                settings.clone(),
                model,
                bvh,
            );
            // On the plate at the node if the shaft is clear there, else
            // where it was placed; none if neither is clear of the model.
            let placed = s.clone();
            if !s.base_on_model {
                s.base = [x, y, 0.0];
            }
            [s, placed].into_iter().find(|s| support_fits(s, bvh, None))
        })
        .collect()
}

/// How far above and below the straight line between two tips the model
/// surface is looked for, mm.
const INLINE_SEARCH_MM: f64 = 5.0;

/// Supports filling the line between two support tips `a` and `b` (inline
/// supports): one every
/// `spacing_mm` strictly between them, each on the downward-facing model
/// surface found straight above or below the line (points with none are
/// left out). Empty ids, in order from `a` to `b`.
pub fn inline_supports(
    model: &Mesh,
    bvh: &Bvh,
    a: [f64; 3],
    b: [f64; 3],
    object_id: Option<String>,
    settings: &SupportSettings,
    spacing_mm: f64,
) -> Vec<ParametricSupport> {
    let (a, b) = (Vec3::new(a[0], a[1], a[2]), Vec3::new(b[0], b[1], b[2]));
    let n = ((b - a).length() / spacing_mm.max(0.05)).round() as usize;
    let tip = tip_settings(settings);
    (1..n)
        .filter_map(|k| {
            let q = a.lerp(b, k as f64 / n as f64);
            let hit = bvh
                .ray_cast(
                    q - Vec3::Z * INLINE_SEARCH_MM,
                    Vec3::Z,
                    2.0 * INLINE_SEARCH_MM,
                )
                .filter(|h| h.front_face)?;
            let normal = normal_of(model, hit.triangle);
            if normal.z >= 0.0 {
                return None;
            }
            let normal = if clear_cone(
                bvh,
                hit.point,
                blend_down(normal, tip.angle),
                tip.length,
                tip.diameter / 2.0,
            ) {
                normal
            } else {
                -Vec3::Z
            };
            let p = hit.point;
            Some(support_at(
                [p.x, p.y, p.z],
                [normal.x, normal.y, normal.z],
                object_id.clone(),
                settings.clone(),
                model,
                bvh,
            ))
        })
        .collect()
}

/// How the inside of a painted area is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AreaPattern {
    /// Evenly spread: every point at least the spacing from the others,
    /// lowest first.
    #[default]
    Even,
    /// The crossings of an XY grid at the spacing.
    Grid,
    /// Rings at the spacing inside the outline, each sampled at the spacing.
    Concentric,
}

impl AreaPattern {
    pub const ALL: [Self; 3] = [Self::Even, Self::Grid, Self::Concentric];

    pub fn name(self) -> &'static str {
        match self {
            Self::Even => "Even",
            Self::Grid => "Grid",
            Self::Concentric => "Rings",
        }
    }
}

/// What a support placed over a painted area holds (the border, its island
/// part and the infill each get their own support preset and tag).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AreaRole {
    /// The row along the area's outline.
    Outline,
    /// An outline support near where the area starts printing, its lowest
    /// part (island supports).
    Start,
    /// Inside the outline.
    Inside,
}

impl AreaRole {
    pub const ALL: [Self; 3] = [Self::Outline, Self::Start, Self::Inside];

    pub fn name(self) -> &'static str {
        match self {
            Self::Outline => "Outline",
            Self::Start => "Where it starts",
            Self::Inside => "Inside",
        }
    }
}

/// The support shape each [`AreaRole`] gets.
#[derive(Debug, Clone, Copy)]
pub struct AreaStyles<'a> {
    pub outline: &'a SupportSettings,
    pub start: &'a SupportSettings,
    pub inside: &'a SupportSettings,
}

impl<'a> AreaStyles<'a> {
    /// One shape for every role.
    pub fn same(s: &'a SupportSettings) -> Self {
        Self {
            outline: s,
            start: s,
            inside: s,
        }
    }

    pub fn of(&self, role: AreaRole) -> &'a SupportSettings {
        match role {
            AreaRole::Outline => self.outline,
            AreaRole::Start => self.start,
            AreaRole::Inside => self.inside,
        }
    }
}

/// Painted / projected area settings (border, double border, island
/// influence, Z influence, infill).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaSupportOptions {
    /// Distance between the inside supports, mm. Painted areas use 2 mm
    /// for both the border and the infill; the support brush 1 mm.
    pub spacing_mm: f64,
    pub pattern: AreaPattern,
    /// Fill the inside; off leaves the outline row alone.
    pub inside: bool,
    /// Extra room between the outline row and the inside supports, mm.
    pub inside_gap_mm: f64,
    /// Put a row of supports along the outline.
    pub outline: bool,
    /// Distance between the outline supports, mm.
    pub outline_spacing_mm: f64,
    /// How far in from the edge the outline row runs, mm.
    pub outline_inset_mm: f64,
    /// A second outline row this much further in, mm.
    pub second_row_mm: Option<f64>,
    /// Spacing at the top of an area is the spacing times this; 1 keeps
    /// it the same all the way up (Z influence).
    pub height_spread: f64,
    /// Outline supports within this share (0–1) of an area's height
    /// above its lowest point get the [`AreaRole::Start`] shape; 0: none
    /// (island influence).
    pub start_share: f64,
    /// As [`crate::AutoSupportOptions::max_lean_deg`].
    pub max_lean_deg: Option<f64>,
    /// As [`crate::AutoSupportOptions::plate_mm`].
    pub plate_mm: Option<[f64; 2]>,
}

impl Default for AreaSupportOptions {
    fn default() -> Self {
        Self {
            spacing_mm: 2.0,
            pattern: AreaPattern::Even,
            inside: true,
            inside_gap_mm: 0.0,
            outline: true,
            outline_spacing_mm: 2.0,
            outline_inset_mm: 0.0,
            second_row_mm: None,
            height_spread: 1.0,
            start_share: 0.0,
            max_lean_deg: None,
            plate_mm: None,
        }
    }
}

/// Supports placed by [`area_supports`] (empty ids), and what did not fit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AreaSupportResult {
    pub supports: Vec<ParametricSupport>,
    /// What each of `supports` holds.
    pub roles: Vec<AreaRole>,
    /// Tip points left out: no room for the contact cone or a mini.
    pub dropped: Vec<[f64; 3]>,
    /// Painted triangles that do not face down (nothing can hold them
    /// from below), skipped.
    pub skipped_triangles: usize,
}

/// A point that may get a tip, with the share of its area's height it
/// stands at (0 at the area's lowest point, 1 at its highest).
#[derive(Clone, Copy)]
struct AreaPoint {
    c: Candidate,
    up: f64,
}

/// Supports over a painted region (`triangles`: indices into `model`'s
/// triangles, world coordinates). Each connected area gets a row along
/// its outline (or two, set in from the edge), then its inside from the
/// lowest point up in the chosen pattern; every point keeps its spacing
/// from the others, the spacing growing with height if asked. Each tip
/// gets its role's shape and the same fallbacks as automatic supports
/// (along the normal, straight down, tipped, mini, else dropped).
pub fn area_supports(
    model: &Mesh,
    bvh: &Bvh,
    triangles: &[u32],
    object_id: Option<String>,
    styles: &AreaStyles,
    opts: &AreaSupportOptions,
) -> AreaSupportResult {
    let spacing = opts.spacing_mm.max(0.05);
    let row_spacing = opts.outline_spacing_mm.max(0.05);
    let spread = opts.height_spread.max(1.0);
    let fine = spacing.min(row_spacing) / 3.0;
    let mut result = AreaSupportResult::default();
    let mut tris: Vec<u32> = triangles
        .iter()
        .copied()
        .filter(|&t| (t as usize) < model.triangles.len())
        .collect();
    tris.sort_unstable();
    tris.dedup();
    let before = tris.len();
    tris.retain(|&t| normal_of(model, t).z < 0.0);
    result.skipped_triangles = before - tris.len();
    let areas = Areas::new(model, &tris);
    let at = |t: u32, p: Vec3, n: Vec3| AreaPoint {
        c: Candidate::on_surface(p, n),
        up: areas.share(t, p.z),
    };

    // The edge: edges of exactly one painted triangle.
    let mut edges: HashMap<(u32, u32), (usize, u32)> = HashMap::new();
    for &t in &tris {
        let v = model.triangles[t as usize];
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_insert((0, t)).0 += 1;
        }
    }
    let mut border: Vec<((u32, u32), u32)> = edges
        .into_iter()
        .filter(|(_, (n, _))| *n == 1)
        .map(|(e, (_, t))| (e, t))
        .collect();
    border.sort_unstable();
    let mut edge_pts = Vec::new();
    for ((a, b), t) in border {
        let (pa, pb) = (model.vertex(a), model.vertex(b));
        let n = normal_of(model, t);
        let k = ((pb - pa).length() / fine).ceil().max(1.0) as usize;
        for m in 0..=k {
            edge_pts.push(at(t, pa.lerp(pb, m as f64 / k as f64), n));
        }
    }
    // A dense barycentric lattice per triangle, for rows set in from the
    // edge and the inside.
    let mut lattice: Vec<AreaPoint> = tris
        .par_iter()
        .flat_map_iter(|&t| {
            let [p0, p1, p2] = model.triangle(t as usize);
            let n = normal_of(model, t);
            let longest = (p1 - p0)
                .length()
                .max((p2 - p1).length())
                .max((p0 - p2).length());
            let k = (longest / fine).ceil().max(1.0) as usize;
            let mut pts = vec![at(t, (p0 + p1 + p2) / 3.0, n)];
            for i in 0..=k {
                for j in 0..=k - i {
                    let (u, w) = (i as f64 / k as f64, j as f64 / k as f64);
                    pts.push(at(t, p0 + (p1 - p0) * u + (p2 - p0) * w, n));
                }
            }
            pts
        })
        .collect();
    let low_first = |v: &mut Vec<AreaPoint>| {
        v.sort_by(|a, b| {
            let (a, b) = (a.c.point, b.c.point);
            a.z.total_cmp(&b.z)
                .then(a.x.total_cmp(&b.x))
                .then(a.y.total_cmp(&b.y))
        });
    };
    low_first(&mut lattice);

    // Distances to the edge, looked up only as far as needed.
    let mut rows = Vec::new();
    if opts.outline {
        rows.push(opts.outline_inset_mm.max(0.0));
        if let Some(d) = opts.second_row_mm {
            rows.push(opts.outline_inset_mm.max(0.0) + d.max(fine));
        }
    }
    let last_row = rows.last().copied().unwrap_or(0.0);
    let inside_from = last_row + opts.inside_gap_mm.max(0.0);
    let reach = rows.iter().copied().fold(inside_from, f64::max).max(fine) + fine;
    let mut edge = SpatialHash::new((reach / 2.0).max(fine));
    for p in &edge_pts {
        edge.insert(p.c.point);
    }
    let band = fine * 0.6;

    // The outline rows, then the inside: (point, spacing, role, row).
    let mut order: Vec<(AreaPoint, f64, AreaRole, Option<usize>)> = Vec::new();
    let row_role = |p: &AreaPoint| {
        if opts.start_share > 0.0 && p.up < opts.start_share {
            AreaRole::Start
        } else {
            AreaRole::Outline
        }
    };
    for (k, &inset) in rows.iter().enumerate() {
        let row: Vec<AreaPoint> = if inset < band {
            edge_pts.clone()
        } else {
            lattice
                .par_iter()
                .filter(|p| {
                    edge.nearest_within(p.c.point, reach)
                        .is_some_and(|d| (d - inset).abs() <= band)
                })
                .copied()
                .collect()
        };
        order.extend(
            row.into_iter()
                .map(|p| (p, row_spacing, row_role(&p), Some(k))),
        );
    }
    if opts.inside {
        let far_enough = |p: &AreaPoint| {
            inside_from <= 0.0 || edge.nearest_within(p.c.point, inside_from).is_none()
        };
        // Points of a regular pattern lie about one spacing apart; thinning
        // at the full spacing would drop every other one.
        let (inside, apart) = match opts.pattern {
            AreaPattern::Even => (lattice, spacing),
            AreaPattern::Grid => {
                let mut g: Vec<AreaPoint> = grid_points(model, &tris, spacing)
                    .into_iter()
                    .map(|(t, c)| AreaPoint {
                        c,
                        up: areas.share(t, c.point.z),
                    })
                    .collect();
                low_first(&mut g);
                (g, spacing * 0.9)
            }
            AreaPattern::Concentric => {
                let edge: Vec<Vec3> = edge_pts.iter().map(|p| p.c.point).collect();
                let ring = |p: Vec3| {
                    let d = edge
                        .iter()
                        .map(|q| (*q - p).length())
                        .fold(f64::MAX, f64::min)
                        - last_row;
                    let r = (d / spacing).round();
                    ((d - r * spacing).abs() < fine / 2.0 && r >= 1.0).then_some(r as i64)
                };
                let mut rings: Vec<(i64, AreaPoint)> = lattice
                    .into_par_iter()
                    .filter_map(|p| ring(p.c.point).map(|r| (r, p)))
                    .collect();
                // Outer rings first; the sort is stable, so low points
                // first within a ring.
                rings.sort_by_key(|(r, _)| *r);
                (rings.into_iter().map(|(_, p)| p).collect(), spacing * 0.75)
            }
        };
        let inside: Vec<AreaPoint> = inside.into_par_iter().filter(far_enough).collect();
        order.extend(
            inside
                .into_iter()
                .map(|p| (p, apart, AreaRole::Inside, None)),
        );
    }

    // Each row keeps its spacing along itself (rows may run closer than
    // that to each other); the inside keeps it from everything.
    let cell = spacing.max(row_spacing) * spread;
    let mut kept = SpatialHash::new(cell);
    let mut in_row: Vec<SpatialHash> = rows.iter().map(|_| SpatialHash::new(cell)).collect();
    let mut chosen = Vec::new();
    for (p, apart, role, row) in order {
        let apart = apart * (1.0 + p.up * (spread - 1.0));
        let near = match row {
            Some(k) => in_row[k].any_within(p.c.point, apart),
            None => kept.any_within(p.c.point, apart),
        };
        if !near {
            kept.insert(p.c.point);
            if let Some(k) = row {
                in_row[k].insert(p.c.point);
            }
            chosen.push((p.c, role));
        }
    }
    let placed: Vec<Option<ParametricSupport>> = chosen
        .par_iter()
        .map(|&(c, role)| {
            place_tip(
                c,
                object_id.clone(),
                styles.of(role),
                model,
                bvh,
                opts.max_lean_deg,
                opts.plate_mm,
            )
        })
        .collect();
    for (s, (c, role)) in placed.into_iter().zip(&chosen) {
        match s {
            Some(s) => {
                result.supports.push(s);
                result.roles.push(*role);
            }
            None => result.dropped.push([c.point.x, c.point.y, c.point.z]),
        }
    }
    result
}

/// The connected areas of a painted region (triangles sharing a vertex),
/// each with its height range.
struct Areas {
    of: HashMap<u32, usize>,
    range: Vec<(f64, f64)>,
}

impl Areas {
    fn new(model: &Mesh, tris: &[u32]) -> Self {
        let (patch, n) = crate::layers::patches(model, tris);
        let mut range = vec![(f64::MAX, f64::MIN); n];
        let mut of = HashMap::new();
        for (&t, &i) in tris.iter().zip(&patch) {
            for p in model.triangle(t as usize) {
                range[i] = (range[i].0.min(p.z), range[i].1.max(p.z));
            }
            of.insert(t, i);
        }
        Self { of, range }
    }

    /// The share of triangle `t`'s area's height that `z` stands at.
    fn share(&self, t: u32, z: f64) -> f64 {
        let Some(&(lo, hi)) = self.of.get(&t).map(|&i| &self.range[i]) else {
            return 0.0;
        };
        if hi - lo < 1e-6 {
            0.0
        } else {
            ((z - lo) / (hi - lo)).clamp(0.0, 1.0)
        }
    }
}

/// The crossings of an XY grid `spacing` apart (through the origin) that
/// fall on the triangles, lifted onto them, with the triangle each is on.
fn grid_points(model: &Mesh, tris: &[u32], spacing: f64) -> Vec<(u32, Candidate)> {
    tris.par_iter()
        .flat_map_iter(|&t| {
            let [a, b, c] = model.triangle(t as usize);
            let n = normal_of(model, t);
            let mut pts = Vec::new();
            if n.z.abs() < 1e-6 {
                return pts;
            }
            let cross = |p: Vec3, q: Vec3, x: f64, y: f64| {
                (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x)
            };
            let whole = cross(a, b, c.x, c.y);
            let range =
                |lo: f64, hi: f64| (lo / spacing).ceil() as i64..=(hi / spacing).floor() as i64;
            for i in range(a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x)) {
                for j in range(a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y)) {
                    let (x, y) = (i as f64 * spacing, j as f64 * spacing);
                    let inside = [cross(a, b, x, y), cross(b, c, x, y), cross(c, a, x, y)]
                        .iter()
                        .all(|&w| w * whole.signum() >= 0.0);
                    if inside {
                        // On the triangle's plane: n·(p − a) = 0.
                        let z = a.z - (n.x * (x - a.x) + n.y * (y - a.y)) / n.z;
                        pts.push((t, Candidate::on_surface(Vec3::new(x, y, z), n)));
                    }
                }
            }
            pts
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SupportPreset;
    use rs_mesh::cuboid;

    #[test]
    fn area_patterns_fill_an_underside() {
        // A 20 × 20 mm slab 10 mm up; paint its whole underside.
        let m = cuboid(Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 20.0, 12.0));
        let bvh = Bvh::build(&m);
        let under: Vec<u32> = (0..m.triangles.len() as u32)
            .filter(|&t| normal_of(&m, t).z < -0.9)
            .collect();
        let s = SupportPreset::Medium.settings();
        let run = |pattern| {
            let opts = AreaSupportOptions {
                spacing_mm: 4.0,
                outline_spacing_mm: 4.0,
                pattern,
                ..AreaSupportOptions::default()
            };
            area_supports(&m, &bvh, &under, None, &AreaStyles::same(&s), &opts).supports
        };
        let tips = |v: &[ParametricSupport]| -> Vec<[f64; 2]> {
            v.iter().map(|s| [s.tip[0], s.tip[1]]).collect()
        };
        // Grid: the inside crossings (4, 8, 12, 16)² all appear.
        let grid = tips(&run(AreaPattern::Grid));
        for i in 1..=4 {
            for j in 1..=4 {
                let (x, y) = (4.0 * f64::from(i), 4.0 * f64::from(j));
                assert!(
                    grid.iter()
                        .any(|t| (t[0] - x).abs() < 1e-6 && (t[1] - y).abs() < 1e-6),
                    "({x}, {y}) missing from {grid:?}"
                );
            }
        }
        // Rings: every inside point lies about a whole number of spacings
        // from the edge.
        let rings = tips(&run(AreaPattern::Concentric));
        let inner: Vec<_> = rings
            .iter()
            .filter(|t| t[0].min(t[1]).min(20.0 - t[0]).min(20.0 - t[1]) > 1.0)
            .collect();
        assert!(inner.len() >= 8, "{rings:?}");
        for t in inner {
            let d = t[0].min(t[1]).min(20.0 - t[0]).min(20.0 - t[1]);
            assert!(
                (d / 4.0 - (d / 4.0).round()).abs() * 4.0 < 0.8,
                "{t:?} at {d}"
            );
        }
        // Even keeps its spacing.
        let even = tips(&run(AreaPattern::Even));
        for (i, a) in even.iter().enumerate() {
            for b in &even[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= 4.0 - 1e-9);
            }
        }
    }

    #[test]
    fn outline_rows_roles_and_height_spread() {
        // A 20 × 20 mm slab 10 mm up; paint its underside.
        let m = cuboid(Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 20.0, 12.0));
        let bvh = Bvh::build(&m);
        let under: Vec<u32> = (0..m.triangles.len() as u32)
            .filter(|&t| normal_of(&m, t).z < -0.9)
            .collect();
        let light = SupportPreset::Light.settings();
        let heavy = SupportPreset::Heavy.settings();
        let styles = AreaStyles {
            outline: &light,
            start: &heavy,
            inside: &light,
        };
        let edge = |t: &[f64; 3]| t[0].min(t[1]).min(20.0 - t[0]).min(20.0 - t[1]);
        // Two rows, 2 and 3.5 mm in, and nothing inside.
        let rows = area_supports(
            &m,
            &bvh,
            &under,
            None,
            &styles,
            &AreaSupportOptions {
                inside: false,
                outline_inset_mm: 2.0,
                second_row_mm: Some(1.5),
                ..AreaSupportOptions::default()
            },
        );
        assert!(rows.roles.iter().all(|r| *r == AreaRole::Outline));
        let (mut first, mut second) = (0, 0);
        for s in &rows.supports {
            let d = edge(&s.tip);
            if (d - 2.0).abs() < 0.4 {
                first += 1;
            } else if (d - 3.5).abs() < 0.4 {
                second += 1;
            } else {
                panic!("{:?} is {d} in", s.tip);
            }
        }
        // 16 mm sides at 2 mm: about 32 round the first row.
        assert!(first >= 24 && second >= 16, "{first} {second}");
        // An inside gap keeps the infill clear of the row.
        let gap = area_supports(
            &m,
            &bvh,
            &under,
            None,
            &styles,
            &AreaSupportOptions {
                inside_gap_mm: 3.0,
                ..AreaSupportOptions::default()
            },
        );
        for (s, r) in gap.supports.iter().zip(&gap.roles) {
            let d = edge(&s.tip);
            match r {
                AreaRole::Inside => assert!(d >= 3.0 - 1e-9, "{:?}", s.tip),
                _ => assert!(d < 0.3, "{:?}", s.tip),
            }
        }
        assert!(gap.roles.contains(&AreaRole::Inside));

        // A slope rising 10 mm across 20: the lowest fifth of its outline
        // gets the start shape, and supports thin out as it rises.
        let mut ramp = Mesh::default();
        for p in [
            [0.0, 0.0, 5.0],
            [20.0, 0.0, 15.0],
            [20.0, 20.0, 15.0],
            [0.0, 20.0, 5.0],
        ] {
            ramp.positions.push([p[0] as f32, p[1] as f32, p[2] as f32]);
        }
        // Facing down.
        ramp.triangles = vec![[0, 2, 1], [0, 3, 2]];
        let rbvh = Bvh::build(&ramp);
        let spread = area_supports(
            &ramp,
            &rbvh,
            &[0, 1],
            None,
            &styles,
            &AreaSupportOptions {
                start_share: 0.2,
                height_spread: 3.0,
                ..AreaSupportOptions::default()
            },
        );
        assert!(spread.supports.len() > 10);
        for (s, r) in spread.supports.iter().zip(&spread.roles) {
            let up = (s.tip[2] - 5.0) / 10.0;
            // Tips low over the plate are shortened to fit: the shape is
            // the rest.
            let shape = |s: &SupportSettings| SupportSettings {
                tip: s
                    .tip
                    .clone()
                    .map(|t| rs_scene::support::TipSettings { length: 0.0, ..t }),
                ..s.clone()
            };
            if *r == AreaRole::Start {
                assert!(up < 0.2 + 1e-6, "{:?}", s.tip);
                assert_eq!(s.settings.as_ref().map(shape), Some(shape(&heavy)));
            } else {
                assert_eq!(s.settings.as_ref().map(shape), Some(shape(&light)));
                if *r == AreaRole::Outline {
                    assert!(up >= 0.2 - 1e-6, "{:?}", s.tip);
                }
            }
        }
        let low = spread.supports.iter().filter(|s| s.tip[2] < 10.0).count();
        let high = spread.supports.iter().filter(|s| s.tip[2] >= 10.0).count();
        assert!(low > 2 * high, "{low} low, {high} high");
        assert!(spread.roles.contains(&AreaRole::Start));
    }

    #[test]
    fn inline_supports_fill_the_line_on_the_underside() {
        // A slab 8 mm up whose underside steps up 1 mm halfway along.
        let mut m = cuboid(Vec3::new(0.0, 0.0, 8.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(10.0, 0.0, 9.0),
            Vec3::new(20.0, 10.0, 12.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let line = inline_supports(&m, &bvh, [1.0, 5.0, 8.0], [19.0, 5.0, 9.0], None, &s, 2.0);
        // 18 mm at 2 mm: 8 between the ends, on whichever step is above.
        assert_eq!(line.len(), 8, "{line:?}");
        for sp in &line {
            let want = if sp.tip[0] < 10.0 { 8.0 } else { 9.0 };
            assert!((sp.tip[2] - want).abs() < 1e-6, "{:?}", sp.tip);
            assert!((sp.tip[1] - 5.0).abs() < 1e-9);
        }
        assert!(line.windows(2).all(|w| w[0].tip[0] < w[1].tip[0]));
        // Nothing above or below the line: nothing placed.
        assert!(
            inline_supports(&m, &bvh, [30.0, 5.0, 8.0], [40.0, 5.0, 8.0], None, &s, 2.0).is_empty()
        );
    }

    #[test]
    fn grid_nodes_under_the_overhang() {
        // A 20 × 10 mm slab 8 mm up on a 4 × 4 mm post at one end.
        let mut m = cuboid(Vec3::new(-0.5, -0.5, 8.0), Vec3::new(20.5, 10.5, 10.0));
        m.append(&cuboid(
            Vec3::new(-0.5, -0.5, 0.0),
            Vec3::new(4.0, 4.0, 8.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let g = support_grid(&m, &bvh, None, &s, &SupportGridOptions::default());
        // Nodes at x = 0, 5, 10, 15, 20 and y = 0, 5, 10; the post holds
        // (0, 0), and (0, 5), (5, 0) and (5, 5) are too near it for a 9 mm
        // base disc.
        assert_eq!(g.len(), 11, "{g:?}");
        for sp in &g {
            assert!(!sp.base_on_model);
            assert!((sp.tip[2] - 8.0).abs() < 1e-6);
            let (bx, by) = (sp.base[0] / 5.0, sp.base[1] / 5.0);
            assert!((bx - bx.round()).abs() < 1e-9 && (by - by.round()).abs() < 1e-9);
            assert_eq!(sp.base[2], 0.0);
            assert!(support_fits(sp, &bvh, None), "{sp:?}");
        }
        let g2 = support_grid(
            &m,
            &bvh,
            None,
            &s,
            &SupportGridOptions {
                gap_mm: 2.5,
                ..Default::default()
            },
        );
        assert!(g2.len() > 2 * g.len(), "{} {}", g2.len(), g.len());
    }

    #[test]
    fn grid_nodes_are_the_plate_grid_wherever_the_model_stands() {
        // A 20 × 10 mm slab 8 mm up, its middle off every 5 mm line.
        let at = Vec3::new(31.3, -17.8, 0.0);
        let m = cuboid(
            Vec3::new(0.0, 0.0, 8.0) + at,
            Vec3::new(20.0, 10.0, 10.0) + at,
        );
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let g = support_grid(&m, &bvh, None, &s, &SupportGridOptions::default());
        // x = 35..=50, y = -15..=-10: 4 × 2 nodes.
        assert_eq!(g.len(), 8, "{g:?}");
        for sp in &g {
            let (bx, by) = (sp.base[0] / 5.0, sp.base[1] / 5.0);
            assert!((bx - bx.round()).abs() < 1e-9 && (by - by.round()).abs() < 1e-9);
        }
    }

    #[test]
    fn painted_area_is_filled_at_spacing() {
        let m = cuboid(Vec3::new(0.0, 0.0, 6.0), Vec3::new(10.0, 6.0, 8.0));
        let bvh = Bvh::build(&m);
        // Paint the underside (and, by mistake, the top: skipped).
        let painted: Vec<u32> = (0..m.triangles.len() as u32)
            .filter(|&t| m.face_normal(t as usize).z.abs() > 0.5)
            .collect();
        let s = SupportPreset::Light.settings();
        let r = area_supports(
            &m,
            &bvh,
            &painted,
            None,
            &AreaStyles::same(&s),
            &AreaSupportOptions::default(),
        );
        assert_eq!(r.skipped_triangles, 2);
        assert!(r.dropped.is_empty(), "{:?}", r.dropped);
        let tips: Vec<Vec3> = r
            .supports
            .iter()
            .map(|s| Vec3::new(s.tip[0], s.tip[1], s.tip[2]))
            .collect();
        // Corners first (the border), everything within a spacing of a tip,
        // no two closer than it.
        assert!(tips.iter().any(|t| t.x.abs() < 1e-9 && t.y.abs() < 1e-9));
        for i in 0..=10 {
            for j in 0..=6 {
                let p = Vec3::new(f64::from(i), f64::from(j), 6.0);
                let d = tips
                    .iter()
                    .map(|t| (*t - p).length())
                    .fold(f64::INFINITY, f64::min);
                assert!(d <= 2.5, "{p:?}: {d}");
            }
        }
        for (a, ta) in tips.iter().enumerate() {
            assert!((ta.z - 6.0).abs() < 1e-9);
            for tb in &tips[a + 1..] {
                assert!((*ta - *tb).length() >= 2.0 - 1e-9);
            }
        }
        // Brush spacing: denser.
        let dense = area_supports(
            &m,
            &bvh,
            &painted,
            None,
            &AreaStyles::same(&s),
            &AreaSupportOptions {
                spacing_mm: 1.0,
                outline_spacing_mm: 1.0,
                ..AreaSupportOptions::default()
            },
        );
        assert!(
            dense.supports.len() > 2 * r.supports.len(),
            "{} {}",
            dense.supports.len(),
            r.supports.len()
        );
    }
}
