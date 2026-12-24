//! Lesbarer Ablage-Ordner – „Speicherpfade“ wie in Paperless.
//!
//! Intern liegen die Dateien unter neutralen Namen (und auf Wunsch verschlüsselt). Für Bereiche,
//! deren Besitzer es einschaltet, hält NexoraVault zusätzlich einen Ordner mit sprechenden
//! Namen aktuell, z. B. `Privat/Stadtwerke/2025/Stromrechnung März.pdf` – zum Durchklicken
//! am PC oder als Netzlaufwerk. Es werden harte Verknüpfungen angelegt (kein zusätzlicher
//! Speicherplatz); liegt der Ordner auf einem anderen Laufwerk, werden Kopien angelegt.
//!
//! Nur ohne Verschlüsselung: Sonst lägen die Dokumente dort ja doch lesbar auf der Platte.
//! Angefasst werden ausschließlich Dateien, die NexoraVault selbst dort angelegt hat: Jede steht
//! vor dem Anlegen in `mirror_files`, und vor dem Löschen wird geprüft, ob es noch unsere ist.
//! Was sich nicht löschen lässt, bleibt in `mirror_leftovers` vorgemerkt.

use crate::{
    crypto::{FileMode, Vault},
    export::Unique,
    state::AppState,
    storage::{self, Variant},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::Metadata,
    io::{self, ErrorKind},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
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
    let mut last = String::new();
    loop {
        // Dieselbe Meldung nicht nach jeder Änderung wiederholen
        let problem = sync(&state).await.err().map(|e| format!("{e:#}")).unwrap_or_default();
        if !problem.is_empty() && problem != last {
            tracing::warn!("Ablage-Ordner: {problem}");
        }
        last = problem;
        tokio::select! {
            _ = state.mirror.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
        }
        // Viele Änderungen kurz hintereinander (Import) gemeinsam abgleichen
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

// ------------------------------------------------------------------ Dateien im Ablage-Ordner

/// Liegt im Ablage-Ordner und zeigt, dass er wirklich da ist – ein nicht eingehängtes Laufwerk
/// sieht sonst aus wie ein leerer Ordner.
const MARKER: &str = ".nexoravault-ablage";

/// Offener Ordner. Alle Zugriffe laufen über ihn statt über den Pfad, damit eine Verknüpfung
/// (Symlink) im Ablage-Ordner nicht aus ihm herausführt.
struct Dir(std::fs::File);

impl Dir {
    fn open(p: &Path, flags: i32) -> io::Result<Self> {
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | flags).open(p).map(Self)
    }
    fn at(&self, name: &str) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}/{name}", self.0.as_raw_fd()))
    }
}

/// Ordner zu einem relativen Pfad öffnen (bei `create` anlegen), ohne Symlinks zu folgen.
/// Liefert ihn mit dem letzten Namensteil.
fn parent<'a>(root: &Path, rel: &'a str, create: bool) -> io::Result<(Dir, &'a str)> {
    let mut parts: Vec<&str> = rel.split('/').collect();
    if parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "ungültiger Pfad"));
    }
    let name = parts.pop().unwrap_or_default();
    let mut dir = Dir::open(root, 0)?;
    for part in parts {
        let next = dir.at(part);
        if create {
            match std::fs::create_dir(&next) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        dir = Dir::open(&next, libc::O_NOFOLLOW)?;
    }
    Ok((dir, name))
}

fn stat(root: &Path, rel: &str) -> io::Result<Metadata> {
    let (dir, name) = parent(root, rel, false)?;
    std::fs::symlink_metadata(dir.at(name))
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Stand einer Datei, gespeichert in `stamp`: `<Art>:<Prüfsumme des Dokuments>:<Prüfsumme der Datei>:<Inode>`.
/// Art: `l` Verknüpfung, `c` Kopie, `p` vorgemerkt, aber noch nicht sicher angelegt.
/// Art leer = Eintrag aus älteren Versionen; `leave` trägt die Prüfsumme des Dokuments nach.
#[derive(Default)]
struct Stamp<'a> {
    kind: &'a str,
    doc: &'a str,
    data: &'a str,
    ino: u64,
}

impl<'a> Stamp<'a> {
    fn parse(s: &'a str) -> Self {
        let mut p = s.split(':');
        let mut next = || p.next().unwrap_or("");
        Self { kind: next(), doc: next(), data: next(), ino: next().parse().unwrap_or(0) }
    }
}

fn stamp(kind: &str, doc: &str, data: &str, ino: u64) -> String {
    format!("{kind}:{doc}:{data}:{ino}")
}

