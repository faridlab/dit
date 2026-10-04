//! The page itself: the embedded build's files, or a pointer to the dev server.

use axum::response::{IntoResponse, Response};

#[cfg(feature = "embed-ui")]
pub(crate) async fn serve_uri(uri: axum::http::Uri) -> Response {
    // One name covers both: the derive macro that builds the struct and
    // the trait whose `get` reads from it.
    use rust_embed::RustEmbed;

    #[derive(RustEmbed)]
    #[folder = "$CARGO_MANIFEST_DIR/../../apps/web/dist"]
    struct Assets;

    // Client-side routing owns every non-/api path: an unknown path serves
    // the shell, which then renders the view for it. Known paths serve the
    // hashed asset directly so a cache can keep it.
    let path = uri.path().trim_start_matches('/');
    let file = if path.is_empty() {
        None
    } else {
        Assets::get(path)
    };
    let (name, data) = match file {
        Some(file) => (path, file.data),
        None => match Assets::get("index.html") {
            Some(file) => ("index.html", file.data),
            None => return axum::http::StatusCode::NOT_FOUND.into_response(),
        },
    };
    // Cache discipline: hashed assets are immutable, so a year is safe and
    // makes reloads instant. The shell must NEVER be cached beyond
    // revalidation — a stale shell references yesterday's hashed assets,
    // which a new binary no longer embeds, and the browser reports them as
    // 404s over an upgrade.
    let cache = if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    {
        (
            [
                (axum::http::header::CONTENT_TYPE, asset_mime(name)),
                (axum::http::header::CACHE_CONTROL, cache),
            ],
            axum::body::Body::from(data.into_owned()),
        )
            .into_response()
    }
}

/// The Content-Type for an embedded asset, by file extension. Compiled for
/// tests too so its table is checkable without an `embed-ui` build — a
/// wrong MIME here is invisible in dev and breaks only the embedded
/// production server.
#[cfg(any(test, feature = "embed-ui"))]
fn asset_mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" | "map" => "application/json",
        "woff2" => "font/woff2",
        // WebAssembly.instantiateStreaming refuses anything else — with
        // octet-stream the browser makes the editor bridge fall back to
        // ArrayBuffer instantiation, or rejects it outright.
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(not(feature = "embed-ui"))]
pub(crate) async fn serve_uri(_uri: axum::http::Uri) -> Response {
    // Dev builds have no UI inside them on purpose: the frontend dev server
    // proxies /api here, and embedding would couple every Rust rebuild to a
    // Node build. This page is what you see when that contract is forgotten.
    (
        axum::http::StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
        "<!doctype html><meta charset=\"utf-8\"><title>DIT</title>\
         <p>This build does not embed the UI.</p>\
         <p>Either run the frontend dev server (<code>npm run dev</code> in \
         <code>apps/web</code>) or build with <code>--features embed-ui</code>.</p>",
    )
        .into_response()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::asset_mime;

    #[test]
    fn wasm_assets_get_the_wasm_mime_type() {
        // The editor's Rust bridge: streaming instantiation requires the
        // exact MIME, and octet-stream (the fallback) would break it only
        // in the embedded production build.
        assert_eq!(
            asset_mime("assets/dit_wasm_bg-HASH.wasm"),
            "application/wasm"
        );
    }

    #[test]
    fn the_existing_table_is_unchanged() {
        assert_eq!(asset_mime("index.html"), "text/html; charset=utf-8");
        assert_eq!(asset_mime("app-HASH.js"), "text/javascript");
        assert_eq!(asset_mime("app-HASH.css"), "text/css");
        assert_eq!(asset_mime("dit_wasm-HASH.js"), "text/javascript");
        assert_eq!(asset_mime("noext"), "application/octet-stream");
    }
}
