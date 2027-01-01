//! Held mails: taken back, sent, not sent.

use axum_typed_multipart::TypedMultipart;

use super::*;
use crate::api::JsonField;
use crate::email::send::tests::{drafts, identity, jmap_account};
use crate::email::send::{SendRawForm, send_raw_email};
use crate::jmap::api_tests::{USER, user};
use crate::jmap::fake::FakeJmap;

struct Setup {
    fake: FakeJmap,
    state: AppState,
    identity: String,
}

async fn setup() -> Setup {
    let (fake, state, account) = jmap_account().await;
    let identity = identity(&state, &account).await;
    Setup {
        fake,
        state,
        identity,
    }
}

impl Setup {
    async fn send(&self, hold: Option<u32>) -> (StatusCode, serde_json::Value) {
        let form = SendRawForm {
            identity_id: self.identity.clone(),
            envelope_to: Some(JsonField(vec!["b@example.org".into()])),
            envelope_cc: None,
            envelope_bcc: Some(JsonField(vec!["c@example.org".into()])),
            raw_mime: Bytes::from_static(
                b"From: user@example.com\r\nTo: b@example.org\r\nMessage-ID: <m1@caley.local>\r\n\
                  In-Reply-To: <answered@example.org>\r\nSubject: The plan\r\n\r\nthe text\r\n",
            ),
            draft_message_id: None,
            forwards: Some("<passed-on@example.org>".into()),
            hold,
        };
        let r = send_raw_email(State(self.state.clone()), user(), TypedMultipart(form))
            .await
            .into_response();
        let status = r.status();
        let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    fn sent(&self) -> usize {
        self.fake.inner.lock().unwrap().submissions.len()
    }

    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM outgoing_mails")
            .fetch_one(&self.state.db)
            .await
            .unwrap()
    }

    /// (`item` of the notice of the unsent mail, its name)
    async fn notice(&self) -> Option<(Option<String>, String)> {
        sqlx::query_as(
            "SELECT item, (SELECT display_name FROM outgoing_mails WHERE id = subject) FROM notices
             WHERE kind = 'outgoing_mail'",
        )
        .fetch_optional(&self.state.db)
        .await
        .unwrap()
    }

    async fn take_back(&self, id: &str) -> StatusCode {
        let q = OutgoingQuery { id: id.to_owned() };
        take_back(State(self.state.clone()), user(), Query(q))
            .await
            .status()
    }
}

