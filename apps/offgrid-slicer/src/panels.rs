//! Right-hand panels for the Prepare and Preview steps, the layer
//! preview, and the background work they start.

use crate::i18n::tr;
use crate::limits::{self, Field, Limit};
use std::sync::Arc;

use eframe::egui;
use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_scene::ObjectKind;

use crate::app::{App, Screen, Tool};
use crate::edit::PlaceAll;
use crate::icons::Icon;
use crate::jobs::Job;
use crate::slicing::{self, SliceInput};
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Checkbox, Look, MoreMenu, Select, Text, TextField};

/// Hollowing and drain-hole settings shown in the Prepare panel.
pub struct HollowUi {
    pub wall_mm: f64,
    pub infill: bool,
    pub infill_settings: rs_hollow::InfillSettings,
    /// Grid pitch of the hollowing (mm); `None` picks one from the wall.
    pub precision_mm: Option<f64>,
    /// Pockets smaller than this stay solid (mm³).
    pub min_pocket_mm3: f64,
    pub drain_diameter_mm: f64,
    /// Square drain holes instead of round ones.
    pub drain_square: bool,
    /// How far a drain hole reaches past the wall into the cavity (mm).
    pub drain_penetration_mm: f64,
    /// Automatic drain holes per pocket, their least spacing and their
    /// diameter (mm). The regions kept solid are each model's own
    /// (`SceneObject::hollow_blockers`).
    pub auto_holes: u32,
    pub auto_hole_spacing_mm: f64,
    pub auto_hole_diameter_mm: f64,
    pub blocker_diameter_mm: f64,
    pub blocker_shape: rs_hollow::BlockerShape,
    /// A drag with the keep-solid tool is painting (or, with Shift,
    /// erasing) solid regions, and whether it changed any yet (the drag
    /// is one undo step).
    pub painting: bool,
    pub painted: bool,
    /// The drain hole being dragged along its model's surface.
    pub moving_hole: Option<u64>,
    /// The drain hole last clicked: its model is selected, and Delete
    /// removes just this hole.
    pub picked_hole: Option<u64>,
    /// Unit shapes the blockers are drawn with (radius or half side 1).
    pub ball: Arc<Mesh>,
    pub cube: Arc<Mesh>,
    pub cylinder: Arc<Mesh>,
}

/// The hollowing and drain-hole settings remembered between launches
/// (the keep-solid regions belong to their models, so are not).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HollowPrefs {
    pub wall_mm: f64,
    pub infill: bool,
    /// 0 pillars, 1 lattice, 2 double lattice.
    pub infill_kind: u8,
    pub infill_interval_mm: f64,
    pub infill_density: f64,
    pub precision_mm: Option<f64>,
    pub min_pocket_mm3: f64,
    pub drain_diameter_mm: f64,
    pub drain_square: bool,
    pub drain_penetration_mm: f64,
    pub auto_holes: u32,
    pub auto_hole_spacing_mm: f64,
    pub auto_hole_diameter_mm: f64,
    pub blocker_diameter_mm: f64,
}

impl Default for HollowPrefs {
    fn default() -> Self {
        Self::of(&HollowUi::default())
    }
}

impl HollowPrefs {
    pub fn of(h: &HollowUi) -> Self {
        use rs_hollow::InfillType as T;
        Self {
            wall_mm: h.wall_mm,
            infill: h.infill,
            infill_kind: match h.infill_settings.kind {
                T::Pillars => 0,
                T::Lattice => 1,
                T::Lattice2x => 2,
            },
            infill_interval_mm: h.infill_settings.interval_mm,
            infill_density: h.infill_settings.density,
            precision_mm: h.precision_mm,
            min_pocket_mm3: h.min_pocket_mm3,
            drain_diameter_mm: h.drain_diameter_mm,
            drain_square: h.drain_square,
            drain_penetration_mm: h.drain_penetration_mm,
            auto_holes: h.auto_holes,
            auto_hole_spacing_mm: h.auto_hole_spacing_mm,
            auto_hole_diameter_mm: h.auto_hole_diameter_mm,
            blocker_diameter_mm: h.blocker_diameter_mm,
        }
    }

    /// Put these settings into `h`; a value out of its range (a file
    /// edited by hand) keeps what `h` has.
    pub fn apply(&self, h: &mut HollowUi) {
        use rs_hollow::InfillType as T;
        let set = |to: &mut f64, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                *to = v;
            }
        };
        set(&mut h.wall_mm, self.wall_mm, 0.1, 50.0);
        h.infill = self.infill;
        h.infill_settings.kind = match self.infill_kind {
            1 => T::Lattice,
            2 => T::Lattice2x,
            _ => T::Pillars,
        };
        set(
            &mut h.infill_settings.interval_mm,
            self.infill_interval_mm,
            0.5,
            100.0,
        );
        if self.infill_density > 0.0 && self.infill_density < 1.0 {
            h.infill_settings.density = self.infill_density;
        }
        match self.precision_mm {
            None => h.precision_mm = None,
            Some(p) if p.is_finite() && (0.01..=10.0).contains(&p) => h.precision_mm = Some(p),
            Some(_) => {}
        }
        set(&mut h.min_pocket_mm3, self.min_pocket_mm3, 0.0, 1e9);
        set(&mut h.drain_diameter_mm, self.drain_diameter_mm, 0.1, 100.0);
        h.drain_square = self.drain_square;
        set(
            &mut h.drain_penetration_mm,
            self.drain_penetration_mm,
            0.0,
            50.0,
        );
        h.auto_holes = self.auto_holes.min(64);
        set(
            &mut h.auto_hole_spacing_mm,
            self.auto_hole_spacing_mm,
            0.0,
            1000.0,
        );
        set(
            &mut h.auto_hole_diameter_mm,
            self.auto_hole_diameter_mm,
            limits::DRAIN_DIAMETER_MM.min,
            limits::DRAIN_DIAMETER_MM.max,
        );
        set(
            &mut h.blocker_diameter_mm,
            self.blocker_diameter_mm,
            0.1,
            500.0,
        );
    }
}

impl Default for HollowUi {
    fn default() -> Self {
        Self {
            // The defaults: wall 2.5 mm, automatic holes 3 per pocket, 2 mm wide,
            // 5 mm apart; keep-solid regions are cylinders.
            wall_mm: rs_hollow::DEFAULT_WALL_THICKNESS_MM,
            infill: false,
            infill_settings: rs_hollow::InfillSettings::default(),
            precision_mm: None,
            min_pocket_mm3: rs_hollow::DEFAULT_MIN_CAVITY_VOLUME_MM3,
            drain_diameter_mm: 3.0,
            drain_square: false,
            drain_penetration_mm: 1.0,
            auto_holes: rs_hollow::AUTO_HOLES_PER_POCKET,
            auto_hole_spacing_mm: rs_hollow::AUTO_HOLE_SPACING_MM,
            auto_hole_diameter_mm: rs_hollow::AUTO_HOLE_DIAMETER_MM,
            blocker_diameter_mm: 8.0,
            blocker_shape: rs_hollow::BlockerShape::default(),
            painting: false,
            painted: false,
            moving_hole: None,
            picked_hole: None,
            ball: Arc::new(rs_hollow::unit_ball(24, 12)),
            cube: Arc::new(rs_mesh::cuboid(
                Vec3::new(-1.0, -1.0, -1.0),
                Vec3::new(1.0, 1.0, 1.0),
            )),
            cylinder: Arc::new(rs_hollow::drain_hole(
                Vec3::new(0.0, 0.0, -1.0 + rs_hollow::HOLE_OUTSIDE_MARGIN_MM),
                Vec3::new(0.0, 0.0, 1.0),
                2.0,
                1.0,
                32,
            )),
        }
    }
}

impl HollowUi {
    /// The unit mesh a blocker of `shape` is drawn with.
    pub fn blocker_mesh(&self, shape: rs_hollow::BlockerShape) -> Arc<Mesh> {
        match shape {
            rs_hollow::BlockerShape::Ball => self.ball.clone(),
            rs_hollow::BlockerShape::Cube => self.cube.clone(),
            rs_hollow::BlockerShape::Cylinder => self.cylinder.clone(),
        }
    }

    pub fn settings(&self) -> rs_hollow::HollowSettings {
        rs_hollow::HollowSettings {
            wall_thickness_mm: self.wall_mm,
            resolution_mm: self.precision_mm,
            min_cavity_volume_mm3: self.min_pocket_mm3,
            infill: self.infill.then_some(self.infill_settings),
        }
    }
}

/// Hollowing settings as a model keeps them, to hollow it again the same way.
fn recipe_of(s: &rs_hollow::HollowSettings, t: &Mat4) -> rs_scene::HollowRecipe {
    use rs_hollow::InfillType as T;
    rs_scene::HollowRecipe {
        wall_mm: s.wall_thickness_mm,
        precision_mm: s.resolution_mm,
        min_pocket_mm3: s.min_cavity_volume_mm3,
        infill: s.infill.map(|f| rs_scene::InfillRecipe {
            kind: match f.kind {
                T::Pillars => 0,
                T::Lattice => 1,
                T::Lattice2x => 2,
            },
            interval_mm: f.interval_mm,
            density: f.density,
        }),
        transform: t.0,
    }
}

fn settings_of(r: &rs_scene::HollowRecipe) -> rs_hollow::HollowSettings {
    use rs_hollow::InfillType as T;
    rs_hollow::HollowSettings {
        wall_thickness_mm: r.wall_mm,
        resolution_mm: r.precision_mm,
        min_cavity_volume_mm3: r.min_pocket_mm3,
        infill: r.infill.map(|f| rs_hollow::InfillSettings {
            kind: match f.kind {
                1 => T::Lattice,
                2 => T::Lattice2x,
                _ => T::Pillars,
            },
            interval_mm: f.interval_mm,
            density: f.density,
        }),
    }
}

pub fn scene_shape(s: rs_hollow::BlockerShape) -> rs_scene::BlockerShape {
    match s {
        rs_hollow::BlockerShape::Ball => rs_scene::BlockerShape::Ball,
        rs_hollow::BlockerShape::Cube => rs_scene::BlockerShape::Cube,
        rs_hollow::BlockerShape::Cylinder => rs_scene::BlockerShape::Cylinder,
    }
}

pub fn hollow_shape(s: rs_scene::BlockerShape) -> rs_hollow::BlockerShape {
    match s {
        rs_scene::BlockerShape::Ball => rs_hollow::BlockerShape::Ball,
        rs_scene::BlockerShape::Cube => rs_hollow::BlockerShape::Cube,
        rs_scene::BlockerShape::Cylinder => rs_hollow::BlockerShape::Cylinder,
    }
}

/// Auto-orient settings shown in the Prepare panel.
pub struct OrientUi {
    pub preset: rs_orient::Preset,
    /// A scoring model used instead of the preset.
    pub model: Option<(String, Arc<dyn rs_orient::OrientModel>)>,
    /// The part stands on supports, lifted by `lift_mm`; otherwise it sits
    /// on the plate.
    pub on_supports: bool,
    pub lift_mm: f64,
    /// Model to give automatic supports once its orientation arrives
    /// (the one-click "orient and support").
    pub then_support: Option<u64>,
}

impl Default for OrientUi {
    fn default() -> Self {
        Self {
            preset: rs_orient::Preset::Balanced,
            model: None,
            on_supports: true,
            lift_mm: 5.0,
            then_support: None,
        }
    }
}

/// Result of background model work.
pub enum WorkResult {
    Hollowed {
        id: u64,
        inner: Option<Mesh>,
        summary: String,
        /// How it was hollowed, with the model's transform then.
        recipe: Box<rs_scene::HollowRecipe>,
        /// Hollowed again by itself for a new size: no undo step of its
        /// own, and dropped if the model changed meanwhile.
        again: bool,
    },
    Oriented {
        id: u64,
        rot: [f64; 3],
        lift_mm: f64,
        summary: String,
    },
    Supported {
        placed: Vec<crate::supports::AutoPlaced>,
        notes: crate::supports::AutoNotes,
        elapsed_s: f64,
        /// Placed afresh after a turn, scale or lift: part of that edit's
        /// undo step, not one of its own.
        follow_up: bool,
    },
    /// Supports checked on the plate at `version`.
    Checked {
        version: u64,
        models: Vec<crate::support_check::ModelCheck>,
    },
    Exported {
        path: std::path::PathBuf,
        result: Result<(), String>,
    },
    Failed(String),
}

pub fn apply_work_result(app: &mut App, r: WorkResult) {
    match r {
        WorkResult::Hollowed {
            id,
            inner,
            summary,
            recipe,
            again,
        } => {
            let t = Mat4(recipe.transform);
            if again
                && app
                    .scene
                    .object(id)
                    .is_none_or(|o| o.transform != t || o.hollow_recipe.is_none())
            {
                return;
            }
            if !again {
                app.checkpoint();
            }
            if let Some(o) = app.scene.object_mut(id) {
                o.hollow_recipe = inner.is_some().then_some(*recipe);
                o.hollow_inner = inner.map(Arc::new);
            }
            app.changed();
            app.message = Some((summary, false));
        }
        WorkResult::Oriented {
            id,
            rot,
            lift_mm,
            summary,
        } => {
            if let Some(mut p) = app.placements.get(&id).copied() {
                app.checkpoint();
                p.rot = rot;
                p.pos[2] = lift_mm;
                app.placements.insert(id, p);
                app.apply_placement(id);
            }
            app.message = Some((summary, false));
        }
        WorkResult::Supported {
            placed,
            notes,
            elapsed_s,
            follow_up,
        } => crate::supports::apply_auto(app, placed, notes, elapsed_s, follow_up),
        WorkResult::Checked { version, models } => {
            crate::support_check::finished(app, version, models)
        }
        WorkResult::Exported { path, result } => exported(app, path, result),
        WorkResult::Failed(e) => {
            app.orient.then_support = None;
            crate::magic::stop(app);
            app.message = Some((e, true));
        }
    }
}

pub(crate) fn start_orient(app: &mut App, ctx: &egui::Context, id: u64) {
    let (Some(o), Some(p)) = (app.scene.object(id), app.placements.get(&id).copied()) else {
        return;
    };
    // The object's mesh centred and scaled, before rotation: the frame the
    // placement's rotation applies in.
    let frame = Mat4::scale(Vec3::new(p.scale[0], p.scale[1], p.scale[2]))
        * Mat4::translation(Vec3::new(-p.center[0], -p.center[1], -p.center[2]));
    let mesh = o.mesh.clone();
    let model: Arc<dyn rs_orient::OrientModel> = match &app.orient.model {
        Some((_, m)) => m.clone(),
        None => Arc::new(rs_orient::Heuristic::preset(app.orient.preset)),
    };
    // Balanced is the standard rule (the way up leaving the least area
    // needing support); the other goals and a loaded model search.
    let method = if app.orient.model.is_none() && app.orient.preset == rs_orient::Preset::Balanced {
        rs_orient::Method::Standard
    } else {
        rs_orient::Method::Search
    };
    // Each way up is judged by every tip automatic supports would place,
    // before any are left out by "Keep tips needed above".
    let mut supports = crate::supports::auto_options(app);
    supports.keep_needed_above = None;
    let trial = rs_orient::TrialOptions {
        supports,
        goal: app.orient.preset,
    };
    let lift_mm = if app.orient.on_supports {
        app.orient.lift_mm
    } else {
        0.0
    };
    let room = fit_room(app, lift_mm);
    // Arranging keeps the tilt orienting chose (see `tilt_to_fit`): one
    // that fits no margin still fits the plate when anything does.
    let plate = rs_orient::Room {
        width: app.printer.size_x_mm,
        depth: app.printer.size_y_mm,
        ..room
    };
    app.work_job = Some(Job::spawn(
        "Finding the best orientation",
        ctx,
        move |ctl| {
            let opts = rs_orient::OrientOptions {
                method,
                model,
                lift_mm,
                trial: Some(trial),
                room: Some(room),
                ..Default::default()
            };
            let progress = |f: f64| ctl.set_progress(f);
            let mesh = mesh.transformed(&frame);
            match rs_orient::auto_orient(&mesh, &opts, &progress, ctl.cancel_flag()) {
                Ok(r) => WorkResult::Oriented {
                    id,
                    rot: {
                        let outline = rs_orient::Outline::of(&mesh);
                        if outline.turn_to_fit(&r.rotation, plate).is_some() {
                            r.euler_deg
                        } else {
                            outline
                                .fitting_rotation(&r.rotation, plate)
                                .map_or(r.euler_deg, |f| rs_orient::rotation::euler_deg(&f))
                        }
                    },
                    lift_mm,
                    summary: orient_summary(&r),
                },
                Err(e) => WorkResult::Failed(crate::i18n::trf("Auto-orient failed: {}", &[&e])),
            }
        },
    ));
}

