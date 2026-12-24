//! Teilen-Links: Dokumente ohne Konto weitergeben – mit Ablaufdatum, optionalem Passwort und
//! Zähler, ob der Link geöffnet wurde.
//!
//! Die öffentliche Seite (`/s/<token>`) wird vom Server als schlichtes HTML ohne Skript
//! ausgeliefert. Sie zeigt nur die Dokumente, die beim Teilen ausgewählt wurden und noch im
//! selben Bereich liegen (nicht im Papierkorb, nicht verschoben).
//!
//! Zu jedem Link nennt NexoraVault die passenden Adressen: die öffentliche (für Empfänger im
//! Internet) und – falls vorhanden – die im Heimnetz, jeweils mit kurzer Prüfung.

use crate::{
    auth::{client_ip, hash_password_async, require_space, verify_password_async, CurrentUser, Role},
    crypto::{random_token, sha256_hex},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
    storage::{self, Variant},
    throttle::{self, Ticket},
};
use axum::{
    body::Body,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Form, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_DAYS: i64 = 90;
const MAX_DOCS: usize = 200;
/// Neue Links: so lang wie Konto-Passwörter. Ältere mit kürzerem Passwort gehen weiter auf.
const MIN_PASSWORD: usize = 10;
/// Falsche Passwörter je Link und Tag, alle Absender zusammen (steht in der Datenbank)
const FAILS_PER_DAY: i64 = 500;
/// Ab so vielen steht einmal am Tag ein Hinweis im Protokoll des Bereichs
const FAILS_NOTICE: i64 = 20;
/// Protokollzeilen für Abrufe je Tag: je Dokument und je Link. Gezählt wird trotzdem jeder Abruf.
const LOGS_PER_DOC: i64 = 3;
const LOGS_PER_LINK: i64 = 250;
/// Entschlüsselte Dateien, die gleichzeitig für Empfänger im Speicher liegen (MB): insgesamt (auf
/// kleinen Geräten weniger) und je Link
const PUBLIC_MB: u32 = 384;
const PUBLIC_MB_SMALL: u32 = 256;
const LINK_MB: u32 = 128;

// ---------- Adressen ----------

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Address {
    /// "public" (Internet) oder "local" (Heimnetz)
    kind: &'static str,
    base: String,
    /// Kurz geprüft: erreichbar (`Some(true)`), nicht erreichbar (`Some(false)`), unbekannt (`None`)
    ok: Option<bool>,
}

#[derive(Serialize)]
pub struct Addresses {
    list: Vec<Address>,
    /// Hinweis, warum die öffentliche Adresse für Empfänger im Internet nicht taugt
    public_hint: String,
}

/// Rechnername im Heimnetz (IP aus privaten Netzen, *.local, *.lan, *.fritz.box, ohne Punkt)?
fn is_local_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').split(']').next().unwrap_or(host);
    let h = if host.starts_with('[') { h } else { host.rsplit_once(':').map_or(host, |(a, p)| if p.chars().all(|c| c.is_ascii_digit()) { a } else { host }) };
    let h = h.to_lowercase();
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]),
        Ok(std::net::IpAddr::V6(ip)) => (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => !h.contains('.') && h != "localhost" || [".local", ".lan", ".home", ".fritz.box", ".internal", ".home.arpa"].iter().any(|s| h.ends_with(s)),
    }
}

/// Zeigt die Adresse ins Internet (nicht ins Heimnetz, nicht auf den eigenen Rechner)?
pub fn is_public_url(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
    !(host.is_empty() || is_local_host(host) || host.starts_with("localhost") || host.starts_with("127.") || host.starts_with("[::1]") || host.starts_with("0.0.0.0"))
}

