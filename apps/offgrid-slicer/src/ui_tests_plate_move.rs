//! Moving models from one build plate to another: by the model's menu,
//! Shift+N, Cut and Paste, and the agent's `move_to_plate`. A moved model
//! belongs to the plate it lands on: it is drawn, sliced and saved there,
//! with its supports, and lands clear of the models already there.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;

use crate::app::{Placement, Screen};
use crate::plates::Dest;
use crate::ui_tests::Harness;
use crate::view_tools::{GripKind, grips, take_point};

fn placement(h: &Harness, id: u64) -> Placement {
    h.app.placements[&id]
}

/// Put model `id` with its middle at plate `xy`.
fn put_at(h: &mut Harness, id: u64, xy: [f64; 2]) {
    let z = placement(h, id).pos[2];
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [xy[0], xy[1], z]}),
    );
}

/// The model ids on plate `i`, live or not.
fn models_on(h: &Harness, i: usize) -> Vec<u64> {
    let scene = match &h.app.plates.slots[i] {
        Some(p) => &p.scene,
        None => &h.app.scene,
    };
    let mut ids: Vec<u64> = scene
        .objects
        .iter()
        .filter(|o| o.kind == rs_scene::ObjectKind::Model)
        .map(|o| o.id)
        .collect();
    ids.sort_unstable();
    ids
}

/// How many supports stand on plate `i`.
fn supports_on(h: &Harness, i: usize) -> usize {
    match &h.app.plates.slots[i] {
        Some(p) => p.scene.supports.len(),
        None => h.app.scene.supports.len(),
    }
}

fn message(h: &Harness) -> String {
    h.app
        .message
        .as_ref()
        .map(|m| m.0.clone())
        .unwrap_or_default()
}

/// Give model `id` automatic supports, as the Supports step's button does.
fn support(h: &mut Harness, id: u64) {
    h.click("1  Prepare");
    h.app.clear_selection();
    h.app.click_select(id, false);
    h.click("Selected model");
    h.settle();
    assert!(crate::panels::has_supports(&h.app, id), "{}", message(h));
}

/// The plate-XY boxes of the live plate's models `ids` overlap.
fn overlap(h: &Harness, a: u64, b: u64) -> bool {
    let bx = |id: u64| {
        let o = h.app.scene.object(id).unwrap();
        o.mesh.transformed(&o.transform).bounds()
    };
    let (p, q) = (bx(a), bx(b));
    p.min.x < q.max.x && q.min.x < p.max.x && p.min.y < q.max.y && q.min.y < p.max.y
}

fn right_click_at(h: &mut Harness, pos: Pos2) {
    h.step(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        h.step(vec![Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    h.step(Vec::new());
}

/// Two plates: a supported T on plate 1, a block on plate 2. Plate 1 is
/// live with the T selected.
fn two_plates() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    let tee = h.add_tee();
    support(&mut h, tee);
    crate::plates::add(&mut h.app);
    let block = h.add_block([20.0, 20.0, 10.0]);
    put_at(&mut h, block, [60.0, 30.0]);
    crate::plates::switch(&mut h.app, 0);
    h.app.click_select(tee, false);
    h.settle();
    (h, tee, block)
}

/// The model's right-click menu moves it to the plate picked there, with
/// its supports; that plate is then live with the model selected.
#[test]
fn the_model_menu_moves_it_to_another_plate_with_its_supports() {
    let (mut h, tee, block) = two_plates();
    let supports = supports_on(&h, 0);
    let pose = placement(&h, tee);
    h.look_at_models();
    h.step(Vec::new());
    // On the top of its bar, where no support stands in front of it.
    let at = h.project(rs_mesh::Vec3::new(pose.pos[0], pose.pos[1], 13.0));
    right_click_at(&mut h, at);
    h.click("Move to plate");
    // The live plate is greyed: the model is on it already.
    h.click("Plate 2");
    h.settle();
    assert_eq!(h.app.plates.current, 1, "{}", message(&h));
    assert_eq!(models_on(&h, 1), {
        let mut v = vec![tee, block];
        v.sort_unstable();
        v
    });
    assert!(
        models_on(&h, 0).is_empty(),
        "plate 1 is left empty, and kept"
    );
    assert_eq!(h.app.plates.count(), 2);
    assert_eq!(supports_on(&h, 1), supports, "the supports went along");
    assert_eq!(supports_on(&h, 0), 0);
    assert_eq!(h.app.selection(), vec![tee]);
    // Clear of the block there, it kept its turn and place.
    assert!(!overlap(&h, tee, block));
    assert_eq!(placement(&h, tee), pose);
    assert!(
        message(&h).contains("Moved 1 model(s) to plate 2"),
        "{}",
        message(&h)
    );
}

/// Shift+N moves the selection to the next plate, and past the last one
/// to a new plate; several models go together.
#[test]
fn shift_n_moves_several_models_to_the_next_plate() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 10.0, 5.0]);
    let b = h.add_block([12.0, 12.0, 5.0]);
    put_at(&mut h, a, [-30.0, 0.0]);
    put_at(&mut h, b, [30.0, 0.0]);
    h.app.click_select(a, false);
    h.app.click_select(b, true);
    h.key(Modifiers::SHIFT, Key::N);
    assert_eq!(h.app.plates.count(), 2, "a new plate after the last");
    assert_eq!(h.app.plates.current, 1);
    assert_eq!(models_on(&h, 1), vec![a, b]);
    assert!(models_on(&h, 0).is_empty());
    // Back to plate 1 with one of them, by the menu bar's Edit menu.
    h.app.clear_selection();
    h.app.click_select(b, false);
    h.menu("Edit");
    h.click("Move the selection to plate");
    h.click("Plate 1");
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(models_on(&h, 0), vec![b]);
    assert_eq!(models_on(&h, 1), vec![a]);
    assert_eq!(placement(&h, b).pos[..2], [30.0, 0.0]);
}

