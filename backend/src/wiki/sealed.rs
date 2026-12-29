//! Encrypted wikis: shared spaces of hazel-cms whose pages are a collection of their own (`wiki/sealed.yaml`), written
//! and read by the browser alone (frontend/src/lib/sealed.ts). Each has a random key, kept here once per member as an
//! OpenPGP message to that member's own keys, those of encrypted mail; the server can open neither.
//!
//! Images and PDFs are encrypted as well (`?opaque=true`: hazel-cms does not look into them, and Caley cannot tell what
//! they are either); each page names those it uses in a field of its own, since hazel-cms deletes files that none does.
//! The server sees the wiki's name and members, the tree without its titles, how large each text and file is and which
//! page a file is on, and who saved when.
//! `guard` holds the spaces apart: an encrypted one takes no readable page or file, by whatever client, and an ordinary
//! one no encrypted page. Everything else of Caley that reads wikis (agents, the pages that link to a mail, the lists of
//! wikis to add to) goes by `wikis_of` or hazel-cms's list of spaces, and neither names an encrypted wiki.

use std::collections::HashSet;

use axum::Json;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hazel_cms::SpaceRole;
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{HOME, MAX_PAGE_BYTES, UPLOAD_PATH};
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

/// Why a write to a space is refused, for one that is `encrypted` or not.
fn refusal(path: &str, query: &str, encrypted: bool) -> Option<&'static str> {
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
        None if path == UPLOAD_PATH => match (encrypted, is_opaque(query)) {
            (true, false) => Some("this wiki takes encrypted files only"),
            (false, true) => Some("this wiki is not encrypted"),
            _ => None,
        },
        None if encrypted && parts.iter().any(|p| p == "members") => {
            Some("an encrypted wiki cannot be shared yet")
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
        .find_map(|space| refusal(&path, &query, encrypted.contains(space)));
    if let Some(message) = refused {
        let body = serde_json::json!({ "code": "encrypted_wiki", "message": message });
        return (StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    // (the space in the path alone: that is the one hazel-cms deletes)
    let deletes = path
        .strip_prefix(SPACES_PATH)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|id| request.method() == Method::DELETE && !id.contains('/'))
        .map(str::to_owned);
    let response = next.run(request).await;
    if let Some(space) = deletes
        && response.status().is_success()
        && let Err(e) = forget(&db, &space).await
    {
        eprintln!("[wiki] the keys of a deleted wiki: {e}");
    }
    response
}

async fn forget(db: &SqlitePool, space: &str) -> sqlx::Result<()> {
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
        let key: Option<(String,)> = sqlx::query_as(
            "SELECT message FROM encrypted_wiki_keys WHERE space = ? AND user_id = ?",
        )
        .bind(&space.id)
        .bind(user)
        .fetch_optional(&state.db)
        .await?;
        wikis.push(EncryptedWiki {
            role: role_name(&role),
            space: space.id,
            name: space.name,
            key: key.map(|(message,)| message),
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
    })
    .into_response()
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct WikiKey {
    pub space: String,
    /// an armored OpenPGP message
    pub key: String,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct WikiKeys {
    pub keys: Vec<WikiKey>,
}

/// Stores the user's own copies of the keys of encrypted wikis, all or none: a new wiki's, or every wiki's when the keys
/// they are encrypted to change.
#[utoipa::path(
    put,
    path = "/wiki/encrypted/keys",
    request_body = WikiKeys,
    responses(
        (status = 200, body = StatusOk),
        (status = 400, body = ApiError, description = "not an OpenPGP message, or too much"),
        (status = 404, body = ApiError, description = "not an encrypted wiki of the user's"),
        (status = 500, body = ApiError)
    )
)]
pub async fn store_keys(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<WikiKeys>,
) -> Response {
    let is_message = |key: &str| {
        key.len() <= MAX_KEY_BYTES && key.trim_start().starts_with("-----BEGIN PGP MESSAGE-----")
    };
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
        for key in &body.keys {
            sqlx::query(
                "INSERT INTO encrypted_wiki_keys (space, user_id, message) VALUES (?, ?, ?)
                 ON CONFLICT (space, user_id) DO UPDATE SET message = excluded.message",
            )
            .bind(&key.space)
            .bind(&user.user_id)
            .bind(&key.key)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    };
    match stored.await {
        Ok(()) => Json(StatusOk::OK).into_response(),
        Err(e) => failed("the key of an encrypted wiki", e),
    }
}

/// This module's routes, for signed-in users, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(store_keys))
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
        let refused = |path: &str, encrypted| refusal(path, "", encrypted).is_some();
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
        let upload = |query, encrypted| refusal(UPLOAD_PATH, query, encrypted).is_some();
        for query in ["opaque=true", "space=s&op%61que=true"] {
            assert!(!upload(query, true) && upload(query, false));
        }
        assert!(upload("opaque=false", true) && !upload("opaque=false", false));
        assert!(refused("/admin/api/spaces/s/members", true));
        assert!(!refused("/admin/api/spaces/s", true));
    }
}
