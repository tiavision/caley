use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::cross_user_tests::{Payload, call as api_call, case, router as app_as};
use crate::jmap::api_tests::app_state;

const ALICE: &str = "auth0|alice";
const MALLORY: &str = "auth0|mallory";
const ENTRIES: &str = "/wiki-api/admin/api/collections/pages/entries";
/// a PNG of one pixel
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54,
    0x78, 0x9c, 0x63, 0, 1, 0, 0, 5, 0, 1, 0x0d, 0x0a, 0x2d, 0xb4, 0, 0, 0, 0, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 32 << 20)
        .await
        .unwrap();
    (status, body.to_vec())
}

/// A request of `user`'s to the wiki, with the header its writes need.
async fn ask(
    app: &Router,
    user: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    ask_at(app, user, method, uri, body, None).await
}

async fn ask_at(
    app: &Router,
    user: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
    rev: Option<i64>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-test-user", user)
        .header("x-cms-request", "1")
        .header("content-type", "application/json");
    if let Some(rev) = rev {
        request = request.header("if-match", format!("\"{rev}\""));
    }
    let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
    let (status, body) = send(app, request.body(body).unwrap()).await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn new_page(app: &Router, user: &str, title: &str, body: &str) -> Value {
    let page = json!({ "data": { "title": title, "body": body } });
    let (status, page) = ask(app, user, "POST", ENTRIES, Some(page)).await;
    assert_eq!(status, StatusCode::CREATED, "{page}");
    page
}

async fn upload(
    app: &Router,
    user: &str,
    fields: &[(&str, &str)],
    file: &[u8],
) -> (StatusCode, Value) {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend(
            format!("--B\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .bytes(),
        );
    }
    body.extend(b"--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"my \xc3\xa4 dot.png\"\r\n\r\n");
    body.extend(file);
    body.extend(b"\r\n--B--\r\n");
    let request = Request::post("/wiki-api/admin/api/media")
        .header("x-test-user", user)
        .header("x-cms-request", "1")
        .header("content-type", "multipart/form-data; boundary=B")
        .body(Body::from(body))
        .unwrap();
    let (status, body) = send(app, request).await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[test]
fn wiki_openapi_spec_is_current() {
    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/wiki-openapi.json");
    let json = format!("{:#}\n", spec().unwrap());
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(FILE, &json).unwrap();
        return;
    }
    assert!(
        std::fs::read_to_string(FILE).unwrap_or_default() == json,
        "frontend/wiki-openapi.json is stale: run `UPDATE_OPENAPI=1 cargo test openapi` in backend/"
    );
}

/// The router is where its links say it is, and hazel-cms finds itself there.
#[tokio::test]
async fn the_mount_is_right() {
    let state = app_state().await;
    assert_eq!(state.wiki.base_path(), BASE);
    let app = Router::new().nest(BASE, router(&state.wiki));
    state.wiki.verify_mount(&app).await.unwrap();
}

/// hazel-cms knows every search mode Caley does.
#[tokio::test]
async fn every_search_mode_opens_the_wiki() {
    let dir = std::env::temp_dir().join(format!("caley-wiki-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    for mode in [
        "default",
        "trigram",
        "Arabic",
        "Danish",
        "Dutch",
        "English",
        "Finnish",
        "French",
        "German",
        "Greek",
        "Hungarian",
        "Italian",
        "Norwegian",
        "Portuguese",
        "Romanian",
        "Russian",
        "Spanish",
        "Swedish",
        "Tamil",
        "Turkish",
    ] {
        open(&dir, "wiki", &mode.parse().unwrap())
            .await
            .unwrap_or_else(|e| panic!("{mode}: {e}"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// The app as served: signed out, nothing of the wiki answers.
#[tokio::test]
async fn signed_out_is_a_401() {
    let state = app_state().await;
    let store = crate::session_store::SqliteStore::new(state.db.clone());
    store.migrate().await.unwrap();
    let static_dir = state.data_dir.to_str().unwrap().to_owned();
    let app = crate::app(state, store, &static_dir).unwrap();
    for (method, path) in [
        ("GET", "/wiki-api/admin/api/collections/pages/tree"),
        ("GET", "/wiki-api/admin/api/events"),
        ("GET", "/wiki-api/admin/api/openapi.json"),
        ("GET", "/wiki-api/api/v1/openapi.json"),
        ("GET", "/wiki-api/media/x/y.png"),
        ("POST", ENTRIES),
        ("POST", "/wiki-api/admin/api/media"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-cms-request", "1")
            .body(Body::empty())
            .unwrap();
        let (status, _) = send(&app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

/// A page is written, moved, linked, found, restored and deleted by its owner.
#[tokio::test]
async fn the_owner_works_with_pages() {
    let state = app_state().await;
    let app = app_as(&state);
    let parent = new_page(&app, ALICE, "Travel", "").await;
    let parent_id = parent["id"].as_str().unwrap();
    let page = new_page(
        &app,
        ALICE,
        "Lisbon",
        &format!("Up: [Travel](entry:{parent_id})"),
    )
    .await;
    let id = page["id"].as_str().unwrap();

    let moved = json!({ "parent_id": parent_id, "after": null });
    let (status, moved) = ask(
        &app,
        ALICE,
        "POST",
        &format!("{ENTRIES}/{id}/move"),
        Some(moved),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let by_path = "/wiki-api/admin/api/collections/pages/by-path?md=tree&path=";
    let (status, read) = ask(&app, ALICE, "GET", &format!("{by_path}travel/lisbon"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(read.to_string().contains("/wiki/?path=travel"), "{read}");

    // a save against an old revision is refused
    let rev = read["rev"].as_i64().unwrap();
    let edit = json!({ "data": { "body": "Tram 28" } });
    let uri = format!("{ENTRIES}/{id}");
    let (status, saved) = ask_at(&app, ALICE, "PATCH", &uri, Some(edit.clone()), Some(rev)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, _) = ask_at(&app, ALICE, "PATCH", &uri, Some(edit), Some(rev)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (_, found) = ask(
        &app,
        ALICE,
        "GET",
        "/wiki-api/admin/api/search?q=tram",
        None,
    )
    .await;
    assert_eq!(found["items"][0]["id"], id, "{found}");
    let (_, found) = ask(
        &app,
        MALLORY,
        "GET",
        "/wiki-api/admin/api/search?q=tram",
        None,
    )
    .await;
    assert_eq!(found["items"], json!([]));

    let (_, revisions) = ask(&app, ALICE, "GET", &format!("{uri}/revisions"), None).await;
    assert!(
        revisions["items"].as_array().unwrap().len() >= 2,
        "{revisions}"
    );
    let rev = saved["rev"].as_i64().unwrap();
    let (status, back) = ask_at(
        &app,
        ALICE,
        "POST",
        &format!("{uri}/revisions/1/restore"),
        None,
        Some(rev),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert!(back["data"]["body"].as_str().unwrap().starts_with("Up:"));

    let rev = back["rev"].as_i64().unwrap();
    let (status, _) = ask_at(&app, ALICE, "DELETE", &uri, None, Some(rev)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// Another user, naming the owner's ids, neither reads nor changes anything.
#[tokio::test]
async fn nobody_reaches_anothers_wiki() {
    let state = app_state().await;
    let app = app_as(&state);
    let page = new_page(&app, ALICE, "ALICESECRET", "ALICESECRET text").await;
    let id = page["id"].as_str().unwrap();
    let (status, file) = upload(&app, ALICE, &[], PNG).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    let file_id = file["id"].as_str().unwrap();
    let mine = new_page(&app, MALLORY, "Mine", "").await;
    let mine = mine["id"].as_str().unwrap();

    let entry = format!("{ENTRIES}/{id}");
    let edit = Some(json!({ "data": { "title": "taken" } }));
    let pages = "/wiki-api/admin/api/collections/pages";
    for (method, uri, body) in [
        ("GET", entry.clone(), None),
        ("PATCH", entry.clone(), edit),
        ("DELETE", format!("{entry}?force=true"), None),
        (
            "POST",
            format!("{entry}/move"),
            Some(json!({ "parent_id": null, "after": null })),
        ),
        (
            "POST",
            format!("{ENTRIES}/{mine}/move"),
            Some(json!({ "parent_id": id, "after": null })),
        ),
        (
            "POST",
            ENTRIES.to_owned(),
            Some(json!({ "parent_id": id, "data": { "title": "Below" } })),
        ),
        ("GET", format!("{entry}/backlinks"), None),
        ("GET", format!("{entry}/revisions"), None),
        ("GET", format!("{entry}/revisions/1"), None),
        ("POST", format!("{entry}/revisions/1/restore"), None),
        ("GET", format!("{pages}/by-path?path=alicesecret"), None),
        ("GET", format!("/wiki-api/admin/api/media/{file_id}"), None),
        (
            "PATCH",
            format!("/wiki-api/admin/api/media/{file_id}"),
            Some(json!({ "alt": "taken" })),
        ),
        (
            "DELETE",
            format!("/wiki-api/admin/api/media/{file_id}"),
            None,
        ),
        ("GET", format!("/wiki-api/media/{file_id}/dot.png"), None),
        ("GET", format!("/wiki-api/media/{file_id}"), None),
    ] {
        let (status, answer) = ask_at(&app, MALLORY, method, &uri, body, Some(1)).await;
        assert!(
            status.is_client_error(),
            "{method} {uri}: {status} {answer}"
        );
        assert!(
            !answer.to_string().contains("ALICESECRET"),
            "{method} {uri}: {answer}"
        );
    }
    for uri in [
        format!("{pages}/tree"),
        format!("{pages}/entries"),
        "/wiki-api/admin/api/search?q=alicesecret".to_owned(),
        "/wiki-api/admin/api/media".to_owned(),
        "/wiki-api/admin/api/changes".to_owned(),
    ] {
        let (_, answer) = ask(&app, MALLORY, "GET", &uri, None).await;
        let answer = answer.to_string();
        assert!(
            !answer.contains("ALICESECRET") && !answer.contains(file_id),
            "{uri}: {answer}"
        );
    }
    // what runs the CMS is nobody's
    for path in ["users", "api-keys", "webhooks", "audit"] {
        let (status, _) = ask(
            &app,
            MALLORY,
            "GET",
            &format!("/wiki-api/admin/api/{path}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (_, page) = ask(&app, ALICE, "GET", &entry, None).await;
    assert_eq!(page["data"]["title"], "ALICESECRET");
}

/// A file is its uploader's alone, whatever the form asks for; its bytes and name arrive unchanged.
#[tokio::test]
async fn uploads_are_always_personal() {
    let state = app_state().await;
    let app = app_as(&state);
    for fields in [
        &[][..],
        &[("personal", "false")],
        &[("alt", "A dot"), ("other", "x")],
    ] {
        let (status, file) = upload(&app, ALICE, fields, PNG).await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        assert_eq!(file["personal"], true, "{file}");
        assert!(file["filename"].as_str().unwrap().contains("dot"), "{file}");
        let url = file["url"].as_str().unwrap();
        assert!(url.starts_with("/wiki-api/media/"), "{url}");
        let get = |user: &str| {
            Request::get(url)
                .header("x-test-user", user)
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(send(&app, get(ALICE)).await, (StatusCode::OK, PNG.to_vec()));
        assert_eq!(send(&app, get(MALLORY)).await.0, StatusCode::NOT_FOUND);
    }
    // what is no image or PDF is refused, as is a file over the limit
    let (status, _) = upload(&app, ALICE, &[], b"<script>alert(1)</script>").await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, _) = upload(&app, ALICE, &[], &vec![0; 22 << 20]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    // a file larger than axum's own limit of 2 MB arrives
    let mut large = PNG.to_vec();
    large.resize(5 << 20, 0);
    let (status, answer) = upload(&app, ALICE, &[], &large).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// The write header keeps another site's form from writing.
#[tokio::test]
async fn a_write_needs_the_header() {
    let state = app_state().await;
    let app = app_as(&state);
    let page = Payload::Json(json!({ "data": { "title": "x" } }));
    let (status, _) = api_call(&app, ALICE, &case("POST", ENTRIES, page)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// Deleting the account takes the user's pages and files, and nobody else's.
#[tokio::test]
async fn deleting_the_account_deletes_the_wiki() {
    let state = app_state().await;
    let app = app_as(&state);
    for user in [ALICE, MALLORY] {
        crate::db::ensure_user(&state.db, user, None).await.unwrap();
        new_page(&app, user, "Diary", "").await;
        upload(&app, user, &[], PNG).await;
    }
    let (status, _) = api_call(&app, ALICE, &case("DELETE", "/api/account", Payload::None)).await;
    assert_eq!(status, StatusCode::OK);
    for (user, left) in [(ALICE, 0), (MALLORY, 1)] {
        let tree = "/wiki-api/admin/api/collections/pages/tree";
        let (_, tree) = ask(&app, user, "GET", tree, None).await;
        assert_eq!(tree["items"].as_array().unwrap().len(), left, "{user}");
        let (_, files) = ask(&app, user, "GET", "/wiki-api/admin/api/media", None).await;
        assert_eq!(files["items"].as_array().unwrap().len(), left, "{user}");
    }
}

/// The demo's pages are there once, their links leading somewhere, and the user's own changes stay.
#[tokio::test]
async fn the_demo_has_pages() {
    let state = app_state().await;
    let app = app_as(&state);
    seed_demo(&state.wiki, ALICE).await.unwrap();
    let uri = "/wiki-api/admin/api/collections/pages/tree";
    let (_, first) = ask(&app, ALICE, "GET", uri, None).await;
    assert_eq!(first["items"].as_array().unwrap().len(), 8, "{first}");
    seed_demo(&state.wiki, ALICE).await.unwrap();
    let (_, second) = ask(&app, ALICE, "GET", uri, None).await;
    assert_eq!(first, second);
    let packing = "/wiki-api/admin/api/collections/pages/by-path?path=travel/packing-list&md=tree";
    let (_, page) = ask(&app, ALICE, "GET", packing, None).await;
    assert!(page.to_string().contains("/wiki/?path=travel"), "{page}");
    assert!(!page.to_string().contains("{travel}"));
}
