//! `nexoravault encryption status|on|off` – Speicherart nachträglich umstellen.
//!
//! Läuft nur bei gestopptem Dienst (Sperre auf das Datenverzeichnis). Wird die Umstellung
//! unterbrochen, startet der Dienst nicht, bis man den Befehl erneut ausführt – so entsteht
//! nie ein halb verschlüsselter Zustand im Betrieb.

use crate::crypto::{FileMode, Vault};
use crate::db;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

pub fn marker(data_dir: &Path) -> PathBuf {
    data_dir.join("converting")
}

/// Beim Start: unterbrochene Umstellung? Dann nicht starten.
pub fn check_not_converting(data_dir: &Path) -> Result<()> {
    if marker(data_dir).exists() {
        bail!(
            "Eine Umstellung der Verschlüsselung wurde unterbrochen. Bitte erneut ausführen:\n  sudo -u nexoravault nexoravault encryption {}",
            std::fs::read_to_string(marker(data_dir)).unwrap_or_default().trim()
        );
    }
    Ok(())
}

/// Alle Dateien im Datenverzeichnis in die Zielform bringen. Wiederholbar.
fn convert_files(data_dir: &Path, vault: &Vault, to_encrypted: bool) -> Result<(usize, usize)> {
    let reader = vault.clone().with_mode(FileMode::Any);
    let writer = vault.clone().with_mode(if to_encrypted { FileMode::Encrypted } else { FileMode::Plain });
    let (mut changed, mut total) = (0, 0);
    let root = data_dir.join("files");
    let Ok(shards) = std::fs::read_dir(&root) else { return Ok((0, 0)) };
    let shards: Vec<_> = shards.flatten().collect();
    // Reste eines unterbrochenen Laufs zuerst aufräumen – nie eine vorhandene .tmp überschreiben,
    // sie kann die einzige gute Fassung sein (ältere Versionen haben das Original vor dem Ersetzen genullt).
    for shard in &shards {
        let Ok(files) = std::fs::read_dir(shard.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            let Some(base) = name.strip_suffix(".tmp") else { continue };
            if base.split('.').count() != 2 {
                continue;
            }
            recover_tmp(&f.path(), &shard.path().join(base), base, &reader, to_encrypted)?;
        }
    }
    for shard in shards {
        let Ok(files) = std::fs::read_dir(shard.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if name.ends_with(".tmp") || name.split('.').count() != 2 {
                continue;
            }
            total += 1;
            let path = f.path();
            let data = std::fs::read(&path).with_context(|| format!("{} nicht lesbar", path.display()))?;
            let sealed_v2 = data.starts_with(b"NVENC2");
            if (to_encrypted && sealed_v2) || (!to_encrypted && !Vault::is_sealed(&data)) {
                continue; // schon in Zielform
            }
            let plain = reader.open(&data, name.as_bytes()).with_context(|| format!("{} nicht lesbar", path.display()))?;
            let out = writer.seal(&plain, name.as_bytes())?;
            let tmp = path.with_extension(format!("{}.tmp", name.split('.').nth(1).unwrap_or("x")));
            crate::crypto::write_private(&tmp, &out)?;
            std::fs::File::open(&tmp)?.sync_all()?;
            replace(&tmp, &path, to_encrypted)?;
            changed += 1;
            if changed % 100 == 0 {
                println!("  … {changed} Dateien umgestellt");
            }
        }
    }
    Ok((changed, total))
}

/// Fertige Fassung `tmp` an die Stelle von `path` setzen. Erst ersetzen (atomar), dann den alten
/// Klartext über eine offene Datei überschreiben – so gibt es keinen Moment, in dem nur eine
/// genullte Datei und die .tmp existieren.
fn replace(tmp: &Path, path: &Path, wipe_old: bool) -> Result<()> {
    let old = if wipe_old { std::fs::OpenOptions::new().write(true).open(path).ok() } else { None };
    std::fs::rename(tmp, path)?;
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    if let Some(mut f) = old {
        let len = f.metadata()?.len();
        crate::crypto::wipe_handle(&mut f, len)?;
    }
    Ok(())
}

