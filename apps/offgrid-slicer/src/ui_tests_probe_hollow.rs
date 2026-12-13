//! Adversarial probes of hollowing, keep-solid areas, drain holes and
//! suction cups through the whole app (test campaign, angle "hollow").
//! Tests that expose a real bug are `#[ignore = "bug: HOLLOW-n"]`; the
//! rest are coverage.

use eframe::egui::{Key, Modifiers};
use rs_mesh::{Mesh, Vec3};
use rs_scene::ObjectKind;
use serde_json::json;

use crate::ui_tests::Harness;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Hollow model `id` with the panel's settings and wait for it.
fn hollow(h: &mut Harness, id: u64) {
    h.app.click_select(id, false);
    h.step(Vec::new());
    let ctx = h.ctx.clone();
    crate::panels::start_hollow(&mut h.app, &ctx, id);
    h.settle();
}

/// Keep-solid areas on the plate's models.
fn blockers(h: &Harness) -> usize {
    h.app
        .scene
        .objects
        .iter()
        .map(|o| o.hollow_blockers.len())
        .sum()
}

fn hollowed(h: &Harness, id: u64) -> bool {
    h.app
        .scene
        .object(id)
        .is_some_and(|o| o.hollow_inner.is_some())
}

/// The cavity surface of `id` on the plate.
fn world_inner(h: &Harness, id: u64) -> Mesh {
    let o = h.app.scene.object(id).unwrap();
    o.hollow_inner.as_ref().unwrap().transformed(&o.transform)
}

fn holes_of(h: &Harness, id: u64) -> Vec<u64> {
    h.app
        .children_of(id)
        .into_iter()
        .filter(|c| {
            h.app
                .scene
                .object(*c)
                .is_some_and(|o| o.kind == ObjectKind::Hole)
        })
        .collect()
}

fn slice_volume(h: &mut Harness) -> f64 {
    h.app.changed();
    let ctx = h.ctx.clone();
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.agent_ok("wait_until_idle", json!({}));
    h.settle();
    let s = h
        .app
        .sliced
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", h.app.message));
    s.volume_mm3
}

fn lift(h: &mut Harness, id: u64, z: f64) {
    let p = h.app.placements[&id].pos;
    place(h, id, p[0], p[1], z);
}

fn place(h: &mut Harness, id: u64, x: f64, y: f64, z: f64) {
    let mut p = h.app.placements[&id];
    p.pos = [x, y, z];
    h.app.placements.insert(id, p);
    h.app.apply_placement(id);
    h.app.changed();
}

/// Hollow, undo, redo, Make solid, undo: each one step, the cavity comes
/// and goes with it.
#[test]
fn hollow_and_make_solid_undo_and_redo() {
    let mut h = Harness::new();
    let id = h.add_block([24.0, 24.0, 24.0]);
    hollow(&mut h, id);
    assert!(hollowed(&h, id));
    h.key(Modifiers::COMMAND, Key::Z);
    assert!(!hollowed(&h, id));
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert!(hollowed(&h, id));
    h.click("Hollow and drain holes");
    h.click("Make solid");
    assert!(!hollowed(&h, id));
    h.key(Modifiers::COMMAND, Key::Z);
    assert!(hollowed(&h, id));
}

/// Hollowing the slice: a 20 mm block printed solid, then hollowed with
/// 2 mm walls and drained, loses the cavity (16³ mm³) from its resin.
#[test]
fn hollowing_cuts_the_resin_by_the_cavity() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    lift(&mut h, id, 5.0);
    let solid = slice_volume(&mut h);
    hollow(&mut h, id);
    crate::panels::auto_drain_holes(&mut h.app, id);
    let holes = holes_of(&h, id).len();
    let hollow_ml = slice_volume(&mut h);
    let wall = h.app.hollow.wall_mm;
    let cavity = (20.0 - 2.0 * wall).powi(3);
    eprintln!(
        "solid {solid:.0} mm³, hollow {hollow_ml:.0} mm³ ({holes} holes), cavity {cavity:.0} mm³"
    );
    assert!((solid - 8000.0).abs() < 0.03 * 8000.0, "{solid}");
    let dropped = solid - hollow_ml;
    assert!(
        (dropped - cavity).abs() < 0.05 * cavity,
        "dropped {dropped} vs {cavity}"
    );
    // No suction cup, no trapped resin once drained above the plate.
    assert_eq!(h.check_cups(), 0);
}

