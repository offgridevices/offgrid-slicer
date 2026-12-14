//! Probe tests (test campaign, angle "supports"): supports placed in the
//! app, then the model scaled, tilted or moved, and supports added by
//! click next to another model. Tests that expose a real problem are
//! `#[ignore = "bug: SUPPORTS-n"]` (see the campaign report).

use rs_mesh::{Bvh, Mesh, Vec3, cuboid};
use rs_scene::ParametricSupport;
use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A slab 20 mm up over a block on the plate, held by a back wall: the
/// supports under the slab over the block must lean around it, and
/// branches and minis appear with the right options.
fn step_model() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 5.0));
    m.append(&cuboid(v(-2.0, 20.0, 0.0), v(37.0, 22.0, 22.0)));
    m.append(&cuboid(v(-2.0, 0.0, 20.0), v(37.0, 20.0, 22.0)));
    m
}

/// The model (world mesh) of object `id`.
fn world(h: &Harness, id: u64) -> Mesh {
    h.app.scene.object(id).unwrap().world_mesh()
}

/// Supports whose axis runs through `model` past their contacts, and
/// supports whose tip is not on `model` (braces left out).
fn unsound(model: &Mesh, supports: &[ParametricSupport]) -> (Vec<String>, Vec<String>) {
    let bvh = Bvh::build(model);
    let build = rs_supports::BuildOptions::default();
    let b = rs_supports::SupportBuilder::new(supports, &build);
    let mut hits = Vec::new();
    let mut through = Vec::new();
    let mut off = Vec::new();
    for (i, s) in supports.iter().enumerate() {
        let Some(ax) = b.axis(i) else { continue };
        if s.parent_tip_id.is_none() && bvh.closest_point(ax.tip, 0.3).is_none() {
            off.push(format!("{} tip {:?}", s.id, s.tip));
        }
        let segs = [
            (ax.tip, ax.tip_join, 0.4, 0.0),
            (ax.tip_join, ax.base_join, 0.0, 0.0),
            (
                ax.base_join,
                ax.base,
                0.0,
                if s.base_on_model { 0.4 } else { 0.0 },
            ),
        ];
        'seg: for (p, q, skip_a, skip_b) in segs {
            let d = q - p;
            let len = d.length();
            if len <= skip_a + skip_b {
                continue;
            }
            let n = ((len - skip_a - skip_b) / 0.2).ceil() as usize;
            for k in 0..=n {
                let t = skip_a + (len - skip_a - skip_b) * k as f64 / n.max(1) as f64;
                let at = p + d * (t / len);
                if bvh.contains(at, &mut hits) {
                    through.push(format!("{} at {:.2?}", s.id, [at.x, at.y, at.z]));
                    break 'seg;
                }
            }
        }
    }
    (through, off)
}

/// Supports placed automatically on the step model with branches on.
fn supported_step(h: &mut Harness) -> u64 {
    let id = h.add_mesh(step_model());
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [0.0, 0.0, 3.0]}),
    );
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.app.supports.auto.branches = true;
    h.click("Selected model");
    h.settle();
    assert!(h.app.scene.supports.len() > 10, "{:?}", h.app.message);
    id
}

