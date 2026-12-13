//! A model's ground print for adaptive support bases: the part of the
//! model within a little of the plate, seen from above and widened by a
//! clearance. An adaptive base's outline is pulled back along each of its
//! rays to where it would reach that print, so a base beside a model
//! standing on the plate does not fuse into it (2 mm high, 1 mm
//! clearance).

use rs_mesh::{Mesh, Vec3};

/// How high above the plate the model counts.
pub const Z_LIMIT_MM: f64 = 2.0;
/// How far bases keep from it.
pub const CLEARANCE_MM: f64 = 1.0;

type P = (f64, f64);

/// The model near the plate, from above.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroundPrint {
    /// Triangles seen from above, with their bounding boxes.
    triangles: Vec<([P; 3], [f64; 4])>,
    clearance: f64,
}

impl GroundPrint {
    /// The ground print of `mesh` (world coordinates, plate at z = 0).
    pub fn new(mesh: &Mesh) -> Self {
        Self::with(mesh, Z_LIMIT_MM, CLEARANCE_MM)
    }

    pub fn with(mesh: &Mesh, z_limit: f64, clearance: f64) -> Self {
        let mut triangles = Vec::new();
        for t in &mesh.triangles {
            let v = t.map(|i| {
                let p = mesh.positions[i as usize];
                Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
            });
            if v.iter().all(|p| p.z > z_limit) {
                continue;
            }
            // The part at or below the limit, seen from above.
            let below = clip_below(&v, z_limit);
            for k in 1..below.len().saturating_sub(1) {
                let tri = [below[0], below[k], below[k + 1]];
                let xs = tri.map(|p| p.0);
                let ys = tri.map(|p| p.1);
                let bb = [
                    xs.iter().copied().fold(f64::INFINITY, f64::min),
                    ys.iter().copied().fold(f64::INFINITY, f64::min),
                    xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ];
                triangles.push((tri, bb));
            }
        }
        Self {
            triangles,
            clearance,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// How far each ray from `centre` can go, up to its length, before it
    /// comes within the clearance of the print: one answer per ray
    /// (`dirs` of any length; their lengths are the rays'). 0 when the
    /// centre is already that close.
    pub fn reach(&self, centre: P, dirs: &[P]) -> Vec<f64> {
        let longest = dirs.iter().map(|d| d.0.hypot(d.1)).fold(0.0, f64::max);
        let r = longest + self.clearance;
        let near: Vec<&[P; 3]> = self
            .triangles
            .iter()
            .filter(|(_, bb)| {
                bb[0] <= centre.0 + r
                    && bb[2] >= centre.0 - r
                    && bb[1] <= centre.1 + r
                    && bb[3] >= centre.1 - r
            })
            .map(|(t, _)| t)
            .collect();
        dirs.iter()
            .map(|&d| {
                let len = d.0.hypot(d.1);
                if len <= 0.0 {
                    return 0.0;
                }
                let u = (d.0 / len, d.1 / len);
                near.iter()
                    .map(|t| self.first_touch(centre, u, t))
                    .fold(len, f64::min)
                    .max(0.0)
            })
            .collect()
    }

    /// The first distance along the unit ray `u` from `c` that comes within
    /// the clearance of triangle `t` (infinity if none).
    fn first_touch(&self, c: P, u: P, t: &[P; 3]) -> f64 {
        if inside(c, t) {
            return 0.0;
        }
        (0..3)
            .map(|k| ray_capsule(c, u, t[k], t[(k + 1) % 3], self.clearance))
            .fold(f64::INFINITY, f64::min)
    }
}

/// The polygon of triangle `v` at or below height `z`, seen from above.
fn clip_below(v: &[Vec3; 3], z: f64) -> Vec<P> {
    let mut out = Vec::with_capacity(4);
    for k in 0..3 {
        let (a, b) = (v[k], v[(k + 1) % 3]);
        if a.z <= z {
            out.push((a.x, a.y));
        }
        if (a.z <= z) != (b.z <= z) {
            let s = (z - a.z) / (b.z - a.z);
            out.push((a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s));
        }
    }
    out
}

fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn inside(p: P, t: &[P; 3]) -> bool {
    let s: [f64; 3] = std::array::from_fn(|k| cross(sub(t[(k + 1) % 3], t[k]), sub(p, t[k])));
    (s.iter().all(|&x| x >= 0.0) || s.iter().all(|&x| x <= 0.0)) && s.iter().any(|&x| x != 0.0)
}

/// The first `s ≥ 0` where `c + s·u` (u a unit vector) is within `r` of
/// segment `a`–`b`; 0 if `c` already is, infinity if never.
fn ray_capsule(c: P, u: P, a: P, b: P, r: f64) -> f64 {
    let mut best = f64::INFINITY;
    // The round ends.
    for q in [a, b] {
        let w = sub(c, q);
        let (h, k) = (dot(u, w), dot(w, w) - r * r);
        if k <= 0.0 {
            return 0.0;
        }
        let disc = h * h - k;
        if disc >= 0.0 {
            let s = -h - disc.sqrt();
            if s >= 0.0 {
                best = best.min(s);
            }
        }
    }
    // The straight sides.
    let ab = sub(b, a);
    let len = dot(ab, ab).sqrt();
    if len > 0.0 {
        let e = (ab.0 / len, ab.1 / len);
        let n = (-e.1, e.0);
        let (d0, dn) = (dot(n, sub(c, a)), dot(n, u));
        let along = |s: f64| dot(e, sub((c.0 + u.0 * s, c.1 + u.1 * s), a));
        if d0.abs() <= r && (0.0..=len).contains(&along(0.0)) {
            return 0.0;
        }
        if dn != 0.0 {
            for side in [r, -r] {
                let s = (side - d0) / dn;
                if s >= 0.0 && (0.0..=len).contains(&along(s)) {
                    best = best.min(s);
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_stop_short_of_a_model_on_the_plate() {
        // A 10 mm cube standing on the plate from x = 5 to 15.
        let cube = rs_mesh::cuboid(Vec3::new(5.0, -5.0, 0.0), Vec3::new(15.0, 5.0, 10.0));
        let g = GroundPrint::new(&cube);
        // From the origin: towards the cube the ray stops 1 mm short of
        // x = 5; away from it, it keeps its whole length.
        let r = g.reach((0.0, 0.0), &[(6.0, 0.0), (-6.0, 0.0), (0.0, 3.0)]);
        assert!((r[0] - 4.0).abs() < 1e-9, "{r:?}");
        assert_eq!(&r[1..], &[6.0, 3.0]);
        // Under the model the base has no room at all.
        assert_eq!(g.reach((10.0, 0.0), &[(1.0, 0.0)]), [0.0]);
        // A model held above the plate leaves the bases alone.
        let lifted = rs_mesh::cuboid(Vec3::new(5.0, -5.0, 3.0), Vec3::new(15.0, 5.0, 10.0));
        assert!(GroundPrint::new(&lifted).is_empty());
    }
}
