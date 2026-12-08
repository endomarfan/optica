//! HEIC gain-map remux spike (PR-HDR-2).
//!
//! libheif 1.23 exposes auxiliary **read** (`heif_image_handle_get_auxiliary_*`)
//! but has **no public API** to encode an auxiliary image with an Apple
//! `auxC` type URN. This module probes best-effort dual-image encode and
//! reports [`RemuxStatus`].

use super::types::{HdrPackage, RemuxError, RemuxStatus};

/// Current remux backend capability.
///
/// Product code must not treat this as Available until Photos validates output.
pub fn remux_backend_status() -> RemuxStatus {
    // libheif 1.23: no encode_auxiliary / set_auxiliary_type in public headers.
    RemuxStatus::Unsupported
}

/// Try to rebuild a HEIC that re-detects as Apple gain-map HDR (identity pixels).
///
/// Encodes base + map as separate stills (research). Without a public way to
/// set the auxiliary type URN, re-detect fails and this returns
/// [`RemuxError::Unsupported`].
pub fn try_identity_remux(pkg: &HdrPackage) -> Result<Vec<u8>, RemuxError> {
    try_libheif_remux(pkg)
}

/// Best-effort remux via libheif encode (research path).
///
/// Strategy A from the plan: encode base as primary HEVC, encode map as a
/// second still. Item-reference `auxl` + `auxC` URN cannot be set through
/// libheif-rs / public libheif 1.23 APIs, so validation is expected to fail.
#[cfg(feature = "heic")]
pub fn try_libheif_remux(pkg: &HdrPackage) -> Result<Vec<u8>, RemuxError> {
    use libheif_rs::{CompressionFormat, EncoderQuality, HeifContext, LibHeif};

    let lib = LibHeif::new();

    // Prefer HEVC for HEIC; fall back to AV1 if x265 missing.
    let mut encoder = lib
        .encoder_for_format(CompressionFormat::Hevc)
        .or_else(|_| lib.encoder_for_format(CompressionFormat::Av1))
        .map_err(|e| {
            RemuxError::Encode(format!(
                "no HEVC/AV1 encoder available for remux spike: {e}"
            ))
        })?;
    encoder
        .set_quality(EncoderQuality::Lossy(90))
        .map_err(|e| RemuxError::Encode(format!("set quality: {e}")))?;

    let base_img = dynamic_to_heif_rgb(&pkg.base)?;
    let map_img = dynamic_to_heif_mono(&pkg.gain_map)?;

    let mut ctx = HeifContext::new().map_err(|e| RemuxError::Encode(format!("ctx: {e}")))?;

    let primary = ctx
        .encode_image(&base_img, &mut encoder, None)
        .map_err(|e| RemuxError::Encode(format!("encode base: {e}")))?;

    let mut map_enc = lib
        .encoder_for_format(CompressionFormat::Hevc)
        .or_else(|_| lib.encoder_for_format(CompressionFormat::Av1))
        .map_err(|e| RemuxError::Encode(format!("map encoder: {e}")))?;
    map_enc
        .set_quality(EncoderQuality::Lossy(90))
        .map_err(|e| RemuxError::Encode(format!("map quality: {e}")))?;

    let _map_handle = ctx
        .encode_image(&map_img, &mut map_enc, None)
        .map_err(|e| RemuxError::Encode(format!("encode map: {e}")))?;

    // Re-attach EXIF/XMP when present (does not restore HDR semantics).
    if let Some(ref exif) = pkg.meta.exif {
        let _ = ctx.add_exif_metadata(&primary, exif);
    }
    if let Some(ref xmp) = pkg.meta.xmp {
        let _ = ctx.add_xmp_metadata(&primary, xmp);
    }

    let bytes = ctx
        .write_to_bytes()
        .map_err(|e| RemuxError::Encode(format!("write: {e}")))?;

    // Validate: must re-detect as HDR with gain map. Expected to fail today —
    // dual stills without auxC URN are invisible to auxiliary_images().
    if crate::hdr::detect_hdr(&bytes).is_none() {
        return Err(RemuxError::Unsupported(
            "libheif 1.23 has no public API to attach auxiliary type URN \
             (urn:com:apple:photo:2020:aux:hdrgainmap). Encoded dual-image HEIC \
             does not re-detect as HDR. See docs/hdr-spike.md."
                .into(),
        ));
    }

    match crate::hdr::extract::extract_hdr_package(&bytes) {
        Ok(round) => {
            if round.meta.map_w != pkg.meta.map_w || round.meta.map_h != pkg.meta.map_h {
                return Err(RemuxError::Validation(format!(
                    "map size mismatch after remux: got {}x{}, want {}x{}",
                    round.meta.map_w, round.meta.map_h, pkg.meta.map_w, pkg.meta.map_h
                )));
            }
            Ok(bytes)
        }
        Err(e) => Err(RemuxError::Validation(format!(
            "re-extract failed after remux: {e}"
        ))),
    }
}

