//! Everything is undoable and redoable: every Prepare setting and box, the
//! raft, support edits, hollowing, placement; a drag is one step,
//! selecting is none; a change after an undo clears what there was to
//! redo; undo and redo bring back a kept slice.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

/// What undo brings back, to compare: the Prepare settings and where each
/// model stands.
fn doc(h: &Harness) -> String {
    let mut ids: Vec<u64> = h.app.placements.keys().copied().collect();
    ids.sort_unstable();
    let pl: Vec<String> = ids
        .iter()
        .map(|id| format!("{id}: {:?}", h.app.placements[id]))
        .collect();
    format!("{:?}\n{pl:?}", crate::app::Settings::of(&h.app))
}

/// The number a field shows, as agents read it.
fn number(h: &Harness, name: &str) -> f64 {
    h.app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .find(|c| c.name == name && c.number.is_some())
        .and_then(|c| c.number)
        .unwrap_or_else(|| panic!("no number field {name:?}"))
}

fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

/// A few frames for a change to be made and noted.
fn frames(h: &mut Harness) {
    for _ in 0..3 {
        h.step(Vec::new());
    }
}

/// A plate with a tee, selected, on Prepare.
fn plate() -> (Harness, u64) {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.app.screen = Screen::Prepare;
    h.app.click_select(id, false);
    h.settle();
    (h, id)
}

/// Six changes of every kind (the raft's thickness, a box unchecked, a
/// support's shape, the model turned, the hollowing, an arrange choice),
/// with selecting in between: six undos take each back in turn, six redos
/// (Shift+Cmd+Z and Ctrl+Y) do each again.
#[test]
fn every_change_undoes_and_redoes() {
    let (mut h, id) = plate();
    let other = h.add_block([5.0, 5.0, 5.0]);
    h.app.click_select(id, false);
    h.settle();
    let start_steps = undo_steps(&h);
    let mut states = vec![doc(&h)];
    let raft = h.app.supports.raft.size;
    type Change = Box<dyn Fn(&mut Harness)>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "raft thickness",
            Box::new(move |h| {
                h.agent_ok(
                    "set_value",
                    json!({"name": "Thickness", "value": raft + 0.5}),
                );
            }),
        ),
        (
            "a box unchecked",
            Box::new(|h| {
                h.agent_ok("click", json!({"name": "Support islands"}));
            }),
        ),
        (
            "a support's shape",
            Box::new(|h| {
                let now = number(h, "Contact diameter");
                h.agent_ok(
                    "set_value",
                    json!({"name": "Contact diameter", "value": now + 0.1}),
                );
            }),
        ),
        (
            "the model turned",
            Box::new(move |h| {
                h.agent_ok(
                    "set_model_placement",
                    json!({"id": id, "rotation": [0.0, 0.0, 30.0]}),
                );
            }),
        ),
        ("the hollowing", Box::new(|h| h.app.hollow.wall_mm += 1.0)),
        (
            "an arrange choice",
            Box::new(|h| {
                let p = &mut h.app.settings.prefs;
                p.arrange_turn = !p.arrange_turn;
            }),
        ),
    ];
    for (what, change) in &changes {
        change(&mut h);
        frames(&mut h);
        // Selecting is no step.
        h.app.click_select(other, false);
        frames(&mut h);
        h.app.click_select(id, false);
        frames(&mut h);
        let now = doc(&h);
        assert_ne!(&now, states.last().unwrap(), "{what} changed nothing");
        states.push(now);
        assert_eq!(
            undo_steps(&h) - start_steps,
            states.len() - 1,
            "{what}: one step; {:?}",
            h.app.history()
        );
    }
    let n = changes.len();
    for k in (0..n).rev() {
        h.key(Modifiers::COMMAND, Key::Z);
        frames(&mut h);
        assert_eq!(doc(&h), states[k], "undo back to before {}", changes[k].0);
    }
    for k in 1..=n {
        if k % 2 == 0 {
            h.key(Modifiers::COMMAND, Key::Y);
        } else {
            h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        }
        frames(&mut h);
        assert_eq!(doc(&h), states[k], "redo {}", changes[k - 1].0);
    }
    // A change after an undo: nothing left to redo.
    h.key(Modifiers::COMMAND, Key::Z);
    frames(&mut h);
    assert!(!h.app.redo.is_empty());
    h.app.hollow.wall_mm += 0.5;
    frames(&mut h);
    assert!(h.app.redo.is_empty(), "the new change cleared redo");
}

