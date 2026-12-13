//! Fixes for the hollow test campaign (HOLLOW-n): drain holes, keep-solid
//! areas, suction cups and what agents read of them, by mouse and keyboard
//! and through the agent tools.

use eframe::egui::{Key, Modifiers};
use rs_mesh::{Mesh, Vec3};
use rs_scene::ObjectKind;
use serde_json::json;

use crate::ui_tests::Harness;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn hollow(h: &mut Harness, id: u64) {
    h.app.click_select(id, false);
    h.step(Vec::new());
    let ctx = h.ctx.clone();
    crate::panels::start_hollow(&mut h.app, &ctx, id);
    h.settle();
}

fn lift(h: &mut Harness, id: u64, z: f64) {
    let mut p = h.app.placements[&id];
    p.pos[2] = z;
    h.app.placements.insert(id, p);
    h.app.apply_placement(id);
    h.app.changed();
}

fn holes_of(h: &Harness, id: u64) -> Vec<u64> {
    crate::model_ops::drain_hole_ids(&h.app, id)
}

/// An upright open box (a cup) at `x`.
fn open_box(x: f64) -> Mesh {
    let mut m = rs_mesh::cuboid(v(x, 0.0, 0.0), v(x + 20.0, 20.0, 2.0));
    for (a, b) in [
        (v(x, 0.0, 2.0), v(x + 2.0, 20.0, 12.0)),
        (v(x + 18.0, 0.0, 2.0), v(x + 20.0, 20.0, 12.0)),
        (v(x + 2.0, 0.0, 2.0), v(x + 18.0, 2.0, 12.0)),
        (v(x + 2.0, 18.0, 2.0), v(x + 18.0, 20.0, 12.0)),
    ] {
        m.append(&rs_mesh::cuboid(a, b));
    }
    m
}

/// HOLLOW-17, SETTINGS-19: the hollowing starts from its defaults.
#[test]
fn hollowing_starts_from_its_defaults() {
    let h = crate::panels::HollowUi::default();
    assert_eq!(h.wall_mm, 2.5);
    assert_eq!(h.infill_settings.kind, rs_hollow::InfillType::Lattice);
    assert_eq!(h.blocker_shape, rs_hollow::BlockerShape::Cylinder);
    assert_eq!(h.auto_hole_diameter_mm, 2.0);
    assert_eq!(h.auto_holes, 3);
    assert_eq!(h.auto_hole_spacing_mm, 5.0);
}

/// HOLLOW-17: automatic drain holes replace the model's drain holes at
/// the automatic diameter, in one undo step.
#[test]
fn automatic_drain_holes_replace_the_old_ones() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    hollow(&mut h, id);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, 15.0, 20.0), Vec3::X);
    assert_eq!(holes_of(&h, id).len(), 1);
    h.click("Hollow and drain holes");
    h.click("Add drain holes automatically");
    let holes = holes_of(&h, id);
    assert_eq!(holes.len(), 3, "{:?}", h.app.message);
    for hole in &holes {
        let a = rs_hollow::hole_axis(&h.app.scene.object(*hole).unwrap().world_mesh()).unwrap();
        assert!((a.radius - 1.0).abs() < 1e-3, "{a:?}");
        // Through the floor.
        assert!((a.end - a.start).normalized().z > 0.99, "{a:?}");
    }
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(holes_of(&h, id).len(), 1);
}

