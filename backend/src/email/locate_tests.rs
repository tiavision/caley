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

/// Archives INBOX uid 1 of the account "work", whose server cannot be reached.
async fn archive(state: &AppState) -> axum::response::Response {
    use crate::email::messages::{BulkMoveBody, MoveOrArchive, bulk_move};
    let messages = vec![MoveOrArchive {
        account_id: "work".into(),
        mailbox: "INBOX".into(),
        uid: 1,
        dest_mailbox: Some("Archive".into()),
    }];
    bulk_move(
        State(state.clone()),
        user(),
        Json(BulkMoveBody { messages }),
    )
    .await
}

#[tokio::test]
async fn a_move_the_server_refused_has_its_mailbox_read_again() {
    use crate::email_sync::EmailSyncTrigger;
    let state = app_state().await;
    account(&state, USER, "work").await;
    message(&state, "work", "INBOX", 1, "m@example.org", 100).await;
    let mut triggers = state.email_sync_manager.triggers("work");
    let answer = archive(&state).await;
    let answer = axum::body::to_bytes(answer.into_body(), 10_000).await;
    let answer: serde_json::Value = serde_json::from_slice(&answer.unwrap()).unwrap();
    let Ok(EmailSyncTrigger::Mailbox(mailbox)) = triggers.try_recv() else {
        panic!("no sync of a mailbox")
    };
    assert_eq!(mailbox, "INBOX");
    assert!(triggers.try_recv().is_err());
    // it is where it was, and the page is told
    assert_eq!(answer["failed"][0]["uid"], 1, "{answer}");
    assert_eq!(answer["undo"], serde_json::Value::Null);
    let id = email_db::MailAccountId::internal("work");
    let kept = email_db::get_message(&state.db, id, "INBOX", 1).await;
    assert!(kept.unwrap().is_some());
}

/// Mails come in, and reach the phones, from the server's start on, not once somebody opens a page.
#[tokio::test]
async fn every_accounts_sync_starts_with_the_server() {
    let state = app_state().await;
    account(&state, USER, "work").await;
    account(&state, "someone@example.com", "theirs").await;
    state.email_sync_manager.start_all();
    for _ in 0..100 {
        if ["work", "theirs"].map(|id| state.email_sync_manager.runs(id)) == [true, true] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    panic!("not every account is synced");
}

#[tokio::test]
async fn waits_for_a_message_just_moved() {
    let state = app_state().await;
    account(&state, USER, "work").await;
    message(&state, "work", "INBOX", 1, "m@example.org", 100).await;
    let work = email_db::get_account(&state.db, "work", USER, &state.encryption_key)
        .await
        .unwrap()
        .unwrap();
    crate::email::undo::tests::moved(&state, &work, "INBOX", 1, "Archive").await;
    email_db::delete_message(&state.db, "work", "INBOX", 1)
        .await
        .unwrap();

    let link = tokio::spawn({
        let state = state.clone();
        async move { locate(&state, "<m@example.org>").await }
    });
    // the sync finds it in its new mailbox: the row first, then the source
    tokio::time::sleep(LOOK * 2).await;
    message(&state, "work", "Archive", 9, "m@example.org", 100).await;
    tokio::time::sleep(LOOK * 2).await;
    assert!(!link.is_finished(), "its source is not there yet");
    let path = eml_path(&state.data_dir, work.id(), "Archive", 9);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x").unwrap();
    assert_eq!(
        link.await.unwrap(),
        (StatusCode::OK, at("work", "Archive", 9))
    );
}