fn hash_file(p: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(p)?;
    let mut h = Sha256::new();
    io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// Haben wir diese Datei angelegt – oder hat dort inzwischen jemand eine eigene abgelegt?
fn is_ours(file: &Path, md: &Metadata, src: &Path, st: &Stamp) -> io::Result<bool> {
    if !md.is_file() {
        return Ok(false);
    }
    // Den Inode einer Verknüpfung hält das Original belegt. Bei Kopien beweist er nichts: Er bleibt
    // beim Bearbeiten gleich und wird nach dem Löschen neu vergeben – da zählt nur der Inhalt.
    if (st.kind == "l" && st.ino != 0 && st.ino == md.ino()) || std::fs::metadata(src).is_ok_and(|s| same_file(&s, md)) {
        return Ok(true);
    }
    Ok(!st.data.is_empty() && hash_file(file)? == st.data)
}

/// Datei unter einem freien Namen daneben aufheben: „Brief (geändert).docx“. Überschreibt nichts.
fn set_aside(dir: &Dir, name: &str) -> io::Result<String> {
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    let file = dir.at(name);
    for n in 1..1000 {
        let new = if n == 1 { format!("{stem} (geändert){ext}") } else { format!("{stem} (geändert {n}){ext}") };
        let to = dir.at(&new);
        if std::fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        match std::fs::hard_link(&file, &to) {
            Ok(()) => std::fs::remove_file(&file)?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            // Dateisysteme ohne Verknüpfungen (exFAT, SMB)
            Err(_) => std::fs::rename(&file, &to)?,
        }
        return Ok(new);
    }
    Err(io::Error::new(ErrorKind::AlreadyExists, "kein freier Name"))
}

/// Name der Zwischendatei beim Kopieren (liegt neben der Zieldatei)
fn tmp_name(id: &str) -> String {
    format!(".nv-{id}.tmp")
}

#[derive(Debug, PartialEq)]
enum Removed {
    Gone,
    /// Fremde Datei am selben Ort – bleibt liegen
    Foreign,
    /// Eintrag älterer Versionen, Inhalt aber nicht der des Dokuments: unter diesem Namen aufgehoben
    Aside(String),
}

fn gone(r: io::Result<()>) -> io::Result<()> {
    match r {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Eine unserer Dateien entfernen (`wipe`: vorher überschreiben), danach leer gewordene Ordner.
/// `Ok` heißt: Sie ist sicher weg oder gehört nicht uns.
fn remove(root: &Path, rel: &str, id: &str, src: &Path, st: &Stamp, wipe: bool) -> io::Result<Removed> {
    let (dir, name) = match parent(root, rel, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Removed::Gone),
        r => r?,
    };
    if st.kind == "p" {
        gone(std::fs::remove_file(dir.at(&tmp_name(id))))?;
    }
    let file = dir.at(name);
    match std::fs::symlink_metadata(&file) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(md) => {
            if !is_ours(&file, &md, src, st)? {
                // Ältere Versionen haben sich nicht gemerkt, was sie angelegt haben. Hat jemand die Datei
                // bearbeitet, ist das vielleicht die einzige Fassung davon.
                if st.kind.is_empty() && md.is_file() {
                    return set_aside(&dir, name).map(Removed::Aside);
                }
                return Ok(Removed::Foreign);
            }
            // Nie die eigentliche Ablage überschreiben (kann nur bei Verknüpfungen dieselbe Datei sein)
            if wipe && !std::fs::metadata(src).is_ok_and(|s| same_file(&s, &md)) {
                let wiped = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(&file)
                    .map_err(anyhow::Error::from)
                    .and_then(|mut f| crate::crypto::wipe_handle(&mut f, md.len()));
                if let Err(e) = wiped {
                    tracing::warn!("Ablage-Ordner: {rel} vor dem Löschen nicht überschrieben: {e:#}");
                }
            }
            gone(std::fs::remove_file(&file))?;
        }
    }
    drop(dir);
    // Leer gewordene Ordner entfernen – nur die, in denen unsere Datei lag
    let mut up = rel;
    while let Some((dir_rel, _)) = up.rsplit_once('/') {
        let removed = parent(root, dir_rel, false).and_then(|(d, n)| std::fs::remove_dir(d.at(n)));
        if removed.is_err() {
            break;
        }
        up = dir_rel;
    }
    Ok(Removed::Gone)
}

/// Der Standard-Ordner steht als „.“ in der Datenbank – er zieht mit dem Datenverzeichnis um.
const STANDARD: &str = ".";

fn root_path(state: &AppState, name: &str) -> PathBuf {
    if name == STANDARD { state.cfg.data_dir.join("ablage") } else { name.into() }
}

/// Ist der Ablage-Ordner wirklich da? `tracked` = Dateien, die dort liegen müssten. Findet sich
/// weder die Kennung noch eine davon, ist das Laufwerk vermutlich nicht eingehängt.
fn root_ready(root: &Path, standard: bool, tracked: &[String], create: bool) -> io::Result<bool> {
    if root.join(MARKER).symlink_metadata().is_ok() {
        return Ok(true);
    }
    if !(standard || tracked.is_empty() || tracked.iter().any(|p| stat(root, p).is_ok())) {
        return Ok(false);
    }
    if create {
        std::fs::create_dir_all(root)?;
    }
    if root.is_dir() {
        // Schreibgeschützt? Dann melden sich die eigentlichen Schreibversuche.
        let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(root.join(MARKER));
    }
    Ok(true)
}

fn not_ready(root: &Path) -> String {
    format!(
        "{} ist leer oder fehlt – ist das Laufwerk eingehängt? Bis dahin bleibt alles vorgemerkt. Ist der Ordner mit Absicht leer, dort eine leere Datei „{MARKER}“ anlegen.",
        root.display()
    )
}

// ------------------------------------------------------------------ Abgleich

type Row = (String, String, String, String, String, Option<String>, Option<String>, Option<String>, String, String, String, Option<String>, String);

/// Ein Dokument, das im Ablage-Ordner liegen soll
struct Want {
    id: String,
    rel: String,
    sha: String,
}

#[derive(sqlx::FromRow)]
struct Entry {
    document_id: String,
    root: String,
    path: String,
    want: String,
    stamp: String,
}

/// Oberster Ordner je Bereich. Heißen mehrere Bereiche gleich (jeder Benutzer hat ein „Privat“),
/// behält der älteste den Namen, die anderen bekommen eine Kennung – sonst lägen Dokumente
/// verschiedener Benutzer im selben Ordner und „ (2)“ verriete, was andere dort haben.
fn space_folders(mut spaces: Vec<(&str, &str)>) -> HashMap<String, String> {
    spaces.sort();
    spaces.dedup_by_key(|(id, _)| *id);
    let mut taken = HashSet::new();
    let mut out = HashMap::new();
    for (id, name) in spaces {
        let name = sanitize(name);
        let short = &id[id.len().saturating_sub(6)..];
        let folder = [name.clone(), format!("{name} ({short})")].into_iter().find(|f| taken.insert(f.to_lowercase())).unwrap_or_else(|| format!("{name} ({id})"));
        out.insert(id.to_string(), folder);
    }
    out
}

/// Gewünschte Pfade berechnen; gleiche Namen bekommen „ (2)“ usw. (ohne Rücksicht auf
/// Groß-/Kleinschreibung, damit es auch auf Windows-Freigaben eindeutig ist)
async fn wanted(state: &AppState) -> anyhow::Result<Vec<Want>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.id, s.id, s.name, COALESCE(sp.path, s.mirror_template), d.title, c.name, t.name, d.doc_date, d.added_at, d.original_name, d.mime,
                (SELECT group_concat(name, ', ') FROM (SELECT tg.name FROM document_tags x JOIN tags tg ON tg.id = x.tag_id WHERE x.document_id = d.id ORDER BY tg.name COLLATE NOCASE)),
                d.sha256
         FROM documents d JOIN spaces s ON s.id = d.space_id
         LEFT JOIN storage_paths sp ON sp.id = d.storage_path_id
         LEFT JOIN correspondents c ON c.id = d.correspondent_id
         LEFT JOIN doc_types t ON t.id = d.doc_type_id
         WHERE s.mirror = 1 ORDER BY d.added_at, d.id",
    )
    .fetch_all(&state.db)
    .await?;
    let out = tokio::task::spawn_blocking(move || {
        let folders = space_folders(rows.iter().map(|r| (r.1.as_str(), r.2.as_str())).collect());
        let mut names = Unique::default();
        rows.into_iter()
            .map(|(id, space_id, space, template, title, corr, ty, date, added, orig, mime, tags, sha)| {
                let d = Doc { title, correspondent: corr, doc_type: ty, doc_date: date, added_at: added, tags, original_name: orig, mime, space };
                let rel = names.take(&format!("{}/{}", folders[&space_id], render(&template, &d)), &format!(".{}", extension(&d)));
                Want { id, rel, sha }
            })
            .collect()
    })
    .await?;
    Ok(out)
}

