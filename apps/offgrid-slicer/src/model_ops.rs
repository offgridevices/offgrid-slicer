//! Operations that change a model's geometry for good: cutting it with a
//! plane, splitting it into its separate parts, exporting models as mesh
//! files, and finding suction cups (pockets that seal against the film and
//! pull on the print as it peels).

use std::sync::Arc;

use eframe::egui;
use rs_hollow::{SuctionCup, SuctionSettings};
use rs_mesh::{Bvh, CutKeep, Mat4, Mesh, Plane, Vec3};
use rs_scene::ObjectKind;
use serde::{Deserialize, Serialize};

use crate::app::{App, Placement};
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Checkbox, Text};

/// Shape of the alignment pegs a cut adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PegShape {
    Square,
    Round,
}

/// Cut plane settings for the selected model.
pub struct CutUi {
    /// Plane normal axis before tilting: 0 = X, 1 = Y, 2 = Z.
    pub axis: usize,
    /// Tilt of the plane, degrees, about the next two axes in turn (for a
    /// Z cut: about X, then about Y).
    pub tilt_deg: [f64; 2],
    /// Plane position along its normal, as a fraction of the model's
    /// extent that way (so it stays on the model when the model moves).
    pub at: f64,
    /// Draw the plane in the 3-D view.
    pub preview: bool,
    /// Add a peg to one part and a matching socket to the other on each
    /// piece of the cut face, so the parts line up when glued.
    pub pegs: bool,
    pub peg_shape: PegShape,
    /// Peg width, mm.
    pub peg_mm: f64,
    /// How far a peg stands out of its cut face, mm.
    pub peg_len_mm: f64,
    /// Bevel around the peg's tip so it finds its socket, mm.
    pub peg_chamfer_mm: f64,
    /// Room around the peg in its socket, per side, mm.
    pub peg_gap_mm: f64,
    /// Pegs on the second part (above the plane) and sockets in the first.
    pub pegs_swapped: bool,
}

/// Suction cups and drain holes that miss their hollow, found for one
/// scene version.
pub struct DrainCheck {
    /// The check's key: the scene version and what was checked with it.
    version: u64,
    /// The scene version it was for.
    version_of_scene: u64,
    pub cups: Vec<(u64, SuctionCup)>,
    /// Drain holes of hollowed models that do not open the hollow inside:
    /// hole, its model, where it goes.
    pub holes: Vec<(u64, u64, rs_hollow::HoleReach)>,
    pub failures: Vec<String>,
    /// Models whose inside the slicer leaves unlit in closed cells (grid
    /// or diagonal inside walls): resin stays trapped whatever drain holes
    /// they have.
    pub walled_in: Vec<u64>,
}

#[derive(Default)]
pub struct ModelOpsUi {
    pub cut: CutUi,
    pub suction: Option<DrainCheck>,
    suction_job: Option<Job<DrainCheck>>,
    /// Scene version the running or finished check is for.
    suction_for: Option<u64>,
    /// Scene version and when it was first seen, to wait for edits to settle.
    settle: Option<(u64, std::time::Instant)>,
    repair_job: Option<Job<RepairDone>>,
    /// Model and what the last check or repair found.
    pub repair_note: Option<(u64, String, bool)>,
}

/// A finished check-and-repair of one model's mesh.
struct RepairDone {
    id: u64,
    /// The mesh that was repaired, to tell whether the model changed since.
    from: Arc<Mesh>,
    mesh: Mesh,
    report: rs_mesh::repair::RepairReport,
}

impl CutUi {
    /// The plane's normal: the chosen axis, tilted.
    pub fn normal(&self) -> Vec3 {
        let e = |k: usize| {
            let mut v = [0.0; 3];
            v[k % 3] = 1.0;
            Vec3::new(v[0], v[1], v[2])
        };
        let (a, u, v) = (e(self.axis), e(self.axis + 1), e(self.axis + 2));
        let r = Mat4::rotation(v, self.tilt_deg[1].to_radians())
            * Mat4::rotation(u, self.tilt_deg[0].to_radians());
        r.transform_vector(a).normalized()
    }
}

impl Default for CutUi {
    fn default() -> Self {
        Self {
            axis: 2,
            tilt_deg: [0.0; 2],
            at: 0.5,
            preview: false,
            pegs: false,
            peg_shape: PegShape::Square,
            peg_mm: 3.0,
            peg_len_mm: 3.0,
            peg_chamfer_mm: 0.2,
            peg_gap_mm: 0.2,
            pegs_swapped: false,
        }
    }
}

// ----- helpers -----------------------------------------------------------------------

/// The printed solid of a model in world coordinates: its surface plus
/// the cavity surface if it is hollowed.
fn world_solid(app: &App, id: u64) -> Option<Mesh> {
    let o = app.scene.object(id)?;
    let mut m = o.world_mesh();
    if let Some(inner) = &o.hollow_inner {
        m.append(&inner.transformed(&o.transform));
    }
    Some(m)
}

/// Placement that leaves `world` where it is (no turn, scale 1).
fn placement_in_place(world: &Mesh) -> Placement {
    let b = world.bounds();
    let c = b.center();
    Placement {
        center: [c.x, c.y, c.z],
        pos: [c.x, c.y, b.min.z],
        rot: [0.0; 3],
        scale: [1.0; 3],
    }
}

/// Attach `hole` (world coordinates) to model `parent` as a hole object
/// that moves with it; its id.
pub fn attach_hole(app: &mut App, parent: u64, name: &str, hole: &Mesh) -> Option<u64> {
    let t = app.scene.object(parent)?.transform;
    let inv = t.inverse_affine()?;
    let id = app
        .scene
        .add_object(name, ObjectKind::Hole, Arc::new(hole.transformed(&inv)), t);
    app.scene.attached.insert(id, parent);
    Some(id)
}

/// Make the selected models holes, cut out of every model they overlap
/// when slicing (`hole`), or the selected holes models again. A model's
/// supports, drain holes and hollowing go with it becoming a hole. Drain
/// holes attached to a model are not changed.
pub fn set_hole(app: &mut App, hole: bool) {
    let (from, to) = if hole {
        (ObjectKind::Model, ObjectKind::Hole)
    } else {
        (ObjectKind::Hole, ObjectKind::Model)
    };
    let ids: Vec<u64> = app
        .selection()
        .into_iter()
        .filter(|id| !app.scene.attached.contains_key(id))
        .filter(|id| app.scene.object(*id).is_some_and(|o| o.kind == from))
        .collect();
    if ids.is_empty() {
        return;
    }
    app.checkpoint();
    for id in ids {
        if hole {
            crate::supports::forget(app, id);
            for child in app.children_of(id) {
                app.remove_with_children(child);
            }
        }
        if let Some(o) = app.scene.object_mut(id) {
            o.kind = to;
            if hole {
                o.hollow_inner = None;
                o.hollow_recipe = None;
            }
        }
    }
    app.changed();
}

