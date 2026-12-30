//! NexoraVault – Dokumente, Verträge und Fristen an einem Ort. Ein Projekt von NexoraHost.

mod appconnect;
mod audit;
mod autotitle;
mod auth;
mod contracts;
mod crypto;
mod dates;
mod db;
mod encmode;
mod deadlines;
mod detect;
mod docextra;
mod documents;
mod error;
mod export;
mod extract;
mod features;
mod folders;
mod gate;
mod ocrfix;
mod paper;
mod keybackup;
mod mail;
mod mailimport;
mod mailio;
mod matching;
mod mirror;
mod net;
mod paperless;
mod pdf;
mod process;
mod smart;
mod spaces;
mod state;
mod stats;
mod storage;
mod suggest;
mod users;
mod serve;
mod share;
mod sign;
mod slots;
mod signpdf;
mod signtpl;
mod throttle;
mod title;
mod trash;
mod twofa;
mod update;
mod views;
mod web;
#[cfg(test)]
mod eval;
#[cfg(test)]
mod eval_blind2;
#[cfg(test)]
mod eval_blind3;
#[cfg(test)]
mod eval_blind4;
#[cfg(test)]
mod docs_sectest;
#[cfg(test)]
mod sectest;
#[cfg(test)]
mod authtest;

use anyhow::Context;
use axum::{
    extract::{DefaultBodyLimit, State},
    middleware,
    routing::{delete, get, post, put},
    Json, Router,
};
use state::{AppState, Config};
use std::{net::SocketAddr, sync::Arc, time::Duration};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Prüft beim Start, ob wir in `dir` schreiben dürfen – sonst eine Meldung, die sagt, was zu tun ist,
/// statt eines rätselhaften Datenbankfehlers. Typischer Fall: Docker legt fehlende Ordner für
/// Bind-Mounts (`./data:/data`) als root an, der Container läuft aber als Nutzer 10001.
fn ensure_writable(dir: &std::path::Path) -> anyhow::Result<()> {
    let probe = dir.join(".nv-schreibtest");
    let res = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&probe);
    let _ = std::fs::remove_file(&probe);
    match res {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let uid = unsafe { libc::geteuid() };
            let hint = if std::env::var_os("NV_DOCKER").is_some_and(|v| !v.is_empty()) {
                format!(
                    "Der Ordner auf dem Host gehört nicht dem Container-Nutzer {uid}. Einmalig auf dem Host ausführen (im Ordner mit der docker-compose.yml):\n  sudo chown -R {uid}:{uid} ./data ./key\nDanach: docker compose up -d. Die aktuelle docker-compose.yml aus dem Repository erledigt das automatisch."
                )
            } else {
                format!("Der Ordner muss dem Dienst-Nutzer gehören, z. B.: sudo chown -R nexoravault:nexoravault {}", dir.display())
            };
            anyhow::bail!("Keine Schreibrechte für {} (läuft als Nutzer {uid}).\n{hint}", dir.display())
        }
        Err(e) => Err(e).with_context(|| format!("Ordner {} nicht beschreibbar", dir.display())),
    }
}