/// Übrig gebliebene `X.v.tmp` eines unterbrochenen Laufs:
/// - Ziel „verschlüsselt“ und die .tmp ist vollständig (Prüfsumme der Verschlüsselung stimmt):
///   sie einsetzen – das Original kann von älteren Versionen schon genullt sein.
/// - sonst ist das Original unverändert und die .tmp ein unvollständiger Rest: löschen.
fn recover_tmp(tmp: &Path, path: &Path, name: &str, reader: &Vault, to_encrypted: bool) -> Result<()> {
    if to_encrypted {
        if let Ok(data) = std::fs::read(tmp) {
            if data.starts_with(b"NVENC2") && reader.open(&data, name.as_bytes()).is_ok() {
                println!("  Unterbrochene Datei fertiggestellt: {name}");
                return replace(tmp, path, true);
            }
        }
    }
    std::fs::remove_file(tmp).with_context(|| format!("{} nicht löschbar", tmp.display()))?;
    Ok(())
}

/// Freien Platz auf dem Laufwerk des Datenverzeichnisses mit Nullen überschreiben.
///
/// Warum: Solange unverschlüsselt gespeichert wurde, hat das Dateisystem im normalen Betrieb
/// Blöcke mit Klartext freigegeben (z. B. das Änderungsprotokoll der Datenbank beim Beenden).
/// Diese Reste gehören keiner Datei mehr – man erreicht sie nur, indem man den gesamten
/// freien Platz einmal überschreibt. Die Füll-Datei wird sofort wieder gelöscht.
pub fn wipe_free_space(data_dir: &Path) -> Result<()> {
    use std::io::Write;
    let path = data_dir.join(".wipe-free-space");
    let _ = std::fs::remove_file(&path);
    // Gerade freigegebene Blöcke gibt das Dateisystem erst nach dem nächsten Journal-Abschluss
    // wieder her – vorher könnten wir sie nicht überschreiben.
    if let Ok(d) = std::fs::File::open(data_dir) {
        use std::os::fd::AsRawFd;
        unsafe { libc::syncfs(d.as_raw_fd()) };
    }
    println!("Überschreibe freien Speicherplatz (Reste aus der unverschlüsselten Zeit) …");
    println!("  Das Laufwerk ist dabei kurz komplett voll – andere Programme darauf bitte nicht gleichzeitig nutzen.");
    let result = (|| -> Result<u64> {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        let mut written: u64 = 0;
        let mut next_report: u64 = 1 << 30;
        for chunk in [1usize << 20, 4096, 512] {
            let zeros = vec![0u8; chunk];
            let mut synced = false;
            loop {
                match f.write(&zeros) {
                    Ok(0) => break,
                    Ok(n) => {
                        written += n as u64;
                        synced = false;
                    }
                    // ext4 & Co. halten Platz für noch nicht geschriebene Daten vor und melden
                    // deshalb zu früh „voll“ – erst auf die Platte schreiben, dann nochmal versuchen.
                    Err(e) if (e.raw_os_error() == Some(libc::ENOSPC) || e.raw_os_error() == Some(libc::EDQUOT)) && !synced => {
                        f.sync_data()?;
                        synced = true;
                    }
                    Err(e) if e.raw_os_error() == Some(libc::ENOSPC) || e.raw_os_error() == Some(libc::EDQUOT) => break,
                    Err(e) if e.raw_os_error() == Some(libc::EFBIG) => break,
                    Err(e) => return Err(e.into()),
                }
                if written >= next_report {
                    println!("  … {} GB", written >> 30);
                    next_report += 1 << 30;
                }
            }
        }
        f.sync_all()?;
        Ok(written)
    })();
    let _ = std::fs::remove_file(&path);
    if let Ok(d) = std::fs::File::open(data_dir) {
        let _ = d.sync_all();
    }
    let written = result.context("Freien Speicher überschreiben fehlgeschlagen")?;
    println!("  {} MB überschrieben und wieder freigegeben.", written >> 20);
    // Für root reservierter Platz (ext4: meist 5 %) ist für den Dienst-Nutzer nicht beschreibbar
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let c = std::ffi::CString::new(data_dir.as_os_str().as_encoded_bytes())?;
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0 && unsafe { libc::geteuid() } != 0 && st.f_bfree > st.f_bavail {
        let mb = (st.f_bfree - st.f_bavail) as u64 * st.f_frsize as u64 >> 20;
        println!("  Hinweis: {mb} MB sind für den Systemverwalter reserviert und konnten nicht überschrieben werden.");
        println!("  Für eine vollständige Bereinigung zusätzlich als root ausführen:  nexoravault wipe-free-space");
    }
    Ok(())
}

