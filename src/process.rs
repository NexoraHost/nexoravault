//! Hintergrundverarbeitung neuer Dokumente: Text auslesen, Texterkennung (OCR) für Scans und
//! Handyfotos, Vorschaubild, Datum und Absender vorschlagen.
//!
//! Externe Programme (optional, vom Installer mitgebracht): `ocrmypdf` (+ tesseract) für die
//! Texterkennung, `pdftoppm` (poppler) für Vorschaubilder. Ohne ocrmypdf erkennt NexoraVault
//! Text direkt mit tesseract (schlanker, für kleine Geräte). Ohne Werkzeuge läuft alles weiter,
//! nur ohne Texterkennung bzw. Vorschaubild.
//!
//! Sparsam: Die Werkzeuge laufen mit niedriger Priorität (CPU und Festplatte), im Sparmodus
//! wird immer nur ein Dokument gleichzeitig bearbeitet, und auf Wunsch läuft die aufwendige
//! Texterkennung nur nachts.

use crate::{
    state::AppState,
    storage::{self, Variant},
};
use anyhow::{Context, Result};
use regex::Regex;
use serde::Serialize;
use std::{path::Path, sync::OnceLock, time::Duration};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct Tools {
    pub ocrmypdf: bool,
    pub tesseract: bool,
    pub pdftoppm: bool,
    /// Schneller und sparsamer als die eingebaute PDF-Auslese (kommt mit poppler-utils)
    pub pdftotext: bool,
}

pub fn tools() -> &'static Tools {
    static T: OnceLock<Tools> = OnceLock::new();
    T.get_or_init(|| {
        let has = |bin: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()));
        let t = Tools { ocrmypdf: has("ocrmypdf"), tesseract: has("tesseract"), pdftoppm: has("pdftoppm"), pdftotext: has("pdftotext") };
        if !t.ocrmypdf {
            tracing::warn!("ocrmypdf nicht gefunden – gescannte Dokumente werden nicht durchsuchbar");
        }
        if !t.pdftoppm {
            tracing::warn!("pdftoppm (poppler-utils) nicht gefunden – keine Vorschaubilder für PDFs");
        }
        t
    })
}

/// Höchstens so viele Dokumente gleichzeitig (auch auf großen Servern)
pub const MAX_WORKERS: usize = 4;

pub async fn run(state: AppState) {
    // Nach Absturz/Neustart: unterbrochene Dokumente erneut versuchen – aber nicht endlos,
    // sonst könnte ein einziges kaputtes Dokument den Dienst immer wieder lahmlegen.
    let _ = sqlx::query("UPDATE documents SET status = 'failed', error = 'Verarbeitung mehrfach abgebrochen – Datei ist vermutlich beschädigt' WHERE status = 'processing' AND attempts >= 3")
        .execute(&state.db)
        .await;
    let _ = sqlx::query("UPDATE documents SET status = 'pending' WHERE status = 'processing'").execute(&state.db).await;
    tools();
    for slot in 0..MAX_WORKERS {
        tokio::spawn(worker(state.clone(), slot));
    }
}

/// Ein Arbeiter holt sich das nächste Dokument aus der Warteschlange (wie bei Paperless läuft
/// alles im Hintergrund – Hochladen ist sofort fertig). Wie viele Arbeiter aktiv sind, hängt
/// vom Leistungsmodus ab und wird laufend neu gelesen.
async fn worker(state: AppState, slot: usize) {
    loop {
        let f = crate::features::load(&state).await;
        if slot >= crate::features::workers(&f) {
            let _ = tokio::time::timeout(Duration::from_secs(60), state.worker.notified()).await;
            continue;
        }
        // Atomar übernehmen: Kein Dokument wird von zwei Arbeitern gleichzeitig bearbeitet.
        // Nachts zusätzlich: Dokumente, deren Texterkennung auf die Nacht verschoben wurde.
        let night = f.ocr_night && crate::features::night_now();
        let next: Option<String> = sqlx::query_scalar(
            "UPDATE documents SET status = 'processing', attempts = attempts + 1, needs_ocr = 0
             WHERE id = (SELECT id FROM documents WHERE status = 'pending' OR (? AND needs_ocr = 1 AND status = 'done') ORDER BY status = 'pending' DESC, added_at LIMIT 1)
             RETURNING id",
        )
        .bind(night)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        let Some(id) = next else {
            let _ = tokio::time::timeout(Duration::from_secs(60), state.worker.notified()).await;
            continue;
        };
        // Eigene Aufgabe: Eine Panik beim Lesen einer Datei trifft nur dieses Dokument.
        let task = tokio::spawn({
            let (state, id) = (state.clone(), id.clone());
            async move { tokio::time::timeout(Duration::from_secs(1800), process(&state, &id)).await }
        });
        let (status, error) = match task.await {
            Ok(Ok(Ok(()))) => ("done", String::new()),
            Ok(Ok(Err(e))) => {
                tracing::warn!("Dokument {id}: {e:#}");
                ("failed", format!("{e:#}"))
            }
            Ok(Err(_)) => ("failed", "Zeitüberschreitung bei der Verarbeitung".to_string()),
            Err(_) => {
                tracing::warn!("Dokument {id}: Absturz beim Verarbeiten abgefangen");
                ("failed", "Datei konnte nicht gelesen werden (beschädigt oder ungewöhnliches Format)".to_string())
            }
        };
        let _ = sqlx::query("UPDATE documents SET status = ?, error = ? WHERE id = ?").bind(status).bind(error.chars().take(500).collect::<String>()).bind(&id).execute(&state.db).await;
        // Weitere Arbeiter wecken, falls noch mehr wartet
        state.worker.notify_one();
    }
}

