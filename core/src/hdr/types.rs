//! HDR detection / extract types (mode lives in `config::HdrMode`).

use image::DynamicImage;
use serde::Serialize;

use crate::format::ImageFormat;

/// Which gain-map dialect was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HdrKind {
    /// Apple auxiliary: `urn:com:apple:photo:2020:aux:hdrgainmap`
    AppleHeicGainMap,
    /// ISO 21496-1 gain map in HEIF
    IsoHeicGainMap,
    /// JPEG Ultra HDR / ISO 21496 gain map (best-effort detect)
    IsoJpegGainMap,
}

impl HdrKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppleHeicGainMap => "apple_heic_gainmap",
            Self::IsoHeicGainMap => "iso_heic_gainmap",
            Self::IsoJpegGainMap => "iso_jpeg_gainmap",
        }
    }
}

/// Lightweight detection result (no full-frame pixel bake).
#[derive(Debug, Clone)]
pub struct HdrInfo {
    pub kind: HdrKind,
    pub source_format: ImageFormat,
    /// Auxiliary type string when known (HEIC).
    pub aux_type: Option<String>,
}

/// Metadata and opaque blobs associated with an extracted HDR package.
#[derive(Debug, Clone, Serialize)]
pub struct HdrMeta {
    pub kind: HdrKind,
    pub aux_type: String,
    pub base_w: u32,
    pub base_h: u32,
    pub map_w: u32,
    pub map_h: u32,
    /// Integer scale `base_w / map_w` when divisible; else 0 (see `map_scale_x_f`).
    pub map_scale_x: u32,
    pub map_scale_y: u32,
    /// Floating scale (always set when map dims > 0).
    pub map_scale_x_f: f32,
    pub map_scale_y_f: f32,
    /// Apple MakerNote headroom when parsed; usually `None` in PR-HDR-2.
    pub headroom: Option<f32>,
    /// Raw EXIF item bytes as stored in HEIF (may include 4-byte TIFF offset prefix).
    #[serde(skip_serializing)]
    pub exif: Option<Vec<u8>>,
    /// Raw XMP bytes when present.
    #[serde(skip_serializing)]
    pub xmp: Option<Vec<u8>>,
    /// EXIF blob length (for JSON tools).
    pub exif_len: usize,
    /// XMP blob length (for JSON tools).
    pub xmp_len: usize,
}

/// Decoded base + gain map (pixels are **not** combined).
#[derive(Debug, Clone)]
pub struct HdrPackage {
    /// Primary / base image (typically RGB8).
    pub base: DynamicImage,
    /// Gain map as Luma8 when possible.
    pub gain_map: DynamicImage,
    pub meta: HdrMeta,
    pub source_format: ImageFormat,
}

/// Result of the remux capability probe (PR-HDR-2 spike).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemuxStatus {
    /// No public libheif path to write Apple aux + type URN.
    Unsupported,
    /// Experimental path exists but not product-ready.
    Experimental,
    /// Validated for product reencode.
    Available,
}

impl RemuxStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Experimental => "experimental",
            Self::Available => "available",
        }
    }
}

/// Remux spike failure.
#[derive(Debug, Clone, thiserror::Error)]
pub enum RemuxError {
    #[error("HDR remux is not supported: {0}")]
    Unsupported(String),
    #[error("HDR remux encode failed: {0}")]
    Encode(String),
    #[error("HDR remux experimental path failed validation: {0}")]
    Validation(String),
}
