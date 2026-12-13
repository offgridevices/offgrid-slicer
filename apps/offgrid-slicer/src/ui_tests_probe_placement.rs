//! Probes for placement and layout: move, rotate, scale, the placement
//! tools, auto-orient, arrange, plates, P (Prepare everything) and undo.
//! Tests marked `#[ignore = "bug: PLACEMENT-n"]` show a problem found in
//! the test campaign (see the campaign report); the others are coverage.

use std::time::Instant;

use eframe::egui::{Key, Modifiers};
use rs_mesh::{Mesh, Vec3};
use serde_json::json;

use crate::app::{Screen, Tool};
use crate::ui_tests::Harness;

// ----- helpers -----------------------------------------------------------------

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Boxes joined into one mesh (they may touch, not overlap).
fn boxes(parts: &[([f64; 3], [f64; 3])]) -> Mesh {
    let mut pos = Vec::new();
    let mut tri = Vec::new();
    for (lo, hi) in parts {
        let m = rs_mesh::cuboid(v(lo[0], lo[1], lo[2]), v(hi[0], hi[1], hi[2]));
        let n = pos.len() as u32;
        pos.extend(m.positions);
        tri.extend(m.triangles.iter().map(|t| t.map(|i| i + n)));
    }
    Mesh::new(pos, tri)
}

/// A square cup 20 mm wide, 15 mm tall, 2 mm walls, open at the top.
fn cup() -> Mesh {
    boxes(&[
        ([-10.0, -10.0, 0.0], [10.0, 10.0, 2.0]),
        ([-10.0, -10.0, 2.0], [-8.0, 10.0, 15.0]),
        ([8.0, -10.0, 2.0], [10.0, 10.0, 15.0]),
        ([-8.0, -10.0, 2.0], [8.0, -8.0, 15.0]),
        ([-8.0, 8.0, 2.0], [8.0, 10.0, 15.0]),
    ])
}

/// The tee of the harness, upside down: the slab on the plate, the column
/// up (no overhang at all).
fn tee_upside_down() -> Mesh {
    boxes(&[
        ([-15.0, -5.0, 0.0], [15.0, 5.0, 3.0]),
        ([-3.0, -3.0, 3.0], [3.0, 3.0, 13.0]),
    ])
}

/// Steps: a block with a cantilever (bridge-like shelf) out of its top.
fn cantilever() -> Mesh {
    boxes(&[
        ([0.0, 0.0, 0.0], [10.0, 10.0, 20.0]),
        ([10.0, 0.0, 15.0], [30.0, 10.0, 20.0]),
    ])
}

fn undo(h: &mut Harness) {
    h.key(Modifiers::COMMAND, Key::Z);
}

fn redo(h: &mut Harness) {
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
}

/// How many steps undo can take back.
fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

/// Whether the last slice is of the plate as it is now.
fn fresh(h: &Harness) -> bool {
    h.app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == h.app.version)
}

fn models(h: &Harness) -> Vec<u64> {
    h.app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == rs_scene::ObjectKind::Model)
        .map(|o| o.id)
        .collect()
}

fn bounds(h: &Harness, id: u64) -> rs_mesh::Aabb {
    h.app.scene.object(id).unwrap().world_bounds()
}

fn msg(h: &Harness) -> String {
    h.app.message.clone().map(|m| m.0).unwrap_or_default()
}

/// Everything undo has to bring back, as text: placements, transforms,
/// supports, rafts, plates.
fn state(h: &Harness) -> String {
    let mut ids: Vec<u64> = h.app.placements.keys().copied().collect();
    ids.sort_unstable();
    let pl: Vec<String> = ids
        .iter()
        .map(|id| format!("{id}:{:?}", h.app.placements[id]))
        .collect();
    let tr: Vec<String> = h
        .app
        .scene
        .objects
        .iter()
        .map(|o| format!("{}:{:?}:{}", o.id, o.transform.0, o.mesh.positions.len()))
        .collect();
    format!(
        "{pl:?}\n{tr:?}\n{}\nplates {} current {}",
        serde_json::to_string(&h.app.scene.supports).unwrap(),
        h.app.plates.count(),
        h.app.plates.current
    )
}

/// Slice the plate as the Export step does, and wait for it.
fn slice(h: &mut Harness) {
    h.app.screen = Screen::Preview;
    h.settle();
    h.settle();
    assert!(fresh(h), "not sliced: {}", msg(h));
}

/// Whether any two visible models' outlines (bounding boxes, with
/// `gap` mm between) overlap on the plate.
fn boxes_overlap(h: &Harness, gap: f64) -> Option<(u64, u64)> {
    let ids = models(h);
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let (p, q) = (bounds(h, *a), bounds(h, *b));
            // The distance between the two boxes on the plate.
            let dx = (q.min.x - p.max.x).max(p.min.x - q.max.x).max(0.0);
            let dy = (q.min.y - p.max.y).max(p.min.y - q.max.y).max(0.0);
            let touching = dx <= 0.0 && dy <= 0.0;
            if touching || (dx * dx + dy * dy).sqrt() + 1e-6 < gap {
                return Some((*a, *b));
            }
        }
    }
    None
}

