//! Anmeldung, Sitzungen und Zugriffsrechte.
//!
//! - Passwörter: Argon2id.
//! - Sitzungen liegen serverseitig (widerrufbar): Cookie mit 256 Bit Zufall, in der DB nur der SHA-256.
//! - CSRF: SameSite=Strict + Pflicht-Header `X-NV-Request` bei allen ändernden Anfragen.
//! - Brute-Force: Fehlversuche zählen je Anschluss und je Konto, bekannte Geräte getrennt
//!   (siehe throttle.rs). Gezählt wird VOR der Prüfung, damit viele gleichzeitige Anfragen die
//!   Grenze nicht unterlaufen.
//! - Zwei-Faktor-Anmeldung (TOTP) je Konto, siehe twofa.rs.
//! - Bereiche: Jeder Zugriff auf Daten prüft die Mitgliedschaft im Bereich (`space_role`).

use crate::{
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState, Peers},
    throttle,
};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{AppendHeaders, IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock, Once},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const COOKIE: &str = "nv_session";
const SESSION_DAYS: i64 = 30;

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
/// eine Flut von Anmeldeversuchen soll den Rest nicht lahmlegen. Ein Platz ist für bekannte
/// Geräte und Angemeldete reserviert, damit Fremde sie nicht warten lassen können.
static HASH_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(3)));
static HASH_KNOWN: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(1)));
/// So viele Unbekannte dürfen anstehen, und so lange
static HASH_QUEUE: Semaphore = Semaphore::const_new(64);
const HASH_WAIT: Duration = Duration::from_secs(15);

async fn hash_slot(known: bool) -> ApiResult<OwnedSemaphorePermit> {
    #[cfg(test)]
    if tests::BUSY.try_with(|_| ()).is_ok() {
        return Err(ApiError::TooManyRequests);
    }
    let busy = |_| ApiError::TooManyRequests;
    if known {
        return tokio::select! {
            biased;
            p = HASH_KNOWN.clone().acquire_owned() => p,
            p = HASH_SLOTS.clone().acquire_owned() => p,
        }
        .map_err(busy);
    }
    let _queued = HASH_QUEUE.try_acquire().map_err(|_| ApiError::TooManyRequests)?;
    tokio::time::timeout(HASH_WAIT, HASH_SLOTS.clone().acquire_owned()).await.map_err(|_| ApiError::TooManyRequests)?.map_err(busy)
}

/// Passwort prüfen. `known`: bekanntes Gerät oder schon angemeldet (wartet nicht hinter Fremden).
/// Der Platz gehört der Rechnung selbst: Trennt der Client die Verbindung, wird er erst frei,
/// wenn sie wirklich fertig ist.
pub async fn verify_password_async(password: &str, hash: &str, known: bool) -> ApiResult<bool> {
    let slot = hash_slot(known).await?;
    let (p, h) = (password.to_string(), hash.to_string());
    let job = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        verify_password(&p, &h)
    });
    Ok(job.await.unwrap_or(false))
}

