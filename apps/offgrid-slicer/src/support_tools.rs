//! Editing supports one by one or by area: selecting supports and changing
//! their shape (vertical, pillar, straight, recalculated), adding minis and
//! branches, bracing, a support grid, painted areas and island markers.
//!
//! Lives next to [`crate::supports`], which owns placement, following and
//! building; this module only edits `scene.supports` through it.

use crate::i18n::tr;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use eframe::egui;
use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::{ObjectKind, ParametricSupport};
use rs_supports::{
    AreaRole, AreaStyles, AreaSupportOptions, BracingOptions, Island, IslandOptions,
    IslandPrecision, MAX_MINI_LENGTH_MM, SupportGridOptions, SupportPreset,
};

use crate::app::{App, Tool};
use crate::icons::{self, Icon};
use crate::supports::{build_options, ground, obj_key, object_of};
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Checkbox, MoreMenu, Select, Text, TextField};
use crate::{rows, theme};

/// What a click in add mode puts on the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddKind {
    /// A support down to the plate (or onto the model below).
    Normal,
    /// A short support onto the model surface just below.
    Mini,
    /// A support whose foot joins the selected support's shaft.
    Branch,
}

impl AddKind {
    const ALL: [Self; 3] = [Self::Normal, Self::Mini, Self::Branch];

    fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Mini => "Mini",
            Self::Branch => "Branch",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Normal => "A support down to the plate, or onto the model below",
            Self::Mini => {
                "A short support onto the model surface just below the click (Control+Option+click)"
            }
            Self::Branch => {
                "Stands on the selected support's shaft, or the nearest one (Option+click)"
            }
        }
    }
}

/// Triangles painted on one model, in its world mesh's numbering.
pub struct Paint {
    model: u64,
    /// Transform the world mesh was taken at; painting restarts if it moves.
    transform: rs_mesh::Mat4,
    mesh: Arc<Mesh>,
    bvh: Arc<Bvh>,
    pub(crate) triangles: BTreeSet<u32>,
    overlay: Option<Arc<Mesh>>,
    /// Edge neighbours of each triangle (`u32::MAX` for none), built the
    /// first time a whole face is filled.
    neighbours: Option<Arc<Vec<[u32; 3]>>>,
}

/// Islands found on one model, kept while the scene is unchanged.
pub struct Islands {
    version: u64,
    pub model: u64,
    pub found: Vec<Island>,
}

/// How painting picks triangles (the paint modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintMode {
    /// Everything within the brush radius of the pointer.
    Brush,
    /// A click fills the connected area facing like the clicked triangle.
    Face,
    /// A click fills the connected area up to sharp edges (curved
    /// undersides too).
    Smooth,
    /// Drag a loop on screen: the faces inside it that face the camera.
    Lasso,
}

/// What pen pressure changes in supports drawn by dragging (the painting
/// pressure modes). A mouse counts as half pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressureMode {
    /// Pressure changes nothing.
    Off,
    /// Pressing harder spreads them out: the spacing times twice the
    /// pressure (a mouse keeps the spacing as set).
    Spacing,
    /// Light, medium or heavy supports by how hard the pen presses.
    Size,
}

impl PressureMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Spacing, Self::Size];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Spacing => "Spacing",
            Self::Size => "Support size",
        }
    }
}

pub struct EditState {
    pub add_kind: AddKind,
    /// Ids of selected supports.
    pub selected: BTreeSet<String>,
    pub show_supports: bool,
    pub brush_mm: f64,
    pub paint_mode: PaintMode,
    /// Whole face: connected triangles facing within this of the clicked one.
    pub face_angle_deg: f64,
    /// Smooth area: spreads until neighbours meet at more than this.
    pub crease_deg: f64,
    /// Screen points of the lasso being drawn.
    pub lasso: Vec<egui::Pos2>,
    pub area: AreaSupportOptions,
    /// Brace painted-area supports to their neighbours as they are added.
    pub area_brace: bool,
    /// Shape and tag of painted-area supports, by [`AreaRole`].
    pub area_parts: [AreaPart; 3],
    /// "Add support grid" supports surfaces flatter than this, degrees
    /// (its spacing is the plate grid's, `AutoUi::grid_mm`).
    pub grid_overhang_deg: f64,
    /// The supports each model's support grid put on the plate, by id: a
    /// change of the grid's settings puts them again, as a second
    /// "Add support grid" does, in place of the ones before.
    pub(crate) grid_made: std::collections::HashMap<u64, HashSet<String>>,
    /// The grid's settings changed: its supports are put again once the
    /// pointer is up.
    pub(crate) grid_redo: bool,
    pub bracing: BracingOptions,
    pub paint: Option<Paint>,
    pub islands: Option<Islands>,
    /// Tags whose supports are hidden.
    pub hidden_tags: BTreeSet<String>,
    /// Kinds of support hidden from view.
    pub hidden_groups: BTreeSet<crate::support_filters::Group>,
    /// Supports hidden one by one ("Hide selected").
    pub hidden_ids: BTreeSet<String>,
    /// Supports last found passing through a model.
    pub inside: BTreeSet<String>,
    /// Keeps `inside` current as the scene changes.
    pub live: crate::support_filters::LiveCheck,
    /// A tip, bend or base being dragged, with its preview.
    pub dragging: Option<crate::support_drag::Dragging>,
    /// Name typed for the next tag.
    pub tag_name: String,
    /// Put the cursor in the tag name field (Cmd+T).
    pub focus_tag_name: bool,
    /// Each added support gets a twin across this axis of its model
    /// (0: X, 1: Y), through the model's middle.
    pub mirror: Option<usize>,
    /// Dragging across a model draws a row of supports instead of
    /// turning the view.
    pub draw: bool,
    /// Room between drawn supports.
    pub draw_gap_mm: f64,
    /// Drawn supports also keep that room from supports already there.
    pub avoid_all: bool,
    /// What pen pressure changes in drawn supports.
    pub pressure: PressureMode,
    /// Below this pressure (%) drawn supports are light, above
    /// `heavy_above` heavy, between medium ([`PressureMode::Size`]).
    pub light_below: f64,
    pub heavy_above: f64,
    /// Drawing stops where the surface turns more than this from where the
    /// drag began (180: never).
    pub max_turn_deg: f64,
    /// The row being drawn.
    pub stroke: Option<Stroke>,
    /// The model point and (world) normal under the pointer in add mode.
    pub aim: Option<(Vec3, Vec3)>,
}

/// The support shape painted-area supports of one [`AreaRole`] get.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum AreaStyle {
    /// The support settings in use.
    #[default]
    Current,
    Preset(SupportPreset),
    /// One of the user's saved presets, by name.
    Mine(String),
}

impl AreaStyle {
    fn label(&self) -> String {
        match self {
            Self::Current => tr("Current settings").to_string(),
            Self::Preset(p) => tr(p.name()).to_string(),
            Self::Mine(n) => n.clone(),
        }
    }
}

/// Shape and tag for one part of a painted area.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AreaPart {
    pub style: AreaStyle,
    /// Tag given to the part's new supports; empty: none.
    pub tag: String,
}

fn role_index(r: AreaRole) -> usize {
    match r {
        AreaRole::Outline => 0,
        AreaRole::Start => 1,
        AreaRole::Inside => 2,
    }
}

/// The settings a part's style stands for (a saved preset since deleted
/// falls back to the current settings).
fn style_settings(app: &App, style: &AreaStyle) -> rs_scene::SupportSettings {
    match style {
        AreaStyle::Current => app.supports.settings.clone(),
        AreaStyle::Preset(p) => p.settings(),
        AreaStyle::Mine(name) => app
            .support_presets
            .saved
            .iter()
            .find(|s| &s.name == name)
            .map_or_else(|| app.supports.settings.clone(), |s| s.values.shape.clone()),
    }
}

/// The painted-area settings remembered between launches.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AreaPrefs {
    pub spacing_mm: f64,
    /// "Even", "Grid" or "Rings".
    pub pattern: String,
    pub inside: bool,
    pub inside_gap_mm: f64,
    pub outline: bool,
    pub outline_spacing_mm: f64,
    pub outline_inset_mm: f64,
    pub second_row_mm: Option<f64>,
    pub height_spread: f64,
    pub start_share: f64,
    pub max_lean_deg: Option<f64>,
    pub brace: bool,
    /// Each part's shape ("current", a built-in preset's name, or "mine:"
    /// and a saved preset's name) and tag: outline, where it starts,
    /// inside.
    pub parts: [(String, String); 3],
}

impl Default for AreaPrefs {
    fn default() -> Self {
        Self::of(&EditState::default())
    }
}

impl AreaPrefs {
    pub fn of(e: &EditState) -> Self {
        let a = &e.area;
        let style = |s: &AreaStyle| match s {
            AreaStyle::Current => "current".to_string(),
            AreaStyle::Preset(p) => p.name().to_string(),
            AreaStyle::Mine(n) => format!("mine:{n}"),
        };
        Self {
            spacing_mm: a.spacing_mm,
            pattern: a.pattern.name().to_string(),
            inside: a.inside,
            inside_gap_mm: a.inside_gap_mm,
            outline: a.outline,
            outline_spacing_mm: a.outline_spacing_mm,
            outline_inset_mm: a.outline_inset_mm,
            second_row_mm: a.second_row_mm,
            height_spread: a.height_spread,
            start_share: a.start_share,
            max_lean_deg: a.max_lean_deg,
            brace: e.area_brace,
            parts: e.area_parts.clone().map(|p| (style(&p.style), p.tag)),
        }
    }

    /// Put these settings into `e`; values out of range (a file edited by
    /// hand) are left as they were.
    pub fn apply(&self, e: &mut EditState) {
        let set = |to: &mut f64, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                *to = v;
            }
        };
        let a = &mut e.area;
        set(&mut a.spacing_mm, self.spacing_mm, 0.5, 10.0);
        if let Some(p) = rs_supports::AreaPattern::ALL
            .into_iter()
            .find(|p| p.name() == self.pattern)
        {
            a.pattern = p;
        }
        a.inside = self.inside;
        set(&mut a.inside_gap_mm, self.inside_gap_mm, 0.0, 10.0);
        a.outline = self.outline;
        set(
            &mut a.outline_spacing_mm,
            self.outline_spacing_mm,
            0.5,
            10.0,
        );
        set(&mut a.outline_inset_mm, self.outline_inset_mm, 0.0, 10.0);
        a.second_row_mm = self
            .second_row_mm
            .filter(|d| d.is_finite() && (0.2..=10.0).contains(d));
        set(&mut a.height_spread, self.height_spread, 1.0, 5.0);
        set(&mut a.start_share, self.start_share, 0.0, 1.0);
        a.max_lean_deg = self
            .max_lean_deg
            .filter(|d| d.is_finite() && (0.0..=90.0).contains(d));
        e.area_brace = self.brace;
        for (part, (style, tag)) in e.area_parts.iter_mut().zip(&self.parts) {
            part.style = if style == "current" {
                AreaStyle::Current
            } else if let Some(name) = style.strip_prefix("mine:") {
                AreaStyle::Mine(name.to_string())
            } else if let Some(p) = SupportPreset::ALL.into_iter().find(|p| p.name() == style) {
                AreaStyle::Preset(p)
            } else {
                continue;
            };
            part.tag = tag.clone();
        }
    }
}

/// The support tools' own settings remembered between launches: painting,
/// drawing, pen pressure, the support grid and bracing.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ToolPrefs {
    pub brush_mm: f64,
    /// "Brush", "Face", "Smooth" or "Lasso".
    pub paint_mode: String,
    pub face_angle_deg: f64,
    pub crease_deg: f64,
    /// Saved under a new name: before it was off by default, an old
    /// saved "on" took the left drag from the camera.
    pub draw_by_drag: bool,
    pub draw_gap_mm: f64,
    pub avoid_all: bool,
    /// "Off", "Spacing" or "Size".
    pub pressure: String,
    pub light_below: f64,
    pub heavy_above: f64,
    pub max_turn_deg: f64,
    pub grid_overhang_deg: f64,
    pub brace_step_mm: f64,
    pub brace_start_mm: f64,
    pub brace_reach_mm: f64,
    pub brace_thickest_mm: f64,
    pub brace_bottom_steps: usize,
    pub brace_top_steps: usize,
    /// Patterns, "Single" or "Double": bottom, middle, top.
    pub brace_patterns: [String; 3],
    /// "None", "Single" or "Double".
    pub brace_diagonals: String,
}

impl Default for ToolPrefs {
    fn default() -> Self {
        Self::of(&EditState::default())
    }
}

