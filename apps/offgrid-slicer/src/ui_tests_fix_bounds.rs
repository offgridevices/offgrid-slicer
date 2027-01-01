//! Placement tools, arrange, and parts outside the printable space
//! (PLACEMENT-2, 3, 6, 8, 9, 12; SLICING-1, 2), as a person and an agent
//! use them. Several tests began as the test campaign's probes
//! (`ui_tests_probe_placement.rs`, `ui_tests_probe_slicing.rs`).

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

// ----- helpers -----------------------------------------------------------------

fn bounds(h: &Harness, id: u64) -> rs_mesh::Aabb {
    h.app.scene.object(id).unwrap().world_bounds()
}

fn msg(h: &Harness) -> String {
    h.app.message.clone().map(|m| m.0).unwrap_or_default()
}

fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

fn fresh(h: &Harness) -> bool {
    h.app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == h.app.version)
}

/// A fresh, empty folder of its own for one test.
fn folder(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-fix-bounds-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Open the Export step and wait for whatever slicing it starts.
fn to_export(h: &mut Harness) {
    h.click("2  Preview");
    h.settle();
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "slicing never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    h.settle();
}

fn select(h: &mut Harness, ids: &[u64]) {
    h.app.clear_selection();
    for (i, id) in ids.iter().enumerate() {
        h.app.click_select(*id, i > 0);
    }
    h.step(Vec::new());
}

const TOO_BIG: &str = "Not sliced: 1 model(s) do not fit the printer; scale or cut them";
const REACHES_OUT: &str =
    "Not sliced: 1 model(s) reach outside the printable area; move them in or arrange the plate";
const SUPPORTS_OUT: &str =
    "Not sliced: supports or a raft reach past the plate's edge; move the models in";

// ----- PLACEMENT-2: turns past a full turn ----------------------------------------

/// A turn of 450° asked of an agent is a full turn and a quarter: the
/// model ends a quarter turned (there is no limit), not cut to 360°.
#[test]
fn rotation_past_a_full_turn_keeps_its_direction() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 10.0, 5.0]);
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, 450.0]}),
    );
    assert!(r.get("limited").is_none(), "{r}");
    let s = bounds(&h, id).size();
    assert!(
        (s.x - 10.0).abs() < 1e-6 && (s.y - 30.0).abs() < 1e-6,
        "{s:?}"
    );
    assert_eq!(h.app.placements[&id].rot[2], 90.0);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 0.0, -450.0]}),
    );
    assert_eq!(h.app.placements[&id].rot[2], -90.0);
    // A full turn either way is kept as it is.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [360.0, 0.0, -360.0]}),
    );
    assert_eq!(h.app.placements[&id].rot, [360.0, 0.0, -360.0]);
    assert_eq!(crate::limits::turn_deg(f64::NAN), 0.0);
}

/// Typed into the Object panel, or set there by an agent, a turn past a
/// full one keeps its direction too.
#[test]
fn typed_rotation_past_a_full_turn_keeps_its_direction() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 10.0, 5.0]);
    h.settle();
    h.agent_ok(
        "type_text",
        json!({"name": "Rotation Z", "text": "450", "replace": true}),
    );
    h.agent_ok("press_key", json!({"keys": "return"}));
    h.step(Vec::new());
    assert_eq!(h.app.placements[&id].rot[2], 90.0);
    let s = bounds(&h, id).size();
    assert!((s.x - 10.0).abs() < 1e-6, "{s:?}");
    let r = h.agent_ok("set_value", json!({"name": "Rotation X", "value": -450.0}));
    h.step(Vec::new());
    assert_eq!(h.app.placements[&id].rot[0], -90.0, "{r}");
}

// ----- PLACEMENT-3: the Object panel's buttons with several models selected -------

/// The panel says its buttons act on every selected model; Drop to plate
/// must then lower all of them, in one undo step.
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
    select(&mut h, &[a, b]);
    assert!(
        h.has("and 1 more selected: the buttons below act on all of them"),
        "{:?}",
        h.labels()
    );
    let steps = undo_steps(&h);
    h.click("Drop to plate");
    for id in [a, b] {
        assert!(bounds(&h, id).min.z.abs() < 1e-6, "model {id} still lifted");
    }
    assert_eq!(undo_steps(&h), steps + 1, "one undo step");
    h.key(Modifiers::COMMAND, Key::Z);
    for id in [a, b] {
        assert!((bounds(&h, id).min.z - 6.0).abs() < 1e-6, "model {id}");
    }
}

