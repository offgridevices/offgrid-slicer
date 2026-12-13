//! ELEGOO GOO V3 printer file (used by the Saturn 4 Ultra and related printers).
//!
//! Layout (all numbers big-endian, floats IEEE-754 single precision):
//!
//! | Offset  | Size    | Content                                         |
//! |---------|---------|-------------------------------------------------|
//! | 0       | 194     | header ([`HeaderV3`])                            |
//! | 194     | 26 912  | 116×116 preview, RGB565, then CRLF               |
//! | 27 108  | 168 200 | 290×290 preview, RGB565, then CRLF               |
//! | 195 310 | 167     | print parameters ([`ParamsV3`])                  |
//! | 195 477 | …       | layer records ([`LayerV3`]), walked sequentially |
//! | end−11  | 11      | footer `00 00 00 07 00 00 00 44 4C 50 00`        |
//!
//! Every field is kept exactly as stored, so reading then writing a file
//! reproduces it byte for byte. Values are derived from profiles by
//! [`HeaderV3::from_profiles`], [`ParamsV3::from_profiles`] and
//! [`LayerDefV3::from_layer`].

use rs_core::{LayerParams, Motion, PrinterProfile, ResinProfile};

use crate::bytes::{BeReader, BeWriter, FixedStr};
use crate::error::{FormatError, Result};
use crate::goo::rle;

pub const VERSION: [u8; 4] = *b"V3.0";
pub const MAGIC: [u8; 8] = [0x07, 0x00, 0x00, 0x00, 0x44, 0x4C, 0x50, 0x00];
pub const FOOTER: [u8; 11] = [
    0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x44, 0x4C, 0x50, 0x00,
];
pub const CRLF: [u8; 2] = *b"\r\n";

pub const HEADER_LEN: usize = 194;
pub const SMALL_PREVIEW_SIDE: usize = 116;
pub const BIG_PREVIEW_SIDE: usize = 290;
pub const SMALL_PREVIEW_LEN: usize = SMALL_PREVIEW_SIDE * SMALL_PREVIEW_SIDE * 2;
pub const BIG_PREVIEW_LEN: usize = BIG_PREVIEW_SIDE * BIG_PREVIEW_SIDE * 2;
pub const PARAMS_OFFSET: usize = HEADER_LEN + SMALL_PREVIEW_LEN + 2 + BIG_PREVIEW_LEN + 2;
pub const PARAMS_LEN: usize = 167;
/// Where the first layer record starts (also stored in the parameter block).
pub const LAYER_CONTENT_OFFSET: usize = PARAMS_OFFSET + PARAMS_LEN;
/// The bytes [`GooV3Head::parse`] needs: everything before the layers.
pub const HEAD_LEN: usize = LAYER_CONTENT_OFFSET;
pub const LAYER_DEF_LEN: usize = 64;
/// Bytes in a layer record besides the image data.
pub const LAYER_OVERHEAD: usize = LAYER_DEF_LEN + 2 + 4 + 2;

/// Header block (offsets 0–193).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderV3 {
    pub software_name: FixedStr<32>,
    pub software_version: FixedStr<24>,
    /// UTC time as `YYYY-MM-DDTHH:MM:SS.mmmZ` (exactly fills the field).
    pub file_time: FixedStr<24>,
    pub printer_name: FixedStr<32>,
    pub printer_type: FixedStr<32>,
    pub profile_name: FixedStr<32>,
    /// Always 8, whatever the anti-aliasing setting.
    pub anti_aliasing_level: u16,
    /// Always 1.
    pub grey_level: u16,
    /// Always 1.
    pub blur_level: u16,
}

impl HeaderV3 {
    pub fn from_profiles(
        software_name: &str,
        software_version: &str,
        file_time_iso: &str,
        printer: &PrinterProfile,
        resin: &ResinProfile,
    ) -> Self {
        Self {
            software_name: FixedStr::from_text(software_name),
            software_version: FixedStr::from_text(software_version),
            file_time: FixedStr::from_text(file_time_iso),
            printer_name: FixedStr::from_text(&printer.name),
            printer_type: FixedStr::from_text(&printer.name),
            profile_name: FixedStr::from_text(&resin.header_name()),
            anti_aliasing_level: 8,
            grey_level: 1,
            blur_level: 1,
        }
    }

    fn read(r: &mut BeReader<'_>) -> Result<Self> {
        r.expect(&VERSION, "GOO version")?;
        r.expect(&MAGIC, "GOO magic")?;
        Ok(Self {
            software_name: FixedStr(r.array()?),
            software_version: FixedStr(r.array()?),
            file_time: FixedStr(r.array()?),
            printer_name: FixedStr(r.array()?),
            printer_type: FixedStr(r.array()?),
            profile_name: FixedStr(r.array()?),
            anti_aliasing_level: r.u16()?,
            grey_level: r.u16()?,
            blur_level: r.u16()?,
        })
    }

    fn write(&self, w: &mut BeWriter) {
        w.bytes(&VERSION);
        w.bytes(&MAGIC);
        w.bytes(&self.software_name.0);
        w.bytes(&self.software_version.0);
        w.bytes(&self.file_time.0);
        w.bytes(&self.printer_name.0);
        w.bytes(&self.printer_type.0);
        w.bytes(&self.profile_name.0);
        w.u16(self.anti_aliasing_level);
        w.u16(self.grey_level);
        w.u16(self.blur_level);
    }
}