fn main() -> anyhow::Result<()> {
    // Hilfsprozess zum PDF-Auslesen: vor allem anderen, ohne Einstellungen, Schlüssel oder Datenbank
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some(process::PDFTEXT_ARG) => {
            process::pdftext_main(args.get(1).map_or("", String::as_str));
            return Ok(());
        }
        Some(process::PDFJOB_ARG) => std::process::exit(process::pdfjob_main(&args[1..])),
        Some(mailimport::MAILJOB_ARG) => std::process::exit(mailimport::mailjob_main(&args[1..])),
        _ => {}
    }
    // Vor dem Start der Laufzeit-Threads: Umgebungsvariablen aus der Konfigurationsdatei setzen.
    load_env_file();
    // Freigewordenen Speicher sofort ans System zurückgeben statt ihn „auf Vorrat“ zu halten.
    // Kostet messbar keine Rechenzeit, senkt aber Spitze und Dauerverbrauch deutlich (wichtig für NAS/Pi).
    // 15 = mi_option_purge_delay (gleicher Index in mimalloc v2 und v3).
    if std::env::var_os("MIMALLOC_PURGE_DELAY").is_none() {
        unsafe { libmimalloc_sys::mi_option_set(15, 0) };
    }
    // Wenige Threads: Der Webserver braucht kaum Rechenleistung, die Verarbeitung läuft in
    // eigenen Hintergrund-Threads. Spart Speicher (jeder Thread hat eigenen Stack und Cache).
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cpus.clamp(1, 4))
        .max_blocking_threads(16)
        .thread_keep_alive(Duration::from_secs(10))
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    // Farben nur im Terminal: Im Systemprotokoll stören die Steuerzeichen Werkzeuge wie fail2ban
    tracing_subscriber::fmt().with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout())).with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into())).init();
    let cfg = Config::from_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("version" | "--version" | "-V")) {
        println!("nexoravault {VERSION}");
        return Ok(());
    }

    // Alles, was wir anlegen, ist nur für den Dienst selbst lesbar.
    unsafe { libc::umask(0o077) };
    // Darf auch root (legt nur kurz eine Füll-Datei an und löscht sie sofort wieder)
    if args.first().map(String::as_str) == Some("wipe-free-space") {
        return encmode::wipe_free_space(&cfg.data_dir);
    }
    std::fs::create_dir_all(&cfg.data_dir).with_context(|| format!("Datenverzeichnis {} nicht anlegbar", cfg.data_dir.display()))?;
    {
        // Als root gestartet, aber die Daten gehören dem Dienst-Nutzer? Dann würden neue Dateien
        // root gehören und der Dienst danach nicht mehr starten.
        use std::os::unix::fs::MetadataExt;
        let owner = std::fs::metadata(&cfg.data_dir).map(|m| m.uid()).unwrap_or(0);
        if unsafe { libc::geteuid() } == 0 && owner != 0 {
            anyhow::bail!("Bitte als Dienst-Nutzer starten, z. B.: sudo -u nexoravault nexoravault {}", args.join(" "));
        }
    }
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&cfg.data_dir, std::fs::Permissions::from_mode(0o700));
    }
    ensure_writable(&cfg.data_dir)?;
    if !cfg.key_file.exists() {
        if let Some(dir) = cfg.key_file.parent() {
            let _ = std::fs::create_dir_all(dir);
            ensure_writable(dir)?;
        }
    }
    let vault = crypto::Vault::load_or_create(&cfg.key_file)?;
    let db_path = cfg.data_dir.join("nexoravault.db");

    // Verschlüsselung nachträglich umstellen (Dienst muss gestoppt sein)
    if args.first().map(String::as_str) == Some("encryption") {
        encmode::command(&cfg.data_dir, &vault, args.get(1).map(String::as_str)).await?;
        // Ausdrücklich abgeschaltet: festhalten, dass die offene Datenbank gewollt ist
        if args.get(1).map(String::as_str) == Some("off") && db::is_encrypted(&db_path) == Some(false) {
            let db = db::open(&db_path, &vault, false).await?;
            confirm_plain(&db, &vault).await?;
            db.close().await;
        }
        return Ok(());
    }
    encmode::check_not_converting(&cfg.data_dir)?;

    // Speicherart: Bestehende Daten bestimmen sie selbst; NV_ENCRYPTION gilt nur für neue Installationen.
    // Eine offene Datenbank trotz eingestellter Verschlüsselung muss sich unten aber ausweisen.
    let encrypted = match db::is_encrypted(&db_path) {
        Some(actual) => {
            if cfg.encryption.is_some_and(|wanted| wanted != actual) {
                tracing::warn!(
                    "NV_ENCRYPTION={} passt nicht zu den vorhandenen Daten ({}). Umstellen mit: nexoravault encryption {}",
                    cfg.encryption.unwrap_or(true),
                    if actual { "verschlüsselt" } else { "unverschlüsselt" },
                    if actual { "off" } else { "on" }
                );
            }
            actual
        }
        None => cfg.encryption.unwrap_or(true),
    };
    let vault = vault.with_mode(if encrypted { crypto::FileMode::Encrypted } else { crypto::FileMode::Plain });
    let new = db::is_encrypted(&db_path).is_none();
    let db = db::open(&db_path, &vault, encrypted).await?;
    if !encrypted && !new && cfg.encryption != Some(false) && !plain_is_genuine(&db, &vault).await {
        anyhow::bail!("{PLAIN_REFUSED}");
    }
    sqlx::migrate!("./migrations").run(&db).await?;
    if !encrypted {
        confirm_plain(&db, &vault).await?;
    }
    if !encrypted {
        tracing::warn!("Verschlüsselung ist AUS – Dokumente liegen unverschlüsselt in {}", cfg.data_dir.display());
    }

    let state = AppState { db, cfg: Arc::new(cfg), vault, worker: Default::default(), login_attempts: Default::default(), write_lock: Default::default(), mirror: Default::default(), mail_wake: Default::default() };

    // Kommandozeile: Passwort zurücksetzen, falls man sich ausgesperrt hat.
    if args.first().map(String::as_str) == Some("reset-password") {
        let user = args.get(1).context("Aufruf: nexoravault reset-password <benutzername>")?;
        let pw = crypto::random_token(12);
        let was_disabled: Option<bool> = sqlx::query_scalar("SELECT disabled FROM users WHERE username = ?").bind(user).fetch_optional(&state.db).await?;
        let was_disabled = was_disabled.with_context(|| format!("Benutzer {user} nicht gefunden"))?;
        sqlx::query("UPDATE users SET password_hash = ?, disabled = 0 WHERE username = ?").bind(auth::hash_password(&pw)?).bind(user).execute(&state.db).await?;
        if was_disabled {
            println!("Hinweis: Das Konto {user} war gesperrt und ist jetzt wieder aktiv.");
        }
        crate::audit::log(&state.db, None, None, "user.reset_password_cli", user, "").await;
        sqlx::query("DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE username = ?)").bind(user).execute(&state.db).await?;
        println!("Neues Passwort für {user}: {pw}");
        return Ok(());
    }

    // Handy verloren: Zwei-Faktor-Anmeldung eines Kontos abschalten
    if args.first().map(String::as_str) == Some("reset-2fa") {
        let user = args.get(1).context("Aufruf: nexoravault reset-2fa <benutzername>")?;
        let id: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?").bind(user).fetch_optional(&state.db).await?;
        let id = id.with_context(|| format!("Benutzer {user} nicht gefunden"))?;
        twofa::clear(&state.db, &id).await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(&id).execute(&state.db).await?;
        crate::audit::log(&state.db, None, None, "user.reset_2fa_cli", &id, "").await;
        println!("Zwei-Faktor-Anmeldung für {user} abgeschaltet. Bitte nach der Anmeldung neu einrichten.");
        return Ok(());
    }

    let _ = sqlx::query("UPDATE import_jobs SET status = 'failed', message = 'Abgebrochen durch Neustart – einfach erneut starten, bereits übernommene Dokumente werden übersprungen', finished_at = ? WHERE status = 'running'")
        .bind(state::now())
        .execute(&state.db)
        .await;

    // Suchindex nach Update (neue Indexstruktur) einmalig neu aufbauen
    let indexed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM documents_tri").fetch_one(&state.db).await?;
    let docs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM documents").fetch_one(&state.db).await?;
    if indexed < docs {
        tracing::info!("Baue Suchindex für {docs} Dokumente neu auf …");
        documents::reindex_space(&state.db, None).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    }

    // Ab hier läuft der Dienst: Datenverzeichnis sperren (verhindert Umstellung im laufenden Betrieb)
    let _lock = db::lock(&state.cfg.data_dir)?;
    auth::prepare_setup_code(&state).await?;
    storage::upgrade_legacy(&state).await?;
    contracts::recategorize_once(&state).await;
    suggest::backfill_expiry_once(&state).await;

    tokio::spawn(process::run(state.clone()));
    tokio::spawn(mail::reminder_loop(state.clone()));
    tokio::spawn(trash::sweep_duplicates(state.clone()));
    tokio::spawn(housekeeping(state.clone()));
    tokio::spawn(mirror::run(state.clone()));
    tokio::spawn(mailimport::run(state.clone()));
    tokio::spawn(sign::run(state.clone()));
    update::ensure_token(&state);
    tokio::spawn(update::run(state.clone()));

    let listen: SocketAddr = state.cfg.listen.parse().with_context(|| format!("NV_LISTEN ungültig: {}", state.cfg.listen))?;
    let app = router(state.clone());
    if state.cfg.public_url.starts_with("http://") && share::is_public_url(&state.cfg.public_url) {
        tracing::warn!("NV_PUBLIC_URL ist eine öffentliche Adresse ohne HTTPS ({}) – Passwörter und Dokumente gehen unverschlüsselt durchs Internet. Bitte einen Reverse-Proxy mit HTTPS davorsetzen und NV_PUBLIC_URL auf https:// ändern.", state.cfg.public_url);
    }
    tracing::info!("NexoraVault {VERSION} hört auf {listen} ({})", state.cfg.public_url);
    let listener = tokio::net::TcpListener::bind(listen).await?;
    serve::run(listener, app, state.cfg.trust_proxy.as_ref().map(|p| p.peers.clone()), shutdown()).await;
    Ok(())
}

