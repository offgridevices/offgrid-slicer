//! The lowest and highest value of every printer, resin and image setting,
//! each defined once: profile validation checks them and the app's fields
//! keep to them.
//!
//! Most resin values start at 0; the maxima are chosen to catch typing
//! mistakes (marked "ours").

use std::ops::RangeInclusive;

/// A setting's allowed values: `min ..= max`, both finite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit {
    pub min: f64,
    pub max: f64,
}

impl Limit {
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    pub fn range(self) -> RangeInclusive<f64> {
        self.min..=self.max
    }

    /// Finite and within the limit.
    pub fn contains(self, v: f64) -> bool {
        v.is_finite() && v >= self.min && v <= self.max
    }

    /// `v` brought within the limit; a value that is not a number
    /// becomes the lowest.
    pub fn clamp(self, v: f64) -> f64 {
        if v.is_nan() {
            self.min
        } else {
            v.clamp(self.min, self.max)
        }
    }

    /// The limit with its maximum lowered to `max` where that is lower
    /// (a limit that depends on another value); never below the minimum.
    pub fn at_most(self, max: f64) -> Self {
        let max = if max.is_finite() {
            max.min(self.max)
        } else {
            self.max
        };
        Self::new(self.min, max.max(self.min))
    }

    /// The limit with its minimum raised to `min` where that is higher;
    /// never above the maximum.
    pub fn at_least(self, min: f64) -> Self {
        let min = if min.is_finite() {
            min.max(self.min)
        } else {
            self.min
        };
        Self::new(min.min(self.max), self.max)
    }
}

// ----- Resin: each stage (bottom and normal layers) ---------------------

/// Layer height, µm. The minimum is 10 µm. Each layer is sampled 0.01 mm
/// below its top (`rs_slice::CLASSIC_SAMPLE_OFFSET_MM`), so a thinner first
/// layer would be sampled under the plate and print nothing. The maximum
/// is ours.
pub const LAYER_HEIGHT_UM: Limit = Limit::new(10.0, 500.0);
/// Exposure, s. The minimum is 0; the maximum is ours. Normal layers need more than 0 (checked apart).
pub const EXPOSURE_S: Limit = Limit::new(0.0, 600.0);
/// A change by height's exposure, s: at least 0.01 (ours).
pub const RANGE_EXPOSURE_S: Limit = Limit::new(0.01, 600.0);
/// Waits and the light-off delay, s: from 0; the maximum is ours.
pub const WAIT_S: Limit = Limit::new(0.0, 600.0);
/// Lift and retract distances, mm: from 0; the maximum is ours.
pub const MOVE_MM: Limit = Limit::new(0.0, 100.0);
/// The second-stage retract, mm: no more than the lift and second lift
/// together, so the platform comes back exactly as far as it went up
/// (the first retract is `lift + lift 2 − retract 2`, never below 0).
pub fn retract2_mm(lift_mm: f64, lift2_mm: f64) -> Limit {
    MOVE_MM.at_most(lift_mm + lift2_mm)
}
/// Lift and retract speeds, mm/min: from 0; the maximum is ours.
pub const SPEED_MM_MIN: Limit = Limit::new(0.0, 10_000.0);
/// UV power, %. At most full power (`min(255, pwm × 2.55)` in the GOO
/// file); the lowest, 1 %, is ours (0 would print nothing).
pub const LIGHT_PCT: Limit = Limit::new(1.0, 100.0);
/// XY size compensation, mm: −2 to 2.
pub const XY_COMPENSATION_MM: Limit = Limit::new(-2.0, 2.0);
/// Grey level of the compensated rim, %: 0 to 100.
pub const GREY_PCT: Limit = Limit::new(0.0, 100.0);

// ----- Resin: the whole profile ------------------------------------------

