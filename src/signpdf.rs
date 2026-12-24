//! Unterschriebenes PDF erzeugen: Vertrag + Unterschriftenblatt + Ablaufprotokoll, danach mit dem
//! Siegel dieser Installation versehen (PKCS#7, wie es Adobe Reader & Co. prüfen). Jede spätere
//! Änderung an der Datei macht das Siegel ungültig.
//!
//! Damit niemand Inhalte verstecken kann, die erst nach der Unterschrift sichtbar werden, wird das
//! PDF beim Anlegen neu aufgebaut ([`normalize`]): nur Seiten mit ihrem Inhalt, keine Skripte,
//! Formulare, Anmerkungen, Ebenen oder ins Leere zeigenden Verweise. Genau diese Fassung sieht der
//! Empfänger, und genau sie wird versiegelt. PDFs werden nur im Hilfsprozess mit Speichergrenze
//! zerlegt ([`job`], process::pdf_helper).
//!
//! Rechtlich ist das eine einfache elektronische Signatur (Art. 3 Nr. 10 eIDAS-VO) mit
//! Nachweisen – KEINE qualifizierte. Das Zertifikat stellt sich die Installation selbst aus.

use crate::{
    pdf::{escape, wrap},
    state::AppState,
};
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use openssl::{
    asn1::Asn1Time,
    bn::{BigNum, MsbOption},
    hash::MessageDigest,
    pkcs7::{Pkcs7, Pkcs7Flags},
    pkey::{PKey, Private},
    rsa::Rsa,
    stack::Stack,
    x509::{extension::BasicConstraints, extension::KeyUsage, X509NameBuilder, X509},
};

/// Zeichenfläche der Unterschrift (so liefert sie der Browser)
pub const SIGN_W: i32 = 1000;
pub const SIGN_H: i32 = 400;
pub type Strokes = Vec<Vec<(i32, i32)>>;

const MAX_PAGES: usize = 200;
/// Platz für die Signatur (Bytes)
const SIG_BYTES: usize = 8192;
pub const MARKER_BYTES: usize = SIG_BYTES;
const PLACEHOLDER: &str = "1111111111 1111111111 1111111111";

#[derive(Serialize, Deserialize)]
pub struct SignerInfo {
    pub name: String,
    pub signed_name: String,
    pub email: String,
    pub verified: String,
    pub signed_at: String,
    pub ip: String,
    pub strokes: Strokes,
}

#[derive(Serialize, Deserialize)]
pub struct Proof {
    pub request_id: String,
    pub title: String,
    pub sender: String,
    pub sha256: String,
    pub pages: i64,
    pub signers: Vec<SignerInfo>,
    /// fertige Zeilen des Ablaufprotokolls
    pub events: Vec<String>,
    /// alle Angaben maschinenlesbar (exakte Schreibweise der Namen usw.)
    pub json: String,
}

pub struct Seal {
    key: PKey<Private>,
    cert: X509,
}

fn as_ref_id(o: &Object) -> Option<ObjectId> {
    o.as_reference().ok()
}

const UNREADABLE: &str = "Das PDF lässt sich nicht lesen – es ist beschädigt oder ungewöhnlich aufgebaut. Tipp: neu als PDF speichern oder drucken („Als PDF speichern“).";

/// Seiten in ein neues, sauberes PDF übertragen – mit neuen Objektnummern.
struct Copier<'a> {
    old: &'a Document,
    new: Document,
    ids: HashMap<ObjectId, ObjectId>,
    queue: VecDeque<ObjectId>,
    /// Neue Nummern der Ressourcen-Verzeichnisse
    resources: HashSet<ObjectId>,
    /// Leere Einträge für alles, was sich im Inhalt auf eine Ebene beruft (`None` = nichts dergleichen)
    marks: Option<ObjectId>,
}

impl Copier<'_> {
    fn copy(&mut self, o: &Object, depth: usize) -> Result<Object, &'static str> {
        if depth > 60 || self.ids.len() > 300_000 {
            return Err(UNREADABLE);
        }
        Ok(match o {
            // Verweis ins Leere: Sonst würde dort später ein neues Objekt „einziehen“
            Object::Reference(r) if !self.old.objects.contains_key(r) => Object::Null,
            Object::Reference(r) => {
                let id = match self.ids.get(r) {
                    Some(id) => *id,
                    None => {
                        let id = self.new.new_object_id();
                        self.ids.insert(*r, id);
                        self.queue.push_back(*r);
                        id
                    }
                };
                Object::Reference(id)
            }
            Object::Array(a) => Object::Array(a.iter().map(|x| self.copy(x, depth + 1)).collect::<Result<_, _>>()?),
            Object::Dictionary(d) => Object::Dictionary(self.dict(d, depth, &[])?),
            Object::Stream(s) => {
                // Inhalt aus einer fremden Datei oder PostScript: sähe je nach Programm anders aus
                // (PostScript auch über einen Verweis oder in der zweiten Schreibweise mit Subtype2/PS)
                let ps = s.dict.get(b"Subtype").ok().and_then(|o| deref(self.old, o)).and_then(|o| o.as_name().ok()).is_some_and(|n| n == b"PS");
                if ps || [&b"F"[..], b"Subtype2", b"PS"].iter().any(|k| s.dict.has(k)) {
                    return Err("Das PDF verweist auf fremde Dateien oder enthält PostScript. Drucke es als neues PDF („Als PDF speichern“) und lade das hoch.");
                }
                // Ebenen, Druck-Ersatzbilder, Verweise auf andere PDFs, Metadaten: nicht übernehmen
                let d = self.dict(&s.dict, depth, &[b"OC", b"Alternates", b"OPI", b"Ref", b"Metadata", b"PieceInfo", b"StructParent", b"StructParents", b"Length"])?;
                Object::Stream(Stream::new(d, s.content.clone()))
            }
            other => other.clone(),
        })
    }

    fn dict(&mut self, d: &Dictionary, depth: usize, skip: &[&[u8]]) -> Result<Dictionary, &'static str> {
        let mut out = Dictionary::new();
        for (k, v) in d.iter() {
            if !skip.contains(&k.as_slice()) {
                let v = if k == b"Resources" { self.resources(v, depth + 1)? } else { self.copy(v, depth + 1)? };
                out.set(k.clone(), v);
            }
        }
        Ok(out)
    }

    /// Ressourcen ohne „Properties“: Darüber hängen Inhalte an Ebenen, und manche Programme blenden sie
    /// auch ohne Ebenenliste im Katalog aus. Stattdessen gibt es leere Einträge ([`marks`]) – so ist
    /// alles überall sichtbar, und die Anzeige stolpert nicht über einen fehlenden Eintrag.
    fn resources(&mut self, o: &Object, depth: usize) -> Result<Object, &'static str> {
        Ok(match o {
            Object::Dictionary(d) => {
                let mut d = self.dict(d, depth, &[b"Properties"])?;
                if let Some(id) = self.marks {
                    d.set("Properties", id);
                }
                Object::Dictionary(d)
            }
            _ => {
                let new = self.copy(o, depth)?;
                if let Object::Reference(id) = new {
                    self.resources.insert(id);
                }
                new
            }
        })
    }
}