/// Replace model `id` by `parts` (world meshes). Its drain holes go to the
/// part their centre lies in; its supports are dropped. Returns the new ids.
fn replace_with_parts(app: &mut App, id: u64, parts: Vec<(String, Mesh)>) -> Vec<u64> {
    // Drain holes in world coordinates, to hand to the new parts.
    let holes: Vec<(String, Mesh)> = app
        .children_of(id)
        .into_iter()
        .filter_map(|h| app.scene.object(h))
        .filter(|h| h.kind == ObjectKind::Hole)
        .map(|h| (h.name.clone(), h.world_mesh()))
        .collect();
    crate::supports::forget(app, id);
    app.remove_with_children(id);
    let mut ids = Vec::new();
    let mut bounds = Vec::new();
    for (name, mesh) in parts {
        let b = mesh.bounds();
        let p = placement_in_place(&mesh);
        let name = app.unique_name(&name);
        let new = app.add_mesh(&name, mesh, Some(p));
        ids.push(new);
        bounds.push(b);
    }
    for (name, hole) in holes {
        let c = hole.bounds().center();
        let Some(k) = bounds
            .iter()
            .position(|b| (0..3).all(|a| c[a] >= b.min[a] - 1.0 && c[a] <= b.max[a] + 1.0))
        else {
            continue;
        };
        attach_hole(app, ids[k], &name, &hole);
    }
    app.clear_selection();
    for &n in &ids {
        app.click_select(n, true);
    }
    app.changed();
    ids
}

/// Merge the selected models into one, where they stand. Their drain
/// holes and supports move to the new model; rafts are dropped (make one
/// for the group).
pub fn group_selected(app: &mut App) {
    let ids: Vec<u64> = app
        .selection()
        .into_iter()
        .filter(|id| {
            app.placements.contains_key(id)
                && app
                    .scene
                    .object(*id)
                    .is_some_and(|o| o.kind == ObjectKind::Model)
        })
        .collect();
    if ids.len() < 2 {
        app.message = Some((
            crate::i18n::tr("Select two or more models to group them").to_string(),
            true,
        ));
        return;
    }
    app.checkpoint();
    let keys: Vec<String> = ids.iter().map(|&id| crate::supports::obj_key(id)).collect();
    let supports: Vec<_> = app
        .scene
        .supports
        .iter()
        .filter(|s| s.object_id_tip.as_ref().is_some_and(|k| keys.contains(k)))
        .cloned()
        .collect();
    let mut merged = Mesh::default();
    let mut holes = Vec::new();
    for &id in &ids {
        if let Some(m) = world_solid(app, id) {
            merged.append(&m);
        }
        holes.extend(
            app.children_of(id)
                .into_iter()
                .filter_map(|h| app.scene.object(h))
                .filter(|h| h.kind == ObjectKind::Hole)
                .map(|h| (h.name.clone(), h.world_mesh())),
        );
    }
    let name = app
        .scene
        .object(ids[0])
        .map_or_else(|| "group".to_string(), |o| format!("{} group", o.name));
    for &id in &ids {
        crate::supports::forget(app, id);
        app.remove_with_children(id);
    }
    let p = placement_in_place(&merged);
    let name = app.unique_name(&name);
    let new = app.add_mesh(&name, merged, Some(p));
    for (hole_name, hole) in holes {
        attach_hole(app, new, &hole_name, &hole);
    }
    // Supports are kept in plate coordinates; the group stays in place.
    crate::supports::paste(app, &supports, new, &Mat4::IDENTITY, &Mat4::IDENTITY);
    app.clear_selection();
    app.click_select(new, true);
    app.changed();
    app.message = Some((
        crate::i18n::trf("Grouped {} models into {}", &[&ids.len(), &name]),
        false,
    ));
}

// ----- plugs ---------------------------------------------------------------------------

/// Ids of model `id`'s drain holes (not its other hole shapes, such as
/// peg sockets).
pub fn drain_hole_ids(app: &App, id: u64) -> Vec<u64> {
    app.children_of(id)
        .into_iter()
        .filter(|h| {
            app.scene.object(*h).is_some_and(|o| {
                o.kind == ObjectKind::Hole && rs_hollow::hole_axis(&o.world_mesh()).is_some()
            })
        })
        .collect()
}

/// Drain holes of model `id`, in world coordinates.
pub fn drain_holes(app: &App, id: u64) -> Vec<Mesh> {
    app.children_of(id)
        .into_iter()
        .filter_map(|h| app.scene.object(h))
        .filter(|h| h.kind == ObjectKind::Hole)
        .map(|h| h.world_mesh())
        .filter(|m| rs_hollow::hole_axis(m).is_some())
        .collect()
}

/// A plug for each drain hole of model `id`, as new models in a row beside
/// it, to close the holes after the print is drained and cured.
pub fn make_plugs(app: &mut App, id: u64) {
    let Some(world) = world_solid(app, id) else {
        return;
    };
    let bvh = Bvh::build(&world);
    let plugs: Vec<Mesh> = drain_holes(app, id)
        .iter()
        .filter_map(|h| rs_hollow::hole_plug(&bvh, h, app.settings.prefs.plug_gap_mm))
        .collect();
    if plugs.is_empty() {
        app.message = Some((
            crate::i18n::tr("This model has no drain holes to make plugs for").to_string(),
            true,
        ));
        return;
    }
    let b = world.bounds();
    app.checkpoint();
    let keep = app.selected;
    let mut x = b.max.x + 5.0;
    let n = plugs.len();
    for (k, plug) in plugs.into_iter().enumerate() {
        let r = plug.bounds().max.x;
        let placed = plug.transformed(&Mat4::translation(Vec3::new(x + r, b.min.y + r, 0.0)));
        x += 2.0 * r + 3.0;
        let p = placement_in_place(&placed);
        let name = app.unique_name(&format!("Plug {}", k + 1));
        app.add_mesh(&name, placed, Some(p));
    }
    app.selected = keep;
    app.changed();
    app.message = Some((
        crate::i18n::trf(
            "Made {} plug(s) beside the model, {} mm narrower than the holes: glue them in after draining",
            &[&n, &format!("{:.2}", 2.0 * app.settings.prefs.plug_gap_mm)],
        ),
        false,
    ));
}

/// Cut the drain holes of model `id` into the model itself, for good
/// ("bake holes"): its mesh becomes the cut solid, with
/// its cavity if it was hollowed, and those holes go. Holes of shapes
/// that cannot be cut this way stay, and are cut when slicing. One undo
/// step.
pub fn bake_holes(app: &mut App, id: u64) {
    let (Some(mut world), Some(o)) = (world_solid(app, id), app.scene.object(id)) else {
        return;
    };
    let name = o.name.clone();
    let Some(back) = o.transform.inverse_affine() else {
        return;
    };
    let holes: Vec<(u64, Mesh)> = app
        .children_of(id)
        .into_iter()
        .filter_map(|h| app.scene.object(h))
        .filter(|h| h.kind == ObjectKind::Hole)
        .map(|h| (h.id, h.world_mesh()))
        .filter(|(_, m)| rs_mesh::convex_planes(m).is_some())
        .collect();
    if holes.is_empty() {
        app.message = Some((
            crate::i18n::tr("This model has no drain holes to cut in").to_string(),
            true,
        ));
        return;
    }
    for (_, hole) in &holes {
        match rs_mesh::subtract_convex(&world, hole) {
            Ok(m) => world = m,
            Err(e) => {
                app.message = Some((
                    crate::i18n::trf("could not cut a drain hole into {}: {}", &[&name, &e]),
                    true,
                ));
                return;
            }
        }
    }
    app.checkpoint();
    if let Some(o) = app.scene.object_mut(id) {
        o.mesh = Arc::new(world.transformed(&back));
        o.hollow_inner = None;
        o.hollow_recipe = None;
    }
    crate::supports::reshaped(app, id);
    for (h, _) in &holes {
        app.remove_with_children(*h);
    }
    app.changed();
    app.message = Some((
        crate::i18n::trf(
            "Cut {} drain hole(s) into {} for good",
            &[&holes.len(), &name],
        ),
        false,
    ));
}

