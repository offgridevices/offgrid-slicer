//! Subtracting a convex shape (a drain hole) from a closed mesh.
//!
//! The shape is the intersection of its face planes. The mesh's faces are
//! clipped by those planes one after another, as convex polygons: what lies
//! outside a plane is outside the shape and stays, and what lies inside
//! goes on to the next plane. Each plane also caps what goes on, as the
//! planar cut does, so the part inside stays closed. At the end the caps
//! left inside are the shape's faces within the material: turned to face
//! into the shape, they become the hole's walls.
//!
//! Polygons are cut, never re-triangulated, so no slivers build up where
//! many planes meet. Every edge is cut at most once and the cut point is
//! recorded; pieces that left earlier get those points inserted along
//! their edges, so all pieces meet at shared vertices and a closed input
//! gives a closed output (no open edges). Only then are the pieces
//! triangulated. Where the mesh itself has edges shorter than [`SNAP_MM`]
//! lying across a cutting plane, a few of them can end up shared by more
//! than two triangles (seen where a hole's end crosses a wall made of
//! many tiny faces); files stay sealed and slice the same. The shape is
//! first moved by [`OFF_GRID_MM`] so that does not happen on grids.

use crate::cut::{Plane, cap, loops_from_edges};
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::weld::{FastMap, Welder};

/// Vertices at most this far from a cutting plane count as on it, mm: a
/// tenth of a micrometre, far below what a printer resolves.
const SNAP_MM: f64 = 1e-4;

/// The shape is moved this much (mm, under half a micrometre) in a
/// direction no grid lines up with before cutting, so its planes do not
/// pass exactly through vertices of a mesh made on the same grid.
const OFF_GRID_MM: Vec3 = Vec3::new(0.000_215_6, 0.000_128_4, 0.000_311_5);

/// Why [`subtract_convex`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtractError {
    /// The shape is not convex (or has fewer than four faces), so its
    /// planes do not describe it.
    NotConvex,
    /// The mesh or shape has a non-finite coordinate or an index past its
    /// vertex list.
    Invalid,
}

impl std::fmt::Display for SubtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConvex => write!(f, "the shape to subtract is not convex"),
            Self::Invalid => write!(f, "the mesh has an invalid vertex or index"),
        }
    }
}

impl std::error::Error for SubtractError {}

/// The face planes of a convex `shape`, normals pointing out, one per
/// distinct face direction; `None` when some vertex lies outside a face
/// plane (the shape is not convex) or there are fewer than four.
pub fn convex_planes(shape: &Mesh) -> Option<Vec<Plane>> {
    let size = shape.bounds().size();
    let tol = 1e-6 * size.x.max(size.y).max(size.z).max(1.0);
    let mut planes: Vec<(Vec3, f64)> = Vec::new();
    for t in 0..shape.triangles.len() {
        let [a, b, c] = shape.triangle(t);
        let n = (b - a).cross(c - a);
        let len = n.length();
        if len.is_nan() || len <= 1e-12 {
            continue;
        }
        let n = n / len;
        let d = n.dot(a);
        if !planes
            .iter()
            .any(|&(m, e)| m.dot(n) > 1.0 - 1e-9 && (e - d).abs() <= tol)
        {
            planes.push((n, d));
        }
    }
    let convex = shape.positions.iter().all(|&p| {
        let p = Vec3::from_f32(p);
        planes.iter().all(|&(n, d)| n.dot(p) - d <= tol * 10.0)
    });
    (convex && planes.len() >= 4).then(|| {
        planes
            .into_iter()
            .map(|(n, d)| Plane::new(n * d, n))
            .collect()
    })
}

/// A face being clipped: vertex ids, counter-clockwise seen from outside.
struct Poly {
    v: Vec<u32>,
    /// Made as a cap by one of the planes (not a face of the mesh).
    cap: bool,
}

