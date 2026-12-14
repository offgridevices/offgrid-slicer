//! Resin (print) profile: exposure, motion, size compensation and price.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Settings for one class of layers (bottom/"burn" layers or normal layers).
///
/// Naming follows the physical sequence of one layer: expose → wait → lift →
/// wait → retract → wait → (next exposure).
///
/// When saved as JSON, missing fields take their values so older
/// files keep loading; unknown fields are rejected so a printer file cannot be
/// mistaken for a resin file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StageSettings {
    /// Layer thickness in micrometres.
    pub layer_height_um: f64,
    /// UV exposure time in seconds.
    pub exposure_s: f64,
    /// Light-off delay in seconds.
    pub light_off_delay_s: f64,
    /// Wait after exposure, before lifting.
    pub wait_before_lift_s: f64,
    /// Wait after lifting.
    pub wait_after_lift_s: f64,
    /// Wait after retracting, before the next exposure.
    pub wait_after_retract_s: f64,
    /// First-stage lift distance, mm.
    pub lift_mm: f64,
    /// First-stage lift speed, mm/min.
    pub lift_speed_mm_min: f64,
    /// Second-stage lift distance, mm.
    pub lift2_mm: f64,
    /// Second-stage lift speed, mm/min.
    pub lift2_speed_mm_min: f64,
    /// First-stage retract distance, mm.
    pub retract_mm: f64,
    /// First-stage retract speed, mm/min.
    pub retract_speed_mm_min: f64,
    /// Second-stage retract distance, mm.
    pub retract2_mm: f64,
    /// Second-stage retract speed, mm/min.
    pub retract2_speed_mm_min: f64,
    /// Light intensity in percent, 0–100.
    pub pwm_percent: f64,
    /// XY size compensation in millimetres: positive grows every contour
    /// outward, negative shrinks it. The bottom-stage
    /// value is the elephant-foot compensation; transition layers ramp from
    /// the bottom value to the normal one (see
    /// [`ResinProfile::xy_compensation_for_layer`]).
    pub xy_compensation_mm: f64,
    /// When shrinking with [`ResinProfile::compensation_use_grey`] on, the
    /// removed rim is dimmed to this grey level (percent of full light)
    /// instead of switched off.
    pub compensation_grey_pct: f64,
}

impl Default for StageSettings {
    /// Blank-profile values: 50 µm, no exposure, no moves, full light.
    fn default() -> Self {
        Self {
            layer_height_um: 50.0,
            exposure_s: 0.0,
            light_off_delay_s: 0.0,
            wait_before_lift_s: 0.0,
            wait_after_lift_s: 0.0,
            wait_after_retract_s: 0.0,
            lift_mm: 0.0,
            lift_speed_mm_min: 0.0,
            lift2_mm: 0.0,
            lift2_speed_mm_min: 0.0,
            retract_mm: 0.0,
            retract_speed_mm_min: 0.0,
            retract2_mm: 0.0,
            retract2_speed_mm_min: 0.0,
            pwm_percent: 100.0,
            xy_compensation_mm: 0.0,
            compensation_grey_pct: 0.0,
        }
    }
}

impl StageSettings {
    /// Total lift distance (both stages), mm.
    pub fn total_lift_mm(&self) -> f64 {
        self.lift_mm + self.lift2_mm
    }

    /// Total retract distance (both stages), mm.
    pub fn total_retract_mm(&self) -> f64 {
        self.retract_mm + self.retract2_mm
    }

    /// Set the first-stage retract so the platform comes back exactly as far
    /// as it went up: `retract = lift + lift2 − retract2`, never negative.
    /// Applied whenever a lift or second-stage retract value is edited.
    pub fn balance_retract(&mut self) {
        self.retract_mm = (self.lift_mm + self.lift2_mm - self.retract2_mm).max(0.0);
    }
}

