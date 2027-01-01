//! Encrypted wikis: shared spaces of hazel-cms whose pages are a collection of their own (`wiki/sealed.yaml`), written
//! and read by the browser alone (frontend/src/lib/sealed.ts). Each has a random key, kept here once per member as an
//! OpenPGP message to that member's own keys, those of encrypted mail; the server can open neither. `members` adds people
//! and takes them out, which gives those who stay a new key; `live` passes on what people type at the same time.
//!
//! Images and PDFs are encrypted as well (`?opaque=true`: hazel-cms does not look into them, and Caley cannot tell what
//! they are either); each page names those it uses in a field of its own, since hazel-cms deletes files that none does.
//! The server sees the wiki's name and members, the tree without its titles, how large each text and file is and which
//! page a file is on, and who saved when.
//! `guard` holds the spaces apart: an encrypted one takes no readable page or file, by whatever client, and an ordinary
//! one no encrypted page. Everything else of Caley that reads wikis (agents, the pages that link to a mail, the lists of
//! wikis to add to) goes by `wikis_of` or hazel-cms's list of spaces, and neither names an encrypted wiki.

pub mod live;
pub mod members;

use std::collections::HashSet;

use axum::Json;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hazel_cms::{Cms, SpaceRole};
use hazel_cms_store::{MediaQuery, StoreError};
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{HOME, MAX_PAGE_BYTES, PARTS_PATH, UPLOAD_PATH};
use crate::api::{ApiError, StatusOk};
use crate::oidc::{AppState, CurrentUser};

/// The collection of the encrypted pages.
pub(super) const COLLECTION: &str = "sealed";
const SPACES_PATH: &str = "/admin/api/spaces";
/// The longest name of a wiki, as hazel-cms takes it.
const MAX_NAME: usize = 100;
/// The longest key message: the wiki's key encrypted to a user's keys, some hundred bytes each.
const MAX_KEY_BYTES: usize = 64 << 10;
/// How many keys one request may store.
const MAX_KEYS: usize = 1000;
/// The header that says which of the wiki's keys (`generation`) a page or file is encrypted with.
const KEY_HEADER: &str = "x-wiki-key";

/// The ids of the encrypted wikis among `spaces`.
async fn encrypted_among(db: &SqlitePool, spaces: &[String]) -> sqlx::Result<HashSet<String>> {
    let mut found = HashSet::new();
    for space in spaces {
        let is: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM encrypted_wikis WHERE space = ?")
            .bind(space)
            .fetch_optional(db)
            .await?;
        if is.is_some() {
            found.insert(space.clone());
        }
    }
    Ok(found)
}

/// Whether the space is an encrypted wiki.
pub(super) async fn is_encrypted(db: &SqlitePool, space: &str) -> sqlx::Result<bool> {
    Ok(!encrypted_among(db, &[space.to_owned()]).await?.is_empty())
}

/// Keeps the files of the wikis in which something typed is not saved yet (`encrypted_wiki_live`) for another day. hazel-cms
/// deletes files that no page names, and looks into unsaved texts for that; those of an encrypted wiki nobody can read
/// here, so any of its files may be in one.
pub(super) async fn keep_files_of_unsaved(cms: &Cms, db: &SqlitePool) -> anyhow::Result<()> {
    let spaces: Vec<String> = sqlx::query_scalar("SELECT DISTINCT space FROM encrypted_wiki_live")
        .fetch_all(db)
        .await?;
    let store = cms.store();
    for id in spaces {
        let Some(space) = store.get_space(&id).await? else {
            continue;
        };
        let mut query = MediaQuery {
            space: Some(space.scope),
            space_only: true,
            limit: 500,
            ..Default::default()
        };
        loop {
            let files = store.list_media(&query).await?;
            for file in &files {
                // (an update to what it is already: the time it has been unused starts again)
                let same =
                    store.update_media(&file.id, &file.alt, &file.filename, &file.updated_at);
                match same.await {
                    Ok(_) | Err(StoreError::NotFound) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            match files.last() {
                Some(last) => query.before = Some(last.id.clone()),
                None => break,
            }
        }
    }
    Ok(())
}

/// Every space a request names, in its path or its query, as hazel-cms would read them; the user's own without any.
fn spaces_named(path: &str, query: &str) -> Vec<String> {
    let decoded = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8_lossy()
            .into_owned()
    };
    let mut named: Vec<String> = path
        .strip_prefix(SPACES_PATH)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.split('/').next())
        .map(decoded)
        .into_iter()
        .collect();
    named.extend(
        url::form_urlencoded::parse(query.as_bytes())
            .filter(|(name, _)| name == "space")
            .map(|(_, value)| value.into_owned()),
    );
    if named.is_empty() {
        named.push(HOME.to_owned());
    }
    named
}

