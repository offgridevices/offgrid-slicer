//! Print-time estimate for Chitu "V4"-style formats (GOO V3/V5, CTB v4, PRZ),
//! the estimate these printers' files carry, including its quirks:
//!
//! * waits always come from the *normal*-layer settings, also for bottom
//!   layers, and each wait counts at least 0.4 s (or, in light-off mode, the
//!   light-off delay counts at least 1.2 s);
//! * moves are timed from the raw profile values, so tilt-release printers
//!   still count the bottom-layer lift/retract moves even though the file
//!   tells the printer not to do them;
//! * the exposure ramp spans `T + 1` layers with factor `1 − (k+1)/(T+1)`,
//!   unlike the `T`-layer ramp written into the file.
//!
//! [`printer_time`] is a second estimate that follows what the file actually
//! tells the printer to do, layer by layer (see its documentation).

use crate::layers::{LayerParams, PlannedLayer};
use crate::resin::{ResinProfile, StageSettings};

/// Time for a move of `distance_mm` at `speed_mm_min`, in milliseconds (0 if the speed is 0).
pub fn travel_ms(speed_mm_min: f64, distance_mm: f64) -> f64 {
    if speed_mm_min > 0.0 {
        (60.0 / speed_mm_min * distance_mm * 1000.0).abs()
    } else {
        0.0
    }
}

/// Estimated time of one layer in milliseconds.
pub fn layer_time_ms(resin: &ResinProfile, index: u32) -> f64 {
    layer_time_with(resin, index, &resin.normal)
}

/// [`layer_time_ms`] with `n` as the normal-layer settings (a height
/// range's).
fn layer_time_with(resin: &ResinProfile, index: u32, n: &StageSettings) -> f64 {
    let bottom_n = resin.bottom_layer_count;
    let t = resin.transition_layer_count;
    let is_bottom = index < bottom_n;
    let in_transition = t > 0 && index >= bottom_n && index <= bottom_n + t;
    let pct = if in_transition {
        1.0 - f64::from(index - bottom_n + 1) / f64::from(t + 1)
    } else {
        1.0
    };
    let b = &resin.bottom;
    let mut exposure_ms = if is_bottom {
        b.exposure_s
    } else {
        n.exposure_s
    } * 1000.0;
    if in_transition {
        exposure_ms += (b.exposure_s - n.exposure_s) * 1000.0 * pct;
    }
    let stage: &StageSettings = if is_bottom { b } else { n };
    // Two-stage motion is always on for these formats.
    let travel = travel_ms(stage.lift_speed_mm_min, stage.lift_mm)
        + travel_ms(stage.lift2_speed_mm_min, stage.lift2_mm)
        + travel_ms(stage.retract_speed_mm_min, stage.retract_mm)
        + travel_ms(stage.retract2_speed_mm_min, stage.retract2_mm);
    let wait = if resin.wait_mode_is_light_off_delay {
        (stage.light_off_delay_s * 1000.0).max(1200.0)
    } else {
        (n.wait_after_lift_s.max(0.4)
            + n.wait_after_retract_s.max(0.4)
            + n.wait_before_lift_s.max(0.4))
            * 1000.0
    };
    if resin.wait_mode_is_light_off_delay {
        exposure_ms + wait.max(travel)
    } else {
        exposure_ms + wait + travel
    }
}

/// Estimated print time in whole seconds, as written into file headers.
pub fn print_time_s(resin: &ResinProfile, layers: &[PlannedLayer]) -> u32 {
    let total_ms: f64 = layers
        .iter()
        .map(|l| match crate::layers::range_for(resin, l) {
            Some(r) => layer_time_with(resin, l.index, &r.stage(&resin.normal)),
            None => layer_time_ms(resin, l.index),
        })
        .sum();
    (total_ms / 1000.0).floor().max(0.0) as u32
}

