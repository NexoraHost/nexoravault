//! E-Mail-Versand (SMTP) und tägliche Erinnerungen an Fristen.

use crate::{
    auth::AdminUser,
    contracts::{load_for_user as contracts_for, today},
    deadlines::{contract_events, deadline_events, load_for_user as deadlines_for, Upcoming},
    error::{bad, ApiResult},
    sign::one_line,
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
use std::{collections::HashMap, time::Duration};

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

pub async fn put_settings(State(state): State<AppState>, AdminUser(admin): AdminUser, Json(b): Json<SmtpBody>) -> ApiResult<Json<Value>> {
    if !["starttls", "tls", "none"].contains(&b.security.as_str()) {
        return Err(bad("Unbekannte Verschlüsselung"));
    }
    if !b.host.is_empty() && b.from.parse::<Mailbox>().is_err() {
        return Err(bad("Absenderadresse ungültig, z. B. NexoraVault <fristen@example.com>"));
    }
    let old: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'smtp'").fetch_optional(&state.db).await?;
    let old = old.and_then(|r| serde_json::from_str::<Smtp>(&r).ok()).unwrap_or_default();
    // Das gespeicherte Passwort geht nur an den Server, für den es eingegeben wurde
    let moved = old.host != b.host.trim() || old.port != b.port || old.security != b.security || old.username != b.username.trim();
    let old_pw = old.password;
    if moved && !old_pw.is_empty() && !b.host.trim().is_empty() && !b.username.trim().is_empty() && b.password.as_deref().is_none_or(str::is_empty) {
        return Err(bad("Server oder Benutzername geändert – gib zur Sicherheit das Passwort noch einmal ein."));
    }
    let password = match b.password.filter(|p| !p.is_empty()) {
        Some(p) => state.vault.encrypt_str(&p)?,
        None => old_pw,
    };
    let s = Smtp { host: b.host.trim().into(), port: b.port, security: b.security, username: b.username.trim().into(), password, from: b.from.trim().into() };
    sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(serde_json::to_string(&s).map_err(anyhow::Error::from)?)
        .execute(&state.db)
        .await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "settings.mail", "", &s.host).await;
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

/// Einträge je Bereich und Bereiche je E-Mail. Jeder kann andere in einen eigenen Bereich aufnehmen und
/// ihn mit Fristen füllen – die E-Mail muss trotzdem klein genug zum Zustellen bleiben, und die
/// Einträge aus den übrigen Bereichen gehören hinein.
const PER_SPACE: usize = 50;
const MAX_SPACES: usize = 50;

/// Die nächsten Termine je Bereich, nach Datum sortiert, und wie viele weitere es je Bereich gibt
struct Picked<T> {
    shown: Vec<T>,
    /// Nur gezählt genannt
    more: Vec<T>,
    /// Bereiche mit mehr Einträgen: (Bereich, Anzahl)
    counts: Vec<(String, usize)>,
}

/// `own`: Bereiche, die nur dem Nutzer selbst gehören – sie kommen zuerst dran. Was wegen
/// `MAX_SPACES` nicht hineinpasst, fehlt im Ergebnis und kommt mit der nächsten E-Mail.
fn pick<T>(mut list: Vec<T>, event: impl Fn(&T) -> &Upcoming, own: &dyn Fn(&str) -> bool) -> Picked<T> {
    list.sort_by_key(|x| (!own(&event(x).space_id), event(x).date));
    let mut seen: HashMap<String, usize> = HashMap::new();
    let (mut shown, mut more) = (Vec::new(), Vec::new());
    for x in list {
        let space = &event(&x).space_id;
        if !seen.contains_key(space) && seen.len() >= MAX_SPACES {
            continue;
        }
        let n = seen.entry(space.clone()).or_default();
        *n += 1;
        if *n <= PER_SPACE { shown.push(x) } else { more.push(x) }
    }
    shown.sort_by_key(|x| event(x).date);
    let mut counts: Vec<_> = seen.into_iter().filter(|(_, n)| *n > PER_SPACE).map(|(s, n)| (s, n - PER_SPACE)).collect();
    counts.sort();
    Picked { shown, more, counts }
}

/// Bereiche eines Nutzers: ID → (Name, gehört nur ihm)
async fn spaces_of(state: &AppState, user: &str) -> anyhow::Result<HashMap<String, (String, bool)>> {
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT s.id, s.name, (SELECT COUNT(*) FROM space_members x WHERE x.space_id = s.id) = 1 FROM spaces s JOIN space_members m ON m.space_id = s.id WHERE m.user_id = ?",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(|(id, name, own)| (id, (line(&name, 100), own))).collect())
}

/// Text von Nutzern für E-Mails: einzeilig und gekürzt. Sonst könnte ein Titel mit Zeilenumbrüchen
/// wie ein eigener Absatz von NexoraVault aussehen.
fn line(s: &str, max: usize) -> String {
    let mut t = one_line(&s.chars().take(max + 1).collect::<String>());
    if t.chars().count() > max {
        t = t.chars().take(max).chain(['…']).collect();
    }
    t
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
        let spaces = spaces_of(state, &user).await?;
        let name = |id: &str| spaces.get(id).map_or("", |s| s.0.as_str());
        let due = pick(due, |(_, e, _)| e, &|id| spaces.get(id).is_some_and(|s| s.1));
        let mut body = String::from("Hallo,\n\ndiese Fristen stehen an:\n\n");
        for (_, e, days) in &due.shown {
            let when = match days {
                0 => "heute".to_string(),
                1 => "morgen".to_string(),
                d => format!("in {d} Tagen"),
            };
            body.push_str(&format!("• {} – {} ({})\n", e.date.format("%d.%m.%Y"), line(&e.title, 200), when));
            let detail = line(e.detail.lines().next().unwrap_or(""), 300);
            if !detail.is_empty() {
                body.push_str(&format!("  {detail}\n"));
            }
            body.push_str(&format!("  Bereich: {}\n", name(&e.space_id)));
            body.push_str(&format!("  {}/{}/{}\n\n", state.cfg.public_url, if e.kind == "contract" { "contracts" } else { "deadlines" }, e.id));
        }
        for (space, n) in &due.counts {
            body.push_str(&format!("… und {n} weitere im Bereich „{}“: {}/deadlines\n\n", name(space), state.cfg.public_url));
        }
        body.push_str("Diese Erinnerung kannst du unter „Mein Konto“ abschalten.\n\n– NexoraVault");
        let subject = match due.shown.as_slice() {
            [(_, e, _)] => format!("Frist: {}", line(&e.title, 200)),
            _ => format!("{} Fristen stehen an", due.shown.len() + due.more.len()),
        };
        match send(state, &email, &subject, body).await {
            Ok(()) => {
                for (key, ..) in due.shown.into_iter().chain(due.more) {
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
            let spaces = spaces_of(state, &user).await?;
            let name = |id: &str| spaces.get(id).map_or("", |s| s.0.as_str());
            let week = pick(events, |e| e, &|id| spaces.get(id).is_some_and(|s| s.1));
            for e in &week.shown {
                body.push_str(&format!("• {} – {}\n  Bereich: {}\n  {}/{}/{}\n", e.date.format("%d.%m.%Y"), line(&e.title, 200), name(&e.space_id), state.cfg.public_url, if e.kind == "contract" { "contracts" } else { "deadlines" }, e.id));
            }
            for (space, n) in &week.counts {
                body.push_str(&format!("… und {n} weitere im Bereich „{}“\n", name(space)));
            }
            body.push('\n');
        }
        if !notices.is_empty() {
            body.push_str("HINWEISE\n");
            for n in notices.iter().take(10) {
                body.push_str(&format!("• {}\n  {}\n  {}/documents/{}\n", line(&n.title, 300), line(&n.detail, 500), state.cfg.public_url, n.document_id));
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
                            names.iter().take(5).map(|n| line(n, 100)).collect::<Vec<_>>().join(", ")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailimport::tests::{test_state, test_user};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Kleiner Mailserver, der sich die Nachrichten merkt
    async fn smtp(state: &AppState) -> Arc<Mutex<Vec<String>>> {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = Smtp { host: "127.0.0.1".into(), port: l.local_addr().unwrap().port(), security: "none".into(), from: "NV <nv@example.org>".into(), ..Default::default() };
        sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?)").bind(serde_json::to_string(&s).unwrap()).execute(&state.db).await.unwrap();
        let mails: Arc<Mutex<Vec<String>>> = Default::default();
        let out = mails.clone();
        tokio::spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                let (r, mut w) = c.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"220 test\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.starts_with("DATA") {
                        w.write_all(b"354 los\r\n").await.unwrap();
                        let mut msg = String::new();
                        while let Some(l) = lines.next_line().await.unwrap().filter(|l| l != ".") {
                            msg += &format!("{}\r\n", l.strip_prefix('.').unwrap_or(&l));
                        }
                        let m = mail_parser::MessageParser::default().parse(msg.as_bytes()).unwrap();
                        out.lock().unwrap().push(format!("{}\n{}", m.subject().unwrap(), m.body_text(0).unwrap()));
                    }
                    if w.write_all(b"250 ok\r\n").await.is_err() {
                        break;
                    }
                }
            }
        });
        mails
    }

    #[tokio::test]
    async fn foreign_deadlines_neither_fake_text_nor_block_the_mail() {
        let (state, _dir) = test_state().await;
        let (alice, own) = test_user(&state, "alice", false).await;
        let (mallory, _) = test_user(&state, "mallory", false).await;
        sqlx::query("UPDATE users SET email = 'alice@example.org' WHERE id = ?").bind(&alice).execute(&state.db).await.unwrap();
        sqlx::query("INSERT INTO spaces (id, name, created_at) VALUES ('falle', 'Falle' || char(10) || 'von Mallory', '')").execute(&state.db).await.unwrap();
        for (u, r) in [(&alice, "viewer"), (&mallory, "owner")] {
            sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES ('falle', ?, ?)").bind(u).bind(r).execute(&state.db).await.unwrap();
        }
        let add = |id: String, space: String, title: String, days: i64, notes: String| {
            let (db, date) = (state.db.clone(), (today() + chrono::Duration::days(days)).to_string());
            async move {
                sqlx::query("INSERT INTO deadlines (id, space_id, title, kind, due_date, remind_days, notes, created_at) VALUES (?, ?, ?, 'other', ?, 365, ?, '')").bind(id).bind(space).bind(title).bind(date).bind(notes).execute(&db).await.unwrap();
            }
        };
        let mails = smtp(&state).await;
        // Eine einzelne Frist: Titel steht auch im Betreff
        add("x".into(), "falle".into(), "Hallo\n\nDein Konto wird gesperrt\u{2028}Klick hier".into(), 0, "Notiz\nzweite Zeile".into()).await;
        send_reminders(&state).await.unwrap();
        {
            let m = mails.lock().unwrap();
            assert_eq!(m.len(), 1);
            assert!(m[0].starts_with("Frist: Hallo Dein Konto wird gesperrt Klick hier\n"), "{}", m[0]);
            assert!(!m[0].lines().any(|l| l.trim_start().starts_with("Dein Konto")), "{}", m[0]);
            assert!(m[0].contains("Bereich: Falle von Mallory") && m[0].contains("  Notiz\r\n") && !m[0].contains("zweite Zeile"), "{}", m[0]);
        }
        // Tausend Fristen mit riesigen Notizen – Alices eigene (spätere) steht trotzdem drin
        for i in 0..1000 {
            add(format!("f{i}"), "falle".into(), format!("Spam {i}"), 1, "n".repeat(10_000)).await;
        }
        add("eigen".into(), own.clone(), "Handyvertrag".into(), 30, String::new()).await;
        send_reminders(&state).await.unwrap();
        {
            let m = mails.lock().unwrap();
            assert_eq!(m.len(), 2);
            assert!(m[1].len() < 50_000, "{}", m[1].len());
            assert!(m[1].starts_with("1001 Fristen stehen an\n") && m[1].contains("Handyvertrag"));
            assert!(m[1].contains("… und 950 weitere im Bereich „Falle von Mallory“"));
        }
        // Alles vermerkt – keine stündliche Wiederholung
        send_reminders(&state).await.unwrap();
        assert_eq!(mails.lock().unwrap().len(), 2);
    }

    #[test]
    fn many_spaces_do_not_push_out_own_ones() {
        let e = |space: String, days: i64| Upcoming { kind: "deadline", id: String::new(), space_id: space, title: String::new(), date: today() + chrono::Duration::days(days), remind_days: 0, detail: String::new() };
        let mut list: Vec<_> = (0..500).map(|i| e(format!("s{i}"), 0)).collect();
        list.push(e("eigen".into(), 9));
        let p = pick(list, |x| x, &|s| s == "eigen");
        assert_eq!((p.shown.len(), p.more.len()), (MAX_SPACES, 0));
        assert_eq!(p.shown.last().unwrap().space_id, "eigen");
    }
}
