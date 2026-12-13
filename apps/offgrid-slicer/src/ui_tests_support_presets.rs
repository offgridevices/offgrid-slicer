//! Support presets: the "Support preset" box in Prepare, by mouse and
//! keyboard and by the agent tool, kept between launches, in projects and
//! in files shared with friends.

use std::path::PathBuf;

use eframe::egui::{Key, Modifiers};
use rs_supports::SupportPreset;
use serde_json::json;

use crate::support_presets::{self as sp, Values};
use crate::ui_tests::Harness;

/// An empty settings folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rs-presets-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A window with a model on the plate, its settings in `dir`, started as
/// the app starts.
fn started(dir: &std::path::Path) -> Harness {
    let mut h = Harness::in_folder(Some(dir.to_path_buf()));
    crate::settings_ui::startup(&mut h.app);
    h.add_block([20.0, 20.0, 10.0]);
    h.settle();
    h
}

fn pictures(h: &mut Harness, name: &str) {
    h.reveal("Preset");
    for _ in 0..10 {
        h.step(Vec::new());
    }
    h.picture(&format!("presets-{name}"));
}

fn in_use(h: &Harness) -> Option<String> {
    h.app.supports.preset_in_use.clone()
}

fn mine(h: &Harness) -> Vec<String> {
    h.app
        .support_presets
        .saved
        .iter()
        .map(|p| p.name.clone())
        .collect()
}

/// A change to the automatic settings, as a person makes in the panel.
fn change_spacing(h: &mut Harness, mm: f64) {
    h.app.supports.auto.spacing_mm = mm;
    h.step(Vec::new());
}

/// Open the Preset list with the mouse.
fn open_list(h: &mut Harness) {
    h.reveal("Preset");
    // The row's label is "Preset"; the list beside it shows its choice.
    let label = h.find("Preset").expect("the Preset row");
    let r = h
        .widgets
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| (r.center().y - label.center().y).abs() < 12.0 && r.left() > label.right())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the Preset list");
    h.click_at(r.center());
}

