//! The audit shapes (`rs_supports::samples`) given automatic supports in
//! the app, as they are and after auto-orient, measured as a print needs
//! (`rs_supports::assess`): every island held (specks aside) by as many
//! tips as its length needs, every place needing support in reach of a
//! tip, no tip loaded past what it holds. Pictures for a person to check are saved
//! when `RS_UI_PICTURES` names a folder.

use crate::app::Screen;
use crate::ui_tests::Harness;

/// Supports on `name` in the app, the model as given or auto-oriented
/// first; the quality of what was placed.
fn supported(name: &str, mesh: rs_mesh::Mesh, orient: bool) -> rs_supports::Quality {
    let mut h = Harness::new();
    let id = h.add_mesh(mesh);
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    if orient {
        let ctx = h.ctx.clone();
        crate::panels::start_orient(&mut h.app, &ctx, id);
        h.settle();
    }
    h.click("Selected model");
    h.settle();
    h.look_at_models();
    h.step(Vec::new());
    let label = if orient { "oriented" } else { "as-loaded" };
    h.picture(&format!("supports-audit-{name}-{label}"));
    let model = h.app.scene.object(id).unwrap().world_mesh();
    let bvh = rs_mesh::Bvh::build(&model);
    let opts = crate::supports::auto_options(&h.app);
    let build = rs_supports::BuildOptions {
        fallback: opts.settings.clone(),
        ..Default::default()
    };
    rs_supports::assess(
        &model,
        &bvh,
        &h.app.scene.supports,
        &build,
        &rs_supports::QualityOptions::for_auto(opts),
    )
}

#[test]
fn audit_shapes_are_held_as_loaded_and_oriented() {
    let mut failures = Vec::new();
    for (name, mesh) in rs_supports::samples::all() {
        for orient in [false, true] {
            let q = supported(name, mesh.clone(), orient);
            println!(
                "{name} {}: {} supports, {} islands and {} specks left, {} of {} places uncovered, {} islands short of tips, worst tip load ×{:.2}",
                if orient { "oriented" } else { "as loaded" },
                q.supports,
                q.islands_left,
                q.specks_left,
                q.uncovered.len(),
                q.places,
                q.short_of_tips.len(),
                q.worst_tip_load.ratio
            );
            if !q.sound() {
                failures.push(format!("{name} oriented={orient}: {q:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The panel's "left unsupported" heading counts only tips actually left
/// out; how the rest was placed is listed as notes.
#[test]
fn notes_on_placement_are_not_counted_as_left_unsupported() {
    let (_, mesh) = rs_supports::samples::all().swap_remove(0);
    let mut h = Harness::new();
    h.add_mesh(mesh);
    h.click("1  Prepare");
    // Extra tips under heavy islands, which say how many they placed.
    h.click("More automatic settings");
    h.click("More tips under heavy islands");
    h.step(Vec::new());
    h.click("Selected model");
    h.settle();
    let notes = &h.app.supports.auto_notes;
    assert_eq!(notes.left_out_tips, 0, "{notes:?}");
    assert!(!notes.other.is_empty(), "{notes:?}");
    assert!(
        !h.labels().iter().any(|l| l.contains("left unsupported")),
        "{:?}",
        h.labels()
    );
    let heading = format!("{} note(s)", notes.other.len());
    assert!(h.has(&heading), "{:?}", h.labels());
}

/// Automatic supports come with the support check: every place held, as
/// the Supports panel and agents see it. Supports removed by hand make it
/// stale; "Check supports" measures again and the Preview step's checks
/// name what is now out of reach.
#[test]
fn support_check_comes_with_automatic_supports_and_on_demand() {
    let (_, mesh) = rs_supports::samples::all().swap_remove(1);
    let mut h = Harness::new();
    let id = h.add_mesh(mesh);
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let state = h.agent_ok("get_state", serde_json::json!({}));
    let check = &state["support_check"];
    assert_eq!(check["fresh"], true, "{check}");
    let model = &check["models"][0];
    assert_eq!(model["id"], id, "{model}");
    assert_eq!(model["sound"], true, "{model}");
    assert!(
        h.labels()
            .iter()
            .any(|l| l.starts_with("Support check: every place in reach")),
        "{:?}",
        h.labels()
    );
    assert!(crate::panels::export_checks(&mut h.app).is_empty());

    // Half the tips gone (with the braces and branches on them): the check
    // no longer holds.
    let tips: Vec<String> = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| s.parent_tip_id.is_none())
        .map(|s| s.id.clone())
        .collect();
    let gone: std::collections::HashSet<&str> =
        tips[tips.len() / 2..].iter().map(String::as_str).collect();
    let on_gone = |p: &Option<String>| p.as_deref().is_some_and(|p| gone.contains(p));
    h.app.scene.supports.retain(|s| {
        !gone.contains(s.id.as_str()) && !on_gone(&s.parent_tip_id) && !on_gone(&s.parent_base_id)
    });
    h.app.changed();
    h.step(Vec::new());
    let state = h.agent_ok("get_state", serde_json::json!({}));
    assert_eq!(state["support_check"]["fresh"], false);
    h.agent_ok("click", serde_json::json!({"name": "Check supports"}));
    h.settle();
    let state = h.agent_ok("get_state", serde_json::json!({}));
    let model = &state["support_check"]["models"][0];
    assert_eq!(state["support_check"]["fresh"], true);
    assert_eq!(model["sound"], false, "{model}");
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        checks.iter().any(|c| c.contains("no tip in reach")),
        "{checks:?}"
    );
}