/// Was mit einem vorhandenen Eintrag passiert
enum State {
    Keep,
    /// Alter Eintrag ohne Stand, aber nachweislich aktuell: Stand nachtragen
    Adopt(String),
    Stale,
}

fn check(root: &Path, e: &Entry, w: Option<&Want>, src: &Path) -> State {
    let Some(w) = w else { return State::Stale };
    if e.path != w.rel && e.want != w.rel {
        return State::Stale;
    }
    let md = match stat(root, &e.path) {
        Ok(md) => md,
        Err(err) if err.kind() == ErrorKind::NotFound => return State::Stale,
        Err(_) => return State::Keep, // gerade nicht lesbar
    };
    let src = std::fs::metadata(src).ok();
    let linked = src.as_ref().is_some_and(|s| same_file(s, &md));
    let st = Stamp::parse(&e.stamp);
    match st.kind {
        "" if linked => State::Adopt(stamp("l", &w.sha, &w.sha, md.ino())),
        // Kopie (anderes Laufwerk): gleicher Inhalt gilt als unsere, sonst räumt `remove` sie beiseite
        "" if md.is_file() => match parent(root, &e.path, false).and_then(|(dir, name)| hash_file(&dir.at(name))) {
            Ok(h) if h == w.sha => State::Adopt(stamp("c", &w.sha, &h, md.ino())),
            Ok(_) => State::Stale,
            Err(_) => State::Keep,
        },
        // Nach einer Änderung am Dokument (z. B. Seiten gelöscht) ist das Original eine neue Datei
        "l" if st.doc == w.sha && (linked || src.is_none()) => State::Keep,
        "c" if st.doc == w.sha => State::Keep,
        _ => State::Stale,
    }
}

