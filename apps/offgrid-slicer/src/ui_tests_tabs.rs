//! Project tabs across the top, each a whole project, and the layout
//! around them: the steps and the printer chip at the top of the right
//! panel, 3D Printer, Import and Library in the left strip, a thin status
//! bar that does not repeat the panels.

use std::path::{Path, PathBuf};

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;

use crate::app::Screen;
use crate::tabs::MAX_TABS;
use crate::ui_kit::tokens::space;
use crate::ui_tests::Harness;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rs-tabs-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn button(h: &mut Harness, pos: Pos2, button: PointerButton, pressed: bool) {
    h.step(vec![Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }]);
}

fn right_click_at(h: &mut Harness, pos: Pos2) {
    h.step(vec![Event::PointerMoved(pos)]);
    button(h, pos, PointerButton::Secondary, true);
    button(h, pos, PointerButton::Secondary, false);
    h.step(Vec::new());
}

fn drag(h: &mut Harness, a: Pos2, b: Pos2) {
    h.step(vec![Event::PointerMoved(a)]);
    button(h, a, PointerButton::Primary, true);
    for k in 1..=8 {
        h.step(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 8.0))]);
    }
    button(h, b, PointerButton::Primary, false);
    h.step(Vec::new());
}

fn hover_at(h: &mut Harness, pos: Pos2) {
    h.step(vec![Event::PointerMoved(pos)]);
    h.step(Vec::new());
}

fn names(h: &Harness) -> Vec<String> {
    (0..h.app.tabs.count())
        .map(|i| crate::tabs::name(&h.app, i))
        .collect()
}

/// The first model's height on the open tab's plate.
fn height(h: &Harness) -> f64 {
    h.app.scene.bounds().max.z
}

/// A tab keeps its own models, undo steps and step: a new tab starts
/// empty, and going back finds everything as it was left.
#[test]
fn each_tab_keeps_its_own_project() {
    let mut h = Harness::new();
    assert_eq!(names(&h), ["Project 1"]);
    // Each block added as an undo step, as an import is.
    h.app.checkpoint();
    h.add_block([10.0, 10.0, 10.0]);
    h.click("2  Preview");
    h.settle();
    assert!(h.app.sliced.is_some());

    h.click("New tab");
    assert_eq!(names(&h), ["Project 1", "Project 2"]);
    assert_eq!(h.app.tabs.current, 1);
    assert!(h.app.scene.objects.is_empty(), "a new tab starts empty");
    assert!(h.app.sliced.is_none());
    assert_eq!(h.app.screen, Screen::Prepare);
    h.app.checkpoint();
    h.add_block([20.0, 20.0, 30.0]);
    h.app.checkpoint();
    h.add_block([5.0, 5.0, 5.0]);
    assert_eq!(h.app.scene.objects.len(), 2);

    // Back to the first: its block, its slice, its step.
    h.click("Project 1 •");
    assert_eq!(h.app.tabs.current, 0);
    assert_eq!(h.app.scene.objects.len(), 1);
    assert!((height(&h) - 10.0).abs() < 1e-6);
    assert_eq!(h.app.screen, Screen::Preview);
    assert!(h.app.sliced.is_some());
    // Undo is the tab's own: it takes away this tab's block only.
    h.app.undo();
    assert!(h.app.scene.objects.is_empty());
    h.app.redo();

    h.click("Project 2 •");
    assert_eq!(h.app.scene.objects.len(), 2);
    assert!((height(&h) - 30.0).abs() < 1e-6);
    h.app.undo();
    assert_eq!(h.app.scene.objects.len(), 1, "the second tab's last block");
    assert!((height(&h) - 30.0).abs() < 1e-6);
}