/// Private IPv4-Adressen dieses Rechners (ohne Docker-/VM-Brücken).
fn lan_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    // In einem Container sind die eigenen Adressen nur intern (172.x) – nicht brauchbar
    if std::path::Path::new("/.dockerenv").exists() || std::path::Path::new("/run/.containerenv").exists() {
        return out;
    }
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut p = ifap;
        while !p.is_null() {
            let ifa = &*p;
            let name = if ifa.ifa_name.is_null() { String::new() } else { std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().to_string() };
            let virtual_if = ["docker", "br-", "veth", "virbr", "lxc", "cni", "flannel", "tailscale", "wg", "tun", "zt"].iter().any(|v| name.starts_with(v));
            if !ifa.ifa_addr.is_null() && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET && !virtual_if {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if ip.is_private() && !out.contains(&ip) {
                    out.push(ip);
                }
            }
            p = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out
}

fn trim_base(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// Adressen, unter denen der Link erreichbar sein sollte – mit kurzer Prüfung.
pub async fn addresses(state: &AppState, headers: &HeaderMap) -> Addresses {
    let public = trim_base(&state.cfg.public_url);
    let public_hint = match crate::users::internet_reachable(&public) {
        Ok(()) => String::new(),
        Err(_) => "Die eingestellte Adresse ist nur im Heimnetz erreichbar oder nicht verschlüsselt (https). Empfänger außerhalb deines Netzes können den Link so nicht öffnen. Der Administrator kann eine öffentliche https-Adresse (Domain mit Reverse-Proxy oder DynDNS) mit NV_PUBLIC_URL einstellen.".to_string(),
    };
    let mut list = Vec::new();
    // Öffentlich: Nur wenn sie wirklich fürs Internet taugt, prüfen wir sie auch (eigener Abruf
    // über die öffentliche Adresse – klappt bei manchen Routern nicht von innen, dann „unbekannt“)
    if public_hint.is_empty() {
        let ok = self_check(&format!("{public}/healthz")).await;
        list.push(Address { kind: "public", base: public.clone(), ok: if ok { Some(true) } else { None } });
    }
    // Heimnetz 1: die Adresse, über die man gerade selbst zugreift (die geht sicher)
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if is_local_host(host) {
        let proto = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).filter(|p| *p == "https").unwrap_or("http");
        list.push(Address { kind: "local", base: format!("{proto}://{host}"), ok: Some(true) });
    }
    // Heimnetz 2: eigene Netzwerk-Adressen, wenn der Dienst direkt im Netz lauscht
    if let Ok(listen) = state.cfg.listen.parse::<SocketAddr>() {
        if !listen.ip().is_loopback() {
            for ip in lan_ipv4() {
                let base = format!("http://{ip}:{}", listen.port());
                let reachable = tokio::time::timeout(Duration::from_millis(800), tokio::net::TcpStream::connect((ip, listen.port()))).await.is_ok_and(|r| r.is_ok());
                list.push(Address { kind: "local", base, ok: Some(reachable) });
            }
        }
    }
    // Öffentliche Adresse, die im Heimnetz liegt (z. B. http://192.168.178.20:8090): als Heimnetz-Adresse
    if !public_hint.is_empty() && !public.contains("://localhost") && !public.contains("://127.") {
        list.push(Address { kind: "local", base: public.clone(), ok: None });
    }
    // Gar nichts gefunden (z. B. Aufruf über localhost): wenigstens die Adresse, über die man gerade zugreift
    if list.is_empty() && !host.is_empty() {
        let proto = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).filter(|p| *p == "https").unwrap_or("http");
        list.push(Address { kind: "local", base: format!("{proto}://{host}"), ok: Some(true) });
    }
    let mut seen = std::collections::HashSet::new();
    list.retain(|a| seen.insert(a.base.trim_end_matches(":80").to_lowercase()));
    Addresses { list, public_hint }
}

/// Eigene Adresse abrufen (nur die vom Administrator eingestellte – kein Ziel von Nutzern).
async fn self_check(url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(4)).redirect(reqwest::redirect::Policy::limited(3)).build() else { return false };
    client.get(url).send().await.is_ok_and(|r| r.status().is_success())
}

pub async fn addresses_api(State(state): State<AppState>, _user: CurrentUser, headers: HeaderMap) -> Json<Addresses> {
    Json(addresses(&state, &headers).await)
}

