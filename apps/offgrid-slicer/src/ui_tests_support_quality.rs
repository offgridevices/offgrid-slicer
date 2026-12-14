//! Support quality on the plate: running P or automatic supports again
//! replaces the supports, never stacks them; no support passes through a
//! model; Repair fixes what "Check before printing" finds.

use eframe::egui::{Key, Modifiers};

use crate::ui_tests::Harness;

/// Pairs of supports standing in the same place: tips within 0.05 mm and
/// bases within 0.05 mm.
pub(crate) fn duplicates(h: &Harness) -> usize {
    let s = &h.app.scene.supports;
    let near =
        |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt() < 0.05;
    let mut n = 0;
    for i in 0..s.len() {
        for j in i + 1..s.len() {
            if near(s[i].tip, s[j].tip) && near(s[i].base, s[j].base) {
                n += 1;
            }
        }
    }
    n
}

/// Automatic supports on the selected model, by its button.
fn auto(h: &mut Harness) {
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
}

fn p(h: &mut Harness) {
    h.app.clear_selection();
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::P);
    h.settle();
}

/// Probe on the user's kind of model (`RS_PROBE_MODELS`, paths split by
/// `;`): what P leaves, with the user's settings, again and again.
#[test]
#[ignore = "probe: set RS_PROBE_MODELS"]
fn zz_probe_models() {
    let Ok(paths) = std::env::var("RS_PROBE_MODELS") else {
        return;
    };
    for path in paths.split(';') {
        for (variant, snap, heavy) in [
            ("plain", false, false),
            ("snap 11.7", true, false),
            ("heavy", false, true),
            ("heavy snap 11.7", true, true),
        ] {
            if std::env::var("RS_PROBE_VARIANT").is_ok_and(|v| v != variant) {
                continue;
            }
            let mut h = Harness::new();
            h.agent_ok("open_files", serde_json::json!({"paths": [path]}));
            h.settle();
            h.app.supports.auto.snap_grid = snap;
            h.app.supports.auto.grid_mm = 11.7;
            if heavy {
                h.click("1  Prepare");
                h.reveal("Heavy");
                h.click("Heavy");
            }
            let name = std::path::Path::new(path)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_string();
            let t0 = std::time::Instant::now();
            p(&mut h);
            let secs = t0.elapsed().as_secs_f64();
            report(&mut h, &format!("{name} {variant}: P {secs:.1} s"));
            p(&mut h);
            report(&mut h, &format!("{name} {variant}: P again"));
            h.look_at_models();
            for (view, yaw, pitch) in [("front", 0.0, 0.0), ("below", 30.0, -30.0)] {
                h.app.viewport.as_mut().unwrap().camera.set_view(yaw, pitch);
                h.step(Vec::new());
                h.step(Vec::new());
                h.picture(&format!("sq-{name}-{}-{view}", variant.replace(' ', "-")));
            }
        }
    }
}

fn report(h: &mut Harness, what: &str) {
    let inside = crate::support_filters::find_inside(&mut h.app);
    let n = h.app.scene.supports.len();
    let auto = h.app.scene.supports.iter().filter(|s| s.auto).count();
    eprintln!(
        "{what}: {n} supports ({auto} auto), {} duplicate pairs, {} through a model",
        duplicates(h),
        inside.len()
    );
    let (_, bvh) = crate::supports::ground(&mut h.app);
    for id in inside.iter().take(12) {
        let s = h.app.scene.supports.iter().find(|s| &s.id == id).unwrap();
        eprintln!(
            "   {id} kind {:?} auto {} mini {} on_model {} parents {:?}/{:?} tip {:?} n {:?} base {:?} fits {}",
            s.kind,
            s.auto,
            s.mini,
            s.base_on_model,
            s.parent_tip_id,
            s.parent_base_id,
            s.tip.map(|v| (v * 100.0).round() / 100.0),
            s.tip_normal.map(|v| (v * 100.0).round() / 100.0),
            s.base.map(|v| (v * 100.0).round() / 100.0),
            rs_supports::support_fits(s, &bvh, None)
        );
        let axis = rs_supports::support_axis(
            s,
            &crate::supports::build_options(&h.app, crate::supports::object_of(s)),
        );
        eprintln!(
            "      axis tip {:.2?} tip_join {:.2?} base_join {:.2?} base {:.2?} d {:.2}/{:.2}",
            axis.tip,
            axis.tip_join,
            axis.base_join,
            axis.base,
            axis.shaft_diameter_top,
            axis.shaft_diameter_bottom
        );
        let id = id.clone();
        for (what, q, dt, db) in crate::support_filters::inside_points(&mut h.app, &id)
            .iter()
            .take(6)
        {
            eprintln!("      inside: {what} {q:.2?} {dt:.2} from tip, {db:.2} from base");
        }
    }
}

