//! Mesh simplification by quadric edge collapse: edges are collapsed in
//! rounds, each round allowing a larger quadric error, until the mesh is
//! down to the target triangle count. The error allowed in round `k` is
//! `1e-9 · (k + 3)^aggressiveness` (mm²), so a higher aggressiveness
//! reaches the target in fewer rounds at some cost in quality; 7 is the
//! usual choice.
//!
//! A collapse that would turn a neighbouring face over, or squash it flat,
//! is skipped. Edges on an open border are kept, so the outline of an open
//! mesh does not shrink.

use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::weld::FastMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimplifyOptions {
    /// Stop once the mesh has at most this many triangles.
    pub target_triangles: usize,
    /// How fast the allowed error grows per round (2 to 10; 7 usual).
    pub aggressiveness: f64,
}

impl Default for SimplifyOptions {
    fn default() -> Self {
        Self {
            target_triangles: 2000,
            aggressiveness: 7.0,
        }
    }
}

/// Symmetric 4×4 error quadric, upper triangle:
/// `aa ab ac ad bb bc bd cc cd dd`.
#[derive(Debug, Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(n: Vec3, d: f64) -> Self {
        let (a, b, c) = (n.x, n.y, n.z);
        Self([
            a * a,
            a * b,
            a * c,
            a * d,
            b * b,
            b * c,
            b * d,
            c * c,
            c * d,
            d * d,
        ])
    }

    fn add(&mut self, o: &Self) {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a += b;
        }
    }

    fn sum(&self, o: &Self) -> Self {
        let mut q = *self;
        q.add(o);
        q
    }

    /// `pᵀ Q p` with `p = (x, y, z, 1)`.
    fn error(&self, p: Vec3) -> f64 {
        let [aa, ab, ac, ad, bb, bc, bd, cc, cd, dd] = self.0;
        let (x, y, z) = (p.x, p.y, p.z);
        aa * x * x
            + 2.0 * ab * x * y
            + 2.0 * ac * x * z
            + 2.0 * ad * x
            + bb * y * y
            + 2.0 * bc * y * z
            + 2.0 * bd * y
            + cc * z * z
            + 2.0 * cd * z
            + dd
    }

    /// The point of least error, if the quadric pins one down.
    fn minimum(&self) -> Option<Vec3> {
        let [aa, ab, ac, ad, bb, bc, bd, cc, cd, _] = self.0;
        let det = aa * (bb * cc - bc * bc) - ab * (ab * cc - bc * ac) + ac * (ab * bc - bb * ac);
        if det.abs() < 1e-12 {
            return None;
        }
        // Cramer's rule for [aa ab ac; ab bb bc; ac bc cc] p = −(ad, bd, cd).
        let (r0, r1, r2) = (-ad, -bd, -cd);
        let x =
            (r0 * (bb * cc - bc * bc) - ab * (r1 * cc - bc * r2) + ac * (r1 * bc - bb * r2)) / det;
        let y =
            (aa * (r1 * cc - bc * r2) - r0 * (ab * cc - bc * ac) + ac * (ab * r2 - r1 * ac)) / det;
        let z =
            (aa * (bb * r2 - r1 * bc) - ab * (ab * r2 - r1 * ac) + r0 * (ab * bc - bb * ac)) / det;
        Some(Vec3::new(x, y, z))
    }
}

struct Tri {
    v: [u32; 3],
    /// Error of collapsing each edge (`v[i]`–`v[i+1]`), then the least.
    err: [f64; 4],
    normal: Vec3,
    dead: bool,
    /// Changed this round: not collapsed again until the next.
    dirty: bool,
}

struct Vert {
    p: Vec3,
    q: Quadric,
    /// This vertex's triangles: `refs[start .. start + count]`.
    start: usize,
    count: usize,
    border: bool,
}

struct Work {
    verts: Vec<Vert>,
    tris: Vec<Tri>,
    /// (triangle, corner) per vertex use.
    refs: Vec<(u32, u8)>,
}