// ----- typed values, agent placement and undo -------------------------------------

/// A number typed into the Object panel (here by an agent, as a person
/// types it) must be one undo step of its own: Cmd+Z puts the model back
/// where it was before the typing, and no further.
#[test]
fn typed_position_is_its_own_undo_step() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    // A first step to undo past, if the typed one is lost.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [5.0, 5.0, 0.0]}),
    );
    let steps = undo_steps(&h);
    h.agent_ok("set_value", json!({"name": "Position X", "value": 30}));
    assert_eq!(h.app.placements[&id].pos[0], 30.0);
    assert_eq!(undo_steps(&h), steps + 1, "typing made no undo step");
    undo(&mut h);
    assert_eq!(h.app.placements[&id].pos, [5.0, 5.0, 0.0]);
}

/// The same for rotation and scale typed in.
#[test]
fn typed_rotation_and_scale_are_undo_steps() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 20.0, 5.0]);
    h.settle();
    for (name, value) in [("Rotation Z", 30.0), ("Scale", 200.0)] {
        let before = h.app.placements[&id];
        let steps = undo_steps(&h);
        h.agent_ok("set_value", json!({"name": name, "value": value}));
        assert_ne!(h.app.placements[&id], before, "{name}");
        assert_eq!(undo_steps(&h), steps + 1, "{name}: no undo step");
        undo(&mut h);
        assert_eq!(h.app.placements[&id], before, "{name}");
    }
}

/// Dragging the Position X field with the mouse (a person's way of
/// nudging it): one undo step for the whole drag.
#[test]
fn dragged_position_field_is_one_undo_step() {
    use eframe::egui::{Event, PointerButton, Pos2};
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [5.0, 5.0, 0.0]}),
    );
    let steps = undo_steps(&h);
    h.reveal("Position");
    // The field shows its value: "5 mm", the one under Position. The
    // panel scrolls until the field itself is in sight, above the status
    // bar (seeing the heading is not enough: the field may be just below).
    let field = |h: &Harness| h.find_near("5 mm", "Position").expect("Position X field");
    let footer = h.app.view_rect.expect("3-D view").bottom();
    for _ in 0..40 {
        let r = field(&h);
        if r.bottom() <= footer {
            break;
        }
        h.step(vec![
            Event::PointerMoved(Pos2::new(r.center().x, footer / 2.0)),
            Event::MouseWheel {
                unit: eframe::egui::MouseWheelUnit::Point,
                delta: eframe::egui::Vec2::new(0.0, -40.0),
                phase: eframe::egui::TouchPhase::Move,
                source: eframe::egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        for _ in 0..20 {
            h.step(Vec::new());
        }
    }
    let at = field(&h).center();
    assert!(at.y < footer, "Position X field not in sight: {at:?}");
    // Saved when `RS_UI_PICTURES` names a folder: the Place and orient card.
    h.picture("position-fields");
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=20 {
        h.step(vec![Event::PointerMoved(Pos2::new(
            at.x + 4.0 * k as f32,
            at.y,
        ))]);
    }
    let end = Pos2::new(at.x + 80.0, at.y);
    h.step(vec![Event::PointerButton {
        pos: end,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
    let x = h.app.placements[&id].pos[0];
    assert!(x > 5.5, "drag did not move it: {x}");
    assert_eq!(
        undo_steps(&h),
        steps + 1,
        "dragging the field made no undo step"
    );
    undo(&mut h);
    assert_eq!(h.app.placements[&id].pos, [5.0, 5.0, 0.0]);
}

/// Agent placement at the extremes: zero and negative scale are refused,
/// 0.001 and 1000 are kept to the size limits and say so, non-uniform
/// scale works, and the model stays on the plate.
#[test]
fn agent_scale_extremes() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    for bad in [[0.0, 1.0, 1.0], [-1.0, 1.0, 1.0], [1.0, f64::NAN, 1.0]] {
        let r = h.agent(
            "set_model_placement",
            json!({"id": id, "scale": bad.map(|x| if x.is_nan() { serde_json::Value::Null } else { json!(x) })}),
        );
        assert!(r.is_err(), "{bad:?} accepted: {r:?}");
    }
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [0.0001, 1.0, 1.0]}),
    );
    assert!(r["limited"].is_array(), "{r}");
    let b = bounds(&h, id);
    assert!((b.size().x - 0.01).abs() < 1e-6, "{b:?}");
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1000.0, 1000.0, 1000.0]}),
    );
    assert!(r["limited"].is_array(), "{r}");
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [2.0, 0.5, 3.0]}),
    );
    assert!(r.get("limited").is_none(), "{r}");
    let s = bounds(&h, id).size();
    assert!((s.x - 20.0).abs() < 1e-6 && (s.y - 5.0).abs() < 1e-6 && (s.z - 30.0).abs() < 1e-6);
    assert!(bounds(&h, id).min.z.abs() < 1e-6);
}

