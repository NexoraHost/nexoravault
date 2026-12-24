//! Export als ganz normaler Ordner (ZIP): alle Dokumente als Dateien, sortiert nach Bereich und
//! Absender, dazu Tabellen (CSV für Excel) und eine JSON-Datei mit allen Angaben. Jederzeit
//! nutzbar – auch ganz ohne NexoraVault. Wird beim Herunterladen gestreamt, nichts landet
//! zwischendurch auf der Platte.

use crate::{
    auth::{require_space, CurrentUser, Role},
    contracts,
    error::{ApiError, ApiResult},
    slots::{Full, Slot, Slots},
    state::AppState,
    storage::{self, Variant},
};
use axum::{
    extract::{Query, State},
    http::{header, HeaderValue},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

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
    /// Größe im Archiv
    packed: u64,
    offset: u64,
    time: u16,
    date: u16,
    /// Größe und Prüfsumme stehen erst hinter den Daten (siehe [`ZipStream::text_start`])
    streamed: bool,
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
        self.header(name, crc32fast::hash(data), data.len() as u64, date)?;
        self.put(data)
    }

    /// Kopf eines Eintrags bekannter Größe; die Daten müssen direkt danach folgen.
    fn header(&mut self, name: &str, crc: u32, size: u64, date: &str) -> std::io::Result<()> {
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
        self.entries.push(Entry { name: name.to_string(), crc, size, packed: size, offset, time, date: ddate, streamed: false });
        Ok(())
    }

    /// Eintrag beginnen, dessen Größe noch nicht bekannt ist (Tabellen und JSON großer Archive
    /// entstehen Stück für Stück, statt komplett im Speicher zu liegen). Als „deflate“ mit
    /// unkomprimierten Blöcken – so erkennt jedes ZIP-Programm das Ende. Höchstens 4 GB.
    fn text_start(&mut self, name: &str, date: &str) -> std::io::Result<()> {
        let (time, ddate) = dos_datetime(date);
        let offset = self.offset;
        let mut h = Vec::with_capacity(30 + name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes());
        h.extend_from_slice(&0x0808u16.to_le_bytes()); // UTF-8-Namen, Größe folgt hinter den Daten
        h.extend_from_slice(&8u16.to_le_bytes()); // deflate
        h.extend_from_slice(&time.to_le_bytes());
        h.extend_from_slice(&ddate.to_le_bytes());
        h.extend_from_slice(&[0; 12]); // Prüfsumme und Größen
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        self.put(&h)?;
        self.entries.push(Entry { name: name.to_string(), crc: 0, size: 0, packed: 0, offset, time, date: ddate, streamed: true });
        Ok(())
    }

    fn text(&mut self, data: &[u8]) -> std::io::Result<()> {
        for block in data.chunks(0xFFFF) {
            let len = block.len() as u16;
            self.put(&[0])?; // nicht der letzte Block, unkomprimiert
            self.put(&len.to_le_bytes())?;
            self.put(&(!len).to_le_bytes())?;
            self.put(block)?;
            let e = self.entries.last_mut().expect("text_start fehlt");
            let mut crc = crc32fast::Hasher::new_with_initial(e.crc);
            crc.update(block);
            e.crc = crc.finalize();
            e.size += block.len() as u64;
            e.packed += block.len() as u64 + 5;
        }
        Ok(())
    }

    fn text_end(&mut self) -> std::io::Result<()> {
        let e = self.entries.last_mut().expect("text_start fehlt");
        e.packed += 5;
        let (crc, packed, size) = (e.crc, e.packed as u32, e.size as u32);
        self.put(&[1, 0, 0, 0xFF, 0xFF])?; // letzter, leerer Block
        self.put(&0x0807_4b50u32.to_le_bytes())?;
        self.put(&crc.to_le_bytes())?;
        self.put(&packed.to_le_bytes())?;
        self.put(&size.to_le_bytes())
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
            h.extend_from_slice(&(if e.streamed { 0x0808u16 } else { 0x0800 }).to_le_bytes());
            h.extend_from_slice(&(if e.streamed { 8u16 } else { 0 }).to_le_bytes());
            h.extend_from_slice(&e.time.to_le_bytes());
            h.extend_from_slice(&e.date.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            h.extend_from_slice(&(if need_size { 0xFFFF_FFFF } else { e.packed as u32 }).to_le_bytes());
            h.extend_from_slice(&(if need_size { 0xFFFF_FFFF } else { e.size as u32 }).to_le_bytes());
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

/// Laufende Exporte. Jeder hält ein Dokument im Speicher, aber keinen Thread – deshalb dürfen
/// auch langsame Downloads stundenlang laufen.
static SLOTS: Slots = Slots::new(6, 2);

/// Nimmt der Browser so lange gar nichts mehr ab (256 KB), gilt der Download als abgebrochen.
const STALLED: Duration = Duration::from_secs(5 * 60);
const CHUNK: usize = 256 * 1024;
/// ZIP-Einträge unbekannter Größe müssen unter 4 GB bleiben
const MAX_JSON: u64 = 3 << 30;

/// Verpackt den Export und schickt ihn stückweise an den Browser. Der Platz bleibt belegt, bis
/// alles verschickt oder der Download abgebrochen ist.
struct Sender {
    zip: ZipStream<Vec<u8>>,
    tx: tokio::sync::mpsc::Sender<bytes::Bytes>,
    _slot: Slot,
}

impl Sender {
    async fn push(&self, mut data: bytes::Bytes) -> anyhow::Result<()> {
        while !data.is_empty() {
            let part = data.split_to(data.len().min(CHUNK));
            tokio::time::timeout(STALLED, self.tx.send(part)).await.map_err(|_| anyhow::anyhow!("Der Browser nimmt nichts mehr ab"))?.map_err(|_| anyhow::anyhow!("Download abgebrochen"))?;
        }
        Ok(())
    }

    /// Bisher Verpacktes verschicken – kleine Stücke sammeln sich erst an.
    async fn flush(&mut self, at_least: usize) -> anyhow::Result<()> {
        if self.zip.w.len() >= at_least.max(1) {
            let data = std::mem::take(&mut self.zip.w);
            self.push(data.into()).await?;
        }
        Ok(())
    }

    /// Ein Dokument: Kopf und Daten ohne weitere Kopie verschicken.
    async fn file(&mut self, name: &str, data: Vec<u8>, date: &str) -> anyhow::Result<()> {
        let (crc, data) = tokio::task::spawn_blocking(move || (crc32fast::hash(&data), data)).await?;
        self.zip.header(name, crc, data.len() as u64, date)?;
        self.flush(1).await?;
        self.zip.offset += data.len() as u64;
        self.push(data.into()).await
    }

    async fn text(&mut self, data: &[u8]) -> anyhow::Result<()> {
        self.zip.text(data)?;
        self.flush(CHUNK).await
    }
}

// ------------------------------------------------------------------ Namen und Tabellen

/// Datei-/Ordnername, der unter Windows, macOS und Linux funktioniert.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    // Punkte und Leerzeichen zusammen abschneiden – sonst bliebe von „. .. .“ ein „..“ übrig
    let edge = |c: char| c == '.' || c.is_whitespace();
    let short: String = cleaned.trim_matches(edge).chars().take(100).collect();
    let short = short.trim_end_matches(edge).to_string();
    // Reservierte Windows-Namen
    let upper = short.to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if short.is_empty() || reserved.contains(&upper.as_str()) {
        return fallback.to_string();
    }
    short
}

/// Vergibt eindeutige Dateinamen: gleiche bekommen „ (2)“, „ (3)“ … (ohne Rücksicht auf
/// Groß-/Kleinschreibung). Merkt sich die nächste Nummer, damit auch zehntausend gleiche
/// Namen schnell gehen.
#[derive(Default)]
pub struct Unique {
    used: HashSet<String>,
    next: HashMap<String, usize>,
}

impl Unique {
    pub fn take(&mut self, path: &str, ext: &str) -> String {
        let first = format!("{path}{ext}");
        let key = first.to_lowercase();
        if self.used.insert(key.clone()) {
            return first;
        }
        let n = self.next.entry(key).or_insert(2);
        loop {
            let candidate = format!("{path} ({n}){ext}");
            *n += 1;
            if self.used.insert(candidate.to_lowercase()) {
                return candidate;
            }
        }
    }
}

/// CSV für Excel (Semikolon, UTF-8 mit BOM).
fn csv(rows: &[Vec<String>]) -> Vec<u8> {
    let mut out = String::from(CSV_START);
    for row in rows {
        out.push_str(&csv_row(row));
    }
    out.into_bytes()
}

const CSV_START: &str = "\u{feff}";

fn csv_row(row: &[String]) -> String {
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
    line.join(";") + "\r\n"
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
    let slot = SLOTS.take(&user.id).map_err(|full| {
        ApiError::Conflict(match full {
            Full::User => "Bei dir laufen schon zwei Exporte – bitte warte, bis einer fertig ist".into(),
            Full::All => "Gerade laufen schon mehrere Exporte – bitte warte, bis einer fertig ist".into(),
        })
    })?;
    let year = q.year.map(|y| y.to_string());
    let docs: Vec<DocRow> = sqlx::query_as(
        "SELECT d.id, d.space_id, s.name AS space_name, d.title, d.doc_date, d.added_at, d.original_name, d.mime, d.has_archive, d.amount_cents, d.similar_to,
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

    // Pfade festlegen (bei großen Archiven spürbare Rechenzeit)
    let (docs, paths) = tokio::task::spawn_blocking(move || {
        let mut used = Unique::default();
        let mut paths: HashMap<String, (String, Option<String>)> = HashMap::new(); // id → (Hauptdatei, Original)
        for d in &docs {
            let folder = format!("{}/{}", safe_name(&d.space_name, "Bereich"), safe_name(d.correspondent.as_deref().unwrap_or("Ohne Absender"), "Ohne Absender"));
            let date = d.doc_date.clone().unwrap_or_else(|| d.added_at.chars().take(10).collect());
            let base = format!("{date} {}", safe_name(&d.title, "Dokument"));
            let orig_ext = ext_of(&d.original_name);
            if d.has_archive {
                let main = used.take(&format!("{folder}/{base}"), ".pdf");
                let orig = used.take(&format!("{folder}/Originale/{base}"), if orig_ext.is_empty() { ".bin" } else { &orig_ext });
                paths.insert(d.id.clone(), (main, Some(orig)));
            } else {
                let ext = if d.mime == "application/pdf" { ".pdf" } else { &orig_ext };
                paths.insert(d.id.clone(), (used.take(&format!("{folder}/{base}"), ext), None));
            }
        }
        (docs, paths)
    })
    .await
    .map_err(anyhow::Error::from)?;

    let space_names: HashMap<String, String> = docs.iter().map(|d| (d.space_id.clone(), d.space_name.clone())).collect();
    let mut space_names = space_names;
    for (id, name) in sqlx::query_as::<_, (String, String)>("SELECT s.id, s.name FROM spaces s JOIN space_members m ON m.space_id = s.id WHERE m.user_id = ?").bind(&user.id).fetch_all(&state.db).await? {
        space_names.insert(id, name);
    }
    let mut links: HashMap<String, Vec<String>> = HashMap::new(); // Vertrag → Dateien im Export
    for (cid, did) in sqlx::query_as::<_, (String, String)>("SELECT contract_id, document_id FROM contract_documents").fetch_all(&state.db).await? {
        if let Some(p) = paths.get(&did) {
            links.entry(cid).or_default().push(p.0.clone());
        }
    }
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
        let docs_of: Vec<String> = links.remove(&c.id).unwrap_or_default();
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
    let summary = json!({
        "programm": "NexoraVault", "version": env!("CARGO_PKG_VERSION"), "exportiert_am": now, "exportiert_von": user.username,
        "vertraege": contract_json, "fristen": deadline_json,
    });
    // Kleine Dateien vorab; dokumente.csv und nexoravault.json entstehen beim Verschicken
    let meta_files: Vec<(&str, Vec<u8>)> = if tax {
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
            ("LIESMICH.txt", readme.into_bytes()),
            ("summen.csv", csv(&rows)),
        ]
    } else {
        vec![
            ("LIESMICH.txt", README.as_bytes().to_vec()),
            ("vertraege.csv", csv(&contract_rows)),
            ("fristen.csv", csv(&deadline_rows)),
        ]
    };
    // Ein Eintrag je Bereich – das Protokoll sehen nur die Besitzer des jeweiligen Bereichs
    let mut per_space: HashMap<&str, usize> = HashMap::new();
    for d in &docs {
        *per_space.entry(&d.space_id).or_default() += 1;
    }
    for id in space_names.keys().filter(|id| space.is_none_or(|s| s == id.as_str())) {
        let n = per_space.get(id.as_str()).copied().unwrap_or(0);
        crate::audit::log(&state.db, Some(&user.id), Some(id), if tax { "export.tax" } else { "export" }, space.unwrap_or("alle"), &format!("{n} Dokumente")).await;
    }

    // Streamen: eine gewöhnliche Aufgabe, die beim Warten auf den Browser keinen Thread belegt
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(4);
    let complete = Arc::new(AtomicBool::new(false));
    let finished = complete.clone();
    let out = Sender { zip: ZipStream::new(Vec::new()), tx, _slot: slot };
    let job = Job { state, root: root.clone(), stamp, docs, paths, meta_files, summary: (!tax).then_some(summary) };
    tokio::spawn(async move {
        match job.send(out, &finished).await {
            Ok(()) => {}
            Err(e) => tracing::warn!("Export abgebrochen: {e:#}"),
        }
    });
    // Bricht der Export vorzeitig ab, soll der Browser das als Fehler melden – nicht als „fertig“
    let stream = futures_util::stream::unfold(Some(rx), move |rx| {
        let complete = complete.clone();
        async move {
            let mut rx = rx?;
            match rx.recv().await {
                Some(b) => Some((Ok(b), Some(rx))),
                None if complete.load(Ordering::SeqCst) => None,
                None => Some((Err(std::io::Error::other("Export abgebrochen")), None)),
            }
        }
    });
    let mut res = Response::new(crate::gate::stream_body(stream));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"{root}.zip\"")).unwrap_or(HeaderValue::from_static("attachment")));
    Ok(res)
}

