//! Netzwerkseite des Webservers: begrenzt, wie viele Verbindungen offen sind und wie lange jemand
//! mit einer Anfrage oder Antwort trödeln darf. Ohne das könnte ein Fremder den Dienst mit
//! angefangenen Anfragen lahmlegen, ganz ohne Konto.

use crate::{
    auth::client_ip,
    state::{AppState, Peers},
    throttle,
};
use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json, Router,
};
use futures_util::StreamExt;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    collections::HashMap,
    future::Future,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, LazyLock, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::{watch, Semaphore},
};
use tower::ServiceExt;

/// Zeit für die Kopfzeilen, zugleich Leerlauf zwischen zwei Anfragen. Länger als bei Caddy (2 min),
/// Traefik und nginx: So schließt immer der Proxy zuerst, und keine Anfrage geht verloren.
const HEADER_TIMEOUT: Duration = Duration::from_secs(130);
/// So lange darf vom Anfrage-Inhalt gar nichts ankommen …
const IDLE: Duration = Duration::from_secs(120);
/// … und so lange die Antwort stocken. Länger, weil das System erst nach einem größeren Stück wieder
/// Platz meldet: Bei langsamen Handys liegen dazwischen Minuten, obwohl ständig Daten fließen.
const WRITE_IDLE: Duration = Duration::from_secs(300);
/// Sendepuffer zu Proxy und Heimnetz. Von selbst wächst er dort auf mehrere MB, und genauso lange
/// sähe eine langsame Übertragung wie eine stockende aus.
const LOCAL_SNDBUF: libc::c_int = 256 * 1024;
/// Nach dieser Anlaufzeit müssen es im Schnitt mindestens so viele Bytes je Sekunde sein.
const GRACE: Duration = Duration::from_secs(60);
const MIN_RATE: u64 = 1024;
const MAX_CONNECTIONS: usize = 2048;
/// Je Anschluss aus dem Internet (Heimnetz und ausdrücklich genannte Proxys sind ausgenommen)
const MAX_PER_NET: usize = 128;
/// Gleichzeitige Anfragen mit Inhalt (Formulare, Uploads) je Anschluss aus dem Internet
const MAX_BODIES_PER_NET: usize = 64;

/// Wartezeit auf die Gegenseite – die eigene Rechenzeit zählt nicht mit.
struct Patience {
    idle: Duration,
    grace: Duration,
    waited: Duration,
    bytes: u64,
}

impl Default for Patience {
    fn default() -> Self {
        Self { idle: IDLE, grace: GRACE, waited: Duration::ZERO, bytes: 0 }
    }
}

impl Patience {
    fn left(&self) -> Duration {
        (self.grace + Duration::from_secs(self.bytes / MIN_RATE)).saturating_sub(self.waited).min(self.idle)
    }
}

/// Öffentliche Adresse (nicht Heimnetz, nicht dieser Rechner)?
fn is_public(ip: IpAddr) -> bool {
    !crate::state::is_private(ip)
}

/// Zählt, was je Anschluss gerade offen ist; beim Fallenlassen wieder frei.
type Counts = Mutex<HashMap<String, usize>>;
struct Slot(&'static Counts, String);

fn slot(counts: &'static Counts, ip: IpAddr, max: usize) -> Option<Slot> {
    let key = throttle::net(&ip.to_string());
    let mut m = counts.lock().unwrap_or_else(|e| e.into_inner());
    let n = m.entry(key.clone()).or_default();
    if *n >= max {
        return None;
    }
    *n += 1;
    Some(Slot(counts, key))
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.1);
            }
        }
    }
}

static CONNECTIONS: LazyLock<Counts> = LazyLock::new(Default::default);
static BODIES: LazyLock<Counts> = LazyLock::new(Default::default);

/// Anfrage-Inhalt nur annehmen, solange er zügig ankommt.
pub async fn body_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    use axum::body::HttpBody;
    if req.body().is_end_stream() {
        return next.run(req).await;
    }
    let ip = req.extensions().get::<ConnectInfo<SocketAddr>>().and_then(|c| client_ip(&state, &c.0, req.headers()).parse::<IpAddr>().ok());
    let _slot = match ip.filter(|ip| is_public(*ip)) {
        Some(ip) => match slot(&BODIES, ip, MAX_BODIES_PER_NET) {
            Some(s) => Some(s),
            None => return (StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({"error": "Zu viele Anfragen gleichzeitig. Warte kurz und versuche es dann noch einmal."}))).into_response(),
        },
        None => None,
    };
    next.run(req.map(|b| timed(b, Patience::default()))).await
}

fn timed(body: Body, patience: Patience) -> Body {
    crate::gate::stream_body(futures_util::stream::unfold(Some((body.into_data_stream(), patience)), |st| async move {
        let (mut stream, mut p) = st?;
        let start = Instant::now();
        match tokio::time::timeout(p.left(), stream.next()).await {
            Ok(Some(Ok(data))) => {
                p.waited += start.elapsed();
                p.bytes += data.len() as u64;
                Some((Ok(data), Some((stream, p))))
            }
            Ok(Some(Err(e))) => Some((Err(io::Error::other(e)), None)),
            Ok(None) => None,
            Err(_) => Some((Err(io::Error::from(io::ErrorKind::TimedOut)), None)),
        }
    }))
}

