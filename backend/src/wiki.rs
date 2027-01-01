//! The wikis, on hazel-cms embedded in this process: its database (`wiki.db`) and its files (`wiki-media/`) lie
//! beside Caley's database, its API is mounted at `/wiki-api` behind Caley's sign-in (`RequireAuthLayer`), and who is
//! asking comes from Caley's session (`SessionIdentity`). Everybody has one tree of pages of their own, and one with
//! others in each space they share (`wiki/pages.yaml`, a collection kept in spaces; a request names the space with
//! `?space=`, none or `home` is the user's own). hazel-cms keeps the spaces and who is in them, and answers 404 for
//! any other. Single pages can be made public (`open_to_visitors`).
//!
//! What must not change later, since it is stored or linked to: `BASE` (it is part of the image links in the pages'
//! Markdown), the owner (Caley's user ID), that a file belongs to a space, never to everybody
//! (`no_shared_uploads`), and a public page's address, `/s/{id}`.

use std::path::Path;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use hazel_cms::{
    Cms, Config, Database, Identity, Media, Model, Models, Principal, Role, SpaceRole,
};
use hazel_cms_store::StoreError;
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use tower_sessions::Session;

use crate::search::SearchMode;

pub mod links;
pub mod sealed;
mod visitors;

/// Where the CMS is mounted.
pub const BASE: &str = "/wiki-api";
/// The header hazel-cms wants on every write (its guard against another site's forms).
const WRITE_HEADER: HeaderName = HeaderName::from_static("x-cms-request");
/// The largest image or PDF that is shown, in MB: hazel-cms looks into those, whole in memory.
const MAX_SHOWN_MB: u64 = 20;
/// The largest file of any other kind, in MB, unless `WIKI_MAX_FILE_MB` says otherwise: a download, stored as it comes
/// (`?opaque=true`) and never whole in memory.
pub const MAX_FILE_MB: u64 = 1024;
/// A file that no page has used for this long is deleted: not in its text, an earlier version or a text being edited.
/// Until then someone may still be writing the page it is for.
const UNUSED_FILE_DAYS: u32 = 1;
/// Deleted pages stay in the trash for this long, and count as using their files until then. The wiki page's texts say
/// so too (`wiki_deleteText`, `wiki_trashHint`).
const TRASH_DAYS: u32 = 30;
const UPLOAD_PATH: &str = "/admin/api/media";
/// Files that come in parts, each beginning here (`…/{id}`, `…/{id}/finish`): stored as they come, too.
const PARTS_PATH: &str = "/admin/api/media/uploads";
/// The space that is the user's own wiki.
pub const HOME: &str = "home";
/// The largest answer to a save: a page's text, with what JSON makes of it.
const MAX_PAGE_BYTES: usize = 32 << 20;

fn pages_model() -> anyhow::Result<Model> {
    Ok(Model::from_yaml("pages", include_str!("wiki/pages.yaml"))?)
}

/// The pages of encrypted wikis (sealed.rs).
fn sealed_model() -> anyhow::Result<Model> {
    Ok(Model::from_yaml(
        sealed::COLLECTION,
        include_str!("wiki/sealed.yaml"),
    )?)
}

fn config(search: &SearchMode, max_file_mb: u64) -> Config {
    let mut config = Config {
        base_path: BASE.to_owned(),
        admin_ui: false,
        ..Config::default()
    };
    config.media.max_size_mb = MAX_SHOWN_MB.min(max_file_mb);
    // (the browser and the app keep to the limit itself; encrypted, a file is a little larger)
    config.media.opaque_max_size_mb = max_file_mb + 1;
    // files that are only downloaded, and all of an encrypted wiki's
    config
        .media
        .allowed_types
        .push("application/octet-stream".to_owned());
    config.media.delete_unused_after_days = UNUSED_FILE_DAYS;
    config.trash_days = TRASH_DAYS;
    config.search.mode = search.as_str();
    config
}

/// The OpenAPI spec of the wiki's API (`caley --wiki-openapi`, `frontend/wiki-openapi.json`): the pages are checked
/// against it as they are against Caley's own.
pub fn spec() -> anyhow::Result<serde_json::Value> {
    let models = Models::new(vec![pages_model()?, sealed_model()?])?;
    Ok(hazel_cms::openapi::admin(
        &models,
        &config(&SearchMode::Default, MAX_FILE_MB),
    ))
}