/// A model that would land on one already on the other plate is moved
/// aside to the nearest free spot, and the message says so.
#[test]
fn a_model_landing_on_another_moves_aside() {
    let (mut h, tee, block) = two_plates();
    // The T stands just where the block stands on plate 2.
    put_at(&mut h, tee, [60.0, 30.0]);
    support(&mut h, tee);
    let moved = crate::plates::move_selection(&mut h.app, Dest::Plate(1)).unwrap();
    assert_eq!(moved.nudged, 1);
    assert!(!overlap(&h, tee, block));
    let p = placement(&h, tee);
    // Near where it was aimed, not across the plate.
    let d = (p.pos[0] - 60.0).hypot(p.pos[1] - 30.0);
    assert!(d < 40.0, "moved {d} mm");
    assert!(
        message(&h).contains("1 moved aside to a free spot"),
        "{}",
        message(&h)
    );
}

/// With no room on the other plate, nothing moves and the message says
/// why; there is no undo step for it.
#[test]
fn with_no_room_nothing_moves() {
    let mut h = Harness::new();
    let small = h.add_block([20.0, 20.0, 5.0]);
    crate::plates::add(&mut h.app);
    let (w, d) = (h.app.printer.size_x_mm, h.app.printer.size_y_mm);
    h.add_block([w - 2.0, d - 2.0, 2.0]);
    crate::plates::switch(&mut h.app, 0);
    h.app.click_select(small, false);
    let steps = h.app.undo.len();
    let before = (models_on(&h, 0), models_on(&h, 1), placement(&h, small));
    let why = crate::plates::move_selection(&mut h.app, Dest::Plate(1)).unwrap_err();
    assert!(why.contains("No room on plate 2"), "{why}");
    assert_eq!(message(&h), why);
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(
        (models_on(&h, 0), models_on(&h, 1), placement(&h, small)),
        before
    );
    assert_eq!(h.app.undo.len(), steps);
}

/// One undo brings the model and its supports back to their plate as they
/// were; redo moves them again.
#[test]
fn one_undo_puts_a_move_back() {
    let (mut h, tee, block) = two_plates();
    let (pose, supports) = (placement(&h, tee), supports_on(&h, 0));
    crate::plates::move_selection(&mut h.app, Dest::Plate(1)).unwrap();
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(models_on(&h, 0), vec![tee]);
    assert_eq!(models_on(&h, 1), vec![block]);
    assert_eq!(placement(&h, tee), pose);
    assert_eq!(supports_on(&h, 0), supports);
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(models_on(&h, 1).len(), 2);
    assert_eq!(supports_on(&h, 1), supports);
}

