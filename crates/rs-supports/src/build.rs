//! Support skeletons (tip → tip join → shaft → base join → base) and the
//! parts they are drawn with.
//!
//! The rules and part templates make one merged mesh per support; all
//! lengths in mm, points in world coordinates with the plate at z = 0.
//! Parts can be built in the object's Z-rotated frame, which turns the
//! facets: pass that rotation as [`BuildOptions::frame`].

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use rs_mesh::{Mat4, Mesh, Vec3};
use rs_scene::{FoundationSettings, ParametricSupport, SupportSettings};

use crate::params::{BaseShape, MidShape, Params, TipShape};
use crate::preset::SupportPreset;
use crate::shape::{
    MeshBuilder, Tube, cross_points, from_unit_vectors, look_at, rot_x, rot_y, translate,
};

/// Braces, minis and their joins are a third of the support long…
const SHORT_FRACTION: f64 = 0.33;
/// …but at most 2 mm.
const SHORT_MAX: f64 = 2.0;

/// How an object's raft takes over its plate supports' bases.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RaftBase {
    /// Where a base join cone starts (on top of vector rafts, at the plate
    /// for the simple shapes).
    pub join_cone_offset: f64,
}

impl RaftBase {
    /// `Some` when the raft is on and replaces the support base discs
    /// (`enabled` and `base_support`).
    pub fn from_foundation(f: &FoundationSettings) -> Option<Self> {
        if !(f.enabled && f.base_support) {
            return None;
        }
        let on_top = crate::RaftShape::parse(&f.kind).is_none_or(crate::RaftShape::supports_on_top);
        Some(Self {
            join_cone_offset: if on_top { f.size - 0.001 } else { 0.0 },
        })
    }
}

/// Settings shared by all supports of a build.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildOptions {
    /// Rotation of the frame parts are built in (usually the object's
    /// rotation about Z). It turns the facets, not the supports.
    pub frame: Mat4,
    /// The object's raft replaces plate bases.
    pub raft: Option<RaftBase>,
    /// Shapes for supports without settings.
    pub fallback: SupportSettings,
    /// The model's ground print, for adaptive bases (None: plain bases).
    pub ground: Option<std::sync::Arc<crate::GroundPrint>>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            frame: Mat4::IDENTITY,
            raft: None,
            fallback: SupportPreset::Medium.settings(),
            ground: None,
        }
    }
}

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// Joints of a resolved support, as later supports brace on it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Skeleton {
    tip: Vec3,
    tip_join: Vec3,
    base: Vec3,
    base_join: Vec3,
    base_on_model: bool,
    params: Params,
}

impl Skeleton {
    fn axis(&self) -> SupportAxis {
        SupportAxis {
            tip: self.tip,
            tip_join: self.tip_join,
            base_join: self.base_join,
            base: self.base,
            shaft_diameter_top: self.params.tip.diameter,
            shaft_diameter_bottom: self.diameter_at(self.base_join.z - 1.0),
        }
    }

    /// Shaft diameter at height `z`:
    /// the base end below the base join, the tip diameter above the tip,
    /// linear in between.
    fn diameter_at(&self, z: f64) -> f64 {
        let tip_d = self.params.tip.diameter;
        let base_d = if self.base_on_model {
            self.params.base_tip.diameter
        } else {
            self.params.base.join_diameter
        };
        let (z0, z1) = (self.base_join.z, self.tip.z);
        if z < z0 {
            base_d
        } else if z > z1 || z1 <= z0 {
            tip_d
        } else {
            base_d + (tip_d - base_d) / (z1 - z0) * (z - z0)
        }
    }
}

/// Supports resolved together, so branches and braces see their parents.
pub struct SupportBuilder<'a> {
    supports: &'a [ParametricSupport],
    options: &'a BuildOptions,
    index: HashMap<&'a str, usize>,
    skeletons: Vec<Option<Skeleton>>,
    parts: Vec<Vec<Tube>>,
    /// Problems found while reading the supports (unknown shapes, cycles).
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Todo,
    Busy,
    Done,
}

impl<'a> SupportBuilder<'a> {
    pub fn new(supports: &'a [ParametricSupport], options: &'a BuildOptions) -> Self {
        let mut index = HashMap::with_capacity(supports.len());
        for (i, s) in supports.iter().enumerate() {
            index.entry(s.id.as_str()).or_insert(i);
        }
        let mut b = Self {
            supports,
            options,
            index,
            skeletons: vec![None; supports.len()],
            parts: vec![Vec::new(); supports.len()],
            notes: Vec::new(),
        };
        let mut state = vec![State::Todo; supports.len()];
        for i in 0..supports.len() {
            b.resolve(i, &mut state);
        }
        b
    }

    fn parent(&self, id: &Option<String>) -> Option<usize> {
        id.as_deref().and_then(|p| self.index.get(p).copied())
    }

    fn resolve(&mut self, i: usize, state: &mut [State]) {
        if state[i] != State::Todo {
            return;
        }
        state[i] = State::Busy;
        let s = &self.supports[i];
        let mut parents = [
            self.parent(&s.parent_tip_id),
            self.parent(&s.parent_base_id),
        ];
        for p in parents.iter_mut() {
            if let Some(j) = *p {
                self.resolve(j, state);
                if state[j] != State::Done || self.skeletons[j].is_none() {
                    self.notes.push(format!(
                        "support {}: parent {} is part of a cycle; ignored",
                        s.id, self.supports[j].id
                    ));
                    *p = None;
                }
            }
        }
        let [pt, pb] = parents.map(|p| p.and_then(|j| self.skeletons[j]));
        let (skel, prims) = skeleton(s, pt, pb, self.options, &mut self.notes);
        self.skeletons[i] = Some(skel);
        self.parts[i] = prims;
        state[i] = State::Done;
    }

    /// Joints of support `i` as built (`None` for an index out of range).
    pub fn axis(&self, i: usize) -> Option<SupportAxis> {
        let k = self.skeletons.get(i).copied().flatten()?;
        Some(k.axis())
    }

    /// The supports this builder was made from.
    pub fn supports(&self) -> &'a [ParametricSupport] {
        self.supports
    }

    /// Closed mesh of support `i` (world coordinates).
    pub fn support_mesh(&self, i: usize) -> Mesh {
        let mut b = MeshBuilder::default();
        for p in &self.parts[i] {
            b.add(p);
        }
        above_plate(b.into_mesh())
    }

    /// All supports in one mesh: closed parts that may overlap (slice with
    /// the non-zero rule).
    pub fn combined_mesh(&self) -> Mesh {
        let mut b = MeshBuilder::default();
        for p in self.parts.iter().flatten() {
            b.add(p);
        }
        above_plate(b.into_mesh())
    }

    /// Where plate-standing supports touch the plate and how far their
    /// floor reaches, for the raft.
    pub fn plate_footprints(&self) -> Vec<(Vec3, f64)> {
        plate_footprints(self.supports, self.options)
    }
}

