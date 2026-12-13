//! Tab switches between the Prepare and Preview steps; Preview is always
//! sliced and Prepare is for editing: going to Preview slices a changed
//! plate (an unchanged one keeps its slice), edits on Prepare make the
//! slice out of date without slicing, and a slice still running when
//! going back to Prepare goes on or, once the plate changes, is dropped.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::app::Screen;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_tests::Harness;

fn tab(h: &mut Harness) {
    h.key(Modifiers::NONE, Key::Tab);
}

fn focused(h: &Harness) -> Option<eframe::egui::Id> {
    h.ctx.memory(|m| m.focused())
}

fn slice_state(h: &mut Harness) -> String {
    h.agent_ok("get_state", json!({}))["slice_state"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The slice of the plate as it is now, with its layers' address (the
/// same address: the same slice, not made again).
fn current(h: &Harness) -> Option<(u64, usize)> {
    crate::panels::current_slice(&h.app).map(|s| (s.version, s.layers.as_ptr() as usize))
}

/// An edit on Prepare: the model moves on the plate.
fn nudge(h: &mut Harness, id: u64) {
    let [x, y, z] = h.app.placements[&id].pos;
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [x + 3.0, y, z]}),
    );
}

#[test]
fn tab_switches_between_prepare_and_preview() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    assert_eq!(h.app.screen, Screen::Prepare);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Preview);
    // The Tab switched the step, and did not give a control the keyboard.
    assert_eq!(focused(&h), None);
    assert_eq!(crate::theme::ring_on(&h.ctx), None);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Preview);
    // From the printer's screen, to Prepare.
    h.app.screen = Screen::Printer;
    h.step(Vec::new());
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare);
    // Shift+Tab and Control+Tab keep their own work.
    h.key(Modifiers::SHIFT, Key::Tab);
    assert_eq!(h.app.screen, Screen::Prepare);
    assert!(
        focused(&h).is_some(),
        "Shift+Tab gives a control the keyboard"
    );
    // The View menu says it, with the key.
    h.key(Modifiers::NONE, Key::Escape);
    h.menu("View");
    assert!(h.has("Go to Preview"), "{:?}", h.labels());
    h.click("Go to Preview");
    assert_eq!(h.app.screen, Screen::Preview);
}

#[test]
fn tab_in_a_field_moves_to_the_next_control() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    h.click(crate::settings_search::BOX_NAME);
    assert!(h.ctx.text_edit_focused(), "the search box has the keyboard");
    let in_box = focused(&h);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare, "Tab in a field switched");
    let next = focused(&h);
    assert!(next.is_some() && next != in_box, "Tab did not move on");
    // A control Tab moved the keyboard to: Tab goes on moving it.
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare);
    assert!(focused(&h).is_some() && focused(&h) != next);
    // Esc lets go of the keyboard: Tab switches the steps again.
    h.key(Modifiers::NONE, Key::Escape);
    assert_eq!(focused(&h), None);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Preview);
}

#[test]
fn tab_does_nothing_with_a_window_or_menu_open() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    // A window.
    h.app.keymap.open = true;
    h.step(Vec::new());
    h.step(Vec::new());
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare, "switched under a window");
    h.app.keymap.open = false;
    h.key(Modifiers::NONE, Key::Escape);
    h.step(Vec::new());
    // A menu.
    h.click("OffGrid Slicer");
    assert!(eframe::egui::Popup::is_any_open(&h.ctx));
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Prepare, "switched under a menu");
    h.key(Modifiers::NONE, Key::Escape);
    h.key(Modifiers::NONE, Key::Escape);
    h.step(Vec::new());
    assert!(!eframe::egui::Popup::is_any_open(&h.ctx));
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Preview);
}

#[test]
fn preview_slices_a_changed_plate_and_keeps_an_unchanged_one() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    assert_eq!(slice_state(&mut h), "not_sliced");
    // Prepare never slices.
    assert!(h.app.slice_job.is_none() && h.app.sliced.is_none());
    tab(&mut h);
    h.settle();
    let first = current(&h).expect("Preview sliced the plate");
    assert_eq!(slice_state(&mut h), "current");
    assert!(crate::layer_bar::shown(&h.app));
    // Back and forth, unchanged: the same slice, at once.
    tab(&mut h);
    tab(&mut h);
    assert_eq!(h.app.screen, Screen::Preview);
    assert!(h.app.slice_job.is_none(), "an unchanged plate sliced again");
    assert_eq!(current(&h), Some(first));
    // An edit on Prepare: out of date, and nothing slices there.
    tab(&mut h);
    nudge(&mut h, id);
    h.settle();
    assert_eq!(h.app.screen, Screen::Prepare);
    assert!(h.app.slice_job.is_none(), "Prepare sliced");
    assert_eq!(current(&h), None);
    assert_eq!(slice_state(&mut h), "out_of_date");
    // The old slice is not shown as the print on Preview while the new
    // one is made.
    h.app.screen = Screen::Preview;
    assert!(!crate::layer_bar::shown(&h.app));
    assert!(!crate::simulator::active(&h.app));
    assert!(!crate::pixel_layer::export_on(&h.app));
    h.app.screen = Screen::Prepare;
    // To Preview: it slices the plate as it is now.
    tab(&mut h);
    h.settle();
    let second = current(&h).expect("Preview sliced the changed plate");
    assert_ne!(second.0, first.0);
    assert_eq!(second.0, h.app.version);
    assert_eq!(slice_state(&mut h), "current");
}

