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

/// The film pulls straight down, so a leaning tip takes part of the pull
/// sideways and bends: four Medium tips holding the 10 × 10 mm slab are
/// loaded 0.34× standing straight, but leaning 35° (as tips on sloped
/// undersides do) each is stressed cos 35° + 5.08·sin 35° = 3.7 times as
/// much, past what it holds.
#[test]
fn leaning_tips_hold_less_than_straight_ones() {
    let slab = cuboid(v(-5.0, -5.0, 5.0), v(5.0, 5.0, 7.0));
    let corners = [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)];
    let lean = 35f64.to_radians();
    let straight: Vec<_> = corners.iter().map(|&(x, y)| tip_at(x, y, 5.0)).collect();
    let leaning: Vec<_> = corners
        .iter()
        .map(|&(x, y)| ParametricSupport {
            tip_normal: [lean.sin(), 0.0, -lean.cos()],
            base: [x + 5.0 * lean.tan(), y, 0.0],
            ..tip_at(x, y, 5.0)
        })
        .collect();
    let a = check(&slab, &straight);
    let b = check(&slab, &leaning);
    assert_eq!(a.overloaded_layers, 0);
    let factor = lean.cos() + 5.08 * lean.sin();
    assert!(
        (b.worst_tip_load.ratio / a.worst_tip_load.ratio - factor).abs() < 0.05 * factor,
        "{} vs {}",
        b.worst_tip_load.ratio,
        a.worst_tip_load.ratio
    );
    assert!(b.worst_tip_load.ratio > 1.0 && b.overloaded_layers > 0);
    assert!(!b.sound());
}

/// A T stood on a corner of its column: every face is steeper than the
/// overhang angle, so overhang tips alone would leave its arms, which grow
/// fast, on a handful of tips. Tips are added on the steep undersides until
/// they hold twice the film's pull, at most half the check's limit.
#[test]
fn a_part_standing_on_a_corner_is_held_with_room_to_spare() {
    let mut tee = cuboid(v(-3.0, -3.0, 0.0), v(3.0, 3.0, 10.0));
    tee.append(&cuboid(v(-15.0, -5.0, 10.0), v(15.0, 5.0, 13.0)));
    // The corner (-1, -1, 1) of the column pointing straight down.
    let d = v(-1.0, -1.0, 1.0).normalized();
    let angle = d.dot(-Vec3::Z).acos();
    tee.transform(&Mat4::rotation(d.cross(-Vec3::Z).normalized(), angle));
    let b = tee.bounds();
    tee.transform(&Mat4::translation(v(0.0, 0.0, 5.0 - b.min.z)));
    let bvh = Bvh::build(&tee);
    let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
    let r = auto_supports(&tee, &bvh, None, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    let q = check(&tee, &r.supports);
    assert!(q.sound(), "{q:?}");
    assert!(
        q.worst_tip_load.ratio <= 0.55,
        "{} tips, worst load {:.2}",
        r.supports.len(),
        q.worst_tip_load.ratio
    );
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

/// A tip touching an island a hair above the slice the island first shows
/// in holds it from that slice on: the check's layers are 0.1 mm apart,
/// and the island's underside (6.345 mm) is under the slice at 6.35 mm,
/// its tip's contact (6.352 mm) just over it.
#[test]
fn a_tip_a_hair_above_a_slice_holds_the_island_that_slice_starts() {
    let mut model = cuboid(v(0.0, 0.0, 0.0), v(2.0, 2.0, 10.0));
    model.append(&cuboid(v(2.6, 0.0, 6.345), v(5.0, 2.0, 8.0)));
    let tips = [tip_at(3.2, 1.0, 6.352), tip_at(4.4, 1.0, 6.352)];
    let q = check(&model, &tips);
    assert!(q.unheld.is_empty(), "{:?}", q.unheld);
}

/// A cone hanging point down 5 mm over the plate: its point is thinner
/// than the check's grid for its first few slices. With automatic
/// supports it is held; with the tip under its point taken away, the
/// check still finds the point held by nothing.
#[test]
fn a_hanging_point_thinner_than_a_cell_is_held_only_by_its_tip() {
    let mut cone = rs_mesh::shapes::frustum(15.0, 0.0, 36.0, 64, 0.0);
    cone.transform(&Mat4::rotation(v(1.0, 0.0, 0.0), PI));
    let b = cone.bounds();
    cone.transform(&Mat4::translation(v(0.0, 0.0, 5.0 - b.min.z)));
    let bvh = Bvh::build(&cone);
    let opts = AutoSupportOptions::for_preset(SupportPreset::Medium);
    let cancel = AtomicBool::new(false);
    let mut placed = auto_supports(&cone, &bvh, None, &opts, &|_| {}, &cancel)
        .unwrap()
        .supports;
    let build = BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    };
    let check = QualityOptions::for_auto(opts);
    let q = assess(&cone, &bvh, &placed, &build, &check);
    assert!(q.unheld.is_empty(), "{:?}", q.unheld);
    let lowest = placed
        .iter()
        .enumerate()
        .filter(|(_, s)| s.parent_tip_id.is_none())
        .min_by(|a, b| a.1.tip[2].total_cmp(&b.1.tip[2]))
        .map(|(i, _)| i)
        .unwrap();
    let gone = placed.remove(lowest).id;
    placed.retain(|s| {
        s.parent_tip_id.as_deref() != Some(&gone) && s.parent_base_id.as_deref() != Some(&gone)
    });
    let q = assess(&cone, &bvh, &placed, &build, &check);
    assert!(!q.unheld.is_empty(), "the point is held by nothing");
}
