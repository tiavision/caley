//! File storages the user connected by WebDAV (Seafile, Nextcloud, a NAS, …): files are attached to a mail from them,
//! and a file too large for a mail is put on one and sent as a link that Caley serves itself (`/f/<id>`,
//! `storage/public.rs`), since WebDAV has no share links. WebDAV is the only protocol: nothing here knows a product.
//!
//! - A storage's URL, username and password are encrypted at rest; the password goes to its own server only
//!   (`storage/dav.rs`) and, left empty in a save, is kept only for the same server and user.
//! - A request names a file by its path below the storage's URL (`dav::parse_path`), never by a URL.
//! - Nothing passes through the disk: an upload goes on to the storage as it comes in, a download as it is read.
//! - A file sent as a link is alone in a folder of its own (`<link folder>/<day> <random>/<name>`), which goes with the
//!   link: withdrawn by the user, or expired (`clean_up`, once an hour).
//! - Demo mode reaches no server: a fixed tree (`storage/demo.rs`), and what is uploaded is dropped.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use bytes::Bytes;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::{ApiError, Binary, StatusOk};
use crate::db::Db;
use crate::notices::{In, Kind, Notices};
use crate::oidc::{AppState, CurrentUser};
use crate::public_net::ServerPolicy;

mod dav;
mod demo;
pub(crate) mod public;
#[cfg(test)]
mod tests;

pub(crate) use dav::DavError;
use dav::{Dav, Entry, parse_path};

pub(crate) use demo::seed as seed_demo;

/// How long a link lasts unless the user says otherwise, and at most.
const DEFAULT_DAYS: i64 = 30;
const MAX_DAYS: i64 = 365;
/// Storages one user may connect.
const MAX_STORAGES: i64 = 20;
/// How long a file whose link has expired is tried to be deleted while its storage does not answer.
const GIVE_UP_AFTER_SECS: i64 = 30 * 86_400;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

// ── The storages ─────────────────────────────────────────────────────────────

/// A user's storage with its credentials. Only built from rows found by their owner (`owned`), or by a link of theirs
/// (`of_file`).
pub(crate) struct Storage {
    storage_id: String,
    display_name: String,
    base_url: String,
    username: String,
    password: String,
    link_folder: Option<String>,
}

const COLUMNS: &str = "storage_id, display_name, base_url, username, password, link_folder";

fn read(row: &sqlx::sqlite::SqliteRow, key: &[u8; 32]) -> anyhow::Result<Storage> {
    let secret = |column| crate::crypto::decrypt(row.get::<&str, _>(column), key);
    Ok(Storage {
        storage_id: row.get("storage_id"),
        display_name: row.get("display_name"),
        base_url: secret("base_url")?,
        username: secret("username")?,
        password: secret("password")?,
        link_folder: row.get("link_folder"),
    })
}

/// The user's storage `storage_id`: the one way a handler turns an id from a request into a storage. 404 when it is not
/// the user's (or does not exist: the two are not told apart).
async fn owned(state: &AppState, user_id: &str, storage_id: &str) -> Result<Storage, Response> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM storages WHERE user_id = ? AND storage_id = ?"
    )))
    .bind(user_id)
    .bind(storage_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| database_error(e.into()))?;
    match row {
        Some(row) => read(&row, &state.encryption_key).map_err(database_error),
        None => Err(refused(StatusCode::NOT_FOUND, "not_found")),
    }
}

/// Where a storage's files are: on its server, or, in demo mode, nowhere (`storage/demo.rs`).
enum Files {
    Dav(Box<Dav>),
    Demo,
}

impl Files {
    fn of(storage: &Storage, servers: &ServerPolicy, demo: bool) -> Result<Self, DavError> {
        if demo {
            return Ok(Files::Demo);
        }
        Dav::new(
            &storage.base_url,
            &storage.username,
            &storage.password,
            servers,
        )
        .map(|dav| Files::Dav(Box::new(dav)))
    }

    async fn list(&self, path: &[String]) -> Result<Vec<Entry>, DavError> {
        match self {
            Files::Dav(dav) => dav.list(path).await,
            Files::Demo => demo::list(path),
        }
    }

    async fn delete_folder(&self, path: &[String]) -> Result<(), DavError> {
        match self {
            Files::Dav(dav) => dav.delete(path, true).await,
            Files::Demo => Ok(()),
        }
    }
}

fn files_of(state: &AppState, storage: &Storage) -> Result<Files, DavError> {
    Files::of(storage, &state.sync_manager.servers, state.demo_mode)
}

