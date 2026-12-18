//! Automatische Zuordnung von Tags, Absendern und Dokumentarten – wie in Paperless-ngx.
//!
//! Jeder Eintrag hat eine Regel:
//! * `none`     – nie automatisch
//! * `any`      – eines der Wörter kommt vor
//! * `all`      – alle Wörter kommen vor
//! * `literal`  – genau diese Zeichenfolge (als ganze Wörter)
//! * `regex`    – regulärer Ausdruck
//! * `fuzzy`    – ungefähr diese Zeichenfolge (Tippfehler, OCR-Fehler)
//! * `auto`     – lernt aus bereits zugeordneten Dokumenten (Naive-Bayes-Klassifikator je Bereich)

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};
use sqlx::SqlitePool;

pub const ALGOS: [&str; 7] = ["none", "any", "all", "literal", "regex", "fuzzy", "auto"];

#[derive(Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub algo: String,
    pub text: String,
    pub insensitive: bool,
}

/// Wörter einer Regel; „in Anführungszeichen“ bleibt zusammen.
fn split_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let re = Regex::new(r#""([^"]+)"|(\S+)"#).expect("regex");
    for c in re.captures_iter(text) {
        let w = c.get(1).or(c.get(2)).map(|m| m.as_str().trim()).unwrap_or("");
        if !w.is_empty() {
            out.push(w.to_string());
        }
    }
    out
}

/// Wort oder Phrase als Regex mit Wortgrenzen; Leerraum in Phrasen ist flexibel.
fn word_regex(word: &str, insensitive: bool) -> Option<Regex> {
    let body = word.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"\s+");
    if body.is_empty() {
        return None;
    }
    RegexBuilder::new(&format!(r"(?:^|\W){body}(?:\W|$)")).case_insensitive(insensitive).size_limit(1 << 20).build().ok()
}

pub fn normalize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Levenshtein-Abstand mit Abbruch, sobald `max` sicher überschritten ist.
fn levenshtein_within(a: &[char], b: &[char], max: usize) -> bool {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > max {
            return false;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()] <= max
}

/// Grenzen für „ungefähr“, damit eine Regel den Server nicht auslasten kann.
pub const FUZZY_MAX_PATTERN: usize = 100;
const FUZZY_MAX_TEXT: usize = 50_000;

/// Ungefährer Treffer: ein Textausschnitt mit gleicher Wortanzahl ist zu ≥ 85 % gleich.
fn fuzzy_contains(text: &str, needle: &str) -> bool {
    let needle = normalize(needle);
    if needle.chars().count() < 3 {
        return false;
    }
    let n: Vec<char> = needle.chars().take(FUZZY_MAX_PATTERN).collect();
    let end = text.char_indices().nth(FUZZY_MAX_TEXT).map_or(text.len(), |(i, _)| i);
    let words: Vec<&str> = text[..end].split(' ').collect();
    let k = needle.split(' ').count();
    let max_dist = n.len() * 15 / 100;
    for w in 0..words.len().saturating_sub(k - 1) {
        let cand: Vec<char> = words[w..w + k].join(" ").chars().collect();
        if cand.len().abs_diff(n.len()) > max_dist {
            continue;
        }
        // Schnellfilter: Unterscheiden sich die Buchstaben-Häufigkeiten zu stark, kann der
        // Abstand nicht klein genug sein (untere Schranke) – spart die teure Rechnung fast immer.
        let mut hist: HashMap<char, i32> = HashMap::new();
        for c in &cand {
            *hist.entry(*c).or_default() += 1;
        }
        for c in &n {
            *hist.entry(*c).or_default() -= 1;
        }
        let (more, less) = hist.values().fold((0usize, 0usize), |(m, l), v| if *v > 0 { (m + *v as usize, l) } else { (m, l + (-*v) as usize) });
        if more.max(less) > max_dist {
            continue;
        }
        if levenshtein_within(&cand, &n, max_dist) {
            return true;
        }
    }
    false
}

