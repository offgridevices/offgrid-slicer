//! Planar cut: split a mesh by a plane into two closed halves.
//!
//! Each vertex gets a signed distance to the plane; distances within a
//! tolerance of the coordinate precision count as exactly zero ("on the
//! plane"). Triangles with vertices on both sides are split at new vertices,
//! one per crossing edge, shared by the two triangles of that edge. A vertex
//! on the plane is reused instead of creating a cut point next to it, so no
//! slivers appear when the plane runs through existing vertices.
//!
//! Triangles lying in the plane go to the half they bound: facing along
//! the normal they are the top of the lower half, facing against it the
//! bottom of the upper half. Each half's open boundary then lies entirely in
//! the plane; it is chained into loops and triangulated (outlines, holes,
//! islands in holes) to cap the half. The caps use exactly the boundary
//! edges, so a closed input gives closed halves.

use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::triangulate::triangulate_loops;
use crate::weld::FastMap;

/// A plane through `point` with normal `normal` (need not be unit length).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub point: Vec3,
    pub normal: Vec3,
}

impl Plane {
    pub fn new(point: Vec3, normal: Vec3) -> Self {
        Self { point, normal }
    }

    /// Horizontal plane at height `z`, normal +Z.
    pub fn horizontal(z: f64) -> Self {
        Self::new(Vec3::new(0.0, 0.0, z), Vec3::Z)
    }

    /// Signed distance of `p` (positive on the side the normal points to).
    pub fn signed_distance(&self, p: Vec3) -> f64 {
        self.normal.normalized().dot(p - self.point)
    }
}

/// Which halves [`planar_cut`] builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CutKeep {
    #[default]
    Both,
    /// Only the half on the side the normal points to.
    Above,
    /// Only the half on the other side.
    Below,
}

/// Result of [`planar_cut`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CutResult {
    /// The half on the side the normal points to, capped. Empty when not
    /// requested or when nothing lies on that side.
    pub above: Mesh,
    /// The half on the other side, capped.
    pub below: Mesh,
    /// Closed cut outlines capped (largest count over the halves built).
    pub cap_loops: usize,
    /// Boundary edges in the plane that did not close into loops and were
    /// left uncapped (only for open input meshes; 0 for closed input).
    pub open_edges: usize,
}

/// Why [`planar_cut`] refused.
#[derive(Debug, Clone, PartialEq)]
pub enum CutError {
    /// Zero or non-finite normal, or non-finite point.
    InvalidPlane,
    /// A triangle indexes past the vertex list.
    IndexOutOfRange { triangle: usize },
    /// A vertex has a NaN or infinite coordinate.
    NonFiniteVertex { vertex: usize },
}

impl std::fmt::Display for CutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPlane => write!(f, "cut plane needs a finite point and non-zero normal"),
            Self::IndexOutOfRange { triangle } => {
                write!(f, "triangle {triangle} indexes past the vertex list")
            }
            Self::NonFiniteVertex { vertex } => {
                write!(f, "vertex {vertex} has a non-finite coordinate")
            }
        }
    }
}

impl std::error::Error for CutError {}