/// At most eight tabs: the + turns off and Cmd+T says why.
#[test]
fn tabs_stop_at_the_most_there_can_be() {
    let mut h = Harness::new();
    for _ in 1..MAX_TABS {
        h.key(Modifiers::COMMAND, Key::T);
    }
    assert_eq!(h.app.tabs.count(), MAX_TABS);
    h.click("New tab");
    h.key(Modifiers::COMMAND, Key::T);
    assert_eq!(h.app.tabs.count(), MAX_TABS);
    let (m, err) = h.app.message.clone().unwrap();
    assert!(err && m.contains("8 tabs are open"), "{m}");
    // Every tab still has room to show its name.
    let tabs: Vec<_> = (1..=MAX_TABS)
        .map(|n| h.find(&format!("Project {n}")).unwrap())
        .collect();
    for w in tabs.windows(2) {
        assert!(w[0].right() <= w[1].left(), "{w:?}");
    }
    assert!(tabs[MAX_TABS - 1].right() < h.screen.x);
}

/// Keys: Cmd+T opens a tab, Ctrl+Tab and Ctrl+Shift+Tab go round them,
/// Ctrl+1 and Ctrl+9 go to the first and last, Cmd+W closes one; Cmd+T
/// no longer tags supports, which Option+T does.
#[test]
fn tabs_work_from_the_keyboard() {
    let mut h = Harness::new();
    h.key(Modifiers::COMMAND, Key::T);
    h.key(Modifiers::COMMAND, Key::T);
    assert_eq!((h.app.tabs.count(), h.app.tabs.current), (3, 2));
    h.key(Modifiers::CTRL, Key::Tab);
    assert_eq!(h.app.tabs.current, 0, "past the last, the first");
    h.key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
    assert_eq!(h.app.tabs.current, 2);
    h.key(Modifiers::CTRL, Key::Num1);
    assert_eq!(h.app.tabs.current, 0);
    h.key(Modifiers::CTRL, Key::Num9);
    assert_eq!(h.app.tabs.current, 2);
    h.key(Modifiers::COMMAND, Key::W);
    assert_eq!(h.app.tabs.count(), 2);
    assert_eq!(h.app.tabs.current, 1, "the tab on its left opens");
    // The keymap: New tab and Close tab can be changed; Tag moved.
    let keys = &h.app.settings.prefs.shortcuts;
    use crate::keymap::{Action, key_text};
    assert_eq!(key_text(keys, Action::NewTab), "Cmd+T");
    assert_eq!(key_text(keys, Action::CloseTab), "Cmd+W");
    assert_eq!(key_text(keys, Action::Tag), "Option+T");
}

