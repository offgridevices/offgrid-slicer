//! "Keep tips needed above" and "Resin holds on supports": set by mouse
//! and keyboard and by agents, undone and redone, and what the panel and
//! the agent API tell about the tips left out and kept.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::ui_tests::Harness;

/// A 30 mm square roof 8 mm up on a 4 mm post: its broad underside gets
/// many evenly spaced tips, most of which a stronger threshold leaves out.
fn roof(h: &mut Harness) {
    let v = rs_mesh::Vec3::new;
    let mut m = rs_mesh::cuboid(v(-2.0, -2.0, 0.0), v(2.0, 2.0, 8.0));
    m.append(&rs_mesh::cuboid(v(-15.0, -15.0, 8.0), v(15.0, 15.0, 10.0)));
    h.add_mesh(m);
    h.click("1  Prepare");
}

/// Automatic supports for the selected model, as the panel's button.
fn place(h: &mut Harness) -> usize {
    h.click("Selected model");
    h.settle();
    h.app.scene.supports.len()
}

/// A setting's step and the step of the supports it placed afresh, undone
/// (`cmd+z`) or redone (`cmd+shift+z`).
fn undo(h: &mut Harness, keys: &str) {
    for _ in 0..2 {
        h.agent_ok("press_key", json!({"keys": keys}));
        h.settle();
    }
}

/// The number box on the row named `name`.
fn number_box(h: &Harness, name: &str) -> eframe::egui::Rect {
    let label = h.find(name).unwrap_or_else(|| panic!("no {name:?}"));
    h.widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| r.left() > label.right() && r.y_range().contains(label.center().y))
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no number box beside {name:?}"))
}

/// Whether `words` are painted on screen.
fn shows(h: &Harness, words: &str) -> bool {
    h.texts().iter().any(|(t, _, _)| t == words)
}

/// The panel's support-density state, as agents read it.
fn density(h: &mut Harness) -> serde_json::Value {
    h.agent_ok("get_state", json!({}))["support_density"].clone()
}

/// At the default 0 % every tip stays, each with its need; 60 % typed
/// into the field leaves some out, says so, and places again; Cmd+Z and
/// Cmd+Shift+Z go back and forth.
#[test]
fn keep_tips_needed_above_leaves_tips_out_and_undoes() {
    let mut h = Harness::new();
    roof(&mut h);
    assert_eq!(h.app.supports.auto.keep_needed_above_pct, 0.0);
    let all = place(&mut h);
    assert!(all > 8, "{all}");
    // Every automatic tip has its need (braces join supports: no tip).
    let tips: Vec<_> = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.auto && s.parent_tip_id.is_none())
        .collect();
    assert!(
        tips.iter().all(|s| s.need.is_some()),
        "every tip has a need"
    );
    assert!(!h.has("Left out 0 tips needed less than 0 %"));

    // Click the field, type, Return: supports are placed again.
    h.reveal("Keep tips needed above");
    let field = number_box(&h, "Keep tips needed above");
    h.click_at(field.center());
    h.step(vec![eframe::egui::Event::PointerMoved(field.center())]);
    h.step(Vec::new());
    h.type_text("60");
    h.key(Modifiers::NONE, Key::Enter);
    h.settle();
    assert_eq!(h.app.supports.auto.keep_needed_above_pct, 60.0);
    let fewer = h.app.scene.supports.len();
    assert!(fewer < all, "{fewer} of {all}");
    let t = h
        .app
        .supports
        .auto_notes
        .thinning
        .clone()
        .expect("thinning");
    assert!(t.dropped > 0 && t.why_kept.is_empty(), "{t:?}");
    h.step(Vec::new());
    let note = format!("Left out {} tips needed less than 60 %", t.dropped);
    assert!(shows(&h, &note), "{note} not shown");
    let d = density(&mut h);
    assert_eq!(d["keep_needed_above_pct"], 60.0);
    assert_eq!(d["last_placement"]["left_out"], t.dropped);

    // As with every automatic setting, the supports placed afresh are one
    // step and the setting another.
    undo(&mut h, "cmd+z");
    assert_eq!(h.app.supports.auto.keep_needed_above_pct, 0.0);
    assert_eq!(h.app.scene.supports.len(), all);
    undo(&mut h, "cmd+shift+z");
    assert_eq!(h.app.supports.auto.keep_needed_above_pct, 60.0);
    assert_eq!(h.app.scene.supports.len(), fewer);
}

/// Agents set both controls by name; the resin class is one click, is
/// undone with Cmd+Z, and a resin that holds better keeps no more tips.
#[test]
fn agents_set_the_threshold_and_the_resin_class() {
    let mut h = Harness::new();
    roof(&mut h);
    place(&mut h);
    h.agent_ok(
        "set_value",
        json!({"name": "Keep tips needed above", "value": 50}),
    );
    h.settle();
    assert_eq!(h.app.supports.auto.keep_needed_above_pct, 50.0);
    let standard = h.app.scene.supports.len();
    assert_eq!(density(&mut h)["resin_holds_on_supports"], "Standard");

    h.agent_ok("click", json!({"name": "Resin holds on supports Tough"}));
    h.settle();
    assert_eq!(h.app.resin.support_hold, rs_core::SupportHold::Tough);
    assert_eq!(density(&mut h)["resin_holds_on_supports"], "Tough");
    let tough = h.app.scene.supports.len();
    assert!(tough <= standard, "{tough} > {standard}");

    undo(&mut h, "cmd+z");
    assert_eq!(h.app.resin.support_hold, rs_core::SupportHold::Standard);
    assert_eq!(h.app.scene.supports.len(), standard);
    undo(&mut h, "cmd+shift+z");
    assert_eq!(h.app.resin.support_hold, rs_core::SupportHold::Tough);

    // By mouse too.
    h.click("Resin holds on supports Flexible");
    h.settle();
    assert_eq!(h.app.resin.support_hold, rs_core::SupportHold::Flexible);
}

/// get_supports gives each automatic tip its need; colouring by need is
/// a view setting with its key, and prints the same supports.
#[test]
fn need_shows_to_agents_and_in_the_view() {
    let mut h = Harness::new();
    roof(&mut h);
    place(&mut h);
    let got = h.agent_ok("get_supports", json!({}));
    let list = got["supports"].as_array().expect("supports");
    assert!(!list.is_empty());
    let needs: Vec<f64> = list.iter().filter_map(|s| s["need_pct"].as_f64()).collect();
    assert!(!needs.is_empty(), "{list:?}");
    assert!(needs.iter().all(|n| (0.0..=100.0).contains(n)), "{needs:?}");
    let before = serde_json::to_string(&h.app.scene.supports).unwrap();
    h.click("Colour supports by need");
    h.step(Vec::new());
    assert!(h.app.supports.colour_by_need);
    assert!(density(&mut h)["colour_by_need"].as_bool().unwrap());
    assert!(shows(&h, "Needed little") && shows(&h, "Needed most"));
    assert_eq!(
        serde_json::to_string(&h.app.scene.supports).unwrap(),
        before
    );
}
