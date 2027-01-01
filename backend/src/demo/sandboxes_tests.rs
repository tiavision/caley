use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use super::*;

async fn public_demo() -> (Router, AppState) {
    let mut state = crate::jmap::api_tests::app_state().await;
    make_public(&mut state);
    let store = crate::session_store::SqliteStore::new(state.db.clone());
    store.migrate().await.unwrap();
    let static_dir = state.data_dir.to_str().unwrap().to_owned();
    (
        crate::app(state.clone(), store, &static_dir).unwrap(),
        state,
    )
}

async fn send(
    app: &Router,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Body,
) -> (StatusCode, Option<String>, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", cookie)
        .header("x-cms-request", "1")
        .header("content-type", "application/json")
        .body(body)
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let cookie = response
        .headers()
        .get("set-cookie")
        .map(|c| c.to_str().unwrap().split(';').next().unwrap().to_owned());
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 32 << 20)
        .await
        .unwrap();
    (status, cookie, String::from_utf8_lossy(&body).into_owned())
}

async fn enter(app: &Router) -> String {
    let (status, cookie, body) = send(app, "", "POST", "/auth/login", Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    cookie.unwrap()
}

async fn get(app: &Router, cookie: &str, uri: &str) -> Value {
    let (status, _, body) = send(app, cookie, "GET", uri, Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    serde_json::from_str(&body).unwrap()
}

/// Two visitors have the whole demo each, and nothing of each other's; one's copy goes with everything in it.
#[tokio::test]
async fn each_visitor_has_a_copy() {
    let (app, state) = public_demo().await;
    let (one, two) = (enter(&app).await, enter(&app).await);
    let mut accounts = Vec::new();
    for cookie in [&one, &two] {
        let mail = get(&app, cookie, "/api/email/accounts").await["accounts"].take();
        assert_eq!(mail.as_array().unwrap().len(), 2);
        // each with an address of its own to write from
        let identities = get(&app, cookie, "/api/email/identities").await.to_string();
        assert!(identities.contains("demo@work.example"), "{identities}");
        assert!(identities.contains("me@personal.example"), "{identities}");
        let id = mail[0]["account_id"].as_str().unwrap().to_owned();
        let uri = format!("/api/email/message?account_id={id}&mailbox=INBOX&uid=4");
        assert_eq!(
            get(&app, cookie, &uri).await["subject"],
            "Invoice #2405 — May Services"
        );
        let raw = format!("/api/email/message/raw?account_id={id}&mailbox=INBOX&uid=4");
        let (status, _, source) = send(&app, cookie, "GET", &raw, Body::empty()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(source.contains("Invoice #2405"));
        accounts.push(id);
        let tree = "/wiki-api/admin/api/collections/pages/tree";
        assert!(
            !get(&app, cookie, tree).await["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let contacts = get(&app, cookie, "/api/contacts").await;
        assert!(contacts.to_string().contains("Alice Brennan"));
        assert!(
            get(&app, cookie, "/api/tasks")
                .await
                .to_string()
                .contains("Pay invoice")
        );
        assert_eq!(
            get(&app, cookie, "/api/storages")
                .await
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    assert_ne!(accounts[0], accounts[1]);
    let theirs = format!(
        "/api/email/message?account_id={}&mailbox=INBOX&uid=4",
        accounts[0]
    );
    let (status, ..) = send(&app, &two, "GET", &theirs, Body::empty()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // entering again stays in the same copy
    let (_, _, _) = send(&app, &one, "POST", "/auth/login", Body::empty()).await;
    assert_eq!(visitors(&state).await.unwrap().len(), 2);

    // "Delete account" works, though the demo's shared wiki has Alice in it
    let dir = crate::email_sync::account_dir(
        &state.data_dir,
        crate::email_db::MailAccountId::internal(&accounts[1]),
    );
    assert!(dir.exists());
    let (status, _, body) = send(&app, &two, "DELETE", "/api/account", Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!dir.exists());
    let (status, ..) = send(&app, &two, "GET", "/api/user", Body::empty()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// A copy is kept for two days; then its session is none, and the next sign-in makes a new one.
#[tokio::test]
async fn a_copy_ends() {
    let (app, state) = public_demo().await;
    let cookie = enter(&app).await;
    let (_, user) = visitors(&state).await.unwrap().remove(0);
    clean_up(&state, now() + KEPT_HOURS * 3600 - 60).await;
    let (status, ..) = send(&app, &cookie, "GET", "/api/user", Body::empty()).await;
    assert_eq!(status, StatusCode::OK);
    clean_up(&state, now() + KEPT_HOURS * 3600).await;
    assert!(visitors(&state).await.unwrap().is_empty());
    assert!(state.wiki.spaces_of(&user).await.unwrap().is_empty());
    let (status, ..) = send(&app, &cookie, "GET", "/api/user", Body::empty()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let again = enter(&app).await;
    assert!(
        get(&app, &again, "/api/calendars")
            .await
            .to_string()
            .contains("Birthdays")
    );
    // nobody but visitors is ever deleted here
    assert!(delete(&state, DEMO_ALICE_ID).await.is_err());
}

/// Nothing leaves a visitor's copy, and what they send is bounded.
#[tokio::test]
async fn a_visitor_stays_within_the_copy() {
    let (app, state) = public_demo().await;
    let cookie = enter(&app).await;
    let tree = get(&app, &cookie, "/wiki-api/admin/api/collections/pages/tree").await;
    let id = tree["items"][0]["id"].as_str().unwrap();
    let entry = format!("/wiki-api/admin/api/collections/pages/entries/{id}");
    for (method, uri) in [
        ("POST", format!("{entry}/share")),
        ("POST", format!("{entry}/share/")),
        ("PUT", "/api/notifications/subscription".to_owned()),
        ("POST", "/api/notifications/test".to_owned()),
    ] {
        let (status, _, body) = send(&app, &cookie, method, &uri, Body::from("{}")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri} {body}");
        assert!(body.contains("not_in_demo"));
    }
    let mail = r#"{"title":"x"}"#;
    let user = visitors(&state).await.unwrap().remove(0).1;
    let sandboxes = state.sandboxes.as_ref().unwrap();
    assert!(sandboxes.may_send(&user, MAX_SENT_BYTES - 1));
    let (status, ..) = send(&app, &cookie, "POST", "/api/task", Body::from(mail)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let config = get(&app, "", "/api/auth/config").await;
    assert_eq!(config["demo_hours"], KEPT_HOURS);
}

#[test]
fn only_visitors_have_a_time() {
    assert_eq!(came_at("visitor-12-ab@demo.example"), Some(12));
    for other in [
        super::super::DEMO_USER_ID,
        DEMO_ALICE_ID,
        "visitor-x-1@demo.example",
        "visitor-12-ab@else.example",
    ] {
        assert_eq!(came_at(other), None);
    }
}
