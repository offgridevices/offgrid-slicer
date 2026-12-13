//! Whether a model fits in the printer, and the smallest tilt that makes
//! a model too big as it stands fit (a long part stood up on a slant
//! across the build volume).

use rayon::prelude::*;
use rs_mesh::{Mat4, Mesh, Vec3};

use crate::arrange::convex_hull;
use crate::features::fibonacci_sphere;
use crate::rotation::rotation_for_down;

/// The space a model may take, mm: `width` along X, `depth` along Y and
/// `height`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub width: f64,
    pub depth: f64,
    pub height: f64,
}

/// Directions a model's outline is sampled in.
const OUTLINE_DIRECTIONS: usize = 512;
/// Tilts tried first when searching for one that fits.
const TILTS: usize = 4096;
/// Turns about Z tried per tilt: every half degree over half a turn.
const TURN_STEPS: usize = 360;
/// The most promising tilts searched more finely when none of the first
/// ones fit.
const REFINED: usize = 8;

/// A model's points, and its outermost ones: for each of many directions,
/// the point that reaches furthest that way. Turned, the outermost points
/// span nearly the same box as the whole model at a fraction of the cost;
/// an orientation they say fits is then checked on every point.
#[derive(Debug, Clone)]
pub struct Outline {
    outer: Vec<Vec3>,
    all: Vec<Vec3>,
}

/// How far a set of points sticks out of a [`Room`] at one orientation,
/// with the best turn about Z.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Overflow {
    /// The most it sticks out along any axis, mm; 0 or less fits.
    mm: f64,
    /// The turn about Z, degrees: the one closest to none that fits, or
    /// else the one that sticks out least.
    turn_deg: f64,
}

fn overflow(points: &[Vec3], rotation: &Mat4, room: Room) -> Overflow {
    if points.is_empty() {
        return Overflow {
            mm: f64::NEG_INFINITY,
            turn_deg: 0.0,
        };
    }
    let pts: Vec<Vec3> = points
        .iter()
        .map(|p| rotation.transform_vector(*p))
        .collect();
    let (lo, hi) = pts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
            (l.min(p.z), h.max(p.z))
        });
    let over_z = hi - lo - room.height;
    let hull = convex_hull(&pts.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>());
    let over_xy = |deg: f64| {
        let (sn, cs) = deg.to_radians().sin_cos();
        let (mut x0, mut x1, mut y0, mut y1) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for [x, y] in &hull {
            let (u, v) = (x * cs - y * sn, x * sn + y * cs);
            (x0, x1, y0, y1) = (x0.min(u), x1.max(u), y0.min(v), y1.max(v));
        }
        (x1 - x0 - room.width).max(y1 - y0 - room.depth)
    };
    // Turns in (−90°, 90°], nearest to none first: a half turn spans the
    // same box.
    let mut turns: Vec<f64> = (0..TURN_STEPS)
        .map(|k| -90.0 + 180.0 * (k + 1) as f64 / TURN_STEPS as f64)
        .collect();
    turns.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
    let mut best = (f64::INFINITY, 0.0);
    for &t in &turns {
        let o = over_xy(t);
        if o <= 0.0 {
            return Overflow {
                mm: over_z.max(o),
                turn_deg: t,
            };
        }
        if o < best.0 {
            best = (o, t);
        }
    }
    // None fits: look between the steps around the best.
    let step = 180.0 / TURN_STEPS as f64;
    for k in -10..=10 {
        let t = best.1 + step * f64::from(k) / 10.0;
        let o = over_xy(t);
        if o < best.0 {
            best = (o, t);
        }
    }
    Overflow {
        mm: over_z.max(best.0),
        turn_deg: best.1,
    }
}