/// Opens the wikis kept in `dir` as `<name>.db` and `<name>-media/`. A changed `SEARCH_MODE` rebuilds their index.
/// `users` is Caley's own database: whom a space's owner adds is found there.
pub async fn open(
    dir: &Path,
    name: &str,
    search: &SearchMode,
    max_file_mb: u64,
    users: SqlitePool,
) -> anyhow::Result<Cms> {
    Ok(Cms::builder()
        .config(&config(search, max_file_mb))
        .models(vec![pages_model()?, sealed_model()?])
        .database(Database::path(dir.join(format!("{name}.db"))))
        .media(Media::fs(dir.join(format!("{name}-media"))))
        .secret_key_file(dir.join(format!("{name}.key")))
        // Caley has no admins or editors: everybody may make a space, and owns it
        .space_creators(Role::Author)
        .identity(SessionIdentity { users })
        .build()
        .await?)
}

/// The CMS's router, to nest at `BASE` behind the session layers and `RequireAuthLayer`.
/// `db` is Caley's own database: it knows which wikis are encrypted.
pub fn router(cms: &Cms, db: &SqlitePool) -> Router {
    routes(cms).layer(middleware::from_fn_with_state(db.clone(), sealed::guard))
}

fn routes(cms: &Cms) -> Router {
    cms.router()
        .layer(middleware::from_fn_with_state(cms.router(), publish_saves))
        .layer(middleware::from_fn(no_shared_uploads))
        .layer(middleware::from_fn(publish_imports))
        .layer(middleware::from_fn(visitors::as_shown))
        .layer(middleware::from_fn(visitors::only_widths))
        .layer(middleware::from_fn(visitors::in_turn))
        .layer(middleware::from_fn(uncompressed))
}

/// hazel-cms compresses its JSON for whoever accepts that, but the layers here read its answers (`publish_saves`,
/// `visitors::as_shown`), and Caley compresses the whole app itself (main.rs).
async fn uncompressed(mut request: Request, next: Next) -> Response {
    request.headers_mut().remove(header::ACCEPT_ENCODING);
    next.run(request).await
}

/// The signed-in user of Caley's session: an author of their own pages, never more (no shared collections, users,
/// keys or webhooks).
struct SessionIdentity {
    users: SqlitePool,
}

/// The user a request made in this process acts for (the demo's pages, a connected agent), and the name its changes
/// are kept under; no request from outside can carry it.
#[derive(Clone)]
struct ActingFor {
    user: String,
    name: Option<String>,
}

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
        if let Some(ActingFor { user, name }) = parts.extensions.get() {
            return Some(author(user.clone(), name.clone()));
        }
        let session = parts.extensions.get::<Session>()?;
        let id = session.get::<String>("user_id").await.ok().flatten()?;
        let name = session.get::<String>("display_name").await.ok().flatten();
        Some(author(id, name))
    }

    /// By the address the identity provider has verified, and nothing else (`db::user_by_verified_email`): the mail
    /// accounts and identities a user sets up in Caley are whatever they type.
    async fn find_person(&self, email: &str) -> Option<Principal> {
        match crate::db::user_by_verified_email(&self.users, email).await {
            Ok(found) => found.map(|(id, name)| author(id, name)),
            Err(e) => {
                eprintln!("[wiki] could not look up a user by email: {e}");
                None
            }
        }
    }
}

/// A file uploaded to hazel-cms without a space is everybody's: here it is then the uploader's own. With `space` it
/// belongs to that space, whose members alone see it.
async fn no_shared_uploads(mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if request.method() == Method::POST && path == UPLOAD_PATH || path.starts_with(PARTS_PATH) {
        let query = request.uri().query().unwrap_or_default();
        if !query
            .split('&')
            .any(|p| p.split('=').next() == Some("space"))
        {
            let and = if query.is_empty() { "" } else { "&" };
            let uri = format!("{path}?{query}{and}space={HOME}");
            match uri.parse() {
                Ok(uri) => *request.uri_mut() = uri,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            }
        }
    }
    next.run(request).await
}