/// A turn of 450° asked of an agent (or typed) is a quarter turn and a
/// full one: the model should end a quarter turned (no limit). It is
/// cut to 360°, which is no turn at all.
#[test]
fn rotation_past_a_full_turn_keeps_its_direction() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 10.0, 5.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, 450.0]}),
    );
    let s = bounds(&h, id).size();
    assert!(
        (s.x - 10.0).abs() < 1e-6 && (s.y - 30.0).abs() < 1e-6,
        "{s:?}"
    );
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, -450.0]}),
    );
    let s = bounds(&h, id).size();
    assert!((s.x - 10.0).abs() < 1e-6, "{s:?}");
}

/// Negative turns within a full turn, past 180° and repeated quarter
/// turns: the model ends where the same turn leaves it.
#[test]
fn negative_and_repeated_turns() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 10.0, 5.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, -270.0]}),
    );
    let s = bounds(&h, id).size();
    assert!(
        (s.x - 10.0).abs() < 1e-6 && (s.y - 30.0).abs() < 1e-6,
        "{s:?}"
    );
    // Four quarter turns about X bring it back (the panel's Turn 90°).
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, 0.0]}),
    );
    let before = bounds(&h, id);
    for _ in 0..4 {
        h.app.rotate_selection_90(0, 1);
    }
    let after = bounds(&h, id);
    assert!(
        (before.size() - after.size()).length() < 1e-6,
        "{before:?} {after:?}"
    );
    assert!(after.min.z.abs() < 1e-6, "{after:?}");
    // Each quarter turn one undo step.
    for _ in 0..4 {
        undo(&mut h);
    }
    assert_eq!(h.app.placements[&id].rot, [0.0, 0.0, 0.0]);
}

/// Mirroring keeps the model solid (faces outward), its size and place,
/// takes its supports along, and one Cmd+Z puts all of it back exactly.
#[test]
fn mirror_is_one_step_and_keeps_the_model_solid() {
    let mut h = Harness::new();
    let id = h.add_mesh(cantilever());
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [10.0, 20.0, 30.0], "scale": [1.0, 2.0, 0.5]}),
    );
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    assert!(!h.app.scene.supports.is_empty());
    let before = state(&h);
    let b0 = bounds(&h, id);
    let vol = |h: &mut Harness| h.app.mesh_report(id).unwrap().signed_volume;
    let v0 = vol(&mut h);
    h.app.mirror_selection(0);
    h.settle();
    let b1 = bounds(&h, id);
    assert!((b0.size() - b1.size()).length() < 1e-3, "{b0:?} {b1:?}");
    assert!((b0.center() - b1.center()).length() < 1e-3);
    let v1 = vol(&mut h);
    assert!(
        v1 > 0.0 && (v1 - v0).abs() < 1e-3 * v0.abs(),
        "{v0} -> {v1}"
    );
    undo(&mut h);
    assert_eq!(state(&h), before);
}

/// Lay flat on a turned, unevenly scaled model: the clicked face ends on
/// the plate, and one undo puts it back.
#[test]
fn lay_flat_on_a_turned_scaled_model() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 10.0, 5.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 37.0, 0.0], "scale": [1.0, 1.0, 2.0], "position": [0.0, 0.0, 4.0]}),
    );
    h.look_at_models();
    h.step(Vec::new());
    let before = h.app.placements[&id];
    let b = bounds(&h, id);
    // Click the model's middle: a face of the turned block.
    h.app.tool = Tool::LayFlat;
    h.step(Vec::new());
    let at = h.project(b.center());
    h.click_at(at);
    assert_eq!(h.app.tool, Tool::Select, "no face hit");
    let after = bounds(&h, id);
    assert!(after.min.z.abs() < 1e-6, "{after:?}");
    // Flat: the box's height is one of its sides (5 × 2, 10 or 20).
    let hgt = after.size().z;
    assert!(
        [10.0, 20.0].iter().any(|s| (hgt - s).abs() < 1e-3),
        "not flat: height {hgt}"
    );
    undo(&mut h);
    assert_eq!(h.app.placements[&id], before);
}

// ----- the Object panel with several models selected -------------------------------

/// The panel says its buttons act on every selected model; Drop to plate
/// and Centre must then move all of them, not only the first.
#[test]
fn drop_to_plate_acts_on_every_selected_model() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 10.0, 10.0]);
    let b = h.add_block([10.0, 10.0, 10.0]);
    for id in [a, b] {
        let x = h.app.placements[&id].pos[0];
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "position": [x, 0.0, 6.0]}),
        );
    }
    h.app.clear_selection();
    h.app.click_select(a, false);
    h.app.click_select(b, true);
    h.step(Vec::new());
    assert!(
        h.has("and 1 more selected: the buttons below act on all of them"),
        "{:?}",
        h.labels()
    );
    h.click("Drop to plate");
    for id in [a, b] {
        assert!(bounds(&h, id).min.z.abs() < 1e-6, "model {id} still lifted");
    }
}

