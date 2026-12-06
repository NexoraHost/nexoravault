//! Datenbank: SQLite, im verschlüsselten Modus mit SQLCipher – dann ist die gesamte Datei
//! (Texte, Suchindex, Notizen, Verträge, Protokoll) mit einem aus dem Hauptschlüssel
//! abgeleiteten Schlüssel verschlüsselt (AES-256, HMAC-SHA512).

use crate::crypto::Vault;
use anyhow::{bail, Context, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{ConnectOptions, Connection, SqlitePool};
use std::{path::Path, str::FromStr, time::Duration};

const PLAIN_HEADER: &[u8] = b"SQLite format 3\0";

/// `Some(true)` verschlüsselt, `Some(false)` offen, `None` = noch keine Datenbank.
pub fn is_encrypted(path: &Path) -> Option<bool> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 16];
    match f.read_exact(&mut head) {
        Ok(()) => Some(head != PLAIN_HEADER),
        Err(_) => None, // leer
    }
}

fn options(path: &Path, vault: &Vault, encrypted: bool) -> Result<SqliteConnectOptions> {
    // Keine SQL-Befehle ins Protokoll: PRAGMA key / ATTACH … KEY enthalten den Schlüssel
    let mut o = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?.disable_statement_logging();
    if encrypted {
        o = o.pragma("key", vault.db_key_pragma());
    }
    // Zwischenspeicher pro Verbindung: Auf kleinen Geräten knapp, sonst großzügiger – jede
    // Seite, die im Speicher bleibt, muss bei Verschlüsselung nicht erneut entschlüsselt werden.
    let cache_kb = if crate::features::machine().0 < 3000 { 2000 } else { 8000 };
    Ok(o.create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        // Zwischenergebnisse (Sortieren etc.) nie auf die Platte
        .pragma("temp_store", "MEMORY")
        .pragma("cache_size", format!("-{cache_kb}"))
        // Änderungsprotokoll nach dem Übertragen auf höchstens 8 MB schrumpfen
        .pragma("journal_size_limit", "8388608")
        .busy_timeout(Duration::from_secs(10)))
}

pub async fn open(path: &Path, vault: &Vault, encrypted: bool) -> Result<SqlitePool> {
    // Wenige Verbindungen genügen (SQLite schreibt ohnehin nur mit einer); ungenutzte werden
    // nach 5 Minuten geschlossen und geben ihren Speicher frei.
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .min_connections(1)
        .idle_timeout(Some(Duration::from_secs(300)))
        .connect_with(options(path, vault, encrypted)?)
        .await.context("Datenbank lässt sich nicht öffnen – passt die Schlüsseldatei?")?;
    // Prüfen, ob der Schlüssel passt (sonst „file is not a database“)
    sqlx::query("SELECT count(*) FROM sqlite_master").execute(&pool).await.context("Datenbank lässt sich nicht entschlüsseln – passt die Schlüsseldatei?")?;
    if encrypted {
        let cipher: Option<String> = sqlx::query_scalar("PRAGMA cipher_version").fetch_optional(&pool).await?;
        if cipher.is_none() {
            bail!("SQLCipher fehlt – Datenbank wäre unverschlüsselt");
        }
    }
    Ok(pool)
}

/// Datenbank in den anderen Modus umwandeln (verschlüsselt ↔ offen). Nur bei gestopptem Dienst.
pub async fn convert(path: &Path, vault: &Vault, to_encrypted: bool) -> Result<()> {
    match is_encrypted(path) {
        None => return Ok(()),
        Some(now) if now == to_encrypted => return Ok(()),
        _ => {}
    }
    let tmp = path.with_extension("db.converting");
    let _ = std::fs::remove_file(&tmp);
    // Die alten Dateien (Datenbank + Änderungsprotokoll) offen halten: SQLite darf sie beim
    // Schließen löschen – wir überschreiben danach trotzdem genau ihre alten Blöcke.
    let mut old: Vec<(std::fs::File, u64)> = Vec::new();
    if to_encrypted {
        for p in [path.to_path_buf(), path.with_extension("db-wal"), path.with_extension("db-shm")] {
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&p) {
                let len = f.metadata()?.len();
                old.push((f, len));
            }
        }
    }
    {
        // „create“ nötig, damit ATTACH die neue Datei anlegen darf
        let mut src = options(path, vault, !to_encrypted)?.journal_mode(SqliteJournalMode::Wal).connect().await?;
        let target = tmp.to_str().context("Pfad")?.replace('\'', "''");
        // KEY '' = Ziel unverschlüsselt
        let key = if to_encrypted { vault.db_key_pragma() } else { "''".into() };
        sqlx::query(&format!("ATTACH DATABASE '{target}' AS conv KEY {key}")).execute(&mut src).await?;
        sqlx::query("SELECT sqlcipher_export('conv')").execute(&mut src).await?;
        let version: i64 = sqlx::query_scalar("PRAGMA main.user_version").fetch_one(&mut src).await?;
        sqlx::query(&format!("PRAGMA conv.user_version = {version}")).execute(&mut src).await?;
        sqlx::query("DETACH DATABASE conv").execute(&mut src).await?;
        src.close().await?;
    }
    // Gegenprobe, dann ersetzen
    {
        let mut check = options(&tmp, vault, to_encrypted)?.journal_mode(SqliteJournalMode::Delete).connect().await?;
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM documents").fetch_one(&mut check).await.context("Gegenprobe der neuen Datenbank fehlgeschlagen")?;
        check.close().await?;
        println!("  Datenbank umgewandelt ({n} Dokumente)");
    }
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, path)?;
    for ext in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(path.with_extension(ext));
    }
    // Alte, unverschlüsselte Datenbank (inkl. gelöschter Reste darin) und Protokoll überschreiben
    for (f, len) in old.iter_mut() {
        crate::crypto::wipe_handle(f, *len)?;
    }
    Ok(())
}

/// Sperre auf das Datenverzeichnis: Dienst und Umstellung dürfen nie gleichzeitig laufen.
pub fn lock(data_dir: &Path) -> Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join(".lock"))?;
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        bail!("NexoraVault läuft gerade (Datenverzeichnis gesperrt). Bitte zuerst stoppen: systemctl stop nexoravault");
    }
    Ok(f)
}
