//! The standard orientation: of a short list of ways up, the one that leaves
//! the least surface needing support.
//!
//! The list is built in the model's **principal frame** (the axes of its
//! area-weighted spread, so it follows the model's shape rather than how the
//! file happened to be saved):
//!
//! 1. the frame's third axis, up;
//! 2. each of the [`FLAT_AREAS`] largest flat areas laid face down (faces
//!    grouped by normal in 0.001 steps);
//! 3. the six axis directions;
//! 4. the twelve directions halfway between two axes: 45° tilts.
//!
//! Each way up is scored by the area of the faces that need support:
//! faces turned down within the overhang angle of straight down, and, when
//! the part stands on supports, faces lying on its bottom (within a
//! thousandth of the model's size). On the plate, faces lying on the bottom
//! need nothing. The first lowest score wins, so ties keep list order.
//!
//! A flat area tilted by exactly the overhang angle drops out of the count.
//! That is why this rule prefers about 45° tilts on most models: they cut
//! the peel area of flat parts and keep support marks off them.

use std::collections::HashMap;

use rayon::prelude::*;
use rs_mesh::Vec3;

use crate::features::{Face, Prepared};

/// How many of the largest flat areas are tried face down.
pub const FLAT_AREAS: usize = 12;

/// A face that is turned down by less than this past the overhang angle
/// still counts as needing support (about 6e-9°): keeps faces tilted to
/// exactly the angle out of the count despite rounding.
const ANGLE_SLACK: f64 = 1e-10;

/// Relative gap below which two spreads count as equal and the principal
/// axes as undefined (the model's own axes are used then).
const EQUAL_SPREAD: f64 = 0.005;

/// The rule, prepared for one mesh and its settings.
pub(crate) struct Standard<'a> {
    prepared: &'a Prepared,
    /// Rows: the principal axes (model frame), largest spread first.
    frame: [Vec3; 3],
    /// Faces within this of the lowest point lie on the bottom, mm.
    bottom_mm: f64,
    /// Faces whose normal has a dot product with "up" below this need
    /// support.
    need_below: f64,
    /// Faces lying on the bottom need support (the part stands on
    /// supports).
    on_supports: bool,
}

