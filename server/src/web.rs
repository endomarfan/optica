use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use axum::http::{StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};

const EMBEDDED_CSS: &str = include_str!("../web/assets/app.css");
const SHELL: &str = include_str!("../web/index.html");

// SPA ES modules (served from /assets/js/*; also available via OPTICA_WEB_ROOT).
const JS_MAIN: &str = include_str!("../web/assets/js/main.js");
const JS_UTIL: &str = include_str!("../web/assets/js/util.js");
const JS_ERRORS: &str = include_str!("../web/assets/js/errors.js");
const JS_MOTION: &str = include_str!("../web/assets/js/motion.js");
const JS_STATE: &str = include_str!("../web/assets/js/state.js");
const JS_FORMAT_UI: &str = include_str!("../web/assets/js/format-ui.js");
const JS_ZIP: &str = include_str!("../web/assets/js/zip.js");
const JS_COMPARE_VIEW: &str = include_str!("../web/assets/js/compare-view.js");
const JS_COMPARE_ALIGN: &str = include_str!("../web/assets/js/compare-align.js");
const JS_COMPARE_INPUT: &str = include_str!("../web/assets/js/compare-input.js");
const JS_COMPARE: &str = include_str!("../web/assets/js/compare.js");
const JS_RENDER: &str = include_str!("../web/assets/js/render.js");
const JS_OPTIMIZE: &str = include_str!("../web/assets/js/optimize.js");

fn built_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| SHELL.replace("/*__APP_CSS__*/", EMBEDDED_CSS))
}

pub async fn index() -> Html<&'static str> {
    Html(built_html())
}

/// Hybrid asset handler:
/// 1. If `OPTICA_WEB_ROOT` is set → try disk under `{root}/assets/{file}`
/// 2. Else → embedded known files (`app.css`, `js/*`)
/// 3. Else → 404
pub async fn assets_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let name = path
        .strip_prefix("assets/")
        .unwrap_or(path)
        .trim_start_matches('/');

    if let Ok(root) = std::env::var("OPTICA_WEB_ROOT") {
        let root = PathBuf::from(root);
        if let Some(file_path) = safe_join(&root.join("assets"), name) {
            if file_path.is_file() {
                if let Ok(contents) = std::fs::read(&file_path) {
                    return asset_response(name, contents);
                }
            } else {
                tracing::warn!("OPTICA_WEB_ROOT asset missing: {}", file_path.display());
            }
        }
    }

    if let Some(body) = embedded_asset(name) {
        return asset_response(name, body.as_bytes().to_vec());
    }

    (StatusCode::NOT_FOUND, "Not Found").into_response()
}

fn embedded_asset(name: &str) -> Option<&'static str> {
    match name {
        "app.css" => Some(EMBEDDED_CSS),
        "js/main.js" => Some(JS_MAIN),
        "js/util.js" => Some(JS_UTIL),
        "js/errors.js" => Some(JS_ERRORS),
        "js/motion.js" => Some(JS_MOTION),
        "js/state.js" => Some(JS_STATE),
        "js/format-ui.js" => Some(JS_FORMAT_UI),
        "js/zip.js" => Some(JS_ZIP),
        "js/compare-view.js" => Some(JS_COMPARE_VIEW),
        "js/compare-align.js" => Some(JS_COMPARE_ALIGN),
        "js/compare-input.js" => Some(JS_COMPARE_INPUT),
        "js/compare.js" => Some(JS_COMPARE),
        "js/render.js" => Some(JS_RENDER),
        "js/optimize.js" => Some(JS_OPTIMIZE),
        _ => None,
    }
}

fn asset_response(name: &str, body: Vec<u8>) -> Response {
    let ctype = if name.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if name.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    // Short cache for JS so module edits show up during local use.
    let cache = if name.ends_with(".js") {
        "public, max-age=60"
    } else {
        "public, max-age=3600"
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, ctype.to_string()),
            (header::CACHE_CONTROL, cache.to_string()),
        ],
        body,
    )
        .into_response()
}

pub async fn static_handler(method: axum::http::Method, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');

    // The SPA fallback answers unknown routes with the app shell. That only
    // makes sense for a navigation: replying 200 + HTML to `POST /api/typo` or
    // to a missing `favicon.ico` hides real errors from clients and crawlers.
    if !matches!(method, axum::http::Method::GET | axum::http::Method::HEAD) {
        return (StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed").into_response();
    }
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }

    if let Some(name) = path.strip_prefix("assets/") {
        return assets_handler(
            format!("/assets/{name}")
                .parse()
                .unwrap_or_else(|_| Uri::from_static("/assets/")),
        )
        .await;
    }

    let web_root = web_root();
    if let Some(file_path) = safe_join(&web_root, path)
        && file_path.is_file()
        && let Ok(contents) = std::fs::read(&file_path)
    {
        let mime = mime_guess::from_path(&file_path).first_or_octet_stream();
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref().to_string()),
                (header::CACHE_CONTROL, "public, max-age=3600".to_string()),
            ],
            contents,
        )
            .into_response();
    }

    // A path that names a file (has an extension) is a missing asset, not a
    // client-side route — 404 instead of handing back the whole app as HTML.
    if Path::new(path).extension().is_some() {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }

    Html(built_html()).into_response()
}

pub fn web_root() -> PathBuf {
    std::env::var("OPTICA_WEB_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web"))
}

/// Join `rel` under `root`, refusing anything that escapes it.
///
/// The lexical check alone is not enough: a symlink inside `OPTICA_WEB_ROOT`
/// pointing at `/etc` passes every component test and would then be read and
/// served verbatim. Confirm the resolved path is still inside the resolved root.
fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(c) => out.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if !out.starts_with(root) {
        return None;
    }
    // Only enforce the symlink check when both sides resolve; a not-yet-existing
    // path simply falls through to the caller's `is_file()` test.
    match (std::fs::canonicalize(root), std::fs::canonicalize(&out)) {
        (Ok(real_root), Ok(real_out)) if !real_out.starts_with(&real_root) => {
            tracing::warn!("asset path escapes web root via symlink: {}", out.display());
            None
        }
        _ => Some(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_parent_and_absolute_components() {
        let root = Path::new("/srv/web");
        assert!(safe_join(root, "../etc/passwd").is_none());
        assert!(safe_join(root, "a/../../etc/passwd").is_none());
        assert!(safe_join(root, "/etc/passwd").is_none());
    }

    #[test]
    fn allows_plain_nested_names() {
        let root = Path::new("/srv/web");
        assert_eq!(
            safe_join(root, "js/main.js"),
            Some(PathBuf::from("/srv/web/js/main.js"))
        );
        assert_eq!(
            safe_join(root, "./app.css"),
            Some(PathBuf::from("/srv/web/app.css"))
        );
    }

    #[test]
    fn rejects_symlink_escaping_the_root() {
        let base = std::env::temp_dir().join(format!("optica-web-{}", std::process::id()));
        let root = base.join("root");
        let outside = base.join("outside");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&root).expect("mkdir root");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        std::fs::write(outside.join("secret.txt"), b"top secret").expect("write");

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link")).expect("symlink");
            assert!(
                safe_join(&root, "link/secret.txt").is_none(),
                "symlink out of the web root must not be served"
            );
        }
        assert!(
            safe_join(&root, "missing.css").is_some(),
            "plain miss is fine"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
