//! Where an object sits on the plate, from its editable placement values.

use rs_mesh::{Mat4, Mesh, Vec3};

/// Placement of an object in the world (plate centre = origin, Z up).
///
/// Geometry is centred on its bounding-box centre (`v_c = v − center`),
/// scaled, rotated with Euler order "ZYX" (`R = Rz·Ry·Rx`, degrees), and
/// translated by `(px, py, mz)` where `mz` puts the lowest world vertex at
/// `position.z`: `world = T(px, py, mz) · R · S · v_c`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub center: Vec3,
    /// `R` (rotation only).
    pub rotation: Mat4,
    /// `Rz` alone (the rotation about the plate's normal).
    pub rotation_z: Mat4,
    pub scale: Vec3,
    /// `(px, py, mz)`.
    pub translation: Vec3,
}

impl Placement {
    /// `mesh` is in file coordinates (as in the source model) and `center`
    /// is the mesh bounding-box centre.
    pub fn new(
        mesh: &Mesh,
        center: [f64; 3],
        rotation_deg: [f64; 3],
        scale: [f64; 3],
        position: [f64; 3],
    ) -> Self {
        let [ex, ey, ez] = rotation_deg.map(f64::to_radians);
        let rotation = Mat4::from_euler_xyz(Vec3::new(ex, ey, ez));
        let rotation_z = Mat4::rotation(Vec3::Z, ez);
        let center = Vec3::new(center[0], center[1], center[2]);
        let scale = Vec3::new(scale[0], scale[1], scale[2]);
        let rs = rotation * Mat4::scale(scale) * Mat4::translation(-center);
        let b = mesh.bounds_transformed(&rs);
        let min_z = if b.is_empty() { 0.0 } else { b.min.z };
        Self {
            center,
            rotation,
            rotation_z,
            scale,
            translation: Vec3::new(position[0], position[1], position[2] - min_z),
        }
    }

    /// World from the centred object frame: `T · R · S`.
    pub fn object_matrix(&self) -> Mat4 {
        Mat4::translation(self.translation) * self.rotation * Mat4::scale(self.scale)
    }

    /// World from file coordinates: `T · R · S · T(−center)`.
    pub fn file_matrix(&self) -> Mat4 {
        self.object_matrix() * Mat4::translation(-self.center)
    }
}

/// World matrix of an object for a mesh in file coordinates (see
/// [`Placement`]).
pub fn placement_matrix(
    mesh: &Mesh,
    center: [f64; 3],
    rotation_deg: [f64; 3],
    scale: [f64; 3],
    position: [f64; 3],
) -> Mat4 {
    Placement::new(mesh, center, rotation_deg, scale, position).file_matrix()
}