/// Namen, unter denen der Inhalt Ebenen anspricht (`/OC /MC0 BDC`), aus allen Strömen. Zu viele
/// Treffer schaden nicht: Es entstehen nur leere Einträge.
fn marks(doc: &Document) -> BTreeSet<Vec<u8>> {
    let gap = |b: &u8| matches!(b, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ');
    let mut out = BTreeSet::new();
    for s in doc.objects.values().filter_map(|o| o.as_stream().ok()) {
        if s.dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Image") {
            continue;
        }
        let plain = s.decompressed_content();
        let mut rest = plain.as_deref().unwrap_or(&s.content);
        while let Some(i) = find(rest, b"/OC") {
            rest = &rest[i + 3..];
            let next = &rest[rest.iter().take_while(|b| gap(b)).count()..];
            let Some(name) = next.strip_prefix(b"/") else { continue };
            let raw = &name[..name.iter().take_while(|b| !gap(b) && !b"/<>[](){}%".contains(b)).count()];
            // „#20“ steht für ein Zeichen
            let (mut n, mut i) = (Vec::new(), 0);
            while i < raw.len() {
                let hex = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'#').and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                n.push(hex.unwrap_or(raw[i]));
                i += if hex.is_some() { 3 } else { 1 };
            }
            if n.len() <= 127 && out.len() < 10_000 {
                out.insert(n);
            }
        }
    }
    out
}

fn deref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    doc.dereference(o).ok().map(|(_, o)| o)
}

/// Eigenschaft einer Seite, auch wenn sie vom Seitenbaum geerbt ist
fn inherited<'a>(doc: &'a Document, page: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let mut node = page;
    for _ in 0..64 {
        if let Ok(v) = node.get(key) {
            return Some(v);
        }
        node = deref(doc, node.get(b"Parent").ok()?)?.as_dict().ok()?;
    }
    None
}

/// PDF prüfen und neu aufbauen. Liefert (Seitenzahl, neues PDF) oder einen Grund in einfachen Worten.
pub fn normalize(data: &[u8]) -> Result<(usize, Vec<u8>), &'static str> {
    let doc = Document::load_mem(data).map_err(|_| UNREADABLE)?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err("Das PDF ist passwortgeschützt. Speichere es ohne Passwort und lade es neu hoch.");
    }
    if doc.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has(b"ByteRange"))) {
        return Err("Das PDF ist schon digital signiert. Nimm bitte die Fassung ohne Signatur.");
    }
    let catalog = doc.catalog().map_err(|_| UNREADABLE)?;
    let filled = |o: Option<&Object>, key: &[u8]| {
        o.and_then(|o| deref(&doc, o)).and_then(|o| o.as_dict().ok()).and_then(|d| d.get(key).ok()).and_then(|x| deref(&doc, x)).and_then(|x| x.as_array().ok()).is_some_and(|a| !a.is_empty())
    };
    if filled(catalog.get(b"AcroForm").ok(), b"Fields") {
        return Err("Das PDF enthält Formularfelder. Drucke es ausgefüllt als neues PDF („Als PDF speichern“) und lade das hoch.");
    }
    if filled(catalog.get(b"OCProperties").ok(), b"OCGs") {
        return Err("Das PDF enthält Ebenen, die sich ein- und ausblenden lassen. Drucke es als neues PDF („Als PDF speichern“) und lade das hoch.");
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err("Das PDF muss 1 bis 200 Seiten haben");
    }
    let mut c = Copier { old: &doc, new: Document::with_version("1.7"), ids: HashMap::new(), queue: VecDeque::new(), resources: HashSet::new(), marks: None };
    let root = c.new.new_object_id();
    let mut empty = Dictionary::new();
    marks(&doc).into_iter().for_each(|n| empty.set(n, Dictionary::new()));
    if !empty.is_empty() {
        c.marks = Some(c.new.add_object(empty));
    }
    let mut kids = Vec::new();
    for id in &pages {
        let page = doc.get_dictionary(*id).map_err(|_| UNREADABLE)?;
        if let Some(list) = page.get(b"Annots").ok().and_then(|a| deref(&doc, a)).and_then(|a| a.as_array().ok()) {
            // Links sind unsichtbar und entfallen; alles andere (Stempel, Notizen …) könnte nur beim
            // Drucken oder nur am Bildschirm erscheinen
            let link = |a: &Object| deref(&doc, a).and_then(|a| a.as_dict().ok()).is_none_or(|d| d.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Link"));
            if !list.iter().all(link) {
                return Err("Das PDF enthält Anmerkungen, Stempel oder Formularfelder. Drucke es als neues PDF („Als PDF speichern“) und lade das hoch.");
            }
        }
        let mut new = dictionary! { "Type" => "Page", "Parent" => root };
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(v) = inherited(&doc, page, key.as_bytes()) {
                new.set(key, if key == "Resources" { c.resources(v, 0)? } else { c.copy(v, 0)? });
            }
        }
        for key in ["Group", "UserUnit"] {
            if let Ok(v) = page.get(key.as_bytes()) {
                new.set(key, c.copy(v, 0)?);
            }
        }
        if !new.has(b"MediaBox") {
            new.set("MediaBox", vec![0.into(), 0.into(), 595.into(), 842.into()]);
        }
        // Nur wirklich vorhandene Inhaltsströme
        let contents: Vec<Object> = match page.get(b"Contents").ok() {
            Some(o @ Object::Reference(_)) => match deref(&doc, o) {
                Some(Object::Array(a)) => a.clone(),
                _ => vec![o.clone()],
            },
            Some(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut streams = Vec::new();
        for o in contents.iter().filter(|o| matches!(deref(&doc, o), Some(Object::Stream(_)))) {
            streams.push(c.copy(o, 0)?);
        }
        new.set("Contents", streams);
        kids.push(Object::Reference(c.new.add_object(new)));
    }
    while let Some(old) = c.queue.pop_front() {
        let id = c.ids[&old];
        let o = &doc.objects[&old];
        let copy = if c.resources.contains(&id) { c.resources(o, 0)? } else { c.copy(o, 0)? };
        c.new.objects.insert(id, copy);
    }
    // Erst nach dem Übertragen als Ressourcen erkannt (z. B. mehrfach verwendet): nachholen
    for id in &c.resources {
        if let Some(Object::Dictionary(d)) = c.new.objects.get_mut(id) {
            d.remove(b"Properties");
            if let Some(m) = c.marks {
                d.set("Properties", m);
            }
        }
    }
    let count = kids.len();
    c.new.objects.insert(root, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count as i64 }));
    let catalog = c.new.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    c.new.trailer.set("Root", catalog);
    let mut out = Vec::new();
    c.new.save_to(&mut out).map_err(|_| UNREADABLE)?;
    // Gegenprobe: Lässt sich das Ergebnis lesen und später auch fertigstellen?
    if !Document::load_mem(&out).is_ok_and(|d| d.get_pages().len() == count) || unsealed(&out, &Proof::dummy(), &[7; MARKER_BYTES]).is_err() {
        return Err(UNREADABLE);
    }
    Ok((count, out))
}

