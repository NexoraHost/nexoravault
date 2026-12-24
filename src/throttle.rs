//! Bremse gegen das Durchprobieren von Passwörtern und Codes.
//!
//! - Bekannte Geräte (Cookie nach erfolgreicher Anmeldung) und bekannte Anschlüsse haben einen
//!   eigenen Zähler je Konto. Den kann kein Fremder verbrauchen.
//! - Alle anderen zählen je Anschluss (IPv4-Adresse, IPv6 /64, dazu weiter gefasst /56 und /48)
//!   und zusammen je Konto bzw. Teilen-Link.
//! - Steht ein Konto unter Beschuss, wird es für Unbekannte langsam statt gesperrt: Der erste
//!   Versuch wird abgewiesen, nach kurzer Wartezeit hat jeder Anschluss wenige weitere.
//!
//! Grenze: Wer dauerhaft sehr viele Anschlüsse einsetzt, erreicht auch die harte Obergrenze.
//! Dann kommen neue Geräte so lange nicht hinein – bekannte weiterhin.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

/// So viele Fehlversuche von Unbekannten je Konto/Link, dann wird es langsam
const SOFT: u32 = 20;
/// Wartezeit eines unbekannten Anschlusses, wenn es langsam geworden ist
const PATIENCE: Duration = Duration::from_secs(15);
/// Obergrenze der gemerkten Einträge je Zähler-Art (Speicher)
const MAX_TRACKED: usize = 50_000;
const DAY: u64 = 86_400;

/// (höchstens so viele Fehlversuche, in so vielen Sekunden)
fn limits(class: &str) -> (u32, u64) {
    match class {
        "net56" | "share56" => (30, 300),
        "net48" | "share48" => (60, 300),
        // Harte Obergrenze für Unbekannte zusammen; ab SOFT nur noch langsam
        "account" | "link" => (100, 300),
        "wait" => (3, 300),
        "sharelinkday" => (20, DAY),
        // Sechsstellige Codes: strenger, sonst ließen sie sich mit Geduld erraten
        "totp" | "totpknown" | "2fasession" => (5, 900),
        "totpday" => (30, DAY),
        "mailchange" => (10, DAY),
        "notice" => (1, DAY),
        _ => (10, 300),
    }
}