// ---------- Verwalten (angemeldet) ----------

#[derive(Deserialize)]
pub struct CreateBody {
    document_ids: Vec<String>,
    days: i64,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Serialize)]
pub struct ShareRow {
    id: String,
    space_id: String,
    title: String,
    token: String,
    created_at: String,
    created_by: Option<String>,
    expires_at: String,
    expired: bool,
    has_password: bool,
    views: i64,
    downloads: i64,
    last_access: Option<String>,
    documents: Vec<ShareDoc>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ShareDoc {
    id: String,
    title: String,
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    let mut ids = b.document_ids.clone();
    ids.dedup();
    if ids.is_empty() || ids.len() > MAX_DOCS {
        return Err(bad(format!("1 bis {MAX_DOCS} Dokumente auswählen")));
    }
    if !(1..=MAX_DAYS).contains(&b.days) {
        return Err(bad(format!("Gültigkeit: 1 bis {MAX_DAYS} Tage")));
    }
    let password = b.password.as_deref().map(str::trim).filter(|p| !p.is_empty());
    if password.is_some_and(|p| p.chars().count() < MIN_PASSWORD || p.len() > 200) {
        return Err(bad(format!("Das Passwort für den Link muss mindestens {MIN_PASSWORD} Zeichen haben")));
    }
    // Alle Dokumente aus genau einem Bereich, in dem man bearbeiten darf
    let mut space: Option<String> = None;
    for id in &ids {
        let (s, _) = crate::documents::access(&state, &user, id, Role::Editor).await?;
        if space.as_ref().is_some_and(|x| *x != s) {
            return Err(bad("Die Dokumente müssen im selben Bereich liegen"));
        }
        space = Some(s);
    }
    let space = space.ok_or(ApiError::NotFound)?;
    let first: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = ?").bind(&ids[0]).fetch_one(&state.db).await?;
    let title = b.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(200).collect()).unwrap_or_else(|| {
        if ids.len() == 1 {
            first.clone()
        } else {
            format!("{first} und {} weitere", ids.len() - 1)
        }
    });
    let token = random_token(24);
    let token_enc = state.vault.encrypt_str(&token).map_err(ApiError::Internal)?;
    let password_hash = match password {
        Some(p) => Some(hash_password_async(p).await?),
        None => None,
    };
    let id = new_id();
    let expires = (chrono::Utc::now() + chrono::Duration::days(b.days)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        // Noch einmal prüfen: Rechte und Dokumente können sich inzwischen geändert haben (Passwort-Hash dauert)
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM space_members m JOIN users u ON u.id = m.user_id WHERE m.space_id = ? AND m.user_id = ? AND m.role IN ('owner', 'editor') AND u.disabled = 0)",
        )
        .bind(&space)
        .bind(&user.id)
        .fetch_one(&mut *tx)
        .await?;
        if !allowed {
            return Err(ApiError::Forbidden);
        }
        for doc in &ids {
            let here: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ? AND space_id = ?)").bind(doc).bind(&space).fetch_one(&mut *tx).await?;
            if !here {
                return Err(ApiError::NotFound);
            }
        }
        sqlx::query("INSERT INTO share_links (id, space_id, token_hash, token_enc, title, created_by, created_at, expires_at, password_hash) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(&id)
            .bind(&space)
            .bind(sha256_hex(token.as_bytes()))
            .bind(&token_enc)
            .bind(&title)
            .bind(&user.id)
            .bind(now())
            .bind(&expires)
            .bind(&password_hash)
            .execute(&mut *tx)
            .await?;
        for (n, doc) in ids.iter().enumerate() {
            sqlx::query("INSERT INTO share_link_documents (link_id, document_id, position) VALUES (?, ?, ?)").bind(&id).bind(doc).bind(n as i64).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "share.create", &id, &title).await;
    Ok(Json(json!({"id": id, "token": token, "expires_at": expires})))
}

