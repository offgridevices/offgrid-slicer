//! Supports in the app: presets and shape settings, adding and removing
//! supports by clicking, keeping them attached when a model moves, the raft,
//! and the meshes drawn and sliced.
//!
//! Supports live in `scene.supports` in world coordinates; `object_id_tip`
//! is the scene id of the model they hold up.

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_scene::{FoundationSettings, ObjectKind, ParametricSupport, SupportSettings};
use rs_supports::{
    AutoSupportError, AutoSupportOptions, Bound, BuildOptions, RaftBase, RaftInput, RaftShape,
    ShapeField, SupportPreset,
};

use crate::app::{App, Tool};
use crate::icons::{self, Icon};
use crate::jobs::Job;
use crate::panels::WorkResult;
use crate::support_drag::FACES_UP;
use crate::ui_kit::segmented;
use crate::ui_kit::{Button, Checkbox, Look, Select, Text, Tooltip};
use crate::{rows, theme};

/// The default raft: a web of thin bars joining the feet of every
/// supported model, 0.5 mm thick.
pub fn default_raft() -> FoundationSettings {
    RaftShape::Web.defaults()
}

/// Built meshes for the current scene version.
pub struct Built {
    version: u64,
    /// Per support, in `scene.supports` order.
    pub supports: Vec<Arc<Mesh>>,
    /// Each support's joints as built (`None` for one not built).
    pub axes: Vec<Option<rs_supports::SupportAxis>>,
    /// Each raft with the model it stands under.
    pub rafts: Vec<(u64, Arc<Mesh>)>,
    /// The rafts are those of the current supports (else some show their
    /// last shape while the new one is made).
    pub rafts_current: bool,
    pub notes: Vec<String>,
    /// Supports cut back to the plate's edge ([`trim_to_plate`]): how many,
    /// and the most any reached past it, mm.
    pub trimmed: (usize, f64),
}

/// Automatic placement settings shown in the panel. A support preset keeps
/// all of them (`support_presets`): a field added here is saved with the
/// presets, and presets saved before it existed take their type's default.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AutoUi {
    pub spacing_mm: f64,
    pub overhang_angle_deg: f64,
    pub islands: bool,
    /// Join short supports onto taller neighbours (auto-parenting).
    pub branches: bool,
    /// Lean supports that would stand on the model around it to the plate
    /// (automatic and painted-area supports).
    pub route_around: bool,
    /// Most such a support leans, degrees from vertical.
    pub max_lean_deg: f64,
    /// Leave out every support that would start on the model: all stand
    /// on the plate (or on another support that does).
    pub plate_only: bool,
    /// Keep only supports whose tip is on the area painted with Paint
    /// supports.
    pub painted_only: bool,
    /// Stand supports from the plate on grid points (no branching then).
    pub snap_grid: bool,
    pub grid_mm: f64,
    /// Tips closer together under large flat overhangs.
    pub reinforce: bool,
    /// Brace plate supports taller than `brace_above_mm`.
    pub brace_tall: bool,
    pub brace_above_mm: f64,
    /// Support overhangs too (off: islands only).
    pub overhangs: bool,
    /// Islands smaller than this get no support, mm².
    pub min_island_area_mm2: f64,
    /// Island supports use this preset's shapes (`None`: automatic, sized
    /// by the island's area round the preset, see
    /// [`rs_supports::LoadSizing::islands_round`]).
    pub island_preset: Option<SupportPreset>,
    /// Closest two island tips may be, mm.
    pub island_spacing_mm: f64,
    /// Air needed under an overhang for a support, mm.
    pub min_gap_mm: f64,
    /// Layer step and grid cell of detection, mm.
    pub step_mm: f64,
    /// Branching: farthest a branch reaches sideways to its parent, mm.
    pub branch_reach_mm: f64,
    /// Branching: most branches on one support.
    pub branch_max: usize,
    /// Branching: also brace each branch to a second neighbour.
    pub branch_second: bool,
    /// Branching: grow trees, branches standing on branches.
    pub branch_tree: bool,
    /// Also hold up the ceilings inside hollowed models, standing on the
    /// cavity's floor.
    pub interior: bool,
    /// Pick each support's shape by what it holds (islands by their area,
    /// overhangs by the model standing over them).
    pub by_load: bool,
    /// Presets for small, medium and large loads.
    pub load_presets: [SupportPreset; 3],
    /// Islands this large in their first layer are medium, then large, mm².
    pub island_mm2: [f64; 2],
    /// Overhang supports carrying this much model are medium, then large,
    /// mm³.
    pub load_mm3: [f64; 2],
    /// More tips under islands whose part grows heavy.
    pub secondary: bool,
    pub secondary_opts: rs_supports::SecondaryOptions,
    /// Ultra-light tips steadying steep undersides.
    pub steadying: bool,
    pub steadying_opts: rs_supports::SteadyingOptions,
    /// Leave out automatic tips the model needs less than this, percent
    /// (0 keeps every tip); see [`rs_supports::Thinning`].
    pub keep_needed_above_pct: f64,
}

impl AutoUi {
    /// The lean limit placement uses: `None` when routing is off.
    pub fn max_lean(&self) -> Option<f64> {
        self.route_around.then_some(self.max_lean_deg)
    }
}

impl AutoUi {
    pub(crate) fn for_preset(preset: SupportPreset) -> Self {
        let o = AutoSupportOptions::for_preset(preset);
        let p = rs_supports::ParentingOptions::default();
        let sizing = rs_supports::LoadSizing::default();
        Self {
            overhangs: o.support_overhangs,
            interior: false,
            min_island_area_mm2: o.min_island_area_mm2,
            island_preset: None,
            island_spacing_mm: o.min_tip_spacing_mm,
            min_gap_mm: o.min_gap_mm,
            step_mm: o.island_step_mm,
            branch_reach_mm: p.max_horizontal_mm,
            branch_max: p.max_children,
            branch_second: p.second_parent,
            branch_tree: p.tree,
            spacing_mm: o.spacing_mm,
            overhang_angle_deg: o.overhang_angle_deg,
            islands: o.support_islands,
            branches: o.parenting.is_some(),
            route_around: o.max_lean_deg.is_some(),
            max_lean_deg: o.max_lean_deg.unwrap_or(rs_supports::DEFAULT_MAX_LEAN_DEG),
            plate_only: false,
            painted_only: false,
            snap_grid: o.grid_mm.is_some(),
            grid_mm: o.grid_mm.unwrap_or(GRID_MM),
            reinforce: false,
            brace_tall: o.brace_above_mm.is_some(),
            brace_above_mm: o.brace_above_mm.unwrap_or(20.0),
            by_load: false,
            load_presets: SupportPreset::ALL,
            island_mm2: sizing.island_mm2,
            load_mm3: sizing.overhang_mm3.unwrap_or_default(),
            secondary: o.secondary.is_some(),
            secondary_opts: o.secondary.unwrap_or_default(),
            steadying: o.steadying.is_some(),
            steadying_opts: o.steadying.unwrap_or_default(),
            keep_needed_above_pct: 0.0,
        }
    }
}

/// Supports placed automatically on one model, with the transform they
/// were computed for.
pub struct AutoPlaced {
    id: u64,
    transform: Mat4,
    supports: Vec<ParametricSupport>,
    islands: usize,
    /// The model's supports placed by hand stay.
    keep_hand_placed: bool,
    /// How well they hold it.
    quality: rs_supports::Quality,
    name: String,
}

/// What automatic placement reports: the tips it left out where the model
/// needed them, a line for each reason, and how it placed the rest.
#[derive(Debug, Clone, Default)]
pub struct AutoNotes {
    pub left_out_tips: usize,
    pub left_out: Vec<String>,
    pub other: Vec<String>,
    /// Tips kept and left out by "Keep tips needed above", every model
    /// placed together.
    pub thinning: Option<rs_supports::Thinning>,
}

impl AutoNotes {
    /// Add one model's thinning to the total.
    fn add_thinning(&mut self, t: &rs_supports::Thinning) {
        let all = self.thinning.get_or_insert_with(|| rs_supports::Thinning {
            above: t.above,
            ..Default::default()
        });
        all.below += t.below;
        all.dropped += t.dropped;
        all.kept_for_reach += t.kept_for_reach;
        all.kept_for_strength += t.kept_for_strength;
        all.kept_carrying += t.kept_carrying;
        for w in &t.why_kept {
            if !all.why_kept.contains(w) {
                all.why_kept.push(*w);
            }
        }
    }
}

pub struct SupportUi {
    pub preset: SupportPreset,
    pub auto: AutoUi,
    /// What the last automatic placement left out, and how it placed the
    /// rest.
    pub(crate) auto_notes: AutoNotes,
    /// How well the supports hold each model, as last checked.
    pub(crate) check: Option<crate::support_check::SupportCheck>,
    /// Shape of new supports (starts as the preset's).
    pub settings: SupportSettings,
    /// Raft for models without their own setting (the scene's `rafts`).
    pub raft: FoundationSettings,
    /// Automatic supports leave the ones placed or changed by hand.
    pub keep_hand_placed: bool,
    next_id: u64,
    pub(crate) built: Option<Built>,
    /// What a build keeps for the next, so a change rebuilds only what it
    /// touched.
    pub(crate) caches: BuildCaches,
    /// Each built-in type's shape as last edited (by place in
    /// `SupportPreset::ALL`), so going back to a type shows its supports'.
    remembered: [Option<SupportSettings>; 3],
    /// A drag or typed value in the shape fields is going on (its undo
    /// step is taken).
    shape_gesture: bool,
    /// Models are see-through until then (Contact depth was edited).
    pub(crate) peek_until: Option<Instant>,
    /// Models moved in a way supports cannot follow rigidly; their supports
    /// are re-seated once the pointer is released.
    pub(crate) reseat: HashSet<u64>,
    /// Models whose automatic supports were taken off when they were
    /// tilted or scaled: automatic supports are placed on them again as
    /// soon as no other work is running.
    pub(crate) redo_auto: HashSet<u64>,
    ground: Option<(GroundKey, Arc<Mesh>, Arc<Bvh>)>,
    /// Plain supports merged for drawing (see [`plain_groups`]).
    groups: Vec<Group>,
    /// Support under the pointer in remove and select modes.
    pub hovered: Option<usize>,
    /// Selection, painting and other per-support editing.
    pub edit: crate::support_tools::EditState,
    /// The support preset these settings came from, by name (built-in or
    /// the user's own); `None` when they came from none, such as after
    /// that preset was deleted. The settings may differ from it since.
    pub preset_in_use: Option<String>,
    /// Which size of secondary supports the panel shows.
    secondary_shown: usize,
    /// Colour supports in the view by how much the model needs each tip
    /// (a view option: prints them all the same).
    pub colour_by_need: bool,
    /// The plate grid's lines in the 3-D view, and when they show.
    pub(crate) plate_grid: crate::plate_grid::PlateGrid,
}

impl Default for SupportUi {
    fn default() -> Self {
        Self {
            preset: SupportPreset::Medium,
            auto: AutoUi::for_preset(SupportPreset::Medium),
            auto_notes: AutoNotes::default(),
            check: None,
            settings: SupportPreset::Medium.settings(),
            raft: default_raft(),
            keep_hand_placed: true,
            next_id: 1,
            built: None,
            caches: Default::default(),
            remembered: Default::default(),
            shape_gesture: false,
            peek_until: None,
            reseat: HashSet::new(),
            redo_auto: HashSet::new(),
            ground: None,
            groups: Vec::new(),
            hovered: None,
            preset_in_use: Some(SupportPreset::Medium.name().to_string()),
            secondary_shown: 0,
            colour_by_need: false,
            plate_grid: Default::default(),
            edit: Default::default(),
        }
    }
}

pub(crate) fn obj_key(id: u64) -> String {
    id.to_string()
}

pub(crate) fn object_of(s: &ParametricSupport) -> Option<u64> {
    s.object_id_tip.as_deref().and_then(|t| t.parse().ok())
}

/// Mark each of `supports` whose tip holds a hollow model up from inside
/// its cavity: just off the tip, along its normal,
/// is still within the model's outer surface.
pub(crate) fn mark_cavity(app: &mut App, supports: &mut [ParametricSupport]) {
    let mut hits = Vec::new();
    for s in supports {
        let Some(o) = object_of(s).and_then(|id| app.scene.object(id)) else {
            s.in_fill = false;
            continue;
        };
        if o.hollow_inner.is_none() {
            s.in_fill = false;
            continue;
        }
        let Some(back) = o.transform.inverse_affine() else {
            continue;
        };
        let mesh = o.mesh.clone();
        let n = Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]).normalized();
        let off = Vec3::new(s.tip[0], s.tip[1], s.tip[2]) + n * 0.2;
        let bvh = app.bvh_for(&mesh);
        s.in_fill = bvh.contains(back.transform_point(off), &mut hits);
    }
}

impl SupportUi {
    fn new_id(&mut self, existing: &[ParametricSupport]) -> String {
        loop {
            let id = format!("rs{}", self.next_id);
            self.next_id += 1;
            if !existing.iter().any(|s| s.id == id) {
                return id;
            }
        }
    }

    /// A support id not in `taken`.
    pub(crate) fn fresh_id(&mut self, taken: &HashSet<String>) -> String {
        loop {
            let id = format!("rs{}", self.next_id);
            self.next_id += 1;
            if !taken.contains(&id) {
                return id;
            }
        }
    }
}

/// The raft under `object`: its own, else the plate's.
fn raft_for(app: &App, object: u64) -> &FoundationSettings {
    app.scene.rafts.get(&object).unwrap_or(&app.supports.raft)
}

/// Everything supports may stand on: visible models, world coordinates.
/// What the ground is made of: each visible model's mesh, hollow cavity
/// and placement. Holding the meshes keeps a replaced one from being
/// mistaken for a new mesh that later takes its place in memory.
type GroundKey = Vec<(Arc<Mesh>, Option<Arc<Mesh>>, [[f64; 4]; 4])>;

fn same_ground(a: &GroundKey, b: &GroundKey) -> bool {
    let same = |x: &Option<Arc<Mesh>>, y: &Option<Arc<Mesh>>| match (x, y) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| Arc::ptr_eq(&x.0, &y.0) && same(&x.1, &y.1) && x.2 == y.2)
}

/// Model `o` in world space as printed: with its hollow cavity (wound
/// inside out) when it has one.
pub(crate) fn solid_world_mesh(o: &rs_scene::SceneObject) -> Mesh {
    let mut m = o.world_mesh();
    if let Some(inner) = &o.hollow_inner {
        m.append(&inner.transformed(&o.transform));
    }
    m
}

