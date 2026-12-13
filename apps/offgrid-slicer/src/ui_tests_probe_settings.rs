//! Probe (test/settings): settings, profiles, projects, the problems card,
//! shortcuts, agent parity and appearance, tried at their edges.

use eframe::egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::ui_tests::Harness;

/// Where probe notes go (a scratch file outside the repository).
fn out(name: &str, text: &str) {
    if let Ok(dir) = std::env::var("RS_PROBE_OUT") {
        std::fs::write(std::path::Path::new(&dir).join(name), text).unwrap();
    }
}

fn controls(h: &mut Harness) -> Vec<Value> {
    h.agent_ok("get_controls", json!({"limit": 5000}))["controls"]
        .as_array()
        .cloned()
        .unwrap_or_default()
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

fn is_number(c: &Value) -> bool {
    c.get("number").is_some() && c["role"] != "progress_indicator"
}

fn find_by_id(h: &mut Harness, id: &Value) -> Option<Value> {
    controls(h).into_iter().find(|c| &c["id"] == id)
}

/// Every number on screen, tried with values at and past its limits and
/// odd text; one line per surprise.
fn sweep(h: &mut Harness, context: &str, report: &mut String, skip: &[&str]) {
    let all = controls(h);
    let fields: Vec<Value> = all.iter().filter(|c| is_number(c)).cloned().collect();
    report.push_str(&format!("\n## {context}: {} number fields\n", fields.len()));
    let mut names = std::collections::HashMap::<String, usize>::new();
    for c in &all {
        let n = c["name"].as_str().unwrap_or("").trim().to_string();
        if n.is_empty() {
            report.push_str(&format!(
                "! UNNAMED {} {} in {}\n",
                c["role"], c["rect"], c["window"]
            ));
        }
        *names.entry(format!("{n}|{}", c["window"])).or_default() += 1;
    }
    for (n, k) in names {
        if k > 1 {
            report.push_str(&format!("! NAME USED {k} TIMES: {n}\n"));
        }
    }
    for c in fields {
        let name = c["name"].as_str().unwrap_or("").to_string();
        if skip.iter().any(|s| name.contains(s)) {
            continue;
        }
        let window = c["window"].as_str().unwrap_or("main").to_string();
        let id = c["id"].clone();
        let (lo, hi) = (c["min"].as_f64(), c["max"].as_f64());
        let orig = c["number"].as_f64().unwrap_or(0.0);
        report.push_str(&format!(
            "- [{window}] {name:?} value={:?} number={orig} min={lo:?} max={hi:?} enabled={}\n",
            c["value"].as_str().unwrap_or(""),
            c.get("enabled").is_none()
        ));
        if c.get("enabled").is_some() {
            continue;
        }
        if lo.is_none() || hi.is_none() {
            report.push_str("  ! NO RANGE\n");
        }
        let (lo, hi) = (lo.unwrap_or(-1e6), hi.unwrap_or(1e6));
        let span = (hi - lo).abs().max(1.0);
        let tries: Vec<(&str, Value)> = vec![
            ("below", json!(lo - span)),
            ("above", json!(hi + span)),
            ("huge", json!(1e300)),
            ("abc", json!("abc")),
            ("comma", json!("1,5")),
            ("negzero", json!("-0")),
            ("empty", json!("")),
        ];
        for (what, v) in tries {
            let r = h.agent("set_value", json!({"id": id, "value": v}));
            h.step(Vec::new());
            let Some(now) = find_by_id(h, &id) else {
                report.push_str(&format!("  {what}: control gone after set ({r:?})\n"));
                break;
            };
            let n = now["number"].as_f64().unwrap_or(f64::NAN);
            let shown = now["value"].as_str().unwrap_or("").to_string();
            let res = match &r {
                Ok(v) => format!("ok limited={:?}", v.get("limited").and_then(Value::as_str)),
                Err(e) => format!("err {e}"),
            };
            let bad = match what {
                "below" => n < lo - 1e-9,
                "above" | "huge" => n > hi + 1e-9 || !n.is_finite(),
                "abc" | "empty" => r.is_ok(),
                _ => false,
            };
            report.push_str(&format!(
                "  {}{what}: {res} -> number={n} shown={shown:?}\n",
                if bad { "! " } else { "" }
            ));
            // Back to where it was.
            let _ = h.agent("set_value", json!({"id": id, "value": orig}));
            h.step(Vec::new());
        }
    }
}

/// Exploration: every number field the app shows, in every screen and
/// window, at and past its limits.
#[test]
#[ignore = "probe: writes a report to RS_PROBE_OUT"]
fn probe_every_number_field() {
    let mut h = Harness::new();
    let mut report = String::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    sweep(&mut h, "Prepare", &mut report, &[]);
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    sweep(&mut h, "Supports", &mut report, &[]);
    h.agent_ok("click", json!({"name": "2  Preview"}));
    h.settle();
    expand_all(&mut h);
    sweep(&mut h, "Export", &mut report, &[]);
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    h.app.settings.open = true;
    h.settle();
    for tab in ["Resin", "Printer", "Image quality"] {
        let _ = h.agent("click", json!({"name": tab, "window": "Print settings"}));
        h.settle();
        expand_all(&mut h);
        sweep(&mut h, &format!("Print settings / {tab}"), &mut report, &[]);
    }
    h.app.settings.open = false;
    h.app.batch.open = true;
    h.settle();
    expand_all(&mut h);
    sweep(&mut h, "Batch", &mut report, &[]);
    h.app.batch.open = false;
    crate::add_shape::start_add(&mut h.app);
    h.settle();
    expand_all(&mut h);
    sweep(&mut h, "Add shape", &mut report, &[]);
    out("numbers.md", &report);
    let _ = (Key::A, Modifiers::NONE);
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-probe-settings-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(dir: &std::path::Path) -> Harness {
    let mut h = Harness::new();
    h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.to_path_buf()));
    crate::settings_ui::startup(&mut h.app);
    h.settle();
    h
}

