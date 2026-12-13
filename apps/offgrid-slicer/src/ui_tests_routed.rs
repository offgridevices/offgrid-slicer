//! Supports placed again by the click rules after the model under them
//! changes, and island supports placed by them: each leans or bends clear
//! of the model, and one that no longer fits is removed with a message.

use serde_json::json;

use crate::ui_tests::Harness;

fn v(a: [f64; 3]) -> rs_mesh::Vec3 {
    rs_mesh::Vec3::new(a[0], a[1], a[2])
}

/// Each support's cone points at its tip from below, and none runs
/// through a model.
fn sound(h: &mut Harness) {
    for s in &h.app.scene.supports {
        if s.parent_tip_id.is_none() && s.parent_base_id.is_none() {
            assert!(s.tip_normal[2] < 0.0, "cone not from below: {s:?}");
            assert!(
                s.base_on_model || s.base[2].abs() < 1e-9,
                "base off the plate: {s:?}"
            );
        }
    }
    let inside = crate::support_filters::find_inside(&mut h.app);
    assert!(inside.is_empty(), "through the model: {inside:?}");
}

/// Supports on a tee taken as placed by hand (an automatic run gives them
/// out quickly; one placed by hand is placed again from its tip, while
/// automatic ones get a fresh automatic run, see `ui_tests_probe_supports`).
fn hand_supported_tee(h: &mut Harness) -> u64 {
    let id = supported_tee(h);
    for s in &mut h.app.scene.supports {
        s.auto = false;
    }
    id
}

/// A tee with supports placed by hand, then turned 25° about y and scaled
/// up: once the pointer is up its supports are placed again from their
/// tips, keeping their ids, and stay clear of it.
#[test]
fn a_turned_or_scaled_model_reroutes_its_supports() {
    let mut h = Harness::new();
    let id = hand_supported_tee(&mut h);
    let ids = |h: &Harness| {
        let mut v: Vec<String> = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        v.sort();
        v
    };
    let before = ids(&h);
    assert!(!before.is_empty());
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [0.0, 25.0, 0.0]}),
    );
    h.agent_ok("wait_until_idle", json!({}));
    assert!(h.app.supports.reseat.is_empty());
    let after = ids(&h);
    assert!(!after.is_empty());
    assert!(
        after.iter().all(|i| before.contains(i)),
        "ids kept: {before:?} -> {after:?}"
    );
    sound(&mut h);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.4, 1.4, 1.4]}),
    );
    h.agent_ok("wait_until_idle", json!({}));
    assert!(!h.app.scene.supports.is_empty());
    sound(&mut h);
}

/// Squashed flat, the tee's slab comes down to 0.4 mm, too low for any
/// support tip (a tip needs at least 0.5 mm): they are
/// removed, and the status line says how many.
#[test]
fn supports_that_no_longer_fit_are_removed_with_a_message() {
    let mut h = Harness::new();
    let id = hand_supported_tee(&mut h);
    let n = h.app.scene.supports.len();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.0, 1.0, 0.04]}),
    );
    h.agent_ok("wait_until_idle", json!({}));
    let left = h.app.scene.supports.len();
    assert!(left < n, "{n} -> {left}");
    let (msg, error) = h.app.message.clone().expect("a message");
    assert!(error);
    assert!(
        msg.contains(&format!("{} support(s) no longer fit", n - left)),
        "{msg}"
    );
    sound(&mut h);
}

