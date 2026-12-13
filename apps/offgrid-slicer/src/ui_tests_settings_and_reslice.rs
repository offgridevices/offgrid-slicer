//! Tab slices with the settings as they are, P starts over with the
//! recommended ones (one undo brings the person's back), every input of
//! the slicer makes its slice out of date, the Prepare panel keeps the same
//! settings with or without a model selected, and a mode that stays on
//! (a tool, Skeleton view) says so over the view.

use eframe::egui::{Event, Key, Modifiers};
use serde_json::json;

use crate::app::{Screen, Tool};
use crate::ui_tests::Harness;

/// A tee prepared by P and sliced: on the Preview step, its slice current.
fn prepared() -> Harness {
    let mut h = Harness::new();
    h.add_tee();
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    h.settle();
    h.settle();
    assert_eq!(h.app.screen, Screen::Preview, "{:?}", h.app.message);
    assert!(
        crate::panels::current_slice(&h.app).is_some(),
        "{:?}",
        h.app.message
    );
    h
}

/// The resin the current slice takes.
fn volume(h: &Harness) -> f64 {
    crate::panels::current_slice(&h.app)
        .expect("a current slice")
        .volume_mm3
}

/// Whatever changes an input of the slicer, a control or not (an agent, a
/// window, a project), the slice is out of date at once, and Preview
/// slices again.
#[test]
fn every_input_of_the_slicer_makes_the_slice_out_of_date() {
    let mut h = prepared();
    type Change = fn(&mut crate::app::App);
    let changes: [(&str, Change); 4] = [
        ("raft", |a| a.supports.raft.size += 0.5),
        ("resin", |a| a.resin.normal.exposure_s += 0.5),
        ("image settings", |a| a.settings.prefs.effects.blur_px += 1),
        ("printer", |a| a.printer.sl1_tilt.area_fill_pct += 1.0),
    ];
    for (what, change) in changes {
        let was = h.app.version;
        change(&mut h.app);
        h.step(Vec::new());
        assert_ne!(h.app.version, was, "{what}: the plate takes a new version");
        assert!(
            crate::panels::current_slice(&h.app).is_none(),
            "{what}: the old slice is not the print"
        );
        h.settle();
        assert!(
            crate::panels::current_slice(&h.app).is_some(),
            "{what}: Preview slices again"
        );
    }
}

/// The reported case: the raft changed in Prepare, then Tab, right from
/// the field typed into. Tab keeps what was typed, goes to Preview and
/// slices with it.
#[test]
fn tab_slices_with_the_raft_just_typed() {
    let mut h = prepared();
    let before = volume(&h);
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Prepare);
    assert!(h.app.supports.raft.enabled);
    let want = h.app.supports.raft.size + 1.0;
    h.agent_ok(
        "type_text",
        json!({"name": "Thickness", "text": format!("{want}"), "replace": true}),
    );
    assert!(h.ctx.text_edit_focused(), "the field has the keyboard");
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Preview);
    assert_eq!(h.app.supports.raft.size, want, "what was typed is kept");
    h.settle();
    assert!(
        volume(&h) > before,
        "sliced with the thicker raft: {} mm³ then {} mm³",
        before,
        volume(&h)
    );
}

/// Tab with nothing changed slices nothing again: the slice is the same.
#[test]
fn tab_with_nothing_changed_keeps_the_slice() {
    let mut h = prepared();
    let goo = crate::panels::current_slice(&h.app).unwrap().goo.clone();
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Prepare);
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Preview);
    h.step(Vec::new());
    assert!(h.app.slice_job.is_none(), "nothing is sliced again");
    let now = crate::panels::current_slice(&h.app).expect("still current");
    assert!(std::sync::Arc::ptr_eq(&goo, &now.goo));
}

