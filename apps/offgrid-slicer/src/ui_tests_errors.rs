//! The problems card: errors and plate warnings in one card in the 3-D
//! view's lower right corner, each with Copy (a detailed report for an AI
//! assistant) and close, for people and agents alike.

use eframe::egui;
use serde_json::json;

use crate::problems::Kind;
use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

fn frames(h: &mut Harness, n: usize) {
    for _ in 0..n {
        h.step(Vec::new());
    }
}

fn kinds(h: &Harness) -> Vec<(Kind, String)> {
    h.app
        .problems
        .items()
        .iter()
        .map(|i| (i.kind, i.text.clone()))
        .collect()
}

fn name_model(h: &mut Harness, id: u64, name: &str) {
    let o = h
        .app
        .scene
        .objects
        .iter_mut()
        .find(|o| o.id == id)
        .expect("model");
    o.name = name.into();
}

fn place(h: &mut Harness, id: u64, x: f64) {
    let p = h.app.placements.get_mut(&id).expect("placed");
    p.pos[0] = x;
    p.pos[1] = 0.0;
    h.app.apply_placement(id);
    frames(h, 3);
}

/// What the first Copy button says beside its name ("Copied" just after).
fn copy_value(h: &mut Harness) -> String {
    let c = h.agent_ok("get_controls", json!({"text": "Copy problem report"}));
    c["controls"][0]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

const FAILED: &str = "Slicing failed: the model has no volume";

#[test]
fn an_error_is_one_item_until_closed_and_comes_back_when_raised_again() {
    let mut h = Harness::new();
    h.app.message = Some((FAILED.into(), true));
    frames(&mut h, 6);
    assert_eq!(kinds(&h), [(Kind::Error, FAILED.to_string())]);
    assert!(h.has(FAILED), "{:?}", h.labels());
    assert!(h.has("Copy problem report") && h.has("Close problem"));
    // The bottom bar keeps its short line too.
    assert_eq!(h.app.message.as_ref().map(|m| m.1), Some(true));

    // Closed, it stays away while the message is unchanged.
    h.click("Close problem");
    frames(&mut h, 4);
    assert!(kinds(&h).is_empty());
    assert!(!h.has("Copy problem report"));

    // Other news is the bottom bar's only.
    h.app.message = Some(("Imported 1 object(s)".into(), false));
    frames(&mut h, 3);
    assert!(kinds(&h).is_empty());

    // The same error again comes back, once.
    h.app.message = Some((FAILED.into(), true));
    frames(&mut h, 4);
    assert_eq!(kinds(&h).len(), 1);
}

#[test]
fn newest_is_on_top_and_more_than_three_fold_away() {
    let mut h = Harness::new();
    for k in 1..=5 {
        h.app.message = Some((format!("Could not save file {k}"), true));
        frames(&mut h, 2);
    }
    frames(&mut h, 3);
    let items = kinds(&h);
    assert_eq!(items.len(), 5);
    assert_eq!(items[0].1, "Could not save file 5");
    assert!(h.has("Could not save file 3") && !h.has("Could not save file 2"));
    h.click("2 more");
    frames(&mut h, 3);
    assert!(h.has("Could not save file 1"), "{:?}", h.labels());
    h.click("Close problem 5");
    frames(&mut h, 3);
    assert_eq!(kinds(&h).len(), 4);
    // Three or fewer: no fold, nothing to show fewer of.
    h.click("Close problem");
    frames(&mut h, 3);
    assert!(!h.has("Show fewer") && !h.has("1 more"), "{:?}", h.labels());
}

#[test]
fn a_model_outside_the_plate_is_a_problem_until_moved_back() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    name_model(&mut h, id, "Rook");
    frames(&mut h, 3);
    assert!(kinds(&h).is_empty(), "{:?}", kinds(&h));

    place(&mut h, id, 400.0);
    let outside = "Rook is outside the printable area".to_string();
    assert_eq!(kinds(&h), [(Kind::Outside, outside.clone())]);
    assert_eq!(Kind::Outside.status(), color::Status::Problem);
    assert!(h.has(&outside));
    // Still in the plate's state and read out with the 3-D view.
    assert_eq!(h.app.plate_warnings, std::slice::from_ref(&outside));

    place(&mut h, id, 0.0);
    assert!(kinds(&h).is_empty());

    // Closed, it stays away while it holds, and comes back when it
    // happens again.
    place(&mut h, id, 400.0);
    h.click("Close problem");
    frames(&mut h, 3);
    assert!(kinds(&h).is_empty());
    place(&mut h, id, 401.0);
    assert!(kinds(&h).is_empty(), "the same warning still holds");
    place(&mut h, id, 0.0);
    place(&mut h, id, 400.0);
    assert_eq!(kinds(&h), [(Kind::Outside, outside)]);

    // Touching models need attention, not a fix.
    place(&mut h, id, 0.0);
    let b = h.add_block([10.0, 10.0, 10.0]);
    name_model(&mut h, b, "Pawn");
    place(&mut h, b, 5.0);
    let items = kinds(&h);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].0, Kind::Touching);
    assert_eq!(Kind::Touching.status(), color::Status::Attention);
}