/// After a crash, "Restore" brings the autosaved plates back with "Save
/// the project to keep it" — yet closing the window then does not ask to
/// save: the restored work counts as saved.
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
    std::fs::remove_dir_all(&dir).ok();
}

/// The plates reopened from last time ("Save the project to keep them")
/// count as saved too: closing does not ask.
#[test]
fn reopened_last_plates_ask_before_closing() {
    let dir = scratch("reopen");
    let mut first = start(&dir);
    first.add_block([10.0, 10.0, 10.0]);
    crate::settings_ui::clean_exit(&mut first.app);
    let mut h = start(&dir);
    h.click("Reopen");
    assert_eq!(h.app.scene.objects.len(), 1);
    assert!(
        crate::quit::unsaved(&h.app),
        "reopened plates count as saved"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A closed error that happens again with the very same words, with no
/// other message between, comes back (docs: "an error until it happens
/// again").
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

/// Settings > Autosave and Remind me to save: "Off" stays English in other
/// languages.
#[test]
fn autosave_off_is_translated() {
    let mut h = Harness::new();
    h.app.settings.prefs.language = "de".into();
    h.settle();
    h.click("Einstellungen");
    h.step(Vec::new());
    let menu = controls(&mut h);
    let names: Vec<String> = menu
        .iter()
        .map(|c| c["name"].as_str().unwrap_or("").to_string())
        .collect();
    let autosave = names.iter().find(|n| n.starts_with("Automatisch")).cloned();
    if let Some(a) = autosave {
        h.agent_ok("click", json!({"name": a}));
        h.step(Vec::new());
    }
    let after: Vec<String> = controls(&mut h)
        .iter()
        .map(|c| c["name"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(!after.iter().any(|n| n == "Off"), "{after:?}");
}

/// A changeable shortcut given Delete takes Delete away from deleting the
/// selection (an "Always" key); the window lets it happen with no word.
#[test]
fn a_shortcut_cannot_take_an_always_key() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.app.keymap.open = true;
    h.settle();
    // "Fit the view" is F; give it Delete.
    h.agent_ok(
        "click",
        json!({"name": "F", "window": "Keyboard shortcuts"}),
    );
    h.key(Modifiers::NONE, Key::Delete);
    h.app.keymap.open = false;
    h.settle();
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::Delete);
    h.settle();
    assert!(
        h.app.scene.objects.is_empty(),
        "Delete no longer deletes: {:?}",
        h.app.settings.prefs.shortcuts
    );
}

/// Arguments of the wrong type are refused with a clear error, not taken
/// as their default.
#[test]
fn probe_agent_argument_types() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    let dir = scratch("args");
    let goo = dir.join("x.goo");
    let mut report = String::new();
    for (tool, args) in [
        ("get_problem_report", json!({"item": "abc"})),
        ("get_problem_report", json!({"item": -1})),
        ("get_problem_report", json!({"item": 99})),
        ("get_controls", json!({"limit": 0})),
        ("get_controls", json!({"limit": "ten"})),
        ("press_key", json!({"keys": "p", "repeat": 1000})),
        ("press_key", json!({"keys": "hyper+p"})),
        ("press_key", json!({"keys": ""})),
        ("set_model_placement", json!({"id": "abc"})),
        ("set_model_placement", json!({"id": id, "position": [1, 2]})),
        (
            "set_model_placement",
            json!({"id": id, "position": ["a", "b", "c"]}),
        ),
        (
            "set_model_placement",
            json!({"id": id, "position": [1, 2, "c"]}),
        ),
        ("set_model_placement", json!({"id": 999_999})),
        ("select", json!({"models": [999_999]})),
        ("select", json!({"models": "all"})),
        ("click", json!({"name": "No such control"})),
        ("click", json!({"name": ""})),
        ("click", json!({"x": "a", "y": 3})),
        ("set_value", json!({"name": "Position X", "value": true})),
        ("set_value", json!({"name": "Position X", "value": null})),
        (
            "drag",
            json!({"from": [10, 10], "to": [20, 20], "pressure": 7}),
        ),
        (
            "drag",
            json!({"from": [10, 10], "to": [20, 20], "steps": 0}),
        ),
        ("save_project", json!({"path": "relative.rsproj"})),
        ("save_project", json!({"path": "/no/such/folder/x.rsproj"})),
        ("open_files", json!({"paths": ["/no/such/file.stl"]})),
        ("open_files", json!({"paths": []})),
        ("get_settings", json!({"which": "printers"})),
        ("check_model", json!({"id": 999_999})),
        ("read_log", json!({"file": "../../etc/passwd"})),
        ("wait_until_idle", json!({"timeout_s": -5})),
        ("scroll", json!({})),
        ("hover", json!({})),
        ("move_support", json!({"id": "nope", "tip": [0, 0, 0]})),
        ("get_layer_image", json!({})),
        ("export_print_file", json!({"path": goo})),
    ] {
        let r = h.agent(tool, args.clone());
        h.step(Vec::new());
        let line = match r {
            Ok(v) => {
                let s = v.to_string();
                format!(
                    "OK  {tool} {args} -> {}\n",
                    s.chars().take(200).collect::<String>()
                )
            }
            Err(e) => format!("ERR {tool} {args} -> {e}\n"),
        };
        report.push_str(&line);
    }
    out("agent-args.txt", &report);
    std::fs::remove_dir_all(&dir).ok();
}

/// The names of the saved printer profiles, as their files hold them.
fn printer_names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir.join("printers"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(
                    |e| match rs_core::printer::PrinterProfile::load(&e.path()) {
                        Ok(p) => p.name,
                        Err(e) => format!("unreadable: {e}"),
                    },
                )
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Printer profiles: Save as with odd names, the same name twice, a
/// built-in's name, Delete, Import twice and Export. Writes what happened.
#[test]
fn probe_printer_profiles() {
    let _turn = crate::ui_tests::file_window_turn();
    let dir = scratch("profiles");
    let mut h = start(&dir);
    h.app.settings.open = true;
    h.settle();
    h.agent_ok(
        "click",
        json!({"name": "Printer", "window": "Print settings"}),
    );
    h.settle();
    let mut report = String::new();
    let long = "L".repeat(300);
    for name in [
        "My printer",
        "My printer",
        "a/b",
        "a:b",
        "../escape",
        "   ",
        "Elegoo Saturn 4 Ultra",
        "Ünïcødé \u{1f5a8}",
        long.as_str(),
        "...",
    ] {
        let r = h.agent(
            "click",
            json!({"name": "Save as…", "window": "Print settings"}),
        );
        h.step(Vec::new());
        let t = h.agent(
            "type_text",
            json!({"name": "New name", "window": "Print settings", "text": name, "replace": true}),
        );
        h.step(Vec::new());
        let s = h.agent("press_key", json!({"keys": "return"}));
        h.settle();
        let replace = h.has("Replace");
        if replace {
            h.agent_ok(
                "click",
                json!({"name": "Replace", "window": "Print settings"}),
            );
            h.settle();
        }
        let files: Vec<String> = std::fs::read_dir(dir.join("printers"))
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        report.push_str(&format!(
            "name {:?}: click {:?} type {:?} enter {:?} replace-asked {replace} status {:?} msg {:?}\n  files {:?}\n  list {:?}\n",
            &name[..name.len().min(40)],
            r.is_ok(),
            t.as_ref().err(),
            s.as_ref().err(),
            h.app.settings.status,
            h.app.message,
            files,
            printer_names(&dir),
        ));
        let _ = h.agent(
            "click",
            json!({"name": "Cancel", "window": "Print settings"}),
        );
        h.settle();
    }
    out("profiles.txt", &report);
    std::fs::remove_dir_all(&dir).ok();
}

fn press(h: &mut Harness, c: crate::keymap::Combo) {
    let mut m = Modifiers::NONE;
    if c.cmd {
        m |= Modifiers::MAC_CMD | Modifiers::COMMAND;
    }
    if c.ctrl {
        m |= Modifiers::CTRL;
    }
    if c.alt {
        m |= Modifiers::ALT;
    }
    if c.shift {
        m |= Modifiers::SHIFT;
    }
    h.key(m, c.key);
}

/// Every changeable shortcut on every step with a supported model
/// selected: nothing panics or hangs; what each says is written down.
#[test]
#[ignore = "probe: writes a report to RS_PROBE_OUT"]
fn probe_every_shortcut_on_every_step() {
    use crate::keymap::{ACTIONS, Action as A};
    let mut report = String::new();
    for step in ["1  Prepare", "2  Preview"] {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.settle();
        h.agent_ok("click", json!({"name": step}));
        h.settle();
        for &(action, key, _, combo) in ACTIONS {
            // File windows (a person answers them) and leaving the plate.
            if matches!(
                action,
                A::Import
                    | A::Save
                    | A::SaveAs
                    | A::SaveLite
                    | A::ExportSlices
                    | A::ExportModels
                    | A::ExportAsLoaded
                    | A::NewProject
            ) {
                continue;
            }
            h.app.message = None;
            h.app.click_select(id, false);
            h.step(Vec::new());
            press(&mut h, combo);
            let t0 = std::time::Instant::now();
            let mut stuck = None;
            loop {
                h.step(Vec::new());
                let busy = crate::agent::tools::running(&h.app);
                if busy.is_empty() {
                    break;
                }
                if t0.elapsed().as_secs() > 60 {
                    stuck = Some(format!("{busy:?}"));
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if let Some(busy) = stuck {
                report.push_str(&format!("{step} {key}: STILL BUSY after 60 s: {busy}\n"));
                out("shortcuts.txt", &report);
                break;
            }
            report.push_str(&format!(
                "{step} {key} ({}): screen {:?} models {} supports {} msg {:?}\n",
                combo.text(),
                h.app.screen,
                h.app.scene.objects.len(),
                h.app.scene.supports.len(),
                h.app.message
            ));
            out("shortcuts.txt", &report);
            if h.app.scene.objects.is_empty() {
                h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Z);
                h.settle();
            }
        }
    }
    out("shortcuts.txt", &report);
}

/// Undo and redo across the steps: a move on Prepare, automatic supports
/// on Supports, a slice on Export; Cmd+Z takes each back in turn and
/// Shift+Cmd+Z brings each back.
#[test]
fn undo_and_redo_across_the_steps() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.settle();
    let start = h.app.placements[&id];
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [20.0, 10.0, 5.0]}),
    );
    h.settle();
    let moved = h.app.placements[&id];
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    h.agent_ok("click", json!({"name": "Selected model"}));
    h.settle();
    let n = h.app.scene.supports.len();
    assert!(n > 0, "no supports");
    h.agent_ok("click", json!({"name": "2  Preview"}));
    h.settle();
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    h.key(cmd, Key::Z);
    h.settle();
    assert!(
        h.app.scene.supports.is_empty(),
        "first undo leaves {} supports",
        h.app.scene.supports.len()
    );
    h.key(cmd, Key::Z);
    h.settle();
    assert_eq!(
        h.app.placements[&id].pos, start.pos,
        "second undo: the move"
    );
    h.key(cmd | Modifiers::SHIFT, Key::Z);
    h.settle();
    assert_eq!(h.app.placements[&id].pos, moved.pos, "redo the move");
    h.key(cmd | Modifiers::SHIFT, Key::Z);
    h.settle();
    assert_eq!(h.app.scene.supports.len(), n, "redo the supports");
}