#[derive(Deserialize)]
pub struct ListQuery {
    document: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    id: String,
    space_id: String,
    title: String,
    token_enc: String,
    created_at: String,
    created_by: Option<String>,
    expires_at: String,
    has_password: bool,
    views: i64,
    downloads: i64,
    last_access: Option<String>,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<ShareRow>>> {
    let rows: Vec<LinkRow> = sqlx::query_as(
        "SELECT l.id, l.space_id, l.title, l.token_enc, l.created_at,
                (SELECT COALESCE(NULLIF(u.display_name, ''), u.username) FROM users u WHERE u.id = l.created_by) AS created_by,
                l.expires_at, l.password_hash IS NOT NULL AS has_password, l.views, l.downloads, l.last_access
         FROM share_links l
         WHERE l.space_id IN (SELECT space_id FROM space_members WHERE user_id = ? AND role IN ('owner', 'editor'))
           AND (? IS NULL OR l.id IN (SELECT link_id FROM share_link_documents WHERE document_id = ?))
         ORDER BY l.created_at DESC LIMIT 500",
    )
    .bind(&user.id)
    .bind(&q.document)
    .bind(&q.document)
    .fetch_all(&state.db)
    .await?;
    let now = now();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let documents: Vec<ShareDoc> = sqlx::query_as(
            "SELECT d.id, d.title FROM share_link_documents x JOIN documents d ON d.id = x.document_id AND d.space_id = ? WHERE x.link_id = ? ORDER BY x.position",
        )
        .bind(&r.space_id)
        .bind(&r.id)
        .fetch_all(&state.db)
        .await?;
        out.push(ShareRow {
            token: state.vault.decrypt_str(&r.token_enc).unwrap_or_default(),
            expired: r.expires_at < now,
            id: r.id,
            space_id: r.space_id,
            title: r.title,
            created_at: r.created_at,
            created_by: r.created_by,
            expires_at: r.expires_at,
            has_password: r.has_password,
            views: r.views,
            downloads: r.downloads,
            last_access: r.last_access,
            documents,
        });
    }
    Ok(Json(out))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT space_id, title FROM share_links WHERE id = ?").bind(&id).fetch_optional(&state.db).await?;
    let (space, title) = row.ok_or(ApiError::NotFound)?;
    require_space(&state, &user, &space, Role::Editor).await?;
    sqlx::query("DELETE FROM share_links WHERE id = ?").bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "share.delete", &id, &title).await;
    Ok(Json(json!({"ok": true})))
}

/// Täglich: Links, die seit mehr als 30 Tagen abgelaufen sind, ganz entfernen.
pub async fn expire(state: &AppState) {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let _ = sqlx::query("DELETE FROM share_links WHERE expires_at < ?").bind(cutoff).execute(&state.db).await;
}

// ---------- Öffentliche Seite ----------

#[derive(sqlx::FromRow)]
struct Public {
    id: String,
    space_id: String,
    title: String,
    expires_at: String,
    password_hash: Option<String>,
}

async fn find(state: &AppState, token: &str) -> Result<Public, Response> {
    if token.len() > 64 {
        return Err(page(StatusCode::NOT_FOUND, "Link nicht gefunden", "<p>Diesen Link gibt es nicht (mehr). Bitte frag beim Absender nach einem neuen.</p>"));
    }
    let row: Option<Public> = sqlx::query_as("SELECT id, space_id, title, expires_at, password_hash FROM share_links WHERE token_hash = ?")
        .bind(sha256_hex(token.as_bytes()))
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    let Some(row) = row else {
        return Err(page(StatusCode::NOT_FOUND, "Link nicht gefunden", "<p>Diesen Link gibt es nicht (mehr). Bitte frag beim Absender nach einem neuen.</p>"));
    };
    if row.expires_at < now() {
        return Err(page(StatusCode::GONE, "Link abgelaufen", "<p>Dieser Link ist abgelaufen. Bitte frag beim Absender nach einem neuen.</p>"));
    }
    Ok(row)
}

