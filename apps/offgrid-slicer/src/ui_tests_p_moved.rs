//! P (Prepare everything) on several models while the plate changes under
//! it: a model deleted, moved or tilted while its supports are being
//! placed. P counts what it really did, supports every model left on the
//! plate, and never asks to be run again for its own steps.

use eframe::egui::{Key, Modifiers};

use crate::app::Screen;
use crate::ui_tests::{HANG_SECS, Harness};

/// An open tube standing on the plate: `od` across, walls `wall` thick,
/// `height` tall (like the user's maze core and sleeve).
fn tube(od: f64, wall: f64, height: f64) -> rs_mesh::Mesh {
    let ring = |r: f64| -> Vec<[f64; 2]> {
        (0..64)
            .map(|k| {
                let a = f64::from(k) / 64.0 * std::f64::consts::TAU;
                [r * a.cos(), r * a.sin()]
            })
            .collect()
    };
    rs_mesh::shapes::extrude(&[ring(od / 2.0), ring(od / 2.0 - wall)], height)
}

fn message(h: &Harness) -> (String, bool) {
    h.app.message.clone().unwrap_or_default()
}

/// Two tubes on the plate, P pressed, run until the supports of the first
/// model P works on are being placed (its orientation has landed). Returns
/// that model and the other.
fn p_until_placing_supports(h: &mut Harness) -> (u64, u64) {
    let a = h.add_mesh(tube(66.0, 3.0, 85.0));
    let b = h.add_mesh(tube(64.0, 3.0, 84.0));
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    assert!(crate::magic::running(&h.app));
    let t0 = std::time::Instant::now();
    loop {
        h.step(Vec::new());
        // Orienting holds `then_support`; once it is taken, the job is the
        // supports of the model just oriented.
        if h.app.work_job.is_some() && h.app.orient.then_support.is_none() {
            break;
        }
        assert!(t0.elapsed().as_secs() < HANG_SECS, "never placed supports");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // P takes the models in the plate's order: `b` is still to come.
    assert!(!crate::panels::has_supports(&h.app, b));
    (a, b)
}

/// No word of anything moving, and nothing to run again.
fn plain(msg: &str) {
    assert!(!msg.contains("meanwhile"), "{msg}");
    assert!(!msg.contains("run it again"), "{msg}");
}

/// The user's run: a model deleted while P placed its supports. It is not
/// "moved", it is not counted as supported, and the other model is still
/// prepared and the plate sliced.
#[test]
fn p_with_a_model_deleted_meanwhile_prepares_the_rest() {
    let mut h = Harness::new();
    let (gone, other) = p_until_placing_supports(&mut h);
    h.app.click_select(gone, false);
    h.app.delete_selected();
    h.settle();
    assert!(!crate::magic::running(&h.app));
    let (msg, warn) = message(&h);
    plain(&msg);
    assert!(h.app.scene.object(gone).is_none());
    assert!(crate::panels::has_supports(&h.app, other), "{msg}");
    assert!(msg.contains("Oriented and supported 1 model;"), "{msg}");
    assert!(
        msg.contains("1 model was deleted before it was done"),
        "{msg}"
    );
    assert!(msg.contains("arranged 1 object(s)"), "{msg}");
    assert!(!warn, "{msg}");
    // No supports left behind for the deleted model.
    let key = crate::supports::obj_key(gone);
    assert!(
        !h.app
            .scene
            .supports
            .iter()
            .any(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
    );
    assert_eq!(h.app.screen, Screen::Preview, "{msg}");
    h.settle();
    assert!(h.app.sliced.as_ref().is_some_and(|s| !s.layers.is_empty()));
    h.picture("p-model-deleted-meanwhile");
}

/// Every model deleted while P runs: nothing is arranged or sliced, and P
/// says so plainly.
#[test]
fn p_with_every_model_deleted_meanwhile_says_nothing_is_left() {
    let mut h = Harness::new();
    let (a, b) = p_until_placing_supports(&mut h);
    h.app.click_select(a, false);
    h.app.click_select(b, true);
    h.app.delete_selected();
    h.settle();
    assert!(!crate::magic::running(&h.app));
    let (msg, _) = message(&h);
    plain(&msg);
    assert!(
        msg.starts_with("Nothing left on the plate to prepare"),
        "{msg}"
    );
    assert!(!msg.contains("arranged"), "{msg}");
    assert_eq!(h.app.screen, Screen::Prepare, "{msg}");
    assert!(h.app.scene.supports.is_empty());
}

/// A model slid across the plate while its supports were being placed:
/// they go with it, as they would had it moved after them.
#[test]
fn p_with_a_model_moved_meanwhile_keeps_its_supports_under_it() {
    let mut h = Harness::new();
    let (moved, other) = p_until_placing_supports(&mut h);
    let mut p = h.app.placements[&moved];
    p.pos[0] += 7.0;
    p.pos[1] -= 4.0;
    h.app.placements.insert(moved, p);
    h.app.apply_placement(moved);
    h.settle();
    let (msg, _) = message(&h);
    plain(&msg);
    assert!(msg.contains("Oriented and supported 2 models"), "{msg}");
    for id in [moved, other] {
        assert!(crate::panels::has_supports(&h.app, id), "{id}: {msg}");
    }
    // Each support's tip is on its model's surface.
    for id in [moved, other] {
        let o = h.app.scene.object(id).unwrap();
        let world = o.world_mesh();
        let bvh = rs_mesh::Bvh::build(&world);
        let key = crate::supports::obj_key(id);
        for s in h
            .app
            .scene
            .supports
            .iter()
            // Braces start on another support.
            .filter(|s| {
                s.object_id_tip.as_deref() == Some(key.as_str()) && s.parent_tip_id.is_none()
            })
        {
            let tip = rs_mesh::Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
            assert!(
                bvh.closest_point(tip, 0.05).is_some(),
                "a tip of {id} is off its model: {tip:?}"
            );
        }
    }
    assert!(crate::support_filters::find_inside(&mut h.app).is_empty());
    assert_eq!(h.app.screen, Screen::Preview, "{msg}");
}

/// A model tilted while its supports were being placed: they no longer
/// fit its overhangs, so they are placed again for the new tilt before P
/// goes on.
#[test]
fn p_with_a_model_tilted_meanwhile_supports_it_as_it_now_stands() {
    let mut h = Harness::new();
    let (tilted, other) = p_until_placing_supports(&mut h);
    let mut p = h.app.placements[&tilted];
    p.rot[0] += 20.0;
    h.app.placements.insert(tilted, p);
    h.app.apply_placement(tilted);
    let tilt = h.app.scene.object(tilted).unwrap().transform;
    h.settle();
    let (msg, _) = message(&h);
    plain(&msg);
    assert!(msg.contains("Oriented and supported 2 models"), "{msg}");
    for id in [tilted, other] {
        assert!(crate::panels::has_supports(&h.app, id), "{id}: {msg}");
    }
    // Arranging may slide or turn it about Z, never tilt it back.
    let now = h.app.scene.object(tilted).unwrap().transform;
    let up = |t: &rs_mesh::Mat4| {
        t.transform_point(rs_mesh::Vec3::Z) - t.transform_point(rs_mesh::Vec3::ZERO)
    };
    assert!((up(&now).z - up(&tilt).z).abs() < 1e-6, "{msg}");
    assert!(crate::support_filters::find_inside(&mut h.app).is_empty());
}

/// P on one model, and on three: each counts its models, and the note goes
/// with the slice it led to.
#[test]
fn p_counts_one_model_and_several() {
    let mut h = Harness::new();
    h.add_mesh(tube(40.0, 3.0, 30.0));
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    let (msg, warn) = message(&h);
    assert!(
        msg.contains("Oriented and supported 1 model; arranged 1 object(s)"),
        "{msg}"
    );
    assert!(!warn, "{msg}");
    h.settle();
    let (msg, _) = message(&h);
    assert!(msg.contains("Sliced"), "{msg}");

    let mut h = Harness::new();
    for _ in 0..3 {
        h.add_tee();
    }
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    let (msg, _) = message(&h);
    assert!(
        msg.contains("Oriented and supported 3 models; arranged 3 object(s)"),
        "{msg}"
    );
    plain(&msg);
}

/// What P said goes with the slice of the plate it prepared, not with a
/// later slice of a plate changed since.
#[test]
fn p_note_does_not_join_a_slice_of_a_changed_plate() {
    let mut h = Harness::new();
    h.add_tee();
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    let t0 = std::time::Instant::now();
    while crate::magic::running(&h.app) {
        h.step(Vec::new());
        assert!(t0.elapsed().as_secs() < HANG_SECS, "P never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(h.app.prepared_note.is_some());
    // Another model before the slice of the prepared plate is in.
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    let (msg, _) = message(&h);
    assert!(msg.starts_with("Sliced"), "{msg}");
    assert!(h.app.prepared_note.is_none());
}

/// A model left without supports when P ends (here they were deleted while
/// P worked on the next model): P says so and does not go on to slice a
/// model hanging in the resin.
#[test]
fn p_with_a_model_left_unsupported_says_so_and_does_not_slice() {
    let mut h = Harness::new();
    let (bare, other) = p_until_placing_supports(&mut h);
    // Wait for its supports, and for P to start on the other model.
    let t0 = std::time::Instant::now();
    while h.app.orient.then_support != Some(other) {
        h.step(Vec::new());
        assert!(
            t0.elapsed().as_secs() < HANG_SECS,
            "never reached the other"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(crate::panels::has_supports(&h.app, bare));
    let key = crate::supports::obj_key(bare);
    h.app
        .scene
        .supports
        .retain(|s| s.object_id_tip.as_deref() != Some(key.as_str()));
    h.app.changed();
    h.settle();
    let (msg, warn) = message(&h);
    plain(&msg);
    assert!(
        msg.contains("Oriented and supported 1 model; 1 model got no supports"),
        "{msg}"
    );
    assert!(warn, "{msg}");
    assert_eq!(h.app.screen, Screen::Prepare, "{msg}");
    assert!(h.app.prepared_note.is_none());
}