/// `mesh` with the convex `shape` taken out. The mesh is returned as it
/// is when the two do not overlap.
pub fn subtract_convex(mesh: &Mesh, shape: &Mesh) -> Result<Mesh, SubtractError> {
    let valid = |m: &Mesh| {
        m.positions.iter().flatten().all(|c| c.is_finite())
            && m.triangles
                .iter()
                .flatten()
                .all(|&i| (i as usize) < m.positions.len())
    };
    if !valid(mesh) || !valid(shape) {
        return Err(SubtractError::Invalid);
    }
    let planes = convex_planes(shape).ok_or(SubtractError::NotConvex)?;
    let (mb, sb) = (mesh.bounds(), shape.bounds());
    let apart = (0..3).any(|k| mb.max[k] < sb.min[k] || sb.max[k] < mb.min[k]);
    if mesh.triangles.is_empty() || apart {
        return Ok(mesh.clone());
    }
    // Off the grid: shapes and surfaces made on the same grid (drain holes
    // placed by hollowing on the hollow's own grid) would otherwise have
    // planes running exactly through rows of vertices.
    let planes = narrowing_order(
        planes
            .into_iter()
            .map(|p| Plane::new(p.point + OFF_GRID_MM, p.normal))
            .collect(),
    );
    // Vertices this close to a plane count as on it: at least a few f32
    // ulps of the largest coordinate (points rounded onto the plane), and
    // at least SNAP_MM, so a plane passing just beside a row of vertices
    // does not cut slivers next to each of them.
    let max_abs = [mb.min, mb.max, sb.min, sb.max]
        .iter()
        .flat_map(|v| [v.x.abs(), v.y.abs(), v.z.abs()])
        .fold(1.0_f64, f64::max);
    let eps = (4.0 * f64::from(f32::EPSILON) * max_abs).max(SNAP_MM);

    let mut pos = mesh.positions.clone();
    // Cut point of each edge that was cut, by its undirected key.
    let mut cut_at: FastMap<u64, u32> = FastMap::default();
    let mut kept: Vec<Vec<u32>> = Vec::new();
    let mut inside: Vec<Poly> = mesh
        .triangles
        .iter()
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .map(|t| Poly {
            v: t.to_vec(),
            cap: false,
        })
        .collect();
    let mut dist: Vec<f64> = Vec::new();
    for plane in &planes {
        let n = plane.normal;
        dist.clear();
        dist.extend(pos.iter().map(|&p| {
            let d = n.dot(Vec3::from_f32(p) - plane.point);
            if d.abs() <= eps { 0.0 } else { d }
        }));
        // Points in the plane by position: a cut point that rounds onto one
        // of them is that point (two cuts close to one corner can round
        // to the same position, and files cannot tell such points apart).
        let mut in_plane: FastMap<u128, u32> = FastMap::default();
        for (i, &d) in dist.iter().enumerate() {
            if d == 0.0 {
                in_plane.entry(Welder::key(pos[i])).or_insert(i as u32);
            }
        }
        let mut next = Vec::with_capacity(inside.len());
        // Directed edges of what goes on that lie in the plane.
        let mut on: Vec<(u64, bool)> = Vec::new();
        for poly in inside {
            let d = |v: u32| dist.get(v as usize).copied().unwrap_or(0.0);
            let above = poly.v.iter().any(|&v| d(v) > 0.0);
            let below = poly.v.iter().any(|&v| d(v) < 0.0);
            let goes_on = match (above, below) {
                (true, false) => {
                    if !poly.cap {
                        kept.push(poly.v);
                    }
                    continue;
                }
                (false, true) => poly,
                // In the plane: it bounds the side it faces away from.
                (false, false) => {
                    if polygon_normal(&pos, &poly.v).dot(n) > 0.0 {
                        poly
                    } else {
                        if !poly.cap {
                            kept.push(poly.v);
                        }
                        continue;
                    }
                }
                (true, true) => {
                    let (out, inn) = split(&poly.v, &d, &mut pos, &mut cut_at, &mut in_plane);
                    if !poly.cap {
                        kept.push(out);
                    }
                    Poly {
                        v: inn,
                        cap: poly.cap,
                    }
                }
            };
            let k = goes_on.v.len();
            for i in 0..k {
                let (a, b) = (goes_on.v[i], goes_on.v[(i + 1) % k]);
                if a != b && d(a) == 0.0 && d(b) == 0.0 {
                    let (lo, hi, fwd) = if a < b { (a, b, true) } else { (b, a, false) };
                    on.push(((u64::from(lo) << 32) | u64::from(hi), fwd));
                }
            }
            next.push(goes_on);
        }
        // Cap what goes on, facing out of it (along the normal).
        let (loops, _) = loops_from_edges(on);
        let mut tris = Vec::new();
        let p = &pos;
        cap(&mut tris, &loops, n, plane.point, &|i| p[i as usize]);
        next.extend(tris.into_iter().map(|t| Poly {
            v: t.to_vec(),
            cap: true,
        }));
        inside = next;
        if inside.is_empty() {
            break;
        }
    }
    // The caps left inside lie on the shape's faces within the material:
    // turned, they are the hole's walls. The rest of the mesh inside the
    // shape goes.
    kept.extend(inside.into_iter().filter(|p| p.cap).map(|mut p| {
        p.v.reverse();
        p.v
    }));
    Ok(triangulate(pos, &kept, &cut_at))
}