impl ToolPrefs {
    pub fn of(e: &EditState) -> Self {
        let b = &e.bracing;
        Self {
            brush_mm: e.brush_mm,
            paint_mode: format!("{:?}", e.paint_mode),
            face_angle_deg: e.face_angle_deg,
            crease_deg: e.crease_deg,
            draw_by_drag: e.draw,
            draw_gap_mm: e.draw_gap_mm,
            avoid_all: e.avoid_all,
            pressure: format!("{:?}", e.pressure),
            light_below: e.light_below,
            heavy_above: e.heavy_above,
            max_turn_deg: e.max_turn_deg,
            grid_overhang_deg: e.grid_overhang_deg,
            brace_step_mm: b.step_mm,
            brace_start_mm: b.z_start_mm,
            brace_reach_mm: b.max_distance_mm,
            brace_thickest_mm: b.max_diameter_mm,
            brace_bottom_steps: b.bottom_steps,
            brace_top_steps: b.top_steps,
            brace_patterns: [b.bottom_pattern, b.middle_pattern, b.top_pattern]
                .map(|p| format!("{p:?}")),
            brace_diagonals: format!("{:?}", b.diagonals),
        }
    }

    /// Put these settings into `e`; values out of range or unknown (a file
    /// edited by hand) are left as they were.
    pub fn apply(&self, e: &mut EditState) {
        use rs_supports::{BraceDiagonals as D, BracePattern as P};
        let set = |to: &mut f64, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                *to = v;
            }
        };
        set(&mut e.brush_mm, self.brush_mm, 0.2, 10.0);
        let modes = [
            PaintMode::Brush,
            PaintMode::Face,
            PaintMode::Smooth,
            PaintMode::Lasso,
        ];
        if let Some(m) = modes
            .into_iter()
            .find(|m| format!("{m:?}") == self.paint_mode)
        {
            e.paint_mode = m;
        }
        set(&mut e.face_angle_deg, self.face_angle_deg, 1.0, 45.0);
        set(&mut e.crease_deg, self.crease_deg, 5.0, 89.0);
        e.draw = self.draw_by_drag;
        set(&mut e.draw_gap_mm, self.draw_gap_mm, 0.3, 20.0);
        e.avoid_all = self.avoid_all;
        if let Some(m) = PressureMode::ALL
            .into_iter()
            .find(|m| format!("{m:?}") == self.pressure)
        {
            e.pressure = m;
        }
        set(&mut e.light_below, self.light_below, 0.0, 100.0);
        set(&mut e.heavy_above, self.heavy_above, 0.0, 100.0);
        set(&mut e.max_turn_deg, self.max_turn_deg, 0.0, 180.0);
        set(&mut e.grid_overhang_deg, self.grid_overhang_deg, 5.0, 89.0);
        let b = &mut e.bracing;
        set(&mut b.step_mm, self.brace_step_mm, 1.0, 30.0);
        set(&mut b.z_start_mm, self.brace_start_mm, 0.0, 30.0);
        set(&mut b.max_distance_mm, self.brace_reach_mm, 2.0, 30.0);
        set(&mut b.max_diameter_mm, self.brace_thickest_mm, 0.1, 5.0);
        if (1..=5).contains(&self.brace_bottom_steps) {
            b.bottom_steps = self.brace_bottom_steps;
        }
        if (1..=5).contains(&self.brace_top_steps) {
            b.top_steps = self.brace_top_steps;
        }
        let pattern = |n: &str| {
            [P::Single, P::Double]
                .into_iter()
                .find(|p| format!("{p:?}") == n)
        };
        for (to, n) in [
            &mut b.bottom_pattern,
            &mut b.middle_pattern,
            &mut b.top_pattern,
        ]
        .into_iter()
        .zip(&self.brace_patterns)
        {
            if let Some(p) = pattern(n) {
                *to = p;
            }
        }
        if let Some(d) = [D::None, D::Single, D::Double]
            .into_iter()
            .find(|d| format!("{d:?}") == self.brace_diagonals)
        {
            b.diagonals = d;
        }
    }
}

/// Supports drawn in one drag.
#[derive(Default)]
pub struct Stroke {
    /// Where supports were asked for (tried or made).
    tried: Vec<Vec3>,
    made: usize,
    removed: usize,
    /// The pen's last pressure, 0 to 1.
    pressure: f32,
    /// The surface's direction where the drag began.
    first_normal: Option<Vec3>,
    /// The supports added at the last point, to make heavier or lighter
    /// when the pen presses there again.
    last: Option<LastDrawn>,
}

struct LastDrawn {
    ids: Vec<String>,
    object: u64,
    point: Vec3,
    normal: Vec3,
    size: SupportPreset,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            add_kind: AddKind::Normal,
            selected: BTreeSet::new(),
            show_supports: true,
            brush_mm: 1.5,
            paint_mode: PaintMode::Brush,
            face_angle_deg: 10.0,
            crease_deg: 30.0,
            lasso: Vec::new(),
            area: AreaSupportOptions::default(),
            area_brace: false,
            area_parts: [
                AreaPart::default(),
                AreaPart {
                    style: AreaStyle::Preset(SupportPreset::Heavy),
                    tag: String::new(),
                },
                AreaPart::default(),
            ],
            grid_overhang_deg: SupportGridOptions::default().overhang_angle_deg,
            grid_made: Default::default(),
            grid_redo: false,
            bracing: BracingOptions::default(),
            paint: None,
            islands: None,
            hidden_tags: BTreeSet::new(),
            hidden_groups: BTreeSet::new(),
            hidden_ids: BTreeSet::new(),
            inside: BTreeSet::new(),
            live: Default::default(),
            dragging: None,
            tag_name: String::new(),
            focus_tag_name: false,
            mirror: None,
            // Off: the left drag turns the view.
            draw: false,
            draw_gap_mm: 1.0,
            avoid_all: true,
            pressure: PressureMode::Spacing,
            light_below: 33.0,
            heavy_above: 66.0,
            max_turn_deg: 180.0,
            stroke: None,
            aim: None,
        }
    }
}

// ----- adding --------------------------------------------------------------------------

/// Nearest supports tried for a branch when none is selected.
const BRANCH_CANDIDATES: usize = 8;

/// A mirrored point closer than this to its original is the same support.
const MIRROR_MIN_MM: f64 = 0.5;

/// Add a support of `kind` where a click hit a model, and its mirror twin
/// when mirroring is on: one undo step.
pub fn place(app: &mut App, kind: AddKind, object: u64, point: Vec3, normal: Vec3) {
    let mirror = app.supports.edit.mirror;
    app.one_step(|app| {
        let made = add(app, kind, object, point, normal, true);
        let Some(axis) = mirror.filter(|_| made) else {
            return made;
        };
        let twin = mirrored(app, object, point, normal, axis)
            .is_some_and(|(p, n)| add(app, kind, object, p, n, false));
        app.message = Some(if twin {
            ("Added a support and its mirror".into(), false)
        } else {
            (
                "Added a support; its mirror found no surface to stand on".into(),
                true,
            )
        });
        made
    });
}

/// `point` and `normal` reflected across the middle of `object` along
/// its own `axis` (so a turned model mirrors along itself), set back onto
/// the surface there.
pub fn mirrored(
    app: &mut App,
    object: u64,
    point: Vec3,
    normal: Vec3,
    axis: usize,
) -> Option<(Vec3, Vec3)> {
    let o = app.scene.object(object)?;
    let (mesh, t) = (o.mesh.clone(), o.transform);
    let inv = t.inverse_affine()?;
    let local = inv.transform_point(point);
    let mut p = local;
    let mut n = crate::app::inv_transpose(&t, normal);
    let middle = mesh.bounds().center()[axis];
    p[axis] = 2.0 * middle - p[axis];
    n[axis] = -n[axis];
    if (p - local).length() < MIRROR_MIN_MM {
        return None;
    }
    // Back onto the surface: a model not quite symmetric has it a little
    // in or out from the reflected point.
    const REACH_MM: f64 = 3.0;
    let bvh = app.bvh_for(&mesh);
    let hit = bvh.ray_cast(p + n * REACH_MM, -n, 2.0 * REACH_MM)?;
    let n_hit = mesh.face_normal(hit.triangle as usize);
    Some((
        t.transform_point(hit.point),
        crate::app::inv_transpose(&inv, n_hit),
    ))
}

/// Start drawing supports with a drag: the row is one undo step.
pub fn start_stroke(app: &mut App) {
    app.checkpoint();
    app.hold_checkpoints = true;
    app.supports.edit.stroke = Some(Stroke {
        pressure: 0.5,
        ..Stroke::default()
    });
}

/// The support size a pen pressure (0 to 1) asks for.
fn size_for(light_below: f64, heavy_above: f64, pressure: f64) -> SupportPreset {
    let pct = pressure * 100.0;
    if pct < light_below {
        SupportPreset::Light
    } else if pct > heavy_above {
        SupportPreset::Heavy
    } else {
        SupportPreset::Medium
    }
}

/// The drag passed over `point`: add a support there if it keeps the
/// chosen room from the others; with Shift held, remove the supports
/// within that room instead. Pen pressure changes the room or the size
/// (see [`PressureMode`]).
pub fn stroke_to(app: &mut App, object: u64, point: Vec3, normal: Vec3) {
    let pen = crate::pen::pressure(&app.ctx);
    let erase = app.ctx.input(|i| i.modifiers.shift);
    let point_diameter = app
        .supports
        .settings
        .tip
        .as_ref()
        .map_or(0.0, |t| t.point_diameter);
    let e = &mut app.supports.edit;
    let (light, heavy) = (e.light_below, e.heavy_above);
    let Some(stroke) = &mut e.stroke else {
        return;
    };
    if let Some(p) = pen {
        stroke.pressure = p;
    }
    let pressure = f64::from(stroke.pressure);
    let first = *stroke.first_normal.get_or_insert(normal);
    let turn = first.dot(normal).clamp(-1.0, 1.0).acos().to_degrees();
    if turn > e.max_turn_deg + 1e-9 {
        return;
    }
    let base = match e.pressure {
        PressureMode::Spacing => e.draw_gap_mm * pressure * 2.0,
        PressureMode::Off | PressureMode::Size => e.draw_gap_mm,
    };
    let gap = base.max(point_diameter).max(0.1);
    if erase {
        let key = obj_key(object);
        let ids: Vec<String> = app
            .scene
            .supports
            .iter()
            .filter(|s| {
                s.object_id_tip.as_deref() == Some(key.as_str())
                    && (Vec3::new(s.tip[0], s.tip[1], s.tip[2]) - point).length() < gap
            })
            .map(|s| s.id.clone())
            .collect();
        let before = app.scene.supports.len();
        for id in ids {
            if let Some(i) = app.scene.supports.iter().position(|s| s.id == id) {
                crate::supports::remove(app, i);
            }
        }
        let removed = before - app.scene.supports.len();
        if let Some(s) = &mut app.supports.edit.stroke {
            s.removed += removed;
        }
        return;
    }
    let size = (e.pressure == PressureMode::Size).then(|| size_for(light, heavy, pressure));
    let near = |q: Vec3| (q - point).length() < gap;
    if stroke.tried.iter().any(|q| near(*q))
        || (e.avoid_all
            && app
                .scene
                .supports
                .iter()
                .any(|s| near(Vec3::new(s.tip[0], s.tip[1], s.tip[2]))))
    {
        // Pressing again where the last ones went: redo them at the new
        // size.
        if let Some(size) = size
            && let Some(last) = stroke.last.take_if(|l| {
                l.object == object && (l.point - point).length() < gap && l.size != size
            })
        {
            for id in &last.ids {
                if let Some(i) = app.scene.supports.iter().position(|s| &s.id == id) {
                    crate::supports::remove(app, i);
                }
            }
            let ids = draw_at(app, object, last.point, last.normal, Some(size));
            if let Some(s) = &mut app.supports.edit.stroke {
                s.made = (s.made + ids.len()).saturating_sub(last.ids.len());
                s.last = Some(LastDrawn { ids, size, ..last });
            }
        }
        return;
    }
    let ids = draw_at(app, object, point, normal, size);
    if let Some(s) = &mut app.supports.edit.stroke {
        s.tried.push(point);
        s.made += ids.len();
        if !ids.is_empty() {
            s.last = Some(LastDrawn {
                ids,
                object,
                point,
                normal,
                size: size.unwrap_or_default(),
            });
        }
    }
}

/// Add one drawn support (and its mirrored twin), of `size` if given, else
/// the current shape; the ids of those added.
fn draw_at(
    app: &mut App,
    object: u64,
    point: Vec3,
    normal: Vec3,
    size: Option<SupportPreset>,
) -> Vec<String> {
    // A branch needs a support under it; drawn supports stand alone.
    let kind = match app.supports.edit.add_kind {
        AddKind::Branch => AddKind::Normal,
        k => k,
    };
    let mirror = app.supports.edit.mirror;
    let keep = size.map(|p| std::mem::replace(&mut app.supports.settings, p.settings()));
    let before = app.scene.supports.len();
    if add(app, kind, object, point, normal, false)
        && let Some(axis) = mirror
        && let Some((p, n)) = mirrored(app, object, point, normal, axis)
    {
        add(app, kind, object, p, n, false);
    }
    if let Some(k) = keep {
        app.supports.settings = k;
    }
    app.scene.supports[before..]
        .iter()
        .map(|s| s.id.clone())
        .collect()
}