const PLAIN_PROOF: &str = "plain_storage_proof";
const PLAIN_REFUSED: &str = "Die Datenbank ist unverschlüsselt, eingestellt ist aber verschlüsselte Speicherung – und nichts belegt, dass sie zu diesem Schlüssel gehört. Sie könnte untergeschoben sein (z. B. in einer veränderten Sicherung). Deshalb startet NexoraVault nicht.
Hast du die Verschlüsselung selbst abgeschaltet, bestätige das einmal:
  sudo -u nexoravault nexoravault encryption off
  (Docker: docker compose run --rm nexoravault encryption off)
oder trage NV_ENCRYPTION=false ein. Andernfalls: Datenverzeichnis aus einer vertrauenswürdigen Sicherung wiederherstellen.";

/// Vermerk in der offenen Datenbank, den nur jemand mit dem Hauptschlüssel schreiben kann.
async fn confirm_plain(db: &sqlx::SqlitePool, vault: &crypto::Vault) -> anyhow::Result<()> {
    let old: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(PLAIN_PROOF).fetch_optional(db).await?;
    if old.is_none_or(|v| vault.decrypt_str(&v).is_err()) {
        sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(PLAIN_PROOF).bind(vault.encrypt_str("plain")?).execute(db).await?;
    }
    Ok(())
}