/// Arbeitsordner für entschlüsselte Zwischenkopien: im (unter systemd privaten, beim Stoppen
/// geleerten) Temp-Verzeichnis – nicht im Datenverzeichnis, damit sie nie in Backups landen.
/// Wird nach jedem Dokument automatisch gelöscht.
fn tmpdir(_state: &AppState) -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new().prefix("nexoravault-").tempdir()?)
}

/// Externe Werkzeuge bekommen nur eine schlanke Umgebung (keine NV_-Einstellungen) und
/// legen ihre eigenen Temp-Dateien im Arbeitsordner ab.
fn tool(name: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(name);
    cmd.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into()))
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("LANG", "C.UTF-8")
        // tesseract soll nicht alle Kerne belegen (empfohlen von ocrmypdf)
        .env("OMP_THREAD_LIMIT", "1")
        .kill_on_drop(true);
    // Niedrige Priorität für Prozessor und Festplatte: Die Weboberfläche und andere Dienste
    // auf dem Gerät bleiben flüssig, die Texterkennung nimmt nur, was übrig ist.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
            // ioprio_set(IOPRIO_WHO_PROCESS, selbst, Klasse „best effort“, niedrigste Stufe)
            libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
            Ok(())
        });
    }
    if let Ok(v) = std::env::var("TESSDATA_PREFIX") {
        cmd.env("TESSDATA_PREFIX", v);
    }
    cmd
}

