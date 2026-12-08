use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizationResult {
    pub original_format: crate::ImageFormat,
    pub output_format: crate::ImageFormat,
    pub original_size: u64,
    pub optimized_size: u64,
    pub data: Vec<u8>,
    pub compression_ratio: f64,
    pub savings_percent: f64,
    pub duration_ms: u64,
}

impl OptimizationResult {
    pub fn new(
        original_format: crate::ImageFormat,
        output_format: crate::ImageFormat,
        original_size: u64,
        data: Vec<u8>,
        duration_ms: u64,
    ) -> Self {
        let optimized_size = data.len() as u64;
        let compression_ratio = if optimized_size > 0 {
            original_size as f64 / optimized_size as f64
        } else {
            1.0
        };
        let savings_percent = if original_size > 0 {
            ((original_size.saturating_sub(optimized_size)) as f64 / original_size as f64) * 100.0
        } else {
            0.0
        };

        Self {
            original_format,
            output_format,
            original_size,
            optimized_size,
            data,
            compression_ratio,
            savings_percent,
            duration_ms,
        }
    }
}

/// One batch entry: named input + outcome (typed error, same as single-file path).
#[derive(Debug)]
pub struct BatchItem {
    pub name: String,
    pub result: crate::Result<OptimizationResult>,
}

#[derive(Debug)]
pub struct BatchResult {
    pub total_original_size: u64,
    pub total_optimized_size: u64,
    pub total_savings_percent: f64,
    pub items: Vec<BatchItem>,
    pub total_duration_ms: u64,
}

impl BatchResult {
    pub fn from_items(items: Vec<BatchItem>, duration_ms: u64) -> Self {
        let mut total_original = 0u64;
        let mut total_optimized = 0u64;

        for item in &items {
            if let Ok(r) = &item.result {
                total_original += r.original_size;
                total_optimized += r.optimized_size;
            }
        }

        let total_savings = if total_original > 0 {
            ((total_original.saturating_sub(total_optimized)) as f64 / total_original as f64)
                * 100.0
        } else {
            0.0
        };

        Self {
            total_original_size: total_original,
            total_optimized_size: total_optimized,
            total_savings_percent: total_savings,
            items,
            total_duration_ms: duration_ms,
        }
    }

    pub fn success_count(&self) -> usize {
        self.items.iter().filter(|i| i.result.is_ok()).count()
    }
}

/// Prefer the smaller buffer for same-format re-encode (never inflate).
pub(crate) fn prefer_smaller(original: &[u8], candidate: Vec<u8>) -> Vec<u8> {
    if !candidate.is_empty() && (candidate.len() as u64) < original.len() as u64 {
        candidate
    } else {
        original.to_vec()
    }
}

/// Never-inflate fallback that still honours `preserve_metadata = false`.
///
/// Returning the untouched original is the right call for size, but it also
/// hands back the EXIF/GPS block the caller asked to drop. Strip it from the
/// fallback copy first — and only keep the stripped version if it is still no
/// larger than the candidate we were about to ship.
pub(crate) fn prefer_smaller_stripped(
    original: &[u8],
    candidate: Vec<u8>,
    preserve_metadata: bool,
) -> Vec<u8> {
    if !candidate.is_empty() && (candidate.len() as u64) < original.len() as u64 {
        return candidate;
    }
    if preserve_metadata {
        return original.to_vec();
    }
    match strip_jpeg_metadata(original) {
        Some(stripped) if candidate.is_empty() || stripped.len() <= candidate.len() => stripped,
        Some(stripped) => {
            if stripped.len() < original.len() {
                stripped
            } else {
                candidate
            }
        }
        None => original.to_vec(),
    }
}