/// Where the time of a print goes, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PrintTimeBreakdown {
    /// UV exposure.
    pub exposure_s: f64,
    /// Light-off delays and the three rest times.
    pub waits_s: f64,
    /// Lift and retract moves (both stages).
    pub moves_s: f64,
}

impl PrintTimeBreakdown {
    pub fn total_s(&self) -> f64 {
        self.exposure_s + self.waits_s + self.moves_s
    }
}

/// Print time from the per-layer values written into the file: each layer's
/// own exposure (the ramp as written), its light-off delay and three rest
/// times (bottom values on bottom layers), and the four lift/retract moves
/// after the printer's rules ([`crate::Motion::resolve`]: no Z moves on a
/// tilt-release printer unless lift/retract is enabled, a single stage when
/// two-stage motion is off). Moves run at constant speed (acceleration is
/// not modelled) and the vat tilt of tilt-release printers is not timed,
/// so for those printers this is a lower bound.
pub fn printer_time(params: &[LayerParams]) -> PrintTimeBreakdown {
    let mut t = PrintTimeBreakdown::default();
    for p in params {
        let m = &p.motion;
        t.exposure_s += p.exposure_s;
        t.waits_s += p.light_off_delay_s
            + p.wait_before_lift_s
            + p.wait_after_lift_s
            + p.wait_after_retract_s;
        t.moves_s += (travel_ms(m.lift_speed_mm_min, m.lift_mm)
            + travel_ms(m.lift2_speed_mm_min, m.lift2_mm)
            + travel_ms(m.retract_speed_mm_min, m.retract_mm)
            + travel_ms(m.retract2_speed_mm_min, m.retract2_mm))
            / 1000.0;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::plan_layer_count;
    use crate::resin::fixture_abs_like_v3_black_50um;

    #[test]
    fn a_923_layer_print_takes_4745_8_s() {
        // Expected: 4745 s in the header (4 745 800 ms).
        let r = fixture_abs_like_v3_black_50um();
        let layers = plan_layer_count(&r, 923);
        let ms: f64 = layers.iter().map(|l| layer_time_ms(&r, l.index)).sum();
        assert!((ms - 4_745_800.0).abs() < 1e-3, "{ms}");
        assert_eq!(print_time_s(&r, &layers), 4745);
    }

    #[test]
    fn printer_time_follows_the_file() {
        use crate::printer::PrinterProfile;
        let p = PrinterProfile::elegoo_saturn_4_ultra();
        let mut r = fixture_abs_like_v3_black_50um();
        let layers = plan_layer_count(&r, 923);
        let t = printer_time(&crate::layers::layer_params(&p, &r, &layers));
        // Exposures as written: 4×25 + ramp (21.358…6.792) + 913×3.15.
        let ramp: f64 = (0..6)
            .map(|k| 25.0 - f64::from(k + 1) * (25.0 - 3.15) / 6.0)
            .sum();
        assert!((t.exposure_s - (100.0 + ramp + 913.0 * 3.15)).abs() < 1e-6);
        // Bottom layers rest 3 s, the others 1 s; tilt release: no Z moves.
        assert!((t.waits_s - (4.0 * 3.0 + 919.0)).abs() < 1e-9);
        assert_eq!(t.moves_s, 0.0);
        // With lift/retract enabled the bottom 3 mm up + 3 mm down at 60 mm/min count.
        r.lift_retract_enabled = true;
        let t = printer_time(&crate::layers::layer_params(&p, &r, &layers));
        assert!((t.moves_s - 4.0 * 6.0).abs() < 1e-9);
        // Two-stage off: retract mirrors the lift distance at the retract speed (0 here).
        r.two_stage_motion = false;
        let t = printer_time(&crate::layers::layer_params(&p, &r, &layers));
        assert!((t.moves_s - 4.0 * 3.0).abs() < 1e-9);
    }

    #[test]
    fn zero_speed_means_no_move_time() {
        assert_eq!(travel_ms(0.0, 5.0), 0.0);
        assert_eq!(travel_ms(60.0, 3.0), 3000.0);
    }
}
