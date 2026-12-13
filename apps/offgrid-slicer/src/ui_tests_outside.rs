//! Out of bounds, shown live: only the parts of a model (or its supports)
//! that lie outside the printable volume turn red, the volume's exceeded
//! edges are drawn, and the red goes the moment the model is back inside.
//! Also the model's colour: never near white, and apart from the plate and
//! the supports in both looks.

use eframe::egui::{Color32, Pos2};
use rs_mesh::Vec3;

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// The colour at a screen point of the last frame's picture.
fn at(px: &[[u8; 4]], h: &Harness, p: Pos2) -> [u8; 3] {
    let (x, y) = (p.x.round() as usize, p.y.round() as usize);
    let c = px[y * h.screen.x as usize + x];
    [c[0], c[1], c[2]]
}

/// Plainly red: the out-of-bounds mark (Oxide), not a warm grey.
fn red(c: [u8; 3]) -> bool {
    let [r, g, b] = c.map(i32::from);
    r > g + 60 && r > b + 60
}

/// A warm grey, as models, supports and the plate are.
fn grey(c: [u8; 3]) -> bool {
    let [r, g, b] = c.map(i32::from);
    (r - g).abs() < 20 && (r - b).abs() < 30
}

/// Red pixels inside the 3-D view.
fn red_in_view(px: &[[u8; 4]], h: &Harness) -> usize {
    let rect = h.app.view_rect.expect("3-D view drawn");
    let w = h.screen.x as usize;
    // Not the layer bar at the view's right edge: its handle is orange.
    let right = rect.right() - crate::layer_bar::room(&h.app);
    // Nor the view pad in the corner: its X ball is the X axis's red.
    let pad = crate::view_tools::cube_area(rect);
    (rect.top() as usize + 1..rect.bottom() as usize - 1)
        .flat_map(move |y| (rect.left() as usize + 1..right as usize - 1).map(move |x| (x, y)))
        .filter(move |&(x, y)| !pad.contains(Pos2::new(x as f32, y as f32)))
        .filter(|&(x, y)| {
            let c = px[y * w + x];
            red([c[0], c[1], c[2]])
        })
        .count()
}

/// Shift model `id` by `d` mm, as the move tool does.
fn shift(h: &mut Harness, id: u64, d: [f64; 3]) {
    let p = h.app.placements.get_mut(&id).expect("placed");
    for k in 0..3 {
        p.pos[k] += d[k];
    }
    h.app.apply_placement(id);
    h.step(Vec::new());
}

/// The model's world box.
fn bounds(h: &Harness, id: u64) -> rs_mesh::Aabb {
    h.app.scene.object(id).expect("model").world_bounds()
}

/// Look straight down (nearly) at `target` from `distance` mm.
fn look_down(h: &mut Harness, target: Vec3, distance: f64) {
    let vp = h.app.viewport.as_mut().expect("viewport");
    vp.camera.target = target;
    vp.camera.distance = distance;
    vp.camera.set_view(0.0, 89.0);
    h.step(Vec::new());
}

fn use_look(h: &mut Harness, bright: bool) {
    h.mac_dark(!bright);
}

/// A 20 mm block half past the plate's right edge is red on that half
/// only, with the plate's right side drawn in red; moved back in, the red
/// is gone at once, edges and all.
#[test]
fn half_off_the_plate_is_red_only_outside() {
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        eprintln!("no GPU adapter: skipped");
        return;
    }
    let id = h.add_block([20.0, 20.0, 10.0]);
    let edge = h.app.printer.size_x_mm / 2.0;
    let b = bounds(&h, id);
    shift(&mut h, id, [edge - b.center().x, -b.center().y, 0.0]);
    let b = bounds(&h, id);
    assert!((b.center().x - edge).abs() < 1e-6, "{b:?}");
    assert_eq!(crate::edit::outside_plate(&h.app), vec![id]);
    assert_eq!(
        crate::edit::outside_now(&mut h.app).sides,
        [false, true, false, false, false, false]
    );
    look_down(&mut h, Vec3::new(edge, 0.0, 10.0), 120.0);

    for selected in [true, false] {
        if !selected {
            h.app.clear_selection();
            h.step(Vec::new());
        }
        let px = h.picture(&format!("half-off-selected-{selected}")).unwrap();
        let inside = at(&px, &h, h.project(Vec3::new(edge - 5.0, 0.0, 10.0)));
        let outside = at(&px, &h, h.project(Vec3::new(edge + 5.0, 0.0, 10.0)));
        // Selected, the inside half is the selection blue; else grey.
        assert!(
            !red(inside) && grey(inside) != selected,
            "selected {selected}: inside half {inside:?}"
        );
        assert!(
            red(outside),
            "selected {selected}: outside half {outside:?}"
        );
        // The plate's right edge, beyond the block, is drawn red too.
        let rim = at(&px, &h, h.project(Vec3::new(edge, -25.0, 0.0)));
        assert!(red(rim), "exceeded edge {rim:?}");
    }
    // The warning stays.
    assert!(
        crate::edit::plate_warnings(&mut h.app)
            .iter()
            .any(|w| w.text.contains("is outside the printable area"))
    );

    // Back on the plate: no red anywhere in the view, at once.
    shift(&mut h, id, [-30.0, 0.0, 0.0]);
    assert!(crate::edit::outside_plate(&h.app).is_empty());
    assert_eq!(crate::edit::outside_now(&mut h.app).sides, [false; 6]);
    let px = h.picture("half-off-moved-back").unwrap();
    assert_eq!(red_in_view(&px, &h), 0);
    let block = at(&px, &h, h.project(Vec3::new(edge - 25.0, 0.0, 10.0)));
    assert!(grey(block), "{block:?}");
}

