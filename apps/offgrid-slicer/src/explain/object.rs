//! The object cards: where a model stands, how it is turned and scaled,
//! and how copies are packed on the plate by the app's own arranger
//! (`rs_orient::arrange`, with the options the app gives it).

use std::sync::Arc;

use rs_mesh::{Mat4, Mesh, Vec3};
use rs_orient::arrange::{ArrangeItem, ArrangeOptions, arrange};

use super::{Look, Scene, look, slab};

/// An L-shaped bracket on the plate, its foot along X: turned or scaled,
/// it shows which way.
fn bracket() -> Mesh {
    let mut m = slab([-7.0, -3.0, 0.0], [7.0, 3.0, 3.0]);
    m.append(&slab([-7.0, -3.0, 3.0], [-4.0, 3.0, 11.0]));
    m
}

/// A scene of `models` and the plate's edge `plate` mm across.
fn on_plate(models: Mesh, marks: Mesh, plate: [f64; 2], distance: f64) -> Scene {
    let [w, d] = [plate[0] / 2.0, plate[1] / 2.0];
    let t = 0.4;
    let mut edge = slab([-w, -d, 0.0], [w, -d + t, 0.2]);
    edge.append(&slab([-w, d - t, 0.0], [w, d, 0.2]));
    edge.append(&slab([-w, -d, 0.0], [-w + t, d, 0.2]));
    edge.append(&slab([w - t, -d, 0.0], [w, d, 0.2]));
    Scene {
        parts: vec![
            (Arc::new(edge), Look::Support),
            (Arc::new(marks), Look::Mark),
            (Arc::new(models), Look::Model),
        ],
        camera: look(Vec3::new(0.0, 0.0, 2.0), distance, 200.0, 48.0),
        overhangs: None,
    }
}

/// The bracket `x` mm across the plate from its middle, a line marking
/// how far.
pub(super) fn position(x: f64) -> Scene {
    let mut m = bracket();
    m.transform(&Mat4::translation(Vec3::new(x, 0.0, 0.0)));
    let marks = if x.abs() > 0.1 {
        slab([x.min(0.0), -0.4, 0.0], [x.max(0.0), 0.4, 0.3])
    } else {
        Mesh::default()
    };
    on_plate(m, marks, [60.0, 40.0], 70.0)
}

/// The bracket turned `deg` degrees about Z.
pub(super) fn rotation(deg: f64) -> Scene {
    let mut m = bracket();
    m.transform(&Mat4::rotation(Vec3::Z, deg.to_radians()));
    on_plate(m, Mesh::default(), [40.0, 40.0], 55.0)
}

/// The bracket scaled by `s` along each axis, from its foot's middle.
pub(super) fn scaled(s: [f64; 3]) -> Scene {
    let mut m = bracket();
    m.transform(&Mat4::scale(Vec3::new(s[0], s[1], s[2])));
    on_plate(m, Mesh::default(), [40.0, 40.0], 60.0)
}

/// `n` brackets packed on a 40 × 40 mm plate by the arranger, `spacing`
/// mm apart, turned to fit or not; how many found room.
pub(super) fn packed(n: usize, spacing: f64, turn: bool) -> (Scene, usize) {
    packed_on([40.0, 40.0], n, spacing, turn)
}

fn packed_on(plate: [f64; 2], n: usize, spacing: f64, turn: bool) -> (Scene, usize) {
    let one = bracket();
    let items: Vec<ArrangeItem> = (0..n)
        .map(|_| ArrangeItem::from_meshes(&[(&one, &Mat4::IDENTITY)]))
        .collect();
    let opts = ArrangeOptions {
        spacing_mm: spacing,
        rotations: if turn { 4 } else { 1 },
        ..Default::default()
    };
    let result = arrange(&items, plate, &opts);
    let mut models = Mesh::default();
    let mut placed = 0;
    for p in result.placements.iter().flatten() {
        let mut m = one.clone();
        let t = Mat4::translation(Vec3::new(p.translation[0], p.translation[1], 0.0));
        m.transform(&(t * Mat4::rotation(Vec3::Z, p.rotation_deg.to_radians())));
        models.append(&m);
        placed += 1;
    }
    let distance = 1.6 * plate[0].max(plate[1]) + 10.0;
    (on_plate(models, Mesh::default(), plate, distance), placed)
}

/// The ball made lighter by the app's own simplifier (`rs_mesh::simplify`)
/// to `target` triangles at `aggressiveness`.
pub(super) fn simplified(target: usize, aggressiveness: f64) -> Scene {
    let ball = rs_mesh::shapes::sphere(super::BALL_R, 96);
    let opts = rs_mesh::SimplifyOptions {
        target_triangles: target,
        aggressiveness,
    };
    let low = rs_mesh::simplify(&ball, &opts);
    Scene {
        parts: vec![(Arc::new(low), Look::Model)],
        camera: look(Vec3::new(0.0, 0.0, super::BALL_R), 30.0, 200.0, 20.0),
        overhangs: None,
    }
}

/// A dozen brackets asked for on a narrow plate, turned to fit or not.
pub(super) fn turned(turn: bool) -> (Scene, usize) {
    packed_on([27.3, 41.7], 12, 1.0, turn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_scenes_follow_their_setting() {
        assert_eq!(packed(1, 3.0, true).1, 1);
        assert_eq!(packed(4, 3.0, true).1, 4);
        let (_, without) = turned(false);
        let (_, with) = turned(true);
        assert!(with > without, "turning fits more: {with} vs {without}");
    }
}
