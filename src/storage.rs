//! Verschlüsselte Ablage der Dateien: `<data>/files/<xx>/<dokument-id>.<variante>`.
//!
//! Varianten: `orig` (Original), `archive` (durchsuchbares PDF nach Texterkennung), `thumb` (Vorschaubild).

use crate::state::AppState;
use anyhow::{Context, Result};
use std::path::PathBuf;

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
    tokio::task::spawn_blocking(move || vault.open(&sealed, ctx.as_bytes())).await?
}

pub async fn remove_all(state: &AppState, id: &str) {
    for v in [Variant::Original, Variant::Archive, Variant::Thumb] {
        if let Ok(p) = path(state, id, v) {
            let _ = tokio::fs::remove_file(p).await;
        }
    }
}

/// Entfernt Dateien ohne zugehöriges Dokument (z. B. nach Löschen eines ganzen Bereichs).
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
                let data = read(state, &id, v).await.with_context(|| format!("{} nicht lesbar", p.display()))?;
                write(state, &id, v, &data).await?;
                upgraded += 1;
            }
        }
    }
    if upgraded > 0 {
        tracing::info!("{upgraded} Dateien ins neue Format umgeschlüsselt");
    }
    crate::crypto::forbid_legacy_files();
    Ok(())
}

pub async fn collect_garbage(state: &AppState) {
    let root = state.cfg.data_dir.join("files");
    let Ok(mut shards) = tokio::fs::read_dir(&root).await else { return };
    let mut removed = 0;
    while let Ok(Some(shard)) = shards.next_entry().await {
        let Ok(mut files) = tokio::fs::read_dir(shard.path()).await else { continue };
        while let Ok(Some(f)) = files.next_entry().await {
            let name = f.file_name().to_string_lossy().to_string();
            let Some((id, _)) = name.split_once('.') else { continue };
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?)").bind(id).fetch_one(&state.db).await.unwrap_or(true);
            if !exists {
                let _ = tokio::fs::remove_file(f.path()).await;
                removed += 1;
            }
        }
    }
    if removed > 0 {
        tracing::info!("{removed} verwaiste Dateien entfernt");
    }
}
