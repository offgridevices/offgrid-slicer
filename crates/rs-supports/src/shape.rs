//! Closed meshes for the parts supports are made of.
//!
//! Every part is a [`Tube`]: a fan around a start apex, rings of vertices,
//! and a fan around an end apex. The templates are built in a Y-up
//! template space: lathe rings at angles `θ_k = 2πk/n` placed at
//! `(r·sin θ, y, r·cos θ)`. Facet counts and vertex angles decide which
//! pixels a thin support lights, so they are fixed exactly; callers then
//! turn and place a template with [`Tube::transform`].

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use rs_mesh::{Mat4, Mesh, Vec3};

/// A closed tube: fans around `start` and `end`, quads between rings.
/// Rings have equal vertex counts and matching vertex order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tube {
    pub start: Vec3,
    pub rings: Vec<Vec<Vec3>>,
    pub end: Vec3,
}

fn lathe_ring(y: f64, r: f64, n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|k| {
            let t = TAU * k as f64 / n as f64;
            Vec3::new(r * t.sin(), y, r * t.cos())
        })
        .collect()
}

impl Tube {
    /// A capsule: a cone from radius `r_top` at
    /// `y = height/2` to `r_bottom` at `−height/2`, closed by sphere caps
    /// that meet it tangentially (or flat ends), axis +Y.
    #[allow(clippy::too_many_arguments)]
    pub fn capsule(
        r_top: f64,
        r_bottom: f64,
        height: f64,
        radial: usize,
        caps_top: usize,
        caps_bottom: usize,
        top_flat: bool,
        bottom_flat: bool,
    ) -> Self {
        let caps_top = if top_flat { 1 } else { caps_top.max(1) };
        let caps_bottom = if bottom_flat { 1 } else { caps_bottom.max(1) };
        let hh = height / 2.0;
        let alpha = {
            let a = ((r_bottom - r_top) / height).acos();
            if a.is_nan() { 0.0 } else { a }
        };
        let (sin_a, cos_a) = alpha.sin_cos();
        let mut rows: Vec<(f64, f64)> = Vec::new();
        for y in 0..=caps_top {
            let a = FRAC_PI_2 - alpha * (y as f64 / caps_top as f64);
            let yy = if top_flat { hh } else { hh + a.sin() * r_top };
            rows.push((yy, a.cos() * r_top));
        }
        let cone_height = height + cos_a * r_top - cos_a * r_bottom;
        let torso_y = if top_flat || bottom_flat {
            hh - cone_height
        } else {
            hh + cos_a * r_top - cone_height
        };
        rows.push((torso_y, sin_a * r_bottom));
        for y in 1..=caps_bottom {
            let a = FRAC_PI_2 - alpha - (PI - alpha) * (y as f64 / caps_bottom as f64);
            let yy = if bottom_flat {
                -hh
            } else {
                -hh + a.sin() * r_bottom
            };
            rows.push((yy, a.cos() * r_bottom));
        }
        // First and last rows have radius cos(±π/2) ≈ 0: the poles.
        let (first, last) = (rows[0].0, rows[rows.len() - 1].0);
        let rings = rows[1..rows.len() - 1]
            .iter()
            .map(|&(y, r)| lathe_ring(y, r, radial))
            .collect();
        Self {
            start: Vec3::new(0.0, first, 0.0),
            rings,
            end: Vec3::new(0.0, last, 0.0),
        }
    }

    /// A cylinder: radius `r_top` at `y = height/2`,
    /// `r_bottom` at `−height/2`, flat ends.
    pub fn cylinder(r_top: f64, r_bottom: f64, height: f64, radial: usize) -> Self {
        let hh = height / 2.0;
        Self {
            start: Vec3::new(0.0, hh, 0.0),
            rings: vec![
                lathe_ring(hh, r_top, radial),
                lathe_ring(-hh, r_bottom, radial),
            ],
            end: Vec3::new(0.0, -hh, 0.0),
        }
    }

    /// A UV sphere, `segments` both ways.
    pub fn sphere(radius: f64, segments: usize) -> Self {
        let rings = (1..segments)
            .map(|j| {
                let t = PI * j as f64 / segments as f64;
                (0..segments)
                    .map(|k| {
                        let f = TAU * k as f64 / segments as f64;
                        Vec3::new(
                            -radius * f.cos() * t.sin(),
                            radius * t.cos(),
                            radius * f.sin() * t.sin(),
                        )
                    })
                    .collect()
            })
            .collect();
        Self {
            start: Vec3::new(0.0, radius, 0.0),
            rings,
            end: Vec3::new(0.0, -radius, 0.0),
        }
    }