/// Pictures of the settings screens in German and Russian (long words),
/// light and dark, to look for clipped or overlapping text.
#[test]
#[ignore = "probe: pictures to RS_UI_PICTURES"]
fn probe_settings_pictures_in_long_languages() {
    for (lang, dark) in [("de", false), ("ru", true)] {
        let mut h = Harness::new();
        h.app.settings.prefs.language = lang.into();
        h.mac_dark(dark);
        h.add_tee();
        h.settle();
        expand_all(&mut h);
        h.picture(&format!("{lang}-prepare"));
        h.app.screen = crate::app::Screen::Prepare;
        h.settle();
        h.settle();
        expand_all(&mut h);
        h.picture(&format!("{lang}-supports"));
        h.app.screen = crate::app::Screen::Preview;
        h.settle();
        h.picture(&format!("{lang}-export"));
        h.app.settings.open = true;
        h.settle();
        expand_all(&mut h);
        h.picture(&format!("{lang}-settings-resin"));
        let window = crate::i18n::tr("Print settings").to_string();
        for (k, t) in ["Printer", "Image quality"].into_iter().enumerate() {
            let name = crate::i18n::tr(t).to_string();
            let _ = h.agent("click", json!({"name": name, "window": window}));
            h.settle();
            expand_all(&mut h);
            h.picture(&format!("{lang}-settings-tab{k}"));
        }
        h.app.settings.open = false;
        h.app.keymap.open = true;
        h.settle();
        h.picture(&format!("{lang}-keymap"));
        h.app.keymap.open = false;
        h.settle();
    }
}

