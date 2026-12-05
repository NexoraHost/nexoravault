//! Lesbarer Ablage-Ordner – „Speicherpfade“ wie in Paperless.
//!
//! Intern liegen die Dateien unter neutralen Namen (und auf Wunsch verschlüsselt). Für Bereiche,
//! deren Besitzer es einschaltet, hält NexoraVault zusätzlich einen Ordner mit sprechenden
//! Namen aktuell, z. B. `Privat/Stadtwerke/2025/Stromrechnung März.pdf` – zum Durchklicken
//! am PC oder als Netzlaufwerk. Es werden harte Verknüpfungen angelegt (kein zusätzlicher
//! Speicherplatz); liegt der Ordner auf einem anderen Laufwerk, werden Kopien angelegt.
//!
//! Nur ohne Verschlüsselung: Sonst lägen die Dokumente dort ja doch lesbar auf der Platte.
//! Angefasst werden ausschließlich Dateien, die NexoraVault selbst dort angelegt hat.

use crate::{
    crypto::{FileMode, Vault},
    state::AppState,
    storage::{self, Variant},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

pub const DEFAULT_TEMPLATE: &str = "{correspondent}/{created_year}/{title}";

/// Platzhalter (Paperless-Namen und deutsche Kurzformen) → Feld
const FIELDS: &[(&str, &str)] = &[
    ("title", "title"),
    ("titel", "title"),
    ("correspondent", "correspondent"),
    ("absender", "correspondent"),
    ("document_type", "document_type"),
    ("art", "document_type"),
    ("created", "created"),
    ("datum", "created"),
    ("created_year", "created_year"),
    ("jahr", "created_year"),
    ("created_month", "created_month"),
    ("monat", "created_month"),
    ("created_day", "created_day"),
    ("added_year", "added_year"),
    ("added_month", "added_month"),
    ("added_day", "added_day"),
    ("tag_list", "tag_list"),
    ("schlagwoerter", "tag_list"),
    ("schlagwörter", "tag_list"),
    ("original_name", "original_name"),
    ("dateiname", "original_name"),
    ("space", "space"),
    ("bereich", "space"),
];

/// Ein Stück der Vorlage: fester Text oder Platzhalter
#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Field(&'static str),
}

/// Vorlage zerlegen. Versteht `{title}` und die neue Paperless-Schreibweise `{{ title }}`.
fn parse(template: &str) -> Result<Vec<Vec<Part>>, String> {
    let t = template.replace("{{", "{").replace("}}", "}");
    let segments: Vec<&str> = t.split(['/', '\\']).map(str::trim).filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Err("Die Vorlage ist leer".into());
    }
    if segments.len() > 8 {
        return Err("Höchstens 8 Ordnerebenen".into());
    }
    let mut out = Vec::new();
    for seg in segments {
        let mut parts = Vec::new();
        let mut rest = seg;
        while let Some(start) = rest.find('{') {
            if start > 0 {
                parts.push(Part::Text(rest[..start].to_string()));
            }
            let after = &rest[start + 1..];
            let end = after.find('}').ok_or("Eine geschweifte Klammer { wird nicht geschlossen")?;
            let key = after[..end].trim().to_lowercase();
            let field = FIELDS.iter().find(|(k, _)| *k == key).map(|(_, f)| *f).ok_or_else(|| format!("Unbekannter Platzhalter {{{key}}}"))?;
            parts.push(Part::Field(field));
            rest = &after[end + 1..];
        }
        if rest.contains('}') {
            return Err("Eine geschweifte Klammer } steht allein".into());
        }
        if !rest.is_empty() {
            parts.push(Part::Text(rest.to_string()));
        }
        out.push(parts);
    }
    Ok(out)
}

/// Vorlage prüfen (beim Speichern).
pub fn validate(template: &str) -> Result<(), String> {
    if template.chars().count() > 300 {
        return Err("Die Vorlage ist zu lang (höchstens 300 Zeichen)".into());
    }
    let parsed = parse(template)?;
    if !parsed.last().is_some_and(|p| p.iter().any(|x| matches!(x, Part::Field(_)))) {
        return Err("Der Dateiname (letzter Teil) braucht einen Platzhalter, z. B. {title} – sonst hätten alle Dateien denselben Namen".into());
    }
    Ok(())
}