pub async fn hash_password_async(password: &str) -> ApiResult<String> {
    let slot = hash_slot(true).await?;
    let p = password.to_string();
    let job = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        hash_password(&p)
    });
    Ok(job.await.map_err(anyhow::Error::from)??)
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
    cookie(headers, COOKIE)
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| {
        let (k, v) = c.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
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

/// Kommt die Anfrage vom eigenen Proxy? Nur dann zählen seine Kopfzeilen.
fn from_proxy(state: &AppState, addr: &SocketAddr, headers: &HeaderMap) -> bool {
    let peer = addr.ip().to_canonical();
    let Some(p) = &state.cfg.trust_proxy else { return peer.is_loopback() };
    let Some(s) = &p.secret else { return p.peers.contains(peer) };
    // Das Geheimnis weist den Proxy aus. Ohne eigene Angabe in NV_TRUST_PROXY (dann steht hier
    // Loopback oder Private) ist deshalb egal, über welche Adresse des Servers er kommt.
    let auto = matches!(p.peers, Peers::Loopback | Peers::Private);
    let secret_ok = headers.get("x-nv-proxy").is_some_and(|v| subtle::ConstantTimeEq::ct_eq(v.as_bytes(), s.as_bytes()).into());
    secret_ok && (auto || p.peers.contains(peer))
}

/// Nur einmal je Start, sonst füllt jeder Besucher das Protokoll
fn warn_proxy(done: &Once, text: &str) {
    done.call_once(|| tracing::warn!("{text}"));
}

/// Echte Client-IP. Proxy-Header zählen nur, wenn die Verbindung vom eigenen Proxy kommt
/// (siehe [`from_proxy`]), sonst könnte jeder seine IP fälschen.
pub fn client_ip(state: &AppState, addr: &SocketAddr, headers: &HeaderMap) -> String {
    static IGNORED: Once = Once::new();
    static MIXED: Once = Once::new();
    static MISSING: Once = Once::new();
    let peer = addr.ip().to_canonical().to_string();
    let https = state.cfg.public_url.starts_with("https://");
    // Der Header kann mehrfach vorkommen: Manche Proxys (HAProxy) hängen eine eigene Zeile an,
    // statt die vorhandene zu verlängern. Nur die allerletzte stammt sicher vom Proxy – und darin
    // der letzte Eintrag, alles davor kann der Client erfunden haben.
    let get = |n: &str| headers.get_all(n).iter().next_back().map(|v| v.to_str().ok().and_then(|v| parse_ip(v.rsplit(',').next().unwrap_or(""))));
    let (forwarded, real) = (get("x-forwarded-for"), get("x-real-ip"));
    if !from_proxy(state, addr, headers) {
        if https && forwarded.is_some() && crate::state::is_private(addr.ip()) {
            warn_proxy(&IGNORED, &format!("Proxy-Kopfzeilen von {peer} werden nicht übernommen – alle Besucher zählen als eine Adresse. Ist das der eigene Reverse-Proxy, NV_TRUST_PROXY={peer} setzen (und NV_PROXY_SECRET prüfen, falls gesetzt)."));
        }
        return peer;
    }
    let ip = match (forwarded, real) {
        (Some(f), None) => f,
        (None, Some(r)) => r,
        // Ein Proxy, der beide setzt, trägt dieselbe Adresse ein. Verschieden heißt: Eine davon hat
        // der Client selbst mitgeschickt – dann glauben wir keiner.
        (Some(f), Some(r)) => {
            if f != r {
                warn_proxy(&MIXED, "Der Reverse-Proxy meldet zwei verschiedene Client-Adressen (X-Forwarded-For und X-Real-IP) – beide werden ignoriert. Er muss beide Kopfzeilen selbst setzen, bei nginx: proxy_set_header X-Forwarded-For $remote_addr; proxy_set_header X-Real-IP $remote_addr;");
            }
            f.filter(|_| f == r)
        }
        (None, None) => {
            if https {
                warn_proxy(&MISSING, "Der Reverse-Proxy meldet keine Client-Adresse – alle Besucher zählen als eine. Bitte X-Forwarded-For und X-Real-IP setzen, bei nginx: proxy_set_header X-Forwarded-For $remote_addr; proxy_set_header X-Real-IP $remote_addr;");
            }
            None
        }
    };
    ip.map_or(peer, |i| i.to_string())
}

/// Adresse mit oder ohne Port („203.0.113.7“, „203.0.113.7:4711“, „[2001:db8::1]:4711“)
fn parse_ip(v: &str) -> Option<IpAddr> {
    let v = v.trim();
    v.parse::<IpAddr>().ok().or_else(|| v.parse::<SocketAddr>().ok().map(|a| a.ip())).map(|i| i.to_canonical())
}

// ---------- Bekannte Geräte ----------

/// Bleibt nach dem Abmelden bestehen. Gibt keinen Zugang – nur einen eigenen Zähler für Fehlversuche.
const DEVICE_COOKIE: &str = "nv_device";
pub const DEVICE_DAYS: i64 = 400;
const MAX_DEVICES: i64 = 20;

/// War dieses Gerät oder dieser Anschluss schon mit dem Konto angemeldet? Liefert den Namen seines Zählers.
async fn known(state: &AppState, user_id: &str, ip: &str, headers: &HeaderMap) -> ApiResult<Option<String>> {
    if let Some(d) = known_device(state, user_id, headers).await? {
        return Ok(Some(format!("{user_id}|{d}")));
    }
    let ips: Vec<String> = sqlx::query_scalar("SELECT DISTINCT ip FROM sessions WHERE user_id = ? AND expires_at > ?").bind(user_id).bind(now()).fetch_all(&state.db).await?;
    let net = throttle::net(ip);
    Ok(ips.iter().any(|i| throttle::net(i) == net).then(|| format!("{user_id}|{net}")))
}

async fn known_device(state: &AppState, user_id: &str, headers: &HeaderMap) -> ApiResult<Option<String>> {
    let Some(d) = cookie(headers, DEVICE_COOKIE).map(|t| sha256_hex(t.as_bytes())) else { return Ok(None) };
    Ok(sqlx::query_scalar("SELECT device FROM login_devices WHERE device = ? AND user_id = ?").bind(d).bind(user_id).fetch_optional(&state.db).await?)
}

/// Gerät für dieses Konto merken; liefert den Set-Cookie-Header. Mehrere Konten auf einem Gerät
/// teilen sich das Cookie.
async fn remember_device(state: &AppState, user_id: &str, headers: &HeaderMap) -> ApiResult<String> {
    let old = match cookie(headers, DEVICE_COOKIE) {
        Some(t) => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM login_devices WHERE device = ?)").bind(sha256_hex(t.as_bytes())).fetch_one(&state.db).await?,
        None => false,
    };
    let token = cookie(headers, DEVICE_COOKIE).filter(|_| old).unwrap_or_else(|| random_token(32));
    sqlx::query("INSERT INTO login_devices (device, user_id, created_at, last_used) VALUES (?1, ?2, ?3, ?3) ON CONFLICT(device, user_id) DO UPDATE SET last_used = ?3")
        .bind(sha256_hex(token.as_bytes()))
        .bind(user_id)
        .bind(now())
        .execute(&state.db)
        .await?;
    sqlx::query("DELETE FROM login_devices WHERE user_id = ?1 AND device NOT IN (SELECT device FROM login_devices WHERE user_id = ?1 ORDER BY last_used DESC, rowid DESC LIMIT ?2)")
        .bind(user_id)
        .bind(MAX_DEVICES)
        .execute(&state.db)
        .await?;
    let secure = if state.cfg.secure_cookie { "; Secure" } else { "" };
    Ok(format!("{DEVICE_COOKIE}={token}; Path=/api; HttpOnly; SameSite=Strict; Max-Age={}{secure}", DEVICE_DAYS * 86400))
}

