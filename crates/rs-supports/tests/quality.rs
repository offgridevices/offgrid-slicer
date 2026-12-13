//! The support check ([`assess`]): its peel load is the film's pull on a
//! piece over what the tips under it hold, and automatic supports on the
//! test shapes leave nothing in mid-air, nothing out of reach and no tip
//! overloaded.

use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3, cuboid};
use rs_scene::ParametricSupport;
use rs_supports::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A support from the plate to a tip at `(x, y, z)` facing down.
fn tip_at(x: f64, y: f64, z: f64) -> ParametricSupport {
    ParametricSupport {
        id: format!("s{x}-{y}"),
        tip: [x, y, z],
        tip_normal: [0.0, 0.0, -1.0],
        base: [x, y, 0.0],
        base_normal: [0.0, 0.0, 1.0],
        ..Default::default()
    }
}

fn check(model: &Mesh, supports: &[ParametricSupport]) -> Quality {
    let bvh = Bvh::build(model);
    let opts = QualityOptions::default();
    let build = BuildOptions {
        fallback: opts.auto.settings.clone(),
        ..BuildOptions::default()
    };
    assess(model, &bvh, supports, &build, &opts)
}

/// A 10 × 10 mm slab 5 mm up on one Medium tip: the film pulls
/// 19 kPa × 100 mm² = 1.9 N; a 0.6 mm contact holds 5 MPa × 0.283 mm² =
/// 1.41 N, so the tip is loaded 1.34×. Four tips share it (0.34×).
#[test]
fn peel_load_is_the_pull_over_what_the_tips_hold() {
    let slab = cuboid(v(-5.0, -5.0, 5.0), v(5.0, 5.0, 7.0));
    let one = check(&slab, &[tip_at(0.0, 0.0, 5.0)]);
    let contact = PI * 0.6 * 0.6 / 4.0;
    let ratio = QualityOptions::default().peel_kpa * 1e-3 * 100.0
        / (QualityOptions::default().tip_mpa * contact);
    let w = one.worst_tip_load;
    assert_eq!(w.tips, 1);
    assert!(
        (w.ratio - ratio).abs() < 0.05 * ratio,
        "{} vs {ratio}",
        w.ratio
    );
    assert!(one.overloaded_layers > 0);
    assert!(!one.sound());
    let four: Vec<_> = [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)]
        .iter()
        .map(|&(x, y)| tip_at(x, y, 5.0))
        .collect();
    let q = check(&slab, &four);
    assert_eq!(q.worst_tip_load.tips, 4);
    assert!((q.worst_tip_load.ratio - ratio / 4.0).abs() < 0.05 * ratio);
    assert_eq!(q.overloaded_layers, 0);
    assert!((q.contact_mm2 - 4.0 * contact).abs() < 1e-9);
}

/// A slab with no supports prints in mid-air: an island left, every
/// place under it out of reach.
#[test]
fn a_slab_without_supports_is_unsound() {
    let slab = cuboid(v(-5.0, -5.0, 5.0), v(5.0, 5.0, 7.0));
    let q = check(&slab, &[]);
    assert_eq!(q.supports, 0);
    assert!(q.islands_left > 0);
    assert!(!q.uncovered.is_empty());
    // Nothing holds it: an unheld piece, never an infinite share.
    assert!(!q.unheld.is_empty());
    assert!(q.worst_tip_load.ratio.is_finite());
    assert!(!q.sound());
}

/// A model standing on the plate needs nothing and pulls on no tip.
#[test]
fn a_model_on_the_plate_is_sound_without_supports() {
    let block = cuboid(v(-5.0, -5.0, 0.0), v(5.0, 5.0, 4.0));
    let q = check(&block, &[]);
    assert!(q.sound(), "{q:?}");
    assert_eq!(q.peak_area_mm2.round(), 100.0);
}

/// Automatic supports with the app's starting settings on every test
/// shape, lifted 5 mm: no island left (specks aside) or short of tips, no
/// place out of reach of a tip, no tip loaded past what it holds.
#[test]
fn automatic_supports_hold_every_test_shape() {
    let cancel = AtomicBool::new(false);
    let mut failures = Vec::new();
    for (name, mesh) in samples::all() {
        let mut placed = mesh.clone();
        let b = placed.bounds();
        let c = b.center();
        placed.transform(&Mat4::translation(v(-c.x, -c.y, 5.0 - b.min.z)));
        let bvh = Bvh::build(&placed);
        let mut opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        opts.secondary = Some(SecondaryOptions::default());
        opts.steadying = Some(SteadyingOptions::default());
        let r = auto_supports(&placed, &bvh, None, &opts, &|_| {}, &cancel).unwrap();
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            ..BuildOptions::default()
        };
        let q = assess(
            &placed,
            &bvh,
            &r.supports,
            &build,
            &QualityOptions::for_auto(opts),
        );
        println!(
            "{name}: {} supports, {} islands left, {} of {} places uncovered, {} short, worst load ×{:.2}",
            q.supports,
            q.islands_left,
            q.uncovered.len(),
            q.places,
            q.short_of_tips.len(),
            q.worst_tip_load.ratio
        );
        if !q.sound() {
            failures.push(format!("{name}: {q:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A 4 × 4 mm block floating 5 mm up, islands only: about 5.7 mm across,
/// too long for one 0.6 mm tip (1.9 mm) and short enough for two, so it
/// gets a second at its far end and the check finds it held.
#[test]
fn an_island_too_long_for_one_tip_gets_two() {
    let block = cuboid(v(0.0, 0.0, 5.0), v(4.0, 4.0, 7.0));
    let bvh = Bvh::build(&block);
    let mut opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
    opts.support_overhangs = false;
    let cancel = AtomicBool::new(false);
    let r = auto_supports(&block, &bvh, None, &opts, &|_| {}, &cancel).unwrap();
    assert_eq!(r.islands, 1, "{r:?}");
    assert_eq!(r.supports.len(), 2, "{r:?}");
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let q = assess(
        &block,
        &bvh,
        &r.supports,
        &build,
        &QualityOptions::for_auto(opts.clone()),
    );
    assert!(q.short_of_tips.is_empty(), "{q:?}");
    // One tip alone is short.
    let one = assess(
        &block,
        &bvh,
        &r.supports[..1],
        &build,
        &QualityOptions::for_auto(opts),
    );
    assert_eq!(one.short_of_tips.len(), 1, "{one:?}");
}

/// Placing and checking in one go, as the app does, finds what placing
/// and then [`assess`] find (islands left aside: slicing finds those).
#[test]
fn checking_while_placing_matches_the_check_after() {
    let cancel = AtomicBool::new(false);
    for (name, mesh) in samples::all() {
        let mut placed = mesh.clone();
        let b = placed.bounds();
        let c = b.center();
        placed.transform(&Mat4::translation(v(-c.x, -c.y, 5.0 - b.min.z)));
        let bvh = Bvh::build(&placed);
        let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            ..BuildOptions::default()
        };
        let mut check = QualityOptions::for_auto(opts);
        check.islands = false;
        let (r, during) =
            auto_supports_checked(&placed, &bvh, None, None, &check, &build, &|_| {}, &cancel)
                .unwrap();
        let after = assess(&placed, &bvh, &r.supports, &build, &check);
        assert_eq!(during, after, "{name}");
        assert_eq!(during.islands_left + during.specks_left, 0, "{name}");
    }
}
