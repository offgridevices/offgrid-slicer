//! The Support type section's shape fields keep to their limits, some
//! hanging on another field, and the supports on screen show what the
//! fields say.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use rs_mesh::Vec3;
use rs_scene::SupportSettings;
use rs_supports::{ShapeField as F, SupportPreset};
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

/// The tee supported automatically (Medium supports), on the Supports step,
/// the model selected. Without steadying tips, which have a size of their
/// own: every support is a Medium one.
fn supported_tee() -> Harness {
    let mut h = Harness::new();
    h.add_tee();
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.app.supports.auto.steadying = false;
    h.click("Selected model");
    h.settle();
    assert!(h.app.scene.supports.len() >= 4);
    h
}

/// Each field: its label, and its range on Medium supports (the shaft
/// stops at the base's 9 mm).
const FIELDS: [(&str, F, f64, f64); 7] = [
    ("Contact diameter", F::ContactDiameter, 0.01, 1.3),
    ("Tip length", F::TipLength, 1.0, 15.0),
    ("Contact depth", F::ContactDepth, 0.0, 10.0),
    ("Break point", F::BreakPoint, 0.0, 3.0),
    ("Foot break point", F::FootBreakPoint, 0.0, 3.0),
    ("Shaft diameter", F::ShaftDiameter, 0.3, 9.0),
    ("Base diameter", F::BaseDiameter, 0.01, 30.0),
];

fn shown(h: &Harness, f: F) -> f64 {
    f.get(&h.app.supports.settings)
        .expect("Medium has every part")
}

/// The field on every support but braces (which keep sizes of their own).
fn on_supports(h: &Harness, f: F) -> Vec<f64> {
    h.app
        .scene
        .supports
        .iter()
        .filter(|s| s.parent_tip_id.is_none())
        .map(|s| f.get(s.settings.as_ref().unwrap()).unwrap())
        .collect()
}

