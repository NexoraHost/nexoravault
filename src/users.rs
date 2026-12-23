//! Eigenes Konto und Nutzerverwaltung (Admin).

use crate::{
    auth::{create_user, hash_password, validate_password, AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize)]
pub struct Me {
    #[serde(flatten)]
    user: CurrentUser,
    two_factor: bool,
    has_calendar: bool,
    /// Kalender-Abo: seit wann, wann zuletzt abgerufen, von welcher App
    calendar: Option<CalendarStatus>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct CalendarStatus {
    created_at: Option<String>,
    last_fetch: Option<String>,
    client: String,
}

pub async fn me(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Me>> {
    let calendar: Option<CalendarStatus> =
        sqlx::query_as("SELECT ics_created_at AS created_at, ics_last_fetch AS last_fetch, ics_client AS client FROM users WHERE id = ? AND ics_token_hash IS NOT NULL")
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await?;
    let two_factor = crate::twofa::enabled(&state, &user.id).await?;
    Ok(Json(Me { user, two_factor, has_calendar: calendar.is_some(), calendar }))
}

#[derive(Deserialize)]
pub struct MeBody {
    display_name: String,
    email: String,
    full_name: String,
    address: String,
    notify_email: bool,
}

pub async fn update_me(State(state): State<AppState>, user: CurrentUser, Json(b): Json<MeBody>) -> ApiResult<Json<Value>> {
    if b.display_name.len() > 64 || b.email.len() > 200 || b.full_name.len() > 120 || b.address.len() > 500 {
        return Err(bad("Eingabe zu lang"));
    }
    if [&b.display_name, &b.full_name, &b.email].iter().any(|s| s.trim().chars().any(char::is_control)) {
        return Err(bad("Name und E-Mail dürfen keine Zeilenumbrüche enthalten"));
    }
    if !b.email.is_empty() && !b.email.contains('@') {
        return Err(bad("Ungültige E-Mail-Adresse"));
    }
    crate::auth::email_free(&state, b.email.trim(), &user.id).await?;
    sqlx::query("UPDATE users SET display_name = ?, email = ?, full_name = ?, address = ?, notify_email = ? WHERE id = ?")
        .bind(b.display_name.trim())
        .bind(b.email.trim())
        .bind(b.full_name.trim())
        .bind(b.address.trim())
        .bind(b.notify_email)
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct PasswordBody {
    current: String,
    new: String,
}

pub async fn change_password(State(state): State<AppState>, user: CurrentUser, headers: axum::http::HeaderMap, Json(b): Json<PasswordBody>) -> ApiResult<Json<Value>> {
    // Auch mit fremder Sitzung (offenes Gerät) soll niemand das Passwort durchprobieren können
    let key = format!("pw:{}", user.id);
    crate::auth::reserve_attempt(&state, &key).await?;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if !crate::auth::verify_password_async(&b.current, &hash).await {
        return Err(bad("Das aktuelle Passwort stimmt nicht"));
    }
    crate::auth::release_attempt(&state, &key).await;
    validate_password(&b.new)?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash_password(&b.new)?).bind(&user.id).execute(&state.db).await?;
    // Alle anderen Anmeldungen beenden (falls das alte Passwort oder ein Gerät in falsche Hände kam)
    let current = crate::auth::session_cookie(&headers).map(|t| crate::crypto::sha256_hex(t.as_bytes())).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id <> ?").bind(&user.id).bind(current).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), None, "user.password", &user.id, "").await;
    Ok(Json(json!({"ok": true})))
}

/// Kann ein Dienst im Internet (z. B. Google Kalender) diese Adresse abrufen? Google holt
/// abonnierte Kalender von seinen eigenen Servern – eine Adresse nur im Heimnetz geht dafür nicht.
pub fn internet_reachable(public_url: &str) -> Result<(), &'static str> {
    let Some(rest) = public_url.strip_prefix("https://") else {
        return Err("Die Adresse von NexoraVault beginnt nicht mit https:// – Google Kalender ruft Kalender nur über eine sichere, öffentlich erreichbare Adresse ab. Der Administrator kann sie bei der Installation (Domain) oder mit NV_PUBLIC_URL einstellen.");
    };
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = if host.starts_with('[') { host.split(']').next().unwrap_or("").trim_start_matches('[') } else { host.rsplit_once(':').map_or(host, |(h, p)| if p.chars().all(|c| c.is_ascii_digit()) { h } else { host }) };
    let host = host.to_lowercase();
    let local = match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => !host.contains('.') || [".local", ".lan", ".home", ".internal", ".intranet", ".fritz.box", ".localdomain", ".home.arpa"].iter().any(|s| host.ends_with(s)),
    };
    if local {
        return Err("NexoraVault ist nur im Heimnetz erreichbar – Google Kalender kann den Kalender dann nicht abrufen. Kalender auf Handy, iPhone, Mac oder Outlook im selben Netz funktionieren trotzdem.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::internet_reachable as r;

    #[test]
    fn reachable() {
        assert!(r("https://vault.example.com").is_ok());
        assert!(r("https://vault.example.com:8443/").is_ok());
        assert!(r("http://vault.example.com").is_err());
        assert!(r("https://192.168.178.20").is_err());
        assert!(r("https://nas.fritz.box").is_err());
        assert!(r("https://nas").is_err());
        assert!(r("https://localhost:8090").is_err());
        assert!(r("https://[fd00::1]:8090").is_err());
        assert!(r("https://203.0.113.5").is_ok());
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct UserRow {
    id: String,
    username: String,
    email: String,
    display_name: String,
    is_admin: bool,
    disabled: bool,
    created_at: String,
    two_factor: bool,
}

pub async fn list(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<UserRow>>> {
    let rows = sqlx::query_as("SELECT id, username, email, display_name, is_admin, disabled, created_at, totp_enabled AS two_factor FROM users ORDER BY username").fetch_all(&state.db).await?;
    Ok(Json(rows))
}

/// Für das Hinzufügen zu Bereichen: nur Name und ID, für alle angemeldeten Nutzer.
pub async fn directory(State(state): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as("SELECT id, username, display_name FROM users WHERE disabled = 0 ORDER BY username").fetch_all(&state.db).await?;
    Ok(Json(rows.into_iter().map(|(id, u, d)| json!({"id": id, "username": u, "display_name": d})).collect()))
}

#[derive(Deserialize)]
pub struct CreateBody {
    username: String,
    email: String,
    password: String,
    is_admin: bool,
}

pub async fn create(State(state): State<AppState>, AdminUser(admin): AdminUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    let id = create_user(&state, b.username.trim(), &b.email, &b.password, b.is_admin).await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "user.create", &id, if b.is_admin { "Administrator" } else { "" }).await;
    Ok(Json(json!({"id": id})))
}

#[derive(Deserialize)]
pub struct UpdateBody {
    is_admin: bool,
    disabled: bool,
    password: Option<String>,
    /// Handy verloren: Zwei-Faktor-Anmeldung dieses Kontos abschalten
    #[serde(default)]
    reset_two_factor: bool,
}

pub async fn update(State(state): State<AppState>, AdminUser(admin): AdminUser, Path(id): Path<String>, Json(b): Json<UpdateBody>) -> ApiResult<Json<Value>> {
    if id == admin.id && (!b.is_admin || b.disabled) {
        return Err(bad("Du kannst dir die eigenen Adminrechte nicht entziehen"));
    }
    let password = b.password.filter(|p| !p.is_empty());
    if let Some(pw) = &password {
        validate_password(pw)?;
    }
    let n = sqlx::query("UPDATE users SET is_admin = ?, disabled = ? WHERE id = ?").bind(b.is_admin).bind(b.disabled).bind(&id).execute(&state.db).await?.rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    if b.reset_two_factor {
        crate::twofa::clear(&state, &id).await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(&id).execute(&state.db).await?;
    }
    let detail = format!("Admin: {}, gesperrt: {}, Passwort neu: {}, 2FA zurückgesetzt: {}", b.is_admin, b.disabled, password.is_some(), b.reset_two_factor);
    crate::audit::log(&state.db, Some(&admin.id), None, "user.update", &id, &detail).await;
    if let Some(pw) = password {
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash_password(&pw)?).bind(&id).execute(&state.db).await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(&id).execute(&state.db).await?;
    }
    if b.disabled {
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(&id).execute(&state.db).await?;
    }
    Ok(Json(json!({"ok": true})))
}

/// Löscht den Nutzer. Bereiche, in denen er alleiniger Besitzer war, gehen an einen anderen
/// Bearbeiter über; ohne weitere Mitglieder werden sie mit allen Daten gelöscht.
pub async fn delete(State(state): State<AppState>, AdminUser(admin): AdminUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if id == admin.id {
        return Err(bad("Du kannst dich nicht selbst löschen"));
    }
    let mut tx = state.db.begin().await?;
    let owned: Vec<String> = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ? AND role = 'owner'").bind(&id).fetch_all(&mut *tx).await?;
    let mut orphaned = Vec::new();
    for space in owned {
        let other_owner: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE space_id = ? AND role = 'owner' AND user_id <> ?").bind(&space).bind(&id).fetch_one(&mut *tx).await?;
        if other_owner > 0 {
            continue;
        }
        let heir: Option<String> = sqlx::query_scalar("SELECT user_id FROM space_members WHERE space_id = ? AND user_id <> ? ORDER BY role = 'editor' DESC LIMIT 1").bind(&space).bind(&id).fetch_optional(&mut *tx).await?;
        match heir {
            Some(h) => {
                sqlx::query("UPDATE space_members SET role = 'owner' WHERE space_id = ? AND user_id = ?").bind(&space).bind(h).execute(&mut *tx).await?;
            }
            None => orphaned.push(space),
        }
    }
    for space in &orphaned {
        sqlx::query("DELETE FROM spaces WHERE id = ?").bind(space).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM users WHERE id = ?").bind(&id).execute(&mut *tx).await?;
    tx.commit().await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "user.delete", &id, "").await;
    // Suchindex der mitgelöschten Dokumente entfernen (DSGVO: wirklich weg)
    crate::documents::unindex_orphans(&state.db).await?;
    crate::storage::collect_garbage(&state).await;
    Ok(Json(json!({"ok": true, "deleted_spaces": orphaned.len()})))
}