/// What scaling or tilting does to supports placed automatically: they
/// are placed afresh by the automatic rules for the model's new shape (as
/// the overhangs they were placed for have moved), so every support is
/// still automatic, branches are rebuilt, and none runs through the model
/// or ends off it. With `rigid` (moving and turning on the plate), they
/// are carried along as they are, every count the same.
fn after_change(label: &str, placement: serde_json::Value, rigid: bool) -> Vec<String> {
    let mut h = Harness::new();
    let id = supported_step(&mut h);
    let before = h.app.scene.supports.clone();
    let count = |s: &[ParametricSupport], f: fn(&ParametricSupport) -> bool| {
        s.iter().filter(|x| f(x)).count()
    };
    let (through0, off0) = unsound(&world(&h, id), &before);
    let mut params = placement;
    params["id"] = json!(id);
    h.agent_ok("set_model_placement", params);
    h.agent_ok("wait_until_idle", json!({}));
    let after = h.app.scene.supports.clone();
    let (through, off) = unsound(&world(&h, id), &after);
    let line = |name: &str, f: fn(&ParametricSupport) -> bool| {
        format!("{name} {} -> {}", count(&before, f), count(&after, f))
    };
    let report = [
        line("auto", |s| s.auto),
        line("on model", |s| s.base_on_model),
        line("minis", |s| s.mini),
        line("branches", |s| s.parent_base_id.is_some()),
        line("braces", |s| s.parent_tip_id.is_some()),
        format!("through the model {} -> {}", through0.len(), through.len()),
        format!("tip off the model {} -> {}", off0.len(), off.len()),
    ];
    println!("{label}: {} supports; {report:?}", after.len());
    let mut bad = Vec::new();
    for (name, f) in [
        ("auto", (|s| s.auto) as fn(&ParametricSupport) -> bool),
        ("minis", |s| s.mini),
        ("branches", |s| s.parent_base_id.is_some()),
        ("on model", |s| s.base_on_model),
    ] {
        if rigid && count(&before, f) != count(&after, f) {
            bad.push(format!(
                "{label}: {name} {} -> {}",
                count(&before, f),
                count(&after, f)
            ));
        }
    }
    if after.is_empty() {
        bad.push(format!("{label}: no supports left"));
    }
    if count(&after, |s| !s.auto) > 0 {
        bad.push(format!("{label}: automatic supports became hand-placed"));
    }
    if count(&before, |s| s.parent_base_id.is_some()) > 0
        && count(&after, |s| s.parent_base_id.is_some()) == 0
    {
        bad.push(format!("{label}: branches lost"));
    }
    if through.len() > through0.len() {
        bad.push(format!(
            "{label}: through the model {:?}",
            &through[..through.len().min(3)]
        ));
    }
    if off.len() > off0.len() {
        bad.push(format!(
            "{label}: tips off the model {:?}",
            &off[..off.len().min(3)]
        ));
    }
    bad
}

/// Scaling a supported model by 120 %.
#[test]
fn scaling_a_supported_model_keeps_its_supports_sound() {
    let bad = after_change("scaled 120 %", json!({"scale": [1.2, 1.2, 1.2]}), false);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Tilting a supported model by 10° about X: as for scaling.
#[test]
fn tilting_a_supported_model_keeps_its_supports_sound() {
    let bad = after_change("tilted 10°", json!({"rotation": [10.0, 0.0, 0.0]}), false);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Moving and turning on the plate carries the supports rigidly; nothing
/// is lost.
#[test]
fn moving_a_supported_model_on_the_plate_keeps_its_supports() {
    let bad = after_change(
        "moved and turned on the plate",
        json!({"position": [10.0, 5.0, 3.0], "rotation": [0.0, 0.0, 30.0]}),
        true,
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

/// After scaling, automatic supports run again replace the old ones (they
/// were placed automatically, not by hand).
#[test]
fn automatic_supports_again_after_scaling_replace_the_old_ones() {
    let mut h = Harness::new();
    let id = supported_step(&mut h);
    let first: Vec<String> = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "scale": [1.2, 1.2, 1.2]}),
    );
    h.settle();
    h.click("Selected model");
    h.settle();
    let kept = h
        .app
        .scene
        .supports
        .iter()
        .filter(|s| first.contains(&s.id))
        .count();
    assert_eq!(kept, 0, "{kept} of {} old supports kept", first.len());
}

/// A support added by click on model A that stands on model B below:
/// moving A must not drag that foot along with it (it stands on B).
#[test]
fn hand_added_support_on_a_neighbour_stays_on_it_when_the_model_moves() {
    let mut h = Harness::new();
    // A: a slab 15 mm up on a back wall; B: a wide block under it,
    // reaching past the slab on every side so there is no way to the
    // plate.
    let mut a = cuboid(v(0.0, 0.0, 15.0), v(20.0, 20.0, 17.0));
    a.append(&cuboid(v(0.0, 20.0, 0.0), v(20.0, 22.0, 17.0)));
    let a_id = h.add_mesh(a);
    let b_id = h.add_mesh(cuboid(v(0.0, 0.0, 0.0), v(80.0, 30.0, 8.0)));
    h.agent_ok(
        "set_model_placement",
        json!({"id": a_id, "position": [0.0, 0.0, 0.0]}),
    );
    let wa = world(&h, a_id);
    let ab = wa.bounds();
    h.agent_ok(
        "set_model_placement",
        json!({"id": b_id, "position": [ab.center().x, ab.min.y + 4.0, 0.0]}),
    );
    let bb = world(&h, b_id).bounds();
    assert!(bb.max.z < ab.min.z + 15.0 - 5.0, "{bb:?} {ab:?}");
    h.click("1  Prepare");
    let tip = v(ab.center().x, ab.min.y + 15.0, ab.min.z + 15.0);
    let route = crate::supports::add_at(&mut h.app, a_id, tip, -Vec3::Z);
    println!("route {route:?}");
    let s = h.app.scene.supports.last().unwrap().clone();
    println!(
        "base {:?} on model {} owner {:?}",
        s.base, s.base_on_model, s.object_id_base
    );
    if !s.base_on_model {
        return; // routed to the plate: nothing to check
    }
    assert_eq!(
        s.object_id_base.as_deref(),
        Some(b_id.to_string().as_str()),
        "the foot stands on B but is owned by A"
    );
}

/// A cantilever: a 10 mm column with a 20 mm arm 15 mm up.
fn cantilever() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 20.0));
    m.append(&cuboid(v(10.0, 0.0, 15.0), v(30.0, 10.0, 20.0)));
    m
}

