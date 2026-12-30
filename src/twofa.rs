//! Zwei-Faktor-Anmeldung mit einer Authenticator-App (TOTP nach RFC 6238, 6 Ziffern, 30 Sekunden).
//!
//! Das Geheimnis liegt verschlüsselt in der Datenbank. Jeder Code gilt nur einmal. Für den Verlust
//! des Handys gibt es zehn Notfallcodes (nur als Hash gespeichert, jeder einmal nutzbar).

use crate::{
    auth::{session_cookie, verify_password_async, CurrentUser},
    crypto::sha256_hex,
    error::{bad, ApiResult},
    state::AppState,
    throttle::{self, release_attempt, reserve_attempt, Key},
};
use axum::{extract::State, http::HeaderMap, Json};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};

const STEP: i64 = 30;
const RECOVERY_CODES: usize = 10;

fn base32(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0);
    for b in data {
        buf = (buf << 8) | *b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(A[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(A[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn code_at(secret: &[u8], step: i64) -> String {
    let mut m = <Hmac<sha1::Sha1> as Mac>::new_from_slice(secret).expect("HMAC-Schlüssel");
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]) % 1_000_000;
    format!("{n:06}")
}

/// Zeitschritt, zu dem der Code passt (der aktuelle, der davor oder danach – Uhren gehen ungenau).
fn matching_step(secret: &[u8], code: &str, now: i64) -> Option<i64> {
    let mut found = None;
    for step in (now / STEP - 1)..=(now / STEP + 1) {
        if bool::from(subtle::ConstantTimeEq::ct_eq(code_at(secret, step).as_bytes(), code.as_bytes())) {
            found = Some(step);
        }
    }
    found
}

fn clean(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect::<String>().to_uppercase()
}

async fn secret(state: &AppState, user: &str) -> ApiResult<Option<Vec<u8>>> {
    let enc: String = sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?;
    if enc.is_empty() {
        return Ok(None);
    }
    Ok(Some(hex::decode(state.vault.decrypt_str(&enc)?).map_err(anyhow::Error::from)?))
}

pub async fn enabled(state: &AppState, user: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?)
}

/// Code aus der App oder Notfallcode prüfen und verbrauchen (jeder gilt nur einmal).
pub async fn check(state: &AppState, user: &str, code: &str) -> ApiResult<bool> {
    let code = clean(code);
    if code.len() == 6 {
        let Some(secret) = secret(state, user).await? else { return Ok(false) };
        let Some(step) = matching_step(&secret, &code, chrono::Utc::now().timestamp()) else { return Ok(false) };
        // Nur weiter, wenn dieser Zeitschritt noch nicht benutzt wurde (in einem Schritt)
        let n = sqlx::query("UPDATE users SET totp_step = ? WHERE id = ? AND totp_step < ?").bind(step).bind(user).bind(step).execute(&state.db).await?.rows_affected();
        return Ok(n == 1);
    }
    let hash = sha256_hex(code.as_bytes());
    let old: String = sqlx::query_scalar("SELECT totp_recovery FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?;
    let mut list: Vec<String> = serde_json::from_str(&old).unwrap_or_default();
    let before = list.len();
    list.retain(|h| *h != hash);
    if list.len() == before {
        return Ok(false);
    }
    let new = serde_json::to_string(&list).map_err(anyhow::Error::from)?;
    let n = sqlx::query("UPDATE users SET totp_recovery = ? WHERE id = ? AND totp_recovery = ?").bind(new).bind(user).bind(&old).execute(&state.db).await?.rows_affected();
    if n == 1 {
        crate::audit::log(&state.db, Some(user), None, "user.2fa_recovery", user, &format!("noch {} Notfallcodes", list.len())).await;
    }
    Ok(n == 1)
}

/// Ganz abschalten (Admin oder Kommandozeile, wenn das Handy weg ist)
pub async fn clear(db: impl sqlx::SqliteExecutor<'_>, user: &str) -> ApiResult<()> {
    sqlx::query("UPDATE users SET totp_enabled = 0, totp_secret = '', totp_step = 0, totp_recovery = '[]' WHERE id = ?").bind(user).execute(db).await?;
    Ok(())
}

/// Ergebnis des zweiten Schritts der Anmeldung
pub enum Second {
    Right,
    Wrong,
    /// Zu viele falsche Codes – dieser wurde nicht geprüft
    Locked,
}

/// Zweiter Schritt der Anmeldung. Das Passwort hat gestimmt, also kann hier auch jemand sein, der es
/// gestohlen hat: Der soll weder Codes erraten noch den Besitzer aussperren können. Deshalb zählen
/// bekannte Geräte getrennt, und Notfallcodes (60 Bit, nicht zu erraten) nur je Anschluss.
pub async fn login_check(state: &AppState, user: &str, known: Option<&str>, ip: &str, code: &str) -> ApiResult<Second> {
    let keys: Vec<Key> = if clean(code).len() != 6 {
        vec![("recovery", format!("{user}|{}", throttle::net(ip)))]
    } else if let Some(k) = known {
        vec![("totpknown", k.to_string())]
    } else {
        vec![("totpday", user.to_string()), ("totp", user.to_string())]
    };
    if !state.login_attempts.take_all(&keys, std::time::Instant::now()) {
        if known.is_none() {
            notify_owner(state, user).await;
        }
        return Ok(Second::Locked);
    }
    if !check(state, user, code).await? {
        return Ok(Second::Wrong);
    }
    state.login_attempts.release(&keys);
    Ok(Second::Right)
}

/// Richtiges Passwort, aber laufend falsche Codes: dem Besitzer Bescheid geben (höchstens einmal am Tag).
async fn notify_owner(state: &AppState, user: &str) {
    if reserve_attempt(state, "notice", user).is_err() {
        return;
    }
    crate::audit::log(&state.db, Some(user), None, "user.2fa_guessing", user, "").await;
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await.unwrap_or_default();
    if email.is_empty() || !crate::mail::configured(state).await {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let text = "Jemand hat sich mit deinem richtigen Passwort angemeldet, aber mehrmals einen falschen Code eingegeben.\n\nWarst du das nicht, kennt jemand dein Passwort: Ändere es bitte unter Einstellungen → Mein Konto. Ohne den Code kommt niemand hinein.";
        if let Err(e) = crate::mail::send(&state, &email, "Fremder Anmeldeversuch in NexoraVault", text.to_string()).await {
            tracing::warn!("Hinweis auf falsche Zwei-Faktor-Codes nicht verschickt: {e}");
        }
    });
}

async fn require_password(state: &AppState, user: &CurrentUser, password: &str) -> ApiResult<()> {
    reserve_attempt(state, "pw", &user.id)?;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if !verify_password_async(password, &hash, true).await? {
        tracing::warn!("Falsches Passwort bei einer Bestätigung von {:?}", user.username);
        return Err(bad("Das Passwort stimmt nicht"));
    }
    release_attempt(state, "pw", &user.id);
    Ok(())
}

/// Code eines Angemeldeten prüfen (eigener Zähler, getrennt von der Anmeldung)
async fn require_code(state: &AppState, user: &CurrentUser, code: &str, wrong: &str) -> ApiResult<()> {
    reserve_attempt(state, "2fasession", &user.id)?;
    if !check(state, &user.id, code).await? {
        return Err(bad(wrong));
    }
    release_attempt(state, "2fasession", &user.id);
    Ok(())
}

/// Vor heiklen Schritten noch einmal nachweisen, wer man ist: Passwort und – wenn eingeschaltet –
/// Code. Eine offene oder gestohlene Sitzung allein reicht dann nicht.
pub async fn confirm(state: &AppState, user: &CurrentUser, password: &str, code: &str) -> ApiResult<()> {
    if password.is_empty() {
        return Err(bad("Bitte bestätige das mit deinem eigenen Passwort"));
    }
    let on = enabled(state, &user.id).await?;
    if on && clean(code).is_empty() {
        return Err(bad("Bitte gib auch den aktuellen Code aus deiner Authenticator-App ein"));
    }
    require_password(state, user, password).await?;
    if on {
        require_code(state, user, code, "Der Code stimmt nicht oder wurde schon benutzt. Warte auf den nächsten Code.").await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct StartBody {
    password: String,
}

/// Einrichtung beginnen: neues Geheimnis mit QR-Code. Gilt erst nach [`enable`].
pub async fn start(State(state): State<AppState>, user: CurrentUser, Json(b): Json<StartBody>) -> ApiResult<Json<Value>> {
    require_password(&state, &user, &b.password).await?;
    if enabled(&state, &user.id).await? {
        return Err(bad("Die Zwei-Faktor-Anmeldung ist schon eingeschaltet"));
    }
    let mut raw = [0u8; 20];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    sqlx::query("UPDATE users SET totp_secret = ?, totp_step = 0 WHERE id = ? AND totp_enabled = 0").bind(state.vault.encrypt_str(&hex::encode(raw))?).bind(&user.id).execute(&state.db).await?;
    let text = base32(&raw);
    // Benutzernamen bestehen nur aus Buchstaben, Ziffern und . _ - (auth::validate_username)
    let uri = format!("otpauth://totp/NexoraVault:{}?secret={text}&issuer=NexoraVault", user.username);
    let svg = qrcode::QrCode::with_error_correction_level(uri.as_bytes(), qrcode::EcLevel::M)
        .map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build())
        .map_err(|_| bad("QR-Code ließ sich nicht erzeugen"))?;
    Ok(Json(json!({"secret": text, "svg": svg, "uri": uri})))
}

#[derive(Deserialize)]
pub struct EnableBody {
    code: String,
}

/// Mit dem ersten Code aus der App einschalten. Liefert die Notfallcodes – nur dieses eine Mal.
pub async fn enable(State(state): State<AppState>, user: CurrentUser, headers: HeaderMap, Json(b): Json<EnableBody>) -> ApiResult<Json<Value>> {
    if enabled(&state, &user.id).await? {
        return Err(bad("Die Zwei-Faktor-Anmeldung ist schon eingeschaltet"));
    }
    let wrong = "Der Code stimmt nicht. Prüfe, ob die Uhrzeit am Handy automatisch gestellt wird, und nimm den aktuellen Code.";
    if clean(&b.code).len() != 6 {
        return Err(bad(wrong));
    }
    require_code(&state, &user, &b.code, wrong).await?;
    const A: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let codes: Vec<String> = (0..RECOVERY_CODES)
        .map(|_| {
            let mut r = [0u8; 12];
            rand::rngs::OsRng.fill_bytes(&mut r);
            let c: String = r.iter().map(|x| A[(*x % 32) as usize] as char).collect();
            format!("{}-{}-{}", &c[..4], &c[4..8], &c[8..])
        })
        .collect();
    let hashes: Vec<String> = codes.iter().map(|c| sha256_hex(clean(c).as_bytes())).collect();
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE users SET totp_enabled = 1, totp_recovery = ? WHERE id = ?").bind(serde_json::to_string(&hashes).map_err(anyhow::Error::from)?).bind(&user.id).execute(&mut *tx).await?;
    // Ältere Anmeldungen kamen noch ohne zweiten Faktor zustande
    let current = session_cookie(&headers).map(|t| sha256_hex(t.as_bytes())).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id <> ?").bind(&user.id).bind(current).execute(&mut *tx).await?;
    tx.commit().await?;
    crate::audit::log(&state.db, Some(&user.id), None, "user.2fa_on", &user.id, "").await;
    Ok(Json(json!({"recovery_codes": codes})))
}

#[derive(Deserialize)]
pub struct DisableBody {
    password: String,
    code: String,
}

pub async fn disable(State(state): State<AppState>, user: CurrentUser, Json(b): Json<DisableBody>) -> ApiResult<Json<Value>> {
    require_password(&state, &user, &b.password).await?;
    require_code(&state, &user, &b.code, "Der Code stimmt nicht oder wurde schon benutzt. Warte auf den nächsten Code.").await?;
    clear(&state.db, &user.id).await?;
    crate::audit::log(&state.db, Some(&user.id), None, "user.2fa_off", &user.id, "").await;
    Ok(Json(json!({"ok": true})))
}

/// Aktueller Code (nur für Tests)
#[cfg(test)]
pub async fn current_code(state: &AppState, user: &str, offset: i64) -> String {
    code_at(&secret(state, user).await.unwrap().unwrap(), chrono::Utc::now().timestamp() / STEP + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238() {
        // Testwerte aus RFC 6238 (SHA-1), letzte 6 Stellen
        let s = b"12345678901234567890";
        assert_eq!(code_at(s, 59 / 30), "287082");
        assert_eq!(code_at(s, 1111111109 / 30), "081804");
        assert_eq!(code_at(s, 20000000000 / 30), "353130");
        assert_eq!(base32(s), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(matching_step(s, "287082", 59 + 30), Some(1));
        assert_eq!(matching_step(s, "287082", 59 + 90), None);
    }
}
