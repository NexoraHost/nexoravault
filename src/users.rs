//! Eigenes Konto und Nutzerverwaltung (Admin).

use crate::{
    auth::{create_user, hash_password_async, validate_password, AdminUser, CurrentUser},
    error::{bad, ApiError, ApiResult},
    state::AppState,
    throttle::{release_attempt, reserve_attempt},
};
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::IntoResponse,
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

pub async fn me(State(state): State<AppState>, user: CurrentUser, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    let calendar: Option<CalendarStatus> =
        sqlx::query_as("SELECT ics_created_at AS created_at, ics_last_fetch AS last_fetch, ics_client AS client FROM users WHERE id = ? AND ics_token_hash IS NOT NULL")
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await?;
    let two_factor = crate::twofa::enabled(&state, &user.id).await?;
    // Geräte, die schon vor der Einführung angemeldet waren, jetzt merken
    let device = crate::auth::device_header(&state, &user.id, &headers, false).await;
    Ok((device, Json(Me { user, two_factor, has_calendar: calendar.is_some(), calendar })))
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
    if !b.email.trim().is_empty() && b.email.trim().to_lowercase() != user.email.to_lowercase() {
        // Wenige Wechsel am Tag – sonst ließe sich ausprobieren, welche Adressen andere Konten haben
        reserve_attempt(&state, "mailchange", &user.id)?;
        crate::auth::email_free(&state, b.email.trim(), &user.id).await?;
    }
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
    reserve_attempt(&state, "pw", &user.id)?;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if !crate::auth::verify_password_async(&b.current, &hash, true).await? {
        return Err(bad("Das aktuelle Passwort stimmt nicht"));
    }
    release_attempt(&state, "pw", &user.id);
    validate_password(&b.new)?;
    let new = hash_password_async(&b.new).await?;
    let current = crate::auth::session_cookie(&headers).map(|t| crate::crypto::sha256_hex(t.as_bytes())).unwrap_or_default();
    let mut tx = state.db.begin().await?;
    // Nur, wenn das eben geprüfte Passwort noch gilt (es könnte gerade zurückgesetzt worden sein)
    let n = sqlx::query("UPDATE users SET password_hash = ? WHERE id = ? AND password_hash = ?").bind(new).bind(&user.id).bind(&hash).execute(&mut *tx).await?.rows_affected();
    if n == 0 {
        return Err(bad("Das aktuelle Passwort stimmt nicht"));
    }
    // Alle anderen Anmeldungen beenden (falls das alte Passwort oder ein Gerät in falsche Hände kam)
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id <> ?").bind(&user.id).bind(current).execute(&mut *tx).await?;
    tx.commit().await?;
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
    /// Eigenes Passwort (und Code) des Administrators – nötig, wenn es um fremde Zugänge oder Adminrechte geht
    #[serde(default)]
    current_password: String,
    #[serde(default)]
    code: String,
}

pub async fn create(State(state): State<AppState>, AdminUser(admin): AdminUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    if b.is_admin {
        crate::twofa::confirm(&state, &admin, &b.current_password, &b.code).await?;
    }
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
    /// Eigenes Passwort (und Code) des Administrators – nötig, wenn es um fremde Zugänge oder Adminrechte geht
    #[serde(default)]
    current_password: String,
    #[serde(default)]
    code: String,
}