/// P starts over: the raft, the support settings and the hollowing go
/// back to the recommended ones, every model is supported again and the
/// plate sliced; the status line says so, and one undo brings back the
/// person's settings.
#[test]
fn p_resets_to_the_recommended_settings_and_one_undo_brings_them_back() {
    let mut h = prepared();
    let raft = h.app.supports.raft.clone();
    let auto = h.app.supports.auto.clone();
    let wall = h.app.hollow.wall_mm;
    h.key(Modifiers::NONE, Key::Tab);
    // The person's own: a thicker raft, islands unsupported, thicker walls.
    h.agent_ok(
        "set_value",
        json!({"name": "Thickness", "value": raft.size + 1.0}),
    );
    h.agent_ok("click", json!({"name": "Support islands"}));
    h.app.hollow.wall_mm = wall + 1.0;
    h.step(Vec::new());
    let mine = (h.app.supports.raft.clone(), h.app.supports.auto.clone());
    assert_ne!(mine.0, raft);
    assert_ne!(mine.1, auto);

    // The supports placed again for the islands setting first: P waits
    // for no other task.
    h.settle();
    h.key(Modifiers::NONE, Key::P);
    assert!(crate::magic::running(&h.app), "{:?}", h.app.message);
    h.settle();
    h.settle();
    assert_eq!(h.app.supports.raft, raft, "the recommended raft");
    assert_eq!(h.app.supports.auto, auto, "the preset's supports");
    assert_eq!(h.app.hollow.wall_mm, wall, "the default walls");
    assert!(!h.app.scene.supports.is_empty(), "supported again");
    assert_eq!(h.app.screen, Screen::Preview);
    assert!(crate::panels::current_slice(&h.app).is_some());
    let said = h.app.message.clone().map(|m| m.0).unwrap_or_default();
    assert!(
        said.starts_with("Reset to recommended settings") && said.contains("to undo"),
        "{said}"
    );

    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.supports.raft, mine.0, "the person's raft again");
    assert_eq!(h.app.supports.auto, mine.1, "and their support settings");
    assert_eq!(h.app.hollow.wall_mm, wall + 1.0, "and their walls");
}

/// The controls of the side panel's Prepare step, top to bottom, by role
/// and name: what a person sees and an agent finds.
fn panel_controls(h: &Harness) -> Vec<String> {
    let mid = h.screen.x / 2.0;
    let mut all: Vec<_> = h
        .app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .filter(|c| c.rect[0] > mid)
        .collect();
    all.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    all.iter()
        .map(|c| format!("{:?} {}", c.role, c.name))
        .collect()
}

/// The Prepare panel shows the same sections, order and controls with a
/// model selected or none: with none, the model's own are greyed out, their
/// numbers blank.
#[test]
fn the_prepare_panel_is_the_same_with_or_without_a_selection() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.app.screen = Screen::Prepare;
    h.app.clear_selection();
    h.app.click_select(id, false);
    for _ in 0..4 {
        h.step(Vec::new());
    }
    let name = h.app.scene.object(id).unwrap().name.clone();
    // The model's name, or "No model selected" in its place.
    let named =
        |c: &String| !c.ends_with(&format!(" {name}")) && !c.ends_with(" No model selected");
    let with: Vec<String> = panel_controls(&h).into_iter().filter(named).collect();
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "panel-selected-{}",
            if dark { "dark" } else { "light" }
        ));
    }
    h.app.clear_selection();
    for _ in 0..4 {
        h.step(Vec::new());
    }
    let without: Vec<String> = panel_controls(&h).into_iter().filter(named).collect();
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "panel-none-{}",
            if dark { "dark" } else { "light" }
        ));
    }
    let only = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|c| !b.contains(c)).cloned().collect()
    };
    assert!(
        only(&with, &without).is_empty() && only(&without, &with).is_empty(),
        "only with a selection: {:?}\nonly without: {:?}",
        only(&with, &without),
        only(&without, &with)
    );
    assert!(h.has("Select a model to change these."));
    assert!(h.has("Position"), "{:?}", h.labels());
    // Greyed out: no number of a model shows, nothing can be changed.
    let all = h.app.agent.lock().tree.controls();
    let position = all
        .iter()
        .find(|c| c.name.contains("Position X"))
        .expect("Position X");
    assert!(!position.enabled);
}

