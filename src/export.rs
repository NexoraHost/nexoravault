//! Export als ganz normaler Ordner (ZIP): alle Dokumente als Dateien, sortiert nach Bereich und
//! Absender, dazu Tabellen (CSV für Excel) und eine JSON-Datei mit allen Angaben. Jederzeit
//! nutzbar – auch ganz ohne NexoraVault. Wird beim Herunterladen gestreamt, nichts landet
//! zwischendurch auf der Platte.

use crate::{
    auth::{require_space, CurrentUser, Role},
    contracts,
    error::ApiResult,
    state::AppState,
    storage::{self, Variant},
};
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderValue},
    response::Response,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;

// ------------------------------------------------------------------ ZIP (streamend)

/// Minimaler ZIP-Schreiber ohne Zurückspulen: Einträge „gespeichert“ (PDFs/Bilder sind schon
/// komprimiert), UTF-8-Namen, ZIP64 für Archive über 4 GB.
pub struct ZipStream<W: Write> {
    w: W,
    offset: u64,
    entries: Vec<Entry>,
}

struct Entry {
    name: String,
    crc: u32,
    size: u64,
    offset: u64,
    time: u16,
    date: u16,
}

/// Datum als MS-DOS-Zeitstempel (für das Änderungsdatum der Datei im Explorer).
fn dos_datetime(date: &str) -> (u16, u16) {
    let d = chrono::NaiveDate::parse_from_str(date.get(..10).unwrap_or(""), "%Y-%m-%d").ok();
    match d {
        Some(d) => {
            use chrono::Datelike;
            let year = (d.year() - 1980).clamp(0, 127) as u16;
            (12 << 11, (year << 9) | ((d.month() as u16) << 5) | d.day() as u16)
        }
        None => (0, (45 << 9) | (1 << 5) | 1),
    }
}

impl<W: Write> ZipStream<W> {
    pub fn new(w: W) -> Self {
        Self { w, offset: 0, entries: Vec::new() }
    }

    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.w.write_all(bytes)?;
        self.offset += bytes.len() as u64;
        Ok(())
    }

    pub fn add(&mut self, name: &str, data: &[u8], date: &str) -> std::io::Result<()> {
        let crc = crc32fast::hash(data);
        let size = data.len() as u64;
        let big = size >= 0xFFFF_FFFF;
        let (time, ddate) = dos_datetime(date);
        let offset = self.offset;
        let mut h = Vec::with_capacity(64 + name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&(if big { 45u16 } else { 20u16 }).to_le_bytes());
        h.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8-Dateinamen
        h.extend_from_slice(&0u16.to_le_bytes()); // gespeichert
        h.extend_from_slice(&time.to_le_bytes());
        h.extend_from_slice(&ddate.to_le_bytes());
        h.extend_from_slice(&crc.to_le_bytes());
        let s32 = if big { 0xFFFF_FFFF } else { size as u32 };
        h.extend_from_slice(&s32.to_le_bytes());
        h.extend_from_slice(&s32.to_le_bytes());
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&(if big { 20u16 } else { 0 }).to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        if big {
            h.extend_from_slice(&1u16.to_le_bytes());
            h.extend_from_slice(&16u16.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
        }
        self.put(&h)?;
        self.put(data)?;
        self.entries.push(Entry { name: name.to_string(), crc, size, offset, time, date: ddate });
        Ok(())
    }

    pub fn finish(mut self) -> std::io::Result<W> {
        let cd_start = self.offset;
        let entries = std::mem::take(&mut self.entries);
        for e in &entries {
            let need_size = e.size >= 0xFFFF_FFFF;
            let need_off = e.offset >= 0xFFFF_FFFF;
            let mut extra = Vec::new();
            if need_size || need_off {
                let mut body = Vec::new();
                if need_size {
                    body.extend_from_slice(&e.size.to_le_bytes());
                    body.extend_from_slice(&e.size.to_le_bytes());
                }
                if need_off {
                    body.extend_from_slice(&e.offset.to_le_bytes());
                }
                extra.extend_from_slice(&1u16.to_le_bytes());
                extra.extend_from_slice(&(body.len() as u16).to_le_bytes());
                extra.extend_from_slice(&body);
            }
            let mut h = Vec::with_capacity(64 + e.name.len());
            h.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            h.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes()); // erstellt unter Unix
            h.extend_from_slice(&(if extra.is_empty() { 20u16 } else { 45 }).to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&e.time.to_le_bytes());
            h.extend_from_slice(&e.date.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            let s32 = if need_size { 0xFFFF_FFFF } else { e.size as u32 };
            h.extend_from_slice(&s32.to_le_bytes());
            h.extend_from_slice(&s32.to_le_bytes());
            h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // Kommentar
            h.extend_from_slice(&0u16.to_le_bytes()); // Disk
            h.extend_from_slice(&0u16.to_le_bytes()); // interne Attribute
            h.extend_from_slice(&((0o100644u32) << 16).to_le_bytes()); // rw-r--r--
            h.extend_from_slice(&(if need_off { 0xFFFF_FFFF } else { e.offset as u32 }).to_le_bytes());
            h.extend_from_slice(e.name.as_bytes());
            h.extend_from_slice(&extra);
            self.put(&h)?;
        }
        let cd_size = self.offset - cd_start;
        let count = entries.len() as u64;
        let zip64 = count >= 0xFFFF || cd_start >= 0xFFFF_FFFF || cd_size >= 0xFFFF_FFFF;
        if zip64 {
            let rec_off = self.offset;
            let mut r = Vec::new();
            r.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            r.extend_from_slice(&44u64.to_le_bytes());
            r.extend_from_slice(&((3u16 << 8) | 45).to_le_bytes());
            r.extend_from_slice(&45u16.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&count.to_le_bytes());
            r.extend_from_slice(&count.to_le_bytes());
            r.extend_from_slice(&cd_size.to_le_bytes());
            r.extend_from_slice(&cd_start.to_le_bytes());
            r.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&rec_off.to_le_bytes());
            r.extend_from_slice(&1u32.to_le_bytes());
            self.put(&r)?;
        }
        let mut end = Vec::new();
        end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        let c16 = if zip64 { 0xFFFF } else { count as u16 };
        end.extend_from_slice(&c16.to_le_bytes());
        end.extend_from_slice(&c16.to_le_bytes());
        end.extend_from_slice(&(if zip64 { 0xFFFF_FFFF } else { cd_size as u32 }).to_le_bytes());
        end.extend_from_slice(&(if zip64 { 0xFFFF_FFFF } else { cd_start as u32 }).to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        self.put(&end)?;
        self.w.flush()?;
        Ok(self.w)
    }
}