/// Where the plate-standing ones of `supports` touch the plate and how far
/// their floor reaches, for the raft.
pub fn plate_footprints(
    supports: &[ParametricSupport],
    options: &BuildOptions,
) -> Vec<(Vec3, f64)> {
    supports
        .iter()
        .filter(|s| !s.base_on_model)
        .map(|s| {
            let p = Params::from_settings(s.settings.as_ref(), &options.fallback, &mut Vec::new());
            let b = &p.base;
            let join = if b.join_cone > 0.0 {
                b.join_cone + b.join_diameter / 2.0
            } else {
                b.join_diameter
            };
            let radius = if options.raft.is_some() {
                join
            } else {
                let flared = if b.shape == BaseShape::Cone {
                    b.diameter + b.length * 2.0
                } else {
                    b.diameter + b.length * b.angle.to_radians().tan() * 2.0
                };
                let k = if b.shape == BaseShape::Cube {
                    std::f64::consts::SQRT_2
                } else {
                    1.0
                };
                join.max(b.diameter.max(flared) / 2.0 * k)
            };
            (Vec3::new(s.base[0], s.base[1], 0.0), radius)
        })
        .collect()
}

/// Support meshes kept from one build to the next, so a build makes again
/// only the supports whose own fields, parents' joints or build options
/// changed (an edit to one support, or to the supports of one shape, leaves
/// the rest as they were). Results are those of [`SupportBuilder`].
#[derive(Default)]
pub struct BuildCache {
    entries: HashMap<String, CacheEntry>,
    rebuilt: usize,
}

/// One support as last built, with everything it was built from.
struct CacheEntry {
    support: ParametricSupport,
    parents: [Option<Skeleton>; 2],
    options: BuildOptions,
    skeleton: Skeleton,
    notes: Vec<String>,
    mesh: Arc<Mesh>,
    used: bool,
}

/// One support as [`BuildCache::build`] made it (or kept it).
#[derive(Debug, Clone)]
pub struct BuiltSupport {
    /// The same `Arc` as last time when the support did not change.
    pub mesh: Arc<Mesh>,
    pub axis: SupportAxis,
}

/// Supports built through a [`BuildCache`], in the order given.
pub struct CachedBuild {
    pub supports: Vec<BuiltSupport>,
    /// As [`SupportBuilder::notes`].
    pub notes: Vec<String>,
}

/// The same options for building: the ground print is the same one (it is
/// big; a new print is a new `Arc`).
fn same_options(a: &BuildOptions, b: &BuildOptions) -> bool {
    a.frame == b.frame
        && a.raft == b.raft
        && a.fallback == b.fallback
        && match (&a.ground, &b.ground) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        }
}

/// A support resolved but still to be made into a mesh.
struct Pending {
    index: usize,
    parents: [Option<Skeleton>; 2],
    skeleton: Skeleton,
    parts: Vec<Tube>,
    notes: Vec<String>,
}

impl BuildCache {
    /// Build `supports` (one object's, as [`SupportBuilder::new`] takes
    /// them), reusing what is unchanged since the last build. Supports not
    /// in this build are forgotten.
    pub fn build(&mut self, supports: &[ParametricSupport], options: &BuildOptions) -> CachedBuild {
        let n = supports.len();
        let mut index = HashMap::with_capacity(n);
        for (i, s) in supports.iter().enumerate() {
            index.entry(s.id.as_str()).or_insert(i);
        }
        for e in self.entries.values_mut() {
            e.used = false;
        }
        let mut r = Resolver {
            supports,
            options,
            index,
            state: vec![State::Todo; n],
            skeletons: vec![None; n],
            kept: vec![None; n],
            pending: Vec::new(),
            notes: Vec::new(),
            cache: &mut self.entries,
        };
        for i in 0..n {
            r.resolve(i);
        }
        let Resolver {
            mut kept,
            pending,
            notes,
            ..
        } = r;
        self.rebuilt = pending.len();
        // On the caller's thread: a build is a few milliseconds, and the UI
        // must not wait behind other work in the shared thread pool.
        let made: Vec<Arc<Mesh>> = pending
            .iter()
            .map(|p| {
                let mut b = MeshBuilder::default();
                for t in &p.parts {
                    b.add(t);
                }
                Arc::new(above_plate(b.into_mesh()))
            })
            .collect();
        for (p, mesh) in pending.into_iter().zip(made) {
            let s = &supports[p.index];
            kept[p.index] = Some(BuiltSupport {
                mesh: mesh.clone(),
                axis: p.skeleton.axis(),
            });
            self.entries.insert(
                s.id.clone(),
                CacheEntry {
                    support: s.clone(),
                    parents: p.parents,
                    options: options.clone(),
                    skeleton: p.skeleton,
                    notes: p.notes,
                    mesh,
                    used: true,
                },
            );
        }
        self.entries.retain(|_, e| e.used);
        CachedBuild {
            supports: kept
                .into_iter()
                .map(|k| k.expect("every support resolves"))
                .collect(),
            notes,
        }
    }

    /// How many supports the last build had to make (the rest were kept).
    pub fn rebuilt(&self) -> usize {
        self.rebuilt
    }
}

/// [`SupportBuilder`]'s resolution order, with kept supports taken from
/// the cache.
struct Resolver<'a, 'c> {
    supports: &'a [ParametricSupport],
    options: &'a BuildOptions,
    index: HashMap<&'a str, usize>,
    state: Vec<State>,
    skeletons: Vec<Option<Skeleton>>,
    kept: Vec<Option<BuiltSupport>>,
    pending: Vec<Pending>,
    notes: Vec<String>,
    cache: &'c mut HashMap<String, CacheEntry>,
}

impl Resolver<'_, '_> {
    fn parent(&self, id: &Option<String>) -> Option<usize> {
        id.as_deref().and_then(|p| self.index.get(p).copied())
    }

    fn resolve(&mut self, i: usize) {
        if self.state[i] != State::Todo {
            return;
        }
        self.state[i] = State::Busy;
        let s = &self.supports[i];
        let mut parents = [
            self.parent(&s.parent_tip_id),
            self.parent(&s.parent_base_id),
        ];
        for p in parents.iter_mut() {
            if let Some(j) = *p {
                self.resolve(j);
                if self.state[j] != State::Done || self.skeletons[j].is_none() {
                    self.notes.push(format!(
                        "support {}: parent {} is part of a cycle; ignored",
                        s.id, self.supports[j].id
                    ));
                    *p = None;
                }
            }
        }
        let parents = parents.map(|p| p.and_then(|j| self.skeletons[j]));
        let hit = self.cache.get_mut(&s.id).filter(|e| {
            e.parents == parents && e.support == *s && same_options(&e.options, self.options)
        });
        if let Some(e) = hit {
            e.used = true;
            self.skeletons[i] = Some(e.skeleton);
            self.notes.extend(e.notes.iter().cloned());
            self.kept[i] = Some(BuiltSupport {
                mesh: e.mesh.clone(),
                axis: e.skeleton.axis(),
            });
        } else {
            let mut notes = Vec::new();
            let (skeleton, parts) = skeleton(s, parents[0], parents[1], self.options, &mut notes);
            self.notes.extend(notes.iter().cloned());
            self.skeletons[i] = Some(skeleton);
            self.pending.push(Pending {
                index: i,
                parents,
                skeleton,
                parts,
                notes,
            });
        }
        self.state[i] = State::Done;
    }
}

