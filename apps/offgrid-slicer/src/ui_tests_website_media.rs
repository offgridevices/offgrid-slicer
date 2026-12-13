//! Pictures of the app at work, for the website (offgridevices.com/slicer):
//! stills of each step by day and by night, and numbered frames for a
//! short film (shapes on the plate, the view turning, automatic supports,
//! then slicing and the layers). Not part of the normal test run:
//!   RS_UI_PICTURES=<folder> cargo test -p offgrid-slicer website_media -- --ignored
//! `website_media_check` (no pictures) checks the plate gets no warning.

use serde_json::json;

use crate::ui_tests::Harness;
use rs_scene::shape::{ShapeKind, ShapeRecipe};

fn shape(h: &mut Harness, name: &str, recipe: ShapeRecipe, rotation: [f64; 3], at: [f64; 2]) {
    let (mesh, _) = crate::add_shape::build(&recipe).expect(name);
    let id = h.app.add_mesh(name, mesh, None);
    h.step(Vec::new());
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": rotation, "position": [at[0], at[1], 0.0]}),
    );
    h.agent_ok("wait_until_idle", json!({}));
}

/// A plate worth looking at, and one that prints without a warning
/// (`website_media_check` proves it): the word OffGrid standing up, a
/// sphere, a cone and a pyramid.
fn plate(dark: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(dark);
    shape(
        &mut h,
        "OffGrid",
        ShapeRecipe {
            kind: ShapeKind::Text,
            text: "OffGrid".into(),
            letter_mm: 14.0,
            depth_mm: 4.0,
            base_mm: 2.0,
            ..Default::default()
        },
        [90.0, 0.0, 0.0],
        [0.0, 25.0],
    );
    for (name, kind, size, at) in [
        ("Sphere", ShapeKind::Sphere, [28.0; 3], [-50.0, -25.0]),
        ("Cone", ShapeKind::Cone, [30.0, 30.0, 36.0], [0.0, -25.0]),
        ("Pyramid", ShapeKind::Pyramid, [30.0; 3], [50.0, -25.0]),
    ] {
        shape(
            &mut h,
            name,
            ShapeRecipe {
                kind,
                size_mm: size,
                ..Default::default()
            },
            [0.0; 3],
            at,
        );
    }
    h.app.clear_selection();
    h.look_at_models();
    h.settle();
    h
}

/// Automatic supports for every model.
fn supports(h: &mut Harness) {
    h.click("1  Prepare");
    h.settle();
    h.click("All models");
    h.settle();
    h.agent_ok("wait_until_idle", json!({}));
    h.settle();
}

/// Slice, in the Preview step.
fn preview(h: &mut Harness) -> usize {
    h.click("2  Preview");
    h.settle();
    h.app.sliced.as_ref().expect("sliced").layers.len()
}

/// The words on screen that are warnings.
fn warnings(h: &Harness) -> Vec<String> {
    let words = [
        "suction",
        "no tip",
        "peel",
        "island",
        "Check before printing",
    ];
    let mut out: Vec<String> = h
        .texts()
        .into_iter()
        .map(|(t, _, _)| t)
        .filter(|t| words.iter().any(|w| t.contains(w)))
        .collect();
    out.dedup();
    out
}

/// A picture without the "An AI assistant is using the app" line: the
/// harness drives the app through the agent connection, a visitor doesn't.
fn picture(h: &mut Harness, name: &str) {
    h.app.agent.forget_at_work();
    h.step(Vec::new());
    h.picture(name);
}

fn turn(h: &mut Harness, yaw: f64, pitch: f64) {
    h.app.viewport.as_mut().unwrap().camera.set_view(yaw, pitch);
    h.step(Vec::new());
}

fn angle(h: &Harness) -> (f64, f64) {
    let c = &h.app.viewport.as_ref().unwrap().camera;
    (c.yaw, c.pitch)
}

#[test]
#[ignore = "checks the website plate gets no warning; run by hand"]
fn website_media_check() {
    let mut h = plate(false);
    supports(&mut h);
    let at_supports = warnings(&h);
    preview(&mut h);
    let at_preview = warnings(&h);
    eprintln!("supports: {at_supports:?}\npreview:  {at_preview:?}");
    assert!(
        at_supports
            .iter()
            .chain(&at_preview)
            .all(|t| t.starts_with("Placed")),
        "the website plate gets a warning"
    );
}

#[test]
#[ignore = "pictures for the website; run by hand with RS_UI_PICTURES"]
fn website_media() {
    // Stills, by day and by night.
    for (dark, look) in [(false, "light"), (true, "dark")] {
        let mut h = plate(dark);
        picture(&mut h, &format!("still-{look}-1-models"));
        supports(&mut h);
        picture(&mut h, &format!("still-{look}-2-supports"));
        let n = preview(&mut h);
        h.app.layer = n * 2 / 5;
        h.step(Vec::new());
        h.settle();
        picture(&mut h, &format!("still-{look}-3-preview"));
        eprintln!("{look}: warnings {:?}", warnings(&h));
    }

    // The film, by day: frame-0000.png on.
    let mut frame = 0;
    let mut shot = |h: &mut Harness| {
        picture(h, &format!("frame-{frame:04}"));
        frame += 1;
    };
    let mut h = plate(false);
    let (yaw, pitch) = angle(&h);
    for _ in 0..6 {
        shot(&mut h);
    }
    // All the way round.
    for k in 1..=48 {
        turn(&mut h, yaw + 7.5 * k as f64, pitch);
        shot(&mut h);
    }
    // Automatic supports, then half way round again.
    supports(&mut h);
    turn(&mut h, yaw, pitch);
    for _ in 0..8 {
        shot(&mut h);
    }
    for k in 1..=24 {
        turn(&mut h, yaw - 7.5 * k as f64, pitch - 0.6 * k as f64);
        shot(&mut h);
    }
    // Slice, and up through the layers.
    turn(&mut h, yaw, pitch);
    let n = preview(&mut h);
    for k in 0..=40 {
        h.app.layer = (n - 1) * k / 40;
        h.step(Vec::new());
        shot(&mut h);
    }
    for _ in 0..10 {
        shot(&mut h);
    }
}
