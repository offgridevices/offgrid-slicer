//! The cut and alignment peg cards' scenes: the ball cut by the app's own
//! planar cut (`rs_mesh::planar_cut`), its two parts pulled apart along
//! the plane's normal, with the pegs the Cut button would add
//! (`model_ops::pegs_and_sockets`) in [`Look::Mark`].

use std::sync::Arc;

use rs_mesh::{CutKeep, Mat4, Mesh, Plane};

use super::{BALL_R, Look, Scene, look};
use crate::model_ops::{CutUi, PegShape};

/// Which setting a card sweeps.
#[derive(Clone, Copy)]
pub(super) enum Part {
    Across,
    Tilt,
    Pegs,
    Shape,
    Length,
    Chamfer,
    Size,
    Swapped,
}

/// The cut settings of frame `k` (value `v`) of `part`'s card: a cut
/// across Z through the ball's middle, pegs on for the peg cards.
pub(super) fn settings(part: Part, k: usize, v: f64) -> CutUi {
    let mut c = CutUi {
        pegs: !matches!(part, Part::Across | Part::Tilt),
        peg_mm: 3.0,
        peg_len_mm: 3.0,
        ..CutUi::default()
    };
    match part {
        Part::Across => c.axis = k % 3,
        Part::Tilt => c.tilt_deg[0] = v,
        Part::Pegs => c.pegs = k > 0,
        Part::Shape => {
            c.peg_shape = if k == 0 {
                PegShape::Square
            } else {
                PegShape::Round
            }
        }
        Part::Length => c.peg_len_mm = v,
        Part::Chamfer => c.peg_chamfer_mm = v,
        Part::Size => c.peg_mm = v,
        Part::Swapped => c.pegs_swapped = k > 0,
    }
    c
}

/// The ball cut with `c`, its parts apart, any pegs marked.
pub(super) fn scene(c: &CutUi) -> Scene {
    // The ball resting on the plate, cut through its middle.
    let ball = rs_mesh::shapes::sphere(BALL_R, 96);
    let centre = ball.bounds().center();
    let n = c.normal();
    // A little off the middle: the sphere's rings of corners lie on the
    // middle planes, and a cut through corners leaves no face to peg.
    let plane = Plane::new(centre + n * 0.37, n);
    let Ok(r) = rs_mesh::planar_cut(&ball, &plane, CutKeep::Both) else {
        return Scene {
            parts: vec![(Arc::new(ball), Look::Model)],
            camera: look(centre, 40.0, 200.0, 25.0),
            overhangs: None,
        };
    };
    let (below, mut above) = (r.below, r.above);
    let pegs = if c.pegs {
        crate::model_ops::pegs_and_sockets(&below, &plane, c).0
    } else {
        Vec::new()
    };
    // Apart along the normal: far enough for the pegs to show between.
    let gap = if c.pegs || matches!(c.axis, 0 | 1) {
        7.0
    } else {
        4.0
    };
    let apart = Mat4::translation(n * gap);
    above.transform(&apart);
    let mut marks = Mesh::default();
    for p in &pegs {
        let mut p = p.clone();
        if c.pegs_swapped {
            p.transform(&apart);
        }
        marks.append(&p);
    }
    Scene {
        parts: vec![
            (Arc::new(below), Look::Model),
            (Arc::new(above), Look::Model),
            (Arc::new(marks), Look::Mark),
        ],
        camera: look(centre + n * (gap / 2.0), 46.0, 200.0, 12.0),
        overhangs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_scenes_follow_their_setting() {
        let size = |p: Part, k: usize, v: f64| {
            let s = scene(&settings(p, k, v));
            s.parts[2].0.triangles.len()
        };
        // Two parts, apart, each with triangles.
        let s = scene(&settings(Part::Across, 0, 0.0));
        assert!(!s.parts[0].0.triangles.is_empty() && !s.parts[1].0.triangles.is_empty());
        assert_eq!(size(Part::Pegs, 0, 0.0), 0, "pegs off");
        assert!(size(Part::Pegs, 1, 0.0) > 0, "pegs on");
        assert_ne!(size(Part::Shape, 0, 0.0), size(Part::Shape, 1, 0.0));
    }
}
