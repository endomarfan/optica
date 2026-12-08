use std::time::Instant;

use crate::config::{CompressionMode, OptimizationConfig, PngConfig};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::{OptimizationResult, prefer_smaller};

use super::{ContentKind, ContentProfile, apply_glitch, apply_max_edge, encode_to, is_16_bit};
use crate::OpticaError;

pub(crate) fn optimize_png(
    data: &[u8],
    output_format: ImageFormat,
    config: &OptimizationConfig,
    glitch: bool,
) -> Result<OptimizationResult> {
    let start = Instant::now();

    if glitch || output_format != ImageFormat::PNG {
        let mut image = super::load_oriented(data)?;
        if glitch {
            apply_glitch(&mut image);
        }
        image = apply_max_edge(image, config.max_edge);
        return encode_to(
            &image,
            output_format,
            ImageFormat::PNG,
            config,
            data.len() as u64,
            start,
        );
    }

    optimize_png_same(data, config, start)
}

fn optimize_png_same(
    data: &[u8],
    config: &OptimizationConfig,
    start: Instant,
) -> Result<OptimizationResult> {
    let original_size = data.len() as u64;

    // Decoding + re-encoding drops ancillary chunks (iCCP, gAMA, pHYs, text).
    // Only pay that price when the output actually has to change: a resize or
    // a palette pass.
    let needs_pixels = config.max_edge.is_some()
        || (config.png.quantize && !matches!(config.png.mode, CompressionMode::Lossless));

    let optimized = if needs_pixels {
        let image = apply_max_edge(super::load_oriented(data)?, config.max_edge);
        let profile = ContentProfile::analyze(&image);
        if config.max_edge.is_some() || should_quantize(&image, config, &profile) {
            encode_png_with_profile(&image, config, &profile)?
        } else {
            // Palette would not have applied anyway — keep the original bytes,
            // which preserves bit depth and colour metadata that oxipng honours.
            oxipng_bytes(data, config)?
        }
    } else {
        // Pure lossless oxipng without re-encode.
        oxipng_bytes(data, config)?
    };

    let optimized = if config.max_edge.is_some() {
        optimized
    } else {
        prefer_smaller(data, optimized)
    };

    let duration = start.elapsed().as_millis() as u64;
    Ok(OptimizationResult::new(
        ImageFormat::PNG,
        ImageFormat::PNG,
        original_size,
        optimized,
        duration,
    ))
}

/// Run oxipng over the original bytes (no decode → bit depth and ancillary
/// chunks survive).
fn oxipng_bytes(data: &[u8], config: &OptimizationConfig) -> Result<Vec<u8>> {
    let mut opts = build_oxipng_options(&config.png, config.preserve_metadata);
    // Byte 24 is the bit depth in the mandatory first (IHDR) PNG chunk. This
    // helper only receives bytes already identified as PNG or just encoded PNG.
    if data.get(24) == Some(&16) {
        opts.bit_depth_reduction = false;
        opts.color_type_reduction = false;
    }
    oxipng::optimize_from_memory(data, &opts)
        .map_err(|e| OpticaError::Encode(format!("oxipng optimization failed: {e}")))
}

pub(crate) fn build_oxipng_options(
    png_config: &PngConfig,
    preserve_metadata: bool,
) -> oxipng::Options {
    let level = png_config.oxipng_level.unwrap_or(3).clamp(0, 6);
    let mut opts = oxipng::Options::from_preset(level);

    // With imagequant, mode also selects strip aggressiveness.
    opts.strip = if preserve_metadata {
        oxipng::StripChunks::None
    } else {
        match png_config.mode {
            CompressionMode::Lossy => oxipng::StripChunks::All,
            CompressionMode::Lossless | CompressionMode::VisuallyLossless => {
                oxipng::StripChunks::Safe
            }
        }
    };

    opts.palette_reduction = png_config.palette_reduction;
    opts.bit_depth_reduction = png_config.palette_reduction;
    opts.color_type_reduction = png_config.palette_reduction;
    opts.optimize_alpha = png_config.alpha_optimization;

    if !png_config.adaptive_filtering {
        opts.filters = oxipng::IndexSet::from_iter([oxipng::FilterStrategy::NONE]);
        opts.fast_evaluation = true;
    }

    if !png_config.zlib_optimization {
        opts.deflater = oxipng::Deflater::Libdeflater { compression: 6 };
    }

    opts.interlace = Some(false);
    opts
}