impl Work {
    fn new(mesh: &Mesh) -> Self {
        // Weld exact duplicates so edges are shared.
        let mut index: FastMap<[u32; 3], u32> = FastMap::default();
        let mut verts = Vec::new();
        let mut remap = Vec::with_capacity(mesh.positions.len());
        for p in &mesh.positions {
            let key = p.map(f32::to_bits);
            let i = *index.entry(key).or_insert_with(|| {
                verts.push(Vert {
                    p: Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])),
                    q: Quadric::default(),
                    start: 0,
                    count: 0,
                    border: false,
                });
                (verts.len() - 1) as u32
            });
            remap.push(i);
        }
        let tris = mesh
            .triangles
            .iter()
            .map(|t| t.map(|i| remap[i as usize]))
            .filter(|v| v[0] != v[1] && v[1] != v[2] && v[0] != v[2])
            .map(|v| Tri {
                v,
                err: [0.0; 4],
                normal: Vec3::ZERO,
                dead: false,
                dirty: false,
            })
            .collect();
        Self {
            verts,
            tris,
            refs: Vec::new(),
        }
    }

    fn face_normal(&self, v: [u32; 3]) -> Vec3 {
        let [a, b, c] = v.map(|i| self.verts[i as usize].p);
        (b - a).cross(c - a).normalized()
    }

    /// Drop dead triangles and list each vertex's triangles again.
    fn rebuild_refs(&mut self) {
        self.tris.retain(|t| !t.dead);
        for v in &mut self.verts {
            v.count = 0;
        }
        for t in &self.tris {
            for &i in &t.v {
                self.verts[i as usize].count += 1;
            }
        }
        let mut start = 0;
        for v in &mut self.verts {
            v.start = start;
            start += v.count;
            v.count = 0;
        }
        self.refs.clear();
        self.refs.resize(start, (0, 0));
        for (k, t) in self.tris.iter().enumerate() {
            for (c, &i) in t.v.iter().enumerate() {
                let v = &mut self.verts[i as usize];
                self.refs[v.start + v.count] = (k as u32, c as u8);
                v.count += 1;
            }
        }
    }

    /// Quadrics, border flags and edge errors, once at the start.
    fn init(&mut self) {
        // Border: an edge to a neighbour used by only one triangle.
        let mut seen: Vec<(u32, u32)> = Vec::new();
        for vi in 0..self.verts.len() {
            seen.clear();
            let v = &self.verts[vi];
            for &(k, _) in &self.refs[v.start..v.start + v.count] {
                for &n in &self.tris[k as usize].v {
                    if n as usize == vi {
                        continue;
                    }
                    match seen.iter_mut().find(|(m, _)| *m == n) {
                        Some(e) => e.1 += 1,
                        None => seen.push((n, 1)),
                    }
                }
            }
            for &(n, count) in &seen {
                if count == 1 {
                    self.verts[vi].border = true;
                    self.verts[n as usize].border = true;
                }
            }
        }
        for k in 0..self.tris.len() {
            let v = self.tris[k].v;
            let n = self.face_normal(v);
            self.tris[k].normal = n;
            let q = Quadric::plane(n, -n.dot(self.verts[v[0] as usize].p));
            for i in v {
                self.verts[i as usize].q.add(&q);
            }
        }
        for k in 0..self.tris.len() {
            self.update_errors(k);
        }
    }

    /// Error and best position for collapsing edge `a`–`b`.
    fn edge_error(&self, a: u32, b: u32) -> (f64, Vec3) {
        let (va, vb) = (&self.verts[a as usize], &self.verts[b as usize]);
        let q = va.q.sum(&vb.q);
        if let Some(p) = q.minimum()
            && !(va.border || vb.border)
        {
            return (q.error(p), p);
        }
        // Pick the better of the two ends and the midpoint.
        [va.p, vb.p, (va.p + vb.p) * 0.5]
            .into_iter()
            .map(|p| (q.error(p), p))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .expect("three candidates")
    }

    fn update_errors(&mut self, k: usize) {
        let v = self.tris[k].v;
        let mut err = [0.0; 4];
        for j in 0..3 {
            err[j] = self.edge_error(v[j], v[(j + 1) % 3]).0;
        }
        err[3] = err[0].min(err[1]).min(err[2]);
        self.tris[k].err = err;
    }

    /// Whether moving vertex `a` to `p` (merging it with `b`) would turn a
    /// face over or flatten it. Marks the faces that contain both, which
    /// the collapse removes.
    fn flips(&self, p: Vec3, a: u32, b: u32, removed: &mut Vec<bool>) -> bool {
        let v = &self.verts[a as usize];
        removed.clear();
        removed.resize(v.count, false);
        for (r, &(k, c)) in self.refs[v.start..v.start + v.count].iter().enumerate() {
            let t = &self.tris[k as usize];
            if t.dead {
                continue;
            }
            let i1 = t.v[(c as usize + 1) % 3];
            let i2 = t.v[(c as usize + 2) % 3];
            if i1 == b || i2 == b {
                removed[r] = true;
                continue;
            }
            let d1 = (self.verts[i1 as usize].p - p).normalized();
            let d2 = (self.verts[i2 as usize].p - p).normalized();
            if d1.dot(d2).abs() > 0.999 {
                return true;
            }
            if d1.cross(d2).normalized().dot(t.normal) < 0.2 {
                return true;
            }
        }
        false
    }

    /// Point `src`'s faces at `to`; faces marked in `removed` die.
    fn move_refs(&mut self, src: u32, to: u32, removed: &[bool], dead: &mut usize) {
        let (start, count) = {
            let v = &self.verts[src as usize];
            (v.start, v.count)
        };
        for r in 0..count {
            let (k, c) = self.refs[start + r];
            let k = k as usize;
            if self.tris[k].dead {
                continue;
            }
            if removed[r] {
                self.tris[k].dead = true;
                *dead += 1;
                continue;
            }
            self.tris[k].v[c as usize] = to;
            self.tris[k].dirty = true;
            self.tris[k].normal = self.face_normal(self.tris[k].v);
            self.update_errors(k);
            self.refs.push((k as u32, c));
        }
    }

    fn run(&mut self, target: usize, aggressiveness: f64) {
        let start = self.tris.len();
        let mut dead = 0usize;
        let (mut rem0, mut rem1) = (Vec::new(), Vec::new());
        for round in 0..100 {
            if start - dead <= target {
                break;
            }
            // Tidy up every few rounds (refs grow with each collapse).
            if round % 5 == 0 {
                self.rebuild_refs();
                if round == 0 {
                    self.init();
                }
            }
            for t in &mut self.tris {
                t.dirty = false;
            }
            let threshold = 1e-9 * (f64::from(round) + 3.0).powf(aggressiveness);
            for k in 0..self.tris.len() {
                let t = &self.tris[k];
                if t.dead || t.dirty || t.err[3] > threshold {
                    continue;
                }
                for j in 0..3 {
                    if self.tris[k].err[j] > threshold {
                        continue;
                    }
                    let a = self.tris[k].v[j];
                    let b = self.tris[k].v[(j + 1) % 3];
                    if self.verts[a as usize].border || self.verts[b as usize].border {
                        continue;
                    }
                    let (_, p) = self.edge_error(a, b);
                    if self.flips(p, a, b, &mut rem0) || self.flips(p, b, a, &mut rem1) {
                        continue;
                    }
                    let qb = self.verts[b as usize].q;
                    let va = &mut self.verts[a as usize];
                    va.p = p;
                    va.q.add(&qb);
                    let first = self.refs.len();
                    self.move_refs(a, a, &rem0, &mut dead);
                    self.move_refs(b, a, &rem1, &mut dead);
                    let va = &mut self.verts[a as usize];
                    va.start = first;
                    va.count = self.refs.len() - first;
                    self.verts[b as usize].count = 0;
                    break;
                }
                if start - dead <= target {
                    break;
                }
            }
        }
    }

    fn into_mesh(self) -> Mesh {
        let mut map = vec![u32::MAX; self.verts.len()];
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        for t in self.tris.iter().filter(|t| !t.dead) {
            triangles.push(t.v.map(|i| {
                let m = &mut map[i as usize];
                if *m == u32::MAX {
                    let p = self.verts[i as usize].p;
                    positions.push([p.x as f32, p.y as f32, p.z as f32]);
                    *m = (positions.len() - 1) as u32;
                }
                *m
            }));
        }
        Mesh {
            positions,
            triangles,
        }
    }
}