/// Supports on the T as P leaves them: count, and each support's place.
fn places(h: &Harness) -> Vec<String> {
    let mut v: Vec<String> = h
        .app
        .scene
        .supports
        .iter()
        // Rounded first: a place a hair either side of 0 reads the same.
        .map(|s| {
            let r = |v: [f64; 3]| v.map(|x| (x * 100.0).round() / 100.0 + 0.0);
            format!("{:.2?} {:.2?}", r(s.tip), r(s.base))
        })
        .collect();
    v.sort();
    v
}

/// P again, and automatic supports again, replace the supports: the same
/// count in the same places, none stacked on another.
#[test]
fn p_again_replaces_the_supports_never_stacks_them() {
    let mut h = Harness::new();
    h.add_tee();
    p(&mut h);
    let first = places(&h);
    assert!(!first.is_empty());
    assert_eq!(duplicates(&h), 0);
    p(&mut h);
    assert_eq!(places(&h), first);
    assert_eq!(duplicates(&h), 0);
    let id = h.app.scene.objects[0].id;
    h.app.click_select(id, false);
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    assert_eq!(places(&h), first);
    assert_eq!(duplicates(&h), 0);
}

/// The user pressed a tool twice and found every support three deep:
/// Add support grid again puts the model's grid back in place of the one
/// before: as many supports as before, none standing on another.
#[test]
fn add_support_grid_again_adds_nothing() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.click("1  Prepare");
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.click("Bracing and plate grid");
    h.click("Add support grid");
    h.settle();
    let n = h.app.scene.supports.len();
    assert!(n > 0);
    h.click("Add support grid");
    h.settle();
    assert_eq!(h.app.scene.supports.len(), n);
    assert_eq!(duplicates(&h), 0);
}

/// Copies stacked on a support look like it: deleting the one seen
/// deletes them all, so the user never deletes "the same" support three
/// times.
#[test]
fn deleting_a_support_deletes_the_copies_stacked_on_it() {
    let mut h = Harness::new();
    h.add_tee();
    auto(&mut h);
    let n = h.app.scene.supports.len();
    // One nothing stands on (deleting a support deletes those on it too).
    let all = &h.app.scene.supports;
    let held = |id: &String| {
        all.iter()
            .any(|s| s.parent_tip_id.as_ref() == Some(id) || s.parent_base_id.as_ref() == Some(id))
    };
    let first = all
        .iter()
        .find(|s| s.parent_tip_id.is_none() && !held(&s.id))
        .unwrap()
        .clone();
    for k in 0..2 {
        let mut copy = first.clone();
        copy.id = format!("copy-{k}");
        h.app.scene.supports.push(copy);
    }
    h.app.changed();
    h.settle();
    assert_eq!(duplicates(&h), 3);
    h.app.supports.edit.selected = [first.id.clone()].into();
    assert!(crate::support_tools::delete_selected(&mut h.app));
    assert_eq!(h.app.scene.supports.len(), n - 1);
    assert_eq!(duplicates(&h), 0);
    h.app.undo();
    assert_eq!(h.app.scene.supports.len(), n + 2);
}