/// Schreibt in einen Kanal zur HTTP-Antwort (gepuffert). Bricht ab, wenn der Browser abbricht.
struct ChannelWriter {
    tx: tokio::sync::mpsc::Sender<bytes::Bytes>,
    buf: Vec<u8>,
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= 256 * 1024 {
            self.flush()?;
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let chunk = bytes::Bytes::from(std::mem::take(&mut self.buf));
            self.tx.blocking_send(chunk).map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Download abgebrochen"))?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ Namen und Tabellen

/// Datei-/Ordnername, der unter Windows, macOS und Linux funktioniert.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let short: String = trimmed.chars().take(100).collect();
    let short = short.trim().to_string();
    // Reservierte Windows-Namen
    let upper = short.to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if short.is_empty() || reserved.contains(&upper.as_str()) {
        return fallback.to_string();
    }
    short
}

fn unique(path: String, ext: &str, used: &mut HashSet<String>) -> String {
    let mut candidate = format!("{path}{ext}");
    let mut n = 2;
    while !used.insert(candidate.to_lowercase()) {
        candidate = format!("{path} ({n}){ext}");
        n += 1;
    }
    candidate
}

/// CSV für Excel (Semikolon, UTF-8 mit BOM).
fn csv(rows: &[Vec<String>]) -> Vec<u8> {
    let mut out = String::from("\u{feff}");
    for row in rows {
        let line: Vec<String> = row
            .iter()
            .map(|f| {
                // Formeln in Excel nicht ausführen lassen
                let f = if f.starts_with(['=', '+', '-', '@']) { format!("'{f}") } else { f.clone() };
                if f.contains([';', '"', '\n', '\r']) {
                    format!("\"{}\"", f.replace('"', "\"\""))
                } else {
                    f
                }
            })
            .collect();
        out.push_str(&line.join(";"));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

fn euro(cents: i64) -> String {
    format!("{},{:02}", cents / 100, (cents % 100).abs())
}

fn ext_of(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 5 && e.chars().all(char::is_alphanumeric))
        .map(|e| format!(".{}", e.to_lowercase()))
        .unwrap_or_default()
}

// ------------------------------------------------------------------ Handler

#[derive(Deserialize)]
pub struct ExportQuery {
    space_id: Option<String>,
    /// Steuer-Export: nur Dokumente dieses Jahres …
    year: Option<i32>,
    /// … mit diesem Tag (z. B. „Steuer“)
    tag_id: Option<String>,
}

#[derive(sqlx::FromRow)]
struct DocRow {
    id: String,
    space_id: String,
    space_name: String,
    title: String,
    doc_date: Option<String>,
    added_at: String,
    original_name: String,
    mime: String,
    has_archive: bool,
    notes: String,
    content: String,
    correspondent: Option<String>,
    doc_type: Option<String>,
    tags: Option<String>,
    amount_cents: Option<i64>,
    similar_to: Option<String>,
}

const README: &str = "NexoraVault – Export\r
====================\r
\r
Dieser Ordner enthält alle Dokumente als ganz normale Dateien – lesbar mit jedem Programm,\r
ohne NexoraVault.\r
\r
<Bereich>/<Absender>/<Datum> <Titel>.pdf   das Dokument (bei Scans: durchsuchbare PDF-Fassung)\r
<Bereich>/<Absender>/Originale/...          die ursprünglich hochgeladene Datei, falls abweichend\r
dokumente.csv                               Übersicht aller Dokumente (mit Excel/LibreOffice öffnen)\r
vertraege.csv, fristen.csv                  Verträge und Fristen\r
nexoravault.json                            alle Angaben maschinenlesbar, inkl. erkanntem Text\r
\r
Das Änderungsdatum jeder Datei ist das Dokumentdatum – im Dateimanager nach Datum sortierbar.\r
";

pub async fn export(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ExportQuery>) -> ApiResult<Response> {
    if let Some(space) = &q.space_id {
        require_space(&state, &user, space, Role::Viewer).await?;
    }
    let space = q.space_id.as_deref();
    let tax = q.year.is_some();
    if tax && !crate::features::load(&state).await.tax {
        return Err(crate::error::bad("Der Steuer-Export ist abgeschaltet (Einstellungen → Funktionen)"));
    }
    if q.year.is_some_and(|y| !(1900..=2200).contains(&y)) {
        return Err(crate::error::bad("Ungültiges Jahr"));
    }
    let year = q.year.map(|y| y.to_string());
    let docs: Vec<DocRow> = sqlx::query_as(
        "SELECT d.id, d.space_id, s.name AS space_name, d.title, d.doc_date, d.added_at, d.original_name, d.mime, d.has_archive, d.notes, d.content, d.amount_cents, d.similar_to,
                (SELECT name FROM correspondents WHERE id = d.correspondent_id) AS correspondent,
                (SELECT name FROM doc_types WHERE id = d.doc_type_id) AS doc_type,
                (SELECT group_concat(t.name, ', ') FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id) AS tags
         FROM documents d JOIN spaces s ON s.id = d.space_id
         WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR d.space_id = ?)
           AND (? IS NULL OR substr(COALESCE(d.doc_date, d.added_at), 1, 4) = ?)
           AND (? IS NULL OR d.id IN (SELECT document_id FROM document_tags WHERE tag_id = ?))
         ORDER BY s.name, COALESCE(d.doc_date, substr(d.added_at, 1, 10))",
    )
    .bind(&user.id)
    .bind(space)
    .bind(space)
    .bind(&year)
    .bind(&year)
    .bind(&q.tag_id)
    .bind(&q.tag_id)
    .fetch_all(&state.db)
    .await?;

    // Pfade festlegen
    let mut used = HashSet::new();
    let mut paths: HashMap<String, (String, Option<String>)> = HashMap::new(); // id → (Hauptdatei, Original)
    for d in &docs {
        let folder = format!("{}/{}", safe_name(&d.space_name, "Bereich"), safe_name(d.correspondent.as_deref().unwrap_or("Ohne Absender"), "Ohne Absender"));
        let date = d.doc_date.clone().unwrap_or_else(|| d.added_at.chars().take(10).collect());
        let base = format!("{date} {}", safe_name(&d.title, "Dokument"));
        let orig_ext = ext_of(&d.original_name);
        let original_is_pdf = d.mime == "application/pdf";
        if d.has_archive {
            let main = unique(format!("{folder}/{base}"), ".pdf", &mut used);
            let orig = unique(format!("{folder}/Originale/{base}"), if orig_ext.is_empty() { ".bin" } else { &orig_ext }, &mut used);
            paths.insert(d.id.clone(), (main, Some(orig)));
        } else {
            let ext = if original_is_pdf { ".pdf".to_string() } else { orig_ext.clone() };
            paths.insert(d.id.clone(), (unique(format!("{folder}/{base}"), &ext, &mut used), None));
        }
    }

    // Tabellen und JSON
    let mut doc_rows = vec![["Bereich", "Datei", "Original", "Titel", "Datum", "Absender", "Dokumentart", "Tags", "Betrag (erkannt)", "Notizen", "Hinzugefügt", "Ursprünglicher Dateiname", "ID"]
        .map(String::from)
        .to_vec()];
    let mut doc_json = Vec::new();
    for d in &docs {
        let (main, orig) = &paths[&d.id];
        doc_rows.push(vec![
            d.space_name.clone(),
            main.clone(),
            orig.clone().unwrap_or_default(),
            d.title.clone(),
            d.doc_date.clone().unwrap_or_default(),
            d.correspondent.clone().unwrap_or_default(),
            d.doc_type.clone().unwrap_or_default(),
            d.tags.clone().unwrap_or_default(),
            match (d.amount_cents, &d.similar_to) {
                (Some(a), None) => euro(a),
                (Some(a), Some(_)) => format!("{} (mögliches Doppel, nicht in Summe)", euro(a)),
                _ => String::new(),
            },
            d.notes.clone(),
            d.added_at.clone(),
            d.original_name.clone(),
            d.id.clone(),
        ]);
        doc_json.push(json!({
            "id": d.id, "bereich": d.space_name, "datei": main, "original": orig, "titel": d.title, "datum": d.doc_date,
            "absender": d.correspondent, "dokumentart": d.doc_type,
            "schlagwoerter": d.tags.as_deref().map(|t| t.split(", ").collect::<Vec<_>>()).unwrap_or_default(), "betrag_cent": d.amount_cents,
            "notizen": d.notes, "hinzugefuegt": d.added_at, "ursprünglicher_dateiname": d.original_name, "text": d.content,
        }));
    }

    let space_names: HashMap<String, String> = docs.iter().map(|d| (d.space_id.clone(), d.space_name.clone())).collect();
    let mut space_names = space_names;
    for (id, name) in sqlx::query_as::<_, (String, String)>("SELECT s.id, s.name FROM spaces s JOIN space_members m ON m.space_id = s.id WHERE m.user_id = ?").bind(&user.id).fetch_all(&state.db).await? {
        space_names.insert(id, name);
    }
    let links: Vec<(String, String)> = sqlx::query_as("SELECT contract_id, document_id FROM contract_documents").fetch_all(&state.db).await?;
    let today = contracts::today();
    let mut contract_rows = vec![[
        "Bereich", "Vertrag", "Anbieter", "Kategorie", "Vertragsnummer", "Kundennummer", "Betrag (€)", "Zahlweise", "Beginn", "Mindestlaufzeit (Monate)", "Verlängerung",
        "Kündigungsfrist", "Kündigen bis", "Endet am", "Gekündigt am", "Notizen", "Dokumente",
    ]
    .map(String::from)
    .to_vec()];
    let mut contract_json = Vec::new();
    for c in contracts::load_for_user(&state, &user.id, space).await? {
        let status = c.status(today);
        let docs_of: Vec<String> = links.iter().filter(|(cid, _)| *cid == c.id).filter_map(|(_, did)| paths.get(did).map(|p| p.0.clone())).collect();
        let interval = match c.billing_interval.as_str() {
            "monthly" => "monatlich",
            "quarterly" => "vierteljährlich",
            "halfyearly" => "halbjährlich",
            "yearly" => "jährlich",
            "once" => "einmalig",
            _ => "–",
        };
        let renewal = match c.renewal_mode.as_str() {
            "renew" => format!("verlängert sich um {} Monate", c.renewal_months),
            "open" => "danach unbefristet".into(),
            _ => "endet automatisch".into(),
        };
        let unit = match c.notice_unit.as_str() {
            "days" => "Tage",
            "weeks" => "Wochen",
            _ => "Monate",
        };
        contract_rows.push(vec![
            space_names.get(&c.space_id).cloned().unwrap_or_default(),
            c.title.clone(),
            c.provider.clone(),
            c.category.clone(),
            c.contract_number.clone(),
            c.customer_number.clone(),
            euro(c.amount_cents),
            interval.into(),
            c.start_date.clone().unwrap_or_default(),
            c.initial_term_months.to_string(),
            renewal,
            format!("{} {unit}", c.notice_value),
            status.cancel_by.map(|d| d.to_string()).unwrap_or_default(),
            status.earliest_end.map(|d| d.to_string()).or(c.ends_on.clone()).unwrap_or_default(),
            c.cancelled_on.clone().unwrap_or_default(),
            c.notes.clone(),
            docs_of.join(" | "),
        ]);
        let mut v = contracts::with_status(c, today);
        v["dokumente"] = json!(docs_of);
        contract_json.push(v);
    }

    let deadlines: Vec<(String, String, String, String, Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT space_id, title, kind, due_date, done_at, document_id, notes FROM deadlines
         WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR space_id = ?) ORDER BY due_date",
    )
    .bind(&user.id)
    .bind(space)
    .bind(space)
    .fetch_all(&state.db)
    .await?;
    let mut deadline_rows = vec![["Bereich", "Frist", "Art", "Fällig am", "Erledigt am", "Dokument", "Notizen"].map(String::from).to_vec()];
    let mut deadline_json = Vec::new();
    for (sid, title, kind, due, done, doc, notes) in deadlines {
        let kind_de = match kind.as_str() {
            "payment" => "Zahlung",
            "warranty" => "Garantie",
            "renewal" => "Verlängerung",
            "tax" => "Steuer",
            _ => "Sonstiges",
        };
        let doc_path = doc.as_ref().and_then(|d| paths.get(d)).map(|p| p.0.clone()).unwrap_or_default();
        deadline_rows.push(vec![space_names.get(&sid).cloned().unwrap_or_default(), title.clone(), kind_de.into(), due.clone(), done.clone().unwrap_or_default(), doc_path.clone(), notes.clone()]);
        deadline_json.push(json!({"bereich": space_names.get(&sid), "titel": title, "art": kind_de, "faellig": due, "erledigt": done, "dokument": doc_path, "notizen": notes}));
    }