/// An agent's save_project with a path that is not a project (.stl)
/// writes a project there anyway, and that becomes the project Cmd+S
/// saves to: a model file name holding a project.
#[test]
fn save_project_keeps_to_project_files() {
    let dir = scratch("ext");
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    let path = dir.join("model.stl");
    let r = h.agent("save_project", json!({"path": path}));
    let wrote = path.exists();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        r.is_err() || !wrote,
        "saved a project as model.stl: {r:?}, project now {:?}",
        h.app.project_path
    );
}

/// Ids from get_controls are each one control's: with every section of
/// the Supports step open, no two controls share an id, and setting a
/// field by its id leaves that field (not another) with the value.
#[test]
fn control_ids_name_one_control() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    let all = controls(&mut h);
    let mut seen = std::collections::HashMap::<u64, String>::new();
    let mut twice = Vec::new();
    for c in &all {
        let id = c["id"].as_u64().unwrap();
        let name = c["name"].as_str().unwrap_or("").to_string();
        if let Some(other) = seen.insert(id, name.clone()) {
            twice.push(format!("{id}: {other:?} and {name:?}"));
        }
    }
    let mut moved = Vec::new();
    for c in all
        .iter()
        .filter(|c| is_number(c) && c.get("enabled").is_none())
    {
        let name = c["name"].as_str().unwrap_or("").to_string();
        let lo = c["min"].as_f64().unwrap_or(0.0);
        let r = h.agent("set_value", json!({"id": c["id"], "value": lo}));
        h.step(Vec::new());
        if let Ok(v) = r
            && v["control"]["name"].as_str() != Some(name.as_str())
        {
            moved.push(format!(
                "{name:?} set by id reached {:?}",
                v["control"]["name"]
            ));
        }
        let _ = h.agent("set_value", json!({"id": c["id"], "value": c["number"]}));
        h.step(Vec::new());
    }
    assert!(
        twice.is_empty() && moved.is_empty(),
        "shared ids: {twice:#?}\nset another field: {moved:#?}"
    );
}