/// One status line for an auto-orient result.
fn orient_summary(r: &rs_orient::OrientResult) -> String {
    let height = r.best.metrics.height_mm;
    match r.best.trial {
        Some(t) => {
            // Cups no orientation avoided: say so here, with the fix.
            let cups = match t.cups {
                0 => String::new(),
                1 => crate::i18n::tr(", 1 suction cup to vent (see Suction cups)").to_string(),
                n => crate::i18n::trf(", {} suction cups to vent (see Suction cups)", &[&n]),
            };
            let mut s = crate::i18n::trf(
                "Oriented: about {} supports ({} on the model), {} mm tall{}; \
                 {} orientations compared, the best {} tried with supports",
                &[
                    &t.supports,
                    &t.on_model,
                    &format!("{:.1}", height),
                    &cups,
                    &r.candidates_evaluated,
                    &r.trials,
                ],
            );
            // Why this way up: the as-loaded way kept unless another holds
            // the print measurably better.
            let given = r.original.trial.and_then(|g| g.safety);
            if let (Some(now), Some(was)) = (t.safety, given) {
                if r.best.rotation == r.original.rotation {
                    s.push_str(crate::i18n::tr(
                        "; kept as loaded: no other way up holds it measurably better",
                    ));
                } else if now.peak_peel_n < rs_orient::MEASURABLY_LESS * was.peak_peel_n {
                    s.push_str(&crate::i18n::trf(
                        "; the film's largest pull on supported parts {} N, as loaded {} N",
                        &[
                            &format!("{:.1}", now.peak_peel_n),
                            &format!("{:.1}", was.peak_peel_n),
                        ],
                    ));
                }
            }
            s
        }
        None => {
            // The standard rule's scores are the area needing supports.
            let (was, now) = match r.method {
                rs_orient::Method::Standard => (r.original.score, r.best.score),
                rs_orient::Method::Search => (
                    r.original.metrics.overhang_area_mm2,
                    r.best.metrics.overhang_area_mm2,
                ),
            };
            crate::i18n::trf(
                "Oriented ({}): overhangs {} to {} mm², {} mm tall, {} orientations compared",
                &[
                    &r.model,
                    &format!("{:.0}", was),
                    &format!("{:.0}", now),
                    &format!("{:.1}", height),
                    &r.candidates_evaluated,
                ],
            )
        }
    }
}

/// Pack every model on the plate. Models that do
/// not fit go to new plates, arranged there too.
pub fn arrange_plate(app: &mut App) {
    if app
        .scene
        .objects
        .iter()
        .any(|o| o.kind == ObjectKind::Model && o.visible)
    {
        app.checkpoint();
        arrange_and_report(app);
    }
}

/// The space a model may take: the build volume less the arrange margin
/// and half the spacing at each side, and less `lift_mm` under it.
pub fn fit_room(app: &App, lift_mm: f64) -> rs_orient::Room {
    let o = arrange_options(&app.settings.prefs);
    let edge = 2.0 * (o.margin_mm + o.spacing_mm * 0.5);
    rs_orient::Room {
        width: (app.printer.size_x_mm - edge).max(0.0),
        depth: (app.printer.size_y_mm - edge).max(0.0),
        height: (app.printer.size_z_mm - lift_mm.max(0.0)).max(0.0),
    }
}

/// Whether model `id` has supports.
pub fn has_supports(app: &App, id: u64) -> bool {
    let key = crate::supports::obj_key(id);
    app.scene
        .supports
        .iter()
        .any(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
}

/// Tilt the visible models without supports that fit the printer no
/// other way, as little as makes them fit with room for supports under
/// them (turning flat on the plate is left to arranging). One somebody
/// tilted already (in the Object panel, with the rotate tool, by an agent,
/// or by orienting it) keeps exactly that tilt. Returns the names of the
/// models tilted, and the ids of those that fit only with another tilt
/// than the one they were given. No undo step of its own.
fn tilt_to_fit(app: &mut App) -> (Vec<String>, Vec<u64>) {
    let room = fit_room(app, app.orient.lift_mm);
    // Arranging puts a model as big as the plate right up to its edge
    // (see `arrange_live`): one that fits there, some way round, stays
    // flat.
    let plate = rs_orient::Room {
        width: app.printer.size_x_mm,
        depth: app.printer.size_y_mm,
        ..room
    };
    let ids: Vec<u64> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible && app.placements.contains_key(&o.id))
        .map(|o| o.id)
        .collect();
    let (mut tilted, mut kept) = (Vec::new(), Vec::new());
    for id in ids {
        if has_supports(app, id) {
            continue;
        }
        let (Some(o), Some(mut p)) = (app.scene.object(id), app.placements.get(&id).copied())
        else {
            continue;
        };
        // Quick: a box that fits flat, some way round, needs no tilt.
        let size = o.world_bounds().size();
        let (long, short) = (size.x.max(size.y), size.x.min(size.y));
        let (w, d) = (plate.width.max(plate.depth), plate.width.min(plate.depth));
        if long <= w && short <= d && size.z <= plate.height {
            continue;
        }
        let frame = Mat4::scale(Vec3::new(p.scale[0], p.scale[1], p.scale[2]))
            * Mat4::translation(Vec3::new(-p.center[0], -p.center[1], -p.center[2]));
        let outline = rs_orient::Outline::of(&o.mesh.transformed(&frame));
        let now = rs_orient::rotation::from_euler_deg(p.rot);
        if outline.turn_to_fit(&now, plate).is_some() {
            continue;
        }
        // Up is no longer the model's own up: a tilt that was chosen.
        if now.0[2][2] < 1.0 - 1e-9 {
            kept.push(id);
            continue;
        }
        // Tilted, it keeps the margin when it can.
        let Some(r) = outline
            .fitting_rotation(&now, room)
            .or_else(|| outline.fitting_rotation(&now, plate))
        else {
            continue;
        };
        tilted.push(o.name.clone());
        p.rot = rs_orient::rotation::euler_deg(&r);
        app.placements.insert(id, p);
        app.apply_placement(id);
    }
    (tilted, kept)
}

/// Arrange the live plate, sending what does not fit to new plates, and
/// say what happened. Models without supports too big for the printer as
/// they stand are first tilted to fit, when they can be and nobody has
/// tilted them already. No undo step of its own.
pub fn arrange_and_report(app: &mut App) {
    arrange_and_say(app);
}

fn arrange_and_say(app: &mut App) {
    let count = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible)
        .count();
    let (tilted, kept) = tilt_to_fit(app);
    let tilt_note = (!tilted.is_empty()).then(|| {
        crate::i18n::trf(
            "Tilted {} to fit the printer: add supports before printing (Prepare everything does both)",
            &[&tilted.join(", ")],
        )
    });
    let unplaced = arrange_live(app);
    // Placed, yet still reaching past the printer (taller than it): too
    // big as well.
    let too_tall = crate::edit::outside_plate(app)
        .into_iter()
        .filter(|id| !unplaced.contains(id))
        .count();
    if unplaced.is_empty() && too_tall == 0 {
        let done = crate::i18n::trf("Arranged {} object(s)", &[&count]);
        app.message = Some(match tilt_note {
            Some(n) => (format!("{done}. {n}"), true),
            None => (done, false),
        });
        return;
    }
    let first_new = app.plates.count() + 1;
    let o = if unplaced.is_empty() {
        crate::plates::Overflow::default()
    } else {
        crate::plates::overflow(app, &unplaced)
    };
    let added = o.added;
    let moved = unplaced.len() - o.too_big - o.left;
    // Too big only the way somebody tilted them: said on their own.
    let outside = crate::edit::outside_plate(app);
    let kept: Vec<String> = kept
        .iter()
        .filter(|id| outside.contains(id))
        .filter_map(|id| app.scene.object(*id))
        .map(|o| o.name.clone())
        .collect();
    let too_big = (o.too_big + too_tall).saturating_sub(kept.len());
    let mut text = crate::i18n::tr("Arranged").to_string();
    match added {
        0 => {}
        1 => text.push_str(&crate::i18n::trf(
            "; {} object(s) went to plate {}",
            &[&moved, &first_new],
        )),
        _ => text.push_str(&crate::i18n::trf(
            "; {} object(s) went to plates {}-{}",
            &[&moved, &first_new, &(first_new + added - 1)],
        )),
    }
    if too_big > 0 {
        text.push_str(&crate::i18n::trf(
            "; {} object(s) are too big for the printer: scale or cut them (one without supports is tilted to fit when it can be)",
            &[&too_big],
        ));
    }
    if o.left > 0 {
        text.push_str(&crate::i18n::trf(
            "; {} object(s) stay where they were: Arrange makes at most {} new plates at a time, so arrange again for more",
            &[&o.left, &crate::plates::MAX_OVERFLOW_PLATES],
        ));
    }
    let warn = too_big > 0 || o.left > 0 || tilt_note.is_some() || !kept.is_empty();
    if let Some(n) = tilt_note {
        text.push_str(". ");
        text.push_str(&n);
    }
    if !kept.is_empty() {
        text.push_str(". ");
        text.push_str(&crate::i18n::trf(
            "{} does not fit the printer tilted as it is, and was left so: change its rotation, scale it or cut it",
            &[&kept.join(", ")],
        ));
    }
    app.message = Some((text, warn));
}

/// Arrange spacing and turning, from the preferences.
pub fn arrange_options(
    prefs: &crate::settings_ui::Preferences,
) -> rs_orient::arrange::ArrangeOptions {
    rs_orient::arrange::ArrangeOptions {
        spacing_mm: prefs.arrange_spacing_mm.max(0.0),
        rotations: if prefs.arrange_turn { 4 } else { 1 },
        ..Default::default()
    }
}

/// What each of the live plate's models `ids` covers of the plate, its
/// supports and (with `with_raft`) its raft included, in plate XY.
pub fn footprints(
    app: &mut App,
    ids: &[u64],
    with_raft: bool,
) -> Vec<rs_orient::arrange::ArrangeItem> {
    let owners: Vec<Option<u64>> = app
        .scene
        .supports
        .iter()
        .map(crate::supports::object_of)
        .collect();
    let built = crate::supports::built(app);
    let (supports, rafts) = (built.supports.clone(), built.rafts.clone());
    let world = Mat4::IDENTITY;
    ids.iter()
        .filter_map(|id| app.scene.object(*id))
        .map(|o| {
            let mut meshes: Vec<(&Mesh, &Mat4)> = vec![(&o.mesh, &o.transform)];
            meshes.extend(
                owners
                    .iter()
                    .zip(&supports)
                    .filter(|(owner, _)| **owner == Some(o.id))
                    .map(|(_, m)| (m.as_ref(), &world)),
            );
            meshes.extend(
                rafts
                    .iter()
                    .filter(|(owner, _)| with_raft && *owner == o.id)
                    .map(|(_, m)| (m.as_ref(), &world)),
            );
            rs_orient::arrange::ArrangeItem::from_meshes(&meshes)
        })
        .collect()
}

/// Pack the live plate's visible models; returns the ids that found no
/// room. No undo step or message of its own.
pub fn arrange_live(app: &mut App) -> Vec<u64> {
    let ids = arrangeable(app);
    if ids.is_empty() {
        return Vec::new();
    }
    // Holes cut out of a model go where it goes (found before it moves).
    let holes = crate::edit::free_holes_on(&app.scene, &ids);
    let result = arrange_plan(app, &ids);
    for (id, placement) in ids.iter().zip(&result.placements) {
        let Some(a) = placement else {
            continue;
        };
        let riders = holes.iter().filter(|(_, m)| m == id).map(|(h, _)| *h);
        for obj in std::iter::once(*id).chain(riders) {
            let Some(mut p) = app.placements.get(&obj).copied() else {
                continue;
            };
            let xy = a.apply([p.pos[0], p.pos[1]]);
            p.pos[0] = xy[0];
            p.pos[1] = xy[1];
            p.rot[2] += a.rotation_deg;
            app.placements.insert(obj, p);
            app.apply_placement(obj);
        }
    }
    result.unplaced.iter().map(|&i| ids[i]).collect()
}

/// The live plate's visible models, as [`arrange_live`] packs them.
fn arrangeable(app: &App) -> Vec<u64> {
    app.scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible && app.placements.contains_key(&o.id))
        .map(|o| o.id)
        .collect()
}

/// Where [`arrange_live`] would put models `ids` (in that order), moving
/// nothing.
fn arrange_plan(app: &mut App, ids: &[u64]) -> rs_orient::arrange::ArrangeResult {
    let items = footprints(app, ids, true);
    let plate = [app.printer.size_x_mm, app.printer.size_y_mm];
    let opts = arrange_options(&app.settings.prefs);
    let mut result = rs_orient::arrange::arrange(&items, plate, &opts);
    // What fits only closer to the plate's edge than the margin (a model
    // as long as the printer) may go there; alone, without the spacing
    // kept between models too. The layout that leaves the least footprint
    // over wins: a big model keeps the plate, and small ones beside it go
    // on to the next.
    let left = |r: &rs_orient::arrange::ArrangeResult| -> f64 {
        r.unplaced
            .iter()
            .map(|&i| rs_orient::arrange::area(&rs_orient::arrange::convex_hull(&items[i].points)))
            .sum()
    };
    if !result.unplaced.is_empty() {
        let mut tries = vec![rs_orient::arrange::ArrangeOptions {
            margin_mm: 0.0,
            ..opts
        }];
        if items.len() == 1 {
            tries.push(rs_orient::arrange::ArrangeOptions {
                margin_mm: 0.0,
                spacing_mm: 0.0,
                ..opts
            });
        }
        // Last, without rafts: a raft is cut back to the plate wherever its
        // model stands, so only the model and its supports must fit.
        let bare = footprints(app, ids, false);
        let last = *tries.last().unwrap_or(&opts);
        for (t, these) in tries
            .into_iter()
            .map(|t| (t, &items))
            .chain(std::iter::once((last, &bare)))
        {
            let next = rs_orient::arrange::arrange(these, plate, &t);
            if left(&next) < left(&result) {
                result = next;
            }
            if result.unplaced.is_empty() {
                break;
            }
        }
    }
    result
}

