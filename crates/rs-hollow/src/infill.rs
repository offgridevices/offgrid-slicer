//! Internal lattice infill: round struts left solid inside the cavity.
//!
//! Settings: type (pillars / lattice / lattice2x), interval and density.
//! The struts:
//!
//! * **Pillars** — vertical round columns on a square grid of pitch `interval`.
//! * **Lattice** — round beams along X, Y and Z through a cubic grid of pitch
//!   `interval` (a "simple cubic" frame).
//! * **Lattice2x** — the same frame with half the pitch (twice the beams per
//!   axis), at the same density, so beams are thinner.
//!
//! The grid is centred on the model's bounding-box centre and aligned with
//! the slicing axes. The strut radius is chosen so the struts fill roughly
//! `density` of an unbounded cavity (overlap at beam crossings ignored):
//! `π r² / a²` per beam family.

use rs_mesh::Vec3;

use crate::{InfillSettings, InfillType};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Lattice {
    centre: Vec3,
    pitch: f64,
    radius: f64,
    /// Beam families present, by the axis the beams run along.
    axes: [bool; 3],
}

impl Lattice {
    pub fn new(settings: &InfillSettings, centre: Vec3) -> Self {
        let (pitch, axes) = match settings.kind {
            InfillType::Pillars => (settings.interval_mm, [false, false, true]),
            InfillType::Lattice => (settings.interval_mm, [true; 3]),
            InfillType::Lattice2x => (settings.interval_mm * 0.5, [true; 3]),
        };
        let families = axes.iter().filter(|&&a| a).count() as f64;
        let radius = pitch * (settings.density / (families * std::f64::consts::PI)).sqrt();
        // Beyond half the pitch neighbouring struts merge into a solid block.
        Self {
            centre,
            pitch,
            radius: radius.min(0.5 * pitch),
            axes,
        }
    }

    pub fn strut_diameter(&self) -> f64 {
        2.0 * self.radius
    }

    /// Signed distance to the nearest strut surface (negative inside a strut).
    pub fn signed_distance(&self, p: Vec3) -> f64 {
        let q = p - self.centre;
        let w = [q.x, q.y, q.z].map(|v| v - self.pitch * (v / self.pitch).round());
        let mut best = f64::INFINITY;
        for a in 0..3 {
            if self.axes[a] {
                best = best.min(w[(a + 1) % 3].hypot(w[(a + 2) % 3]));
            }
        }
        best - self.radius
    }
}
