//! How far each support shape setting may go, and what follows when a
//! setting another one is limited by drops.
//!
//! The ranges: a contact no wider than the shaft, a shaft no wider than
//! the base. A value is clamped when it is set, to the
//! limits of the support it is set on; values read from a project or a
//! preset are kept as they are until changed.

use rs_scene::SupportSettings;

/// A shape setting the Support type section shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShapeField {
    /// The tip's end on the model (`tip.pointDiameter`).
    ContactDiameter,
    /// `tip.length`.
    TipLength,
    /// How far the tip reaches into the model (`tip.penetration`).
    ContactDepth,
    /// `tip.breakPoint`.
    BreakPoint,
    /// The foot's break point on a model (`baseTip.breakPoint`).
    FootBreakPoint,
    /// The shaft: `tip.diameter`, `baseTip.diameter` and
    /// `base.joinDiameter` together.
    ShaftDiameter,
    /// The plate base's disc (`base.diameter`).
    BaseDiameter,
}

/// What sets one end of a field's range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// A fixed number.
    Fixed,
    /// The support's shaft diameter.
    Shaft,
    /// The support's base diameter.
    Base,
}

/// A field's range on one support, mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub min: f64,
    pub max: f64,
    /// What sets the top of the range.
    pub max_by: Bound,
}

impl Limits {
    pub fn clamp(&self, v: f64) -> f64 {
        v.clamp(self.min, self.max)
    }
}

/// Fixed ranges: contact diameter, tip length, contact depth, tip and base
/// break points, shaft diameter, base diameter.
const CONTACT_MIN: f64 = 0.01;
const TIP_LENGTH: (f64, f64) = (1.0, 15.0);
const DEPTH: (f64, f64) = (0.0, 10.0);
const BREAK: (f64, f64) = (0.0, 3.0);
const SHAFT: (f64, f64) = (0.3, 30.0);
const BASE: (f64, f64) = (0.01, 30.0);

/// How long a tip must be for its width to show in full: a tip is drawn
/// no wider than 1.75 times its length (contact depth included).
pub const TIP_WIDTH_PER_LENGTH: f64 = 1.75;

impl ShapeField {
    pub const ALL: [Self; 7] = [
        Self::ContactDiameter,
        Self::TipLength,
        Self::ContactDepth,
        Self::BreakPoint,
        Self::FootBreakPoint,
        Self::ShaftDiameter,
        Self::BaseDiameter,
    ];

    /// The value on `s` (`None` when `s` lacks the part).
    pub fn get(self, s: &SupportSettings) -> Option<f64> {
        let tip = s.tip.as_ref();
        Some(match self {
            Self::ContactDiameter => tip?.point_diameter,
            Self::TipLength => tip?.length,
            Self::ContactDepth => tip?.penetration,
            Self::BreakPoint => tip?.break_point,
            Self::FootBreakPoint => s.base_tip.as_ref()?.break_point,
            Self::ShaftDiameter => match tip {
                Some(t) => t.diameter,
                None => s.base.as_ref()?.join_diameter,
            },
            Self::BaseDiameter => s.base.as_ref()?.diameter,
        })
    }

    /// The range on a support shaped as `s`.
    pub fn limits(self, s: &SupportSettings) -> Limits {
        let fixed = |(min, max): (f64, f64)| Limits {
            min,
            max,
            max_by: Bound::Fixed,
        };
        match self {
            Self::ContactDiameter => match Self::ShaftDiameter.get(s) {
                Some(shaft) => Limits {
                    min: CONTACT_MIN,
                    max: shaft.max(CONTACT_MIN),
                    max_by: Bound::Shaft,
                },
                None => fixed((CONTACT_MIN, SHAFT.1)),
            },
            Self::TipLength => fixed(TIP_LENGTH),
            Self::ContactDepth => fixed(DEPTH),
            Self::BreakPoint | Self::FootBreakPoint => fixed(BREAK),
            Self::ShaftDiameter => match Self::BaseDiameter.get(s) {
                // The shaft meets the base inside its disc.
                Some(base) if base < SHAFT.1 => Limits {
                    min: SHAFT.0,
                    max: base.max(SHAFT.0),
                    max_by: Bound::Base,
                },
                _ => fixed(SHAFT),
            },
            Self::BaseDiameter => fixed(BASE),
        }
    }

