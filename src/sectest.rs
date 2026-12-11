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
    let (admin, a_cookie, _) = t.user("admin").await;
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
    assert_eq!(p["total"], json!(1), "{p}");
    assert_eq!(p["items"][0]["id"], json!(scan));
    let new = p["items"][0]["new"].as_str().unwrap().to_string();
    assert!(new.contains("Vodafone") && new.contains("Rechnung") && new.contains("Dezember 2026") && !new.contains("112233445"), "{new}");
    let (s, _, r) = t.call(&a_cookie, "POST", "/settings/titles/apply", Some(json!({})), &[]).await;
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

    let (s, _, p) = t.call(&a_cookie, "GET", "/settings/titles/preview", None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{p}");
    assert_eq!(p["total"], json!(1), "{p}");
    assert_eq!(p["items"][0]["new"], json!("Handy Rechnung 12/2026"), "{p}");
}