/// Wert des Freischalt-Cookies: nur mit dem gespeicherten Passwort-Hash zu bilden.
fn unlock_value(token: &str, password_hash: &str) -> String {
    sha256_hex(format!("nv-share|{token}|{password_hash}").as_bytes())
}

fn cookie_name(link_id: &str) -> String {
    format!("nv_share_{}", link_id.replace('-', ""))
}

fn unlocked(headers: &HeaderMap, link: &Public, token: &str) -> bool {
    let Some(hash) = &link.password_hash else { return true };
    let want = format!("{}={}", cookie_name(&link.id), unlock_value(token, hash));
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).any(|c| c.trim() == want)
}

pub async fn public_page(State(state): State<AppState>, Path(token): Path<String>, headers: HeaderMap) -> Response {
    let link = match find(&state, &token).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    if !unlocked(&headers, &link, &token) {
        return password_page("");
    }
    let docs: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT d.id, d.title, d.original_name, d.size FROM share_link_documents x JOIN documents d ON d.id = x.document_id AND d.space_id = ?
         WHERE x.link_id = ? ORDER BY x.position",
    )
    .bind(&link.space_id)
    .bind(&link.id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let _ = sqlx::query("UPDATE share_links SET views = views + 1, last_access = ? WHERE id = ?").bind(now()).bind(&link.id).execute(&state.db).await;
    let until = chrono::DateTime::parse_from_rfc3339(&link.expires_at).map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y, %H:%M Uhr").to_string()).unwrap_or_default();
    let mut body = format!("<p class=\"muted\">Gültig bis {}</p>", esc(&until));
    if docs.is_empty() {
        body.push_str("<p>Die Dokumente dieses Links sind nicht mehr verfügbar.</p>");
    } else {
        body.push_str("<ul>");
        for (id, title, name, size) in &docs {
            let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(|e| e.to_uppercase()).unwrap_or_default();
            body.push_str(&format!(
                "<li><div><strong>{}</strong><span class=\"muted\">{} · {}</span></div><span class=\"actions\"><a href=\"/s/{t}/d/{id}\" target=\"_blank\" rel=\"noopener\">Ansehen</a><a class=\"btn\" href=\"/s/{t}/d/{id}?download=1\">Herunterladen</a></span></li>",
                esc(title),
                esc(&ext),
                fmt_size(*size),
                t = esc(&token),
                id = esc(id)
            ));
        }
        body.push_str("</ul>");
    }
    page(StatusCode::OK, &link.title, &body)
}

#[derive(Deserialize)]
pub struct UnlockForm {
    password: String,
}

/// Versuch belegen: je Absender, je Link (unter Beschuss langsam statt gesperrt, siehe throttle.rs)
/// und je Tag. Wer den Link schon geöffnet hat, braucht das Passwort nicht mehr (Cookie) und ist
/// davon nicht betroffen. Liefert auch die Zahl der Fehlversuche von heute.
async fn reserve_unlock(state: &AppState, link: &Public, ip: &str) -> ApiResult<(Ticket, i64)> {
    let mut nets = throttle::share_nets(ip);
    // Je /48: Ein einzelner IPv6-Anschluss hat viele /64 und könnte sonst die Tagesgrenze allein aufbrauchen
    nets.push(("sharelinkday", format!("{}|{}", link.id, throttle::wide(ip))));
    let ticket = state.login_attempts.enter(nets, ("link", link.id.clone()), ip, Instant::now())?;
    let today = now()[..10].to_string();
    let n: Option<i64> = sqlx::query_scalar(
        "UPDATE share_links SET fail_count = CASE WHEN fail_day = ?1 THEN fail_count + 1 ELSE 1 END, fail_day = ?1
         WHERE id = ?2 AND (fail_day <> ?1 OR fail_count < ?3) RETURNING fail_count",
    )
    .bind(today)
    .bind(&link.id)
    .bind(FAILS_PER_DAY)
    .fetch_optional(&state.db)
    .await?;
    match n {
        Some(n) => Ok((ticket, n)),
        None => {
            state.login_attempts.all_ok(ticket);
            Err(ApiError::TooManyRequests)
        }
    }
}