/// A resin profile as used for slicing.
///
/// JSON files use the field names below; missing fields take the values of
/// [`ResinProfile::default`] (the Saturn 4 Ultra default profile).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResinProfile {
    pub brand: String,
    /// The resin's product name, e.g. "ABS-Like V3".
    pub name: String,
    pub color: String,
    /// A note; written in brackets after the name in file headers, but it
    /// is not part of the profile's [`identity`](Self::identity).
    pub comment: String,
    /// The printer these settings are for (its profile name); empty when
    /// unknown, as in profiles saved before printers were recorded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub printer: String,
    /// Set once a print came out well with these settings: from then on
    /// they stay as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proven: Option<Proven>,
    /// Profile is an official/vendor profile (marked with a crown).
    pub official: bool,
    /// Number of bottom ("burn") layers.
    pub bottom_layer_count: u32,
    /// Number of transition layers whose exposure ramps from bottom to normal.
    pub transition_layer_count: u32,
    /// Bottom-layer settings.
    pub bottom: StageSettings,
    /// Normal-layer settings.
    pub normal: StageSettings,
    /// On tilt-release printers, also perform Z lift/retract moves.
    pub lift_retract_enabled: bool,
    /// Two-stage (TSMC) motion is enabled.
    pub two_stage_motion: bool,
    /// Waits are a single light-off delay instead of three rest times.
    pub wait_mode_is_light_off_delay: bool,
    /// Resin price per `price_unit_ml` millilitres.
    pub price: f64,
    /// Volume the price refers to, in millilitres.
    pub price_unit_ml: f64,
    /// Currency code, e.g. "USD" (at most 8 bytes: the GOO header field size).
    pub currency: String,
    /// Scale along X in percent applied to the scene before slicing, to
    /// compensate resin shrinkage (100 = none).
    pub shrink_x_pct: f64,
    /// Scale along Y in percent.
    pub shrink_y_pct: f64,
    /// Scale along Z in percent.
    pub shrink_z_pct: f64,
    /// Dim the rim removed by a negative XY compensation to the stage's
    /// `compensation_grey_pct` instead of switching it off.
    pub compensation_use_grey: bool,
    /// Also apply XY compensation to supports and rafts.
    pub compensate_supports: bool,
    /// Gentler moves for the first layers; used only when
    /// the platform moves in one stage.
    pub slow_section: Option<SlowSection>,
    /// Layer height, exposure and any other normal-layer setting from a
    /// height upward, each until the next range (finer detail higher up,
    /// thicker layers through a plain middle, gentler lifts where the
    /// model is widest).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub height_ranges: Vec<HeightRange>,
    /// How well the resin holds on its supports (Standard unless the
    /// person picks another): automatic supports and the support check
    /// count each tip as holding this much ([`SupportHold::factor`]).
    #[serde(default, skip_serializing_if = "SupportHold::is_standard")]
    pub support_hold: SupportHold,
}

/// How well a resin holds on its supports, as a class the person picks.
/// The factors are this app's own cautious estimates, not any resin
/// maker's figures: makers publish tensile strength and elongation for
/// fully cured parts, not for a freshly printed support tip, so no
/// maker's number is turned into a class here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SupportHold {
    /// Most resins, and the cheap ones: tips hold as the app has always
    /// counted them.
    #[default]
    Standard,
    /// Tough, ABS-like and engineering resins that bend rather than
    /// snap: each tip counted as holding half as much again.
    Tough,
    /// Flexible and elastic resins: soft tips that stretch, counted as
    /// holding a quarter less.
    Flexible,
}

impl SupportHold {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Tough, Self::Flexible];

    /// What a tip holds, as a share of a standard resin's tip.
    pub fn factor(self) -> f64 {
        match self {
            Self::Standard => 1.0,
            Self::Tough => 1.5,
            Self::Flexible => 0.75,
        }
    }

    /// Its name, as the app shows it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Tough => "Tough",
            Self::Flexible => "Flexible",
        }
    }

    pub fn is_standard(&self) -> bool {
        *self == Self::Standard
    }
}

/// A print that came out well with a resin profile's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proven {
    /// Day of the good print, `YYYY-MM-DD`.
    pub on: String,
    /// The print file, when known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub print: String,
}

/// Settings for normal layers starting at or above a height.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeightRange {
    pub from_mm: f64,
    pub layer_height_um: f64,
    pub exposure_s: f64,
    /// Other normal-layer settings this range changes; the rest stay the normal layers'.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub changes: BTreeMap<RangeSetting, f64>,
}

impl HeightRange {
    /// A range from `from_mm` up with `other`'s normal-layer settings where
    /// they differ from `normal` (to take another resin from a height
    /// up), changing only settings `keep` lets through.
    pub fn taking(
        from_mm: f64,
        normal: &StageSettings,
        other: &StageSettings,
        keep: impl Fn(RangeSetting) -> bool,
    ) -> Self {
        Self {
            from_mm,
            layer_height_um: other.layer_height_um,
            exposure_s: other.exposure_s,
            changes: RangeSetting::ALL
                .into_iter()
                .filter(|&k| keep(k) && k.value(other) != k.value(normal))
                .map(|k| (k, k.value(other)))
                .collect(),
        }
    }

