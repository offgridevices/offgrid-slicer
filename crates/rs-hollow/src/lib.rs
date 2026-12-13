//! Hollowing for resin printing: an inner offset shell (optionally with a
//! strut lattice left inside the cavity) and drain-hole meshes.
//!
//! The slicer cuts the model and its inner shell into the same per-layer
//! contour list and fills with the non-zero rule. The inner shell is
//! therefore wound inside out (normals into the cavity): its contours come
//! out clockwise and cancel the outer counter-clockwise contours where the
//! cavity is.
//!
//! Method: sample a grid of pitch `resolution_mm`; classify points as
//! inside with three axis ray bundles (winding-number vote); compute the
//! exact distance to the surface near the wall depth with a BVH; extract the
//! level set "distance = wall thickness" by marching tetrahedra, two grid
//! planes at a time so memory grows with one plane, not the volume; drop
//! cavities smaller than the pocket limit.

mod drain;
mod field;
mod holes;
mod infill;
mod suction;
mod surface;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use rs_mesh::{Bvh, Mesh, Vec3};

pub use drain::{AutoHoles, DrainPlan, PlannedHole, plan_drain_holes};
pub use holes::{
    AUTO_HOLE_DIAMETER_MM, AUTO_HOLE_SPACING_MM, AUTO_HOLES_PER_POCKET, DEFAULT_HOLE_DEPTH_MM,
    DEFAULT_HOLE_SEGMENTS, HOLE_DIAMETER_HEAVY_MM, HOLE_DIAMETER_LIGHT_MM, HOLE_DIAMETER_MEDIUM_MM,
    HOLE_OUTSIDE_MARGIN_MM, HoleAxis, HoleReach, MAX_HOLE_DEPTH_MM, MAX_HOLE_DIAMETER_MM,
    MIN_HOLE_DEPTH_MM, MIN_HOLE_DIAMETER_MM, PLUG_GAP_MM, depth_to_hollow,
    drain_depth_through_wall, drain_hole, hole_axis, hole_plug, hole_reach,
};

pub use suction::{
    DEFAULT_SUCTION_MIN_AREA_MM2, DEFAULT_SUCTION_RESOLUTION_MM, MAX_SUCTION_LAYER_CELLS,
    SuctionCup, SuctionError, SuctionSettings, UnlitInside, VENT_INTO_CUP_MM, VentPath,
    detect_suction_cups, vent_from, vent_path,
};

use field::{AxisRays, BLOCK, Field, Grid};
use infill::Lattice;
use surface::Extractor;

/// Default wall thickness, mm.
pub const DEFAULT_WALL_THICKNESS_MM: f64 = 2.5;
/// The default grid pitch is `max(0.5, wall / 4)` mm.
pub const MIN_DEFAULT_RESOLUTION_MM: f64 = 0.5;
/// Minimum pocket volume, 0.01 cm³.
pub const DEFAULT_MIN_CAVITY_VOLUME_MM3: f64 = 10.0;
/// Default infill interval and density.
pub const DEFAULT_INFILL_INTERVAL_MM: f64 = 5.0;
pub const DEFAULT_INFILL_DENSITY: f64 = 0.20;
/// Admission limit: grid points per XY plane. Memory per plane point is
/// about 64 bytes (two planes of field values and two edge maps of 7
/// vertex slots), so the limit caps that part at ≈ 270 MB; e.g. a 200 mm ×
/// 200 mm footprint at 0.1 mm still fits.
pub const MAX_PLANE_POINTS: usize = 1 << 22;

/// Default grid pitch for a wall thickness.
pub fn default_resolution_mm(wall_thickness_mm: f64) -> f64 {
    (wall_thickness_mm / 4.0).max(MIN_DEFAULT_RESOLUTION_MM)
}

/// Infill pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InfillType {
    /// Vertical columns.
    Pillars,
    /// Beams along X, Y and Z at the interval (the default).
    #[default]
    Lattice,
    /// Beams along X, Y and Z at half the interval.
    Lattice2x,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InfillSettings {
    pub kind: InfillType,
    /// Strut pitch (mm).
    pub interval_mm: f64,
    /// Target fraction of the cavity filled by struts, in (0, 1).
    pub density: f64,
}