/// Set-Cookie-Header fürs Gerät. Klappt das nicht, geht die Anmeldung trotzdem weiter.
/// `renew = false`: nur, wenn das Gerät noch nicht bekannt ist (Sitzungen von vor dem Update).
pub async fn device_header(state: &AppState, user_id: &str, headers: &HeaderMap, renew: bool) -> AppendHeaders<Option<(header::HeaderName, String)>> {
    let res = async {
        if !renew && known_device(state, user_id, headers).await?.is_some() {
            return Ok(None);
        }
        remember_device(state, user_id, headers).await.map(Some)
    };
    let res: ApiResult<Option<String>> = res.await;
    AppendHeaders(res.unwrap_or_else(|e| {
        tracing::warn!("Gerät nicht gemerkt: {e}");
        None
    }).map(|c| (header::SET_COOKIE, c)))
}

fn session_cookie_header(state: &AppState, token: &str, max_age: i64) -> String {
    let secure = if state.cfg.secure_cookie { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
}

/// Legt eine Sitzung an und liefert den Set-Cookie-Header.
pub async fn start_session(state: &AppState, user_id: &str, ip: &str, ua: &str) -> ApiResult<String> {
    session_if(state, user_id, None, ip, ua).await?.ok_or(ApiError::Unauthorized)
}

/// Wie [`start_session`], aber nur, wenn der geprüfte Stand (Passwort-Hash, zweiter Faktor an/aus)
/// noch gilt und das Konto nicht gesperrt ist. Während der Prüfung kann das Passwort geändert worden sein.
async fn session_if(state: &AppState, user_id: &str, checked: Option<(&str, bool)>, ip: &str, ua: &str) -> ApiResult<Option<String>> {
    let token = random_token(32);
    let expires = (chrono::Utc::now() + chrono::Duration::days(SESSION_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let n = sqlx::query(
        "INSERT INTO sessions (id, user_id, created_at, expires_at, last_seen_at, user_agent, ip)
         SELECT ?1, id, ?3, ?4, ?3, ?5, ?6 FROM users WHERE id = ?2 AND disabled = 0 AND (?7 IS NULL OR (password_hash = ?7 AND totp_enabled = ?8))",
    )
    .bind(sha256_hex(token.as_bytes()))
    .bind(user_id)
    .bind(now())
    .bind(expires)
    .bind(ua.chars().take(200).collect::<String>())
    .bind(ip)
    .bind(checked.map(|c| c.0))
    .bind(checked.map(|c| c.1))
    .execute(&state.db)
    .await?
    .rows_affected();
    Ok((n == 1).then(|| session_cookie_header(state, &token, SESSION_DAYS * 86400)))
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
    let name: String = body.username.trim().chars().take(200).collect();
    let row: Option<(String, String, bool, bool)> = sqlx::query_as("SELECT id, password_hash, disabled, totp_enabled FROM users WHERE username = ?1 OR (email <> '' AND lower(email) = lower(?1)) ORDER BY username = ?1 DESC LIMIT 1")
        .bind(&name)
        .fetch_optional(&state.db)
        .await?;
    let known = match &row {
        Some((id, ..)) => known(&state, id, &ip, &headers).await?,
        None => None,
    };
    let limiter = &state.login_attempts;
    let mut ticket = match &known {
        Some(k) => limiter.enter_known(k, Instant::now())?,
        None => {
            // Gezählt wird je Konto, egal ob mit Benutzername oder E-Mail angesprochen. Namen ohne
            // Konto zählen genauso – sonst verriete die Bremse, welche es gibt.
            let account = match &row {
                Some((id, ..)) => id.clone(),
                None => format!("?{}", sha256_hex(name.to_lowercase().as_bytes())),
            };
            limiter.enter(throttle::login_nets(&ip), ("account", account), &ip, Instant::now())?
        }
    };
    // Auch bei unbekanntem Nutzer hashen, damit die Antwortzeit nichts verrät.
    let (hash, known_here) = match &row {
        Some((_, hash, false, _)) => (hash.as_str(), known.is_some()),
        _ => ("$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0$0000000000000000000000000000000000000000000", false),
    };
    let right = match verify_password_async(&body.password, hash, known_here).await {
        Ok(r) => r,
        Err(e) => {
            // Gerade zu viel los, nichts geprüft – zählt nicht als Fehlversuch
            limiter.all_ok(ticket);
            return Err(e);
        }
    };
    let user = row.filter(|r| right && !r.2).map(|(id, hash, _, totp)| (id, hash, totp));
    let wrong = || {
        // Für den Administrator und Werkzeuge wie fail2ban ({:?} maskiert Zeilenumbrüche)
        tracing::warn!("Anmeldung fehlgeschlagen von {ip}: {:?}", name.chars().take(64).collect::<String>());
        bad("Benutzername oder Passwort falsch")
    };
    let Some((user_id, hash, totp)) = user else { return Err(wrong()) };
    limiter.account_ok(&mut ticket);
    if totp {
        if body.code.trim().is_empty() {
            limiter.all_ok(ticket);
            // Passwort stimmt, es fehlt noch der Code – es gibt noch keine Sitzung
            return Ok(Json(serde_json::json!({"ok": false, "second_factor": true})).into_response());
        }
        use crate::twofa::Second;
        // Ein falscher Code zählt auch gegen den Anschluss (`ticket` bleibt belegt)
        match crate::twofa::login_check(&state, &user_id, known.as_deref(), &ip, &body.code).await? {
            Second::Right => {}
            Second::Wrong => {
                tracing::warn!("Anmeldung fehlgeschlagen von {ip}: falscher Zwei-Faktor-Code");
                return Err(bad("Der Code stimmt nicht oder ist abgelaufen. Nimm den aktuellen Code aus der App."));
            }
            Second::Locked => {
                let text = "Zu viele falsche Codes. Nimm einen deiner Notfallcodes oder ein Gerät, auf dem du schon angemeldet warst – oder warte eine Weile.";
                return Ok((StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({ "error": text }))).into_response());
            }
        }
    }
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let session = session_if(&state, &user_id, Some((&hash, totp)), &ip, ua).await?.ok_or_else(wrong)?;
    limiter.all_ok(ticket);
    let device = device_header(&state, &user_id, &headers, true).await;
    crate::audit::log(&state.db, Some(&user_id), None, "login", "", &ip).await;
    Ok(([(header::SET_COOKIE, session)], device, Json(serde_json::json!({"ok": true}))).into_response())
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
    let hash = hash_password_async(password).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT INTO users (id, username, email, display_name, password_hash, is_admin, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(username)
        .bind(email.trim())
        .bind(username)
        .bind(hash)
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

/// Der Code folgt aus dem Hauptschlüssel. Die Datei ist nur zum Nachlesen da: Wer eine Sicherung
/// des Datenverzeichnisses verändert, kann so keinen eigenen Code unterschieben.
fn setup_code(state: &AppState) -> String {
    // Gut abtippbar: 4×4 Zeichen ohne Verwechsler
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    use hmac::Mac;
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(state.vault.key_hex().as_bytes()).expect("HMAC-Schlüssel");
    m.update(b"nexoravault-setup-code-v1");
    let raw = m.finalize().into_bytes();
    let groups: Vec<String> = raw[..16].chunks(4).map(|c| c.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect()).collect();
    groups.join("-")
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
    let code = setup_code(state);
    crate::crypto::write_private(&path, code.as_bytes())?;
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
    let nets = throttle::login_nets(&ip);
    if !state.login_attempts.take_all(&nets, Instant::now()) {
        return Err(ApiError::TooManyRequests);
    }
    let given = body.setup_code.trim().to_uppercase();
    let expected = setup_code(&state);
    if !bool::from(subtle::ConstantTimeEq::ct_eq(given.as_bytes(), expected.as_bytes())) {
        return Err(bad("Einrichtungscode stimmt nicht. Er steht im Server-Protokoll (journalctl -u nexoravault) und in der Datei setup-code im Datenverzeichnis."));
    }
    state.login_attempts.release(&nets);
    let id = create_user(&state, body.username.trim(), &body.email, &body.password, true).await?;
    let _ = std::fs::remove_file(setup_code_path(&state));
    let cookie = start_session(&state, &id, &ip, "").await?;
    let device = device_header(&state, &id, &headers, true).await;
    Ok(([(header::SET_COOKIE, cookie)], device, Json(serde_json::json!({"ok": true}))).into_response())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    tokio::task_local! {
        /// Gesetzt: Die Passwortprüfung meldet „zu viel los“ (nur im eigenen Test, nicht nebenan)
        pub static BUSY: ();
    }

    /// Belegt alle Plätze für Unbekannte (für Tests, die eine wartende Anmeldung brauchen)
    pub async fn hold_hash_slots() -> OwnedSemaphorePermit {
        HASH_SLOTS.clone().acquire_many_owned(3).await.unwrap()
    }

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
