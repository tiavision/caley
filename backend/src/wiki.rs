//! The personal wikis, on hazel-cms embedded in this process: its database (`wiki.db`) and its files (`wiki-media/`)
//! lie beside Caley's database, its API is mounted at `/wiki-api` behind Caley's sign-in (`RequireAuthLayer`), and
//! who is asking comes from Caley's session (`SessionIdentity`). Everybody has one tree of pages (`wiki/pages.yaml`, a
//! personal collection): hazel-cms keeps each person's pages and files under their user ID and answers 404 for
//! anybody else's.
//!
//! What must not change later, since it is stored or linked to: `BASE` (it is part of the image links in the pages'
//! Markdown), the owner (Caley's user ID), and that a file uploaded is its uploader's alone (`only_personal_uploads`).

use std::path::Path;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use hazel_cms::{Cms, Config, Database, Identity, Media, Model, Models, Principal, Role};
use tower::ServiceExt;
use tower_sessions::Session;

use crate::api::ApiError;
use crate::search::SearchMode;

/// Where the CMS is mounted.
pub const BASE: &str = "/wiki-api";
/// The header hazel-cms wants on every write (its guard against another site's forms).
const WRITE_HEADER: &str = "x-cms-request";
/// The largest file, in MB.
const MAX_FILE_MB: u64 = 20;
const UPLOAD_PATH: &str = "/admin/api/media";

fn pages_model() -> anyhow::Result<Model> {
    Ok(Model::from_yaml("pages", include_str!("wiki/pages.yaml"))?)
}

fn config(search: &SearchMode) -> Config {
    let mut config = Config {
        base_path: BASE.to_owned(),
        admin_ui: false,
        ..Config::default()
    };
    config.media.max_size_mb = MAX_FILE_MB;
    config.search.mode = search.as_str();
    config
}

/// The OpenAPI spec of the wiki's API (`caley --wiki-openapi`, `frontend/wiki-openapi.json`): the pages are checked
/// against it as they are against Caley's own.
pub fn spec() -> anyhow::Result<serde_json::Value> {
    let models = Models::new(vec![pages_model()?])?;
    Ok(hazel_cms::openapi::admin(
        &models,
        &config(&SearchMode::Default),
    ))
}

/// Opens the wikis kept in `dir` as `<name>.db` and `<name>-media/`. A changed `SEARCH_MODE` rebuilds their index.
pub async fn open(dir: &Path, name: &str, search: &SearchMode) -> anyhow::Result<Cms> {
    Ok(Cms::builder()
        .config(&config(search))
        .models(vec![pages_model()?])
        .database(Database::path(dir.join(format!("{name}.db"))))
        .media(Media::fs(dir.join(format!("{name}-media"))))
        .secret_key_file(dir.join(format!("{name}.key")))
        .identity(SessionIdentity)
        .build()
        .await?)
}

/// The CMS's router, to nest at `BASE` behind the session layers and `RequireAuthLayer`.
pub fn router(cms: &Cms) -> Router {
    cms.router()
        .layer(middleware::from_fn(only_personal_uploads))
        // for the form `only_personal_uploads` reads: a file and the form's own lines
        .layer(DefaultBodyLimit::max((MAX_FILE_MB as usize + 1) << 20))
}

/// The signed-in user of Caley's session: an author of their own pages, never more (no shared collections, users,
/// keys or webhooks).
struct SessionIdentity;

/// The user a request made in this process acts for (the demo's pages); no request from outside can carry it.
#[derive(Clone)]
struct ActingFor(String);

fn author(id: String, name: Option<String>) -> Principal {
    Principal {
        name,
        roles: Some(vec![Role::Author]),
        ..Principal::new(id)
    }
}

#[async_trait::async_trait]
impl Identity for SessionIdentity {
    async fn principal(&self, parts: &axum::http::request::Parts) -> Option<Principal> {
        if let Some(ActingFor(user)) = parts.extensions.get() {
            return Some(author(user.clone(), None));
        }
        let session = parts.extensions.get::<Session>()?;
        let id = session.get::<String>("user_id").await.ok().flatten()?;
        let name = session.get::<String>("display_name").await.ok().flatten();
        Some(author(id, name))
    }
}

/// A file uploaded to hazel-cms is everybody's unless the form says `personal=true`. Here it is always the
/// uploader's own, whatever the form says: the form is read and written anew.
async fn only_personal_uploads(request: Request, next: Next) -> Response {
    if request.method() != Method::POST || request.uri().path() != UPLOAD_PATH {
        return next.run(request).await;
    }
    match personal_upload(request).await {
        Ok(request) => next.run(request).await,
        Err(refusal) => *refusal,
    }
}

