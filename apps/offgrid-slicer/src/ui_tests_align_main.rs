//! The Prepare panel, the Export panel's checks and layers, the Objects
//! list, the plates strip, the status bar and the shape and library
//! windows, laid out by the theme's grammar: pictures in both looks for
//! a person to check (`RS_UI_PICTURES`), and the rules the layout keeps.

use crate::ui_tests::Harness;

/// The app in the bright look (`true`) or the dark one.
fn in_look(bright: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(!bright);
    h
}

/// Frames enough for windows and pop-ups to finish fading in.
fn calm(h: &mut Harness) {
    for _ in 0..12 {
        h.step(Vec::new());
    }
    h.settle();
}

/// Every panel and window this area lays out, in both looks.
#[test]
fn align_main_pictures() {
    for (bright, look) in [(true, "bright"), (false, "dark")] {
        let mut h = in_look(bright);
        h.add_tee();
        // No waiting: the Objects list and the plates strip show in full
        // from their first frame.
        h.settle();
        h.picture(&format!("{look}-prepare-object"));
        h.click("Orientation");
        h.click("Hollow and drain holes");
        h.reveal("Hollow and drain holes");
        calm(&mut h);
        h.picture(&format!("{look}-prepare-hollow"));
        h.reveal("Solid size");
        calm(&mut h);
        h.picture(&format!("{look}-prepare-holes"));
        h.click("Repair");
        h.click("Cut and split");
        h.click("Add alignment pegs");
        h.reveal("Pegs on the second part");
        calm(&mut h);
        h.picture(&format!("{look}-prepare-tools"));
        h.app.clear_selection();
        h.app.selected = None;
        calm(&mut h);
        h.picture(&format!("{look}-prepare-plate"));
        crate::plates::add(&mut h.app);
        crate::plates::switch(&mut h.app, 0);
        calm(&mut h);
        h.picture(&format!("{look}-plates"));
        h.app.message = Some(("Sliced 260 layers in 0.03 s".into(), false));
        h.click("2  Preview");
        calm(&mut h);
        h.picture(&format!("{look}-export"));
        h.app.layer = 30;
        calm(&mut h);
        h.picture(&format!("{look}-export-layer"));
        crate::add_shape::start_add(&mut h.app);
        calm(&mut h);
        h.picture(&format!("{look}-add-shape"));
        h.app.add_shape.open = false;
        h.app.library.open = true;
        calm(&mut h);
        h.picture(&format!("{look}-library"));
        h.app.library.open = false;
        // A model off the plate: the checks before printing.
        let far = h.add_block([10.0, 10.0, 3.0]);
        if let Some(p) = h.app.placements.get_mut(&far) {
            p.pos[0] = 400.0;
        }
        h.app.apply_placement(far);
        h.app.changed();
        calm(&mut h);
        h.picture(&format!("{look}-export-checks"));
    }
}