impl Proof {
    fn dummy() -> Self {
        Proof { request_id: "0".into(), title: String::new(), sender: String::new(), sha256: String::new(), pages: 1, signers: vec![], events: vec![], json: "{}".into() }
    }
}

#[derive(Deserialize, Serialize)]
pub struct Edit {
    pub rotate: BTreeMap<u32, i64>,
    pub delete: Vec<u32>,
}

/// Aufgaben des Hilfsprozesses. Alles, was fremde PDFs zerlegt, läuft hier – mit Speichergrenze.
pub fn job(mode: &str, input: &[u8], extra: &[u8]) -> Result<Vec<u8>, String> {
    let broken = |e: &dyn std::fmt::Display| format!("PDF: {e}");
    match mode {
        // Ergebnis: 4 Bytes Seitenzahl, dann das PDF
        "prepare" => normalize(input).map(|(n, pdf)| [&(n as u32).to_le_bytes()[..], &pdf].concat()).map_err(String::from),
        // extra: Kennung der Siegel-Lücke, dann der Nachweis als JSON
        "sheet" => {
            let (marker, json) = extra.split_at_checked(MARKER_BYTES).ok_or("Kennung fehlt")?;
            let proof: Proof = serde_json::from_slice(json).map_err(|e| broken(&e))?;
            unsealed(input, &proof, marker).map_err(|e| broken(&e))
        }
        "edit" => {
            let e: Edit = serde_json::from_slice(extra).map_err(|e| broken(&e))?;
            crate::docextra::edit_pdf(input, &e.rotate, &e.delete).map_err(|e| broken(&e))
        }
        _ => Err("Unbekannte Aufgabe".into()),
    }
}

/// Buchstaben, die die eingebaute PDF-Schrift nicht kennt, lesbar ersetzen (Łukasz → Lukasz).
/// Die exakte Schreibweise steht zusätzlich im maschinenlesbaren Nachweis.
pub(crate) fn latin(s: &str) -> String {
    const MAP: &[(&str, char)] = &[
        ("ąăāǎ", 'a'), ("ĄĂĀ", 'A'), ("ćčĉċ", 'c'), ("ĆČĈĊ", 'C'), ("ďđ", 'd'), ("ĎĐ", 'D'), ("ęěēėĕ", 'e'), ("ĘĚĒĖĔ", 'E'), ("ğĝġģ", 'g'), ("ĞĜĠĢ", 'G'),
        ("ıīįĭ", 'i'), ("İĪĮĬ", 'I'), ("łľĺļ", 'l'), ("ŁĽĹĻ", 'L'), ("ńňņ", 'n'), ("ŃŇŅ", 'N'), ("őōŏ", 'o'), ("ŐŌŎ", 'O'), ("řŕŗ", 'r'), ("ŘŔŖ", 'R'),
        ("śšşșŝ", 's'), ("ŚŠŞȘŜ", 'S'), ("ťţț", 't'), ("ŤŢȚ", 'T'), ("űůūųŭ", 'u'), ("ŰŮŪŲŬ", 'U'), ("źžż", 'z'), ("ŹŽŻ", 'Z'), ("ķ", 'k'), ("Ķ", 'K'), ("ŷ", 'y'), ("ŶŸ", 'Y'),
    ];
    s.chars().map(|c| MAP.iter().find(|(from, _)| from.contains(c)).map_or(c, |(_, to)| *to)).collect()
}