fn refused(status: StatusCode, error: &str) -> Response {
    (status, Json(ApiError::new(error))).into_response()
}

fn database_error(e: anyhow::Error) -> Response {
    eprintln!("[storage] database: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
}

/// A storage's failure as the pages tell it: a code they have words for, never a 401 of Caley's own.
fn storage_error(what: &str, e: &DavError) -> Response {
    let (status, code) = match e {
        DavError::Status(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            (StatusCode::BAD_GATEWAY, "storage_refused")
        }
        DavError::Status(StatusCode::NOT_FOUND | StatusCode::GONE) => {
            (StatusCode::NOT_FOUND, "not_found")
        }
        DavError::Status(StatusCode::INSUFFICIENT_STORAGE) => {
            (StatusCode::BAD_GATEWAY, "storage_full")
        }
        DavError::Status(StatusCode::PAYLOAD_TOO_LARGE) => {
            (StatusCode::BAD_GATEWAY, "storage_too_large")
        }
        _ => (StatusCode::BAD_GATEWAY, "storage_failed"),
    };
    eprintln!("[storage] {what}: {e}");
    refused(status, code)
}

/// A connected storage (its password is never sent).
#[derive(Serialize, ToSchema)]
pub struct StorageJson {
    pub storage_id: String,
    pub display_name: String,
    pub base_url: String,
    pub username: String,
    /// the folder for files sent as links, below the URL; null: this storage takes none
    #[schema(required)]
    pub link_folder: Option<String>,
}

impl From<Storage> for StorageJson {
    fn from(s: Storage) -> Self {
        StorageJson {
            storage_id: s.storage_id,
            display_name: s.display_name,
            base_url: s.base_url,
            username: s.username,
            link_folder: s.link_folder,
        }
    }
}

/// The user's file storages, by name.
#[utoipa::path(get, path = "/storages", responses((status = 200, body = Vec<StorageJson>)))]
async fn list_storages(State(state): State<AppState>, user: CurrentUser) -> Response {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM storages WHERE user_id = ? ORDER BY display_name COLLATE NOCASE, storage_id"
    )))
    .bind(&user.user_id)
    .fetch_all(&state.db)
    .await;
    let storages: anyhow::Result<Vec<StorageJson>> = rows.map_err(Into::into).and_then(|rows| {
        rows.iter()
            .map(|r| read(r, &state.encryption_key).map(Into::into))
            .collect()
    });
    match storages {
        Ok(storages) => Json(storages).into_response(),
        Err(e) => database_error(e),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct StorageBody {
    /// the storage to change; none: a new one
    storage_id: Option<String>,
    /// empty: the server's name
    display_name: String,
    base_url: String,
    username: String,
    /// empty: the stored one, for the same server and username only
    password: String,
    /// the folder for files sent as links, below the URL, made when it is not there; empty: none go here. Only one of the
    /// user's storages has one: the one saved with it last.
    link_folder: Option<String>,
}

/// Connects a storage or changes one, after listing its root (and making the folder for links): nothing is saved when
/// that fails.
#[utoipa::path(
    post,
    path = "/storage",
    request_body = StorageBody,
    responses(
        (status = 200, body = StorageJson),
        (status = 400, body = ApiError, description = "`password_required` (left empty for a new storage, or while the \
            server or the username changed), `sign_in_refused`, `no_webdav`, `bad_folder`, `folder_refused`, `too_many`, or what went \
            wrong in words"),
        (status = 404, body = ApiError, description = "no such storage")
    )
)]
async fn save_storage(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(mut body): Json<StorageBody>,
) -> Response {
    // (a phone's keyboard adds a space after a suggested word)
    body.username = body.username.trim().to_owned();
    let bad = |error: &str| refused(StatusCode::BAD_REQUEST, error);
    let existing = match body.storage_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => match owned(&state, &user.user_id, id).await {
            Ok(storage) => Some(storage),
            Err(response) => return response,
        },
        None => None,
    };
    let password = match (&existing, body.password.is_empty()) {
        (_, false) => body.password,
        (Some(old), true)
            if crate::settings::same_destination(
                &old.base_url,
                &old.username,
                &body.base_url,
                &body.username,
            ) =>
        {
            old.password.clone()
        }
        _ => return bad("password_required"),
    };
    let link_folder = match body.link_folder.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(folder) => match parse_path(folder) {
            Some(path) if !path.is_empty() => Some(path),
            _ => return bad("bad_folder"),
        },
    };

    let mut base_url = body.base_url.trim().to_owned();
    if !state.demo_mode {
        let connected = async {
            let dav = Dav::new(
                &base_url,
                &body.username,
                &password,
                &state.sync_manager.servers,
            )?;
            let url = dav.connect().await?;
            Ok::<_, DavError>((dav, url))
        };
        match connected.await {
            Ok((dav, url)) => {
                // the sign-in worked: a refusal from here on is about the folder (Seafile, say, has only
                // libraries at its root)
                if let Some(folder) = &link_folder {
                    match dav.ensure_folder(folder).await {
                        Ok(()) => {}
                        Err(DavError::Status(status)) if status.is_client_error() => {
                            return bad("folder_refused");
                        }
                        Err(e) => return bad(&e.to_string()),
                    }
                }
                base_url = url.to_string();
            }
            Err(DavError::Status(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)) => {
                return bad("sign_in_refused");
            }
            Err(DavError::Status(StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED)) => {
                return bad("no_webdav");
            }
            Err(e) => return bad(&e.to_string()),
        }
    }
    let host = url::Url::parse(&base_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned));
    let storage = Storage {
        storage_id: existing.map_or_else(|| uuid::Uuid::new_v4().to_string(), |s| s.storage_id),
        display_name: Some(body.display_name.trim())
            .filter(|n| !n.is_empty())
            .map(|n| n.chars().take(100).collect())
            .or(host)
            .unwrap_or_else(|| "WebDAV".to_owned()),
        base_url,
        username: body.username,
        password,
        link_folder: link_folder.map(|f| f.join("/")),
    };
    match store(&state.db, &user.user_id, &storage, &state.encryption_key).await {
        Ok(Stored::Saved) => Json(StorageJson::from(storage)).into_response(),
        Ok(Stored::TooMany) => bad("too_many"),
        Ok(Stored::NotOwned) => refused(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => database_error(e),
    }
}

