//! HDR meta helpers: scale ratios and best-effort headroom.

use super::types::HdrMeta;

/// Compute integer and float scale factors from base / map dimensions.
///
/// Integer scale is set only when base is an exact multiple of map.
pub(crate) fn map_scales(base_w: u32, base_h: u32, map_w: u32, map_h: u32) -> (u32, u32, f32, f32) {
    let sx_f = if map_w > 0 {
        base_w as f32 / map_w as f32
    } else {
        0.0
    };
    let sy_f = if map_h > 0 {
        base_h as f32 / map_h as f32
    } else {
        0.0
    };
    let sx = if map_w > 0 && base_w % map_w == 0 {
        base_w / map_w
    } else {
        0
    };
    let sy = if map_h > 0 && base_h % map_h == 0 {
        base_h / map_h
    } else {
        0
    };
    (sx, sy, sx_f, sy_f)
}

/// Best-effort parse of headroom from raw XMP (Apple / Adobe tags).
///
/// Real iPhone headroom often lives only in binary MakerNotes — this returns
/// `None` unless an ASCII float appears under a known tag name in XMP.
pub(crate) fn parse_headroom_from_xmp(xmp: Option<&[u8]>) -> Option<f32> {
    let xmp = xmp?;
    let text = std::str::from_utf8(xmp).ok()?;
    // Common patterns if present in sidecar XMP (not always on Apple HEIC).
    for key in [
        "HDRHeadroom",
        "hdrgm:hdrCapacityMax",
        "hdrgm:HDRCapacityMax",
        "apple:HDRHeadroom",
    ] {
        if let Some(v) = extract_float_after_key(text, key)
            && v.is_finite()
            && v > 0.0
        {
            return Some(v);
        }
    }
    None
}

fn extract_float_after_key(text: &str, key: &str) -> Option<f32> {
    let idx = text.find(key)?;
    let after = &text[idx + key.len()..];
    // Match `="1.27"` or `>1.27<` or `: 1.27`
    let mut chars = after.chars().peekable();
    // skip non-numeric prefix (up to 24 chars)
    let mut skipped = 0usize;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() || c == '-' || c == '+' || c == '.' {
            break;
        }
        chars.next();
        skipped += 1;
        if skipped > 24 {
            return None;
        }
    }
    let mut num = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E' {
            num.push(c);
            chars.next();
        } else {
            break;
        }
    }
    num.parse().ok()
}

/// Attach computed scale + headroom onto a partially filled [`HdrMeta`].
pub(crate) fn finalize_scales(meta: &mut HdrMeta) {
    let (sx, sy, sxf, syf) = map_scales(meta.base_w, meta.base_h, meta.map_w, meta.map_h);
    meta.map_scale_x = sx;
    meta.map_scale_y = sy;
    meta.map_scale_x_f = sxf;
    meta.map_scale_y_f = syf;
    if meta.headroom.is_none() {
        meta.headroom = parse_headroom_from_xmp(meta.xmp.as_deref());
    }
    meta.exif_len = meta.exif.as_ref().map(|v| v.len()).unwrap_or(0);
    meta.xmp_len = meta.xmp.as_ref().map(|v| v.len()).unwrap_or(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_2x_scale() {
        let (sx, sy, sxf, syf) = map_scales(4032, 3024, 2016, 1512);
        assert_eq!((sx, sy), (2, 2));
        assert!((sxf - 2.0).abs() < 1e-5);
        assert!((syf - 2.0).abs() < 1e-5);
    }

    #[test]
    fn non_integer_scale() {
        let (sx, sy, sxf, _) = map_scales(100, 100, 33, 50);
        assert_eq!(sx, 0);
        assert_eq!(sy, 2);
        assert!((sxf - 100.0 / 33.0).abs() < 1e-5);
    }

    #[test]
    fn parse_xmp_headroom() {
        let xmp =
            br#"<?xpacket ?><x:xmpmeta><apple:HDRHeadroom>1.266</apple:HDRHeadroom></x:xmpmeta>"#;
        assert!((parse_headroom_from_xmp(Some(xmp)).unwrap() - 1.266).abs() < 1e-3);
        assert!(parse_headroom_from_xmp(None).is_none());
        assert!(parse_headroom_from_xmp(Some(b"no tags here")).is_none());
    }
}
