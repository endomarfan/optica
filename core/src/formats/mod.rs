mod analysis;
#[cfg(feature = "avif")]
mod avif;
#[cfg(feature = "heic")]
mod heic;
mod jpeg;
mod png;
mod quality;
mod webp;

pub(crate) use analysis::{ContentKind, ContentProfile, channel_sat};
#[cfg(feature = "avif")]
pub(crate) use avif::optimize_avif;
#[cfg(feature = "heic")]
pub(crate) use heic::{
    decode_handle_to_dynamic, decode_handle_to_luma, decode_heic, optimize_heic,
};
pub(crate) use jpeg::{encode_jpeg, encode_jpeg_with_profile, optimize_jpeg};
pub(crate) use png::{encode_png, encode_png_with_profile, optimize_png};
pub(crate) use webp::{encode_webp, encode_webp_with_profile, optimize_webp};

#[cfg(feature = "avif")]
pub(crate) use avif::encode_avif_with_profile;

use std::any::Any;
use std::io::Cursor;
use std::time::Instant;

use image::imageops::FilterType;
use image::{GenericImageView, ImageDecoder};

use crate::OpticaError;
use crate::config::OptimizationConfig;
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::OptimizationResult;

/// Convert a `catch_unwind` payload into a diagnosable [`OpticaError::Encode`].
///
/// Panics inside C encoders are caught so one file cannot kill the whole batch,
/// but a bare "encode failed" hides the failure mode. Log the payload when it
/// carries a message so the cause is findable in logs.
pub(crate) fn panic_to_error(message: &str, payload: Box<dyn Any + Send>) -> OpticaError {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned());
    match detail {
        Some(d) => {
            tracing::error!("{message}: panic payload: {d}");
            OpticaError::Encode(format!("{message}: {d}"))
        }
        None => {
            tracing::error!("{message}");
            OpticaError::Encode(message.into())
        }
    }
}

/// Hard cap on decoded width×height to limit compression-bomb / OOM risk.
/// ~100 megapixels ≈ 400 MB RGBA; rejects pathological headers before full decode.
pub(crate) const MAX_DECODE_PIXELS: u64 = 100_000_000;

/// Reject images whose pixel count exceeds [`MAX_DECODE_PIXELS`].
pub(crate) fn ensure_pixel_budget(width: u32, height: u32) -> Result<()> {
    let pixels = (width as u64).saturating_mul(height as u64);
    if pixels > MAX_DECODE_PIXELS {
        return Err(OpticaError::Decode(format!(
            "Image too large to decode ({width}×{height} = {pixels} px; max {MAX_DECODE_PIXELS})"
        )));
    }
    Ok(())
}

/// Decode image bytes and **bake in EXIF orientation** (JPEG/PNG/WebP/AVIF path).
///
/// Camera JPEGs often store pixels “sideways” and set Orientation in EXIF.
/// Viewers apply that flag; WebP/mozjpeg re-encodes usually drop EXIF, so without
/// this step output looks rotated/mirrored. Baking transforms into pixels fixes it.
///
/// HEIC uses [`decode_heic`] (libheif) instead of the `image` crate decoder.
pub(crate) fn load_oriented(data: &[u8]) -> Result<image::DynamicImage> {
    if matches!(ImageFormat::from_bytes(data), Some(ImageFormat::HEIC)) {
        #[cfg(feature = "heic")]
        {
            return decode_heic(data);
        }
        #[cfg(not(feature = "heic"))]
        {
            return Err(OpticaError::UnsupportedFormat(
                "HEIC support was not compiled in (enable feature `heic`)".into(),
            ));
        }
    }

    let mut reader = image::ImageReader::new(Cursor::new(data));

    // AVIF sniffing is more than the magic `ftypavif` guess (compatible brands),
    // and `ImageFormat::from_bytes` already has that logic — reuse it instead of
    // letting guess_format guess. Requires the `avif-native` feature (dav1d).
    if matches!(ImageFormat::from_bytes(data), Some(ImageFormat::AVIF)) {
        reader.set_format(image::ImageFormat::Avif);
    } else {
        reader = reader
            .with_guessed_format()
            .map_err(|e| OpticaError::Decode(format!("Failed to open image: {e}")))?;
    }

    let mut decoder = reader
        .into_decoder()
        .map_err(|e| OpticaError::Decode(format!("Failed to create decoder: {e}")))?;

    let (w, h) = decoder.dimensions();
    ensure_pixel_budget(w, h)?;

    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);

    let mut image = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| OpticaError::Decode(format!("Failed to decode: {e}")))?;

    image.apply_orientation(orientation);
    Ok(image)
}

