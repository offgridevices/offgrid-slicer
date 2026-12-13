//! Indexed triangle mesh.

use crate::math::{Aabb, Mat4, Vec3};

/// An indexed triangle mesh. Positions are `f32` (as stored in model
/// files); triangles index into `positions` and are wound counter-clockwise
/// seen from outside.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn new(positions: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Self {
        Self {
            positions,
            triangles,
        }
    }

    /// Build from a "triangle soup" (3 corners per triangle), merging corners
    /// with bit-identical coordinates (after turning −0.0 into 0.0).
    pub fn from_soup(corners: &[[f32; 3]]) -> Self {
        let mut welder = crate::weld::Welder::with_capacity(corners.len() / 4);
        let triangles = corners
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [welder.index(t[0]), welder.index(t[1]), welder.index(t[2])])
            .collect();
        Self {
            positions: welder.into_positions(),
            triangles,
        }
    }

    pub fn vertex(&self, i: u32) -> Vec3 {
        Vec3::from_f32(self.positions[i as usize])
    }

    pub fn triangle(&self, t: usize) -> [Vec3; 3] {
        self.triangles[t].map(|i| self.vertex(i))
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.positions {
            b.include(Vec3::from_f32(*p));
        }
        b
    }

    /// Bounds after applying `m` (exact: transforms every vertex).
    pub fn bounds_transformed(&self, m: &Mat4) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.positions {
            b.include(m.transform_point(Vec3::from_f32(*p)));
        }
        b
    }

    /// Apply a transform to all vertices. A mirroring transform (negative
    /// determinant) also flips the winding so normals stay outward.
    pub fn transform(&mut self, m: &Mat4) {
        for p in &mut self.positions {
            *p = m.transform_point(Vec3::from_f32(*p)).to_f32();
        }
        if m.det3() < 0.0 {
            for t in &mut self.triangles {
                t.swap(1, 2);
            }
        }
    }

    pub fn transformed(&self, m: &Mat4) -> Self {
        let mut c = self.clone();
        c.transform(m);
        c
    }

    /// Mirror across the plane through `point` with normal `normal`. The
    /// winding is flipped so faces stay outward (volume keeps its sign).
    pub fn mirror(&mut self, point: Vec3, normal: Vec3) {
        if normal.normalized() != Vec3::ZERO {
            self.transform(&Mat4::reflection(point, normal));
        }
    }

    pub fn mirrored(&self, point: Vec3, normal: Vec3) -> Self {
        let mut c = self.clone();
        c.mirror(point, normal);
        c
    }

    /// Unit face normal from winding (zero for degenerate faces).
    pub fn face_normal(&self, t: usize) -> Vec3 {
        let [a, b, c] = self.triangle(t);
        (b - a).cross(c - a).normalized()
    }

    /// Signed volume (mm³); positive for a closed, outward-wound mesh.
    pub fn signed_volume(&self) -> f64 {
        (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.triangle(t);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    pub fn surface_area(&self) -> f64 {
        (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.triangle(t);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    /// Append another mesh (indices shifted).
    pub fn append(&mut self, other: &Mesh) {
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&other.positions);
        self.triangles
            .extend(other.triangles.iter().map(|t| t.map(|i| i + base)));
    }

    /// Corners as a triangle soup (for exporters and GPU upload).
    pub fn to_soup(&self) -> Vec<[f32; 3]> {
        self.triangles
            .iter()
            .flat_map(|t| t.map(|i| self.positions[i as usize]))
            .collect()
    }
}

/// An axis-aligned box mesh from `min` to `max` (12 triangles, outward winding).
pub fn cuboid(min: Vec3, max: Vec3) -> Mesh {
    let p = |x: bool, y: bool, z: bool| {
        [
            if x { max.x } else { min.x } as f32,
            if y { max.y } else { min.y } as f32,
            if z { max.z } else { min.z } as f32,
        ]
    };
    let positions = vec![
        p(false, false, false),
        p(true, false, false),
        p(true, true, false),
        p(false, true, false),
        p(false, false, true),
        p(true, false, true),
        p(true, true, true),
        p(false, true, true),
    ];
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    Mesh {
        positions,
        triangles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuboid_is_closed_and_outward() {
        let m = cuboid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        assert!((m.signed_volume() - 24.0).abs() < 1e-9);
        assert!((m.surface_area() - 52.0).abs() < 1e-9);
    }

    #[test]
    fn soup_welds_shared_corners() {
        let c = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let w = Mesh::from_soup(&c.to_soup());
        assert_eq!(w.positions.len(), 8);
        assert_eq!(w.triangles.len(), 12);
        assert!((w.signed_volume() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn mirror_across_arbitrary_plane() {
        let m = cuboid(Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 1.0, 3.0));
        let r = m.mirrored(Vec3::new(0.5, 0.0, 0.0), Vec3::new(-2.0, 0.0, 0.0));
        let b = r.bounds();
        assert!((b.min - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-6, "{b:?}");
        assert!((b.max - Vec3::new(0.0, 1.0, 3.0)).length() < 1e-6, "{b:?}");
        assert!((r.signed_volume() - 3.0).abs() < 1e-9);
        // Mirroring twice restores the mesh.
        let n = Vec3::new(0.3, -1.0, 0.2);
        let back = r
            .mirrored(Vec3::new(4.0, 1.0, 2.0), n)
            .mirrored(Vec3::new(4.0, 1.0, 2.0), n);
        assert_eq!(back.triangles, r.triangles);
        for (p, q) in back.positions.iter().zip(&r.positions) {
            assert!((Vec3::from_f32(*p) - Vec3::from_f32(*q)).length() < 1e-5);
        }
    }

    #[test]
    fn mirroring_keeps_outward_winding() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        m.transform(&Mat4::scale(Vec3::new(-1.0, 1.0, 1.0)));
        assert!((m.signed_volume() - 1.0).abs() < 1e-9);
    }
}