/// Alles, was zum Verschicken nötig ist (Notizen, Texte und Dateien werden erst dabei gelesen)
struct Job {
    state: AppState,
    root: String,
    stamp: String,
    docs: Vec<DocRow>,
    paths: HashMap<String, (String, Option<String>)>,
    meta_files: Vec<(&'static str, Vec<u8>)>,
    /// Angaben für nexoravault.json ohne die Dokumente; `None` beim Steuer-Export
    summary: Option<serde_json::Value>,
}

impl Job {
    async fn send(self, mut out: Sender, complete: &AtomicBool) -> anyhow::Result<()> {
        let (root, stamp) = (&self.root, &self.stamp);
        // Eine unlesbare Datei darf nicht den ganzen Export abbrechen: Das ZIP wäre sonst ohne
        // Inhaltsverzeichnis (kaputt). Fehler kommen in FEHLER.txt.
        let mut failed: Vec<String> = Vec::new();
        for (name, data) in &self.meta_files {
            out.zip.add(&format!("{root}/{name}"), data, stamp)?;
        }
        self.table(&mut out).await?;
        if let Some(summary) = &self.summary {
            self.json(&mut out, summary, &mut failed).await?;
        }
        for d in &self.docs {
            let (main, orig) = &self.paths[&d.id];
            let date = d.doc_date.as_deref().unwrap_or(&d.added_at);
            let main_variant = if orig.is_some() { Variant::Archive } else { Variant::Original };
            for (path, variant) in [(Some(main), main_variant), (orig.as_ref(), Variant::Original)] {
                let Some(path) = path else { continue };
                match storage::read(&self.state, &d.id, variant).await {
                    Ok(data) => out.file(&format!("{root}/{path}"), data, date).await?,
                    Err(e) => {
                        tracing::warn!("Export: {path} nicht lesbar: {e:#}");
                        failed.push(format!("{path}: Datei fehlt oder ist beschädigt."));
                    }
                }
            }
        }
        if !failed.is_empty() {
            let text = format!("Diese {} Dateien oder Angaben konnten nicht gelesen werden und fehlen in diesem Export:\n\n{}\n", failed.len(), failed.join("\n"));
            out.zip.add(&format!("{root}/FEHLER.txt"), text.as_bytes(), stamp)?;
        }
        let Sender { zip, tx, _slot } = out;
        let rest = Sender { zip: ZipStream::new(vec![]), tx, _slot };
        rest.push(zip.finish()?.into()).await?;
        complete.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// dokumente.csv
    async fn table(&self, out: &mut Sender) -> anyhow::Result<()> {
        out.zip.text_start(&format!("{}/dokumente.csv", self.root), &self.stamp)?;
        let head = ["Bereich", "Datei", "Original", "Titel", "Datum", "Absender", "Dokumentart", "Tags", "Betrag (erkannt)", "Notizen", "Hinzugefügt", "Ursprünglicher Dateiname", "ID"];
        out.text((CSV_START.to_string() + &csv_row(&head.map(String::from))).as_bytes()).await?;
        for docs in self.docs.chunks(200) {
            let ids: Vec<&str> = docs.iter().map(|d| d.id.as_str()).collect();
            let mut notes: HashMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT id, notes FROM documents WHERE id IN (SELECT value FROM json_each(?)) AND notes <> ''")
                .bind(serde_json::to_string(&ids)?)
                .fetch_all(&self.state.db)
                .await?
                .into_iter()
                .collect();
            let mut rows = String::new();
            for d in docs {
                let (main, orig) = &self.paths[&d.id];
                rows.push_str(&csv_row(&[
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
                    notes.remove(&d.id).unwrap_or_default(),
                    d.added_at.clone(),
                    d.original_name.clone(),
                    d.id.clone(),
                ]));
            }
            out.text(rows.as_bytes()).await?;
        }
        out.zip.text_end()?;
        Ok(())
    }

    /// nexoravault.json: Dokumente einzeln (mit Text), danach die übrigen Angaben
    async fn json(&self, out: &mut Sender, summary: &serde_json::Value, failed: &mut Vec<String>) -> anyhow::Result<()> {
        out.zip.text_start(&format!("{}/nexoravault.json", self.root), &self.stamp)?;
        out.text(b"{\n\"dokumente\": [").await?;
        let mut written = 0u64;
        for (i, d) in self.docs.iter().enumerate() {
            let (main, orig) = &self.paths[&d.id];
            let (notes, mut content): (String, String) =
                sqlx::query_as("SELECT notes, content FROM documents WHERE id = ?").bind(&d.id).fetch_optional(&self.state.db).await?.unwrap_or_default();
            if written > MAX_JSON {
                content.clear();
                failed.push(format!("{main}: Der erkannte Text fehlt in nexoravault.json, die Datei wäre sonst zu groß."));
            }
            let mut v = serde_json::to_vec_pretty(&json!({
                "id": d.id, "bereich": d.space_name, "datei": main, "original": orig, "titel": d.title, "datum": d.doc_date,
                "absender": d.correspondent, "dokumentart": d.doc_type,
                "schlagwoerter": d.tags.as_deref().map(|t| t.split(", ").collect::<Vec<_>>()).unwrap_or_default(), "betrag_cent": d.amount_cents,
                "notizen": notes, "hinzugefuegt": d.added_at, "ursprünglicher_dateiname": d.original_name, "text": content,
            }))?;
            v.splice(0..0, if i == 0 { *b" \n" } else { *b",\n" });
            written += v.len() as u64;
            out.text(&v).await?;
        }
        let rest = serde_json::to_vec_pretty(summary)?;
        out.text(b"\n],").await?;
        out.text(&rest[1..]).await?; // ohne die öffnende Klammer
        out.zip.text_end()?;
        Ok(())
    }
}

/// Gemeinsames Gerüst für Tests: leere, unverschlüsselte Installation in einem Temp-Ordner
#[cfg(test)]
pub mod testkit {
    use super::*;