/// Scaling a hollowed model scales its cavity with it, so its walls no
/// longer have the thickness it was hollowed with: at half size a 2 mm
/// wall prints 1 mm, at 3× tall the floor and ceiling print 6 mm. Nothing
/// says to hollow again.
#[test]
fn scaling_a_hollowed_model_keeps_its_wall() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    hollow(&mut h, id);
    let wall = h.app.hollow.wall_mm;
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [0.5, 0.5, 0.5]}),
    );
    h.settle();
    let outer = h.app.scene.object(id).unwrap().world_bounds();
    let inner = world_inner(&h, id).bounds();
    let side = inner.min.x - outer.min.x;
    let said = h.app.message.clone();
    eprintln!("after scaling to 0.5: wall {side:.2} mm (hollowed at {wall}), message {said:?}");
    assert!(
        (side - wall).abs() < 0.2,
        "the wall is now {side} mm, not {wall}"
    );
}

/// Drain holes placed after the wall setting changed use the new setting
/// for their depth, not the wall the model was hollowed with: hollowed at
/// 4 mm, a hole placed with the field at 1 mm is 2 mm deep and stops in
/// the wall.
#[test]
fn a_new_drain_hole_goes_through_the_wall_the_model_has() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    h.app.hollow.wall_mm = 4.0;
    hollow(&mut h, id);
    h.app.hollow.wall_mm = 1.0;
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = b.center();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, c.y, c.z), Vec3::X);
    h.check_cups();
    let problems = crate::model_ops::current_hole_problems(&h.app).to_vec();
    eprintln!("hole placed after the wall field changed: {problems:?}");
    assert!(problems.is_empty(), "{problems:?}");
}

/// Keep-solid areas are part of the model's state: undo takes a new one
/// away.
#[test]
fn keep_solid_areas_undo() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    crate::panels::add_blocker(&mut h.app, id, v(10.0, 10.0, 20.0));
    assert_eq!(blockers(&h), 1);
    h.key(Modifiers::COMMAND, Key::Z);
    assert!(
        blockers(&h) == 0,
        "undo left the keep-solid area; the step undone was {:?}",
        h.app.history().last()
    );
}

/// Keep-solid areas are saved with the project, and go with a copy of
/// the model.
#[test]
fn keep_solid_areas_are_saved_with_the_project() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    crate::panels::add_blocker(&mut h.app, id, v(10.0, 10.0, 20.0));
    let dir = std::env::temp_dir().join(format!("rs-probe-hollow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("blockers.rsproj");
    h.agent_ok("save_project", json!({"path": path}));
    // Opened again in a fresh app (as after a restart).
    let mut again = Harness::new();
    again.app.open_project(&path);
    again.step(Vec::new());
    let kept = blockers(&again);
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(kept, 1, "the keep-solid area was not saved");
}

/// Keep-solid areas go with their model when it is deleted, and a new
/// model does not inherit any.
#[test]
fn keep_solid_areas_do_not_carry_over_to_a_new_scene() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    crate::panels::add_blocker(&mut h.app, id, v(10.0, 10.0, 20.0));
    h.app.click_select(id, false);
    h.key(Modifiers::NONE, Key::Delete);
    assert!(h.app.scene.object(id).is_none());
    let after_delete = blockers(&h);
    h.app.new_scene();
    let fresh = h.add_block([20.0, 20.0, 20.0]);
    let inherited = h.app.scene.object(fresh).unwrap().hollow_blockers.len();
    eprintln!(
        "keep-solid areas after deleting the model: {after_delete}; new model {fresh} \
         (old {id}) inherits {inherited}"
    );
    assert_eq!(after_delete, 0);
    assert_eq!(inherited, 0);
}

