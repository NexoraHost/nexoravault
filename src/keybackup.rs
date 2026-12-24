//! Notfall-Schlüssel: Der Admin kann den Hauptschlüssel nach Passwort-Eingabe ansehen,
//! herunterladen oder als QR-Code ausdrucken – damit niemand seine Dokumente verliert.

use crate::{
    auth::{client_ip, AdminUser},
    error::{bad, ApiResult},
    state::{now, AppState},
};
use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

const CONFIRMED: &str = "key_backup_confirmed";

pub async fn is_confirmed(state: &AppState) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?").bind(CONFIRMED).fetch_optional(&state.db).await.ok().flatten().is_some()
}

#[derive(Deserialize)]
pub struct RevealBody {
    password: String,
    /// nur bei Zwei-Faktor-Anmeldung
    #[serde(default)]
    code: String,
}

/// Schlüssel anzeigen – nur Admin, nur mit erneuter Passwort-Eingabe (und Code), wird protokolliert.
pub async fn reveal(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<RevealBody>,
) -> ApiResult<Response> {
    let ip = client_ip(&state, &addr, &headers);
    // Ohne Verschlüsselung braucht man ihn nicht – und eine untergeschobene offene Datenbank
    // (mit eigenem Administrator) bekäme sonst den Schlüssel zu den echten, verschlüsselten Daten.
    if state.vault.mode != crate::crypto::FileMode::Encrypted {
        return Err(bad("Die Speicherung ist unverschlüsselt – hier gibt es keinen Notfall-Schlüssel."));
    }
    if let Err(e) = crate::twofa::confirm(&state, &admin, &b.password, &b.code).await {
        if !b.password.is_empty() && !matches!(e, crate::error::ApiError::TooManyRequests) {
            crate::audit::log(&state.db, Some(&admin.id), None, "key.reveal_failed", "", &ip).await;
        }
        return Err(e);
    }
    let key = state.vault.key_hex();
    let grouped: String = key.as_bytes().chunks(8).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ");
    let qr = qrcode::QrCode::with_error_correction_level(key.as_bytes(), qrcode::EcLevel::M)
        .map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
        .unwrap_or_default();
    crate::audit::log(&state.db, Some(&admin.id), None, "key.reveal", "", &ip).await;
    let mut res = Json(json!({
        "key": key,
        "grouped": grouped,
        "qr_svg": qr,
        "server": state.cfg.public_url,
        "key_file": state.cfg.key_file.display().to_string(),
        "created": now(),
    }))
    .into_response();
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

/// „Ich habe den Schlüssel sicher aufbewahrt“ – blendet die Erinnerung aus.
pub async fn confirm(State(state): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<Value>> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(CONFIRMED).bind(now()).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "key.confirmed", "", "").await;
    Ok(Json(json!({"ok": true})))
}