// ----- cut -----------------------------------------------------------------------------

/// The cut plane for model `id` with the current settings, and where it
/// crosses the cut axis through the model's centre: now, and at its two
/// ends (`[lo, hi]`, mm along that axis; for a level plane, its height).
fn cut_plane(app: &App, id: u64) -> Option<(Plane, f64, [f64; 2])> {
    let b = app.scene.object(id)?.world_bounds();
    let c = &app.model_ops.cut;
    let n = c.normal();
    let (centre, size) = (b.center(), b.size());
    let half = (n.x.abs() * size.x + n.y.abs() * size.y + n.z.abs() * size.z) / 2.0;
    let offset = half * (2.0 * c.at - 1.0);
    // Tilts stop at 80°, so the plane always crosses the axis.
    let on_axis = |d: f64| centre[c.axis] + d / n[c.axis].max(1e-6);
    Some((
        Plane::new(centre + n * offset, n),
        on_axis(offset),
        [on_axis(-half), on_axis(half)],
    ))
}

/// A frame on `plane`: local x and y lie in it, z along its normal, the
/// origin at its point.
fn plane_frame(plane: &Plane) -> Mat4 {
    let n = plane.normal.normalized();
    let u = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = (u - n * u.dot(n)).normalized();
    let v = n.cross(u);
    let p = plane.point;
    Mat4([
        [u.x, v.x, n.x, p.x],
        [u.y, v.y, n.y, p.y],
        [u.z, v.z, n.z, p.z],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

fn cut(app: &mut App, id: u64) {
    let (Some(world), Some((plane, ..))) = (world_solid(app, id), cut_plane(app, id)) else {
        return;
    };
    let r = match rs_mesh::planar_cut(&world, &plane, CutKeep::Both) {
        Ok(r) => r,
        Err(e) => {
            app.message = Some((
                crate::i18n::trf("Could not cut: {}", &[&format!("{:?}", e)]),
                true,
            ));
            return;
        }
    };
    if r.above.triangles.is_empty() || r.below.triangles.is_empty() {
        app.message = Some((
            crate::i18n::tr("The cut plane does not cross the model").to_string(),
            true,
        ));
        return;
    }
    let name = app
        .scene
        .object(id)
        .map_or_else(|| "part".to_string(), |o| o.name.clone());
    let key = id.to_string();
    let had_supports = app
        .scene
        .supports
        .iter()
        .any(|s| s.object_id_tip.as_deref() == Some(&key));
    app.checkpoint();
    let (lo, hi) = match app.model_ops.cut.axis {
        2 => ("bottom", "top"),
        _ => ("A", "B"),
    };
    let (mut below, mut above) = (r.below, r.above);
    let (pegs, sockets, too_small) = if app.model_ops.cut.pegs {
        pegs_and_sockets(&below, &plane, &app.model_ops.cut)
    } else {
        (Vec::new(), Vec::new(), 0)
    };
    let swapped = app.model_ops.cut.pegs_swapped;
    for p in &pegs {
        if swapped { &mut above } else { &mut below }.append(p);
    }
    let ids = replace_with_parts(
        app,
        id,
        vec![
            (format!("{name} {lo}"), below),
            (format!("{name} {hi}"), above),
        ],
    );
    for (k, socket) in sockets.iter().enumerate() {
        attach_hole(
            app,
            ids[usize::from(!swapped)],
            &crate::i18n::trf("Peg socket {}", &[&(k + 1)]),
            socket,
        );
    }
    let mut msg = crate::i18n::trf("Cut {} into 2 parts", &[&name]);
    match (pegs.len(), too_small) {
        (0, 0) => {}
        (0, _) => msg.push_str(crate::i18n::tr(
            "; the cut face is too thin for alignment pegs",
        )),
        (n, 0) => msg.push_str(&crate::i18n::trf(" with {} alignment peg(s)", &[&n])),
        (n, m) => msg.push_str(&crate::i18n::trf(
            " with {} alignment peg(s) ({} piece(s) of the cut face too thin for one)",
            &[&n, &m],
        )),
    }
    if r.open_edges > 0 {
        msg.push_str(crate::i18n::tr(
            " (the model had holes in its surface; the cut faces may be incomplete)",
        ));
    }
    if had_supports {
        msg.push_str(crate::i18n::tr("; its supports were removed"));
    }
    app.model_ops.cut.preview = false;
    app.message = Some((msg, r.open_edges > 0));
}

/// Pegs standing out of the cut face, one per piece of `below`'s face
/// with room for its socket and a wall around it, and the sockets (hole
/// shapes, a gap larger) for the other part; also how many pieces were
/// too thin. Pegs point up the plane's normal, or down it when swapped.
pub(crate) fn pegs_and_sockets(
    below: &Mesh,
    plane: &Plane,
    c: &CutUi,
) -> (Vec<Mesh>, Vec<Mesh>, usize) {
    /// Resin left around a socket, mm.
    const WALL_MM: f64 = 0.8;
    let half = c.peg_mm / 2.0;
    let socket_half = half + c.peg_gap_mm;
    let need = match c.peg_shape {
        PegShape::Square => socket_half * std::f64::consts::SQRT_2,
        PegShape::Round => socket_half,
    } + WALL_MM;
    let frame = plane_frame(plane);
    let Some(to_local) = frame.inverse_affine() else {
        return (Vec::new(), Vec::new(), 0);
    };
    // A peg or socket through `at`: rings of (distance out of its own
    // part's face, half width), turned to point the swapped way if asked.
    let along = |at: Vec3, rings: &[(f64, f64)]| {
        let p = to_local.transform_point(at);
        let (sides, turn, corner) = match c.peg_shape {
            PegShape::Square => (4, std::f64::consts::FRAC_PI_4, std::f64::consts::SQRT_2),
            PegShape::Round => (32, 0.0, 1.0),
        };
        let rings: Vec<(f64, f64)> = rings.iter().map(|&(z, w)| (z, w * corner)).collect();
        let mut place = Mat4::translation(Vec3::new(p.x, p.y, 0.0));
        if c.pegs_swapped {
            // Half a turn about x: out of the face is down the normal.
            place = place * Mat4::rotation(Vec3::X, std::f64::consts::PI);
        }
        rs_mesh::shapes::lathe(&rings, sides, turn).transformed(&(frame * place))
    };
    let len = c.peg_len_mm;
    let chamfer = c.peg_chamfer_mm.clamp(0.0, len.min(half) * 0.9);
    let (mut pegs, mut sockets, mut small) = (Vec::new(), Vec::new(), 0);
    for r in rs_mesh::section_regions(below, plane) {
        if r.clearance_mm < need {
            small += 1;
            continue;
        }
        // The peg reaches half its width into its own part (to join it)
        // and its length into the other; the socket opens through the face.
        let mut peg = vec![(-half, half), (len - chamfer, half)];
        if chamfer > 0.0 {
            peg.push((len, half - chamfer));
        }
        pegs.push(along(r.pole, &peg));
        let depth = len + c.peg_gap_mm;
        sockets.push(along(r.pole, &[(-0.5, socket_half), (depth, socket_half)]));
    }
    (pegs, sockets, small)
}

/// A thin slab showing the cut plane over the selected model.
pub fn cut_preview(app: &App) -> Option<Arc<Mesh>> {
    if !app.model_ops.cut.preview || app.screen != crate::app::Screen::Prepare {
        return None;
    }
    let id = app.selected?;
    let (plane, ..) = cut_plane(app, id)?;
    let r = app.scene.object(id)?.world_bounds().size().length() / 2.0 + 3.0;
    let slab = rs_mesh::cuboid(Vec3::new(-r, -r, -0.05), Vec3::new(r, r, 0.05));
    Some(Arc::new(slab.transformed(&plane_frame(&plane))))
}

// ----- split ----------------------------------------------------------------------------

fn split(app: &mut App, id: u64) {
    let Some(world) = world_solid(app, id) else {
        return;
    };
    let parts = rs_mesh::split_parts(&world);
    if parts.len() < 2 {
        app.message = Some((
            crate::i18n::tr("This model is already one piece").to_string(),
            false,
        ));
        return;
    }
    let name = app
        .scene
        .object(id)
        .map_or_else(|| "part".to_string(), |o| o.name.clone());
    app.checkpoint();
    let n = parts.len();
    let named = parts
        .into_iter()
        .enumerate()
        .map(|(k, m)| (format!("{name} {}", k + 1), m))
        .collect();
    replace_with_parts(app, id, named);
    app.message = Some((
        crate::i18n::trf("Split {} into {} parts", &[&name, &n]),
        false,
    ));
}

// ----- export ---------------------------------------------------------------------------

/// Save models (the selection, or every visible model), hollowed and with
/// drain holes cut in, with their supports as STL (one merged mesh), OBJ,
/// 3MF or GLB (one object each).
///
/// `original`: the models as loaded and placed, without supports, rafts or
/// hollowing ("export as original mesh").
pub fn export_dialog(app: &mut App, original: bool) {
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(if original {
                crate::i18n::tr("Export original models")
            } else {
                crate::i18n::tr("Export models")
            })
            .add_filter("STL", &["stl"])
            .add_filter("OBJ", &["obj"])
            .add_filter("3MF", &["3mf"])
            .add_filter("glTF binary", &["glb"])
            .set_file_name("plate.stl"),
        crate::file_window::Pick::Save,
        move |app, _, mut p| export_to(app, &p.remove(0), original),
    );
}

/// Visible holes whose shape export cannot cut into models (not convex).
fn uncut_holes(app: &App) -> usize {
    app.scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Hole)
        .filter(|o| rs_mesh::convex_planes(&o.world_mesh()).is_none())
        .count()
}

pub(crate) fn export_to(app: &mut App, path: &std::path::Path, original: bool) {
    let result = write_models(app, path, original);
    if result.is_ok() {
        crate::external::note_export(app, path);
    }
    let uncut = if original { 0 } else { uncut_holes(app) };
    app.message = Some(match result {
        Ok(n) if uncut > 0 => (
            crate::i18n::trf(
                "Exported {} object(s) to {}. {} hole(s) of other shapes are cut only when slicing.",
                &[&n, &path.display(), &uncut],
            ),
            false,
        ),
        Ok(n) => (
            crate::i18n::trf("Exported {} object(s) to {}", &[&n, &path.display()]),
            false,
        ),
        Err(e) => (crate::i18n::trf("Could not export: {}", &[&e]), true),
    });
}

pub(crate) fn write_models(
    app: &mut App,
    path: &std::path::Path,
    original: bool,
) -> Result<usize, String> {
    let selection = app.selection();
    let models: Vec<u64> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .filter(|o| selection.is_empty() || selection.contains(&o.id))
        .map(|o| o.id)
        .collect();
    if models.is_empty() {
        return Err(crate::i18n::tr("nothing to export").to_string());
    }
    // Drain holes are cut into the models, as slicing cuts them out of
    // every layer. A model made a hole may be any shape; those are cut in
    // the print file only (see `uncut_holes`).
    let holes: Vec<Mesh> = if original {
        Vec::new()
    } else {
        app.scene
            .objects
            .iter()
            .filter(|o| o.visible && o.kind == ObjectKind::Hole)
            .map(|o| o.world_mesh())
            .filter(|m| rs_mesh::convex_planes(m).is_some())
            .collect()
    };
    let mut objects: Vec<(String, Mesh)> = Vec::new();
    for &id in &models {
        let Some(o) = app.scene.object(id) else {
            continue;
        };
        let mut mesh = if original {
            o.world_mesh()
        } else {
            match world_solid(app, id) {
                Some(m) => m,
                None => continue,
            }
        };
        for hole in &holes {
            mesh = rs_mesh::subtract_convex(&mesh, hole).map_err(|e| {
                crate::i18n::trf("could not cut a drain hole into {}: {}", &[&o.name, &e])
            })?;
        }
        objects.push((o.name.clone(), mesh));
    }
    if original {
        return write_objects(&objects, path);
    }
    // Supports and rafts of the exported models, as one object.
    let keys: Vec<String> = models.iter().map(u64::to_string).collect();
    let mut supports = Mesh::default();
    let mine: Vec<bool> = app
        .scene
        .supports
        .iter()
        .map(|s| s.object_id_tip.as_ref().is_some_and(|k| keys.contains(k)))
        .collect();
    let built = crate::supports::built(app);
    for (keep, m) in mine.iter().zip(&built.supports) {
        if *keep {
            supports.append(m);
        }
    }
    for (_, r) in built.rafts.iter().filter(|(id, _)| models.contains(id)) {
        supports.append(r);
    }
    if !supports.triangles.is_empty() {
        objects.push(("supports".into(), supports));
    }
    write_objects(&objects, path)
}

/// Write named meshes as STL (merged), OBJ, 3MF or GLB, by `path`'s
/// extension.
fn write_objects(objects: &[(String, Mesh)], path: &std::path::Path) -> Result<usize, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let bytes = match ext.as_str() {
        "obj" => {
            let refs: Vec<(&str, &Mesh)> = objects.iter().map(|(n, m)| (n.as_str(), m)).collect();
            rs_mesh::io::obj::obj_bytes(&refs).map_err(|e| e.to_string())?
        }
        "glb" => {
            let refs: Vec<(&str, &Mesh)> = objects.iter().map(|(n, m)| (n.as_str(), m)).collect();
            rs_mesh::io::gltf::glb_bytes(&refs).map_err(|e| e.to_string())?
        }
        "3mf" => {
            let items: Vec<rs_mesh::io::threemf::ThreeMfObject> = objects
                .iter()
                .map(|(n, m)| rs_mesh::io::threemf::ThreeMfObject {
                    name: n,
                    mesh: m,
                    transform: Mat4::IDENTITY,
                })
                .collect();
            rs_mesh::io::threemf::threemf_bytes(&items).map_err(|e| e.to_string())?
        }
        _ => {
            let mut all = Mesh::default();
            for (_, m) in objects {
                all.append(m);
            }
            rs_mesh::io::stl::stl_binary_bytes(&all).map_err(|e| e.to_string())?
        }
    };
    std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    Ok(objects.len())
}

