//! Scanner-Ordner: Der Scanner (oder jedes andere Gerät) legt Dateien in einen Ordner auf dem
//! Server – NexoraVault holt sie ab, legt sie als Dokument an und entfernt sie aus dem Ordner.
//!
//! - Ein- und ausschaltbar (Einstellungen → Funktionen, `scanner`).
//! - Jede Person hat ihren eigenen Unterordner (`<Scanner-Ordner>/<Benutzername>/`) und legt selbst
//!   fest, in welchen ihrer Bereiche die Scans gehen – Dateien landen nie bei jemand anderem.
//! - Dateien direkt im Hauptordner gehen an die Person, die das als Administrator für sich
//!   eingestellt hat (praktisch, weil viele Scanner nur in den Hauptordner speichern können).
//! - Abgeholt wird erst, wenn die Datei fertig geschrieben ist (Größe und Zeit unverändert).
//! - Was nicht übernommen werden kann, wandert nach `fehler/` (mit Grund in einer .txt-Datei).
//!
//! Wie der Ordner ins Netz kommt (Windows-Netzwerkordner/SMB, Docker-Volume …), regelt die
//! Installation – siehe README.

use crate::{
    auth::{require_space, CurrentUser, Role},
    documents::{ingest, Ingested, NewDoc},
    error::{bad, ApiResult},
    state::{now, AppState},
};
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Höchstens so viele Dateien je Ordner und Durchgang (der Rest kommt beim nächsten Mal)
const PER_ROUND: usize = 20;
/// Größte Datei, die übernommen wird
const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// So lange muss eine Datei unverändert sein, bevor sie abgeholt wird
const SETTLE: Duration = Duration::from_secs(5);
const ERRORS: &str = "fehler";

/// Hauptordner: `NV_SCANNER_DIR`, sonst `<Datenverzeichnis>/scanner`
pub fn dir(state: &AppState) -> PathBuf {
    match std::env::var_os("NV_SCANNER_DIR") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => state.cfg.data_dir.join("scanner"),
    }
}

#[derive(sqlx::FromRow, Clone)]
struct Target {
    user_id: String,
    folder: String,
    space_id: String,
    main: bool,
    tag_ids: String,
}

/// Ordnername aus dem Benutzernamen: nur Buchstaben, Ziffern, Punkt, Minus, Unterstrich
fn folder_name(username: &str) -> String {
    let s: String = username
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect::<String>()
        .trim_matches('.')
        .chars()
        .take(40)
        .collect();
    if s.is_empty() || s.eq_ignore_ascii_case(ERRORS) { format!("nutzer_{s}") } else { s }
}

/// Temporäre oder versteckte Dateien, die Scanner/Betriebssysteme anlegen
fn ignored(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with('.') || n.starts_with('~') || n.ends_with(".tmp") || n.ends_with(".part") || n.ends_with(".crdownload") || n == "thumbs.db" || n == "desktop.ini" || n.ends_with(".txt")
}

// ---------------------------------------------------------------- API

pub async fn get(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let enabled = crate::features::load(&state).await.scanner;
    let mine: Option<(String, String, bool, bool, String, Option<String>, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT folder, space_id, enabled, main, tag_ids, last_file, last_at, last_error, imported FROM scanner_users WHERE user_id = ?",
    )
    .bind(&user.id)
    .fetch_optional(&state.db)
    .await?;
    let main_taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM scanner_users WHERE main = 1 AND enabled = 1 AND user_id <> ?)").bind(&user.id).fetch_one(&state.db).await?;
    Ok(Json(json!({
        "feature": enabled,
        // Den Pfad auf dem Server sehen nur Administratoren
        "dir": if user.is_admin { dir(&state).display().to_string() } else { String::new() },
        "suggested_folder": folder_name(&user.username),
        "main_taken": main_taken,
        "docker": std::env::var("NV_DOCKER").is_ok() || Path::new("/.dockerenv").exists(),
        "mine": mine.map(|(folder, space_id, enabled, main, tags, last_file, last_at, last_error, imported)| json!({
            "folder": folder, "space_id": space_id, "enabled": enabled, "main": main,
            "tag_ids": tags.split(',').filter(|t| !t.is_empty()).collect::<Vec<_>>(),
            "last_file": last_file, "last_at": last_at, "last_error": last_error, "imported": imported,
        })),
    })))
}