pub async fn sync(state: &AppState) -> anyhow::Result<()> {
    let root = state.cfg.mirror_dir.clone();
    let standard = root == root_path(state, STANDARD);
    let root_name = if standard { STANDARD.to_string() } else { root.to_string_lossy().to_string() };
    let on = available(state);
    // Alte Einträge ohne Ordnerangabe gehören zum eingestellten
    let entries: Vec<Entry> = sqlx::query_as("SELECT document_id, CASE root WHEN '' THEN ? ELSE root END AS root, path, want, stamp FROM mirror_files").bind(&root_name).fetch_all(&state.db).await?;
    let wanted = if on { wanted(state).await? } else { vec![] };
    let pending: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mirror_leftovers)").fetch_one(&state.db).await?;
    if entries.is_empty() && wanted.is_empty() && !pending {
        return Ok(());
    }
    let mut problems: Vec<String> = Vec::new();

    // Anderer Ordner eingestellt (NV_ABLAGE_DIR geändert)? Dann im alten aufräumen.
    let (entries, moved): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.root == root_name);
    let (entries, moved) = relocate(state, &root, &root_name, entries, moved).await?;
    leave(state, &moved).await?;

    let mut tracked: Vec<String> = sqlx::query_scalar("SELECT path FROM mirror_leftovers WHERE root = ?").bind(&root_name).fetch_all(&state.db).await?;
    tracked.extend(entries.iter().map(|e| e.path.clone()));
    let (r, create) = (root.clone(), !wanted.is_empty());
    let ready = tokio::task::spawn_blocking(move || root_ready(&r, standard, &tracked, create)).await??;

    // 1. Vergleichen: Was passt noch, was ist überholt (Dokument weg, umbenannt, geändert …)?
    let mut todo = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut removed = 0;
    if ready {
        let (st, r) = (state.clone(), root.clone());
        let (keep, adopt, stale, rest) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let by_id: HashMap<&str, &Want> = wanted.iter().map(|w| (w.id.as_str(), w)).collect();
            let (mut keep, mut adopt, mut stale, mut fine) = (HashSet::new(), Vec::new(), Vec::new(), HashSet::new());
            for e in entries {
                match check(&r, &e, by_id.get(e.document_id.as_str()).copied(), &storage::path(&st, &e.document_id, Variant::Original)?) {
                    State::Stale => {
                        stale.push(e);
                        continue;
                    }
                    State::Adopt(s) => adopt.push((e.document_id.clone(), s)),
                    State::Keep => {}
                }
                keep.insert(e.path.to_lowercase());
                fine.insert(e.document_id);
            }
            let rest: Vec<Want> = wanted.into_iter().filter(|w| !fine.contains(&w.id)).collect();
            Ok((keep, adopt, stale, rest))
        })
        .await??;
        for batch in adopt.chunks(500) {
            let _write = state.write_lock.lock().await;
            let mut tx = state.db.begin().await?;
            for (id, s) in batch {
                sqlx::query("UPDATE mirror_files SET root = ?, want = path, stamp = ? WHERE document_id = ?").bind(&root_name).bind(s).bind(id).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        removed = stale.len();
        leave(state, &stale).await?;
        todo = rest;
        taken = keep;
    } else {
        problems.push(not_ready(&root));
    }

    // 2. Überholte Dateien entfernen – auch solche, bei denen es früher nicht geklappt hat
    problems.extend(clear_leftovers(state, !on).await?);

    // 3. Fehlende anlegen
    let mut placed = 0;
    if ready && !todo.is_empty() {
        let left: Vec<String> = sqlx::query_scalar("SELECT path FROM mirror_leftovers WHERE root = ?").bind(&root_name).fetch_all(&state.db).await?;
        taken.extend(left.iter().map(|p| p.to_lowercase()));
        for batch in todo.chunks(100) {
            placed += place_batch(state, &root, &root_name, batch, &mut taken).await?;
        }
    }
    if placed > 0 || removed > 0 {
        tracing::info!("Ablage-Ordner: {placed} angelegt, {removed} überholt");
    }
    if !on && problems.is_empty() {
        tracing::info!("Ablage-Ordner geleert (Verschlüsselung ist an)");
    }
    anyhow::ensure!(problems.is_empty(), "{}", problems.join(" · "));
    Ok(())
}

/// Ordner nur umgezogen (anderer Pfad, gleicher Inhalt)? Dann gelten die Einträge weiter.
/// Liefert (gültige Einträge, Einträge des alten Ordners).
async fn relocate(state: &AppState, root: &Path, root_name: &str, mut entries: Vec<Entry>, moved: Vec<Entry>) -> anyhow::Result<(Vec<Entry>, Vec<Entry>)> {
    if moved.is_empty() || !entries.is_empty() {
        return Ok((entries, moved));
    }
    let (st, r) = (state.clone(), root.to_path_buf());
    let (same, moved) = tokio::task::spawn_blocking(move || {
        let same = moved.iter().any(|e| {
            let Ok((dir, name)) = parent(&r, &e.path, false) else { return false };
            let file = dir.at(name);
            let Ok(md) = std::fs::symlink_metadata(&file) else { return false };
            // Der Inode zählt hier nicht – auf einem anderen Laufwerk sagt er nichts
            let known = Stamp { ino: 0, ..Stamp::parse(&e.stamp) };
            storage::path(&st, &e.document_id, Variant::Original).is_ok_and(|src| is_ours(&file, &md, &src, &known).unwrap_or(false))
        });
        (same, moved)
    })
    .await?;
    if !same {
        return Ok((entries, moved));
    }
    {
        let _write = state.write_lock.lock().await;
        sqlx::query("UPDATE mirror_files SET root = ?").bind(root_name).execute(&state.db).await?;
    }
    entries.extend(moved.into_iter().map(|e| Entry { root: root_name.into(), ..e }));
    Ok((entries, vec![]))
}

