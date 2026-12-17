//! A plate not sliced because something reaches past its edge offers
//! "Arrange the plate (A)" beside "Not sliced", and to agents as a print
//! fix, but only when arranging would make everything fit; applying it
//! arranges the plate in one undo step, and the plate is then sliced.

use serde_json::{Value, json};

use crate::app::Screen;
use crate::print_fixes::Fix;
use crate::ui_tests::{HANG_SECS, Harness};

const BUTTON: &str = "Arrange the plate (A)";

fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

fn fresh(h: &Harness) -> bool {
    h.app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == h.app.version)
}

/// Shift model `id` by `dx` mm along X, as the move tool does.
fn shift_x(h: &mut Harness, id: u64, dx: f64) {
    let p = h.app.placements.get_mut(&id).expect("placed");
    p.pos[0] += dx;
    h.app.apply_placement(id);
    h.step(Vec::new());
}

/// What reaches outside, with supports and rafts made where they stand.
fn outside(h: &mut Harness) -> crate::edit::Outside {
    crate::supports::built(&mut h.app);
    crate::edit::outside_now(&mut h.app)
}

/// A tee on supports and a raft near the plate's right edge, one support
/// leaning out from under its slab to a foot past the edge while the model
/// itself stays inside: the plate P leaves when stopped before arranging.
/// (A support standing out by no more than its own thickness, its tip and
/// foot on the plate, is cut back to the plate and sliced instead.)
fn supports_past_the_edge(h: &mut Harness) -> u64 {
    let id = h.add_tee();
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    assert!(!h.app.scene.supports.is_empty(), "no supports");
    let edge = h.app.printer.size_x_mm / 2.0;
    let b = h.app.scene.object(id).expect("tee").world_bounds();
    shift_x(h, id, edge - 5.0 - b.max.x);
    let b = h.app.scene.object(id).expect("tee").world_bounds();
    // The slab's underside is 10 mm above the tee's foot.
    h.app.scene.supports.push(rs_scene::ParametricSupport {
        id: "out".into(),
        object_id_tip: Some(crate::supports::obj_key(id)),
        tip: [b.max.x - 1.0, 0.0, b.min.z + 10.0],
        tip_normal: [0.0, 0.0, -1.0],
        base: [edge + 4.0, 0.0, 0.0],
        ..Default::default()
    });
    h.app.changed();
    h.settle();
    let o = outside(h);
    assert!(o.supports && o.models.is_empty(), "{o:?}");
    id
}

fn print_fixes(h: &mut Harness) -> Vec<Value> {
    let s = h.agent_ok("get_state", json!({}));
    s["print_fixes"].as_array().cloned().unwrap_or_default()
}

/// Run frames until the plate is sliced (or slicing is refused).
fn sliced(h: &mut Harness) -> bool {
    h.settle();
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(t0.elapsed().as_secs() < HANG_SECS, "slicing never ended");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    h.settle();
    fresh(h)
}

/// A support past the edge: Preview says why it is not sliced and offers
/// the arrange, by click (light) and by agent (dark); either arranges the
/// plate in one undo step, and the plate is then sliced.
#[test]
fn supports_past_the_edge_offer_arrange_and_it_slices() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        let id = supports_past_the_edge(&mut h);
        let checks = crate::panels::print_checks(&mut h.app);
        let refusal = checks.last().expect("a check");
        assert!(
            refusal
                .text
                .starts_with("Not sliced: supports or a raft reach past")
        );
        assert_eq!(refusal.fix, Some(Fix::Arrange));
        let fixes = print_fixes(&mut h);
        assert!(
            fixes
                .iter()
                .any(|f| f["fix"] == "arrange" && f["button"] == BUTTON),
            "{fixes:?}"
        );
        h.click("2  Preview");
        h.settle();
        assert_eq!(h.app.screen, Screen::Preview);
        assert!(!sliced(&mut h), "sliced with a support past the edge");
        assert!(h.has(&refusal.text), "{:?}", h.labels());
        assert!(h.has(BUTTON), "{:?}", h.labels());
        h.picture(&format!(
            "arrange-hint-{}",
            if dark { "dark" } else { "light" }
        ));
        let before = h.app.placements[&id];
        let steps = undo_steps(&h);
        if dark {
            let r = h.agent_ok("repair_print_problems", json!({"fixes": ["arrange"]}));
            assert!(
                r["done"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("Repaired: arranged 1"),
                "{r}"
            );
            assert_eq!(r["had_a_problem"], json!(["arrange"]));
        } else {
            h.click(BUTTON);
        }
        assert_ne!(h.app.placements[&id], before, "not arranged");
        assert_eq!(undo_steps(&h), steps + 1, "not one undo step");
        assert!(outside(&mut h).is_empty(), "still past the edge");
        assert!(
            sliced(&mut h),
            "not sliced after arranging: {:?}",
            h.app.message
        );
        assert!(!h.has(BUTTON));
        assert!(print_fixes(&mut h).iter().all(|f| f["fix"] != "arrange"));
        h.app.undo();
        assert_eq!(h.app.placements[&id], before, "Undo did not put it back");
    }
}

/// No arrange is offered where arranging would not make everything fit:
/// models that need more than one plate, or one too big for the printer.
/// Nor where nothing reaches outside.
#[test]
fn arrange_is_offered_only_when_it_would_fit() {
    let mut h = Harness::new();
    let (w, d) = (h.app.printer.size_x_mm, h.app.printer.size_y_mm);
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    assert!(
        crate::panels::print_checks(&mut h.app)
            .iter()
            .all(|c| c.fix != Some(Fix::Arrange))
    );

    // Four blocks each more than half the plate: one plate holds one.
    let mut h = Harness::new();
    let ids: Vec<u64> = (0..4)
        .map(|_| h.add_block([w * 0.55, d * 0.55, 3.0]))
        .collect();
    shift_x(&mut h, ids[0], w);
    h.settle();
    let o = outside(&mut h);
    assert!(!o.models.is_empty() && o.too_big.is_empty(), "{o:?}");
    let checks = crate::panels::print_checks(&mut h.app);
    let refusal = checks.last().expect("a check");
    assert!(refusal.text.starts_with("Not sliced:"), "{}", refusal.text);
    assert_eq!(refusal.fix, None, "offered an arrange that would not fit");
    assert!(print_fixes(&mut h).iter().all(|f| f["fix"] != "arrange"));
    h.click("2  Preview");
    h.settle();
    assert!(h.has(&refusal.text));
    assert!(!h.has(BUTTON));

    // Too big for the printer: arranging cannot help.
    let mut h = Harness::new();
    h.add_block([w + 20.0, 10.0, 5.0]);
    h.settle();
    let o = outside(&mut h);
    assert!(!o.too_big.is_empty(), "{o:?}");
    assert!(
        crate::panels::print_checks(&mut h.app)
            .iter()
            .all(|c| c.fix != Some(Fix::Arrange))
    );
}

/// A single model reaching past the edge (not just its raft) is offered
/// the arrange too, as "Not sliced" there already says to arrange.
#[test]
fn a_model_past_the_edge_offers_arrange() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 3.0]);
    let half = h.app.printer.size_x_mm * 0.5;
    shift_x(&mut h, id, half);
    h.settle();
    let o = outside(&mut h);
    assert_eq!(o.models, vec![id]);
    assert!(print_fixes(&mut h).iter().any(|f| f["fix"] == "arrange"));
    h.agent_ok("repair_print_problems", json!({}));
    assert!(outside(&mut h).is_empty());
    h.click("2  Preview");
    assert!(sliced(&mut h), "{:?}", h.app.message);
}
