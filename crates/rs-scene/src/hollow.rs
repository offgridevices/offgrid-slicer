//! A model's hollowing state besides its cavity surface: the regions its
//! hollowing keeps solid, and how it was hollowed. Both are kept on the
//! object, so they undo, copy and save with it.

use rs_mesh::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// Shape of a keep-solid region, aligned with the plate's axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerShape {
    Ball,
    Cube,
    /// The default.
    #[default]
    Cylinder,
}

/// A region the model's hollowing keeps solid (a hollow blocker).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HollowBlocker {
    /// Centre, in the model's own coordinates.
    pub center: [f64; 3],
    /// Radius of the ball or cylinder, half side of the cube, in the
    /// model's own units: it grows and shrinks with the model.
    pub size: f64,
    pub shape: BlockerShape,
}

impl HollowBlocker {
    /// Centre and size (mm) on the plate, for a model placed by `t`.
    pub fn on_plate(&self, t: &Mat4) -> (Vec3, f64) {
        let [x, y, z] = self.center;
        (
            t.transform_point(Vec3::new(x, y, z)),
            self.size * mean_scale(t),
        )
    }

    /// A blocker at `center` (on the plate) of `size_mm`, for a model
    /// placed by `t`; `None` when `t` cannot be inverted.
    pub fn from_plate(center: Vec3, size_mm: f64, shape: BlockerShape, t: &Mat4) -> Option<Self> {
        let c = t.inverse_affine()?.transform_point(center);
        Some(Self {
            center: [c.x, c.y, c.z],
            size: size_mm / mean_scale(t),
            shape,
        })
    }
}

/// The infill a model was hollowed with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InfillRecipe {
    /// 0 pillars, 1 lattice, 2 double lattice.
    pub kind: u8,
    pub interval_mm: f64,
    pub density: f64,
}

/// How a model was hollowed, to hollow it again the same way when its
/// size changes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HollowRecipe {
    pub wall_mm: f64,
    /// Grid pitch (mm); `None` picks one from the wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision_mm: Option<f64>,
    pub min_pocket_mm3: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infill: Option<InfillRecipe>,
    /// The model's transform when it was hollowed: its walls keep their
    /// thickness while the model only moves, turns or mirrors from there.
    pub transform: [[f64; 4]; 4],
}

impl HollowRecipe {
    /// Whether a model placed by `t` still has the walls it was hollowed
    /// with: `t` differs from the hollowing's transform by a move, turn or
    /// mirror only (no scale).
    pub fn holds_for(&self, t: &Mat4) -> bool {
        let Some(back) = Mat4(self.transform).inverse_affine() else {
            return false;
        };
        let m = (*t * back).0;
        // Columns of the linear part: unit length and square to each other.
        let col = |c: usize| Vec3::new(m[0][c], m[1][c], m[2][c]);
        let (a, b, c) = (col(0), col(1), col(2));
        let tol = 1e-4;
        [a, b, c].iter().all(|v| (v.length() - 1.0).abs() < tol)
            && a.dot(b).abs() < tol
            && b.dot(c).abs() < tol
            && a.dot(c).abs() < tol
    }
}

/// Cube root of the volume scale of `t`'s linear part: one size for a
/// region that must stay round.
pub fn mean_scale(t: &Mat4) -> f64 {
    t.det3().abs().cbrt().max(1e-12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_holds_through_moves_and_turns_but_not_a_scale() {
        let t0 = Mat4::translation(Vec3::new(5.0, 0.0, 0.0));
        let r = HollowRecipe {
            wall_mm: 2.5,
            precision_mm: None,
            min_pocket_mm3: 10.0,
            infill: None,
            transform: t0.0,
        };
        assert!(r.holds_for(&t0));
        let turned = Mat4::rotation(Vec3::new(0.0, 0.0, 1.0), 0.7) * t0;
        assert!(r.holds_for(&(Mat4::translation(Vec3::new(1.0, 2.0, 3.0)) * turned)));
        assert!(!r.holds_for(&(Mat4::scale(Vec3::new(0.5, 0.5, 0.5)) * t0)));
        assert!(!r.holds_for(&(Mat4::scale(Vec3::new(1.0, 2.0, 1.0)) * t0)));
    }

    #[test]
    fn a_blocker_scales_with_its_model() {
        let t = Mat4::scale(Vec3::new(2.0, 2.0, 2.0));
        let b = HollowBlocker::from_plate(Vec3::new(4.0, 0.0, 0.0), 3.0, BlockerShape::Ball, &t)
            .unwrap();
        assert_eq!(b.center, [2.0, 0.0, 0.0]);
        assert!((b.size - 1.5).abs() < 1e-12);
        let (c, r) = b.on_plate(&Mat4::scale(Vec3::new(3.0, 3.0, 3.0)));
        assert!((c.x - 6.0).abs() < 1e-12 && (r - 4.5).abs() < 1e-9);
    }
}