/// Whether arranging the plate (A) would bring everything on it inside
/// the printable area: something reaches outside now, nothing is too big
/// for the printer, and a dry run of [`arrange_live`] finds every model a
/// place on this plate. Kept per plate version; `false` while the rafts
/// it would weigh are still being made.
pub fn arrange_fits(app: &mut App) -> bool {
    let o = arrange_options(&app.settings.prefs);
    let key = [
        app.version,
        app.printer.size_x_mm.to_bits(),
        app.printer.size_y_mm.to_bits(),
        app.printer.size_z_mm.to_bits(),
        o.spacing_mm.to_bits(),
        u64::from(o.rotations),
    ];
    if let Some((k, fits)) = app.print_fixes.arrange_fits
        && k == key
    {
        return fits;
    }
    if !crate::supports::rafts_ready(app) {
        return false;
    }
    let outside = crate::edit::outside_now(app);
    let fits = !outside.is_empty() && outside.too_big.is_empty() && {
        let ids = arrangeable(app);
        let tall = app.printer.size_z_mm;
        !ids.is_empty()
            && ids
                .iter()
                .filter_map(|id| app.scene.object(*id))
                .all(|o| o.world_bounds().size().z <= tall)
            && arrange_plan(app, &ids).unplaced.is_empty()
    };
    app.print_fixes.arrange_fits = Some((key, fits));
    fits
}

/// Generated support and raft meshes in world coordinates.
pub fn support_meshes(app: &mut App) -> Vec<Arc<Mesh>> {
    crate::supports::slice_meshes(app)
}

/// A number field after its label, named by the label: under `heading`
/// (the id of the heading above several fields that share short labels),
/// by the heading too, so "X" under "Position" reads "Position X".
fn field_row(
    ui: &mut egui::Ui,
    heading: Option<egui::Id>,
    label: &str,
    field: impl egui::Widget,
) -> egui::Response {
    theme::field(ui, heading, label, field)
}

/// A labelled number kept to `lim`.
fn drag(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) -> bool {
    match card(label) {
        Some(topic) => drag_explained(ui, topic, label, v, lim, speed, suffix),
        None => drag_under(ui, None, label, v, lim, speed, suffix).changed(),
    }
}

/// The hover card of the number labelled `label` (by [`drag`]) on this
/// panel.
fn card(label: &str) -> Option<crate::explain::Topic> {
    use crate::explain::{Topic as T, Words as W};
    Some(T::Words(match label {
        "Strut spacing" => return Some(T::StrutSpacing),
        "Density" => return Some(T::InfillDensity),
        "Precision" => W::HollowPrecision,
        "Smallest pocket" => W::SmallestPocket,
        "Past the wall" => return Some(crate::explain::Topic::PastTheWall),
        "Solid size" => W::SolidSize,
        _ => return None,
    }))
}

/// [`drag`] whose row (label and value) shows `topic`'s card when hovered.
fn drag_explained(
    ui: &mut egui::Ui,
    topic: crate::explain::Topic,
    label: &str,
    v: &mut f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) -> bool {
    // The card shows over the label as over the value.
    let row = ui.scope(|ui| drag_under(ui, None, label, v, lim, speed, suffix));
    crate::explain::describe(&row.inner, topic);
    crate::explain::on_hover(row.response, topic);
    row.inner.changed()
}

/// [`drag`] under a heading (see [`field_row`]).
fn drag_under(
    ui: &mut egui::Ui,
    heading: Option<egui::Id>,
    label: &str,
    v: &mut f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) -> egui::Response {
    // Shown to 3 decimals: a value that rounds to nothing (-0.0, or
    // -0.0001 left by turning) shows as 0, not "-0".
    let mut shown = if v.abs() < 5e-4 { 0.0 } else { *v };
    let field = Field::new(&mut shown, lim)
        .speed(speed)
        .suffix(suffix)
        .decimals(3);
    let r = field_row(ui, heading, label, field);
    if r.changed() {
        *v = shown;
    }
    r
}

/// What the number fields of a section did this frame: one undo step
/// per typed value (or one an agent sets) and one per drag.
#[derive(Default)]
struct FieldEdits {
    typed: bool,
    drag_began: bool,
    drag_ended: bool,
}

impl FieldEdits {
    /// Note a field's response; whether its value changed.
    fn note(&mut self, r: &egui::Response) -> bool {
        self.typed |= r.changed() && !r.dragged() && !r.drag_stopped();
        self.drag_began |= r.drag_started();
        self.drag_ended |= r.drag_stopped();
        r.changed()
    }
}

// ----- Prepare ---------------------------------------------------------------

pub fn prepare(app: &mut App, ui: &mut egui::Ui) {
    let models = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model)
        .count();
    // A search shows settings only: not the start card, nor the list of
    // objects.
    let searching = crate::settings_search::active(ui);
    if models == 0 && !searching {
        theme::section(ui, "Start", |ui| {
            ui.label(tr(
                "Import a model (STL, OBJ, 3MF) or open a project (.rsproj).",
            ));
            ui.label(Text::muted(tr("You can also drop files on the window.")));
            if Button::new("Import…")
                .icon(Icon::Import)
                .attention()
                .wide()
                .show(ui)
                .clicked()
            {
                app.import_dialog();
            }
            crate::tips::card(app, ui);
        });
    }
    if models > 0 {
        prepare_everything(app, ui);
    }
    // 1. The models on the plate, and what the plate comes to.
    if !searching {
        theme::group(ui, |ui| {
            crate::objects::section(app, ui);
            plate_summary(app, ui);
        });
    }
    // 2. Where each model stands and how it is turned. The same sections,
    // order and controls with or without a model selected: with none, the
    // first model stands in for one, greyed out, its numbers blank.
    let selected = app.selected.filter(|id| app.placements.contains_key(id));
    let stand_in = selected.is_none().then(|| first_model(app)).flatten();
    let shown = selected.or(stand_in);
    if models > 0 {
        theme::section(ui, "Place and orient", |ui| {
            if selected.is_none() && !searching {
                ui.label(Text::muted(tr("Select a model to change these.")));
            }
            if let Some(id) = shown {
                for_model(app, ui, id, selected.is_none(), |app, ui| {
                    transform_section(app, ui, id);
                    orient_section(app, ui, id);
                });
            }
            arrange_part(app, ui);
            if let Some(id) = shown {
                for_model(app, ui, id, selected.is_none(), |app, ui| {
                    crate::model_ops::cut_part(app, ui);
                    crate::low_detail::panel(app, ui);
                    theme::info_fold(ui, "Object details", false, |ui| {
                        object_details(app, ui, id)
                    });
                });
            }
        });
    }
    // 3. Hollowing, with the holes that drain it.
    if let Some(id) = shown {
        for_model(app, ui, id, selected.is_none(), |app, ui| {
            hollow_section(app, ui, id);
        });
    }
    // 4. Supports: their kind, automatic, by hand, bracing, raft.
    crate::supports::panel(app, ui);
    // 5. What could spoil the print, and its fixes.
    if models > 0 {
        theme::section(ui, "Check and repair", |ui| {
            if let Some(id) = shown {
                for_model(
                    app,
                    ui,
                    id,
                    selected.is_none(),
                    crate::model_ops::repair_part,
                );
            }
            let ctx = ui.ctx().clone();
            crate::support_check::rows(app, ui, &ctx);
            crate::model_ops::cups_part(app, ui);
            crate::supports::build_notes(app, ui);
        });
    }
    // 6. Slicing: the resin it uses, and on to the Preview step.
    theme::section(ui, "Slice", |ui| {
        crate::settings_ui::resin_section(app, ui);
        if models > 0
            && crate::settings_search::item(ui, "Next: Preview", |ui| {
                Button::new("Next: Preview")
                    .icon(Icon::Slice)
                    .primary()
                    .wide()
                    .show(ui)
                    .on_hover_text(tr(
                        "Slice with your settings as they are and see it layer by layer (Tab)",
                    ))
                    .clicked()
            }) == Some(true)
        {
            app.screen = Screen::Preview;
        }
    });
    crate::plate_grid::frame_done(app);
}

/// The first model on the plate, to stand in for a selection.
fn first_model(app: &App) -> Option<u64> {
    app.scene
        .objects
        .iter()
        .find(|o| o.kind == ObjectKind::Model && app.placements.contains_key(&o.id))
        .map(|o| o.id)
}

/// Draw `add`, the controls of selected model `id`; with `standing_in`,
/// `id` is not selected but stands in for a selection: the controls are
/// greyed out with their numbers blank ([`crate::ui_kit::stand_in`]), and the
/// selection is as it was afterwards.
fn for_model(
    app: &mut App,
    ui: &mut egui::Ui,
    id: u64,
    standing_in: bool,
    add: impl FnOnce(&mut App, &mut egui::Ui),
) {
    if !standing_in {
        add(app, ui);
        return;
    }
    let was = app.selected.replace(id);
    crate::ui_kit::stand_in(ui, |ui| add(app, ui));
    app.selected = was;
}

/// The one-click way through the whole step, first in the panel: orient
/// and support every model that has no supports yet, arrange them and
/// slice.
fn prepare_everything(app: &mut App, ui: &mut egui::Ui) {
    theme::group(ui, |ui| {
        let busy = app.work_job.is_some() || crate::magic::running(app);
        let tip = crate::keymap::with_key(
            &app.settings.prefs.shortcuts,
            tr(
                "Start over with the recommended settings: every model oriented and \
                 supported again, the plate arranged and sliced. Your support, raft and \
                 hollowing changes go back to the recommended ones; one undo brings them back",
            ),
            crate::keymap::Action::PrepareAll,
        );
        if crate::settings_search::item(ui, "Prepare everything", |ui| {
            Button::new("Prepare everything")
                .icon(Icon::PrepareAll)
                .attention()
                .wide()
                .enabled(!busy)
                .show(ui)
                .on_hover_text(tip)
                .clicked()
        }) == Some(true)
        {
            crate::magic::start(app, ui.ctx());
        }
        crate::settings_search::extra(ui, |ui| {
            ui.label(Text::help(tr(
                "Orients, supports, arranges and slices every model. Or go step by step below.",
            )))
        });
    });
}

/// How tall the print is and about how long it takes, until the Preview
/// step slices it: under the Objects list.
fn plate_summary(app: &App, ui: &mut egui::Ui) {
    let height = app.scene.bounds().max.z;
    if !(height.is_finite() && height > 0.0) {
        return;
    }
    let est = rs_core::time::print_time_s(&app.resin, &rs_core::plan_layers(&app.resin, height));
    theme::row(ui, "Height", &crate::units::len(height, 2));
    theme::row(
        ui,
        "Print time",
        &crate::i18n::trf("about {}", &[&theme::duration(f64::from(est))]),
    );
}

/// Packing every model on the plate: part of Place and orient.
fn arrange_part(app: &mut App, ui: &mut egui::Ui) {
    theme::fold(ui, "Arrange", false, |ui| {
        let tip = crate::keymap::with_key(
            &app.settings.prefs.shortcuts,
            tr("Pack every model on the plate"),
            crate::keymap::Action::Arrange,
        );
        if Button::new("Arrange all objects")
            .icon(Icon::Arrange)
            .searched()
            .show(ui)
            .on_hover_text(tip)
            .clicked()
        {
            arrange_plate(app);
        }
        let prefs = &mut app.settings.prefs;
        let mut changed = drag_explained(
            ui,
            crate::explain::Topic::ArrangeSpacing,
            "Spacing",
            &mut prefs.arrange_spacing_mm,
            limits::ARRANGE_SPACING_MM,
            0.1,
            " mm",
        );
        changed |= crate::explain::on_hover(
            Checkbox::new(&mut prefs.arrange_turn, "Turn models to fit more")
                .searched()
                .show(ui),
            crate::explain::Topic::TurnModelsToFitMore,
        )
        .changed();
        if changed {
            app.settings.mark_prefs();
        }
    });
}

/// A section as [`theme::section`] draws it, whose title also names the
/// fields in it: the body gets the title's id, so "X" under "Position"
/// reads "Position X".
fn named_section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui, egui::Id)) {
    if crate::settings_search::active(ui) {
        theme::searched_part(ui, title, space::SECTION_GAP, body);
        return;
    }
    named_part(ui, title, body);
    theme::section_end(ui);
}

/// [`named_section`] as the last part of a fold, which ends with the gap.
fn named_part(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui, egui::Id)) {
    if crate::settings_search::active(ui) {
        theme::searched_part(ui, title, 0.0, body);
        return;
    }
    let heading = theme::named_group_title(ui, tr(title));
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        body(ui, heading);
    });
}

/// A row of one choice per axis after its label, flush right: "Mirror"
/// with X, Y and Z, each named by the row ("Mirror X").
fn axis_buttons(ui: &mut egui::Ui, label: &str, hint: impl Fn(&str) -> String) -> Option<usize> {
    let mut chosen = None;
    theme::field_row(ui, label, |ui, _| {
        // Right to left: Z first, so they read X, Y, Z.
        for (k, a) in ["X", "Y", "Z"].iter().enumerate().rev() {
            if theme::in_row(Button::words(*a).show(ui), label, a)
                .on_hover_text(hint(a))
                .clicked()
            {
                chosen = Some(k);
            }
        }
    });
    chosen
}

/// What an object's actions do, the less used ones in the "More…" menu
/// (every one inline in a search, so it finds each by name).
#[derive(Clone, Copy, PartialEq)]
enum ObjectAction {
    Duplicate,
    Delete,
    Copy,
    Group,
    Hide,
    Reset,
}

impl ObjectAction {
    fn label(self) -> &'static str {
        match self {
            Self::Duplicate => "Duplicate",
            Self::Delete => "Delete",
            Self::Copy => "Copy",
            Self::Group => "Group",
            Self::Hide => "Hide",
            Self::Reset => "Reset model",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Self::Duplicate => Icon::Duplicate,
            Self::Delete => Icon::Delete,
            Self::Copy => Icon::Copy,
            Self::Group => Icon::Group,
            Self::Hide => Icon::EyeOff,
            Self::Reset => Icon::ResetView,
        }
    }
    fn tip(self) -> Option<&'static str> {
        match self {
            Self::Group => Some("Merge the selected models into one"),
            Self::Reset => Some(
                "Back as it was when you opened it: its place, turn and size, in one step \
                 (Cmd+Z takes it back)",
            ),
            _ => None,
        }
    }
    fn run(self, app: &mut App, ctx: &egui::Context) {
        match self {
            Self::Duplicate => app.duplicate_selected(),
            Self::Delete => app.delete_selected(),
            Self::Copy => app.copy_selection(ctx),
            Self::Group => crate::model_ops::group_selected(app),
            Self::Hide => app.toggle_hidden(),
            Self::Reset => {
                app.reset_models();
            }
        }
    }
}

/// Duplicate and delete for every selected object, the rest (copy,
/// group, hide, reset) in a "More…" menu; and copies of them.
fn selection_actions(app: &mut App, ui: &mut egui::Ui) {
    use ObjectAction as A;
    let mut more = vec![A::Copy];
    if app.selection().len() > 1 {
        more.push(A::Group);
    }
    more.extend([A::Hide, A::Reset]);
    let chosen = std::cell::Cell::new(None);
    let show = |ui: &mut egui::Ui, a: A| {
        let r = Button::new(a.label()).icon(a.icon()).searched().show(ui);
        let r = match a.tip() {
            Some(t) => r.on_hover_text(tr(t)),
            None => r,
        };
        if r.clicked() {
            chosen.set(Some(a));
        }
    };
    if crate::settings_search::active(ui) {
        crate::settings_search::wrapped(ui, |ui| {
            for a in [A::Duplicate, A::Delete]
                .into_iter()
                .chain(more.iter().copied())
            {
                show(ui, a);
            }
        });
    } else {
        // Wrapping, so a narrow panel puts More… on the next line rather
        // than past its edge.
        crate::settings_search::wrapped(ui, |ui| {
            show(ui, A::Duplicate);
            show(ui, A::Delete);
            let menu = MoreMenu::new("More…").show(ui, |ui| {
                for &a in &more {
                    let r = Button::new(a.label()).icon(a.icon()).show(ui);
                    let r = match a.tip() {
                        Some(t) => r.on_hover_text(tr(t)),
                        None => r,
                    };
                    if r.clicked() {
                        chosen.set(Some(a));
                        ui.close();
                    }
                }
            });
            theme::in_row(menu.response, "Object", "More…")
                .on_hover_text(tr("Copy, group, hide, reset"));
        });
    }
    if let Some(a) = chosen.get() {
        a.run(app, ui.ctx());
    }
    theme::field_row(ui, "Number of copies", |ui, name| {
        if Button::new("Make copies")
            .icon(Icon::Duplicate)
            .searched()
            .show(ui)
            .on_hover_text(tr("Copies of the selection, then the plate is arranged"))
            .clicked()
        {
            let n = app.copies;
            app.make_copies(n);
        }
        let r = ui.add(Field::count(&mut app.copies, limits::COPIES));
        crate::explain::on_hover(r, crate::explain::Topic::Copies).labelled_by(name);
    });
}

