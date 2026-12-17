//! Moving a selected support with the handles on its ends and bends, in
//! the 3-D view: the tip slides over the model (where the support touches
//! it), the base over the plate or onto a model below, and the bends
//! change the contact cone's angle and the foot. Option on an end grabs
//! its bend instead.
//!
//! While the pointer moves only the dragged support is placed and built
//! again, as a preview drawn in its place; the scene changes once, on
//! release, as one undo step. Agents move supports the same way with
//! [`move_support`].

use std::sync::Arc;

use eframe::egui;
use rs_mesh::{Mesh, Vec3};
use rs_scene::ParametricSupport;
use rs_supports::{MIN_JOIN_GAP_MM, SupportBuilder};

use crate::app::App;
use crate::i18n::tr;
use crate::supports::{build_options, ground, ground_owners, obj_key, object_of};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;

/// Screen distance within which a handle is grabbed, points.
pub(crate) const HANDLE_GRAB: f32 = 10.0;

/// How much farther a bend may be than an end it overlaps and still be
/// the one grabbed, points: the ends are what people move, and the tip's
/// bend sits only a few points from the tip when zoomed out.
const ENDS_FIRST: f32 = 6.0;

/// A surface whose normal points up more than this (z of the unit
/// normal) holds nothing up: a tip moved there is shown as a poor spot.
pub(crate) const FACES_UP: f64 = 0.1;

/// How far round the pointer a moved base looks for room, mm.
const BASE_REACH_MM: f64 = 8.0;

/// Farthest a tip slides to the model from where the pointer meets the
/// plane of its surface, mm.
const SLIDE_REACH_MM: f64 = 50.0;

/// Farthest from a model surface a point an agent gives may be, mm.
pub const AGENT_SNAP_MM: f64 = 5.0;

/// A point of a support's skeleton that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportPart {
    /// The contact point, moved over the model.
    Tip,
    /// The bend where the contact cone meets the shaft: the tip's angle.
    TipJoin,
    /// The bend where the shaft meets the base.
    BaseJoin,
    /// The foot, moved over the plate or onto a model below.
    Base,
}

impl SupportPart {
    /// What dragging this handle does, shown beside it under the pointer.
    fn hint(self) -> &'static str {
        match self {
            SupportPart::Tip => "Drag to move where it touches the model. Option+drag: angle",
            SupportPart::Base => "Drag to move the base. Option+drag: height",
            SupportPart::TipJoin => "Drag to change the angle",
            SupportPart::BaseJoin => "Drag to change the foot",
        }
    }
}

/// A support point being dragged with the mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportDrag {
    pub id: String,
    pub part: SupportPart,
}

/// Why the place a support is moved to is poor. It is still allowed: the
/// preview is drawn in the fault colour and the status line says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poor {
    /// The tip is on a surface facing up, which needs no support.
    FacesUp,
    /// The shaft or base runs into the model, or the base off the plate.
    Blocked,
}

impl Poor {
    pub fn text(self) -> &'static str {
        match self {
            Poor::FacesUp => "This surface faces up: a support here holds nothing up",
            Poor::Blocked => "The support would run into the model or leave the plate here",
        }
    }
}

/// The dragged support as it would be placed now, built on its own.
pub struct Preview {
    pub support: ParametricSupport,
    pub mesh: Arc<Mesh>,
    pub poor: Option<Poor>,
}

/// A drag in progress: the handle, and where it has got to.
pub struct Dragging {
    pub handle: SupportDrag,
    pub preview: Option<Preview>,
    /// How a dragged tip follows the pointer, settled on the first move.
    slide: Option<Slide>,
}

/// How a dragged tip follows the pointer. On a surface the camera sees,
/// it goes to the surface under the pointer. On one facing away (an
/// underside seen from above, hidden by the model) it slides along that
/// surface, as if seen through the model. `normal` is the surface it
/// slides on, kept across sharp edges so the tip stops at an edge
/// rather than turning onto the next face.
#[derive(Debug, Clone, Copy)]
struct Slide {
    hidden: bool,
    normal: Vec3,
}

/// Normals closer than this (cosine) are the same surface curving on;
/// farther apart, an edge between two faces.
const SAME_SURFACE: f64 = 0.5;