/// Zeichnet Seiten: Text, Linien, Unterschriften
struct Sheet {
    pages: Vec<Vec<u8>>,
    y: f32,
}

const LEFT: f32 = 57.0;
const WIDTH: f32 = 481.0;

impl Sheet {
    fn new() -> Self {
        Self { pages: vec![Vec::new()], y: 790.0 }
    }
    fn room(&mut self, need: f32) {
        if self.y - need < 50.0 {
            self.pages.push(Vec::new());
            self.y = 790.0;
        }
    }
    fn put(&mut self, bytes: &[u8]) {
        self.pages.last_mut().expect("eine Seite").extend_from_slice(bytes);
    }
    fn text(&mut self, font: &str, size: f32, text: &str) {
        self.block(font, size, text, 0.0);
    }
    /// Absatz; Folgezeilen um `indent` eingerückt. So sieht nichts, was aus Eingaben stammt (Namen,
    /// Gerätekennung …), wie eine eigene Protokollzeile aus.
    fn block(&mut self, font: &str, size: f32, text: &str, indent: f32) {
        // Zeilenumbrüche und Steuerzeichen aus Eingaben entfernen
        let flat: String = latin(text).chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect();
        // Überlange „Wörter“ (Prüfsummen, Gerätekennungen) teilen, normale Wörter bleiben ganz
        let flat = flat.split_whitespace().map(|w| w.chars().collect::<Vec<_>>().chunks(66).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ");
        for (i, line) in wrap(&flat, size * if font == "F2" { 1.07 } else { 1.0 }, WIDTH - indent).into_iter().enumerate() {
            self.room(size * 1.4);
            self.y -= size * 1.4;
            let (x, y) = (LEFT + if i > 0 { indent } else { 0.0 }, self.y);
            self.put(format!("BT /{font} {size} Tf {x:.1} {y:.1} Td (").as_bytes());
            self.put(&escape(&line));
            self.put(b") Tj ET\n");
        }
    }
    fn gap(&mut self, h: f32) {
        self.y -= h;
    }
    fn line(&mut self) {
        let y = self.y - 4.0;
        self.put(format!("0.8 G 0.7 w {LEFT} {y:.1} m {:.1} {y:.1} l S 0 G\n", LEFT + WIDTH).as_bytes());
        self.y -= 8.0;
    }
    fn signature(&mut self, strokes: &Strokes) {
        const W: f32 = 200.0;
        let h = W * SIGN_H as f32 / SIGN_W as f32;
        self.room(h + 60.0);
        let (top, k) = (self.y - 4.0, W / SIGN_W as f32);
        self.put(b"0.05 0.1 0.35 RG 1.4 w 1 J 1 j\n");
        for s in strokes {
            for (i, (x, y)) in s.iter().enumerate() {
                self.put(format!("{:.2} {:.2} {}\n", LEFT + *x as f32 * k, top - *y as f32 * k, if i == 0 { "m" } else { "l" }).as_bytes());
            }
            // Einzelner Punkt (i-Punkt): kurzer Strich, damit er sichtbar ist
            if s.len() == 1 {
                self.put(format!("{:.2} {:.2} l\n", LEFT + s[0].0 as f32 * k + 0.3, top - s[0].1 as f32 * k).as_bytes());
            }
            self.put(b"S\n");
        }
        self.put(b"0 G 0 J 0 j\n");
        self.y -= h + 6.0;
    }
}

fn sheet(p: &Proof) -> Vec<Vec<u8>> {
    let mut s = Sheet::new();
    s.text("F2", 17.0, "Unterschriftenblatt");
    s.gap(4.0);
    s.text("F1", 10.0, &format!("Dieses Blatt gehört zum vorstehenden Dokument „{}“ ({} Seiten), gesendet von {}.", p.title, p.pages, p.sender));
    s.gap(4.0);
    s.text("F1", 8.0, &format!("Fingerabdruck des unterschriebenen Dokuments (SHA-256): {}", p.sha256));
    s.text("F1", 8.0, &format!("Vorgang: {}", p.request_id));
    for x in &p.signers {
        s.gap(12.0);
        s.room(190.0);
        s.signature(&x.strokes);
        s.line();
        s.text("F2", 11.0, &x.signed_name);
        if x.name != x.signed_name {
            s.text("F1", 9.0, &format!("Eingeladen als: {}", x.name));
        }
        s.text("F1", 9.0, &format!("Unterschrieben am {}", x.signed_at));
        s.text("F1", 9.0, &format!("Bestätigt durch: {}", x.verified));
        if !x.email.is_empty() {
            s.text("F1", 9.0, &format!("E-Mail: {}", x.email));
        }
        s.text("F1", 9.0, &format!("IP-Adresse: {}", x.ip));
    }
    s.gap(16.0);
    s.room(80.0);
    s.text("F2", 11.0, "Ablaufprotokoll");
    s.line();
    for (i, e) in p.events.iter().enumerate() {
        s.block("F1", 8.0, &format!("{}. {e}", i + 1), 18.0);
    }
    s.gap(12.0);
    s.room(60.0);
    s.text("F1", 8.0, "Elektronisch unterschrieben mit NexoraVault (einfache elektronische Signatur nach Art. 3 Nr. 10 der Verordnung (EU) Nr. 910/2014). Die Datei ist digital versiegelt: Jede nachträgliche Änderung macht das Siegel ungültig. Ein PDF-Programm kann den Aussteller des Siegels als unbekannt anzeigen, weil die ausstellende Installation ihr Zertifikat selbst erzeugt.");
    s.pages
}

fn array_of(doc: &Document, d: &Dictionary, key: &[u8]) -> Vec<Object> {
    match d.get(key) {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok()).cloned().unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Vertrag und Unterschriftenblatt verbinden, mit einer Lücke für das Siegel. Die Lücke ist mit
/// `marker` (Zufall) gefüllt – so kann kein Inhalt des Vertrags mit ihr verwechselt werden.
fn unsealed(original: &[u8], proof: &Proof, marker: &[u8]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(original)?;
    let font = |name: &str| dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name, "Encoding" => "WinAnsiEncoding" };
    let f1 = doc.add_object(font("Helvetica"));
    let f2 = doc.add_object(font("Helvetica-Bold"));
    let catalog_id = doc.trailer.get(b"Root").ok().and_then(as_ref_id).context("PDF ohne Katalog")?;
    let pages_id = doc.get_dictionary(catalog_id)?.get(b"Pages").ok().and_then(as_ref_id).context("PDF ohne Seitenbaum")?;

    let mut new_pages = Vec::new();
    for content in sheet(proof) {
        let c = doc.add_object(Stream::new(dictionary! {}, content));
        new_pages.push(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()], "CropBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Rotate" => 0, "Contents" => c, "Resources" => dictionary! { "Font" => dictionary! { "F1" => f1, "F2" => f2 } },
        }));
    }

    // Siegel als (unsichtbares) Signaturfeld auf der ersten Nachweis-Seite
    let sig = doc.add_object(dictionary! {
        "Type" => "Sig", "Filter" => "Adobe.PPKLite", "SubFilter" => "adbe.pkcs7.detached",
        "ByteRange" => vec![0.into(), Object::Integer(1111111111), Object::Integer(1111111111), Object::Integer(1111111111)],
        "Contents" => Object::String(marker.to_vec(), StringFormat::Hexadecimal),
        // Zertifizierung „keine Änderungen erlaubt“ (DocMDP, Stufe 1)
        "Reference" => vec![Object::Dictionary(dictionary! { "Type" => "SigRef", "TransformMethod" => "DocMDP", "TransformParams" => dictionary! { "Type" => "TransformParams", "P" => 1, "V" => "1.2" } })],
        "M" => Object::string_literal(chrono::Utc::now().format("D:%Y%m%d%H%M%SZ").to_string()),
        "Reason" => Object::string_literal("Schutz vor nachtraeglicher Aenderung"),
        "Name" => Object::string_literal("NexoraVault"),
    });
    let field = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => Object::string_literal(format!("NexoraVault-{}", proof.request_id)), "V" => sig, "F" => 132,
        "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()], "P" => new_pages[0],
    });
    doc.get_dictionary_mut(new_pages[0])?.set("Annots", vec![Object::Reference(field)]);

    let tree = doc.get_dictionary(pages_id)?.clone();
    let mut kids = array_of(&doc, &tree, b"Kids");
    ensure!(!kids.is_empty(), "PDF ohne Seiten");
    let count = doc.get_pages().len() + new_pages.len();
    kids.extend(new_pages.iter().map(|p| Object::Reference(*p)));
    let tree = doc.get_dictionary_mut(pages_id)?;
    tree.set("Kids", kids);
    tree.set("Count", count as i64);

    // Maschinenlesbarer Nachweis, mitversiegelt
    // „/“ als „\u002f“ (gleichwertiges JSON): So sieht nichts aus Eingaben wie ein PDF-Schlüsselwort aus,
    // auch nicht für Prüfprogramme, die nur nach „/ByteRange“ suchen
    let json = doc.add_object(Stream::new(dictionary! { "Type" => "NexoraVaultProof" }, proof.json.replace('/', "\\u002f").into_bytes()));
    let catalog = doc.get_dictionary(catalog_id)?.clone();
    let mut form = match catalog.get(b"AcroForm") {
        Ok(Object::Dictionary(d)) => d.clone(),
        Ok(Object::Reference(r)) => doc.get_dictionary(*r)?.clone(),
        _ => Dictionary::new(),
    };
    let mut fields = array_of(&doc, &form, b"Fields");
    fields.push(Object::Reference(field));
    form.set("Fields", fields);
    form.set("SigFlags", 3);
    let catalog = doc.get_dictionary_mut(catalog_id)?;
    catalog.set("AcroForm", form);
    catalog.set("Perms", dictionary! { "DocMDP" => sig });
    catalog.set("NexoraVaultProof", json);

    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// ByteRange eintragen, alles außer der Lücke signieren, Siegel in die Lücke schreiben, nachprüfen.