/// An island over a lower step of the model: its support is placed by the
/// click rules (bent to the plate or a short one onto the step), not
/// dropped straight through the step.
#[test]
fn an_island_over_a_step_is_supported_clear_of_it() {
    let mut h = Harness::new();
    let p = rs_mesh::Vec3::new;
    let mut m = rs_mesh::cuboid(p(0.0, 0.0, 0.0), p(2.0, 2.0, 12.0));
    m.append(&rs_mesh::cuboid(p(4.0, -4.0, 0.0), p(16.0, 8.0, 3.0)));
    m.append(&rs_mesh::cuboid(p(8.0, 0.0, 9.0), p(12.0, 4.0, 11.0)));
    h.add_mesh(m);
    // As an agent does it, by name.
    h.agent_ok("click", json!({"name": "Supports"}));
    h.agent_ok("click", json!({"name": "Islands"}));
    h.agent_ok("click", json!({"name": "Find islands"}));
    let found = h.app.supports.edit.islands.as_ref().map(|i| i.found.len());
    assert_eq!(found, Some(1));
    h.agent_ok("click", json!({"name": "Support 1 island(s)"}));
    assert_eq!(h.app.scene.supports.len(), 1);
    let s = h.app.scene.supports[0].clone();
    assert!((s.tip[2] - 9.0).abs() < 0.3, "under the island: {s:?}");
    if s.base_on_model {
        assert!((s.base[2] - 3.0).abs() < 0.3, "on the step: {s:?}");
    } else {
        assert!(s.base[0] > 16.0 || s.base[1] < -4.0 || s.base[1] > 8.0 || s.base[0] < 4.0);
    }
    assert!((v(s.tip) - v(s.base)).length() > 2.0, "not a stub: {s:?}");
    sound(&mut h);
}

/// A tee with automatic supports, on the Supports step, as an agent
/// does it.
fn supported_tee(h: &mut Harness) -> u64 {
    let id = h.add_tee();
    h.agent_ok("click", json!({"name": "Supports"}));
    h.agent_ok("click", json!({"name": "replace this model's supports"}));
    h.agent_ok("wait_until_idle", json!({}));
    assert!(!h.app.scene.supports.is_empty());
    id
}

/// A support on the plate under the slab's left end.
fn left_support(h: &Harness) -> usize {
    (0..h.app.scene.supports.len())
        .filter(|&i| {
            let s = &h.app.scene.supports[i];
            !s.base_on_model
                && !s.mini
                && s.parent_base_id.is_none()
                && s.parent_tip_id.is_none()
                && (s.tip[2] - 10.0).abs() < 1e-6
                && s.tip[0] < -8.0
        })
        .min_by(|&a, &b| {
            let s = &h.app.scene.supports;
            s[a].tip[0].total_cmp(&s[b].tip[0])
        })
        .expect("a support under the slab's left end")
}

/// An agent moves a tip as dragging it does: the base stays and the
/// shaft leans to the new tip while it is clear of the model; moved
/// beside the column, where that shaft would run into it, the support is
/// placed again by the click rules.
#[test]
fn a_moved_tip_keeps_its_base_until_the_shaft_would_hit_the_model() {
    let mut h = Harness::new();
    supported_tee(&mut h);
    let i = left_support(&h);
    let s0 = h.app.scene.supports[i].clone();
    let id = s0.id.clone();
    // 2 mm along the underside: clear, the base stays.
    let r = h.agent_ok(
        "move_support",
        json!({"id": id, "tip": [s0.tip[0] + 2.0, s0.tip[1], 10.0]}),
    );
    assert!(r.get("warning").is_none(), "{r}");
    let s1 = h.app.scene.supports[i].clone();
    assert_eq!(s1.id, id);
    assert_eq!(s1.base, s0.base, "the base stays");
    assert!((s1.tip[0] - s0.tip[0] - 2.0).abs() < 0.01, "{:?}", s1.tip);
    // Its cone leans no more than 60° from straight down.
    let n = v(s1.tip_normal).normalized();
    assert!(-n.z >= 60f64.to_radians().cos() - 1e-6, "{n:?}");
    sound(&mut h);
    // Beside the column, the shaft from that base would cross it.
    let r = h.agent_ok("move_support", json!({"id": id, "tip": [3.6, 0.0, 10.0]}));
    assert!(r.get("warning").is_none(), "{r}");
    let s2 = h.app.scene.supports[i].clone();
    assert_eq!(s2.id, id);
    assert_ne!(s2.base, s0.base, "placed again: {s2:?}");
    assert!(
        (v(s2.tip) - v([3.6, 0.0, 10.0])).length() < 0.3,
        "{:?}",
        s2.tip
    );
    sound(&mut h);
}