    let now = crate::state::now();
    let stamp: String = now.chars().take(10).collect();
    let root = match q.year {
        Some(y) => format!("NexoraVault-Steuer-{y}"),
        None => format!("NexoraVault-Export-{stamp}"),
    };
    let summary: Value = json!({
        "programm": "NexoraVault", "version": env!("CARGO_PKG_VERSION"), "exportiert_am": now, "exportiert_von": user.username,
        "dokumente": doc_json, "vertraege": contract_json, "fristen": deadline_json,
    });
    let meta_files: Vec<(String, Vec<u8>)> = if tax {
        // Steuer: Dokumente + Summen je Absender (erkannte Beträge – bitte prüfen)
        let mut sums: std::collections::BTreeMap<String, (i64, i64, i64)> = Default::default();
        for d in &docs {
            let e = sums.entry(d.correspondent.clone().unwrap_or_else(|| "Ohne Absender".into())).or_default();
            e.0 += 1;
            // Mögliche Doppel-Scans nicht doppelt zählen (stehen trotzdem in dokumente.csv)
            if let Some(a) = d.amount_cents.filter(|_| d.similar_to.is_none()) {
                e.1 += 1;
                e.2 += a;
            }
        }
        let mut rows = vec![["Absender", "Dokumente", "davon mit erkanntem Betrag", "Summe (erkannt)"].map(String::from).to_vec()];
        let total: i64 = sums.values().map(|v| v.2).sum();
        for (name, (n, with, sum)) in sums {
            rows.push(vec![name, n.to_string(), with.to_string(), euro(sum)]);
        }
        rows.push(vec!["Gesamt".into(), docs.len().to_string(), String::new(), euro(total)]);
        let readme = format!(
            "NexoraVault – Steuer-Export {}\r\n\r\nAlle Dokumente des Jahres{}, sortiert nach Bereich und Absender.\r\n\r\ndokumente.csv   Übersicht mit erkanntem Betrag\r\nsummen.csv      Summen je Absender\r\n\r\nDie Beträge wurden automatisch aus dem Text erkannt – bitte vor der Steuererklärung prüfen.\r\n",
            q.year.unwrap_or_default(),
            if q.tag_id.is_some() { " mit dem gewählten Tag" } else { "" }
        );
        vec![
            ("LIESMICH.txt".into(), readme.into_bytes()),
            ("dokumente.csv".into(), csv(&doc_rows)),
            ("summen.csv".into(), csv(&rows)),
        ]
    } else {
        vec![
            ("LIESMICH.txt".into(), README.as_bytes().to_vec()),
            ("dokumente.csv".into(), csv(&doc_rows)),
            ("vertraege.csv".into(), csv(&contract_rows)),
            ("fristen.csv".into(), csv(&deadline_rows)),
            ("nexoravault.json".into(), serde_json::to_vec_pretty(&summary).unwrap_or_default()),
        ]
    };
    crate::audit::log(&state.db, Some(&user.id), space, if tax { "export.tax" } else { "export" }, space.unwrap_or("alle"), &format!("{} Dokumente", docs.len())).await;

