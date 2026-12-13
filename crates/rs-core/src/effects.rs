//! Layer-image quality settings: anti-aliasing, blur and grey offset.
//!
//! These are slicer settings, not part of the resin profile. XY and shrink compensation live in the resin
//! profile instead ([`crate::ResinProfile`]).

use serde::{Deserialize, Serialize};

use crate::profiles::{FieldError, ProfileError};

/// Anti-aliasing level. By default edge pixels get grey ramps along each
/// stair step of the outline, `2 × level` pixels at most; with [`ImageEffects::hd_anti_aliasing`] they get a
/// grey for how much of the pixel the cross-section covers, rounded to
/// `level` steps. GOO printers take 2, 4, 8 and 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AntiAliasing {
    /// Pixels are lit when their centre is inside the cross-section.
    #[default]
    Off,
    X2,
    X4,
    X8,
    X16,
}

impl AntiAliasing {
    pub const ALL: [Self; 5] = [Self::Off, Self::X2, Self::X4, Self::X8, Self::X16];

    /// Number of coverage steps (1 when off).
    pub fn level(self) -> u8 {
        match self {
            Self::Off => 1,
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
        }
    }

    /// From a level number: 0 or 1 = off, 2, 4, 8, 16.
    pub fn from_level(level: u32) -> Option<Self> {
        match level {
            0 | 1 => Some(Self::Off),
            2 => Some(Self::X2),
            4 => Some(Self::X4),
            8 => Some(Self::X8),
            16 => Some(Self::X16),
            _ => None,
        }
    }

    pub fn is_on(self) -> bool {
        self != Self::Off
    }
}

/// Largest blur radius, pixels.
pub const MAX_BLUR_PX: u32 = 30;

/// What slicing does to the inside of a model, away from its surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InteriorMode {
    /// Fully lit, as the model is.
    #[default]
    Solid,
    /// Lit at [`ImageEffects::interior_dim_pct`] of full light.
    Dim,
    /// Left out but for square-grid walls (a hollow print without
    /// hollowing the mesh; the inside keeps liquid resin unless drained).
    Grid,
    /// Left out but for grid walls turned 45°.
    Diagonal,
    /// Left out but for square beams along x, y and z.
    Lattice,
    /// Left out but for one connected gyroid wall, which drains.
    Gyroid,
}

/// Post-processing of every layer image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageEffects {
    pub anti_aliasing: AntiAliasing,
    /// HD anti-aliasing: measured pixel coverage instead of stair-step
    /// ramps (off by default).
    pub hd_anti_aliasing: bool,
    /// Blur radius in pixels (0 = off): a separable tent filter whose weight
    /// reaches zero `blur_px` pixels from the centre.
    pub blur_px: u32,
    /// Dilate blur: pixels the model fills completely stay fully lit, so
    /// the blur only adds grey outside the edge and never thins the part.
    pub dilate_blur: bool,
    /// Minimum grey level in percent for any pixel that is not black:
    /// `v → v·(255−G)/255 + G` with `G = ⌊offset·255/100⌋` ("grey offset").
    /// Raises faint edge pixels to a level that still cures.
    pub grey_offset_pct: u8,
    /// Anti-alias and blur supports and rafts too. Off by default:
    /// supports stay hard-edged at full light.
    pub effects_on_supports: bool,
    /// What happens inside the model.
    pub interior: InteriorMode,
    /// Solid kept inside every outline, µm.
    pub interior_wall_um: u32,
    /// Solid kept under top and over bottom surfaces, µm.
    pub interior_skin_um: u32,
    /// Light inside when dimming, percent.
    pub interior_dim_pct: u8,
    /// Grid walls: distance between them and their thickness, µm.
    pub infill_pitch_um: u32,
    pub infill_line_um: u32,
}

impl Default for ImageEffects {
    fn default() -> Self {
        Self {
            anti_aliasing: AntiAliasing::Off,
            hd_anti_aliasing: false,
            blur_px: 0,
            dilate_blur: false,
            grey_offset_pct: 0,
            effects_on_supports: false,
            interior: InteriorMode::Solid,
            interior_wall_um: 1500,
            interior_skin_um: 1000,
            interior_dim_pct: 70,
            infill_pitch_um: 6000,
            infill_line_um: 800,
        }
    }
}

impl ImageEffects {
    /// True when the output is not plain black and white.
    pub fn is_active(&self) -> bool {
        self.anti_aliasing.is_on() || self.blur_px > 0
    }

    pub fn validate(&self) -> Result<(), ProfileError> {
        use crate::limits as lim;
        let mut errors = Vec::new();
        let mut range = |field: &str, v: u32, limit: lim::Limit, unit: &str| {
            if !limit.contains(f64::from(v)) {
                let (lo, hi) = (limit.min, limit.max);
                errors.push(FieldError {
                    field: field.into(),
                    message: format!("{v} {unit} is out of range (allowed {lo} to {hi} {unit})"),
                });
            }
        };
        range("blur_px", self.blur_px, lim::BLUR_PX, "px");
        range(
            "grey_offset_pct",
            u32::from(self.grey_offset_pct),
            lim::GREY_OFFSET_PCT,
            "%",
        );
        range(
            "interior_wall_um",
            self.interior_wall_um,
            lim::INTERIOR_WALL_UM,
            "µm",
        );
        range(
            "interior_skin_um",
            self.interior_skin_um,
            lim::INTERIOR_SKIN_UM,
            "µm",
        );
        range(
            "interior_dim_pct",
            u32::from(self.interior_dim_pct),
            lim::INTERIOR_DIM_PCT,
            "%",
        );
        range(
            "infill_line_um",
            self.infill_line_um,
            lim::INFILL_LINE_UM,
            "µm",
        );
        range(
            "infill_pitch_um",
            self.infill_pitch_um,
            lim::infill_pitch_um(f64::from(self.infill_line_um)),
            "µm",
        );
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ProfileError::Invalid(errors))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_json() {
        for a in AntiAliasing::ALL {
            assert_eq!(AntiAliasing::from_level(u32::from(a.level())), Some(a));
        }
        assert_eq!(AntiAliasing::from_level(3), None);
        let e = ImageEffects {
            anti_aliasing: AntiAliasing::X8,
            hd_anti_aliasing: true,
            blur_px: 2,
            dilate_blur: false,
            grey_offset_pct: 20,
            effects_on_supports: false,
            ..ImageEffects::default()
        };
        // Settings saved before the HD option existed still load.
        let old: ImageEffects =
            serde_json::from_str(r#"{"anti_aliasing":"X8","grey_offset_pct":20}"#).unwrap();
        assert!(!old.hd_anti_aliasing && old.anti_aliasing == AntiAliasing::X8);
        let back: ImageEffects = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back, e);
        assert!(e.validate().is_ok() && e.is_active());
        assert!(!ImageEffects::default().is_active());
        assert!(ImageEffects { blur_px: 31, ..e }.validate().is_err());
        let d = ImageEffects::default();
        assert!(d.validate().is_ok());
        assert!(
            ImageEffects {
                infill_pitch_um: 800,
                ..d
            }
            .validate()
            .is_err()
        );
        assert!(
            ImageEffects {
                interior_wall_um: 50,
                ..d
            }
            .validate()
            .is_err()
        );
        // Interior settings saved and read back.
        let g = ImageEffects {
            interior: InteriorMode::Grid,
            ..d
        };
        let back: ImageEffects = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back, g);
    }
}
