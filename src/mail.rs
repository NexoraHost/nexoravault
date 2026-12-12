//! E-Mail-Versand (SMTP) und tägliche Erinnerungen an Fristen.

use crate::{
    auth::AdminUser,
    contracts::{load_for_user as contracts_for, today},
    deadlines::{contract_events, deadline_events, load_for_user as deadlines_for},
    error::{bad, ApiResult},
    state::{now, AppState},
};
use axum::{extract::State, Json};
use lettre::{
    message::{header::ContentType, Mailbox},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    /// starttls | tls | none
    pub security: String,
    pub username: String,
    /// verschlüsselt gespeichert
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    pub from: String,
}

/// Ist ein Mailserver eingerichtet?
pub async fn configured(state: &AppState) -> bool {
    load(state).await.is_some()
}

async fn load(state: &AppState) -> Option<Smtp> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'smtp'").fetch_optional(&state.db).await.ok()?;
    let mut s: Smtp = serde_json::from_str(&raw?).ok()?;
    if !s.password.is_empty() {
        s.password = state.vault.decrypt_str(&s.password).ok()?;
    }
    (!s.host.is_empty()).then_some(s)
}

pub async fn send(state: &AppState, to: &str, subject: &str, body: String) -> anyhow::Result<()> {
    let smtp = load(state).await.ok_or_else(|| anyhow::anyhow!("Kein Mailserver eingerichtet"))?;
    let from: Mailbox = smtp.from.parse().map_err(|_| anyhow::anyhow!("Absenderadresse ungültig"))?;
    let msg = Message::builder().from(from).to(to.parse().map_err(|_| anyhow::anyhow!("Empfängeradresse ungültig"))?).subject(subject).header(ContentType::TEXT_PLAIN).body(body)?;
    deliver(smtp, msg).await
}

/// E-Mail mit einer Datei im Anhang (Dokument senden).
pub async fn send_with_attachment(state: &AppState, to: &str, subject: &str, body: String, file: &str, mime: &str, data: Vec<u8>) -> anyhow::Result<()> {
    use lettre::message::{Attachment, MultiPart, SinglePart};
    let smtp = load(state).await.ok_or_else(|| anyhow::anyhow!("Kein Mailserver eingerichtet (Einstellungen → E-Mail-Versand)"))?;
    let from: Mailbox = smtp.from.parse().map_err(|_| anyhow::anyhow!("Absenderadresse ungültig"))?;
    let ct = ContentType::parse(mime).unwrap_or_else(|_| ContentType::parse("application/octet-stream").expect("gültiger Typ"));
    let msg = Message::builder()
        .from(from)
        .to(to.parse().map_err(|_| anyhow::anyhow!("Empfängeradresse ungültig"))?)
        .subject(subject)
        .multipart(MultiPart::mixed().singlepart(SinglePart::plain(body)).singlepart(Attachment::new(file.to_string()).body(data, ct)))?;
    deliver(smtp, msg).await
}

/// Absenderadresse des Mailservers (nur die Adresse, ohne Namen) – Organisator der Kalender-Einladungen.
pub async fn sender_address(state: &AppState) -> Option<String> {
    let smtp = load(state).await?;
    smtp.from.parse::<Mailbox>().ok().map(|m| m.email.to_string())
}

/// Kalender-Einladung (iMIP): Text für Menschen, `text/calendar` für Kalender-Apps und dieselbe
/// Datei als Anhang – so tragen Gmail, Outlook, Apple Mail & Co. den Termin ein.
pub async fn send_invite(state: &AppState, to: &str, subject: &str, body: String, ics: String, method: &str) -> anyhow::Result<()> {
    use lettre::message::{Attachment, MultiPart, SinglePart};
    let smtp = load(state).await.ok_or_else(|| anyhow::anyhow!("Kein Mailserver eingerichtet"))?;
    let from: Mailbox = smtp.from.parse().map_err(|_| anyhow::anyhow!("Absenderadresse ungültig"))?;
    let cal = ContentType::parse(&format!("text/calendar; charset=utf-8; method={method}")).map_err(|e| anyhow::anyhow!("{e}"))?;
    let file = ContentType::parse("application/ics").map_err(|e| anyhow::anyhow!("{e}"))?;
    let msg = Message::builder()
        .from(from)
        .to(to.parse().map_err(|_| anyhow::anyhow!("Empfängeradresse ungültig"))?)
        .subject(subject)
        .multipart(
            MultiPart::mixed()
                .multipart(MultiPart::alternative().singlepart(SinglePart::plain(body)).singlepart(SinglePart::builder().header(cal).body(ics.clone())))
                .singlepart(Attachment::new("termin.ics".into()).body(ics, file)),
        )?;
    deliver(smtp, msg).await
}

