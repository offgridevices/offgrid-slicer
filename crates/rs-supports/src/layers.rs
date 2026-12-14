//! Layer fills shared by automatic supports and the islands display: the
//! model sliced every `z_step` and filled on a plate grid, the regions of
//! a layer that touch nothing below (islands), and the model's underside
//! where a region starts.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A hash for the cell, vertex and bucket numbers this crate's own code
/// puts in maps: a multiply per word, much cheaper than the default
/// (which guards against keys chosen to collide; these come from meshes
/// and grids, and a map here is never iterated, so its order is unused).
#[derive(Default, Clone, Copy)]
pub(crate) struct NumHasher(u64);

impl Hasher for NumHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_i64(&mut self, n: i64) {
        self.write_u64(n as u64);
    }
}

pub(crate) type NumMap<K, V> = HashMap<K, V, BuildHasherDefault<NumHasher>>;
pub(crate) type NumSet<K> = HashSet<K, BuildHasherDefault<NumHasher>>;

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh, Vec3};
use rs_slice::{Contour, LayerSlice, SliceIndex};

/// A place that needs a tip.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Candidate {
    pub point: Vec3,
    pub normal: Vec3,
    /// How far the surface faces down (−normal.z before tipping), 0..=1.
    pub down: f64,
}

/// Unit normal of a triangle (zero for degenerate ones).
impl Candidate {
    /// A tip at `point` of a surface facing `normal`: normals more than
    /// 60° from straight down are tipped down to 60°, so tips stay under
    /// the part.
    pub(crate) fn on_surface(point: Vec3, normal: Vec3) -> Self {
        let mut normal = normal;
        let down = (-normal.z).clamp(0.0, 1.0);
        let limit = 60f64.to_radians();
        if normal.z > -limit.cos() {
            let side = Vec3::new(normal.x, normal.y, 0.0).normalized();
            normal = side * limit.sin() - Vec3::Z * limit.cos();
            if side == Vec3::ZERO {
                normal = -Vec3::Z;
            }
        }
        Self {
            point,
            normal,
            down,
        }
    }
}

/// Which patch of triangles sharing a vertex each of `tris` is in, and
/// how many patches there are (numbered in order of first appearance).
pub(crate) fn patches(model: &Mesh, tris: &[u32]) -> (Vec<usize>, usize) {
    // Union-find over vertices.
    let mut parent: NumMap<u32, u32> = NumMap::default();
    fn root(parent: &mut NumMap<u32, u32>, v: u32) -> u32 {
        let mut r = v;
        while let Some(&p) = parent.get(&r)
            && p != r
        {
            r = p;
        }
        let mut v = v;
        while v != r {
            v = parent.insert(v, r).unwrap_or(r);
        }
        r
    }
    for &t in tris {
        let [a, b, c] = model.triangles[t as usize];
        for v in [a, b, c] {
            parent.entry(v).or_insert(v);
        }
        let ra = root(&mut parent, a);
        for v in [b, c] {
            let rv = root(&mut parent, v);
            if rv != ra {
                parent.insert(rv, ra);
            }
        }
    }
    let mut index: NumMap<u32, usize> = NumMap::default();
    let of = tris
        .iter()
        .map(|&t| {
            let r = root(&mut parent, model.triangles[t as usize][0]);
            let next = index.len();
            *index.entry(r).or_insert(next)
        })
        .collect();
    (of, index.len())
}

pub(crate) fn normal_of(model: &Mesh, t: u32) -> Vec3 {
    model.face_normal(t as usize).normalized()
}

/// One layer's filled cells, a bit each: a plate-sized model has
/// thousands of layers of millions of cells.
pub(crate) struct Cells {
    bits: Vec<u64>,
    len: usize,
}

impl Cells {
    pub(crate) fn empty(len: usize) -> Self {
        Self {
            bits: vec![0; len.div_ceil(64)],
            len,
        }
    }

    /// Fill cells `lo..=hi`.
    fn set_range(&mut self, lo: usize, hi: usize) {
        let (a, b) = (lo / 64, hi / 64);
        let first = u64::MAX << (lo % 64);
        let last = u64::MAX >> (63 - hi % 64);
        if a == b {
            self.bits[a] |= first & last;
        } else {
            self.bits[a] |= first;
            self.bits[a + 1..b].fill(u64::MAX);
            self.bits[b] |= last;
        }
    }

    /// The filled cells, in order.
    pub(crate) fn ones(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits.iter().enumerate().flat_map(|(k, &word)| {
            let mut w = word;
            std::iter::from_fn(move || {
                (w != 0).then(|| {
                    let bit = w.trailing_zeros() as usize;
                    w &= w - 1;
                    k * 64 + bit
                })
            })
        })
    }

    /// The cells within one cell of a filled one, diagonals too, on a grid
    /// `w` cells wide (what [`Grid::rests_on`] looks at), a word at a time.
    pub(crate) fn grown(&self, w: usize) -> Cells {
        let n = self.bits.len();
        // Bit `i` of `out` is bit `i - by` of `b` (0 before the start).
        fn up(b: &[u64], by: usize, out: &mut [u64]) {
            let (q, r) = (by / 64, (by % 64) as u32);
            for (k, o) in out.iter_mut().enumerate() {
                let hi = if k >= q { b[k - q] } else { 0 };
                *o = if r == 0 {
                    hi
                } else {
                    let lo = if k > q { b[k - q - 1] } else { 0 };
                    hi << r | lo >> (64 - r)
                };
            }
        }
        // Bit `i` of `out` is bit `i + by` of `b` (0 past the end).
        fn down(b: &[u64], by: usize, out: &mut [u64]) {
            let (q, r) = (by / 64, (by % 64) as u32);
            for (k, o) in out.iter_mut().enumerate() {
                let lo = b.get(k + q).copied().unwrap_or(0);
                *o = if r == 0 {
                    lo
                } else {
                    let hi = b.get(k + q + 1).copied().unwrap_or(0);
                    lo >> r | hi << (64 - r)
                };
            }
        }
        // Nothing past the last cell (a shift moves bits there).
        let end = |bits: &mut [u64]| {
            if !self.len.is_multiple_of(64)
                && let Some(end) = bits.last_mut()
            {
                *end &= u64::MAX >> (64 - self.len % 64);
            }
        };
        // Cells in the first and in the last column: nothing to their left
        // or right comes from the row before or after.
        let (mut first, mut last) = (Cells::empty(self.len), Cells::empty(self.len));
        for r in (0..self.len).step_by(w.max(1)) {
            first.set(r);
            last.set((r + w - 1).min(self.len - 1));
        }
        let (mut a, mut b) = (vec![0; n], vec![0; n]);
        up(&self.bits, 1, &mut a);
        down(&self.bits, 1, &mut b);
        let mut across: Vec<u64> = (0..n)
            .map(|k| self.bits[k] | a[k] & !first.bits[k] | b[k] & !last.bits[k])
            .collect();
        end(&mut across);
        up(&across, w, &mut a);
        down(&across, w, &mut b);
        let mut bits: Vec<u64> = (0..n).map(|k| across[k] | a[k] | b[k]).collect();
        end(&mut bits);
        Cells {
            bits,
            len: self.len,
        }
    }