/// Names used twice in the main window (docs: "Each name is used only
/// once in a window"): which control set_value by name reaches.
#[test]
fn probe_names_used_twice() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    let mut report = String::new();
    let list = |h: &mut Harness, names: &[&str], report: &mut String| {
        let all = controls(h);
        for n in names {
            let same: Vec<String> = all
                .iter()
                .filter(|c| c["name"] == *n)
                .map(|c| {
                    format!(
                        "{} value={} min={} rect={}",
                        c["role"], c["value"], c["min"], c["rect"]
                    )
                })
                .collect();
            let r = h.agent("set_value", json!({"name": n, "value": 3}));
            h.step(Vec::new());
            report.push_str(&format!(
                "{n:?}: {same:?}\n  set_value -> {:?}\n",
                r.map(|v| v["control"].clone())
            ));
        }
    };
    list(
        &mut h,
        &[
            "Aggressiveness",
            "Cut position",
            "Join points closer than",
            "Remove loose pieces under",
        ],
        &mut report,
    );
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    list(
        &mut h,
        &["Where it starts", "Outline", "Inside"],
        &mut report,
    );
    out("names-twice.txt", &report);
}

/// An id read from get_controls names one field until that field leaves
/// the screen: after the fields above it on the Supports step are each
/// tried as the number sweep tries them (past the limits, 1e300, "abc",
/// "1,5", "-0", "") and set back, setting "Weighed within" by the
/// id read before still sets that field, not its neighbour.
#[test]
fn a_field_id_outlives_changes_to_the_fields_above() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    h.settle();
    expand_all(&mut h);
    // Its field shows with the extra tips, which are off by default.
    h.agent_ok("click", json!({"name": "More tips under heavy islands"}));
    h.settle();
    let all = controls(&mut h);
    let weighed = all
        .iter()
        .find(|c| c["name"] == "Weighed within" && is_number(c))
        .expect("no Weighed within")
        .clone();
    let mut log = String::new();
    let mut shifted = None;
    for c in all
        .iter()
        .filter(|c| is_number(c) && c.get("enabled").is_none())
    {
        if c["id"] == weighed["id"] {
            break;
        }
        let (lo, hi) = (
            c["min"].as_f64().unwrap_or(0.0),
            c["max"].as_f64().unwrap_or(1.0),
        );
        let span = (hi - lo).abs().max(1.0);
        for v in [
            json!(lo - span),
            json!(hi + span),
            json!(1e300),
            json!("abc"),
            json!("1,5"),
            json!("-0"),
            json!(""),
        ] {
            let _ = h.agent("set_value", json!({"id": c["id"], "value": v}));
            h.step(Vec::new());
            let _ = h.agent("set_value", json!({"id": c["id"], "value": c["number"]}));
            h.step(Vec::new());
        }
        let now = controls(&mut h);
        let at = now
            .iter()
            .find(|n| n["id"] == weighed["id"])
            .map(|n| n["name"].clone());
        log.push_str(&format!(
            "after {}: Weighed within's id names {at:?}\n",
            c["name"]
        ));
        if at != Some(json!("Weighed within")) {
            shifted = Some(c["name"].clone());
            break;
        }
    }
    out("ids-after-change.txt", &log);
    let r = h.agent("set_value", json!({"id": weighed["id"], "value": 2.0}));
    let name = r
        .as_ref()
        .ok()
        .and_then(|v| v["control"]["name"].as_str().map(str::to_string));
    assert_eq!(
        name.as_deref(),
        Some("Weighed within"),
        "first shifted after {shifted:?}; {r:?}\n{log}"
    );
}