/// What the ground of the scene as it is now is made of.
fn ground_key(app: &App) -> GroundKey {
    app.scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .map(|o| (o.mesh.clone(), o.hollow_inner.clone(), o.transform.0))
        .collect()
}

/// The ground to make from the models it is made of: taken from the scene
/// so it can be made away from the screen (for a million triangles that
/// takes a third of a second), then kept with [`keep_ground`].
pub(crate) struct GroundToMake(GroundKey);

/// A ground made from a [`GroundToMake`], with what it was made of.
pub(crate) struct Ground {
    key: GroundKey,
    pub(crate) mesh: Arc<Mesh>,
    pub(crate) bvh: Arc<Bvh>,
}

impl GroundToMake {
    pub(crate) fn make(self) -> Ground {
        let mut all = Mesh::default();
        // As `solid_world_mesh`: each model, then its cavity, in place.
        for (mesh, inner, t) in &self.0 {
            let t = rs_mesh::Mat4(*t);
            all.append(&mesh.transformed(&t));
            if let Some(inner) = inner {
                all.append(&inner.transformed(&t));
            }
        }
        Ground {
            bvh: Arc::new(Bvh::build(&all)),
            mesh: Arc::new(all),
            key: self.0,
        }
    }
}

/// The ground of the scene as it is now: ready when it was made already,
/// else what to make it from.
pub(crate) fn ground_or_parts(app: &App) -> Result<(Arc<Mesh>, Arc<Bvh>), GroundToMake> {
    let key = ground_key(app);
    match &app.supports.ground {
        Some((k, m, b)) if same_ground(k, &key) => Ok((m.clone(), b.clone())),
        _ => Err(GroundToMake(key)),
    }
}

/// Keep a ground made away from the screen, unless the models changed
/// while it was made (it is then of no use: the next check makes another).
pub(crate) fn keep_ground(app: &mut App, g: Ground) {
    if ground_or_parts(app).is_err() && same_ground(&g.key, &ground_key(app)) {
        app.supports.ground = Some((g.key, g.mesh, g.bvh));
    }
}

/// The visible models as one mesh with its BVH, rebuilt only when a model
/// changes, moves, shows or hides (not when supports change).
pub(crate) fn ground(app: &mut App) -> (Arc<Mesh>, Arc<Bvh>) {
    match ground_or_parts(app) {
        Ok(ready) => ready,
        Err(parts) => {
            let g = parts.make();
            let ready = (g.mesh.clone(), g.bvh.clone());
            app.supports.ground = Some((g.key, g.mesh, g.bvh));
            ready
        }
    }
}

// ----- building --------------------------------------------------------------

/// For each model in [`ground`]'s mesh, in order: the end of its triangles
/// there and its id.
pub(crate) fn ground_owners(app: &App) -> Vec<(usize, u64)> {
    let mut end = 0;
    app.scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .map(|o| {
            end +=
                o.mesh.triangles.len() + o.hollow_inner.as_ref().map_or(0, |m| m.triangles.len());
            (end, o.id)
        })
        .collect()
}

/// Support and raft meshes for the current scene, every raft current: a
/// raft still being made in the background is made here instead (for
/// slicing, exports and anything else that must be right).
pub fn built(app: &mut App) -> &Built {
    refresh(app, true);
    app.supports.built.as_ref().expect("built in refresh")
}

/// Support and raft meshes to draw now: the supports are current, a raft
/// whose supports' feet changed keeps its last shape until its new one,
/// made in the background, arrives (a raft takes far longer than its
/// supports, and the view must keep up with a drag).
pub fn shown(app: &mut App) -> &Built {
    refresh(app, false);
    app.supports.built.as_ref().expect("built in refresh")
}

/// Tests: hold back the rafts made in the background, or let them be made
/// again (what is drawn is built afresh, so those still to make start).
#[cfg(test)]
pub fn hold_rafts(app: &mut App, held: bool) {
    app.supports.caches.held = held;
    if !held {
        app.supports.built = None;
    }
}

/// Tests: forget every raft made, so the next [`built`] makes them on
/// the spot.
#[cfg(test)]
pub fn forget_rafts(app: &mut App) {
    app.supports.caches.rafts.clear();
    app.supports.built = None;
}

/// Whether the rafts drawn are those of the current supports (none
/// being made in the background).
pub fn rafts_ready(app: &App) -> bool {
    app.scene.supports.is_empty()
        || app
            .supports
            .built
            .as_ref()
            .is_some_and(|b| b.version == app.version && b.rafts_current)
}

fn refresh(app: &mut App, wait: bool) {
    let fresh = app
        .supports
        .built
        .as_ref()
        .is_some_and(|b| b.version == app.version && (b.rafts_current || !wait));
    if !fresh {
        let b = build_all(app, wait);
        app.supports.built = Some(b);
    }
}

/// What a model's raft is made from: when none of it changed, the raft
/// made last time is still right.
#[derive(Clone)]
struct RaftKey {
    model: u64,
    name: String,
    settings: FoundationSettings,
    /// The model's mesh and placement (held, so a replaced mesh is never
    /// mistaken for a new one that later takes its place in memory).
    mesh: Arc<Mesh>,
    transform: Mat4,
    frame: Mat4,
    plate: [f64; 2],
    /// Where its supports stand on the plate, and how wide.
    feet: Vec<(Vec3, f64)>,
}

impl PartialEq for RaftKey {
    fn eq(&self, o: &Self) -> bool {
        self.model == o.model
            && Arc::ptr_eq(&self.mesh, &o.mesh)
            && self.transform == o.transform
            && self.frame == o.frame
            && self.plate == o.plate
            && self.settings == o.settings
            && self.feet == o.feet
    }
}

type RaftMade = Result<Arc<Mesh>, String>;

/// Rafts made in the background: when they were asked for (see
/// `BuildCaches::asks`), and each with what it was made from.
type RaftBatch = (u64, Vec<(RaftKey, RaftMade)>);

impl RaftKey {
    fn make(&self) -> RaftMade {
        let world = self.mesh.transformed(&self.transform);
        let input = RaftInput {
            settings: &self.settings,
            model: &world,
            frame: self.frame,
            plate_size: self.plate,
            feet: &self.feet,
        };
        rs_supports::build_raft(&input)
            .map(|m| Arc::new(on_plate(m, self.plate)))
            .map_err(|e| {
                crate::i18n::trf("{}: raft not built ({})", &[&self.name, &format!("{e:?}")])
            })
    }
}

/// A support mesh as last built, the plate it was weighed against, and
/// the mesh cut back to that plate with how far it reached past, mm, when
/// it could be ([`trim_to_plate`]).
type Trim = (Arc<Mesh>, [f64; 2], Option<(Arc<Mesh>, f64)>);

/// What is kept between builds so a change rebuilds only what it touched.
#[derive(Default)]
pub(crate) struct BuildCaches {
    /// Each model's supports as last built (`None`: supports of no model).
    supports: HashMap<Option<u64>, rs_supports::BuildCache>,
    /// Each model's ground print for adaptive bases, with the mesh and
    /// placement it was made for.
    grounds: HashMap<u64, (Arc<Mesh>, Mat4, Arc<rs_supports::GroundPrint>)>,
    /// Each model's last raft, what it was made from and when it was
    /// asked for (see `asks`).
    rafts: HashMap<u64, (RaftKey, RaftMade, u64)>,
    /// Rafts being made in the background, asked for at that count.
    raft_job: Option<Job<RaftBatch>>,
    /// Rafts asked for so far: orders them in time (plate versions do
    /// not, since undo brings an earlier one back).
    asks: u64,
    /// Each support mesh as last built (by its address) with the plate it
    /// was weighed against and, when it reached past that plate's edge
    /// and could be cut back, the cut mesh and how far it reached, mm
    /// ([`trim_to_plate`]). The mesh is held so its address stays its own.
    trims: HashMap<usize, Trim>,
    /// Supports made again by the last build (the rest were kept).
    pub rebuilt: usize,
    /// Tests: no raft is made in the background while set, so what waits
    /// for one can be seen waiting.
    #[cfg(test)]
    pub held: bool,
}

/// The ground print of model `o` (world), made again only when it moves
/// or changes.
fn ground_print(
    caches: &mut BuildCaches,
    o: &rs_scene::SceneObject,
) -> Arc<rs_supports::GroundPrint> {
    if let Some((m, t, g)) = caches.grounds.get(&o.id)
        && Arc::ptr_eq(m, &o.mesh)
        && *t == o.transform
    {
        return g.clone();
    }
    let g = Arc::new(rs_supports::GroundPrint::new(&o.world_mesh()));
    caches
        .grounds
        .insert(o.id, (o.mesh.clone(), o.transform, g.clone()));
    g
}

/// Take rafts finished in the background; the next build shows them.
fn take_rafts(app: &mut App) {
    if let Some((asked, done)) = crate::jobs::take_done(&mut app.supports.caches.raft_job) {
        let rafts = &mut app.supports.caches.rafts;
        for (key, made) in done {
            // Unless one asked for later was made meanwhile.
            if rafts.get(&key.model).is_none_or(|r| r.2 <= asked) {
                rafts.insert(key.model, (key, made, asked));
            }
        }
        // Built again (the supports from the cache) to show them.
        app.supports.built = None;
        app.ctx.request_repaint();
    }
}

fn build_all(app: &mut App, wait: bool) -> Built {
    take_rafts(app);
    let mut caches = std::mem::take(&mut app.supports.caches);
    let supports = &app.scene.supports;
    let mut meshes: Vec<Option<Arc<Mesh>>> = vec![None; supports.len()];
    let mut axes = vec![None; supports.len()];
    let mut rafts = Vec::new();
    let mut notes = Vec::new();
    let mut stale: Vec<RaftKey> = Vec::new();
    // Group by model: each model's supports are built in its frame and
    // stand on its raft.
    let mut groups: HashMap<Option<u64>, Vec<usize>> = HashMap::new();
    for (i, s) in supports.iter().enumerate() {
        groups.entry(object_of(s)).or_default().push(i);
    }
    let mut rebuilt = 0;
    let mut models: Vec<Option<u64>> = groups.keys().copied().collect();
    models.sort_unstable();
    for object in models {
        let idx = &groups[&object];
        let model = object
            .and_then(|id| app.scene.object(id))
            .filter(|o| o.visible);
        if object.is_some() && model.is_none() {
            continue;
        }
        let mut opts = build_options(app, object);
        let frame = opts.frame;
        let raft = object.map(|id| raft_for(app, id).clone());
        let group: Vec<ParametricSupport> = idx.iter().map(|&i| supports[i].clone()).collect();
        let adaptive = group
            .iter()
            .any(|s| s.settings.as_ref().is_some_and(|t| t.adaptive_base));
        if adaptive && let Some(m) = model {
            opts.ground = Some(ground_print(&mut caches, m));
        }
        let cache = caches.supports.entry(object).or_default();
        let made = cache.build(&group, &opts);
        rebuilt += cache.rebuilt();
        notes.extend(made.notes);
        for (b, &i) in made.supports.into_iter().zip(idx) {
            meshes[i] = Some(b.mesh);
            axes[i] = Some(b.axis);
        }
        let (Some(model), Some(raft)) = (model, raft.filter(|r| r.enabled)) else {
            continue;
        };
        let feet = rs_supports::plate_footprints(&group, &opts);
        if feet.is_empty() {
            continue;
        }
        let pos = app.placements.get(&model.id).map_or([0.0; 3], |p| p.pos);
        let key = RaftKey {
            model: model.id,
            name: model.name.clone(),
            settings: raft,
            mesh: model.mesh.clone(),
            transform: model.transform,
            frame: Mat4::translation(Vec3::new(pos[0], pos[1], 0.0)) * frame,
            plate: [app.printer.size_x_mm, app.printer.size_y_mm],
            feet,
        };
        let last = caches.rafts.get(&model.id);
        let made = if let Some((_, made, _)) = last.filter(|(k, _, _)| *k == key) {
            made.clone()
        } else if wait {
            let made = key.make();
            caches.asks += 1;
            caches
                .rafts
                .insert(model.id, (key, made.clone(), caches.asks));
            made
        } else {
            stale.push(key);
            // Its last shape until the new one arrives.
            match last {
                Some((_, made, _)) => made.clone(),
                None => continue,
            }
        };
        match made {
            Ok(m) => rafts.push((model.id, m)),
            Err(e) => notes.push(e),
        }
    }
    // Forget what belonged to models that are gone.
    let gone = |id: u64| app.scene.object(id).is_none();
    caches.rafts.retain(|id, _| !gone(*id));
    caches.grounds.retain(|id, _| !gone(*id));
    caches
        .supports
        .retain(|id, _| id.is_none_or(|id| !gone(id)));
    let rafts_current = stale.is_empty();
    #[cfg(test)]
    let held = caches.held;
    #[cfg(not(test))]
    let held = false;
    if !stale.is_empty() && caches.raft_job.is_none() && !held {
        // One batch at a time; what changes meanwhile goes in the next,
        // made from the scene as it is then.
        caches.asks += 1;
        let asked = caches.asks;
        caches.raft_job = Some(Job::spawn("Making the raft", &app.ctx, move |_| {
            let made = stale
                .into_iter()
                .map(|k| {
                    let made = k.make();
                    (k, made)
                })
                .collect();
            (asked, made)
        }));
    }
    // Supports reaching a little past the plate's edge, cut back to it.
    let plate = [app.printer.size_x_mm, app.printer.size_y_mm];
    let mut trims = HashMap::with_capacity(meshes.len());
    let mut trimmed = (0, 0.0f64);
    for (m, axis) in meshes.iter_mut().zip(&axes) {
        let (Some(mesh), Some(axis)) = (m.as_mut(), axis) else {
            continue;
        };
        let key = Arc::as_ptr(mesh) as usize;
        let entry = match caches.trims.remove(&key) {
            Some(e) if Arc::ptr_eq(&e.0, mesh) && e.1 == plate => e,
            _ => {
                let cut = trim_to_plate(mesh, axis, plate).map(|(m, by)| (Arc::new(m), by));
                (mesh.clone(), plate, cut)
            }
        };
        if let Some((cut, by)) = &entry.2 {
            *mesh = cut.clone();
            trimmed = (trimmed.0 + 1, trimmed.1.max(*by));
        }
        trims.insert(key, entry);
    }
    caches.trims = trims;
    caches.rebuilt = rebuilt;
    app.supports.caches = caches;
    Built {
        version: app.version,
        supports: meshes.into_iter().map(|m| m.unwrap_or_default()).collect(),
        axes,
        rafts,
        rafts_current,
        notes,
        trimmed,
    }
}

