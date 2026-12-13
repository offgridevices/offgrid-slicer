//! Bounding-volume hierarchy over a mesh's triangles.
//!
//! Built with a binned surface-area heuristic (12 bins, all three axes) into
//! a flat node array; triangles are copied into leaf order in `f64` so
//! queries touch contiguous memory. Queries: closest-hit and all-hits ray
//! casts (Möller–Trumbore, two-sided), "hit below" helpers for supports,
//! triangle/box and triangle/sphere overlap, and closest point.

use crate::math::{Aabb, Mat4, Vec3};
use crate::mesh::Mesh;

const BINS: usize = 12;
const MAX_LEAF: usize = 4;
const FORCE_SPLIT: usize = 16;

#[derive(Debug, Clone, Copy)]
struct Node {
    min: [f64; 3],
    max: [f64; 3],
    /// Leaf: first triangle. Interior: index of the left child (right = left + 1).
    first: u32,
    /// Triangle count; 0 for interior nodes.
    count: u32,
}

#[derive(Debug, Clone, Copy)]
struct Tri {
    v: [Vec3; 3],
    id: u32,
}

/// A ray hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance along the ray in units of the direction vector's length.
    pub t: f64,
    /// Index into the source mesh's `triangles`.
    pub triangle: u32,
    pub point: Vec3,
    /// Barycentric coordinates of the hit (weights of vertices 1 and 2).
    pub u: f64,
    pub v: f64,
    /// True when the ray meets the triangle's front (counter-clockwise) side.
    pub front_face: bool,
}

/// Result of [`Bvh::closest_point`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosestPoint {
    pub triangle: u32,
    pub point: Vec3,
    pub distance: f64,
}

/// BVH over the triangles of one mesh (optionally transformed).
#[derive(Debug, Clone)]
pub struct Bvh {
    nodes: Vec<Node>,
    tris: Vec<Tri>,
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

#[derive(Clone, Copy)]
struct Item {
    b: Bounds,
    c: [f64; 3],
    id: u32,
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    fn merge(&mut self, o: &Self) {
        self.min = self.min.min(o.min);
        self.max = self.max.max(o.max);
    }
    fn area(&self) -> f64 {
        let d = self.max - self.min;
        if d.x < 0.0 {
            0.0
        } else {
            2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
        }
    }
}

impl Bvh {
    /// Build over the mesh in its own coordinates. Triangles with
    /// out-of-range indices are skipped.
    pub fn build(mesh: &Mesh) -> Self {
        Self::build_with(mesh, None)
    }

    /// Build over the mesh with `m` applied (e.g. an object's world matrix).
    pub fn build_transformed(mesh: &Mesh, m: &Mat4) -> Self {
        Self::build_with(mesh, Some(m))
    }

    fn build_with(mesh: &Mesh, m: Option<&Mat4>) -> Self {
        let n = mesh.positions.len();
        let pos: Vec<Vec3> = mesh
            .positions
            .iter()
            .map(|&p| {
                let v = Vec3::from_f32(p);
                m.map_or(v, |m| m.transform_point(v))
            })
            .collect();
        let tris: Vec<Tri> = mesh
            .triangles
            .iter()
            .enumerate()
            .filter(|(_, t)| t.iter().all(|&i| (i as usize) < n))
            .map(|(i, t)| Tri {
                v: t.map(|k| pos[k as usize]),
                id: i as u32,
            })
            .collect();
        Self::from_tris(tris)
    }

