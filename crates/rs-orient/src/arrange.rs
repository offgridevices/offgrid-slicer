//! Auto-arrange: pack objects' plate footprints onto the plate.
//!
//! Each object's footprint is the convex hull of its plate-XY projection
//! (object and, when given, its supports and raft). Objects are placed
//! largest first. For every allowed rotation about Z, the free positions are
//! the plate rectangle (shrunk by the margin) minus the no-fit polygons of
//! the objects already placed — exact Minkowski sums, since every footprint
//! is convex. The chosen position is the vertex of that free region that
//! keeps the layout's bounding box smallest (then lowest, then leftmost).
//! Finally the layout is centred on the plate.
//!
//! The options: a spacing between
//! objects (also kept from the plate edges), rotation in steps, centring on
//! the plate, and a choice between outline (hull) and bounding-box packing.

use rayon::prelude::*;
use rs_mesh::{Mat4, Mesh, Vec3};

type P = [f64; 2];

/// Hull outlines are approximated by tangent lines in this many directions
/// (outward, so never smaller than the real hull), unless they have fewer
/// edges than this.
const OUTLINE_DIRECTIONS: usize = 32;
const EPS: f64 = 1e-7;

/// How footprints are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootprintShape {
    /// Convex hull of the footprint (tighter).
    Hull,
    /// Axis-aligned bounding rectangle (after rotation).
    BoundingBox,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrangeOptions {
    /// Minimum gap between objects (mm).
    pub spacing_mm: f64,
    /// Minimum gap between objects and the plate edges (mm).
    pub margin_mm: f64,
    /// Rotations tried about Z: this many even steps over 360° (1 = keep the
    /// current rotation, 4 = 90° steps, 24 = 15° steps).
    pub rotations: u32,
    /// Move the finished layout to the plate centre.
    pub center: bool,
    pub shape: FootprintShape,
}

impl Default for ArrangeOptions {
    fn default() -> Self {
        Self {
            spacing_mm: 3.0,
            margin_mm: 3.0,
            rotations: 4,
            center: true,
            shape: FootprintShape::Hull,
        }
    }
}

/// One object to place: its footprint points in plate XY (mm, plate centre
/// at the origin), after the object's current transform.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArrangeItem {
    pub points: Vec<P>,
}

impl ArrangeItem {
    /// The footprint of meshes under their transforms (an object plus its
    /// supports and raft, for instance).
    pub fn from_meshes(meshes: &[(&Mesh, &Mat4)]) -> Self {
        let mut points = Vec::new();
        for (mesh, m) in meshes {
            points.extend(mesh.positions.iter().map(|&p| {
                let v = m.transform_point(Vec3::from_f32(p));
                [v.x, v.y]
            }));
        }
        Self { points }
    }
}

/// Where an object goes: rotate its current footprint by `rotation_deg`
/// about the plate origin, then move it by `translation`. For an object
/// stored as position `p` and Euler rotation `R = Rz · Ry · Rx`, that is:
/// new z angle = old + `rotation_deg`, new position = Rz(`rotation_deg`)·p +
/// `translation` (z unchanged).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub rotation_deg: f64,
    pub translation: P,
}

impl Placement {
    /// The plate transform to apply on top of the object's current one.
    pub fn matrix(&self) -> Mat4 {
        Mat4::translation(Vec3::new(self.translation[0], self.translation[1], 0.0))
            * Mat4::rotation(Vec3::Z, self.rotation_deg.to_radians())
    }