/// An import publishes what it reads, as every save does (`publish_saves`), whatever the request says.
async fn publish_imports(mut request: Request, next: Next) -> Response {
    if request.method() == Method::POST
        && request.uri().path().ends_with("/collections/pages/import")
    {
        let path = request.uri().path();
        let query = request.uri().query().unwrap_or_default();
        let rest: String = query
            .split('&')
            .filter(|p| !p.is_empty() && p.split('=').next() != Some("publish"))
            .map(|p| format!("&{p}"))
            .collect();
        match format!("{path}?publish=true{rest}").parse() {
            Ok(uri) => *request.uri_mut() = uri,
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    }
    next.run(request).await
}

/// Whether a request changes what a page says or where it is: `{collections}/pages/entries` (POST: a new page),
/// `…/{id}` (PATCH), `…/{id}/move`, `…/{id}/live` and `…/{id}/revisions/{rev}/restore` (POST), and
/// `{collections}/pages/trash/{id}/restore` (POST), which brings a page back as a draft; the same for encrypted pages
/// (`{collections}/sealed/…`). It gives the address of the entries, those of the request's space.
fn saves(method: &Method, path: &str) -> Option<String> {
    let (before, rest) = path.split_once("/collections/")?;
    let (collection, rest) = rest.split_once('/')?;
    if !["pages", sealed::COLLECTION].contains(&collection) {
        return None;
    }
    let entries = format!("{before}/collections/{collection}/entries");
    if let Some(rest) = rest.strip_prefix("trash/") {
        return (method == Method::POST && rest.ends_with("/restore")).then_some(entries);
    }
    let rest = rest.strip_prefix("entries")?;
    let rest: Vec<&str> = rest.split('/').skip(1).collect();
    let saves = match (method, rest.as_slice()) {
        (&Method::POST, [] | [_, "move" | "live"] | [_, "revisions", _, "restore"]) => true,
        (&Method::PATCH, [_]) => true,
        _ => false,
    };
    saves.then_some(entries)
}

/// Caley has no drafts: whatever is saved is published in the same request, public pages included. hazel-cms keeps
/// a draft and a published copy of each page and shows readers the published one.
///
/// The answer is the published page. Is it saved but cannot be published, that is the answer; has somebody saved it
/// again in between, theirs is what is published, with this save under it.
async fn publish_saves(State(cms): State<Router>, request: Request, next: Next) -> Response {
    let Some(entries) = saves(request.method(), request.uri().path()) else {
        return next.run(request).await;
    };
    let mut publish = Request::new(Body::empty());
    *publish.method_mut() = Method::POST;
    let space = request
        .uri()
        .query()
        .and_then(|q| q.split('&').find(|p| p.starts_with("space=")))
        .map(|p| format!("?{p}"))
        .unwrap_or_default();
    // who is asking; the rest of the request is about the save
    let headers = request.headers();
    for name in [&header::COOKIE, &WRITE_HEADER] {
        if let Some(value) = headers.get(name) {
            publish.headers_mut().insert(name, value.clone());
        }
    }
    if let Some(session) = request.extensions().get::<Session>() {
        publish.extensions_mut().insert(session.clone());
    }
    if let Some(user) = request.extensions().get::<ActingFor>() {
        publish.extensions_mut().insert(user.clone());
    }

    let saved = next.run(request).await;
    if !saved.status().is_success() {
        return saved;
    }
    let (parts, body) = saved.into_parts();
    let failed = |e: String| {
        eprintln!("[wiki] a saved page could not be published: {e}");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    };
    let bytes = match axum::body::to_bytes(body, MAX_PAGE_BYTES).await {
        Ok(bytes) => bytes,
        Err(e) => return failed(e.to_string()),
    };
    let page: SavedPage = match serde_json::from_slice(&bytes) {
        Ok(page) => page,
        Err(e) => return failed(e.to_string()),
    };
    if page.published_at.is_some() && !page.changed {
        return Response::from_parts(parts, Body::from(bytes));
    }
    let (Ok(uri), Ok(rev)) = (
        format!("{entries}/{}/publish{space}", page.id).parse(),
        format!("\"{}\"", page.rev).parse(),
    ) else {
        return failed(format!("page {:?}", page.id));
    };
    *publish.uri_mut() = uri;
    publish.headers_mut().insert(header::IF_MATCH, rev);
    let mut published = match cms.oneshot(publish).await {
        Ok(response) => response,
        Err(e) => match e {},
    };
    if published.status() == StatusCode::CONFLICT {
        return Response::from_parts(parts, Body::from(bytes));
    }
    if published.status().is_success() {
        *published.status_mut() = parts.status;
        if let Some(location) = parts.headers.get(header::LOCATION) {
            published
                .headers_mut()
                .insert(header::LOCATION, location.clone());
        }
    }
    published
}

/// What `publish_saves` reads of a saved page.
#[derive(serde::Deserialize)]
struct SavedPage {
    id: String,
    rev: i64,
    changed: bool,
    published_at: Option<String>,
}

/// The wikis' background work, until `shutdown`.
pub async fn run(
    cms: Cms,
    db: SqlitePool,
    shutdown: CancellationToken,
) -> Result<(), hazel_cms::Error> {
    let keep = async || {
        if let Err(e) = sealed::keep_files_of_unsaved(&cms, &db).await {
            eprintln!("[wiki] the files of unsaved encrypted texts could not be kept: {e:#}");
        }
    };
    // before hazel-cms looks for unused files, which it does at once: the server may have been off for days
    keep().await;
    let hourly = async {
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            keep().await;
        }
    };
    tokio::select! {
        ended = cms.clone().run(shutdown) => ended,
        () = hourly => unreachable!(),
    }
}

