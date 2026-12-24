//! Bereiche (Privat, Familie, Firma …), Mitglieder und die Stammdaten eines Bereichs:
//! Tags, Absender und Dokumentarten.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::OnceLock,
};

#[derive(Serialize, sqlx::FromRow)]
pub struct SpaceRow {
    id: String,
    name: String,
    role: String,
    members: i64,
    documents: i64,
    mirror: bool,
    mirror_template: String,
    auto_tags: bool,
    auto_correspondents: bool,
    auto_types: bool,
    auto_paths: bool,
    /// Von jemand anderem hinzugefügt – nie von selbst als Ziel vorschlagen
    invited: bool,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<SpaceRow>>> {
    let rows = sqlx::query_as(
        "SELECT s.id, s.name, m.role,
            (SELECT COUNT(*) FROM space_members x WHERE x.space_id = s.id) AS members,
            (SELECT COUNT(*) FROM documents d WHERE d.space_id = s.id) AS documents, s.mirror, s.mirror_template,
            s.auto_tags, s.auto_correspondents, s.auto_types, s.auto_paths, m.invited
         FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = ?
         ORDER BY m.invited, s.created_at",
    )
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct NameBody {
    name: String,
}

fn clean_name(name: &str) -> ApiResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(bad("Name: 1–60 Zeichen"));
    }
    Ok(n.to_string())
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<NameBody>) -> ApiResult<Json<Value>> {
    let name = clean_name(&b.name)?;
    let id = new_id();
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT INTO spaces (id, name, created_at) VALUES (?, ?, ?)").bind(&id).bind(&name).bind(now()).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'owner')").bind(&id).bind(&user.id).execute(&mut *tx).await?;
    tx.commit().await?;
    copy_tags_into(&state.db, &user.id, &id).await?;
    Ok(Json(json!({"id": id})))
}

pub async fn rename(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<NameBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Owner).await?;
    sqlx::query("UPDATE spaces SET name = ? WHERE id = ?").bind(clean_name(&b.name)?).bind(&id).execute(&state.db).await?;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct AutoBody {
    tags: bool,
    correspondents: bool,
    types: bool,
    paths: bool,
}

/// Automatisch zuordnen oder nur von Hand – je Art (Tags, Absender, Arten, Speicherpfade).
/// Wer Tags usw. bearbeiten darf, darf auch das einstellen.
pub async fn set_auto(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<AutoBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Editor).await?;
    sqlx::query("UPDATE spaces SET auto_tags = ?, auto_correspondents = ?, auto_types = ?, auto_paths = ? WHERE id = ?")
        .bind(b.tags)
        .bind(b.correspondents)
        .bind(b.types)
        .bind(b.paths)
        .bind(&id)
        .execute(&state.db)
        .await?;
    let detail = format!("Tags {}, Absender {}, Arten {}, Speicherpfade {}", onoff(b.tags), onoff(b.correspondents), onoff(b.types), onoff(b.paths));
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "space.auto", &id, &detail).await;
    Ok(Json(json!({"ok": true})))
}

fn onoff(v: bool) -> &'static str {
    if v {
        "automatisch"
    } else {
        "manuell"
    }
}

#[derive(Deserialize)]
pub struct MirrorBody {
    enabled: bool,
    template: String,
}

/// Ablage-Ordner für diesen Bereich ein-/ausschalten (nur Besitzer: Es geht um die Frage,
/// ob Dokumente des Bereichs lesbar auf der Festplatte des Servers liegen dürfen).
pub async fn set_mirror(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<MirrorBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Owner).await?;
    let template = b.template.trim();
    crate::mirror::validate(template).map_err(bad)?;
    if b.enabled && !crate::mirror::available(&state) {
        return Err(bad("Der Ablage-Ordner geht nur ohne Verschlüsselung – sonst lägen die Dokumente dort lesbar auf der Festplatte."));
    }
    sqlx::query("UPDATE spaces SET mirror = ?, mirror_template = ? WHERE id = ?").bind(b.enabled).bind(template).bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "space.mirror", &id, if b.enabled { "an" } else { "aus" }).await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct TemplateBody {
    template: String,
}

/// Vorschau einer Speicherpfad-Vorlage
pub async fn path_preview(_user: CurrentUser, Json(b): Json<TemplateBody>) -> ApiResult<Json<Value>> {
    match crate::mirror::example(b.template.trim()) {
        Ok(p) => Ok(Json(json!({"ok": true, "example": p}))),
        Err(e) => Ok(Json(json!({"ok": false, "error": e}))),
    }
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Owner).await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE user_id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if count <= 1 {
        return Err(bad("Dein letzter Bereich kann nicht gelöscht werden"));
    }
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        crate::sign::check_space_delete(&mut tx, &id).await?;
        sqlx::query("DELETE FROM spaces WHERE id = ?").bind(&id).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    crate::documents::unindex_orphans(&state.db).await?;
    crate::storage::collect_garbage(&state).await;
    crate::audit::log(&state.db, Some(&user.id), None, "space.delete", &id, "").await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct MemberRow {
    user_id: String,
    username: String,
    display_name: String,
    role: String,
}