#[test]
fn reset_rotation_and_scale_act_on_every_selected_model() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 20.0, 5.0]);
    let b = h.add_block([10.0, 20.0, 5.0]);
    for id in [a, b] {
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "rotation": [0.0, 0.0, 45.0], "scale": [2.0, 2.0, 2.0]}),
        );
    }
    select(&mut h, &[a, b]);
    h.click("Reset rotation");
    h.click("Reset scale");
    for id in [a, b] {
        assert_eq!(h.app.placements[&id].rot, [0.0; 3], "model {id}");
        assert_eq!(h.app.placements[&id].scale, [1.0; 3], "model {id}");
    }
}

/// Centre and Fit to build volume move and scale the selection together:
/// their outline centred, their layout kept.
#[test]
fn centre_and_fit_act_on_the_selection_together() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 10.0, 10.0]);
    let b = h.add_block([20.0, 10.0, 5.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": a, "position": [-50.0, 30.0, 0.0]}),
    );
    h.agent_ok(
        "set_model_placement",
        json!({"id": b, "position": [10.0, 30.0, 0.0]}),
    );
    select(&mut h, &[a, b]);
    let gap = |h: &Harness| bounds(h, b).center().x - bounds(h, a).center().x;
    let both = |h: &Harness| bounds(h, a).union(bounds(h, b));
    let steps = undo_steps(&h);
    h.click("Centre");
    let c = both(&h).center();
    assert!(c.x.abs() < 1e-6 && c.y.abs() < 1e-6, "{c:?}");
    assert!((gap(&h) - 60.0).abs() < 1e-6, "layout kept: {}", gap(&h));
    assert_eq!(undo_steps(&h), steps + 1);

    h.click("Fit to build volume");
    let s = both(&h).size();
    let p = &h.app.printer;
    let (px, py, pz) = (p.size_x_mm, p.size_y_mm, p.size_z_mm);
    assert!(s.x <= px && s.y <= py && s.z <= pz, "{s:?}");
    let fill = (s.x / px).max(s.y / py).max(s.z / pz);
    assert!(fill > 0.95, "fills the printer: {s:?}");
    let c = both(&h).center();
    assert!(c.x.abs() < 1e-6 && c.y.abs() < 1e-6, "{c:?}");
    // Scaled together: each by the same factor, the gap with them.
    let f = bounds(&h, a).size().x / 10.0;
    assert!((bounds(&h, b).size().x / 20.0 - f).abs() < 1e-9);
    assert!((gap(&h) - 60.0 * f).abs() < 1e-6, "{}", gap(&h));
    assert!(crate::edit::outside_now(&mut h.app).is_empty());
    assert_eq!(undo_steps(&h), steps + 2);
}

// ----- PLACEMENT-6: Arrange past the plate limit --------------------------------

/// 120 copies of a 100 × 100 mm block need about 60 new plates; Arrange
/// stops at 50 and must say so, not call the rest too big.
#[test]
fn arrange_past_fifty_plates_says_what_happened() {
    let mut h = Harness::new();
    h.add_block([100.0, 100.0, 5.0]);
    h.app.copies = 120;
    h.settle();
    h.click("Make copies");
    let m = msg(&h);
    assert!(!m.contains("too big for the printer"), "{m}");
    assert!(
        m.contains("stay where they were: Arrange makes at most 50 new plates at a time"),
        "{m}"
    );
    assert!(h.app.message.as_ref().is_some_and(|m| m.1), "a warning");
}

// ----- PLACEMENT-8: holes cut out of a model go with it --------------------------