fn number_of(h: &mut Harness, name: &str) -> f64 {
    controls(h)
        .iter()
        .find(|c| c["name"] == name && is_number(c))
        .and_then(|c| c["number"].as_f64())
        .unwrap_or_else(|| panic!("no field {name}"))
}

/// A decimal typed with a comma (as German and Russian write it, and the
/// app speaks both) is read as that number, or refused with a word; it
/// is not dropped without a sign. A point works as the control.
#[test]
fn a_comma_decimal_typed_is_not_dropped() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    let name = "Wall thickness";
    h.agent_ok(
        "type_text",
        json!({"name": name, "text": "1.5", "replace": true}),
    );
    h.agent_ok("press_key", json!({"keys": "enter"}));
    h.settle();
    assert_eq!(number_of(&mut h, name), 1.5, "typing with a point");
    h.app.message = None;
    h.agent_ok(
        "type_text",
        json!({"name": name, "text": "2,5", "replace": true}),
    );
    h.agent_ok("press_key", json!({"keys": "enter"}));
    h.settle();
    let now = number_of(&mut h, name);
    assert!(
        now == 2.5 || h.app.message.is_some(),
        "typed 2,5: the field shows {now} and nothing was said"
    );
}

/// set_value with text that is not a number is refused, as the tool's
/// description says, rather than answered ok with nothing changed.
#[test]
fn set_value_refuses_text_that_is_not_a_number() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    let r = h.agent(
        "set_value",
        json!({"name": "Wall thickness", "value": "abc"}),
    );
    assert!(r.is_err(), "{r:?}");
}