impl Default for InfillSettings {
    fn default() -> Self {
        Self {
            kind: InfillType::default(),
            interval_mm: DEFAULT_INFILL_INTERVAL_MM,
            density: DEFAULT_INFILL_DENSITY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HollowSettings {
    pub wall_thickness_mm: f64,
    /// Grid pitch; `None` uses [`default_resolution_mm`].
    pub resolution_mm: Option<f64>,
    /// Cavities smaller than this are left solid (resin traps).
    pub min_cavity_volume_mm3: f64,
    /// Struts left solid inside the cavity; `None` for no infill.
    pub infill: Option<InfillSettings>,
}

impl Default for HollowSettings {
    fn default() -> Self {
        Self {
            wall_thickness_mm: DEFAULT_WALL_THICKNESS_MM,
            resolution_mm: None,
            min_cavity_volume_mm3: DEFAULT_MIN_CAVITY_VOLUME_MM3,
            infill: None,
        }
    }
}

impl HollowSettings {
    pub fn effective_resolution_mm(&self) -> f64 {
        self.resolution_mm
            .unwrap_or_else(|| default_resolution_mm(self.wall_thickness_mm))
    }

    fn validate(&self) -> Result<(), HollowError> {
        let bad =
            |setting: &'static str, value: f64| Err(HollowError::InvalidSetting { setting, value });
        let positive = |v: f64| v.is_finite() && v > 0.0;
        if !positive(self.wall_thickness_mm) {
            return bad("wall_thickness_mm", self.wall_thickness_mm);
        }
        let h = self.effective_resolution_mm();
        if !positive(h) {
            return bad("resolution_mm", h);
        }
        if !(self.min_cavity_volume_mm3 >= 0.0 && self.min_cavity_volume_mm3.is_finite()) {
            return bad("min_cavity_volume_mm3", self.min_cavity_volume_mm3);
        }
        if let Some(infill) = &self.infill {
            if !positive(infill.interval_mm) {
                return bad("infill.interval_mm", infill.interval_mm);
            }
            if !(infill.density > 0.0 && infill.density < 1.0) {
                return bad("infill.density", infill.density);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HollowResult {
    /// Inner shell, wound inside out (negative signed volume). Empty when the
    /// model is too thin to hold a cavity.
    pub inner: Mesh,
    /// Volume removed from the model (mm³, positive).
    pub cavity_volume_mm3: f64,
    /// Separate cavities kept.
    pub cavities: usize,
    /// Cavities dropped for being below `min_cavity_volume_mm3`.
    pub removed_pockets: usize,
    pub resolution_mm: f64,
    /// Grid points along X, Y, Z.
    pub grid_size: [usize; 3],
    /// Strut diameter derived from the infill density.
    pub infill_strut_diameter_mm: Option<f64>,
    /// The struts are thinner than two grid steps, so they come out broken
    /// or not at all: fewer struts than the density asks for.
    pub infill_too_thin: bool,
}

#[cfg(test)]
mod ball_tests {
    #[test]
    fn unit_ball_is_closed_and_outward() {
        let b = super::unit_ball(24, 12);
        let r = rs_mesh::repair::analyze(&b);
        assert!(r.is_clean(), "{r:?}");
        let v = b.signed_volume();
        // A polyhedron inscribed in the unit ball: a bit under 4/3 pi.
        assert!(v > 4.0 && v < 4.0 / 3.0 * std::f64::consts::PI, "{v}");
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HollowError {
    InvalidSetting {
        setting: &'static str,
        value: f64,
    },
    /// The mesh has no triangles or non-finite coordinates.
    InvalidMesh {
        detail: &'static str,
    },
    /// The grid would exceed [`MAX_PLANE_POINTS`] per plane; use a coarser resolution.
    GridTooLarge {
        plane_points: usize,
        limit: usize,
    },
    Cancelled,
}

impl fmt::Display for HollowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSetting { setting, value } => {
                write!(f, "hollowing setting {setting} has invalid value {value}")
            }
            Self::InvalidMesh { detail } => write!(f, "cannot hollow mesh: {detail}"),
            Self::GridTooLarge {
                plane_points,
                limit,
            } => write!(
                f,
                "hollowing grid has {plane_points} points per layer (limit {limit}); \
                 increase resolution_mm"
            ),
            Self::Cancelled => write!(f, "hollowing was cancelled"),
        }
    }
}

impl std::error::Error for HollowError {}

/// Hollow `mesh` (closed, outward-wound, in millimetres).
pub fn hollow(mesh: &Mesh, settings: &HollowSettings) -> Result<HollowResult, HollowError> {
    hollow_with_progress(mesh, settings, &[], &mut |_| {}, &AtomicBool::new(false))
}

/// Shape of a hollow blocker, aligned with the plate's axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockerShape {
    Ball,
    /// A cube whose half side is the blocker's radius.
    Cube,
    /// An upright cylinder as tall as it is wide (the default).
    #[default]
    Cylinder,
}

impl BlockerShape {
    pub const ALL: [Self; 3] = [Self::Ball, Self::Cube, Self::Cylinder];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ball => "Ball",
            Self::Cube => "Cube",
            Self::Cylinder => "Cylinder",
        }
    }
}

/// A region the cavity keeps out of (a hollow blocker): the model
/// stays solid there, e.g. under a peg or through a thin part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blocker {
    /// Same coordinates as the mesh being hollowed.
    pub center: Vec3,
    /// Radius of the ball or cylinder, half side of the cube.
    pub radius_mm: f64,
    pub shape: BlockerShape,
}

impl Blocker {
    /// How far `p` lies inside the blocker (negative outside), mm.
    pub fn depth(&self, p: Vec3) -> f64 {
        let d = p - self.center;
        let r = self.radius_mm;
        match self.shape {
            BlockerShape::Ball => r - d.length(),
            BlockerShape::Cube => (r - d.x.abs()).min(r - d.y.abs()).min(r - d.z.abs()),
            BlockerShape::Cylinder => (r - (d.x * d.x + d.y * d.y).sqrt()).min(r - d.z.abs()),
        }
    }
}

/// A unit ball (radius 1, at the origin) to draw blockers with.
pub fn unit_ball(segments: u32, rings: u32) -> Mesh {
    let (seg, rings) = (segments.max(3), rings.max(2));
    let mut positions = vec![[0.0, 0.0, 1.0]];
    for r in 1..rings {
        let t = std::f64::consts::PI * f64::from(r) / f64::from(rings);
        for k in 0..seg {
            let a = std::f64::consts::TAU * f64::from(k) / f64::from(seg);
            positions.push([t.sin() * a.cos(), t.sin() * a.sin(), t.cos()]);
        }
    }
    let bottom = positions.len() as u32;
    positions.push([0.0, 0.0, -1.0]);
    let ring = |r: u32, k: u32| 1 + r * seg + k % seg;
    let mut triangles = Vec::new();
    for k in 0..seg {
        triangles.push([0, ring(0, k), ring(0, k + 1)]);
        triangles.push([bottom, ring(rings - 2, k + 1), ring(rings - 2, k)]);
    }
    for r in 0..rings - 2 {
        for k in 0..seg {
            let (a, b, c, d) = (
                ring(r, k),
                ring(r, k + 1),
                ring(r + 1, k),
                ring(r + 1, k + 1),
            );
            triangles.push([a, c, d]);
            triangles.push([a, d, b]);
        }
    }
    Mesh::new(
        positions.into_iter().map(|p| p.map(|v| v as f32)).collect(),
        triangles,
    )
}

/// [`hollow`] with blockers kept solid, progress reports (0..=1, non-decreasing, always on the
/// calling thread) and cancellation: setting `cancel` makes the call return
/// [`HollowError::Cancelled`] soon after.
pub fn hollow_with_progress(
    mesh: &Mesh,
    settings: &HollowSettings,
    blockers: &[Blocker],
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<HollowResult, HollowError> {
    settings.validate()?;
    if mesh.triangles.is_empty() {
        return Err(HollowError::InvalidMesh {
            detail: "no triangles",
        });
    }
    if mesh.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err(HollowError::InvalidMesh {
            detail: "non-finite vertex coordinates",
        });
    }
    if mesh
        .triangles
        .iter()
        .flatten()
        .any(|&i| i as usize >= mesh.positions.len())
    {
        return Err(HollowError::InvalidMesh {
            detail: "vertex index out of range",
        });
    }
    let cancelled = || cancel.load(Ordering::Relaxed);
    let wall = settings.wall_thickness_mm;
    let h = settings.effective_resolution_mm();
    let bounds = mesh.bounds();
    let size = bounds.size();
    let pad = 2.0 * h;
    let count = |extent: f64| (extent / h).ceil() as usize + 5;
    // Grid planes a whole number of steps from the model's corner would
    // hold flat walls set a whole number of steps in (a box with 2 mm
    // walls): samples on them are nudged off zero, and the surface fills
    // with faces a few nanometres wide. Shift the grid by uneven fractions
    // of a step (still inside the five spare steps).
    let off = Vec3::new(0.382, 0.271, 0.437) * h;
    let grid = Grid {
        origin: bounds.min - Vec3::new(pad, pad, pad) - off,
        h,
        n: [count(size.x), count(size.y), count(size.z)],
    };
    let plane_points = grid.n[0].saturating_mul(grid.n[1]);
    if plane_points > MAX_PLANE_POINTS {
        return Err(HollowError::GridTooLarge {
            plane_points,
            limit: MAX_PLANE_POINTS,
        });
    }
    let lattice = settings
        .infill
        .as_ref()
        .map(|s| Lattice::new(s, bounds.center()));
    let empty = |grid: &Grid| HollowResult {
        inner: Mesh::default(),
        cavity_volume_mm3: 0.0,
        cavities: 0,
        removed_pockets: 0,
        resolution_mm: h,
        grid_size: grid.n,
        infill_strut_diameter_mm: lattice.map(|l| l.strut_diameter()),
        infill_too_thin: lattice.is_some_and(|l| l.strut_diameter() < 2.0 * h),
    };
    // A cavity needs a ball of radius `wall` inside the solid.
    if size.x.min(size.y).min(size.z) <= 2.0 * wall {
        progress(1.0);
        return Ok(empty(&grid));
    }

    progress(0.0);
    let bvh = Bvh::build(mesh);
    // Distances are to the surface of the solid all shells make together:
    // faces buried inside another shell (models made of overlapping parts)
    // are not walls.
    let outer = outer_surface(mesh, &bvh, 0.05 * h, cancel)?;
    let surface = outer.as_ref().map(Bvh::build);
    let surface = surface.as_ref().unwrap_or(&bvh);
    let mut cast = |axis: usize, step: f32| {
        let rays = AxisRays::build(&bvh, &grid, axis, cancel).ok_or(HollowError::Cancelled);
        progress(0.03 * step);
        rays
    };
    let (x, y, z) = (cast(0, 1.0)?, cast(1, 2.0)?, cast(2, 3.0)?);
    let field = Field {
        grid,
        bvh: surface,
        rays: [x, y, z],
        wall,
        infill: lattice,
        blockers,
    };

    let [nx, ny, nz] = grid.n;
    let mut extractor = Extractor::new(nx, ny);
    let mut prev = vec![0f32; nx * ny];
    let mut cur = vec![0f32; nx * ny];
    let mut far = Vec::new();
    for k in 0..nz {
        if cancelled() {
            return Err(HollowError::Cancelled);
        }
        if k % BLOCK == 0 {
            far = field.far_blocks(k / BLOCK);
        }
        field.plane(k, &far, &mut cur);
        if k > 0 {
            extractor.slab(&grid, k - 1, &prev, &cur);
        }
        std::mem::swap(&mut prev, &mut cur);
        progress(0.1 + 0.85 * (k + 1) as f32 / nz as f32);
    }
    drop(prev);
    drop(cur);
    if cancelled() {
        return Err(HollowError::Cancelled);
    }

    let shell = extractor.finish();
    let (inner, cavities, removed_pockets) = keep_large_cavities(
        shell,
        settings.min_cavity_volume_mm3,
        MIN_POCKET_THICKNESS_MM,
    );
    let cavity_volume_mm3 = -inner.signed_volume();
    progress(1.0);
    Ok(HollowResult {
        inner,
        cavity_volume_mm3,
        cavities,
        removed_pockets,
        ..empty(&grid)
    })
}

/// Pockets thinner than this are left solid: no drain hole fits into
/// them, so they would only trap resin (e.g. the sheet a hollowing leaves
/// inside the wall of a model that is already hollow). The narrowest
/// standard drain hole.
pub const MIN_POCKET_THICKNESS_MM: f64 = holes::HOLE_DIAMETER_LIGHT_MM;

/// Whether cavity shell `pocket` (wound into the cavity) is at least
/// `thickness` across over at least half of it: from half of (a sample of)
/// its faces, the pocket goes on that far straight in before it meets the
/// cavity's surface in `bvh` (all of it: a pocket may be bounded by more
/// than one shell). A sheet that a hollowing leaves in the wall of a model
/// that is already hollow is that thick only along its edges.
fn pocket_thicker_than(pocket: &Mesh, bvh: &Bvh, thickness: f64) -> bool {
    let stride = pocket.triangles.len().div_ceil(4096).max(1);
    let (mut faces, mut thick) = (0usize, 0usize);
    for t in (0..pocket.triangles.len()).step_by(stride) {
        let [a, b, c] = pocket.triangle(t);
        let n = (b - a).cross(c - a).normalized();
        if n == Vec3::ZERO {
            continue;
        }
        faces += 1;
        // Just off the face, so it does not meet itself.
        const OFF: f64 = 1e-4;
        let from = (a + b + c) * (1.0 / 3.0) + n * OFF;
        thick += usize::from(bvh.ray_cast(from, n, thickness - OFF).is_none());
    }
    faces > 0 && 2 * thick >= faces
}

/// The faces of `mesh` on the outside of the solid its shells make
/// together (non-zero rule): a face is buried when the solid goes on
/// just in front of it. `None` when no face is buried (one shell, or
/// shells that do not overlap); `nudge` is how far in front to look.
fn outer_surface(
    mesh: &Mesh,
    bvh: &Bvh,
    nudge: f64,
    cancel: &AtomicBool,
) -> Result<Option<Mesh>, HollowError> {
    use rayon::prelude::*;
    // One shell cannot bury its own faces.
    let n = mesh.positions.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            let g = parent[parent[v as usize] as usize];
            parent[v as usize] = g;
            v = g;
        }
        v
    }
    let mut shells = n;
    for t in &mesh.triangles {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                parent[b as usize] = a;
                shells -= 1;
            }
        }
    }
    let used = {
        let mut u = vec![false; n];
        for &v in mesh.triangles.iter().flatten() {
            u[v as usize] = true;
        }
        u.iter().filter(|&&x| !x).count()
    };
    if shells - used <= 1 {
        return Ok(None);
    }
    // Skewed directions, so rays rarely meet edges exactly; two of three decide.
    const DIRS: [Vec3; 3] = [
        Vec3::new(0.0137, 0.0291, 1.0),
        Vec3::new(1.0, 0.0193, 0.0371),
        Vec3::new(0.0241, 1.0, 0.0157),
    ];
    let buried: Vec<bool> = (0..mesh.triangles.len())
        .into_par_iter()
        .map_init(Vec::new, |hits, t| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let [a, b, c] = mesh.triangle(t);
            let n = (b - a).cross(c - a).normalized();
            if n == Vec3::ZERO {
                return false;
            }
            let p = (a + b + c) * (1.0 / 3.0) + n * nudge;
            DIRS.iter()
                .filter(|&&d| {
                    bvh.ray_hits(p, d, f64::INFINITY, hits);
                    hits.iter()
                        .map(|h| if h.front_face { -1 } else { 1 })
                        .sum::<i32>()
                        != 0
                })
                .count()
                >= 2
        })
        .collect();
    if cancel.load(Ordering::Relaxed) {
        return Err(HollowError::Cancelled);
    }
    if !buried.contains(&true) {
        return Ok(None);
    }
    let triangles = mesh
        .triangles
        .iter()
        .zip(&buried)
        .filter(|(_, b)| !**b)
        .map(|(t, _)| *t)
        .collect();
    Ok(Some(Mesh::new(mesh.positions.clone(), triangles)))
}