    /// The cells filled here but not in `below` (same size), in order.
    pub(crate) fn not_in(&self, below: &Cells) -> Vec<usize> {
        let mut out = Vec::new();
        for (k, (&a, &b)) in self.bits.iter().zip(&below.bits).enumerate() {
            let mut w = a & !b;
            while w != 0 {
                out.push(k * 64 + w.trailing_zeros() as usize);
                w &= w - 1;
            }
        }
        out
    }

    fn set(&mut self, i: usize) {
        self.bits[i / 64] |= 1 << (i % 64);
    }

    pub(crate) fn get(&self, i: usize) -> bool {
        self.bits[i / 64] >> (i % 64) & 1 == 1
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = bool> + '_ {
        (0..self.len).map(|i| self.get(i))
    }
}

impl std::ops::Index<usize> for Cells {
    type Output = bool;

    fn index(&self, i: usize) -> &bool {
        assert!(i < self.len, "cell {i} of {}", self.len);
        if self.get(i) { &true } else { &false }
    }
}

/// The model's layers filled on a plate grid.
pub(crate) struct LayerStack<'m> {
    /// The model's exact outlines, for where the grid is too coarse.
    index: SliceIndex<'m>,
    /// Each layer's exact outline, sliced the first time it is wanted:
    /// looking under an island walks down through the same layers for
    /// every region above them.
    exact: Vec<std::sync::OnceLock<LayerSlice>>,
    pub grid: Grid,
    /// Height of each layer's slice, mm.
    pub zs: Vec<f64>,
    pub z_step: f64,
    pub filled: Vec<Cells>,
    empty: Cells,
}

