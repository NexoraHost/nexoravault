//! Bremse zwischen Mailserver und IMAP-Bibliothek. Den Mailserver wählt der Nutzer selbst – er kann
//! also beliebig viel, beliebig langsam oder präparierte Antworten schicken. Die Bibliothek sammelt
//! Antworten bis 512 MB, belegt den Speicher schon bei der bloßen Ankündigung `{500000000}` und liest
//! verschachtelte Klammern rekursiv. Deshalb gelten hier je Befehl feste Grenzen; wer sie
//! überschreitet, verliert die Verbindung.

use std::{
    future::Future,
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::{Instant, Sleep},
};

/// Datenblöcke (`{n}`-Literale) je Befehl. E-Mails werden in kleineren Stücken geholt.
pub const MAX_LITERAL: u64 = 4 * 1024 * 1024;
/// Alles außerhalb der Datenblöcke je Befehl – reicht für die Suche in rund 500.000 E-Mails
const MAX_TEXT: u64 = 4 * 1024 * 1024;
/// Eine einzelne Antwort ohne Datenblöcke (außer Suchergebnissen)
const MAX_LINE: u64 = 256 * 1024;
/// So lange darf der Mailserver für einen Befehl brauchen
const COMMAND_TIME: Duration = Duration::from_secs(90);
/// Verschachtelte Klammern (üblich sind 2–3)
const MAX_DEPTH: u32 = 16;

/// Verbindung zum Mailserver, egal ob mit oder ohne TLS
pub trait Wire: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug> Wire for T {}

/// `{123}` + Zeilenende kündigt einen Datenblock an
#[derive(Debug, Clone, Copy)]
enum Announce {
    None,
    Digits(u64),
    Closed(u64),
    Cr(u64),
}

/// Liest mit, was die Bibliothek gleich zu sehen bekommt
#[derive(Debug)]
struct Guard {
    literal_left: u64,
    text_left: u64,
    /// Rest des laufenden Datenblocks
    skip: u64,
    head: [u8; 9],
    line_len: u64,
    announce: Announce,
    quoted: bool,
    escaped: bool,
    depth: u32,
}

impl Guard {
    fn new() -> Self {
        Guard { literal_left: MAX_LITERAL, text_left: MAX_TEXT, skip: 0, head: [0; 9], line_len: 0, announce: Announce::None, quoted: false, escaped: false, depth: 0 }
    }

    /// Daten (`* 12 FETCH …`) oder Text (`* OK …`, `A0001 OK …`, `+ …`)? Im Text sind Klammern und
    /// Anführungszeichen bedeutungslos.
    fn is_data(&self) -> bool {
        let starts = |p: &[u8]| self.head[2..2 + p.len()].eq_ignore_ascii_case(p);
        self.head.starts_with(b"* ") && ![&b"OK"[..], b"NO", b"BAD", b"BYE", b"PREAUTH"].iter().any(|p| starts(p))
    }