/// Belegten Versuch in der Tageszählung des Links zurückgeben.
async fn forgive(state: &AppState, link: &str) {
    let _ = sqlx::query("UPDATE share_links SET fail_count = MAX(fail_count - 1, 0) WHERE id = ?").bind(link).execute(&state.db).await;
}

pub async fn public_unlock(State(state): State<AppState>, Path(token): Path<String>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Form(f): Form<UnlockForm>) -> Response {
    let link = match find(&state, &token).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    let Some(hash) = link.password_hash.clone() else { return redirect(&token) };
    let ip = client_ip(&state, &addr, &headers);
    let Ok((ticket, today)) = reserve_unlock(&state, &link, &ip).await else {
        return password_page("Zu viele Versuche. Bitte in ein paar Minuten nochmal probieren.");
    };
    let ok = if f.password.len() > 200 { Ok(false) } else { verify_password_async(&f.password, &hash, false).await };
    match ok {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!("Falsches Passwort für Teilen-Link {} von {ip}", link.id);
            if today == FAILS_NOTICE {
                crate::audit::log(&state.db, None, Some(&link.space_id), "share.guessing", &link.id, &link.title).await;
            }
            return password_page("Das Passwort stimmt nicht.");
        }
        Err(_) => {
            // Nichts geprüft – zählt nicht als Fehlversuch
            state.login_attempts.all_ok(ticket);
            forgive(&state, &link.id).await;
            return password_page("Gerade ist viel los. Bitte gleich nochmal probieren.");
        }
    }
    state.login_attempts.all_ok(ticket);
    forgive(&state, &link.id).await;
    let max_age = chrono::DateTime::parse_from_rfc3339(&link.expires_at).map(|d| (d.timestamp() - chrono::Utc::now().timestamp()).max(0)).unwrap_or(0);
    let mut res = redirect(&token);
    let cookie = format!(
        "{}={}; Path=/s/{}; Max-Age={max_age}; HttpOnly; SameSite=Strict{}",
        cookie_name(&link.id),
        unlock_value(&token, &hash),
        token,
        if state.cfg.secure_cookie { "; Secure" } else { "" }
    );
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

#[derive(Deserialize)]
pub struct DownloadQuery {
    download: Option<String>,
}

/// Platz im Speicher für eine Datei (je angefangenes MB). Er bleibt belegt, bis die Antwort ganz
/// abgeholt ist; wer trödelt, dem trennt serve.rs die Verbindung. Je Link gibt es eine eigene Grenze,
/// damit er die anderen nicht aussperrt; zwei Abrufe gleichzeitig gehen aber auch bei großen Dateien.
async fn memory_slot(link: &str, size: i64) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
    static ALL: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(if crate::features::machine().0 < 2000 { PUBLIC_MB_SMALL } else { PUBLIC_MB } as usize)));
    static LINKS: LazyLock<Mutex<HashMap<String, Arc<Semaphore>>>> = LazyLock::new(Default::default);
    let mb = u32::try_from(size >> 20).unwrap_or(u32::MAX).saturating_add(1);
    let own = {
        let mut m = LINKS.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|_, s| Arc::strong_count(s) > 1);
        m.entry(link.to_string()).or_insert_with(|| Arc::new(Semaphore::new(LINK_MB as usize))).clone()
    };
    let both = async { Some((own.acquire_many_owned(mb.min(LINK_MB / 2)).await.ok()?, ALL.clone().acquire_many_owned(mb.min(PUBLIC_MB_SMALL / 2)).await.ok()?)) };
    tokio::time::timeout(Duration::from_secs(20), both).await.ok().flatten()
}

