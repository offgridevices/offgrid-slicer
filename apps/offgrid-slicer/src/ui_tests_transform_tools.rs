//! The model tools and the 3-D view share the mouse: with Move, Rotate or
//! Scale in hand, a drag changes the model only when it starts on one of
//! the tool's grips (an arrow, a ring, a handle, the square or the box);
//! anywhere else, on the model too, it turns, pans or zooms the view as
//! with no tool. The view cube turns the view whatever tool is in hand.
//! Reset model puts models back as they were opened, and P turns, places
//! and supports a model turned by hand again.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use serde_json::json;

use crate::app::{Placement, Tool};
use crate::ui_tests::{HANG_SECS, Harness};
use crate::view_tools::{GripKind, cube_area, cube_spot_at, grip_at, grips, take_point};

/// The camera's angle, target and distance.
fn camera(h: &Harness) -> (f64, f64, [f64; 3], f64) {
    let c = h.app.viewport.as_ref().unwrap().camera;
    (
        c.yaw,
        c.pitch,
        [c.target.x, c.target.y, c.target.z],
        c.distance,
    )
}

fn view(h: &Harness) -> egui::Rect {
    h.app.view_rect.expect("3-D view drawn")
}

/// Press `button` at `from`, move to `to` in steps, let go.
fn drag_with(h: &mut Harness, button: PointerButton, from: Pos2, to: Pos2) {
    let m = Modifiers::NONE;
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![Event::PointerButton {
        pos: from,
        button,
        pressed: true,
        modifiers: m,
    }]);
    for k in 1..=8 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * (k as f32 / 8.0),
        )]);
    }
    h.step(vec![Event::PointerButton {
        pos: to,
        button,
        pressed: false,
        modifiers: m,
    }]);
    h.step(Vec::new());
}

fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
    drag_with(h, PointerButton::Primary, from, to);
}

/// What the agent's `what_is_at` says is under `p`.
fn what_is_at(h: &mut Harness, p: Pos2) -> serde_json::Value {
    h.agent_ok("what_is_at", json!({"x": p.x, "y": p.y}))
}

/// A point on model `id`'s body that no grip takes, clear of the cube.
fn body_point(h: &mut Harness, id: u64) -> Pos2 {
    let v = view(h);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let c = h.project(b.center());
    for r in 0..40 {
        for k in 0..16 {
            let a = k as f32 / 16.0 * std::f32::consts::TAU;
            let p = c + Vec2::angled(a) * (r as f32 * 2.0);
            if !v.contains(p) || cube_area(v).contains(p) || grip_at(&h.app, v, p).is_some() {
                continue;
            }
            if what_is_at(h, p)["model"] == json!(id) {
                return p;
            }
        }
    }
    panic!("no free point on model {id}");
}

/// A point on the empty plate that no grip takes.
fn plate_point(h: &mut Harness) -> Pos2 {
    let v = view(h);
    for k in 0..200 {
        let p = Pos2::new(
            v.left() + v.width() * (0.1 + 0.8 * ((k * 37) % 100) as f32 / 100.0),
            v.top() + v.height() * (0.3 + 0.6 * ((k * 61) % 100) as f32 / 100.0),
        );
        if cube_area(v).contains(p) || grip_at(&h.app, v, p).is_some() {
            continue;
        }
        if what_is_at(h, p).get("plate_mm").is_some() {
            return p;
        }
    }
    panic!("no empty plate in view");
}

fn placement(h: &Harness, id: u64) -> Placement {
    h.app.placements[&id]
}

/// One block, selected, the camera close on it.
fn one_block(size: [f64; 3]) -> (Harness, u64) {
    let mut h = Harness::new();
    let id = h.add_block(size);
    h.look_at_models();
    h.step(Vec::new());
    (h, id)
}

const TOOLS: [Tool; 5] = [
    Tool::Select,
    Tool::Move,
    Tool::Rotate,
    Tool::Scale,
    Tool::LayFlat,
];

