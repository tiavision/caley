//! The `PUT …/order` handlers: a reorder, ids that are not the caller's, duplicates, rows left out, new rows last.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use super::OrderBody;
use crate::db;
use crate::email_db::{self, AccountProtocol, MailAccountId};
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::{AppState, CurrentUser};
use crate::sse::SseMessage;

const OTHER: &str = "other@example.com";

fn user() -> CurrentUser {
    CurrentUser {
        user_id: USER.into(),
        display_name: None,
    }
}

fn body(ids: &[&str]) -> Json<OrderBody> {
    Json(OrderBody {
        order: ids.iter().map(|s| s.to_string()).collect(),
    })
}

async fn json(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value)
}

/// The ids of a list answer, in its order.
fn ids(value: &Value, list: &str, key: &str) -> Vec<String> {
    value[list]
        .as_array()
        .unwrap_or_else(|| panic!("no {list} in {value}"))
        .iter()
        .map(|i| i[key].as_str().unwrap().to_owned())
        .collect()
}

async fn add_mail_account(state: &AppState, user: &str, id: &str, name: &str) {
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    email_db::upsert_account(
        &state.db,
        user,
        id,
        name,
        "127.0.0.1",
        1,
        "user",
        "pw",
        false,
        None,
        None,
        &imap,
        &state.encryption_key,
    )
    .await
    .unwrap();
}

async fn add_caldav_account(state: &AppState, user: &str, id: &str) {
    db::upsert_caldav_account(
        &state.db,
        user,
        Some(id),
        Some(id),
        &db::UserSettings {
            caldav_base_url: "http://127.0.0.1:1/".into(),
            caldav_username: "user".into(),
            caldav_password: "pw".into(),
        },
        &state.encryption_key,
    )
    .await
    .unwrap();
}

async fn state() -> AppState {
    let state = app_state().await;
    db::ensure_user(&state.db, OTHER, None).await.unwrap();
    state
}

async fn accounts(state: &AppState) -> Vec<String> {
    let response = crate::email::list_accounts(State(state.clone()), user())
        .await
        .into_response();
    ids(&json(response).await.1, "accounts", "account_id")
}

#[tokio::test]
async fn mail_accounts_are_reordered_and_new_ones_go_last() {
    let state = state().await;
    // names against the order: the list is by sort_order, not by name
    add_mail_account(&state, USER, "a", "Zulu").await;
    add_mail_account(&state, USER, "b", "Yankee").await;
    add_mail_account(&state, USER, "c", "X-ray").await;
    add_mail_account(&state, OTHER, "foreign", "Alpha").await;
    assert_eq!(
        accounts(&state).await,
        ["a", "b", "c"],
        "new accounts go last"
    );
    // an update keeps the account's place
    add_mail_account(&state, USER, "a", "Zulu 2").await;
    assert_eq!(accounts(&state).await, ["a", "b", "c"]);

    let mut events = state.sse_broadcaster.subscribe(USER);
    let order = |ids: &'static [&'static str]| {
        crate::email::order_accounts(State(state.clone()), user(), body(ids))
    };
    let (status, v) = json(order(&["c", "a", "b"]).await).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(ids(&v, "accounts", "account_id"), ["c", "a", "b"]);
    assert_eq!(v["accounts"][0]["sort_order"], 0);
    assert!(matches!(events.try_recv(), Ok(SseMessage::AccountsChanged)));
    assert_eq!(accounts(&state).await, ["c", "a", "b"]);

    // left out: after the listed ones, in their order
    let (status, v) = json(order(&["b"]).await).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(ids(&v, "accounts", "account_id"), ["b", "c", "a"]);
    assert!(matches!(events.try_recv(), Ok(SseMessage::AccountsChanged)));

    // a new one after all of them
    add_mail_account(&state, USER, "d", "Able").await;
    assert_eq!(accounts(&state).await, ["b", "c", "a", "d"]);

    // another user's id, an unknown one: 404, nothing changes
    for ids in [&["foreign", "a"][..], &["a", "nope"]] {
        let (status, v) = json(order(ids).await).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{ids:?}: {v}");
    }
    assert_eq!(accounts(&state).await, ["b", "c", "a", "d"]);
    let other: i64 =
        sqlx::query_scalar("SELECT sort_order FROM imap_accounts WHERE account_id = 'foreign'")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(other, 0);

    // twice: 400
    let (status, v) = json(order(&["a", "b", "a"]).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].is_string(), "{v}");
    assert_eq!(accounts(&state).await, ["b", "c", "a", "d"]);
    assert!(
        events.try_recv().is_err(),
        "a refused reorder sends nothing"
    );
}

async fn folders(state: &AppState) -> Vec<String> {
    let response = crate::email::list_virtual_folders(State(state.clone()), user())
        .await
        .into_response();
    ids(&json(response).await.1, "folders", "folder_id")
}