impl<'m> LayerStack<'m> {
    /// Slice `model` every `z_step` (at mid-layer) and fill each layer on
    /// a grid of `cell`; `None` when `stop` says so or the model is empty.
    pub(crate) fn new(
        model: &'m Mesh,
        z_step: f64,
        cell: f64,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Self> {
        if model.triangles.is_empty() {
            return None;
        }
        let b = model.bounds();
        let z_step = z_step.max(0.01);
        let cell = cell.max(0.01);
        let layers = ((b.max.z - b.min.z) / z_step).ceil().max(1.0) as usize;
        let zs: Vec<f64> = (0..layers)
            .map(|k| b.min.z + (k as f64 + 0.5) * z_step)
            .collect();
        let index = SliceIndex::new(model);
        let slices = index.slice_all(&zs);
        if stop() {
            return None;
        }
        let grid = Grid::new(
            b.min.x - cell,
            b.min.y - cell,
            b.max.x + cell,
            b.max.y + cell,
            cell,
        );
        let filled: Vec<Cells> = slices.par_iter().map(|s| grid.fill(s)).collect();
        if stop() {
            return None;
        }
        let empty = Cells::empty(grid.w * grid.h);
        Some(Self {
            exact: (0..zs.len()).map(|_| std::sync::OnceLock::new()).collect(),
            index,
            grid,
            zs,
            z_step,
            filled,
            empty,
        })
    }

    /// Layer `k`'s exact outline.
    fn exact(&self, k: usize) -> &LayerSlice {
        self.exact[k].get_or_init(|| self.index.slice(self.zs[k]))
    }

    /// The first layer whose slice lies at or above `z`.
    pub(crate) fn layer_at(&self, z: f64) -> usize {
        (((z - self.zs[0]) / self.z_step).ceil().max(0.0) as usize).min(self.zs.len() - 1)
    }

    /// The cells of `layer` joined to `seeds` (sides touching), seeds
    /// that are empty there left out.
    pub(crate) fn grow(&self, layer: usize, seeds: &[usize]) -> Vec<usize> {
        let (w, h) = (self.grid.w, self.grid.h);
        let filled = &self.filled[layer];
        // Cells already taken, a bit each.
        let mut seen = vec![0u64; (w * h).div_ceil(64)];
        let mut take = |c: usize| {
            let (k, bit) = (c / 64, 1u64 << (c % 64));
            let new = seen[k] & bit == 0;
            seen[k] |= bit;
            new
        };
        let mut stack: Vec<usize> = seeds
            .iter()
            .copied()
            .filter(|&c| filled[c] && take(c))
            .collect();
        let mut out = Vec::new();
        while let Some(c) = stack.pop() {
            out.push(c);
            let (i, j) = (c % w, c / w);
            let mut next = |n: usize| {
                if filled[n] && take(n) {
                    stack.push(n);
                }
            };
            if i > 0 {
                next(c - 1);
            }
            if i + 1 < w {
                next(c + 1);
            }
            if j > 0 {
                next(c - w);
            }
            if j + 1 < h {
                next(c + w);
            }
        }
        out
    }

    /// Fill of the layer under layer `k` (nothing under the lowest).
    pub(crate) fn below(&self, k: usize) -> &Cells {
        if k > 0 {
            &self.filled[k - 1]
        } else {
            &self.empty
        }
    }

    /// Whether region `r` of layer `k`, which the grid sees resting on
    /// nothing, is held from below all the same, as the printed layers
    /// are: around it, every layer is filled on a grid finer than a
    /// printer's pixels and the solid joined to the region is followed
    /// down for as long as it overlaps the layer below, to a layer where
    /// the grid sees it (and judges it there) or to the plate. Solid too
    /// thin for the grid (a pin under a part, a part's lowest point fused
    /// with a support's tip) holds; solid that thins out to nothing in
    /// mid-air (a point hanging down) does not.
    fn held(&self, k: usize, layer: &LayerSlice, r: &Region) -> bool {
        let g = &self.grid;
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for &c in &r.cells {
            let (x, y) = g.centre(c);
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        }
        let margin = 1.0 + g.cell;
        let size = (hi[0] - lo[0]).max(hi[1] - lo[1]) + 2.0 * margin;
        let fine = Grid::new(
            lo[0] - margin,
            lo[1] - margin,
            hi[0] + margin,
            hi[1] + margin,
            (size / FINE_CELLS).max(FINE_MM),
        );
        // The grid cell a fine cell lies in.
        let cell_of = |n: usize| {
            let (x, y) = fine.centre((n % fine.w, n / fine.w));
            let (i, j) = ((x - g.x0) / g.cell, (y - g.y0) / g.cell);
            (i >= 0.0 && j >= 0.0 && (i as usize) < g.w && (j as usize) < g.h)
                .then_some((i as usize, j as usize))
        };
        let region: NumSet<usize> = r.cells.iter().map(|&(i, j)| j * g.w + i).collect();
        let here = fine.fill(layer);
        let seeds = here
            .ones()
            .filter(|&n| cell_of(n).is_some_and(|(i, j)| region.contains(&(j * g.w + i))))
            .collect();
        let mut solid = fine.joined(&here, seeds);
        let mut k = k;
        while k > 0 {
            let under = fine.fill(self.exact(k - 1));
            let seeds: Vec<usize> = solid.iter().copied().filter(|&n| under[n]).collect();
            if seeds.is_empty() {
                return false;
            }
            solid = fine.joined(&under, seeds);
            let seen =
                |n: &usize| cell_of(*n).is_some_and(|(i, j)| self.filled[k - 1][j * g.w + i]);
            if solid.iter().any(seen) {
                return true;
            }
            k -= 1;
        }
        self.zs[0] <= self.z_step
    }

    /// Islands starting in layer `k`, lowest first within the layer: the
    /// underside point under each new region (see [`surface_at`]) and the
    /// region's area, mm². A region holding pieces that are apart in the
    /// layer's exact outline (closer than a grid cell, such as two letters
    /// of engraved text) gives one island per piece; one that is only a
    /// bit of a piece resting on the layer below elsewhere gives none.
    pub(crate) fn islands(&self, k: usize, model: &Mesh, bvh: &Bvh) -> Vec<IslandStart> {
        let g = &self.grid;
        let cell_area = g.cell * g.cell;
        let depth = 2.0 * self.z_step.max(g.cell);
        let below = self.below(k);
        let regions = g.new_regions(&self.filled[k], below);
        if regions.is_empty() {
            return Vec::new();
        }
        let layer = self.exact(k);
        let (pieces, inner) = pieces(layer);
        let mut cover = PieceCells::new(g, layer, &self.filled[k], below, &pieces, &inner);
        // An edge of a piece thinner than a cell fills only some cells along
        // it, so the grid can break a bit of it off the rest of the piece. A
        // region whose every piece rests on the layer below elsewhere is
        // such a bit, not an island.
        let regions: Vec<Region> = regions
            .into_iter()
            .filter(|r| {
                let of: Vec<usize> = (0..pieces.len()).filter(|&p| cover.covers(p, r)).collect();
                (of.is_empty() || !of.iter().all(|&p| cover.rests(p))) && !self.held(k, layer, r)
            })
            .collect();
        if regions.is_empty() {
            return Vec::new();
        }
        // Which region each cell is in.
        let mut label = vec![u32::MAX; g.w * g.h];
        for (r, region) in regions.iter().enumerate() {
            for &(i, j) in &region.cells {
                label[j * g.w + i] = r as u32;
            }
        }
        let region_at = |x: f64, y: f64| {
            let i = ((x - g.x0) / g.cell).floor() as i64;
            let j = ((y - g.y0) / g.cell).floor() as i64;
            // The cell itself first, then its neighbours: a piece thinner
            // than a cell may fill none of its own.
            [
                (0, 0),
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ]
            .into_iter()
            .map(|(di, dj)| (i + di, j + dj))
            .filter(|&(i, j)| i >= 0 && j >= 0 && (i as usize) < g.w && (j as usize) < g.h)
            .map(|(i, j)| label[j as usize * g.w + i as usize])
            .find(|&l| l != u32::MAX)
        };
        let mut held: Vec<Vec<usize>> = vec![Vec::new(); regions.len()];
        for (n, piece) in pieces.iter().enumerate() {
            if let Some(r) = region_at(piece.at[0], piece.at[1]) {
                held[r as usize].push(n);
            }
        }
        let mut out = Vec::new();
        for (region, held) in regions.iter().zip(held) {
            if held.len() > 1 {
                out.extend(held.iter().filter(|&&n| !cover.rests(n)).filter_map(|&n| {
                    let p = &pieces[n];
                    let tip = surface_under(model, bvh, p.at, self.zs[k], depth, g.cell)?;
                    Some(IslandStart {
                        tip,
                        area_mm2: p.area_mm2,
                        far: None,
                    })
                }));
            } else if let Some(tip) = surface_at(model, bvh, g, region.centre, self.zs[k], depth) {
                let (ci, cj) = region.centre;
                let far = region
                    .cells
                    .iter()
                    .max_by_key(|&&(i, j)| i.abs_diff(ci).pow(2) + j.abs_diff(cj).pow(2))
                    .filter(|&&cell| cell != region.centre)
                    .and_then(|&cell| surface_at(model, bvh, g, cell, self.zs[k], depth));
                out.push(IslandStart {
                    tip,
                    area_mm2: region.cells.len() as f64 * cell_area,
                    far,
                });
            }
        }
        out
    }
}

/// Where an island starts: its tip, its area in that layer, mm², and the
/// underside at the far end of it from the tip, for a second tip on an
/// island too long for one (none for a piece of a shared region).
#[derive(Debug, Clone, Copy)]
pub(crate) struct IslandStart {
    pub tip: Candidate,
    pub area_mm2: f64,
    pub far: Option<Candidate>,
}

impl IslandStart {
    /// How long the island is in its first layer, mm: across its area as
    /// if round, or twice the way from its tip to its far end when that is
    /// longer (a thin stick).
    pub fn length_mm(&self) -> f64 {
        let round = 2.0 * (self.area_mm2 / std::f64::consts::PI).sqrt();
        self.far.map_or(round, |f| {
            round.max(2.0 * (f.point - self.tip.point).length())
        })
    }
}

/// One separate piece of a layer's exact outline: a point inside it next
/// to its outer edge, the area its outer edge encloses, mm², that edge (its
/// index in the layer's contours) and the edge's bounds.
#[derive(Debug, Clone, Copy)]
struct Piece {
    at: [f64; 2],
    area_mm2: f64,
    contour: usize,
    lo: [f64; 2],
    hi: [f64; 2],
}

/// The separate pieces of a layer (non-zero fill, as the layer images): one
/// for each contour that starts solid material where nothing is around it;
/// and the other contours, holes and the like.
fn pieces(layer: &LayerSlice) -> (Vec<Piece>, Vec<usize>) {
    let contours = &layer.contours;
    let mut out = Vec::new();
    let mut inner = Vec::new();
    for (n, c) in contours.iter().enumerate() {
        if c.points.len() < 3 {
            continue;
        }
        let (lo, hi) = bounds_2d(&c.points);
        if hi[1] <= lo[1] {
            continue;
        }
        let (lo_y, hi_y) = (lo[1], hi[1]);
        // Across the middle of the contour: every crossing of every contour,
        // with its winding step, left to right.
        let y = (lo_y + hi_y) / 2.0;
        let mut xs: Vec<(f64, i32, bool)> = Vec::new();
        for (m, d) in contours.iter().enumerate() {
            let k = d.points.len();
            for e in 0..k {
                let (p, q) = (d.points[e], d.points[(e + 1) % k]);
                if (p[1] <= y) != (q[1] <= y) {
                    let x = p[0] + (q[0] - p[0]) * (y - p[1]) / (q[1] - p[1]);
                    xs.push((x, if q[1] > p[1] { 1 } else { -1 }, m == n));
                }
            }
        }
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        // An outer edge: its first crossing goes from empty to solid. The
        // piece's point: the middle of the solid span nearest the middle.
        let mid = c.points.iter().map(|p| p[0]).sum::<f64>() / c.points.len() as f64;
        let mut wind = 0;
        let mut first = true;
        let mut outer = false;
        let mut best: Option<f64> = None;
        for w in 0..xs.len() {
            let before = wind;
            wind += xs[w].1;
            if !xs[w].2 {
                continue;
            }
            let starts = before == 0 && wind != 0;
            if first {
                first = false;
                outer = starts;
            }
            if outer && starts && w + 1 < xs.len() {
                let x = (xs[w].0 + xs[w + 1].0) / 2.0;
                if best.is_none_or(|b| (x - mid).abs() < (b - mid).abs()) {
                    best = Some(x);
                }
            }
        }
        if let (true, Some(x)) = (outer, best) {
            out.push(Piece {
                at: [x, y],
                area_mm2: c.signed_area().abs(),
                contour: n,
                lo,
                hi,
            });
        } else if !outer {
            inner.push(n);
        }
    }
    (out, inner)
}

/// Smallest and largest x and y of `points`.
fn bounds_2d(points: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    points
        .iter()
        .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        })
}