/// Split the shell into connected components and drop those enclosing less
/// than `min_volume`, or not `thick` enough to drain. Returns the kept mesh,
/// the cavities kept and the pockets dropped. A component that encloses
/// solid (the boundary of a keep-solid region or a nested part hanging in
/// a cavity) is kept but is not a cavity.
fn keep_large_cavities(shell: Mesh, min_volume: f64, min_thickness: f64) -> (Mesh, usize, usize) {
    let n = shell.positions.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            let g = parent[parent[v as usize] as usize];
            parent[v as usize] = g;
            v = g;
        }
        v
    }
    for t in &shell.triangles {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let roots: Vec<u32> = (0..n as u32).map(|v| find(&mut parent, v)).collect();
    // Cavity volume per component (the shell is inside out, so negate).
    let mut volume = vec![0f64; n];
    for (t, tri) in shell.triangles.iter().enumerate() {
        let [a, b, c] = shell.triangle(t);
        volume[roots[tri[0] as usize] as usize] -= a.dot(b.cross(c)) / 6.0;
    }
    let is_root = |v: usize| roots[v] as usize == v;
    // Large enough cavities: checked for thickness, one component at a time.
    let mut keep_root = vec![false; n];
    let mut kept = 0;
    let mut dropped = 0;
    let mut nested = Vec::new();
    let whole = Bvh::build(&shell);
    for r in (0..n).filter(|&v| is_root(v)) {
        let vol = volume[r];
        // A negative volume is a boundary around solid inside a cavity
        // (e.g. a nested part); it is never a pocket.
        if vol < 0.0 {
            nested.push(r);
            continue;
        }
        if vol >= min_volume
            && pocket_thicker_than(&component(&shell, &roots, r as u32), &whole, min_thickness)
        {
            keep_root[r] = true;
            kept += 1;
        } else {
            dropped += 1;
        }
    }
    // A boundary around solid stays with the pocket it lies in.
    let pockets = Mesh::new(
        shell.positions.clone(),
        shell
            .triangles
            .iter()
            .filter(|t| keep_root[roots[t[0] as usize] as usize])
            .copied()
            .collect(),
    );
    let pockets = (dropped > 0 && !nested.is_empty()).then(|| Bvh::build(&pockets));
    let mut hits = Vec::new();
    for r in nested {
        keep_root[r] = pockets.as_ref().is_none_or(|b| {
            b.ray_hits(
                shell.vertex(r as u32),
                Vec3::new(1.0, 0.000_37, 0.000_19),
                1e5,
                &mut hits,
            );
            hits.iter()
                .map(|h| if h.front_face { 1 } else { -1 })
                .sum::<i32>()
                != 0
        });
        dropped += usize::from(!keep_root[r]);
    }
    if dropped == 0 {
        return (shell, kept, 0);
    }
    let keep = |v: usize| keep_root[roots[v] as usize];
    let mut remap = vec![u32::MAX; n];
    let mut positions = Vec::new();
    for v in (0..n).filter(|&v| keep(v)) {
        remap[v] = positions.len() as u32;
        positions.push(shell.positions[v]);
    }
    let triangles = shell
        .triangles
        .iter()
        .filter(|t| keep(t[0] as usize))
        .map(|t| t.map(|v| remap[v as usize]))
        .collect();
    (Mesh::new(positions, triangles), kept, dropped)
}

/// The triangles of `shell` in the component whose root is `root` (they
/// keep the whole shell's vertex list).
fn component(shell: &Mesh, roots: &[u32], root: u32) -> Mesh {
    Mesh::new(
        shell.positions.clone(),
        shell
            .triangles
            .iter()
            .filter(|t| roots[t[0] as usize] == root)
            .copied()
            .collect(),
    )
}
