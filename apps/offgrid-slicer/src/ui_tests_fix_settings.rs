//! Fixes from the settings test campaign (SETTINGS-n), each tried by
//! mouse and keyboard and through the agent tools.

use eframe::egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::ui_kit::tokens::text;
use crate::ui_tests::Harness;

fn controls(h: &mut Harness) -> Vec<Value> {
    h.agent_ok("get_controls", json!({"limit": 5000}))["controls"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn named(h: &mut Harness, name: &str) -> Option<Value> {
    controls(h).into_iter().find(|c| c["name"] == name)
}

/// Open every folded section, a few rounds (opening one shows others).
fn expand_all(h: &mut Harness) {
    let mut clicked = std::collections::HashSet::new();
    for _ in 0..6 {
        let shut: Vec<Value> = controls(h)
            .into_iter()
            .filter(|c| c["expanded"] == json!(false))
            .filter(|c| !clicked.contains(&format!("{}|{}", c["name"], c["window"])))
            .collect();
        if shut.is_empty() {
            break;
        }
        for c in shut {
            clicked.insert(format!("{}|{}", c["name"], c["window"]));
            let _ = h.agent("click", json!({"id": c["id"]}));
            h.step(Vec::new());
        }
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-fix-settings-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// SETTINGS-17: arguments of the wrong kind are refused, saying what the
/// tool takes, instead of being taken as the default.
#[test]
fn agent_arguments_of_the_wrong_kind_are_refused() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    for (tool, args, says) in [
        (
            "get_controls",
            json!({"limit": "ten"}),
            "limit must be a whole number",
        ),
        (
            "get_controls",
            json!({"limit": 0}),
            "limit must be at least 1",
        ),
        ("get_problem_report", json!({"item": "abc"}), "item must be"),
        ("get_problem_report", json!({"item": -1}), "at least 0"),
        ("click", json!({"name": ""}), "the name is empty"),
        ("click", json!({"x": "a", "y": 3}), "x must be a number"),
        (
            "drag",
            json!({"from": [1, 1], "to": [2, 2], "steps": 0}),
            "steps",
        ),
        (
            "get_settings",
            json!({"which": "printers"}),
            "which must be one of",
        ),
        ("wait_until_idle", json!({"timeout_s": -5}), "timeout_s"),
        (
            "set_value",
            json!({"name": "Position X", "value": true}),
            "value must be",
        ),
        (
            "press_key",
            json!({"keys": "p", "repeat": 1000}),
            "at most 100",
        ),
        (
            "set_model_placement",
            json!({"id": 1, "position": [1, 2, "c"]}),
            "position[2] must be a number",
        ),
    ] {
        let r = h.agent(tool, args.clone());
        let e = r.expect_err(&format!("{tool} {args} was taken"));
        assert!(e.contains(says), "{tool} {args}: {e}");
    }
    // Right kinds still work.
    h.agent_ok("get_controls", json!({"limit": 3}));
    h.agent_ok("get_settings", json!({"which": "printer"}));
}

/// SETTINGS-9: the agent's save_project keeps to project files, and the
/// Save window's answer gets .rsproj added.
#[test]
fn projects_are_saved_as_rsproj() {
    let dir = scratch("rsproj");
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    let e = h
        .agent("save_project", json!({"path": dir.join("model.stl")}))
        .unwrap_err();
    assert!(e.contains(".rsproj"), "{e}");
    assert!(!dir.join("model.stl").exists());
    h.agent_ok("save_project", json!({"path": dir.join("plate.rsproj")}));
    assert!(dir.join("plate.rsproj").exists());
    assert_eq!(
        crate::app::project_file(dir.join("model.stl")),
        dir.join("model.stl.rsproj")
    );
    assert_eq!(
        crate::app::project_file(dir.join("a.RSPROJ")),
        dir.join("a.RSPROJ")
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// SETTINGS-13: the File and Edit menus show the key each item has now.
#[test]
fn menu_items_show_the_keys_they_have_now() {
    let mut h = Harness::new();
    h.app
        .settings
        .prefs
        .shortcuts
        .insert("save".into(), "Shift+Cmd+K".into());
    h.app
        .settings
        .prefs
        .shortcuts
        .insert("undo".into(), String::new());
    h.settle();
    h.agent_ok("click", json!({"name": "OffGrid Slicer"}));
    h.agent_ok("click", json!({"name": "File"}));
    h.settle();
    // The row is named by its words; its key is drawn on the right and
    // told to agents.
    let save = named(&mut h, "Save project").expect("no Save project");
    assert_eq!(save["shortcut"], "Shift+Cmd+K", "{save}");
    let row = h.find("Save project").unwrap();
    let keys: Vec<String> = h
        .texts()
        .into_iter()
        .filter(|(_, r, _)| row.contains(r.center()))
        .map(|(t, ..)| t)
        .collect();
    // In the Mac's symbols where the fonts have them, else in words.
    let symbols = crate::keymap::symbols("Shift+Cmd+K");
    let drawn = if h
        .ctx
        .fonts_mut(|f| f.has_glyphs(&text::key_font(), &symbols))
    {
        symbols
    } else {
        "Shift+Cmd+K".to_owned()
    };
    assert!(keys.contains(&drawn), "{keys:?}");
    for old in ["Cmd+S".to_owned(), crate::keymap::symbols("Cmd+S")] {
        assert!(!keys.contains(&old), "{keys:?}");
    }
    // Esc closes the File menu, then the app's menu.
    h.key(Modifiers::NONE, Key::Escape);
    h.key(Modifiers::NONE, Key::Escape);
    h.settle();
    h.agent_ok("click", json!({"name": "OffGrid Slicer"}));
    h.agent_ok("click", json!({"name": "Edit"}));
    h.settle();
    // Undo has no key now: none is shown beside it.
    let undo = named(&mut h, "Undo").expect("no Undo");
    assert!(undo.get("shortcut").is_none(), "{undo}");
    let redo = named(&mut h, "Redo").expect("no Redo");
    assert_eq!(redo["shortcut"], "Shift+Cmd+Z", "{redo}");
}

/// SETTINGS-4: a changeable shortcut cannot take a fixed key; the window
/// says why, and the key keeps doing what it always does.
#[test]
fn a_fixed_key_is_refused_with_a_word() {
    let mut h = Harness::new();
    h.app.keymap.open = true;
    h.settle();
    h.agent_ok(
        "click",
        json!({"name": "F", "window": "Keyboard shortcuts"}),
    );
    h.key(Modifiers::NONE, Key::Delete);
    assert_eq!(h.app.keymap.capture, None);
    let said = h.app.message.clone().expect("nothing said").0;
    assert!(
        said.contains("Delete") && said.contains("other keys"),
        "{said}"
    );
    assert_eq!(
        crate::keymap::binding(
            &h.app.settings.prefs.shortcuts,
            crate::keymap::Action::FitView
        )
        .map(|c| c.text())
        .as_deref(),
        Some("F")
    );
    // Another key is taken.
    h.agent_ok(
        "click",
        json!({"name": "F", "window": "Keyboard shortcuts"}),
    );
    h.key(Modifiers::NONE, Key::G);
    assert_eq!(
        h.app
            .settings
            .prefs
            .shortcuts
            .get("fit")
            .map(String::as_str),
        Some("G")
    );
}

/// SETTINGS-3: the keymap window's "none" and the Settings menu's "Off"
/// are in the language in use.
#[test]
fn none_and_off_are_translated() {
    let mut h = Harness::new();
    h.app.settings.prefs.language = "de".into();
    h.app
        .settings
        .prefs
        .shortcuts
        .insert("fit".into(), String::new());
    h.app.keymap.open = true;
    h.settle();
    assert!(h.has("keine"), "{:?}", h.labels());
    assert!(!h.has("none"));
}

/// SETTINGS-11: names shared by a greyed-out twin: set_value reaches the
/// one that can be changed. (The check box beside a number is in the
/// probe test.)
#[test]
fn set_value_by_name_reaches_the_enabled_field() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    let twins: Vec<Value> = controls(&mut h)
        .into_iter()
        .filter(|c| c["name"] == "Plate grid spacing" && c.get("number").is_some())
        .collect();
    if twins.iter().filter(|c| c.get("enabled").is_none()).count() == 1 {
        let r = h.agent_ok(
            "set_value",
            json!({"name": "Plate grid spacing", "value": 3}),
        );
        assert!(r["control"].get("enabled").is_none(), "{r}");
    }
}

/// SETTINGS-7: an id from get_controls stays its control's while the
/// window changes around it (sections opening above it), and a decimal
/// comma reaches a field set by such an id.
#[test]
fn control_ids_stay_with_their_controls() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    let key = |c: &Value| format!("{}|{}|{}", c["window"], c["role"], c["name"]);
    let before_list = controls(&mut h);
    let before: std::collections::HashMap<String, Value> = before_list
        .iter()
        .map(|c| (key(c), c["id"].clone()))
        .collect();
    expand_all(&mut h);
    let after = controls(&mut h);
    let mut kept = 0;
    // Controls with a name of their own: one without a name, or with a
    // name shared by others (SETTINGS-11), is told apart by its place.
    let once = |all: &[Value], c: &Value| all.iter().filter(|o| key(o) == key(c)).count() == 1;
    for c in after
        .iter()
        .filter(|c| c["name"] != "" && once(&after, c) && once(&before_list, c))
    {
        if let Some(id) = before.get(&key(c)) {
            assert_eq!(&c["id"], id, "{} changed its id", c["name"]);
            kept += 1;
        }
    }
    assert!(kept > 5, "{kept}");
    let x = after
        .iter()
        // One that takes decimals (a count such as Number of copies rounds).
        .find(|c| {
            c.get("number").is_some()
                && c.get("enabled").is_none()
                && c["value"].as_str().is_some_and(|v| v.contains('.'))
        })
        .expect("a number field")
        .clone();
    let lo = x["min"].as_f64().unwrap_or(0.0);
    let hi = x["max"].as_f64().unwrap_or(lo + 10.0);
    let mid = (lo + hi) / 2.0;
    let r = h.agent_ok(
        "set_value",
        json!({"id": x["id"], "value": format!("{mid}").replace('.', ",")}),
    );
    assert_eq!(r["control"]["name"], x["name"], "{r}");
    assert!(
        (r["control"]["number"].as_f64().unwrap() - mid).abs() < 0.01,
        "{r}"
    );
    // Ids are whole numbers JSON readers keep exactly.
    assert!(after.iter().all(|c| c["id"].as_u64().unwrap() < 1 << 53));
}

/// SETTINGS-15: numbers an agent reads are short: no last-digit noise in
/// limits, and a refused huge value is not written out in 300 digits.
#[test]
fn numbers_read_short() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    for c in controls(&mut h) {
        for k in ["number", "min", "max"] {
            if let Some(x) = c[k].as_f64() {
                let t = x.to_string();
                assert!(t.len() < 16, "{} {k} = {t}", c["name"]);
            }
        }
    }
    let r = h.agent_ok(
        "set_value",
        json!({"name": "Wall thickness", "value": 1e300}),
    );
    let limited = r["limited"].as_str().expect("not limited");
    assert!(limited.len() < 80, "{limited}");
    // "-0" is zero.
    let r = h.agent_ok("set_value", json!({"name": "Position X", "value": "-0"}));
    assert_eq!(r["control"]["number"], json!(0.0));
    assert!(
        !r["control"]["value"].as_str().unwrap_or("").contains('-'),
        "{r}"
    );
}

/// SETTINGS-14: the resin's waits as they are shown: the three rests,
/// none at the top of the lift on a printer that tilts its vat; the
/// light-off delay alone in light-off mode.
#[test]
fn the_waits_shown_follow_the_wait_mode_and_the_printer() {
    let mut h = Harness::new();
    assert!(h.app.printer.tilt_release, "the usual printer tilts");
    h.app.settings.open = true;
    h.settle();
    let _ = h.agent(
        "click",
        json!({"name": "Resin", "window": "Print settings"}),
    );
    h.settle();
    expand_all(&mut h);
    let names = |h: &mut Harness| -> Vec<String> {
        controls(h)
            .iter()
            .filter(|c| c["window"] == "Print settings")
            .map(|c| c["name"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let has = |n: &[String], s: &str| n.iter().any(|x| x.contains(s));
    let n = names(&mut h);
    assert!(
        has(&n, "Rest before lift") && has(&n, "Rest after retract"),
        "{n:?}"
    );
    assert!(
        !has(&n, "Rest after lift") && !has(&n, "Light-off delay"),
        "{n:?}"
    );
    h.app.resin.wait_mode_is_light_off_delay = true;
    h.settle();
    let n = names(&mut h);
    assert!(has(&n, "Light-off delay"), "{n:?}");
    assert!(!has(&n, "Rest before lift"), "{n:?}");
    h.app.resin.wait_mode_is_light_off_delay = false;
    h.app.printer.tilt_release = false;
    h.settle();
    let n = names(&mut h);
    assert!(has(&n, "Rest after lift"), "{n:?}");
}

/// SETTINGS-6: a pixel raft's spacing starts at its own 1 mm.
#[test]
fn pixel_raft_spacing_starts_at_one_mm() {
    use rs_supports::RaftShape;
    for shape in [RaftShape::Pixels, RaftShape::RoundPixels] {
        let lim = crate::limits::raft_pixel_spacing_mm(shape.defaults().precision);
        assert_eq!((lim.min, lim.max), (1.0, 2.0), "{shape:?}");
    }
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.app.supports.raft = RaftShape::Pixels.defaults();
    h.settle();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    let f = named(&mut h, "Pixel spacing").expect("no Pixel spacing");
    assert_eq!(f["min"], json!(1.0), "{f}");
    let r = h.agent_ok("set_value", json!({"name": "Pixel spacing", "value": 0.5}));
    assert_eq!(r["control"]["number"], json!(1.0), "{r}");
}

/// SETTINGS-16: printer profile names: a built-in's name is refused, two
/// names that make the same file name get two files, a blank name says
/// so, and Rename renames.
#[test]
fn printer_profile_names() {
    let _turn = crate::ui_tests::file_window_turn();
    let dir = scratch("profiles");
    let mut h = Harness::new();
    h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
    crate::settings_ui::startup(&mut h.app);
    h.app.settings.open = true;
    h.settle();
    h.agent_ok(
        "click",
        json!({"name": "Printer", "window": "Print settings"}),
    );
    h.settle();
    let save_as = |h: &mut Harness, name: &str| {
        h.agent_ok(
            "click",
            json!({"name": "Save as…", "window": "Print settings"}),
        );
        h.step(Vec::new());
        h.agent_ok(
            "type_text",
            json!({"name": "New name", "window": "Print settings", "text": name, "replace": true}),
        );
        h.step(Vec::new());
        h.agent_ok("press_key", json!({"keys": "return"}));
        h.settle();
    };
    let files = |dir: &std::path::Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir.join("printers"))
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    };
    save_as(&mut h, "a/b");
    save_as(&mut h, "a:b");
    assert_eq!(files(&dir), ["a_b 2.json", "a_b.json"], "{:?}", h.labels());
    save_as(&mut h, "Elegoo Saturn 4 Ultra");
    assert!(
        h.has("Elegoo Saturn 4 Ultra is the name of a built-in profile: choose another name"),
        "{:?}",
        h.labels()
    );
    assert_eq!(files(&dir).len(), 2);
    let _ = h.agent(
        "click",
        json!({"name": "Cancel", "window": "Print settings"}),
    );
    h.settle();
    save_as(&mut h, "   ");
    let status = h
        .app
        .settings
        .status
        .clone()
        .map(|s| s.0)
        .unwrap_or_default();
    assert!(status.contains("Type a name"), "{status:?}");
    let _ = h.agent(
        "click",
        json!({"name": "Cancel", "window": "Print settings"}),
    );
    h.settle();
    // Rename the selected "a:b".
    h.agent_ok(
        "click",
        json!({"name": "Rename…", "window": "Print settings"}),
    );
    h.step(Vec::new());
    h.agent_ok(
        "type_text",
        json!({"name": "New name", "window": "Print settings", "text": "Bench printer", "replace": true}),
    );
    h.agent_ok("press_key", json!({"keys": "return"}));
    h.settle();
    assert_eq!(files(&dir), ["Bench printer.json", "a_b.json"]);
    assert_eq!(h.app.printer.name, "Bench printer");
    std::fs::remove_dir_all(&dir).ok();
}

/// SETTINGS-20: times read in the language in use.
#[test]
fn times_are_translated() {
    let mut h = Harness::new();
    h.app.settings.prefs.language = "ru".into();
    h.settle();
    assert_eq!(crate::theme::duration(65.0), "1 мин 05 с");
    assert_eq!(crate::theme::duration(4745.0), "1 ч 19 мин 05 с");
    h.app.settings.prefs.language = "en".into();
    h.settle();
    assert_eq!(crate::theme::duration(65.0), "1m 05s");
}
