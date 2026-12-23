//! Anmeldung, Sitzungen und Zugriffsrechte.
//!
//! - Passwörter: Argon2id.
//! - Sitzungen liegen serverseitig (widerrufbar): Cookie mit 256 Bit Zufall, in der DB nur der SHA-256.
//! - CSRF: SameSite=Strict + Pflicht-Header `X-NV-Request` bei allen ändernden Anfragen.
//! - Brute-Force: höchstens 10 Fehlversuche pro IP in 5 Minuten. Gezählt wird VOR der Prüfung,
//!   damit viele gleichzeitige Anfragen die Grenze nicht unterlaufen.
//! - Zwei-Faktor-Anmeldung (TOTP) je Konto, siehe twofa.rs.
//! - Bereiche: Jeder Zugriff auf Daten prüft die Mitgliedschaft im Bereich (`space_role`).

use crate::{
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, time::Instant};

pub const COOKIE: &str = "nv_session";
const SESSION_DAYS: i64 = 30;
const MAX_ATTEMPTS: u32 = 10;
const ATTEMPT_WINDOW_SECS: u64 = 300;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CurrentUser {
    pub id: String,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub full_name: String,
    pub address: String,
    pub is_admin: bool,
    pub notify_email: bool,
}

pub struct AdminUser(pub CurrentUser);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Editor,
    Owner,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "viewer" => Some(Role::Viewer),
            "editor" => Some(Role::Editor),
            "owner" => Some(Role::Owner),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Owner => "owner",
        }
    }
}

/// Rolle des Nutzers im Bereich – `None`, wenn er kein Mitglied ist.
pub async fn space_role(state: &AppState, user: &CurrentUser, space_id: &str) -> ApiResult<Option<Role>> {
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM space_members WHERE space_id = ? AND user_id = ?")
        .bind(space_id)
        .bind(&user.id)
        .fetch_optional(&state.db)
        .await?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// Verlangt mindestens `min` im Bereich. Nicht-Mitglieder bekommen „nicht gefunden“,
/// damit fremde Bereiche nicht einmal erratbar sind.
pub async fn require_space(state: &AppState, user: &CurrentUser, space_id: &str, min: Role) -> ApiResult<Role> {
    match space_role(state, user, space_id).await? {
        None => Err(ApiError::NotFound),
        Some(r) if r < min => Err(ApiError::Forbidden),
        Some(r) => Ok(r),
    }
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| anyhow::anyhow!("{e}"))?.to_string())
}

/// Höchstens vier Passwortprüfungen gleichzeitig, und nicht auf den Webserver-Threads –
/// eine Flut von Anmeldeversuchen soll den Rest nicht lahmlegen.
static HASH_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

pub async fn verify_password_async(password: &str, hash: &str) -> bool {
    let Ok(_slot) = HASH_SLOTS.acquire().await else { return false };
    let (p, h) = (password.to_string(), hash.to_string());
    tokio::task::spawn_blocking(move || verify_password(&p, &h)).await.unwrap_or(false)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

pub fn validate_password(password: &str) -> ApiResult<()> {
    if password.chars().count() < 10 {
        return Err(bad("Das Passwort muss mindestens 10 Zeichen haben"));
    }
    Ok(())
}

pub fn validate_username(name: &str) -> ApiResult<()> {
    let ok = (2..=32).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok {
        return Err(bad("Benutzername: 2–32 Zeichen, nur Buchstaben, Ziffern, Punkt, Binde- und Unterstrich"));
    }
    Ok(())
}

pub fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| {
        let (k, v) = c.trim().split_once('=')?;
        (k == COOKIE).then(|| v.to_string())
    })
}

const USER_COLS: &str = "u.id, u.username, u.email, u.display_name, u.full_name, u.address, u.is_admin, u.notify_email";

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = session_cookie(&parts.headers).ok_or(ApiError::Unauthorized)?;
        let sid = sha256_hex(token.as_bytes());
        let user: Option<CurrentUser> = sqlx::query_as(&format!(
            "SELECT {USER_COLS} FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.id = ? AND s.expires_at > ? AND u.disabled = 0"
        ))
        .bind(&sid)
        .bind(now())
        .fetch_optional(&state.db)
        .await?;
        let user = user.ok_or(ApiError::Unauthorized)?;
        let _ = sqlx::query("UPDATE sessions SET last_seen_at = ? WHERE id = ? AND last_seen_at < ?")
            .bind(now())
            .bind(&sid)
            .bind((chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            .execute(&state.db)
            .await;
        Ok(user)
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        if !user.is_admin {
            return Err(ApiError::Forbidden);
        }
        Ok(AdminUser(user))
    }
}