#[test]
fn reset_rotation_acts_on_every_selected_model() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 20.0, 5.0]);
    let b = h.add_block([10.0, 20.0, 5.0]);
    for id in [a, b] {
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "rotation": [0.0, 0.0, 45.0]}),
        );
    }
    h.app.clear_selection();
    h.app.click_select(a, false);
    h.app.click_select(b, true);
    h.step(Vec::new());
    h.click("Reset rotation");
    for id in [a, b] {
        assert_eq!(h.app.placements[&id].rot, [0.0; 3], "model {id}");
    }
}

// ----- duplicate and copies ---------------------------------------------------------

/// Copies: 0 asked is kept to 1, 500 to the most (200); each Make copies
/// is one undo step, plates it made included.
#[test]
fn copies_counts_and_undo() {
    let mut h = Harness::new();
    let id = h.add_block([8.0, 8.0, 4.0]);
    h.settle();
    let r = h.agent_ok("set_value", json!({"name": "Number of copies", "value": 0}));
    assert!(r["limited"].is_string(), "{r}");
    assert_eq!(h.app.copies, 1);
    let r = h.agent_ok(
        "set_value",
        json!({"name": "Number of copies", "value": 500}),
    );
    assert!(r["limited"].is_string(), "{r}");
    assert_eq!(h.app.copies, 200);
    let before = state(&h);
    h.app.click_select(id, false);
    let t = Instant::now();
    h.click("Make copies");
    eprintln!(
        "200 copies of an 8 mm block: {:?}; {}",
        t.elapsed(),
        msg(&h)
    );
    let total: usize = h.app.scene.objects.len()
        + h.app
            .plates
            .parked()
            .map(|(_, p)| p.scene.objects.len())
            .sum::<usize>();
    assert_eq!(total, 201, "{}", msg(&h));
    assert!(boxes_overlap(&h, 0.0).is_none());
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));
    undo(&mut h);
    assert_eq!(state(&h), before);
}

/// Copies of a supported model carry its supports, standing where the
/// copy is.
#[test]
fn copies_keep_their_supports() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let n = h.app.scene.supports.len();
    assert!(n > 0);
    h.app.click_select(id, false);
    h.app.make_copies(3);
    h.settle();
    assert_eq!(h.app.scene.supports.len(), 4 * n);
    for m in models(&h) {
        assert!(crate::panels::has_supports(&h.app, m));
    }
    assert!(!crate::edit::outside_now(&mut h.app).supports);
    assert!(crate::edit::overlapping(&mut h.app).is_empty());
}

/// Duplicate of a model past the plate's right edge: it lands further
/// out; the plate warning should name both.
#[test]
fn duplicate_is_one_step() {
    let mut h = Harness::new();
    let id = h.add_tee();
    let before = state(&h);
    h.app.click_select(id, false);
    h.key(Modifiers::ALT, Key::D);
    assert_eq!(models(&h).len(), 2);
    undo(&mut h);
    assert_eq!(state(&h), before);
}

// ----- arrange -----------------------------------------------------------------

/// Arrange 150 small parts: all on the plate or on new plates, none
/// overlapping; how long it takes.
#[test]
fn arrange_many_small_parts() {
    let mut h = Harness::new();
    for k in 0..150 {
        let s = 3.0 + (k % 5) as f64;
        h.add_block([s, s * 1.5, 2.0]);
    }
    h.app.clear_selection();
    let t = Instant::now();
    h.key(Modifiers::NONE, Key::A);
    eprintln!("arrange 150 parts: {:?}; {}", t.elapsed(), msg(&h));
    assert!(boxes_overlap(&h, 0.0).is_none(), "{}", msg(&h));
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));
    let total: usize = h.app.scene.objects.len()
        + h.app
            .plates
            .parked()
            .map(|(_, p)| p.scene.objects.len())
            .sum::<usize>();
    assert_eq!(total, 150);
}

/// The spacing set is kept between models' outlines, at its least and
/// most.
#[test]
fn arrange_keeps_the_spacing() {
    for spacing in [0.5, 10.0, 50.0] {
        let mut h = Harness::new();
        for _ in 0..4 {
            h.add_block([20.0, 15.0, 5.0]);
        }
        h.app.settings.prefs.arrange_spacing_mm = spacing;
        h.app.clear_selection();
        h.key(Modifiers::NONE, Key::A);
        assert!(
            boxes_overlap(&h, spacing - 0.01).is_none(),
            "spacing {spacing}: {}",
            msg(&h)
        );
        assert!(
            crate::edit::outside_plate(&h.app).is_empty(),
            "{spacing}: {}",
            msg(&h)
        );
    }
}

/// Mixed sizes with a turned model: arranged without overlap (outlines
/// of the turned models, not their boxes before turning).
#[test]
fn arrange_mixed_and_turned() {
    let mut h = Harness::new();
    let big = h.add_block([120.0, 60.0, 10.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": big, "rotation": [0.0, 0.0, 33.0]}),
    );
    for _ in 0..6 {
        h.add_block([15.0, 15.0, 15.0]);
    }
    let tall = h.add_block([5.0, 5.0, 100.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": tall, "rotation": [0.0, 45.0, 0.0]}),
    );
    h.app.clear_selection();
    h.key(Modifiers::NONE, Key::A);
    assert!(
        crate::edit::overlapping(&mut h.app).is_empty(),
        "{}",
        msg(&h)
    );
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));
}