/// A measured tip width matches `want` (the mesh is stored in f32).
fn same_width(got: f64, want: f64) -> bool {
    (got - want).abs() <= 0.002
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// Every support has `v` for field `f`.
fn all_at(h: &Harness, f: F, v: f64) {
    for (i, got) in on_supports(h, f).into_iter().enumerate() {
        assert!(near(got, v), "{f:?} on support {i}: {got}, not {v}");
    }
}

/// Scroll the side panel to its top.
fn to_top(h: &mut Harness) {
    let x = h.find("Support type").expect("Support type").center().x;
    h.step(vec![
        Event::PointerMoved(Pos2::new(x, 400.0)),
        Event::MouseWheel {
            unit: eframe::egui::MouseWheelUnit::Point,
            delta: eframe::egui::Vec2::new(0.0, 20_000.0),
            phase: eframe::egui::TouchPhase::Move,
            source: eframe::egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ]);
    for _ in 0..40 {
        h.step(Vec::new());
    }
}

/// Where the number field after `label` is.
fn field(h: &mut Harness, label: &str) -> Pos2 {
    to_top(h);
    h.reveal(label);
    let name = h.find(label).unwrap_or_else(|| panic!("no {label:?}"));
    h.widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| (r.center().y - name.center().y).abs() < 4.0 && r.left() > name.right())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no field after {label:?}"))
        .center()
}

/// Type `text` into the field after `label` and press Enter.
fn type_into(h: &mut Harness, label: &str, text: &str) {
    let at = field(h, label);
    h.click_at(at);
    h.key(Modifiers::COMMAND, Key::A);
    h.type_text(text);
    h.key(Modifiers::NONE, Key::Enter);
    h.step(Vec::new());
}

/// Drag the field after `label` far right (`up`) or far left.
fn drag_field(h: &mut Harness, label: &str, up: bool) {
    let at = field(h, label);
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let dir = if up { 1.0 } else { -1.0 };
    let mut p = at;
    // Far enough for the widest range at the slowest speed, a frame at a
    // time as a hand drags: sideways, as only that changes a number.
    for _ in 0..200 {
        p = Pos2::new(p.x + dir * 5.0, p.y);
        h.step(vec![Event::PointerMoved(p)]);
    }
    h.step(vec![Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// Set by the agent, typed and dragged, every field stops at its ends:
/// below the min gives the min, above the max the max, on the field, on
/// every support of the type and on new ones.
#[test]
fn every_field_stops_at_its_ends() {
    for (label, f, lo, hi) in FIELDS {
        let mut h = supported_tee();
        // The agent, below and above.
        h.agent_ok("set_value", json!({"name": label, "value": lo - 5.0}));
        assert!(near(shown(&h, f), lo), "{label} below: {}", shown(&h, f));
        all_at(&h, f, lo);
        h.agent_ok("set_value", json!({"name": label, "value": hi + 50.0}));
        assert!(near(shown(&h, f), hi), "{label} above: {}", shown(&h, f));
        all_at(&h, f, hi);
        // Exactly at the ends.
        h.agent_ok("set_value", json!({"name": label, "value": lo}));
        all_at(&h, f, lo);
        h.agent_ok("set_value", json!({"name": label, "value": hi}));
        all_at(&h, f, hi);
        // Typed.
        type_into(&mut h, label, "99");
        assert!(near(shown(&h, f), hi), "{label} typed 99: {}", shown(&h, f));
        all_at(&h, f, hi);
        type_into(&mut h, label, "-1");
        assert!(near(shown(&h, f), lo), "{label} typed -1: {}", shown(&h, f));
        all_at(&h, f, lo);
        // Dragged.
        drag_field(&mut h, label, true);
        assert!(
            near(shown(&h, f), hi),
            "{label} dragged up: {}",
            shown(&h, f)
        );
        all_at(&h, f, hi);
        drag_field(&mut h, label, false);
        assert!(
            near(shown(&h, f), lo),
            "{label} dragged down: {}",
            shown(&h, f)
        );
        all_at(&h, f, lo);
    }
}

/// Expected values for the fields: 3.8 with a 1.3 mm shaft gives 1.3; a
/// 1.0 shaft pulls the contact to 1.0; tip length 0.2 gives 1 and 99
/// gives 15; contact 0.001 gives 0.01.
#[test]
fn expected_values_for_the_fields() {
    let mut h = supported_tee();
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 3.8}),
    );
    all_at(&h, F::ContactDiameter, 1.3);
    assert!(h.has("Up to the shaft diameter (1.3 mm)"));
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 1.0}));
    all_at(&h, F::ShaftDiameter, 1.0);
    all_at(&h, F::ContactDiameter, 1.0);
    assert!(h.has("Up to the shaft diameter (1 mm)"));
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 0.2}));
    all_at(&h, F::TipLength, 1.0);
    assert!(h.has("At least 1 mm"));
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 99}));
    all_at(&h, F::TipLength, 15.0);
    assert!(h.has("Up to 15 mm"));
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 0.1}));
    all_at(&h, F::ShaftDiameter, 0.3);
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 0.001}),
    );
    all_at(&h, F::ContactDiameter, 0.01);
    // The shaft reaches 30 mm once the base is that wide.
    h.agent_ok("set_value", json!({"name": "Base diameter", "value": 30}));
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 50}));
    all_at(&h, F::ShaftDiameter, 30.0);
}