/// HOLLOW-21: a click on a drain hole picks it on its model; Delete then
/// removes the hole alone (person and agent alike), and each hole in the
/// list has its own Remove.
#[test]
fn delete_removes_a_clicked_drain_hole_alone() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = b.center();
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, c.y, c.z - 4.0), Vec3::X);
    crate::panels::add_drain_hole(&mut h.app, id, v(b.max.x, c.y, c.z + 4.0), Vec3::X);
    let holes = holes_of(&h, id);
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
        .find(|m| m["id"] == holes[0])
        .map(|m| m["drain_hole"]["entry_on_screen"].clone())
        .unwrap();
    h.agent_ok("click", json!({"x": at[0], "y": at[1]}));
    assert_eq!(h.app.selected, Some(id));
    let st = h.agent_ok("get_state", json!({}));
    let picked = st["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == holes[0])
        .map(|m| m["drain_hole"]["picked"].clone());
    assert_eq!(picked, Some(json!(true)), "{st}");
    h.key(Modifiers::NONE, Key::Delete);
    assert!(h.app.scene.object(holes[0]).is_none());
    assert!(h.app.scene.object(id).is_some(), "the model stays");
    assert!(h.app.scene.object(holes[1]).is_some());
    h.key(Modifiers::COMMAND, Key::Z);
    assert!(h.app.scene.object(holes[0]).is_some());
    // The list's own Remove.
    h.app.click_select(id, false);
    h.click("Hollow and drain holes");
    h.click("Each drain hole (2)");
    h.click("Remove hole 2");
    assert_eq!(holes_of(&h, id).len(), 1);
    // A click on the model itself: Delete deletes the model.
    h.app.click_select(id, false);
    h.key(Modifiers::NONE, Key::Delete);
    assert!(h.app.scene.object(id).is_none());
}

/// HOLLOW-18: each cup's vent button has its own name, and one button
/// vents them all in one undo step.
#[test]
fn every_suction_cup_can_be_vented_by_name() {
    let mut h = Harness::new();
    let a = h.add_mesh(open_box(0.0));
    lift(&mut h, a, 5.0);
    let b = h.add_mesh(open_box(40.0));
    lift(&mut h, b, 5.0);
    assert_eq!(h.check_cups(), 2);
    h.step(Vec::new());
    assert!(h.has("Add drain hole to cup 1"), "{:?}", h.labels());
    assert!(h.has("Add drain hole to cup 2"), "{:?}", h.labels());
    let st = h.agent_ok("get_state", json!({}));
    let cups = st["suction_cups"].as_array().expect("cups listed").clone();
    assert_eq!(cups.len(), 2);
    assert_eq!(cups[1]["vent_button"], "Add drain hole to cup 2");
    assert!(cups[0]["largest_area_mm2"].as_f64().unwrap() > 100.0);
    h.agent_ok("click", json!({"name": "Add drain holes to all 2 cups"}));
    assert_eq!(h.check_cups(), 0, "{:?}", h.app.message);
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.check_cups(), 2);
}

/// HOLLOW-19: agents read whether a model is hollowed, how, and its
/// keep-solid areas.
#[test]
fn agents_read_the_hollowing_and_keep_solid_areas() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    crate::panels::add_blocker(&mut h.app, id, v(15.0, 15.0, 30.0));
    hollow(&mut h, id);
    let st = h.agent_ok("get_state", json!({}));
    let m = st["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .cloned()
        .unwrap();
    assert_eq!(m["hollow"]["wall_mm"], 2.5, "{m}");
    assert!(
        m["hollow"]["cavity_mm3"].as_f64().unwrap() > 10_000.0,
        "{m}"
    );
    assert_eq!(m["keep_solid"][0]["shape"], "cylinder", "{m}");
    assert_eq!(m["keep_solid"][0]["size_mm"], 8.0, "{m}");
}

/// HOLLOW-3: Clear takes the keep-solid areas away in one undo step, and a
/// copy of the model takes its areas with it.
#[test]
fn keep_solid_areas_clear_and_copy_with_their_model() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    crate::panels::add_blocker(&mut h.app, id, v(10.0, 10.0, 20.0));
    crate::panels::add_blocker(&mut h.app, id, v(5.0, 5.0, 20.0));
    h.app.click_select(id, false);
    h.click("Hollow and drain holes");
    h.click("Clear 2");
    assert!(h.app.scene.object(id).unwrap().hollow_blockers.is_empty());
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.scene.object(id).unwrap().hollow_blockers.len(), 2);
    h.app.click_select(id, false);
    h.app.duplicate_selected();
    let copy = h.app.selected.unwrap();
    assert_ne!(copy, id);
    assert_eq!(h.app.scene.object(copy).unwrap().hollow_blockers.len(), 2);
}

