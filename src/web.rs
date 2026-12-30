//! Ausgeliefertes Frontend (in die Binärdatei eingebettet) und Sicherheits-Header.

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use crate::state::AppState;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "web/dist/"]
struct Assets;

pub async fn static_handler(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error": "Diese Funktion gibt es nicht – lade die Seite neu (vielleicht gab es gerade ein Update)."}))).into_response();
    }
    if let Some(file) = Assets::get(path).filter(|_| !path.is_empty()) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
        return ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, cache.to_string())], Body::from(file.data.into_owned())).into_response();
    }
    // Alter Tab nach einem Update: klar „gibt es nicht“ statt der Startseite unter falschem Namen
    if path.starts_with("assets/") {
        return (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")]).into_response();
    }
    // Single-Page-App: alle anderen Pfade bekommen index.html
    match Assets::get("index.html") {
        Some(index) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], Body::from(index.data.into_owned())).into_response(),
        None => (StatusCode::OK, "NexoraVault läuft – das Frontend wurde nicht mitgebaut (web/dist fehlt).").into_response(),
    }
}

pub async fn security_headers(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    if state.cfg.public_url.starts_with("https://") {
        // Browser merkt sich: diese Seite nur noch per HTTPS
        h.insert("strict-transport-security", HeaderValue::from_static("max-age=31536000"));
    }
    if !h.contains_key("content-security-policy") {
        h.insert(
            "content-security-policy",
            // 'wasm-unsafe-eval': pdf.js braucht WebAssembly für JPEG-2000-Bilder (erlaubt kein eval)
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; worker-src 'self' blob:; frame-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'",
            ),
        );
    }
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert("permissions-policy", HeaderValue::from_static("camera=(self), microphone=(), geolocation=()"));
    res
}
