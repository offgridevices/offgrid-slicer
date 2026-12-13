//! The bracing cards' scenes: a plate held up on nine supports in a
//! 3 × 3 grid, 6 mm apart, braced by the app's own bracing
//! (`rs_supports::brace_supports`) with one setting changed. The braces
//! are drawn in amber.

use std::sync::Arc;

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_supports::{BraceDiagonals, BracePattern, BracingOptions, BuildOptions, SupportPreset};

use super::{Look, Scene, look, slab};

/// The plate's underside, mm over the build plate.
const HIGH: f64 = 28.0;
/// The supports' grid, mm apart.
const PITCH: f64 = 6.0;

/// Which bracing setting a card shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Preset,
    Pattern,
    Bottom,
    Middle,
    Top,
    BottomSteps,
    TopSteps,
    StepHeight,
    StartHeight,
    Thickest,
    Reach,
    Diagonals,
}

/// The bracing at frame `k` of `part`'s card, whose swept value is `v`.
pub(super) fn options(part: Part, k: usize, v: f64) -> BracingOptions {
    use BracePattern::{Double, Single};
    let mut o = BracingOptions {
        // Taller steps than by default, so the bands read at a glance.
        step_mm: 6.0,
        ..BracingOptions::default()
    };
    let pattern = if k == 0 { Single } else { Double };
    match part {
        Part::Preset => {
            let presets = crate::support_tools::bracing_presets();
            o = presets[k % presets.len()].1;
        }
        Part::Pattern => {
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = match k % 3 {
                0 => (Single, Single, Double),
                1 => (Single, Single, Single),
                _ => (Double, Double, Double),
            }
        }
        // One band changes; the others stay single, so it stands out.
        Part::Bottom => {
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = (pattern, Single, Single)
        }
        Part::Middle => {
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = (Single, pattern, Single)
        }
        Part::Top => {
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = (Single, Single, pattern)
        }
        Part::BottomSteps => {
            o.bottom_steps = v.round() as usize;
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = (Double, Single, Single);
        }
        Part::TopSteps => {
            o.top_steps = v.round() as usize;
            (o.bottom_pattern, o.middle_pattern, o.top_pattern) = (Single, Single, Double);
        }
        Part::StepHeight => o.step_mm = v,
        Part::StartHeight => o.z_start_mm = v,
        Part::Thickest => o.max_diameter_mm = v,
        Part::Reach => o.max_distance_mm = v,
        Part::Diagonals => {
            o.diagonals = [
                BraceDiagonals::None,
                BraceDiagonals::Single,
                BraceDiagonals::Double,
            ][k % 3];
        }
    }
    o
}

/// The plate, its nine supports and their braces with `o`.
pub(super) fn scene(o: &BracingOptions) -> Scene {
    let half = PITCH + 3.0;
    let plate = slab([-half, -half, HIGH], [half, half, HIGH + 2.0]);
    let bvh = Bvh::build(&plate);
    let settings = SupportPreset::Medium.settings();
    let mut supports = Vec::new();
    for j in -1..=1 {
        for i in -1..=1 {
            let tip = [f64::from(i) * PITCH, f64::from(j) * PITCH, HIGH];
            let mut s = rs_supports::support_at(
                tip,
                [0.0, 0.0, -1.0],
                Some("plate".into()),
                settings.clone(),
                &plate,
                &bvh,
            );
            s.id = format!("s{}", supports.len());
            supports.push(s);
        }
    }
    let options = BuildOptions::default();
    let mut braces = rs_supports::brace_supports(&supports, &bvh, &options, o);
    let count = supports.len();
    for (n, b) in braces.iter_mut().enumerate() {
        b.id = format!("b{n}");
    }
    supports.extend(braces);
    let built = rs_supports::SupportBuilder::new(&supports, &options);
    let (mut shafts, mut marked) = (Mesh::default(), Mesh::default());
    for k in 0..supports.len() {
        let m = built.support_mesh(k);
        if k < count {
            shafts.append(&m);
        } else {
            marked.append(&m);
        }
    }
    Scene {
        parts: vec![
            (Arc::new(marked), Look::Mark),
            (Arc::new(shafts), Look::Support),
            (Arc::new(plate), Look::Model),
        ],
        camera: look(Vec3::new(0.0, 0.0, HIGH * 0.5), 80.0, 215.0, 14.0),
        overhangs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn braces(o: &BracingOptions) -> usize {
        scene(o).parts[0].0.triangles.len()
    }

    /// The scenes are real bracing: crossed braces outnumber single ones,
    /// diagonals add braces, and too short a reach leaves none.
    #[test]
    fn bracing_scenes_follow_their_setting() {
        let single = braces(&options(Part::Pattern, 1, 0.0));
        let crossed = braces(&options(Part::Pattern, 2, 0.0));
        assert!(single > 0 && crossed > single, "{single} {crossed}");
        let none = braces(&options(Part::Diagonals, 0, 0.0));
        let all = braces(&options(Part::Diagonals, 2, 0.0));
        assert!(all > none, "{none} {all}");
        assert_eq!(braces(&options(Part::Reach, 0, 4.0)), 0);
        assert!(braces(&options(Part::Reach, 0, 8.0)) > 0);
    }
}
