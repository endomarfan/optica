use axum::extract::Multipart;
use optica_core::{HdrMode, ImageFormat, OptimizationConfig};

use super::error::{ApiError, FieldError};
use super::state::{MAX_BATCH_FILES, MAX_UPLOAD_BYTES, MIN_IMAGE_BYTES};

/// Shared multipart fields for single + batch.
#[derive(Default)]
pub(super) struct RequestOptions {
    pub target_format: Option<ImageFormat>,
    pub quality: Option<u8>,
    pub glitch: bool,
    /// Per-request override of config.smart (`None` = keep engine default).
    pub smart: Option<bool>,
    /// Longest edge override: omitted → keep engine; clear / set.
    pub max_edge: MaxEdgeField,
    /// When true, force lossless/near-lossless modes (CLI `--lossless`).
    pub lossless: bool,
    /// Per-request HDR mode override.
    pub hdr: Option<HdrMode>,
}

#[derive(Default, Clone, Copy)]
pub(super) enum MaxEdgeField {
    #[default]
    Unset,
    Clear,
    Set(u32),
}

pub(super) struct ParsedMultipart {
    pub files: Vec<(String, Vec<u8>)>,
    pub opts: RequestOptions,
}

pub(super) fn parse_target_format(s: &str) -> Result<Option<ImageFormat>, ApiError> {
    match s.to_lowercase().as_str() {
        "auto" | "" => Ok(None),
        "png" => Ok(Some(ImageFormat::PNG)),
        "jpeg" | "jpg" => Ok(Some(ImageFormat::JPEG)),
        "webp" => Ok(Some(ImageFormat::WebP)),
        "avif" => Ok(Some(ImageFormat::AVIF)),
        other => Err(ApiError::validation(
            "invalid_format",
            format!("Unsupported format '{other}'. Use auto, png, jpeg, webp, or avif."),
            Some(vec![FieldError {
                field: "format".into(),
                message: "Must be one of: auto, png, jpeg, webp, avif".into(),
                code: "invalid_enum".into(),
            }]),
        )),
    }
}

pub(super) fn parse_quality(s: &str) -> Result<u8, ApiError> {
    let q = s.trim().parse::<u8>().map_err(|_| {
        ApiError::validation(
            "invalid_quality",
            "Quality must be an integer 0–100",
            Some(vec![FieldError {
                field: "quality".into(),
                message: "Must be an integer between 0 and 100".into(),
                code: "invalid_type".into(),
            }]),
        )
    })?;
    if q > 100 {
        return Err(ApiError::validation(
            "invalid_quality",
            "Quality must be an integer 0–100",
            Some(vec![FieldError {
                field: "quality".into(),
                message: "Must be an integer between 0 and 100".into(),
                code: "out_of_range".into(),
            }]),
        ));
    }
    Ok(q)
}

fn parse_bool_field(s: &str) -> bool {
    let t = s.trim();
    t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
}

pub(super) fn parse_max_edge(s: &str) -> Result<MaxEdgeField, ApiError> {
    let t = s.trim();
    if t.is_empty() || t == "0" {
        return Ok(MaxEdgeField::Clear);
    }
    let n = t.parse::<u32>().map_err(|_| {
        ApiError::validation(
            "invalid_max_edge",
            "max_edge must be a positive integer (pixels) or 0 to disable",
            Some(vec![FieldError {
                field: "max_edge".into(),
                message: "Must be an integer ≥ 0".into(),
                code: "invalid_type".into(),
            }]),
        )
    })?;
    if n == 0 {
        Ok(MaxEdgeField::Clear)
    } else {
        Ok(MaxEdgeField::Set(n))
    }
}

fn parse_hdr_mode(s: &str) -> Result<HdrMode, ApiError> {
    s.parse::<HdrMode>().map_err(|msg| {
        ApiError::validation(
            "invalid_hdr",
            msg,
            Some(vec![FieldError {
                field: "hdr".into(),
                message: "Must be one of: auto, passthrough, reencode, sdr".into(),
                code: "invalid_enum".into(),
            }]),
        )
    })
}

fn parse_option_field(name: &str, value: &str, opts: &mut RequestOptions) -> Result<(), ApiError> {
    match name {
        "format" => opts.target_format = parse_target_format(value)?,
        "quality" => opts.quality = Some(parse_quality(value)?),
        "glitch" => opts.glitch = parse_bool_field(value),
        "smart" => opts.smart = Some(parse_bool_field(value)),
        "max_edge" => opts.max_edge = parse_max_edge(value)?,
        "lossless" => opts.lossless = parse_bool_field(value),
        "hdr" => opts.hdr = Some(parse_hdr_mode(value)?),
        _ => {}
    }
    Ok(())
}