/// Warum eine E-Mail nicht rausging – in einfachen Worten (Ursache steht im Protokoll)
pub fn smtp_plain(e: &anyhow::Error) -> String {
    tracing::warn!("E-Mail-Versand: {e:#}");
    if let Some(s) = e.chain().find_map(|c| c.downcast_ref::<lettre::transport::smtp::Error>()) {
        let code = s.status().map(|c| c.to_string()).unwrap_or_default();
        if code.starts_with("535") || code.starts_with("534") || code.starts_with("530") {
            return "Der Mailserver lehnt Benutzer oder Passwort ab. Prüfe die Angaben unter Einstellungen → E-Mail-Versand.".into();
        }
        if code.starts_with("55") {
            return "Der Mailserver hat die E-Mail abgelehnt – meist passt die Absenderadresse nicht zum Konto oder die Empfängeradresse gibt es nicht.".into();
        }
        if s.is_timeout() {
            return "Der Mailserver antwortet nicht. Prüfe Server und Port unter Einstellungen → E-Mail-Versand.".into();
        }
        if s.is_tls() || s.is_response() || s.is_client() {
            return "Keine Verbindung zum Mailserver. Meist passen Port und Verschlüsselung nicht zusammen (465 mit SSL/TLS oder 587 mit STARTTLS).".into();
        }
        if s.is_transient() {
            return "Der Mailserver ist gerade überlastet. Versuche es später noch einmal.".into();
        }
        return "Der Mailserver ist nicht erreichbar. Prüfe Server und Port unter Einstellungen → E-Mail-Versand.".into();
    }
    let msg = e.to_string();
    if msg.contains("Mailserver") || msg.contains("adresse") {
        msg
    } else {
        "Die E-Mail konnte nicht verschickt werden. Prüfe die Einstellungen unter Einstellungen → E-Mail-Versand.".into()
    }
}

async fn deliver(smtp: Smtp, msg: Message) -> anyhow::Result<()> {
    let builder = match smtp.security.as_str() {
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&smtp.host)?,
        "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp.host),
        _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp.host)?,
    };
    let mut builder = builder.port(smtp.port).timeout(Some(Duration::from_secs(20)));
    if !smtp.username.is_empty() {
        builder = builder.credentials(Credentials::new(smtp.username.clone(), smtp.password.clone()));
    }
    builder.build().send(msg).await?;
    Ok(())
}

pub async fn get_settings(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'smtp'").fetch_optional(&state.db).await?;
    let s: Smtp = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Smtp { port: 587, security: "starttls".into(), ..Default::default() });
    Ok(Json(json!({"host": s.host, "port": s.port, "security": s.security, "username": s.username, "from": s.from, "has_password": !s.password.is_empty()})))
}

#[derive(Deserialize)]
pub struct SmtpBody {
    host: String,
    port: u16,
    security: String,
    username: String,
    /// leer = unverändert lassen
    password: Option<String>,
    from: String,
}