fn v(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// Where the skeleton of support `s` bends: its tip join and base join
/// (world mm), as the 3-D view builds it.
pub fn bends(app: &App, s: &ParametricSupport) -> (Vec3, Vec3) {
    let axis = rs_supports::support_axis(s, &build_options(app, object_of(s)));
    (axis.tip_join, axis.base_join)
}

/// Which points of `s` can be dragged: braces, which hang between two
/// supports, none; minis only their tip; branches no base or base bend,
/// as they stand where their parent puts them.
pub fn draggable(s: &ParametricSupport) -> Vec<SupportPart> {
    if s.parent_tip_id.is_some() && s.parent_base_id.is_some() {
        return Vec::new();
    }
    let mut out = vec![SupportPart::Tip];
    if s.mini {
        return out;
    }
    out.push(SupportPart::TipJoin);
    if s.parent_base_id.is_none() {
        out.extend([SupportPart::BaseJoin, SupportPart::Base]);
    }
    out
}

/// Support `id` as it is now: the drag's preview of it, else the scene's.
fn current<'a>(app: &'a App, id: &str) -> Option<&'a ParametricSupport> {
    app.supports
        .edit
        .dragging
        .as_ref()
        .and_then(|d| d.preview.as_ref())
        .map(|p| &p.support)
        .filter(|s| s.id == id)
        .or_else(|| app.scene.supports.iter().find(|s| s.id == id))
}

/// With more selected supports than this, only the support under the
/// pointer (or one with an end near it) shows its handles, so a large
/// selection stays readable in its own colour.
pub const MAX_HANDLED: usize = 12;

/// How far in front of a handle the model may be hit and the handle still
/// count as seen, mm: a tip lies on the model's surface.
const SEEN_SLACK_MM: f64 = 0.5;

/// The handles shown, with where they are on screen: every selected
/// support's when at most [`MAX_HANDLED`] are selected, else only those
/// of the support under the pointer or with an end near `pointer`; and
/// only where the model does not hide them, except on the support being
/// dragged.
pub(crate) fn handles(
    app: &mut App,
    rect: egui::Rect,
    pointer: Option<egui::Pos2>,
) -> Vec<(SupportDrag, egui::Pos2)> {
    let Some(camera) = app.viewport.as_ref().map(|vp| vp.camera) else {
        return Vec::new();
    };
    let moving = app
        .supports
        .edit
        .dragging
        .as_ref()
        .and_then(|d| d.preview.as_ref())
        .map(|p| &p.support);
    let dragged = app
        .supports
        .edit
        .dragging
        .as_ref()
        .map(|d| d.handle.id.clone());
    let few = app.supports.edit.selected.len() <= MAX_HANDLED;
    let hovered = app.supports.hovered;
    // Each selected support's handles: (handle, world point, screen point).
    let mut supports: Vec<Vec<(SupportDrag, Vec3, egui::Pos2)>> = Vec::new();
    for (i, s) in app.scene.supports.iter().enumerate() {
        if !app.supports.edit.selected.contains(&s.id) {
            continue;
        }
        let s = moving.filter(|m| m.id == s.id).unwrap_or(s);
        let parts = draggable(s);
        let (tip_join, base_join) = if parts.contains(&SupportPart::TipJoin) {
            bends(app, s)
        } else {
            (Vec3::ZERO, Vec3::ZERO)
        };
        let mut points = Vec::new();
        for part in parts {
            let at = match part {
                SupportPart::Tip => v(s.tip),
                SupportPart::TipJoin => tip_join,
                SupportPart::BaseJoin => base_join,
                SupportPart::Base => v(s.base),
            };
            if let Some(p) = crate::edit::project(&camera, at, rect) {
                let id = s.id.clone();
                points.push((SupportDrag { id, part }, at, p));
            }
        }
        let near = |p: &egui::Pos2| pointer.is_some_and(|q| q.distance(*p) <= HANDLE_GRAB);
        let shown = few
            || hovered == Some(i)
            || dragged.as_deref() == Some(s.id.as_str())
            || points.iter().any(|(_, _, p)| near(p));
        if shown {
            supports.push(points);
        }
    }
    let mut out = Vec::new();
    for (h, at, p) in supports.into_iter().flatten() {
        if dragged.as_deref() == Some(h.id.as_str()) || seen(app, &camera, at) {
            out.push((h, p));
        }
    }
    out
}