/// The user's complaint: with Move, Rotate or Scale in hand, dragging on
/// the plate or on the model's body turned or resized the model. Now a
/// drag anywhere off a grip turns the view (left), pans it (right) or the
/// wheel zooms it, exactly as with no tool, and the model stays put.
#[test]
fn a_drag_off_the_grips_moves_the_view_with_every_tool() {
    for tool in TOOLS {
        let (mut h, id) = one_block([20.0, 20.0, 20.0]);
        h.app.tool = tool;
        h.step(Vec::new());
        let before = placement(&h, id);
        for start in [body_point(&mut h, id), plate_point(&mut h)] {
            // Left: turns.
            let (yaw, pitch, ..) = camera(&h);
            drag(&mut h, start, start + Vec2::new(60.0, 25.0));
            let (yaw2, pitch2, ..) = camera(&h);
            assert!(
                (yaw2 - yaw).abs() > 5.0 && (pitch2 - pitch).abs() > 2.0,
                "{tool:?}: the view did not turn ({yaw} → {yaw2}, {pitch} → {pitch2})"
            );
            assert_eq!(placement(&h, id), before, "{tool:?}: the model changed");
            assert!(h.app.axis_drag.is_none());
            // Right: pans.
            let (.., target, _) = camera(&h);
            drag_with(
                &mut h,
                PointerButton::Secondary,
                start,
                start + Vec2::new(40.0, 0.0),
            );
            assert_ne!(camera(&h).2, target, "{tool:?}: the view did not pan");
            assert_eq!(placement(&h, id), before, "{tool:?}: the model changed");
            // The wheel: zooms.
            let d = camera(&h).3;
            h.step(vec![Event::PointerMoved(start)]);
            h.step(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, 80.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            }]);
            h.step(Vec::new());
            assert!(camera(&h).3 < d, "{tool:?}: the view did not zoom");
            assert_eq!(placement(&h, id), before, "{tool:?}: the model changed");
        }
        // Still selected: a drag is not a click.
        assert!(h.app.is_selected(id), "{tool:?}");
    }
}

