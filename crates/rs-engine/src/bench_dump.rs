//! Engine-only benchmark on a plate dumped by the app's bench
//! (`RS_BENCH_DUMP`): the time of each stage of a layer on one thread,
//! then the whole slice. Ignored in normal runs:
//!
//! ```text
//! RS_ENGINE_DUMP=/dir cargo test --release -p rs-engine bench_dump -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;

type Loaded = (
    PrinterProfile,
    ResinProfile,
    SliceSettings,
    Vec<SliceObject>,
);

fn load(dir: &std::path::Path) -> Loaded {
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).expect(n);
    let printer: PrinterProfile = serde_json::from_str(&read("printer.json")).expect("printer");
    let resin: ResinProfile = serde_json::from_str(&read("resin.json")).expect("resin");
    let effects: rs_core::ImageEffects =
        serde_json::from_str(&read("effects.json")).expect("effects");
    let s = read("settings.txt");
    let mut it = s.split_whitespace();
    let settings = SliceSettings {
        sample_offset_mm: it.next().expect("offset").parse().expect("offset"),
        gpu_pack_shift: it.next().expect("shift").parse().expect("shift"),
        effects,
    };
    let b = std::fs::read(dir.join("objects.bin")).expect("objects");
    let u32_at = |at: &mut usize| {
        let v = u32::from_le_bytes(b[*at..*at + 4].try_into().expect("4 bytes"));
        *at += 4;
        v
    };
    let mut at = 0;
    let mut objects = Vec::new();
    while at < b.len() {
        let kind = match b[at] {
            0 => ObjectKind::Model,
            1 => ObjectKind::SolidModel,
            2 => ObjectKind::Hole,
            _ => ObjectKind::Support,
        };
        at += 1;
        let nv = u32_at(&mut at) as usize;
        let mut positions = Vec::with_capacity(nv);
        for _ in 0..nv {
            let mut p = [0f32; 3];
            for v in &mut p {
                *v = f32::from_bits(u32_at(&mut at));
            }
            positions.push(p);
        }
        let nt = u32_at(&mut at) as usize;
        let mut triangles = Vec::with_capacity(nt);
        for _ in 0..nt {
            triangles.push([u32_at(&mut at), u32_at(&mut at), u32_at(&mut at)]);
        }
        objects.push(SliceObject {
            mesh: Arc::new(Mesh::new(positions, triangles)),
            kind,
        });
    }
    (printer, resin, settings, objects)
}

fn fnv(layers: &[SlicedLayer]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for l in layers {
        for &b in &l.image {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

#[test]
#[ignore = "benchmark: run with --ignored and RS_ENGINE_DUMP"]
fn bench_dump() {
    let dir = std::env::var("RS_ENGINE_DUMP").expect("RS_ENGINE_DUMP");
    let (printer, resin, settings, objects) = load(std::path::Path::new(&dir));
    let scale = resin.shrink_scale();
    let planned = planned_layers(&resin, &objects, &settings, scale[2]);
    let grid = printer_grid(&printer, &settings);
    let job = Job {
        resin: &resin,
        settings: &settings,
        grid: &grid,
        scale,
        mask: screen_mask(&printer, &grid).expect("mask"),
    };
    eprintln!(
        "{} objects, {} layers, grid {}x{}, scale {scale:?}, mask {}, effects {:?}, comp {:?}",
        objects.len(),
        planned.len(),
        grid.width,
        grid.height,
        job.mask.is_some(),
        settings.effects,
        resin.xy_compensation_for_layer(100)
    );
    let t = Instant::now();
    let indexes: Vec<(SliceIndex<'_>, ObjectKind)> = objects
        .iter()
        .map(|o| (SliceIndex::new(&o.mesh), o.kind))
        .collect();
    let index_time = t.elapsed();
    let step: usize = std::env::var("RS_ENGINE_STEP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    if step > 0 {
        // One thread, stage by stage, every `step`th layer.
        let mut sweeps = Sweeps::new(&indexes, &job);
        let mut sweeps2 = Sweeps::new(&indexes, &job);
        let (mut cut, mut fill, mut aa, mut enc, mut whole) = (
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
        );
        let mut bytes = 0u64;
        for layer in planned.iter().step_by(step) {
            let t0 = Instant::now();
            let l = render_layer(layer, &job, &mut sweeps2);
            whole += t0.elapsed();
            bytes += l.image.len() as u64;
            let t0 = Instant::now();
            let z = (layer.top_z_mm - settings.sample_offset_mm) / scale[2];
            let mut body = Vec::new();
            let mut sup = Vec::new();
            for (sweep, kind) in &mut sweeps.at {
                let rings = sweep.slice(z).contours.into_iter().map(|c| c.points);
                if *kind == ObjectKind::Support {
                    sup.extend(rings);
                } else {
                    body.extend(rings);
                }
            }
            let t1 = Instant::now();
            let fill_rings =
                |r: &[Vec<[f64; 2]>]| rs_raster::fill_nonzero(r.iter().map(Vec::as_slice), &grid);
            let main = fill_rings(&body);
            let supp = fill_rings(&sup);
            let t2 = Instant::now();
            let rb = rs_raster::stairs::stair_layer(
                &main,
                &supp,
                settings.effects.anti_aliasing.level(),
                settings.effects.grey_offset_pct.min(100),
                settings.effects.effects_on_supports,
            );
            let t3 = Instant::now();
            let e = encode_runs(&rb.runs);
            let t4 = Instant::now();
            bytes += e.data.len() as u64;
            cut += t1 - t0;
            fill += t2 - t1;
            aa += t3 - t2;
            enc += t4 - t3;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        eprintln!(
            "one thread, every {step}th layer: render_layer {:.0} ms; cut {:.0} + fill {:.0} + AA {:.0} + encode {:.0} = {:.0}; index {:.0} ms [{bytes}]",
            ms(whole),
            ms(cut),
            ms(fill),
            ms(aa),
            ms(enc),
            ms(cut + fill + aa + enc),
            ms(index_time)
        );
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let runs: usize = std::env::var("RS_ENGINE_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    for _ in 0..runs {
        let t = Instant::now();
        let out = slice(
            &printer,
            &resin,
            &objects,
            &settings,
            &Control {
                cancel: &cancel,
                progress: &|_, _| {},
            },
        )
        .expect("slices");
        eprintln!(
            "slice, {} threads: {:.2} s, images {:016x}",
            rayon::current_num_threads(),
            t.elapsed().as_secs_f64(),
            fnv(&out.layers)
        );
    }
}