    fn check(&mut self, mut data: &[u8]) -> Result<(), &'static str> {
        while let Some(&c) = data.first() {
            if self.skip > 0 {
                let n = self.skip.min(data.len() as u64);
                self.skip -= n;
                data = &data[n as usize..];
                continue;
            }
            data = &data[1..];
            self.text_left = self.text_left.checked_sub(1).ok_or("zu viele Daten")?;
            if let Some(h) = self.head.get_mut(self.line_len as usize) {
                *h = c;
            }
            self.line_len += 1;
            if self.line_len > MAX_LINE && !self.head.eq_ignore_ascii_case(b"* SEARCH ") {
                return Err("Antwort zu lang");
            }
            if c == b'\n' {
                if let Announce::Cr(n) = self.announce {
                    // Nur in Datenzeilen und außerhalb von Anführungszeichen ist das wirklich ein
                    // Datenblock. Sonst liefe diese Prüfung an der Bibliothek vorbei.
                    if !self.is_data() || self.quoted {
                        return Err("ungültige Antwort");
                    }
                    self.literal_left = self.literal_left.checked_sub(n).ok_or("zu viele Daten")?;
                    self.skip = n;
                } else {
                    (self.head, self.line_len, self.quoted, self.depth) = ([0; 9], 0, false, 0);
                }
                (self.announce, self.escaped) = (Announce::None, false);
                continue;
            }
            self.announce = match (self.announce, c) {
                (_, b'{') => Announce::Digits(0),
                (Announce::Digits(n), b'0'..=b'9') => Announce::Digits(n.saturating_mul(10).saturating_add((c - b'0') as u64)),
                (Announce::Digits(n), b'}') => Announce::Closed(n),
                (Announce::Closed(n), b'\r') => Announce::Cr(n),
                _ => Announce::None,
            };
            if self.escaped {
                self.escaped = false;
                continue;
            }
            match c {
                b'\\' if self.quoted => self.escaped = true,
                b'"' if self.is_data() => self.quoted = !self.quoted,
                b'(' if !self.quoted && self.is_data() => {
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        return Err("zu tief verschachtelt");
                    }
                }
                b')' if !self.quoted => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Limited {
    io: Box<dyn Wire>,
    guard: Guard,
    deadline: Pin<Box<Sleep>>,
    time: Duration,
    dead: Option<&'static str>,
}

impl Limited {
    pub fn new(io: impl Wire + 'static) -> Self {
        Self::with_time(io, COMMAND_TIME)
    }

    fn with_time(io: impl Wire + 'static, time: Duration) -> Self {
        Limited { io: Box::new(io), guard: Guard::new(), deadline: Box::pin(tokio::time::sleep(time)), time, dead: None }
    }

    pub fn into_inner(self) -> Box<dyn Wire> {
        self.io
    }

    fn fail(&mut self, why: &'static str) -> io::Error {
        self.dead = Some(why);
        io::Error::other(format!("Verbindung zum Mailserver beendet: {why}"))
    }
}

impl AsyncRead for Limited {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if let Some(why) = this.dead {
            return Poll::Ready(Err(this.fail(why)));
        }
        if this.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(this.fail("keine vollständige Antwort")));
        }
        let before = buf.filled().len();
        std::task::ready!(Pin::new(&mut this.io).poll_read(cx, buf))?;
        if let Err(why) = this.guard.check(&buf.filled()[before..]) {
            return Poll::Ready(Err(this.fail(why)));
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Limited {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // Neuer Befehl: Mengen und Frist beginnen von vorn (der Lesestand bleibt)
        this.guard.literal_left = MAX_LITERAL;
        this.guard.text_left = MAX_TEXT;
        this.deadline.as_mut().reset(Instant::now() + this.time);
        Pin::new(&mut this.io).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Auch byteweise zugestellt muss dasselbe herauskommen
    fn check(s: &str) -> Result<(), &'static str> {
        let whole = Guard::new().check(s.as_bytes());
        let mut g = Guard::new();
        let split = s.as_bytes().chunks(1).try_for_each(|b| g.check(b));
        assert_eq!(whole, split, "{s:?}");
        whole
    }

    #[test]
    fn normal_answers_pass() {
        for s in [
            "* OK [CAPABILITY IMAP4rev1] ready ((((((((((((((((((((( \"\r\n",
            "* LIST (\\HasNoChildren) \"/\" \"a \\\" (((((((((((((((((((( b\"\r\n* LIST () \"/\" {5}\r\nINBOX\r\nA0001 OK done\r\n",
            "* 1 FETCH (UID 7 RFC822.SIZE 9 BODY[HEADER] {30}\r\nSubject: x {99999999999}\r\n((((\r\n FLAGS (\\Seen))\r\nA0002 OK\r\n",
        ] {
            assert_eq!(check(s), Ok(()), "{s}");
        }
        assert_eq!(check(&format!("* SEARCH{}\r\nA0003 OK\r\n", " 1234567".repeat(400_000))), Ok(()));
    }

    #[test]
    fn hostile_answers_are_cut_off() {
        // Nur angekündigt – die Bibliothek würde den Speicher sofort belegen
        assert!(check("* 1 FETCH (BODY[] {500000000}\r\n").is_err());
        assert!(check("* 1 FETCH (BODY[] {00000000000000500000000}\r\n").is_err());
        assert!(check("* 1 FETCH (BODY[] {99999999999999999999999999}\r\n").is_err());
        // Viele kleine statt eines großen
        assert!(check(&format!("* 1 FETCH (BODY[] {{1000000}}\r\n{})\r\n", "x".repeat(1_000_000)).repeat(5)).is_err());
        // Getarnte Ankündigung: Für die Bibliothek endet hier nur eine Textzeile
        assert!(check("* OK hallo {100}\r\n* 1 FETCH (BODY[] {500000000}\r\n").is_err());
        assert!(check("A0001 OK hallo {100}\r\n").is_err());
        assert!(check("* LIST () \"/\" \"{100}\r\n").is_err());
        // Rekursion der Bibliothek
        assert!(check(&format!("* 1 FETCH (BODYSTRUCTURE {}", "(".repeat(100))).is_err());
        assert!(check(&format!("* 1 FETCH (X {}", "(\")\" ".repeat(100))).is_err());
        // Endlos
        assert!(check(&"* LIST () \"/\" abc\r\n".repeat(400_000)).is_err());
        assert!(check(&format!("* LIST () \"/\" {}", "a".repeat(300_000))).is_err());
    }

    #[tokio::test]
    async fn silent_server_times_out() {
        let (a, mut b) = tokio::io::duplex(1000);
        let mut l = Limited::with_time(a, Duration::from_millis(200));
        // Tröpfeln hilft nicht: Die Frist gilt für den ganzen Befehl
        let drip = tokio::spawn(async move {
            while b.write_all(b"x").await.is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        let start = Instant::now();
        l.write_all(b"A1 NOOP\r\n").await.unwrap();
        let mut out = Vec::new();
        assert!(l.read_to_end(&mut out).await.is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(l.read_u8().await.is_err());
        drop(l);
        drip.await.unwrap();
    }
}