/// Every grip of every tool changes the model, in the way it shows, and
/// the view not at all; one undo takes each drag back, redo brings it.
#[test]
fn each_grip_changes_only_the_model() {
    let kinds = [
        (Tool::Move, GripKind::Move, 3),
        (Tool::Move, GripKind::Plane, 1),
        (Tool::Rotate, GripKind::Rotate, 3),
        (Tool::Scale, GripKind::Scale, 3),
        (Tool::Scale, GripKind::Uniform, 1),
    ];
    let mut seen = 0;
    for (tool, kind, count) in kinds {
        let (mut h, id) = one_block([20.0, 20.0, 20.0]);
        h.app.uniform_scale = false;
        h.app.tool = tool;
        h.step(Vec::new());
        let v = view(&h);
        let all: Vec<_> = grips(&h.app, v)
            .into_iter()
            .filter(|g| g.kind == kind)
            .collect();
        assert_eq!(all.len(), count, "{kind:?}: {all:?}");
        for g in all {
            let before = placement(&h, id);
            let cam = camera(&h);
            let at =
                take_point(&h.app, v, &g).unwrap_or_else(|| panic!("{kind:?} {} covered", g.axis));
            // Hovering lights it: a hand to take it, and its name for agents.
            h.step(vec![Event::PointerMoved(at)]);
            h.step(Vec::new());
            assert_eq!(h.cursor, egui::CursorIcon::Grab, "{kind:?} {}", g.axis);
            assert_eq!(
                what_is_at(&mut h, at)["grip"],
                json!(crate::agent::tools::grip_name(kind, g.axis))
            );
            let dir = match kind {
                // Along the ring where it is taken.
                GripKind::Rotate => {
                    // (`at` is in whole points: the ring's nearest point.)
                    let k = (0..g.points.len() - 1)
                        .min_by(|&a, &b| {
                            (g.points[a] - at)
                                .length()
                                .total_cmp(&(g.points[b] - at).length())
                        })
                        .unwrap();
                    (g.points[k + 1] - g.points[k]).normalized()
                }
                GripKind::Move | GripKind::Scale => (g.points[1] - g.points[0]).normalized(),
                GripKind::Plane => Vec2::new(1.0, 0.3).normalized(),
                GripKind::Uniform => Vec2::new(1.0, -1.0).normalized(),
            };
            drag(&mut h, at, at + dir * 50.0);
            let after = placement(&h, id);
            assert_eq!(camera(&h), cam, "{kind:?} {}: the view moved", g.axis);
            let a = g.axis;
            let changed = |x: [f64; 3], y: [f64; 3]| -> Vec<usize> {
                (0..3).filter(|&k| (x[k] - y[k]).abs() > 1e-6).collect()
            };
            match kind {
                GripKind::Move => {
                    assert_eq!(changed(before.pos, after.pos), [a], "{after:?}");
                    assert_eq!((before.rot, before.scale), (after.rot, after.scale));
                }
                GripKind::Plane => {
                    assert_eq!(changed(before.pos, after.pos), [0, 1], "{after:?}");
                    assert_eq!((before.rot, before.scale), (after.rot, after.scale));
                }
                GripKind::Rotate => {
                    assert_eq!(changed(before.rot, after.rot), [a], "{after:?}");
                    assert_eq!(before.scale, after.scale);
                }
                GripKind::Scale => {
                    assert_eq!(changed(before.scale, after.scale), [a], "{after:?}");
                    assert!(after.scale[a] > 1.05, "{after:?}");
                    assert_eq!(before.rot, after.rot);
                }
                GripKind::Uniform => {
                    assert_eq!(changed(before.scale, after.scale), [0, 1, 2], "{after:?}");
                    assert!(
                        after
                            .scale
                            .iter()
                            .all(|s| (s - after.scale[0]).abs() < 1e-9)
                    );
                    assert!(after.scale[0] > 1.05, "{after:?}");
                    assert_eq!(before.rot, after.rot);
                }
            }
            h.key(Modifiers::COMMAND, Key::Z);
            assert_eq!(placement(&h, id), before, "{kind:?} {}: undo", g.axis);
            h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
            assert_eq!(placement(&h, id), after, "{kind:?} {}: redo", g.axis);
            h.key(Modifiers::COMMAND, Key::Z);
            seen += 1;
        }
    }
    assert_eq!(seen, 11);
}

/// Pressing a grip and letting go without moving keeps the selection; a
/// click on another model selects it with any tool.
#[test]
fn clicks_still_select_models_and_spare_the_grips() {
    for tool in [Tool::Move, Tool::Rotate, Tool::Scale] {
        let mut h = Harness::new();
        let a = h.add_block([10.0, 10.0, 10.0]);
        let b = h.add_block([10.0, 10.0, 10.0]);
        h.look_at_models();
        h.app.tool = tool;
        h.app.clear_selection();
        h.app.click_select(a, false);
        h.step(Vec::new());
        let v = view(&h);
        let g = grips(&h.app, v).into_iter().next().unwrap();
        let at = take_point(&h.app, v, &g).unwrap();
        h.click_at(at);
        assert_eq!(h.app.selection(), [a], "{tool:?}: a click on a grip");
        let on_b = body_point(&mut h, b);
        h.click_at(on_b);
        assert_eq!(
            h.app.selection(),
            [b],
            "{tool:?}: a click on the other model"
        );
        assert_eq!(h.app.tool, tool);
    }
}