    pub async fn state() -> (AppState, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::state::Config {
            listen: "127.0.0.1:0".into(),
            data_dir: dir.path().join("data"),
            key_file: dir.path().join("key"),
            public_url: "http://127.0.0.1".into(),
            secure_cookie: false,
            max_upload_bytes: 10 << 20,
            trust_proxy: None,
            ocr_languages: "deu".into(),
            encryption: Some(false),
            mirror_dir: dir.path().join("ablage"),
        };
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        let vault = crate::crypto::Vault::load_or_create(&cfg.key_file).unwrap().with_mode(crate::crypto::FileMode::Plain);
        let db = crate::db::open(&cfg.data_dir.join("nexoravault.db"), &vault, false).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let state = AppState {
            db,
            cfg: std::sync::Arc::new(cfg),
            vault,
            worker: Default::default(),
            login_attempts: Default::default(),
            write_lock: Default::default(),
            mirror: Default::default(),
            mail_wake: Default::default(),
        };
        (state, dir)
    }

    /// Benutzer mit Privatbereich: (Benutzer-ID, Bereich)
    pub async fn user(st: &AppState, name: &str) -> (String, String) {
        let id = crate::auth::create_user(st, name, "", "Testpasswort123!", false).await.unwrap();
        let space = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&st.db).await.unwrap();
        (id, space)
    }

