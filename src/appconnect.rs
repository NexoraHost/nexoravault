//! Verbindung der Android-App: Erkennung im Heimnetz und QR-Code mit der Server-Adresse.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

/// Feste, zufällige Kennung dieser Installation. Damit findet die App ihren Server wieder,
/// wenn sich die IP-Adresse im Heimnetz ändert (und verwechselt ihn nicht mit einem anderen).
pub async fn instance_id(state: &AppState) -> anyhow::Result<String> {
    if let Some(id) = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'instance_id'").fetch_optional(&state.db).await? {
        return Ok(id);
    }
    let id = crate::crypto::random_token(16);
    sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('instance_id', ?)").bind(&id).execute(&state.db).await?;
    Ok(sqlx::query_scalar("SELECT value FROM settings WHERE key = 'instance_id'").fetch_one(&state.db).await?)
}

/// Öffentlich (ohne Anmeldung): „Hier läuft NexoraVault“. Verrät weder Version noch Inhalte –
/// nur die zufällige Kennung und, falls eingerichtet, die HTTPS-Adresse für unterwegs.
pub async fn hello(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let public = state.cfg.public_url.starts_with("https://").then(|| state.cfg.public_url.clone());
    Ok(Json(json!({"service": "nexoravault", "id": instance_id(&state).await?, "public_url": public})))
}

#[derive(Deserialize)]
pub struct QrQuery {
    url: String,
}

/// QR-Code mit der Adresse, unter der der Browser den Server gerade erreicht. Inhalt
/// `nexoravault://connect?url=…`: Die normale Handy-Kamera erkennt ihn und öffnet die App.
pub async fn qr(_user: CurrentUser, Query(q): Query<QrQuery>) -> ApiResult<Json<Value>> {
    let url = q.url.trim().trim_end_matches('/');
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 300 || url.chars().any(char::is_whitespace) {
        return Err(bad("Ungültige Server-Adresse"));
    }
    let link = format!("nexoravault://connect?url={url}");
    let svg = qrcode::QrCode::with_error_correction_level(link.as_bytes(), qrcode::EcLevel::M)
        .map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build())
        .map_err(|_| bad("QR-Code ließ sich nicht erzeugen"))?;
    Ok(Json(json!({"svg": svg, "link": link})))
}