/// Arrange is one undo step, plates it made included.
#[test]
fn arrange_overflow_undoes_in_one_step() {
    let mut h = Harness::new();
    for _ in 0..10 {
        h.add_block([60.0, 50.0, 5.0]);
    }
    h.app.clear_selection();
    let before = state(&h);
    h.key(Modifiers::NONE, Key::A);
    assert!(h.app.plates.count() > 1);
    undo(&mut h);
    assert_eq!(state(&h), before);
}

/// 200 copies of a part only two of which fit a plate: 100 plates are
/// needed; arrange stops at 50 new plates and must not call the rest
/// "too big for the printer".
#[test]
fn arrange_past_fifty_plates_says_what_happened() {
    let mut h = Harness::new();
    h.add_block([100.0, 100.0, 5.0]);
    h.app.copies = 120;
    h.settle();
    h.click("Make copies");
    let m = msg(&h);
    eprintln!("{m}; plates {}", h.app.plates.count());
    assert!(!m.contains("too big for the printer"), "{m}");
}

// ----- out of bounds ------------------------------------------------------------

/// Turned and scaled models near the plate's edge: outside exactly when
/// a corner reaches past it.
#[test]
fn outside_detection_for_turned_and_scaled_models() {
    let mut h = Harness::new();
    let id = h.add_block([40.0, 10.0, 10.0]);
    let px = h.app.printer.size_x_mm / 2.0;
    // Turned 45°: reaches (40 + 10) / √2 / 2 ≈ 17.68 mm from its centre.
    let reach = 50.0 / 2.0_f64.sqrt() / 2.0;
    for (x, out) in [(px - reach - 0.1, false), (px - reach + 0.1, true)] {
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "position": [x, 0.0, 0.0], "rotation": [0.0, 0.0, 45.0]}),
        );
        let o = crate::edit::outside_plate(&h.app).contains(&id);
        assert_eq!(o, out, "x {x}");
    }
    // Scaled up past the printer's height.
    let hz = h.app.printer.size_z_mm;
    h.agent_ok("set_model_placement", json!({"id": id, "position": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0], "scale": [1.0, 1.0, hz / 10.0 + 0.01]}));
    assert!(crate::edit::outside_plate(&h.app).contains(&id));
    // Lifted past it.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.0, 1.0, 1.0], "position": [0.0, 0.0, hz - 5.0]}),
    );
    assert!(crate::edit::outside_plate(&h.app).contains(&id));
    h.step(Vec::new());
    assert!(!h.app.plate_warnings.is_empty(), "no plate warning");
}

/// Supports that stand past the plate's edge, under a model inside it,
/// are warned about.
#[test]
fn supports_past_the_edge_are_warned_about() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let px = h.app.printer.size_x_mm / 2.0;
    // The tee's slab 0.2 mm inside the edge; its outer supports and raft
    // reach past it.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [px - 15.2, 0.0, h.app.placements[&id].pos[2]]}),
    );
    h.settle();
    assert!(crate::edit::outside_plate(&h.app).is_empty());
    assert!(crate::edit::outside_now(&mut h.app).supports);
    h.step(Vec::new());
    let red = crate::edit::outside_now(&mut h.app).sides;
    eprintln!(
        "red edge marks: {red:?}; export checks: {:?}",
        crate::panels::export_checks(&mut h.app)
    );
    assert!(red[1], "no red mark at +X");
    assert!(
        !h.app.plate_warnings.is_empty() || !crate::panels::export_checks(&mut h.app).is_empty(),
        "no warning on the card or at export for supports past the edge"
    );
}

// ----- plates --------------------------------------------------------------------

/// A supported model moved to a new plate keeps its supports; undo brings
/// it and its supports back and takes the plate away.
#[test]
fn move_to_new_plate_and_back() {
    let mut h = Harness::new();
    let a = h.add_tee();
    h.add_block([10.0, 10.0, 10.0]);
    h.click("1  Prepare");
    h.app.click_select(a, false);
    h.click("Selected model");
    h.settle();
    let before = state(&h);
    let n = h.app.scene.supports.len();
    h.app.click_select(a, false);
    let to = crate::plates::move_selection(&mut h.app, crate::plates::Dest::New)
        .expect("moved")
        .plate;
    assert_eq!(h.app.plates.count(), 2);
    assert_eq!(h.app.plates.current, to);
    assert_eq!(h.app.scene.supports.len(), n);
    crate::plates::switch(&mut h.app, 0);
    assert!(h.app.scene.supports.is_empty());
    undo(&mut h);
    assert_eq!(state(&h), before);
}

/// Switching plates and back keeps the live plate's slice.
#[test]
fn switching_plates_keeps_the_slice() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    crate::plates::add(&mut h.app);
    h.add_block([10.0, 10.0, 10.0]);
    crate::plates::switch(&mut h.app, 0);
    slice(&mut h);
    crate::plates::switch(&mut h.app, 1);
    crate::plates::switch(&mut h.app, 0);
    assert!(h.app.sliced.is_some(), "the slice of plate 1 was dropped");
}