/// The drag ended.
pub fn end_stroke(app: &mut App) {
    let Some(s) = app.supports.edit.stroke.take() else {
        return;
    };
    app.hold_checkpoints = false;
    if s.made == 0 && s.removed == 0 {
        app.drop_checkpoint();
    } else if s.removed > 0 {
        app.message = Some((
            crate::i18n::trf("Removed {} supports", &[&s.removed]),
            false,
        ));
    } else {
        app.message = Some((crate::i18n::trf("Drew {} supports", &[&s.made]), false));
    }
}

/// Add one support of `kind`; says whether one was added. A branch stands
/// on the selected support when `use_selection`, else on the nearest one
/// that can carry it.
fn add(
    app: &mut App,
    kind: AddKind,
    object: u64,
    point: Vec3,
    normal: Vec3,
    use_selection: bool,
) -> bool {
    let before = app.scene.supports.len();
    // A support stands under the model: one is added only
    // where the surface faces down or sideways (a branch hangs off another
    // support, so it may start anywhere).
    if kind != AddKind::Branch && !faces_down(normal) {
        app.message = Some((
            tr("Supports go on surfaces facing down or sideways; this one faces up").into(),
            true,
        ));
        return false;
    }
    match kind {
        AddKind::Normal => {
            app.message = Some(match crate::supports::add_at(app, object, point, normal) {
                Ok(_) => (tr("Added a support").into(), false),
                Err(rs_supports::RouteRefusal::TipTooLow) => (
                    tr("No support: this point is too close to the plate").into(),
                    true,
                ),
                Err(rs_supports::RouteRefusal::NoRoom) => {
                    (tr("No support: there is no room for one here").into(), true)
                }
            });
        }
        AddKind::Mini => {
            let (mesh, bvh) = ground(app);
            let made = rs_supports::mini_support_at(
                [point.x, point.y, point.z],
                [normal.x, normal.y, normal.z],
                Some(obj_key(object)),
                app.supports.settings.clone(),
                &mesh,
                &bvh,
                MAX_MINI_LENGTH_MM,
            );
            match made {
                Some(s) => push_new(app, vec![s], "Added a mini support"),
                None => {
                    app.message = Some((
                        crate::i18n::trf(
                            "No model surface within {} mm below; a mini needs one",
                            &[&MAX_MINI_LENGTH_MM],
                        ),
                        true,
                    ));
                }
            }
        }
        AddKind::Branch => {
            // The selected support, or else the nearest ones that can carry it.
            let selected = single_selected(app).filter(|_| use_selection);
            let candidates: Vec<ParametricSupport> = match selected {
                Some(p) => vec![p],
                None => {
                    let flat = |p: [f64; 3]| (p[0] - point.x).hypot(p[1] - point.y);
                    let mut near: Vec<&ParametricSupport> = app.scene.supports.iter().collect();
                    near.sort_by(|a, b| flat(a.base).total_cmp(&flat(b.base)));
                    near.into_iter().take(BRANCH_CANDIDATES).cloned().collect()
                }
            };
            if candidates.is_empty() {
                app.message = Some((
                    tr("No support below to branch from; add a normal one first").into(),
                    true,
                ));
                return false;
            }
            let made = candidates.iter().find_map(|parent| {
                rs_supports::support_on_support(
                    [point.x, point.y, point.z],
                    [normal.x, normal.y, normal.z],
                    Some(obj_key(object)),
                    app.supports.settings.clone(),
                    parent,
                    &build_options(app, object_of(parent)),
                )
            });
            match made {
                Some(s) => push_new(app, vec![s], "Added a branch"),
                None => {
                    app.message = Some((
                        tr("No support's shaft is below this point; pick a point above one").into(),
                        true,
                    ));
                }
            }
        }
    }
    app.scene.supports.len() > before
}

/// Highest upward lean (the normal's height) of a surface a support may
/// be added to.
const MAX_NORMAL_Z: f64 = 0.1;

/// Whether a surface with this (world) normal faces down or sideways, so
/// a support can stand under it.
pub fn faces_down(normal: Vec3) -> bool {
    normal.normalized().z <= MAX_NORMAL_Z
}

fn single_selected(app: &App) -> Option<ParametricSupport> {
    let sel = &app.supports.edit.selected;
    if sel.len() != 1 {
        return None;
    }
    app.scene
        .supports
        .iter()
        .find(|s| sel.contains(&s.id))
        .cloned()
}

/// Give `new` fresh ids (keeping links among them) and add them.
fn push_new(app: &mut App, new: Vec<ParametricSupport>, what: &str) {
    if new.is_empty() {
        return;
    }
    app.checkpoint();
    let n = extend_with_ids(app, new);
    app.changed();
    app.message = Some((
        if n == 0 {
            tr("Each one would stand where a support already stands: nothing added").into()
        } else if n == 1 {
            what.to_string()
        } else {
            format!("{what}: {n}")
        },
        false,
    ));
}

/// Give `new` fresh ids (keeping links inside the batch) and add them,
/// without an undo step. Returns how many.
fn extend_with_ids(app: &mut App, mut new: Vec<ParametricSupport>) -> usize {
    let mut taken: HashSet<String> = app.scene.supports.iter().map(|s| s.id.clone()).collect();
    // Placeholder ids first, so parent links inside the batch resolve.
    for (k, s) in new.iter_mut().enumerate() {
        if s.id.is_empty() {
            s.id = format!("new-{k}");
        }
    }
    let mut new = without_copies(&app.scene.supports, new);
    let ui = &mut app.supports;
    rs_supports::assign_ids(&mut new, || {
        let id = ui.fresh_id(&taken);
        taken.insert(id.clone());
        id
    });
    let n = new.len();
    crate::supports::mark_cavity(app, &mut new);
    app.scene.supports.extend(new);
    n
}

/// `new` less each support standing exactly where one on the plate, or
/// one earlier in `new`, stands ([`rs_supports::same_place`]): pressing a
/// tool twice adds nothing the second time. Links to a support left out
/// go to the one it would have copied.
pub(crate) fn without_copies(
    plate: &[ParametricSupport],
    new: Vec<ParametricSupport>,
) -> Vec<ParametricSupport> {
    let mut stack = rs_supports::Stack::of(plate);
    let mut to: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut kept: Vec<ParametricSupport> = Vec::with_capacity(new.len());
    for s in new {
        match stack.under(&s) {
            Some(k) if k < plate.len() => {
                to.insert(s.id.clone(), plate[k].id.clone());
            }
            Some(k) => {
                to.insert(s.id.clone(), kept[k - plate.len()].id.clone());
            }
            None => {
                stack.add(plate.len() + kept.len(), &s);
                kept.push(s);
            }
        }
    }
    if !to.is_empty() {
        for s in &mut kept {
            for link in [&mut s.parent_tip_id, &mut s.parent_base_id] {
                if let Some(t) = link.as_ref().and_then(|l| to.get(l)) {
                    *link = Some(t.clone());
                }
            }
        }
    }
    kept
}

// ----- selecting -------------------------------------------------------------------------

/// Click in select mode: `index` is the support under the pointer.
pub fn click(app: &mut App, index: Option<usize>, additive: bool) {
    let sel = &mut app.supports.edit.selected;
    match index.and_then(|i| app.scene.supports.get(i)) {
        Some(s) => {
            if additive {
                if !sel.remove(&s.id) {
                    sel.insert(s.id.clone());
                }
            } else {
                sel.clear();
                sel.insert(s.id.clone());
            }
        }
        None if !additive => sel.clear(),
        None => {}
    }
}

pub fn is_selected(app: &App, index: usize) -> bool {
    app.scene
        .supports
        .get(index)
        .is_some_and(|s| app.supports.edit.selected.contains(&s.id))
}

/// Drop ids of supports that no longer exist (after undo, delete, ...).
fn prune(app: &mut App) {
    let ids: HashSet<&str> = app.scene.supports.iter().map(|s| s.id.as_str()).collect();
    app.supports
        .edit
        .selected
        .retain(|id| ids.contains(id.as_str()));
}

pub fn select_all_of(app: &mut App, object: Option<u64>) {
    let key = object.map(obj_key);
    app.supports.edit.selected = app
        .scene
        .supports
        .iter()
        .filter(|s| key.is_none() || s.object_id_tip == key)
        .map(|s| s.id.clone())
        .collect();
}

/// Remove the selected supports (and what stands on them).
pub fn delete_selected(app: &mut App) -> bool {
    prune(app);
    if app.supports.edit.selected.is_empty() {
        return false;
    }
    app.checkpoint();
    let mut gone: HashSet<String> = std::mem::take(&mut app.supports.edit.selected)
        .into_iter()
        .collect();
    // Copies stacked on a selected one look like it: they go with it.
    crate::supports::with_stacked(&app.scene.supports, &mut gone);
    crate::supports::with_dependents(&app.scene.supports, &mut gone);
    let before = app.scene.supports.len();
    app.scene.supports.retain(|s| !gone.contains(&s.id));
    let n = before - app.scene.supports.len();
    app.changed();
    app.message = Some((crate::i18n::trf("Removed {} support(s)", &[&n]), false));
    true
}