impl<'a> Standard<'a> {
    pub fn new(prepared: &'a Prepared, overhang_angle_deg: f64, on_supports: bool) -> Self {
        let frame = principal_frame(prepared.positions(), prepared.faces());
        let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
        let mut hi = -lo;
        for p in prepared.positions() {
            let q = to_frame(&frame, *p);
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let angle = overhang_angle_deg.clamp(0.0, 90.0).to_radians();
        Self {
            prepared,
            frame,
            bottom_mm: ((hi - lo).length() * 1e-3).max(1e-4),
            need_below: -angle.cos(),
            on_supports,
        }
    }

    /// The candidate ways up (model frame, unit), in list order.
    pub fn candidates(&self) -> Vec<Vec3> {
        let mut list: Vec<Vec3> = vec![Vec3::Z];
        let mut add = |d: Vec3| {
            let len2 = d.dot(d);
            if len2 < 1e-12 {
                return;
            }
            let d = d / len2.sqrt();
            if list.iter().all(|e| {
                let gap = *e - d;
                gap.dot(gap) > 1e-8 * e.dot(*e).min(1.0)
            }) {
                list.push(d);
            }
        };
        for n in self.flat_areas(FLAT_AREAS) {
            add(-n);
        }
        for axis in [Vec3::Z, Vec3::X, Vec3::Y] {
            add(axis);
            add(-axis);
        }
        let h = std::f64::consts::FRAC_1_SQRT_2;
        for z in [h, -h] {
            for d in [
                Vec3::new(h, 0.0, z),
                Vec3::new(-h, 0.0, z),
                Vec3::new(0.0, h, z),
                Vec3::new(0.0, -h, z),
            ] {
                add(d);
            }
        }
        for (x, y) in [(h, h), (-h, h), (h, -h), (-h, -h)] {
            add(Vec3::new(x, y, 0.0));
        }
        list.into_iter()
            .map(|d| from_frame(&self.frame, d))
            .collect()
    }

    /// Normals (principal frame) of the `count` largest flat areas, largest
    /// first; each the normal of the area's first face.
    fn flat_areas(&self, count: usize) -> Vec<Vec3> {
        let mut cells: HashMap<[i32; 3], (f64, usize, Vec3)> = HashMap::new();
        for (i, f) in self.prepared.faces().iter().enumerate() {
            let n = to_frame(&self.frame, f.normal);
            // Truncated towards zero, so the cells around 0 are twice as
            // wide; matches grouping by the leading digits.
            let key = [n.x, n.y, n.z].map(|v| (v * 1000.0) as i32);
            cells.entry(key).or_insert((0.0, i, n)).0 += f.area;
        }
        let mut v: Vec<(f64, usize, Vec3)> = cells.into_values().collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        v.into_iter().take(count).map(|c| c.2).collect()
    }

    /// Area (mm²) of the faces that need support with `up` (model frame,
    /// unit) pointing up.
    pub fn score(&self, up: Vec3) -> f64 {
        let h: Vec<f64> = self
            .prepared
            .positions()
            .iter()
            .map(|p| p.dot(up))
            .collect();
        let low = h.iter().copied().fold(f64::MAX, f64::min);
        let bottom = low + self.bottom_mm;
        let limit = self.need_below - ANGLE_SLACK;
        self.prepared
            .faces()
            .iter()
            .filter(|f| {
                let top = f.v.iter().map(|&i| h[i as usize]).fold(f64::MIN, f64::max);
                let on_bottom = top < bottom;
                let overhang = f.normal.dot(up) < limit;
                if self.on_supports {
                    on_bottom || overhang
                } else {
                    overhang && !on_bottom
                }
            })
            .map(|f| f.area)
            .sum()
    }

    /// Every candidate with its score, in list order.
    pub fn ranked(&self) -> Vec<(Vec3, f64)> {
        self.candidates()
            .into_par_iter()
            .map(|up| (up, self.score(up)))
            .collect()
    }
}

/// Of `ranked`, the index of the first lowest score (later candidates must
/// beat it by more than a billionth of a mm²).
pub(crate) fn first_best(ranked: &[(Vec3, f64)]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, &(_, s)) in ranked.iter().enumerate() {
        if best.is_none_or(|(_, b)| s < b - 1e-9) {
            best = Some((i, s));
        }
    }
    best.map(|b| b.0)
}

fn to_frame(frame: &[Vec3; 3], v: Vec3) -> Vec3 {
    Vec3::new(frame[0].dot(v), frame[1].dot(v), frame[2].dot(v))
}

fn from_frame(frame: &[Vec3; 3], v: Vec3) -> Vec3 {
    frame[0] * v.x + frame[1] * v.y + frame[2] * v.z
}

