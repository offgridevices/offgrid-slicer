//! Supports of one model that stand on another: when that other model is
//! moved, tilted, deleted or changes shape where it stands, they are
//! routed again from their tips (their own model did not move), to where it
//! now is or to the plate, never left standing on where it was.

use crate::app::Screen;
use crate::ui_tests::Harness;

/// A block under a shelf, the shelf supported automatically with leaning
/// off, so its supports over the block stand on the block. Returns the
/// block and the shelf.
fn shelf_over_block(h: &mut Harness) -> (u64, u64) {
    let v = rs_mesh::Vec3::new;
    let place = |m: &rs_mesh::Mesh| {
        let b = m.bounds();
        let mut p = crate::app::Placement::for_mesh(m);
        p.pos = [b.center().x, b.center().y, b.min.z];
        p
    };
    let block = rs_mesh::cuboid(v(-8.0, -5.0, 0.0), v(4.0, 5.0, 10.0));
    let b = h.app.add_mesh("block", block.clone(), Some(place(&block)));
    let mut shelf = rs_mesh::cuboid(v(-20.0, -5.0, 0.0), v(-16.0, 5.0, 20.0));
    shelf.append(&rs_mesh::cuboid(v(-20.0, -5.0, 20.0), v(10.0, 5.0, 22.0)));
    let s = h.app.add_mesh("shelf", shelf.clone(), Some(place(&shelf)));
    h.step(Vec::new());
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.click("Lean supports around the model");
    h.click("Selected model");
    h.settle();
    assert!(on(h, b) > 0, "none stand on the block");
    (b, s)
}

/// How many supports stand on model `id` (not its own).
fn on(h: &Harness, id: u64) -> usize {
    let key = crate::supports::obj_key(id);
    h.app
        .scene
        .supports
        .iter()
        .filter(|s| s.base_on_model && s.object_id_base.as_deref() == Some(key.as_str()))
        .filter(|s| crate::supports::object_of(s) != Some(id))
        .count()
}

/// Every support stands on something that is there: on the plate, or on
/// the model it names, at its surface with air just off it there; and
/// none runs through a model.
fn grounded(h: &mut Harness, why: &str) {
    let models: Vec<rs_mesh::Bvh> = h
        .app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == rs_scene::ObjectKind::Model)
        .map(|o| rs_mesh::Bvh::build(&o.world_mesh()))
        .collect();
    let mut hits = Vec::new();
    for s in &h.app.scene.supports {
        if s.parent_tip_id.is_some() || s.parent_base_id.is_some() {
            continue;
        }
        if !s.base_on_model {
            assert!(s.base[2].abs() < 1e-9, "{why}: base off the plate: {s:?}");
            continue;
        }
        let id: u64 = s
            .object_id_base
            .as_deref()
            .and_then(|k| k.parse().ok())
            .unwrap_or_else(|| panic!("{why}: stands on no model: {s:?}"));
        let o = h
            .app
            .scene
            .object(id)
            .unwrap_or_else(|| panic!("{why}: stands on a deleted model: {s:?}"));
        let bvh = rs_mesh::Bvh::build(&o.world_mesh());
        let base = rs_mesh::Vec3::new(s.base[0], s.base[1], s.base[2]);
        assert!(
            bvh.closest_point(base, 0.2).is_some(),
            "{why}: base not on model {id}'s surface: {s:?}"
        );
        let out = rs_mesh::Vec3::new(s.base_normal[0], s.base_normal[1], s.base_normal[2]);
        let above = base + out.normalized() * 0.3;
        assert!(
            !models.iter().any(|m| m.contains(above, &mut hits)),
            "{why}: foot buried in a model: {s:?}"
        );
    }
    let inside = crate::support_filters::find_inside(&mut h.app);
    assert!(inside.is_empty(), "{why}: through a model: {inside:?}");
}

/// Move model `id` by `d` (mm) and turn it by `rot` (degrees) as a drag
/// or the Object panel would, then let go.
fn shift(h: &mut Harness, id: u64, d: [f64; 3], rot: [f64; 3]) {
    let mut p = h.app.placements[&id];
    for k in 0..3 {
        p.pos[k] += d[k];
        p.rot[k] += rot[k];
    }
    h.app.placements.insert(id, p);
    h.app.apply_placement(id);
    h.settle();
}

