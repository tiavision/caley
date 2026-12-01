use super::*;
use crate::email_db::AccountProtocol;
use crate::jmap::api_tests::{USER, app_state, user};

async fn account(state: &AppState, owner: &str, id: &str) {
    crate::db::ensure_user(&state.db, owner, None)
        .await
        .unwrap();
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    email_db::upsert_account(
        &state.db,
        owner,
        id,
        id,
        "127.0.0.1",
        1,
        "me",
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

async fn message(state: &AppState, account: &str, mailbox: &str, uid: i64, mid: &str, sent: i64) {
    email_db::upsert_mailbox(&state.db, account, mailbox, Some("/"), Some(1), true)
        .await
        .unwrap();
    email_db::upsert_message_header(
        &state.db,
        account,
        mailbox,
        &email_db::MessageHeader {
            uid,
            message_id: Some(mid.into()),
            thread_id: None,
            from_addr: Some("bob@example.org".into()),
            to_addrs: Some("[]".into()),
            cc_addrs: None,
            reply_to_addrs: Some("[]".into()),
            subject: Some("Hi".into()),
            sent_at: Some(sent),
            flags: Some("[]".into()),
            has_attachments: false,
            size: Some(1),
            from_emails: vec![],
            to_emails: vec![],
            cc_emails: vec![],
        },
        None,
        None,
        None,
    )
    .await
    .unwrap();
}

async fn locate(state: &AppState, mid: &str) -> (StatusCode, Option<MessageLocation>) {
    let resp = locate_message(
        State(state.clone()),
        user(),
        Query(LocateQuery { mid: mid.into() }),
    )
    .await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 16)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let found = (status == StatusCode::OK).then(|| MessageLocation {
        account_id: json["account_id"].as_str().unwrap().into(),
        mailbox: json["mailbox"].as_str().unwrap().into(),
        uid: json["uid"].as_i64().unwrap(),
    });
    (status, found)
}

fn at(account_id: &str, mailbox: &str, uid: i64) -> Option<MessageLocation> {
    Some(MessageLocation {
        account_id: account_id.into(),
        mailbox: mailbox.into(),
        uid,
    })
}

#[tokio::test]
async fn finds_the_users_own_copy_outside_junk_and_trash_then_the_newest() {
    let state = app_state().await;
    account(&state, USER, "work").await;
    account(&state, USER, "home").await;
    // stored with <> (as the demo seeds it) and without (as the sync stores it)
    message(&state, "work", "Trash", 1, "<m1@example.org>", 300).await;
    message(&state, "work", "INBOX", 7, "m1@example.org", 100).await;
    message(&state, "home", "Archive/2026", 3, "<m1@example.org>", 200).await;
    message(&state, "home", "Junk", 4, "m1@example.org", 400).await;

    // not Junk or Trash first, then the newest: the archived copy
    for mid in ["m1@example.org", "<m1@example.org>", " <m1@example.org> "] {
        assert_eq!(
            locate(&state, mid).await,
            (StatusCode::OK, at("home", "Archive/2026", 3))
        );
    }
    // only in Trash and Junk: the newest of those
    message(&state, "work", "Trash", 2, "m2@example.org", 50).await;
    message(&state, "home", "Junk", 5, "<m2@example.org>", 60).await;
    assert_eq!(
        locate(&state, "m2@example.org").await,
        (StatusCode::OK, at("home", "Junk", 5))
    );

    assert_eq!(
        locate(&state, "none@example.org").await,
        (StatusCode::NOT_FOUND, None)
    );
    assert_eq!(locate(&state, "<>").await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn never_finds_another_users_mail() {
    let state = app_state().await;
    account(&state, "someone@example.com", "theirs").await;
    message(&state, "theirs", "INBOX", 1, "secret@example.org", 100).await;
    assert_eq!(
        locate(&state, "secret@example.org").await,
        (StatusCode::NOT_FOUND, None)
    );
}