/// Whether a visitor who is not signed in may ask for `path`: a page by its id, files and resized images. hazel-cms
/// decides which of them are public (a page someone made public, and the files it uses) and answers 404 for any other.
pub fn open_to_visitors(method: &Method, path: &str) -> bool {
    let Some(path) = path.strip_prefix(BASE) else {
        return false;
    };
    let one = |rest: &str| !rest.is_empty() && !rest.contains('/');
    matches!(*method, Method::GET | Method::HEAD)
        && (path == "/img"
            || path.starts_with("/media/")
            || path.strip_prefix("/api/v1/pages/").is_some_and(one))
}

/// Whether the page `id` is public and has a code block in `lang` that says exactly `text`: what a visitor may have
/// drawn (diagrams.rs). Asked as a visitor, so hazel-cms decides what is public.
pub async fn public_page_has_code(cms: &Cms, id: &str, lang: &str, text: &str) -> bool {
    fn has(node: &serde_json::Value, lang: &str, text: &str) -> bool {
        node["type"] == "code"
            && node["value"] == text
            && node["lang"]
                .as_str()
                .is_some_and(|l| l.eq_ignore_ascii_case(lang))
            || node["children"]
                .as_array()
                .is_some_and(|c| c.iter().any(|n| has(n, lang, text)))
    }
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if id.is_empty() || !id.bytes().all(plain) {
        return false;
    }
    let Ok(request) = Request::get(format!("/api/v1/pages/{id}?md=tree")).body(Body::empty())
    else {
        return false;
    };
    let response = match cms.router().oneshot(request).await {
        Ok(response) => response,
        Err(e) => match e {},
    };
    if !response.status().is_success() {
        return false;
    }
    let Ok(bytes) = axum::body::to_bytes(response.into_body(), MAX_PAGE_BYTES).await else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|page| has(&page["md"]["body"], lang, text))
}

/// Why a user's wiki was not deleted.
pub enum NotDeleted {
    /// Others are in a space that only this user owns: it goes to one of them, or is deleted, first.
    OwnsSpaces,
    Failed(anyhow::Error),
}

/// Deletes the user's pages, their history and files, the spaces nobody else is in, and their place in the others.
/// Refused, with nothing deleted, while others are in a space that only this user owns.
pub async fn delete_user(cms: &Cms, user_id: &str) -> Result<(), NotDeleted> {
    match cms.delete_user(user_id).await {
        Ok(_) => Ok(()),
        Err(hazel_cms::Error::Store(StoreError::LastOwner)) => Err(NotDeleted::OwnsSpaces),
        Err(e) => Err(NotDeleted::Failed(e.into())),
    }
}

/// Deletes the wikis of a public demo's visitor (demo/sandboxes.rs), the shared ones too: who else is in them is part
/// of the demo.
pub async fn delete_visitor(cms: &Cms, db: &SqlitePool, user_id: &str) -> anyhow::Result<()> {
    for (space, role) in cms.spaces_of(user_id).await? {
        if matches!(role, SpaceRole::Owner) {
            cms.delete_space(&space.id, user_id).await?;
            sealed::forget(db, &space.id).await?;
        }
    }
    cms.delete_user(user_id).await?;
    Ok(())
}