/// The object's note, typed in place; saved with the project.
fn object_note(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let Some(mut note) = app.scene.object(id).map(|o| o.note.clone()) else {
        return;
    };
    if crate::ui_kit::standing_in() {
        note.clear();
    }
    let mut edited = false;
    theme::field_row(ui, "Note", |ui, name| {
        edited = TextField::new(&mut note)
            .hint("For you: what to remember about it")
            .width(ui.available_width())
            .show(ui)
            .labelled_by(name)
            .changed();
    });
    if edited && let Some(o) = app.scene.object_mut(id) {
        o.note = note;
        app.changed();
    }
}

/// Whether Print settings' Inside (dimmed or hollowed while slicing)
/// applies to the model (per-model 2D hollowing); set for
/// every selected model at once.
fn object_interior(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let Some(o) = app.scene.object(id).filter(|o| o.kind == ObjectKind::Model) else {
        return;
    };
    let mut on = o.interior;
    // With Inside solid, the card says why this changes nothing.
    let solid = app.settings.prefs.effects.interior == rs_core::InteriorMode::Solid;
    let r = Checkbox::new(&mut on, "Hollow inside while slicing")
        .searched()
        .show(ui);
    let off = solid.then_some("Inside in Print settings is Solid now, so every model prints solid");
    if !crate::explain::on_hover_off(
        r,
        crate::explain::Topic::Words(crate::explain::Words::HollowInsideWhileSlicing),
        off,
    )
    .changed()
    {
        return;
    }
    app.checkpoint();
    let mut ids = app.selection();
    if !ids.contains(&id) {
        ids.push(id);
    }
    for i in ids {
        if let Some(o) = app
            .scene
            .object_mut(i)
            .filter(|o| o.kind == ObjectKind::Model)
        {
            o.interior = on;
        }
    }
    app.changed();
}

/// Counts and problems of the object's mesh, and its supports.
fn object_details(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let Some(r) = app.mesh_report(id) else {
        return;
    };
    let key = crate::supports::obj_key(id);
    let supports = app
        .scene
        .supports
        .iter()
        .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
        .count();
    theme::row(ui, "Triangles", &r.triangles.to_string());
    theme::row(ui, "Vertices", &r.vertices.to_string());
    theme::row(
        ui,
        "Volume",
        &format!("{:.2} ml", r.signed_volume.abs() / 1000.0),
    );
    theme::row(ui, "Shells", &r.components.to_string());
    theme::row(ui, "Supports", &supports.to_string());
    let problems = [
        (r.boundary_loops, "hole(s) in the surface"),
        (r.inconsistent_edges, "edge(s) between flipped faces"),
        (
            r.non_manifold_edges,
            "edge(s) shared by more than two faces",
        ),
        (
            r.degenerate_triangles + r.duplicate_triangles,
            "broken or doubled face(s)",
        ),
    ];
    crate::settings_search::extra(ui, |ui| {
        let mut clean = true;
        for (n, what) in problems.into_iter().filter(|(n, _)| *n > 0) {
            clean = false;
            ui.label(Text::warn(format!("{n} {what}")));
        }
        if clean {
            ui.label(Text::ok(tr("No problems found")));
        } else {
            ui.label(Text::muted(tr("Repair (Model tools) fixes these")));
        }
    });
}

/// Margin kept from the build volume's walls when fitting a model to it.
const FIT_MARGIN: f64 = 0.98;

/// The uniform scale factor that makes an object of `size` fill `room`
/// (each in mm), keeping a small margin.
pub fn fit_factor(size: [f64; 3], room: [f64; 3]) -> f64 {
    let f = (0..3)
        .filter(|&k| size[k] > 1e-9)
        .map(|k| room[k].max(0.0) / size[k])
        .fold(f64::INFINITY, f64::min);
    if f.is_finite() { f * FIT_MARGIN } else { 1.0 }
}

fn transform_section(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let Some(mut p) = app.placements.get(&id).copied() else {
        return;
    };
    let name = if crate::ui_kit::standing_in() {
        tr("No model selected").to_string()
    } else {
        app.scene
            .object(id)
            .map(|o| o.name.clone())
            .unwrap_or_default()
    };
    let size = app
        .scene
        .object(id)
        .map(|o| o.world_bounds().size())
        .unwrap_or(Vec3::ZERO);
    let mut changed = false;
    // A button below, for every selected model (not only this one).
    let mut place = None;
    let mut edits = FieldEdits::default();
    let others = app.selection().len().saturating_sub(1);
    theme::section(ui, "Object", |ui| {
        // Its name; double-click (or F2) to type a new one, in its row of
        // the Objects list (one field for one name).
        let target = crate::rename::Target::Model(id);
        let rename = crate::settings_search::extra(ui, |ui| {
            let r = ui
                .add(egui::Label::new(Text::strong(&name)).sense(egui::Sense::click()))
                .on_hover_text(tr("Double-click to rename (F2)"));
            // A control agents find by the name, to double-click too; apart
            // from the Objects list's row of the same name.
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            theme::in_row(r, "Object", &name).double_clicked()
        });
        if rename == Some(true) {
            crate::rename::start(app, target);
        }
        if others > 0 && !crate::settings_search::active(ui) {
            ui.label(Text::muted(crate::i18n::trf(
                "and {} more selected: the buttons below act on all of them",
                &[&others],
            )));
        }
        theme::row(ui, "Size", &crate::units::size([size.x, size.y, size.z], 2));
        object_note(app, ui, id);
        if !app.scene.attached.contains_key(&id) {
            let mut hole = app
                .scene
                .object(id)
                .is_some_and(|o| o.kind == rs_scene::ObjectKind::Hole);
            if crate::explain::on_hover(
                Checkbox::new(&mut hole, "Cut out as a hole")
                    .searched()
                    .show(ui),
                crate::explain::Topic::Words(crate::explain::Words::CutOutAsAHole),
            )
            .changed()
            {
                crate::model_ops::set_hole(app, hole);
            }
        }
        selection_actions(app, ui);
    });
    let printer = [
        app.printer.size_x_mm,
        app.printer.size_y_mm,
        app.printer.size_z_mm,
    ];
    named_section(ui, "Position", |ui, at| {
        let at = Some(at);
        for (k, axis) in ["X", "Y"].into_iter().enumerate() {
            let lim = limits::position_mm(printer[k]);
            let field = Field::new(&mut p.pos[k], lim)
                .length()
                .speed(0.2)
                .why("a plate's size from the middle");
            let r = crate::explain::row(ui, crate::explain::Topic::Position, |ui| {
                field_row(ui, at, axis, field)
            });
            changed |= edits.note(&r);
        }
        let lim = limits::lift_height_mm(printer[2]);
        let field = Field::new(&mut p.pos[2], lim)
            .length()
            .speed(0.1)
            .why("the printer's build height");
        let r = crate::explain::row(ui, crate::explain::Topic::PositionLift, |ui| {
            field_row(ui, at, "Lift", field)
        });
        changed |= edits.note(&r);
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Centre")
                .icon(Icon::Fit)
                .searched()
                .show(ui)
                .clicked()
            {
                place = Some(PlaceAll::Centre);
            }
            if Button::new("Drop to plate")
                .icon(Icon::Plate)
                .searched()
                .show(ui)
                .clicked()
            {
                place = Some(PlaceAll::Drop);
            }
            if Button::new("File position")
                .icon(Icon::File)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Back where they are in the files they were loaded from, keeping \
                     their turn and size: parts made to fit together come back together",
                ))
                .clicked()
            {
                app.move_to_file_position();
            }
            if Button::new("Attach onto a model…")
                .icon(Icon::Model)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Then click a point of this model, and where it should touch another model",
                ))
                .clicked()
            {
                crate::attach::start(app);
            }
        });
    });
    named_section(ui, "Rotation", |ui, at| {
        let at = Some(at);
        for (k, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
            // Shown to 3 decimals, -0.0 as 0; a turn past a full one keeps
            // its direction (450° is 90°).
            let mut shown = if p.rot[k].abs() < 5e-4 { 0.0 } else { p.rot[k] };
            let field = Field::new(&mut shown, limits::TURN_DEG)
                .turn()
                .speed(1.0)
                .suffix("°")
                .decimals(3);
            let r = crate::explain::row(ui, crate::explain::Topic::Rotation, |ui| {
                field_row(ui, at, axis, field)
            });
            if edits.note(&r) {
                p.rot[k] = shown;
                changed = true;
            }
        }
        if let Some(k) = axis_buttons(ui, "Turn 90\u{b0}", |a| {
            crate::i18n::trf("Turn a quarter about the {} axis", &[&a])
        }) {
            app.rotate_selection_90(k, 1);
        }
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Reset rotation")
                .icon(Icon::Rotate)
                .searched()
                .show(ui)
                .clicked()
            {
                place = Some(PlaceAll::ResetRotation);
            }
            if Button::new("Lay flat…")
                .icon(Icon::LayFlat)
                .searched()
                .show(ui)
                .on_hover_text(tr("Then click the face that should rest on the plate"))
                .clicked()
            {
                app.tool = Tool::LayFlat;
            }
        });
    });
    named_section(ui, "Scale", |ui, at| {
        let at = Some(at);
        crate::explain::on_hover(
            Checkbox::new(&mut app.uniform_scale, "Uniform")
                .searched()
                .show(ui),
            crate::explain::Topic::Uniform,
        );
        let axes = ["X", "Y", "Z"];
        let dims = [size.x, size.y, size.z];
        // Each size stays within limits::SIZE_MM; so does the scale.
        let pct_lim: [Limit; 3] =
            std::array::from_fn(|k| limits::scale_pct(dims[k], p.scale[k].abs() * 100.0));
        if app.uniform_scale {
            let lim = pct_lim.iter().fold(Limit::new(0.0, f64::MAX), |l, a| {
                l.at_least(a.min).at_most(a.max)
            });
            let mut pct = p.scale[0] * 100.0;
            let r = crate::explain::row(ui, crate::explain::Topic::Scale, |ui| {
                drag_under(ui, None, "Scale", &mut pct, lim, 0.5, " %")
            });
            if edits.note(&r) {
                p.scale = [pct / 100.0; 3];
                changed = true;
            }
        } else {
            for (k, a) in axes.iter().enumerate() {
                let mut pct = p.scale[k] * 100.0;
                let r = crate::explain::row(ui, crate::explain::Topic::Scale, |ui| {
                    drag_under(ui, at, a, &mut pct, pct_lim[k], 0.5, " %")
                });
                if edits.note(&r) {
                    p.scale[k] = pct / 100.0;
                    changed = true;
                }
            }
        }
        // Size in mm: the same scale, set by the size you want.
        for (k, a) in axes.iter().enumerate() {
            let mut mm = dims[k];
            let field = Field::new(&mut mm, limits::SIZE_MM).length().speed(0.1);
            let r = crate::explain::words(ui, crate::explain::Words::Size, |ui| {
                field_row(ui, None, &crate::i18n::trf("Size {}", &[&a]), field)
            });
            if edits.note(&r) && dims[k] > 1e-9 {
                let f = mm / dims[k];
                if app.uniform_scale {
                    p.scale = p.scale.map(|v| v * f);
                } else {
                    p.scale[k] *= f;
                }
                changed = true;
            }
        }
        if let Some(k) = axis_buttons(ui, "Mirror", |a| {
            crate::i18n::trf("Mirror across the {} axis", &[&a])
        }) {
            app.mirror_selection(k);
        }
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Reset scale")
                .icon(Icon::Scale)
                .searched()
                .show(ui)
                .clicked()
            {
                place = Some(PlaceAll::ResetScale);
            }
            if Button::new("Fit to build volume")
                .icon(Icon::Scale)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Scale it as large as the printer can make it, centred on the plate",
                ))
                .clicked()
            {
                place = Some(PlaceAll::Fit);
            }
        });
    });
    // A button acts on every selected model, as one undo step.
    if let Some(what) = place {
        app.place_selection(what);
        return;
    }
    // One undo step per typed value or drag, not per frame.
    if edits.drag_began {
        app.end_drag_gesture();
        app.gesture = app.begin_gesture();
    }
    if changed && app.selected == Some(id) && app.placements.contains_key(&id) {
        if edits.typed {
            app.checkpoint();
        }
        app.placements.insert(id, p);
        app.apply_placement(id);
    }
    if edits.drag_ended {
        app.end_drag_gesture();
    }
}

fn orient_section(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let busy = app.work_job.is_some();
    theme::fold(ui, "Orientation", false, |ui| {
        theme::field_row(ui, "Goal", |ui, name| {
            let current = match &app.orient.model {
                Some((name, _)) => name.clone(),
                None => tr(app.orient.preset.label()).to_string(),
            };
            let r = Select::new("orient goal")
                .width(2.0 * size::VALUE_W)
                .selected_text(current)
                .show(ui, |ui| {
                    for p in rs_orient::Preset::ALL {
                        if crate::menus::option(
                            ui,
                            app.orient.model.is_none() && app.orient.preset == p,
                            tr(p.label()),
                        )
                        .clicked()
                        {
                            app.orient.preset = p;
                            app.orient.model = None;
                        }
                    }
                })
                .response;
            crate::explain::on_hover(r, crate::explain::Topic::Words(crate::explain::Words::Goal))
                .labelled_by(name);
        });
        crate::explain::on_hover(
            Checkbox::new(&mut app.orient.on_supports, "Raise on supports")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::RaiseOnSupports),
        );
        if app.orient.on_supports || crate::settings_search::shows_hidden(ui) {
            drag_explained(
                ui,
                crate::explain::Topic::ModelLift,
                "Lift",
                &mut app.orient.lift_mm,
                limits::LIFT_MM,
                0.1,
                " mm",
            );
        }
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Auto-orient")
                .icon(Icon::Orient)
                .enabled(!busy)
                .searched()
                .show(ui)
                .clicked()
            {
                start_orient(app, ui.ctx(), id);
            }
            if Button::new("Orient and support")
                .icon(Icon::AutoSupports)
                .enabled(!busy)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "One click: find the best orientation, raise the model, then place \
                     automatic supports and the raft",
                ))
                .clicked()
            {
                app.orient.on_supports = true;
                app.orient.lift_mm = app.orient.lift_mm.max(1.0);
                app.orient.then_support = Some(id);
                start_orient(app, ui.ctx(), id);
            }
        });
    });
}

