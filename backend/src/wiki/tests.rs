use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::cross_user_tests::{Payload, call as api_call, case, router as app_as};
use crate::jmap::api_tests::app_state;
use crate::oidc::AppState;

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
        // (what an encrypted wiki is told; the first key's number)
        .header("x-wiki-key", "1")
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
    upload_to(app, user, "", fields, file).await
}

async fn upload_to(
    app: &Router,
    user: &str,
    query: &str,
    fields: &[(&str, &str)],
    file: &[u8],
) -> (StatusCode, Value) {
    let uri = format!("/wiki-api/admin/api/media{query}");
    post_file(app, user, &uri, fields, file).await
}

async fn post_file(
    app: &Router,
    user: &str,
    uri: &str,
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
    let request = Request::post(uri)
        .header("x-test-user", user)
        .header("x-cms-request", "1")
        // (what an encrypted wiki is told; the first key's number)
        .header("x-wiki-key", "1")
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
    let app = Router::new().nest(BASE, router(&state.wiki, &state.db));
    state.wiki.verify_mount(&app).await.unwrap();
}

/// hazel-cms knows every search mode Caley does.
#[tokio::test]
async fn every_search_mode_opens_the_wiki() {
    let dir = std::env::temp_dir().join(format!("caley-wiki-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
        .await
        .unwrap();
    let languages = crate::search::LANGUAGES
        .iter()
        .map(|l| SearchMode::Stemmed(*l).as_str());
    for mode in ["default", "trigram"]
        .map(str::to_owned)
        .into_iter()
        .chain(languages)
    {
        open(
            &dir,
            "wiki",
            &mode.parse().unwrap(),
            MAX_FILE_MB,
            db.clone(),
        )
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
        ("GET", "/wiki-api/api/v1/pages"),
        ("GET", "/wiki-api/api/v1/pages/x/children"),
        ("GET", "/wiki-api/api/v1/search?q=x"),
        ("GET", "/wiki-api/admin/api/spaces"),
        (
            "GET",
            "/wiki-api/admin/api/collections/pages/entries/x/live",
        ),
        ("POST", "/wiki-api/api/v1/pages/x"),
        ("POST", "/wiki-api/media/x"),
        ("POST", ENTRIES),
        ("POST", "/wiki-api/admin/api/media"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-cms-request", "1")
            // (what an encrypted wiki is told; the first key's number)
            .header("x-wiki-key", "1")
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
    assert!(
        read.to_string().contains("/wiki/?space=home&path=travel"),
        "{read}"
    );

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
    // titles by id: its owner reads them, somebody else is not even told that there is such a page
    let linked = format!("/wiki-api/admin/api/linked?ids={id},{mine}");
    let (_, answer) = ask(&app, ALICE, "GET", &linked, None).await;
    assert_eq!(answer["items"].as_array().unwrap().len(), 1, "{answer}");
    assert_eq!(answer["items"][0]["title"], "ALICESECRET");
    let (_, answer) = ask(&app, MALLORY, "GET", &linked, None).await;
    assert_eq!(answer["items"].as_array().unwrap().len(), 1, "{answer}");
    assert_eq!(answer["items"][0]["id"], mine);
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

/// Without a space a file is its uploader's alone, whatever the form asks for; its bytes arrive unchanged.
#[tokio::test]
async fn an_upload_without_a_space_is_personal() {
    let state = app_state().await;
    let app = app_as(&state);
    for fields in [&[][..], &[("personal", "false")], &[("alt", "A dot")]] {
        let (status, file) = upload(&app, ALICE, fields, PNG).await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        let url = file["url"].as_str().unwrap();
        assert!(url.starts_with("/wiki-api/media/"), "{url}");
        assert_eq!(
            fetch(&app, ALICE, url).await,
            (StatusCode::OK, PNG.to_vec())
        );
        assert_eq!(fetch(&app, MALLORY, url).await.0, StatusCode::NOT_FOUND);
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

async fn fetch(app: &Router, user: &str, url: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::get(url).header("x-test-user", user);
    send(app, request.body(Body::empty()).unwrap()).await
}

/// Every save is what readers see, in the same request.
#[tokio::test]
async fn a_save_is_published() {
    let state = app_state().await;
    let app = app_as(&state);
    let published = |page: &Value| {
        assert_eq!(page["status"], "published", "{page}");
        assert_eq!(page["changed"], false, "{page}");
    };
    let page = new_page(&app, ALICE, "Diary", "one").await;
    published(&page);
    let uri = format!("{ENTRIES}/{}", page["id"].as_str().unwrap());
    let edit = json!({ "data": { "body": "two", "slug": "log" } });
    let (_, page) = ask_at(&app, ALICE, "PATCH", &uri, Some(edit), page["rev"].as_i64()).await;
    published(&page);
    assert_eq!(page["data"]["body"], "two");
    let parent = new_page(&app, ALICE, "Notes", "").await;
    let to = json!({ "parent_id": parent["id"], "after": null });
    let (_, page) = ask(&app, ALICE, "POST", &format!("{uri}/move"), Some(to)).await;
    published(&page);
    let by_path = "/wiki-api/admin/api/collections/pages/by-path?path=notes/log";
    let (status, read) = ask(&app, ALICE, "GET", by_path, None).await;
    assert_eq!(
        (status, &read["data"]["body"]),
        (StatusCode::OK, &json!("two"))
    );
    // the shared text of live editing, saved as it is
    let (status, page) = ask(&app, ALICE, "POST", &format!("{uri}/live"), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    published(&page);
    let restore = format!("{uri}/revisions/1/restore");
    let (_, page) = ask_at(&app, ALICE, "POST", &restore, None, page["rev"].as_i64()).await;
    published(&page);
    assert_eq!(page["data"]["body"], "one");
}

/// Browsers accept compressed answers, which hazel-cms then sends: a save is published and a public page read all the
/// same.
#[tokio::test]
async fn a_browser_that_accepts_compression_saves_and_reads() {
    let state = app_state().await;
    let app = app_as(&state);
    let long = "A line of the page.\n\n".repeat(200);
    let as_browser = |method: &str, uri: &str, body: Body| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-test-user", ALICE)
            .header("x-cms-request", "1")
            // (what an encrypted wiki is told; the first key's number)
            .header("x-wiki-key", "1")
            .header("content-type", "application/json")
            .header("accept-encoding", "gzip, deflate, br, zstd")
            .body(body)
            .unwrap()
    };
    let new = json!({ "data": { "title": "Long", "body": long } }).to_string();
    let (status, saved) = send(&app, as_browser("POST", ENTRIES, Body::from(new))).await;
    assert_eq!(status, StatusCode::CREATED);
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved["status"], "published", "{saved}");
    let id = saved["id"].as_str().unwrap();
    let share = format!("{ENTRIES}/{id}/share");
    let (status, _) = send(&app, as_browser("POST", &share, Body::empty())).await;
    assert!(status.is_success(), "{status}");
    let public = format!("/wiki-api/api/v1/pages/{id}");
    let (status, page) = send(&app, as_browser("GET", &public, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    let page: Value = serde_json::from_slice(&page).unwrap();
    assert_eq!(page["data"]["title"], "Long");
}

/// A page that was moved is found at its old address, by its owner alone; one that was deleted is not, not even by who
/// has its public link.
#[tokio::test]
async fn old_addresses_lead_to_the_page_until_it_is_deleted() {
    let state = app_state().await;
    let app = app_as(&state);
    let page = new_page(&app, ALICE, "Diary", "one").await;
    let id = page["id"].as_str().unwrap();
    let uri = format!("{ENTRIES}/{id}");
    let edit = json!({ "data": { "slug": "log" } });
    let (status, page) = ask_at(&app, ALICE, "PATCH", &uri, Some(edit), page["rev"].as_i64()).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let old = "/wiki-api/admin/api/collections/pages/by-path?path=diary";
    let (status, read) = ask(&app, ALICE, "GET", old, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(
        (&read["path"], &read["moved_from"]),
        (&json!("log"), &json!("diary"))
    );
    let (status, _) = ask(&app, MALLORY, "GET", old, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = ask(&app, ALICE, "POST", &format!("{uri}/share"), None).await;
    assert!(status.is_success(), "{status}");
    let public = format!("/wiki-api/api/v1/pages/{id}");
    assert_eq!(
        ask(&app, MALLORY, "GET", &public, None).await.0,
        StatusCode::OK
    );
    let (status, _) = ask(&app, ALICE, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for uri in [old, &uri, &public] {
        let (status, _) = ask(&app, ALICE, "GET", uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let trash = "/wiki-api/admin/api/collections/pages/trash";
    let (_, own) = ask(&app, ALICE, "GET", trash, None).await;
    assert_eq!(own["items"].as_array().unwrap().len(), 1, "{own}");
    let (_, others) = ask(&app, MALLORY, "GET", trash, None).await;
    assert_eq!(others["items"], json!([]));

    // it comes back for readers at once, but not for the public
    let restore = format!(
        "{trash}/{}/restore",
        own["items"][0]["id"].as_str().unwrap()
    );
    let (status, _) = ask(&app, MALLORY, "POST", &restore, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, back) = ask(&app, ALICE, "POST", &restore, None).await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(
        (&back["id"], &back["status"]),
        (&page["id"], &json!("published"))
    );
    let (status, read) = ask(&app, ALICE, "GET", old, None).await;
    assert_eq!((status, &read["path"]), (StatusCode::OK, &json!("log")));
    assert_eq!(read["public"], false);
    let (status, _) = ask(&app, MALLORY, "GET", &public, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The trash of a shared wiki is for who may write there.
#[tokio::test]
async fn the_trash_of_a_shared_wiki_is_its_writers() {
    const TRASH: &str = "/wiki-api/admin/api/collections/pages/trash";
    for (role, may) in [("viewer", false), ("editor", true)] {
        let state = app_state().await;
        let app = app_as(&state);
        let space = shared_space(&state, &app, role).await;
        let body = json!({ "data": { "title": "Plan", "body": "" } });
        let new = format!("{ENTRIES}?space={space}");
        let (_, page) = ask(&app, ALICE, "POST", &new, Some(body)).await;
        let page = format!("{ENTRIES}/{}?space={space}", page["id"].as_str().unwrap());
        assert_eq!(
            ask(&app, ALICE, "DELETE", &page, None).await.0,
            StatusCode::NO_CONTENT
        );
        let list = format!("{TRASH}?space={space}");
        let (_, own) = ask(&app, ALICE, "GET", &list, None).await;
        let id = own["items"][0]["id"].as_str().unwrap();
        let restore = format!("{TRASH}/{id}/restore?space={space}");
        for user in [MALLORY, BOB] {
            let may = may && user == BOB;
            assert_eq!(
                ask(&app, user, "GET", &list, None).await.0.is_success(),
                may
            );
            let (status, back) = ask(&app, user, "POST", &restore, None).await;
            assert_eq!(status.is_success(), may, "{user} as {role}: {back}");
            if may {
                assert_eq!(back["status"], "published", "{back}");
            }
        }
    }
}

/// A wiki goes into another one as a zip archive of Markdown files, and its pages are there for readers at once.
#[tokio::test]
async fn a_wiki_is_exported_and_imported() {
    const PAGES: &str = "/wiki-api/admin/api/collections/pages";
    let state = app_state().await;
    let app = app_as(&state);
    let (_, dot) = upload(&app, ALICE, &[], PNG).await;
    let trip = new_page(&app, ALICE, "Trip", "").await;
    let body = format!(
        "[trip](entry:{}) ![dot]({})",
        trip["id"].as_str().unwrap(),
        dot["url"].as_str().unwrap()
    );
    new_page(&app, ALICE, "Home", &body).await;
    let (status, zip) = fetch(&app, ALICE, &format!("{PAGES}/export")).await;
    assert_eq!(status, StatusCode::OK);

    // a space's reader takes it along, but brings nothing in
    let space = shared_space(&state, &app, "viewer").await;
    let shared = format!("{PAGES}/import?space={space}");
    let (status, answer) = post_file(&app, BOB, &shared, &[], &zip).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let (status, _) = fetch(&app, BOB, &format!("{PAGES}/export?space={space}")).await;
    assert_eq!(status, StatusCode::OK);

    // whatever the request says of publishing
    let own = format!("{PAGES}/import?publish=false");
    let plan = format!("{own}&dry_run=true");
    let (_, answer) = post_file(&app, MALLORY, &plan, &[], &zip).await;
    assert_eq!(answer["created"], 2, "{answer}");
    let (_, page) = ask(&app, MALLORY, "GET", &format!("{PAGES}/tree"), None).await;
    assert_eq!(page["items"], json!([]), "a plan writes nothing");
    let (status, answer) = post_file(&app, MALLORY, &own, &[], &zip).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        (&answer["created"], &answer["media"]),
        (&json!(2), &json!(1))
    );
    let (status, page) = ask(
        &app,
        MALLORY,
        "GET",
        &format!("{PAGES}/by-path?path=home"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let text = page["data"]["body"].as_str().unwrap();
    assert!(text.contains("path=trip)"), "{text}");
    let file = text.split("![dot](").nth(1).unwrap().trim_end_matches(')');
    assert!(file.starts_with("/wiki-api/media/"), "{text}");
    assert_eq!(
        fetch(&app, MALLORY, file).await,
        (StatusCode::OK, PNG.to_vec())
    );
    assert_eq!(fetch(&app, ALICE, file).await.0, StatusCode::NOT_FOUND);
}

#[test]
fn what_is_a_save() {
    let is = |method: Method, path: &str| saves(&method, path);
    let pages = "/admin/api/collections/pages/entries";
    let there = "/admin/api/spaces/S/collections/pages/entries";
    assert_eq!(is(Method::POST, pages).as_deref(), Some(pages));
    assert_eq!(
        is(Method::PATCH, &format!("{pages}/a")).as_deref(),
        Some(pages)
    );
    assert_eq!(
        is(Method::POST, &format!("{there}/a/live")).as_deref(),
        Some(there)
    );
    let trash = "/admin/api/collections/pages/trash";
    assert_eq!(
        is(Method::POST, &format!("{trash}/a/restore")).as_deref(),
        Some(pages)
    );
    for (method, path) in [
        (Method::GET, trash.to_owned()),
        (Method::DELETE, format!("{trash}/a")),
        (Method::GET, pages.to_owned()),
        (Method::DELETE, format!("{pages}/a")),
        (Method::DELETE, format!("{pages}/a/live")),
        (Method::POST, format!("{pages}/a/share")),
        (Method::POST, format!("{pages}/a/publish")),
        (Method::POST, "/admin/api/media".to_owned()),
    ] {
        assert_eq!(is(method, &path), None, "{path}");
    }
}

const BOB: &str = "auth0|bob";
const SPACES: &str = "/wiki-api/admin/api/spaces";

/// Alice's space, with Bob in it as `role`: its id.
async fn shared_space(state: &AppState, app: &Router, role: &str) -> String {
    for (user, email) in [
        (ALICE, "alice@idp.example"),
        (BOB, "Bob@IdP.example"),
        (MALLORY, "mallory@idp.example"),
    ] {
        crate::db::set_signed_in(&state.db, user, Some(user), Some(email))
            .await
            .unwrap();
    }
    let (status, space) = ask(
        app,
        ALICE,
        "POST",
        SPACES,
        Some(json!({ "name": "Family" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{space}");
    let id = space["id"].as_str().unwrap().to_owned();
    let bob = json!({ "email": " bob@idp.example ", "role": role });
    let (status, answer) = ask(
        app,
        ALICE,
        "POST",
        &format!("{SPACES}/{id}/members"),
        Some(bob),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    id
}

/// People share a space: who is in it, as what, and nobody else, not even by its id.
#[tokio::test]
async fn a_space_is_its_members_alone() {
    let state = app_state().await;
    let app = app_as(&state);
    let space = shared_space(&state, &app, "viewer").await;
    let entries = format!("{ENTRIES}?space={space}");
    let page = json!({ "data": { "title": "FAMILYSECRET", "body": "FAMILYSECRET text" } });
    let (status, page) = ask(&app, ALICE, "POST", &entries, Some(page)).await;
    assert_eq!(status, StatusCode::CREATED, "{page}");
    assert_eq!(page["status"], "published");
    let id = page["id"].as_str().unwrap();
    let rev = page["rev"].as_i64();
    let (status, file) = upload_to(&app, ALICE, &format!("?space={space}"), &[], PNG).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    let url = file["url"].as_str().unwrap().to_owned();
    let body = json!({ "data": { "body": format!("![dot]({url})") } });
    let uri = format!("{ENTRIES}/{id}?space={space}");
    let (status, page) = ask_at(&app, ALICE, "PATCH", &uri, Some(body.clone()), rev).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let rev = page["rev"].as_i64();

    // a viewer reads, and changes nothing
    let (status, tree) = ask(
        &app,
        BOB,
        "GET",
        &format!("/wiki-api/admin/api/collections/pages/tree?space={space}"),
        None,
    )
    .await;
    assert_eq!(
        (status, &tree["items"][0]["title"]),
        (StatusCode::OK, &json!("FAMILYSECRET"))
    );
    assert_eq!(fetch(&app, BOB, &url).await.0, StatusCode::OK);
    let writes = [
        (
            "POST",
            entries.clone(),
            Some(json!({ "data": { "title": "x" } })),
        ),
        ("PATCH", uri.clone(), Some(body.clone())),
        ("DELETE", format!("{uri}&force=true"), None),
        (
            "POST",
            format!("{ENTRIES}/{id}/move?space={space}"),
            Some(json!({ "parent_id": null, "after": null })),
        ),
        (
            "POST",
            format!("{ENTRIES}/{id}/live?space={space}"),
            Some(json!({})),
        ),
        ("DELETE", format!("{ENTRIES}/{id}/live?space={space}"), None),
        (
            "POST",
            format!("{ENTRIES}/{id}/revisions/1/restore?space={space}"),
            None,
        ),
        ("POST", format!("{ENTRIES}/{id}/share?space={space}"), None),
        (
            "POST",
            format!("{ENTRIES}/{id}/publish?space={space}"),
            None,
        ),
        (
            "PATCH",
            format!("{SPACES}/{space}"),
            Some(json!({ "name": "Mine" })),
        ),
        ("DELETE", format!("{SPACES}/{space}?force=true"), None),
        (
            "POST",
            format!("{SPACES}/{space}/members"),
            Some(json!({ "email": "mallory@idp.example", "role": "viewer" })),
        ),
        (
            "PATCH",
            format!("{SPACES}/{space}/members/{BOB}"),
            Some(json!({ "role": "owner" })),
        ),
        ("DELETE", format!("{SPACES}/{space}/members/{ALICE}"), None),
    ];
    let encoded = |uri: &str| uri.replace('|', "%7C");
    for (method, uri, body) in &writes {
        let (status, answer) = ask_at(&app, BOB, method, &encoded(uri), body.clone(), rev).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {answer}");
    }
    let (status, _) = upload_to(&app, BOB, &format!("?space={space}"), &[], PNG).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // for anybody else there is no such space
    let reads = [
        entries.clone(),
        uri.clone(),
        format!("/wiki-api/admin/api/collections/pages/tree?space={space}"),
        format!("/wiki-api/admin/api/spaces/{space}/collections/pages/entries/{id}"),
        format!("/wiki-api/admin/api/search?q=familysecret&space={space}"),
        format!("/wiki-api/admin/api/media?space={space}"),
        format!("/wiki-api/admin/api/events?space={space}"),
        format!("{ENTRIES}/{id}"),
        format!("{SPACES}/{space}"),
        format!("{SPACES}/{space}/members"),
        url.clone(),
    ]
    .map(|uri| ("GET", uri, None));
    for (method, uri, body) in reads.iter().chain(&writes) {
        let (status, answer) =
            ask_at(&app, MALLORY, method, &encoded(uri), body.clone(), rev).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {answer}");
    }
    let (_, spaces) = ask(&app, MALLORY, "GET", SPACES, None).await;
    assert!(!spaces.to_string().contains("Family"), "{spaces}");
    // nor for Bob once Alice has taken him out
    let bob = encoded(&format!("{SPACES}/{space}/members/{BOB}"));
    let (status, _) = ask(&app, ALICE, "DELETE", &bob, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for (method, uri, body) in &reads {
        let (status, _) = ask_at(&app, BOB, method, uri, body.clone(), rev).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }
}

/// People are found by the address their identity provider has verified: not by a mail identity they typed in, not by
/// one that two people have.
#[tokio::test]
async fn people_are_found_by_their_verified_address_only() {
    let state = app_state().await;
    let app = app_as(&state);
    let space = shared_space(&state, &app, "editor").await;
    // (no mail account is needed for the row to be there)
    let mut db = state.db.acquire().await.unwrap();
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO email_identities (identity_id, account_id, user_id, name, email, is_default, sort_order)
         VALUES ('i', 'm', ?, 'Boss', 'boss@idp.example', 1, 0)",
    )
    .bind(MALLORY)
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *db)
        .await
        .unwrap();
    drop(db);
    let add = async |email: &str| {
        let body = json!({ "email": email, "role": "viewer" });
        ask(
            &app,
            ALICE,
            "POST",
            &format!("{SPACES}/{space}/members"),
            Some(body),
        )
        .await
    };
    let (status, answer) = add("boss@idp.example").await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::NOT_FOUND, &json!("person_not_found"))
    );
    // Mallory's address is no longer verified at the next sign-in
    crate::db::set_signed_in(&state.db, MALLORY, None, None)
        .await
        .unwrap();
    assert_eq!(add("mallory@idp.example").await.0, StatusCode::NOT_FOUND);
    crate::db::set_signed_in(&state.db, MALLORY, None, Some("eve@idp.example"))
        .await
        .unwrap();
    crate::db::set_signed_in(&state.db, "auth0|eve", None, Some("eve@idp.example"))
        .await
        .unwrap();
    assert_eq!(add("eve@idp.example").await.0, StatusCode::NOT_FOUND);
    crate::db::delete_user(&state.db, "auth0|eve")
        .await
        .unwrap();
    assert_eq!(add("EVE@idp.example").await.0, StatusCode::CREATED);
}

/// The only owner of a space others are in cannot delete their account; nothing is deleted by the attempt.
#[tokio::test]
async fn the_only_owner_hands_a_space_over_first() {
    let state = app_state().await;
    let app = app_as(&state);
    let space = shared_space(&state, &app, "editor").await;
    new_page(&app, ALICE, "Diary", "").await;
    let delete = case("DELETE", "/api/account", Payload::None);
    let (status, answer) = api_call(&app, ALICE, &delete).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(answer.contains("owns_spaces"), "{answer}");
    let tree = "/wiki-api/admin/api/collections/pages/tree";
    let (_, pages) = ask(&app, ALICE, "GET", tree, None).await;
    assert_eq!(pages["items"].as_array().unwrap().len(), 1);
    let bob = format!("{SPACES}/{space}/members/{}", BOB.replace('|', "%7C"));
    let (status, _) = ask(&app, ALICE, "PATCH", &bob, Some(json!({ "role": "owner" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(api_call(&app, ALICE, &delete).await.0, StatusCode::OK);
    let (status, _) = ask(&app, BOB, "GET", &format!("{SPACES}/{space}"), None).await;
    assert_eq!(status, StatusCode::OK);
}

/// A visitor has the diagrams of public pages drawn, and no text of their own.
#[tokio::test]
async fn diagrams_of_public_pages() {
    let state = app_state().await;
    let app = app_as(&state);
    let text = "```d2\na -> b\n```\n\n- ```D2\n  c -> d\n  ```\n\n```\ne -> f\n```";
    let page = new_page(&app, ALICE, "Diagrams", text).await;
    let id = page["id"].as_str().unwrap();
    let has = |id: &str, text: &str| {
        let (cms, id, text) = (state.wiki.clone(), id.to_owned(), text.to_owned());
        async move { public_page_has_code(&cms, &id, "d2", &text).await }
    };
    assert!(!has(id, "a -> b").await);
    let share = format!("{ENTRIES}/{id}/share");
    assert_eq!(
        ask(&app, ALICE, "POST", &share, None).await.0,
        StatusCode::OK
    );
    assert!(has(id, "a -> b").await);
    assert!(has(id, "c -> d").await);
    for (page, text) in [
        (id, "a -> c"),
        (id, "e -> f"),
        (id, ""),
        ("", "a -> b"),
        ("../../admin/api/me", "a -> b"),
        ("nothere", "a -> b"),
    ] {
        assert!(!has(page, text).await, "{page} {text}");
    }
}

/// A page made public is read by anyone, with the files it uses, and nothing around it is.
#[tokio::test]
async fn a_public_page_is_open_and_nothing_else() {
    let state = app_state().await;
    let store = crate::session_store::SqliteStore::new(state.db.clone());
    store.migrate().await.unwrap();
    let static_dir = state.data_dir.to_str().unwrap().to_owned();
    let served = crate::app(state.clone(), store, &static_dir).unwrap();
    let app = app_as(&state);
    let (_, used) = upload(&app, ALICE, &[], PNG).await;
    let mut other = PNG.to_vec();
    other.push(0);
    let (_, unused) = upload(&app, ALICE, &[], &other).await;
    let image = used["url"].as_str().unwrap();
    let hidden = new_page(&app, ALICE, "HIDDENPAGE", "").await;
    let hidden = hidden["id"].as_str().unwrap();
    let text = format!("![dot]({image}) and [more](entry:{hidden})");
    let page = new_page(&app, ALICE, "Open", &text).await;
    let id = page["id"].as_str().unwrap();
    let visit = async |uri: &str| {
        let (status, body) = send(&served, Request::get(uri).body(Body::empty()).unwrap()).await;
        (status, String::from_utf8_lossy(&body).into_owned())
    };
    let public = format!("/wiki-api/api/v1/pages/{id}?md=tree");
    assert_eq!(visit(&public).await.0, StatusCode::NOT_FOUND);
    assert_eq!(visit(image).await.0, StatusCode::NOT_FOUND);

    let (status, shared) = ask(&app, ALICE, "POST", &format!("{ENTRIES}/{id}/share"), None).await;
    assert_eq!((status, &shared["public"]), (StatusCode::OK, &json!(true)));
    let (status, body) = visit(&public).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("Open") && !body.contains("HIDDENPAGE") && !body.contains(ALICE),
        "{body}"
    );
    assert_eq!(visit(image).await.0, StatusCode::OK);
    for uri in [
        format!("/wiki-api/api/v1/pages/{hidden}"),
        unused["url"].as_str().unwrap().to_owned(),
    ] {
        assert_eq!(visit(&uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
    // a save is public at once
    let edit = json!({ "data": { "body": "NEWTEXT" } });
    let uri = format!("{ENTRIES}/{id}");
    let (status, _) = ask_at(
        &app,
        ALICE,
        "PATCH",
        &uri,
        Some(edit),
        shared["rev"].as_i64(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(visit(&public).await.1.contains("NEWTEXT"));
    assert_eq!(visit(image).await.0, StatusCode::NOT_FOUND);

    // its lasting address leads to the page that shows it
    let answer = served
        .clone()
        .oneshot(
            Request::get(format!("/s/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(answer.headers()["location"], format!("/s/?id={id}"));
    assert_eq!(
        visit("/s/%2F%2Fevil.example").await.0,
        StatusCode::NOT_FOUND
    );

    let (status, _) = ask(
        &app,
        ALICE,
        "POST",
        &format!("{ENTRIES}/{id}/unshare"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(visit(&public).await.0, StatusCode::NOT_FOUND);
}

/// A public page's answer holds what the page shows: not where its links into the owner's own data lead, nor the ids of
/// other pages.
#[tokio::test]
async fn a_public_page_tells_only_what_it_shows() {
    let state = app_state().await;
    let app = app_as(&state);
    let hidden = new_page(&app, ALICE, "Hidden", "").await;
    let hidden = hidden["id"].as_str().unwrap();
    let text = format!(
        "[the mail](/mail/?mid=SECRET@corp.example) **[Bob](/de/contacts/?uid=SECRET)** [diary](/wiki/?path=SECRET) \
         [more](entry:{hidden}) [site](https://example.org/)"
    );
    let page = new_page(&app, ALICE, "Open", &text).await;
    let id = page["id"].as_str().unwrap();
    ask(&app, ALICE, "POST", &format!("{ENTRIES}/{id}/share"), None).await;
    for query in ["", "?md=tree", "?links=raw", "?md=tree&links=raw"] {
        let uri = format!("/wiki-api/api/v1/pages/{id}{query}");
        let response = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "private, no-cache");
        assert!(response.headers().contains_key("etag"));
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            !body.contains("SECRET") && !body.contains(hidden),
            "{query}: {body}"
        );
        let page: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(page["data"], json!({ "title": "Open" }));
        assert!(body.contains("the mail") && body.contains("https://example.org/"));
    }
}

/// A visitor cannot have an image made in sizes of their choice, nor fill the memory with files they do not read.
#[tokio::test]
async fn visitors_cannot_wear_the_server_out_with_files() {
    let state = app_state().await;
    let app = app_as(&state);
    let mut file = PNG.to_vec();
    file.resize(3 << 20, 0);
    let (_, file) = upload(&app, ALICE, &[], &file).await;
    let url = file["url"].as_str().unwrap();
    let page = new_page(&app, ALICE, "Open", &format!("![x]({url})")).await;
    let id = page["id"].as_str().unwrap();
    ask(&app, ALICE, "POST", &format!("{ENTRIES}/{id}/share"), None).await;

    let sized = format!("/wiki-api/img?url={url}&w=960");
    assert_ne!(
        ask(&app, "", "GET", &sized, None).await.1["error"],
        "only_widths"
    );
    for more in ["&h=333&fit=cover", "&%68=333", "&quality=high", "&q=1"] {
        let (status, answer) = ask(&app, "", "GET", &format!("{sized}{more}"), None).await;
        assert_eq!(
            (status, &answer["error"]),
            (StatusCode::BAD_REQUEST, &json!("only_widths")),
            "{more}"
        );
    }

    let get = async || {
        let request = Request::get(url).body(Body::empty()).unwrap();
        app.clone().oneshot(request).await.unwrap()
    };
    let mut unread = Vec::new();
    for _ in 0..visitors::DOWNLOADS_AT_ONCE {
        unread.push(get().await);
    }
    assert_eq!(unread[0].headers()["content-length"], (3 << 20).to_string());
    let soon = std::time::Duration::from_millis(300);
    assert!(tokio::time::timeout(soon, get()).await.is_err());
    // one of them read to its end, or gone, makes room
    let body = axum::body::to_bytes(unread.pop().unwrap().into_body(), 4 << 20);
    assert_eq!(body.await.unwrap().len(), 3 << 20);
    drop(get().await);
    assert_eq!(get().await.status(), StatusCode::OK);
}

/// A file of any kind goes into a wiki as it is: a download, for a public page's visitors too, which can go on where it broke off.
#[tokio::test]
async fn a_file_of_any_kind_is_a_download() {
    let state = app_state().await;
    let app = app_as(&state);
    let html = b"<script>alert(1)</script>".repeat(1 << 20);
    assert!(html.len() > (MAX_SHOWN_MB << 20) as usize);
    let (status, _) = upload(&app, ALICE, &[], &html[..100]).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, file) = upload_to(&app, ALICE, "?opaque=true", &[], &html).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    let url = file["url"].as_str().unwrap();
    assert_eq!(
        ask(&app, "", "GET", url, None).await.0,
        StatusCode::NOT_FOUND
    );
    let page = new_page(&app, ALICE, "Open", &format!("[x]({url})")).await;
    let id = page["id"].as_str().unwrap();
    ask(&app, ALICE, "POST", &format!("{ENTRIES}/{id}/share"), None).await;
    for (range, status, length) in [
        (None, StatusCode::OK, html.len()),
        (Some("bytes=100-199"), StatusCode::PARTIAL_CONTENT, 100),
    ] {
        let mut request = Request::get(url).header("accept-encoding", "gzip, br");
        if let Some(range) = range {
            request = request.header("range", range);
        }
        let response = app.clone().oneshot(request.body(Body::empty()).unwrap());
        let response = response.await.unwrap();
        assert_eq!(response.status(), status);
        let headers = response.headers();
        assert_eq!(headers["content-type"], "application/octet-stream");
        assert_eq!(headers["content-length"], length.to_string());
        assert!(!headers.contains_key("content-encoding"));
        let disposition = headers["content-disposition"].to_str().unwrap();
        assert!(disposition.starts_with("attachment"), "{disposition}");
        let body = axum::body::to_bytes(response.into_body(), 64 << 20).await;
        assert_eq!(body.unwrap().len(), length);
    }
}

/// The next bytes of a file that comes in parts, encrypted (if so) with the wiki's key of this number.
async fn send_part(app: &Router, user: &str, uri: &str, at: usize, key: &str) -> StatusCode {
    let request = Request::patch(uri)
        .header("x-test-user", user)
        .header("x-cms-request", "1")
        .header("x-wiki-key", key)
        .header("upload-offset", at)
        .body(Body::from("part"))
        .unwrap();
    send(app, request).await.0
}

/// A file that comes in parts is its uploader's alone without a space, too, and takes the wiki's newest key in an encrypted one.
#[tokio::test]
async fn a_file_can_come_in_parts() {
    let state = app_state().await;
    let app = app_as(&state);
    let uploads = "/wiki-api/admin/api/media/uploads";
    let start = json!({ "filename": "a.bin", "size": 8 });
    let (status, begun) = ask(&app, ALICE, "POST", uploads, Some(start.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{begun}");
    let one = format!("{uploads}/{}", begun["id"].as_str().unwrap());
    let finish = format!("{one}/finish");
    for user in [MALLORY, ALICE] {
        let hers = user == ALICE;
        for at in [0, 4] {
            let status = send_part(&app, user, &one, at, "").await;
            assert_eq!(status == StatusCode::OK, hers, "{status}");
        }
        let (status, file) = ask(&app, user, "POST", &finish, None).await;
        assert_eq!(status == StatusCode::CREATED, hers, "{file}");
        if hers {
            let url = file["url"].as_str().unwrap();
            let read = fetch(&app, ALICE, url).await;
            assert_eq!(read, (StatusCode::OK, b"partpart".to_vec()));
            assert_eq!(fetch(&app, MALLORY, url).await.0, StatusCode::NOT_FOUND);
        }
    }

    let new = Payload::Json(json!({ "name": "Diary" }));
    let new = case("POST", "/api/wiki/encrypted".to_owned(), new);
    let (_, made) = api_call(&app, ALICE, &new).await;
    let made: Value = serde_json::from_str(&made).unwrap();
    let space = made["space"].as_str().unwrap();
    let query = format!("?space={space}");
    let begin = format!("{uploads}{query}");
    let (status, begun) = ask(&app, ALICE, "POST", &begin, Some(start.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{begun}");
    let one = format!("{uploads}/{}", begun["id"].as_str().unwrap());
    let (bare, finish) = (one.clone(), format!("{one}/finish{query}"));
    let one = format!("{one}{query}");
    // (not as one for her own wiki, where no key is asked for)
    let status = send_part(&app, ALICE, &bare, 0, "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        send_part(&app, ALICE, &one, 0, "").await,
        StatusCode::CONFLICT
    );
    assert_eq!(send_part(&app, ALICE, &one, 0, "1").await, StatusCode::OK);
    assert_eq!(send_part(&app, ALICE, &one, 4, "1").await, StatusCode::OK);
    // a new key meanwhile: neither goes on, nor ends, nor begins with the one before
    sqlx::query("UPDATE encrypted_wikis SET generation = 2")
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(
        send_part(&app, ALICE, &one, 8, "1").await,
        StatusCode::CONFLICT
    );
    for (uri, body) in [(&finish, None), (&begin, Some(start))] {
        let (status, answer) = ask(&app, ALICE, "POST", uri, body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(answer["code"], "wiki_key_changed");
    }
}

/// `WIKI_MAX_FILE_MB` holds for every kind of file, in one request or in parts (an encrypted one is a little larger: 1 MB more).
#[tokio::test]
async fn the_largest_file_is_a_setting() {
    let mut state = app_state().await;
    let dir = state.data_dir.join("small");
    std::fs::create_dir_all(&dir).unwrap();
    let db = state.db.clone();
    let wiki = open(&dir, "wiki", &SearchMode::Default, 1, db).await;
    state.wiki = wiki.unwrap();
    let app = app_as(&state);
    let mut large = PNG.to_vec();
    large.resize((1 << 20) + 1, 0);
    let (status, _) = upload(&app, ALICE, &[], &large).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    for (size, expected) in [
        (2 << 20, StatusCode::CREATED),
        ((2 << 20) + 1, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let start = Some(json!({ "filename": "a", "size": size }));
        let uploads = "/wiki-api/admin/api/media/uploads";
        assert_eq!(ask(&app, ALICE, "POST", uploads, start).await.0, expected);
    }
}

/// A wiki of hazel-cms 0.1.0 (the demo's, made by Caley's first wiki version) opens with every page, its history and links.
#[tokio::test]
async fn a_wiki_of_the_first_version_opens() {
    use std::io::Read;
    const OWNER: &str = "demo@demo.example";
    let old = include_bytes!("testdata/wiki-0.1.0.db.gz");
    let mut db = Vec::new();
    flate2::read::GzDecoder::new(&old[..])
        .read_to_end(&mut db)
        .unwrap();
    let mut state = app_state().await;
    let dir = state.data_dir.join("old");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("wiki.db"), db).unwrap();
    state.wiki = open(
        &dir,
        "wiki",
        &SearchMode::Default,
        MAX_FILE_MB,
        state.db.clone(),
    )
    .await
    .unwrap();
    let app = app_as(&state);
    let pages = "/wiki-api/admin/api/collections/pages";
    let (_, tree) = ask(&app, OWNER, "GET", &format!("{pages}/tree"), None).await;
    let items = tree["items"].as_array().unwrap();
    assert_eq!(items.len(), 8, "{tree}");
    for page in items {
        assert_eq!(
            (&page["published"], &page["changed"], &page["public"]),
            (&json!(true), &json!(false), &json!(false)),
            "{page}"
        );
        let path = page["path"].as_str().unwrap();
        let (status, _) = ask(
            &app,
            OWNER,
            "GET",
            &format!("{pages}/by-path?path={path}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let id = page["id"].as_str().unwrap();
        let (_, history) = ask(
            &app,
            OWNER,
            "GET",
            &format!("{ENTRIES}/{id}/revisions"),
            None,
        )
        .await;
        assert!(!history["items"].as_array().unwrap().is_empty());
    }
    let (_, tree) = ask(&app, MALLORY, "GET", &format!("{pages}/tree"), None).await;
    assert_eq!(tree["items"], json!([]));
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
    assert_eq!(first["items"].as_array().unwrap().len(), 12, "{first}");
    seed_demo(&state.wiki, ALICE).await.unwrap();
    let (_, second) = ask(&app, ALICE, "GET", uri, None).await;
    assert_eq!(first, second);
    let packing = "/wiki-api/admin/api/collections/pages/by-path?path=travel/packing-list&md=tree";
    let (_, page) = ask(&app, ALICE, "GET", packing, None).await;
    assert!(
        page.to_string().contains("/wiki/?space=home&path=travel"),
        "{page}"
    );
    assert!(!page.to_string().contains("{travel}"));
    // and one wiki shared with somebody
    for _ in 0..2 {
        seed_demo_space(&state.wiki, ALICE, BOB).await.unwrap();
    }
    let (_, spaces) = ask(&app, BOB, "GET", SPACES, None).await;
    assert_eq!(spaces["items"].as_array().unwrap().len(), 2, "{spaces}");
    assert_eq!(spaces["items"][1]["role"], "editor");
    let uri = format!("{uri}?space={}", spaces["items"][1]["id"].as_str().unwrap());
    let (_, pages) = ask(&app, BOB, "GET", &uri, None).await;
    assert_eq!(pages["items"].as_array().unwrap().len(), 2, "{pages}");
}

/// A deleted page is erased after 30 days, and an uploaded file a day after the last page that used it is, or when it never got into one.
#[tokio::test]
async fn unused_files_are_deleted_after_a_day() {
    let state = app_state().await;
    let app = app_as(&state);
    let mut files = Vec::new();
    for n in 0..3 {
        let bytes = [PNG, &[n]].concat();
        let (status, file) = upload(&app, ALICE, &[], &bytes).await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        files.push(file["url"].as_str().unwrap().to_owned());
    }
    new_page(&app, ALICE, "Stays", &format!("![]({})", files[0])).await;
    let goes = format!("![]({}) ![]({})", files[0], files[1]);
    let goes = new_page(&app, ALICE, "Goes", &goes).await;
    let page = format!("{ENTRIES}/{}", goes["id"].as_str().unwrap());
    let (status, _) = ask(&app, ALICE, "DELETE", &page, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let trash = "/wiki-api/admin/api/collections/pages/trash";
    let (_, deleted) = ask(&app, ALICE, "GET", trash, None).await;
    let deleted = &deleted["items"][0];
    let time =
        |key: &str| chrono::DateTime::parse_from_rfc3339(deleted[key].as_str().unwrap()).unwrap();
    assert_eq!(
        time("purge_at") - time("deleted_at"),
        chrono::Duration::days(30)
    );
    let erased = format!("{trash}/{}", deleted["id"].as_str().unwrap());
    let (status, _) = ask(&app, ALICE, "DELETE", &erased, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    assert_eq!(state.wiki.delete_unused_media().await, 0);
    assert_eq!(state.wiki.delete_unused_media().await, 0, "not at once");
    let wiki = state.data_dir.join("wiki.db");
    let wiki = SqlitePool::connect(wiki.to_str().unwrap()).await.unwrap();
    let yesterday = "UPDATE hazel_media SET unused_since = \
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-25 hours') WHERE unused_since IS NOT NULL";
    sqlx::query(yesterday).execute(&wiki).await.unwrap();
    assert_eq!(state.wiki.delete_unused_media().await, 2);
    for (file, status) in
        files
            .iter()
            .zip([StatusCode::OK, StatusCode::NOT_FOUND, StatusCode::NOT_FOUND])
    {
        let request = Request::get(file).header("x-test-user", ALICE);
        assert_eq!(
            send(&app, request.body(Body::empty()).unwrap()).await.0,
            status
        );
    }
}

/// In an encrypted wiki too, though the server cannot read its texts: a page names its files in `files`.
#[tokio::test]
async fn unused_files_of_encrypted_wikis_are_deleted_after_a_day() {
    let state = app_state().await;
    let app = app_as(&state);
    let new = Payload::Json(json!({ "name": "Diary" }));
    let new = case("POST", "/api/wiki/encrypted".to_owned(), new);
    let (_, made) = api_call(&app, ALICE, &new).await;
    let made: Value = serde_json::from_str(&made).unwrap();
    let space = made["space"].as_str().unwrap();

    // in the page; in an earlier version only; in a page in the trash; in none; and the same for files in parts
    let uploads = "/wiki-api/admin/api/media/uploads";
    let mut files = Vec::new();
    for n in 0..8u8 {
        let file = if n % 2 == 0 {
            let query = format!("?opaque=true&space={space}");
            upload_to(&app, ALICE, &query, &[], &[n; 8]).await.1
        } else {
            let start = Some(json!({ "filename": "a.sealed", "size": 8 }));
            let begin = format!("{uploads}?space={space}");
            let begun = ask(&app, ALICE, "POST", &begin, start).await.1;
            let one = format!("{uploads}/{}", begun["id"].as_str().unwrap());
            for at in [0, 4] {
                let part = send_part(&app, ALICE, &format!("{one}?space={space}"), at, "1").await;
                assert_eq!(part, StatusCode::OK);
            }
            let finish = format!("{one}/finish?space={space}");
            ask(&app, ALICE, "POST", &finish, None).await.1
        };
        files.push((
            file["id"].as_str().unwrap().to_owned(),
            file["url"].as_str().unwrap().to_owned(),
        ));
    }
    let ids = |at: [usize; 2]| json!([files[at[0]].0, files[at[1]].0]);
    let sealed = ENTRIES.replace("/pages/", "/sealed/");
    let boxed = |fill: &str| format!("1.{}", fill.repeat(40));
    let page = |slug: &str, files: Value| {
        let (head, body, slug) = (boxed("a"), boxed("b"), slug.repeat(32));
        Some(json!({ "data": { "head": head, "slug": slug, "body": body, "files": files } }))
    };
    let there = format!("{sealed}?space={space}");
    let (status, kept) = ask(&app, ALICE, "POST", &there, page("a", ids([2, 3]))).await;
    assert_eq!(status, StatusCode::CREATED, "{kept}");
    let kept = format!("{sealed}/{}?space={space}", kept["id"].as_str().unwrap());
    let change = Some(json!({ "data": { "body": boxed("c"), "files": ids([0, 1]) } }));
    let (status, answer) = ask_at(&app, ALICE, "PATCH", &kept, change, Some(1)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (_, gone) = ask(&app, ALICE, "POST", &there, page("b", ids([4, 5]))).await;
    let gone = format!("{sealed}/{}?space={space}", gone["id"].as_str().unwrap());
    let (status, _) = ask(&app, ALICE, "DELETE", &gone, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    assert_eq!(state.wiki.delete_unused_media().await, 0, "not at once");
    let wiki = state.data_dir.join("wiki.db");
    let wiki = SqlitePool::connect(wiki.to_str().unwrap()).await.unwrap();
    let yesterday = "UPDATE hazel_media SET unused_since = \
        strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-25 hours') WHERE unused_since IS NOT NULL";
    sqlx::query(yesterday).execute(&wiki).await.unwrap();
    // (something typed there is not saved: any of the files may be in it)
    let typed = "INSERT INTO encrypted_wiki_live (space, page, doc, seq, data) VALUES (?, 'p', 'd', 1, x'00')";
    sqlx::query(typed)
        .bind(space)
        .execute(&state.db)
        .await
        .unwrap();
    let keep = async || super::sealed::keep_files_of_unsaved(&state.wiki, &state.db).await;
    keep().await.unwrap();
    assert_eq!(state.wiki.delete_unused_media().await, 0);
    sqlx::query("DELETE FROM encrypted_wiki_live")
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query(yesterday).execute(&wiki).await.unwrap();
    keep().await.unwrap();
    assert_eq!(state.wiki.delete_unused_media().await, 2);
    for (n, (_, url)) in files.iter().enumerate() {
        let there = ask(&app, ALICE, "GET", url, None).await.0 == StatusCode::OK;
        assert_eq!(there, n < 6, "file {n}");
    }
}

/// The pages that link to a contact, a mail and the like, in every wiki the user is in and in no other.
#[tokio::test]
async fn pages_that_link_to_something() {
    let state = app_state().await;
    let app = app_as(&state);
    let link = "Talked to [Ann](/contacts/?uid=ann%401) today";
    new_page(&app, ALICE, "Call", link).await;
    let page = new_page(&app, ALICE, "Abroad", "none yet").await;
    new_page(&app, ALICE, "Ben", "[Ben](/contacts/?uid=ann%4012)").await;
    new_page(&app, ALICE, "Named only", "Ann, ann@1").await;
    let whole = "<https://caley.example/de/contacts/?uid=ann%401>";
    let (status, _) = ask_at(
        &app,
        ALICE,
        "PATCH",
        &format!("{ENTRIES}/{}", page["id"].as_str().unwrap()),
        Some(json!({ "data": { "body": whole } })),
        page["rev"].as_i64(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // more pages than are read at a time
    for i in 0..55 {
        new_page(&app, ALICE, &format!("Page {i}"), "").await;
    }

    // a wiki of Mallory's that Alice only reads
    let space = state
        .wiki
        .create_space("Team", MALLORY, None)
        .await
        .unwrap();
    state
        .wiki
        .add_space_member(&space.id, ALICE, None, SpaceRole::Viewer, MALLORY)
        .await
        .unwrap();
    let shared = json!({ "data": { "title": "Shared", "body": link } });
    let uri = format!("{ENTRIES}?space={}", space.id);
    let (status, _) = ask(&app, MALLORY, "POST", &uri, Some(shared)).await;
    assert_eq!(status, StatusCode::CREATED);
    new_page(&app, MALLORY, "Private", link).await;

    let of = async |user: &str| {
        let (status, pages) = ask(
            &app,
            user,
            "GET",
            "/api/linked-pages?kind=contact&id=ann%401",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{pages}");
        let mut pages: Vec<_> = pages
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let text = |key: &str| p[key].as_str().unwrap().to_owned();
                assert!(!text("changed").is_empty() && !text("path").is_empty());
                (text("wiki"), text("title"))
            })
            .collect();
        pages.sort();
        pages
    };
    let titles = |list: &[(&str, &str)]| {
        list.iter()
            .map(|(w, t)| (w.to_string(), t.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of(ALICE).await,
        titles(&[("", "Abroad"), ("", "Call"), ("Team", "Shared")])
    );
    assert_eq!(
        of(MALLORY).await,
        titles(&[("", "Private"), ("Team", "Shared")])
    );

    // what changes after they were read: a page saved in the shared wiki, one deleted, a member taken out
    let (status, _) = ask(
        &app,
        MALLORY,
        "POST",
        &uri,
        Some(json!({ "data": { "title": "Later", "body": link } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = ask_at(
        &app,
        ALICE,
        "DELETE",
        &format!("{ENTRIES}/{}", page["id"].as_str().unwrap()),
        None,
        Some(page["rev"].as_i64().unwrap() + 1),
    )
    .await;
    assert!(status.is_success(), "{status}");
    assert_eq!(
        of(ALICE).await,
        titles(&[("", "Call"), ("Team", "Later"), ("Team", "Shared")])
    );
    state
        .wiki
        .remove_space_member(&space.id, ALICE, MALLORY)
        .await
        .unwrap();
    assert_eq!(of(ALICE).await, titles(&[("", "Call")]));
    // several at once: a page that names two of them is there once
    let both = "[Ann](/contacts/?uid=ann%401), [Ben](/contacts/?uid=ann%4012)";
    new_page(&app, ALICE, "Both", both).await;
    let uri = "/api/linked-pages?kind=contact&id=ann%401&id=ann%4012";
    let (_, pages) = ask(&app, ALICE, "GET", uri, None).await;
    assert_eq!(pages.as_array().unwrap().len(), 3, "{pages}");
    let none = "/api/linked-pages?kind=contact";
    assert_eq!(ask(&app, ALICE, "GET", none, None).await.1, json!([]));
    let many = format!("{none}{}", "&id=a".repeat(201));
    let (status, _) = ask(&app, ALICE, "GET", &many, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // the id is one of its kind
    let other = "/api/linked-pages?kind=mail&id=ann%401";
    assert_eq!(ask(&app, ALICE, "GET", other, None).await.1, json!([]));
}

/// A page's status is a field of its own: set and taken away without touching the text, listed for the board, kept by
/// a save of the text, exported and imported, and none of a visitor's business.
#[tokio::test]
async fn a_page_has_a_status() {
    let state = app_state().await;
    let app = app_as(&state);
    let plain = new_page(&app, ALICE, "Plain", "x").await;
    let link = "[Ann](/contacts/?uid=ann%401)";
    let page = new_page(&app, ALICE, "Job", link).await;
    let id = page["id"].as_str().unwrap();
    let uri = format!("{ENTRIES}/{id}");
    let set = async |data: Value| {
        let (_, now) = ask(&app, ALICE, "GET", &uri, None).await;
        let body = Some(json!({ "data": data }));
        ask_at(&app, ALICE, "PATCH", &uri, body, now["rev"].as_i64()).await
    };
    let (status, saved) = set(json!({ "stage": "waiting" })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["data"]["stage"], "waiting");
    assert_eq!(saved["data"]["body"], link);
    let (status, _) = set(json!({ "stage": "in review" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, saved) = set(json!({ "title": "Job!", "body": format!("{link}, called") })).await;
    assert_eq!(saved["data"]["stage"], "waiting");

    // the board: those with a status come first
    let list = format!("{ENTRIES}?sort=-stage&limit=100&fields=title,stage");
    let (status, listed) = ask(&app, ALICE, "GET", &list, None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
    assert_eq!(listed["items"][0]["id"], page["id"]);
    assert_eq!(listed["items"][1]["id"], plain["id"]);
    assert!(listed["items"][1]["data"]["stage"].is_null());

    let linked = "/api/linked-pages?kind=contact&id=ann%401";
    let (_, pages) = ask(&app, ALICE, "GET", linked, None).await;
    assert_eq!(pages[0]["stage"], "waiting");

    let (status, _) = ask(&app, ALICE, "POST", &format!("{uri}/share"), None).await;
    assert!(status.is_success());
    let public = Request::get(format!("/wiki-api/api/v1/pages/{id}"));
    let (status, shown) = send(&app, public.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8(shown).unwrap().contains("waiting"));

    let (status, saved) = set(json!({ "stage": null })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(saved["data"]["stage"].is_null());
    let (_, pages) = ask(&app, ALICE, "GET", linked, None).await;
    assert_eq!(pages[0]["stage"], "");
}

/// An encrypted wiki takes encrypted pages alone, is in no list that leads to readable ones, and only its members get
/// a key.
#[tokio::test]
async fn an_encrypted_wiki() {
    let state = app_state().await;
    let app = app_as(&state);
    shared_space(&state, &app, "editor").await;
    let api = |user: &'static str, method: &str, path: &str, body: Value| {
        let payload = if body.is_null() {
            Payload::None
        } else {
            Payload::Json(body)
        };
        let (app, case) = (app.clone(), case(method, format!("/api{path}"), payload));
        async move {
            let (status, body) = api_call(&app, user, &case).await;
            (
                status,
                serde_json::from_str::<Value>(&body).unwrap_or(Value::Null),
            )
        }
    };
    let (status, made) = api(
        ALICE,
        "POST",
        "/wiki/encrypted",
        json!({ "name": " Diary " }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(
        (&made["name"], &made["role"]),
        (&json!("Diary"), &json!("owner"))
    );
    assert_eq!(made["key"], Value::Null);
    let space = made["space"].as_str().unwrap().to_owned();
    let (status, _) = api(ALICE, "POST", "/wiki/encrypted", json!({ "name": " " })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // the key: only by a member, only for an encrypted wiki, only an OpenPGP message
    let message = "-----BEGIN PGP MESSAGE-----\n\nabc\n-----END PGP MESSAGE-----";
    let key = |space: &str, key: &str| json!({ "keys": [{ "space": space, "key": key, "generation": 1 }] });
    let keys = "/wiki/encrypted/keys";
    let family = ask(&app, ALICE, "GET", SPACES, None).await.1["items"][1]["id"].clone();
    for (user, space, text, expected) in [
        (MALLORY, space.as_str(), message, StatusCode::NOT_FOUND),
        (
            ALICE,
            family.as_str().unwrap(),
            message,
            StatusCode::NOT_FOUND,
        ),
        (
            ALICE,
            space.as_str(),
            "the key itself",
            StatusCode::BAD_REQUEST,
        ),
        (ALICE, space.as_str(), message, StatusCode::OK),
    ] {
        assert_eq!(api(user, "PUT", keys, key(space, text)).await.0, expected);
    }
    let (_, own) = api(ALICE, "GET", "/wiki/encrypted", Value::Null).await;
    assert_eq!(own[0]["key"], message);
    assert_eq!(own.as_array().unwrap().len(), 1);
    for user in [BOB, MALLORY] {
        assert_eq!(
            api(user, "GET", "/wiki/encrypted", Value::Null).await.1,
            json!([])
        );
    }

    // no list of wikis that can be read names it
    let (_, spaces) = ask(&app, ALICE, "GET", SPACES, None).await;
    assert_eq!(spaces["items"].as_array().unwrap().len(), 2, "{spaces}");
    assert!(!spaces.to_string().contains(&space));
    let wikis = wikis_of(&state.wiki, &state.db, ALICE).await.unwrap();
    assert!(wikis.len() == 2 && wikis.iter().all(|w| w.space != space));

    // readable pages, files and people are refused, by the path or the query
    let readable = || Some(json!({ "data": { "title": "Secret", "body": "readable" } }));
    let by_path = format!("{SPACES}/{space}/collections/pages/entries");
    for uri in [
        format!("{ENTRIES}?space={space}"),
        format!("{ENTRIES}?sp%61ce={space}"),
        by_path,
        format!("{SPACES}/{space}/members"),
    ] {
        let (status, answer) = ask(&app, ALICE, "POST", &uri, readable()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {answer}");
        assert_eq!(answer["code"], "encrypted_wiki");
    }
    let (status, _) = upload_to(&app, ALICE, &format!("?space={space}"), &[], PNG).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // an encrypted page is kept and published; a readable one does not pass for it, nor does it go elsewhere
    let sealed = ENTRIES.replace("/pages/", "/sealed/");
    let there = format!("{sealed}?space={space}");
    let boxed = |fill: &str| format!("1.{}", fill.repeat(40));
    let slug = "0123456789abcdef0123456789abcdef";
    let page = |head: &str, slug: &str, body: &str| {
        Some(json!({ "data": { "head": head, "slug": slug, "body": body } }))
    };
    for (head, slug, body) in [
        (
            "A readable title that is long enough to pass for one",
            slug,
            boxed("b").as_str(),
        ),
        (boxed("a").as_str(), "my-title", boxed("b").as_str()),
        (
            boxed("a").as_str(),
            slug,
            "A readable text that is long enough to pass for one",
        ),
    ] {
        let (status, answer) = ask(&app, ALICE, "POST", &there, page(head, slug, body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    }
    let (status, _) = ask(
        &app,
        ALICE,
        "POST",
        &sealed,
        page(&boxed("a"), slug, &boxed("b")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, saved) = ask(
        &app,
        ALICE,
        "POST",
        &there,
        page(&boxed("a"), slug, &boxed("b")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert!(saved["published_at"].is_string() && saved["changed"] == false);
    let tree = format!("{}?space={space}", sealed.replace("entries", "tree"));
    let (_, tree) = ask(&app, ALICE, "GET", &tree, None).await;
    assert_eq!(tree["items"][0]["title"], boxed("a"));
    let (status, _) = ask(&app, MALLORY, "GET", &there, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // a file is stored as it comes, for the wiki's members and its pages alone
    let cipher = b"\x89PNG? whatever these bytes are";
    let query = format!("?opaque=true&space={space}");
    let (status, _) = upload_to(&app, MALLORY, &query, &[], cipher).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, file) = upload_to(&app, ALICE, &query, &[], cipher).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    assert_eq!(file["mime_type"], "application/octet-stream");
    let url = file["url"].as_str().unwrap();
    assert_eq!(ask(&app, ALICE, "GET", url, None).await.0, StatusCode::OK);
    let (status, _) = ask(&app, MALLORY, "GET", url, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for (files, expected) in [
        (json!([file["id"]]), StatusCode::CREATED),
        (json!(["no such file"]), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let slug = slug.replace(
            '0',
            if expected == StatusCode::CREATED {
                "a"
            } else {
                "b"
            },
        );
        let mut data = page(&boxed("a"), &slug, &boxed("b")).unwrap();
        data["data"]["files"] = files;
        let (status, answer) = ask(&app, ALICE, "POST", &there, Some(data)).await;
        assert_eq!(status, expected, "{answer}");
        // (what the browser goes by to leave a file out: src/lib/sealed-wiki.ts)
        if expected != StatusCode::CREATED {
            assert_eq!(answer["errors"][0]["path"], "/data/files/0", "{answer}");
        }
    }

    // deleted, its keys go too
    let uri = format!("{SPACES}/{space}?force=true");
    assert_eq!(
        ask(&app, MALLORY, "DELETE", &uri, None).await.0,
        StatusCode::NOT_FOUND
    );
    let left = async || -> i64 {
        let count = sqlx::query_scalar("SELECT count(*) FROM encrypted_wiki_keys");
        count.fetch_one(&state.db).await.unwrap()
    };
    // (naming it beside a wiki of one's own does nothing to it)
    let theirs = Some(json!({ "name": "Mine" }));
    let mine = ask(&app, MALLORY, "POST", SPACES, theirs).await.1["id"].clone();
    let beside = format!("{SPACES}/{}?space={space}", mine.as_str().unwrap());
    assert!(
        ask(&app, MALLORY, "DELETE", &beside, None)
            .await
            .0
            .is_success()
    );
    assert_eq!(left().await, 1);
    assert!(ask(&app, ALICE, "DELETE", &uri, None).await.0.is_success());
    assert_eq!(left().await, 0);
}

/// An encrypted wiki with several people: each gets its key from an owner, and one who is taken out leaves the others
/// with a new one, without which nothing more is written.
#[tokio::test]
async fn an_encrypted_wiki_is_shared() {
    let state = app_state().await;
    let app = app_as(&state);
    shared_space(&state, &app, "editor").await;
    let api = |user: &'static str, method: &str, path: &str, body: Value| {
        let payload = if body.is_null() {
            Payload::None
        } else {
            Payload::Json(body)
        };
        let path = format!("/api/wiki/encrypted{path}");
        let (app, case) = (app.clone(), case(method, path, payload));
        async move {
            let (status, body) = api_call(&app, user, &case).await;
            let body = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
            (status, body)
        }
    };
    let message = |text: &str| format!("-----BEGIN PGP MESSAGE-----\n{text}");
    for (user, fingerprint, in_vault) in
        [(ALICE, "aa", true), (BOB, "bb", true), (BOB, "b2", false)]
    {
        sqlx::query(
            "INSERT INTO pgp_public_keys (user_id, fingerprint, email, armored, is_own, trust, created_at)
             VALUES (?, ?, 'x', 'KEY ' || ?, 1, 'trusted', 0)",
        )
        .bind(user)
        .bind(fingerprint)
        .bind(fingerprint)
        .execute(&state.db)
        .await
        .unwrap();
        if in_vault {
            sqlx::query("INSERT INTO pgp_private_keys (user_id, fingerprint, iv, ciphertext) VALUES (?, ?, '', '')")
                .bind(user)
                .bind(fingerprint.to_uppercase())
                .execute(&state.db)
                .await
                .unwrap();
        }
    }
    let (_, made) = api(ALICE, "POST", "", json!({ "name": "Us" })).await;
    let space = made["space"].as_str().unwrap().to_owned();
    let own = |text: &str, generation: i64| json!({ "keys": [{ "space": space, "key": message(text), "generation": generation }] });
    assert_eq!(
        api(ALICE, "PUT", "/keys", own("a1", 1)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api(ALICE, "PUT", "/keys", own("a9", 2)).await.0,
        StatusCode::CONFLICT
    );

    // whom an owner adds: by the verified address, with the keys their vault has
    let person = format!("/person?space={space}&email=bob%40idp.example");
    let (status, bob) = api(ALICE, "GET", &person, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{bob}");
    assert_eq!(
        (&bob["id"], &bob["keys"]),
        (&json!(BOB), &json!(["KEY bb"]))
    );
    let nobody = format!("/person?space={space}&email=no%40idp.example");
    let (status, answer) = api(ALICE, "GET", &nobody, Value::Null).await;
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::NOT_FOUND, &json!("person_not_found"))
    );
    let myself = format!("/person?space={space}&email=alice%40idp.example");
    let (status, _) = api(ALICE, "GET", &myself, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let add = |user: &str, email: &str, role: &str, generation: i64| json!({ "space": space, "user": user, "email": email, "role": role, "key": message("to them"), "generation": generation });
    let bob_in = || add(BOB, "bob@idp.example", "editor", 1);
    let members = format!("/members?space={space}");
    let leave = format!("/member?space={space}");
    let renew = |remove: Value, generation: i64, keys: &[&str]| {
        let keys: Vec<_> = keys
            .iter()
            .map(|u| json!({ "user": u, "key": message(u) }))
            .collect();
        json!({ "space": space, "generation": generation, "remove": remove, "keys": keys })
    };
    let strangers = async |user: &'static str, expected: StatusCode| {
        for (method, path, body) in [
            ("GET", person.as_str(), Value::Null),
            ("GET", members.as_str(), Value::Null),
            (
                "POST",
                "/member",
                add(ALICE, "alice@idp.example", "owner", 1),
            ),
            ("POST", "/renew", renew(json!(ALICE), 1, &[user])),
        ] {
            assert_eq!(
                api(user, method, path, body).await.0,
                expected,
                "{user} {path}"
            );
        }
    };
    strangers(MALLORY, StatusCode::NOT_FOUND).await;
    assert_eq!(
        api(MALLORY, "DELETE", &leave, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );

    for (body, expected) in [
        (
            add(BOB, "mallory@idp.example", "editor", 1),
            StatusCode::NOT_FOUND,
        ),
        (
            add(BOB, "bob@idp.example", "king", 1),
            StatusCode::BAD_REQUEST,
        ),
        (
            add(BOB, "bob@idp.example", "editor", 2),
            StatusCode::CONFLICT,
        ),
        (bob_in(), StatusCode::OK),
        // (again: the key anew)
        (bob_in(), StatusCode::OK),
    ] {
        let (status, answer) = api(ALICE, "POST", "/member", body).await;
        assert_eq!(status, expected, "{answer}");
    }
    // he finds what she left him, and whose it is; then he keeps a copy of his own
    let (_, his) = api(BOB, "GET", "", Value::Null).await;
    assert_eq!(
        (&his[0]["role"], &his[0]["key"]),
        (&json!("editor"), &Value::Null)
    );
    assert_eq!(his[0]["offer"]["message"], message("to them"));
    assert_eq!(his[0]["offer"]["from"]["keys"], json!(["KEY aa"]));
    assert_eq!(
        api(BOB, "PUT", "/keys", own("b1", 1)).await.0,
        StatusCode::OK
    );
    let (_, his) = api(BOB, "GET", "", Value::Null).await;
    assert_eq!(
        (&his[0]["offer"], &his[0]["key_generation"]),
        (&Value::Null, &json!(1))
    );
    strangers(BOB, StatusCode::FORBIDDEN).await;
    // his role is changed as in any wiki; hazel-cms alone neither adds nor removes
    let bob_at = format!("{SPACES}/{space}/members/{}", BOB.replace('|', "%7C"));
    let viewer = Some(json!({ "role": "viewer" }));
    assert_eq!(
        ask(&app, ALICE, "PATCH", &bob_at, viewer).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ask(&app, ALICE, "DELETE", &bob_at, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ask(&app, BOB, "DELETE", &bob_at, None).await.0,
        StatusCode::FORBIDDEN
    );

    // taken out: only with a new key for whoever stays
    let page = |fill: &str| {
        let boxed = format!("1.{}", fill.repeat(40));
        Some(json!({ "data": { "head": boxed, "slug": fill.repeat(32), "body": boxed } }))
    };
    let there = format!("/wiki-api/admin/api/collections/sealed/entries?space={space}");
    assert_eq!(
        ask(&app, ALICE, "POST", &there, page("a")).await.0,
        StatusCode::CREATED
    );
    for (body, expected) in [
        (renew(json!(BOB), 1, &[BOB]), StatusCode::BAD_REQUEST),
        (renew(json!(ALICE), 1, &[ALICE]), StatusCode::BAD_REQUEST),
        (
            renew(json!(MALLORY), 1, &[ALICE, BOB]),
            StatusCode::NOT_FOUND,
        ),
        (renew(json!(BOB), 1, &[ALICE, BOB]), StatusCode::CONFLICT),
        (renew(Value::Null, 1, &[ALICE]), StatusCode::CONFLICT),
        (renew(json!(BOB), 2, &[ALICE]), StatusCode::CONFLICT),
        (renew(json!(BOB), 1, &[ALICE]), StatusCode::OK),
    ] {
        let (status, answer) = api(ALICE, "POST", "/renew", body.clone()).await;
        assert_eq!(status, expected, "{body}: {answer}");
    }
    assert_eq!(api(BOB, "GET", "", Value::Null).await.1, json!([]));
    assert_eq!(
        ask(&app, BOB, "GET", &there, None).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, hers) = api(ALICE, "GET", "", Value::Null).await;
    assert_eq!(
        (&hers[0]["generation"], &hers[0]["key_generation"]),
        (&json!(2), &json!(2))
    );
    // (the tests' requests name the first key)
    let (status, answer) = ask(&app, ALICE, "POST", &there, page("b")).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::CONFLICT, &json!("wiki_key_changed"))
    );
    let query = format!("?opaque=true&space={space}");
    assert_eq!(
        upload_to(&app, ALICE, &query, &[], b"x").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api(ALICE, "PUT", "/keys", own("a1", 1)).await.0,
        StatusCode::CONFLICT
    );

    // who leaves alone, or with their account, leaves word that a new key is due
    let renews = async || api(ALICE, "GET", "", Value::Null).await.1[0]["renew"].clone();
    let again = add(BOB, "bob@idp.example", "editor", 2);
    assert_eq!(api(ALICE, "POST", "/member", again).await.0, StatusCode::OK);
    assert_eq!(
        api(ALICE, "DELETE", &leave, Value::Null).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(renews().await, json!(false));
    assert_eq!(
        api(BOB, "DELETE", &leave, Value::Null).await.0,
        StatusCode::OK
    );
    assert_eq!(renews().await, json!(true));
    let (status, _) = api(ALICE, "POST", "/renew", renew(Value::Null, 2, &[ALICE])).await;
    assert_eq!((status, renews().await), (StatusCode::OK, json!(false)));
    let (_, people) = api(ALICE, "GET", &members, Value::Null).await;
    assert_eq!(
        (
            &people["generation"],
            people["people"].as_array().unwrap().len()
        ),
        (&json!(3), 1)
    );
}