/// "Add drain holes automatically" on a hollowed model standing on the
/// plate drills straight down through the floor, where the plate closes
/// every hole: the cavity stays sealed, and the checks then say no drain
/// hole reaches it. The suction-cup vent avoids the plate; the automatic
/// holes do not, and say nothing.
#[test]
fn automatic_drain_holes_on_the_plate_drain() {
    let mut h = Harness::new();
    let id = h.add_block([24.0, 24.0, 24.0]);
    hollow(&mut h, id);
    crate::panels::auto_drain_holes(&mut h.app, id);
    let n = holes_of(&h, id).len();
    let cups = h.check_cups();
    let checks = crate::panels::export_checks(&mut h.app);
    eprintln!(
        "{n} automatic holes, {cups} cup(s), message {:?}, checks {checks:#?}",
        h.app.message
    );
    assert!(n > 0);
    assert_eq!(cups, 0, "the plate seals the automatic holes");
}

/// On a model raised on supports, every automatic drain hole opens the
/// hollow inside, as the hole finder judges it. Today the holes sit in a
/// row on the cavity floor's rim, against a side wall, and the finder
/// calls two of three "18.8 mm short" (the cavity does drain).
#[test]
fn automatic_drain_holes_on_a_raised_model_open_the_cavity() {
    let mut h = Harness::new();
    let id = h.add_block([24.0, 24.0, 24.0]);
    lift(&mut h, id, 5.0);
    hollow(&mut h, id);
    crate::panels::auto_drain_holes(&mut h.app, id);
    let cups = h.check_cups();
    let problems = crate::model_ops::current_hole_problems(&h.app).to_vec();
    for c in holes_of(&h, id) {
        let a = rs_hollow::hole_axis(&h.app.scene.object(c).unwrap().world_mesh()).unwrap();
        eprintln!(
            "auto hole {c}: {:?} -> {:?} r {:.2}",
            a.start, a.end, a.radius
        );
    }
    eprintln!("cups {cups}, problems {problems:?}");
    assert_eq!(cups, 0);
    assert!(problems.is_empty(), "{problems:?}");
}

/// Drain holes follow their model when it moves, turns and scales evenly,
/// and keep opening its cavity.
#[test]
fn drain_holes_follow_move_turn_and_even_scale() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    hollow(&mut h, id);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = b.center();
    crate::panels::add_drain_hole(&mut h.app, id, v(c.x, c.y, b.min.z), -Vec3::Z);
    assert_eq!(
        h.check_cups(),
        0,
        "{:?}",
        crate::model_ops::current_cups(&h.app)
    );
    for place in [
        json!({"id": id, "position": [40.0, 30.0, 5.0]}),
        json!({"id": id, "rotation": [0.0, 0.0, 90.0]}),
        json!({"id": id, "rotation": [30.0, 20.0, 90.0]}),
        json!({"id": id, "scale": [1.5, 1.5, 1.5]}),
    ] {
        h.agent_ok("set_model_placement", place.clone());
        h.settle();
        let problems = crate::model_ops::current_hole_problems(&h.app).to_vec();
        h.check_cups();
        let problems2 = crate::model_ops::current_hole_problems(&h.app).to_vec();
        assert!(
            problems.is_empty() && problems2.is_empty(),
            "{place}: {problems2:?}"
        );
        let hole = holes_of(&h, id)[0];
        let st = h.agent_ok("get_state", json!({}));
        let listed = st["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == hole && m["drain_hole"].is_object());
        assert!(listed, "{place}: the hole is not listed as a drain hole");
    }
}

/// Stretched in one direction, a round drain hole turns oval: it drops
/// out of the model's hole list, of the agent's drain_hole entries, of the
/// hole finder and of the plug maker, but still cuts the print.
#[test]
fn drain_holes_survive_an_uneven_scale() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    hollow(&mut h, id);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = b.center();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, c.y, b.min.z + 6.0), Vec3::X);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.0, 2.0, 1.0]}),
    );
    h.settle();
    let hole = holes_of(&h, id)[0];
    let st = h.agent_ok("get_state", json!({}));
    let entry = st["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == hole)
        .cloned()
        .unwrap();
    eprintln!("after stretching: {entry}");
    assert_eq!(
        crate::model_ops::drain_holes(&h.app, id).len(),
        1,
        "plugs skip it"
    );
    assert!(entry["drain_hole"].is_object(), "{entry}");
}