/// Stammt die offene Datenbank von jemandem mit dem Hauptschlüssel? Es zählt der Vermerk oder – bei
/// Installationen von vor seiner Einführung – irgendein damit verschlüsseltes Geheimnis.
async fn plain_is_genuine(db: &sqlx::SqlitePool, vault: &crypto::Vault) -> bool {
    for sql in [
        "SELECT value FROM settings WHERE value LIKE 'v1.%' LIMIT 50",
        "SELECT json_extract(value, '$.password') FROM settings WHERE key = 'smtp'",
        "SELECT token_enc FROM share_links LIMIT 50",
        "SELECT totp_secret FROM users WHERE totp_secret <> '' LIMIT 50",
        "SELECT password FROM mail_accounts LIMIT 50",
        "SELECT token_enc FROM sign_signers LIMIT 50",
    ] {
        // Eine Tabelle kann es in älteren Datenbanken noch nicht geben
        let values: Vec<String> = sqlx::query_scalar(sql).fetch_all(db).await.unwrap_or_default();
        if values.iter().any(|v| vault.decrypt_str(v).is_ok()) {
            return true;
        }
    }
    false
}

/// Liest /etc/nexoravault/nexoravault.env, damit Befehle wie `reset-password` ohne
/// zusätzliche Angaben dieselben Einstellungen wie der Dienst nutzen. Gesetzte Variablen gewinnen.
fn load_env_file() {
    let path = std::env::var("NV_ENV_FILE").unwrap_or_else(|_| "/etc/nexoravault/nexoravault.env".into());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim(), v.trim().trim_matches('"'));
            if k.starts_with("NV_") && std::env::var_os(k).is_none() {
                std::env::set_var(k, v);
            }
        }
    }
}

