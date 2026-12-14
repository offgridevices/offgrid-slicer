//! Automatic supports on a wide flat plate stay quick, and no denser than
//! the preset's spacing: once they made far more tips and took 10–60 s.
//!
//! This test has its own file so it runs in its own process, with no other
//! test alongside: the time it checks is the process's time on the CPU
//! (all threads together), which other programs running on a busy machine
//! do not add to, unlike the clock.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_mesh::{Bvh, Mat4, Vec3, cuboid};
use rs_supports::*;

/// The Saturn 4 Ultra's plate, mm.
const PLATE: [f64; 2] = [218.88, 122.88];

/// CPU seconds one run may take: under a second normally, even on a busy
/// machine; the slow version took over a minute.
const CPU_BUDGET_S: f64 = 8.0;

/// Seconds this process has spent on the CPU, all threads together.
#[cfg(unix)]
fn cpu_s() -> Option<f64> {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    Some(t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9)
}

#[cfg(not(unix))]
fn cpu_s() -> Option<f64> {
    None
}

/// A flat plate 150 × 80 × 1 (and 2) mm lifted 5 mm, on every preset, with
/// the app's default options (secondary and steadying tips on) and without
/// them.
#[test]
fn flat_wide_plate_is_quick() {
    let mut slow = Vec::new();
    for thick in [1.0, 2.0] {
        let mut model = cuboid(Vec3::ZERO, Vec3::new(150.0, 80.0, thick));
        model.transform(&Mat4::translation(Vec3::new(-75.0, -40.0, 5.0)));
        let bvh = Bvh::build(&model);
        for preset in SupportPreset::ALL {
            for (label, sec, steady) in [
                ("plain", false, false),
                ("secondary", true, false),
                ("steadying", false, true),
                ("app default", true, true),
            ] {
                let opts = AutoSupportOptions {
                    secondary: sec.then(SecondaryOptions::default),
                    steadying: steady.then(SteadyingOptions::default),
                    plate_mm: Some([PLATE[0] - 6.0, PLATE[1] - 6.0]),
                    ..AutoSupportOptions::for_preset(preset)
                };
                let (t, c) = (Instant::now(), cpu_s());
                let r = auto_supports(&model, &bvh, None, &opts, &|_| {}, &AtomicBool::new(false))
                    .unwrap();
                let wall = t.elapsed().as_secs_f64();
                let cpu = c.zip(cpu_s()).map(|(a, b)| b - a);
                println!(
                    "flat 150×80×{thick} {} {label:<12} {:5} supports in {wall:6.2} s, cpu {:6.2} s",
                    preset.name(),
                    r.supports.len(),
                    cpu.unwrap_or(f64::NAN),
                );
                // Without a CPU clock, the clock, with room for a busy
                // machine.
                let too_slow = match cpu {
                    Some(cpu) => cpu > CPU_BUDGET_S,
                    None => wall > 8.0,
                };
                // Tips (braces aside): no more than the preset's spacing
                // under flat roofs gives the plate's area, and a little.
                let tips = r
                    .supports
                    .iter()
                    .filter(|s| s.parent_tip_id.is_none())
                    .count();
                let pitch = opts.spacing_mm * opts.flat_share.unwrap_or(1.0);
                let most = 1.2 * 150.0 * 80.0 / (pitch * pitch);
                if too_slow || tips as f64 > most {
                    slow.push(format!(
                        "{thick} mm {} {label}: {tips} tips (at most {most:.0}) in {wall:.1} s (cpu {:.1} s)",
                        preset.name(),
                        cpu.unwrap_or(f64::NAN),
                    ));
                }
            }
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
