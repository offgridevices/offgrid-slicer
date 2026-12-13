//! Suction-cup detection.
//!
//! On an inverted resin printer each layer is cured against the vat film
//! and then peeled off it. If, at that moment, the layer encloses a pocket
//! of resin whose only opening is the film itself, peeling has to stretch
//! that sealed pocket: a suction cup. It pulls on the part and the film
//! every layer until the pocket is vented or closed.
//!
//! Criterion (layer by layer, in print order from the plate upwards):
//!
//! 1. Voxelise the solid at `xy_mm` × `layer_mm` (non-zero winding rule
//!    along vertical rays; cells in `voids`, e.g. drain-hole cylinders, are
//!    air). The grid has a one-cell air margin around the model and starts
//!    at the plate.
//! 2. Air cells are connected to their four in-layer neighbours and to the
//!    cell directly below. Air is *vented* when, within the layers printed
//!    so far, it connects to the margin (the open vat). The plate seals the
//!    bottom of the first layer.
//! 3. An air region of the current layer that is not vented is sealed
//!    against the film: it is part of a suction cup at this layer.
//! 4. Sealed regions that overlap from one layer to the next form one cup.
//!    Cups whose largest sealed cross-section is below `min_area_mm2` are
//!    ignored (by default regions under 20 pixels at 0.4 mm).
//!
//! A cup that is still sealed when the print ends is a closed cavity
//! (`enclosed`): it also traps uncured resin. A drain hole through the
//! floor of the cup at [`SuctionCup::vent_point`] vents it from its first
//! sealed layer on.

use rs_mesh::{Aabb, Bvh, Mesh, RayHit, Vec3};

/// Suction-cup analysis resolution, XY and Z.
pub const DEFAULT_SUCTION_RESOLUTION_MM: f64 = 0.4;
/// Minimum region size, 20 pixels at 0.4 mm.
pub const DEFAULT_SUCTION_MIN_AREA_MM2: f64 = 20.0 * 0.4 * 0.4;
/// Admission limit: grid cells per layer (memory is about 16 bytes per
/// cell, so ≈ 270 MB at the limit; e.g. 218 × 123 mm at 0.02 mm fits).
pub const MAX_SUCTION_LAYER_CELLS: usize = 1 << 24;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SuctionSettings {
    /// Cell size in X and Y (mm).
    pub xy_mm: f64,
    /// Layer height of the analysis (mm).
    pub layer_mm: f64,
    /// Cups whose largest sealed cross-section is smaller are not reported.
    pub min_area_mm2: f64,
    /// Height of the build plate (the grid starts here, or at the model's
    /// lowest point if that is lower).
    pub plate_z: f64,
    /// The solids are sliced with their inside left unlit (a hollow print
    /// without a hollowed mesh): that inside is liquid resin, not solid.
    pub unlit_inside: Option<UnlitInside>,
}

/// The inside of a solid that slicing leaves unlit: every point at least
/// `wall_mm` inside the layer's outline and `skin_mm` below and above the
/// solid's top and bottom surfaces (as the slicer's interior effect
/// leaves it; its inner walls or struts are not modelled).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnlitInside {
    pub wall_mm: f64,
    pub skin_mm: f64,
}

impl Default for SuctionSettings {
    fn default() -> Self {
        Self {
            xy_mm: DEFAULT_SUCTION_RESOLUTION_MM,
            layer_mm: DEFAULT_SUCTION_RESOLUTION_MM,
            min_area_mm2: DEFAULT_SUCTION_MIN_AREA_MM2,
            plate_z: 0.0,
            unlit_inside: None,
        }
    }
}

/// One suction cup.
#[derive(Debug, Clone, PartialEq)]
pub struct SuctionCup {
    /// Where to vent it: a cell near the middle of the cup's first sealed
    /// layer, at that layer's mid-height. The floor of the cup is just
    /// below; a drain hole from here down (or sideways) to the outside
    /// removes the cup.
    pub vent_point: Vec3,
    /// Centre of the sealed air.
    pub centroid: Vec3,
    /// Bottom of the first and top of the last sealed layer.
    pub z_min: f64,
    pub z_max: f64,
    /// Sealed air summed over the layers (mm³).
    pub volume_mm3: f64,
    /// Largest sealed cross-section (mm²): the area under suction at the
    /// worst layer.
    pub max_area_mm2: f64,
    /// Height (layer mid-height) of that largest cross-section.
    pub max_area_z: f64,
    /// Bounds of the sealed cells.
    pub bounds: Aabb,
    /// Still sealed at the end of the print: a closed cavity that also
    /// traps resin.
    pub enclosed: bool,
    /// The unlit inside it was found with ([`SuctionSettings::unlit_inside`]):
    /// a vent into it needs to reach only past the lit skin.
    pub unlit: Option<UnlitInside>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SuctionError {
    InvalidSetting {
        setting: &'static str,
        value: f64,
    },
    /// No triangles, an out-of-range index or a non-finite coordinate.
    InvalidMesh {
        detail: &'static str,
    },
    /// The layer grid would exceed [`MAX_SUCTION_LAYER_CELLS`]; use a
    /// coarser `xy_mm`.
    GridTooLarge {
        layer_cells: usize,
        limit: usize,
    },
}

impl std::fmt::Display for SuctionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSetting { setting, value } => {
                write!(f, "suction-cup setting {setting} has invalid value {value}")
            }
            Self::InvalidMesh { detail } => write!(f, "cannot analyse mesh: {detail}"),
            Self::GridTooLarge { layer_cells, limit } => write!(
                f,
                "suction-cup grid has {layer_cells} cells per layer (limit {limit}); \
                 increase xy_mm"
            ),
        }
    }
}

impl std::error::Error for SuctionError {}

/// Find suction cups of `solids` (world coordinates, Z up from the plate;
/// overlapping shells and inside-out cavity shells combine by the non-zero
/// rule, as in the slicer). `voids` are removed from the solid (e.g. drain
/// holes). Cups are sorted by volume, largest first.
pub fn detect_suction_cups(
    solids: &[&Mesh],
    voids: &[&Mesh],
    settings: &SuctionSettings,
) -> Result<Vec<SuctionCup>, SuctionError> {
    let find = || {
        let (sweep, columns, nz, unlit) = sweep_for(solids, voids, settings)?;
        Ok(sweep.run(&columns, nz, settings.min_area_mm2, unlit))
    };
    // In threads of its own: in the shared ones it would wait for whatever
    // fills them (slicing, say) and its warnings come late. The same cups
    // with any number of threads.
    match pool() {
        Some(pool) => pool.install(find),
        None => find(),
    }
}

