//! Audit automatic orientation and supports by what a print needs.
//!
//! For each model (built-in test shapes, plus any model files given), as
//! loaded and as auto-oriented, the model is lifted 5 mm, automatic
//! supports are placed with the app's starting settings (Medium, secondary
//! and steadying tips on) and measured with [`rs_supports::assess`]:
//! supports, supports on the model, contact area, resin, islands left in
//! mid-air, places needing support with no tip in reach, the largest
//! cross-section's peel force and the worst peel load on the tips.
//!
//! cargo run --release -p rs-cli --example supports_audit -- [--no-orient] [--branches | --trees] [--only NAME] [MODEL...]

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3, load_model};
use rs_orient::{OrientOptions, TrialOptions, auto_orient};
use rs_supports::{
    AutoSupportOptions, BuildOptions, ParentingOptions, QualityOptions, SecondaryOptions,
    SteadyingOptions, SupportPreset, assess, auto_supports,
};

const LIFT: f64 = 5.0;
/// Saturn 4 Ultra plate, mm.
const PLATE: [f64; 2] = [218.88, 122.88];

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn merged(path: &str) -> Mesh {
    let objs = load_model(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut m = Mesh::default();
    for o in objs {
        m.append(&o.mesh.transformed(&o.transform));
    }
    m
}

/// The app's starting automatic-support settings.
fn app_options(branches: bool, tree: bool) -> AutoSupportOptions {
    let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
    o.secondary = Some(SecondaryOptions::default());
    o.steadying = Some(SteadyingOptions::default());
    o.plate_mm = Some(PLATE);
    if branches || tree {
        o.parenting = Some(ParentingOptions {
            tree,
            ..ParentingOptions::default()
        });
    }
    o
}

fn on_plate(mesh: &Mesh, rotation: &Mat4) -> Mesh {
    let mut placed = mesh.transformed(rotation);
    let b = placed.bounds();
    let c = b.center();
    placed.transform(&Mat4::translation(v(-c.x, -c.y, LIFT - b.min.z)));
    placed
}

fn audit(name: &str, label: &str, placed: &Mesh, opts: &AutoSupportOptions) {
    let bvh = Bvh::build(placed);
    let t = Instant::now();
    let r = auto_supports(placed, &bvh, None, opts, &|_| {}, &AtomicBool::new(false))
        .expect("supports");
    let place_s = t.elapsed().as_secs_f64();
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let t = Instant::now();
    let q = assess(
        placed,
        &bvh,
        &r.supports,
        &build,
        &QualityOptions::for_auto(opts.clone()),
    );
    let assess_s = t.elapsed().as_secs_f64();
    let cups =
        rs_hollow::detect_suction_cups(&[placed], &[], &rs_hollow::SuctionSettings::default())
            .map_or(usize::MAX, |c| c.len());
    let w = q.worst_tip_load;
    println!(
        "{name:<12} {label:<8} sup {:4} onM {:3} feet {:4} br {:3} contact {:6.1} mm² resin {:7.0} mm³ | islands {:2} ({:5.2} mm²) specks {:2} uncovered {:3}/{:5} short {:2} | peak {:6.0} mm² {:5.1} N | worst load ×{:5.2} ({:5.2} N on {:3} tips, z {:5.1}) overloaded layers {:4} unheld {:2} | cups {cups} | {place_s:.2}+{assess_s:.2} s",
        q.supports,
        q.on_model,
        r.supports
            .iter()
            .filter(|s| !s.base_on_model && s.parent_base_id.is_none() && s.parent_tip_id.is_none())
            .count(),
        q.braces,
        q.contact_mm2,
        q.resin_mm3,
        q.islands_left,
        q.islands_left_mm2,
        q.specks_left,
        q.uncovered.len(),
        q.places,
        q.short_of_tips.len(),
        q.peak_area_mm2,
        q.peak_peel_n,
        w.ratio,
        w.force_n,
        w.tips,
        w.at[2],
        q.overloaded_layers,
        q.unheld.len(),
    );
    for u in q.uncovered.iter().take(4) {
        println!(
            "      uncovered {} at ({:.1}, {:.1}, {:.1}), nearest tip {:.1} mm",
            if u.island { "island" } else { "overhang" },
            u.point[0],
            u.point[1],
            u.point[2],
            u.nearest_mm
        );
    }
    for n in &r.notes {
        println!("      note: {n}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let orient = !args.iter().any(|a| a == "--no-orient");
    let branches = args.iter().any(|a| a == "--branches");
    let trees = args.iter().any(|a| a == "--trees");
    let builtin = !args.iter().any(|a| a == "--files-only");
    let mut models: Vec<(String, Mesh)> = Vec::new();
    if builtin {
        models.extend(
            rs_supports::samples::all()
                .into_iter()
                .map(|(n, m)| (n.to_string(), m)),
        );
    }
    let only_at = args.iter().position(|a| a == "--only").map(|i| i + 1);
    let files = args
        .iter()
        .enumerate()
        .filter(|&(i, a)| !a.starts_with("--") && Some(i) != only_at)
        .map(|(_, a)| a);
    for a in files {
        let name = std::path::Path::new(a)
            .file_stem()
            .map_or(a.clone(), |s| s.to_string_lossy().into_owned());
        models.push((name, merged(a)));
    }
    let opts = app_options(branches, trees);
    if let Some(i) = args.iter().position(|a| a == "--only") {
        let keep = args.get(i + 1).cloned().unwrap_or_default();
        models.retain(|(n, _)| *n == keep);
    }
    for (name, mesh) in &mut models {
        // Centred, as the app hands a model to auto-orient (trial supports
        // must stand on the plate, centred on the origin).
        let c = mesh.bounds().center();
        mesh.transform(&Mat4::translation(v(-c.x, -c.y, -c.z)));
        let mesh = &*mesh;
        audit(name, "loaded", &on_plate(mesh, &Mat4::IDENTITY), &opts);
        if orient {
            let t = Instant::now();
            let o = OrientOptions {
                lift_mm: LIFT,
                trial: Some(TrialOptions {
                    supports: opts.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let r = auto_orient(mesh, &o, &|_| {}, &AtomicBool::new(false)).expect("orient");
            println!(
                "{name:<12} oriented in {:.2} s: down ({:.2}, {:.2}, {:.2})",
                t.elapsed().as_secs_f64(),
                r.best.down.x,
                r.best.down.y,
                r.best.down.z
            );
            // Why: each way up's trial supports, as loaded and chosen.
            for (way, e) in [("as loaded", &r.original), ("chosen", &r.best)] {
                if let Some(t) = e.trial
                    && let Some(s) = t.safety
                {
                    println!(
                        "{name:<12}   {way:<9} trial: {} supports, {} problems, pull on held parts {:.1} N, cost {:.1}",
                        t.supports, s.problems, s.peak_peel_n, t.cost
                    );
                }
            }
            audit(name, "oriented", &on_plate(mesh, &r.rotation), &opts);
        }
    }
}
