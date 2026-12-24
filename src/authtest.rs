//! Anmeldung, Bremse, Teilen-Links und Speicherart: Regressionstests gegen den echten Router.

use crate::state::{AppState, Config, Peers, Proxy};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, HeaderMap, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc, time::Instant};
use tower::ServiceExt;

const PW: &str = "Testpasswort123!";

struct T {
    app: Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

struct Res {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Res {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
    /// Alle gesetzten Cookies als Cookie-Kopfzeile
    fn cookies(&self) -> String {
        self.headers.get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()?.split(';').next()).collect::<Vec<_>>().join("; ")
    }
}

async fn state(proxy: Option<Proxy>, url: &str, mode: crate::crypto::FileMode) -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        listen: "127.0.0.1:0".into(),
        data_dir: dir.path().join("data"),
        key_file: dir.path().join("key"),
        public_url: url.into(),
        secure_cookie: false,
        max_upload_bytes: 10 * 1024 * 1024,
        trust_proxy: proxy,
        ocr_languages: "deu".into(),
        encryption: Some(false),
        mirror_dir: dir.path().join("ablage"),
    };
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let vault = crate::crypto::Vault::load_or_create(&cfg.key_file).unwrap().with_mode(mode);
    let db = crate::db::open(&cfg.data_dir.join("nexoravault.db"), &vault, false).await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let state = AppState { db, cfg: Arc::new(cfg), vault, worker: Default::default(), login_attempts: Default::default(), write_lock: Default::default(), mirror: Default::default(), mail_wake: Default::default() };
    (state, dir)
}

impl T {
    async fn new() -> Self {
        let (state, _dir) = state(None, "http://127.0.0.1", crate::crypto::FileMode::Encrypted).await;
        T { app: crate::router(state.clone()), state, _dir }
    }

    async fn user(&self, name: &str, admin: bool) -> String {
        crate::auth::create_user(&self.state, name, &format!("{name}@example.org"), PW, admin).await.unwrap()
    }

    /// `ip`: Adresse der Verbindung
    async fn call(&self, ip: &str, cookie: &str, method: &str, path: &str, body: Option<Value>) -> Res {
        let form = path.starts_with("/s/");
        let mut req = Request::builder().method(method).uri(path).header("x-nv-request", "1").header(header::COOKIE, cookie);
        let body = match body {
            Some(Value::String(s)) if form => {
                req = req.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
                Body::from(format!("password={s}"))
            }
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let mut req = req.body(body).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip.parse().unwrap(), 50000)));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = axum::body::to_bytes(res.into_body(), 10 << 20).await.unwrap();
        Res { status, headers, text: String::from_utf8_lossy(&bytes).to_string() }
    }

    async fn login(&self, ip: &str, cookie: &str, name: &str, pw: &str, code: &str) -> Res {
        self.call(ip, cookie, "POST", "/api/auth/login", Some(json!({"username": name, "password": pw, "code": code}))).await
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.state.db).await.unwrap()
    }
}

fn device(cookies: &str) -> String {
    cookies.split("; ").find(|c| c.starts_with("nv_device=")).unwrap().to_string()
}