/// Limits that hang on another field, both ways: the contact's top moves
/// with the shaft, the shaft's with the base; lowering the one below the
/// other pulls it down, raising it leaves it.
#[test]
fn dependent_limits_follow_both_ways() {
    let mut h = supported_tee();
    // Up: a wider shaft lets the contact go wider.
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 3}));
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 2.5}),
    );
    all_at(&h, F::ContactDiameter, 2.5);
    h.agent_ok("set_value", json!({"name": "Contact diameter", "value": 4}));
    all_at(&h, F::ContactDiameter, 3.0);
    // Down: the contact follows the shaft.
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 2}));
    all_at(&h, F::ContactDiameter, 2.0);
    // Raising the shaft again leaves the contact.
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 2.6}));
    all_at(&h, F::ContactDiameter, 2.0);
    // A base thinner than the shaft takes the shaft, and the contact,
    // with it; on the tip, the foot and the join alike.
    h.agent_ok("set_value", json!({"name": "Base diameter", "value": 1.5}));
    all_at(&h, F::BaseDiameter, 1.5);
    all_at(&h, F::ShaftDiameter, 1.5);
    all_at(&h, F::ContactDiameter, 1.5);
    for s in &h.app.scene.supports {
        let st = s.settings.as_ref().unwrap();
        assert!(near(st.base.as_ref().unwrap().join_diameter, 1.5));
        assert!(near(st.base_tip.as_ref().unwrap().diameter, 1.5));
    }
    assert!(h.has("Up to the base diameter (1.5 mm)"));
    // A wider base lets the shaft grow again; the shaft stays till asked.
    h.agent_ok("set_value", json!({"name": "Base diameter", "value": 6}));
    all_at(&h, F::ShaftDiameter, 1.5);
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 7}));
    all_at(&h, F::ShaftDiameter, 6.0);
    // Dragged: the shaft dragged down takes the contact along; the contact
    // dragged up stops at the shaft.
    h.agent_ok("set_value", json!({"name": "Contact diameter", "value": 9}));
    all_at(&h, F::ContactDiameter, 6.0);
    drag_field(&mut h, "Shaft diameter", false);
    all_at(&h, F::ShaftDiameter, 0.3);
    all_at(&h, F::ContactDiameter, 0.3);
    drag_field(&mut h, "Contact diameter", true);
    all_at(&h, F::ContactDiameter, 0.3);
    assert!(h.has("Up to the shaft diameter (0.3 mm)"));
    h.picture("contact-at-the-shaft");
}

/// Selected supports each keep to their own limits (each support is
/// clamped by its own settings), and the bar says why some stopped lower.
#[test]
fn selected_supports_keep_to_their_own_limits() {
    let mut h = supported_tee();
    let n = h.app.scene.supports.len();
    // One support made light by hand (a 1 mm shaft), then all but the
    // braces selected.
    h.app.scene.supports[0].settings = Some(SupportPreset::Light.settings());
    h.app.changed();
    h.app.supports.edit.selected = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.parent_tip_id.is_none())
        .map(|s| s.id.clone())
        .collect();
    h.step(Vec::new());
    assert!(h.has("Changes go to the selected supports and to new ones."));
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 3.8}),
    );
    let got = on_supports(&h, F::ContactDiameter);
    assert!(
        near(got[0], 1.0),
        "the light one stops at its shaft: {}",
        got[0]
    );
    assert!(got[1..].iter().all(|&d| near(d, 1.3)), "{got:?}");
    let msg = h.app.message.clone().expect("a note on the bar").0;
    assert_eq!(msg, "1 support(s) stopped at their own shaft diameter");
    // The light one's shaft drops to 0.8: its contact follows; the others'
    // shafts too, and theirs.
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 0.8}));
    all_at(&h, F::ShaftDiameter, 0.8);
    all_at(&h, F::ContactDiameter, 0.8);
    assert_eq!(h.app.scene.supports.len(), n);
}

/// How many steps undo can take back.
fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