pub async fn put_settings(State(state): State<AppState>, _a: AdminUser, Json(b): Json<SmtpBody>) -> ApiResult<Json<Value>> {
    if !["starttls", "tls", "none"].contains(&b.security.as_str()) {
        return Err(bad("Unbekannte Verschlüsselung"));
    }
    if !b.host.is_empty() && b.from.parse::<Mailbox>().is_err() {
        return Err(bad("Absenderadresse ungültig, z. B. NexoraVault <fristen@example.com>"));
    }
    let old: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'smtp'").fetch_optional(&state.db).await?;
    let old_pw = old.and_then(|r| serde_json::from_str::<Smtp>(&r).ok()).map(|s| s.password).unwrap_or_default();
    let password = match b.password.filter(|p| !p.is_empty()) {
        Some(p) => state.vault.encrypt_str(&p)?,
        None => old_pw,
    };
    let s = Smtp { host: b.host.trim().into(), port: b.port, security: b.security, username: b.username.trim().into(), password, from: b.from.trim().into() };
    sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(serde_json::to_string(&s).map_err(anyhow::Error::from)?)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn test(State(state): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<Value>> {
    if admin.email.is_empty() {
        return Err(bad("Trage zuerst unter „Mein Konto“ deine E-Mail-Adresse ein"));
    }
    send(&state, &admin.email, "NexoraVault: Test-E-Mail", "Der Mailversand funktioniert. Ab jetzt bekommst du Erinnerungen an Fristen.".into())
        .await
        .map_err(|e| bad(format!("Test-E-Mail nicht verschickt: {}", smtp_plain(&e))))?;
    Ok(Json(json!({"ok": true, "to": admin.email})))
}

/// Läuft stündlich: verschickt pro Nutzer eine Sammel-Mail mit allen Fristen, deren
/// Erinnerungszeitraum begonnen hat und an die noch nicht erinnert wurde.
pub async fn reminder_loop(state: AppState) {
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        if let Err(e) = send_reminders(&state).await {
            tracing::warn!("Erinnerungen: {e:#}");
        }
        if let Err(e) = send_digests(&state).await {
            tracing::warn!("Wochenüberblick: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

async fn send_reminders(state: &AppState) -> anyhow::Result<()> {
    if load(state).await.is_none() {
        return Ok(());
    }
    let users: Vec<(String, String)> = sqlx::query_as("SELECT id, email FROM users WHERE disabled = 0 AND notify_email = 1 AND email <> ''").fetch_all(&state.db).await?;
    let today = today();
    for (user, email) in users {
        let contracts = contracts_for(state, &user, None).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        let deadlines = deadlines_for(state, &user, None, false).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut events = contract_events(&contracts, today);
        events.extend(deadline_events(&deadlines));
        let mut due = Vec::new();
        for e in events {
            let days = (e.date - today).num_days();
            if days < 0 || days > e.remind_days {
                continue;
            }
            let key = format!("{}:{}:{}:{}", e.kind, e.id, e.date, user);
            let sent: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM reminders_sent WHERE key = ?)").bind(&key).fetch_one(&state.db).await?;
            if !sent {
                due.push((key, e, days));
            }
        }
        if due.is_empty() {
            continue;
        }
        due.sort_by_key(|(_, e, _)| e.date);
        let mut body = String::from("Hallo,\n\ndiese Fristen stehen an:\n\n");
        for (_, e, days) in &due {
            let when = match days {
                0 => "heute".to_string(),
                1 => "morgen".to_string(),
                d => format!("in {d} Tagen"),
            };
            body.push_str(&format!("• {} – {} ({})\n", e.date.format("%d.%m.%Y"), e.title, when));
            if !e.detail.is_empty() {
                body.push_str(&format!("  {}\n", e.detail.lines().next().unwrap_or("")));
            }
            body.push_str(&format!("  {}/{}/{}\n\n", state.cfg.public_url, if e.kind == "contract" { "contracts" } else { "deadlines" }, e.id));
        }
        body.push_str("Diese Erinnerung kannst du unter „Mein Konto“ abschalten.\n\n– NexoraVault");
        let subject = if due.len() == 1 { format!("Frist: {}", due[0].1.title) } else { format!("{} Fristen stehen an", due.len()) };
        match send(state, &email, &subject, body).await {
            Ok(()) => {
                for (key, ..) in due {
                    sqlx::query("INSERT OR IGNORE INTO reminders_sent (key, sent_at) VALUES (?, ?)").bind(key).bind(now()).execute(&state.db).await?;
                }
            }
            Err(e) => tracing::warn!("Erinnerung an Nutzer {user} nicht verschickt: {e:#}"),
        }
    }
    Ok(())
}

/// Montags ab 7 Uhr: Wochenüberblick pro Nutzer – was in den nächsten 7 Tagen fällig wird,
/// was fehlt oder teurer geworden ist, was neu dazukam. Nur, wenn es etwas zu berichten gibt.
async fn send_digests(state: &AppState) -> anyhow::Result<()> {
    use chrono::{Datelike, Timelike};
    let local = chrono::Local::now();
    if local.weekday() != chrono::Weekday::Mon || local.hour() < 7 || !crate::features::load(state).await.digest || load(state).await.is_none() {
        return Ok(());
    }
    let week = local.iso_week();
    let users: Vec<(String, String)> = sqlx::query_as("SELECT id, email FROM users WHERE disabled = 0 AND notify_email = 1 AND email <> ''").fetch_all(&state.db).await?;
    let today = today();
    let since = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    for (user, email) in users {
        let key = format!("digest:{user}:{}-{}", week.year(), week.week());
        let sent: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM reminders_sent WHERE key = ?)").bind(&key).fetch_one(&state.db).await?;
        if sent {
            continue;
        }
        let contracts = contracts_for(state, &user, None).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        let deadlines = deadlines_for(state, &user, None, false).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut events = contract_events(&contracts, today);
        events.extend(deadline_events(&deadlines));
        events.retain(|e| (0..=7).contains(&(e.date - today).num_days()));
        events.sort_by_key(|e| e.date);
        let notices = crate::smart::for_user(state, &user, None).await?;
        let (new_docs, waiting): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(added_at >= ?), 0), COALESCE(SUM(status IN ('pending', 'processing', 'failed')), 0) FROM documents WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?)",
        )
        .bind(&since)
        .bind(&user)
        .fetch_one(&state.db)
        .await?;
        if events.is_empty() && notices.is_empty() && new_docs == 0 {
            // Nichts zu berichten – trotzdem merken, damit nicht stündlich neu geprüft wird
            sqlx::query("INSERT OR IGNORE INTO reminders_sent (key, sent_at) VALUES (?, ?)").bind(&key).bind(now()).execute(&state.db).await?;
            continue;
        }
        let mut body = String::from("Hallo,\n\nhier dein Wochenüberblick:\n\n");
        if !events.is_empty() {
            body.push_str("DIESE WOCHE FÄLLIG\n");
            for e in &events {
                body.push_str(&format!("• {} – {}\n  {}/{}/{}\n", e.date.format("%d.%m.%Y"), e.title, state.cfg.public_url, if e.kind == "contract" { "contracts" } else { "deadlines" }, e.id));
            }
            body.push('\n');
        }
        if !notices.is_empty() {
            body.push_str("HINWEISE\n");
            for n in notices.iter().take(10) {
                body.push_str(&format!("• {}\n  {}\n  {}/documents/{}\n", n.title, n.detail, state.cfg.public_url, n.document_id));
            }
            body.push('\n');
        }
        body.push_str(&format!("NEU: {new_docs} Dokument{} in den letzten 7 Tagen", if new_docs == 1 { "" } else { "e" }));
        if waiting > 0 {
            body.push_str(&format!(", {waiting} noch in Bearbeitung oder mit Fehler"));
        }
        // Papier sparen: wie viele kamen per Post, und von wem ginge es digital?
        if crate::features::load(state).await.paper {
            if let Ok((paper, digital, names)) = crate::paper::week_counts(state, &user).await {
                if paper > 0 {
                    body.push_str(&format!("\n\nPAPIER\n{paper} Brief{} kam{} per Post", if paper == 1 { "" } else { "e" }, if paper == 1 { "" } else { "en" }));
                    if digital > 0 {
                        body.push_str(&format!(
                            ", {digital} davon von Absendern, die meist auch Online-Post anbieten: {}.\nIm Kundenportal auf „Online-Rechnung“ bzw. „elektronisches Postfach“ umstellen spart Papier.",
                            names.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
                        ));
                    } else {
                        body.push('.');
                    }
                }
            }
        }
        body.push_str(&format!("\n{}\n\nDen Wochenüberblick kann der Administrator unter Einstellungen → Funktionen abschalten, Mails insgesamt unter „Mein Konto“.\n\n– NexoraVault", state.cfg.public_url));
        match send(state, &email, "Dein Wochenüberblick", body).await {
            Ok(()) => {
                sqlx::query("INSERT OR IGNORE INTO reminders_sent (key, sent_at) VALUES (?, ?)").bind(&key).bind(now()).execute(&state.db).await?;
            }
            Err(e) => tracing::warn!("Wochenüberblick an Nutzer {user} nicht verschickt: {e:#}"),
        }
    }
    Ok(())
}
