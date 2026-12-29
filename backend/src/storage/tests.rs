//! Storages and links against a WebDAV server in this process, through the whole app as it is served.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::jmap::api_tests::{USER, app_state};

/// What the server holds: folders by their path without the last `/`, and files with their bytes.
#[derive(Default)]
struct Held {
    files: BTreeMap<String, Option<Vec<u8>>>,
    /// method, path and `Authorization` of each request
    seen: Vec<(String, String, String)>,
    /// answers to a PUT instead of storing it whole
    full: bool,
    /// nothing can be made directly in `/dav`, as in Seafile, which has only libraries there
    closed_root: bool,
    /// the redirect given to everything
    redirect: Option<String>,
}

type Shared = Arc<Mutex<Held>>;

async fn serve(held: Shared, request: Request<Body>) -> Response {
    let method = request.method().to_string();
    let path = percent_encoding::percent_decode_str(request.uri().path())
        .decode_utf8()
        .unwrap()
        .trim_end_matches('/')
        .to_owned();
    let auth = request
        .headers()
        .get("authorization")
        .map_or(String::new(), |v| v.to_str().unwrap().to_owned());
    let headers = request.headers().clone();
    let body = axum::body::to_bytes(request.into_body(), usize::MAX).await;
    let mut held = held.lock().unwrap();
    held.seen.push((method.clone(), path.clone(), auth.clone()));
    if let Some(to) = &held.redirect {
        return (StatusCode::FOUND, [(header::LOCATION, to.clone())]).into_response();
    }
    if auth != "Basic dGlhOnB3" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let there = held.files.get(&path).cloned();
    let above = path.rsplit_once('/').map_or("", |(a, _)| a).to_owned();
    match method.as_str() {
        "PROPFIND" => {
            let Some(_) = there else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let deep = headers["depth"] == "1";
            let mut xml = String::from(r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:">"#);
            for (at, what) in &held.files {
                let child = at.rsplit_once('/').is_some_and(|(a, _)| a == path);
                if *at != path && !(deep && child) {
                    continue;
                }
                let url = at
                    .split('/')
                    .map(|s| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("/")
                    .replace('+', "%20");
                let (props, slash) = match what {
                    None => (
                        "<D:resourcetype><D:collection/></D:resourcetype>".to_owned(),
                        "/",
                    ),
                    Some(bytes) => (
                        format!(
                            "<D:resourcetype/><D:getcontentlength>{}</D:getcontentlength>\
                             <D:getlastmodified>Mon, 12 Jan 2026 09:00:00 GMT</D:getlastmodified>",
                            bytes.len()
                        ),
                        "",
                    ),
                };
                xml += &format!(
                    "<D:response><D:href>{url}{slash}</D:href><D:propstat><D:prop>{props}</D:prop>\
                     <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
                );
            }
            xml += "</D:multistatus>";
            (StatusCode::MULTI_STATUS, xml).into_response()
        }
        "MKCOL" if there.is_some() => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        "MKCOL" | "PUT" if !matches!(held.files.get(&above), Some(None)) => {
            StatusCode::CONFLICT.into_response()
        }
        "MKCOL" if held.closed_root && above == "/dav" => StatusCode::FORBIDDEN.into_response(),
        "MKCOL" => {
            held.files.insert(path, None);
            StatusCode::CREATED.into_response()
        }
        "PUT" => {
            let Ok(bytes) = body else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            assert_eq!(headers["content-length"], bytes.len().to_string().as_str());
            if held.full {
                return StatusCode::INSUFFICIENT_STORAGE.into_response();
            }
            held.files.insert(path, Some(bytes.to_vec()));
            StatusCode::CREATED.into_response()
        }
        "DELETE" => {
            held.files
                .retain(|at, _| *at != path && !at.starts_with(&format!("{path}/")));
            StatusCode::NO_CONTENT.into_response()
        }
        "GET" => match there.flatten() {
            None => StatusCode::NOT_FOUND.into_response(),
            // (the one range asked for here)
            Some(bytes) if headers.get("range").is_some_and(|r| r == "bytes=2-3") => (
                StatusCode::PARTIAL_CONTENT,
                [
                    ("content-range", format!("bytes 2-3/{}", bytes.len())),
                    ("content-type", "text/html".to_owned()),
                ],
                bytes[2..4].to_vec(),
            )
                .into_response(),
            Some(bytes) => ([("content-type", "text/html")], bytes).into_response(),
        },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

async fn webdav() -> (String, Shared) {
    let held = Shared::default();
    for folder in ["", "/dav", "/dav/Bücher & Co"] {
        held.lock().unwrap().files.insert(folder.to_owned(), None);
    }
    for (file, text) in [
        ("/dav/plan.txt", "a plan"),
        ("/dav/Bücher & Co/50% #1?.pdf", "%PDF-"),
    ] {
        let mut held = held.lock().unwrap();
        held.files
            .insert(file.to_owned(), Some(text.as_bytes().to_vec()));
    }
    let shared = held.clone();
    let app = Router::new().fallback(move |request| serve(shared.clone(), request));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/dav", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, held)
}

/// The app as it is served to visitors (with every layer), and its API signed in as `USER`.
struct Test {
    state: AppState,
    visitors: Router,
    api: Router,
}

async fn test() -> Test {
    let state = app_state().await;
    let store = crate::session_store::SqliteStore::new(state.db.clone());
    store.migrate().await.unwrap();
    let visitors = crate::app(state.clone(), store, state.data_dir.to_str().unwrap()).unwrap();
    let api = crate::cross_user_tests::router(&state);
    Test {
        state,
        visitors,
        api,
    }
}

async fn answer(response: Response) -> (StatusCode, HeaderMap, String) {
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

impl Test {
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-test-user", USER)
            .header("content-type", "application/json")
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let (status, _, text) = answer(self.api.clone().oneshot(request).await.unwrap()).await;
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn connect(&self, url: &str, folder: &str) -> String {
        let (status, saved) = self
            .call("POST", "/api/storage", Some(form(url, "pw", folder)))
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved["storage_id"].as_str().unwrap().to_owned()
    }

    async fn share(&self, name: &str, bytes: &'static str) -> (StatusCode, Value) {
        let request = Request::post(format!("/api/storage/link?name={name}"))
            .header("x-test-user", USER)
            .header("content-length", bytes.len())
            .body(Body::from(bytes))
            .unwrap();
        let (status, _, text) = answer(self.api.clone().oneshot(request).await.unwrap()).await;
        (status, serde_json::from_str(&text).unwrap())
    }

    async fn visit(&self, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
        answer(self.visitors.clone().oneshot(request).await.unwrap()).await
    }

    async fn open(&self, uri: &str) -> (StatusCode, HeaderMap, String) {
        self.visit(Request::get(uri).body(Body::empty()).unwrap())
            .await
    }
}

fn form(url: &str, password: &str, folder: &str) -> Value {
    json!({ "display_name": "", "base_url": url, "username": "tia", "password": password, "link_folder": folder })
}

/// The test's files below the folder for links.
fn uploaded(held: &Shared) -> Vec<String> {
    let held = held.lock().unwrap();
    held.files
        .keys()
        .filter(|k| k.starts_with("/dav/Links/"))
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_storage_is_connected_listed_and_read() {
    let (url, held) = webdav().await;
    let t = test().await;
    let id = t.connect(&url, "Mail/Links").await;
    assert!(held.lock().unwrap().files.contains_key("/dav/Mail/Links"));
    let (_, all) = t.call("GET", "/api/storages", None).await;
    assert_eq!(all[0]["display_name"], "127.0.0.1");
    assert!(!all.to_string().contains("pw"), "{all}");
    // encrypted at rest
    let stored: String =
        sqlx::query_scalar("SELECT base_url || username || password FROM storages")
            .fetch_one(&t.state.db)
            .await
            .unwrap();
    assert!(!stored.contains("127.0.0.1") && !stored.contains("tia"));

    let (_, root) = t
        .call(
            "GET",
            &format!("/api/storage/files?storage_id={id}&path="),
            None,
        )
        .await;
    let names: Vec<&str> = root
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Bücher & Co", "Mail", "plan.txt"]);
    assert_eq!(root[2]["size"], 6);
    assert_eq!(root[2]["modified"], 1_768_208_400);
    let encoded =
        |path: &str| url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>();
    let (_, inside) = t
        .call(
            "GET",
            &format!(
                "/api/storage/files?storage_id={id}&path={}",
                encoded("Bücher & Co")
            ),
            None,
        )
        .await;
    let path = inside[0]["path"].as_str().unwrap();
    assert_eq!(path, "Bücher & Co/50% #1?.pdf");
    let request = Request::get(format!(
        "/api/storage/file?storage_id={id}&path={}",
        encoded(path)
    ))
    .header("x-test-user", USER)
    .body(Body::empty())
    .unwrap();
    let (status, headers, text) = answer(t.api.clone().oneshot(request).await.unwrap()).await;
    assert_eq!((status, text.as_str()), (StatusCode::OK, "%PDF-"));
    // never the type the storage says
    assert_eq!(headers["content-type"], "application/octet-stream");

    for path in ["..", "a/../../b", "a%00b", "a%5Cb"] {
        let uri = format!("/api/storage/files?storage_id={id}&path={path}");
        assert_eq!(
            t.call("GET", &uri, None).await.0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
    let uri = format!("/api/storage/files?storage_id={id}&path=none");
    assert_eq!(t.call("GET", &uri, None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_password_stays_on_its_own_server() {
    let (url, held) = webdav().await;
    let (other, other_held) = webdav().await;
    let t = test().await;
    let id = t.connect(&url, "").await;
    let change = |url: &str, user: &str| {
        let mut body = form(url, "", "");
        body["storage_id"] = json!(id);
        body["username"] = json!(user);
        body
    };
    for (url, user) in [(&other, "tia"), (&url, "eve")] {
        let (status, body) = t
            .call("POST", "/api/storage", Some(change(url, user)))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "password_required");
    }
    assert!(other_held.lock().unwrap().seen.is_empty());
    let (status, _) = t
        .call("POST", "/api/storage", Some(change(&url, "tia")))
        .await;
    assert_eq!(status, StatusCode::OK);

    // nor does a redirect take it elsewhere
    held.lock().unwrap().redirect = Some(format!("{other}/"));
    let uri = format!("/api/storage/files?storage_id={id}&path=");
    assert_eq!(t.call("GET", &uri, None).await.0, StatusCode::BAD_GATEWAY);
    assert!(other_held.lock().unwrap().seen.is_empty());
}

#[tokio::test]
async fn a_storage_that_does_not_work_is_not_saved() {
    let (url, _) = webdav().await;
    let t = test().await;
    let none = url.replace("/dav", "/nothing");
    for (body, error) in [
        (form(&url, "wrong", ""), "sign_in_refused"),
        (form(&none, "pw", ""), "no_webdav"),
        (form(&url, "", ""), "password_required"),
        (form(&url, "pw", "../up"), "bad_folder"),
        (form("ftp://x", "pw", ""), "not a web address"),
    ] {
        let (status, answer) = t.call("POST", "/api/storage", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(answer["error"], error);
    }
    assert_eq!(t.call("GET", "/api/storages", None).await.1, json!([]));
}

#[tokio::test]
async fn a_folder_the_storage_refuses_is_no_wrong_password() {
    let (url, held) = webdav().await;
    held.lock().unwrap().closed_root = true;
    let t = test().await;
    let save = |folder: &str| t.call("POST", "/api/storage", Some(form(&url, "pw", folder)));
    for folder in ["Mail attachments", "No such library/Mail attachments"] {
        let (status, answer) = save(folder).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(answer["error"], "folder_refused");
    }
    let (status, _) = save("Bücher & Co/Mail attachments").await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_username_loses_the_spaces_around_it() {
    let (url, _) = webdav().await;
    let t = test().await;
    let mut body = form(&url, "pw", "");
    body["username"] = json!(" tia ");
    let (status, answer) = t.call("POST", "/api/storage", Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["username"], "tia");
}

#[tokio::test]
async fn private_addresses_need_the_admins_word() {
    let (url, held) = webdav().await;
    let state =
        crate::jmap::api_tests::app_state_with(crate::public_net::ServerPolicy::default()).await;
    let request = Request::post("/api/storage")
        .header("x-test-user", USER)
        .header("content-type", "application/json")
        .body(Body::from(form(&url, "pw", "").to_string()))
        .unwrap();
    let api = crate::cross_user_tests::router(&state);
    let (status, _, text) = answer(api.oneshot(request).await.unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(text.contains("ALLOW_PRIVATE_SERVERS"), "{text}");
    assert!(held.lock().unwrap().seen.is_empty());
}

#[tokio::test]
async fn only_one_storage_takes_the_links() {
    let (url, _) = webdav().await;
    let t = test().await;
    assert_eq!(t.share("a.txt", "x").await.1["error"], "no_link_storage");
    let first = t.connect(&url, "Links").await;
    let second = t.connect(&url, "Other").await;
    let (_, all) = t.call("GET", "/api/storages", None).await;
    for s in all.as_array().unwrap() {
        let takes = s["storage_id"] == second.as_str();
        assert_eq!(s["link_folder"].is_string(), takes, "{first} {s}");
    }
}

#[tokio::test]
async fn a_file_is_sent_as_a_link_until_it_is_withdrawn() {
    let (url, held) = webdav().await;
    let t = test().await;
    t.connect(&url, "Links").await;
    let name = "%3Cb%3EPl%C3%A4ne%3C%2Fb%3E.html";
    let (status, file) = t.share(name, "0123456789").await;
    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(file["name"], "_b_Pläne__b_.html");
    let id = file["id"].as_str().unwrap();
    assert_eq!(id.len(), 40);
    assert_eq!(file["url"], format!("http://localhost:3000/f/{id}"));
    assert_eq!(uploaded(&held).len(), 2, "a folder and the file in it");

    // the page: no session, nothing loaded
    let (status, headers, html) = t.open(&format!("/f/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("_b_Pläne__b_.html") && html.contains("10 B"));
    assert!(!headers.contains_key("set-cookie"));
    assert_eq!(headers["cache-control"], "private, no-store");
    let csp = headers["content-security-policy"].to_str().unwrap();
    assert!(csp.starts_with("default-src 'none'"), "{csp}");
    // nothing of the storage
    assert!(!html.contains("127.0.0.1") && !html.contains("Links"));

    // the download: whole, compressed for nobody, and in parts
    let get = |range: Option<&str>| {
        let mut request = Request::get(format!("/f/{id}/download")).header("accept-encoding", "br");
        if let Some(range) = range {
            request = request.header("range", range);
        }
        request.body(Body::empty()).unwrap()
    };
    let (status, headers, text) = t.visit(get(None)).await;
    assert_eq!((status, text.as_str()), (StatusCode::OK, "0123456789"));
    assert_eq!(headers["content-length"], "10");
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert!(
        headers["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );
    assert!(
        headers["content-security-policy"]
            .to_str()
            .unwrap()
            .starts_with("sandbox")
    );
    let (status, headers, text) = t.visit(get(Some("bytes=2-3"))).await;
    assert_eq!((status, text.as_str()), (StatusCode::PARTIAL_CONTENT, "23"));
    assert_eq!(headers["content-range"], "bytes 2-3/10");

    let (status, _, text) = t.visit(get(Some("bytes=2-3,5-6"))).await;
    assert_eq!((status, text.as_str()), (StatusCode::OK, "0123456789"));

    // withdrawn: gone at once, for the user too, and the file with its folder
    let (status, _) = t
        .call("DELETE", &format!("/api/storage/link?id={id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let known = t.open("/f/0000000000000000000000000000000000000000").await;
    for uri in [format!("/f/{id}"), format!("/f/{id}/download")] {
        let (status, _, html) = t.open(&uri).await;
        assert_eq!((status, &html), (StatusCode::NOT_FOUND, &known.2));
    }
    assert_eq!(t.call("GET", "/api/storage/links", None).await.1, json!([]));
    for _ in 0..100 {
        if uploaded(&held).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(uploaded(&held).is_empty());
}

#[tokio::test]
async fn a_password_is_asked_for_before_the_download() {
    let (url, _) = webdav().await;
    let t = test().await;
    t.connect(&url, "Links").await;
    let (_, file) = t.share("a.txt", "secret text").await;
    let id = file["id"].as_str().unwrap();
    let set = |password: &str| json!({ "id": id, "days": 7, "password": password });
    let (status, changed) = t
        .call("PATCH", "/api/storage/link", Some(set("äpfel")))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["password"], "äpfel");
    assert!(changed["expires_at"].as_i64().unwrap() <= now() + 7 * 86_400);

    let (_, _, html) = t.open(&format!("/f/{id}")).await;
    assert!(html.contains("type=\"password\"") && !html.contains("/download"));
    let try_with = |password: &str| {
        Request::post(format!("/f/{id}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept-language", "de-DE,de;q=0.9,en;q=0.8")
            .body(Body::from(format!("password={password}")))
            .unwrap()
    };
    let (status, _, html) = t.visit(try_with("birnen")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(html.contains("Das ist nicht das Passwort."));
    let (status, headers, _) = t.visit(try_with("%C3%A4pfel")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let to = headers["location"].to_str().unwrap().to_owned();
    assert_eq!(t.open(&to).await.2, "secret text");

    // without the key, with another one, or one made to last longer: back to the page
    let (before, key) = to.split_once("&key=").unwrap();
    for uri in [
        format!("/f/{id}/download"),
        format!("{before}&key={}", "0".repeat(64)),
        format!("{before}0&key={key}"),
        format!("{before}&key={}ä", &key[..62]),
    ] {
        let uri = uri.replace('ä', "%C3%A4");
        assert_eq!(t.open(&uri).await.0, StatusCode::SEE_OTHER, "{uri}");
    }
    // a new password ends the old one's keys
    t.call("PATCH", "/api/storage/link", Some(set("neu"))).await;
    assert_eq!(t.open(&to).await.0, StatusCode::SEE_OTHER);

    for _ in 0..WRONG_PASSWORDS {
        t.visit(try_with("x")).await;
    }
    assert_eq!(
        t.visit(try_with("neu")).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn an_upload_that_fails_leaves_nothing() {
    let (url, held) = webdav().await;
    let t = test().await;
    t.connect(&url, "Links").await;
    held.lock().unwrap().full = true;
    let (status, body) = t.share("a.txt", "x").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"], "storage_full");
    held.lock().unwrap().full = false;

    // a browser that goes away in the middle: fewer bytes than it said
    let broken = futures_util::stream::iter([
        Ok(Bytes::from_static(b"abc")),
        Err(std::io::Error::other("gone")),
    ]);
    let request = Request::post("/api/storage/link?name=b.txt")
        .header("x-test-user", USER)
        .header("content-length", 10)
        .body(Body::from_stream(broken))
        .unwrap();
    let (status, _, _) = answer(t.api.clone().oneshot(request).await.unwrap()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(uploaded(&held).is_empty(), "{:?}", uploaded(&held));
    assert_eq!(t.call("GET", "/api/storage/links", None).await.1, json!([]));
}

#[tokio::test]
async fn files_whose_links_have_ended_are_deleted() {
    let (url, held) = webdav().await;
    let t = test().await;
    t.connect(&url, "Links").await;
    let (_, old) = t.share("old.txt", "x").await;
    let (_, new) = t.share("new.txt", "x").await;
    let ended = |at: i64| {
        sqlx::query("UPDATE shared_files SET expires_at = ? WHERE id = ?")
            .bind(at)
            .bind(old["id"].as_str().unwrap().to_owned())
            .execute(&t.state.db)
    };
    let left = || {
        sqlx::query_scalar::<_, String>("SELECT id FROM shared_files ORDER BY name")
            .fetch_all(&t.state.db)
    };
    ended(now() - 10).await.unwrap();
    let (status, _, _) = t.open(&format!("/f/{}", old["id"].as_str().unwrap())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // a storage that refuses is tried again later, and not for ever
    held.lock().unwrap().redirect = Some("http://elsewhere.example/".into());
    Cleaner::of(&t.state).run(Clean::All).await;
    assert_eq!(left().await.unwrap().len(), 2);
    let (_, told) = t.call("GET", "/api/notices", None).await;
    assert_eq!(told[0]["kind"], "shared_files");
    assert_eq!(told[0]["item"], "old.txt");
    held.lock().unwrap().redirect = None;
    Cleaner::of(&t.state).run(Clean::All).await;
    assert_eq!(left().await.unwrap(), [new["id"].as_str().unwrap()]);
    let files = uploaded(&held);
    assert!(files.iter().any(|f| f.ends_with("/new.txt")));
    assert!(!files.iter().any(|f| f.ends_with("/old.txt")));
    assert_eq!(t.call("GET", "/api/notices", None).await.1, json!([]));
}

#[tokio::test]
async fn visitors_share_a_few_places() {
    let visitors = Visitors::default();
    let held: Vec<_> = (0..DOWNLOADS_OF_ONE)
        .map(|_| visitors.place("a").unwrap())
        .collect();
    assert!(visitors.place("a").is_none());
    assert!(visitors.place("b").is_some());
    drop(held);
    assert!(visitors.place("a").is_some());
}

#[test]
fn names_of_files() {
    assert_eq!(file_name("a/b\\c:d.pdf"), "a_b_c_d.pdf");
    assert_eq!(file_name(" .. "), "file");
    assert_eq!(file_name("Plan\u{202e}fdp.exe"), "Planfdp.exe");
    let long = file_name(&format!("{}.tar", "ä".repeat(300)));
    assert!(long.len() <= 200 && long.ends_with("ä.tar"));
}

/// The same against a real WebDAV server, when `WEBDAV_TEST_URL`, `WEBDAV_TEST_USER` and `WEBDAV_TEST_PASSWORD` name one:
/// `pip install wsgidav cheroot`, then `wsgidav --host 127.0.0.1 --port 8089 --root <dir> --auth anonymous` (any user).
#[tokio::test]
async fn a_real_server() {
    let Ok(url) = std::env::var("WEBDAV_TEST_URL") else {
        return;
    };
    let var = |name| std::env::var(name).unwrap_or_default();
    let t = test().await;
    let mut body = form(&url, &var("WEBDAV_TEST_PASSWORD"), "Caley test/Links");
    body["username"] = json!(var("WEBDAV_TEST_USER"));
    let (status, saved) = t.call("POST", "/api/storage", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = saved["storage_id"].as_str().unwrap();
    let list = async |path: &str| {
        let uri = format!("/api/storage/files?storage_id={id}&path={path}");
        t.call("GET", &uri, None).await.1
    };
    let (status, file) = t
        .share("Pl%C3%A4ne%20%231%20%26%2050%25.txt", "0123456789")
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    let folders = list("Caley%20test/Links").await;
    let folder = folders[0]["path"].as_str().unwrap().replace(' ', "%20");
    let inside = list(&folder).await;
    assert_eq!(inside[0]["name"], "Pläne #1 & 50%.txt");
    assert_eq!(inside[0]["size"], 10);
    let link = file["id"].as_str().unwrap();
    let request = Request::get(format!("/f/{link}/download"))
        .header("range", "bytes=2-3")
        .body(Body::empty())
        .unwrap();
    let (status, headers, text) = t.visit(request).await;
    assert_eq!((status, text.as_str()), (StatusCode::PARTIAL_CONTENT, "23"));
    assert_eq!(headers["content-range"], "bytes 2-3/10");
    // a large one, as it comes in
    let pieces = futures_util::stream::iter(
        (0..300).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![7u8; 1 << 20]))),
    );
    let request = Request::post("/api/storage/link?name=large.bin")
        .header("x-test-user", USER)
        .header("content-length", 300u64 << 20)
        .body(Body::from_stream(pieces))
        .unwrap();
    let (status, _, text) = answer(t.api.clone().oneshot(request).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let large: Value = serde_json::from_str(&text).unwrap();
    let large = large["id"].as_str().unwrap();
    let request = Request::get(format!("/f/{large}/download"))
        .body(Body::empty())
        .unwrap();
    let mut body = t
        .visitors
        .clone()
        .oneshot(request)
        .await
        .unwrap()
        .into_body()
        .into_data_stream();
    let mut read = 0;
    while let Some(piece) = body.next().await {
        read += piece.unwrap().len();
    }
    assert_eq!(read, 300 << 20);
    for id in [link, large] {
        t.call("DELETE", &format!("/api/storage/link?id={id}"), None)
            .await;
    }
    for _ in 0..100 {
        if list("Caley%20test/Links").await == json!([]) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the file is still there");
}
