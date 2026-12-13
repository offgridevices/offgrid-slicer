//! Timing, on request: automatic supports on the user's rack mount
//! (`RS_RACK_STL`) in a few orientations, as orientation trials and P
//! place them, with a fingerprint of everything placed and measured, so a
//! faster version can be checked to place exactly the same.
//!
//! `cargo test --release -p rs-supports --test rack_speed -- --ignored --nocapture`

use std::hash::{Hash, Hasher};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_supports::*;

fn rack() -> Option<Mesh> {
    let path = std::env::var("RS_RACK_STL").ok()?;
    let mut model = Mesh::default();
    for o in rs_mesh::load_model(&path).expect("the model loads") {
        let mut m = o.mesh;
        m.transform(&o.transform);
        model.append(&m);
    }
    Some(model)
}

/// `model` turned by `rotation`, centred, its lowest point `lift` up.
fn placed(model: &Mesh, rotation: &Mat4, lift: f64) -> Mesh {
    let mut m = model.transformed(rotation);
    let b = m.bounds();
    m.transform(&Mat4::translation(Vec3::new(
        -b.center().x,
        -b.center().y,
        lift - b.min.z,
    )));
    m
}

fn fingerprint(what: &impl std::fmt::Debug) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{what:?}").hash(&mut h);
    h.finish()
}

#[test]
#[ignore = "timing: needs RS_RACK_STL"]
fn rack_mount_supports_timing() {
    let Some(model) = rack() else {
        eprintln!("RS_RACK_STL not set; skipped");
        return;
    };
    let turns = [
        ("as loaded", Mat4::IDENTITY),
        ("x 90", Mat4::rotation(Vec3::X, 90f64.to_radians())),
        ("y 45", Mat4::rotation(Vec3::Y, 45f64.to_radians())),
        (
            "x 30 y 60",
            Mat4::rotation(Vec3::Y, 60f64.to_radians())
                * Mat4::rotation(Vec3::X, 30f64.to_radians()),
        ),
    ];
    let cancel = AtomicBool::new(false);
    for preset in [SupportPreset::Medium, SupportPreset::Heavy] {
        let mut opts = AutoSupportOptions::for_preset(preset);
        opts.secondary = Some(SecondaryOptions::default());
        opts.steadying = Some(SteadyingOptions::default());
        opts.plate_mm = Some([218.88, 122.88]);
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            ..BuildOptions::default()
        };
        // RS_RACK_TURN picks one orientation by name (to profile it).
        let only = std::env::var("RS_RACK_TURN").ok();
        for (name, turn) in turns
            .iter()
            .filter(|t| only.as_deref().is_none_or(|o| o == t.0))
        {
            let m = placed(&model, turn, 5.0);
            let bvh = Bvh::build(&m);
            // As a final orientation trial measures it (islands left out),
            // and as P places them (islands checked too).
            // RS_RACK_ISLANDS=0 or 1 runs only that.
            let pick = std::env::var("RS_RACK_ISLANDS").ok();
            for islands in [false, true].into_iter().filter(|i| {
                pick.as_deref()
                    .is_none_or(|p| p == if *i { "1" } else { "0" })
            }) {
                let mut q = QualityOptions::for_auto(opts.clone());
                q.islands = islands;
                let mut best = f64::INFINITY;
                let mut print = 0;
                for _ in 0..3 {
                    let t = Instant::now();
                    let (r, quality) =
                        auto_supports_checked(&m, &bvh, None, None, &q, &build, &|_| {}, &cancel)
                            .unwrap();
                    best = best.min(t.elapsed().as_secs_f64());
                    let f = fingerprint(&(&r.supports, &r.notes, r.left_out_tips, &quality));
                    assert!(print == 0 || print == f, "not the same twice");
                    print = f;
                }
                eprintln!(
                    "rack {preset:?} {name}, islands {islands}: {best:.3} s, print {print:016x}"
                );
            }
        }
    }
}