/// The view pad's balls and rings (the sides) and its named edges and
/// corners turn the view, a drag on it turns it as a drag in the view
/// does, and Home goes home, whatever tool is in hand; the model never
/// changes.
#[test]
fn the_view_cube_works_with_every_tool() {
    for tool in TOOLS {
        let (mut h, id) = one_block([20.0, 20.0, 20.0]);
        h.app.tool = tool;
        h.step(Vec::new());
        let before = placement(&h, id);
        let v = view(&h);
        let area = cube_area(v);
        let spot_point = |h: &Harness, dir: [i8; 3]| {
            let cam = h.app.viewport.as_ref().unwrap().camera;
            (0..60 * 60)
                .map(|k| {
                    Pos2::new(
                        area.left() + area.width() * (k % 60) as f32 / 60.0,
                        area.top() + area.height() * (k / 60) as f32 / 60.0,
                    )
                })
                .find(|&p| cube_spot_at(&cam, v, p).is_some_and(|s| s.dir == dir))
                .unwrap_or_else(|| panic!("no {dir:?} on the pad"))
        };
        // A side by its ball or ring, an edge and a corner by name (the pad
        // shows the sides; Shift-drags and agents reach the rest), each
        // from the starting view.
        for (dir, yaw, pitch) in [
            ([0, 0, 1], 0.0, 89.0),
            ([0, -1, 0], 0.0, 0.0),
            ([0, -1, 1], 0.0, 45.0),
            ([-1, -1, 1], -45.0, 35.26),
        ] {
            let start = crate::viewport::Camera::default();
            h.app
                .viewport
                .as_mut()
                .unwrap()
                .camera
                .set_view(start.yaw, start.pitch);
            h.step(Vec::new());
            if dir.iter().filter(|&&d| d != 0).count() == 1 {
                let p = spot_point(&h, dir);
                h.click_at(p);
            } else {
                h.agent_ok("click", json!({"name": crate::view_tools::view_name(dir)}));
            }
            let t0 = std::time::Instant::now();
            while h.app.camera_move.is_some() {
                assert!(t0.elapsed().as_secs() < 5, "the glide never ended");
                std::thread::sleep(std::time::Duration::from_millis(10));
                h.step(Vec::new());
            }
            let (y, pi, ..) = camera(&h);
            assert!(
                (y - yaw).abs() < 0.01 && (pi - pitch).abs() < 0.01,
                "{tool:?} {dir:?}: looks from ({y}, {pi})"
            );
            assert_eq!(
                placement(&h, id),
                before,
                "{tool:?}: the cube changed the model"
            );
        }
        // A drag that starts on the cube turns the view.
        let (yaw, ..) = camera(&h);
        let c = crate::view_tools::cube_center(v);
        drag(&mut h, c, c + Vec2::new(-80.0, 0.0));
        assert!(
            (camera(&h).0 - yaw).abs() > 10.0,
            "{tool:?}: the cube's drag"
        );
        assert_eq!(
            placement(&h, id),
            before,
            "{tool:?}: the cube's drag changed the model"
        );
        assert!(h.app.axis_drag.is_none());
        // Home glides back to the starting angle.
        h.click("Home view");
        let t0 = std::time::Instant::now();
        while h.app.camera_move.is_some() {
            assert!(t0.elapsed().as_secs() < 5, "never got home");
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.step(Vec::new());
        }
        let home = crate::viewport::Camera::default();
        assert_eq!(
            (camera(&h).0, camera(&h).1),
            (home.yaw, home.pitch),
            "{tool:?}"
        );
        assert_eq!(
            placement(&h, id),
            before,
            "{tool:?}: Home changed the model"
        );
    }
}

/// Lay flat: click a side and it rests on the plate; the tool goes back to
/// Select and a drag then turns the view.
#[test]
fn lay_flat_rests_a_face_and_leaves_the_view_usable() {
    let (mut h, id) = one_block([10.0, 20.0, 40.0]);
    h.click("Lay flat…");
    assert_eq!(h.app.tool, Tool::LayFlat);
    // A side face (not the top): its normal is level.
    let c = h.project(h.app.scene.object(id).unwrap().world_bounds().center());
    let tries: Vec<Pos2> = (0..400)
        .map(|k| c + Vec2::new((k % 20) as f32 * 3.0 - 30.0, (k / 20) as f32 * 3.0 - 30.0))
        .collect();
    let p = tries
        .into_iter()
        .find(|&p| {
            let r = what_is_at(&mut h, p);
            r["model"] == json!(id) && r["normal"][2].as_f64().is_some_and(|z| z.abs() < 0.1)
        })
        .expect("a side face in view");
    h.click_at(p);
    let b = h.app.scene.object(id).unwrap().world_bounds();
    assert!(b.size().z < 25.0, "it lies down: {:?}", b.size());
    assert!(b.min.z.abs() < 1e-6, "on the plate: {}", b.min.z);
    assert_eq!(h.app.tool, Tool::Select);
    h.key(Modifiers::COMMAND, Key::Z);
    assert!((h.app.scene.object(id).unwrap().world_bounds().size().z - 40.0).abs() < 1e-6);
    // The view still turns.
    let yaw = camera(&h).0;
    let p = plate_point(&mut h);
    drag(&mut h, p, p + Vec2::new(50.0, 0.0));
    assert!((camera(&h).0 - yaw).abs() > 5.0);
}