/// A free object cut out as a hole stays where it cuts when Arrange moves
/// its model, and goes with the model to another plate.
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
    let offset = |h: &Harness| {
        let (mb, hb) = (bounds(h, m), bounds(h, hole));
        (hb.center() - mb.center(), mb, hb)
    };
    let (d, mb, hb) = offset(&h);
    assert!(
        d.x.abs() < 1e-6 && d.y.abs() < 1e-6,
        "hole left behind: model {mb:?}, hole {hb:?}"
    );
    // To a new plate: the hole goes along.
    select(&mut h, &[m]);
    let to = crate::plates::move_selection(&mut h.app, crate::plates::Dest::New)
        .unwrap()
        .plate;
    assert_eq!(h.app.plates.current, to);
    assert!(h.app.scene.object(hole).is_some() && h.app.scene.object(m).is_some());
    crate::plates::switch(&mut h.app, 0);
    assert!(h.app.scene.object(hole).is_none(), "the hole stayed behind");
}

// ----- PLACEMENT-12: scaling with the scale box in the view --------------------

/// Dragging to scale keeps every selected model within the sizes the
/// panel allows (0.01 mm to the largest printer), not 0.001× to 100×.
#[test]
fn drag_scaling_keeps_to_the_size_limits() {
    let mut h = Harness::new();
    let small = h.add_block([0.5, 0.5, 0.5]);
    let large = h.add_block([5.0, 5.0, 5.0]);
    select(&mut h, &[small, large]);
    let lim = crate::limits::SIZE_MM;
    for _ in 0..200 {
        h.app.scale_selection(1.1);
    }
    let (s, l) = (bounds(&h, small).size().x, bounds(&h, large).size().x);
    assert!((l - lim.max).abs() < 1e-6, "large stops at the most: {l}");
    assert!(s > 100.0, "the small one went past 100×: {s}");
    assert!(
        (l / s - 10.0).abs() < 1e-6,
        "kept their sizes to each other"
    );
    for _ in 0..400 {
        h.app.scale_selection(0.9);
    }
    let s = bounds(&h, small).size().x;
    assert!((s - lim.min).abs() < 1e-9, "small stops at the least: {s}");
}

// ----- outside the printable space: one decision -----------------------------------