/// Cut `mesh` by `plane` and cap both halves (or the one in `keep`).
///
/// Runs in linear time in the triangle count plus the cap triangulation,
/// which depends only on the size of the cross-section.
pub fn planar_cut(mesh: &Mesh, plane: &Plane, keep: CutKeep) -> Result<CutResult, CutError> {
    let normal = plane.normal.normalized();
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if normal == Vec3::ZERO || !finite(normal) || !finite(plane.point) {
        return Err(CutError::InvalidPlane);
    }
    let nv = mesh.positions.len();
    if let Some(t) = mesh
        .triangles
        .iter()
        .position(|t| t.iter().any(|&i| i as usize >= nv))
    {
        return Err(CutError::IndexOutOfRange { triangle: t });
    }
    let mut max_abs = plane
        .point
        .x
        .abs()
        .max(plane.point.y.abs())
        .max(plane.point.z.abs());
    for (i, p) in mesh.positions.iter().enumerate() {
        for &c in p {
            if !c.is_finite() {
                return Err(CutError::NonFiniteVertex { vertex: i });
            }
            max_abs = max_abs.max(f64::from(c.abs()));
        }
    }
    // A few f32 ulps of the largest coordinate: vertices meant to lie on the
    // plane but rounded to f32 still count as on it.
    let eps = 4.0 * f64::from(f32::EPSILON) * max_abs.max(1.0);
    let dist: Vec<f64> = mesh
        .positions
        .iter()
        .map(|&p| {
            let d = normal.dot(Vec3::from_f32(p) - plane.point);
            if d.abs() <= eps { 0.0 } else { d }
        })
        .collect();

    let want_above = keep != CutKeep::Below;
    let want_below = keep != CutKeep::Above;
    let mut cut_points: Vec<[f32; 3]> = Vec::new();
    let mut cut_ids: FastMap<u64, u32> = FastMap::default();
    let mut above: Vec<[u32; 3]> = Vec::new();
    let mut below: Vec<[u32; 3]> = Vec::new();
    let mut cut_point = |a: u32, b: u32| -> u32 {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        let key = (u64::from(lo) << 32) | u64::from(hi);
        *cut_ids.entry(key).or_insert_with(|| {
            let (dl, dh) = (dist[lo as usize], dist[hi as usize]);
            let t = dl / (dl - dh);
            let (pl, ph) = (
                Vec3::from_f32(mesh.positions[lo as usize]),
                Vec3::from_f32(mesh.positions[hi as usize]),
            );
            cut_points.push(pl.lerp(ph, t).to_f32());
            (nv + cut_points.len() - 1) as u32
        })
    };
    let sign = |i: u32| {
        let d = dist[i as usize];
        if d > 0.0 {
            1i8
        } else if d < 0.0 {
            -1
        } else {
            0
        }
    };
    for (f, t) in mesh.triangles.iter().enumerate() {
        let s = t.map(sign);
        let pos = s.contains(&1);
        let neg = s.contains(&-1);
        match (pos, neg) {
            (false, false) => {
                // In the plane: top of the lower half or bottom of the upper.
                if normal.dot(mesh.face_normal(f)) < 0.0 {
                    above.push(*t);
                } else {
                    below.push(*t);
                }
            }
            (true, false) => above.push(*t),
            (false, true) => below.push(*t),
            (true, true) => {
                // Rotate so the corner listed first is the odd one out: the
                // on-plane corner, or the one alone on its side.
                let r = if s.contains(&0) {
                    s.iter().position(|&v| v == 0).unwrap_or(0)
                } else {
                    (0..3)
                        .find(|&k| s[k] != s[(k + 1) % 3] && s[k] != s[(k + 2) % 3])
                        .unwrap_or(0)
                };
                let v = [t[r], t[(r + 1) % 3], t[(r + 2) % 3]];
                let sv = [s[r], s[(r + 1) % 3], s[(r + 2) % 3]];
                let mut put = |x: i8, tri: [u32; 3]| {
                    if x > 0 {
                        above.push(tri);
                    } else {
                        below.push(tri);
                    }
                };
                if sv[0] == 0 {
                    let c = cut_point(v[1], v[2]);
                    put(sv[1], [v[0], v[1], c]);
                    put(sv[2], [v[0], c, v[2]]);
                } else {
                    let c1 = cut_point(v[0], v[1]);
                    let c2 = cut_point(v[2], v[0]);
                    put(sv[0], [v[0], c1, c2]);
                    put(sv[1], [c1, v[1], v[2]]);
                    put(sv[1], [c1, v[2], c2]);
                }
            }
        }
    }

    let on_plane = |i: u32| i as usize >= nv || dist[i as usize] == 0.0;
    let position = |i: u32| {
        let i = i as usize;
        if i < nv {
            mesh.positions[i]
        } else {
            cut_points[i - nv]
        }
    };
    let mut result = CutResult::default();
    let mut halves = [(want_above, above, -normal), (want_below, below, normal)];
    for (k, (wanted, tris, cap_normal)) in halves.iter_mut().enumerate() {
        if !*wanted || tris.is_empty() {
            continue;
        }
        let (loops, open) = cap_loops(tris, &on_plane);
        result.cap_loops = result.cap_loops.max(loops.len());
        result.open_edges = result.open_edges.max(open);
        cap(tris, &loops, *cap_normal, plane.point, &position);
        let half = compact(tris, nv + cut_points.len(), &position);
        if k == 0 {
            result.above = half;
        } else {
            result.below = half;
        }
    }
    Ok(result)
}

