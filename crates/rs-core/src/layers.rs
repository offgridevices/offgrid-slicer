//! Layer planning and per-layer parameters.

use crate::printer::PrinterProfile;
use crate::resin::{HeightRange, ResinProfile, StageSettings};

/// One planned layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlannedLayer {
    /// 0-based layer index.
    pub index: u32,
    /// Z of the top of the layer above the build plate, millimetres
    /// (rounded to 0.001 mm).
    pub top_z_mm: f64,
    /// Thickness of this layer, millimetres.
    pub height_mm: f64,
}

/// Round to 0.001 mm the way the layer planner does (half away from zero).
pub fn round_um(v_mm: f64) -> f64 {
    (v_mm * 1000.0).round() / 1000.0
}

/// Plan layers up to the highest point of the scene.
///
/// Bottom layers use the bottom layer height until `bottom_layer_count`
/// bottom-layer thicknesses have been stacked; afterwards the normal height is
/// used. Each top Z is rounded to 0.001 mm, and planning continues while the
/// current top is below `highest_z_mm`.
pub fn plan_layers(resin: &ResinProfile, highest_z_mm: f64) -> Vec<PlannedLayer> {
    if highest_z_mm.is_nan() || highest_z_mm <= 0.0 {
        return Vec::new();
    }
    LayerSteps::new(resin).take_while_inclusive(highest_z_mm)
}

/// Plan exactly `count` layers (used when re-deriving parameters for an
/// existing file).
pub fn plan_layer_count(resin: &ResinProfile, count: u32) -> Vec<PlannedLayer> {
    LayerSteps::new(resin).take(count as usize).collect()
}

/// Endless sequence of planned layers following the stepping rule.
struct LayerSteps {
    bottom_h: f64,
    normal_h: f64,
    bottom_stack: f64,
    /// Height ranges `(from, layer height)`, mm, from the first ranged
    /// layer on.
    ranges: Vec<(f64, f64)>,
    first_ranged: u32,
    top: f64,
    index: u32,
}

impl LayerSteps {
    fn new(resin: &ResinProfile) -> Self {
        let bottom_h = round_um((resin.bottom.layer_height_um / 1000.0).max(0.001));
        let normal_h = round_um((resin.normal.layer_height_um / 1000.0).max(0.001));
        Self {
            bottom_h,
            normal_h,
            bottom_stack: f64::from(resin.bottom_layer_count) * bottom_h,
            ranges: resin
                .height_ranges
                .iter()
                .map(|r| (r.from_mm, round_um((r.layer_height_um / 1000.0).max(0.001))))
                .collect(),
            first_ranged: resin.first_ranged_layer(),
            top: 0.0,
            index: 0,
        }
    }
}

impl Iterator for LayerSteps {
    type Item = PlannedLayer;
    fn next(&mut self) -> Option<PlannedLayer> {
        let h = if self.top + self.bottom_h <= self.bottom_stack + 1e-9 {
            self.bottom_h
        } else if self.index >= self.first_ranged {
            self.ranges
                .iter()
                .filter(|r| r.0 <= self.top + 1e-9)
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(self.normal_h, |r| r.1)
        } else {
            self.normal_h
        };
        self.top = round_um(self.top + h);
        let layer = PlannedLayer {
            index: self.index,
            top_z_mm: self.top,
            height_mm: h,
        };
        self.index += 1;
        Some(layer)
    }
}

trait UntilHeight {
    /// Collect layers until one reaches `highest_z_mm` (that layer included).
    fn take_while_inclusive(self, highest_z_mm: f64) -> Vec<PlannedLayer>;
}

impl<I: Iterator<Item = PlannedLayer>> UntilHeight for I {
    fn take_while_inclusive(self, highest_z_mm: f64) -> Vec<PlannedLayer> {
        let mut out = Vec::new();
        for l in self {
            let reached = l.top_z_mm >= highest_z_mm;
            out.push(l);
            if reached {
                break;
            }
        }
        out
    }
}