    fn from_tris(mut tris: Vec<Tri>) -> Self {
        let count = tris.len();
        // Build records are permuted in place so every pass reads memory
        // sequentially.
        let mut items: Vec<Item> = tris
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut b = Bounds::EMPTY;
                t.v.iter().for_each(|&p| b.grow(p));
                Item {
                    b,
                    c: [
                        (b.min.x + b.max.x) * 0.5,
                        (b.min.y + b.max.y) * 0.5,
                        (b.min.z + b.max.z) * 0.5,
                    ],
                    id: i as u32,
                }
            })
            .collect();
        let mut nodes: Vec<Node> = Vec::with_capacity((2 * count / MAX_LEAF).max(1));
        nodes.push(Node {
            min: [0.0; 3],
            max: [0.0; 3],
            first: 0,
            count: 0,
        });
        let mut stack = vec![(0usize, 0usize, count)];
        while let Some((ni, start, end)) = stack.pop() {
            let mut nb = Bounds::EMPTY;
            let mut cb = Bounds::EMPTY;
            for it in &items[start..end] {
                nb.merge(&it.b);
                cb.grow(v3(it.c));
            }
            let n = end - start;
            let node = &mut nodes[ni];
            node.min = [nb.min.x, nb.min.y, nb.min.z];
            node.max = [nb.max.x, nb.max.y, nb.max.z];
            let make_leaf = |node: &mut Node| {
                node.first = start as u32;
                node.count = n as u32;
            };
            if n <= MAX_LEAF {
                make_leaf(node);
                continue;
            }
            // Binned SAH over all three axes.
            let ext = cb.max - cb.min;
            let mut best: Option<(f64, usize, usize)> = None; // cost, axis, split bin
            // Large nodes: only the widest axis (3× cheaper, near-identical
            // quality at the top of the tree); small nodes: all three.
            let widest = if ext.x >= ext.y && ext.x >= ext.z {
                0
            } else if ext.y >= ext.z {
                1
            } else {
                2
            };
            for axis in 0..3 {
                if ext[axis] <= 0.0 || (n > 4096 && axis != widest) {
                    continue;
                }
                let scale = BINS as f64 / ext[axis];
                let mut bins = [(Bounds::EMPTY, 0usize); BINS];
                let cmin = cb.min[axis];
                for it in &items[start..end] {
                    let b = (((it.c[axis] - cmin) * scale) as usize).min(BINS - 1);
                    bins[b].0.merge(&it.b);
                    bins[b].1 += 1;
                }
                let mut right_area = [0.0; BINS];
                let mut right_count = [0usize; BINS];
                let mut acc = (Bounds::EMPTY, 0usize);
                for b in (1..BINS).rev() {
                    acc.0.merge(&bins[b].0);
                    acc.1 += bins[b].1;
                    right_area[b] = acc.0.area();
                    right_count[b] = acc.1;
                }
                let mut left = (Bounds::EMPTY, 0usize);
                for b in 1..BINS {
                    left.0.merge(&bins[b - 1].0);
                    left.1 += bins[b - 1].1;
                    if left.1 == 0 || right_count[b] == 0 {
                        continue;
                    }
                    let cost =
                        left.0.area() * left.1 as f64 + right_area[b] * right_count[b] as f64;
                    if best.is_none_or(|(c, _, _)| cost < c) {
                        best = Some((cost, axis, b));
                    }
                }
            }
            let parent_area = nb.area().max(f64::MIN_POSITIVE);
            let mid = match best {
                Some((cost, axis, b)) if n > FORCE_SPLIT || 1.0 + cost / parent_area < n as f64 => {
                    let scale = BINS as f64 / ext[axis];
                    let cmin = cb.min[axis];
                    let slice = &mut items[start..end];
                    let mut l = 0;
                    for k in 0..slice.len() {
                        let bin = (((slice[k].c[axis] - cmin) * scale) as usize).min(BINS - 1);
                        if bin < b {
                            slice.swap(l, k);
                            l += 1;
                        }
                    }
                    start + l
                }
                _ if n > FORCE_SPLIT => {
                    // All centroids coincide: split by position in the list.
                    start + n / 2
                }
                _ => {
                    make_leaf(node);
                    continue;
                }
            };
            let left = nodes.len();
            nodes[ni].first = left as u32;
            nodes[ni].count = 0;
            nodes.push(Node {
                min: [0.0; 3],
                max: [0.0; 3],
                first: 0,
                count: 0,
            });
            nodes.push(Node {
                min: [0.0; 3],
                max: [0.0; 3],
                first: 0,
                count: 0,
            });
            stack.push((left, start, mid));
            stack.push((left + 1, mid, end));
        }
        // Reorder triangles into leaf order.
        let mut slots: Vec<Option<Tri>> = std::mem::take(&mut tris).into_iter().map(Some).collect();
        tris = items
            .iter()
            .filter_map(|it| slots[it.id as usize].take())
            .collect();
        if count == 0 {
            nodes[0].min = [f64::INFINITY; 3];
            nodes[0].max = [f64::NEG_INFINITY; 3];
        }
        Self { nodes, tris }
    }

    /// Number of triangles indexed.
    pub fn len(&self) -> usize {
        self.tris.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Number of nodes (for diagnostics).
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Bounds of everything indexed.
    pub fn bounds(&self) -> Aabb {
        Aabb {
            min: v3(self.nodes[0].min),
            max: v3(self.nodes[0].max),
        }
    }

    /// Entry distance of a ray into a node box, if it enters before `t_max`.
    #[inline]
    fn ray_box(node: &Node, o: Vec3, inv: Vec3, t_max: f64) -> Option<f64> {
        let mut t0: f64 = 0.0;
        let mut t1 = t_max;
        for a in 0..3 {
            let lo = (node.min[a] - o[a]) * inv[a];
            let hi = (node.max[a] - o[a]) * inv[a];
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            // NaN (origin on a slab with zero direction) leaves bounds unchanged.
            t0 = t0.max(lo);
            t1 = t1.min(hi);
            if t0 > t1 {
                return None;
            }
        }
        Some(t0)
    }

    #[inline]
    fn intersect(t: &Tri, o: Vec3, d: Vec3) -> Option<(f64, f64, f64, bool)> {
        let e1 = t.v[1] - t.v[0];
        let e2 = t.v[2] - t.v[0];
        let p = d.cross(e2);
        let det = e1.dot(p);
        let scale = e1.length() * e2.length() * d.length();
        if det.abs() <= 1e-14 * scale || !det.is_finite() {
            return None;
        }
        let inv = 1.0 / det;
        let s = o - t.v[0];
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let tt = e2.dot(q) * inv;
        Some((tt, u, v, det > 0.0))
    }

    fn inv_dir(d: Vec3) -> Vec3 {
        Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z)
    }

    /// Closest hit with `0 <= t <= t_max` (use `f64::INFINITY` for no limit).
    /// `dir` need not be normalised; `t` is in units of its length.
    pub fn ray_cast(&self, origin: Vec3, dir: Vec3, t_max: f64) -> Option<RayHit> {
        if self.tris.is_empty() || dir == Vec3::ZERO {
            return None;
        }
        let inv = Self::inv_dir(dir);
        let mut best: Option<RayHit> = None;
        let mut limit = t_max;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        if Self::ray_box(&self.nodes[0], origin, inv, limit).is_some() {
            stack.push(0);
        }
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if node.count > 0 {
                let s = node.first as usize;
                for tri in &self.tris[s..s + node.count as usize] {
                    if let Some((t, u, v, front)) = Self::intersect(tri, origin, dir)
                        && t >= 0.0
                        && t <= limit
                        && best.is_none_or(|b| t < b.t)
                    {
                        limit = t;
                        best = Some(RayHit {
                            t,
                            triangle: tri.id,
                            point: origin + dir * t,
                            u,
                            v,
                            front_face: front,
                        });
                    }
                }
                continue;
            }
            let (l, r) = (node.first, node.first + 1);
            let tl = Self::ray_box(&self.nodes[l as usize], origin, inv, limit);
            let tr = Self::ray_box(&self.nodes[r as usize], origin, inv, limit);
            match (tl, tr) {
                (Some(a), Some(b)) => {
                    if a <= b {
                        stack.push(r);
                        stack.push(l);
                    } else {
                        stack.push(l);
                        stack.push(r);
                    }
                }
                (Some(_), None) => stack.push(l),
                (None, Some(_)) => stack.push(r),
                (None, None) => {}
            }
        }
        best
    }

    /// Every hit with `0 <= t <= t_max`, sorted by `t` (appended to `out`
    /// after clearing it).
    pub fn ray_hits(&self, origin: Vec3, dir: Vec3, t_max: f64, out: &mut Vec<RayHit>) {
        out.clear();
        if self.tris.is_empty() || dir == Vec3::ZERO {
            return;
        }
        let inv = Self::inv_dir(dir);
        let mut stack = vec![0u32];
        while let Some(ni) = stack.pop() {
            let node = &self.nodes[ni as usize];
            if Self::ray_box(node, origin, inv, t_max).is_none() {
                continue;
            }
            if node.count > 0 {
                let s = node.first as usize;
                for tri in &self.tris[s..s + node.count as usize] {
                    if let Some((t, u, v, front)) = Self::intersect(tri, origin, dir)
                        && (0.0..=t_max).contains(&t)
                    {
                        out.push(RayHit {
                            t,
                            triangle: tri.id,
                            point: origin + dir * t,
                            u,
                            v,
                            front_face: front,
                        });
                    }
                }
            } else {
                stack.push(node.first);
                stack.push(node.first + 1);
            }
        }
        out.sort_by(|a, b| a.t.total_cmp(&b.t));
    }

    /// `p` is inside the closed meshes: a ray from it leaves more of them
    /// than it enters (a point inside two overlapping parts counts once).
    /// `hits` is scratch space.
    pub fn contains(&self, p: Vec3, hits: &mut Vec<RayHit>) -> bool {
        // A direction off the axes, so the ray does not run along edges.
        self.ray_hits(p, Vec3::new(1.0, 0.000_37, 0.000_19), 1e5, hits);
        let w: i32 = hits.iter().map(|h| if h.front_face { -1 } else { 1 }).sum();
        w > 0
    }

    /// The first surface straight below `p` (ray towards −Z).
    pub fn hit_below(&self, p: Vec3) -> Option<RayHit> {
        self.ray_cast(p, -Vec3::Z, f64::INFINITY)
    }

    /// The lowest surface straight below `p` (last hit of a ray towards −Z).
    pub fn lowest_hit_below(&self, p: Vec3) -> Option<RayHit> {
        let mut hits = Vec::new();
        self.ray_hits(p, -Vec3::Z, f64::INFINITY, &mut hits);
        hits.pop()
    }

    /// Indices (into the source mesh) of triangles that intersect `b`
    /// (exact separating-axis test), appended to `out` after clearing it.
    pub fn query_aabb(&self, b: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        if self.tris.is_empty() || b.is_empty() {
            return;
        }
        let c = b.center();
        let h = b.size() * 0.5;
        let mut stack = vec![0u32];
        while let Some(ni) = stack.pop() {
            let n = &self.nodes[ni as usize];
            if (0..3).any(|a| n.min[a] > b.max[a] || n.max[a] < b.min[a]) {
                continue;
            }
            if n.count > 0 {
                let s = n.first as usize;
                out.extend(
                    self.tris[s..s + n.count as usize]
                        .iter()
                        .filter(|t| tri_box_overlap(c, h, &t.v))
                        .map(|t| t.id),
                );
            } else {
                stack.push(n.first);
                stack.push(n.first + 1);
            }
        }
    }

    /// Indices of triangles within `radius` of `center`.
    pub fn query_sphere(&self, center: Vec3, radius: f64, out: &mut Vec<u32>) {
        out.clear();
        if self.tris.is_empty() || radius.is_nan() || radius < 0.0 {
            return;
        }
        let r2 = radius * radius;
        let mut stack = vec![0u32];
        while let Some(ni) = stack.pop() {
            let n = &self.nodes[ni as usize];
            if box_dist2(n, center) > r2 {
                continue;
            }
            if n.count > 0 {
                let s = n.first as usize;
                out.extend(
                    self.tris[s..s + n.count as usize]
                        .iter()
                        .filter(|t| {
                            let q = closest_on_triangle(center, &t.v);
                            (q - center).dot(q - center) <= r2
                        })
                        .map(|t| t.id),
                );
            } else {
                stack.push(n.first);
                stack.push(n.first + 1);
            }
        }
    }

    /// Nearest surface point to `p` within `max_distance`.
    pub fn closest_point(&self, p: Vec3, max_distance: f64) -> Option<ClosestPoint> {
        if self.tris.is_empty() {
            return None;
        }
        let mut best2 = max_distance * max_distance;
        let mut best: Option<ClosestPoint> = None;
        let mut stack = vec![(0u32, box_dist2(&self.nodes[0], p))];
        while let Some((ni, d2)) = stack.pop() {
            if d2 > best2 {
                continue;
            }
            let n = &self.nodes[ni as usize];
            if n.count > 0 {
                let s = n.first as usize;
                for t in &self.tris[s..s + n.count as usize] {
                    let q = closest_on_triangle(p, &t.v);
                    let dd = (q - p).dot(q - p);
                    if dd <= best2 {
                        best2 = dd;
                        best = Some(ClosestPoint {
                            triangle: t.id,
                            point: q,
                            distance: dd.sqrt(),
                        });
                    }
                }
            } else {
                let (l, r) = (n.first, n.first + 1);
                let dl = box_dist2(&self.nodes[l as usize], p);
                let dr = box_dist2(&self.nodes[r as usize], p);
                if dl <= dr {
                    stack.push((r, dr));
                    stack.push((l, dl));
                } else {
                    stack.push((l, dl));
                    stack.push((r, dr));
                }
            }
        }
        best
    }
}