    /// A polygon (star-shaped from the origin) extruded along +Z from 0 to
    /// `depth`, the far end scaled by `end_scale`.
    pub fn extrude(points: &[(f64, f64)], depth: f64, end_scale: f64) -> Self {
        let ring = |z: f64, s: f64| {
            points
                .iter()
                .map(|&(x, y)| Vec3::new(x * s, y * s, z))
                .collect()
        };
        Self {
            start: Vec3::ZERO,
            rings: vec![ring(0.0, 1.0), ring(depth, end_scale)],
            end: Vec3::new(0.0, 0.0, depth),
        }
    }

    /// Two polygons in planes `z = 0` (`bottom`) and `z = height` (`top`)
    /// around the origin, joined side to side.
    pub fn loft(bottom: &[(f64, f64)], top: &[(f64, f64)], height: f64) -> Self {
        let ring =
            |pts: &[(f64, f64)], z: f64| pts.iter().map(|&(x, y)| Vec3::new(x, y, z)).collect();
        Self {
            start: Vec3::ZERO,
            rings: vec![ring(bottom, 0.0), ring(top, height)],
            end: Vec3::new(0.0, 0.0, height),
        }
    }

    pub fn transform(mut self, m: &Mat4) -> Self {
        self.start = m.transform_point(self.start);
        self.end = m.transform_point(self.end);
        for p in self.rings.iter_mut().flatten() {
            *p = m.transform_point(*p);
        }
        self
    }
}

pub(crate) fn rot_x(a: f64) -> Mat4 {
    Mat4::rotation(Vec3::X, a)
}

pub(crate) fn rot_y(a: f64) -> Mat4 {
    Mat4::rotation(Vec3::Y, a)
}

pub(crate) fn translate(x: f64, y: f64, z: f64) -> Mat4 {
    Mat4::translation(Vec3::new(x, y, z))
}