/// A tool picked by a key, then forgotten, says so over the view, as does
/// Skeleton view; a click on its chip ends it.
#[test]
fn a_mode_left_on_says_so_and_its_chip_ends_it() {
    let mut h = Harness::new();
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.step(Vec::new());
    assert!(!h.has("Scale tool · Esc for Select"));
    h.key(Modifiers::NONE, Key::S);
    assert_eq!(h.app.tool, Tool::Scale);
    h.key(Modifiers::NONE, Key::Space);
    assert!(h.app.skeleton);
    h.step(Vec::new());
    assert!(h.has("Scale tool · Esc for Select"), "{:?}", h.labels());
    assert!(h.has("Skeleton view · Space to turn off"));
    // The chips sit under the tool's hint, never over it.
    let texts = h.texts();
    let at = |start: &str| {
        texts
            .iter()
            .find(|(t, _, _)| t.starts_with(start))
            .map(|(_, r, _)| *r)
            .unwrap_or_else(|| panic!("{start:?} not drawn"))
    };
    let hint = at("Drag a handle to stretch");
    // The hint stays clear of the view cube, wrapped if need be.
    let cube = crate::view_tools::cube_area(h.app.view_rect.expect("the view"));
    assert!(
        !hint.intersects(cube),
        "the hint {hint:?} runs under the cube {cube:?}"
    );
    for chip in [
        "Scale tool · Esc for Select",
        "Skeleton view · Space to turn off",
    ] {
        let r = at(chip);
        assert!(!r.intersects(hint), "{chip} {r:?} covers the hint {hint:?}");
    }
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "mode-chips-{}",
            if dark { "dark" } else { "light" }
        ));
    }
    h.click("Scale tool · Esc for Select");
    assert_eq!(h.app.tool, Tool::Select);
    h.click("Skeleton view · Space to turn off");
    assert!(!h.app.skeleton);
    assert!(!h.has("Skeleton view · Space to turn off"));
}

/// Skeleton view is for the step it was turned on in: Preview (and so the
/// slicing) shows the models whole.
#[test]
fn skeleton_view_ends_with_its_step() {
    let mut h = Harness::new();
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::Space);
    assert!(h.app.skeleton);
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Preview);
    h.step(Vec::new());
    assert!(!h.app.skeleton);
}

/// Letters and Space typed into a field are typed: no tool is picked and
/// the view stays whole. So are letters pressed while something is
/// dragged.
#[test]
fn keys_in_a_field_or_a_drag_pick_no_tool() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.app.screen = Screen::Prepare;
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.agent_ok(
        "type_text",
        json!({"name": "Note", "text": "s", "replace": true}),
    );
    assert!(h.ctx.text_edit_focused());
    h.key(Modifiers::NONE, Key::S);
    h.key(Modifiers::NONE, Key::Space);
    h.step(vec![Event::Text("s ".into())]);
    assert_eq!(h.app.tool, Tool::Select);
    assert!(!h.app.skeleton);
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.step(Vec::new());

    // A drag of the view going on: S is not the Scale tool.
    let rect = h.app.view_rect.expect("view");
    let at = rect.center() + eframe::egui::vec2(0.0, rect.height() * 0.35);
    h.step(vec![
        Event::PointerMoved(at),
        Event::PointerButton {
            pos: at,
            button: eframe::egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    h.step(vec![Event::PointerMoved(
        at + eframe::egui::vec2(40.0, 0.0),
    )]);
    h.step(vec![Event::PointerMoved(
        at + eframe::egui::vec2(80.0, 0.0),
    )]);
    assert!(h.ctx.dragged_id().is_some(), "dragging");
    h.key(Modifiers::NONE, Key::S);
    assert_eq!(h.app.tool, Tool::Select);
}

/// With the scale tool (or move, rotate, mirror) a click on a support
/// still takes it: the tool gives way to Select.
#[test]
fn a_support_takes_a_click_whatever_the_tool() {
    let mut h = prepared();
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, Screen::Prepare);
    h.app.clear_selection();
    h.step(Vec::new());
    let centres: Vec<rs_mesh::Vec3> = crate::supports::shown(&mut h.app)
        .supports
        .iter()
        .filter(|m| !m.triangles.is_empty())
        .map(|m| m.bounds().center())
        .collect();
    assert!(!centres.is_empty());
    let mut taken = false;
    for c in centres.into_iter().take(40) {
        h.app.tool = Tool::Scale;
        h.app.supports.edit.selected.clear();
        h.step(Vec::new());
        let at = h.project(c);
        h.click_at(at);
        if !h.app.supports.edit.selected.is_empty() {
            taken = true;
            break;
        }
    }
    assert!(taken, "no support took a click with the scale tool");
    assert_eq!(h.app.tool, Tool::Select);
}

/// "supports" typed with no field to type into is a word: P does not
/// start, no tool is left picked, and the word goes to the settings
/// search. A P pressed on its own still starts, a moment later.
#[test]
fn a_word_typed_into_nothing_runs_no_shortcut() {
    let mut h = Harness::new();
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.app.clear_selection();
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.step(Vec::new());
    let supports = h.app.scene.supports.len();
    h.type_word("supports");
    for _ in 0..30 {
        h.step(Vec::new());
    }
    assert!(!crate::magic::running(&h.app), "P did not start");
    assert_eq!(h.app.scene.supports.len(), supports);
    assert_eq!(h.app.tool, Tool::Select, "no tool left picked");
    assert_eq!(h.app.search.text, "supports");
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "typed-word-{}",
            if dark { "dark" } else { "light" }
        ));
    }
    // A word starting with P: P never starts either.
    h.app.search.set("");
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.step(Vec::new());
    h.type_word("print");
    for _ in 0..30 {
        h.step(Vec::new());
    }
    assert!(!crate::magic::running(&h.app), "P did not start");
    assert_eq!(h.app.search.text, "print");
    // P on its own starts.
    h.app.search.set("");
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    assert!(crate::magic::running(&h.app));
}