pub async fn members(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Vec<MemberRow>>> {
    require_space(&state, &user, &id, Role::Viewer).await?;
    let rows = sqlx::query_as(
        "SELECT m.user_id, u.username, u.display_name, m.role FROM space_members m JOIN users u ON u.id = m.user_id
         WHERE m.space_id = ? ORDER BY m.role = 'owner' DESC, u.username",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct MemberBody {
    role: String,
}

/// Mitglied hinzufügen oder Rolle ändern (nur Besitzer).
pub async fn set_member(State(state): State<AppState>, user: CurrentUser, Path((id, member)): Path<(String, String)>, Json(b): Json<MemberBody>) -> ApiResult<Json<Value>> {
    let role = Role::parse(&b.role).ok_or_else(|| bad("Unbekannte Rolle"))?;
    // Rechte prüfen und schreiben in einem Schritt: Wer gerade entfernt wird, kann sich nicht
    // mit einer gleichzeitigen Anfrage wieder eintragen
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    match member_role(&mut tx, &id, &user.id).await? {
        None => return Err(ApiError::NotFound),
        Some(r) if r != Role::Owner => return Err(ApiError::Forbidden),
        _ => {}
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND disabled = 0)").bind(&member).fetch_one(&mut *tx).await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    if member == user.id && role != Role::Owner {
        ensure_other_owner(&mut tx, &id, &user.id).await?;
    }
    if member_role(&mut tx, &id, &member).await?.is_none() {
        drop_private_copies(&mut tx, &id).await?;
    }
    sqlx::query("INSERT INTO space_members (space_id, user_id, role, invited) VALUES (?, ?, ?, 1) ON CONFLICT (space_id, user_id) DO UPDATE SET role = excluded.role")
        .bind(&id)
        .bind(&member)
        .bind(role.as_str())
        .execute(&mut *tx)
        .await?;
    // Wer nur noch ansehen darf, darf auch nichts mehr teilen: angelegte Links enden (wie beim Entfernen)
    let links = if role == Role::Viewer {
        sqlx::query("DELETE FROM share_links WHERE space_id = ? AND created_by = ?").bind(&id).bind(&member).execute(&mut *tx).await?.rows_affected()
    } else {
        0
    };
    tx.commit().await?;
    drop(_write);
    crate::matching::forget(&id);
    let detail = if links > 0 { format!("{}, {links} Teilen-Link(s) beendet", role.as_str()) } else { role.as_str().to_string() };
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "member.set", &member, &detail).await;
    Ok(Json(json!({"ok": true})))
}

async fn member_role(c: &mut sqlx::SqliteConnection, space: &str, user: &str) -> ApiResult<Option<Role>> {
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM space_members WHERE space_id = ? AND user_id = ?").bind(space).bind(user).fetch_optional(c).await?;
    Ok(role.as_deref().and_then(Role::parse))
}

async fn ensure_other_owner(c: &mut sqlx::SqliteConnection, space: &str, user: &str) -> ApiResult<()> {
    let others: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE space_id = ? AND role = 'owner' AND user_id <> ?").bind(space).bind(user).fetch_one(c).await?;
    if others == 0 {
        return Err(bad("Ein Bereich braucht mindestens einen Besitzer"));
    }
    Ok(())
}

/// Bevor die zweite Person dazukommt: Tags entfernen, die nur aus anderen eigenen Bereichen
/// hierher kopiert wurden und die hier nichts benutzt. Sonst sähe sie private Namen samt
/// Suchwörtern. Gleiche Regel wie in Migration 0017: Das Original dort ist älter.
async fn drop_private_copies(c: &mut sqlx::SqliteConnection, space: &str) -> ApiResult<()> {
    sqlx::query(
        "DELETE FROM tags WHERE id IN (
            SELECT t.id FROM tags t
            WHERE t.space_id = ?1 AND t.is_inbox = 0
              AND (SELECT COUNT(*) FROM space_members x WHERE x.space_id = ?1) = 1
              AND NOT EXISTS (SELECT 1 FROM document_tags dt WHERE dt.tag_id = t.id)
              AND NOT EXISTS (SELECT 1 FROM mail_rules r WHERE (',' || r.tag_ids || ',') LIKE ('%,' || t.id || ',%'))
              AND EXISTS (
                  SELECT 1 FROM space_members m1
                  JOIN space_members m2 ON m2.user_id = m1.user_id AND m2.role = 'owner' AND m2.space_id <> ?1
                  JOIN tags o ON o.space_id = m2.space_id
                  WHERE m1.space_id = ?1 AND o.name = t.name COLLATE NOCASE AND o.rowid < t.rowid
              ))",
    )
    .bind(space)
    .execute(c)
    .await?;
    Ok(())
}

/// Mitglied entfernen (Besitzer) oder selbst austreten (jeder). Teilen-Links, die das Mitglied
/// in diesem Bereich angelegt hat, gelten danach nicht mehr – es kennt die Adressen ja noch.
pub async fn remove_member(State(state): State<AppState>, user: CurrentUser, Path((id, member)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let my_role = member_role(&mut tx, &id, &user.id).await?.ok_or(ApiError::NotFound)?;
    if member != user.id && my_role != Role::Owner {
        return Err(ApiError::Forbidden);
    }
    if member_role(&mut tx, &id, &member).await? == Some(Role::Owner) {
        ensure_other_owner(&mut tx, &id, &member).await?;
    }
    sqlx::query("DELETE FROM space_members WHERE space_id = ? AND user_id = ?").bind(&id).bind(&member).execute(&mut *tx).await?;
    let links = sqlx::query("DELETE FROM share_links WHERE space_id = ? AND created_by = ?").bind(&id).bind(&member).execute(&mut *tx).await?.rows_affected();
    tx.commit().await?;
    drop(_write);
    let detail = if links > 0 { format!("{links} Teilen-Link(s) beendet") } else { String::new() };
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "member.remove", &member, &detail).await;
    Ok(Json(json!({"ok": true, "links_removed": links})))
}

// ---------- Tags gelten in allen eigenen Bereichen ----------
//
// Tags werden weiter je Bereich gespeichert (so sieht niemand Tags aus Bereichen, die ihn nichts
// angehen), aber über alle Bereiche, die einem gehören, gleich gehalten: Anlegen, Umbenennen,
// Farbe, Regel und Löschen wirken in allen eigenen Bereichen. Bereiche anderer, in denen man nur
// mitarbeitet, bekommen die eigenen Tags nicht.

/// Die anderen Bereiche, die mit `space` gleiche Tags haben: nur Bereiche, in denen `user`
/// ganz allein ist – und nur, wenn er auch in `space` allein ist. Sobald jemand anderes Mitglied
/// ist (auch ungefragt hinzugefügt), fließt nichts mehr hinein oder heraus: Absendernamen aus
/// privaten Bereichen dürfen nie in geteilten Bereichen auftauchen.
pub async fn tag_siblings(db: &sqlx::SqlitePool, user: &str, space: &str) -> ApiResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT m.space_id FROM space_members m
         WHERE m.user_id = ?1 AND m.role = 'owner' AND m.space_id <> ?2
           AND (SELECT COUNT(*) FROM space_members x WHERE x.space_id = m.space_id) = 1
           AND EXISTS (SELECT 1 FROM space_members o WHERE o.space_id = ?2 AND o.user_id = ?1 AND o.role = 'owner')
           AND (SELECT COUNT(*) FROM space_members y WHERE y.space_id = ?2) = 1",
    )
    .bind(user)
    .bind(space)
    .fetch_all(db)
    .await?)
}

