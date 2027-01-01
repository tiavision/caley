//! Moves undone: in demo mode (the cache alone) and on a JMAP server.

use axum::Json;
use axum::extract::State;

use super::*;
use crate::email::messages::{
    BulkMessagesBody, BulkMoveBody, MoveOrArchive, ReportSpamBody, bulk_delete, bulk_move,
    report_spam,
};
use crate::email::send::tests::jmap_account;
use crate::email_db::{AccountProtocol, MailAccountId};
use crate::jmap::api_tests::{USER, app_state, user};

fn at(account: &str, mailbox: &str, uid: u32) -> MessageRef {
    MessageRef {
        account_id: account.into(),
        mailbox: mailbox.into(),
        uid,
    }
}

fn archive(uids: &[u32]) -> BulkMoveBody {
    let messages = uids.iter().map(|&uid| MoveOrArchive {
        account_id: "a".into(),
        mailbox: "INBOX".into(),
        uid,
        dest_mailbox: Some("Archive".into()),
    });
    BulkMoveBody {
        messages: messages.collect(),
    }
}

/// Keeps a message as moved to `dest`, as a move on the server does.
pub(crate) async fn moved(
    state: &AppState,
    account: &email_db::ImapAccountRow,
    mailbox: &str,
    uid: u32,
    dest: &str,
) {
    let from = at(&account.account_id, mailbox, uid);
    let moved = before(state, account, &from, dest, false).await.unwrap();
    state.undos.keep(USER, vec![moved]).unwrap();
}

