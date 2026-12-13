//! The island check on a plate dumped by the app's bench
//! (`RS_BENCH_DUMP`): its parts' times. Ignored in normal runs:
//!
//! ```text
//! RS_ENGINE_DUMP=/dir cargo test --release -p rs-supports bench_islands -- --ignored --nocapture
//! ```

use std::time::Instant;

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh};

use crate::layers::{IslandOptions, LayerStack};

/// Every object of the dump but holes, as one mesh (as the app checks it).
fn load(dir: &std::path::Path) -> Mesh {
    let b = std::fs::read(dir.join("objects.bin")).expect("objects");
    let u32_at = |at: &mut usize| {
        let v = u32::from_le_bytes(b[*at..*at + 4].try_into().expect("4 bytes"));
        *at += 4;
        v
    };
    let mut at = 0;
    let mut all = Mesh::default();
    while at < b.len() {
        let hole = b[at] == 2;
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
        if !hole {
            all.append(&Mesh::new(positions, triangles));
        }
    }
    all
}

#[test]
#[ignore = "benchmark: run with --ignored and RS_ENGINE_DUMP"]
fn bench_islands() {
    let dir = std::env::var("RS_ENGINE_DUMP").expect("RS_ENGINE_DUMP");
    let all = load(std::path::Path::new(&dir));
    let opts = IslandOptions::default();
    for _ in 0..2 {
        let t = Instant::now();
        let bvh = Bvh::build(&all);
        let t_bvh = t.elapsed();
        let t = Instant::now();
        let stack = LayerStack::new(&all, opts.layer_mm, opts.cell_mm, &|| false).expect("stack");
        let t_stack = t.elapsed();
        let t = Instant::now();
        let found: usize = (0..stack.zs.len())
            .into_par_iter()
            .map(|k| stack.islands(k, &all, &bvh).len())
            .sum();
        let t_islands = t.elapsed();
        let t = Instant::now();
        let islands = crate::find_islands(&all, &bvh, &opts);
        let whole = islands.len();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in format!("{islands:?}").bytes().chain(
            stack
                .filled
                .iter()
                .flat_map(|c| c.ones().map(|n| n as u32).collect::<Vec<_>>())
                .flat_map(u32::to_le_bytes),
        ) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        eprintln!(
            "{} triangles, {} layers: bvh {:.2} s, stack {:.2} s, islands {:.2} s ({found}); whole {:.2} s ({whole}), {} threads, hash {h:016x}",
            all.triangles.len(),
            stack.zs.len(),
            t_bvh.as_secs_f64(),
            t_stack.as_secs_f64(),
            t_islands.as_secs_f64(),
            t.elapsed().as_secs_f64(),
            rayon::current_num_threads()
        );
    }
}