impl Outline {
    pub fn of(mesh: &Mesh) -> Self {
        let all: Vec<Vec3> = mesh
            .positions
            .iter()
            .map(|&[x, y, z]| Vec3::new(f64::from(x), f64::from(y), f64::from(z)))
            .filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
            .collect();
        let mut outer: Vec<Vec3> = if all.is_empty() {
            Vec::new()
        } else {
            fibonacci_sphere(OUTLINE_DIRECTIONS)
                .par_iter()
                .map(|d| {
                    all.iter()
                        .copied()
                        .max_by(|a, b| a.dot(*d).total_cmp(&b.dot(*d)))
                        .unwrap_or(Vec3::ZERO)
                })
                .collect()
        };
        outer.sort_by(|a, b| {
            a.x.total_cmp(&b.x)
                .then(a.y.total_cmp(&b.y))
                .then(a.z.total_cmp(&b.z))
        });
        outer.dedup();
        Self { outer, all }
    }

    /// The turn about Z, in degrees, closest to none, that makes the model
    /// turned by `rotation` fit `room`; `None` if no turn does.
    pub fn turn_to_fit(&self, rotation: &Mat4, room: Room) -> Option<f64> {
        if overflow(&self.outer, rotation, room).mm > 0.0 {
            return None;
        }
        let exact = overflow(&self.all, rotation, room);
        (exact.mm <= 0.0).then_some(exact.turn_deg)
    }

    /// Whether the model turned by `rotation` fits `room` with some turn
    /// about Z, judged by its outermost points (quick, and at most a
    /// fraction of a millimetre generous).
    pub fn roughly_fits(&self, rotation: &Mat4, room: Room) -> bool {
        overflow(&self.outer, rotation, room).mm <= 0.0
    }

    /// `rotation` with the turn about Z that makes the model fit `room`
    /// (the smallest), if one does.
    fn turned(&self, rotation: &Mat4, room: Room) -> Option<Mat4> {
        self.turn_to_fit(rotation, room)
            .map(|t| Mat4::rotation(Vec3::Z, t.to_radians()) * *rotation)
    }

    /// The smallest change to `rotation` that makes the model fit `room`:
    /// as it is if it fits, else turned about Z, else tilted as little as
    /// will do and turned. Returns the new rotation (to replace
    /// `rotation`); `None` if nothing fits.
    pub fn fitting_rotation(&self, rotation: &Mat4, room: Room) -> Option<Mat4> {
        if let Some(r) = self.turned(rotation, room) {
            return Some(r);
        }
        let tilted = |d: Vec3| rotation_for_down(d) * *rotation;
        // Down directions in the turned frame, least tilt first.
        let mut downs = fibonacci_sphere(TILTS);
        downs.sort_by(|a, b| a.z.total_cmp(&b.z));
        let coarse: Vec<(Vec3, f64)> = downs
            .par_iter()
            .map(|d| (*d, overflow(&self.outer, &tilted(*d), room).mm))
            .collect();
        for (d, _) in coarse.iter().filter(|(_, o)| *o <= 0.0) {
            if let Some(r) = self.turned(&tilted(*d), room) {
                return Some(r);
            }
        }
        // None of those: search finely around the few that came closest.
        let mut seeds: Vec<(Vec3, f64)> = Vec::new();
        let mut by_overflow = coarse;
        by_overflow.sort_by(|a, b| a.1.total_cmp(&b.1));
        let apart = 5f64.to_radians().cos();
        for s in by_overflow {
            if seeds.len() >= REFINED {
                break;
            }
            if seeds.iter().all(|t| t.0.dot(s.0) < apart) {
                seeds.push(s);
            }
        }
        let mut found: Vec<(f64, Mat4)> = seeds
            .into_par_iter()
            .filter_map(|(d, o)| {
                let d = self.refine(d, o, rotation, room)?;
                let r = self.turned(&tilted(d), room)?;
                Some((-d.z, r))
            })
            .collect();
        // Least tilt: down closest to straight down.
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().next().map(|(_, r)| r)
    }