    pub fn apply(&self, p: P) -> P {
        let (s, c) = self.rotation_deg.to_radians().sin_cos();
        [
            c * p[0] - s * p[1] + self.translation[0],
            s * p[0] + c * p[1] + self.translation[1],
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArrangeResult {
    /// One entry per item, in input order; `None` for items that don't fit.
    pub placements: Vec<Option<Placement>>,
    /// Indices of the items that don't fit (too big for the plate, or no room
    /// left).
    pub unplaced: Vec<usize>,
}

/// A footprint at one rotation.
struct Pose {
    rotation_deg: f64,
    /// Outline grown by half the spacing, for the no-fit polygons.
    outline: Vec<P>,
    /// Bounds of the exact (rotated) hull, for the plate.
    lo: P,
    hi: P,
    /// Bounds of the outline.
    olo: P,
    ohi: P,
}

struct Placed {
    /// Grown outline at its final position.
    outline: Vec<P>,
    lo: P,
    hi: P,
}

/// Turns tried, in even steps over a full turn, for a model that fits no
/// other way.
const FINE_TURNS: u32 = 720;

/// Pack `items` onto a plate of `plate_size` = (width along X, depth along
/// Y) in mm, centred on the origin.
pub fn arrange(
    items: &[ArrangeItem],
    plate_size: [f64; 2],
    opts: &ArrangeOptions,
) -> ArrangeResult {
    let half = opts.spacing_mm.max(0.0) * 0.5;
    let steps = opts.rotations.max(1);
    let hulls: Vec<Vec<P>> = items.iter().map(|it| convex_hull(&it.points)).collect();
    let order = largest_first(&hulls);

    let region_lo = [
        -plate_size[0] * 0.5 + opts.margin_mm,
        -plate_size[1] * 0.5 + opts.margin_mm,
    ];
    let region_hi = [
        plate_size[0] * 0.5 - opts.margin_mm,
        plate_size[1] * 0.5 - opts.margin_mm,
    ];
    let mut placed: Vec<Placed> = Vec::new();
    let mut layout: Option<(P, P)> = None;
    let mut out = ArrangeResult {
        placements: vec![None; items.len()],
        unplaced: Vec::new(),
    };
    for &i in &order {
        let poses: Vec<Pose> = (0..steps)
            .map(|k| {
                pose(
                    &hulls[i],
                    360.0 * f64::from(k) / f64::from(steps),
                    half,
                    opts.shape,
                )
            })
            .collect();
        let place = |poses: &[Pose]| {
            poses
                .par_iter()
                .enumerate()
                .filter_map(|(k, p)| {
                    best_position(p, &placed, Goal::Compact(layout), region_lo, region_hi)
                        .map(|r| (r, k))
                })
                .min_by(|a, b| a.0.0.total_cmp(&b.0.0))
        };
        let mut poses = poses;
        let mut best = place(&poses);
        // A model that would not fit even on an empty plate at these turns
        // is turned as finely as it takes: on a plate of its own it then
        // fits, so it is never called too big for a turn not tried.
        if best.is_none()
            && steps < FINE_TURNS
            && !poses
                .iter()
                .any(|p| best_position(p, &[], Goal::Compact(None), region_lo, region_hi).is_some())
        {
            poses = (0..FINE_TURNS)
                .map(|k| {
                    pose(
                        &hulls[i],
                        360.0 * f64::from(k) / f64::from(FINE_TURNS),
                        half,
                        opts.shape,
                    )
                })
                .collect();
            best = place(&poses);
        }
        let Some(((_, t), k)) = best else {
            continue;
        };
        let p = &poses[k];
        let lo = [p.lo[0] + t[0], p.lo[1] + t[1]];
        let hi = [p.hi[0] + t[0], p.hi[1] + t[1]];
        layout = Some(match layout {
            None => (lo, hi),
            Some((a, b)) => (min2(a, lo), max2(b, hi)),
        });
        let outline: Vec<P> = p.outline.iter().map(|v| add(*v, t)).collect();
        let (olo, ohi) = bounds(&outline);
        placed.push(Placed {
            outline,
            lo: olo,
            hi: ohi,
        });
        out.placements[i] = Some(Placement {
            rotation_deg: p.rotation_deg,
            translation: t,
        });
    }
    if opts.center
        && let Some((lo, hi)) = layout
    {
        let shift = [-(lo[0] + hi[0]) * 0.5, -(lo[1] + hi[1]) * 0.5];
        for p in out.placements.iter_mut().flatten() {
            p.translation = add(p.translation, shift);
        }
    }
    out.unplaced = (0..items.len())
        .filter(|&i| out.placements[i].is_none())
        .collect();
    out
}

/// Where to put one more object without moving `fixed` ones: the free spot
/// that keeps everything's bounding box smallest, so a new model lands
/// beside the others. Only `opts.rotations` steps from its current turn are
/// tried (1 keeps it as it is); centring is not applied. `None` when it
/// does not fit anywhere on the plate.
pub fn place_beside(
    fixed: &[ArrangeItem],
    item: &ArrangeItem,
    plate_size: [f64; 2],
    opts: &ArrangeOptions,
) -> Option<Placement> {
    let (placed, layout) = placed_of(fixed, opts);
    place_one(&placed, item, plate_size, opts, Goal::Compact(layout))
}

/// Where to put one more object without moving `fixed` ones: the free spot
/// nearest to where it is now (no move at all when it already fits there),
/// so a model set down on a busy plate shifts as little as it must. Only
/// `opts.rotations` steps from its current turn are tried; `None` when it
/// does not fit anywhere on the plate.
pub fn place_near(
    fixed: &[ArrangeItem],
    item: &ArrangeItem,
    plate_size: [f64; 2],
    opts: &ArrangeOptions,
) -> Option<Placement> {
    let (placed, _) = placed_of(fixed, opts);
    place_one(&placed, item, plate_size, opts, Goal::Near([0.0, 0.0]))
}

/// The fixed objects' outlines (grown by half the spacing) and the box
/// around them.
fn placed_of(fixed: &[ArrangeItem], opts: &ArrangeOptions) -> (Vec<Placed>, Option<(P, P)>) {
    let half = opts.spacing_mm.max(0.0) * 0.5;
    let mut placed = Vec::new();
    let mut layout: Option<(P, P)> = None;
    for f in fixed {
        let hull = convex_hull(&f.points);
        if hull.is_empty() {
            continue;
        }
        let p = pose(&hull, 0.0, half, opts.shape);
        layout = Some(match layout {
            None => (p.lo, p.hi),
            Some((a, b)) => (min2(a, p.lo), max2(b, p.hi)),
        });
        placed.push(Placed {
            outline: p.outline,
            lo: p.olo,
            hi: p.ohi,
        });
    }
    (placed, layout)
}

/// The best spot for `item` among `placed` on the plate, by `goal`.
fn place_one(
    placed: &[Placed],
    item: &ArrangeItem,
    plate_size: [f64; 2],
    opts: &ArrangeOptions,
    goal: Goal,
) -> Option<Placement> {
    let half = opts.spacing_mm.max(0.0) * 0.5;
    let hull = convex_hull(&item.points);
    if hull.is_empty() {
        return None;
    }
    let (lo, hi) = (
        [
            -plate_size[0] * 0.5 + opts.margin_mm,
            -plate_size[1] * 0.5 + opts.margin_mm,
        ],
        [
            plate_size[0] * 0.5 - opts.margin_mm,
            plate_size[1] * 0.5 - opts.margin_mm,
        ],
    );
    let steps = opts.rotations.max(1);
    (0..steps)
        .map(|k| {
            pose(
                &hull,
                360.0 * f64::from(k) / f64::from(steps),
                half,
                opts.shape,
            )
        })
        .filter_map(|p| best_position(&p, placed, goal, lo, hi).map(|r| (r, p.rotation_deg)))
        .min_by(|a, b| a.0.0.total_cmp(&b.0.0))
        .map(|((_, t), rotation_deg)| Placement {
            rotation_deg,
            translation: t,
        })
}

/// What a free spot is chosen for.
#[derive(Clone, Copy)]
enum Goal {
    /// Keep everything's bounding box (with these objects') smallest.
    Compact(Option<(P, P)>),
    /// Stay as near this translation as the free space allows.
    Near(P),
}

fn pose(hull: &[P], rotation_deg: f64, half_spacing: f64, shape: FootprintShape) -> Pose {
    let (s, c) = rotation_deg.to_radians().sin_cos();
    let hull: Vec<P> = hull
        .iter()
        .map(|p| [c * p[0] - s * p[1], s * p[0] + c * p[1]])
        .collect();
    let (lo, hi) = bounds(&hull);
    let outline = match shape {
        FootprintShape::Hull => grow(&hull, half_spacing),
        FootprintShape::BoundingBox => {
            let (a, b) = (
                [lo[0] - half_spacing, lo[1] - half_spacing],
                [hi[0] + half_spacing, hi[1] + half_spacing],
            );
            vec![a, [b[0], a[1]], b, [a[0], b[1]]]
        }
    };
    let (olo, ohi) = bounds(&outline);
    Pose {
        rotation_deg,
        outline,
        lo,
        hi,
        olo,
        ohi,
    }
}

/// Translations that keep `p`'s hull inside the region: `(lowest,
/// highest)` on each axis, never inverted, or `None` when it is wider than
/// the region by more than [`EPS`]. A fit exact to within [`EPS`] (the
/// sums can land either side of it by rounding) is a single position, in
/// the middle of the two.
fn free_range(p: &Pose, region_lo: P, region_hi: P) -> Option<(P, P)> {
    let mut lo = [0.0; 2];
    let mut hi = [0.0; 2];
    for k in 0..2 {
        let (a, b) = (region_lo[k] - p.lo[k], region_hi[k] - p.hi[k]);
        if a > b + EPS {
            return None;
        }
        (lo[k], hi[k]) = if a > b {
            let mid = 0.5 * (a + b);
            (mid, mid)
        } else {
            (a, b)
        };
    }
    Some((lo, hi))
}

/// The non-empty footprints, largest first; footprints the same size to
/// rounding (copies of one model, wherever they stand) keep their order, so
/// arranging again places them the same way.
fn largest_first(hulls: &[Vec<P>]) -> Vec<usize> {
    let areas: Vec<f64> = hulls.iter().map(|h| area(h)).collect();
    let mut order: Vec<usize> = (0..hulls.len()).filter(|&i| !hulls[i].is_empty()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (areas[a], areas[b]);
        if (x - y).abs() <= 1e-6 * x.abs().max(y.abs()) {
            a.cmp(&b)
        } else {
            y.total_cmp(&x)
        }
    });
    order
}

/// Best translation for `p`: `(objective, translation)`, or `None` if it
/// does not fit anywhere.
fn best_position(
    p: &Pose,
    placed: &[Placed],
    goal: Goal,
    region_lo: P,
    region_hi: P,
) -> Option<(f64, P)> {
    let (rlo, rhi) = free_range(p, region_lo, region_hi)?;
    let rect = [rlo, [rhi[0], rlo[1]], rhi, [rlo[0], rhi[1]]];
    let neg: Vec<P> = p.outline.iter().map(|v| [-v[0], -v[1]]).collect();
    let nfps: Vec<(Vec<P>, P, P)> = placed
        .iter()
        .filter(|q| {
            // Skip no-fit polygons that cannot reach the region.
            q.lo[0] - p.ohi[0] <= rhi[0] + EPS
                && q.hi[0] - p.olo[0] >= rlo[0] - EPS
                && q.lo[1] - p.ohi[1] <= rhi[1] + EPS
                && q.hi[1] - p.olo[1] >= rlo[1] - EPS
        })
        .map(|q| {
            let n = minkowski(&q.outline, &neg);
            let (lo, hi) = bounds(&n);
            (n, lo, hi)
        })
        .collect();
    let mut cands: Vec<P> = rect.to_vec();
    if let Goal::Near(at) = goal {
        // Where it is aimed (kept on the plate), and the nearest points of
        // every no-fit polygon's edges to it: the nearest free spot is one
        // of these or a crossing of those edges.
        cands.push([at[0].clamp(rlo[0], rhi[0]), at[1].clamp(rlo[1], rhi[1])]);
        for (n, _, _) in &nfps {
            for (u, v) in edges(n) {
                let e = sub(v, u);
                let k = (dot(sub(at, u), e) / dot(e, e).max(1e-300)).clamp(0.0, 1.0);
                cands.push([u[0] + e[0] * k, u[1] + e[1] * k]);
            }
        }
    }
    for (k, (n, lo, hi)) in nfps.iter().enumerate() {
        cands.extend(n.iter().copied());
        for e in edges(n) {
            for r in edges(&rect) {
                if let Some(x) = intersect(e, r) {
                    cands.push(x);
                }
            }
        }
        for (m, mlo, mhi) in &nfps[k + 1..] {
            if mlo[0] > hi[0] || mhi[0] < lo[0] || mlo[1] > hi[1] || mhi[1] < lo[1] {
                continue;
            }
            for e in edges(n) {
                for f in edges(m) {
                    if let Some(x) = intersect(e, f) {
                        cands.push(x);
                    }
                }
            }
        }
    }
    let objective = |t: P| -> f64 {
        match goal {
            Goal::Compact(layout) => {
                let lo = [p.lo[0] + t[0], p.lo[1] + t[1]];
                let hi = [p.hi[0] + t[0], p.hi[1] + t[1]];
                let (a, b) = match layout {
                    None => (lo, hi),
                    Some((a, b)) => (min2(a, lo), max2(b, hi)),
                };
                // Bounding-box area, then low, then left (tiny tie-breakers).
                (b[0] - a[0]) * (b[1] - a[1]) + 1e-6 * (t[1] - rlo[1]) + 1e-9 * (t[0] - rlo[0])
            }
            Goal::Near(at) => (t[0] - at[0]).hypot(t[1] - at[1]),
        }
    };
    let mut scored: Vec<(f64, P)> = cands
        .into_iter()
        .filter(|t| {
            t[0] >= rlo[0] - EPS
                && t[0] <= rhi[0] + EPS
                && t[1] >= rlo[1] - EPS
                && t[1] <= rhi[1] + EPS
        })
        .map(|t| {
            let t = [t[0].clamp(rlo[0], rhi[0]), t[1].clamp(rlo[1], rhi[1])];
            (objective(t), t)
        })
        .collect();
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    scored.into_iter().find(|(_, t)| {
        nfps.iter()
            .all(|(n, lo, hi)| !strictly_inside(n, *lo, *hi, *t))
    })
}

/// Convex hull, counter-clockwise, without collinear points (monotone chain).
pub fn convex_hull(points: &[P]) -> Vec<P> {
    let mut pts: Vec<P> = points
        .iter()
        .copied()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let mut lower: Vec<P> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross3(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<P> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross3(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Whether two footprints overlap: their convex hulls (as from
/// [`convex_hull`]) share area. Touching edges count as apart.
pub fn hulls_overlap(a: &[P], b: &[P]) -> bool {
    if a.len() < 3 || b.len() < 3 {
        // A point or a segment: by bounds.
        let ((alo, ahi), (blo, bhi)) = (bounds(a), bounds(b));
        return alo[0] < bhi[0] && blo[0] < ahi[0] && alo[1] < bhi[1] && blo[1] < ahi[1];
    }
    // Apart when some edge of either has the other wholly on its outside.
    for (poly, other) in [(a, b), (b, a)] {
        for (i, &p) in poly.iter().enumerate() {
            let q = poly[(i + 1) % poly.len()];
            if other.iter().all(|&r| cross3(p, q, r) <= 1e-9) {
                return false;
            }
        }
    }
    true
}

/// Outward offset of a convex polygon (or point/segment) by `d`, as the
/// intersection of tangent half-planes: never inside the true offset.
fn grow(hull: &[P], d: f64) -> Vec<P> {
    let d = d.max(1e-6);
    let mut angles: Vec<f64> = (0..OUTLINE_DIRECTIONS)
        .map(|k| std::f64::consts::TAU * k as f64 / OUTLINE_DIRECTIONS as f64)
        .collect();
    if hull.len() >= 3 && hull.len() <= OUTLINE_DIRECTIONS {
        for e in edges(hull) {
            let v = sub(e.1, e.0);
            // Outward normal of a CCW edge.
            angles.push((-v[0]).atan2(v[1]).rem_euclid(std::f64::consts::TAU));
        }
    }
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let lines: Vec<(P, f64)> = angles
        .iter()
        .map(|&a| {
            let n = [a.cos(), a.sin()];
            let h = hull.iter().map(|p| dot(n, *p)).fold(f64::MIN, f64::max) + d;
            (n, h)
        })
        .collect();
    let mut out: Vec<P> = Vec::with_capacity(lines.len());
    for i in 0..lines.len() {
        let (n1, h1) = lines[i];
        let (n2, h2) = lines[(i + 1) % lines.len()];
        let det = n1[0] * n2[1] - n1[1] * n2[0];
        if det.abs() < 1e-12 {
            continue;
        }
        let p = [
            (h1 * n2[1] - h2 * n1[1]) / det,
            (n1[0] * h2 - n2[0] * h1) / det,
        ];
        if out
            .last()
            .is_none_or(|q| (q[0] - p[0]).hypot(q[1] - p[1]) > 1e-9)
        {
            out.push(p);
        }
    }
    if out.len() > 1
        && (out[0][0] - out[out.len() - 1][0]).hypot(out[0][1] - out[out.len() - 1][1]) <= 1e-9
    {
        out.pop();
    }
    out
}

/// Minkowski sum of two convex counter-clockwise polygons.
fn minkowski(a: &[P], b: &[P]) -> Vec<P> {
    let start = |p: &[P]| {
        (0..p.len())
            .min_by(|&i, &j| {
                p[i][1]
                    .total_cmp(&p[j][1])
                    .then(p[i][0].total_cmp(&p[j][0]))
            })
            .unwrap_or(0)
    };
    let (n, m) = (a.len(), b.len());
    let (ia, ib) = (start(a), start(b));
    let va = |k: usize| a[(ia + k) % n];
    let vb = |k: usize| b[(ib + k) % m];
    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        out.push(add(va(i), vb(j)));
        let ea = sub(va(i + 1), va(i));
        let eb = sub(vb(j + 1), vb(j));
        let c = cross(ea, eb);
        if j >= m || (i < n && c > 0.0) {
            i += 1;
        } else if i >= n || c < 0.0 {
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    out
}

fn strictly_inside(poly: &[P], lo: P, hi: P, t: P) -> bool {
    if t[0] <= lo[0] || t[0] >= hi[0] || t[1] <= lo[1] || t[1] >= hi[1] {
        return false;
    }
    edges(poly).all(|(a, b)| {
        let e = sub(b, a);
        let len = (e[0] * e[0] + e[1] * e[1]).sqrt();
        len < 1e-12 || cross(e, sub(t, a)) / len > 1e-6
    })
}

fn edges(p: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()]))
}

fn intersect((a, b): (P, P), (c, d): (P, P)) -> Option<P> {
    let r = sub(b, a);
    let s = sub(d, c);
    let den = cross(r, s);
    if den.abs() < 1e-12 {
        return None;
    }
    let ac = sub(c, a);
    let t = cross(ac, s) / den;
    let u = cross(ac, r) / den;
    ((-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u))
        .then(|| [a[0] + r[0] * t, a[1] + r[1] * t])
}

/// The area of polygon `p` (positive when counter-clockwise, as
/// [`convex_hull`] gives it).
pub fn area(p: &[P]) -> f64 {
    edges(p).map(|(a, b)| cross(a, b)).sum::<f64>() * 0.5
}

fn bounds(p: &[P]) -> (P, P) {
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    for v in p {
        lo = min2(lo, *v);
        hi = max2(hi, *v);
    }
    (lo, hi)
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn cross3(o: P, a: P, b: P) -> f64 {
    cross(sub(a, o), sub(b, o))
}
fn min2(a: P, b: P) -> P {
    [a[0].min(b[0]), a[1].min(b[1])]
}
fn max2(a: P, b: P) -> P {
    [a[0].max(b[0]), a[1].max(b[1])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hulls_overlap_only_when_they_share_area() {
        let a = convex_hull(&rect(10.0, 10.0, [0.0, 0.0]).points);
        let b = convex_hull(&rect(10.0, 10.0, [8.0, 8.0]).points);
        let side = convex_hull(&rect(10.0, 10.0, [10.0, 0.0]).points);
        // A diamond beside the square's corner: the boxes overlap, the
        // outlines do not.
        let diamond = convex_hull(&[[12.0, 8.0], [16.0, 12.0], [12.0, 16.0], [8.0, 12.0]]);
        assert!(hulls_overlap(&a, &b));
        assert!(!hulls_overlap(&a, &side), "touching is apart");
        assert!(!hulls_overlap(&a, &diamond));
        assert!(hulls_overlap(&b, &diamond));
    }

    #[test]
    fn a_new_object_goes_beside_the_others_not_on_them() {
        let fixed = [rect(20.0, 20.0, [-10.0, -10.0])];
        let new = rect(10.0, 10.0, [-5.0, -5.0]);
        let opts = ArrangeOptions {
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let p = place_beside(&fixed, &new, [100.0, 60.0], &opts).unwrap();
        assert_eq!(p.rotation_deg, 0.0);
        let moved: Vec<P> = new.points.iter().map(|&q| p.apply(q)).collect();
        let (lo, hi) = bounds(&moved);
        // Clear of the fixed square by the spacing, and touching its side.
        let gap_x = (lo[0] - 10.0).max(-10.0 - hi[0]);
        let gap_y = (lo[1] - 10.0).max(-10.0 - hi[1]);
        assert!(gap_x.max(gap_y) >= 3.0 - 1e-6, "{lo:?} {hi:?}");
        assert!(gap_x.max(gap_y) <= 3.0 + 1e-6, "{lo:?} {hi:?}");
        // On the plate.
        assert!(lo[0] >= -47.0 - 1e-6 && hi[0] <= 47.0 + 1e-6);
        assert!(lo[1] >= -27.0 - 1e-6 && hi[1] <= 27.0 + 1e-6);
    }

    #[test]
    fn copies_of_one_footprint_keep_their_order_wherever_they_stand() {
        // The same footprint at two places: its area differs in the last
        // digits, which must not decide which copy goes first.
        let a = convex_hull(&rect(10.0, 4.0, [-16.102, 0.138]).points);
        let b: Vec<P> = a.iter().map(|v| [v[0] * (1.0 + 1e-13), v[1]]).collect();
        assert!(area(&b) > area(&a));
        let small = convex_hull(&rect(2.0, 2.0, [0.0, 0.0]).points);
        assert_eq!(
            largest_first(&[a.clone(), b.clone(), small.clone()]),
            [0, 1, 2]
        );
        assert_eq!(largest_first(&[small, b, a]), [1, 2, 0]);
    }

    #[test]
    fn a_full_plate_has_no_place_beside() {
        let fixed = [rect(90.0, 50.0, [-45.0, -25.0])];
        let new = rect(10.0, 10.0, [0.0, 0.0]);
        assert!(place_beside(&fixed, &new, [100.0, 60.0], &ArrangeOptions::default()).is_none());
    }

    #[test]
    fn a_model_that_fits_where_it_is_stays_there() {
        let fixed = [rect(20.0, 20.0, [-40.0, -10.0])];
        let new = rect(10.0, 10.0, [10.0, 0.0]);
        let opts = ArrangeOptions {
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let p = place_near(&fixed, &new, [100.0, 60.0], &opts).unwrap();
        assert_eq!(p.translation, [0.0, 0.0]);
    }

    #[test]
    fn a_model_set_on_another_moves_to_the_nearest_free_side() {
        // A 20 mm square at the centre; a 10 mm one set down mostly over
        // its right half moves right, just clear of it by the spacing.
        let fixed = [rect(20.0, 20.0, [-10.0, -10.0])];
        let new = rect(10.0, 10.0, [4.0, -5.0]);
        let opts = ArrangeOptions {
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let p = place_near(&fixed, &new, [100.0, 60.0], &opts).unwrap();
        assert!((p.translation[0] - 9.0).abs() < 1e-6, "{:?}", p.translation);
        assert!(p.translation[1].abs() < 1e-6, "{:?}", p.translation);
    }

    #[test]
    fn a_model_past_the_edge_comes_back_just_inside() {
        let new = rect(10.0, 10.0, [45.0, 0.0]);
        let opts = ArrangeOptions {
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let p = place_near(&[], &new, [100.0, 60.0], &opts).unwrap();
        let right = 55.0 + p.translation[0];
        assert!((right - (50.0 - opts.margin_mm)).abs() < 1e-6, "{right}");
        assert!(p.translation[1].abs() < 1e-6);
    }

    #[test]
    fn a_full_plate_has_no_place_near() {
        let fixed = [rect(90.0, 50.0, [-45.0, -25.0])];
        let new = rect(10.0, 10.0, [0.0, 0.0]);
        assert!(place_near(&fixed, &new, [100.0, 60.0], &ArrangeOptions::default()).is_none());
    }

    /// Placed models' footprints, moved to where arranging put them.
    fn moved(items: &[ArrangeItem], r: &ArrangeResult) -> Vec<Vec<P>> {
        r.placements
            .iter()
            .zip(items)
            .filter_map(|(p, it)| p.map(|p| it.points.iter().map(|&q| p.apply(q)).collect()))
            .collect()
    }

    /// A model exactly as deep as the plate, or exactly the plate's size,
    /// wherever it starts: the free range there is a single position (the
    /// sums land a hair either side of it by rounding, which once made an
    /// inverted range and a panic), and it goes on the plate.
    #[test]
    fn a_model_that_fits_the_plate_exactly_goes_on_it() {
        let opts = ArrangeOptions {
            spacing_mm: 0.0,
            margin_mm: 0.0,
            rotations: 1,
            ..ArrangeOptions::default()
        };
        for k in 0..200 {
            let at = [f64::from(k) * 0.37 - 30.0, f64::from(k) * 0.113 - 7.0];
            for (w, h) in [(14.0, 20.0), (24.0, 20.0)] {
                let items = [rect(w, h, at)];
                let r = arrange(&items, [24.0, 20.0], &opts);
                let on = moved(&items, &r);
                assert_eq!(on.len(), 1, "{w}×{h} from {at:?}: {r:?}");
                let (lo, hi) = bounds(&on[0]);
                assert!(
                    lo[0] >= -12.0 - 1e-6 && hi[0] <= 12.0 + 1e-6,
                    "{lo:?} {hi:?}"
                );
                assert!(
                    lo[1] >= -10.0 - 1e-6 && hi[1] <= 10.0 + 1e-6,
                    "{lo:?} {hi:?}"
                );
            }
        }
    }

    /// The drawings chat's plate: twelve 14×6 mm brackets on a 24×20 mm
    /// plate, 1 mm apart, unturned. Those that fit are on the plate (inside
    /// its margins) and apart; the rest are said not to fit.
    #[test]
    fn brackets_on_a_small_plate_are_on_it_and_apart() {
        let items: Vec<ArrangeItem> = (0..12)
            .map(|i| rect(14.0, 6.0, [f64::from(i) * 20.0, 0.0]))
            .collect();
        let opts = ArrangeOptions {
            spacing_mm: 1.0,
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let r = arrange(&items, [24.0, 20.0], &opts);
        let on = moved(&items, &r);
        assert_eq!(on.len() + r.unplaced.len(), items.len(), "{r:?}");
        assert!(!on.is_empty(), "{r:?}");
        for m in &on {
            let (lo, hi) = bounds(m);
            assert!(lo[0] >= -9.0 - 1e-6 && hi[0] <= 9.0 + 1e-6, "{lo:?} {hi:?}");
            assert!(lo[1] >= -7.0 - 1e-6 && hi[1] <= 7.0 + 1e-6, "{lo:?} {hi:?}");
        }
        for (a, m) in on.iter().enumerate() {
            for n in &on[a + 1..] {
                assert!(!hulls_overlap(m, n), "{m:?} {n:?}");
            }
        }
    }

    fn rect(w: f64, h: f64, at: P) -> ArrangeItem {
        ArrangeItem {
            points: vec![
                at,
                [at[0] + w, at[1]],
                [at[0] + w, at[1] + h],
                [at[0], at[1] + h],
            ],
        }
    }

    /// Smallest distance between two convex polygons (0 if they overlap).
    fn gap(a: &[P], b: &[P]) -> f64 {
        let inside = |p: &[P], t: P| edges(p).all(|(u, v)| cross(sub(v, u), sub(t, u)) >= -1e-9);
        if a.iter().any(|&t| inside(b, t)) || b.iter().any(|&t| inside(a, t)) {
            return 0.0;
        }
        let seg = |t: P, (u, v): (P, P)| {
            let e = sub(v, u);
            let k = (dot(sub(t, u), e) / dot(e, e).max(1e-300)).clamp(0.0, 1.0);
            let q = [u[0] + e[0] * k, u[1] + e[1] * k];
            (t[0] - q[0]).hypot(t[1] - q[1])
        };
        let mut g = f64::MAX;
        for &t in a {
            for e in edges(b) {
                g = g.min(seg(t, e));
            }
        }
        for &t in b {
            for e in edges(a) {
                g = g.min(seg(t, e));
            }
        }
        g
    }

    fn check(items: &[ArrangeItem], plate: [f64; 2], opts: &ArrangeOptions, r: &ArrangeResult) {
        let placed: Vec<Vec<P>> = items
            .iter()
            .zip(&r.placements)
            .filter_map(|(it, p)| {
                p.map(|p| {
                    convex_hull(&it.points)
                        .iter()
                        .map(|&v| p.apply(v))
                        .collect()
                })
            })
            .collect();
        for h in &placed {
            for v in h {
                assert!(
                    v[0].abs() <= plate[0] / 2.0 - opts.margin_mm + 1e-6,
                    "{v:?}"
                );
                assert!(
                    v[1].abs() <= plate[1] / 2.0 - opts.margin_mm + 1e-6,
                    "{v:?}"
                );
            }
        }
        for i in 0..placed.len() {
            for j in i + 1..placed.len() {
                let g = gap(&placed[i], &placed[j]);
                assert!(g >= opts.spacing_mm - 1e-6, "items {i} and {j}: gap {g}");
            }
        }
    }

    #[test]
    fn four_squares_fill_the_plate() {
        let items: Vec<ArrangeItem> = (0..4).map(|_| rect(40.0, 40.0, [0.0, 0.0])).collect();
        let opts = ArrangeOptions {
            spacing_mm: 2.0,
            margin_mm: 1.0,
            rotations: 1,
            ..ArrangeOptions::default()
        };
        let r = arrange(&items, [84.0, 84.0], &opts);
        assert!(r.unplaced.is_empty(), "{r:?}");
        check(&items, [84.0, 84.0], &opts, &r);
        // A fifth one has no room.
        let mut five = items.clone();
        five.push(rect(40.0, 40.0, [0.0, 0.0]));
        let r = arrange(&five, [84.0, 84.0], &opts);
        assert_eq!(r.unplaced.len(), 1);
    }

    #[test]
    fn too_big_and_rotation() {
        let opts = ArrangeOptions::default();
        let r = arrange(&[rect(300.0, 10.0, [0.0, 0.0])], [200.0, 120.0], &opts);
        assert_eq!(r.unplaced, vec![0]);
        // 100 × 20 only fits a 40 × 120 plate turned by 90°.
        let items = [rect(100.0, 20.0, [5.0, 5.0])];
        let r = arrange(&items, [40.0, 120.0], &opts);
        let p = r.placements[0].unwrap();
        assert!(p.rotation_deg == 90.0 || p.rotation_deg == 270.0, "{p:?}");
        check(&items, [40.0, 120.0], &opts, &r);
        // Without turning, a model that fits only turned is still turned:
        // the alternative is not printing it.
        let none = ArrangeOptions {
            rotations: 1,
            ..opts
        };
        let r = arrange(&items, [40.0, 120.0], &none);
        assert!(r.unplaced.is_empty());
        check(&items, [40.0, 120.0], &none, &r);
        // One that fits only on a slant across the plate is turned to it.
        let long = [rect(115.0, 6.0, [0.0, 0.0])];
        let r = arrange(&long, [120.0, 70.0], &opts);
        assert!(r.unplaced.is_empty(), "{r:?}");
        let turn = r.placements[0].unwrap().rotation_deg % 90.0;
        assert!(turn > 1.0 && turn < 89.0, "{turn}");
        check(&long, [120.0, 70.0], &opts, &r);
    }

    #[test]
    fn mixed_polygons_keep_their_spacing() {
        // Deterministic pseudo-random convex blobs.
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let items: Vec<ArrangeItem> = (0..14)
            .map(|_| {
                let (rx, ry) = (5.0 + 20.0 * rnd(), 5.0 + 15.0 * rnd());
                let off = [rnd() * 300.0 - 150.0, rnd() * 300.0 - 150.0];
                ArrangeItem {
                    points: (0..40)
                        .map(|k| {
                            let a = k as f64 * 0.157 + rnd();
                            [off[0] + rx * a.cos(), off[1] + ry * a.sin()]
                        })
                        .collect(),
                }
            })
            .collect();
        let plate = [218.88, 122.88];
        for shape in [FootprintShape::Hull, FootprintShape::BoundingBox] {
            let opts = ArrangeOptions {
                rotations: 8,
                shape,
                ..ArrangeOptions::default()
            };
            let r = arrange(&items, plate, &opts);
            check(&items, plate, &opts, &r);
            assert!(
                r.placements.iter().filter(|p| p.is_some()).count() >= 10,
                "{shape:?}: {r:?}"
            );
        }
    }

    #[test]
    fn single_object_is_centred() {
        let items = [rect(30.0, 10.0, [50.0, 20.0])];
        let r = arrange(&items, [200.0, 100.0], &ArrangeOptions::default());
        let h: Vec<P> = convex_hull(&items[0].points)
            .iter()
            .map(|&v| r.placements[0].unwrap().apply(v))
            .collect();
        let (lo, hi) = bounds(&h);
        assert!(
            (lo[0] + hi[0]).abs() < 1e-6 && (lo[1] + hi[1]).abs() < 1e-6,
            "{lo:?} {hi:?}"
        );
    }

    #[test]
    fn placement_matrix_matches_apply() {
        let p = Placement {
            rotation_deg: 30.0,
            translation: [4.0, -2.0],
        };
        let v = p.matrix().transform_point(Vec3::new(1.0, 2.0, 3.0));
        let w = p.apply([1.0, 2.0]);
        assert!((v.x - w[0]).abs() < 1e-12 && (v.y - w[1]).abs() < 1e-12 && v.z == 3.0);
    }
}
