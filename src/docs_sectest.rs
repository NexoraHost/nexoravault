//! Angriffe rund um Dokumente, Papierkorb, Ablage und Suche, gegen den echten Router.

use crate::{
    documents::{ingest, NewDoc},
    state::{AppState, Config},
    storage::{self, Variant},
};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

pub struct T {
    app: Router,
    pub state: AppState,
    _dir: tempfile::TempDir,
}

impl T {
    pub async fn new() -> Self {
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

    /// (Benutzer-ID, Cookie, Privatbereich)
    pub async fn user(&self, name: &str) -> (String, String, String) {
        let id = crate::auth::create_user(&self.state, name, "", "Testpasswort123!", false).await.unwrap();
        let set = crate::auth::start_session(&self.state, &id, "127.0.0.1", "test").await.unwrap();
        let space: String = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&self.state.db).await.unwrap();
        (id, set.split(';').next().unwrap().to_string(), space)
    }

    pub async fn space(&self, cookie: &str, name: &str) -> String {
        self.json(cookie, "POST", "/spaces", Some(json!({"name": name}))).await.1["id"].as_str().unwrap().to_string()
    }

    async fn raw(&self, cookie: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let req = Request::builder().method(method).uri(format!("/api{path}")).header("x-nv-request", "1").header(header::COOKIE, cookie);
        let mut req = match body {
            Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
        let res = self.app.clone().oneshot(req).await.unwrap();
        (res.status(), axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap().to_vec())
    }

    pub async fn json(&self, cookie: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, b) = self.raw(cookie, method, path, body).await;
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    pub async fn doc(&self, space: &str, owner: &str, name: &str, data: &[u8]) -> String {
        self.doc_with(space, owner, name, data, NewDoc { source: "upload", ..Default::default() }).await
    }

    async fn doc_with(&self, space: &str, owner: &str, name: &str, data: &[u8], meta: NewDoc) -> String {
        match ingest(&self.state, space, Some(owner), name, data.to_vec(), meta).await.unwrap() {
            crate::documents::Ingested::Created(id) | crate::documents::Ingested::Duplicate(id) => id,
        }
    }

    async fn ids(&self, cookie: &str, query: &str) -> Vec<String> {
        let (s, v) = self.json(cookie, "GET", &format!("/documents?per_page=100&{query}"), None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["items"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_string()).collect()
    }
}

#[tokio::test]
async fn papierkorb_anderer_bleibt_unberuehrt() {
    let t = T::new().await;
    let (alice, a, sa) = t.user("alice").await;
    let (mallory, m, sm) = t.user("mallory").await;
    let paperless = |n| NewDoc { source: "paperless", paperless_id: Some(n), ..Default::default() };
    // Gleiche Datei und gleiche Paperless-Nummer bei zwei Leuten
    let same_a = t.doc(&sa, &alice, "rechnung.txt", b"Dieselbe Rechnung").await;
    let nr_a = t.doc_with(&sa, &alice, "a.txt", b"Alices Nummer 7", paperless(7)).await;
    for d in [&same_a, &nr_a] {
        assert_eq!(t.json(&a, "DELETE", &format!("/documents/{d}"), None).await.0, StatusCode::OK);
    }
    let same_m = t.doc(&sm, &mallory, "rechnung.txt", b"Dieselbe Rechnung").await;
    let nr_m = t.doc_with(&sm, &mallory, "m.txt", b"Mallorys Nummer 7", paperless(7)).await;
    assert_eq!(t.json(&m, "POST", "/documents/bulk", Some(json!({"ids": [same_m, nr_m], "action": "delete"}))).await.0, StatusCode::OK);
    assert_eq!(t.json(&m, "GET", "/trash", None).await.1.as_array().unwrap().len(), 2);
    // Alles noch da und wiederherstellbar, samt Datei
    for d in [&same_a, &nr_a] {
        assert_eq!(t.json(&a, "POST", &format!("/trash/{d}/restore"), None).await.0, StatusCode::OK);
        assert_eq!(t.raw(&a, "GET", &format!("/documents/{d}/file"), None).await.0, StatusCode::OK);
    }
    let sha: String = sqlx::query_scalar("SELECT sha256 FROM documents WHERE id = ?").bind(&same_a).fetch_one(&t.state.db).await.unwrap();
    assert_eq!(sha, crate::crypto::sha256_hex(b"Dieselbe Rechnung"));
    // Doppelt hochladen wird weiter erkannt
    assert_eq!(t.doc(&sa, &alice, "nochmal.txt", b"Dieselbe Rechnung").await, same_a);
}

#[tokio::test]
async fn aufraeumen_laesst_laufende_uploads_in_ruhe() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    // Upload hängt an der Schreibsperre: Datei liegt, Eintrag fehlt noch
    let lock = t.state.write_lock.clone().lock_owned().await;
    let (st, s2) = (t.state.clone(), space.clone());
    let job = tokio::spawn(async move { ingest(&st, &s2, Some(&alice), "neu.txt", b"Neues Dokument".to_vec(), NewDoc { source: "upload", ..Default::default() }).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let orphan = crate::state::new_id();
    storage::write(&t.state, &orphan, Variant::Original, b"verwaist").await.unwrap();
    storage::collect_garbage(&t.state).await;
    assert_eq!(storage::stored_size(&t.state, &orphan, Variant::Original).await, 0);
    drop(lock);
    let Ok(crate::documents::Ingested::Created(id)) = job.await.unwrap() else { panic!() };
    assert_eq!(t.raw(&a, "GET", &format!("/documents/{id}/file"), None).await.1, b"Neues Dokument");
    // Danach räumt es das vorhandene Dokument natürlich auch nicht weg
    storage::collect_garbage(&t.state).await;
    assert!(storage::stored_size(&t.state, &id, Variant::Original).await > 0);
}

#[tokio::test]
async fn getarnte_datei_verhindert_den_start_nicht() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    let fake = [&b"NVENC1"[..], &[9; 60]].concat();
    let doc = t.doc(&space, &alice, "x.bin", &fake).await;
    storage::upgrade_legacy(&t.state).await.unwrap();
    assert_eq!(t.raw(&a, "GET", &format!("/documents/{doc}/file"), None).await, (StatusCode::OK, fake));
}

#[tokio::test]
async fn verschieben_nimmt_vorgaenge_mit_und_laesst_feldwerte_zurueck() {
    let t = T::new().await;
    let (alice, a, privat) = t.user("alice").await;
    let firma = t.space(&a, "Firma").await;
    let (doc, signed) = (t.doc(&firma, &alice, "v.txt", b"Vertrag").await, t.doc(&firma, &alice, "s.txt", b"Vertrag, unterschrieben").await);
    let db = &t.state.db;
    for (id, status, result) in [("offen", "open", None), ("fertig", "done", Some(&signed))] {
        sqlx::query("INSERT INTO sign_requests (id, space_id, document_id, title, status, sender_name, created_at, expires_at, pages, sha256, result_document_id) VALUES (?, ?, ?, 'x', ?, 'a', 'x', 'x', 1, 'x', ?)")
            .bind(id).bind(&firma).bind(&doc).bind(status).bind(result).execute(db).await.unwrap();
    }
    let f = t.json(&a, "POST", &format!("/spaces/{firma}/fields"), Some(json!({"name": "Gehalt", "data_type": "text"}))).await.1["id"].clone();
    assert_eq!(t.json(&a, "PUT", &format!("/documents/{doc}/fields"), Some(json!({"values": [{"field_id": f, "value": "geheim"}]}))).await.0, StatusCode::OK);
    assert_eq!(t.json(&a, "GET", &format!("/documents/{doc}"), None).await.1["custom_fields"].as_array().unwrap().len(), 1);

    let mv = |space: &str| json!({"title": "V", "tag_ids": [], "notes": "", "space_id": space});
    let at = |id: &'static str| async move { sqlx::query_scalar::<_, String>("SELECT space_id FROM sign_requests WHERE id = ?").bind(id).fetch_one(db).await.unwrap() };
    assert_eq!(t.json(&a, "PUT", &format!("/documents/{doc}"), Some(mv(&privat))).await.0, StatusCode::OK);
    assert_eq!((at("offen").await, at("fertig").await), (privat.clone(), firma.clone()));
    assert_eq!(t.json(&a, "GET", &format!("/documents/{doc}"), None).await.1["custom_fields"], json!([]));
    assert_eq!(t.json(&a, "PUT", &format!("/documents/{signed}"), Some(mv(&privat))).await.0, StatusCode::OK);
    assert_eq!(at("fertig").await, privat);
}

#[tokio::test]
async fn rangfolge_verraet_nichts_ueber_fremde_dokumente() {
    let t = T::new().await;
    let (alice, a, sa) = t.user("alice").await;
    let (mallory, m, sm) = t.user("mallory").await;
    let mut own = Vec::new();
    for text in ["Diagnose Diagnose Diagnose Apfelbaum", "Diagnose Apfelbaum Apfelbaum Apfelbaum"] {
        own.push(t.doc_with(&sm, &mallory, "x.txt", text.as_bytes(), NewDoc { source: "upload", content: Some(text.into()), title: Some("x".into()), ..Default::default() }).await);
    }
    let before = t.ids(&m, "q=Diagnose%20Apfelbaum").await;
    assert_eq!(before.len(), 2);
    for n in 0..20 {
        let text = format!("Diagnose von Alice {n}");
        t.doc_with(&sa, &alice, "y.txt", text.as_bytes(), NewDoc { source: "upload", content: Some(text.clone()), ..Default::default() }).await;
    }
    assert_eq!(t.ids(&m, "q=Diagnose%20Apfelbaum").await, before);
    // Rangfolge bleibt nützlich: Titel vor Text, häufig vor selten, kurze Begriffe gehen auch
    let mk = |title: &str, text: &str| NewDoc { source: "upload", content: Some(text.into()), title: Some(title.into()), ..Default::default() };
    let rare = t.doc_with(&sa, &alice, "1.txt", b"1", mk("Brief", "Hausratversicherung am Rande")).await;
    let often = t.doc_with(&sa, &alice, "2.txt", b"2", mk("Brief", "Versicherung Versicherung Versicherung")).await;
    let title = t.doc_with(&sa, &alice, "3.txt", b"3", mk("Versicherung 24", "Text")).await;
    assert_eq!(t.ids(&a, "q=versicherung").await, [title.clone(), often, rare]);
    assert_eq!(t.ids(&a, "q=versicherung%2024").await, [title.clone()]);
    assert_eq!(t.ids(&a, "q=24").await, [title.clone()]);
    assert!(t.ids(&a, &format!("more_like={title}")).await.iter().all(|d| *d != title));
}

#[tokio::test]
async fn umbenennen_und_sammelaktion_halten_die_suche_aktuell() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    let tag = t.json(&a, "POST", &format!("/spaces/{space}/tags"), Some(json!({"name": "Altname"}))).await.1["id"].as_str().unwrap().to_string();
    let mut ids = Vec::new();
    for n in 0..60 {
        let text = format!("Datei {n}");
        ids.push(t.doc_with(&space, &alice, "x.txt", text.as_bytes(), NewDoc { source: "upload", content: Some(text.clone()), ..Default::default() }).await);
    }
    let bulk = |action: &str| json!({"ids": ids, "action": action, "value": tag});
    assert_eq!(t.json(&a, "POST", "/documents/bulk", Some(bulk("add_tag"))).await, (StatusCode::OK, json!({"ok": true, "count": 60})));
    assert_eq!(t.ids(&a, "q=Altname").await.len(), 60);
    assert_eq!(t.json(&a, "PUT", &format!("/spaces/{space}/tags/{tag}"), Some(json!({"name": "Neuname"}))).await.0, StatusCode::OK);
    assert_eq!((t.ids(&a, "q=Altname").await.len(), t.ids(&a, "q=Neuname").await.len()), (0, 60));
    assert_eq!(t.json(&a, "POST", "/documents/bulk", Some(bulk("remove_tag"))).await.0, StatusCode::OK);
    assert_eq!(t.ids(&a, "q=Neuname").await.len(), 0);
    // Verlorener Index wird beim Start neu aufgebaut
    for table in ["documents_fts", "documents_tri"] {
        sqlx::query(&format!("DELETE FROM {table}")).execute(&t.state.db).await.unwrap();
    }
    crate::documents::reindex_space(&t.state.db, None).await.unwrap();
    assert_eq!(t.ids(&a, "q=Datei").await.len(), 60);
    // Tausendfach derselbe Tag ist ein Tag
    let many = vec![tag.clone(); 20_000];
    assert_eq!(t.json(&a, "PUT", &format!("/documents/{}", ids[0]), Some(json!({"title": "x", "tag_ids": many, "notes": ""}))).await.0, StatusCode::OK);
    assert_eq!(t.json(&a, "GET", &format!("/documents/{}", ids[0]), None).await.1["tag_ids"], json!([tag]));
}

#[tokio::test]
async fn herunterladen_einzeln_als_zip_und_im_protokoll() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    let big: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    let one = t.doc(&space, &alice, "a.bin", &big).await;
    let two = t.doc(&space, &alice, "b.txt", b"klein").await;
    let gone = t.doc(&space, &alice, "c.txt", b"Datei fehlt").await;
    storage::remove_all(&t.state, &gone).await;
    for _ in 0..5 {
        assert_eq!(t.raw(&a, "GET", &format!("/documents/{one}/file"), None).await, (StatusCode::OK, big.clone()));
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE target = ? AND action = 'document.download'").bind(&one).fetch_one(&t.state.db).await.unwrap();
    assert_eq!(n, 1);
    let (s, zip) = t.raw(&a, "POST", "/documents/download", Some(json!({"ids": [one, two, gone, one]}))).await;
    assert_eq!(s, StatusCode::OK);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["FEHLER.txt", "a.bin", "b.txt"]);
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut zip.by_name("a.bin").unwrap(), &mut out).unwrap();
    assert!(out == big);
}