/// Closing a tab with unsaved changes asks: Cancel keeps it, Don't save
/// closes it. An empty or saved tab closes at once; closing the last tab
/// leaves an empty one.
#[test]
fn closing_a_tab_asks_about_unsaved_work() {
    let mut h = Harness::new();
    h.click("New tab");
    h.add_block([10.0, 10.0, 10.0]);
    h.click("Close Project 2");
    assert!(h.has("Save changes before closing the tab?"));
    assert!(h.has("Project 2 has changes that are not saved in a project."));
    h.click("Cancel");
    assert_eq!(h.app.tabs.count(), 2);
    h.click("Close Project 2");
    h.click("Don't save");
    assert_eq!(h.app.tabs.count(), 1);
    assert!(h.app.scene.objects.is_empty(), "Project 1 is open again");

    // A saved tab closes without asking.
    let dir = scratch("close");
    h.click("New tab");
    h.add_block([10.0, 10.0, 10.0]);
    h.agent_ok("save_project", json!({"path": dir.join("parts.rsproj")}));
    assert_eq!(names(&h), ["Project 1", "parts"], "named after its file");
    h.click("Close parts");
    assert!(!h.has("Save changes before closing the tab?"));
    assert_eq!(names(&h), ["Project 1"]);

    // The last tab: an empty one takes its place.
    h.add_block([10.0, 10.0, 10.0]);
    h.click("Close Project 1");
    h.click("Don't save");
    assert_eq!(h.app.tabs.count(), 1);
    assert!(h.app.scene.objects.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// Rename from a tab's right-click menu: typing and Enter keeps the name,
/// an empty name gives back the default one.
#[test]
fn a_tab_is_renamed_in_place() {
    let mut h = Harness::new();
    let tab = h.find("Project 1").unwrap();
    right_click_at(&mut h, tab.center());
    h.click("Rename tab");
    assert!(h.has("Tab name"));
    h.key(Modifiers::COMMAND, Key::A);
    h.type_text("Chess set");
    h.key(Modifiers::NONE, Key::Enter);
    assert_eq!(names(&h), ["Chess set"]);
    assert!(h.has("Chess set"));
    // The window is called after the open tab.
    crate::tabs::rename(&mut h.app, 0, "  ");
    assert_eq!(names(&h), ["Project 1"]);
}

/// Dragging a tab past another moves it; it stays open.
#[test]
fn a_tab_is_dragged_to_another_place() {
    let mut h = Harness::new();
    h.click("New tab");
    h.click("New tab");
    h.click("Project 1");
    let from = h.find("Project 1").unwrap().center();
    let to = h.find("Project 3").unwrap().right_center() + eframe::egui::vec2(-4.0, 0.0);
    drag(&mut h, from, to);
    assert_eq!(names(&h), ["Project 2", "Project 3", "Project 1"]);
    assert_eq!(h.app.tabs.current, 2, "the dragged tab stays open");
}

/// Save, Save As and Cmd+S are the open tab's; opening a project while
/// the tab has models opens it in a tab of its own, models go onto the
/// open tab.
#[test]
fn saving_and_opening_are_per_tab() {
    let dir = scratch("open");
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    let first = dir.join("first.rsproj");
    h.agent_ok("save_project", json!({"path": first}));
    h.click("New tab");
    assert!(h.app.project_path.is_none(), "the new tab has no file yet");
    h.add_block([4.0, 4.0, 4.0]);
    assert!(crate::tabs::unsaved(&h.app, 1));
    assert!(!crate::tabs::unsaved(&h.app, 0));

    // Opening a project here, with models on the plate: a new tab.
    h.app.open_paths(&h.ctx.clone(), vec![first.clone()]);
    h.settle();
    assert_eq!(names(&h), ["first", "Project 2", "first"]);
    assert_eq!(h.app.tabs.current, 2);
    assert_eq!(h.app.scene.objects.len(), 1);
    // On an empty tab it opens right there.
    h.click("New tab");
    h.app.open_paths(&h.ctx.clone(), vec![first.clone()]);
    h.settle();
    assert_eq!(h.app.tabs.count(), 4);
    assert_eq!(h.app.project_path.as_deref(), Some(first.as_path()));

    // Model files go onto the open tab.
    let stl = dir.join("cube.stl");
    let cube = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(3.0, 3.0, 3.0));
    let mut bytes = Vec::new();
    rs_mesh::io::stl::write_stl_binary(&cube, &mut bytes).unwrap();
    std::fs::write(&stl, bytes).unwrap();
    h.click("Project 2 •");
    h.app.open_paths(&h.ctx.clone(), vec![stl]);
    h.settle();
    assert_eq!(h.app.tabs.count(), 4);
    assert_eq!(h.app.scene.objects.len(), 2);
    std::fs::remove_dir_all(&dir).ok();
}

/// Closing the window with unsaved work in a tab that is not open opens
/// that tab and asks about it.
#[test]
fn quitting_asks_about_every_tab() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.click("New tab");
    assert!(!h.close_window());
    h.step(Vec::new());
    assert_eq!(h.app.tabs.current, 0, "the tab with changes opened");
    assert!(h.has("Save changes before closing?"));
    assert!(h.has("Project 1 has changes that are not saved in a project."));
    h.click("Don't save");
    assert!(h.window_closes());
}

