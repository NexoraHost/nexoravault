//! Schutz für Verbindungen, die Nutzer selbst angeben (Paperless-Import): Kein Zugriff auf
//! interne Dienste des Servers oder Cloud-Metadaten (SSRF).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// IPv4-Adresse, die in einer IPv6-Adresse steckt: ::ffff:a.b.c.d, ::a.b.c.d (alt),
/// NAT64 (64:ff9b::/96) und 6to4 (2002:aabb:ccdd::/48). Über solche Adressen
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
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(tail(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return Some(tail(s[1], s[2]));
    }
    None
}

/// Netzeigenes NAT64 (64:ff9b:1::/48): Wo die IPv4-Adresse steckt, hängt von der Präfixlänge im
/// jeweiligen Netz ab (RFC 6052: /48, /56, /64 oder /96) – die kennen wir nicht, also alle Lesarten.
fn local_nat64(v6: Ipv6Addr) -> Option<[Ipv4Addr; 4]> {
    let s = v6.segments();
    let o = v6.octets();
    ((s[0], s[1], s[2]) == (0x64, 0xff9b, 1)).then(|| {
        [
            Ipv4Addr::new(o[6], o[7], o[9], o[10]),
            Ipv4Addr::new(o[7], o[9], o[10], o[11]),
            Ipv4Addr::new(o[9], o[10], o[11], o[12]),
            Ipv4Addr::new(o[12], o[13], o[14], o[15]),
        ]
    })
}

/// 100.100.100.200: Metadaten bei Alibaba Cloud
const ALIBABA_METADATA: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);

/// Adressen, die nie erreichbar sein dürfen (Cloud-Metadaten, Link-Local, Multicast …).
fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || v4.is_link_local() || o[0] == 0 || o[0] >= 240 || v4 == ALIBABA_METADATA
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = embedded_v4(v6) {
                return forbidden(IpAddr::V4(v4));
            }
            if let Some(all) = local_nat64(v6) {
                return all.iter().any(|v4| v4.is_link_local() || *v4 == ALIBABA_METADATA);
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
                || (o[0], o[1], o[2]) == (192, 0, 0) // 192.0.0.0/24 (Sonderzwecke, z. B. DS-Lite)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = embedded_v4(v6) {
                return internal(IpAddr::V4(v4));
            }
            let s = v6.segments();
            // Öffentlich ist nur 2000::/3 – alles andere (::1, fc00::/7, fec0::/10, eigenes NAT64 …) ist intern.
            // 2001::/23 sind Sonderzwecke, z. B. Teredo (2001:0::/32), das die IPv4-Adresse verschleiert.
            (s[0] & 0xe000) != 0x2000 || (s[0] == 0x2001 && s[1] < 0x200)
        }
    }
}

/// Netz (Adresse und Präfixlänge)
type Net = (IpAddr, u8);

fn contains((net, len): &Net, ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) => (u32::from(*n) ^ u32::from(i)).checked_shr(32 - *len as u32).unwrap_or(0) == 0,
        (IpAddr::V6(n), IpAddr::V6(i)) => (u128::from(*n) ^ u128::from(i)).checked_shr(128 - *len as u32).unwrap_or(0) == 0,
        _ => false,
    }
}

/// Eigene Adressen (/32 bzw. /128) aus /proc/net/fib_trie und if_inet6.
fn parse_own(fib_trie: &str, if_inet6: &str) -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut last = None;
    for line in fib_trie.lines().map(str::trim) {
        if let Some(a) = line.strip_prefix("|-- ") {
            last = a.parse::<Ipv4Addr>().ok();
        } else if line.starts_with("/32 host LOCAL") {
            out.extend(last.map(IpAddr::V4));
        }
    }
    out.extend(if_inet6.lines().filter_map(|l| u128::from_str_radix(l.split_whitespace().next()?, 16).ok()).map(|n| IpAddr::V6(n.into())));
    out
}

