//! A printer connected that is not the printer chosen: the card says so,
//! sending is blocked with the reason, one click switches back, and agents
//! are told the same. Nothing is ever sent: the printer is a stand-in at a
//! documentation address (192.0.2.1), and the send is only tried against
//! the block, which refuses before anything is made or sent.

use std::sync::Arc;

use serde_json::json;

use rs_core::profiles::PHROZEN_REVO_16K;

use crate::ui_tests::Harness;
use crate::ui_tests_printer::stand_in;

const SEND: &str = "Send wirelessly to 3D printer";
const S4U: &str = "Elegoo Saturn 4 Ultra";

/// A sliced block, with the stand-in Saturn 4 Ultra connected and saying
/// what it is, as the real one does.
fn connected(dark: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(dark);
    h.add_block([10.0, 10.0, 3.0]);
    h.click("2  Preview");
    h.settle();
    stand_in(&mut h, json!({ "CurrentStatus": [0] }));
    h.app.printer_ui.attributes = Some(rs_printer::Attributes::parse(&json!({
        "MachineName": "Saturn 4 Ultra",
        "Resolution": "11520x5120",
        "SupportFileType": ["goo", "ctb"],
    })));
    h.settle();
    h
}

fn enabled(h: &Harness, name: &str) -> bool {
    h.app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .enabled
}

fn painted(h: &Harness, text: &str) -> bool {
    h.texts().iter().any(|(t, _, _)| t.contains(text))
}

#[test]
fn another_printer_chosen_blocks_sending_until_switched_back() {
    for dark in [false, true] {
        let mut h = connected(dark);
        let (printer, resin) = (h.app.printer.clone(), h.app.resin.clone());
        assert!(enabled(&h, SEND));
        assert!(crate::printer_match::mismatch(&h.app).is_none());
        let state = h.agent_ok("get_state", json!({}));
        assert!(state["network_printer"]["not_the_printer_chosen"].is_null());

        // The 16K: an Elegoo printer too, the same file type, another
        // screen. Its print file would not print right on this Saturn.
        h.agent_ok(
            "choose_printer",
            json!({ "name": "Elegoo Saturn 4 Ultra 16K" }),
        );
        h.settle();
        assert!(painted(&h, "Connected: Saturn 4 Ultra"));
        assert!(painted(
            &h,
            "Not the printer chosen: sending to it is blocked"
        ));
        assert!(!enabled(&h, SEND), "Send is blocked");
        assert!(painted(&h, "The connected printer is the Saturn 4 Ultra"));
        let back = format!("Switch back to {S4U}");
        assert!(enabled(&h, &back));
        // One font: names, numbers and reasons are all in the text font.
        assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
        h.picture(if dark {
            "wrong-printer-dark"
        } else {
            "wrong-printer-light"
        });
        // Agents are told the same.
        let state = h.agent_ok("get_state", json!({}));
        let m = &state["network_printer"]["not_the_printer_chosen"];
        assert_eq!(m["connected"], "Saturn 4 Ultra");
        assert_eq!(m["chosen"], "Elegoo Saturn 4 Ultra 16K");
        assert_eq!(m["switch_back_to"], S4U);
        assert!(m["why"].as_str().unwrap().contains("does not print right"));
        // However the send is asked for, the block refuses it before
        // anything is made or sent.
        let ctx = h.ctx.clone();
        let goo = Arc::clone(&h.app.sliced.as_ref().unwrap().goo);
        let format = crate::print_files::format_of(&h.app.printer);
        let chosen = h.app.printer.clone();
        h.app
            .printer_ui
            .upload(&ctx, "block.goo".into(), goo, format, chosen);
        assert!(!crate::printer_ui::uploading(&h.app.printer_ui));
        let said = h.app.printer_ui.message.clone().unwrap();
        assert!(said.1 && said.0.starts_with("Not sent"), "{said:?}");

        // One click back: the printer and its resin as they were.
        h.click(&back);
        h.settle();
        assert_eq!(h.app.printer, printer);
        assert_eq!(h.app.resin, resin);
        assert!(crate::printer_match::mismatch(&h.app).is_none());
        assert!(enabled(&h, SEND));
        assert!(!painted(&h, "Not the printer chosen"));
    }
}