/// Delete one drain hole as a person or agent does (right-click on it,
/// "Delete drain hole"); undo brings it back on its model.
#[test]
fn delete_a_drain_hole_and_undo() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = b.center();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, c.y, c.z - 4.0), Vec3::X);
    let hole = holes_of(&h, id)[0];
    let cam = &mut h.app.viewport.as_mut().unwrap().camera;
    cam.set_view(60.0, 30.0);
    cam.target = c;
    cam.distance = 90.0;
    h.step(Vec::new());
    let st = h.agent_ok("get_state", json!({}));
    let at = st["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == hole)
        .map(|m| m["drain_hole"]["entry_on_screen"].clone())
        .unwrap();
    assert!(at.is_array(), "{st}");
    h.agent_ok("click", json!({"x": at[0], "y": at[1], "button": "right"}));
    h.agent_ok("click", json!({"name": "Delete drain hole"}));
    assert!(h.app.scene.object(hole).is_none());
    assert!(h.app.scene.object(id).is_some());
    h.key(Modifiers::COMMAND, Key::Z);
    assert!(h.app.scene.object(hole).is_some());
    assert_eq!(h.app.scene.attached.get(&hole), Some(&id));
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert!(h.app.scene.object(hole).is_none());
}

/// A drain hole made with the wall at its largest (10 mm) and the "Past
/// the wall" field at its largest (40 mm) is 50 mm deep, beyond the
/// 40 mm the hole's own Depth field allows.
#[test]
fn a_new_drain_hole_keeps_to_the_depth_limit() {
    let mut h = Harness::new();
    let id = h.add_block([60.0, 60.0, 60.0]);
    h.app.hollow.wall_mm = crate::limits::HOLLOW_WALL_MM.max;
    h.app.hollow.drain_penetration_mm = crate::limits::DRAIN_DEPTH_MM.max;
    let b = h.app.scene.object(id).unwrap().world_bounds();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, 30.0, 30.0), Vec3::X);
    let hole = holes_of(&h, id)[0];
    let s = crate::copy_settings::hole_settings(&h.app.scene.object(hole).unwrap().world_mesh())
        .unwrap();
    eprintln!("new hole depth {} mm", s.depth_mm);
    assert!(s.depth_mm <= rs_hollow::MAX_HOLE_DEPTH_MM + 1e-6, "{s:?}");
}

/// "Inside: Grid walls" (and the other hollow insides) in Print settings
/// leave the inside of every model unlit: resin is trapped in a closed
/// skin exactly as in a hollowed model with no drain hole, yet no check
/// warns and the suction-cup finder sees a solid model.
#[test]
fn a_hollow_inside_from_print_settings_warns_of_trapped_resin() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    let solid = slice_volume(&mut h);
    h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Grid;
    let grid = slice_volume(&mut h);
    let cups = h.check_cups();
    let checks = crate::panels::export_checks(&mut h.app);
    eprintln!("solid {solid:.0} mm³, grid inside {grid:.0} mm³, cups {cups}, checks {checks:?}");
    assert!(
        grid < 0.8 * solid,
        "the inside is not hollow: {grid} vs {solid}"
    );
    assert!(
        checks.iter().any(|c| c.contains("trap")) || cups > 0,
        "no warning of trapped resin: {checks:?}"
    );
}

/// An upright open box on the plate is a suction cup (it seals against the
/// film every layer); the Export checks and the agent's warnings say so;
/// "Add drain hole to cup 1" vents it in one undo step.
#[test]
fn an_open_box_is_a_suction_cup_until_vented() {
    let mut h = Harness::new();
    let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 2.0));
    for (a, b) in [
        (v(0.0, 0.0, 2.0), v(2.0, 20.0, 12.0)),
        (v(18.0, 0.0, 2.0), v(20.0, 20.0, 12.0)),
        (v(2.0, 0.0, 2.0), v(18.0, 2.0, 12.0)),
        (v(2.0, 18.0, 2.0), v(18.0, 20.0, 12.0)),
    ] {
        m.append(&rs_mesh::cuboid(a, b));
    }
    let id = h.add_mesh(m);
    lift(&mut h, id, 5.0);
    assert_eq!(h.check_cups(), 1);
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        checks.iter().any(|c| c.contains("suction cup")),
        "{checks:?}"
    );
    let st = h.agent_ok("get_state", json!({}));
    assert!(
        st["warnings"].to_string().contains("suction"),
        "{}",
        st["warnings"]
    );
    h.click("Add drain hole to cup 1");
    assert_eq!(h.check_cups(), 0, "{:?}", h.app.message);
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.check_cups(), 1);
}