/// The Object panel's other placement buttons work and keep the view.
#[test]
fn turn_mirror_and_single_resets_still_work() {
    let (mut h, id) = one_block([10.0, 20.0, 30.0]);
    let cam = camera(&h);
    h.click("Turn 90° X");
    assert!(
        (placement(&h, id).rot[0] - 90.0).abs() < 1e-6,
        "{:?}",
        placement(&h, id)
    );
    h.click("Reset rotation");
    assert_eq!(placement(&h, id).rot, [0.0; 3]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [2.0, 2.0, 2.0]}),
    );
    h.click("Reset scale");
    assert_eq!(placement(&h, id).scale, [1.0; 3]);
    assert_eq!(camera(&h), cam);
}

/// The user's ask: after turning, moving and scaling a model there was no
/// way back but undoing each step. Reset model puts the selection back as
/// it was opened, place, turn and size, as one undo step; agents do the
/// same with `set_model_placement` `reset`.
#[test]
fn reset_model_puts_it_back_as_it_was_opened() {
    let (mut h, id) = one_block([10.0, 20.0, 30.0]);
    let opened = placement(&h, id);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [30.0, -20.0, 4.0], "rotation": [30.0, 45.0, 60.0]}),
    );
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.5, 0.5, 2.0]}),
    );
    let posed = placement(&h, id);
    assert_ne!(posed, opened);
    h.click("Object More…");
    h.click("Reset model");
    assert_eq!(placement(&h, id), opened);
    let (msg, _) = h.app.message.clone().unwrap();
    assert!(
        msg.starts_with("Put 1 model back as it was opened"),
        "{msg}"
    );
    // One step back to the pose, and forward again.
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(placement(&h, id), posed);
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(placement(&h, id), opened);
    // Nothing to reset says so, and adds no undo step.
    let steps = h.app.undo.len();
    h.click("Object More…");
    h.click("Reset model");
    assert_eq!(h.app.undo.len(), steps);
    assert!(
        h.app
            .message
            .clone()
            .unwrap()
            .0
            .contains("nothing to reset")
    );
    // The agent's way, on a model that is not selected.
    let other = h.add_block([5.0, 5.0, 5.0]);
    h.app.clear_selection();
    h.app.click_select(other, false);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 90.0, 0.0]}),
    );
    let r = h.agent_ok("set_model_placement", json!({"id": id, "reset": true}));
    assert_eq!(placement(&h, id), opened, "{r}");
    assert_eq!(h.app.selection(), [other], "the selection stays");
    // Several selected: all of them, one step.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 90.0, 0.0]}),
    );
    h.agent_ok(
        "set_model_placement",
        json!({"id": other, "scale": [3.0, 3.0, 3.0]}),
    );
    h.app.click_select(id, true);
    let steps = h.app.undo.len();
    h.app.reset_models();
    assert_eq!(h.app.undo.len(), steps + 1);
    assert_eq!(placement(&h, id), opened);
    assert_eq!(placement(&h, other).scale, [1.0; 3]);
}

/// The support preset's Reset says what it resets: support settings, not
/// the model.
#[test]
fn the_support_settings_reset_is_named_for_what_it_resets() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.click("1  Prepare");
    h.app.supports.auto.spacing_mm = 5.5;
    h.step(Vec::new());
    h.step(Vec::new());
    h.reveal("Reset support settings");
    assert!(h.has("Reset support settings"), "{:?}", h.labels());
    assert!(!h.has("Reset to preset"));
}