/// Print parameters (offsets 195 310–195 476).
///
/// "Bottom" fields apply to the first `bottom_layers` layers. Wait names
/// follow the physical order: expose → wait → lift → wait → retract → wait.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamsV3 {
    pub layer_count: u32,
    pub resolution_x: u16,
    pub resolution_y: u16,
    pub mirror_x: u8,
    pub mirror_y: u8,
    pub platform_x_mm: f32,
    pub platform_y_mm: f32,
    pub platform_z_mm: f32,
    pub layer_thickness_mm: f32,
    pub exposure_s: f32,
    /// 1 = "static time"; always 1.
    pub delay_mode: u8,
    pub light_off_delay_s: f32,
    pub bottom_wait_before_lift_s: f32,
    pub bottom_wait_after_lift_s: f32,
    pub bottom_wait_after_retract_s: f32,
    pub wait_before_lift_s: f32,
    pub wait_after_lift_s: f32,
    pub wait_after_retract_s: f32,
    pub bottom_exposure_s: f32,
    pub bottom_layers: u32,
    pub bottom_lift_mm: f32,
    pub bottom_lift_speed_mm_min: f32,
    pub lift_mm: f32,
    pub lift_speed_mm_min: f32,
    pub bottom_retract_mm: f32,
    pub bottom_retract_speed_mm_min: f32,
    pub retract_mm: f32,
    pub retract_speed_mm_min: f32,
    pub bottom_lift2_mm: f32,
    pub bottom_lift2_speed_mm_min: f32,
    pub lift2_mm: f32,
    pub lift2_speed_mm_min: f32,
    pub bottom_retract2_mm: f32,
    pub bottom_retract2_speed_mm_min: f32,
    pub retract2_mm: f32,
    pub retract2_speed_mm_min: f32,
    pub bottom_pwm: u16,
    pub pwm: u16,
    /// 0 = printer uses the header values; per-layer definitions are still written.
    pub advance_mode: u8,
    pub print_time_s: u32,
    pub volume_mm3: f32,
    /// Holds the volume (mm³), not a weight.
    pub weight_g: f32,
    pub price: f32,
    pub currency: FixedStr<8>,
    pub layer_content_offset: u32,
    pub grey_scale_level: u8,
    pub transition_layers: u16,
}

/// Totals that are only known after slicing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PrintTotals {
    pub layer_count: u32,
    pub print_time_s: u32,
    pub volume_mm3: f64,
}

impl ParamsV3 {
    pub fn from_profiles(
        printer: &PrinterProfile,
        resin: &ResinProfile,
        totals: PrintTotals,
    ) -> Self {
        let bottom = &resin.bottom;
        let normal = &resin.normal;
        let mb = Motion::resolve(printer, resin, bottom);
        let mn = Motion::resolve(printer, resin, normal);
        let pwm = |p: f64| rs_core::layers::pwm_to_byte(p, false);
        let price = if resin.price > 0.0 && resin.price_unit_ml > 0.0 {
            resin.price / resin.price_unit_ml * totals.volume_mm3 / 1000.0
        } else {
            0.0
        };
        let f = |v: f64| v as f32;
        Self {
            layer_count: totals.layer_count,
            resolution_x: printer.resolution_x as u16,
            resolution_y: printer.resolution_y as u16,
            mirror_x: u8::from(printer.mirror_x),
            mirror_y: u8::from(printer.mirror_y),
            platform_x_mm: f(printer.size_x_mm),
            platform_y_mm: f(printer.size_y_mm),
            platform_z_mm: f(printer.size_z_mm),
            layer_thickness_mm: f(rs_core::layers::round_um(normal.layer_height_um / 1000.0)),
            exposure_s: f(normal.exposure_s),
            delay_mode: 1,
            light_off_delay_s: f(normal.light_off_delay_s),
            bottom_wait_before_lift_s: f(bottom.wait_before_lift_s),
            bottom_wait_after_lift_s: f(bottom.wait_after_lift_s),
            bottom_wait_after_retract_s: f(bottom.wait_after_retract_s),
            wait_before_lift_s: f(normal.wait_before_lift_s),
            wait_after_lift_s: f(normal.wait_after_lift_s),
            wait_after_retract_s: f(normal.wait_after_retract_s),
            bottom_exposure_s: f(bottom.exposure_s),
            bottom_layers: resin.bottom_layer_count,
            bottom_lift_mm: f(mb.lift_mm),
            bottom_lift_speed_mm_min: f(mb.lift_speed_mm_min),
            lift_mm: f(mn.lift_mm),
            lift_speed_mm_min: f(mn.lift_speed_mm_min),
            bottom_retract_mm: f(mb.retract_mm),
            bottom_retract_speed_mm_min: f(mb.retract_speed_mm_min),
            retract_mm: f(mn.retract_mm),
            retract_speed_mm_min: f(mn.retract_speed_mm_min),
            bottom_lift2_mm: f(mb.lift2_mm),
            bottom_lift2_speed_mm_min: f(mb.lift2_speed_mm_min),
            lift2_mm: f(mn.lift2_mm),
            lift2_speed_mm_min: f(mn.lift2_speed_mm_min),
            bottom_retract2_mm: f(mb.retract2_mm),
            bottom_retract2_speed_mm_min: f(mb.retract2_speed_mm_min),
            retract2_mm: f(mn.retract2_mm),
            retract2_speed_mm_min: f(mn.retract2_speed_mm_min),
            bottom_pwm: pwm(bottom.pwm_percent),
            pwm: pwm(normal.pwm_percent),
            advance_mode: 0,
            print_time_s: totals.print_time_s,
            volume_mm3: f(totals.volume_mm3),
            // The volume in mm³ goes here too (10649 for a 10.6 ml print).
            weight_g: f(totals.volume_mm3),
            price: f(price),
            currency: FixedStr::from_text(&resin.currency),
            layer_content_offset: LAYER_CONTENT_OFFSET as u32,
            grey_scale_level: 1,
            transition_layers: resin.transition_layer_count as u16,
        }
    }

    /// The (distance, speed) stages up and back down, bottom or normal.
    fn stages(&self, bottom: bool) -> (Stages, Stages) {
        if bottom {
            (
                [
                    (self.bottom_lift_mm, self.bottom_lift_speed_mm_min),
                    (self.bottom_lift2_mm, self.bottom_lift2_speed_mm_min),
                ],
                [
                    (self.bottom_retract_mm, self.bottom_retract_speed_mm_min),
                    (self.bottom_retract2_mm, self.bottom_retract2_speed_mm_min),
                ],
            )
        } else {
            (
                [
                    (self.lift_mm, self.lift_speed_mm_min),
                    (self.lift2_mm, self.lift2_speed_mm_min),
                ],
                [
                    (self.retract_mm, self.retract_speed_mm_min),
                    (self.retract2_mm, self.retract2_speed_mm_min),
                ],
            )
        }
    }