/// The threads [`detect_suction_cups`] runs in, made once (none if they
/// could not be made: it then runs in the shared ones).
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .thread_name(|k| format!("suction cups {k}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// The sweep [`detect_suction_cups`] makes of `solids` and `voids`: its
/// grid, the columns' crossings, the layer count and the unlit inside.
fn sweep_for(
    solids: &[&Mesh],
    voids: &[&Mesh],
    settings: &SuctionSettings,
) -> Result<(Sweep, Columns, usize, Option<Unlit>), SuctionError> {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let bad = |setting, value| Err(SuctionError::InvalidSetting { setting, value });
    if !positive(settings.xy_mm) {
        return bad("xy_mm", settings.xy_mm);
    }
    if !positive(settings.layer_mm) {
        return bad("layer_mm", settings.layer_mm);
    }
    if !(settings.min_area_mm2.is_finite() && settings.min_area_mm2 >= 0.0) {
        return bad("min_area_mm2", settings.min_area_mm2);
    }
    if !settings.plate_z.is_finite() {
        return bad("plate_z", settings.plate_z);
    }
    if let Some(u) = settings.unlit_inside {
        if !positive(u.wall_mm) {
            return bad("unlit_inside.wall_mm", u.wall_mm);
        }
        if !positive(u.skin_mm) {
            return bad("unlit_inside.skin_mm", u.skin_mm);
        }
    }
    for m in solids.iter().chain(voids) {
        let n = m.positions.len();
        if m.triangles.iter().flatten().any(|&i| i as usize >= n) {
            return Err(SuctionError::InvalidMesh {
                detail: "vertex index out of range",
            });
        }
        if m.positions.iter().flatten().any(|c| !c.is_finite()) {
            return Err(SuctionError::InvalidMesh {
                detail: "non-finite vertex coordinates",
            });
        }
    }
    let mut bounds = Aabb::EMPTY;
    for m in solids {
        if !m.triangles.is_empty() {
            bounds = bounds.union(m.bounds());
        }
    }
    if bounds.is_empty() {
        return Err(SuctionError::InvalidMesh {
            detail: "no triangles",
        });
    }
    let (h, dz) = (settings.xy_mm, settings.layer_mm);
    let x0 = bounds.min.x - h;
    let y0 = bounds.min.y - h;
    let nx = ((bounds.max.x - bounds.min.x) / h).ceil() as usize + 2;
    let ny = ((bounds.max.y - bounds.min.y) / h).ceil() as usize + 2;
    let cells = nx.saturating_mul(ny);
    if cells > MAX_SUCTION_LAYER_CELLS {
        return Err(SuctionError::GridTooLarge {
            layer_cells: cells,
            limit: MAX_SUCTION_LAYER_CELLS,
        });
    }
    let z0 = settings.plate_z.min(bounds.min.z);
    // One extra layer above the model: open cups vent there.
    let nz = ((bounds.max.z - z0) / dz).ceil().max(0.0) as usize + 1;
    let grid = Grid { x0, y0, h, nx, ny };
    let columns = Columns::build(&grid, solids, voids);
    let unlit = settings.unlit_inside.map(|u| Unlit {
        // A square of this half side in cells fits inside the wall's circle's square.
        half: (u.wall_mm / h).round().max(1.0) as usize,
        skin: u.skin_mm as f32,
        from: u,
    });
    Ok((Sweep::new(grid, z0, dz), columns, nz, unlit))
}

#[derive(Debug, Clone, Copy)]
struct Grid {
    x0: f64,
    y0: f64,
    h: f64,
    nx: usize,
    ny: usize,
}

/// Vertical-ray crossings per grid column, sorted by height.
struct Columns {
    /// Column `c` owns `items[start[c]..start[c + 1]]`.
    start: Vec<u32>,
    /// (z, change of solid winding, change of void winding) going upwards.
    items: Vec<(f32, i8, i8)>,
}

impl Columns {
    fn build(g: &Grid, solids: &[&Mesh], voids: &[&Mesh]) -> Self {
        let mut raw: Vec<(u32, f32, i8, i8)> = Vec::new();
        for (meshes, is_void) in [(solids, false), (voids, true)] {
            for m in meshes {
                for t in 0..m.triangles.len() {
                    rasterize(g, &m.triangle(t), |col, z, d| {
                        let (ds, dv) = if is_void { (0, d) } else { (d, 0) };
                        raw.push((col, z as f32, ds, dv));
                    });
                }
            }
        }
        raw.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut start = vec![0u32; g.nx * g.ny + 1];
        for r in &raw {
            start[r.0 as usize + 1] += 1;
        }
        for c in 0..g.nx * g.ny {
            start[c + 1] += start[c];
        }
        let items = raw.into_iter().map(|(_, z, s, v)| (z, s, v)).collect();
        Self { start, items }
    }
}

/// Edge function of p against the directed edge a→b, computed so that the
/// reversed edge gives exactly the negated value (shared edges agree).
fn edge(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    let f =
        |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    if (a[0], a[1]) < (b[0], b[1]) {
        f(a, b)
    } else {
        -f(b, a)
    }
}

/// Call `hit(column, z, winding change)` for every column centre inside the
/// triangle's XY projection. Points on shared edges and vertices are
/// assigned to exactly one triangle of a consistently facing pair (top-left
/// rule), so a closed surface is counted once per crossing.
fn rasterize(g: &Grid, t: &[Vec3; 3], mut hit: impl FnMut(u32, f64, i8)) {
    let p = t.map(|v| [v.x, v.y]);
    let area = edge(p[0], p[1], p[2]);
    if area == 0.0 || !area.is_finite() {
        return; // vertical or degenerate: a vertical ray does not cross it
    }
    // Facing up (counter-clockwise from above): the ray leaves the solid.
    let delta: i8 = if area > 0.0 { -1 } else { 1 };
    let (a, b, c) = if area > 0.0 { (0, 1, 2) } else { (0, 2, 1) };
    let (pa, pb, pc) = (p[a], p[b], p[c]);
    let (za, zb, zc) = (t[a].z, t[b].z, t[c].z);
    let area = area.abs();
    let top_left = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        dy < 0.0 || (dy == 0.0 && dx < 0.0)
    };
    let tl = [top_left(pb, pc), top_left(pc, pa), top_left(pa, pb)];
    let lo_x = pa[0].min(pb[0]).min(pc[0]);
    let hi_x = pa[0].max(pb[0]).max(pc[0]);
    let lo_y = pa[1].min(pb[1]).min(pc[1]);
    let hi_y = pa[1].max(pb[1]).max(pc[1]);
    let cell = |v: f64, o: f64| ((v - o) / g.h - 0.5).ceil().max(0.0) as usize;
    let i0 = cell(lo_x, g.x0);
    let j0 = cell(lo_y, g.y0);
    let i1 = (((hi_x - g.x0) / g.h - 0.5).floor().max(-1.0) + 1.0) as usize;
    let j1 = (((hi_y - g.y0) / g.h - 0.5).floor().max(-1.0) + 1.0) as usize;
    for j in j0..j1.min(g.ny) {
        let y = g.y0 + (j as f64 + 0.5) * g.h;
        for i in i0..i1.min(g.nx) {
            let q = [g.x0 + (i as f64 + 0.5) * g.h, y];
            let w = [edge(pb, pc, q), edge(pc, pa, q), edge(pa, pb, q)];
            if (0..3).all(|k| w[k] > 0.0 || (w[k] == 0.0 && tl[k])) {
                let z = (w[0] * za + w[1] * zb + w[2] * zc) / area;
                hit((j * g.nx + i) as u32, z, delta);
            }
        }
    }
}

/// Growable union-find whose roots carry a flag (OR-ed on union).
#[derive(Default)]
struct FlagDsu {
    parent: Vec<u32>,
    flag: Vec<bool>,
}

impl FlagDsu {
    fn push(&mut self, flag: bool) -> u32 {
        self.parent.push(self.parent.len() as u32);
        self.flag.push(flag);
        (self.parent.len() - 1) as u32
    }
    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let g = self.parent[self.parent[x as usize] as usize];
            self.parent[x as usize] = g;
            x = g;
        }
        x
    }
    fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            self.parent[hi as usize] = lo;
            self.flag[lo as usize] |= self.flag[hi as usize];
        }
    }
    fn flagged(&mut self, x: u32) -> bool {
        let r = self.find(x);
        self.flag[r as usize]
    }
}