#[derive(Deserialize)]
pub struct Body {
    enabled: bool,
    space_id: String,
    #[serde(default)]
    tag_ids: Vec<String>,
    /// Dateien im Hauptordner gehören mir (nur Administratoren)
    #[serde(default)]
    main: bool,
}

pub async fn put(State(state): State<AppState>, user: CurrentUser, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    if !crate::features::load(&state).await.scanner {
        return Err(bad("Der Scanner-Ordner ist ausgeschaltet (Einstellungen → Funktionen)"));
    }
    // Nur in Bereiche, in denen man bearbeiten darf
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    if b.tag_ids.len() > 20 {
        return Err(bad("Höchstens 20 Tags"));
    }
    for t in &b.tag_ids {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tags WHERE id = ? AND space_id = ?)").bind(t).bind(&b.space_id).fetch_one(&state.db).await?;
        if !ok {
            return Err(bad("Ein Tag gehört nicht zum gewählten Bereich"));
        }
    }
    if b.main && !user.is_admin {
        return Err(bad("Den Hauptordner kann nur ein Administrator für sich einstellen"));
    }
    let existing: Option<String> = sqlx::query_scalar("SELECT folder FROM scanner_users WHERE user_id = ?").bind(&user.id).fetch_optional(&state.db).await?;
    let folder = match existing {
        Some(f) => f,
        None => {
            // Eindeutiger Ordnername (Groß-/Kleinschreibung egal – Windows unterscheidet sie nicht)
            let base = folder_name(&user.username);
            let mut name = base.clone();
            let mut n = 2;
            while sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM scanner_users WHERE folder = ? COLLATE NOCASE)").bind(&name).fetch_one(&state.db).await? {
                name = format!("{base}-{n}");
                n += 1;
            }
            name
        }
    };
    let mut tx = state.db.begin().await?;
    if b.main {
        sqlx::query("UPDATE scanner_users SET main = 0 WHERE user_id <> ?").bind(&user.id).execute(&mut *tx).await?;
    }
    sqlx::query(
        "INSERT INTO scanner_users (user_id, folder, space_id, enabled, main, tag_ids, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET space_id = excluded.space_id, enabled = excluded.enabled, main = excluded.main, tag_ids = excluded.tag_ids, last_error = ''",
    )
    .bind(&user.id)
    .bind(&folder)
    .bind(&b.space_id)
    .bind(b.enabled)
    .bind(b.main && b.enabled)
    .bind(b.tag_ids.join(","))
    .bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if b.enabled {
        let _ = std::fs::create_dir_all(dir(&state).join(&folder));
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&b.space_id), "scanner.settings", &folder, if b.enabled { "an" } else { "aus" }).await;
    Ok(Json(json!({"ok": true, "folder": folder})))
}

// ---------------------------------------------------------------- Abholen

/// Hintergrund: alle paar Sekunden in die Ordner sehen
pub async fn run(state: AppState) {
    // Größe + Änderungszeit beim letzten Blick: erst abholen, wenn sich nichts mehr tut
    let mut seen: HashMap<PathBuf, (u64, SystemTime)> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if !crate::features::load(&state).await.scanner {
            seen.clear();
            continue;
        }
        if let Err(e) = round(&state, &mut seen).await {
            tracing::warn!("Scanner-Ordner: {e:#}");
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }
}