/// A support leaning through the T's column and two copies of another:
/// "Check before printing" lists both with a fix; one Repair all (here by
/// the agent tool, as its button does) routes the first clear of the
/// model, removes the copies, says so, and selects what it moved. Undo
/// puts it all back.
#[test]
fn repair_mends_supports_through_the_model_and_copies() {
    let mut h = Harness::new();
    h.add_tee();
    auto(&mut h);
    let n = h.app.scene.supports.len();
    let mut bad = h.app.scene.supports[0].clone();
    bad.id = "through".into();
    bad.tip = [12.0, 0.0, 10.0];
    bad.tip_normal = [0.0, 0.0, -1.0];
    bad.base = [0.0, 0.0, 0.0];
    bad.base_on_model = false;
    bad.parent_tip_id = None;
    bad.parent_base_id = None;
    h.app.scene.supports.push(bad);
    let mut copy = h.app.scene.supports[1].clone();
    copy.id = "copy".into();
    h.app.scene.supports.push(copy);
    h.app.changed();
    h.settle();
    assert!(h.app.supports.edit.inside.contains("through"));
    let state = h.agent_ok("get_state", serde_json::json!({}));
    let fixes: Vec<&str> = state["print_fixes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["fix"].as_str().unwrap())
        .collect();
    assert_eq!(fixes, ["copied_supports", "through_model"], "{state}");
    let done = h.agent_ok("repair_print_problems", serde_json::json!({}));
    let said = done["done"].as_str().unwrap();
    assert!(said.contains("removed 1 copied support"), "{said}");
    assert!(
        said.contains("routed 1 support(s) clear of the model"),
        "{said}"
    );
    h.settle();
    assert!(h.app.supports.edit.inside.is_empty());
    assert_eq!(duplicates(&h), 0);
    assert_eq!(h.app.scene.supports.len(), n + 1);
    let moved = h
        .app
        .scene
        .supports
        .iter()
        .find(|s| s.id == "through")
        .unwrap();
    assert!((moved.base[0] - 12.0).abs() < 3.0, "{:?}", moved.base);
    assert_eq!(h.app.supports.edit.selected, ["through".to_string()].into());
    assert!(
        crate::panels::print_checks(&mut h.app)
            .iter()
            .all(|c| c.fix.is_none())
    );
    // One step back.
    h.app.undo();
    h.settle();
    assert_eq!(h.app.scene.supports.len(), n + 2);
    assert!(h.app.supports.edit.inside.contains("through"));
    // The same by the Preview's button.
    h.click("2  Preview");
    h.settle();
    h.click("Repair all");
    h.settle();
    assert!(h.app.supports.edit.inside.is_empty());
    assert_eq!(duplicates(&h), 0);
}

/// A cone turned upside down and lifted 5 mm, with automatic supports
/// and the tip under its point taken away: wherever no tip holds a part
/// the film pulls on, the check says nothing holds it up
/// (its own problem, in the card, in get_state's support_check and
/// print_problems, and in Copy for AI's brief), never an infinite or NaN
/// pull.
#[test]
fn a_part_nothing_holds_is_said_so_never_inf() {
    let mut h = Harness::new();
    let cone = rs_mesh::shapes::frustum(15.0, 0.0, 36.0, 64, 0.0);
    let id = h.app.add_mesh("Cone", cone, None);
    h.app.clear_selection();
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.agent_ok(
        "set_model_placement",
        serde_json::json!({"id": id, "rotation": [180.0, 0.0, 0.0], "position": [0.0, 0.0, 5.0]}),
    );
    h.settle();
    auto(&mut h);
    let lowest = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.parent_tip_id.is_none())
        .min_by(|a, b| a.tip[2].total_cmp(&b.tip[2]))
        .map(|s| s.id.clone())
        .expect("supports");
    h.app.supports.edit.selected = [lowest].into();
    assert!(crate::support_tools::delete_selected(&mut h.app));
    h.settle();
    // Removed by hand: measured again.
    h.agent_ok("click", serde_json::json!({"name": "Check supports"}));
    h.settle();
    h.click("2  Preview");
    h.settle();
    let state = h.agent_ok("get_state", serde_json::json!({}));
    let check = &state["support_check"]["models"][0];
    let unheld = check["unheld_parts"].as_array().expect("unheld_parts");
    assert!(
        !unheld.is_empty(),
        "the cone's point is held by nothing: {check}"
    );
    assert_eq!(check["sound"], false);
    let ratio = check["worst_tip_load"]["ratio"].as_f64().expect("a number");
    assert!(ratio.is_finite(), "{check}");
    let said = crate::panels::print_checks(&mut h.app);
    let line = said
        .iter()
        .find(|c| c.text.starts_with("Cone: nothing holds up"))
        .unwrap_or_else(|| panic!("{said:?}"));
    assert!(line.text.contains("come off the supports"), "{}", line.text);
    let shown = h.labels().join("\n");
    assert!(shown.contains(&line.text), "the card shows it");
    // Copy for AI's brief says the same problem in the same words.
    let brief = h.agent_ok("print_check_brief", serde_json::json!({}));
    let brief = brief["text"].as_str().unwrap_or_default().to_string();
    assert!(brief.contains(&line.text), "{brief}");
    // Words and numbers alike: no infinite or NaN pull anywhere (JSON
    // writes those as null).
    let text = format!("{shown}\n{state}\n{brief}");
    for bad in ["inf×", "inf ", "NaN", "\"ratio\":null"] {
        assert!(!text.contains(bad), "{bad} in\n{text}");
    }
}