/// Prüft eine feste Regel (nicht `auto`). `norm` ist der normalisierte Text für `fuzzy`.
pub fn matches(rule: &Rule, text: &str, norm: &str) -> bool {
    let pattern = rule.text.trim();
    if pattern.is_empty() {
        return false;
    }
    match rule.algo.as_str() {
        "any" => split_words(pattern).iter().filter_map(|w| word_regex(w, rule.insensitive)).any(|r| r.is_match(text)),
        "all" => {
            let words = split_words(pattern);
            !words.is_empty() && words.iter().all(|w| word_regex(w, rule.insensitive).is_some_and(|r| r.is_match(text)))
        }
        "literal" => word_regex(pattern, rule.insensitive).is_some_and(|r| r.is_match(text)),
        "regex" => RegexBuilder::new(pattern).case_insensitive(rule.insensitive).size_limit(1 << 20).build().is_ok_and(|r| r.is_match(text)),
        "fuzzy" => fuzzy_contains(norm, pattern),
        _ => false,
    }
}

/// Regel prüfen (z. B. für die Testfunktion im Regel-Editor). Fehler bei ungültigem Regex.
pub fn validate(algo: &str, text: &str) -> Result<(), String> {
    if !ALGOS.contains(&algo) {
        return Err("Unbekannte Zuordnungsart".into());
    }
    if text.chars().count() > 1000 {
        return Err("Suchtext zu lang".into());
    }
    if algo == "fuzzy" && text.chars().count() > FUZZY_MAX_PATTERN {
        return Err(format!("Für „ungefähr“ höchstens {FUZZY_MAX_PATTERN} Zeichen"));
    }
    if algo == "regex" {
        RegexBuilder::new(text).size_limit(1 << 20).build().map_err(|_| "Der Suchausdruck ist fehlerhaft (z. B. fehlt eine Klammer). Prüfe ihn oder wähle eine andere Suchart.".to_string())?;
    }
    Ok(())
}

// ---------------------------------------------------------------- Klassifikator

/// Wörter für den Klassifikator: klein geschrieben, nur Buchstaben, 3–30 Zeichen, je Dokument einmal.
fn features(text: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for w in text.split(|c: char| !c.is_alphabetic()) {
        let n = w.chars().count();
        if (3..=30).contains(&n) {
            set.insert(w.to_lowercase());
        }
        if set.len() >= 5000 {
            break;
        }
    }
    set
}

/// Multinomiales Naive Bayes über das Vorkommen von Wörtern.
#[derive(Default)]
struct Nb {
    /// Klasse → (Anzahl Dokumente, Summe Wörter, Wort → Anzahl)
    classes: HashMap<String, (f64, f64, HashMap<u32, f64>)>,
    total: f64,
}

impl Nb {
    fn add(&mut self, class: &str, feats: &[u32]) {
        let c = self.classes.entry(class.to_string()).or_default();
        c.0 += 1.0;
        c.1 += feats.len() as f64;
        for f in feats {
            *c.2.entry(*f).or_default() += 1.0;
        }
        self.total += 1.0;
    }

    /// Log-Wahrscheinlichkeiten je Klasse (unnormiert).
    fn scores(&self, feats: &[u32], vocab: usize) -> Vec<(String, f64)> {
        let v = vocab as f64;
        self.classes
            .iter()
            .map(|(name, (docs, words, counts))| {
                let mut s = (docs / self.total).ln();
                for f in feats {
                    s += ((counts.get(f).copied().unwrap_or(0.0) + 0.5) / (words + 0.5 * v)).ln();
                }
                (name.clone(), s)
            })
            .collect()
    }

    /// Wahrscheinlichste Klasse mit Wahrscheinlichkeit (Softmax).
    fn predict(&self, feats: &[u32], vocab: usize) -> Option<(String, f64)> {
        let scores = self.scores(feats, vocab);
        let max = scores.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
        let sum: f64 = scores.iter().map(|s| (s.1 - max).exp()).sum();
        scores.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, s)| (n, (s - max).exp() / sum))
    }
}

pub struct Model {
    vocab: HashMap<String, u32>,
    correspondents: Option<Nb>,
    types: Option<Nb>,
    tags: Vec<(String, Nb)>,
    fingerprint: (i64, String),
    built: Instant,
    /// So lange hat das Lernen gedauert
    took: Duration,
}

