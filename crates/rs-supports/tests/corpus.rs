//! Automatic supports on a set of test models, small and intricate to
//! plate-filling: on every preset, no part of a model is left to print in
//! mid-air. The models and the supports built for them are sliced
//! together and searched for islands, as the app's island check does.
//! Timings: `cargo test -p rs-supports --test corpus -- --nocapture`.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3, cuboid};
use rs_supports::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn moved(mut m: Mesh, by: Vec3) -> Mesh {
    m.transform(&Mat4::translation(by));
    m
}

/// A bar with eight thin fingers hanging from it: each fingertip is an
/// island of its own, 2.5 mm from the next.
fn fingers() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 15.0), v(20.0, 2.0, 17.0));
    for k in 0..8 {
        let x = 0.6 + 2.5 * f64::from(k);
        m.append(&cuboid(v(x, 0.6, 6.0), v(x + 0.8, 1.4, 15.0)));
    }
    m
}

/// A ball: one island at the bottom, then a growing overhang.
fn ball() -> Mesh {
    moved(rs_mesh::shapes::sphere(8.0, 64), v(0.0, 0.0, 13.0))
}

/// A ring lying flat.
fn ring() -> Mesh {
    moved(rs_mesh::shapes::torus(10.0, 2.0, 64), v(0.0, 0.0, 8.0))
}

/// A 12 mm cube of 1 mm bars on a 4 mm grid: bridges, islands and
/// overhangs all at once.
fn lattice() -> Mesh {
    let mut m = Mesh::default();
    let at = [0.0, 4.0, 8.0, 12.0];
    let z0 = 5.0;
    for &a in &at {
        for &b in &at {
            m.append(&cuboid(v(a, b, z0), v(a + 1.0, b + 1.0, z0 + 13.0)));
            m.append(&cuboid(v(0.0, a, z0 + b), v(13.0, a + 1.0, z0 + b + 1.0)));
            m.append(&cuboid(v(a, 0.0, z0 + b), v(a + 1.0, 13.0, z0 + b + 1.0)));
        }
    }
    m
}

/// A 180 × 100 mm slab: one huge flat overhang, nearly the whole plate.
fn slab() -> Mesh {
    cuboid(v(-90.0, -50.0, 6.0), v(90.0, 50.0, 9.0))
}

/// An upside-down tray as big as the plate: thin wall bottoms are islands,
/// the roof inside is a large overhang.
fn tray() -> Mesh {
    let (x, y, z0, z1) = (80.0, 45.0, 6.0, 40.0);
    let mut m = cuboid(v(-x, -y, z1), v(x, y, z1 + 2.0));
    m.append(&cuboid(v(-x, -y, z0), v(-x + 2.0, y, z1)));
    m.append(&cuboid(v(x - 2.0, -y, z0), v(x, y, z1)));
    m.append(&cuboid(v(-x, -y, z0), v(x, -y + 2.0, z1)));
    m.append(&cuboid(v(-x, y - 2.0, z0), v(x, y, z1)));
    m
}

#[test]
fn automatic_supports_leave_no_island_unsupported() {
    let models: [(&str, Mesh); 6] = [
        ("fingers", fingers()),
        ("ball", ball()),
        ("ring", ring()),
        ("lattice", lattice()),
        ("slab 180×100", slab()),
        ("tray 160×90", tray()),
    ];
    let cancel = AtomicBool::new(false);
    let mut failures = Vec::new();
    for (name, model) in &models {
        let bvh = Bvh::build(model);
        for preset in [
            SupportPreset::Light,
            SupportPreset::Medium,
            SupportPreset::Heavy,
        ] {
            let opts = AutoSupportOptions::for_preset(preset);
            let t = Instant::now();
            let r = auto_supports(model, &bvh, Some("m".into()), &opts, &|_| {}, &cancel).unwrap();
            let placed_ms = t.elapsed().as_secs_f64() * 1e3;
            let build = BuildOptions {
                fallback: opts.settings.clone(),
                ..BuildOptions::default()
            };
            let mut all = model.clone();
            all.append(&SupportBuilder::new(&r.supports, &build).combined_mesh());
            let all_bvh = Bvh::build(&all);
            let left = find_islands(&all, &all_bvh, &IslandOptions::default());
            println!(
                "{name:<14} {preset:?}: {:4} supports ({:3} islands) in {placed_ms:7.1} ms; {} left in mid-air",
                r.supports.len(),
                r.islands,
                left.len()
            );
            if !left.is_empty() {
                failures.push(format!("{name} {preset:?}: {left:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
