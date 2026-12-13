//! Support settings that change the supports on screen as they are edited,
//! and rebuilding only the supports that changed.

use std::time::Instant;

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use rs_mesh::Vec3;
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

/// The tee supported automatically (Medium supports), on the Supports step.
fn supported_tee() -> Harness {
    let mut h = Harness::new();
    h.add_tee();
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.click("Selected model");
    h.settle();
    assert!(h.app.scene.supports.len() >= 4);
    h
}

/// Click a support type (scrolled to the panel's top first).
fn pick_type(h: &mut Harness, name: &str) {
    to_top(h);
    h.click_near(name, "Support type");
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
fn field(h: &Harness, label: &str) -> Pos2 {
    let name = h.find(label).unwrap_or_else(|| panic!("no {label:?}"));
    h.widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| (r.center().y - name.center().y).abs() < 4.0 && r.left() > name.right())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no field after {label:?}"))
        .center()
}

/// How many steps undo can take back.
fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

fn tip_lengths(h: &Harness) -> Vec<f64> {
    h.app
        .scene
        .supports
        .iter()
        .map(|s| s.settings.as_ref().unwrap().tip.as_ref().unwrap().length)
        .collect()
}

/// How far support `i`'s mesh reaches past its tip into the model, along
/// the tip's normal.
fn reach_in(h: &mut Harness, i: usize) -> f64 {
    let s = h.app.scene.supports[i].clone();
    let tip = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
    let n = Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]).normalized();
    let m = crate::supports::shown(&mut h.app).supports[i].clone();
    m.positions
        .iter()
        .map(|&p| (tip - Vec3::from_f32(p)).dot(n))
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Editing a shape field with the model selected (no support) changes
/// every support on it at once, and new ones: that field only, so a
/// support made heavy by hand keeps the rest of its shape.
#[test]
fn tip_length_changes_the_models_supports_at_once() {
    let mut h = supported_tee();
    // One support made heavy by hand.
    let heavy = h.app.scene.supports[0].id.clone();
    h.app.scene.supports[0].settings = Some(rs_supports::SupportPreset::Heavy.settings());
    h.app.changed();
    h.step(Vec::new());
    let before = crate::supports::shown(&mut h.app).supports.clone();
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 10}));
    assert!(h.has("Changes go to every support on the selected model and to new ones."));
    assert!(tip_lengths(&h).iter().all(|&l| l == 10.0));
    let contact = |h: &Harness, id: &str| {
        let s = h.app.scene.supports.iter().find(|s| s.id == id).unwrap();
        s.settings
            .as_ref()
            .unwrap()
            .tip
            .as_ref()
            .unwrap()
            .point_diameter
    };
    assert_eq!(contact(&h, &heavy), 1.0, "the heavy one kept its contact");
    // Already rebuilt on screen: every one.
    let after = crate::supports::shown(&mut h.app).supports.clone();
    for i in 0..after.len() {
        assert!(
            !std::sync::Arc::ptr_eq(&before[i], &after[i]),
            "support {i}"
        );
    }
    // And new supports take it.
    assert_eq!(h.app.supports.settings.tip.as_ref().unwrap().length, 10.0);
    // Picking Medium again puts its built-in values back, on them too.
    pick_type(&mut h, "Medium");
    h.picture("support-type-live");
    assert!(tip_lengths(&h).iter().all(|&l| l == 3.0));
    assert_eq!(contact(&h, &heavy), 1.0, "only the fields that differed");
    // Another type shows its own values and changes nothing.
    pick_type(&mut h, "Light");
    assert_eq!(h.app.supports.settings.tip.as_ref().unwrap().length, 2.0);
    assert!(tip_lengths(&h).iter().all(|&l| l == 3.0));
}

