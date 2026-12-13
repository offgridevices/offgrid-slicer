//! The title bar's row: the macOS window buttons, the sidebar button, the
//! app's name, the tabs and the + share one middle line, the pills as far from the window's
//! top as from the panels under them, and the items evenly spaced.

use crate::app::WINDOW_BUTTONS_MIDDLE;
use crate::ui_tests::Harness;
use eframe::egui::Rect;

/// Where the macOS window buttons end on the right (points from the
/// window's left; measured on macOS 26 and 27).
const WINDOW_BUTTONS_END: f32 = 70.0;

fn widget(h: &Harness, name: &str) -> Rect {
    h.widgets
        .iter()
        .find(|(w, r)| w == name && r.top() < 40.0)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("no {name:?} in the title bar"))
}

fn text(h: &Harness, words: &str) -> Rect {
    h.texts()
        .into_iter()
        .find(|(t, r, _)| t == words && r.top() < 40.0)
        .map(|(_, r, _)| r)
        .unwrap_or_else(|| panic!("no {words:?} drawn in the title bar"))
}

fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 1.0, "{what}: {a} and {b}");
}

/// With one tab and with two: every item of the bar is centred on the
/// window buttons' middle line; the pills have as much room above them as
/// under them, down to the 3-D view and the side panel; the sidebar button
/// stands as far from the window buttons as from the app's name, the name
/// as far from the sidebar button as from the first tab, and the pills are
/// evenly spaced.
#[test]
fn title_bar_items_share_one_middle_line() {
    let mut h = Harness::new();
    for tabs in [1, 2] {
        if tabs == 2 {
            crate::tabs::new_tab(&mut h.app);
        }
        h.settle();
        let button = widget(&h, "Close sidebar");
        let name = widget(&h, "OffGrid Slicer");
        let mut pills = vec![name];
        pills.extend((1..=tabs).map(|i| widget(&h, &format!("Project {i}"))));
        pills.push(widget(&h, "New tab"));
        let mut middles: Vec<(String, f32)> = pills
            .iter()
            .map(|p| ("pill".to_owned(), p.center().y))
            .collect();
        middles.push(("sidebar button".to_owned(), button.center().y));
        middles.push((
            format!("Close Project {tabs}"),
            widget(&h, &format!("Close Project {tabs}")).center().y,
        ));
        for words in ["OFFGRID SLICER", "Project 1"] {
            middles.push((words.to_owned(), text(&h, words).center().y));
        }
        for (what, y) in middles {
            near(
                y,
                WINDOW_BUTTONS_MIDDLE,
                &format!("{tabs} tabs: {what}'s middle"),
            );
        }
        // As much room above the pills as under them.
        let view = h.app.view_rect.expect("the 3-D view");
        let pill = pills[1];
        near(
            pill.top(),
            view.top() - pill.bottom(),
            "room above and under the tabs",
        );
        let panel = widget(&h, "Printer and resin details");
        assert!(
            panel.top() >= view.top(),
            "side panel {panel:?} over the bar"
        );
        // Evenly spaced: the sidebar button to the name and pill to pill,
        // the sidebar button to the app's name as its name to the first
        // tab, and (on a Mac) the window buttons to the sidebar button.
        near(
            name.left() - button.right(),
            pills[1].left() - pills[0].right(),
            "sidebar button to the name",
        );
        for pair in pills.windows(2) {
            near(
                pair[1].left() - pair[0].right(),
                pills[1].left() - pills[0].right(),
                "gap",
            );
        }
        let words = text(&h, "OFFGRID SLICER");
        near(
            words.left() - button.right(),
            pills[1].left() - words.right(),
            "sidebar button to the name, the name to the first tab",
        );
        if cfg!(target_os = "macos") {
            near(
                button.left() - WINDOW_BUTTONS_END,
                pills[1].left() - pills[0].right(),
                "window buttons to the sidebar button",
            );
        }
        h.picture(&format!("title-bar-{tabs}-tabs"));
    }
}
