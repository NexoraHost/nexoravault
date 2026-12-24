//! Zufalls-Tokens, Hashes und die Verschlüsselung gespeicherter Dateien und Geheimnisse.
//!
//! Alle Dateien liegen mit XChaCha20-Poly1305 verschlüsselt auf der Platte (gebunden an
//! Dokument und Variante), die Datenbank mit SQLCipher (siehe db.rs). Der Schlüssel liegt in
//! einer eigenen Datei (Standard: /etc/nexoravault/key), getrennt von den Daten – wer nur das
//! Datenverzeichnis oder eine Sicherung davon erbeutet, kann nichts lesen.
//!
//! Grenze: Wer den laufenden Server als root (oder als Dienst-Nutzer) übernimmt, kommt an
//! Schlüssel und Daten – das schützt keine Verschlüsselung, die der Server selbst nutzen muss.

use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::path::Path;

const FILE_MAGIC: &[u8] = b"NVENC2";
const FILE_MAGIC_V1: &[u8] = b"NVENC1";

/// Altes Dateiformat (ohne Bindung an das Dokument) nur bis zur Umstellung beim Start lesen –
/// danach abgelehnt, damit niemand alte Dateien unterschieben kann.
static LEGACY_ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn forbid_legacy_files() {
    LEGACY_ALLOWED.store(false, std::sync::atomic::Ordering::SeqCst);
}

pub fn is_legacy_file(head: &[u8]) -> bool {
    head.starts_with(FILE_MAGIC_V1)
}

/// Überschreibt den Inhalt einer Datei an Ort und Stelle mit Nullen und schreibt das sofort
/// auf die Platte – damit beim Umstellen auf Verschlüsselung kein Klartext in freigegebenen
/// Blöcken zurückbleibt. (Auf klassischen Dateisystemen wie ext4/xfs wirksam; bei SSDs und
/// Copy-on-Write-Dateisystemen wie btrfs/ZFS siehe Hinweis in der README.)
/// Geht über eine schon offene Datei – funktioniert auch, wenn die Datei inzwischen gelöscht
/// oder ersetzt wurde (die alten Blöcke werden trotzdem überschrieben).
pub fn wipe_handle(f: &mut std::fs::File, len: u64) -> Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    // Ursprüngliche Länge: SQLite kann das Protokoll vor dem Löschen gekürzt haben
    f.seek(SeekFrom::Start(0))?;
    let zeros = vec![0u8; 1 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        f.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    f.sync_all()?;
    Ok(())
}

pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    B64.encode(buf)
}

pub fn sha256_hex(input: &[u8]) -> String {
    hex::encode(Sha256::digest(input))
}

/// Wie Dateien gespeichert werden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    /// verschlüsselt (Standard); unverschlüsselte Dateien werden abgelehnt
    Encrypted,
    /// unverschlüsselt (wie Paperless); verschlüsselte Altdateien werden noch gelesen
    Plain,
    /// nur für die Umstellung: liest beides
    Any,
}

#[derive(Clone)]
pub struct Vault {
    files: XChaCha20Poly1305,
    secrets: XChaCha20Poly1305,
    /// Schlüssel für die SQLCipher-Datenbank (eigener, abgeleiteter Schlüssel)
    db: [u8; 32],
    raw: [u8; 32],
    pub mode: FileMode,
}

fn derive(key: &[u8; 32], purpose: &[u8]) -> [u8; 32] {
    use hmac::{Hmac, Mac};
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC-Schlüssel");
    m.update(purpose);
    m.finalize().into_bytes().into()
}

impl Vault {
    pub fn new(key: [u8; 32]) -> Self {
        let files = XChaCha20Poly1305::new_from_slice(&derive(&key, b"nexoravault-files-v1")).expect("Schlüssellänge");
        let secrets = XChaCha20Poly1305::new_from_slice(&derive(&key, b"nexoravault-secrets-v1")).expect("Schlüssellänge");
        Self { files, secrets, db: derive(&key, b"nexoravault-db-v1"), raw: key, mode: FileMode::Encrypted }
    }

    pub fn with_mode(mut self, mode: FileMode) -> Self {
        self.mode = mode;
        self
    }

