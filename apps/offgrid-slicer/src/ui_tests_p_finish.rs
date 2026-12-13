//! P's last steps, arranging the plate and checking it, wait for the
//! rafts made in the background instead of making them while the window
//! stands still. They show in the status bar and to agents, Cancel or
//! Escape leaves the plate as the supports left it, P stays one undo step,
//! and a model moved meanwhile is still arranged and sliced.
//!
//! The rafts are held back (`caches.held`) to see each step waiting.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::app::{App, Placement, Screen};
use crate::magic::Finish;
use crate::ui_tests::{HANG_SECS, Harness};

fn msg(h: &Harness) -> String {
    h.app
        .message
        .as_ref()
        .map(|m| m.0.clone())
        .unwrap_or_default()
}

fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

fn hold_rafts(h: &mut Harness, held: bool) {
    crate::supports::hold_rafts(&mut h.app, held);
}

fn places(app: &App, ids: &[u64]) -> Vec<Placement> {
    ids.iter().map(|id| app.placements[id]).collect()
}

/// Two tees, the rafts held back, P pressed and run until its last step
/// `stage` waits for them.
fn p_until(h: &mut Harness, stage: Finish) -> [u64; 2] {
    let ids = [h.add_tee(), h.add_tee()];
    h.app.clear_selection();
    h.step(Vec::new());
    hold_rafts(h, true);
    h.key(Modifiers::NONE, Key::P);
    wait_for(h, stage);
    ids
}

/// Run frames until P's last step is `stage`. To get past arranging, the
/// rafts are let go for one frame (which starts making them where the
/// models stand), then held back again: those come, the plate is
/// arranged, and the rafts where the models went are not made.
fn wait_for(h: &mut Harness, stage: Finish) {
    let t0 = std::time::Instant::now();
    let mut let_go = false;
    loop {
        match crate::magic::finishing(&h.app) {
            Some(s) if s == stage => return,
            Some(Finish::Arrange) if stage == Finish::Check && !let_go => {
                hold_rafts(h, false);
                h.step(Vec::new());
                hold_rafts(h, true);
                let_go = true;
            }
            Some(Finish::Check) if stage == Finish::Arrange => panic!("past arranging"),
            _ => {}
        }
        assert!(
            crate::magic::running(&h.app),
            "P ended before {stage:?}: {}",
            msg(h)
        );
        assert!(t0.elapsed().as_secs() < HANG_SECS, "never got to {stage:?}");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step(Vec::new());
    }
}

/// Each last step waits for the rafts, shows in the status bar with
/// Cancel and in an agent's running tasks, and P ends on Preview, sliced,
/// in one undo step, as before.
#[test]
fn p_finish_waits_for_the_rafts_and_shows_each_step() {
    let mut h = Harness::new();
    let steps = undo_steps(&h);
    let ids = p_until(&mut h, Finish::Arrange);
    let before = places(&h.app, &ids);
    // Held: it waits, frame after frame, without arranging.
    for _ in 0..20 {
        h.step(Vec::new());
    }
    assert_eq!(crate::magic::finishing(&h.app), Some(Finish::Arrange));
    assert_eq!(places(&h.app, &ids), before, "arranged without its rafts");
    assert!(h.has("Arranging the plate…"), "{:?}", h.labels());
    assert!(h.has("Cancel"));
    let s = h.agent_ok("get_state", json!({}));
    let state = s.to_string();
    assert!(state.contains("Arranging the plate…"), "{state}");
    assert!(state.contains("Preparing everything"), "{state}");
    // P's own key and button do nothing meanwhile.
    h.key(Modifiers::NONE, Key::P);
    assert_eq!(crate::magic::finishing(&h.app), Some(Finish::Arrange));
    h.picture("p-finish-arranging");
    // On to checking, arranged by then.
    wait_for(&mut h, Finish::Check);
    assert_ne!(places(&h.app, &ids), before, "not arranged");
    assert!(h.has("Checking the plate…"), "{:?}", h.labels());
    let state = h.agent_ok("get_state", json!({})).to_string();
    assert!(state.contains("Checking the plate…"), "{state}");
    assert_ne!(h.app.screen, Screen::Preview, "checked without its rafts");
    hold_rafts(&mut h, false);
    h.settle();
    h.settle();
    assert!(!crate::magic::running(&h.app));
    assert!(!h.has("Checking the plate…"));
    assert_eq!(h.app.screen, Screen::Preview, "{}", msg(&h));
    let m = msg(&h);
    assert!(
        m.contains("Oriented and supported 2 models") && m.contains("arranged"),
        "{m}"
    );
    assert!(
        h.app
            .sliced
            .as_ref()
            .is_some_and(|s| s.version == h.app.version),
        "not sliced: {m}"
    );
    assert_eq!(undo_steps(&h), steps + 1, "P is more than one step");
    // The rafts made in the background are those made on the spot, bit
    // for bit.
    let rafts = |h: &mut Harness| -> Vec<(u64, rs_mesh::Mesh)> {
        crate::supports::built(&mut h.app)
            .rafts
            .iter()
            .map(|(id, m)| (*id, (**m).clone()))
            .collect()
    };
    let made = rafts(&mut h);
    assert_eq!(made.len(), 2, "a raft under each model");
    crate::supports::forget_rafts(&mut h.app);
    assert!(
        made == rafts(&mut h),
        "the rafts differ from those made on the spot"
    );
    // Undone at once: no supports, as before P.
    h.app.undo();
    assert!(h.app.scene.supports.is_empty());
}

