//! The lowest and highest value of every number a person or an agent can
//! set outside the supports panel, each defined once, and [`Field`], the
//! one number field that keeps to them.
//!
//! Printer, resin and image settings are defined in `rs_core::limits`
//! (profile validation checks the same values); the rest are here.
//!
//! A field keeps a value to its limit when it is typed, dragged or set by
//! an agent, and then says so for a moment ("Highest allowed: 20 mm").
//! A value outside the limit that came with a project, profile or file is
//! kept as it is until it is changed.

use eframe::egui;
pub use rs_core::limits::*;

use crate::i18n::{tr, trf};
use crate::ui_kit::Tooltip;
use crate::units;

// ----- Plate ---------------------------------------------------------------

/// Room between arranged models, mm.
pub const ARRANGE_SPACING_MM: Limit = Limit::new(0.5, 50.0);
/// Copies made at once (ours).
pub const COPIES: Limit = Limit::new(1.0, 200.0);
/// How high a model is raised for its supports, also on import and in
/// Batch, mm: 0 to 20.
pub const LIFT_MM: Limit = Limit::new(0.0, 20.0);

// ----- Move, rotate and scale ----------------------------------------------

/// A turn about one axis, degrees: one full turn either way. A turn past
/// it is never cut: [`turn_deg`] takes off the whole turns instead.
pub const TURN_DEG: Limit = Limit::new(-360.0, 360.0);

/// A turn kept within [`TURN_DEG`] by taking off whole turns, which keeps
/// its direction: 450° is 90°, −450° is −90°. Not a number: 0.
pub fn turn_deg(deg: f64) -> f64 {
    if !deg.is_finite() {
        0.0
    } else if TURN_DEG.contains(deg) {
        deg
    } else {
        deg % 360.0
    }
}
/// A model's size along an axis, mm: from 0.01 to the largest printer a
/// profile can describe.
pub const SIZE_MM: Limit = Limit::new(0.01, PRINTER_SIZE_MM.max);

/// Where a model's centre may go along X or Y, mm: anywhere over the plate
/// or up to a plate's width (depth) beside it, from the printer's size.
pub fn position_mm(plate_mm: f64) -> Limit {
    let r = plate_mm.abs().max(PRINTER_SIZE_MM.min);
    Limit::new(-r, r)
}

/// How high a model's lowest point may be lifted, mm: from the plate to
/// the printer's build height.
pub fn lift_height_mm(build_height_mm: f64) -> Limit {
    Limit::new(0.0, PRINTER_SIZE_MM.max).at_most(build_height_mm)
}

/// The scale, in %, that keeps a model `size_mm` long at `scale_pct`
/// within [`SIZE_MM`].
pub fn scale_pct(size_mm: f64, scale_pct: f64) -> Limit {
    if !(size_mm > 0.0 && scale_pct > 0.0) || !size_mm.is_finite() || !scale_pct.is_finite() {
        return Limit::new(SIZE_MM.min, SIZE_MM.max);
    }
    let per_pct = size_mm / scale_pct;
    Limit::new(SIZE_MM.min / per_pct, SIZE_MM.max / per_pct)
}

// ----- Hollowing and drain holes ---------------------------------------------

/// Hollow wall thickness, mm: 0.5 to 10.
pub const HOLLOW_WALL_MM: Limit = Limit::new(0.5, 10.0);
/// Distance between infill struts, mm: 1 to 20.
pub const INFILL_SPACING_MM: Limit = Limit::new(1.0, 20.0);
/// Infill density, %: the hollowing needs some room between struts and
/// some strut.
pub const INFILL_DENSITY_PCT: Limit = Limit::new(2.0, 90.0);
/// Hollowing grid, mm (ours).
pub const HOLLOW_PRECISION_MM: Limit = Limit::new(0.1, 5.0);
/// Pockets smaller than this stay solid, mm³ (ours).
pub const SMALLEST_POCKET_MM3: Limit = Limit::new(0.0, 1e6);
/// Drain hole diameter, mm: 0.5 to 100.
pub const DRAIN_DIAMETER_MM: Limit = Limit::new(0.5, 100.0);
/// How far a drain hole reaches past the wall, mm: 0.2 to 40.
pub const DRAIN_DEPTH_MM: Limit = Limit::new(0.2, 40.0);
/// Room around a plug in its hole, per side, mm (ours).
pub const PLUG_GAP_MM: Limit = Limit::new(0.0, 1.0);
/// Drain holes placed automatically (ours).
pub const AUTO_HOLES: Limit = Limit::new(1.0, 8.0);
/// Size of a part kept solid, mm (ours).
pub const SOLID_SIZE_MM: Limit = Limit::new(1.0, 100.0);