/// `mesh`, a support built along `axis`, cut back to a `plate`-sized
/// plate's edge, with how far it reached past it (mm), when it reaches
/// past it by more than [`crate::edit::OUTSIDE_EPS_MM`] and no more than
/// its shaft is thick, its tip and its foot on the plate: a support
/// holding a model right at the plate's edge, whose own thickness stands
/// out (the printer cannot light past its screen anyway). Anything further
/// out stays as it is, and the plate is not sliced.
pub(crate) fn trim_to_plate(
    mesh: &Mesh,
    axis: &rs_supports::SupportAxis,
    plate: [f64; 2],
) -> Option<(Mesh, f64)> {
    let (hx, hy) = (plate[0] / 2.0, plate[1] / 2.0);
    let b = mesh.bounds();
    if b.is_empty() {
        return None;
    }
    let by = (b.max.x - hx)
        .max(-hx - b.min.x)
        .max(b.max.y - hy)
        .max(-hy - b.min.y);
    let on = |p: Vec3| p.x.abs() <= hx && p.y.abs() <= hy;
    let thick = axis.shaft_diameter_top.max(axis.shaft_diameter_bottom);
    if by <= crate::edit::OUTSIDE_EPS_MM || by > thick || !on(axis.tip) || !on(axis.base) {
        return None;
    }
    Some((on_plate(mesh.clone(), plate), by))
}

/// The supports cut back to the plate's edge, in words; `None` when none
/// are. The problems card and agents say it so.
pub fn trimmed_note(app: &mut App) -> Option<String> {
    let (n, by) = shown(app).trimmed;
    (n > 0).then(|| {
        crate::i18n::trf(
            "{} support(s) at the plate's edge are trimmed by up to {} mm",
            &[&n, &format!("{by:.1}")],
        )
    })
}

/// How the supports of `object` are built: facets turned with the model's
/// rotation about Z, plate bases replaced by its raft.
pub(crate) fn build_options(app: &App, object: Option<u64>) -> BuildOptions {
    options_in(&app.scene, &app.placements, &app.supports.raft, object)
}

/// How the supports of `object` on a plate are built: [`build_options`]
/// for any plate, its rafts and placements given, `default_raft` under a
/// model with no raft of its own.
fn options_in(
    scene: &rs_scene::Scene,
    placements: &HashMap<u64, crate::app::Placement>,
    default_raft: &FoundationSettings,
    object: Option<u64>,
) -> BuildOptions {
    let rot_z = object
        .and_then(|id| placements.get(&id))
        .map_or(0.0, |p| p.rot[2]);
    let raft = object.map(|id| scene.rafts.get(&id).unwrap_or(default_raft));
    BuildOptions {
        frame: Mat4::rotation(Vec3::Z, rot_z.to_radians()),
        raft: raft.and_then(RaftBase::from_foundation),
        fallback: SupportPreset::Medium.settings(),
        ground: None,
    }
}

/// The supports and the rafts of a plate that is not the live one, each
/// merged into one mesh (`None` for none), to draw it dimmed beside the
/// live plate. Built from nothing, as the live plate's would be: run it in
/// the background.
pub(crate) fn plate_look(
    scene: &rs_scene::Scene,
    placements: &HashMap<u64, crate::app::Placement>,
    default_raft: &FoundationSettings,
    plate: [f64; 2],
) -> [Option<Arc<Mesh>>; 2] {
    let mut groups: std::collections::BTreeMap<Option<u64>, Vec<ParametricSupport>> =
        std::collections::BTreeMap::new();
    for s in &scene.supports {
        groups.entry(object_of(s)).or_default().push(s.clone());
    }
    let mut supports = Mesh::default();
    let mut rafts = Mesh::default();
    for (object, group) in groups {
        let model = object.and_then(|id| scene.object(id)).filter(|o| o.visible);
        if object.is_some() && model.is_none() {
            continue;
        }
        let mut opts = options_in(scene, placements, default_raft, object);
        let adaptive = group
            .iter()
            .any(|s| s.settings.as_ref().is_some_and(|t| t.adaptive_base));
        if adaptive && let Some(m) = model {
            opts.ground = Some(Arc::new(rs_supports::GroundPrint::new(&m.world_mesh())));
        }
        let made = rs_supports::BuildCache::default().build(&group, &opts);
        for b in &made.supports {
            supports.append(&b.mesh);
        }
        let raft = object.map(|id| scene.rafts.get(&id).unwrap_or(default_raft));
        let (Some(model), Some(raft)) = (model, raft.filter(|r| r.enabled)) else {
            continue;
        };
        let feet = rs_supports::plate_footprints(&group, &opts);
        if feet.is_empty() {
            continue;
        }
        let pos = placements.get(&model.id).map_or([0.0; 3], |p| p.pos);
        let key = RaftKey {
            model: model.id,
            name: model.name.clone(),
            settings: raft.clone(),
            mesh: model.mesh.clone(),
            transform: model.transform,
            frame: Mat4::translation(Vec3::new(pos[0], pos[1], 0.0)) * opts.frame,
            plate,
            feet,
        };
        if let Ok(m) = key.make() {
            rafts.append(&m);
        }
    }
    [supports, rafts].map(|m| (!m.triangles.is_empty()).then(|| Arc::new(m)))
}

/// Supports drawn together as one mesh, so thousands of supports take a
/// few dozen draws (the 3-D view has room for a few thousand).
pub const GROUP: usize = 64;

/// One merged group: the support meshes it holds (each support's place in
/// the group, `None` for one not in it) and them merged as one.
struct Group {
    members: Vec<Option<Arc<Mesh>>>,
    mesh: Arc<Mesh>,
}

fn same_members(a: &[Option<Arc<Mesh>>], b: &[Option<Arc<Mesh>>]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (x, y) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        })
}

/// The supports with `plain[i]` set (drawn in the plain colour), merged in
/// groups of [`GROUP`] by place in the list. A group is merged again (and
/// sent to the graphics card again) only when one of its own supports was
/// rebuilt or turns plain or not: changing one support, or hovering or
/// selecting one, redoes one small group.
pub fn plain_groups(app: &mut App, plain: &[bool]) -> Vec<Arc<Mesh>> {
    let meshes = shown(app).supports.clone();
    let n = meshes.len().div_ceil(GROUP);
    let groups = &mut app.supports.groups;
    groups.truncate(n);
    let mut out = Vec::new();
    for g in 0..n {
        let range = g * GROUP..((g + 1) * GROUP).min(meshes.len());
        let members: Vec<Option<Arc<Mesh>>> = range
            .map(|i| {
                plain
                    .get(i)
                    .copied()
                    .unwrap_or(false)
                    .then(|| meshes[i].clone())
            })
            .collect();
        let fresh = groups
            .get(g)
            .is_some_and(|x| same_members(&x.members, &members));
        if !fresh {
            let mut mesh = Mesh::default();
            for m in members.iter().flatten() {
                mesh.append(m);
            }
            let group = Group {
                members,
                mesh: Arc::new(mesh),
            };
            if g < groups.len() {
                groups[g] = group;
            } else {
                groups.push(group);
            }
        }
        let mesh = &groups[g].mesh;
        if !mesh.triangles.is_empty() {
            out.push(mesh.clone());
        }
    }
    out
}

/// `raft` cut back to the plate (`size`, centred on the origin): the raft
/// round feet near the plate's edge would otherwise reach past it (and a
/// support, see [`trim_to_plate`]). Kept a micrometre inside, so rounding
/// never puts it over.
fn on_plate(mut raft: Mesh, size: [f64; 2]) -> Mesh {
    let inside = |half: f64| (half - 0.001) as f32;
    let (x, y) = (inside(size[0] / 2.0), inside(size[1] / 2.0));
    for p in &mut raft.positions {
        p[0] = p[0].clamp(-x, x);
        p[1] = p[1].clamp(-y, y);
    }
    raft
}

/// Support and raft meshes to slice and export.
pub fn slice_meshes(app: &mut App) -> Vec<Arc<Mesh>> {
    let b = built(app);
    b.supports
        .iter()
        .chain(b.rafts.iter().map(|(_, m)| m))
        .filter(|m| !m.triangles.is_empty())
        .cloned()
        .collect()
}

// ----- following models --------------------------------------------------------

/// `delta` is a rotation about Z plus a translation: supports can follow it
/// rigidly (plate bases slide, they stay on the plate).
fn is_plate_motion(delta: &Mat4) -> bool {
    let m = &delta.0;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    near(m[2][2], 1.0)
        && near(m[2][0], 0.0)
        && near(m[2][1], 0.0)
        && near(m[0][2], 0.0)
        && near(m[1][2], 0.0)
        && near(m[0][0] * m[1][1] - m[0][1] * m[1][0], 1.0)
}

fn apply(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    let v = m.transform_point(Vec3::new(p[0], p[1], p[2]));
    [v.x, v.y, v.z]
}

fn apply_normal(m: &Mat4, n: [f64; 3]) -> [f64; 3] {
    let Some(inv) = m.inverse_affine() else {
        return n;
    };
    let i = &inv.0;
    let v = Vec3::new(
        i[0][0] * n[0] + i[1][0] * n[1] + i[2][0] * n[2],
        i[0][1] * n[0] + i[1][1] * n[1] + i[2][1] * n[2],
        i[0][2] * n[0] + i[1][2] * n[1] + i[2][2] * n[2],
    )
    .normalized();
    [v.x, v.y, v.z]
}

/// Move the supports of `object` from its old transform to its new one.
/// Other models' supports standing on it are routed again where it now is
/// ([`reshaped`]).
pub fn follow(app: &mut App, object: u64, old: &Mat4, new: &Mat4) {
    let key = obj_key(object);
    let mine = app
        .scene
        .supports
        .iter_mut()
        .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()));
    let refit = follow_supports(mine, object, old, new);
    refit_later(app, object, refit);
    reshaped(app, object);
}

/// Model `object` moved, changed shape or is gone: other models' supports
/// standing on it are routed again from their tips ([`reseat`]), as those
/// models did not move, to where it now is or whatever is under them.
pub fn reshaped(app: &mut App, object: u64) {
    let leaning = standing_on(app, object);
    app.supports.reseat.extend(leaning);
}

/// The other models with supports standing on model `object`.
fn standing_on(app: &App, object: u64) -> HashSet<u64> {
    let key = obj_key(object);
    app.scene
        .supports
        .iter()
        .filter(|s| s.base_on_model && s.object_id_base.as_deref() == Some(key.as_str()))
        .filter_map(object_of)
        .filter(|&id| id != object)
        .collect()
}

/// What supports that followed a model could not follow rigidly.
#[derive(Default)]
struct Refit {
    /// Some stand on another model, or the model was not just slid or
    /// turned on the plate: route them again ([`reseat`]).
    reseat: bool,
    /// Tilted, scaled or lifted: its automatic supports are placed afresh.
    redo_auto: bool,
}

/// Move `supports`, all on model `object`, from its old transform to its
/// new one.
fn follow_supports<'a>(
    supports: impl Iterator<Item = &'a mut ParametricSupport>,
    object: u64,
    old: &Mat4,
    new: &Mat4,
) -> Refit {
    let Some(inv) = old.inverse_affine() else {
        return Refit::default();
    };
    let delta = *new * inv;
    let key = obj_key(object);
    let rigid = is_plate_motion(&delta);
    let mut needs_reseat = !rigid;
    for s in supports {
        s.tip = apply(&delta, s.tip);
        s.tip_normal = apply_normal(&delta, s.tip_normal);
        if s.base_on_model {
            if s.object_id_base.as_deref() == Some(&key) {
                s.base = apply(&delta, s.base);
                s.base_normal = apply_normal(&delta, s.base_normal);
            } else {
                // Standing on another model, which did not move.
                needs_reseat = true;
            }
        } else {
            let b = apply(&delta, [s.base[0], s.base[1], 0.0]);
            s.base = [b[0], b[1], s.base[2]];
            s.base_normal = apply_normal(&delta, s.base_normal);
        }
    }
    Refit {
        reseat: needs_reseat,
        redo_auto: !rigid,
    }
}

/// Queue the re-seating [`poll`] does once the pointer is up.
fn refit_later(app: &mut App, object: u64, refit: Refit) {
    if refit.reseat {
        app.supports.reseat.insert(object);
    }
    // Turned, scaled or lifted: its automatic supports are placed afresh
    // (if it has any; `reseat` sees to that).
    if refit.redo_auto {
        app.supports.redo_auto.insert(object);
    }
}

/// Give model `to` copies of `supports` (which held up a model with
/// transform `from_t`), moved to its transform `to_t`: branches and braces
/// too, linked to the copies of the supports they stand on. One whose
/// parent is not among `supports` is left out (and so are any standing on
/// it).
pub fn paste(app: &mut App, supports: &[ParametricSupport], to: u64, from_t: &Mat4, to_t: &Mat4) {
    let Some(inv) = from_t.inverse_affine() else {
        return;
    };
    let delta = *to_t * inv;
    // Keep only those whose parents are kept, until none drops out.
    let mut kept: Vec<&ParametricSupport> = supports.iter().collect();
    loop {
        let ids: HashSet<&str> = kept.iter().map(|s| s.id.as_str()).collect();
        let has = |p: &Option<String>| p.as_deref().is_none_or(|p| ids.contains(p));
        let before = kept.len();
        kept.retain(|s| has(&s.parent_tip_id) && has(&s.parent_base_id));
        if kept.len() == before {
            break;
        }
    }
    let mut new_ids: HashMap<String, String> = HashMap::new();
    let mut copies: Vec<ParametricSupport> = Vec::with_capacity(kept.len());
    for old in kept {
        let mut s = old.clone();
        // Ids count up: each is new to the plate and to the other copies.
        s.id = app.supports.new_id(&app.scene.supports);
        new_ids.insert(old.id.clone(), s.id.clone());
        copies.push(s);
    }
    for s in &mut copies {
        let relink = |p: &mut Option<String>| {
            if let Some(id) = p.as_mut()
                && let Some(new) = new_ids.get(id.as_str())
            {
                *id = new.clone();
            }
        };
        relink(&mut s.parent_tip_id);
        relink(&mut s.parent_base_id);
        s.object_id_tip = Some(obj_key(to));
        s.tip = apply(&delta, s.tip);
        s.tip_normal = apply_normal(&delta, s.tip_normal);
        if s.base_on_model {
            s.object_id_base = Some(obj_key(to));
            s.base = apply(&delta, s.base);
            s.base_normal = apply_normal(&delta, s.base_normal);
        } else {
            let b = apply(&delta, [s.base[0], s.base[1], 0.0]);
            s.base = [b[0], b[1], s.base[2]];
        }
    }
    app.scene.supports.extend(copies);
    app.supports.reseat.insert(to);
}