/// A plate reopened with supports shaped unlike the panel (light, heavy,
/// edited, past the limits): with the model selected, an edit reaches
/// every one of its supports, field by field, each kept to its own limits,
/// in one undo step that Cmd+Z takes back whole.
#[test]
fn a_reopened_plate_changes_with_its_model() {
    let mut h = supported_tee();
    let model = h.app.selected.expect("the tee is selected");
    let n = h.app.scene.supports.len();
    for (i, s) in h.app.scene.supports.iter_mut().enumerate() {
        let mut st = SupportPreset::ALL[i % 3].settings();
        let t = st.tip.as_mut().unwrap();
        // Saved before the limits: past every shaft.
        t.point_diameter = 3.8;
        t.length = 2.0 + i as f64 * 0.1;
        s.settings = Some(st);
    }
    h.app.changed();
    h.step(Vec::new());
    let saved = h.app.scene.supports.clone();
    let undo = undo_steps(&h);
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 3.8}),
    );
    assert!(h.has("Changes go to every support on the selected model and to new ones."));
    assert!(near(shown(&h, F::ContactDiameter), 1.3));
    let mut light = 0;
    for (i, s) in h.app.scene.supports.iter().enumerate() {
        let st = s.settings.as_ref().unwrap();
        let shaft = F::ShaftDiameter.get(st).unwrap();
        let want = shaft.min(1.3);
        light += usize::from(shaft < 1.3);
        assert!(
            near(F::ContactDiameter.get(st).unwrap(), want),
            "support {i}"
        );
        // The rest of its shape stays.
        assert!(near(F::TipLength.get(st).unwrap(), 2.0 + i as f64 * 0.1));
    }
    assert!(light > 0);
    assert_eq!(undo_steps(&h), undo + 1, "one undo step");
    assert_eq!(
        h.app.message.clone().expect("a note on the bar").0,
        format!("{light} support(s) stopped at their own shaft diameter")
    );
    // Every tip drawn at its new size.
    for (i, w) in tip_widths(&mut h).into_iter().enumerate() {
        let st = h.app.scene.supports[i].settings.clone().unwrap();
        if let Some(w) = w {
            assert!(
                same_width(w, F::ContactDiameter.get(&st).unwrap()),
                "support {i}: {w}"
            );
        }
    }
    // One Cmd+Z takes it all back; the model stays.
    h.key(Modifiers::COMMAND, Key::Z);
    h.step(Vec::new());
    assert_eq!(h.app.scene.supports, saved);
    assert!(h.app.scene.object(model).is_some());
    assert_eq!(h.app.scene.supports.len(), n);
}

/// Two supported models: with one selected only its supports change; with
/// none selected every support on the plate does.
#[test]
fn the_selected_model_or_the_whole_plate() {
    let mut h = supported_tee();
    let first = h.app.selected.unwrap();
    let second = h.add_tee();
    h.click("Selected model");
    h.settle();
    let on = |h: &Harness, m: u64| -> Vec<f64> {
        h.app
            .scene
            .supports
            .iter()
            .filter(|s| crate::supports::object_of(s) == Some(m) && s.parent_tip_id.is_none())
            .map(|s| {
                F::ContactDiameter
                    .get(s.settings.as_ref().unwrap())
                    .unwrap()
            })
            .collect()
    };
    assert!(!on(&h, first).is_empty() && !on(&h, second).is_empty());
    assert_eq!(h.app.selected, Some(second));
    h.agent_ok("set_value", json!({"name": "Contact diameter", "value": 1}));
    assert!(on(&h, second).iter().all(|&d| near(d, 1.0)));
    assert!(
        on(&h, first).iter().all(|&d| near(d, 0.6)),
        "{:?}",
        on(&h, first)
    );
    // Nothing selected: the whole plate.
    h.app.clear_selection();
    h.step(Vec::new());
    assert!(h.has("Changes go to every support on the plate and to new ones."));
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 0.8}),
    );
    all_at(&h, F::ContactDiameter, 0.8);
    // Both selected: both.
    h.app.click_select(first, false);
    h.app.click_select(second, true);
    h.step(Vec::new());
    assert!(h.has("Changes go to every support on the selected models and to new ones."));
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 0.7}),
    );
    all_at(&h, F::ContactDiameter, 0.7);
}

