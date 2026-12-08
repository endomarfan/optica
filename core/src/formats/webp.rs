use std::time::Instant;

use crate::config::{CompressionMode, OptimizationConfig};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::{OptimizationResult, prefer_smaller};

use super::quality::prefer_quality_size;
use super::{ContentKind, ContentProfile, apply_glitch, apply_max_edge, encode_to};
use crate::OpticaError;

pub(crate) fn optimize_webp(
    data: &[u8],
    output_format: ImageFormat,
    config: &OptimizationConfig,
    glitch: bool,
) -> Result<OptimizationResult> {
    let start = Instant::now();
    let original_size = data.len() as u64;

    let mut image = super::load_oriented(data)?;

    if glitch {
        apply_glitch(&mut image);
    }

    image = apply_max_edge(image, config.max_edge);

    if output_format == ImageFormat::WebP {
        let buffer = encode_webp(&image, config)?;
        let buffer = if glitch || config.max_edge.is_some() {
            buffer
        } else {
            prefer_smaller(data, buffer)
        };
        let duration = start.elapsed().as_millis() as u64;
        Ok(OptimizationResult::new(
            ImageFormat::WebP,
            ImageFormat::WebP,
            original_size,
            buffer,
            duration,
        ))
    } else {
        encode_to(
            &image,
            output_format,
            ImageFormat::WebP,
            config,
            original_size,
            start,
        )
    }
}

/// Encode `DynamicImage` to WebP (lossy via libwebp, or lossless when mode says so).
pub(crate) fn encode_webp(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    let profile = ContentProfile::analyze(image);
    encode_webp_with_profile(image, config, &profile)
}

/// WebP encode using a precomputed [`ContentProfile`] (smart search hot path).
pub(crate) fn encode_webp_with_profile(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    let webp_cfg = &config.webp;
    let use_alpha = webp_cfg.alpha_optimization && profile.has_alpha;

    // Flat UI with few colors → lossless WebP is often smaller + perfect edges.
    if matches!(webp_cfg.mode, CompressionMode::VisuallyLossless)
        && matches!(profile.kind, ContentKind::Graphic)
        && profile.unique_colors <= 512
        && let Ok(buf) = encode_webp_lossless(image, use_alpha)
    {
        if let Ok(lossy) = encode_webp_lossy(image, config, use_alpha, profile) {
            if buf.len() <= lossy.len() {
                return Ok(buf);
            }
            return Ok(lossy);
        }
        return Ok(buf);
    }

    match webp_cfg.mode {
        CompressionMode::Lossless => encode_webp_lossless(image, use_alpha),
        CompressionMode::VisuallyLossless | CompressionMode::Lossy => {
            encode_webp_lossy(image, config, use_alpha, profile)
        }
    }
}

/// libwebp refuses any side above this; the container stores 14-bit dimensions.
const WEBP_MAX_DIMENSION: u32 = 16_383;

/// `MAX_DECODE_PIXELS` allows shapes libwebp cannot encode (e.g. 20000×5000).
/// `webp::Encoder::encode_lossless` **unwraps** the libwebp error, so without
/// this check an oversized image panics — which unwinds out of the CLI's rayon
/// `for_each` and kills the whole batch.
fn ensure_webp_dimensions(width: u32, height: u32) -> Result<()> {
    if width > WEBP_MAX_DIMENSION || height > WEBP_MAX_DIMENSION {
        return Err(OpticaError::Encode(format!(
            "WebP cannot encode {width}×{height}: each side must be at most {WEBP_MAX_DIMENSION} px \
             (use --max-edge, or -f jpeg / -f png)"
        )));
    }
    Ok(())
}

fn encode_webp_lossless(image: &image::DynamicImage, use_alpha: bool) -> Result<Vec<u8>> {
    let rgba;
    let rgb;
    let encoder = if use_alpha {
        rgba = image.to_rgba8();
        ensure_webp_dimensions(rgba.width(), rgba.height())?;
        webp::Encoder::from_rgba(rgba.as_raw(), rgba.width(), rgba.height())
    } else {
        rgb = image.to_rgb8();
        ensure_webp_dimensions(rgb.width(), rgb.height())?;
        webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height())
    };
    // Belt and braces: the crate panics on any libwebp failure, not just size.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        encoder.encode_lossless().to_vec()
    }))
    .map_err(|payload| super::panic_to_error("WebP lossless encode panicked (libwebp)", payload))
}