/// Run P to the end.
fn run_p(h: &mut Harness) -> String {
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    let t0 = std::time::Instant::now();
    while crate::magic::running(&h.app) {
        assert!(t0.elapsed().as_secs() < HANG_SECS, "P never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step(Vec::new());
    }
    h.settle();
    h.app.message.clone().unwrap_or_default().0
}

/// A T, prepared by P, then turned on its side and moved by hand.
fn prepared_then_turned() -> (Harness, u64, Placement) {
    let mut h = Harness::new();
    let id = h.add_tee();
    let msg = run_p(&mut h);
    assert!(crate::panels::has_supports(&h.app, id), "{msg}");
    let prepared = placement(&h, id);
    h.click("1  Prepare");
    h.app.clear_selection();
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.click("Turn 90° X");
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [40.0, 30.0, prepared.pos[2]]}),
    );
    h.settle();
    (h, id, prepared)
}

/// P after a hand pose turns, places and supports the model again as it
/// would a model just opened; one undo takes it back to the hand pose.
#[test]
fn p_after_a_hand_pose_redoes_it() {
    let (mut h, id, prepared) = prepared_then_turned();
    // Saved when `RS_UI_PICTURES` names a folder: before and after P.
    h.picture("p-hand-1-turned");
    let supports = h.app.scene.supports.len();
    let msg = run_p(&mut h);
    h.picture("p-hand-2-redo");
    assert!(msg.starts_with("Reset to recommended settings"), "{msg}");
    let now = placement(&h, id);
    assert!(
        (0..3).all(|k| (now.rot[k] - prepared.rot[k]).abs() < 1e-6),
        "P's own turn again: {now:?} vs {prepared:?}"
    );
    assert!(crate::panels::has_supports(&h.app, id));
    // Its supports were placed afresh, not added to the old ones.
    let again = h.app.scene.supports.len();
    assert!(again <= supports + supports / 4 + 2, "{supports} → {again}");
    // One undo takes P's whole run back to the hand pose.
    h.key(Modifiers::COMMAND, Key::Z);
    assert!((placement(&h, id).rot[0] - prepared.rot[0]).abs() > 1.0);
}

/// With every model tool on and a model's grips showing, the plates
/// beside the live one behave as with no tool: a drag that starts over
/// one turns the view, and a click on one makes it the live plate.
#[test]
fn other_plates_still_switch_and_drags_over_them_turn_the_view() {
    for tool in [Tool::Move, Tool::Rotate, Tool::Scale] {
        let mut h = Harness::new();
        let id = h.add_tee();
        crate::plates::add(&mut h.app);
        h.add_block([20.0, 20.0, 10.0]);
        crate::plates::switch(&mut h.app, 0);
        crate::all_plates::fit_all(&mut h.app);
        h.settle();
        h.app.click_select(id, false);
        h.app.tool = tool;
        h.step(Vec::new());
        assert!(!grips(&h.app, view(&h)).is_empty(), "{tool:?}: grips shown");
        let [x, y] = crate::all_plates::offset(&h.app, 1);
        let size = [h.app.printer.size_x_mm, h.app.printer.size_y_mm];
        // An empty corner of plate 2, clear of every grip.
        let corner = h.project(rs_mesh::Vec3::new(
            x + size[0] * 0.35,
            y + size[1] * 0.3,
            0.0,
        ));
        assert!(grip_at(&h.app, view(&h), corner).is_none(), "{tool:?}");
        let (before, cam) = (placement(&h, id), camera(&h));

        drag(&mut h, corner, corner + Vec2::new(90.0, 30.0));
        assert_ne!(camera(&h), cam, "{tool:?}: the drag turned the view");
        assert_eq!(placement(&h, id), before, "{tool:?}: the model stayed");
        assert_eq!(h.app.plates.current, 0, "{tool:?}: a drag switches nothing");

        crate::all_plates::fit_all(&mut h.app);
        h.settle();
        let corner = h.project(rs_mesh::Vec3::new(
            x + size[0] * 0.35,
            y + size[1] * 0.3,
            0.0,
        ));
        h.click_at(corner);
        assert_eq!(
            h.app.plates.current, 1,
            "{tool:?}: the click switched plates"
        );
        assert_eq!(
            h.app.placements.get(&id).copied().unwrap_or(before),
            before,
            "{tool:?}: plate 1's model kept its place"
        );
    }
}

