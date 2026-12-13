//! Every plate of the project in the 3-D view at once. The live plate
//! stays where it always is, at the middle of the world, so editing,
//! slicing and the views need no idea of the others; the others are
//! drawn beside it in a row (a grid past three), dimmed with their models,
//! supports and rafts, and clicking one (or its label) makes it the live
//! plate. Plates sit in a fixed order on the floor: going to another
//! plate moves the world under the camera, which the camera follows, so
//! nothing on screen jumps.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use rs_mesh::{Aabb, Mat4, Mesh, Vec3};
use rs_scene::{FoundationSettings, ObjectKind, ParametricSupport};

use crate::app::{App, Placement};
use crate::jobs::Job;
use crate::plates::Parked;
use crate::ui_kit::tokens::color;
use crate::viewport::{DrawItem, OtherPlate};

/// How far the other plates' colours go toward the view's background.
pub const DIM: f32 = 0.6;

/// The room between two plates, mm.
pub fn gap(size: [f64; 2]) -> f64 {
    (0.12 * size[0].max(size[1])).max(15.0)
}

/// How many plates go in a row: all of them up to three, then a square
/// grid.
pub fn columns(n: usize) -> usize {
    if n <= 3 {
        n.max(1)
    } else {
        (n as f64).sqrt().ceil() as usize
    }
}

/// Where the middle of plate `i` of `n` lies on the floor, plate 1 at the
/// origin: rows left to right, each row in front of the last.
pub fn place(i: usize, n: usize, size: [f64; 2]) -> [f64; 2] {
    let cols = columns(n);
    let g = gap(size);
    let (col, row) = (i % cols, i / cols);
    [col as f64 * (size[0] + g), -(row as f64) * (size[1] + g)]
}

fn plate_size(app: &App) -> [f64; 2] {
    [app.printer.size_x_mm, app.printer.size_y_mm]
}

/// Where plate `i`'s middle is drawn, from the middle of the live plate.
pub fn offset(app: &App, i: usize) -> [f64; 2] {
    let (n, size) = (app.plates.count(), plate_size(app));
    let (a, b) = (place(i, n, size), place(app.plates.current, n, size));
    [a[0] - b[0], a[1] - b[1]]
}

/// `c` dimmed toward the view's background.
pub fn dim(c: [f32; 4]) -> [f32; 4] {
    let bg = color::view_bg();
    let mix = |v: f32, b: f64| v + (b as f32 - v) * DIM;
    [mix(c[0], bg[0]), mix(c[1], bg[1]), mix(c[2], bg[2]), c[3]]
}

/// What a plate's supports and rafts were built from: when none of it
/// changed, the look built then is still right.
struct LookKey {
    supports: Vec<ParametricSupport>,
    rafts: std::collections::BTreeMap<u64, FoundationSettings>,
    /// Each object: id, mesh (held, so a new mesh in the same memory is
    /// never taken for it), placement and whether it is shown.
    objects: Vec<(u64, Arc<Mesh>, Mat4, bool)>,
    placements: HashMap<u64, Placement>,
    default_raft: FoundationSettings,
    plate: [f64; 2],
}

impl LookKey {
    fn of(p: &Parked, default_raft: &FoundationSettings, plate: [f64; 2]) -> Self {
        Self {
            supports: p.scene.supports.clone(),
            rafts: p.scene.rafts.clone(),
            objects: p
                .scene
                .objects
                .iter()
                .map(|o| (o.id, o.mesh.clone(), o.transform, o.visible))
                .collect(),
            placements: p.placements.clone(),
            default_raft: default_raft.clone(),
            plate,
        }
    }

    /// Whether `p` is still what this was made from (compared in place:
    /// asked every frame).
    fn matches(&self, p: &Parked, default_raft: &FoundationSettings, plate: [f64; 2]) -> bool {
        self.plate == plate
            && self.default_raft == *default_raft
            && self.supports == p.scene.supports
            && self.rafts == p.scene.rafts
            && self.placements == p.placements
            && self.objects.len() == p.scene.objects.len()
            && self
                .objects
                .iter()
                .zip(&p.scene.objects)
                .all(|((id, mesh, t, shown), o)| {
                    *id == o.id
                        && Arc::ptr_eq(mesh, &o.mesh)
                        && *t == o.transform
                        && *shown == o.visible
                })
    }
}