// ----- repair ---------------------------------------------------------------------------

/// Which repair steps "Check and repair" (and repairing on import) runs,
/// remembered between launches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepairPrefs {
    /// Join points closer than `join_mm`.
    pub join_points: bool,
    pub join_mm: f64,
    /// Drop triangles with no area, and triangles listed twice.
    pub remove_broken: bool,
    /// Turn inside-out faces to point outward.
    pub fix_flipped: bool,
    pub fill_holes: bool,
    /// Drop pieces wholly inside other pieces, never seen or printed.
    pub remove_hidden: bool,
    /// Drop loose pieces smaller than `small_mm3`.
    pub remove_small: bool,
    pub small_mm3: f64,
    /// Repair every model as it is imported.
    pub on_import: bool,
}

impl Default for RepairPrefs {
    fn default() -> Self {
        Self {
            join_points: true,
            join_mm: 1e-4,
            remove_broken: true,
            fix_flipped: true,
            fill_holes: true,
            remove_hidden: true,
            remove_small: false,
            small_mm3: 1.0,
            on_import: false,
        }
    }
}

impl RepairPrefs {
    pub fn options(&self) -> rs_mesh::repair::RepairOptions {
        rs_mesh::repair::RepairOptions {
            weld_tolerance: self.join_points.then_some(self.join_mm as f32),
            remove_degenerate: self.remove_broken.then_some(0.0),
            remove_duplicates: self.remove_broken,
            orient: self.fix_flipped,
            fill_holes_max_edges: self.fill_holes.then_some(100_000),
            remove_small_shells: self.remove_small.then_some(self.small_mm3),
            remove_hidden_shells: self.remove_hidden,
        }
    }
}