/// A request to the wiki's API in this process, as `user`, whose changes are kept under `name`: the status and the
/// answer's JSON (null without one).
pub async fn ask_as(
    cms: &Cms,
    user: &str,
    name: Option<&str>,
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> anyhow::Result<(StatusCode, serde_json::Value)> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(WRITE_HEADER, "1")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ActingFor {
            user: user.to_owned(),
            name: name.map(str::to_owned),
        })
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))?;
    let response = routes(cms).oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), MAX_PAGE_BYTES).await?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or_default()))
}

/// `ask_as`, for what must succeed.
async fn call_as(
    cms: &Cms,
    user: &str,
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> anyhow::Result<serde_json::Value> {
    let (status, answer) = ask_as(cms, user, None, method, path, body).await?;
    anyhow::ensure!(status.is_success(), "{path}: {status} {answer}");
    Ok(answer)
}

/// A wiki of the user's: their own, or a shared one they are in.
pub struct Wiki {
    /// `home` is the user's own
    pub space: String,
    /// what hazel-cms keeps its pages under
    scope: String,
    /// empty for the user's own
    pub name: String,
    pub writable: bool,
}

/// The user's wikis that the server can read, their own first: all but the encrypted ones.
pub async fn wikis_of(cms: &Cms, db: &SqlitePool, user: &str) -> anyhow::Result<Vec<Wiki>> {
    let own = Wiki {
        space: HOME.to_owned(),
        scope: user.to_owned(),
        name: String::new(),
        writable: true,
    };
    let mut wikis = vec![own];
    for (space, role) in cms.spaces_of(user).await? {
        if !sealed::is_encrypted(db, &space.id).await? {
            wikis.push(Wiki {
                space: space.id,
                scope: space.scope,
                name: space.name,
                writable: !matches!(role, SpaceRole::Viewer),
            });
        }
    }
    Ok(wikis)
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
    // (key, the parent's key, title, body); `{key}` in a body is the id of an earlier page; `STAGES`: those on the board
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
        (
            "applications",
            "work",
            "Applications",
            include_str!("wiki/demo/applications.md"),
        ),
        (
            "acme",
            "applications",
            "Design lead at Acme",
            include_str!("wiki/demo/acme.md"),
        ),
        (
            "northwind",
            "applications",
            "Product designer at Northwind",
            include_str!("wiki/demo/northwind.md"),
        ),
        (
            "globex",
            "applications",
            "UX engineer at Globex",
            include_str!("wiki/demo/globex.md"),
        ),
    ];
    const STAGES: [(&str, &str); 3] = [
        ("acme", "talking"),
        ("northwind", "waiting"),
        ("globex", "rejected"),
    ];
    let mut ids: Vec<(&str, String)> = Vec::new();
    for (key, parent, title, body) in pages {
        let body = ids.iter().fold(body.to_owned(), |body, (key, id)| {
            body.replace(&format!("{{{key}}}"), id)
        });
        let parent = ids.iter().find(|(key, _)| *key == parent).map(|(_, id)| id);
        let mut page =
            serde_json::json!({ "parent_id": parent, "data": { "title": title, "body": body } });
        if let Some((_, stage)) = STAGES.iter().find(|(k, _)| *k == key) {
            page["data"]["stage"] = (*stage).into();
        }
        let saved = call_as(cms, user, Method::POST, ENTRIES, Some(page)).await?;
        let id = saved["id"].as_str().unwrap_or_default().to_owned();
        ids.push((key, id));
    }
    Ok(())
}

/// The demo's shared wiki, "Family", with two pages and `other` in it; nothing while the demo user is in one.
pub async fn seed_demo_space(cms: &Cms, user: &str, other: &str) -> anyhow::Result<()> {
    if !cms.spaces_of(user).await?.is_empty() {
        return Ok(());
    }
    let space = cms.create_space("Family", user, Some("Demo User")).await?;
    cms.add_space_member(
        &space.id,
        other,
        Some("Alice Brennan"),
        SpaceRole::Editor,
        user,
    )
    .await?;
    let uri = format!(
        "/admin/api/collections/pages/entries?space={space}",
        space = space.id
    );
    for (title, body) in [
        ("Summer holiday", include_str!("wiki/demo/holiday.md")),
        ("House rules", include_str!("wiki/demo/rules.md")),
    ] {
        let page = serde_json::json!({ "data": { "title": title, "body": body } });
        call_as(cms, user, Method::POST, &uri, Some(page)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