pub fn seal_bytes(mut pdf: Vec<u8>, marker: &[u8], seal: &Seal) -> Result<Vec<u8>> {
    ensure!(marker.len() == SIG_BYTES, "Kennung hat die falsche Länge");
    let gap = |h: String| find(&pdf, format!("<{h}>").as_bytes());
    let start = gap(hex::encode(marker)).or_else(|| gap(hex::encode_upper(marker))).ok_or_else(|| anyhow!("Platz für das Siegel fehlt"))?;
    let end = start + SIG_BYTES * 2 + 2;
    // ByteRange steht im selben Objekt direkt vor der Lücke
    let from = start.saturating_sub(300);
    let at = from + find(&pdf[from..start], PLACEHOLDER.as_bytes()).ok_or_else(|| anyhow!("ByteRange fehlt"))?;
    let range = format!("{:<w$}", format!("{start} {end} {}", pdf.len() - end), w = PLACEHOLDER.len());
    ensure!(range.len() == PLACEHOLDER.len(), "Datei zu groß");
    pdf[at..at + range.len()].copy_from_slice(range.as_bytes());
    let signed = [&pdf[..start], &pdf[end..]].concat();
    let p7 = Pkcs7::sign(&seal.cert, &seal.key, Stack::new()?.as_ref(), &signed, Pkcs7Flags::DETACHED | Pkcs7Flags::BINARY)?;
    let der = hex::encode(p7.to_der()?);
    ensure!(der.len() <= SIG_BYTES * 2, "Siegel zu groß");
    pdf[start + 1..end - 1].fill(b'0');
    pdf[start + 1..start + 1 + der.len()].copy_from_slice(der.as_bytes());
    ensure!(check(&pdf, start, end, seal).unwrap_or(false), "Siegel ungültig");
    Ok(pdf)
}

