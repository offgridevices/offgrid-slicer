use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rs_mesh::{Vec3, cuboid};
use rs_orient::rotation::{down_for_rotation, from_euler_deg};
use rs_orient::{
    Heuristic, OrientError, OrientOptions, Orienter, Preset, TrialOptions, auto_orient,
};

fn run(mesh: &rs_mesh::Mesh, opts: &OrientOptions) -> rs_orient::OrientResult {
    auto_orient(mesh, opts, &|_| {}, &AtomicBool::new(false)).unwrap()
}

#[test]
fn fastest_lays_a_tall_bar_down() {
    let bar = cuboid(Vec3::ZERO, Vec3::new(6.0, 8.0, 60.0));
    let opts = OrientOptions {
        model: Arc::new(Heuristic::preset(Preset::Fastest)),
        trial: Some(TrialOptions {
            goal: Preset::Fastest,
            ..TrialOptions::default()
        }),
        ..OrientOptions::default()
    };
    let r = run(&bar, &opts);
    assert!(r.best.metrics.height_mm < 20.0, "{:?}", r.best.metrics);
    assert!(r.best.score < r.original.score);
    // The rotation really produces that height.
    let b = bar.bounds_transformed(&r.rotation);
    assert!((b.size().z - r.best.metrics.height_mm).abs() < 1e-6);
    // The Euler angles rebuild the same rotation.
    let again = from_euler_deg(r.euler_deg);
    assert!((down_for_rotation(&again) - r.best.down).length() < 1e-9);
}

#[test]
fn plate_printing_avoids_the_overhanging_cap() {
    // A 30 × 30 × 4 cap on a 6 × 6 × 20 stem: cap up, its underside needs
    // supports. On the plate it should stand cap down, needing no supports
    // (the boxes overlap, so the hidden face where they meet still counts
    // as 36 mm² of overhang in the estimate).
    let mut m = cuboid(Vec3::new(12.0, 12.0, 0.0), Vec3::new(18.0, 18.0, 20.0));
    m.append(&cuboid(
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(30.0, 30.0, 24.0),
    ));
    let opts = OrientOptions {
        lift_mm: 0.0,
        model: Arc::new(Heuristic::preset(Preset::MinimiseSupports)),
        trial: Some(TrialOptions {
            goal: Preset::MinimiseSupports,
            ..TrialOptions::default()
        }),
        ..OrientOptions::default()
    };
    let r = run(&m, &opts);
    assert!(
        r.original.metrics.overhang_area_mm2 > 800.0,
        "{:?}",
        r.original.metrics
    );
    assert!(
        r.best.metrics.overhang_area_mm2 <= 36.0 + 1e-6,
        "{:?}",
        r.best.metrics
    );
    let trial = r.best.trial.expect("trial supports");
    assert_eq!(trial.supports, 0, "{trial:?}");
    assert!(r.trials >= 7);
}

#[test]
fn cancel_stops_the_search() {
    let bar = cuboid(Vec3::ZERO, Vec3::new(6.0, 8.0, 60.0));
    let err = auto_orient(
        &bar,
        &OrientOptions::default(),
        &|_| {},
        &AtomicBool::new(true),
    );
    assert_eq!(err.unwrap_err(), OrientError::Cancelled);
    let empty = rs_mesh::Mesh::default();
    assert_eq!(
        auto_orient(
            &empty,
            &OrientOptions::default(),
            &|_| {},
            &AtomicBool::new(false)
        )
        .unwrap_err(),
        OrientError::EmptyMesh
    );
    let o = Orienter::new(
        &cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)),
        &OrientOptions::default(),
    )
    .unwrap();
    assert_eq!(o.scale().area_mm2, 6.0);
}

#[test]
fn trial_supports_stand_a_tower_on_its_base_on_the_plate() {
    // A 4 × 4 × 50 tower on a 20 × 20 × 2 base, printed on the plate:
    // standing on its base nothing needs supports; lying down the whole
    // tower does.
    let mut m = cuboid(Vec3::new(8.0, 8.0, 2.0), Vec3::new(12.0, 12.0, 52.0));
    m.append(&cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 2.0)));
    let on_plate = OrientOptions {
        lift_mm: 0.0,
        ..OrientOptions::default()
    };
    let r = run(&m, &on_plate);
    let t = r.best.trial.expect("trial supports");
    assert!(
        r.best.metrics.height_mm > 50.0,
        "{:?} {t:?}",
        r.best.metrics
    );
    assert_eq!(t.supports, 0);
    // Without the trial step the search still runs, on scores alone.
    let plain = run(
        &m,
        &OrientOptions {
            trial: None,
            ..on_plate
        },
    );
    assert!(plain.best.trial.is_none() && plain.trials == 0);
}

#[test]
fn trial_supports_avoid_suction_cups() {
    // A 30 × 30 box, 15 deep, open on one side. Opening away from the
    // plate, its floor needs few supports but the box seals against the
    // film: a suction cup every layer.
    let mut cup = cuboid(Vec3::ZERO, Vec3::new(30.0, 30.0, 2.0));
    cup.append(&cuboid(Vec3::ZERO, Vec3::new(2.0, 30.0, 15.0)));
    cup.append(&cuboid(
        Vec3::new(28.0, 0.0, 0.0),
        Vec3::new(30.0, 30.0, 15.0),
    ));
    cup.append(&cuboid(Vec3::ZERO, Vec3::new(30.0, 2.0, 15.0)));
    cup.append(&cuboid(
        Vec3::new(0.0, 28.0, 0.0),
        Vec3::new(30.0, 30.0, 15.0),
    ));
    let r = run(&cup, &OrientOptions::default());
    let t = r.best.trial.expect("trial supports");
    assert_eq!(t.cups, 0, "{t:?}");
}

/// Balanced, a test shape is turned from the way it was loaded only when
/// trial supports hold it measurably better (fewer problems, or as many
/// and a tenth less peel pull), or hold it as well and cost a tenth less,
/// and to the same way up as before. Both trials are in the result.
#[test]
fn turns_only_when_measurably_better() {
    use rs_orient::MEASURABLY_LESS as LESS;
    for (name, mesh) in rs_supports::samples::all() {
        let r = run(&mesh, &OrientOptions::default());
        // The way up chosen today, pinned so a faster search must pick
        // the same.
        let pinned = match name {
            "figure" => [0.0530, 0.8039, 0.5924],
            "tower" => [-0.5812, 0.5790, 0.5718],
            "cup" => [0.0, 0.0, 1.0],
            "plate" => [-0.0016, -0.8173, -0.5762],
            "bracket" => [-0.5824, -0.5762, -0.5734],
            other => panic!("no pinned way up for {other}"),
        };
        let d = r.best.down;
        assert!(
            (d - rs_mesh::Vec3::new(pinned[0], pinned[1], pinned[2])).length() < 1e-3,
            "{name}: now faces {d:?} down, was {pinned:?}"
        );
        let (Some(now), Some(was)) = (r.best.trial, r.original.trial) else {
            panic!("{name}: no trial for {:?}", r.best.trial);
        };
        let (Some(a), Some(b)) = (now.safety, was.safety) else {
            panic!("{name}: a trial without its check: {now:?}");
        };
        if r.best.rotation != r.original.rotation {
            let safer = a.problems < b.problems
                || (a.problems == b.problems && a.peak_peel_n < LESS * b.peak_peel_n);
            let as_safe = a.problems <= b.problems && a.peak_peel_n <= b.peak_peel_n + 1e-9;
            assert!(
                safer || (as_safe && now.cost < LESS * was.cost),
                "{name}: {now:?} as loaded {was:?}"
            );
        }
    }
}
