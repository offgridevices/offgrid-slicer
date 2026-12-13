//! Adversarial probes of hollowing, infill, blockers, drain holes and the
//! suction-cup finder (test campaign, angle "hollow"). Tests that expose a
//! real bug are `#[ignore = "bug: HOLLOW-n"]`; the rest are coverage.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_hollow::{
    Blocker, BlockerShape, HoleReach, HollowSettings, InfillSettings, InfillType, SuctionCup,
    SuctionSettings, detect_suction_cups, drain_hole, hole_reach, hollow, hollow_with_progress,
    vent_path,
};
use rs_mesh::shapes::{extrude, lathe, sphere, torus};
use rs_mesh::{Bvh, Mat4, Mesh, Vec3, cuboid};
use rs_slice::SliceIndex;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn cube(size: f64) -> Mesh {
    cuboid(Vec3::ZERO, v(size, size, size))
}

fn inverted(mut m: Mesh) -> Mesh {
    for t in &mut m.triangles {
        t.swap(1, 2);
    }
    m
}

fn walls(wall: f64) -> HollowSettings {
    HollowSettings {
        wall_thickness_mm: wall,
        ..HollowSettings::default()
    }
}

/// Mesh with its hollow inside appended (as the app slices it).
fn with_inner(outer: &Mesh, inner: &Mesh) -> Mesh {
    let mut m = outer.clone();
    m.append(inner);
    m
}

/// Lit area of one slice (non-zero rule sums signed areas of nested
/// contours correctly for a shell and its inside-out cavity).
fn slice_area(m: &Mesh, z: f64) -> f64 {
    SliceIndex::new(m)
        .slice(z)
        .contours
        .iter()
        .map(|c| c.signed_area())
        .sum()
}