/// Supports that stand a little past the plate's edge, no more than their
/// own thickness with tip and foot on the plate, are cut back to the edge
/// and sliced with a warning that says how far. One whose foot stands off
/// the plate is not cut: marked red, on the problems card, at export, not
/// sliced, and an agent hears why.
#[test]
fn supports_past_the_edge_are_warned_about() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let px = h.app.printer.size_x_mm / 2.0;
    // The tee's slab 0.2 mm inside the edge; its outer supports reach a
    // little past it.
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [px - 15.2, 0.0, h.app.placements[&id].pos[2]]}),
    );
    h.settle();
    let out = crate::edit::outside_now(&mut h.app);
    assert!(out.is_empty(), "trimmed, not refused: {out:?}");
    h.step(Vec::new());
    let trimmed = h
        .app
        .plate_warnings
        .iter()
        .find(|w| w.contains("at the plate's edge are trimmed by up to"))
        .cloned();
    assert!(trimmed.is_some(), "{:?}", h.app.plate_warnings);
    let state = h.agent_ok("get_state", json!({}));
    assert!(state["outside"].is_null(), "{state}");
    let t = &state["supports_trimmed"];
    assert!(t["count"].as_u64().unwrap_or(0) > 0, "{state}");
    let by = t["up_to_mm"].as_f64().unwrap_or(0.0);
    assert!(by > 0.0 && by <= 1.5, "{state}");
    assert_eq!(t["message"].as_str(), trimmed.as_deref(), "{state}");

    // A support leaning out to a foot past the edge stays refused.
    let b = h.app.scene.object(id).expect("tee").world_bounds();
    h.app.scene.supports.push(rs_scene::ParametricSupport {
        id: "out".into(),
        object_id_tip: Some(crate::supports::obj_key(id)),
        tip: [b.max.x - 1.0, 0.0, b.min.z + 10.0],
        tip_normal: [0.0, 0.0, -1.0],
        base: [px + 4.0, 0.0, 0.0],
        ..Default::default()
    });
    h.app.changed();
    h.settle();
    let out = crate::edit::outside_now(&mut h.app);
    assert!(out.models.is_empty(), "{out:?}");
    assert!(out.supports && out.sides[1], "{out:?}");
    h.step(Vec::new());
    assert!(
        h.app
            .plate_warnings
            .iter()
            .any(|w| w == "Supports or a raft reach past the plate's edge"),
        "{:?}",
        h.app.plate_warnings
    );
    assert!(
        crate::panels::export_checks(&mut h.app)
            .iter()
            .any(|c| c == SUPPORTS_OUT)
    );
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["outside"]["supports_or_raft"], true, "{state}");
    assert_eq!(state["outside"]["not_sliced_because"], SUPPORTS_OUT);
    // The Export step does not slice it, and says why.
    to_export(&mut h);
    assert!(!fresh(&h));
    assert!(h.has(SUPPORTS_OUT), "{:?}", h.labels());
    // Nothing waits for a slice that will not come.
    h.agent_ok("wait_until_idle", json!({"timeout_s": 5}));
    let dir = folder("supports");
    let e = h
        .agent("export_print_file", json!({"path": dir.join("x.goo")}))
        .unwrap_err();
    assert!(e.contains(SUPPORTS_OUT), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model right at the plate's front edge, held there by supports, as
/// automatic supports leave a part nearly as deep as the plate: a support
/// straight under its edge has its shaft's own thickness cut back to the
/// plate and the plate slices with a warning; one whose tip leans out past
/// the edge (a contact facing out and down) reaches further than its
/// thickness and still stops the slice.
#[test]
fn supports_at_the_front_edge_are_trimmed_or_refused() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 5.0]);
    let hy = h.app.printer.size_y_mm / 2.0;
    let place = |h: &mut Harness, y: f64| {
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "position": [0.0, y, 5.0]}),
        );
    };
    place(&mut h, 0.0);
    let b = h.app.scene.object(id).expect("block").world_bounds();
    place(&mut h, -hy + 0.3 - b.min.y);
    let b = h.app.scene.object(id).expect("block").world_bounds();
    assert!((b.min.y - (-hy + 0.3)).abs() < 1e-6, "{b:?}");
    assert!(b.min.z > 4.0, "{b:?}");
    let support = |name: &str, x: f64, normal: [f64; 3]| rs_scene::ParametricSupport {
        id: name.into(),
        object_id_tip: Some(crate::supports::obj_key(id)),
        tip: [x, b.min.y, b.min.z],
        tip_normal: normal,
        base: [x, b.min.y + 3.0, 0.0],
        ..Default::default()
    };
    h.app
        .scene
        .supports
        .push(support("edge", -5.0, [0.0, 0.0, -1.0]));
    h.app.changed();
    h.settle();
    let out = crate::edit::outside_now(&mut h.app);
    assert!(out.is_empty(), "{out:?}");
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["supports_trimmed"]["count"], 1, "{state}");
    assert!(state["outside"].is_null(), "{state}");
    to_export(&mut h);
    assert!(fresh(&h), "not sliced: {:?}", h.labels());

    // Leaning out like the contacts on a curved underside at the edge.
    h.app
        .scene
        .supports
        .push(support("lean", 5.0, [0.0, -0.6, -0.8]));
    h.app.changed();
    h.settle();
    let out = crate::edit::outside_now(&mut h.app);
    let state = h.agent_ok("get_state", json!({}));
    assert!(
        out.supports && out.sides[2] && out.models.is_empty(),
        "{out:?} {}",
        state["supports_trimmed"]
    );
    assert_eq!(
        state["outside"]["not_sliced_because"], SUPPORTS_OUT,
        "{state}"
    );
    assert_eq!(state["supports_trimmed"]["count"], 1, "{state}");
}