/// The user's case: the model selected, no support, contact diameter
/// pushed far up with a 1.3 mm shaft. The field stops at the shaft, and
/// every support's built tip is that wide (measured on its mesh), not some
/// larger than others.
#[test]
fn every_support_shows_the_contact_it_is_given() {
    let mut h = supported_tee();
    assert!(h.app.supports.edit.selected.is_empty());
    let before = tip_widths(&mut h);
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 3.8}),
    );
    assert!(near(shown(&h, F::ContactDiameter), 1.3));
    let after = tip_widths(&mut h);
    let mut measured = 0;
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        let (Some(b), Some(a)) = (b, a) else {
            continue;
        };
        assert!(same_width(*b, 0.6), "support {i} before: {b}");
        assert!(same_width(*a, 1.3), "support {i} after: {a}");
        measured += 1;
    }
    assert!(measured >= 4, "{measured} tips measured");
    // Thinner again: every one follows.
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 0.4}),
    );
    for (i, a) in tip_widths(&mut h).into_iter().enumerate() {
        if let Some(a) = a {
            assert!(same_width(a, 0.4), "support {i}: {a}");
        }
    }
}

/// How wide each support's built tip is where it meets the model, mm:
/// its round end is a ball of the contact's size, so twice how far its
/// mesh reaches past the tip's point (less the contact depth), along the
/// tip. `None` for supports whose tip stands on another support or is a
/// mini or a brace (other rules size those).
fn tip_widths(h: &mut Harness) -> Vec<Option<f64>> {
    h.step(Vec::new());
    let supports = h.app.scene.supports.clone();
    let meshes = crate::supports::shown(&mut h.app).supports.clone();
    supports
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if s.parent_tip_id.is_some() || s.mini {
                return None;
            }
            let options = crate::supports::build_options(&h.app, crate::supports::object_of(s));
            let axis = rs_supports::support_axis(s, &options);
            let d = (axis.tip_join - axis.tip).normalized();
            let t = s.settings.as_ref()?.tip.as_ref()?;
            let pen = t.penetration;
            // Only the tip's end: no other part of the support (a foot or
            // base behind a sideways tip) within reach of the ball.
            let ball = pen + t.point_diameter.max(t.diameter) / 2.0 + 0.05;
            let reach = meshes[i]
                .positions
                .iter()
                .map(|&p| Vec3::from_f32(p) - axis.tip)
                .filter(|v| v.length() <= ball)
                .map(|v| -v.dot(d))
                .fold(f64::NEG_INFINITY, f64::max);
            Some(2.0 * (reach - pen))
        })
        .collect()
}

/// A shape past its limits from a project, a saved preset or another
/// file is kept as it is: showing it changes nothing, a note says the
/// limit, and the first change brings it inside.
#[test]
fn values_past_the_limits_are_kept_until_changed() {
    let mut h = supported_tee();
    let mut wide: SupportSettings = SupportPreset::Medium.settings();
    wide.tip.as_mut().unwrap().point_diameter = 3.8;
    wide.tip.as_mut().unwrap().length = 40.0;
    for s in &mut h.app.scene.supports {
        s.settings = Some(wide.clone());
    }
    h.app.supports.settings = wide.clone();
    h.app.changed();
    for _ in 0..5 {
        h.step(Vec::new());
    }
    assert_eq!(h.app.supports.settings, wide, "showing it changed nothing");
    all_at(&h, F::ContactDiameter, 3.8);
    all_at(&h, F::TipLength, 40.0);
    assert!(h.has("Up to the shaft diameter (1.3 mm)"));
    assert!(h.has("Up to 15 mm"));
    // Another field changed: these stay.
    h.agent_ok("set_value", json!({"name": "Break point", "value": 0.2}));
    all_at(&h, F::ContactDiameter, 3.8);
    // The shaft changed: the contact comes inside.
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 1.2}));
    all_at(&h, F::ContactDiameter, 1.2);
    // The tip length changed: inside.
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 41}));
    all_at(&h, F::TipLength, 15.0);
}

/// Tips too short to show their width: a note says so (a tip is drawn
/// no wider than 1.75 times its length).
#[test]
fn a_short_tip_says_how_wide_it_shows() {
    let mut h = supported_tee();
    h.agent_ok("set_value", json!({"name": "Shaft diameter", "value": 3}));
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 1}));
    assert!(h.has("Tips this short show at most 1.75 mm wide; make them longer"));
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 2}));
    assert!(!h.has("Tips this short show at most 1.75 mm wide; make them longer"));
}