#[tokio::test]
async fn virtual_folders_are_reordered_and_new_ones_go_last() {
    let state = state().await;
    for (user, id, name) in [
        (USER, "f1", "Zulu"),
        (USER, "f2", "Yankee"),
        (USER, "f3", "X-ray"),
        (OTHER, "foreign", "Alpha"),
    ] {
        email_db::create_virtual_folder(&state.db, id, user, name, &[], false, false)
            .await
            .unwrap();
    }
    assert_eq!(
        folders(&state).await,
        ["f1", "f2", "f3"],
        "new folders go last"
    );

    let mut events = state.sse_broadcaster.subscribe(USER);
    let order = |ids: &'static [&'static str]| {
        crate::email::order_virtual_folders(State(state.clone()), user(), body(ids))
    };
    let (status, v) = json(order(&["f3", "f1", "f2"]).await).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(ids(&v, "folders", "folder_id"), ["f3", "f1", "f2"]);
    assert!(matches!(events.try_recv(), Ok(SseMessage::FoldersChanged)));

    assert_eq!(order(&["foreign"]).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(order(&["f1", "f1"]).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(folders(&state).await, ["f3", "f1", "f2"]);
    assert!(events.try_recv().is_err());

    email_db::create_virtual_folder(&state.db, "f4", USER, "Able", &[], false, false)
        .await
        .unwrap();
    assert_eq!(folders(&state).await, ["f3", "f1", "f2", "f4"]);
}

async fn identities(state: &AppState) -> Vec<String> {
    let response = crate::email::list_identities(State(state.clone()), user())
        .await
        .into_response();
    ids(&json(response).await.1, "identities", "identity_id")
}

async fn add_identity(state: &AppState, user: &str, account: &str, id: &str, name: &str) {
    email_db::upsert_identity(
        &state.db,
        id,
        MailAccountId::internal(account),
        user,
        name,
        "x@example.com",
        false,
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn identities_are_reordered_across_accounts_and_new_ones_go_last() {
    let state = state().await;
    add_mail_account(&state, USER, "a", "A").await;
    add_mail_account(&state, USER, "b", "B").await;
    add_mail_account(&state, OTHER, "foreign-account", "F").await;
    add_identity(&state, USER, "a", "i1", "Zulu").await;
    add_identity(&state, USER, "b", "i2", "Yankee").await;
    add_identity(&state, USER, "a", "i3", "X-ray").await;
    add_identity(&state, OTHER, "foreign-account", "foreign", "Alpha").await;
    assert_eq!(
        identities(&state).await,
        ["i1", "i2", "i3"],
        "new identities go last"
    );

    let mut events = state.sse_broadcaster.subscribe(USER);
    let order = |ids: &'static [&'static str]| {
        crate::email::order_identities(State(state.clone()), user(), body(ids))
    };
    let (status, v) = json(order(&["i3", "i2"]).await).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(ids(&v, "identities", "identity_id"), ["i3", "i2", "i1"]);
    assert!(matches!(
        events.try_recv(),
        Ok(SseMessage::IdentitiesChanged)
    ));

    assert_eq!(
        order(&["i1", "foreign"]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(order(&["i2", "i2"]).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(identities(&state).await, ["i3", "i2", "i1"]);
    assert!(events.try_recv().is_err());

    // an update keeps the identity's place; a new one goes last
    add_identity(&state, USER, "a", "i3", "Renamed").await;
    add_identity(&state, USER, "b", "i4", "Able").await;
    assert_eq!(identities(&state).await, ["i3", "i2", "i1", "i4"]);
}

async fn caldav_accounts(state: &AppState) -> Vec<String> {
    let response = crate::settings::list_caldav_accounts(State(state.clone()), user()).await;
    ids(&json(response).await.1, "accounts", "account_id")
}

#[tokio::test]
async fn caldav_accounts_are_reordered_and_new_ones_go_last() {
    let state = state().await;
    add_caldav_account(&state, USER, "c3").await;
    add_caldav_account(&state, USER, "c1").await;
    add_caldav_account(&state, USER, "c2").await;
    add_caldav_account(&state, OTHER, "foreign").await;
    assert_eq!(caldav_accounts(&state).await, ["c3", "c1", "c2"]);

    let mut events = state.sse_broadcaster.subscribe(USER);
    let order = |ids: &'static [&'static str]| {
        crate::settings::order_caldav_accounts(State(state.clone()), user(), body(ids))
    };
    let (status, v) = json(order(&["c1", "c2", "c3"]).await).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(ids(&v, "accounts", "account_id"), ["c1", "c2", "c3"]);
    assert!(matches!(
        events.try_recv(),
        Ok(SseMessage::CalendarsChanged)
    ));
    assert!(matches!(events.try_recv(), Ok(SseMessage::ContactsRefetch)));

    assert_eq!(order(&["foreign"]).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(order(&["c1", "c1"]).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(caldav_accounts(&state).await, ["c1", "c2", "c3"]);
    assert!(events.try_recv().is_err());

    add_caldav_account(&state, USER, "c0").await;
    assert_eq!(caldav_accounts(&state).await, ["c1", "c2", "c3", "c0"]);
}

/// A reorder while another connection is writing waits for it (`BEGIN IMMEDIATE`), instead of reading first and
/// then failing its first write once the other commits (SQLITE_BUSY, no busy wait for a stale snapshot).
#[tokio::test]
async fn a_reorder_waits_for_another_write() {
    let state = state().await;
    add_mail_account(&state, USER, "a", "Alpha").await;
    add_mail_account(&state, USER, "b", "Beta").await;

    let mut other = state.db.acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *other)
        .await
        .unwrap();
    sqlx::query("UPDATE imap_accounts SET display_name = display_name WHERE account_id = 'a'")
        .execute(&mut *other)
        .await
        .unwrap();
    let pool = state.db.clone();
    let reorder = tokio::spawn(async move {
        super::reorder(
            &pool,
            super::OrderedList::MailAccounts,
            USER,
            &["b".to_owned(), "a".to_owned()],
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    sqlx::query("COMMIT").execute(&mut *other).await.unwrap();
    drop(other);
    assert!(reorder.await.unwrap().is_ok());
}
