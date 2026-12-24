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
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::Duration,
};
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
        if slot >= active_workers(&f) {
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
        let next = next_job(&state, allowed, &cutoff).await.unwrap_or(None);
        let Some((id, added_at, forced, reread)) = next else {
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
            async move { tokio::time::timeout(Duration::from_secs(1800), process(&state, &id, ocr_now, forced || reread)).await }
        });
        let (status, error) = match task.await {
            Ok(Ok(Ok(Some(note)))) => ("done", note),
            // Währenddessen verschoben: im neuen Bereich noch einmal zuordnen (der Text steht schon)
            Ok(Ok(Ok(None))) => ("pending", String::new()),
            Ok(Ok(Err(e))) => {
                tracing::warn!("Dokument {id}: {e:#}");
                ("failed", plain_failure(&e))
            }
            Ok(Err(_)) => ("failed", "Die Verarbeitung hat zu lange gedauert. Versuche es über „Erneut verarbeiten“ noch einmal.".to_string()),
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

/// Nächstes Dokument übernehmen – reihum je Person, damit ein großer (oder präparierter) Stapel
/// die Dokumente der anderen nicht aufhält. Neue Dokumente vor aufgeschobener Texterkennung.
async fn next_job(state: &AppState, ocr_allowed: bool, cutoff: &str) -> sqlx::Result<Option<(String, String, bool, bool)>> {
    /// Wer kam wann zuletzt dran (laufende Nummer)
    static SERVED: Mutex<(u64, BTreeMap<String, u64>)> = Mutex::new((0, BTreeMap::new()));
    const NEW: &str = "status = 'pending'";
    const LATER: &str = "needs_ocr = 1 AND status = 'done' AND (?1 OR added_at < ?2 OR ocr_force = 1)";
    for (filter, index) in [(NEW, "documents_queue"), (LATER, "documents_queue_ocr")] {
        // Mehrmals, falls ein anderer Arbeiter schneller war
        for _ in 0..MAX_WORKERS + 1 {
            let groups: Vec<(Option<String>, String, String)> =
                sqlx::query_as(&format!("SELECT created_by, space_id, MIN(added_at) FROM documents INDEXED BY {index} WHERE {filter} GROUP BY created_by, space_id")).bind(ocr_allowed).bind(cutoff).fetch_all(&state.db).await?;
            let first = {
                let mut served = SERVED.lock().unwrap_or_else(|e| e.into_inner());
                let best = groups.into_iter().filter(|g| g.1 != "trash").min_by_key(|(by, space, at)| (served.1.get(by.as_ref().unwrap_or(space)).copied().unwrap_or(0), at.clone()));
                if let Some((by, space, _)) = &best {
                    if served.1.len() > 10_000 {
                        served.1.clear();
                    }
                    served.0 += 1;
                    let n = served.0;
                    served.1.insert(by.as_ref().unwrap_or(space).clone(), n);
                }
                best
            };
            let Some((by, space, _)) = first else { break };
            let job = sqlx::query_as(&format!(
                "UPDATE documents SET status = 'processing', attempts = attempts + 1, needs_ocr = 0
                 WHERE id = (SELECT id FROM documents WHERE {filter} AND created_by IS ?3 AND space_id = ?4 ORDER BY added_at LIMIT 1)
                 RETURNING id, added_at, ocr_force, reread"
            ))
            .bind(ocr_allowed)
            .bind(cutoff)
            .bind(by)
            .bind(space)
            .fetch_optional(&state.db)
            .await?;
            if job.is_some() {
                return Ok(job);
            }
        }
    }
    Ok(None)
}

/// Arbeiter, für die auch der Speicher reicht: Jeder kann eine Texterkennung mit mehreren
/// Prozessen laufen haben (rund 384 MB je Prozess).
fn active_workers(f: &crate::features::Features) -> usize {
    let n = crate::features::workers(f);
    let jobs = max_jobs(f, crate::features::effective_power(f) == "eco") as u64;
    n.min((crate::gate::ram_mb() * 5 / 8 / (384 * (jobs + 1))) as usize).max(1)
}

/// Arbeitsordner für entschlüsselte Zwischenkopien: im (unter systemd privaten, beim Stoppen
/// geleerten) Temp-Verzeichnis – nicht im Datenverzeichnis, damit sie nie in Backups landen.
/// Wird nach jedem Dokument automatisch gelöscht.
fn tmpdir(_state: &AppState) -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new().prefix("nexoravault-").tempdir()?)
}

/// Externe Werkzeuge bekommen nur eine schlanke Umgebung (keine NV_-Einstellungen) und
/// legen ihre eigenen Temp-Dateien im Arbeitsordner ab.
/// `file_mb`: größte Datei, die das Programm schreiben darf
pub fn tool(name: &str, dir: &Path, file_mb: u64) -> Command {
    // Speichergrenze je Programm: die Hälfte des Arbeitsspeichers (mind. 768 MB, höchstens 4 GB).
    // Präparierte Riesenbilder oder -seiten lassen das Programm scheitern statt den Server.
    // (Alle zusammen begrenzt [`watch`].)
    tool_with(name, dir, file_mb, (crate::gate::ram_mb() / 2).clamp(768, 4096))
}