async fn process(state: &AppState, id: &str) -> Result<()> {
    let (space, mime, name, content, has_archive, doc_date, title, matched): (String, String, String, String, bool, Option<String>, String, bool) =
        sqlx::query_as("SELECT space_id, mime, original_name, content, has_archive, doc_date, title, matched FROM documents WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let mut data = storage::read(state, id, Variant::Original).await?;
    let dir = tmpdir(state)?;
    let ext = Path::new(&name).extension().and_then(|e| e.to_str()).filter(|e| e.len() <= 5 && e.chars().all(char::is_alphanumeric)).unwrap_or("bin");
    let input = dir.path().join(format!("input.{ext}"));
    tokio::fs::write(&input, &data).await?;

    let f = crate::features::load(state).await;
    let eco = crate::features::effective_power(&f) == "eco";
    let mut text = content;
    let mut archive_pdf: Option<Vec<u8>> = None;
    let is_pdf = mime == "application/pdf";
    let is_image = mime.starts_with("image/");

    if text.trim().is_empty() {
        if is_pdf {
            // pdftotext (poppler) ist um ein Vielfaches schneller und sparsamer; die eingebaute
            // Auslese bleibt als Rückfall, falls es fehlt oder scheitert.
            if tools().pdftotext {
                text = pdftotext(&input, dir.path()).await.unwrap_or_default();
            }
            if text.trim().is_empty() {
                text = extract_pdf_text(std::mem::take(&mut data)).await;
            }
        } else if mime.starts_with("text/") {
            text = String::from_utf8_lossy(&data).chars().take(2_000_000).collect();
        }
    }
    // Kaum Text → Scan oder Foto: Texterkennung. PDFs, die schon Text enthalten (z. B.
    // Rechnungen per E-Mail), brauchen keine – das spart die meiste Rechenzeit.
    let mut deferred = false;
    if (is_pdf || is_image) && meaningful(&text) < 40 && !has_archive {
        if f.ocr_night && !crate::features::night_now() && (tools().ocrmypdf || tools().tesseract) {
            // Sparmodus: Dokument ist sofort sichtbar, der Text kommt heute Nacht
            deferred = true;
        } else if tools().ocrmypdf {
            // Vorschaubild schon vorher, damit das Dokument nicht minutenlang ohne Bild dasteht
            if is_pdf && tools().pdftoppm {
                if let Ok(png) = thumbnail(&input, dir.path()).await {
                    if storage::write(state, id, Variant::Thumb, &png).await.is_ok() {
                        let _ = sqlx::query("UPDATE documents SET has_thumb = 1 WHERE id = ?").bind(id).execute(&state.db).await;
                    }
                }
            }
            match ocrmypdf(state, &input, dir.path(), is_image, ocr_jobs(&f, eco)).await {
                Ok((pdf, sidecar)) => {
                    if meaningful(&sidecar) > meaningful(&text) {
                        text = sidecar;
                    }
                    archive_pdf = Some(pdf);
                }
                Err(e) => tracing::warn!("Texterkennung {id}: {e:#}"),
            }
        } else if tools().tesseract {
            let ocr = if is_image {
                tesseract(state, &input).await
            } else if tools().pdftoppm {
                ocr_pdf_pages(state, &input, dir.path(), if eco { 30 } else { 100 }).await
            } else {
                Ok(String::new())
            };
            match ocr {
                Ok(t) if meaningful(&t) > meaningful(&text) => text = t,
                Ok(_) => {}
                Err(e) => tracing::warn!("Texterkennung {id}: {e:#}"),
            }
        }
    }

    if let Some(pdf) = &archive_pdf {
        storage::write(state, id, Variant::Archive, pdf).await?;
    }
    let has_archive = has_archive || archive_pdf.is_some();

    // Vorschaubild von der ersten Seite
    let mut has_thumb = false;
    if tools().pdftoppm {
        let pdf_for_thumb = if let Some(pdf) = &archive_pdf {
            let p = dir.path().join("archive.pdf");
            tokio::fs::write(&p, pdf).await?;
            Some(p)
        } else if has_archive {
            let p = dir.path().join("archive.pdf");
            tokio::fs::write(&p, storage::read(state, id, Variant::Archive).await?).await?;
            Some(p)
        } else if is_pdf {
            Some(input.clone())
        } else {
            None
        };
        if let Some(pdf) = pdf_for_thumb {
            match thumbnail(&pdf, dir.path()).await {
                Ok(png) => {
                    storage::write(state, id, Variant::Thumb, &png).await?;
                    has_thumb = true;
                }
                Err(e) => tracing::debug!("Vorschaubild {id}: {e:#}"),
            }
        }
    }

    let text: String = text.chars().take(2_000_000).collect();

    // Rechenarbeit (Datum, Angaben, Fingerabdruck) im Hintergrund-Thread, nicht im Webserver
    let (text, suggested_date, ex, hash) = {
        let (want_extract, want_similar) = (f.extract, f.similar);
        tokio::task::spawn_blocking(move || {
            let suggested_date = if doc_date.is_none() { find_date(&text) } else { doc_date };
            let ex = if want_extract { crate::extract::extract(&text, suggested_date.as_deref()) } else { Default::default() };
            let hash = if want_similar { crate::smart::simhash(&text) } else { None };
            (text, suggested_date, ex, hash)
        })
        .await?
    };
    // Für Preisvergleiche nur eindeutige Beträge (Rechnung oder „Gesamtbetrag“ o. ä.)
    let amount = ex.amount_cents.filter(|_| ex.kind == "invoice" || !ex.amount_label.is_empty());
    let extracted = if ex.is_empty() { String::new() } else { serde_json::to_string(&ex)? };
    let mut similar = match hash {
        Some(h) => crate::smart::find_similar(&state.db, &space, id, h, suggested_date.as_deref(), amount).await?,
        None => None,
    };
    // Als Doppel gilt immer das neuere Dokument (IDs sind zeitlich sortiert) – auch wenn
    // beide gleichzeitig verarbeitet wurden und das ältere erst jetzt drankommt.
    let mark_other = similar.clone().filter(|o| o.as_str() > id);
    if mark_other.is_some() {
        similar = None;
    }

    // Neue Dokumente einmalig automatisch zuordnen (Regeln + Gelerntes); Vorhandenes bleibt.
    // Wartet die Texterkennung auf die Nacht, wird erst danach zugeordnet (dann mit Text).
    // Erst berechnen (nur lesen), dann alles in einem Rutsch schreiben.
    let assign_now = !matched && !deferred;
    let assignment = if assign_now {
        crate::matching::assign(&state.db, &space, &title, &text).await.map_err(|e| tracing::warn!("Zuordnung {id}: {e:#}")).ok()
    } else {
        None
    };

    // Schreiben: eine Transaktion statt vieler einzelner Schritte, und nacheinander statt
    // gleichzeitig – das spart auf verschlüsselten Datenbanken viel Rechenzeit.
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin().await?;
    if let Some(other) = &mark_other {
        sqlx::query("UPDATE documents SET similar_to = ? WHERE id = ? AND similar_to IS NULL").bind(id).bind(other).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE documents SET content = ?, has_archive = ?, has_thumb = ?, doc_date = ?, extracted = ?, amount_cents = ?, simhash = ?, similar_to = ?, needs_ocr = ?, matched = matched OR ? WHERE id = ?")
        .bind(&text)
        .bind(has_archive)
        .bind(has_thumb)
        .bind(&suggested_date)
        .bind(&extracted)
        .bind(amount)
        .bind(hash)
        .bind(&similar)
        .bind(deferred)
        .bind(assign_now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let Some(a) = assignment {
        sqlx::query("UPDATE documents SET correspondent_id = COALESCE(correspondent_id, ?), doc_type_id = COALESCE(doc_type_id, ?), storage_path_id = COALESCE(storage_path_id, ?) WHERE id = ?")
            .bind(&a.correspondent)
            .bind(&a.doc_type)
            .bind(&a.storage_path)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for tag in &a.tags {
            sqlx::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?, ?)").bind(id).bind(tag).execute(&mut *tx).await?;
        }
    }
    crate::documents::reindex_conn(&mut tx, id).await?;
    tx.commit().await?;
    crate::mirror::touch(state);
    Ok(())
}

fn meaningful(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

async fn pdftotext(pdf: &Path, dir: &Path) -> Result<String> {
    let output = tool("pdftotext", dir).args(["-enc", "UTF-8", "-q"]).arg(pdf).arg("-").output().await?;
    anyhow::ensure!(output.status.success(), "pdftotext fehlgeschlagen");
    Ok(String::from_utf8_lossy(&output.stdout).replace('\u{c}', "\n"))
}

async fn extract_pdf_text(data: Vec<u8>) -> String {
    // pdf-extract kann bei kaputten PDFs in Panik geraten – abfangen.
    tokio::task::spawn_blocking(move || std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&data).unwrap_or_default()).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// Wie viele Seiten ocrmypdf gleichzeitig liest: die Kerne auf die aktiven Arbeiter verteilt
/// (Sparmodus höchstens 2). Läuft mit niedriger Priorität, bremst also nichts anderes aus.
fn ocr_jobs(f: &crate::features::Features, eco: bool) -> usize {
    let cpus = crate::features::machine().1.max(1);
    if eco {
        cpus.min(2)
    } else {
        (cpus / crate::features::workers(f).max(1)).clamp(1, 8)
    }
}

async fn ocrmypdf(state: &AppState, input: &Path, dir: &Path, is_image: bool, jobs: usize) -> Result<(Vec<u8>, String)> {
    let out = dir.join("ocr.pdf");
    let sidecar = dir.join("ocr.txt");
    let mut cmd = tool("ocrmypdf", dir);
    // Bewusst ohne --deskew und --optimize: kosten je Seite mehrere Sekunden, machen die Datei
    // bis zu dreimal so groß und bringen für die Suche nichts (gemessen mit ocrmypdf 14).
    cmd.arg("-l").arg(&state.cfg.ocr_languages).args(["--rotate-pages", "--skip-text", "--output-type", "pdf", "--optimize", "0", "--quiet"]);
    if is_image {
        cmd.args(["--image-dpi", "300"]);
    }
    cmd.arg("--jobs").arg(jobs.to_string());
    cmd.arg("--sidecar").arg(&sidecar).arg(input).arg(&out);
    let output = cmd.kill_on_drop(true).output().await.context("ocrmypdf startet nicht")?;
    if !output.status.success() {
        anyhow::bail!("ocrmypdf: {}", String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("Fehler"));
    }
    let pdf = tokio::fs::read(&out).await?;
    let text = tokio::fs::read_to_string(&sidecar).await.unwrap_or_default().replace("[OCR skipped on page(s) ", "").replace('\u{c}', "\n");
    Ok((pdf, text))
}

async fn tesseract(state: &AppState, input: &Path) -> Result<String> {
    let dir = input.parent().unwrap_or(Path::new("/tmp"));
    let output = tool("tesseract", dir).arg(input).arg("stdout").arg("-l").arg(&state.cfg.ocr_languages).kill_on_drop(true).output().await?;
    anyhow::ensure!(output.status.success(), "tesseract fehlgeschlagen");
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Texterkennung für gescannte PDFs ohne ocrmypdf: Seiten als Bild (pdftoppm), dann tesseract.
/// Schlanker als ocrmypdf (kein Python), erzeugt aber kein durchsuchbares PDF – der Text
/// landet in der Suche, das Original bleibt unverändert.
async fn ocr_pdf_pages(state: &AppState, pdf: &Path, dir: &Path, max_pages: u32) -> Result<String> {
    let pages = dir.join("pages");
    tokio::fs::create_dir_all(&pages).await?;
    let output = tool("pdftoppm", dir).args(["-r", "300", "-gray", "-png", "-l", &max_pages.to_string()]).arg(pdf).arg(pages.join("p")).output().await?;
    anyhow::ensure!(output.status.success(), "pdftoppm: {}", String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("Fehler"));
    let mut files: Vec<_> = std::fs::read_dir(&pages)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    files.sort();
    let mut text = String::new();
    for page in files {
        text.push_str(&tesseract(state, &page).await.unwrap_or_default());
        text.push('\n');
        // Seite sofort löschen – spart Platz im Arbeitsordner
        let _ = tokio::fs::remove_file(&page).await;
    }
    Ok(text)
}

async fn thumbnail(pdf: &Path, dir: &Path) -> Result<Vec<u8>> {
    let prefix = dir.join("thumb");
    let output = tool("pdftoppm", dir)
        .args(["-png", "-singlefile", "-f", "1", "-l", "1", "-scale-to", "480"])
        .arg(pdf)
        .arg(&prefix)
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(output.status.success(), "pdftoppm: {}", String::from_utf8_lossy(&output.stderr));
    Ok(tokio::fs::read(prefix.with_extension("png")).await?)
}

/// Erstes plausibles Datum im Text (31.12.2024, 31. Dezember 2024, 2024-12-31).
pub fn find_date(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:(\d{1,2})\.\s?(\d{1,2})\.\s?(\d{4})|(\d{1,2})\.\s?(januar|februar|märz|maerz|april|mai|juni|juli|august|september|oktober|november|dezember)\s+(\d{4})|(\d{4})-(\d{2})-(\d{2}))\b").expect("Regex")
    });
    let max_year = chrono::Utc::now().year_ce().1 as i32 + 1;
    // An einer Zeichengrenze abschneiden (Bytegrenze könnte mitten in einem Umlaut liegen)
    let end = text.char_indices().nth(20_000).map_or(text.len(), |(i, _)| i);
    for c in re.captures_iter(&text[..end]) {
        let (d, m, y) = if let (Some(d), Some(m), Some(y)) = (c.get(1), c.get(2), c.get(3)) {
            (d.as_str().parse().ok(), m.as_str().parse().ok(), y.as_str().parse().ok())
        } else if let (Some(d), Some(m), Some(y)) = (c.get(4), c.get(5), c.get(6)) {
            let month = match m.as_str().to_lowercase().as_str() {
                "januar" => 1,
                "februar" => 2,
                "märz" | "maerz" => 3,
                "april" => 4,
                "mai" => 5,
                "juni" => 6,
                "juli" => 7,
                "august" => 8,
                "september" => 9,
                "oktober" => 10,
                "november" => 11,
                _ => 12,
            };
            (d.as_str().parse().ok(), Some(month), y.as_str().parse().ok())
        } else if let (Some(y), Some(m), Some(d)) = (c.get(7), c.get(8), c.get(9)) {
            (d.as_str().parse().ok(), m.as_str().parse().ok(), y.as_str().parse().ok())
        } else {
            continue;
        };
        let (Some(d), Some(m), Some(y)) = (d, m, y) else { continue };
        if !(1990..=max_year).contains(&y) {
            continue;
        }
        if let Some(date) = chrono::NaiveDate::from_ymd_opt(y, m, d) {
            return Some(date.format("%Y-%m-%d").to_string());
        }
    }
    None
}

use chrono::Datelike;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(find_date("Rechnung vom 03.11.2025, fällig 17.11.2025").as_deref(), Some("2025-11-03"));
        assert_eq!(find_date("Berlin, 1. März 2024").as_deref(), Some("2024-03-01"));
        // Umlaut genau an der Schnittgrenze darf nicht abstürzen
        let tricky = format!("{}ä 01.02.2024", "x".repeat(19_999));
        assert_eq!(find_date(&tricky), None);
        assert_eq!(find_date("Stand 2023-07-15").as_deref(), Some("2023-07-15"));
        assert_eq!(find_date("Kundennr. 12.34.5678 und 31.02.2024"), None);
        assert_eq!(find_date("kein Datum"), None);
    }
}
