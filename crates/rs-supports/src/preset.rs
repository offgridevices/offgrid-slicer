//! Support presets and placing a support by hand.

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::support::{BaseSettings, TipSettings};
use rs_scene::{ParametricSupport, SupportKind, SupportSettings};

use crate::place::{blend_down, tip_settings};

/// Built-in MSLA support presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SupportPreset {
    /// Tip 0.3 → 1.0 mm over 2 mm, base Ø6 × 0.25 mm.
    Light,
    /// Tip 0.6 → 1.3 mm over 3 mm, base Ø9 × 0.5 mm (the default).
    #[default]
    Medium,
    /// Tip 1 → 3 mm over 4 mm, base Ø12 × 0.5 mm.
    Heavy,
}

impl SupportPreset {
    pub const ALL: [Self; 3] = [Self::Light, Self::Medium, Self::Heavy];

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Medium => "Medium",
            Self::Heavy => "Heavy",
        }
    }

    /// The preset's shape settings; edit the returned value freely.
    pub fn settings(self) -> SupportSettings {
        // (tip point Ø, tip Ø, tip length, base Ø, base length, join Ø,
        //  join length, foot point Ø, foot Ø, foot length)
        let (tp, td, tl, bd, bl, jd, jl, fp, fd, fl) = match self {
            Self::Light => (0.3, 1.0, 2.0, 6.0, 0.25, 1.0, 0.6, 0.3, 1.0, 1.0),
            Self::Medium => (0.6, 1.3, 3.0, 9.0, 0.5, 1.3, 0.5, 0.5, 1.3, 2.0),
            Self::Heavy => (1.0, 3.0, 4.0, 12.0, 0.5, 3.0, 1.0, 1.0, 3.0, 4.0),
        };
        let tip = |point_diameter, diameter, length| TipSettings {
            shape: "cone".into(),
            point_diameter,
            diameter,
            length,
            penetration: 0.0,
            break_point: 0.0,
            angle: 100.0,
        };
        SupportSettings {
            tip: Some(tip(tp, td, tl)),
            base: Some(BaseSettings {
                shape: "cylinder".into(),
                diameter: bd,
                length: bl,
                angle: 0.0,
                join_diameter: jd,
                join_length: jl,
                join_cone: 0.0,
            }),
            base_tip: Some(tip(fp, fd, fl)),
            mid_shape: Some("cylinder".into()),
            adaptive_base: false,
            extra: Default::default(),
        }
    }
}

/// Where the contact cone of a tip at `t` with surface normal `n0` meets
/// the shaft (kept above the plate).
pub(crate) fn tip_join(t: Vec3, n0: Vec3, ts: &TipSettings) -> Vec3 {
    let mut join = t + blend_down(n0, ts.angle) * ts.length;
    // Its wide end clear of the plate, but never above the tip: a tip too
    // low for that cone has its cone run sideways, not up into the model.
    join.z = join.z.max((ts.diameter / 2.0 + 0.1).min(t.z));
    join
}

/// A support for a click on a model surface (world coordinates): the tip
/// leans along the surface normal as the settings say, then the shaft drops
/// straight down from the tip join to the plate, or onto the model if the
/// model is below. `scene`/`bvh` are the world mesh of everything a support
/// may land on. The returned support has an empty `id` for the caller to
/// assign.
pub fn support_at(
    tip: [f64; 3],
    tip_normal: [f64; 3],
    object_id: Option<String>,
    settings: SupportSettings,
    scene: &Mesh,
    bvh: &Bvh,
) -> ParametricSupport {
    let t = Vec3::new(tip[0], tip[1], tip[2]);
    let n0 = Vec3::new(tip_normal[0], tip_normal[1], tip_normal[2]).normalized();
    let join = tip_join(t, n0, &tip_settings(&settings));
    // Start just under the join so a ray grazing the tip's own surface is
    // not taken for ground.
    let hit = bvh
        .ray_cast(join - Vec3::Z * 1e-3, -Vec3::Z, join.z)
        .filter(|h| h.front_face && h.point.z > 1e-3);
    let (base, base_normal, on_model) = match hit {
        Some(h) => {
            let fnorm = scene.face_normal(h.triangle as usize);
            (h.point, fnorm, true)
        }
        None => (Vec3::new(join.x, join.y, 0.0), Vec3::Z, false),
    };
    ParametricSupport {
        id: String::new(),
        kind: SupportKind::Classic,
        object_id_tip: object_id.clone(),
        object_id_base: object_id,
        tip,
        tip_normal: [n0.x, n0.y, n0.z],
        base: [base.x, base.y, base.z],
        base_normal: [base_normal.x, base_normal.y, base_normal.z],
        base_on_model: on_model,
        settings: Some(settings),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    #[test]
    fn manual_support_reaches_plate_or_model() {
        // A slab 10 mm up, and a step underneath part of it.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 4.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Light.settings();
        let free = support_at(
            [-5.0, 0.0, 10.0],
            [0.0, 0.0, -1.0],
            None,
            s.clone(),
            &m,
            &bvh,
        );
        assert!(!free.base_on_model);
        assert_eq!(free.base, [-5.0, 0.0, 0.0]);
        let blocked = support_at([5.0, 0.0, 10.0], [0.0, 0.0, -1.0], None, s, &m, &bvh);
        assert!(blocked.base_on_model);
        assert!((blocked.base[2] - 4.0).abs() < 1e-9);
        assert!((blocked.base_normal[2] - 1.0).abs() < 1e-9);
    }
}
