//! Apple / ISO gain-map HDR handling.
//!
//! Phase 0–1: detect + passthrough / explicit SDR / reencode-unavailable.
//! Phase 2 (this module set): extract base+map, remux spike (product still passthrough).

mod detect;
mod extract;
#[cfg(any(feature = "heic", test))]
mod meta;
mod mux;
mod types;

pub use detect::detect_hdr;
pub use extract::extract_hdr_package;
pub use mux::{remux_backend_status, try_identity_remux};
pub use types::{HdrInfo, HdrKind, HdrMeta, HdrPackage, RemuxError, RemuxStatus};

use std::time::Instant;

use crate::config::{HdrMode, OptimizationConfig};
use crate::error::{OpticaError, Result};
use crate::format::ImageFormat;
use crate::pipeline::results::OptimizationResult;

/// Whether a HEIC/gain-map remux backend is compiled and ready for product use.
///
/// Stays false until remux is validated (Photos + re-detect). Extract tools may
/// still work independently of this flag.
pub fn reencode_backend_available() -> bool {
    matches!(remux_backend_status(), RemuxStatus::Available)
}

/// Resolve effective mode for a detected HDR file.
///
/// Until remux exists, **auto → sdr** (decode base + normal convert/smart).
/// Use explicit `--hdr passthrough` to keep original HEIC/JPEG HDR bytes.
pub fn resolve_mode(requested: HdrMode) -> HdrMode {
    match requested {
        HdrMode::Auto => {
            if reencode_backend_available() {
                HdrMode::Reencode
            } else {
                HdrMode::Sdr
            }
        }
        other => other,
    }
}

/// Handle an HDR-classified file according to config.
///
/// - `Sdr` / `Auto` (no remux): returns `None` → caller runs normal decode/encode
/// - `Passthrough`: original bytes, savings 0 (HDR preserved)
/// - `Reencode` without backend: error (never silent fallback)
pub fn optimize_hdr(
    data: &[u8],
    info: &HdrInfo,
    config: &OptimizationConfig,
    target_format: Option<ImageFormat>,
    start: Instant,
) -> Result<Option<OptimizationResult>> {
    let mode = resolve_mode(config.hdr);
    tracing::debug!(
        "hdr: kind={} aux={:?} mode={}→{} ({} bytes)",
        info.kind.as_str(),
        info.aux_type,
        config.hdr,
        mode,
        data.len()
    );

    match mode {
        HdrMode::Sdr => Ok(None),
        HdrMode::Passthrough => {
            // Passthrough copies the original bytes verbatim, so it cannot also
            // honour a format change or a resize. Say so instead of quietly
            // returning something the user did not ask for.
            let wants_other_format = target_format.is_some_and(|f| f != info.source_format);
            if wants_other_format || config.max_edge.is_some() {
                return Err(OpticaError::UnsupportedFormat(
                    "--hdr passthrough copies the original file unchanged; it cannot be combined \
                     with a format change or --max-edge (use --hdr sdr to convert)"
                        .into(),
                ));
            }
            Ok(Some(passthrough_result(data, info, start)))
        }
        // `resolve_mode` maps Auto → Sdr | Reencode before this match.
        HdrMode::Auto => Ok(None),
        HdrMode::Reencode => {
            if !reencode_backend_available() {
                return Err(OpticaError::UnsupportedFormat(
                    "HDR reencode is not available yet; use --hdr passthrough (keep HDR) or --hdr sdr / auto (flatten to SDR and convert)".into(),
                ));
            }
            // Future: extract → compress base/map → mux
            Err(OpticaError::UnsupportedFormat(
                "HDR reencode backend is not implemented".into(),
            ))
        }
    }
}

fn passthrough_result(data: &[u8], info: &HdrInfo, start: Instant) -> OptimizationResult {
    let fmt = info.source_format;
    // HEIC is decode-only as a general output codec, but passthrough may re-emit HEIC bytes.
    OptimizationResult::new(
        fmt,
        fmt,
        data.len() as u64,
        data.to_vec(),
        start.elapsed().as_millis() as u64,
    )
}

/// True when output format is HEIC (passthrough path).
#[allow(dead_code)]
pub(crate) fn is_heic_output(fmt: ImageFormat) -> bool {
    matches!(fmt, ImageFormat::HEIC)
}