/// Per-layer air region ("node").
#[derive(Debug, Clone, Copy, PartialEq)]
struct Region {
    layer: u32,
    cells: u32,
    sum_i: f64,
    sum_j: f64,
    min: [u32; 2],
    max: [u32; 2],
    /// Cell nearest the centroid (filled for sealed regions only).
    rep: [u32; 2],
    sealed: bool,
}

/// Air cells `[a, b)` of row `j` of a layer.
#[derive(Clone, Copy)]
struct Run {
    j: usize,
    a: usize,
    b: usize,
}

/// The root of `x`, halving the path on the way.
fn find_root(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let g = parent[parent[x as usize] as usize];
        parent[x as usize] = g;
        x = g;
    }
    x
}

/// Join the sets of `a` and `b`, keeping the smaller root.
fn union_min(parent: &mut [u32], a: u32, b: u32) {
    let (a, b) = (find_root(parent, a), find_root(parent, b));
    if a != b {
        parent[a.max(b) as usize] = a.min(b);
    }
}

/// Labels the air of a layer (4-connected), a run of air cells along a
/// row at a time. Each region is numbered by its first cell in row order,
/// as a cell-by-cell flood would, and gets the same counts and sums.
#[derive(Default)]
struct Labeler {
    runs: Vec<Run>,
    /// Row `j`'s runs are `runs[row_start[j]..row_start[j + 1]]`.
    row_start: Vec<usize>,
    parent: Vec<u32>,
    /// Per new region: sums of its cells' columns and rows (whole numbers).
    sums: Vec<(u64, u64)>,
    /// Per new region: whether it touches the grid's border.
    borders: Vec<bool>,
}

impl Labeler {
    /// Label layer `k`'s air cells into `cur` (`u32::MAX` elsewhere) and
    /// push its regions onto `regions`; `borders` then says which of them
    /// touch the grid's border.
    fn label(
        &mut self,
        nx: usize,
        ny: usize,
        k: u32,
        air: impl Fn(usize) -> bool,
        cur: &mut [u32],
        regions: &mut Vec<Region>,
    ) {
        let first = regions.len();
        self.runs.clear();
        self.row_start.clear();
        for j in 0..ny {
            self.row_start.push(self.runs.len());
            let mut i = 0;
            while i < nx {
                if air(j * nx + i) {
                    let a = i;
                    while i < nx && air(j * nx + i) {
                        i += 1;
                    }
                    self.runs.push(Run { j, a, b: i });
                } else {
                    i += 1;
                }
            }
        }
        self.row_start.push(self.runs.len());
        // Runs on neighbouring rows that share a column are joined; a
        // region's root is its first run.
        let parent = &mut self.parent;
        parent.clear();
        parent.extend(0..self.runs.len() as u32);
        for j in 1..ny {
            let (mut p, pe) = (self.row_start[j - 1], self.row_start[j]);
            let (mut q, qe) = (self.row_start[j], self.row_start[j + 1]);
            while p < pe && q < qe {
                let (rp, rq) = (self.runs[p], self.runs[q]);
                if rp.a < rq.b && rq.a < rp.b {
                    union_min(parent, p as u32, q as u32);
                }
                if rp.b <= rq.b {
                    p += 1;
                } else {
                    q += 1;
                }
            }
        }
        cur.fill(u32::MAX);
        self.sums.clear();
        self.borders.clear();
        for (r, run) in self.runs.iter().enumerate() {
            let root = find_root(parent, r as u32) as usize;
            let id = if root == r {
                regions.push(Region {
                    layer: k,
                    cells: 0,
                    sum_i: 0.0,
                    sum_j: 0.0,
                    min: [u32::MAX; 2],
                    max: [0; 2],
                    rep: [0; 2],
                    sealed: false,
                });
                self.sums.push((0, 0));
                self.borders.push(false);
                (regions.len() - 1) as u32
            } else {
                let o = self.runs[root];
                cur[o.j * nx + o.a]
            };
            let Run { j, a, b } = *run;
            cur[j * nx + a..j * nx + b].fill(id);
            let len = (b - a) as u64;
            let n = id as usize - first;
            self.sums[n].0 += (a as u64 + b as u64 - 1) * len / 2;
            self.sums[n].1 += j as u64 * len;
            self.borders[n] |= a == 0 || j == 0 || b == nx || j + 1 == ny;
            let g = &mut regions[id as usize];
            g.cells += len as u32;
            g.min = [g.min[0].min(a as u32), g.min[1].min(j as u32)];
            g.max = [g.max[0].max(b as u32 - 1), g.max[1].max(j as u32)];
        }
        for (g, &(si, sj)) in regions[first..].iter_mut().zip(&self.sums) {
            // Whole numbers below 2^53: exactly what adding cell by cell
            // in floating point gives.
            g.sum_i = si as f64;
            g.sum_j = sj as f64;
        }
    }
}

/// One layer's air, labelled from 0 ([`Labeler::label`]).
struct Layer {
    labels: Vec<u32>,
    regions: Vec<Region>,
    borders: Vec<bool>,
    /// Its regions and the layer below's that touch, each pair once, in
    /// order (both numbered from 0).
    below: Vec<(u32, u32)>,
}

struct Sweep {
    g: Grid,
    z0: f64,
    dz: f64,
}

/// [`UnlitInside`] in grid units.
#[derive(Clone, Copy)]
struct Unlit {
    /// Cells kept solid inside the outline (the square erosion's half side).
    half: usize,
    skin: f32,
    from: UnlitInside,
}

/// Cells of a layer that are unlit inside: solid, solid `skin` below and
/// above along their column, and with every cell within `half` cells
/// (a square) solid in the layer, at height `z` (`cursor` is each
/// column's place there). `solid` is the layer's solid; `out` is
/// overwritten.
fn unlit_cells(
    g: &Grid,
    cols: &Columns,
    (cursor, z): (&[u32], f32),
    u: Unlit,
    solid: &[bool],
    out: &mut Vec<bool>,
    scratch: &mut Vec<bool>,
) {
    let (nx, ny) = (g.nx, g.ny);
    // Along X, then along Y: a square erosion of the layer's solid.
    scratch.clear();
    scratch.resize(nx * ny, false);
    let erode = |get: &dyn Fn(usize) -> bool, len: usize, set: &mut dyn FnMut(usize, bool)| {
        // Distance to the nearest non-solid cell on either side.
        let mut left = vec![0usize; len];
        let mut run = 0;
        for (i, l) in left.iter_mut().enumerate() {
            run = if get(i) { run + 1 } else { 0 };
            *l = run;
        }
        let mut run = 0;
        for i in (0..len).rev() {
            run = if get(i) { run + 1 } else { 0 };
            set(i, left[i] > u.half && run > u.half);
        }
    };
    for j in 0..ny {
        let row = &solid[j * nx..(j + 1) * nx];
        let dst = &mut scratch[j * nx..(j + 1) * nx];
        erode(&|i| row[i], nx, &mut |i, v| dst[i] = v);
    }
    out.clear();
    out.resize(nx * ny, false);
    for i in 0..nx {
        let src = &*scratch;
        let dst = &mut *out;
        erode(&|j| src[j * nx + i], ny, &mut |j, v| dst[j * nx + i] = v);
    }
    // Skin: the nearest top or bottom surface along the column is far enough.
    for c in 0..nx * ny {
        if !out[c] {
            continue;
        }
        let (lo, hi) = (cols.start[c] as usize, cols.start[c + 1] as usize);
        let at = cursor[c] as usize;
        let above = cols.items[at..hi].iter().find(|it| it.1 != 0);
        let below = cols.items[lo..at].iter().rev().find(|it| it.1 != 0);
        out[c] = above.is_some_and(|it| it.0 >= z + u.skin)
            && below.is_some_and(|it| it.0 <= z - u.skin);
    }
}