/// The raft's thickness changed: Edit says "Undo Raft thickness", and an
/// agent undoes and redoes it by name.
#[test]
fn the_step_is_named_in_the_edit_menu_and_for_agents() {
    let (mut h, _) = plate();
    let raft = h.app.supports.raft.size;
    h.agent_ok(
        "set_value",
        json!({"name": "Thickness", "value": raft + 0.5}),
    );
    frames(&mut h);
    assert_eq!(h.app.next_steps().0.as_deref(), Some("Raft thickness"));
    h.menu("Edit");
    assert!(h.has("Undo Raft thickness"), "{:?}", h.labels());
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "edit-menu-undo-{}",
            if dark { "dark" } else { "light" }
        ));
    }
    h.key(Modifiers::NONE, Key::Escape);
    let v = h.agent_ok("undo", json!({}));
    assert_eq!(v["undone"], json!(["Raft thickness"]), "{v}");
    assert_eq!(v["redo"], json!("Raft thickness"), "{v}");
    assert!((h.app.supports.raft.size - raft).abs() < 1e-9);
    let v = h.agent_ok("undo", json!({"redo": true}));
    assert_eq!(v["redone"], json!(["Raft thickness"]), "{v}");
    assert!((h.app.supports.raft.size - (raft + 0.5)).abs() < 1e-9);
}

/// Dragging the raft's thickness across many frames is one step.
#[test]
fn a_drag_is_one_step() {
    let (mut h, _) = plate();
    h.reveal("Thickness");
    let field = h
        .app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .find(|c| c.name == "Thickness" && c.number.is_some())
        .expect("the raft's thickness");
    let at = Pos2::new(
        (field.rect[0] + field.rect[2]) / 2.0,
        (field.rect[1] + field.rect[3]) / 2.0,
    );
    let raft = h.app.supports.raft.size;
    let steps = undo_steps(&h);
    let button = |pos: Pos2, pressed: bool| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![button(at, true)]);
    for k in 1..=20 {
        h.step(vec![Event::PointerMoved(
            at + eframe::egui::vec2(k as f32 * 3.0, 0.0),
        )]);
    }
    let end = at + eframe::egui::vec2(60.0, 0.0);
    h.step(vec![button(end, false)]);
    frames(&mut h);
    assert!(h.app.supports.raft.size > raft, "dragged");
    assert_eq!(undo_steps(&h), steps + 1, "{:?}", h.app.history());
    h.key(Modifiers::COMMAND, Key::Z);
    assert!((h.app.supports.raft.size - raft).abs() < 1e-9);
}

/// A number typed into a field is one step, however many keys it took:
/// "15" typed into Position X, then one undo, puts the model back where
/// it was (not at 1).
#[test]
fn a_typed_number_is_one_step() {
    let (mut h, _) = plate();
    h.reveal("Position X");
    let field = h
        .app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .find(|c| c.name == "Position X" && c.number.is_some())
        .expect("Position X");
    let at = Pos2::new(
        (field.rect[0] + field.rect[2]) / 2.0,
        (field.rect[1] + field.rect[3]) / 2.0,
    );
    let x = number(&h, "Position X");
    let steps = undo_steps(&h);
    h.click_at(at);
    frames(&mut h);
    assert!(h.ctx.text_edit_focused(), "the field takes the keys");
    h.key(Modifiers::COMMAND, Key::A);
    h.type_text("1");
    frames(&mut h);
    h.type_text("5");
    frames(&mut h);
    h.key(Modifiers::NONE, Key::Enter);
    frames(&mut h);
    assert!((number(&h, "Position X") - 15.0).abs() < 1e-6, "typed 15");
    assert_eq!(undo_steps(&h), steps + 1, "{:?}", h.app.history());
    h.key(Modifiers::COMMAND, Key::Z);
    frames(&mut h);
    assert!(
        (number(&h, "Position X") - x).abs() < 1e-6,
        "one undo: back to {x}, not {}",
        number(&h, "Position X")
    );
}

/// Undo after slicing a changed raft brings the slice of the plate as it
/// was back, current, without slicing again; redo brings the newer one.
#[test]
fn undo_and_redo_bring_back_the_kept_slice() {
    let (mut h, _) = plate();
    h.key(Modifiers::NONE, Key::Tab);
    h.settle();
    h.settle();
    let first = h.app.sliced.as_ref().map(|s| s.version).expect("sliced");
    assert!(crate::panels::current_slice(&h.app).is_some());
    h.key(Modifiers::NONE, Key::Tab);
    let raft = h.app.supports.raft.size;
    h.agent_ok(
        "set_value",
        json!({"name": "Thickness", "value": raft + 0.5}),
    );
    frames(&mut h);
    assert!(
        crate::panels::current_slice(&h.app).is_none(),
        "out of date"
    );
    h.key(Modifiers::NONE, Key::Tab);
    h.settle();
    h.settle();
    let second = h.app.sliced.as_ref().map(|s| s.version).unwrap();
    assert_ne!(first, second);
    h.key(Modifiers::COMMAND, Key::Z);
    frames(&mut h);
    assert!((h.app.supports.raft.size - raft).abs() < 1e-9);
    let now = crate::panels::current_slice(&h.app).map(|s| s.version);
    assert_eq!(now, Some(first), "the first slice, current again");
    h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    frames(&mut h);
    let now = crate::panels::current_slice(&h.app).map(|s| s.version);
    assert_eq!(now, Some(second), "the second slice, current again");
}
