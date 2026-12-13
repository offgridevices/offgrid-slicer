//! Shape settings as plain numbers and enums, read once from the scene's
//! [`SupportSettings`] (where shapes are strings).

use rs_scene::support::{BaseSettings, SupportSettings, TipSettings};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TipShape {
    #[default]
    Cone,
    Cylinder,
    Cube,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaseShape {
    #[default]
    Cylinder,
    Cone,
    Cube,
    Cube45,
    Octagon,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MidShape {
    #[default]
    Cylinder,
    Cube,
    Cross,
}

impl TipShape {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "cone" => Self::Cone,
            "cylinder" => Self::Cylinder,
            "cube" => Self::Cube,
            "cross" => Self::Cross,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Cone => "cone",
            Self::Cylinder => "cylinder",
            Self::Cube => "cube",
            Self::Cross => "cross",
        }
    }
}

impl BaseShape {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "cylinder" => Self::Cylinder,
            "cone" => Self::Cone,
            "cube" => Self::Cube,
            "cube45" => Self::Cube45,
            "octagon" => Self::Octagon,
            "cross" => Self::Cross,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Cylinder => "cylinder",
            Self::Cone => "cone",
            Self::Cube => "cube",
            Self::Cube45 => "cube45",
            Self::Octagon => "octagon",
            Self::Cross => "cross",
        }
    }
}

impl MidShape {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "cylinder" => Self::Cylinder,
            "cube" => Self::Cube,
            "cross" => Self::Cross,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Cylinder => "cylinder",
            Self::Cube => "cube",
            Self::Cross => "cross",
        }
    }
}

/// Contact cone (`tip`) or model-standing foot (`baseTip`), mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tip {
    pub shape: TipShape,
    pub point_diameter: f64,
    pub diameter: f64,
    pub length: f64,
    pub penetration: f64,
    pub break_point: f64,
    /// 100 = along the surface normal, 0 = straight down (tip) / toward the
    /// tip (base).
    pub angle: f64,
}

/// Plate base: disc and join, mm (`angle` in degrees).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Base {
    pub shape: BaseShape,
    pub diameter: f64,
    pub length: f64,
    pub angle: f64,
    pub join_diameter: f64,
    pub join_length: f64,
    pub join_cone: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Params {
    pub tip: Tip,
    pub base: Base,
    pub base_tip: Tip,
    pub mid: MidShape,
    /// Plate bases keep clear of the model (see `ground`).
    pub adaptive: bool,
}

fn tip(t: &TipSettings, notes: &mut Vec<String>) -> Tip {
    Tip {
        shape: TipShape::parse(&t.shape).unwrap_or_else(|| {
            notes.push(format!("unknown tip shape {:?}; using cone", t.shape));
            TipShape::Cone
        }),
        point_diameter: t.point_diameter,
        diameter: t.diameter,
        length: t.length,
        penetration: t.penetration,
        break_point: t.break_point,
        angle: t.angle,
    }
}

fn base(b: &BaseSettings, notes: &mut Vec<String>) -> Base {
    Base {
        shape: BaseShape::parse(&b.shape).unwrap_or_else(|| {
            notes.push(format!("unknown base shape {:?}; using cylinder", b.shape));
            BaseShape::Cylinder
        }),
        diameter: b.diameter,
        length: b.length,
        angle: b.angle,
        join_diameter: b.join_diameter,
        join_length: b.join_length,
        join_cone: b.join_cone,
    }
}

impl Params {
    /// Read scene settings; missing parts come from `fallback` (a preset).
    pub fn from_settings(
        s: Option<&SupportSettings>,
        fallback: &SupportSettings,
        notes: &mut Vec<String>,
    ) -> Self {
        let s = s.unwrap_or(fallback);
        let t = s
            .tip
            .as_ref()
            .or(fallback.tip.as_ref())
            .cloned()
            .unwrap_or_default();
        let b = s
            .base
            .as_ref()
            .or(fallback.base.as_ref())
            .cloned()
            .unwrap_or_default();
        let bt = s
            .base_tip
            .as_ref()
            .or(fallback.base_tip.as_ref())
            .cloned()
            .unwrap_or_default();
        let mid = match s.mid_shape.as_deref() {
            None => MidShape::Cylinder,
            Some(m) => MidShape::parse(m).unwrap_or_else(|| {
                notes.push(format!("unknown shaft shape {m:?}; using cylinder"));
                MidShape::Cylinder
            }),
        };
        Self {
            tip: tip(&t, notes),
            base: base(&b, notes),
            base_tip: tip(&bt, notes),
            mid,
            adaptive: s.adaptive_base,
        }
    }
}
