//! Detect Apple / ISO gain-map HDR without baking HDR into SDR.

use crate::format::ImageFormat;

use super::types::{HdrInfo, HdrKind};

/// Apple Photos / iPhone gain map auxiliary image type.
#[cfg(any(feature = "heic", test))]
pub const APPLE_HDR_GAINMAP_URN: &str = "urn:com:apple:photo:2020:aux:hdrgainmap";

/// ISO 21496-1 gain map type strings observed in the wild / docs.
#[cfg(any(feature = "heic", test))]
const ISO_HEIF_GAINMAP_TYPES: &[&str] = &[
    "urn:iso:std:iso:ts:21496:-1",
    "urn:iso:std:iso:ts:21496:-1:gainmap",
    // Some writers use a short role; keep conservative exact matches only.
];

/// JPEG XMP / APP markers that strongly suggest Ultra HDR / ISO gain map.
///
/// Deliberately specific. A bare `GainMap` or `Container:Directory` also appears
/// in ordinary Google Photos / Motion-Photo XMP, and a false positive is far
/// worse than a miss: under `--hdr passthrough` it makes Optica copy a perfectly
/// compressible JPEG byte-for-byte and report 0 % savings.
const JPEG_HDR_MARKERS: &[&str] = &[
    "hdrgm:Version",
    "http://ns.adobe.com/hdr-gain-map/",
    "urn:iso:std:iso:ts:21496:-1",
    "Item:Semantic=\"GainMap\"",
    "Item:Semantic\"GainMap\"",
    "HDRGainMap",
];

/// Returns HDR info when a known gain-map dialect is present.
pub fn detect_hdr(data: &[u8]) -> Option<HdrInfo> {
    let fmt = ImageFormat::from_bytes(data)?;
    match fmt {
        ImageFormat::HEIC => detect_heic_hdr(data),
        ImageFormat::JPEG => detect_jpeg_hdr(data),
        _ => None,
    }
}

fn detect_heic_hdr(data: &[u8]) -> Option<HdrInfo> {
    #[cfg(feature = "heic")]
    {
        detect_heic_hdr_libheif(data)
    }
    #[cfg(not(feature = "heic"))]
    {
        let _ = data;
        None
    }
}

#[cfg(feature = "heic")]
fn detect_heic_hdr_libheif(data: &[u8]) -> Option<HdrInfo> {
    use libheif_rs::{AuxiliaryImagesFilter, HeifContext};

    let ctx = HeifContext::read_from_bytes(data).ok()?;
    let handle = ctx.primary_image_handle().ok()?;

    // Omit depth and alpha so portrait depth mats don't look like HDR.
    let filter = AuxiliaryImagesFilter::new().omit_depth().omit_alpha();
    let aux_list = handle.auxiliary_images(filter);

    for aux in aux_list {
        let aux_ty = aux.auxiliary_type().ok().unwrap_or_default();
        if aux_ty.is_empty() {
            continue;
        }
        if let Some(kind) = classify_heic_aux_type(&aux_ty) {
            return Some(HdrInfo {
                kind,
                source_format: ImageFormat::HEIC,
                aux_type: Some(aux_ty),
            });
        }
    }
    None
}

/// Public for unit tests (string table).
#[cfg(any(feature = "heic", test))]
pub(crate) fn classify_heic_aux_type(aux_ty: &str) -> Option<HdrKind> {
    let t = aux_ty.trim();
    if t.eq_ignore_ascii_case(APPLE_HDR_GAINMAP_URN) {
        return Some(HdrKind::AppleHeicGainMap);
    }
    // Apple sometimes omits full URN casing variants
    if t.to_ascii_lowercase().contains("hdrgainmap") {
        return Some(HdrKind::AppleHeicGainMap);
    }
    for iso in ISO_HEIF_GAINMAP_TYPES {
        if t.eq_ignore_ascii_case(iso) {
            return Some(HdrKind::IsoHeicGainMap);
        }
    }
    if t.to_ascii_lowercase().contains("21496") && t.to_ascii_lowercase().contains("gain") {
        return Some(HdrKind::IsoHeicGainMap);
    }
    None
}

fn detect_jpeg_hdr(data: &[u8]) -> Option<HdrInfo> {
    // Best-effort: scan a prefix of the file for XMP / APP segments with gain-map markers.
    // False negatives are OK; false positives are not.
    if data.len() < 4 || data[0] != 0xff || data[1] != 0xd8 {
        return None;
    }
    let scan_len = data.len().min(512 * 1024);
    let window = &data[..scan_len];
    // Search as latin-1 / raw bytes for ASCII markers.
    if contains_any_marker(window, JPEG_HDR_MARKERS) {
        return Some(HdrInfo {
            kind: HdrKind::IsoJpegGainMap,
            source_format: ImageFormat::JPEG,
            aux_type: None,
        });
    }
    None
}

