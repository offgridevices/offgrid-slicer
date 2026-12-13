//! Moving a support by its handles: the tip slides over the model to a
//! new contact point, the base over the plate, Option+drag bends it, and
//! agents do the same with `move_support`. Pictures mid-drag go to
//! `RS_UI_PICTURES`.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

fn v(a: [f64; 3]) -> rs_mesh::Vec3 {
    rs_mesh::Vec3::new(a[0], a[1], a[2])
}

/// A tee (a 30 × 10 mm slab 10 mm up on a 6 mm column) with automatic
/// supports, on the Supports step with the select tool.
fn support_tee(h: &mut Harness) {
    h.add_tee();
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.click("Selected model");
    h.settle();
    h.look_at_models();
    h.step(Vec::new());
    assert!(h.app.picks_supports());
}

/// A support standing on the plate with its tip under the slab, toward
/// the slab's left end, selected.
fn pick_left_support(h: &mut Harness) -> usize {
    let i = (0..h.app.scene.supports.len())
        .filter(|&i| {
            let s = &h.app.scene.supports[i];
            !s.base_on_model
                && !s.mini
                && s.parent_base_id.is_none()
                && s.parent_tip_id.is_none()
                && (s.tip[2] - 10.0).abs() < 1e-6
                && s.tip[0] < -8.0
                && s.tip[1].abs() < 3.0
        })
        .min_by(|&a, &b| {
            let s = &h.app.scene.supports;
            s[a].tip[0].total_cmp(&s[b].tip[0])
        })
        .expect("a support under the slab's left end");
    crate::support_tools::click(&mut h.app, Some(i), false);
    look_under_slab(h);
    i
}

/// The camera low in front, just under the slab, looking a little up: the
/// tips under the slab show (the model hides handles behind it).
fn look_under_slab(h: &mut Harness) {
    let vp = h.app.viewport.as_mut().expect("viewport");
    vp.camera.target = rs_mesh::Vec3::new(-6.0, 0.0, 7.0);
    vp.camera.distance = 70.0;
    vp.camera.set_view(0.0, -3.0);
    h.step(Vec::new());
}

/// Press at `a`, move to `b` in steps (taking picture `mid` most of the
/// way there, with the button still down), release.
fn drag(h: &mut Harness, a: Pos2, b: Pos2, mods: Modifiers, mid: &str) {
    h.step(vec![Event::ModifiersChanged(mods), Event::PointerMoved(a)]);
    h.step(vec![Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: mods,
    }]);
    for k in 1..=10 {
        h.step(vec![
            Event::ModifiersChanged(mods),
            Event::PointerMoved(a + (b - a) * (k as f32 / 10.0)),
        ]);
        if k == 8 {
            h.picture(mid);
        }
    }
    h.step(vec![Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: mods,
    }]);
    h.step(vec![Event::ModifiersChanged(Modifiers::NONE)]);
}

fn through_model(h: &mut Harness, id: &str) -> bool {
    crate::support_filters::find_inside(&mut h.app).contains(id)
}

/// Seen from just under the slab, a tip under it slides along the
/// underside to where the pointer is: the contact point moves, stays on
/// the surface, the support is placed there again clear of the model,
/// only a preview changes while dragging, and one undo brings it back.
#[test]
fn dragging_the_tip_moves_the_contact_point() {
    let mut h = Harness::new();
    support_tee(&mut h);
    let i = pick_left_support(&mut h);
    let s0 = h.app.scene.supports[i].clone();
    let steps = h.app.history().len();
    // 9 mm toward the column and 2 mm back, still under the slab.
    let target = [s0.tip[0] + 9.0, s0.tip[1] + 2.0, 10.0];
    let (from, to) = (h.project(v(s0.tip)), h.project(v(target)));
    h.picture("tip-0-selected");
    let version = h.app.version;
    // Mid-drag: the scene is untouched; the preview has moved.
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=8 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * (k as f32 / 10.0),
        )]);
    }
    h.picture("tip-1-mid-drag");
    assert_eq!(h.app.version, version, "nothing rebuilt while dragging");
    assert_eq!(h.app.scene.supports[i], s0);
    let mid = crate::support_drag::preview(&h.app).expect("a preview");
    assert_eq!(mid.0, i);
    assert!(!mid.2, "a good spot");
    assert!(!mid.1.triangles.is_empty());
    for k in 9..=10 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * (k as f32 / 10.0),
        )]);
    }
    h.step(vec![Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
    h.picture("tip-2-after");
    let s1 = h.app.scene.supports[i].clone();
    assert_eq!(s1.id, s0.id);
    let off = (v(s1.tip) - v(target)).length();
    assert!(off < 0.3, "tip {:?}, wanted {target:?}", s1.tip);
    assert!(
        (s1.tip[2] - 10.0).abs() < 1e-6,
        "on the underside: {:?}",
        s1.tip
    );
    assert!(s1.tip_normal[2] < -0.5, "the cone points down");
    assert!(!s1.base_on_model && s1.base[2].abs() < 1e-9);
    assert!(!s1.auto);
    assert!(!through_model(&mut h, &s1.id));
    assert!(h.app.supports.edit.dragging.is_none());
    assert_eq!(h.app.history().len(), steps + 1, "one undo step");
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.scene.supports[i], s0);
}

