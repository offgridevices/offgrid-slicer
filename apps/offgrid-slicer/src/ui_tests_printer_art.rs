//! Our own printer drawings: every printer in the list has a picture,
//! each printer with a maker's photo also has its own drawing (what builds
//! without the photos show), and the drawings show in the printer list and
//! on the printer card, by mouse and through the agent tools.

use eframe::egui;
use serde_json::json;

use crate::printer_art::{self, DRAWINGS, GENERIC};
use crate::printer_list::{PHOTOS, all};
use crate::ui_tests::Harness;

/// The printer drawings the last frame painted, by drawing.
fn drawings_shown(h: &Harness) -> Vec<String> {
    h.painted_textures()
        .into_iter()
        .filter_map(|(n, _)| {
            let key = n.strip_prefix("printer_drawing_")?;
            Some(key.split('@').next()?.to_owned())
        })
        .collect()
}

#[test]
fn every_printer_in_the_list_resolves_to_a_drawing() {
    let h = Harness::new();
    let list = all(&h.app);
    assert!(list.len() > 10, "{}", list.len());
    for e in &list {
        // Its own drawing or the generic one: never nothing.
        let d = printer_art::of(&e.code);
        assert!(
            d.key == GENERIC.key || d.codes.contains(&e.code.as_str()),
            "{}: {}",
            e.name(),
            d.key
        );
    }
    // Every printer the app has the maker's photo of has a drawing of its
    // own, so a build without the photos loses no printer's likeness.
    for (code, _) in PHOTOS {
        let d = printer_art::of(code);
        assert!(
            !std::ptr::eq(d, &GENERIC),
            "{code} has only the generic drawing"
        );
    }
    // And every drawing shows a printer in the list.
    for d in DRAWINGS {
        assert!(
            list.iter().any(|e| d.codes.contains(&e.code.as_str())),
            "{} shows no printer in the list",
            d.key
        );
    }
}

#[test]
fn every_drawing_in_dark_and_light() {
    for dark in [false, true] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            return;
        }
        h.mac_dark(dark);
        let name = format!("printer-drawings-{}", if dark { "dark" } else { "light" });
        h.picture_of(&name, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                for size in [220.0, 72.0, 52.0] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for d in DRAWINGS.iter().chain([&GENERIC]) {
                            let (rect, _) = ui
                                .allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
                            let code = d.codes.first().copied().unwrap_or("none");
                            printer_art::paint(ui, rect, code);
                        }
                    });
                }
            });
        });
        let shown = drawings_shown(&h);
        for d in DRAWINGS.iter().chain([&GENERIC]) {
            assert_eq!(
                shown.iter().filter(|k| *k == d.key).count(),
                3,
                "{}: {shown:?}",
                d.key
            );
        }
        // Drawn at the size asked for, from the sharp enough picture: 220
        // points at one pixel a point is the 1x picture.
        let big = h
            .painted_textures()
            .into_iter()
            .find(|(n, _)| n == "printer_drawing_saturn-4-ultra@1x")
            .expect("the Saturn 4 Ultra at 1x");
        assert_eq!(big.1.size(), egui::vec2(220.0, 220.0));
    }
}

#[test]
fn the_list_and_the_card_show_our_drawing_without_a_photo() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        let look = if dark { "dark" } else { "light" };
        // The list: the Saturn 4 Ultra 16K, which has no photo, shows our
        // drawing of the Saturn 4 Ultra; the Saturn 4 our generic one.
        h.app.printer_list.open = true;
        h.app.printer_list.query = "saturn 4".into();
        h.settle();
        assert!(h.has("Elegoo Saturn 4 Ultra 16K"), "{:?}", h.labels());
        let shown = drawings_shown(&h);
        assert!(shown.contains(&"saturn-4-ultra".to_owned()), "{shown:?}");
        assert!(shown.contains(&"generic".to_owned()), "{shown:?}");
        h.picture(&format!("printer-drawings-list-{look}"));

        // Chosen by an agent, the card shows the drawing too.
        h.app.printer_list.open = false;
        h.agent_ok(
            "choose_printer",
            json!({"name": "Elegoo Saturn 4 Ultra 16K"}),
        );
        h.settle();
        assert_eq!(h.app.printer.name, "Elegoo Saturn 4 Ultra 16K");
        let card: Vec<_> = h
            .painted_textures()
            .into_iter()
            .filter(|(n, _)| n.starts_with("printer_drawing_saturn-4-ultra"))
            .collect();
        assert_eq!(card.len(), 1, "{card:?}");
        assert_eq!(card[0].1.size(), egui::vec2(52.0, 52.0));
        h.picture(&format!("printer-drawings-card-{look}"));
    }
}

#[test]
fn the_list_shows_our_drawing_by_mouse_too() {
    let mut h = Harness::new();
    h.settle();
    // Open the list from the printer card and search, as a person does.
    h.click("Printer and resin details");
    h.click("Printer list…");
    assert!(h.app.printer_list.open);
    h.click("Search printers");
    h.type_text("ultra 16k");
    h.settle();
    assert!(h.has("Elegoo Saturn 4 Ultra 16K"), "{:?}", h.labels());
    assert!(drawings_shown(&h).contains(&"saturn-4-ultra".to_owned()));
}

#[test]
fn agents_hear_which_drawing_a_printer_shows() {
    let mut h = Harness::new();
    h.settle();
    let found = h.agent_ok("find_printers", json!({"query": "saturn 4"}));
    let picture = |name: &str| {
        found["printers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("{name} not found: {found}"))["picture"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        picture("Elegoo Saturn 4 Ultra 16K"),
        "Our drawing of the Elegoo Saturn 4 Ultra (no photo)"
    );
    assert_eq!(
        picture("Elegoo Saturn 4"),
        "Our drawing of a resin printer (no photo or drawing of this model)"
    );
}