// ----- Raft ------------------------------------------------------------------

/// Raft thickness, mm (`size`).
pub const RAFT_THICKNESS_MM: Limit = Limit::new(0.1, 10.0);
/// How far the raft's edge flares out, % (`angle`).
pub const RAFT_FLARE_PCT: Limit = Limit::new(0.0, 200.0);
/// The raft's outline or size, % (`scale`).
pub const RAFT_SCALE_PCT: Limit = Limit::new(80.0, 400.0);
/// A rectangle raft's width or depth, %.
pub const RAFT_SIDE_PCT: Limit = Limit::new(20.0, 300.0);
/// Distance between a pixel raft's pixels, mm (`precision`).
pub const RAFT_PIXEL_SPACING_MM: Limit = Limit::new(0.5, 2.0);

/// The pixel spacing of a raft whose shape starts at `own_mm`: the
/// shape's own starting spacing is the lowest, 1 mm for the pixel shapes.
pub fn raft_pixel_spacing_mm(own_mm: f64) -> Limit {
    Limit::new(
        own_mm.clamp(RAFT_PIXEL_SPACING_MM.min, RAFT_PIXEL_SPACING_MM.max),
        RAFT_PIXEL_SPACING_MM.max,
    )
}
/// A wall raft's wall width and height, a grid's bars, mm (`wall`,
/// `extraWall`).
pub const RAFT_WALL_MM: Limit = Limit::new(0.0, 10.0);

// ----- Other tools -----------------------------------------------------------

/// Batch: the scale models are placed at, %.
pub const BATCH_SCALE_PCT: Limit = Limit::new(1.0, 1000.0);
/// Cut: how far the plane tilts from straight, degrees.
pub const CUT_TILT_DEG: Limit = Limit::new(-80.0, 80.0);
/// Cut pegs: length, tip chamfer, size and fit gap, mm.
pub const PEG_LENGTH_MM: Limit = Limit::new(0.5, 30.0);
pub const PEG_CHAMFER_MM: Limit = Limit::new(0.0, 3.0);
pub const PEG_SIZE_MM: Limit = Limit::new(1.0, 20.0);
pub const PEG_GAP_MM: Limit = Limit::new(0.0, 1.0);
/// Repair: points joined closer than this, mm.
pub const REPAIR_JOIN_MM: Limit = Limit::new(0.0, 0.5);
/// Repair: loose pieces removed under this, mm³.
pub const LOOSE_PIECE_MM3: Limit = Limit::new(0.0, 10_000.0);
/// Add shape: a shape's sides and diameters, mm.
pub const SHAPE_MM: Limit = Limit::new(0.1, 1000.0);
/// Add shape: a ring's outer diameter, mm.
pub const RING_MM: Limit = Limit::new(0.2, 1000.0);
/// Add shape: text's letter height, how far it is raised, its base, mm.
pub const LETTER_MM: Limit = Limit::new(0.5, 500.0);
pub const RAISED_MM: Limit = Limit::new(0.1, 100.0);
pub const BASE_PLATE_MM: Limit = Limit::new(0.0, 50.0);
/// Add shape: a picture's width, thinnest part and relief, mm.
pub const PICTURE_WIDTH_MM: Limit = Limit::new(1.0, 1000.0);
pub const PICTURE_THINNEST_MM: Limit = Limit::new(0.1, 50.0);
pub const PICTURE_RELIEF_MM: Limit = Limit::new(0.0, 50.0);
/// Normal map: pixels around and between patches.
pub const NORMAL_MAP_PAD_PX: Limit = Limit::new(0.0, 16.0);
/// View: screen points per centimetre, for the ruler.
pub const SCREEN_SCALE: Limit = Limit::new(10.0, 200.0);
/// Print journal: how long a print took, minutes.
pub const PRINT_MINUTES: Limit = Limit::new(0.0, 100_000.0);

/// A ring's thickness, mm: at most half its outer diameter.
pub fn ring_thickness_mm(outer_mm: f64) -> Limit {
    Limit::new(0.1, 500.0).at_most(outer_mm / 2.0)
}

// ----- The field -------------------------------------------------------------

