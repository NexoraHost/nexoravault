//! Angriffe auf die Datentrennung und die Anmeldung, gegen den echten Router (ohne Netzwerk).
//! Jeder Test steht für eine Lücke, die es einmal gab – fällt einer um, ist sie wieder offen.

use crate::state::{AppState, Config};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

struct T {
    app: Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

impl T {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config {
            listen: "127.0.0.1:0".into(),
            data_dir: dir.path().join("data"),
            key_file: dir.path().join("key"),
            public_url: "http://127.0.0.1".into(),
            secure_cookie: false,
            max_upload_bytes: 10 * 1024 * 1024,
            trust_proxy: None,
            ocr_languages: "deu".into(),
            encryption: Some(false),
            mirror_dir: dir.path().join("ablage"),
        };
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        let vault = crate::crypto::Vault::load_or_create(&cfg.key_file).unwrap().with_mode(crate::crypto::FileMode::Plain);
        let db = crate::db::open(&cfg.data_dir.join("nexoravault.db"), &vault, false).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let state = AppState {
            db,
            cfg: Arc::new(cfg),
            vault,
            worker: Default::default(),
            login_attempts: Default::default(),
            write_lock: Default::default(),
            mirror: Default::default(),
            mail_wake: Default::default(),
        };
        T { app: crate::router(state.clone()), state, _dir: dir }
    }