/// Remove EXIF/XMP/IPTC/comment segments from a JPEG, keeping JFIF (APP0) and
/// the ICC profile (APP2) so colours do not shift.
///
/// Returns `None` when `data` is not a JPEG or is malformed — callers then keep
/// the original bytes untouched.
pub(crate) fn strip_jpeg_metadata(data: &[u8]) -> Option<Vec<u8>> {
    const APP0: u8 = 0xe0;
    const APP2: u8 = 0xe2;
    const SOS: u8 = 0xda;
    const COM: u8 = 0xfe;

    if data.len() < 4 || data[0] != 0xff || data[1] != 0xd8 {
        return None;
    }

    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..2]); // SOI
    let mut i = 2usize;

    while i + 1 < data.len() {
        if data[i] != 0xff {
            return None; // not marker-aligned — do not risk rewriting it
        }
        // Skip fill bytes.
        let mut m = i + 1;
        while m < data.len() && data[m] == 0xff {
            m += 1;
        }
        let marker = *data.get(m)?;
        // Standalone markers carry no payload.
        if marker == 0xd8 || (0xd0..=0xd7).contains(&marker) || marker == 0x01 {
            out.extend_from_slice(&data[i..=m]);
            i = m + 1;
            continue;
        }
        if marker == 0xd9 {
            out.extend_from_slice(&data[i..=m]);
            i = m + 1;
            break;
        }
        let len_at = m + 1;
        if len_at + 1 >= data.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([data[len_at], data[len_at + 1]]) as usize;
        if seg_len < 2 || len_at + seg_len > data.len() {
            return None;
        }
        let seg_end = len_at + seg_len;

        let drop = matches!(marker, 0xe1..=0xef | COM) && marker != APP0 && marker != APP2;
        if !drop {
            out.extend_from_slice(&data[i..seg_end]);
        }

        if marker == SOS {
            // Entropy-coded data runs to EOI; copy the remainder verbatim.
            out.extend_from_slice(&data[seg_end..]);
            return Some(out);
        }
        i = seg_end;
    }

    if i < data.len() {
        out.extend_from_slice(&data[i..]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_with_app1(marker_payload: &[u8]) -> Vec<u8> {
        let mut v = vec![0xff, 0xd8];
        let len = 2 + marker_payload.len();
        v.extend_from_slice(&[0xff, 0xe1]);
        v.extend_from_slice(&(len as u16).to_be_bytes());
        v.extend_from_slice(marker_payload);
        // minimal SOS + entropy data + EOI
        v.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
        v.extend_from_slice(&[0x12, 0x34, 0x56]);
        v.extend_from_slice(&[0xff, 0xd9]);
        v
    }

    #[test]
    fn strips_app1_but_keeps_scan_data() {
        let src = jpeg_with_app1(b"Exif\x00\x00SECRETGPS");
        let out = strip_jpeg_metadata(&src).expect("strip");
        assert!(out.starts_with(&[0xff, 0xd8]));
        assert!(
            !out.windows(9).any(|w| w == b"SECRETGPS"),
            "APP1 payload must be gone"
        );
        assert!(
            out.windows(3).any(|w| w == [0x12, 0x34, 0x56]),
            "scan data must survive"
        );
        assert!(out.ends_with(&[0xff, 0xd9]));
        assert!(out.len() < src.len());
    }

    #[test]
    fn keeps_icc_and_jfif() {
        let mut v = vec![0xff, 0xd8];
        for marker in [0xe0u8, 0xe2] {
            let payload = b"KEEPME";
            v.extend_from_slice(&[0xff, marker]);
            v.extend_from_slice(&((2 + payload.len()) as u16).to_be_bytes());
            v.extend_from_slice(payload);
        }
        v.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0x01, 0xff, 0xd9]);
        let out = strip_jpeg_metadata(&v).expect("strip");
        assert_eq!(
            out.windows(6).filter(|w| *w == b"KEEPME").count(),
            2,
            "APP0 (JFIF) and APP2 (ICC) must be preserved"
        );
    }

    #[test]
    fn refuses_non_jpeg_and_truncated_input() {
        assert!(strip_jpeg_metadata(b"\x89PNG\r\n\x1a\n").is_none());
        assert!(strip_jpeg_metadata(&[]).is_none());
        assert!(strip_jpeg_metadata(&[0xff, 0xd8, 0xff, 0xe1, 0xff]).is_none());
    }

    #[test]
    fn fallback_strips_metadata_only_when_requested() {
        let src = jpeg_with_app1(b"Exif\x00\x00SECRETGPS");
        // Candidate larger than the original → fallback path.
        let bigger = vec![0u8; src.len() + 10];
        let out = prefer_smaller_stripped(&src, bigger.clone(), false);
        assert!(!out.windows(9).any(|w| w == b"SECRETGPS"));

        let kept = prefer_smaller_stripped(&src, bigger, true);
        assert_eq!(kept, src, "preserve_metadata=true must return the original");
    }
}