fn hollow_section(app: &mut App, ui: &mut egui::Ui, id: u64) {
    let hollowed = app
        .scene
        .object(id)
        .is_some_and(|o| o.hollow_inner.is_some());
    let busy = app.work_job.is_some();
    theme::fold(
        ui,
        "Hollow and drain holes",
        app.tool == Tool::DrainHole,
        |ui| {
            object_interior(app, ui, id);
            drag_explained(
                ui,
                crate::explain::Topic::WallThickness,
                "Wall thickness",
                &mut app.hollow.wall_mm,
                limits::HOLLOW_WALL_MM,
                0.1,
                " mm",
            );
            crate::explain::on_hover(
                Checkbox::new(&mut app.hollow.infill, "Infill (struts inside)")
                    .searched()
                    .show(ui),
                crate::explain::Topic::Infill,
            );
            if app.hollow.infill || crate::settings_search::shows_hidden(ui) {
                let f = &mut app.hollow.infill_settings;
                crate::settings_search::along(ui, "Infill (struts inside)", |ui| {
                    ui.horizontal(|ui| {
                        use crate::explain::Topic;
                        for (kind, name, topic) in [
                            (
                                rs_hollow::InfillType::Pillars,
                                "Pillars",
                                Topic::InfillPillars,
                            ),
                            (
                                rs_hollow::InfillType::Lattice,
                                "Lattice",
                                Topic::InfillLattice,
                            ),
                            (
                                rs_hollow::InfillType::Lattice2x,
                                "Dense lattice",
                                Topic::InfillDense,
                            ),
                        ] {
                            let toggle = segmented::toggle(ui, f.kind == kind, name);
                            if crate::explain::on_hover(toggle, topic).clicked() {
                                f.kind = kind;
                            }
                        }
                    });
                });
                drag(
                    ui,
                    "Strut spacing",
                    &mut f.interval_mm,
                    limits::INFILL_SPACING_MM,
                    0.1,
                    " mm",
                );
                let mut pct = f.density * 100.0;
                if drag(
                    ui,
                    "Density",
                    &mut pct,
                    limits::INFILL_DENSITY_PCT,
                    0.5,
                    " %",
                ) {
                    f.density = pct / 100.0;
                }
                crate::settings_search::extra(ui, |ui| strut_note(ui, &app.hollow));
            }
            theme::fold(ui, "More hollowing settings", false, |ui| {
                let mut auto = app.hollow.precision_mm.is_none();
                if crate::explain::on_hover(
                    Checkbox::new(&mut auto, "Precision from the wall")
                        .searched()
                        .show(ui),
                    crate::explain::Topic::Words(crate::explain::Words::PrecisionFromTheWall),
                )
                .changed()
                {
                    app.hollow.precision_mm =
                        (!auto).then(|| rs_hollow::default_resolution_mm(app.hollow.wall_mm));
                }
                if let Some(p) = &mut app.hollow.precision_mm {
                    drag(ui, "Precision", p, limits::HOLLOW_PRECISION_MM, 0.01, " mm");
                }
                drag(
                    ui,
                    "Smallest pocket",
                    &mut app.hollow.min_pocket_mm3,
                    limits::SMALLEST_POCKET_MM3,
                    1.0,
                    " mm³",
                );
            });
            crate::settings_search::wrapped(ui, |ui| {
                let hollow = if hollowed { "Hollow again" } else { "Hollow" };
                if Button::new(hollow)
                    .icon(Icon::Hollow)
                    .enabled(!busy)
                    .searched()
                    .show(ui)
                    .clicked()
                {
                    start_hollow(app, ui.ctx(), id);
                }
                if hollowed
                    && Button::new("Make solid")
                        .icon(Icon::Model)
                        .searched()
                        .show(ui)
                        .clicked()
                {
                    app.checkpoint();
                    if let Some(o) = app.scene.object_mut(id) {
                        o.hollow_inner = None;
                        o.hollow_recipe = None;
                    }
                    app.changed();
                }
            });
            crate::settings_search::extra(ui, |ui| ui.add_space(space::SECTION_GAP));
            named_section(ui, "Drain holes", |ui, _| {
                drain_hole_settings(app, ui, id, hollowed)
            });
            named_part(ui, "Solid areas", |ui, _| keep_solid(app, ui, id));
        },
    );
}

/// How thick the infill struts come out, and a warning when they are too
/// thin for the hollowing grid to keep (they break up or vanish).
fn strut_note(ui: &mut egui::Ui, h: &HollowUi) {
    let s = h.settings();
    let (d, thin) = infill_struts(&s);
    let text = crate::i18n::trf("Struts {} mm thick", &[&format!("{d:.2}")]);
    if thin {
        ui.label(Text::warn(crate::i18n::trf(
            "{}: too thin to keep, so most go missing. Raise the density or the spacing",
            &[&text],
        )));
    } else {
        ui.label(Text::muted(text));
    }
}

/// Strut diameter (mm) of the infill `s` asks for, and whether it is too
/// thin for the hollowing grid (under two grid steps).
pub fn infill_struts(s: &rs_hollow::HollowSettings) -> (f64, bool) {
    let Some(f) = s.infill else {
        return (0.0, false);
    };
    let pitch = match f.kind {
        rs_hollow::InfillType::Lattice2x => 0.5 * f.interval_mm,
        _ => f.interval_mm,
    };
    let families = match f.kind {
        rs_hollow::InfillType::Pillars => 1.0,
        _ => 3.0,
    };
    let d = (2.0 * pitch * (f.density / (families * std::f64::consts::PI)).sqrt()).min(pitch);
    (d, d < 2.0 * s.effective_resolution_mm())
}

/// The drain holes of the Hollow fold: their size, placing them, and
/// the plugs that close them.
fn drain_hole_settings(app: &mut App, ui: &mut egui::Ui, id: u64, hollowed: bool) {
    crate::settings_search::along(ui, "Drain hole diameter", |ui| {
        ui.horizontal_wrapped(|ui| drain_presets(app, ui));
    });
    drain_hole_fields(app, ui, id, hollowed);
}

/// The drain hole sizes to pick from.
fn drain_presets(app: &mut App, ui: &mut egui::Ui) {
    for (name, d) in [
        ("Light", rs_hollow::HOLE_DIAMETER_LIGHT_MM),
        ("Medium", rs_hollow::HOLE_DIAMETER_MEDIUM_MM),
        ("Heavy", rs_hollow::HOLE_DIAMETER_HEAVY_MM),
    ] {
        let r = segmented::toggle(ui, (app.hollow.drain_diameter_mm - d).abs() < 1e-9, name);
        // Apart from the support types of the same names.
        let r = theme::in_row(r, "Drain holes", name);
        if crate::explain::on_hover(r, crate::explain::Topic::DrainHoleSizes).clicked() {
            app.hollow.drain_diameter_mm = d;
        }
    }
}

/// The drain holes' sizes and buttons.
fn drain_hole_fields(app: &mut App, ui: &mut egui::Ui, id: u64, hollowed: bool) {
    drag_explained(
        ui,
        crate::explain::Topic::DrainHoleDiameter,
        "Drain hole diameter",
        &mut app.hollow.drain_diameter_mm,
        limits::DRAIN_DIAMETER_MM,
        0.1,
        " mm",
    );
    drag(
        ui,
        "Past the wall",
        &mut app.hollow.drain_penetration_mm,
        limits::DRAIN_DEPTH_MM,
        0.1,
        " mm",
    );
    crate::explain::on_hover(
        Checkbox::new(&mut app.hollow.drain_square, "Square holes")
            .searched()
            .show(ui),
        crate::explain::Topic::SquareHoles,
    );
    let holes = crate::model_ops::drain_holes(app, id).len();
    if holes > 0 {
        // How loosely plugs fit (the hole offset):
        // depends on the printer and resin.
        let gap = &mut app.settings.prefs.plug_gap_mm;
        let r = crate::explain::row(ui, crate::explain::Topic::PlugGap, |ui| {
            theme::field(
                ui,
                None,
                "Plug gap",
                Field::new(gap, limits::PLUG_GAP_MM)
                    .speed(0.01)
                    .decimals(2)
                    .suffix(" mm"),
            )
        });
        if r.changed() {
            app.settings.mark_prefs();
        }
    }
    if hollowed {
        crate::explain::row(ui, crate::explain::Topic::NumberOfDrainHoles, |ui| {
            theme::field(
                ui,
                None,
                "Number of drain holes",
                Field::count(&mut app.hollow.auto_holes, limits::AUTO_HOLES),
            )
        });
        crate::explain::words(ui, crate::explain::Words::AutomaticHoleDiameter, |ui| {
            theme::field(
                ui,
                None,
                "Automatic hole diameter",
                Field::new(
                    &mut app.hollow.auto_hole_diameter_mm,
                    limits::DRAIN_DIAMETER_MM,
                )
                .speed(0.1)
                .decimals(1)
                .suffix(" mm"),
            )
        });
    }
    crate::settings_search::wrapped(ui, |ui| {
        let on = app.tool == Tool::DrainHole;
        let r = crate::settings_search::toggle(ui, on, Some(Icon::DrainHole), "Place drain holes");
        if crate::ui_kit::audit::not_a_setting(r, "a tool: clicks then place holes").clicked() {
            app.tool = if app.tool == Tool::DrainHole {
                Tool::Select
            } else {
                Tool::DrainHole
            };
        }
        if hollowed
            && Button::new("Add drain holes automatically")
                .icon(Icon::DrainHole)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Replaces the drain holes: at the lowest spots of each pocket, spaced apart, \
                     out through the floor, or through a side when the plate is below",
                ))
                .clicked()
        {
            auto_drain_holes(app, id);
        }
        if holes > 0
            && crate::settings_search::item(ui, "Make {} plug(s)", |ui| {
                Button::words(crate::i18n::trf("Make {} plug(s)", &[&holes]))
                    .show(ui)
                    .on_hover_text(tr(
                        "Printable plugs that close the drain holes after the print is drained",
                    ))
                    .clicked()
            }) == Some(true)
        {
            crate::model_ops::make_plugs(app, id);
        }
        if holes > 0
            && Button::new("Cut holes into the model")
                .icon(Icon::DrainHole)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Cut the drain holes into the model itself, for good: exported \
                     models and other programs then have them. Undo puts them back.",
                ))
                .clicked()
        {
            crate::model_ops::bake_holes(app, id);
        }
    });
    hole_list(app, ui, id);
}

/// Where the next hollowing keeps the model solid.
fn keep_solid(app: &mut App, ui: &mut egui::Ui, id: u64) {
    crate::settings_search::extra(ui, |ui| {
        ui.label(Text::muted(tr(
            "Keep solid: click or drag over the model where it must stay solid (a peg, a \
                 thin part); Shift+click or Shift+drag takes it away. Hollow again to apply.",
        )))
    });
    crate::settings_search::along(ui, "Solid size", |ui| {
        ui.horizontal_wrapped(|ui| {
            for shape in rs_hollow::BlockerShape::ALL {
                let r = segmented::toggle(ui, app.hollow.blocker_shape == shape, shape.name());
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::SolidShape),
                )
                .clicked()
                {
                    app.hollow.blocker_shape = shape;
                }
            }
        });
    });
    drag(
        ui,
        "Solid size",
        &mut app.hollow.blocker_diameter_mm,
        limits::SOLID_SIZE_MM,
        0.1,
        " mm",
    );
    crate::settings_search::wrapped(ui, |ui| {
        let r = crate::settings_search::toggle(ui, app.tool == Tool::Blocker, None, "Keep solid");
        if crate::ui_kit::audit::not_a_setting(r, "a tool: clicks then mark solid areas").clicked()
        {
            app.tool = if app.tool == Tool::Blocker {
                Tool::Select
            } else {
                Tool::Blocker
            };
        }
        let n = app.scene.object(id).map_or(0, |o| o.hollow_blockers.len());
        if n > 0
            && crate::settings_search::along(ui, "Keep solid", |ui| {
                Button::words(crate::i18n::trf("Clear {}", &[&n]))
                    .show(ui)
                    .clicked()
            }) == Some(true)
        {
            app.checkpoint();
            if let Some(o) = app.scene.object_mut(id) {
                o.hollow_blockers.clear();
            }
            app.changed();
            app.message = Some((tr("Hollow again to apply").into(), false));
        }
    });
}

/// A solid region at a clicked point, for the next hollowing of `model`
/// (one undo step).
pub fn add_blocker(app: &mut App, model: u64, point: Vec3) {
    if app
        .scene
        .object(model)
        .is_none_or(|o| o.kind != ObjectKind::Model)
    {
        return;
    }
    app.checkpoint();
    if !put_blocker(app, model, point) {
        app.drop_checkpoint();
    }
}

/// Add a solid region to `model` at `point` (no undo step); whether it could.
fn put_blocker(app: &mut App, model: u64, point: Vec3) -> bool {
    let r = app.hollow.blocker_diameter_mm / 2.0;
    let shape = scene_shape(app.hollow.blocker_shape);
    let Some(o) = app
        .scene
        .object_mut(model)
        .filter(|o| o.kind == ObjectKind::Model)
    else {
        return false;
    };
    let Some(b) = rs_scene::HollowBlocker::from_plate(point, r, shape, &o.transform) else {
        return false;
    };
    o.hollow_blockers.push(b);
    app.changed();
    app.message = Some((tr("Hollow again to keep this part solid").into(), false));
    true
}

/// While dragging: a solid region at `point` unless one of `model`'s
/// already covers most of it (the drag is one undo step, taken when it
/// starts).
pub fn paint_blocker(app: &mut App, model: u64, point: Vec3) {
    let r = app.hollow.blocker_diameter_mm / 2.0;
    let Some(o) = app.scene.object(model) else {
        return;
    };
    let covered = o.hollow_blockers.iter().any(|b| {
        let (c, size) = b.on_plate(&o.transform);
        (c - point).length() < 0.6 * r.min(size)
    });
    if !covered && put_blocker(app, model, point) {
        app.hollow.painted = true;
    }
}

/// Take away `model`'s solid regions that reach `point`, as one undo step
/// unless dragging (`in_drag`); how many went.
pub fn remove_blockers_at(app: &mut App, model: u64, point: Vec3, in_drag: bool) -> usize {
    let Some(o) = app.scene.object(model) else {
        return 0;
    };
    let t = o.transform;
    let reaches = |b: &rs_scene::HollowBlocker| {
        let (c, size) = b.on_plate(&t);
        (c - point).length() <= size
    };
    if !o.hollow_blockers.iter().any(reaches) {
        return 0;
    }
    if !in_drag {
        app.checkpoint();
    }
    let Some(o) = app.scene.object_mut(model) else {
        return 0;
    };
    let before = o.hollow_blockers.len();
    o.hollow_blockers.retain(|b| !reaches(b));
    let gone = before - o.hollow_blockers.len();
    app.hollow.painted = true;
    app.changed();
    app.message = Some((tr("Hollow again to apply").into(), false));
    gone
}

/// Blockers of `model` in plate coordinates.
fn world_blockers(app: &App, model: u64) -> Vec<rs_hollow::Blocker> {
    let Some(o) = app.scene.object(model) else {
        return Vec::new();
    };
    o.hollow_blockers
        .iter()
        .map(|b| {
            let (center, radius_mm) = b.on_plate(&o.transform);
            rs_hollow::Blocker {
                center,
                radius_mm,
                shape: hollow_shape(b.shape),
            }
        })
        .collect()
}

/// Hollow model `id` with the panel's settings.
pub(crate) fn start_hollow(app: &mut App, ctx: &egui::Context, id: u64) {
    let settings = app.hollow.settings();
    spawn_hollow(app, ctx, id, settings, false);
}

/// Hollow again, in the background, every hollowed model whose size
/// changed since (its walls no longer have the thickness it was hollowed
/// with), the same way it was hollowed. Call every frame.
pub fn rehollow_poll(app: &mut App, ctx: &egui::Context) {
    if app.work_job.is_some() || ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let stale = app.scene.objects.iter().find_map(|o| {
        let r = o.hollow_recipe.as_ref()?;
        (o.hollow_inner.is_some() && !r.holds_for(&o.transform)).then(|| (o.id, settings_of(r)))
    });
    if let Some((id, settings)) = stale {
        spawn_hollow(app, ctx, id, settings, true);
    }
}