/// Einträge zum Entfernen vormerken
async fn leave(state: &AppState, entries: &[Entry]) -> anyhow::Result<()> {
    for batch in entries.chunks(500) {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin().await?;
        for e in batch {
            // Eintrag älterer Versionen: am Inhalt des Dokuments erkennt `remove`, ob die Datei unverändert ist
            let mut known = e.stamp.clone();
            if known.is_empty() {
                // (im Papierkorb hängt an der Prüfsumme noch die Kennung)
                let sha: Option<String> = sqlx::query_scalar("SELECT substr(sha256, 1, 64) FROM documents WHERE id = ?").bind(&e.document_id).fetch_optional(&mut *tx).await?;
                known = sha.map(|s| stamp("", &s, &s, 0)).unwrap_or_default();
            }
            sqlx::query("INSERT OR REPLACE INTO mirror_leftovers (root, path, document_id, stamp) VALUES (?, ?, ?, ?)").bind(&e.root).bind(&e.path).bind(&e.document_id).bind(&known).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM mirror_files WHERE document_id = ?").bind(&e.document_id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Vorgemerkte Dateien entfernen. Ein Eintrag verschwindet erst, wenn die Datei weg ist; liefert,
/// was nicht geklappt hat.
async fn clear_leftovers(state: &AppState, wipe: bool) -> anyhow::Result<Vec<String>> {
    let rows: Vec<(i64, String, String, String, String)> = sqlx::query_as("SELECT id, root, path, document_id, stamp FROM mirror_leftovers ORDER BY root, id").fetch_all(&state.db).await?;
    let mut by_root: BTreeMap<String, Vec<(i64, String, String, String)>> = BTreeMap::new();
    for (n, root, path, id, stamp) in rows {
        by_root.entry(root).or_default().push((n, path, id, stamp));
    }
    let mut problems = Vec::new();
    for (root, rows) in by_root {
        let standard = root == STANDARD;
        let root = root_path(state, &root);
        let (r, paths) = (root.clone(), rows.iter().map(|x| x.1.clone()).collect::<Vec<_>>());
        if !tokio::task::spawn_blocking(move || root_ready(&r, standard, &paths, false)).await?? {
            // Für den eingestellten Ordner steht die Meldung schon da
            if root != state.cfg.mirror_dir {
                problems.push(format!("{} Dateien im früheren Ablage-Ordner sind noch nicht gelöscht: {}", rows.len(), not_ready(&root)));
            }
            continue;
        }
        let mut failed = 0;
        for batch in rows.chunks(200) {
            let (st, r, batch) = (state.clone(), root.clone(), batch.to_vec());
            let (done, errors) = tokio::task::spawn_blocking(move || {
                let (mut done, mut errors) = (Vec::new(), Vec::new());
                for (n, path, id, stamp) in batch {
                    let result = storage::path(&st, &id, Variant::Original).map_err(io::Error::other).and_then(|src| remove(&r, &path, &id, &src, &Stamp::parse(&stamp), wipe));
                    match result {
                        Ok(Removed::Gone) => done.push(n),
                        Ok(Removed::Foreign) => {
                            tracing::warn!("Ablage-Ordner: {path} stammt nicht (mehr) von NexoraVault und bleibt liegen");
                            done.push(n);
                        }
                        Ok(Removed::Aside(new)) => {
                            tracing::warn!("Ablage-Ordner: {path} wurde außerhalb von NexoraVault geändert und bleibt daneben als „{new}“ liegen");
                            done.push(n);
                        }
                        Err(e) => errors.push(format!("{path}: {e}")),
                    }
                }
                (done, errors)
            })
            .await?;
            if failed == 0 {
                if let Some(first) = errors.first() {
                    problems.push(format!("Lesbare Dateien ließen sich nicht löschen, nächster Versuch folgt ({first})"));
                }
            }
            failed += errors.len();
            let _write = state.write_lock.lock().await;
            let mut tx = state.db.begin().await?;
            for n in done {
                sqlx::query("DELETE FROM mirror_leftovers WHERE id = ?").bind(n).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
    }
    Ok(problems)
}

/// Dateien anlegen: erst in der Datenbank vormerken, dann anlegen, dann bestätigen. Wird der Dienst
/// dazwischen beendet, weiß der nächste Lauf, welche Dateien von uns sind.
async fn place_batch(state: &AppState, root: &Path, root_name: &str, batch: &[Want], taken: &mut HashSet<String>) -> anyhow::Result<usize> {
    let wants: Vec<(String, String)> = batch.iter().map(|w| (w.id.clone(), w.rel.clone())).collect();
    let (st, r, mut names) = (state.clone(), root.to_path_buf(), std::mem::take(taken));
    let (names, paths) = tokio::task::spawn_blocking(move || {
        let paths: Vec<String> = wants
            .iter()
            .map(|(id, rel)| {
                let src = storage::path(&st, id, Variant::Original).ok().and_then(|p| std::fs::metadata(p).ok());
                let free = |p: &str| match stat(&r, p) {
                    // Schon mit unserem Original verknüpft (früherer Lauf wurde abgebrochen): übernehmen
                    Ok(md) => src.as_ref().is_some_and(|s| same_file(s, &md)),
                    Err(_) => true, // nicht da – oder nicht erreichbar, dann meldet es das Anlegen
                };
                // Eine fremde Datei am Zielort bleibt unangetastet → anderen Namen nehmen
                let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, "bin"));
                let mut path = rel.clone();
                let mut n = 2;
                while names.contains(&path.to_lowercase()) || !free(&path) {
                    path = if n < 1000 { format!("{stem} ({n}).{ext}") } else { format!("{stem} ({id}-{n}).{ext}") };
                    n += 1;
                }
                names.insert(path.to_lowercase());
                path
            })
            .collect();
        (names, paths)
    })
    .await?;
    *taken = names;
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin().await?;
        for (w, path) in batch.iter().zip(&paths) {
            sqlx::query("INSERT INTO mirror_files (document_id, root, path, want, stamp) VALUES (?, ?, ?, ?, ?)")
                .bind(&w.id)
                .bind(root_name)
                .bind(path)
                .bind(&w.rel)
                .bind(stamp("p", &w.sha, &w.sha, 0))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    let mut done = Vec::new();
    let mut undo = Vec::new();
    for (w, path) in batch.iter().zip(&paths) {
        match place(state, root, w, path).await {
            Ok(s) => done.push((&w.id, s)),
            Err(e) => {
                tracing::warn!("Ablage-Ordner {path}: {e:#}");
                undo.push(Entry { document_id: w.id.clone(), root: root_name.into(), path: path.clone(), want: w.rel.clone(), stamp: stamp("p", &w.sha, &w.sha, 0) });
            }
        }
    }
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin().await?;
    for (id, s) in &done {
        sqlx::query("UPDATE mirror_files SET stamp = ? WHERE document_id = ?").bind(s).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    drop(_write);
    // Reste gescheiterter Versuche räumt der nächste Lauf weg
    leave(state, &undo).await?;
    Ok(done.len())
}

/// Datei im Ablage-Ordner anlegen (überschreibt nie etwas); liefert ihren Stand.
async fn place(state: &AppState, root: &Path, w: &Want, rel: &str) -> anyhow::Result<String> {
    let src = storage::path(state, &w.id, Variant::Original)?;
    let (r, rel, sha, tmp) = (root.to_path_buf(), rel.to_string(), w.sha.clone(), tmp_name(&w.id));
    let linked = {
        let (r, rel, sha) = (r.clone(), rel.clone(), sha.clone());
        tokio::task::spawn_blocking(move || -> anyhow::Result<Option<String>> {
            use std::io::Read;
            // Noch verschlüsselte Altdatei? Dann entschlüsselt kopieren statt verknüpfen.
            let mut head = [0u8; 6];
            let sealed = std::fs::File::open(&src).and_then(|mut f| f.read_exact(&mut head)).map(|_| Vault::is_sealed(&head)).unwrap_or(false);
            let (dir, name) = parent(&r, &rel, true)?;
            if sealed {
                return Ok(None);
            }
            let original = std::fs::metadata(&src)?;
            // Klappt nicht auf einem anderen Laufwerk (dann kopieren) – oder die Verknüpfung gibt es schon
            let _ = std::fs::hard_link(&src, dir.at(name));
            Ok(std::fs::symlink_metadata(dir.at(name)).ok().filter(|md| same_file(md, &original)).map(|md| stamp("l", &sha, &sha, md.ino())))
        })
        .await??
    };
    if let Some(s) = linked {
        return Ok(s);
    }
    let data = storage::read(state, &w.id, Variant::Original).await?;
    tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
        use std::io::Write;
        let (dir, name) = parent(&r, &rel, true)?;
        let (tmp, dst) = (dir.at(&tmp), dir.at(name));
        gone(std::fs::remove_file(&tmp))?;
        let publish = || -> io::Result<u64> {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(&data)?;
            drop(f);
            // Verknüpfen überschreibt nie; Dateisysteme ohne Verknüpfungen (exFAT, SMB): umbenennen
            match std::fs::hard_link(&tmp, &dst) {
                Ok(()) => std::fs::remove_file(&tmp)?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists || std::fs::symlink_metadata(&dst).is_ok() => return Err(e),
                Err(_) => std::fs::rename(&tmp, &dst)?,
            }
            Ok(std::fs::symlink_metadata(&dst)?.ino())
        };
        match publish() {
            Ok(ino) => Ok(stamp("c", &sha, &crate::crypto::sha256_hex(&data), ino)),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e.into())
            }
        }
    })
    .await?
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

    use crate::export::testkit::*;

    async fn path_of(st: &AppState, id: &str) -> String {
        sqlx::query_scalar("SELECT path FROM mirror_files WHERE document_id = ?").bind(id).fetch_one(&st.db).await.unwrap()
    }

    async fn mirrored() -> (AppState, tempfile::TempDir, String, String) {
        let (st, dir) = state().await;
        let (u, s) = user(&st, "alice").await;
        sqlx::query("UPDATE spaces SET mirror = 1").execute(&st.db).await.unwrap();
        (st, dir, u, s)
    }

    #[tokio::test]
    async fn geaenderte_dokumente_werden_erneuert() {
        let (st, _dir, u, s) = mirrored().await;
        let id = add_doc(&st, &s, &u, "Brief", b"Seite 1, Seite 2 geheim").await;
        sync(&st).await.unwrap();
        let file = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025/Brief.txt");
        assert_eq!(std::fs::read(&file).unwrap(), b"Seite 1, Seite 2 geheim");
        // Seite löschen: neue Datei, neuer sha256
        storage::write(&st, &id, Variant::Original, b"Seite 1").await.unwrap();
        sqlx::query("UPDATE documents SET sha256 = ? WHERE id = ?").bind(crate::crypto::sha256_hex(b"Seite 1")).bind(&id).execute(&st.db).await.unwrap();
        sync(&st).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"Seite 1");
        // … auch bei Einträgen älterer Versionen (ohne Stand)
        storage::write(&st, &id, Variant::Original, b"Seite").await.unwrap();
        sqlx::query("UPDATE documents SET sha256 = ? WHERE id = ?").bind(crate::crypto::sha256_hex(b"Seite")).bind(&id).execute(&st.db).await.unwrap();
        sqlx::query("UPDATE mirror_files SET stamp = '', root = '', want = ''").execute(&st.db).await.unwrap();
        sync(&st).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"Seite");
        // Ob die alte Datei bearbeitet wurde, ist da nicht mehr zu erkennen: Sie wird aufgehoben
        assert_eq!(std::fs::read(file.with_file_name("Brief (geändert).txt")).unwrap(), b"Seite 1");
    }

    #[tokio::test]
    async fn fremde_dateien_bleiben_liegen() {
        let (st, _dir, u, s) = mirrored().await;
        let folder = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025");
        std::fs::create_dir_all(folder.join("leer")).unwrap();
        std::fs::write(folder.join("Brief.txt"), b"fremd").unwrap();
        let a = add_doc(&st, &s, &u, "Brief", b"unser Brief").await;
        let b = add_doc(&st, &s, &u, "Zettel", b"unser Zettel").await;
        sync(&st).await.unwrap();
        assert_eq!(path_of(&st, &a).await, "Privat/Ohne Absender/2025/Brief (2).txt");
        // Zweiter Lauf ändert nichts
        sync(&st).await.unwrap();
        assert_eq!(path_of(&st, &a).await, "Privat/Ohne Absender/2025/Brief (2).txt");
        // Jemand ersetzt unsere Datei durch eine eigene, danach wird das Dokument gelöscht
        std::fs::remove_file(folder.join("Zettel.txt")).unwrap();
        std::fs::write(folder.join("Zettel.txt"), b"eigene Notiz").unwrap();
        for id in [&a, &b] {
            storage::remove_all(&st, id).await;
            sqlx::query("DELETE FROM documents WHERE id = ?").bind(id).execute(&st.db).await.unwrap();
        }
        sync(&st).await.unwrap();
        assert_eq!(std::fs::read(folder.join("Brief.txt")).unwrap(), b"fremd");
        assert_eq!(std::fs::read(folder.join("Zettel.txt")).unwrap(), b"eigene Notiz");
        assert!(!folder.join("Brief (2).txt").exists() && folder.join("leer").exists());
    }

    /// Nach dem Update kennt der Eintrag keinen Stand: gleiche Kopien übernehmen, bearbeitete aufheben.
    #[tokio::test]
    async fn alte_eintraege_nach_dem_update() {
        let (mut st, _dir, u, s) = mirrored().await;
        let mut ids = Vec::new();
        for n in ["Gleich", "Bearbeitet", "Umbenannt", "Geloescht", "Papierkorb"] {
            ids.push(add_doc(&st, &s, &u, n, format!("Inhalt {n}").as_bytes()).await);
        }
        sync(&st).await.unwrap();
        let folder = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025");
        // Kopien statt Verknüpfungen, wie auf einem anderen Laufwerk oder nach dem Speichern in Word
        let put = |n: &str, data: &str| {
            std::fs::remove_file(folder.join(n)).unwrap();
            std::fs::write(folder.join(n), data).unwrap();
        };
        put("Gleich.txt", "Inhalt Gleich");
        put("Bearbeitet.txt", "meine Fassung");
        put("Umbenannt.txt", "Inhalt Umbenannt");
        put("Geloescht.txt", "auch bearbeitet");
        put("Papierkorb.txt", "Inhalt Papierkorb");
        std::fs::write(folder.join("Bearbeitet (geändert).txt"), "schon da").unwrap();
        let ino = std::fs::metadata(folder.join("Gleich.txt")).unwrap().ino();
        let forget = "UPDATE mirror_files SET stamp = '', root = '', want = ''";
        sqlx::query(forget).execute(&st.db).await.unwrap();
        sqlx::query("UPDATE documents SET title = 'Neu' WHERE id = ?").bind(&ids[2]).execute(&st.db).await.unwrap();
        sqlx::query("DELETE FROM documents WHERE id = ?").bind(&ids[3]).execute(&st.db).await.unwrap();
        sqlx::query("UPDATE documents SET sha256 = sha256 || '@' || id, trashed_from = space_id, space_id = 'trash' WHERE id = ?").bind(&ids[4]).execute(&st.db).await.unwrap();
        let files = || {
            let mut v: Vec<(String, String)> = std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap()).map(|f| (f.file_name().into_string().unwrap(), std::fs::read_to_string(f.path()).unwrap())).collect();
            v.sort();
            v
        };
        let expect = [
            ("Bearbeitet (geändert 2).txt", "meine Fassung"),
            ("Bearbeitet (geändert).txt", "schon da"),
            ("Bearbeitet.txt", "Inhalt Bearbeitet"),
            ("Geloescht (geändert).txt", "auch bearbeitet"),
            ("Gleich.txt", "Inhalt Gleich"),
            ("Neu.txt", "Inhalt Umbenannt"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()));
        // Weitere Läufe lassen die aufgehobenen Dateien in Ruhe
        for _ in 0..2 {
            sync(&st).await.unwrap();
            assert_eq!(files(), expect);
        }
        assert_eq!(std::fs::metadata(folder.join("Gleich.txt")).unwrap().ino(), ino, "nicht neu kopiert");
        let known: String = sqlx::query_scalar("SELECT stamp FROM mirror_files WHERE document_id = ?").bind(&ids[0]).fetch_one(&st.db).await.unwrap();
        assert!(known.starts_with("c:"), "{known}");
        // Verschlüsselung an, Eintrag wieder ohne Stand: unsere Dateien weg, die eigenen bleiben unverändert
        put("Bearbeitet.txt", "zweite Fassung");
        sqlx::query(forget).execute(&st.db).await.unwrap();
        st.vault = st.vault.with_mode(FileMode::Encrypted);
        sync(&st).await.unwrap();
        let names: Vec<String> = files().into_iter().map(|f| f.0).collect();
        assert_eq!(names, ["Bearbeitet (geändert 2).txt", "Bearbeitet (geändert 3).txt", "Bearbeitet (geändert).txt", "Geloescht (geändert).txt"]);
        assert_eq!(std::fs::read(folder.join("Bearbeitet (geändert 3).txt")).unwrap(), b"zweite Fassung");
    }

    /// Kopie an Ort und Stelle bearbeitet (gleicher Inode): gehört nicht mehr uns.
    #[tokio::test]
    async fn bearbeitete_kopie_bleibt() {
        let (mut st, _dir, u, s) = mirrored().await;
        let id = add_doc(&st, &s, &u, "Brief", b"geheim").await;
        sync(&st).await.unwrap();
        let file = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025/Brief.txt");
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, b"meine Notizen").unwrap();
        let sha = crate::crypto::sha256_hex(b"geheim");
        sqlx::query("UPDATE mirror_files SET stamp = ?").bind(stamp("c", &sha, &sha, std::fs::metadata(&file).unwrap().ino())).execute(&st.db).await.unwrap();
        sqlx::query("DELETE FROM documents WHERE id = ?").bind(&id).execute(&st.db).await.unwrap();
        st.vault = st.vault.with_mode(FileMode::Encrypted);
        sync(&st).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"meine Notizen");
    }

    /// Laufwerk nicht eingehängt: nichts vergessen, nach dem Einhängen aufräumen.
    #[tokio::test]
    async fn fehlendes_laufwerk_wird_nachgeholt() {
        let (mut st, dir, u, s) = mirrored().await;
        let id = add_doc(&st, &s, &u, "Brief", b"geheim").await;
        sync(&st).await.unwrap();
        let away = dir.path().join("abgezogen");
        std::fs::rename(&st.cfg.mirror_dir, &away).unwrap();
        std::fs::create_dir(&st.cfg.mirror_dir).unwrap();
        storage::remove_all(&st, &id).await;
        sqlx::query("DELETE FROM documents WHERE id = ?").bind(&id).execute(&st.db).await.unwrap();
        assert!(sync(&st).await.unwrap_err().to_string().contains("eingehängt"));
        st.vault = st.vault.with_mode(FileMode::Encrypted);
        assert!(sync(&st).await.is_err());
        std::fs::remove_dir(&st.cfg.mirror_dir).unwrap();
        std::fs::rename(&away, &st.cfg.mirror_dir).unwrap();
        let file = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025/Brief.txt");
        assert!(file.exists());
        sync(&st).await.unwrap();
        assert!(!st.cfg.mirror_dir.join("Privat").exists() && st.cfg.mirror_dir.exists());
        let left: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM mirror_files) + (SELECT COUNT(*) FROM mirror_leftovers)").fetch_one(&st.db).await.unwrap();
        assert_eq!(left, 0);
    }

    /// Abbruch zwischen Anlegen und Bestätigen hinterlässt keine unbekannte Datei.
    #[tokio::test]
    async fn abgebrochener_lauf() {
        let (st, _dir, u, s) = mirrored().await;
        let id = add_doc(&st, &s, &u, "Brief", b"geheim").await;
        sync(&st).await.unwrap();
        let sha = crate::crypto::sha256_hex(b"geheim");
        sqlx::query("UPDATE mirror_files SET stamp = ?").bind(stamp("p", &sha, &sha, 0)).execute(&st.db).await.unwrap();
        let folder = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025");
        std::fs::write(folder.join(tmp_name(&id)), b"halb").unwrap();
        sync(&st).await.unwrap();
        let names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(names, ["Brief.txt"]);
        // Datei älterer Versionen ganz ohne Eintrag: wird übernommen statt verdoppelt
        sqlx::query("DELETE FROM mirror_files").execute(&st.db).await.unwrap();
        sync(&st).await.unwrap();
        assert_eq!(path_of(&st, &id).await, "Privat/Ohne Absender/2025/Brief.txt");
    }

    #[tokio::test]
    async fn gleichnamige_bereiche_bleiben_getrennt() {
        let (st, _dir, u, s) = mirrored().await;
        let (u2, s2) = user(&st, "bob").await;
        sqlx::query("UPDATE spaces SET mirror = 1").execute(&st.db).await.unwrap();
        let a = add_doc(&st, &s, &u, "Mahnung", b"a").await;
        let b = add_doc(&st, &s2, &u2, "Mahnung", b"b").await;
        sync(&st).await.unwrap();
        assert_eq!(path_of(&st, &a).await, "Privat/Ohne Absender/2025/Mahnung.txt");
        assert_eq!(path_of(&st, &b).await, format!("Privat ({})/Ohne Absender/2025/Mahnung.txt", &s2[30..]));
    }

    /// Ein Symlink im Ablage-Ordner führt nicht nach draußen – weder beim Anlegen noch beim Löschen.
    #[tokio::test]
    async fn symlinks_fuehren_nicht_hinaus() {
        let (st, dir, u, s) = mirrored().await;
        let id = add_doc(&st, &s, &u, "Brief", b"geheim").await;
        sync(&st).await.unwrap();
        let outside = dir.path().join("fremd");
        std::fs::rename(st.cfg.mirror_dir.join("Privat"), &outside).unwrap();
        std::os::unix::fs::symlink(&outside, st.cfg.mirror_dir.join("Privat")).unwrap();
        sqlx::query("DELETE FROM documents WHERE id = ?").bind(&id).execute(&st.db).await.unwrap();
        assert!(sync(&st).await.is_err());
        assert!(outside.join("Ohne Absender/2025/Brief.txt").exists());
        add_doc(&st, &s, &u, "Neu", b"neu").await;
        let _ = sync(&st).await;
        assert!(!outside.join("Ohne Absender/2025/Neu.txt").exists());
    }

    /// Anderes Laufwerk: Kopie statt Verknüpfung (nur wenn /dev/shm eines ist).
    #[tokio::test]
    async fn kopie_auf_anderem_laufwerk() {
        let Ok(shm) = tempfile::tempdir_in("/dev/shm") else { return };
        let (mut st, dir, u, s) = mirrored().await;
        if std::fs::metadata(shm.path()).unwrap().dev() == std::fs::metadata(dir.path()).unwrap().dev() {
            return;
        }
        let mut cfg = (*st.cfg).clone();
        cfg.mirror_dir = shm.path().join("ablage");
        st.cfg = std::sync::Arc::new(cfg);
        let id = add_doc(&st, &s, &u, "Brief", b"geheim").await;
        sync(&st).await.unwrap();
        let folder = st.cfg.mirror_dir.join("Privat/Ohne Absender/2025");
        let names = || std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name()).collect::<Vec<_>>();
        assert_eq!(names(), ["Brief.txt"]);
        let stamp: String = sqlx::query_scalar("SELECT stamp FROM mirror_files").fetch_one(&st.db).await.unwrap();
        assert!(stamp.starts_with("c:"));
        // Ordner an anderer Stelle eingehängt: Einträge gelten weiter
        let mut cfg = (*st.cfg).clone();
        cfg.mirror_dir = shm.path().join("ablage2");
        std::fs::rename(&st.cfg.mirror_dir, &cfg.mirror_dir).unwrap();
        st.cfg = std::sync::Arc::new(cfg);
        sync(&st).await.unwrap();
        let after: String = sqlx::query_scalar("SELECT stamp FROM mirror_files WHERE path = 'Privat/Ohne Absender/2025/Brief.txt'").fetch_one(&st.db).await.unwrap();
        assert_eq!(after, stamp);
        sqlx::query("DELETE FROM documents WHERE id = ?").bind(&id).execute(&st.db).await.unwrap();
        sync(&st).await.unwrap();
        assert!(!st.cfg.mirror_dir.join("Privat").exists());
    }
}