/// Smallest distance from any inner-shell vertex to the outer surface,
/// and whether every inner vertex lies inside the outer solid.
fn inner_clearance(outer: &Mesh, inner: &Mesh) -> (f64, bool) {
    let bvh = Bvh::build(outer);
    let mut hits = Vec::new();
    let mut min = f64::INFINITY;
    let mut all_inside = true;
    for p in &inner.positions {
        let p = v(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        if let Some(c) = bvh.closest_point(p, 1e3) {
            min = min.min(c.distance);
        }
        all_inside &= bvh.contains(p, &mut hits);
    }
    (min, all_inside)
}

// ----- wall thickness --------------------------------------------------------------

/// Across the whole wall range (0.5..10 mm), the side, floor
/// and ceiling walls of a 40 mm cube come out at the setting, and the
/// cavity is (40 − 2w)³.
#[test]
fn wall_thickness_holds_across_the_range() {
    let m = cube(40.0);
    for wall in [0.5, 1.0, 2.5, 5.0, 10.0] {
        let t0 = Instant::now();
        let r = hollow(&m, &walls(wall)).unwrap();
        let b = r.inner.bounds();
        let side = b.min.x;
        let floor = b.min.z;
        let ceiling = 40.0 - b.max.z;
        let expect = (40.0 - 2.0 * wall).powi(3);
        let rel = r.cavity_volume_mm3 / expect - 1.0;
        // Lit area at mid height: 40² − (40 − 2w)².
        let area = slice_area(&with_inner(&m, &r.inner), 20.05);
        let area_expect = 1600.0 - (40.0 - 2.0 * wall).powi(2);
        eprintln!(
            "wall {wall}: res {:.3}, side {side:.3}, floor {floor:.3}, ceiling {ceiling:.3}, \
             cavity {:+.2} %, ring area {area:.1} (expect {area_expect:.1}), {} tris, {:.2} s",
            r.resolution_mm,
            100.0 * rel,
            r.inner.triangles.len(),
            t0.elapsed().as_secs_f64()
        );
        let tol = (0.05 * wall).max(0.1);
        assert!((side - wall).abs() < tol, "wall {wall}: side {side}");
        assert!((floor - wall).abs() < tol, "wall {wall}: floor {floor}");
        assert!(
            (ceiling - wall).abs() < tol,
            "wall {wall}: ceiling {ceiling}"
        );
        assert!(rel.abs() < 0.03, "wall {wall}: cavity off by {rel}");
        assert!(
            (area - area_expect).abs() < 0.06 * area_expect,
            "wall {wall}: ring {area} vs {area_expect}"
        );
    }
}

/// A sphere at the thinnest wall (0.5 mm): the cavity stays a wall's
/// distance inside everywhere and never pierces the surface.
#[test]
fn half_millimetre_wall_on_a_sphere_never_pierces() {
    let s = sphere(10.0, 96);
    let r = hollow(&s, &walls(0.5)).unwrap();
    assert_eq!(r.cavities, 1);
    let (clear, inside) = inner_clearance(&s, &r.inner);
    eprintln!(
        "sphere wall 0.5: clearance {clear:.3} mm, inside {inside}, cavity {:.0} mm³",
        r.cavity_volume_mm3
    );
    assert!(inside, "cavity reaches outside the sphere");
    assert!(clear > 0.4, "wall only {clear} mm somewhere");
}

/// Exactly twice the wall: no room for a cavity. Just over twice (with a
/// pocket over the minimum): a cavity. Wall 10 mm on a 20 mm cube: none.
#[test]
fn models_near_twice_the_wall() {
    let r = hollow(&cube(20.0), &walls(10.0)).unwrap();
    assert!(r.inner.is_empty() && r.cavities == 0);
    // 26 mm at 10 mm walls: a 6 mm cube pocket (216 mm³ > 10 mm³).
    let r = hollow(&cube(26.0), &walls(10.0)).unwrap();
    eprintln!(
        "26 mm cube, wall 10: {} cavities, {:.0} mm³",
        r.cavities, r.cavity_volume_mm3
    );
    assert_eq!(r.cavities, 1);
    assert!(
        (r.cavity_volume_mm3 - 216.0).abs() < 60.0,
        "{}",
        r.cavity_volume_mm3
    );
    // 22 mm at 10 mm walls: 8 mm³ pocket, under the 10 mm³ minimum: dropped.
    let r = hollow(&cube(22.0), &walls(10.0)).unwrap();
    assert_eq!(r.cavities, 0, "{r:?}");
    assert_eq!(r.removed_pockets, 1);
}

/// Thin features (a 1 mm fin and a 2 mm pin on a block) stay solid: the
/// cavity keeps a full wall away from every surface and does not reach
/// into them.
#[test]
fn thin_fin_and_pin_stay_solid() {
    let mut m = cuboid(Vec3::ZERO, v(30.0, 30.0, 20.0));
    m.append(&cuboid(v(14.5, 0.0, 19.0), v(15.5, 30.0, 35.0))); // fin
    m.append(&cuboid(v(3.0, 3.0, 19.0), v(5.0, 5.0, 40.0))); // pin
    let r = hollow(&m, &walls(2.0)).unwrap();
    let (clear, inside) = inner_clearance(&m, &r.inner);
    let b = r.inner.bounds();
    eprintln!(
        "fin+pin: clearance {clear:.3}, inside {inside}, cavity top {:.2}",
        b.max.z
    );
    assert!(inside);
    assert!(clear > 1.8, "clearance {clear}");
    assert!(b.max.z < 18.2, "cavity climbs into the fin: {}", b.max.z);
    assert_eq!(r.cavities, 1);
}

/// Several separate shells in one mesh each get their own cavity.
#[test]
fn separate_shells_each_get_a_cavity() {
    let mut m = cube(20.0);
    m.append(&cuboid(v(30.0, 0.0, 0.0), v(50.0, 20.0, 20.0)));
    m.append(&cuboid(v(60.0, 0.0, 0.0), v(70.0, 10.0, 10.0)));
    // A fourth, too thin to hollow.
    m.append(&cuboid(v(80.0, 0.0, 0.0), v(83.0, 20.0, 20.0)));
    let r = hollow(&m, &walls(2.0)).unwrap();
    eprintln!(
        "4 shells: {} cavities, {:.0} mm³",
        r.cavities, r.cavity_volume_mm3
    );
    assert_eq!(r.cavities, 3);
    let expect = 2.0 * 16f64.powi(3) + 6f64.powi(3);
    assert!((r.cavity_volume_mm3 - expect).abs() < 0.05 * expect);
}

/// Two overlapping shells (an un-unioned model: a cube through a cube):
/// one cavity whose wall is measured from the outside surface, not from
/// the buried faces where the shells cross. Today the buried faces count
/// as surface, so a solid slab a wall thick on each side of every buried
/// face is left inside (the two cavities stay apart, each pocket smaller
/// than the union's).
#[test]
fn overlapping_shells_hollow_as_one_solid() {
    let mut m = cuboid(Vec3::ZERO, v(30.0, 30.0, 30.0));
    m.append(&cuboid(v(15.0, 0.0, 0.0), v(45.0, 30.0, 30.0)));
    let union = cuboid(Vec3::ZERO, v(45.0, 30.0, 30.0));
    let r = hollow(&m, &walls(2.0)).unwrap();
    let u = hollow(&union, &walls(2.0)).unwrap();
    eprintln!(
        "overlapping: {} cavities, {:.0} mm³; union {:.0} mm³",
        r.cavities, r.cavity_volume_mm3, u.cavity_volume_mm3
    );
    assert_eq!(r.cavities, 1);
    assert!((r.cavity_volume_mm3 / u.cavity_volume_mm3 - 1.0).abs() < 0.03);
}

/// A model that is already hollow (a closed box with 3 mm walls and a
/// cavity in its file): hollowing it with a 1 mm wall carves a second,
/// sheet-thin sealed pocket inside the existing 3 mm wall (1 mm thick).
/// Nothing can drain such a sheet, and every drain hole must cross it.
/// Pockets thinner than a minimum side are dropped.
#[test]
fn an_already_hollow_model_gets_no_sheet_pocket() {
    let mut m = cube(30.0);
    m.append(&inverted(cuboid(v(3.0, 3.0, 3.0), v(27.0, 27.0, 27.0))));
    let r = hollow(&m, &walls(1.0)).unwrap();
    eprintln!(
        "already hollow (3 mm walls), wall 1: {} cavities, {:.0} mm³",
        r.cavities, r.cavity_volume_mm3
    );
    assert_eq!(
        r.cavities, 0,
        "a sealed sheet pocket in the wall: {:.0} mm³",
        r.cavity_volume_mm3
    );
}

/// Same model at a wall over half its existing wall: left alone.
#[test]
fn an_already_hollow_model_with_thin_walls_is_left_alone() {
    let mut m = cube(30.0);
    m.append(&inverted(cuboid(v(2.0, 2.0, 2.0), v(28.0, 28.0, 28.0))));
    let r = hollow(&m, &walls(2.0)).unwrap();
    assert_eq!(r.cavities, 0);
}

// ----- infill -----------------------------------------------------------------------

/// The infill fills about its density of the cavity at the low end of the
/// spacing range (1 mm, the minimum) as it does at 5 mm. At 1 mm the
/// struts (0.1 to 0.5 mm) are thinner than the default grid step (0.5 mm)
/// and are lost or broken: 20 % density fills 1 to 3 %.
///
/// Fixed by the issue's second expected outcome: where the struts are too
/// thin for the grid, the result says so (`infill_too_thin`) and the app
/// shows the strut size with a warning. Elsewhere the density must hold.
#[test]
fn infill_density_holds_at_the_spacing_limits() {
    let m = cube(30.0);
    let plain = hollow(&m, &walls(2.0)).unwrap();
    let mut bad = Vec::new();
    for kind in [
        InfillType::Pillars,
        InfillType::Lattice,
        InfillType::Lattice2x,
    ] {
        for interval in [1.0, 5.0] {
            for density in [0.05, 0.2] {
                let s = HollowSettings {
                    infill: Some(InfillSettings {
                        kind,
                        interval_mm: interval,
                        density,
                    }),
                    ..walls(2.0)
                };
                let t0 = Instant::now();
                let r = hollow(&m, &s).unwrap();
                let filled = 1.0 - r.cavity_volume_mm3 / plain.cavity_volume_mm3;
                eprintln!(
                    "{kind:?} every {interval} mm at {:.0} %: strut Ø {:.2}, fills {:.1} %, \
                     {} cavities, {} tris, {:.2} s",
                    density * 100.0,
                    r.infill_strut_diameter_mm.unwrap(),
                    filled * 100.0,
                    r.cavities,
                    r.inner.triangles.len(),
                    t0.elapsed().as_secs_f64()
                );
                // Within half the target either way.
                let target = density;
                if !r.infill_too_thin && !(filled > 0.5 * target && filled < 1.5 * target + 0.02) {
                    bad.push(format!(
                        "{kind:?} {interval} mm {density}: fills {filled:.3}"
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Struts at 20 mm spacing in a 30 mm cube: with a cavity 26 mm wide and
/// struts centred on the model, one column runs up the middle.
#[test]
fn wide_strut_spacing_still_leaves_struts() {
    let m = cube(30.0);
    let s = HollowSettings {
        infill: Some(InfillSettings {
            kind: InfillType::Pillars,
            interval_mm: 20.0,
            density: 0.2,
        }),
        ..walls(2.0)
    };
    let r = hollow(&m, &s).unwrap();
    let layer = SliceIndex::new(&with_inner(&m, &r.inner)).slice(15.05);
    let islands = layer
        .contours
        .iter()
        .filter(|c| c.signed_area() > 0.0)
        .count()
        - 1;
    eprintln!("pillars every 20 mm: {islands} island(s)");
    assert!(islands >= 1);
}

// ----- blockers ---------------------------------------------------------------------

/// A blocker straddling the surface (under a peg) keeps a solid plug from
/// the surface inwards; one larger than the model keeps it all solid.
#[test]
fn blockers_at_the_surface_and_larger_than_the_model() {
    let m = cube(30.0);
    let s = walls(2.0);
    let none = AtomicBool::new(false);
    let at_top = Blocker {
        center: v(15.0, 15.0, 30.0),
        radius_mm: 6.0,
        shape: BlockerShape::Cylinder,
    };
    let r = hollow_with_progress(&m, &s, &[at_top], &mut |_| {}, &none).unwrap();
    // Straight below the blocker the ceiling is 6 mm thick, not 2.
    let bvh = Bvh::build(&with_inner(&m, &r.inner));
    let mut hits = Vec::new();
    // Off the cube's face diagonals, so each surface is hit once.
    bvh.ray_hits(v(15.3, 14.1, 31.0), -Vec3::Z, 100.0, &mut hits);
    let solid_below_top = hits.get(1).map(|h| h.t - hits[0].t);
    eprintln!("top blocker: solid under the top {solid_below_top:?} mm");
    assert!(
        solid_below_top.is_some_and(|d| d > 5.5),
        "{solid_below_top:?}"
    );
    let all = Blocker {
        center: v(15.0, 15.0, 15.0),
        radius_mm: 40.0,
        shape: BlockerShape::Cube,
    };
    let r = hollow_with_progress(&m, &s, &[all], &mut |_| {}, &none).unwrap();
    assert!(r.inner.is_empty());
}

/// A blocker floating in the middle of the cavity leaves a solid ball
/// hanging in it, counted as a second "cavity" in the summary.
#[test]
fn a_floating_blocker_is_not_counted_as_a_cavity() {
    let m = cube(30.0);
    let ball = Blocker {
        center: v(15.0, 15.0, 15.0),
        radius_mm: 4.0,
        shape: BlockerShape::Ball,
    };
    let r = hollow_with_progress(
        &m,
        &walls(2.0),
        &[ball],
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(r.cavities, 1, "the summary says {} cavities", r.cavities);
}

// ----- drain holes ------------------------------------------------------------------

/// Hollowed 30 mm box, 2 mm walls; triangles of the cavity start at the
/// returned index.
fn hollow_box() -> (Mesh, u32) {
    let m = cube(30.0);
    let r = hollow(&m, &walls(2.0)).unwrap();
    let from = m.triangles.len() as u32;
    (with_inner(&m, &r.inner), from)
}

/// Holes through every face (up-facing top, down-facing floor, the sides)
/// at wall + 1 mm open the cavity; 1 mm short of the wall does not.
#[test]
fn holes_through_each_face_open_the_cavity() {
    let (solid, from) = hollow_box();
    let bvh = Bvh::build(&solid);
    let faces = [
        (v(15.0, 15.0, 30.0), -Vec3::Z),
        (v(15.0, 15.0, 0.0), Vec3::Z),
        (v(0.0, 15.0, 15.0), Vec3::X),
        (v(30.0, 15.0, 15.0), -Vec3::X),
        (v(15.0, 0.0, 15.0), Vec3::Y),
        (v(15.0, 30.0, 15.0), -Vec3::Y),
    ];
    for (p, inward) in faces {
        let open = drain_hole(p, inward, 3.0, 3.0, 32);
        assert_eq!(
            hole_reach(&bvh, from, &open),
            Some(HoleReach::Opens),
            "{p:?}"
        );
        let short = drain_hole(p, inward, 3.0, 1.0, 32);
        assert!(
            matches!(hole_reach(&bvh, from, &short), Some(HoleReach::Short { short_mm }) if (short_mm - 1.0).abs() < 0.15),
            "{p:?}: {:?}",
            hole_reach(&bvh, from, &short)
        );
    }
}

/// The smallest and largest holes (0.5 and 100 mm wide, 0.2 and 40 mm
/// deep) build closed cylinders.
#[test]
fn holes_at_their_size_limits_are_closed() {
    for (d, depth) in [(0.5, 0.2), (100.0, 40.0), (0.5, 40.0), (100.0, 0.2)] {
        let h = drain_hole(v(0.0, 0.0, 0.0), Vec3::Z, d, depth, 32);
        let r = rs_mesh::repair::analyze(&h);
        assert!(r.is_clean(), "{d} × {depth}: {r:?}");
        let a = rs_hollow::hole_axis(&h).unwrap();
        assert!((a.radius - d / 2.0).abs() < 1e-3 * d);
    }
}

/// A wide hole whose axis lands in the wall right next to the cavity, but
/// whose cylinder clearly cuts into it, does open the cavity; the finder
/// judges by the axis alone and says it points away from the hollow.
#[test]
fn a_wide_hole_beside_the_cavity_is_judged_by_its_whole_width() {
    let (solid, from) = hollow_box();
    let bvh = Bvh::build(&solid);
    // 8 mm wide hole, axis 1 mm in from the side, 3 mm deep: it overlaps
    // the cavity (x ≥ 2) by 3 mm across, 1 mm deep.
    let hole = drain_hole(v(1.0, 15.0, 30.0), -Vec3::Z, 8.0, 3.0, 32);
    let reach = hole_reach(&bvh, from, &hole);
    eprintln!("wide hole beside the cavity: {reach:?}");
    assert_eq!(reach, Some(HoleReach::Opens));
}

/// A hole near the edge of the top face whose axis just meets the cavity
/// opens it.
#[test]
fn a_hole_near_an_edge_whose_axis_meets_the_cavity_opens_it() {
    let (solid, from) = hollow_box();
    let bvh = Bvh::build(&solid);
    let hole = drain_hole(v(2.5, 15.0, 30.0), -Vec3::Z, 3.0, 3.0, 32);
    assert_eq!(hole_reach(&bvh, from, &hole), Some(HoleReach::Opens));
}

/// On a hollowed sphere, holes square to the surface at many latitudes,
/// wall + 1 deep, all open the cavity.
#[test]
fn holes_on_a_curved_surface_open_the_cavity() {
    let s = sphere(15.0, 64);
    let r = hollow(&s, &walls(2.0)).unwrap();
    let from = s.triangles.len() as u32;
    let bvh = Bvh::build(&with_inner(&s, &r.inner));
    let c = v(0.0, 0.0, 15.0);
    let mut bad = Vec::new();
    for lat in [-80.0f64, -45.0, -10.0, 0.0, 30.0, 60.0, 89.0] {
        for lon in [0.0f64, 100.0, 200.0] {
            let (la, lo) = (lat.to_radians(), lon.to_radians());
            let dir = v(la.cos() * lo.cos(), la.cos() * lo.sin(), la.sin());
            let Some(hit) = bvh.ray_cast(c + dir * 30.0, -dir, 100.0) else {
                bad.push(format!("{lat}/{lon}: no surface"));
                continue;
            };
            let n = s.face_normal(hit.triangle as usize);
            let hole = drain_hole(hit.point, -n, 2.0, 3.0, 32);
            let reach = hole_reach(&bvh, from, &hole);
            if reach != Some(HoleReach::Opens) {
                bad.push(format!("{lat}/{lon}: {reach:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Many holes (200) through the floor of a big hollowed box: the suction
/// check stays quick and finds no cup.
#[test]
fn many_holes_through_the_floor() {
    let m = cuboid(v(0.0, 0.0, 5.0), v(80.0, 80.0, 45.0));
    let r = hollow(&m, &walls(2.0)).unwrap();
    let solid = with_inner(&m, &r.inner);
    let holes: Vec<Mesh> = (0..200)
        .map(|k| {
            let (i, j) = (k % 20, k / 20);
            drain_hole(
                v(4.0 + 3.6 * f64::from(i), 10.0 + 6.0 * f64::from(j), 5.0),
                Vec3::Z,
                1.5,
                3.0,
                32,
            )
        })
        .collect();
    let refs: Vec<&Mesh> = holes.iter().collect();
    let t0 = Instant::now();
    let cups = detect_suction_cups(&[&solid], &refs, &SuctionSettings::default()).unwrap();
    let dt = t0.elapsed().as_secs_f64();
    eprintln!("200 holes: {} cups in {dt:.2} s", cups.len());
    assert!(cups.is_empty(), "{cups:?}");
    let bvh = Bvh::build(&solid);
    let from = m.triangles.len() as u32;
    let t0 = Instant::now();
    assert!(
        holes
            .iter()
            .all(|h| hole_reach(&bvh, from, h) == Some(HoleReach::Opens))
    );
    eprintln!("200 hole checks in {:.3} s", t0.elapsed().as_secs_f64());
}

// ----- suction cups -----------------------------------------------------------------

fn cups(m: &Mesh) -> Vec<SuctionCup> {
    detect_suction_cups(&[m], &[], &SuctionSettings::default()).unwrap()
}

fn lifted(m: &Mesh, dz: f64) -> Mesh {
    m.transformed(&Mat4::translation(v(0.0, 0.0, dz)))
}

fn square(c: f64, half: f64) -> Vec<[f64; 2]> {
    vec![
        [c - half, c - half],
        [c + half, c - half],
        [c + half, c + half],
        [c - half, c + half],
    ]
}

/// An open square tube (20 mm, 2 mm wall): standing on the plate its
/// inside is closed by the plate below and the film above (a real cup);
/// raised on supports, or lying on its side, it is open: no cup.
#[test]
fn open_tubes_raise_no_false_alarm() {
    let tube = extrude(&[square(10.0, 10.0), square(10.0, 8.0)], 30.0);
    let on_plate = cups(&tube);
    assert_eq!(on_plate.len(), 1, "{on_plate:?}");
    // Open at the top when the print ends: a cup, not a closed pocket.
    assert!(!on_plate[0].enclosed, "{on_plate:?}");
    assert!(cups(&lifted(&tube, 5.0)).is_empty());
    let lying = tube
        .transformed(&Mat4::rotation(Vec3::X, std::f64::consts::FRAC_PI_2))
        .transformed(&Mat4::translation(v(0.0, 0.0, 10.0)));
    let b = lying.bounds();
    eprintln!("lying tube bounds {b:?}");
    assert!(cups(&lifted(&lying, -b.min.z + 3.0)).is_empty());
    // Tilted 45° and raised: the lower opening lets air in.
    let tilted = tube.transformed(&Mat4::rotation(Vec3::X, std::f64::consts::FRAC_PI_4));
    let b = tilted.bounds();
    let found = cups(&lifted(&tilted, -b.min.z + 3.0));
    eprintln!("tilted tube: {found:?}");
    assert!(found.is_empty());
}

/// A bowl (turned shell) opening upwards is a cup; opening downwards and
/// raised it is not; opening downwards on the plate it is closed.
#[test]
fn bowls_up_and_down() {
    // Solid bowl: outside r 15 → inside r 13, floor 2 mm.
    let mut bowl = lathe(&[(0.0, 10.0), (15.0, 15.0)], 64, 0.0);
    // The inside's top cap lies on the outside's and cancels it: open rim.
    bowl.append(&inverted(lathe(&[(2.0, 8.0), (15.0, 13.0)], 64, 0.0)));
    let up = cups(&bowl);
    eprintln!("bowl up: {up:?}");
    assert_eq!(up.len(), 1);
    assert!(!up[0].enclosed);
    let mut down = bowl.clone();
    down.mirror(v(0.0, 0.0, 7.5), Vec3::Z);
    let b = down.bounds();
    let down = lifted(&down, -b.min.z);
    let on_plate = cups(&down);
    assert_eq!(on_plate.len(), 1, "{on_plate:?}");
    assert!(on_plate[0].enclosed);
    assert!(cups(&lifted(&down, 4.0)).is_empty());
}

/// A torus lying on the plate: its middle is closed by the plate (a cup);
/// raised, nothing.
#[test]
fn torus_on_and_off_the_plate() {
    let t = torus(15.0, 4.0, 64);
    let on = cups(&t);
    eprintln!("torus on plate: {on:?}");
    assert_eq!(on.len(), 1);
    assert!(cups(&lifted(&t, 5.0)).is_empty());
    // Stood on its edge: no cup either way.
    let edge = t.transformed(&Mat4::rotation(Vec3::X, std::f64::consts::FRAC_PI_2));
    let b = edge.bounds();
    assert!(cups(&lifted(&edge, -b.min.z + 3.0)).is_empty());
}

/// A cup with walls thinner than the analysis grid (0.3 mm at 0.4 mm)
/// is still found.
#[test]
fn a_thin_walled_cup_is_still_found() {
    let mut m = cuboid(Vec3::ZERO, v(20.0, 20.0, 1.0));
    m.append(&extrude(&[square(10.0, 10.0), square(10.0, 9.7)], 12.0));
    let found = cups(&m);
    eprintln!("thin-walled cup: {found:?}");
    assert_eq!(found.len(), 1);
}

/// A cup turned 45° and raised (a common support orientation): found;
/// its vent path leads out and a hole there removes it.
#[test]
fn a_tilted_raised_cup_is_found_and_vented() {
    let mut c = cuboid(Vec3::ZERO, v(20.0, 20.0, 2.0));
    c.append(&extrude(&[square(10.0, 10.0), square(10.0, 8.0)], 12.0));
    let t = c.transformed(&Mat4::rotation(Vec3::X, 0.6));
    let b = t.bounds();
    let m = lifted(&t, -b.min.z + 5.0);
    let found = cups(&m);
    eprintln!(
        "tilted cup: {} cup(s), {:?}",
        found.len(),
        found.first().map(|c| c.volume_mm3)
    );
    assert_eq!(found.len(), 1);
    let p = vent_path(&Bvh::build(&m), &found[0], 0.0).expect("a way out");
    let hole = drain_hole(p.outside, p.inward, 2.0, p.depth_mm, 16);
    let after = detect_suction_cups(&[&m], &[&hole], &SuctionSettings::default()).unwrap();
    assert!(after.is_empty(), "{after:?}");
}

/// A hollowed box sitting on the plate with a hole through its floor:
/// the plate closes the hole, so the cavity stays sealed (correct), but
/// the hole finder calls the hole fine (it opens the cavity).
#[test]
fn a_floor_hole_on_the_plate_is_sealed_by_it() {
    let m = cube(30.0);
    let r = hollow(&m, &walls(2.0)).unwrap();
    let solid = with_inner(&m, &r.inner);
    let hole = drain_hole(v(15.0, 15.0, 0.0), Vec3::Z, 3.0, 3.0, 32);
    let found = detect_suction_cups(&[&solid], &[&hole], &SuctionSettings::default()).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].enclosed);
    let reach = hole_reach(&Bvh::build(&solid), m.triangles.len() as u32, &hole);
    assert_eq!(reach, Some(HoleReach::Opens));
    // Raised 5 mm, the same hole vents it.
    let up = lifted(&solid, 5.0);
    let hole = lifted(&hole, 5.0);
    assert!(
        detect_suction_cups(&[&up], &[&hole], &SuctionSettings::default())
            .unwrap()
            .is_empty()
    );
}

/// Many small separate parts (400 cups, 5 mm each): found, in bounded
/// time.
#[test]
fn many_small_cups() {
    let mut m = Mesh::default();
    for k in 0..400 {
        let (i, j) = (f64::from(k % 20), f64::from(k / 20));
        let o = v(i * 7.0, j * 7.0, 0.0);
        let mut c = cuboid(o, o + v(5.0, 5.0, 1.0));
        c.append(
            &extrude(&[square(2.5, 2.5), square(2.5, 1.7)], 4.0).transformed(&Mat4::translation(o)),
        );
        m.append(&c);
    }
    let t0 = Instant::now();
    let found = cups(&m);
    eprintln!(
        "400 small cups: {} found in {:.2} s",
        found.len(),
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(found.len(), 400);
}

/// A hollow box whose only hole is high in a side wall: sealed from the
/// floor up to the hole (a suction cup, not closed), not a closed pocket.
#[test]
fn a_side_hole_high_up_vents_only_from_there() {
    let m = cuboid(v(0.0, 0.0, 5.0), v(30.0, 30.0, 35.0));
    let r = hollow(&m, &walls(2.0)).unwrap();
    let solid = with_inner(&m, &r.inner);
    let hole = drain_hole(v(0.0, 15.0, 28.0), Vec3::X, 3.0, 3.0, 32);
    let found = detect_suction_cups(&[&solid], &[&hole], &SuctionSettings::default()).unwrap();
    eprintln!("side hole: {found:?}");
    assert_eq!(found.len(), 1);
    assert!(!found[0].enclosed);
    assert!((found[0].z_max - 26.5).abs() < 0.9, "{}", found[0].z_max);
}

// ----- slicing -----------------------------------------------------------------------

/// A hollowed box with a floor hole slices into: a ring of the wall's
/// width at mid height, a solid floor with a round opening, and no
/// open contours.
#[test]
fn slices_show_the_wall_and_the_open_hole() {
    let m = cube(30.0);
    let r = hollow(&m, &walls(2.0)).unwrap();
    let solid = with_inner(&m, &r.inner);
    let mid = SliceIndex::new(&solid).slice(15.05);
    assert!(mid.health.is_clean(), "{:?}", mid.health);
    let area: f64 = mid.contours.iter().map(|c| c.signed_area()).sum();
    assert!((area - (900.0 - 676.0)).abs() < 3.0, "{area}");
    // The hole is cut by the slicer (painted over the body), not by the
    // mesh: the solid floor at z = 1 is 900 mm² and the hole 7.07 mm².
    let floor = slice_area(&solid, 1.05);
    assert!((floor - 900.0).abs() < 0.5, "{floor}");
}

// ----- real models -------------------------------------------------------------------

/// Hollow a real model at the app's default wall, lifted 5 mm, and check
/// the cavity keeps its wall and the closed cavity is found; times both.
fn real_model(path: &std::path::Path) {
    if !path.exists() {
        eprintln!("SKIP: {} not present", path.display());
        return;
    }
    let mut m = rs_mesh::load_model(path).unwrap().remove(0).mesh;
    let z = m.bounds().min.z;
    m.transform(&Mat4::translation(v(0.0, 0.0, 5.0 - z)));
    let t0 = Instant::now();
    let r = hollow(&m, &walls(2.0)).unwrap();
    let hollow_s = t0.elapsed().as_secs_f64();
    let (clear, inside) = inner_clearance(&m, &r.inner);
    let t0 = Instant::now();
    let found = cups(&with_inner(&m, &r.inner));
    eprintln!(
        "{}: {} tris, size {:?}, hollow {hollow_s:.2} s at {} mm grid, {} cavities ({} dropped), \
         {:.0} mm³, clearance {clear:.3} mm, inside {inside}; suction {:.2} s, {} cup(s), {} closed",
        path.file_name().unwrap().to_string_lossy(),
        m.triangles.len(),
        m.bounds().size(),
        r.resolution_mm,
        r.cavities,
        r.removed_pockets,
        r.cavity_volume_mm3,
        t0.elapsed().as_secs_f64(),
        found.len(),
        found.iter().filter(|c| c.enclosed).count()
    );
    if r.cavities > 0 {
        assert!(clear > 1.7, "wall only {clear} mm somewhere");
        assert!(found.iter().any(|c| c.enclosed));
    }
}

/// The user's private model, given by `RS_RACK_STL`.
#[test]
#[ignore = "private model: set RS_RACK_STL"]
fn private_rack_model_hollows_and_seals() {
    match std::env::var_os("RS_RACK_STL") {
        Some(p) => real_model(std::path::Path::new(&p)),
        None => eprintln!("SKIP: RS_RACK_STL not set"),
    }
}
