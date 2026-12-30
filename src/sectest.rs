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

#[tokio::test]
async fn papierkorb_versteckt_und_stellt_wieder_her() {
    let t = T::new().await;
    let (alice, a_cookie, a_priv) = t.user("alice").await;
    let (_, m_cookie, _) = t.user("mallory").await;
    let doc = t.doc(&a_priv, &alice, "rechnung.txt", b"Rechnung Nummer 4711").await;
    let in_list = |v: &Value| v["items"].as_array().unwrap().iter().any(|d| d["id"] == json!(doc));

    // Löschen → weg aus Liste und Zugriff, aber im eigenen Papierkorb
    assert_eq!(t.call(&a_cookie, "DELETE", &format!("/documents/{doc}"), None, &[]).await.0, StatusCode::OK);
    assert!(!in_list(&t.call(&a_cookie, "GET", "/documents?per_page=100", None, &[]).await.2));
    assert!(!in_list(&t.call(&a_cookie, "GET", "/documents?per_page=100&q=4711", None, &[]).await.2));
    assert_eq!(t.call(&a_cookie, "GET", &format!("/documents/{doc}/file"), None, &[]).await.0, StatusCode::NOT_FOUND);
    let trash = t.call(&a_cookie, "GET", "/trash", None, &[]).await.2;
    assert!(trash.as_array().unwrap().iter().any(|d| d["id"] == json!(doc)), "{trash}");

    // Fremde sehen den Papierkorb nicht und können nichts wiederherstellen oder löschen
    assert!(t.call(&m_cookie, "GET", "/trash", None, &[]).await.2.as_array().unwrap().is_empty());
    assert_eq!(t.call(&m_cookie, "POST", &format!("/trash/{doc}/restore"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m_cookie, "DELETE", &format!("/trash/{doc}"), None, &[]).await.0, StatusCode::NOT_FOUND);

    // Gleiche Datei neu hochladen geht; Wiederherstellen meldet dann den Doppelgänger
    let again = t.doc(&a_priv, &alice, "rechnung.txt", b"Rechnung Nummer 4711").await;
    assert_ne!(again, doc);
    assert_eq!(t.call(&a_cookie, "POST", &format!("/trash/{doc}/restore"), None, &[]).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.call(&a_cookie, "DELETE", &format!("/documents/{again}"), None, &[]).await.0, StatusCode::OK);
    // Zweimal dieselbe Datei im Papierkorb: die ältere wird ersetzt
    let trash = t.call(&a_cookie, "GET", "/trash", None, &[]).await.2;
    assert_eq!(trash.as_array().unwrap().len(), 1, "{trash}");

    // Wiederherstellen → wieder in der Liste und lesbar
    assert_eq!(t.call(&a_cookie, "POST", &format!("/trash/{again}/restore"), None, &[]).await.0, StatusCode::OK);
    assert!(t.call(&a_cookie, "GET", "/documents?per_page=100", None, &[]).await.2["items"].as_array().unwrap().iter().any(|d| d["id"] == json!(again)));
    assert_eq!(t.call(&a_cookie, "GET", &format!("/documents/{again}/file"), None, &[]).await.0, StatusCode::OK);

    // Endgültig löschen entfernt auch die Datei
    assert_eq!(t.call(&a_cookie, "DELETE", &format!("/documents/{again}"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&a_cookie, "POST", "/trash/empty", None, &[]).await.0, StatusCode::OK);
    assert!(t.call(&a_cookie, "GET", "/trash", None, &[]).await.2.as_array().unwrap().is_empty());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM documents").fetch_one(&t.state.db).await.unwrap();
    assert_eq!(left, 0);
    assert!(crate::storage::path(&t.state, &again, crate::storage::Variant::Original).map(|p| !p.exists()).unwrap_or(true));
}

#[tokio::test]
async fn aufraeumen_entfernt_private_kopien_aus_geteilten_bereichen() {
    let t = T::new().await;
    let (alice, a_cookie, a_priv) = t.user("alice").await;
    let (bob, _, _) = t.user("bob").await;
    let fam = t.call(&a_cookie, "POST", "/spaces", Some(json!({"name": "Familie"})), &[]).await.2["id"].as_str().unwrap().to_string();
    assert_eq!(t.call(&a_cookie, "PUT", &format!("/spaces/{fam}/members/{bob}"), Some(json!({"role": "editor"})), &[]).await.0, StatusCode::OK);
    let db = &t.state.db;
    let add = |space: &str, name: &str, id: &str| {
        sqlx::query("INSERT INTO correspondents (id, space_id, name, match_algo, match_text, match_insensitive) VALUES (?, ?, ?, 'any', 'x', 1)")
            .bind(id.to_string())
            .bind(space.to_string())
            .bind(name.to_string())
    };
    // Original privat, später kopiert in „Familie“ (so wie 0015 es tat)
    add(&a_priv, "Dr. Geheim", "orig").execute(db).await.unwrap();
    add(&fam, "Dr. Geheim", "copy").execute(db).await.unwrap();
    // Kopie, die inzwischen benutzt wird → bleibt
    add(&a_priv, "Hausarzt", "orig2").execute(db).await.unwrap();
    add(&fam, "Hausarzt", "used").execute(db).await.unwrap();
    let doc = t.doc(&fam, &alice, "a.txt", b"Befund").await;
    sqlx::query("UPDATE documents SET correspondent_id = 'used' WHERE id = ?").bind(&doc).execute(db).await.unwrap();
    // In „Familie“ zuerst angelegt (älter) → bleibt
    add(&fam, "Stadtwerke", "famfirst").execute(db).await.unwrap();
    add(&a_priv, "Stadtwerke", "privcopy").execute(db).await.unwrap();

    sqlx::raw_sql(include_str!("../migrations/0017_private_names_cleanup.sql")).execute(db).await.unwrap();

    let left: Vec<String> = sqlx::query_scalar("SELECT id FROM correspondents ORDER BY id").fetch_all(db).await.unwrap();
    assert_eq!(left, vec!["famfirst", "orig", "orig2", "privcopy", "used"]);
}

impl T {
    /// Öffentlicher Abruf ohne Anmeldung: (Status, Header, Text)
    async fn raw(&self, method: &str, path: &str, cookie: Option<&str>, form: Option<&str>) -> (StatusCode, axum::http::HeaderMap, String) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let mut req = match form {
            Some(f) => req.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(Body::from(f.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo("203.0.113.9:50000".parse::<SocketAddr>().unwrap()));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = axum::body::to_bytes(res.into_body(), 10 * 1024 * 1024).await.unwrap();
        (status, headers, String::from_utf8_lossy(&bytes).to_string())
    }
}

#[tokio::test]
async fn teilen_links_nur_was_geteilt_wurde() {
    let t = T::new().await;
    let (alice, a_cookie, a_priv) = t.user("alice").await;
    let (_, m_cookie, _) = t.user("mallory").await;
    let shared = t.doc(&a_priv, &alice, "lohnsteuer.txt", b"Lohnsteuerbescheinigung 2026").await;
    let secret = t.doc(&a_priv, &alice, "tagebuch.txt", b"Geheimes Tagebuch").await;

    // Fremde dürfen fremde Dokumente nicht teilen
    assert_eq!(t.call(&m_cookie, "POST", "/shares", Some(json!({"document_ids": [shared], "days": 7})), &[]).await.0, StatusCode::NOT_FOUND);

    let (s, _, link) = t.call(&a_cookie, "POST", "/shares", Some(json!({"document_ids": [shared], "days": 7})), &[]).await;
    assert_eq!(s, StatusCode::OK, "{link}");
    let token = link["token"].as_str().unwrap().to_string();
    let id = link["id"].as_str().unwrap().to_string();

    // Ohne Anmeldung: Seite und Datei abrufbar, anderes Dokument nicht
    let (s, _, html) = t.raw("GET", &format!("/s/{token}"), None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("lohnsteuer") && !html.contains("tagebuch"), "{html}");
    let (s, _, body) = t.raw("GET", &format!("/s/{token}/d/{shared}?download=1"), None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, "Lohnsteuerbescheinigung 2026");
    assert_eq!(t.raw("GET", &format!("/s/{token}/d/{secret}"), None, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.raw("GET", "/s/falsch", None, None).await.0, StatusCode::NOT_FOUND);

    // Zähler, und nur Alice sieht/beendet den Link
    let mine = t.call(&a_cookie, "GET", &format!("/shares?document={shared}"), None, &[]).await.2;
    assert_eq!(mine[0]["downloads"], json!(1));
    assert_eq!(mine[0]["token"], json!(token));
    assert!(t.call(&m_cookie, "GET", "/shares", None, &[]).await.2.as_array().unwrap().is_empty());
    assert_eq!(t.call(&m_cookie, "DELETE", &format!("/shares/{id}"), None, &[]).await.0, StatusCode::NOT_FOUND);

    // Im Papierkorb: nicht mehr abrufbar
    t.call(&a_cookie, "DELETE", &format!("/documents/{shared}"), None, &[]).await;
    assert_eq!(t.raw("GET", &format!("/s/{token}/d/{shared}"), None, None).await.0, StatusCode::NOT_FOUND);
    t.call(&a_cookie, "POST", &format!("/trash/{shared}/restore"), None, &[]).await;

    // Abgelaufen → 410
    sqlx::query("UPDATE share_links SET expires_at = '2000-01-01T00:00:00Z' WHERE id = ?").bind(&id).execute(&t.state.db).await.unwrap();
    assert_eq!(t.raw("GET", &format!("/s/{token}/d/{shared}"), None, None).await.0, StatusCode::GONE);

    // Mit Passwort: erst nach Eingabe
    let link = t.call(&a_cookie, "POST", "/shares", Some(json!({"document_ids": [shared], "days": 1, "password": "Steuer2026"})), &[]).await.2;
    let token = link["token"].as_str().unwrap().to_string();
    let (_, _, html) = t.raw("GET", &format!("/s/{token}"), None, None).await;
    assert!(html.contains("Passwort") && !html.contains("lohnsteuer.txt"));
    assert_eq!(t.raw("GET", &format!("/s/{token}/d/{shared}"), None, None).await.0, StatusCode::SEE_OTHER);
    let (_, _, html) = t.raw("POST", &format!("/s/{token}"), None, Some("password=falsch")).await;
    assert!(html.contains("stimmt nicht"));
    let (s, h, _) = t.raw("POST", &format!("/s/{token}"), None, Some("password=Steuer2026")).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let cookie = h.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
    let (s, _, body) = t.raw("GET", &format!("/s/{token}/d/{shared}"), Some(&cookie), None).await;
    assert_eq!((s, body.as_str()), (StatusCode::OK, "Lohnsteuerbescheinigung 2026"));
}

#[tokio::test]
async fn pdfa_einstellung_und_umwandeln_nur_fuer_admins() {
    let t = T::new().await;
    let (admin, a_cookie, _) = t.user("admin").await;
    let (u_id, u_cookie, u_priv) = t.user("ute").await;
    sqlx::query("UPDATE users SET is_admin = 1 WHERE id = ?").bind(&admin).execute(&t.state.db).await.unwrap();
    let doc = t.doc(&u_priv, &u_id, "scan.pdf", b"%PDF-1.4 kein echtes PDF").await;
    sqlx::query("UPDATE documents SET status = 'done', needs_ocr = 0 WHERE id = ?").bind(&doc).execute(&t.state.db).await.unwrap();

    // Standard: an, wie bei Paperless; offene Dokumente werden gezählt
    let (s, _, info) = t.call(&u_cookie, "GET", "/settings/features", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(info["features"]["pdfa"], json!(true));
    assert_eq!(info["pdfa"]["open"], json!(1));

    // Nur Administratoren dürfen alles umwandeln lassen
    assert_eq!(t.call(&u_cookie, "POST", "/settings/pdfa/convert", None, &[]).await.0, StatusCode::FORBIDDEN);
    let (s, _, r) = t.call(&a_cookie, "POST", "/settings/pdfa/convert", None, &[]).await;
    if crate::process::tools().ocrmypdf {
        assert_eq!(s, StatusCode::OK, "{r}");
        assert_eq!(r["queued"], json!(1));
    } else {
        assert_eq!(s, StatusCode::BAD_REQUEST, "{r}");
    }
}

#[tokio::test]
async fn automatische_titel_nur_fuer_nichtssagende_und_zuruecknehmbar() {
    let t = T::new().await;
    let (admin, a_cookie, a_priv) = t.user("admin").await;
    let (u_id, u_cookie, u_priv) = t.user("ute").await;
    let (_m_id, m_cookie, _) = t.user("mallory").await;
    sqlx::query("UPDATE users SET is_admin = 1 WHERE id = ?").bind(&admin).execute(&t.state.db).await.unwrap();
    let letter = "Vodafone GmbH · Ferdinand-Braun-Platz 1 · 40549 Düsseldorf\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nDüsseldorf, 03.12.2026\nKundennummer 112233445\n\nIhre Rechnung für Dezember 2026\n\nSehr geehrter Herr Muster,\nGesamtbetrag 39,99 €";
    let scan = t.doc(&u_priv, &u_id, "scan_0001.pdf", b"%PDF-1.4 a").await;
    let named = t.doc(&u_priv, &u_id, "Mietvertrag Wohnung.pdf", b"%PDF-1.4 b").await;
    for d in [&scan, &named] {
        sqlx::query("UPDATE documents SET status = 'done', content = ?, doc_date = '2026-12-03' WHERE id = ?").bind(letter).bind(d).execute(&t.state.db).await.unwrap();
    }

    // Vorschau und Anwenden nur für Administratoren; nur der nichtssagende Titel wird ersetzt
    assert_eq!(t.call(&u_cookie, "GET", "/settings/titles/preview", None, &[]).await.0, StatusCode::FORBIDDEN);
    assert_eq!(t.call(&u_cookie, "POST", "/settings/titles/apply", Some(json!({})), &[]).await.0, StatusCode::FORBIDDEN);
    let (s, _, p) = t.call(&a_cookie, "GET", "/settings/titles/preview", None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{p}");
    // Fremde Bereiche: nur die Anzahl, keine Titel
    assert_eq!((&p["total"], &p["others"], &p["items"]), (&json!(1), &json!(1), &json!([])), "{p}");
    // In den eigenen Bereichen sieht er jeden Vorschlag
    let own = t.doc(&a_priv, &admin, "scan_0001.pdf", b"%PDF-1.4 admin").await;
    sqlx::query("UPDATE documents SET status = 'done', content = ?, doc_date = '2026-12-03' WHERE id = ?").bind(letter).bind(&own).execute(&t.state.db).await.unwrap();
    let (_, _, p) = t.call(&a_cookie, "GET", "/settings/titles/preview", None, &[]).await;
    assert_eq!((&p["total"], &p["others"]), (&json!(2), &json!(1)), "{p}");
    assert_eq!(p["items"].as_array().unwrap().len(), 1, "{p}");
    assert_eq!(p["items"][0]["id"], json!(own));
    let new = p["items"][0]["new"].as_str().unwrap().to_string();
    // Ausgewählte übernehmen lässt fremde Bereiche in Ruhe
    let (_, _, r) = t.call(&a_cookie, "POST", "/settings/titles/apply", Some(json!({"ids": [own]})), &[]).await;
    assert_eq!(r["changed"], json!(1));
    assert!(new.contains("Vodafone") && new.contains("Rechnung") && new.contains("Dezember 2026") && !new.contains("112233445"), "{new}");
    let (s, _, r) = t.call(&a_cookie, "POST", "/settings/titles/apply", Some(json!({"ids": [], "others": true})), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["changed"], json!(1));
    let (_, _, d) = t.call(&u_cookie, "GET", &format!("/documents/{scan}"), None, &[]).await;
    assert_eq!(d["document"]["title"], json!(new));
    assert_eq!(d["document"]["title_before"], json!("scan 0001"));
    let (_, _, d) = t.call(&u_cookie, "GET", &format!("/documents/{named}"), None, &[]).await;
    assert_eq!(d["document"]["title"], json!("Mietvertrag Wohnung"));

    // Fremde dürfen nicht zurücksetzen; die Besitzerin schon – danach bleibt der alte Titel für immer
    assert_ne!(t.call(&m_cookie, "POST", &format!("/documents/{scan}/title/restore"), None, &[]).await.0, StatusCode::OK);
    let (s, _, r) = t.call(&u_cookie, "POST", &format!("/documents/{scan}/title/restore"), None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["title"], json!("scan 0001"));
    let (_, _, r) = t.call(&a_cookie, "POST", "/settings/titles/apply", Some(json!({})), &[]).await;
    assert_eq!(r["changed"], json!(0));
    assert_eq!(t.call(&u_cookie, "POST", &format!("/documents/{scan}/title/restore"), None, &[]).await.0, StatusCode::BAD_REQUEST);

    // Von Hand vergebener Titel (auch ein knapper) wird nie ersetzt
    let (_, _, d) = t.call(&u_cookie, "GET", &format!("/documents/{named}"), None, &[]).await;
    let body = json!({"title": "Scan 7", "doc_date": null, "correspondent_id": null, "doc_type_id": null, "tag_ids": [], "notes": "", "space_id": d["document"]["space_id"]});
    assert_eq!(t.call(&u_cookie, "PUT", &format!("/documents/{named}"), Some(body), &[]).await.0, StatusCode::OK);
    let (_, _, p) = t.call(&a_cookie, "GET", "/settings/titles/preview", None, &[]).await;
    assert_eq!(p["total"], json!(0), "{p}");
}

/// Wer nicht mehr bearbeiten darf, dessen Teilen-Links enden: herabgestuft, Konto gelöscht, und
/// auch dann, wenn der Link gerade erst entsteht.
#[tokio::test]
async fn teilen_links_enden_mit_den_rechten() {
    let t = Arc::new(T::new().await);
    let (alice, a_cookie, a_priv) = t.user("alice").await;
    let (bob, b_cookie, _) = t.user("bob").await;
    sqlx::query("UPDATE users SET is_admin = 1 WHERE id = ?").bind(&alice).execute(&t.state.db).await.unwrap();
    let doc = t.doc(&a_priv, &alice, "brief.txt", b"Gemeinsamer Brief").await;
    let member = format!("/spaces/{a_priv}/members/{bob}");
    let links = || async { sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM share_links").fetch_one(&t.state.db).await.unwrap() };
    let share = json!({"document_ids": [doc], "days": 7});

    // Links von Alice bleiben immer, Bobs enden
    assert_eq!(t.call(&a_cookie, "POST", "/shares", Some(share.clone()), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&a_cookie, "PUT", &member, Some(json!({"role": "editor"})), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&b_cookie, "POST", "/shares", Some(share.clone()), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&a_cookie, "PUT", &member, Some(json!({"role": "owner"})), &[]).await.0, StatusCode::OK);
    assert_eq!(links().await, 2);
    assert_eq!(t.call(&a_cookie, "PUT", &member, Some(json!({"role": "viewer"})), &[]).await.0, StatusCode::OK);
    assert_eq!(links().await, 1);

    // Entfernt, während der Link entsteht: Die Anfrage wartet an der Schreibsperre
    assert_eq!(t.call(&a_cookie, "PUT", &member, Some(json!({"role": "editor"})), &[]).await.0, StatusCode::OK);
    let lock = t.state.write_lock.lock().await;
    let (t2, c2, s2) = (t.clone(), b_cookie.clone(), share.clone());
    let late = tokio::spawn(async move { t2.call(&c2, "POST", "/shares", Some(s2), &[]).await.0 });
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(!late.is_finished());
    sqlx::query("DELETE FROM space_members WHERE user_id = ? AND space_id = ?").bind(&bob).bind(&a_priv).execute(&t.state.db).await.unwrap();
    drop(lock);
    assert_eq!(late.await.unwrap(), StatusCode::FORBIDDEN);
    assert_eq!(links().await, 1);

    // Konto gelöscht
    assert_eq!(t.call(&a_cookie, "PUT", &member, Some(json!({"role": "editor"})), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&b_cookie, "POST", "/shares", Some(share), &[]).await.0, StatusCode::OK);
    assert_eq!(links().await, 2);
    let (s, _, r) = t.call(&a_cookie, "DELETE", &format!("/users/{bob}"), None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(links().await, 1);
}

#[tokio::test]
async fn automatische_titel_lernen_eigenes_muster() {
    let t = T::new().await;
    let (admin, a_cookie, _) = t.user("admin").await;
    let (u_id, _u_cookie, u_priv) = t.user("ute").await;
    sqlx::query("UPDATE users SET is_admin = 1 WHERE id = ?").bind(&admin).execute(&t.state.db).await.unwrap();
    let (cid, _) = crate::spaces::insert_meta_new(&t.state.db, &u_priv, crate::spaces::Meta::Correspondents, "Vodafone GmbH", None).await.unwrap();
    let letter = |m: &str, d: &str| format!("Vodafone GmbH · Ferdinand-Braun-Platz 1 · 40549 Düsseldorf\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nDüsseldorf, {d}\nKundennummer 112233445\n\nIhre Rechnung für {m} 2026\n\nSehr geehrter Herr Muster,\nGesamtbetrag 39,99 €");
    // Zwei Rechnungen, die die Nutzerin selbst so benannt hat
    for (name, m, d, date) in [("Handy Rechnung 10-2026.pdf", "Oktober", "03.10.2026", "2026-10-03"), ("Handy Rechnung 11-2026.pdf", "November", "03.11.2026", "2026-11-03")] {
        let doc = t.doc(&u_priv, &u_id, name, name.as_bytes()).await;
        sqlx::query("UPDATE documents SET status = 'done', content = ?, doc_date = ?, correspondent_id = ?, title = ? WHERE id = ?")
            .bind(letter(m, d)).bind(date).bind(&cid).bind(name.trim_end_matches(".pdf").replace('-', "/")).bind(&doc)
            .execute(&t.state.db).await.unwrap();
    }
    let scan = t.doc(&u_priv, &u_id, "scan_0042.pdf", b"%PDF-1.4 c").await;
    sqlx::query("UPDATE documents SET status = 'done', content = ?, doc_date = '2026-12-03', correspondent_id = ? WHERE id = ?")
        .bind(letter("Dezember", "03.12.2026")).bind(&cid).bind(&scan).execute(&t.state.db).await.unwrap();

    // Titel sieht der Administrator nur in Bereichen, in denen er Mitglied ist
    sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'viewer')").bind(&u_priv).bind(&admin).execute(&t.state.db).await.unwrap();
    let (s, _, p) = t.call(&a_cookie, "GET", "/settings/titles/preview", None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{p}");
    assert_eq!(p["total"], json!(1), "{p}");
    assert_eq!(p["items"][0]["new"], json!("Handy Rechnung 12/2026"), "{p}");
}

// ---------------------------------------------------------------- Anmeldung: 2FA und gleichzeitiges Raten

#[tokio::test]
async fn gleichzeitiges_raten_unterlaeuft_die_sperre_nicht() {
    let t = Arc::new(T::new().await);
    t.user("alice").await;
    let mut set = tokio::task::JoinSet::new();
    for i in 0..40 {
        let t = t.clone();
        set.spawn(async move { t.call("", "POST", "/auth/login", Some(json!({"username": "alice", "password": format!("falsch-{i}")})), &[]).await.0 });
    }
    let codes = set.join_all().await;
    // Nur 10 werden überhaupt geprüft, alle anderen sofort abgewiesen
    assert_eq!(codes.iter().filter(|c| **c == StatusCode::BAD_REQUEST).count(), 10);
    assert_eq!(codes.iter().filter(|c| **c == StatusCode::TOO_MANY_REQUESTS).count(), 30);
}

#[tokio::test]
async fn proxy_header_als_eigene_zeile_laesst_sich_nicht_faelschen() {
    let t = T::new().await;
    let mut last = StatusCode::OK;
    for i in 0..12 {
        // Angreifer schickt eine eigene Zeile mit, der Proxy hängt seine als zweite an
        let fake = format!("10.0.0.{i}");
        last = t.call("", "POST", "/auth/login", Some(json!({"username": format!("bob{i}"), "password": "x"})), &[("x-forwarded-for", fake.as_str()), ("x-forwarded-for", "203.0.113.7")]).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn zwei_faktor_anmeldung() {
    let t = T::new().await;
    let (id, c, _) = t.user("alice").await;
    let pw = "Testpasswort123!";
    let login = |code: String| t.call("", "POST", "/auth/login", Some(json!({"username": "alice", "password": pw, "code": code})), &[]);

    assert_eq!(t.call(&c, "POST", "/me/2fa/start", Some(json!({"password": "falsch"})), &[]).await.0, StatusCode::BAD_REQUEST);
    let (s, _, r) = t.call(&c, "POST", "/me/2fa/start", Some(json!({"password": pw})), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    // Link für die Authenticator-App am selben Handy: gleicher Schlüssel wie im Text
    assert_eq!(r["uri"], json!(format!("otpauth://totp/NexoraVault:alice?secret={}&issuer=NexoraVault", r["secret"].as_str().unwrap())));
    // Noch nicht bestätigt: Anmeldung geht weiter ohne Code
    assert_eq!(login(String::new()).await.2["ok"], json!(true));
    let code = crate::twofa::current_code(&t.state, &id, 0).await;
    let (s, _, r) = t.call(&c, "POST", "/me/2fa/enable", Some(json!({"code": code})), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let recovery = r["recovery_codes"].as_array().unwrap().clone();
    assert_eq!(recovery.len(), 10);

    // Ohne Code: keine Sitzung. Derselbe Code zweimal: abgelehnt.
    let (_, h, r) = login(String::new()).await;
    assert_eq!(r["second_factor"], json!(true));
    assert!(h.get(header::SET_COOKIE).is_none());
    assert_eq!(login(code).await.0, StatusCode::BAD_REQUEST);
    let next = crate::twofa::current_code(&t.state, &id, 1).await;
    let (s, h, _) = login(next).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h.get(header::SET_COOKIE).is_some());
    // Notfallcode: genau einmal, auch klein und ohne Striche
    let rc = recovery[0].as_str().unwrap().to_lowercase().replace('-', "");
    assert_eq!(login(rc.clone()).await.0, StatusCode::OK);
    assert_eq!(login(rc).await.0, StatusCode::BAD_REQUEST);
    // Codes durchprobieren wird gestoppt
    let mut last = StatusCode::OK;
    for i in 0..6 {
        last = login(format!("00000{i}")).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // Geheimnis steht nie im Klartext in der Datenbank, Nutzerliste verrät nur an/aus
    let stored: String = sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = ?").bind(&id).fetch_one(&t.state.db).await.unwrap();
    assert!(stored.starts_with("v1."));
}

#[tokio::test]
async fn postfach_passwort_geht_nicht_an_fremde_server() {
    let t = T::new().await;
    let (_, c, _) = t.user("alice").await;
    let acc = |host: &str, pw: Option<&str>| json!({"name": "Post", "host": host, "port": 993, "security": "tls", "username": "a@b.de", "password": pw, "enabled": true, "interval_min": 10});
    let (s, _, r) = t.call(&c, "POST", "/mail-import/accounts", Some(acc("imap.example.org", Some("geheim"))), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let url = format!("/mail-import/accounts/{}", r["id"].as_str().unwrap());
    assert_eq!(t.call(&c, "PUT", &url, Some(acc("evil.example.net", None)), &[]).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.call(&c, "PUT", &url, Some(acc("imap.example.org", None)), &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&c, "PUT", &url, Some(acc("imap2.example.org", Some("geheim"))), &[]).await.0, StatusCode::OK);
}

// ---------------------------------------------------------------- Modul „Verträge unterschreiben“

/// Kleiner Mailserver für Tests: nimmt alles an und merkt sich die Nachrichten.
async fn smtp_server() -> (u16, Arc<tokio::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let box_: Arc<tokio::sync::Mutex<Vec<String>>> = Default::default();
    let out = box_.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let out = out.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"220 test\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.starts_with("DATA") {
                        w.write_all(b"354 los\r\n").await.unwrap();
                        let mut msg = String::new();
                        while let Ok(Some(l)) = lines.next_line().await {
                            if l == "." {
                                break;
                            }
                            msg.push_str(&l);
                            msg.push('\n');
                        }
                        out.lock().await.push(msg);
                    }
                    if w.write_all(b"250 ok\r\n").await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (port, box_)
}

/// Text einer Nachricht (dekodiert)
fn mail_text(raw: &str) -> String {
    let m = mail_parser::MessageParser::default().parse(raw.as_bytes()).unwrap();
    format!("{}\n{}", m.subject().unwrap_or(""), m.body_text(0).unwrap_or_default())
}

impl T {
    async fn sign(&self, cookie: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, axum::http::HeaderMap, Value) {
        self.call(cookie, method, &format!("/sign{path}"), body, &[("user-agent", "Testhandy")]).await
    }
    async fn enable_sign(&self) {
        sqlx::query("INSERT INTO settings (key, value) VALUES ('features', '{\"sign\": true}')").execute(&self.state.db).await.unwrap();
    }
    async fn status(&self, cookie: &str, id: &str) -> Value {
        self.call(cookie, "GET", &format!("/signatures/{id}"), None, &[]).await.2
    }
    async fn verified(&self, token: &str, code: &str) -> String {
        let (s, h, r) = self.sign("", "POST", "/verify", Some(json!({"token": token, "code": code}))).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        h.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string()
    }
}

fn scribble() -> Value {
    json!([[[10, 200], [300, 50], [500, 350], [900, 100]]])
}

#[tokio::test]
async fn vertrag_mit_zugangscode_unterschreiben() {
    let t = T::new().await;
    let (alice, a, a_priv) = t.user("alice").await;
    let (_, m, _) = t.user("mallory").await;
    let pdf = crate::pdf::text_pdf("Serververtrag", "Serververtrag\nLaufzeit 12 Monate");
    let doc = t.doc(&a_priv, &alice, "Serververtrag.pdf", &pdf).await;
    let body = json!({"document_id": doc, "days": 14, "signers": [{"name": "Kunde Eins", "verify": "code"}, {"name": "Kunde Zwei", "verify": "code"}]});

    // Modul aus → nichts geht, auch nicht für Außenstehende
    assert_eq!(t.call(&a, "POST", "/signatures", Some(body.clone()), &[]).await.0, StatusCode::BAD_REQUEST);
    t.enable_sign().await;
    // Fremde dürfen fremde Dokumente nicht verschicken
    assert_eq!(t.call(&m, "POST", "/signatures", Some(body.clone()), &[]).await.0, StatusCode::NOT_FOUND);
    let (s, _, r) = t.call(&a, "POST", "/signatures", Some(body), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let id = r["id"].as_str().unwrap().to_string();
    for (method, path) in [("GET", ""), ("DELETE", ""), ("POST", "/cancel"), ("GET", "/file")] {
        assert_eq!(t.call(&m, method, &format!("/signatures/{id}{path}"), None, &[]).await.0, StatusCode::NOT_FOUND);
    }
    assert!(t.call(&m, "GET", "/signatures", None, &[]).await.2["items"].as_array().unwrap().is_empty());

    let v = t.status(&a, &id).await;
    let who = |i: usize, k: &str| v["signers"][i][k].as_str().unwrap().to_string();
    let (t1, c1, t2, c2) = (who(0, "token"), who(0, "access_code"), who(1, "token"), who(1, "access_code"));

    // Vor dem Code: kein Titel, kein Inhalt
    let (s, _, r) = t.sign("", "POST", "/open", Some(json!({"token": t1}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!r.to_string().contains("Serververtrag") && !r.to_string().contains(&c1), "{r}");
    assert_eq!(t.sign("", "POST", "/open", Some(json!({"token": "falsch"}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign("", "GET", "/details", None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign("", "GET", "/file", None).await.0, StatusCode::BAD_REQUEST);
    // Der Code von Person 2 passt nicht zu Person 1
    assert_eq!(t.sign("", "POST", "/verify", Some(json!({"token": t1, "code": c2}))).await.0, StatusCode::BAD_REQUEST);

    let s1 = t.verified(&t1, &c1).await;
    // Das Empfänger-Cookie ist keine Anmeldung an NexoraVault
    assert_eq!(t.call(&s1, "GET", "/documents", None, &[]).await.0, StatusCode::UNAUTHORIZED);
    let d = t.sign(&s1, "GET", "/details", None).await.2;
    assert_eq!(d["title"], json!("Serververtrag"));
    let me = d["me"]["id"].as_str().unwrap().to_string();
    let submit = |signer: &str, sha: &Value, consent: bool, strokes: Value| json!({"signer": signer, "name": "Kunde  Eins", "strokes": strokes, "consent": consent, "sha256": sha});
    // Nicht angesehen → nicht unterschreiben
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(&me, &d["sha256"], true, scribble()))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign(&s1, "GET", "/file", None).await.0, StatusCode::OK);
    // Falscher Fingerabdruck, keine Zustimmung, leere Unterschrift, falsche Person
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(&me, &json!("00"), true, scribble()))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(&me, &d["sha256"], false, scribble()))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(&me, &d["sha256"], true, json!([])))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(v["signers"][1]["id"].as_str().unwrap(), &d["sha256"], true, scribble()))).await.0, StatusCode::BAD_REQUEST);

    // Der Absender ändert inzwischen das Dokument – unterschrieben wird trotzdem die eingefrorene Fassung
    crate::storage::write(&t.state, &doc, crate::storage::Variant::Original, &crate::pdf::text_pdf("x", "Heimlich geaendert")).await.unwrap();
    let (s, _, r) = t.sign(&s1, "POST", "/submit", Some(submit(&me, &d["sha256"], true, scribble()))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(t.sign(&s1, "POST", "/submit", Some(submit(&me, &d["sha256"], true, scribble()))).await.0, StatusCode::BAD_REQUEST);
    // Erst einer: noch nicht fertig
    crate::sign::finish(&t.state, &id).await;
    assert_eq!(t.status(&a, &id).await["status"], json!("open"));

    let s2 = t.verified(&t2, &c2).await;
    let d = t.sign(&s2, "GET", "/details", None).await.2;
    t.sign(&s2, "GET", "/file", None).await;
    let (s, _, r) = t.sign(&s2, "POST", "/submit", Some(json!({"signer": d["me"]["id"], "name": "Kunde Zwei", "strokes": scribble(), "consent": true, "sha256": d["sha256"]}))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    crate::sign::finish(&t.state, &id).await;
    let v = t.status(&a, &id).await;
    assert_eq!(v["status"], json!("done"), "{v}");
    assert!(v["signers"][0]["token"].is_null());

    // Fertiges PDF: Siegel gültig, enthält die ursprüngliche Fassung, liegt als Dokument im Bereich
    let out: Vec<u8> = sqlx::query_scalar("SELECT data FROM sign_files WHERE request_id = ? AND kind = 'signed'").bind(&id).fetch_one(&t.state.db).await.unwrap();
    assert!(crate::signpdf::verify(&out, &crate::signpdf::seal(&t.state).await.unwrap()));
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Laufzeit 12 Monate") && !text.contains("Heimlich"));
    let result = v["result_document_id"].as_str().unwrap();
    assert_eq!(t.call(&a, "GET", &format!("/documents/{result}/file"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(t.call(&a, "POST", &format!("/documents/{result}/pages"), Some(json!({"rotate": {"1": 90}})), &[]).await.0, StatusCode::BAD_REQUEST);
    // Empfänger kann sein Exemplar abholen
    assert_eq!(t.sign(&s1, "GET", "/file", None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn unterschrift_per_email_code() {
    let t = T::new().await;
    t.enable_sign().await;
    let (alice, a, a_priv) = t.user("alice").await;
    let doc = t.doc(&a_priv, &alice, "Vertrag.pdf", &crate::pdf::text_pdf("Vertrag", "Inhalt")).await;
    let body = |email: &str| json!({"document_id": doc, "days": 7, "message": "Bitte bis Freitag", "signers": [{"name": "Kunde", "email": email, "verify": "email"}]});
    // Ohne Mailserver nicht möglich
    assert_eq!(t.call(&a, "POST", "/signatures", Some(body("kunde@example.org")), &[]).await.0, StatusCode::BAD_REQUEST);
    let (port, mails) = smtp_server().await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?)").bind(json!({"host": "127.0.0.1", "port": port, "security": "none", "username": "", "from": "NexoraVault <v@example.org>"}).to_string()).execute(&t.state.db).await.unwrap();
    assert_eq!(t.call(&a, "POST", "/signatures", Some(body("kunde@example.org\r\nBcc: x@y.z")), &[]).await.0, StatusCode::BAD_REQUEST);
    let (s, _, r) = t.call(&a, "POST", "/signatures", Some(body("kunde@example.org")), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["problems"], json!([]));
    let id = r["id"].as_str().unwrap().to_string();
    let invite = mail_text(&mails.lock().await[0]);
    let token = invite.split("/sign#").nth(1).unwrap().split_whitespace().next().unwrap().to_string();
    assert!(invite.contains("Bitte bis Freitag"));
    assert!(!invite.contains("„Vertrag“"), "Titel gehört nicht in die Einladung");

    // Ohne angeforderten Code nichts; der Code steht nur in der E-Mail, nicht in der Antwort oder beim Absender
    assert_eq!(t.sign("", "POST", "/verify", Some(json!({"token": token, "code": "000000"}))).await.0, StatusCode::BAD_REQUEST);
    let (s, _, r) = t.sign("", "POST", "/code", Some(json!({"token": token}))).await;
    assert_eq!((s, r), (StatusCode::OK, json!({"ok": true})));
    let code: String = mail_text(&mails.lock().await[1]).chars().take(6).collect();
    assert!(!t.status(&a, &id).await.to_string().contains(&code));
    // Sofort noch einer: gebremst
    assert_eq!(t.sign("", "POST", "/code", Some(json!({"token": token}))).await.0, StatusCode::BAD_REQUEST);
    // Fünfmal falsch → auch der richtige gilt nicht mehr
    let wrong = if code == "111111" { "222222" } else { "111111" };
    for _ in 0..5 {
        assert_eq!(t.sign("", "POST", "/verify", Some(json!({"token": token, "code": wrong}))).await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(t.sign("", "POST", "/verify", Some(json!({"token": token, "code": code}))).await.0, StatusCode::BAD_REQUEST);

    // Neuer Code, richtig, nur einmal nutzbar
    sqlx::query("UPDATE sign_signers SET code_sent_at = '2000-01-01T00:00:00Z'").execute(&t.state.db).await.unwrap();
    assert_eq!(t.sign("", "POST", "/code", Some(json!({"token": token}))).await.0, StatusCode::OK);
    let code: String = mail_text(&mails.lock().await[2]).chars().take(6).collect();
    let c = t.verified(&token, &code).await;
    assert_eq!(t.sign("", "POST", "/verify", Some(json!({"token": token, "code": code}))).await.0, StatusCode::BAD_REQUEST);

    // Zurückgezogen → auch mit bestätigter Sitzung kein Zugriff mehr
    let d = t.sign(&c, "GET", "/details", None).await.2;
    t.sign(&c, "GET", "/file", None).await;
    assert_eq!(t.call(&a, "POST", &format!("/signatures/{id}/cancel"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(t.sign(&c, "GET", "/file", None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.sign(&c, "POST", "/submit", Some(json!({"signer": d["me"]["id"], "name": "Kunde", "strokes": scribble(), "consent": true, "sha256": d["sha256"]}))).await.0, StatusCode::BAD_REQUEST);

    // Zweiter Vorgang: unterschreiben → Kunde bekommt das fertige PDF per E-Mail
    let id = t.call(&a, "POST", "/signatures", Some(body("kunde@example.org")), &[]).await.2["id"].as_str().unwrap().to_string();
    let token = t.status(&a, &id).await["signers"][0]["token"].as_str().unwrap().to_string();
    t.sign("", "POST", "/code", Some(json!({"token": token}))).await;
    let code: String = mail_text(mails.lock().await.last().unwrap()).chars().take(6).collect();
    let c = t.verified(&token, &code).await;
    let d = t.sign(&c, "GET", "/details", None).await.2;
    t.sign(&c, "GET", "/file", None).await;
    assert_eq!(t.sign(&c, "POST", "/submit", Some(json!({"signer": d["me"]["id"], "name": "Kunde", "strokes": scribble(), "consent": true, "sha256": d["sha256"]}))).await.0, StatusCode::OK);
    crate::sign::finish(&t.state, &id).await;
    let last = mails.lock().await.last().unwrap().clone();
    let m = mail_parser::MessageParser::default().parse(last.as_bytes()).unwrap();
    assert!(m.attachment(0).unwrap().contents().starts_with(b"%PDF"));

    // Abgelaufen
    let id = t.call(&a, "POST", "/signatures", Some(body("kunde@example.org")), &[]).await.2["id"].as_str().unwrap().to_string();
    let token = t.status(&a, &id).await["signers"][0]["token"].as_str().unwrap().to_string();
    sqlx::query("UPDATE sign_requests SET expires_at = '2000-01-01T00:00:00Z' WHERE id = ?").bind(&id).execute(&t.state.db).await.unwrap();
    assert_eq!(t.sign("", "POST", "/open", Some(json!({"token": token}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.status(&a, &id).await["status"], json!("expired"));
}

#[tokio::test]
async fn empfaenger_kann_protokoll_nicht_fluten_und_neuer_code_sperrt_alte_sitzung() {
    let t = T::new().await;
    t.enable_sign().await;
    let (alice, a, a_priv) = t.user("alice").await;
    let doc = t.doc(&a_priv, &alice, "Vertrag.pdf", &crate::pdf::text_pdf("Vertrag", "Inhalt")).await;
    let id = t.call(&a, "POST", "/signatures", Some(json!({"document_id": doc, "days": 7, "signers": [{"name": "Bob", "verify": "code"}]})), &[]).await.2["id"].as_str().unwrap().to_string();
    let v = t.status(&a, &id).await;
    let s = &v["signers"][0];
    let (sid, token, code) = (s["id"].as_str().unwrap(), s["token"].as_str().unwrap(), s["access_code"].as_str().unwrap());
    let mut last = StatusCode::OK;
    let mut cookie = String::new();
    for i in 0..21 {
        if i < 20 {
            cookie = t.verified(token, code).await;
        } else {
            last = t.sign("", "POST", "/verify", Some(json!({"token": token, "code": code}))).await.0;
        }
    }
    assert_eq!(last, StatusCode::BAD_REQUEST);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sign_sessions").fetch_one(&t.state.db).await.unwrap();
    assert_eq!(n, 1);
    // Neuer Zugangscode → die alte Sitzung ist sofort ungültig
    assert_eq!(t.sign(&cookie, "GET", "/details", None).await.0, StatusCode::OK);
    assert_eq!(t.call(&a, "POST", &format!("/signatures/{id}/signers/{sid}/resend"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(t.sign(&cookie, "GET", "/details", None).await.0, StatusCode::BAD_REQUEST);
    // Viele Nebenereignisse verdrängen nichts Wesentliches, und Auslassungen stehen dabei
    for _ in 0..300 {
        sqlx::query("INSERT INTO sign_events (request_id, signer_id, at, kind) VALUES (?, ?, '2026-12-22T00:00:00Z', 'code_wrong')").bind(&id).bind(sid).execute(&t.state.db).await.unwrap();
    }
    sqlx::query("INSERT INTO sign_events (request_id, signer_id, at, kind) VALUES (?, ?, '2026-12-22T00:00:01Z', 'signed')").bind(&id).bind(sid).execute(&t.state.db).await.unwrap();
    let ev = t.status(&a, &id).await["events"].to_string();
    assert!(ev.contains("Unterschrieben") && ev.contains("weitere Ereignisse"), "{ev}");
    // Dokument gelöscht → Vorgang beendet
    assert_eq!(t.call(&a, "DELETE", &format!("/documents/{doc}"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(t.status(&a, &id).await["status"], json!("cancelled"));
    // Zeilenumbrüche im Namen gibt es nicht
    let me = json!({"display_name": "x", "email": "", "full_name": "Eve\n22.12.2026 Bob", "address": "", "notify_email": false});
    assert_eq!(t.call(&a, "PUT", "/me", Some(me), &[]).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn fremde_koennen_ein_konto_nicht_aussperren() {
    let t = T::new().await;
    t.user("alice").await; // Sitzung von 127.0.0.1
    let t = &t;
    let login = |ip: &'static str, pw: &'static str| async move { t.call("", "POST", "/auth/login", Some(json!({"username": "alice", "password": pw})), &[("x-forwarded-for", ip)]).await };
    for i in 0..30 {
        login(["203.0.113.1", "203.0.113.2", "203.0.113.3"][i % 3], "falsch").await;
    }
    assert_eq!(login("203.0.113.4", "Testpasswort123!").await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login("127.0.0.1", "Testpasswort123!").await.0, StatusCode::OK);
}

#[tokio::test]
async fn vertragsvorlagen_und_suche() {
    let t = T::new().await;
    let (alice, a, a_priv) = t.user("alice").await;
    let (mallory, m, m_priv) = t.user("mallory").await;
    let tpl = json!({"space_id": a_priv, "title": "Serververtrag", "body": "§ 1 Mietgegenstand\nHausratserver für {{Name}}, Preis {{Preis}} €", "message": "Hallo", "days": 7});
    assert_eq!(t.call(&a, "POST", "/sign-templates", Some(tpl.clone()), &[]).await.0, StatusCode::BAD_REQUEST, "Modul aus");
    t.enable_sign().await;
    assert_ne!(t.call(&m, "POST", "/sign-templates", Some(tpl.clone()), &[]).await.0, StatusCode::OK, "fremder Bereich");
    let (s, _, r) = t.call(&a, "POST", "/sign-templates", Some(tpl.clone()), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let id = r["id"].as_str().unwrap().to_string();
    let url = format!("/sign-templates/{id}");
    let l = t.call(&a, "GET", "/sign-templates", None, &[]).await.2;
    assert_eq!(l[0]["fields"], json!(["Preis"]));

    // Fremde sehen, ändern, löschen und verschicken nichts
    assert_eq!(t.call(&m, "GET", "/sign-templates", None, &[]).await.2, json!([]));
    assert_eq!(t.call(&m, "GET", &format!("/sign-templates?space={a_priv}"), None, &[]).await.2, json!([]));
    assert_eq!(t.call(&m, "PUT", &url, Some(tpl.clone()), &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m, "DELETE", &url, None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call(&m, "GET", &format!("{url}/file"), None, &[]).await.0, StatusCode::NOT_FOUND);
    let send = |name: &str, values: Value| json!({"template_id": id, "values": values, "days": 7, "signers": [{"name": name, "verify": "code"}]});
    assert_eq!(t.call(&m, "POST", "/signatures", Some(send("Max", json!({"Preis": "5"}))), &[]).await.0, StatusCode::NOT_FOUND);
    // Wer nur ansehen darf, sieht auch keine Vorlagen
    t.call(&a, "PUT", &format!("/spaces/{a_priv}/members/{mallory}"), Some(json!({"role": "viewer"})), &[]).await;
    assert_eq!(t.call(&m, "GET", "/sign-templates", None, &[]).await.2, json!([]));
    assert_ne!(t.call(&m, "DELETE", &url, None, &[]).await.0, StatusCode::OK);

    // Verschicken: Felder sind Pflicht, dieselbe Vorlage geht an mehrere
    assert_eq!(t.call(&a, "POST", "/signatures", Some(send("Max Müller", json!({}))), &[]).await.0, StatusCode::BAD_REQUEST);
    let (s, _, r) = t.call(&a, "POST", "/signatures", Some(send("Max Müller", json!({"Preis": "49,90"}))), &[]).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let first = r["id"].as_str().unwrap().to_string();
    assert_eq!(t.call(&a, "POST", "/signatures", Some(send("Erika Beispiel", json!({"Preis": "19"}))), &[]).await.0, StatusCode::OK);

    // Suche wie bei Dokumenten: Name, Wortteil im Vertragstext, Ausschluss, Zustand
    let find = |c: String, q: &'static str| {
        let t = &t;
        async move { t.call(&c, "GET", &format!("/signatures?{q}"), None, &[]).await.2 }
    };
    let titles = |v: &Value| v["items"].as_array().unwrap().iter().map(|x| x["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(titles(&find(a.clone(), "q=m%C3%BCller").await), ["Serververtrag – Max Müller"]);
    let r = find(a.clone(), "q=ratserver").await;
    assert_eq!(r["total"], json!(2));
    assert!(r["items"][0]["snippet"].as_str().unwrap().contains("[[ratserver]]"), "{r}");
    assert_eq!(find(a.clone(), "q=ratserver%20-Erika").await["total"], json!(1));
    assert_eq!(find(a.clone(), "q=ratserver&state=done").await["total"], json!(0));
    assert_eq!(find(a.clone(), "q=gibtsnicht").await["total"], json!(0));
    assert_eq!(find(m.clone(), "q=ratserver").await["total"], json!(0), "Suche verrät Fremdes");

    // Unterschreiben: Das fertige Dokument ist ein normales, durchsuchbares Dokument
    let v = t.status(&a, &first).await;
    let c = t.verified(v["signers"][0]["token"].as_str().unwrap(), v["signers"][0]["access_code"].as_str().unwrap()).await;
    let d = t.sign(&c, "GET", "/details", None).await.2;
    t.sign(&c, "GET", "/file", None).await;
    assert_eq!(t.sign(&c, "POST", "/submit", Some(json!({"signer": d["me"]["id"], "name": "Max Müller", "strokes": scribble(), "consent": true, "sha256": d["sha256"]}))).await.0, StatusCode::OK);
    crate::sign::finish(&t.state, &first).await;
    let docs = t.call(&a, "GET", "/documents?q=hausratserver%2049%2C90", None, &[]).await.2;
    assert_eq!(titles(&docs), ["Serververtrag – Max Müller – unterschrieben"]);
    assert_eq!(find(a.clone(), "state=done").await["counts"], json!({"open": 1, "done": 1, "other": 0}));

    // Vorlage löschen: Verschicktes bleibt. Vorgang löschen: auch aus dem Suchindex weg.
    assert_eq!(t.call(&a, "DELETE", &url, None, &[]).await.0, StatusCode::OK);
    assert_eq!(find(a.clone(), "q=ratserver").await["total"], json!(2));
    assert_eq!(t.call(&a, "DELETE", &format!("/signatures/{first}"), None, &[]).await.0, StatusCode::OK);
    let left: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM sign_fts) + (SELECT COUNT(*) FROM sign_tri)").fetch_one(&t.state.db).await.unwrap();
    assert_eq!(left, 2);

    // Dokument verschickt, bevor sein Text gelesen war: danach trotzdem zu finden
    let doc = t.doc(&m_priv, &mallory, "Scan.pdf", &crate::pdf::text_pdf("x", "Kolokation")).await;
    assert_eq!(t.call(&m, "POST", "/signatures", Some(json!({"document_id": doc, "days": 7, "signers": [{"name": "Bob", "verify": "code"}]})), &[]).await.0, StatusCode::OK);
    assert_eq!(find(m.clone(), "q=kolokation").await["total"], json!(0));
    crate::sign::document_read(&mut *t.state.db.acquire().await.unwrap(), &doc, "Kolokation im Rechenzentrum").await.unwrap();
    assert_eq!(find(m.clone(), "q=kolokation").await["total"], json!(1));
    let _ = alice;
}
