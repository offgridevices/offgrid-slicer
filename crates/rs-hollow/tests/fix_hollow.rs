//! Fixes for the hollow test campaign (HOLLOW-n), engine side.

use rs_hollow::{
    AutoHoles, HollowSettings, InfillSettings, InfillType, SuctionSettings, UnlitInside,
    depth_to_hollow, detect_suction_cups, drain_hole, hollow, plan_drain_holes, vent_path,
};
use rs_mesh::{Bvh, Mesh, Vec3, cuboid};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn unlit() -> SuctionSettings {
    SuctionSettings {
        unlit_inside: Some(UnlitInside {
            wall_mm: 1.5,
            skin_mm: 1.0,
        }),
        ..SuctionSettings::default()
    }
}

/// HOLLOW-14: a solid block sliced with its inside unlit is a closed
/// pocket; a drain hole along the vent path opens it.
#[test]
fn an_unlit_inside_is_a_closed_pocket_until_drained() {
    let m = cuboid(v(0.0, 0.0, 5.0), v(30.0, 30.0, 35.0));
    assert!(
        detect_suction_cups(&[&m], &[], &SuctionSettings::default())
            .unwrap()
            .is_empty()
    );
    let cups = detect_suction_cups(&[&m], &[], &unlit()).unwrap();
    assert_eq!(cups.len(), 1, "{cups:?}");
    assert!(cups[0].enclosed);
    // About the unlit inside: 27 × 27 across, from 1 mm over the bottom.
    assert!(
        (cups[0].max_area_mm2 - 27.0 * 27.0).abs() < 60.0,
        "{cups:?}"
    );
    assert!((cups[0].z_min - 6.0).abs() < 0.5, "{cups:?}");
    let p = vent_path(&Bvh::build(&m), &cups[0], 0.0).expect("a way out");
    assert!(p.inward.z > 0.99, "through the bottom: {p:?}");
    assert!((p.outside.z - 5.0).abs() < 1e-6);
    let hole = drain_hole(p.outside, p.inward, 2.0, p.depth_mm, 16);
    let after = detect_suction_cups(&[&m], &[&hole], &unlit()).unwrap();
    assert!(after.is_empty(), "{after:?}");
    // A part too thin for an unlit inside has none.
    let thin = cuboid(v(0.0, 0.0, 5.0), v(30.0, 2.5, 35.0));
    assert!(
        detect_suction_cups(&[&thin], &[], &unlit())
            .unwrap()
            .is_empty()
    );
}

/// HOLLOW-2: the depth a hole needs is the wall the model has along it.
#[test]
fn depth_to_hollow_is_the_wall_along_the_hole() {
    let outer = cuboid(Vec3::ZERO, v(30.0, 30.0, 30.0));
    let s = HollowSettings {
        wall_thickness_mm: 4.0,
        ..HollowSettings::default()
    };
    let r = hollow(&outer, &s).unwrap();
    let mut solid = outer.clone();
    let from = solid.triangles.len() as u32;
    solid.append(&r.inner);
    let bvh = Bvh::build(&solid);
    let d = depth_to_hollow(&bvh, from, v(30.0, 15.0, 15.0), -Vec3::X, 3.0, 32).unwrap();
    assert!((d - 4.0).abs() < 0.1, "{d}");
    // Pointing out of the model: never.
    assert_eq!(
        depth_to_hollow(&bvh, from, v(30.0, 15.0, 15.0), Vec3::X, 3.0, 32),
        None
    );
}

/// HOLLOW-5, HOLLOW-20 on a hollowed sphere raised on supports: every
/// automatic hole opens the cavity.
#[test]
fn automatic_holes_open_a_raised_sphere() {
    let s = rs_mesh::shapes::sphere(15.0, 64);
    let b = s.bounds();
    let m = s.transformed(&rs_mesh::Mat4::translation(v(0.0, 0.0, 5.0 - b.min.z)));
    let r = hollow(&m, &HollowSettings::default()).unwrap();
    let plan = plan_drain_holes(
        &m,
        &r.inner,
        &AutoHoles {
            per_pocket: 3,
            spacing_mm: 5.0,
            diameter_mm: 2.0,
            sides: 32,
            past_wall_mm: 1.0,
            plate_z: 0.0,
        },
    );
    assert!(!plan.holes.is_empty());
    let mut solid = m.clone();
    let from = solid.triangles.len() as u32;
    solid.append(&r.inner);
    let bvh = Bvh::build(&solid);
    let holes: Vec<Mesh> = plan
        .holes
        .iter()
        .map(|h| drain_hole(h.entry, h.inward, 2.0, h.depth_mm, 32))
        .collect();
    for hole in &holes {
        assert_eq!(
            rs_hollow::hole_reach(&bvh, from, hole),
            Some(rs_hollow::HoleReach::Opens)
        );
    }
    let refs: Vec<&Mesh> = holes.iter().collect();
    let cups = detect_suction_cups(&[&solid], &refs, &SuctionSettings::default()).unwrap();
    assert!(cups.is_empty(), "{cups:?}");
}

/// HOLLOW-10: struts thinner than two grid steps are reported.
#[test]
fn too_thin_struts_are_reported() {
    let m = cuboid(Vec3::ZERO, v(30.0, 30.0, 30.0));
    let with = |interval_mm, density| HollowSettings {
        infill: Some(InfillSettings {
            kind: InfillType::Lattice,
            interval_mm,
            density,
        }),
        ..HollowSettings::default()
    };
    assert!(hollow(&m, &with(1.0, 0.05)).unwrap().infill_too_thin);
    assert!(!hollow(&m, &with(5.0, 0.2)).unwrap().infill_too_thin);
}