/// "Copy for AI" under "Check before printing" copies a brief that lists
/// every problem the card shows, says which have a one-click fix (by the
/// agent tool's fix ids), and names the tools that mend them; the agent
/// tool print_check_brief gives the very same text. Pictured in both
/// looks.
#[test]
fn copy_for_ai_lists_every_problem_and_the_tools() {
    for (dark, look) in [(false, "light"), (true, "dark")] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_tee();
        auto(&mut h);
        let mut bad = h.app.scene.supports[0].clone();
        bad.id = "through".into();
        bad.tip = [12.0, 0.0, 10.0];
        bad.tip_normal = [0.0, 0.0, -1.0];
        bad.base = [0.0, 0.0, 0.0];
        bad.base_on_model = false;
        bad.parent_tip_id = None;
        bad.parent_base_id = None;
        h.app.scene.supports.push(bad);
        let mut copy = h.app.scene.supports[1].clone();
        copy.id = "copy".into();
        h.app.scene.supports.push(copy);
        h.app.changed();
        h.settle();
        h.click("2  Preview");
        h.settle();
        let checks = crate::panels::print_checks(&mut h.app);
        assert!(checks.len() >= 2, "{checks:?}");
        let shown = h.labels().join("\n");
        for c in &checks {
            assert!(shown.contains(&c.text), "the card shows {:?}", c.text);
        }
        h.picture(&format!("check-copy-for-ai-{look}"));
        h.click("Copy for AI");
        let copied = h.clipboard.last().expect("copied").clone();
        for c in &checks {
            assert!(
                copied.contains(&c.text),
                "{:?} missing from\n{copied}",
                c.text
            );
        }
        for named in [
            "get_state",
            "repair_print_problems",
            "\"copied_supports\"",
            "\"through_model\"",
            "Printer profile: ",
            "Layer height: ",
            "Support preset: ",
        ] {
            assert!(copied.contains(named), "{named} missing from\n{copied}");
        }
        // No home folder path in the report.
        if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok())
            && home.len() > 1
        {
            assert!(!copied.contains(&home), "{copied}");
        }
        if let Ok(dir) = std::env::var("RS_UI_PICTURES") {
            let file = std::path::Path::new(&dir).join("check-copy-for-ai.txt");
            std::fs::write(file, &copied).unwrap();
        }
        let tool = h.agent_ok("print_check_brief", serde_json::json!({}));
        assert_eq!(tool["text"].as_str(), Some(copied.as_str()));
        h.step(Vec::new());
        let words: Vec<String> = h.texts().into_iter().map(|(t, _, _)| t).collect();
        assert!(words.iter().any(|t| t == "Copied"), "{words:?}");
    }
}