    /// The normal-layer settings `normal` with this range's changes. When
    /// a move the retract depends on changed, the retract is balanced
    /// again so the platform still comes back as far as it went up.
    pub fn stage(&self, normal: &StageSettings) -> StageSettings {
        let mut s = normal.clone();
        s.layer_height_um = self.layer_height_um;
        s.exposure_s = self.exposure_s;
        for (&k, &v) in &self.changes {
            *k.value_mut(&mut s) = v;
        }
        if self.changes.keys().any(|k| k.moves_retract()) {
            s.balance_retract();
        }
        s
    }
}

/// A normal-layer setting a can change besides its layer
/// height and exposure, saved by its field name. The
/// first-stage retract distance is not one: it follows the lifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RangeSetting {
    #[serde(rename = "light_off_delay_s")]
    LightOffDelay,
    #[serde(rename = "wait_before_lift_s")]
    RestBeforeLift,
    #[serde(rename = "wait_after_lift_s")]
    RestAfterLift,
    #[serde(rename = "wait_after_retract_s")]
    RestAfterRetract,
    #[serde(rename = "lift_mm")]
    Lift,
    #[serde(rename = "lift_speed_mm_min")]
    LiftSpeed,
    #[serde(rename = "lift2_mm")]
    Lift2,
    #[serde(rename = "lift2_speed_mm_min")]
    Lift2Speed,
    #[serde(rename = "retract_speed_mm_min")]
    RetractSpeed,
    #[serde(rename = "retract2_mm")]
    Retract2,
    #[serde(rename = "retract2_speed_mm_min")]
    Retract2Speed,
    #[serde(rename = "pwm_percent")]
    LightIntensity,
}

impl RangeSetting {
    pub const ALL: [Self; 12] = [
        Self::LightOffDelay,
        Self::RestBeforeLift,
        Self::RestAfterLift,
        Self::RestAfterRetract,
        Self::Lift,
        Self::LiftSpeed,
        Self::Lift2,
        Self::Lift2Speed,
        Self::RetractSpeed,
        Self::Retract2,
        Self::Retract2Speed,
        Self::LightIntensity,
    ];

    /// The field it changes, as saved.
    pub fn key(self) -> &'static str {
        match self {
            Self::LightOffDelay => "light_off_delay_s",
            Self::RestBeforeLift => "wait_before_lift_s",
            Self::RestAfterLift => "wait_after_lift_s",
            Self::RestAfterRetract => "wait_after_retract_s",
            Self::Lift => "lift_mm",
            Self::LiftSpeed => "lift_speed_mm_min",
            Self::Lift2 => "lift2_mm",
            Self::Lift2Speed => "lift2_speed_mm_min",
            Self::RetractSpeed => "retract_speed_mm_min",
            Self::Retract2 => "retract2_mm",
            Self::Retract2Speed => "retract2_speed_mm_min",
            Self::LightIntensity => "pwm_percent",
        }
    }

    pub fn value_mut(self, s: &mut StageSettings) -> &mut f64 {
        match self {
            Self::LightOffDelay => &mut s.light_off_delay_s,
            Self::RestBeforeLift => &mut s.wait_before_lift_s,
            Self::RestAfterLift => &mut s.wait_after_lift_s,
            Self::RestAfterRetract => &mut s.wait_after_retract_s,
            Self::Lift => &mut s.lift_mm,
            Self::LiftSpeed => &mut s.lift_speed_mm_min,
            Self::Lift2 => &mut s.lift2_mm,
            Self::Lift2Speed => &mut s.lift2_speed_mm_min,
            Self::RetractSpeed => &mut s.retract_speed_mm_min,
            Self::Retract2 => &mut s.retract2_mm,
            Self::Retract2Speed => &mut s.retract2_speed_mm_min,
            Self::LightIntensity => &mut s.pwm_percent,
        }
    }

    /// Its value in `s`.
    pub fn value(self, s: &StageSettings) -> f64 {
        *self.value_mut(&mut s.clone())
    }

    /// The setting is one the first-stage retract is balanced against.
    fn moves_retract(self) -> bool {
        matches!(self, Self::Lift | Self::Lift2 | Self::Retract2)
    }
}