fn create_seal(name: &str) -> Result<Seal> {
    let key = PKey::from_rsa(Rsa::generate(3072)?)?;
    let mut n = X509NameBuilder::new()?;
    n.append_entry_by_text("O", "NexoraVault")?;
    n.append_entry_by_text("CN", &format!("NexoraVault Siegel {name}").chars().take(64).collect::<String>())?;
    let n = n.build();
    let mut serial = BigNum::new()?;
    serial.rand(127, MsbOption::MAYBE_ZERO, false)?;
    let mut b = X509::builder()?;
    b.set_version(2)?;
    b.set_serial_number(serial.to_asn1_integer()?.as_ref())?;
    b.set_subject_name(&n)?;
    b.set_issuer_name(&n)?;
    b.set_pubkey(&key)?;
    b.set_not_before(Asn1Time::from_unix(chrono::Utc::now().timestamp() - 86400)?.as_ref())?;
    b.set_not_after(Asn1Time::days_from_now(365 * 20)?.as_ref())?;
    b.append_extension(BasicConstraints::new().critical().build()?)?;
    b.append_extension(KeyUsage::new().critical().digital_signature().non_repudiation().build()?)?;
    b.sign(&key, MessageDigest::sha256())?;
    Ok(Seal { cert: b.build(), key })
}

/// Siegel dieser Installation laden oder beim ersten Mal erzeugen (Schlüssel verschlüsselt gespeichert).
pub async fn seal(state: &AppState) -> Result<Seal> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = LOCK.lock().await;
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'sign_seal'").fetch_optional(&state.db).await?;
    if let Some(raw) = raw {
        let pem = state.vault.decrypt_str(&raw)?;
        return Ok(Seal { key: PKey::private_key_from_pem(pem.as_bytes())?, cert: X509::from_pem(pem.as_bytes())? });
    }
    let host = state.cfg.public_url.split("://").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("").to_string();
    let s = tokio::task::spawn_blocking(move || create_seal(&host)).await??;
    let pem = [s.key.private_key_to_pem_pkcs8()?, s.cert.to_pem()?].concat();
    sqlx::query("INSERT INTO settings (key, value) VALUES ('sign_seal', ?)").bind(state.vault.encrypt_str(&String::from_utf8(pem)?)?).execute(&state.db).await?;
    Ok(s)
}

/// Siegel einer Datei prüfen: unverändert, vollständig abgedeckt und von diesem Zertifikat?
#[cfg(test)]
pub fn verify(pdf: &[u8], seal: &Seal) -> bool {
    verify_inner(pdf, seal).unwrap_or(false)
}

#[cfg(test)]
fn verify_inner(pdf: &[u8], seal: &Seal) -> Option<bool> {
    let at = pdf.windows(10).rposition(|w| w == b"/ByteRange")?;
    let open = at + find(&pdf[at..], b"[")?;
    let close = open + find(&pdf[open..], b"]")?;
    let r: Vec<usize> = std::str::from_utf8(&pdf[open + 1..close]).ok()?.split_whitespace().map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [0, gap, rest, len] = r[..] else { return None };
    if rest.checked_add(len)? != pdf.len() || rest < gap + 2 {
        return None;
    }
    check(pdf, gap, rest, seal)
}