/// Ordner- oder Dateiname gefahrlos machen (auch für Windows-Freigaben).
fn sanitize(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let flat = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = flat.trim_matches(|c: char| c == '.' || c == ' ').chars().take(100).collect();
    let trimmed = trimmed.trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() { "_".into() } else { trimmed }
}

/// Angaben eines Dokuments für die Vorlage
#[derive(Default, Clone)]
pub struct Doc {
    pub title: String,
    pub correspondent: Option<String>,
    pub doc_type: Option<String>,
    pub doc_date: Option<String>,
    pub added_at: String,
    pub tags: Option<String>,
    pub original_name: String,
    pub mime: String,
    pub space: String,
}

fn value(d: &Doc, field: &str) -> String {
    let created = d.doc_date.clone().filter(|x| x.len() >= 10).unwrap_or_else(|| d.added_at.chars().take(10).collect());
    let part = |s: &str, a: usize, b: usize| s.get(a..b).unwrap_or("").to_string();
    match field {
        "title" => d.title.clone(),
        "correspondent" => d.correspondent.clone().unwrap_or_else(|| "Ohne Absender".into()),
        "document_type" => d.doc_type.clone().unwrap_or_else(|| "Ohne Art".into()),
        "created" => created,
        "created_year" => part(&created, 0, 4),
        "created_month" => part(&created, 5, 7),
        "created_day" => part(&created, 8, 10),
        "added_year" => part(&d.added_at, 0, 4),
        "added_month" => part(&d.added_at, 5, 7),
        "added_day" => part(&d.added_at, 8, 10),
        "tag_list" => d.tags.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "Ohne Tag".into()),
        "original_name" => Path::new(&d.original_name).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string(),
        "space" => d.space.clone(),
        _ => String::new(),
    }
}

fn extension(d: &Doc) -> String {
    let ext = Path::new(&d.original_name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !ext.is_empty() && ext.len() <= 8 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return ext;
    }
    match d.mime.as_str() {
        "application/pdf" => "pdf",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "text/plain" => "txt",
        _ => "bin",
    }
    .into()
}

