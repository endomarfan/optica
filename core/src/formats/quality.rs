//! Shared quality helpers: perceptual gates for multi-pass encodes.

use image::DynamicImage;

use crate::policy::QualityPolicy;
use crate::smart::score::{ScoreMode, score_candidate};

/// Prefer `lo` only if smaller **and** nearly as good as `hi` (and original).
///
/// Absolute score alone is not enough: a q−4 pass can still clear the gate while
/// visibly greying skin/sky vs the higher-quality encode.
pub(crate) fn prefer_quality_size(
    original: &DynamicImage,
    hi: Vec<u8>,
    lo: Vec<u8>,
    quality: f32,
) -> Vec<u8> {
    if lo.is_empty() || lo.len() >= hi.len() {
        return hi;
    }
    let policy = QualityPolicy::web();
    let min = policy.two_pass_min_score(quality);
    let max_drop = policy.two_pass_max_drop(quality);

    match (
        score_candidate(original, &lo, ScoreMode::Full),
        score_candidate(original, &hi, ScoreMode::Full),
    ) {
        (Some(s_lo), Some(s_hi)) if s_lo >= min && s_lo + max_drop >= s_hi => lo,
        (Some(s_lo), None) if s_lo >= min => lo,
        _ => hi,
    }
}