/// Agents: the tabs tool lists, opens, adds, renames, moves and closes
/// tabs, and refuses to drop unsaved work without discard; get_state says
/// which tab is open.
#[test]
fn agents_work_the_tabs() {
    let mut h = Harness::new();
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(
        state["tab"],
        json!({"number": 1, "name": "Project 1", "of": 1})
    );
    let v = h.agent_ok("tabs", json!({"action": "new"}));
    assert_eq!(v["open"], 2);
    assert_eq!(v["tabs"][1]["empty"], true);
    h.add_block([10.0, 10.0, 10.0]);
    let v = h.agent_ok("tabs", json!({"action": "rename", "name": "Minis"}));
    assert_eq!(v["tabs"][1]["name"], "Minis");
    assert_eq!(v["tabs"][1]["unsaved"], true);
    let v = h.agent_ok("tabs", json!({"action": "move", "tab": 2, "to": 1}));
    assert_eq!(v["tabs"][0]["name"], "Minis");
    assert_eq!(v["open"], 1);
    let v = h.agent_ok("tabs", json!({"action": "open", "tab": 2}));
    assert_eq!(v["open"], 2);
    assert_eq!(
        h.agent_ok("get_state", json!({}))["tab"]["name"],
        "Project 1"
    );
    let e = h
        .agent("tabs", json!({"action": "close", "tab": 1}))
        .unwrap_err();
    assert!(e.contains("unsaved changes"), "{e}");
    let v = h.agent_ok(
        "tabs",
        json!({"action": "close", "tab": 1, "discard": true}),
    );
    assert_eq!(v["tabs"].as_array().unwrap().len(), 1);
    assert!(
        h.agent("tabs", json!({"action": "open", "tab": 5}))
            .is_err()
    );
    for _ in 1..MAX_TABS {
        h.agent_ok("tabs", json!({"action": "new"}));
    }
    assert!(h.agent("tabs", json!({"action": "new"})).is_err());
}

/// The plates of every tab come back: reopened at the next start, and
/// restored after a crash, each in its own tab with its name.
#[test]
fn every_tab_comes_back() {
    let dir = scratch("session");
    let start = |dir: &Path| {
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.to_path_buf()));
        h.settle();
        h
    };
    let mut h = start(&dir);
    h.add_block([10.0, 10.0, 10.0]);
    h.click("New tab");
    h.click("New tab");
    h.add_block([20.0, 20.0, 20.0]);
    h.add_block([2.0, 2.0, 2.0]);
    crate::tabs::rename(&mut h.app, 2, "Big one");
    crate::tabs::switch(&mut h.app, 0);
    crate::settings_ui::clean_exit(&mut h.app);

    let mut next = start(&dir);
    assert!(
        next.has(
            "The 2 tabs that were open when OffGrid Slicer last closed, less than a minute ago."
        )
    );
    next.click("Reopen");
    assert_eq!(
        names(&next),
        ["Project 1", "Big one"],
        "the empty tab is not kept"
    );
    assert_eq!(next.app.tabs.current, 0);
    assert_eq!(next.app.scene.objects.len(), 1);
    crate::tabs::switch(&mut next.app, 1);
    assert_eq!(next.app.scene.objects.len(), 2);

    // A crash: the recovery copy holds both tabs.
    crate::settings_ui::autosave_due(&mut next.app);
    for _ in 0..500 {
        next.step(Vec::new());
        if dir.join("recovery-tabs.json").exists() && dir.join("recovery-2.rsproj").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    next.settle();
    assert!(dir.join("recovery-2.rsproj").exists());
    drop(next);
    let mut after = start(&dir);
    assert!(
        after.has("A copy of the plates in 2 tabs was saved automatically less than a minute ago.")
    );
    after.click("Restore");
    assert_eq!(names(&after), ["Project 1", "Big one"]);
    assert_eq!(after.app.tabs.current, 1);
    assert_eq!(after.app.scene.objects.len(), 2);
    assert!(after.app.project_path.is_none(), "a copy: Save asks where");
    std::fs::remove_dir_all(&dir).ok();
}

