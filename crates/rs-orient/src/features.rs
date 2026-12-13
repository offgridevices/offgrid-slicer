//! Geometry measured for one candidate orientation, and the feature vector
//! scorers read.
//!
//! An orientation is named by its **down direction**: the model-frame unit
//! vector that will point at the build plate (−Z). Everything here works in
//! the model's own frame, so one BVH serves every candidate.

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh, Vec3};

/// Length of the feature vector.
pub const FEATURE_COUNT: usize = 8;

/// One candidate's features, in the documented order (see [`FEATURE_NAMES`]).
pub type FeatureVector = [f64; FEATURE_COUNT];

/// Feature names, in vector order.
pub const FEATURE_NAMES: [&str; FEATURE_COUNT] = [
    "overhang_area",
    "support_volume",
    "support_on_model",
    "peak_cross_section",
    "minima",
    "height",
    "suction_cups",
    "plate_contact",
];

/// Faces closer than this to the lowest point count as touching the plate.
pub const PLATE_CONTACT_MM: f64 = 0.2;

/// Height bins for the cross-section profile.
const PROFILE_BINS: usize = 128;

/// Physical measurements for one orientation.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Metrics {
    /// Horizontal (projected) area of downward surfaces flatter than the
    /// overhang angle: what the supports have to hold up.
    pub overhang_area_mm2: f64,
    /// Estimated support volume: projected overhang area × the length of a
    /// support dropped straight down to the plate (or onto the model).
    pub support_volume_mm3: f64,
    /// Part of the overhang area whose supports land on the model (marks on
    /// the surface).
    pub support_on_model_mm2: f64,
    /// Largest horizontal cross-section (peel force).
    pub peak_cross_section_mm2: f64,
    /// Vertices lower than all their neighbours: points that start a new
    /// island and need their own support.
    pub minima: u32,
    /// Height of the model itself (without the lift).
    pub height_mm: f64,
    /// Projected area of upward-facing floors inside cavities that are
    /// closed all around and open towards the vat (suction cups).
    pub suction_cup_area_mm2: f64,
    /// Projected area of faces within [`PLATE_CONTACT_MM`] of the lowest
    /// point and facing down.
    pub plate_contact_mm2: f64,
}

/// Mesh-size constants that make features scale-free. Both are rotation
/// invariant, so candidates are compared fairly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Total surface area (mm²).
    pub area_mm2: f64,
    /// Diameter of the sphere around the bounding-box centre that holds the
    /// model (mm).
    pub diameter_mm: f64,
}

impl Metrics {
    /// The feature vector (see the crate docs for the definitions).
    pub fn features(&self, s: &Scale) -> FeatureVector {
        let a = s.area_mm2.max(1e-12);
        let d = s.diameter_mm.max(1e-12);
        [
            self.overhang_area_mm2 / a,
            self.support_volume_mm3 / (a * d),
            self.support_on_model_mm2 / a,
            self.peak_cross_section_mm2 / (d * d),
            f64::from(self.minima).ln_1p(),
            self.height_mm / d,
            self.suction_cup_area_mm2 / a,
            self.plate_contact_mm2 / a,
        ]
    }
}

/// Settings that change the measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeasureParams {
    /// Downward faces with cos(angle to straight down) above this need full
    /// support, below `cos_none` none; smooth in between.
    pub cos_full: f64,
    pub cos_none: f64,
    pub lift_mm: f64,
    pub support_samples: usize,
    pub suction_samples: usize,
}

impl MeasureParams {
    /// Support need ramps from full to none over ±`OVERHANG_RAMP_DEG`
    /// around the overhang angle, so a flat area tilted exactly to the
    /// angle is still penalised.
    pub fn new(
        overhang_angle_deg: f64,
        lift_mm: f64,
        support_samples: usize,
        suction_samples: usize,
    ) -> Self {
        let a = overhang_angle_deg.clamp(0.0, 90.0);
        Self {
            cos_full: (a - OVERHANG_RAMP_DEG).clamp(0.0, 90.0).to_radians().cos(),
            cos_none: (a + OVERHANG_RAMP_DEG).clamp(0.0, 90.0).to_radians().cos(),
            lift_mm,
            support_samples,
            suction_samples,
        }
    }