/// Passt das Siegel in der Lücke `gap..rest` zu allem anderen in der Datei?
fn check(pdf: &[u8], gap: usize, rest: usize, seal: &Seal) -> Option<bool> {
    use openssl::x509::store::X509StoreBuilder;
    let p7 = Pkcs7::from_der(&hex::decode(pdf.get(gap + 1..rest - 1)?).ok()?).ok()?;
    let mut st = X509StoreBuilder::new().ok()?;
    st.add_cert(seal.cert.clone()).ok()?;
    let data = [&pdf[..gap], &pdf[rest..]].concat();
    let mut own = Stack::new().ok()?;
    own.push(seal.cert.clone()).ok()?;
    // NOINTERN: nur unser eigenes Zertifikat zählt, nicht eines, das in der Datei steckt
    Some(p7.verify(own.as_ref(), st.build().as_ref(), Some(&data), None, Pkcs7Flags::BINARY | Pkcs7Flags::NOVERIFY | Pkcs7Flags::NOINTERN).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof() -> Proof {
        Proof {
            request_id: "0190-test".into(),
            title: "Serververtrag (Muster)".into(),
            sender: "NexoraHost".into(),
            sha256: "ab".repeat(32),
            pages: 2,
            signers: vec![SignerInfo {
                name: "Łukasz Müller".into(),
                signed_name: "Łukasz Müller".into(),
                email: "l@example.org".into(),
                verified: "Code an die E-Mail-Adresse".into(),
                signed_at: "22.12.2026, 20:00:00 Uhr".into(),
                ip: "203.0.113.9".into(),
                strokes: vec![vec![(10, 300), (200, 40), (400, 350), (900, 100)], vec![(500, 20)]],
            }],
            events: (0..90).map(|i| format!("22.12.2026, 20:00:{:02} Uhr – Ereignis {i}", i % 60)).collect(),
            json: r#"{"name":"Łukasz"}"#.into(),
        }
    }

    fn build(original: &[u8], p: &Proof, seal: &Seal) -> Vec<u8> {
        let marker = [0xA5; MARKER_BYTES];
        let extra = [&marker[..], &serde_json::to_vec(p).unwrap()].concat();
        seal_bytes(job("sheet", original, &extra).unwrap(), &marker, seal).unwrap()
    }

    /// PDF aus rohen Objekten (Nummern ab 1, Katalog zuerst) – für präparierte Dateien
    fn raw(objs: &[&str]) -> Vec<u8> {
        let mut o = b"%PDF-1.5\n".to_vec();
        let mut off = vec![];
        for (i, b) in objs.iter().enumerate() {
            off.push(o.len());
            o.extend(format!("{} 0 obj\n{b}\nendobj\n", i + 1).bytes());
        }
        let x = o.len();
        o.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        off.iter().for_each(|f| o.extend(format!("{f:010} 00000 n \n").bytes()));
        o.extend(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).bytes());
        o
    }
    fn stream(extra: &str, d: &str) -> String {
        format!("<<{extra}/Length {}>>stream\n{d}\nendstream", d.len())
    }
    const CAT: &str = "<</Type/Catalog/Pages 2 0 R>>";
    const ONE: &str = "<</Type/Pages/Kids[3 0 R]/Count 1>>";

    /// Inhalte je Seite (alle Ströme aneinander)
    fn contents(pdf: &[u8]) -> Vec<Vec<u8>> {
        let d = Document::load_mem(pdf).unwrap();
        d.get_pages().into_values().map(|p| d.get_page_content(p).unwrap()).collect()
    }

    #[test]
    fn nothing_appears_after_signing() {
        let seal = create_seal("t").unwrap();
        // Verweis auf ein Objekt, das es erst nach dem Anfügen des Unterschriftenblatts gäbe
        for ghost in 5..60 {
            let evil = raw(&[CAT, ONE, &format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents[4 0 R {ghost} 0 R]/Resources<</XObject<</X {ghost} 0 R>>>>>>"), &stream("", "(Preis: 100 EUR) Tj")]);
            let (_, clean) = normalize(&evil).unwrap();
            let out = build(&clean, &proof(), &seal);
            assert_eq!(contents(&out)[0], contents(&clean)[0], "Objekt {ghost}");
            assert!(!contents(&out)[0].windows(7).any(|w| w == b"Vorgang"));
        }
        // Falsche Seitenzahl: Der Empfänger sieht beide Seiten
        let page = |c: &str| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents {c} 0 R>>");
        let (n, clean) = normalize(&raw(&[CAT, "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 1>>", &page("5"), &page("6"), &stream("", "(eins) Tj"), &stream("", "(zwei) Tj")])).unwrap();
        assert_eq!((n, contents(&clean).len()), (2, 2));
        // Nur beim Drucken sichtbar, Ebenen, Formularfelder: abgelehnt
        let annot = "<</Type/Annot/Subtype/Stamp/F 36/Rect[60 600 500 640]>>";
        assert!(normalize(&raw(&[CAT, ONE, "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Annots[5 0 R]>>", &stream("", "x"), annot])).is_err());
        assert!(normalize(&raw(&["<</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[5 0 R]/D<<>>>>>>", ONE, &page("4"), &stream("", "x"), "<</Type/OCG/Name(a)>>"])).is_err());
        assert!(normalize(&raw(&["<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]>>>>", ONE, &page("4"), &stream("", "x"), "<</FT/Tx/T(a)>>"])).is_err());
        // Druck-Ersatzbild wird entfernt
        let (_, clean) = normalize(&raw(&[CAT, ONE, "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</XObject<</I 5 0 R>>>>>>", &stream("", "/I Do"), &stream("/Subtype/Image/Alternates[<</Image 4 0 R/DefaultForPrinting true>>]", "x")])).unwrap();
        assert!(find(&clean, b"Alternates").is_none() && find(&clean, b"/Image").is_some());
    }

    #[test]
    fn fake_gap_does_not_confuse_the_seal() {
        let seal = create_seal("t").unwrap();
        let fake = format!("% /ByteRange[0 {PLACEHOLDER}]/Contents<{}>", "0".repeat(SIG_BYTES * 2));
        let (_, clean) = normalize(&raw(&[CAT, ONE, "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R>>", &stream("", &fake)])).unwrap();
        assert!(verify(&build(&clean, &proof(), &seal), &seal));
    }

    #[test]
    fn signer_input_does_not_block_the_seal() {
        let seal = create_seal("t").unwrap();
        let (_, clean) = normalize(&crate::pdf::text_pdf("Vertrag", "Inhalt")).unwrap();
        let mut p = proof();
        p.signers[0].signed_name = "/ByteRange Max".into();
        p.json = serde_json::json!({"signed_name": "/ByteRange [0 1 2 3] Max", "ua": "a\\/ByteRange"}).to_string();
        p.events.push("Gerät: /ByteRange [".into());
        let out = build(&clean, &p, &seal);
        assert!(verify(&out, &seal));
        // Der Nachweis bleibt gültiges JSON mit denselben Angaben
        let doc = Document::load_mem(&out).unwrap();
        let id = doc.catalog().unwrap().get(b"NexoraVaultProof").and_then(Object::as_reference).unwrap();
        let read: serde_json::Value = serde_json::from_slice(&doc.get_object(id).unwrap().as_stream().unwrap().content).unwrap();
        assert_eq!(read, serde_json::from_str::<serde_json::Value>(&p.json).unwrap());
    }

    #[test]
    fn layers_and_postscript_do_not_get_through() {
        // Ebene nur in den Ressourcen, ohne Liste im Katalog – auch in einem Formular-Objekt
        let ocg = "<</Type/OCG/Name(a)/Usage<</View<</ViewState/OFF>>>>>>";
        let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Properties<</MC0 5 0 R>>/XObject<</X 6 0 R>>>>>>";
        let form = stream("/Type/XObject/Subtype/Form/BBox[0 0 9 9]/OC 5 0 R/Resources<</Properties<</MC0 5 0 R>>>>", "x");
        let (_, clean) = normalize(&raw(&[CAT, ONE, page, &stream("", "/OC /MC0 BDC (100 EUR) Tj EMC /X Do"), ocg, &form])).unwrap();
        assert!([&b"OCG"[..], b"ViewState", b"/OC 5"].iter().all(|n| find(&clean, n).is_none()));
        assert!(find(&clean, b"100 EUR").is_some() && find(&clean, b"/Form").is_some());
        // Jede Ressource bekommt leere Einträge – auch wenn sie im Original fehlen, per Verweis kommen
        // oder erst eine andere Stelle auf sie zeigt. Eine Schrift namens „Properties“ bleibt.
        let entry = |pdf: &[u8]| {
            let d = Document::load_mem(pdf).unwrap();
            let page = d.get_dictionary(d.get_pages()[&1]).unwrap().clone();
            let res = deref(&d, page.get(b"Resources").unwrap()).unwrap().as_dict().unwrap().clone();
            let list = res.get(b"Properties").ok().map(|p| deref(&d, p).unwrap().as_dict().unwrap().clone());
            (res, list)
        };
        let use_oc = stream("", "/OC /MC#30 BDC (100 EUR) Tj EMC /OC/B BDC EMC");
        for (res, extra) in [("<<>>", "null"), ("5 0 R", "<</Properties<</MC0<</Type/OCMD/P/AllOff>>/x 1>>>>"), ("<</Font 5 0 R>>", "<</Properties<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>")] {
            let page = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources {res}/Group 5 0 R>>");
            let (_, clean) = normalize(&raw(&[CAT, ONE, &page, &use_oc, extra])).unwrap();
            let list = entry(&clean).1.unwrap();
            assert!(list.len() == 2 && [&b"MC0"[..], b"B"].iter().all(|n| list.get(n).unwrap().as_dict().unwrap().is_empty()), "{res}: {list:?}");
            assert!(find(&clean, b"AllOff").is_none());
            assert_eq!(find(&clean, b"Helvetica").is_some(), res.contains("Font"));
        }
        // Ohne Ebenen im Inhalt kommt nichts dazu
        assert!(entry(&normalize(&crate::pdf::text_pdf("Vertrag", "Inhalt")).unwrap().1).1.is_none());
        if let Some(p) = std::env::var_os("NV_TEST_LAYERS") {
            // Für die Probe mit dem echten pdf.js: einmal wie im Original, einmal ohne „Properties“
            let font = "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>";
            let text = stream("", "BT /F 24 Tf 60 700 Td /OC /MC0 BDC (Preis 100 EUR) Tj EMC ET");
            for (name, prop) in [("mit", "/Properties<</MC0 5 0 R>>"), ("ohne", "")] {
                let page = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F 6 0 R>>{prop}>>>>");
                let pdf = raw(&[CAT, ONE, &page, &text, ocg, font]);
                std::fs::write(std::path::Path::new(&p).join(format!("{name}-original.pdf")), &pdf).unwrap();
                std::fs::write(std::path::Path::new(&p).join(format!("{name}.pdf")), normalize(&pdf).unwrap().1).unwrap();
            }
        }
        // PostScript: direkt, über einen Verweis, mit maskiertem Namen, zweite Schreibweise
        let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</XObject<</X 5 0 R>>>>>>";
        for kind in ["/Subtype/PS", "/Subtype 6 0 R", "/Subtype/P#53", "/Subtype/Form/Subtype2/PS", "/Subtype/Form/PS 4 0 R"] {
            assert!(normalize(&raw(&[CAT, ONE, page, &stream("", "/X Do"), &stream(kind, "x"), "/PS"])).is_err(), "{kind}");
        }
        assert!(normalize(&raw(&[CAT, ONE, page, &stream("", "/X Do"), &stream("/Subtype 6 0 R", "x"), "/Form"])).is_ok());
    }

    #[test]
    fn protocol_lines_cannot_be_forged() {
        let mut p = proof();
        p.sender = "Eve\n22.12.2026 – Mit Code bestätigt – Bob".into();
        p.events = vec![format!("22.12.2026 – Vorgang angelegt (von Eve\r\n99. gefälscht {} 98. auch gefälscht)", "x".repeat(300))];
        let pages = sheet(&p);
        let text = String::from_utf8_lossy(&pages.concat()).to_string();
        let starts: Vec<&str> = text.lines().filter(|l| l.starts_with("BT /F1 8 Tf 57.0 ")).collect();
        assert!(starts.iter().all(|l| !l.contains("(99.") && !l.contains("(98.") && !l.contains("(22.12")), "{starts:#?}");
    }

    #[test]
    fn builds_and_seals() {
        let original = crate::pdf::text_pdf("Vertrag", &"Serververtrag Zeile\n".repeat(80));
        let (pages, original) = normalize(&original).unwrap();
        assert_eq!(pages, 2);
        let seal = create_seal("test").unwrap();
        let out = build(&original, &proof(), &seal);
        assert!(!verify(&out, &create_seal("fremd").unwrap()));
        if let Some(p) = std::env::var_os("NV_TEST_PDF") {
            std::fs::write(p, &out).unwrap();
        }
        let doc = Document::load_mem(&out).unwrap();
        assert!(doc.get_pages().len() >= 4, "{}", doc.get_pages().len());
        assert!(verify(&out, &seal));
        // Ein geändertes Byte im Vertrag → Siegel ungültig; fremdes Siegel wird nicht anerkannt
        let mut bad = out.clone();
        let i = find(&bad, b"Serververtrag Zeile").unwrap();
        bad[i] = b'X';
        assert!(!verify(&bad, &seal));
        // Angehängte Daten fallen auch auf
        let mut longer = out.clone();
        longer.extend_from_slice(b"\n% angehaengt");
        assert!(!verify(&longer, &seal));
        // Schon versiegelt → nicht noch einmal
        assert!(normalize(&out).is_err());
    }

    #[test]
    fn scripts_are_removed() {
        let mut doc = Document::load_mem(&crate::pdf::text_pdf("x", "y")).unwrap();
        let js = doc.add_object(dictionary! { "S" => "JavaScript", "JS" => Object::string_literal("app.alert(1)") });
        doc.catalog_mut().unwrap().set("OpenAction", js);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        assert!(find(&out, b"JavaScript").is_some());
        assert!(find(&normalize(&out).unwrap().1, b"JavaScript").is_none());
        assert!(normalize(b"kein PDF").is_err());
    }
}