/// With supports selected, an edit goes to them alone.
#[test]
fn with_a_selection_only_the_selected_change() {
    let mut h = supported_tee();
    let picked: Vec<String> = h.app.scene.supports[..2]
        .iter()
        .map(|s| s.id.clone())
        .collect();
    h.app.supports.edit.selected = picked.iter().cloned().collect();
    h.step(Vec::new());
    h.agent_ok(
        "set_value",
        json!({"name": "Contact diameter", "value": 1.2}),
    );
    assert!(h.has("Changes go to the selected supports and to new ones."));
    for s in &h.app.scene.supports {
        let d = s
            .settings
            .as_ref()
            .unwrap()
            .tip
            .as_ref()
            .unwrap()
            .point_diameter;
        if picked.contains(&s.id) {
            assert_eq!(d, 1.2);
            assert!(!s.auto, "changed by hand");
        } else {
            assert_eq!(d, 0.6, "{s:?}");
        }
    }
}

/// Dragging a field is one undo step, however many frames it takes; a
/// typed value is one more.
#[test]
fn one_undo_step_per_edit() {
    let mut h = supported_tee();
    let undo = undo_steps(&h);
    to_top(&mut h);
    h.reveal("Tip length");
    let at = field(&h, "Tip length");
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut lengths = Vec::new();
    for k in 1..=20 {
        let p = Pos2::new(at.x + 4.0 * k as f32, at.y);
        h.step(vec![Event::PointerMoved(p)]);
        lengths.push(tip_lengths(&h)[0]);
    }
    h.step(vec![Event::PointerButton {
        pos: Pos2::new(at.x + 80.0, at.y),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
    let dragged = tip_lengths(&h)[0];
    assert!(dragged > 3.5, "dragged to {dragged}");
    // The supports followed the drag frame by frame.
    let steps = lengths.windows(2).filter(|w| w[1] > w[0]).count();
    assert!(steps > 5, "{lengths:?}");
    assert_eq!(undo_steps(&h), undo + 1, "one step for the drag");
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 7}));
    assert_eq!(undo_steps(&h), undo + 2, "one for the typed value");
    h.app.undo();
    assert!(tip_lengths(&h).iter().all(|&l| l == dragged));
    h.app.undo();
    assert!(tip_lengths(&h).iter().all(|&l| l == 3.0));
    // A model with no supports selected: nothing on the plate changes;
    // the setting is a step of its own, which undo takes back.
    h.add_block([5.0, 5.0, 5.0]);
    h.step(Vec::new());
    let undo = undo_steps(&h);
    let before = crate::app::Settings::of(&h.app);
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 5}));
    h.step(Vec::new());
    assert_eq!(undo_steps(&h), undo + 1);
    assert!(tip_lengths(&h).iter().all(|&l| l == 3.0));
    h.app.undo();
    assert_eq!(crate::app::Settings::of(&h.app), before);
}

/// Contact depth pushes every tip into the model by that much, and the
/// models turn see-through meanwhile so the tips inside show.
#[test]
fn contact_depth_moves_tips_into_the_model() {
    let mut h = supported_tee();
    // The tips under the slab's flat underside.
    let flat: Vec<usize> = (0..h.app.scene.supports.len())
        .filter(|&i| h.app.scene.supports[i].tip_normal[2] < -0.99)
        .collect();
    assert!(!flat.is_empty());
    let before: Vec<f64> = flat.iter().map(|&i| reach_in(&mut h, i)).collect();
    assert!(!crate::supports::peeking(&h.app));
    h.agent_ok("set_value", json!({"name": "Contact depth", "value": 1}));
    // See-through for a moment from the edit (a slow test may be past it).
    assert!(h.app.supports.peek_until.is_some(), "models see-through");
    h.picture("contact-depth-1mm");
    for (k, &i) in flat.iter().enumerate() {
        let now = reach_in(&mut h, i);
        assert!(
            (now - before[k] - 1.0).abs() < 0.02,
            "support {i}: {} -> {now}",
            before[k]
        );
        // The tip's point is 1 mm in, its round end a point radius further.
        assert!((now - 1.3).abs() < 0.02, "support {i}: {now}");
        // Under the slab (its underside at z = 10), so inside the model.
        let s = &h.app.scene.supports[i];
        assert!((s.tip[2] - 10.0).abs() < 1e-6);
    }
}

