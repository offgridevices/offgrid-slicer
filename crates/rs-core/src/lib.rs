//! Core model for OffGrid Slicer: printers, resin profiles and per-layer
//! parameters shared by the slicer, the file formats and the printer link.

pub mod effects;
pub mod hash;
pub mod layers;
pub mod limits;
pub mod mask;
pub mod printer;
pub mod profiles;
pub mod resin;
pub mod time;

pub use effects::{AntiAliasing, ImageEffects, InteriorMode};
pub use layers::{
    LayerParams, Motion, PlannedLayer, exposure_for_layer, layer_params, plan_layer_count,
    plan_layers, range_for, stuck_layers,
};
pub use limits::Limit;
pub use printer::{GcodeTemplate, Network, PrinterProfile, Sl1Tilt, TiltSpeed};
pub use profiles::{FieldError, ProfileError};
pub use resin::{
    HeightRange, Proven, RangeSetting, ResinProfile, SlowSection, StageSettings, SupportHold,
    XyCompensation,
};

/// Test fixtures shared with other crates' tests.
#[doc(hidden)]
pub mod fixtures {
    pub use crate::resin::fixture_abs_like_v3_black_50um as abs_like_v3_black_50um;
}