/// Agents see the grips with where to take them, and drag them as a
/// person does; a drag elsewhere turns the view.
#[test]
fn agents_see_and_drag_the_grips() {
    let (mut h, id) = one_block([20.0, 20.0, 20.0]);
    h.app.tool = Tool::Rotate;
    h.step(Vec::new());
    let state = h.agent_ok("get_state", json!({}));
    let ring = state["grips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "Rotate ring Z")
        .unwrap_or_else(|| panic!("{state}"))
        .clone();
    let at = Pos2::new(
        ring["at"][0].as_f64().unwrap() as f32,
        ring["at"][1].as_f64().unwrap() as f32,
    );
    let c = h.project(h.app.scene.object(id).unwrap().world_bounds().center());
    // Round the ring: a quarter turn of the pointer about its middle.
    let to = c + (at - c).rot90();
    let cam = camera(&h);
    h.agent_ok(
        "drag",
        json!({"from": [at.x, at.y], "to": [to.x, to.y], "steps": 20}),
    );
    assert!(
        placement(&h, id).rot[2].abs() > 20.0,
        "{:?}",
        placement(&h, id)
    );
    assert_eq!(camera(&h), cam);
    let p = plate_point(&mut h);
    let rot = placement(&h, id).rot;
    h.agent_ok("drag", json!({"from": [p.x, p.y], "to": [p.x + 60.0, p.y]}));
    assert_ne!(camera(&h).0, cam.0);
    assert_eq!(placement(&h, id).rot, rot);
}

/// Every grip point `get_state` gives agents (in whole points) takes that
/// very grip, seen from many sides, with every tool: found live, where a
/// rounded ring point fell to the ring crossing it.
#[test]
fn every_grip_point_agents_get_takes_that_grip() {
    for tool in TOOLS {
        let (mut h, _) = one_block([20.0, 30.0, 10.0]);
        h.app.tool = tool;
        for (yaw, pitch) in [
            (30.0, 20.0),
            (150.0, 25.0),
            (-120.0, 40.0),
            (200.0, 15.0),
            (75.0, 60.0),
            (-30.0, 5.0),
            (110.0, -20.0),
        ] {
            h.app.viewport.as_mut().unwrap().camera.set_view(yaw, pitch);
            h.step(Vec::new());
            let state = h.agent_ok("get_state", json!({}));
            for g in state["grips"].as_array().into_iter().flatten() {
                let hit = h.agent_ok("what_is_at", json!({"x": g["at"][0], "y": g["at"][1]}));
                assert_eq!(
                    hit["grip"], g["name"],
                    "{tool:?} from ({yaw}, {pitch}): {g} is {hit}"
                );
            }
        }
    }
}

/// An AI clicking the view cube by its name (no pointer, as a screen
/// reader's click) looks from the side facing it, with a tool on.
#[test]
fn the_view_cube_clicked_by_name_looks_from_the_side_facing_you() {
    let (mut h, id) = one_block([20.0, 20.0, 20.0]);
    h.app.tool = Tool::Move;
    h.app
        .viewport
        .as_mut()
        .unwrap()
        .camera
        .set_view(170.0, 20.0);
    h.step(Vec::new());
    let before = placement(&h, id);
    h.agent_ok("click", json!({"name": "View cube"}));
    h.settle();
    while h.app.camera_move.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    let (yaw, pitch, ..) = camera(&h);
    assert!(
        (yaw.rem_euclid(360.0) - 180.0).abs() < 0.01 && pitch.abs() < 0.01,
        "looks from ({yaw}, {pitch})"
    );
    assert_eq!(placement(&h, id), before);
}
