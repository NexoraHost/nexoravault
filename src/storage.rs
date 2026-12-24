//! Verschlüsselte Ablage der Dateien: `<data>/files/<xx>/<dokument-id>.<variante>`.
//!
//! Varianten: `orig` (Original), `archive` (durchsuchbares PDF nach Texterkennung), `thumb` (Vorschaubild).

use crate::state::AppState;
use anyhow::{Context, Result};
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Original,
    Archive,
    Thumb,
}

impl Variant {
    fn ext(self) -> &'static str {
        match self {
            Variant::Original => "orig",
            Variant::Archive => "archive",
            Variant::Thumb => "thumb",
        }
    }
}

/// Wird bei der Verschlüsselung mitgeprüft (Datei gehört genau zu diesem Dokument und dieser Variante).
fn context(id: &str, v: Variant) -> String {
    format!("{id}.{}", v.ext())
}

fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

pub fn path(state: &AppState, id: &str, v: Variant) -> Result<PathBuf> {
    anyhow::ensure!(valid_id(id), "ungültige Dokument-ID");
    // UUIDv7 beginnt mit der Zeit – die letzten Zeichen verteilen besser auf Unterordner.
    let shard = &id[id.len() - 2..];
    Ok(state.cfg.data_dir.join("files").join(shard).join(format!("{id}.{}", v.ext())))
}

pub async fn write(state: &AppState, id: &str, v: Variant, data: &[u8]) -> Result<()> {
    let p = path(state, id, v)?;
    let sealed = state.vault.seal(data, context(id, v).as_bytes())?;
    tokio::fs::create_dir_all(p.parent().expect("Unterordner")).await?;
    // Erst in eine Temp-Datei, dann umbenennen – nie halbe Dateien.
    let tmp = p.with_extension(format!("{}.tmp", v.ext()));
    tokio::fs::write(&tmp, sealed).await.with_context(|| format!("{} nicht schreibbar", tmp.display()))?;
    tokio::fs::rename(&tmp, &p).await?;
    Ok(())
}

pub async fn read(state: &AppState, id: &str, v: Variant) -> Result<Vec<u8>> {
    let p = path(state, id, v)?;
    let sealed = tokio::fs::read(&p).await.with_context(|| format!("{} fehlt", p.display()))?;
    let vault = state.vault.clone();
    let ctx = context(id, v);
    tokio::task::spawn_blocking(move || vault.open_owned(sealed, ctx.as_bytes())).await?
}

/// Größe der gespeicherten Datei, ohne sie zu lesen (0, wenn sie fehlt)
pub async fn stored_size(state: &AppState, id: &str, v: Variant) -> u64 {
    match path(state, id, v) {
        Ok(p) => tokio::fs::metadata(p).await.map_or(0, |m| m.len()),
        Err(_) => 0,
    }
}

/// Dokumente, deren Dateien schon liegen, die aber noch nicht in der Datenbank stehen.
static ARRIVING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Solange dieser Wert lebt, lässt das Aufräumen die Dateien des neuen Dokuments in Ruhe.
pub struct Arriving(String);

pub fn arriving(id: &str) -> Arriving {
    ARRIVING.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string());
    Arriving(id.to_string())
}

impl Drop for Arriving {
    fn drop(&mut self) {
        ARRIVING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

pub async fn remove_all(state: &AppState, id: &str) {
    for v in [Variant::Original, Variant::Archive, Variant::Thumb] {
        if let Ok(p) = path(state, id, v) {
            let _ = tokio::fs::remove_file(p).await;
        }
    }
}

/// Dateien im alten Format (ohne Bindung an das Dokument) einmalig neu verschlüsseln.
/// Erst danach wird das alte Format abgelehnt.
pub async fn upgrade_legacy(state: &AppState) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM documents").fetch_all(&state.db).await?;
    let mut upgraded = 0;
    for id in ids {
        for v in [Variant::Original, Variant::Archive, Variant::Thumb] {
            let p = path(state, &id, v)?;
            let mut head = [0u8; 6];
            let is_legacy = match std::fs::File::open(&p) {
                Ok(mut f) => {
                    use std::io::Read;
                    f.read_exact(&mut head).is_ok() && crate::crypto::is_legacy_file(&head)
                }
                Err(_) => false,
            };
            if is_legacy {
                // Eine unlesbare Datei darf den Start nicht verhindern. Ohne Verschlüsselung kann sie
                // auch einfach so hochgeladen worden sein – dann bleibt sie, wie sie ist.
                match read(state, &id, v).await {
                    Ok(data) if state.vault.mode == crate::crypto::FileMode::Plain && crate::crypto::is_legacy_file(&data) => {}
                    Ok(data) => {
                        write(state, &id, v, &data).await?;
                        upgraded += 1;
                    }
                    Err(e) => tracing::error!("{} nicht lesbar, wird übersprungen: {e:#}", p.display()),
                }
            }
        }
    }
    if upgraded > 0 {
        tracing::info!("{upgraded} Dateien ins neue Format umgeschlüsselt");
    }
    crate::crypto::forbid_legacy_files();
    Ok(())
}

/// Entfernt Dateien ohne zugehöriges Dokument (z. B. nach Löschen eines ganzen Bereichs).
///
/// Reihenfolge ist wichtig: Datei gesehen → gerade im Ankommen? → in der Datenbank? Ein neues
/// Dokument meldet sich an, bevor es schreibt, und ab, nachdem es in der Datenbank steht – so
/// wird nie die Datei eines laufenden Uploads für verwaist gehalten.
pub async fn collect_garbage(state: &AppState) {
    // Nacheinander: Viele gelöschte Bereiche sollen nicht viele Durchläufe gleichzeitig auslösen
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let root = state.cfg.data_dir.join("files");
    let Ok(mut shards) = tokio::fs::read_dir(&root).await else { return };
    let mut removed = 0;
    while let Ok(Some(shard)) = shards.next_entry().await {
        let Ok(mut dir) = tokio::fs::read_dir(shard.path()).await else { continue };
        let mut files = Vec::new();
        while let Ok(Some(f)) = dir.next_entry().await {
            let name = f.file_name().to_string_lossy().to_string();
            if let Some((id, _)) = name.split_once('.') {
                files.push((id.to_string(), f.path()));
            }
        }
        {
            let arriving = ARRIVING.lock().unwrap_or_else(|e| e.into_inner());
            files.retain(|(id, _)| !arriving.contains(id));
        }
        for chunk in files.chunks(300) {
            let mut q = sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT id FROM documents WHERE id IN (");
            let mut sep = q.separated(", ");
            for (id, _) in chunk {
                sep.push_bind(id);
            }
            q.push(")");
            let Ok(known) = q.build_query_scalar::<String>().fetch_all(&state.db).await else { continue };
            let known: HashSet<String> = known.into_iter().collect();
            for (_, path) in chunk.iter().filter(|(id, _)| !known.contains(id)) {
                let _ = tokio::fs::remove_file(path).await;
                removed += 1;
            }
        }
    }
    if removed > 0 {
        tracing::info!("{removed} verwaiste Dateien entfernt");
    }
}