/// Drop the supports of a deleted model.
pub fn forget(app: &mut App, object: u64) {
    reshaped(app, object);
    let key = obj_key(object);
    app.scene
        .supports
        .retain(|s| s.object_id_tip.as_deref() != Some(&key));
    app.scene.rafts.remove(&object);
}

/// Re-seat supports after tilting, scaling or lifting changes, once the
/// pointer is up (not on every frame of a drag).
pub fn poll(app: &mut App, ctx: &egui::Context) {
    // Rafts made in the background, and the next ones started.
    take_rafts(app);
    if !app.scene.supports.is_empty() && !rafts_ready(app) {
        shown(app);
    }
    crate::support_filters::keep_checked(app, ctx);
    // Second half of "orient and support": the orientation has landed.
    if app.work_job.is_none()
        && let Some(id) = app.orient.then_support.take()
    {
        // Turning may have swung it past the plate's edge: bring it back
        // first, or its supports would stand off the plate.
        crate::edit::pull_onto_plate(app, id);
        start_auto(app, ctx, &[id]);
        // Its supports are being placed afresh already.
        app.supports.reseat.remove(&id);
        app.supports.redo_auto.remove(&id);
    }
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    if !app.supports.reseat.is_empty() {
        let objects: Vec<u64> = app.supports.reseat.drain().collect();
        let mut removed = 0;
        for object in objects {
            removed += reseat(app, object);
        }
        if removed > 0 {
            app.message = Some((
                crate::i18n::trf("{} support(s) no longer fit and were removed", &[&removed]),
                true,
            ));
        }
        app.changed();
    }
    if app.work_job.is_none() && !app.supports.redo_auto.is_empty() {
        let objects: Vec<u64> = app
            .supports
            .redo_auto
            .drain()
            .filter(|&id| app.scene.object(id).is_some())
            .collect();
        // The edit that queued them took the undo step.
        place_auto(app, ctx, &objects, true);
    }
}

/// Place the supports of `object` again after its shape on the plate
/// changed, or after they were copied onto it. When it was turned, scaled
/// or lifted (queued in `redo_auto` by [`follow`]), its automatic supports
/// are taken off and placed afresh by the automatic rules, since the turn
/// moves the overhangs they were placed for. Each other support that
/// stands alone stays as it is where it still stands (on the plate, or on
/// a model still under its foot, clear of every model); else it is routed
/// afresh from its tip by the click rules ([`route`]), keeping its id and
/// shape, unless its tip now sits on a surface facing up. A branch goes
/// back onto its parent, and a brace between two supports onto theirs at
/// the same heights, or, where a support was routed again and its shaft
/// no longer reaches there, as near as both shafts allow. Supports that no
/// longer fit (a brace with no place on both shafts clear of the model,
/// one whose parent went) are removed. Returns how many were (not counting
/// automatic ones placed afresh).
fn reseat(app: &mut App, object: u64) -> usize {
    let (mesh, bvh) = ground(app);
    let key = obj_key(object);
    let global = app.supports.settings.clone();
    let mine = |s: &ParametricSupport| s.object_id_tip.as_deref() == Some(key.as_str());
    let keep_own = |fresh: ParametricSupport, old: &ParametricSupport| ParametricSupport {
        id: old.id.clone(),
        kind: old.kind,
        in_fill: old.in_fill,
        auto: old.auto,
        extra: old.extra.clone(),
        ..fresh
    };
    let mut gone: HashSet<String> = HashSet::new();
    // Turned, scaled or lifted: every support of it is placed again.
    let turned = app.supports.redo_auto.contains(&object);
    if turned {
        if app.scene.supports.iter().any(|s| mine(s) && s.auto) {
            app.scene.supports.retain(|s| !(mine(s) && s.auto));
        } else {
            // Placed by hand alone: no automatic run for it.
            app.supports.redo_auto.remove(&object);
        }
    }
    // Free-standing supports first: branches and braces hang off them.
    for i in 0..app.scene.supports.len() {
        let s = app.scene.supports[i].clone();
        if !mine(&s) || s.parent_tip_id.is_some() || s.parent_base_id.is_some() {
            continue;
        }
        let tip = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
        let faces_up = bvh
            .closest_point(tip, 0.1)
            .is_some_and(|h| mesh.face_normal(h.triangle as usize).z > FACES_UP);
        if faces_up {
            gone.insert(s.id.clone());
            continue;
        }
        // Still standing where it was: kept as it is, with the braces and
        // branches on it.
        if !turned && still_stands(app, &s, &bvh) {
            continue;
        }
        let settings = s.settings.clone().unwrap_or_else(|| global.clone());
        match route(app, object, s.tip, s.tip_normal, settings) {
            Ok(r) => app.scene.supports[i] = keep_own(r.support, &s),
            Err(_) => {
                gone.insert(s.id.clone());
            }
        }
    }
    let parent = |app: &App, gone: &HashSet<String>, id: &Option<String>| {
        id.as_ref()
            .filter(|id| !gone.contains(*id))
            .and_then(|id| app.scene.supports.iter().find(|p| &p.id == id))
            .cloned()
    };
    for i in 0..app.scene.supports.len() {
        let s = app.scene.supports[i].clone();
        if !mine(&s) {
            continue;
        }
        let settings = s.settings.clone().unwrap_or_else(|| global.clone());
        match (&s.parent_tip_id, &s.parent_base_id) {
            // A branch: back onto its parent, else routed on its own.
            (None, Some(_)) => {
                let on_parent = parent(app, &gone, &s.parent_base_id).and_then(|p| {
                    rs_supports::support_on_support(
                        s.tip,
                        s.tip_normal,
                        Some(key.clone()),
                        settings.clone(),
                        &p,
                        &build_options(app, object_of(&p)),
                    )
                    // Clear of the model in its new pose.
                    .filter(|b| rs_supports::support_fits(b, &bvh, None))
                });
                let placed = match on_parent {
                    Some(p) => Some(p),
                    None => route(app, object, s.tip, s.tip_normal, settings)
                        .ok()
                        .map(|r| r.support),
                };
                match placed {
                    Some(fresh) => app.scene.supports[i] = keep_own(fresh, &s),
                    None => {
                        gone.insert(s.id.clone());
                    }
                }
            }
            // A brace: its ends onto its parents' shafts at the same
            // heights, if they still reach them and it misses the model.
            (Some(_), Some(_)) => {
                let ends =
                    parent(app, &gone, &s.parent_tip_id).zip(parent(app, &gone, &s.parent_base_id));
                let moved = ends.and_then(|(top, bottom)| {
                    let axis = |p: &ParametricSupport| {
                        rs_supports::support_axis(p, &build_options(app, object_of(p)))
                    };
                    let (top, bottom) = (axis(&top), axis(&bottom));
                    brace_heights(&top, &bottom, s.tip[2], s.base[2])
                        .into_iter()
                        .find_map(|(zt, zb)| {
                            let (t, b) = (top.point_at_z(zt)?, bottom.point_at_z(zb)?);
                            let brace = ParametricSupport {
                                tip: [t.x, t.y, t.z],
                                base: [b.x, b.y, b.z],
                                ..s.clone()
                            };
                            rs_supports::support_fits(&brace, &bvh, None).then_some(brace)
                        })
                });
                match moved {
                    Some(brace) => app.scene.supports[i] = brace,
                    None => {
                        gone.insert(s.id.clone());
                    }
                }
            }
            _ => {}
        }
    }
    let before = app.scene.supports.len();
    app.scene.supports.retain(|s| !gone.contains(&s.id));
    before - app.scene.supports.len()
}

/// Whether support `s` still stands where it is: its foot on the plate, or
/// on the surface of a model that is still there with air just off it, and
/// none of it inside a model (the models' `bvh`).
fn still_stands(app: &App, s: &ParametricSupport, bvh: &Bvh) -> bool {
    let foot = if s.base_on_model {
        let base = Vec3::new(s.base[0], s.base[1], s.base[2]);
        let out = Vec3::new(s.base_normal[0], s.base_normal[1], s.base_normal[2]);
        let mut hits = Vec::new();
        s.object_id_base
            .as_deref()
            .and_then(|k| k.parse::<u64>().ok())
            .is_some_and(|id| app.scene.object(id).is_some())
            && bvh.closest_point(base, 0.05).is_some()
            && !bvh.contains(base + out.normalized() * 0.3, &mut hits)
    } else {
        s.base[2].abs() < 1e-6
    };
    foot && rs_supports::support_fits(s, bvh, None)
}

/// Heights for a brace's two ends on the supports it joins: where they
/// were, then, should a support have been routed again so its shaft no
/// longer reaches there, as near as both shafts now allow with the same
/// rise between its ends.
fn brace_heights(
    top: &rs_supports::SupportAxis,
    bottom: &rs_supports::SupportAxis,
    zt: f64,
    zb: f64,
) -> Vec<(f64, f64)> {
    let shaft = |a: &rs_supports::SupportAxis| {
        let (lo, hi) = (a.base_join.z, a.tip_join.z);
        (lo.min(hi), lo.max(hi))
    };
    let ((t0, t1), (b0, b1)) = (shaft(top), shaft(bottom));
    let rise = zb - zt;
    let (lo, hi) = (t0.max(b0 - rise), t1.min(b1 - rise));
    let mut heights = vec![(zt, zb)];
    if lo <= hi {
        let z = zt.clamp(lo, hi);
        if (z - zt).abs() > 1e-9 {
            heights.push((z, z + rise));
        }
    }
    heights
}

// ----- editing ---------------------------------------------------------------------

/// A support for a click at `tip` on model `object`'s surface (normal
/// `normal`), routed by the click rules among every model on the plate,
/// with `settings`; a foot on a model is owned by the model it stands on,
/// so it stays there when the clicked one moves. The id is empty.
pub(crate) fn route(
    app: &mut App,
    object: u64,
    tip: [f64; 3],
    normal: [f64; 3],
    settings: rs_scene::SupportSettings,
) -> Result<rs_supports::Routed, rs_supports::RouteRefusal> {
    let (mesh, bvh) = ground(app);
    let mut r = rs_supports::route_support(
        tip,
        normal,
        Some(obj_key(object)),
        settings,
        &mesh,
        &bvh,
        &rs_supports::RouteConfig::default(),
    )?;
    own_bases(
        std::slice::from_mut(&mut r.support),
        &bvh,
        &ground_owners(app),
    );
    Ok(r)
}

/// Add a support at a clicked point on a model, routed by the rules for a
/// click: the tip leans no more than 60° from down,
/// the shaft drops to the plate or bends around the model to reach it, and
/// it stands on the model only when the plate is out of reach. Nothing is
/// added (and the undo history is untouched) when no support fits there.
pub fn add_at(
    app: &mut App,
    object: u64,
    point: Vec3,
    normal: Vec3,
) -> Result<rs_supports::Route, rs_supports::RouteRefusal> {
    if app
        .scene
        .object(object)
        .is_none_or(|o| o.kind != ObjectKind::Model)
    {
        return Err(rs_supports::RouteRefusal::NoRoom);
    }
    let settings = app.supports.settings.clone();
    let routed = route(
        app,
        object,
        [point.x, point.y, point.z],
        [normal.x, normal.y, normal.z],
        settings,
    )?;
    app.checkpoint();
    let mut s = routed.support;
    s.id = app.supports.new_id(&app.scene.supports);
    mark_cavity(app, std::slice::from_mut(&mut s));
    app.scene.supports.push(s);
    app.changed();
    Ok(routed.route)
}

/// Index of the support under a world ray, with its distance.
pub fn pick(app: &mut App, origin: Vec3, dir: Vec3) -> Option<(usize, f64)> {
    let spans = app.visible_spans(origin, dir);
    if spans.is_empty() {
        return None;
    }
    let hidden: Vec<bool> = app
        .scene
        .supports
        .iter()
        .map(|s| crate::support_filters::hidden(app, s))
        .collect();
    let b = shown(app);
    // The nearest visible part of the ray with a support in it.
    spans.into_iter().find_map(|(t0, t1)| {
        let start = origin + dir * t0;
        let mut best: Option<(usize, f64)> = None;
        for (i, m) in b.supports.iter().enumerate() {
            if m.triangles.is_empty() || hidden.get(i).copied().unwrap_or(false) {
                continue;
            }
            // Cheap reject on the bounding box before building a hierarchy.
            let bb = m.bounds();
            if !ray_hits_box(start, dir, bb.min, bb.max) {
                continue;
            }
            if let Some(hit) = Bvh::build(m).ray_cast(start, dir, t1 - t0)
                && best.is_none_or(|(_, t)| hit.t + t0 < t)
            {
                best = Some((i, hit.t + t0));
            }
        }
        best
    })
}

