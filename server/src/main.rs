use std::path::PathBuf;
use std::sync::Arc;

use axum::http::header;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::Method,
    middleware,
    response::Response,
    routing::{get, post},
};
use tower_http::cors::{Any, CorsLayer};

mod api;
mod auth;
mod web;

use api::{
    AppState, MAX_CONCURRENT_JOBS, MAX_UPLOAD_BYTES, MULTIPART_OVERHEAD_BYTES, batch_optimize,
    health, metrics, optimize, public_config,
};
use web::{assets_handler, index, static_handler};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = load_server_config();
    tracing::info!(
        "engine: quality={} smart={} default_output={} png.quantize={} threads={} max_jobs={}",
        config.quality,
        config.smart,
        config.default_output,
        config.png.quantize,
        config.threads,
        MAX_CONCURRENT_JOBS
    );

    let pipeline = optica_core::Pipeline::new(config);
    let token = std::env::var("OPTICA_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .map(|t| auth::ArcToken(Arc::new(t)));
    let state = Arc::new(AppState::new(pipeline).with_auth_required(token.is_some()));

    // The bundled SPA is same-origin and needs no CORS grant by default.
    // Set OPTICA_CORS_ORIGINS=https://a.com,https://b.com (or *) explicitly for cross-origin clients.
    let cors = cors_layer();

    // Optional bearer-token guard (OPTICA_TOKEN). /health, /metrics and /config
    // stay public so the SPA can learn auth is required and monitors can probe.
    let auth = middleware::from_fn(move |req, next| {
        let token = token.clone();
        async move { auth::guard(token, req, next).await }
    });

    let api_v1_public = Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/config", get(public_config));
    let api_v1_private = Router::new()
        .route("/optimizations", post(optimize))
        .route("/optimizations/batch", post(batch_optimize))
        .layer(auth.clone());

    let legacy_public = Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics));
    let legacy_private = Router::new()
        .route("/api/optimize", post(optimize))
        .route("/api/batch", post(batch_optimize))
        .layer(auth.clone());

    let app = Router::new()
        .route("/", get(index))
        .route("/assets/{*path}", get(assets_handler))
        .nest("/api/v1", api_v1_public.merge(api_v1_private))
        .merge(legacy_public)
        .merge(legacy_private)
        .fallback(static_handler)
        // Transport cap. A file of exactly MAX_UPLOAD_BYTES still carries
        // multipart boundaries and headers, so allow a little slack here and
        // enforce the real per-file limit in the parser (which can report a
        // structured error instead of a bare 413).
        .layer(DefaultBodyLimit::max(
            (MAX_UPLOAD_BYTES + MULTIPART_OVERHEAD_BYTES) as usize,
        ))
        .layer(middleware::from_fn(log_requests))
        .layer(cors)
        .with_state(state);

    // Native server listens on loopback unless LAN access is explicitly enabled.
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    // Default 8080 (set PORT=0 for an ephemeral free port).
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);

    let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await?;
    let addr = listener.local_addr()?;
    let bound_port = addr.port();
    if addr.ip().is_unspecified() {
        tracing::warn!(
            "listening on all interfaces (trusted LAN only); set HOST=127.0.0.1 for this machine only"
        );
    }
    tracing::info!("optica web listening on http://{addr}");
    tracing::info!("  this machine:  http://127.0.0.1:{bound_port}");
    if addr.ip().is_unspecified()
        && let Some(lan) = primary_lan_ipv4()
    {
        tracing::info!("  local network: http://{lan}:{bound_port}");
    }
    tracing::info!("API: POST /api/v1/optimizations  (legacy: /api/optimize)");

    // Without this, Ctrl-C / SIGTERM severs in-flight uploads and optimizations
    // mid-response instead of letting them finish.
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("shutdown complete");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => tracing::warn!("cannot listen for SIGTERM: {e}"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("received Ctrl-C, finishing in-flight requests"),
        _ = terminate => tracing::info!("received SIGTERM, finishing in-flight requests"),
    }
}

