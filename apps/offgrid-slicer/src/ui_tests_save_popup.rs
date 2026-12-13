//! The cards in the 3-D view's lower left corner, the save reminder and
//! the model-file notice: stacked there, as the problems card is in its
//! lower right, clear of everything else over the view. Also the problems
//! card and the plate strip, clear of the summary and the ruler.

use eframe::egui;
use serde_json::json;

use crate::layout;
use crate::ui_tests::Harness;

const TEXT: &str = "These plates have never been saved as a project. Save them to keep them.";

const WIDE: egui::Vec2 = egui::vec2(1440.0, 900.0);

fn narrow() -> egui::Vec2 {
    egui::Vec2::from(layout::MIN_WINDOW)
}

fn frames(h: &mut Harness, n: usize) {
    for _ in 0..n {
        h.step(Vec::new());
    }
}

fn save_card(h: &Harness) -> Option<egui::Rect> {
    h.app.left_cards.rect(crate::settings_ui::save_card_id())
}

fn file_card(h: &Harness) -> Option<egui::Rect> {
    h.app.left_cards.rect(crate::watch::card_id())
}

/// Models left unsaved long enough for the reminder, an error on the
/// problems card, the plate strip and the summary all showing, in a window
/// `size` points large.
fn crowded(size: egui::Vec2) -> Harness {
    crowded_with(size, true)
}

/// As [`crowded`], with or without the save reminder.
fn crowded_with(size: egui::Vec2, reminder: bool) -> Harness {
    let mut h = Harness::new();
    h.screen = size;
    h.add_block([10.0, 10.0, 10.0]);
    h.app.scene_info = true;
    h.app.message = Some((
        "Could not export: the USB drive was removed while writing cube.goo. Put it back and \
         export again."
            .into(),
        true,
    ));
    if reminder {
        h.app.settings.unsaved_since =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60 * 60));
    }
    h.settle();
    // The cards and the strip find their places from each other's last
    // frame.
    frames(&mut h, 10);
    h
}

/// Open a model from a file in `dir` and save that file again, so the
/// "Model file changed" notice shows.
fn change_a_model_file(h: &mut Harness, dir: &std::path::Path) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("part.stl");
    let write = |size: f64| {
        let m = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(size, size, size));
        let mut bytes = Vec::new();
        rs_mesh::io::stl::write_stl_binary(&m, &mut bytes).unwrap();
        std::fs::write(&path, bytes).unwrap();
    };
    write(5.0);
    let ctx = h.ctx.clone();
    h.app.import_models(&ctx, vec![path.clone()]);
    h.settle();
    write(8.0);
    h.app.watch.look(|_| true, true);
    assert_eq!(h.app.watch.changed.len(), 1);
    frames(h, 10);
    assert!(h.has("Model file changed"), "{:?}", h.labels());
}