    pub async fn add_doc(st: &AppState, space: &str, user: &str, title: &str, data: &[u8]) -> String {
        let meta = crate::documents::NewDoc { title: Some(title.into()), doc_date: Some("2025-03-01".into()), source: "upload", ..Default::default() };
        match crate::documents::ingest(st, space, Some(user), "datei.txt", data.to_vec(), meta).await.unwrap() {
            crate::documents::Ingested::Created(id) => id,
            crate::documents::Ingested::Duplicate(_) => panic!("doppelt"),
        }
    }

    pub fn me(id: &str, is_admin: bool) -> CurrentUser {
        CurrentUser { id: id.into(), username: "test".into(), email: String::new(), display_name: String::new(), full_name: String::new(), address: String::new(), is_admin, notify_email: false }
    }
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
        for evil in [". .. .", "..", ". . .", " .. ", "\u{a0}..\u{a0}"] {
            assert_eq!(safe_name(evil, "x"), "x", "{evil:?}");
        }
        assert_eq!(safe_name(&format!("{}...", "a".repeat(99)), "x"), "a".repeat(99));
        let mut used = Unique::default();
        assert_eq!(used.take("a/b", ".pdf"), "a/b.pdf");
        assert_eq!(used.take("a/B", ".pdf"), "a/B (2).pdf");
        assert_eq!(used.take("a/b (3)", ".pdf"), "a/b (3).pdf");
        assert_eq!(used.take("a/b", ".pdf"), "a/b (4).pdf");
    }

