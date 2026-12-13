//! Printer hardware description.

use serde::{Deserialize, Serialize};

/// Static description of an MSLA printer: screen, build volume and how the
/// image must be oriented for it.
///
/// JSON files use the field names below. They must give the screen and
/// build size ([`PrinterProfile::REQUIRED`]); other missing fields take the
/// Saturn 4 Ultra's values (see [`PrinterProfile::default`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrinterProfile {
    /// Display name written into files, e.g. "Elegoo Saturn 4 Ultra".
    pub name: String,
    /// Short model code used by profile databases, e.g. "esat4u".
    pub model_code: String,
    /// LCD resolution in pixels along X.
    pub resolution_x: u32,
    /// LCD resolution in pixels along Y.
    pub resolution_y: u32,
    /// Printable area along X, millimetres.
    pub size_x_mm: f64,
    /// Printable area along Y, millimetres.
    pub size_y_mm: f64,
    /// Maximum build height, millimetres.
    pub size_z_mm: f64,
    /// The printer mirrors the image along X.
    pub mirror_x: bool,
    /// The printer mirrors the image along Y.
    pub mirror_y: bool,
    /// Release is done by tilting the vat rather than by Z lift/retract moves.
    pub tilt_release: bool,
    /// Layer images must be rotated by 90 degrees for this printer.
    pub rotate_image: bool,
    /// Screen light-uniformity mask (off unless measured and switched on).
    pub lcd_mask: crate::mask::LcdMask,
    /// The kind of print file the printer reads, by the app's format id
    /// (`goo`, `goo5`, `sl1`, `pwmx`, …); empty for GOO V3.
    pub file_format: String,
    /// The printer's own G-code for G-code driven files (CWS, zip with
    /// G-code); a part left empty is written as built in.
    pub gcode: GcodeTemplate,
    /// How a Prusa SL1 / SL1S tilts its vat (written into SL1 files).
    pub sl1_tilt: Sl1Tilt,
    /// How the app sends print files to it over the network.
    pub network: Network,
}

/// How print files reach a printer over the network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    /// By its print file: GOO files go by Elegoo's own protocol, others as
    /// set up under Other network printers.
    #[default]
    ByFile,
    /// Elegoo's own protocol (SDCP), as the Saturn 4 Ultra and Mars 5
    /// Ultra use.
    Elegoo,
    /// As set up under Other network printers (or Prusa).
    Other,
}

impl Network {
    /// Whether files go by Elegoo's protocol, for a printer printing
    /// files of `format` (by format id).
    pub fn is_elegoo(self, format: &str) -> bool {
        match self {
            Self::ByFile => matches!(format, "goo" | "goo5"),
            Self::Elegoo => true,
            Self::Other => false,
        }
    }
}

/// The vat tilt of a Prusa SL1 / SL1S, as PrusaSlicer describes it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sl1Tilt {
    pub speed: TiltSpeed,
    /// A layer lighting more than this share of the screen, percent, is
    /// large and tilts slowly; smaller ones tilt fast.
    pub area_fill_pct: f64,
}

impl Default for Sl1Tilt {
    fn default() -> Self {
        Self {
            speed: TiltSpeed::Fast,
            area_fill_pct: 50.0,
        }
    }
}

/// The tilt the resin asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TiltSpeed {
    /// Fast tilts for small layers, slow ones for large.
    #[default]
    Fast,
    /// Slow tilts on every layer.
    Slow,
    /// The slowest tilts, for thick resins.
    HighViscosity,
}

/// G-code templates, in parts, with `[[name]]` placeholders (common names,
/// so existing printer templates can be pasted in). An empty
/// part is replaced by the built-in G-code for that part.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GcodeTemplate {
    /// Comments describing the print, before everything else.
    pub header: String,
    /// Once, before the first layer.
    pub start: String,
    /// For every layer.
    pub layer: String,
    /// Once, after the last layer.
    pub end: String,
    /// When a print over USB is stopped.
    pub stop: String,
}

impl GcodeTemplate {
    /// No part is set: the G-code is all built in.
    pub fn is_empty(&self) -> bool {
        [
            &self.header,
            &self.start,
            &self.layer,
            &self.end,
            &self.stop,
        ]
        .iter()
        .all(|p| p.trim().is_empty())
    }
}

impl Default for PrinterProfile {
    fn default() -> Self {
        Self::elegoo_saturn_4_ultra()
    }
}

impl PrinterProfile {
    /// Elegoo Saturn 4 Ultra (12K mono, tilt release, GOO V3 files).
    pub fn elegoo_saturn_4_ultra() -> Self {
        Self::from_pixel_pitch(
            "Elegoo Saturn 4 Ultra",
            "esat4u",
            [11520, 5120],
            [218.88, 122.88, 220.0],
            [false, true],
            true,
        )
    }

    /// A printer whose image is not rotated, from its screen resolution,
    /// printable area `[x, y, z]` in mm and mirror flags `[x, y]`.
    pub fn from_pixel_pitch(
        name: &str,
        model_code: &str,
        resolution: [u32; 2],
        size_mm: [f64; 3],
        mirror: [bool; 2],
        tilt_release: bool,
    ) -> Self {
        Self {
            name: name.into(),
            model_code: model_code.into(),
            resolution_x: resolution[0],
            resolution_y: resolution[1],
            size_x_mm: size_mm[0],
            size_y_mm: size_mm[1],
            size_z_mm: size_mm[2],
            mirror_x: mirror[0],
            mirror_y: mirror[1],
            tilt_release,
            rotate_image: false,
            lcd_mask: crate::mask::LcdMask::default(),
            file_format: String::new(),
            network: Network::ByFile,
            gcode: GcodeTemplate::default(),
            sl1_tilt: Sl1Tilt::default(),
        }
    }

    /// The same printer reading print files of `format` (see `file_format`).
    pub fn reading(mut self, format: &str) -> Self {
        self.file_format = format.into();
        self
    }

    /// A custom printer described the way spec sheets do: resolution, pixel
    /// pitch in micrometres and build height. The printable area is
    /// resolution × pitch.
    pub fn custom(
        name: &str,
        resolution: [u32; 2],
        pixel_um: [f64; 2],
        height_mm: f64,
        mirror: [bool; 2],
    ) -> Self {
        let size = |n: u32, um: f64| (f64::from(n) * um / 1000.0 * 1e6).round() / 1e6;
        Self::from_pixel_pitch(
            name,
            "custom",
            resolution,
            [
                size(resolution[0], pixel_um[0]),
                size(resolution[1], pixel_um[1]),
                height_mm,
            ],
            mirror,
            false,
        )
    }

    /// Pixel pitch along X in millimetres.
    pub fn pixel_size_x_mm(&self) -> f64 {
        self.size_x_mm / f64::from(self.resolution_x)
    }

    /// Pixel pitch along Y in millimetres.
    pub fn pixel_size_y_mm(&self) -> f64 {
        self.size_y_mm / f64::from(self.resolution_y)
    }

    /// Area of one pixel in square millimetres.
    pub fn pixel_area_mm2(&self) -> f64 {
        self.pixel_size_x_mm() * self.pixel_size_y_mm()
    }

    /// Number of pixels on the screen.
    pub fn pixel_count(&self) -> usize {
        self.resolution_x as usize * self.resolution_y as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturn_4_ultra_pixel_pitch() {
        let p = PrinterProfile::elegoo_saturn_4_ultra();
        assert!((p.pixel_size_x_mm() - 0.019).abs() < 1e-12);
        assert!((p.pixel_size_y_mm() - 0.024).abs() < 1e-12);
        assert_eq!(p.pixel_count(), 58_982_400);
    }
}