async fn result(r: Response) -> Value {
    assert_eq!(r.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn undo(state: &AppState, answer: &Value) -> Response {
    let undo = answer["undo"].as_str().expect("something to undo").into();
    undo_messages(State(state.clone()), user(), Json(UndoBody { undo })).await
}

async fn subjects(state: &AppState, account: &str, mailbox: &str) -> Vec<(u32, String, String)> {
    let id = MailAccountId::internal(account);
    let mut uids: Vec<u32> = email_db::get_cached_uids(&state.db, account, mailbox)
        .await
        .unwrap()
        .into_iter()
        .collect();
    uids.sort_unstable();
    let mut out = Vec::new();
    for uid in uids {
        let row = email_db::get_message(&state.db, id, mailbox, uid)
            .await
            .unwrap()
            .unwrap();
        out.push((uid, row.subject.unwrap(), row.flags.unwrap()));
    }
    out
}

/// A demo account with the mails "one" (read) and "two" in its inbox; both have the same Message-ID.
async fn demo() -> AppState {
    let mut state = app_state().await;
    state.demo_mode = true;
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    let key = &state.encryption_key;
    email_db::upsert_account(
        &state.db,
        USER,
        "a",
        "A",
        "127.0.0.1",
        1,
        "me",
        "pw",
        false,
        None,
        None,
        &imap,
        key,
    )
    .await
    .unwrap();
    for mailbox in ["INBOX", "Archive", "Trash", "Junk"] {
        email_db::upsert_mailbox(&state.db, "a", mailbox, Some("/"), Some(1), true)
            .await
            .unwrap();
    }
    let account = email_db::get_account(&state.db, "a", USER, key)
        .await
        .unwrap()
        .unwrap();
    for (subject, flags) in [("one", vec!["\\Seen".to_owned()]), ("two", vec![])] {
        let raw = format!(
            "From: {subject}@x.example\r\nMessage-ID: <same@x>\r\nSubject: {subject}\r\n\r\nx\r\n"
        );
        crate::email::send::store_demo(&state, USER, &account, "INBOX", raw.as_bytes(), &flags)
            .await
            .unwrap();
    }
    state
}

#[tokio::test]
async fn a_move_and_its_undo_in_demo_mode() {
    let state = demo().await;
    let body = archive(&[1, 2]);
    let moved = result(bulk_move(State(state.clone()), user(), Json(body)).await).await;
    assert_eq!(subjects(&state, "a", "INBOX").await, []);
    let seen = r#"["\\Seen"]"#.to_owned();
    assert_eq!(
        subjects(&state, "a", "Archive").await,
        [
            (1, "one".into(), seen.clone()),
            (2, "two".into(), "[]".into())
        ]
    );
    let back = result(undo(&state, &moved).await).await;
    assert_eq!(
        back,
        serde_json::json!({ "failed": [], "undo": null, "moved": 0 })
    );
    assert_eq!(subjects(&state, "a", "Archive").await, []);
    assert_eq!(
        subjects(&state, "a", "INBOX").await,
        [(1, "one".into(), seen), (2, "two".into(), "[]".into())]
    );
    // once
    assert_eq!(undo(&state, &moved).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_deletion_is_undone_from_the_trash_but_not_out_of_it() {
    let state = demo().await;
    let delete = async |mailbox: &str, uid| {
        let body = BulkMessagesBody {
            messages: vec![at("a", mailbox, uid)],
        };
        result(bulk_delete(State(state.clone()), user(), Json(body)).await).await
    };
    let deleted = delete("INBOX", 2).await;
    assert_eq!(subjects(&state, "a", "Trash").await.len(), 1);
    result(undo(&state, &deleted).await).await;
    assert_eq!(subjects(&state, "a", "INBOX").await.len(), 2);
    delete("INBOX", 1).await;
    assert_eq!(delete("Trash", 1).await["undo"], Value::Null);
    assert_eq!(subjects(&state, "a", "Trash").await, []);
}

/// Forgets an account's mailbox, as if it never had one.
async fn without(state: &AppState, mailbox: &str) {
    sqlx::query("DELETE FROM cached_mailboxes WHERE name = ?")
        .bind(mailbox)
        .execute(&state.db)
        .await
        .unwrap();
}

fn to_archive(account: &str, mailbox: &str, uid: u32) -> BulkMoveBody {
    BulkMoveBody {
        messages: vec![MoveOrArchive {
            account_id: account.into(),
            mailbox: mailbox.into(),
            uid,
            dest_mailbox: None,
        }],
    }
}

#[tokio::test]
async fn an_account_without_archive_and_trash_gets_them() {
    let state = demo().await;
    without(&state, "Archive").await;
    without(&state, "Trash").await;
    let body = to_archive("a", "INBOX", 1);
    let archived = result(bulk_move(State(state.clone()), user(), Json(body)).await).await;
    assert_eq!(archived["failed"], serde_json::json!([]));
    assert_eq!(subjects(&state, "a", "Archive").await.len(), 1);
    let body = BulkMessagesBody {
        messages: vec![at("a", "INBOX", 2)],
    };
    let deleted = result(bulk_delete(State(state.clone()), user(), Json(body)).await).await;
    assert_eq!(subjects(&state, "a", "Trash").await.len(), 1);
    result(undo(&state, &archived).await).await;
    result(undo(&state, &deleted).await).await;
    assert_eq!(subjects(&state, "a", "INBOX").await.len(), 2);
}

#[tokio::test]
async fn a_trash_the_server_names_is_one_whatever_it_is_called() {
    let state = demo().await;
    without(&state, "Trash").await;
    email_db::upsert_mailbox(&state.db, "a", "Roska", Some("/"), Some(1), true)
        .await
        .unwrap();
    email_db::set_mailbox_special(&state.db, "a", "Roska", "trash")
        .await
        .unwrap();
    let delete = async |mailbox: &str, uid| {
        let body = BulkMessagesBody {
            messages: vec![at("a", mailbox, uid)],
        };
        result(bulk_delete(State(state.clone()), user(), Json(body)).await).await
    };
    delete("INBOX", 1).await;
    assert_eq!(subjects(&state, "a", "Roska").await.len(), 1);
    // and out of it for good
    assert_eq!(delete("Roska", 1).await["undo"], Value::Null);
    assert_eq!(subjects(&state, "a", "Roska").await, []);
}

#[tokio::test]
async fn a_jmap_account_without_an_archive_gets_one() {
    let (fake, state, account) = jmap_account().await;
    let id = fake.deliver(
        &[&fake.mailbox_id("inbox")],
        b"From: b@example.org\r\nMessage-ID: <m@x>\r\nSubject: s\r\n\r\nx\r\n",
        &[],
    );
    if fake.has_role("archive") {
        fake.destroy_mailbox(&fake.mailbox_id("archive"));
    }
    let manager = &state.email_sync_manager;
    manager.jmap_sync(&account, USER, None).await.unwrap();
    let inbox = subjects(&state, &account.account_id, "INBOX").await;
    let body = to_archive(&account.account_id, "INBOX", inbox.last().unwrap().0);
    let archived = result(bulk_move(State(state.clone()), user(), Json(body)).await).await;
    assert_eq!(archived["failed"], serde_json::json!([]));
    assert_eq!(
        Vec::from_iter(fake.email(&id).unwrap().mailbox_ids),
        [fake.mailbox_id("archive")]
    );
}

#[tokio::test]
async fn what_is_gone_meanwhile_is_said() {
    let state = demo().await;
    let body = archive(&[1]);
    let moved = result(bulk_move(State(state.clone()), user(), Json(body)).await).await;
    super::super::messages::remove_cached(
        &state,
        USER,
        MailAccountId::internal("a"),
        "Archive",
        &[1],
    )
    .await;
    let back = result(undo(&state, &moved).await).await;
    assert_eq!(back["failed"][0]["mailbox"], "INBOX");
    assert_eq!(back["failed"][0]["uid"], 1);
}

#[tokio::test]
async fn a_spam_report_is_undone_on_a_jmap_server() {
    let (fake, state, account) = jmap_account().await;
    let id = fake.deliver(
        &[&fake.mailbox_id("inbox")],
        b"From: b@example.org\r\nMessage-ID: <m@x>\r\nSubject: s\r\n\r\nx\r\n",
        &["$notjunk"],
    );
    let manager = &state.email_sync_manager;
    manager.jmap_sync(&account, USER, None).await.unwrap();
    let uid = subjects(&state, &account.account_id, "INBOX")
        .await
        .last()
        .unwrap()
        .0;
    let body = ReportSpamBody {
        messages: vec![at(&account.account_id, "INBOX", uid)],
        spam: true,
    };
    let reported = result(report_spam(State(state.clone()), user(), Json(body)).await).await;
    let email = fake.email(&id).unwrap();
    assert!(email.keywords.contains("$junk") && !email.keywords.contains("$notjunk"));
    result(undo(&state, &reported).await).await;
    let email = fake.email(&id).unwrap();
    assert!(!email.keywords.contains("$junk") && email.keywords.contains("$notjunk"));
    assert_eq!(
        email.mailbox_ids.into_iter().collect::<Vec<_>>(),
        [fake.mailbox_id("inbox")]
    );
}

#[test]
fn a_message_is_the_same_however_its_row_was_written() {
    let id = |message_id, from| Identity::new(Some(message_id), Some(from), Some(1));
    let seeded = id("<a@x.example>", "\"Alice Brennan\" <Alice@x.example>");
    assert_eq!(seeded, id("a@x.example", "Alice Brennan <alice@x.example>"));
    assert_eq!(seeded, id("a@x.example", "alice@x.example"));
    assert_ne!(
        seeded,
        id("a@x.example", "Alice Brennan <mallory@x.example>")
    );
}