/// What a field's number is shown in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    /// After the number, as " mm" or " %"; "" for a plain count.
    Suffix(&'static str),
    /// A model's length: millimetres or inches, as the View menu says.
    Length,
}

enum Target<'a> {
    Real(&'a mut f64),
    Count(&'a mut u32),
    Byte(&'a mut u8),
}

/// A number field kept to a [`Limit`]: typed, dragged or set by an agent
/// alike. Input that is not a number leaves the value as it was.
pub struct Field<'a> {
    target: Target<'a>,
    lim: Limit,
    unit: Unit,
    speed: f64,
    decimals: Option<usize>,
    prefix: Option<String>,
    why: Option<&'static str>,
    /// A turn: past the limit, whole turns come off ([`turn_deg`]).
    turn: bool,
}

impl<'a> Field<'a> {
    pub fn new(v: &'a mut f64, lim: Limit) -> Self {
        Self::new_target(Target::Real(v), lim)
    }

    /// A whole number.
    pub fn count(v: &'a mut u32, lim: Limit) -> Self {
        Self {
            decimals: Some(0),
            speed: 0.2,
            ..Self::new_target(Target::Count(v), lim)
        }
    }

    /// A whole number up to 255.
    pub fn byte(v: &'a mut u8, lim: Limit) -> Self {
        Self {
            decimals: Some(0),
            speed: 0.2,
            ..Self::new_target(Target::Byte(v), lim.at_most(255.0))
        }
    }

    fn new_target(target: Target<'a>, lim: Limit) -> Self {
        Self {
            target,
            lim,
            unit: Unit::Suffix(""),
            speed: 0.1,
            decimals: Some(3),
            prefix: None,
            why: None,
            turn: false,
        }
    }

    /// Shown with this unit after it (" mm").
    pub fn suffix(mut self, s: &'static str) -> Self {
        self.unit = Unit::Suffix(s);
        self
    }

    /// A model's length, in millimetres or inches.
    pub fn length(mut self) -> Self {
        self.unit = Unit::Length;
        self
    }

    /// How much a drag of one point changes it.
    pub fn speed(mut self, speed: f64) -> Self {
        self.speed = speed;
        self
    }

    /// At most this many decimals shown.
    pub fn decimals(mut self, n: usize) -> Self {
        self.decimals = Some(n);
        self
    }

    /// Before the number, as "X ".
    pub fn prefix(mut self, p: impl Into<String>) -> Self {
        self.prefix = Some(p.into());
        self
    }

    /// A turn in degrees: a value past the limit keeps its direction, whole
    /// turns taken off (450° is 90°), and is never cut.
    pub fn turn(mut self) -> Self {
        self.turn = true;
        self
    }

    /// What sets the limit, when it is another value (the printer's build
    /// height), told with the note at the limit.
    pub fn why(mut self, why: &'static str) -> Self {
        self.why = Some(why);
        self
    }
}

/// Seconds the note at a limit stays up.
const NOTE_SECS: f64 = 2.5;

impl egui::Widget for Field<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self {
            target,
            lim,
            unit,
            speed,
            decimals,
            prefix,
            why,
            turn,
        } = self;
        let integral = !matches!(target, Target::Real(_));
        let old = match &target {
            Target::Real(v) => **v,
            Target::Count(v) => f64::from(**v),
            Target::Byte(v) => f64::from(**v),
        };
        let mut v = old;
        let inch = unit == Unit::Length && units::inches();
        let mut dv = crate::ui_kit::NumberField::new(&mut v);
        if !turn {
            dv = dv
                .range(lim.range())
                // Values that came with a file stay until changed.
                .clamp_existing_to_range(false);
        }
        dv = dv.speed(speed).custom_parser(move |s| {
            let n = parse(s)?;
            Some(if inch { n * units::MM_PER_INCH } else { n })
        });
        if let Some(n) = decimals {
            dv = dv.max_decimals(n);
        }
        if let Some(p) = prefix {
            dv = dv.prefix(p);
        }
        dv = match unit {
            Unit::Suffix(s) => dv.suffix(s),
            Unit::Length => dv
                .custom_formatter(move |mm, _| {
                    if inch {
                        format!("{:.4}", mm / units::MM_PER_INCH)
                    } else {
                        format!("{mm:.3}")
                    }
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
                })
                .suffix(if inch { " in" } else { " mm" }),
        };
        let mut r = ui.add(dv);
        if r.changed() {
            // An agent's value is not kept to the range by the widget.
            v = if v.is_nan() {
                old
            } else if turn {
                turn_deg(v) + 0.0
            } else {
                lim.clamp(v) + 0.0
            };
            if integral {
                v = v.round();
            }
        }
        if v != old {
            match target {
                Target::Real(t) => *t = v,
                Target::Count(t) => *t = v as u32,
                Target::Byte(t) => *t = v as u8,
            }
        } else if r.changed() {
            // Kept as it was: nothing changed after all.
            r.flags.remove(egui::response::Flags::CHANGED);
        }
        if !turn {
            note(ui, &r, v, lim, unit, why);
        }
        r
    }
}