fn spawn_hollow(
    app: &mut App,
    ctx: &egui::Context,
    id: u64,
    settings: rs_hollow::HollowSettings,
    again: bool,
) {
    let Some(o) = app.scene.object(id) else {
        return;
    };
    let (mesh, transform) = (o.mesh.clone(), o.transform);
    let blockers = world_blockers(app, id);
    let recipe = Box::new(recipe_of(&settings, &transform));
    let task = if again {
        "Hollowing again for the new size"
    } else {
        "Hollowing"
    };
    app.work_job = Some(Job::spawn(task, ctx, move |ctl| {
        // Hollow in plate space so the wall thickness is in real millimetres,
        // then bring the cavity back to the object's own coordinates.
        let world = mesh.transformed(&transform);
        let Some(inv) = transform.inverse_affine() else {
            return WorkResult::Failed(
                "Cannot hollow: the object's transform is degenerate".into(),
            );
        };
        let mut report = |f: f32| ctl.set_progress(f64::from(f));
        match rs_hollow::hollow_with_progress(
            &world,
            &settings,
            &blockers,
            &mut report,
            ctl.cancel_flag(),
        ) {
            Ok(r) if r.inner.triangles.is_empty() => WorkResult::Hollowed {
                id,
                inner: None,
                summary: tr("The model is too thin to hollow at this wall thickness").into(),
                recipe,
                again,
            },
            Ok(r) => WorkResult::Hollowed {
                id,
                summary: {
                    let ml = format!("{:.2}", r.cavity_volume_mm3 / 1000.0);
                    let mut m = if r.cavities == 1 {
                        crate::i18n::trf("Hollowed: {} ml removed, 1 cavity", &[&ml])
                    } else {
                        crate::i18n::trf(
                            "Hollowed: {} ml removed, {} cavities",
                            &[&ml, &r.cavities],
                        )
                    };
                    if again {
                        m = crate::i18n::trf("Size changed, so hollowed again: {}", &[&m]);
                    }
                    if r.infill_too_thin {
                        m = crate::i18n::trf(
                            "{}. The struts are too thin to keep: raise the density or the spacing",
                            &[&m],
                        );
                    }
                    m
                },
                inner: Some(r.inner.transformed(&inv)),
                recipe,
                again,
            },
            Err(e) => {
                let why = match e {
                    rs_hollow::HollowError::GridTooLarge { .. } => tr(
                        "Too fine for a model this big: raise Precision under More hollowing settings",
                    )
                    .to_string(),
                    e => crate::i18n::trf("Hollowing failed: {}", &[&e]),
                };
                if again {
                    // Its old cavity no longer has the walls it was made
                    // with: solid rather than wrong (and not tried again).
                    WorkResult::Hollowed {
                        id,
                        inner: None,
                        summary: crate::i18n::trf(
                            "Size changed and hollowing again failed, so the model is solid now: {}",
                            &[&why],
                        ),
                        recipe,
                        again,
                    }
                } else {
                    WorkResult::Failed(why)
                }
            }
        }
    }));
}

/// A drain hole through the wall at a clicked point, as a hole object.
/// Model `id`'s drain holes, each with its own width, depth and shape to
/// change in place.
fn hole_list(app: &mut App, ui: &mut egui::Ui, id: u64) {
    use crate::copy_settings::{HoleSettings, hole_settings, reshape_hole};
    let holes: Vec<(u64, HoleSettings)> = app
        .children_of(id)
        .into_iter()
        .filter_map(|h| app.scene.object(h))
        .filter(|h| h.kind == ObjectKind::Hole)
        .filter_map(|h| Some((h.id, hole_settings(&h.world_mesh())?)))
        .collect();
    if holes.is_empty() {
        return;
    }
    let problems: Vec<(u64, rs_hollow::HoleReach)> = crate::model_ops::current_hole_problems(app)
        .iter()
        .filter(|(_, m, _)| *m == id)
        .map(|(h, _, r)| (*h, *r))
        .collect();
    let title = if problems.is_empty() {
        crate::i18n::trf("Each drain hole ({})", &[&holes.len()])
    } else {
        crate::i18n::trf(
            "Each drain hole ({}, {} not draining)",
            &[&holes.len(), &problems.len()],
        )
    };
    // Open the list when a hole newly stops draining, so it is seen; it
    // can be closed again after.
    let seen = egui::Id::unique("drain hole problems seen").with(id);
    let now: Vec<u64> = problems.iter().map(|(h, _)| *h).collect();
    let fresh = ui
        .data(|d| d.get_temp::<Vec<u64>>(seen))
        .unwrap_or_default()
        != now;
    ui.data_mut(|d| d.insert_temp(seen, now));
    // The fold keeps its state by its title, which counts the holes: when
    // the count changes, an open list stays open.
    let list = egui::Id::unique("drain hole list shown").with(id);
    let (last_title, last_open) = ui
        .data(|d| d.get_temp::<(String, bool)>(list))
        .unwrap_or_default();
    let open = (fresh && !problems.is_empty()) || (last_open && last_title != title);
    let mut shown = false;
    theme::fold(ui, &title, open, |ui| {
        shown = true;
        for (k, (hole, was)) in holes.into_iter().enumerate() {
            let mut s = was;
            let heading = ui
                .label(Text::strong(crate::i18n::trf("Hole {}", &[&(k + 1)])))
                .id;
            if let Some((_, reach)) = problems.iter().find(|(h, _)| *h == hole) {
                ui.label(Text::warn(crate::model_ops::hole_problem_text(*reach)));
                if let rs_hollow::HoleReach::Short { short_mm } = *reach
                    && Button::words(crate::i18n::trf(
                        "Make hole {} reach the hollow",
                        &[&(k + 1)],
                    ))
                    .show(ui)
                    .on_hover_text(tr(
                        "Deepen the hole through the wall into the hollow inside",
                    ))
                    .clicked()
                {
                    crate::model_ops::deepen_hole(app, hole, short_mm);
                    return;
                }
            }
            let mut gesture = false;
            let mut size = |ui: &mut egui::Ui, label: &str, v: &mut f64, lim| {
                let field = Field::new(v, lim).speed(0.05).decimals(2).suffix(" mm");
                let topic = if label == "Width" {
                    crate::explain::Topic::HoleWidth
                } else {
                    crate::explain::Topic::HoleDepth
                };
                let r = crate::explain::row(ui, topic, |ui| {
                    theme::field(ui, Some(heading), label, field)
                });
                // One undo step per drag, or per typed change.
                gesture |= r.drag_started() || (r.changed() && !r.dragged());
            };
            size(ui, "Width", &mut s.diameter_mm, limits::DRAIN_DIAMETER_MM);
            size(ui, "Depth", &mut s.depth_mm, limits::DRAIN_DEPTH_MM);
            let mut square = s.sides == 4;
            let mut flipped = false;
            theme::field_row(ui, "Square", |ui, name| {
                let r = Checkbox::words(&mut square, "").show(ui);
                flipped = crate::explain::on_hover(r, crate::explain::Topic::HoleSquare)
                    .labelled_by(heading)
                    .labelled_by(name)
                    .changed();
            });
            if flipped {
                gesture = true;
                s.sides = if square { 4 } else { 32 };
            }
            if gesture {
                app.checkpoint();
            }
            if s != was {
                reshape_hole(app, hole, s);
            }
            if Button::words(crate::i18n::trf("Remove hole {}", &[&(k + 1)]))
                .show(ui)
                .clicked()
            {
                app.checkpoint();
                app.remove_with_children(hole);
                app.changed();
                return;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(list, (title, shown)));
}

/// Start dragging the drain hole under the world ray `o` + t·`dir`, if
/// there is one; one undo
/// step for the whole drag.
pub(crate) fn grab_drain_hole(app: &mut App, o: Vec3, dir: Vec3) {
    let Some((hole, _, _)) = app.pick(o, dir) else {
        return;
    };
    if app.scene.attached.contains_key(&hole)
        && app
            .scene
            .object(hole)
            .is_some_and(|h| h.kind == ObjectKind::Hole)
    {
        app.checkpoint();
        app.hollow.moving_hole = Some(hole);
    }
}

/// Move the dragged drain hole to where the world ray `o` + t·`dir` meets
/// its model, square to the surface there.
pub(crate) fn drag_drain_hole(app: &mut App, o: Vec3, dir: Vec3) {
    let Some(hole) = app.hollow.moving_hole else {
        return;
    };
    let Some(model) = app
        .scene
        .attached
        .get(&hole)
        .and_then(|m| app.scene.object(*m))
    else {
        return;
    };
    let (mesh, t) = (model.mesh.clone(), model.transform);
    let Some(inv) = t.inverse_affine() else {
        return;
    };
    let bvh = app.bvh_for(&mesh);
    if let Some(hit) = bvh.ray_cast(inv.transform_point(o), inv.transform_vector(dir), f64::MAX) {
        let n = crate::app::inv_transpose(&inv, mesh.face_normal(hit.triangle as usize));
        move_drain_hole(app, hole, t.transform_point(hit.point), n);
    }
}

/// Put drain hole `hole` where it enters its model at `point` (on the
/// plate), along the outward surface normal `normal`, keeping its size
/// and shape (no undo step of its own).
pub fn move_drain_hole(app: &mut App, hole: u64, point: Vec3, normal: Vec3) -> bool {
    use crate::copy_settings::{drain_hole_at, hole_settings};
    let Some(o) = app.scene.object(hole) else {
        return false;
    };
    let Some(mesh) =
        hole_settings(&o.world_mesh()).and_then(|s| drain_hole_at(o, point, -normal, s))
    else {
        return false;
    };
    if let Some(o) = app.scene.object_mut(hole) {
        o.mesh = Arc::new(mesh);
    }
    app.changed();
    true
}

/// A drain hole at `point` (world) on `model`'s surface, whose outward
/// normal there is `normal`: through the wall the model has there, and
/// "Past the wall" on (no deeper than a hole can be).
pub fn add_drain_hole(app: &mut App, model: u64, point: Vec3, normal: Vec3) {
    let past = app.hollow.drain_penetration_mm;
    let wall = hollow_solid(app, model)
        .and_then(|(bvh, from)| {
            let sides = if app.hollow.drain_square { 4 } else { 32 };
            rs_hollow::depth_to_hollow(
                &bvh,
                from,
                point,
                -normal,
                app.hollow.drain_diameter_mm,
                sides,
            )
        })
        // Not hollowed (or nothing behind): through the wall it will get.
        .unwrap_or(app.hollow.wall_mm);
    let depth = rs_hollow::drain_depth_through_wall(wall, past).min(rs_hollow::MAX_HOLE_DEPTH_MM);
    add_drain_hole_deep(app, model, point, normal, depth);
}

/// The printed solid of hollowed model `id` on the plate (its surface,
/// then its cavity's) and where the cavity's triangles start; `None` if
/// it is not hollowed.
fn hollow_solid(app: &App, id: u64) -> Option<(Bvh, u32)> {
    let o = app.scene.object(id)?;
    let inner = o.hollow_inner.as_ref()?;
    let mut m = o.world_mesh();
    let from = m.triangles.len() as u32;
    m.append(&inner.transformed(&o.transform));
    Some((Bvh::build(&m), from))
}

/// A drain hole `depth` mm deep at `point` (world) on `model`'s surface,
/// whose outward normal there is `normal`.
pub fn add_drain_hole_deep(app: &mut App, model: u64, point: Vec3, normal: Vec3, depth: f64) {
    if app
        .scene
        .object(model)
        .is_none_or(|o| o.kind != ObjectKind::Model)
    {
        return;
    }
    if drain_hole_mesh(app, point, normal, depth)
        .triangles
        .is_empty()
    {
        app.message = Some((tr("Could not place a drain hole there").into(), true));
        return;
    }
    app.checkpoint();
    place_drain_hole(app, model, point, normal, depth);
    app.changed();
}

fn drain_hole_mesh(app: &App, point: Vec3, normal: Vec3, depth: f64) -> Mesh {
    let sides = if app.hollow.drain_square { 4 } else { 32 };
    rs_hollow::drain_hole(point, -normal, app.hollow.drain_diameter_mm, depth, sides)
}

/// Attach a drain hole to `model` (no undo step of its own).
fn place_drain_hole(app: &mut App, model: u64, point: Vec3, normal: Vec3, depth: f64) {
    let hole = drain_hole_mesh(app, point, normal, depth);
    place_hole_mesh(app, model, &hole);
}

/// Attach drain hole `hole` (on the plate) to `model`, named by count
/// (no undo step of its own).
fn place_hole_mesh(app: &mut App, model: u64, hole: &Mesh) {
    if hole.triangles.is_empty() {
        return;
    }
    let n = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Hole)
        .count()
        + 1;
    let keep = app.selected;
    crate::model_ops::attach_hole(app, model, &crate::i18n::trf("Drain hole {}", &[&n]), hole);
    app.selected = keep;
}

/// Automatic drain holes for every pocket of hollowed model `id`, in
/// place of its drain holes: at each pocket's lowest spots, out of the model by
/// the shortest way the plate does not close (one undo step).
pub(crate) fn auto_drain_holes(app: &mut App, id: u64) {
    let Some(o) = app.scene.object(id) else {
        return;
    };
    let Some(inner) = o.hollow_inner.as_ref().map(|m| m.transformed(&o.transform)) else {
        return;
    };
    let outer = o.world_mesh();
    let h = &app.hollow;
    let (d, sides) = (h.auto_hole_diameter_mm, if h.drain_square { 4 } else { 32 });
    let plan = rs_hollow::plan_drain_holes(
        &outer,
        &inner,
        &rs_hollow::AutoHoles {
            per_pocket: h.auto_holes,
            spacing_mm: h.auto_hole_spacing_mm,
            diameter_mm: d,
            sides,
            past_wall_mm: h.drain_penetration_mm,
            plate_z: 0.0,
        },
    );
    if plan.holes.is_empty() {
        app.message = Some((
            tr("The plate closes every way out of the hollow: raise the model on supports, then add drain holes").into(),
            true,
        ));
        return;
    }
    app.checkpoint();
    let old: Vec<u64> = crate::model_ops::drain_hole_ids(app, id);
    for hole in old {
        app.remove_with_children(hole);
    }
    for p in &plan.holes {
        let mesh = rs_hollow::drain_hole(p.entry, p.inward, d, p.depth_mm, sides);
        place_hole_mesh(app, id, &mesh);
    }
    app.changed();
    app.message = Some(if plan.sealed_pockets > 0 {
        (
            crate::i18n::trf(
                "Added {} drain hole(s); the plate closes every way out of {} pocket(s): raise the model on supports",
                &[&plan.holes.len(), &plan.sealed_pockets],
            ),
            true,
        )
    } else {
        (
            crate::i18n::trf("Added {} drain hole(s)", &[&plan.holes.len()]),
            false,
        )
    });
}

// ----- Export ----------------------------------------------------------------

fn is_fresh(app: &App) -> bool {
    current_slice(app).is_some()
}

/// The slice of the plate as it is now: none once the plate changed
/// since its last slice, so an out-of-date slice never shows as the
/// print (its layers, the layer bar, the simulator) while the new one is
/// made.
pub fn current_slice(app: &App) -> Option<&crate::slicing::Sliced> {
    app.sliced.as_ref().filter(|s| s.version == app.version)
}

/// Start slicing the live plate. A plate with anything outside the
/// printable volume is not sliced (P refuses it the same way): the reason
/// comes back, and the plate as it is counts as failed, so nothing waits
/// for its slice until it changes.
pub fn start_slice(app: &mut App, ctx: &egui::Context) -> Result<(), String> {
    if app.slice_job.is_some() {
        return Ok(());
    }
    app.note_slice_inputs();
    let supports = support_meshes(app);
    if let Some(why) = crate::edit::outside_now(app).refusal() {
        app.slice_failed = Some(app.version);
        return Err(why);
    }
    let input = SliceInput::from_scene(
        app.version,
        &app.scene,
        &supports,
        &app.printer,
        &app.resin,
        app.settings.slice_settings(),
    );
    app.slice_for = app.version;
    app.slice_job = Some(slicing::spawn(ctx, input));
    Ok(())
}

/// Whether the Preview step has a slice to start, or one waiting for
/// supports to be re-seated or for Prepare everything to end: it slices as soon as the plate changes while
/// the step is open (a failed slice waits for a change: its message says
/// what to fix; a cancelled one for a change, "Slice again" or the step
/// opened again).
pub fn slice_due(app: &App) -> bool {
    app.screen == Screen::Preview
        && app
            .scene
            .objects
            .iter()
            .any(|o| o.kind == ObjectKind::Model && o.visible)
        && !is_fresh(app)
        && app.slice_job.is_none()
        && app.slice_failed != Some(app.version)
        && app.slice_cancelled != Some(app.version)
        // Prepare everything slices once, at its end.
        && !crate::magic::running(app)
}

/// Each frame, with or without the side panels: on the Preview step, keep
/// the slice of the plate as it is now.
pub fn keep_sliced(app: &mut App, ctx: &egui::Context) {
    // A setting changed this frame makes the slice out of date now.
    app.note_slice_inputs();
    let preview = app.screen == Screen::Preview;
    // The plate changed while it was being sliced: that slice is of no
    // use, and is dropped. On Prepare at once, so the edits have the
    // computer to themselves; on Preview for one of the plate as it is
    // now, once a drag ends. A slice of the plate unchanged goes on, also
    // on Prepare: back on Preview it is ready.
    if app.slice_job.is_some()
        && app.slice_for != app.version
        && !(preview && ctx.input(|i| i.pointer.any_down()))
        && !crate::magic::running(app)
        && !crate::batch::is_running(app)
        && app.plate_export.is_none()
        && let Some(stale) = app.slice_job.take()
    {
        stale.cancel();
    }
    // Leaving the step forgets a cancel: back on it, it slices again.
    if !preview {
        app.slice_cancelled = None;
        return;
    }
    // Once supports waiting to be re-seated on a moved model have been,
    // and the rafts are made.
    if slice_due(app) && app.supports.reseat.is_empty() && crate::supports::rafts_ready(app) {
        // A refusal is said in the Export section.
        let _ = start_slice(app, ctx);
    }
}

pub fn export(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let has_model = app
        .scene
        .objects
        .iter()
        .any(|o| o.kind == ObjectKind::Model && o.visible);
    let fresh = is_fresh(app);
    let mut problems = print_checks(app);
    // Every check, the refusal too, for the brief "Copy for AI" copies.
    let all_checks = problems.clone();
    // Why the plate is not sliced takes the slice's place, not a line in
    // the checks.
    let refusal = crate::edit::outside_now(app).refusal();
    let refusal_fix = problems
        .iter()
        .find(|p| Some(&p.text) == refusal.as_ref())
        .and_then(|p| p.fix);
    problems.retain(|p| Some(&p.text) != refusal.as_ref());
    // Removed supports stay outlined a moment after a repair.
    if app.print_fixes.outline().is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    theme::info(ui, "Print summary", |ui| {
        if let Some(s) = app.sliced.as_ref().filter(|_| fresh) {
            theme::row_hint(
                ui,
                "Print time",
                &theme::duration(f64::from(s.print_time_s)),
                &s.time_breakdown(),
            );
            theme::row(ui, "Layers", &s.layers.len().to_string());
            theme::row(
                ui,
                "Height",
                &crate::units::len(s.layers.last().map_or(0.0, |l| l.top_z_mm), 2),
            );
            theme::row(ui, "Resin", &format!("{:.2} ml", s.volume_mm3 / 1000.0));
            s.result_rows(ui);
            theme::row(
                ui,
                "File size",
                &format!("{:.1} MB", s.goo.len() as f64 / 1e6),
            );
            if s.open_contour_layers > 0 {
                ui.label(Text::warn(crate::i18n::trf(
                    "{} layer(s) had gaps in the model surface; they were closed automatically",
                    &[&s.open_contour_layers],
                )));
            }
        } else if app.slice_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Slicing…"));
            });
        } else if !has_model {
            ui.label(Text::muted(tr("Add a model to slice.")));
        } else if let Some(why) = &refusal {
            ui.label(Text::error(why));
            // Arranging would bring everything in: one click.
            if let Some(fix) = refusal_fix
                && Button::words(fix.label(&app.settings.prefs.shortcuts)).icon(Icon::Arrange).show(ui)
                    .on_hover_text(tr(
                        "Pack every model on the plate so all of it, supports and raft too, fits; Undo puts them back",
                    ))
                    .clicked()
            {
                crate::print_fixes::run(app, &[fix]);
            }
        } else if app.slice_cancelled == Some(app.version) {
            ui.label(Text::muted(tr("Slicing was cancelled")));
            if Button::new("Slice again")
                .icon(Icon::Slice)
                .show(ui)
                .clicked()
            {
                app.slice_cancelled = None;
                // A refusal shows on the next frame, above.
                let _ = start_slice(app, &ctx);
            }
        }
        theme::row(ui, "Printer", &app.printer.name);
        let ending = format!(".{}", crate::print_files::ending(&app.printer));
        theme::row(ui, "Format", &ending);
        if !problems.is_empty() {
            theme::status_card(
                ui,
                color::Status::Attention,
                "Check before printing",
                |ui| {
                    let mut asked = Vec::new();
                    for p in &problems {
                        ui.label(format!("• {}", p.text));
                        if let Some(fix) = p.fix
                            && Button::words(fix.label(&app.settings.prefs.shortcuts)).icon(Icon::Repair).show(ui)
                                .on_hover_text(tr(
                                    "Mend it now: the supports and holes it changes show on the model, and Undo puts them back",
                                ))
                                .clicked()
                        {
                            asked.push(fix);
                        }
                    }
                    let all: Vec<crate::print_fixes::Fix> =
                        problems.iter().filter_map(|p| p.fix).collect();
                    if all.len() > 1
                        && Button::new("Repair all")
                            .icon(Icon::Repair)
                            .show(ui)
                            .on_hover_text(tr(
                                "Mend every problem above that has a fix, as one step",
                            ))
                            .clicked()
                    {
                        asked = all;
                    }
                    if !asked.is_empty() {
                        crate::print_fixes::run(app, &asked);
                    }
                    copy_for_ai(app, ui, &all_checks);
                },
            );
        }
    });
    theme::section(ui, "Export", |ui| export_actions(app, ui, fresh));
    layers(app, ui);
}

