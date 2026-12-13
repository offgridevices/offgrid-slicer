//! How a model made with Add shape or text was made, kept with the model
//! (and in project files) so it can be made again with other settings.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The kind of solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Cube,
    Sphere,
    Cylinder,
    Cone,
    Pyramid,
    Ring,
    Text,
    /// A relief or lithophane made from a picture's brightness.
    Picture,
}

/// Where text letters come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeFont {
    Sans,
    Mono,
    /// A `.ttf`, `.otf` or `.ttc` file (its first face).
    File(PathBuf),
}

/// A shape's or text's settings; the fields a kind does not use keep
/// their values, so switching kinds and back loses nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeRecipe {
    pub kind: ShapeKind,
    /// Width, depth, height (mm); round shapes use the first as diameter.
    pub size_mm: [f64; 3],
    /// Ring: thickness of the tube (mm).
    pub tube_mm: f64,
    pub text: String,
    pub letter_mm: f64,
    /// How far the letters stand up (mm).
    pub depth_mm: f64,
    /// Text stands on a plate this thick (0: letters alone).
    pub base_mm: f64,
    pub font: ShapeFont,
    #[serde(default)]
    pub picture: PictureRecipe,
}

/// A picture made solid: a slab whose thickness follows its brightness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PictureRecipe {
    /// The picture (PNG).
    pub file: Option<PathBuf>,
    /// Across the picture, mm; its height follows its proportions.
    pub width_mm: f64,
    /// The slab's thinnest, mm.
    pub base_mm: f64,
    /// How much thicker the slab gets at the other end of the brightness
    /// scale, mm.
    pub relief_mm: f64,
    /// Darker is thicker, as a lithophane held to the light needs;
    /// otherwise lighter is higher, as a relief.
    pub darker_thicker: bool,
}

impl Default for PictureRecipe {
    fn default() -> Self {
        Self {
            file: None,
            width_mm: 100.0,
            base_mm: 0.8,
            relief_mm: 2.4,
            darker_thicker: true,
        }
    }
}

impl Default for ShapeRecipe {
    fn default() -> Self {
        Self {
            kind: ShapeKind::Cube,
            size_mm: [20.0, 20.0, 20.0],
            tube_mm: 6.0,
            text: "Text".into(),
            letter_mm: 10.0,
            depth_mm: 2.0,
            base_mm: 0.0,
            font: ShapeFont::Sans,
            picture: PictureRecipe::default(),
        }
    }
}
