//! Obergrenzen des Moduls: wie viel gleichzeitig läuft und wie viele fertige Antworten im
//! Speicher liegen. Ein Platz wird erst frei, wenn die Antwort beim Empfänger ist – wer gar nicht
//! oder extrem langsam liest, wird nach einer Weile getrennt.

use crate::error::{bad, ApiError, ApiResult};
use axum::body::Body;
use bytes::Bytes;
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Antworten im Speicher insgesamt und je Konto (MB)
const TOTAL_MB: usize = 128;
const ACCOUNT_MB: usize = 64;
/// Gleichzeitige Abrufe je Empfänger bzw. Nutzer
const PER_READER: usize = 8;
/// So lange wartet eine Anfrage auf einen Platz
const WAIT: Duration = Duration::from_secs(120);
/// Ohne jeden Fortschritt wird die Verbindung danach getrennt …
const STALL: Duration = Duration::from_secs(180);
/// … und insgesamt nach STALL plus der Zeit, die diese Geschwindigkeit (Bytes/s) braucht
const MIN_SPEED: u64 = 20_000;
const CHUNK: usize = 64 * 1024;

fn busy() -> ApiError {
    bad("Gerade ist sehr viel los. Bitte versuche es gleich noch einmal.")
}

async fn many(key: String, size: usize, n: usize) -> ApiResult<OwnedSemaphorePermit> {
    static GATES: LazyLock<Mutex<HashMap<String, Weak<Semaphore>>>> = LazyLock::new(Default::default);
    let sem = {
        let mut g = GATES.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 500 {
            g.retain(|_, w| w.strong_count() > 0);
        }
        match g.get(&key).and_then(Weak::upgrade) {
            Some(s) => s,
            None => {
                let s = Arc::new(Semaphore::new(size));
                g.insert(key, Arc::downgrade(&s));
                s
            }
        }
    };
    let permit = tokio::time::timeout(WAIT, sem.acquire_many_owned(n.min(size) as u32)).await.map_err(|_| busy())?;
    Ok(permit.map_err(anyhow::Error::from)?)
}

/// Höchstens `size` gleichzeitig unter diesem Namen; wartet kurz auf einen Platz.
pub async fn gate(key: impl Into<String>, size: usize) -> ApiResult<OwnedSemaphorePermit> {
    many(key.into(), size, 1).await
}

struct Held {
    data: Vec<u8>,
    _room: [OwnedSemaphorePermit; 2],
}

async fn room(account: &str, bytes: usize) -> ApiResult<[OwnedSemaphorePermit; 2]> {
    let mb = bytes.div_ceil(1024 * 1024).max(1);
    // Reihenfolge fest: So kann sich nichts gegenseitig blockieren
    let own = many(format!("mb:{account}"), ACCOUNT_MB, mb).await?;
    Ok([own, many("mb".into(), TOTAL_MB, mb).await?])
}

/// Fertige Antwort ausliefern; ihr Speicher zählt für `account`.
pub async fn owned(account: &str, data: Vec<u8>) -> ApiResult<Body> {
    let reader = gate(format!("read:{account}"), PER_READER).await?;
    let _room = room(account, data.len()).await?;
    Ok(stream(Arc::new(Held { data, _room }), reader))
}

/// Datei ausliefern. Wer sie gleichzeitig abruft, teilt sich eine Kopie im Speicher.
pub async fn shared(key: String, account: &str, reader: &str, size: usize, load: impl Future<Output = ApiResult<Vec<u8>>>) -> ApiResult<Body> {
    type Cell = Arc<tokio::sync::Mutex<Weak<Held>>>;
    static FILES: LazyLock<Mutex<HashMap<String, Cell>>> = LazyLock::new(Default::default);
    let reader = gate(format!("read:{reader}"), PER_READER).await?;
    let cell = {
        let mut f = FILES.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() > 100 {
            f.retain(|_, c| Arc::strong_count(c) > 1 || c.try_lock().is_ok_and(|w| w.strong_count() > 0));
        }
        f.entry(key).or_default().clone()
    };
    let mut slot = tokio::time::timeout(WAIT, cell.lock()).await.map_err(|_| busy())?;
    let held = match slot.upgrade() {
        Some(h) => h,
        None => {
            let _room = room(account, size).await?;
            let h = Arc::new(Held { data: load.await?, _room });
            *slot = Arc::downgrade(&h);
            h
        }
    };
    drop(slot);
    Ok(stream(held, reader))
}

struct Flow {
    held: Option<Arc<Held>>,
    pos: usize,
    len: usize,
    last: Instant,
}

impl Flow {
    /// Nächstes Stück als Kopie: Was im Netzwerkpuffer liegt, hält nicht die ganze Datei fest
    fn next(&mut self) -> Option<std::io::Result<Bytes>> {
        if self.pos >= self.len {
            return None;
        }
        let Some(h) = &self.held else {
            self.pos = self.len;
            return Some(Err(std::io::ErrorKind::TimedOut.into()));
        };
        let part = Bytes::copy_from_slice(&h.data[self.pos..self.len.min(self.pos + CHUNK)]);
        self.pos += part.len();
        self.last = Instant::now();
        if self.pos >= self.len {
            self.held = None;
        }
        Some(Ok(part))
    }
}

fn stream(held: Arc<Held>, reader: OwnedSemaphorePermit) -> Body {
    stream_with(held, reader, STALL)
}

fn stream_with(held: Arc<Held>, reader: OwnedSemaphorePermit, stall: Duration) -> Body {
    let (start, len) = (Instant::now(), held.data.len());
    let flow = Arc::new(Mutex::new(Flow { held: Some(held), pos: 0, len, last: start }));
    let watch = Arc::downgrade(&flow);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(stall / 10).await;
            let Some(flow) = watch.upgrade() else { return };
            let mut f = flow.lock().unwrap_or_else(|e| e.into_inner());
            if f.held.is_none() || f.last.elapsed() > stall || start.elapsed() > stall + Duration::from_secs(len as u64 / MIN_SPEED) {
                f.held = None;
                return;
            }
        }
    });
    crate::gate::stream_body(futures_util::stream::unfold((flow, reader), |(flow, reader)| async move {
        let part = flow.lock().unwrap_or_else(|e| e.into_inner()).next()?;
        Some((part, (flow, reader)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn eine_kopie_fuer_alle_und_langsame_werden_getrennt() {
        let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let data: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
        let get = |reader: &'static str| {
            let (l, d) = (loads.clone(), data.clone());
            async move {
                shared("t1".into(), "konto-t1", reader, d.len(), async move {
                    l.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(d)
                })
                .await
                .unwrap()
            }
        };
        let (a, b) = (get("a-t1").await, get("b-t1").await);
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(axum::body::to_bytes(a, usize::MAX).await.unwrap(), data);
        drop(b);
        assert_eq!(axum::body::to_bytes(get("a-t1").await, usize::MAX).await.unwrap(), data);
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 2, "nach dem letzten Abruf ist der Speicher frei");

        // Liest nicht weiter → Speicher wird frei, die Verbindung bricht mit Fehler ab
        let held = Arc::new(Held { data, _room: room("konto-t2", 1).await.unwrap() });
        let weak = Arc::downgrade(&held);
        let body = stream_with(held, gate("r-t2", 1).await.unwrap(), Duration::from_millis(100));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(weak.upgrade().is_none());
        assert!(axum::body::to_bytes(body, usize::MAX).await.is_err());
    }
}