#[test]
fn a_revo_chosen_shows_the_block_too() {
    let mut h = connected(true);
    // A Revo's print files are .prz, which the Saturn does not take; its
    // profile has no Elegoo send of its own, so without the block the
    // panel would show no Send at all and leave it unsaid.
    h.agent_ok("choose_printer", json!({ "name": PHROZEN_REVO_16K }));
    h.settle();
    assert!(!enabled(&h, SEND));
    assert!(painted(&h, "Not the printer chosen"));
    h.click(&format!("Switch back to {S4U}"));
    h.settle();
    assert_eq!(h.app.printer.name, S4U);
    assert_eq!(h.app.resin.printer, S4U);
    assert!(enabled(&h, SEND));
}

#[test]
fn escape_closes_print_settings_however_it_was_opened() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    let selected = h.app.selected;
    assert!(selected.is_some());
    // By mouse.
    h.click("Settings");
    h.click("Resin settings…");
    assert!(h.app.settings.open);
    h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::Escape);
    h.settle();
    assert!(!h.app.settings.open, "Escape closes it");
    assert_eq!(h.app.selected, selected, "and only it");
    // By an agent, its key pressed by the agent too.
    h.agent_ok("click", json!({ "name": "Settings" }));
    h.agent_ok("click", json!({ "name": "Resin settings…" }));
    h.settle();
    assert!(h.app.settings.open);
    h.agent_ok("press_key", json!({ "keys": "escape" }));
    h.settle();
    assert!(!h.app.settings.open);
    // A list open in it: Escape closes the list first, then the window.
    h.click("Settings");
    h.click("Resin settings…");
    h.settle();
    h.agent_ok("click", json!({ "name": "Resin profile" }));
    h.step(Vec::new());
    assert!(eframe::egui::Popup::is_any_open(&h.ctx));
    h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::Escape);
    h.settle();
    assert!(h.app.settings.open, "the list closed, not the window");
    h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::Escape);
    h.settle();
    assert!(!h.app.settings.open);
}

#[test]
fn the_printer_details_say_so_and_switch_back_too() {
    for dark in [false, true] {
        let mut h = connected(dark);
        let (printer, resin) = (h.app.printer.clone(), h.app.resin.clone());
        h.agent_ok(
            "choose_printer",
            json!({ "name": "Elegoo Saturn 4 Ultra 16K" }),
        );
        h.settle();
        h.click("Printer and resin details");
        h.settle();
        assert!(h.app.printer_ui.chip_open);
        // Why, at the top of the details, with the way back.
        let why = crate::printer_match::mismatch(&h.app).unwrap().why();
        assert!(painted(&h, &why[..40]), "{why}");
        h.picture(if dark {
            "wrong-printer-details-dark"
        } else {
            "wrong-printer-details-light"
        });
        // The details' own button (the first of that name: the menu is
        // over the panel).
        let back = format!("Switch back to {S4U}");
        let first = h
            .app
            .agent
            .lock()
            .tree
            .controls()
            .into_iter()
            .filter(|c| c.name == back)
            .min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
            .unwrap();
        h.agent_ok("click", json!({ "id": first.id }));
        h.settle();
        assert!(!h.app.printer_ui.chip_open, "the details close");
        assert_eq!(h.app.printer, printer);
        assert_eq!(h.app.resin, resin);
    }
}

#[test]
fn the_printer_list_takes_over_from_the_printer_details() {
    let mut h = Harness::new();
    h.settle();
    h.click("Printer and resin details");
    h.settle();
    assert!(h.app.printer_ui.chip_open);
    // By an agent, as in the live check, and by mouse.
    h.agent_ok("click", json!({ "name": "Printer list…" }));
    h.settle();
    assert!(h.app.printer_list.open);
    assert!(!h.app.printer_ui.chip_open, "the details make way");
    h.app.printer_list.open = false;
    h.click("Printer and resin details");
    h.settle();
    h.click("Printer list…");
    h.settle();
    assert!(h.app.printer_list.open && !h.app.printer_ui.chip_open);
}