#[test]
fn copy_puts_a_report_for_an_ai_assistant_on_the_clipboard() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 12.0, 14.0]);
    name_model(&mut h, id, "Rook");
    place(&mut h, id, 400.0);
    h.app.message = Some((FAILED.into(), true));
    frames(&mut h, 4);
    assert_eq!(kinds(&h).len(), 2);

    h.click("Copy problem report");
    frames(&mut h, 2);
    let report = h.clipboard.last().expect("copied").clone();
    assert_eq!(copy_value(&mut h), "Copied");
    let first = report.lines().next().unwrap_or_default();
    assert_eq!(
        first,
        "OffGrid Slicer problem report: please explain this and how to fix it."
    );
    for part in [
        &format!("Problem: {FAILED}"),
        "Kind: error (problem)",
        "When: ",
        "App: OffGrid Slicer ",
        "System: macOS ",
        "Screen: Prepare",
        "Tool: ",
        "Printer profile: ",
        "Resin profile: ",
        "- Rook: size 10 x 12 x 14 mm, position X 400",
        "0 supports, OUTSIDE the build area",
        "Rook is outside the printable area (outside)",
        "Slicing: not sliced yet",
        "App log: ",
        "warning and error lines in today's app log:",
    ] {
        assert!(report.contains(part), "no {part:?} in:\n{report}");
    }
    assert!(report.contains(crate::updates::BUILD_COMMIT));

    // "Copied" shows a moment (egui's clock runs a 60th of a second a
    // frame here), then Copy again.
    frames(&mut h, 110);
    assert_eq!(copy_value(&mut h), "");

    // The second item's report is about it.
    let at = h
        .find("Copy problem report 2")
        .expect("second copy")
        .center();
    h.click_at(at);
    frames(&mut h, 2);
    let second = h.clipboard.last().unwrap();
    assert!(second.contains("Problem: Rook is outside the printable area"));
    assert!(second.contains("Kind: outside (problem)"));
}