/// The principal axes of the faces' area-weighted centroids, largest spread
/// first, as the rows of a right-handed frame. Each axis points to the side
/// the model reaches further (positive third moment). When two spreads are
/// within [`EQUAL_SPREAD`] of each other the axes are not defined by the
/// shape and the model's own axes are used.
fn principal_frame(pos: &[Vec3], faces: &[Face]) -> [Vec3; 3] {
    const OWN: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
    let centroid = |f: &Face| f.v.iter().fold(Vec3::ZERO, |a, &i| a + pos[i as usize]) / 3.0;
    let total: f64 = faces.iter().map(|f| f.area).sum();
    if total <= 0.0 {
        return OWN;
    }
    let mean = faces
        .iter()
        .fold(Vec3::ZERO, |a, f| a + centroid(f) * f.area)
        / total;
    let mut cov = [[0.0f64; 3]; 3];
    for f in faces {
        let d = centroid(f) - mean;
        for (r, row) in cov.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v += f.area * d[r] * d[c];
            }
        }
    }
    for v in cov.iter_mut().flatten() {
        *v /= total;
    }
    let (values, vectors) = symmetric_eigen(cov);
    let [l0, l1, l2] = values;
    if l2 <= 1e-12 || (l1 - l0) / l2 < EQUAL_SPREAD || (l2 - l1) / l2 < EQUAL_SPREAD {
        return OWN;
    }
    let moment = |axis: Vec3| -> f64 {
        faces
            .iter()
            .map(|f| {
                let t = axis.dot(centroid(f) - mean);
                f.area * t * t * t
            })
            .sum()
    };
    // Largest spread first; each axis turned towards its longer side when
    // the skew says which that is.
    let mut axes = [vectors[2], vectors[1], vectors[0]];
    let spreads = [l2, l1, l0];
    let mut decided = [false; 3];
    for i in 0..3 {
        let skew = moment(axes[i]) / (spreads[i].max(0.0).sqrt().powi(3) * total);
        decided[i] = skew.abs() >= 1e-6;
        if skew < 0.0 && decided[i] {
            axes[i] = -axes[i];
        }
    }
    if axes[0].dot(axes[1].cross(axes[2])) < 0.0 {
        // Turn the least decided axis round: an undecided one, smallest
        // spread first, else the one with the weakest skew.
        let flip = if !decided[2] {
            2
        } else if !decided[1] {
            1
        } else if !decided[0] {
            0
        } else {
            let m = axes.map(|a| moment(a).abs());
            if m[2] <= m[0] && m[2] <= m[1] {
                2
            } else if m[0] < m[1] || m[2] < m[1] {
                0
            } else {
                1
            }
        };
        axes[flip] = -axes[flip];
    }
    axes
}

/// Eigenvalues (ascending) and unit eigenvectors of a symmetric 3 × 3
/// matrix, by cyclic Jacobi rotations.
fn symmetric_eigen(m: [[f64; 3]; 3]) -> ([f64; 3], [Vec3; 3]) {
    let mut a = m;
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let scale = a.iter().flatten().fold(0.0f64, |s, x| s.max(x.abs()));
    if scale > 0.0 {
        for _ in 0..50 {
            let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
            if off <= 1e-15 * scale {
                break;
            }
            for (p, q) in [(0, 1), (0, 2), (1, 2)] {
                if a[p][q].abs() <= 1e-300 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for row in a.iter_mut() {
                    let (akp, akq) = (row[p], row[q]);
                    row[p] = c * akp - s * akq;
                    row[q] = s * akp + c * akq;
                }
                for k in 0..3 {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for row in v.iter_mut() {
                    let (vp, vq) = (row[p], row[q]);
                    row[p] = c * vp - s * vq;
                    row[q] = s * vp + c * vq;
                }
            }
        }
    }
    let mut order = [0usize, 1, 2];
    order.sort_by(|&i, &j| a[i][i].total_cmp(&a[j][j]));
    let values = order.map(|i| a[i][i]);
    let vectors = order.map(|i| Vec3::new(v[0][i], v[1][i], v[2][i]).normalized());
    (values, vectors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eigen_of_a_rotated_diagonal() {
        let r = rs_mesh::Mat4::rotation(Vec3::new(1.0, 2.0, 3.0).normalized(), 0.7);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| r.transform_vector(a));
        let vals = [3.0, 1.0, 2.0];
        let mut m = [[0.0; 3]; 3];
        for (a, l) in axes.iter().zip(vals) {
            for (i, row) in m.iter_mut().enumerate() {
                for (j, x) in row.iter_mut().enumerate() {
                    *x += l * a[i] * a[j];
                }
            }
        }
        let (values, vectors) = symmetric_eigen(m);
        for (got, want) in values.iter().zip([1.0, 2.0, 3.0]) {
            assert!((got - want).abs() < 1e-12, "{values:?}");
        }
        for (v, a) in vectors.iter().zip([axes[1], axes[2], axes[0]]) {
            assert!(v.dot(a).abs() > 1.0 - 1e-12, "{v:?} vs {a:?}");
        }
    }

    #[test]
    fn first_best_keeps_list_order_on_ties() {
        let r = [(Vec3::X, 5.0), (Vec3::Y, 2.0), (Vec3::Z, 2.0 - 1e-12)];
        assert_eq!(first_best(&r), Some(1));
        assert_eq!(first_best(&[]), None);
    }
}