/// Antwort-Inhalt, der `hold` festhält, bis er ganz verschickt oder die Verbindung weg ist.
fn body_holding<T: Send + 'static>(data: Vec<u8>, hold: T) -> Body {
    // In Stücken: So wandert nicht die ganze Datei auf einmal in den Sendepuffer
    let data = bytes::Bytes::from(data);
    crate::gate::stream_body(futures_util::stream::unfold((data, hold), |(mut rest, hold)| async move {
        if rest.is_empty() {
            return None;
        }
        let part = rest.split_to(rest.len().min(256 * 1024));
        Some((Ok::<_, std::io::Error>(part), (rest, hold)))
    }))
}

/// Abruf ins Protokoll, aber nur die ersten je Tag: Sonst könnte ein Empfänger mit vielen Abrufen
/// alles andere aus der Ansicht des Besitzers verdrängen.
async fn log_download(state: &AppState, link: &Public, doc: &str) -> ApiResult<()> {
    const COUNT: &str = "SET log_count = CASE WHEN log_day = ?1 THEN log_count + 1 ELSE 1 END, log_day = ?1 WHERE (log_day <> ?1 OR log_count < ?2)";
    let today = now()[..10].to_string();
    let n = sqlx::query(&format!("UPDATE share_link_documents {COUNT} AND link_id = ?3 AND document_id = ?4")).bind(&today).bind(LOGS_PER_DOC).bind(&link.id).bind(doc).execute(&state.db).await?.rows_affected();
    if n == 1 && sqlx::query(&format!("UPDATE share_links {COUNT} AND id = ?3")).bind(&today).bind(LOGS_PER_LINK).bind(&link.id).execute(&state.db).await?.rows_affected() == 1 {
        crate::audit::log(&state.db, None, Some(&link.space_id), "share.download", doc, &link.title).await;
    }
    Ok(())
}

pub async fn public_file(State(state): State<AppState>, method: Method, Path((token, doc)): Path<(String, String)>, Query(q): Query<DownloadQuery>, headers: HeaderMap) -> Response {
    let link = match find(&state, &token).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    if !unlocked(&headers, &link, &token) {
        return redirect(&token);
    }
    let row: Option<(String, String, i64)> = sqlx::query_as(
        "SELECT d.original_name, d.mime, d.size FROM share_link_documents x JOIN documents d ON d.id = x.document_id AND d.space_id = ?
         WHERE x.link_id = ? AND x.document_id = ?",
    )
    .bind(&link.space_id)
    .bind(&link.id)
    .bind(&doc)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let Some((name, mime, size)) = row else {
        return page(StatusCode::NOT_FOUND, "Nicht gefunden", "<p>Dieses Dokument ist nicht mehr verfügbar.</p>");
    };
    let (body, len) = if method == Method::HEAD {
        // Nur die Kopfzeilen gefragt: nichts lesen, nicht als Abruf zählen
        (Body::empty(), size as usize)
    } else {
        let Some(hold) = memory_slot(&link.id, size).await else {
            return page(StatusCode::SERVICE_UNAVAILABLE, "Gerade viel los", "<p>Es werden gerade viele Dokumente abgerufen. Bitte versuche es gleich noch einmal.</p>");
        };
        let Ok(data) = storage::read(&state, &doc, Variant::Original).await else {
            return page(StatusCode::INTERNAL_SERVER_ERROR, "Fehler", "<p>Die Datei konnte nicht gelesen werden.</p>");
        };
        let _ = sqlx::query("UPDATE share_links SET downloads = downloads + 1, last_access = ? WHERE id = ?").bind(now()).bind(&link.id).execute(&state.db).await;
        if let Err(e) = log_download(&state, &link, &doc).await {
            tracing::warn!("Abruf nicht protokolliert: {e}");
        }
        let len = data.len();
        (body_holding(data, hold), len)
    };
    let download = matches!(q.download.as_deref(), Some("1")) || !crate::documents::safe_inline(&mime);
    let mut res = Response::new(body);
    let h = res.headers_mut();
    let sent_type = if crate::documents::safe_inline(&mime) { mime.as_str() } else { "application/octet-stream" };
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(sent_type).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&crate::documents::disposition(if download { "attachment" } else { "inline" }, &name)).unwrap_or(HeaderValue::from_static("attachment")),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(if mime == "application/pdf" { "default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; object-src 'self'" } else { "sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'" }),
    );
    res
}