    // Streamen
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(4);
    let jobs: Vec<(String, String, Option<String>, String)> =
        docs.iter().map(|d| (d.id.clone(), paths[&d.id].0.clone(), paths[&d.id].1.clone(), d.doc_date.clone().unwrap_or_else(|| d.added_at.clone()))).collect();
    let st = state.clone();
    let handle = tokio::runtime::Handle::current();
    let root_c = root.clone();
    tokio::task::spawn_blocking(move || {
        let run = || -> anyhow::Result<()> {
            let mut zip = ZipStream::new(ChannelWriter { tx, buf: Vec::new() });
            for (name, data) in &meta_files {
                zip.add(&format!("{root_c}/{name}"), data, &stamp)?;
            }
            // Eine unlesbare Datei darf nicht den ganzen Export abbrechen: Das ZIP wäre sonst ohne
            // Inhaltsverzeichnis (kaputt), obwohl der Browser „fertig“ meldet. Fehler kommen in FEHLER.txt.
            let mut failed: Vec<String> = Vec::new();
            for (id, main, orig, date) in jobs {
                let has_archive = orig.is_some();
                match handle.block_on(storage::read(&st, &id, if has_archive { Variant::Archive } else { Variant::Original })) {
                    Ok(data) => zip.add(&format!("{root_c}/{main}"), &data, &date)?,
                    Err(e) => {
                        tracing::warn!("Export: {main} nicht lesbar: {e:#}");
                        failed.push(format!("{main}: Datei fehlt oder ist beschädigt."));
                    }
                }
                if let Some(orig) = orig {
                    match handle.block_on(storage::read(&st, &id, Variant::Original)) {
                        Ok(data) => zip.add(&format!("{root_c}/{orig}"), &data, &date)?,
                        Err(e) => {
                            tracing::warn!("Export: {orig} nicht lesbar: {e:#}");
                            failed.push(format!("{orig}: Datei fehlt oder ist beschädigt."));
                        }
                    }
                }
            }
            if !failed.is_empty() {
                let text = format!(
                    "Diese {} Dateien konnten nicht gelesen werden und fehlen in diesem Export:\n\n{}\n",
                    failed.len(),
                    failed.join("\n")
                );
                zip.add(&format!("{root_c}/FEHLER.txt"), text.as_bytes(), &stamp)?;
            }
            zip.finish()?;
            Ok(())
        };
        if let Err(e) = run() {
            tracing::warn!("Export abgebrochen: {e:#}");
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok::<_, std::io::Error>(b), rx)) });
    let mut res = Response::new(Body::from_stream(stream));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"{root}.zip\"")).unwrap_or(HeaderValue::from_static("attachment")));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("Rechnung 03/2024: Strom?", "x"), "Rechnung 03_2024_ Strom_");
        assert_eq!(safe_name("  ..  ", "Dokument"), "Dokument");
        assert_eq!(safe_name("con", "Dokument"), "Dokument");
        assert_eq!(safe_name("../../etc/passwd", "x"), "_.._etc_passwd");
        let mut used = HashSet::new();
        assert_eq!(unique("a/b".into(), ".pdf", &mut used), "a/b.pdf");
        assert_eq!(unique("a/B".into(), ".pdf", &mut used), "a/B (2).pdf");
    }

    #[test]
    fn csv_is_excel_safe() {
        let out = String::from_utf8(csv(&[vec!["a;b".into(), "=HYPERLINK(1)".into(), "x\"y".into()]])).unwrap();
        assert_eq!(out, "\u{feff}\"a;b\";'=HYPERLINK(1);\"x\"\"y\"\r\n");
    }

    #[test]
    fn zip_is_readable() {
        let mut z = ZipStream::new(Vec::new());
        z.add("Ordner/Datei ä.txt", b"Hallo", "2024-03-01").unwrap();
        z.add("Ordner/zwei.pdf", b"%PDF-1.7", "2024-03-02").unwrap();
        let bytes = z.finish().unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut f = archive.by_name("Ordner/Datei ä.txt").unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut f, &mut s).unwrap();
        assert_eq!(s, "Hallo");
    }
}
