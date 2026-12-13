//! The voxel field whose zero level set is the inner shell.
//!
//! For every grid point `p` the field is
//!
//! * `wall + h` when `p` is outside the model (any positive value works);
//! * `wall − d(p)` when `p` is inside, `d` being the exact Euclidean distance
//!   to the nearest triangle, clamped at `band = wall + 2h`.
//!
//! The cavity is where the field is negative. The distance is 1-Lipschitz
//! and the longest tetrahedron edge is `√3·h < 2h`, so a grid edge that
//! changes sign never has a clamped end: values next to the surface are exact.
//!
//! Inside/outside uses three axis-aligned ray bundles (one ray per grid row
//! along X, Y and Z). Each ray records its signed crossings (entering −1,
//! leaving +1), so the winding number of a point is the sum of the crossings
//! beyond it. A point is inside when at least two of its three winding
//! numbers are non-zero: overlapping shells and inside-out shells count as
//! solid (non-zero rule, as in the slicer), and a ray slipping through a
//! small hole or a crack only spoils one of the three votes.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use rs_mesh::{Bvh, RayHit, Vec3};

use crate::infill::Lattice;

/// Regular grid of sample points `origin + h·(i, j, k)`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grid {
    pub origin: Vec3,
    pub h: f64,
    pub n: [usize; 3],
}

impl Grid {
    pub fn coord(&self, axis: usize, i: usize) -> f64 {
        self.origin[axis] + self.h * i as f64
    }

    pub fn point(&self, i: usize, j: usize, k: usize) -> Vec3 {
        Vec3::new(self.coord(0, i), self.coord(1, j), self.coord(2, k))
    }
}

/// Transverse ray offsets, in units of `h`, so rays never run exactly
/// through edges or vertices placed on round coordinates (cube corners,
/// face diagonals). The tested point moves by < 0.0004·h.
const JITTER: [f64; 3] = [1.37e-4, 2.91e-4, 0.53e-4];

/// Signed crossings of one bundle of parallel rays.
pub(crate) struct AxisRays {
    axis: usize,
    /// Number of rays along the first transverse axis.
    n_b: usize,
    /// Ray `r` owns crossings `offsets[r]..offsets[r + 1]`.
    offsets: Vec<usize>,
    /// Crossing coordinates along `axis`, ascending per ray.
    pos: Vec<f64>,
    /// Sum of the crossing signs from this crossing to the end of the ray.
    suffix: Vec<i32>,
}

impl AxisRays {
    /// Cast one ray per grid row along `axis`. Returns `None` if cancelled.
    pub fn build(bvh: &Bvh, grid: &Grid, axis: usize, cancel: &AtomicBool) -> Option<Self> {
        let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
        let (n_b, n_c) = (grid.n[b], grid.n[c]);
        let h = grid.h;
        let start = grid.origin[axis] - h;
        let t_max = (grid.n[axis] + 1) as f64 * h;
        let mut dir = Vec3::ZERO;
        set(&mut dir, axis, 1.0);
        let per_ray: Vec<Vec<(f64, i32)>> = (0..n_b * n_c)
            .into_par_iter()
            .map_init(Vec::<RayHit>::new, |hits, r| {
                if cancel.load(Ordering::Relaxed) {
                    return Vec::new();
                }
                let mut o = Vec3::ZERO;
                set(&mut o, axis, start);
                set(&mut o, b, grid.coord(b, r % n_b) + JITTER[b] * h);
                set(&mut o, c, grid.coord(c, r / n_b) + JITTER[c] * h);
                bvh.ray_hits(o, dir, t_max, hits);
                // Entering through a front face lowers the winding number of
                // the points before it; leaving raises it.
                hits.iter()
                    .map(|hit| (start + hit.t, if hit.front_face { -1 } else { 1 }))
                    .collect()
            })
            .collect();
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let total = per_ray.iter().map(Vec::len).sum();
        let mut offsets = Vec::with_capacity(per_ray.len() + 1);
        let mut pos = Vec::with_capacity(total);
        let mut suffix = vec![0; total];
        offsets.push(0);
        for ray in per_ray {
            let first = pos.len();
            pos.extend(ray.iter().map(|c| c.0));
            let mut acc = 0;
            for (m, c) in ray.iter().enumerate().rev() {
                acc += c.1;
                suffix[first + m] = acc;
            }
            offsets.push(pos.len());
        }
        Some(Self {
            axis,
            n_b,
            offsets,
            pos,
            suffix,
        })
    }

