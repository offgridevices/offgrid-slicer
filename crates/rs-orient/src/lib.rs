//! Auto-orientation and auto-arrange.
//!
//! # Auto-orient
//!
//! [`auto_orient`] chooses the way up by one of two [`Method`]s.
//!
//! **Standard** (the default; [`standard`]): a short list of ways up in the
//! model's principal frame (its axes, the twelve 45° tilts between them and
//! its largest flat areas face down), and the first leaving the least
//! surface needing support wins. It prefers about 45° tilts, which cut the
//! peel area of flat parts and keep support marks off them, and takes a few
//! seconds even on a half-million-triangle figure.
//!
//! **Search**: it searches down directions (the model-frame direction that
//! will face the build plate): a Fibonacci sphere, the normals of the
//! largest flat areas, and the current orientation; then it refines the best
//! few with a local pattern search down to 0.5°. Each candidate is measured
//! ([`Metrics`]), turned into a scale-free [`FeatureVector`] and scored by an
//! [`OrientModel`] — the built-in weighted sum ([`Heuristic`], with
//! [`Preset`]s) or any other [`OrientModel`]. Lower scores are better. The result is a rotation (as a matrix
//! and as Euler degrees, `R = Rz · Ry · Rx`) that turns the down direction
//! to −Z along the shortest arc, so the object keeps its yaw.
//!
//! The final choice is made by trial ([`trial`], on by default): the
//! refined best few, the orientation as given and the six axis orientations
//! get automatic supports — a quick round at a coarse layer step, then the
//! best three again at full detail — and the lowest [`trial_cost`] wins:
//! supports, supports standing on the model, tips left unsupported, support
//! resin, peel force, height and suction cups, weighed by the goal
//! ([`Preset`]). On a 20-model benchmark (`apps/rs-cli/examples/
//! orient_bench.rs`) this halves the cost of the score-only choice's
//! nearest rival; counting suction cups with the slicer's own detector
//! halves the cups its choices leave (20 to 10). It takes at
//! most about 2.5 s per model.
//!
//! ## Features
//!
//! With `S` the total surface area and `D` the diameter of the sphere around
//! the bounding-box centre that holds the mesh (both rotation invariant);
//! "lift" is [`OrientOptions::lift_mm`]; a downward face's "support need"
//! is 1 when it is tilted from horizontal by less than
//! [`OrientOptions::overhang_angle_deg`] − 10°, 0 beyond the angle + 10°,
//! smooth in between (when the lift is 0, faces resting on the plate need
//! none); projected areas below are weighted by it:
//!
//! | # | name | value |
//! |---|---|---|
//! | 0 | `overhang_area` | Σ horizontal projected area × support need / `S` |
//! | 1 | `support_volume` | Σ (projected area × support length) / (`S`·`D`); supports drop straight down from area-stratified samples to the plate (lowest point − lift) or onto the model |
//! | 2 | `support_on_model` | projected overhang area whose supports land on the model / `S` |
//! | 3 | `peak_cross_section` | largest horizontal cross-section / `D`² (peel force) |
//! | 4 | `minima` | ln(1 + number of vertices lower than all their neighbours), excluding the plate when the lift is 0 |
//! | 5 | `height` | model height / `D` |
//! | 6 | `suction_cups` | projected area of upward floors that are open above and walled in all around (cups that seal against the vat film) / `S`; 0 when [`OrientOptions::suction_samples`] is 0 |
//! | 7 | `plate_contact` | projected area of downward faces within 0.2 mm of the lowest point / `S` |
//!
//! Cross-sections come from the divergence theorem: the area at height `h`
//! is −∫(n·up) over the surface below `h`, binned in 128 height bins, so
//! they assume a closed, outward-facing mesh.
//!
//! # Auto-arrange
//!
//! See [`arrange`].

pub mod arrange;
mod features;
pub mod fit;
mod model;
pub mod rotation;
mod search;
pub mod standard;
pub mod trial;

pub use features::{FEATURE_COUNT, FEATURE_NAMES, FeatureVector, Metrics, PLATE_CONTACT_MM, Scale};
pub use fit::{Outline, Room};
pub use model::{Heuristic, OrientModel, Preset};
pub use search::{Evaluation, Method, OrientOptions, OrientResult, Orienter, auto_orient};
pub use trial::{CUP_COST, MEASURABLY_LESS, Safety, Trial, TrialOptions, trial_cost};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrientError {
    EmptyMesh,
    InvalidMesh,
    Cancelled,
    /// The scoring model failed.
    Model(String),
}

impl std::fmt::Display for OrientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyMesh => write!(f, "the model has no triangles"),
            Self::InvalidMesh => write!(f, "the model has non-finite vertex coordinates"),
            Self::Cancelled => write!(f, "auto-orient was cancelled"),
            Self::Model(m) => write!(f, "orientation model: {m}"),
        }
    }
}

impl std::error::Error for OrientError {}