enum Stored {
    Saved,
    TooMany,
    NotOwned,
}

async fn store(
    db: &Db,
    user_id: &str,
    storage: &Storage,
    key: &[u8; 32],
) -> anyhow::Result<Stored> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let others: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM storages WHERE user_id = ? AND storage_id <> ?")
            .bind(user_id)
            .bind(&storage.storage_id)
            .fetch_one(&mut *tx)
            .await?;
    if others >= MAX_STORAGES {
        return Ok(Stored::TooMany);
    }
    if storage.link_folder.is_some() {
        sqlx::query("UPDATE storages SET link_folder = NULL WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    let written = sqlx::query(
        "INSERT INTO storages (storage_id, user_id, display_name, base_url, username, password, link_folder, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (storage_id) DO UPDATE SET
            display_name = excluded.display_name, base_url = excluded.base_url, username = excluded.username,
            password = excluded.password, link_folder = excluded.link_folder
         WHERE storages.user_id = excluded.user_id",
    )
    .bind(&storage.storage_id)
    .bind(user_id)
    .bind(&storage.display_name)
    .bind(crate::crypto::encrypt(&storage.base_url, key)?)
    .bind(crate::crypto::encrypt(&storage.username, key)?)
    .bind(crate::crypto::encrypt(&storage.password, key)?)
    .bind(&storage.link_folder)
    .bind(now())
    .execute(&mut *tx)
    .await?;
    if written.rows_affected() == 0 {
        return Ok(Stored::NotOwned);
    }
    tx.commit().await?;
    Ok(Stored::Saved)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct StorageQuery {
    storage_id: String,
}

/// Disconnects a storage. Its files stay where they are; links to files on it stop working.
#[utoipa::path(
    delete,
    path = "/storage",
    params(StorageQuery),
    responses((status = 200, body = StatusOk), (status = 404, body = ApiError, description = "no such storage"))
)]
async fn delete_storage(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<StorageQuery>,
) -> Response {
    let deleted = sqlx::query("DELETE FROM storages WHERE user_id = ? AND storage_id = ?")
        .bind(&user.user_id)
        .bind(&q.storage_id)
        .execute(&state.db)
        .await;
    match deleted {
        Ok(done) if done.rows_affected() > 0 => Json(StatusOk::OK).into_response(),
        Ok(_) => refused(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => database_error(e.into()),
    }
}

// ── Reading a storage ────────────────────────────────────────────────────────

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct PathQuery {
    storage_id: String,
    /// below the storage's URL, `Library/Folder`; empty: its root
    #[serde(default)]
    path: String,
}

/// A file or folder of a storage.
#[derive(Serialize, ToSchema)]
pub struct StorageEntry {
    pub name: String,
    /// its path below the storage's URL
    pub path: String,
    pub folder: bool,
    /// in bytes; null for a folder, or when the storage does not say
    #[schema(required)]
    pub size: Option<u64>,
    /// when it was changed last, in seconds
    #[schema(required)]
    pub modified: Option<i64>,
}

/// What is in a folder of a storage: folders first, by name.
#[utoipa::path(
    get,
    path = "/storage/files",
    params(PathQuery),
    responses(
        (status = 200, body = Vec<StorageEntry>),
        (status = 400, body = ApiError, description = "`bad_path`"),
        (status = 404, body = ApiError, description = "no such storage or folder"),
        (status = 502, body = ApiError, description = "`storage_refused` (the sign-in) or `storage_failed`")
    )
)]
async fn list_files(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<PathQuery>,
) -> Response {
    let storage = match owned(&state, &user.user_id, &q.storage_id).await {
        Ok(storage) => storage,
        Err(response) => return response,
    };
    let Some(path) = parse_path(&q.path) else {
        return refused(StatusCode::BAD_REQUEST, "bad_path");
    };
    let listed = async { files_of(&state, &storage)?.list(&path).await };
    let mut entries = match listed.await {
        Ok(entries) => entries,
        Err(e) => return storage_error("listing a folder", &e),
    };
    entries.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    let above = path.join("/");
    let entries: Vec<StorageEntry> = entries
        .into_iter()
        .map(|e| StorageEntry {
            path: if above.is_empty() {
                e.name.clone()
            } else {
                format!("{above}/{}", e.name)
            },
            name: e.name,
            folder: e.folder,
            size: e.size.filter(|_| !e.folder),
            modified: e.modified,
        })
        .collect();
    Json(entries).into_response()
}

