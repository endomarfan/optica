//! Optional bearer-token auth for the optimization API.
//!
//! Set `OPTICA_TOKEN=<secret>` to require `Authorization: Bearer <secret>` on
//! every `/api/v1/*` call except `/health`, `/metrics` and `/config` (the SPA
//! needs those public to know a token is required). No token → wide open, as
//! before. The comparison is constant-time so a LAN attacker cannot use
//! response timing to learn the token byte by byte.

use axum::Json;
use axum::extract::Request;
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: &'static str,
}

fn unauthorized() -> Response {
    (
        axum::http::StatusCode::UNAUTHORIZED,
        [
            ("Cache-Control", "no-store"),
            ("WWW-Authenticate", "Bearer"),
        ],
        Json(ErrorEnvelope {
            error: ErrorBody {
                code: "unauthorized",
                message: "Missing or invalid OPTICA_TOKEN (send Authorization: Bearer <token>)",
            },
        }),
    )
        .into_response()
}

/// `Arc<String>` so the middleware closure can be cloned per request without
/// copying the secret.
#[derive(Clone)]
pub struct ArcToken(pub std::sync::Arc<String>);

/// The actual guard. `None` (no `OPTICA_TOKEN` set) passes everything through.
pub async fn guard(token: Option<ArcToken>, req: Request, next: Next) -> Response {
    let Some(secret) = token else {
        return next.run(req).await;
    };
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(bearer_token)
        .or_else(|| {
            req.headers()
                .get(header::HeaderName::from_static("x-optica-token"))
                .and_then(|v| v.to_str().ok())
        });
    match presented {
        Some(t) if tokens_equal(t.as_bytes(), secret.0.as_bytes()) => next.run(req).await,
        _ => unauthorized(),
    }
}

/// Extract the token from an `Authorization` header. RFC 6750 says the scheme
/// is case-insensitive, so accept `Bearer` and `bearer` alike.
fn bearer_token(value: &str) -> Option<&str> {
    let value = value.trim_start();
    const PREFIX: &[u8] = b"bearer ";
    if value.len() >= PREFIX.len() && value.as_bytes()[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
    {
        // Index 7 sits right after an ASCII space — a char boundary by
        // construction, so slicing past it can never split a codepoint.
        Some(&value[PREFIX.len()..])
    } else {
        None
    }
}

/// Constant-time byte compare (no early exit on mismatch).
fn tokens_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_tokens_match() {
        assert!(tokens_equal(b"secret-123", b"secret-123"));
    }

    #[test]
    fn bearer_scheme_is_case_insensitive() {
        assert_eq!(bearer_token("Bearer s3cret"), Some("s3cret"));
        assert_eq!(bearer_token("bearer s3cret"), Some("s3cret"));
        assert_eq!(bearer_token("BEARER s3cret"), Some("s3cret"));
        assert_eq!(bearer_token("s3cret"), None);
        assert_eq!(bearer_token("Bearer"), None);
    }

    #[test]
    fn length_mismatch_is_rejected() {
        assert!(!tokens_equal(b"short", b"much-longer-secret"));
    }

    #[test]
    fn same_length_different_bytes_fail() {
        assert!(!tokens_equal(b"secret-123", b"secret-124"));
    }
}