    /// The bottom layers' moves for formats with one stage each way.
    pub fn bottom_one_stage(&self) -> OneStage {
        let (lift, retract) = self.stages(true);
        OneStage::of(lift, retract)
    }

    /// The normal layers' moves for formats with one stage each way.
    pub fn one_stage(&self) -> OneStage {
        let (lift, retract) = self.stages(false);
        OneStage::of(lift, retract)
    }

    /// The bottom layers' moves for formats whose stages each go back
    /// down as far as they went up.
    pub fn bottom_paired(&self) -> [PairedStage; 2] {
        let (lift, retract) = self.stages(true);
        PairedStage::of(lift, retract)
    }

    /// The normal layers' moves for formats whose stages each go back
    /// down as far as they went up.
    pub fn paired(&self) -> [PairedStage; 2] {
        let (lift, retract) = self.stages(false);
        PairedStage::of(lift, retract)
    }

    /// For formats with one retract speed for every layer: the normal
    /// layers', or the bottom layers' when only they move.
    pub fn shared_retract_speed_mm_min(&self) -> f32 {
        let normal = self.one_stage();
        if normal.retract_mm > 0.0 {
            normal.retract_speed_mm_min
        } else {
            self.bottom_one_stage().retract_speed_mm_min
        }
    }

    /// The resin settings this file was made with, over `base` (which
    /// keeps what a print file does not hold: name, price, shrinkage…).
    /// Encoding the result for the same printer gives these values back.
    pub fn resin_settings(&self, base: &ResinProfile) -> ResinProfile {
        // f32 in the file: back to the few decimals they were set with.
        let f = |v: f32| (f64::from(v) * 10_000.0).round() / 10_000.0;
        let pwm = |b: u16| (f64::from(b) / 2.55 * 10.0).round() / 10.0;
        let mut r = base.clone();
        let height_um = (f64::from(self.layer_thickness_mm) * 1000.0 * 100.0).round() / 100.0;
        r.bottom_layer_count = self.bottom_layers;
        r.transition_layer_count = u32::from(self.transition_layers);
        let moves = [
            self.lift_mm,
            self.lift_speed_mm_min,
            self.bottom_lift_mm,
            self.bottom_lift_speed_mm_min,
        ];
        // A tilting printer writes no Z moves when lift and retract are off.
        r.lift_retract_enabled = moves.iter().any(|v| *v != 0.0);
        r.two_stage_motion = [
            self.lift2_mm,
            self.retract2_mm,
            self.bottom_lift2_mm,
            self.bottom_retract2_mm,
        ]
        .iter()
        .any(|v| *v != 0.0);
        let stage = |s: &mut rs_core::StageSettings, b: bool| {
            let pick = |bottom: f32, normal: f32| f(if b { bottom } else { normal });
            s.layer_height_um = height_um;
            s.exposure_s = pick(self.bottom_exposure_s, self.exposure_s);
            s.light_off_delay_s = f(self.light_off_delay_s);
            s.wait_before_lift_s = pick(self.bottom_wait_before_lift_s, self.wait_before_lift_s);
            s.wait_after_lift_s = pick(self.bottom_wait_after_lift_s, self.wait_after_lift_s);
            s.wait_after_retract_s =
                pick(self.bottom_wait_after_retract_s, self.wait_after_retract_s);
            if r.lift_retract_enabled {
                s.lift_mm = pick(self.bottom_lift_mm, self.lift_mm);
                s.lift_speed_mm_min = pick(self.bottom_lift_speed_mm_min, self.lift_speed_mm_min);
                s.retract_mm = pick(self.bottom_retract_mm, self.retract_mm);
                s.retract_speed_mm_min =
                    pick(self.bottom_retract_speed_mm_min, self.retract_speed_mm_min);
            }
            if r.two_stage_motion {
                s.lift2_mm = pick(self.bottom_lift2_mm, self.lift2_mm);
                s.lift2_speed_mm_min =
                    pick(self.bottom_lift2_speed_mm_min, self.lift2_speed_mm_min);
                s.retract2_mm = pick(self.bottom_retract2_mm, self.retract2_mm);
                s.retract2_speed_mm_min = pick(
                    self.bottom_retract2_speed_mm_min,
                    self.retract2_speed_mm_min,
                );
            }
            s.pwm_percent = pwm(if b { self.bottom_pwm } else { self.pwm });
        };
        stage(&mut r.bottom, true);
        stage(&mut r.normal, false);
        r
    }

    pub(crate) fn read(r: &mut BeReader<'_>) -> Result<Self> {
        Ok(Self {
            layer_count: r.u32()?,
            resolution_x: r.u16()?,
            resolution_y: r.u16()?,
            mirror_x: r.u8()?,
            mirror_y: r.u8()?,
            platform_x_mm: r.f32()?,
            platform_y_mm: r.f32()?,
            platform_z_mm: r.f32()?,
            layer_thickness_mm: r.f32()?,
            exposure_s: r.f32()?,
            delay_mode: r.u8()?,
            light_off_delay_s: r.f32()?,
            bottom_wait_before_lift_s: r.f32()?,
            bottom_wait_after_lift_s: r.f32()?,
            bottom_wait_after_retract_s: r.f32()?,
            wait_before_lift_s: r.f32()?,
            wait_after_lift_s: r.f32()?,
            wait_after_retract_s: r.f32()?,
            bottom_exposure_s: r.f32()?,
            bottom_layers: r.u32()?,
            bottom_lift_mm: r.f32()?,
            bottom_lift_speed_mm_min: r.f32()?,
            lift_mm: r.f32()?,
            lift_speed_mm_min: r.f32()?,
            bottom_retract_mm: r.f32()?,
            bottom_retract_speed_mm_min: r.f32()?,
            retract_mm: r.f32()?,
            retract_speed_mm_min: r.f32()?,
            bottom_lift2_mm: r.f32()?,
            bottom_lift2_speed_mm_min: r.f32()?,
            lift2_mm: r.f32()?,
            lift2_speed_mm_min: r.f32()?,
            bottom_retract2_mm: r.f32()?,
            bottom_retract2_speed_mm_min: r.f32()?,
            retract2_mm: r.f32()?,
            retract2_speed_mm_min: r.f32()?,
            bottom_pwm: r.u16()?,
            pwm: r.u16()?,
            advance_mode: r.u8()?,
            print_time_s: r.u32()?,
            volume_mm3: r.f32()?,
            weight_g: r.f32()?,
            price: r.f32()?,
            currency: FixedStr(r.array()?),
            layer_content_offset: r.u32()?,
            grey_scale_level: r.u8()?,
            transition_layers: r.u16()?,
        })
    }