/// A file of a storage, to attach it: always a download, whatever it is.
#[utoipa::path(
    get,
    path = "/storage/file",
    params(PathQuery),
    responses(
        (status = 200, body = Binary, content_type = "application/octet-stream"),
        (status = 400, body = ApiError, description = "`bad_path`"),
        (status = 404, body = ApiError, description = "no such storage or file"),
        (status = 502, body = ApiError, description = "`storage_refused` (the sign-in) or `storage_failed`")
    )
)]
async fn get_file(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<PathQuery>,
) -> Response {
    let storage = match owned(&state, &user.user_id, &q.storage_id).await {
        Ok(storage) => storage,
        Err(response) => return response,
    };
    let Some(path) = parse_path(&q.path).filter(|p| !p.is_empty()) else {
        return refused(StatusCode::BAD_REQUEST, "bad_path");
    };
    let name = path.last().cloned().unwrap_or_default();
    let served = async {
        match files_of(&state, &storage)? {
            Files::Dav(dav) => Ok(download(dav.get(&path, None).await?, &name, ())),
            Files::Demo => demo::file(&path).map(|bytes| download_bytes(bytes, &name)),
        }
    };
    match served.await {
        Ok(response) => response,
        Err(e) => storage_error("reading a file", &e),
    }
}

/// The headers of a file served: never shown, whatever its name says; not compressed (its length and `Range` would be
/// lost), which the encoding tells the compression layer.
fn download_headers(name: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let fixed = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CONTENT_ENCODING, "identity"),
        (header::CACHE_CONTROL, "private, no-store"),
        (
            header::CONTENT_SECURITY_POLICY,
            "sandbox; default-src 'none'; frame-ancestors 'none'",
        ),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    let name = crate::display_text::clean(name);
    if let Ok(value) = HeaderValue::from_str(&crate::email::attachments::attachment_disposition(
        false, &name,
    )) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers
}

fn download_bytes(bytes: Bytes, name: &str) -> Response {
    (download_headers(name), bytes).into_response()
}

/// How long a reader may take nothing of a download before it ends.
const READER_STALLED: Duration = Duration::from_secs(120);

