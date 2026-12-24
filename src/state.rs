//! Konfiguration (Umgebungsvariablen) und gemeinsamer Zustand.

use crate::crypto::Vault;
use sqlx::SqlitePool;
use std::{net::IpAddr, path::PathBuf, sync::Arc};
use tokio::sync::{Mutex, Notify};

/// Von welchen Gegenstellen Proxy-Header angenommen werden
#[derive(Debug, Clone, PartialEq)]
pub enum Peers {
    All,
    Never,
    /// nur dieser Rechner (Proxy auf demselben Server)
    Loopback,
    /// auch private Netze (Container: Der Proxy kommt über das Docker-Netz)
    Private,
    /// ausdrücklich genannte Adressen oder Netze
    Nets(Vec<(IpAddr, u32)>),
}

#[derive(Debug, Clone)]
pub struct Proxy {
    pub peers: Peers,
    /// Optional: Nur wer dieses Geheimnis als `X-NV-Proxy` mitschickt, ist wirklich der Proxy
    /// (und nicht irgendein anderes Programm auf demselben Server).
    pub secret: Option<String>,
}

/// Adresse aus dem Heimnetz oder von diesem Rechner?
pub fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]),
        IpAddr::V6(ip) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn in_net(ip: IpAddr, net: IpAddr, bits: u32) -> bool {
    let same = |a: u128, b: u128, width: u32| bits <= width && (bits == 0 || (a ^ b) >> (width - bits) == 0);
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => same(u32::from(a).into(), u32::from(b).into(), 32),
        (IpAddr::V6(a), IpAddr::V6(b)) => same(a.into(), b.into(), 128),
        _ => false,
    }
}

impl Peers {
    /// Wert von `NV_TRUST_PROXY`: true, false oder Adressen/Netze mit Komma getrennt
    fn parse(v: &str) -> Self {
        match v.to_lowercase().as_str() {
            "true" | "1" => return Peers::All,
            "false" | "0" => return Peers::Never,
            _ => {}
        }
        let nets = v.split(',').map(str::trim).filter(|x| !x.is_empty()).filter_map(|x| {
            let (ip, bits) = x.split_once('/').map_or((x, None), |(a, b)| (a, Some(b)));
            let ip: Option<IpAddr> = ip.parse().ok();
            let max = if ip.is_some_and(|i| i.is_ipv4()) { 32 } else { 128 };
            let bits = bits.map_or(Some(max), |b| b.parse().ok().filter(|b| *b <= max));
            if ip.is_none() || bits.is_none() {
                tracing::error!("NV_TRUST_PROXY: „{x}“ ist keine IP-Adresse und kein Netz – wird übergangen");
            }
            Some((ip?, bits?))
        });
        Peers::Nets(nets.collect())
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match self {
            Peers::All => true,
            Peers::Never => false,
            Peers::Loopback => ip.is_loopback(),
            Peers::Private => is_private(ip),
            Peers::Nets(n) => n.iter().any(|(net, bits)| in_net(ip, *net, *bits)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub data_dir: PathBuf,
    pub key_file: PathBuf,
    pub public_url: String,
    pub secure_cookie: bool,
    pub max_upload_bytes: usize,
    /// Proxy-Header (`X-Real-IP`/`X-Forwarded-For`) annehmen, `None` = nur bei Verbindungen von
    /// 127.0.0.1/::1 (Proxy auf demselben Server). Siehe auth::client_ip.
    pub trust_proxy: Option<Proxy>,
    pub ocr_languages: String,
    /// Nur für neue Installationen: verschlüsselt speichern? (Standard: ja)
    pub encryption: Option<bool>,
    /// Lesbarer Ablage-Ordner (Speicherpfade); Standard: `<data>/ablage`
    pub mirror_dir: PathBuf,
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let listen = env("NV_LISTEN").unwrap_or_else(|| "127.0.0.1:8090".into());
        let public_url = env("NV_PUBLIC_URL").unwrap_or_else(|| format!("http://{listen}")).trim_end_matches('/').to_string();
        let data_dir: PathBuf = env("NV_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| "/var/lib/nexoravault".into());
        // Im Container kommt der eigene Proxy nie über 127.0.0.1. Mit einer https-Adresse gibt es
        // sicher einen (NexoraVault selbst kann kein HTTPS) – dann gilt das private Netz als Proxy.
        let auto = if env("NV_DOCKER").is_some() && public_url.starts_with("https://") { Peers::Private } else { Peers::Loopback };
        Self {
            mirror_dir: env("NV_ABLAGE_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("ablage")),
            data_dir,
            key_file: env("NV_KEY_FILE").map(PathBuf::from).unwrap_or_else(|| "/etc/nexoravault/key".into()),
            secure_cookie: env("NV_SECURE_COOKIE").map(|v| v != "false" && v != "0").unwrap_or(public_url.starts_with("https://")),
            max_upload_bytes: env("NV_MAX_UPLOAD_MB").and_then(|v| v.parse::<usize>().ok()).unwrap_or(100) * 1024 * 1024,
            trust_proxy: Some(Proxy { peers: env("NV_TRUST_PROXY").map_or(auto, |v| Peers::parse(&v)), secret: env("NV_PROXY_SECRET") }),
            ocr_languages: env("NV_OCR_LANGUAGES").unwrap_or_else(|| "deu+eng".into()),
            encryption: env("NV_ENCRYPTION").map(|v| !matches!(v.to_lowercase().as_str(), "false" | "0" | "no" | "off" | "nein")),
            listen,
            public_url,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Arc<Config>,
    pub vault: Vault,
    /// Weckt die Dokumentverarbeitung (Texterkennung) auf.
    pub worker: Arc<Notify>,
    pub login_attempts: Arc<crate::throttle::Attempts>,
    /// Größere Schreibvorgänge (neues Dokument, Verarbeitung) nacheinander statt gleichzeitig:
    /// SQLite kann ohnehin nur einen Schreiber – so wartet niemand in der Datenbank.
    pub write_lock: Arc<Mutex<()>>,
    /// Weckt den Abgleich des Ablage-Ordners auf.
    pub mirror: Arc<Notify>,
    /// Weckt den E-Mail-Abruf auf ("Jetzt abrufen").
    pub mail_wake: Arc<Notify>,
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_adressen() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let p = Peers::parse("172.18.0.0/16, 10.0.0.5, fd00::/8, quatsch, 1.2.3.4/99");
        assert!(p.contains(ip("172.18.0.9")) && p.contains(ip("10.0.0.5")) && p.contains(ip("fd12::1")));
        assert!(!p.contains(ip("172.19.0.1")) && !p.contains(ip("10.0.0.6")) && !p.contains(ip("1.2.3.4")));
        assert_eq!(Peers::parse("TRUE"), Peers::All);
        assert_eq!(Peers::parse("false"), Peers::Never);
        assert!(Peers::Private.contains(ip("172.17.0.1")) && !Peers::Private.contains(ip("9.9.9.9")));
    }
}