fn tool_with(name: &str, dir: &Path, file_mb: u64, memory_mb: u64) -> Command {
    let mut cmd = Command::new(name);
    cmd.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into()))
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("LANG", "C.UTF-8")
        // tesseract soll nicht alle Kerne belegen (empfohlen von ocrmypdf)
        .env("OMP_THREAD_LIMIT", "1")
        .kill_on_drop(true);
    let (memory, file) = (memory_mb * 1024 * 1024, file_mb * 1024 * 1024);
    // Niedrige Priorität für Prozessor und Festplatte: Die Weboberfläche und andere Dienste
    // auf dem Gerät bleiben flüssig, die Texterkennung nimmt nur, was übrig ist.
    unsafe {
        cmd.pre_exec(move || {
            // Eigene Prozessgruppe: bei Zeitüberschreitung werden auch Unterprozesse beendet
            libc::setpgid(0, 0);
            let rl = |n: u64| libc::rlimit { rlim_cur: n as libc::rlim_t, rlim_max: n as libc::rlim_t };
            libc::setrlimit(libc::RLIMIT_DATA, &rl(memory));
            libc::setrlimit(libc::RLIMIT_FSIZE, &rl(file));
            // Wird der Speicher knapp, trifft es zuerst das Hilfsprogramm, nie den Dienst
            let fd = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY);
            if fd >= 0 {
                libc::write(fd, b"1000".as_ptr().cast(), 4);
                libc::close(fd);
            }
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
/// `reread`: „Erneut verarbeiten“ oder „Vorhandene neu lesen“ – mit der Einstellung „Text immer
/// selbst neu lesen“ wird der Text dann frisch aus dem Original gelesen.
/// `None`: wurde währenddessen verschoben und muss noch einmal dran.
async fn process(state: &AppState, id: &str, ocr_now: bool, reread: bool) -> Result<Option<String>> {
    let (space, mime, name, content, has_archive, doc_date, title, matched, pdfa_before, created_by): (String, String, String, String, bool, Option<String>, String, bool, i64, Option<String>) =
        sqlx::query_as("SELECT space_id, mime, original_name, content, has_archive, doc_date, title, matched, pdfa, created_by FROM documents WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let data = storage::read(state, id, Variant::Original).await?;
    let dir = tmpdir(state)?;
    let ext = Path::new(&name).extension().and_then(|e| e.to_str()).filter(|e| e.len() <= 5 && e.chars().all(char::is_alphanumeric)).unwrap_or("bin");
    let input = dir.path().join(format!("input.{ext}"));
    tokio::fs::write(&input, &data).await?;

    let f = crate::features::load(state).await;
    let eco = crate::features::effective_power(&f) == "eco";
    let mut text = content;
    let mut archive_pdf: Option<Vec<u8>> = None;
    let is_pdf = mime == "application/pdf";
    let is_image = mime.starts_with("image/") && crate::documents::is_image(&data);
    // Während der Texterkennung nicht im Speicher festhalten
    let data = if mime.starts_with("text/") { data } else { Vec::new() };
    // PDF/A wie bei Paperless: jede Archivfassung im Langzeitformat (0 offen, 1 fertig, 2 nicht möglich)
    // Versiegelte Dokumente (Modul „Verträge unterschreiben“) nie umwandeln: Eine Archivfassung
    // hätte kein gültiges Siegel mehr.
    let sealed: bool = sqlx::query_scalar("SELECT source = 'signed' FROM documents WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    let want_pdfa = f.pdfa && tools().ocrmypdf && (is_pdf || is_image) && !sealed;
    let mut pdfa_state = pdfa_before;
    let mut pdfa_later = false;
    // Neu lesen nur, wenn die Texterkennung jetzt laufen darf – sonst bliebe das Dokument bis
    // dahin ohne Text. Bis dahin bleibt der alte Text, und es kommt später wieder dran.
    let reread_wanted = reread && !sealed && f.ocr_redo && tools().ocrmypdf && (is_pdf || is_image);
    let reread = reread_wanted && ocr_now;
    let old_text = if reread { std::mem::take(&mut text) } else { String::new() };

    if text.trim().is_empty() {
        if is_pdf {
            // pdftotext (poppler) ist um ein Vielfaches schneller und sparsamer; die eingebaute
            // Auslese bleibt als Rückfall, falls es fehlt oder scheitert.
            if tools().pdftotext {
                text = match pdftotext(&input, dir.path()).await {
                    Ok(t) => t,
                    // Absichtlich aufwendig gebaut? Dann scheitern auch alle weiteren Schritte erst nach langer Zeit.
                    Err(e) if e.is::<TooSlow>() => return Err(e),
                    Err(_) => String::new(),
                };
            }
            if text.trim().is_empty() {
                text = extract_text(&input, dir.path()).await;
            }
        } else if office(&mime) {
            text = extract_text(&input, dir.path()).await;
        } else if mime.starts_with("text/") {
            text = String::from_utf8_lossy(&data).chars().take(2_000_000).collect();
        }
    }
    // Kaum Text → Scan oder Foto: Texterkennung. PDFs, die schon Text enthalten (z. B.
    // Rechnungen per E-Mail), brauchen keine – das spart die meiste Rechenzeit.
    let mut deferred = false;
    let mut ocr_error: Option<String> = None;
    let needs_ocr = (is_pdf || is_image) && !sealed && meaningful(&text) < 40 && (!has_archive || reread);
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
            match ocr_archive(state, &input, dir.path(), is_image, ocr_jobs(&f, eco), Read::Skip, want_pdfa).await {
                Ok((pdf, sidecar, pages, is_pdfa)) => {
                    if want_pdfa {
                        pdfa_state = if is_pdfa { 1 } else { 2 };
                    }
                    // Schlecht gelesen (schief, unscharf, kleine Schrift)? Einmal gründlich
                    // nachlesen: geradeziehen, höher aufgelöst, alle Seiten neu. Kostet nur bei
                    // schlechten Scans Zeit – gute Dokumente bleiben schnell.
                    let (mut pdf, mut sidecar, pages) = (pdf, sidecar, pages);
                    let q = quality(&sidecar);
                    // Auffällig wenig Text pro Seite (unter ~250 Zeichen) heißt bei einem Brief
                    // meist: schief oder unscharf, und Teile fehlen
                    let sparse = meaningful(&sidecar) < 250 * pages;
                    if (q < 0.62 || sparse) && pages <= MAX_THOROUGH_PAGES {
                        match ocr_archive(state, &input, dir.path(), is_image, ocr_jobs(&f, eco), Read::Thorough, want_pdfa && pdfa_state == 1).await {
                            // Besser = mehr brauchbarer Text (Menge × Qualität), mindestens 10 % mehr
                            Ok((pdf2, text2, _, pdfa2)) if quality(&text2) >= 0.5 && meaningful(&text2) as f32 * quality(&text2) > meaningful(&sidecar) as f32 * q * 1.1 => {
                                tracing::info!("Texterkennung {id}: gründlich nachgelesen, Qualität {:.0} % → {:.0} %", q * 100.0, quality(&text2) * 100.0);
                                pdf = pdf2;
                                if want_pdfa && !pdfa2 {
                                    pdfa_state = 2;
                                }
                                sidecar = text2;
                            }
                            Ok(_) => {}
                            Err(e) => tracing::debug!("Texterkennung {id}, gründlich: {e:#}"),
                        }
                    }
                    if meaningful(&sidecar) > meaningful(&text) {
                        text = sidecar;
                    }
                    archive_pdf = pdf;
                    if archive_pdf.is_none() && want_pdfa {
                        pdfa_state = 2;
                    }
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

    // „Text immer selbst neu lesen“: PDFs, die schon Text enthalten, trotzdem selbst lesen.
    // Scanner und Kopierer legen oft eine schlechte eigene Textschicht ab – die wird ersetzt.
    // Echter digitaler Text (Rechnung per E-Mail) bleibt unverändert, ocrmypdf liest dort nur
    // Bilder auf der Seite. Übernommen wird das Ergebnis nur, wenn es nicht schlechter ist.
    if f.ocr_redo && !sealed && tools().ocrmypdf && is_pdf && !needs_ocr && (!has_archive || reread) {
        if !ocr_now {
            pdfa_later = true;
        } else {
            match redo_text(state, &input, dir.path(), ocr_jobs(&f, eco), want_pdfa, &text).await {
                Ok((pdf, fresh, is_pdfa)) => {
                    let score = |t: &str| meaningful(t) as f32 * quality(t);
                    if meaningful(&fresh) >= 40 && quality(&fresh) >= 0.5 && score(&fresh) >= score(&text) * 0.95 {
                        if fresh.trim() != text.trim() {
                            tracing::info!("Texterkennung {id}: neu gelesen, Qualität {:.0} % → {:.0} %", quality(&text) * 100.0, quality(&fresh) * 100.0);
                        }
                        text = fresh;
                        archive_pdf = pdf;
                        if want_pdfa {
                            pdfa_state = if is_pdfa && archive_pdf.is_some() { 1 } else { 2 };
                        }
                    } else {
                        tracing::info!("Texterkennung {id}: neu gelesen, aber nicht besser – vorhandener Text bleibt");
                    }
                }
                // Passwortgeschützt, digital signiert … – der vorhandene Text bleibt
                Err(e) => tracing::info!("Texterkennung {id}: neu lesen nicht möglich – {e:#}"),
            }
        }
    }

    // Dokumente ohne Texterkennung (PDFs mit Text) oder mit älterer Archivfassung: in PDF/A
    // umwandeln. Seiten ohne Text werden dabei gleich mitgelesen (gemischte PDFs).
    if want_pdfa && !needs_ocr && pdfa_state == 0 && archive_pdf.is_none() {
        if !ocr_now {
            // Wie die Texterkennung: erst, wenn es laut Einstellung laufen darf
            pdfa_later = true;
        } else {
            let source = if has_archive {
                let p = dir.path().join("archive-alt.pdf");
                tokio::fs::write(&p, storage::read(state, id, Variant::Archive).await?).await?;
                Some(p)
            } else if is_pdf {
                Some(input.clone())
            } else {
                None
            };
            match source {
                Some(src) => match ocrmypdf(state, &src, dir.path(), false, ocr_jobs(&f, eco), Read::Skip, true).await {
                    Ok((pdf, sidecar, _)) => {
                        let extra = meaningful(&sidecar);
                        if extra > meaningful(&text) {
                            text = sidecar;
                        } else if extra >= 40 && !text.contains(sidecar.trim()) {
                            text = format!("{text}\n{}", sidecar.trim());
                        }
                        archive_pdf = pdf;
                        pdfa_state = if archive_pdf.is_some() { 1 } else { 2 };
                    }
                    Err(e) => {
                        // Passwortgeschützt, digital signiert, beschädigt … – Original bleibt nutzbar
                        tracing::info!("PDF/A {id}: nicht möglich – {e:#}");
                        pdfa_state = 2;
                    }
                },
                None => pdfa_state = 2,
            }
        }
    }

    // Neu gelesen, aber deutlich schlechter als vorher (oder gescheitert): alles bleibt beim Alten
    if reread {
        let score = |t: &str| meaningful(t) as f32 * quality(t);
        if score(&text) < score(&old_text) * 0.95 {
            tracing::info!("Texterkennung {id}: neu gelesen, aber nicht besser – vorhandener Text bleibt");
            text = old_text;
            archive_pdf = None;
            pdfa_state = pdfa_before;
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
        // Unterschriebene Fassung und Original haben denselben Text – trotzdem ist keines ein Duplikat
        let (want_extract, want_similar) = (f.extract, f.similar && !sealed);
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
    // „Kein Duplikat“ geklickt? Dann bleibt es dabei, auch beim erneuten Verarbeiten.
    if similar.is_some() {
        let dismissed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM notices_dismissed WHERE key = ?)").bind(format!("similar:{id}")).fetch_one(&state.db).await.unwrap_or(false);
        if dismissed {
            similar = None;
        }
    }
    let mark_other = similar.clone().filter(|o| o.as_str() > id);
    // (neueres, älteres) – Wort für Wort gleiche Doppel sortiert NexoraVault nach dem Speichern selbst aus
    let duplicate = match (&similar, &mark_other) {
        (_, Some(o)) => Some((o.clone(), id.to_string())),
        (Some(o), None) => Some((id.to_string(), o.clone())),
        _ => None,
    };
    if mark_other.is_some() {
        similar = None;
    }

    // Neue Dokumente einmalig automatisch zuordnen (Regeln + Gelerntes); Vorhandenes bleibt.
    // „Erneut lesen“ holt das nach (z. B. nach einem Update oder wenn erst jetzt Text da ist) –
    // gesetzte Absender/Arten/Speicherpfade bleiben dabei unangetastet.
    // Wartet die Texterkennung auf die Nacht, wird erst danach zugeordnet (dann mit Text).
    // Erst berechnen (nur lesen), dann alles in einem Rutsch schreiben.
    let mut assign_now = !matched && !deferred;
    let mut assignment = if assign_now {
        crate::matching::assign(&state.db, &space, &title, &text).await.map_err(|e| tracing::warn!("Zuordnung {id}: {e:#}")).ok()
    } else {
        None
    };
    let (_, auto_corr, auto_types, _) = crate::matching::auto_flags(&state.db, &space).await;
    let detected = match &assignment {
        Some(a) if f.auto_detect && ((auto_corr && a.correspondent.is_none()) || (auto_types && a.doc_type.is_none())) && meaningful(&text) >= 40 => {
            let own = own_names(state, &space, created_by.as_deref()).await;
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
    // Inzwischen verschoben? Dann gehört alles Zugeordnete (Tags, Absender, Doppel) zum alten Bereich
    // und darf nicht in den neuen – dort wird das Dokument gleich noch einmal zugeordnet.
    let space_now: Option<String> = sqlx::query_scalar("SELECT space_id FROM documents WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
    let moved = space_now.as_deref() != Some(space.as_str());
    let (mut mark_other, mut duplicate) = (mark_other, duplicate);
    if moved {
        (assignment, similar, mark_other, duplicate) = (None, None, None, None);
        assign_now = false;
    }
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
    sqlx::query("UPDATE documents SET content = ?, has_archive = ?, has_thumb = ?, doc_date = ?, extracted = ?, amount_cents = ?, simhash = ?, similar_to = ?, needs_ocr = ?, matched = matched OR ?, pdfa = ?, reread = ? WHERE id = ?")
        .bind(&text)
        .bind(has_archive)
        .bind(has_thumb)
        .bind(&suggested_date)
        .bind(&extracted)
        .bind(amount)
        .bind(hash)
        .bind(&similar)
        .bind(deferred || pdfa_later || (reread_wanted && !reread))
        .bind(assign_now)
        .bind(pdfa_state)
        .bind(reread_wanted && !reread)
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
    crate::sign::document_read(&mut tx, id, &text).await?;
    tx.commit().await?;
    if moved {
        return Ok(None);
    }
    if let Some((newer, older)) = &duplicate {
        // Schreibsperre halten wir hier schon
        if let Err(e) = crate::trash::trash_duplicate(state, newer, older, true).await {
            tracing::warn!("Duplikat {newer}: {e:#}");
        }
    }
    // Nichtssagenden Titel („Scan 2026-12-01“) durch einen passenden ersetzen – erst wenn Text da ist
    // (rechnet ohne Schreibsperre und nimmt sie sich nur zum Speichern)
    drop(_write);
    if f.auto_title && !deferred && meaningful(&text) >= 40 {
        match crate::autotitle::apply(state, id).await {
            Ok(Some(t)) => tracing::info!("Dokument {id}: Titel „{t}“ vergeben"),
            Ok(None) => {}
            Err(e) => tracing::warn!("Titel für {id}: {e:?}"),
        }
    }
    let _write = state.write_lock.lock().await;
    crate::mirror::touch(state);
    // Brief zum vorhandenen Vertrag ablegen (Vertrags-/Kundennummer) oder eindeutigen Vertrag anlegen
    // (nicht für unterschriebene Fassungen – die hängen schon am Vertrag des Originals)
    if !sealed && (ex.contract_sure || !ex.contract_number.is_empty() || !ex.customer_number.is_empty()) {
        match crate::suggest::auto_contract(state, id).await {
            Ok(Some(cid)) => tracing::info!("Vertrag {cid} aus Dokument {id} angelegt"),
            Ok(None) => {}
            Err(e) => tracing::warn!("Vertrag aus {id} anlegen: {e:#}"),
        }
    }

    // Scan ohne lesbaren Text: sagen, warum – statt das Dokument stumm leer zu lassen
    let note = if needs_ocr && !deferred && meaningful(&text) < 40 {
        if !tools().ocrmypdf && !tools().tesseract {
            "Kein Text erkannt: Auf dem Server ist keine Texterkennung eingerichtet. Bitte sag dem Administrator Bescheid.".to_string()
        } else if let Some(e) = ocr_error {
            {
                tracing::warn!("Texterkennung {id}: {e}");
                let low = e.to_lowercase();
                if low.contains("encrypted") || low.contains("password") {
                    "Kein Text erkannt: Das PDF ist mit einem Passwort geschützt. Lade bitte eine Version ohne Passwort hoch.".to_string()
                } else if low.contains("traineddata") || low.contains("language") {
                    "Kein Text erkannt: Auf dem Server fehlen die Sprachdaten für die Texterkennung. Bitte sag dem Administrator Bescheid.".to_string()
                } else {
                    "Kein Text erkannt: Die Texterkennung hat bei dieser Datei nicht geklappt. Du kannst es später über „Erneut verarbeiten“ noch einmal versuchen.".to_string()
                }
            }
        } else {
            "Kein Text erkannt: Das Dokument enthält keine lesbare Schrift (leere Seite, Foto oder sehr unscharf).".to_string()
        }
    } else {
        String::new()
    };
    Ok(Some(note))
}

/// Namen, die in Briefen als Empfänger stehen (Bereich, Mitglieder) – nie als Absender anlegen.
/// Den vollen Namen aus dem Profil nur von dem, der das Dokument selbst hochgeladen hat (`by`):
/// Am Ergebnis der Erkennung ließe sich sonst der private Name anderer Mitglieder erraten.
pub(crate) async fn own_names(state: &AppState, space: &str, by: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = sqlx::query_scalar("SELECT name FROM spaces WHERE id = ?").bind(space).fetch_all(&state.db).await.unwrap_or_default();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT u.username, u.display_name, CASE WHEN u.id = ? THEN u.full_name ELSE '' END FROM users u JOIN space_members m ON m.user_id = u.id WHERE m.space_id = ?",
    )
    .bind(by)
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

/// Zeitgrenzen je Programmlauf. Reichlich bemessen auch für einen Raspberry Pi; nur präparierte
/// Dateien brauchen länger.
const TEXT_TIME: Duration = Duration::from_secs(180);
const IMAGE_TIME: Duration = Duration::from_secs(90);
const PAGE_OCR_TIME: Duration = Duration::from_secs(300);
/// ocrmypdf: begrenzt ohnehin die Zeit für das ganze Dokument
const OCR_TIME: Duration = Duration::from_secs(1800);
/// Gründlich nachlesen (alle Seiten neu, höher aufgelöst) nur bis zu so vielen Seiten
const MAX_THOROUGH_PAGES: usize = 150;

async fn pdftotext(pdf: &Path, dir: &Path) -> Result<String> {
    let mut cmd = tool("pdftotext", dir, 1);
    cmd.args(["-enc", "UTF-8", "-q"]).arg(pdf).arg("-");
    let o = output_group(cmd, dir, TEXT_TIME).await?;
    anyhow::ensure!(o.ok, "pdftotext fehlgeschlagen");
    Ok(String::from_utf8_lossy(&o.stdout).replace('\u{c}', "\n"))
}

/// Archivfassungen darüber werden nicht übernommen (der erkannte Text schon)
pub fn max_archive(state: &AppState) -> u64 {
    (2 * state.cfg.max_upload_bytes as u64).clamp(256 * 1024 * 1024, 1024 * 1024 * 1024)
}

/// Ergebnis eines Programms lesen, aber nie mehr als `max` Bytes. `None` = größer.
async fn read_limited(path: &Path, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    use tokio::io::AsyncReadExt;
    let f = tokio::fs::File::open(path).await?;
    if f.metadata().await?.len() > max {
        return Ok(None);
    }
    let mut out = Vec::new();
    f.take(max + 1).read_to_end(&mut out).await?;
    Ok((out.len() as u64 <= max).then_some(out))
}

/// Befehl, mit dem sich NexoraVault selbst zum PDF-Auslesen aufruft (siehe main.rs)
pub const PDFTEXT_ARG: &str = "__pdftext";

/// Word- und LibreOffice-Textdokumente (z. B. Verträge als .docx)
fn office(mime: &str) -> bool {
    matches!(mime, "application/vnd.openxmlformats-officedocument.wordprocessingml.document" | "application/vnd.oasis.opendocument.text")
}

/// Text aus .docx/.odt: ein ZIP mit einer XML-Datei. Gelesen werden höchstens 20 MB davon.
pub fn office_text(data: &[u8]) -> Option<String> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).ok()?;
    let name = ["word/document.xml", "content.xml"].into_iter().find(|n| zip.index_for_name(n).is_some())?;
    let mut raw = Vec::new();
    zip.by_name(name).ok()?.take(20 * 1024 * 1024).read_to_end(&mut raw).ok()?;
    let xml = String::from_utf8_lossy(&raw);
    let (mut out, mut rest) = (String::new(), xml.as_ref());
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let Some(gt) = rest[lt..].find('>') else { break };
        let tag = &rest[lt + 1..lt + gt];
        match tag.split([' ', '/']).find(|p| !p.is_empty()).unwrap_or("") {
            "w:p" | "text:p" | "text:h" | "w:tr" | "table:table-row" if tag.starts_with('/') => out.push('\n'),
            "w:br" | "text:line-break" => out.push('\n'),
            "w:tab" | "text:tab" | "text:s" => out.push(' '),
            "w:tc" | "table:table-cell" if tag.starts_with('/') => out.push(' '),
            _ => {}
        }
        rest = &rest[lt + gt + 1..];
    }
    Some(out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

pub const PDFJOB_ARG: &str = "__pdfjob";

/// Läuft im eigenen Prozess: `<aufgabe> <eingabe> <zusatz> <ausgabe>`. Rückgabe 3 = verständliche
/// Meldung auf stderr.
pub fn pdfjob_main(args: &[String]) -> i32 {
    let [mode, input, extra, out] = args else { return 2 };
    let (Ok(data), Ok(extra)) = (std::fs::read(input), std::fs::read(extra)) else { return 2 };
    match crate::signpdf::job(mode, &data, &extra) {
        Ok(v) => i32::from(std::fs::write(out, v).is_err()) * 2,
        Err(e) => {
            eprint!("{e}");
            3
        }
    }
}

/// Platz für eine PDF-Bearbeitung. Vor dem Lesen der Datei holen – so halten Wartende nichts im Speicher.
pub struct PdfSlot(#[allow(dead_code)] Slot);
#[allow(dead_code)]
enum Slot {
    User(crate::gate::Permit),
    Seal(tokio::sync::SemaphorePermit<'static>),
}

/// Zwei gleichzeitig (auf kleinen Geräten eine), je Person eine.
pub async fn pdf_slot(user: &str) -> std::result::Result<PdfSlot, String> {
    static SLOTS: OnceLock<crate::gate::Gate> = OnceLock::new();
    let gate = SLOTS.get_or_init(|| crate::gate::Gate::new(if crate::gate::ram_mb() < 3000 { 1 } else { 2 }, 1));
    let slot = gate.acquire(user, 1, Duration::from_secs(120)).await;
    slot.map(|p| PdfSlot(Slot::User(p))).ok_or_else(|| "Gerade werden viele PDFs bearbeitet. Bitte versuche es gleich noch einmal.".into())
}

/// PDF im Hilfsprozess bearbeiten (Aufgaben: signpdf::job). Präparierte Dateien, die beim Lesen
/// Gigabytes belegen, lassen nur den Hilfsprozess scheitern, nicht den Dienst.
pub async fn pdf_helper(mode: &str, input: &[u8], extra: &[u8]) -> std::result::Result<Vec<u8>, String> {
    if mode == "sheet" {
        // Versiegeln fertig unterschriebener Verträge hat einen eigenen Platz und wartet nie auf andere
        static SEAL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let slot = PdfSlot(Slot::Seal(SEAL.acquire().await.map_err(|e| e.to_string())?));
        return pdf_helper_in(&slot, mode, input, extra).await;
    }
    pdf_helper_for("", mode, input, extra).await
}

/// Wie [`pdf_helper`], auf den Anteil dieser Person angerechnet.
pub async fn pdf_helper_for(user: &str, mode: &str, input: &[u8], extra: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let slot = pdf_slot(user).await?;
    pdf_helper_in(&slot, mode, input, extra).await
}

/// So groß darf das Ergebnis höchstens werden: Verträge wie in sign.rs (25 MB) samt Nachweis-Seiten,
/// bearbeitete Dokumente das Doppelte des Originals (geprüft wird danach noch die Upload-Grenze).
fn max_result(mode: &str, input: usize, extra: usize) -> u64 {
    const MB: u64 = 1024 * 1024;
    match mode {
        "prepare" => 25 * MB + 4,
        "sheet" => 2 * (input + extra) as u64 + 25 * MB,
        _ => 2 * input as u64 + 25 * MB,
    }
}

/// Bearbeiten mit einem Platz aus [`pdf_slot`].
pub async fn pdf_helper_in(_slot: &PdfSlot, mode: &str, input: &[u8], extra: &[u8]) -> std::result::Result<Vec<u8>, String> {
    const FAILED: &str = "Das PDF ist zu aufwendig aufgebaut oder beschädigt. Drucke es als neues PDF („Als PDF speichern“) und versuche es damit.";
    const TOO_BIG: &str = "Das PDF ist zu groß oder wird beim Aufbereiten zu groß. Drucke es als neues PDF („Als PDF speichern“) und versuche es damit.";
    let max = max_result(mode, input.len(), extra.len());
    if cfg!(test) {
        // Im Test ist „das eigene Programm“ das Testprogramm
        return crate::signpdf::job(mode, input, extra).and_then(|v| if v.len() as u64 > max { Err(TOO_BIG.into()) } else { Ok(v) });
    }
    let run = async {
        let dir = tempfile::Builder::new().prefix("nexoravault-").tempdir()?;
        let p = |n: &str| dir.path().join(n);
        tokio::fs::write(p("in"), input).await?;
        tokio::fs::write(p("extra"), extra).await?;
        // Dateigrenze knapp über dem Erlaubten: Mehr landet auch nicht im Temp-Verzeichnis
        let mut cmd = tool_with(&std::env::current_exe()?.to_string_lossy(), dir.path(), max.div_ceil(1024 * 1024) + 1, (crate::gate::ram_mb() / 4).clamp(768, 2048));
        cmd.arg(PDFJOB_ARG).arg(mode).arg(p("in")).arg(p("extra")).arg(p("out"));
        let time = Duration::from_secs(if mode == "edit" { 90 } else { 120 });
        let o = output_group(cmd, dir.path(), time).await?;
        anyhow::Ok(match o.code {
            Some(0) => read_limited(&p("out"), max).await?.ok_or_else(|| TOO_BIG.to_string()),
            Some(3) => Err(o.stderr.chars().take(400).collect()),
            _ => Err(FAILED.to_string()),
        })
    };
    run.await.unwrap_or_else(|e| {
        tracing::warn!("PDF-Hilfsprozess ({mode}): {e:#}");
        Err(FAILED.into())
    })
}

/// Läuft im eigenen Prozess: Datei auslesen, Text nach stdout.
pub fn pdftext_main(path: &str) {
    use std::io::Write;
    let Ok(data) = std::fs::read(path) else { return };
    let text = if data.starts_with(b"PK") { office_text(&data).unwrap_or_default() } else { pdf_extract::extract_text_from_mem(&data).unwrap_or_default() };
    let bytes = text.as_bytes();
    let _ = std::io::stdout().write_all(&bytes[..bytes.len().min(MAX_TEXT_BYTES as usize)]);
}

/// Text eines PDFs, das (noch) kein Dokument ist, z. B. eine Vorlage. Leer, wenn es keinen gibt.
pub async fn pdf_text(data: &[u8]) -> String {
    if cfg!(test) {
        return pdf_extract::extract_text_from_mem(data).unwrap_or_default();
    }
    let run = async {
        let dir = tempfile::Builder::new().prefix("nexoravault-").tempdir()?;
        let input = dir.path().join("in.pdf");
        tokio::fs::write(&input, data).await?;
        anyhow::Ok(extract_text(&input, dir.path()).await)
    };
    run.await.unwrap_or_default()
}

/// Eingebaute PDF-Auslese als Rückfall. Sie läuft in einem eigenen Prozess mit Speichergrenze:
/// Ein präpariertes PDF (z. B. endlos verschachtelt) kann den Stapelspeicher sprengen – das ließe
/// sich im Programm selbst nicht abfangen und würde den ganzen Dienst beenden.
async fn extract_text(input: &Path, dir: &Path) -> String {
    if tokio::fs::metadata(input).await.map_or(true, |m| m.len() > 20 * 1024 * 1024) {
        return String::new();
    }
    let Ok(exe) = std::env::current_exe() else { return String::new() };
    let mut cmd = tool(&exe.to_string_lossy(), dir, 1);
    cmd.arg(PDFTEXT_ARG).arg(input);
    match output_group(cmd, dir, Duration::from_secs(120)).await {
        Ok(o) if o.ok => String::from_utf8_lossy(&o.stdout).chars().take(2_000_000).collect(),
        _ => String::new(),
    }
}

/// Wie viele Seiten ocrmypdf gleichzeitig liest: die Kerne auf die aktiven Arbeiter verteilt
/// (Sparmodus höchstens 2). Läuft mit niedriger Priorität, bremst also nichts anderes aus.
fn ocr_jobs(f: &crate::features::Features, eco: bool) -> usize {
    let cpus = crate::features::machine().1.max(1);
    let jobs = max_jobs(f, eco);
    // Was andere Programme gerade brauchen, bleibt frei – so bleibt der Server auch unter Last
    // flüssig, und bei wenig Last wird mit voller Kraft gelesen.
    let busy = crate::features::cpu_busy() as usize;
    let free = (cpus * (100 - busy.min(100))).div_ceil(100).max(1);
    jobs.min(free).max(1)
}

fn max_jobs(f: &crate::features::Features, eco: bool) -> usize {
    let cpus = crate::features::machine().1.max(1);
    if eco { cpus.min(2) } else { (cpus / crate::features::workers(f).max(1)).clamp(1, 8) }
}

/// `thorough`: zweiter Versuch für schlecht gelesene Scans – alle Seiten neu, geradegezogen
/// und für die Erkennung höher aufgelöst.
/// Ergebnis: (durchsuchbares PDF, Text, Seitenzahl)
/// Texterkennung mit Archivfassung. Mit `pdfa` als PDF/A; klappt das nicht (Ghostscript scheitert
/// an manchen PDFs), wenigstens als normales durchsuchbares PDF – der Text ist wichtiger.
/// Ergebnis: (PDF, Text, Seitenzahl, ist PDF/A)
async fn ocr_archive(state: &AppState, input: &Path, dir: &Path, is_image: bool, jobs: usize, mode: Read, pdfa: bool) -> Result<(Option<Vec<u8>>, String, usize, bool)> {
    if pdfa {
        match ocrmypdf(state, input, dir, is_image, jobs, mode, true).await {
            Ok((pdf, text, pages)) => return Ok((pdf, text, pages, true)),
            Err(e) => tracing::info!("PDF/A nicht möglich, durchsuchbares PDF stattdessen: {e:#}"),
        }
    }
    let (pdf, text, pages) = ocrmypdf(state, input, dir, is_image, jobs, mode, false).await?;
    Ok((pdf, text, pages, false))
}

/// Wie ocrmypdf liest
#[derive(Clone, Copy, PartialEq)]
enum Read {
    /// Seiten mit Text überspringen (Scans)
    Skip,
    /// Zweiter Versuch für schlecht gelesene Scans: alle Seiten neu, geradegezogen, höher aufgelöst
    Thorough,
    /// Vorhandene (unsichtbare) Textschicht ersetzen, echten digitalen Text behalten
    Redo,
}

/// PDF mit vorhandenem Text selbst neu lesen. Ergebnis: (Archiv-PDF, gesamter Text, ist PDF/A)
/// `known`: der Text, den das PDF schon mitbringt
async fn redo_text(state: &AppState, input: &Path, dir: &Path, jobs: usize, pdfa: bool, known: &str) -> Result<(Option<Vec<u8>>, String, bool)> {
    let (mut pdf, mut sidecar, _, mut is_pdfa) = ocr_archive(state, input, dir, false, jobs, Read::Redo, pdfa).await?;
    let mut layer = layer_text(pdf.as_deref(), dir).await;
    // Ghostscript verliert beim PDF/A-Umwandeln manchmal die Textschicht (z. B. bei Scanner-PDFs
    // mit fehlerhaften Schriften oder fehlenden Schriftdateien) – dann lieber ein normales
    // durchsuchbares PDF
    if is_pdfa && tools().pdftotext && meaningful(&layer) * 2 < meaningful(&sidecar).max(meaningful(known)) {
        let (p, t, _) = ocrmypdf(state, input, dir, false, jobs, Read::Redo, false).await?;
        (pdf, sidecar, is_pdfa) = (p, t, false);
        layer = layer_text(pdf.as_deref(), dir).await;
    }
    // Die Textschicht des Ergebnisses enthält beides: digitalen Text und das neu Gelesene.
    // Ohne pdftotext bleibt nur das neu Gelesene (bei rein digitalen PDFs leer).
    let text = if meaningful(&layer) >= meaningful(&sidecar) { layer } else { sidecar };
    Ok((pdf, text, is_pdfa))
}

async fn layer_text(pdf: Option<&[u8]>, dir: &Path) -> String {
    let Some(pdf) = pdf.filter(|_| tools().pdftotext) else { return String::new() };
    let p = dir.join("neu-gelesen.pdf");
    if tokio::fs::write(&p, pdf).await.is_err() {
        return String::new();
    }
    pdftotext(&p, dir).await.unwrap_or_default()
}

/// Das PDF fehlt (`None`), wenn es über [`max_archive`] hinaus gewachsen ist.
async fn ocrmypdf(state: &AppState, input: &Path, dir: &Path, is_image: bool, jobs: usize, mode: Read, pdfa: bool) -> Result<(Option<Vec<u8>>, String, usize)> {
    let suffix = match (mode, pdfa) {
        (Read::Skip, false) => "",
        (Read::Thorough, false) => "2",
        (Read::Redo, false) => "r",
        (Read::Skip, true) => "a",
        (Read::Thorough, true) => "2a",
        (Read::Redo, true) => "ra",
    };
    let out = dir.join(format!("ocr{suffix}.pdf"));
    let sidecar = dir.join(format!("ocr{suffix}.txt"));
    let mut cmd = tool("ocrmypdf", dir, 2048);
    // Normalerweise ohne --deskew und --optimize: kosten je Seite mehrere Sekunden, machen die
    // Datei bis zu dreimal so groß und bringen bei ordentlichen Scans nichts (gemessen mit
    // ocrmypdf 14). Handyfotos sind dagegen fast immer schief – dort lohnt das Geradeziehen.
    cmd.arg("-l").arg(&state.cfg.ocr_languages).args(["--rotate-pages", "--output-type", if pdfa { "pdfa" } else { "pdf" }, "--optimize", "0", "--quiet"]);
    match mode {
        Read::Thorough => {
            cmd.args(["--force-ocr", "--deskew", "--oversample", "400"]);
        }
        // Verträgt sich nicht mit --deskew
        Read::Redo => {
            cmd.arg("--redo-ocr");
        }
        Read::Skip => {
            cmd.arg("--skip-text");
            if is_image {
                cmd.arg("--deskew");
            }
        }
    }
    if is_image {
        cmd.args(["--image-dpi", "300"]);
    }
    cmd.arg("--jobs").arg(jobs.to_string());
    cmd.arg("--sidecar").arg(&sidecar).arg(input).arg(&out);
    let output = output_group(cmd, dir, OCR_TIME).await.context("ocrmypdf")?;
    if !output.ok {
        anyhow::bail!("ocrmypdf: {}", output.stderr.lines().last().unwrap_or("Fehler"));
    }
    let pdf = read_limited(&out, max_archive(state)).await?;
    if pdf.is_none() {
        tracing::warn!("Texterkennung: durchsuchbares PDF ist zu groß und wird nicht übernommen, der Text schon");
    }
    let raw = read_limited(&sidecar, MAX_TEXT_BYTES).await.unwrap_or_default().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    // Seiten sind im Text durch Seitenvorschub getrennt
    let pages = raw.trim_end_matches('\u{c}').matches('\u{c}').count() + 1;
    let text = raw.replace("[OCR skipped on page(s) ", "").replace('\u{c}', "\n");
    Ok((pdf, text, pages))
}

/// Ein Programm hat seine Zeitgrenze überschritten.
#[derive(Debug, thiserror::Error)]
#[error("Zeitgrenze überschritten")]
struct TooSlow;

pub struct Output {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// nur das Ende (höchstens 64 KB)
    pub stderr: String,
}

/// Laufende Prozessgruppen und ihr Speicherverbrauch in Bytes
static GROUPS: Mutex<BTreeMap<i32, u64>> = Mutex::new(BTreeMap::new());

struct Group(i32);

impl Drop for Group {
    fn drop(&mut self) {
        GROUPS.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
        if self.0 > 0 {
            unsafe {
                libc::kill(-self.0, libc::SIGKILL);
            }
        }
    }
}

/// Belegter Speicher je Prozessgruppe (aus /proc)
fn group_memory(groups: &BTreeMap<i32, u64>) -> HashMap<i32, u64> {
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
    let mut out = HashMap::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !e.file_name().as_encoded_bytes().first().is_some_and(u8::is_ascii_digit) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
        // Nach dem Namen in Klammern: Zustand, Eltern, Gruppe … und als 22. Feld die belegten Seiten
        let Some((_, rest)) = stat.rsplit_once(')') else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        let (Some(Ok(group)), Some(Ok(pages))) = (f.get(2).map(|v| v.parse::<i32>()), f.get(21).map(|v| v.parse::<u64>())) else { continue };
        if groups.contains_key(&group) {
            *out.entry(group).or_default() += pages * page;
        }
    }
    out
}

/// Ist im Arbeitsordner fast nichts mehr frei (unter 128 MB bzw. 5 %)?
fn disk_full(dir: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else { return false };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    let (free, all) = (st.f_bavail as u64 * st.f_frsize as u64, st.f_blocks as u64 * st.f_frsize as u64);
    all > 0 && free < (all / 20).min(128 * 1024 * 1024)
}

/// Passt auf, solange ein Programm läuft: Alle zusammen dürfen höchstens drei Viertel des
/// Arbeitsspeichers belegen (mind. 768 MB) – sonst muss das größte aufhören. Und die Platte für
/// Zwischendateien darf nicht volllaufen.
async fn watch(group: i32, dir: &Path) -> anyhow::Error {
    let limit = (crate::gate::ram_mb() * 3 / 4).max(768) * 1024 * 1024;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let known = GROUPS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let used = group_memory(&known);
        if used.values().sum::<u64>() > limit && used.iter().max_by_key(|(g, n)| (**n, **g)).is_some_and(|(g, _)| *g == group) {
            return anyhow::anyhow!("zu viel Arbeitsspeicher belegt");
        }
        if disk_full(dir) {
            return std::io::Error::from_raw_os_error(28).into();
        }
    }
}

enum Stop {
    /// Mehr Ausgabe, als wir je brauchen
    Full(Vec<u8>),
    Io(std::io::Error),
}

async fn read_stdout(pipe: Option<tokio::process::ChildStdout>) -> std::result::Result<Vec<u8>, Stop> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    if let Some(p) = pipe {
        p.take(MAX_TEXT_BYTES).read_to_end(&mut out).await.map_err(Stop::Io)?;
    }
    if out.len() as u64 >= MAX_TEXT_BYTES { Err(Stop::Full(out)) } else { Ok(out) }
}

/// Fehlerausgabe bis zum Schluss lesen, aber nur das Ende behalten
async fn read_stderr(pipe: Option<tokio::process::ChildStderr>) -> std::result::Result<Vec<u8>, Stop> {
    use tokio::io::AsyncReadExt;
    const KEEP: usize = 64 * 1024;
    let (mut out, mut buf) = (Vec::new(), vec![0u8; 16 * 1024]);
    if let Some(mut p) = pipe {
        loop {
            let n = p.read(&mut buf).await.map_err(Stop::Io)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            if out.len() > 2 * KEEP {
                out.drain(..out.len() - KEEP);
            }
        }
    }
    Ok(out)
}

/// Programm ausführen – mit Grenzen für Zeit, Ausgabe, Speicher und Platte. Beendet am Ende (oder
/// beim Abbruch) die ganze Prozessgruppe: ocrmypdf startet tesseract und ghostscript, die sonst
/// weiterliefen.
pub async fn output_group(mut cmd: Command, dir: &Path, time: Duration) -> Result<Output> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
    let group = Group(child.id().map(|p| p as i32).unwrap_or(0));
    GROUPS.lock().unwrap_or_else(|e| e.into_inner()).insert(group.0, 0);
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let run = async {
        match tokio::try_join!(read_stdout(stdout), read_stderr(stderr)) {
            Ok((stdout, stderr)) => {
                let status = child.wait().await?;
                Ok(Output { ok: status.success(), code: status.code(), stdout, stderr: String::from_utf8_lossy(&stderr).into_owned() })
            }
            Err(Stop::Full(stdout)) => Ok(Output { ok: true, code: None, stdout, stderr: String::new() }),
            Err(Stop::Io(e)) => Err(e.into()),
        }
    };
    tokio::select! {
        r = run => r,
        _ = tokio::time::sleep(time) => Err(TooSlow.into()),
        e = watch(group.0, dir) => Err(e),
    }
}

async fn tesseract(state: &AppState, input: &Path) -> Result<String> {
    use tokio::io::AsyncReadExt;
    // Nur echte Bilder: Alles andere hält tesseract für eine Liste von Dateien und öffnet diese
    let mut head = Vec::new();
    tokio::fs::File::open(input).await?.take(16).read_to_end(&mut head).await?;
    anyhow::ensure!(crate::documents::is_ocr_image(&head), "tesseract: kein lesbares Bild");
    let dir = input.parent().unwrap_or(Path::new("/tmp"));
    let mut cmd = tool("tesseract", dir, 64);
    cmd.arg(input).arg("stdout").arg("-l").arg(&state.cfg.ocr_languages);
    let o = output_group(cmd, dir, PAGE_OCR_TIME).await?;
    anyhow::ensure!(o.ok, "tesseract: {}", o.stderr.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("Fehler"));
    Ok(String::from_utf8_lossy(&o.stdout).to_string())
}

/// Breite × Höhe aus dem Kopf einer PNG-Datei
fn png_pixels(head: &[u8]) -> Option<u64> {
    let n = |i: usize| head.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64);
    Some(n(16)? * n(20)?)
}

/// Texterkennung für gescannte PDFs ohne ocrmypdf: Seiten als Bild (pdftoppm), dann tesseract.
/// Schlanker als ocrmypdf (kein Python), erzeugt aber kein durchsuchbares PDF – der Text
/// landet in der Suche, das Original bleibt unverändert. Seite für Seite, damit immer nur ein Bild
/// im Arbeitsordner liegt; übergroße Seiten (über A0) werden verkleinert.
async fn ocr_pdf_pages(state: &AppState, pdf: &Path, dir: &Path, max_pages: u32) -> Result<String> {
    use tokio::io::AsyncReadExt;
    const MAX_PIXELS: u64 = 150_000_000;
    let prefix = dir.join("seite");
    let png = prefix.with_extension("png");
    let mut text = String::new();
    let (mut missing, mut read) = (0, 0);
    let mut last_error = None;
    for n in 1..=max_pages {
        let mut found = false;
        for size in [["-r", "300"], ["-scale-to", "10000"]] {
            let _ = tokio::fs::remove_file(&png).await;
            let mut cmd = tool("pdftoppm", dir, 256);
            cmd.args(size).args(["-gray", "-png", "-singlefile", "-f", &n.to_string(), "-l", &n.to_string()]).arg(pdf).arg(&prefix);
            match output_group(cmd, dir, IMAGE_TIME).await {
                Ok(o) if o.ok => {
                    let mut head = Vec::new();
                    if let Ok(f) = tokio::fs::File::open(&png).await {
                        f.take(24).read_to_end(&mut head).await?;
                    }
                    if png_pixels(&head).is_some_and(|p| p <= MAX_PIXELS) {
                        found = true;
                        break;
                    }
                }
                Ok(o) => {
                    last_error = Some(anyhow::anyhow!("pdftoppm: {}", o.stderr.lines().last().unwrap_or("Fehler")));
                    // Hinter der letzten Seite
                    if o.stderr.contains("Wrong page range") {
                        missing = 3;
                        break;
                    }
                }
                Err(e) => last_error = Some(e),
            }
        }
        if found {
            (missing, read) = (0, read + 1);
            text.push_str(&tesseract(state, &png).await.unwrap_or_default());
            text.push('\n');
        } else {
            // Eine kaputte Seite überspringen, nach dreien in Folge ist Schluss
            missing += 1;
        }
        if missing >= 3 {
            break;
        }
    }
    let _ = tokio::fs::remove_file(&png).await;
    match last_error {
        Some(e) if read == 0 => Err(e),
        _ => Ok(text),
    }
}

async fn thumbnail(pdf: &Path, dir: &Path) -> Result<Vec<u8>> {
    let prefix = dir.join("thumb");
    let mut cmd = tool("pdftoppm", dir, 16);
    cmd.args(["-q", "-png", "-singlefile", "-f", "1", "-l", "1", "-scale-to", "480"]).arg(pdf).arg(&prefix);
    let o = output_group(cmd, dir, IMAGE_TIME).await?;
    anyhow::ensure!(o.ok, "pdftoppm: {}", o.stderr.lines().last().unwrap_or("Fehler"));
    read_limited(&prefix.with_extension("png"), 16 * 1024 * 1024).await?.context("Vorschaubild zu groß")
}

/// Erstes Datum in einem kurzen Ausschnitt (z. B. direkt hinter „Vertragsbeginn“).
/// Für das Datum eines ganzen Dokuments: [`crate::dates::issue_date`].
pub fn find_date(text: &str) -> Option<String> {
    crate::dates::first(text)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, dir: &Path) -> Command {
        let mut c = tool("sh", dir, 1);
        c.arg("-c").arg(script);
        c
    }

    #[tokio::test]
    async fn programme_haben_grenzen() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        // Zeit: auch Unterprozesse werden beendet
        let start = std::time::Instant::now();
        let e = output_group(sh("sleep 30 & sleep 30", d), d, Duration::from_millis(300)).await.err().unwrap();
        assert!(e.is::<TooSlow>() && start.elapsed() < Duration::from_secs(5));
        assert!(plain_failure(&e).contains("aufwendig"));
        // Endlose Ausgabe: abgeschnitten statt gesammelt
        let o = output_group(sh("cat /dev/zero", d), d, Duration::from_secs(20)).await.unwrap();
        assert!(o.ok && o.stdout.len() as u64 == MAX_TEXT_BYTES);
        // Fehlerausgabe: nur das Ende
        let o = output_group(sh("head -c 3000000 /dev/zero >&2; echo Ende >&2; exit 7", d), d, Duration::from_secs(20)).await.unwrap();
        assert!(!o.ok && o.code == Some(7) && o.stderr.len() < 200_000 && o.stderr.ends_with("Ende\n"));
        // Dateigröße (hier 1 MB)
        let o = output_group(sh("head -c 3000000 /dev/zero > \"$HOME/gross\"", d), d, Duration::from_secs(20)).await;
        assert!(!o.unwrap().ok);
        // Speicherverbrauch wird je Gruppe gefunden
        let me = unsafe { libc::getpgrp() };
        assert!(group_memory(&BTreeMap::from([(me, 0)]))[&me] > 1_000_000);
    }

    #[tokio::test]
    async fn ergebnis_nur_bis_zur_grenze() {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), [1; 100]).unwrap();
        assert_eq!(read_limited(f.path(), 100).await.unwrap().unwrap().len(), 100);
        assert!(read_limited(f.path(), 99).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn seiten_einzeln_lesen_und_nur_echte_bilder() {
        use std::os::unix::fs::PermissionsExt;
        let t = crate::docs_sectest::T::new().await;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        // Drei Seiten; die zweite ist mit 300 dpi übergroß und wird verkleinert gelesen
        let pdftoppm = r#"#!/bin/sh
size="$1 $2"; page=$7
[ "$page" -gt 3 ] && { echo "Wrong page range given" >&2; exit 99; }
for out; do :; done
w='\000\000\001\000'; [ "$page" = 2 ] && [ "$size" = "-r 300" ] && w='\000\001\000\000'
printf "\211PNG\r\n\032\n\000\000\000\015IHDR$w$w$page$size" > "$out.png"
"#;
        let tesseract_sh = "#!/bin/sh\ntail -c +25 \"$1\"\n";
        for (name, script) in [("pdftoppm", pdftoppm), ("tesseract", tesseract_sh)] {
            std::fs::write(bin.join(name), script).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
        let text = ocr_pdf_pages(&t.state, Path::new("/dev/null"), dir.path(), 100).await.unwrap();
        assert_eq!(text, "1-r 300\n2-scale-to 10000\n3-r 300\n");
        assert_eq!(ocr_pdf_pages(&t.state, Path::new("/dev/null"), dir.path(), 1).await.unwrap(), "1-r 300\n");

        // Textdatei mit Bild-Endung: tesseract bekäme eine Liste fremder Pfade
        let list = dir.path().join("scan.png");
        std::fs::write(&list, "/var/lib/nexoravault/ablage/Ausweis.jpg\n").unwrap();
        assert!(tesseract(&t.state, &list).await.is_err());
        assert!(!crate::documents::is_image(b"/etc/x.jpg\n") && !crate::documents::is_image(b""));
        assert!(crate::documents::is_image(b"\0\0\0\x18ftypheic") && !crate::documents::is_ocr_image(b"\0\0\0\x18ftypheic"));
        assert!(crate::documents::is_ocr_image(b"II*\0....") && crate::documents::is_ocr_image(b"RIFF\x10\0\0\0WEBPVP8 "));
    }

    #[tokio::test]
    async fn waehrend_des_lesens_verschoben() {
        let t = crate::docs_sectest::T::new().await;
        let (alice, cookie, privat) = t.user("alice").await;
        let fam = t.space(&cookie, "Familie").await;
        sqlx::query("INSERT INTO tags (id, space_id, name, match_algo, match_text) VALUES ('schulden', ?, 'Schulden', 'any', 'Mahnung')").bind(&privat).execute(&t.state.db).await.unwrap();
        let doc = t.doc(&privat, &alice, "brief.txt", "Mahnung der Beispiel Inkasso GmbH über 100 Euro, bitte zahlen Sie sofort".as_bytes()).await;
        let lock = t.state.write_lock.clone().lock_owned().await;
        let (st, id) = (t.state.clone(), doc.clone());
        let job = tokio::spawn(async move { process(&st, &id, true, false).await });
        tokio::time::sleep(Duration::from_millis(800)).await;
        sqlx::query("UPDATE documents SET space_id = ? WHERE id = ?").bind(&fam).bind(&doc).execute(&t.state.db).await.unwrap();
        drop(lock);
        assert_eq!(job.await.unwrap().unwrap(), None);
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM document_tags WHERE document_id = ? AND tag_id = 'schulden'").bind(&doc).fetch_one(&t.state.db).await.unwrap();
        assert_eq!(n, 0);
        // Zweiter Durchgang im neuen Bereich
        assert_eq!(process(&t.state, &doc, true, false).await.unwrap(), Some(String::new()));
        let matched: bool = sqlx::query_scalar("SELECT matched FROM documents WHERE id = ?").bind(&doc).fetch_one(&t.state.db).await.unwrap();
        assert!(matched);
    }

    #[tokio::test]
    async fn warteschlange_reihum() {
        let t = crate::docs_sectest::T::new().await;
        let (a, _, sa) = t.user("alice").await;
        let (b, _, sb) = t.user("bob").await;
        for n in 0..4 {
            t.doc(&sa, &a, &format!("a{n}.txt"), format!("Stapel {n}").as_bytes()).await;
        }
        let single = t.doc(&sb, &b, "b.txt", b"einzeln").await;
        sqlx::query("UPDATE documents SET added_at = '2099-01-01T00:00:00Z' WHERE id = ?").bind(&single).execute(&t.state.db).await.unwrap();
        next_job(&t.state, true, "").await.unwrap().unwrap();
        assert_eq!(next_job(&t.state, true, "").await.unwrap().unwrap().0, single);
        for _ in 0..3 {
            assert!(next_job(&t.state, true, "").await.unwrap().is_some());
        }
        assert!(next_job(&t.state, true, "").await.unwrap().is_none());
        // Aufgeschobene Texterkennung: nur, wenn sie jetzt laufen darf
        sqlx::query("UPDATE documents SET status = 'done', needs_ocr = 1 WHERE id = ?").bind(&single).execute(&t.state.db).await.unwrap();
        assert!(next_job(&t.state, false, "").await.unwrap().is_none());
        assert_eq!(next_job(&t.state, true, "").await.unwrap().unwrap().0, single);
    }

    #[tokio::test]
    async fn voller_name_nur_vom_hochladenden() {
        let t = crate::docs_sectest::T::new().await;
        let (a, _, space) = t.user("alice").await;
        let (b, _, _) = t.user("bob").await;
        sqlx::query("UPDATE users SET full_name = 'Voller ' || username").execute(&t.state.db).await.unwrap();
        sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'viewer')").bind(&space).bind(&b).execute(&t.state.db).await.unwrap();
        let names = own_names(&t.state, &space, Some(&a)).await;
        assert!(names.contains(&"Voller alice".to_string()) && names.contains(&"bob".to_string()) && !names.contains(&"Voller bob".to_string()), "{names:?}");
    }

    #[test]
    fn text_quality() {
        let good = "Stadtwerke Musterstadt GmbH Rechnung Nr. RE-2024-00003 vom 25.01.2024 Gesamtbetrag 278,69 EUR Bitte überweisen Sie den Betrag bis zum 28.01.2024";
        let bad = "lI1| ii,; :: rnrn ¦ll Il1 ~~ ^^ ;ii; |l| ff1l ,,, ■■ lll 1I1I ' ° rnm";
        assert!(quality(good) > 0.85, "{}", quality(good));
        assert!(quality(bad) < 0.4, "{}", quality(bad));
    }

}

/// Fehler beim Verarbeiten in einfache Worte fassen – die technische Ursache steht im Protokoll.
fn plain_failure(e: &anyhow::Error) -> String {
    let io = e.chain().find_map(|c| c.downcast_ref::<std::io::Error>());
    if let Some(io) = io {
        if io.raw_os_error() == Some(28) || io.kind() == std::io::ErrorKind::StorageFull {
            return "Auf dem Server ist kein Speicherplatz mehr frei. Bitte sag dem Administrator Bescheid.".into();
        }
        if io.kind() == std::io::ErrorKind::NotFound {
            return "Die gespeicherte Datei fehlt. Lade das Dokument bitte noch einmal hoch.".into();
        }
        if io.kind() == std::io::ErrorKind::PermissionDenied {
            return "NexoraVault darf die Datei auf dem Server nicht lesen oder schreiben. Bitte sag dem Administrator Bescheid.".into();
        }
    }
    let text = format!("{e:#}").to_lowercase();
    if text.contains("entschlüssel") || text.contains("datei zu kurz") || text.contains("nicht verschlüsselt") {
        return "Die gespeicherte Datei ist beschädigt oder passt nicht zum Schlüssel. Lade das Dokument bitte noch einmal hoch.".into();
    }
    if e.is::<TooSlow>() {
        return "Dieses PDF ist ungewöhnlich aufwendig aufgebaut und lässt sich nicht auslesen. Drucke es als neues PDF („Als PDF speichern“) und lade das hoch.".into();
    }
    if text.contains("database is locked") || text.contains("busy") {
        return "Der Server war gerade sehr beschäftigt. Versuche es über „Erneut verarbeiten“ noch einmal.".into();
    }
    "Das Dokument konnte nicht verarbeitet werden. Versuche es über „Erneut verarbeiten“ noch einmal – klappt es wieder nicht, sag dem Administrator Bescheid.".into()
}