/// Passes a storage's answer on as it is read, a few pieces at a time; `held` is let go when it ends. A reader that stops
/// reading is dropped, so that it holds neither its place nor the storage's connection.
fn download<H: Send + 'static>(answer: reqwest::Response, name: &str, held: H) -> Response {
    let status = answer.status();
    let mut headers = download_headers(name);
    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
        header::LAST_MODIFIED,
    ] {
        if let Some(value) = answer.headers().get(&name) {
            headers.insert(name, value.clone());
        }
    }
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        headers.remove(header::CONTENT_LENGTH);
        return (status, headers).into_response();
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(2);
    tokio::spawn(async move {
        let _held = held;
        let mut answer = answer;
        loop {
            // an error ends the answer early, which the reader sees as a broken download, not as a whole file
            let piece = match answer.chunk().await {
                Ok(Some(piece)) => Ok(piece),
                Ok(None) => break,
                Err(e) => Err(std::io::Error::other(e.without_url())),
            };
            let last = piece.is_err();
            match tokio::time::timeout(READER_STALLED, tx.send(piece)).await {
                Ok(Ok(())) if !last => {}
                _ => break,
            }
        }
    });
    let body = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
    (status, headers, body).into_response()
}

// ── Files sent as links ──────────────────────────────────────────────────────

/// A file sent as a link.
#[derive(Serialize, ToSchema)]
pub struct SharedFile {
    pub id: String,
    /// the link, on the address the app is reached at from outside (`APP_BASE_URL`)
    pub url: String,
    pub name: String,
    pub size: i64,
    pub created_at: i64,
    /// from when the link no longer works, in seconds
    pub expires_at: i64,
    /// what the download asks for; null: nothing
    #[schema(required)]
    pub password: Option<String>,
    /// the storage it is on
    pub storage: String,
}

const SHARED: &str =
    "SELECT f.id, f.name, f.size, f.created_at, f.expires_at, f.password, s.display_name
     FROM shared_files f JOIN storages s ON s.storage_id = f.storage_id";

fn shared(row: &sqlx::sqlite::SqliteRow, state: &AppState) -> anyhow::Result<SharedFile> {
    let id: String = row.get(0);
    Ok(SharedFile {
        url: format!("{}/f/{id}", state.origin.public()),
        id,
        name: row.get(1),
        size: row.get(2),
        created_at: row.get(3),
        expires_at: row.get(4),
        password: row
            .get::<Option<&str>, _>(5)
            .map(|p| crate::crypto::decrypt(p, &state.encryption_key))
            .transpose()?,
        storage: row.get(6),
    })
}

/// The answer of a write: the user's file as it is now.
async fn answer_shared(state: &AppState, user_id: &str, id: &str) -> Response {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SHARED} WHERE f.user_id = ? AND f.id = ?"
    )))
    .bind(user_id)
    .bind(id)
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(Some(row)) => match shared(&row, state) {
            Ok(file) => Json(file).into_response(),
            Err(e) => database_error(e),
        },
        Ok(None) => refused(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => database_error(e.into()),
    }
}

/// The user's files sent as links whose links still work, the newest first.
#[utoipa::path(get, path = "/storage/links", responses((status = 200, body = Vec<SharedFile>)))]
async fn list_links(State(state): State<AppState>, user: CurrentUser) -> Response {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SHARED} WHERE f.user_id = ? AND f.expires_at > ? ORDER BY f.created_at DESC, f.id"
    )))
    .bind(&user.user_id)
    .bind(now())
    .fetch_all(&state.db)
    .await;
    let files: anyhow::Result<Vec<SharedFile>> = rows
        .map_err(Into::into)
        .and_then(|rows| rows.iter().map(|r| shared(r, &state)).collect());
    match files {
        Ok(files) => Json(files).into_response(),
        Err(e) => database_error(e),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ShareQuery {
    /// the file's name
    name: String,
}

/// Puts the file sent as the body on the storage that takes files for links, and makes its link. The body goes on as it
/// comes in; the answer comes once the storage has all of it.
#[utoipa::path(
    post,
    path = "/storage/link",
    params(ShareQuery),
    request_body(content = Binary, content_type = "application/octet-stream"),
    responses(
        (status = 200, body = SharedFile),
        (status = 409, body = ApiError, description = "`no_link_storage`: no storage takes files for links"),
        (status = 411, body = ApiError, description = "`length_required`: no Content-Length"),
        (status = 502, body = ApiError, description = "`storage_refused`, `storage_full`, `storage_too_large` or \
            `storage_failed`; nothing is left behind")
    )
)]
async fn share_file(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<ShareQuery>,
    request: Request<Body>,
) -> Response {
    let Some(size) = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .filter(|size| i64::try_from(*size).is_ok())
    else {
        return refused(StatusCode::LENGTH_REQUIRED, "length_required");
    };
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM storages WHERE user_id = ? AND link_folder IS NOT NULL"
    )))
    .bind(&user.user_id)
    .fetch_optional(&state.db)
    .await;
    let storage = match row
        .map_err(Into::into)
        .and_then(|row| row.map(|row| read(&row, &state.encryption_key)).transpose())
    {
        Ok(Some(storage)) => storage,
        Ok(None) => return refused(StatusCode::CONFLICT, "no_link_storage"),
        Err(e) => return database_error(e),
    };
    let name = file_name(&q.name);
    let id = random_id();
    // In a task of its own: a browser that goes away in the middle drops this handler, and what the storage has of the
    // file by then is still deleted.
    let task = {
        let (state, user_id, id) = (state.clone(), user.user_id.clone(), id.clone());
        let body = request.into_body().into_data_stream();
        tokio::spawn(
            async move { put_shared(&state, &user_id, &storage, id, name, size, body).await },
        )
    };
    match task.await {
        Ok(Ok(())) => answer_shared(&state, &user.user_id, &id).await,
        Ok(Err(PutError::Storage(e))) => storage_error("putting a file for a link", &e),
        Ok(Err(PutError::Database(e))) => database_error(e),
        Err(e) => database_error(e.into()),
    }
}

