//! Automatic supports on model files at several "keep tips needed above"
//! thresholds and resin strengths, one line of numbers per run.
//!
//! ```text
//! cargo run --release -p rs-supports --example support_density -- LIST [OUT_DIR]
//! ```
//!
//! `LIST` has one model per line: `id<TAB>path<TAB>rx ry rz` (degrees,
//! turned X first, then Y, then Z, about the model's middle; then lifted
//! 5 mm off the plate as the app lifts it for supports). The supports
//! use the app's starting settings (Medium). Each line printed: id,
//! threshold (%), resin hold, tips holding the model, island tips, tips dropped, kept
//! back for reach, for strength, support resin (mm³), whether the
//! support check passes, islands left in mid-air, tips of the full
//! layout needed 100 % that went missing, worst tip load, seconds.
//! With `OUT_DIR`, each run's supports go to `OUT_DIR/<id>-<pct>-<hold>.json`.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_supports::{
    AutoSupportOptions, BuildOptions, QualityOptions, SupportPreset, auto_supports_checked,
};

const THRESHOLDS: [f64; 5] = [0.0, 0.3, 0.5, 0.6, 0.8];
/// Tips held as a standard resin's: the app counts every resin so.
const HOLDS: [(&str, f64); 1] = [("standard", 1.0)];

fn load(path: &str, rot: [f64; 3]) -> Mesh {
    let objects = rs_mesh::io::load_model(path).expect("model file");
    let mut mesh = Mesh::default();
    for o in objects {
        let mut m = o.mesh;
        m.transform(&o.transform);
        mesh.append(&m);
    }
    let b = mesh.bounds();
    let mid = (b.min + b.max) * 0.5;
    let r = Mat4::from_euler_xyz(Vec3::new(
        rot[0].to_radians(),
        rot[1].to_radians(),
        rot[2].to_radians(),
    ));
    mesh.transform(&(r * Mat4::translation(-mid)));
    let b = mesh.bounds();
    mesh.transform(&Mat4::translation(Vec3::new(
        -(b.min.x + b.max.x) / 2.0,
        -(b.min.y + b.max.y) / 2.0,
        5.0 - b.min.z,
    )));
    mesh
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let list = std::fs::read_to_string(&args[1]).expect("list");
    let out = args.get(2);
    println!(
        "id\tabove\thold\ttips\tislands\tdropped\tkept_reach\tkept_strength\tresin_mm3\tsound\tislands_left\tlost_full_need\tworst_load\tseconds\twhy_kept"
    );
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let r: Vec<f64> = f[2]
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        let mesh = load(f[1], [r[0], r[1], r[2]]);
        let bvh = Bvh::build(&mesh);
        let mut full_needed: Vec<[f64; 3]> = Vec::new();
        for (hold_name, hold) in HOLDS {
            for above in THRESHOLDS {
                let mut auto = AutoSupportOptions::for_preset(SupportPreset::Medium);
                auto.plate_mm = Some([212.88, 116.88]);
                auto.layer_mm = 0.05;
                auto.tip_hold = hold;
                auto.keep_needed_above = Some(above);
                let check = QualityOptions::for_auto(auto);
                let build = BuildOptions {
                    fallback: check.auto.settings.clone(),
                    ..BuildOptions::default()
                };
                let t0 = Instant::now();
                let Ok((res, q)) = auto_supports_checked(
                    &mesh,
                    &bvh,
                    None,
                    None,
                    &check,
                    &build,
                    &|_| {},
                    &AtomicBool::new(false),
                ) else {
                    println!("{}\t{above}\t{hold_name}\tERROR", f[0]);
                    continue;
                };
                let secs = t0.elapsed().as_secs_f64();
                let holding: Vec<_> = res
                    .supports
                    .iter()
                    .filter(|s| s.parent_tip_id.is_none())
                    .collect();
                if hold == 1.0 && above == 0.0 {
                    full_needed = holding
                        .iter()
                        .filter(|s| s.need == Some(1.0))
                        .map(|s| s.tip)
                        .collect();
                }
                let lost = full_needed
                    .iter()
                    .filter(|t| !holding.iter().any(|s| s.tip == **t))
                    .count();
                let t = res.thinning.clone().unwrap_or_default();
                println!(
                    "{}\t{:.0}\t{hold_name}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{}\t{}\t{}\t{:.3}\t{secs:.2}\t{:?}",
                    f[0],
                    above * 100.0,
                    holding.len(),
                    res.islands,
                    t.dropped,
                    t.kept_for_reach,
                    t.kept_for_strength,
                    q.resin_mm3,
                    q.sound(),
                    q.islands_left,
                    if hold == 1.0 {
                        lost.to_string()
                    } else {
                        "-".into()
                    },
                    q.worst_tip_load.ratio,
                    t.why_kept,
                );
                if let Some(dir) = out {
                    let path = format!("{dir}/{}-{:.0}-{hold_name}.json", f[0], above * 100.0);
                    let text = serde_json::to_string(&res.supports).expect("json");
                    std::fs::write(path, text).expect("write");
                }
            }
        }
    }
}