const NONE: &str = "";
/// Mindestens so viele Dokumente braucht eine Klasse, bevor sie gelernt wird.
const MIN_DOCS: usize = 2;
/// Mindest-Wahrscheinlichkeit für einen Vorschlag.
const MIN_PROB: f64 = 0.7;

struct TrainDoc {
    words: Vec<u32>,
    correspondent: Option<String>,
    doc_type: Option<String>,
    tags: HashSet<String>,
}

fn build(rows: Vec<(String, Option<String>, Option<String>, Option<String>)>, auto_corr: &HashSet<String>, auto_types: &HashSet<String>, auto_tags: &HashSet<String>, fingerprint: (i64, String)) -> Model {
    // Wörter, die in mindestens zwei Dokumenten vorkommen
    let sets: Vec<HashSet<String>> = rows.iter().map(|r| features(&r.0)).collect();
    let mut df: HashMap<&str, usize> = HashMap::new();
    for s in &sets {
        for w in s {
            *df.entry(w.as_str()).or_default() += 1;
        }
    }
    let limit = (rows.len() * 9 / 10).max(2); // Wörter in fast allen Dokumenten sagen nichts
    let mut vocab = HashMap::new();
    for (w, n) in df {
        if n >= 2 && (rows.len() < 10 || n <= limit) {
            let next = vocab.len() as u32;
            vocab.insert(w.to_string(), next);
        }
    }
    let docs: Vec<TrainDoc> = rows
        .into_iter()
        .zip(sets)
        .map(|((_, corr, ty, tags), s)| TrainDoc {
            words: s.iter().filter_map(|w| vocab.get(w).copied()).collect(),
            correspondent: corr,
            doc_type: ty,
            tags: tags.map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default(),
        })
        .collect();

    let single = |pick: &dyn Fn(&TrainDoc) -> Option<&String>, auto: &HashSet<String>| -> Option<Nb> {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for d in &docs {
            if let Some(c) = pick(d).filter(|c| auto.contains(*c)) {
                *count.entry(c.as_str()).or_default() += 1;
            }
        }
        if !count.values().any(|n| *n >= MIN_DOCS) {
            return None;
        }
        let mut nb = Nb::default();
        for d in &docs {
            let class = match pick(d) {
                Some(c) if count.get(c.as_str()).is_some_and(|n| *n >= MIN_DOCS) => c.as_str(),
                // Seltene oder fest geregelte Einträge nicht lernen; Dokumente ohne Zuordnung zählen als „keine“
                Some(_) => continue,
                None => NONE,
            };
            nb.add(class, &d.words);
        }
        Some(nb)
    };
    let correspondents = single(&|d| d.correspondent.as_ref(), auto_corr);
    let types = single(&|d| d.doc_type.as_ref(), auto_types);

    let mut tags = Vec::new();
    for tag in auto_tags {
        let pos = docs.iter().filter(|d| d.tags.contains(tag)).count();
        if pos < MIN_DOCS || pos == docs.len() {
            continue;
        }
        let mut nb = Nb::default();
        for d in &docs {
            nb.add(if d.tags.contains(tag) { "yes" } else { "no" }, &d.words);
        }
        tags.push((tag.clone(), nb));
    }
    Model { vocab, correspondents, types, tags, fingerprint, built: Instant::now(), took: Duration::ZERO }
}

#[derive(Default, Debug)]
pub struct Prediction {
    pub correspondent: Option<String>,
    pub doc_type: Option<String>,
    pub tags: Vec<String>,
}

impl Model {
    fn predict(&self, text: &str) -> Prediction {
        let feats: Vec<u32> = features(text).iter().filter_map(|w| self.vocab.get(w).copied()).collect();
        // Zu wenig bekannte Wörter (kaum lesbarer Scan, leere Seite): nicht raten – sonst
        // gewinnt einfach der häufigste Absender
        if feats.len() < MIN_FEATURES {
            return Prediction::default();
        }
        let v = self.vocab.len().max(1);
        let pick = |nb: &Option<Nb>| nb.as_ref().and_then(|nb| nb.predict(&feats, v)).filter(|(c, p)| c != NONE && *p >= MIN_PROB).map(|(c, _)| c);
        Prediction {
            correspondent: pick(&self.correspondents),
            doc_type: pick(&self.types),
            tags: self.tags.iter().filter(|(_, nb)| nb.predict(&feats, v).is_some_and(|(c, p)| c == "yes" && p >= MIN_PROB)).map(|(t, _)| t.clone()).collect(),
        }
    }
}