/// Exposure time for a layer, including the linear bottom→normal transition:
/// transition layer `k` (0-based, after the bottom layers) gets
/// `bottom − (k+1)·(bottom − normal)/T`, so the T-th transition layer equals
/// the normal exposure.
pub fn exposure_for_layer(resin: &ResinProfile, index: u32) -> f64 {
    if index < resin.bottom_layer_count {
        return resin.bottom.exposure_s;
    }
    let k = index - resin.bottom_layer_count;
    let t = resin.transition_layer_count;
    if t > 0 && k < t {
        let step = (resin.bottom.exposure_s - resin.normal.exposure_s) / f64::from(t);
        resin.bottom.exposure_s - f64::from(k + 1) * step
    } else {
        resin.normal.exposure_s
    }
}

/// The height range covering `layer`, if any: bottom and transition
/// layers keep their own settings.
pub fn range_for<'a>(resin: &'a ResinProfile, layer: &PlannedLayer) -> Option<&'a HeightRange> {
    if layer.index < resin.first_ranged_layer() {
        return None;
    }
    resin.range_at(round_um(layer.top_z_mm - layer.height_mm))
}

/// Light intensity as the 0–255 value printers expect.
pub fn pwm_to_byte(percent: f64, printer_forces_max: bool) -> u16 {
    if printer_forces_max {
        return 255;
    }
    (percent * 2.55).round().clamp(0.0, 255.0) as u16
}

/// Motion values for one layer after applying the printer's release rules.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Motion {
    pub lift_mm: f64,
    pub lift_speed_mm_min: f64,
    pub lift2_mm: f64,
    pub lift2_speed_mm_min: f64,
    pub retract_mm: f64,
    pub retract_speed_mm_min: f64,
    pub retract2_mm: f64,
    pub retract2_speed_mm_min: f64,
}

impl Motion {
    /// Resolve the motion for a stage:
    /// * tilt-release printers without explicit lift/retract → no Z moves;
    /// * two-stage values only when two-stage motion is active (always active
    ///   on non-tilt printers);
    /// * without two-stage motion the retract distance equals the lift distance.
    pub fn resolve(printer: &PrinterProfile, resin: &ResinProfile, stage: &StageSettings) -> Self {
        let no_z_moves = printer.tilt_release && !resin.lift_retract_enabled;
        if no_z_moves {
            return Self::default();
        }
        let two_stage = !printer.tilt_release || resin.two_stage_motion;
        Self {
            lift_mm: stage.lift_mm,
            lift_speed_mm_min: stage.lift_speed_mm_min,
            lift2_mm: if two_stage { stage.lift2_mm } else { 0.0 },
            lift2_speed_mm_min: if two_stage {
                stage.lift2_speed_mm_min
            } else {
                0.0
            },
            retract_mm: if two_stage {
                stage.retract_mm
            } else {
                stage.lift_mm
            },
            retract_speed_mm_min: stage.retract_speed_mm_min,
            retract2_mm: if two_stage { stage.retract2_mm } else { 0.0 },
            retract2_speed_mm_min: if two_stage {
                stage.retract2_speed_mm_min
            } else {
                0.0
            },
        }
    }
}

/// Which layers, bottom and normal, would stay on the vat film: on a
/// printer that lifts instead of tilting its vat, those `resin` gives no
/// lift.
pub fn stuck_layers(printer: &PrinterProfile, resin: &ResinProfile) -> [bool; 2] {
    [&resin.bottom, &resin.normal].map(|stage| {
        let m = Motion::resolve(printer, resin, stage);
        !printer.tilt_release && m.lift_mm.max(0.0) + m.lift2_mm.max(0.0) <= 0.0
    })
}