    /// Winding number of grid point `idx` seen along this bundle.
    fn winding(&self, grid: &Grid, idx: [usize; 3]) -> i32 {
        let a = self.axis;
        let r = idx[(a + 1) % 3] + self.n_b * idx[(a + 2) % 3];
        let (s, e) = (self.offsets[r], self.offsets[r + 1]);
        let x = grid.coord(a, idx[a]);
        let m = self.pos[s..e].partition_point(|&v| v <= x);
        if s + m == e { 0 } else { self.suffix[s + m] }
    }
}

fn set(v: &mut Vec3, axis: usize, value: f64) {
    match axis {
        0 => v.x = value,
        1 => v.y = value,
        _ => v.z = value,
    }
}

/// Side of the cubic blocks used to skip distance queries deep inside.
pub(crate) const BLOCK: usize = 8;

pub(crate) struct Field<'a> {
    pub grid: Grid,
    pub bvh: &'a Bvh,
    pub rays: [AxisRays; 3],
    pub wall: f64,
    pub infill: Option<Lattice>,
    pub blockers: &'a [crate::Blocker],
}

impl Field<'_> {
    /// Distances are exact up to this value and clamped beyond it.
    fn band(&self) -> f64 {
        self.wall + 2.0 * self.grid.h
    }

    /// Smallest magnitude stored, so no sample sits exactly on the level set
    /// (keeps every interpolated vertex strictly inside its edge).
    pub fn eps(&self) -> f64 {
        1e-4 * self.grid.h
    }

    fn inside(&self, idx: [usize; 3]) -> bool {
        self.rays
            .iter()
            .filter(|r| r.winding(&self.grid, idx) != 0)
            .count()
            >= 2
    }

    /// For block layer `kb`: which `BLOCK³` blocks lie entirely farther than
    /// the band from the surface (no per-point distance query needed there).
    pub fn far_blocks(&self, kb: usize) -> Vec<bool> {
        let g = &self.grid;
        let (nbx, nby) = (g.n[0].div_ceil(BLOCK), g.n[1].div_ceil(BLOCK));
        let half = (BLOCK - 1) as f64 * 0.5 * g.h;
        let reach = self.band() + half * 3f64.sqrt();
        (0..nbx * nby)
            .into_par_iter()
            .map(|b| {
                let centre = |n: usize| n as f64 * BLOCK as f64 * g.h + half;
                let c = Vec3::new(
                    g.origin.x + centre(b % nbx),
                    g.origin.y + centre(b / nbx),
                    g.origin.z + centre(kb),
                );
                self.bvh.closest_point(c, reach).is_none()
            })
            .collect()
    }

    /// Field values of plane `k` (row-major, X fastest).
    pub fn plane(&self, k: usize, far: &[bool], out: &mut [f32]) {
        let g = &self.grid;
        let nx = g.n[0];
        let nbx = nx.div_ceil(BLOCK);
        let (band, eps, outside) = (self.band(), self.eps(), self.wall + g.h);
        out.par_chunks_mut(nx).enumerate().for_each(|(j, row)| {
            for (i, v) in row.iter_mut().enumerate() {
                let p = g.point(i, j, k);
                let mut f = if !self.inside([i, j, k]) {
                    outside
                } else if far[i / BLOCK + nbx * (j / BLOCK)] {
                    self.wall - band
                } else {
                    let d = self.bvh.closest_point(p, band).map_or(band, |c| c.distance);
                    self.wall - d
                };
                if let Some(lattice) = &self.infill {
                    // Struts are solid: remove them from the cavity.
                    f = f.max(-lattice.signed_distance(p));
                }
                for b in self.blockers {
                    // Inside a blocker is solid too.
                    f = f.max(b.depth(p));
                }
                if f.abs() < eps {
                    f = if f < 0.0 { -eps } else { eps };
                }
                *v = f as f32;
            }
        });
    }
}
