//! The print settings and the other settings windows on one layout
//! grammar: pictures of each in both looks, for a person to check
//! (`RS_UI_PICTURES`), and the one label column they share.

use eframe::egui::{self, Event, Pos2, Vec2};

use crate::ui_tests::Harness;

/// Settle a window that fades in, then take its picture by day or night.
fn picture(h: &mut Harness, look: &str, name: &str) {
    for _ in 0..30 {
        h.step(Vec::new());
    }
    h.picture(&format!("align-{look}-{name}"));
}

/// Scroll the content under `at` by `dy` points (negative: down).
fn scroll(h: &mut Harness, at: Pos2, dy: f32) {
    h.step(vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
}

/// Drag with the primary button from `from` to `to`.
fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos: if pressed { from } else { to },
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![button(true)]);
    for k in 1..=10 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * (k as f32 / 10.0),
        )]);
    }
    h.step(vec![button(false)]);
    h.step(Vec::new());
}

/// Make the window whose bottom edge is labelled so reach the screen's foot.
fn stretch(h: &mut Harness) {
    if let Some(r) = h.find("Resize window bottom edge") {
        drag(h, r.center(), Pos2::new(r.center().x, 830.0));
    }
}

/// A harness in the bright or the dark look.
fn in_look(bright: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(!bright);
    h
}

/// The print settings window, tab by tab, with every group open.
#[test]
fn settings_windows_pictures() {
    for (bright, look) in [(true, "bright"), (false, "dark")] {
        let mut h = in_look(bright);
        crate::settings_ui::open_resin_settings(&mut h.app);
        h.step(Vec::new());
        h.step(Vec::new());
        stretch(&mut h);
        picture(&mut h, look, "resin");
        h.click("Advanced");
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
        // A click while the group above it unfolds can miss.
        if !h.has("Rest after lift") {
            h.click("Waits");
        }
        h.click("Add a change by height");
        let inside = h
            .find("Print settings")
            .map_or(Pos2::new(300.0, 400.0), |r| {
                Pos2::new(r.center().x, r.top() + 200.0)
            });
        // Back to the top, then a screenful at a time.
        for _ in 0..40 {
            scroll(&mut h, inside, 400.0);
        }
        for i in 0..6 {
            picture(&mut h, look, &format!("resin-advanced-{i}"));
            for _ in 0..8 {
                scroll(&mut h, inside, -60.0);
            }
        }
        h.click("Printer settings");
        h.click("Screen mask");
        for _ in 0..40 {
            scroll(&mut h, inside, 400.0);
        }
        for i in 0..3 {
            picture(&mut h, look, &format!("printer-{i}"));
            for _ in 0..8 {
                scroll(&mut h, inside, -60.0);
            }
        }
        h.click("Image quality settings");
        picture(&mut h, look, "image");
        h.app.settings.open = false;

        h.app.keymap.open = true;
        picture(&mut h, look, "keymap");
        h.app.keymap.open = false;
        h.app.batch.open = true;
        picture(&mut h, look, "batch");
        h.app.batch.open = false;
        h.app.journal.open = true;
        picture(&mut h, look, "journal");
        h.app.journal.open = false;
        h.app.updates.open = true;
        picture(&mut h, look, "about");
        h.app.updates.open = false;
        h.app.settings.asking_reset = true;
        picture(&mut h, look, "reset");
        h.app.settings.asking_reset = false;
    }
}