/// Everything a printer file needs to know about one layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerParams {
    pub index: u32,
    pub top_z_mm: f64,
    pub height_mm: f64,
    pub exposure_s: f64,
    pub light_off_delay_s: f64,
    pub wait_before_lift_s: f64,
    pub wait_after_lift_s: f64,
    pub wait_after_retract_s: f64,
    pub motion: Motion,
    /// 0–255.
    pub pwm: u16,
    pub is_bottom: bool,
}

/// The slow section that applies to `layer`: the profile has one, the
/// platform moves in one stage (two-stage motion off), and the layer starts below its height.
fn slow_section_for(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    layer: &PlannedLayer,
) -> Option<crate::resin::SlowSection> {
    let slow = resin.slow_section?;
    let moves = !printer.tilt_release || resin.lift_retract_enabled;
    let one_stage = printer.tilt_release && !resin.two_stage_motion;
    let bottom = layer.top_z_mm - layer.height_mm;
    (moves && one_stage && bottom < slow.height_mm - 1e-9).then_some(slow)
}

/// Derive the parameters for every planned layer.
pub fn layer_params(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    layers: &[PlannedLayer],
) -> Vec<LayerParams> {
    layers
        .iter()
        .map(|l| {
            let ranged = range_for(resin, l).map(|r| r.stage(&resin.normal));
            let stage = ranged
                .as_ref()
                .unwrap_or_else(|| resin.stage_for_layer(l.index));
            let mut p = LayerParams {
                index: l.index,
                top_z_mm: l.top_z_mm,
                height_mm: l.height_mm,
                exposure_s: ranged
                    .as_ref()
                    .map_or_else(|| exposure_for_layer(resin, l.index), |s| s.exposure_s),
                light_off_delay_s: stage.light_off_delay_s,
                wait_before_lift_s: stage.wait_before_lift_s,
                wait_after_lift_s: stage.wait_after_lift_s,
                wait_after_retract_s: stage.wait_after_retract_s,
                motion: Motion::resolve(printer, resin, stage),
                pwm: pwm_to_byte(stage.pwm_percent, false),
                is_bottom: l.index < resin.bottom_layer_count,
            };
            if let Some(slow) = slow_section_for(printer, resin, l) {
                p.motion.lift_mm = slow.lift_mm;
                p.motion.retract_mm = slow.lift_mm;
                p.motion.lift_speed_mm_min = slow.lift_speed_mm_min;
                p.motion.retract_speed_mm_min = slow.retract_speed_mm_min;
                p.light_off_delay_s = slow.light_off_delay_s;
            }
            p
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resin::fixture_abs_like_v3_black_50um as abs_like_v3_black_50um;

    #[test]
    fn a_46_15_mm_print_has_923_layers() {
        // A 923-layer print: top of last layer at 46.15 mm.
        let r = abs_like_v3_black_50um();
        let by_height = plan_layers(&r, 46.15);
        assert_eq!(by_height.len(), 923);
        assert_eq!(by_height.last().unwrap().top_z_mm, 46.15);
        assert_eq!(plan_layer_count(&r, 923), by_height);
    }

    #[test]
    fn height_ranges_change_layers_and_exposure() {
        let mut r = abs_like_v3_black_50um();
        let base = plan_layers(&r, 6.0);
        r.height_ranges = vec![
            crate::HeightRange {
                from_mm: 4.0,
                layer_height_um: 100.0,
                exposure_s: 3.5,
                changes: Default::default(),
            },
            crate::HeightRange {
                from_mm: 2.0,
                layer_height_um: 25.0,
                exposure_s: 1.5,
                changes: Default::default(),
            },
        ];
        let layers = plan_layers(&r, 6.0);
        let params = layer_params(&crate::PrinterProfile::elegoo_saturn_4_ultra(), &r, &layers);
        for (l, p) in layers.iter().zip(&params) {
            let bottom = round_um(l.top_z_mm - l.height_mm);
            let (h, e) = if l.index < r.first_ranged_layer() || bottom < 2.0 - 1e-9 {
                (l.height_mm, exposure_for_layer(&r, l.index))
            } else if bottom < 4.0 - 1e-9 {
                (0.025, 1.5)
            } else {
                (0.1, 3.5)
            };
            assert!(
                (l.height_mm - h).abs() < 1e-9 && (p.exposure_s - e).abs() < 1e-9,
                "{l:?} {p:?}"
            );
        }
        // Layers stack without gaps, to the top.
        for w in layers.windows(2) {
            assert!((round_um(w[0].top_z_mm + w[1].height_mm) - w[1].top_z_mm).abs() < 1e-9);
        }
        assert!(layers.last().unwrap().top_z_mm >= 6.0);
        // Thinner layers from 2 to 4 mm, thicker above: 80 + 20 instead of 80 layers there.
        assert_eq!(layers.len(), base.len() - 40 + 80 - 40 + 20);
        // The time estimate follows the ranged exposures.
        let plain = crate::time::print_time_s(&abs_like_v3_black_50um(), &layers);
        assert!(crate::time::print_time_s(&r, &layers) != plain);
        // Saved and read back.
        let back = ResinProfile::from_json(std::path::Path::new("r.json"), &r.to_json()).unwrap();
        assert_eq!(back.height_ranges, r.height_ranges);
    }

    #[test]
    fn height_ranges_change_other_settings_too() {
        use crate::RangeSetting as S;
        let printer = crate::PrinterProfile::elegoo_saturn_4_ultra();
        let mut r = abs_like_v3_black_50um();
        r.lift_retract_enabled = true;
        r.two_stage_motion = true;
        r.normal.balance_retract();
        let changes = [
            (S::Lift, 9.0),
            (S::LiftSpeed, 30.0),
            (S::RetractSpeed, 90.0),
            (S::RestAfterLift, 2.5),
            (S::LightIntensity, 60.0),
        ];
        r.height_ranges = vec![crate::HeightRange {
            from_mm: 3.0,
            layer_height_um: r.normal.layer_height_um,
            exposure_s: r.normal.exposure_s,
            changes: changes.into_iter().collect(),
        }];
        let layers = plan_layers(&r, 6.0);
        let params = layer_params(&printer, &r, &layers);
        for (l, p) in layers.iter().zip(&params) {
            let ranged = l.index >= r.first_ranged_layer() && l.top_z_mm - l.height_mm > 3.0 - 1e-9;
            let stage = r.stage_for_layer(l.index);
            let want = if ranged {
                (9.0, 30.0, 2.5, pwm_to_byte(60.0, false))
            } else {
                (
                    stage.lift_mm,
                    stage.lift_speed_mm_min,
                    stage.wait_after_lift_s,
                    pwm_to_byte(stage.pwm_percent, false),
                )
            };
            let m = &p.motion;
            assert_eq!(
                (m.lift_mm, m.lift_speed_mm_min, p.wait_after_lift_s, p.pwm),
                want,
                "{l:?}"
            );
            // The platform still comes back as far as it went up.
            let up = m.lift_mm + m.lift2_mm;
            assert!((up - m.retract_mm - m.retract2_mm).abs() < 1e-9, "{p:?}");
        }
        // Slower lifts and longer rests take longer.
        let plain = abs_like_v3_black_50um();
        assert!(
            crate::time::print_time_s(&r, &layers) > crate::time::print_time_s(&plain, &layers)
        );
        // Saved by the settings' own names and read back.
        let json = r.to_json();
        assert!(json.contains("\"lift_speed_mm_min\": 30"), "{json}");
        let back = ResinProfile::from_json(std::path::Path::new("r.json"), &json).unwrap();
        assert_eq!(back.height_ranges, r.height_ranges);
        for k in S::ALL {
            assert_eq!(serde_json::to_value(k).unwrap(), k.key());
        }
        // A change out of its bounds is reported where it is.
        r.height_ranges[0].changes.insert(S::LiftSpeed, 0.0);
        let e = r.validate().unwrap_err().to_string();
        assert!(e.contains("height_ranges[0].lift_speed_mm_min"), "{e}");
    }

    #[test]
    fn transition_ramp() {
        let r = abs_like_v3_black_50um();
        let e: Vec<f64> = (0..12).map(|i| exposure_for_layer(&r, i)).collect();
        assert_eq!(&e[..4], &[25.0; 4]);
        assert!((e[4] - 21.358_333).abs() < 1e-5);
        assert!((e[9] - 3.15).abs() < 1e-12);
        assert_eq!(e[10], 3.15);
    }

    #[test]
    fn tilt_printer_has_no_z_moves_by_default() {
        let p = PrinterProfile::elegoo_saturn_4_ultra();
        let r = abs_like_v3_black_50um();
        assert_eq!(Motion::resolve(&p, &r, &r.bottom), Motion::default());
        let mut r2 = r.clone();
        r2.lift_retract_enabled = true;
        let m = Motion::resolve(&p, &r2, &r2.bottom);
        assert_eq!((m.lift_mm, m.retract2_mm), (3.0, 3.0));
    }

    #[test]
    fn a_tilt_profile_leaves_the_layers_stuck_on_a_printer_that_lifts() {
        let r = abs_like_v3_black_50um();
        let tilt = PrinterProfile::elegoo_saturn_4_ultra();
        assert_eq!(stuck_layers(&tilt, &r), [false, false]);
        let mut lifts = tilt.clone();
        lifts.tilt_release = false;
        // Only its bottom layers lift.
        assert_eq!(stuck_layers(&lifts, &r), [false, true]);
    }

    #[test]
    fn slow_section_covers_the_first_layers_of_one_stage_moves() {
        let p = PrinterProfile::elegoo_saturn_4_ultra();
        let mut r = abs_like_v3_black_50um();
        r.lift_retract_enabled = true;
        r.two_stage_motion = false;
        r.slow_section = Some(crate::resin::SlowSection {
            height_mm: 1.0,
            lift_mm: 7.0,
            lift_speed_mm_min: 20.0,
            retract_speed_mm_min: 40.0,
            light_off_delay_s: 2.5,
        });
        let layers = plan_layers(&r, 2.0);
        let params = layer_params(&p, &r, &layers);
        // 50 µm layers: those starting below 1 mm are the first 20.
        let slow: Vec<bool> = params.iter().map(|l| l.motion.lift_mm == 7.0).collect();
        assert!(slow[..20].iter().all(|&s| s), "{slow:?}");
        assert!(slow[20..].iter().all(|&s| !s), "{slow:?}");
        let first = params[0];
        assert_eq!(
            (
                first.motion.retract_mm,
                first.motion.lift_speed_mm_min,
                first.motion.retract_speed_mm_min,
                first.light_off_delay_s
            ),
            (7.0, 20.0, 40.0, 2.5)
        );
        // Two-stage motion, or no platform moves: no slow section.
        r.two_stage_motion = true;
        assert!(
            layer_params(&p, &r, &layers)
                .iter()
                .all(|l| l.motion.lift_mm != 7.0)
        );
        r.two_stage_motion = false;
        r.lift_retract_enabled = false;
        assert!(
            layer_params(&p, &r, &layers)
                .iter()
                .all(|l| l.motion.lift_mm == 0.0)
        );
    }

    #[test]
    fn pwm_rounding() {
        assert_eq!(pwm_to_byte(100.0, false), 255);
        // 50 × 2.55 is 127.4999… in binary floating point, so rounding gives
        // 127.
        assert_eq!(pwm_to_byte(50.0, false), 127);
        assert_eq!(pwm_to_byte(80.0, false), 204);
        assert_eq!(pwm_to_byte(0.0, false), 0);
    }
}