/// Copies of the selected supports in the same place, selected so they can
/// be dragged elsewhere. A copy
/// braced or branched to another selected support rests on that one's copy.
pub fn duplicate_selected(app: &mut App) {
    prune(app);
    let sel = app.supports.edit.selected.clone();
    if sel.is_empty() {
        return;
    }
    app.checkpoint();
    let mut taken: HashSet<String> = app.scene.supports.iter().map(|s| s.id.clone()).collect();
    let mut new_ids = std::collections::HashMap::new();
    for id in &sel {
        let fresh = app.supports.fresh_id(&taken);
        taken.insert(fresh.clone());
        new_ids.insert(id.clone(), fresh);
    }
    let remap = |p: &Option<String>| p.as_ref().map(|p| new_ids.get(p).unwrap_or(p).clone());
    let copies: Vec<ParametricSupport> = app
        .scene
        .supports
        .iter()
        .filter(|s| sel.contains(&s.id))
        .map(|s| ParametricSupport {
            id: new_ids[&s.id].clone(),
            parent_tip_id: remap(&s.parent_tip_id),
            parent_base_id: remap(&s.parent_base_id),
            // Placed by hand.
            auto: false,
            ..s.clone()
        })
        .collect();
    let n = copies.len();
    app.supports.edit.selected = copies.iter().map(|s| s.id.clone()).collect();
    app.scene.supports.extend(copies);
    app.changed();
    app.message = Some((
        crate::i18n::trf(
            "Duplicated {} support(s) in place: drag their tips and bases to move them",
            &[&n],
        ),
        false,
    ));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reshape {
    Vertical,
    Pillar,
    Straight,
    Recalculate,
    /// Give them the shape of a built-in preset, or of the current shape
    /// settings (`None`).
    Restyle(Option<rs_supports::SupportPreset>),
    /// Give them the shape of the user's saved preset number k (from 0;
    /// the favourites, Cmd+4/5/6).
    Favourite(usize),
    /// Give them the settings copied from another support.
    Paste,
}

/// Saved presets that Cmd+4, 5 and 6 apply.
pub const FAVOURITE_KEYS: usize = 3;

pub fn reshape(app: &mut App, how: Reshape) {
    prune(app);
    if app.supports.edit.selected.is_empty() {
        return;
    }
    let settings = match how {
        Reshape::Favourite(k) => {
            crate::support_presets::ensure_loaded(app);
            match app.support_presets.saved.get(k) {
                Some(p) => p.values.shape.clone(),
                None => {
                    app.message = Some((
                        crate::i18n::trf(
                            "No saved preset {}: save one under Support preset",
                            &[&(k + 1)],
                        ),
                        true,
                    ));
                    return;
                }
            }
        }
        Reshape::Paste => match app.copied.support.clone() {
            Some(s) => s,
            None => {
                app.message = Some((tr("Copy a support's settings first").into(), true));
                return;
            }
        },
        _ => app.supports.settings.clone(),
    };
    app.checkpoint();
    let (mesh, bvh) = ground(app);
    let sel = app.supports.edit.selected.clone();
    let mut changed = 0;
    for i in 0..app.scene.supports.len() {
        if !sel.contains(&app.scene.supports[i].id) {
            continue;
        }
        let s = app.scene.supports[i].clone();
        let options = build_options(app, object_of(&s));
        let new = match how {
            Reshape::Vertical => rs_supports::make_vertical(&s, &mesh, &bvh, &options),
            Reshape::Pillar => rs_supports::make_pillar(&s, &mesh, &bvh, &options),
            Reshape::Straight => rs_supports::make_straight(&s, &options),
            Reshape::Recalculate => rs_supports::recalculate(&s, &mesh, &bvh, &options),
            Reshape::Restyle(preset) => ParametricSupport {
                settings: Some(preset.map_or_else(|| settings.clone(), |p| p.settings())),
                ..s.clone()
            },
            Reshape::Favourite(_) | Reshape::Paste => ParametricSupport {
                settings: Some(settings.clone()),
                ..s.clone()
            },
        };
        let mut new = new;
        if new != s {
            changed += 1;
            // Changed by hand: a later automatic run keeps it.
            new.auto = false;
        }
        app.scene.supports[i] = new;
    }
    app.changed();
    app.message = Some((
        crate::i18n::trf("Changed {} support(s)", &[&changed]),
        false,
    ));
}

/// Fill the line between the two selected supports' tips with supports at
/// the painted-area spacing (inline supports).
pub fn fill_line(app: &mut App) {
    prune(app);
    let sel = &app.supports.edit.selected;
    let ends: Vec<ParametricSupport> = app
        .scene
        .supports
        .iter()
        .filter(|s| sel.contains(&s.id))
        .cloned()
        .collect();
    let [a, b] = ends.as_slice() else {
        app.message = Some((
            tr("Select exactly two supports to fill between").into(),
            true,
        ));
        return;
    };
    let (mesh, bvh) = ground(app);
    let spacing = app.supports.edit.area.spacing_mm;
    let new = rs_supports::inline_supports(
        &mesh,
        &bvh,
        a.tip,
        b.tip,
        a.object_id_tip.clone(),
        &app.supports.settings,
        spacing,
    );
    if new.is_empty() {
        app.message = Some((
            crate::i18n::trf(
                "No room for supports {} mm apart, or no model surface along the line",
                &[&spacing],
            ),
            true,
        ));
        return;
    }
    push_new(app, new, "Filled the line");
}

/// Make the selected supports branch off taller neighbours among them (as
/// automatic supports do it with Branch short supports on).
pub fn branch_selected(app: &mut App) {
    prune(app);
    if app.supports.edit.selected.len() < 2 {
        app.message = Some((tr("Select two or more supports to branch").into(), true));
        return;
    }
    let (_, bvh) = ground(app);
    let sel = app.supports.edit.selected.clone();
    let objects: BTreeSet<Option<u64>> = app
        .scene
        .supports
        .iter()
        .filter(|s| sel.contains(&s.id))
        .map(object_of)
        .collect();
    let mut taken: HashSet<String> = app.scene.supports.iter().map(|s| s.id.clone()).collect();
    let (mut branched, mut changed, mut added) = (0, Vec::new(), Vec::new());
    for object in objects {
        let mut group: Vec<ParametricSupport> = app
            .scene
            .supports
            .iter()
            .filter(|s| sel.contains(&s.id) && object_of(s) == object)
            .cloned()
            .collect();
        let before = group.len();
        let options = build_options(app, object);
        let r = rs_supports::auto_parent(
            &mut group,
            &bvh,
            &options,
            &rs_supports::ParentingOptions::default(),
            &mut || {
                let id = app.supports.fresh_id(&taken);
                taken.insert(id.clone());
                id
            },
        );
        branched += r.branched;
        added.extend(group.split_off(before));
        changed.extend(group);
    }
    if branched == 0 {
        app.message = Some((
            "None of them can branch: no taller neighbour within reach, or the model is in the way"
                .into(),
            true,
        ));
        return;
    }
    app.checkpoint();
    for new in changed {
        if let Some(s) = app.scene.supports.iter_mut().find(|s| s.id == new.id) {
            *s = new;
        }
    }
    app.scene.supports.extend(added);
    app.changed();
    app.message = Some((
        crate::i18n::trf("{} support(s) now branch off a neighbour", &[&branched]),
        false,
    ));
}

// ----- bracing, grid ----------------------------------------------------------------------

/// The bracing presets.
pub fn bracing_presets() -> [(&'static str, BracingOptions); 4] {
    use rs_supports::{BraceDiagonals as D, BracePattern as P};
    let base = BracingOptions::default();
    [
        ("Default", base),
        (
            "Strong",
            BracingOptions {
                z_start_mm: 0.0,
                max_diameter_mm: 1.0,
                bottom_pattern: P::Double,
                middle_pattern: P::Double,
                top_pattern: P::Double,
                diagonals: D::Double,
                ..base
            },
        ),
        (
            "Tall model",
            BracingOptions {
                max_diameter_mm: 2.0,
                bottom_pattern: P::Double,
                top_steps: 2,
                diagonals: D::Single,
                ..base
            },
        ),
        (
            "Small model",
            BracingOptions {
                max_diameter_mm: 0.8,
                bottom_pattern: P::Double,
                middle_pattern: P::Double,
                top_steps: 2,
                ..base
            },
        ),
    ]
}

/// Bracing settings: preset, pattern, heights and thickness.
fn bracing_settings(ui: &mut egui::Ui, b: &mut BracingOptions) {
    use crate::explain::{Topic, on_hover};
    use rs_supports::{BraceDiagonals as D, BracePattern as P};
    rows::choices(ui, "Preset", |ui| {
        for (name, preset) in bracing_presets() {
            let r = segmented::toggle(ui, *b == preset, name);
            if on_hover(r, Topic::BracePreset).clicked() {
                *b = preset;
            }
        }
    });
    let all = |p: P| b.bottom_pattern == p && b.middle_pattern == p && b.top_pattern == p;
    let (single, double) = (all(P::Single), all(P::Double));
    rows::choices(ui, "Pattern", |ui| {
        let r = segmented::toggle(ui, !single && !double, "Mix");
        if on_hover(r, Topic::BracePattern).clicked() {
            (b.bottom_pattern, b.middle_pattern, b.top_pattern) = (P::Single, P::Single, P::Double);
        }
        let r = segmented::toggle(ui, single, "Single");
        if on_hover(r, Topic::BracePattern).clicked() {
            (b.bottom_pattern, b.middle_pattern, b.top_pattern) = (P::Single, P::Single, P::Single);
        }
        let r = segmented::toggle(ui, double, "Crossed");
        if on_hover(r, Topic::BracePattern).clicked() {
            (b.bottom_pattern, b.middle_pattern, b.top_pattern) = (P::Double, P::Double, P::Double);
        }
    });
    if !single && !double {
        for (label, pattern, topic) in [
            ("Bottom", &mut b.bottom_pattern, Topic::BraceBottom),
            ("Middle", &mut b.middle_pattern, Topic::BraceMiddle),
            ("Top", &mut b.top_pattern, Topic::BraceTop),
        ] {
            rows::choices(ui, label, |ui| {
                let r = segmented::toggle(ui, *pattern == P::Single, "Single");
                if on_hover(theme::in_row(r, label, "Single"), topic).clicked() {
                    *pattern = P::Single;
                }
                let r = segmented::toggle(ui, *pattern == P::Double, "Crossed");
                if on_hover(theme::in_row(r, label, "Crossed"), topic).clicked() {
                    *pattern = P::Double;
                }
            });
        }
    }
    for (label, v) in [
        ("Bottom steps", &mut b.bottom_steps),
        ("Top steps", &mut b.top_steps),
    ] {
        let mut f = *v as f64;
        if drag(ui, label, &mut f, 0.05, 1.0..=5.0, "") {
            *v = f.round() as usize;
        }
    }
    drag(ui, "Step height", &mut b.step_mm, 0.1, 1.0..=30.0, " mm");
    drag(
        ui,
        "Start height",
        &mut b.z_start_mm,
        0.1,
        0.0..=30.0,
        " mm",
    );
    drag(
        ui,
        "Thickest brace",
        &mut b.max_diameter_mm,
        0.01,
        0.1..=5.0,
        " mm",
    );
    drag(
        ui,
        "Longest reach",
        &mut b.max_distance_mm,
        0.1,
        2.0..=30.0,
        " mm",
    );
    rows::choices(ui, "Diagonal neighbours", |ui| {
        for (d, name) in [
            (D::None, "None"),
            (D::Single, "Every other"),
            (D::Double, "All"),
        ] {
            let r = segmented::toggle(ui, b.diagonals == d, name);
            if on_hover(r, Topic::DiagonalNeighbours).clicked() {
                b.diagonals = d;
            }
        }
    });
}

/// Brace the supports of `object` (or of every model) to their neighbours.
pub fn brace(app: &mut App, object: Option<u64>) {
    let (_, bvh) = ground(app);
    let models: Vec<u64> = match object {
        Some(o) => vec![o],
        None => app
            .scene
            .objects
            .iter()
            .filter(|o| o.visible && o.kind == ObjectKind::Model)
            .map(|o| o.id)
            .collect(),
    };
    let mut new = Vec::new();
    for m in models {
        let key = obj_key(m);
        let group: Vec<ParametricSupport> = app
            .scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(&key))
            .cloned()
            .collect();
        if group.len() < 2 {
            continue;
        }
        let options = build_options(app, Some(m));
        new.extend(rs_supports::brace_supports(
            &group,
            &bvh,
            &options,
            &app.supports.edit.bracing,
        ));
    }
    if new.is_empty() {
        app.message = Some((
            "Nothing to brace: no neighbouring supports within reach, or they are braced already"
                .into(),
            true,
        ));
        return;
    }
    push_new(app, new, "Added braces");
}

/// Brace the last `n` supports among themselves, in the same undo step as
/// adding them. Returns the braces added.
fn brace_newest(app: &mut App, model: u64, n: usize) -> usize {
    let start = app.scene.supports.len().saturating_sub(n);
    let group = app.scene.supports[start..].to_vec();
    if group.len() < 2 {
        return 0;
    }
    let (_, bvh) = ground(app);
    let braces = rs_supports::brace_supports(
        &group,
        &bvh,
        &build_options(app, Some(model)),
        &app.supports.edit.bracing,
    );
    let k = extend_with_ids(app, braces);
    app.changed();
    k
}

/// Remove every brace of `object` (or of every model).
fn remove_braces(app: &mut App, object: Option<u64>) {
    let key = object.map(obj_key);
    let is_brace = |s: &ParametricSupport| s.parent_tip_id.is_some() && s.parent_base_id.is_some();
    if !app
        .scene
        .supports
        .iter()
        .any(|s| is_brace(s) && (key.is_none() || s.object_id_tip == key))
    {
        return;
    }
    app.checkpoint();
    app.scene
        .supports
        .retain(|s| !(is_brace(s) && (key.is_none() || s.object_id_tip == key)));
    app.changed();
}

/// One support per grid node under `object`, in place of the support
/// grid it had: one undo step.
fn grid(app: &mut App, object: u64) {
    let Some(new) = grid_supports(app, object) else {
        return;
    };
    if new.is_empty() {
        app.message = Some((
            tr("The grid found no downward-facing surface to hold").into(),
            true,
        ));
        return;
    }
    app.checkpoint();
    let n = put_grid(app, object, new);
    app.changed();
    app.message = Some((format!("{}: {n}", tr("Added grid supports")), false));
}

/// The support grid under `object` as the settings say now; `None` when
/// the model is gone.
fn grid_supports(app: &App, object: u64) -> Option<Vec<ParametricSupport>> {
    let o = app
        .scene
        .object(object)
        .filter(|o| o.kind == ObjectKind::Model)?;
    let mesh = o.world_mesh();
    let bvh = Bvh::build(&mesh);
    let opts = SupportGridOptions {
        gap_mm: app.supports.auto.grid_mm,
        overhang_angle_deg: app.supports.edit.grid_overhang_deg,
        ..SupportGridOptions::default()
    };
    Some(rs_supports::support_grid(
        &mesh,
        &bvh,
        Some(obj_key(object)),
        &app.supports.settings,
        &opts,
    ))
}

/// Take off the support grid `object` had (with what stands on it) and
/// put `new` there instead, without an undo step. Returns how many.
fn put_grid(app: &mut App, object: u64, new: Vec<ParametricSupport>) -> usize {
    let mut gone = app
        .supports
        .edit
        .grid_made
        .remove(&object)
        .unwrap_or_default();
    if !gone.is_empty() {
        crate::supports::with_dependents(&app.scene.supports, &mut gone);
        app.scene.supports.retain(|s| !gone.contains(&s.id));
    }
    let n = extend_with_ids(app, new);
    let ids = app.scene.supports[app.scene.supports.len() - n..]
        .iter()
        .map(|s| s.id.clone())
        .collect();
    app.supports.edit.grid_made.insert(object, ids);
    n
}

/// The support grid's settings changed: each model that has a support
/// grid gets it again at the new settings once the pointer is up, all in
/// one undo step.
pub(crate) fn regrid(app: &mut App, ctx: &egui::Context) {
    if !app.supports.edit.grid_redo || ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    app.supports.edit.grid_redo = false;
    // Only grids whose supports are still there (all of them taken off
    // by hand, or undone, leaves none to follow).
    let present: HashSet<&str> = app.scene.supports.iter().map(|s| s.id.as_str()).collect();
    let mut models: Vec<u64> = app
        .supports
        .edit
        .grid_made
        .iter()
        .filter(|(_, ids)| ids.iter().any(|id| present.contains(id.as_str())))
        .map(|(&m, _)| m)
        .collect();
    models.sort_unstable();
    let fresh: Vec<(u64, Vec<ParametricSupport>)> = models
        .into_iter()
        .filter_map(|m| grid_supports(app, m).map(|g| (m, g)))
        .collect();
    if fresh.is_empty() {
        return;
    }
    app.checkpoint();
    for (m, g) in fresh {
        put_grid(app, m, g);
    }
    app.changed();
}

// ----- painting -----------------------------------------------------------------------------

/// The triangles painted on `model`, for automatic supports that keep to
/// them: the search tree of the world mesh they number, those triangles,
/// and the transform the model had when painted. `None` when nothing is
/// painted on it.
pub(crate) fn painted(app: &App, model: u64) -> Option<(Arc<Bvh>, BTreeSet<u32>, rs_mesh::Mat4)> {
    let p = app
        .supports
        .edit
        .paint
        .as_ref()
        .filter(|p| p.model == model && !p.triangles.is_empty())?;
    Some((p.bvh.clone(), p.triangles.clone(), p.transform))
}

fn paint_target(app: &mut App, model: u64) -> Option<&mut Paint> {
    let o = app.scene.object(model)?;
    let fresh = app
        .supports
        .edit
        .paint
        .as_ref()
        .is_some_and(|p| p.model == model && p.transform == o.transform);
    if !fresh {
        let mesh = o.world_mesh();
        let bvh = Bvh::build(&mesh);
        app.supports.edit.paint = Some(Paint {
            model,
            transform: o.transform,
            mesh: Arc::new(mesh),
            bvh: Arc::new(bvh),
            triangles: BTreeSet::new(),
            overlay: None,
            neighbours: None,
        });
    }
    app.supports.edit.paint.as_mut()
}

/// Paint (or with `erase`, unpaint) the triangles under the brush where the
/// ray meets a model.
pub fn paint(app: &mut App, origin: Vec3, dir: Vec3, erase: bool) {
    let Some((model, _, _)) = app.pick(origin, dir) else {
        return;
    };
    let model = app.scene.attached.get(&model).copied().unwrap_or(model);
    if app
        .scene
        .object(model)
        .is_none_or(|o| o.kind != ObjectKind::Model)
    {
        return;
    }
    let e = &app.supports.edit;
    let (mode, r, face, crease) = (e.paint_mode, e.brush_mm, e.face_angle_deg, e.crease_deg);
    if mode == PaintMode::Lasso {
        return;
    }
    let Some(p) = paint_target(app, model) else {
        return;
    };
    let Some(hit) = p.bvh.ray_cast(origin, dir, f64::INFINITY) else {
        return;
    };
    let touched = match mode {
        PaintMode::Brush | PaintMode::Lasso => brush(&p.mesh, hit.point, r),
        PaintMode::Face | PaintMode::Smooth => {
            let adj = p
                .neighbours
                .get_or_insert_with(|| Arc::new(neighbours(&p.mesh)))
                .clone();
            let normals: Vec<Vec3> = (0..p.mesh.triangles.len())
                .map(|t| normal_at(&p.mesh, t as u32))
                .collect();
            let seed = normals[hit.triangle as usize];
            if mode == PaintMode::Face {
                let min = face.to_radians().cos();
                flood(&adj, hit.triangle, |_, u| {
                    normals[u as usize].dot(seed) >= min
                })
            } else {
                let min = crease.to_radians().cos();
                flood(&adj, hit.triangle, |t, u| {
                    normals[u as usize].dot(normals[t as usize]) >= min
                })
            }
        }
    };
    apply_paint(p, touched, erase);
}

/// Add (or with `erase`, remove) triangles from the painted set.
fn apply_paint(p: &mut Paint, touched: impl IntoIterator<Item = u32>, erase: bool) {
    let before = p.triangles.len();
    if erase {
        for t in touched {
            p.triangles.remove(&t);
        }
    } else {
        p.triangles.extend(touched);
    }
    if p.triangles.len() != before {
        p.overlay = None;
    }
}

fn normal_at(mesh: &Mesh, t: u32) -> Vec3 {
    let v = mesh.triangle(t as usize);
    (v[1] - v[0]).cross(v[2] - v[0]).normalized()
}

/// Even-odd test: is `p` inside the closed polygon `poly`?
fn inside(poly: &[egui::Pos2], p: egui::Pos2) -> bool {
    let mut odd = false;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

/// Paint the triangles of `model` inside the screen loop `poly` that the
/// camera at `eye` sees (facing it and not hidden by the model itself).
/// `to_screen` maps a world point to the screen.
pub fn lasso(
    app: &mut App,
    model: u64,
    poly: &[egui::Pos2],
    eye: Vec3,
    to_screen: impl Fn(Vec3) -> Option<egui::Pos2>,
    erase: bool,
) -> usize {
    if poly.len() < 3 {
        return 0;
    }
    let Some(p) = paint_target(app, model) else {
        return 0;
    };
    let picked: Vec<u32> = (0..p.mesh.triangles.len() as u32)
        .filter(|&t| {
            let v = p.mesh.triangle(t as usize);
            let c = (v[0] + v[1] + v[2]) * (1.0 / 3.0);
            if normal_at(&p.mesh, t).dot(eye - c) <= 0.0 {
                return false;
            }
            if !to_screen(c).is_some_and(|s| inside(poly, s)) {
                return false;
            }
            // Hidden behind another part of the model?
            p.bvh
                .ray_cast(eye, c - eye, 1.0)
                .is_none_or(|h| h.triangle == t || h.t > 1.0 - 1e-6)
        })
        .collect();
    let n = picked.len();
    apply_paint(p, picked, erase);
    n
}

/// Mirror the paint left–right across the model's middle.
pub fn mirror_paint(app: &mut App) {
    let Some(p) = app.supports.edit.paint.as_mut() else {
        return;
    };
    let b = p.mesh.bounds();
    let mid = (b.min.x + b.max.x) / 2.0;
    let reach = b.size().length() * 0.02;
    let mirrored: Vec<u32> = p
        .triangles
        .iter()
        .filter_map(|&t| {
            let v = p.mesh.triangle(t as usize);
            let c = (v[0] + v[1] + v[2]) * (1.0 / 3.0);
            let m = Vec3::new(2.0 * mid - c.x, c.y, c.z);
            p.bvh.closest_point(m, reach).map(|h| h.triangle)
        })
        .collect();
    apply_paint(p, mirrored, false);
}

/// Paint every triangle of the selected model (the down-facing ones get
/// supports).
pub fn paint_all(app: &mut App, model: u64) {
    if let Some(p) = paint_target(app, model) {
        let all = 0..p.mesh.triangles.len() as u32;
        apply_paint(p, all, false);
    }
}

/// For each triangle, the triangle across each of its edges (`u32::MAX`
/// where there is none or the edge is shared by more than two).
fn neighbours(mesh: &Mesh) -> Vec<[u32; 3]> {
    let mut first: std::collections::HashMap<(u32, u32), (u32, u8, bool)> =
        std::collections::HashMap::with_capacity(mesh.triangles.len() * 2);
    let mut out = vec![[u32::MAX; 3]; mesh.triangles.len()];
    for (t, tri) in mesh.triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (tri[k], tri[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            match first.get_mut(&key) {
                None => {
                    first.insert(key, (t as u32, k as u8, false));
                }
                Some((u, j, shared)) => {
                    if *shared {
                        // A third face on this edge: link none of them.
                        out[*u as usize][*j as usize] = u32::MAX;
                    } else {
                        out[*u as usize][*j as usize] = t as u32;
                        out[t][k] = *u;
                        *shared = true;
                    }
                }
            }
        }
    }
    out
}

/// The connected triangles reached from `seed` by crossing edges from `t`
/// to `u` where `accept(t, u)`.
fn flood(neighbours: &[[u32; 3]], seed: u32, accept: impl Fn(u32, u32) -> bool) -> Vec<u32> {
    let mut seen = std::collections::HashSet::from([seed]);
    let mut stack = vec![seed];
    while let Some(t) = stack.pop() {
        for &u in &neighbours[t as usize] {
            if u != u32::MAX && !seen.contains(&u) && accept(t, u) {
                seen.insert(u);
                stack.push(u);
            }
        }
    }
    let mut out: Vec<u32> = seen.into_iter().collect();
    out.sort_unstable();
    out
}

/// Triangles with a corner or centre within `r` of `at`.
fn brush(mesh: &Mesh, at: Vec3, r: f64) -> Vec<u32> {
    let r2 = r * r;
    (0..mesh.triangles.len())
        .filter(|&t| {
            let v = mesh.triangle(t);
            let c = (v[0] + v[1] + v[2]) * (1.0 / 3.0);
            std::iter::once(c)
                .chain(v)
                .any(|q| (q - at).dot(q - at) <= r2)
        })
        .map(|t| t as u32)
        .collect()
}

/// The painted triangles, lifted a little off the surface so they show.
pub fn paint_overlay(app: &mut App) -> Option<Arc<Mesh>> {
    let p = app.supports.edit.paint.as_mut()?;
    if p.triangles.is_empty() {
        return None;
    }
    if p.overlay.is_none() {
        let mut m = Mesh::default();
        for &t in &p.triangles {
            let v = p.mesh.triangle(t as usize);
            let n = (v[1] - v[0]).cross(v[2] - v[0]).normalized();
            let base = m.positions.len() as u32;
            for q in v {
                let q = q + n * 0.03;
                m.positions.push([q.x as f32, q.y as f32, q.z as f32]);
            }
            m.triangles.push([base, base + 1, base + 2]);
        }
        p.overlay = Some(Arc::new(m));
    }
    p.overlay.clone()
}

fn fill_painted(app: &mut App) {
    let Some(p) = app.supports.edit.paint.as_ref() else {
        return;
    };
    let tris: Vec<u32> = p.triangles.iter().copied().collect();
    let model = p.model;
    let parts = app.supports.edit.area_parts.clone();
    let [outline, start, inside] = parts
        .each_ref()
        .map(|part| style_settings(app, &part.style));
    let Some(p) = app.supports.edit.paint.as_ref() else {
        return;
    };
    let r = rs_supports::area_supports(
        &p.mesh,
        &p.bvh,
        &tris,
        Some(obj_key(p.model)),
        &AreaStyles {
            outline: &outline,
            start: &start,
            inside: &inside,
        },
        &AreaSupportOptions {
            max_lean_deg: app.supports.auto.max_lean(),
            plate_mm: Some([app.printer.size_x_mm, app.printer.size_y_mm]),
            ..app.supports.edit.area
        },
    );
    let (dropped, skipped) = (r.dropped.len(), r.skipped_triangles);
    if r.supports.is_empty() {
        app.message = Some((
            tr("No supports fit the painted area (does it face down?)").into(),
            true,
        ));
        return;
    }
    let placed = r.supports.len();
    let roles = r.roles;
    push_new(app, r.supports, "Added area supports");
    // The new supports are the last ones, in order: tag each part's.
    let first = app.scene.supports.len() - placed;
    for (k, part) in parts.iter().enumerate() {
        let tag = part.tag.trim();
        if tag.is_empty() {
            continue;
        }
        let ids: BTreeSet<String> = app.scene.supports[first..]
            .iter()
            .zip(&roles)
            .filter(|(_, r)| role_index(**r) == k)
            .map(|(s, _)| s.id.clone())
            .collect();
        crate::support_tags::tag(&mut app.scene.supports, &ids, tag);
    }
    let braces = if app.supports.edit.area_brace {
        brace_newest(app, model, placed)
    } else {
        0
    };
    if braces > 0
        && let Some((m, _)) = &mut app.message
    {
        m.push_str(&crate::i18n::trf(", braced with {}", &[&braces]));
    }
    if let Some(p) = app.supports.edit.paint.as_mut() {
        p.triangles.clear();
        p.overlay = None;
    }
    if dropped + skipped > 0
        && let Some((m, _)) = &mut app.message
    {
        m.push_str(&crate::i18n::trf(
            " ({} point(s) had no room, {} painted triangle(s) do not face down)",
            &[&dropped, &skipped],
        ));
    }
}

// ----- islands --------------------------------------------------------------------------------

fn find_islands(app: &mut App, model: u64) {
    let Some(o) = app.scene.object(model) else {
        return;
    };
    let mesh = o.world_mesh();
    let bvh = Bvh::build(&mesh);
    let prefs = &app.settings.prefs;
    let opts = IslandOptions {
        min_area_mm2: prefs.island_min_area_mm2.max(0.0),
        ..IslandPrecision::parse(&prefs.island_precision)
            .unwrap_or(IslandPrecision::Normal)
            .options()
    };
    let mut found = rs_supports::find_islands(&mesh, &bvh, &opts);
    let all = found.len();
    if prefs.island_skip_supported {
        let key = obj_key(model);
        let tips: Vec<[f64; 3]> = app
            .scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
            .map(|s| s.tip)
            .collect();
        found.retain(|i| !already_supported(i, &tips));
    }
    let skipped = all - found.len();
    app.message = Some((
        match (found.len(), skipped) {
            (0, 0) => {
                crate::i18n::tr("No islands: every region grows from one below it").to_string()
            }
            (0, s) => crate::i18n::trf("No unsupported islands ({} already have a support)", &[&s]),
            (n, 0) => crate::i18n::trf("{} island(s) marked", &[&n]),
            (n, s) => crate::i18n::trf(
                "{} island(s) marked ({} more already have a support)",
                &[&n, &s],
            ),
        },
        false,
    ));
    app.supports.edit.islands = Some(Islands {
        version: app.version,
        model,
        found,
    });
}

/// A support tip touches `island`: within its first layer's reach (the
/// radius of a disc of its area, plus a millimetre) and a millimetre of
/// its height.
fn already_supported(island: &Island, tips: &[[f64; 3]]) -> bool {
    let reach = (island.area_mm2 / std::f64::consts::PI).sqrt() + 1.0;
    let p = island.point;
    tips.iter().any(|t| {
        let (dx, dy) = (t[0] - p[0], t[1] - p[1]);
        (dx * dx + dy * dy).sqrt() <= reach && (t[2] - p[2]).abs() <= 1.0
    })
}

fn support_islands(app: &mut App) {
    let Some(isl) = app.supports.edit.islands.take() else {
        return;
    };
    // Each island's lowest point gets a support as a click would, placed
    // by the same engine.
    let settings = app.supports.settings.clone();
    let routed: Vec<Option<ParametricSupport>> = isl
        .found
        .iter()
        .map(|i| {
            crate::supports::route(app, isl.model, i.point, i.normal, settings.clone())
                .ok()
                .map(|r| r.support)
        })
        .collect();
    let left = routed.iter().filter(|r| r.is_none()).count();
    let mut new: Vec<ParametricSupport> = routed.into_iter().flatten().collect();
    crate::supports::mark_cavity(app, &mut new);
    push_new(app, new, "Supported islands");
    if left > 0 {
        app.message = Some((
            crate::i18n::trf(
                "{} island(s) have no room for a support; add one by hand nearby",
                &[&left],
            ),
            true,
        ));
    }
}

/// Island markers over the 3-D view while they are current.
pub fn draw_islands(app: &App, painter: &egui::Painter, rect: egui::Rect) {
    let (Some(isl), Some(vp)) = (&app.supports.edit.islands, &app.viewport) else {
        return;
    };
    if isl.version != app.version {
        return;
    }
    for i in &isl.found {
        let p = Vec3::new(i.point[0], i.point[1], i.point[2]);
        if let Some(s) = crate::edit::project(&vp.camera, p, rect) {
            painter.circle_stroke(s, 7.0, egui::Stroke::new(2.0, color::ISLAND));
            painter.circle_filled(s, 2.5, color::ISLAND);
        }
    }
}

/// Where a click in add mode would put a support: a short line out of
/// the surface under the pointer, red where the surface faces up and no
/// support can go.
pub fn draw_aim(app: &App, painter: &egui::Painter, rect: egui::Rect) {
    if app.tool != Tool::AddSupport || app.supports.edit.stroke.is_some() {
        return;
    }
    let (Some((p, n)), Some(vp)) = (app.supports.edit.aim, &app.viewport) else {
        return;
    };
    let branch = app.supports.edit.add_kind == AddKind::Branch
        || app.ctx.input(|i| i.modifiers.alt && !i.modifiers.ctrl);
    let colour = if branch || faces_down(n) {
        color::ok()
    } else {
        color::error()
    };
    let (Some(a), Some(b)) = (
        crate::edit::project(&vp.camera, p, rect),
        crate::edit::project(&vp.camera, p + n.normalized() * AIM_MM, rect),
    ) else {
        return;
    };
    painter.line_segment([a, b], egui::Stroke::new(2.0, colour));
    painter.circle_filled(a, 3.0, colour);
}

/// Length of the add-mode pointer line.
const AIM_MM: f64 = 3.0;

// ----- panel -------------------------------------------------------------------------------------

/// The selected supports' other actions, in the "More…" menu of the
/// Selected supports group: the same actions a search shows inline.
fn more_actions(app: &mut App, ui: &mut egui::Ui, selected: Option<u64>) {
    let n = app.supports.edit.selected.len();
    if Button::new("Select all")
        .icon(Icon::Select)
        .show(ui)
        .on_hover_text(tr("Every support of the selected model, or of all models"))
        .clicked()
    {
        select_all_of(app, selected);
        ui.close();
    }
    if Button::new("Deselect").icon(Icon::Close).show(ui).clicked() {
        app.supports.edit.selected.clear();
        ui.close();
    }
    ui.separator();
    let ops = [
        (
            Reshape::Vertical,
            "Vertical",
            "Base straight under the tip (Option+V)",
        ),
        (
            Reshape::Pillar,
            "Pillar",
            "One straight column under the tip (Option+P)",
        ),
        (
            Reshape::Straight,
            "Straight",
            "Point the tip at the base (Option+S)",
        ),
        (
            Reshape::Recalculate,
            "Recalculate",
            "Place again the way automatic supports are placed (Option+R)",
        ),
        (
            Reshape::Restyle(None),
            "Apply shape",
            "Give them the shape settings in Support type",
        ),
    ];
    for (op, label, tip) in ops {
        if Button::new(label).show(ui).on_hover_text(tr(tip)).clicked() {
            reshape(app, op);
            ui.close();
        }
    }
    if Button::new("Branch")
        .icon(Icon::Branch)
        .show(ui)
        .on_hover_text(tr(
            "Stand short ones on taller neighbours among them (Option+Shift+P)",
        ))
        .clicked()
    {
        branch_selected(app);
        ui.close();
    }
    if Button::new("Fill line")
        .enabled(n == 2)
        .show(ui)
        .on_hover_text(tr(
            "With two selected: supports along the model between their tips, \
             at the painted-area spacing",
        ))
        .clicked()
    {
        fill_line(app);
        ui.close();
    }
    ui.separator();
    for (k, p) in rs_supports::SupportPreset::ALL.into_iter().enumerate() {
        let words = match p {
            rs_supports::SupportPreset::Light => tr("Make light"),
            rs_supports::SupportPreset::Medium => tr("Make medium"),
            rs_supports::SupportPreset::Heavy => tr("Make heavy"),
        };
        let r = Button::words(words).icon(icons::for_preset(p)).show(ui);
        if theme::in_row(r, "Make", p.name())
            .on_hover_text(format!("Cmd+{}", k + 1))
            .clicked()
        {
            reshape(app, Reshape::Restyle(Some(p)));
            ui.close();
        }
    }
    let favourites: Vec<String> = app
        .support_presets
        .saved
        .iter()
        .take(FAVOURITE_KEYS)
        .map(|p| p.name.clone())
        .collect();
    for (k, name) in favourites.into_iter().enumerate() {
        if Button::words(crate::i18n::trf("Make {}", &[&name]))
            .show(ui)
            .on_hover_text(crate::i18n::trf("Your saved preset (Cmd+{})", &[&(k + 4)]))
            .clicked()
        {
            reshape(app, Reshape::Favourite(k));
            ui.close();
        }
    }
}

/// The supports panel's editing by hand: the Add tool's settings, the
/// selected supports, tags, what shows, painting and islands. Parts of
/// its "Supports by hand" card. `selected` is the selected model.
pub fn by_hand(app: &mut App, ui: &mut egui::Ui, selected: Option<u64>) {
    prune(app);
    regrid(app, &ui.ctx().clone());
    if app
        .supports
        .edit
        .islands
        .as_ref()
        .is_some_and(|i| i.version != app.version)
    {
        app.supports.edit.islands = None;
    }

    // A search shows the Add tool's settings while it is off too.
    if app.tool == Tool::AddSupport || crate::settings_search::shows_hidden(ui) {
        theme::section(ui, "New support", |ui| {
            let names = AddKind::ALL.map(|k| k.label());
            crate::settings_search::segmented(ui, &names, |ui, i| {
                let k = AddKind::ALL[i];
                let r = segmented::toggle(ui, app.supports.edit.add_kind == k, k.label());
                let r = theme::in_row(r, "New support", k.label());
                let r = crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::NewSupport),
                );
                if r.clicked() {
                    app.supports.edit.add_kind = k;
                }
                r
            });
            rows::note(ui, app.supports.edit.add_kind.hint());
            let e = &mut app.supports.edit;
            rows::choices(ui, "Mirror", |ui| {
                for (axis, label) in [
                    (None, "Off"),
                    (Some(0), "Left-right"),
                    (Some(1), "Front-back"),
                ] {
                    let r = segmented::toggle(ui, e.mirror == axis, label);
                    if crate::explain::on_hover(r, crate::explain::Topic::MirrorSupports).clicked()
                    {
                        e.mirror = axis;
                    }
                }
            });
            crate::explain::on_hover(
                Checkbox::new(&mut e.draw, "Draw by dragging")
                    .searched()
                    .show(ui),
                crate::explain::Topic::Words(crate::explain::Words::DrawByDragging),
            );
            crate::settings_search::enabled(ui, e.draw, |ui| {
                // Its own name: "Spacing" is also the automatic supports'.
                crate::explain::row(ui, crate::explain::Topic::DrawnSpacing, |ui| {
                    crate::settings_search::row(ui, "Spacing", |ui, hit| {
                        ui.horizontal(|ui| {
                            ui.set_min_height(size::ROW_H);
                            theme::key_marked(ui, "Spacing", hit);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let field = crate::ui_kit::NumberField::new(&mut e.draw_gap_mm)
                                        .custom_parser(crate::limits::parse)
                                        .range(0.3..=20.0)
                                        .speed(0.05)
                                        .suffix(" mm");
                                    let r = ui
                                        .add_sized([size::VALUE_W, size::ROW_H], field)
                                        .accessible_name(tr("Spacing of drawn supports"));
                                    hit.control(r.id);
                                },
                            );
                        });
                    })
                });
                crate::explain::on_hover(
                    Checkbox::new(&mut e.avoid_all, "Keep clear of existing supports")
                        .searched()
                        .show(ui),
                    crate::explain::Topic::Words(
                        crate::explain::Words::KeepClearOfExistingSupports,
                    ),
                );
                rows::choices(ui, "Pen pressure", |ui| {
                    for m in PressureMode::ALL {
                        let r = segmented::toggle(ui, e.pressure == m, m.name());
                        let r = theme::in_row(r, "Pen pressure", m.name());
                        if crate::explain::on_hover(
                            r,
                            crate::explain::Topic::Words(crate::explain::Words::PenPressure),
                        )
                        .clicked()
                        {
                            e.pressure = m;
                        }
                    }
                });
                if e.pressure == PressureMode::Size || crate::settings_search::shows_hidden(ui) {
                    drag(
                        ui,
                        "Light below",
                        &mut e.light_below,
                        0.5,
                        0.0..=100.0,
                        " %",
                    );
                    drag(
                        ui,
                        "Heavy above",
                        &mut e.heavy_above,
                        0.5,
                        0.0..=100.0,
                        " %",
                    );
                    e.heavy_above = e.heavy_above.max(e.light_below);
                }
                drag(
                    ui,
                    "Stop where the surface turns",
                    &mut e.max_turn_deg,
                    0.5,
                    0.0..=180.0,
                    "\u{b0}",
                );
                rows::note(ui, "Hold Shift while dragging to remove supports instead");
            });
        });
    }

    let n = app.supports.edit.selected.len();
    theme::fold(
        ui,
        "Selected supports",
        n > 0 || app.picks_supports(),
        |ui| {
            if n == 0 {
                rows::note(
                    ui,
                    "Click a support to select it, Shift+click to add more; Delete removes them.",
                );
            } else {
                theme::row_marked(
                    ui,
                    "Selected",
                    &n.to_string(),
                    color::support_selected_ink(),
                );
                if app.picks_supports() {
                    rows::note(
                        ui,
                        "Drag a dot to move a tip or base, a ring to bend the support there.",
                    );
                }
            }
            // A search shows every action, so it finds each by name.
            // Otherwise the few used most, and the rest in one menu.
            if crate::settings_search::active(ui) {
                crate::settings_search::wrapped(ui, |ui| {
                    if Button::new("Select all")
                        .icon(Icon::Select)
                        .searched()
                        .show(ui)
                        .on_hover_text(tr("Every support of the selected model, or of all models"))
                        .clicked()
                    {
                        select_all_of(app, selected);
                    }
                    if n > 0
                        && Button::new("Deselect")
                            .icon(Icon::Close)
                            .searched()
                            .show(ui)
                            .clicked()
                    {
                        app.supports.edit.selected.clear();
                    }
                });
                crate::settings_search::enabled(ui, n > 0, |ui| {
                    crate::settings_search::wrapped(ui, |ui| {
                        let ops = [
                            (
                                Reshape::Vertical,
                                "Vertical",
                                "Base straight under the tip (Option+V)",
                            ),
                            (
                                Reshape::Pillar,
                                "Pillar",
                                "One straight column under the tip (Option+P)",
                            ),
                            (
                                Reshape::Straight,
                                "Straight",
                                "Point the tip at the base (Option+S)",
                            ),
                            (
                                Reshape::Recalculate,
                                "Recalculate",
                                "Place again the way automatic supports are placed (Option+R)",
                            ),
                            (
                                Reshape::Restyle(None),
                                "Apply shape",
                                "Give them the shape settings in Support type",
                            ),
                        ];
                        for (op, label, tip) in ops {
                            if Button::new(label)
                                .searched()
                                .show(ui)
                                .on_hover_text(tr(tip))
                                .clicked()
                            {
                                reshape(app, op);
                            }
                        }
                        // Named apart from the models' Duplicate and Delete,
                        // which share the Prepare panel.
                        let r = Button::new("Duplicate")
                            .icon(Icon::Duplicate)
                            .searched()
                            .show(ui)
                            .on_hover_text(tr(
                                "Copies in the same place, selected, to drag elsewhere (Alt+D)",
                            ));
                        if theme::in_row(r, "Supports", "Duplicate").clicked() {
                            duplicate_selected(app);
                        }
                        if Button::new("Branch")
                            .icon(Icon::Branch)
                            .searched()
                            .show(ui)
                            .on_hover_text(tr(
                                "Stand short ones on taller neighbours among them (Option+Shift+P)",
                            ))
                            .clicked()
                        {
                            branch_selected(app);
                        }
                        if Button::new("Fill line")
                            .enabled(app.supports.edit.selected.len() == 2)
                            .searched()
                            .show(ui)
                            .on_hover_text(tr(
                                "With two selected: supports along the model between their tips, \
                                 at the painted-area spacing",
                            ))
                            .clicked()
                        {
                            fill_line(app);
                        }
                        let r = Button::new("Delete")
                            .icon(Icon::Delete)
                            .searched()
                            .show(ui)
                            .on_hover_text(tr(
                                "Delete (Backspace); also removes what stands on them",
                            ));
                        if theme::in_row(r, "Supports", "Delete").clicked() {
                            delete_selected(app);
                        }
                    });
                    rows::choices(ui, "Make", |ui| {
                        for (k, p) in rs_supports::SupportPreset::ALL.into_iter().enumerate() {
                            let r = Button::words(p.name()).icon(icons::for_preset(p)).show(ui);
                            if theme::in_row(r, "Make", p.name())
                                .on_hover_text(format!("Cmd+{}", k + 1))
                                .clicked()
                            {
                                reshape(app, Reshape::Restyle(Some(p)));
                            }
                        }
                        let favourites: Vec<String> = app
                            .support_presets
                            .saved
                            .iter()
                            .take(FAVOURITE_KEYS)
                            .map(|p| p.name.clone())
                            .collect();
                        for (k, name) in favourites.into_iter().enumerate() {
                            if Button::words(name)
                                .show(ui)
                                .on_hover_text(crate::i18n::trf(
                                    "Your saved preset (Cmd+{})",
                                    &[&(k + 4)],
                                ))
                                .clicked()
                            {
                                reshape(app, Reshape::Favourite(k));
                            }
                        }
                    });
                });
            } else if n == 0 {
                if Button::new("Select all")
                    .icon(Icon::Select)
                    .searched()
                    .show(ui)
                    .on_hover_text(tr("Every support of the selected model, or of all models"))
                    .clicked()
                {
                    select_all_of(app, selected);
                }
            } else {
                crate::settings_search::wrapped(ui, |ui| {
                    // Named apart from the models' Duplicate and Delete,
                    // which share the Prepare panel.
                    let r = Button::new("Duplicate")
                        .icon(Icon::Duplicate)
                        .searched()
                        .show(ui)
                        .on_hover_text(tr(
                            "Copies in the same place, selected, to drag elsewhere (Alt+D)",
                        ));
                    if theme::in_row(r, "Supports", "Duplicate").clicked() {
                        duplicate_selected(app);
                    }
                    let r = Button::new("Delete")
                        .icon(Icon::Delete)
                        .searched()
                        .show(ui)
                        .on_hover_text(tr("Delete (Backspace); also removes what stands on them"));
                    if theme::in_row(r, "Supports", "Delete").clicked() {
                        delete_selected(app);
                    }
                    let more = MoreMenu::new("More…").show(ui, |ui| {
                        more_actions(app, ui, selected);
                    });
                    theme::in_row(more.response, "Selected supports", "More…").on_hover_text(tr(
                        "Reshape, branch, fill a line, make them a support type",
                    ));
                });
            }
        },
    );

    crate::support_tags::panel(app, ui);
    crate::support_filters::panel(app, ui);

    theme::fold(ui, "Paint supports", app.tool == Tool::PaintSupport, |ui| {
        let r = crate::settings_search::toggle(
            ui,
            app.tool == Tool::PaintSupport,
            Some(Icon::Paint),
            "Paint",
        )
        .on_hover_text(tr("Drag over a model's underside; Shift+drag erases"));
        if crate::ui_kit::audit::not_a_setting(r, "a tool: drags then paint").clicked() {
            app.tool = if app.tool == Tool::PaintSupport {
                Tool::Select
            } else {
                Tool::PaintSupport
            };
        }
        let e = &mut app.supports.edit;
        rows::choices(ui, "Paint with", |ui| {
            for (mode, name) in [
                (PaintMode::Brush, "Brush"),
                (PaintMode::Face, "Whole face"),
                (PaintMode::Smooth, "Smooth area"),
                (PaintMode::Lasso, "Lasso"),
            ] {
                let r = segmented::toggle(ui, e.paint_mode == mode, name);
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::PaintWith),
                )
                .clicked()
                {
                    e.paint_mode = mode;
                }
            }
        });
        // Each way of painting's own setting; a search shows them all.
        let all = crate::settings_search::shows_hidden(ui);
        if all || e.paint_mode == PaintMode::Brush {
            drag(ui, "Brush size", &mut e.brush_mm, 0.05, 0.2..=10.0, " mm");
        }
        if all || e.paint_mode == PaintMode::Face {
            drag(
                ui,
                "Face angle",
                &mut e.face_angle_deg,
                0.5,
                1.0..=45.0,
                "°",
            );
        }
        if all || e.paint_mode == PaintMode::Smooth {
            drag(
                ui,
                "Stop at edges sharper than",
                &mut e.crease_deg,
                0.5,
                5.0..=89.0,
                "°",
            );
        }
        rows::note(ui, "Shift erases.");
        area_controls(app, ui);
        let painted = app
            .supports
            .edit
            .paint
            .as_ref()
            .map_or(0, |p| p.triangles.len());
        if painted > 0 {
            theme::row(ui, "Painted triangles", &painted.to_string());
        }
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Support painted area")
                .enabled(painted > 0)
                .searched()
                .show(ui)
                .clicked()
            {
                fill_painted(app);
            }
            if Button::new("Paint all")
                .enabled(selected.is_some())
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Paint the whole selected model; only its downward faces get supports",
                ))
                .clicked()
                && let Some(id) = selected
            {
                paint_all(app, id);
            }
            if Button::new("Mirror")
                .enabled(painted > 0)
                .searched()
                .show(ui)
                .on_hover_text(tr("Paint the same areas on the other side (left–right)"))
                .clicked()
            {
                mirror_paint(app);
            }
            if Button::new("Clear paint")
                .enabled(painted > 0)
                .searched()
                .show(ui)
                .clicked()
                && let Some(p) = app.supports.edit.paint.as_mut()
            {
                p.triangles.clear();
                p.overlay = None;
            }
        });
    });

    theme::fold(ui, "Islands", false, |ui| {
        let found = app.supports.edit.islands.as_ref().map(|i| i.found.len());
        let prefs = &mut app.settings.prefs;
        let mut changed = false;
        let level =
            IslandPrecision::parse(&prefs.island_precision).unwrap_or(IslandPrecision::Normal);
        rows::choices(ui, "Precision", |ui| {
            for p in IslandPrecision::ALL {
                let r = segmented::toggle(ui, p == level, p.name());
                let r = theme::in_row(r, "Precision", p.name());
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::IslandPrecision),
                )
                .clicked()
                {
                    prefs.island_precision = p.name().into();
                    changed = true;
                }
            }
        });
        changed |= drag(
            ui,
            "Smallest island",
            &mut prefs.island_min_area_mm2,
            0.05,
            0.0..=100.0,
            " mm²",
        );
        let r = Checkbox::new(
            &mut prefs.island_skip_supported,
            "Skip islands that have a support",
        )
        .searched()
        .show(ui);
        changed |= crate::explain::on_hover(
            r,
            crate::explain::Topic::Words(crate::explain::Words::SkipSupportedIslands),
        )
        .changed();
        if changed {
            app.settings.mark_prefs();
        }
        crate::settings_search::wrapped(ui, |ui| {
            crate::settings_search::enabled(ui, selected.is_some(), |ui| {
                if Button::new("Find islands")
                    .icon(Icon::Islands)
                    .searched()
                    .show(ui)
                    .on_hover_text(tr("Mark parts of the selected model that start in mid-air"))
                    .clicked()
                    && let Some(id) = selected
                {
                    find_islands(app, id);
                }
            });
            if let Some(n) = found {
                // What Find islands found: shown with it.
                if n > 0
                    && crate::settings_search::along(ui, "Find islands", |ui| {
                        Button::words(crate::i18n::trf("Support {} island(s)", &[&n]))
                            .icon(Icon::AutoSupports)
                            .show(ui)
                            .clicked()
                    }) == Some(true)
                {
                    support_islands(app);
                }
                if Button::new("Hide marks")
                    .icon(Icon::EyeOff)
                    .searched()
                    .show(ui)
                    .clicked()
                {
                    app.supports.edit.islands = None;
                }
            }
        });
    });
}