/// Palette quantize only when it won't wreck photo colors.
///
/// Photos / gradients → full-color oxipng (no imagequant).
/// Flat UI / logos / few colors → imagequant (TinyPNG-style).
/// `mode = lossy` forces quantize when `quantize = true` (still blocked for
/// color-critical / large palettes unless forced Lossy).
fn should_quantize(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    profile: &ContentProfile,
) -> bool {
    if is_16_bit(image)
        || !config.png.quantize
        || matches!(config.png.mode, CompressionMode::Lossless)
    {
        return false;
    }
    // Even "lossy" mode: never palette-kill vivid photos (user-visible greying).
    if profile.is_color_critical() {
        return false;
    }
    // Palette of 256 cannot represent busy color fields — keep full RGB.
    if profile.unique_colors > 192 {
        return false;
    }
    if matches!(config.png.mode, CompressionMode::Lossy) {
        return true;
    }
    match profile.kind {
        ContentKind::Graphic => true,
        // Photos: keep full RGB — palette always dulls vivid colors.
        ContentKind::Photo => false,
    }
}

fn quant_quality_range(config: &OptimizationConfig) -> (u8, u8) {
    // Global `quality` is the *target* visual quality for the palette.
    // Narrow high band — graphics still shrink, colors stay vivid.
    let q = config.quality.clamp(1, 100);
    let floor = config.png.quant_quality_min.min(100);
    let ceil = config.png.quant_quality_max.max(floor).min(100);
    // Prefer the upper end of the allowed band (color first).
    let max = q.max(floor).min(ceil).max(1);
    // Was −8: too low a floor let imagequant grey UI/icons. Keep a tight high band.
    let min = max.saturating_sub(4).max(floor);
    (min, max)
}

/// Encode PNG (lossy palette for graphics when enabled, else truecolor + oxipng).
pub(crate) fn encode_png(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    let profile = ContentProfile::analyze(image);
    encode_png_with_profile(image, config, &profile)
}

/// PNG encode using a precomputed [`ContentProfile`].
pub(crate) fn encode_png_with_profile(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
    profile: &ContentProfile,
) -> Result<Vec<u8>> {
    if should_quantize(image, config, profile) {
        match quantize_to_png(image, config) {
            Ok(bytes) => {
                return oxipng_bytes(&bytes, config);
            }
            Err(e) => {
                tracing::warn!("imagequant failed ({e}); falling back to lossless PNG encode");
            }
        }
    }
    encode_png_lossless(image, config)
}

fn encode_png_lossless(
    image: &image::DynamicImage,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    oxipng_bytes(&encode_png_raw(image)?, config)
}

/// `PngEncoder` takes 16-bit samples as **native-endian** bytes and swaps them
/// to big endian itself.
fn u16_samples_to_ne_bytes(samples: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        out.extend_from_slice(&s.to_ne_bytes());
    }
    out
}

fn encode_png_raw(image: &image::DynamicImage) -> Result<Vec<u8>> {
    use image::ExtendedColorType as Ect;

    let (bytes, width, height, color) = match image {
        image::DynamicImage::ImageLuma8(img) => {
            (img.as_raw().to_vec(), img.width(), img.height(), Ect::L8)
        }
        image::DynamicImage::ImageLumaA8(img) => {
            (img.as_raw().to_vec(), img.width(), img.height(), Ect::La8)
        }
        image::DynamicImage::ImageRgb8(img) => {
            (img.as_raw().to_vec(), img.width(), img.height(), Ect::Rgb8)
        }
        image::DynamicImage::ImageRgba8(img) => {
            (img.as_raw().to_vec(), img.width(), img.height(), Ect::Rgba8)
        }
        // 16-bit variants must keep their depth: falling through to `to_rgba8()`
        // silently discards 8 bits per channel in a "lossless" PNG path.
        image::DynamicImage::ImageLuma16(img) => (
            u16_samples_to_ne_bytes(img.as_raw()),
            img.width(),
            img.height(),
            Ect::L16,
        ),
        image::DynamicImage::ImageLumaA16(img) => (
            u16_samples_to_ne_bytes(img.as_raw()),
            img.width(),
            img.height(),
            Ect::La16,
        ),
        image::DynamicImage::ImageRgb16(img) => (
            u16_samples_to_ne_bytes(img.as_raw()),
            img.width(),
            img.height(),
            Ect::Rgb16,
        ),
        image::DynamicImage::ImageRgba16(img) => (
            u16_samples_to_ne_bytes(img.as_raw()),
            img.width(),
            img.height(),
            Ect::Rgba16,
        ),
        // Float buffers (HDR source) have no PNG representation — 16-bit is the
        // closest lossless-enough target.
        other => {
            let rgba = other.to_rgba16();
            (
                u16_samples_to_ne_bytes(rgba.as_raw()),
                rgba.width(),
                rgba.height(),
                Ect::Rgba16,
            )
        }
    };

    let mut buffer = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut buffer);
    image::ImageEncoder::write_image(encoder, &bytes, width, height, color)
        .map_err(|e| OpticaError::Encode(format!("PNG encode: {e}")))?;
    Ok(buffer)
}