/// Something a repair changed.
pub fn repair_changed(r: &rs_mesh::repair::RepairReport) -> bool {
    r.vertices_merged
        + r.degenerate_removed
        + r.duplicates_removed
        + r.orient.flipped
        + r.fill.triangles_added
        + r.small_shells_removed
        + r.hidden_shells_removed
        > 0
}

fn start_repair(app: &mut App, ctx: &egui::Context, id: u64) {
    let Some(o) = app.scene.object(id) else {
        return;
    };
    let from = o.mesh.clone();
    let options = app.settings.prefs.repair.options();
    app.model_ops.repair_job = Some(Job::spawn("Repairing the mesh", ctx, move |_| {
        let (mesh, report) = rs_mesh::repair::repair(&from, &options);
        RepairDone {
            id,
            from,
            mesh,
            report,
        }
    }));
}

/// Plain-language summary of a repair.
pub fn describe_repair(r: &rs_mesh::repair::RepairReport) -> (String, bool) {
    let mut fixed = Vec::new();
    let mut add = |n: usize, one: &str, many: &str| {
        if n > 0 {
            fixed.push(format!(
                "{n} {}",
                crate::i18n::tr(if n == 1 { one } else { many })
            ));
        }
    };
    add(
        r.vertices_merged,
        "loose point joined",
        "loose points joined",
    );
    add(
        r.degenerate_removed,
        "empty triangle removed",
        "empty triangles removed",
    );
    add(
        r.duplicates_removed,
        "doubled triangle removed",
        "doubled triangles removed",
    );
    add(
        r.orient.flipped,
        "inside-out triangle turned",
        "inside-out triangles turned",
    );
    add(r.fill.loops_filled, "hole closed", "holes closed");
    add(
        r.hidden_shells_removed,
        "hidden inner piece removed",
        "hidden inner pieces removed",
    );
    add(
        r.small_shells_removed,
        "small loose piece removed",
        "small loose pieces removed",
    );
    let a = &r.after;
    let left = if a.is_closed() {
        String::new()
    } else {
        crate::i18n::trf(
            " Still open: {} open edges, {} edges shared by more than two faces.",
            &[&a.open_edges, &a.non_manifold_edges],
        )
    };
    let text = if fixed.is_empty() {
        crate::i18n::trf("Nothing to repair: the mesh is watertight.{}", &[&left])
    } else {
        crate::i18n::trf("Repaired: {}.{}", &[&fixed.join(", "), &left])
    };
    (text, !a.is_closed())
}

/// A length field for the cut's pegs.
fn peg_mm(v: &mut f64, lim: crate::limits::Limit, speed: f64) -> crate::limits::Field<'_> {
    crate::limits::Field::new(v, lim).speed(speed).suffix(" mm")
}

/// A setting that is switched on with its checkbox, then has a value: the
/// checkbox (`label`, `hint` on hover) at the left, the value flush right
/// in the panel's value column, named by the checkbox.
fn checked_value(
    ui: &mut egui::Ui,
    on: &mut bool,
    label: &str,
    card: crate::explain::Words,
    value: impl egui::Widget,
) {
    crate::explain::words(ui, card, |ui| {
        crate::settings_search::row(ui, label, |ui, hit| checked_row(ui, on, label, hit, value))
    });
}

fn checked_row(
    ui: &mut egui::Ui,
    on: &mut bool,
    label: &str,
    hit: &crate::settings_search::Hit,
    value: impl egui::Widget,
) {
    // The field beside the check box, or under it where the panel is
    // narrow; it is used only while the box is ticked.
    crate::layout::beside_or_under(
        ui,
        label,
        |ui| {
            let text = hit.text(ui, crate::i18n::tr(label), ui.visuals().text_color());
            let name = Checkbox::words(on, text).show(ui);
            hit.control(name.id);
            (name.id, *on)
        },
        |ui, &(name, enabled)| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.add_sized([size::VALUE_W, size::ROW_H], value)
            })
            .inner
            .labelled_by(name);
        },
    );
}

/// The repair steps to run, under "Check and repair".
fn repair_settings(app: &mut App, ui: &mut egui::Ui) {
    let before = app.settings.prefs.repair.clone();
    let r = &mut app.settings.prefs.repair;
    theme::fold(ui, "Repair settings", false, |ui| {
        checked_value(
            ui,
            &mut r.join_points,
            "Join points closer than",
            crate::explain::Words::JoinPoints,
            crate::limits::Field::new(&mut r.join_mm, crate::limits::REPAIR_JOIN_MM)
                .speed(0.0005)
                .decimals(4)
                .suffix(" mm"),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut r.remove_broken, "Remove empty and doubled faces")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::RemoveEmptyFaces),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut r.fix_flipped, "Turn inside-out faces")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::TurnInsideOutFaces),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut r.fill_holes, "Close holes")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::CloseHoles),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut r.remove_hidden, "Remove hidden inner pieces")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::RemoveHiddenPieces),
        );
        checked_value(
            ui,
            &mut r.remove_small,
            "Remove loose pieces under",
            crate::explain::Words::RemoveLoosePieces,
            crate::limits::Field::new(&mut r.small_mm3, crate::limits::LOOSE_PIECE_MM3)
                .speed(0.1)
                .suffix(" mm³"),
        );
        crate::explain::on_hover(
            Checkbox::new(&mut r.on_import, "Repair models as they are imported")
                .searched()
                .show(ui),
            crate::explain::Topic::Words(crate::explain::Words::RepairOnImport),
        );
    });
    if app.settings.prefs.repair != before {
        app.settings.mark_prefs();
    }
}

fn finish_repair(app: &mut App, done: RepairDone) {
    let Some(o) = app.scene.object(done.id) else {
        return;
    };
    if !Arc::ptr_eq(&o.mesh, &done.from) {
        app.message = Some((
            crate::i18n::tr("The model changed during the repair; try again").to_string(),
            true,
        ));
        return;
    }
    let (text, bad) = describe_repair(&done.report);
    if repair_changed(&done.report) {
        app.checkpoint();
        if let Some(o) = app.scene.object_mut(done.id) {
            o.mesh = Arc::new(done.mesh);
        }
        crate::supports::reshaped(app, done.id);
        app.changed();
    }
    app.model_ops.repair_note = Some((done.id, text, bad));
}