/// No model lies in front of world point `p` as the camera sees it.
fn seen(app: &mut App, camera: &crate::viewport::Camera, p: Vec3) -> bool {
    let origin = if camera.ortho {
        let fwd = (camera.target - camera.eye()).normalized();
        p - fwd * (camera.distance * 10.0 + 1000.0)
    } else {
        camera.eye()
    };
    let to = p - origin;
    let far = to.length();
    if far < 1e-9 {
        return true;
    }
    let dir = to * (1.0 / far);
    app.pick(origin, dir)
        .is_none_or(|(_, hit, _)| (hit - origin).length() >= far - SEEN_SLACK_MM)
}

/// The handle of a selected support under screen point `p`, if any. An
/// end wins over a bend that overlaps it; with `bend` (Option held) an
/// end gives its bend instead, to change the angle.
pub fn handle_at(
    app: &mut App,
    p: egui::Pos2,
    rect: egui::Rect,
    bend: bool,
) -> Option<SupportDrag> {
    let is_bend = |h: &SupportDrag| matches!(h.part, SupportPart::TipJoin | SupportPart::BaseJoin);
    let mut near = handles(app, rect, Some(p))
        .into_iter()
        .map(|(h, q)| (h, q.distance(p)))
        .filter(|(_, d)| *d <= HANDLE_GRAB)
        .map(|(h, d)| {
            let rank = if is_bend(&h) && !bend {
                d + ENDS_FIRST
            } else {
                d
            };
            (h, rank)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)?;
    if bend {
        let s = current(app, &near.id)?;
        let to = match near.part {
            SupportPart::Tip => SupportPart::TipJoin,
            SupportPart::Base => SupportPart::BaseJoin,
            other => other,
        };
        if draggable(s).contains(&to) {
            near.part = to;
        }
    }
    Some(near)
}

/// Start dragging handle `h`; the status line says what it does.
pub fn start(app: &mut App, h: SupportDrag) {
    app.message = Some((tr(h.part.hint()).to_string(), false));
    app.supports.edit.dragging = Some(Dragging {
        handle: h,
        preview: None,
        slide: None,
    });
}

/// Follow the pointer ray `o + t·dir` with the dragged handle: work out
/// where the support goes and build only it, as the preview.
pub fn drag_to(app: &mut App, o: Vec3, dir: Vec3) {
    let Some((h, slide)) = app
        .supports
        .edit
        .dragging
        .as_ref()
        .map(|d| (d.handle.clone(), d.slide))
    else {
        return;
    };
    let Some(cur) = current(app, &h.id).cloned() else {
        return;
    };
    let moved = match h.part {
        SupportPart::Tip => {
            let slide = slide.unwrap_or_else(|| slide_of(app, &cur, dir));
            let target = tip_target(app, slide, &cur, o, dir);
            if let (Some((_, _, _, next)), Some(d)) = (target, &mut app.supports.edit.dragging) {
                d.slide = Some(next);
            }
            target.map(|(id, p, n, _)| moved_tip(app, &cur, id, p, n))
        }
        SupportPart::Base => base_target(app, &cur, o, dir).map(|at| moved_base(app, &cur, at)),
        SupportPart::TipJoin | SupportPart::BaseJoin => {
            bent(app, &cur, h.part, o, dir).map(|s| (s, None))
        }
    };
    let Some((support, poor)) = moved else { return };
    if support == cur {
        return;
    }
    let mesh = preview_mesh(app, &support);
    app.message = Some(match poor {
        Some(p) => (tr(p.text()).to_string(), true),
        None => (tr(h.part.hint()).to_string(), false),
    });
    if let Some(d) = &mut app.supports.edit.dragging {
        d.preview = Some(Preview {
            support,
            mesh,
            poor,
        });
    }
}

/// The drag ended: put the support where its preview is, as one undo step.
pub fn finish(app: &mut App) {
    let Some(d) = app.supports.edit.dragging.take() else {
        return;
    };
    if let Some(p) = d.preview {
        commit(app, p.support, p.poor);
    }
}

/// The dragged support's preview to draw in its place: its index in
/// `scene.supports`, mesh, and whether the place is poor.
pub fn preview(app: &App) -> Option<(usize, Arc<Mesh>, bool)> {
    let p = app.supports.edit.dragging.as_ref()?.preview.as_ref()?;
    let i = app
        .scene
        .supports
        .iter()
        .position(|s| s.id == p.support.id)?;
    Some((i, p.mesh.clone(), p.poor.is_some()))
}

/// Replace the support with the same id by `s` as one undo step; says
/// whether anything changed.
fn commit(app: &mut App, mut s: ParametricSupport, poor: Option<Poor>) -> bool {
    let Some(i) = app.scene.supports.iter().position(|x| x.id == s.id) else {
        return false;
    };
    crate::supports::mark_cavity(app, std::slice::from_mut(&mut s));
    if app.scene.supports[i] == s {
        return false;
    }
    app.checkpoint();
    app.scene.supports[i] = s;
    app.changed();
    app.message = Some(match poor {
        Some(p) => (tr(p.text()).to_string(), true),
        None => (tr("Moved the support").to_string(), false),
    });
    true
}

/// The model under the triangle `t` of [`ground`]'s mesh.
fn owner_of(owners: &[(usize, u64)], t: u32) -> Option<u64> {
    owners
        .iter()
        .find(|(end, _)| (t as usize) < *end)
        .map(|(_, id)| *id)
}

/// How the tip of `cur` follows a pointer looking along `dir`: the
/// surface under the tip, and whether it faces away from the camera.
fn slide_of(app: &mut App, cur: &ParametricSupport, dir: Vec3) -> Slide {
    let (mesh, bvh) = ground(app);
    let normal = bvh
        .closest_point(v(cur.tip), 1.0)
        .map_or(-Vec3::Z, |c| mesh.face_normal(c.triangle as usize));
    Slide {
        hidden: normal.dot(dir) >= 0.0,
        normal,
    }
}

/// Where on the models the dragged tip goes for the pointer ray
/// `o + t·dir`: (model, point, surface normal, how it slides on). See
/// [`Slide`]: on a seen surface, the surface under the pointer; on a
/// hidden one, or with no model under the pointer, the pointer is taken
/// to the plane of the surface at the tip, then to the nearest point of
/// the models.
fn tip_target(
    app: &mut App,
    slide: Slide,
    cur: &ParametricSupport,
    o: Vec3,
    dir: Vec3,
) -> Option<(u64, Vec3, Vec3, Slide)> {
    let (mesh, bvh) = ground(app);
    let owners = ground_owners(app);
    let len = dir.length();
    if len < 1e-12 {
        return None;
    }
    if !slide.hidden {
        let hit = app
            .visible_spans(o, dir)
            .into_iter()
            .find_map(|(t0, t1)| bvh.ray_cast(o + dir * t0, dir, t1 - t0));
        if let Some(h) = hit {
            let n = mesh.face_normal(h.triangle as usize);
            let id = owner_of(&owners, h.triangle)?;
            return Some((id, h.point, n, Slide { normal: n, ..slide }));
        }
    }
    // The pointer on the tip's surface plane, unless that is seen almost
    // edge-on; then the point of the ray nearest the tip.
    let (tip, plane) = (v(cur.tip), slide.normal);
    let facing = plane.dot(dir);
    let on_plane = (facing.abs() > 0.2 * len)
        .then(|| (tip - o).dot(plane) / facing)
        .filter(|t| *t > 0.0)
        .map(|t| o + dir * t);
    let p = on_plane.unwrap_or_else(|| o + dir * ((tip - o).dot(dir) / (len * len)));
    let c = bvh.closest_point(p, SLIDE_REACH_MM)?;
    let id = owner_of(&owners, c.triangle)?;
    // Past an edge the nearest point is on the edge, and may belong to
    // the next face: the tip keeps the surface it slides on.
    let n = mesh.face_normal(c.triangle as usize);
    let n = if n.dot(plane) > SAME_SURFACE {
        n
    } else {
        plane
    };
    Some((id, c.point, n, Slide { normal: n, ..slide }))
}

/// `cur` with its tip at `p` on model `object` (surface normal `n`), as
/// a dragged tip moves: the base stays where it is
/// (on the plate, the model or its parent), the tip leans along the
/// surface but at most 60° from straight down, and a plate join taller
/// than the new tip join is cut to it. Where that shaft would run into
/// the model, the support is placed afresh from the new tip by the click
/// rules instead; if that
/// finds no room either, it stays as dragged and is marked poor.
fn moved_tip(
    app: &mut App,
    cur: &ParametricSupport,
    object: u64,
    p: Vec3,
    n: Vec3,
) -> (ParametricSupport, Option<Poor>) {
    let (_, bvh) = ground(app);
    let settings = cur
        .settings
        .clone()
        .unwrap_or_else(|| app.supports.settings.clone());
    let key = Some(obj_key(object));
    let cfg = rs_supports::RouteConfig::default();
    let lean = rs_supports::lean_limited(n.normalized(), cfg.max_tip_angle);
    let mut kept = ParametricSupport {
        object_id_tip: key.clone(),
        tip: arr(p),
        tip_normal: arr(lean),
        parent_tip_id: None,
        straight: false,
        vertical: false,
        auto: false,
        ..cur.clone()
    };
    let options = build_options(app, Some(object));
    // On the plate, the base join is no taller than the tip join is high.
    if !kept.base_on_model && kept.parent_base_id.is_none() {
        let join = rs_supports::support_axis(&kept, &options).tip_join;
        if let Some(b) = settings.base.as_ref()
            && join.z < b.join_length
        {
            let mut cut = settings.clone();
            if let Some(b) = cut.base.as_mut() {
                b.join_length = join.z.max(0.0);
            }
            kept.settings = Some(cut);
        }
    }
    let poor = (n.z > FACES_UP).then_some(Poor::FacesUp);
    if rs_supports::support_fits(&kept, &bvh, None) {
        return (kept, poor);
    }
    match crate::supports::route(app, object, arr(p), arr(n), settings) {
        Ok(r) => (
            ParametricSupport {
                id: cur.id.clone(),
                kind: cur.kind,
                extra: cur.extra.clone(),
                in_fill: cur.in_fill,
                ..r.support
            },
            poor,
        ),
        Err(_) => (kept, poor.or(Some(Poor::Blocked))),
    }
}

/// Where a dragged base goes.
#[derive(Debug, Clone, Copy)]
enum BaseSpot {
    /// On the plate at (x, y).
    Plate([f64; 2]),
    /// On model `id` at a point with this surface normal.
    Model(u64, Vec3, Vec3),
}

/// Where the base of `cur` goes for the pointer ray `o + t·dir`: onto the
/// model surface under the pointer if it faces up and is below the tip's
/// bend, else onto the plate under the pointer.
fn base_target(app: &mut App, cur: &ParametricSupport, o: Vec3, dir: Vec3) -> Option<BaseSpot> {
    let (mesh, bvh) = ground(app);
    let owners = ground_owners(app);
    let (tip_join, _) = bends(app, cur);
    let hit = app
        .visible_spans(o, dir)
        .into_iter()
        .find_map(|(t0, t1)| bvh.ray_cast(o + dir * t0, dir, t1 - t0));
    if let Some(h) = hit {
        let n = mesh.face_normal(h.triangle as usize);
        if n.z > FACES_UP
            && h.point.z < tip_join.z - MIN_JOIN_GAP_MM
            && let Some(id) = owner_of(&owners, h.triangle)
        {
            return Some(BaseSpot::Model(id, h.point, n));
        }
    }
    if dir.z.abs() < 1e-9 {
        return None;
    }
    let t = -o.z / dir.z;
    (t > 0.0).then_some(BaseSpot::Plate([o.x + dir.x * t, o.y + dir.y * t]))
}

/// `cur` with its base moved to `spot`, its tip kept. On the plate it
/// takes the nearest place with room for its shaft and base; on a model,
/// a shaft that runs into the model is marked poor.
fn moved_base(
    app: &mut App,
    cur: &ParametricSupport,
    spot: BaseSpot,
) -> (ParametricSupport, Option<Poor>) {
    let (_, bvh) = ground(app);
    let moved = ParametricSupport {
        vertical: false,
        straight: false,
        auto: false,
        ..cur.clone()
    };
    match spot {
        BaseSpot::Plate(at) => {
            let mut s = ParametricSupport {
                base: [at[0], at[1], 0.0],
                base_normal: [0.0, 0.0, 1.0],
                base_on_model: false,
                object_id_base: cur.object_id_tip.clone(),
                ..moved
            };
            let plate = crate::supports::auto_options(app).plate_mm;
            match rs_supports::nearest_base_with_room(&s, &bvh, at, plate, BASE_REACH_MM) {
                Some([x, y]) => {
                    s.base = [x, y, 0.0];
                    (s, None)
                }
                None => (s, Some(Poor::Blocked)),
            }
        }
        BaseSpot::Model(id, p, n) => {
            let s = ParametricSupport {
                base: arr(p),
                base_normal: arr(n),
                base_on_model: true,
                object_id_base: Some(obj_key(id)),
                ..moved
            };
            let poor = (!rs_supports::support_fits(&s, &bvh, None)).then_some(Poor::Blocked);
            (s, poor)
        }
    }
}

/// `cur` bent at a join toward the pointer ray `o + t·dir`: the tip bend
/// to the point of the ray nearest it, the base bend up or down its
/// vertical line (on the plate) or toward the ray's nearest point (on a
/// model).
fn bent(
    app: &App,
    cur: &ParametricSupport,
    part: SupportPart,
    o: Vec3,
    dir: Vec3,
) -> Option<ParametricSupport> {
    let options = build_options(app, object_of(cur));
    let (tip_join, base_join) = bends(app, cur);
    let along = dir.dot(dir);
    if along < 1e-12 {
        return None;
    }
    // The point of the ray nearest `p`.
    let nearest = |p: Vec3| o + dir * ((p - o).dot(dir) / along);
    if part == SupportPart::TipJoin {
        return rs_supports::move_tip_join(cur, nearest(tip_join), &options);
    }
    if cur.base_on_model {
        return rs_supports::move_base_join(cur, nearest(base_join), &options);
    }
    // The height on the base's vertical line nearest the ray.
    let (w, dz) = (base_join - o, dir.z);
    let flat = along - dz * dz;
    if flat < 1e-9 {
        return None;
    }
    let z = base_join.z + (dz * w.dot(dir) - along * w.z) / flat;
    rs_supports::move_base_join(cur, Vec3::new(base_join.x, base_join.y, z), &options)
}

/// Mesh of `s` alone (with the supports it hangs from, which it needs to
/// be built), for the preview.
fn preview_mesh(app: &App, s: &ParametricSupport) -> Arc<Mesh> {
    let mut group = vec![s.clone()];
    for id in [&s.parent_tip_id, &s.parent_base_id].into_iter().flatten() {
        if let Some(p) = app.scene.supports.iter().find(|p| &p.id == id) {
            group.push(p.clone());
        }
    }
    let options = build_options(app, object_of(s));
    Arc::new(SupportBuilder::new(&group, &options).support_mesh(0))
}

/// Why [`move_support`] could not move a support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveError {
    /// No support has that id.
    NoSupport,
    /// A brace hangs between two supports; its ends stay on them.
    Brace,
    /// A mini, branch or brace stands where it is put: no base to move.
    NoBase,
    /// No model surface within [`AGENT_SNAP_MM`] of the point given for
    /// the tip (`true`) or the base.
    NoSurface { tip: bool },
}