impl ResinProfile {
    /// The height range covering a layer whose bottom is at `bottom_mm`
    /// (the highest one starting at or below it).
    pub fn range_at(&self, bottom_mm: f64) -> Option<&HeightRange> {
        self.height_ranges
            .iter()
            .filter(|r| r.from_mm <= bottom_mm + 1e-9)
            .max_by(|a, b| a.from_mm.total_cmp(&b.from_mm))
    }

    /// Index of the first layer height ranges may change (bottom and
    /// transition layers keep their own settings).
    pub fn first_ranged_layer(&self) -> u32 {
        self.bottom_layer_count + self.transition_layer_count
    }
}

/// Lift and retract settings for the layers that start below a height
/// (the slow section; it can also be used to go faster).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlowSection {
    /// Layers whose bottom is below this, mm.
    pub height_mm: f64,
    /// Lift (and retract) distance, mm.
    pub lift_mm: f64,
    /// Lift speed, mm/min.
    pub lift_speed_mm_min: f64,
    /// Retract speed, mm/min.
    pub retract_speed_mm_min: f64,
    /// Light-off delay, seconds.
    pub light_off_delay_s: f64,
}

impl Default for SlowSection {
    /// The first 3 mm at half the default speeds, lifting 6 mm.
    fn default() -> Self {
        Self {
            height_mm: 3.0,
            lift_mm: 6.0,
            lift_speed_mm_min: 30.0,
            retract_speed_mm_min: 75.0,
            light_off_delay_s: 1.0,
        }
    }
}

impl Default for ResinProfile {
    fn default() -> Self {
        Self::elegoo_saturn_4_ultra_default()
    }
}

/// XY compensation for one layer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct XyCompensation {
    /// Offset of every contour in millimetres (positive grows).
    pub offset_mm: f64,
    /// Grey level (0–1) for the rim removed by a negative offset; 0 switches
    /// it off.
    pub rim_grey: f64,
}

impl XyCompensation {
    pub fn is_none(&self) -> bool {
        self.offset_mm == 0.0
    }
}

impl ResinProfile {
    /// The resin's name as print file headers carry it:
    /// `"<brand> <name> <color> <height>um <crown?> <(comment)?>"`.
    pub fn header_name(&self) -> String {
        let mut s = if self.brand == self.name && self.name == self.color {
            format!("{} ", self.brand)
        } else {
            format!("{} {} {} ", self.brand, self.name, self.color)
        };
        s.push_str(&format!("{}um", format_number(self.normal.layer_height_um)));
        s.push(' ');
        if self.official {
            s.push('♕');
        }
        s.push(' ');
        if !self.comment.is_empty() {
            s.push_str(&format!(" ({})", self.comment));
        }
        s
    }

    /// What the profile is: brand, resin, colour and layer height, and the
    /// printer when known, e.g. "Elegoo ABS-Like V3 Black 50 µm, Elegoo
    /// Saturn 4 Ultra". One profile per identity: the comment is a note,
    /// not part of the name, so settings are never kept under a variant
    /// name.
    pub fn identity(&self) -> String {
        let words: Vec<&str> = if self.brand == self.name && self.name == self.color {
            vec![self.brand.trim()]
        } else {
            vec![self.brand.trim(), self.name.trim(), self.color.trim()]
        };
        let mut s = words
            .into_iter()
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        s.push_str(&format!(
            " {} µm",
            format_number(self.normal.layer_height_um)
        ));
        if !self.printer.trim().is_empty() {
            s.push_str(&format!(", {}", self.printer.trim()));
        }
        s
    }

    /// The printer this profile is set up for, when it names one other
    /// than `printer`: its exposures may be wrong there.
    pub fn other_printer(&self, printer: &str) -> Option<&str> {
        let own = self.printer.trim();
        (!own.is_empty() && own != printer.trim()).then_some(own)
    }

    /// The default profile for the Elegoo Saturn 4 Ultra at 50 µm
    /// (bottom 4 × 25 s, normal 2 s, 6 transition layers, tilt release with
    /// a 3 mm bottom lift used only when lift/retract is enabled).
    pub fn elegoo_saturn_4_ultra_default() -> Self {
        let mut r = fixture_abs_like_v3_black_50um();
        r.brand = "Default".into();
        r.name = "Default".into();
        r.color = "Default".into();
        r.normal.exposure_s = 2.0;
        r
    }

