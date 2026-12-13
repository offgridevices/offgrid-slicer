//! The right panel keeps its width: opening any fold in it, on either
//! step, by day or by night, never widens it. Rows too wide for it wrap.
//! And it draws no box, card or fold with nothing in it.

use std::collections::HashSet;

use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

/// Where the right panel starts (the 3-D view's right edge).
fn panel_left(h: &Harness) -> f32 {
    h.app.view_rect.expect("3-D view drawn").right()
}

/// Open every fold shut in the right panel, one at a time, folds inside
/// opened folds too; after each, the panel is as wide as at first, and
/// every control in it ends by the rows' right edge (the search box's).
/// Returns the folds opened.
fn open_every_fold(h: &mut Harness, what: &str) -> Vec<String> {
    let left = panel_left(h);
    let mut opened = Vec::new();
    let mut tried = HashSet::new();
    loop {
        let next = h.app.agent.lock().tree.controls().into_iter().find(|c| {
            c.expanded == Some(false)
                && c.role != eframe::egui::accesskit::Role::ComboBox
                && c.rect[0] >= left
                && !tried.contains(&c.id)
        });
        let Some(c) = next else { break };
        tried.insert(c.id);
        h.agent_ok("click", json!({"id": c.id}));
        h.settle();
        let now = panel_left(h);
        assert!(
            (now - left).abs() < 0.5,
            "{what}: opening {:?} moved the panel's edge from {left} to {now}",
            c.name
        );
        opened.push(c.name);
        assert!(opened.len() < 200, "{what}: folds keep coming: {opened:?}");
    }
    let all = h.app.agent.lock().tree.controls();
    let edge = all
        .iter()
        .find(|c| c.name == "Search settings")
        .map_or(f32::INFINITY, |c| c.rect[2]);
    let past: Vec<_> = all
        .iter()
        .filter(|c| c.rect[0] >= left && c.rect[2] > edge + 0.5)
        .map(|c| &c.name)
        .collect();
    assert!(past.is_empty(), "{what}: past the rows' edge: {past:?}");
    opened
}

#[test]
fn opening_any_fold_keeps_the_panel_width() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_tee();
        h.click("1  Prepare");
        // Supports, so the folds about them have something to show.
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        assert!(!h.app.scene.supports.is_empty());
        let opened = open_every_fold(&mut h, "Prepare");
        for name in [
            "Arrange",
            "More automatic settings",
            "Paint supports",
            "Style and tag of each part",
            "Bracing and plate grid",
        ] {
            assert!(opened.iter().any(|n| n == name), "{name}: {opened:?}");
        }
        // The bracing presets wrap, all four still there to pick.
        for name in ["Default", "Strong", "Tall model", "Small model"] {
            assert!(h.find(name).is_some(), "{name}: {:?}", h.labels());
        }
        h.agent_ok("scroll", json!({"name": "Small model"}));
        h.settle();
        h.picture(if dark {
            "panel-width-bracing-dark"
        } else {
            "panel-width-bracing-light"
        });
        h.click("2  Preview");
        h.settle();
        assert_eq!(h.app.screen, Screen::Preview);
        open_every_fold(&mut h, "Preview");
    }
}

/// The boxes and cards (rounded, at least a third of the panel wide) the
/// right panel drew with no words in them: the empty frames that should
/// not be there. A slider's or progress bar's track is no box, so
/// nothing as thin as a slider's rail counts.
fn empty_boxes(h: &Harness) -> Vec<eframe::egui::Rect> {
    let left = panel_left(h);
    let wide = 120.0;
    let rail = h.ctx.global_style().spacing.slider_rail_height;
    let words: Vec<_> = h.texts().into_iter().map(|(_, r, _)| r.center()).collect();
    h.rounded_rects()
        .into_iter()
        .filter(|(r, clip)| {
            r.left() >= left
                && r.width() >= wide
                && r.height() > rail
                && r.intersect(*clip).height() >= r.height() - 0.5
                && !words.iter().any(|w| r.contains(*w))
        })
        .map(|(r, _)| r)
        .collect()
}

#[test]
fn no_box_is_drawn_with_nothing_in_it() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.settle();
        // The empty plate, on each step.
        for step in ["1  Prepare", "2  Preview"] {
            h.click(step);
            h.settle();
            let empty = empty_boxes(&h);
            assert!(empty.is_empty(), "empty plate, {step}: {empty:?}");
            if step == "1  Prepare" {
                h.picture(if dark {
                    "empty-plate-panel-dark"
                } else {
                    "empty-plate-panel-light"
                });
            }
        }
        // A model with supports, every fold open, on each step.
        h.add_tee();
        h.click("1  Prepare");
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        for step in ["1  Prepare", "2  Preview"] {
            h.click(step);
            h.settle();
            open_every_fold(&mut h, step);
            // Every part of the panel in turn, top to bottom.
            let names: Vec<_> = h
                .app
                .agent
                .lock()
                .tree
                .controls()
                .into_iter()
                .filter(|c| c.rect[0] >= panel_left(&h))
                .map(|c| c.name)
                .collect();
            for name in names.iter().step_by(6) {
                let _ = h.agent("scroll", json!({"name": name}));
                h.settle();
                let empty = empty_boxes(&h);
                assert!(empty.is_empty(), "{step}, at {name:?}: {empty:?}");
            }
        }
    }
}