#[test]
fn a_slice_running_when_going_back_to_prepare() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    // On Preview for one frame: the slice starts; then back on Prepare.
    h.app.screen = Screen::Preview;
    h.step(Vec::new());
    assert!(h.app.slice_job.is_some(), "Preview started a slice");
    h.app.screen = Screen::Prepare;
    // The plate as it was: the slice goes on, and Preview has it at once.
    h.settle();
    assert_eq!(h.app.screen, Screen::Prepare);
    let done = current(&h).expect("the slice went on on Prepare");
    tab(&mut h);
    assert!(h.app.slice_job.is_none());
    assert_eq!(current(&h), Some(done));
    // Again, and the plate changes on Prepare while it slices: that slice
    // is dropped, and nothing slices until Preview opens.
    tab(&mut h);
    nudge(&mut h, id);
    assert_eq!(h.app.screen, Screen::Prepare);
    h.app.screen = Screen::Preview;
    h.step(Vec::new());
    assert!(h.app.slice_job.is_some(), "Preview started a slice");
    h.app.screen = Screen::Prepare;
    // An edit, made without running frames (the slice must still run).
    h.app.changed();
    h.step(Vec::new());
    assert!(h.app.slice_job.is_none(), "the out-of-date slice went on");
    h.settle();
    assert_eq!(current(&h), None);
    assert_eq!(slice_state(&mut h), "out_of_date");
    assert!(h.app.slice_job.is_none(), "Prepare sliced");
    tab(&mut h);
    h.settle();
    assert_eq!(current(&h).map(|c| c.0), Some(h.app.version));
}

/// Agents switch the steps as a person does, and read where the slice
/// stands.
#[test]
fn agents_switch_steps_and_read_the_slice() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    h.agent_ok("press_key", json!({"keys": "tab"}));
    h.agent_ok("wait_until_idle", json!({}));
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["screen"], "preview");
    assert_eq!(state["slice_state"], "current");
    assert_eq!(state["sliced"]["up_to_date"], true);
    h.agent_ok("press_key", json!({"keys": "tab"}));
    assert_eq!(h.agent_ok("get_state", json!({}))["screen"], "prepare");
    // The steps are buttons agents can click, and say which is open.
    let controls = h.agent_ok("get_controls", json!({}));
    let preview = controls
        .as_array()
        .or_else(|| controls["controls"].as_array())
        .unwrap()
        .iter()
        .find(|c| c["name"] == "2  Preview")
        .cloned()
        .expect("the Preview step is a control");
    h.agent_ok("click", json!({"id": preview["id"]}));
    assert_eq!(h.agent_ok("get_state", json!({}))["screen"], "preview");
    // An agent's click in a field gives it the keyboard, as a person's
    // does: Tab then moves on, and does not switch the steps.
    h.agent_ok("press_key", json!({"keys": "tab"}));
    let found = h.agent_ok("get_controls", json!({"text": "search settings"}));
    let field = found["controls"][0]["id"].clone();
    h.agent_ok("click", json!({"id": field}));
    assert!(
        h.ctx.text_edit_focused(),
        "the click left the field without the keyboard"
    );
    h.agent_ok("press_key", json!({"keys": "tab"}));
    assert_eq!(h.agent_ok("get_state", json!({}))["screen"], "prepare");
    h.agent_ok("press_key", json!({"keys": "escape"}));
    h.agent_ok("press_key", json!({"keys": "tab"}));
    assert_eq!(h.agent_ok("get_state", json!({}))["screen"], "preview");
}

/// The step tabs' track is taller than a row, and the open one has the fill
/// that says where you are, by day and at night.
#[test]
fn the_step_tabs_are_tall_and_show_the_open_one() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.settle();
        let r = h.find("1  Prepare").expect("the Prepare tab");
        assert!(
            // On their track, less its pad above and below.
            r.height() >= size::STEP_TAB_H - 2.0 * size::TRACK_PAD - 0.5,
            "{r:?} is not taller"
        );
        let other = h.find("2  Preview").unwrap();
        assert!((other.height() - r.height()).abs() < 0.5);
        let fill = color::chosen();
        let lit = |h: &Harness, rect: eframe::egui::Rect| {
            h.filled_rects()
                .iter()
                .any(|(f, c)| *c == fill && f.contains_rect(rect.shrink(2.0)))
        };
        assert!(lit(&h, r), "Prepare is not lit (dark {dark})");
        assert!(!lit(&h, other), "Preview is lit (dark {dark})");
    }
}