    fn write(&self, w: &mut BeWriter) {
        w.u32(self.layer_count);
        w.u16(self.resolution_x);
        w.u16(self.resolution_y);
        w.u8(self.mirror_x);
        w.u8(self.mirror_y);
        for v in [
            self.platform_x_mm,
            self.platform_y_mm,
            self.platform_z_mm,
            self.layer_thickness_mm,
            self.exposure_s,
        ] {
            w.f32(v);
        }
        w.u8(self.delay_mode);
        for v in [
            self.light_off_delay_s,
            self.bottom_wait_before_lift_s,
            self.bottom_wait_after_lift_s,
            self.bottom_wait_after_retract_s,
            self.wait_before_lift_s,
            self.wait_after_lift_s,
            self.wait_after_retract_s,
            self.bottom_exposure_s,
        ] {
            w.f32(v);
        }
        w.u32(self.bottom_layers);
        for v in [
            self.bottom_lift_mm,
            self.bottom_lift_speed_mm_min,
            self.lift_mm,
            self.lift_speed_mm_min,
            self.bottom_retract_mm,
            self.bottom_retract_speed_mm_min,
            self.retract_mm,
            self.retract_speed_mm_min,
            self.bottom_lift2_mm,
            self.bottom_lift2_speed_mm_min,
            self.lift2_mm,
            self.lift2_speed_mm_min,
            self.bottom_retract2_mm,
            self.bottom_retract2_speed_mm_min,
            self.retract2_mm,
            self.retract2_speed_mm_min,
        ] {
            w.f32(v);
        }
        w.u16(self.bottom_pwm);
        w.u16(self.pwm);
        w.u8(self.advance_mode);
        w.u32(self.print_time_s);
        w.f32(self.volume_mm3);
        w.f32(self.weight_g);
        w.f32(self.price);
        w.bytes(&self.currency.0);
        w.u32(self.layer_content_offset);
        w.u8(self.grey_scale_level);
        w.u16(self.transition_layers);
    }
}

/// Per-layer settings (64 bytes at the start of each layer record).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerDefV3 {
    pub pause: u16,
    pub pause_z_mm: f32,
    /// Z of the top of the layer.
    pub z_mm: f32,
    pub exposure_s: f32,
    pub light_off_delay_s: f32,
    pub wait_before_lift_s: f32,
    pub wait_after_lift_s: f32,
    pub wait_after_retract_s: f32,
    pub lift_mm: f32,
    pub lift_speed_mm_min: f32,
    pub lift2_mm: f32,
    pub lift2_speed_mm_min: f32,
    pub retract_mm: f32,
    pub retract_speed_mm_min: f32,
    pub retract2_mm: f32,
    pub retract2_speed_mm_min: f32,
    pub pwm: u16,
}

/// One move up and one down per layer, for formats with no second stage:
/// the whole distance each way, at the slower speed of the stages that
/// move (the gentler pull on the vat film).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OneStage {
    pub lift_mm: f32,
    pub lift_speed_mm_min: f32,
    pub retract_mm: f32,
    pub retract_speed_mm_min: f32,
}

impl OneStage {
    /// From two (distance, speed) stages each way.
    pub fn of(lift: [(f32, f32); 2], retract: [(f32, f32); 2]) -> Self {
        let slowest = |stages: [(f32, f32); 2]| {
            stages
                .iter()
                .filter(|(mm, speed)| *mm > 0.0 && *speed > 0.0)
                .map(|s| s.1)
                .reduce(f32::min)
                .unwrap_or(0.0)
        };
        let total = |stages: [(f32, f32); 2]| stages.iter().map(|s| s.0.max(0.0)).sum();
        Self {
            lift_mm: total(lift),
            lift_speed_mm_min: slowest(lift),
            retract_mm: total(retract),
            retract_speed_mm_min: slowest(retract),
        }
    }
}

/// Two (distance, speed) stages one way.
type Stages = [(f32, f32); 2];

/// One stage of a move up and back down the same distance, for formats
/// that keep a distance and two speeds per stage.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PairedStage {
    pub mm: f32,
    pub up_mm_min: f32,
    pub down_mm_min: f32,
}

impl PairedStage {
    /// The stages as set, when every stage that moves has a speed each way
    /// and the moves up and down are as long; else everything in the
    /// first stage, as [`OneStage`] does. (A profile may go up in one
    /// stage and back down in the other, which such formats cannot hold:
    /// their printer would come back down at no speed.)
    pub fn of(lift: [(f32, f32); 2], retract: [(f32, f32); 2]) -> [Self; 2] {
        let total = |stages: [(f32, f32); 2]| -> f32 { stages.iter().map(|s| s.0.max(0.0)).sum() };
        let fits = (total(lift) - total(retract)).abs() < 1e-4
            && (0..2).all(|k| lift[k].0 <= 0.0 || (lift[k].1 > 0.0 && retract[k].1 > 0.0));
        if fits {
            [0, 1].map(|k| Self {
                mm: lift[k].0,
                up_mm_min: lift[k].1,
                down_mm_min: retract[k].1,
            })
        } else {
            let one = OneStage::of(lift, retract);
            [
                Self {
                    mm: one.lift_mm,
                    up_mm_min: one.lift_speed_mm_min,
                    down_mm_min: one.retract_speed_mm_min,
                },
                Self::default(),
            ]
        }
    }
}