/// A tip moved next to the column, where a straight drop would put the
/// base into the column, leans clear of it instead.
#[test]
fn a_moved_tip_keeps_its_shaft_out_of_the_model() {
    let mut h = Harness::new();
    support_tee(&mut h);
    let i = pick_left_support(&mut h);
    let s0 = h.app.scene.supports[i].clone();
    let target = [3.6, 0.0, 10.0];
    let (from, to) = (h.project(v(s0.tip)), h.project(v(target)));
    drag(&mut h, from, to, Modifiers::NONE, "tip-3-by-the-column");
    let s1 = h.app.scene.supports[i].clone();
    assert!((v(s1.tip) - v(target)).length() < 0.3, "{:?}", s1.tip);
    assert!(!through_model(&mut h, &s1.id), "{s1:?}");
    // Its base disc stands off the column.
    assert!(
        s1.base_on_model || s1.base[0] > 3.0 + 1.0,
        "base {:?} under the column",
        s1.base
    );
}

/// The base slides over the plate and stays on it; Option+drag on the
/// tip changes the angle and leaves the contact point where it is.
#[test]
fn base_drag_stays_on_the_plate_and_option_bends() {
    let mut h = Harness::new();
    support_tee(&mut h);
    let i = pick_left_support(&mut h);
    let s0 = h.app.scene.supports[i].clone();
    let b = h.project(v(s0.base));
    drag(
        &mut h,
        b,
        b + egui::vec2(-40.0, 15.0),
        Modifiers::NONE,
        "base-1-mid-drag",
    );
    let s1 = h.app.scene.supports[i].clone();
    assert_eq!(s1.tip, s0.tip, "the tip stays");
    assert!(!s1.base_on_model && s1.base[2] == 0.0, "{:?}", s1.base);
    assert!((v(s1.base) - v(s0.base)).length() > 1.0);
    assert!(!through_model(&mut h, &s1.id));
    // Dragged toward the column, it stops short with room for its disc.
    let c = h.project(rs_mesh::Vec3::ZERO);
    let b1 = h.project(v(s1.base));
    drag(&mut h, b1, c, Modifiers::NONE, "base-2-toward-column");
    let s2 = h.app.scene.supports[i].clone();
    assert!(!s2.base_on_model && s2.base[2] == 0.0);
    assert!(
        s2.base[0] > s1.base[0] + 1.0,
        "{:?} -> {:?}",
        s1.base,
        s2.base
    );
    assert!(!through_model(&mut h, &s2.id), "{:?}", s2.base);
    h.key(Modifiers::COMMAND, Key::Z);
    h.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.app.scene.supports[i], s0);
    // Option+drag on the tip: the angle.
    let t = h.project(v(s0.tip));
    drag(
        &mut h,
        t,
        t + egui::vec2(25.0, 0.0),
        Modifiers::ALT,
        "tip-4-option-angle",
    );
    let s3 = h.app.scene.supports[i].clone();
    assert_eq!(s3.tip, s0.tip);
    assert_ne!(s3.tip_normal, s0.tip_normal);
}

/// The handle under the pointer says what dragging it does.
#[test]
fn a_hovered_handle_says_what_it_does() {
    let mut h = Harness::new();
    support_tee(&mut h);
    let i = pick_left_support(&mut h);
    let t = h.project(v(h.app.scene.supports[i].tip));
    h.step(vec![Event::PointerMoved(t)]);
    h.step(Vec::new());
    h.picture("tip-5-hover");
    let rect = h.app.view_rect.unwrap();
    assert!(
        crate::support_drag::handle_at(&mut h.app, t, rect, false)
            .is_some_and(|d| d.part == crate::support_drag::SupportPart::Tip)
    );
    assert!(
        crate::support_drag::handle_at(&mut h.app, t, rect, true)
            .is_some_and(|d| d.part == crate::support_drag::SupportPart::TipJoin)
    );
}