pub async fn update(State(state): State<AppState>, AdminUser(admin): AdminUser, Path(id): Path<String>, Json(b): Json<UpdateBody>) -> ApiResult<Json<Value>> {
    if id == admin.id && (!b.is_admin || b.disabled) {
        return Err(bad("Du kannst dir die eigenen Adminrechte nicht entziehen"));
    }
    let password = b.password.filter(|p| !p.is_empty());
    // Der Weg fürs eigene Konto verlangt das bisherige Passwort bzw. den Code – hier nicht umgehbar.
    // Ausgesperrt? Auf dem Server: nexoravault reset-password bzw. reset-2fa
    if id == admin.id && (password.is_some() || b.reset_two_factor) {
        return Err(bad("Dein eigenes Passwort und deine Zwei-Faktor-Anmeldung änderst du unter „Mein Konto“"));
    }
    if let Some(pw) = &password {
        validate_password(pw)?;
    }
    let (was_admin, was_disabled): (bool, bool) = sqlx::query_as("SELECT is_admin, disabled FROM users WHERE id = ?").bind(&id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    let new_admin = b.is_admin && !b.disabled && (!was_admin || was_disabled);
    if new_admin || password.is_some() || b.reset_two_factor {
        crate::twofa::confirm(&state, &admin, &b.current_password, &b.code).await?;
    }
    let hash = match &password {
        Some(pw) => Some(hash_password_async(pw).await?),
        None => None,
    };
    let mut tx = state.db.begin().await?;
    let n = sqlx::query("UPDATE users SET is_admin = ?, disabled = ?, password_hash = COALESCE(?, password_hash) WHERE id = ?").bind(b.is_admin).bind(b.disabled).bind(&hash).bind(&id).execute(&mut *tx).await?.rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    if b.reset_two_factor {
        crate::twofa::clear(&mut *tx, &id).await?;
    }
    if b.reset_two_factor || hash.is_some() || b.disabled {
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(&id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    let detail = format!("Admin: {}, gesperrt: {}, Passwort neu: {}, 2FA zurückgesetzt: {}", b.is_admin, b.disabled, password.is_some(), b.reset_two_factor);
    crate::audit::log(&state.db, Some(&admin.id), None, "user.update", &id, &detail).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    /// Bereiche, in denen sonst nur Leser sind: „handover“ = ein Leser wird Besitzer, „delete“ = löschen
    readonly_spaces: Option<String>,
}

/// Löscht den Nutzer. Bereiche, in denen er alleiniger Besitzer war, gehen an einen anderen
/// Bearbeiter über; ohne weitere Mitglieder werden sie mit allen Daten gelöscht. Gibt es nur noch
/// Leser, entscheidet der Administrator – aus „nur ansehen“ wird nie stillschweigend „Besitzer“.
pub async fn delete(State(state): State<AppState>, AdminUser(admin): AdminUser, Path(id): Path<String>, Query(q): Query<DeleteQuery>) -> ApiResult<Json<Value>> {
    if id == admin.id {
        return Err(bad("Du kannst dich nicht selbst löschen"));
    }
    let mut tx = state.db.begin().await?;
    let owned: Vec<String> = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ? AND role = 'owner'").bind(&id).fetch_all(&mut *tx).await?;
    let mut orphaned = Vec::new();
    let mut heirs: Vec<(String, String)> = Vec::new();
    let mut readers: Vec<String> = Vec::new();
    for space in owned {
        let other_owner: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE space_id = ? AND role = 'owner' AND user_id <> ?").bind(&space).bind(&id).fetch_one(&mut *tx).await?;
        if other_owner > 0 {
            continue;
        }
        let others: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT u.id, u.username, m.role = 'editor' AND u.disabled = 0 FROM space_members m JOIN users u ON u.id = m.user_id
             WHERE m.space_id = ? AND m.user_id <> ? ORDER BY u.disabled, m.role = 'editor' DESC, u.username",
        )
        .bind(&space)
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?;
        let heir = others.iter().find(|o| o.2).or_else(|| others.first().filter(|_| q.readonly_spaces.as_deref() == Some("handover")));
        match heir {
            Some(h) => heirs.push((space, h.0.clone())),
            None if others.is_empty() || q.readonly_spaces.as_deref() == Some("delete") => orphaned.push(space),
            None => readers.push(others[0].1.clone()),
        }
    }
    if !readers.is_empty() {
        let n = readers.len();
        readers.sort();
        readers.dedup();
        return Err(ApiError::Conflict(format!(
            "{} dieses Kontos {} sonst niemanden, der bearbeiten darf (nur ansehen: {}). Entscheide, ob diese Person Besitzer wird oder alles darin gelöscht wird.",
            if n == 1 { "Ein Bereich".to_string() } else { format!("{n} Bereiche") },
            if n == 1 { "hat" } else { "haben" },
            readers.join(", ")
        )));
    }
    for (space, heir) in &heirs {
        sqlx::query("UPDATE space_members SET role = 'owner' WHERE space_id = ? AND user_id = ?").bind(space).bind(heir).execute(&mut *tx).await?;
    }
    for space in &orphaned {
        crate::sign::check_space_delete(&mut tx, space).await?;
        sqlx::query("DELETE FROM spaces WHERE id = ?").bind(space).execute(&mut *tx).await?;
    }
    // Teilen-Links des Kontos beenden – sonst blieben sie ohne Ersteller weiter gültig
    sqlx::query("DELETE FROM share_links WHERE created_by = ?").bind(&id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM users WHERE id = ?").bind(&id).execute(&mut *tx).await?;
    tx.commit().await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "user.delete", &id, "").await;
    for (space, heir) in &heirs {
        crate::audit::log(&state.db, Some(&admin.id), Some(space), "space.owner", heir, "Besitzer gelöscht").await;
    }
    // Suchindex der mitgelöschten Dokumente entfernen (DSGVO: wirklich weg)
    crate::documents::unindex_orphans(&state.db).await?;
    crate::storage::collect_garbage(&state).await;
    Ok(Json(json!({"ok": true, "deleted_spaces": orphaned.len()})))
}