#[tokio::test]
async fn ansehen_draengt_nichts_aus_dem_protokoll() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    let doc = t.doc(&space, &alice, "a.txt", b"x").await;
    crate::audit::log(&t.state.db, Some("mallory"), Some(&space), "document.download", &doc, "").await;
    for _ in 0..700 {
        crate::audit::log(&t.state.db, Some("mallory"), Some(&space), "document.view", &doc, "").await;
    }
    for path in [format!("/documents/{doc}/history"), format!("/spaces/{space}/audit")] {
        let v = t.json(&a, "GET", &path, None).await.1;
        assert!(v.as_array().unwrap().iter().any(|e| e["action"] == "document.download"), "{path}");
        assert!(v.as_array().unwrap().len() < 520);
    }
}

#[tokio::test]
async fn versand_zaehlt_jeden_empfaenger_auch_bei_fehlern() {
    let t = T::new().await;
    let (alice, a, space) = t.user("alice").await;
    let doc = t.doc(&space, &alice, "a.txt", b"x").await;
    // Mailserver, den es nicht gibt: Jede Zustellung scheitert
    sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?)")
        .bind(json!({"host": "127.0.0.1", "port": 1, "security": "none", "username": "", "password": "", "from": "a@example.org"}).to_string())
        .execute(&t.state.db)
        .await
        .unwrap();
    let path = format!("/documents/{doc}/send");
    let send = |to: &str| t.json(&a, "POST", &path, Some(json!({"to": to})));
    let count = || async { sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_log WHERE action = 'document.send' AND detail LIKE '%nicht zugestellt%'").fetch_one(&t.state.db).await.unwrap() };
    // Eine unlesbare Adresse: gar nichts geht raus
    assert_eq!(send("a@example.org,x@").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(count().await, 0);
    for _ in 0..20 {
        assert_eq!(send("a@example.org").await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(count().await, 20);
    assert!(send("a@example.org").await.1["error"].as_str().unwrap().contains("sehr viele"));
    assert_eq!(count().await, 20);
}

/// Zwei leere Seiten; `name` macht die Datei einmalig
fn zwei_seiten(name: &str) -> Vec<u8> {
    use lopdf::{dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let kids: Vec<Object> = [200, 300].into_iter().map(|h: i64| doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 100.into(), h.into()]}).into()).collect();
    doc.objects.insert(pages, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => 2}));
    let root = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages, "Lang" => Object::string_literal(name)});
    doc.trailer.set("Root", root);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[tokio::test]
