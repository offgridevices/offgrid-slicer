//! The Supports panel and the printer screen on the layout grammar
//! (`theme.rs`): pictures of every part of them by day and by night, for
//! a person to check (`RS_UI_PICTURES`), and the grammar's rules where a
//! test can see them.

use eframe::egui::{self, Event, Pos2, Vec2};

use crate::app::Screen;
use crate::ui_kit::tokens::size;
use crate::ui_tests::Harness;

/// Where the side panel is, to scroll it.
const PANEL: Pos2 = Pos2::new(1260.0, 450.0);

fn look(h: &mut Harness, bright: bool) {
    h.mac_dark(!bright);
}

/// Scroll the panel under the pointer down by `dy` points.
fn scroll(h: &mut Harness, at: Pos2, dy: f32) {
    h.step(vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    for _ in 0..40 {
        h.step(Vec::new());
    }
}

/// Pictures of a scrolling panel from its top to its end.
fn pictures_down(h: &mut Harness, at: Pos2, name: &str) {
    scroll(h, at, -20_000.0);
    let mut last = Vec::new();
    for k in 0..12 {
        let now: Vec<String> = h.labels().iter().map(|s| s.to_string()).collect();
        if now == last {
            break;
        }
        h.picture(&format!("{name}-{k}"));
        last = now;
        scroll(h, at, 700.0);
    }
}

/// Every part of the Supports panel opened, with a model and supports.
fn supports_open(h: &mut Harness) {
    h.add_tee();
    h.click("1  Prepare");
    h.settle();
    let a = &mut h.app.supports.auto;
    a.by_load = true;
    a.secondary = true;
    a.steadying = true;
    for fold in [
        "More automatic settings",
        "Tags",
        "Show and select",
        "Bracing and plate grid",
        "Paint supports",
        "Islands",
    ] {
        h.click(fold);
    }
    h.settle();
}

#[test]
fn supports_panel_pictures() {
    for bright in [true, false] {
        let mut h = Harness::new();
        look(&mut h, bright);
        supports_open(&mut h);
        let name = if bright { "bright" } else { "dark" };
        pictures_down(&mut h, PANEL, &format!("{name}-supports"));
        h.app.tool = crate::app::Tool::AddSupport;
        h.app.supports.edit.draw = true;
        h.click("Style and tag of each part");
        h.settle();
        pictures_down(&mut h, PANEL, &format!("{name}-supports-add"));
    }
}

#[test]
fn printer_screen_pictures() {
    for bright in [true, false] {
        let mut h = Harness::new();
        look(&mut h, bright);
        crate::ui_tests_printer::stand_in(
            &mut h,
            serde_json::json!({
                "CurrentStatus": [1], "TempOfUVLED": 31.4,
                "PrintInfo": { "Status": 6, "CurrentLayer": 120, "TotalLayer": 420,
                               "CurrentTicks": 1_000_000, "TotalTicks": 4_000_000,
                               "Filename": "cube.goo", "ErrorNumber": 0 }
            }),
        );
        h.app.screen = Screen::Printer;
        h.settle();
        let name = if bright { "bright" } else { "dark" };
        pictures_down(&mut h, PANEL, &format!("{name}-printer"));
    }
}

/// The Support type choice is one control across the panel, its three
/// choices equally wide, and the preset row's Save ends where it does.
#[test]
fn support_type_and_presets_line_up() {
    let mut h = Harness::new();
    h.add_tee();
    h.click("1  Prepare");
    h.settle();
    let [light, medium, heavy] = ["Light", "Medium", "Heavy"].map(|l| {
        h.find_near(l, "Support type")
            .unwrap_or_else(|| panic!("no {l:?}: {:?}", h.labels()))
    });
    assert!((light.width() - heavy.width()).abs() < 1.0);
    assert!((medium.width() - heavy.width()).abs() < 1.0);
    // The Support preset box above ends where the type buttons' track
    // ends (the buttons sit its pad in from it): its list (right of the
    // "Preset" label) and its actions menu.
    let track_right = heavy.right() + size::TRACK_PAD;
    let row = h.find("Preset").expect("the Preset row");
    let list = h
        .widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| (r.center().y - row.center().y).abs() < 12.0 && r.left() > row.right())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the Preset list");
    let actions = h.find("Preset actions").expect("Preset actions");
    for r in [list, actions] {
        assert!((r.right() - track_right).abs() < 1.0, "{r:?} {heavy:?}");
    }
    // Every choice still chooses.
    h.click_near("Heavy", "Support type");
    assert_eq!(h.app.supports.preset, rs_supports::SupportPreset::Heavy);
}