impl Sweep {
    fn new(g: Grid, z0: f64, dz: f64) -> Self {
        Self { g, z0, dz }
    }

    /// [`Sweep::run`] one layer after another on one thread, as it was
    /// first written: what the layers in parallel must give exactly.
    #[cfg(test)]
    fn run_serial(
        &self,
        cols: &Columns,
        nz: usize,
        min_area: f64,
        unlit: Option<Unlit>,
    ) -> Vec<SuctionCup> {
        let Grid { nx, ny, .. } = self.g;
        let n = nx * ny;
        let mut cursor: Vec<u32> = cols.start[..n].to_vec();
        let mut wind = vec![(0i32, 0i32); n];
        let mut prev = vec![u32::MAX; n];
        let mut cur = vec![u32::MAX; n];
        let mut regions: Vec<Region> = Vec::new();
        let mut vent = FlagDsu::default();
        let mut cups = FlagDsu::default();
        let mut labeler = Labeler::default();
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let (mut solid, mut inside, mut scratch) = (Vec::new(), Vec::new(), Vec::new());
        for k in 0..nz {
            let z = (self.z0 + (k as f64 + 0.5) * self.dz) as f32;
            // Winding numbers at this layer's mid-height.
            for c in 0..n {
                let end = cols.start[c + 1];
                let mut p = cursor[c];
                while p < end && cols.items[p as usize].0 < z {
                    let (_, s, v) = cols.items[p as usize];
                    wind[c].0 += i32::from(s);
                    wind[c].1 += i32::from(v);
                    p += 1;
                }
                cursor[c] = p;
            }
            inside.clear();
            if let Some(u) = unlit {
                solid.clear();
                solid.extend(wind.iter().map(|w| w.0 != 0 && w.1 == 0));
                unlit_cells(
                    &self.g,
                    cols,
                    (&cursor, z),
                    u,
                    &solid,
                    &mut inside,
                    &mut scratch,
                );
            }
            let air = |c: usize| wind[c].0 == 0 || wind[c].1 != 0 || inside.get(c) == Some(&true);
            let first = regions.len() as u32;
            labeler.label(nx, ny, k as u32, air, &mut cur, &mut regions);
            for &border in &labeler.borders {
                vent.push(border);
                cups.push(false);
            }
            // Connect to the air directly below (printed already).
            pairs.clear();
            for c in 0..n {
                let (a, b) = (cur[c], prev[c]);
                if a != u32::MAX && b != u32::MAX && pairs.last() != Some(&(a, b)) {
                    pairs.push((a, b));
                }
            }
            pairs.sort_unstable();
            pairs.dedup();
            for &(a, b) in &pairs {
                vent.union(a, b);
            }
            // Sealed regions join the cup of the regions they sit on.
            let mut any_sealed = false;
            for id in first..regions.len() as u32 {
                let sealed = !vent.flagged(id);
                regions[id as usize].sealed = sealed;
                any_sealed |= sealed;
            }
            for &(a, b) in &pairs {
                if regions[a as usize].sealed {
                    cups.union(a, b);
                }
            }
            if any_sealed {
                self.pick_reps(&cur, &mut regions, first);
            }
            std::mem::swap(&mut prev, &mut cur);
        }
        let mut found = self.collect(&regions, &mut vent, &mut cups, min_area);
        for c in &mut found {
            c.unlit = unlit.map(|u| u.from);
        }
        found
    }