/// A field whose label is also a check box's ("Join points closer than")
/// can be set by name: set_value reaches the number, not the check box.
#[test]
fn set_value_by_name_reaches_the_number_beside_its_check_box() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    expand_all(&mut h);
    let r = h.agent(
        "set_value",
        json!({"name": "Join points closer than", "value": 0.001}),
    );
    assert!(r.is_ok(), "{r:?}");
}

/// Wait for the app's jobs, at most `secs`: what is still running then.
fn busy_after(h: &mut Harness, secs: u64) -> Vec<String> {
    let t0 = std::time::Instant::now();
    loop {
        h.step(Vec::new());
        let busy = crate::agent::tools::running(&h.app);
        if busy.is_empty() || t0.elapsed().as_secs() >= secs {
            return busy.iter().map(|b| format!("{b:?}")).collect();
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
    assert_eq!(h.app.screen, crate::app::Screen::Preview);
    h.key(cmd | Modifiers::CTRL, Key::S);
    h.step(Vec::new());
    assert!(h.app.hide_panels, "panels not hidden");
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.key(Modifiers::ALT, Key::D);
    let busy = busy_after(&mut h, 30);
    assert_eq!(h.app.scene.objects.len(), 2, "not duplicated");
    assert!(busy.is_empty(), "still busy after 30 s: {busy:?}");
}