// ----- suction cups ---------------------------------------------------------------------

/// What a drain-hole and suction-cup check is of: the plate's version and
/// the unlit inside of the slicer's interior effect (a change to either
/// checks again).
struct SuctionKey {
    v: u64,
    unlit: Option<rs_hollow::UnlitInside>,
    /// Grid or Diagonal insides, whose walls close the unlit inside into
    /// cells.
    cells: bool,
}

fn suction_key(app: &App) -> SuctionKey {
    let e = &app.settings.prefs.effects;
    let unlit = match e.interior {
        rs_core::InteriorMode::Solid | rs_core::InteriorMode::Dim => None,
        _ => Some(rs_hollow::UnlitInside {
            wall_mm: (f64::from(e.interior_wall_um) / 1000.0).max(0.01),
            skin_mm: (f64::from(e.interior_skin_um) / 1000.0).max(0.01),
        }),
    };
    let cells = matches!(
        e.interior,
        rs_core::InteriorMode::Grid | rs_core::InteriorMode::Diagonal
    );
    let v = app.version
        ^ unlit.map_or(0, |u| {
            (u.wall_mm.to_bits() ^ u.skin_mm.to_bits().rotate_left(17)) | 1
        })
        ^ u64::from(cells);
    SuctionKey { v, unlit, cells }
}

/// A check is due but not started yet (it waits for the plate to stop
/// changing): the app is not idle, as its result adds notes to the panels.
pub fn suction_check_due(app: &App) -> bool {
    app.model_ops.suction_job.is_none() && app.model_ops.suction_for != Some(suction_key(app).v)
}

/// Start a drain-hole and suction-cup check once the scene has stopped changing for a
/// moment; pick up a finished one. Call every frame.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(done) = take_done(&mut app.model_ops.repair_job) {
        finish_repair(app, done);
    }
    if let Some(found) = take_done(&mut app.model_ops.suction_job) {
        app.model_ops.suction = Some(found);
    }
    let SuctionKey { v, unlit, cells } = suction_key(app);
    if app.model_ops.suction_for == Some(v) || app.model_ops.suction_job.is_some() {
        return;
    }
    let now = std::time::Instant::now();
    match app.model_ops.settle {
        Some((sv, t)) if sv == v => {
            if now.duration_since(t).as_secs_f64() < 0.6 || ctx.input(|i| i.pointer.any_down()) {
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
                return;
            }
        }
        _ => {
            app.model_ops.settle = Some((v, now));
            ctx.request_repaint_after(std::time::Duration::from_millis(700));
            return;
        }
    }
    // Each model with its drain holes, in world coordinates, and where its
    // hollow inside's triangles start in the solid, if it was hollowed.
    struct Work {
        id: u64,
        name: String,
        solid: Mesh,
        cavity_from: Option<u32>,
        holes: Vec<(u64, Mesh)>,
        /// Sliced with its inside unlit.
        unlit: bool,
    }
    let work: Vec<Work> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .filter_map(|o| {
            let holes = app
                .children_of(o.id)
                .into_iter()
                .filter_map(|h| app.scene.object(h))
                .filter(|h| h.kind == ObjectKind::Hole)
                .map(|h| (h.id, h.world_mesh()))
                .collect();
            Some(Work {
                id: o.id,
                name: o.name.clone(),
                solid: world_solid(app, o.id)?,
                cavity_from: o
                    .hollow_inner
                    .as_ref()
                    .map(|_| o.mesh.triangles.len() as u32),
                holes,
                unlit: o.interior && unlit.is_some(),
            })
        })
        .collect();
    app.model_ops.suction_for = Some(v);
    let scene_version = app.version;
    app.model_ops.suction_job = Some(Job::spawn(
        "Checking drain holes and suction cups",
        ctx,
        move |_| {
            let mut cups = Vec::new();
            let mut holes = Vec::new();
            let mut failures = Vec::new();
            let mut walled_in = Vec::new();
            for w in work {
                let settings = SuctionSettings {
                    unlit_inside: unlit.filter(|_| w.unlit),
                    ..SuctionSettings::default()
                };
                if let Some(from) = w.cavity_from.filter(|_| !w.holes.is_empty()) {
                    let bvh = Bvh::build(&w.solid);
                    holes.extend(w.holes.iter().filter_map(|(h, mesh)| {
                        rs_hollow::hole_reach(&bvh, from, mesh)
                            .filter(|r| *r != rs_hollow::HoleReach::Opens)
                            .map(|r| (*h, w.id, r))
                    }));
                }
                let voids: Vec<&Mesh> = w.holes.iter().map(|(_, m)| m).collect();
                match rs_hollow::detect_suction_cups(&[&w.solid], &voids, &settings) {
                    Ok(found) => {
                        // Grid walls close the unlit inside into cells that
                        // no drain hole empties all of: any closed pocket
                        // of the inside, holes or not, traps resin.
                        let closed = |found: &[SuctionCup]| found.iter().any(|c| c.enclosed);
                        if cells
                            && settings.unlit_inside.is_some()
                            && (closed(&found)
                                || (!voids.is_empty()
                                    && rs_hollow::detect_suction_cups(&[&w.solid], &[], &settings)
                                        .is_ok_and(|f| closed(&f))))
                        {
                            walled_in.push(w.id);
                        }
                        cups.extend(found.into_iter().map(|c| (w.id, c)));
                    }
                    Err(e) => failures.push(format!("{}: {e}", w.name)),
                }
            }
            DrainCheck {
                version: v,
                version_of_scene: scene_version,
                cups,
                holes,
                failures,
                walled_in,
            }
        },
    ));
}

/// Whether the suction cups of the current scene are known.
#[cfg(test)]
pub fn cups_checked(app: &App) -> bool {
    current(app).is_some()
}

/// The check for the scene as it is now, if it is done.
fn current(app: &App) -> Option<&DrainCheck> {
    app.model_ops.suction.as_ref().filter(|f| {
        Some(f.version) == app.model_ops.suction_for && f.version_of_scene == app.version
    })
}

/// Models whose unlit inside (grid or diagonal inside walls) traps resin
/// in closed cells (empty while a check is pending).
pub fn walled_in(app: &App) -> &[u64] {
    current(app).map_or(&[], |f| &f.walled_in)
}

/// Drain holes of hollowed models that do not open the hollow inside
/// (empty while a check is pending for a newer scene): hole, model, where
/// it goes.
pub fn current_hole_problems(app: &App) -> &[(u64, u64, rs_hollow::HoleReach)] {
    current(app).map_or(&[], |f| &f.holes)
}

/// What is wrong with a drain hole that does not open its model's hollow
/// inside, and what to do.
pub fn hole_problem_text(reach: rs_hollow::HoleReach) -> String {
    use rs_hollow::HoleReach;
    match reach {
        HoleReach::Opens => String::new(),
        HoleReach::Misses => {
            crate::i18n::tr("Misses the model: drag it onto the model's surface").to_string()
        }
        HoleReach::Short { short_mm } => crate::i18n::trf(
            "Stops {} mm short of the hollow inside: make it deeper",
            &[&format!("{short_mm:.1}")],
        ),
        HoleReach::AwayFromHollow => crate::i18n::tr(
            "Points away from the hollow inside: drag it to a wall with the hollow behind it",
        )
        .to_string(),
    }
}