/// The user's rack mount (path in `RS_RACK_STL`): P, every support given
/// a 3.8 mm contact as a project saved before the limits holds, then
/// contact diameter 3.8 with the model selected. Every support changes,
/// each to its own shaft, in one undo step, and its tip shows that size
/// (measured on its mesh).
#[test]
#[ignore = "needs RS_RACK_STL; prints the tip widths"]
fn rack_mount_contact_at_its_top() {
    let Ok(path) = std::env::var("RS_RACK_STL") else {
        return;
    };
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({ "paths": [path] }));
    h.settle();
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    h.click("1  Prepare");
    h.settle();
    let model = h.app.selected.expect("the model is selected");
    let n = h.app.scene.supports.len();
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for x in &h.app.scene.supports {
        let st = x.settings.as_ref().unwrap();
        let k = format!(
            "contact {} shaft {}",
            F::ContactDiameter.get(st).unwrap(),
            F::ShaftDiameter.get(st).unwrap(),
        );
        *kinds.entry(k).or_default() += 1;
    }
    eprintln!("{n} supports after P: {kinds:?}");
    // As saved before the limits: every contact 3.8 mm.
    for x in &mut h.app.scene.supports {
        x.settings
            .as_mut()
            .unwrap()
            .tip
            .as_mut()
            .unwrap()
            .point_diameter = 3.8;
    }
    h.app.changed();
    let drawn: Vec<f64> = tip_widths(&mut h).into_iter().flatten().collect();
    eprintln!(
        "3.8 mm saved past the limit draws {:.3}..{:.3} mm",
        drawn.iter().copied().fold(f64::INFINITY, f64::min),
        drawn.iter().copied().fold(0.0, f64::max),
    );
    let saved = h.app.scene.supports.clone();
    let undo = h.app.history().iter().filter(|(_, k)| *k < 0).count();
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 3.8}),
    );
    h.settle();
    let steps = h.app.history().iter().filter(|(_, k)| *k < 0).count() - undo;
    let s = h.app.scene.supports.clone();
    let own = |x: &rs_scene::ParametricSupport| {
        let st = x.settings.as_ref().unwrap();
        (
            F::ContactDiameter.get(st).unwrap(),
            F::ShaftDiameter.get(st).unwrap(),
        )
    };
    let at_shaft = s.iter().filter(|x| near(own(x).0, own(x).1)).count();
    eprintln!(
        "contact 3.8 asked: {at_shaft} of {n} at their own shaft; panel {} mm; {steps} undo step(s); message {:?}",
        shown(&h, F::ContactDiameter),
        h.app.message.as_ref().map(|m| &m.0),
    );
    assert_eq!(at_shaft, n, "every support reached and clamped");
    assert_eq!(steps, 1);
    let widths = tip_widths(&mut h);
    let off: Vec<(usize, f64)> = widths
        .iter()
        .enumerate()
        .filter_map(|(i, w)| w.filter(|&w| !same_width(w, own(&s[i]).0)).map(|w| (i, w)))
        .collect();
    let measured = widths.iter().flatten().count();
    let mut by_width: std::collections::BTreeMap<String, usize> = Default::default();
    for w in widths.iter().flatten() {
        *by_width.entry(format!("{w:.2}")).or_default() += 1;
    }
    eprintln!(
        "measured {measured} tips (on another support {}, minis {}): widths {by_width:?}; {} differ from their contact",
        s.iter().filter(|x| x.parent_tip_id.is_some()).count(),
        s.iter().filter(|x| x.mini).count(),
        off.len(),
    );
    for (i, w) in off.iter().take(20) {
        eprintln!("  support {i}: {w:.3} mm, contact {}", own(&s[*i]).0);
    }
    assert!(off.is_empty());
    // One Cmd+Z puts back the reopened plate; the model stays.
    h.key(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert_eq!(h.app.scene.supports, saved);
    assert!(h.app.scene.object(model).is_some());
}