/// Verbindung, die abbricht, wenn die Gegenseite die Antwort nicht abnimmt.
struct Guarded<T> {
    io: T,
    patience: Patience,
    blocked: Option<Instant>,
    sleep: Pin<Box<tokio::time::Sleep>>,
}

impl<T> Guarded<T> {
    fn new(io: T) -> Self {
        Self { io, patience: Patience { idle: WRITE_IDLE, ..Default::default() }, blocked: None, sleep: Box::pin(tokio::time::sleep(WRITE_IDLE)) }
    }

    fn watch<R>(&mut self, cx: &mut Context<'_>, res: Poll<io::Result<R>>, bytes: impl Fn(&R) -> usize) -> Poll<io::Result<R>> {
        match res {
            Poll::Ready(r) => {
                if let Some(since) = self.blocked.take() {
                    self.patience.waited += since.elapsed();
                }
                if let Ok(r) = &r {
                    self.patience.bytes += bytes(r) as u64;
                }
                Poll::Ready(r)
            }
            Poll::Pending => {
                if self.blocked.is_none() {
                    self.blocked = Some(Instant::now());
                    let left = self.patience.left();
                    self.sleep.as_mut().reset(tokio::time::Instant::now() + left);
                }
                match self.sleep.as_mut().poll(cx) {
                    Poll::Ready(()) => Poll::Ready(Err(io::ErrorKind::TimedOut.into())),
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Guarded<T> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Guarded<T> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.io).poll_write(cx, buf);
        self.watch(cx, r, |n| *n)
    }
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.io).poll_write_vectored(cx, bufs);
        self.watch(cx, r, |n| *n)
    }
    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// Erlaubte offene Dateien anheben (systemd und Docker geben oft nur 1024 vor); liefert die Grenze.
fn raise_nofile() -> usize {
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) != 0 {
            return 1024;
        }
        let want = l.rlim_max.min(8192);
        if l.rlim_cur < want {
            let new = libc::rlimit { rlim_cur: want, rlim_max: l.rlim_max };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &new) == 0 {
                l.rlim_cur = want;
            }
        }
    }
    usize::try_from(l.rlim_cur).unwrap_or(usize::MAX)
}

/// Sendepuffer fest einstellen. Nur für kurze Wege: Übers Internet würde das große Downloads bremsen.
fn limit_sndbuf(stream: &TcpStream) {
    use std::os::fd::AsRawFd;
    let size = LOCAL_SNDBUF;
    let len = std::mem::size_of_val(&size) as libc::socklen_t;
    // Klappt es nicht, gilt eben der Puffer des Systems
    unsafe { libc::setsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_SNDBUF, std::ptr::from_ref(&size).cast(), len) };
}

/// Gilt für diese Gegenstelle die Grenze je Anschluss? Nicht für einen Proxy auf einem anderen Server,
/// dessen Adresse in NV_TRUST_PROXY steht: Über ihn kommen alle Besucher. `true` (jeder) reicht dafür
/// nicht, sonst gäbe es gar keine Grenze mehr.
fn limited(ip: IpAddr, proxies: Option<&Peers>) -> bool {
    is_public(ip) && !proxies.is_some_and(|p| matches!(p, Peers::Nets(_)) && p.contains(ip))
}