    /// Each layer's air (what is not solid, or is unlit inside), labelled
    /// into regions; the regions join those of the layer below that they
    /// touch, and those that join no region open to the grid's border are
    /// sealed: suction cups, measured by [`Sweep::collect`].
    ///
    /// The layers are found and labelled in parallel, a batch at a time
    /// (each needs only the columns' crossings below it); then, in layer
    /// order, they are numbered and joined, exactly as one layer after
    /// another would ([`Sweep::run_serial`] in the tests).
    fn run(
        &self,
        cols: &Columns,
        nz: usize,
        min_area: f64,
        unlit: Option<Unlit>,
    ) -> Vec<SuctionCup> {
        use rayon::prelude::*;
        let Grid { nx, ny, .. } = self.g;
        let n = nx * ny;
        // Each column's windings after each of its crossings: a layer's
        // windings are those below its height.
        let mut after = vec![(0i32, 0i32); cols.items.len()];
        {
            // A block of columns per task: each column's crossings are
            // its own run of `items`.
            let per = n.div_ceil(rayon::current_num_threads() * 4).max(1);
            let mut blocks = Vec::new();
            let mut rest = after.as_mut_slice();
            for c0 in (0..n).step_by(per) {
                let c1 = (c0 + per).min(n);
                let len = (cols.start[c1] - cols.start[c0]) as usize;
                let (block, tail) = rest.split_at_mut(len);
                blocks.push((c0, c1, block));
                rest = tail;
            }
            blocks.into_par_iter().for_each(|(c0, c1, block)| {
                let base = cols.start[c0] as usize;
                for c in c0..c1 {
                    let (lo, hi) = (cols.start[c] as usize, cols.start[c + 1] as usize);
                    let mut w = (0i32, 0i32);
                    for (out, &(_, s, v)) in block[lo - base..hi - base]
                        .iter_mut()
                        .zip(&cols.items[lo..hi])
                    {
                        w.0 += i32::from(s);
                        w.1 += i32::from(v);
                        *out = w;
                    }
                }
            });
        }
        let layer = |k: usize, labeler: &mut Labeler| -> Layer {
            let z = (self.z0 + (k as f64 + 0.5) * self.dz) as f32;
            let mut cursor = vec![0u32; n];
            let mut wind = vec![(0i32, 0i32); n];
            for c in 0..n {
                let (lo, hi) = (cols.start[c] as usize, cols.start[c + 1] as usize);
                let p = lo + cols.items[lo..hi].partition_point(|it| it.0 < z);
                cursor[c] = p as u32;
                if p > lo {
                    wind[c] = after[p - 1];
                }
            }
            let mut inside = Vec::new();
            if let Some(u) = unlit {
                let solid: Vec<bool> = wind.iter().map(|w| w.0 != 0 && w.1 == 0).collect();
                let mut scratch = Vec::new();
                unlit_cells(
                    &self.g,
                    cols,
                    (&cursor, z),
                    u,
                    &solid,
                    &mut inside,
                    &mut scratch,
                );
            }
            let air = |c: usize| wind[c].0 == 0 || wind[c].1 != 0 || inside.get(c) == Some(&true);
            let mut labels = vec![u32::MAX; n];
            let mut regions = Vec::new();
            labeler.label(nx, ny, k as u32, air, &mut labels, &mut regions);
            Layer {
                labels,
                regions,
                borders: std::mem::take(&mut labeler.borders),
                below: Vec::new(),
            }
        };
        // Which of a layer's regions touch which of the layer below's
        // (both numbered from 0), each pair once, in order.
        let touching = |cur: &[u32], below: &[u32]| -> Vec<(u32, u32)> {
            let mut pairs: Vec<(u32, u32)> = Vec::new();
            for (&a, &b) in cur.iter().zip(below) {
                if a != u32::MAX && b != u32::MAX && pairs.last() != Some(&(a, b)) {
                    pairs.push((a, b));
                }
            }
            pairs.sort_unstable();
            pairs.dedup();
            pairs
        };
        // Enough layers at once to keep every core busy, few enough to
        // keep their labels small.
        let batch = (rayon::current_num_threads() * 2).max(1);
        let mut prev: Option<(Layer, u32)> = None;
        let mut regions: Vec<Region> = Vec::new();
        let mut vent = FlagDsu::default();
        let mut cups = FlagDsu::default();
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for from in (0..nz).step_by(batch) {
            let mut layers: Vec<Layer> = (from..(from + batch).min(nz))
                .into_par_iter()
                .map_init(Labeler::default, |labeler, k| layer(k, labeler))
                .collect();
            let belows: Vec<Vec<(u32, u32)>> = (0..layers.len())
                .into_par_iter()
                .map(|i| {
                    let below = match i {
                        0 => prev.as_ref().map(|(l, _)| l.labels.as_slice()),
                        _ => Some(layers[i - 1].labels.as_slice()),
                    };
                    below.map_or_else(Vec::new, |b| touching(&layers[i].labels, b))
                })
                .collect();
            for (l, below) in layers.iter_mut().zip(belows) {
                l.below = below;
            }
            for cur in layers {
                let first = regions.len() as u32;
                regions.extend_from_slice(&cur.regions);
                for &border in &cur.borders {
                    vent.push(border);
                    cups.push(false);
                }
                // Connect to the air directly below (printed already).
                pairs.clear();
                if let Some((_, below_first)) = &prev {
                    pairs.extend(cur.below.iter().map(|&(a, b)| (a + first, b + below_first)));
                }
                for &(a, b) in &pairs {
                    vent.union(a, b);
                }
                // Sealed regions join the cup of the regions they sit on.
                let mut any_sealed = false;
                for id in first..regions.len() as u32 {
                    let sealed = !vent.flagged(id);
                    regions[id as usize].sealed = sealed;
                    any_sealed |= sealed;
                }
                for &(a, b) in &pairs {
                    if regions[a as usize].sealed {
                        cups.union(a, b);
                    }
                }
                if any_sealed {
                    self.pick_reps_local(&cur.labels, &mut regions, first);
                }
                prev = Some((cur, first));
            }
        }
        let mut found = self.collect(&regions, &mut vent, &mut cups, min_area);
        for c in &mut found {
            c.unlit = unlit.map(|u| u.from);
        }
        found
    }

    /// [`Sweep::pick_reps`] for a layer labelled from 0: region `l` there
    /// is `first + l`.
    fn pick_reps_local(&self, labels: &[u32], regions: &mut [Region], first: u32) {
        let nx = self.g.nx;
        let mut best = vec![f64::INFINITY; regions.len() - first as usize];
        for (c, &l) in labels.iter().enumerate() {
            if l == u32::MAX || !regions[(first + l) as usize].sealed {
                continue;
            }
            let r = &mut regions[(first + l) as usize];
            let (i, j) = ((c % nx) as f64, (c / nx) as f64);
            let (ci, cj) = (r.sum_i / r.cells as f64, r.sum_j / r.cells as f64);
            let d = (i - ci).powi(2) + (j - cj).powi(2);
            let b = &mut best[l as usize];
            if d < *b {
                *b = d;
                r.rep = [i as u32, j as u32];
            }
        }
    }

    /// For each sealed region of the layer, the cell nearest its centroid.
    #[cfg(test)]
    fn pick_reps(&self, labels: &[u32], regions: &mut [Region], first: u32) {
        let nx = self.g.nx;
        let mut best = vec![f64::INFINITY; regions.len() - first as usize];
        for (c, &l) in labels.iter().enumerate() {
            if l == u32::MAX || !regions[l as usize].sealed {
                continue;
            }
            let r = &mut regions[l as usize];
            let (i, j) = ((c % nx) as f64, (c / nx) as f64);
            let (ci, cj) = (r.sum_i / r.cells as f64, r.sum_j / r.cells as f64);
            let d = (i - ci).powi(2) + (j - cj).powi(2);
            let b = &mut best[(l - first) as usize];
            if d < *b {
                *b = d;
                r.rep = [i as u32, j as u32];
            }
        }
    }

    fn collect(
        &self,
        regions: &[Region],
        vent: &mut FlagDsu,
        cups: &mut FlagDsu,
        min_area: f64,
    ) -> Vec<SuctionCup> {
        struct Acc {
            cup: SuctionCup,
            cells: f64,
            sum: Vec3,
            first: Option<(u32, u32)>, // layer, cells of the vent region
            layer: u32,
            layer_cells: u32,
            max_cells: u32,
        }
        let g = &self.g;
        let cell_area = g.h * g.h;
        let x = |i: u32| g.x0 + (f64::from(i) + 0.5) * g.h;
        let y = |j: u32| g.y0 + (f64::from(j) + 0.5) * g.h;
        let zc = |k: u32| self.z0 + (f64::from(k) + 0.5) * self.dz;
        let mut slot: Vec<u32> = vec![u32::MAX; regions.len()];
        let mut acc: Vec<Acc> = Vec::new();
        for (id, r) in regions.iter().enumerate() {
            if !r.sealed {
                continue;
            }
            let root = cups.find(id as u32) as usize;
            if slot[root] == u32::MAX {
                slot[root] = acc.len() as u32;
                acc.push(Acc {
                    cup: SuctionCup {
                        vent_point: Vec3::ZERO,
                        centroid: Vec3::ZERO,
                        z_min: self.z0 + f64::from(r.layer) * self.dz,
                        z_max: 0.0,
                        volume_mm3: 0.0,
                        max_area_mm2: 0.0,
                        max_area_z: 0.0,
                        bounds: Aabb::EMPTY,
                        enclosed: !vent.flagged(id as u32),
                        unlit: None,
                    },
                    cells: 0.0,
                    sum: Vec3::ZERO,
                    first: None,
                    layer: r.layer,
                    layer_cells: 0,
                    max_cells: 0,
                });
            }
            let a = &mut acc[slot[root] as usize];
            let n = f64::from(r.cells);
            a.cells += n;
            let z = zc(r.layer);
            a.sum = a.sum
                + Vec3::new(
                    g.x0 + (r.sum_i / n + 0.5) * g.h,
                    g.y0 + (r.sum_j / n + 0.5) * g.h,
                    z,
                ) * n;
            if a.first.is_none_or(|(l, c)| l == r.layer && r.cells > c) {
                a.first = Some((r.layer, r.cells));
                a.cup.vent_point = Vec3::new(x(r.rep[0]), y(r.rep[1]), z);
            }
            if r.layer == a.layer {
                a.layer_cells += r.cells;
            } else {
                a.layer = r.layer;
                a.layer_cells = r.cells;
            }
            if a.layer_cells > a.max_cells {
                a.max_cells = a.layer_cells;
                a.cup.max_area_z = z;
            }
            a.cup.z_max = self.z0 + f64::from(r.layer + 1) * self.dz;
            let half = g.h * 0.5;
            a.cup.bounds.include(Vec3::new(
                x(r.min[0]) - half,
                y(r.min[1]) - half,
                z - self.dz * 0.5,
            ));
            a.cup.bounds.include(Vec3::new(
                x(r.max[0]) + half,
                y(r.max[1]) + half,
                z + self.dz * 0.5,
            ));
        }
        let mut out: Vec<SuctionCup> = acc
            .into_iter()
            .map(|mut a| {
                a.cup.volume_mm3 = a.cells * cell_area * self.dz;
                a.cup.max_area_mm2 = f64::from(a.max_cells) * cell_area;
                a.cup.centroid = a.sum / a.cells;
                a.cup
            })
            .filter(|c| c.max_area_mm2 >= min_area)
            .collect();
        out.sort_by(|a, b| b.volume_mm3.total_cmp(&a.volume_mm3));
        out
    }
}

