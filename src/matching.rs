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
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#""([^"]+)"|(\S+)"#).expect("regex"));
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

/// Klein geschrieben, Leerraum zu einem Leerzeichen – für die Namenssuche mit [`has_words`]
fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Kommt `name` als ganze Wörter in `text` vor? Beides vorher mit [`flat`] aufbereitet.
/// Wie [`word_regex`], aber ohne für jeden Namen einen Ausdruck zu übersetzen.
fn has_words(text: &str, name: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    !name.is_empty() && text.match_indices(name).any(|(i, _)| edge(text[..i].chars().next_back()) && edge(text[i + name.len()..].chars().next()))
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

/// So lange dürfen alle Regeln eines Bereichs zusammen an einem Dokument rechnen
const RULES_BUDGET: Duration = Duration::from_secs(60);
/// Höchstens so viele Einträge je Bereich und Art (Tags, Absender …)
pub const MAX_ENTRIES: i64 = 10_000;

/// Bis zu dieser übersetzten Größe ist ein Suchausdruck auch auf langem Text schnell genug
const CHEAP_REGEX: usize = 128 << 10;
/// Größere laufen in Abschnitten (Byte) über den Text und hören nach `REGEX_BUDGET` auf.
/// Der Überhang fängt Treffer auf, die über eine Abschnittsgrenze gehen.
const REGEX_STEP: usize = 4_000;
const REGEX_OVERLAP: usize = 2_000;
const REGEX_BUDGET: Duration = Duration::from_secs(5);

/// Suchausdruck einer Regel. Kosten = Größe des Ausdrucks × Textlänge: `a{0,5000}x` bräuchte auf
/// 200 000 Zeichen viele Minuten. Gewöhnliche Ausdrücke mit `\w{3,20}` werden wegen Unicode
/// ebenfalls groß, sind aber schnell fertig – deshalb zählt die Zeit und nicht nur die Größe.
fn regex_matches(pattern: &str, insensitive: bool, text: &str) -> bool {
    let build = |size| RegexBuilder::new(pattern).case_insensitive(insensitive).size_limit(size).build();
    if let Ok(re) = build(CHEAP_REGEX) {
        return re.is_match(text);
    }
    let Ok(re) = build(1 << 20) else { return false };
    let start = Instant::now();
    let cut = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let mut from = 0;
    loop {
        let end = cut((from + REGEX_STEP + REGEX_OVERLAP).min(text.len()));
        // Am Abschnittsende sähe es für „$“ und „\b“ aus wie das Textende: solche Treffer zählen
        // erst, wenn der nächste Abschnitt sie bestätigt
        if re.find_at(&text[..end], from).is_some_and(|m| m.end() < end || end == text.len()) {
            return true;
        }
        if end == text.len() || start.elapsed() > REGEX_BUDGET {
            return false;
        }
        from = cut(from + REGEX_STEP);
    }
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
        "regex" => regex_matches(pattern, rule.insensitive, text),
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

/// Gelerntes eines Bereichs: die Wörter der Dokumente als Nummern und je Klasse (Absender, Art,
/// Tag) nur die Liste ihrer Dokumente. Gezählt wird erst beim Vorhersagen (Naive Bayes) – so
/// braucht ein weiterer Tag keine eigene Worttabelle.
pub struct Model {
    vocab: HashMap<String, u32>,
    /// Bekannte Wörter je Dokument
    docs: Vec<Vec<u32>>,
    correspondents: Vec<(String, Vec<u32>)>,
    types: Vec<(String, Vec<u32>)>,
    tags: Vec<(String, Vec<u32>)>,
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
/// Höchstens so viele verschiedene Wörter lernen (die neuesten Dokumente zuerst). Ein Archiv mit
/// 5000 deutschen Briefen kommt auf etwa 100 000.
const MAX_VOCAB: usize = 400_000;
/// Höchstens so viele Tags je Dokument lernen
const MAX_DOC_TAGS: usize = 200;

fn build(rows: Vec<(String, Option<String>, Option<String>, Option<String>)>, auto_corr: &HashSet<String>, auto_types: &HashSet<String>, auto_tags: &HashSet<String>, fingerprint: (i64, String)) -> Model {
    let total = rows.len();
    let mut vocab: HashMap<String, u32> = HashMap::new();
    let mut df: Vec<u32> = Vec::new();
    let mut docs: Vec<Vec<u32>> = Vec::with_capacity(total);
    let mut corr: Vec<Option<String>> = Vec::with_capacity(total);
    let mut types: Vec<Option<String>> = Vec::with_capacity(total);
    let mut tag_docs: HashMap<String, Vec<u32>> = HashMap::new();
    for (i, (text, c, t, tags)) in rows.into_iter().enumerate() {
        let mut words = Vec::new();
        for w in features(&text) {
            let n = match vocab.get(&w) {
                Some(n) => *n,
                None if vocab.len() < MAX_VOCAB => {
                    let n = vocab.len() as u32;
                    vocab.insert(w, n);
                    df.push(0);
                    n
                }
                None => continue,
            };
            df[n as usize] += 1;
            words.push(n);
        }
        docs.push(words);
        corr.push(c);
        types.push(t);
        for tag in tags.as_deref().unwrap_or("").split(',').filter(|t| auto_tags.contains(*t)).take(MAX_DOC_TAGS) {
            tag_docs.entry(tag.to_string()).or_default().push(i as u32);
        }
    }
    // Wörter, die in mindestens zwei Dokumenten vorkommen; Wörter in fast allen sagen nichts
    let limit = (total * 9 / 10).max(2);
    let keep = |n: u32| {
        let c = df[n as usize] as usize;
        c >= 2 && (total < 10 || c <= limit)
    };
    let mut renumber: Vec<Option<u32>> = vec![None; df.len()];
    vocab.retain(|_, n| keep(*n));
    vocab.shrink_to_fit();
    for (new, n) in vocab.values_mut().enumerate() {
        renumber[*n as usize] = Some(new as u32);
        *n = new as u32;
    }
    for d in &mut docs {
        *d = d.iter().filter_map(|n| renumber[*n as usize]).collect();
    }

    let single = |picks: &[Option<String>], auto: &HashSet<String>| -> Vec<(String, Vec<u32>)> {
        let mut classes: HashMap<&str, Vec<u32>> = HashMap::new();
        let mut none = Vec::new();
        for (i, p) in picks.iter().enumerate() {
            match p {
                Some(c) if auto.contains(c) => classes.entry(c).or_default().push(i as u32),
                // Seltene oder fest geregelte Einträge nicht lernen; Dokumente ohne Zuordnung zählen als „keine“
                Some(_) => {}
                None => none.push(i as u32),
            }
        }
        let mut out: Vec<(String, Vec<u32>)> = classes.into_iter().filter(|(_, d)| d.len() >= MIN_DOCS).map(|(c, d)| (c.to_string(), d)).collect();
        if !out.is_empty() && !none.is_empty() {
            out.push((NONE.to_string(), none));
        }
        out
    };
    let correspondents = single(&corr, auto_corr);
    let types = single(&types, auto_types);
    let tags = tag_docs.into_iter().filter(|(_, d)| d.len() >= MIN_DOCS && d.len() < total).collect();
    Model { vocab, docs, correspondents, types, tags, fingerprint, built: Instant::now(), took: Duration::ZERO }
}

/// Log-Wahrscheinlichkeit einer Klasse (unnormiert): `docs` von `all` Dokumenten, `words` Wörter
/// insgesamt, `counts` = wie oft jedes gesuchte Wort in ihren Dokumenten vorkommt.
fn score(docs: usize, all: usize, words: usize, counts: &[u32], vocab: usize) -> f64 {
    let base = words as f64 + 0.5 * vocab as f64;
    (docs as f64 / all as f64).ln() + counts.iter().map(|c| ((f64::from(*c) + 0.5) / base).ln()).sum::<f64>()
}

#[derive(Default, Debug)]
pub struct Prediction {
    pub correspondent: Option<String>,
    pub doc_type: Option<String>,
    pub tags: Vec<String>,
}

impl Model {
    /// Ungefährer Speicherbedarf in Byte
    fn weight(&self) -> usize {
        let lists = |v: &[(String, Vec<u32>)]| v.iter().map(|(_, d)| 100 + d.len() * 4).sum::<usize>();
        self.vocab.capacity() * 64 + self.docs.iter().map(|d| 24 + d.capacity() * 4).sum::<usize>() + lists(&self.correspondents) + lists(&self.types) + lists(&self.tags)
    }

    fn predict(&self, text: &str) -> Prediction {
        let feats: Vec<u32> = features(text).iter().filter_map(|w| self.vocab.get(w).copied()).collect();
        // Zu wenig bekannte Wörter (kaum lesbarer Scan, leere Seite): nicht raten – sonst
        // gewinnt einfach der häufigste Absender
        if feats.len() < MIN_FEATURES {
            return Prediction::default();
        }
        let v = self.vocab.len().max(1);
        // Je Dokument: welche der gesuchten Wörter kommen vor?
        let mut slot = vec![u32::MAX; v];
        for (i, f) in feats.iter().enumerate() {
            slot[*f as usize] = i as u32;
        }
        let hits: Vec<Vec<u32>> = self.docs.iter().map(|d| d.iter().map(|w| slot[*w as usize]).filter(|i| *i != u32::MAX).collect()).collect();
        // (Wörter insgesamt, Anzahl je gesuchtem Wort) für eine Liste von Dokumenten
        let count = |list: &[u32]| {
            let (mut words, mut counts) = (0, vec![0u32; feats.len()]);
            for d in list {
                words += self.docs[*d as usize].len();
                for i in &hits[*d as usize] {
                    counts[*i as usize] += 1;
                }
            }
            (words, counts)
        };
        // Wahrscheinlichste Klasse mit Wahrscheinlichkeit (Softmax)
        let pick = |classes: &[(String, Vec<u32>)]| {
            let all = classes.iter().map(|(_, d)| d.len()).sum();
            let scores: Vec<(&String, f64)> = classes
                .iter()
                .map(|(name, d)| {
                    let (words, counts) = count(d);
                    (name, score(d.len(), all, words, &counts, v))
                })
                .collect();
            let max = scores.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
            let sum: f64 = scores.iter().map(|s| (s.1 - max).exp()).sum();
            let (name, s) = scores.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
            (name != NONE && (s - max).exp() / sum >= MIN_PROB).then(|| name.clone())
        };
        // Tags: „hat ihn“ gegen „hat ihn nicht“ – der Rest ist alles minus die Dokumente des Tags
        let everything: Vec<u32> = (0..self.docs.len() as u32).collect();
        let (all_words, all_counts) = if self.tags.is_empty() { (0, Vec::new()) } else { count(&everything) };
        let has_tag = |list: &[u32]| {
            let (words, counts) = count(list);
            let rest: Vec<u32> = all_counts.iter().zip(&counts).map(|(a, c)| a - c).collect();
            let yes = score(list.len(), self.docs.len(), words, &counts, v);
            let no = score(self.docs.len() - list.len(), self.docs.len(), all_words - words, &rest, v);
            1.0 / (1.0 + (no - yes).exp()) >= MIN_PROB
        };
        Prediction {
            correspondent: pick(&self.correspondents),
            doc_type: pick(&self.types),
            tags: self.tags.iter().filter(|(_, d)| has_tag(d)).map(|(t, _)| t.clone()).collect(),
        }
    }
}

/// So viel Speicher darf das Gelernte aller Bereiche zusammen belegen (Byte)
const CACHE_BYTES: usize = 64 << 20;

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

/// Merkt sich das Gelernte; wird es zu viel, fliegt das am längsten nicht neu Gelernte raus.
fn remember(space: &str, model: Arc<Model>) {
    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(space.to_string(), model);
    let mut sum: usize = cache.values().map(|m| m.weight()).sum();
    while sum > CACHE_BYTES && cache.len() > 1 {
        let Some(oldest) = cache.iter().filter(|(k, _)| *k != space).min_by_key(|(_, m)| m.built).map(|(k, _)| k.clone()) else { break };
        if let Some(m) = cache.remove(&oldest) {
            sum -= m.weight();
        }
    }
}

/// Lernt (falls nötig) und sagt Zuordnungen für einen Text voraus.
async fn predict(db: &SqlitePool, space: &str, text: &str) -> anyhow::Result<Prediction> {
    // Gelernt wird aus Dokumenten, die nicht mehr im Posteingang liegen (also geprüft sind).
    const TRAIN_WHERE: &str = "d.space_id = ? AND d.status = 'done' AND d.matched = 1
        AND NOT EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.is_inbox = 1)";
    let fingerprint: (i64, String) = sqlx::query_as(&format!("SELECT COUNT(*), COALESCE(MAX(d.updated_at), '') FROM documents d WHERE {TRAIN_WHERE}")).bind(space).fetch_one(db).await?;
    let current = cache().lock().unwrap_or_else(|e| e.into_inner()).get(space).cloned();
    let fresh = |m: &Arc<Model>| m.fingerprint == fingerprint || m.built.elapsed() < RETRAIN_AFTER.max(m.took * 10);
    let model = match current {
        Some(m) if fresh(&m) => m,
        _ => {
            // Immer nur ein Bereich lernt: Dabei liegen die Texte aller Dokumente im Speicher
            static LEARN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
            let permit = LEARN.acquire().await?;
            // Inzwischen von einem anderen Dokument desselben Bereichs gelernt?
            let current = cache().lock().unwrap_or_else(|e| e.into_inner()).get(space).cloned();
            if let Some(m) = current.filter(|m| fresh(m)) {
                drop(permit);
                return classify(m, text).await;
            }
            let ids = |table: &'static str| async move {
                sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {table} WHERE space_id = ? AND match_algo = 'auto'")).bind(space).fetch_all(db).await.map(|v| v.into_iter().collect::<HashSet<_>>())
            };
            let auto_corr = ids("correspondents").await?;
            let auto_types = ids("doc_types").await?;
            let auto_tags: HashSet<String> =
                sqlx::query_scalar::<_, String>("SELECT id FROM tags WHERE space_id = ? AND match_algo = 'auto' AND is_inbox = 0").bind(space).fetch_all(db).await?.into_iter().collect();
            let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
                "SELECT substr(d.title || ' ' || d.content, 1, {TRAIN_CHARS}), d.correspondent_id, d.doc_type_id,
                        (SELECT group_concat(tag_id) FROM (SELECT x.tag_id FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.match_algo = 'auto' LIMIT {MAX_DOC_TAGS}))
                 FROM documents d WHERE {TRAIN_WHERE} ORDER BY d.added_at DESC LIMIT 5000"
            ))
            .bind(space)
            .fetch_all(db)
            .await?;
            let started = Instant::now();
            let mut m = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                build(rows, &auto_corr, &auto_types, &auto_tags, fingerprint)
            })
            .await?;
            m.took = started.elapsed();
            let m = Arc::new(m);
            remember(space, m.clone());
            m
        }
    };
    classify(model, text).await
}

