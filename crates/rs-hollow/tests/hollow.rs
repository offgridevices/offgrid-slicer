use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use rs_hollow::{
    Blocker, BlockerShape, HollowError, HollowSettings, InfillSettings, InfillType, drain_hole,
    hollow, hollow_with_progress,
};
use rs_mesh::{Mesh, Vec3, cuboid};
use rs_slice::SliceIndex;

/// Every directed edge appears once and its reverse once: closed, 2-manifold
/// along edges, consistently wound.
fn assert_closed_and_consistent(m: &Mesh) {
    let mut directed: HashMap<(u32, u32), u32> = HashMap::new();
    for t in &m.triangles {
        assert!(
            t[0] != t[1] && t[1] != t[2] && t[0] != t[2],
            "repeated vertex in {t:?}"
        );
        for k in 0..3 {
            *directed.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    for (&(a, b), &n) in &directed {
        assert_eq!(n, 1, "directed edge {a}->{b} used {n} times");
        assert_eq!(
            directed.get(&(b, a)),
            Some(&1),
            "edge {a}->{b} has no opposite"
        );
    }
}

fn cube(size: f64) -> Mesh {
    cuboid(Vec3::ZERO, Vec3::new(size, size, size))
}

fn icosphere(radius: f64, subdivisions: u32) -> Mesh {
    let t = (1.0 + 5f64.sqrt()) / 2.0;
    let mut p: Vec<Vec3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalized())
    .collect();
    let mut f: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdivisions {
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next = Vec::with_capacity(f.len() * 4);
        for tri in &f {
            let mut m = [0u32; 3];
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                m[k] = *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    p.push(((p[a as usize] + p[b as usize]) * 0.5).normalized());
                    p.len() as u32 - 1
                });
            }
            next.extend([
                [tri[0], m[0], m[2]],
                [tri[1], m[1], m[0]],
                [tri[2], m[2], m[1]],
                [m[0], m[1], m[2]],
            ]);
        }
        f = next;
    }
    let centre = Vec3::new(20.0, 20.0, radius + 1.0);
    Mesh::new(
        p.iter().map(|&v| (centre + v * radius).to_f32()).collect(),
        f,
    )
}

fn settings(wall: f64, resolution: f64) -> HollowSettings {
    HollowSettings {
        wall_thickness_mm: wall,
        resolution_mm: Some(resolution),
        min_cavity_volume_mm3: 1.0,
        infill: None,
    }
}

#[test]
fn cube_inner_shell_is_closed_and_inside_out() {
    let start = Instant::now();
    let r = hollow(&cube(20.0), &settings(2.0, 0.5)).unwrap();
    let v = r.inner.signed_volume();
    eprintln!(
        "cube: {} triangles, signed volume {v:.2} mm³ (ideal −4096), {:?}",
        r.inner.triangles.len(),
        start.elapsed()
    );
    assert_closed_and_consistent(&r.inner);
    // Marching tetrahedra on an exact distance field: faces are exact, the
    // 12 inner edges and 8 corners are bevelled by less than one cell
    // (≲ 12·16 mm·h²/2 ≈ 24 mm³ at h = 0.5).
    assert!((v + 4096.0).abs() < 30.0, "volume {v}");
    assert!((r.cavity_volume_mm3 + v).abs() < 1e-9);
    assert_eq!(r.cavities, 1);
    let b = r.inner.bounds();
    for a in 0..3 {
        assert!(
            (b.min[a] - 2.0).abs() < 0.01 && (b.max[a] - 18.0).abs() < 0.01,
            "{b:?}"
        );
    }
}

#[test]
fn cube_and_shell_slice_into_ccw_outer_and_cw_hole() {
    let outer = cube(20.0);
    let r = hollow(&outer, &settings(2.0, 0.5)).unwrap();
    let mut both = outer.clone();
    both.append(&r.inner);
    let index = SliceIndex::new(&both);
    let layer = index.slice(10.05);
    assert!(layer.health.is_clean(), "{:?}", layer.health);
    let mut areas: Vec<f64> = layer.contours.iter().map(|c| c.signed_area()).collect();
    areas.sort_by(f64::total_cmp);
    eprintln!("slice areas at z=10.05: {areas:?}");
    assert_eq!(areas.len(), 2);
    assert!(layer.contours.iter().all(|c| c.closed));
    assert!((areas[1] - 400.0).abs() < 1e-6);
    // 16 × 16 square with corners bevelled within one cell.
    assert!(
        areas[0] < 0.0 && (areas[0] + 256.0).abs() < 0.5,
        "{}",
        areas[0]
    );
}