/// Simplify `mesh` to at most `target_triangles` triangles where that is
/// possible without folding the surface (it may stop above the target).
pub fn simplify(mesh: &Mesh, opts: &SimplifyOptions) -> Mesh {
    let mut w = Work::new(mesh);
    w.run(
        opts.target_triangles.max(4),
        opts.aggressiveness.clamp(1.0, 12.0),
    );
    w.into_mesh()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::analyze;

    /// UV sphere, closed, `rings × segments × 2` triangles roughly.
    fn sphere(r: f64, rings: u32, segments: u32) -> Mesh {
        let mut positions = vec![[0.0, 0.0, r as f32]];
        for i in 1..rings {
            let th = std::f64::consts::PI * f64::from(i) / f64::from(rings);
            for j in 0..segments {
                let ph = std::f64::consts::TAU * f64::from(j) / f64::from(segments);
                positions.push([
                    (r * th.sin() * ph.cos()) as f32,
                    (r * th.sin() * ph.sin()) as f32,
                    (r * th.cos()) as f32,
                ]);
            }
        }
        positions.push([0.0, 0.0, -r as f32]);
        let bottom = positions.len() as u32 - 1;
        let ring = |i: u32, j: u32| 1 + (i - 1) * segments + j % segments;
        let mut triangles = Vec::new();
        for j in 0..segments {
            triangles.push([0, ring(1, j), ring(1, j + 1)]);
            triangles.push([bottom, ring(rings - 1, j + 1), ring(rings - 1, j)]);
        }
        for i in 1..rings - 1 {
            for j in 0..segments {
                let (a, b, c, d) = (
                    ring(i, j),
                    ring(i, j + 1),
                    ring(i + 1, j),
                    ring(i + 1, j + 1),
                );
                triangles.push([a, c, d]);
                triangles.push([a, d, b]);
            }
        }
        Mesh {
            positions,
            triangles,
        }
    }

    fn volume(m: &Mesh) -> f64 {
        (0..m.triangles.len())
            .map(|t| {
                let [a, b, c] = m.triangle(t);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    #[test]
    fn sphere_reaches_target_and_stays_closed() {
        let s = sphere(10.0, 60, 80);
        let before = s.triangles.len();
        let out = simplify(
            &s,
            &SimplifyOptions {
                target_triangles: 800,
                aggressiveness: 7.0,
            },
        );
        let n = out.triangles.len();
        assert!(n <= 800 && n > 600, "{before} → {n}");
        let a = analyze(&out);
        assert!(a.is_closed(), "{a:?}");
        // Shape kept: volume within 2 % and points near the surface.
        let (v0, v1) = (volume(&s), volume(&out));
        assert!((v1 - v0).abs() / v0 < 0.02, "{v0} → {v1}");
        for p in &out.positions {
            let r = (p[0].powi(2) + p[1].powi(2) + p[2].powi(2)).sqrt();
            assert!((r - 10.0).abs() < 0.3, "{r}");
        }
    }

    #[test]
    fn flat_faces_collapse_to_almost_nothing() {
        // A finely split box: its flat sides need only a few triangles.
        let mut m = crate::mesh::cuboid(Vec3::ZERO, Vec3::new(10.0, 6.0, 4.0));
        for _ in 0..5 {
            m = subdivide(&m);
        }
        assert!(m.triangles.len() > 10_000);
        let out = simplify(
            &m,
            &SimplifyOptions {
                target_triangles: 12,
                aggressiveness: 7.0,
            },
        );
        assert!(out.triangles.len() <= 40, "{}", out.triangles.len());
        let b = out.bounds();
        assert!(
            (b.max.x - 10.0).abs() < 1e-4 && b.min.z.abs() < 1e-4,
            "{b:?}"
        );
        assert!((volume(&out) - 240.0).abs() < 1e-2);
    }

    #[test]
    fn open_borders_are_kept() {
        // A flat 20×20 grid: its outline must not move.
        let n = 20u32;
        let mut positions = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                positions.push([x as f32, y as f32, 0.0]);
            }
        }
        let id = |x: u32, y: u32| y * (n + 1) + x;
        let mut triangles = Vec::new();
        for y in 0..n {
            for x in 0..n {
                triangles.push([id(x, y), id(x + 1, y), id(x + 1, y + 1)]);
                triangles.push([id(x, y), id(x + 1, y + 1), id(x, y + 1)]);
            }
        }
        let out = simplify(
            &Mesh {
                positions,
                triangles,
            },
            &SimplifyOptions {
                target_triangles: 10,
                aggressiveness: 7.0,
            },
        );
        let area: f64 = (0..out.triangles.len())
            .map(|t| {
                let [a, b, c] = out.triangle(t);
                (b - a).cross(c - a).length() / 2.0
            })
            .sum();
        assert!((area - 400.0).abs() < 1e-3, "{area}");
        assert!(out.triangles.len() < 800);
    }

    #[test]
    fn already_small_is_unchanged() {
        let m = crate::mesh::cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let out = simplify(&m, &SimplifyOptions::default());
        assert_eq!(out.triangles.len(), 12);
    }

    fn subdivide(m: &Mesh) -> Mesh {
        let mut positions = m.positions.clone();
        let mut mid: FastMap<(u32, u32), u32> = FastMap::default();
        let mut midpoint = |a: u32, b: u32, positions: &mut Vec<[f32; 3]>| {
            let key = (a.min(b), a.max(b));
            *mid.entry(key).or_insert_with(|| {
                let (pa, pb) = (positions[a as usize], positions[b as usize]);
                positions.push(std::array::from_fn(|i| (pa[i] + pb[i]) / 2.0));
                positions.len() as u32 - 1
            })
        };
        let mut triangles = Vec::new();
        for &[a, b, c] in &m.triangles {
            let ab = midpoint(a, b, &mut positions);
            let bc = midpoint(b, c, &mut positions);
            let ca = midpoint(c, a, &mut positions);
            triangles.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        Mesh {
            positions,
            triangles,
        }
    }
}
