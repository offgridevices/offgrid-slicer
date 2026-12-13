//! Undo and redo, the saved and sliced state, P as one step, and the
//! plates' lifecycle (fix/history). The probes from other campaigns
//! (SETTINGS, SLICING) are copied here, un-ignored, with tests for the
//! fixes beside them; the PLACEMENT ones are in `ui_tests_probe_placement.rs`.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;

use crate::app::{Screen, Tool};
use crate::ui_tests::Harness;

fn msg(h: &Harness) -> String {
    h.app
        .message
        .as_ref()
        .map(|m| m.0.clone())
        .unwrap_or_default()
}

fn fresh(h: &Harness) -> bool {
    h.app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == h.app.version)
}

fn undo_steps(h: &Harness) -> usize {
    h.app.history().iter().filter(|(_, k)| *k < 0).count()
}

/// Slice the plate as the Export step does, and wait for it.
fn slice(h: &mut Harness) {
    h.app.screen = Screen::Preview;
    h.settle();
    h.settle();
    assert!(fresh(h), "not sliced: {}", msg(h));
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-fix-history-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The app as it starts with its settings in `dir`.
fn start(dir: &std::path::Path) -> Harness {
    let mut h = Harness::new();
    h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.to_path_buf()));
    crate::settings_ui::startup(&mut h.app);
    h.settle();
    h
}

// ----- SETTINGS-1: restored and reopened plates are not saved --------------------

/// After a crash, "Restore" brings the autosaved plates back with "Save
/// the project to keep it": closing must then ask to save.
#[test]
fn restored_crash_copy_asks_before_closing() {
    let dir = scratch("restore");
    let mut first = start(&dir);
    first.add_block([10.0, 10.0, 10.0]);
    rs_scene::save_plates(&first.app.all_plates(), dir.join("recovery.rsproj")).unwrap();
    // No clean exit: the app "crashed".
    let mut h = start(&dir);
    assert!(h.has("Restore unsaved work?"), "{:?}", h.labels());
    h.click("Restore");
    assert_eq!(h.app.scene.objects.len(), 1);
    assert!(h.app.project_path.is_none());
    assert!(
        crate::quit::unsaved(&h.app),
        "restored plates count as saved: closing will not ask"
    );
    assert!(!h.close_window(), "the window closed without asking");
    std::fs::remove_dir_all(&dir).ok();
}

/// The plates reopened from last time ("Save the project to keep them")
/// are not saved either.
#[test]
fn reopened_last_plates_ask_before_closing() {
    let dir = scratch("reopen");
    let mut first = start(&dir);
    first.add_block([10.0, 10.0, 10.0]);
    crate::settings_ui::clean_exit(&mut first.app);
    let mut h = start(&dir);
    h.agent_ok("click", json!({"name": "Reopen"}));
    assert_eq!(h.app.scene.objects.len(), 1);
    assert!(
        crate::quit::unsaved(&h.app),
        "reopened plates count as saved"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A project opened and saved is still saved, and a change undone takes
/// it back to saved (PLACEMENT-4, by the agent's keys).
#[test]
fn a_change_undone_is_saved_again() {
    let dir = scratch("saved");
    let path = dir.join("p.rsproj");
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.agent_ok("save_project", json!({"path": path}));
    assert!(!crate::quit::unsaved(&h.app));
    let mut opened = Harness::new();
    opened.agent_ok("open_files", json!({"paths": [path]}));
    opened.agent_ok("wait_until_idle", json!({}));
    assert!(!crate::quit::unsaved(&opened.app), "{}", msg(&opened));
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    assert!(crate::quit::unsaved(&h.app));
    h.agent_ok("press_key", json!({"keys": "cmd+z"}));
    assert!(!crate::quit::unsaved(&h.app), "undone to the saved plate");
    h.agent_ok("press_key", json!({"keys": "cmd+shift+z"}));
    assert!(crate::quit::unsaved(&h.app), "redone: changed again");
    std::fs::remove_dir_all(&dir).ok();
}

// ----- PLACEMENT-4: undo keeps a slice only while the settings are the same -----

/// Undo back to the sliced plate after the resin changed: the slice was
/// made with other settings, so it is out of date.
#[test]
fn undo_after_a_settings_change_needs_a_new_slice() {
    let mut h = Harness::new();
    let id = h.add_tee();
    slice(&mut h);
    h.app.screen = Screen::Prepare;
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    h.app.resin.normal.exposure_s += 0.5;
    h.app.changed();
    h.agent_ok("press_key", json!({"keys": "cmd+z"}));
    assert_eq!(h.app.placements[&id].pos[0], 0.0, "not undone");
    assert!(
        !fresh(&h),
        "a slice made with other settings is called current"
    );
    // Back to the settings it was sliced with: still a new slice (the
    // exposure changed twice since), and the Export step makes it.
    slice(&mut h);
}

/// Undo of a move on the Export step keeps the slice (no new slice
/// starts), for an agent as for a person.
#[test]
fn undo_on_the_export_step_does_not_slice_again() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [10.0, 0.0, 0.0]}),
    );
    slice(&mut h);
    let made = h.app.sliced.as_ref().unwrap().elapsed_s;
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 0.0, 0.0]}),
    );
    h.agent_ok("press_key", json!({"keys": "cmd+z"}));
    assert!(fresh(&h));
    assert!(h.app.slice_job.is_none(), "sliced again after undo");
    h.agent_ok("wait_until_idle", json!({}));
    assert_eq!(h.app.sliced.as_ref().unwrap().elapsed_s, made);
}