async fn shutdown() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}

/// Täglich: abgelaufene Sitzungen, alte Erinnerungs-Einträge und Protokolle (> 2 Jahre) entfernen.
async fn housekeeping(state: AppState) {
    loop {
        let now = state::now();
        let _ = sqlx::query("DELETE FROM sessions WHERE expires_at < ?").bind(&now).execute(&state.db).await;
        let device_cutoff = (chrono::Utc::now() - chrono::Duration::days(auth::DEVICE_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let _ = sqlx::query("DELETE FROM login_devices WHERE last_used < ?").bind(device_cutoff).execute(&state.db).await;
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(730)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let _ = sqlx::query("DELETE FROM reminders_sent WHERE sent_at < ?").bind(&cutoff).execute(&state.db).await;
        let _ = sqlx::query("DELETE FROM audit_log WHERE at < ?").bind(&cutoff).execute(&state.db).await;
        trash::expire(&state).await;
        share::expire(&state).await;
        // Alter Arbeitsordner früherer Versionen (lag im Datenverzeichnis)
        let _ = tokio::fs::remove_dir_all(state.cfg.data_dir.join("tmp")).await;
        // Suchindex schrittweise zusammenfassen (schneller, kleiner) und Statistik auffrischen
        for table in ["documents_fts", "documents_tri"] {
            let _ = sqlx::query(&format!("INSERT INTO {table} ({table}, rank) VALUES ('merge', 2000)")).execute(&state.db).await;
        }
        let _ = sqlx::query("PRAGMA optimize").execute(&state.db).await;
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&state.db).await;
        tokio::time::sleep(Duration::from_secs(86400)).await;
    }
}

async fn status(State(state): State<AppState>, mut parts: axum::http::request::Parts) -> Json<serde_json::Value> {
    use axum::extract::FromRequestParts;
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&state.db).await.unwrap_or(1);
    // Version und installierte Werkzeuge nur für Angemeldete (nichts verraten, was Angreifern hilft)
    let user = auth::CurrentUser::from_request_parts(&mut parts, &state).await.ok();
    let Some(user) = user else {
        return Json(serde_json::json!({"name": "NexoraVault", "setup_needed": users == 0}));
    };
    let encrypted = state.vault.mode == crypto::FileMode::Encrypted;
    Json(serde_json::json!({
        "name": "NexoraVault",
        "version": VERSION,
        "setup_needed": false,
        "tools": process::tools(),
        "encrypted": encrypted,
        // Ablage-Ordner (Speicherpfade): nur ohne Verschlüsselung; Ort nur für Admins
        "ablage": {"available": mirror::available(&state), "dir": if user.is_admin { Some(state.cfg.mirror_dir.display().to_string()) } else { None }},
        // Erinnerung „Notfall-Schlüssel sichern“ nur für Admins, nur bei Verschlüsselung
        "key_backup_needed": user.is_admin && encrypted && !keybackup::is_confirmed(&state).await,
        "mail": mail::configured(&state).await,
        "timezone": features::timezone().0,
        "timezone_set": features::timezone().1,
    }))
}

