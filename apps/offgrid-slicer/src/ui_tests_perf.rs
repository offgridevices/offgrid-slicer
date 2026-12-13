//! Speed benchmark and golden check for Prepare everything (P) and slicing.
//!
//! Runs the real app without a window: each plate is prepared with P
//! (orient, support, arrange, slice), then sliced once more on its own.
//! It reports how long each step took and writes a fingerprint of the
//! results (orientation, supports, every layer image, the file's
//! settings), so a faster build can be checked against a slower one, layer
//! by layer. Ignored in normal test runs:
//!
//! ```text
//! RS_BENCH_PLATE=rack RS_BENCH_OUT=/some/dir \
//!   cargo test --release -p offgrid-slicer --offline bench_plate -- --ignored --nocapture
//! ```
//!
//! `RS_BENCH_PROJECT` names a saved project to slice as it is instead (its
//! "P" lines are then that first slice); `RS_BENCH_PLATE` names its report.
//! `RS_BENCH_PLATE` is one of `rack`, `ball`, `tall`, `hollow`, `many` or
//! `two`; `rack` and `two` read the rack mount from `RS_RACK_STL`.
//! `RS_BENCH_AA` picks anti-aliasing (`0`, `2`, `4`, `8`; default 4, as
//! set in the app). `RS_BENCH_OUT` gets `<plate>-aa<N>.txt`: the timings
//! first, then the fingerprint lines that must not change.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers};

use crate::ui_tests::Harness;

/// 64-bit FNV-1a: stable across builds and toolchains.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn rack_mesh() -> rs_mesh::Mesh {
    let path = std::env::var("RS_RACK_STL").unwrap_or_else(|_| {
        "/private/tmp/claude-501/s/294577083959/scratchpad/models/rackmount.stl".into()
    });
    model_mesh(&path)
}

/// The models in `RS_MAZE_STLS` (paths split by `:`), each as one mesh.
fn maze_meshes() -> Vec<rs_mesh::Mesh> {
    let paths = std::env::var("RS_MAZE_STLS").expect("RS_MAZE_STLS: the maze plate's models");
    paths.split(':').map(model_mesh).collect()
}

fn model_mesh(path: &str) -> rs_mesh::Mesh {
    let objs = rs_mesh::load_model(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut m = rs_mesh::Mesh::default();
    for o in objs {
        m.append(&o.mesh.transformed(&o.transform));
    }
    m
}

/// A ball with a closed cavity: the inner sphere turned inside out.
fn hollow_ball() -> rs_mesh::Mesh {
    let mut outer = rs_mesh::shapes::sphere(25.0, 96);
    let inner = rs_mesh::shapes::sphere(22.0, 96);
    let n = outer.positions.len() as u32;
    outer.positions.extend(inner.positions);
    outer.triangles.extend(
        inner
            .triangles
            .iter()
            .map(|t| [t[0] + n, t[2] + n, t[1] + n]),
    );
    rs_mesh::Mesh::new(outer.positions, outer.triangles)
}

fn plate(name: &str) -> Vec<rs_mesh::Mesh> {
    use rs_mesh::shapes;
    match name {
        "rack" => vec![rack_mesh()],
        "ball" => vec![shapes::sphere(15.0, 96)],
        "tall" => vec![shapes::frustum(8.0, 4.0, 150.0, 96, 0.0)],
        "hollow" => vec![hollow_ball()],
        "many" => (0..12).map(|_| shapes::torus(8.0, 3.0, 48)).collect(),
        "two" => vec![rack_mesh(), shapes::torus(20.0, 6.0, 96)],
        "maze" => maze_meshes(),
        other => panic!("unknown plate {other:?}"),
    }
}

/// CPU time used by the whole process so far, seconds (all threads).
fn cpu_s() -> f64 {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
    }
    #[cfg(not(unix))]
    {
        0.0
    }
}

/// Wall time and CPU time of one step.
#[derive(Default, Clone, Copy)]
struct Spent {
    wall: Duration,
    cpu_s: f64,
}