impl LayerDefV3 {
    /// This layer's moves for formats with one stage each way.
    pub fn one_stage(&self) -> OneStage {
        OneStage::of(
            [
                (self.lift_mm, self.lift_speed_mm_min),
                (self.lift2_mm, self.lift2_speed_mm_min),
            ],
            [
                (self.retract_mm, self.retract_speed_mm_min),
                (self.retract2_mm, self.retract2_speed_mm_min),
            ],
        )
    }

    pub fn from_layer(p: &LayerParams) -> Self {
        let m = &p.motion;
        Self {
            pause: 0,
            pause_z_mm: 0.0,
            z_mm: p.top_z_mm as f32,
            exposure_s: p.exposure_s as f32,
            light_off_delay_s: p.light_off_delay_s as f32,
            wait_before_lift_s: p.wait_before_lift_s as f32,
            wait_after_lift_s: p.wait_after_lift_s as f32,
            wait_after_retract_s: p.wait_after_retract_s as f32,
            lift_mm: m.lift_mm as f32,
            lift_speed_mm_min: m.lift_speed_mm_min as f32,
            lift2_mm: m.lift2_mm as f32,
            lift2_speed_mm_min: m.lift2_speed_mm_min as f32,
            retract_mm: m.retract_mm as f32,
            retract_speed_mm_min: m.retract_speed_mm_min as f32,
            retract2_mm: m.retract2_mm as f32,
            retract2_speed_mm_min: m.retract2_speed_mm_min as f32,
            pwm: p.pwm,
        }
    }

    fn read(r: &mut BeReader<'_>) -> Result<Self> {
        Ok(Self {
            pause: r.u16()?,
            pause_z_mm: r.f32()?,
            z_mm: r.f32()?,
            exposure_s: r.f32()?,
            light_off_delay_s: r.f32()?,
            wait_before_lift_s: r.f32()?,
            wait_after_lift_s: r.f32()?,
            wait_after_retract_s: r.f32()?,
            lift_mm: r.f32()?,
            lift_speed_mm_min: r.f32()?,
            lift2_mm: r.f32()?,
            lift2_speed_mm_min: r.f32()?,
            retract_mm: r.f32()?,
            retract_speed_mm_min: r.f32()?,
            retract2_mm: r.f32()?,
            retract2_speed_mm_min: r.f32()?,
            pwm: r.u16()?,
        })
    }

    fn write(&self, w: &mut BeWriter) {
        w.u16(self.pause);
        for v in [
            self.pause_z_mm,
            self.z_mm,
            self.exposure_s,
            self.light_off_delay_s,
            self.wait_before_lift_s,
            self.wait_after_lift_s,
            self.wait_after_retract_s,
            self.lift_mm,
            self.lift_speed_mm_min,
            self.lift2_mm,
            self.lift2_speed_mm_min,
            self.retract_mm,
            self.retract_speed_mm_min,
            self.retract2_mm,
            self.retract2_speed_mm_min,
        ] {
            w.f32(v);
        }
        w.u16(self.pwm);
    }
}

/// One layer: its settings and its encoded image.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerV3 {
    pub def: LayerDefV3,
    /// Encoded image (see [`rle`]), including the leading 0x55 and checksum.
    pub data: Vec<u8>,
}

/// The start of a GOO V3 file: its header, big preview and print
/// parameters, read without the layers (from the first [`HEAD_LEN`] bytes,
/// as a printer's web server hands them out).
#[derive(Debug, Clone, PartialEq)]
pub struct GooV3Head {
    pub header: HeaderV3,
    /// 290×290 RGB565 big-endian, as stored.
    pub big_preview: Vec<u8>,
    pub params: ParamsV3,
}

impl GooV3Head {
    /// Read the head of a GOO V3 file from its first bytes; anything after
    /// [`HEAD_LEN`] is ignored.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = BeReader::new(data);
        let header = HeaderV3::read(&mut r)?;
        r.take(SMALL_PREVIEW_LEN)?;
        r.expect(&CRLF, "separator after small preview")?;
        let big_preview = r.take(BIG_PREVIEW_LEN)?.to_vec();
        r.expect(&CRLF, "separator after large preview")?;
        let params = ParamsV3::read(&mut r)?;
        Ok(Self {
            header,
            big_preview,
            params,
        })
    }
}

/// A whole GOO V3 file.
#[derive(Debug, Clone, PartialEq)]
pub struct GooV3File {
    pub header: HeaderV3,
    /// 116×116 RGB565 big-endian, as stored.
    pub small_preview: Vec<u8>,
    /// 290×290 RGB565 big-endian, as stored.
    pub big_preview: Vec<u8>,
    pub params: ParamsV3,
    pub layers: Vec<LayerV3>,
}