enum PutError {
    Storage(DavError),
    Database(anyhow::Error),
}

async fn put_shared<S>(
    state: &AppState,
    user_id: &str,
    storage: &Storage,
    id: String,
    name: String,
    size: u64,
    body: S,
) -> Result<(), PutError>
where
    S: Stream<Item = Result<Bytes, axum::Error>> + Send + 'static,
{
    let files = files_of(state, storage).map_err(PutError::Storage)?;
    let above = storage
        .link_folder
        .as_deref()
        .and_then(parse_path)
        .unwrap_or_default();
    let mut folder = above.clone();
    folder.push(format!(
        "{} {}",
        chrono::Utc::now().format("%Y-%m-%d"),
        &random_id()[..8]
    ));
    let mut path = folder.clone();
    path.push(name.clone());
    let stored = async {
        match &files {
            Files::Dav(dav) => {
                dav.ensure_folder(&above).await?;
                dav.make_folder(&folder).await?;
                dav.put(&path, size, body).await
            }
            Files::Demo => demo::drain(size, body).await,
        }
    };
    let written = match stored.await {
        Ok(()) => sqlx::query(
            "INSERT INTO shared_files (id, user_id, storage_id, folder, name, size, created_at, expires_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(user_id)
        .bind(&storage.storage_id)
        .bind(folder.join("/"))
        .bind(&name)
        .bind(size as i64)
        .bind(now())
        .bind(now() + DEFAULT_DAYS * 86_400)
        .execute(&state.db)
        .await
        .map(|_| ())
        .map_err(|e| PutError::Database(e.into())),
        Err(e) => Err(PutError::Storage(e)),
    };
    if written.is_err()
        && let Err(e) = files.delete_folder(&folder).await
    {
        eprintln!("[storage] deleting what a failed upload left: {e}");
    }
    written
}

/// A file's name as any storage takes it: no separators or characters Windows refuses, at most 200 bytes with its
/// extension kept.
fn file_name(name: &str) -> String {
    let clean: String = crate::display_text::clean(name)
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    if clean.is_empty() {
        return "file".to_owned();
    }
    let (stem, extension) = match clean.rfind('.') {
        Some(at) if at > 0 && clean.len() - at <= 20 => clean.split_at(at),
        _ => (clean, ""),
    };
    let mut end = stem.len().min(200 - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", stem[..end].trim_end())
}

/// 160 random bits, as letters and digits: whoever has a link has the file.
fn random_id() -> String {
    let bytes: [u8; 20] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct LinkBody {
    id: String,
    /// days from now the link works, 1 to 365; none: as it is
    days: Option<i64>,
    /// what the download asks for; empty: nothing; none: as it is
    password: Option<String>,
}

/// Changes how long a link works, or its password.
#[utoipa::path(
    patch,
    path = "/storage/link",
    request_body = LinkBody,
    responses(
        (status = 200, body = SharedFile),
        (status = 400, body = ApiError, description = "`bad_days` or `bad_password` (over 200 characters)"),
        (status = 404, body = ApiError, description = "no such link")
    )
)]
async fn change_link(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<LinkBody>,
) -> Response {
    if body.days.is_some_and(|d| !(1..=MAX_DAYS).contains(&d)) {
        return refused(StatusCode::BAD_REQUEST, "bad_days");
    }
    if body.password.as_ref().is_some_and(|p| p.len() > 200) {
        return refused(StatusCode::BAD_REQUEST, "bad_password");
    }
    let password = match body.password.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => match crate::crypto::encrypt(p, &state.encryption_key) {
            Ok(p) => Some(p),
            Err(e) => return database_error(e),
        },
        None => None,
    };
    // (an expired link is gone for the user: its file may be deleted already)
    let changed = sqlx::query(
        "UPDATE shared_files SET expires_at = COALESCE(?1, expires_at), password = CASE WHEN ?2 THEN ?3 ELSE password END
         WHERE id = ?4 AND user_id = ?5 AND expires_at > ?6",
    )
    .bind(body.days.map(|d| now() + d * 86_400))
    .bind(body.password.is_some())
    .bind(password)
    .bind(&body.id)
    .bind(&user.user_id)
    .bind(now())
    .execute(&state.db)
    .await;
    match changed {
        Ok(_) => answer_shared(&state, &user.user_id, &body.id).await,
        Err(e) => database_error(e.into()),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct LinkQuery {
    id: String,
}

/// Withdraws a link: it stops working at once, and its file is deleted from the storage (tried again for a while when
/// the storage does not answer now).
#[utoipa::path(
    delete,
    path = "/storage/link",
    params(LinkQuery),
    responses((status = 200, body = StatusOk), (status = 404, body = ApiError, description = "no such link"))
)]
async fn withdraw_link(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<LinkQuery>,
) -> Response {
    let expired = sqlx::query(
        "UPDATE shared_files SET expires_at = MIN(expires_at, ?) WHERE id = ? AND user_id = ?",
    )
    .bind(now())
    .bind(&q.id)
    .bind(&user.user_id)
    .execute(&state.db)
    .await;
    match expired {
        Ok(done) if done.rows_affected() > 0 => {}
        Ok(_) => return refused(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => return database_error(e.into()),
    }
    let cleaner = Cleaner::of(&state);
    tokio::spawn(async move { cleaner.run(Clean::File(&q.id)).await });
    Json(StatusOk::OK).into_response()
}

// ── Files whose links have ended ─────────────────────────────────────────────

/// Deletes the files whose links have ended, with their rows.
pub(crate) struct Cleaner {
    db: Db,
    key: [u8; 32],
    servers: ServerPolicy,
    demo: bool,
    broadcaster: Arc<crate::sse::SseBroadcaster>,
}

/// Which of the files whose links have ended.
#[derive(Clone, Copy)]
pub(crate) enum Clean<'a> {
    All,
    /// one file
    File(&'a str),
    /// one storage's, tried again by the user (notices.rs)
    Storage(&'a str),
}

impl Cleaner {
    fn of(state: &AppState) -> Self {
        Cleaner {
            db: state.db.clone(),
            key: state.encryption_key,
            servers: state.sync_manager.servers.clone(),
            demo: state.demo_mode,
            broadcaster: Arc::clone(&state.sse_broadcaster),
        }
    }

    /// Deletes them; per storage a notice says what could not be deleted, until nothing is left to delete there.
    async fn run(&self, which: Clean<'_>) {
        let (id, of_storage) = match which {
            Clean::All => (None, None),
            Clean::File(id) => (Some(id), None),
            Clean::Storage(id) => (None, Some(id)),
        };
        let rows = sqlx::query(
            "SELECT f.id, f.folder, f.name, f.expires_at, s.*
             FROM shared_files f JOIN storages s ON s.storage_id = f.storage_id
             WHERE f.expires_at <= ?1 AND (?2 IS NULL OR f.id = ?2) AND (?3 IS NULL OR f.storage_id = ?3)
             ORDER BY f.expires_at",
        )
        .bind(now())
        .bind(id)
        .bind(of_storage)
        .fetch_all(&self.db)
        .await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => return eprintln!("[storage] expired files: {e}"),
        };
        // a storage that did not answer is not asked again for each of its files
        let mut silent = std::collections::HashSet::new();
        let mut tried: std::collections::BTreeMap<String, Option<anyhow::Error>> = of_storage
            .map(|id| (id.to_owned(), None))
            .into_iter()
            .collect();
        for row in rows {
            let storage_id: String = row.get("storage_id");
            let failure = tried.entry(storage_id.clone()).or_default();
            let too_old = row.get::<i64, _>("expires_at") < now() - GIVE_UP_AFTER_SECS;
            let deleted = !silent.contains(&storage_id) && {
                let result = async {
                    let storage = read(&row, &self.key)?;
                    let folder = parse_path(row.get("folder")).unwrap_or_default();
                    Files::of(&storage, &self.servers, self.demo)?
                        .delete_folder(&folder)
                        .await
                };
                match result.await {
                    Ok(()) => true,
                    Err(e) => {
                        eprintln!("[storage] deleting a file whose link has ended: {e}");
                        if matches!(e, DavError::Failed(_)) {
                            silent.insert(storage_id);
                        }
                        failure.get_or_insert_with(|| {
                            anyhow::Error::from(e).context(In(row.get("name")))
                        });
                        false
                    }
                }
            };
            if deleted || too_old {
                let gone = sqlx::query("DELETE FROM shared_files WHERE id = ?")
                    .bind(row.get::<&str, _>("id"))
                    .execute(&self.db)
                    .await;
                if let Err(e) = gone {
                    eprintln!("[storage] forgetting a link that has ended: {e}");
                }
            }
        }
        let notices = Notices {
            db: &self.db,
            broadcaster: &self.broadcaster,
        };
        for (storage_id, failure) in tried {
            if let Some(e) = failure {
                notices.failed(Kind::SharedFiles, &storage_id, &e).await;
                continue;
            }
            // one file deleted says nothing about others of the storage that could not be
            let left = sqlx::query(
                "SELECT 1 FROM shared_files WHERE storage_id = ? AND expires_at <= ? LIMIT 1",
            )
            .bind(&storage_id)
            .bind(now())
            .fetch_optional(&self.db)
            .await;
            if let Ok(None) = left {
                notices.worked(Kind::SharedFiles, &storage_id).await;
            }
        }
    }
}

/// Tries again to delete one storage's files whose links have ended, in the background.
pub(crate) fn clean_storage(state: &AppState, storage_id: String) {
    let cleaner = Cleaner::of(state);
    tokio::spawn(async move { cleaner.run(Clean::Storage(&storage_id)).await });
}

/// Deletes the files whose links have ended, once an hour.
pub(crate) fn spawn_cleanup(state: &AppState) {
    let cleaner = Cleaner::of(state);
    tokio::spawn(async move {
        let mut hourly = tokio::time::interval(Duration::from_secs(3600));
        hourly.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            hourly.tick().await;
            cleaner.run(Clean::All).await;
        }
    });
}

