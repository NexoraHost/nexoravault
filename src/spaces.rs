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
}

pub async fn list(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<SpaceRow>>> {
    let rows = sqlx::query_as(
        "SELECT s.id, s.name, m.role,
            (SELECT COUNT(*) FROM space_members x WHERE x.space_id = s.id) AS members,
            (SELECT COUNT(*) FROM documents d WHERE d.space_id = s.id) AS documents, s.mirror, s.mirror_template,
            s.auto_tags, s.auto_correspondents, s.auto_types, s.auto_paths
         FROM spaces s JOIN space_members m ON m.space_id = s.id AND m.user_id = ?
         ORDER BY s.created_at",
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
    sqlx::query("DELETE FROM spaces WHERE id = ?").bind(&id).execute(&state.db).await?;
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
    require_space(&state, &user, &id, Role::Owner).await?;
    let role = Role::parse(&b.role).ok_or_else(|| bad("Unbekannte Rolle"))?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND disabled = 0)").bind(&member).fetch_one(&state.db).await?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    if member == user.id && role != Role::Owner {
        ensure_other_owner(&state, &id, &user.id).await?;
    }
    sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, ?) ON CONFLICT (space_id, user_id) DO UPDATE SET role = excluded.role")
        .bind(&id)
        .bind(&member)
        .bind(role.as_str())
        .execute(&state.db)
        .await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "member.set", &member, role.as_str()).await;
    Ok(Json(json!({"ok": true})))
}

async fn ensure_other_owner(state: &AppState, space: &str, user: &str) -> ApiResult<()> {
    let others: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_members WHERE space_id = ? AND role = 'owner' AND user_id <> ?").bind(space).bind(user).fetch_one(&state.db).await?;
    if others == 0 {
        return Err(bad("Ein Bereich braucht mindestens einen Besitzer"));
    }
    Ok(())
}

/// Mitglied entfernen (Besitzer) oder selbst austreten (jeder).
pub async fn remove_member(State(state): State<AppState>, user: CurrentUser, Path((id, member)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let my_role = require_space(&state, &user, &id, Role::Viewer).await?;
    if member != user.id && my_role != Role::Owner {
        return Err(ApiError::Forbidden);
    }
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM space_members WHERE space_id = ? AND user_id = ?").bind(&id).bind(&member).fetch_optional(&state.db).await?;
    if role.as_deref() == Some("owner") {
        ensure_other_owner(&state, &id, &member).await?;
    }
    sqlx::query("DELETE FROM space_members WHERE space_id = ? AND user_id = ?").bind(&id).bind(&member).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "member.remove", &member, "").await;
    Ok(Json(json!({"ok": true})))
}

// ---------- Tags gelten in allen eigenen Bereichen ----------
//
// Tags werden weiter je Bereich gespeichert (so sieht niemand Tags aus Bereichen, die ihn nichts
// angehen), aber über alle Bereiche, die einem gehören, gleich gehalten: Anlegen, Umbenennen,
// Farbe, Regel und Löschen wirken in allen eigenen Bereichen. Bereiche anderer, in denen man nur
// mitarbeitet, bekommen die eigenen Tags nicht.

/// Die anderen Bereiche, die mit `space` gleiche Tags haben: alle, die `user` gehören – aber nur,
/// wenn `space` selbst ihm gehört.
pub async fn tag_siblings(db: &sqlx::SqlitePool, user: &str, space: &str) -> ApiResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT m.space_id FROM space_members m
         WHERE m.user_id = ?1 AND m.role = 'owner' AND m.space_id <> ?2
           AND EXISTS (SELECT 1 FROM space_members o WHERE o.space_id = ?2 AND o.user_id = ?1 AND o.role = 'owner')",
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

/// Tags und Absender gelten in allen eigenen Bereichen
fn shared(meta: Meta) -> bool {
    matches!(meta, Meta::Tags | Meta::Correspondents)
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
    sync_meta(db, user, space, Meta::Tags, tag_id, old_name).await
}

/// Tag oder Absender in die anderen eigenen Bereiche übertragen.
pub async fn sync_meta(db: &sqlx::SqlitePool, user: &str, space: &str, meta: Meta, item: &str, old_name: Option<&str>) -> ApiResult<()> {
    if !shared(meta) {
        return Ok(());
    }
    let table = meta.table();
    let Some(def) = tag_def(db, meta, item).await? else { return Ok(()) };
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
                    sqlx::query(&format!("UPDATE {table} SET name = ? WHERE id = ?")).bind(&def.name).bind(&id).execute(db).await?;
                }
                id
            }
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
        if old_name.is_some() {
            crate::documents::reindex_space(db, Some(&other)).await?;
        }
    }
    Ok(())
}