/// Direkt angeschlossene Netze aus /proc/net/route und ipv6_route (ohne Gateway). Sehr große
/// Bereiche zählen nicht – das wäre z. B. ein VPN, durch das der ganze Verkehr läuft.
fn parse_links(route: &str, ipv6_route: &str) -> Vec<Net> {
    let v4 = |h: &str| u32::from_str_radix(h, 16).ok().map(|n| Ipv4Addr::from(n.to_ne_bytes()));
    let mut out: Vec<Net> = route
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let len = u32::from(v4(f.get(7)?)?).count_ones() as u8;
            (v4(f[2])?.is_unspecified() && len >= 16).then_some((IpAddr::V4(v4(f[1])?), len))
        })
        .collect();
    out.extend(ipv6_route.lines().filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let len = u8::from_str_radix(f.get(1)?, 16).ok()?;
        let direct = f.get(4)?.bytes().all(|b| b == b'0');
        (direct && (48..=128).contains(&len)).then_some((IpAddr::V6(u128::from_str_radix(f[0], 16).ok()?.into()), len))
    }));
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Near {
    No,
    /// dieser Rechner selbst
    Own,
    /// Gerät im selben Netz
    Link,
}

/// Gehört eine „öffentliche“ Adresse diesem Rechner oder einem direkten Nachbarn? Dann käme man
/// an der Firewall des Routers oder Hosters vorbei. Gelesen aus /proc, weil `getifaddrs` in der
/// systemd-Umgebung (ohne Netlink) nicht geht.
fn near(ip: IpAddr) -> Near {
    let ip = match ip {
        IpAddr::V6(v6) => embedded_v4(v6).map_or(ip, IpAddr::V4),
        _ => ip,
    };
    let read = |p: &str| std::fs::read_to_string(format!("/proc/net/{p}")).unwrap_or_default();
    if parse_own(&read("fib_trie"), &read("if_inet6")).contains(&ip) {
        return Near::Own;
    }
    if parse_links(&read("route"), &read("ipv6_route")).iter().any(|n| contains(n, ip)) {
        return Near::Link;
    }
    Near::No
}

/// Was Nutzer ohne Administratorrechte sehen – immer derselbe Text, damit man darüber nicht
/// herausfindet, welche Namen und Geräte es im Netz des Servers gibt.
const NOT_ALLOWED: &str = "Diese Adresse gibt es nicht oder sie ist nicht erlaubt. Adressen im eigenen Netz (z. B. 192.168.x.x oder localhost) darf nur ein Administrator eintragen";

/// Löst den Host auf und prüft alle Adressen. Liefert die geprüften Adressen zum Festnageln
/// (damit ein zweiter DNS-Abruf nicht plötzlich woandershin zeigt).
pub async fn check(url: &reqwest::Url, allow_internal: bool) -> Result<Vec<SocketAddr>, String> {
    let host = url.host_str().ok_or("Adresse ohne Hostname")?;
    let port = url.port_or_known_default().ok_or("Unbekannter Port")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let result = async {
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await.map_err(|_| format!("{host} ist nicht auflösbar"))?.collect();
        if addrs.is_empty() {
            return Err(format!("{host} ist nicht auflösbar"));
        }
        check_addrs(&addrs, allow_internal, &[80, 443]).await?;
        Ok(addrs)
    };
    result.await.map_err(|e| {
        if allow_internal {
            return e;
        }
        tracing::warn!("Verbindung zu {host} nicht erlaubt: {e}");
        NOT_ALLOWED.into()
    })
}

/// Alle Zieladressen prüfen. `public_ports`: Ports, unter denen der Server selbst ohnehin öffentlich
/// Dienste anbietet (z. B. Paperless oder Mailserver auf demselben Rechner) – andere Ports auf dem
/// eigenen Server sind Administratoren vorbehalten.
pub async fn check_addrs(addrs: &[SocketAddr], allow_internal: bool, public_ports: &[u16]) -> Result<(), String> {
    let mut other_ports = false;
    for a in addrs {
        match check_ranges(a.ip(), allow_internal) {
            Ok(()) if allow_internal => {}
            Ok(()) => match near(a.ip()) {
                Near::Link => return Err(INTERNAL.into()),
                Near::Own if !public_ports.contains(&a.port()) => return Err(INTERNAL.into()),
                _ => other_ports |= !public_ports.contains(&a.port()),
            },
            Err(e) => return Err(e),
        }
    }
    // Im Container sieht man die Adresse des Servers nicht – dann hilft nur die eingestellte öffentliche Adresse
    if other_ports {
        if let Some(url) = std::env::var("NV_PUBLIC_URL").ok().and_then(|u| reqwest::Url::parse(u.trim()).ok()) {
            if let Some(host) = url.host_str() {
                let own: Vec<IpAddr> = match tokio::net::lookup_host((host.trim_matches(['[', ']']), 443)).await {
                    Ok(l) => l.map(|a| a.ip()).collect(),
                    Err(_) => vec![],
                };
                if addrs.iter().any(|a| own.contains(&a.ip()) && !public_ports.contains(&a.port())) {
                    return Err(INTERNAL.into());
                }
            }
        }
    }
    Ok(())
}