/// `p` lies inside the closed polygon `points` (crossing parity).
fn inside(points: &[[f64; 2]], p: [f64; 2]) -> bool {
    let n = points.len();
    let mut odd = false;
    for k in 0..n {
        let (a, b) = (points[k], points[(k + 1) % n]);
        if (a[1] <= p[1]) != (b[1] <= p[1]) {
            let x = a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]);
            if x > p[0] {
                odd = !odd;
            }
        }
    }
    odd
}

/// A piece's first grid row and, in each row from it, the runs of cells
/// it covers (first and last column).
type PieceRows = (usize, Vec<Vec<(usize, usize)>>);

/// The grid cells each piece of a layer covers (its outer edge with the
/// holes inside it, as [`Grid::fill`] fills), and whether the piece rests
/// on the layer below anywhere; each worked out when first asked for.
struct PieceCells<'a> {
    grid: &'a Grid,
    layer: &'a LayerSlice,
    filled: &'a Cells,
    below: &'a Cells,
    pieces: &'a [Piece],
    inner: &'a [usize],
    rows: Vec<Option<PieceRows>>,
    rests: Vec<Option<bool>>,
}

impl<'a> PieceCells<'a> {
    fn new(
        grid: &'a Grid,
        layer: &'a LayerSlice,
        filled: &'a Cells,
        below: &'a Cells,
        pieces: &'a [Piece],
        inner: &'a [usize],
    ) -> Self {
        Self {
            grid,
            layer,
            filled,
            below,
            pieces,
            inner,
            rows: vec![None; pieces.len()],
            rests: vec![None; pieces.len()],
        }
    }

    fn rows(&mut self, n: usize) -> &PieceRows {
        let (g, layer, inner, p) = (self.grid, self.layer, self.inner, self.pieces[n]);
        self.rows[n].get_or_insert_with(|| {
            let edge = &layer.contours[p.contour];
            let within = |c: &&Contour| {
                let (lo, hi) = bounds_2d(&c.points);
                lo[0] >= p.lo[0]
                    && lo[1] >= p.lo[1]
                    && hi[0] <= p.hi[0]
                    && hi[1] <= p.hi[1]
                    && inside(&edge.points, c.points[0])
            };
            let holes = inner.iter().map(|&h| &layer.contours[h]).filter(within);
            let j0 = ((p.lo[1] - g.y0) / g.cell - 0.5).ceil().max(0.0) as usize;
            let j1 = ((p.hi[1] - g.y0) / g.cell - 0.5).ceil().max(0.0) as usize;
            (j0, g.spans(std::iter::once(edge).chain(holes), j0..j1))
        })
    }

    /// Piece `n` covers a cell of `region`.
    fn covers(&mut self, n: usize, region: &Region) -> bool {
        let (g, p) = (self.grid, self.pieces[n]);
        let (lo, hi) = (
            [
                (p.lo[0] - g.x0) / g.cell - 0.5,
                (p.lo[1] - g.y0) / g.cell - 0.5,
            ],
            [
                (p.hi[0] - g.x0) / g.cell - 0.5,
                (p.hi[1] - g.y0) / g.cell - 0.5,
            ],
        );
        let near = |&(i, j): &(usize, usize)| {
            let (i, j) = (i as f64, j as f64);
            i >= lo[0] && i <= hi[0] && j >= lo[1] && j <= hi[1]
        };
        if !region.cells.iter().any(near) {
            return false;
        }
        let (j0, rows) = self.rows(n);
        region.cells.iter().any(|&(i, j)| {
            j.checked_sub(*j0)
                .and_then(|r| rows.get(r))
                .is_some_and(|runs| runs.iter().any(|&(a, b)| a <= i && i <= b))
        })
    }

    /// Piece `n` rests on the layer below somewhere.
    fn rests(&mut self, n: usize) -> bool {
        if let Some(r) = self.rests[n] {
            return r;
        }
        let (g, filled, below) = (self.grid, self.filled, self.below);
        let (j0, rows) = self.rows(n);
        let r = rows.iter().enumerate().any(|(r, runs)| {
            let j = j0 + r;
            runs.iter()
                .any(|&(a, b)| (a..=b).any(|i| filled[j * g.w + i] && g.rests_on(below, (i, j))))
        });
        self.rests[n] = Some(r);
        r
    }
}

/// The finest cell [`LayerStack::held`] fills, mm: finer than a resin
/// printer's pixels.
const FINE_MM: f64 = 0.025;

/// The most cells across [`LayerStack::held`]'s window: a large region is
/// filled more coarsely.
const FINE_CELLS: f64 = 800.0;

/// An island: a region of a layer that rests on nothing in the layer
/// below, so it would print in mid-air without a support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Island {
    /// The model's underside under the region (where a tip would go),
    /// world coordinates.
    pub point: [f64; 3],
    /// Surface normal there (tipped to at most 60° from straight down).
    pub normal: [f64; 3],
    /// Height of the layer the region first appears in, mm.
    pub layer_z: f64,
    /// Area of the region in that layer, mm².
    pub area_mm2: f64,
}

/// How finely [`find_islands`] looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IslandOptions {
    /// Layer step, mm.
    pub layer_mm: f64,
    /// Grid cell of each layer's fill, mm; regions smaller than about a
    /// cell are not seen.
    pub cell_mm: f64,
    /// Islands lower than this sit on the plate and are not reported, mm.
    pub min_height_mm: f64,
    /// Islands smaller than this in their first layer are not reported,
    /// mm² (0: every one the grid sees).
    pub min_area_mm2: f64,
}

/// How closely islands are looked for: finer finds smaller ones and places
/// them more exactly, and takes longer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandPrecision {
    /// 0.1 mm layers, 0.4 mm cells.
    Quick,
    /// 0.05 mm layers, 0.2 mm cells.
    Normal,
    /// 0.025 mm layers, 0.1 mm cells.
    Fine,
}