/// Boundary loops of a half, as directed cap edges (the reverse of the
/// half's unmatched in-plane edges), split into simple loops. Returns the
/// loops (global vertex ids) and the number of edges in open chains.
fn cap_loops(tris: &[[u32; 3]], on_plane: &dyn Fn(u32) -> bool) -> (Vec<Vec<u32>>, usize) {
    // Directed in-plane edges, keyed by the undirected pair.
    let mut edges: Vec<(u64, bool)> = Vec::new();
    for t in tris {
        let on = t.map(on_plane);
        if on.iter().filter(|&&b| b).count() < 2 {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if on[k] && on[(k + 1) % 3] && a != b {
                let (lo, hi, fwd) = if a < b { (a, b, true) } else { (b, a, false) };
                edges.push(((u64::from(lo) << 32) | u64::from(hi), fwd));
            }
        }
    }
    loops_from_edges(edges)
}

/// Chain directed in-plane edges (undirected pair key `lo << 32 | hi`, and
/// whether the edge runs lo → hi) into the cap loops of the side they
/// bound: the surplus direction of each pair, reversed, split into simple
/// loops. Returns the loops and the number of edges in open chains.
pub(crate) fn loops_from_edges(mut edges: Vec<(u64, bool)>) -> (Vec<Vec<u32>>, usize) {
    edges.sort_unstable();
    // Cap edges: the surplus direction of each pair, reversed.
    let mut cap: Vec<(u32, u32)> = Vec::new();
    for g in edges.chunk_by(|a, b| a.0 == b.0) {
        let fwd = g.iter().filter(|e| e.1).count();
        let rev = g.len() - fwd;
        let (lo, hi) = ((g[0].0 >> 32) as u32, g[0].0 as u32);
        for _ in rev..fwd {
            cap.push((hi, lo));
        }
        for _ in fwd..rev {
            cap.push((lo, hi));
        }
    }
    if cap.is_empty() {
        return (Vec::new(), 0);
    }
    // Local ids for the cap vertices.
    let mut local: FastMap<u32, u32> = FastMap::default();
    let mut global: Vec<u32> = Vec::new();
    let mut id = |g: u32| {
        *local.entry(g).or_insert_with(|| {
            global.push(g);
            (global.len() - 1) as u32
        })
    };
    let cap: Vec<(u32, u32)> = cap.iter().map(|&(a, b)| (id(a), id(b))).collect();
    let m = global.len();
    // Outgoing edges per vertex (CSR).
    let mut start = vec![0u32; m + 1];
    for &(a, _) in &cap {
        start[a as usize + 1] += 1;
    }
    for i in 0..m {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut out = vec![0u32; cap.len()];
    for (e, &(a, _)) in cap.iter().enumerate() {
        out[fill[a as usize] as usize] = e as u32;
        fill[a as usize] += 1;
    }
    let mut cursor: Vec<u32> = start[..m].to_vec();
    let mut used = vec![false; cap.len()];
    let mut next_edge = |v: u32, used: &[bool]| -> Option<u32> {
        let v = v as usize;
        while cursor[v] < start[v + 1] {
            let e = out[cursor[v] as usize];
            if !used[e as usize] {
                return Some(e);
            }
            cursor[v] += 1;
        }
        None
    };
    let mut loops = Vec::new();
    let mut open = 0usize;
    let mut on_path = vec![usize::MAX; m];
    let mut path: Vec<u32> = Vec::new();
    for s in 0..cap.len() {
        if used[s] {
            continue;
        }
        path.clear();
        let v0 = cap[s].0;
        path.push(v0);
        on_path[v0 as usize] = 0;
        let mut e = s as u32;
        loop {
            used[e as usize] = true;
            let w = cap[e as usize].1;
            let k = on_path[w as usize];
            if k != usize::MAX {
                // Closed a loop at w: cut it off the path.
                let lp: Vec<u32> = path.drain(k..).collect();
                for &v in &lp {
                    on_path[v as usize] = usize::MAX;
                }
                loops.push(lp);
                if path.is_empty() {
                    break;
                }
                on_path[w as usize] = path.len();
                path.push(w);
            } else {
                on_path[w as usize] = path.len();
                path.push(w);
            }
            match next_edge(w, &used) {
                Some(e2) => e = e2,
                None => {
                    open += path.len() - 1;
                    for &v in &path {
                        on_path[v as usize] = usize::MAX;
                    }
                    break;
                }
            }
        }
    }
    let loops = loops
        .into_iter()
        .map(|l| l.into_iter().map(|v| global[v as usize]).collect())
        .collect();
    (loops, open)
}

/// Triangulate the loops in the plane and append the cap to `tris`, wound
/// so its normal is `cap_normal`.
pub(crate) fn cap(
    tris: &mut Vec<[u32; 3]>,
    loops: &[Vec<u32>],
    cap_normal: Vec3,
    origin: Vec3,
    position: &dyn Fn(u32) -> [f32; 3],
) {
    if loops.is_empty() {
        return;
    }
    let helper = if cap_normal.x.abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let u = helper.cross(cap_normal).normalized();
    let v = cap_normal.cross(u);
    let mut local: FastMap<u32, u32> = FastMap::default();
    let mut global = Vec::new();
    let mut pts: Vec<[f64; 2]> = Vec::new();
    let local_loops: Vec<Vec<u32>> = loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|&g| {
                    *local.entry(g).or_insert_with(|| {
                        let p = Vec3::from_f32(position(g)) - origin;
                        pts.push([p.dot(u), p.dot(v)]);
                        global.push(g);
                        (global.len() - 1) as u32
                    })
                })
                .collect()
        })
        .collect();
    for t in triangulate_loops(&pts, &local_loops) {
        let g = t.map(|i| global[i as usize]);
        // Bridges to a touching point give repeated corners; such a
        // triangle's edges cancel, so dropping it keeps the cap closed.
        if g[0] != g[1] && g[1] != g[2] && g[0] != g[2] {
            tris.push(g);
        }
    }
}