// ── What visitors may use at once ────────────────────────────────────────────

/// Downloads by link at the same time, in all and of one link; wrong passwords for one link in a while.
const DOWNLOADS: usize = 64;
const DOWNLOADS_OF_ONE: usize = 8;
const WRONG_PASSWORDS: u32 = 20;
const WRONG_PASSWORDS_WITHIN: Duration = Duration::from_secs(15 * 60);

/// The visitors' downloads under way and their wrong passwords, by link.
pub struct Visitors {
    all: Arc<Semaphore>,
    links: Mutex<HashMap<String, Arc<Semaphore>>>,
    wrong: Mutex<HashMap<String, (u32, Instant)>>,
}

impl Default for Visitors {
    fn default() -> Self {
        Visitors {
            all: Arc::new(Semaphore::new(DOWNLOADS)),
            links: Mutex::default(),
            wrong: Mutex::default(),
        }
    }
}

impl Visitors {
    /// A place for a download of the link `id`, which must exist; `None` when all are taken.
    fn place(&self, id: &str) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
        let link = {
            let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            links.retain(|_, s| s.available_permits() < DOWNLOADS_OF_ONE);
            Arc::clone(
                links
                    .entry(id.to_owned())
                    .or_insert_with(|| Arc::new(Semaphore::new(DOWNLOADS_OF_ONE))),
            )
        };
        Some((
            link.try_acquire_owned().ok()?,
            Arc::clone(&self.all).try_acquire_owned().ok()?,
        ))
    }

    /// Whether another password may be tried for the link `id`.
    fn may_try(&self, id: &str) -> bool {
        let mut wrong = self.wrong.lock().unwrap_or_else(|e| e.into_inner());
        wrong.retain(|_, (_, since)| since.elapsed() < WRONG_PASSWORDS_WITHIN);
        wrong.get(id).is_none_or(|(n, _)| *n < WRONG_PASSWORDS)
    }

    fn was_wrong(&self, id: &str) {
        let mut wrong = self.wrong.lock().unwrap_or_else(|e| e.into_inner());
        wrong.entry(id.to_owned()).or_insert((0, Instant::now())).0 += 1;
    }
}

/// This module's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_storages))
        .routes(routes!(save_storage, delete_storage))
        .routes(routes!(list_files))
        .routes(routes!(get_file))
        .routes(routes!(list_links))
        .routes(routes!(share_file, change_link, withdraw_link))
}
