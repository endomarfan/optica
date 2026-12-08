//! Album-calibrated quality decisions (web preset).
//!
//! **Do not change weights without re-running `album_tune` on the D5100 sample.**
//! Metric math lives in `smart::score`; this module only holds gates, floors, and
//! codec policy (chroma / two-pass / webp filters).
//!
//! ## Preview vs Full scoring
//! - **Preview** (`ScoreMode::Preview`): ranks quality on ~800px thumbs (global tiles only).
//! - **Full** (`ScoreMode::Full`): acceptance gate on multi-scale + high-freq.
//! - `preview_min_score` is slightly looser than Full so binary-search can open;
//!   only Full decides whether an encode is good enough to keep.

use crate::formats::{ContentKind, ContentProfile};

/// Web-quality policy (default product behavior).
///
/// Unit struct for now — one preset. Future: `archive` / `tiny` variants.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct QualityPolicy;

/// libwebp deblocking / SNS knobs (album-tuned for skin/sky).
#[derive(Debug, Clone, Copy)]
pub(crate) struct WebpFilterParams {
    pub filter_strength: i32,
    pub filter_sharpness: i32,
    pub sns_strength: i32,
}

impl QualityPolicy {
    /// Default product preset (album-tuned “web”).
    pub fn web() -> Self {
        Self
    }

    // --- Smart search -------------------------------------------------------

    /// Full-res multi-scale gate for smart quality search.
    ///
    /// Album ladder @ full-res (D5100 sample):
    ///   q52 mean 0.976 / worst 0.965 · q60 0.978 / 0.968 · q75 0.985 / 0.977
    /// Full-res gate ~0.968 @q75 → smart lands near q55–62.
    pub fn min_score(&self, quality: u8, profile: &ContentProfile) -> f64 {
        let mut s = if quality <= 55 {
            0.960
        } else if quality <= 65 {
            0.965
        } else if quality <= 75 {
            0.968
        } else if quality <= 85 {
            0.972
        } else {
            0.977
        };
        if matches!(profile.kind, ContentKind::Graphic) {
            s = (s + 0.006_f64).min(0.986);
        }
        if profile.is_color_critical() {
            s = (s + 0.002_f64).min(0.984);
        }
        s
    }

    /// Lowest quality smart may search (color-critical keeps more rate).
    ///
    /// Graphics sit at 85 because the JPEG/WebP encoders already floor graphic
    /// content there for text and edge protection — searching below that just
    /// re-encodes identical bytes, burning ~8 encodes for nothing.
    pub fn quality_floor(&self, profile: &ContentProfile) -> u8 {
        match profile.kind {
            ContentKind::Graphic => 85,
            _ if profile.is_color_critical() => 50,
            _ => 46,
        }
    }

    /// Preview binary-search gate: slightly looser than full (Preview scorer only).
    pub fn preview_min_score(&self, full_min: f64) -> f64 {
        (full_min - 0.005).max(0.90)
    }

    /// Gate when auto remounts the container (e.g. photo PNG → WebP).
    ///
    /// Cross-format scores run ~0.03–0.04 lower than same-container JPEG→JPEG
    /// on the same gate; soften slightly so remount is not blocked for no reason.
    pub fn cross_format_min_score(&self, same_container_min: f64) -> f64 {
        (same_container_min - 0.04).max(0.92)
    }

    /// Longest edge for quality binary-search preview.
    pub fn search_edge(&self) -> u32 {
        800
    }

    pub fn climb_step(&self) -> u8 {
        2
    }

    pub fn climb_max_steps(&self) -> u8 {
        8
    }

    pub fn probe_down(&self) -> u8 {
        3
    }

    /// Only probe lower quality when full-res score clears the gate by this margin.
    pub fn probe_margin(&self) -> f64 {
        0.004
    }

    // --- Two-pass (non-smart encode) ----------------------------------------

    pub fn two_pass_min_score(&self, quality: f32) -> f64 {
        if quality >= 85.0 {
            0.978
        } else if quality >= 75.0 {
            0.974
        } else if quality >= 65.0 {
            0.970
        } else {
            0.966
        }
    }

    pub fn two_pass_max_drop(&self, quality: f32) -> f64 {
        if quality >= 85.0 {
            0.002
        } else if quality >= 75.0 {
            0.003
        } else {
            0.005
        }
    }

    // --- JPEG chroma Auto ---------------------------------------------------

    /// Returns `(h, v)` chroma sampling pixel sizes for Auto mode.
    ///
    /// Lossless is handled by the caller via `CompressionMode`.
    pub fn jpeg_auto_chroma(
        &self,
        quality: f32,
        profile: &ContentProfile,
        content_aware: bool,
    ) -> (u8, u8) {
        // Graphics / high quality: full chroma (no bleed on text/edges).
        // Color-critical photos (skin/sky): keep at least 4:2:2 even at lower q.
        // Economy greyscale-ish photos: 4:2:0 ok below q50.
        if quality >= 86.0 || (content_aware && matches!(profile.kind, ContentKind::Graphic)) {
            (1, 1) // 4:4:4
        } else if quality >= 50.0 || profile.is_color_critical() {
            // 4:2:2 — cleaner skin/sky than 4:2:0; color-critical never drops to 4:2:0.
            (2, 1)
        } else {
            (2, 2) // 4:2:0
        }
    }

    // --- WebP filter knobs (color-critical path) ----------------------------

    pub fn webp_filter_params(&self, profile: &ContentProfile, quality: f32) -> WebpFilterParams {
        let photo = matches!(profile.kind, ContentKind::Photo);
        let color_critical = profile.is_color_critical();
        let filter_strength = if photo {
            if color_critical {
                if quality >= 80.0 { 14 } else { 20 }
            } else if quality >= 82.0 {
                18
            } else {
                26
            }
        } else if quality >= 85.0 {
            25
        } else {
            35
        };
        let filter_sharpness = if color_critical {
            7
        } else if photo {
            6
        } else {
            4
        };
        let sns_strength = if color_critical {
            16
        } else if photo {
            22
        } else {
            30
        };
        WebpFilterParams {
            filter_strength,
            filter_sharpness,
            sns_strength,
        }
    }
}