#[derive(sqlx::FromRow, Clone)]
struct TagDef {
    name: String,
    color: String,
    match_algo: String,
    match_text: String,
    match_insensitive: bool,
    is_inbox: bool,
}

/// Nur Tags gelten in allen eigenen (allein genutzten) Bereichen. Absender bleiben in ihrem
/// Bereich: Namen wie Arzt, Anwalt oder Inkasso sollen nie in einen anderen Bereich wandern,
/// der später vielleicht geteilt wird.
fn shared(meta: Meta) -> bool {
    matches!(meta, Meta::Tags)
}

async fn tag_def(db: &sqlx::SqlitePool, meta: Meta, id: &str) -> ApiResult<Option<TagDef>> {
    let sql = match meta {
        Meta::Tags => "SELECT name, color, match_algo, match_text, match_insensitive, is_inbox FROM tags WHERE id = ?",
        _ => "SELECT name, '' AS color, match_algo, match_text, match_insensitive, 0 AS is_inbox FROM correspondents WHERE id = ?",
    };
    Ok(sqlx::query_as(sql).bind(id).fetch_optional(db).await?)
}

/// Tag (nach dem Anlegen oder Ändern) in die anderen eigenen Bereiche übertragen.
/// `old_name`: bisheriger Name, falls umbenannt wurde.
pub async fn sync_tag(db: &sqlx::SqlitePool, user: &str, space: &str, tag_id: &str, old_name: Option<&str>) -> ApiResult<()> {
    sync_meta(db, user, space, Meta::Tags, tag_id, old_name).await?;
    Ok(())
}

/// Tag oder Absender in die anderen eigenen Bereiche übertragen. Liefert die Dokumente, die
/// dadurch einen neuen Namen im Suchindex brauchen (siehe [`reindex_later`]).
async fn sync_meta(db: &sqlx::SqlitePool, user: &str, space: &str, meta: Meta, item: &str, old_name: Option<&str>) -> ApiResult<Vec<String>> {
    let mut renamed = Vec::new();
    if !shared(meta) {
        return Ok(renamed);
    }
    let table = meta.table();
    let Some(def) = tag_def(db, meta, item).await? else { return Ok(renamed) };
    for other in tag_siblings(db, user, space).await? {
        let find = |name: String| {
            let other = other.clone();
            async move { sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {table} WHERE space_id = ? AND name = ? COLLATE NOCASE")).bind(&other).bind(name).fetch_optional(db).await }
        };
        let target = match find(old_name.unwrap_or(&def.name).to_string()).await? {
            Some(id) => Some(id),
            None => find(def.name.clone()).await?,
        };
        let id = match target {
            Some(id) => {
                // Umbenennen nur, wenn es den neuen Namen dort nicht schon gibt
                let clash: bool = sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE space_id = ? AND name = ? COLLATE NOCASE AND id <> ?)"))
                    .bind(&other)
                    .bind(&def.name)
                    .bind(&id)
                    .fetch_one(db)
                    .await?;
                if !clash {
                    let changed = sqlx::query(&format!("UPDATE {table} SET name = ?1 WHERE id = ?2 AND name <> ?1")).bind(&def.name).bind(&id).execute(db).await?.rows_affected();
                    if changed > 0 {
                        renamed.extend(docs_with(db, meta, &id).await?);
                    }
                }
                id
            }
            None if is_full(db, &other, meta).await? => continue,
            None => insert_row(db, &other, meta, &def.name, Some(&def.color)).await?.0,
        };
        if let Meta::Tags = meta {
            sqlx::query("UPDATE tags SET color = ?, is_inbox = ? WHERE id = ?").bind(&def.color).bind(def.is_inbox).bind(&id).execute(db).await?;
        }
        sqlx::query(&format!("UPDATE {table} SET match_algo = ?, match_text = ?, match_insensitive = ? WHERE id = ?"))
            .bind(&def.match_algo)
            .bind(&def.match_text)
            .bind(def.match_insensitive)
            .bind(&id)
            .execute(db)
            .await?;
        crate::matching::forget(&other);
    }
    Ok(renamed)
}

/// Gleichnamige Tags bzw. Absender in den anderen eigenen Bereichen löschen. Liefert die
/// Dokumente, die sie hatten.
async fn sync_tag_delete(db: &sqlx::SqlitePool, user: &str, space: &str, meta: Meta, name: &str) -> ApiResult<Vec<String>> {
    let mut docs = Vec::new();
    for other in tag_siblings(db, user, space).await? {
        let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM {} WHERE space_id = ? AND name = ? COLLATE NOCASE", meta.table())).bind(&other).bind(name).fetch_all(db).await?;
        for id in &ids {
            docs.extend(docs_with(db, meta, id).await?);
        }
        sqlx::query(&format!("DELETE FROM {} WHERE space_id = ? AND name = ? COLLATE NOCASE", meta.table())).bind(&other).bind(name).execute(db).await?;
        crate::matching::forget(&other);
    }
    Ok(docs)
}

/// Dokumente, in deren Suchindex der Name dieses Eintrags steht (Speicherpfade stehen dort nicht)
async fn docs_with(db: &sqlx::SqlitePool, meta: Meta, item: &str) -> ApiResult<Vec<String>> {
    let sql = match meta {
        Meta::Tags => "SELECT document_id FROM document_tags WHERE tag_id = ?",
        Meta::Correspondents => "SELECT id FROM documents WHERE correspondent_id = ?",
        Meta::Types => "SELECT id FROM documents WHERE doc_type_id = ?",
        Meta::Paths => return Ok(Vec::new()),
    };
    Ok(sqlx::query_scalar(sql).bind(item).fetch_all(db).await?)
}