    /// Set the field to `v` on `s`, clamped to its range there, and let the
    /// settings limited by it follow it down (a thinner base takes the
    /// shaft with it, a thinner shaft the contact). Returns the value set
    /// (`None` when `s` lacks the part).
    pub fn set(self, s: &mut SupportSettings, v: f64) -> Option<f64> {
        let v = self.limits(s).clamp(v);
        match self {
            Self::ContactDiameter => s.tip.as_mut()?.point_diameter = v,
            Self::TipLength => s.tip.as_mut()?.length = v,
            Self::ContactDepth => s.tip.as_mut()?.penetration = v,
            Self::BreakPoint => s.tip.as_mut()?.break_point = v,
            Self::FootBreakPoint => s.base_tip.as_mut()?.break_point = v,
            Self::ShaftDiameter => {
                if s.tip.is_none() && s.base.is_none() && s.base_tip.is_none() {
                    return None;
                }
                if let Some(t) = s.tip.as_mut() {
                    t.diameter = v;
                }
                if let Some(t) = s.base_tip.as_mut() {
                    t.diameter = v;
                }
                if let Some(b) = s.base.as_mut() {
                    b.join_diameter = v;
                }
            }
            Self::BaseDiameter => s.base.as_mut()?.diameter = v,
        }
        follow(self, s);
        Some(v)
    }
}

/// The settings limited by `changed` brought back inside their range on
/// `s` (the contact diameter is capped by the shaft diameter when the
/// shaft changes).
fn follow(changed: ShapeField, s: &mut SupportSettings) {
    let pull = |f: ShapeField, s: &mut SupportSettings| {
        if let Some(v) = f.get(s) {
            let max = f.limits(s).max;
            if v > max {
                f.set(s, max);
            }
        }
    };
    match changed {
        ShapeField::BaseDiameter => pull(ShapeField::ShaftDiameter, s),
        ShapeField::ShaftDiameter => pull(ShapeField::ContactDiameter, s),
        _ => {}
    }
}

/// The widest a tip shaped as `s` is drawn, mm: a tip is drawn no wider
/// than [`TIP_WIDTH_PER_LENGTH`] times its length plus its contact
/// depth (supports standing on another support take that one's width,
/// minis their contact).
pub fn widest_tip_shown(s: &SupportSettings) -> Option<f64> {
    let t = s.tip.as_ref()?;
    Some((t.length + t.penetration) * TIP_WIDTH_PER_LENGTH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SupportPreset;

    fn medium() -> SupportSettings {
        SupportPreset::Medium.settings()
    }

    #[test]
    fn contact_stops_at_the_shaft_and_follows_it_down() {
        let mut s = medium();
        assert_eq!(ShapeField::ContactDiameter.set(&mut s, 3.8), Some(1.3));
        assert_eq!(ShapeField::ShaftDiameter.set(&mut s, 1.0), Some(1.0));
        assert_eq!(ShapeField::ContactDiameter.get(&s), Some(1.0));
        // Raising the shaft leaves the contact where it is.
        ShapeField::ShaftDiameter.set(&mut s, 2.0);
        assert_eq!(ShapeField::ContactDiameter.get(&s), Some(1.0));
        assert_eq!(ShapeField::ContactDiameter.set(&mut s, 0.001), Some(0.01));
    }

    #[test]
    fn a_thinner_base_takes_the_shaft_and_contact_with_it() {
        let mut s = medium();
        ShapeField::ContactDiameter.set(&mut s, 1.3);
        ShapeField::BaseDiameter.set(&mut s, 0.8);
        assert_eq!(ShapeField::ShaftDiameter.get(&s), Some(0.8));
        assert_eq!(s.base.as_ref().unwrap().join_diameter, 0.8);
        assert_eq!(s.base_tip.as_ref().unwrap().diameter, 0.8);
        assert_eq!(ShapeField::ContactDiameter.get(&s), Some(0.8));
        // The shaft keeps its own minimum under a tiny base.
        ShapeField::BaseDiameter.set(&mut s, 0.1);
        assert_eq!(ShapeField::ShaftDiameter.get(&s), Some(0.3));
    }

    #[test]
    fn fixed_ranges_are_kept() {
        let mut s = medium();
        ShapeField::BaseDiameter.set(&mut s, 30.0);
        for (f, lo, hi) in [
            (ShapeField::TipLength, 1.0, 15.0),
            (ShapeField::ContactDepth, 0.0, 10.0),
            (ShapeField::BreakPoint, 0.0, 3.0),
            (ShapeField::FootBreakPoint, 0.0, 3.0),
            (ShapeField::ShaftDiameter, 0.3, 30.0),
            (ShapeField::BaseDiameter, 0.01, 30.0),
        ] {
            assert_eq!(f.set(&mut s, -5.0), Some(lo), "{f:?}");
            assert_eq!(f.set(&mut s, 99.0), Some(hi), "{f:?}");
        }
    }
}