/// Plate 1's model to plate 2 and plate 2's to plate 1: each ends on the
/// other plate, nothing lost.
#[test]
fn models_swap_plates() {
    let (mut h, tee, block) = two_plates();
    let supports = supports_on(&h, 0);
    crate::plates::move_selection(&mut h.app, Dest::Plate(1)).unwrap();
    h.app.clear_selection();
    h.app.click_select(block, false);
    crate::plates::move_selection(&mut h.app, Dest::Plate(0)).unwrap();
    assert_eq!(models_on(&h, 0), vec![block]);
    assert_eq!(models_on(&h, 1), vec![tee]);
    assert_eq!(supports_on(&h, 1), supports);
    assert_eq!(supports_on(&h, 0), 0);
}

/// Cut on one plate and Paste on another carries the model there, in its
/// place, with its supports, clear of what is there.
#[test]
fn cut_and_paste_carries_a_model_to_another_plate() {
    let (mut h, tee, block) = two_plates();
    let (pose, supports) = (placement(&h, tee), supports_on(&h, 0));
    h.key(Modifiers::COMMAND, Key::X);
    assert!(models_on(&h, 0).is_empty());
    crate::all_plates::activate(&mut h.app, 1);
    h.settle();
    h.key(Modifiers::COMMAND, Key::V);
    let on = models_on(&h, 1);
    assert_eq!(on.len(), 2, "{}", message(&h));
    let pasted = *on.iter().find(|&&id| id != block).unwrap();
    assert_eq!(placement(&h, pasted).pos, pose.pos);
    assert_eq!(placement(&h, pasted).rot, pose.rot);
    assert_eq!(supports_on(&h, 1), supports);
    assert!(!overlap(&h, pasted, block));
    // A second paste is a copy beside it, as before.
    h.key(Modifiers::COMMAND, Key::V);
    assert_eq!(models_on(&h, 1).len(), 3);
    let _ = tee;
}