/// Right of the left sidebar, above the footer, and over nothing: not
/// the problems card, the plate strip or the summary, in a large window
/// and the smallest one the layout is made for.
#[test]
fn the_save_reminder_floats_in_the_lower_left_over_nothing() {
    for (name, size) in [("wide", WIDE), ("narrow", narrow())] {
        let mut h = crowded(size);
        assert!(h.has(TEXT), "{name}: {:?}", h.labels());
        let view = h.app.view_rect.expect("3-D view");
        let card = save_card(&h).expect("save card shown");
        h.picture(&format!("save-reminder-{name}"));

        // Right of the sidebar, which ends where the view starts (the
        // smallest window keeps it out of the view's way).
        let side = if size.x >= crate::sidebar::DOCK_FROM {
            layout::SIDEBAR_MIN
        } else {
            0.0
        };
        assert!(view.left() >= side - 0.5, "{name}: {view:?}");
        assert!(
            (card.left() - (view.left() + layout::CARD_MARGIN)).abs() < 1.0,
            "{name}: {card:?} in {view:?}"
        );
        // Above the footer, which starts where the view ends, and inside
        // the view.
        assert!(
            card.bottom() <= view.bottom() - layout::CARD_MARGIN + 0.5,
            "{name}: {card:?} in {view:?}"
        );
        assert!(view.contains_rect(card), "{name}: {card:?} in {view:?}");

        // Over nothing else in the view's lower corners.
        let problems = h.app.problems.rect.expect("problems card");
        let strip = h.app.strip_rect.expect("plate strip");
        let info = h.app.info_rect.expect("summary");
        for (what, other) in [("problems", problems), ("plates", strip), ("summary", info)] {
            assert!(
                !card.intersects(other),
                "{name}: save card {card:?} over the {what} {other:?}"
            );
        }
        // The strip still keeps clear of the problems card where there is
        // room (the wide window).
        if name == "wide" {
            assert!(!strip.intersects(problems), "{strip:?} {problems:?}");
            // Just above the summary, its lowest place clear of it.
            assert!(
                (card.bottom() - (info.top() - layout::CARD_MARGIN)).abs() < 1.0,
                "{name}: just above the summary {info:?}: {card:?}"
            );
        }

        // Its buttons are named controls, inside it, for people and
        // agents alike.
        for button in ["Save project…", "Save lite project…", "Not now"] {
            let r = h.find(button).unwrap_or_else(|| panic!("{button}"));
            assert!(card.contains_rect(r), "{name}: {button} {r:?} in {card:?}");
        }
        h.agent_ok("click", json!({"name": "Not now"}));
        h.settle();
        assert!(!h.has(TEXT), "{name}: closed");
        assert_eq!(save_card(&h), None);
    }
}

/// Agents find its buttons in a window named as its title, as when it was
/// a window with a title bar. Without the summary under it (as the app
/// starts), it sits at the very bottom of the view, or just above the
/// plate strip where that is under it.
#[test]
fn agents_find_the_save_reminder_as_a_window() {
    let mut h = crowded(WIDE);
    h.app.scene_info = false;
    frames(&mut h, 10);
    let view = h.app.view_rect.expect("3-D view");
    let card = save_card(&h).expect("save card shown");
    h.picture("save-reminder");
    let strip = h.app.strip_rect.expect("plate strip");
    let lowest = layout::above(view.bottom() - layout::CARD_MARGIN, card.x_range(), [strip]);
    assert!(
        (card.bottom() - lowest).abs() < 1.0,
        "{card:?} in {view:?}, plate strip {strip:?}"
    );
    assert!(!card.intersects(strip), "{card:?} {strip:?}");
    h.agent_ok(
        "click",
        json!({"name": "Not now", "window": "Not saved yet"}),
    );
    h.settle();
    assert!(!h.has(TEXT));
}

/// The smallest window, the problems card open on six errors, the ruler and
/// the summary on: the reminder keeps clear of the view cube and the
/// problems card scrolls below it; nothing covers anything else.
#[test]
fn the_save_reminder_stays_in_the_view_over_a_long_problems_list() {
    let mut h = crowded(narrow());
    h.app.actual_size = true;
    for i in 0..5 {
        h.app.message = Some((
            format!("Could not open part{i}.stl: the file is empty"),
            true,
        ));
        frames(&mut h, 3);
    }
    let more = h.app.problems.items().len() - 3;
    assert_eq!(more, 3, "{:?}", h.labels());
    h.click(&format!("{more} more"));
    frames(&mut h, 10);
    h.picture("save-reminder-crowded");
    let view = h.app.view_rect.expect("3-D view");
    let card = save_card(&h).expect("save card shown");
    let problems = h.app.problems.rect.expect("problems card");
    let ruler = h.app.ruler_rect.expect("ruler");
    let info = h.app.info_rect.expect("summary");
    assert!(view.contains_rect(card), "{card:?} in {view:?}");
    let cube = crate::view_tools::cube_area(view);
    assert!(!card.intersects(cube), "{card:?} over the cube {cube:?}");
    for (what, other) in [("problems", problems), ("ruler", ruler), ("summary", info)] {
        assert!(
            !card.intersects(other),
            "save card {card:?} over the {what} {other:?}"
        );
    }
    assert!(
        !problems.intersects(ruler),
        "{problems:?} over the ruler {ruler:?}"
    );
}

