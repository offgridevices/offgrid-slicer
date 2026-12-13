//! The resin settings: where they open from, what they show first, and
//! the way back to the values they came with.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::ui_tests::Harness;

/// A picture once the window has faded in.
fn pictures(h: &mut Harness, name: &str) {
    for _ in 0..30 {
        h.step(Vec::new());
    }
    h.picture(&format!("resin-{name}"));
}

/// Open the resin settings as the tool bar's resin name does; a window
/// is measured on its first frame and shown on the next.
fn open(h: &mut Harness) {
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    h.step(Vec::new());
}

/// The Resin settings button on the Prepare panel opens them with one
/// click, as do the Settings menu and Cmd+R; the main values show without
/// opening Advanced.
#[test]
fn one_click_opens_the_resin_settings() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    assert!(!h.app.settings.open);
    h.click("Resin settings…");
    assert!(h.app.settings.open);
    h.step(Vec::new());
    for name in [
        "Resin profile",
        "Layer height",
        "Exposure time",
        "Bottom exposure time",
        "Bottom layers",
        "Advanced",
    ] {
        assert!(h.has(name), "{name:?} missing: {:?}", h.labels());
    }
    // The rest waits under Advanced.
    assert!(!h.has("Lift and retract"), "{:?}", h.labels());
    pictures(&mut h, "window");
    h.click("Advanced");
    assert!(
        h.has("Lift and retract") && h.has("Waits"),
        "{:?}",
        h.labels()
    );
    pictures(&mut h, "advanced");
    // Every control in there has a name of its own, for agents.
    for group in [
        "Name",
        "Lift and retract",
        "Changes by height",
        "Waits",
        "Size compensation",
        "Cost",
    ] {
        h.click(group);
    }
    h.step(Vec::new());
    h.step(Vec::new());
    {
        let tree = &h.app.agent.lock().tree;
        assert!(tree.unnamed().is_empty(), "{:?}", tree.unnamed());
        assert!(tree.shared_names().is_empty(), "{:?}", tree.shared_names());
    }
    h.agent_ok(
        "set_value",
        json!({"name": "Normal layers Exposure", "window": "Print settings", "value": 3.5}),
    );
    assert_eq!(h.app.resin.normal.exposure_s, 3.5);
    h.click("Advanced");

    // Another tab, then the keyboard and the menu bring the resin back.
    h.click("Printer settings");
    assert!(!h.has("Bottom exposure time"));
    h.key(Modifiers::COMMAND, Key::R);
    assert!(h.has("Bottom exposure time"), "{:?}", h.labels());
    h.click("Printer settings");
    h.app.settings.open = false;
    h.step(Vec::new());
    h.click("Settings");
    pictures(&mut h, "menu");
    h.agent_ok("click", json!({"name": "Resin settings…"}));
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(
        h.app.settings.open && h.has("Bottom exposure time"),
        "{:?}",
        h.labels()
    );
}

/// Exposure changed in the resin settings, by an agent or a person, is
/// what the next slice prints with; the row says what it was.
#[test]
fn editing_the_exposure_changes_the_slice() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    open(&mut h);
    let before = h.app.resin.normal.exposure_s;
    let version = h.app.version;
    h.agent_ok(
        "set_value",
        json!({"name": "Exposure time", "window": "Print settings", "value": 4.2}),
    );
    h.agent_ok(
        "set_value",
        json!({"name": "Bottom exposure time", "window": "Print settings", "value": 30}),
    );
    h.agent_ok(
        "set_value",
        json!({"name": "Bottom layers", "window": "Print settings", "value": 5}),
    );
    assert_eq!(h.app.resin.normal.exposure_s, 4.2);
    assert_eq!(h.app.resin.bottom.exposure_s, 30.0);
    assert_eq!(h.app.resin.bottom_layer_count, 5);
    assert!(h.app.version > version, "the slice is redone");
    let was = format!("changed, was {before} s");
    assert!(h.has(&was), "{was:?} missing: {:?}", h.labels());
    let settings = h.agent_ok("get_settings", json!({"which": "resin"}));
    assert_eq!(settings["resin"]["normal"]["exposure_s"], 4.2, "{settings}");
    pictures(&mut h, "changed");

    // The layer height of the bottom layers follows the main one.
    h.agent_ok(
        "set_value",
        json!({"name": "Layer height", "window": "Print settings", "value": 30}),
    );
    assert_eq!(h.app.resin.normal.layer_height_um, 30.0);
    assert_eq!(h.app.resin.bottom.layer_height_um, 30.0);

    let ctx = h.ctx.clone();
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.agent_ok("wait_until_idle", json!({}));
    h.settle();
    let s = h.app.sliced.as_ref().expect("sliced");
    let (made, _) = rs_formats::resin_read::resin_settings(&s.goo, &h.app.resin).unwrap();
    assert_eq!(made.normal.exposure_s, 4.2);
    assert_eq!(made.bottom.exposure_s, 30.0);
    assert_eq!(made.bottom_layer_count, 5);
}

/// "Back to …" restores the values the profile came with: the built-in
/// ones, or those of the print file they were taken from.
#[test]
fn back_restores_the_values_the_settings_came_with() {
    let mut h = Harness::new();
    let builtin = h.app.resin.clone();
    open(&mut h);
    assert!(h.has("Built-in profile"), "{:?}", h.labels());
    h.agent_ok(
        "set_value",
        json!({"name": "Exposure time", "window": "Print settings", "value": 9}),
    );
    assert!(h.has("Built-in profile, with 1 change"), "{:?}", h.labels());
    h.click("Back to the built-in values");
    assert_eq!(h.app.resin, builtin);
    assert!(h.has("Built-in profile"), "{:?}", h.labels());
}