#[tokio::test]
async fn a_held_mail_is_sent_when_its_time_is_over() {
    let s = setup().await;
    let mut events = s.state.sse_broadcaster.subscribe(USER);
    let (status, held) = s.send(Some(1)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(held["message_id"], "m1@caley.local");
    assert_eq!(s.sent(), 0);
    let sent = async {
        loop {
            if let SseMessage::OutgoingSent { id } = events.recv().await.unwrap() {
                return id;
            }
        }
    };
    let id = tokio::time::timeout(Duration::from_secs(10), sent)
        .await
        .unwrap();
    assert_eq!(id, held["id"].as_str().unwrap());
    assert_eq!((s.sent(), s.rows().await), (1, 0));
    assert_eq!(s.take_back(&id).await, StatusCode::NOT_FOUND);
    // without `hold` at once, as before
    assert_eq!(s.send(None).await.0, StatusCode::OK);
    assert_eq!(s.sent(), 2);
}

/// The mails one answers and passes on are marked, every cached copy of the user's, once it was sent and not before.
#[tokio::test]
async fn a_mail_sent_marks_what_it_answers_and_passes_on() {
    let s = setup().await;
    for (uid, id, flags) in [
        (1, "answered@example.org", "[\"\\\\Seen\"]"),
        (2, "<passed-on@example.org>", "[]"),
        (3, "another@example.org", "[]"),
        (4, "answered@example.org", "[\"\\\\Draft\"]"),
    ] {
        sqlx::query(
            "INSERT INTO cached_messages (account_id, mailbox, uid, message_id, flags)
             SELECT account_id, 'INBOX', ?, ?, ? FROM imap_accounts",
        )
        .bind(uid)
        .bind(id)
        .bind(flags)
        .execute(&s.state.db)
        .await
        .unwrap();
    }
    let account: String = sqlx::query_scalar("SELECT account_id FROM imap_accounts")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    let copies = async |user: &str, id: &str| {
        crate::email_db::copies_of(&s.state.db, user, id)
            .await
            .unwrap()
    };
    assert_eq!(
        copies(USER, "answered@example.org").await,
        [(account.clone(), "INBOX".into(), 1)]
    );
    assert_eq!(
        copies(USER, "passed-on@example.org").await,
        [(account, "INBOX".into(), 2)]
    );
    assert!(
        copies("somebody-else", "answered@example.org")
            .await
            .is_empty()
    );
    let (_, held) = s.send(Some(60)).await;
    let forwards: String = sqlx::query_scalar("SELECT forwards FROM outgoing_mails")
        .fetch_one(&s.state.db)
        .await
        .unwrap();
    assert_eq!(forwards, "passed-on@example.org");
    dispatch(&s.state, held["id"].as_str().unwrap(), "held").await;
    assert_eq!(s.sent(), 1);
}

/// The message sent names no Bcc; the user's own copy, the only one left in Sent, does.
#[tokio::test]
async fn only_the_users_copy_names_the_bcc() {
    let s = setup().await;
    assert_eq!(s.send(None).await.0, StatusCode::OK);
    let sent = s.fake.mailbox_id("sent");
    let inner = s.fake.inner.lock().unwrap();
    let copies: Vec<&Vec<u8>> = inner
        .emails
        .values()
        .filter(|e| e.mailbox_ids.contains(&sent))
        .map(|e| &inner.blobs[&e.blob_id])
        .collect();
    assert_eq!(copies.len(), 1);
    assert!(copies[0].starts_with(b"Bcc: c@example.org\r\nFrom: "));
    // the email submitted was the one without
    let submitted = inner.blobs.values().filter(|b| b.starts_with(b"From: "));
    assert_eq!(submitted.count(), 1);
}

#[tokio::test]
async fn a_mail_taken_back_is_not_sent() {
    let s = setup().await;
    let (_, held) = s.send(Some(60)).await;
    let id = held["id"].as_str().unwrap();
    assert_eq!(s.take_back(id).await, StatusCode::NO_CONTENT);
    assert_eq!(s.take_back(id).await, StatusCode::NOT_FOUND);
    dispatch(&s.state, id, "held").await;
    assert_eq!((s.sent(), s.rows().await), (0, 0));
}

#[tokio::test]
async fn an_unsent_mail_is_kept_as_a_draft_and_said() {
    let s = setup().await;
    s.fake.inner.lock().unwrap().refuse_submission = Some("forbiddenToSend".into());
    let mut events = s.state.sse_broadcaster.subscribe(USER);
    let (_, held) = s.send(Some(60)).await;
    let id = held["id"].as_str().unwrap();
    dispatch(&s.state, id, "held").await;
    let mut said = false;
    while let Ok(event) = events.try_recv() {
        said |= matches!(event, SseMessage::OutgoingFailed { .. });
    }
    assert!(said);
    assert_eq!(drafts(&s.fake), ["the text"]);
    let bcc = {
        let inner = s.fake.inner.lock().unwrap();
        inner.blobs.values().any(|b| {
            b.starts_with(
                b"X-Forwarded-Message-Id: <passed-on@example.org>\r\nBcc: c@example.org\r\nFrom: ",
            )
        })
    };
    assert!(bcc);
    let (item, name) = s.notice().await.unwrap();
    assert_eq!(
        (item.as_deref(), name.as_str()),
        (Some("Drafts"), "The plan")
    );
    // it is a draft now: nothing here to send again
    s.fake.inner.lock().unwrap().refuse_submission = None;
    dispatch(&s.state, id, "failed").await;
    assert_eq!(s.sent(), 0);
    // closing the notice, or the page that takes the mail back, ends it
    assert_eq!(s.take_back(id).await, StatusCode::NO_CONTENT);
    assert_eq!((s.rows().await, s.notice().await), (0, None));
}

#[tokio::test]
async fn an_unsent_mail_that_cannot_be_a_draft_is_kept_and_tried_again() {
    let s = setup().await;
    s.fake.inner.lock().unwrap().refuse_submission = Some("forbiddenToSend".into());
    let drafts = s.fake.mailbox_id("drafts");
    s.fake.destroy_mailbox(&drafts);
    let (_, held) = s.send(Some(60)).await;
    let id = held["id"].as_str().unwrap();
    dispatch(&s.state, id, "held").await;
    assert_eq!(s.notice().await, Some((None, "The plan".into())));
    s.fake.inner.lock().unwrap().refuse_submission = None;
    dispatch(&s.state, id, "failed").await;
    assert_eq!((s.sent(), s.rows().await, s.notice().await), (1, 0, None));
}

#[tokio::test]
async fn after_a_restart_held_mails_go_out_and_interrupted_ones_do_not() {
    let s = setup().await;
    let (_, first) = s.send(Some(60)).await;
    let (_, second) = s.send(Some(60)).await;
    let set = async |sql: &str, id: &serde_json::Value| {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE outgoing_mails SET {sql} WHERE id = ?"
        )))
        .bind(id["id"].as_str())
        .execute(&s.state.db)
        .await
        .unwrap();
    };
    set("send_at = 0", &first).await;
    set("state = 'sending'", &second).await;
    resume(&s.state);
    for _ in 0..100 {
        if s.rows().await == 1 && s.notice().await.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((s.sent(), s.rows().await), (1, 1));
    assert!(s.notice().await.is_some());
}

#[tokio::test]
async fn at_most_so_many_are_held() {
    let s = setup().await;
    for _ in 0..MOST {
        assert_eq!(s.send(Some(60)).await.0, StatusCode::ACCEPTED);
    }
    assert_eq!(s.send(Some(60)).await.0, StatusCode::OK);
    assert_eq!(s.sent(), 1);
}