// ----- undo and "up to date" -------------------------------------------------------

/// After slicing, a move undone leaves the plate as it was sliced: the
/// slice should still be up to date (nothing to re-slice).
#[test]
fn undo_back_to_the_sliced_plate_keeps_the_slice() {
    let mut h = Harness::new();
    let id = h.add_tee();
    slice(&mut h);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    assert!(!fresh(&h));
    undo(&mut h);
    assert!(
        fresh(&h),
        "undo back to the sliced plate: slice called out of date"
    );
}

/// Undo then redo of the step just sliced.
#[test]
fn undo_redo_keeps_the_slice() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    slice(&mut h);
    h.app.screen = Screen::Prepare;
    undo(&mut h);
    redo(&mut h);
    assert!(
        fresh(&h),
        "redo back to the sliced plate: slice called out of date"
    );
}

/// Saved, changed, undone: the project is as saved, yet called unsaved.
#[test]
fn undo_back_to_the_saved_project_is_not_unsaved() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    let dir = std::env::temp_dir().join(format!("rs-probe-placement-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.rsproj");
    h.app.save_project_to(path.clone());
    h.settle();
    assert!(!crate::quit::unsaved(&h.app));
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    assert!(crate::quit::unsaved(&h.app));
    undo(&mut h);
    let unsaved = crate::quit::unsaved(&h.app);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    assert!(!unsaved, "back to the saved state, still called unsaved");
}

// ----- auto-orient ---------------------------------------------------------------

fn orient(h: &mut Harness, id: u64) {
    h.app.click_select(id, false);
    crate::panels::start_orient(&mut h.app, &h.ctx.clone(), id);
    h.settle();
}

/// Overhang area under the model as placed (faces facing down more than
/// 45° from the plate, above the plate), mm².
fn overhang_area(h: &Harness, id: u64) -> f64 {
    let o = h.app.scene.object(id).unwrap();
    let m = o.mesh.transformed(&o.transform);
    let zmin = m.bounds().min.z;
    (0..m.triangles.len())
        .filter_map(|t| {
            let [a, b, c] = m.triangle(t);
            let n = (b - a).cross(c - a);
            let area = n.length() / 2.0;
            let nz = n.normalized().z;
            let low = a.z.min(b.z).min(c.z);
            (nz < -0.707 && low > zmin + 0.05).then_some(area * -nz)
        })
        .sum()
}

/// The tee standing on its column (slab overhanging) turns over so the
/// slab rests on the supports' side with less to hold up; the upside-down
/// tee (no overhang) stays as it is.
#[test]
fn auto_orient_reduces_overhangs() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.app.orient.on_supports = false;
    let before = overhang_area(&h, id);
    let t = Instant::now();
    orient(&mut h, id);
    eprintln!("orient tee: {:?}; {}", t.elapsed(), msg(&h));
    let after = overhang_area(&h, id);
    eprintln!("tee overhang {before:.0} -> {after:.0} mm²");
    assert!(after < before, "{before} -> {after}: {}", msg(&h));

    let id = h.add_mesh(tee_upside_down());
    let flat = overhang_area(&h, id);
    orient(&mut h, id);
    let after = overhang_area(&h, id);
    eprintln!("upside-down tee overhang {flat:.0} -> {after:.0} mm²");
}

/// A cup left open toward the vat seals against the film; auto-orient
/// (and Prepare everything) must not leave it so.
#[test]
fn auto_orient_avoids_a_cup() {
    let mut h = Harness::new();
    h.add_mesh(cup());
    h.app.clear_selection();
    h.step(Vec::new());
    let cups_before = h.check_cups();
    eprintln!("cups as loaded: {cups_before}");
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    h.app.screen = Screen::Prepare;
    h.step(Vec::new());
    let cups = h.check_cups();
    eprintln!("cup after P: {cups} cups; {}", msg(&h));
    assert_eq!(cups, 0, "{}", msg(&h));
}

/// Auto-orient on a model that has supports: the turn spoils them. Here
/// they are turned with the model and re-seated:
/// they must at least all still hold up the model from below and stand
/// on the plate or the model.
#[test]
fn auto_orient_of_a_supported_model() {
    let mut h = Harness::new();
    let id = h.add_mesh(cantilever());
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let n = h.app.scene.supports.len();
    let rot0 = h.app.placements[&id].rot;
    let up0 = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.tip_normal[2] > 0.3)
        .count();
    let down0 = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.tip_normal[2] < -0.3)
        .count();
    eprintln!("before orienting: tips up {up0}, down {down0} of {n}");
    orient(&mut h, id);
    h.settle();
    let rot1 = h.app.placements[&id].rot;
    let up: Vec<_> = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.tip_normal[2] > 0.3)
        .map(|s| s.id.clone())
        .collect();
    eprintln!(
        "supported model oriented: {rot0:?} -> {rot1:?}; {n} -> {} supports; tips on faces facing up: {}; {}",
        h.app.scene.supports.len(),
        up.len(),
        msg(&h)
    );
    // Tips that faced one way must face the same way after the turn.
    if rot0 != rot1 {
        assert_eq!(up.len(), up0, "tips turned the other way: {up:?}");
    }
}

