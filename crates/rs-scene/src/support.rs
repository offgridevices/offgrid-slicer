//! Parametric supports (tip → shaft → base), as stored in scenes.
//!
//! A support is a contact point with its surface normal, a base point, flags for mini/straight/
//! bracing, and per-support shape settings. Fields this crate does not
//! interpret are kept in `extra` so nothing is lost on import.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Role of a support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SupportKind {
    #[default]
    Classic,
    Minima,
    SecondParent,
    /// A value this crate does not know.
    Other(i64),
}

impl SupportKind {
    pub fn from_code(v: i64) -> Self {
        match v {
            0 => Self::Classic,
            1 => Self::Minima,
            2 => Self::SecondParent,
            o => Self::Other(o),
        }
    }
}

/// Tip (contact cone) or base-tip settings. Lengths in mm, `angle` on a
/// 0–100 "follow the normal" scale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TipSettings {
    pub shape: String,
    pub point_diameter: f64,
    pub diameter: f64,
    pub length: f64,
    pub penetration: f64,
    pub break_point: f64,
    pub angle: f64,
}

/// Base (raft disc + join cone) settings, mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BaseSettings {
    pub shape: String,
    pub diameter: f64,
    pub length: f64,
    pub angle: f64,
    pub join_diameter: f64,
    pub join_length: f64,
    pub join_cone: f64,
}

/// Shape settings carried by each support.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SupportSettings {
    pub tip: Option<TipSettings>,
    pub base: Option<BaseSettings>,
    pub base_tip: Option<TipSettings>,
    pub mid_shape: Option<String>,
    pub adaptive_base: bool,
    /// Remaining settings (e.g. second diameters for non-round sections).
    #[serde(default)]
    pub extra: Map<String, Value>,
}

/// One parametric support.
///
/// Frames: in a [`crate::Scene`] all points and normals are world
/// coordinates (mm, plate centre = origin, Z up) and object ids are scene
/// object ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParametricSupport {
    pub id: String,
    pub kind: SupportKind,
    pub object_id_tip: Option<String>,
    pub object_id_base: Option<String>,
    pub tip: [f64; 3],
    pub tip_normal: [f64; 3],
    pub base: [f64; 3],
    pub base_normal: [f64; 3],
    /// The base stands on a model rather than the plate.
    pub base_on_model: bool,
    pub mini: bool,
    pub straight: bool,
    pub vertical: bool,
    /// Holds up a hollow model from inside its cavity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_fill: bool,
    /// Tip rests on another support (bracing).
    pub parent_tip_id: Option<String>,
    /// Base rests on another support's shaft (branch).
    pub parent_base_id: Option<String>,
    pub settings: Option<SupportSettings>,
    /// Placed by automatic supports; a later automatic run may replace
    /// it, while one placed or changed by hand can be kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// How much the model needs this tip, 0–1, as automatic placement
    /// judged it with every tip in place (`None` for supports placed by
    /// hand, braces and columns holding no tip of their own). See
    /// `rs_supports::quality` for how it is worked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need: Option<f64>,
    /// Source fields not mapped above.
    #[serde(default)]
    pub extra: Map<String, Value>,
}

impl ParametricSupport {
    /// Its base stands on a model's surface, leaving a mark there (a
    /// branch's base, on another support's shaft, does not).
    pub fn stands_on_model(&self) -> bool {
        self.base_on_model && self.parent_base_id.is_none()
    }
}

/// Raft ("foundation") settings of an object.
/// Lengths in mm; `angle` is the bevel factor (%), `scale` a percentage,
/// `precision` the footprint sampling step before division by 5,
/// `concavity` its hull tightness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FoundationSettings {
    /// `vectorielWall`, `vectoriel`, `cylinder`, `cube`, `rectangle`, …
    pub kind: String,
    pub enabled: bool,
    /// The raft replaces each plate support's own base disc.
    pub base_support: bool,
    pub size: f64,
    pub angle: f64,
    pub wall: f64,
    pub extra_wall: f64,
    pub scale: f64,
    pub concavity: f64,
    pub precision: f64,
    pub z_limit: f64,
    pub round: f64,
    /// Remaining fields (e.g. `width`/`height` of a rectangle raft).
    #[serde(default)]
    pub extra: Map<String, Value>,
}

impl FoundationSettings {
    /// A number among the remaining fields, or `default`.
    pub fn extra_f64(&self, key: &str, default: f64) -> f64 {
        self.extra
            .get(key)
            .and_then(Value::as_f64)
            .unwrap_or(default)
    }

    pub fn set_extra_f64(&mut self, key: &str, v: f64) {
        self.extra.insert(key.into(), Value::from(v));
    }
}
