//! Schutz für Verbindungen, die Nutzer selbst angeben (Paperless-Import): Kein Zugriff auf
//! interne Dienste des Servers oder Cloud-Metadaten (SSRF).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Adressen, die nie erreichbar sein dürfen (Cloud-Metadaten, Link-Local, Multicast …).
fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || v4.is_link_local() || o[0] == 0
                // 100.100.100.200: Metadaten bei Alibaba Cloud
                || v4 == Ipv4Addr::new(100, 100, 100, 200)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return forbidden(IpAddr::V4(v4));
            }
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
                // fd00:ec2::254: Metadaten bei AWS (IPv6)
                || v6 == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)
        }
    }
}

/// Interne Adressen (Server selbst, Heimnetz, VPN). Nur für Administratoren erlaubt.
fn internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback() || v4.is_private() || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 (CGNAT, Tailscale)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return internal(IpAddr::V4(v4));
            }
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

/// Löst den Host auf und prüft alle Adressen. Liefert die geprüften Adressen zum Festnageln
/// (damit ein zweiter DNS-Abruf nicht plötzlich woandershin zeigt).
pub async fn check(url: &reqwest::Url, allow_internal: bool) -> Result<Vec<SocketAddr>, String> {
    let host = url.host_str().ok_or("Adresse ohne Hostname")?;
    let port = url.port_or_known_default().ok_or("Unbekannter Port")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await.map_err(|_| format!("{host} ist nicht auflösbar"))?.collect();
    if addrs.is_empty() {
        return Err(format!("{host} ist nicht auflösbar"));
    }
    for a in &addrs {
        if forbidden(a.ip()) {
            return Err(format!("Die Adresse {} ist nicht erlaubt", a.ip()));
        }
        if internal(a.ip()) && !allow_internal {
            return Err("Adressen im eigenen Netz (z. B. 192.168.x.x oder localhost) darf nur ein Administrator importieren".into());
        }
    }
    Ok(addrs)
}

/// Verbindungsfehler verständlich machen: statt „error sending request“ der eigentliche Grund
/// und was man dagegen tun kann.
pub fn explain(e: &anyhow::Error) -> String {
    use std::io::ErrorKind as K;
    const DOCKER: &str = " Läuft NexoraVault in Docker auf einem NAS, blockiert oft die NAS-Firewall das Docker-Netz (172.16.0.0/12) – dort freigeben.";
    for cause in e.chain() {
        if let Some(r) = cause.downcast_ref::<reqwest::Error>() {
            if r.is_timeout() {
                return format!("keine Antwort (Zeitüberschreitung). Das Gerät, auf dem NexoraVault läuft, erreicht die Adresse nicht – Firewall oder anderes Netz?{DOCKER}");
            }
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return match io.kind() {
                K::ConnectionRefused => "Verbindung abgelehnt. Unter dieser Adresse und diesem Port nimmt nichts an – Port prüfen, oder die Gegenseite lässt nur bestimmte Geräte zu.".into(),
                K::TimedOut => format!("keine Antwort (Zeitüberschreitung). Das Gerät, auf dem NexoraVault läuft, erreicht die Adresse nicht – Firewall oder anderes Netz?{DOCKER}"),
                K::HostUnreachable | K::NetworkUnreachable => {
                    "kein Weg zu dieser Adresse. Das Gerät, auf dem NexoraVault läuft, ist nicht im selben Netz (z. B. ein Server im Rechenzentrum und Paperless zu Hause).".into()
                }
                K::ConnectionReset | K::ConnectionAborted => "Verbindung von der Gegenseite getrennt – http/https verwechselt?".into(),
                _ => format!("{io}"),
            };
        }
    }
    let text = format!("{e:#}");
    if text.contains("certificate") || text.contains("Certificate") {
        return format!("Zertifikat ungültig ({text}). Im Heimnetz ggf. http:// statt https:// verwenden.");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn blocks_internal_targets() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(check(&u("http://169.254.169.254/latest"), true).await.is_err());
        assert!(check(&u("http://[::ffff:169.254.169.254]/"), true).await.is_err());
        assert!(check(&u("http://0.0.0.0:8090/"), true).await.is_err());
        assert!(check(&u("http://127.0.0.1:8000/"), false).await.is_err());
        assert!(check(&u("http://192.168.1.10/"), false).await.is_err());
        assert!(check(&u("http://[fd12::1]/"), false).await.is_err());
        assert!(check(&u("http://100.101.1.1/"), false).await.is_err());
        assert!(check(&u("http://localhost:8000/"), false).await.is_err());
        // Administrator darf ins Heimnetz
        assert!(check(&u("http://192.168.1.10:8000/"), true).await.is_ok());
        assert!(check(&u("http://8.8.8.8/"), false).await.is_ok());
    }

    #[tokio::test]
    async fn explains_connection_errors() {
        // Port 9 auf localhost: hier lauscht nichts → abgelehnt, mit verständlichem Grund
        let e: anyhow::Error = reqwest::Client::new().get("http://127.0.0.1:9/").send().await.unwrap_err().into();
        let text = explain(&e);
        assert!(text.starts_with("Verbindung abgelehnt"), "{text}");
    }

    #[tokio::test]
    #[ignore = "hängt vom Netz der Testmaschine ab"]
    async fn explains_unreachable_network() {
        // Dokumentations-Netz 192.0.2.0/24 antwortet nie → Zeitüberschreitung oder kein Weg
        let c = reqwest::Client::builder().connect_timeout(std::time::Duration::from_millis(800)).build().unwrap();
        let e: anyhow::Error = c.get("http://192.0.2.1:8000/").send().await.unwrap_err().into();
        let text = explain(&e);
        assert!(text.starts_with("keine Antwort") || text.starts_with("kein Weg"), "{text}");
    }
}