/// Downscale so the longest edge is at most `max_edge`.
/// Returns `None` when no resize is needed (caller keeps the original).
pub(crate) fn scale_to_max_edge(
    image: &image::DynamicImage,
    max_edge: u32,
    filter: FilterType,
) -> Option<image::DynamicImage> {
    if max_edge == 0 {
        return None;
    }
    let (w, h) = image.dimensions();
    let edge = w.max(h);
    if edge <= max_edge {
        return None;
    }
    let scale = max_edge as f32 / edge as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    Some(image.resize_exact(nw, nh, filter))
}

pub(crate) fn is_16_bit(image: &image::DynamicImage) -> bool {
    use image::ColorType;
    matches!(
        image.color(),
        ColorType::L16 | ColorType::La16 | ColorType::Rgb16 | ColorType::Rgba16
    )
}

/// User-facing resize (Lanczos3). No-op if `max_edge` is None/0 or already smaller.
pub(crate) fn apply_max_edge(
    image: image::DynamicImage,
    max_edge: Option<u32>,
) -> image::DynamicImage {
    let Some(max_edge) = max_edge.filter(|e| *e > 0) else {
        return image;
    };
    scale_to_max_edge(&image, max_edge, FilterType::Lanczos3).unwrap_or(image)
}

/// Cross-format encode path.
pub(crate) fn encode_to(
    image: &image::DynamicImage,
    target: ImageFormat,
    original_format: ImageFormat,
    config: &OptimizationConfig,
    original_size: u64,
    start: Instant,
) -> Result<OptimizationResult> {
    let data = encode_format(image, target, config)?;
    let duration = start.elapsed().as_millis() as u64;
    Ok(OptimizationResult::new(
        original_format,
        target,
        original_size,
        data,
        duration,
    ))
}

pub(crate) fn encode_format(
    image: &image::DynamicImage,
    target: ImageFormat,
    config: &OptimizationConfig,
) -> Result<Vec<u8>> {
    match target {
        ImageFormat::JPEG => encode_jpeg(image, config),
        ImageFormat::PNG => encode_png(image, config),
        ImageFormat::WebP => encode_webp(image, config),
        ImageFormat::AVIF => {
            #[cfg(feature = "avif")]
            {
                avif::encode_avif(image, config)
            }
            #[cfg(not(feature = "avif"))]
            {
                let _ = (image, config);
                Err(OpticaError::UnsupportedFormat(
                    "AVIF support was not compiled in (enable feature `avif`)".into(),
                ))
            }
        }
        ImageFormat::HEIC => Err(OpticaError::UnsupportedFormat(
            "HEIC encode is not supported; use jpeg, webp, png, or avif".into(),
        )),
    }
}

/// Demo preprocess: rotate R→G→B (pink-green “glitch”). Alpha is left alone —
/// dropping it would silently flatten every transparent PNG.
pub(crate) fn apply_glitch(image: &mut image::DynamicImage) {
    let mut rgba = image.to_rgba8();
    for pixel in rgba.pixels_mut() {
        let r = pixel[0];
        pixel[0] = pixel[1];
        pixel[1] = pixel[2];
        pixel[2] = r;
    }
    *image = image::DynamicImage::ImageRgba8(rgba);
}

/// RGB view of `image` for codecs that cannot store alpha (JPEG).
///
/// `to_rgb8()` merely *drops* the alpha channel, so a transparent pixel stored
/// as rgba(0,0,0,0) — what most encoders write — turns into solid black. Compose
/// over white instead, which is what every other image tool does.
pub(crate) fn to_rgb_flattened(image: &image::DynamicImage) -> image::RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let a = src[3] as u32;
        // out = src*a + white*(1-a), rounded, in 0..=255 integer math.
        let blend = |c: u8| (((c as u32) * a + 255 * (255 - a) + 127) / 255) as u8;
        *dst = image::Rgb([blend(src[0]), blend(src[1]), blend(src[2])]);
    }
    out
}

#[cfg(test)]
mod pixel_budget_tests {
    use super::{MAX_DECODE_PIXELS, ensure_pixel_budget};

    #[test]
    fn pixel_budget_allows_normal_sizes() {
        assert!(ensure_pixel_budget(8000, 6000).is_ok());
        assert!(ensure_pixel_budget(1, 1).is_ok());
    }

    #[test]
    fn pixel_budget_rejects_over_cap() {
        // 20000×20000 = 400 MPx > 100 MPx
        let err = ensure_pixel_budget(20_000, 20_000).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("too large"), "{msg}");
        assert!(msg.contains(&MAX_DECODE_PIXELS.to_string()), "{msg}");
    }
}
