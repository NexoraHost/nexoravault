//! Schutz für Verbindungen, die Nutzer selbst angeben (Paperless-Import): Kein Zugriff auf
//! interne Dienste des Servers oder Cloud-Metadaten (SSRF).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// IPv4-Adresse, die in einer IPv6-Adresse steckt: ::ffff:a.b.c.d, ::a.b.c.d (alt),
/// NAT64 (64:ff9b::/96, 64:ff9b:1::/48) und 6to4 (2002:aabb:ccdd::/48). Über solche Adressen
/// käme man sonst an gesperrte IPv4-Ziele heran.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return Some(v4);
    }
    let s = v6.segments();
    let tail = |a: u16, b: u16| Ipv4Addr::new((a >> 8) as u8, a as u8, (b >> 8) as u8, b as u8);
    if s[..6] == [0; 6] && !v6.is_loopback() && !v6.is_unspecified() {
        return Some(tail(s[6], s[7]));
    }
    if (s[0], s[1]) == (0x64, 0xff9b) || (s[0], s[1], s[2]) == (0x64, 0xff9b, 1) {
        return Some(tail(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return Some(tail(s[1], s[2]));
    }
    None
}

/// Adressen, die nie erreichbar sein dürfen (Cloud-Metadaten, Link-Local, Multicast …).
fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || v4.is_link_local() || o[0] == 0 || o[0] >= 240
                // 100.100.100.200: Metadaten bei Alibaba Cloud
                || v4 == Ipv4Addr::new(100, 100, 100, 200)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = embedded_v4(v6) {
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
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15 (Testnetze)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = embedded_v4(v6) {
                return internal(IpAddr::V4(v4));
            }
            // Teredo (2001:0::/32) verschleiert die IPv4-Adresse – wie internes Netz behandeln
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0], v6.segments()[1]) == (0x2001, 0)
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
        check_ip(a.ip(), allow_internal)?;
    }
    Ok(addrs)
}

/// Eine Adresse prüfen (auch für den E-Mail-Import): nie verbotene Ziele, interne nur für Admins.
pub fn check_ip(ip: IpAddr, allow_internal: bool) -> Result<(), String> {
    if forbidden(ip) {
        return Err(format!("Die Adresse {ip} ist nicht erlaubt"));
    }
    if internal(ip) && !allow_internal {
        return Err("Adressen im eigenen Netz (z. B. 192.168.x.x oder localhost) darf nur ein Administrator eintragen".into());
    }
    Ok(())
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
                _ => {
                    tracing::warn!("Verbindung: {io}");
                    "Verbindung nicht möglich. Prüfe die Adresse.".into()
                }
            };
        }
    }
    let text = format!("{e:#}");
    tracing::warn!("Verbindung: {text}");
    if text.to_lowercase().contains("certificate") {
        return "Das Sicherheitszertifikat der Gegenseite wird nicht anerkannt. Im Heimnetz klappt es oft mit http:// statt https://.".into();
    }
    "nicht erreichbar. Prüfe die Adresse.".into()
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
        // IPv4 versteckt in IPv6: NAT64, 6to4, alt-kompatibel
        assert!(check_ip("64:ff9b::7f00:1".parse().unwrap(), false).is_err());
        assert!(check_ip("64:ff9b::a9fe:a9fe".parse().unwrap(), true).is_err());
        assert!(check_ip("2002:c0a8:010a::1".parse().unwrap(), false).is_err());
        assert!(check_ip("::10.0.0.1".parse().unwrap(), false).is_err());
        assert!(check_ip("2001:0:1234::1".parse().unwrap(), false).is_err());
        assert!(check_ip("198.18.0.1".parse().unwrap(), false).is_err());
        assert!(check_ip("250.1.1.1".parse().unwrap(), true).is_err());
        assert!(check_ip("64:ff9b::808:808".parse().unwrap(), false).is_ok());
        assert!(check_ip("2a00:1450::1".parse().unwrap(), false).is_ok());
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