/// Single pass over `hay` looking for any of `needles`.
///
/// One `windows().any()` per marker costs a full memcmp sweep each: on a 512 KiB
/// prefix that measured ~14.6 ms per file, on the hot path of every CLI file and
/// every HTTP request. Filtering candidate offsets by first byte first brings the
/// same answer down to ~0.8 ms.
fn contains_any_marker(hay: &[u8], needles: &[&str]) -> bool {
    let mut first_byte = [false; 256];
    let mut shortest = usize::MAX;
    for n in needles {
        let b = n.as_bytes();
        let Some(&first) = b.first() else { continue };
        first_byte[first as usize] = true;
        shortest = shortest.min(b.len());
    }
    if shortest == usize::MAX || hay.len() < shortest {
        return false;
    }
    for i in 0..=hay.len() - shortest {
        if !first_byte[hay[i] as usize] {
            continue;
        }
        let rest = &hay[i..];
        if needles
            .iter()
            .any(|n| rest.len() >= n.len() && &rest[..n.len()] == n.as_bytes())
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_apple_urn() {
        assert_eq!(
            classify_heic_aux_type(APPLE_HDR_GAINMAP_URN),
            Some(HdrKind::AppleHeicGainMap)
        );
        assert_eq!(
            classify_heic_aux_type("urn:com:apple:photo:2020:aux:HDRGainMap"),
            Some(HdrKind::AppleHeicGainMap)
        );
    }

    #[test]
    fn ignores_depth_like_types() {
        assert!(classify_heic_aux_type("urn:com:apple:photo:2020:aux:depth").is_none());
        assert!(classify_heic_aux_type("").is_none());
    }

    #[test]
    fn classifies_iso_21496() {
        assert_eq!(
            classify_heic_aux_type("urn:iso:std:iso:ts:21496:-1"),
            Some(HdrKind::IsoHeicGainMap)
        );
    }

    #[test]
    fn jpeg_without_markers_is_not_hdr() {
        // Minimal SOI + EOI
        let jpeg = b"\xff\xd8\xff\xd9";
        assert!(detect_hdr(jpeg).is_none());
    }

    #[test]
    fn jpeg_with_ultrahdr_xmp_marker_detects() {
        let mut jpeg = b"\xff\xd8\xff\xe1\x00\x40".to_vec(); // APP1-ish
        jpeg.extend_from_slice(b"http://ns.adobe.com/hdr-gain-map/1.0/");
        jpeg.extend_from_slice(b"\xff\xd9");
        let info = detect_hdr(&jpeg).expect("hdr");
        assert_eq!(info.kind, HdrKind::IsoJpegGainMap);
        assert_eq!(info.source_format, ImageFormat::JPEG);
    }

    #[test]
    fn marker_scan_matches_naive_search() {
        // Guard the fast path against the obvious implementation.
        fn naive(hay: &[u8], needles: &[&str]) -> bool {
            needles.iter().any(|n| {
                let b = n.as_bytes();
                !b.is_empty() && hay.len() >= b.len() && hay.windows(b.len()).any(|w| w == b)
            })
        }
        let mut hay = vec![0u8; 4096];
        let mut s: u32 = 99;
        for b in hay.iter_mut() {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (s >> 24) as u8;
        }
        assert_eq!(
            contains_any_marker(&hay, JPEG_HDR_MARKERS),
            naive(&hay, JPEG_HDR_MARKERS),
            "negative case"
        );
        for marker in JPEG_HDR_MARKERS {
            for pos in [0usize, 1, 1000, 4096 - marker.len()] {
                let mut h = hay.clone();
                h[pos..pos + marker.len()].copy_from_slice(marker.as_bytes());
                assert!(
                    contains_any_marker(&h, JPEG_HDR_MARKERS),
                    "missed {marker} at {pos}"
                );
                assert_eq!(
                    contains_any_marker(&h, JPEG_HDR_MARKERS),
                    naive(&h, JPEG_HDR_MARKERS)
                );
            }
        }
        assert!(!contains_any_marker(b"", JPEG_HDR_MARKERS));
        assert!(!contains_any_marker(b"ab", JPEG_HDR_MARKERS));
    }

    #[test]
    fn generic_xmp_words_are_not_hdr() {
        // Ordinary Google Photos XMP mentions GainMap/Container without carrying
        // an actual gain map; flagging it makes --hdr passthrough copy the file.
        let mut jpeg = b"\xff\xd8\xff\xe1\x00\x40".to_vec();
        jpeg.extend_from_slice(b"<Container:Directory><Item:Semantic>GainMap</Item:Semantic>");
        jpeg.extend_from_slice(b"\xff\xd9");
        assert!(
            detect_hdr(&jpeg).is_none(),
            "must not fire on generic XMP words"
        );
    }

    #[test]
    fn png_never_hdr() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00";
        assert!(detect_hdr(png).is_none());
    }
}