impl IslandPrecision {
    pub const ALL: [Self; 3] = [Self::Quick, Self::Normal, Self::Fine];

    pub fn name(self) -> &'static str {
        match self {
            Self::Quick => "Quick",
            Self::Normal => "Normal",
            Self::Fine => "Fine",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
    }

    pub fn options(self) -> IslandOptions {
        let (layer_mm, cell_mm) = match self {
            Self::Quick => (0.1, 0.4),
            Self::Normal => (0.05, 0.2),
            Self::Fine => (0.025, 0.1),
        };
        IslandOptions {
            layer_mm,
            cell_mm,
            ..IslandOptions::default()
        }
    }
}

impl Default for IslandOptions {
    /// "Normal" islands detection (0.05 mm layers, 0.2 mm cells).
    fn default() -> Self {
        Self {
            layer_mm: 0.05,
            cell_mm: 0.2,
            min_height_mm: 0.1,
            min_area_mm2: 0.0,
        }
    }
}

/// Islands of `model` (world coordinates, plate at z = 0; `bvh` built
/// over it), lowest first. Uses the same detection as
/// [`crate::auto_supports`]. Empty for an empty model.
pub fn find_islands(model: &Mesh, bvh: &Bvh, opts: &IslandOptions) -> Vec<Island> {
    find_islands_until(model, bvh, opts, &|| false)
}

/// [`find_islands`], giving up with none found once `stop` says so.
pub fn find_islands_until(
    model: &Mesh,
    bvh: &Bvh,
    opts: &IslandOptions,
    stop: &(dyn Fn() -> bool + Sync),
) -> Vec<Island> {
    let Some(stack) = LayerStack::new(model, opts.layer_mm, opts.cell_mm, stop) else {
        return Vec::new();
    };
    let mut found: Vec<(Candidate, f64, f64)> = (0..stack.zs.len())
        .into_par_iter()
        .flat_map_iter(|k| {
            let z = stack.zs[k];
            let islands = if stop() {
                Vec::new()
            } else {
                stack.islands(k, model, bvh)
            };
            islands.into_iter().map(move |i| (i.tip, i.area_mm2, z))
        })
        .filter(|(c, a, _)| c.point.z >= opts.min_height_mm && *a >= opts.min_area_mm2)
        .collect();
    if stop() {
        return Vec::new();
    }
    found.sort_by(|a, b| {
        a.0.point
            .z
            .total_cmp(&b.0.point.z)
            .then(a.0.point.x.total_cmp(&b.0.point.x))
            .then(a.0.point.y.total_cmp(&b.0.point.y))
    });
    found
        .into_iter()
        .map(|(c, area_mm2, layer_z)| Island {
            point: [c.point.x, c.point.y, c.point.z],
            normal: [c.normal.x, c.normal.y, c.normal.z],
            layer_z,
            area_mm2,
        })
        .collect()
}

/// The model's underside in a cell first filled at height `z`: the lowest
/// surface entered by an upward ray within `depth` below `z`, else the
/// nearest surface point. Normals more than 60° from straight down are
/// tipped down to 60°, so tips stay under the part.
pub(crate) fn surface_at(
    model: &Mesh,
    bvh: &Bvh,
    grid: &Grid,
    cell: (usize, usize),
    z: f64,
    depth: f64,
) -> Option<Candidate> {
    let (x, y) = grid.centre(cell);
    surface_under(model, bvh, [x, y], z, depth, grid.cell)
}

/// [`surface_at`] for a point `at` of the plate: the ray runs `reach`
/// above `z`.
pub(crate) fn surface_under(
    model: &Mesh,
    bvh: &Bvh,
    at: [f64; 2],
    z: f64,
    depth: f64,
    reach: f64,
) -> Option<Candidate> {
    let [x, y] = at;
    let mut hits = Vec::new();
    bvh.ray_hits(
        Vec3::new(x, y, z - depth),
        Vec3::Z,
        depth + reach,
        &mut hits,
    );
    let (point, tri) = match hits.iter().find(|h| h.front_face) {
        Some(h) => (h.point, h.triangle),
        None => {
            let c = bvh.closest_point(Vec3::new(x, y, z), depth)?;
            (c.point, c.triangle)
        }
    };
    Some(Candidate::on_surface(point, normal_of(model, tri)))
}

pub(crate) fn sort_low_first(c: &mut [Candidate]) {
    c.sort_by(|a, b| {
        a.point
            .z
            .total_cmp(&b.point.z)
            .then(a.point.x.total_cmp(&b.point.x))
            .then(a.point.y.total_cmp(&b.point.y))
    });
}

/// Accepted tips, bucketed for neighbour queries.
pub(crate) struct SpatialHash {
    cell: f64,
    buckets: NumMap<(i64, i64, i64), Vec<Vec3>>,
}

/// How much closer than a spacing two points must be to count as too
/// close, mm.
pub(crate) const TIE_MM: f64 = 1e-6;