/// Best-effort primary IPv4 for “open on phone” logs (no packets sent).
fn primary_lan_ipv4() -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4)
            if !v4.is_loopback()
                && !v4.is_unspecified()
                && !v4.is_link_local()
                && !v4.is_multicast()
                && !v4.is_broadcast() =>
        {
            Some(v4)
        }
        _ => None,
    }
}

fn load_server_config() -> optica_core::OptimizationConfig {
    let path = std::env::var("OPTICA_CONFIG")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            let p = PathBuf::from("optica.toml");
            p.exists().then_some(p)
        });

    let mut cfg = match path {
        Some(p) => match optica_core::OptimizationConfig::from_file(&p) {
            Ok(cfg) => {
                tracing::info!("loaded config {}", p.display());
                cfg
            }
            Err(e) => {
                tracing::warn!("failed to load {}: {e}; using defaults", p.display());
                optica_core::OptimizationConfig::default()
            }
        },
        None => optica_core::OptimizationConfig::default(),
    };

    // Smart + full-res is heavy (same policy as CLI). Concurrency is also capped by the job semaphore.
    if let Ok(t) = std::env::var("OPTICA_THREADS") {
        if let Ok(n) = t.parse::<usize>() {
            cfg.threads = n.max(1);
        }
    } else if cfg.smart && cfg.max_edge.is_none() {
        cfg.threads = cfg.threads.min(2);
    } else if cfg.smart {
        cfg.threads = cfg.threads.min(4);
    }

    cfg
}

/// CORS policy.
///
/// The SPA is same-origin, so it needs no cross-origin grant at all. Defaulting
/// to `Any` meant **any** website the user happened to visit could POST to the
/// local instance and read the response — a real concern now that the server
/// binds all interfaces by default. Opt in explicitly with
/// `OPTICA_CORS_ORIGINS=https://a.com,https://b.com`, or `*` to restore the old
/// wide-open behaviour for API tooling.
fn cors_layer() -> CorsLayer {
    cors_layer_for(std::env::var("OPTICA_CORS_ORIGINS").ok())
}

/// CORS policy from the raw `OPTICA_CORS_ORIGINS` value.
///
/// Split out from [`cors_layer`] so tests can exercise every policy without
/// mutating the process-global environment — two tests racing on the same
/// env var is how the suite used to fail at random.
fn cors_layer_for(origins: Option<String>) -> CorsLayer {
    use tower_http::cors::AllowOrigin;

    let expose = [
        header::CONTENT_TYPE,
        header::HeaderName::from_static("x-optimization-result"),
        header::HeaderName::from_static("cache-control"),
    ];

    let base = || {
        CorsLayer::new()
            .allow_methods([Method::GET, Method::POST])
            .allow_headers(Any)
            .expose_headers(expose.clone())
    };

    match origins.as_deref() {
        Some("*") => {
            tracing::warn!("CORS: allowing any origin (OPTICA_CORS_ORIGINS=*)");
            base().allow_origin(Any)
        }
        Some(raw) => {
            let origins: Vec<header::HeaderValue> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            if origins.is_empty() {
                base()
            } else {
                tracing::info!("CORS: {} allowed origin(s)", origins.len());
                base().allow_origin(AllowOrigin::list(origins))
            }
        }
        // No header at all → browsers block cross-origin reads; same-origin
        // requests from the bundled SPA are unaffected.
        None => base(),
    }
}