/// Ist `p` ein echter Ordner (keine Verknüpfung) direkt unter `root`?
/// Schützt davor, dass jemand über den Netzwerkordner eine Verknüpfung z. B. auf das
/// Datenverzeichnis anlegt und NexoraVault so fremde Dateien abholen (und löschen) lässt.
async fn safe_dir(root: &Path, p: &Path) -> bool {
    let Ok(meta) = tokio::fs::symlink_metadata(p).await else { return false };
    if !meta.file_type().is_dir() {
        return false;
    }
    match (tokio::fs::canonicalize(root).await, tokio::fs::canonicalize(p).await) {
        (Ok(r), Ok(c)) => c == r || c.parent() == Some(r.as_path()),
        _ => false,
    }
}

async fn round(state: &AppState, seen: &mut HashMap<PathBuf, (u64, SystemTime)>) -> anyhow::Result<()> {
    let root = dir(state);
    tokio::fs::create_dir_all(&root).await?;
    // Der Hauptordner selbst darf keine Verknüpfung sein
    if !tokio::fs::symlink_metadata(&root).await?.file_type().is_dir() {
        anyhow::bail!("{} ist kein echter Ordner (Verknüpfung?) – wird aus Sicherheitsgründen nicht gelesen", root.display());
    }
    let targets: Vec<Target> = sqlx::query_as("SELECT user_id, folder, space_id, main, tag_ids FROM scanner_users WHERE enabled = 1").fetch_all(&state.db).await?;
    let mut still = HashMap::new();
    for t in &targets {
        let own = root.join(&t.folder);
        if tokio::fs::symlink_metadata(&own).await.is_err() {
            let _ = tokio::fs::create_dir(&own).await;
        }
        if !safe_dir(&root, &own).await {
            let msg = format!("Der Ordner „{}“ ist eine Verknüpfung oder kein Ordner – aus Sicherheitsgründen ignoriert. Bitte löschen, er wird neu angelegt.", t.folder);
            let _ = sqlx::query("UPDATE scanner_users SET last_error = ? WHERE user_id = ?").bind(&msg).bind(&t.user_id).execute(&state.db).await;
            continue;
        }
        let mut dirs = vec![own];
        if t.main {
            dirs.push(root.clone());
        }
        for d in dirs {
            for (path, size, mtime) in ready_files(&d).await.into_iter().take(PER_ROUND) {
                let prev = seen.get(&path).copied();
                still.insert(path.clone(), (size, mtime));
                let settled = prev == Some((size, mtime)) && mtime.elapsed().unwrap_or_default() >= SETTLE;
                if settled {
                    take(state, t, &d, &path, size).await;
                    still.remove(&path);
                }
            }
        }
    }
    *seen = still;
    Ok(())
}