impl SpatialHash {
    pub(crate) fn new(cell: f64) -> Self {
        Self {
            cell,
            buckets: NumMap::default(),
        }
    }
    pub(crate) fn key(&self, p: Vec3) -> (i64, i64, i64) {
        (
            (p.x / self.cell).floor() as i64,
            (p.y / self.cell).floor() as i64,
            (p.z / self.cell).floor() as i64,
        )
    }
    pub(crate) fn insert(&mut self, p: Vec3) {
        let k = self.key(p);
        self.buckets.entry(k).or_default().push(p);
    }
    /// Any point closer than `r`, less [`TIE_MM`]: points spaced exactly `r`
    /// apart (as on a regular pattern) count as apart, whatever the
    /// rounding of where the model stands.
    pub(crate) fn any_within(&self, p: Vec3, r: f64) -> bool {
        let (x, y, z) = self.key(p);
        let n = (r / self.cell).ceil() as i64;
        for dx in -n..=n {
            for dy in -n..=n {
                for dz in -n..=n {
                    if let Some(v) = self.buckets.get(&(x + dx, y + dy, z + dz))
                        && v.iter().any(|q| (*q - p).length() < r - TIE_MM)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
    /// Distance to the nearest point closer than `r`, if any.
    pub(crate) fn nearest_within(&self, p: Vec3, r: f64) -> Option<f64> {
        let (x, y, z) = self.key(p);
        let n = (r / self.cell).ceil() as i64;
        let mut best: Option<f64> = None;
        for dx in -n..=n {
            for dy in -n..=n {
                for dz in -n..=n {
                    for q in self
                        .buckets
                        .get(&(x + dx, y + dy, z + dz))
                        .into_iter()
                        .flatten()
                    {
                        let d = (*q - p).length();
                        if d < r && best.is_none_or(|b| d < b) {
                            best = Some(d);
                        }
                    }
                }
            }
        }
        best
    }
}

/// A plate grid for layer fills.
pub(crate) struct Grid {
    pub x0: f64,
    pub y0: f64,
    pub cell: f64,
    pub w: usize,
    pub h: usize,
}

impl Grid {
    pub(crate) fn new(x0: f64, y0: f64, x1: f64, y1: f64, cell: f64) -> Self {
        let w = ((x1 - x0) / cell).ceil().max(1.0) as usize;
        let h = ((y1 - y0) / cell).ceil().max(1.0) as usize;
        Self { x0, y0, cell, w, h }
    }

    pub(crate) fn centre(&self, (i, j): (usize, usize)) -> (f64, f64) {
        (
            self.x0 + (i as f64 + 0.5) * self.cell,
            self.y0 + (j as f64 + 0.5) * self.cell,
        )
    }

    /// Cells whose centres the layer covers (non-zero winding).
    pub(crate) fn fill(&self, layer: &LayerSlice) -> Cells {
        let mut out = Cells::empty(self.w * self.h);
        for (j, row) in self.spans(&layer.contours, 0..self.h).iter().enumerate() {
            for &(i0, i1) in row {
                out.set_range(j * self.w + i0, j * self.w + i1);
            }
        }
        out
    }

    /// For each grid row in `rows`, the runs of cells (first and last
    /// column) whose centres `contours` cover, non-zero winding.
    fn spans<'c>(
        &self,
        contours: impl IntoIterator<Item = &'c Contour>,
        rows: std::ops::Range<usize>,
    ) -> Vec<Vec<(usize, usize)>> {
        let rows = rows.start.min(self.h)..rows.end.min(self.h);
        let mut cuts: Vec<Vec<(f64, i32)>> = vec![Vec::new(); rows.len()];
        for c in contours {
            let n = c.points.len();
            for k in 0..n {
                let (p, q) = (c.points[k], c.points[(k + 1) % n]);
                if p[1] == q[1] {
                    continue;
                }
                let (lo, hi) = if p[1] < q[1] { (p, q) } else { (q, p) };
                let dir = if p[1] < q[1] { 1 } else { -1 };
                let j0 = ((lo[1] - self.y0) / self.cell - 0.5).ceil().max(0.0) as usize;
                let j1 = ((hi[1] - self.y0) / self.cell - 0.5).ceil().max(0.0) as usize;
                for j in j0.max(rows.start)..j1.min(rows.end) {
                    let y = self.y0 + (j as f64 + 0.5) * self.cell;
                    let x = lo[0] + (hi[0] - lo[0]) * (y - lo[1]) / (hi[1] - lo[1]);
                    cuts[j - rows.start].push((x, dir));
                }
            }
        }
        cuts.into_iter()
            .map(|mut row| {
                row.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut runs = Vec::new();
                let mut wind = 0;
                for k in 0..row.len() {
                    wind += row[k].1;
                    if wind != 0 && k + 1 < row.len() {
                        let i0 = ((row[k].0 - self.x0) / self.cell - 0.5).ceil().max(0.0) as usize;
                        let i1 = ((row[k + 1].0 - self.x0) / self.cell - 0.5).floor();
                        if i1 >= 0.0 {
                            let i1 = (i1 as usize).min(self.w - 1);
                            if i0 <= i1 {
                                runs.push((i0, i1));
                            }
                        }
                    }
                }
                runs
            })
            .collect()
    }

    /// Cell (i, j) or one of its eight neighbours is filled in `below`:
    /// what lies there rests on the layer below.
    /// The cells of `cells` joined to `seeds` (sides or corners touching,
    /// as a printer's pixels join).
    fn joined(&self, cells: &Cells, seeds: Vec<usize>) -> Vec<usize> {
        let (w, h) = (self.w, self.h);
        let mut seen = Cells::empty(w * h);
        for &n in &seeds {
            seen.set(n);
        }
        let (mut todo, mut out) = (seeds, Vec::new());
        while let Some(c) = todo.pop() {
            out.push(c);
            let (i, j) = (c % w, c / w);
            for y in j.saturating_sub(1)..=(j + 1).min(h - 1) {
                for x in i.saturating_sub(1)..=(i + 1).min(w - 1) {
                    let n = y * w + x;
                    if cells[n] && !seen.get(n) {
                        seen.set(n);
                        todo.push(n);
                    }
                }
            }
        }
        out
    }

    pub(crate) fn rests_on(&self, below: &Cells, (i, j): (usize, usize)) -> bool {
        (j.saturating_sub(1)..=(j + 1).min(self.h - 1))
            .any(|y| (i.saturating_sub(1)..=(i + 1).min(self.w - 1)).any(|x| below[y * self.w + x]))
    }

    /// Squared distance (cells) from each cell centre to the nearest filled
    /// cell of `layer` (exact Euclidean transform, Felzenszwalb–Huttenlocher).
    pub(crate) fn distance_sq(&self, layer: &Cells) -> Vec<f64> {
        const FAR: f64 = 1e20;
        let (w, h) = (self.w, self.h);
        let mut d: Vec<f64> = layer.iter().map(|f| if f { 0.0 } else { FAR }).collect();
        let n = w.max(h);
        let (mut f, mut out, mut v, mut z) = (
            vec![0.0; n],
            vec![0.0; n],
            vec![0usize; n],
            vec![0.0; n + 1],
        );
        for j in 0..h {
            f[..w].copy_from_slice(&d[j * w..(j + 1) * w]);
            edt_1d(&f[..w], &mut out[..w], &mut v, &mut z);
            d[j * w..(j + 1) * w].copy_from_slice(&out[..w]);
        }
        for i in 0..w {
            for j in 0..h {
                f[j] = d[j * w + i];
            }
            edt_1d(&f[..h], &mut out[..h], &mut v, &mut z);
            for j in 0..h {
                d[j * w + i] = out[j];
            }
        }
        d
    }

    /// The connected regions of `layer` touching nothing of `below` (with
    /// one cell of tolerance), each numbered from its first cell, its cells
    /// in the order a flood from there finds them.
    ///
    /// Such a region has no cell resting on `below`: only those cells are
    /// flooded, and one that reaches a cell resting on `below` belongs to a
    /// region that touches it. Most of a layer rests on the one below and is
    /// never visited; a region kept is found exactly as a flood of the whole
    /// layer finds it ([`Grid::new_regions_flood`] in the tests).
    pub(crate) fn new_regions(&self, layer: &Cells, below: &Cells) -> Vec<Region> {
        let (w, h) = (self.w, self.h);
        // Nothing filled here that is not filled below: nothing is new.
        if layer
            .bits
            .iter()
            .zip(&below.bits)
            .all(|(&a, &b)| a & !b == 0)
        {
            return Vec::new();
        }
        let resting = below.grown(w);
        // Filled, and resting on nothing below.
        let mut free = Cells::empty(w * h);
        for (f, (&a, &b)) in free
            .bits
            .iter_mut()
            .zip(layer.bits.iter().zip(&resting.bits))
        {
            *f = a & !b;
        }
        let mut seen = Cells::empty(w * h);
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut region = Vec::new();
        for start in free.ones() {
            if seen.get(start) {
                continue;
            }
            seen.set(start);
            stack.push(start);
            region.clear();
            let mut touches = false;
            while let Some(c) = stack.pop() {
                let (i, j) = (c % w, c / w);
                region.push((i, j));
                let mut visit = |n: usize| {
                    if free[n] {
                        if !seen.get(n) {
                            seen.set(n);
                            stack.push(n);
                        }
                    } else if layer[n] {
                        touches = true;
                    }
                };
                if i > 0 {
                    visit(c - 1);
                }
                if i + 1 < w {
                    visit(c + 1);
                }
                if j > 0 {
                    visit(c - w);
                }
                if j + 1 < h {
                    visit(c + w);
                }
            }
            if touches {
                continue;
            }
            out.extend(Self::region(std::mem::take(&mut region)));
        }
        out
    }

    /// The region of `cells`, with its cell nearest the centroid.
    fn region(cells: Vec<(usize, usize)>) -> Option<Region> {
        let n = cells.len() as f64;
        let cx = cells.iter().map(|r| r.0 as f64).sum::<f64>() / n;
        let cy = cells.iter().map(|r| r.1 as f64).sum::<f64>() / n;
        let best = cells.iter().min_by(|a, b| {
            let da = (a.0 as f64 - cx).powi(2) + (a.1 as f64 - cy).powi(2);
            let db = (b.0 as f64 - cx).powi(2) + (b.1 as f64 - cy).powi(2);
            da.total_cmp(&db).then(a.cmp(b))
        });
        best.copied().map(|centre| Region { centre, cells })
    }

    /// [`Grid::new_regions`] as first written, a flood of the whole layer:
    /// what it must give exactly.
    #[cfg(test)]
    pub(crate) fn new_regions_flood(&self, layer: &Cells, below: &Cells) -> Vec<Region> {
        let (w, h) = (self.w, self.h);
        let mut seen = Cells::empty(w * h);
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut region = Vec::new();
        for start in layer.ones() {
            if seen.get(start) {
                continue;
            }
            seen.set(start);
            stack.push(start);
            region.clear();
            let mut touches = false;
            while let Some(c) = stack.pop() {
                let (i, j) = (c % w, c / w);
                region.push((i, j));
                touches = touches || self.rests_on(below, (i, j));
                let mut visit = |n: usize| {
                    if layer[n] && !seen.get(n) {
                        seen.set(n);
                        stack.push(n);
                    }
                };
                if i > 0 {
                    visit(c - 1);
                }
                if i + 1 < w {
                    visit(c + 1);
                }
                if j > 0 {
                    visit(c - w);
                }
                if j + 1 < h {
                    visit(c + w);
                }
            }
            if touches {
                continue;
            }
            let n = region.len() as f64;
            let cx = region.iter().map(|r| r.0 as f64).sum::<f64>() / n;
            let cy = region.iter().map(|r| r.1 as f64).sum::<f64>() / n;
            let best = region.iter().min_by(|a, b| {
                let da = (a.0 as f64 - cx).powi(2) + (a.1 as f64 - cy).powi(2);
                let db = (b.0 as f64 - cx).powi(2) + (b.1 as f64 - cy).powi(2);
                da.total_cmp(&db).then(a.cmp(b))
            });
            if let Some(&centre) = best {
                out.push(Region {
                    centre,
                    cells: std::mem::take(&mut region),
                });
            }
        }
        out
    }
}

/// A connected region of filled cells.
pub(crate) struct Region {
    /// The region's cell nearest its centroid.
    pub centre: (usize, usize),
    pub cells: Vec<(usize, usize)>,
}

/// One-dimensional squared distance transform of sampled function `f`.
fn edt_1d(f: &[f64], out: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let sq = |q: usize| (q * q) as f64;
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let mut s;
        loop {
            let p = v[k];
            s = ((f[q] + sq(q)) - (f[p] + sq(p))) / (2.0 * (q as f64 - p as f64));
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                break;
            }
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    for (q, o) in out.iter_mut().enumerate().take(n) {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let d = q as f64 - v[k] as f64;
        *o = d * d + f[v[k]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    /// Filling ranges a word at a time, listing the filled cells and the
    /// cells new over a layer below agree with one cell at a time.
    #[test]
    fn cells_by_the_word_match_cells_one_by_one() {
        let mut seed = 3u64;
        let mut rnd = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        for len in [1, 63, 64, 65, 200, 1000] {
            let mut bools = [vec![false; len], vec![false; len]];
            let mut cells = [Cells::empty(len), Cells::empty(len)];
            for (b, c) in bools.iter_mut().zip(&mut cells) {
                for _ in 0..rnd(6) {
                    let lo = rnd(len);
                    let hi = (lo + rnd(130)).min(len - 1);
                    b[lo..=hi].fill(true);
                    c.set_range(lo, hi);
                }
            }
            for (b, c) in bools.iter().zip(&cells) {
                assert_eq!(c.iter().collect::<Vec<_>>(), *b);
                let ones: Vec<usize> = (0..len).filter(|&i| b[i]).collect();
                assert_eq!(c.ones().collect::<Vec<_>>(), ones);
            }
            let new: Vec<usize> = (0..len).filter(|&i| bools[0][i] && !bools[1][i]).collect();
            assert_eq!(cells[0].not_in(&cells[1]), new);
        }
    }

    /// Growing by a cell a word at a time is `rests_on` cell by cell, and
    /// the regions found flooding only what rests on nothing below are
    /// exactly those of a flood of the whole layer: same regions, in the
    /// same order, cells in the same order, same centres. Grids of many
    /// widths (rows across word ends), layers from sparse to full.
    #[test]
    fn new_regions_match_a_flood_of_the_whole_layer() {
        let mut seed = 7u64;
        let mut rnd = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let mut kept = 0;
        for (w, h) in [
            (1, 1),
            (1, 9),
            (9, 1),
            (3, 3),
            (63, 5),
            (64, 4),
            (65, 7),
            (130, 40),
            (17, 90),
        ] {
            let g = Grid {
                x0: 0.0,
                y0: 0.0,
                cell: 1.0,
                w,
                h,
            };
            for fill in [2, 5, 20, 60, 95] {
                for _ in 0..8 {
                    let mut layers = [Cells::empty(w * h), Cells::empty(w * h)];
                    for l in &mut layers {
                        // Blobs: runs along rows, so regions of all sizes.
                        for c in 0..w * h {
                            if rnd(100) < fill {
                                l.set_range(c, (c + rnd(6)).min(w * h - 1));
                            }
                        }
                    }
                    let [layer, below] = &layers;
                    let grown = below.grown(w);
                    for j in 0..h {
                        for i in 0..w {
                            assert_eq!(
                                grown[j * w + i],
                                g.rests_on(below, (i, j)),
                                "{w}x{h} at {i},{j}"
                            );
                        }
                    }
                    let fast = g.new_regions(layer, below);
                    let flood = g.new_regions_flood(layer, below);
                    assert_eq!(fast.len(), flood.len(), "{w}x{h}, {fill}%");
                    for (a, b) in fast.iter().zip(&flood) {
                        assert_eq!((a.centre, &a.cells), (b.centre, &b.cells));
                    }
                    kept += fast.len();
                }
            }
        }
        assert!(kept > 50, "too few regions to compare: {kept}");
    }

    #[test]
    fn islands_are_found_with_their_area() {
        // A post on the plate, and a 4 × 3 mm block floating beside it.
        let mut m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 10.0));
        m.append(&cuboid(Vec3::new(5.0, 0.0, 6.0), Vec3::new(9.0, 3.0, 8.0)));
        let bvh = Bvh::build(&m);
        let found = find_islands(&m, &bvh, &IslandOptions::default());
        assert_eq!(found.len(), 1, "{found:?}");
        let i = found[0];
        assert!((i.point[2] - 6.0).abs() < 1e-6, "{i:?}");
        assert!(i.point[0] > 5.0 && i.point[0] < 9.0 && i.point[1] > 0.0 && i.point[1] < 3.0);
        assert!(i.layer_z > 6.0 && i.layer_z < 6.1);
        assert!((i.area_mm2 - 12.0).abs() < 1.5, "{i:?}");
        assert_eq!(i.normal, [0.0, 0.0, -1.0]);
        // Lifted off the plate, the post's foot is an island too.
        let mut lifted = m.clone();
        lifted.transform(&rs_mesh::Mat4::translation(Vec3::new(0.0, 0.0, 2.0)));
        let bvh = Bvh::build(&lifted);
        assert_eq!(
            find_islands(&lifted, &bvh, &IslandOptions::default()).len(),
            2
        );
        assert!(find_islands(&Mesh::default(), &bvh, &IslandOptions::default()).is_empty());
    }

    /// A fin standing on the plate, 12 mm long and 1 mm wide at its root
    /// with its edge tapering to nothing, leaning 20° (it holds itself)
    /// across a grid it runs slantwise to.
    fn tapering_fin() -> Mesh {
        let (a, lean) = (27f64.to_radians(), 20f64.to_radians());
        let (u, w) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
        // Root corners and the edge's end, anticlockwise from above.
        let foot = [
            [-w[0] / 2.0, -w[1] / 2.0],
            [12.0 * u[0], 12.0 * u[1]],
            [w[0] / 2.0, w[1] / 2.0],
        ];
        let (height, shift) = (10.0, 10.0 * lean.tan());
        let mut positions = Vec::new();
        for (z, by) in [(0.0, 0.0), (height, shift)] {
            for [x, y] in foot {
                positions.push([(x + by * w[0]) as f32, (y + by * w[1]) as f32, z as f32]);
            }
        }
        let mut triangles = vec![[0, 2, 1], [3, 4, 5]];
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            triangles.push([a, b, b + 3]);
            triangles.push([a, b + 3, a + 3]);
        }
        Mesh::new(positions, triangles)
    }

    /// The grid sees only scattered cells along the fin's taper, bits
    /// broken off the rest of each layer's outline, which rests on the
    /// layer below: none is an island. A block floating beside it is.
    #[test]
    fn a_taper_thinner_than_a_cell_is_no_island() {
        let fin = tapering_fin();
        assert!(rs_mesh::analyze(&fin).open_edges == 0 && fin.signed_volume() > 0.0);
        let mut with_block = fin.clone();
        with_block.append(&cuboid(
            Vec3::new(-8.0, -8.0, 6.0),
            Vec3::new(-5.0, -5.0, 8.0),
        ));
        for p in IslandPrecision::ALL {
            let bvh = Bvh::build(&fin);
            assert_eq!(find_islands(&fin, &bvh, &p.options()), [], "{p:?}");
            let bvh = Bvh::build(&with_block);
            let found = find_islands(&with_block, &bvh, &p.options());
            assert!(
                found.len() == 1 && (found[0].point[2] - 6.0).abs() < 1e-6,
                "{p:?}: {found:?}"
            );
        }
    }

    /// A 3 mm block held up by a pin 0.05 mm across, a quarter of a cell,
    /// that reaches 0.05 mm into its underside: under the pin (`at`, its
    /// corner) or partly under the block's edge (`at` on that edge).
    fn block_on_a_pin(at: [f64; 2], gap: f64) -> Mesh {
        let pin = 0.05;
        let mut m = cuboid(
            Vec3::new(at[0], at[1], 0.0),
            Vec3::new(at[0] + pin, at[1] + pin, 3.05 - gap),
        );
        m.append(&cuboid(Vec3::new(0.0, 0.0, 3.0), Vec3::new(3.0, 3.0, 5.0)));
        m
    }

    /// A pin too thin to fill a grid cell still holds what it reaches into,
    /// as the printed layers show (the pin's pixels and the block's
    /// overlap), wherever it falls on the grid, under the block's middle
    /// or across its edge; the block is an island once the pin stops
    /// short of it.
    #[test]
    fn a_pin_thinner_than_a_cell_holds_what_it_reaches() {
        let opts = IslandOptions::default();
        for k in 0..8 {
            let shift = k as f64 * 0.025;
            for at in [
                [1.5 + shift, 1.5 + shift],
                [-0.02 + shift * 0.1, 1.5 + shift],
            ] {
                let m = block_on_a_pin(at, 0.0);
                let bvh = Bvh::build(&m);
                assert_eq!(find_islands(&m, &bvh, &opts), [], "pin at {at:?}");
                let m = block_on_a_pin(at, 0.25);
                let bvh = Bvh::build(&m);
                let found = find_islands(&m, &bvh, &opts);
                assert!(
                    found.iter().any(|i| (i.point[2] - 3.0).abs() < 1e-6),
                    "pin short of the block at {at:?}: {found:?}"
                );
            }
        }
    }

    #[test]
    fn precision_and_smallest_area() {
        let mut m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 10.0));
        m.append(&cuboid(Vec3::new(5.0, 0.0, 6.0), Vec3::new(9.0, 3.0, 8.0)));
        let bvh = Bvh::build(&m);
        for p in IslandPrecision::ALL {
            assert_eq!(IslandPrecision::parse(p.name()), Some(p));
            let found = find_islands(&m, &bvh, &p.options());
            assert_eq!(found.len(), 1, "{p:?}");
            let close = if p == IslandPrecision::Fine { 0.5 } else { 3.0 };
            assert!((found[0].area_mm2 - 12.0).abs() < close, "{p:?} {found:?}");
        }
        let at_least = |a: f64| {
            let opts = IslandOptions {
                min_area_mm2: a,
                ..IslandOptions::default()
            };
            find_islands(&m, &bvh, &opts).len()
        };
        assert_eq!((at_least(10.0), at_least(20.0)), (1, 0));
    }
}