/// Bracing between supports, and the plate grid: the supports panel's
/// "Bracing and plate grid" card. The grid's spacing serves both the
/// automatic supports that snap to it and "Add support grid"; it shows on
/// the plate while snapping is on or while its controls are looked at.
/// `selected` is the selected model.
pub fn bracing(app: &mut App, ui: &mut egui::Ui, selected: Option<u64>) {
    theme::fold(ui, "Bracing and plate grid", false, |ui| {
        let any = !app.scene.supports.is_empty();
        crate::settings_search::wrapped(ui, |ui| {
            if Button::new("Brace selected model")
                .icon(Icon::Brace)
                .enabled(any && selected.is_some())
                .searched()
                .show(ui)
                .on_hover_text(tr("Join neighbouring supports with cross braces"))
                .clicked()
                && let Some(id) = selected
            {
                brace(app, Some(id));
            }
            if Button::new("Brace all")
                .icon(Icon::Brace)
                .enabled(any)
                .searched()
                .show(ui)
                .clicked()
            {
                brace(app, None);
            }
            if Button::new("Remove braces")
                .icon(Icon::Delete)
                .enabled(any)
                .searched()
                .show(ui)
                .on_hover_text(tr("Of the selected model, or of all models"))
                .clicked()
            {
                remove_braces(app, selected);
            }
        });
        bracing_settings(ui, &mut app.supports.edit.bracing);
        crate::settings_search::extra(ui, |ui| ui.separator());
        let spacing = app.supports.auto.grid_mm;
        let overhang = app.supports.edit.grid_overhang_deg;
        let s = &mut app.supports;
        let r = crate::supports::drag_in(
            ui,
            "Plate grid spacing",
            &mut s.auto.grid_mm,
            0.1,
            1.0..=30.0,
            " mm",
        );
        crate::plate_grid::peek(&mut s.plate_grid, &r);
        let r = crate::explain::on_hover(
            Checkbox::new(&mut s.auto.snap_grid, "Snap automatic supports to the grid")
                .searched()
                .show(ui),
            crate::explain::Topic::SnapToGrid,
        );
        crate::plate_grid::peek(&mut s.plate_grid, &r);
        drag(
            ui,
            "Hold surfaces flatter than",
            &mut s.edit.grid_overhang_deg,
            0.5,
            5.0..=89.0,
            "\u{b0}",
        );
        if s.auto.grid_mm != spacing || s.edit.grid_overhang_deg != overhang {
            s.edit.grid_redo = true;
        }
        crate::settings_search::enabled(ui, selected.is_some(), |ui| {
            let r = Button::new("Add support grid")
                .icon(Icon::Grid)
                .searched()
                .show(ui)
                .on_hover_text(tr("A support at every grid point under the selected model"));
            crate::plate_grid::peek(&mut app.supports.plate_grid, &r);
            if r.clicked()
                && let Some(id) = selected
            {
                grid(app, id);
            }
        });
    });
}