/// Art des Zählers (steht fest im Code) und Wert. Getrennt gehalten, damit eingetippter Text
/// nie auf den Zähler eines anderen zeigen kann.
pub type Key = (&'static str, String);

struct Entry {
    n: u32,
    since: Instant,
}

#[derive(Default)]
struct Table {
    map: HashMap<String, Entry>,
    swept: Option<Instant>,
}

/// Alle Zähler; jede Art hat eine eigene Tabelle, damit z. B. Teilen-Links nie die Anmeldung verdrängen.
#[derive(Default)]
pub struct Attempts(Mutex<HashMap<String, Table>>);

/// Belegte Versuche einer Anmeldung
#[derive(Debug, Default)]
pub struct Ticket {
    net: Vec<Key>,
    account: Option<Key>,
}

fn take(tables: &mut HashMap<String, Table>, class: &str, value: &str, now: Instant) -> bool {
    let (max, secs) = limits(class);
    let t = tables.entry(class.to_string()).or_default();
    let old = |e: &Entry| now.saturating_duration_since(e.since).as_secs() >= secs;
    let full = t.map.len() >= MAX_TRACKED;
    // Aufräumen nur ab und zu – nicht bei jedem Versuch die ganze Liste durchgehen
    let pause = Duration::from_secs(if full { 2 } else { 60 });
    if t.swept.is_none_or(|s| now.saturating_duration_since(s) >= pause) {
        t.map.retain(|_, e| !old(e));
        t.swept = Some(now);
    }
    // Liste voll (Flut von Versuchen): Neue Schlüssel teilen sich einen Zähler, sonst wäre die
    // Sperre einfach ausgehebelt.
    let value = if t.map.len() >= MAX_TRACKED && !t.map.contains_key(value) { "" } else { value };
    let e = t.map.entry(value.to_string()).or_insert(Entry { n: 0, since: now });
    if old(e) {
        *e = Entry { n: 0, since: now };
    }
    if e.n >= max {
        return false;
    }
    e.n += 1;
    true
}

fn give_back(tables: &mut HashMap<String, Table>, class: &str, value: &str) {
    let Some(t) = tables.get_mut(class) else { return };
    let key = if t.map.contains_key(value) { value } else { "" };
    if let Some(e) = t.map.get_mut(key) {
        e.n = e.n.saturating_sub(1);
    }
}

impl Attempts {
    fn tables(&self) -> std::sync::MutexGuard<'_, HashMap<String, Table>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Alle Schlüssel belegen oder keinen.
    pub fn take_all(&self, keys: &[Key], now: Instant) -> bool {
        let mut t = self.tables();
        for (i, (class, value)) in keys.iter().enumerate() {
            if !take(&mut t, class, value, now) {
                keys[..i].iter().for_each(|(c, v)| give_back(&mut t, c, v));
                return false;
            }
        }
        true
    }

    #[cfg(test)]
    pub fn forget(&self, class: &str) {
        self.tables().remove(class);
    }

    pub fn release(&self, keys: &[Key]) {
        let mut t = self.tables();
        keys.iter().for_each(|(c, v)| give_back(&mut t, c, v));
    }

    /// Versuch eines Unbekannten: je Anschluss (`net`) und zusammen je Konto/Link (`account`).
    pub fn enter(&self, net: Vec<Key>, account: Key, ip: &str, now: Instant) -> ApiResult<Ticket> {
        if !self.take_all(&net, now) {
            return Err(ApiError::TooManyRequests);
        }
        let mut t = self.tables();
        let failed = t.get(account.0).and_then(|x| x.map.get(&account.1)).filter(|e| now.saturating_duration_since(e.since).as_secs() < limits(account.0).1).map_or(0, |e| e.n);
        let ok = (failed < SOFT || waited(&mut t, &format!("{}|{}|{}", account.0, account.1, wide(ip)), now)) && take(&mut t, account.0, &account.1, now);
        if !ok {
            // Es wurde nichts geprüft – der Anschluss soll dafür nicht bezahlen
            net.iter().for_each(|(c, v)| give_back(&mut t, c, v));
            return Err(ApiError::TooManyRequests);
        }
        Ok(Ticket { net, account: Some(account) })
    }

    /// Bekanntes Gerät oder bekannter Anschluss: eigener Zähler.
    pub fn enter_known(&self, known: &str, now: Instant) -> ApiResult<Ticket> {
        let key: Key = ("known", known.to_string());
        if !self.take_all(std::slice::from_ref(&key), now) {
            return Err(ApiError::TooManyRequests);
        }
        Ok(Ticket { net: vec![], account: Some(key) })
    }

    /// Passwort war richtig.
    pub fn account_ok(&self, t: &mut Ticket) {
        if let Some(k) = t.account.take() {
            self.release(&[k]);
        }
    }

    /// Alles richtig: Der Versuch zählt gar nicht.
    pub fn all_ok(&self, mut t: Ticket) {
        self.account_ok(&mut t);
        self.release(&t.net);
    }
}

/// Langsamer Gang: Der erste Versuch meldet den Anschluss nur an, nach [`PATIENCE`] hat er wenige Versuche.
fn waited(tables: &mut HashMap<String, Table>, key: &str, now: Instant) -> bool {
    let since = tables.get("wait").and_then(|t| t.map.get(key)).map(|e| now.saturating_duration_since(e.since));
    match since {
        Some(d) if d.as_secs() < limits("wait").1 => d >= PATIENCE && take(tables, "wait", key, now),
        _ => {
            // Anmelden ohne einen Versuch zu verbrauchen
            take(tables, "wait", key, now);
            give_back(tables, "wait", key);
            false
        }
    }
}

/// IPv6-Adresse auf `bits` (48, 56 oder 64) gekürzt; IPv4 bleibt ganz.
fn prefix(ip: &str, bits: u32) -> String {
    match ip.parse::<IpAddr>().map(|i| i.to_canonical()) {
        Ok(IpAddr::V6(v6)) => {
            let n = u128::from(v6) & (u128::MAX << (128 - bits));
            format!("{}/{bits}", std::net::Ipv6Addr::from(n))
        }
        Ok(v4) => v4.to_string(),
        Err(_) => ip.to_string(),
    }
}

/// Ein Anschluss: IPv4-Adresse oder IPv6 /64
pub fn net(ip: &str) -> String {
    prefix(ip, 64)
}

/// Alles, was ein einzelner IPv6-Kunde höchstens bekommt (/48); IPv4 bleibt ganz.
pub fn wide(ip: &str) -> String {
    prefix(ip, 48)
}

fn nets(ip: &str, classes: [&'static str; 3]) -> Vec<Key> {
    let one = (classes[0], net(ip));
    if !one.1.contains('/') {
        return vec![one];
    }
    // Weit gefasst zuerst: Ist das große Netz am Ende, entstehen keine weiteren Einträge
    vec![(classes[2], prefix(ip, 48)), (classes[1], prefix(ip, 56)), one]
}

pub fn login_nets(ip: &str) -> Vec<Key> {
    nets(ip, ["net", "net56", "net48"])
}

pub fn share_nets(ip: &str) -> Vec<Key> {
    nets(ip, ["share", "share56", "share48"])
}

/// Einen Versuch belegen, BEVOR geprüft wird. Prüfen und Zählen passieren in einem Schritt:
/// Auch tausend gleichzeitige Anfragen kommen nicht über die Grenze. Bei Erfolg den Versuch mit
/// [`release_attempt`] zurückgeben. `class` siehe [`limits`]; `value` am besten eine ID.
pub fn reserve_attempt(state: &AppState, class: &'static str, value: &str) -> ApiResult<()> {
    match state.login_attempts.take_all(&[(class, value.to_string())], Instant::now()) {
        true => Ok(()),
        false => Err(ApiError::TooManyRequests),
    }
}

/// Der Versuch war richtig: zählt nicht als Fehlversuch.
pub fn release_attempt(state: &AppState, class: &'static str, value: &str) {
    state.login_attempts.release(&[(class, value.to_string())]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(a: &Attempts, ip: &str, now: Instant) -> bool {
        a.enter(login_nets(ip), ("account", "alice".into()), ip, now).is_ok()
    }

    #[test]
    fn unter_beschuss_langsam_statt_gesperrt() {
        let (a, t0) = (Attempts::default(), Instant::now());
        // Zwei Fremde verbrauchen alles, was sie haben
        let n = (0..200).filter(|i| login(&a, ["198.51.100.1", "198.51.100.2"][i % 2], t0)).count();
        assert_eq!(n, 20);
        // Ein neues Gerät des Besitzers: erst abgewiesen, nach kurzer Wartezeit geht es
        assert!(!login(&a, "203.0.113.4", t0));
        assert!(!login(&a, "203.0.113.4", t0 + Duration::from_secs(5)));
        assert!(login(&a, "203.0.113.4", t0 + Duration::from_secs(16)));
        // … aber nur wenige Male
        let n = (0..20).filter(|_| login(&a, "203.0.113.4", t0 + Duration::from_secs(17))).count();
        assert_eq!(n, 2);
        // Bekanntes Gerät: völlig unberührt
        assert!(a.enter_known("alice|geraet", t0).is_ok());
    }

    #[test]
    fn viele_anschluesse_bleiben_unter_der_harten_grenze() {
        let (a, t0) = (Attempts::default(), Instant::now());
        let mut n = 0;
        for s in [0, 20] {
            for i in 0..2000 {
                n += login(&a, &format!("10.1.{}.{}", i / 250, i % 250), t0 + Duration::from_secs(s)) as u32;
            }
        }
        assert_eq!(n, 100);
        // Nach dem Zeitfenster geht es normal weiter
        assert!(login(&a, "203.0.113.4", t0 + Duration::from_secs(301)));
    }

    #[test]
    fn ipv6_zaehlt_je_netz() {
        let (a, t0) = (Attempts::default(), Instant::now());
        let go = |ip: String, acc: String| a.enter(share_nets(&ip), ("link", acc), &ip, t0).is_ok();
        assert_eq!((0..50).filter(|i| go(format!("2001:db8:1:1::{i:x}"), format!("a{i}"))).count(), 10);
        // Aus einem /48 mit 65536 Netzen kommen trotzdem nur 60 Versuche und wenige Einträge
        assert_eq!((0..5000).filter(|i| go(format!("2001:db8:2:{i:x}::1"), format!("b{i}"))).count(), 60);
        assert!(a.tables()["share"].map.len() < 100);
        // Die Anmeldung hat davon nichts gemerkt
        assert!(a.enter(login_nets("2001:db8:2:1::1"), ("account", "x".into()), "2001:db8:2:1::1", t0).is_ok());
        assert_eq!(net("::ffff:203.0.113.5"), "203.0.113.5");
    }

    #[test]
    fn volle_liste_hebelt_nichts_aus_und_gibt_zurueck() {
        let (a, t0) = (Attempts::default(), Instant::now());
        for i in 0..MAX_TRACKED {
            assert!(a.take_all(&[("pw", format!("n{i}"))], t0));
        }
        assert_eq!((0..50).filter(|i| a.take_all(&[("pw", format!("neu{i}"))], t0)).count(), 10);
        a.release(&[("pw", "neu1".into())]);
        assert!(a.take_all(&[("pw", "neu99".into())], t0));
    }
}