async fn classify(model: Arc<Model>, text: &str) -> anyhow::Result<Prediction> {
    let text = text.chars().take(TRAIN_CHARS as usize).collect::<String>();
    Ok(tokio::task::spawn_blocking(move || model.predict(&text)).await?)
}

pub fn forget(space: &str) {
    cache().lock().unwrap_or_else(|e| e.into_inner()).remove(space);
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
        // Zeitlimit für alle Regeln zusammen: ein laufender Hintergrund-Thread lässt sich von
        // außen nicht abbrechen
        let start = Instant::now();
        let mut late = false;
        let mut matches = |r: &Rule| {
            late = late || start.elapsed() > RULES_BUDGET;
            !late && matches(r, &text, &norm)
        };
        let mut first = |rules: &[Rule]| rules.iter().filter(|r| matches(r)).max_by_key(|r| r.text.chars().count()).map(|r| r.id.clone());
        let out = Assignment {
            correspondent: first(&corr_rules),
            doc_type: first(&type_rules),
            storage_path: first(&path_rules),
            tags: tag_rules.iter().filter(|r| matches(r)).map(|r| r.id.clone()).collect(),
        };
        if late {
            tracing::warn!("Zuordnungsregeln brauchen zu lange – die übrigen wurden für dieses Dokument übersprungen");
        }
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
        out.correspondent = tokio::task::spawn_blocking(move || {
            let chars: Vec<char> = text.chars().collect();
            let head: String = chars.iter().take(1500).collect();
            let tail: String = chars.iter().skip(chars.len().saturating_sub(800).max(1500)).collect();
            let edges = flat(&format!("{head}\n{tail}"));
            corr_rules
                .iter()
                .filter(|r| r.algo == "auto" && r.name.chars().count() >= 3)
                .filter(|r| has_words(&edges, &flat(&r.name)))
                .max_by_key(|r| r.name.chars().count())
                .map(|r| r.id.clone())
        })
        .await?;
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
        // Große Ausdrücke laufen abschnittsweise – mit demselben Ergebnis
        let long = format!("{} Rechnung  Nummer 4711 {}", "äb 1 ".repeat(3000), "xy ".repeat(5000));
        assert!(m("regex", r"Rechnung\s+\w{3,20}\s+\d+", &long));
        assert!(!m("regex", r"Rechnung\s+\w{3,20}\s+\d+$", &long));
        assert!(m("regex", r"\w{3,20} 4711 (xy ){5}", &long));
        assert!(!m("regex", r"^\w{3,20} 4711", &long));
        assert!(m("regex", r"\w{0,20}xy $", &long));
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

    #[test]
    fn teurer_suchausdruck_hoert_auf() {
        let start = Instant::now();
        assert!(!m("regex", "a{0,4000}[x-z]", &"a".repeat(200_000)));
        assert!(start.elapsed() < Duration::from_secs(60), "{:?}", start.elapsed());
    }

    #[test]
    fn namen_als_ganze_woerter() {
        let t = flat("Deutsche\n Telekom AG, Bonn (Müller_1)");
        assert!(has_words(&t, &flat("Deutsche Telekom")));
        assert!(has_words(&t, &flat("telekom ag")));
        assert!(!has_words(&t, "tele"));
        assert!(!has_words(&t, "müller"));
        assert!(!has_words(&t, ""));
    }

    /// Viele Tags auf vielen Dokumenten dürfen nicht je Tag eine eigene Worttabelle kosten
    #[test]
    fn viele_tags_bleiben_klein() {
        let word = |i: usize| -> String { format!("wort{}", i.to_string().bytes().map(|b| (b'a' + b - b'0') as char).collect::<String>()) };
        let text = |d: usize| (0..300).map(|i| word(i + d % 7)).collect::<Vec<_>>().join(" ");
        let tags: Vec<String> = (0..150).map(|i| format!("t{i}")).collect();
        let rows = (0..200).map(|d| (text(d), None, None, (d % 2 == 0).then(|| tags.join(",")))).collect();
        let none = HashSet::new();
        let model = build(rows, &none, &none, &tags.iter().cloned().collect(), (0, String::new()));
        assert_eq!(model.tags.len(), 150);
        assert!(model.weight() < 2 << 20, "{}", model.weight());
        model.predict(&text(1));
    }
}