/// Single multipart parser for single-file and batch optimize.
pub(super) async fn parse_optimize_multipart(
    mut multipart: Multipart,
) -> Result<ParsedMultipart, ApiError> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut opts = RequestOptions::default();

    loop {
        let field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                return Err(ApiError::bad_request(
                    "invalid_multipart",
                    format!("Failed to read multipart field: {e}"),
                ));
            }
        };

        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "file" => {
                if files.len() >= MAX_BATCH_FILES {
                    return Err(ApiError::validation(
                        "too_many_files",
                        format!("At most {MAX_BATCH_FILES} files per request"),
                        Some(vec![FieldError {
                            field: "file".into(),
                            message: format!("Maximum {MAX_BATCH_FILES} files"),
                            code: "too_many".into(),
                        }]),
                    ));
                }
                let filename = field
                    .file_name()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "unknown".into());
                let data = field.bytes().await.map_err(|e| {
                    ApiError::bad_request("file_read_failed", format!("Failed to read file: {e}"))
                })?;
                // Per-file cap: the transport limit only bounds the whole body,
                // so one batch entry could otherwise claim the entire budget.
                if data.len() as u64 > MAX_UPLOAD_BYTES {
                    return Err(ApiError::validation(
                        "file_too_large",
                        format!(
                            "'{filename}' is {} bytes; the limit is {MAX_UPLOAD_BYTES} bytes per file",
                            data.len()
                        ),
                        Some(vec![FieldError {
                            field: "file".into(),
                            message: format!("At most {MAX_UPLOAD_BYTES} bytes"),
                            code: "too_large".into(),
                        }]),
                    ));
                }
                files.push((filename, data.to_vec()));
            }
            other => {
                let text = field.text().await.map_err(|e| {
                    ApiError::bad_request(
                        "field_read_failed",
                        format!("Failed to read field '{other}': {e}"),
                    )
                })?;
                parse_option_field(other, &text, &mut opts)?;
            }
        }
    }

    Ok(ParsedMultipart { files, opts })
}

/// Build a per-request config when any override field was sent.
/// Does **not** allocate a new Rayon pool — caller uses `Pipeline::optimize_with`.
pub(super) fn config_override(
    base: &OptimizationConfig,
    opts: &RequestOptions,
) -> Option<OptimizationConfig> {
    let needs = opts.quality.is_some()
        || opts.smart.is_some()
        || !matches!(opts.max_edge, MaxEdgeField::Unset)
        || opts.lossless
        || opts.hdr.is_some();
    if !needs {
        return None;
    }

    let mut cfg = base.clone();
    if let Some(q) = opts.quality {
        cfg.quality = q;
    }
    if let Some(smart) = opts.smart {
        cfg.smart = smart;
    }
    match opts.max_edge {
        MaxEdgeField::Unset => {}
        MaxEdgeField::Clear => cfg.max_edge = None,
        MaxEdgeField::Set(n) => cfg.max_edge = Some(n),
    }
    if opts.lossless {
        cfg = cfg.with_lossless();
    }
    if let Some(hdr) = opts.hdr {
        cfg.hdr = hdr;
    }
    Some(cfg)
}

pub(super) fn validate_image_bytes(data: &[u8]) -> Result<(), ApiError> {
    if data.is_empty() {
        return Err(ApiError::validation(
            "missing_file",
            "No image file provided",
            Some(vec![FieldError {
                field: "file".into(),
                message: "Required multipart field".into(),
                code: "required".into(),
            }]),
        ));
    }
    if data.len() < MIN_IMAGE_BYTES {
        return Err(ApiError::validation(
            "invalid_image",
            "File is too small to be a valid image",
            Some(vec![FieldError {
                field: "file".into(),
                message: format!("Expected at least {MIN_IMAGE_BYTES} bytes"),
                code: "invalid_image".into(),
            }]),
        ));
    }
    // Early magic sniff — reject junk before spawn_blocking / decode.
    if ImageFormat::from_bytes(data).is_none() {
        return Err(ApiError::validation(
            "unsupported_format",
            "Unrecognized image format (expected PNG, JPEG, WebP, AVIF, or HEIC)",
            Some(vec![FieldError {
                field: "file".into(),
                message: "File magic does not match a supported image type".into(),
                code: "unsupported_format".into(),
            }]),
        ));
    }
    Ok(())
}