    /// Benutzer anlegen und anmelden; liefert (Benutzer-ID, Cookie, Privatbereich)
    async fn user(&self, name: &str) -> (String, String, String) {
        let id = crate::auth::create_user(&self.state, name, "", "Testpasswort123!", false).await.unwrap();
        let set = crate::auth::start_session(&self.state, &id, "127.0.0.1", "test").await.unwrap();
        let cookie = set.split(';').next().unwrap().to_string();
        let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&self.state.db).await.unwrap();
        (id, cookie, space)
    }

    async fn call(&self, cookie: &str, method: &str, path: &str, body: Option<Value>, extra: &[(&str, &str)]) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut req = Request::builder().method(method).uri(format!("/api{path}")).header("x-nv-request", "1").header(header::COOKIE, cookie);
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        let mut req = match body {
            Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = axum::body::to_bytes(res.into_body(), 10 * 1024 * 1024).await.unwrap();
        (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn doc(&self, space: &str, owner: &str, name: &str, data: &[u8]) -> String {
        crate::documents::ingest(&self.state, space, Some(owner), name, data.to_vec(), crate::documents::NewDoc { source: "upload", ..Default::default() }).await.unwrap();
        sqlx::query_scalar("SELECT id FROM documents WHERE space_id = ? ORDER BY added_at DESC, id DESC LIMIT 1").bind(space).fetch_one(&self.state.db).await.unwrap()
    }
}

fn names(meta: &Value) -> Vec<String> {
    ["tags", "correspondents"].iter().flat_map(|k| meta[*k].as_array().cloned().unwrap_or_default()).filter_map(|x| x["name"].as_str().map(String::from)).collect()
}

#[tokio::test]
async fn fremde_bereiche_bleiben_getrennt() {
    let t = T::new().await;
    let (alice, a_cookie, a_priv) = t.user("alice").await;
    let (mallory, m_cookie, _) = t.user("mallory").await;
    let (s, _, x) = t.call(&m_cookie, "POST", "/spaces", Some(json!({"name": "Falle"})), &[]).await;
    assert_eq!(s, StatusCode::OK);
    let trap = x["id"].as_str().unwrap().to_string();

    // Alice ungefragt zur Besitzerin machen und selbst nur noch Bearbeiter bleiben
    assert_eq!(t.call(&m_cookie, "PUT", &format!("/spaces/{trap}/members/{alice}"), Some(json!({"role": "owner"})), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&m_cookie, "PUT", &format!("/spaces/{trap}/members/{mallory}"), Some(json!({"role": "editor"})), &[]).await.0, StatusCode::OK);

    // Alices private Absender und Tags dürfen nicht in den Fallen-Bereich fließen
    t.call(&a_cookie, "POST", &format!("/spaces/{a_priv}/correspondents"), Some(json!({"name": "Dr. Geheim Psychotherapie"})), &[]).await;
    t.call(&a_cookie, "POST", &format!("/spaces/{a_priv}/tags"), Some(json!({"name": "Schulden"})), &[]).await;
    let seen = names(&t.call(&m_cookie, "GET", &format!("/spaces/{trap}/meta"), None, &[]).await.2);
    assert!(!seen.iter().any(|n| n.contains("Geheim") || n == "Schulden"), "{seen:?}");

    // … und Mallorys Einträge nicht in Alices Privatbereich
    t.call(&m_cookie, "POST", &format!("/spaces/{trap}/tags"), Some(json!({"name": "Spam-Tag"})), &[]).await;
    t.call(&m_cookie, "POST", &format!("/spaces/{trap}/correspondents"), Some(json!({"name": "Spam GmbH"})), &[]).await;
    let own = names(&t.call(&a_cookie, "GET", &format!("/spaces/{a_priv}/meta"), None, &[]).await.2);
    assert!(!own.iter().any(|n| n.starts_with("Spam")), "{own:?}");

    // Fremde Dokumente: nicht lesbar, nicht änderbar, Hinweise nicht abschaltbar
    let doc = t.doc(&a_priv, &alice, "brief.txt", b"Vertraulicher Brief").await;
    assert_eq!(t.call(&m_cookie, "GET", &format!("/documents/{doc}"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m_cookie, "GET", &format!("/documents/{doc}/file"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m_cookie, "GET", &format!("/documents/{doc}/contract-draft"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m_cookie, "DELETE", &format!("/documents/{doc}"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m_cookie, "POST", "/notices/dismiss", Some(json!({"key": format!("contract:{doc}"), "space_id": trap})), &[]).await.0, StatusCode::NOT_FOUND);
    let list = t.call(&m_cookie, "GET", "/documents?per_page=100", None, &[]).await.2;
    assert!(list["items"].as_array().unwrap().iter().all(|d| d["id"] != json!(doc)));
}

#[tokio::test]
async fn eigene_tags_gelten_in_allen_eigenen_bereichen() {
    let t = T::new().await;
    let (_, c, p1) = t.user("paul").await;
    let p2 = t.call(&c, "POST", "/spaces", Some(json!({"name": "Zweiter"})), &[]).await.2["id"].as_str().unwrap().to_string();
    t.call(&c, "POST", &format!("/spaces/{p1}/tags"), Some(json!({"name": "Steuer"})), &[]).await;
    assert!(names(&t.call(&c, "GET", &format!("/spaces/{p2}/meta"), None, &[]).await.2).contains(&"Steuer".to_string()));
}

#[tokio::test]
async fn hochgeladene_skripte_werden_nicht_als_skript_ausgeliefert() {
    let t = T::new().await;
    let (id, c, space) = t.user("alice").await;
    let doc = t.doc(&space, &id, "evil.js", b"alert(document.cookie)").await;
    let (s, h, _) = t.call(&c, "GET", &format!("/documents/{doc}/file"), None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h.get(header::CONTENT_TYPE).unwrap(), "application/octet-stream");
    assert!(h.get(header::CONTENT_DISPOSITION).unwrap().to_str().unwrap().starts_with("attachment"));
}

#[tokio::test]
async fn fremde_email_adresse_ist_gesperrt() {
    let t = T::new().await;
    let (_, a, _) = t.user("alice").await;
    let (_, m, _) = t.user("mallory").await;
    let me = |email: &str| json!({"display_name": "x", "email": email, "full_name": "", "address": "", "notify_email": false});
    assert_eq!(t.call(&a, "PUT", "/me", Some(me("alice@example.org")), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&m, "PUT", "/me", Some(me("ALICE@example.org")), &[]).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn passwort_raten_wird_gebremst() {
    let t = T::new().await;
    let (_, c, _) = t.user("alice").await;
    // Mit fremder Sitzung das aktuelle Passwort durchprobieren
    let mut last = StatusCode::OK;
    for i in 0..12 {
        last = t.call(&c, "PUT", "/me/password", Some(json!({"current": format!("falsch-{i}-xxxx"), "new": "Neuespasswort123!"})), &[]).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // Anmeldung durchprobieren – auch mit gefälschtem X-Real-IP (Verbindung von localhost = Proxy)
    let mut last = StatusCode::OK;
    for i in 0..12 {
        let fake = format!("10.0.0.{i}");
        last = t.call("", "POST", "/auth/login", Some(json!({"username": format!("bob{i}"), "password": "x"})), &[("x-real-ip", fake.as_str()), ("x-forwarded-for", "203.0.113.7")]).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn ohne_csrf_header_wird_nichts_geaendert() {
    let t = T::new().await;
    let (_, c, _) = t.user("alice").await;
    let mut req = Request::builder().method("POST").uri("/api/spaces").header(header::COOKIE, c).header(header::CONTENT_TYPE, "application/json").body(Body::from(r#"{"name":"x"}"#)).unwrap();
    req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
    assert_eq!(t.app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}