    /// Elegoo's recommended settings for its ABS-Like Resin 3.0, Black, on
    /// the Saturn 4 Ultra, from Elegoo's resin settings page
    /// (wiki.elegoo.com/en/resin-settings): 0.05 mm layers, bottom
    /// exposure 30–35 s and normal 2.5–3 s (the profile takes the middle
    /// of each, the note keeps the ranges) and a 1 s rest after the
    /// retract. Elegoo gives no lift or retract for it ("/"): the tilt
    /// printer's own release. Elegoo gives no bottom or transition layer
    /// count: 4 and 6 as the default profile, which the note says are not
    /// Elegoo's.
    pub fn elegoo_abs_like_3_black_saturn_4_ultra() -> Self {
        let mut r = fixture_abs_like_v3_black_50um();
        r.name = "ABS-Like Resin 3.0".into();
        r.comment = ELEGOO_ABS_LIKE_3_NOTE.into();
        r.official = true;
        r.bottom_layer_count = 4;
        r.transition_layer_count = 6;
        r.bottom.exposure_s = 32.5;
        r.normal.exposure_s = 2.75;
        for s in [&mut r.bottom, &mut r.normal] {
            s.layer_height_um = 50.0;
            s.wait_after_retract_s = 1.0;
        }
        r.lift_retract_enabled = false;
        r
    }

    /// Phrozen's recommended settings for its Aqua 8K Resin, Gray, on
    /// `printer`, from Phrozen's resin profile page for it (measured at
    /// 25 °C and 75 % humidity). Where Phrozen gives a range the profile
    /// takes its middle, and `note` keeps the range. Every printer: 0.05 mm
    /// layers, 8 mm lifts at 60 mm/min and 8 mm retracts at 150 mm/min,
    /// bottom and normal, and Chitubox's "resting time" mode with only a
    /// rest after the retract. The other waits and the light intensity are
    /// not given by Phrozen: no wait, and full light, as other slicers
    /// write for these printers.
    ///
    /// How it holds on supports stays Standard: Phrozen publishes 21–35 MPa
    /// tensile stress at break and 12–20 % elongation at break for Aqua 8K
    /// (eu.phrozen3d.com/products/aqua-8k-resin, Specs, read 2026-12-14),
    /// figures for cured parts, not for a freshly printed tip.
    pub fn phrozen_aqua_8k_gray(
        printer: &str,
        bottom: (u32, f64),
        transition_layers: u32,
        normal_exposure_s: f64,
        rest_after_retract_s: f64,
        note: &str,
    ) -> Self {
        let stage = |exposure_s: f64| StageSettings {
            layer_height_um: 50.0,
            exposure_s,
            light_off_delay_s: 0.0,
            wait_before_lift_s: 0.0,
            wait_after_lift_s: 0.0,
            wait_after_retract_s: rest_after_retract_s,
            lift_mm: 8.0,
            lift_speed_mm_min: 60.0,
            lift2_mm: 0.0,
            lift2_speed_mm_min: 0.0,
            retract_mm: 8.0,
            retract_speed_mm_min: 150.0,
            retract2_mm: 0.0,
            retract2_speed_mm_min: 0.0,
            pwm_percent: 100.0,
            ..StageSettings::default()
        };
        ResinProfile {
            brand: "Phrozen".into(),
            name: "Aqua 8K Resin".into(),
            color: "Gray".into(),
            comment: note.into(),
            printer: printer.into(),
            official: true,
            bottom_layer_count: bottom.0,
            transition_layer_count: transition_layers,
            bottom: stage(bottom.1),
            normal: stage(normal_exposure_s),
            lift_retract_enabled: false,
            two_stage_motion: false,
            wait_mode_is_light_off_delay: false,
            ..fixture_abs_like_v3_black_50um()
        }
    }

    /// Price of `volume_mm3` of resin in the profile's currency (0 when no
    /// price is set). Same formula as the GOO header's price field.
    pub fn cost_for_volume(&self, volume_mm3: f64) -> f64 {
        if self.price > 0.0 && self.price_unit_ml > 0.0 {
            self.price / self.price_unit_ml * volume_mm3 / 1000.0
        } else {
            0.0
        }
    }