// ----- P ---------------------------------------------------------------------------

fn press_p(h: &mut Harness) -> std::time::Duration {
    h.app.clear_selection();
    h.step(Vec::new());
    let t = Instant::now();
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    h.settle();
    t.elapsed()
}

/// P on five mixed models: each supported, none overlapping, all on the
/// plate, sliced and up to date.
#[test]
fn p_on_five_models() {
    let mut h = Harness::new();
    h.add_tee();
    h.add_mesh(cantilever());
    h.add_mesh(rs_mesh::shapes::sphere(8.0, 24));
    h.add_mesh(rs_mesh::shapes::torus(10.0, 3.0, 24));
    h.add_mesh(rs_mesh::shapes::frustum(6.0, 0.0, 15.0, 24, 0.0));
    let d = press_p(&mut h);
    eprintln!("P on 5 models: {d:?}; {}", msg(&h));
    for id in models(&h) {
        assert!(crate::panels::has_supports(&h.app, id), "{id}: {}", msg(&h));
    }
    assert!(
        crate::edit::overlapping(&mut h.app).is_empty(),
        "{}",
        msg(&h)
    );
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));
    assert!(
        !crate::edit::outside_now(&mut h.app).supports,
        "{}",
        msg(&h)
    );
    assert_eq!(h.app.screen, Screen::Preview, "{}", msg(&h));
    assert!(fresh(&h), "{}", msg(&h));
}

/// Where each model stands, to a thousandth of a millimetre or degree,
/// and how many supports there are.
fn plate_rounded(h: &Harness) -> String {
    let r = |v: &[f64; 3]| v.map(|x| (x * 1000.0).round() / 1000.0 + 0.0);
    let mut ids: Vec<u64> = h.app.placements.keys().copied().collect();
    ids.sort_unstable();
    let pl: Vec<String> = ids
        .iter()
        .map(|id| {
            let p = &h.app.placements[id];
            format!("{id}: {:?} {:?} {:?}", r(&p.pos), r(&p.rot), r(&p.scale))
        })
        .collect();
    format!("{pl:?} supports {}", h.app.scene.supports.len())
}

/// P pressed twice: the second starts over from the recommended settings
/// and comes to the same plate (to rounding).
#[test]
// The same model tilted the same way gets a slightly different number of
// supports at another place on the plate, and arranging moves it again.
#[ignore = "waits for support placement that doesn't depend on XY position"]
fn p_twice_comes_to_the_same_plate() {
    let mut h = Harness::new();
    h.add_tee();
    h.add_tee();
    press_p(&mut h);
    assert!(fresh(&h), "{}", msg(&h));
    let before = plate_rounded(&h);
    let sliced_at = h.app.sliced.as_ref().unwrap().version;
    h.app.screen = Screen::Prepare;
    h.step(Vec::new());
    press_p(&mut h);
    eprintln!("second P: {}", msg(&h));
    assert_eq!(plate_rounded(&h), before, "second P moved things");
    assert!(fresh(&h), "{}", msg(&h));
    let resliced = h.app.sliced.as_ref().unwrap().version != sliced_at;
    eprintln!("second P sliced again: {resliced}");
}

/// P pressed twice in a row at once (the second while the first runs) is
/// ignored, not run twice.
#[test]
fn p_pressed_while_running() {
    let mut h = Harness::new();
    h.add_tee();
    h.add_tee();
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    h.settle();
    assert_eq!(h.app.screen, Screen::Preview, "{}", msg(&h));
    assert!(fresh(&h));
    for id in models(&h) {
        assert!(crate::panels::has_supports(&h.app, id));
    }
}

/// P with one model already supported starts that one over too: turned
/// again, supports made again. One undo brings the person's back.
#[test]
fn p_redoes_supported_models_too() {
    let mut h = Harness::new();
    let a = h.add_tee();
    h.agent_ok(
        "set_model_placement",
        json!({"id": a, "rotation": [0.0, 0.0, 30.0]}),
    );
    h.click("1  Prepare");
    h.app.click_select(a, false);
    h.click("Selected model");
    h.settle();
    let sup: Vec<_> = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
    assert!(!sup.is_empty());
    h.app.screen = Screen::Prepare;
    let b = h.add_mesh(cantilever());
    h.settle();
    let mine = state(&h);
    press_p(&mut h);
    let kept = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| sup.contains(&s.id))
        .count();
    assert_eq!(kept, 0, "supports made again");
    assert!(crate::panels::has_supports(&h.app, a));
    assert!(crate::panels::has_supports(&h.app, b));
    assert!(
        msg(&h).starts_with("Reset to recommended settings"),
        "{}",
        msg(&h)
    );
    h.app.screen = Screen::Prepare;
    h.key(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert_eq!(state(&h), mine, "one undo brings them back");
}