    /// Früher wuchs der Aufwand quadratisch (50 000 gleiche Titel = Minuten)
    #[test]
    fn viele_gleiche_namen_gehen_schnell() {
        let mut used = Unique::default();
        let t = std::time::Instant::now();
        let last = (0..50_000).map(|_| used.take("a/b", ".pdf")).last().unwrap();
        assert_eq!(last, "a/b (50000).pdf");
        assert!(t.elapsed() < Duration::from_secs(5));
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
        let long = "Text ä ".repeat(30_000);
        z.text_start("Ordner/groß.csv", "2024-03-01").unwrap();
        z.text(&long.as_bytes()[..100_001]).unwrap();
        z.text(&long.as_bytes()[100_001..]).unwrap();
        z.text_end().unwrap();
        z.add("Ordner/zwei.pdf", b"%PDF-1.7", "2024-03-02").unwrap();
        let bytes = z.finish().unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 3);
        let mut s = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("Ordner/groß.csv").unwrap(), &mut s).unwrap();
        assert!(s == long);
        let mut f = archive.by_name("Ordner/Datei ä.txt").unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut f, &mut s).unwrap();
        assert_eq!(s, "Hallo");
    }

    use crate::export::testkit::*;

    async fn run(st: &AppState, user: &str) -> ApiResult<Response> {
        export(State(st.clone()), me(user, false), Query(ExportQuery { space_id: None, year: None, tag_id: None })).await
    }

    #[tokio::test]
    async fn export_ist_vollstaendig_und_je_bereich_protokolliert() {
        let (st, _dir) = state().await;
        let (u, s) = user(&st, "alice").await;
        let a = add_doc(&st, &s, &u, "Brief", b"Inhalt A").await;
        let b = add_doc(&st, &s, &u, "Brief", b"Inhalt B").await;
        let gone = add_doc(&st, &s, &u, "Weg", b"Inhalt C").await;
        storage::remove_all(&st, &gone).await;
        sqlx::query("UPDATE documents SET content = 'Text \"A\"', notes = 'Notiz; 1' WHERE id = ?").bind(&a).execute(&st.db).await.unwrap();
        let _ = b;
        let res = run(&st, &u).await.unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), 10 << 20).await.unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut read = |end: &str| {
            let name = z.file_names().flatten().find(|n| n.ends_with(end)).unwrap_or_else(|| panic!("{end} fehlt")).to_string();
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name(&name).unwrap(), &mut s).unwrap();
            s
        };
        assert_eq!(read("2025-03-01 Brief.txt"), "Inhalt A");
        assert_eq!(read("2025-03-01 Brief (2).txt"), "Inhalt B");
        assert!(read("FEHLER.txt").contains("Weg.txt"));
        assert!(read("dokumente.csv").contains(";\"Notiz; 1\";"));
        let v: serde_json::Value = serde_json::from_str(&read("nexoravault.json")).unwrap();
        assert_eq!(v["dokumente"].as_array().unwrap().len(), 3);
        assert_eq!(v["programm"], "NexoraVault");
        assert!(v["dokumente"].as_array().unwrap().iter().any(|d| d["text"] == "Text \"A\"" && d["notizen"] == "Notiz; 1"));
        let logged: String = sqlx::query_scalar("SELECT detail FROM audit_log WHERE action = 'export' AND space_id = ?").bind(&s).fetch_one(&st.db).await.unwrap();
        assert_eq!(logged, "3 Dokumente");
    }

    /// Downloads, die niemand abholt: höchstens zwei je Benutzer, und sie belegen keinen Thread.
    #[test]
    fn haengende_downloads_blockieren_nichts() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(1).enable_all().build().unwrap();
        rt.block_on(async {
            let (st, _dir) = state().await;
            let (u, s) = user(&st, "alice").await;
            let id = add_doc(&st, &s, &u, "Gross", &vec![b'x'; 6 << 20]).await;
            let first = run(&st, &u).await.unwrap();
            let _second = run(&st, &u).await.unwrap();
            assert!(matches!(run(&st, &u).await, Err(ApiError::Conflict(_))));
            tokio::time::sleep(Duration::from_millis(300)).await;
            let read = tokio::time::timeout(Duration::from_secs(5), storage::read(&st, &id, Variant::Original)).await;
            assert_eq!(read.expect("blockiert").unwrap().len(), 6 << 20);
            // Abbruch durch den Browser gibt den Platz wieder frei
            drop(first);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let third = run(&st, &u).await.unwrap();
            let bytes = axum::body::to_bytes(third.into_body(), 20 << 20).await.unwrap();
            assert!(zip::ZipArchive::new(std::io::Cursor::new(bytes)).is_ok());
        });
    }
}