impl GooV3File {
    /// Parse a complete file. Layer images are checked for framing only;
    /// use [`Self::check_layers`] to decode them.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = BeReader::new(data);
        let header = HeaderV3::read(&mut r)?;
        let small_preview = r.take(SMALL_PREVIEW_LEN)?.to_vec();
        r.expect(&CRLF, "separator after small preview")?;
        let big_preview = r.take(BIG_PREVIEW_LEN)?.to_vec();
        r.expect(&CRLF, "separator after large preview")?;
        let params_at = r.pos();
        let params = ParamsV3::read(&mut r)?;
        if params.layer_content_offset as usize != r.pos() {
            return Err(FormatError::BadValue {
                offset: params_at + 160,
                what: "layer content offset",
                detail: format!(
                    "{} (layers start at {})",
                    params.layer_content_offset,
                    r.pos()
                ),
            });
        }
        // Each record is at least LAYER_OVERHEAD bytes: bound the allocation by what the file can hold.
        let max_layers = r.remaining() / LAYER_OVERHEAD;
        let mut layers = Vec::with_capacity((params.layer_count as usize).min(max_layers));
        for _ in 0..params.layer_count {
            let def = LayerDefV3::read(&mut r)?;
            r.expect(&CRLF, "separator before layer data")?;
            let n = r.u32()? as usize;
            let image = r.take(n)?.to_vec();
            r.expect(&CRLF, "separator after layer data")?;
            layers.push(LayerV3 { def, data: image });
        }
        r.expect(&FOOTER, "GOO footer")?;
        if r.remaining() > 0 {
            return Err(FormatError::TrailingBytes {
                offset: r.pos(),
                count: r.remaining(),
            });
        }
        Ok(Self {
            header,
            small_preview,
            big_preview,
            params,
            layers,
        })
    }

    /// Serialize the file.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.to_bytes_with(|k| &self.layers[k].data).0
    }

    /// The file's bytes with each layer's image taken from `data(k)`
    /// rather than `layers[k].data`, so images held elsewhere are written
    /// without a copy; and where each image lies in those bytes.
    pub fn to_bytes_with<'a>(
        &'a self,
        data: impl Fn(usize) -> &'a [u8],
    ) -> (Vec<u8>, Vec<std::ops::Range<usize>>) {
        let size = LAYER_CONTENT_OFFSET
            + (0..self.layers.len())
                .map(|k| LAYER_OVERHEAD + data(k).len())
                .sum::<usize>()
            + FOOTER.len();
        let mut buf = Vec::with_capacity(size);
        let at = self
            .write_with(&mut buf, data)
            .expect("writing to memory does not fail");
        (buf, at)
    }

    /// Write the file to `out` piece by piece, each layer's image taken
    /// from `data(k)`, so no copy of the whole file is held; returns where
    /// each image lies in what was written.
    pub fn write_with<'a>(
        &'a self,
        out: &mut impl std::io::Write,
        data: impl Fn(usize) -> &'a [u8],
    ) -> std::io::Result<Vec<std::ops::Range<usize>>> {
        let mut w = BeWriter::with_capacity(LAYER_CONTENT_OFFSET);
        self.header.write(&mut w);
        w.bytes(&self.small_preview);
        w.bytes(&CRLF);
        w.bytes(&self.big_preview);
        w.bytes(&CRLF);
        self.params.write(&mut w);
        out.write_all(&w.buf)?;
        let mut pos = w.buf.len();
        let mut at = Vec::with_capacity(self.layers.len());
        for (k, l) in self.layers.iter().enumerate() {
            let image = data(k);
            w.buf.clear();
            l.def.write(&mut w);
            w.bytes(&CRLF);
            w.u32(image.len() as u32);
            out.write_all(&w.buf)?;
            pos += w.buf.len();
            at.push(pos..pos + image.len());
            out.write_all(image)?;
            out.write_all(&CRLF)?;
            pos += image.len() + CRLF.len();
        }
        out.write_all(&FOOTER)?;
        Ok(at)
    }

    pub fn pixel_count(&self) -> usize {
        usize::from(self.params.resolution_x) * usize::from(self.params.resolution_y)
    }

    /// Layer `i`'s image as runs, checked to cover exactly the screen.
    pub fn layer_runs(&self, i: usize) -> Result<Vec<rle::Run>> {
        let fail = |detail: String| FormatError::Layer { layer: i, detail };
        let runs = rle::decode_runs(&self.layers[i].data).map_err(|e| fail(e.to_string()))?;
        let pixels = self.pixel_count() as u64;
        let total: u64 = runs.iter().map(|r| u64::from(r.length)).sum();
        if total != pixels {
            return Err(fail(
                rle::DecodeError::PixelCount {
                    expected: pixels,
                    found: total,
                }
                .to_string(),
            ));
        }
        Ok(runs)
    }

    /// Decode and re-encode every layer in parallel. Returns per-layer lit
    /// pixel counts, or the first layer that fails to decode or does not
    /// re-encode to the same bytes (i.e. was not written by this encoding).
    pub fn check_layers(&self, threads: usize) -> Result<Vec<u64>> {
        let opts = rle::EncodeOptions::default();
        let check = |i: usize, l: &LayerV3| -> Result<u64> {
            let again = rle::encode_runs(&self.layer_runs(i)?, opts);
            if again.data != l.data {
                return Err(FormatError::Layer {
                    layer: i,
                    detail: "re-encoding gives different bytes".into(),
                });
            }
            Ok(again.lit_pixels)
        };
        parallel_map(&self.layers, threads, check)
    }

    /// Resin volume in mm³ from lit pixels
    /// (Σ lit pixels × pixel area × layer thickness).
    pub fn volume_mm3(&self, lit_per_layer: &[u64], pixel_area_mm2: f64) -> f64 {
        let mut prev_z = 0.0f64;
        let mut v = 0.0;
        for (l, &lit) in self.layers.iter().zip(lit_per_layer) {
            let z = rs_core::layers::round_um(f64::from(l.def.z_mm));
            v += lit as f64 * pixel_area_mm2 * rs_core::layers::round_um(z - prev_z);
            prev_z = z;
        }
        v
    }
}