/// Auto-orient on a model that has supports (from the placement campaign,
/// PLACEMENT-11): the turn spoils them, so they are placed afresh for
/// the model's new pose: none ends up holding a surface that now faces
/// up.
#[test]
fn auto_orient_of_a_supported_model() {
    let mut h = Harness::new();
    let id = h.add_mesh(cantilever());
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    let n = h.app.scene.supports.len();
    let rot0 = h.app.placements[&id].rot;
    let up = |h: &Harness| {
        h.app
            .scene
            .supports
            .iter()
            .filter(|s| s.parent_tip_id.is_none() && s.tip_normal[2] > 0.3)
            .count()
    };
    let up0 = up(&h);
    h.app.click_select(id, false);
    crate::panels::start_orient(&mut h.app, &h.ctx.clone(), id);
    h.settle();
    h.agent_ok("wait_until_idle", json!({}));
    let rot1 = h.app.placements[&id].rot;
    let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
    eprintln!(
        "supported model oriented: {rot0:?} -> {rot1:?}; {n} -> {} supports; {msg}",
        h.app.scene.supports.len(),
    );
    assert!(!h.app.scene.supports.is_empty(), "{msg}");
    if rot0 != rot1 {
        assert_eq!(up(&h), up0, "tips holding surfaces that face up");
    }
    let (through, off) = unsound(&world(&h, id), &h.app.scene.supports);
    assert!(through.is_empty() && off.is_empty(), "{through:?} {off:?}");
}

/// Supports placed after drain holes keep out of them (from the hollowing
/// campaign, HOLLOW-16): a tip in a hole's opening would plug it, as
/// supports print over the hole.
#[test]
fn supports_keep_out_of_drain_holes() {
    let mut h = Harness::new();
    let id = h.add_block([30.0, 30.0, 30.0]);
    let mut p = h.app.placements[&id];
    p.pos[2] = 5.0;
    h.app.placements.insert(id, p);
    h.app.apply_placement(id);
    h.app.changed();
    h.app.hollow.drain_diameter_mm = rs_hollow::HOLE_DIAMETER_HEAVY_MM;
    h.app.click_select(id, false);
    h.step(Vec::new());
    let ctx = h.ctx.clone();
    crate::panels::start_hollow(&mut h.app, &ctx, id);
    h.settle();
    crate::panels::auto_drain_holes(&mut h.app, id);
    let axes: Vec<rs_hollow::HoleAxis> = crate::model_ops::drain_holes(&h.app, id)
        .iter()
        .filter_map(rs_hollow::hole_axis)
        .collect();
    assert!(!axes.is_empty());
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    assert!(!h.app.scene.supports.is_empty());
    let mut inside = Vec::new();
    for s in &h.app.scene.supports {
        let tip = v(s.tip[0], s.tip[1], s.tip[2]);
        for a in &axes {
            let w = (a.end - a.start).normalized();
            let t = (tip - a.start).dot(w);
            let off = (tip - a.start - w * t).length();
            if t > -0.5 && t < (a.end - a.start).length() && off < a.radius {
                inside.push((s.id.clone(), off));
            }
        }
    }
    assert!(inside.is_empty(), "{inside:?}");
}