/// Run frames until the app is idle, adding up how long each job ran (CPU
/// time shared out between the jobs running at the same time).
fn settle_timed(h: &mut Harness, times: &mut BTreeMap<String, Spent>) {
    let t0 = Instant::now();
    let mut last = Instant::now();
    let mut last_cpu = cpu_s();
    let mut before = crate::jobs::running(&h.ctx);
    loop {
        let frame = Instant::now();
        h.step(Vec::new());
        let now = Instant::now();
        let e = times.entry("longest frame".to_string()).or_default();
        e.wall = e.wall.max(now - frame);
        let cpu = cpu_s();
        let running = crate::jobs::running(&h.ctx);
        // A long frame keeps the window and agent calls waiting: say what
        // started or ended in it.
        if now - frame > Duration::from_millis(300) {
            eprintln!(
                "long frame {:.2} s at {:.2} s: jobs before {before:?} after {running:?}, message {:?}",
                (now - frame).as_secs_f64(),
                (frame - t0).as_secs_f64(),
                h.app.message
            );
        }
        before.clone_from(&running);
        for label in &running {
            // "label NN%"
            let name = label.rsplit_once(' ').map_or(label.as_str(), |(l, _)| l);
            let e = times.entry(name.to_string()).or_default();
            e.wall += now - last;
            e.cpu_s += (cpu - last_cpu) / running.len() as f64;
        }
        last = now;
        last_cpu = cpu;
        if crate::agent::tools::running(&h.app).is_empty()
            && !crate::updates::checking(&h.app)
            && !crate::support_filters::pending(&h.app)
            && !crate::magic::running(&h.app)
        {
            h.step(Vec::new());
            if crate::agent::tools::running(&h.app).is_empty() {
                return;
            }
        }
        assert!(t0.elapsed().as_secs() < 3600, "jobs still running");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The lines that must stay the same: orientation, supports, the file.
fn fingerprint(h: &Harness) -> String {
    let mut out = String::new();
    let app = &h.app;
    for o in &app.scene.objects {
        let p = app.placements.get(&o.id);
        let m = o.world_mesh();
        let mut bytes = Vec::new();
        for p in &m.positions {
            for v in p {
                bytes.extend(v.to_le_bytes());
            }
        }
        for t in &m.triangles {
            for v in t {
                bytes.extend(v.to_le_bytes());
            }
        }
        let _ = writeln!(
            out,
            "object {:?} {} tris place {:?} mesh {:016x}",
            o.kind,
            m.triangles.len(),
            p,
            fnv(&bytes)
        );
    }
    let supports = format!("{:?}", app.scene.supports);
    let _ = writeln!(
        out,
        "supports {} {:016x}",
        app.scene.supports.len(),
        fnv(supports.as_bytes())
    );
    let sliced = app.sliced.as_ref().expect("sliced");
    let file = rs_formats::goo::v3::GooV3File::parse(&sliced.goo).expect("goo parses");
    let mut header = file.header.clone();
    header.file_time = rs_formats::bytes::FixedStr::from_text("");
    // The name the first measurements were made under, so headers still
    // compare across the app's rename.
    header.software_name = rs_formats::bytes::FixedStr::from_text("Resin Slicer");
    let _ = writeln!(
        out,
        "header {:016x} params {:016x} previews {:016x} {:016x}",
        fnv(format!("{header:?}").as_bytes()),
        fnv(format!("{:?}", file.params).as_bytes()),
        fnv(&file.small_preview),
        fnv(&file.big_preview),
    );
    let _ = writeln!(
        out,
        "layers {} volume {:.6} time {} islands {:?} open {}",
        file.layers.len(),
        sliced.volume_mm3,
        sliced.print_time_s,
        sliced.islands_z,
        sliced.open_contour_layers
    );
    for (i, l) in file.layers.iter().enumerate() {
        let _ = writeln!(
            out,
            "layer {i} def {:016x} image {:016x}",
            fnv(format!("{:?}", l.def).as_bytes()),
            fnv(&l.data)
        );
    }
    out
}

#[test]
#[ignore = "benchmark: run with --ignored and RS_BENCH_PLATE"]
fn bench_plate() {
    let name = std::env::var("RS_BENCH_PLATE").unwrap_or_else(|_| "ball".into());
    let aa = std::env::var("RS_BENCH_AA").unwrap_or_else(|_| "4".into());
    let mut h = Harness::new();
    h.app.settings.prefs.effects.anti_aliasing = match aa.as_str() {
        "0" => rs_core::AntiAliasing::Off,
        "2" => rs_core::AntiAliasing::X2,
        "4" => rs_core::AntiAliasing::X4,
        "8" => rs_core::AntiAliasing::X8,
        other => panic!("RS_BENCH_AA {other:?}"),
    };
    // A saved project is sliced as it is (its supports, holes and raft);
    // a plate of models is prepared with P first.
    let project = std::env::var("RS_BENCH_PROJECT").ok();
    if let Some(path) = &project {
        h.app.open_project(std::path::Path::new(path));
        assert!(
            !h.app.scene.objects.is_empty(),
            "{path}: {:?}",
            h.app.message
        );
    } else {
        for m in plate(&name) {
            h.add_mesh(m);
        }
    }
    // `RS_BENCH_PRESET` picks a supports preset (Light, Medium, Heavy)
    // before P; the remembered one otherwise.
    if let Ok(preset) = std::env::var("RS_BENCH_PRESET") {
        crate::support_presets::pick(&mut h.app, &preset).expect("a supports preset");
    }
    h.app.clear_selection();
    h.step(Vec::new());
    let mut times = BTreeMap::new();
    // `RS_BENCH_PRESS_P` presses P on the opened project instead, as a
    // person does after it opens (`RS_BENCH_WAIT_S` seconds of frames
    // after opening first, default none).
    let press_p = std::env::var_os("RS_BENCH_PRESS_P").is_some();
    if let Some(wait) = std::env::var("RS_BENCH_WAIT_S")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
    {
        let until = Instant::now() + Duration::from_secs_f64(wait);
        while Instant::now() < until {
            h.step(Vec::new());
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    let t0 = Instant::now();
    let c0 = cpu_s();
    if project.is_some() && !press_p {
        crate::panels::start_slice(&mut h.app, &h.ctx).expect("slices");
    } else {
        h.key(Modifiers::NONE, Key::P);
    }
    settle_timed(&mut h, &mut times);
    let p_total = t0.elapsed();
    let p_cpu = cpu_s() - c0;
    let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
    assert!(h.app.sliced.is_some(), "not sliced: {msg}");
    let print = fingerprint(&h);
    // How much there is to slice: the supports', rafts' and models'
    // triangles.
    let counts = {
        let models: usize = h
            .app
            .scene
            .objects
            .iter()
            .filter(|o| o.visible && o.kind == rs_scene::ObjectKind::Model)
            .map(|o| o.mesh.triangles.len())
            .sum();
        let n = h.app.scene.supports.len();
        let b = crate::supports::built(&mut h.app);
        let sup: usize = b.supports.iter().map(|m| m.triangles.len()).sum();
        let raft: usize = b.rafts.iter().map(|(_, m)| m.triangles.len()).sum();
        format!(
            "count supports {n}: {sup} triangles ({:.0} each); rafts {raft}; models {models}",
            sup as f64 / n.max(1) as f64
        )
    };

    // Slicing again on its own (warm).
    h.app.sliced = None;
    let t1 = Instant::now();
    let c1 = cpu_s();
    crate::panels::start_slice(&mut h.app, &h.ctx).expect("slices");
    let mut again = BTreeMap::new();
    settle_timed(&mut h, &mut again);
    let slice_again = t1.elapsed();
    let slice_cpu = cpu_s() - c1;
    let print_again = fingerprint(&h);
    assert_eq!(print, print_again, "slicing twice gave different results");

    // The parts of slicing on their own.
    let supports = crate::panels::support_meshes(&mut h.app);
    let input = crate::slicing::SliceInput::from_scene(
        h.app.version,
        &h.app.scene,
        &supports,
        &h.app.printer,
        &h.app.resin,
        h.app.settings.slice_settings(),
    );
    // `RS_BENCH_DUMP` writes the plate as the engine gets it, for an
    // engine-only benchmark (rs-engine's `bench_dump`).
    if let Ok(dir) = std::env::var("RS_BENCH_DUMP") {
        dump(std::path::Path::new(&dir), &input);
    }
    let mut parts: Vec<(&str, Duration, f64)> = Vec::new();
    {
        let (t, c) = (Instant::now(), cpu_s());
        let _ = crate::panels::support_meshes(&mut h.app);
        parts.push(("support meshes", t.elapsed(), cpu_s() - c));
    }
    let mut part = |name, f: &mut dyn FnMut()| {
        let (t, c) = (Instant::now(), cpu_s());
        f();
        parts.push((name, t.elapsed(), cpu_s() - c));
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut out = None;
    part("layers", &mut || {
        out = rs_engine::slice(
            &input.printer,
            &input.resin,
            &input.objects,
            &input.settings,
            &rs_engine::Control {
                cancel: &cancel,
                progress: &|_, _| {},
            },
        )
        .ok();
    });
    let out = out.expect("engine slices");
    part("previews", &mut || {
        let _ = rs_engine::preview::goo_previews(&input.objects, &input.printer);
    });
    part("file", &mut || {
        let info = rs_engine::FileInfo {
            software_name: String::new(),
            software_version: String::new(),
            created_iso: String::new(),
            small_preview: None,
            big_preview: None,
        };
        let _ = rs_engine::goo_v3_bytes(&input.printer, &input.resin, &out, &info);
    });
    part("islands", &mut || {
        let _ = crate::slicing::unsupported_islands(&input.objects, &input.resin, &|| false);
    });

    let mut report = String::new();
    let _ = writeln!(
        report,
        "# plate {name} aa {aa} preset {}: {msg}",
        std::env::var("RS_BENCH_PRESET").unwrap_or_else(|_| "remembered".into())
    );
    let _ = writeln!(report, "{counts}");
    let _ = writeln!(
        report,
        "time P total: {:.2} s, cpu {:.1} s",
        p_total.as_secs_f64(),
        p_cpu
    );
    for (k, v) in &times {
        let _ = writeln!(
            report,
            "time P {k}: {:.2} s, cpu {:.1} s",
            v.wall.as_secs_f64(),
            v.cpu_s
        );
    }
    let _ = writeln!(
        report,
        "time slice again: {:.2} s, cpu {:.1} s",
        slice_again.as_secs_f64(),
        slice_cpu
    );
    if let Some(f) = again.get("longest frame") {
        let _ = writeln!(
            report,
            "time slice again longest frame: {:.2} s",
            f.wall.as_secs_f64()
        );
    }
    for (name, wall, cpu) in &parts {
        let _ = writeln!(
            report,
            "time part {name}: {:.2} s, cpu {:.1} s",
            wall.as_secs_f64(),
            cpu
        );
    }
    report.push_str(&print);
    eprintln!("{}", report.lines().take(18).collect::<Vec<_>>().join("\n"));
    if let Ok(dir) = std::env::var("RS_BENCH_OUT") {
        let path = std::path::Path::new(&dir).join(format!("{name}-aa{aa}.txt"));
        std::fs::write(&path, report).expect("write report");
    }
}

/// The engine's input: `printer.json`, `resin.json`, `effects.json`,
/// `settings.txt` (sample offset, GPU shift) and `objects.bin` (per object:
/// kind byte, vertex count, f32 positions, triangle count, u32 indices,
/// little-endian).
fn dump(dir: &std::path::Path, input: &crate::slicing::SliceInput) {
    std::fs::create_dir_all(dir).expect("dump folder");
    let json =
        |name: &str, v: &dyn erased::Json| std::fs::write(dir.join(name), v.json()).expect("write");
    json("printer.json", &input.printer);
    json("resin.json", &input.resin);
    json("effects.json", &input.settings.effects);
    std::fs::write(
        dir.join("settings.txt"),
        format!(
            "{} {}",
            input.settings.sample_offset_mm, input.settings.gpu_pack_shift
        ),
    )
    .expect("write");
    let mut b = Vec::new();
    for o in &input.objects {
        b.push(match o.kind {
            rs_engine::ObjectKind::Model => 0u8,
            rs_engine::ObjectKind::SolidModel => 1,
            rs_engine::ObjectKind::Hole => 2,
            rs_engine::ObjectKind::Support => 3,
        });
        b.extend((o.mesh.positions.len() as u32).to_le_bytes());
        for p in &o.mesh.positions {
            for v in p {
                b.extend(v.to_le_bytes());
            }
        }
        b.extend((o.mesh.triangles.len() as u32).to_le_bytes());
        for t in &o.mesh.triangles {
            for v in t {
                b.extend(v.to_le_bytes());
            }
        }
    }
    std::fs::write(dir.join("objects.bin"), b).expect("write");
}

mod erased {
    pub trait Json {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string_pretty(self).expect("json")
        }
    }
}