/// The block slid out from under the shelf: the shelf's supports that
/// stood on it go down to the plate (or onto it where it now is).
#[test]
fn supports_on_a_model_slid_away_are_routed_again() {
    let mut h = Harness::new();
    let (block, shelf) = shelf_over_block(&mut h);
    let count = h.app.scene.supports.len();
    shift(&mut h, block, [0.0, 40.0, 0.0], [0.0; 3]);
    grounded(&mut h, "slid away");
    assert_eq!(on(&h, block), 0, "still standing where the block was");
    assert_eq!(h.app.scene.supports.len(), count);
    assert!(crate::panels::has_supports(&h.app, shelf));
}

/// The block nudged a little, still under the shelf: the supports are
/// routed again by the click rules (to the plate where they can lean to
/// it, else onto the block where it now is), none left where it was.
#[test]
fn supports_on_a_model_nudged_stand_on_something() {
    let mut h = Harness::new();
    let (block, _) = shelf_over_block(&mut h);
    let count = h.app.scene.supports.len();
    shift(&mut h, block, [1.5, 0.0, 0.0], [0.0; 3]);
    grounded(&mut h, "nudged");
    assert_eq!(h.app.scene.supports.len(), count);
}

/// The block tilted under the shelf: the supports on it are placed again
/// on its tilted top, or the plate.
#[test]
fn supports_on_a_model_tilted_are_placed_again() {
    let mut h = Harness::new();
    let (block, _) = shelf_over_block(&mut h);
    shift(&mut h, block, [0.0; 3], [15.0, 0.0, 0.0]);
    grounded(&mut h, "tilted");
}

/// The block deleted: the supports that stood on it go to the plate.
#[test]
fn supports_on_a_deleted_model_go_to_the_plate() {
    let mut h = Harness::new();
    let (block, shelf) = shelf_over_block(&mut h);
    let count = h.app.scene.supports.len();
    h.app.click_select(block, false);
    h.app.delete_selected();
    h.settle();
    grounded(&mut h, "deleted");
    assert_eq!(h.app.scene.supports.len(), count);
    assert!(crate::panels::has_supports(&h.app, shelf));
    h.picture("supports-on-a-deleted-model");
}

/// The block's file saved again, lower, and reloaded where it stands: the
/// supports that stood on its old top stand on its new one, or the plate.
#[test]
fn supports_on_a_reloaded_model_are_routed_again() {
    let mut h = Harness::new();
    let (block, _) = shelf_over_block(&mut h);
    let count = h.app.scene.supports.len();
    let dir = std::env::temp_dir().join(format!("rs-reshaped-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("block.stl");
    let v = rs_mesh::Vec3::new;
    let lower = rs_mesh::cuboid(v(-8.0, -5.0, 0.0), v(4.0, 5.0, 6.0));
    let mut bytes = Vec::new();
    rs_mesh::io::stl::write_stl_binary(&lower, &mut bytes).unwrap();
    std::fs::write(&path, bytes).unwrap();
    h.app
        .watch
        .remember(block, path, "block".into(), 0, rs_mesh::Mat4::IDENTITY);
    crate::watch::reload(&mut h.app, block).unwrap();
    h.settle();
    std::fs::remove_dir_all(&dir).ok();
    let top = h.app.scene.object(block).unwrap().world_bounds().max.z;
    assert!((top - 6.0).abs() < 1e-6, "reloaded {top} mm tall");
    grounded(&mut h, "reloaded");
    assert_eq!(h.app.scene.supports.len(), count);
}

/// A box raised on the block's top where the shelf's supports stand: they
/// stand on the box, or elsewhere, not inside it.
#[test]
fn supports_on_a_model_raised_under_them_are_routed_again() {
    let mut h = Harness::new();
    let (block, _) = shelf_over_block(&mut h);
    let key = crate::supports::obj_key(block);
    let foot = h
        .app
        .scene
        .supports
        .iter()
        .find(|s| s.base_on_model && s.object_id_base.as_deref() == Some(key.as_str()))
        .map(|s| rs_mesh::Vec3::new(s.base[0], s.base[1], s.base[2]))
        .unwrap();
    crate::add_shape::start_stamp(&mut h.app, crate::add_shape::Stamp::Raise);
    h.app.add_shape.recipe.kind = rs_scene::ShapeKind::Cube;
    h.app.add_shape.recipe.size_mm = [4.0, 4.0, 3.0];
    crate::add_shape::stamp(&mut h.app, block, foot, rs_mesh::Vec3::Z);
    h.settle();
    let top = h.app.scene.object(block).unwrap().world_bounds().max.z;
    assert!(top > 12.0, "nothing raised: top at {top}");
    grounded(&mut h, "raised under them");
}
