//! Automatic supports are sound on shapes that trip them up: an overhang
//! above a lower step, steep walls, and models lifted off the plate. No
//! support holds up a surface that faces up, runs through the model, or
//! is a stub no taller than its tip. `RS_RACK_STL` (ignored test) runs the
//! same check on a real model.

use std::sync::atomic::AtomicBool;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3, cuboid};
use rs_supports::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn moved(mut m: Mesh, by: Vec3) -> Mesh {
    m.transform(&Mat4::translation(by));
    m
}

fn turned_y(mut m: Mesh, deg: f64) -> Mesh {
    m.transform(&Mat4::rotation(Vec3::Y, deg.to_radians()));
    m
}

/// A T: a 30 × 10 mm slab 10 mm up on a 6 mm column.
fn tee() -> Mesh {
    let mut m = cuboid(v(-3.0, -3.0, 0.0), v(3.0, 3.0, 10.0));
    m.append(&cuboid(v(-15.0, -5.0, 10.0), v(15.0, 5.0, 13.0)));
    m
}

/// A shelf 12 mm up over a step 4 mm high under half of it, joined by a
/// back wall: the shelf's underside over the step is close above it.
fn shelf_over_step() -> Mesh {
    let mut m = cuboid(v(-12.0, -6.0, 0.0), v(-10.0, 6.0, 14.0));
    m.append(&cuboid(v(-10.0, -6.0, 12.0), v(12.0, 6.0, 14.0)));
    m.append(&cuboid(v(-10.0, -6.0, 0.0), v(2.0, 6.0, 4.0)));
    m
}

/// A plate 4 mm thick leaning 60° from flat, on the plate at its low edge:
/// one steep face over the plate, the other facing up.
fn leaning_plate() -> Mesh {
    let m = turned_y(cuboid(v(0.0, -8.0, 0.0), v(30.0, 8.0, 4.0)), -60.0);
    let b = m.bounds();
    moved(m, v(0.0, 0.0, -b.min.z))
}

/// An overhang leaning 30° from upright: a steep wall that faces down a
/// little, rising from the plate.
fn steep_wall() -> Mesh {
    let m = turned_y(cuboid(v(0.0, -8.0, 0.0), v(3.0, 8.0, 25.0)), 30.0);
    let b = m.bounds();
    moved(m, v(0.0, 0.0, -b.min.z))
}

/// The supported model's layout.
fn shapes() -> Vec<(&'static str, Mesh)> {
    vec![
        ("tee", tee()),
        ("tee lifted 5 mm", moved(tee(), v(0.0, 0.0, 5.0))),
        ("shelf over a step", shelf_over_step()),
        (
            "shelf over a step lifted 4 mm",
            moved(shelf_over_step(), v(0.0, 0.0, 4.0)),
        ),
        (
            "cube lifted 5 mm",
            cuboid(v(-8.0, -8.0, 5.0), v(8.0, 8.0, 21.0)),
        ),
        ("leaning plate", leaning_plate()),
        ("steep wall", steep_wall()),
    ]
}

/// The app's automatic-support options for `preset` (the defaults:
/// secondary and steadying supports on, kept on a Saturn 4 Ultra plate).
fn app_options(preset: SupportPreset) -> AutoSupportOptions {
    let mut o = AutoSupportOptions::for_preset(preset);
    o.secondary = Some(SecondaryOptions::default());
    o.steadying = Some(SteadyingOptions::default());
    o.plate_mm = Some([218.0, 123.0]);
    o
}

/// What is wrong with the supports of `model`, one line each.
fn faults(name: &str, model: &Mesh, opts: &AutoSupportOptions) -> Vec<String> {
    let bvh = Bvh::build(model);
    let cancel = AtomicBool::new(false);
    let r = auto_supports(model, &bvh, Some("m".into()), opts, &|_| {}, &cancel).unwrap();
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let b = SupportBuilder::new(&r.supports, &build);
    let mut out = Vec::new();
    let mut hits = Vec::new();
    for (i, s) in r.supports.iter().enumerate() {
        let set = s.settings.as_ref().unwrap_or(&opts.settings);
        let tip_len = set.tip.as_ref().map_or(3.0, |t| t.length);
        let foot_len = set.base_tip.as_ref().map_or(2.0, |t| t.length);
        let tip = v(s.tip[0], s.tip[1], s.tip[2]);
        let base = v(s.base[0], s.base[1], s.base[2]);
        let what = format!("{name}: support {i} {:?}", s.tip);
        let braced = s.parent_tip_id.is_some();
        // It holds up a surface facing down or sideways.
        if !braced
            && let Some(c) = bvh.closest_point(tip, 0.05)
            && model.face_normal(c.triangle as usize).z > 0.1
        {
            out.push(format!("{what} holds up a surface facing up"));
        }
        // A foot on the model stands on a surface facing up or sideways.
        if s.base_on_model
            && s.parent_base_id.is_none()
            && let Some(c) = bvh.closest_point(base, 0.05)
            && model.face_normal(c.triangle as usize).z < -0.1
        {
            out.push(format!("{what} stands on a surface facing down"));
        }
        // Not a stub: a support that is not a mini has room for its tip
        // and (on the model) its foot.
        if !s.mini && !braced && s.parent_base_id.is_none() {
            let need = tip_len + if s.base_on_model { foot_len } else { 0.0 };
            if (tip - base).length() < need {
                out.push(format!(
                    "{what} is a stub {:.2} mm long (needs {need:.2})",
                    (tip - base).length()
                ));
            }
        }
        // Its shaft stays out of the model, away from where it touches.
        let Some(a) = b.axis(i) else {
            out.push(format!("{what} does not build"));
            continue;
        };
        let near_tip = tip_len + 0.5;
        let near_base = foot_len + 0.5;
        let through = [(a.tip_join, a.base_join), (a.base_join, a.base)]
            .into_iter()
            .flat_map(|(p, q)| {
                let n = ((q - p).length() / 0.25).ceil().max(1.0) as usize;
                (0..=n).map(move |k| p.lerp(q, k as f64 / n as f64))
            })
            .find(|&q| {
                (q - tip).length() > near_tip
                    && (!s.base_on_model || (q - base).length() > near_base)
                    && q.z > 0.05
                    && bvh.contains(q, &mut hits)
            });
        if let Some(q) = through {
            out.push(format!("{what} runs through the model at {q:?}"));
        }
    }
    out
}

#[test]
fn automatic_supports_are_sound_on_awkward_shapes() {
    let mut all = Vec::new();
    for (name, model) in shapes() {
        for preset in SupportPreset::ALL {
            let f = faults(&format!("{name} {preset:?}"), &model, &app_options(preset));
            all.extend(f);
        }
    }
    assert!(all.is_empty(), "{} faults:\n{}", all.len(), all.join("\n"));
}

/// The user's model, named by `RS_RACK_STL`, on the plate as loaded.
#[test]
#[ignore = "needs RS_RACK_STL"]
fn automatic_supports_are_sound_on_the_rack_mount() {
    let Ok(path) = std::env::var("RS_RACK_STL") else {
        eprintln!("RS_RACK_STL not set; skipped");
        return;
    };
    let mut model = Mesh::default();
    for o in rs_mesh::load_model(&path).expect("the model loads") {
        let mut m = o.mesh;
        m.transform(&o.transform);
        model.append(&m);
    }
    let b = model.bounds();
    let model = moved(model, v(-b.center().x, -b.center().y, 5.0 - b.min.z));
    let f = faults("rack mount", &model, &app_options(SupportPreset::Medium));
    assert!(f.is_empty(), "{} faults:\n{}", f.len(), f.join("\n"));
}