/// How far a vent reaches past the cup's inner surface, mm.
pub const VENT_INTO_CUP_MM: f64 = 1.0;

/// A straight drill that vents a suction cup: it starts at `outside`, on
/// the model's surface, and runs `depth_mm` along `inward` into the cup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VentPath {
    pub outside: Vec3,
    /// Unit direction from `outside` into the cup.
    pub inward: Vec3,
    pub depth_mm: f64,
}

/// The shortest straight drill from outside the model into `cup`: from its
/// [`SuctionCup::vent_point`] straight down, sideways or down at 45° (eight
/// ways each), out through the solid around it. A path that comes out on
/// the plate (within 0.5 mm of `plate_z`) is sealed by it and skipped.
/// `bvh` is built over the solid the cup was found in. `None` when no
/// direction leads out.
pub fn vent_path(bvh: &Bvh, cup: &SuctionCup, plate_z: f64) -> Option<VentPath> {
    vent_from(bvh, cup.vent_point, plate_z, false, cup.unlit)
}

/// How far past the lit skin a vent reaches into an unlit inside (mm): the
/// slicer gives a hole its own lit wall where it runs through the solid, so
/// the inside around a vent below its end is closed off.
pub const VENT_PAST_SKIN_MM: f64 = 0.1;

/// Whether `p`, inside the solid of `bvh`, is in its unlit inside `u`:
/// `skin_mm` from the nearest surface straight above and below, and
/// `wall_mm` from every surface across (a square, as the detector erodes).
fn is_unlit(bvh: &Bvh, p: Vec3, u: UnlitInside) -> bool {
    let clear = |d: Vec3, need: f64| bvh.ray_cast(p, d, need).is_none_or(|h| h.t >= need - 1e-9);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    clear(Vec3::Z, u.skin_mm)
        && clear(-Vec3::Z, u.skin_mm)
        && [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
            .iter()
            .all(|&(x, y)| clear(Vec3::new(x, y, 0.0), u.wall_mm))
        && [(d, d), (-d, d), (d, -d), (-d, -d)]
            .iter()
            .all(|&(x, y)| clear(Vec3::new(x, y, 0.0), u.wall_mm * std::f64::consts::SQRT_2))
}

/// The shortest straight drill from outside the model to `point`, which
/// lies in a pocket of the solid in `bvh` (a hollow inside, or the unlit
/// inside of a model sliced hollow, which is solid in `bvh`): straight
/// down, sideways or down at 45° (eight ways each), skipping paths that
/// come out on the plate (within 0.5 mm of `plate_z`). With `prefer_down`
/// straight down wins whenever it leads out, as drain holes through a
/// pocket's floor drain it best. A `point` inside the solid lies in its
/// unlit inside `unlit`: the vent reaches [`VENT_PAST_SKIN_MM`] past the
/// lit skin into it. `None` when no direction leads out.
pub fn vent_from(
    bvh: &Bvh,
    point: Vec3,
    plate_z: f64,
    prefer_down: bool,
    unlit: Option<UnlitInside>,
) -> Option<VentPath> {
    let mut dirs = vec![-Vec3::Z];
    for k in 0..8 {
        let a = std::f64::consts::TAU * f64::from(k) / 8.0;
        let side = Vec3::new(a.cos(), a.sin(), 0.0);
        dirs.push(side);
        dirs.push((side - Vec3::Z).normalized());
    }
    let mut hits: Vec<RayHit> = Vec::new();
    let mut best: Option<VentPath> = None;
    for (k, d) in dirs.into_iter().enumerate() {
        bvh.ray_hits(point, d, f64::INFINITY, &mut hits);
        // Count shells entered (non-zero rule, as the detector does): the
        // drill leaves the model where the count first returns to zero.
        // Surfaces met at the same distance count together, so two shells
        // that touch are not taken for a way out. A point already inside
        // the solid (the unlit inside of a model) starts counted in.
        let inside: i32 = -hits
            .iter()
            .map(|h| if h.front_face { 1 } else { -1 })
            .sum::<i32>();
        let mut depth = inside.max(0);
        let mut enter = (depth > 0).then_some(0.0);
        let mut exit = None;
        let mut i = 0;
        while i < hits.len() {
            let t = hits[i].t;
            let group = hits[i..].iter().take_while(|h| h.t - t < 1e-4).count();
            for h in &hits[i..i + group] {
                depth += if h.front_face { 1 } else { -1 };
            }
            if depth < 0 {
                break;
            }
            if depth > 0 {
                enter.get_or_insert(t);
            } else if enter.is_some() {
                exit = Some(&hits[i]);
                break;
            }
            i += group;
        }
        let (Some(enter), Some(exit)) = (enter, exit) else {
            continue;
        };
        if exit.point.z < plate_z + 0.5 {
            continue;
        }
        let through = exit.t - enter;
        let depth_mm = match unlit.filter(|_| inside > 0) {
            // From the outside in, to where the inside is first unlit.
            Some(u) => {
                const STEP: f64 = 0.05;
                let n = (through / STEP).ceil() as usize;
                (0..=n)
                    .map(|i| (i as f64 * STEP).min(through))
                    .find(|&s| is_unlit(bvh, exit.point - d * s, u))
                    .map_or(through, |s| s + VENT_PAST_SKIN_MM)
            }
            None => through + VENT_INTO_CUP_MM,
        };
        let path = VentPath {
            outside: exit.point,
            inward: -d,
            depth_mm,
        };
        if prefer_down && k == 0 {
            return Some(path);
        }
        if best.is_none_or(|b| path.depth_mm < b.depth_mm) {
            best = Some(path);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    /// The cell-by-cell flood the run labeling replaced: labels, regions
    /// and whether each touches the border.
    fn flood(nx: usize, ny: usize, air: &[bool]) -> (Vec<u32>, Vec<Region>, Vec<bool>) {
        let mut cur = vec![u32::MAX; nx * ny];
        let (mut regions, mut borders, mut stack) = (Vec::new(), Vec::new(), Vec::new());
        for s in 0..nx * ny {
            if cur[s] != u32::MAX || !air[s] {
                continue;
            }
            let id = regions.len() as u32;
            let mut r = Region {
                layer: 3,
                cells: 0,
                sum_i: 0.0,
                sum_j: 0.0,
                min: [u32::MAX; 2],
                max: [0; 2],
                rep: [0; 2],
                sealed: false,
            };
            let mut border = false;
            cur[s] = id;
            stack.push(s);
            while let Some(c) = stack.pop() {
                let (i, j) = (c % nx, c / nx);
                r.cells += 1;
                r.sum_i += i as f64;
                r.sum_j += j as f64;
                r.min = [r.min[0].min(i as u32), r.min[1].min(j as u32)];
                r.max = [r.max[0].max(i as u32), r.max[1].max(j as u32)];
                border |= i == 0 || j == 0 || i == nx - 1 || j == ny - 1;
                let mut n = Vec::new();
                if i > 0 {
                    n.push(c - 1);
                }
                if i + 1 < nx {
                    n.push(c + 1);
                }
                if j > 0 {
                    n.push(c - nx);
                }
                if j + 1 < ny {
                    n.push(c + nx);
                }
                for d in n {
                    if cur[d] == u32::MAX && air[d] {
                        cur[d] = id;
                        stack.push(d);
                    }
                }
            }
            regions.push(r);
            borders.push(border);
        }
        (cur, regions, borders)
    }

    #[test]
    fn run_labeling_matches_the_flood() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut labeler = Labeler::default();
        for case in 0..400 {
            let (nx, ny) = (1 + rnd(40) as usize, 1 + rnd(40) as usize);
            // Sparse to dense air, with blocks so regions have shape.
            let fill = rnd(100);
            let mut air: Vec<bool> = (0..nx * ny).map(|_| rnd(100) < fill).collect();
            for _ in 0..rnd(6) {
                let (x, y) = (rnd(nx as u64) as usize, rnd(ny as u64) as usize);
                let (w, h) = (1 + rnd(12) as usize, 1 + rnd(12) as usize);
                let v = rnd(2) == 0;
                for j in y..(y + h).min(ny) {
                    for i in x..(x + w).min(nx) {
                        air[j * nx + i] = v;
                    }
                }
            }
            let (want_cur, want, want_borders) = flood(nx, ny, &air);
            // Regions already found on earlier layers come first.
            let earlier = rnd(3) as usize;
            let mut regions = vec![flood(1, 1, &[true]).1[0]; earlier];
            let mut cur = vec![7; nx * ny];
            labeler.label(nx, ny, 3, |c| air[c], &mut cur, &mut regions);
            let shifted: Vec<u32> = want_cur
                .iter()
                .map(|&l| if l == u32::MAX { l } else { l + earlier as u32 })
                .collect();
            assert_eq!(cur, shifted, "case {case}");
            assert_eq!(regions[earlier..], want[..], "case {case}");
            assert_eq!(labeler.borders, want_borders, "case {case}");
        }
    }

    use super::*;
    use rs_mesh::cuboid;

    fn inverted(mut m: Mesh) -> Mesh {
        for t in &mut m.triangles {
            t.swap(1, 2);
        }
        m
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// An open box (cup): 20 × 20 × 10 outside, walls and floor 2 thick,
    /// opening at the top.
    fn cup(z: f64) -> Mesh {
        let mut m = cuboid(v(0.0, 0.0, z), v(20.0, 20.0, z + 2.0));
        m.append(&cuboid(v(0.0, 0.0, z + 2.0), v(2.0, 20.0, z + 10.0)));
        m.append(&cuboid(v(18.0, 0.0, z + 2.0), v(20.0, 20.0, z + 10.0)));
        m.append(&cuboid(v(2.0, 0.0, z + 2.0), v(18.0, 2.0, z + 10.0)));
        m.append(&cuboid(v(2.0, 18.0, z + 2.0), v(18.0, 20.0, z + 10.0)));
        m
    }

    #[test]
    fn upright_cup_is_a_suction_cup() {
        let m = cup(0.0);
        let cups = detect_suction_cups(&[&m], &[], &SuctionSettings::default()).unwrap();
        assert_eq!(cups.len(), 1, "{cups:?}");
        let c = &cups[0];
        assert!(!c.enclosed);
        // Sealed from the first layer above the floor to the rim.
        assert!(
            (c.z_min - 2.0).abs() < 0.41 && (c.z_max - 10.0).abs() < 0.41,
            "{c:?}"
        );
        assert!((c.max_area_mm2 - 256.0).abs() < 20.0, "{c:?}");
        assert!((c.volume_mm3 - 256.0 * 8.0).abs() < 200.0, "{c:?}");
        assert!((c.vent_point.x - 10.0).abs() < 0.5 && (c.vent_point.y - 10.0).abs() < 0.5);
        assert!(c.vent_point.z < 3.0);
    }

    #[test]
    fn upside_down_cup_on_the_plate_seals_but_raised_one_vents() {
        // Mirror the cup so its opening faces the plate.
        let mut m = cup(0.0);
        m.mirror(v(0.0, 0.0, 5.0), Vec3::Z);
        let cups = detect_suction_cups(&[&m], &[], &SuctionSettings::default()).unwrap();
        assert_eq!(cups.len(), 1, "{cups:?}");
        assert!(cups[0].enclosed);
        assert!(cups[0].z_min < 0.5);
        // Raised 5 mm on (unmodelled) supports: air reaches it from the side.
        m.transform(&rs_mesh::Mat4::translation(v(0.0, 0.0, 5.0)));
        let cups = detect_suction_cups(&[&m], &[], &SuctionSettings::default()).unwrap();
        assert!(cups.is_empty(), "{cups:?}");
    }

    #[test]
    fn hollow_cavity_and_drain_hole() {
        let mut m = cuboid(v(0.0, 0.0, 3.0), v(20.0, 20.0, 23.0));
        m.append(&inverted(cuboid(v(2.0, 2.0, 5.0), v(18.0, 18.0, 21.0))));
        let s = SuctionSettings::default();
        let cups = detect_suction_cups(&[&m], &[], &s).unwrap();
        assert_eq!(cups.len(), 1);
        assert!(cups[0].enclosed);
        assert!(
            (cups[0].volume_mm3 - 16.0 * 16.0 * 16.0).abs() < 300.0,
            "{cups:?}"
        );
        // A drain hole through the floor at the vent point removes it.
        let p = cups[0].vent_point;
        let hole = cuboid(
            v(p.x - 1.5, p.y - 1.5, p.z - 4.0),
            v(p.x + 1.5, p.y + 1.5, p.z + 0.5),
        );
        let cups = detect_suction_cups(&[&m], &[&hole], &s).unwrap();
        assert!(cups.is_empty(), "{cups:?}");
        // A hole in the side wall near the top only vents it from there on.
        let side = cuboid(v(-1.0, 8.0, 18.0), v(3.0, 12.0, 20.0));
        let cups = detect_suction_cups(&[&m], &[&side], &s).unwrap();
        assert_eq!(cups.len(), 1);
        assert!(!cups[0].enclosed);
        assert!((cups[0].z_max - 18.0).abs() < 0.5, "{cups:?}");
    }

    /// The layers found in parallel give exactly what one layer after
    /// another gives, on 1, 3 and 8 threads (so with batches ending at
    /// different layers): cups open and sealed, stacked, a hollow with and
    /// without a drain hole, round shapes on a fine grid, and an unlit
    /// inside.
    #[test]
    fn layers_in_parallel_give_exactly_the_sweep_one_by_one() {
        let mut hollow = cuboid(v(0.0, 0.0, 3.0), v(20.0, 20.0, 23.0));
        hollow.append(&inverted(cuboid(v(2.0, 2.0, 5.0), v(18.0, 18.0, 21.0))));
        let hole = cuboid(v(9.0, 9.0, 1.0), v(11.0, 11.0, 5.5));
        let mut stacked = cup(0.0);
        stacked.append(&cup(12.0));
        stacked.append(&inverted(cup(30.0)));
        let mut ball = rs_mesh::shapes::sphere(15.0, 64);
        ball.append(&inverted(rs_mesh::shapes::sphere(12.0, 48)));
        ball.transform(&rs_mesh::Mat4::translation(v(0.0, 0.0, 16.0)));
        let ring = rs_mesh::shapes::torus(12.0, 4.0, 48);
        let plain = SuctionSettings::default();
        let fine = SuctionSettings {
            xy_mm: 0.1,
            layer_mm: 0.1,
            ..SuctionSettings::default()
        };
        let unlit = SuctionSettings {
            unlit_inside: Some(UnlitInside {
                wall_mm: 1.5,
                skin_mm: 1.0,
            }),
            ..SuctionSettings::default()
        };
        let solid_block = cuboid(v(0.0, 0.0, 0.0), v(30.0, 30.0, 20.0));
        let cases: Vec<(&str, Vec<&Mesh>, Vec<&Mesh>, &SuctionSettings)> = vec![
            ("cup", vec![&stacked], vec![], &plain),
            ("hollow", vec![&hollow], vec![], &plain),
            ("hollow, drained", vec![&hollow], vec![&hole], &plain),
            ("hollow, fine grid", vec![&hollow], vec![], &fine),
            ("ring and ball", vec![&ring, &ball], vec![], &plain),
            ("unlit", vec![&solid_block, &hollow], vec![], &unlit),
        ];
        for (name, solids, voids, settings) in &cases {
            let (sweep, cols, nz, u) = sweep_for(solids, voids, settings).unwrap();
            let one_by_one = sweep.run_serial(&cols, nz, settings.min_area_mm2, u);
            for threads in [1, 3, 8] {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap();
                let parallel = pool.install(|| sweep.run(&cols, nz, settings.min_area_mm2, u));
                assert_eq!(parallel, one_by_one, "{name}, {threads} threads");
            }
            // Something to compare: every case but the drained hollow
            // has a cup.
            assert_eq!(
                one_by_one.is_empty(),
                *name == "hollow, drained",
                "{name}: {one_by_one:?}"
            );
        }
    }

    /// Timing, on request: the model in `RS_SWEEP_STL` (else a hollow
    /// block), plain and with an unlit inside.
    #[test]
    #[ignore = "timing: run with --ignored --nocapture"]
    fn sweep_timing() {
        let m = match std::env::var("RS_SWEEP_STL") {
            Ok(path) => {
                let m = rs_mesh::io::stl::read_stl(&std::fs::read(path).unwrap()).unwrap();
                let lo = m.bounds().min;
                m.transformed(&rs_mesh::Mat4::translation(v(-lo.x, -lo.y, -lo.z)))
            }
            Err(_) => {
                let mut m = cuboid(v(0.0, 0.0, 0.0), v(66.0, 66.0, 85.0));
                m.append(&inverted(cuboid(v(3.0, 3.0, 3.0), v(63.0, 63.0, 82.0))));
                m
            }
        };
        let unlit = SuctionSettings {
            unlit_inside: Some(UnlitInside {
                wall_mm: 1.5,
                skin_mm: 1.0,
            }),
            ..SuctionSettings::default()
        };
        for (name, s) in [("plain", SuctionSettings::default()), ("unlit", unlit)] {
            let (sweep, cols, nz, u) = sweep_for(&[&m], &[], &s).unwrap();
            for _ in 0..3 {
                let t = std::time::Instant::now();
                let a = sweep.run_serial(&cols, nz, s.min_area_mm2, u);
                let serial = t.elapsed();
                let t = std::time::Instant::now();
                let b = sweep.run(&cols, nz, s.min_area_mm2, u);
                eprintln!(
                    "{name} {}x{}x{nz}: one by one {serial:?}, in parallel {:?}, {} cups",
                    sweep.g.nx,
                    sweep.g.ny,
                    t.elapsed(),
                    a.len()
                );
                assert_eq!(a, b);
            }
        }
    }

    #[test]
    fn solid_and_small_pockets_are_ignored() {
        let m = cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
        assert!(
            detect_suction_cups(&[&m], &[], &SuctionSettings::default())
                .unwrap()
                .is_empty()
        );
        let mut p = m.clone();
        p.append(&inverted(cuboid(v(4.0, 4.0, 4.0), v(5.0, 5.0, 5.0))));
        assert!(
            detect_suction_cups(&[&p], &[], &SuctionSettings::default())
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            detect_suction_cups(
                &[&m],
                &[],
                &SuctionSettings {
                    xy_mm: 0.0,
                    ..Default::default()
                }
            ),
            Err(SuctionError::InvalidSetting { .. })
        ));
    }

    fn vented(m: &Mesh, plate_z: f64) -> (VentPath, Vec<SuctionCup>) {
        let settings = SuctionSettings {
            plate_z,
            ..SuctionSettings::default()
        };
        let cups = detect_suction_cups(&[m], &[], &settings).unwrap();
        assert_eq!(cups.len(), 1, "{cups:?}");
        let path = vent_path(&Bvh::build(m), &cups[0], plate_z).expect("a way out");
        let hole = crate::drain_hole(path.outside, path.inward, 2.0, path.depth_mm, 16);
        let after = detect_suction_cups(&[m], &[&hole], &settings).unwrap();
        (path, after)
    }

    #[test]
    fn a_raised_cup_is_vented_through_its_floor() {
        let (path, after) = vented(&cup(5.0), 0.0);
        assert!(path.inward.z > 0.99, "{path:?}");
        assert!((path.outside.z - 5.0).abs() < 1e-6, "{path:?}");
        assert!(
            (path.depth_mm - 2.0 - VENT_INTO_CUP_MM).abs() < 0.5,
            "{path:?}"
        );
        assert!(after.is_empty(), "{after:?}");
    }

    #[test]
    fn a_cup_high_on_a_solid_block_on_the_plate_is_vented_sideways() {
        // Straight down leads 17 mm through solid to the plate, which
        // seals it; the 2 mm wall is the way out.
        let mut m = cup(15.0);
        m.append(&cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 15.0)));
        let (path, after) = vented(&m, 0.0);
        assert!(path.inward.z.abs() < 1e-9, "{path:?}");
        assert!(path.depth_mm < 4.0, "{path:?}");
        assert!(after.is_empty(), "{after:?}");
    }
}