fn quantize_to_png(image: &image::DynamicImage, config: &OptimizationConfig) -> Result<Vec<u8>> {
    let rgba = image.to_rgba8();
    let width = rgba.width() as usize;
    let height = rgba.height() as usize;
    let (qmin, qmax) = quant_quality_range(config);

    let pixels: Vec<imagequant::RGBA> = rgba
        .pixels()
        .map(|p| imagequant::RGBA::new(p[0], p[1], p[2], p[3]))
        .collect();

    // Never fall back to min quality 0 — that is what made colors dull.
    // If the floor is unreachable, caller falls back to full-color PNG.
    quantize_once(
        &pixels,
        width,
        height,
        qmin,
        qmax,
        config.png.quant_speed,
        config.png.quant_dither,
    )
}

fn quantize_once(
    pixels: &[imagequant::RGBA],
    width: usize,
    height: usize,
    qmin: u8,
    qmax: u8,
    speed: u8,
    dither: f32,
) -> Result<Vec<u8>> {
    let mut attr = imagequant::Attributes::new();
    attr.set_quality(qmin, qmax)
        .map_err(|e| OpticaError::Encode(format!("imagequant quality: {e}")))?;
    attr.set_speed(i32::from(speed.clamp(1, 10)))
        .map_err(|e| OpticaError::Encode(format!("imagequant speed: {e}")))?;
    attr.set_max_colors(256)
        .map_err(|e| OpticaError::Encode(format!("imagequant max_colors: {e}")))?;

    let mut iq_img = attr
        .new_image(pixels, width, height, 0.0)
        .map_err(|e| OpticaError::Encode(format!("imagequant image: {e}")))?;

    let mut quant = attr
        .quantize(&mut iq_img)
        .map_err(|e| OpticaError::Encode(format!("imagequant quantize: {e}")))?;

    quant
        .set_dithering_level(dither.clamp(0.0, 1.0))
        .map_err(|e| OpticaError::Encode(format!("imagequant dither: {e}")))?;

    let (palette, indices) = quant
        .remapped(&mut iq_img)
        .map_err(|e| OpticaError::Encode(format!("imagequant remap: {e}")))?;

    write_indexed_png(width as u32, height as u32, &palette, &indices)
}

fn write_indexed_png(
    width: u32,
    height: u32,
    palette: &[imagequant::RGBA],
    indices: &[u8],
) -> Result<Vec<u8>> {
    use png_crate::{BitDepth, ColorType, Compression, Encoder};

    let expected = (width as usize).saturating_mul(height as usize);
    if indices.len() != expected {
        return Err(OpticaError::Encode(format!(
            "imagequant indices length {} != {}x{}",
            indices.len(),
            width,
            height
        )));
    }

    let mut buf = Vec::new();
    {
        let mut encoder = Encoder::new(&mut buf, width, height);
        encoder.set_color(ColorType::Indexed);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(Compression::Fast);

        let mut plte = Vec::with_capacity(palette.len() * 3);
        let mut trns = Vec::with_capacity(palette.len());
        let mut has_alpha = false;
        for c in palette {
            plte.extend_from_slice(&[c.r, c.g, c.b]);
            trns.push(c.a);
            if c.a < 255 {
                has_alpha = true;
            }
        }
        encoder.set_palette(plte);
        if has_alpha {
            encoder.set_trns(trns);
        }

        let mut writer = encoder
            .write_header()
            .map_err(|e| OpticaError::Encode(format!("png header: {e}")))?;
        writer
            .write_image_data(indices)
            .map_err(|e| OpticaError::Encode(format!("png data: {e}")))?;
    }
    Ok(buf)
}