/// A mesh with only the vertices `tris` use (original order kept).
fn compact(tris: &[[u32; 3]], n: usize, position: &dyn Fn(u32) -> [f32; 3]) -> Mesh {
    let mut remap = vec![u32::MAX; n];
    for t in tris {
        for &i in t {
            remap[i as usize] = 0;
        }
    }
    let mut positions = Vec::new();
    for (i, r) in remap.iter_mut().enumerate() {
        if *r == 0 {
            *r = positions.len() as u32;
            positions.push(position(i as u32));
        }
    }
    let triangles = tris.iter().map(|t| t.map(|i| remap[i as usize])).collect();
    Mesh::new(positions, triangles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;
    use crate::repair::analyze;

    fn assert_closed(m: &Mesh, volume: f64) {
        let r = analyze(m);
        assert!(r.is_clean(), "{r:?}");
        assert!(
            (r.signed_volume - volume).abs() < 1e-4 * volume.max(1.0),
            "volume {} expected {volume}",
            r.signed_volume
        );
    }

    #[test]
    fn cube_cut_in_half() {
        let c = cuboid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0));
        let r = planar_cut(&c, &Plane::horizontal(0.5), CutKeep::Both).unwrap();
        assert_closed(&r.above, 6.0);
        assert_closed(&r.below, 2.0);
        assert_eq!((r.cap_loops, r.open_edges), (1, 0));
        // Keeping one side only.
        let r = planar_cut(&c, &Plane::horizontal(0.5), CutKeep::Below).unwrap();
        assert!(r.above.is_empty());
        assert_closed(&r.below, 2.0);
    }

    #[test]
    fn plane_through_vertices_and_faces() {
        let c = cuboid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0));
        // Through the top face: nothing above.
        let r = planar_cut(&c, &Plane::horizontal(2.0), CutKeep::Both).unwrap();
        assert!(r.above.is_empty());
        assert_closed(&r.below, 8.0);
        // Diagonal plane through two opposite edges (4 vertices on it).
        let p = Plane::new(Vec3::ZERO, Vec3::new(1.0, -1.0, 0.0));
        let r = planar_cut(&c, &p, CutKeep::Both).unwrap();
        assert_closed(&r.above, 4.0);
        assert_closed(&r.below, 4.0);
        // Through a corner only.
        let p = Plane::new(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let r = planar_cut(&c, &p, CutKeep::Both).unwrap();
        assert!(r.below.is_empty());
        assert_closed(&r.above, 8.0);
    }

    #[test]
    fn coplanar_faces_go_to_the_half_they_bound() {
        // Two stacked boxes of different widths: the plane through the step
        // contains an upward face (top of the wide box).
        let mut m = cuboid(Vec3::ZERO, Vec3::new(4.0, 4.0, 1.0));
        m.append(&cuboid(Vec3::new(1.0, 1.0, 1.0), Vec3::new(3.0, 3.0, 3.0)));
        // Plus an overhang: a wide box resting on top whose underside lies
        // in a second cut plane.
        m.append(&cuboid(
            Vec3::new(-1.0, -1.0, 3.0),
            Vec3::new(5.0, 5.0, 4.0),
        ));
        for z in [1.0, 3.0] {
            let r = planar_cut(&m, &Plane::horizontal(z), CutKeep::Both).unwrap();
            let total = 16.0 + 8.0 + 36.0;
            let below = if z == 1.0 { 16.0 } else { 24.0 };
            assert!(
                (r.below.signed_volume() - below).abs() < 1e-6,
                "z={z}: {}",
                r.below.signed_volume()
            );
            assert!((r.above.signed_volume() - (total - below)).abs() < 1e-6);
            for h in [&r.above, &r.below] {
                let a = analyze(h);
                assert!(a.is_closed() && a.inconsistent_edges == 0, "z={z}: {a:?}");
            }
        }
    }

    #[test]
    fn hollow_box_gets_ring_cap() {
        // Outer box with an inside-out inner box (a hollowed part).
        let mut m = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let mut inner = cuboid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(8.0, 8.0, 8.0));
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        m.append(&inner);
        let r = planar_cut(&m, &Plane::horizontal(5.0), CutKeep::Both).unwrap();
        assert_eq!(r.cap_loops, 2);
        let v = (1000.0 - 216.0) / 2.0;
        assert_closed(&r.above, v);
        assert_closed(&r.below, v);
        // The cap is a ring: area 100 − 36 on each side.
        let cap_area: f64 = (0..r.below.triangles.len())
            .filter(|&t| {
                let tri = r.below.triangle(t);
                tri.iter().all(|p| (p.z - 5.0).abs() < 1e-6)
            })
            .map(|t| {
                let [a, b, c] = r.below.triangle(t);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum();
        assert!((cap_area - 64.0).abs() < 1e-6, "{cap_area}");
    }

    #[test]
    fn tilted_cut_of_sphere_conserves_volume() {
        let s = uv_sphere(Vec3::new(1.0, 2.0, 3.0), 5.0, 64, 48);
        let v = s.signed_volume();
        let p = Plane::new(Vec3::new(1.3, 2.0, 2.5), Vec3::new(0.3, -0.5, 1.0));
        let r = planar_cut(&s, &p, CutKeep::Both).unwrap();
        let (a, b) = (analyze(&r.above), analyze(&r.below));
        assert!(a.is_clean(), "{a:?}");
        assert!(b.is_clean(), "{b:?}");
        assert!((a.signed_volume + b.signed_volume - v).abs() < 1e-3 * v);
    }

    #[test]
    fn rejects_bad_input() {
        let c = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(
            planar_cut(&c, &Plane::new(Vec3::ZERO, Vec3::ZERO), CutKeep::Both),
            Err(CutError::InvalidPlane)
        );
        let mut bad = c.clone();
        bad.triangles.push([0, 1, 99]);
        assert_eq!(
            planar_cut(&bad, &Plane::horizontal(0.5), CutKeep::Both),
            Err(CutError::IndexOutOfRange { triangle: 12 })
        );
    }

    /// A closed prism: polygon `profile` (x, z), counter-clockwise seen
    /// from −Y, extruded along Y over [0, depth].
    fn prism(profile: &[[f64; 2]], depth: f64) -> Mesh {
        let n = profile.len() as u32;
        let mut m = Mesh::default();
        for y in [0.0, depth] {
            for p in profile {
                m.positions.push([p[0] as f32, y as f32, p[1] as f32]);
            }
        }
        for i in 0..n {
            let j = (i + 1) % n;
            m.triangles.push([i, j + n, j]);
            m.triangles.push([i, i + n, j + n]);
        }
        crate::repair::fill_holes(&mut m, usize::MAX);
        assert!(analyze(&m).is_clean());
        m
    }

    #[test]
    fn manifold_steps_and_overhangs_in_the_plane() {
        // A "T": stem 1 wide and 2 high under a bar 5 wide and 1 high, so
        // the plane z = 2 holds the bar's two downward faces.
        let t = prism(
            &[
                [0., 0.],
                [1., 0.],
                [1., 2.],
                [3., 2.],
                [3., 3.],
                [-2., 3.],
                [-2., 2.],
                [0., 2.],
            ],
            2.0,
        );
        let r = planar_cut(&t, &Plane::horizontal(2.0), CutKeep::Both).unwrap();
        assert_closed(&r.below, 4.0);
        assert_closed(&r.above, 10.0);
        // An "L": the plane z = 1 holds the foot's upward face.
        let l = prism(
            &[[0., 0.], [4., 0.], [4., 1.], [1., 1.], [1., 3.], [0., 3.]],
            2.0,
        );
        let r = planar_cut(&l, &Plane::horizontal(1.0), CutKeep::Both).unwrap();
        assert_closed(&r.below, 8.0);
        assert_closed(&r.above, 4.0);
        // Vertical plane through the L's inner corner edge.
        let r = planar_cut(
            &l,
            &Plane::new(Vec3::new(1.0, 0.0, 0.0), Vec3::X),
            CutKeep::Both,
        )
        .unwrap();
        assert_closed(&r.below, 6.0);
        assert_closed(&r.above, 6.0);
        // A "U" cut through both arms gives two loops and two pieces above.
        let u = prism(
            &[
                [0., 0.],
                [3., 0.],
                [3., 3.],
                [2., 3.],
                [2., 1.],
                [1., 1.],
                [1., 3.],
                [0., 3.],
            ],
            1.0,
        );
        let r = planar_cut(&u, &Plane::horizontal(2.0), CutKeep::Both).unwrap();
        assert_eq!(r.cap_loops, 2);
        assert_closed(&r.above, 2.0);
        assert_closed(&r.below, 5.0);
    }

    #[test]
    fn many_planes_through_vertices_stay_closed() {
        let s = uv_sphere(Vec3::ZERO, 10.0, 24, 12);
        let v = s.signed_volume();
        // Planes through every 7th vertex in assorted directions.
        for (k, p) in s.positions.iter().enumerate().step_by(7) {
            let n = Vec3::new(
                (k as f64).sin(),
                (k as f64 * 0.7).cos(),
                0.5 + (k % 3) as f64,
            );
            let r = planar_cut(&s, &Plane::new(Vec3::from_f32(*p), n), CutKeep::Both).unwrap();
            for h in [&r.above, &r.below] {
                if !h.is_empty() {
                    let a = analyze(h);
                    assert!(a.is_closed() && a.inconsistent_edges == 0, "{k}: {a:?}");
                }
            }
            let sum = r.above.signed_volume() + r.below.signed_volume();
            assert!((sum - v).abs() < 1e-3 * v, "{k}: {sum} vs {v}");
        }
    }

    pub(crate) fn uv_sphere(c: Vec3, r: f64, seg: u32, rings: u32) -> Mesh {
        let mut m = Mesh::default();
        m.positions.push((c + Vec3::new(0.0, 0.0, -r)).to_f32());
        for i in 1..rings {
            let phi =
                std::f64::consts::PI * (i as f64 / rings as f64) - std::f64::consts::FRAC_PI_2;
            for j in 0..seg {
                let th = std::f64::consts::TAU * j as f64 / seg as f64;
                let p = Vec3::new(phi.cos() * th.cos(), phi.cos() * th.sin(), phi.sin()) * r;
                m.positions.push((c + p).to_f32());
            }
        }
        m.positions.push((c + Vec3::new(0.0, 0.0, r)).to_f32());
        let top = m.positions.len() as u32 - 1;
        let ring = |i: u32, j: u32| 1 + (i - 1) * seg + (j % seg);
        for j in 0..seg {
            m.triangles.push([0, ring(1, j + 1), ring(1, j)]);
            m.triangles
                .push([top, ring(rings - 1, j), ring(rings - 1, j + 1)]);
        }
        for i in 1..rings - 1 {
            for j in 0..seg {
                let (a, b, c2, d) = (
                    ring(i, j),
                    ring(i, j + 1),
                    ring(i + 1, j + 1),
                    ring(i + 1, j),
                );
                m.triangles.push([a, b, c2]);
                m.triangles.push([a, c2, d]);
            }
        }
        m
    }
}