/// Whether an upload asks hazel-cms to store the file without looking into it.
fn is_opaque(query: &str) -> bool {
    url::form_urlencoded::parse(query.as_bytes())
        .any(|(name, value)| name == "opaque" && value != "false")
}

/// Whether a request brings a text or a file: `…/sealed/entries` (POST), `…/sealed/entries/{id}` (PATCH), an upload,
/// one in parts from its beginning to its end.
fn brings_ciphertext(method: &Method, path: &str) -> bool {
    match *method {
        Method::POST | Method::PATCH if path.starts_with(PARTS_PATH) => true,
        Method::POST => path == UPLOAD_PATH || path.trim_end_matches('/').ends_with("/entries"),
        Method::PATCH => path.contains("/entries/"),
        _ => false,
    }
}

/// Why a write to a space is refused, for one that is `encrypted` or not.
fn refusal(method: &Method, path: &str, query: &str, encrypted: bool) -> Option<&'static str> {
    // (hazel-cms decodes what stands between the slashes: a name written `p%61ges` is that collection too)
    let parts: Vec<_> = path
        .split('/')
        .skip(1)
        .map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy())
        .collect();
    let collection = parts
        .iter()
        .position(|p| p == "collections")
        .and_then(|at| parts.get(at + 1));
    let last = parts.last().map(AsRef::as_ref);
    match collection {
        // the live text is merged on the server, and an import reads files of notes
        Some(c) if c == COLLECTION => match last {
            _ if !encrypted => Some("this wiki is not encrypted"),
            Some("live" | "import") => Some("not in an encrypted wiki"),
            _ => None,
        },
        Some(_) if encrypted => Some("this wiki takes encrypted pages only"),
        Some(_) => None,
        // (in the others too a file may be stored as it comes: one that is only downloaded)
        None if path == UPLOAD_PATH => {
            (encrypted && !is_opaque(query)).then_some("this wiki takes encrypted files only")
        }
        // (a role alone can be changed there)
        None if encrypted && method != Method::PATCH && parts.iter().any(|p| p == "members") => {
            Some("use /api/wiki/encrypted/member: a member needs the wiki's key")
        }
        None => None,
    }
}