#[tokio::test]
async fn bekanntes_geraet_kommt_immer_hinein() {
    let t = T::new().await;
    let alice = t.user("alice", false).await;
    let r = t.login("203.0.113.1", "", "alice", PW, "").await;
    assert_eq!(r.status, StatusCode::OK);
    let dev = device(&r.cookies());
    // Alle Sitzungen weg (z. B. Passwort zurückgesetzt) – das Gerät bleibt bekannt
    sqlx::query("DELETE FROM sessions").execute(&t.state.db).await.unwrap();
    // Fremde raten, abwechselnd mit Benutzername und E-Mail: ein gemeinsamer Zähler
    // (die ersten 16 Fehlversuche direkt eingetragen, das Hashen dauert im Test sonst zu lange)
    let l = &t.state.login_attempts;
    for i in 0..16 {
        let ip = format!("198.51.102.{i}");
        l.enter(crate::throttle::login_nets(&ip), ("account", alice.clone()), &ip, Instant::now()).unwrap();
    }
    let mut checked = 0;
    for i in 0..10 {
        let name = if i % 2 == 0 { "alice" } else { "ALICE@example.org" };
        checked += (t.login(&format!("198.51.100.{}", i % 3), "", name, "falsch", "").await.status == StatusCode::BAD_REQUEST) as u32;
    }
    assert_eq!(checked, 4);
    assert_eq!(t.login("192.0.2.1", "", "alice", PW, "").await.status, StatusCode::TOO_MANY_REQUESTS);
    // Selbst vom Anschluss des Angreifers (falsch eingestellter Proxy: alle haben eine Adresse)
    assert_eq!(t.login("198.51.100.1", &dev, "alice", PW, "").await.status, StatusCode::OK);
    // Das Gerät hilft nicht bei anderen Konten und darf auch nicht beliebig raten
    t.user("bob", false).await;
    let key = format!("{alice}|{}", crate::crypto::sha256_hex(dev.trim_start_matches("nv_device=").as_bytes()));
    for _ in 0..9 {
        l.enter_known(&key, Instant::now()).unwrap();
    }
    assert_eq!(t.login("198.51.100.200", &dev, "bob", "falsch", "").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(t.login("198.51.100.200", &dev, "alice", "falsch", "").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(t.login("198.51.100.200", &dev, "alice", PW, "").await.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn zweiter_faktor_sperrt_den_besitzer_nicht_aus() {
    let t = T::new().await;
    let id = t.user("alice", false).await;
    let c = t.login("203.0.113.1", "", "alice", PW, "").await.cookies();
    t.call("203.0.113.1", &c, "POST", "/api/me/2fa/start", Some(json!({"password": PW}))).await;
    let code = crate::twofa::current_code(&t.state, &id, -1).await;
    let r = t.call("203.0.113.1", &c, "POST", "/api/me/2fa/enable", Some(json!({"code": code}))).await;
    let codes = r.json()["recovery_codes"].clone();
    // Dieb mit richtigem Passwort rät Codes
    let mut last = StatusCode::OK;
    for i in 0..8 {
        last = t.login("198.51.100.1", "", "alice", PW, &format!("00000{i}")).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // Neues Gerät: App-Code gerade nicht, Notfallcode schon
    let now = crate::twofa::current_code(&t.state, &id, 0).await;
    let r = t.login("192.0.2.1", "", "alice", PW, &now).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.text.contains("Notfallcode"));
    assert_eq!(t.login("192.0.2.1", "", "alice", PW, codes[0].as_str().unwrap()).await.status, StatusCode::OK);
    // Bekanntes Gerät: App-Code geht
    assert_eq!(t.login("192.0.2.99", &device(&c), "alice", PW, &now).await.status, StatusCode::OK);
    assert_eq!(t.count("SELECT COUNT(*) FROM audit_log WHERE action = 'user.2fa_guessing'").await, 1);
}

#[tokio::test]
async fn anmeldung_waehrend_passwortwechsel_gibt_keine_sitzung() {
    let t = T::new().await;
    let id = t.user("alice", false).await;
    // Alle Hash-Plätze belegen, damit die Anmeldung nach dem Lesen des alten Hashs wartet
    let app = t.app.clone();
    let held = crate::auth::tests::hold_hash_slots().await;
    let mut req = Request::post("/api/auth/login").header("x-nv-request", "1").header(header::CONTENT_TYPE, "application/json").body(Body::from(json!({"username": "alice", "password": PW}).to_string())).unwrap();
    req.extensions_mut().insert(ConnectInfo("203.0.113.1:1".parse::<SocketAddr>().unwrap()));
    let login = tokio::spawn(app.oneshot(req));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    sqlx::query("UPDATE users SET password_hash = 'neu' WHERE id = ?").bind(&id).execute(&t.state.db).await.unwrap();
    drop(held);
    assert_eq!(login.await.unwrap().unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(t.count("SELECT COUNT(*) FROM sessions").await, 0);
}

#[tokio::test]
async fn admin_sitzung_allein_reicht_nicht() {
    let t = T::new().await;
    let admin = t.user("chef", true).await;
    let bob = t.user("bob", false).await;
    let c = t.login("203.0.113.1", "", "chef", PW, "").await.cookies();
    let call = |m: &'static str, p: String, b: Value| {
        let (t, c) = (&t, &c);
        async move { t.call("203.0.113.1", c, m, &p, Some(b)).await.status }
    };
    let own = format!("/api/users/{admin}");
    let other = format!("/api/users/{bob}");
    // Eigenes Passwort und eigene 2FA nie über die Nutzerverwaltung, auch nicht mit Passwort
    assert_eq!(call("PUT", own.clone(), json!({"is_admin": true, "disabled": false, "password": "Neuespasswort1", "current_password": PW})).await, StatusCode::BAD_REQUEST);
    assert_eq!(call("PUT", own, json!({"is_admin": true, "disabled": false, "reset_two_factor": true, "current_password": PW})).await, StatusCode::BAD_REQUEST);
    for b in [json!({"is_admin": true, "disabled": false}), json!({"is_admin": false, "disabled": false, "password": "Neuespasswort1"}), json!({"is_admin": false, "disabled": false, "reset_two_factor": true})] {
        assert_eq!(call("PUT", other.clone(), b.clone()).await, StatusCode::BAD_REQUEST);
        let mut with = b;
        with["current_password"] = json!(PW);
        assert_eq!(call("PUT", other.clone(), with).await, StatusCode::OK);
    }
    let new = |pw: &str| json!({"username": "eve", "email": "", "password": "Evepasswort12", "is_admin": true, "current_password": pw});
    assert_eq!(call("POST", "/api/users".into(), new("")).await, StatusCode::BAD_REQUEST);
    assert_eq!(call("POST", "/api/users".into(), new(PW)).await, StatusCode::OK);
    // Gewöhnliche Schritte gehen wie bisher
    assert_eq!(call("PUT", other.clone(), json!({"is_admin": false, "disabled": true})).await, StatusCode::OK);
    assert_eq!(call("POST", "/api/users".into(), json!({"username": "kim", "email": "", "password": "Kimpasswort12", "is_admin": false})).await, StatusCode::OK);
    // Schlüssel: Zähler hängt am Konto, nicht an der Adresse
    assert_eq!(call("POST", "/api/admin/key".into(), json!({"password": PW})).await, StatusCode::OK);
    let mut last = StatusCode::OK;
    for i in 0..12 {
        last = t.call(&format!("198.51.100.{i}"), &c, "POST", "/api/admin/key", Some(json!({"password": "falsch"}))).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn leser_wird_nicht_still_zum_besitzer() {
    let t = T::new().await;
    t.user("chef", true).await;
    let anna = t.user("anna", false).await;
    let ben = t.user("ben", false).await;
    let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&anna).fetch_one(&t.state.db).await.unwrap();
    sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'viewer')").bind(&space).bind(&ben).execute(&t.state.db).await.unwrap();
    let c = t.login("203.0.113.1", "", "chef", PW, "").await.cookies();
    let r = t.call("203.0.113.1", &c, "DELETE", &format!("/api/users/{anna}"), None).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    assert_eq!(t.count("SELECT COUNT(*) FROM users WHERE username = 'anna'").await, 1);
    assert_eq!(t.call("203.0.113.1", &c, "DELETE", &format!("/api/users/{anna}?readonly_spaces=handover"), None).await.status, StatusCode::OK);
    let role: String = sqlx::query_scalar("SELECT role FROM space_members WHERE space_id = ? AND user_id = ?").bind(&space).bind(&ben).fetch_one(&t.state.db).await.unwrap();
    assert_eq!(role, "owner");
}

#[tokio::test]
async fn teilen_link_mit_kurzem_alten_passwort_geht_weiter_auf() {
    let t = T::new().await;
    let alice = t.user("alice", false).await;
    let c = t.login("203.0.113.1", "", "alice", PW, "").await.cookies();
    let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&alice).fetch_one(&t.state.db).await.unwrap();
    crate::documents::ingest(&t.state, &space, Some(&alice), "a.txt", vec![b'x'; 700_000], crate::documents::NewDoc { source: "upload", ..Default::default() }).await.unwrap();
    let doc: String = sqlx::query_scalar("SELECT id FROM documents").fetch_one(&t.state.db).await.unwrap();
    let new = |pw: &str| json!({"document_ids": [doc], "days": 7, "password": pw});
    assert_eq!(t.call("203.0.113.1", &c, "POST", "/api/shares", Some(new("123456"))).await.status, StatusCode::BAD_REQUEST);
    let link = t.call("203.0.113.1", &c, "POST", "/api/shares", Some(new("Steuer2026"))).await.json();
    let url = format!("/s/{}", link["token"].as_str().unwrap());
    // Link aus der Zeit, als sechs Zeichen genügten
    sqlx::query("UPDATE share_links SET password_hash = ?").bind(crate::auth::hash_password("123456").unwrap()).execute(&t.state.db).await.unwrap();
    for i in 0..20 {
        t.call(&format!("198.51.100.{}", i % 3), "", "POST", &url, Some(json!("falsch"))).await;
    }
    let r = t.call("192.0.2.1", "", "POST", &url, Some(json!("123456"))).await;
    assert!(r.text.contains("Zu viele Versuche"));
    assert_eq!(t.count("SELECT COUNT(*) FROM audit_log WHERE action = 'share.guessing'").await, 1);
    // Langsam statt gesperrt: nach der Wartezeit (hier: Zähler geleert) geht das richtige Passwort
    t.state.login_attempts.forget("link");
    let r = t.call("192.0.2.1", "", "POST", &url, Some(json!("123456"))).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    let unlocked = r.cookies();
    // Tagesgrenze steht in der Datenbank – wer schon offen hat, merkt nichts davon
    sqlx::query("UPDATE share_links SET fail_count = 500").execute(&t.state.db).await.unwrap();
    assert!(t.call("192.0.2.2", "", "POST", &url, Some(json!("123456"))).await.text.contains("Zu viele"));
    // Viele Abrufe: vollständig, alle gezählt, aber nur wenige Protokollzeilen; HEAD zählt gar nicht
    let file = format!("{url}/d/{doc}");
    for _ in 0..8 {
        let r = t.call("192.0.2.1", &unlocked, "GET", &file, None).await;
        assert_eq!((r.status, r.text.len()), (StatusCode::OK, 700_000));
        assert_eq!(t.call("192.0.2.1", &unlocked, "HEAD", &file, None).await.text.len(), 0);
    }
    assert_eq!(t.count("SELECT downloads FROM share_links").await, 8);
    assert_eq!(t.count("SELECT COUNT(*) FROM audit_log WHERE action = 'share.download'").await, 3);
}

#[tokio::test]
async fn ueberlastung_ist_kein_fehlversuch() {
    use crate::auth::tests::BUSY;
    let t = T::new().await;
    let alice = t.user("alice", false).await;
    let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&alice).fetch_one(&t.state.db).await.unwrap();
    sqlx::query("INSERT INTO share_links (id, space_id, token_hash, token_enc, title, created_at, expires_at, password_hash) VALUES ('l', ?, ?, '', 'x', '2026-01-01', '2999-01-01T00:00:00Z', ?)")
        .bind(space).bind(crate::crypto::sha256_hex(b"tok")).bind(crate::auth::hash_password(PW).unwrap()).execute(&t.state.db).await.unwrap();
    BUSY.scope((), async {
        for _ in 0..15 {
            assert_eq!(t.login("203.0.113.1", "", "alice", PW, "").await.status, StatusCode::TOO_MANY_REQUESTS);
            assert!(t.call("203.0.113.1", "", "POST", "/s/tok", Some(json!(PW))).await.text.contains("viel los"));
        }
    }).await;
    assert_eq!(t.count("SELECT fail_count FROM share_links").await, 0);
    assert_eq!(t.login("203.0.113.1", "", "alice", PW, "").await.status, StatusCode::OK);
    assert_eq!(t.call("203.0.113.1", "", "POST", "/s/tok", Some(json!(PW))).await.status, StatusCode::SEE_OTHER);
}

/// Ein IPv6-Anschluss (/56 = 256 Netze) darf die Tagesgrenze eines Links nicht allein aufbrauchen.
#[tokio::test]
async fn ein_anschluss_verbraucht_nicht_die_tagesgrenze() {
    let t = T::new().await;
    let alice = t.user("alice", false).await;
    let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&alice).fetch_one(&t.state.db).await.unwrap();
    sqlx::query("INSERT INTO share_links (id, space_id, token_hash, token_enc, title, created_at, expires_at, password_hash) VALUES ('l', ?, ?, '', 'x', '2026-01-01', '2999-01-01T00:00:00Z', 'x')")
        .bind(space).bind(crate::crypto::sha256_hex(b"tok")).execute(&t.state.db).await.unwrap();
    for i in 0..60 {
        // Kurzzeit-Zähler leeren, als läge zwischen den Versuchen viel Zeit
        for c in ["share", "share56", "share48", "link", "wait"] {
            t.state.login_attempts.forget(c);
        }
        t.call(&format!("2001:db8:1:{i:x}::1"), "", "POST", "/s/tok", Some(json!("falsch"))).await;
    }
    assert_eq!(t.count("SELECT fail_count FROM share_links").await, 20);
}

#[tokio::test]
async fn email_adressen_nicht_beliebig_durchprobieren() {
    let t = T::new().await;
    t.user("alice", false).await;
    let bob = t.user("bob", false).await;
    let c = t.login("203.0.113.1", "", "bob", PW, "").await.cookies();
    let me = |email: String| json!({"display_name": "x", "email": email, "full_name": "", "address": "", "notify_email": false});
    let mut codes = vec![];
    for i in 0..11 {
        codes.push(t.call("203.0.113.1", &c, "PUT", "/api/me", Some(me(if i % 2 == 0 { "alice@example.org".into() } else { format!("b{i}@example.org") }))).await.status);
    }
    assert_eq!(codes[0], StatusCode::CONFLICT);
    assert_eq!(codes[10], StatusCode::TOO_MANY_REQUESTS);
    // Der Rest des Profils lässt sich weiter speichern
    let mail: String = sqlx::query_scalar("SELECT email FROM users WHERE id = ?").bind(bob).fetch_one(&t.state.db).await.unwrap();
    assert_eq!(t.call("203.0.113.1", &c, "PUT", "/api/me", Some(me(mail))).await.status, StatusCode::OK);
}

#[tokio::test]
async fn client_ip_je_aufbau() {
    let ip = |s: &AppState, peer: &str, h: &[(&'static str, &str)]| {
        let mut m = HeaderMap::new();
        for (k, v) in h {
            m.append(*k, v.parse().unwrap());
        }
        crate::auth::client_ip(s, &SocketAddr::new(peer.parse().unwrap(), 1), &m)
    };
    let (mut s, _d) = state(None, "https://vault.example.com", crate::crypto::FileMode::Plain).await;
    let real = "203.0.113.7";
    // Installer: Caddy auf demselben Server setzt beide Kopfzeilen
    assert_eq!(ip(&s, "127.0.0.1", &[("x-forwarded-for", real), ("x-real-ip", real)]), real);
    // Eigener Proxy: nur eine davon, angehängt, mit Port
    assert_eq!(ip(&s, "::1", &[("x-real-ip", real)]), real);
    assert_eq!(ip(&s, "127.0.0.1", &[("x-forwarded-for", "10.0.0.1, 203.0.113.7")]), real);
    assert_eq!(ip(&s, "127.0.0.1", &[("x-forwarded-for", "203.0.113.7:4711")]), real);
    // Proxy setzt nur X-Real-IP und reicht ein erfundenes X-Forwarded-For durch: keinem glauben
    assert_eq!(ip(&s, "127.0.0.1", &[("x-forwarded-for", "1.2.3.4"), ("x-real-ip", real)]), "127.0.0.1");
    // Direkt aus dem Heimnetz oder Internet: Kopfzeilen zählen nicht
    assert_eq!(ip(&s, "192.168.1.20", &[("x-forwarded-for", "1.2.3.4")]), "192.168.1.20");
    let mut set = |peers, secret: Option<&str>| {
        let mut c = (*s.cfg).clone();
        c.trust_proxy = Some(Proxy { peers, secret: secret.map(Into::into) });
        s.cfg = Arc::new(c);
        s.clone()
    };
    // Docker mit https-Adresse: Proxy kommt über das Docker-Netz
    let d = set(Peers::Private, None);
    assert_eq!(ip(&d, "172.17.0.1", &[("x-forwarded-for", real)]), real);
    assert_eq!(ip(&d, "::ffff:172.17.0.1", &[("x-forwarded-for", real)]), real);
    assert_eq!(ip(&d, "198.51.100.1", &[("x-forwarded-for", real)]), "198.51.100.1");
    // Mit Geheimnis: nur der echte Proxy, kein anderes Programm auf dem Server
    let g = set(Peers::Loopback, Some("geheim"));
    assert_eq!(ip(&g, "127.0.0.1", &[("x-forwarded-for", real)]), "127.0.0.1");
    assert_eq!(ip(&g, "127.0.0.1", &[("x-forwarded-for", real), ("x-nv-proxy", "geheim")]), real);
    // NexoraVault hört auf der Adresse im Heimnetz: Der Proxy kommt von dort, das Geheimnis weist ihn aus
    assert_eq!(ip(&g, "192.168.1.5", &[("x-forwarded-for", real), ("x-nv-proxy", "geheim")]), real);
    assert_eq!(ip(&g, "192.168.1.5", &[("x-forwarded-for", real), ("x-nv-proxy", "falsch")]), "192.168.1.5");
    // Ausdrücklich genannte Adressen gelten weiter zusätzlich
    let n = set(Peers::Nets(vec![("10.0.0.5".parse().unwrap(), 32)]), Some("geheim"));
    assert_eq!(ip(&n, "192.168.1.5", &[("x-forwarded-for", real), ("x-nv-proxy", "geheim")]), "192.168.1.5");
}

#[tokio::test]
async fn untergeschobene_offene_datenbank() {
    let (s, _d) = state(None, "http://127.0.0.1", crate::crypto::FileMode::Plain).await;
    assert!(!crate::plain_is_genuine(&s.db, &s.vault).await);
    // Vermerk mit fremdem Schlüssel zählt nicht
    let other = crate::crypto::Vault::new([9; 32]);
    crate::confirm_plain(&s.db, &other).await.unwrap();
    assert!(!crate::plain_is_genuine(&s.db, &s.vault).await);
    // Ältere Installation: das gespeicherte SMTP-Passwort belegt die Herkunft
    let smtp = json!({"host": "x", "password": s.vault.encrypt_str("pw").unwrap()});
    sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?)").bind(smtp.to_string()).execute(&s.db).await.unwrap();
    assert!(crate::plain_is_genuine(&s.db, &s.vault).await);
    sqlx::query("DELETE FROM settings WHERE key = 'smtp'").execute(&s.db).await.unwrap();
    crate::confirm_plain(&s.db, &s.vault).await.unwrap();
    assert!(crate::plain_is_genuine(&s.db, &s.vault).await);
    // Offener Modus gibt den Schlüssel nie heraus; ein fremder Einrichtungscode gilt nicht
    let t = T { app: crate::router(s.clone()), state: s, _dir: _d };
    std::fs::write(t.state.cfg.data_dir.join("setup-code"), "AAAA-AAAA-AAAA-AAAA").unwrap();
    let setup = |code: String| t.call("127.0.0.1", "", "POST", "/api/setup", Some(json!({"username": "chef", "email": "", "password": PW, "setup_code": code})));
    assert_eq!(setup("AAAA-AAAA-AAAA-AAAA".into()).await.status, StatusCode::BAD_REQUEST);
    crate::auth::prepare_setup_code(&t.state).await.unwrap();
    let code = std::fs::read_to_string(t.state.cfg.data_dir.join("setup-code")).unwrap();
    assert_eq!(code.len(), 19);
    let r = setup(code.to_lowercase()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(t.call("127.0.0.1", &r.cookies(), "POST", "/api/admin/key", Some(json!({"password": PW}))).await.status, StatusCode::BAD_REQUEST);
}