// ----- PLACEMENT-13: a drag in the view that moves nothing ---------------------

/// Press on a model with the move tool, hold still past a click, let go:
/// no undo step, the plate unchanged; a real drag is one step.
#[test]
fn a_view_drag_that_moves_nothing_takes_no_undo_step() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 10.0]);
    h.look_at_models();
    h.app.tool = Tool::Move;
    h.step(Vec::new());
    let b = h.app.scene.object(id).unwrap().world_bounds();
    let at = h.project(b.center());
    let (steps, version) = (undo_steps(&h), h.app.version);
    let press = |pos: Pos2, pressed: bool| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![press(at, true)]);
    // Held longer than a click.
    for _ in 0..90 {
        h.step(vec![Event::PointerMoved(at)]);
    }
    h.step(vec![press(at, false)]);
    h.step(Vec::new());
    assert_eq!(undo_steps(&h), steps, "an empty undo step");
    assert_eq!(h.app.version, version, "the plate counts as changed");
    // Now a real drag: one step, undone at once.
    let before = h.app.placements[&id];
    let to = Pos2::new(at.x + 60.0, at.y);
    h.agent_ok("drag", json!({"from": [at.x, at.y], "to": [to.x, to.y]}));
    assert_ne!(h.app.placements[&id], before, "the drag did not move it");
    assert_eq!(undo_steps(&h), steps + 1);
    h.agent_ok("press_key", json!({"keys": "cmd+z"}));
    assert_eq!(h.app.placements[&id], before);
}

// ----- P ----------------------------------------------------------------------------

/// P by an agent's key, then Cmd+Z: the plate as it was before P, in one
/// step; Cmd+Shift+Z brings P's work back, sliced as it was.
#[test]
fn p_is_one_step_for_an_agent() {
    let mut h = Harness::new();
    let a = h.add_tee();
    let b = h.add_tee();
    h.app.clear_selection();
    h.step(Vec::new());
    let before = (h.app.placements[&a], h.app.placements[&b]);
    let steps = undo_steps(&h);
    h.agent_ok("press_key", json!({"keys": "p"}));
    h.agent_ok("wait_until_idle", json!({}));
    assert_eq!(h.app.screen, Screen::Preview, "{}", msg(&h));
    assert!(fresh(&h), "{}", msg(&h));
    assert_eq!(undo_steps(&h), steps + 1, "P is more than one step");
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.agent_ok("press_key", json!({"keys": "cmd+z"}));
    assert_eq!((h.app.placements[&a], h.app.placements[&b]), before);
    assert!(h.app.scene.supports.is_empty());
    h.agent_ok("press_key", json!({"keys": "cmd+shift+z"}));
    assert!(!h.app.scene.supports.is_empty());
    assert!(fresh(&h), "redo of P: its slice called out of date");
}

/// SETTINGS-18: P on an empty plate is a note, not an error; P while
/// another task runs says so.
#[test]
fn p_on_an_empty_plate_or_while_busy_says_why() {
    let mut h = Harness::new();
    h.key(Modifiers::NONE, Key::P);
    h.step(Vec::new());
    assert_eq!(
        h.app.message,
        Some((
            "Nothing to prepare: add a model, or show the hidden ones".into(),
            false
        ))
    );
    h.step(Vec::new());
    assert!(h.app.problems.items().is_empty(), "shown as an error");
    // Busy with an auto-orient (one that takes a while: the real one can
    // finish before the key arrives).
    let id = h.add_tee();
    let ctx = h.app.ctx.clone();
    let rot = h.app.placements[&id].rot;
    h.app.work_job = Some(crate::jobs::Job::spawn(
        "Finding the best orientation",
        &ctx,
        move |_| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            crate::panels::WorkResult::Oriented {
                id,
                rot,
                lift_mm: 5.0,
                summary: String::new(),
            }
        },
    ));
    h.app.clear_selection();
    h.agent_ok("press_key", json!({"keys": "p"}));
    assert!(h.app.magic.is_none());
    assert_eq!(
        h.app.message,
        Some((
            "Still busy with another task: try again when it has finished".into(),
            false
        ))
    );
    h.settle();
}