fn router(state: AppState) -> Router {
    let max = state.cfg.max_upload_bytes;
    // Vor der Anmeldung erreichbar: nur kleine Eingaben (jede wird erst ganz in den Speicher gelesen)
    let small = || DefaultBodyLimit::max(16 * 1024);
    let api = Router::new()
        .route("/status", get(status))
        .route("/app/hello", get(appconnect::hello))
        .route("/app/qr", get(appconnect::qr))
        .route("/setup", post(auth::setup).layer(small()))
        .route("/auth/login", post(auth::login).layer(small()))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/logout-others", post(auth::logout_others))
        .route("/me", get(users::me).put(users::update_me))
        .route("/me/password", put(users::change_password))
        .route("/me/2fa/start", post(twofa::start))
        .route("/me/2fa/enable", post(twofa::enable))
        .route("/me/2fa/disable", post(twofa::disable))
        .route("/users", get(users::list).post(users::create))
        .route("/users/directory", get(users::directory))
        .route("/users/{id}", put(users::update).delete(users::delete))
        .route("/spaces", get(spaces::list).post(spaces::create))
        .route("/spaces/{id}", put(spaces::rename).delete(spaces::delete))
        .route("/spaces/{id}/members", get(spaces::members))
        .route("/spaces/{id}/members/{user}", put(spaces::set_member).delete(spaces::remove_member))
        .route("/spaces/{id}/meta", get(spaces::meta_all))
        .route("/spaces/{id}/mirror", put(spaces::set_mirror))
        .route("/spaces/{id}/folders", put(folders::set_layout))
        .route("/folders", get(folders::list))
        .route("/paper", get(paper::overview))
        .route("/paper/senders", post(paper::set_hint))
        .route("/spaces/{id}/auto", put(spaces::set_auto))
        .route("/path-preview", post(spaces::path_preview))
        .route("/views", get(views::list).post(views::create))
        .route("/views/{id}", put(views::update).delete(views::delete))
        .route("/update", get(update::get))
        .route("/update/check", post(update::check_now))
        .route("/update/install", post(update::install))
        .route("/mail-import", get(mailimport::overview))
        .route("/mail-import/accounts", post(mailimport::create_account))
        .route("/mail-import/accounts/{id}", put(mailimport::update_account).delete(mailimport::delete_account))
        .route("/mail-import/accounts/{id}/test", post(mailimport::test_account))
        .route("/mail-import/accounts/{id}/run", post(mailimport::run_now))
        .route("/mail-import/rules", post(mailimport::create_rule))
        .route("/mail-import/rules/preview", post(mailimport::preview_rule))
        .route("/mail-import/rules/{id}", put(mailimport::update_rule).delete(mailimport::delete_rule))
        .route("/spaces/{id}/audit", get(audit::list))
        .route("/spaces/{id}/match-test", post(spaces::meta_test))
        .route("/spaces/{id}/{kind}", post(spaces::meta_create))
        .route("/spaces/{id}/{kind}/{item}", put(spaces::meta_update).delete(spaces::meta_delete))
        .route("/documents", get(documents::list).post(documents::upload).layer(DefaultBodyLimit::max(max)))
        .route("/documents/bulk", post(documents::bulk))
        .route("/documents/{id}", get(documents::get).put(documents::update).delete(documents::delete))
        .route("/shares", get(share::list).post(share::create))
        .route("/shares/addresses", get(share::addresses_api))
        .route("/shares/{id}", delete(share::delete))
        // Zusatzmodul „Verträge unterschreiben“: Absender (angemeldet) …
        .route("/signatures", get(sign::list).post(sign::create))
        .route("/signatures/{id}", get(sign::get).delete(sign::delete))
        .route("/signatures/{id}/cancel", post(sign::cancel))
        .route("/signatures/{id}/file", get(sign::signed_file))
        .route("/signatures/{id}/signers/{signer}/resend", post(sign::resend))
        .route("/signatures/{id}/signers/{signer}/copy", post(sign::resend_copy))
        .route("/sign-templates", get(signtpl::list).post(signtpl::create))
        .route("/sign-templates/pdf", post(signtpl::upload).layer(DefaultBodyLimit::max(sign::MAX_PDF + 64 * 1024)))
        .route("/sign-templates/preview", post(signtpl::preview))
        .route("/sign-templates/{id}", put(signtpl::update).delete(signtpl::delete))
        .route("/sign-templates/{id}/file", get(signtpl::file))
        // … und Empfänger (ohne Konto, mit Link und Code)
        .route("/sign/open", post(sign::open).layer(small()))
        .route("/sign/code", post(sign::send_code).layer(small()))
        .route("/sign/verify", post(sign::verify).layer(small()))
        .route("/sign/details", get(sign::details))
        .route("/sign/file", get(sign::file))
        .route("/sign/submit", post(sign::submit).layer(DefaultBodyLimit::max(512 * 1024)))
        .route("/sign/decline", post(sign::decline).layer(small()))
        .route("/trash", get(trash::list))
        .route("/trash/empty", post(trash::empty))
        .route("/trash/{id}", delete(trash::delete))
        .route("/trash/{id}/restore", post(trash::restore))
        .route("/documents/{id}/file", get(documents::file))
        .route("/documents/{id}/thumb", get(documents::thumb))
        .route("/documents/{id}/reprocess", post(documents::reprocess))
        .route("/settings/pdfa/convert", post(features::pdfa_convert))
        .route("/settings/ocr/reread", post(features::reread_existing))
        .route("/settings/titles/preview", get(autotitle::preview))
        .route("/settings/titles/apply", post(autotitle::apply_existing))
        .route("/documents/{id}/title/restore", post(autotitle::restore))
        .route("/documents/{id}/history", get(docextra::history))
        .route("/documents/{id}/permissions", get(docextra::permissions))
        .route("/documents/{id}/send", post(docextra::send))
        .route("/documents/{id}/pages", post(docextra::pages))
        .route("/documents/{id}/fields", put(docextra::set_values))
        .route("/documents/download", post(docextra::download))
        .route("/spaces/{id}/fields", get(docextra::fields).post(docextra::field_create))
        .route("/spaces/{id}/fields/{fid}", put(docextra::field_update).delete(docextra::field_delete))
        .route("/contracts", get(contracts::list).post(contracts::create))
        .route("/contracts/{id}", get(contracts::get).put(contracts::update).delete(contracts::delete))
        .route("/contracts/{id}/letter", get(contracts::letter))
        .route("/contracts/{id}/letter.pdf", post(contracts::letter_pdf))
        .route("/deadlines", get(deadlines::list).post(deadlines::create))
        .route("/deadlines/{id}", put(deadlines::update).delete(deadlines::delete))
        .route("/deadlines/{id}/done", post(deadlines::done))
        .route("/overview", get(deadlines::overview))
        .route("/stats", get(stats::stats))
        .route("/settings/mail", get(mail::get_settings).put(mail::put_settings))
        .route("/settings/mail/test", post(mail::test))
        .route("/settings/features", get(features::get).put(features::put))
        .route("/notices", get(smart::list))
        .route("/suggestions", get(suggest::list))
        .route("/documents/{id}/contract-draft", get(suggest::document_draft))
        .route("/suggestions/accept", post(suggest::accept))
        .route("/notices/dismiss", post(smart::dismiss))
        .route("/import/paperless", post(paperless::start))
        .route("/import/jobs", get(paperless::jobs))
        .route("/import/jobs/{id}", delete(paperless::cancel))
        .route("/export", get(export::export))
        .route("/admin/key", post(keybackup::reveal))
        .route("/admin/key/confirm", post(keybackup::confirm));
    Router::new()
        .nest("/api", api)
        .route("/s/{token}", get(share::public_page).post(share::public_unlock).layer(small()))
        .route("/s/{token}/d/{doc}", get(share::public_file))
        .route("/healthz", get(|| async { "ok" }))
        .fallback(web::static_handler)
        .layer(middleware::from_fn_with_state(state.clone(), serve::body_guard))
        .layer(middleware::from_fn(auth::csrf_guard))
        .layer(middleware::from_fn_with_state(state.clone(), web::security_headers))
        // Komprimieren nur, was sich lohnt: PDFs, ZIPs und Bilder sind schon komprimiert –
        // sie bei jedem Download erneut zu packen, kostet nur Rechenzeit.
        .layer(tower_http::compression::CompressionLayer::new().compress_when({
            use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
            DefaultPredicate::new()
                .and(NotForContentType::const_new("application/pdf"))
                .and(NotForContentType::const_new("application/zip"))
                .and(NotForContentType::const_new("application/octet-stream"))
        }))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(state)
}