#[test]
fn agents_see_the_problems_and_use_their_buttons() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    name_model(&mut h, id, "Rook");
    place(&mut h, id, 400.0);
    h.app.message = Some((FAILED.into(), true));
    frames(&mut h, 4);

    let s = h.agent_ok("get_state", json!({}));
    let p = &s["problems"];
    assert_eq!(p[0]["kind"], "error", "{s}");
    assert_eq!(p[0]["status"], "problem");
    assert_eq!(p[0]["text"], FAILED);
    assert_eq!(p[0]["copy_button"], "Copy problem report");
    assert_eq!(p[1]["kind"], "outside");
    assert_eq!(p[1]["close_button"], "Close problem 2");

    let r = h.agent_ok("get_problem_report", json!({"item": 1}));
    let text = r["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("OffGrid Slicer problem report"), "{r}");
    assert!(text.contains("Problem: Rook is outside the printable area"));
    assert!(h.agent("get_problem_report", json!({"item": 7})).is_err());

    h.agent_ok("click", json!({"name": "Copy problem report"}));
    frames(&mut h, 2);
    assert!(h.clipboard.last().is_some_and(|c| c.contains(FAILED)));
    h.agent_ok("click", json!({"name": "Close problem"}));
    frames(&mut h, 2);
    let s = h.agent_ok("get_state", json!({}));
    assert_eq!(s["problems"].as_array().map(Vec::len), Some(1), "{s}");
    assert_eq!(s["problems"][0]["kind"], "outside");
}

/// The card by day and by night, for a person to check: below the view
/// cube and its Home button, clear of the plate strip.
#[test]
fn problems_card_pictures() {
    for (bright, name) in [(true, "bright"), (false, "dark")] {
        let mut h = Harness::new();
        h.mac_dark(!bright);
        let a = h.add_block([10.0, 10.0, 10.0]);
        name_model(&mut h, a, "Rook");
        let b = h.add_block([10.0, 10.0, 10.0]);
        name_model(&mut h, b, "Pawn");
        place(&mut h, a, 400.0);
        place(&mut h, b, 0.0);
        h.app.message = Some((
            "Could not export: the USB drive was removed while writing cube.goo. Put it back \
             and export again."
                .into(),
            true,
        ));
        h.settle();
        frames(&mut h, 10);
        let view = h.app.view_rect.expect("3-D view");
        let card = h.app.problems.rect.expect("card shown");
        assert!(view.contains_rect(card), "{card:?} in {view:?}");
        let home = crate::view_tools::home_rect(view);
        assert!(card.top() >= home.bottom(), "{card:?} under {home:?}");
        let near = |r: egui::Rect| (r.right() - card.right()).abs() < 1.0;
        let copy = h.find("Copy problem report").expect("copy");
        let close = h.find("Close problem").expect("close");
        h.picture(&format!("problems-{name}"));
        assert!(
            card.contains_rect(copy) && card.contains_rect(close),
            "{copy:?} {close:?} in {card:?}"
        );
        assert!(close.right() <= card.right() && !near(close));
        h.click("Copy problem report");
        frames(&mut h, 2);
        h.picture(&format!("problems-{name}-copied"));

        // Two more that need attention: the fourth folds under "1 more",
        // and the open list stays below the cube.
        let c = h.add_block([10.0, 10.0, 10.0]);
        name_model(&mut h, c, "Knight");
        place(&mut h, c, 5.0);
        h.app.message = Some(("Could not open bust.stl: the file is empty".into(), true));
        frames(&mut h, 10);
        assert!(h.has("1 more"), "{:?}", h.labels());
        h.picture(&format!("problems-{name}-more"));
        h.click("1 more");
        frames(&mut h, 10);
        let card = h.app.problems.rect.expect("card shown");
        assert!(card.top() >= home.bottom(), "{card:?} under {home:?}");
        h.picture(&format!("problems-{name}-open"));
    }
}

#[test]
fn the_quiet_update_check_at_launch_does_not_keep_the_app_busy() {
    // It can stall while macOS asks to be let into the source folder; an
    // agent's wait_until_idle must not wait on it.
    let mut h = Harness::new();
    let ctx = h.app.ctx.clone();
    crate::updates::check_at_launch(&mut h.app, &ctx);
    assert!(crate::updates::checking(&h.app));
    let busy = crate::agent::tools::running(&h.app);
    assert!(
        !busy.iter().any(|b| b.contains("Checking for updates")),
        "{busy:?}"
    );
    h.settle();
}