/// Letters at a person's pace, `gaps` seconds before each after the first
/// (taken in turn), each with its text, as typed with no field to type in.
fn type_at_gaps(h: &mut Harness, word: &str, gaps: &[f64]) {
    for (k, c) in word.chars().enumerate() {
        if k > 0 {
            let gap = gaps[(k - 1) % gaps.len()];
            for _ in 0..((gap * 60.0).round() as usize).saturating_sub(2) {
                h.step(Vec::new());
            }
        }
        let key = Key::from_name(&c.to_ascii_uppercase().to_string()).expect("a letter");
        let down = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        h.step(vec![down(true), Event::Text(c.to_string())]);
        h.step(vec![down(false)]);
    }
}

/// Where every model stands, to compare.
fn placements(h: &Harness) -> String {
    let mut ids: Vec<u64> = h.app.placements.keys().copied().collect();
    ids.sort_unstable();
    format!(
        "{:?}",
        ids.iter()
            .map(|id| &h.app.placements[id])
            .collect::<Vec<_>>()
    )
}

/// Words typed at a person's pace (0.08 to 0.25 s between letters) with no
/// field to type in run no shortcut at all: not the first letter's either
/// (A arranges every model, S picks a tool, P prepares everything, L lays
/// the selection flat), and every letter reaches the search. A letter on
/// its own still runs, the burst time later.
#[test]
fn words_typed_at_a_persons_pace_run_no_shortcut() {
    let mut h = Harness::new();
    h.add_tee();
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.app.select_all();
    h.settle();
    let gaps = [0.08, 0.25, 0.14, 0.2, 0.11, 0.25, 0.17];
    for word in ["arrange", "supports", "lay"] {
        h.app.search.set("");
        h.ctx.memory_mut(|m| m.stop_text_input());
        h.step(Vec::new());
        let before = placements(&h);
        type_at_gaps(&mut h, word, &gaps);
        for _ in 0..30 {
            h.step(Vec::new());
        }
        assert_eq!(
            h.app.search.text, word,
            "every letter of {word:?} reaches the search"
        );
        assert_eq!(h.app.tool, Tool::Select, "{word:?} picked no tool");
        assert!(!crate::magic::running(&h.app), "{word:?} started nothing");
        assert_eq!(placements(&h), before, "{word:?} moved nothing");
    }
    // A letter on its own runs.
    h.app.search.set("");
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::S);
    assert_eq!(h.app.tool, Tool::Scale);
}