/// Bottom and transition layer counts: from 0; the maximum is ours.
pub const LAYER_COUNT: Limit = Limit::new(0.0, 1000.0);
/// Where a change by height starts, mm (ours; the app also keeps it
/// within the printer's build height).
pub const FROM_HEIGHT_MM: Limit = Limit::new(0.0, 2000.0);
/// Where the slow section ends, mm (ours; the app also keeps it within the
/// printer's build height).
pub const SLOW_HEIGHT_MM: Limit = Limit::new(0.0, 200.0);
/// Shrinkage scale, % (ours).
pub const SHRINK_PCT: Limit = Limit::new(50.0, 150.0);
/// Bottle price (ours).
pub const PRICE: Limit = Limit::new(0.0, 1e6);
/// Bottle volume, ml (ours).
pub const BOTTLE_ML: Limit = Limit::new(0.001, 1e6);

// ----- Printer -------------------------------------------------------------

/// Screen resolution, px: the GOO file stores it in 16 bits.
pub const RESOLUTION_PX: Limit = Limit::new(1.0, 65_535.0);
/// One screen pixel, µm (ours: catches a size typed in the wrong unit).
pub const PIXEL_UM: Limit = Limit::new(1.0, 1000.0);
/// Printable area and build height, mm (ours).
pub const PRINTER_SIZE_MM: Limit = Limit::new(1.0, 2000.0);

/// The screen mask's grid, cells along each side (ours).
pub const MASK_GRID: Limit = Limit::new(1.0, 64.0);
/// A light meter reading for one mask cell (ours).
pub const MASK_READING: Limit = Limit::new(0.01, 100_000.0);
/// Share of the screen lit above which a tilt-release printer tilts
/// slowly, % (ours).
pub const SLOW_TILT_AREA_PCT: Limit = Limit::new(0.0, 100.0);

// ----- Image settings ------------------------------------------------------

/// Blur, px (ours, 0 = off).
pub const BLUR_PX: Limit = Limit::new(0.0, crate::effects::MAX_BLUR_PX as f64);
/// Grey offset of anti-aliased edges, % (ours).
pub const GREY_OFFSET_PCT: Limit = Limit::new(0.0, 100.0);
/// Solid kept inside every outline, µm (ours).
pub const INTERIOR_WALL_UM: Limit = Limit::new(100.0, 20_000.0);
/// Solid kept under top and over bottom surfaces, µm (ours).
pub const INTERIOR_SKIN_UM: Limit = Limit::new(0.0, 20_000.0);
/// Light inside a dimmed model, %: 0 to 100.
pub const INTERIOR_DIM_PCT: Limit = Limit::new(0.0, 100.0);
/// Thickness of the inside walls, µm (ours).
pub const INFILL_LINE_UM: Limit = Limit::new(100.0, 10_000.0);
/// Distance between the inside walls, µm (ours); also at least the wall
/// thickness plus [`INFILL_GAP_UM`].
pub const INFILL_PITCH_UM: Limit = Limit::new(300.0, 50_000.0);
/// The least room between two inside walls, µm.
pub const INFILL_GAP_UM: f64 = 100.0;

/// The inside walls' spacing for walls `line_um` thick.
pub fn infill_pitch_um(line_um: f64) -> Limit {
    INFILL_PITCH_UM.at_least(line_um + INFILL_GAP_UM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamping_and_dependent_limits() {
        let l = Limit::new(1.0, 5.0);
        assert_eq!(l.clamp(0.0), 1.0);
        assert_eq!(l.clamp(9.0), 5.0);
        assert_eq!(l.clamp(f64::NAN), 1.0);
        assert_eq!(l.clamp(f64::INFINITY), 5.0);
        assert_eq!(l.clamp(f64::NEG_INFINITY), 1.0);
        assert!(l.contains(5.0) && !l.contains(f64::NAN) && !l.contains(5.1));
        assert_eq!(l.at_most(3.0), Limit::new(1.0, 3.0));
        assert_eq!(l.at_most(0.5), Limit::new(1.0, 1.0));
        assert_eq!(l.at_most(f64::NAN), l);
        assert_eq!(l.at_least(2.0), Limit::new(2.0, 5.0));
        assert_eq!(l.at_least(7.0), Limit::new(5.0, 5.0));
        assert_eq!(infill_pitch_um(800.0).min, 900.0);
        assert_eq!(infill_pitch_um(100.0).min, 300.0);
    }
}
