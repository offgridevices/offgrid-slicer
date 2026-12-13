//! The Objects list, docked at the top of the Prepare and Supports panels,
//! and the view cube's Home: pictures in both looks for a person to check
//! (`RS_UI_PICTURES`), and the rules they keep.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;
use crate::viewport::Camera;

/// The app in the bright look (`true`) or the dark one.
fn in_look(bright: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(!bright);
    h
}

/// Frames enough for a glide or a fade to finish.
fn calm(h: &mut Harness) {
    for _ in 0..20 {
        h.step(Vec::new());
    }
    h.settle();
}

/// `n` small models with names that sort differently from how they were
/// added.
fn add_models(h: &mut Harness, n: usize) -> Vec<u64> {
    let names = [
        "Rook", "Bishop", "Knight", "Queen", "King", "Pawn", "Dragon", "Tower", "Gear", "Bracket",
        "Hinge", "Clip", "Lid", "Base", "Stand", "Figure", "Bust", "Ring", "Charm", "Token",
    ];
    let mut ids = Vec::new();
    for k in 0..n {
        let mesh = rs_mesh::cuboid(
            rs_mesh::Vec3::ZERO,
            rs_mesh::Vec3::new(8.0, 8.0, 4.0 + k as f64),
        );
        ids.push(h.app.add_mesh(names[k % names.len()], mesh, None));
    }
    h.app.clear_selection();
    h.step(Vec::new());
    ids
}

fn camera(h: &Harness) -> Camera {
    h.app.viewport.as_ref().expect("a 3-D view").camera
}

/// How far apart two views are: degrees of angle plus millimetres of
/// target and distance.
fn apart(a: &Camera, b: &Camera) -> f64 {
    let turn = ((a.yaw - b.yaw + 540.0).rem_euclid(360.0) - 180.0).abs();
    turn + (a.pitch - b.pitch).abs()
        + (a.target - b.target).length()
        + (a.distance - b.distance).abs()
}

/// Turn the camera well away from home.
fn look_away(h: &mut Harness) {
    let vp = h.app.viewport.as_mut().unwrap();
    vp.camera.set_view(140.0, -20.0);
    vp.camera.target = rs_mesh::Vec3::new(60.0, -40.0, 5.0);
    vp.camera.distance *= 0.3;
    h.step(Vec::new());
}

#[test]
fn view_pictures() {
    for (bright, look) in [(true, "bright"), (false, "dark")] {
        for n in [0, 1, 20] {
            let mut h = in_look(bright);
            let ids = add_models(&mut h, n);
            if let Some(&id) = ids.get(1) {
                h.app.click_select(id, false);
            }
            if n == 20 {
                // A hidden one.
                h.app.set_visible(ids[2], false);
            }
            h.app.home_view();
            calm(&mut h);
            h.picture(&format!("{look}-objects-{n}"));
            if n == 20 {
                h.app.screen = Screen::Prepare;
                calm(&mut h);
                h.picture(&format!("{look}-objects-supports"));
            }
        }
    }
}

/// Home glides back to the starting angle, framing the plate and the
/// models, from its button, a double-click on the cube, Option+H and an
/// agent; the glide is short and never overshoots; a view chosen while it
/// glides wins.
#[test]
fn home_view_glides_back() {
    let mut h = Harness::new();
    // The start view, and Home on an empty plate, show the whole plate.
    let view = h.app.view_rect.unwrap();
    let home = h.app.home_camera().unwrap();
    let start = Camera::default();
    assert_eq!((home.yaw, home.pitch), (start.yaw, start.pitch));
    let aspect = f64::from(view.width() / view.height());
    let (hx, hy) = (h.app.printer.size_x_mm / 2.0, h.app.printer.size_y_mm / 2.0);
    let inside = |c: &Camera, p: rs_mesh::Vec3| {
        c.project(p, aspect)
            .is_some_and(|n| n[0].abs() <= 1.0 && n[1].abs() <= 1.0)
    };
    for (x, y) in [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)] {
        assert!(
            inside(&home, rs_mesh::Vec3::new(x, y, 0.0)),
            "plate corner {x}, {y}"
        );
    }

    // A tall model off to one side: Home shows it too.
    let tall = h.add_block([10.0, 10.0, 150.0]);
    if let Some(p) = h.app.placements.get_mut(&tall) {
        p.pos[0] = hx - 10.0;
    }
    h.app.apply_placement(tall);
    h.step(Vec::new());
    let home = h.app.home_camera().unwrap();
    let b = h.app.scene.bounds();
    assert!(inside(&home, b.max) && inside(&home, b.min));
    for (x, y) in [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)] {
        assert!(
            inside(&home, rs_mesh::Vec3::new(x, y, 0.0)),
            "plate corner {x}, {y}"
        );
    }

    // The button: a glide of about a fifth of a second, each frame nearer,
    // none past.
    look_away(&mut h);
    h.click("Home view");
    let mut frames = 0;
    let mut gap = apart(&camera(&h), &home);
    while h.app.camera_move.is_some() {
        h.step(Vec::new());
        let now = apart(&camera(&h), &home);
        assert!(now <= gap + 1e-9, "the glide went back: {now} after {gap}");
        gap = now;
        frames += 1;
        assert!(frames < 30, "the glide is short");
    }
    assert!(frames >= 6, "a glide, not a jump: {frames} frames");
    assert!(apart(&camera(&h), &home) < 1e-6);

    // A double-click on the cube.
    look_away(&mut h);
    h.agent_ok("click", json!({"name": "View cube", "double": true}));
    calm(&mut h);
    assert!(apart(&camera(&h), &home) < 1e-6);

    // Option+H, and an agent pressing it.
    look_away(&mut h);
    h.key(Modifiers::ALT, Key::H);
    calm(&mut h);
    assert!(apart(&camera(&h), &home) < 1e-6);
    look_away(&mut h);
    h.agent_ok("press_key", json!({"keys": "alt+h"}));
    calm(&mut h);
    assert!(apart(&camera(&h), &home) < 1e-6);

    // A side of the cube chosen during the glide wins.
    look_away(&mut h);
    h.click("Home view");
    h.key(Modifiers::NONE, Key::Num1);
    calm(&mut h);
    assert_eq!(camera(&h).pitch, 89.0, "the top view stays");
    assert!(h.app.camera_move.is_none());
}