type Cache = Mutex<HashMap<String, Arc<Model>>>;
fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// So viele bekannte Wörter braucht ein Text mindestens für eine Vorhersage
const MIN_FEATURES: usize = 3;

/// Höchstens so oft neu lernen, wenn sich etwas geändert hat (schont große Importe).
/// Dauert das Lernen lange (großes Archiv, kleines Gerät), wird entsprechend seltener gelernt.
const RETRAIN_AFTER: Duration = Duration::from_secs(30);
/// Pro Dokument genügt der Anfang zum Lernen: Absender und Art stehen oben.
const TRAIN_CHARS: i64 = 8_000;

/// Lernt (falls nötig) und sagt Zuordnungen für einen Text voraus.
async fn predict(db: &SqlitePool, space: &str, text: &str) -> anyhow::Result<Prediction> {
    // Gelernt wird aus Dokumenten, die nicht mehr im Posteingang liegen (also geprüft sind).
    const TRAIN_WHERE: &str = "d.space_id = ? AND d.status = 'done' AND d.matched = 1
        AND NOT EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.is_inbox = 1)";
    let fingerprint: (i64, String) = sqlx::query_as(&format!("SELECT COUNT(*), COALESCE(MAX(d.updated_at), '') FROM documents d WHERE {TRAIN_WHERE}")).bind(space).fetch_one(db).await?;
    let current = cache().lock().unwrap().get(space).cloned();
    let model = match current {
        Some(m) if m.fingerprint == fingerprint || m.built.elapsed() < RETRAIN_AFTER.max(m.took * 10) => m,
        _ => {
            let ids = |table: &'static str| async move {
                sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {table} WHERE space_id = ? AND match_algo = 'auto'")).bind(space).fetch_all(db).await.map(|v| v.into_iter().collect::<HashSet<_>>())
            };
            let auto_corr = ids("correspondents").await?;
            let auto_types = ids("doc_types").await?;
            let auto_tags: HashSet<String> =
                sqlx::query_scalar::<_, String>("SELECT id FROM tags WHERE space_id = ? AND match_algo = 'auto' AND is_inbox = 0").bind(space).fetch_all(db).await?.into_iter().collect();
            let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
                "SELECT substr(d.title || ' ' || d.content, 1, {TRAIN_CHARS}), d.correspondent_id, d.doc_type_id,
                        (SELECT group_concat(tag_id) FROM document_tags x WHERE x.document_id = d.id)
                 FROM documents d WHERE {TRAIN_WHERE} ORDER BY d.added_at DESC LIMIT 5000"
            ))
            .bind(space)
            .fetch_all(db)
            .await?;
            let started = Instant::now();
            let mut m = tokio::task::spawn_blocking(move || build(rows, &auto_corr, &auto_types, &auto_tags, fingerprint)).await?;
            m.took = started.elapsed();
            let m = Arc::new(m);
            cache().lock().unwrap().insert(space.to_string(), m.clone());
            m
        }
    };
    let text = text.chars().take(TRAIN_CHARS as usize).collect::<String>();
    Ok(tokio::task::spawn_blocking(move || model.predict(&text)).await?)
}

pub fn forget(space: &str) {
    cache().lock().unwrap().remove(space);
}

async fn rules(db: &SqlitePool, table: &str, space: &str) -> anyhow::Result<Vec<Rule>> {
    let rows: Vec<(String, String, String, String, bool)> =
        sqlx::query_as(&format!("SELECT id, name, match_algo, match_text, match_insensitive FROM {table} WHERE space_id = ? ORDER BY name COLLATE NOCASE")).bind(space).fetch_all(db).await?;
    Ok(rows.into_iter().map(|(id, name, algo, text, insensitive)| Rule { id, name, algo, text, insensitive }).collect())
}

