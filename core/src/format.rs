use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    PNG,
    JPEG,
    WebP,
    AVIF,
    /// Input only (iPhone / camera). Never emitted as output.
    HEIC,
}

impl ImageFormat {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_lowercase().as_str() {
            "png" => Some(Self::PNG),
            "jpg" | "jpeg" => Some(Self::JPEG),
            "webp" => Some(Self::WebP),
            "avif" => Some(Self::AVIF),
            "heic" | "heif" | "hif" => Some(Self::HEIC),
            _ => None,
        }
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 12 {
            return None;
        }
        if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::PNG);
        }
        if data.starts_with(b"\xff\xd8\xff") {
            return Some(Self::JPEG);
        }
        // RIFF....WEBP
        if data.starts_with(b"RIFF") && data[8..12] == *b"WEBP" {
            return Some(Self::WebP);
        }
        // ISO BMFF: check AVIF before HEIC (both use ftyp).
        if is_ftyp_brand(data, is_avif_brand) {
            return Some(Self::AVIF);
        }
        if is_ftyp_brand(data, is_heic_brand) {
            return Some(Self::HEIC);
        }
        None
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Self::PNG => "png",
            Self::JPEG => "jpg",
            Self::WebP => "webp",
            Self::AVIF => "avif",
            Self::HEIC => "heic",
        }
    }

    pub fn mime_type(&self) -> &'static str {
        match self {
            Self::PNG => "image/png",
            Self::JPEG => "image/jpeg",
            Self::WebP => "image/webp",
            Self::AVIF => "image/avif",
            Self::HEIC => "image/heic",
        }
    }

    pub fn supports_lossless(&self) -> bool {
        matches!(self, Self::PNG | Self::WebP | Self::AVIF)
    }

    pub fn supports_transparency(&self) -> bool {
        matches!(self, Self::PNG | Self::WebP | Self::AVIF | Self::HEIC)
    }

    /// Formats we can emit as files (HEIC is decode-only).
    pub fn is_output_format(&self) -> bool {
        !matches!(self, Self::HEIC)
    }
}

/// ISO BMFF `ftyp` major/compatible brand match.
fn is_ftyp_brand(data: &[u8], brand: impl Fn(&[u8]) -> bool) -> bool {
    if data.len() < 12 || &data[4..8] != b"ftyp" {
        return false;
    }
    let box_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let end = if box_size == 0 {
        data.len()
    } else {
        box_size.min(data.len())
    };
    if end < 12 {
        return false;
    }
    if brand(&data[8..12]) {
        return true;
    }
    let mut i = 16;
    while i + 4 <= end {
        if brand(&data[i..i + 4]) {
            return true;
        }
        i += 4;
    }
    false
}

fn is_avif_brand(b: &[u8]) -> bool {
    b == b"avif" || b == b"avis"
}

fn is_heic_brand(b: &[u8]) -> bool {
    // Do not use bare `mif1` — AVIF also uses structural brands; avif is checked first.
    matches!(
        b,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs"
    )
}

impl std::fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PNG => write!(f, "png"),
            Self::JPEG => write!(f, "jpeg"),
            Self::WebP => write!(f, "webp"),
            Self::AVIF => write!(f, "avif"),
            Self::HEIC => write!(f, "heic"),
        }
    }
}