/// The lowest point of model `id` on the plate, mm.
fn bottom(h: &Harness, id: u64) -> f64 {
    let o = h.app.scene.object(id).expect("the model");
    o.world_mesh().bounds().min.z
}

/// A cube turned by hand and dropped onto the plate rests on one corner,
/// its undersides too low for any tip: automatic supports lift it to the
/// support height first, and one undo takes back lift and supports alike.
#[test]
fn automatic_supports_lift_a_part_resting_tilted_on_the_plate() {
    let mut h = Harness::new();
    let cube = rs_mesh::cuboid(
        rs_mesh::Vec3::new(-10.0, -10.0, -10.0),
        rs_mesh::Vec3::new(10.0, 10.0, 10.0),
    );
    let id = h.app.add_mesh("Cube", cube, None);
    h.app.clear_selection();
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.agent_ok(
        "set_model_placement",
        serde_json::json!({"id": id, "rotation": [35.0, 30.0, 0.0], "position": [0.0, 0.0, 0.0]}),
    );
    h.settle();
    assert!(
        bottom(&h, id).abs() < 1e-6,
        "on the plate: {}",
        bottom(&h, id)
    );
    auto(&mut h);
    let lift = h.app.orient.lift_mm;
    assert!(
        (bottom(&h, id) - lift).abs() < 1e-6,
        "{} vs {lift}",
        bottom(&h, id)
    );
    assert!(!h.app.scene.supports.is_empty());
    let notes = h.app.supports.auto_notes.other.join("\n");
    assert!(
        notes.contains("Cube: lifted 5.0 mm off the plate"),
        "{notes}"
    );
    h.key(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!(
        bottom(&h, id).abs() < 1e-6,
        "back on the plate: {}",
        bottom(&h, id)
    );
    assert!(h.app.scene.supports.is_empty(), "and its supports gone");
}

/// A part standing flat on the plate prints on its base: automatic
/// supports leave it where it is.
#[test]
fn automatic_supports_leave_a_flat_based_part_on_the_plate() {
    let mut h = Harness::new();
    // A block with a ledge 1 mm over the plate: low, but standing flat.
    let mut m = rs_mesh::cuboid(
        rs_mesh::Vec3::new(0.0, 0.0, 0.0),
        rs_mesh::Vec3::new(10.0, 10.0, 10.0),
    );
    m.append(&rs_mesh::cuboid(
        rs_mesh::Vec3::new(10.0, 0.0, 1.0),
        rs_mesh::Vec3::new(16.0, 10.0, 3.0),
    ));
    let id = h.app.add_mesh("Block", m, None);
    h.app.clear_selection();
    h.app.click_select(id, false);
    h.step(Vec::new());
    h.agent_ok(
        "set_model_placement",
        serde_json::json!({"id": id, "position": [0.0, 0.0, 0.0]}),
    );
    h.settle();
    assert!(bottom(&h, id).abs() < 1e-6);
    auto(&mut h);
    assert!(
        bottom(&h, id).abs() < 1e-6,
        "still on the plate: {}",
        bottom(&h, id)
    );
    let notes = h.app.supports.auto_notes.other.join("\n");
    assert!(!notes.contains("lifted"), "{notes}");
}