/// Relativer Pfad (mit `/`) ohne Endung, z. B. `Stadtwerke/2025/Stromrechnung`.
pub fn render(template: &str, d: &Doc) -> String {
    let parsed = parse(template).or_else(|_| parse(DEFAULT_TEMPLATE)).expect("Standardvorlage gültig");
    parsed
        .iter()
        .map(|seg| {
            let s: String = seg
                .iter()
                .map(|p| match p {
                    Part::Text(t) => t.clone(),
                    Part::Field(f) => value(d, f),
                })
                .collect();
            sanitize(&s)
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Ordner eines Dokuments ohne Dateinamen, z. B. `["Stadtwerke München", "2025"]` –
/// für die Ordner-Ansicht in der Oberfläche (geht auch verschlüsselt, es sind nur Angaben).
pub fn folders(template: &str, d: &Doc) -> Vec<String> {
    let mut parts: Vec<String> = render(template, d).split('/').map(String::from).collect();
    parts.pop();
    parts
}

/// Beispiel für die Vorschau im Editor
pub fn example(template: &str) -> Result<String, String> {
    validate(template)?;
    let d = Doc {
        title: "Stromrechnung März".into(),
        correspondent: Some("Stadtwerke München".into()),
        doc_type: Some("Rechnung".into()),
        doc_date: Some("2025-03-14".into()),
        added_at: "2025-03-16T09:30:00Z".into(),
        tags: Some("Strom, Haus".into()),
        original_name: "scan_0042.pdf".into(),
        mime: "application/pdf".into(),
        space: "Privat".into(),
    };
    Ok(format!("{}/{}.pdf", sanitize(&d.space), render(template, &d)))
}

/// Ist der Ablage-Ordner gerade möglich? (nur ohne Verschlüsselung)
pub fn available(state: &AppState) -> bool {
    state.vault.mode == FileMode::Plain
}

/// Abgleich anstoßen (nach Änderungen an Dokumenten, Absendern, Bereichen …)
pub fn touch(state: &AppState) {
    state.mirror.notify_one();
}

pub async fn run(state: AppState) {
    tokio::time::sleep(Duration::from_secs(15)).await;
    loop {
        if let Err(e) = sync(&state).await {
            tracing::warn!("Ablage-Ordner: {e:#}");
        }
        tokio::select! {
            _ = state.mirror.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
        }
        // Viele Änderungen kurz hintereinander (Import) gemeinsam abgleichen
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

type Row = (String, String, String, String, Option<String>, Option<String>, Option<String>, String, String, String, Option<String>);

pub async fn sync(state: &AppState) -> anyhow::Result<()> {
    let root = state.cfg.mirror_dir.clone();
    let existing: Vec<(String, String)> = sqlx::query_as("SELECT document_id, path FROM mirror_files").fetch_all(&state.db).await?;
    if !available(state) {
        if existing.is_empty() {
            return Ok(());
        }
        // Verschlüsselung wurde eingeschaltet: lesbare Kopien gründlich entfernen
        let files: Vec<PathBuf> = existing.iter().map(|(_, p)| root.join(p)).collect();
        let root2 = root.clone();
        tokio::task::spawn_blocking(move || {
            for f in &files {
                if f.exists() {
                    let _ = crate::crypto::wipe_file(f);
                    let _ = std::fs::remove_file(f);
                }
            }
            prune_empty(&root2, &root2);
        })
        .await?;
        sqlx::query("DELETE FROM mirror_files").execute(&state.db).await?;
        tracing::info!("Ablage-Ordner geleert (Verschlüsselung ist an)");
        return Ok(());
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.id, s.name, COALESCE(sp.path, s.mirror_template), d.title, c.name, t.name, d.doc_date, d.added_at, d.original_name, d.mime,
                (SELECT group_concat(name, ', ') FROM (SELECT tg.name FROM document_tags x JOIN tags tg ON tg.id = x.tag_id WHERE x.document_id = d.id ORDER BY tg.name COLLATE NOCASE))
         FROM documents d JOIN spaces s ON s.id = d.space_id
         LEFT JOIN storage_paths sp ON sp.id = d.storage_path_id
         LEFT JOIN correspondents c ON c.id = d.correspondent_id
         LEFT JOIN doc_types t ON t.id = d.doc_type_id
         WHERE s.mirror = 1 ORDER BY d.added_at, d.id",
    )
    .fetch_all(&state.db)
    .await?;
    if rows.is_empty() && existing.is_empty() {
        return Ok(());
    }

    // Gewünschte Pfade berechnen; gleiche Namen bekommen „ (2)“ usw. (ohne Rücksicht auf
    // Groß-/Kleinschreibung, damit es auch auf Windows-Freigaben eindeutig ist)
    let mut wanted: Vec<(String, String)> = Vec::with_capacity(rows.len());
    let mut taken: HashSet<String> = HashSet::new();
    for (id, space, template, title, corr, ty, date, added, orig, mime, tags) in rows {
        let d = Doc { title, correspondent: corr, doc_type: ty, doc_date: date, added_at: added, tags, original_name: orig, mime, space };
        let base = format!("{}/{}", sanitize(&d.space), render(&template, &d));
        let ext = extension(&d);
        let mut rel = format!("{base}.{ext}");
        let mut n = 2;
        while !taken.insert(rel.to_lowercase()) {
            rel = format!("{base} ({n}).{ext}");
            n += 1;
        }
        wanted.push((id, rel));
    }
    let want_map: HashMap<&str, &str> = wanted.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();

    // 1. Überholte Dateien entfernen (Dokument weg, umbenannt, Bereich ausgeschaltet)
    let mut removed = Vec::new();
    for (id, path) in &existing {
        if want_map.get(id.as_str()) != Some(&path.as_str()) {
            removed.push((id.clone(), root.join(path)));
        }
    }
    // 2. Fehlende anlegen
    let have: HashMap<&str, &str> = existing.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut todo = Vec::new();
    for (id, rel) in &wanted {
        let ok = have.get(id.as_str()) == Some(&rel.as_str()) && root.join(rel).exists();
        if !ok {
            todo.push((id.clone(), rel.clone()));
        }
    }
    if removed.is_empty() && todo.is_empty() {
        return Ok(());
    }
    let mut placed: Vec<(String, String)> = Vec::new();
    {
        let removed_files: Vec<PathBuf> = removed.iter().map(|(_, p)| p.clone()).collect();
        tokio::task::spawn_blocking(move || {
            for f in removed_files {
                let _ = std::fs::remove_file(f);
            }
        })
        .await?;
    }
    for (id, rel) in todo {
        match place(state, &root, &id, &rel).await {
            Ok(actual) => placed.push((id, actual)),
            Err(e) => tracing::warn!("Ablage-Ordner {rel}: {e:#}"),
        }
    }
    let root2 = root.clone();
    tokio::task::spawn_blocking(move || prune_empty(&root2, &root2)).await?;

    let mut tx = state.db.begin().await?;
    for (id, _) in &removed {
        sqlx::query("DELETE FROM mirror_files WHERE document_id = ?").bind(id).execute(&mut *tx).await?;
    }
    for (id, rel) in &placed {
        sqlx::query("DELETE FROM mirror_files WHERE document_id = ? OR path = ?").bind(id).bind(rel).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO mirror_files (document_id, path) VALUES (?, ?)").bind(id).bind(rel).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    tracing::info!("Ablage-Ordner: {} angelegt, {} entfernt", placed.len(), removed.len());
    Ok(())
}

/// Datei im Ablage-Ordner anlegen; liefert den tatsächlichen relativen Pfad.
async fn place(state: &AppState, root: &Path, id: &str, rel: &str) -> anyhow::Result<String> {
    let src = storage::path(state, id, Variant::Original)?;
    // Eine fremde Datei am Zielort bleibt unangetastet → anderen Namen nehmen
    let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, "bin"));
    let mut rel = rel.to_string();
    let mut n = 2;
    while root.join(&rel).exists() {
        rel = format!("{stem} ({n}).{ext}");
        n += 1;
    }
    let dst = root.join(&rel);
    let parent = dst.parent().expect("Zielordner").to_path_buf();
    // Noch verschlüsselte Altdatei? Dann entschlüsselt kopieren statt verknüpfen.
    let sealed = {
        use std::io::Read;
        let mut head = [0u8; 6];
        std::fs::File::open(&src).and_then(|mut f| f.read_exact(&mut head)).map(|_| Vault::is_sealed(&head)).unwrap_or(false)
    };
    let linked = if sealed {
        false
    } else {
        let (s, d, p) = (src.clone(), dst.clone(), parent.clone());
        tokio::task::spawn_blocking(move || std::fs::create_dir_all(&p).and_then(|_| std::fs::hard_link(&s, &d)).is_ok()).await?
    };
    if !linked {
        let data = storage::read(state, id, Variant::Original).await?;
        tokio::fs::create_dir_all(&parent).await?;
        let tmp = dst.with_extension("nv-tmp");
        tokio::fs::write(&tmp, data).await?;
        tokio::fs::rename(&tmp, &dst).await?;
    }
    Ok(rel)
}

/// Leere Ordner entfernen (nicht den Ablage-Ordner selbst)
fn prune_empty(dir: &Path, root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let mut empty = true;
    for e in entries.flatten() {
        let p = e.path();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !(is_dir && prune_empty(&p, root)) {
            empty = false;
        }
    }
    if empty && dir != root {
        return std::fs::remove_dir(dir).is_ok();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc {
            title: "Rechnung: März/April?".into(),
            correspondent: Some("Stadtwerke München".into()),
            doc_type: None,
            doc_date: Some("2025-03-14".into()),
            added_at: "2025-04-01T10:00:00Z".into(),
            tags: None,
            original_name: "scan.PDF".into(),
            mime: "application/pdf".into(),
            space: "Privat".into(),
        }
    }

    #[test]
    fn templates() {
        assert_eq!(render(DEFAULT_TEMPLATE, &doc()), "Stadtwerke München/2025/Rechnung_ März_April_");
        assert_eq!(render("{{ document_type }}/{jahr}-{monat} {titel}", &doc()), "Ohne Art/2025-03 Rechnung_ März_April_");
        assert_eq!(render("../../etc/{title}", &doc()), "_/_/etc/Rechnung_ März_April_");
        assert_eq!(extension(&doc()), "pdf");
        assert!(validate("{correspondent}/{unbekannt}").unwrap_err().contains("unbekannt"));
        assert!(validate("{correspondent}/fest").is_err(), "Dateiname ohne Platzhalter");
        assert!(validate("{title").is_err());
        assert!(validate("a/b/c/d/e/f/g/h/{title}").is_err());
        assert_eq!(example("{bereich}/{title}").unwrap(), "Privat/Privat/Stromrechnung März.pdf");
    }
}