    /// Walk down direction `d` (sticking out `over` mm) towards less
    /// overflow in ever smaller steps; the first direction that fits.
    fn refine(&self, mut d: Vec3, mut over: f64, rotation: &Mat4, room: Room) -> Option<Vec3> {
        let mut step = 2f64.to_radians();
        let min_step = 0.01f64.to_radians();
        let at = |d: Vec3| overflow(&self.outer, &(rotation_for_down(d) * *rotation), room).mm;
        for _ in 0..400 {
            if over <= 0.0 {
                return Some(d);
            }
            if step < min_step {
                return None;
            }
            let side = if d.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            let e1 = d.cross(side).normalized();
            let e2 = d.cross(e1);
            let (s, c) = step.sin_cos();
            let best = (0..8)
                .map(|k| {
                    let (ps, pc) = (f64::from(k) * std::f64::consts::FRAC_PI_4).sin_cos();
                    let n = (d * c + (e1 * pc + e2 * ps) * s).normalized();
                    (n, at(n))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            if best.1 < over {
                (d, over) = best;
            } else {
                step *= 0.5;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn extent(o: &Outline, r: &Mat4) -> Vec3 {
        let pts: Vec<Vec3> = o.all.iter().map(|p| r.transform_vector(*p)).collect();
        let inf = f64::INFINITY;
        let lo = pts.iter().fold(Vec3::new(inf, inf, inf), |a, p| a.min(*p));
        let hi = pts
            .iter()
            .fold(Vec3::new(-inf, -inf, -inf), |a, p| a.max(*p));
        hi - lo
    }

    /// A 1U, 10-inch rack panel (44.45 × 254 × 103 mm) is longer than a
    /// Saturn 4 Ultra's plate diagonal and taller than it is high, but fits
    /// tilted across the build volume, with a few millimetres to spare.
    #[test]
    fn a_rack_panel_too_long_for_the_plate_fits_tilted() {
        let panel = cuboid(Vec3::ZERO, Vec3::new(44.45, 254.0, 103.0));
        let o = Outline::of(&panel);
        let room = Room {
            width: 218.88 - 9.0,
            depth: 122.88 - 9.0,
            height: 220.0 - 5.0,
        };
        assert!(!o.roughly_fits(&Mat4::IDENTITY, room));
        let up = Mat4::rotation(Vec3::X, std::f64::consts::FRAC_PI_2);
        assert!(o.turn_to_fit(&up, room).is_none(), "254 mm stood up");
        let r = o
            .fitting_rotation(&Mat4::IDENTITY, room)
            .expect("fits tilted");
        let e = extent(&o, &r);
        assert!(e.x <= room.width + 1e-6, "{e:?}");
        assert!(e.y <= room.depth + 1e-6, "{e:?}");
        assert!(e.z <= room.height + 1e-6, "{e:?}");
        // 400 mm long can never fit.
        let huge = Outline::of(&cuboid(Vec3::ZERO, Vec3::new(150.0, 400.0, 150.0)));
        assert!(huge.fitting_rotation(&Mat4::IDENTITY, room).is_none());
    }

    /// A model that fits keeps its rotation; one that fits only turned is
    /// turned, not tilted.
    #[test]
    fn fitting_changes_as_little_as_it_can() {
        let room = Room {
            width: 200.0,
            depth: 100.0,
            height: 200.0,
        };
        let small = Outline::of(&cuboid(Vec3::ZERO, Vec3::new(50.0, 50.0, 50.0)));
        let r = small.fitting_rotation(&Mat4::IDENTITY, room).unwrap();
        assert!((r.0[0][0] - 1.0).abs() < 1e-9 && (r.0[2][2] - 1.0).abs() < 1e-9);
        // 150 mm along Y: fits turned a quarter, flat as it was.
        let long = Outline::of(&cuboid(Vec3::ZERO, Vec3::new(20.0, 150.0, 20.0)));
        let r = long.fitting_rotation(&Mat4::IDENTITY, room).unwrap();
        assert!((r.0[2][2] - 1.0).abs() < 1e-9, "not tilted: {r:?}");
        let e = extent(&long, &r);
        assert!(e.x <= 200.0 && e.y <= 100.0, "{e:?}");
    }
}