async fn log_requests(req: axum::extract::Request, next: middleware::Next) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let started = std::time::Instant::now();
    let response = next.run(req).await;
    tracing::debug!(
        "{method} {path} -> {} ({}ms)",
        response.status().as_u16(),
        started.elapsed().as_millis()
    );
    response
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    use super::*;

    /// Fire a GET with an optional `Origin` header through a CORS layer built
    /// from an explicit policy string (never the process env — it is global,
    /// and parallel tests mutating it raced each other).
    async fn get_allow_origin(
        policy: Option<&str>,
        origin: Option<&str>,
    ) -> Option<header::HeaderValue> {
        use tower::ServiceBuilder;

        let inner = tower::service_fn(|_req: Request<Body>| async {
            Ok::<_, std::convert::Infallible>(axum::response::Response::new(Body::empty()))
        });
        let app = ServiceBuilder::new()
            .layer(cors_layer_for(policy.map(str::to_owned)))
            .service(inner);

        let mut builder = Request::builder().method("GET").uri("/api/v1/metrics");
        if let Some(o) = origin {
            builder = builder.header("Origin", o);
        }
        let resp = app
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        resp.headers().get("access-control-allow-origin").cloned()
    }

    #[tokio::test]
    async fn cors_defaults_to_locked_down() {
        // No OPTICA_CORS_ORIGINS: a cross-origin request gets no CORS grant.
        let hdr = get_allow_origin(None, Some("https://evil.example")).await;
        assert_eq!(
            hdr, None,
            "default must not allow any cross-origin site to read responses"
        );
    }

    #[tokio::test]
    async fn cors_allows_origin_only_when_listed() {
        let policy = Some("https://a.example, https://b.example");
        assert_eq!(
            get_allow_origin(policy, Some("https://a.example")).await,
            Some(header::HeaderValue::from_static("https://a.example")),
            "listed origin must be allowed"
        );
        assert_eq!(
            get_allow_origin(policy, Some("https://evil.example")).await,
            None,
            "unlisted origin must be blocked"
        );
    }

    #[tokio::test]
    async fn cors_wildcard_opt_in_restores_wide_open() {
        assert_eq!(
            get_allow_origin(Some("*"), Some("https://anything.example")).await,
            Some(header::HeaderValue::from_static("*")),
            "explicit '*' must restore the old wide-open behaviour"
        );
    }

    #[tokio::test]
    async fn cors_does_not_break_same_origin_spa() {
        // No Origin header at all (same-origin navigation, curl, fetch w/o Origin)
        // must still reach the endpoint.
        let resp = get_allow_origin(None, None).await;
        assert_eq!(
            resp, None,
            "no Origin header → no CORS header needed; same-origin SPA unaffected"
        );
    }

    /// Full app with the auth middleware, so the guard is exercised as built.
    fn authed_app(token: Option<&str>) -> axum::Router {
        use axum::routing::post;
        use optica_core::{OptimizationConfig, Pipeline};

        let cfg = OptimizationConfig::default().with_smart(false);
        let state = std::sync::Arc::new(AppState::new(Pipeline::new(cfg)));
        let token = token.map(|t| auth::ArcToken(std::sync::Arc::new(t.to_owned())));
        let auth = middleware::from_fn(move |req, next| {
            let token = token.clone();
            async move { auth::guard(token, req, next).await }
        });

        let api_private = Router::new()
            .route("/api/v1/optimizations", post(optimize))
            .route("/api/v1/optimizations/batch", post(batch_optimize))
            .layer(auth);
        let api_public = Router::new()
            .route("/api/v1/health", get(health))
            .route("/api/v1/config", get(public_config));

        Router::new()
            .merge(api_public)
            .merge(api_private)
            .with_state(state)
    }

    #[tokio::test]
    async fn no_token_set_means_wide_open() {
        let app = authed_app(None);
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", "multipart/form-data; boundary=x")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Reaches the handler, not the auth guard (401).
        assert_ne!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn wrong_or_missing_token_is_401() {
        let app = authed_app(Some("s3cret"));
        // No header.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", "multipart/form-data; boundary=x")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert_eq!(
            resp.headers().get("www-authenticate").unwrap(),
            "Bearer",
            "clients should see the auth scheme"
        );

        // Wrong token.
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", "multipart/form-data; boundary=x")
                    .header("authorization", "Bearer wrong")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn correct_token_passes_and_health_stays_public() {
        let app = authed_app(Some("s3cret"));
        // Correct token → handler runs, guard does not fire.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", "multipart/form-data; boundary=x")
                    .header("authorization", "Bearer s3cret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);

        // Health is public even with auth enabled.
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), axum::http::StatusCode::OK);
    }

    #[tokio::test]
    async fn x_optica_token_header_is_accepted() {
        let app = authed_app(Some("s3cret"));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/optimizations")
                    .header("content-type", "multipart/form-data; boundary=x")
                    .header("x-optica-token", "s3cret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(resp.status(), axum::http::StatusCode::UNAUTHORIZED);
    }
}