/// How painted areas are filled: the outline rows, the inside, spacing
/// up the area, and each part's support shape and tag.
fn area_controls(app: &mut App, ui: &mut egui::Ui) {
    // A part's style list: room for "Current settings" beside the part's
    // name and its tag, narrower where the panel is (its words shortened).
    const STYLE_W: f32 = 140.0;
    // The narrowest a style list is read in a table; narrower, each part's
    // name goes over its list and tag.
    const STYLE_LEAST: f32 = 80.0;
    crate::support_presets::ensure_loaded(app);
    let mine: Vec<String> = app
        .support_presets
        .saved
        .iter()
        .map(|s| s.name.clone())
        .collect();
    let e = &mut app.supports.edit;
    let a = &mut e.area;
    crate::explain::on_hover(
        Checkbox::new(&mut a.outline, "Outline row")
            .searched()
            .show(ui),
        crate::explain::Topic::OutlineRow,
    );
    if a.outline || crate::settings_search::shows_hidden(ui) {
        {
            drag(
                ui,
                "Outline spacing",
                &mut a.outline_spacing_mm,
                0.05,
                0.5..=10.0,
                " mm",
            );
            drag(
                ui,
                "Set in from the edge",
                &mut a.outline_inset_mm,
                0.05,
                0.0..=10.0,
                " mm",
            );
            let mut second = a.second_row_mm.is_some();
            if crate::explain::on_hover(
                Checkbox::new(&mut second, "Second row").searched().show(ui),
                crate::explain::Topic::SecondRow,
            )
            .changed()
            {
                a.second_row_mm = second.then_some(1.0);
            }
            if let Some(d) = a.second_row_mm.as_mut() {
                drag(ui, "Second row further in", d, 0.05, 0.2..=10.0, " mm");
            }
        }
    }
    crate::explain::on_hover(
        Checkbox::new(&mut a.inside, "Fill the inside")
            .searched()
            .show(ui),
        crate::explain::Topic::FillTheInside,
    );
    if a.inside || crate::settings_search::shows_hidden(ui) {
        {
            drag(
                ui,
                "Inside spacing",
                &mut a.spacing_mm,
                0.05,
                0.5..=10.0,
                " mm",
            );
            rows::choices(ui, "Fill", |ui| {
                for p in rs_supports::AreaPattern::ALL {
                    let r = segmented::toggle(ui, a.pattern == p, p.name());
                    if crate::explain::on_hover(
                        r,
                        crate::explain::Topic::Words(crate::explain::Words::FillPattern),
                    )
                    .clicked()
                    {
                        a.pattern = p;
                    }
                }
            });
            drag(
                ui,
                "Gap inside the outline",
                &mut a.inside_gap_mm,
                0.05,
                0.0..=10.0,
                " mm",
            );
        }
    }
    drag(
        ui,
        "Wider apart higher up",
        &mut a.height_spread,
        0.05,
        1.0..=5.0,
        "×",
    );
    rows::note(
        ui,
        "At the top of an area supports are this many times as far apart as at its bottom",
    );
    let mut share = a.start_share * 100.0;
    if drag(
        ui,
        "Heavier where it starts",
        &mut share,
        1.0,
        0.0..=100.0,
        " %",
    ) {
        a.start_share = share / 100.0;
    }
    rows::note(
        ui,
        "Outline supports this far up from an area's lowest point get the Where it starts style",
    );
    crate::explain::on_hover(
        Checkbox::new(&mut e.area_brace, "Brace them")
            .searched()
            .show(ui),
        crate::explain::Topic::Words(crate::explain::Words::BraceThem),
    );
    theme::fold(ui, "Style and tag of each part", false, |ui| {
        // A table, not rows: shown with the whole fold.
        crate::settings_search::extra(ui, |ui| {
            // The style lists take the room the names and tags leave, so
            // the table never runs past the panel's edge and widens it.
            let font = egui::TextStyle::Body.resolve(ui.style());
            let names = AreaRole::ALL
                .iter()
                .map(|r| {
                    ui.painter()
                        .layout_no_wrap(tr(r.name()).to_owned(), font.clone(), color::muted())
                        .size()
                        .x
                })
                .fold(0.0, f32::max);
            let gaps = 2.0 * ui.spacing().item_spacing.x;
            let style_w = (ui.available_width() - names - size::VALUE_W - gaps).min(STYLE_W);
            // A part's style list and tag, named by its name.
            let mut controls = |ui: &mut egui::Ui, role: AreaRole, name: egui::Id, w: f32| {
                let part = &mut e.area_parts[role_index(role)];
                // One width for every part, beside its tag: egui shortens
                // the words to the room the list is given, and a list's
                // width is only its least.
                let room = egui::vec2(w, size::ROW_H);
                let line = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(room, line, |ui| {
                    let r = Select::new(("area-style", role_index(role)))
                        .width(w)
                        .truncate()
                        .selected_text(part.style.label())
                        .show(ui, |ui| {
                            let choices = [AreaStyle::Current]
                                .into_iter()
                                .chain(SupportPreset::ALL.map(AreaStyle::Preset))
                                .chain(mine.iter().cloned().map(AreaStyle::Mine));
                            for c in choices {
                                let label = c.label();
                                crate::menus::option_value(ui, &mut part.style, c, label);
                            }
                        })
                        .response;
                    crate::explain::on_hover(
                        r,
                        crate::explain::Topic::Words(crate::explain::Words::AreaStyle),
                    )
                    .labelled_by(name);
                });
                TextField::new(&mut part.tag)
                    .hint("Tag")
                    .size([size::VALUE_W, size::ROW_H])
                    .show(ui)
                    .labelled_by(name)
                    .on_hover_text(tr(
                        "Tag the new supports of this part (leave empty for none)",
                    ));
            };
            if style_w >= STYLE_LEAST {
                egui::Grid::new("area-parts")
                    .num_columns(3)
                    .min_row_height(size::ROW_H)
                    .show(ui, |ui| {
                        ui.label("");
                        ui.label(Text::muted(tr("Style")));
                        ui.label(Text::muted(tr("Tag")));
                        ui.end_row();
                        for role in AreaRole::ALL {
                            let name = ui.label(Text::muted(tr(role.name()))).id;
                            controls(ui, role, name, style_w);
                            ui.end_row();
                        }
                    });
                return;
            }
            // Too narrow for a table (the style lists would be too short to
            // read): each part's name over its style list and tag, which
            // take the whole width between them.
            for role in AreaRole::ALL {
                let name = ui.label(Text::muted(tr(role.name()))).id;
                ui.horizontal(|ui| {
                    ui.set_min_height(size::ROW_H);
                    let gap = ui.spacing().item_spacing.x;
                    let w = ui.available_width() - size::VALUE_W - gap;
                    controls(ui, role, name, w.min(STYLE_W));
                });
            }
        });
    });
}