fn redirect(token: &str) -> Response {
    let mut res = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(&format!("/s/{token}")) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// Ohne Titel: Der verrät oft schon, worum es geht („Kündigung …“, „Befund …“).
fn password_page(error: &str) -> Response {
    let err = if error.is_empty() { String::new() } else { format!("<p class=\"err\">{}</p>", esc(error)) };
    page(
        StatusCode::OK,
        "Geschützter Link",
        &format!(
            "<p>Dieser Link ist mit einem Passwort geschützt.</p>{err}<form method=\"post\"><input type=\"password\" name=\"password\" placeholder=\"Passwort\" autocomplete=\"off\" required autofocus><button class=\"btn\" type=\"submit\">Öffnen</button></form>"
        ),
    )
}

fn fmt_size(bytes: i64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0).replace('.', ",")
    } else {
        format!("{} KB", (b / 1024.0).ceil() as i64)
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="de"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="robots" content="noindex,nofollow"><title>{t} – NexoraVault</title>
<style>
:root{{color-scheme:light dark;--bg:#f6f7f9;--card:#fff;--fg:#14161a;--muted:#6b7280;--line:#e5e7eb;--accent:#4f46e5}}
@media (prefers-color-scheme:dark){{:root{{--bg:#0f1115;--card:#171a21;--fg:#e8eaed;--muted:#9aa0aa;--line:#262a33;--accent:#818cf8}}}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:var(--fg);font:16px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}}
main{{max-width:640px;margin:0 auto;padding:40px 16px}}.card{{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:24px}}
h1{{font-size:22px;margin:0 0 4px;word-break:break-word}}.muted{{color:var(--muted);font-size:14px}}ul{{list-style:none;padding:0;margin:16px 0 0}}
li{{display:flex;flex-wrap:wrap;gap:12px;align-items:center;justify-content:space-between;padding:12px 0;border-top:1px solid var(--line)}}li div{{min-width:0;display:flex;flex-direction:column}}
li strong{{word-break:break-word}}.actions{{display:flex;gap:12px;align-items:center}}a{{color:var(--accent)}}
.btn{{display:inline-block;background:var(--accent);color:#fff;border:0;border-radius:9px;padding:10px 16px;font:inherit;font-weight:600;text-decoration:none;cursor:pointer;min-height:44px}}
input{{width:100%;padding:11px 12px;margin:12px 0;border:1px solid var(--line);border-radius:9px;background:transparent;color:inherit;font:inherit}}.err{{color:#dc2626}}
footer{{margin-top:20px;text-align:center;font-size:13px;color:var(--muted)}}footer a{{color:inherit}}
</style></head><body><main><div class="card"><h1>{t}</h1>{body}</div>
<footer>Geteilt mit <a href="https://github.com/NexoraHost/nexoravault" rel="noopener">NexoraVault</a></footer></main></body></html>"#,
        t = esc(title),
    );
    let mut res = (status, html).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    res
}

#[cfg(test)]
mod tests {
    use super::{is_local_host as l, memory_slot, Duration};

    #[tokio::test]
    async fn zwei_grosse_abrufe_je_link() {
        let get = || tokio::time::timeout(Duration::from_millis(300), memory_slot("grosse-datei", 100 << 20));
        let first = get().await.unwrap();
        let second = get().await.expect("der zweite Empfänger muss nicht warten");
        assert!(first.is_some() && second.is_some());
        assert!(get().await.is_err());
        drop(first);
        assert!(get().await.unwrap().is_some());
    }

    #[test]
    fn heimnetz_adressen() {
        assert!(l("192.168.178.20:8090"));
        assert!(l("10.0.0.5"));
        assert!(l("nas.fritz.box"));
        assert!(l("nas"));
        assert!(l("nas.local:8090"));
        assert!(!l("vault.example.com"));
        assert!(!l("localhost:8090"));
        assert!(!l("8.8.8.8"));
    }
}
