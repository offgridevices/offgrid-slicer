//! No printer photos are built into the app: every printer shows our
//! drawing, in the list, on the card and to agents.

use serde_json::json;

use rs_core::profiles::PHROZEN_REVO_16K_MAX;

use crate::printer_list::PHOTOS;
use crate::ui_tests::Harness;

/// Printer photos the last frame painted.
fn photos_shown(h: &Harness) -> Vec<String> {
    h.painted_textures()
        .into_iter()
        .filter_map(|(n, _)| n.strip_prefix("printer_photo_").map(str::to_owned))
        .collect()
}

#[test]
fn a_public_build_has_no_makers_photos_and_shows_our_drawings() {
    assert!(PHOTOS.is_empty(), "{} photos built in", PHOTOS.len());
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.settle();
        // The card: the default Saturn 4 Ultra, drawn.
        assert_eq!(photos_shown(&h), Vec::<String>::new());

        // The list: the printers that have a photo in the owner's copy.
        h.app.printer_list.open = true;
        for query in ["phrozen", "saturn 4"] {
            h.app.printer_list.query = query.into();
            h.settle();
            assert!(h.has("Elegoo Saturn 4 Ultra") || query == "phrozen");
            assert_eq!(photos_shown(&h), Vec::<String>::new(), "{query}");
        }
        h.picture(if dark {
            "public-build-printers-dark"
        } else {
            "public-build-printers-light"
        });

        // Chosen by an agent, the card still shows our drawing.
        h.app.printer_list.open = false;
        h.agent_ok("choose_printer", json!({"name": PHROZEN_REVO_16K_MAX}));
        h.settle();
        assert_eq!(h.app.printer.name, PHROZEN_REVO_16K_MAX);
        assert_eq!(photos_shown(&h), Vec::<String>::new());
    }
}

#[test]
fn agents_hear_every_printer_is_our_drawing_in_a_public_build() {
    let mut h = Harness::new();
    h.settle();
    let found = h.agent_ok("find_printers", json!({"query": "saturn 4"}));
    let printers = found["printers"].as_array().unwrap();
    assert!(!printers.is_empty(), "{found}");
    // Each its own drawing (the Saturn 4 Ultra has one), never a photo.
    for p in printers {
        let picture = p["picture"].as_str().unwrap_or_default();
        assert!(
            picture.starts_with("Our drawing of ") && picture.contains("(no photo"),
            "{p}"
        );
    }
    assert!(
        printers
            .iter()
            .any(|p| p["picture"] == "Our drawing of the Elegoo Saturn 4 Ultra (no photo)"),
        "{found}"
    );
}
