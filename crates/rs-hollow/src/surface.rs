//! Streaming marching tetrahedra over two grid planes at a time.
//!
//! Each grid cube is split into six tetrahedra around its main diagonal
//! (Kuhn / Freudenthal split). The split is the same in every cube, so face
//! diagonals of neighbouring cubes agree and the tetrahedra form a conforming
//! mesh. The zero set of the piecewise-linear interpolant on such a mesh is a
//! closed 2-manifold whenever no sample is exactly zero (the field guarantees
//! that), with none of marching cubes' ambiguous cases.
//!
//! Output vertices sit on tetrahedron edges and are shared through the edge's
//! identity (lower grid point + direction), so the mesh is indexed and
//! watertight by construction. Every Kuhn edge goes from a grid point `p` to
//! `p + s` with `s ∈ {0,1}³ \ {0}` — seven directions per point.
//!
//! Triangles are wound so their normals point into the cavity (towards
//! negative field values): the inner shell is "inside out", which makes its
//! slice contours clockwise holes under the non-zero rule.

use rayon::prelude::*;
use rs_mesh::{Mesh, Vec3};

use crate::field::Grid;

const NONE: u32 = u32::MAX;

/// The six Kuhn tetrahedra of a cube; corner `c` is at `(c&1, c>>1&1, c>>2&1)`.
const TETS: [[u8; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 1, 5, 7],
    [0, 2, 3, 7],
    [0, 2, 6, 7],
    [0, 4, 5, 7],
    [0, 4, 6, 7],
];

/// A tetrahedron edge, identified in the slab being processed.
#[derive(Clone, Copy)]
struct EdgeRef {
    /// Lower point on the slab's upper plane (`k + 1`) instead of plane `k`.
    upper: bool,
    /// `(i + nx·j)·7 + (s − 1)` for lower point `(i, j)` and direction bits `s`.
    lin: u32,
}

pub(crate) struct Extractor {
    nx: usize,
    ny: usize,
    /// Vertex per edge whose lower point is on plane `k` / `k + 1`.
    lo_map: Vec<u32>,
    hi_map: Vec<u32>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
}

fn corner(c: u8) -> [i32; 3] {
    [i32::from(c & 1), i32::from((c >> 1) & 1), i32::from(c >> 2)]
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [i32; 3], b: [i32; 3]) -> i32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Extractor {
    pub fn new(nx: usize, ny: usize) -> Self {
        Self {
            nx,
            ny,
            lo_map: vec![NONE; nx * ny * 7],
            hi_map: vec![NONE; nx * ny * 7],
            positions: Vec::new(),
            triangles: Vec::new(),
        }
    }

    /// Polygonise the slab between plane `k` (values `lo`) and `k + 1` (`hi`).
    pub fn slab(&mut self, grid: &Grid, k: usize, lo: &[f32], hi: &[f32]) {
        let nx = self.nx;
        let rows: Vec<Vec<[EdgeRef; 3]>> = (0..self.ny - 1)
            .into_par_iter()
            .map(|j| row_triangles(nx, j, lo, hi))
            .collect();
        for tri in rows.into_iter().flatten() {
            let t = tri.map(|e| self.vertex(grid, k, lo, hi, e));
            self.triangles.push(t);
        }
        // Edges on plane k + 1 are shared with the next slab.
        std::mem::swap(&mut self.lo_map, &mut self.hi_map);
        self.hi_map.fill(NONE);
    }

    fn vertex(&mut self, grid: &Grid, k: usize, lo: &[f32], hi: &[f32], e: EdgeRef) -> u32 {
        let map = if e.upper { &self.hi_map } else { &self.lo_map };
        let found = map[e.lin as usize];
        if found != NONE {
            return found;
        }
        let lin = e.lin as usize;
        let s = lin % 7 + 1;
        let cell = lin / 7;
        let (gi, gj) = (cell % self.nx, cell / self.nx);
        let (sx, sy, sz) = (s & 1, (s >> 1) & 1, s >> 2);
        let base = if e.upper { hi } else { lo };
        let top = if sz == 1 { hi } else { base };
        let fa = f64::from(base[cell]);
        let fb = f64::from(top[(gi + sx) + self.nx * (gj + sy)]);
        let t = fa / (fa - fb);
        let gk = k + usize::from(e.upper);
        let at = |g: usize, d: usize| g as f64 + t * d as f64;
        let p = grid.origin + Vec3::new(at(gi, sx), at(gj, sy), at(gk, sz)) * grid.h;
        let id = self.positions.len() as u32;
        self.positions.push(p.to_f32());
        if e.upper {
            self.hi_map[lin] = id;
        } else {
            self.lo_map[lin] = id;
        }
        id
    }

    pub fn finish(self) -> Mesh {
        Mesh::new(self.positions, self.triangles)
    }
}

/// Triangles (as edge references) of every cube in row `j` of the slab.
fn row_triangles(nx: usize, j: usize, lo: &[f32], hi: &[f32]) -> Vec<[EdgeRef; 3]> {
    let mut out = Vec::new();
    for i in 0..nx - 1 {
        let value = |c: u8| {
            let plane = if c >> 2 == 1 { hi } else { lo };
            plane[(i + usize::from(c & 1)) + nx * (j + usize::from((c >> 1) & 1))]
        };
        let neg: u8 = (0..8u8)
            .filter(|&c| value(c) < 0.0)
            .fold(0, |m, c| m | (1 << c));
        if neg == 0 || neg == 0xFF {
            continue;
        }
        let edge = |a: u8, b: u8| {
            // Kuhn edges join a corner to one whose bits are a superset.
            let (low, high) = if a & b == a { (a, b) } else { (b, a) };
            let s = u32::from(high ^ low);
            let (gi, gj) = (i + usize::from(low & 1), j + usize::from((low >> 1) & 1));
            EdgeRef {
                upper: low >> 2 == 1,
                lin: ((gi + nx * gj) as u32) * 7 + s - 1,
            }
        };
        for tet in TETS {
            let (n, p): (Vec<u8>, Vec<u8>) = tet.iter().partition(|&&c| neg & (1 << c) != 0);
            if n.is_empty() || p.is_empty() {
                continue;
            }
            // From the solid side to the cavity side, in doubled cube units.
            let sum = |cs: &[u8]| cs.iter().fold([0; 3], |acc, &c| add(acc, corner(c)));
            let towards_cavity = sub(
                sum(&n).map(|v| v * p.len() as i32),
                sum(&p).map(|v| v * n.len() as i32),
            );
            let mut emit = |es: [(u8, u8); 3]| {
                // Orient with edge midpoints (exact integers, never degenerate).
                let m = es.map(|(a, b)| add(corner(a), corner(b)));
                let normal = cross(sub(m[1], m[0]), sub(m[2], m[0]));
                let mut t = es.map(|(a, b)| edge(a, b));
                if dot(normal, towards_cavity) < 0 {
                    t.swap(1, 2);
                }
                out.push(t);
            };
            match (n.len(), p.len()) {
                (1, 3) | (3, 1) => {
                    let (lone, rest) = if n.len() == 1 { (n[0], &p) } else { (p[0], &n) };
                    emit([(lone, rest[0]), (lone, rest[1]), (lone, rest[2])]);
                }
                _ => {
                    let q = [(n[0], p[0]), (n[0], p[1]), (n[1], p[1]), (n[1], p[0])];
                    emit([q[0], q[1], q[2]]);
                    emit([q[0], q[2], q[3]]);
                }
            }
        }
    }
    out
}