#[cfg(not(feature = "heic"))]
pub fn try_libheif_remux(_pkg: &HdrPackage) -> Result<Vec<u8>, RemuxError> {
    Err(RemuxError::Unsupported(
        "HEIC feature not compiled; remux unavailable".into(),
    ))
}

#[cfg(feature = "heic")]
fn dynamic_to_heif_rgb(img: &image::DynamicImage) -> Result<libheif_rs::Image, RemuxError> {
    use libheif_rs::{Channel, ColorSpace, Image, RgbChroma};

    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let mut heif = Image::new(w, h, ColorSpace::Rgb(RgbChroma::Rgb))
        .map_err(|e| RemuxError::Encode(format!("image new: {e}")))?;
    heif.create_plane(Channel::Interleaved, w, h, 24)
        .map_err(|e| RemuxError::Encode(format!("plane: {e}")))?;

    {
        let planes = heif.planes_mut();
        let plane = planes
            .interleaved
            .ok_or_else(|| RemuxError::Encode("missing interleaved plane".into()))?;
        let stride = plane.stride;
        let data = plane.data;
        for y in 0..h {
            let row = y as usize * stride;
            for x in 0..w {
                let p = rgb.get_pixel(x, y);
                let i = row + x as usize * 3;
                if i + 2 < data.len() {
                    data[i] = p[0];
                    data[i + 1] = p[1];
                    data[i + 2] = p[2];
                }
            }
        }
    }
    Ok(heif)
}

#[cfg(feature = "heic")]
fn dynamic_to_heif_mono(img: &image::DynamicImage) -> Result<libheif_rs::Image, RemuxError> {
    use libheif_rs::{Channel, ColorSpace, Image};

    let gray = img.to_luma8();
    let (w, h) = gray.dimensions();
    let mut heif = Image::new(w, h, ColorSpace::Monochrome)
        .map_err(|e| RemuxError::Encode(format!("mono new: {e}")))?;
    heif.create_plane(Channel::Y, w, h, 8)
        .map_err(|e| RemuxError::Encode(format!("Y plane: {e}")))?;

    {
        let planes = heif.planes_mut();
        let plane = planes
            .y
            .ok_or_else(|| RemuxError::Encode("missing Y plane".into()))?;
        let stride = plane.stride;
        let data = plane.data;
        for y in 0..h {
            let row = y as usize * stride;
            for x in 0..w {
                let i = row + x as usize;
                if i < data.len() {
                    data[i] = gray.get_pixel(x, y)[0];
                }
            }
        }
    }
    Ok(heif)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remux_status_is_unsupported_in_phase2() {
        // Product gate: must stay Unsupported until Photos-validated remux exists.
        assert_eq!(remux_backend_status(), RemuxStatus::Unsupported);
        assert!(!crate::hdr::reencode_backend_available());
    }
}