fn ray_hits_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3) -> bool {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for a in 0..3 {
        if d[a].abs() < 1e-12 {
            if o[a] < lo[a] || o[a] > hi[a] {
                return false;
            }
            continue;
        }
        let (mut n, mut f) = ((lo[a] - o[a]) / d[a], (hi[a] - o[a]) / d[a]);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// Add to `gone` every support that stands on one in it, however far up.
pub(crate) fn with_dependents(supports: &[ParametricSupport], gone: &mut HashSet<String>) {
    loop {
        let more: Vec<String> = supports
            .iter()
            .filter(|s| !gone.contains(&s.id))
            .filter(|s| {
                s.parent_tip_id.as_ref().is_some_and(|p| gone.contains(p))
                    || s.parent_base_id.as_ref().is_some_and(|p| gone.contains(p))
            })
            .map(|s| s.id.clone())
            .collect();
        if more.is_empty() {
            return;
        }
        gone.extend(more);
    }
}

/// Add to `gone` every support stacked exactly on one in it (same tip,
/// same base): on screen they are one support, so removing it removes
/// them all.
pub(crate) fn with_stacked(supports: &[ParametricSupport], gone: &mut HashSet<String>) {
    let stack = rs_supports::Stack::of(
        &supports
            .iter()
            .filter(|s| gone.contains(&s.id))
            .cloned()
            .collect::<Vec<_>>(),
    );
    let more: Vec<String> = supports
        .iter()
        .filter(|s| !gone.contains(&s.id) && stack.under(s).is_some())
        .map(|s| s.id.clone())
        .collect();
    gone.extend(more);
}

/// Remove a support, any copies stacked on it and everything that stands
/// on them.
pub fn remove(app: &mut App, index: usize) {
    let Some(id) = app.scene.supports.get(index).map(|s| s.id.clone()) else {
        return;
    };
    app.checkpoint();
    let mut gone: HashSet<String> = HashSet::from([id]);
    with_stacked(&app.scene.supports, &mut gone);
    with_dependents(&app.scene.supports, &mut gone);
    app.scene.supports.retain(|s| !gone.contains(&s.id));
    app.supports.hovered = None;
    app.changed();
}

// ----- shape settings, live --------------------------------------------------

/// One change made in the Support type section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ShapeEdit {
    /// A shape field set to a value (clamped to each support's own range,
    /// the settings it limits following it down).
    Field(ShapeField, f64),
    AdaptiveBase(bool),
}

/// Apply `edits` to `target`; the rest of `target` stays (a heavy support
/// given a new tip length stays heavy). Returns the limit that stopped a
/// value short of the one asked for, if any.
fn carry(target: &mut SupportSettings, edits: &[ShapeEdit]) -> Option<Bound> {
    let mut stopped = None;
    for e in edits {
        match *e {
            ShapeEdit::Field(f, v) => {
                let by = f.limits(target).max_by;
                if let Some(set) = f.set(target, v)
                    && set < v - 1e-9
                {
                    stopped = Some(by);
                }
            }
            ShapeEdit::AdaptiveBase(on) => target.adaptive_base = on,
        }
    }
    stopped
}

/// The shape support `s` is built with (one without its own takes the
/// builder's fallback).
fn shape_of(s: &ParametricSupport) -> SupportSettings {
    s.settings
        .clone()
        .unwrap_or_else(|| SupportPreset::Medium.settings())
}

/// Which supports a change in the Support type section goes to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reach {
    /// The selected supports.
    Selected,
    /// Every support on these models (the selected ones).
    Models(HashSet<u64>),
    /// Every support on the plate (nothing selected).
    Plate,
}

/// Where a shape change goes now: the selected supports, else every
/// support on the selected models, else every support on the plate.
pub(crate) fn reach(app: &App) -> Reach {
    if !app.supports.edit.selected.is_empty() {
        return Reach::Selected;
    }
    let models: HashSet<u64> = app
        .selected
        .iter()
        .chain(&app.extra_selected)
        .copied()
        .filter(|id| {
            app.scene
                .object(*id)
                .is_some_and(|o| o.kind == ObjectKind::Model)
        })
        .collect();
    if models.is_empty() {
        Reach::Plate
    } else {
        Reach::Models(models)
    }
}

/// The edits that turn the shown fields of `old` into those of `new`.
fn edits_between(old: &SupportSettings, new: &SupportSettings) -> Vec<ShapeEdit> {
    let mut edits: Vec<ShapeEdit> = ShapeField::ALL
        .into_iter()
        .filter_map(|f| {
            let v = f.get(new)?;
            (f.get(old) != Some(v)).then_some(ShapeEdit::Field(f, v))
        })
        .collect();
    if old.adaptive_base != new.adaptive_base {
        edits.push(ShapeEdit::AdaptiveBase(new.adaptive_base));
    }
    edits
}

/// Carry `edits` from the Support type section onto the supports they
/// reach (see [`reach`]), field by field, each support kept to its own
/// limits; the rest of each support's shape stays. Returns
/// how many changed.
pub(crate) fn carry_to_supports(app: &mut App, edits: &[ShapeEdit]) -> usize {
    if edits.is_empty() {
        return 0;
    }
    let reach = reach(app);
    let sel = &app.supports.edit.selected;
    let mut n = 0;
    let mut stopped = (0, None);
    for s in &mut app.scene.supports {
        let reached = match &reach {
            Reach::Selected => sel.contains(&s.id),
            Reach::Models(m) => object_of(s).is_some_and(|o| m.contains(&o)),
            Reach::Plate => true,
        };
        if !reached {
            continue;
        }
        let mut shape = shape_of(s);
        if let Some(by) = carry(&mut shape, edits) {
            stopped = (stopped.0 + 1, Some(by));
        }
        if s.settings.as_ref() != Some(&shape) {
            s.settings = Some(shape);
            if reach == Reach::Selected {
                // Changed by hand: a later automatic run keeps it.
                s.auto = false;
            }
            n += 1;
        }
    }
    if let (k, Some(by)) = stopped {
        // Each support is kept to its limits; say why some stopped lower.
        use crate::i18n::trf;
        let text = match by {
            Bound::Shaft => trf("{} support(s) stopped at their own shaft diameter", &[&k]),
            Bound::Base => trf("{} support(s) stopped at their own base diameter", &[&k]),
            Bound::Fixed => trf("{} support(s) stopped at their limit", &[&k]),
        };
        app.message = Some((text, false));
    }
    if n > 0 {
        app.changed();
    }
    n
}

/// How long models stay see-through after Contact depth is edited, so the
/// tips inside them show.
const PEEK: std::time::Duration = std::time::Duration::from_millis(1500);

/// Models are drawn see-through for a moment while Contact depth is
/// edited: the part of each tip inside the model shows.
pub fn peeking(app: &App) -> bool {
    app.supports.peek_until.is_some_and(|t| Instant::now() < t)
}

/// Pick support type `p` in the Support type section. With supports
/// selected they get it; else the fields show its values (as last edited)
/// and nothing on the plate changes, except that picking the type already
/// picked puts back its built-in values, on the supports the fields reach
/// too (the values that differ, field by field).
fn pick_type(app: &mut App, p: SupportPreset) {
    let slot = |p: SupportPreset| SupportPreset::ALL.iter().position(|&q| q == p).unwrap_or(1);
    let old = app.supports.settings.clone();
    let again = app.supports.preset == p;
    app.supports.remembered[slot(app.supports.preset)] = Some(old.clone());
    let new = if again {
        p.settings()
    } else {
        app.supports.remembered[slot(p)]
            .clone()
            .unwrap_or_else(|| p.settings())
    };
    app.supports.preset = p;
    app.supports.preset_in_use = Some(p.name().to_string());
    app.supports.settings = new.clone();
    app.supports.auto = AutoUi::for_preset(p);
    if !app.supports.edit.selected.is_empty() {
        crate::support_tools::reshape(app, crate::support_tools::Reshape::Restyle(None));
    } else if again {
        let edits = edits_between(&old, &new);
        app.one_step(|app| carry_to_supports(app, &edits) > 0);
    }
}

/// A shape field: whether it changed; `active` is set while it is being
/// dragged or typed in.
/// The hover card explaining the setting labelled `label`, if it has one.
fn topic(label: &str) -> Option<crate::explain::Topic> {
    use crate::explain::{Topic as T, Words as W};
    Some(match label {
        "Contact diameter" => T::ContactDiameter,
        "Tip length" => T::TipLength,
        "Contact depth" => T::ContactDepth,
        "Break point" => T::BreakPoint,
        "Foot break point" => T::FootBreakPoint,
        "Shaft diameter" => T::ShaftDiameter,
        "Base diameter" => T::BaseDiameter,
        "Spacing" => T::Spacing,
        "Support overhangs flatter than" => T::OverhangAngle,
        "Plate grid spacing" => T::GridSpacing,
        label => T::Words(match label {
            "Keep tips needed above" => W::KeepTipsNeededAbove,
            "Brace supports taller than" => {
                return Some(crate::explain::Topic::BraceSupportsTallerThan);
            }
            "Lean at most" => return Some(crate::explain::Topic::LeanAtMost),
            "Medium islands from" => W::MediumIslandsFrom,
            "Large islands from" => W::LargeIslandsFrom,
            "Medium overhangs from" => W::MediumOverhangsFrom,
            "Large overhangs from" => W::LargeOverhangsFrom,
            "Weighed within" => W::WeighedWithin,
            "Weighing at least" => W::WeighingAtLeast,
            "Extra tip spacing" => return Some(crate::explain::Topic::ExtraTipSpacing),
            "Extra tips on undersides up to" => W::ExtraTipsUpTo,
            "Steadying spacing" => return Some(crate::explain::Topic::SteadyingSpacing),
            "On patches from" => W::OnPatchesFrom,
            "Steadying undersides up to" => W::SteadyingUpTo,
            "Island tip spacing" => return Some(crate::explain::Topic::IslandTipSpacing),
            "Skip islands smaller than" => {
                return Some(crate::explain::Topic::SkipIslandsSmallerThan);
            }
            "Room needed below" => W::RoomNeededBelow,
            "Detection step" => W::DetectionStep,
            "Branch reach" => return Some(crate::explain::Topic::BranchReach),
            "Branches per support" => return Some(crate::explain::Topic::BranchesPerSupport),
            "Hold surfaces flatter than" => W::HoldSurfacesFlatterThan,
            _ => return None,
        }),
    })
}

/// The hover card explaining the raft setting labelled `label`.
fn raft_topic(label: &str) -> Option<crate::explain::Topic> {
    use crate::explain::Topic as T;
    Some(match label {
        "Thickness" => T::RaftThickness,
        "Edge flare" => T::RaftFlare,
        "Grow outline" => T::RaftGrow,
        "Width" => T::RaftWidth,
        "Depth" => T::RaftDepth,
        "Size" => T::RaftSize,
        "Pixel spacing" => T::RaftPixelSpacing,
        "Pixel size" => T::RaftPixelSize,
        "Wall width" => T::RaftWallWidth,
        "Wall height" => T::RaftWallHeight,
        "Bar width" => T::RaftBarWidth,
        _ => return None,
    })
}

/// A labelled field, with its hover card when the setting has one.
fn explained_field(ui: &mut egui::Ui, label: &str, control: impl egui::Widget) -> egui::Response {
    match topic(label) {
        Some(t) => crate::explain::field(ui, t, label, control),
        None => theme::field(ui, None, label, control),
    }
}

/// A number in mm as the fields show it (at most two decimals).
fn mm(v: f64) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

/// Why a shape field showing `v` (on settings `s`) can go no further, when
/// it is at or past an end of its range, or past what its supports can
/// show: a short note under the field.
fn limit_note(f: ShapeField, v: f64, s: &SupportSettings) -> Option<String> {
    use crate::i18n::trf;
    let lim = f.limits(s);
    let eps = 1e-6;
    if v >= lim.max - eps {
        let max = mm(lim.max);
        return Some(match lim.max_by {
            Bound::Shaft => trf("Up to the shaft diameter ({} mm)", &[&max]),
            Bound::Base => trf("Up to the base diameter ({} mm)", &[&max]),
            Bound::Fixed => trf("Up to {} mm", &[&max]),
        });
    }
    if lim.min > 0.0 && v <= lim.min + eps {
        return Some(trf("At least {} mm", &[&mm(lim.min)]));
    }
    // A tip is drawn no wider than 1.75 times its length.
    if matches!(f, ShapeField::ContactDiameter | ShapeField::ShaftDiameter)
        && let Some(w) = rs_supports::widest_tip_shown(s)
        && v > w + eps
    {
        return Some(trf(
            "Tips this short show at most {} mm wide; make them longer",
            &[&mm(w)],
        ));
    }
    None
}

/// Shape field `f` of `s`, labelled `label`: its change goes to `edits`;
/// `active` is set while it is being dragged or typed in. Dragging and
/// typing stop at the field's limits on `s` (which may hang on another
/// field), with a note saying why; a value from a project or a preset past
/// them shows as it is until changed.
fn shape_field(
    ui: &mut egui::Ui,
    label: &str,
    f: ShapeField,
    s: &SupportSettings,
    speed: f64,
    active: &mut bool,
    edits: &mut Vec<ShapeEdit>,
) -> bool {
    // Its own id, so a note appearing or going above it mid-drag does not
    // drop the drag.
    ui.push_id(f, |ui| {
        shape_field_in(ui, label, f, s, speed, active, edits)
    })
    .inner
}

fn shape_field_in(
    ui: &mut egui::Ui,
    label: &str,
    f: ShapeField,
    s: &SupportSettings,
    speed: f64,
    active: &mut bool,
    edits: &mut Vec<ShapeEdit>,
) -> bool {
    let Some(mut v) = f.get(s) else {
        return false;
    };
    let lim = f.limits(s);
    let field = crate::ui_kit::NumberField::new(&mut v)
        .speed(speed)
        .suffix(" mm")
        .custom_parser(crate::limits::parse)
        .range(lim.min..=lim.max)
        .clamp_existing_to_range(false)
        .max_decimals(2);
    let r = explained_field(ui, label, field);
    *active |= r.dragged() || r.has_focus();
    let changed = r.changed();
    if changed {
        // Clamped again: the agent's set_value and the arrow keys are not.
        let v = lim.clamp(v);
        edits.push(ShapeEdit::Field(f, v));
    }
    let mut shown = s.clone();
    if changed {
        f.set(&mut shown, v);
    }
    let note = f.get(&shown).and_then(|v| limit_note(f, v, &shown));
    if let Some(note) = note.as_ref().filter(|_| r.dragged() || r.has_focus()) {
        // Being edited: beside the pointer, so no row comes in above the
        // next ones and the panel stays still under the drag.
        Tooltip::now(&r, note);
    } else if let Some(note) = note {
        crate::settings_search::along(ui, label, |ui| {
            ui.label(Text::help(note));
        });
    }
    changed
}