/// A plate's supports and rafts as drawn beside the live plate.
type Look = [Option<Arc<Mesh>>; 2];

/// The other plates' supports and rafts, built in the background, one
/// plate at a time.
#[derive(Default)]
pub struct Looks {
    made: HashMap<usize, (LookKey, Look)>,
    job: Option<Job<Look>>,
    /// The plate the job builds, and from what.
    building: Option<(usize, LookKey)>,
    /// The line round the live plate, for the plate size it was made for.
    outline: Option<([f64; 2], Arc<Mesh>)>,
}

/// Take a finished look; start the next one a plate needs. Every frame.
pub fn refresh(app: &mut App) {
    let looks = &mut app.plate_looks;
    if looks.job.is_some() {
        let look = crate::jobs::take_done(&mut looks.job);
        // Done, or ended without a result: then none is drawn rather than
        // trying again and again.
        if looks.job.is_none()
            && let Some((i, key)) = looks.building.take()
        {
            looks.made.insert(i, (key, look.unwrap_or_default()));
        }
    }
    let count = app.plates.count();
    app.plate_looks.made.retain(|&i, _| i < count);
    if app.plate_looks.job.is_some() || count < 2 {
        return;
    }
    let size = plate_size(app);
    let raft = &app.supports.raft;
    let stale = app.plates.parked().find(|(i, p)| {
        app.plate_looks
            .made
            .get(i)
            .is_none_or(|(k, _)| !k.matches(p, raft, size))
    });
    let Some((i, p)) = stale else { return };
    let key = LookKey::of(p, raft, size);
    if p.scene.supports.is_empty() {
        app.plate_looks.made.insert(i, (key, [None, None]));
        return;
    }
    let plate = p.clone();
    let raft = raft.clone();
    app.plate_looks.building = Some((i, key));
    app.plate_looks.job = Some(Job::spawn_untracked(
        "Drawing the other plates",
        &app.ctx,
        move |_| crate::supports::plate_look(&plate.scene, &plate.placements, &raft, size),
    ));
}

/// Whether another plate's supports and rafts are still being built (or
/// wait to be): its look is not yet as the plate is.
pub fn looks_pending(app: &App) -> bool {
    if app.plates.count() < 2 {
        return false;
    }
    let size = plate_size(app);
    app.plate_looks.job.is_some()
        || app.plates.parked().any(|(i, p)| {
            app.plate_looks
                .made
                .get(&i)
                .is_none_or(|(k, _)| !k.matches(p, &app.supports.raft, size))
        })
}

/// The other plates' plates, for the 3-D view.
pub fn other_plates(app: &App) -> Vec<OtherPlate> {
    (0..app.plates.count())
        .filter(|&i| i != app.plates.current)
        .map(|i| OtherPlate {
            offset: offset(app, i),
            plate_color: dim(color::plate()),
            grid_color: dim(color::plate_grid()),
        })
        .collect()
}