    /// Fraction of support a face needs, from `cos_down` = −n·up.
    fn support_need(&self, cos_down: f64) -> f64 {
        if cos_down >= self.cos_full {
            1.0
        } else if cos_down <= self.cos_none {
            0.0
        } else {
            let x = (cos_down - self.cos_none) / (self.cos_full - self.cos_none);
            x * x * (3.0 - 2.0 * x)
        }
    }
}

/// Half-width of the overhang-angle ramp (degrees).
pub const OVERHANG_RAMP_DEG: f64 = 10.0;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Face {
    pub v: [u32; 3],
    /// Unit normal.
    pub normal: Vec3,
    pub area: f64,
}

/// A mesh prepared for measuring many orientations.
pub(crate) struct Prepared {
    pos: Vec<Vec3>,
    faces: Vec<Face>,
    adj_start: Vec<u32>,
    adj: Vec<u32>,
    bvh: Bvh,
    pub scale: Scale,
}

impl Prepared {
    /// `None` when the mesh has no usable triangle.
    pub fn new(mesh: &Mesh) -> Option<Self> {
        let pos: Vec<Vec3> = mesh.positions.iter().map(|&p| Vec3::from_f32(p)).collect();
        let n = pos.len();
        let mut faces = Vec::with_capacity(mesh.triangles.len());
        for t in &mesh.triangles {
            if t.iter().any(|&i| i as usize >= n) {
                continue;
            }
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let cr = (b - a).cross(c - a);
            let len = cr.length();
            if !(len > 0.0 && len.is_finite()) {
                continue;
            }
            faces.push(Face {
                v: *t,
                normal: cr / len,
                area: len * 0.5,
            });
        }
        if faces.is_empty() {
            return None;
        }
        let area_mm2: f64 = faces.iter().map(|f| f.area).sum();
        let used: Vec<bool> = {
            let mut u = vec![false; n];
            for f in &faces {
                for &i in &f.v {
                    u[i as usize] = true;
                }
            }
            u
        };
        let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
        let mut hi = -lo;
        for (p, _) in pos.iter().zip(&used).filter(|(_, u)| **u) {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        let centre = (lo + hi) * 0.5;
        let radius = pos
            .iter()
            .zip(&used)
            .filter(|(_, u)| **u)
            .map(|(p, _)| (*p - centre).length())
            .fold(0.0, f64::max);
        let (adj_start, adj) = vertex_neighbours(n, &faces);
        let bvh = Bvh::build(mesh);
        Some(Self {
            pos,
            faces,
            adj_start,
            adj,
            bvh,
            scale: Scale {
                area_mm2,
                diameter_mm: (2.0 * radius).max(1e-9),
            },
        })
    }

    /// Vertex positions, model frame.
    pub fn positions(&self) -> &[Vec3] {
        &self.pos
    }

    /// The triangles with a positive, finite area.
    pub fn faces(&self) -> &[Face] {
        &self.faces
    }

    /// Unit normals of the largest flat regions, largest first (normals
    /// grouped in ~3° cells, area weighted).
    pub fn flat_normals(&self, count: usize) -> Vec<Vec3> {
        use std::collections::HashMap;
        let mut cells: HashMap<[i32; 3], (Vec3, f64)> = HashMap::new();
        for f in &self.faces {
            let n = f.normal;
            let key = [n.x, n.y, n.z].map(|v| (v * 20.0).round() as i32);
            let e = cells.entry(key).or_insert((Vec3::ZERO, 0.0));
            e.0 = e.0 + n * f.area;
            e.1 += f.area;
        }
        let mut v: Vec<(Vec3, f64)> = cells.into_values().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.into_iter()
            .map(|(n, _)| n.normalized())
            .filter(|n| n.length() > 0.5)
            .take(count)
            .collect()
    }

    /// Measure the orientation whose down direction is `down` (unit).
    pub fn measure(&self, down: Vec3, p: &MeasureParams) -> Metrics {
        let up = -down;
        let h: Vec<f64> = self.pos.iter().map(|v| v.dot(up)).collect();
        let (mut hmin, mut hmax) = (f64::MAX, f64::MIN);
        // Only vertices that belong to a triangle.
        for (hv, w) in h.iter().zip(self.adj_start.windows(2)) {
            if w[1] > w[0] {
                hmin = hmin.min(*hv);
                hmax = hmax.max(*hv);
            }
        }
        let on_plate = p.lift_mm <= 0.0;
        let plate = hmin - p.lift_mm.max(0.0);
        let span = (hmax - hmin).max(1e-9);
        let bin_w = span / PROFILE_BINS as f64;
        let mut profile = vec![0.0f64; PROFILE_BINS + 1];
        let mut m = Metrics {
            height_mm: hmax - hmin,
            ..Metrics::default()
        };
        // (triangle, projected area) of every face that needs supports.
        let mut overhangs: Vec<(u32, f64)> = Vec::new();
        let mut floors: Vec<(u32, f64)> = Vec::new();
        let cos_floor = 30f64.to_radians().cos();
        for (ti, f) in self.faces.iter().enumerate() {
            let c = f.normal.dot(up);
            let a = f.area;
            let hs = sorted3(f.v.map(|i| h[i as usize]));
            add_to_profile(&mut profile, hs, -c * a, hmin, bin_w);
            if c < 0.0 {
                let touching = c < -0.94 && hs[2] - hmin <= PLATE_CONTACT_MM;
                if touching {
                    m.plate_contact_mm2 += -c * a;
                }
                let need = p.support_need(-c);
                if need > 0.0 && !(on_plate && touching) {
                    m.overhang_area_mm2 += -c * a * need;
                    overhangs.push((ti as u32, -c * a * need));
                }
            } else if c > cos_floor && p.suction_samples > 0 {
                floors.push((ti as u32, c * a));
            }
        }
        // Cross-section area at height h = −∫(n·up) over the surface below h
        // (divergence theorem on the slab under h).
        let mut acc = 0.0;
        for v in &profile {
            acc += v;
            m.peak_cross_section_mm2 = m.peak_cross_section_mm2.max(acc);
        }
        m.minima = self.count_minima(&h, if on_plate { hmin } else { f64::MIN });
        let eps = 1e-6 * self.scale.diameter_mm;
        for (pt, _, w) in self.stratified(&overhangs, m.overhang_area_mm2, p.support_samples) {
            let hp = pt.dot(up);
            let reach = hp - plate;
            if reach <= eps {
                continue;
            }
            let length = match self.bvh.ray_cast(pt + down * eps, down, reach) {
                Some(hit) => {
                    m.support_on_model_mm2 += w;
                    hit.t
                }
                None => reach,
            };
            m.support_volume_mm3 += w * length;
        }
        if p.suction_samples > 0 {
            m.suction_cup_area_mm2 = self.suction(&floors, up, p.suction_samples);
        }
        m
    }

    fn count_minima(&self, h: &[f64], plate_level: f64) -> u32 {
        (0..self.pos.len())
            .filter(|&v| {
                let (s, e) = (self.adj_start[v] as usize, self.adj_start[v + 1] as usize);
                s < e
                    && h[v] > plate_level + PLATE_CONTACT_MM
                    // Ties broken by index, so a flat bottom counts once.
                    && self.adj[s..e]
                        .iter()
                        .all(|&o| (h[o as usize], o as usize) > (h[v], v))
            })
            .count() as u32
    }

    /// Area-stratified sample points over `faces` (triangle, weight):
    /// `(point, triangle, weight per sample)`.
    fn stratified(
        &self,
        faces: &[(u32, f64)],
        total: f64,
        samples: usize,
    ) -> Vec<(Vec3, u32, f64)> {
        let mut out = Vec::with_capacity(samples);
        if samples == 0 || total <= 0.0 {
            return out;
        }
        let step = total / samples as f64;
        let mut acc = 0.0;
        let mut next = 0.5 * step;
        for &(ti, w) in faces {
            acc += w;
            while next < acc && out.len() < samples {
                let k = out.len();
                let [a, b, c] = self.faces[ti as usize].v.map(|i| self.pos[i as usize]);
                let (mut u, mut v) = r2(k);
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                out.push((a + (b - a) * u + (c - a) * v, ti, step));
                next += step;
            }
        }
        out
    }

    /// Projected area of floors that are open above but walled in all
    /// around: a cup that seals against the vat film on every layer.
    fn suction(&self, floors: &[(u32, f64)], up: Vec3, samples: usize) -> f64 {
        let total: f64 = floors.iter().map(|f| f.1).sum();
        let reach = self.scale.diameter_mm;
        let eps = 1e-5 * reach;
        let side = if up.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let e1 = up.cross(side).normalized();
        let e2 = up.cross(e1);
        let (st, ct) = 5f64.to_radians().sin_cos();
        let mut area = 0.0;
        for (pt, ti, w) in self.stratified(floors, total, samples) {
            let o = pt + self.faces[ti as usize].normal * eps;
            if self.bvh.ray_cast(o, up, reach).is_some() {
                continue;
            }
            let walled = (0..8).all(|k| {
                let (s, c) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
                let dir = (e1 * c + e2 * s) * ct + up * st;
                self.bvh.ray_cast(o, dir, reach).is_some()
            });
            if walled {
                area += w;
            }
        }
        area
    }
}

/// Vertex adjacency (CSR): neighbours of `v` are `adj[start[v]..start[v+1]]`.
fn vertex_neighbours(n: usize, faces: &[Face]) -> (Vec<u32>, Vec<u32>) {
    let mut pairs: Vec<(u32, u32)> = faces
        .par_iter()
        .flat_map_iter(|f| {
            let [a, b, c] = f.v;
            [(a, b), (b, a), (b, c), (c, b), (c, a), (a, c)]
        })
        .collect();
    pairs.par_sort_unstable();
    pairs.dedup();
    let mut start = vec![0u32; n + 1];
    for &(a, _) in &pairs {
        start[a as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    (start, pairs.into_iter().map(|p| p.1).collect())
}

fn sorted3([a, b, c]: [f64; 3]) -> [f64; 3] {
    // Branch-free: the heights are in no particular order.
    let (lo, hi) = (a.min(b), a.max(b));
    [lo.min(c), lo.max(hi.min(c)), hi.max(c)]
}

/// Spread `weight` over the height bins of a triangle with sorted vertex
/// heights `[a, b, c]`, following how its area is distributed in height.
fn add_to_profile(profile: &mut [f64], [a, b, c]: [f64; 3], weight: f64, h0: f64, bin_w: f64) {
    let last = profile.len() - 1;
    if c - a < bin_w {
        // Small triangle: split between the two bins nearest its centroid.
        let x = (((a + b + c) / 3.0 - h0) / bin_w - 0.5).max(0.0);
        let i = (x as usize).min(last - 1);
        let f = (x - i as f64).min(1.0);
        profile[i] += weight * (1.0 - f);
        profile[i + 1] += weight * f;
        return;
    }
    let bin = |h: f64| (((h - h0) / bin_w) as usize).min(last);
    let (ia, ic) = (bin(a), bin(c));
    // Fraction of the triangle's area below height `x`.
    let below = |x: f64| -> f64 {
        if x <= a {
            0.0
        } else if x >= c {
            1.0
        } else if x <= b {
            (x - a) * (x - a) / ((c - a) * (b - a)).max(1e-300)
        } else {
            1.0 - (c - x) * (c - x) / ((c - a) * (c - b)).max(1e-300)
        }
    };
    let mut prev = 0.0;
    for (i, slot) in profile.iter_mut().enumerate().take(ic + 1).skip(ia) {
        let f = if i == ic {
            1.0
        } else {
            below(h0 + (i + 1) as f64 * bin_w)
        };
        *slot += weight * (f - prev);
        prev = f;
    }
}

/// The `k`-th point of the R2 low-discrepancy sequence in the unit square.
fn r2(k: usize) -> (f64, f64) {
    const G: f64 = 1.324_717_957_244_746;
    let x = k as f64 + 1.0;
    ((0.5 + x / G).fract(), (0.5 + x / (G * G)).fract())
}

/// Unit vectors spread evenly over the sphere (Fibonacci lattice).
pub(crate) fn fibonacci_sphere(n: usize) -> Vec<Vec3> {
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..n)
        .map(|i| {
            let z = 1.0 - (i as f64 + 0.5) * 2.0 / n as f64;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let (s, c) = (golden * i as f64).sin_cos();
            Vec3::new(r * c, r * s, z)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn params(lift: f64) -> MeasureParams {
        MeasureParams::new(45.0, lift, 256, 64)
    }

    #[test]
    fn box_measurements() {
        let m = cuboid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0));
        let p = Prepared::new(&m).unwrap();
        // Standing upright, lifted 5 mm: the 200 mm² bottom needs supports
        // 5 mm long; cross-section 200 mm²; height 30 mm.
        let up = p.measure(-Vec3::Z, &params(5.0));
        assert!((up.overhang_area_mm2 - 200.0).abs() < 1e-6, "{up:?}");
        assert!((up.support_volume_mm3 - 1000.0).abs() < 1e-3, "{up:?}");
        assert!((up.peak_cross_section_mm2 - 200.0).abs() < 1e-6, "{up:?}");
        assert!((up.height_mm - 30.0).abs() < 1e-9);
        assert_eq!(up.support_on_model_mm2, 0.0);
        assert_eq!(up.minima, 1);
        assert!((up.plate_contact_mm2 - 200.0).abs() < 1e-6);
        // On the plate nothing needs supports.
        let flat = p.measure(-Vec3::Z, &params(0.0));
        assert_eq!(flat.overhang_area_mm2, 0.0);
        assert_eq!(flat.minima, 0);
        // Lying on its biggest side: 600 mm² cross-section, 10 mm tall.
        let side = p.measure(-Vec3::X, &params(5.0));
        assert!((side.peak_cross_section_mm2 - 600.0).abs() < 1e-6);
        assert!((side.height_mm - 10.0).abs() < 1e-9);
    }

    #[test]
    fn cup_open_upwards_is_a_suction_cup() {
        // Five boxes: a 20×20 floor and four walls, open on top (+Z).
        let mut cup = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 2.0));
        cup.append(&cuboid(Vec3::ZERO, Vec3::new(2.0, 20.0, 15.0)));
        cup.append(&cuboid(
            Vec3::new(18.0, 0.0, 0.0),
            Vec3::new(20.0, 20.0, 15.0),
        ));
        cup.append(&cuboid(Vec3::ZERO, Vec3::new(20.0, 2.0, 15.0)));
        cup.append(&cuboid(
            Vec3::new(0.0, 18.0, 0.0),
            Vec3::new(20.0, 20.0, 15.0),
        ));
        let p = Prepared::new(&cup).unwrap();
        let open_up = p.measure(-Vec3::Z, &params(5.0));
        assert!(open_up.suction_cup_area_mm2 > 100.0, "{open_up:?}");
        let open_down = p.measure(Vec3::Z, &params(5.0));
        assert_eq!(open_down.suction_cup_area_mm2, 0.0, "{open_down:?}");
    }

    #[test]
    fn sphere_lattice_is_unit_and_spread() {
        let s = fibonacci_sphere(200);
        assert!(s.iter().all(|v| (v.length() - 1.0).abs() < 1e-9));
        let mean = s.iter().fold(Vec3::ZERO, |a, b| a + *b) / 200.0;
        assert!(mean.length() < 0.01);
    }
}