/// Cancel while P waits to arrange: nothing is arranged, it stays on
/// Prepare and says so; still one undo step.
#[test]
fn cancel_before_arranging_leaves_the_plate_as_it_was() {
    let mut h = Harness::new();
    let steps = undo_steps(&h);
    let ids = p_until(&mut h, Finish::Arrange);
    let before = places(&h.app, &ids);
    h.click("Cancel");
    h.settle();
    assert!(!crate::magic::running(&h.app));
    assert_eq!(places(&h.app, &ids), before, "{}", msg(&h));
    assert_ne!(h.app.screen, Screen::Preview);
    let m = msg(&h);
    assert!(
        m.contains("Oriented and supported 2 models")
            && m.contains("stopped before arranging the plate"),
        "{m}"
    );
    // And how to finish it: the arrange key, last.
    assert!(
        m.ends_with("stopped before arranging the plate. Press A to arrange it"),
        "{m}"
    );
    assert!(!h.has("Arranging the plate…"));
    assert_eq!(undo_steps(&h), steps + 1);
    // The rafts come all the same, where the models stand.
    hold_rafts(&mut h, false);
    h.settle();
    assert!(crate::supports::rafts_ready(&h.app));
    assert_eq!(places(&h.app, &ids), before);
}

/// Escape while P checks the arranged plate: the models go back where
/// the supports left them, as if never arranged.
#[test]
fn escape_while_checking_puts_the_plate_back() {
    let mut h = Harness::new();
    let steps = undo_steps(&h);
    let ids = p_until(&mut h, Finish::Arrange);
    let before = places(&h.app, &ids);
    wait_for(&mut h, Finish::Check);
    assert_ne!(places(&h.app, &ids), before, "not arranged");
    h.key(Modifiers::NONE, Key::Escape);
    h.settle();
    assert!(!crate::magic::running(&h.app));
    assert_eq!(places(&h.app, &ids), before, "{}", msg(&h));
    assert_ne!(h.app.screen, Screen::Preview);
    let m = msg(&h);
    assert!(m.contains("stopped before arranging the plate"), "{m}");
    assert!(m.ends_with(". Press A to arrange it"), "{m}");
    assert!(!m.contains("arranged 2"), "{m}");
    assert_eq!(undo_steps(&h), steps + 1);
    hold_rafts(&mut h, false);
    h.settle();
}

/// A model moved while P waits to arrange is arranged with the rest, and
/// the plate sliced; one undo step still undoes P.
#[test]
fn a_model_moved_during_the_finish_is_still_arranged() {
    let mut h = Harness::new();
    let steps = undo_steps(&h);
    let ids = p_until(&mut h, Finish::Arrange);
    let mut p = h.app.placements[&ids[0]];
    p.pos[0] = h.app.placements[&ids[1]].pos[0];
    p.pos[1] = h.app.placements[&ids[1]].pos[1];
    h.app.placements.insert(ids[0], p);
    h.app.apply_placement(ids[0]);
    hold_rafts(&mut h, false);
    h.settle();
    h.settle();
    assert!(!crate::magic::running(&h.app));
    assert_eq!(h.app.screen, Screen::Preview, "{}", msg(&h));
    assert!(crate::edit::overlapping(&mut h.app).is_empty());
    assert!(crate::edit::outside_now(&mut h.app).is_empty());
    assert_eq!(undo_steps(&h), steps + 1);
}
