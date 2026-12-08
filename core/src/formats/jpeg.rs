use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use image::GenericImageView;

use crate::config::{ChromaSubsampling, CompressionMode, JpegConfig, OptimizationConfig};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::{OptimizationResult, prefer_smaller_stripped};
use crate::policy::QualityPolicy;

use super::quality::prefer_quality_size;
use super::{ContentKind, ContentProfile, apply_glitch, apply_max_edge, encode_to};
use crate::OpticaError;

pub(crate) fn optimize_jpeg(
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

    if output_format == ImageFormat::JPEG {
        let buffer = encode_jpeg(&image, config)?;
        // Never inflate only when we did not intentionally alter pixels.
        let buffer = if glitch || config.max_edge.is_some() {
            buffer
        } else {
            prefer_smaller_stripped(data, buffer, config.preserve_metadata)
        };

        let duration = start.elapsed().as_millis() as u64;
        Ok(OptimizationResult::new(
            ImageFormat::JPEG,
            ImageFormat::JPEG,
            original_size,
            buffer,
            duration,
        ))
    } else {
        encode_to(
            &image,
            output_format,
            ImageFormat::JPEG,
            config,
            original_size,
            start,
        )
    }
}

/// Encode a `DynamicImage` to JPEG using mozjpeg.
pub(crate) fn encode_jpeg(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    let jpeg_config = &config.jpeg;
    let profile = if jpeg_config.content_aware {
        ContentProfile::analyze(image)
    } else {
        let (w, h) = image.dimensions();
        ContentProfile::assume_photo(w, h)
    };
    encode_jpeg_with_profile(image, config, &profile)
}

/// JPEG encode using a precomputed [`ContentProfile`] (smart search hot path).
pub(crate) fn encode_jpeg_with_profile(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    let jpeg_config = &config.jpeg;
    let kind = profile.kind;
    let quality = jpeg_quality(config, kind);

    // JPEG has no alpha channel — compose over white rather than dropping it.
    let rgb = super::to_rgb_flattened(image);
    let width = rgb.width() as usize;
    let height = rgb.height() as usize;
    let pixels = rgb.into_raw();

    let hi = encode_jpeg_pixels(&pixels, width, height, quality, jpeg_config, profile)?;

    // Photos only: mild lower-quality probe when still perceptually close.
    // Skip at high quality — q≥82 already prioritizes color; two-pass rarely helps.
    let use_two = jpeg_config.two_pass
        && matches!(kind, ContentKind::Photo)
        && !matches!(jpeg_config.mode, CompressionMode::Lossless)
        && (60.0..82.0).contains(&quality)
        && !config.smart;

    if !use_two {
        return Ok(hi);
    }

    let step = jpeg_config.two_pass_step.clamp(3, 12) as f32;
    let lo_q = (quality - step).max(55.0);
    if lo_q >= quality - 0.5 {
        return Ok(hi);
    }

    match encode_jpeg_pixels(&pixels, width, height, lo_q, jpeg_config, profile) {
        Ok(lo) => Ok(prefer_quality_size(image, hi, lo, quality)),
        Err(_) => Ok(hi),
    }
}

fn encode_jpeg_pixels(
    pixels: &[u8],
    width: usize,
    height: usize,
    quality: f32,
    jpeg_config: &JpegConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| {
        compress_rgb(pixels, width, height, quality, jpeg_config, profile)
    }))
    .map_err(|payload| super::panic_to_error("JPEG compress panicked (mozjpeg)", payload))?
}

fn jpeg_quality(config: &OptimizationConfig, kind: ContentKind) -> f32 {
    match config.jpeg.mode {
        CompressionMode::Lossless => 100.0,
        CompressionMode::VisuallyLossless | CompressionMode::Lossy => {
            let base = config.quality.clamp(1, 100) as f32;
            if !config.jpeg.content_aware {
                return base;
            }
            match kind {
                // Screenshots/UI: higher floor for text/edges.
                ContentKind::Graphic => base.max(85.0),
                // Photos: honor user quality (no silent boost that surprises).
                ContentKind::Photo => base,
            }
        }
    }
}

fn compress_rgb(
    pixels: &[u8],
    width: usize,
    height: usize,
    quality: f32,
    jpeg_config: &JpegConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_EXT_RGB);
    comp.set_size(width, height);

    // set_scan_optimization_mode re-runs jpeg_set_defaults — call before quality.
    if jpeg_config.progressive {
        comp.set_scan_optimization_mode(mozjpeg::ScanMode::AllComponentsTogether);
    }

    // force_baseline=false → use full mozjpeg quality tables (better than baseline-only).
    comp.set_quality(quality);
    comp.set_optimize_coding(jpeg_config.optimize_huffman);

    if jpeg_config.progressive {
        comp.set_progressive_mode();
        if jpeg_config.optimize_scans {
            comp.set_optimize_scans(true);
        }
        if jpeg_config.use_scans_in_trellis {
            comp.set_use_scans_in_trellis(true);
        }
    }

    apply_chroma_subsampling(&mut comp, jpeg_config, quality, profile);

    let mut comp = comp
        .start_compress(Vec::with_capacity(width * height / 4))
        .map_err(|e| OpticaError::Encode(format!("JPEG compress: {e}")))?;

    if pixels.len() == width * height * 3 {
        comp.write_scanlines(pixels)
            .map_err(|e| OpticaError::Encode(format!("JPEG write: {e}")))?;
    } else {
        for row in pixels.chunks(width * 3) {
            comp.write_scanlines(row)
                .map_err(|e| OpticaError::Encode(format!("JPEG write: {e}")))?;
        }
    }

    comp.finish()
        .map_err(|e| OpticaError::Encode(format!("JPEG finish: {e}")))
}

fn apply_chroma_subsampling(
    comp: &mut mozjpeg::Compress,
    jpeg_config: &JpegConfig,
    quality: f32,
    profile: &ContentProfile,
) {
    let sampling = match jpeg_config.chroma_subsampling {
        ChromaSubsampling::Yuv444 | ChromaSubsampling::Full => (1, 1),
        ChromaSubsampling::Yuv422 => (2, 1),
        ChromaSubsampling::Yuv420 => (2, 2),
        ChromaSubsampling::Auto => match jpeg_config.mode {
            CompressionMode::Lossless => (1, 1),
            CompressionMode::VisuallyLossless | CompressionMode::Lossy => {
                QualityPolicy::web().jpeg_auto_chroma(quality, profile, jpeg_config.content_aware)
            }
        },
    };

    let (h, v) = sampling;
    comp.set_chroma_sampling_pixel_sizes((h, v), (h, v));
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
        let a = encode_jpeg(&img, &config).expect("encode");
        let b = encode_jpeg_with_profile(&img, &config, &profile).expect("encode profile");
        assert_eq!(a, b, "with_profile must be byte-identical to analyze path");
    }
}