/// Nimmt Verbindungen an, bis `shutdown` fertig ist; laufende Anfragen werden noch beendet.
pub async fn run(listener: tokio::net::TcpListener, app: Router, proxies: Option<Peers>, shutdown: impl Future<Output = ()>) {
    // Die Hälfte bleibt für Dateien, Datenbank und Mail
    let slots = Arc::new(Semaphore::new((raise_nofile() / 2).clamp(64, MAX_CONNECTIONS)));
    let (stop, stopped) = watch::channel(false);
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        // Voll: Neue warten in der Warteschlange des Systems, bis eine Verbindung frei wird
        let next = async {
            let permit = slots.clone().acquire_owned().await;
            (permit, listener.accept().await)
        };
        let (permit, res) = tokio::select! {
            x = next => x,
            _ = &mut shutdown => break,
        };
        let (stream, peer) = match res {
            Ok(x) => x,
            Err(e) => {
                if !matches!(e.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused) {
                    tracing::error!("Verbindung nicht angenommen: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                continue;
            }
        };
        let ip = peer.ip().to_canonical();
        if !is_public(ip) {
            limit_sndbuf(&stream);
        }
        let mine = if limited(ip, proxies.as_ref()) {
            match slot(&CONNECTIONS, ip, MAX_PER_NET) {
                Some(s) => Some(s),
                None => continue, // schließt die Verbindung
            }
        } else {
            None
        };
        let (app, mut stopped) = (app.clone(), stopped.clone());
        tokio::spawn(async move {
            let _slots = (permit, mine);
            connection(stream, peer, app, &mut stopped).await;
        });
    }
    drop((listener, stopped));
    let _ = stop.send(true);
    // Erst fertig, wenn keine Verbindung mehr zuhört
    stop.closed().await;
}

async fn connection(stream: TcpStream, peer: SocketAddr, app: Router, stopped: &mut watch::Receiver<bool>) {
    let service = app.map_request(move |mut req: hyper::Request<hyper::body::Incoming>| {
        req.extensions_mut().insert(ConnectInfo(peer));
        req.map(Body::new)
    });
    let conn = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .max_buf_size(64 * 1024)
        .serve_connection(TokioIo::new(Guarded::new(stream)), hyper_util::service::TowerToHyperService::new(service));
    let mut conn = std::pin::pin!(conn);
    tokio::select! {
        _ = conn.as_mut() => return,
        _ = stopped.wait_for(|s| *s) => conn.as_mut().graceful_shutdown(),
    }
    let _ = conn.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn echter_server_antwortet_und_beendet_sich() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let app = Router::new().route("/", axum::routing::post(|ConnectInfo(a): ConnectInfo<SocketAddr>, b: String| async move { format!("{} {b}", a.ip()) }));
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(run(l, app, None, async { rx.await.unwrap_or(()) }));
        let mut c = TcpStream::connect(addr).await.unwrap();
        for _ in 0..2 {
            // zwei Anfragen über dieselbe Verbindung
            c.write_all(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nhall").await.unwrap();
            let mut buf = vec![0u8; 1024];
            let n = c.read(&mut buf).await.unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).ends_with("127.0.0.1 hall"));
        }
        tx.send(()).unwrap();
        // Die offene, untätige Verbindung hält das Beenden nicht auf
        tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn stockende_uebertragung_wird_beendet() {
        let short = || Patience { grace: Duration::from_millis(100), ..Default::default() };
        // Inhalt, der nach dem ersten Stück ausbleibt
        let s = futures_util::stream::iter([Ok::<_, io::Error>(bytes::Bytes::from_static(b"{"))]).chain(futures_util::stream::pending());
        let r = tokio::time::timeout(Duration::from_secs(20), axum::body::to_bytes(timed(Body::from_stream(s), short()), 1000)).await;
        assert!(r.expect("muss von selbst enden").is_err());
        // Gegenseite nimmt die Antwort nicht ab
        let (a, _b) = tokio::io::duplex(16);
        let mut g = Guarded::new(a);
        g.patience = short();
        let r = tokio::time::timeout(Duration::from_secs(20), g.write_all(&[0u8; 100])).await;
        assert_eq!(r.expect("muss von selbst enden").unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    /// Eine langsame Gegenstelle nimmt ständig etwas ab – dann muss sich auch der Absender oft genug
    /// rühren können. Mit dem mitwachsenden Puffer des Systems vergingen dazwischen 1 bis 2 MB.
    #[tokio::test]
    async fn langsamer_empfaenger_gilt_nicht_als_stockend() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut c = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        let (s, _) = l.accept().await.unwrap();
        limit_sndbuf(&s);
        let chunk = vec![0u8; 64 * 1024];
        let fill = || while s.try_write(&chunk).is_ok() {};
        let (mut buf, mut since, mut worst) = (vec![0u8; 32 * 1024], 0, 0);
        for _ in 0..400 {
            fill();
            since += c.read(&mut buf).await.unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
            if s.try_write(&chunk).is_ok() {
                worst = worst.max(since);
                since = 0;
            }
        }
        worst = worst.max(since);
        // Reicht für unter 3 KB/s
        assert!(worst < 800 * 1024, "{worst} Bytes ohne Fortschritt");
        assert_eq!(Guarded::new(tokio::io::empty()).patience.left(), GRACE);
        let p = Patience { idle: WRITE_IDLE, bytes: 10 << 20, ..Default::default() };
        assert_eq!(p.left(), WRITE_IDLE);
    }

    #[test]
    fn genannter_proxy_ist_ausgenommen() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let named = Peers::Nets(vec![(ip("203.0.113.9"), 32)]);
        assert!(!limited(ip("203.0.113.9"), Some(&named)) && limited(ip("203.0.113.10"), Some(&named)));
        assert!(limited(ip("203.0.113.9"), Some(&Peers::All)) && limited(ip("203.0.113.9"), None));
        assert!(!limited(ip("192.168.1.5"), None));
    }

    #[test]
    fn plaetze_je_anschluss() {
        static C: LazyLock<Counts> = LazyLock::new(Default::default);
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let held: Vec<_> = (0..5).filter_map(|i| slot(&C, ip(&format!("2001:db8::{i}")), 3)).collect();
        assert_eq!(held.len(), 3);
        assert!(slot(&C, ip("2001:db8:0:1::1"), 3).is_some());
        drop(held);
        assert!(C.lock().unwrap().is_empty());
        assert!(!is_public(ip("192.168.1.5")) && !is_public(ip("::1")) && is_public(ip("9.9.9.9")));
    }
}