/// CSRF-Schutz: ändernde API-Aufrufe brauchen den Header, den fremde Seiten nicht setzen können.
pub async fn csrf_guard(req: Request, next: Next) -> Response {
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if mutating && req.uri().path().starts_with("/api/") && req.headers().get("x-nv-request").is_none() {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": "Bitte lade die Seite neu und versuche es noch einmal."}))).into_response();
    }
    next.run(req).await
}

/// Echte Client-IP. Proxy-Header zählen nur, wenn die Verbindung vom eigenen Proxy kommt
/// (lokal, oder ausdrücklich `NV_TRUST_PROXY=true`), sonst könnte jeder seine IP fälschen.
pub fn client_ip(state: &AppState, addr: &SocketAddr, headers: &HeaderMap) -> String {
    let from_proxy = match state.cfg.trust_proxy {
        Some(explicit) => explicit,
        None => addr.ip().is_loopback(),
    };
    if from_proxy {
        // Der Header kann mehrfach vorkommen: Manche Proxys (HAProxy) hängen eine eigene Zeile an,
        // statt die vorhandene zu verlängern. Nur die allerletzte stammt sicher vom Proxy.
        let get = |n: &str| headers.get_all(n).iter().next_back().and_then(|v| v.to_str().ok());
        // Bei X-Forwarded-For zählt der letzte Eintrag (den hat unser Proxy angehängt – alles
        // davor kann der Client erfunden haben). X-Real-IP nur, wenn es den nicht gibt: Manche
        // Proxys reichen ein vom Client mitgeschicktes X-Real-IP unverändert durch.
        let candidate = get("x-forwarded-for").and_then(|v| v.rsplit(',').next()).map(|v| v.trim().to_string()).or_else(|| get("x-real-ip").map(|v| v.trim().to_string()));
        if let Some(ip) = candidate.and_then(|v| v.parse::<std::net::IpAddr>().ok()) {
            return ip.to_string();
        }
    }
    addr.ip().to_string()
}

/// Fehlversuche je Konto (gegen verteiltes Durchprobieren von vielen IPs)
const MAX_ACCOUNT_ATTEMPTS: u32 = 20;
/// Obergrenze der gemerkten Einträge (Speicher)
const MAX_TRACKED: usize = 100_000;

/// IPv6-Adressen zählen je /64-Netz (so viele Adressen hat jeder Anschluss)
fn attempt_key(key: &str) -> String {
    match key.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        _ => key.to_string(),
    }
}

/// (höchstens so viele Fehlversuche, in so vielen Sekunden)
fn limits(key: &str) -> (u32, u64) {
    if key.starts_with("2fa:") {
        // Sechsstellige Codes: strenger, sonst ließen sie sich mit Geduld erraten
        (5, 900)
    } else if key.starts_with("user:") || key.starts_with("link:") {
        (MAX_ACCOUNT_ATTEMPTS, ATTEMPT_WINDOW_SECS)
    } else {
        (MAX_ATTEMPTS, ATTEMPT_WINDOW_SECS)
    }
}

/// Einen Versuch belegen, BEVOR geprüft wird. Prüfen und Zählen passieren in einem Schritt:
/// Auch tausend gleichzeitige Anfragen kommen nicht über die Grenze. Bei Erfolg den Versuch mit
/// [`release_attempt`] zurückgeben.
pub async fn reserve_attempt(state: &AppState, key: &str) -> ApiResult<()> {
    let key = &attempt_key(key);
    let mut map = state.login_attempts.lock().await;
    map.retain(|k, (_, t)| t.elapsed().as_secs() < limits(k).1);
    // Liste voll (Flut von Versuchen): Neue Schlüssel werden nicht mehr einzeln gezählt –
    // dann gilt der gemeinsame Zähler, sonst wäre die Sperre einfach ausgehebelt.
    let key = if map.len() >= MAX_TRACKED && !map.contains_key(key) { "overflow" } else { key };
    let e = map.entry(key.to_string()).or_insert((0, Instant::now()));
    if e.0 >= limits(key).0 {
        return Err(ApiError::TooManyRequests);
    }
    e.0 += 1;
    Ok(())
}

/// Der Versuch war richtig: zählt nicht als Fehlversuch.
pub async fn release_attempt(state: &AppState, key: &str) {
    if let Some(e) = state.login_attempts.lock().await.get_mut(&attempt_key(key)) {
        e.0 = e.0.saturating_sub(1);
    }
}

