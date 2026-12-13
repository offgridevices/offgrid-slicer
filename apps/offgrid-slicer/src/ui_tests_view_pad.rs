//! The view pad in the 3-D view's corner: an X, Y and Z ball for each
//! side (a ring for the opposite one). A click on one glides to look from
//! it; a drag on the pad turns the view, and with Shift snaps to the
//! nearest side, edge or corner; its chips go home, turn around and switch
//! the lens. Agents press every one of the 26 ways of looking by name.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use serde_json::json;

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;
use crate::view_tools::{CubeSpot, cube_area, cube_center, cube_spot_at, view_name};
use crate::viewport::Camera;

fn camera(h: &Harness) -> Camera {
    h.app.viewport.as_ref().expect("a 3-D view").camera
}

/// Frames enough for a glide to finish.
fn calm(h: &mut Harness) {
    let t0 = std::time::Instant::now();
    while h.app.camera_move.is_some() {
        assert!(t0.elapsed().as_secs() < 5, "the glide never ended");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    h.step(Vec::new());
}

/// The angle of looking from `dir`.
fn view_of(dir: [i8; 3]) -> (f64, f64) {
    CubeSpot {
        name: String::new(),
        dir,
    }
    .view()
}

/// The camera looks from (yaw, pitch), the turn taken the short way.
fn looks(h: &Harness, (yaw, pitch): (f64, f64)) -> bool {
    let c = camera(h);
    let turn = (c.yaw - yaw + 540.0).rem_euclid(360.0) - 180.0;
    turn.abs() < 0.01 && (c.pitch - pitch).abs() < 0.01
}

fn set_view(h: &mut Harness, yaw: f64, pitch: f64) {
    h.app.viewport.as_mut().unwrap().camera.set_view(yaw, pitch);
    h.step(Vec::new());
}

/// Where the pointer takes the ball or ring of `dir`, if it shows.
fn spot_point(h: &Harness, dir: [i8; 3]) -> Option<Pos2> {
    let v = h.app.view_rect.expect("3-D view");
    let area = cube_area(v);
    let cam = camera(h);
    (0..80 * 80)
        .map(|k| {
            Pos2::new(
                area.left() + area.width() * (k % 80) as f32 / 80.0,
                area.top() + area.height() * (k / 80) as f32 / 80.0,
            )
        })
        .find(|&p| cube_spot_at(&cam, v, p).is_some_and(|s| s.dir == dir))
}

fn drag(h: &mut Harness, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.hold(modifiers);
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers,
    }]);
    for k in 1..=10 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * (k as f32 / 10.0),
        )]);
    }
    h.step(vec![Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers,
    }]);
    h.step(Vec::new());
    h.hold(Modifiers::NONE);
}

const SIDES: [[i8; 3]; 6] = [
    [0, 0, 1],
    [0, 0, -1],
    [0, -1, 0],
    [0, 1, 0],
    [-1, 0, 0],
    [1, 0, 0],
];

/// Each side's ball or ring, clicked where it shows, glides to look from
/// that side; a ring is the side opposite its axis. The model never moves.
#[test]
fn each_ball_and_ring_looks_from_its_side() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    let before = h.app.placements[&id];
    for dir in SIDES {
        // From a corner view every ball and ring shows clear of the others.
        set_view(&mut h, -40.0, 30.0);
        let p = spot_point(&h, dir).unwrap_or_else(|| panic!("{dir:?} not on the pad"));
        h.click_at(p);
        assert!(h.app.camera_move.is_some(), "{dir:?}: a glide, not a jump");
        calm(&mut h);
        assert!(
            looks(&h, view_of(dir)),
            "{dir:?}: looks from {:?}",
            camera(&h)
        );
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["view_angle"]["looking_from"], json!(view_name(dir)));
    }
    assert_eq!(h.app.placements[&id], before, "the pad moved the model");
}

/// Agents press all 26 ways of looking (6 sides, 12 edges, 8 corners) by
/// name, and find them, the chips and the pad in get_controls.
#[test]
fn every_way_of_looking_is_a_named_button() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.step(Vec::new());
    let controls = h.agent_ok("get_controls", json!({}));
    let names: Vec<String> = controls
        .to_string()
        .split("\"name\":\"")
        .skip(1)
        .filter_map(|s| s.split('"').next().map(str::to_string))
        .collect();
    let mut dirs = Vec::new();
    for z in [-1i8, 0, 1] {
        for y in [-1i8, 0, 1] {
            for x in [-1i8, 0, 1] {
                if [x, y, z] != [0, 0, 0] {
                    dirs.push([x, y, z]);
                }
            }
        }
    }
    for name in [
        "View cube",
        "Home view",
        "Turn around",
        "Perspective or flat",
    ] {
        assert!(names.iter().any(|n| n == name), "no {name:?} in {names:?}");
    }
    for dir in dirs {
        let name = view_name(dir);
        assert!(names.contains(&name), "no {name:?} in get_controls");
        set_view(&mut h, 123.0, -17.0);
        h.agent_ok("click", json!({"name": name}));
        calm(&mut h);
        assert!(
            looks(&h, view_of(dir)),
            "{name}: looks from {:?}",
            camera(&h)
        );
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["view_angle"]["looking_from"], json!(name));
    }
    assert!(h.has("Look from the top") || h.find("Look from the top").is_some());
    assert_eq!(view_name([1, -1, 1]), "Look from top front right");
}