/// Result of [`Bvh::closest_pair`]: the nearest points of two surfaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosestPair {
    /// Point on this BVH's surface and its source triangle.
    pub point_a: Vec3,
    pub triangle_a: u32,
    /// Point on the other BVH's surface and its source triangle.
    pub point_b: Vec3,
    pub triangle_b: u32,
    /// Distance between the points (0 where the surfaces intersect).
    pub distance: f64,
}

impl Bvh {
    /// Exact closest points between this surface and `other` (both in the
    /// same space, e.g. built with [`Bvh::build_transformed`] from world
    /// matrices), if closer than `max_distance`. Dual-tree descent with
    /// exact triangle–triangle distances; intersecting surfaces give 0.
    pub fn closest_pair(&self, other: &Bvh, max_distance: f64) -> Option<ClosestPair> {
        if self.tris.is_empty() || other.tris.is_empty() {
            return None;
        }
        let mut best2 = max_distance * max_distance;
        let mut best: Option<ClosestPair> = None;
        let mut stack = vec![(0u32, 0u32, node_dist2(&self.nodes[0], &other.nodes[0]))];
        while let Some((a, b, d2)) = stack.pop() {
            if d2 > best2 || (best2 == 0.0 && best.is_some()) {
                continue;
            }
            let (na, nb) = (&self.nodes[a as usize], &other.nodes[b as usize]);
            if na.count > 0 && nb.count > 0 {
                let ta = &self.tris[na.first as usize..(na.first + na.count) as usize];
                let tb = &other.tris[nb.first as usize..(nb.first + nb.count) as usize];
                for x in ta {
                    for y in tb {
                        let (p, q) = tri_tri_closest(&x.v, &y.v);
                        let dd = (q - p).dot(q - p);
                        if dd <= best2 {
                            best2 = dd;
                            best = Some(ClosestPair {
                                point_a: p,
                                triangle_a: x.id,
                                point_b: q,
                                triangle_b: y.id,
                                distance: dd.sqrt(),
                            });
                        }
                    }
                }
                continue;
            }
            // Descend the interior node with the larger box.
            let size = |n: &Node| (0..3).map(|k| n.max[k] - n.min[k]).sum::<f64>();
            let split_a = nb.count > 0 || (na.count == 0 && size(na) >= size(nb));
            let children = if split_a {
                [(na.first, b), (na.first + 1, b)]
            } else {
                [(a, nb.first), (a, nb.first + 1)]
            };
            let mut c = children.map(|(x, y)| {
                (
                    x,
                    y,
                    node_dist2(&self.nodes[x as usize], &other.nodes[y as usize]),
                )
            });
            if c[0].2 < c[1].2 {
                c.swap(0, 1);
            }
            stack.extend(c.into_iter().filter(|e| e.2 <= best2));
        }
        best
    }
}

