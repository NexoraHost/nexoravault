//! Gemeinsame Grenzen für teure Arbeit: wie viel gleichzeitig läuft, insgesamt und je Person –
//! damit niemand allein alle Plätze oder den ganzen Speicher belegt.

use axum::body::Body;
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

/// Plätze insgesamt und je Schlüssel (meist die Nutzer-ID).
pub struct Gate {
    total: Arc<Semaphore>,
    per_key: u32,
    keys: Mutex<HashMap<String, Arc<Semaphore>>>,
}

/// Belegte Plätze – frei, sobald der Wert verworfen wird.
pub struct Permit {
    _own: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

impl Gate {
    pub fn new(total: u32, per_key: u32) -> Self {
        Self { total: Arc::new(Semaphore::new(total as usize)), per_key: per_key.clamp(1, total.max(1)), keys: Default::default() }
    }

    /// `n` Plätze belegen (höchstens so viele, wie einer Person zustehen). Erst der eigene Anteil,
    /// dann der gemeinsame: Wer viele Anfragen schickt, wartet vor allem auf sich selbst.
    pub async fn acquire(&self, key: &str, n: u32, wait: Duration) -> Option<Permit> {
        let n = n.clamp(1, self.per_key);
        let own = {
            let mut keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
            keys.retain(|_, s| Arc::strong_count(s) > 1);
            keys.entry(key.to_string()).or_insert_with(|| Arc::new(Semaphore::new(self.per_key as usize))).clone()
        };
        let both = async {
            let own = own.acquire_many_owned(n).await.ok()?;
            let all = self.total.clone().acquire_many_owned(n).await.ok()?;
            Some(Permit { _own: own, _all: all })
        };
        tokio::time::timeout(wait, both).await.ok().flatten()
    }
}

/// Arbeitsspeicher in MB (vorsichtige Annahme, wenn er sich nicht ermitteln lässt)
pub fn ram_mb() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| match crate::features::machine().0 {
        0 => 2048,
        mb => mb,
    })
}

const UNIT: u64 = 256 * 1024;

/// Speicher für Dateien, die gerade ausgeliefert werden: ein Viertel des Arbeitsspeichers
/// (256 MB bis 2 GB), je Person höchstens die Hälfte davon.
pub async fn memory(key: &str, bytes: u64, wait: Duration) -> Option<Permit> {
    static MEMORY: OnceLock<Gate> = OnceLock::new();
    // Kleine Dateien haben eigene Plätze (64 MB): Sie sollen nicht hinter großen Downloads warten
    static SMALL: OnceLock<Gate> = OnceLock::new();
    if bytes <= 2 * 1024 * 1024 {
        let units = (64 * 1024 * 1024 / UNIT) as u32;
        return SMALL.get_or_init(|| Gate::new(units, units / 2)).acquire(key, bytes.div_ceil(UNIT) as u32, wait).await;
    }
    let gate = MEMORY.get_or_init(|| {
        let units = ((ram_mb() / 4).clamp(256, 2048) * 1024 * 1024 / UNIT) as u32;
        Gate::new(units, units / 2)
    });
    gate.acquire(key, bytes.div_ceil(UNIT).min(u32::MAX as u64) as u32, wait).await
}

/// So lange darf der Empfänger gar nichts abnehmen
const STALL: Duration = Duration::from_secs(120);
/// Nach fünf Minuten muss im Schnitt wenigstens so viel ankommen (Bytes/s)
const MIN_RATE: u64 = 4 * 1024;
const CHUNK: usize = 64 * 1024;

/// Schickt Daten stückweise an den Empfänger und gibt auf, wenn er nicht (oder nur zum Schein) liest.
pub struct Sender {
    tx: mpsc::Sender<std::io::Result<Bytes>>,
    start: Instant,
    /// Zeit, in der wir auf den Empfänger gewartet haben
    waited: Duration,
    sent: u64,
    stall: Duration,
}