/// Gleichnamige Tags bzw. Absender in den anderen eigenen Bereichen löschen.
async fn sync_tag_delete(db: &sqlx::SqlitePool, user: &str, space: &str, meta: Meta, name: &str) -> ApiResult<()> {
    for other in tag_siblings(db, user, space).await? {
        sqlx::query(&format!("DELETE FROM {} WHERE space_id = ? AND name = ? COLLATE NOCASE", meta.table())).bind(&other).bind(name).execute(db).await?;
        crate::matching::forget(&other);
        crate::documents::reindex_space(db, Some(&other)).await?;
    }
    Ok(())
}

/// Neuer Bereich: alle Tags aus den anderen eigenen Bereichen übernehmen.
async fn copy_tags_into(db: &sqlx::SqlitePool, user: &str, space: &str) -> ApiResult<()> {
    let defs: Vec<TagDef> = sqlx::query_as(
        "SELECT t.name, t.color, t.match_algo, t.match_text, t.match_insensitive, t.is_inbox FROM tags t
         JOIN space_members m ON m.space_id = t.space_id AND m.user_id = ? AND m.role = 'owner'
         WHERE t.space_id <> ? ORDER BY t.rowid",
    )
    .bind(user)
    .bind(space)
    .fetch_all(db)
    .await?;
    for d in defs {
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
    // Absender genauso
    let defs: Vec<TagDef> = sqlx::query_as(
        "SELECT c.name, '' AS color, c.match_algo, c.match_text, c.match_insensitive, 0 AS is_inbox FROM correspondents c
         JOIN space_members m ON m.space_id = c.space_id AND m.user_id = ? AND m.role = 'owner'
         WHERE c.space_id <> ? ORDER BY c.rowid",
    )
    .bind(user)
    .bind(space)
    .fetch_all(db)
    .await?;
    for d in defs {
        let (id, created) = insert_row(db, space, Meta::Correspondents, &d.name, None).await?;
        if created {
            sqlx::query("UPDATE correspondents SET match_algo = ?, match_text = ?, match_insensitive = ? WHERE id = ?")
                .bind(&d.match_algo)
                .bind(&d.match_text)
                .bind(d.match_insensitive)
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

/// Wie [`insert_meta`], sagt zusätzlich, ob der Eintrag neu ist. Neue Tags und Absender
/// (auch automatisch erkannte) kommen in alle anderen Bereiche derselben Besitzerin.
pub async fn insert_meta_new(db: &sqlx::SqlitePool, space: &str, meta: Meta, name: &str, color: Option<&str>) -> ApiResult<(String, bool)> {
    let (id, created) = insert_row(db, space, meta, name, color).await?;
    if created && shared(meta) {
        let owner: Option<String> = sqlx::query_scalar("SELECT user_id FROM space_members WHERE space_id = ? AND role = 'owner' LIMIT 1").bind(space).fetch_optional(db).await?;
        if let Some(owner) = owner {
            for other in tag_siblings(db, &owner, space).await? {
                insert_row(db, &other, meta, name, color).await?;
                crate::matching::forget(&other);
            }
        }
    }
    Ok((id, created))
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
    sync_meta(&state.db, &user.id, &id, meta, &item, old_name.as_deref()).await?;
    crate::matching::forget(&id);
    crate::documents::reindex_space(&state.db, Some(&id)).await?;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

pub async fn meta_delete(State(state): State<AppState>, user: CurrentUser, Path((id, kind, item)): Path<(String, String, String)>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Editor).await?;
    let meta = Meta::from_path(&kind)?;
    let name: Option<String> = sqlx::query_scalar(&format!("SELECT name FROM {} WHERE id = ? AND space_id = ?", meta.table())).bind(&item).bind(&id).fetch_optional(&state.db).await?;
    sqlx::query(&format!("DELETE FROM {} WHERE id = ? AND space_id = ?", meta.table())).bind(&item).bind(&id).execute(&state.db).await?;
    if let (true, Some(name)) = (shared(meta), name) {
        sync_tag_delete(&state.db, &user.id, &id, meta, &name).await?;
    }
    crate::matching::forget(&id);
    crate::documents::reindex_space(&state.db, Some(&id)).await?;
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
    let rule = crate::matching::Rule { id: String::new(), name: String::new(), algo: b.rule.match_algo, text: b.rule.match_text, insensitive: b.rule.match_insensitive };
    let text: String = b.text.chars().take(200_000).collect();
    let hit = tokio::task::spawn_blocking(move || crate::matching::matches(&rule, &text, &crate::matching::normalize(&text))).await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({"match": hit})))
}
