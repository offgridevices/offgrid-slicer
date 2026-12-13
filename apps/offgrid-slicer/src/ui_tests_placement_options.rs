//! "Only supports that stand on the plate" and "Only where painted":
//! automatic supports kept off the model, or kept to the painted area, by
//! mouse and by agent, and kept in support presets.

use serde_json::json;

use crate::ui_tests::Harness;

/// A shelf over a block: with leaning off, the supports under the shelf
/// stand on the block.
fn shelf_over_block(h: &mut Harness) -> u64 {
    let v = rs_mesh::Vec3::new;
    let place = |m: &rs_mesh::Mesh| {
        let b = m.bounds();
        let mut p = crate::app::Placement::for_mesh(m);
        p.pos = [b.center().x, b.center().y, b.min.z];
        p
    };
    let block = rs_mesh::cuboid(v(-8.0, -5.0, 0.0), v(4.0, 5.0, 10.0));
    h.app.add_mesh("block", block.clone(), Some(place(&block)));
    let mut shelf = rs_mesh::cuboid(v(-20.0, -5.0, 0.0), v(-16.0, 5.0, 20.0));
    shelf.append(&rs_mesh::cuboid(v(-20.0, -5.0, 20.0), v(10.0, 5.0, 22.0)));
    let id = h.app.add_mesh("shelf", shelf.clone(), Some(place(&shelf)));
    h.step(Vec::new());
    id
}

/// The support check of `model` after placement: it measures the supports
/// that stayed, not those placement found before they were left out.
fn checked(h: &Harness, model: u64) -> rs_supports::Quality {
    let c = crate::support_check::fresh(&h.app).expect("a support check of these supports");
    let m = c
        .models
        .iter()
        .find(|m| m.id == model)
        .expect("the model's check");
    assert_eq!(
        m.quality.supports + m.quality.braces,
        h.app.scene.supports.len(),
        "{:?}",
        m.quality
    );
    m.quality.clone()
}

/// Supports that start on a model (a branch starts on its parent).
fn on_model(h: &Harness) -> usize {
    h.app
        .scene
        .supports
        .iter()
        .filter(|s| s.stands_on_model())
        .count()
}

#[test]
fn plate_only_leaves_out_supports_on_the_model() {
    let mut h = Harness::new();
    let shelf = shelf_over_block(&mut h);
    h.click("1  Prepare");
    // Leaning off, so some supports stand on the block.
    if h.app.supports.auto.route_around {
        h.click("Lean supports around the model");
    }
    h.click("Selected model");
    h.settle();
    let all = h.app.scene.supports.len();
    assert!(on_model(&h) > 0, "the control: some stand on the block");
    // By mouse: none on the model now, the rest as before, and a note.
    h.click("Only supports that stand on the plate");
    assert!(h.app.supports.auto.plate_only);
    h.click("Selected model");
    h.settle();
    assert_eq!(on_model(&h), 0, "{:?}", h.app.scene.supports);
    let left = h.app.scene.supports.len();
    assert!(left > 0 && left < all, "{left} of {all}");
    assert_eq!(checked(&h, shelf).on_model, 0);
    assert!(
        h.app
            .supports
            .auto_notes
            .other
            .iter()
            .any(|n| n.contains("would stand on the model")),
        "{:?}",
        h.app.supports.auto_notes.other
    );
    // Every support left stands on the plate or on one that does.
    let ids: std::collections::HashSet<&str> =
        h.app.scene.supports.iter().map(|s| s.id.as_str()).collect();
    for s in &h.app.scene.supports {
        if let Some(p) = &s.parent_base_id {
            assert!(ids.contains(p.as_str()), "{s:?}");
        }
    }
}

#[test]
fn painted_only_keeps_to_the_painted_area() {
    let mut h = Harness::new();
    let id = h.add_tee();
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let all = h.app.scene.supports.len();
    assert!(all > 0);
    // By agent: nothing painted, so no supports and a note says why.
    h.agent_ok("click", json!({"name": "Only where painted"}));
    assert!(h.app.supports.auto.painted_only);
    h.click("Selected model");
    h.settle();
    assert!(h.app.scene.supports.is_empty());
    assert!(
        h.app
            .supports
            .auto_notes
            .other
            .iter()
            .any(|n| n.contains("nothing is painted")),
        "{:?}",
        h.app.supports.auto_notes.other
    );
    // Paint one of the slab's two underside triangles: only tips on it.
    let world = h.app.scene.object(id).unwrap().world_mesh();
    let under = (0..world.triangles.len())
        .find(|&t| {
            let v = world.triangle(t);
            world.face_normal(t).z < -0.9 && v.iter().all(|p| p.z > 5.0)
        })
        .expect("the slab's underside");
    crate::support_tools::paint_all(&mut h.app, id);
    h.app
        .supports
        .edit
        .paint
        .as_mut()
        .unwrap()
        .triangles
        .retain(|&t| t as usize == under);
    h.click("Selected model");
    h.settle();
    let kept = h.app.scene.supports.len();
    assert!(kept > 0 && kept < all, "{kept} of {all}");
    // The check sees the unpainted half go unheld.
    let q = checked(&h, id);
    assert!(!q.uncovered.is_empty() || q.islands_left > 0, "{q:?}");
    let [a, b, c] = world.triangle(under);
    // How far inside the edge p→q a point is, mm (by the triangle's turn).
    let turn = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).signum();
    let inside = |p: rs_mesh::Vec3, q: rs_mesh::Vec3, x: [f64; 3]| {
        let cross = (q.x - p.x) * (x[1] - p.y) - (q.y - p.y) * (x[0] - p.x);
        turn * cross / (q - p).length()
    };
    let key = crate::supports::obj_key(id);
    for s in &h.app.scene.supports {
        if s.parent_tip_id.is_some() || s.object_id_tip.as_deref() != Some(&key) {
            continue;
        }
        // On the painted triangle, allowing a millimetre for the contact.
        for (p, q) in [(a, b), (b, c), (c, a)] {
            assert!(inside(p, q, s.tip) > -1.0, "{s:?} off the painted triangle");
        }
    }
}

#[test]
fn presets_keep_both_and_agents_set_them() {
    // Presets are saved in the settings folder: a fresh one here.
    let dir = std::env::temp_dir().join(format!("rs-placement-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::in_folder(Some(dir.clone()));
    crate::settings_ui::startup(&mut h.app);
    h.add_block([10.0, 10.0, 10.0]);
    h.click("1  Prepare");
    h.agent_ok(
        "click",
        json!({"name": "Only supports that stand on the plate"}),
    );
    h.agent_ok("click", json!({"name": "Only where painted"}));
    let a = &h.app.supports.auto;
    assert!(a.plate_only && a.painted_only);
    assert_eq!(crate::support_presets::modified(&h.app), Some(true));
    h.agent_ok(
        "support_presets",
        json!({"action": "save_new", "name": "Clean"}),
    );
    let shown = h.agent_ok(
        "support_presets",
        json!({"action": "show", "name": "Clean"}),
    );
    assert_eq!(
        shown["values"]["auto"]["plate_only"],
        json!(true),
        "{shown}"
    );
    assert_eq!(shown["values"]["auto"]["painted_only"], json!(true));
    // Medium has both off; picking Clean turns them on again.
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Medium"}),
    );
    assert!(!h.app.supports.auto.plate_only && !h.app.supports.auto.painted_only);
    h.agent_ok(
        "support_presets",
        json!({"action": "pick", "name": "Clean"}),
    );
    assert!(h.app.supports.auto.plate_only && h.app.supports.auto.painted_only);
    let _ = std::fs::remove_dir_all(&dir);
}