/// "Copy for AI" under the checks: copies [`crate::check_brief`]'s brief,
/// which an AI assistant can act on (with the app's agent tools), and says
/// "Copied" a moment after.
fn copy_for_ai(app: &App, ui: &mut egui::Ui, checks: &[PrintCheck]) {
    let id = egui::Id::unique("check-brief-copied");
    let now = ui.input(|i| i.time);
    let since: Option<f64> = ui.data(|d| d.get_temp(id));
    let copied = since.is_some_and(|t| now - t < crate::problems::COPIED_SECS);
    let words = if copied { "Copied" } else { "Copy for AI" };
    let r = Button::new(words)
        .icon(Icon::Copy)
        .look(Look::Plain)
        .show(ui)
        .accessible_name(tr("Copy for AI"))
        .on_hover_text(tr(
            "Copy these problems, the settings behind them and the app's tools that mend them, to paste into an AI assistant that can fix them",
        ));
    if copied {
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_value(tr("Copied")));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(
                crate::problems::COPIED_SECS,
            ));
    }
    if r.clicked() {
        ui.ctx().copy_text(crate::check_brief::write(app, checks));
        ui.data_mut(|d| d.insert_temp(id, now));
    }
}

/// The Preview panel's ways out: the main action first (sending to the
/// connected printer, else the print file; only one of them is coloured),
/// then the others and the export folder.
fn export_actions(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    // Every way out as wide as the main one, in one column, so the box's
    // right edge is not ragged.
    ui.with_layout(
        egui::Layout::top_down_justified(egui::Align::Center),
        |ui| export_buttons(app, ui, fresh),
    );
    export_folder(app, ui);
}

fn export_buttons(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    let prusa = crate::prusa_link::chosen(app);
    let elegoo = !prusa
        && app
            .printer
            .network
            .is_elegoo(crate::print_files::format_of(&app.printer).id);
    // A printer connected that is not the one chosen: the send is blocked,
    // and switching back is the main action.
    let other = crate::printer_match::mismatch(app);
    if let Some(m) = &other {
        wrong_printer(app, ui, m);
    }
    let send_first = elegoo && app.printer_ui.selected.is_some() && other.is_none();
    if send_first {
        elegoo_send(app, ui, fresh);
    }
    // Only one main action: sending, or switching back to send.
    let to_file = if send_first || other.is_some() {
        Button::new("Export slices to file")
            .icon(Icon::SaveFile)
            .enabled(fresh)
            .show(ui)
    } else {
        Button::new("Export slices to file")
            .icon(Icon::SaveFile)
            .primary()
            .wide()
            .enabled(fresh)
            .show(ui)
    };
    if to_file
        .on_hover_text(crate::keymap::with_key(
            &app.settings.prefs.shortcuts,
            tr("Save the print file where you choose"),
            crate::keymap::Action::ExportSlices,
        ))
        .clicked()
    {
        export_dialog(app);
    }
    let ending = crate::print_files::ending(&app.printer);
    if let Some(path) = save_to_folder_button(app, ui, fresh, &format!(".{ending}")) {
        write_slices(app, &path);
    }
    crate::usb::row(app, ui, fresh);
    if app.plates.count() > 1 {
        match crate::plates::export_status(app) {
            Some(status) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(status);
                });
            }
            None => {
                if Button::words(crate::i18n::trf(
                    "Export all {} plates…",
                    &[&app.plates.count()],
                ))
                .icon(Icon::Plate)
                .show(ui)
                .on_hover_text(tr("One print file per plate, into a folder you choose"))
                .clicked()
                {
                    let dialog = in_export_folder(
                        app,
                        rfd::AsyncFileDialog::new()
                            .set_title(tr("Folder for the plates' print files")),
                    );
                    crate::file_window::ask(
                        &mut app.file_window,
                        dialog,
                        crate::file_window::Pick::Folder,
                        |app, _, mut d| crate::plates::export_all(app, d.remove(0)),
                    );
                }
            }
        }
    }
    if prusa {
        crate::prusa_link::send_button(app, ui, fresh);
    } else if elegoo {
        if !send_first && other.is_none() {
            elegoo_send(app, ui, fresh);
        }
    } else if !app.settings.prefs.network_printer.brand.is_empty() {
        crate::net_printers::send_button(app, ui, fresh);
    }
    crate::usb_print::print_button(app, ui, fresh);
    crate::external::row(app, ui);
}

/// The Export panel when the connected printer is not the printer chosen:
/// Send blocked, why, and a one-click switch back to a printer profile that
/// fits the connected printer (with the resin last used with it).
fn wrong_printer(app: &mut App, ui: &mut egui::Ui, m: &crate::printer_match::Mismatch) {
    Button::new("Send wirelessly to 3D printer")
        .icon(Icon::SendToPrinter)
        .enabled(false)
        .show(ui)
        .on_disabled_hover_text(m.why());
    // Left-aligned: the column's justified layout would spread the words.
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.add(egui::Label::new(Text::warn(m.why())).wrap());
    });
    crate::printer_match::switch_back_button(app, ui, m);
}

/// The Export panel's button for sending to an Elegoo printer: the main
/// action once a printer is connected; before that, a plain button that
/// opens the 3D Printer tab to find it.
fn elegoo_send(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    let ctx = ui.ctx().clone();
    let connected = app.printer_ui.selected.is_some();
    let uploading = crate::printer_ui::uploading(&app.printer_ui);
    let text = "Send wirelessly to 3D printer";
    let enabled = fresh && !uploading;
    let send = if connected {
        Button::new(text)
            .icon(Icon::SendToPrinter)
            .attention()
            .wide()
            .enabled(enabled)
            .show(ui)
    } else {
        Button::new(text)
            .icon(Icon::SendToPrinter)
            .enabled(enabled)
            .show(ui)
    };
    let clicked = send
        .on_hover_text(tr(if connected {
            "Send the print file to the printer over the network"
        } else {
            "No printer connected yet: opens the 3D Printer tab to find it"
        }))
        .clicked();
    if !clicked {
        return;
    }
    if !connected {
        app.screen = Screen::Printer;
        return;
    }
    if let Some(s) = &app.sliced {
        // Sends the file in the printer's own format over Elegoo's protocol.
        let format = crate::print_files::format_of(&app.printer);
        let name = format!("{}.{}", print_stem(app), format.ending);
        let printer = app.printer.clone();
        app.printer_ui
            .upload(&ctx, name, s.goo.clone(), format, printer);
        app.screen = Screen::Printer;
    }
}

/// What would likely spoil the print, in words (checks before export).
/// Empty when nothing is found.
/// The exposures the printer's file type cannot hold exactly (some hold
/// whole seconds only), and what it will hold instead.
fn stored_exposure_checks(app: &App) -> Vec<String> {
    let format = crate::print_files::format_of(&app.printer);
    let [bottom, normal] =
        [app.resin.bottom.exposure_s, app.resin.normal.exposure_s].map(|s| s as f32);
    let Some([bottom_held, normal_held]) =
        crate::print_files::stored_exposures(format, bottom, normal)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if bottom_held != bottom {
        out.push(crate::i18n::trf(
            "{} files hold the bottom exposure as {} s, not {} s",
            &[&format.name, &bottom_held, &bottom],
        ));
    }
    if normal_held != normal {
        out.push(crate::i18n::trf(
            "{} files hold the exposure as {} s, not {} s",
            &[&format.name, &normal_held, &normal],
        ));
    }
    out
}

pub fn export_checks(app: &mut App) -> Vec<String> {
    print_checks(app).into_iter().map(|c| c.text).collect()
}

/// One thing "Check before printing" finds, and the repair that mends it
/// when there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintCheck {
    pub text: String,
    pub fix: Option<crate::print_fixes::Fix>,
}