/// Dokumente, deren Suchindex noch aufzufrischen ist, je Installation (Datenverzeichnis)
fn stale() -> &'static std::sync::Mutex<HashMap<std::path::PathBuf, BTreeSet<String>>> {
    static S: OnceLock<std::sync::Mutex<HashMap<std::path::PathBuf, BTreeSet<String>>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Suchindex dieser Dokumente im Hintergrund auffrischen: ein Durchlauf für alle, in kleinen
/// Häppchen, damit andere dazwischen schreiben können. Mehrfach gemeldete Dokumente zählen
/// einmal. Wartet kurz mit, damit die Suche bei wenigen Dokumenten sofort stimmt.
async fn reindex_later(state: &AppState, docs: Vec<String>) {
    if docs.is_empty() {
        return;
    }
    let dir = state.cfg.data_dir.clone();
    stale().lock().unwrap_or_else(|e| e.into_inner()).entry(dir.clone()).or_default().extend(docs);
    let state = state.clone();
    let run = tokio::spawn(async move {
        static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _one = ONE.lock().await;
        loop {
            let batch: Vec<String> = {
                let mut all = stale().lock().unwrap_or_else(|e| e.into_inner());
                let Some(set) = all.get_mut(&dir) else { return };
                let batch: Vec<String> = std::iter::from_fn(|| set.pop_first()).take(20).collect();
                if set.is_empty() {
                    all.remove(&dir);
                }
                batch
            };
            if let Err(e) = reindex_batch(&state, &batch).await {
                tracing::warn!("Suchindex auffrischen: {e:?}");
            }
        }
    });
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), run).await;
}