#[test]
fn sphere_inner_shell() {
    let sphere = icosphere(10.0, 4);
    let outer_volume = sphere.signed_volume();
    let r = hollow(&sphere, &settings(2.0, 0.5)).unwrap();
    assert_closed_and_consistent(&r.inner);
    // Inward offset of the polyhedron ≈ sphere of the equivalent radius − 2.
    let r_eff = (3.0 * outer_volume / (4.0 * std::f64::consts::PI)).cbrt();
    let expected = 4.0 / 3.0 * std::f64::consts::PI * (r_eff - 2.0).powi(3);
    let v = -r.inner.signed_volume();
    eprintln!(
        "sphere: outer {outer_volume:.1}, cavity {v:.1} (expected ≈ {expected:.1}), {} tris",
        r.inner.triangles.len()
    );
    assert!(
        (v - expected).abs() / expected < 0.01,
        "cavity {v} vs {expected}"
    );
}

#[test]
fn small_mesh_defects_do_not_break_the_inside_test() {
    let sphere = icosphere(10.0, 4);
    let intact = hollow(&sphere, &settings(2.0, 0.5)).unwrap();
    // Punch holes: drop a few scattered triangles (≈ 0.8 mm edges).
    let mut holed = sphere.clone();
    for t in [4000, 3000, 2000, 1000, 17] {
        holed.triangles.remove(t);
    }
    let r = hollow(&holed, &settings(2.0, 0.5)).unwrap();
    assert_closed_and_consistent(&r.inner);
    let rel = r.cavity_volume_mm3 / intact.cavity_volume_mm3 - 1.0;
    assert_eq!(r.cavities, 1);
    assert!(rel.abs() < 0.01, "holed: {rel}");

    // Two overlapping shells (an un-unioned multi-body model): the overlap is
    // solid under the non-zero rule, so there is still one cavity. Distances
    // are measured to the outside of the union only, buried faces left out
    // (HOLLOW-9): the cavity is the union of the two offset spheres (shift
    // 0.3 mm → ≈ 0.3 · 3/(4·8) ≈ 3 % larger).
    let mut overlapped = sphere.clone();
    overlapped.append(&sphere.transformed(&rs_mesh::Mat4::translation(Vec3::new(0.3, 0.0, 0.0))));
    let r = hollow(&overlapped, &settings(2.0, 0.5)).unwrap();
    assert_closed_and_consistent(&r.inner);
    let rel = r.cavity_volume_mm3 / intact.cavity_volume_mm3 - 1.0;
    eprintln!(
        "overlapping shells: cavity {:+.2} % vs one shell",
        100.0 * rel
    );
    assert_eq!(r.cavities, 1);
    assert!((0.01..0.06).contains(&rel), "overlapped: {rel}");
}

#[test]
fn model_thinner_than_two_walls_has_no_cavity() {
    let plate = cuboid(Vec3::ZERO, Vec3::new(30.0, 30.0, 3.9));
    let r = hollow(&plate, &settings(2.0, 0.5)).unwrap();
    assert!(r.inner.is_empty());
    assert_eq!(r.cavity_volume_mm3, 0.0);
    // Diagonal slab: not caught by the bounding-box shortcut.
    let rot = rs_mesh::Mat4::rotation(Vec3::new(1.0, 1.0, 0.0).normalized(), 0.7);
    let tilted = cuboid(Vec3::ZERO, Vec3::new(30.0, 30.0, 3.5)).transformed(&rot);
    let r = hollow(&tilted, &settings(2.0, 0.5)).unwrap();
    assert!(r.inner.is_empty(), "{} triangles", r.inner.triangles.len());
}