/// Keeps readable content out of encrypted wikis and encrypted pages out of the others, and leaves the encrypted ones
/// out of hazel-cms's list of spaces (`GET /api/wiki/encrypted` has them).
pub(super) async fn guard(State(db): State<SqlitePool>, request: Request, next: Next) -> Response {
    let failed = |e: &dyn std::fmt::Display| {
        eprintln!("[wiki] encrypted wikis: {e}");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    };
    let path = request.uri().path().to_owned();
    if request.method() == Method::GET && path.trim_end_matches('/') == SPACES_PATH {
        return match without_encrypted(&db, next.run(request).await).await {
            Ok(response) => response,
            Err(e) => failed(&e),
        };
    }
    // the live text's WebSocket is a GET, and it writes
    let reads = matches!(*request.method(), Method::GET | Method::HEAD) && !path.ends_with("/live");
    if reads {
        return next.run(request).await;
    }
    let query = request.uri().query().unwrap_or_default().to_owned();
    let named = spaces_named(&path, &query);
    let encrypted = match encrypted_among(&db, &named).await {
        Ok(found) => found,
        Err(e) => return failed(&e),
    };
    let refused = named
        .iter()
        .find_map(|space| refusal(request.method(), &path, &query, encrypted.contains(space)));
    if let Some(message) = refused {
        let body = serde_json::json!({ "code": "encrypted_wiki", "message": message });
        return (StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    // what is written with a key that someone taken out still has would be open to them
    if brings_ciphertext(request.method(), &path) {
        let with = request.headers().get(KEY_HEADER);
        let with = with.and_then(|v| v.to_str().ok()?.parse::<i64>().ok());
        for space in &encrypted {
            match generation_of(&db, space).await {
                Ok(now) if now == with => {}
                Ok(_) => {
                    let message = "the wiki has another key now";
                    let body = serde_json::json!({ "code": KEY_CHANGED, "message": message });
                    return (StatusCode::CONFLICT, Json(body)).into_response();
                }
                Err(e) => return failed(&e),
            }
        }
    }
    // (the space in the path alone: that is the one hazel-cms deletes)
    let deletes = path
        .strip_prefix(SPACES_PATH)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|id| request.method() == Method::DELETE && !id.contains('/'))
        .map(str::to_owned);
    // a page on its way to the trash
    let page = path
        .split_once("/collections/sealed/entries/")
        .filter(|(_, id)| request.method() == Method::DELETE && !id.contains('/'))
        .map(|(_, id)| id.to_owned());
    let response = next.run(request).await;
    if let Some(space) = deletes
        && response.status().is_success()
        && let Err(e) = forget(&db, &space).await
    {
        eprintln!("[wiki] the keys of a deleted wiki: {e}");
    }
    if let Some(page) = page
        && response.status().is_success()
    {
        for space in &encrypted {
            if let Err(e) = live::forget_page(&db, space, &page).await {
                eprintln!("[wiki] what was typed into a deleted page stays: {e}");
            }
        }
    }
    response
}

/// The code of the 409 for what is encrypted with an earlier key of the wiki, or none that is named.
const KEY_CHANGED: &str = "wiki_key_changed";

/// The number of the wiki's key now.
async fn generation_of(db: &SqlitePool, space: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT generation FROM encrypted_wikis WHERE space = ?")
        .bind(space)
        .fetch_optional(db)
        .await
}

pub(super) async fn forget(db: &SqlitePool, space: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM encrypted_wikis WHERE space = ?")
        .bind(space)
        .execute(db)
        .await?;
    Ok(())
}

/// hazel-cms's list of spaces without the encrypted ones.
async fn without_encrypted(db: &SqlitePool, response: Response) -> anyhow::Result<Response> {
    if !response.status().is_success() {
        return Ok(response);
    }
    let (mut parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, MAX_PAGE_BYTES).await?;
    let mut list: serde_json::Value = serde_json::from_slice(&bytes)?;
    if let Some(items) = list["items"].as_array_mut() {
        let ids: Vec<String> = items
            .iter()
            .filter_map(|s| s["id"].as_str().map(str::to_owned))
            .collect();
        let encrypted = encrypted_among(db, &ids).await?;
        items.retain(|s| s["id"].as_str().is_none_or(|id| !encrypted.contains(id)));
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::ETAG);
    Ok(Response::from_parts(parts, Body::from(list.to_string())))
}

/// An encrypted wiki the user is in.
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct EncryptedWiki {
    /// what `?space=` names it by
    pub space: String,
    /// its name, which is not encrypted
    pub name: String,
    /// `owner`, `editor` or `viewer`
    pub role: String,
    /// the wiki's key: an armored OpenPGP message to the user's own keys, signed by one of them; null when none was stored
    #[schema(required)]
    pub key: Option<String>,
    /// the number of the newest key in `key`; 0 without one
    pub key_generation: i64,
    /// the number of the wiki's key now: with an earlier one only what was written before can be read
    pub generation: i64,
    /// the key as an owner gave it, until the user's browser has made its own copy; null when there is none
    #[schema(required)]
    pub offer: Option<WikiKeyOffer>,
    /// whether somebody has left since the last key was made: an owner is to make a new one
    pub renew: bool,
}

/// An encrypted wiki's key from an owner.
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct WikiKeyOffer {
    /// an armored OpenPGP message to a key of the user's, signed by `from`
    pub message: String,
    pub from: members::WikiPerson,
}

fn role_name(role: &SpaceRole) -> String {
    match role {
        SpaceRole::Owner => "owner",
        SpaceRole::Editor => "editor",
        SpaceRole::Viewer => "viewer",
    }
    .to_owned()
}

/// The encrypted wikis `user` is in, with their copy of each key.
async fn encrypted_wikis_of(state: &AppState, user: &str) -> anyhow::Result<Vec<EncryptedWiki>> {
    let mut wikis = Vec::new();
    for (space, role) in state.wiki.spaces_of(user).await? {
        if !is_encrypted(&state.db, &space.id).await? {
            continue;
        }
        let key: Option<(String, i64)> = sqlx::query_as(
            "SELECT message, generation FROM encrypted_wiki_keys WHERE space = ? AND user_id = ?",
        )
        .bind(&space.id)
        .bind(user)
        .fetch_optional(&state.db)
        .await?;
        let offer: Option<(String, String)> = sqlx::query_as(
            "SELECT message, from_user FROM encrypted_wiki_offers WHERE space = ? AND user_id = ?",
        )
        .bind(&space.id)
        .bind(user)
        .fetch_optional(&state.db)
        .await?;
        let offer = match offer {
            Some((message, from)) => Some(WikiKeyOffer {
                message,
                from: members::person(&state.db, &from).await?,
            }),
            None => None,
        };
        let (generation, renew): (i64, bool) =
            sqlx::query_as("SELECT generation, renew FROM encrypted_wikis WHERE space = ?")
                .bind(&space.id)
                .fetch_one(&state.db)
                .await?;
        wikis.push(EncryptedWiki {
            role: role_name(&role),
            space: space.id,
            name: space.name,
            key_generation: key.as_ref().map_or(0, |(_, generation)| *generation),
            key: key.map(|(message, _)| message),
            generation,
            offer,
            renew,
        });
    }
    Ok(wikis)
}

fn failed(what: &str, e: impl std::fmt::Display) -> Response {
    eprintln!("[wiki] {what}: {e}");
    let error = ApiError::new("internal error");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(error)).into_response()
}