/// Move support `id` as dragging its ends does, for agents: `tip` to the
/// nearest point of a model (within [`AGENT_SNAP_MM`]), placed there
/// again; `base` to (x, y) on the plate (`z` at or below the plate), or to
/// the model surface nearest (x, y, z). One undo step. Gives the support
/// as moved and why its place is poor, if it is.
pub fn move_support(
    app: &mut App,
    id: &str,
    tip: Option<[f64; 3]>,
    base: Option<[f64; 3]>,
) -> Result<(ParametricSupport, Option<Poor>), MoveError> {
    let Some(mut s) = app.scene.supports.iter().find(|s| s.id == id).cloned() else {
        return Err(MoveError::NoSupport);
    };
    let mut poor = None;
    if let Some(t) = tip {
        if !draggable(&s).contains(&SupportPart::Tip) {
            return Err(MoveError::Brace);
        }
        let (object, p, n) =
            nearest_surface(app, v(t)).ok_or(MoveError::NoSurface { tip: true })?;
        (s, poor) = moved_tip(app, &s, object, p, n);
    }
    if let Some([x, y, z]) = base {
        if !draggable(&s).contains(&SupportPart::Base) {
            return Err(MoveError::NoBase);
        }
        let spot = if z <= 1e-3 {
            BaseSpot::Plate([x, y])
        } else {
            let (object, p, n) = nearest_surface(app, Vec3::new(x, y, z))
                .ok_or(MoveError::NoSurface { tip: false })?;
            BaseSpot::Model(object, p, n)
        };
        let (moved, p) = moved_base(app, &s, spot);
        s = moved;
        poor = poor.or(p);
    }
    commit(app, s.clone(), poor);
    let s = app
        .scene
        .supports
        .iter()
        .find(|x| x.id == id)
        .cloned()
        .unwrap_or(s);
    Ok((s, poor))
}

