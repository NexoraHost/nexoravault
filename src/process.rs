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
            // Gerade nicht gebraucht: nicht auf das Signal „neues Dokument“ warten – sonst
            // fängt dieser ruhende Arbeiter es ab und das Dokument liegt bis zu einer Minute,
            // bis ein aktiver Arbeiter von selbst nachsieht.
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        }
        // Atomar übernehmen: Kein Dokument wird von zwei Arbeitern gleichzeitig bearbeitet.
        // Zusätzlich Dokumente, deren Texterkennung verschoben wurde – sobald sie laut
        // Einstellung laufen darf (Zeitraum, wenig Last) oder spätestens nach der Wartezeit.
        let allowed = crate::features::ocr_allowed_now(&f);
        let cutoff = if f.ocr_max_wait_hours > 0 {
            (chrono::Utc::now() - chrono::Duration::hours(f.ocr_max_wait_hours as i64)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        } else {
            String::new()
        };
        let next: Option<(String, String, bool)> = sqlx::query_as(
            "UPDATE documents SET status = 'processing', attempts = attempts + 1, needs_ocr = 0
             WHERE id = (SELECT id FROM documents WHERE space_id <> 'trash' AND (status = 'pending' OR (needs_ocr = 1 AND status = 'done' AND (? OR added_at < ? OR ocr_force = 1))) ORDER BY status = 'pending' DESC, added_at LIMIT 1)
             RETURNING id, added_at, ocr_force",
        )
        .bind(allowed)
        .bind(&cutoff)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        let Some((id, added_at, forced)) = next else {
            // Warten Scans auf Zeitraum oder wenig Last, öfter nachsehen – sonst reicht das
            // Signal „neues Dokument“ (und zur Sicherheit einmal pro Minute)
            let check = if f.ocr_schedule == "always" { 60 } else { 15 };
            let _ = tokio::time::timeout(Duration::from_secs(check), state.worker.notified()).await;
            continue;
        };
        let ocr_now = allowed || forced || (!cutoff.is_empty() && added_at < cutoff);
        // Eigene Aufgabe: Eine Panik beim Lesen einer Datei trifft nur dieses Dokument.
        let task = tokio::spawn({
            let (state, id) = (state.clone(), id.clone());
            async move { tokio::time::timeout(Duration::from_secs(1800), process(&state, &id, ocr_now)).await }
        });
        let (status, error) = match task.await {
            Ok(Ok(Ok(note))) => ("done", note),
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
        let _ = sqlx::query("UPDATE documents SET status = ?, error = ?, ocr_force = 0 WHERE id = ?").bind(status).bind(error.chars().take(500).collect::<String>()).bind(&id).execute(&state.db).await;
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
    // Speichergrenze je Programm: die Hälfte des Arbeitsspeichers (mind. 768 MB, höchstens 4 GB).
    // Präparierte Riesenbilder oder -seiten lassen das Programm scheitern statt den Server.
    let ram_mb = crate::features::machine().0;
    let limit: u64 = (ram_mb / 2).clamp(768, 4096) * 1024 * 1024;
    // Niedrige Priorität für Prozessor und Festplatte: Die Weboberfläche und andere Dienste
    // auf dem Gerät bleiben flüssig, die Texterkennung nimmt nur, was übrig ist.
    unsafe {
        cmd.pre_exec(move || {
            // Eigene Prozessgruppe: bei Zeitüberschreitung werden auch Unterprozesse beendet
            libc::setpgid(0, 0);
            let rl = libc::rlimit { rlim_cur: limit as libc::rlim_t, rlim_max: limit as libc::rlim_t };
            libc::setrlimit(libc::RLIMIT_DATA, &rl);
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

/// Verarbeitet ein Dokument. Ergebnis ist ein Hinweis für den Nutzer (leer = alles gut),
/// z. B. wenn die Texterkennung nichts lesen konnte – das Dokument ist trotzdem nutzbar.
/// `ocr_now`: Texterkennung darf jetzt laufen (sonst wird sie laut Einstellung verschoben).
async fn process(state: &AppState, id: &str, ocr_now: bool) -> Result<String> {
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
    let mut ocr_error: Option<String> = None;
    let needs_ocr = (is_pdf || is_image) && meaningful(&text) < 40 && !has_archive;
    if needs_ocr {
        if !ocr_now && (tools().ocrmypdf || tools().tesseract) {
            // Laut Einstellung später (Zeitraum / wenig Last): Dokument ist sofort sichtbar,
            // der Text kommt, sobald die Texterkennung laufen darf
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
            match ocrmypdf(state, &input, dir.path(), is_image, ocr_jobs(&f, eco), false).await {
                Ok((pdf, sidecar, pages)) => {
                    // Schlecht gelesen (schief, unscharf, kleine Schrift)? Einmal gründlich
                    // nachlesen: geradeziehen, höher aufgelöst, alle Seiten neu. Kostet nur bei
                    // schlechten Scans Zeit – gute Dokumente bleiben schnell.
                    let (mut pdf, mut sidecar, pages) = (pdf, sidecar, pages);
                    let q = quality(&sidecar);
                    // Auffällig wenig Text pro Seite (unter ~250 Zeichen) heißt bei einem Brief
                    // meist: schief oder unscharf, und Teile fehlen
                    let sparse = meaningful(&sidecar) < 250 * pages;
                    if q < 0.62 || sparse {
                        match ocrmypdf(state, &input, dir.path(), is_image, ocr_jobs(&f, eco), true).await {
                            // Besser = mehr brauchbarer Text (Menge × Qualität), mindestens 10 % mehr
                            Ok((pdf2, text2, _)) if quality(&text2) >= 0.5 && meaningful(&text2) as f32 * quality(&text2) > meaningful(&sidecar) as f32 * q * 1.1 => {
                                tracing::info!("Texterkennung {id}: gründlich nachgelesen, Qualität {:.0} % → {:.0} %", q * 100.0, quality(&text2) * 100.0);
                                pdf = pdf2;
                                sidecar = text2;
                            }
                            Ok(_) => {}
                            Err(e) => tracing::debug!("Texterkennung {id}, gründlich: {e:#}"),
                        }
                    }
                    if meaningful(&sidecar) > meaningful(&text) {
                        text = sidecar;
                    }
                    archive_pdf = Some(pdf);
                }
                Err(e) => {
                    tracing::warn!("Texterkennung {id}: {e:#} – versuche es direkt mit tesseract");
                    ocr_error = Some(format!("{e:#}"));
                }
            }
        }
        // Ohne ocrmypdf, wenn es gescheitert ist oder nichts geliefert hat (z. B. Scanner-PDF
        // mit winziger Textschicht – die Seite überspringt ocrmypdf): direkt mit tesseract lesen
        if !deferred && tools().tesseract && meaningful(&text) < 40 {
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
                Err(e) => {
                    tracing::warn!("Texterkennung {id}: {e:#}");
                    ocr_error.get_or_insert(format!("{e:#}"));
                }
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
        let file_name = name.clone();
        tokio::task::spawn_blocking(move || {
            let suggested_date = if doc_date.is_none() { crate::dates::issue_date(&text, &file_name) } else { doc_date };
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
    // „Erneut lesen“ holt das nach (z. B. nach einem Update oder wenn erst jetzt Text da ist) –
    // gesetzte Absender/Arten/Speicherpfade bleiben dabei unangetastet.
    // Wartet die Texterkennung auf die Nacht, wird erst danach zugeordnet (dann mit Text).
    // Erst berechnen (nur lesen), dann alles in einem Rutsch schreiben.
    let assign_now = !matched && !deferred;
    let mut assignment = if assign_now {
        crate::matching::assign(&state.db, &space, &title, &text).await.map_err(|e| tracing::warn!("Zuordnung {id}: {e:#}")).ok()
    } else {
        None
    };
    let (_, auto_corr, auto_types, _) = crate::matching::auto_flags(&state.db, &space).await;
    let detected = match &assignment {
        Some(a) if f.auto_detect && ((auto_corr && a.correspondent.is_none()) || (auto_types && a.doc_type.is_none())) && meaningful(&text) >= 40 => {
            let own = own_names(state, &space).await;
            let (t, title2, kind) = (text.clone(), title.clone(), ex.kind.clone());
            let (want_sender, want_type) = (auto_corr && a.correspondent.is_none(), auto_types && a.doc_type.is_none());
            tokio::task::spawn_blocking(move || {
                (want_sender.then(|| crate::detect::sender(&t, &own)).flatten(), want_type.then(|| crate::detect::doc_type(&title2, &t, &kind)).flatten())
            })
            .await
            .unwrap_or((None, None))
        }
        _ => (None, None),
    };

    // Schreiben: eine Transaktion statt vieler einzelner Schritte, und nacheinander statt
    // gleichzeitig – das spart auf verschlüsselten Datenbanken viel Rechenzeit.
    let _write = state.write_lock.lock().await;
    // Erkannte Absender/Arten anlegen (oder vorhandene gleichen Namens nehmen). Neu angelegte
    // stehen auf „automatisch“: Künftige Briefe desselben Absenders werden am Namen erkannt.
    if let Some(a) = assignment.as_mut() {
        if let Some(name) = &detected.0 {
            // Gibt es den Absender schon, nur anders geschrieben (mit/ohne GmbH)? Dann den nehmen.
            let existing: Vec<(String, String)> = sqlx::query_as("SELECT id, name FROM correspondents WHERE space_id = ?").bind(&space).fetch_all(&state.db).await.unwrap_or_default();
            let known = existing.into_iter().find(|(_, n)| crate::detect::same_company(n, name)).map(|(cid, _)| cid);
            let found = match known {
                Some(cid) => Ok((cid, false)),
                None => crate::spaces::insert_meta_new(&state.db, &space, crate::spaces::Meta::Correspondents, name, None).await,
            };
            match found {
                Ok((cid, _)) => a.correspondent = Some(cid),
                Err(e) => tracing::warn!("Absender anlegen {id}: {e:?}"),
            }
        }
        if let Some(name) = detected.1 {
            match crate::spaces::insert_meta_new(&state.db, &space, crate::spaces::Meta::Types, name, None).await {
                Ok((tid, _)) => a.doc_type = Some(tid),
                Err(e) => tracing::warn!("Dokumentart anlegen {id}: {e:?}"),
            }
        }
    }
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
    // Brief zum vorhandenen Vertrag ablegen (Vertrags-/Kundennummer) oder eindeutigen Vertrag anlegen
    if ex.contract_sure || !ex.contract_number.is_empty() || !ex.customer_number.is_empty() {
        match crate::suggest::auto_contract(state, id).await {
            Ok(Some(cid)) => tracing::info!("Vertrag {cid} aus Dokument {id} angelegt"),
            Ok(None) => {}
            Err(e) => tracing::warn!("Vertrag aus {id} anlegen: {e:#}"),
        }
    }

    // Scan ohne lesbaren Text: sagen, warum – statt das Dokument stumm leer zu lassen
    let note = if needs_ocr && !deferred && meaningful(&text) < 40 {
        if !tools().ocrmypdf && !tools().tesseract {
            "Kein Text erkannt: Die Texterkennung (ocrmypdf/tesseract) ist nicht installiert.".to_string()
        } else if let Some(e) = ocr_error {
            format!("Kein Text erkannt – die Texterkennung ist gescheitert: {}", e.chars().take(300).collect::<String>())
        } else {
            "Kein Text erkannt: Das Dokument enthält keine lesbare Schrift (leere Seite, Foto oder sehr unscharf).".to_string()
        }
    } else {
        String::new()
    };
    Ok(note)
}

/// Namen, die in Briefen als Empfänger stehen (Bereich, Mitglieder) – nie als Absender anlegen.
async fn own_names(state: &AppState, space: &str) -> Vec<String> {
    let mut names: Vec<String> = sqlx::query_scalar("SELECT name FROM spaces WHERE id = ?").bind(space).fetch_all(&state.db).await.unwrap_or_default();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT u.username, u.display_name, u.full_name FROM users u JOIN space_members m ON m.user_id = u.id WHERE m.space_id = ?",
    )
    .bind(space)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    for (u, d, f) in rows {
        names.extend([u, d, f].into_iter().filter(|n| n.trim().chars().count() >= 3));
    }
    names
}

fn meaningful(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Wie gut ein erkannter Text aussieht (0–1): Anteil der Wörter, die nach echter Sprache
/// aussehen (Buchstaben mit Vokal, oder Zahlen/Beträge/Daten), statt nach Zeichensalat wie
/// „lI1|ii,;“. Ordentliche Scans liegen über 0,8, schiefe oder unscharfe deutlich darunter.
pub fn quality(text: &str) -> f32 {
    let mut good = 0usize;
    let mut total = 0usize;
    for w in text.split_whitespace().take(5000) {
        let w = w.trim_matches(|c: char| ".,;:!?()[]{}\"'„“‚‘«»-–—/".contains(c));
        if w.is_empty() {
            continue;
        }
        total += 1;
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
        let len = w.chars().count();
        let vowel = w.chars().any(|c| "aeiouäöüyAEIOUÄÖÜY".contains(c));
        let is_word = letters == len && (len == 1 && "aAI&".contains(w) || len >= 2 && vowel && len <= 40);
        // Zahlen, Beträge, Daten, Nummern wie RE-2024-001 oder 12,50 €
        let is_number = digits > 0 && w.chars().all(|c| c.is_alphanumeric() || ".,-/%€:".contains(c)) && digits * 2 >= len.saturating_sub(letters.min(4));
        // Wörter mit Bindestrich oder Großbuchstaben-Kürzel (GmbH, IBAN, E-Mail)
        let is_compound = letters >= 2 && vowel && w.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '.' || c == '@');
        if is_word || is_number || is_compound {
            good += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        good as f32 / total as f32
    }
}

/// Mehr Text wird ohnehin nicht gespeichert (2 Mio. Zeichen) – präparierte PDFs, die beim
/// Auspacken Gigabytes an Text erzeugen, sollen den Speicher nicht füllen.
const MAX_TEXT_BYTES: u64 = 8 * 1024 * 1024;

async fn pdftotext(pdf: &Path, dir: &Path) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let mut child = tool("pdftotext", dir).args(["-enc", "UTF-8", "-q"]).arg(pdf).arg("-").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    let mut out = Vec::new();
    let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("pdftotext ohne Ausgabe"))?;
    stdout.take(MAX_TEXT_BYTES).read_to_end(&mut out).await?;
    let status = if out.len() as u64 >= MAX_TEXT_BYTES {
        // Genug gelesen: Rest verwerfen
        let _ = child.kill().await;
        None
    } else {
        Some(child.wait().await?)
    };
    anyhow::ensure!(status.is_none_or(|s| s.success()), "pdftotext fehlgeschlagen");
    Ok(String::from_utf8_lossy(&out).replace('\u{c}', "\n"))
}

async fn extract_pdf_text(data: Vec<u8>) -> String {
    // Läuft im Programm selbst (ohne Speichergrenze) – nur für kleinere Dateien
    if data.len() > 20 * 1024 * 1024 {
        return String::new();
    }
    // pdf-extract kann bei kaputten PDFs in Panik geraten – abfangen.
    tokio::task::spawn_blocking(move || std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&data).unwrap_or_default()).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// Wie viele Seiten ocrmypdf gleichzeitig liest: die Kerne auf die aktiven Arbeiter verteilt
/// (Sparmodus höchstens 2). Läuft mit niedriger Priorität, bremst also nichts anderes aus.
fn ocr_jobs(f: &crate::features::Features, eco: bool) -> usize {
    let cpus = crate::features::machine().1.max(1);
    let jobs = if eco { cpus.min(2) } else { (cpus / crate::features::workers(f).max(1)).clamp(1, 8) };
    // Was andere Programme gerade brauchen, bleibt frei – so bleibt der Server auch unter Last
    // flüssig, und bei wenig Last wird mit voller Kraft gelesen.
    let busy = crate::features::cpu_busy() as usize;
    let free = (cpus * (100 - busy.min(100))).div_ceil(100).max(1);
    jobs.min(free).max(1)
}

/// `thorough`: zweiter Versuch für schlecht gelesene Scans – alle Seiten neu, geradegezogen
/// und für die Erkennung höher aufgelöst.
/// Ergebnis: (durchsuchbares PDF, Text, Seitenzahl)
async fn ocrmypdf(state: &AppState, input: &Path, dir: &Path, is_image: bool, jobs: usize, thorough: bool) -> Result<(Vec<u8>, String, usize)> {
    let suffix = if thorough { "2" } else { "" };
    let out = dir.join(format!("ocr{suffix}.pdf"));
    let sidecar = dir.join(format!("ocr{suffix}.txt"));
    let mut cmd = tool("ocrmypdf", dir);
    // Normalerweise ohne --deskew und --optimize: kosten je Seite mehrere Sekunden, machen die
    // Datei bis zu dreimal so groß und bringen bei ordentlichen Scans nichts (gemessen mit
    // ocrmypdf 14). Handyfotos sind dagegen fast immer schief – dort lohnt das Geradeziehen.
    cmd.arg("-l").arg(&state.cfg.ocr_languages).args(["--rotate-pages", "--output-type", "pdf", "--optimize", "0", "--quiet"]);
    if thorough {
        cmd.args(["--force-ocr", "--deskew", "--oversample", "400"]);
    } else {
        cmd.arg("--skip-text");
        if is_image {
            cmd.arg("--deskew");
        }
    }
    if is_image {
        cmd.args(["--image-dpi", "300"]);
    }
    cmd.arg("--jobs").arg(jobs.to_string());
    cmd.arg("--sidecar").arg(&sidecar).arg(input).arg(&out);
    let output = output_group(cmd).await.context("ocrmypdf startet nicht")?;
    if !output.status.success() {
        anyhow::bail!("ocrmypdf: {}", String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("Fehler"));
    }
    let pdf = tokio::fs::read(&out).await?;
    let raw = tokio::fs::read_to_string(&sidecar).await.unwrap_or_default();
    // Seiten sind im Text durch Seitenvorschub getrennt
    let pages = raw.trim_end_matches('\u{c}').matches('\u{c}').count() + 1;
    let text = raw.replace("[OCR skipped on page(s) ", "").replace('\u{c}', "\n");
    Ok((pdf, text, pages))
}

/// Wie `output()`, beendet aber am Ende (oder beim Abbruch durch Zeitüberschreitung) die ganze
/// Prozessgruppe – ocrmypdf startet tesseract und ghostscript, die sonst weiterliefen.
async fn output_group(mut cmd: Command) -> std::io::Result<std::process::Output> {
    struct Group(i32);
    impl Drop for Group {
        fn drop(&mut self) {
            if self.0 > 0 {
                unsafe {
                    libc::kill(-self.0, libc::SIGKILL);
                }
            }
        }
    }
    let child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true).spawn()?;
    let _group = Group(child.id().map(|p| p as i32).unwrap_or(0));
    child.wait_with_output().await
}

async fn tesseract(state: &AppState, input: &Path) -> Result<String> {
    let dir = input.parent().unwrap_or(Path::new("/tmp"));
    let output = tool("tesseract", dir).arg(input).arg("stdout").arg("-l").arg(&state.cfg.ocr_languages).kill_on_drop(true).output().await?;
    anyhow::ensure!(output.status.success(), "tesseract: {}", String::from_utf8_lossy(&output.stderr).lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("Fehler"));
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

/// Erstes Datum in einem kurzen Ausschnitt (z. B. direkt hinter „Vertragsbeginn“).
/// Für das Datum eines ganzen Dokuments: [`crate::dates::issue_date`].
pub fn find_date(text: &str) -> Option<String> {
    crate::dates::first(text)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_quality() {
        let good = "Stadtwerke Musterstadt GmbH Rechnung Nr. RE-2024-00003 vom 25.01.2024 Gesamtbetrag 278,69 EUR Bitte überweisen Sie den Betrag bis zum 28.01.2024";
        let bad = "lI1| ii,; :: rnrn ¦ll Il1 ~~ ^^ ;ii; |l| ff1l ,,, ■■ lll 1I1I ' ° rnm";
        assert!(quality(good) > 0.85, "{}", quality(good));
        assert!(quality(bad) < 0.4, "{}", quality(bad));
    }

}