    /// Der Hauptschlüssel als Text (für die Notfall-Sicherung durch den Admin).
    pub fn key_hex(&self) -> String {
        hex::encode(self.raw)
    }

    pub fn is_sealed(data: &[u8]) -> bool {
        data.starts_with(FILE_MAGIC) || data.starts_with(FILE_MAGIC_V1)
    }

    /// Wert für `PRAGMA key` (roher 256-Bit-Schlüssel, keine Passwort-Ableitung nötig).
    pub fn db_key_pragma(&self) -> String {
        format!("\"x'{}'\"", hex::encode(self.db))
    }

    /// Lädt den Schlüssel oder legt ihn beim ersten Start an (nur für root/den Dienst lesbar).
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let text = std::fs::read_to_string(path).with_context(|| format!("Schlüssel {} nicht lesbar", path.display()))?;
            let raw = hex::decode(text.trim()).map_err(|_| anyhow!("Schlüsseldatei {} ist kein Hex", path.display()))?;
            let key: [u8; 32] = raw.try_into().map_err(|_| anyhow!("Schlüssel muss 32 Bytes lang sein"))?;
            return Ok(Self::new(key));
        }
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(path, hex::encode(key).as_bytes())?;
        tracing::warn!("Neuer Schlüssel angelegt: {} – unbedingt sicher aufbewahren, ohne ihn sind die Dokumente nicht lesbar", path.display());
        Ok(Self::new(key))
    }

    /// Verschlüsselt eine Datei. `context` (Dokument-ID + Variante) wird mitauthentifiziert:
    /// Wer Dateien auf der Platte vertauscht, fällt beim Öffnen auf.
    pub fn seal(&self, data: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        if self.mode == FileMode::Plain {
            return Ok(data.to_vec());
        }
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ct = self.files.encrypt(XNonce::from_slice(&nonce), Payload { msg: data, aad: context }).map_err(|_| anyhow!("Verschlüsselung fehlgeschlagen"))?;
        let mut out = Vec::with_capacity(FILE_MAGIC.len() + 24 + ct.len());
        out.extend_from_slice(FILE_MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn open(&self, data: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        // NVENC1 = ältere Dateien ohne Kontextbindung
        let (rest, aad): (&[u8], &[u8]) = if let Some(r) = data.strip_prefix(FILE_MAGIC) {
            (r, context)
        } else if let Some(r) = data.strip_prefix(FILE_MAGIC_V1).filter(|_| LEGACY_ALLOWED.load(std::sync::atomic::Ordering::SeqCst)) {
            (r, b"")
        } else if self.mode != FileMode::Encrypted {
            // unverschlüsselt gespeichert
            return Ok(data.to_vec());
        } else {
            bail!("Datei ist nicht verschlüsselt – im verschlüsselten Modus nicht erlaubt");
        };
        if rest.len() < 24 {
            bail!("Datei zu kurz");
        }
        self.files
            .decrypt(XNonce::from_slice(&rest[..24]), Payload { msg: &rest[24..], aad })
            .map_err(|_| anyhow!("Entschlüsselung fehlgeschlagen – falscher Schlüssel, beschädigte oder vertauschte Datei"))
    }

    /// Wie [`Vault::open`], aber ohne zweite Kopie im Speicher (große Dateien). Ohne Verschlüsselung
    /// ist eine Datei, die nur so aussieht wie unsere, einfach der Inhalt, den jemand hochgeladen hat.
    pub fn open_owned(&self, mut data: Vec<u8>, context: &[u8]) -> Result<Vec<u8>> {
        use chacha20poly1305::{aead::AeadInPlace, Tag};
        const HEAD: usize = FILE_MAGIC.len() + 24;
        if !data.starts_with(FILE_MAGIC) || data.len() < HEAD + 16 {
            if self.mode == FileMode::Plain && !Self::is_sealed(&data) {
                return Ok(data);
            }
            return match self.open(&data, context) {
                Err(_) if self.mode == FileMode::Plain => Ok(data),
                r => r,
            };
        }
        let end = data.len() - 16;
        let nonce = *XNonce::from_slice(&data[FILE_MAGIC.len()..HEAD]);
        let tag = *Tag::from_slice(&data[end..]);
        // Prüft erst die Prüfsumme und lässt die Daten bei einem Fehler unverändert
        if self.files.decrypt_in_place_detached(&nonce, context, &mut data[HEAD..end], &tag).is_err() {
            if self.mode == FileMode::Plain {
                return Ok(data);
            }
            bail!("Entschlüsselung fehlgeschlagen – falscher Schlüssel, beschädigte oder vertauschte Datei");
        }
        data.truncate(end);
        data.drain(..HEAD);
        Ok(data)
    }

    pub fn encrypt_str(&self, plain: &str) -> Result<String> {
        let mut nonce = [0u8; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ct = self.secrets.encrypt(XNonce::from_slice(&nonce), plain.as_bytes()).map_err(|_| anyhow!("Verschlüsselung fehlgeschlagen"))?;
        Ok(format!("v1.{}.{}", B64.encode(nonce), B64.encode(ct)))
    }

    pub fn decrypt_str(&self, sealed: &str) -> Result<String> {
        let mut parts = sealed.split('.');
        let (Some("v1"), Some(n), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            bail!("unbekanntes Format");
        };
        let nonce = B64.decode(n)?;
        if nonce.len() != 24 {
            bail!("ungültige Nonce");
        }
        let plain = self.secrets.decrypt(XNonce::from_slice(&nonce), B64.decode(c)?.as_ref()).map_err(|_| anyhow!("Entschlüsselung fehlgeschlagen"))?;
        Ok(String::from_utf8(plain)?)
    }
}

pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut f = opts.open(path).with_context(|| format!("{} nicht schreibbar", path.display()))?;
    f.write_all(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_roundtrip_and_wrong_key() {
        let v = Vault::new([7; 32]);
        let sealed = v.seal(b"%PDF-1.7 Vertrag", b"doc1.orig").unwrap();
        assert!(!sealed.windows(4).any(|w| w == b"%PDF"));
        assert_eq!(v.open(&sealed, b"doc1.orig").unwrap(), b"%PDF-1.7 Vertrag");
        assert!(Vault::new([8; 32]).open(&sealed, b"doc1.orig").is_err());
        // vertauschte Datei (anderes Dokument) wird erkannt
        assert!(v.open(&sealed, b"doc2.orig").is_err());
        // unverschlüsselte Datei wird im verschlüsselten Modus abgelehnt, im offenen Modus gelesen
        assert!(v.open(b"%PDF-1.7 roh", b"doc1.orig").is_err());
        let plain = Vault::new([7; 32]).with_mode(FileMode::Plain);
        assert_eq!(plain.seal(b"%PDF roh", b"x").unwrap(), b"%PDF roh");
        assert_eq!(plain.open(b"%PDF roh", b"x").unwrap(), b"%PDF roh");
        assert_eq!(plain.open(&sealed, b"doc1.orig").unwrap(), b"%PDF-1.7 Vertrag");
        // ohne Zwischenkopie: dasselbe Ergebnis
        assert_eq!(v.open_owned(sealed.clone(), b"doc1.orig").unwrap(), b"%PDF-1.7 Vertrag");
        assert!(v.open_owned(sealed.clone(), b"doc2.orig").is_err());
        assert!(v.open_owned(b"%PDF-1.7 roh".to_vec(), b"doc1.orig").is_err());
        assert_eq!(plain.open_owned(sealed.clone(), b"doc1.orig").unwrap(), b"%PDF-1.7 Vertrag");
        // offen gespeicherte Datei, die nur so tut, als wäre sie verschlüsselt
        for fake in [&b"NVENC2 von Hand"[..], b"NVENC1 von Hand", &[&b"NVENC2"[..], &[7; 80]].concat(), &[&b"NVENC1"[..], &[7; 80]].concat()] {
            assert_eq!(plain.open_owned(fake.to_vec(), b"x").unwrap(), fake);
        }
    }

    #[test]
    fn secret_roundtrip() {
        let v = Vault::new([1; 32]);
        let s = v.encrypt_str("smtp-passwort").unwrap();
        assert_eq!(v.decrypt_str(&s).unwrap(), "smtp-passwort");
        assert!(Vault::new([2; 32]).decrypt_str(&s).is_err());
    }
}