const INTERNAL: &str = "Adressen im eigenen Netz (z. B. 192.168.x.x oder localhost) darf nur ein Administrator eintragen";

fn check_ranges(ip: IpAddr, allow_internal: bool) -> Result<(), String> {
    if forbidden(ip) {
        return Err(format!("Die Adresse {ip} ist nicht erlaubt"));
    }
    if internal(ip) && !allow_internal {
        return Err(INTERNAL.into());
    }
    Ok(())
}

/// Eine Adresse prüfen (auch für den E-Mail-Import): nie verbotene Ziele, interne nur für Admins.
pub fn check_ip(ip: IpAddr, allow_internal: bool) -> Result<(), String> {
    check_ranges(ip, allow_internal)?;
    if !allow_internal && near(ip) != Near::No {
        return Err(INTERNAL.into());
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
        // Netzeigenes NAT64: 10.0.0.1 bzw. 169.254.169.254 hinter einer harmlos aussehenden Endung
        assert!(check_ip("64:ff9b:1:a00:0:100:808:808".parse().unwrap(), false).is_err());
        assert!(check_ip("64:ff9b:1:a9fe:a9:fe00:808:808".parse().unwrap(), true).is_err());
        assert!(check_ip("64:ff9b:1::c0a8:10a".parse().unwrap(), true).is_ok());
        assert!(check_ip("fec0::1".parse().unwrap(), false).is_err());
        assert!(check_ip("fec0::1".parse().unwrap(), true).is_ok());
        assert!(check_ip("192.0.0.8".parse().unwrap(), false).is_err());
    }

    /// Ohne Administratorrechte darf man nicht erkennen, ob es einen internen Namen gibt.
    #[tokio::test]
    async fn gleiche_meldung_fuer_interne_und_unbekannte_namen() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        let texts = [check(&u("http://localhost:1/"), false).await, check(&u("http://gibtsnicht.invalid/"), false).await, check(&u("http://169.254.169.254/"), false).await].map(|r| r.unwrap_err());
        assert!(texts.iter().all(|t| t == NOT_ALLOWED), "{texts:?}");
        assert!(check(&u("http://gibtsnicht.invalid/"), true).await.unwrap_err().contains("nicht auflösbar"));
    }

    #[test]
    fn eigene_adressen_und_nachbarn() {
        let fib = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 93.184.216.7\n        /32 host LOCAL\n     |-- 93.184.216.255\n        /32 link BROADCAST\n";
        let own = parse_own(fib, "2a0e6a81001b001c0000000000000007 02 40 00 80     eth0\n");
        assert_eq!(own, ["93.184.216.7".parse::<IpAddr>().unwrap(), "2a0e:6a81:1b:1c::7".parse().unwrap()]);
        let hex = |s: &str| format!("{:08X}", u32::from_ne_bytes(s.parse::<Ipv4Addr>().unwrap().octets()));
        let route = format!(
            "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\neth0 00000000 {gw} 0003 0 0 0 00000000 0 0 0\neth0 {net} 00000000 0001 0 0 0 {mask} 0 0 0\ntun0 00000000 00000000 0001 0 0 0 {half} 0 0 0\n",
            gw = hex("93.184.216.1"),
            net = hex("93.184.216.0"),
            mask = hex("255.255.255.0"),
            half = hex("128.0.0.0")
        );
        let z = "00000000000000000000000000000000";
        let route6 = format!("2a0e6a81001b001c0000000000000000 40 {z} 00 {z} 00000100 00000001 00000000 00000001 eth0\n{z} 00 {z} 00 fe800000000000000000000000000001 00000400 0 0 7 eth0\n");
        let nets = parse_links(&route, &route6);
        assert_eq!(nets.len(), 2, "{nets:?}");
        let hit = |s: &str| nets.iter().any(|n| contains(n, s.parse().unwrap()));
        assert!(hit("93.184.216.99") && hit("2a0e:6a81:1b:1c::1234"));
        assert!(!hit("93.184.217.1") && !hit("2a0e:6a81:1b:1d::1") && !hit("8.8.8.8"));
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
