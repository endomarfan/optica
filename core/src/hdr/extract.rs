//! Extract base + gain map from Apple/ISO HEIC HDR without baking HDR→SDR.

#[cfg(feature = "heic")]
use image::GenericImageView;

use crate::error::{OpticaError, Result};
use crate::format::ImageFormat;

#[cfg(feature = "heic")]
use super::detect::classify_heic_aux_type;
use super::detect::detect_hdr;
#[cfg(feature = "heic")]
use super::meta::finalize_scales;
#[cfg(feature = "heic")]
use super::types::HdrMeta;
use super::types::HdrPackage;

/// Extract decoded base, gain map, and metadata from HDR HEIC bytes.
///
/// Does **not** apply the gain map to the base. JPEG Ultra HDR is not extracted
/// in this phase (detection only).
pub fn extract_hdr_package(data: &[u8]) -> Result<HdrPackage> {
    let info = detect_hdr(data).ok_or_else(|| {
        OpticaError::UnsupportedFormat(
            "not an HDR gain-map file (or dialect not recognized)".into(),
        )
    })?;

    match info.source_format {
        ImageFormat::HEIC => extract_heic(data, &info),
        ImageFormat::JPEG => Err(OpticaError::UnsupportedFormat(
            "JPEG Ultra HDR extract is not implemented yet (detection only)".into(),
        )),
        other => Err(OpticaError::UnsupportedFormat(format!(
            "HDR extract not supported for {other:?}"
        ))),
    }
}

#[cfg(feature = "heic")]
fn extract_heic(data: &[u8], info: &super::types::HdrInfo) -> Result<HdrPackage> {
    use libheif_rs::{AuxiliaryImagesFilter, HeifContext, LibHeif};

    use crate::formats::{decode_handle_to_dynamic, decode_handle_to_luma};

    let lib = LibHeif::new();
    let ctx = HeifContext::read_from_bytes(data)
        .map_err(|e| OpticaError::Decode(format!("HEIC open failed: {e}")))?;
    let primary = ctx
        .primary_image_handle()
        .map_err(|e| OpticaError::Decode(format!("HEIC primary image: {e}")))?;

    let base = decode_handle_to_dynamic(&lib, &primary)?;
    let (base_w, base_h) = base.dimensions();

    let filter = AuxiliaryImagesFilter::new().omit_depth().omit_alpha();
    let aux_list = primary.auxiliary_images(filter);

    let mut gain_handle = None;
    let mut aux_type = info.aux_type.clone().unwrap_or_default();

    for aux in aux_list {
        let ty = aux.auxiliary_type().ok().unwrap_or_default();
        if ty.is_empty() {
            continue;
        }
        if classify_heic_aux_type(&ty).is_some() {
            aux_type = ty;
            gain_handle = Some(aux);
            break;
        }
    }

    let gain_handle = gain_handle.ok_or_else(|| {
        OpticaError::Decode("HDR detected but gain-map auxiliary image handle not found".into())
    })?;

    let gain_map = decode_handle_to_luma(&lib, &gain_handle)?;
    let (map_w, map_h) = gain_map.dimensions();

    // Metadata blobs on primary
    let mut exif = None;
    let mut xmp = None;
    for md in primary.all_metadata() {
        let type_str = md.item_type.to_string();
        if type_str.eq_ignore_ascii_case("Exif") && exif.is_none() {
            exif = Some(md.raw_data);
        } else if (type_str.eq_ignore_ascii_case("mime")
            || md.content_type.contains("rdf+xml")
            || md.content_type.contains("xmp"))
            && xmp.is_none()
        {
            // XMP often stored as mime / application/rdf+xml
            if md.content_type.contains("rdf")
                || md.content_type.contains("xmp")
                || looks_like_xmp(&md.raw_data)
            {
                xmp = Some(md.raw_data);
            }
        } else if type_str.eq_ignore_ascii_case("xmp") && xmp.is_none() {
            xmp = Some(md.raw_data);
        }
    }

    let mut meta = HdrMeta {
        kind: info.kind,
        aux_type,
        base_w,
        base_h,
        map_w,
        map_h,
        map_scale_x: 0,
        map_scale_y: 0,
        map_scale_x_f: 0.0,
        map_scale_y_f: 0.0,
        headroom: None,
        exif,
        xmp,
        exif_len: 0,
        xmp_len: 0,
    };
    finalize_scales(&mut meta);

    Ok(HdrPackage {
        base,
        gain_map,
        meta,
        source_format: ImageFormat::HEIC,
    })
}

#[cfg(not(feature = "heic"))]
fn extract_heic(_data: &[u8], _info: &super::types::HdrInfo) -> Result<HdrPackage> {
    Err(OpticaError::UnsupportedFormat(
        "HEIC support was not compiled in (enable feature `heic`)".into(),
    ))
}

#[cfg(feature = "heic")]
fn looks_like_xmp(data: &[u8]) -> bool {
    let n = data.len().min(256);
    let head = &data[..n];
    head.windows(b"<x:xmpmeta".len())
        .any(|w| w.eq_ignore_ascii_case(b"<x:xmpmeta"))
        || head.windows(b"<?xpacket".len()).any(|w| w == b"<?xpacket")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_errors_on_plain_jpeg() {
        let jpeg = b"\xff\xd8\xff\xd9";
        let err = extract_hdr_package(jpeg).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("not an HDR") || msg.contains("not recognized"),
            "unexpected: {msg}"
        );
    }

    #[test]
    fn extract_errors_on_png() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00";
        assert!(extract_hdr_package(png).is_err());
    }

    /// Local samples only: `OPTICA_HDR_DIR=/path/to/heic cargo test -- --ignored`
    #[test]
    #[ignore = "requires OPTICA_HDR_DIR with personal HEIC samples"]
    fn hdr_extract_all_samples() {
        let dir = std::env::var("OPTICA_HDR_DIR").expect("set OPTICA_HDR_DIR");
        let mut count = 0u32;
        for entry in std::fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("entry").path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext != "heic" && ext != "heif" {
                continue;
            }
            let data = std::fs::read(&path).expect("read");
            let pkg = extract_hdr_package(&data)
                .unwrap_or_else(|e| panic!("extract {}: {e}", path.display()));
            assert_eq!(pkg.meta.base_w, pkg.base.width());
            assert_eq!(pkg.meta.base_h, pkg.base.height());
            assert_eq!(pkg.meta.map_w, pkg.gain_map.width());
            assert_eq!(pkg.meta.map_h, pkg.gain_map.height());
            assert!(
                pkg.meta.map_scale_x == 2 && pkg.meta.map_scale_y == 2,
                "{}: scale {}x{} (float {:.3}x{:.3})",
                path.display(),
                pkg.meta.map_scale_x,
                pkg.meta.map_scale_y,
                pkg.meta.map_scale_x_f,
                pkg.meta.map_scale_y_f
            );
            // Map must not be flat black.
            let luma = pkg.gain_map.to_luma8();
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            for p in luma.pixels() {
                min_v = min_v.min(p[0]);
                max_v = max_v.max(p[0]);
            }
            assert!(
                max_v > min_v,
                "{}: gain map flat (min={min_v} max={max_v})",
                path.display()
            );
            assert!(
                !pkg.meta.aux_type.is_empty(),
                "{}: empty aux_type",
                path.display()
            );
            count += 1;
        }
        assert!(count > 0, "no HEIC files in OPTICA_HDR_DIR");
    }
}