fn session_cookie_header(state: &AppState, token: &str, max_age: i64) -> String {
    let secure = if state.cfg.secure_cookie { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
}

/// Legt eine Sitzung an und liefert den Set-Cookie-Header.
pub async fn start_session(state: &AppState, user_id: &str, ip: &str, ua: &str) -> ApiResult<String> {
    let token = random_token(32);
    let expires = (chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    sqlx::query("INSERT INTO sessions (id, user_id, created_at, expires_at, last_seen_at, user_agent, ip) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(sha256_hex(token.as_bytes()))
        .bind(user_id)
        .bind(now())
        .bind(expires)
        .bind(now())
        .bind(ua.chars().take(200).collect::<String>())
        .bind(ip)
        .execute(&state.db)
        .await?;
    Ok(session_cookie_header(state, &token, SESSION_DAYS * 86400))
}

#[derive(Deserialize)]
pub struct LoginBody {
    username: String,
    password: String,
    /// Code aus der Authenticator-App oder ein Notfallcode (nur bei Zwei-Faktor-Anmeldung)
    #[serde(default)]
    code: String,
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> ApiResult<Response> {
    let ip = client_ip(&state, &addr, &headers);
    let account = format!("user:{}", body.username.trim().to_lowercase().chars().take(200).collect::<String>());
    // Von diesem Anschluss war das Konto schon angemeldet? Dann eigener Zähler – sonst könnte ein
    // Fremder das Konto mit absichtlich falschen Passwörtern dauerhaft aussperren.
    let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.ip = ?1 AND (u.username = ?2 OR (u.email <> '' AND lower(u.email) = lower(?2))))")
        .bind(&ip)
        .bind(body.username.trim())
        .fetch_one(&state.db)
        .await?;
    let account = if known { format!("{account}|{ip}") } else { account };
    reserve_attempt(&state, &ip).await?;
    reserve_attempt(&state, &account).await?;
    let row: Option<(String, String, bool)> = sqlx::query_as("SELECT id, password_hash, disabled FROM users WHERE username = ? OR (email <> '' AND lower(email) = lower(?)) ORDER BY username = ?1 DESC LIMIT 1")
        .bind(body.username.trim())
        .bind(body.username.trim())
        .fetch_optional(&state.db)
        .await?;
    // Auch bei unbekanntem Nutzer hashen, damit die Antwortzeit nichts verrät.
    let ok = match &row {
        Some((_, hash, false)) => verify_password_async(&body.password, hash).await,
        _ => {
            let _ = verify_password_async(&body.password, "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0$0000000000000000000000000000000000000000000").await;
            false
        }
    };
    if !ok {
        // Für den Administrator und Werkzeuge wie fail2ban ({:?} maskiert Zeilenumbrüche)
        tracing::warn!("Anmeldung fehlgeschlagen von {ip}: {:?}", body.username.chars().take(64).collect::<String>());
        return Err(bad("Benutzername oder Passwort falsch"));
    }
    release_attempt(&state, &ip).await;
    release_attempt(&state, &account).await;
    let (user_id, ..) = row.expect("geprüft");
    if crate::twofa::enabled(&state, &user_id).await? {
        if body.code.trim().is_empty() {
            // Passwort stimmt, es fehlt noch der Code – es gibt noch keine Sitzung
            return Ok(Json(serde_json::json!({"ok": false, "second_factor": true})).into_response());
        }
        let key = format!("2fa:{user_id}");
        reserve_attempt(&state, &key).await?;
        if !crate::twofa::check(&state, &user_id, &body.code).await? {
            tracing::warn!("Anmeldung fehlgeschlagen von {ip}: falscher Zwei-Faktor-Code");
            return Err(bad("Der Code stimmt nicht oder ist abgelaufen. Nimm den aktuellen Code aus der App."));
        }
        release_attempt(&state, &key).await;
    }
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let cookie = start_session(&state, &user_id, &ip, ua).await?;
    crate::audit::log(&state.db, Some(&user_id), None, "login", "", &ip).await;
    Ok(([(header::SET_COOKIE, cookie)], Json(serde_json::json!({"ok": true}))).into_response())
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = session_cookie(&headers) {
        sqlx::query("DELETE FROM sessions WHERE id = ?").bind(sha256_hex(token.as_bytes())).execute(&state.db).await?;
    }
    Ok(([(header::SET_COOKIE, session_cookie_header(&state, "", 0))], Json(serde_json::json!({"ok": true}))).into_response())
}

/// Meldet überall sonst ab (z. B. nach Passwortänderung oder verlorenem Handy).
pub async fn logout_others(State(state): State<AppState>, user: CurrentUser, headers: HeaderMap) -> ApiResult<Json<serde_json::Value>> {
    let current = session_cookie(&headers).map(|t| sha256_hex(t.as_bytes())).unwrap_or_default();
    let n = sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id <> ?").bind(&user.id).bind(current).execute(&state.db).await?.rows_affected();
    Ok(Json(serde_json::json!({"ended": n})))
}

/// Legt einen Nutzer samt eigenem Bereich „Privat“ an.
/// Eine E-Mail-Adresse gehört höchstens einem Konto (man meldet sich auch mit ihr an).
pub async fn email_free(state: &AppState, email: &str, except: &str) -> ApiResult<()> {
    if email.is_empty() {
        return Ok(());
    }
    let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id <> ? AND email <> '' AND lower(email) = lower(?))").bind(except).bind(email).fetch_one(&state.db).await?;
    if taken {
        return Err(ApiError::Conflict("Diese E-Mail-Adresse gehört schon zu einem anderen Konto".into()));
    }
    Ok(())
}

pub async fn create_user(state: &AppState, username: &str, email: &str, password: &str, is_admin: bool) -> ApiResult<String> {
    validate_username(username)?;
    validate_password(password)?;
    email_free(state, email.trim(), "").await?;
    let id = new_id();
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT INTO users (id, username, email, display_name, password_hash, is_admin, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(username)
        .bind(email.trim())
        .bind(username)
        .bind(hash_password(password)?)
        .bind(is_admin)
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(|e| match ApiError::from(e) {
            ApiError::Conflict(_) => ApiError::Conflict("Benutzername ist schon vergeben".into()),
            other => other,
        })?;
    let space = new_id();
    sqlx::query("INSERT INTO spaces (id, name, created_at) VALUES (?, 'Privat', ?)").bind(&space).bind(now()).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'owner')").bind(&space).bind(&id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(id)
}

#[derive(Deserialize)]
pub struct SetupBody {
    username: String,
    email: String,
    password: String,
    #[serde(default)]
    setup_code: String,
}

/// Datei mit dem Einrichtungscode (nur für den Dienst und root lesbar).
fn setup_code_path(state: &AppState) -> std::path::PathBuf {
    state.cfg.data_dir.join("setup-code")
}

/// Solange es keinen Nutzer gibt, braucht die Einrichtung einen Code, der nur auf dem Server
/// steht – sonst könnte ein Fremder, der die Seite zuerst findet, sich zum Admin machen.
pub async fn prepare_setup_code(state: &AppState) -> anyhow::Result<()> {
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&state.db).await?;
    let path = setup_code_path(state);
    if users > 0 {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    let code = match std::fs::read_to_string(&path) {
        Ok(c) if c.trim().len() >= 8 => c.trim().to_string(),
        _ => {
            // Gut abtippbar: 4×4 Zeichen ohne Verwechsler
            const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
            let raw = random_token(16);
            let chars: String = raw.bytes().take(16).map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char).collect();
            let code = format!("{}-{}-{}-{}", &chars[0..4], &chars[4..8], &chars[8..12], &chars[12..16]);
            crate::crypto::write_private(&path, code.as_bytes())?;
            code
        }
    };
    tracing::warn!("Einrichtungscode für das erste Konto: {code}  (steht auch in {})", path.display());
    Ok(())
}

/// Erster Start: Admin anlegen. Nur möglich, solange es keinen Nutzer gibt.
pub async fn setup(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<SetupBody>,
) -> ApiResult<Response> {
    // Sperre gegen zwei gleichzeitige Einrichtungen
    static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SETUP.lock().await;
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&state.db).await?;
    if users > 0 {
        return Err(ApiError::Forbidden);
    }
    let ip = client_ip(&state, &addr, &headers);
    reserve_attempt(&state, &ip).await?;
    let expected = std::fs::read_to_string(setup_code_path(&state)).unwrap_or_default();
    let given = body.setup_code.trim().to_uppercase();
    let expected = expected.trim();
    if expected.is_empty() || !bool::from(subtle::ConstantTimeEq::ct_eq(given.as_bytes(), expected.as_bytes())) {
        return Err(bad("Einrichtungscode stimmt nicht. Er steht im Server-Protokoll (journalctl -u nexoravault) und in der Datei setup-code im Datenverzeichnis."));
    }
    release_attempt(&state, &ip).await;
    let id = create_user(&state, body.username.trim(), &body.email, &body.password, true).await?;
    let _ = std::fs::remove_file(setup_code_path(&state));
    let cookie = start_session(&state, &id, &ip, "").await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(serde_json::json!({"ok": true}))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_are_ordered() {
        assert!(Role::Owner > Role::Editor && Role::Editor > Role::Viewer);
        assert_eq!(Role::parse("editor"), Some(Role::Editor));
        assert_eq!(Role::parse("admin"), None);
    }

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("sehr-geheimes-passwort").unwrap();
        assert!(verify_password("sehr-geheimes-passwort", &h));
        assert!(!verify_password("falsch", &h));
    }

    #[test]
    fn username_rules() {
        assert!(validate_username("max.mustermann").is_ok());
        assert!(validate_username("a").is_err());
        assert!(validate_username("max mustermann").is_err());
    }
}