/// The Support type section's shape fields; each change shows on the
/// supports it applies to at once, one undo step per drag or typed value.
fn shape_settings(app: &mut App, ui: &mut egui::Ui) {
    let old = app.supports.settings.clone();
    let mut edits = Vec::new();
    let mut active = false;
    let mut peek = false;
    let mut field = |ui: &mut egui::Ui, label, f, speed, active: &mut bool| {
        shape_field(ui, label, f, &old, speed, active, &mut edits)
    };
    use ShapeField as F;
    field(
        ui,
        "Contact diameter",
        F::ContactDiameter,
        0.02,
        &mut active,
    );
    field(ui, "Tip length", F::TipLength, 0.05, &mut active);
    let mut depth = false;
    peek |= field(ui, "Contact depth", F::ContactDepth, 0.02, &mut depth);
    peek |= depth;
    active |= depth;
    field(ui, "Break point", F::BreakPoint, 0.02, &mut active);
    field(ui, "Foot break point", F::FootBreakPoint, 0.02, &mut active);
    field(ui, "Shaft diameter", F::ShaftDiameter, 0.05, &mut active);
    field(ui, "Base diameter", F::BaseDiameter, 0.1, &mut active);
    let mut adaptive = old.adaptive_base;
    if crate::explain::on_hover(
        Checkbox::new(&mut adaptive, "Adaptive base")
            .searched()
            .show(ui),
        crate::explain::Topic::AdaptiveBase,
    )
    .changed()
    {
        edits.push(ShapeEdit::AdaptiveBase(adaptive));
    }
    let mut s = old.clone();
    carry(&mut s, &edits);
    if !edits.is_empty() {
        let ui_state = &mut app.supports;
        let opened = !ui_state.shape_gesture;
        if opened {
            app.checkpoint();
        }
        app.supports.settings = s.clone();
        let changed = carry_to_supports(app, &edits);
        if opened {
            if changed == 0 {
                // Nothing on the plate changed: no undo step.
                app.drop_checkpoint();
            } else {
                app.supports.shape_gesture = true;
            }
        }
    }
    if !active {
        app.supports.shape_gesture = false;
    }
    if peek {
        app.supports.peek_until = Some(Instant::now() + PEEK);
    }
    if peeking(app) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    rows::note(
        ui,
        match reach(app) {
            Reach::Selected => "Changes go to the selected supports and to new ones.",
            Reach::Models(m) if m.len() > 1 => {
                "Changes go to every support on the selected models and to new ones."
            }
            Reach::Models(_) => {
                "Changes go to every support on the selected model and to new ones."
            }
            Reach::Plate => "Changes go to every support on the plate and to new ones.",
        },
    );
}

fn clear(app: &mut App, object: Option<u64>) {
    app.checkpoint();
    match object {
        Some(o) => {
            let key = obj_key(o);
            app.scene
                .supports
                .retain(|s| s.object_id_tip.as_deref() != Some(&key));
        }
        None => app.scene.supports.clear(),
    }
    app.changed();
}

// ----- automatic placement -----------------------------------------------------

/// Automatic-support options from the panel (also what auto-orient's trial
/// supports use, so it chooses by the supports the user will get).
/// How much closer tips stand under large flat overhangs (a share of the
/// usual spacing).
pub(crate) const REINFORCE_SHARE: f64 = rs_supports::FLAT_SHARE * 0.75;
/// The grid spacing automatic supports start with.
pub(crate) const GRID_MM: f64 = 5.0;

/// How far the default raft reaches past the support feet around it, mm
/// (measured at up to 2.8 mm; kept clear of the plate's edge).
const RAFT_PAST_FEET_MM: f64 = 3.0;

pub(crate) fn auto_options(app: &App) -> AutoSupportOptions {
    let mut opts = AutoSupportOptions::for_preset(app.supports.preset);
    opts.settings = app.supports.settings.clone();
    opts.spacing_mm = app.supports.auto.spacing_mm;
    opts.overhang_angle_deg = app.supports.auto.overhang_angle_deg;
    opts.support_islands = app.supports.auto.islands;
    let a = &app.supports.auto;
    // A grid takes the place of branching.
    opts.grid_mm = a.snap_grid.then_some(a.grid_mm);
    if a.reinforce {
        opts.flat_share = Some(REINFORCE_SHARE);
    }
    opts.brace_above_mm = a.brace_tall.then_some(a.brace_above_mm);
    opts.parenting = (a.branches && !a.snap_grid).then(|| rs_supports::ParentingOptions {
        max_horizontal_mm: a.branch_reach_mm,
        max_children: a.branch_max,
        second_parent: a.branch_second,
        tree: a.branch_tree,
        ..Default::default()
    });
    opts.max_lean_deg = a.max_lean();
    // Feet stay on the plate, far enough in that the raft around them does
    // too.
    let edge = if app.supports.raft.enabled {
        2.0 * RAFT_PAST_FEET_MM
    } else {
        0.0
    };
    opts.plate_mm = Some([
        (app.printer.size_x_mm - edge).max(0.0),
        (app.printer.size_y_mm - edge).max(0.0),
    ]);
    opts.support_overhangs = a.overhangs;
    opts.min_island_area_mm2 = a.min_island_area_mm2;
    opts.island_settings = a.island_preset.map(SupportPreset::settings);
    opts.sizing = if a.by_load {
        Some(rs_supports::LoadSizing {
            shapes: a.load_presets.map(SupportPreset::settings),
            island_mm2: a.island_mm2,
            overhang_mm3: Some(a.load_mm3),
        })
    } else if a.island_preset.is_none() {
        Some(rs_supports::LoadSizing::islands_round(app.supports.preset))
    } else {
        None
    };
    opts.secondary = a.secondary.then(|| a.secondary_opts.clone());
    opts.steadying = a.steadying.then(|| a.steadying_opts.clone());
    opts.min_tip_spacing_mm = a.island_spacing_mm;
    opts.min_gap_mm = a.min_gap_mm;
    opts.island_step_mm = a.step_mm;
    opts.layer_mm = app.resin.normal.layer_height_um / 1000.0;
    // Inside: sealed cavities of a model hollowed elsewhere too.
    opts.support_cavities = a.interior;
    opts.keep_needed_above = Some((a.keep_needed_above_pct / 100.0).clamp(0.0, 1.0));
    opts
}

/// Place supports automatically on `objects` in the background. Each
/// model's existing supports are replaced when the result arrives.
pub(crate) fn start_auto(app: &mut App, ctx: &egui::Context, objects: &[u64]) {
    place_auto(app, ctx, objects, false);
}

/// An automatic-supports setting changed: the models that have automatic
/// supports get them placed again with the new settings, as soon as the
/// pointer is up and no other work runs ([`poll`]), so a change shows on
/// the plate. Supports placed by hand stay when they are kept. One undo
/// step for each run of changes (a drag, a typed value).
pub(crate) fn place_auto_again(app: &mut App) {
    let models: Vec<u64> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .map(|o| o.id)
        .filter(|&id| {
            let key = obj_key(id);
            app.scene
                .supports
                .iter()
                .any(|s| s.auto && s.object_id_tip.as_deref() == Some(&key))
        })
        .collect();
    if models.is_empty() {
        return;
    }
    if app.supports.redo_auto.is_empty() {
        app.checkpoint();
    }
    app.supports.redo_auto.extend(models);
}

/// Start placing automatic supports on `objects`; `follow_up` when they
/// are placed afresh after an edit (their result joins its undo step).
fn place_auto(app: &mut App, ctx: &egui::Context, objects: &[u64], follow_up: bool) {
    if app.work_job.is_some() {
        return;
    }
    let check = crate::support_check::options(app);
    let build = crate::support_check::build_options(app);
    // Resting on the plate with undersides too low for any tip: lifted to
    // the support height first, in the same undo step as its supports.
    let mut lifted = Vec::new();
    for &id in objects {
        let Some(o) = app
            .scene
            .object(id)
            .filter(|o| o.visible && o.kind == ObjectKind::Model)
        else {
            continue;
        };
        let (mesh, name) = (o.world_mesh(), o.name.clone());
        if !rs_supports::wants_lift(&mesh) {
            continue;
        }
        let Some(mut p) = app.placements.get(&id).copied() else {
            continue;
        };
        if lifted.is_empty() && !follow_up {
            app.checkpoint();
        }
        let up = app.orient.lift_mm - mesh.bounds().min.z;
        p.pos[2] += up;
        app.placements.insert(id, p);
        app.apply_placement(id);
        // Its supports are about to be placed afresh anyway.
        app.supports.redo_auto.remove(&id);
        lifted.push((name, up));
    }
    let follow_up = follow_up || !lifted.is_empty();
    let interior = app.supports.auto.interior;
    let keep = app.supports.keep_hand_placed;
    // Where supports may go, as the settings and the paint say now.
    let rules: HashMap<u64, crate::support_placement::Rule> = objects
        .iter()
        .map(|&id| (id, crate::support_placement::Rule::of(app, id)))
        .collect();
    // Model, name, transform, world mesh, the tips placed by hand and its
    // drain holes.
    type Work = (u64, String, Mat4, Mesh, Vec<[f64; 3]>, Vec<Hole>);
    type Hole = ([f64; 3], [f64; 3], f64);
    let work: Vec<Work> = objects
        .iter()
        .filter_map(|&id| {
            let o = app
                .scene
                .object(id)
                .filter(|o| o.visible && o.kind == ObjectKind::Model)?;
            // With the cavity, its ceilings are overhangs like any other.
            let mesh = if interior {
                solid_world_mesh(o)
            } else {
                o.world_mesh()
            };
            let key = obj_key(id);
            let held = app
                .scene
                .supports
                .iter()
                .filter(|s| keep && !s.auto && s.object_id_tip.as_deref() == Some(&key))
                .map(|s| s.tip)
                .collect();
            let holes = crate::model_ops::drain_holes(app, id)
                .iter()
                .filter_map(rs_hollow::hole_axis)
                .map(|a| {
                    let p = |v: Vec3| [v.x, v.y, v.z];
                    (p(a.start), p(a.end), a.radius)
                })
                .collect();
            Some((id, o.name.clone(), o.transform, mesh, held, holes))
        })
        .collect();
    if work.is_empty() {
        return;
    }
    // With other models on the plate, supports are fitted among them all;
    // but not while Prepare everything runs: it arranges the plate next,
    // so each model is supported on its own, and the same model gets the
    // same supports wherever it happened to stand.
    let models = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .count();
    let among =
        (models > 1 && !crate::magic::running(app)).then(|| (ground(app), ground_owners(app)));
    let n = work.len() as f64;
    app.work_job = Some(Job::spawn("Placing supports", ctx, move |ctl| {
        let t0 = Instant::now();
        let mut placed = Vec::new();
        let mut notes = AutoNotes::default();
        notes.other.extend(lifted.iter().map(|(name, up)| {
            format!("{name}: lifted {up:.1} mm off the plate, so supports fit under it")
        }));
        for (k, (id, name, transform, mesh, held, holes)) in work.into_iter().enumerate() {
            let bvh = Bvh::build(&mesh);
            let mut check = check.clone();
            check.auto.held_tips = held;
            check.auto.keep_out = holes;
            let progress = |f: f64| ctl.set_progress((k as f64 + f) / n);
            match rs_supports::auto_supports_checked(
                &mesh,
                &bvh,
                among.as_ref().map(|((m, b), _)| (&**m, &**b)),
                Some(obj_key(id)),
                &check,
                &build,
                &progress,
                ctl.cancel_flag(),
            ) {
                Ok((mut r, mut quality)) => {
                    if let Some(((_, b), owners)) = &among {
                        own_bases(&mut r.supports, b, owners);
                    }
                    if let Some(rule) = rules.get(&id).filter(|r| r.limits()) {
                        let left = rule.apply(&mut r.supports);
                        if left.on_model + left.unpainted > 0 {
                            // The check describes the supports that stay.
                            quality = rs_supports::assess(&mesh, &bvh, &r.supports, &build, &check);
                        }
                        // Left out on purpose: notes, not tips left out.
                        notes.other.extend(left.notes(&name));
                    }
                    if let Some(t) = &r.thinning {
                        notes.add_thinning(t);
                    }
                    notes.left_out_tips += r.left_out_tips;
                    notes
                        .left_out
                        .extend(r.left_out.iter().map(|x| format!("{name}: {x}")));
                    notes
                        .other
                        .extend(r.notes.iter().map(|x| format!("{name}: {x}")));
                    placed.push(AutoPlaced {
                        id,
                        transform,
                        supports: r.supports,
                        islands: r.islands,
                        keep_hand_placed: keep,
                        quality,
                        name: name.clone(),
                    });
                }
                Err(AutoSupportError::Cancelled) => {
                    return WorkResult::Failed("Automatic supports were cancelled".into());
                }
                Err(e) => notes.other.push(format!("{name}: {e}")),
            }
        }
        WorkResult::Supported {
            placed,
            notes,
            elapsed_s: t0.elapsed().as_secs_f64(),
            follow_up,
        }
    }));
}

/// Supports standing on a model name the model they stand on, which may be
/// a neighbour: found by the triangle just under each base in the plate's
/// mesh (`owners` from [`ground_owners`]).
fn own_bases(supports: &mut [ParametricSupport], plate: &Bvh, owners: &[(usize, u64)]) {
    for s in supports.iter_mut().filter(|s| s.stands_on_model()) {
        let at = Vec3::new(s.base[0], s.base[1], s.base[2] + 0.05);
        let Some(hit) = plate.ray_cast(at, -Vec3::Z, 0.2) else {
            continue;
        };
        if let Some(&(_, id)) = owners
            .iter()
            .find(|(end, _)| (hit.triangle as usize) < *end)
        {
            s.object_id_base = Some(obj_key(id));
        }
    }
}

/// Put automatically placed supports on the plate, replacing each model's
/// supports (only those placed automatically, when hand-placed ones are
/// kept). A model deleted while the work ran is passed over. One moved
/// meanwhile gets them all the same, then they follow it as they would
/// have had it moved after them ([`follow`]): along when it slid or turned
/// on the plate, placed again when it was tilted, scaled or lifted. Placed
/// afresh after an edit (`follow_up`), they belong to that edit's undo
/// step.
pub fn apply_auto(
    app: &mut App,
    placed: Vec<AutoPlaced>,
    notes: AutoNotes,
    elapsed_s: f64,
    follow_up: bool,
) {
    if !follow_up {
        app.checkpoint();
    }
    let was_fresh = crate::support_check::fresh(app).is_some();
    let mut checked = Vec::new();
    let (mut total, mut islands) = (0, 0);
    for p in placed {
        let Some(now) = app.scene.object(p.id).map(|o| o.transform) else {
            continue;
        };
        let key = obj_key(p.id);
        let mut gone: HashSet<String> = app
            .scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(&key))
            .filter(|s| s.auto || !p.keep_hand_placed)
            .map(|s| s.id.clone())
            .collect();
        with_dependents(&app.scene.supports, &mut gone);
        app.scene.supports.retain(|s| !gone.contains(&s.id));
        // New ids that keep branch links inside the batch.
        let mut supports = p.supports;
        let mut taken: HashSet<String> = app.scene.supports.iter().map(|s| s.id.clone()).collect();
        let ui = &mut app.supports;
        rs_supports::assign_ids(&mut supports, || {
            let id = ui.fresh_id(&taken);
            taken.insert(id.clone());
            id
        });
        total += supports.len();
        mark_cavity(app, &mut supports);
        // Moved meanwhile: they follow it, as if placed before the move.
        let refit = (now != p.transform)
            .then(|| follow_supports(supports.iter_mut(), p.id, &p.transform, &now));
        app.scene.supports.extend(supports);
        if let Some(refit) = refit {
            refit_later(app, p.id, refit);
        }
        islands += p.islands;
        checked.push(crate::support_check::ModelCheck {
            id: p.id,
            name: p.name,
            quality: p.quality,
        });
    }
    app.supports.auto_notes = notes;
    app.changed();
    crate::support_check::record(app, checked, was_fresh);
    let msg = crate::i18n::trf(
        "Placed {} supports ({} on islands) in {} s",
        &[&total, &islands, &format!("{:.2}", elapsed_s)],
    );
    app.message = Some((msg, false));
}