/// What the other plates hold, dimmed, and a line round the live plate,
/// for the 3-D view. Nothing with a single plate.
pub fn draw_items(app: &mut App) -> Vec<DrawItem> {
    if app.plates.count() < 2 {
        return Vec::new();
    }
    let item = |mesh: Arc<Mesh>, transform: Mat4, color: [f32; 4]| DrawItem {
        mesh,
        transform,
        color,
        unlit: false,
        // The section and the layer shown are the live plate's.
        ignore_clip: true,
        lines: false,
        tint_overhangs: false,
        casts_shadow: false,
        marks_outside: false,
    };
    let mut items = Vec::new();
    for (i, p) in app.plates.parked() {
        let [x, y] = offset(app, i);
        let at = Mat4::translation(Vec3::new(x, y, 0.0));
        for o in p.scene.objects.iter().filter(|o| o.visible) {
            let color = match o.kind {
                ObjectKind::Model => color::model(),
                ObjectKind::Support => color::support(),
                ObjectKind::Raft => color::raft(),
                ObjectKind::Hole => continue,
            };
            items.push(item(o.mesh.clone(), at * o.transform, dim(color)));
        }
        if let Some((_, [supports, rafts])) = app.plate_looks.made.get(&i) {
            if let Some(m) = supports {
                items.push(item(m.clone(), at, dim(color::support())));
            }
            if let Some(m) = rafts {
                items.push(item(m.clone(), at, dim(color::raft())));
            }
        }
    }
    let size = plate_size(app);
    let outline = match &app.plate_looks.outline {
        Some((s, m)) if *s == size => m.clone(),
        _ => {
            let m = Arc::new(outline_mesh(size));
            app.plate_looks.outline = Some((size, m.clone()));
            m
        }
    };
    // The live plate's line; while models are dragged over another plate,
    // that plate's instead: where they land if let go.
    let lit = app
        .plate_drop
        .filter(|&i| i != app.plates.current && i < app.plates.count());
    items.push(DrawItem {
        lines: true,
        unlit: true,
        color: if lit.is_some() {
            dim(color::live_plate())
        } else {
            color::live_plate()
        },
        ..item(outline.clone(), Mat4::IDENTITY, [0.0; 4])
    });
    if let Some(i) = lit {
        let [x, y] = offset(app, i);
        items.push(DrawItem {
            lines: true,
            unlit: true,
            color: color::live_plate(),
            ..item(outline, Mat4::translation(Vec3::new(x, y, 0.0)), [0.0; 4])
        });
    }
    items
}

/// A line just outside the plate's edge, as line pieces.
fn outline_mesh(size: [f64; 2]) -> Mesh {
    let (x, y) = ((size[0] / 2.0 + 1.0) as f32, (size[1] / 2.0 + 1.0) as f32);
    let z = 0.05;
    let c = [[-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]];
    let mut positions = Vec::with_capacity(8);
    for k in 0..4 {
        positions.push(c[k]);
        positions.push(c[(k + 1) % 4]);
    }
    Mesh::new(positions, Vec::new())
}

/// The box round plate `i` and what is on it, where it is drawn.
fn plate_box(app: &App, i: usize) -> Aabb {
    let size = plate_size(app);
    let [x, y] = offset(app, i);
    let mut b = Aabb {
        min: Vec3::new(x - size[0] / 2.0, y - size[1] / 2.0, 0.0),
        max: Vec3::new(x + size[0] / 2.0, y + size[1] / 2.0, 0.0),
    };
    let scene = app.plates.slots[i]
        .as_ref()
        .map_or(&app.scene, |p| &p.scene);
    let models = scene.bounds();
    if !models.is_empty() && models.max.x.is_finite() {
        let shift = Vec3::new(x, y, 0.0);
        b = b.union(Aabb {
            min: models.min + shift,
            max: models.max + shift,
        });
    }
    b
}