fn drag(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
) -> bool {
    let field = crate::ui_kit::NumberField::new(v)
        .speed(speed)
        .suffix(suffix)
        .custom_parser(crate::limits::parse)
        .range(range)
        .max_decimals(2);
    match card(label) {
        Some(topic) => crate::explain::field(ui, topic, label, field).changed(),
        None => theme::field(ui, None, label, field).changed(),
    }
}

/// The hover card of the number labelled `label` on this panel.
fn card(label: &str) -> Option<crate::explain::Topic> {
    use crate::explain::{Topic as T, Words as W};
    Some(match label {
        "Bottom steps" => T::BottomSteps,
        "Top steps" => T::TopSteps,
        "Step height" => T::StepHeight,
        "Start height" => T::StartHeight,
        "Thickest brace" => T::ThickestBrace,
        "Longest reach" => T::LongestReach,
        label => T::Words(match label {
            "Light below" => W::LightBelow,
            "Heavy above" => W::HeavyAbove,
            "Stop where the surface turns" => W::StopWhereTheSurfaceTurns,
            "Brush size" => W::BrushSize,
            "Face angle" => W::FaceAngle,
            "Stop at edges sharper than" => W::StopAtEdges,
            "Smallest island" => W::SmallestIsland,
            "Hold surfaces flatter than" => W::HoldSurfacesFlatterThan,
            "Outline spacing" => return Some(crate::explain::Topic::OutlineSpacing),
            "Set in from the edge" => W::SetInFromTheEdge,
            "Second row further in" => return Some(crate::explain::Topic::SecondRowFurtherIn),
            "Inside spacing" => return Some(crate::explain::Topic::InsideSpacing),
            "Gap inside the outline" => return Some(crate::explain::Topic::GapInsideTheOutline),
            "Wider apart higher up" => return Some(crate::explain::Topic::WiderApartHigherUp),
            "Heavier where it starts" => return Some(crate::explain::Topic::HeavierWhereItStarts),
            _ => return None,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Mesh {
        Mesh::new(
            vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
    }

    #[test]
    fn whole_face_stops_at_the_edges() {
        let face = |m: &Mesh, seed: u32, deg: f64| {
            let n0 = normal_at(m, seed);
            let min = f64::to_radians(deg).cos();
            flood(&neighbours(m), seed, |_, u| normal_at(m, u).dot(n0) >= min)
        };
        // A box: clicking the bottom fills both bottom triangles only.
        let m = rs_mesh::cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        assert!(neighbours(&m).iter().flatten().all(|&u| u != u32::MAX));
        let down = (0..m.triangles.len() as u32)
            .find(|&t| normal_at(&m, t).z < -0.5)
            .unwrap();
        assert_eq!(face(&m, down, 10.0).len(), 2);
        // Two faces folded 5° apart: one face at 2°, both at 10°.
        let z = 10.0 * 5f32.to_radians().tan();
        let fold = Mesh::new(
            vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, -10.0, z],
            ],
            vec![[0, 1, 2], [1, 0, 3]],
        );
        assert_eq!(face(&fold, 0, 2.0), vec![0]);
        assert_eq!(face(&fold, 0, 10.0), vec![0, 1]);
    }

    #[test]
    fn smooth_area_follows_a_curve_but_stops_at_corners() {
        // A strip bent 8° per step through 80°: each step is gentle, the
        // whole is not; then a 90° wall.
        let mut pos = Vec::new();
        let mut tris = Vec::new();
        let (mut x, mut z, mut a) = (0.0f32, 0.0f32, 0.0f32);
        for k in 0..12u32 {
            pos.push([x, 0.0, z]);
            pos.push([x, 5.0, z]);
            if k > 0 {
                let i = 2 * k;
                tris.push([i - 2, i, i + 1]);
                tris.push([i - 2, i + 1, i - 1]);
            }
            if k < 10 {
                a += 8f32.to_radians();
                x += a.cos();
                z += a.sin();
            } else {
                z += 1.0;
                x -= 3.0;
            }
        }
        let m = Mesh::new(pos, tris);
        let adj = neighbours(&m);
        let min = 30f64.to_radians().cos();
        let smooth = flood(&adj, 0, |t, u| {
            normal_at(&m, u).dot(normal_at(&m, t)) >= min
        });
        assert_eq!(smooth.len(), 20, "{smooth:?}");
    }

    #[test]
    fn lasso_inside_test() {
        let sq = [
            egui::pos2(0.0, 0.0),
            egui::pos2(10.0, 0.0),
            egui::pos2(10.0, 10.0),
            egui::pos2(0.0, 10.0),
        ];
        assert!(inside(&sq, egui::pos2(5.0, 5.0)));
        assert!(!inside(&sq, egui::pos2(15.0, 5.0)));
        assert!(!inside(&sq, egui::pos2(-1.0, 5.0)));
    }

    #[test]
    fn brush_reaches_nearby_triangles_only() {
        let m = square();
        // Near the corner shared only by triangle 0's (1,0) vertex.
        assert_eq!(brush(&m, Vec3::new(10.0, 0.0, 0.0), 0.5), vec![0]);
        // Corner 0 belongs to both.
        assert_eq!(brush(&m, Vec3::new(0.0, 0.0, 0.0), 0.5), vec![0, 1]);
        assert!(brush(&m, Vec3::new(50.0, 50.0, 0.0), 1.0).is_empty());
    }
}