/// Arranging keeps the tilt a model was given: one that fits the printer
/// only with another tilt is left exactly as it was turned, the answer says
/// so, and it is not sliced. One that fits as it was tilted only moves.
/// (A model nobody tilted may be: see
/// `arrange_tilts_a_model_that_only_fits_tilted`.)
#[test]
fn arrange_keeps_the_tilt_a_model_was_given() {
    let mut h = Harness::new();
    // Over 235 mm long on a 219 x 123 mm plate, however it is turned on
    // it, tilted this way; flat it fits.
    let id = h.add_block([200.0, 40.0, 150.0]);
    let asked = [3.8, -37.1, 3.8];
    h.agent_ok("set_model_placement", json!({"id": id, "rotation": asked}));
    let r = h.agent_ok("press_key", json!({"keys": "a"}));
    assert_eq!(h.app.placements[&id].rot, asked, "{r}");
    let m = r["message"].as_str().unwrap_or_default();
    assert!(
        m.contains("block does not fit the printer tilted as it is"),
        "{r}"
    );
    assert!(!m.contains("too big for the printer"), "{r}");
    assert_eq!(r["error"], true, "{r}");
    to_export(&mut h);
    assert!(h.app.sliced.is_none());
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["outside"]["too_big"], json!([id]), "{state}");

    // Put back as it was opened, it fits.
    h.click("1  Prepare");
    h.agent_ok("set_model_placement", json!({"id": id, "reset": true}));
    h.agent_ok("press_key", json!({"keys": "a"}));
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{}", msg(&h));

    // One that fits as it was tilted keeps the tilt too.
    let mut h = Harness::new();
    let id = h.add_block([60.0, 40.0, 30.0]);
    h.agent_ok("set_model_placement", json!({"id": id, "rotation": asked}));
    h.agent_ok("press_key", json!({"keys": "a"}));
    let rot = h.app.placements[&id].rot;
    assert_eq!(rot[..2], asked[..2], "{rot:?}");
    assert!(!msg(&h).contains("does not fit"), "{}", msg(&h));
}

/// A model taller than the printer is not sliced by the Export step, as
/// by P, and the agent's export refuses it with the reason (SLICING-1).
#[test]
fn a_model_taller_than_the_printer_cannot_be_exported() {
    let mut h = Harness::new();
    let top = h.app.printer.size_z_mm;
    let id = h.add_block([10.0, 10.0, top + 10.0]);
    to_export(&mut h);
    assert!(h.app.sliced.is_none(), "sliced");
    assert!(h.has(TOO_BIG), "{:?}", h.labels());
    let dir = folder("tall");
    let path = dir.join("tall.goo");
    let e = h
        .agent("export_print_file", json!({"path": path}))
        .unwrap_err();
    assert!(e.contains(TOO_BIG), "{e}");
    assert!(!path.exists());
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["outside"]["too_big"], json!([id]), "{state}");
    assert_eq!(state["outside"]["sides"], json!(["top"]), "{state}");
    assert_eq!(state["models"][0]["outside"], true, "{state}");
    // (P lays such a block down, and then slices it; one too big every
    // way it is turned P refuses with the same words: see
    // `p_with_a_model_too_big_stays_and_says_why`.)
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model reaching past the screen's edge is not sliced (the part
/// outside would be cut off); once arranged in, it slices and exports
/// (SLICING-2).
#[test]
fn a_model_reaching_off_the_screen_cannot_be_exported() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 3.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [100.0, 0.0, 0.0]}),
    );
    h.settle();
    to_export(&mut h);
    assert!(h.app.sliced.is_none());
    assert!(h.has(REACHES_OUT), "{:?}", h.labels());
    let dir = folder("offscreen");
    let path = dir.join("off.goo");
    let e = h
        .agent("export_print_file", json!({"path": path}))
        .unwrap_err();
    assert!(e.contains(REACHES_OUT), "{e}");
    assert!(!path.exists());
    // Arranged onto the plate, it slices whole and exports.
    h.key(Modifiers::NONE, Key::A);
    h.settle();
    assert_eq!(h.app.screen, Screen::Preview);
    to_export(&mut h);
    assert!(fresh(&h), "{}", msg(&h));
    let v = h.app.sliced.as_ref().unwrap().volume_mm3;
    assert!((v - 1200.0).abs() < 30.0, "{v}");
    h.agent_ok("export_print_file", json!({"path": path}));
    assert!(path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Export all plates: a plate with a model too big is not sliced, and the
/// message says which and why; the other plates are written.
#[test]
fn export_all_plates_skips_a_plate_reaching_outside() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    let top = h.app.printer.size_z_mm;
    h.add_block([10.0, 10.0, top + 10.0]);
    crate::plates::move_selection(&mut h.app, crate::plates::Dest::New).unwrap();
    let dir = folder("plates");
    crate::plates::export_all(&mut h.app, dir.clone());
    let t0 = std::time::Instant::now();
    while h.app.plate_export.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    let m = msg(&h);
    assert!(m.contains("Exported 1 plate(s)"), "{m}");
    assert!(m.contains(&format!("plate 2: {TOO_BIG}")), "{m}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A slab leaning out over the plate's front edge on automatic supports,
/// its lowest side `z` mm up, braced or not: what
/// [`supports_leaning_out_at_the_edge_are_kept_on_the_plate`] checks.
/// Returns the braces among its supports.
fn slab_at_the_edge(z: f64, braced: bool) -> usize {
    let mut h = Harness::new();
    h.app.supports.auto.brace_tall = braced;
    let id = h.add_block([40.0, 30.0, 4.0]);
    let hy = h.app.printer.size_y_mm / 2.0;
    let place = |h: &mut Harness, y: f64| {
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "rotation": [-37.0, 0.0, 0.0], "position": [0.0, y, z]}),
        );
    };
    place(&mut h, 0.0);
    let y = -hy + 0.2 - bounds(&h, id).min.y;
    place(&mut h, y);
    assert!((bounds(&h, id).min.y - (-hy + 0.2)).abs() < 1e-6);
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let out = crate::edit::outside_now(&mut h.app);
    let state = h.agent_ok("get_state", json!({}));
    let trimmed = &state["supports_trimmed"];
    assert!(out.is_empty(), "{z}: {out:?}, trimmed {trimmed}");
    assert!(trimmed["count"].as_u64().unwrap_or(0) > 0, "{z}: {trimmed}");
    let by = trimmed["up_to_mm"].as_f64().unwrap_or(0.0);
    assert!(by > 0.0 && by <= 0.7, "{z}: {trimmed}");
    h.step(Vec::new());
    assert!(
        h.app
            .plate_warnings
            .iter()
            .any(|w| w.contains("at the plate's edge are trimmed by up to")),
        "{:?}",
        h.app.plate_warnings
    );
    to_export(&mut h);
    assert!(fresh(&h), "{z}: not sliced: {}", msg(&h));
    let supports = &h.app.scene.supports;
    supports
        .iter()
        .filter(|s| s.parent_tip_id.is_some() && s.parent_base_id.is_some())
        .count()
}

