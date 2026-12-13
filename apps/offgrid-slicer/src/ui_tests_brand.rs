//! The brand look: pictures of the main screens in both looks, for a
//! person to check (`RS_UI_PICTURES`), and the look's own rules.

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// The three steps and the printer settings, by day and by night, with
/// a model on the plate and supports on it.
#[test]
fn brand_screens_pictures() {
    for (look, name) in [(false, "dark"), (true, "bright")] {
        let mut h = Harness::new();
        h.mac_dark(!look);
        h.picture(&format!("{name}-0-start"));
        h.add_tee();
        h.app.selected = None;
        h.settle();
        h.picture(&format!("{name}-1-prepare"));
        h.click("1  Prepare");
        h.settle();
        h.picture(&format!("{name}-2-supports"));
        h.click("2  Preview");
        h.settle();
        h.picture(&format!("{name}-3-export"));
        h.click("3D Printer");
        h.settle();
        h.picture(&format!("{name}-4-printer"));
        h.click("1  Prepare");
        h.app.settings.open = true;
        h.settle();
        h.click("Printer settings");
        h.settle();
        h.picture(&format!("{name}-5-printer-settings"));
    }
}

/// The window follows the Mac's light or dark mode, live when the Mac
/// switches, every time it switches; without word from the Mac (as at
/// first here) it is light, the brand's daytime look. The harness's
/// window, like a Mac's, stops hearing the Mac once the app pins it
/// light or dark, so a pinned window fails this.
#[test]
fn window_colours_follow_the_mac() {
    let mut h = Harness::new();
    assert!(!h.ctx.global_style().visuals.dark_mode);
    for dark in [true, false, true, false] {
        h.mac_dark(dark);
        assert_eq!(h.ctx.global_style().visuals.dark_mode, dark);
        assert_eq!(color::light(), !dark);
    }
    assert!(!h.window_pinned());
}