/// The same request with its form's `file` and `alt`, and `personal=true`; any other field is left out.
async fn personal_upload(request: Request) -> Result<Request, Box<Response>> {
    fn refuse(e: impl IntoResponse) -> Box<Response> {
        Box::new(e.into_response())
    }
    let (mut parts, body) = request.into_parts();
    let mut form = Multipart::from_request(Request::from_parts(parts.clone(), body), &())
        .await
        .map_err(refuse)?;
    let mut file: Option<(String, Bytes)> = None;
    let mut alt = String::new();
    while let Some(field) = form.next_field().await.map_err(refuse)? {
        match field.name() {
            Some("file") => {
                let name = field.file_name().unwrap_or("file").to_owned();
                file = Some((name, field.bytes().await.map_err(refuse)?));
            }
            Some("alt") => alt = field.text().await.map_err(refuse)?,
            _ => {}
        }
    }
    let Some((name, bytes)) = file else {
        let error = ApiError::new("send a multipart form with a `file`");
        return Err(refuse((StatusCode::BAD_REQUEST, axum::Json(error))));
    };
    // 122 random bits: no file holds them
    let boundary = format!("caley-{}", uuid::Uuid::new_v4().simple());
    // as browsers write a file's name in a form
    let name = name
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    let mut body = Vec::with_capacity(bytes.len() + alt.len() + 512);
    for (field, value) in [("personal", "true"), ("alt", &alt)] {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    parts.headers.insert(
        header::CONTENT_TYPE,
        format!("multipart/form-data; boundary={boundary}")
            .parse()
            .expect("a boundary of letters and digits"),
    );
    parts
        .headers
        .insert(header::CONTENT_LENGTH, body.len().into());
    Ok(Request::from_parts(parts, Body::from(body)))
}

/// Deletes the user's pages, their history and their files (the account is deleted).
pub async fn delete_user(cms: &Cms, user_id: &str) -> anyhow::Result<()> {
    cms.delete_personal(user_id).await?;
    Ok(())
}

/// A request to the wiki's API in this process, as `user`: the answer's JSON.
async fn call_as(
    cms: &Cms,
    user: &str,
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> anyhow::Result<serde_json::Value> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(WRITE_HEADER, "1")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ActingFor(user.to_owned()))
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))?;
    let response = cms.router().oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 << 20).await?;
    anyhow::ensure!(
        status.is_success(),
        "{path}: {status} {}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(serde_json::from_slice(&bytes)?)
}

/// The demo user's pages, while they have none.
pub async fn seed_demo(cms: &Cms, user: &str) -> anyhow::Result<()> {
    const ENTRIES: &str = "/admin/api/collections/pages/entries";
    let tree = call_as(
        cms,
        user,
        Method::GET,
        "/admin/api/collections/pages/tree",
        None,
    )
    .await?;
    if tree["items"]
        .as_array()
        .is_some_and(|pages| !pages.is_empty())
    {
        return Ok(());
    }
    // (key, the parent's key, title, body); `{key}` in a body is the id of an earlier page
    let pages = [
        ("travel", "", "Travel", include_str!("wiki/demo/travel.md")),
        (
            "packing",
            "travel",
            "Packing list",
            include_str!("wiki/demo/packing.md"),
        ),
        (
            "lisbon",
            "travel",
            "Lisbon in spring",
            include_str!("wiki/demo/lisbon.md"),
        ),
        ("home", "", "Home", include_str!("wiki/demo/home.md")),
        (
            "recipes",
            "home",
            "Recipes",
            include_str!("wiki/demo/recipes.md"),
        ),
        (
            "bread",
            "recipes",
            "Sourdough bread",
            include_str!("wiki/demo/bread.md"),
        ),
        ("work", "", "Work notes", include_str!("wiki/demo/work.md")),
        (
            "onboarding",
            "work",
            "Onboarding checklist",
            include_str!("wiki/demo/onboarding.md"),
        ),
    ];
    let mut ids: Vec<(&str, String)> = Vec::new();
    for (key, parent, title, body) in pages {
        let body = ids.iter().fold(body.to_owned(), |body, (key, id)| {
            body.replace(&format!("{{{key}}}"), id)
        });
        let parent = ids.iter().find(|(key, _)| *key == parent).map(|(_, id)| id);
        let page =
            serde_json::json!({ "parent_id": parent, "data": { "title": title, "body": body } });
        let saved = call_as(cms, user, Method::POST, ENTRIES, Some(page)).await?;
        let id = saved["id"].as_str().unwrap_or_default().to_owned();
        ids.push((key, id));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