/// Where a support's parts meet, world coordinates: the contact `tip`,
/// the `tip_join` where the contact cone meets the shaft, the `base_join`
/// where the shaft meets the base (top of the plate join, or the end of
/// the foot on a model or parent support) and the `base` point itself.
/// Branches and braces attach along the shaft (`base_join` → `tip_join`)
/// or, below it, along the base's segment (`base` → `base_join`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportAxis {
    pub tip: Vec3,
    pub tip_join: Vec3,
    pub base_join: Vec3,
    pub base: Vec3,
    /// Shaft diameter at the tip join and at the base join, mm.
    pub shaft_diameter_top: f64,
    pub shaft_diameter_bottom: f64,
}

impl SupportAxis {
    /// The point of the support's axis at height `z`: on the shaft (base
    /// join → tip join) if it spans `z`, else on the base's segment (base
    /// → base join: the plate join, or the foot on a model or parent).
    /// `None` outside both.
    pub fn point_at_z(&self, z: f64) -> Option<Vec3> {
        let on = |a: Vec3, b: Vec3| {
            let (lo, hi) = if a.z <= b.z { (a, b) } else { (b, a) };
            if z < lo.z - 1e-9 || z > hi.z + 1e-9 {
                return None;
            }
            if hi.z - lo.z < 1e-9 {
                return Some(lo);
            }
            Some(lo.lerp(hi, ((z - lo.z) / (hi.z - lo.z)).clamp(0.0, 1.0)))
        };
        on(self.base_join, self.tip_join).or_else(|| on(self.base, self.base_join))
    }

    /// Shaft diameter at height `z` (linear between the joins).
    pub fn diameter_at(&self, z: f64) -> f64 {
        let (z0, z1) = (self.base_join.z, self.tip_join.z);
        if z1 - z0 <= 1e-9 {
            return self.shaft_diameter_top;
        }
        let t = ((z - z0) / (z1 - z0)).clamp(0.0, 1.0);
        self.shaft_diameter_bottom + (self.shaft_diameter_top - self.shaft_diameter_bottom) * t
    }
}

/// Joints of one support on its own (its geometry does not depend on its
/// parents, only its radii do).
pub fn support_axis(support: &ParametricSupport, options: &BuildOptions) -> SupportAxis {
    let mut alone = support.clone();
    alone.parent_tip_id = None;
    alone.parent_base_id = None;
    let one = [alone];
    SupportBuilder::new(&one, options)
        .axis(0)
        .expect("one support resolves")
}

/// `mesh` cut off at the plate's top: nothing of a support prints below
/// it. A foot standing on a model's floor just above the plate sinks into
/// that floor by its penetration, and would reach a little under the
/// plate.
fn above_plate(mut mesh: Mesh) -> Mesh {
    for p in &mut mesh.positions {
        p[2] = p[2].max(0.0);
    }
    mesh
}

/// Mesh of one support on its own (parents, if any, are not consulted).
pub fn build_support_mesh(support: &ParametricSupport, options: &BuildOptions) -> Mesh {
    let mut alone = support.clone();
    alone.parent_tip_id = None;
    alone.parent_base_id = None;
    let one = [alone];
    SupportBuilder::new(&one, options).support_mesh(0)
}

/// Blend `n` toward `toward` by `(100 − angle) / 100` (the tip or base "angle").
fn blend(n: Vec3, toward: Vec3, angle: f64) -> Vec3 {
    (n + (toward - n) * ((100.0 - angle) / 100.0)).normalized()
}

/// A support's foot on the model: from the base to the base join, `len`;
/// drawn `length` long with `pen` of it in the model; radius `point` at
/// the model and `radius` at the far end.
#[derive(Debug, Clone, Copy)]
struct Foot {
    len: f64,
    pen: f64,
    length: f64,
    point: f64,
    radius: f64,
}