impl Sender {
    /// `false` = Empfänger ist weg oder zu langsam
    pub async fn send(&mut self, data: &[u8]) -> bool {
        for c in data.chunks(CHUNK) {
            let t = Instant::now();
            // Kopie, damit ein hängender Empfänger nur dieses Stück festhält, nicht die ganze Datei
            if !matches!(tokio::time::timeout(self.stall, self.tx.send(Ok(Bytes::copy_from_slice(c)))).await, Ok(Ok(()))) {
                return false;
            }
            self.waited += t.elapsed();
            self.sent += c.len() as u64;
            if self.start.elapsed() > Duration::from_secs(300) && self.sent < self.waited.as_secs() * MIN_RATE {
                return false;
            }
        }
        true
    }

    /// Abbruch melden, damit der Browser die Datei nicht für vollständig hält
    pub async fn fail(self) {
        let _ = tokio::time::timeout(self.stall, self.tx.send(Err(std::io::Error::other("abgebrochen")))).await;
    }
}

/// Antwort aus einem Datenstrom. Nach dem Ende darf weiter gefragt werden – die Komprimierung tut
/// das, und `unfold` allein würde dabei abstürzen.
pub fn stream_body<S>(stream: S) -> Body
where
    S: futures_util::Stream<Item = std::io::Result<Bytes>> + Send + 'static,
{
    Body::from_stream(futures_util::StreamExt::fuse(stream))
}

pub fn channel() -> (Sender, Body) {
    channel_with(STALL)
}

fn channel_with(stall: Duration) -> (Sender, Body) {
    let (tx, rx) = mpsc::channel(1);
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (b, rx)) });
    (Sender { tx, start: Instant::now(), waited: Duration::ZERO, sent: 0, stall }, stream_body(stream))
}

/// Antwort aus Daten im Speicher. `permit` wird erst frei, wenn alles abgeholt ist oder der
/// Empfänger hängt.
pub fn body(data: Vec<u8>, permit: Permit) -> Body {
    if data.len() <= CHUNK {
        return Body::from(data);
    }
    let (mut tx, body) = channel();
    tokio::spawn(async move {
        let _permit = permit;
        if !tx.send(&data).await {
            drop(data);
            tx.fail().await;
        }
    });
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    const SHORT: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn eine_person_belegt_nie_alle_plaetze() {
        let g = Gate::new(4, 2);
        let a = g.acquire("a", 1, SHORT).await.unwrap();
        let _a2 = g.acquire("a", 1, SHORT).await.unwrap();
        assert!(g.acquire("a", 1, SHORT).await.is_none());
        let _b = g.acquire("b", 9, SHORT).await.unwrap(); // auf den eigenen Anteil gekürzt
        assert!(g.acquire("c", 1, SHORT).await.is_none());
        drop(a);
        assert!(g.acquire("c", 1, SHORT).await.is_some());
    }

    #[tokio::test]
    async fn platz_bleibt_belegt_bis_die_antwort_abgeholt_ist() {
        let g = Gate::new(1, 1);
        let p = g.acquire("a", 1, SHORT).await.unwrap();
        let data: Vec<u8> = (0..1_000_000u32).map(|n| n as u8).collect();
        let b = body(data.clone(), p);
        assert!(g.acquire("b", 1, SHORT).await.is_none());
        assert_eq!(axum::body::to_bytes(b, usize::MAX).await.unwrap(), data);
        assert!(g.acquire("b", 1, Duration::from_secs(2)).await.is_some());
        // Verbindung getrennt: ebenfalls frei
        let b = body(data, g.acquire("a", 1, SHORT).await.unwrap());
        drop(b);
        assert!(g.acquire("b", 1, Duration::from_secs(2)).await.is_some());
    }

    #[tokio::test]
    async fn haengender_empfaenger_wird_aufgegeben() {
        let (mut tx, body) = channel_with(SHORT);
        assert!(!tx.send(&vec![0; 10 * CHUNK]).await);
        drop(tx);
        drop(body);
    }
}
