//! HEIC/HEIF **decode only** (iPhone photos). Output is always JPEG/PNG/WebP/AVIF.
//!
//! Shared handle→pixel helpers are also used by `hdr::extract` for gain-map decode.

use std::time::Instant;

use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use libheif_rs::{ColorSpace, HeifContext, ImageHandle, LibHeif, RgbChroma};

use crate::OpticaError;
use crate::config::OptimizationConfig;
use crate::error::Result;
use crate::format::ImageFormat;
use crate::pipeline::results::OptimizationResult;

use super::{apply_glitch, apply_max_edge, encode_to, ensure_pixel_budget};

/// Decode HEIC and re-encode to a web format.
///
/// There is no HEIC encode path — `auto` maps to JPEG for photos.
pub(crate) fn optimize_heic(
    data: &[u8],
    output_format: ImageFormat,
    config: &OptimizationConfig,
    glitch: bool,
) -> Result<OptimizationResult> {
    let start = Instant::now();
    let original_size = data.len() as u64;

    let target = match output_format {
        ImageFormat::HEIC => ImageFormat::JPEG, // never emit HEIC
        other => other,
    };

    let mut image = decode_heic(data)?;
    if glitch {
        apply_glitch(&mut image);
    }
    image = apply_max_edge(image, config.max_edge);
    encode_to(
        &image,
        target,
        ImageFormat::HEIC,
        config,
        original_size,
        start,
    )
}

/// Decode HEIC/HEIF bytes to `DynamicImage` (RGB/RGBA).
pub(crate) fn decode_heic(data: &[u8]) -> Result<DynamicImage> {
    let lib = LibHeif::new();
    let ctx = HeifContext::read_from_bytes(data)
        .map_err(|e| OpticaError::Decode(format!("HEIC open failed: {e}")))?;
    let handle = ctx
        .primary_image_handle()
        .map_err(|e| OpticaError::Decode(format!("HEIC primary image: {e}")))?;
    decode_handle_to_dynamic(&lib, &handle)
}

/// Decode a libheif image handle to RGB/RGBA `DynamicImage`.
pub(crate) fn decode_handle_to_dynamic(
    lib: &LibHeif,
    handle: &ImageHandle,
) -> Result<DynamicImage> {
    ensure_pixel_budget(handle.width(), handle.height())?;

    let has_alpha = handle.has_alpha_channel();
    let color = if has_alpha {
        ColorSpace::Rgb(RgbChroma::Rgba)
    } else {
        ColorSpace::Rgb(RgbChroma::Rgb)
    };

    let decoded = lib
        .decode(handle, color, None)
        .map_err(|e| OpticaError::Decode(format!("HEIC decode failed: {e}")))?;

    let planes = decoded.planes();
    let plane = planes
        .interleaved
        .ok_or_else(|| OpticaError::Decode("HEIC decode: missing interleaved RGB plane".into()))?;

    let w = plane.width;
    let h = plane.height;
    let stride = plane.stride;
    let bpp = if has_alpha { 4usize } else { 3usize };

    let rows = copy_plane_rows(plane.data, w, h, stride, bpp)?;
    if has_alpha {
        RgbaImage::from_raw(w, h, rows)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| OpticaError::Decode("HEIC decode: RGBA buffer size mismatch".into()))
    } else {
        RgbImage::from_raw(w, h, rows)
            .map(DynamicImage::ImageRgb8)
            .ok_or_else(|| OpticaError::Decode("HEIC decode: RGB buffer size mismatch".into()))
    }
}

/// Copy `h` rows of `w * bpp` bytes out of a strided libheif plane.
///
/// Row-wise `copy_from_slice` instead of per-pixel `put_pixel`, and — more
/// importantly — a short plane is now an error. Breaking out of the loop left
/// the remaining rows black and reported that as a successful optimization.
fn copy_plane_rows(data: &[u8], w: u32, h: u32, stride: usize, bpp: usize) -> Result<Vec<u8>> {
    let row_len = (w as usize)
        .checked_mul(bpp)
        .ok_or_else(|| OpticaError::Decode("HEIC decode: row length overflow".into()))?;
    if stride < row_len {
        return Err(OpticaError::Decode(format!(
            "HEIC decode: stride {stride} smaller than row {row_len}"
        )));
    }
    let needed = (h as usize).saturating_sub(1) * stride + row_len;
    if data.len() < needed {
        return Err(OpticaError::Decode(format!(
            "HEIC decode: plane truncated ({} bytes, need {needed} for {w}×{h})",
            data.len()
        )));
    }

    let mut out = vec![0u8; row_len * h as usize];
    for y in 0..h as usize {
        let src = y * stride;
        out[y * row_len..(y + 1) * row_len].copy_from_slice(&data[src..src + row_len]);
    }
    Ok(out)
}

/// Decode a handle preferring monochrome Y (gain maps). Falls back to RGB→Luma8.
pub(crate) fn decode_handle_to_luma(lib: &LibHeif, handle: &ImageHandle) -> Result<DynamicImage> {
    ensure_pixel_budget(handle.width(), handle.height())?;

    if let Ok(decoded) = lib.decode(handle, ColorSpace::Monochrome, None)
        && let Some(plane) = decoded.planes().y
    {
        // A truncated plane falls through to the RGB path rather than
        // yielding a half-black gain map.
        if let Ok(rows) = copy_plane_rows(plane.data, plane.width, plane.height, plane.stride, 1)
            && let Some(img) = GrayImage::from_raw(plane.width, plane.height, rows)
        {
            return Ok(DynamicImage::ImageLuma8(img));
        }
    }

    // RGB / interleaved fallback (some tools dump 3-ch maps).
    let rgb = decode_handle_to_dynamic(lib, handle)?;
    Ok(DynamicImage::ImageLuma8(rgb.to_luma8()))
}

#[cfg(test)]
mod tests {
    use super::copy_plane_rows;

    #[test]
    fn copies_strided_rows() {
        // 2 px wide RGB with 2 bytes of row padding.
        let data = vec![
            1, 2, 3, 4, 5, 6, 0, 0, // row 0 + padding
            7, 8, 9, 10, 11, 12, 0, 0, // row 1 + padding
        ];
        let out = copy_plane_rows(&data, 2, 2, 8, 3).expect("copy");
        assert_eq!(out, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn rejects_truncated_plane_instead_of_producing_black_rows() {
        let data = vec![1u8; 10]; // needs 1*8 + 6 = 14 for 2 rows
        let err = copy_plane_rows(&data, 2, 2, 8, 3).unwrap_err();
        assert!(err.to_string().contains("truncated"), "{err}");
    }

    #[test]
    fn rejects_stride_smaller_than_a_row() {
        let err = copy_plane_rows(&[0u8; 64], 8, 2, 4, 3).unwrap_err();
        assert!(err.to_string().contains("stride"), "{err}");
    }

    #[test]
    fn last_row_needs_no_padding() {
        // Real decoders often stop right after the final row's pixels.
        let data = vec![1u8; 8 + 6];
        assert!(copy_plane_rows(&data, 2, 2, 8, 3).is_ok());
    }
}