/// The layout: the title bar holds the menus and the tabs; the steps and
/// the printer chip are at the top of the right panel, always; 3D
/// Printer, Import and Library are in the left strip; no object list; the
/// status bar is one thin row and leaves the print time to the panels.
#[test]
fn the_layout_is_clean() {
    let mut h = Harness::new();
    let tab = h.find("Project 1").unwrap();
    let file = h.find("OffGrid Slicer").unwrap();
    assert!(
        (tab.center().y - file.center().y).abs() < 4.0,
        "tabs beside the menus"
    );
    assert!(tab.left() > file.right());
    let view = h.app.view_rect.unwrap();
    assert!(
        view.top() - tab.bottom() < 8.0 + f32::from(space::VIEW_INSET),
        "no tool bar between: {view:?}"
    );

    for step in ["1  Prepare", "2  Preview"] {
        let r = h.find(step).unwrap();
        assert!(r.left() >= view.right(), "{step} in the right panel");
    }
    let chip = h.find("Printer and resin details").unwrap();
    let prepare = h.find("1  Prepare").unwrap();
    assert!(
        chip.bottom() <= prepare.top(),
        "the printer above the steps"
    );
    assert!(chip.top() < view.top() + 20.0, "at the very top");
    for left in ["3D Printer", "Import", "Library"] {
        let r = h.find(left).unwrap();
        assert!(
            r.right() <= view.left() + 1.0,
            "{left} in the left strip: {r:?}"
        );
    }
    h.click("3D Printer");
    assert_eq!(h.app.screen, Screen::Printer);
    assert!(h.has("Printer and resin details"), "still in sight");
    h.click("1  Prepare");

    // A model: the Objects list; its name in the Object section renames it.
    h.add_block([10.0, 10.0, 20.0]);
    let id = h.app.scene.objects[0].id;
    h.app.selected = Some(id);
    h.settle();
    assert!(h.has("Objects"), "{:?}", h.labels());
    assert!(
        h.has("Height") && h.has("Print time"),
        "the estimate is in the panel"
    );
    crate::rename::start(&mut h.app, crate::rename::Target::Model(id));
    h.settle();
    assert!(h.has("New name"));
    h.key(Modifiers::COMMAND, Key::A);
    h.type_text("Tower");
    h.key(Modifiers::NONE, Key::Enter);
    assert_eq!(h.app.scene.object(id).unwrap().name, "Tower");

    // Preview slices on arrival; the status bar does not repeat its time.
    h.key(Modifiers::COMMAND, Key::P);
    h.settle();
    assert_eq!(h.app.screen, Screen::Preview);
    let (m, _) = h.app.message.clone().unwrap();
    assert!(m.starts_with("Sliced ") && !m.contains("ml"), "{m}");
    // Supports are on the Prepare step: its strip has their tools.
    h.click("1  Prepare");
    assert!(h.has("Add supports tool"));
    let status = h.find(&m).unwrap();
    assert!(h.screen.y - status.top() < 30.0, "one thin row: {status:?}");
}

/// Pictures for a person to check, light and dark (`RS_UI_PICTURES`):
/// three tabs, a model, Prepare and Preview.
#[test]
fn pictures_of_tabs_and_panels() {
    for dark in [false, true] {
        let look = if dark { "dark" } else { "light" };
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_block([30.0, 20.0, 40.0]);
        h.agent_ok("tabs", json!({"action": "rename", "name": "Chess set"}));
        h.click("New tab");
        h.add_block([15.0, 15.0, 15.0]);
        h.click("New tab");
        h.click("Chess set •");
        h.app.selected = h.app.scene.objects.first().map(|o| o.id);
        h.settle();
        h.picture(&format!("tabs-prepare-{look}"));
        h.click("2  Preview");
        h.settle();
        h.picture(&format!("tabs-preview-{look}"));
        // Hovering a tab that is not open shows its ×.
        let r = h.find("Project 2 •").unwrap();
        hover_at(&mut h, r.center());
        h.picture(&format!("tabs-hover-{look}"));
    }
}