#[test]
fn cancellation_stops_the_run() {
    let cancel = AtomicBool::new(true);
    let err = hollow_with_progress(&cube(20.0), &settings(2.0, 0.5), &[], &mut |_| {}, &cancel);
    assert_eq!(err, Err(HollowError::Cancelled));

    let cancel = AtomicBool::new(false);
    let mut reports = Vec::new();
    let err = hollow_with_progress(
        &cube(20.0),
        &settings(2.0, 0.5),
        &[],
        &mut |p| {
            reports.push(p);
            if p > 0.3 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );
    assert_eq!(err, Err(HollowError::Cancelled));
    assert!(reports.windows(2).all(|w| w[0] <= w[1]));
    assert!(*reports.last().unwrap() < 0.5);
}

#[test]
fn progress_reaches_one() {
    let mut last = -1.0;
    hollow_with_progress(
        &cube(20.0),
        &settings(2.0, 1.0),
        &[],
        &mut |p| {
            assert!(p >= last);
            last = p;
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(last, 1.0);
}

#[test]
fn invalid_settings_are_rejected() {
    let bad = HollowSettings {
        wall_thickness_mm: -1.0,
        ..HollowSettings::default()
    };
    assert!(matches!(
        hollow(&cube(20.0), &bad),
        Err(HollowError::InvalidSetting { .. })
    ));
    let r = hollow(&Mesh::default(), &HollowSettings::default());
    assert!(matches!(r, Err(HollowError::InvalidMesh { .. })));
}

#[test]
fn small_pockets_are_dropped() {
    // A 6 mm cube with a 2 mm wall leaves a 2 mm (8 mm³) cavity.
    let small = cube(6.0);
    let mut s = settings(2.0, 0.25);
    s.min_cavity_volume_mm3 = 10.0;
    let r = hollow(&small, &s).unwrap();
    assert!(r.inner.is_empty());
    assert_eq!(r.removed_pockets, 1);
    s.min_cavity_volume_mm3 = 1.0;
    let r = hollow(&small, &s).unwrap();
    assert_eq!(r.cavities, 1);
    assert!(
        (r.cavity_volume_mm3 - 8.0).abs() < 1.5,
        "{}",
        r.cavity_volume_mm3
    );
}

#[test]
fn infill_struts_stay_solid() {
    let model = cube(30.0);
    let plain = hollow(&model, &settings(2.0, 0.5)).unwrap();
    for kind in [
        InfillType::Pillars,
        InfillType::Lattice,
        InfillType::Lattice2x,
    ] {
        let mut s = settings(2.0, 0.5);
        s.infill = Some(InfillSettings {
            kind,
            interval_mm: 5.0,
            density: 0.2,
        });
        let r = hollow(&model, &s).unwrap();
        assert_closed_and_consistent(&r.inner);
        let filled = 1.0 - r.cavity_volume_mm3 / plain.cavity_volume_mm3;
        eprintln!(
            "{kind:?}: strut Ø {:.2} mm, cavity {:.0} mm³, struts fill {:.1} %, {} tris",
            r.infill_strut_diameter_mm.unwrap(),
            r.cavity_volume_mm3,
            100.0 * filled,
            r.inner.triangles.len()
        );
        assert!((0.12..0.28).contains(&filled), "{kind:?} fills {filled}");
        // Cut between horizontal beam layers (beams lie at z = 15 + k·pitch):
        // outer square, cavity hole, and the vertical struts as solid islands.
        let mut both = model.clone();
        both.append(&r.inner);
        let layer = SliceIndex::new(&both).slice(16.25);
        let ccw = layer
            .contours
            .iter()
            .filter(|c| c.signed_area() > 0.0)
            .count();
        let cw = layer
            .contours
            .iter()
            .filter(|c| c.signed_area() < 0.0)
            .count();
        assert!(layer.contours.iter().all(|c| c.closed));
        // Cavity 2..28 mm, pitch 5 centred on the cube → struts at 5, 10, …, 25:
        // 5 × 5. At pitch 2.5 the struts at 2.5 and 27.5 lie 0.135 mm from
        // the wall, less than one grid step: each row fuses with the wall or
        // not depending on where the grid falls, so 9 × 9 to 11 × 11.
        assert_eq!(cw, 1, "{kind:?}");
        let islands = ccw - 1;
        if kind == InfillType::Lattice2x {
            assert!((81..=121).contains(&islands), "{kind:?}: {islands}");
        } else {
            assert_eq!(islands, 25, "{kind:?}");
        }
        // A cut through a horizontal beam layer splits the cavity into cells.
        if kind == InfillType::Lattice {
            let layer = SliceIndex::new(&both).slice(15.05);
            let cells = layer
                .contours
                .iter()
                .filter(|c| c.signed_area() < 0.0)
                .count();
            assert_eq!(cells, 6 * 6);
        }
    }
}

#[test]
fn blockers_stay_solid() {
    let m = cube(20.0);
    let s = settings(2.0, 0.5);
    let open = hollow(&m, &s).unwrap();
    let ball = Blocker {
        center: Vec3::new(10.0, 10.0, 10.0),
        radius_mm: 5.0,
        shape: BlockerShape::Ball,
    };
    let r = hollow_with_progress(&m, &s, &[ball], &mut |_| {}, &AtomicBool::new(false)).unwrap();
    assert_closed_and_consistent(&r.inner);
    let ball_volume = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
    let kept = open.cavity_volume_mm3 - r.cavity_volume_mm3;
    assert!(
        (kept - ball_volume).abs() < 0.08 * ball_volume,
        "kept {kept:.0} mm³, ball {ball_volume:.0} mm³"
    );
    // The ball's surface is a second wall inside the cavity; it is kept,
    // but it is not a cavity of its own (HOLLOW-11).
    assert_eq!(r.cavities, 1);
    assert!(r.inner.triangles.len() > open.inner.triangles.len());
    // A cube and an upright cylinder of the same radius keep their own
    // volumes solid.
    for (shape, volume) in [
        (BlockerShape::Cube, 1000.0),
        (BlockerShape::Cylinder, std::f64::consts::PI * 25.0 * 10.0),
    ] {
        let b = Blocker { shape, ..ball };
        let r = hollow_with_progress(&m, &s, &[b], &mut |_| {}, &AtomicBool::new(false)).unwrap();
        assert_closed_and_consistent(&r.inner);
        let kept = open.cavity_volume_mm3 - r.cavity_volume_mm3;
        assert!(
            (kept - volume).abs() < 0.08 * volume,
            "{shape:?}: kept {kept:.0} mm³, expected {volume:.0} mm³"
        );
    }
}

#[test]
fn drain_hole_is_closed_and_outward() {
    let m = drain_hole(
        Vec3::new(5.0, 5.0, 0.0),
        Vec3::new(0.0, 0.3, 1.0),
        4.0,
        3.0,
        48,
    );
    assert_closed_and_consistent(&m);
    let length = 3.0 + rs_hollow::HOLE_OUTSIDE_MARGIN_MM;
    let n = 48.0;
    let polygon_area = 0.5 * n * 4.0 * (std::f64::consts::TAU / n).sin();
    let v = m.signed_volume();
    assert!((v - polygon_area * length).abs() < 1e-3, "{v}");
    assert!(drain_hole(Vec3::ZERO, Vec3::ZERO, 4.0, 2.0, 16).is_empty());
    assert_eq!(
        drain_hole(Vec3::ZERO, Vec3::Z, 2.0, 2.0, 1).triangles.len(),
        12
    );
}

/// The 200 × 120 × 220 mm worst case named in the requirements, at 0.5 mm.
#[test]
fn large_box_at_half_millimetre() {
    let model = cuboid(Vec3::ZERO, Vec3::new(200.0, 120.0, 220.0));
    let start = Instant::now();
    let r = hollow(&model, &settings(2.5, 0.5)).unwrap();
    let ideal = 195.0 * 115.0 * 215.0;
    eprintln!(
        "large box: grid {:?}, {} tris, cavity {:.0} (ideal {ideal}), {:?}",
        r.grid_size,
        r.inner.triangles.len(),
        r.cavity_volume_mm3,
        start.elapsed()
    );
    assert_closed_and_consistent(&r.inner);
    assert!((r.cavity_volume_mm3 / ideal - 1.0).abs() < 0.001);
}

/// A box whose walls are a whole number of grid steps thick: its inner
/// walls must not land on grid planes, where samples are nudged off zero
/// and the inner surface fills with faces a few nanometres wide.
#[test]
fn flat_walls_make_no_sliver_faces() {
    let settings = HollowSettings::default();
    let h = settings.effective_resolution_mm();
    let r = hollow(&cube(24.0), &settings).unwrap();
    assert_closed_and_consistent(&r.inner);
    let slivers = (0..r.inner.triangles.len())
        .filter(|&t| {
            let [a, b, c] = r.inner.triangle(t);
            (b - a).cross(c - a).length() * 0.5 < 1e-6 * h * h
        })
        .count();
    assert_eq!(slivers, 0, "of {} faces", r.inner.triangles.len());
}