fn node_dist2(a: &Node, b: &Node) -> f64 {
    let mut d2 = 0.0;
    for k in 0..3 {
        let g = (a.min[k] - b.max[k]).max(b.min[k] - a.max[k]).max(0.0);
        d2 += g * g;
    }
    d2
}

/// Closest points of segments p1-q1 and p2-q2 (Ericson §5.1.9).
fn segment_segment(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let tiny = 1e-300;
    let (s, t) = if a <= tiny && e <= tiny {
        (0.0, 0.0)
    } else if a <= tiny {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= tiny {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 0.0 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (p1 + d1 * s, p2 + d2 * t)
}

/// Where segment p-q crosses triangle `t`, if it does.
fn segment_triangle(p: Vec3, q: Vec3, t: &[Vec3; 3]) -> Option<Vec3> {
    let d = q - p;
    let e1 = t[1] - t[0];
    let e2 = t[2] - t[0];
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let s = p - t[0];
    let u = s.dot(h) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qv = s.cross(e1);
    let v = d.dot(qv) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let tt = e2.dot(qv) * inv;
    (0.0..=1.0).contains(&tt).then(|| p + d * tt)
}

/// Exact closest points of two triangles (equal points if they intersect).
fn tri_tri_closest(a: &[Vec3; 3], b: &[Vec3; 3]) -> (Vec3, Vec3) {
    for k in 0..3 {
        let (p, q) = (a[k], a[(k + 1) % 3]);
        if let Some(x) = segment_triangle(p, q, b) {
            return (x, x);
        }
        let (p, q) = (b[k], b[(k + 1) % 3]);
        if let Some(x) = segment_triangle(p, q, a) {
            return (x, x);
        }
    }
    let mut best = (a[0], b[0]);
    let mut best2 = f64::INFINITY;
    let mut consider = |p: Vec3, q: Vec3| {
        let d = (q - p).dot(q - p);
        if d < best2 {
            best2 = d;
            best = (p, q);
        }
    };
    for i in 0..3 {
        for j in 0..3 {
            let (p, q) = segment_segment(a[i], a[(i + 1) % 3], b[j], b[(j + 1) % 3]);
            consider(p, q);
        }
        consider(a[i], closest_on_triangle(a[i], b));
        consider(closest_on_triangle(b[i], a), b[i]);
    }
    best
}

fn box_dist2(n: &Node, p: Vec3) -> f64 {
    let mut d2 = 0.0;
    for a in 0..3 {
        let v = p[a];
        let d = if v < n.min[a] {
            n.min[a] - v
        } else if v > n.max[a] {
            v - n.max[a]
        } else {
            0.0
        };
        d2 += d * d;
    }
    d2
}

/// Closest point on triangle `t` to `p` (Ericson, Real-Time Collision Detection §5.1.5).
pub fn closest_on_triangle(p: Vec3, t: &[Vec3; 3]) -> Vec3 {
    let [a, b, c] = *t;
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = va + vb + vc;
    if denom == 0.0 || !denom.is_finite() {
        // Degenerate triangle: fall back to the nearest edge point.
        let seg = |s: Vec3, e: Vec3| {
            let d = e - s;
            let l = d.dot(d);
            let t = if l > 0.0 {
                ((p - s).dot(d) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            s + d * t
        };
        return [seg(a, b), seg(b, c), seg(c, a)]
            .into_iter()
            .min_by(|x, y| (*x - p).length().total_cmp(&(*y - p).length()))
            .unwrap_or(a);
    }
    let v = vb / denom;
    let w = vc / denom;
    a + ab * v + ac * w
}

/// Triangle / axis-aligned box overlap (separating axis test, 13 axes).
/// `c` is the box centre, `h` its half extents.
pub fn tri_box_overlap(c: Vec3, h: Vec3, tri: &[Vec3; 3]) -> bool {
    let v = tri.map(|p| p - c);
    for a in 0..3 {
        let lo = v[0][a].min(v[1][a]).min(v[2][a]);
        let hi = v[0][a].max(v[1][a]).max(v[2][a]);
        if lo > h[a] || hi < -h[a] {
            return false;
        }
    }
    let separated = |axis: Vec3| {
        if axis.dot(axis) < 1e-30 {
            return false;
        }
        let p = v.map(|q| q.dot(axis));
        let r = h.x * axis.x.abs() + h.y * axis.y.abs() + h.z * axis.z.abs();
        p[0].min(p[1]).min(p[2]) > r || p[0].max(p[1]).max(p[2]) < -r
    };
    let e = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
    if separated(e[0].cross(e[1])) {
        return false;
    }
    for ei in e {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            if separated(ei.cross(axis)) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;

    fn grid_mesh(n: usize) -> Mesh {
        // n×n unit cubes spaced 2 apart.
        let mut m = Mesh::default();
        for i in 0..n {
            for j in 0..n {
                let o = Vec3::new(i as f64 * 2.0, j as f64 * 2.0, 0.0);
                m.append(&cuboid(o, o + Vec3::new(1.0, 1.0, 1.0)));
            }
        }
        m
    }

    fn brute_ray(m: &Mesh, o: Vec3, d: Vec3) -> Option<f64> {
        (0..m.triangles.len())
            .filter_map(|t| {
                Bvh::intersect(
                    &Tri {
                        v: m.triangle(t),
                        id: t as u32,
                    },
                    o,
                    d,
                )
                .map(|h| h.0)
            })
            .filter(|&t| t >= 0.0)
            .min_by(f64::total_cmp)
    }

    /// Inside one of two overlapping boxes, inside both, and outside.
    #[test]
    fn contains_counts_overlapping_parts_once() {
        let mut m = crate::cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0));
        m.append(&crate::cuboid(
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(15.0, 10.0, 10.0),
        ));
        let bvh = Bvh::build(&m);
        let mut hits = Vec::new();
        assert!(bvh.contains(Vec3::new(2.0, 5.0, 5.0), &mut hits));
        assert!(bvh.contains(Vec3::new(7.0, 5.0, 5.0), &mut hits));
        assert!(!bvh.contains(Vec3::new(20.0, 5.0, 5.0), &mut hits));
        assert!(!bvh.contains(Vec3::new(7.0, 5.0, 12.0), &mut hits));
    }

    #[test]
    fn ray_cast_matches_brute_force() {
        let m = grid_mesh(12);
        let bvh = Bvh::build(&m);
        assert_eq!(bvh.len(), m.triangles.len());
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..500 {
            let o = Vec3::new(rnd() * 30.0 - 3.0, rnd() * 30.0 - 3.0, rnd() * 6.0 - 3.0);
            let d = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5);
            let a = bvh.ray_cast(o, d, f64::INFINITY).map(|h| h.t);
            let b = brute_ray(&m, o, d);
            assert_eq!(a.is_some(), b.is_some());
            if let (Some(a), Some(b)) = (a, b) {
                assert!((a - b).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn below_queries_and_faces() {
        let m = cuboid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0));
        let bvh = Bvh::build(&m);
        let p = Vec3::new(1.0, 0.7, 5.0);
        let top = bvh.hit_below(p).unwrap();
        assert!((top.point.z - 2.0).abs() < 1e-12 && top.front_face);
        let bottom = bvh.lowest_hit_below(p).unwrap();
        assert!(bottom.point.z.abs() < 1e-12 && !bottom.front_face);
        assert!(bvh.hit_below(Vec3::new(5.0, 5.0, 5.0)).is_none());
        let mut hits = Vec::new();
        bvh.ray_hits(p, -Vec3::Z, f64::INFINITY, &mut hits);
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn overlap_and_closest_queries() {
        let m = grid_mesh(4);
        let bvh = Bvh::build(&m);
        let mut out = Vec::new();
        // A box strictly inside the first cube touches no triangle.
        bvh.query_aabb(
            &Aabb {
                min: Vec3::new(0.2, 0.2, 0.2),
                max: Vec3::new(0.8, 0.8, 0.8),
            },
            &mut out,
        );
        assert!(out.is_empty());
        // A box crossing the first cube's top face hits its two top triangles.
        bvh.query_aabb(
            &Aabb {
                min: Vec3::new(0.2, 0.2, 0.9),
                max: Vec3::new(0.4, 0.4, 1.1),
            },
            &mut out,
        );
        assert_eq!(out.len(), 2);
        bvh.query_sphere(Vec3::new(0.5, 0.5, 1.5), 0.49, &mut out);
        assert!(out.is_empty());
        bvh.query_sphere(Vec3::new(0.5, 0.5, 1.5), 0.51, &mut out);
        assert_eq!(out.len(), 2);
        let c = bvh
            .closest_point(Vec3::new(1.5, 0.5, 0.5), f64::INFINITY)
            .unwrap();
        assert!((c.distance - 0.5).abs() < 1e-12);
        assert!(bvh.closest_point(Vec3::new(1.5, 0.5, 0.5), 0.4).is_none());
        assert!(
            Bvh::build(&Mesh::default())
                .ray_cast(Vec3::ZERO, Vec3::Z, 1.0)
                .is_none()
        );
    }

    #[test]
    fn closest_pair_between_meshes() {
        let a = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        // A box rotated 45° about Z, its edge facing a's face at x = 1.
        let m = Mat4::translation(Vec3::new(3.0, 0.5, 0.5))
            * Mat4::rotation(Vec3::Z, std::f64::consts::FRAC_PI_4)
            * Mat4::translation(Vec3::new(-0.5, -0.5, -0.5));
        let b = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let (ba, bb) = (Bvh::build(&a), Bvh::build_transformed(&b, &m));
        let r = ba.closest_pair(&bb, f64::INFINITY).unwrap();
        let expect = 2.0 - 0.5f64.sqrt();
        assert!((r.distance - expect).abs() < 1e-9, "{r:?}");
        assert!((r.point_a.x - 1.0).abs() < 1e-9);
        assert!(ba.closest_pair(&bb, 1.0).is_none());
        // Skewed box: compare with dense surface sampling (the sampled
        // minimum can only be larger, by at most the sample spacing).
        let m2 = Mat4::translation(Vec3::new(1.6, 1.7, 0.4))
            * Mat4::from_euler_xyz(Vec3::new(0.7, 0.4, 0.9));
        let c = b.transformed(&m2);
        let r2 = ba.closest_pair(&Bvh::build(&c), f64::INFINITY).unwrap();
        let mut sampled = f64::INFINITY;
        for t in 0..c.triangles.len() {
            let [p0, p1, p2] = c.triangle(t);
            let n = 60;
            for i in 0..=n {
                for j in 0..=n - i {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let q = p0 + (p1 - p0) * u + (p2 - p0) * v;
                    sampled = sampled.min(ba.closest_point(q, f64::INFINITY).unwrap().distance);
                }
            }
        }
        assert!(r2.distance > 0.05, "{r2:?}");
        assert!(r2.distance <= sampled + 1e-9, "{r2:?} vs {sampled}");
        assert!(sampled - r2.distance < 0.03, "{r2:?} vs {sampled}");
        assert!(((r2.point_b - r2.point_a).length() - r2.distance).abs() < 1e-12);
        // Overlapping meshes: distance 0.
        let bo = Bvh::build_transformed(&b, &Mat4::translation(Vec3::new(0.5, 0.5, 0.5)));
        assert_eq!(ba.closest_pair(&bo, f64::INFINITY).unwrap().distance, 0.0);
    }
}