/// The encrypted wikis the user is in. hazel-cms's list of spaces does not name them.
#[utoipa::path(
    get,
    path = "/wiki/encrypted",
    responses(
        (status = 200, body = Vec<EncryptedWiki>),
        (status = 500, body = ApiError)
    )
)]
pub async fn list(State(state): State<AppState>, user: CurrentUser) -> Response {
    match encrypted_wikis_of(&state, &user.user_id).await {
        Ok(wikis) => Json(wikis).into_response(),
        Err(e) => failed("encrypted wikis", e),
    }
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct NewEncryptedWiki {
    /// 1 to 100 characters
    pub name: String,
}

/// Makes an encrypted wiki that the user owns, still without a key: the browser binds the key to the wiki's id, so it
/// stores the key next (`PUT /wiki/encrypted/keys`). A wiki that is there cannot become an encrypted one.
#[utoipa::path(
    post,
    path = "/wiki/encrypted",
    request_body = NewEncryptedWiki,
    responses(
        (status = 200, body = EncryptedWiki),
        (status = 400, body = ApiError, description = "no name, or one too long"),
        (status = 500, body = ApiError)
    )
)]
pub async fn create(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<NewEncryptedWiki>,
) -> Response {
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return (StatusCode::BAD_REQUEST, Json(ApiError::new("invalid name"))).into_response();
    }
    let owner = (&user.user_id, user.display_name.as_deref());
    let space = match state.wiki.create_space(name, owner.0, owner.1).await {
        Ok(space) => space,
        Err(e) => return failed("a new encrypted wiki", e),
    };
    let marked = sqlx::query("INSERT INTO encrypted_wikis (space) VALUES (?)")
        .bind(&space.id)
        .execute(&state.db)
        .await;
    if let Err(e) = marked {
        // an ordinary wiki of this name would take readable pages
        if let Err(e) = state.wiki.delete_space(&space.id, &user.user_id).await {
            eprintln!("[wiki] a wiki that could not be made encrypted stays: {e}");
        }
        return failed("a new encrypted wiki", e);
    }
    Json(EncryptedWiki {
        space: space.id,
        name: space.name,
        role: role_name(&SpaceRole::Owner),
        key: None,
        key_generation: 0,
        generation: 1,
        offer: None,
        renew: false,
    })
    .into_response()
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct WikiKey {
    pub space: String,
    /// an armored OpenPGP message
    pub key: String,
    /// the number of the newest key in it (`EncryptedWiki.generation`)
    pub generation: i64,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct WikiKeys {
    pub keys: Vec<WikiKey>,
}

fn is_message(key: &str) -> bool {
    key.len() <= MAX_KEY_BYTES && key.trim_start().starts_with("-----BEGIN PGP MESSAGE-----")
}

/// Keeps a user's own copy of a wiki's key; false when they have a newer one. What an owner gave them has served then.
async fn keep(
    tx: &mut sqlx::SqliteConnection,
    space: &str,
    user: &str,
    generation: i64,
    message: &str,
) -> sqlx::Result<bool> {
    let kept = sqlx::query(
        "INSERT INTO encrypted_wiki_keys (space, user_id, message, generation) VALUES (?, ?, ?, ?)
         ON CONFLICT (space, user_id) DO UPDATE SET message = excluded.message, generation = excluded.generation
            WHERE excluded.generation >= encrypted_wiki_keys.generation",
    )
    .bind(space)
    .bind(user)
    .bind(message)
    .bind(generation)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM encrypted_wiki_offers WHERE space = ? AND user_id = ? AND generation <= ?",
    )
    .bind(space)
    .bind(user)
    .bind(generation)
    .execute(&mut *tx)
    .await?;
    Ok(kept.rows_affected() > 0)
}