/// Normale Dateien eines Ordners (keine Unterordner, keine Verknüpfungen, keine Temp-Dateien)
async fn ready_files(d: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(d).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().to_string();
        if ignored(&name) {
            continue;
        }
        // symlink_metadata: Verknüpfungen nicht folgen (niemand soll so fremde Dateien einschleusen)
        let Ok(meta) = tokio::fs::symlink_metadata(e.path()).await else { continue };
        if !meta.file_type().is_file() {
            continue;
        }
        out.push((e.path(), meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
    }
    out
}

async fn take(state: &AppState, t: &Target, d: &Path, path: &Path, size: u64) {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match import(state, t, path, &name, size).await {
        Ok(created) => {
            let _ = tokio::fs::remove_file(path).await;
            let _ = sqlx::query("UPDATE scanner_users SET last_file = ?, last_at = ?, last_error = '', imported = imported + ? WHERE user_id = ?")
                .bind(&name)
                .bind(now())
                .bind(created as i64)
                .bind(&t.user_id)
                .execute(&state.db)
                .await;
        }
        Err(reason) => {
            tracing::warn!("Scanner-Ordner: {name}: {reason}");
            // In „fehler/“ verschieben, damit es nicht immer wieder versucht wird –
            // aber nur, wenn „fehler“ ein echter Ordner ist (keine Verknüpfung nach außen)
            let errors = d.join(ERRORS);
            if tokio::fs::symlink_metadata(&errors).await.is_err() {
                let _ = tokio::fs::create_dir(&errors).await;
            }
            let is_dir = tokio::fs::symlink_metadata(&errors).await.map(|m| m.file_type().is_dir()).unwrap_or(false);
            if is_dir {
                let _ = tokio::fs::rename(path, errors.join(&name)).await;
                let _ = tokio::fs::write(errors.join(format!("{name}.txt")), format!("Nicht übernommen: {reason}\n")).await;
            } else {
                // Kein sicherer Ablageort: Datei entfernen statt endlos neu zu versuchen
                let _ = tokio::fs::remove_file(path).await;
            }
            let _ = sqlx::query("UPDATE scanner_users SET last_file = ?, last_at = ?, last_error = ? WHERE user_id = ?")
                .bind(&name)
                .bind(now())
                .bind(&reason)
                .bind(&t.user_id)
                .execute(&state.db)
                .await;
        }
    }
}

/// `Ok(true)` = neu angelegt, `Ok(false)` = war schon da
async fn import(state: &AppState, t: &Target, path: &Path, name: &str, size: u64) -> Result<bool, String> {
    if size == 0 {
        return Err("Datei ist leer".into());
    }
    if size > MAX_BYTES {
        return Err("Datei größer als 200 MB".into());
    }
    // Darf die Person (noch) in diesem Bereich ablegen?
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM space_members WHERE space_id = ? AND user_id = ?")
        .bind(&t.space_id)
        .bind(&t.user_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    if !matches!(role.as_deref(), Some("owner" | "editor")) {
        return Err("keine Bearbeitungsrechte mehr im Zielbereich – bitte in den Einstellungen einen anderen Bereich wählen".into());
    }
    let data = read_no_follow(path).await.map_err(|e| format!("nicht lesbar: {e}"))?;
    let mime = crate::documents::guess_mime(name, &data);
    if !crate::mailimport::consumable(&mime) {
        return Err("Dateityp wird nicht unterstützt (PDF, Bilder, Word/Excel/LibreOffice)".into());
    }
    let tags: Vec<String> = t.tag_ids.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect();
    let meta = NewDoc { tag_ids: tags, notes: "Aus dem Scanner-Ordner".into(), source: "scanner", ..Default::default() };
    match ingest(state, &t.space_id, Some(&t.user_id), name, data, meta).await.map_err(|e| format!("{e:?}"))? {
        Ingested::Created(id) => {
            crate::audit::log(&state.db, Some(&t.user_id), Some(&t.space_id), "document.upload", &id, &format!("Scanner-Ordner: {name}")).await;
            Ok(true)
        }
        Ingested::Duplicate(_) => Ok(false),
    }
}

/// Datei lesen, ohne einer Verknüpfung zu folgen (O_NOFOLLOW) – auch wenn sie zwischen Prüfen
/// und Lesen gegen eine Verknüpfung ausgetauscht wurde.
async fn read_no_follow(path: &Path) -> std::io::Result<Vec<u8>> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(&path)?;
        if !f.metadata()?.is_file() {
            return Err(std::io::Error::other("keine normale Datei"));
        }
        let mut buf = Vec::new();
        f.by_ref().take(MAX_BYTES + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_BYTES {
            return Err(std::io::Error::other("Datei größer als 200 MB"));
        }
        Ok(buf)
    })
    .await
    .map_err(std::io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(folder_name("paul"), "paul");
        assert_eq!(folder_name("Anna Müller"), "Anna_Müller");
        assert_eq!(folder_name("../etc"), "_etc");
        assert_eq!(folder_name("fehler"), "nutzer_fehler");
        assert!(!folder_name("a/b\\c").contains(['/', '\\']));
        assert!(ignored(".DS_Store") && ignored("~scan.pdf") && ignored("scan.pdf.part") && ignored("Thumbs.db") && ignored("x.pdf.txt"));
        assert!(!ignored("Scan_001.pdf") && !ignored("IMG_2020.JPG"));
    }
}