/// On a sliced plate in Preview, with a model file changed as well: the
/// notice in the corner and the reminder stacked above it, both clear of
/// each other, the layer bar and its buttons, the plate strip, the summary,
/// the problems card and the view cube, in a large window and a small
/// laptop's. In the smallest window there is no room for both cards and
/// the problems card under the cube: they rise beside it and over it,
/// still clear of everything else. Agents answer the notice in its own
/// window.
#[test]
fn both_notices_stack_clear_of_everything_in_preview() {
    let sizes = [
        ("wide", WIDE, true),
        ("laptop", egui::vec2(1024.0, 640.0), true),
        ("narrow", narrow(), false),
    ];
    for (name, size, clear_of_cube) in sizes {
        let dir = std::env::temp_dir().join(format!("rs-left-cards-{name}-{}", std::process::id()));
        let mut h = crowded(size);
        change_a_model_file(&mut h, &dir);
        h.click("2  Preview");
        h.settle();
        frames(&mut h, 10);
        assert!(
            crate::layer_bar::shown(&h.app),
            "{name}: layer bar on Preview"
        );
        h.picture(&format!("left-cards-preview-{name}"));

        let view = h.app.view_rect.expect("3-D view");
        let save = save_card(&h).expect("save card shown");
        let file = file_card(&h).expect("file notice shown");
        let problems = h.app.problems.rect.expect("problems card");
        let strip = h.app.strip_rect.expect("plate strip");
        let info = h.app.info_rect.expect("summary");
        // The bar and its playback buttons, as agents see them.
        let bar = h.find(crate::layer_bar::NAME).expect("layer bar");
        let play = h.find("Play").expect("Play");
        let speed = h.find("Speed 1×").expect("Speed");
        let reset = h.find_near("Reset", "Play").expect("Reset");
        let cube = crate::view_tools::cube_area(view);

        // The notice in the corner, the reminder right above it.
        assert!(
            save.bottom() <= file.top() - layout::CARD_MARGIN + 0.5,
            "{name}: {save:?} {file:?}"
        );
        assert!(
            (save.left() - file.left()).abs() < 1.0,
            "{name}: one column"
        );
        for card in [save, file] {
            assert!(view.contains_rect(card), "{name}: {card:?} in {view:?}");
            if clear_of_cube {
                assert!(
                    !card.intersects(cube),
                    "{name}: {card:?} over the cube {cube:?}"
                );
            }
            for (what, other) in [
                ("problems", problems),
                ("plates", strip),
                ("summary", info),
                ("layer bar", bar),
                ("Play", play),
                ("Speed", speed),
                ("Reset", reset),
            ] {
                assert!(
                    !card.intersects(other),
                    "{name}: card {card:?} over the {what} {other:?}"
                );
            }
        }
        for (what, other) in [
            ("layer bar", bar),
            ("Play", play),
            ("Reset", reset),
            ("plates", strip),
        ] {
            assert!(
                !problems.intersects(other),
                "{name}: problems {problems:?} over the {what} {other:?}"
            );
        }
        assert!(
            (save.width() - problems.width()).abs() < 1.0,
            "{name}: {save:?} as wide as {problems:?}"
        );

        // Agents answer the notice in its window; the reminder then drops
        // into the corner.
        h.agent_ok(
            "click",
            json!({"name": "Ignore", "window": "Model file changed"}),
        );
        h.settle();
        frames(&mut h, 10);
        assert_eq!(file_card(&h), None, "{name}");
        let lower = save_card(&h).expect("save card still shown");
        assert!(
            lower.bottom() > save.bottom() + 1.0,
            "{name}: {lower:?} below {save:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The problems card rises above the scene summary when a narrow view
/// brings the summary under it and there is room, and stays down where the
/// summary is clear. In the smallest window with the save reminder too,
/// there is no room for all three under the view cube: the card then stays
/// over the passive summary rather than the cards covering the cube.
#[test]
fn the_problems_card_never_covers_the_summary() {
    let laptop = egui::vec2(1024.0, 640.0);
    for (name, size, reminder) in [
        ("wide", WIDE, true),
        ("laptop", laptop, true),
        ("narrow", narrow(), false),
        ("narrow-reminder", narrow(), true),
    ] {
        let mut h = crowded_with(size, reminder);
        // A longer summary: three models.
        h.add_block([12.0, 8.0, 6.0]);
        h.add_block([6.0, 6.0, 20.0]);
        h.settle();
        frames(&mut h, 10);
        let full = h.app.view_rect.expect("3-D view");
        let view = crate::layer_bar::beside(&h.app, full);
        let problems = h.app.problems.rect.expect("problems card");
        let info = h.app.info_rect.expect("summary");
        assert_eq!(save_card(&h).is_some(), reminder, "{name}");
        h.picture(&format!("problems-and-summary-{name}"));
        assert!(
            view.contains_rect(problems),
            "{name}: {problems:?} in {view:?}"
        );
        if name == "narrow-reminder" {
            let cube = crate::view_tools::cube_area(full);
            let card = save_card(&h).expect("save card");
            assert!(!card.intersects(cube), "{card:?} over the cube {cube:?}");
            assert!(!card.intersects(problems), "{card:?} over {problems:?}");
            continue;
        }
        assert!(
            !problems.intersects(info),
            "{name}: problems card {problems:?} over the summary {info:?}"
        );
        if !info.x_range().intersects(problems.x_range()) {
            // Its usual place when the summary is clear: at the bottom, or
            // just above the plate strip.
            let strip = h.app.strip_rect.expect("plate strip");
            let low = if strip.x_range().intersects(problems.x_range()) {
                strip.top() - layout::CARD_MARGIN
            } else {
                view.bottom() - layout::CARD_MARGIN
            };
            assert!(
                (problems.bottom() - low).abs() < 1.0,
                "{name}: {problems:?} in {view:?}, strip {strip:?}"
            );
        }
    }
}

/// The plate strip keeps left of the actual-size ruler when there is room
/// and rises above it when there is not; nothing else covers the ruler. In
/// the smallest window with the save reminder too, there is no room for it
/// all under the view cube: the strip then stays over the passive ruler
/// rather than the cards covering the cube.
#[test]
fn the_plate_strip_never_covers_the_ruler() {
    let laptop = egui::vec2(1024.0, 640.0);
    for (name, size, reminder) in [
        ("wide", WIDE, true),
        ("laptop", laptop, true),
        ("narrow", narrow(), false),
        ("narrow-reminder", narrow(), true),
    ] {
        for error in [false, true] {
            let mut h = crowded_with(size, reminder);
            if !error {
                h.app.message = None;
            }
            h.app.actual_size = true;
            h.settle();
            frames(&mut h, 10);
            let full = h.app.view_rect.expect("3-D view");
            let ruler = h.app.ruler_rect.expect("ruler");
            let strip = h.app.strip_rect.expect("plate strip");
            let info = h.app.info_rect.expect("summary");
            let case = format!("{name}{}", if error { "-error" } else { "" });
            assert_eq!(save_card(&h).is_some(), reminder, "{case}");
            h.picture(&format!("strip-and-ruler-{case}"));
            assert!(
                !strip.intersects(info),
                "{case}: plate strip {strip:?} over the summary {info:?}"
            );
            assert!(full.contains_rect(strip), "{case}: {strip:?} in {full:?}");
            let cube = crate::view_tools::cube_area(full);
            for card in [save_card(&h), file_card(&h)].into_iter().flatten() {
                assert!(!card.intersects(cube), "{case}: {card:?} over the cube");
                for (what, other) in [("ruler", ruler), ("plates", strip)] {
                    assert!(!card.intersects(other), "{case}: {card:?} over the {what}");
                }
            }
            if let Some(problems) = h.app.problems.rect {
                // Over the summary as a last resort in the smallest window
                // (the test above).
                let summary = (name != "narrow-reminder").then_some(("summary", info));
                let others = [Some(("ruler", ruler)), Some(("plates", strip)), summary];
                for (what, other) in others.into_iter().flatten() {
                    assert!(
                        !problems.intersects(other),
                        "{case}: problems card {problems:?} over the {what} {other:?}"
                    );
                }
            }
            if name != "narrow-reminder" {
                assert!(
                    !strip.intersects(ruler),
                    "{case}: plate strip {strip:?} over the ruler {ruler:?}"
                );
            }
        }
    }
}