/// Make drain hole `hole`, which stops `short_mm` before the hollow
/// inside, deep enough to open it (by the drain hole penetration as well);
/// one undo step. Whether it could.
pub fn deepen_hole(app: &mut App, hole: u64, short_mm: f64) -> bool {
    let Some(was) = app
        .scene
        .object(hole)
        .and_then(|o| crate::copy_settings::hole_settings(&o.world_mesh()))
    else {
        return false;
    };
    let depth = was.depth_mm + short_mm + app.hollow.drain_penetration_mm;
    if depth > rs_hollow::MAX_HOLE_DEPTH_MM {
        app.message = Some((
            crate::i18n::trf(
                "The wall is too thick here: the hole would have to be {} mm deep, more than {} mm",
                &[&format!("{depth:.1}"), &rs_hollow::MAX_HOLE_DEPTH_MM],
            ),
            true,
        ));
        return false;
    }
    app.checkpoint();
    crate::copy_settings::reshape_hole(
        app,
        hole,
        crate::copy_settings::HoleSettings {
            depth_mm: depth,
            ..was
        },
    )
}

/// Current suction cups (empty while a check is pending for a newer scene).
pub fn current_cups(app: &App) -> &[(u64, SuctionCup)] {
    current(app).map_or(&[], |f| &f.cups)
}

/// Drill a drain hole into a cup along the shortest straight way out of the
/// model that does not end on the plate.
/// Whether a drain hole was added.
pub(crate) fn vent(app: &mut App, model: u64, cup: &SuctionCup) -> bool {
    let Some(world) = world_solid(app, model) else {
        return false;
    };
    match rs_hollow::vent_path(&Bvh::build(&world), cup, 0.0) {
        Some(p) => {
            let before = drain_hole_ids(app, model).len();
            crate::panels::add_drain_hole_deep(app, model, p.outside, -p.inward, p.depth_mm);
            drain_hole_ids(app, model).len() > before
        }
        None => {
            app.message = Some((
                crate::i18n::tr("No straight way out of this cup: the plate seals every path. Raise the model on supports.").to_string(),
                true,
            ));
            false
        }
    }
}

// ----- panel ----------------------------------------------------------------------------

/// "Cut and split" and "Suction cups" sections of the Prepare panel.
/// The selected model, when a model is selected.
fn selected_model(app: &App) -> Option<u64> {
    app.selected.filter(|id| {
        app.scene
            .object(*id)
            .is_some_and(|o| o.kind == ObjectKind::Model)
    })
}

/// The selected model's mesh check and repair, part of the panel's Check
/// and repair card.
pub fn repair_part(app: &mut App, ui: &mut egui::Ui) {
    if let Some(id) = selected_model(app) {
        theme::fold(ui, "Repair", false, |ui| {
            crate::settings_search::extra(ui, |ui| {
                ui.label(
                    Text::muted(crate::i18n::tr(
                        "Closes holes, turns inside-out faces and removes broken triangles so the model slices cleanly.",
                    )),
                )
            });
            let busy = app.model_ops.repair_job.is_some();
            let label = if busy {
                "Repairing…"
            } else {
                "Check and repair"
            };
            if Button::new(label)
                .icon(Icon::Repair)
                .enabled(!busy)
                .searched()
                .show(ui)
                .clicked()
            {
                start_repair(app, ui.ctx(), id);
            }
            repair_settings(app, ui);
            if let Some((rid, text, bad)) = &app.model_ops.repair_note
                && *rid == id
            {
                crate::settings_search::extra(ui, |ui| {
                    ui.label(Text::tinted(
                        text,
                        if *bad { color::warn() } else { color::ok() },
                    ))
                });
            }
        });
    }
}