/// A block taller than the printer is red above the top of the build
/// volume only, and the volume's top edges are drawn in red.
#[test]
fn too_tall_is_red_only_at_the_top() {
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        eprintln!("no GPU adapter: skipped");
        return;
    }
    let top = h.app.printer.size_z_mm;
    let id = h.add_block([20.0, 20.0, top + 20.0]);
    let b = bounds(&h, id);
    shift(&mut h, id, [-b.center().x, -b.center().y, 0.0]);
    h.app.clear_selection();
    assert_eq!(
        crate::edit::outside_now(&mut h.app).sides,
        [false, false, false, false, false, true]
    );
    // From the front, level with the top of the volume.
    let vp = h.app.viewport.as_mut().unwrap();
    vp.camera.target = Vec3::new(0.0, 0.0, top);
    vp.camera.distance = 200.0;
    vp.camera.set_view(0.0, 0.0);
    h.step(Vec::new());
    let px = h.picture("too-tall").unwrap();
    let front = -10.0;
    let below = at(&px, &h, h.project(Vec3::new(0.0, front, top - 8.0)));
    let above = at(&px, &h, h.project(Vec3::new(0.0, front, top + 8.0)));
    let low = at(&px, &h, h.project(Vec3::new(0.0, front, top - 40.0)));
    assert!(grey(below), "below the top {below:?}");
    assert!(grey(low), "lower down {low:?}");
    assert!(red(above), "above the top {above:?}");

    // Sunk through the plate instead, it is red below it and no longer
    // at the top.
    shift(&mut h, id, [0.0, 0.0, -25.0]);
    assert_eq!(
        crate::edit::outside_now(&mut h.app).sides,
        [false, false, false, false, true, false]
    );
    let px = h.picture("too-tall-sunk").unwrap();
    assert!(grey(at(
        &px,
        &h,
        h.project(Vec3::new(0.0, front, top - 8.0))
    )));
    let vp = h.app.viewport.as_mut().unwrap();
    vp.camera.target = Vec3::new(0.0, 0.0, 0.0);
    vp.camera.set_view(0.0, -10.0);
    h.step(Vec::new());
    let px = h.picture("too-tall-sunk-below").unwrap();
    let under = at(&px, &h, h.project(Vec3::new(0.0, front, -8.0)));
    let over = at(&px, &h, h.project(Vec3::new(0.0, front, 8.0)));
    assert!(red(under), "below the plate {under:?}");
    assert!(grey(over), "above the plate {over:?}");
}

/// Supports reaching past the plate are marked too.
#[test]
fn supports_past_the_plate_are_red() {
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        eprintln!("no GPU adapter: skipped");
        return;
    }
    let id = h.add_block([10.0, 10.0, 5.0]);
    let edge = h.app.printer.size_x_mm / 2.0;
    let b = bounds(&h, id);
    // The block well inside, near the right edge; one support leaning
    // out past it.
    shift(
        &mut h,
        id,
        [edge - 15.0 - b.center().x, -b.center().y, 10.0],
    );
    h.app.scene.supports.push(rs_scene::ParametricSupport {
        id: "out".into(),
        object_id_tip: Some(crate::supports::obj_key(id)),
        tip: [edge - 15.0, 0.0, 10.0],
        tip_normal: [0.0, 0.0, -1.0],
        base: [edge + 6.0, 0.0, 0.0],
        ..Default::default()
    });
    h.app.changed();
    h.app.clear_selection();
    h.step(Vec::new());
    assert!(crate::edit::outside_plate(&h.app).is_empty());
    assert!(crate::edit::outside_now(&mut h.app).supports);
    assert!(crate::edit::outside_now(&mut h.app).sides[1]);
    look_down(&mut h, Vec3::new(edge, 0.0, 5.0), 90.0);
    let px = h.picture("support-past-the-plate").unwrap();
    assert!(red_in_view(&px, &h) > 50);
    let block = at(&px, &h, h.project(Vec3::new(edge - 15.0, 0.0, 15.0)));
    assert!(grey(block), "{block:?}");
}