/// A number as typed into any number field, or given by an agent: spaces
/// ignored, the minus sign as a hyphen, and a decimal comma as German,
/// Russian and most other languages the app speaks write it ("1,5" with
/// no point is 1.5); only a finite number, and zero without a minus.
pub fn parse(s: &str) -> Option<f64> {
    let mut s: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '\u{2212}' { '-' } else { c })
        .collect();
    if s.matches(',').count() == 1 && !s.contains('.') {
        s = s.replace(',', ".");
    }
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v + 0.0)
}

/// `v` as the field shows it, with its unit.
fn shown(v: f64, unit: Unit) -> String {
    match unit {
        Unit::Length => units::len(v, 2),
        Unit::Suffix(s) => {
            let n = format!("{v:.3}");
            let n = n.trim_end_matches('0').trim_end_matches('.');
            format!("{n}{s}")
        }
    }
}

/// The note at a limit for a moment after the value was pushed against
/// it, and the allowed values over a value kept from a file.
fn note(
    ui: &egui::Ui,
    r: &egui::Response,
    v: f64,
    lim: Limit,
    unit: Unit,
    why: Option<&'static str>,
) {
    let id = r.id.with("limit_note");
    let now = ui.input(|i| i.time);
    // A lowest of 0 needs no note: less has no meaning.
    let at = if v >= lim.max {
        Some(true)
    } else if v <= lim.min && lim.min != 0.0 {
        Some(false)
    } else {
        None
    };
    let pushed = r.changed() || r.dragged();
    if pushed && at.is_some() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let since: Option<f64> = ui.data(|d| d.get_temp(id));
    match (since, at) {
        (Some(t), Some(high)) if now - t < NOTE_SECS => {
            Tooltip::now(r, limit_text(high, lim, unit, why));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(NOTE_SECS));
        }
        (Some(_), _) => ui.data_mut(|d| d.remove::<f64>(id)),
        _ => {}
    }
    if !lim.contains(v) && !pushed && v.is_finite() {
        r.clone().on_hover_text(trf(
            "Outside the allowed {} to {}: kept as it came until you change it",
            &[&shown(lim.min, unit), &shown(lim.max, unit)],
        ));
    }
}

/// "Highest allowed: 20 mm", with what sets it.
pub fn limit_text(high: bool, lim: Limit, unit: Unit, why: Option<&str>) -> String {
    let text = if high {
        trf("Highest allowed: {}", &[&shown(lim.max, unit)])
    } else {
        trf("Lowest allowed: {}", &[&shown(lim.min, unit)])
    };
    match why {
        Some(w) => format!("{text} ({})", tr(w)),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_typed() {
        assert_eq!(parse(" 1 200.5 "), Some(1200.5));
        assert_eq!(parse("\u{2212}3"), Some(-3.0));
        assert_eq!(parse("2,5"), Some(2.5));
        assert_eq!(parse("-0,25 "), Some(-0.25));
        assert!(parse("-0").is_some_and(|v| v.is_sign_positive()));
        for bad in ["inf", "-inf", "NaN", "abc", "", "1e999", "1,2,3", "1,200.5"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn dependent_limits() {
        assert_eq!(lift_height_mm(220.0), Limit::new(0.0, 220.0));
        assert_eq!(position_mm(-120.0), Limit::new(-120.0, 120.0));
        let s = scale_pct(10.0, 100.0);
        assert!((s.min - 0.1).abs() < 1e-12 && (s.max - 20_000.0).abs() < 1e-9);
        assert_eq!(scale_pct(0.0, 100.0), Limit::new(0.01, 2000.0));
        assert_eq!(scale_pct(f64::NAN, 100.0), Limit::new(0.01, 2000.0));
    }
}