async fn seiten_bearbeiten_aendert_ganz_oder_gar_nicht() {
    let t = T::new().await;
    let (uid, a, space) = t.user("anna").await;
    let first = zwei_seiten("a");
    let d = t.doc(&space, &uid, "a.pdf", &first).await;
    let path = format!("/documents/{d}/pages");
    let cut = json!({"delete": [2]});
    let state = |d: String| {
        let db = t.state.db.clone();
        async move { sqlx::query_as::<_, (String, String)>("SELECT status, sha256 FROM documents WHERE id = ?").bind(d).fetch_one(&db).await.unwrap() }
    };
    // Wird gerade gelesen: Finger weg, auch vom „Erneut verarbeiten“
    sqlx::query("UPDATE documents SET status = 'processing' WHERE id = ?").bind(&d).execute(&t.state.db).await.unwrap();
    assert_eq!(t.json(&a, "POST", &path, Some(cut.clone())).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.json(&a, "POST", &format!("/documents/{d}/reprocess"), None).await.0, StatusCode::BAD_REQUEST);
    sqlx::query("UPDATE documents SET status = 'done'").execute(&t.state.db).await.unwrap();
    // Das Ergebnis gibt es im Bereich schon → Original, Prüfsumme und Status bleiben
    let edited = crate::signpdf::job("edit", &first, &serde_json::to_vec(&crate::signpdf::Edit { rotate: Default::default(), delete: vec![2] }).unwrap()).unwrap();
    let twin = t.doc(&space, &uid, "b.pdf", &edited).await;
    let r = t.json(&a, "POST", &path, Some(cut.clone())).await;
    assert_eq!(r.0, StatusCode::BAD_REQUEST, "{}", r.1);
    assert_eq!(state(d.clone()).await, ("done".into(), crate::crypto::sha256_hex(&first)));
    assert_eq!(storage::read(&t.state, &d, Variant::Original).await.unwrap(), first);
    // Kaputte Angabe: ebenfalls wieder freigegeben
    assert_eq!(t.json(&a, "POST", &path, Some(json!({"delete": [1, 2]}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(state(d.clone()).await.0, "done");
    // Ohne Doppel klappt es
    t.json(&a, "DELETE", &format!("/documents/{twin}"), None).await;
    let r = t.json(&a, "POST", &path, Some(cut)).await;
    assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    let stored = storage::read(&t.state, &d, Variant::Original).await.unwrap();
    assert_eq!(state(d.clone()).await, ("pending".into(), crate::crypto::sha256_hex(&stored)));
    assert_eq!(lopdf::Document::load_mem(&stored).unwrap().get_pages().len(), 1);
}

/// Antworten in Stücken müssen auch komprimiert (gzip) ganz ankommen: Die Komprimierung fragt nach
/// dem Ende noch einmal nach.
#[tokio::test]
async fn gestueckelte_antworten_vertragen_komprimierung() {
    let t = T::new().await;
    let (uid, a, space) = t.user("anna").await;
    sqlx::query("UPDATE users SET is_admin = 1").execute(&t.state.db).await.unwrap();
    let mut f = t.json(&a, "GET", "/settings/features", None).await.1["features"].clone();
    f["sign"] = true.into();
    assert_eq!(t.json(&a, "PUT", "/settings/features", Some(f)).await.0, StatusCode::OK);
    let d = t.doc(&space, &uid, "lang.txt", "Zeile mit Text\n".repeat(30_000).as_bytes()).await;
    let (s, share) = t.json(&a, "POST", "/shares", Some(json!({"document_ids": [&d], "days": 7}))).await;
    assert_eq!(s, StatusCode::OK, "{share}");
    let link = format!("/s/{}/d/{d}", share["token"].as_str().unwrap());
    for path in [format!("/api/documents/{d}/file"), format!("/api/documents/{d}/file?download=1"), "/api/sign-templates".into(), "/api/export".into(), link] {
        let mut req = Request::builder().uri(&path).header("x-nv-request", "1").header(header::COOKIE, &a).header(header::ACCEPT_ENCODING, "gzip").body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
        let res = t.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(!axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap_or_else(|e| panic!("{path}: {e}")).is_empty(), "{path}");
    }
}