/// Stores the user's own copies of the keys of encrypted wikis, all or none: a new wiki's, one an owner gave them, or
/// every wiki's when the keys they are encrypted to change.
#[utoipa::path(
    put,
    path = "/wiki/encrypted/keys",
    request_body = WikiKeys,
    responses(
        (status = 200, body = StatusOk),
        (status = 400, body = ApiError, description = "not an OpenPGP message, or too much"),
        (status = 404, body = ApiError, description = "not an encrypted wiki of the user's"),
        (status = 409, body = ApiError, description = "`wiki_key_changed`: there is a newer key, or none of that number"),
        (status = 500, body = ApiError)
    )
)]
pub async fn store_keys(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<WikiKeys>,
) -> Response {
    if body.keys.len() > MAX_KEYS || !body.keys.iter().all(|k| is_message(&k.key)) {
        return (StatusCode::BAD_REQUEST, Json(ApiError::new("invalid key"))).into_response();
    }
    let own = match encrypted_wikis_of(&state, &user.user_id).await {
        Ok(own) => own,
        Err(e) => return failed("encrypted wikis", e),
    };
    if !body
        .keys
        .iter()
        .all(|k| own.iter().any(|w| w.space == k.space))
    {
        return (StatusCode::NOT_FOUND, Json(ApiError::new("not found"))).into_response();
    }
    let stored = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        for WikiKey {
            space,
            key,
            generation,
        } in &body.keys
        {
            let now: Option<i64> =
                sqlx::query_scalar("SELECT generation FROM encrypted_wikis WHERE space = ?")
                    .bind(space)
                    .fetch_optional(&mut *tx)
                    .await?;
            if !now.is_some_and(|now| (1..=now).contains(generation))
                || !keep(&mut tx, space, &user.user_id, *generation, key).await?
            {
                return anyhow::Ok(false);
            }
        }
        tx.commit().await?;
        anyhow::Ok(true)
    };
    match stored.await {
        Ok(false) => (StatusCode::CONFLICT, Json(ApiError::new(KEY_CHANGED))).into_response(),
        Ok(true) => Json(StatusOk::OK).into_response(),
        Err(e) => failed("the key of an encrypted wiki", e),
    }
}

/// This module's routes, for signed-in users, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(store_keys))
        .route("/wiki/encrypted/live", get(live::connect))
        .merge(members::routes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spaces_a_request_names() {
        let named = |path: &str, query: &str| spaces_named(path, query).join(" ");
        assert_eq!(named("/admin/api/collections/pages/entries", ""), "home");
        assert_eq!(named("/admin/api/media", "a=b&space=s1"), "s1");
        assert_eq!(named("/admin/api/media", "sp%61ce=s%31&space=s2"), "s1 s2");
        let path = "/admin/api/spaces/s1/collections/pages/entries";
        assert_eq!(named(path, "space=home"), "s1 home");
    }

    #[test]
    fn what_is_refused() {
        let refused = |path: &str, encrypted| refusal(&Method::POST, path, "", encrypted).is_some();
        let sealed = "/admin/api/collections/sealed/entries";
        let pages = "/admin/api/collections/pages/entries";
        assert!(!refused(sealed, true) && refused(sealed, false));
        assert!(refused(pages, true) && !refused(pages, false));
        assert!(refused(
            "/admin/api/spaces/s/collections/p%61ges/entries",
            true
        ));
        assert!(refused("/admin/api/collections/seale%64/entries", false));
        assert!(refused(&format!("{sealed}/a/live"), true));
        assert!(refused("/admin/api/collections/sealed/import", true));
        assert!(refused("/admin/api/media", true) && !refused("/admin/api/media", false));
        let upload =
            |query, encrypted| refusal(&Method::POST, UPLOAD_PATH, query, encrypted).is_some();
        for query in ["opaque=true", "space=s&op%61que=true"] {
            assert!(!upload(query, true) && !upload(query, false));
        }
        assert!(upload("opaque=false", true) && !upload("opaque=false", false));
        let members = "/admin/api/spaces/s/members";
        assert!(refused(members, true) && !refused(members, false));
        let one = format!("{members}/u");
        assert!(refusal(&Method::DELETE, &one, "", true).is_some());
        assert!(refusal(&Method::PATCH, &one, "", true).is_none());
        assert!(!refused("/admin/api/spaces/s", true));
    }
}