/// The same print as a Phrozen `.prz` file: the GOO V3 container
/// unchanged, with every layer re-encoded without difference chunks
/// (the only difference between the two; files
/// without grey pixels come out identical). Layers are re-encoded on all
/// cores; `progress` hears 0..=1.
pub fn prz(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    use rayon::prelude::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let opts = rle::EncodeOptions {
        no_diff_chunks: true,
    };
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let layers = goo
        .layers
        .par_iter()
        .enumerate()
        .map(|(i, l)| {
            let data = rle::encode_runs(&goo.layer_runs(i)?, opts).data;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok(LayerV3 {
                def: l.def.clone(),
                data,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut header = goo.header.clone();
    let name = prz_printer_name(&header.printer_name.text());
    header.printer_name = FixedStr::from_text(&name);
    header.printer_type = FixedStr::from_text(&name);
    let prz = GooV3File {
        header,
        small_preview: goo.small_preview.clone(),
        big_preview: goo.big_preview.clone(),
        params: goo.params.clone(),
        layers,
    };
    Ok(prz.to_bytes())
}

/// The printer name a `.prz` header carries: for Phrozen's Revo printers,
/// the spelling files known to print on them use (Phrozen's own pages
/// write "16K"; the files, "16k"), cut to the field as every name is; any
/// other printer keeps its own name.
fn prz_printer_name(name: &str) -> String {
    use rs_core::profiles::{PHROZEN_REVO_14K, PHROZEN_REVO_16K, PHROZEN_REVO_16K_MAX};
    [
        (PHROZEN_REVO_16K_MAX, "Phrozen Sonic Mighty Revo 16k Max"),
        (PHROZEN_REVO_16K, "Phrozen Sonic Mighty Revo 16k"),
        (PHROZEN_REVO_14K, "Phrozen Sonic Mighty Revo"),
    ]
    .iter()
    .find(|(ours, _)| name.eq_ignore_ascii_case(ours))
    .map_or_else(|| name.to_owned(), |(_, file)| (*file).to_owned())
}

/// Map `f` over `items` on up to `threads` scoped threads, keeping order and
/// returning the first error by index.
pub(crate) fn parallel_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(usize, &T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let threads = threads.clamp(1, items.len().max(1));
    let chunk = items.len().div_ceil(threads).max(1);
    let parts: Vec<Result<Vec<R>>> = std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .enumerate()
            .map(|(c, part)| {
                let f = &f;
                s.spawn(move || {
                    part.iter()
                        .enumerate()
                        .map(|(k, it)| f(c * chunk + k, it))
                        .collect()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("layer worker panicked"))
            .collect()
    });
    let mut out = Vec::with_capacity(items.len());
    for p in parts {
        out.extend(p?);
    }
    Ok(out)
}

/// Convert RGB565 big-endian preview bytes to 8-bit RGB (low bits replicated).
pub fn rgb565_to_rgb(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() / 2 * 3);
    for &px in pixels.as_chunks::<2>().0 {
        let v = u16::from_be_bytes(px);
        let r = (v >> 11) as u8 & 0x1F;
        let g = (v >> 5) as u8 & 0x3F;
        let b = v as u8 & 0x1F;
        out.extend_from_slice(&[
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
        ]);
    }
    out
}

/// Convert 8-bit RGB to RGB565 big-endian preview bytes.
pub fn rgb_to_rgb565(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() / 3 * 2);
    for px in rgb.as_chunks::<3>().0 {
        let v = (u16::from(px[0] & 0xF8) << 8)
            | (u16::from(px[1] & 0xFC) << 3)
            | (u16::from(px[2]) >> 3);
        out.extend_from_slice(&v.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_file() -> GooV3File {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let planned = rs_core::plan_layer_count(&resin, 3);
        let params = rs_core::layer_params(&printer, &resin, &planned);
        let empty = rle::encode(
            &vec![0u8; printer.pixel_count()],
            rle::EncodeOptions::default(),
        )
        .data;
        GooV3File {
            header: HeaderV3::from_profiles(
                "OffGrid Slicer",
                "0.1.0",
                "2026-12-04T00:00:00.000Z",
                &printer,
                &resin,
            ),
            small_preview: vec![0; SMALL_PREVIEW_LEN],
            big_preview: vec![0; BIG_PREVIEW_LEN],
            params: ParamsV3::from_profiles(
                &printer,
                &resin,
                PrintTotals {
                    layer_count: 3,
                    print_time_s: 60,
                    volume_mm3: 0.0,
                },
            ),
            layers: params
                .iter()
                .map(|p| LayerV3 {
                    def: LayerDefV3::from_layer(p),
                    data: empty.clone(),
                })
                .collect(),
        }
    }

    #[test]
    fn resin_settings_come_back_from_a_file() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let mut resin = rs_core::fixtures::abs_like_v3_black_50um();
        resin.normal.exposure_s = 2.3;
        resin.bottom.exposure_s = 27.5;
        resin.bottom_layer_count = 4;
        resin.transition_layer_count = 6;
        resin.normal.pwm_percent = 80.0;
        let totals = || PrintTotals {
            layer_count: 3,
            print_time_s: 60,
            volume_mm3: 0.0,
        };
        let params = ParamsV3::from_profiles(&printer, &resin, totals());
        let back = params.resin_settings(&ResinProfile::elegoo_saturn_4_ultra_default());
        assert_eq!(ParamsV3::from_profiles(&printer, &back, totals()), params);
        assert_eq!(back.normal.exposure_s, 2.3);
        assert_eq!(back.bottom.exposure_s, 27.5);
        assert_eq!(
            (back.bottom_layer_count, back.transition_layer_count),
            (4, 6)
        );
        assert_eq!(back.normal.pwm_percent, 80.0);
        assert_eq!(back.normal.layer_height_um, resin.normal.layer_height_um);
    }

    #[test]
    fn layout_constants() {
        assert_eq!(PARAMS_OFFSET, 195_310);
        assert_eq!(LAYER_CONTENT_OFFSET, 195_477);
        let f = tiny_file();
        let mut w = BeWriter::default();
        f.params.write(&mut w);
        assert_eq!(w.buf.len(), PARAMS_LEN);
        let mut w = BeWriter::default();
        f.header.write(&mut w);
        assert_eq!(w.buf.len(), HEADER_LEN);
        let mut w = BeWriter::default();
        f.layers[0].def.write(&mut w);
        assert_eq!(w.buf.len(), LAYER_DEF_LEN);
    }

    #[test]
    fn write_then_parse_round_trips() {
        let f = tiny_file();
        let bytes = f.to_bytes();
        assert_eq!(
            bytes.len(),
            LAYER_CONTENT_OFFSET + 3 * (LAYER_OVERHEAD + 6) + FOOTER.len()
        );
        let back = GooV3File::parse(&bytes).unwrap();
        assert_eq!(back, f);
        assert_eq!(back.check_layers(2).unwrap(), vec![0, 0, 0]);
    }

    /// Images taken from elsewhere give the same file, and the ranges
    /// point at each layer's image in it.
    /// A printer hands out a file's first bytes: they are enough for its
    /// header, big preview and print parameters, and fewer are refused.
    #[test]
    fn the_head_is_read_from_the_first_bytes() {
        let file = tiny_file();
        let bytes = file.to_bytes();
        let head = GooV3Head::parse(&bytes[..HEAD_LEN]).unwrap();
        assert_eq!(head.header, file.header);
        assert_eq!(head.big_preview, file.big_preview);
        assert_eq!(head.params, file.params);
        assert!(GooV3Head::parse(&bytes[..HEAD_LEN - 1]).is_err());
    }

    #[test]
    fn images_written_from_elsewhere() {
        let f = tiny_file();
        let held: Vec<Vec<u8>> = f.layers.iter().map(|l| l.data.clone()).collect();
        let (bytes, at) = f.to_bytes_with(|k| &held[k]);
        assert_eq!(bytes, f.to_bytes());
        assert_eq!(at.len(), held.len());
        for (r, image) in at.iter().zip(&held) {
            assert_eq!(&bytes[r.clone()], &image[..]);
        }
    }

    #[test]
    fn rejects_damaged_files() {
        let bytes = tiny_file().to_bytes();
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(matches!(
            GooV3File::parse(&bad),
            Err(FormatError::BadMarker { offset: 0, .. })
        ));
        let mut bad = bytes.clone();
        bad.push(0);
        assert!(matches!(
            GooV3File::parse(&bad),
            Err(FormatError::TrailingBytes { count: 1, .. })
        ));
        assert!(matches!(
            GooV3File::parse(&bytes[..bytes.len() - 1]),
            Err(FormatError::Truncated { .. })
        ));
        // A huge layer count must fail cleanly rather than allocate.
        let mut bad = bytes.clone();
        bad[PARAMS_OFFSET..PARAMS_OFFSET + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(GooV3File::parse(&bad).is_err());
    }

    #[test]
    fn rgb565_packing() {
        let rgb = [0xFF, 0x80, 0x10, 0, 0, 0];
        let packed = rgb_to_rgb565(&rgb);
        assert_eq!(packed, [0xFC, 0x02, 0x00, 0x00]);
        assert_eq!(rgb565_to_rgb(&packed), [0xFF, 0x82, 0x10, 0, 0, 0]);
    }

    #[test]
    fn prz_keeps_the_container_and_drops_difference_chunks() {
        let printer = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let planned = rs_core::plan_layer_count(&resin, 2);
        let params = rs_core::layer_params(&printer, &resin, &planned);
        // Grey steps of a few levels, so the GOO encoding uses difference chunks.
        let raster =
            |k: usize| -> Vec<u8> { (0..32).map(|j| (100 + (j % 5) * 3 + k) as u8).collect() };
        let goo = GooV3File {
            header: HeaderV3::from_profiles("OffGrid Slicer", "0.1.0", "x", &printer, &resin),
            small_preview: vec![1; SMALL_PREVIEW_LEN],
            big_preview: vec![2; BIG_PREVIEW_LEN],
            params: ParamsV3::from_profiles(
                &printer,
                &resin,
                PrintTotals {
                    layer_count: 2,
                    print_time_s: 60,
                    volume_mm3: 1.0,
                },
            ),
            layers: params
                .iter()
                .enumerate()
                .map(|(k, p)| LayerV3 {
                    def: LayerDefV3::from_layer(p),
                    data: rle::encode(&raster(k), rle::EncodeOptions::default()).data,
                })
                .collect(),
        };
        let done = std::sync::Mutex::new(0.0f64);
        let bytes = prz(&goo, &|f| {
            let mut d = done.lock().unwrap();
            *d = d.max(f);
        })
        .unwrap();
        assert_eq!(*done.lock().unwrap(), 1.0);
        let back = GooV3File::parse(&bytes).unwrap();
        assert_eq!(back.header, goo.header);
        // A Phrozen Revo's header names it as files known to print do.
        for (ours, file) in [
            (
                rs_core::profiles::PHROZEN_REVO_16K_MAX,
                "Phrozen Sonic Mighty Revo 16k Ma",
            ),
            (
                rs_core::profiles::PHROZEN_REVO_16K,
                "Phrozen Sonic Mighty Revo 16k",
            ),
            (
                rs_core::profiles::PHROZEN_REVO_14K,
                "Phrozen Sonic Mighty Revo",
            ),
        ] {
            let mut revo = goo.clone();
            revo.header.printer_name = FixedStr::from_text(ours);
            let back = GooV3File::parse(&prz(&revo, &|_| {}).unwrap()).unwrap();
            assert_eq!(back.header.printer_name.text(), file);
            assert_eq!(back.header.printer_type.text(), file);
        }
        assert_eq!(back.params, goo.params);
        assert_eq!(back.small_preview, goo.small_preview);
        assert_eq!(back.big_preview, goo.big_preview);
        let no_diff = rle::EncodeOptions {
            no_diff_chunks: true,
        };
        for (k, (l, orig)) in back.layers.iter().zip(&goo.layers).enumerate() {
            assert_eq!(l.def, orig.def);
            assert_ne!(
                l.data, orig.data,
                "layer {k} should have had difference chunks"
            );
            assert_eq!(l.data, rle::encode(&raster(k), no_diff).data);
            assert_eq!(rle::decode(&l.data, 32).unwrap(), raster(k));
        }
    }
}