/// Where along the ray `o + t·dir` it first meets `b` (`None`: it misses).
fn ray_box(o: Vec3, dir: Vec3, b: &Aabb) -> Option<f64> {
    let (mut lo, mut hi) = (0.0f64, f64::INFINITY);
    for a in 0..3 {
        if dir[a].abs() < 1e-12 {
            if o[a] < b.min[a] || o[a] > b.max[a] {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((b.min[a] - o[a]) / dir[a], (b.max[a] - o[a]) / dir[a]);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    (lo <= hi).then_some(lo)
}

/// How far along the ray `o + t·dir` it meets the live plate's floor.
pub fn live_floor_at(app: &App, o: Vec3, dir: Vec3) -> Option<f64> {
    let size = plate_size(app);
    let floor = Aabb {
        min: Vec3::new(-size[0] / 2.0, -size[1] / 2.0, -0.01),
        max: Vec3::new(size[0] / 2.0, size[1] / 2.0, 0.01),
    };
    ray_box(o, dir, &floor)
}

/// The other plate the ray `o + t·dir` meets first (its plate or one of
/// its models), with how far along the ray.
pub fn plate_at(app: &App, o: Vec3, dir: Vec3) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (i, p) in app.plates.parked() {
        let [x, y] = offset(app, i);
        let shift = Mat4::translation(Vec3::new(x, y, 0.0));
        let size = plate_size(app);
        let floor = Aabb {
            min: Vec3::new(x - size[0] / 2.0, y - size[1] / 2.0, -0.01),
            max: Vec3::new(x + size[0] / 2.0, y + size[1] / 2.0, 0.01),
        };
        let objects = p
            .scene
            .objects
            .iter()
            .filter(|o| o.visible && o.kind != ObjectKind::Hole)
            .map(|ob| ob.mesh.bounds_transformed(&(shift * ob.transform)));
        for b in std::iter::once(floor).chain(objects) {
            if let Some(t) = ray_box(o, dir, &b)
                && best.is_none_or(|(_, bt)| t < bt)
            {
                best = Some((i, t));
            }
        }
    }
    best
}

/// A camera at the current angle framing `b`.
fn framing(app: &App, b: Aabb) -> Option<crate::viewport::Camera> {
    let vp = app.viewport.as_ref()?;
    let mut c = vp.camera;
    let aspect = app.view_rect.map_or(1.6, |r| {
        f64::from(r.width()) / f64::from(r.height().max(1.0))
    });
    c.target = b.center();
    c.distance = crate::view_tools::frame_distance(&c, b, aspect);
    Some(c)
}

/// The camera to frame `b`: a short glide, or at once with less motion.
fn glide_to(app: &mut App, b: Aabb) {
    app.actual_size = false;
    let Some(to) = framing(app, b) else { return };
    let at_once = app.settings.prefs.reduce_motion;
    if let Some(vp) = &mut app.viewport {
        if at_once {
            vp.camera = to;
        } else {
            app.camera_move = Some(crate::view_tools::CameraMove::new(vp.camera, to));
        }
    }
}

/// Make plate `i` the live one, the camera following it there.
pub fn activate(app: &mut App, i: usize) {
    if i == app.plates.current || i >= app.plates.count() {
        return;
    }
    // The new plate comes to the middle of the world: the camera moves
    // with it, so the view stays still, then glides to frame it.
    let [x, y] = offset(app, i);
    if let Some(vp) = &mut app.viewport {
        vp.camera.target = vp.camera.target - Vec3::new(x, y, 0.0);
    }
    app.camera_move = None;
    crate::plates::switch(app, i);
    let b = plate_box(app, i);
    glide_to(app, b);
}

/// The next plate (`step` 1) or the one before (−1), round the end.
pub fn step(app: &mut App, step: isize) {
    let n = app.plates.count() as isize;
    if n > 1 {
        let i = (app.plates.current as isize + step).rem_euclid(n);
        activate(app, i as usize);
    }
}

/// The camera at its angle framing every plate.
pub fn fit_all(app: &mut App) {
    let b = (0..app.plates.count())
        .map(|i| plate_box(app, i))
        .fold(Aabb::EMPTY, Aabb::union);
    glide_to(app, b);
}

/// Each plate's number (and name) under its front edge, the live one in
/// the accent colour; clicking one makes it live. Only with two plates or
/// more.
pub fn labels(app: &mut App, ui: &egui::Ui, rect: egui::Rect) {
    let n = app.plates.count();
    if n < 2 {
        return;
    }
    let Some(vp) = &app.viewport else { return };
    let aspect = f64::from(rect.width()) / f64::from(rect.height().max(1.0));
    let size = plate_size(app);
    let mut picked = None;
    for i in 0..n {
        let [x, y] = offset(app, i);
        let front = Vec3::new(x, y - size[1] / 2.0 - 0.04 * size[1], 0.0);
        let Some(ndc) = vp.camera.project(front, aspect) else {
            continue;
        };
        let at = egui::pos2(
            rect.left() + ((ndc[0] + 1.0) / 2.0) as f32 * rect.width(),
            rect.top() + ((1.0 - ndc[1]) / 2.0) as f32 * rect.height(),
        );
        if !rect.contains(at) {
            continue;
        }
        let text = crate::plates::label(app, i);
        let live = i == app.plates.current;
        let color = if live { color::ACCENT } else { color::muted() };
        let font = egui::FontId::proportional(14.0);
        let shown = ui
            .painter()
            .text(at, egui::Align2::CENTER_TOP, &text, font, color);
        if !live {
            let r = ui
                .interact(
                    shown.expand(4.0),
                    egui::Id::unique(("plate_label", i)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::trf("Work on plate {}", &[&(i + 1)]));
            if r.clicked() {
                picked = Some(i);
            }
        }
    }
    if let Some(i) = picked {
        activate(app, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_tests::Harness;
    use eframe::egui::{Key, Modifiers};

    /// Frames until the other plates' supports are drawn.
    fn wait_for_looks(h: &mut Harness) {
        h.settle();
        let t0 = std::time::Instant::now();
        while looks_pending(&h.app) {
            assert!(
                t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
                "other plates never drawn"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step(Vec::new());
        }
        h.step(Vec::new());
    }

    /// Two plates, a T on the first and a block on the second; the first
    /// is live.
    fn two_plates() -> Harness {
        let mut h = Harness::new();
        h.add_tee();
        crate::plates::add(&mut h.app);
        h.add_block([20.0, 20.0, 10.0]);
        crate::plates::switch(&mut h.app, 0);
        h.settle();
        h
    }

    #[test]
    fn plates_lie_apart_with_room_between() {
        for size in [[218.88, 122.88], [100.0, 200.0], [10.0, 10.0]] {
            let g = gap(size);
            for n in 1..=10 {
                let at: Vec<[f64; 2]> = (0..n).map(|i| place(i, n, size)).collect();
                assert_eq!(at[0], [0.0, 0.0]);
                for i in 0..n {
                    for j in 0..i {
                        let dx = (at[i][0] - at[j][0]).abs() - size[0];
                        let dy = (at[i][1] - at[j][1]).abs() - size[1];
                        assert!(
                            dx.max(dy) >= g - 1e-9,
                            "plates {i} and {j} of {n} closer than {g} mm: {at:?}"
                        );
                    }
                }
                // A row up to three, then a grid about as wide as deep.
                let cols = columns(n);
                assert!(
                    (n <= 3 && cols == n) || (cols * cols >= n && (cols - 1) * (cols - 1) < n),
                    "{n} plates in rows of {cols}"
                );
            }
        }
    }

    #[test]
    fn the_other_plates_are_dimmed_and_the_live_one_is_not() {
        let mut h = two_plates();
        let size = [h.app.printer.size_x_mm, h.app.printer.size_y_mm];
        let others = other_plates(&h.app);
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].plate_color, dim(color::plate()));
        assert_eq!(others[0].grid_color, dim(color::plate_grid()));
        assert_eq!(others[0].offset, [size[0] + gap(size), 0.0]);
        assert_ne!(dim(color::model()), color::model());
        let dimmed = draw_items(&mut h.app);
        // The block on plate 2, dimmed, where plate 2 is drawn.
        let block = dimmed
            .iter()
            .find(|d| d.color == dim(color::model()))
            .expect("plate 2's block drawn dimmed");
        let x = block
            .transform
            .transform_point(Vec3::new(10.0, 10.0, 0.0))
            .x;
        assert!((x - others[0].offset[0]).abs() < size[0] / 2.0, "{x}");
        // Nothing of the live plate is dimmed.
        let live = h.app.draw_items();
        assert!(live.iter().all(|d| d.color != dim(color::model())));
        // The other way round once plate 2 is live.
        activate(&mut h.app, 1);
        let others = other_plates(&h.app);
        assert_eq!(others[0].offset, [-(size[0] + gap(size)), 0.0]);
        let dimmed = draw_items(&mut h.app);
        assert!(dimmed.iter().any(|d| d.color == dim(color::model())));
        // With one plate, nothing extra.
        crate::plates::delete(&mut h.app, 0);
        assert!(other_plates(&h.app).is_empty());
        assert!(draw_items(&mut h.app).is_empty());
    }

    #[test]
    fn clicking_a_dimmed_plate_or_its_label_makes_it_live() {
        let mut h = two_plates();
        fit_all(&mut h.app);
        h.settle();
        let [x, y] = offset(&h.app, 1);
        let size = [h.app.printer.size_x_mm, h.app.printer.size_y_mm];
        // An empty corner of plate 2.
        let corner = Vec3::new(x + size[0] * 0.35, y + size[1] * 0.3, 0.0);
        h.click_at(h.project(corner));
        assert_eq!(h.app.plates.current, 1);
        assert!(h.app.selection().is_empty(), "the click selected nothing");
        // The view now frames plate 2; back to all of them, then to
        // plate 1 by its label.
        fit_all(&mut h.app);
        h.settle();
        let label = h
            .texts()
            .into_iter()
            .find(|(t, _, _)| t == "Plate 1")
            .map(|(_, r, _)| r)
            .expect("plate 1's label");
        h.click_at(label.center());
        assert_eq!(h.app.plates.current, 0);
        // A click on the live plate's own empty floor stays on it.
        h.settle();
        h.click_at(h.project(Vec3::new(-size[0] * 0.4, size[1] * 0.4, 0.0)));
        assert_eq!(h.app.plates.current, 0);
    }

    #[test]
    fn keys_go_from_plate_to_plate() {
        let mut h = two_plates();
        h.key(Modifiers::NONE, Key::CloseBracket);
        assert_eq!(h.app.plates.current, 1);
        h.key(Modifiers::NONE, Key::CloseBracket);
        assert_eq!(h.app.plates.current, 0, "round the end");
        h.key(Modifiers::NONE, Key::OpenBracket);
        assert_eq!(h.app.plates.current, 1);
    }

    #[test]
    fn agents_list_open_and_show_all_plates() {
        let mut h = two_plates();
        let v = h.agent_ok("plates", serde_json::json!({}));
        assert_eq!(v["current"], 1);
        assert_eq!(v["plates"][1]["models"], 1);
        assert_eq!(v["plates"][0]["drawn_at_mm"], serde_json::json!([0.0, 0.0]));
        let v = h.agent_ok("plates", serde_json::json!({"action": "open", "plate": 2}));
        assert_eq!(v["current"], 2);
        assert_eq!(h.app.plates.current, 1);
        assert!(
            h.agent("plates", serde_json::json!({"action": "open", "plate": 3}))
                .is_err()
        );
        h.agent_ok("plates", serde_json::json!({"action": "show_all"}));
        h.settle();
        // Both plates' middles in the view.
        let view = h.app.view_rect.expect("view");
        for i in 0..2 {
            let [x, y] = offset(&h.app, i);
            assert!(
                view.contains(h.project(Vec3::new(x, y, 0.0))),
                "plate {i} in view"
            );
        }
        let v = h.agent_ok("plates", serde_json::json!({"action": "previous"}));
        assert_eq!(v["current"], 1);
    }

    /// With the view gliding, as a person has it: an agent's wait lasts
    /// until the glide ends, so its screenshot shows every plate.
    #[test]
    fn an_agent_waits_for_the_view_to_glide_to_all_plates() {
        let mut h = two_plates();
        h.app.settings.prefs.reduce_motion = false;
        h.agent_ok("plates", serde_json::json!({"action": "show_all"}));
        assert!(
            crate::agent::tools::running(&h.app).contains(&"Moving the view".to_string()),
            "a glide counts as busy"
        );
        h.settle();
        assert!(h.app.camera_move.is_none(), "the glide ended");
        let view = h.app.view_rect.expect("view");
        for i in 0..2 {
            let [x, y] = offset(&h.app, i);
            assert!(
                view.contains(h.project(Vec3::new(x, y, 0.0))),
                "plate {i} in view"
            );
        }
    }

    /// Going from plate to plate changes nothing the project file holds:
    /// a saved project stays saved (supports, rafts and all), as saved
    /// and as opened again; a real change still counts.
    #[test]
    fn switching_plates_leaves_a_saved_project_saved() {
        let mut h = two_plates();
        for i in [1, 0] {
            activate(&mut h.app, i);
            h.settle();
            // A ball: it needs supports and a raft.
            h.add_mesh(rs_mesh::shapes::sphere(6.0, 24));
            h.settle();
            h.agent_ok("press_key", serde_json::json!({"keys": "P"}));
            h.settle();
            assert!(
                !h.app.scene.supports.is_empty(),
                "plate {} supported",
                i + 1
            );
        }
        let dir = std::env::temp_dir().join(format!("rs-plate-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.rsproj");
        h.agent_ok("save_project", serde_json::json!({"path": path}));
        let unsaved = |h: &Harness| crate::tabs::unsaved(&h.app, h.app.tabs.current);
        assert!(!unsaved(&h), "saved");
        for i in [1, 0, 1] {
            activate(&mut h.app, i);
            h.settle();
            assert!(!unsaved(&h), "after going to plate {}", i + 1);
        }

        let mut opened = Harness::new();
        opened.agent_ok("open_files", serde_json::json!({"paths": [path]}));
        opened.settle();
        assert!(!unsaved(&opened), "opened");
        for i in [1, 0, 1] {
            activate(&mut opened.app, i);
            opened.settle();
            assert!(!unsaved(&opened), "opened, after going to plate {}", i + 1);
        }

        // A real change still counts, and stays counted from plate to plate.
        opened.add_block([10.0, 10.0, 10.0]);
        opened.settle();
        assert!(unsaved(&opened), "a new model is unsaved");
        activate(&mut opened.app, 0);
        opened.settle();
        assert!(unsaved(&opened), "still unsaved on another plate");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn p_changes_only_the_live_plate() {
        let mut h = Harness::new();
        h.add_tee();
        crate::plates::add(&mut h.app);
        h.add_tee();
        let before: Vec<Mat4> = h.app.scene.objects.iter().map(|o| o.transform).collect();
        crate::plates::switch(&mut h.app, 0);
        h.settle();
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        assert!(!h.app.scene.supports.is_empty(), "the live plate supported");
        let parked = h.app.plates.slots[1].as_ref().expect("plate 2 parked");
        assert!(parked.scene.supports.is_empty(), "plate 2 untouched");
        let after: Vec<Mat4> = parked.scene.objects.iter().map(|o| o.transform).collect();
        assert_eq!(after, before);
    }

    /// Three plates in either look, saved when `RS_UI_PICTURES` is set:
    /// the live plate as always, the others dimmed with their supports.
    #[test]
    fn three_plates_in_light_and_dark() {
        let mut h = Harness::new();
        let ctx = h.ctx.clone();
        let a = h.add_tee();
        crate::supports::start_auto(&mut h.app, &ctx, &[a]);
        h.settle();
        crate::plates::add(&mut h.app);
        h.add_block([30.0, 20.0, 15.0]);
        crate::plates::add(&mut h.app);
        let c = h.add_tee();
        crate::supports::start_auto(&mut h.app, &ctx, &[c]);
        h.settle();
        activate(&mut h.app, 0);
        for dark in [false, true] {
            h.mac_dark(dark);
            fit_all(&mut h.app);
            wait_for_looks(&mut h);
            assert!(
                h.app
                    .plate_looks
                    .made
                    .get(&2)
                    .is_some_and(|(_, l)| l[0].is_some()),
                "plate 3's supports drawn"
            );
            let name = if dark {
                "all-plates-dark"
            } else {
                "all-plates-light"
            };
            let Some(px) = h.picture(name) else { return };
            // The other plates dimmed: their plate colour shows.
            let c = dim(color::plate()).map(|v| (v * 255.0).round() as u8);
            let near = |p: &&[u8; 4]| (0..3).all(|k| p[k].abs_diff(c[k]) <= 8);
            assert!(
                px.iter().filter(near).count() > 1000,
                "the other plates drawn dimmed"
            );
        }
    }
}