/// Supports still to be placed again or re-seated after a model changed
/// ([`follow`]); [`poll`] sees to them.
pub(crate) fn settling(app: &App) -> bool {
    !app.supports.reseat.is_empty() || !app.supports.redo_auto.is_empty()
}

// ----- panel ---------------------------------------------------------------------------

/// The finer automatic-support settings, folded away.
fn more_auto_settings(ui: &mut egui::Ui, a: &mut AutoUi, shown: &mut usize) {
    theme::fold(ui, "More automatic settings", false, |ui| {
        crate::explain::on_hover(
            Checkbox::new(&mut a.overhangs, "Support overhangs")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::SupportOverhangs),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut a.interior, "Support inside hollow models")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::SupportInsideHollowModels),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut a.by_load, "Size supports by load")
                .searched()
                .show(ui),
            crate::explain::Topic::SizeSupportsByLoad,
        );
        // A search shows both, whichever the switch picks.
        let hidden = crate::settings_search::shows_hidden(ui);
        if a.by_load || hidden {
            load_settings(ui, a);
        }
        if !a.by_load || hidden {
            rows::choices(ui, "Island supports", |ui| {
                let r = segmented::toggle(ui, a.island_preset.is_none(), "Automatic");
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::IslandSupports),
                )
                .clicked()
                {
                    a.island_preset = None;
                }
                for p in SupportPreset::ALL {
                    let r = icons::toggle(
                        ui,
                        a.island_preset == Some(p),
                        icons::for_preset(p),
                        p.name(),
                    );
                    let r = theme::in_row(r, "Island supports", p.name());
                    if crate::explain::on_hover(
                        r,
                        crate::explain::Topic::Words(crate::explain::Words::IslandSupports),
                    )
                    .clicked()
                    {
                        a.island_preset = Some(p);
                    }
                }
            });
        }
        crate::explain::on_hover(
            Checkbox::new(&mut a.secondary, "More tips under heavy islands")
                .searched()
                .show(ui),
            crate::explain::Topic::MoreTipsUnderHeavyIslands,
        );
        if a.secondary || hidden {
            secondary_settings(ui, a, shown);
        }
        crate::explain::on_hover(
            Checkbox::new(&mut a.steadying, "Steadying tips on steep undersides")
                .searched()
                .show(ui),
            crate::explain::Topic::SteadyingTipsOnSteepUndersides,
        );
        if a.steadying || hidden {
            {
                let st = &mut a.steadying_opts;
                drag_in(
                    ui,
                    "Steadying spacing",
                    &mut st.spacing_mm,
                    0.1,
                    1.0..=50.0,
                    " mm",
                );
                drag_in(
                    ui,
                    "On patches from",
                    &mut st.min_area_mm2,
                    0.1,
                    0.0..=1000.0,
                    " mm\u{b2}",
                );
                drag_in(
                    ui,
                    "Steadying undersides up to",
                    &mut st.max_slope_deg,
                    0.5,
                    1.0..=89.0,
                    "\u{b0}",
                );
            }
        }
        drag_in(
            ui,
            "Island tip spacing",
            &mut a.island_spacing_mm,
            0.05,
            0.2..=20.0,
            " mm",
        );
        drag_in(
            ui,
            "Skip islands smaller than",
            &mut a.min_island_area_mm2,
            0.05,
            0.0..=100.0,
            " mm\u{b2}",
        );
        drag_in(
            ui,
            "Room needed below",
            &mut a.min_gap_mm,
            0.05,
            0.1..=10.0,
            " mm",
        );
        rows::note(
            ui,
            "Overhangs with less air below than this bridge on their own.",
        );
        drag_in(
            ui,
            "Detection step",
            &mut a.step_mm,
            0.01,
            0.02..=0.5,
            " mm",
        );
        crate::settings_search::enabled(ui, a.branches, |ui| {
            drag_in(
                ui,
                "Branch reach",
                &mut a.branch_reach_mm,
                0.1,
                1.0..=30.0,
                " mm",
            );
            let mut most = a.branch_max as f64;
            if drag_in(ui, "Branches per support", &mut most, 0.1, 1.0..=8.0, "").changed() {
                a.branch_max = most.round() as usize;
            }
            crate::explain::on_hover(
                Checkbox::new(&mut a.branch_second, "Brace branches to a second support")
                    .searched()
                    .show(ui),
                crate::explain::Topic::BraceBranches,
            );
            crate::explain::on_hover(
                Checkbox::new(&mut a.branch_tree, "Grow branches into trees")
                    .searched()
                    .show(ui),
                crate::explain::Topic::GrowBranchesIntoTrees,
            );
        });
    });
}

/// The raft's shape and the settings that shape uses.
fn raft_options(ui: &mut egui::Ui, r: &mut FoundationSettings) -> bool {
    use crate::limits as L;
    let mut changed = false;
    let current = RaftShape::parse(&r.kind);
    let shown = current.map_or_else(|| r.kind.clone(), |s| tr(s.label()).to_string());
    theme::field_row(ui, "Shape", |ui, name| {
        let combo = Select::new("raft shape")
            .width(rows::wide_w(ui))
            .selected_text(shown)
            .show(ui, |ui| {
                for shape in RaftShape::ALL {
                    if crate::menus::option(ui, current == Some(shape), tr(shape.label())).clicked()
                        && current != Some(shape)
                    {
                        // Each shape starts from its own settings.
                        let base_support = r.base_support;
                        *r = shape.defaults();
                        r.base_support = base_support;
                        changed = true;
                    }
                }
            })
            .response
            .labelled_by(name);
        crate::explain::on_hover(combo, crate::explain::Topic::RaftShape);
    });
    let Some(shape) = RaftShape::parse(&r.kind) else {
        return changed;
    };
    changed |= raft_field(
        ui,
        "Thickness",
        &mut r.size,
        L::RAFT_THICKNESS_MM,
        0.1,
        " mm",
    );
    changed |= raft_field(ui, "Edge flare", &mut r.angle, L::RAFT_FLARE_PCT, 5.0, " %");
    match shape {
        RaftShape::Wall | RaftShape::Outline => {
            changed |= raft_field(
                ui,
                "Grow outline",
                &mut r.scale,
                L::RAFT_SCALE_PCT,
                1.0,
                " %",
            );
        }
        RaftShape::Rectangle | RaftShape::Grid => {
            for (key, label) in [("width", "Width"), ("height", "Depth")] {
                let mut v = r.extra_f64(key, 100.0);
                if raft_field(ui, label, &mut v, L::RAFT_SIDE_PCT, 1.0, " %") {
                    r.set_extra_f64(key, v);
                    changed = true;
                }
            }
            changed |= raft_field(ui, "Size", &mut r.scale, L::RAFT_SCALE_PCT, 1.0, " %");
        }
        RaftShape::Pixels | RaftShape::RoundPixels => {
            changed |= raft_field(
                ui,
                "Pixel spacing",
                &mut r.precision,
                L::raft_pixel_spacing_mm(shape.defaults().precision),
                0.1,
                " mm",
            );
            changed |= raft_field(ui, "Pixel size", &mut r.scale, L::RAFT_SCALE_PCT, 5.0, " %");
        }
        RaftShape::Cylinder | RaftShape::Cube => {
            changed |= raft_field(ui, "Size", &mut r.scale, L::RAFT_SCALE_PCT, 1.0, " %");
        }
        RaftShape::Web => {}
    }
    match shape {
        RaftShape::Wall => {
            changed |= raft_field(ui, "Wall width", &mut r.wall, L::RAFT_WALL_MM, 0.1, " mm");
            changed |= raft_field(
                ui,
                "Wall height",
                &mut r.extra_wall,
                L::RAFT_WALL_MM,
                0.1,
                " mm",
            );
        }
        RaftShape::Grid | RaftShape::Web => {
            changed |= raft_field(ui, "Bar width", &mut r.wall, L::RAFT_WALL_MM, 0.1, " mm");
        }
        _ => {}
    }
    changed |= crate::explain::on_hover(
        Checkbox::new(&mut r.base_support, "Supports stand on the raft")
            .searched()
            .show(ui),
        crate::explain::Topic::SupportsOnRaft,
    )
    .changed();
    changed
}

/// A raft setting kept to its limit (the raft limits, `limits.rs`).
fn raft_field(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    lim: crate::limits::Limit,
    speed: f64,
    suffix: &'static str,
) -> bool {
    let field = crate::limits::Field::new(v, lim)
        .speed(speed)
        .suffix(suffix)
        .decimals(2);
    match raft_topic(label) {
        Some(t) => crate::explain::field(ui, t, label, field),
        None => theme::field(ui, None, label, field),
    }
    .changed()
}

/// The three sizes of secondary supports, one shown at a time.
fn secondary_settings(ui: &mut egui::Ui, a: &mut AutoUi, shown: &mut usize) {
    rows::choices(ui, "Size", |ui| {
        for (k, name) in ["Small", "Medium", "Large"].into_iter().enumerate() {
            let r = segmented::toggle(ui, *shown == k, name);
            let r = theme::in_row(r, "Secondary size", name);
            if crate::ui_kit::audit::not_a_setting(r, "picks which size the fields under it edit")
                .clicked()
            {
                *shown = k;
            }
        }
    });
    let s = &mut a.secondary_opts.sizes[(*shown).min(2)];
    crate::explain::on_hover(
        Checkbox::new(&mut s.on, "Use this size")
            .searched()
            .show(ui),
        crate::explain::Topic::Words(crate::explain::Words::UseThisSize),
    );
    drag_in(
        ui,
        "Weighed within",
        &mut s.height_mm,
        0.05,
        0.1..=50.0,
        " mm",
    );
    drag_in(
        ui,
        "Weighing at least",
        &mut s.min_volume_mm3,
        0.1,
        0.0..=100_000.0,
        " mm\u{b3}",
    );
    drag_in(
        ui,
        "Extra tip spacing",
        &mut s.spacing_mm,
        0.05,
        0.3..=20.0,
        " mm",
    );
    drag_in(
        ui,
        "Extra tips on undersides up to",
        &mut a.secondary_opts.max_slope_deg,
        0.5,
        1.0..=89.0,
        "\u{b0}",
    );
    rows::note(
        ui,
        "The largest size an island's part reaches gets the extra tips; with sizing by load, that size's style too.",
    );
}

/// The shape for each load and where the loads part.
fn load_settings(ui: &mut egui::Ui, a: &mut AutoUi) {
    for (k, row) in ["Small load", "Medium load", "Large load"]
        .into_iter()
        .enumerate()
    {
        rows::choices(ui, row, |ui| {
            for p in SupportPreset::ALL {
                let r = icons::toggle(ui, a.load_presets[k] == p, icons::for_preset(p), p.name());
                let r = theme::in_row(r, row, p.name());
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::LoadSupports),
                )
                .clicked()
                {
                    a.load_presets[k] = p;
                }
            }
        });
    }
    drag_in(
        ui,
        "Medium islands from",
        &mut a.island_mm2[0],
        0.05,
        0.0..=1000.0,
        " mm\u{b2}",
    );
    drag_in(
        ui,
        "Large islands from",
        &mut a.island_mm2[1],
        0.05,
        0.0..=1000.0,
        " mm\u{b2}",
    );
    drag_in(
        ui,
        "Medium overhangs from",
        &mut a.load_mm3[0],
        1.0,
        0.0..=100_000.0,
        " mm\u{b3}",
    );
    drag_in(
        ui,
        "Large overhangs from",
        &mut a.load_mm3[1],
        1.0,
        0.0..=100_000.0,
        " mm\u{b3}",
    );
    rows::note(
        ui,
        "An overhang support's load is the model standing over its share of the underside, up to the first gap.",
    );
    // Large starts no lower than medium.
    a.island_mm2[1] = a.island_mm2[1].max(a.island_mm2[0]);
    a.load_mm3[1] = a.load_mm3[1].max(a.load_mm3[0]);
}

pub(crate) fn drag_in(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
) -> egui::Response {
    let field = crate::ui_kit::NumberField::new(v)
        .speed(speed)
        .suffix(suffix)
        .custom_parser(crate::limits::parse)
        .range(range)
        .max_decimals(2);
    explained_field(ui, label, field)
}

pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let selected = app.selected.filter(|id| {
        app.scene
            .object(*id)
            .is_some_and(|o| o.kind == ObjectKind::Model)
    });
    let count_for = |app: &App, id: u64| {
        let key = obj_key(id);
        app.scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(&key))
            .count()
    };

    // One card: what supports there are, and the kind and shape of them.
    theme::group(ui, |ui| {
        theme::section(ui, "Supports", |ui| {
            theme::row(ui, "On the plate", &app.scene.supports.len().to_string());
            // The same rows and buttons with or without a model selected:
            // with none, the selected model's are blank and greyed out.
            let on_selected = selected.map_or_else(
                || crate::ui_kit::BLANK.to_string(),
                |id| count_for(app, id).to_string(),
            );
            theme::row(ui, "On the selected model", &on_selected);
            crate::settings_search::wrapped(ui, |ui| {
                let on_model = selected.filter(|&id| count_for(app, id) > 0);
                if Button::new("Clear selected")
                    .icon(Icon::Delete)
                    .enabled(on_model.is_some())
                    .searched()
                    .show(ui)
                    .clicked()
                    && let Some(id) = on_model
                {
                    clear(app, Some(id));
                }
                if Button::new("Clear all")
                    .icon(Icon::Delete)
                    .enabled(!app.scene.supports.is_empty())
                    .searched()
                    .show(ui)
                    .clicked()
                {
                    clear(app, None);
                }
            });
            let shown = &mut app.supports.edit.show_supports;
            crate::ui_kit::audit::not_a_setting(
                Checkbox::new(shown, "Show supports (Shift+V)")
                    .searched()
                    .show(ui),
                "shows or hides supports in the view; prints them all the same",
            );
        });
        crate::support_presets::panel(app, ui);
        theme::section(ui, "Support type", |ui| {
            let names = SupportPreset::ALL.map(|p| p.name());
            crate::settings_search::segmented(ui, &names, |ui, k| {
                let p = SupportPreset::ALL[k];
                let r = icons::toggle(ui, app.supports.preset == p, icons::for_preset(p), p.name());
                let r = crate::explain::on_hover(r, crate::explain::Topic::SupportType);
                if r.clicked() {
                    pick_type(app, p);
                }
                r
            });
            shape_settings(app, ui);
        });
    });

    let auto_before = app.supports.auto.clone();
    theme::section(ui, "Automatic supports", |ui| {
        let s = &mut app.supports;
        let a = &mut s.auto;
        drag_in(ui, "Spacing", &mut a.spacing_mm, 0.05, 0.5..=20.0, " mm");
        drag_in(
            ui,
            "Support overhangs flatter than",
            &mut a.overhang_angle_deg,
            0.5,
            5.0..=89.0,
            "\u{b0}",
        );
        need_settings(
            ui,
            &mut a.keep_needed_above_pct,
            &mut s.colour_by_need,
            &s.auto_notes,
        );
        crate::explain::on_hover(
            Checkbox::new(&mut a.islands, "Support islands")
                .searched()
                .show(ui),
            crate::explain::Topic::SupportIslands,
        );
        crate::explain::on_hover(
            Checkbox::new(
                &mut a.reinforce,
                "Closer supports under large flat overhangs",
            )
            .searched()
            .show(ui),
            crate::explain::Topic::CloserUnderFlat,
        );
        crate::explain::on_hover(
            Checkbox::new(&mut a.brace_tall, "Brace tall supports")
                .searched()
                .show(ui),
            crate::explain::Topic::BraceTallSupports,
        );
        crate::settings_search::enabled(ui, a.brace_tall, |ui| {
            drag_in(
                ui,
                "Brace supports taller than",
                &mut a.brace_above_mm,
                0.5,
                2.0..=200.0,
                " mm",
            );
        });
        crate::settings_search::enabled(ui, !a.snap_grid, |ui| {
            crate::explain::on_hover(
                Checkbox::new(&mut a.branches, "Branch short supports onto taller ones")
                    .searched()
                    .show(ui),
                crate::explain::Topic::BranchShortSupportsOntoTallerOnes,
            );
        });
        crate::explain::on_hover(
            Checkbox::new(&mut a.route_around, "Lean supports around the model")
                .searched()
                .show(ui),
            crate::explain::Topic::LeanSupportsAroundTheModel,
        );
        crate::settings_search::enabled(ui, a.route_around, |ui| {
            drag_in(
                ui,
                "Lean at most",
                &mut a.max_lean_deg,
                0.5,
                5.0..=60.0,
                "\u{b0}",
            );
        });
        crate::explain::on_hover(
            Checkbox::new(&mut a.plate_only, "Only supports that stand on the plate")
                .searched()
                .show(ui),
            crate::explain::Topic::OnlySupportsThatStandOnThePlate,
        );
        crate::explain::on_hover(
            Checkbox::new(&mut a.painted_only, "Only where painted")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::OnlyWherePainted),
        );
        more_auto_settings(ui, a, &mut s.secondary_shown);
        crate::explain::on_hover(
            Checkbox::new(
                &mut app.supports.keep_hand_placed,
                "Keep supports placed by hand",
            )
            .searched()
            .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::KeepSupportsPlacedByHand),
        );
        let keep = app.supports.keep_hand_placed;
        let busy = app.work_job.is_some();
        let models: Vec<u64> = app
            .scene
            .objects
            .iter()
            .filter(|o| o.visible && o.kind == ObjectKind::Model)
            .map(|o| o.id)
            .collect();
        crate::settings_search::enabled(ui, !busy && !models.is_empty(), |ui| {
            crate::settings_search::wrapped(ui, |ui| {
                let ctx = ui.ctx().clone();
                if crate::settings_search::control(ui, "Selected model", |ui| {
                        Button::new("Selected model")
                            .icon(Icon::AutoSupports)
                            .look(Look::Plain)
                            .enabled(selected.is_some())
                            .show(ui)
                    })
                    .on_hover_text(if keep {
                            tr("Replace this model's supports with automatic ones, keeping those placed by hand")
                        } else {
                            tr("Replace this model's supports with automatic ones")
                        })
                        .clicked()
                    && let Some(id) = selected
                {
                    start_auto(app, &ctx, &[id]);
                }
                if crate::settings_search::control(ui, "All models", |ui| {
                    Button::new("All models").icon(Icon::AutoSupports).look(Look::Plain).show(ui)
                })
                .on_hover_text(if keep {
                        tr("Replace every model's supports with automatic ones, keeping those placed by hand")
                    } else {
                        tr("Replace every model's supports with automatic ones")
                    })
                    .clicked()
                {
                    start_auto(app, &ctx, &models);
                }
            });
        });
        let notes = &app.supports.auto_notes;
        if notes.left_out_tips > 0 {
            let title = crate::i18n::trf("{} left unsupported", &[&notes.left_out_tips]);
            theme::fold(ui, &title, false, |ui| {
                for n in &notes.left_out {
                    rows::note(ui, n);
                }
            });
        }
        if !notes.other.is_empty() {
            let title = crate::i18n::trf("{} note(s)", &[&notes.other.len()]);
            theme::fold(ui, &title, false, |ui| {
                for n in &notes.other {
                    rows::note(ui, n);
                }
            });
        }
    });
    theme::section(ui, "Supports by hand", |ui| {
        tool_choice(app, ui);
        crate::support_tools::by_hand(app, ui, selected);
    });
    // The plate grid's snapping and spacing are in this card too.
    crate::support_tools::bracing(app, ui, selected);
    if moves_auto_supports(&auto_before, &app.supports.auto) {
        place_auto_again(app);
    }
    raft_section(app, ui, selected);
}

/// "Keep tips needed above", what the last placement kept and left out,
/// and colouring supports by need.
fn need_settings(ui: &mut egui::Ui, pct: &mut f64, colour: &mut bool, notes: &AutoNotes) {
    use crate::i18n::trf;
    drag_in(ui, "Keep tips needed above", pct, 1.0, 0.0..=100.0, " %");
    let checked =
        |t: &&rs_supports::Thinning| t.why_kept.contains(&rs_supports::Shortfall::CheckFailed);
    if notes.thinning.as_ref().filter(checked).is_some() {
        rows::note(
            ui,
            tr("Kept every tip: with fewer, the support check found a problem"),
        );
    } else if let Some(t) = notes.thinning.as_ref().filter(|t| t.above > 0.0) {
        let pct = format!("{:.0}", t.above * 100.0);
        rows::note(
            ui,
            &trf(
                "Left out {} tips needed less than {} %",
                &[&t.dropped, &pct],
            ),
        );
        let near = t.kept_for_reach + t.kept_carrying;
        if near > 0 {
            rows::note(
                ui,
                &trf(
                    "Kept {} needed less: each is the closest tip to a spot that needs one",
                    &[&near],
                ),
            );
        }
        if t.kept_for_strength > 0 {
            let why = t.why_kept.first().map_or("", |w| shortfall_words(*w));
            rows::note(
                ui,
                &trf(
                    "Kept {} more so the rest still hold: without them {}",
                    &[&t.kept_for_strength, &tr(why)],
                ),
            );
        }
    }
    crate::ui_kit::audit::not_a_setting(
        Checkbox::new(colour, "Colour supports by need")
            .searched()
            .show(ui),
        "colours supports in the view by how much the model needs them; prints them all the same",
    );
    if *colour {
        crate::ui_kit::NeedScale::show(ui);
    }
}

/// "Keep tips needed above", colouring by need and what
/// the last automatic placement kept and left out, for agents.
pub(crate) fn density_state(app: &App) -> serde_json::Value {
    let a = &app.supports.auto;
    let mut v = serde_json::json!({
        "keep_needed_above_pct": a.keep_needed_above_pct,
        "colour_by_need": app.supports.colour_by_need,
    });
    if let Some(t) = &app.supports.auto_notes.thinning {
        v["last_placement"] = serde_json::json!({
            "above_pct": (t.above * 100.0).round(),
            "needed_less": t.below,
            "left_out": t.dropped,
            "kept_closest_to_a_spot": t.kept_for_reach + t.kept_carrying,
            "kept_so_the_rest_hold": t.kept_for_strength,
            "why_kept": t.why_kept.iter().map(|w| shortfall_words(*w)).collect::<Vec<_>>(),
        });
    }
    v
}

/// Why tips were kept back, in plain words (English, for `tr`).
pub(crate) fn shortfall_words(s: rs_supports::Shortfall) -> &'static str {
    use rs_supports::Shortfall as S;
    match s {
        S::OutOfReach => "a spot that needs a tip would have none close enough",
        S::IslandShort => "an island would be longer than its tips can hold",
        S::NothingHolds => "a part would have nothing holding it",
        S::Overloaded => "a part would pull harder than its tips hold",
        S::Margin => "the tips left would carry more of the film's pull than this setting allows",
        S::CheckFailed => "the support check found a problem",
    }
}

/// Whether going from automatic settings `old` to `new` moves automatic
/// supports: a new grid spacing does only while they snap to the grid.
fn moves_auto_supports(old: &AutoUi, new: &AutoUi) -> bool {
    let mut old = old.clone();
    if !old.snap_grid && !new.snap_grid {
        old.grid_mm = new.grid_mm;
    }
    old != *new
}

/// The three ways a click on a model works with supports, as one control:
/// select them, add one, remove one.
fn tool_choice(app: &mut App, ui: &mut egui::Ui) {
    let tools = [
        (
            Tool::Select,
            Icon::Select,
            "Select",
            "Click a support to select it, Shift+click for more",
        ),
        (
            Tool::AddSupport,
            Icon::SupportAdd,
            "Add",
            "Click on a model to add a support",
        ),
        (
            Tool::RemoveSupport,
            Icon::SupportRemove,
            "Remove",
            "Click a support to remove it",
        ),
    ];
    let on = [
        app.picks_supports(),
        app.tool == Tool::AddSupport,
        app.tool == Tool::RemoveSupport,
    ];
    let names = tools.map(|t| t.2);
    crate::settings_search::segmented(ui, &names, |ui, k| {
        let (tool, icon, name, hint) = tools[k];
        let r = icons::toggle(ui, on[k], icon, name).on_hover_text(tr(hint));
        let r = crate::ui_kit::audit::not_a_setting(r, "a tool: what a click on the view does");
        if r.clicked() {
            // Add and Remove switch off again with a second click.
            app.tool = if on[k] && tool != Tool::Select {
                Tool::Select
            } else {
                tool
            };
        }
        r
    });
}

/// What building the supports noted (supports that could not be built
/// as asked), for the panel's Check and repair card.
pub fn build_notes(app: &App, ui: &mut egui::Ui) {
    if let Some(b) = app.supports.built.as_ref().filter(|b| !b.notes.is_empty()) {
        let title = crate::i18n::trf("{} note(s)", &[&b.notes.len()]);
        theme::fold(ui, &title, false, |ui| {
            for n in &b.notes {
                rows::note(ui, n);
            }
        });
    }
}

/// The raft under the plate's models, or the selected model's own.
fn raft_section(app: &mut App, ui: &mut egui::Ui, selected: Option<u64>) {
    theme::section(ui, "Raft", |ui| {
        let model = selected.filter(|id| {
            app.scene
                .object(*id)
                .is_some_and(|o| o.kind == ObjectKind::Model)
        });
        let mut own = model.is_some_and(|id| app.scene.rafts.contains_key(&id));
        let r = Checkbox::new(&mut own, "Own raft for the selected model")
            .enabled(model.is_some())
            .searched()
            .show(ui);
        if crate::explain::on_hover(
            r,
            crate::explain::Topic::Words(crate::explain::Words::OwnRaft),
        )
        .changed()
            && let Some(id) = model
        {
            app.checkpoint();
            if own {
                app.scene.rafts.insert(id, app.supports.raft.clone());
            } else {
                app.scene.rafts.remove(&id);
            }
            app.changed();
        }
        // The settings below are that model's own, else the plate's.
        let target = model.filter(|id| app.scene.rafts.contains_key(id));
        let mut r =
            target.map_or_else(|| app.supports.raft.clone(), |id| raft_for(app, id).clone());
        let label = if target.is_some() {
            "Raft under this model"
        } else {
            "Raft under supported models"
        };
        let on = Checkbox::new(&mut r.enabled, label).searched().show(ui);
        let mut changed = crate::explain::on_hover(
            on,
            crate::explain::Topic::Words(crate::explain::Words::RaftUnder),
        )
        .changed();
        // A search shows the raft's settings while the raft is off too.
        if r.enabled || crate::settings_search::shows_hidden(ui) {
            changed |= raft_options(ui, &mut r);
        }
        if changed {
            app.checkpoint();
            match target {
                Some(id) => {
                    app.scene.rafts.insert(id, r);
                }
                None => app.supports.raft = r,
            }
            app.changed();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plate_motion_detection() {
        let slide = Mat4::translation(Vec3::new(3.0, -2.0, 1.5)) * Mat4::rotation(Vec3::Z, 0.7);
        assert!(is_plate_motion(&slide));
        assert!(!is_plate_motion(&Mat4::rotation(Vec3::X, 0.2)));
        assert!(!is_plate_motion(&Mat4::scale(Vec3::new(1.1, 1.1, 1.1))));
    }

    #[test]
    fn normals_follow_rotation() {
        let r = Mat4::rotation(Vec3::Z, std::f64::consts::FRAC_PI_2);
        let n = apply_normal(&r, [1.0, 0.0, 0.0]);
        assert!((n[1] - 1.0).abs() < 1e-9 && n[0].abs() < 1e-9);
    }

    #[test]
    fn ray_box() {
        let lo = Vec3::new(-1.0, -1.0, 0.0);
        let hi = Vec3::new(1.0, 1.0, 5.0);
        assert!(ray_hits_box(
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            lo,
            hi
        ));
        assert!(!ray_hits_box(
            Vec3::new(3.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            lo,
            hi
        ));
    }
}