/// A drag on the pad turns the view as a drag in the view does; with
/// Shift held it snaps, when let go, to the nearest side, edge or corner.
#[test]
fn a_drag_on_the_pad_turns_the_view_and_shift_snaps() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 20.0]);
    let before = h.app.placements[&id];
    h.step(Vec::new());
    let v = h.app.view_rect.unwrap();
    let c = cube_center(v);
    // Between the balls: a point on the pad that is none of them.
    let start = (0..36)
        .map(|k| c + Vec2::angled(k as f32 * 10f32.to_radians()) * 40.0)
        .find(|&p| cube_spot_at(&camera(&h), v, p).is_none())
        .expect("a free spot on the pad");
    let yaw = camera(&h).yaw;
    drag(
        &mut h,
        start,
        start + Vec2::new(-80.0, 0.0),
        Modifiers::NONE,
    );
    assert!((camera(&h).yaw - yaw).abs() > 10.0, "{:?}", camera(&h));
    assert!(
        crate::view_tools::looking_from(&camera(&h)).is_none(),
        "no snap without Shift"
    );
    drag(
        &mut h,
        start,
        start + Vec2::new(30.0, 12.0),
        Modifiers::SHIFT,
    );
    calm(&mut h);
    let snapped = crate::view_tools::looking_from(&camera(&h));
    assert!(snapped.is_some(), "Shift snaps: {:?}", camera(&h));
    assert_eq!(h.app.placements[&id], before);
    assert!(h.app.axis_drag.is_none());
}

/// The chips: Home glides home, Turn around (and key 7) looks from the
/// opposite side, the lens switches perspective; a double-click on the
/// pad goes home.
#[test]
fn the_chips_go_home_turn_around_and_switch_the_lens() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.step(Vec::new());
    let home = h.app.home_camera().unwrap();
    set_view(&mut h, 30.0, 20.0);
    h.click("Turn around");
    calm(&mut h);
    assert!(looks(&h, (-150.0, 20.0)), "{:?}", camera(&h));
    h.key(Modifiers::NONE, Key::Num7);
    calm(&mut h);
    assert!(looks(&h, (30.0, 20.0)), "{:?}", camera(&h));
    let ortho = camera(&h).ortho;
    h.click("Perspective or flat");
    assert_eq!(camera(&h).ortho, !ortho);
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["view_angle"]["perspective"], json!(ortho));
    h.click("Perspective or flat");
    assert_eq!(camera(&h).ortho, ortho);
    h.click("Home view");
    calm(&mut h);
    assert!(looks(&h, (home.yaw, home.pitch)));
    set_view(&mut h, 100.0, 10.0);
    h.agent_ok("click", json!({"name": "View cube", "double": true}));
    calm(&mut h);
    assert!(looks(&h, (home.yaw, home.pitch)));
}

/// Pictures of the pad by day and by night, from the starting angle and
/// with the Z ball under the pointer (saved when RS_UI_PICTURES names a
/// folder); the pad and the three axis colours show.
#[test]
fn view_pad_pictures() {
    for (dark, look) in [(false, "light"), (true, "dark")] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_block([20.0, 20.0, 20.0]);
        h.step(Vec::new());
        let away = h.app.view_rect.unwrap().center();
        h.step(vec![Event::PointerMoved(away)]);
        h.step(Vec::new());
        if let Some(px) = h.picture(&format!("view_pad_home_{look}")) {
            assert!(
                h.count_color(&px, color::view_pad()) > 400,
                "{look}: the pad"
            );
            for c in color::AXES {
                assert!(h.count_color(&px, c) > 40, "{look}: axis {c:?}");
            }
        }
        let z = spot_point(&h, [0, 0, 1]).expect("the Z ball");
        h.step(vec![Event::PointerMoved(z)]);
        h.step(Vec::new());
        h.step(Vec::new());
        assert_eq!(h.cursor, eframe::egui::CursorIcon::PointingHand, "{look}");
        h.picture(&format!("view_pad_hover_z_{look}"));
        h.click_at(z);
        calm(&mut h);
        h.step(vec![Event::PointerMoved(away)]);
        h.step(Vec::new());
        h.picture(&format!("view_pad_after_z_{look}"));
    }
}

/// Each tip shows its own words (a chip's, not the pad's, though the pad's
/// box reaches under the chips), and to the left of the pad: never over
/// the pad, its chips or the panel beside the view.
#[test]
fn the_tips_show_left_of_the_pad() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.step(Vec::new());
    let v = h.app.view_rect.unwrap();
    let area = cube_area(v);
    let right = spot_point(&h, [1, 0, 0]).expect("the X ball");
    let find = |h: &Harness, name: &str| h.find(name).unwrap_or_else(|| panic!("no {name:?}"));
    let points = [
        (right, "Look from the right"),
        (find(&h, "Home view").center(), "Home view"),
        (
            find(&h, "Turn around").center(),
            "Turn around: look from the opposite side",
        ),
        (
            find(&h, "Perspective or flat").center(),
            "Perspective: click for a flat view",
        ),
    ];
    for (p, words) in points {
        h.step(vec![Event::PointerMoved(v.center())]);
        h.step(Vec::new());
        h.step(vec![Event::PointerMoved(p)]);
        for _ in 0..60 {
            h.step(Vec::new());
        }
        let texts = h.texts();
        let tip = texts
            .iter()
            .find(|(t, ..)| t.starts_with(words))
            .unwrap_or_else(|| {
                panic!(
                    "no tip {words:?} at {p:?}: {:?}",
                    texts.iter().map(|t| &t.0).collect::<Vec<_>>()
                )
            });
        assert!(
            !texts
                .iter()
                .any(|(t, ..)| t.starts_with("Drag to turn the view")),
            "{words}: the pad's tip shows too"
        );
        assert!(
            tip.1.right() <= area.left(),
            "{words}: {:?} over the pad {area:?}",
            tip.1
        );
        assert!(
            v.contains_rect(tip.1),
            "{words}: {:?} out of the view {v:?}",
            tip.1
        );
    }
}
