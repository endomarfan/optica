//! Tooling façade for album A/B (`album_tune`) and offline scoring.
//!
//! **Not a stable product metrics API.** Uses [`ScoreMode::Full`] only
//! (the acceptance gate). Prefer in-tree harnesses over depending on this
//! surface from external crates without pinning.

use image::DynamicImage;

use crate::Result;
use crate::smart::score::ScoreMode;

/// Decode with EXIF orientation baked in (same path as the optimizer).
pub fn load_oriented(data: &[u8]) -> Result<DynamicImage> {
    crate::formats::load_oriented(data)
}

/// Perceptual score in [0, 1] (full multi-scale gate).
pub fn score_images(a: &DynamicImage, b: &DynamicImage) -> f64 {
    crate::smart::score::score_images(a, b, ScoreMode::Full)
}

/// Decode candidate bytes and score vs an already-decoded original.
pub fn score_candidate(original: &DynamicImage, candidate: &[u8]) -> Option<f64> {
    crate::smart::score::score_candidate(original, candidate, ScoreMode::Full)
}