fn basis(x: Vec3, y: Vec3, z: Vec3) -> Mat4 {
    Mat4([
        [x.x, y.x, z.x, 0.0],
        [x.y, y.y, z.y, 0.0],
        [x.z, y.z, z.z, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// The shortest rotation taking `from` onto `to` (both unit).
pub(crate) fn from_unit_vectors(from: Vec3, to: Vec3) -> Mat4 {
    let r = from.dot(to) + 1.0;
    let (x, y, z, w) = if r < f64::EPSILON {
        if from.x.abs() > from.z.abs() {
            (-from.y, from.x, 0.0, 0.0)
        } else {
            (0.0, -from.z, from.y, 0.0)
        }
    } else {
        let c = from.cross(to);
        (c.x, c.y, c.z, r)
    };
    let l = (x * x + y * y + z * z + w * w).sqrt();
    let (x, y, z, w) = (x / l, y / l, z / l, w / l);
    Mat4([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
            0.0,
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
            0.0,
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
            0.0,
        ],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// A look-at rotation: local +Z along `dir`, X = `up × Z`.
pub(crate) fn look_at(dir: Vec3, up: Vec3) -> Mat4 {
    let mut z = dir.normalized();
    if z == Vec3::ZERO {
        z = Vec3::Z;
    }
    let mut x = up.cross(z);
    if x.length() == 0.0 {
        if up.z.abs() == 1.0 {
            z.x += 0.0001;
        } else {
            z.z += 0.0001;
        }
        z = z.normalized();
        x = up.cross(z);
    }
    let x = x.normalized();
    basis(x, z.cross(x), z)
}

/// Accumulates closed parts into one indexed mesh.
#[derive(Default)]
pub(crate) struct MeshBuilder {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl MeshBuilder {
    fn vertex(&mut self, p: Vec3) -> u32 {
        self.positions.push(p.to_f32());
        (self.positions.len() - 1) as u32
    }

    pub fn add_some(&mut self, t: Option<Tube>) {
        if let Some(t) = t {
            self.add(&t);
        }
    }

    /// Adds `t` wound outward (the winding is chosen from its volume, so
    /// mirrored placements stay outward).
    pub fn add(&mut self, t: &Tube) {
        let Some(n) = t.rings.first().map(Vec::len) else {
            return;
        };
        if n < 3 || t.rings.iter().any(|r| r.len() != n) {
            return;
        }
        let first_tri = self.triangles.len();
        let start = self.vertex(t.start);
        let rings: Vec<u32> = t
            .rings
            .iter()
            .map(|r| {
                let first = self.positions.len() as u32;
                for &p in r {
                    self.vertex(p);
                }
                first
            })
            .collect();
        let end = self.vertex(t.end);
        let n = n as u32;
        let r0 = rings[0];
        for k in 0..n {
            self.triangles.push([start, r0 + (k + 1) % n, r0 + k]);
        }
        for w in rings.windows(2) {
            let (a, b) = (w[0], w[1]);
            for k in 0..n {
                let k1 = (k + 1) % n;
                self.triangles.push([a + k, a + k1, b + k1]);
                self.triangles.push([a + k, b + k1, b + k]);
            }
        }
        let rl = rings[rings.len() - 1];
        for k in 0..n {
            self.triangles.push([end, rl + k, rl + (k + 1) % n]);
        }
        let volume: f64 = self.triangles[first_tri..]
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| Vec3::from_f32(self.positions[i as usize]));
                a.dot(b.cross(c))
            })
            .sum();
        if volume < 0.0 {
            for t in &mut self.triangles[first_tri..] {
                t.swap(1, 2);
            }
        }
    }

    pub fn into_mesh(self) -> Mesh {
        Mesh::new(self.positions, self.triangles)
    }
}

/// The cross profile: a plus sign of half-extent `rad`, arms a third
/// as wide, counter-clockwise from `(rad/3, −rad)`.
pub(crate) fn cross_points(rad: f64) -> Vec<(f64, f64)> {
    let t = rad / 3.0;
    vec![
        (t, -rad),
        (t, -t),
        (rad, -t),
        (rad, t),
        (t, t),
        (t, rad),
        (-t, rad),
        (-t, t),
        (-rad, t),
        (-rad, -t),
        (-t, -t),
        (-t, -rad),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(t: &Tube) -> Mesh {
        let mut b = MeshBuilder::default();
        b.add(t);
        b.into_mesh()
    }

    fn closed(m: &Mesh) {
        let r = rs_mesh::analyze(m);
        assert_eq!(r.open_edges, 0, "{r:?}");
        assert_eq!(r.non_manifold_edges, 0, "{r:?}");
        assert_eq!(r.inconsistent_edges, 0, "{r:?}");
        assert!(m.signed_volume() > 0.0);
    }

    #[test]
    fn templates_are_closed_and_outward() {
        let mirrored = Mat4::scale(Vec3::new(-1.0, 1.0, 1.0)) * rot_y(0.3);
        for t in [
            Tube::capsule(0.15, 0.5, 2.0, 8, 4, 4, false, false),
            Tube::capsule(0.5, 0.45, 10.0, 8, 4, 4, true, false),
            Tube::capsule(0.5, 0.5, 0.6, 8, 1, 4, true, false),
            Tube::capsule(0.3, 0.3, 3.0, 4, 4, 2, false, true),
            Tube::cylinder(0.5, 0.4, 3.0, 8),
            Tube::sphere(0.5, 8),
            Tube::extrude(&cross_points(1.0), 2.0, 0.5),
            Tube::loft(
                &[(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)],
                &[(0.5, 0.0), (0.0, 0.5), (-0.5, 0.0), (0.0, -0.5)],
                1.0,
            ),
        ] {
            closed(&mesh(&t));
            closed(&mesh(&t.transform(&mirrored)));
        }
    }

    #[test]
    fn capsule_profile_is_as_expected() {
        // Equal radii: a flat-topped cylinder with a round end.
        let c = Tube::capsule(0.5, 0.5, 2.0, 8, 4, 4, true, false);
        assert_eq!(c.start, Vec3::new(0.0, 1.0, 0.0));
        assert!((c.end.y + 1.5).abs() < 1e-12);
        let v = mesh(&Tube::capsule(1.0, 1.0, 10.0, 8, 4, 4, true, true)).signed_volume();
        assert!((v - 10.0 * 2.0 * 2f64.sqrt()).abs() < 1e-4, "{v}");
        // First lathe vertex on +Z (θ = 0).
        assert!((c.rings[0][0] - Vec3::new(0.0, 1.0, 0.5)).length() < 1e-12);
    }

    #[test]
    fn placements_turn_templates_as_expected() {
        let q = from_unit_vectors(Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
        assert!(
            (q.transform_vector(Vec3::new(0.0, -1.0, 0.0)) - Vec3::new(0.0, 0.0, -1.0)).length()
                < 1e-12
        );
        let q = from_unit_vectors(Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert!((q.transform_vector(Vec3::new(0.0, -1.0, 0.0)) - Vec3::Y).length() < 1e-12);
        let l = look_at(Vec3::Z, Vec3::Y);
        assert!((l.transform_vector(Vec3::X) - Vec3::X).length() < 1e-12);
        let l = look_at(Vec3::Y, Vec3::Y);
        assert!((l.transform_vector(Vec3::Z) - Vec3::Y).length() < 1e-3);
    }
}
