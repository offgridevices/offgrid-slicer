//! Rotations between "down" directions and object rotations, and the Euler
//! convention object rotations are stored in (degrees, `R = Rz · Ry · Rx`,
//! the same as `rs_mesh::Mat4::from_euler_xyz`).

use rs_mesh::{Mat4, Vec3};

/// The rotation that turns the model-frame direction `down` (unit) to −Z
/// along the shortest arc, so the object keeps its yaw as far as possible.
pub fn rotation_for_down(down: Vec3) -> Mat4 {
    let d = down.normalized();
    let target = -Vec3::Z;
    let axis = d.cross(target);
    let s = axis.length();
    let c = d.dot(target);
    if s < 1e-12 {
        return if c > 0.0 {
            Mat4::IDENTITY
        } else {
            // Upside down: half a turn about X.
            Mat4::rotation(Vec3::X, std::f64::consts::PI)
        };
    }
    Mat4::rotation(axis / s, s.atan2(c))
}

/// The model-frame direction that `rotation` turns to −Z.
pub fn down_for_rotation(rotation: &Mat4) -> Vec3 {
    // R orthonormal: R^T · (−Z) = −(third row of R).
    let m = &rotation.0;
    Vec3::new(-m[2][0], -m[2][1], -m[2][2]).normalized()
}

/// Rotation from Euler angles in degrees `[x, y, z]`, `R = Rz · Ry · Rx`.
pub fn from_euler_deg(xyz: [f64; 3]) -> Mat4 {
    let [x, y, z] = xyz.map(f64::to_radians);
    Mat4::from_euler_xyz(Vec3::new(x, y, z))
}

/// Euler angles in degrees `[x, y, z]` with `R = Rz · Ry · Rx`, for a pure
/// rotation matrix. `y` is in [−90°, 90°]; at ±90° `z` is set to 0.
pub fn euler_deg(rotation: &Mat4) -> [f64; 3] {
    let m = &rotation.0;
    let sy = (-m[2][0]).clamp(-1.0, 1.0);
    let y = sy.asin();
    let (x, z) = if sy.abs() < 1.0 - 1e-9 {
        (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
    } else if sy > 0.0 {
        (m[0][1].atan2(m[1][1]), 0.0)
    } else {
        ((-m[0][1]).atan2(m[1][1]), 0.0)
    };
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &Mat4, b: &Mat4) -> bool {
        (0..3).all(|i| (0..3).all(|j| (a.0[i][j] - b.0[i][j]).abs() < 1e-9))
    }

    #[test]
    fn euler_round_trip_including_gimbal_lock() {
        for e in [
            [10.0, 20.0, 30.0],
            [-56.48, -18.92, -151.19],
            [170.0, -80.0, 5.0],
            [33.0, 90.0, 0.0],
            [-12.0, -90.0, 0.0],
        ] {
            let r = from_euler_deg(e);
            let back = from_euler_deg(euler_deg(&r));
            assert!(same(&r, &back), "{e:?} -> {:?}", euler_deg(&r));
        }
    }

    #[test]
    fn down_rotation_maps_to_minus_z() {
        for d in [
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(-0.3, 0.1, -0.9),
        ] {
            let r = rotation_for_down(d);
            let got = r.transform_vector(d.normalized());
            assert!((got - (-Vec3::Z)).length() < 1e-9, "{d:?} -> {got:?}");
            assert!((down_for_rotation(&r) - d.normalized()).length() < 1e-9);
        }
    }
}