/// The names agents see on controls whose name has `text` in it.
fn control_names(h: &mut Harness, text: &str) -> Vec<String> {
    let v = h.agent_ok("get_controls", json!({"text": text}));
    v["controls"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect()
}

/// Put `text` in the name field the box shows, in place of what it holds.
fn type_name(h: &mut Harness, text: &str) {
    h.agent_ok("set_value", json!({"name": "Preset name", "value": text}));
}

/// The built-in presets are in the list from the start; picking one gives
/// its values, and the box says nothing is changed.
#[test]
fn built_in_presets_are_there_and_pick() {
    let dir = folder("builtin");
    let mut h = started(&dir);
    assert_eq!(in_use(&h).as_deref(), Some("Medium"));
    assert!(h.has("Save as new preset…"), "{:?}", h.labels());
    assert!(!h.has("Modified"));
    open_list(&mut h);
    let names = control_names(&mut h, "Preset ");
    for name in ["Preset Light", "Preset Medium", "Preset Heavy"] {
        assert!(names.iter().any(|n| n == name), "{name} missing: {names:?}");
    }
    assert!(
        h.has("Your presets show here once saved"),
        "{:?}",
        h.labels()
    );
    pictures(&mut h, "list");
    h.agent_ok("click", json!({"name": "Preset Heavy"}));
    assert_eq!(in_use(&h).as_deref(), Some("Heavy"));
    assert!(Values::builtin(SupportPreset::Heavy).shown_in(&h.app.supports));
    assert_eq!(sp::modified(&h.app), Some(false));
    // Picking a type in Support type picks its built-in preset too.
    h.click("Light");
    assert_eq!(in_use(&h).as_deref(), Some("Light"));
    // Built-in presets stay as they are: no rename or delete, by mouse or
    // by agent.
    h.click("Preset actions");
    assert!(h.has("Rename…") && h.has("Delete…"), "{:?}", h.labels());
    h.click("Rename…");
    assert!(!h.has("Preset name"), "Rename is greyed out for Light");
    for (action, extra) in [
        ("delete", json!({})),
        ("rename", json!({"new_name": "Mine"})),
    ] {
        let mut p = json!({"action": action, "name": "Light"});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(h.agent("support_presets", p).is_err(), "{action}");
    }
    // A built-in name cannot name the person's own preset.
    assert!(
        h.agent(
            "support_presets",
            json!({"action": "save_new", "name": "heavy"})
        )
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A change shows as Modified; Reset support settings puts the preset's values
/// back; Save as new keeps them under a name, and Update preset saves
/// later changes into it.
#[test]
fn modify_reset_save_and_update() {
    let dir = folder("modify");
    let mut h = started(&dir);
    change_spacing(&mut h, 5.5);
    assert_eq!(sp::modified(&h.app), Some(true));
    assert!(
        h.has("Modified") && h.has("Reset support settings"),
        "{:?}",
        h.labels()
    );
    assert!(!h.has("Update preset"), "a built-in preset is not updated");
    pictures(&mut h, "modified");
    h.click("Reset support settings");
    assert_eq!(h.app.supports.auto.spacing_mm, 3.0);
    assert!(!h.has("Modified"));

    change_spacing(&mut h, 5.5);
    h.click("Save as new preset…");
    assert!(
        h.has("Preset name") && h.has("Save preset"),
        "{:?}",
        h.labels()
    );
    pictures(&mut h, "naming");
    // A name already taken by a built-in one is refused.
    type_name(&mut h, "Medium");
    h.click("Save preset");
    assert!(mine(&h).is_empty());
    type_name(&mut h, "Minis");
    h.click("Save preset");
    assert_eq!(mine(&h), vec!["Minis".to_string()]);
    assert_eq!(in_use(&h).as_deref(), Some("Minis"));
    assert_eq!(sp::modified(&h.app), Some(false));
    assert!(!h.has("Preset name"), "the name field closes");
    // Kept in the settings folder at once.
    let on_disk = sp::load(&sp::file_in(&dir)).unwrap();
    assert_eq!(on_disk[0].values.auto.spacing_mm, 5.5);

    change_spacing(&mut h, 6.0);
    assert!(h.has("Update preset"), "{:?}", h.labels());
    h.click("Update preset");
    assert_eq!(sp::modified(&h.app), Some(false));
    let on_disk = sp::load(&sp::file_in(&dir)).unwrap();
    assert_eq!(on_disk[0].values.auto.spacing_mm, 6.0);
    // Another preset and back: the saved values return.
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Heavy"}),
    );
    assert_eq!(h.app.supports.auto.spacing_mm, 2.5);
    open_list(&mut h);
    h.agent_ok("click", json!({"name": "Preset Minis"}));
    assert_eq!(in_use(&h).as_deref(), Some("Minis"));
    assert_eq!(h.app.supports.auto.spacing_mm, 6.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rename, duplicate and delete the person's own presets from Preset
/// actions.
#[test]
fn rename_duplicate_and_delete() {
    let dir = folder("rename");
    let mut h = started(&dir);
    change_spacing(&mut h, 4.5);
    h.agent_ok(
        "support_presets",
        json!({"action": "save_new", "name": "Minis"}),
    );

    // By keyboard: the name field has the keyboard as it opens; Return
    // renames.
    h.click("Preset actions");
    h.click("Rename…");
    h.key(Modifiers::COMMAND, Key::A);
    h.type_text("Tiny minis");
    h.key(Modifiers::NONE, Key::Enter);
    assert_eq!(mine(&h), vec!["Tiny minis".to_string()]);
    assert_eq!(in_use(&h).as_deref(), Some("Tiny minis"));

    h.click("Preset actions");
    h.click("Duplicate…");
    pictures(&mut h, "duplicate");
    h.click("Save copy");
    assert_eq!(
        mine(&h),
        vec!["Tiny minis".to_string(), "Tiny minis copy".to_string()]
    );
    // Unchanged settings: the copy is in use.
    assert_eq!(in_use(&h).as_deref(), Some("Tiny minis copy"));

    h.click("Preset actions");
    h.click("Delete…");
    assert!(h.has("Delete preset"), "{:?}", h.labels());
    pictures(&mut h, "delete");
    h.click("Delete preset");
    assert_eq!(mine(&h), vec!["Tiny minis".to_string()]);
    // Its settings stay, as no preset's.
    assert_eq!(in_use(&h), None);
    assert_eq!(h.app.supports.auto.spacing_mm, 4.5);
    assert_eq!(sp::modified(&h.app), None);
    assert!(h.has("Save as new preset…"));
    // Cancel leaves a preset alone.
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Tiny minis"}),
    );
    h.click("Preset actions");
    h.click("Delete…");
    h.click("Cancel");
    assert_eq!(mine(&h), vec!["Tiny minis".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Presets and the preset in use (with its changes) are there again after
/// the app is quit and started.
#[test]
fn presets_survive_a_restart() {
    let dir = folder("restart");
    {
        let mut h = started(&dir);
        change_spacing(&mut h, 4.2);
        h.agent_ok(
            "support_presets",
            json!({"action": "save_new", "name": "Minis"}),
        );
        change_spacing(&mut h, 4.4);
        crate::settings_ui::clean_exit(&mut h.app);
    }
    let mut h = started(&dir);
    assert_eq!(mine(&h), vec!["Minis".to_string()]);
    assert_eq!(in_use(&h).as_deref(), Some("Minis"));
    assert_eq!(h.app.supports.auto.spacing_mm, 4.4);
    assert_eq!(sp::modified(&h.app), Some(true));
    assert!(h.has("Modified"), "{:?}", h.labels());
    // A new tab starts with them too.
    h.agent_ok("tabs", json!({"action": "new"}));
    h.step(Vec::new());
    assert_eq!(in_use(&h).as_deref(), Some("Minis"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Export a preset to a file, as a friend gets it, and import it on
/// another Mac: by the box's buttons (the file window answered as an agent
/// does) and by the agent tool.
#[test]
fn export_and_import() {
    let _turn = crate::ui_tests::file_window_turn();
    let mine_dir = folder("export-a");
    let friend_dir = folder("export-b");
    let file = mine_dir.join("Minis.json");
    {
        let mut h = started(&mine_dir);
        change_spacing(&mut h, 4.2);
        h.agent_ok(
            "support_presets",
            json!({"action": "save_new", "name": "Minis"}),
        );
        h.click("Preset actions");
        let said = h.agent_ok("click", json!({"name": "Export preset…"}));
        assert!(said.get("file_window").is_some(), "{said}");
        h.agent_ok("answer_file_window", json!({"paths": [file]}));
        assert!(file.is_file());
        // Built-in presets are in every copy: not exported.
        let p = json!({"action": "export", "names": ["Medium"], "path": mine_dir.join("m.json")});
        assert!(h.agent("support_presets", p).is_err());
    }
    let mut h = started(&friend_dir);
    h.click("Preset actions");
    h.agent_ok("click", json!({"name": "Import presets…"}));
    h.agent_ok("answer_file_window", json!({"paths": [file]}));
    assert_eq!(mine(&h), vec!["Minis".to_string()]);
    assert_eq!(h.app.support_presets.saved[0].values.auto.spacing_mm, 4.2);
    // Imported, not used: the settings in use stay.
    assert_eq!(in_use(&h).as_deref(), Some("Medium"));
    // The same file again adds nothing; a different "Minis" comes in
    // beside it.
    let again = h.agent_ok("support_presets", json!({"action": "import", "path": file}));
    assert_eq!(again["added"], json!([]), "{again}");
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Minis"}),
    );
    change_spacing(&mut h, 7.0);
    h.agent_ok("support_presets", json!({"action": "update"}));
    let got = h.agent_ok("support_presets", json!({"action": "import", "path": file}));
    assert_eq!(got["added"], json!(["Minis (imported)"]), "{got}");
    let _ = std::fs::remove_dir_all(&mine_dir);
    let _ = std::fs::remove_dir_all(&friend_dir);
}

/// A project keeps the preset and settings in use; opening it puts them
/// back, also where the preset is not saved.
#[test]
fn projects_remember_their_preset() {
    let dir = folder("project");
    let project = dir.join("plate.rsproj");
    {
        let mut h = started(&dir);
        change_spacing(&mut h, 4.2);
        h.agent_ok(
            "support_presets",
            json!({"action": "save_new", "name": "Minis"}),
        );
        h.agent_ok("save_project", json!({"path": project}));
    }
    // This Mac: Minis is in use again.
    let mut h = started(&dir);
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Heavy"}),
    );
    h.agent_ok(
        "open_files",
        json!({"paths": [project], "projects": "replace"}),
    );
    assert_eq!(in_use(&h).as_deref(), Some("Minis"));
    assert_eq!(h.app.supports.auto.spacing_mm, 4.2);
    // Another Mac without Minis: its settings, under no preset.
    let other = folder("project-other");
    let mut h = started(&other);
    h.agent_ok(
        "open_files",
        json!({"paths": [project], "projects": "replace"}),
    );
    assert_eq!(in_use(&h), None);
    assert_eq!(h.app.supports.auto.spacing_mm, 4.2);
    assert!(h.has("Save as new preset…"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// Everything the box does, by the agent tool, with get_state saying
/// which preset is in use.
#[test]
fn agents_work_presets() {
    let dir = folder("agent");
    let mut h = started(&dir);
    let list = h.agent_ok("support_presets", json!({}));
    assert_eq!(list["built_in"], json!(["Light", "Medium", "Heavy"]));
    assert_eq!(list["yours"], json!([]));
    assert_eq!(list["in_use"], json!("Medium"));
    assert_eq!(list["modified"], json!(false));
    change_spacing(&mut h, 3.3);
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["support_preset"]["modified"], json!(true));
    h.agent_ok("support_presets", json!({"action": "reset"}));
    assert_eq!(h.app.supports.auto.spacing_mm, 3.0);
    change_spacing(&mut h, 3.3);
    h.agent_ok(
        "support_presets",
        json!({"action": "save_new", "name": "Big parts"}),
    );
    let shown = h.agent_ok(
        "support_presets",
        json!({"action": "show", "name": "big parts"}),
    );
    assert_eq!(shown["preset"], json!("Big parts"));
    assert_eq!(shown["values"]["auto"]["spacing_mm"], json!(3.3));
    let r = h.agent_ok(
        "support_presets",
        json!({"action": "duplicate", "name": "Big parts"}),
    );
    assert_eq!(r["yours"], json!(["Big parts", "Big parts copy"]));
    h.agent_ok(
        "support_presets",
        json!({"action": "rename", "name": "Big parts copy", "new_name": "Busts"}),
    );
    h.agent_ok(
        "support_presets",
        json!({"action": "delete", "name": "Busts"}),
    );
    let out = dir.join("shared.json");
    h.agent_ok("support_presets", json!({"action": "export", "path": out}));
    assert_eq!(sp::load(&out).unwrap().len(), 1);
    // Same file again is refused unless overwrite is given.
    let p = json!({"action": "export", "path": out});
    assert!(h.agent("support_presets", p).is_err());
    let r = h.agent_ok("support_presets", json!({"action": "list"}));
    assert_eq!(r["yours"], json!(["Big parts"]));
    let _ = std::fs::remove_dir_all(&dir);
}