    /// Shrink compensation scale factors `(x, y, z)` (1 = none).
    pub fn shrink_scale(&self) -> [f64; 3] {
        [
            self.shrink_x_pct / 100.0,
            self.shrink_y_pct / 100.0,
            self.shrink_z_pct / 100.0,
        ]
    }

    /// XY compensation for layer `index`: the bottom value on bottom layers,
    /// the normal value afterwards, ramped linearly across the transition
    /// layers (transition layer `k` gets `bottom + (normal − bottom)·(k+1)/T`).
    /// The rim grey only applies when
    /// `compensation_use_grey` is on.
    pub fn xy_compensation_for_layer(&self, index: u32) -> XyCompensation {
        let (b, n) = (&self.bottom, &self.normal);
        let grey = |s: &StageSettings| {
            if self.compensation_use_grey {
                (s.compensation_grey_pct / 100.0).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        if index < self.bottom_layer_count {
            return XyCompensation {
                offset_mm: b.xy_compensation_mm,
                rim_grey: grey(b),
            };
        }
        let k = index - self.bottom_layer_count;
        let t = self.transition_layer_count;
        if t > 0 && k < t {
            let f = f64::from(k + 1) / f64::from(t);
            XyCompensation {
                offset_mm: b.xy_compensation_mm + (n.xy_compensation_mm - b.xy_compensation_mm) * f,
                rim_grey: grey(b) + (grey(n) - grey(b)) * f,
            }
        } else {
            XyCompensation {
                offset_mm: n.xy_compensation_mm,
                rim_grey: grey(n),
            }
        }
    }

    /// Settings that apply to layer `index` (0-based): bottom settings for the
    /// first `bottom_layer_count` layers, normal settings afterwards.
    pub fn stage_for_layer(&self, index: u32) -> &StageSettings {
        if index < self.bottom_layer_count {
            &self.bottom
        } else {
            &self.normal
        }
    }
}

/// The note on Elegoo's recommended ABS-Like Resin 3.0 Black profile:
/// Elegoo's ranges and where they are from, and what is not Elegoo's.
pub const ELEGOO_ABS_LIKE_3_NOTE: &str = "Elegoo recommended (wiki.elegoo.com/en/resin-settings): \
     bottom 30–35 s, normal 2.5–3 s, layer 0.05 mm, rest after retract 1 s; \
     4 bottom and 6 transition layers are not from Elegoo";

/// Format a number the way JavaScript's default `Number → String` does for the
/// values that occur here (integers without ".0").
fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// A sample resin fixture: an "Elegoo ABS-Like V3 Black" profile for the
/// Saturn 4 Ultra at 50 µm. Only print-relevant values. How it holds on
/// supports stays Standard: Elegoo's product page for ABS-Like Resin 3.0
/// gives no tensile strength or elongation (read 2026-12-14).
#[doc(hidden)]
pub fn fixture_abs_like_v3_black_50um() -> ResinProfile {
    ResinProfile {
        brand: "Elegoo".into(),
        name: "ABS-Like V3".into(),
        color: "Black".into(),
        comment: String::new(),
        printer: "Elegoo Saturn 4 Ultra".into(),
        proven: None,
        official: false,
        bottom_layer_count: 4,
        transition_layer_count: 6,
        bottom: StageSettings {
            layer_height_um: 50.0,
            exposure_s: 25.0,
            light_off_delay_s: 0.0,
            wait_before_lift_s: 0.0,
            wait_after_lift_s: 0.0,
            wait_after_retract_s: 3.0,
            lift_mm: 3.0,
            lift_speed_mm_min: 60.0,
            lift2_mm: 0.0,
            lift2_speed_mm_min: 0.0,
            retract_mm: 0.0,
            retract_speed_mm_min: 0.0,
            retract2_mm: 3.0,
            retract2_speed_mm_min: 60.0,
            pwm_percent: 100.0,
            ..StageSettings::default()
        },
        normal: StageSettings {
            layer_height_um: 50.0,
            exposure_s: 3.15,
            light_off_delay_s: 0.0,
            wait_before_lift_s: 0.0,
            wait_after_lift_s: 0.0,
            wait_after_retract_s: 1.0,
            lift_mm: 0.0,
            lift_speed_mm_min: 0.0,
            lift2_mm: 0.0,
            lift2_speed_mm_min: 0.0,
            retract_mm: 0.0,
            retract_speed_mm_min: 0.0,
            retract2_mm: 0.0,
            retract2_speed_mm_min: 0.0,
            pwm_percent: 100.0,
            ..StageSettings::default()
        },
        lift_retract_enabled: false,
        two_stage_motion: true,
        wait_mode_is_light_off_delay: false,
        price: 0.0,
        price_unit_ml: 1000.0,
        currency: "USD".into(),
        shrink_x_pct: 100.0,
        shrink_y_pct: 100.0,
        shrink_z_pct: 100.0,
        compensation_use_grey: false,
        compensate_supports: false,
        slow_section: None,
        height_ranges: Vec::new(),
        support_hold: SupportHold::Standard,
    }
}

#[cfg(test)]
mod tests {
    use super::fixture_abs_like_v3_black_50um as abs_like_v3_black_50um;

    /// Standard is left out of a saved profile, so profiles saved before
    /// the setting existed read back the same; the others round-trip.
    #[test]
    fn support_hold_saves_only_when_not_standard() {
        use super::SupportHold;
        let mut p = abs_like_v3_black_50um();
        let plain = serde_json::to_string(&p).unwrap();
        assert!(!plain.contains("support_hold"), "{plain}");
        let back: super::ResinProfile = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.support_hold, SupportHold::Standard);
        for h in [SupportHold::Tough, SupportHold::Flexible] {
            p.support_hold = h;
            let json = serde_json::to_string(&p).unwrap();
            let back: super::ResinProfile = serde_json::from_str(&json).unwrap();
            assert_eq!(back.support_hold, h);
        }
    }

    #[test]
    fn header_name_has_two_trailing_spaces() {
        // The header name at offset 156 of a GOO file: two trailing spaces.
        assert_eq!(
            abs_like_v3_black_50um().header_name(),
            "Elegoo ABS-Like V3 Black 50um  "
        );
    }

    #[test]
    fn a_profile_names_the_printer_it_is_set_up_for() {
        let mut r = abs_like_v3_black_50um();
        assert_eq!(r.other_printer("Elegoo Saturn 4 Ultra"), None);
        assert_eq!(
            r.other_printer("Elegoo Mars 5"),
            Some("Elegoo Saturn 4 Ultra")
        );
        r.printer.clear();
        assert_eq!(r.other_printer("Elegoo Mars 5"), None);
    }

    #[test]
    fn cost_and_shrink() {
        let mut r = abs_like_v3_black_50um();
        assert_eq!(r.cost_for_volume(10_000.0), 0.0);
        r.price = 30.0; // per litre
        assert!((r.cost_for_volume(10_649.27) - 0.319_478_1).abs() < 1e-6);
        assert_eq!(r.shrink_scale(), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn xy_compensation_ramps_over_the_transition_layers() {
        let mut r = abs_like_v3_black_50um();
        assert!(r.xy_compensation_for_layer(0).is_none());
        r.bottom.xy_compensation_mm = -0.12;
        r.normal.xy_compensation_mm = 0.0;
        r.compensation_use_grey = true;
        r.bottom.compensation_grey_pct = 60.0;
        let c: Vec<f64> = (0..12)
            .map(|i| r.xy_compensation_for_layer(i).offset_mm)
            .collect();
        assert_eq!(&c[..4], &[-0.12; 4]);
        assert!((c[4] + 0.10).abs() < 1e-12);
        assert!((c[8] + 0.02).abs() < 1e-12);
        assert_eq!(&c[9..], &[0.0; 3]);
        assert!((r.xy_compensation_for_layer(1).rim_grey - 0.6).abs() < 1e-12);
        assert!((r.xy_compensation_for_layer(6).rim_grey - 0.3).abs() < 1e-12);
        r.compensation_use_grey = false;
        assert_eq!(r.xy_compensation_for_layer(1).rim_grey, 0.0);
    }

    #[test]
    fn balance_retract() {
        let mut s = abs_like_v3_black_50um().bottom;
        s.lift2_mm = 2.0;
        s.balance_retract();
        assert_eq!((s.retract_mm, s.retract2_mm), (2.0, 3.0));
        assert_eq!(s.total_lift_mm(), s.total_retract_mm());
    }

    #[test]
    fn display_name_with_crown_and_comment() {
        let mut r = abs_like_v3_black_50um();
        r.official = true;
        r.comment = "fast".into();
        assert_eq!(r.header_name(), "Elegoo ABS-Like V3 Black 50um ♕  (fast)");
    }
}