/// Ergebnis der Zuordnung für ein neues Dokument.
#[derive(Default, Debug)]
pub struct Assignment {
    pub correspondent: Option<String>,
    pub doc_type: Option<String>,
    pub tags: Vec<String>,
    /// Speicherpfad – nur über feste Regeln (nicht gelernt)
    pub storage_path: Option<String>,
}

/// Feste Regeln zuerst, dann der gelernte Vorschlag (nur für Einträge mit „automatisch“).
/// Was in diesem Bereich automatisch zugeordnet werden darf: (Tags, Absender, Arten, Speicherpfade)
pub async fn auto_flags(db: &SqlitePool, space: &str) -> (bool, bool, bool, bool) {
    // Dokumentarten ganz ausgeschaltet (Einstellungen → Funktionen)? Dann auch nie automatisch.
    sqlx::query_as(
        "SELECT auto_tags, auto_correspondents,
                auto_types AND COALESCE((SELECT json_extract(value, '$.doc_types') FROM settings WHERE key = 'features'), 1),
                auto_paths FROM spaces WHERE id = ?",
    )
        .bind(space)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .unwrap_or((true, true, true, true))
}

/// Zuordnung nach Regeln und Gelerntem – nur für Arten, die im Bereich auf „automatisch“ stehen.
pub async fn assign(db: &SqlitePool, space: &str, title: &str, content: &str) -> anyhow::Result<Assignment> {
    let (tags, corr, types, paths) = auto_flags(db, space).await;
    let mut out = assign_all(db, space, title, content).await?;
    if !tags {
        out.tags.clear();
    }
    if !corr {
        out.correspondent = None;
    }
    if !types {
        out.doc_type = None;
    }
    if !paths {
        out.storage_path = None;
    }
    Ok(out)
}