/// A saved project opens with each model on the plate it was moved to.
#[test]
fn a_saved_project_keeps_the_plate_each_model_is_on() {
    let (mut h, tee, block) = two_plates();
    crate::plates::move_selection(&mut h.app, Dest::New).unwrap();
    let dir = std::env::temp_dir().join(format!("rs-plate-move-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("moved.rsproj");
    rs_scene::save_plates(&h.app.all_plates(), &path).unwrap();
    h.app.new_scene();
    h.app.open_project(&path);
    h.settle();
    assert_eq!(h.app.plates.count(), 3);
    let names = |h: &Harness, i| models_on(h, i).len();
    assert_eq!((names(&h, 0), names(&h, 1), names(&h, 2)), (0, 1, 1));
    crate::plates::switch(&mut h.app, 2);
    assert!(
        !h.app.scene.supports.is_empty(),
        "its supports were saved there"
    );
    std::fs::remove_dir_all(&dir).ok();
    let _ = (tee, block);
}

fn fresh(h: &Harness) -> bool {
    h.app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == h.app.version)
}

/// Each plate slices what is on it after a move: the plate it left is not
/// shown its old slice, and the plate it went to slices it.
#[test]
fn each_plate_slices_what_is_on_it_after_a_move() {
    let mut h = Harness::new();
    let tall = h.add_block([10.0, 10.0, 20.0]);
    let low = h.add_block([10.0, 10.0, 5.0]);
    put_at(&mut h, tall, [-30.0, 0.0]);
    put_at(&mut h, low, [30.0, 0.0]);
    crate::plates::add(&mut h.app);
    crate::plates::switch(&mut h.app, 0);
    h.app.screen = Screen::Preview;
    h.settle();
    h.settle();
    assert!(fresh(&h));
    let layers = h.app.sliced.as_ref().unwrap().layers.len();
    h.app.screen = Screen::Prepare;
    h.app.click_select(tall, false);
    crate::plates::move_selection(&mut h.app, Dest::Plate(1)).unwrap();
    // Plate 2 has the tall block: its slice is as high.
    h.app.screen = Screen::Preview;
    h.settle();
    h.settle();
    assert!(fresh(&h), "{}", message(&h));
    assert_eq!(h.app.sliced.as_ref().unwrap().layers.len(), layers);
    // Plate 1 kept only the low block: its old slice is not shown.
    h.app.screen = Screen::Prepare;
    crate::plates::switch(&mut h.app, 0);
    assert!(
        !fresh(&h),
        "plate 1's slice from before the move called current"
    );
    h.app.screen = Screen::Preview;
    h.settle();
    h.settle();
    assert!(fresh(&h));
    assert!(h.app.sliced.as_ref().unwrap().layers.len() < layers);
}

/// Agents move models with `move_to_plate`, as a person does, and are
/// told plainly when they cannot.
#[test]
fn agents_move_models_between_plates() {
    let (mut h, tee, block) = two_plates();
    let r = h.agent_ok("move_to_plate", json!({"models": [tee], "plate": 2}));
    assert_eq!(r["plate"], 2);
    assert_eq!(r["moved"], json!([tee]));
    assert_eq!(r["nudged"], 0);
    assert_eq!(h.app.plates.current, 1);
    assert_eq!(models_on(&h, 1).len(), 2);
    // To a new plate, the selection by default.
    h.app.clear_selection();
    h.app.click_select(block, false);
    let r = h.agent_ok("move_to_plate", json!({"plate": "new"}));
    assert_eq!(r["plate"], 3);
    assert_eq!(r["plates"].as_array().unwrap().len(), 3);
    // Plainly refused.
    let e = h.agent("move_to_plate", json!({"plate": 9})).unwrap_err();
    assert!(e.contains("from 1 to 3"), "{e}");
    let e = h
        .agent("move_to_plate", json!({"models": [tee], "plate": 1}))
        .unwrap_err();
    assert!(
        e.contains(&format!("no model {tee} on the current plate")),
        "{e}"
    );
    let e = h
        .agent("move_to_plate", json!({"models": [block], "plate": 3}))
        .unwrap_err();
    assert!(e.contains("Already on plate 3"), "{e}");
}

/// Two empty plates, the whole of both in view, the move tool in hand.
fn plates_in_view(h: &mut Harness) {
    crate::plates::add(&mut h.app);
    crate::plates::switch(&mut h.app, 0);
    h.app.tool = crate::app::Tool::Move;
    crate::all_plates::fit_all(&mut h.app);
    for _ in 0..400 {
        if h.app.camera_move.is_none() {
            break;
        }
        h.step(Vec::new());
    }
    h.step(Vec::new());
}

/// Where the pointer at `p` meets the level plane at height `z`.
fn on_plane(h: &Harness, p: Pos2, z: f64) -> rs_mesh::Vec3 {
    let rect = h.app.view_rect.expect("3-D view drawn");
    let vp = h.app.viewport.as_ref().expect("viewport");
    let aspect = f64::from(rect.width()) / f64::from(rect.height());
    let ndc = [
        f64::from((p.x - rect.left()) / rect.width()) * 2.0 - 1.0,
        1.0 - f64::from((p.y - rect.top()) / rect.height()) * 2.0,
    ];
    let (o, dir) = vp.camera.ray(ndc, aspect);
    o + dir * ((z - o.z) / dir.z)
}

/// Take the move tool's square on the selection and slide it `by` (mm,
/// plate X and Y); `during` sees the app just before letting go.
fn slide(h: &mut Harness, by: [f64; 2], during: impl FnOnce(&Harness)) {
    h.step(Vec::new());
    let view = h.app.view_rect.expect("3-D view drawn");
    let square = grips(&h.app, view)
        .into_iter()
        .find(|g| g.kind == GripKind::Plane)
        .expect("the move tool's square");
    let a = take_point(&h.app, view, &square).expect("the square in view");
    // It slides in the level plane through the selection's middle.
    let mut b = rs_mesh::Aabb::EMPTY;
    for id in h.app.selection() {
        b = b.union(h.app.scene.object(id).unwrap().world_bounds());
    }
    let from = on_plane(h, a, b.center().z);
    let b = h.project(from + rs_mesh::Vec3::new(by[0], by[1], 0.0));
    h.step(vec![Event::PointerMoved(a)]);
    h.step(vec![Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=12 {
        h.step(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 12.0))]);
    }
    during(h);
    h.step(vec![Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// Dragging two selected models with the move tool onto plate 2 moves them
/// there: that plate lights up on the way, and is live after. One undo
/// puts them back.
#[test]
fn dragging_models_onto_another_plate_moves_them_there() {
    let mut h = Harness::new();
    let a = h.add_block([40.0, 40.0, 10.0]);
    let b = h.add_block([40.0, 40.0, 10.0]);
    put_at(&mut h, a, [0.0, 0.0]);
    put_at(&mut h, b, [60.0, 0.0]);
    plates_in_view(&mut h);
    h.app.click_select(a, false);
    h.app.click_select(b, true);
    let (pa, pb) = (placement(&h, a), placement(&h, b));
    let steps = h.app.undo.len();
    let to = crate::all_plates::offset(&h.app, 1);
    // By the move tool's square, as a person moves models across the plate.
    slide(&mut h, to, |h| {
        assert_eq!(h.app.plate_drop, Some(1), "plate 2 lit while over it");
    });
    assert_eq!(h.app.plate_drop, None);
    assert_eq!(h.app.plates.current, 1, "{}", message(&h));
    assert_eq!(models_on(&h, 1), vec![a, b]);
    assert!(models_on(&h, 0).is_empty());
    // Where they were let go: about where they stood on plate 1.
    for (id, p) in [(a, pa), (b, pb)] {
        let q = placement(&h, id);
        let d = (q.pos[0] - p.pos[0]).hypot(q.pos[1] - p.pos[1]);
        assert!(
            d < 3.0,
            "{id} landed {d} mm off: {:?} from {:?}; {}",
            q.pos,
            p.pos,
            message(&h)
        );
    }
    assert_eq!(h.app.undo.len(), steps + 1, "one undo step");
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(models_on(&h, 0), vec![a, b]);
    assert_eq!((placement(&h, a), placement(&h, b)), (pa, pb));
}

/// Let go between the plates, a model goes back where it was, with no
/// undo step; let go on a plate with no room, it goes back too.
#[test]
fn a_model_dropped_off_the_plates_or_with_no_room_goes_back() {
    let mut h = Harness::new();
    let a = h.add_block([40.0, 40.0, 10.0]);
    plates_in_view(&mut h);
    h.app.click_select(a, false);
    let pa = placement(&h, a);
    let steps = h.app.undo.len();
    let to = crate::all_plates::offset(&h.app, 1);
    let gap = [to[0] / 2.0, to[1] / 2.0];
    slide(&mut h, gap, |h| {
        assert_eq!(h.app.plate_drop, None, "no plate lit over the gap");
    });
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(placement(&h, a), pa);
    assert_eq!(h.app.undo.len(), steps);
    assert!(message(&h).contains("put back"), "{}", message(&h));

    // Plate 2 filled edge to edge.
    crate::plates::switch(&mut h.app, 1);
    let (w, d) = (h.app.printer.size_x_mm, h.app.printer.size_y_mm);
    h.add_block([w - 2.0, d - 2.0, 2.0]);
    crate::plates::switch(&mut h.app, 0);
    h.app.click_select(a, false);
    h.step(Vec::new());
    slide(&mut h, to, |_| {});
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(models_on(&h, 0), vec![a]);
    assert_eq!(placement(&h, a), pa);
    assert!(
        message(&h).contains("No room on plate 2"),
        "{}",
        message(&h)
    );
}

/// Pictures of a drag across plates, by day and by night (saved when
/// RS_UI_PICTURES names a folder): plate 2 lit while the model is over it,
/// then the model on plate 2, live.
#[test]
fn pictures_of_a_drag_across_plates() {
    for (dark, theme) in [(false, "light"), (true, "dark")] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        let a = h.add_block([40.0, 40.0, 10.0]);
        plates_in_view(&mut h);
        h.app.click_select(a, false);
        let to = crate::all_plates::offset(&h.app, 1);
        let mut quiet = false;
        slide(&mut h, to, |h| {
            assert_eq!(h.app.plate_drop, Some(1));
            // One font: the plate's highlight label is in the text font.
            assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
            assert!(
                h.picture(&format!("plate_move_over_plate_2_{theme}"))
                    .is_some()
            );
            // Past plate 1's edge on purpose: no outside alarm for it.
            quiet = !h
                .texts()
                .iter()
                .any(|t| t.0.contains("outside the printable area"));
        });
        assert!(quiet, "the outside alarm showed over plate 2");
        assert_eq!(h.app.plates.current, 1);
        crate::all_plates::fit_all(&mut h.app);
        for _ in 0..400 {
            if h.app.camera_move.is_none() {
                break;
            }
            h.step(Vec::new());
        }
        h.step(Vec::new());
        assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
        assert!(
            h.picture(&format!("plate_move_dropped_on_plate_2_{theme}"))
                .is_some()
        );
    }
}
