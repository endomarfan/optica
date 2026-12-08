use std::time::Instant;

use crate::OpticaError;
use crate::config::{CompressionMode, OptimizationConfig};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::{OptimizationResult, prefer_smaller};

use super::{ContentKind, ContentProfile, apply_glitch, apply_max_edge, encode_to, load_oriented};

/// AVIF input: decode via dav1d (`image` `avif-native`), then re-encode to the
/// requested format. `-f avif` (or auto) re-encodes lossy; `-f webp/jpeg/png`
/// converts. Never falls back to a "keep original" — the file was handed over
/// to be recompressed.
pub(crate) fn optimize_avif(
    data: &[u8],
    output_format: ImageFormat,
    config: &OptimizationConfig,
    glitch: bool,
) -> Result<OptimizationResult> {
    let start = Instant::now();
    let original_size = data.len() as u64;

    let mut image = load_oriented(data)?;

    if glitch {
        apply_glitch(&mut image);
    }

    image = apply_max_edge(image, config.max_edge);

    if output_format == ImageFormat::AVIF {
        let buffer = encode_avif(&image, config)?;
        let buffer = if glitch || config.max_edge.is_some() {
            buffer
        } else {
            prefer_smaller(data, buffer)
        };
        let duration = start.elapsed().as_millis() as u64;
        Ok(OptimizationResult::new(
            ImageFormat::AVIF,
            ImageFormat::AVIF,
            original_size,
            buffer,
            duration,
        ))
    } else {
        encode_to(
            &image,
            output_format,
            ImageFormat::AVIF,
            config,
            original_size,
            start,
        )
    }
}

/// Encode `DynamicImage` to AVIF via ravif (pure Rust AV1).
pub(crate) fn encode_avif(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    let profile = ContentProfile::analyze(image);
    encode_avif_with_profile(image, config, &profile)
}

/// AVIF encode using a precomputed [`ContentProfile`].
pub(crate) fn encode_avif_with_profile(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    let avif = &config.avif;
    let quality = avif_quality(config, profile.kind);
    let speed = avif.speed.clamp(1, 10);
    let alpha_q = avif
        .alpha_quality
        .map(|q| q.clamp(1, 100) as f32)
        .unwrap_or(quality);

    let bit_depth = if avif.color_depth >= 10 {
        ravif::BitDepth::Ten
    } else {
        ravif::BitDepth::Eight
    };

    let rgba = image.to_rgba8();
    let width = rgba.width() as usize;
    let height = rgba.height() as usize;
    let pixels: Vec<rgb::RGBA8> = rgba
        .pixels()
        .map(|p| rgb::RGBA8::new(p[0], p[1], p[2], p[3]))
        .collect();

    let encoder = ravif::Encoder::new()
        .with_quality(quality)
        .with_alpha_quality(alpha_q)
        .with_speed(speed)
        .with_bit_depth(bit_depth)
        .with_num_threads(Some(2));

    let img = imgref::Img::new(pixels.as_slice(), width, height);
    let encoded = encoder
        .encode_rgba(img)
        .map_err(|e| OpticaError::Encode(format!("AVIF encode: {e}")))?;

    Ok(encoded.avif_file)
}

fn avif_quality(config: &OptimizationConfig, kind: ContentKind) -> f32 {
    if matches!(config.avif.mode, CompressionMode::Lossless) {
        return 100.0;
    }
    let base = config.quality.clamp(1, 100) as f32;
    match kind {
        ContentKind::Graphic => base.clamp(80.0, 100.0),
        ContentKind::Photo => (base + 3.0).min(98.0),
    }
}