/// An agent moves a support's tip and base by world point, as one undo
/// step each, and hears when the new place is poor.
#[test]
fn agents_move_supports() {
    let mut h = Harness::new();
    support_tee(&mut h);
    let i = pick_left_support(&mut h);
    let s0 = h.app.scene.supports[i].clone();
    let id = s0.id.clone();
    // A point a little below the underside snaps onto it.
    let r = h.agent_ok(
        "move_support",
        json!({"id": id, "tip": [s0.tip[0] + 5.0, s0.tip[1], 9.0]}),
    );
    let tip: Vec<f64> = r["tip"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    assert!(
        (tip[0] - s0.tip[0] - 5.0).abs() < 0.01 && (tip[2] - 10.0).abs() < 0.01,
        "{r}"
    );
    assert!(r.get("warning").is_none(), "{r}");
    assert!(!through_model(&mut h, &id));
    // The base onto the plate beside it.
    let s1 = h.app.scene.supports[i].clone();
    let r = h.agent_ok(
        "move_support",
        json!({"id": id, "base": [s1.base[0] - 3.0, s1.base[1] - 2.0]}),
    );
    assert_eq!(r["base_on_model"], json!(false), "{r}");
    assert_eq!(h.app.scene.supports[i].tip, s1.tip);
    // The slab's top faces up: allowed, with a warning.
    let r = h.agent_ok("move_support", json!({"id": id, "tip": [-10.0, 0.0, 13.0]}));
    assert!(
        r["warning"]
            .as_str()
            .is_some_and(|w| w.contains("faces up")),
        "{r}"
    );
    // Each call one undo step.
    for _ in 0..3 {
        h.key(Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(h.app.scene.supports[i], s0);
    // Nothing to move, or nowhere near a model.
    assert!(
        h.agent("move_support", json!({"id": "nope", "tip": [0, 0, 10]}))
            .is_err()
    );
    assert!(
        h.agent(
            "move_support",
            json!({"id": id, "tip": [100.0, 100.0, 50.0]})
        )
        .is_err()
    );
}

/// Timings on a real model (set `RS_RACK_STL` to an STL; P supports it):
/// a frame while a tip is dragged, the frame that puts it down, and a
/// full rebuild of every support (what each dragged frame cost before
/// the preview). Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn drag_timings_on_a_real_model() {
    let Ok(path) = std::env::var("RS_RACK_STL") else {
        eprintln!("RS_RACK_STL not set; skipped");
        return;
    };
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [path]}));
    h.settle();
    h.agent_ok("press_key", json!({"keys": "p"}));
    h.agent_ok("wait_until_idle", json!({}));
    h.settle();
    h.click("1  Prepare");
    h.settle();
    h.look_at_models();
    h.step(Vec::new());
    let n = h.app.scene.supports.len();
    // A support standing on the plate, its tip on a surface facing down.
    let i = (0..n)
        .filter(|&i| {
            let s = &h.app.scene.supports[i];
            !s.base_on_model && !s.mini && s.parent_base_id.is_none() && s.parent_tip_id.is_none()
        })
        .max_by(|&a, &b| {
            let s = &h.app.scene.supports;
            s[a].tip[2].total_cmp(&s[b].tip[2])
        })
        .expect("a support on the plate");
    crate::support_tools::click(&mut h.app, Some(i), false);
    h.step(Vec::new());
    let s0 = h.app.scene.supports[i].clone();
    let from = h.project(v(s0.tip));
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut frames = Vec::new();
    for k in 1..=30 {
        let at = from + egui::vec2(k as f32 * 2.0, k as f32 * 0.7);
        let t0 = std::time::Instant::now();
        h.step(vec![Event::PointerMoved(at)]);
        frames.push(t0.elapsed().as_secs_f64() * 1000.0);
        if k == 20 {
            h.picture("rack-mid-drag");
        }
    }
    let t0 = std::time::Instant::now();
    h.step(vec![Event::PointerButton {
        pos: from + egui::vec2(60.0, 21.0),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
    let release = t0.elapsed().as_secs_f64() * 1000.0;
    h.picture("rack-after");
    let s1 = h.app.scene.supports[i].clone();
    // A whole rebuild, as every dragged frame did before.
    let mut rebuild = Vec::new();
    for _ in 0..3 {
        h.app.changed();
        let t0 = std::time::Instant::now();
        h.step(Vec::new());
        rebuild.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    // An idle frame, for comparison.
    let t0 = std::time::Instant::now();
    h.step(Vec::new());
    let idle = t0.elapsed().as_secs_f64() * 1000.0;
    frames.sort_by(f64::total_cmp);
    eprintln!(
        "{n} supports; tip {:?} -> {:?}; drag frame median {:.1} ms, worst {:.1} ms; \
         release {:.1} ms; full rebuild frames {:?} ms; idle frame {:.1} ms",
        s0.tip,
        s1.tip,
        frames[frames.len() / 2],
        frames[frames.len() - 1],
        release,
        rebuild
            .iter()
            .map(|x| (x * 10.0).round() / 10.0)
            .collect::<Vec<_>>(),
        idle
    );
}