pub async fn command(data_dir: &Path, vault: &Vault, arg: Option<&str>) -> Result<()> {
    let db_path = data_dir.join("nexoravault.db");
    let current = db::is_encrypted(&db_path);
    let no_wipe = std::env::args().any(|a| a == "--no-wipe");
    let target = match arg {
        Some("on") => true,
        Some("off") => false,
        Some("status") | None => {
            match current {
                Some(true) => println!("Verschlüsselung: AN – Dateien und Datenbank sind ohne Schlüssel unlesbar."),
                Some(false) => println!("Verschlüsselung: AUS – Dateien und Datenbank liegen unverschlüsselt auf der Platte."),
                None => println!("Noch keine Daten vorhanden."),
            }
            if marker(data_dir).exists() {
                println!("Achtung: Eine Umstellung ist unvollständig – Befehl erneut ausführen.");
            }
            return Ok(());
        }
        Some(other) => bail!("Unbekannt: {other}. Aufruf: nexoravault encryption status|on|off [--no-wipe]"),
    };
    let _lock = db::lock(data_dir)?;
    if current == Some(target) && !marker(data_dir).exists() {
        println!("Schon {} – nichts zu tun.", if target { "verschlüsselt" } else { "unverschlüsselt" });
        return Ok(());
    }
    let word = if target { "on" } else { "off" };
    crate::crypto::write_private(&marker(data_dir), word.as_bytes())?;
    println!("{} … (Dienst muss gestoppt sein)", if target { "Verschlüssele alle Daten" } else { "Entschlüssele alle Daten" });
    let dir = data_dir.to_path_buf();
    let v = vault.clone();
    let (changed, total) = tokio::task::spawn_blocking(move || convert_files(&dir, &v, target)).await??;
    println!("  Dateien: {changed} von {total} umgestellt");
    db::convert(&db_path, vault, target).await?;
    std::fs::remove_file(marker(data_dir))?;
    if target && current == Some(false) && !no_wipe {
        let dir = data_dir.to_path_buf();
        tokio::task::spawn_blocking(move || wipe_free_space(&dir)).await??;
    }
    println!("Fertig. Verschlüsselung ist jetzt {}.", if target { "AN" } else { "AUS" });
    if target {
        println!("ACHTUNG: Ältere Sicherungen, Snapshots und Exporte enthalten die Daten weiterhin unverschlüsselt –");
        println!("         diese bitte selbst löschen. Bei SSDs und btrfs/ZFS kann das Überschreiben nicht alle alten");
        println!("         Kopien erreichen; vollständig sicher ist dort nur Verschlüsselung von Anfang an.");
        println!("WICHTIG: Schlüsseldatei sicher aufbewahren – ohne sie sind die Dokumente nicht mehr lesbar.");
    } else {
        println!("Tipp: NV_ENCRYPTION=false in der Einstellungsdatei eintragen, damit es dazu passt.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simuliert den Absturz älterer Versionen: Original genullt, gute Fassung nur in der .tmp.
    #[test]
    fn unterbrochene_umstellung_verliert_nichts() {
        let dir = std::env::temp_dir().join(format!("nv-enc-{}", std::process::id()));
        let shard = dir.join("files").join("ab");
        std::fs::create_dir_all(&shard).unwrap();
        let v = Vault::new([7; 32]);
        let sealed = v.clone().with_mode(FileMode::Encrypted).seal(b"wichtiges Dokument", b"abcd.orig").unwrap();
        std::fs::write(shard.join("abcd.orig"), vec![0u8; 18]).unwrap();
        std::fs::write(shard.join("abcd.orig.tmp"), &sealed).unwrap();
        // unvollständiger Rest neben einem intakten Original
        std::fs::write(shard.join("efgh.orig"), b"noch Klartext").unwrap();
        std::fs::write(shard.join("efgh.orig.tmp"), b"NVENC2kaputt").unwrap();

        convert_files(&dir, &v, true).unwrap();

        let r = v.clone().with_mode(FileMode::Any);
        assert_eq!(r.open(&std::fs::read(shard.join("abcd.orig")).unwrap(), b"abcd.orig").unwrap(), b"wichtiges Dokument");
        assert_eq!(r.open(&std::fs::read(shard.join("efgh.orig")).unwrap(), b"efgh.orig").unwrap(), b"noch Klartext");
        assert!(!shard.join("abcd.orig.tmp").exists() && !shard.join("efgh.orig.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