/// Cutting the selected model in two, or into its separate pieces: part
/// of the panel's Place and orient card.
pub fn cut_part(app: &mut App, ui: &mut egui::Ui) {
    if let Some(id) = selected_model(app) {
        theme::fold(ui, "Cut and split", app.model_ops.cut.preview, |ui| {
            theme::field_row(ui, "Cut across", |ui, _| {
                // Right to left: Z first, so they read X, Y, Z.
                for (k, a) in ["X", "Y", "Z"].iter().enumerate().rev() {
                    let r = segmented::toggle(ui, app.model_ops.cut.axis == k, a);
                    let r = theme::in_row(r, "Cut across", a);
                    if crate::explain::on_hover(r, crate::explain::Topic::CutAcross).clicked() {
                        app.model_ops.cut.axis = k;
                        app.model_ops.cut.preview = true;
                    }
                }
            });
            theme::field_row(ui, "Tilt", |ui, _| {
                let names = ["X", "Y", "Z"];
                let axis = app.model_ops.cut.axis;
                // Right to left: Level, then the second angle, then the first.
                if app.model_ops.cut.tilt_deg != [0.0; 2] && Button::new("Level").show(ui).clicked()
                {
                    app.model_ops.cut.tilt_deg = [0.0; 2];
                }
                for k in (0..2).rev() {
                    let about = names[(axis + 1 + k) % 3];
                    // Its own id, kept when Level comes and goes.
                    let field = crate::limits::Field::new(
                        &mut app.model_ops.cut.tilt_deg[k],
                        crate::limits::CUT_TILT_DEG,
                    )
                    .speed(0.5)
                    .prefix(format!("{about} "))
                    .suffix("°");
                    let r = ui
                        .scope_builder(
                            egui::UiBuilder::new().scope_id(ui.scope_id().with(("cut_tilt", k))),
                            |ui| ui.add(field),
                        )
                        .inner;
                    if crate::explain::on_hover(r, crate::explain::Topic::CutTilt)
                        .accessible_name(crate::i18n::trf("Tilt {}", &[&about]))
                        .changed()
                    {
                        app.model_ops.cut.preview = true;
                    }
                }
            });
            if let Some((_, mut at, [lo, hi])) = cut_plane(app, id) {
                // Its label, then the bar and its number box filling the
                // row (or the row under it, where the panel is narrow).
                let r = crate::explain::words(ui, crate::explain::Words::CutPosition, |ui| {
                    crate::settings_search::row(ui, "Cut position", |ui, hit| {
                        crate::layout::beside_or_under(
                            ui,
                            "cut_position",
                            |ui| theme::key_marked(ui, "Cut position", hit),
                            |ui, _| {
                                let slider = egui::Slider::new(&mut at, lo..=hi)
                                    .custom_parser(crate::limits::parse)
                                    .suffix(" mm")
                                    .max_decimals(2)
                                    .trailing_fill(true);
                                // Named itself: the slider's number box takes
                                // its name from the slider.
                                crate::layout::filling_slider(ui, slider)
                                    .accessible_name(crate::i18n::tr("Cut position"))
                            },
                        )
                        .1
                    })
                });
                let r = r.unwrap_or_else(|| {
                    ui.interact(
                        egui::Rect::NOTHING,
                        ui.scope_id().with("cut_position"),
                        egui::Sense::hover(),
                    )
                });
                // Only a real edit moves the plane (the slider also reports
                // a change when it rounds the shown value).
                let frac = if hi > lo {
                    ((at - lo) / (hi - lo)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                if r.changed() && (frac - app.model_ops.cut.at).abs() > 1e-3 {
                    app.model_ops.cut.at = frac;
                    app.model_ops.cut.preview = true;
                }
            }
            crate::ui_kit::audit::not_a_setting(
                Checkbox::new(&mut app.model_ops.cut.preview, "Show cut plane")
                    .searched()
                    .show(ui),
                "shows the plane in the view; cuts nothing",
            );
            crate::explain::on_hover(
                Checkbox::new(&mut app.model_ops.cut.pegs, "Add alignment pegs")
                    .searched()
                    .show(ui),
                crate::explain::Topic::AddAlignmentPegs,
            );
            if app.model_ops.cut.pegs || crate::settings_search::shows_hidden(ui) {
                theme::field_row(ui, "Peg shape", |ui, _| {
                    // Right to left: Round first, so they read Square, Round.
                    for (shape, name) in [(PegShape::Round, "Round"), (PegShape::Square, "Square")]
                    {
                        let r = segmented::toggle(ui, app.model_ops.cut.peg_shape == shape, name);
                        if crate::explain::on_hover(r, crate::explain::Topic::PegShape).clicked() {
                            app.model_ops.cut.peg_shape = shape;
                        }
                    }
                });
                let cut = &mut app.model_ops.cut;

                crate::explain::row(ui, crate::explain::Topic::PegLength, |ui| {
                    theme::field(
                        ui,
                        None,
                        "Peg length",
                        peg_mm(&mut cut.peg_len_mm, crate::limits::PEG_LENGTH_MM, 0.1),
                    )
                });
                crate::explain::row(ui, crate::explain::Topic::TipChamfer, |ui| {
                    theme::field(
                        ui,
                        None,
                        "Tip chamfer",
                        peg_mm(&mut cut.peg_chamfer_mm, crate::limits::PEG_CHAMFER_MM, 0.01),
                    )
                });
                crate::explain::row(ui, crate::explain::Topic::PegSize, |ui| {
                    theme::field(
                        ui,
                        None,
                        "Peg size",
                        peg_mm(&mut cut.peg_mm, crate::limits::PEG_SIZE_MM, 0.1),
                    )
                });
                crate::explain::words(ui, crate::explain::Words::FitGap, |ui| {
                    theme::field(
                        ui,
                        None,
                        "Fit gap",
                        peg_mm(&mut cut.peg_gap_mm, crate::limits::PEG_GAP_MM, 0.01),
                    )
                });
                crate::explain::on_hover(
                    Checkbox::new(&mut cut.pegs_swapped, "Pegs on the second part")
                        .searched()
                        .show(ui),
                    crate::explain::Topic::PegsOnTheSecondPart,
                );
            }
            crate::settings_search::wrapped(ui, |ui| {
                if Button::new("Cut")
                    .icon(Icon::Cut)
                    .searched()
                    .show(ui)
                    .on_hover_text(crate::i18n::tr(
                        "Cut the model in two along the plane; the cut faces are closed",
                    ))
                    .clicked()
                {
                    cut(app, id);
                }
                if Button::new("Split into parts")
                    .icon(Icon::Split)
                    .searched()
                    .show(ui)
                    .on_hover_text(crate::i18n::tr(
                        "Make each separate piece of the model its own object",
                    ))
                    .clicked()
                {
                    split(app, id);
                }
            });
        });
    }
}

/// The suction cups found on the plate, each with the drain hole that
/// vents it: part of the panel's Check and repair card.
pub fn cups_part(app: &mut App, ui: &mut egui::Ui) {
    let cups: Vec<(u64, SuctionCup)> = current_cups(app).to_vec();
    let failures = current(app).map(|f| f.failures.clone()).unwrap_or_default();
    if !cups.is_empty() || !failures.is_empty() {
        theme::section(ui, "Suction cups", |ui| {
            // Each cup's line and button are one find: the box shows
            // whole when its title matches.
            let Some(()) = crate::settings_search::extra(ui, |_| ()) else {
                return;
            };
            ui.label(
                Text::muted(crate::i18n::tr("Pockets that seal against the film pull on the print each layer and can tear it off. A drain hole vents them.")),
            );
            const SHOWN: usize = 10;
            for (k, (model, cup)) in cups.iter().enumerate().take(SHOWN) {
                let name = app
                    .scene
                    .object(*model)
                    .map_or_else(String::new, |o| o.name.clone());
                crate::settings_search::wrapped(ui, |ui| {
                    ui.add(
                        egui::Label::new(Text::warn(crate::i18n::trf(
                            "Cup {}, {}: {} mm² at {} mm{}",
                            &[
                                &(k + 1),
                                &name,
                                &format!("{:.0}", cup.max_area_mm2),
                                &format!("{:.1}", cup.max_area_z),
                                &if cup.enclosed {
                                    crate::i18n::tr(", closed cavity")
                                } else {
                                    ""
                                },
                            ],
                        )))
                        .wrap(),
                    );
                    if Button::words(crate::i18n::trf("Add drain hole to cup {}", &[&(k + 1)])).icon(Icon::DrainHole).show(ui)
                        .on_hover_text(crate::i18n::tr(
                            "Drill a drain hole into this pocket by the shortest way out that the plate does not close",
                        ))
                        .clicked()
                    {
                        let _ = vent(app, *model, cup);
                    }
                });
            }
            if cups.len() > SHOWN {
                ui.label(Text::muted(crate::i18n::trf(
                    "and {} more",
                    &[&(cups.len() - SHOWN)],
                )));
            }
            if cups.len() > 1
                && Button::words(crate::i18n::trf(
                    "Add drain holes to all {} cups",
                    &[&cups.len()],
                ))
                .icon(Icon::DrainHole)
                .show(ui)
                .clicked()
            {
                app.one_step(|app| {
                    for (model, cup) in &cups {
                        vent(app, *model, cup);
                    }
                    true
                });
            }
            for f in failures {
                ui.label(Text::muted(f));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_place_placement_keeps_the_mesh_where_it_is() {
        let m = rs_mesh::cuboid(Vec3::new(10.0, 20.0, 5.0), Vec3::new(14.0, 26.0, 9.0));
        let p = placement_in_place(&m);
        let t = p.matrix(&m);
        let moved = m.transformed(&t).bounds();
        let b = m.bounds();
        for a in 0..3 {
            assert!((moved.min[a] - b.min[a]).abs() < 1e-9, "axis {a}");
            assert!((moved.max[a] - b.max[a]).abs() < 1e-9, "axis {a}");
        }
    }

    #[test]
    fn repair_closes_a_hole_and_turns_a_flipped_face() {
        let mut m = rs_mesh::cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        m.triangles.truncate(m.triangles.len() - 2); // one side open
        m.triangles[0].swap(1, 2); // one face inside out
        let options = RepairPrefs::default().options();
        let (fixed, r) = rs_mesh::repair::repair(&m, &options);
        assert!(r.after.is_clean(), "{r:?}");
        assert!((fixed.signed_volume() - 1000.0).abs() < 1e-6);
        let (text, bad) = describe_repair(&r);
        assert!(!bad);
        assert!(text.contains("1 hole closed"), "{text}");
        assert!(text.contains("1 inside-out triangle turned"), "{text}");
        // A clean mesh has nothing to repair.
        let (_, r) = rs_mesh::repair::repair(&fixed, &options);
        assert_eq!(
            describe_repair(&r).0,
            "Nothing to repair: the mesh is watertight."
        );
    }
}