/// Open shapes raised on supports raise no suction-cup alarm: a tube, a
/// torus, an upside-down box.
#[test]
fn open_shapes_raised_raise_no_alarm() {
    let mut h = Harness::new();
    let square = |c: f64, r: f64| {
        vec![
            [c - r, c - r],
            [c + r, c - r],
            [c + r, c + r],
            [c - r, c + r],
        ]
    };
    let tube = rs_mesh::shapes::extrude(&[square(10.0, 10.0), square(10.0, 8.0)], 20.0);
    let a = h.add_mesh(tube);
    place(&mut h, a, 40.0, 30.0, 5.0);
    let t = h.add_mesh(rs_mesh::shapes::torus(12.0, 3.0, 48));
    place(&mut h, t, 80.0, 30.0, 5.0);
    let mut cup = rs_mesh::cuboid(v(0.0, 0.0, 10.0), v(20.0, 20.0, 12.0));
    for (lo, hi) in [
        (v(0.0, 0.0, 0.0), v(2.0, 20.0, 10.0)),
        (v(18.0, 0.0, 0.0), v(20.0, 20.0, 10.0)),
        (v(2.0, 0.0, 0.0), v(18.0, 2.0, 10.0)),
        (v(2.0, 18.0, 0.0), v(18.0, 20.0, 10.0)),
    ] {
        cup.append(&rs_mesh::cuboid(lo, hi));
    }
    let c = h.add_mesh(cup);
    place(&mut h, c, 120.0, 30.0, 5.0);
    let n = h.check_cups();
    assert_eq!(n, 0, "{:?}", crate::model_ops::current_cups(&h.app));
}

/// A hollowing grid over the limit (a model larger than the plate at the
/// finest precision) fails with a message a person can act on.
#[test]
fn a_too_fine_hollowing_says_what_to_do_in_plain_words() {
    let mut h = Harness::new();
    let id = h.add_block([300.0, 200.0, 20.0]);
    h.app.hollow.precision_mm = Some(crate::limits::HOLLOW_PRECISION_MM.min);
    hollow(&mut h, id);
    let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
    eprintln!("{msg}");
    assert!(!hollowed(&h, id));
    assert!(
        !msg.contains("resolution_mm") && !msg.contains("points per layer"),
        "developer words in: {msg}"
    );
}

/// Supports added after the drain holes keep out of them: a support tip
/// inside a hole's opening is painted over it (supports print last) and
/// plugs the drain. Today the support finder does not know of holes.
#[test]
fn supports_keep_out_of_drain_holes() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    h.app.hollow.drain_diameter_mm = rs_hollow::HOLE_DIAMETER_HEAVY_MM;
    h.app.hollow.auto_hole_diameter_mm = rs_hollow::HOLE_DIAMETER_HEAVY_MM;
    hollow(&mut h, id);
    crate::panels::auto_drain_holes(&mut h.app, id);
    let axes: Vec<rs_hollow::HoleAxis> = holes_of(&h, id)
        .iter()
        .filter_map(|c| rs_hollow::hole_axis(&h.app.scene.object(*c).unwrap().world_mesh()))
        .collect();
    assert!(!axes.is_empty());
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let mut inside = Vec::new();
    for s in &h.app.scene.supports {
        let tip = v(s.tip[0], s.tip[1], s.tip[2]);
        for a in &axes {
            let w = (a.end - a.start).normalized();
            let t = (tip - a.start).dot(w);
            let off = (tip - a.start - w * t).length();
            if t > -0.5 && t < (a.end - a.start).length() && off < a.radius {
                inside.push((s.id.clone(), off));
            }
        }
    }
    eprintln!(
        "{} supports, {} with a tip in a drain hole",
        h.app.scene.supports.len(),
        inside.len()
    );
    assert!(inside.is_empty(), "{inside:?}");
}