async fn reindex_batch(state: &AppState, docs: &[String]) -> ApiResult<()> {
    let mut rest = docs;
    while !rest.is_empty() {
        let _write = state.write_lock.lock().await;
        let start = std::time::Instant::now();
        let mut tx = state.db.begin().await?;
        // Lange Texte: nach einer halben Sekunde die anderen vorlassen
        while let Some((id, more)) = rest.split_first() {
            crate::documents::reindex_conn(&mut tx, id).await?;
            rest = more;
            if start.elapsed().as_millis() > 500 {
                break;
            }
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Neuer Bereich: alle Tags aus den anderen eigenen Bereichen übernehmen.
async fn copy_tags_into(db: &sqlx::SqlitePool, user: &str, space: &str) -> ApiResult<()> {
    let defs: Vec<TagDef> = sqlx::query_as(
        "SELECT t.name, t.color, t.match_algo, t.match_text, t.match_insensitive, t.is_inbox FROM tags t
         JOIN space_members m ON m.space_id = t.space_id AND m.user_id = ? AND m.role = 'owner'
         WHERE t.space_id <> ? AND (SELECT COUNT(*) FROM space_members x WHERE x.space_id = t.space_id) = 1 ORDER BY t.rowid",
    )
    .bind(user)
    .bind(space)
    .fetch_all(db)
    .await?;
    for d in defs {
        if is_full(db, space, Meta::Tags).await? {
            break;
        }
        let (id, created) = insert_row(db, space, Meta::Tags, &d.name, Some(&d.color)).await?;
        if created {
            sqlx::query("UPDATE tags SET match_algo = ?, match_text = ?, match_insensitive = ?, is_inbox = ? WHERE id = ?")
                .bind(&d.match_algo)
                .bind(&d.match_text)
                .bind(d.match_insensitive)
                .bind(d.is_inbox)
                .bind(&id)
                .execute(db)
                .await?;
        }
    }
    Ok(())
}

// ---------- Stammdaten: Tags, Absender, Dokumentarten ----------

#[derive(Clone, Copy)]
pub enum Meta {
    Tags,
    Correspondents,
    Types,
    Paths,
}

impl Meta {
    fn from_path(kind: &str) -> ApiResult<Self> {
        match kind {
            "tags" => Ok(Meta::Tags),
            "correspondents" => Ok(Meta::Correspondents),
            "types" => Ok(Meta::Types),
            "paths" => Ok(Meta::Paths),
            _ => Err(ApiError::NotFound),
        }
    }
    pub fn table(self) -> &'static str {
        match self {
            Meta::Tags => "tags",
            Meta::Correspondents => "correspondents",
            Meta::Types => "doc_types",
            Meta::Paths => "storage_paths",
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct MetaRow {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub documents: i64,
    pub match_algo: String,
    pub match_text: String,
    pub match_insensitive: bool,
    pub is_inbox: bool,
    /// nur Speicherpfade: Vorlage
    pub path: Option<String>,
}

pub async fn meta_all(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Viewer).await?;
    let tags: Vec<MetaRow> = sqlx::query_as(
        "SELECT t.id, t.name, t.color, (SELECT COUNT(*) FROM document_tags x WHERE x.tag_id = t.id) AS documents, t.match_algo, t.match_text, t.match_insensitive, t.is_inbox, NULL AS path
         FROM tags t WHERE t.space_id = ? ORDER BY t.name COLLATE NOCASE",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let correspondents: Vec<MetaRow> = sqlx::query_as(
        "SELECT c.id, c.name, NULL AS color, (SELECT COUNT(*) FROM documents d WHERE d.correspondent_id = c.id) AS documents, c.match_algo, c.match_text, c.match_insensitive, 0 AS is_inbox, NULL AS path
         FROM correspondents c WHERE c.space_id = ? ORDER BY c.name COLLATE NOCASE",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let types: Vec<MetaRow> = sqlx::query_as(
        "SELECT t.id, t.name, NULL AS color, (SELECT COUNT(*) FROM documents d WHERE d.doc_type_id = t.id) AS documents, t.match_algo, t.match_text, t.match_insensitive, 0 AS is_inbox, NULL AS path
         FROM doc_types t WHERE t.space_id = ? ORDER BY t.name COLLATE NOCASE",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let paths: Vec<MetaRow> = sqlx::query_as(
        "SELECT p.id, p.name, NULL AS color, (SELECT COUNT(*) FROM documents d WHERE d.storage_path_id = p.id) AS documents, p.match_algo, p.match_text, p.match_insensitive, 0 AS is_inbox, p.path
         FROM storage_paths p WHERE p.space_id = ? ORDER BY p.name COLLATE NOCASE",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({"tags": tags, "correspondents": correspondents, "types": types, "paths": paths})))
}

/// Zuordnungsregel eines Eintrags.
#[derive(Deserialize, Clone)]
pub struct MatchRule {
    pub match_algo: String,
    #[serde(default)]
    pub match_text: String,
    #[serde(default = "yes")]
    pub match_insensitive: bool,
    #[serde(default)]
    pub is_inbox: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub struct MetaBody {
    name: String,
    color: Option<String>,
    /// nur Speicherpfade
    path: Option<String>,
    #[serde(flatten)]
    rule: Option<MatchRule>,
}

/// Speicherpfad-Vorlage prüfen (Pflicht bei Speicherpfaden)
fn check_path(meta: Meta, path: Option<&str>) -> ApiResult<Option<String>> {
    match (meta, path.map(str::trim)) {
        (Meta::Paths, Some(p)) => {
            crate::mirror::validate(p).map_err(bad)?;
            Ok(Some(p.to_string()))
        }
        (Meta::Paths, None) => Err(bad("Bitte eine Vorlage angeben, z. B. {correspondent}/{created_year}/{title}")),
        _ => Ok(None),
    }
}

fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

pub async fn meta_create(State(state): State<AppState>, user: CurrentUser, Path((id, kind)): Path<(String, String)>, Json(b): Json<MetaBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Editor).await?;
    let meta = Meta::from_path(&kind)?;
    if let Some(rule) = &b.rule {
        crate::matching::validate(&rule.match_algo, &rule.match_text).map_err(bad)?;
    }
    let path = check_path(meta, b.path.as_deref())?;
    let (new, created) = insert_meta_new(&state.db, &id, meta, &clean_name(&b.name)?, b.color.as_deref()).await?;
    if let (Some(rule), true) = (&b.rule, created) {
        set_rule(&state.db, meta, &new, rule).await?;
    }
    if let (Some(p), true) = (path, created) {
        sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ?").bind(p).bind(&new).execute(&state.db).await?;
    }
    sync_meta(&state.db, &user.id, &id, meta, &new, None).await?;
    Ok(Json(json!({"id": new})))
}

/// Legt einen Eintrag an oder liefert den vorhandenen gleichen Namens (auch für den Import).
pub async fn insert_meta(db: &sqlx::SqlitePool, space: &str, meta: Meta, name: &str, color: Option<&str>) -> ApiResult<String> {
    Ok(insert_meta_new(db, space, meta, name, color).await?.0)
}

/// Wie [`insert_meta`], sagt zusätzlich, ob der Eintrag neu ist. Legt nur in diesem Bereich an:
/// In die anderen eigenen Bereiche überträgt [`sync_tag`] – mit der Person, die gerade handelt.
pub async fn insert_meta_new(db: &sqlx::SqlitePool, space: &str, meta: Meta, name: &str, color: Option<&str>) -> ApiResult<(String, bool)> {
    if is_full(db, space, meta).await? {
        // Vorhandenes weiter finden, nur nichts Neues mehr
        let existing: Option<String> = sqlx::query_scalar(&format!("SELECT id FROM {} WHERE space_id = ? AND name = ? COLLATE NOCASE ORDER BY name = ? DESC LIMIT 1", meta.table())).bind(space).bind(name).bind(name).fetch_optional(db).await?;
        return existing.map(|id| (id, false)).ok_or_else(|| bad(format!("In diesem Bereich gibt es schon {} Einträge dieser Art – mehr gehen nicht. Lösche zuerst welche, die du nicht mehr brauchst.", crate::matching::MAX_ENTRIES)));
    }
    insert_row(db, space, meta, name, color).await
}

/// Obergrenze erreicht? Jeder Eintrag wird mit jedem neuen Dokument verglichen.
async fn is_full(db: &sqlx::SqlitePool, space: &str, meta: Meta) -> ApiResult<bool> {
    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {} WHERE space_id = ?", meta.table())).bind(space).fetch_one(db).await?;
    Ok(n >= crate::matching::MAX_ENTRIES)
}

/// Tag beim Verschieben eines Dokuments im Zielbereich anlegen (und in den eigenen anderen)
pub async fn insert_tag_by(db: &sqlx::SqlitePool, user: &str, space: &str, name: &str, color: &str) -> ApiResult<String> {
    let (id, created) = insert_meta_new(db, space, Meta::Tags, name, Some(color)).await?;
    if created {
        sync_tag(db, user, space, &id, None).await?;
    }
    Ok(id)
}

/// Nur in diesem einen Bereich anlegen (ohne Abgleich).
async fn insert_row(db: &sqlx::SqlitePool, space: &str, meta: Meta, name: &str, color: Option<&str>) -> ApiResult<(String, bool)> {
    // Groß-/Kleinschreibung egal („Rechnung“ = „rechnung“), exakter Treffer bevorzugt
    if let Some(existing) = sqlx::query_scalar::<_, String>(&format!("SELECT id FROM {} WHERE space_id = ? AND name = ? COLLATE NOCASE ORDER BY name = ? DESC LIMIT 1", meta.table()))
        .bind(space)
        .bind(name)
        .bind(name)
        .fetch_optional(db)
        .await?
    {
        return Ok((existing, false));
    }
    let new = new_id();
    match meta {
        Meta::Tags => {
            let color = color.filter(|c| valid_color(c)).unwrap_or("#8b5cf6");
            sqlx::query("INSERT INTO tags (id, space_id, name, color) VALUES (?, ?, ?, ?)").bind(&new).bind(space).bind(name).bind(color).execute(db).await?;
        }
        _ => {
            sqlx::query(&format!("INSERT INTO {} (id, space_id, name) VALUES (?, ?, ?)", meta.table())).bind(&new).bind(space).bind(name).execute(db).await?;
        }
    }
    Ok((new, true))
}

/// Zuordnungsregel speichern (geprüft).
pub async fn set_rule(db: &sqlx::SqlitePool, meta: Meta, item: &str, rule: &MatchRule) -> ApiResult<()> {
    crate::matching::validate(&rule.match_algo, &rule.match_text).map_err(bad)?;
    sqlx::query(&format!("UPDATE {} SET match_algo = ?, match_text = ?, match_insensitive = ? WHERE id = ?", meta.table()))
        .bind(&rule.match_algo)
        .bind(rule.match_text.trim())
        .bind(rule.match_insensitive)
        .bind(item)
        .execute(db)
        .await?;
    if let Meta::Tags = meta {
        sqlx::query("UPDATE tags SET is_inbox = ? WHERE id = ?").bind(rule.is_inbox).bind(item).execute(db).await?;
    }
    Ok(())
}

pub async fn meta_update(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((id, kind, item)): Path<(String, String, String)>,
    Json(b): Json<MetaBody>,
) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Editor).await?;
    let meta = Meta::from_path(&kind)?;
    let name = clean_name(&b.name)?;
    if let Some(rule) = &b.rule {
        crate::matching::validate(&rule.match_algo, &rule.match_text).map_err(bad)?;
    }
    let path = check_path(meta, b.path.as_deref())?;
    let old_name: Option<String> = sqlx::query_scalar(&format!("SELECT name FROM {} WHERE id = ? AND space_id = ?", meta.table())).bind(&item).bind(&id).fetch_optional(&state.db).await?;
    let n = match (meta, b.color.as_deref().filter(|c| valid_color(c))) {
        (Meta::Tags, Some(color)) => sqlx::query("UPDATE tags SET name = ?, color = ? WHERE id = ? AND space_id = ?").bind(&name).bind(color).bind(&item).bind(&id).execute(&state.db).await?,
        _ => sqlx::query(&format!("UPDATE {} SET name = ? WHERE id = ? AND space_id = ?", meta.table())).bind(&name).bind(&item).bind(&id).execute(&state.db).await?,
    }
    .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    if let Some(rule) = &b.rule {
        set_rule(&state.db, meta, &item, rule).await?;
    }
    if let Some(p) = path {
        sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ?").bind(p).bind(&item).execute(&state.db).await?;
    }
    let mut docs = sync_meta(&state.db, &user.id, &id, meta, &item, old_name.as_deref()).await?;
    crate::matching::forget(&id);
    // Der Suchindex enthält nur den Namen – Farbe und Regel ändern daran nichts
    if old_name.as_deref() != Some(name.as_str()) {
        docs.extend(docs_with(&state.db, meta, &item).await?);
    }
    reindex_later(&state, docs).await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

pub async fn meta_delete(State(state): State<AppState>, user: CurrentUser, Path((id, kind, item)): Path<(String, String, String)>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Editor).await?;
    let meta = Meta::from_path(&kind)?;
    let name: Option<String> = sqlx::query_scalar(&format!("SELECT name FROM {} WHERE id = ? AND space_id = ?", meta.table())).bind(&item).bind(&id).fetch_optional(&state.db).await?;
    let Some(name) = name else { return Ok(Json(json!({"ok": true}))) };
    let mut docs = docs_with(&state.db, meta, &item).await?;
    sqlx::query(&format!("DELETE FROM {} WHERE id = ? AND space_id = ?", meta.table())).bind(&item).bind(&id).execute(&state.db).await?;
    if shared(meta) {
        docs.extend(sync_tag_delete(&state.db, &user.id, &id, meta, &name).await?);
    }
    crate::matching::forget(&id);
    reindex_later(&state, docs).await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct RuleTest {
    #[serde(flatten)]
    rule: MatchRule,
    text: String,
}

/// Regel an einem Beispieltext ausprobieren (für den Regel-Editor).
pub async fn meta_test(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<RuleTest>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Viewer).await?;
    crate::matching::validate(&b.rule.match_algo, &b.rule.match_text).map_err(bad)?;
    // Ein Hintergrund-Thread lässt sich nicht abbrechen: höchstens zwei Tests gleichzeitig und
    // einer je Person. Beides gilt, bis er wirklich fertig ist.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let mine = TestSlot::take(&user.id).ok_or_else(|| ApiError::Conflict("Der letzte Test läuft noch – bitte warte einen Moment.".into()))?;
    let permit = SLOTS.acquire().await.map_err(anyhow::Error::from)?;
    let max = if b.rule.match_algo == "regex" { 20_000 } else { 200_000 };
    let rule = crate::matching::Rule { id: String::new(), name: String::new(), algo: b.rule.match_algo, text: b.rule.match_text, insensitive: b.rule.match_insensitive };
    let text: String = b.text.chars().take(max).collect();
    let hit = tokio::task::spawn_blocking(move || {
        let _held = (permit, mine);
        crate::matching::matches(&rule, &text, &crate::matching::normalize(&text))
    })
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(json!({"match": hit})))
}

/// Laufender Regel-Test einer Person; gibt den Platz beim Verwerfen frei
struct TestSlot(String);

impl TestSlot {
    fn busy() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
        static BUSY: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
        BUSY.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn take(user: &str) -> Option<Self> {
        Self::busy().insert(user.to_string()).then(|| Self(user.to_string()))
    }
}

impl Drop for TestSlot {
    fn drop(&mut self) {
        Self::busy().remove(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Config;
    use axum::{
        body::Body,
        extract::ConnectInfo,
        http::{header, Request, StatusCode},
    };
    use std::{net::SocketAddr, sync::Arc};
    use tower::ServiceExt;

    struct T {
        state: AppState,
        _dir: tempfile::TempDir,
    }

    struct U {
        id: String,
        cookie: String,
        space: String,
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
            T { state, _dir: dir }
        }

        async fn user(&self, name: &str, admin: bool) -> U {
            let id = crate::auth::create_user(&self.state, name, "", "Testpasswort123!", admin).await.unwrap();
            let set = crate::auth::start_session(&self.state, &id, "127.0.0.1", "test").await.unwrap();
            let space = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&self.state.db).await.unwrap();
            U { id, cookie: set.split(';').next().unwrap().to_string(), space }
        }

        async fn call(&self, u: &U, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
            let mut req = Request::builder()
                .method(method)
                .uri(format!("/api{path}"))
                .header("x-nv-request", "1")
                .header(header::COOKIE, &u.cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) })
                .unwrap();
            req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
            let res = crate::router(self.state.clone()).oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), 10 * 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }

        async fn ok(&self, u: &U, method: &str, path: &str, body: Value) -> Value {
            let (s, v) = self.call(u, method, path, body).await;
            assert_eq!(s, StatusCode::OK, "{method} {path}: {v}");
            v
        }

        async fn space(&self, u: &U, name: &str) -> String {
            self.ok(u, "POST", "/spaces", json!({"name": name})).await["id"].as_str().unwrap().to_string()
        }

        async fn doc(&self, u: &U, space: &str, name: &str, text: &str) -> String {
            crate::documents::ingest(&self.state, space, Some(&u.id), name, text.as_bytes().to_vec(), crate::documents::NewDoc { source: "upload", ..Default::default() }).await.unwrap();
            sqlx::query_scalar("SELECT id FROM documents WHERE space_id = ? ORDER BY rowid DESC LIMIT 1").bind(space).fetch_one(&self.state.db).await.unwrap()
        }

        async fn count(&self, sql: &str, bind: &str) -> i64 {
            sqlx::query_scalar(sql).bind(bind).fetch_one(&self.state.db).await.unwrap()
        }
    }

    /// Ungefragt eingetragene Bereiche sind gekennzeichnet und stehen hinter den eigenen
    #[tokio::test]
    async fn fremder_bereich_ist_nie_der_erste() {
        let t = T::new().await;
        let mallory = t.user("mallory", false).await;
        let trap = t.space(&mallory, "Privat").await;
        let alice = t.user("alice", false).await;
        t.ok(&mallory, "PUT", &format!("/spaces/{trap}/members/{}", alice.id), json!({"role": "owner"})).await;
        let list = t.ok(&alice, "GET", "/spaces", Value::Null).await;
        assert_eq!(list[0]["id"], json!(alice.space));
        assert_eq!(list[0]["invited"], json!(false));
        assert_eq!(list[1]["id"], json!(trap));
        assert_eq!(list[1]["invited"], json!(true));
        // Rolle ändern ändert daran nichts – weder beim Eingeladenen noch bei sich selbst
        t.ok(&mallory, "PUT", &format!("/spaces/{trap}/members/{}", alice.id), json!({"role": "editor"})).await;
        t.ok(&mallory, "PUT", &format!("/spaces/{trap}/members/{}", mallory.id), json!({"role": "owner"})).await;
        assert_eq!(t.ok(&alice, "GET", "/spaces", Value::Null).await[1]["invited"], json!(true));
        assert!(t.ok(&mallory, "GET", "/spaces", Value::Null).await.as_array().unwrap().iter().all(|s| s["invited"] == json!(false)));
        // Der letzte Besitzer bleibt
        assert_eq!(t.call(&mallory, "DELETE", &format!("/spaces/{trap}/members/{}", mallory.id), Value::Null).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(t.call(&alice, "DELETE", &format!("/spaces/{trap}/members/{}", mallory.id), Value::Null).await.0, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn entfernen_beendet_nur_die_eigenen_links() {
        let t = T::new().await;
        let (alice, bob) = (t.user("alice", false).await, t.user("bob", false).await);
        let shared = t.space(&alice, "Familie").await;
        t.ok(&alice, "PUT", &format!("/spaces/{shared}/members/{}", bob.id), json!({"role": "editor"})).await;
        let doc = t.doc(&alice, &shared, "a.txt", "Gemeinsames Dokument").await;
        let own = t.doc(&bob, &bob.space, "b.txt", "Bobs Dokument").await;
        t.ok(&alice, "POST", "/shares", json!({"document_ids": [doc], "days": 7})).await;
        t.ok(&bob, "POST", "/shares", json!({"document_ids": [doc], "days": 7})).await;
        t.ok(&bob, "POST", "/shares", json!({"document_ids": [own], "days": 7})).await;
        let r = t.ok(&alice, "DELETE", &format!("/spaces/{shared}/members/{}", bob.id), Value::Null).await;
        assert_eq!(r["links_removed"], json!(1));
        assert_eq!(t.count("SELECT COUNT(*) FROM share_links WHERE created_by = ?", &bob.id).await, 1);
        assert_eq!(t.count("SELECT COUNT(*) FROM share_links WHERE created_by = ?", &alice.id).await, 1);
    }

    #[tokio::test]
    async fn kopierte_private_tags_gehen_vor_dem_teilen() {
        let t = T::new().await;
        let (alice, bob) = (t.user("alice", false).await, t.user("bob", false).await);
        t.ok(&alice, "POST", &format!("/spaces/{}/tags", alice.space), json!({"name": "Schulden", "match_algo": "any", "match_text": "Inkasso"})).await;
        t.ok(&alice, "POST", &format!("/spaces/{}/tags", alice.space), json!({"name": "Benutzt"})).await;
        let club = t.space(&alice, "Verein").await;
        t.ok(&alice, "POST", &format!("/spaces/{club}/tags"), json!({"name": "Protokoll"})).await;
        let doc = t.doc(&alice, &club, "a.txt", "Protokoll der Sitzung").await;
        sqlx::query("INSERT INTO document_tags (document_id, tag_id) SELECT ?, id FROM tags WHERE space_id = ? AND name = 'Benutzt'").bind(&doc).bind(&club).execute(&t.state.db).await.unwrap();
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name = 'Schulden'", &club).await, 1);
        t.ok(&alice, "PUT", &format!("/spaces/{club}/members/{}", bob.id), json!({"role": "viewer"})).await;
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name = 'Schulden'", &club).await, 0);
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name IN ('Benutzt', 'Protokoll')", &club).await, 2);
        // Das Original bleibt
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name = 'Schulden'", &alice.space).await, 1);
    }

    /// Anlegen ohne handelnde Person (Import, Erkennung) bleibt im Bereich
    #[tokio::test]
    async fn anlegen_wirkt_nur_im_bereich() {
        let t = T::new().await;
        let alice = t.user("alice", false).await;
        let second = t.space(&alice, "Zweiter").await;
        let (id, new) = insert_meta_new(&t.state.db, &alice.space, Meta::Tags, "Fremd", None).await.unwrap();
        assert!(new);
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name = 'Fremd'", &second).await, 0);
        sync_tag(&t.state.db, &alice.id, &alice.space, &id, None).await.unwrap();
        assert_eq!(t.count("SELECT COUNT(*) FROM tags WHERE space_id = ? AND name = 'Fremd'", &second).await, 1);
    }

    #[tokio::test]
    async fn umbenennen_und_loeschen_frischen_die_suche_auf() {
        let t = T::new().await;
        let alice = t.user("alice", false).await;
        let tag = t.ok(&alice, "POST", &format!("/spaces/{}/tags", alice.space), json!({"name": "Altname"})).await["id"].as_str().unwrap().to_string();
        let doc = t.doc(&alice, &alice.space, "a.txt", "Irgendein Text").await;
        sqlx::query("INSERT INTO document_tags (document_id, tag_id) VALUES (?, ?)").bind(&doc).bind(&tag).execute(&t.state.db).await.unwrap();
        let found = |q: &'static str| {
            let (t, alice) = (&t, &alice);
            async move { t.ok(alice, "GET", &format!("/documents?q={q}"), Value::Null).await["total"].as_i64().unwrap() }
        };
        t.ok(&alice, "PUT", &format!("/spaces/{}/tags/{tag}", alice.space), json!({"name": "Neuname"})).await;
        assert_eq!((found("Neuname").await, found("Altname").await), (1, 0));
        t.ok(&alice, "DELETE", &format!("/spaces/{}/tags/{tag}", alice.space), Value::Null).await;
        assert_eq!(found("Neuname").await, 0);
    }

    #[tokio::test]
    async fn hinweise_nur_im_eigenen_bereich_wegklicken() {
        let t = T::new().await;
        let (alice, mallory) = (t.user("alice", false).await, t.user("mallory", false).await);
        let doc = t.doc(&alice, &alice.space, "a.txt", "Rechnung").await;
        let (corr, _) = insert_meta_new(&t.state.db, &alice.space, Meta::Correspondents, "Telekom", None).await.unwrap();
        for key in [format!("price:{doc}"), format!("missing:{corr}:x:2026-01-01")] {
            assert_eq!(t.call(&mallory, "POST", "/notices/dismiss", json!({"key": key, "space_id": mallory.space})).await.0, StatusCode::NOT_FOUND, "{key}");
            t.ok(&alice, "POST", "/notices/dismiss", json!({"key": key, "space_id": alice.space})).await;
        }
    }

    #[tokio::test]
    async fn auslastung_nur_fuer_administratoren() {
        let t = T::new().await;
        let (admin, bob) = (t.user("admin", true).await, t.user("bob", false).await);
        let f = t.ok(&bob, "GET", "/settings/features", Value::Null).await;
        assert!(f["features"].is_object() && f["machine"].is_null() && f["ocr"].is_null(), "{f}");
        // Zahlen: nur aus den eigenen Bereichen
        let doc = t.doc(&admin, &admin.space, "a.txt", "Text").await;
        sqlx::query("UPDATE documents SET status = 'done', mime = 'application/pdf' WHERE id = ?").bind(&doc).execute(&t.state.db).await.unwrap();
        assert_eq!(t.ok(&bob, "GET", "/settings/features", Value::Null).await["reread"]["total"], json!(0));
        let f = t.ok(&admin, "GET", "/settings/features", Value::Null).await;
        assert!(f["machine"].is_object() && f["reread"]["total"] == json!(1), "{f}");
    }

    #[test]
    fn ein_test_je_person() {
        let a = TestSlot::take("a").unwrap();
        assert!(TestSlot::take("a").is_none());
        assert!(TestSlot::take("b").is_some());
        drop(a);
        assert!(TestSlot::take("a").is_some());
    }

    #[test]
    fn datum_ist_genau_zehn_zeichen() {
        assert!(crate::documents::valid_date("2026-02-28"));
        for d in ["", "2026-02-30", "2026-2-3", " 2026-02-28", "+12026-02-28", "2026-02-2 ", "0000000002026-02-28"] {
            assert!(!crate::documents::valid_date(d), "{d}");
        }
    }

    /// Migration 0031 auf Daten einer älteren Version
    #[tokio::test]
    async fn migration_kennzeichnet_eingeladene() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        let all = sqlx::migrate!("./migrations");
        for m in all.iter().filter(|m| m.version < 31) {
            sqlx::raw_sql(&m.sql).execute(&db).await.unwrap();
        }
        sqlx::raw_sql(
            "INSERT INTO users (id, username, password_hash, created_at) VALUES ('a', 'a', '', ''), ('m', 'm', '', '');
             INSERT INTO spaces (id, name, created_at) VALUES ('pa', 'x', ''), ('s', 's', ''), ('trap', 't', '');
             INSERT INTO space_members (space_id, user_id, role) VALUES ('pa', 'a', 'owner'), ('s', 'm', 'owner'), ('s', 'a', 'editor'), ('trap', 'a', 'owner');
             INSERT INTO audit_log (at, user_id, space_id, action, target) VALUES ('', 'm', 'trap', 'member.set', 'a');
             INSERT INTO deadlines (id, space_id, title, kind, due_date, created_at) VALUES ('d', 'pa', 't', 'other', '   2026-01-02', '');
             INSERT INTO notices_dismissed (key, space_id, at) VALUES ('price:x', 'pa', '');",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::raw_sql(&all.iter().find(|m| m.version == 31).unwrap().sql).execute(&db).await.unwrap();
        let invited: Vec<(String, String)> = sqlx::query_as("SELECT space_id, user_id FROM space_members WHERE invited = 1 ORDER BY space_id").fetch_all(&db).await.unwrap();
        assert_eq!(invited, [("s".to_string(), "a".to_string()), ("trap".to_string(), "a".to_string())]);
        assert_eq!(sqlx::query_scalar::<_, String>("SELECT due_date FROM deadlines").fetch_one(&db).await.unwrap(), "2026-01-02");
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM notices_dismissed").fetch_one(&db).await.unwrap(), 1);
    }
}
