//! Auto-orient a model with the standard rule and every searched preset, and
//! print timings and scores.
//!
//! `cargo run --release -p rs-orient --example orient -- MODEL.stl [x y z]`
//!
//! The optional Euler degrees (`R = Rz · Ry · Rx`) are scored for comparison.
//! `ORIENT_STANDARD_ONLY=1` skips the searched presets.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_orient::rotation::from_euler_deg;
use rs_orient::{
    Evaluation, FEATURE_NAMES, Heuristic, Method, OrientOptions, Orienter, Preset, auto_orient,
};

fn show(label: &str, e: &Evaluation) {
    let m = &e.metrics;
    println!(
        "  {label}: score {:.4}  overhang {:.0} mm²  supports {:.0} mm³  on-model {:.0} mm²  peak section {:.0} mm²  minima {}  height {:.1} mm  suction {:.0} mm²",
        e.score,
        m.overhang_area_mm2,
        m.support_volume_mm3,
        m.support_on_model_mm2,
        m.peak_cross_section_mm2,
        m.minima,
        m.height_mm,
        m.suction_cup_area_mm2
    );
    if let Some(t) = e.terms {
        let parts: Vec<String> = FEATURE_NAMES
            .iter()
            .zip(t)
            .map(|(n, v)| format!("{n} {v:.3}"))
            .collect();
        println!("      terms: {}", parts.join(", "));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().expect("usage: orient MODEL [x y z]");
    let reference: Option<[f64; 3]> = (args.len() == 4)
        .then(|| [1, 2, 3].map(|i| args[i].parse::<f64>().expect("Euler degrees")));
    let t = Instant::now();
    let obj = rs_mesh::load_model(path).expect("load").remove(0);
    println!(
        "{}: {} triangles, loaded in {:.0} ms, {} threads",
        path,
        obj.mesh.triangles.len(),
        t.elapsed().as_secs_f64() * 1e3,
        rayon::current_num_threads()
    );
    let cancel = AtomicBool::new(false);
    if std::env::var_os("ORIENT_PROFILE").is_some() {
        profile(&obj.mesh);
    }
    let standard_only = std::env::var_os("ORIENT_STANDARD_ONLY").is_some();
    let runs = std::iter::once(("Standard", OrientOptions::default())).chain(
        Preset::ALL
            .into_iter()
            .filter(|_| !standard_only)
            .map(|preset| {
                (
                    preset.label(),
                    OrientOptions {
                        method: Method::Search,
                        model: Arc::new(Heuristic::preset(preset)),
                        ..OrientOptions::default()
                    },
                )
            }),
    );
    for (label, opts) in runs {
        let t = Instant::now();
        let r = auto_orient(&obj.mesh, &opts, &|_| {}, &cancel).expect("orient");
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let up = -r.best.down;
        println!(
            "{label}: {ms:.0} ms, {} candidates, up [{:.4}, {:.4}, {:.4}], Euler [{:.2}, {:.2}, {:.2}]",
            r.candidates_evaluated,
            up.x,
            up.y,
            up.z,
            r.euler_deg[0],
            r.euler_deg[1],
            r.euler_deg[2]
        );
        show("best    ", &r.best);
        show("original", &r.original);
        if let Some(e) = reference {
            let o = Orienter::new(&obj.mesh, &opts).expect("prepare");
            show(
                "reference",
                &o.evaluate_rotation(&from_euler_deg(e)).expect("score"),
            );
            let angle = r
                .best
                .down
                .dot(rs_orient::rotation::down_for_rotation(&from_euler_deg(e)));
            println!(
                "      angle between down directions: {:.1}°",
                angle.clamp(-1.0, 1.0).acos().to_degrees()
            );
        }
    }
}

/// Timing of the stages, and the spread of each feature over a sweep.
fn profile(mesh: &rs_mesh::Mesh) {
    let t = Instant::now();
    let o = Orienter::new(mesh, &OrientOptions::default()).expect("prepare");
    println!("prepare: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    let n = 256;
    let downs: Vec<rs_mesh::Vec3> = (0..n)
        .map(|i| {
            let z = 1.0 - (i as f64 + 0.5) * 2.0 / n as f64;
            let r = (1.0 - z * z).sqrt();
            let (s, c) = (golden * i as f64).sin_cos();
            rs_mesh::Vec3::new(r * c, r * s, z)
        })
        .collect();
    let t = Instant::now();
    for d in &downs[..32] {
        let _ = o.measure(*d);
    }
    println!(
        "one candidate (single thread): {:.2} ms",
        t.elapsed().as_secs_f64() * 1e3 / 32.0
    );
    for (label, opts) in [
        (
            "no rays",
            OrientOptions {
                support_samples: 0,
                suction_samples: 0,
                ..OrientOptions::default()
            },
        ),
        (
            "no suction",
            OrientOptions {
                suction_samples: 0,
                ..OrientOptions::default()
            },
        ),
    ] {
        let o = Orienter::new(mesh, &opts).expect("prepare");
        let t = Instant::now();
        for d in &downs[..32] {
            let _ = o.measure(*d);
        }
        println!(
            "  {label}: {:.2} ms",
            t.elapsed().as_secs_f64() * 1e3 / 32.0
        );
    }
    let feats: Vec<_> = downs.iter().map(|d| o.measure(*d).1).collect();
    for (i, name) in FEATURE_NAMES.iter().enumerate() {
        let v: Vec<f64> = feats.iter().map(|f| f[i]).collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        let (lo, hi) = v
            .iter()
            .fold((f64::MAX, f64::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
        println!("  {name:20} mean {mean:.4} sd {sd:.4} range {lo:.4}..{hi:.4}");
    }
}