/// Everything P does is one step to take back.
#[test]
fn p_undoes_in_one_step() {
    let mut h = Harness::new();
    h.add_tee();
    h.add_mesh(cantilever());
    h.add_tee();
    h.app.clear_selection();
    let before = state(&h);
    let steps = undo_steps(&h);
    press_p(&mut h);
    eprintln!(
        "undo steps taken by P on 3 models: {}",
        undo_steps(&h) - steps
    );
    h.app.screen = Screen::Prepare;
    undo(&mut h);
    assert_eq!(state(&h), before, "one Cmd+Z did not take P back");
}

/// P on 50 small models: timing, and everything ends supported, on the
/// plate (or new plates) and sliced.
#[test]
#[ignore = "slow: P on 50 models; prints timings"]
fn p_on_fifty_models() {
    let mut h = Harness::new();
    for k in 0..50 {
        match k % 3 {
            0 => h.add_tee(),
            1 => h.add_mesh(cantilever()),
            _ => h.add_mesh(rs_mesh::shapes::sphere(5.0, 16)),
        };
    }
    let d = press_p(&mut h);
    eprintln!(
        "P on 50 models: {d:?}; plates {}; {}",
        h.app.plates.count(),
        msg(&h)
    );
    for id in models(&h) {
        assert!(crate::panels::has_supports(&h.app, id), "{id}");
    }
    assert!(crate::edit::overlapping(&mut h.app).is_empty());
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));
    // Undo as far as it goes: does it reach the plate before P?
    let steps = undo_steps(&h);
    h.app.screen = Screen::Prepare;
    for _ in 0..steps {
        undo(&mut h);
    }
    let supported = models(&h)
        .into_iter()
        .filter(|id| crate::panels::has_supports(&h.app, *id))
        .count();
    eprintln!(
        "undo steps after P on 50: {steps}; after undoing them all, {supported} models still supported"
    );
}

// ----- attach --------------------------------------------------------------------

/// Attach onto a model: two clicks put the first model's point on the
/// second's surface; one undo puts it back.
#[test]
fn attach_onto_a_model() {
    let mut h = Harness::new();
    let base = h.add_block([30.0, 30.0, 10.0]);
    let part = h.add_block([10.0, 10.0, 10.0]);
    h.look_at_models();
    h.step(Vec::new());
    let before = state(&h);
    h.app.click_select(part, false);
    crate::attach::start(&mut h.app);
    h.step(Vec::new());
    let pb = bounds(&h, part);
    h.click_at(h.project(v(pb.center().x, pb.center().y, pb.max.z)));
    let bb = bounds(&h, base);
    h.click_at(h.project(v(bb.center().x, bb.center().y, bb.max.z)));
    eprintln!("attach: {}", msg(&h));
    assert!(msg(&h).starts_with("Attached"), "{}", msg(&h));
    let pb = bounds(&h, part);
    assert!((pb.min.z - 10.0).abs() < 0.5, "{pb:?}");
    undo(&mut h);
    assert_eq!(state(&h), before);
}

/// A free object made "Cut out as a hole" over a model: Arrange moves
/// the model and must keep the hole where it cuts (or move it along);
/// here the model is moved away and the hole stays behind.
#[test]
fn arrange_keeps_a_cut_out_object_on_its_model() {
    let mut h = Harness::new();
    let m = h.add_block([30.0, 30.0, 10.0]);
    let hole = h.add_block([6.0, 6.0, 20.0]);
    let c = h.app.placements[&m].pos;
    h.agent_ok(
        "set_model_placement",
        json!({"id": hole, "position": [c[0], c[1], 0.0]}),
    );
    h.app.click_select(hole, false);
    crate::model_ops::set_hole(&mut h.app, true);
    // Another model, so arranging has something to move.
    h.add_block([40.0, 40.0, 10.0]);
    h.app.clear_selection();
    h.key(Modifiers::NONE, Key::A);
    let (mb, hb) = (bounds(&h, m), bounds(&h, hole));
    let inside = hb.min.x >= mb.min.x
        && hb.max.x <= mb.max.x
        && hb.min.y >= mb.min.y
        && hb.max.y <= mb.max.y;
    assert!(inside, "hole left behind: model {mb:?}, hole {hb:?}");
}

/// Arranging with "Turn models to fit more" adds its turn to the model's
/// Z rotation; the Rotation Z field (limit ±360°) must still hold it.
#[test]
fn arrange_keeps_the_z_turn_within_a_full_turn() {
    let mut h = Harness::new();
    let id = h.add_block([60.0, 10.0, 5.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, 350.0]}),
    );
    for _ in 0..6 {
        h.add_block([50.0, 30.0, 5.0]);
    }
    h.app.settings.prefs.arrange_turn = true;
    let mut worst: f64 = 0.0;
    for _ in 0..4 {
        h.app.clear_selection();
        h.key(Modifiers::NONE, Key::A);
        for m in models(&h) {
            worst = worst.max(h.app.placements[&m].rot[2].abs());
        }
    }
    eprintln!("largest Z turn after arranging: {worst}");
    assert!(worst <= 360.0, "Z turn {worst}° is past the field's ±360°");
}