// ----- SETTINGS-2: the same error again ------------------------------------------------

/// A closed error that happens again with the very same words comes back
/// (docs: "an error until it happens again").
#[test]
fn the_same_error_twice_in_a_row_comes_back() {
    let mut h = Harness::new();
    let failed = "Export failed: disk full";
    h.app.message = Some((failed.into(), true));
    for _ in 0..4 {
        h.step(Vec::new());
    }
    h.agent_ok("click", json!({"name": "Close problem"}));
    h.step(Vec::new());
    assert!(h.app.problems.items().is_empty());
    // The person tries again and it fails the same way.
    h.app.message = Some((failed.into(), true));
    for _ in 0..4 {
        h.step(Vec::new());
    }
    assert_eq!(
        h.app.problems.items().len(),
        1,
        "the repeated error is not shown"
    );
}

// ----- SETTINGS-12: slicing with the side panels hidden ---------------------------------

/// Wait for the app's jobs, at most `secs`: what is still running then.
fn busy_after(h: &mut Harness, secs: u64) -> Vec<String> {
    let t0 = std::time::Instant::now();
    loop {
        h.step(Vec::new());
        let busy = crate::agent::tools::running(&h.app);
        if busy.is_empty() || t0.elapsed().as_secs() >= secs {
            return busy;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// With the side panels hidden (Ctrl+Cmd+S) on the Export step, a change
/// to the plate is still sliced: the app becomes idle again and the
/// layers are of the plate as it is.
#[test]
fn the_plate_slices_with_the_panels_hidden() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.settle();
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    h.key(cmd, Key::P);
    h.settle();
    assert_eq!(h.app.screen, Screen::Preview);
    h.key(cmd | Modifiers::CTRL, Key::S);
    h.step(Vec::new());
    assert!(h.app.hide_panels, "panels not hidden");
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.key(Modifiers::ALT, Key::D);
    // The wait is the harness's hang limit: a full test run slices many
    // plates at once, and before the fix this never went idle at all.
    let busy = busy_after(&mut h, crate::ui_tests::HANG_SECS);
    assert_eq!(h.app.scene.objects.len(), 2, "not duplicated");
    assert!(busy.is_empty(), "still busy: {busy:?}");
    assert!(fresh(&h), "the slice is not of the plate as it is");
}

// ----- SLICING-9: slicing again after a cancel ---------------------------------------------

/// Start slicing a slow plate on the Export step, then cancel it.
fn slice_then_cancel(h: &mut Harness) {
    start_slow_slice(h);
    // The status bar's Cancel button sits outside what the harness can
    // reach; do what it does.
    h.app.slice_job.as_ref().unwrap().cancel();
    until_stopped(h);
}

/// Start slicing a slow plate on the Export step, until the app says it
/// is slicing it.
fn start_slow_slice(h: &mut Harness) {
    // Slow on purpose: a plate-wide slab with the heaviest image effects.
    h.app.settings.prefs.effects.anti_aliasing = rs_core::AntiAliasing::X16;
    h.app.settings.prefs.effects.blur_px = rs_core::effects::MAX_BLUR_PX;
    h.add_block([200.0, 110.0, 2.0]);
    h.click("2  Preview");
    // Until the app says it is slicing this plate: a cancel any time from
    // then on ends it as cancelled. The time limit is only the harness's
    // hang limit; a full test run slices many plates at once.
    let t0 = std::time::Instant::now();
    while crate::agent::tools::slice_state(&h.app) != "slicing" {
        assert!(h.app.sliced.is_none(), "sliced before the cancel");
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "slicing did not start: {}",
            crate::agent::tools::slice_state(&h.app)
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step(Vec::new());
    }
}

/// Wait until the slice asked to stop has stopped.
fn until_stopped(h: &mut Harness) {
    // A layer of this plate takes seconds on a busy Mac: only the
    // harness's hang limit.
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "cancel did not stop the slice"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step(Vec::new());
    }
    h.settle();
}

/// Escape cancels slicing as the status bar's Cancel does, for a person
/// and for an agent (press_key), and leaves the rest as it was: the
/// selection stays.
#[test]
fn escape_cancels_slicing() {
    for agent in [false, true] {
        let mut h = Harness::new();
        start_slow_slice(&mut h);
        let id = h.app.scene.objects[0].id;
        h.app.click_select(id, false);
        h.step(Vec::new());
        assert_eq!(h.app.selected, Some(id));
        if agent {
            h.agent_ok("press_key", json!({"keys": "Escape"}));
        } else {
            h.key(Modifiers::NONE, Key::Escape);
        }
        assert!(
            h.app.slice_job.as_ref().is_none_or(|j| j.cancelled()),
            "Escape did not cancel slicing (agent: {agent})"
        );
        until_stopped(&mut h);
        assert_eq!(crate::agent::tools::slice_state(&h.app), "cancelled");
        assert_eq!(h.app.message, Some(("Slicing was cancelled".into(), false)));
        assert_eq!(h.app.selected, Some(id), "Escape also deselected");
        if !agent {
            for (dark, look) in [(true, "dark"), (false, "light")] {
                h.mac_dark(dark);
                h.settle();
                h.picture(&format!("escape-cancelled-slicing-{look}"));
            }
        }
    }
}

/// With a drop-down open, Escape closes it and slicing goes on.
#[test]
fn escape_closes_an_open_drop_down_before_slicing() {
    let mut h = Harness::new();
    start_slow_slice(&mut h);
    let id = eframe::egui::Id::unique("a drop-down");
    eframe::egui::Popup::open_id(&h.ctx, id);
    assert!(eframe::egui::Popup::is_any_open(&h.ctx));
    h.key(Modifiers::NONE, Key::Escape);
    assert!(
        h.app.slice_job.as_ref().is_some_and(|j| !j.cancelled()),
        "Escape cancelled slicing behind a drop-down"
    );
    h.app.slice_job.as_ref().unwrap().cancel();
    until_stopped(&mut h);
}

/// After a cancel, coming back to the Export step slices the unchanged
/// plate again; a cancel is a note, not an error.
#[test]
fn the_export_step_slices_again_after_a_cancel() {
    let mut h = Harness::new();
    slice_then_cancel(&mut h);
    assert!(h.app.sliced.is_none());
    assert_eq!(
        h.app.message,
        Some(("Slicing was cancelled".into(), false)),
        "a cancel is not an error"
    );
    assert!(h.app.problems.items().is_empty());
    // Not sliced again on its own while the step stays open.
    assert!(h.app.slice_job.is_none());
    h.click("1  Prepare");
    h.settle();
    h.click("2  Preview");
    h.settle();
    assert!(
        fresh(&h),
        "the Export step does not slice again after a cancel"
    );
}

/// An agent told the slice was cancelled can slice again with the Export
/// step's "Slice again", then export.
#[test]
fn an_agent_slices_again_after_a_cancel() {
    let mut h = Harness::new();
    slice_then_cancel(&mut h);
    let path = scratch("cancelled").join("after-cancel.goo");
    let r = h.agent("export_print_file", json!({"path": path}));
    let e = r.expect_err("exported without a slice");
    assert!(e.contains("Slice again"), "{e}");
    h.agent_ok("click", json!({"name": "Slice again"}));
    h.agent_ok("wait_until_idle", json!({}));
    assert!(fresh(&h), "{}", msg(&h));
    h.agent_ok("export_print_file", json!({"path": path}));
    assert!(path.is_file());
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

// ----- PLACEMENT-7: plates keep their slices ------------------------------------------------

/// A plate switched away from and back keeps its slice; one changed
/// meanwhile (a model moved onto it) is sliced again.
#[test]
fn a_changed_plate_is_sliced_again_after_switching() {
    let mut h = Harness::new();
    let a = h.add_block([10.0, 10.0, 10.0]);
    crate::plates::add(&mut h.app);
    h.add_block([10.0, 10.0, 10.0]);
    crate::plates::switch(&mut h.app, 0);
    slice(&mut h);
    crate::plates::switch(&mut h.app, 1);
    h.app.screen = Screen::Prepare;
    crate::plates::switch(&mut h.app, 0);
    assert!(fresh(&h), "the unchanged plate's slice was dropped");
    // Moved to plate 2 and back: plate 1 is as it was, plate 2 changed.
    crate::plates::switch(&mut h.app, 1);
    h.app.click_select(h.app.scene.objects[0].id, false);
    crate::plates::move_selection(&mut h.app, crate::plates::Dest::Plate(0)).unwrap();
    assert_eq!(h.app.plates.current, 0);
    assert_eq!(h.app.scene.objects.len(), 2);
    assert!(!fresh(&h), "a changed plate's old slice is called current");
    assert!(h.app.scene.object(a).is_some());
}