/// `dir` turned toward `toward` (which rises at least as much) just far
/// enough to rise `rise` per unit length, or `toward` if that rises less.
fn rise_toward(dir: Vec3, toward: Vec3, rise: f64) -> Vec3 {
    if dir.z >= rise {
        return dir;
    }
    if toward.z <= rise {
        return toward;
    }
    let at = |t: f64| (dir + (toward - dir) * t).normalized();
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if at(mid).z >= rise {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    at(hi)
}

/// Clamp a diameter to `[0.01, 1.75 · length]` and halve it.
fn clamp_radius(diameter: f64, length: f64) -> f64 {
    (length * 1.75).min(diameter).max(0.01) / 2.0
}

/// Lathe count for supports.
const SEGMENTS: usize = 8;

/// Places templates: world = `T(anchor) · frame · local`.
struct Place {
    frame: Mat4,
    inverse: Mat4,
}

impl Place {
    fn new(frame: Mat4) -> Self {
        Self {
            inverse: frame.inverse_affine().unwrap_or(Mat4::IDENTITY),
            frame,
        }
    }
    fn local(&self, v: Vec3) -> Vec3 {
        self.inverse.transform_vector(v)
    }
    fn at(&self, anchor: Vec3, local: Mat4) -> Mat4 {
        Mat4::translation(anchor) * self.frame * local
    }
    /// Tips and feet: template −Y turned onto `dir`.
    fn along(&self, anchor: Vec3, dir: Vec3, ops: Mat4) -> Mat4 {
        self.at(
            anchor,
            from_unit_vectors(Vec3::new(0.0, -1.0, 0.0), self.local(dir).normalized()) * ops,
        )
    }
}

/// `m` turned about its template's own axis (Y) so that the first vertex
/// of every lathe ring faces the same way round the part's axis: world X
/// seen across that axis (world Y for a part lying along X). Parts of one
/// support that meet end to end (tip, shaft, joins, foot) then share
/// their facets: a seam where two equally thick parts meet shows no saw
/// teeth from octagons turned against each other.
fn aligned(m: Mat4) -> Mat4 {
    let axis = m.transform_vector(Vec3::Y).normalized();
    let up = if axis.x.abs() > 0.9 { Vec3::Y } else { Vec3::X };
    let across = (up - axis * up.dot(axis)).normalized();
    let (x, z) = (m.transform_vector(Vec3::X), m.transform_vector(Vec3::Z));
    m * rot_y(across.dot(x).atan2(across.dot(z)))
}

/// An adaptive base: each point of the outline (built frame, centred on
/// the base at `centre`) pulled back along its ray to where it keeps clear
/// of the model, but no closer than `least` (the shaft's join).
fn pull_back(
    pts: &mut [(f64, f64)],
    g: &crate::GroundPrint,
    place: &Place,
    centre: Vec3,
    least: f64,
) {
    let dirs: Vec<(f64, f64)> = pts
        .iter()
        .map(|&(x, y)| {
            let w = place.frame.transform_vector(Vec3::new(x, y, 0.0));
            (w.x, w.y)
        })
        .collect();
    let reach = g.reach((centre.x, centre.y), &dirs);
    for (p, r) in pts.iter_mut().zip(reach) {
        let len = p.0.hypot(p.1);
        if len > 0.0 && r < len {
            let k = r.max(least).min(len) / len;
            *p = (p.0 * k, p.1 * k);
        }
    }
}

/// Plate-base disc outline (circle or cross; polygons as plain corners), centred on the origin.
fn disc_points(shape: BaseShape, radial: usize, radius: f64) -> Vec<(f64, f64)> {
    let circle = |n: usize, r: f64, start_deg: f64| -> Vec<(f64, f64)> {
        (0..n)
            .map(|k| {
                let a = (start_deg + 360.0 / n as f64 * k as f64).to_radians();
                (r * a.cos(), r * a.sin())
            })
            .collect()
    };
    match shape {
        BaseShape::Cylinder | BaseShape::Cone => circle(radial, radius, -179.0),
        BaseShape::Octagon => circle(8, radius, 22.5),
        BaseShape::Cube => circle(4, radius * 2f64.sqrt(), 45.0),
        BaseShape::Cube45 => circle(4, radius, 0.0),
        BaseShape::Cross => {
            let t = radius / 3.0;
            let r = radius;
            vec![
                (-t, -r),
                (0.0, -r),
                (t, -r),
                (t, -t),
                (r, -t),
                (r, 0.0),
                (r, t),
                (t, t),
                (t, r),
                (0.0, r),
                (-t, r),
                (-t, t),
                (-r, t),
                (-r, 0.0),
                (-r, -t),
                (-t, -t),
            ]
        }
    }
}

#[allow(clippy::too_many_lines)]
fn skeleton(
    s: &ParametricSupport,
    parent_tip: Option<Skeleton>,
    parent_base: Option<Skeleton>,
    options: &BuildOptions,
    notes: &mut Vec<String>,
) -> (Skeleton, Vec<Tube>) {
    let mut local_notes = Vec::new();
    let p = Params::from_settings(s.settings.as_ref(), &options.fallback, &mut local_notes);
    notes.extend(
        local_notes
            .into_iter()
            .map(|n| format!("support {}: {n}", s.id)),
    );
    let place = Place::new(options.frame);
    let mut parts = Vec::new();
    let tip = v(s.tip);
    let base = if s.base_on_model {
        v(s.base)
    } else {
        Vec3::new(s.base[0], s.base[1], 0.0)
    };
    let bracing =
        parent_tip.is_some() && parent_base.is_some() && s.parent_tip_id != s.parent_base_id;
    let mini = s.mini;
    let total = (tip - base).length();
    let short = (total * SHORT_FRACTION).min(SHORT_MAX);
    let (tip_normal, base_normal) = if bracing {
        ((base - tip).normalized(), (tip - base).normalized())
    } else {
        (v(s.tip_normal).normalized(), v(s.base_normal).normalized())
    };
    let caps_far = if bracing || mini { 2 } else { SEGMENTS / 2 };

    // The foot on the model: its length from the base to the base join,
    // the penetration, the length drawn and the radii at its point and its
    // far end.
    let foot = s.base_on_model.then(|| {
        let len = if bracing || mini {
            short
        } else {
            p.base_tip.length
        };
        let mut pen = p.base_tip.penetration;
        let mut length = if parent_base.is_some() {
            len
        } else {
            len + pen
        };
        if bracing {
            length = total;
        }
        let mut radius = clamp_radius(p.base_tip.diameter, length);
        let mut point = (p.base_tip.point_diameter / 2.0).max(0.01);
        if let Some(pb) = parent_base {
            pen = 0.0;
            if !mini {
                point = radius.min(pb.diameter_at(base.z) / 2.0);
            }
            radius = point;
        }
        if bracing && let Some(pt) = parent_tip {
            radius = radius.min(pt.diameter_at(tip.z) / 2.0);
        }
        if mini {
            radius = point;
            radius -= (radius - p.tip.point_diameter / 2.0) * SHORT_FRACTION;
        } else {
            radius = clamp_radius(radius * 2.0, length);
            point = clamp_radius(point * 2.0, length);
        }
        Foot {
            len,
            pen,
            length,
            point,
            radius,
        }
    });

    // Base join (needed first by minis, whose tip aims at it).
    // (Plate bases go straight up; their join height needs the tip join.)
    let (base_dir, base_len) = match &foot {
        Some(f) => {
            let to_tip = (tip - base).normalized();
            let dir = if mini {
                to_tip
            } else if parent_base.is_none() {
                // Its far end no lower than its point, which would start
                // in mid-air beside a steep wall.
                let far = if p.base_tip.shape == TipShape::Cylinder {
                    f.point
                } else {
                    f.radius
                };
                rise_toward(
                    blend(base_normal, to_tip, p.base_tip.angle),
                    to_tip,
                    (far - f.point) / f.len.max(1e-9),
                )
            } else {
                base_normal
            };
            (dir, f.len)
        }
        None => (Vec3::Z, 0.0),
    };

    // Tip orientation and join.
    let tip_len = if bracing || mini { short } else { p.tip.length };
    let mini_offset = {
        let mut off = Vec3::new(tip.x - base.x, tip.y - base.y, 0.0);
        let lim = p.base.diameter / 2.0 - p.base_tip.point_diameter;
        let l = off.length();
        if l > lim && l > 0.0 {
            off = off * (lim / l);
        }
        off
    };
    let mini_base_join = if s.base_on_model {
        base + base_dir * base_len
    } else {
        base + mini_offset + Vec3::new(0.0, 0.0, p.base.length)
    };
    let mut n = if mini {
        (mini_base_join - tip).normalized()
    } else if bracing {
        tip_normal
    } else {
        blend(tip_normal, -Vec3::Z, p.tip.angle)
    };
    let mut tip_join = tip + n * tip_len;

    // Tip radii.
    let tip_props = |join: Vec3| {
        let mut pen = p.tip.penetration;
        let mut radius = p.tip.diameter / 2.0;
        let mut point = p.tip.point_diameter / 2.0;
        if mini {
            radius = point;
        }
        if let Some(pt) = parent_tip {
            let pr = pt.diameter_at(tip.z) / 2.0;
            point = radius.min(pr);
            radius = radius.min(pr);
            pen = 0.0;
        }
        if mini {
            radius -= (radius - p.base_tip.point_diameter / 2.0) * SHORT_FRACTION;
        }
        let length = if bracing || mini {
            short + pen
        } else {
            (tip - join).length() + pen
        };
        if !mini {
            radius = clamp_radius(radius * 2.0, length);
            point = clamp_radius(point * 2.0, length);
        }
        (radius, point, length, pen)
    };
    // Keep the join above the plate.
    if tip_join.z < p.tip.diameter {
        let r = tip_props(tip_join).0 + 0.1;
        if tip_join.z < r {
            tip_join.z = r;
            n = (tip_join - tip).normalized();
        }
    }
    let (tip_r, tip_point_r, tip_length, tip_pen) = tip_props(tip_join);

    // Tip (braces are drawn by their foot alone).
    if !bracing {
        let flat = parent_tip.is_some();
        let (len, pen) = (tip_length, tip_pen);
        match p.tip.shape {
            TipShape::Cone | TipShape::Cylinder => {
                let r = if p.tip.shape == TipShape::Cone {
                    tip_r
                } else {
                    tip_point_r
                };
                let t = Tube::capsule(
                    tip_point_r,
                    r,
                    len,
                    SEGMENTS,
                    SEGMENTS / 2,
                    caps_far,
                    flat,
                    false,
                );
                parts.push(t.transform(&aligned(place.along(
                    tip,
                    n,
                    translate(0.0, -len / 2.0 + pen, 0.0),
                ))));
            }
            TipShape::Cube => {
                let len = len - pen;
                let t = Tube::capsule(
                    tip_point_r,
                    tip_r,
                    len,
                    4,
                    SEGMENTS / 2,
                    caps_far,
                    flat,
                    false,
                );
                parts.push(t.transform(&place.along(
                    tip,
                    n,
                    translate(0.0, -len / 2.0, 0.0) * rot_y(-PI / 4.0),
                )));
            }
            TipShape::Cross => {
                let t = Tube::extrude(&cross_points(tip_r), len, tip_point_r / tip_r);
                parts.push(t.transform(&place.along(
                    tip,
                    n,
                    translate(0.0, -len + pen, 0.0) * rot_x(-PI / 2.0),
                )));
                let ball = Tube::sphere(tip_r, SEGMENTS);
                parts.push(ball.transform(&place.along(tip, n, translate(0.0, -len + pen, 0.0))));
            }
        }
        if p.tip.break_point > 0.0 && !mini && parent_tip.is_none() {
            let r = len.min(p.tip.break_point).max(0.01) / 2.0;
            parts.push(Tube::sphere(r, SEGMENTS).transform(&aligned(place.along(
                tip,
                n,
                Mat4::IDENTITY,
            ))));
        }
    }

    // Base.
    let base_join;
    let base_r;
    if let Some(Foot {
        pen,
        length,
        point,
        radius,
        ..
    }) = foot
    {
        base_join = base + base_dir * base_len;
        base_r = radius;
        let on_parent = parent_base.is_some();
        let lift = translate(0.0, -length / 2.0 + pen, 0.0);
        match p.base_tip.shape {
            TipShape::Cone => {
                let t = Tube::capsule(
                    point,
                    radius,
                    length,
                    SEGMENTS,
                    SEGMENTS / 2,
                    caps_far,
                    on_parent,
                    bracing,
                );
                parts.push(t.transform(&aligned(place.along(base, base_dir, lift))));
            }
            TipShape::Cylinder => {
                let t = Tube::capsule(
                    point,
                    point,
                    length,
                    SEGMENTS,
                    SEGMENTS / 2,
                    caps_far,
                    bracing,
                    on_parent,
                );
                parts.push(t.transform(&aligned(place.along(base, base_dir, lift))));
            }
            TipShape::Cube => {
                let t = Tube::capsule(
                    point,
                    radius,
                    length,
                    4,
                    SEGMENTS / 2,
                    caps_far,
                    false,
                    false,
                );
                let ops = translate(0.0, -length / 2.0, 0.0) * rot_y(-PI / 4.0);
                parts.push(t.transform(&place.along(base, base_dir, ops)));
            }
            TipShape::Cross => {
                let t = Tube::extrude(&cross_points(radius), length, point / radius);
                let ops = translate(0.0, -length + pen, 0.0) * rot_x(-PI / 2.0);
                parts.push(t.transform(&place.along(base, base_dir, ops)));
                if !mini && !bracing {
                    let ball = Tube::sphere(radius, SEGMENTS);
                    parts.push(ball.transform(&place.along(
                        base,
                        base_dir,
                        translate(0.0, -base_len, 0.0),
                    )));
                }
            }
        }
        if p.base_tip.break_point > 0.0 && !mini && parent_base.is_none() {
            let r = length.min(p.base_tip.break_point).max(0.01) / 2.0;
            parts.push(Tube::sphere(r, SEGMENTS).transform(&aligned(place.along(
                base,
                base_dir,
                Mat4::IDENTITY,
            ))));
        }
    } else {
        let len = if mini {
            p.base.length
        } else {
            tip_join
                .z
                .min(p.base.join_length)
                .max(p.base.join_diameter / 2.0)
        };
        base_join = if mini {
            mini_base_join
        } else {
            base + Vec3::new(0.0, 0.0, len)
        };
        let d = if mini {
            p.base_tip.point_diameter / 2.0
        } else {
            p.base.join_diameter / 2.0
        };
        base_r = d;
        let off = if mini {
            place.local(mini_offset)
        } else {
            Vec3::ZERO
        };
        // Floor parts: template +Y up, then turned onto the plate.
        let floor =
            |ops: Mat4| place.at(base, rot_x(-PI / 2.0) * translate(off.x, 0.0, off.y) * ops);
        let lift = translate(0.0, -len / 2.0 - 0.01, 0.0);
        parts.push(match p.mid {
            MidShape::Cylinder => Tube::capsule(d, d, len, SEGMENTS, 1, SEGMENTS / 2, true, false)
                .transform(&aligned(floor(lift))),
            MidShape::Cube => Tube::capsule(d, d, len, 4, 1, 2, true, false)
                .transform(&floor(lift * rot_y(-PI / 4.0 + 0.02))),
            MidShape::Cross => {
                Tube::extrude(&cross_points(d), len, 1.0).transform(&floor(rot_x(PI / 2.0)))
            }
        });
        // Ball on top of the join.
        parts.push(Tube::sphere(d, SEGMENTS).transform(&aligned(floor(translate(0.0, -len, 0.0)))));
        let b = &p.base;
        if options.raft.is_none() {
            let mut top = b.diameter + b.length * b.angle.to_radians().tan() * 2.0;
            let rays = if top > 25.0 {
                4
            } else if top > 20.0 {
                3
            } else if top > 15.0 {
                2
            } else {
                1
            };
            if b.shape == BaseShape::Cone {
                top = b.diameter + b.length * 2.0;
            }
            let mut pts = disc_points(b.shape, 2 * SEGMENTS * rays, top / 2.0);
            if let Some(g) = options.ground.as_ref().filter(|_| p.adaptive) {
                pull_back(&mut pts, g, &place, base, b.join_diameter / 2.0);
            }
            let k = b.diameter / top;
            let bottom: Vec<(f64, f64)> = pts.iter().map(|&(x, y)| (x * k, y * k)).collect();
            parts.push(
                Tube::loft(&bottom, &pts, b.length).transform(&place.at(base, Mat4::IDENTITY)),
            );
        }
        if b.join_cone > 0.0 {
            let jd = b.join_diameter;
            let h = b
                .join_cone
                .min(b.diameter / 2.0 - jd / 2.0)
                .min(tip_join.z - jd / 2.0)
                .max(0.0);
            if h > 0.0 {
                let offset = options
                    .raft
                    .map_or(b.length - 0.001, |r| r.join_cone_offset);
                let bottom = disc_points(BaseShape::Cylinder, 2 * SEGMENTS, h + jd / 2.0);
                let k = jd / 2.0 / (h + jd / 2.0);
                let top: Vec<(f64, f64)> = bottom.iter().map(|&(x, y)| (x * k, y * k)).collect();
                parts.push(
                    Tube::loft(&bottom, &top, h)
                        .transform(&place.at(base + Vec3::new(0.0, 0.0, offset), Mat4::IDENTITY)),
                );
            }
        }
    }

    // Shaft between the joins.
    if !bracing {
        let flat_bottom = s.base_on_model && p.base_tip.shape != TipShape::Cylinder;
        let flat_top = p.tip.shape != TipShape::Cylinder;
        let len =
            (tip_join - base_join).length() + if s.base_on_model && mini { 0.01 } else { 0.0 };
        let aim = look_at(place.local(tip_join - base_join), Vec3::Y);
        let down = rot_x(-PI / 2.0) * translate(0.0, -len / 2.0, 0.0);
        let (t, ops) = match p.mid {
            MidShape::Cylinder => {
                let t = if flat_top && flat_bottom {
                    Tube::cylinder(base_r, tip_r, len, SEGMENTS)
                } else {
                    Tube::capsule(
                        base_r,
                        tip_r,
                        len,
                        SEGMENTS,
                        SEGMENTS / 2,
                        SEGMENTS / 2,
                        flat_bottom,
                        flat_top,
                    )
                };
                (t, down)
            }
            MidShape::Cube => (
                Tube::cylinder(base_r, tip_r, len, 4),
                down * rot_y(-PI / 4.0),
            ),
            MidShape::Cross => (
                Tube::extrude(&cross_points(base_r), len, tip_r / base_r),
                Mat4::IDENTITY,
            ),
        };
        let m = place.at(base_join, aim * ops);
        // Round shafts share the facets of the joins they meet.
        let m = if p.mid == MidShape::Cylinder {
            aligned(m)
        } else {
            m
        };
        parts.push(t.transform(&m));
    }
    (
        Skeleton {
            tip,
            tip_join,
            base,
            base_join,
            base_on_model: s.base_on_model,
            params: p,
        },
        parts,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(m: &Mesh) {
        let r = rs_mesh::analyze(m);
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0),
            "{r:?}"
        );
        assert!(m.signed_volume() > 0.0);
    }

    fn support(id: &str, tip: [f64; 3], tip_normal: [f64; 3], base: [f64; 3]) -> ParametricSupport {
        ParametricSupport {
            id: id.into(),
            tip,
            tip_normal,
            base,
            base_normal: [0.0, 0.0, 1.0],
            settings: Some(SupportPreset::Medium.settings()),
            ..Default::default()
        }
    }

    #[test]
    fn plate_support_dimensions() {
        // Medium: tip 0.6 → 1.3 mm over 3 mm, join Ø1.3 × 0.5 mm, base disc
        // Ø9 × 0.5 mm.
        let s = support("a", [0.0, 0.0, 20.0], [0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        let m = build_support_mesh(&s, &BuildOptions::default());
        closed(&m);
        let b = m.bounds();
        assert!(b.min.z.abs() < 1e-6, "{b:?}");
        // The contact ball reaches a point radius above the tip.
        assert!((b.max.z - 20.3).abs() < 1e-3, "{b:?}");
        // The disc is a 16-gon of circumradius 4.5.
        assert!(b.max.x > 4.4 && b.max.x <= 4.5 + 1e-6, "{b:?}");
        // Disc ≈ π·4.5²·0.5 ≈ 31.8, shaft ≈ π·0.65²·17 ≈ 22.6, tip ≈ 2.5.
        let v = m.signed_volume();
        assert!(v > 50.0 && v < 60.0, "{v}");
        // A raft takes over the disc.
        let raft = BuildOptions {
            raft: Some(RaftBase {
                join_cone_offset: 0.999,
            }),
            ..Default::default()
        };
        let m = build_support_mesh(&s, &raft);
        assert!(m.bounds().max.x < 1.0);
    }

    /// A support standing on a model's floor 0.03 mm above the plate (a
    /// gear standing on the plate, held up inside between its teeth): its
    /// foot sinks into the floor by its penetration, never below the plate.
    #[test]
    fn a_foot_just_above_the_plate_stays_above_it() {
        let s = ParametricSupport {
            base_on_model: true,
            ..support("a", [0.0, 0.0, 2.05], [0.0, 0.0, -1.0], [0.0, 0.0, 0.03])
        };
        let o = BuildOptions::default();
        let m = build_support_mesh(&s, &o);
        assert!(m.bounds().min.z >= 0.0, "{:?}", m.bounds());
        assert!(m.bounds().min.z < 0.03, "{:?}", m.bounds());
        let one = [s];
        for m in [
            SupportBuilder::new(&one, &o).combined_mesh(),
            BuildCache::default().build(&one, &o).supports[0]
                .mesh
                .as_ref()
                .clone(),
        ] {
            assert!(m.bounds().min.z >= 0.0, "{:?}", m.bounds());
        }
    }

    /// The user's close-up: where a shaft meets its join, two octagons of
    /// one width turned against each other cut saw teeth into each other.
    /// The parts round one upright axis share their facets.
    #[test]
    fn parts_on_one_axis_share_their_facets() {
        for preset in [
            SupportPreset::Light,
            SupportPreset::Medium,
            SupportPreset::Heavy,
        ] {
            let s = ParametricSupport {
                settings: Some(preset.settings()),
                ..support("a", [3.0, -2.0, 20.0], [0.0, 0.0, -1.0], [3.0, -2.0, 0.0])
            };
            let raft = BuildOptions {
                raft: Some(RaftBase {
                    join_cone_offset: 0.999,
                }),
                ..Default::default()
            };
            let m = build_support_mesh(&s, &raft);
            let step = std::f64::consts::TAU / SEGMENTS as f64;
            // Ring vertices of the shaft and the join below it, away from
            // the axis and from the tip.
            let phases: Vec<f64> = m
                .positions
                .iter()
                .map(|&[x, y, z]| (f64::from(x) - 3.0, f64::from(y) + 2.0, f64::from(z)))
                .filter(|&(x, y, z)| x.hypot(y) > 0.2 && z > 0.2 && z < 14.0)
                .map(|(x, y, _)| y.atan2(x).rem_euclid(step))
                .collect();
            assert!(phases.len() > 2 * SEGMENTS, "{preset:?}");
            let first = phases[0];
            for p in &phases {
                let d = (p - first).abs();
                assert!(d.min(step - d) < 1e-3, "{preset:?}: facets turned by {d}");
            }
        }
    }

    #[test]
    fn adaptive_bases_keep_clear_of_a_model_on_the_plate() {
        // A model standing on the plate from x = 3 to 13, and a support
        // whose Ø9 base at the origin would reach into it.
        let cube = rs_mesh::cuboid(Vec3::new(3.0, -5.0, 0.0), Vec3::new(13.0, 5.0, 10.0));
        let mut s = support("a", [0.0, 0.0, 20.0], [0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        let plain = build_support_mesh(&s, &BuildOptions::default()).bounds();
        assert!(plain.max.x > 3.0, "{plain:?}");
        let options = BuildOptions {
            ground: Some(std::sync::Arc::new(crate::GroundPrint::new(&cube))),
            ..BuildOptions::default()
        };
        // Off unless the support asks for it.
        assert_eq!(build_support_mesh(&s, &options).bounds(), plain);
        s.settings.as_mut().unwrap().adaptive_base = true;
        let m = build_support_mesh(&s, &options);
        closed(&m);
        let b = m.bounds();
        assert!(b.max.x <= 2.0 + 1e-6, "base reaches {b:?}");
        // Away from the model it keeps its size.
        assert!((b.min.x - plain.min.x).abs() < 1e-6 && (b.max.y - plain.max.y).abs() < 1e-6);
    }

    #[test]
    fn tip_leans_by_its_angle() {
        assert!((blend(Vec3::X, -Vec3::Z, 100.0) - Vec3::X).length() < 1e-12);
        assert!((blend(Vec3::X, -Vec3::Z, 0.0) + Vec3::Z).length() < 1e-12);
        let mut s = support("a", [0.0, 0.0, 20.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]);
        let along = build_support_mesh(&s, &BuildOptions::default()).bounds();
        // Along the normal the 3 mm tip ends over the base at x = 3.
        assert!(along.max.x > 3.0, "{along:?}");
        let mut settings = SupportPreset::Medium.settings();
        settings.tip.as_mut().unwrap().angle = 0.0;
        settings.base = None; // fallback base
        s.settings = Some(settings);
        s.base = [0.0, 0.0, 0.0];
        let down = build_support_mesh(&s, &BuildOptions::default());
        // Straight down: nothing leaves the shaft/disc column except the disc.
        let top = down
            .positions
            .iter()
            .filter(|p| p[2] > 1.0)
            .map(|p| p[0].abs())
            .fold(0.0f32, f32::max);
        assert!(top < 0.7, "{top}");
    }

    #[test]
    fn every_kind_is_closed() {
        let mut parent = support("p", [0.0, 0.0, 20.0], [0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        parent.settings = None; // fallback preset
        let mut branch = support("b", [5.0, 0.0, 18.0], [0.3, 0.0, -1.0], [0.0, 0.0, 8.0]);
        branch.base_on_model = true;
        branch.parent_base_id = Some("p".into());
        let mut other = support("o", [10.0, 0.0, 20.0], [0.0, 0.0, -1.0], [10.0, 0.0, 0.0]);
        other.settings = Some(SupportPreset::Heavy.settings());
        let mut brace = support("x", [0.0, 0.0, 12.0], [0.0, 0.0, -1.0], [10.0, 0.0, 6.0]);
        brace.base_on_model = true;
        brace.parent_tip_id = Some("p".into());
        brace.parent_base_id = Some("o".into());
        let mut mini = support("m", [20.0, 0.0, 10.0], [0.0, 0.0, -1.0], [21.0, 0.0, 5.0]);
        mini.base_on_model = true;
        mini.mini = true;
        let mut on_model = support("f", [30.0, 0.0, 10.0], [0.0, 0.0, -1.0], [30.0, 1.0, 4.0]);
        on_model.base_on_model = true;
        let mut light = support("l", [40.0, 0.0, 10.0], [0.0, 0.0, -1.0], [40.0, 0.0, 0.0]);
        light.settings = Some(SupportPreset::Light.settings());
        let all = [parent, branch, other, brace, mini, on_model, light];
        let options = BuildOptions {
            frame: Mat4::rotation(Vec3::Z, 0.7),
            ..Default::default()
        };
        let b = SupportBuilder::new(&all, &options);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        for i in 0..all.len() {
            closed(&b.support_mesh(i));
        }
        closed(&b.combined_mesh());
        // Feet: the three plate supports, Ø of their join (raft) or disc.
        let feet = b.plate_footprints();
        assert_eq!(feet.len(), 3);
        assert!(
            (feet[0].1 - 4.5).abs() < 1e-9 && (feet[2].1 - 3.0).abs() < 1e-9,
            "{feet:?}"
        );
    }

    /// A support standing on a wall 73° steep: a light foot along the
    /// wall's normal would reach below the point it stands on and start in
    /// mid-air beside the wall, so it turns up toward its tip, no further
    /// than that. A medium foot, longer for its width, already rises and
    /// keeps to the normal.
    #[test]
    fn a_foot_on_a_steep_wall_reaches_no_lower_than_its_point() {
        let mut wall = rs_mesh::cuboid(Vec3::new(0.0, -5.0, 0.0), Vec3::new(10.0, 5.0, 3.0));
        wall.transform(
            &(Mat4::translation(Vec3::new(0.0, 0.0, 15.0))
                * Mat4::rotation(Vec3::Y, 73f64.to_radians())),
        );
        let bvh = rs_mesh::Bvh::build(&wall);
        for (preset, turned) in [(SupportPreset::Light, true), (SupportPreset::Medium, false)] {
            let settings = preset.settings();
            let s = crate::support_at(
                [4.5, 0.0, 20.0],
                [0.0, 0.0, -1.0],
                None,
                settings.clone(),
                &wall,
                &bvh,
            );
            assert!(
                s.base_on_model && (s.base_normal[2] - 0.29).abs() < 0.01,
                "{s:?}"
            );
            let foot = settings.base_tip.unwrap();
            let point = foot.point_diameter / 2.0;
            let lowest = build_support_mesh(&s, &BuildOptions::default())
                .bounds()
                .min
                .z;
            assert!(
                lowest >= s.base[2] - point - 1e-6,
                "{preset:?}: {lowest} under {:?}",
                s.base
            );
            let axis = support_axis(&s, &BuildOptions::default());
            let dir = (axis.base_join - axis.base) / foot.length;
            let normal = Vec3::new(s.base_normal[0], s.base_normal[1], s.base_normal[2]);
            assert_eq!(
                (dir - normal).length() > 1e-6,
                turned,
                "{preset:?}: {dir:?}"
            );
        }
    }

    /// The supports of `every_kind_is_closed`, in a rotated frame.
    fn kinds() -> (Vec<ParametricSupport>, BuildOptions) {
        let mut parent = support("p", [0.0, 0.0, 20.0], [0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        parent.settings = None;
        let mut branch = support("b", [5.0, 0.0, 18.0], [0.3, 0.0, -1.0], [0.0, 0.0, 8.0]);
        branch.base_on_model = true;
        branch.parent_base_id = Some("p".into());
        let mut brace = support("x", [0.0, 0.0, 12.0], [0.0, 0.0, -1.0], [10.0, 0.0, 6.0]);
        brace.base_on_model = true;
        brace.parent_tip_id = Some("p".into());
        brace.parent_base_id = Some("o".into());
        let other = support("o", [10.0, 0.0, 20.0], [0.0, 0.0, -1.0], [10.0, 0.0, 0.0]);
        let lone = support("l", [40.0, 0.0, 10.0], [0.0, 0.0, -1.0], [40.0, 0.0, 0.0]);
        let options = BuildOptions {
            frame: Mat4::rotation(Vec3::Z, 0.7),
            ..Default::default()
        };
        (vec![parent, branch, brace, other, lone], options)
    }

    fn same_as_builder(all: &[ParametricSupport], options: &BuildOptions, got: &CachedBuild) {
        let b = SupportBuilder::new(all, options);
        assert_eq!(b.notes, got.notes);
        for (i, s) in got.supports.iter().enumerate() {
            assert_eq!(*s.mesh, b.support_mesh(i), "support {i}");
            assert_eq!(Some(s.axis), b.axis(i), "support {i}");
        }
    }

    /// A cached build makes again only what changed: the support edited,
    /// and the ones standing on it; the rest keep their meshes.
    #[test]
    fn cached_builds_redo_only_what_changed() {
        let (mut all, options) = kinds();
        let mut cache = BuildCache::default();
        let first = cache.build(&all, &options);
        assert_eq!(cache.rebuilt(), all.len());
        same_as_builder(&all, &options, &first);
        // Nothing changed: nothing is made again.
        let again = cache.build(&all, &options);
        assert_eq!(cache.rebuilt(), 0);
        for (a, b) in first.supports.iter().zip(&again.supports) {
            assert!(Arc::ptr_eq(&a.mesh, &b.mesh));
        }
        // The lone support's tip: only it.
        all[4]
            .settings
            .as_mut()
            .unwrap()
            .tip
            .as_mut()
            .unwrap()
            .length = 5.0;
        let lone = cache.build(&all, &options);
        assert_eq!(cache.rebuilt(), 1);
        same_as_builder(&all, &options, &lone);
        assert!(!Arc::ptr_eq(
            &lone.supports[4].mesh,
            &again.supports[4].mesh
        ));
        // The parent's tip: it and the branch and brace that rest on it.
        all[0].tip[2] = 22.0;
        let parent = cache.build(&all, &options);
        assert_eq!(cache.rebuilt(), 3);
        same_as_builder(&all, &options, &parent);
        assert!(Arc::ptr_eq(
            &parent.supports[3].mesh,
            &lone.supports[3].mesh
        ));
        // Other options: all of them.
        let turned = BuildOptions {
            frame: Mat4::IDENTITY,
            ..options.clone()
        };
        let all_again = cache.build(&all, &turned);
        assert_eq!(cache.rebuilt(), all.len());
        same_as_builder(&all, &turned, &all_again);
        // A support removed and its place taken: the cache follows.
        all.remove(4);
        cache.build(&all, &turned);
        assert_eq!(cache.rebuilt(), 0);
        assert_eq!(cache.entries.len(), all.len());
    }

    /// Contact depth pushes the tip into the model along its axis (the
    /// surface normal with the presets' tip angle) by that much: the
    /// contact's point, a point radius round, reaches that far in.
    #[test]
    fn contact_depth_pushes_the_tip_in_along_the_normal() {
        let normal = Vec3::new(0.6, 0.0, -0.8);
        let tip = Vec3::new(0.0, 0.0, 20.0);
        for depth in [0.0, 0.05, 1.0, 2.0] {
            let mut s = support("a", [0.0, 0.0, 20.0], [0.6, 0.0, -0.8], [0.0, 0.0, 0.0]);
            let t = s.settings.as_mut().unwrap().tip.as_mut().unwrap();
            t.penetration = depth;
            let point = t.point_diameter / 2.0;
            let m = build_support_mesh(&s, &BuildOptions::default());
            let deepest = m
                .positions
                .iter()
                .map(|&p| (tip - Vec3::from_f32(p)).dot(normal))
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(
                (deepest - (depth + point)).abs() < 0.01,
                "depth {depth}: reaches {deepest} into the surface"
            );
        }
    }

    /// Supports standing on the plate, built as the check before printing
    /// slices them: no part of one starts in mid-air, whichever way its
    /// facets are turned. Straight and leaning, every preset, with and
    /// without a raft. (The plate's own mid-air count moves with a nudge
    /// of 0.01 mm, as one-cell specks of the 0.2 mm grid come and go; the
    /// supports themselves must add none.)
    #[test]
    fn plate_supports_never_start_in_mid_air() {
        let opts = crate::IslandOptions::default();
        for preset in [
            SupportPreset::Light,
            SupportPreset::Medium,
            SupportPreset::Heavy,
        ] {
            for raft in [
                None,
                Some(RaftBase {
                    join_cone_offset: 0.999,
                }),
            ] {
                let build = BuildOptions {
                    raft,
                    ..Default::default()
                };
                for (k, (tip, n)) in [
                    ([0.0, 0.0, 8.0], [0.0, 0.0, -1.0]),
                    ([0.0, 0.0, 40.0], [0.0, 0.0, -1.0]),
                    ([3.0, 1.0, 25.0], [0.5, 0.2, -0.84]),
                    ([-4.0, 2.5, 60.0], [-0.6, 0.3, -0.74]),
                    ([1.7, -2.3, 15.0], [0.0, -0.7, -0.71]),
                ]
                .into_iter()
                .enumerate()
                {
                    let s = ParametricSupport {
                        settings: Some(preset.settings()),
                        ..support("a", tip, n, [0.0, 0.0, 0.0])
                    };
                    let m = build_support_mesh(&s, &build);
                    let bvh = rs_mesh::Bvh::build(&m);
                    let starts = crate::find_islands(&m, &bvh, &opts);
                    assert!(
                        starts.is_empty(),
                        "{preset:?}, raft {}, support {k}: starts in mid-air at {:?}",
                        raft.is_some(),
                        starts
                            .iter()
                            .map(|i| (i.layer_z, i.point, i.area_mm2))
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}