/// What would likely spoil the print ([`export_checks`]), each with its
/// repair.
pub fn print_checks(app: &mut App) -> Vec<PrintCheck> {
    use crate::print_fixes::Fix;
    // Anything outside the printable volume: the plate is not sliced;
    // arranging mends it when everything would then fit.
    let outside = crate::edit::outside_now(app).refusal();
    let arrange = outside.is_some() && arrange_fits(app);
    let app = &*app;
    let mut out = crate::settings_ui::resin_problems(app);
    let mut fixes: Vec<(usize, Fix)> = Vec::new();
    let copies = crate::print_fixes::copies(app).len();
    if copies > 0 {
        out.push(crate::i18n::trf(
            "{} support(s) are copies standing exactly on another: each prints twice",
            &[&copies],
        ));
        fixes.push((out.len() - 1, Fix::Stacked));
    }
    let through = app.supports.edit.inside.len();
    if through > 0 && crate::support_filters::checked_now(app) {
        out.push(crate::i18n::trf(
            "{} support(s) pass through a model: they would print inside it",
            &[&through],
        ));
        fixes.push((out.len() - 1, Fix::Through));
    }
    if let Some(s) = app.sliced.as_ref().filter(|_| is_fresh(app))
        && let Some(low) = s.islands_z.iter().copied().reduce(f64::min)
    {
        out.push(crate::i18n::trf(
            "{} spot(s) start in mid-air with nothing under them (the lowest at {} mm): \
             add supports there",
            &[&s.islands_z.len(), &format!("{low:.2}")],
        ));
    }
    out.extend(crate::support_check::plate_problems(app));
    let sealed: Vec<&rs_scene::SceneObject> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model && o.hollow_inner.is_some())
        .filter(|o| {
            !app.children_of(o.id).iter().any(|c| {
                app.scene
                    .object(*c)
                    .is_some_and(|h| h.kind == ObjectKind::Hole)
            })
        })
        .collect();
    out.extend(stored_exposure_checks(app));
    let bottom = app.resin.bottom_layer_count;
    if crate::print_files::format_of(&app.printer).id == "sl1" && bottom > 1 {
        let fade = bottom + app.resin.transition_layer_count - 1;
        out.push(crate::i18n::trf(
            "An SL1 gives only the first layer the bottom exposure, then fades to the normal \
             one over {} layers, not {} full bottom layers",
            &[&fade, &bottom],
        ));
    }
    if !sealed.is_empty() {
        out.push(crate::i18n::trf(
            "Hollow with no drain hole, so resin stays trapped inside: {}",
            &[&sealed
                .iter()
                .map(|o| o.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")],
        ));
    }
    let bad_holes: Vec<String> = crate::model_ops::current_hole_problems(app)
        .iter()
        .filter_map(|(h, m, _)| {
            let (hole, model) = (app.scene.object(*h)?, app.scene.object(*m)?);
            Some(format!("{} ({})", hole.name, model.name))
        })
        .collect();
    if !bad_holes.is_empty() {
        out.push(crate::i18n::trf(
            "{} drain hole(s) do not open the hollow inside, so they drain nothing: {}. \
             The model's Each drain hole list says why",
            &[&bad_holes.len(), &bad_holes.join(", ")],
        ));
    }
    // Drain holes that open onto the plate: it closes them.
    let on_plate: Vec<String> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .flat_map(|o| {
            crate::model_ops::drain_hole_ids(app, o.id)
                .into_iter()
                .filter_map(|h| app.scene.object(h))
                .filter(|h| {
                    rs_hollow::hole_axis(&h.world_mesh()).is_some_and(|a| {
                        let w = (a.end - a.start).normalized();
                        let entry = a.start + w * rs_hollow::HOLE_OUTSIDE_MARGIN_MM;
                        entry.z < 0.5 && w.z > 0.5
                    })
                })
                .map(|h| format!("{} ({})", h.name, o.name))
        })
        .collect();
    if !on_plate.is_empty() {
        out.push(crate::i18n::trf(
            "{} drain hole(s) open onto the plate, which closes them: {}. \
             Raise the model on supports, or move them to a side",
            &[&on_plate.len(), &on_plate.join(", ")],
        ));
    }
    // The inside that the slicer leaves unlit (Inside in Print settings).
    let walled: Vec<u64> = crate::model_ops::walled_in(app).to_vec();
    let names = |ids: &[u64]| {
        ids.iter()
            .filter_map(|id| app.scene.object(*id).map(|o| o.name.clone()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !walled.is_empty() {
        out.push(crate::i18n::trf(
            "Grid or diagonal inside walls close the inside of {} into cells that trap resin, \
             drain holes or not. Set Inside in Print settings to Lattice or Gyroid and add \
             drain holes, or to Solid",
            &[&names(&walled)],
        ));
    }
    let unlit_closed: Vec<u64> = crate::model_ops::current_cups(app)
        .iter()
        .filter(|(id, c)| {
            c.enclosed
                && !walled.contains(id)
                && app
                    .scene
                    .object(*id)
                    .is_some_and(|o| o.hollow_inner.is_none() && o.interior)
        })
        .map(|(id, _)| *id)
        .fold(Vec::new(), |mut v, id| {
            if !v.contains(&id) {
                v.push(id);
            }
            v
        });
    let unlit = !matches!(
        app.settings.prefs.effects.interior,
        rs_core::InteriorMode::Solid | rs_core::InteriorMode::Dim
    );
    let unlit_closed = if unlit { unlit_closed } else { Vec::new() };
    if !unlit_closed.is_empty() {
        out.push(crate::i18n::trf(
            "The inside that Print settings leave unlit is closed, so resin stays trapped in it: \
             {}. Add drain holes, or set Inside to Solid or Dimmed",
            &[&names(&unlit_closed)],
        ));
    }
    // A pocket still closed when the print ends traps resin; one on a
    // model said above to have no hole at all is not said twice.
    let (closed, cups): (Vec<_>, Vec<_>) = crate::model_ops::current_cups(app)
        .iter()
        .filter(|(id, _)| sealed.iter().all(|o| o.id != *id))
        .filter(|(id, c)| !(c.enclosed && (walled.contains(id) || unlit_closed.contains(id))))
        .partition(|(_, c)| c.enclosed);
    if !closed.is_empty() {
        out.push(crate::i18n::trf(
            "{} closed pocket(s) inside a model trap resin: no drain hole reaches them",
            &[&closed.len()],
        ));
        fixes.push((out.len() - 1, Fix::Pockets));
    }
    if !cups.is_empty() {
        out.push(crate::i18n::trf(
            "{} suction cup(s): pockets that seal against the film; add a drain hole",
            &[&cups.len()],
        ));
        // One button drills into closed pockets and cups alike.
        if closed.is_empty() {
            fixes.push((out.len() - 1, Fix::Pockets));
        }
    }
    if let Some(why) = outside {
        out.push(why);
        if arrange {
            fixes.push((out.len() - 1, Fix::Arrange));
        }
    }
    out.into_iter()
        .enumerate()
        .map(|(k, text)| PrintCheck {
            text,
            fix: fixes.iter().find(|(at, _)| *at == k).map(|(_, f)| *f),
        })
        .collect()
}

/// The print file's name without its ending: the first model's, cleaned.
pub(crate) fn print_stem(app: &App) -> String {
    // The plate's name if it has one, else its first model's.
    let base = app
        .scene
        .name
        .clone()
        .or_else(|| {
            app.scene
                .objects
                .iter()
                .find(|o| o.kind == ObjectKind::Model)
                .map(|o| o.name.clone())
        })
        .unwrap_or_else(|| "plate".into());
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    clean.trim_matches('_').chars().take(60).collect()
}

/// The print file's name, with the ending the chosen printer reads.
pub(crate) fn print_name(app: &App) -> String {
    format!(
        "{}.{}",
        print_stem(app),
        crate::print_files::ending(&app.printer)
    )
}

/// The export folder, if one is set, as a dialog's starting folder.
pub(crate) fn in_export_folder(app: &App, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
    match &app.settings.prefs.export_dir {
        Some(d) if d.is_dir() => dialog.set_directory(d),
        _ => dialog,
    }
}

/// A path in `dir` for `stem` + `ending` that no file has yet: the plain
/// name, else "name (2)", "name (3)" … so nothing is ever replaced.
pub(crate) fn free_path(
    dir: &std::path::Path,
    stem: &str,
    ending: &str,
) -> Option<std::path::PathBuf> {
    (1..10_000).find_map(|k| {
        let name = if k == 1 {
            format!("{stem}{ending}")
        } else {
            format!("{stem} ({k}){ending}")
        };
        let p = dir.join(name);
        (!p.exists()).then_some(p)
    })
}

/// "Save to <folder>" under an export button, when an export folder is
/// set. Gives the path to write when the button was clicked and the
/// folder is there.
pub(crate) fn save_to_folder_button(
    app: &mut App,
    ui: &mut egui::Ui,
    fresh: bool,
    ending: &str,
) -> Option<std::path::PathBuf> {
    let mut chosen = None;
    if let Some(dir) = app.settings.prefs.export_dir.clone() {
        let name = dir.file_name().map_or_else(
            || dir.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        if Button::words(crate::i18n::trf("Save to {}", &[&name]))
            .enabled(fresh)
            .show(ui)
            .on_hover_text(crate::i18n::trf(
                "Write the print file into {} without asking; a file already there is kept",
                &[&dir.display()],
            ))
            .clicked()
        {
            if !dir.is_dir() {
                app.message = Some((
                    crate::i18n::trf("The export folder {} is not there", &[&dir.display()]),
                    true,
                ));
            } else {
                chosen = free_path(&dir, &print_stem(app), ending);
            }
        }
    }
    chosen
}

/// The export folder's setting: where "Save to" writes, or none to ask
/// every time.
fn export_folder(app: &mut App, ui: &mut egui::Ui) {
    theme::fold(ui, "Export folder", false, |ui| {
        let mut text = app
            .settings
            .prefs
            .export_dir
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        theme::field_row(ui, "Folder", |ui, name| {
            let edit = TextField::new(&mut text)
                .hint("None: ask every time")
                .width(ui.available_width())
                .show(ui)
                .labelled_by(name);
            if edit.changed() {
                let t = text.trim();
                app.settings.prefs.export_dir =
                    (!t.is_empty()).then(|| std::path::PathBuf::from(t));
                app.settings.mark_prefs();
            }
        });
        ui.horizontal_wrapped(|ui| {
            if Button::new("Choose folder…")
                .icon(Icon::ChooseFolder)
                .show(ui)
                .clicked()
            {
                crate::file_window::ask(
                    &mut app.file_window,
                    rfd::AsyncFileDialog::new().set_title(tr("Folder for print files")),
                    crate::file_window::Pick::Folder,
                    |app, _, mut d| {
                        app.settings.prefs.export_dir = Some(d.remove(0));
                        app.settings.mark_prefs();
                    },
                );
            }
            if app.settings.prefs.export_dir.is_some()
                && Button::new("Ask every time")
                    .icon(Icon::Folder)
                    .show(ui)
                    .clicked()
            {
                app.settings.prefs.export_dir = None;
                app.settings.mark_prefs();
            }
        });
    });
}

pub fn export_dialog(app: &mut App) {
    if !is_fresh(app) {
        app.message = Some((
            tr("Slice the plate first (open the Preview step)").into(),
            true,
        ));
        return;
    }
    let mut dialog = rfd::AsyncFileDialog::new().set_title(tr("Export slices"));
    for (name, ext) in crate::print_files::filters(&app.printer) {
        dialog = dialog.add_filter(tr(name), &[ext]);
    }
    let dialog = in_export_folder(app, dialog.set_file_name(print_name(app)));
    crate::file_window::ask(
        &mut app.file_window,
        dialog,
        crate::file_window::Pick::Save,
        |app, _, p| write_slices(app, &p[0]),
    );
}

/// Write the sliced plate to `path`, as the path's ending asks: a GOO file
/// at once, other kinds (made from it) in the background.
pub(crate) fn write_slices(app: &mut App, path: &std::path::Path) {
    let Some(s) = &app.sliced else { return };
    let goo = s.goo.clone();
    let printer = app.printer.clone();
    match crate::print_files::format_for(&printer, path) {
        Err(e) => return exported(app, path.to_path_buf(), Err(e)),
        Ok(f) if f.id == "goo" => {
            let r = crate::print_files::write(&printer, path, &goo, &|_| {});
            return exported(app, path.to_path_buf(), r);
        }
        Ok(_) => {}
    }
    if app.work_job.is_some() {
        app.message = Some((tr("Wait for the current task to finish").into(), true));
        return;
    }
    let path = path.to_path_buf();
    let ctx = app.ctx.clone();
    app.work_job = Some(Job::spawn("Exporting", &ctx, move |ctl| {
        let r = crate::print_files::write(&printer, &path, &goo, &|f| ctl.set_progress(f));
        WorkResult::Exported { path, result: r }
    }));
}

/// Say how writing a print file went.
fn exported(app: &mut App, path: std::path::PathBuf, result: Result<(), String>) {
    match result {
        Ok(()) => {
            app.message = Some((crate::i18n::trf("Exported {}", &[&path.display()]), false));
            let file = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let folder = path
                .parent()
                .map_or_else(String::new, |p| p.display().to_string());
            crate::journal::record(app, &file, &folder);
            // May open it in the chosen app, saying so if that fails.
            crate::external::note_export(app, &path);
        }
        Err(e) => app.message = Some((e, true)),
    }
}

/// The Layers section of the Preview panel: the shown layer's number to
/// type (Cmd+L), the print simulator, and what applies on that layer. The
/// layer bar and its playback are over the 3-D view (`layer_bar`).
fn layers(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let sim_elapsed = crate::simulator::elapsed_s(app);
    let Some(last) = app
        .sliced
        .as_ref()
        .and_then(|s| s.layers.len().checked_sub(1))
    else {
        return;
    };
    app.layer = app.layer.min(last);
    let mut sim_frame = false;
    let mut add_from = None;
    let mut typed = None;
    theme::section(ui, "Layers", |ui| {
        let Some(s) = app.sliced.as_ref() else { return };
        let print_time_s = s.print_time_s;
        theme::field_row(ui, "Layer", |ui, name| {
            let mut n = app.layer + 1;
            let field = ui
                .add_sized(
                    [size::VALUE_W, size::ROW_H],
                    crate::ui_kit::NumberField::new(&mut n)
                        .range(1..=last + 1)
                        .custom_parser(crate::limits::parse),
                )
                .on_hover_text(tr(
                    "Type a layer number (Cmd+L), or use the up and down arrow keys",
                ))
                .labelled_by(name);
            if std::mem::take(&mut app.focus_layer) {
                field.request_focus();
                field.scroll_to_me(None);
            }
            if field.changed() {
                typed = Some(n - 1);
            }
            let of = crate::i18n::trf(
                "of {} · {} mm",
                &[&(last + 1), &format!("{:.3}", s.layers[app.layer].top_z_mm)],
            );
            ui.label(theme::figures(ui, &of, color::muted()));
        });
        if crate::explain::on_hover(
            Checkbox::new(&mut app.simulator, "Print simulator").show(ui),
            crate::explain::Topic::Words(crate::explain::Words::PrintSimulator),
        )
        .changed()
            && app.simulator
        {
            sim_frame = true;
        }
        if app.simulator
            && let Some(t) = sim_elapsed
        {
            ui.label(Text::muted(crate::i18n::trf(
                "{} printed of {}",
                &[
                    &theme::duration(t),
                    &theme::duration(f64::from(print_time_s)),
                ],
            )));
        }
        let Some(s) = app.sliced.as_ref() else { return };
        if !s.layers[app.layer].clean {
            ui.label(Text::warn(tr(
                "Gaps in the model surface on this layer were closed",
            )));
        }
        // Settings from a height up (layer zones):
        // which apply here, and a button to change them from this layer up,
        // once a layer below the top is shown.
        if app.layer < last || !app.resin.height_ranges.is_empty() {
            let bottom = app
                .layer
                .checked_sub(1)
                .map_or(0.0, |below| s.layers[below].top_z_mm);
            let ranged = app.layer >= app.resin.first_ranged_layer() as usize;
            let zone = app.resin.range_at(bottom).filter(|_| ranged);
            let text = match zone {
                Some(z) => crate::i18n::trf(
                    "Settings from {} mm: {} µm, {} s",
                    &[
                        &format!("{:.2}", z.from_mm),
                        &format!("{}", z.layer_height_um),
                        &format!("{}", z.exposure_s),
                    ],
                ),
                None if !app.resin.height_ranges.is_empty() => {
                    tr("Settings before any change by height").to_string()
                }
                None => String::new(),
            };
            if !text.is_empty() {
                ui.label(Text::muted(text));
            }
            if Button::new("Change settings from this layer up")
                .icon(Icon::Layers)
                .enabled(ranged && app.layer < last)
                .show(ui)
                .on_hover_text(tr(
                    "Print from this layer up with other settings: another layer \
                     height, exposure, lift or resin",
                ))
                .on_disabled_hover_text(tr("Bottom and transition layers keep their own settings"))
                .clicked()
            {
                add_from = Some(bottom);
            }
        }
    });
    if let Some(layer) = typed {
        crate::layer_bar::go_to(app, layer);
    }
    if sim_frame {
        crate::simulator::frame(app);
    }
    if let Some(from) = add_from {
        crate::settings_ui::change_from_height(app, &ctx, from);
    }
}