async fn assign_all(db: &SqlitePool, space: &str, title: &str, content: &str) -> anyhow::Result<Assignment> {
    let text = format!("{title}\n{content}");
    let text: String = text.chars().take(200_000).collect();
    let corr_rules = rules(db, "correspondents", space).await?;
    let type_rules = rules(db, "doc_types", space).await?;
    let tag_rules = rules(db, "tags", space).await?;
    let path_rules = rules(db, "storage_paths", space).await?;
    // Regeln prüfen kostet Rechenzeit → nicht im Async-Thread
    let (mut out, text, corr_rules, type_rules, tag_rules) = tokio::task::spawn_blocking(move || {
        let norm = normalize(&text);
        let first = |rules: &[Rule]| rules.iter().filter(|r| matches(r, &text, &norm)).max_by_key(|r| r.text.chars().count()).map(|r| r.id.clone());
        let out = Assignment {
            correspondent: first(&corr_rules),
            doc_type: first(&type_rules),
            tags: tag_rules.iter().filter(|r| matches(r, &text, &norm)).map(|r| r.id.clone()).collect(),
            storage_path: first(&path_rules),
        };
        (out, text, corr_rules, type_rules, tag_rules)
    })
    .await?;

    let any_auto = corr_rules.iter().chain(&type_rules).chain(&tag_rules).any(|r| r.algo == "auto");
    // Kaum lesbarer Text (unter ~200 Buchstaben): das Gelernte nicht raten lassen – sonst
    // gewinnt bei Zeichensalat einfach der häufigste Absender
    let readable = content.chars().filter(|c| c.is_alphabetic()).count() >= 200;
    if any_auto && readable {
        match predict(db, space, &text).await {
            Ok(p) => {
                out.correspondent = out.correspondent.or(p.correspondent);
                out.doc_type = out.doc_type.or(p.doc_type);
                for t in p.tags {
                    if !out.tags.contains(&t) {
                        out.tags.push(t);
                    }
                }
            }
            Err(e) => tracing::warn!("Klassifikator {space}: {e:#}"),
        }
    }
    // Noch nichts gelernt: Absender mit „automatisch“ werden am Namen erkannt – nur im
    // Briefkopf und in der Fußzeile. Mitten im Text genannte Firmen („wie mit der Telekom
    // vereinbart“) sind meist nicht der Absender.
    if out.correspondent.is_none() {
        let chars: Vec<char> = text.chars().collect();
        let head: String = chars.iter().take(1500).collect();
        let tail: String = chars.iter().skip(chars.len().saturating_sub(800).max(1500)).collect();
        let edges = format!("{head}\n{tail}");
        out.correspondent = corr_rules
            .iter()
            .filter(|r| r.algo == "auto" && r.name.chars().count() >= 3)
            .filter(|r| word_regex(&r.name, true).is_some_and(|re| re.is_match(&edges)))
            .max_by_key(|r| r.name.chars().count())
            .map(|r| r.id.clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(algo: &str, text: &str) -> Rule {
        Rule { id: "x".into(), name: "x".into(), algo: algo.into(), text: text.into(), insensitive: true }
    }
    fn m(algo: &str, pat: &str, text: &str) -> bool {
        matches(&rule(algo, pat), text, &normalize(text))
    }

    #[test]
    fn rules() {
        let t = "Ihre Rechnung der Stadtwerke München für Strom, Kundennummer 4711";
        assert!(m("any", "Gas Strom", t));
        assert!(!m("any", "Gas Wasser", t));
        assert!(m("all", "rechnung strom", t));
        assert!(!m("all", "rechnung gas", t));
        assert!(m("all", "\"stadtwerke münchen\" strom", t));
        assert!(m("literal", "Stadtwerke München", t));
        assert!(!m("literal", "Stadtwerke Berlin", t));
        assert!(!m("literal", "werke", t)); // nur ganze Wörter
        assert!(m("regex", r"kundennummer\s+\d{4}", t));
        assert!(m("fuzzy", "Stadtwerk Munchen", t));
        assert!(!m("fuzzy", "Telekom Deutschland", t));
        assert!(!m("none", "Strom", t));
        assert!(!m("auto", "Strom", t));
        let mut r = rule("literal", "strom");
        r.insensitive = false;
        assert!(!matches(&r, t, &normalize(t)));
        assert!(validate("regex", "(").is_err());
        assert!(validate("fuzzy", &"a ".repeat(100)).is_err());
        // Worst Case bleibt schnell
        let start = std::time::Instant::now();
        let big = "b ".repeat(100_000);
        let pat = "a ".repeat(49);
        assert!(!m("fuzzy", &pat, &big));
        // Großzügig: CI-Rechner sind langsam und teilen sich die Kerne mit anderen Tests; quadratisches Verhalten läge weit darüber.
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "fuzzy zu langsam: {:?}", start.elapsed());
    }

    #[test]
    fn classifier_learns() {
        let mut rows = Vec::new();
        for i in 0..6 {
            rows.push((format!("Stadtwerke Stromabrechnung Zählerstand Kilowattstunden Abschlag {i}"), Some("sw".to_string()), Some("rechnung".to_string()), Some("strom".to_string())));
            rows.push((format!("Versicherung Police Hausrat Beitrag Versicherungsschein {i}"), Some("allianz".to_string()), Some("vertrag".to_string()), Some("versicherung".to_string())));
            rows.push((format!("Arztpraxis Befund Termin Überweisung Patient {i}"), None, None, None));
        }
        let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let model = build(rows, &all(&["sw", "allianz"]), &all(&["rechnung", "vertrag"]), &all(&["strom", "versicherung"]), (0, String::new()));
        let p = model.predict("Ihre neue Police zur Hausrat Versicherung, Beitrag ab Januar");
        assert_eq!(p.correspondent.as_deref(), Some("allianz"));
        assert_eq!(p.doc_type.as_deref(), Some("vertrag"));
        assert_eq!(p.tags, vec!["versicherung".to_string()]);
        let p = model.predict("Abschlag Strom: Zählerstand bitte melden, Kilowattstunden");
        assert_eq!(p.correspondent.as_deref(), Some("sw"));
        let p = model.predict("Befund vom Arzt, Termin zur Überweisung");
        assert_eq!(p.correspondent, None);
    }
}
