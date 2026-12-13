//! The printer list: found from the printer card's menu, searched by
//! typing, a printer used with the maker's resin settings; and the same
//! through the agent tools, which find the same printers in the same order.

use serde_json::json;

use rs_core::profiles::{PHROZEN_REVO_14K, PHROZEN_REVO_16K, PHROZEN_REVO_16K_MAX};

use crate::ui_tests::Harness;

/// The printers whose Use button the list shows now.
fn usable(h: &Harness) -> Vec<String> {
    h.app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .filter_map(|c| c.name.strip_prefix("Use ").map(str::to_owned))
        .filter(|n| n != "this printer")
        .collect()
}

#[test]
fn a_printer_is_found_and_used_from_the_list() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.settle();
        // From the printer card's menu.
        h.click("Printer and resin details");
        h.settle();
        h.click("Printer list…");
        h.settle();
        assert!(h.app.printer_list.open);
        h.click("Search printers");
        h.type_text("phrozen");
        h.settle();
        assert_eq!(
            usable(&h),
            [
                "Phrozen Sonic Mighty Revo 16K MAX",
                "Phrozen Sonic Mighty Revo 16K",
                "Phrozen Sonic Mighty Revo 14K",
            ]
        );
        // The 8K is listed, with why it cannot be used.
        assert!(h.has("Phrozen Sonic Mighty 8K"), "{:?}", h.labels());
        assert!(h.has("Not supported yet"));
        // One font: names, numbers and reasons are all in the text font.
        assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
        h.picture(if dark {
            "printer-list-phrozen-dark"
        } else {
            "printer-list-phrozen-light"
        });
        // Narrowed to one by typing more.
        h.type_text(" max");
        h.settle();
        assert_eq!(usable(&h), ["Phrozen Sonic Mighty Revo 16K MAX"]);
        h.agent_ok(
            "click",
            json!({"name": "Use Phrozen Sonic Mighty Revo 16K MAX"}),
        );
        h.settle();
        assert!(!h.app.printer_list.open, "the list closes once used");
        assert_eq!(h.app.printer.name, PHROZEN_REVO_16K_MAX);
        assert_eq!(h.app.printer.file_format, "prz");
        // Phrozen's own settings for it came with it.
        assert_eq!(h.app.resin.printer, PHROZEN_REVO_16K_MAX);
        assert_eq!(h.app.resin.normal.exposure_s, 0.9);
        assert_eq!(h.app.resin.bottom_layer_count, 8);
        // The card shows it.
        assert!(h.has(PHROZEN_REVO_16K_MAX), "{:?}", h.labels());
    }
}

#[test]
fn agents_find_and_choose_printers_as_the_list_does() {
    let mut h = Harness::new();
    h.settle();
    let found = h.agent_ok("find_printers", json!({"query": "16k"}));
    let names: Vec<&str> = found["printers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Elegoo Saturn 4 Ultra 16K",
            "Phrozen Sonic Mighty Revo 16K MAX",
            "Phrozen Sonic Mighty Revo 16K",
        ]
    );
    // Each with its facts, as the card shows them.
    let max = &found["printers"][1];
    assert_eq!(max["pixels"], json!([15104, 6230]));
    assert_eq!(max["file"], ".prz");
    assert_eq!(max["status"], "untested");
    assert_eq!(
        max["product_page"],
        "https://phrozen3d.com/en/products/sonic-mighty-revo-max"
    );
    // The same matches, in the same order, as the window.
    h.app.printer_list.open = true;
    h.app.printer_list.query = "16k".into();
    h.settle();
    let window: Vec<String> =
        super::printer_list::search(&super::printer_list::all(&h.app), &h.app.printer_list.query)
            .iter()
            .map(|e| e.name())
            .collect();
    assert_eq!(window, names);
    h.app.printer_list.open = false;

    // Chosen by another of its names, with Phrozen's resin settings.
    let chosen = h.agent_ok("choose_printer", json!({"name": "revo 14k"}));
    assert_eq!(chosen["printer"], "Phrozen Sonic Mighty Revo 14K");
    assert_eq!(chosen["resin_switched"], true);
    assert_eq!(h.app.printer.name, PHROZEN_REVO_14K);
    assert_eq!(h.app.resin.printer, PHROZEN_REVO_14K);
    assert_eq!(h.app.resin.bottom.exposure_s, 35.0);
    // Without the maker's resin: the resin stays.
    let resin = h.app.resin.clone();
    h.agent_ok(
        "choose_printer",
        json!({"name": PHROZEN_REVO_16K, "use_recommended_resin": false}),
    );
    assert_eq!(h.app.printer.name, PHROZEN_REVO_16K);
    assert_eq!(h.app.resin, resin);
    // Not supported yet: refused, with the reason.
    let refused = h.agent("choose_printer", json!({"name": "Mighty 8K"}));
    let why = refused.expect_err("the 8K cannot be used");
    assert!(
        why.contains("not supported yet") && why.contains("encrypted"),
        "{why}"
    );
    assert_eq!(h.app.printer.name, PHROZEN_REVO_16K);
    // Two matches: named, nothing changed.
    let two = h.agent("choose_printer", json!({"name": "halot sky"}));
    assert!(two.expect_err("two match").contains("printers match"));
}

#[test]
fn going_back_to_a_printer_brings_back_its_resin_exactly() {
    let mut h = Harness::new();
    h.settle();
    let (printer, resin, sel) = (
        h.app.printer.clone(),
        h.app.resin.clone(),
        h.app.settings.resin_selected().clone(),
    );
    let use_from_list = |h: &mut Harness, search: &str, name: &str| {
        h.app.printer_list.open = true;
        h.settle();
        h.agent_ok(
            "set_value",
            json!({"name": "Search printers", "value": search}),
        );
        h.settle();
        h.click(&format!("Use {name}"));
        h.settle();
    };
    // To a Revo: Phrozen's resin for it, named once in the message.
    use_from_list(&mut h, "revo 16k", "Phrozen Sonic Mighty Revo 16K");
    assert_eq!(h.app.printer.name, PHROZEN_REVO_16K);
    assert_eq!(h.app.resin.printer, PHROZEN_REVO_16K);
    let said = h.app.message.clone().unwrap().0;
    assert_eq!(said.matches("Revo 16K").count(), 1, "{said}");
    // Back to the Saturn: the resin it had comes back (not Elegoo's
    // recommended one), the same profile, every value the same.
    use_from_list(&mut h, "saturn 4 ultra", "Elegoo Saturn 4 Ultra");
    assert_eq!(h.app.printer, printer);
    assert_eq!(h.app.resin, resin);
    assert_eq!(h.app.settings.resin_selected(), &sel);
    assert_eq!(h.app.settings.prefs.resin, Some(sel.clone()));
    // And to the Revo again: the resin last used with it.
    use_from_list(&mut h, "revo 16k", "Phrozen Sonic Mighty Revo 16K");
    assert_eq!(h.app.resin.printer, PHROZEN_REVO_16K);
}