/// A change rebuilds only the supports it touched, and redraws only the
/// groups they are drawn in.
#[test]
fn an_edit_rebuilds_only_the_supports_it_touched() {
    let mut h = supported_tee();
    let n = h.app.scene.supports.len();
    h.step(Vec::new());
    assert_eq!(h.app.supports.caches.rebuilt, 0, "nothing changed");
    // One support moved, with nothing standing on it: it alone.
    let all = &h.app.scene.supports;
    let held = |id: &String| {
        all.iter()
            .any(|s| s.parent_tip_id.as_ref() == Some(id) || s.parent_base_id.as_ref() == Some(id))
    };
    let alone = all
        .iter()
        .position(|s| s.parent_tip_id.is_none() && s.parent_base_id.is_none() && !held(&s.id))
        .expect("a support nothing stands on");
    h.app.checkpoint();
    h.app.scene.supports[alone].tip[0] += 0.5;
    h.app.changed();
    h.step(Vec::new());
    assert_eq!(h.app.supports.caches.rebuilt, 1);
    // Undo: it alone again.
    h.app.undo();
    h.step(Vec::new());
    assert_eq!(h.app.supports.caches.rebuilt, 1);
    // A shape edit: every support of the type.
    h.agent_ok("set_value", json!({"name": "Break point", "value": 0.3}));
    assert_eq!(h.app.supports.caches.rebuilt, n);
    // Selecting one (drawn on its own) builds nothing.
    let version = h.app.version;
    h.app
        .supports
        .edit
        .selected
        .insert(h.app.scene.supports[0].id.clone());
    h.step(Vec::new());
    assert_eq!(h.app.version, version);
}

/// Frame times in ms: the median and the slowest.
fn spread(mut t: Vec<f64>) -> String {
    t.sort_by(f64::total_cmp);
    format!(
        "median {:.1} ms, slowest {:.1} ms over {} frames",
        t[t.len() / 2],
        t[t.len() - 1],
        t.len()
    )
}

/// The user's rack mount (path in `RS_RACK_STL`, prepared with P): how long
/// supports take to follow a settings change and a support being dragged.
#[test]
#[ignore = "needs RS_RACK_STL; prints timings"]
fn rack_mount_support_timings() {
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
    let n = h.app.scene.supports.len();
    eprintln!("supports: {n}");
    // Everything from nothing.
    h.app.supports.built = None;
    h.app.supports.caches = Default::default();
    let t = Instant::now();
    crate::supports::built(&mut h.app);
    eprintln!("cold build with rafts: {:?}", t.elapsed());
    // Tip length typed in: the supports of the type change at once.
    let t = Instant::now();
    h.agent_ok("set_value", json!({"name": "Tip length", "value": 4}));
    eprintln!(
        "tip length typed: {} supports rebuilt, answered in {:?}",
        h.app.supports.caches.rebuilt,
        t.elapsed()
    );
    // Tip length dragged: every frame of the drag.
    to_top(&mut h);
    h.reveal("Tip length");
    let at = field(&h, "Tip length");
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut frames = Vec::new();
    for k in 1..=30 {
        let t = Instant::now();
        h.step(vec![Event::PointerMoved(Pos2::new(
            at.x + 3.0 * k as f32,
            at.y,
        ))]);
        frames.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    h.step(vec![Event::PointerButton {
        pos: Pos2::new(at.x + 90.0, at.y),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    eprintln!(
        "tip length dragged ({} rebuilt a frame): {}",
        h.app.supports.caches.rebuilt,
        spread(frames)
    );
    h.settle();
    // One support's tip dragged.
    let mut frames = Vec::new();
    for _ in 0..30 {
        h.app.scene.supports[0].tip[0] += 0.05;
        h.app.changed();
        let t = Instant::now();
        h.step(Vec::new());
        frames.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("one tip dragged: {}", spread(frames));
    // One plate support's base dragged: its raft is made again behind.
    let i = (0..n)
        .find(|&i| !h.app.scene.supports[i].base_on_model)
        .expect("a support on the plate");
    let mut frames = Vec::new();
    for _ in 0..30 {
        h.app.scene.supports[i].base[0] += 0.05;
        h.app.changed();
        let t = Instant::now();
        h.step(Vec::new());
        frames.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("one base dragged: {}", spread(frames));
    let t = Instant::now();
    h.settle();
    eprintln!("raft caught up {:?} after the drag", t.elapsed());
    let mut frames = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        h.step(Vec::new());
        frames.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("still: {}", spread(frames));
}
