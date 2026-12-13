//! The Prepare panel reads in working order, its number fields drag
//! (sideways only, never up or down) and step with the arrow keys without
//! moving the panel, the mouse wheel over them scrolls it, the support grid
//! shows in the 3-D view and follows its spacing, and a search lays its
//! results out without overlap.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Vec2};

use crate::app::Screen;
use crate::ui_tests::Harness;

/// Press on `at`, move `by` in steps with the button held, release; where
/// `watch` was on each frame while the button was down.
fn drag_by(h: &mut Harness, at: Pos2, by: Vec2, watch: &str) -> Vec<Option<eframe::egui::Rect>> {
    drag_in(h, at, by, 12, watch)
}

/// [`drag_by`] in `steps` moves.
fn drag_in(
    h: &mut Harness,
    at: Pos2,
    by: Vec2,
    steps: u32,
    watch: &str,
) -> Vec<Option<eframe::egui::Rect>> {
    let mut seen = Vec::new();
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    seen.push(h.find(watch));
    for k in 1..=steps {
        h.step(vec![Event::PointerMoved(
            at + by * (k as f32 / steps as f32),
        )]);
        seen.push(h.find(watch));
    }
    h.step(vec![Event::PointerButton {
        pos: at + by,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
    seen
}

/// A model on the plate, selected, on the Prepare step.
fn prepared(h: &mut Harness) {
    h.add_tee();
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
}

/// The number box on the row labelled `name` (it is named by its value).
fn number_box(h: &Harness, name: &str) -> eframe::egui::Rect {
    let label = h.find(name).unwrap_or_else(|| panic!("no {name:?}"));
    h.widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| r.left() > label.right() && r.y_range().contains(label.center().y))
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no number box beside {name:?}"))
}

/// The supports' contact diameter, mm.
fn contact(h: &Harness) -> f64 {
    h.app
        .supports
        .settings
        .tip
        .as_ref()
        .expect("tip")
        .point_diameter
}

#[test]
fn dragging_a_number_changes_it_and_keeps_the_panel_still() {
    let mut h = Harness::new();
    prepared(&mut h);
    // A pen has touched the window once: egui then lets every scroll area
    // be dragged by its rows, which must not include the panel.
    h.step(vec![Event::Touch {
        device_id: egui::TouchDeviceId(7),
        id: egui::TouchId(0),
        phase: egui::TouchPhase::Cancel,
        pos: Pos2::new(5.0, 5.0),
        force: None,
    }]);
    h.reveal("Contact diameter");
    let field = number_box(&h, "Contact diameter");
    let below = h.find("Tip length").expect("next row");
    let old = contact(&h);
    // Far enough to reach its limit, whose note must not push rows down
    // while the button is held.
    let seen = drag_by(&mut h, field.center(), Vec2::new(60.0, 0.0), "Tip length");
    let new = contact(&h);
    assert!(
        new > old + 0.1,
        "a drag to the right raises it: {old} -> {new}"
    );
    assert!(
        seen.iter().all(|r| *r == Some(below)),
        "the panel stayed put under the drag: {below:?} then {seen:?}"
    );
    // Back to the left lowers it again.
    let field = number_box(&h, "Contact diameter");
    drag_by(&mut h, field.center(), Vec2::new(-30.0, 0.0), "Tip length");
    assert!(contact(&h) < new - 0.1);
    assert_eq!(
        h.find("Tip length"),
        Some(below),
        "no note once off the limit"
    );
}

/// The contact diameter after setting it to `start` (as an agent does) and
/// dragging its field `by` in `steps` moves.
fn after_drag(h: &mut Harness, start: f64, by: Vec2, steps: u32) -> f64 {
    h.agent_ok(
        "set_value",
        serde_json::json!({"name": "Contact diameter", "value": start}),
    );
    h.settle();
    assert!((contact(h) - start).abs() < 1e-9, "set to {start}");
    let field = number_box(h, "Contact diameter");
    drag_in(h, field.center(), by, steps, "Tip length");
    contact(h)
}

/// The number fields change only on a sideways drag: a hand moving up or
/// down the panel over one (as when Heavy's contact diameter went to
/// 0.01 mm) leaves it as it was.
#[test]
fn only_a_sideways_drag_changes_a_number() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.reveal("Contact diameter");
    let start = 0.5;
    for by in [
        Vec2::new(0.0, 200.0),
        Vec2::new(0.0, -200.0),
        // Mostly down, a little sideways.
        Vec2::new(40.0, 200.0),
        Vec2::new(-60.0, 120.0),
    ] {
        let got = after_drag(&mut h, start, by, 12);
        assert_eq!(got, start, "a drag of {by:?} changed it");
    }
    // Sideways it changes, and up-or-down wobble on the way neither adds
    // nor takes away. (Two moves, each past the 6 points after which a
    // press becomes a drag, so every drag starts on its first move.)
    let right = after_drag(&mut h, start, Vec2::new(16.0, 0.0), 2);
    assert!(
        right > start + 0.1,
        "a drag to the right raises it: {right}"
    );
    for wobble in [10.0, -10.0] {
        let got = after_drag(&mut h, start, Vec2::new(16.0, wobble), 2);
        assert_eq!(got, right, "up-or-down movement of {wobble} counted");
    }
    let left = after_drag(&mut h, start, Vec2::new(-16.0, 8.0), 2);
    assert!(left < start - 0.1, "a drag to the left lowers it: {left}");
}

/// The mouse wheel over a number field scrolls the panel, never the value.
#[test]
fn the_wheel_over_a_number_scrolls_the_panel() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.reveal("Contact diameter");
    let field = number_box(&h, "Contact diameter");
    let old = contact(&h);
    for dy in [-60.0, 60.0, -60.0] {
        let before = h.find("Contact diameter").expect("label");
        let at = number_box(&h, "Contact diameter").center();
        h.step(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        h.settle();
        let after = h.find("Contact diameter").expect("label");
        let moved = after.top() - before.top();
        assert!(
            moved * dy > 0.0 && moved.abs() > 10.0,
            "a wheel of {dy} scrolls the panel that way: {before:?} -> {after:?}"
        );
        assert_eq!(contact(&h), old, "the wheel changed the value");
    }
    assert_ne!(number_box(&h, "Contact diameter"), field);
}

/// Typing a value, the arrow keys (above) and an agent's set_value still
/// work; the pointer over a field is a left-right arrow, even at its
/// lowest value, and a text cursor while typing.
#[test]
fn numbers_still_type_and_show_which_way_to_drag() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.reveal("Contact diameter");
    let field = number_box(&h, "Contact diameter");
    h.step(vec![Event::PointerMoved(field.center())]);
    h.step(Vec::new());
    assert_eq!(h.cursor, egui::CursorIcon::ResizeHorizontal);
    h.picture("number-hover");

    // At its lowest egui shows a one-way arrow; ours still says both ways.
    h.agent_ok(
        "set_value",
        serde_json::json!({"name": "Contact diameter", "value": 0.0}),
    );
    h.settle();
    let lowest = contact(&h);
    assert!(lowest > 0.0 && lowest < 0.5, "kept to its lowest: {lowest}");
    h.step(vec![Event::PointerMoved(field.center())]);
    h.step(Vec::new());
    assert_eq!(
        h.cursor,
        egui::CursorIcon::ResizeHorizontal,
        "at its lowest"
    );

    // Held down and dragged up: still the left-right arrow, still the
    // same value.
    h.step(vec![Event::PointerButton {
        pos: field.center(),
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=10 {
        h.step(vec![Event::PointerMoved(
            field.center() + Vec2::new(0.0, -8.0 * k as f32),
        )]);
    }
    assert_eq!(
        h.cursor,
        egui::CursorIcon::ResizeHorizontal,
        "while dragged"
    );
    h.picture("number-drag-up");
    h.step(vec![Event::PointerButton {
        pos: field.center() + Vec2::new(0.0, -80.0),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.settle();
    assert_eq!(contact(&h), lowest);

    // Click, type, Return.
    h.click_at(field.center());
    h.step(vec![Event::PointerMoved(field.center())]);
    h.step(Vec::new());
    assert_eq!(h.cursor, egui::CursorIcon::Text, "typing");
    h.type_text("0.65");
    h.key(Modifiers::NONE, Key::Enter);
    h.settle();
    assert!((contact(&h) - 0.65).abs() < 1e-9, "typed: {}", contact(&h));
}

#[test]
fn the_panel_reads_in_working_order() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.click("Selected model");
    h.settle();
    let order = [
        "Prepare everything",
        "Objects",
        "Place and orient",
        "Hollow and drain holes",
        "Support type",
        "Automatic supports",
        "Supports by hand",
        "Bracing and plate grid",
        "Raft",
        "Check and repair",
        "Slice",
        "Next: Preview",
    ];
    let tops: Vec<f32> = order
        .iter()
        .map(|t| {
            h.find(t)
                .unwrap_or_else(|| panic!("no {t:?}; have {:?}", h.labels()))
                .top()
        })
        .collect();
    for (k, w) in tops.windows(2).enumerate() {
        assert!(
            w[0] < w[1],
            "{:?} ({}) should come before {:?} ({})",
            order[k],
            w[0],
            order[k + 1],
            w[1]
        );
    }
}

#[test]
fn arrow_keys_step_a_number_being_typed() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.reveal("Contact diameter");
    let field = number_box(&h, "Contact diameter");
    h.click_at(field.center());
    let old = contact(&h);
    h.key(Modifiers::NONE, Key::ArrowUp);
    h.key(Modifiers::NONE, Key::ArrowUp);
    let up = contact(&h);
    assert!(
        (up - old - 0.04).abs() < 1e-6,
        "two steps of 0.02 mm: {old} -> {up}"
    );
    h.key(Modifiers::NONE, Key::ArrowDown);
    assert!((contact(&h) - up + 0.02).abs() < 1e-6);
}

/// Labelled things in the panel below the search box, as (label, rect).
fn panel_widgets(h: &Harness) -> Vec<(String, eframe::egui::Rect)> {
    let search = h
        .find(crate::i18n::tr(crate::settings_search::BOX_NAME))
        .expect("search box");
    h.widgets
        .iter()
        .filter(|(_, r)| r.top() > search.bottom() && r.left() >= search.left() - 20.0)
        .filter(|(_, r)| r.width() > 0.5 && r.height() > 0.5)
        .cloned()
        .collect()
}

/// A search lays its finds out one under another: no box, title or field
/// drawn over another, nothing left over between them.
#[test]
fn search_results_do_not_overlap() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.click("Selected model");
    h.settle();
    for query in ["grid", "spacing", "brace", "repair"] {
        h.agent_ok("search_settings", serde_json::json!({ "query": query }));
        h.settle();
        h.picture(&format!("search-{query}"));
        let w = panel_widgets(&h);
        assert!(!w.is_empty(), "{query}: something found");
        // Every word painted in the panel, held by a widget or not (a
        // box left out of a search must leave nothing behind).
        let search = h
            .find(crate::i18n::tr(crate::settings_search::BOX_NAME))
            .expect("search box");
        let words: Vec<(String, eframe::egui::Rect)> = h
            .texts()
            .into_iter()
            .filter(|(t, r, clip)| {
                !t.trim().is_empty()
                    && r.top() > search.bottom()
                    && r.left() >= search.left() - 20.0
                    && clip.intersects(*r)
            })
            .map(|(t, r, clip)| (t, r.intersect(clip)))
            .collect();
        for (t, r) in &words {
            assert!(
                r.height() < 3.0 * r.width().max(8.0),
                "{query}: {t:?} squeezed into a sliver {r:?}"
            );
        }
        for (i, (a, ra)) in words.iter().enumerate() {
            for (b, rb) in &words[i + 1..] {
                let both = ra.intersect(*rb);
                assert!(
                    both.width() <= 1.0 || both.height() <= 1.0,
                    "{query}: text {a:?} {ra:?} drawn over {b:?} {rb:?}"
                );
            }
        }
        for (i, (a, ra)) in w.iter().enumerate() {
            for (b, rb) in &w[i + 1..] {
                let both = ra.intersect(*rb);
                let nested = ra.contains_rect(*rb) || rb.contains_rect(*ra);
                assert!(
                    nested || both.width() <= 0.5 || both.height() <= 0.5,
                    "{query}: {a:?} {ra:?} overlaps {b:?} {rb:?}"
                );
            }
        }
    }
    h.agent_ok("search_settings", serde_json::json!({ "query": "" }));
}

/// The share of automatic supports standing on the plate whose feet sit
/// on a `grid` mm grid, and how many stand on the plate.
fn on_grid(h: &Harness, grid: f64) -> (f64, usize) {
    // Each model's grid runs through the middle of its footprint.
    let o = h
        .app
        .scene
        .objects
        .iter()
        .find(|o| o.kind == rs_scene::ObjectKind::Model)
        .expect("a model");
    let c = o.mesh.bounds_transformed(&o.transform).center();
    let feet: Vec<[f64; 3]> = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.auto && !s.base_on_model && !s.mini && s.parent_base_id.is_none())
        .map(|s| s.base)
        .collect();
    let on = |v: f64| (v / grid - (v / grid).round()).abs() < 1e-6;
    let n = feet
        .iter()
        .filter(|b| on(b[0] - c.x) && on(b[1] - c.y))
        .count();
    (n as f64 / feet.len().max(1) as f64, feet.len())
}

/// Automatic supports stand on a grid fixed to each model; its lines show
/// on the plate while its spacing is under the pointer, and a new spacing
/// moves the supports onto the new grid at once.
#[test]
fn the_snap_grid_shows_and_its_spacing_moves_the_supports() {
    let mut h = Harness::new();
    prepared(&mut h);
    h.click("Selected model");
    h.settle();
    let (snapped, feet) = on_grid(&h, 5.0);
    assert!(feet > 0, "supports stand on the plate");
    assert!(
        snapped >= 0.25,
        "the feet stand on the 5 mm grid: {snapped}"
    );
    assert_eq!(
        crate::plate_grid::shown(&h.app),
        None,
        "no lines until asked"
    );

    h.click("Bracing and plate grid");
    h.reveal("Plate grid spacing");
    let spacing = number_box(&h, "Plate grid spacing");
    h.step(vec![Event::PointerMoved(spacing.center())]);
    h.step(Vec::new());
    assert_eq!(crate::plate_grid::shown(&h.app), Some(5.0));
    assert!(crate::plate_grid::draw_item(&mut h.app).is_some_and(|d| d.lines));

    // The checkbox itself, not the explainer card that hovering it opens
    // with the same title.
    h.reveal("Snap automatic supports to the grid");
    let snap = h
        .widgets
        .iter()
        .filter(|(l, _)| l == "Snap automatic supports to the grid")
        .map(|(_, r)| *r)
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the snap checkbox");
    h.click_at(snap.center());
    h.settle();
    assert!(!h.app.supports.auto.snap_grid);
    let (unsnapped, _) = on_grid(&h, 5.0);
    assert!(
        snapped > unsnapped + 0.2,
        "off the grid, the feet stand where they fall: {snapped} -> {unsnapped}"
    );
    h.click_at(snap.center());
    h.settle();
    let (before_8, _) = on_grid(&h, 8.0);

    h.agent_ok(
        "set_value",
        serde_json::json!({ "name": "Plate grid spacing", "value": 8.0 }),
    );
    h.settle();
    let (share, _) = on_grid(&h, 8.0);
    assert!(
        share >= 0.25 && share > before_8 + 0.1,
        "and onto the 8 mm grid: {before_8} -> {share}"
    );
}

/// "Add support grid" stands on the same plate grid, and a new spacing
/// puts it again on the new grid at once, in place of the old one.
#[test]
fn the_support_grid_follows_the_plate_grid_spacing() {
    let mut h = Harness::new();
    let tee = h.add_tee();
    h.click("1  Prepare");
    h.click("Bracing and plate grid");
    h.click("Add support grid");
    h.settle();
    let grid = |h: &Harness| -> Vec<[f64; 3]> {
        let ids = &h.app.supports.edit.grid_made[&tee];
        h.app
            .scene
            .supports
            .iter()
            .filter(|s| ids.contains(&s.id) && !s.base_on_model)
            .map(|s| s.base)
            .collect()
    };
    let on = |b: &[f64; 3], g: f64| {
        b[..2]
            .iter()
            .all(|v| (v / g - (v / g).round()).abs() < 1e-6)
    };
    let first = grid(&h);
    assert!(!first.is_empty(), "a grid under the tee's slab");
    assert!(first.iter().all(|b| on(b, 5.0)), "{first:?}");
    let all = h.app.scene.supports.len();
    let made = h.app.supports.edit.grid_made[&tee].len();

    h.agent_ok(
        "set_value",
        serde_json::json!({ "name": "Plate grid spacing", "value": 2.5 }),
    );
    h.settle();
    let second = grid(&h);
    assert!(
        second.len() > 2 * first.len(),
        "{} then {}",
        first.len(),
        second.len()
    );
    assert!(second.iter().all(|b| on(b, 2.5)), "{second:?}");
    assert_eq!(
        h.app.scene.supports.len() + made,
        all + h.app.supports.edit.grid_made[&tee].len(),
        "the old grid went, the new one came"
    );
}