/// HOLLOW-10: struts too thin for the hollowing grid are named as such.
#[test]
fn too_thin_struts_are_said() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    h.app.click_select(id, false);
    h.app.hollow.infill = true;
    h.app.hollow.infill_settings.interval_mm = 1.0;
    h.app.hollow.infill_settings.density = 0.05;
    h.click("Hollow and drain holes");
    assert!(
        h.labels().iter().any(|l| l.contains("too thin")),
        "{:?}",
        h.labels()
    );
    h.app.hollow.infill_settings.interval_mm = 5.0;
    h.app.hollow.infill_settings.density = 0.2;
    h.step(Vec::new());
    assert!(
        h.labels().iter().any(|l| l.starts_with("Struts 1.46 mm")),
        "{:?}",
        h.labels()
    );
}

/// HOLLOW-14: a model sliced with an unlit inside is checked as the closed
/// pocket it is; a drain hole from the cup's button opens it, which an
/// agent sees in print_problems.
#[test]
fn an_unlit_inside_is_drained_through_its_cup() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    lift(&mut h, id, 5.0);
    h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Lattice;
    h.app.changed();
    assert_eq!(h.check_cups(), 1);
    let st = h.agent_ok("get_state", json!({}));
    assert!(
        st["print_problems"].to_string().contains("unlit"),
        "{}",
        st["print_problems"]
    );
    h.agent_ok("click", json!({"name": "Add drain hole to cup 1"}));
    assert_eq!(holes_of(&h, id).len(), 1, "{:?}", h.app.message);
    assert_eq!(h.check_cups(), 0);
    // Grid walls close the inside into cells, holes or not.
    h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Grid;
    h.app.changed();
    h.check_cups();
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        checks.iter().any(|c| c.contains("into cells")),
        "{checks:?}"
    );
    assert_eq!(crate::model_ops::walled_in(&h.app), &[id]);
}

/// HOLLOW-5: a drain hole through the floor of a model on the plate is
/// named as closed by the plate.
#[test]
fn a_hole_onto_the_plate_is_named() {
    let mut h = Harness::new();
    let id = h.add_block([24.0, 24.0, 24.0]);
    hollow(&mut h, id);
    let c = h.app.scene.object(id).unwrap().world_bounds().center();
    crate::panels::add_drain_hole(&mut h.app, id, v(c.x, c.y, 0.0), -Vec3::Z);
    assert_eq!(holes_of(&h, id).len(), 1);
    h.check_cups();
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        checks.iter().any(|c| c.contains("onto the plate")),
        "{checks:?}"
    );
    assert_eq!(
        h.app.scene.object(id).map(|o| o.kind),
        Some(ObjectKind::Model)
    );
}

/// The drain-hole and suction-cup check waits for the plate to stop
/// changing before it starts; until it has run, the app is busy, so an
/// agent's wait_until_idle (and a test's settle) does not return while
/// the notes it adds to the panels are still to come.
#[test]
fn a_due_suction_check_keeps_the_app_busy() {
    let mut h = Harness::new();
    h.settle();
    let label = "Checking drain holes and suction cups";
    h.add_block([20.0, 20.0, 10.0]);
    h.step(Vec::new());
    assert!(
        crate::agent::tools::running(&h.app)
            .iter()
            .any(|r| r.starts_with(label)),
        "{:?}",
        crate::agent::tools::running(&h.app)
    );
    let idle = h.agent_ok("wait_until_idle", json!({}));
    assert!(
        !crate::model_ops::suction_check_due(&h.app),
        "idle before the check ran: {idle}"
    );
    assert!(crate::agent::tools::running(&h.app).is_empty());
}