fn encode_webp_lossy(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    use_alpha: bool,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    let quality = webp_quality(config, profile.kind);
    let hi = encode_webp_lossy_at(image, config, use_alpha, profile, quality)?;

    let use_two = config.webp.two_pass
        && matches!(profile.kind, ContentKind::Photo)
        && !config.smart
        && quality >= 60.0;

    if !use_two {
        return Ok(hi);
    }

    let step = config.webp.two_pass_step.clamp(3, 12) as f32;
    let lo_q = (quality - step).max(55.0);
    if lo_q >= quality - 0.5 {
        return Ok(hi);
    }

    match encode_webp_lossy_at(image, config, use_alpha, profile, lo_q) {
        Ok(lo) => Ok(prefer_quality_size(image, hi, lo, quality)),
        Err(_) => Ok(hi),
    }
}

fn encode_webp_lossy_at(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    use_alpha: bool,
    profile: &ContentProfile,
    quality: f32,
) -> Result<Vec<u8>> {
    let webp_cfg = &config.webp;
    let rgba;
    let rgb;
    let encoder = if use_alpha {
        rgba = image.to_rgba8();
        ensure_webp_dimensions(rgba.width(), rgba.height())?;
        webp::Encoder::from_rgba(rgba.as_raw(), rgba.width(), rgba.height())
    } else {
        rgb = image.to_rgb8();
        ensure_webp_dimensions(rgb.width(), rgb.height())?;
        webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height())
    };

    let mut lib_cfg = webp::WebPConfig::new()
        .map_err(|_| OpticaError::Encode("WebPConfig::new failed".into()))?;
    lib_cfg.lossless = 0;
    lib_cfg.quality = quality;

    // method 4 is the size/quality sweet spot; 6 is much slower for little gain.
    let method = if matches!(profile.kind, ContentKind::Graphic) {
        webp_cfg.method.clamp(0, 6).max(4)
    } else {
        webp_cfg.method.clamp(0, 6).clamp(3, 5)
    };
    lib_cfg.method = i32::from(method);

    // Quality-oriented libwebp knobs (colors + detail on camera photos).
    lib_cfg.use_sharp_yuv = 1; // critical for color (RGB→YUV)
    lib_cfg.autofilter = 1;
    // Mild deblocking: strong filters grey out skin/sky on D5100 photos.
    let photo = matches!(profile.kind, ContentKind::Photo);
    let filt = crate::policy::QualityPolicy::web().webp_filter_params(profile, quality);
    lib_cfg.filter_strength = filt.filter_strength;
    lib_cfg.filter_sharpness = filt.filter_sharpness;
    lib_cfg.sns_strength = filt.sns_strength;
    lib_cfg.alpha_quality = 100;
    lib_cfg.alpha_compression = 1;
    lib_cfg.alpha_filtering = 1;
    // Photos: 3 analysis passes is enough; graphics keep a bit more effort.
    lib_cfg.pass = if photo { 3 } else { 4 };
    lib_cfg.preprocessing = 0; // no pre-blur
    lib_cfg.thread_level = 1;

    if webp_cfg.exact {
        lib_cfg.exact = 1;
    }

    let mem = encoder
        .encode_advanced(&lib_cfg)
        .map_err(|e| OpticaError::Encode(format!("WebP encode: {e:?}")))?;
    Ok(mem.to_vec())
}

fn webp_quality(config: &OptimizationConfig, kind: ContentKind) -> f32 {
    let base = config.quality.clamp(1, 100) as f32;
    match kind {
        // Text/UI: keep edges clean.
        ContentKind::Graphic => base.max(85.0),
        // libwebp numeric quality is not 1:1 with mozjpeg. On D5100 album:
        // encode q80 ≈ JPEG q75 size/PSNR; +10 (→q85) bloated files ~20% for little gain.
        ContentKind::Photo => (base + 5.0).min(96.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage};

    #[test]
    fn with_profile_matches_analyze_path() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(48, 36, |x, y| {
            Rgb([
                (80 + x * 2).min(255) as u8,
                (40 + y * 3).min(255) as u8,
                160,
            ])
        }));
        let config = OptimizationConfig::default()
            .with_quality(72)
            .with_smart(false);
        let profile = ContentProfile::analyze(&img);
        let a = encode_webp(&img, &config).expect("encode");
        let b = encode_webp_with_profile(&img, &config, &profile).expect("encode profile");
        assert_eq!(a, b, "with_profile must be byte-identical to analyze path");
    }
}
