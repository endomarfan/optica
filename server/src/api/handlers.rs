use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::{
    Json,
    extract::{Multipart, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use optica_core::{OptimizationResult, OptimizeOptions};
use serde::Serialize;

use super::error::{ApiError, ErrorBody, FieldError};
use super::parse::{config_override, parse_optimize_multipart, validate_image_bytes};
use super::state::{AppState, MAX_CONCURRENT_JOBS, MAX_UPLOAD_BYTES};

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub version: &'static str,
}

#[derive(Serialize)]
pub struct OptimizeResponse {
    pub original_format: String,
    pub output_format: String,
    pub original_size: u64,
    pub optimized_size: u64,
    pub compression_ratio: f64,
    pub savings_percent: f64,
    pub duration_ms: u64,
}

#[derive(Serialize)]
pub struct BatchResponse {
    pub total_original_size: u64,
    pub total_optimized_size: u64,
    pub total_savings_percent: f64,
    pub files: Vec<NamedOptimizeResponse>,
    pub errors: Vec<BatchError>,
    pub total_duration_ms: u64,
}

#[derive(Serialize)]
pub struct NamedOptimizeResponse {
    pub name: String,
    #[serde(flatten)]
    pub meta: OptimizeResponse,
}

#[derive(Serialize)]
pub struct BatchError {
    pub name: String,
    pub error: ErrorBody,
}

#[derive(Serialize)]
pub struct MetricsResponse {
    /// Successful optimizations only (failed requests are not counted).
    pub total_successes: u64,
    pub total_bytes_saved: u64,
}

/// Non-secret engine defaults for the SPA / clients.
#[derive(Serialize)]
pub struct PublicConfigResponse {
    pub version: &'static str,
    pub quality: u8,
    pub smart: bool,
    pub default_output: String,
    pub max_edge: Option<u32>,
    pub png_quantize: bool,
    pub jpeg_two_pass: bool,
    pub webp_two_pass: bool,
    pub hdr: String,
    pub max_upload_bytes: u64,
    pub max_concurrent_jobs: usize,
    /// True when OPTICA_TOKEN is set; the SPA must send `Authorization: Bearer`.
    pub auth_required: bool,
}

pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

pub async fn metrics(State(state): State<Arc<AppState>>) -> Json<MetricsResponse> {
    Json(MetricsResponse {
        total_successes: state.total_successes.load(Ordering::Relaxed),
        total_bytes_saved: state.total_bytes_saved.load(Ordering::Relaxed),
    })
}

pub async fn public_config(State(state): State<Arc<AppState>>) -> Json<PublicConfigResponse> {
    let c = state.pipeline.config();
    Json(PublicConfigResponse {
        version: env!("CARGO_PKG_VERSION"),
        quality: c.quality,
        smart: c.smart,
        default_output: c.default_output.to_string(),
        max_edge: c.max_edge,
        png_quantize: c.png.quantize,
        jpeg_two_pass: c.jpeg.two_pass,
        webp_two_pass: c.webp.two_pass,
        hdr: c.hdr.to_string(),
        max_upload_bytes: MAX_UPLOAD_BYTES,
        max_concurrent_jobs: MAX_CONCURRENT_JOBS,
        auth_required: state.auth_required,
    })
}

fn to_response(result: &OptimizationResult) -> OptimizeResponse {
    OptimizeResponse {
        original_format: result.original_format.to_string(),
        output_format: result.output_format.to_string(),
        original_size: result.original_size,
        optimized_size: result.optimized_size,
        compression_ratio: result.compression_ratio,
        savings_percent: result.savings_percent,
        duration_ms: result.duration_ms,
    }
}

pub async fn optimize(
    State(state): State<Arc<AppState>>,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    // Bound in-memory upload data before touching the body.
    let _upload = state.try_acquire_upload()?;
    let parsed = parse_optimize_multipart(multipart).await?;
    if parsed.files.is_empty() {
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
    if parsed.files.len() > 1 {
        return Err(ApiError::validation(
            "too_many_files",
            "Single optimize accepts one file; use /optimizations/batch for multiple",
            Some(vec![FieldError {
                field: "file".into(),
                message: "Send exactly one file, or use the batch endpoint".into(),
                code: "too_many".into(),
            }]),
        ));
    }
    let (_name, image_data) = parsed.files.into_iter().next().expect("checked non-empty");
    validate_image_bytes(&image_data)?;

    let _permit = state.try_acquire_job()?;

    let override_cfg = config_override(state.pipeline.config(), &parsed.opts);
    let pipeline = state.pipeline.clone();
    let target = parsed.opts.target_format;
    let glitch = parsed.opts.glitch;

    // Move the permit into the blocking task. Keeping it in the handler frees it
    // the moment the client disconnects — while the CPU work keeps running — so
    // a client that hangs up in a loop can start unbounded encodes.
    let result = tokio::task::spawn_blocking(move || {
        let _permit = _permit;
        pipeline.optimize_with(
            &image_data,
            OptimizeOptions {
                target_format: target,
                config: override_cfg.as_ref(),
                glitch,
            },
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Task failed: {e}")))?
    .map_err(ApiError::from_opt_error)?;

    state.record_success(result.original_size, result.optimized_size);

    let meta = to_response(&result);
    let mime = result.output_format.mime_type().to_string();
    let header_json = serde_json::to_vec(&meta).map_err(|e| {
        ApiError::internal(format!("Failed to serialize optimization metadata: {e}"))
    })?;
    let header_str = String::from_utf8(header_json)
        .map_err(|e| ApiError::internal(format!("Optimization metadata is not UTF-8: {e}")))?;
    let data = result.data;

    Ok((
        StatusCode::OK,
        [
            ("Content-Type", mime),
            ("X-Optimization-Result", header_str),
            ("Cache-Control", "no-store".to_string()),
        ],
        data,
    )
        .into_response())
}

/// Batch: JSON metadata/errors/totals only — optimized image bytes are not
/// included. Clients that need bytes use the single-file endpoint (the SPA runs
/// those requests concurrently). Same options and error codes as single-file.
pub async fn batch_optimize(
    State(state): State<Arc<AppState>>,
    multipart: Multipart,
) -> Result<Json<BatchResponse>, ApiError> {
    // Bound in-memory upload data before touching the body.
    let _upload = state.try_acquire_upload()?;
    let parsed = parse_optimize_multipart(multipart).await?;
    if parsed.files.is_empty() {
        return Err(ApiError::validation(
            "missing_files",
            "No image files provided",
            Some(vec![FieldError {
                field: "file".into(),
                message: "At least one file is required".into(),
                code: "required".into(),
            }]),
        ));
    }

    for (_name, data) in &parsed.files {
        validate_image_bytes(data)?;
    }

    let _permit = state.try_acquire_job()?;

    let override_cfg = config_override(state.pipeline.config(), &parsed.opts);
    let pipeline = state.pipeline.clone();
    let target = parsed.opts.target_format;
    let glitch = parsed.opts.glitch;
    let files = parsed.files;

    let batch = tokio::task::spawn_blocking(move || {
        let _permit = _permit;
        pipeline.optimize_batch_bytes(
            &files,
            OptimizeOptions {
                target_format: target,
                config: override_cfg.as_ref(),
                glitch,
            },
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Task failed: {e}")))?;

    let mut responses = Vec::new();
    let mut errors = Vec::new();

    for item in batch.items {
        match item.result {
            Ok(res) => {
                state.record_success(res.original_size, res.optimized_size);
                responses.push(NamedOptimizeResponse {
                    name: item.name,
                    meta: to_response(&res),
                });
            }
            Err(e) => {
                let api = ApiError::from_opt_error(e);
                errors.push(BatchError {
                    name: item.name,
                    error: api.body,
                });
            }
        }
    }

    Ok(Json(BatchResponse {
        total_original_size: batch.total_original_size,
        total_optimized_size: batch.total_optimized_size,
        total_savings_percent: batch.total_savings_percent,
        files: responses,
        errors,
        total_duration_ms: batch.total_duration_ms,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::{get, post};
    use http_body_util::BodyExt;
    use optica_core::{OptimizationConfig, Pipeline};
    use tower::ServiceExt;

    use crate::api::parse::{
        MaxEdgeField, RequestOptions, config_override, parse_max_edge, parse_quality,
        validate_image_bytes,
    };
    use crate::api::state::{MAX_CONCURRENT_JOBS, MAX_UPLOAD_BYTES};

    const WHITE_PNG: &[u8] = include_bytes!("../../../core/tests/fixtures/white_pixel.png");

    fn test_state() -> Arc<AppState> {
        let cfg = OptimizationConfig::default()
            .with_smart(false)
            .with_quality(80);
        let mut cfg = cfg;
        cfg.threads = 1;
        Arc::new(AppState::new(Pipeline::new(cfg)))
    }

    fn test_app(state: Arc<AppState>) -> Router {
        Router::new()
            .route("/api/v1/optimizations", post(optimize))
            .route("/api/v1/optimizations/batch", post(batch_optimize))
            .route("/api/v1/health", get(health))
            .route("/api/v1/config", get(public_config))
            .route("/api/v1/metrics", get(metrics))
            .with_state(state)
    }

    fn multipart_body(fields: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
        let boundary = "----opticaTestBoundary7a3f";
        let mut body = Vec::new();
        for (name, filename, data) in fields {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            match filename {
                Some(fname) => {
                    body.extend_from_slice(
                        format!(
                            "Content-Disposition: form-data; name=\"{name}\"; filename=\"{fname}\"\r\n\
                             Content-Type: application/octet-stream\r\n\r\n"
                        )
                        .as_bytes(),
                    );
                }
                None => {
                    body.extend_from_slice(
                        format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                            .as_bytes(),
                    );
                }
            }
            body.extend_from_slice(data);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), body)
    }

    #[test]
    fn parse_quality_rejects_over_100() {
        assert!(parse_quality("101").is_err());
        assert_eq!(parse_quality("100").unwrap(), 100);
        assert_eq!(parse_quality("0").unwrap(), 0);
    }

    #[test]
    fn parse_max_edge_three_state() {
        assert!(matches!(parse_max_edge("0").unwrap(), MaxEdgeField::Clear));
        assert!(matches!(parse_max_edge("").unwrap(), MaxEdgeField::Clear));
        assert!(matches!(
            parse_max_edge("1920").unwrap(),
            MaxEdgeField::Set(1920)
        ));
    }

    #[test]
    fn config_override_clear_max_edge() {
        let base = OptimizationConfig::default().with_max_edge(Some(2048));
        let opts = RequestOptions {
            max_edge: MaxEdgeField::Clear,
            ..Default::default()
        };
        let cfg = config_override(&base, &opts).unwrap();
        assert_eq!(cfg.max_edge, None);
    }

    #[test]
    fn config_override_unset_is_none() {
        let base = OptimizationConfig::default();
        let opts = RequestOptions::default();
        assert!(config_override(&base, &opts).is_none());
    }

    #[test]
    fn validate_image_bytes_threshold() {
        assert!(validate_image_bytes(&[]).is_err());
        assert!(validate_image_bytes(&[0u8; 11]).is_err());
        // 12+ bytes but no magic → unsupported_format
        assert!(validate_image_bytes(&[0u8; 12]).is_err());
        assert!(validate_image_bytes(WHITE_PNG).is_ok());
    }

    #[tokio::test]
    async fn optimize_missing_file_is_422() {
        let app = test_app(test_state());
        let (ctype, body) = multipart_body(&[("quality", None, b"80")]);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", ctype)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn optimize_png_returns_image_and_meta_header() {
        let app = test_app(test_state());
        let (ctype, body) = multipart_body(&[
            ("file", Some("white.png"), WHITE_PNG),
            ("smart", None, b"0"),
            ("quality", None, b"80"),
        ]);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", ctype)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let header = resp
            .headers()
            .get("x-optimization-result")
            .expect("meta header")
            .to_str()
            .unwrap();
        let meta: serde_json::Value = serde_json::from_str(header).unwrap();
        assert_eq!(meta["original_format"], "png");
        assert!(meta["original_size"].as_u64().unwrap() > 0);

        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.len() >= 8);
        assert_eq!(&bytes[..4], b"\x89PNG");
    }

    #[tokio::test]
    async fn public_config_exposes_limits() {
        let app = test_app(test_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let cfg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(cfg["max_upload_bytes"], MAX_UPLOAD_BYTES);
        assert_eq!(cfg["max_concurrent_jobs"], MAX_CONCURRENT_JOBS);
        assert_eq!(cfg["default_output"], "auto");
    }

    #[tokio::test]
    async fn batch_rejects_junk_magic_before_pipeline() {
        let app = test_app(test_state());
        let junk = vec![0u8; 16];
        let (ctype, body) =
            multipart_body(&[("file", Some("bad.bin"), &junk), ("smart", None, b"0")]);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations/batch")
                    .header("content-type", ctype)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        // Early magic sniff rejects the request (422) instead of per-item batch errors.
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], "unsupported_format");
    }

    #[tokio::test]
    async fn metrics_counts_successes_only() {
        let state = test_state();
        let app = test_app(state.clone());
        let (ctype, body) = multipart_body(&[
            ("file", Some("white.png"), WHITE_PNG),
            ("smart", None, b"0"),
        ]);
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", ctype)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let app = test_app(state);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let m: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(m["total_successes"], 1);
        assert!(m.get("total_requests").is_none());
    }
}