/// Automatic supports under a surface facing out over the plate's edge:
/// their cones are turned to start their shafts over the plate, so only
/// the shafts' own thickness stands out, which is trimmed with a warning,
/// and the plate slices. The same with the braces between tall ones.
#[test]
fn supports_leaning_out_at_the_edge_are_kept_on_the_plate() {
    assert_eq!(slab_at_the_edge(5.0, false), 0, "braced though not asked");
    assert!(
        slab_at_the_edge(40.0, true) > 0,
        "no braces between tall supports"
    );
}

/// Orienting never leaves a model at a tilt that does not fit the plate
/// when it fits some other way up, so Arrange, which keeps a chosen tilt,
/// never says it does not fit tilted as it is. These blocks fit the plate
/// lying flat but in no way up within Arrange's margins; two of them too.
#[test]
fn orienting_leaves_a_model_that_fits_the_plate_fitting() {
    for n in [1, 2] {
        let mut h = Harness::new();
        let ids: Vec<u64> = (0..n).map(|_| h.add_block([217.0, 121.0, 121.0])).collect();
        for &id in &ids {
            h.app.click_select(id, false);
            crate::panels::start_orient(&mut h.app, &h.ctx.clone(), id);
            h.settle();
            println!("{n}: oriented {:?}: {}", h.app.placements[&id].rot, msg(&h));
        }
        let r = h.agent_ok("press_key", json!({"keys": "a"}));
        let m = r["message"].as_str().unwrap_or_default();
        println!("{n}: {m}");
        assert!(!m.contains("tilted as it is"), "{n}: {r}");
        assert!(crate::edit::outside_plate(&h.app).is_empty(), "{n}: {r}");
    }
    // The same through Prepare everything (P), which orients each model
    // this way, then arranges.
    let mut h = Harness::new();
    for _ in 0..2 {
        h.add_block([217.0, 121.0, 121.0]);
    }
    h.agent_ok("press_key", json!({"keys": "p"}));
    h.agent_ok("wait_until_idle", json!({"timeout_s": 600}));
    let m = msg(&h);
    println!("P: {m}");
    assert!(!m.contains("tilted as it is"), "{m}");
    assert!(crate::edit::outside_plate(&h.app).is_empty(), "{m}");
}
