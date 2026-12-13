//! Scoring candidate orientations from their feature vectors.

use crate::OrientError;
use crate::features::{FEATURE_COUNT, FeatureVector};

/// Scores candidate orientations. **Lower is better.** Implementations must
/// be pure: the same features give the same scores, in any batch.
pub trait OrientModel: Send + Sync {
    /// Short name for logs and the UI.
    fn name(&self) -> String;
    /// One score per feature vector, in order.
    fn score(&self, features: &[FeatureVector]) -> Result<Vec<f64>, OrientError>;
    /// How each feature contributed to a score, if the model is additive.
    fn terms(&self, _features: &FeatureVector) -> Option<FeatureVector> {
        None
    }
}

/// Weight presets for the built-in scorer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Fewest and shortest supports.
    MinimiseSupports,
    /// Lowest height (fewest layers), then small peel forces.
    Fastest,
    /// Fewest support marks on the model's surface.
    BestSurface,
    /// A mix of all of them.
    Balanced,
}

impl Preset {
    pub const ALL: [Self; 4] = [
        Self::Balanced,
        Self::MinimiseSupports,
        Self::Fastest,
        Self::BestSurface,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MinimiseSupports => "Minimise supports",
            Self::Fastest => "Fastest",
            Self::BestSurface => "Best surface",
            Self::Balanced => "Balanced",
        }
    }
}

/// The built-in scorer: a weighted sum of the features.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heuristic {
    /// One weight per feature, in [`crate::FEATURE_NAMES`] order.
    pub weights: FeatureVector,
}

impl Heuristic {
    pub fn preset(p: Preset) -> Self {
        // Weights are set so a typical spread of each feature over the
        // candidates (measured on a 150k-triangle figurine) contributes
        // roughly the share the preset wants.
        // overhang, support volume, on model, peak section, minima, height,
        // suction, plate contact
        let weights = match p {
            Preset::MinimiseSupports => [1.8, 4.7, 1.2, 0.3, 0.04, 0.05, 5.0, 0.0],
            Preset::Fastest => [0.45, 1.2, 0.6, 0.55, 0.01, 0.55, 5.0, 0.0],
            Preset::BestSurface => [1.4, 1.2, 4.6, 0.3, 0.02, 0.05, 5.0, 0.0],
            Preset::Balanced => [1.4, 2.4, 2.3, 0.75, 0.03, 0.13, 5.0, 0.0],
        };
        Self { weights }
    }
}

impl Default for Heuristic {
    fn default() -> Self {
        Self::preset(Preset::Balanced)
    }
}

impl OrientModel for Heuristic {
    fn name(&self) -> String {
        "built-in".into()
    }

    fn score(&self, features: &[FeatureVector]) -> Result<Vec<f64>, OrientError> {
        Ok(features
            .iter()
            .map(|f| (0..FEATURE_COUNT).map(|i| self.weights[i] * f[i]).sum())
            .collect())
    }

    fn terms(&self, f: &FeatureVector) -> Option<FeatureVector> {
        Some(std::array::from_fn(|i| self.weights[i] * f[i]))
    }
}