/// Split polygon `v` by the current plane (`d`: signed distance of each
/// vertex, 0 on the plane) into the parts above and below. Each crossing
/// edge is cut once: its point is shared with the polygon on its other side.
fn split(
    v: &[u32],
    d: &dyn Fn(u32) -> f64,
    pos: &mut Vec<[f32; 3]>,
    cut_at: &mut FastMap<u64, u32>,
    in_plane: &mut FastMap<u128, u32>,
) -> (Vec<u32>, Vec<u32>) {
    let (mut above, mut below) = (Vec::new(), Vec::new());
    let k = v.len();
    for i in 0..k {
        let (a, b) = (v[i], v[(i + 1) % k]);
        let (da, db) = (d(a), d(b));
        if da >= 0.0 {
            above.push(a);
        }
        if da <= 0.0 {
            below.push(a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            let key = (u64::from(lo) << 32) | u64::from(hi);
            let c = *cut_at.entry(key).or_insert_with(|| {
                // From the lower id, so both sides compute the same point.
                let (pl, ph) = (
                    Vec3::from_f32(pos[lo as usize]),
                    Vec3::from_f32(pos[hi as usize]),
                );
                let (dl, dh) = (d(lo), d(hi));
                let p = pl.lerp(ph, dl / (dl - dh)).to_f32();
                *in_plane.entry(Welder::key(p)).or_insert_with(|| {
                    pos.push(p);
                    (pos.len() - 1) as u32
                })
            });
            if above.last() != Some(&c) {
                above.push(c);
            }
            if below.last() != Some(&c) {
                below.push(c);
            }
        }
    }
    (above, below)
}

/// Normal of polygon `v` (twice its area long): the sum of its edges'
/// cross products.
fn polygon_normal(pos: &[[f32; 3]], v: &[u32]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for i in 0..v.len() {
        let a = Vec3::from_f32(pos[v[i] as usize]);
        let b = Vec3::from_f32(pos[v[(i + 1) % v.len()] as usize]);
        n = n + a.cross(b);
    }
    n
}

/// The pieces as one mesh: each edge gets the points it was later cut at
/// (in order), and polygons with more than three corners are fanned from
/// their centre (corners may lie on a line, so no corner is a safe hub).
fn triangulate(mut pos: Vec<[f32; 3]>, polys: &[Vec<u32>], cut_at: &FastMap<u64, u32>) -> Mesh {
    fn edge(a: u32, b: u32, cut_at: &FastMap<u64, u32>, out: &mut Vec<u32>) {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        match cut_at.get(&((u64::from(lo) << 32) | u64::from(hi))) {
            Some(&c) => {
                edge(a, c, cut_at, out);
                edge(c, b, cut_at, out);
            }
            None => out.push(a),
        }
    }
    let mut triangles = Vec::with_capacity(polys.len() * 2);
    let mut ring = Vec::new();
    for p in polys {
        ring.clear();
        for i in 0..p.len() {
            edge(p[i], p[(i + 1) % p.len()], cut_at, &mut ring);
        }
        ring.dedup();
        if ring.len() > 1 && ring[0] == ring[ring.len() - 1] {
            ring.pop();
        }
        match ring.len() {
            0..=2 => {}
            3 => triangles.push([ring[0], ring[1], ring[2]]),
            k => {
                let c = ring
                    .iter()
                    .fold(Vec3::ZERO, |s, &v| s + Vec3::from_f32(pos[v as usize]))
                    / k as f64;
                pos.push(c.to_f32());
                let hub = (pos.len() - 1) as u32;
                for i in 0..k {
                    triangles.push([hub, ring[i], ring[(i + 1) % k]]);
                }
            }
        }
    }
    // Join points at the same position, as a mesh file does (cuts close
    // together can round to one position), and drop what that collapses.
    let mut m = Mesh::new(pos, triangles);
    crate::repair::weld_within(&mut m, SNAP_MM as f32);
    m.triangles
        .retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    cancel_mirrored_pairs(&mut m.triangles);
    crate::repair::remove_unused_vertices(&mut m);
    m
}

/// Remove each triangle together with a copy of it facing the other way.
/// Where a plane runs within rounding of the mesh's own vertices, a piece
/// of the surface and a piece of a hole wall can be the same thin triangle
/// back to back: a fin with no inside. Each pair uses its edges once in
/// each direction, so removing both keeps the surface closed.
fn cancel_mirrored_pairs(triangles: &mut Vec<[u32; 3]>) {
    // Turned so the smallest index comes first: then the winding is
    // whether the second is smaller than the third.
    let canon = |t: &[u32; 3]| {
        let k = (0..3).min_by_key(|&k| t[k]).unwrap_or(0);
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        if b < c {
            ((a, b, c), true)
        } else {
            ((a, c, b), false)
        }
    };
    let mut by_set: FastMap<u128, (Vec<usize>, Vec<usize>)> = FastMap::default();
    for (i, t) in triangles.iter().enumerate() {
        let ((a, b, c), up) = canon(t);
        let key = (u128::from(a) << 64) | (u128::from(b) << 32) | u128::from(c);
        let e = by_set.entry(key).or_default();
        if up { e.0.push(i) } else { e.1.push(i) }
    }
    let mut gone = vec![false; triangles.len()];
    for (up, down) in by_set.values() {
        for (&i, &j) in up.iter().zip(down) {
            gone[i] = true;
            gone[j] = true;
        }
    }
    let mut k = 0;
    triangles.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
}

/// Planes ordered so the region inside all of those taken so far shrinks
/// fast: each plane followed by the one facing most nearly the other way
/// (a slab), so later cuts work on a small piece of the mesh.
fn narrowing_order(mut planes: Vec<Plane>) -> Vec<Plane> {
    let mut ordered = Vec::with_capacity(planes.len());
    while !planes.is_empty() {
        let first = planes.remove(0);
        if let Some((j, _)) = planes
            .iter()
            .enumerate()
            .map(|(j, p)| (j, p.normal.dot(first.normal)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            let partner = planes.remove(j);
            ordered.push(first);
            ordered.push(partner);
        } else {
            ordered.push(first);
        }
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;
    use crate::repair::analyze;
    use crate::shapes::frustum;

    fn cube(min: [f64; 3], max: [f64; 3]) -> Mesh {
        cuboid(
            Vec3::new(min[0], min[1], min[2]),
            Vec3::new(max[0], max[1], max[2]),
        )
    }

    fn closed(m: &Mesh) -> bool {
        let r = analyze(m);
        r.is_clean()
    }

    #[test]
    fn a_box_through_a_block_leaves_a_closed_tunnel() {
        let block = cube([0.0; 3], [20.0, 20.0, 10.0]);
        let drill = cube([8.0, 8.0, -1.0], [12.0, 12.0, 11.0]);
        let out = subtract_convex(&block, &drill).unwrap();
        assert!(closed(&out), "{:?}", analyze(&out));
        let v = out.signed_volume();
        assert!((v - (4000.0 - 160.0)).abs() < 1e-2, "{v}");
    }

    #[test]
    fn a_cylinder_into_a_hollow_wall_opens_the_cavity() {
        // A hollow box: 20 mm outside, 2 mm walls, the inner shell turned in.
        let mut shell = cube([0.0; 3], [20.0; 3]);
        let mut inner = cube([2.0; 3], [18.0; 3]);
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        shell.append(&inner);
        // A round hole up through the floor, 3 mm across.
        let mut drill = frustum(1.5, 1.5, 4.0, 24, 0.0);
        drill.transform(&crate::math::Mat4::translation(Vec3::new(10.0, 10.0, -1.0)));
        let before = shell.signed_volume();
        let out = subtract_convex(&shell, &drill).unwrap();
        assert!(closed(&out), "{:?}", analyze(&out));
        // One shell now: the hole joins the outside to the cavity.
        assert_eq!(analyze(&out).components, 1);
        let taken = before - out.signed_volume();
        // The floor is 2 mm thick; a 24-sided prism of radius 1.5 mm.
        let area = 0.5 * 24.0 * 1.5 * 1.5 * (std::f64::consts::TAU / 24.0).sin();
        assert!(
            (taken - 2.0 * area).abs() < 1e-2,
            "{taken} vs {}",
            2.0 * area
        );
    }

    #[test]
    fn shapes_apart_or_not_convex() {
        let block = cube([0.0; 3], [10.0; 3]);
        let far = cube([20.0; 3], [30.0; 3]);
        assert_eq!(subtract_convex(&block, &far).unwrap(), block);
        // An L made of two boxes is not convex.
        let mut l = cube([0.0; 3], [2.0, 1.0, 1.0]);
        l.append(&cube([0.0; 3], [1.0, 2.0, 1.0]));
        assert_eq!(subtract_convex(&block, &l), Err(SubtractError::NotConvex));
    }

    #[test]
    fn a_shallow_hole_leaves_a_closed_pocket() {
        let block = cube([0.0; 3], [10.0; 3]);
        let drill = cube([4.0, 4.0, 7.0], [6.0, 6.0, 11.0]);
        let out = subtract_convex(&block, &drill).unwrap();
        assert!(closed(&out), "{:?}", analyze(&out));
        assert!((out.signed_volume() - (1000.0 - 12.0)).abs() < 1e-2);
    }

    #[test]
    fn tilted_round_holes_through_a_hollow_ball() {
        let centred = |r: f64, segments: usize| {
            let mut m = crate::shapes::sphere(r, segments);
            m.transform(&crate::math::Mat4::translation(Vec3::new(0.0, 0.0, -r)));
            m
        };
        // A ball 20 mm across with 2 mm walls.
        let mut ball = centred(10.0, 64);
        let mut inner = centred(8.0, 48);
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        ball.append(&inner);
        let mut out = ball;
        for (k, axis) in [
            Vec3::new(0.3, 0.2, -1.0),
            Vec3::new(1.0, 0.1, 0.05),
            Vec3::new(-0.4, 0.9, 0.3),
        ]
        .into_iter()
        .enumerate()
        {
            // A 24-sided hole 2.4 mm across, from inside the cavity to
            // outside the ball, along `axis`.
            let w = axis.normalized();
            let mut drill = frustum(1.2, 1.2, 4.5, 24, 0.3 * k as f64);
            let turn = Vec3::Z.cross(w);
            let mut rot = crate::math::Mat4::rotation(turn.normalized(), Vec3::Z.dot(w).acos());
            if (rot.transform_vector(Vec3::Z) - w).length() > 1e-6 {
                rot = crate::math::Mat4::rotation(turn.normalized(), -Vec3::Z.dot(w).acos());
            }
            drill.transform(&rot);
            drill.transform(&crate::math::Mat4::translation(w * 7.0));
            let before = out.signed_volume();
            out = subtract_convex(&out, &drill).unwrap();
            assert!(closed(&out), "hole {k}: {:?}", analyze(&out));
            // About the hole's cross-section (4.48 mm²) times the 2 mm wall,
            // a little more where the wall curves.
            let taken = before - out.signed_volume();
            assert!((8.9..9.6).contains(&taken), "hole {k} took {taken}");
        }
        // The first hole joined the cavity to the outside.
        assert_eq!(analyze(&out).components, 1);
    }
}