/// The model surface point nearest `p` within [`AGENT_SNAP_MM`]: (model,
/// point, normal).
fn nearest_surface(app: &mut App, p: Vec3) -> Option<(u64, Vec3, Vec3)> {
    let (mesh, bvh) = ground(app);
    let owners = ground_owners(app);
    let c = bvh.closest_point(p, AGENT_SNAP_MM)?;
    let id = owner_of(&owners, c.triangle)?;
    Some((id, c.point, mesh.face_normal(c.triangle as usize)))
}

/// What the select tool says over the 3-D view on the Prepare step while
/// a support is selected.
pub fn view_hint(app: &App) -> Option<&'static str> {
    let any = app.supports.edit.selected.iter().any(|id| {
        app.scene
            .supports
            .iter()
            .any(|s| &s.id == id && !draggable(s).is_empty())
    });
    any.then_some(
        "Drag a support's ends to move them: the tip over the model, the base over the plate. \
         Option+drag changes the angle",
    )
}

/// Handles on the tips, bends and bases of the selected supports: the
/// ends filled, the bends as rings; the one under the pointer larger,
/// with what dragging it does beside it. While a drag puts the support
/// somewhere poor, its handle is ringed in the fault colour and the
/// reason shows beside it.
pub fn draw_handles(app: &mut App, painter: &egui::Painter, rect: egui::Rect) {
    if !app.picks_supports() {
        return;
    }
    let (pointer, option) = painter
        .ctx()
        .input(|i| (i.pointer.hover_pos(), i.modifiers.alt));
    let pointer = pointer.filter(|p| rect.contains(*p));
    let hovered = match &app.supports.edit.dragging {
        Some(d) => Some(d.handle.clone()),
        None => pointer.and_then(|p| handle_at(app, p, rect, option)),
    };
    let all = handles(app, rect, pointer);
    let live = app.supports.edit.dragging.as_ref();
    let poor = live.and_then(|d| d.preview.as_ref()).and_then(|p| p.poor);
    // The dragged support's skeleton over everything, so it shows where
    // it runs even behind the model.
    if let Some(d) = live {
        let order = [
            SupportPart::Tip,
            SupportPart::TipJoin,
            SupportPart::BaseJoin,
            SupportPart::Base,
        ];
        let line: Vec<egui::Pos2> = order
            .iter()
            .filter_map(|part| {
                all.iter()
                    .find(|(h, _)| h.id == d.handle.id && h.part == *part)
                    .map(|(_, p)| *p)
            })
            .collect();
        let color = if poor.is_some() {
            color::error()
        } else {
            color::HANDLE
        };
        painter.add(egui::Shape::line(line, egui::Stroke::new(1.5, color)));
    }
    let mut label = None;
    for (h, p) in all {
        let lit = hovered.as_ref() == Some(&h);
        let bend = matches!(h.part, SupportPart::TipJoin | SupportPart::BaseJoin);
        let r = if lit { 5.5 } else { 4.0 };
        let ring = if lit && poor.is_some() {
            color::error()
        } else {
            color::HANDLE_RING
        };
        if bend {
            painter.circle_filled(p, r, color::HANDLE_RING);
            painter.circle_stroke(p, r, egui::Stroke::new(2.0, color::HANDLE));
        } else {
            painter.circle_filled(p, r, color::HANDLE);
            painter.circle_stroke(p, r + 2.0, egui::Stroke::new(1.5, ring));
        }
        if lit {
            label = Some((p, h.part));
        }
    }
    let Some((at, part)) = label else { return };
    let (text, color) = match poor {
        Some(p) => (tr(p.text()), color::error()),
        None if live.is_some() => return,
        None => (tr(part.hint()), color::overlay_text()),
    };
    let galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(13.0), color);
    let size = galley.size() + egui::Vec2::splat(6.0);
    let inner = rect.shrink(4.0);
    let min =
        (at + egui::vec2(12.0, -size.y / 2.0)).clamp(inner.min, (inner.max - size).max(inner.min));
    let r = egui::Rect::from_min_size(min, size);
    painter.rect_filled(r, radius::BADGE, color::overlay_back());
    painter.galley(r.min + egui::Vec2::splat(3.0), galley, color);
}