/// In both looks the model is a mid grey: never near white, apart from
/// the plate, from its supports and from the out-of-bounds red, selected
/// or not.
#[test]
fn model_reads_apart_from_plate_and_supports() {
    for bright in [true, false] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            eprintln!("no GPU adapter: skipped");
            return;
        }
        use_look(&mut h, bright);
        let look = if bright { "bright" } else { "dark" };
        let id = h.add_block([30.0, 30.0, 12.0]);
        let b = bounds(&h, id);
        shift(&mut h, id, [-b.center().x, -b.center().y, 0.0]);
        h.app.clear_selection();
        let vp = h.app.viewport.as_mut().unwrap();
        vp.camera.target = Vec3::new(0.0, 0.0, 6.0);
        vp.camera.distance = 160.0;
        h.step(Vec::new());
        let px = h.picture(&format!("{look}-model")).unwrap();
        let sum = |c: [u8; 3]| c.iter().map(|&v| u32::from(v)).sum::<u32>();
        let plate = at(&px, &h, h.project(Vec3::new(-45.0, 30.0, 0.0)));
        // The top and two sides the camera sees.
        for p in [
            Vec3::new(0.0, 0.0, 12.0),
            Vec3::new(0.0, -15.0, 6.0),
            Vec3::new(-15.0, 0.0, 6.0),
        ] {
            let c = at(&px, &h, h.project(p));
            assert!(
                c.iter().all(|&v| v < 200),
                "{look}: near white {c:?} at {p:?}"
            );
            assert!(grey(c), "{look}: {c:?}");
            assert!(
                sum(c).abs_diff(sum(plate)) > 75,
                "{look}: model {c:?} vs plate {plate:?}"
            );
        }
        h.app.click_select(id, false);
        h.step(Vec::new());
        let px = h.picture(&format!("{look}-model-selected")).unwrap();
        let c = at(&px, &h, h.project(Vec3::new(0.0, 0.0, 12.0)));
        assert!(c.iter().all(|&v| v < 215), "{look}: selected {c:?}");

        // A model among its supports, as on the Export step.
        h.app.delete_selected();
        h.add_tee();
        h.click("1  Prepare");
        h.click("Selected model");
        h.settle();
        assert!(h.app.scene.supports.len() >= 4);
        h.app.clear_selection();
        h.click("2  Preview");
        h.settle();
        let px = h.picture(&format!("{look}-supports")).unwrap();
        let model = theme_color(color::model());
        let support = theme_color(color::support());
        let diff = |a: Color32, b: Color32| {
            (i32::from(a.r()) - i32::from(b.r())).abs()
                + (i32::from(a.g()) - i32::from(b.g())).abs()
                + (i32::from(a.b()) - i32::from(b.b())).abs()
        };
        assert!(
            diff(model, support) > 120,
            "{look}: {model:?} vs {support:?}"
        );
        assert!(
            red_in_view(&px, &h) == 0,
            "{look}: red on a plate that fits"
        );
    }
}

/// The model named by `RS_RACK_STL` prepared with P, on each step and in
/// both looks, for a person to check (`RS_UI_PICTURES`). Skipped when the
/// variable is unset.
#[test]
fn own_model_pictures() {
    let Ok(path) = std::env::var("RS_RACK_STL") else {
        return;
    };
    for bright in [false, true] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            return;
        }
        use_look(&mut h, bright);
        let look = if bright { "bright" } else { "dark" };
        let mesh = rs_mesh::load_model(&path).unwrap().remove(0).mesh;
        let id = h.add_mesh(mesh);
        h.settle();
        h.picture(&format!("own-{look}-0-added"));
        // Pushed half off the plate.
        let edge = h.app.printer.size_x_mm / 2.0;
        let b = bounds(&h, id);
        shift(&mut h, id, [edge - b.center().x, 0.0, 0.0]);
        h.picture(&format!("own-{look}-1-half-off"));
        shift(&mut h, id, [b.center().x - edge, 0.0, 0.0]);
        h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::P);
        h.settle();
        h.picture(&format!("own-{look}-2-after-p"));
        h.app.clear_selection();
        h.step(Vec::new());
        h.picture(&format!("own-{look}-3-unselected"));
    }
}

fn theme_color(c: [f32; 4]) -> Color32 {
    let [r, g, b, _] = c.map(|v| (v * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}
