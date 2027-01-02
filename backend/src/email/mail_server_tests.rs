//! Sending over a real SMTP server and the copies in a real IMAP one. They run when `MAIL_TEST_CA` is set (and are
//! skipped otherwise): `scripts/mail-test.sh` starts Dovecot and OpenSMTPD and writes the variables to `.mail-test.env`.

use axum::{extract::State, http::StatusCode, response::IntoResponse};
use axum_typed_multipart::TypedMultipart;

use super::send::{DraftForm, SendRawForm, save_draft, send_raw_email};
use crate::AppState;
use crate::api::JsonField;
use crate::email_db::{self, ImapAccountRow};
use crate::jmap::api_tests::{USER, app_state, save, user};

/// Alice's account, nobody's mailbox before: Dovecot takes any name. `None`: no servers to test with.
async fn account(smtp_port: u16) -> Option<(AppState, ImapAccountRow)> {
    account_of("alice", smtp_port).await
}

async fn account_of(name: &str, smtp_port: u16) -> Option<(AppState, ImapAccountRow)> {
    if std::env::var("MAIL_TEST_CA").is_err() {
        eprintln!("skipped: MAIL_TEST_CA is not set (scripts/mail-test.sh)");
        return None;
    }
    let state = app_state().await;
    let (status, id) = save(
        &state,
        super::AccountBody {
            account_id: None,
            display_name: "Alice".into(),
            protocol: None,
            jmap_url: None,
            auth: None,
            host: "localhost".into(),
            port: 1993,
            username: name.into(),
            password: Some("secret".into()),
            use_tls: Some(true),
            smtp_host: Some("localhost".into()),
            smtp_port: Some(smtp_port),
            sender_name: None,
            oauth_client_id: None,
            oauth_client_secret: None,
            authorize: None,
            authserv_id: None,
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{id}");
    state.email_sync_manager.stop_task_for(&id);
    state.email_sync_manager.stop_idle_for(&id);
    let (account, _) = state.email_sync_manager.load_account(&id).await.unwrap();
    email_db::upsert_identity(
        &state.db,
        "alice",
        account.id(),
        USER,
        "Alice",
        "alice@example.com",
        true,
        None,
    )
    .await
    .unwrap();
    Some((state, account))
}

fn mail(id: &str, more: &str, text: &str) -> String {
    format!(
        "From: alice@example.com\r\nTo: bob@example.org\r\nMessage-ID: <{id}>\r\n{more}Subject: {id}\r\n\r\n{text}\r\n"
    )
}

async fn send(state: &AppState, raw: String, forwards: Option<&str>) -> StatusCode {
    let form = SendRawForm {
        identity_id: "alice".into(),
        envelope_to: Some(JsonField(vec!["bob@example.org".into()])),
        envelope_cc: None,
        envelope_bcc: Some(JsonField(vec!["carol@example.org".into()])),
        raw_mime: raw.into(),
        draft_message_id: None,
        forwards: forwards.map(str::to_owned),
        hold: None,
    };
    send_raw_email(State(state.clone()), user(), TypedMultipart(form))
        .await
        .into_response()
        .status()
}

/// The sources (and flags) of an account's messages in a mailbox whose Message-ID is `id`.
async fn found(
    state: &AppState,
    account: &ImapAccountRow,
    mailbox: &str,
    id: &str,
) -> Vec<(String, Vec<String>)> {
    use futures_util::TryStreamExt;
    let mut s = crate::imap_client::connect(
        &state.email_sync_manager.servers,
        "localhost",
        1993,
        "alice",
        &account.password,
    )
    .await
    .unwrap();
    s.select(mailbox).await.unwrap();
    let uids = s
        .uid_search(format!("HEADER Message-ID \"<{id}>\""))
        .await
        .unwrap();
    let mut all = Vec::new();
    for uid in uids {
        let fetched: Vec<_> = s
            .uid_fetch(uid.to_string(), "(FLAGS BODY.PEEK[])")
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        for f in &fetched {
            let Some(body) = f.body() else { continue };
            let flags = f.flags().map(|f| format!("{f:?}")).collect();
            all.push((String::from_utf8_lossy(body).into_owned(), flags));
        }
    }
    all
}

fn id() -> String {
    format!("{}@caley.local", uuid::Uuid::new_v4().simple())
}

/// What the SMTP server delivered of the mail `id`, once for each recipient.
async fn delivered(id: &str, copies: usize) -> Vec<String> {
    let dir = std::env::var("MAIL_TEST_IN").unwrap();
    for _ in 0..50 {
        let all: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|f| std::fs::read(f.unwrap().path()).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .filter(|m| m.contains(&format!("<{id}>")))
            .collect();
        if all.len() >= copies {
            return all;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{id} was not delivered {copies} times");
}

#[tokio::test]
async fn mail_server_sends_over_tls_and_starttls_and_keeps_one_copy() {
    for port in [465, 1587] {
        let Some((state, account)) = account(port).await else {
            return;
        };
        let id = id();
        let raw = mail(&id, "", ".a line that begins with a dot\r\nlast");
        assert_eq!(send(&state, raw.clone(), None).await, StatusCode::OK);
        for m in delivered(&id, 2).await {
            assert!(!m.contains("Bcc"), "{m}");
            assert!(m.replace("\r\n", "\n").contains("\n.a line that"), "{m}");
        }
        // the account had no Sent folder: it has one now, and the copy in it names the Bcc
        let sent = found(&state, &account, "Sent", &id).await;
        assert_eq!(sent.len(), 1);
        assert!(sent[0].0.contains("Bcc: carol@example.org"));
        // a server that kept the copy by itself (here: the one above) gets no second one
        assert_eq!(send(&state, raw, None).await, StatusCode::OK);
        assert_eq!(found(&state, &account, "Sent", &id).await.len(), 1);
    }
}

#[tokio::test]
async fn mail_server_marks_what_was_answered_and_passed_on() {
    let Some((state, account)) = account(465).await else {
        return;
    };
    let (answered, passed_on) = (id(), id());
    let mut s = crate::imap_client::connect(
        &state.email_sync_manager.servers,
        "localhost",
        1993,
        "alice",
        &account.password,
    )
    .await
    .unwrap();
    for id in [&answered, &passed_on] {
        s.append("INBOX", None, None, mail(id, "", "hello"))
            .await
            .unwrap();
        // (as the sync caches it)
        s.select("INBOX").await.unwrap();
        let uids = s
            .uid_search(format!("HEADER Message-ID \"<{id}>\""))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO cached_messages (account_id, mailbox, uid, message_id, flags) VALUES (?, 'INBOX', ?, ?, '[]')",
        )
        .bind(&account.account_id)
        .bind(*uids.iter().next().unwrap())
        .bind(id.as_str())
        .execute(&state.db)
        .await
        .unwrap();
    }
    let reply = mail(&id(), &format!("In-Reply-To: <{answered}>\r\n"), "yes");
    assert_eq!(send(&state, reply, None).await, StatusCode::OK);
    let forward = mail(&id(), "", "see below");
    assert_eq!(
        send(&state, forward, Some(&passed_on)).await,
        StatusCode::OK
    );
    for (id, flag) in [(&answered, "Answered"), (&passed_on, "$Forwarded")] {
        let there = found(&state, &account, "INBOX", id).await;
        assert!(
            there[0].1.iter().any(|f| f.contains(flag)),
            "{:?}",
            there[0].1
        );
    }
}

#[tokio::test]
async fn mail_server_keeps_drafts_in_a_folder_made_for_them() {
    let Some((state, account)) = account(465).await else {
        return;
    };
    let id = id();
    for text in ["first", "second"] {
        let form = DraftForm {
            identity_id: "alice".into(),
            raw_mime: mail(&id, "", text).into(),
        };
        let r = save_draft(State(state.clone()), user(), TypedMultipart(form))
            .await
            .into_response();
        assert_eq!(r.status(), StatusCode::OK);
    }
    let drafts = found(&state, &account, "Drafts", &id).await;
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].0.contains("second"));
}

#[tokio::test]
async fn mail_server_gets_an_archive_and_a_trash_when_it_has_none() {
    use super::messages::*;
    let Some((state, account)) = account(1465).await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_micros();
    let (kept, binned) = (format!("archive-{now}@x"), format!("trash-{now}@x"));
    let mut s = crate::imap_client::connect(
        &state.email_sync_manager.servers,
        "localhost",
        1993,
        "alice",
        &account.password,
    )
    .await
    .unwrap();
    for name in ["Archive", "Trash"] {
        // (from a run before)
        let _ = s.delete(name).await;
    }
    for id in [&kept, &binned] {
        s.append("INBOX", None, None, mail(id, "", "x"))
            .await
            .unwrap();
    }
    s.select("INBOX").await.unwrap();
    let mut uid = async |id: &str| {
        let found = s.uid_search(format!("HEADER Message-ID \"<{id}>\"")).await;
        found.unwrap().into_iter().next().unwrap()
    };
    let (kept_uid, binned_uid) = (uid(&kept).await, uid(&binned).await);
    // (what the sync that saving the account started may have listed before they were deleted)
    sqlx::query("DELETE FROM cached_mailboxes WHERE name IN ('Archive', 'Trash')")
        .execute(&state.db)
        .await
        .unwrap();
    let account_id = account.account_id.clone();
    let archive = BulkMoveBody {
        messages: vec![MoveOrArchive {
            account_id: account_id.clone(),
            mailbox: "INBOX".into(),
            uid: kept_uid,
            dest_mailbox: None,
        }],
    };
    bulk_move(State(state.clone()), user(), axum::Json(archive)).await;
    let delete = BulkMessagesBody {
        messages: vec![MessageRef {
            account_id,
            mailbox: "INBOX".into(),
            uid: binned_uid,
        }],
    };
    bulk_delete(State(state.clone()), user(), axum::Json(delete)).await;
    assert_eq!(found(&state, &account, "Archive", &kept).await.len(), 1);
    assert_eq!(found(&state, &account, "Trash", &binned).await.len(), 1);
    assert_eq!(found(&state, &account, "INBOX", &kept).await.len(), 0);
    assert_eq!(found(&state, &account, "INBOX", &binned).await.len(), 0);
}

#[tokio::test]
async fn mail_server_that_refuses_the_password_is_an_error() {
    let Some((state, mut account)) = account(1587).await else {
        return;
    };
    account.password = "wrong".into();
    let to = ["bob@example.org".to_owned()];
    let r = crate::imap_client::send_raw_email(
        &state.email_sync_manager.servers,
        "localhost",
        1587,
        "alice",
        &account.password,
        "alice@example.com",
        &to,
        mail(&id(), "", "x").as_bytes(),
    )
    .await;
    assert!(format!("{:#}", r.unwrap_err()).contains("SMTP send failed"));
}

/// A server that takes the connection and says nothing, as one that waits for TLS on a port asked without: an error
/// after a while, not a mail that is being sent for ever. (The clock goes as fast as nothing happens.)
#[tokio::test(start_paused = true)]
async fn an_smtp_server_that_says_nothing_is_given_up_on() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let r = crate::imap_client::send_raw_email(
        &crate::public_net::ServerPolicy::allowing_loopback(),
        "127.0.0.1",
        port,
        "alice",
        "secret",
        "alice@example.com",
        &["bob@example.org".to_owned()],
        b"Subject: x\r\n\r\nx",
    )
    .await;
    let e = r.unwrap_err();
    assert!(format!("{e:#}").contains("does not answer"), "{e:#}");
}

/// What the cache has of a mailbox, in the order of the list: subject, and whether the source is there.
async fn listed(state: &AppState, mailbox: &str) -> Vec<(String, bool)> {
    sqlx::query_as(
        "SELECT subject, body_idx IS NOT NULL FROM cached_messages WHERE mailbox = ? ORDER BY sent_at DESC, rowid DESC",
    )
    .bind(mailbox)
    .fetch_all(&state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn mail_server_has_its_mails_and_folders_followed() {
    let name = format!("sync{}", chrono::Utc::now().timestamp_micros());
    let Some((state, account)) = account_of(&name, 465).await else {
        return;
    };
    let mgr = &state.email_sync_manager;
    let mut s =
        crate::imap_client::connect(&mgr.servers, "localhost", 1993, &name, &account.password)
            .await
            .unwrap();
    s.create("Projects").await.unwrap();
    s.create("Projects.Old").await.unwrap();
    let dated = |subject: &str, date: &str| {
        format!("From: bob@example.org\r\n{date}Subject: {subject}\r\n\r\nhello\r\n")
    };
    let now = chrono::Utc::now();
    let an_hour_ago = now - chrono::Duration::hours(1);
    let header = |at: chrono::DateTime<chrono::Utc>| format!("Date: {}\r\n", at.to_rfc2822());
    for raw in [
        dated("far ahead", "Date: Fri, 1 Jan 2088 00:00:00 +0000\r\n"),
        dated("no date", ""),
        dated("an hour ago", &header(an_hour_ago)),
    ] {
        s.append("INBOX", None, None, raw).await.unwrap();
    }
    s.append("Projects.Old", None, None, dated("old", ""))
        .await
        .unwrap();
    let id = account.account_id.clone();
    mgr.sync_and_report(&id, None).await.unwrap();

    // neither the one without a date nor the one from the future is out of the order they came in
    let inbox = listed(&state, "INBOX").await;
    let mut subjects: Vec<&str> = inbox.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(subjects.pop(), Some("an hour ago"));
    subjects.sort();
    assert_eq!(subjects, ["far ahead", "no date"]);
    assert!(inbox.iter().all(|(_, source)| *source));
    let flags: Vec<String> = sqlx::query_scalar("SELECT flags FROM cached_messages")
        .fetch_all(&state.db)
        .await
        .unwrap();
    assert!(flags.iter().all(|f| f == "[]"), "{flags:?}");
    assert_eq!(listed(&state, "Projects.Old").await.len(), 1);

    // a folder renamed elsewhere: under its new name only, the files of the old one gone
    let files = crate::email_sync::mailbox_dir(&state.data_dir, account.id(), "Projects.Old");
    assert!(files.exists());
    s.rename("Projects.Old", "Projects.New").await.unwrap();
    mgr.sync_and_report(&id, None).await.unwrap();
    let mut names = email_db::mailbox_names(&state.db, &id).await.unwrap();
    names.sort();
    assert_eq!(names, ["INBOX", "Projects", "Projects.New"]);
    assert!(listed(&state, "Projects.Old").await.is_empty() && !files.exists());
    assert_eq!(listed(&state, "Projects.New").await.len(), 1);

    // a move into a folder that is not there: the server refuses, the mail stays
    let uid: u32 = sqlx::query_scalar(
        "SELECT uid FROM cached_messages WHERE mailbox = 'INBOX' AND subject = 'no date'",
    )
    .fetch_one(&state.db)
    .await
    .unwrap();
    let r = super::messages::move_message(
        State(state.clone()),
        user(),
        axum::Json(super::messages::MoveMessageBody {
            account_id: id.clone(),
            mailbox: "INBOX".into(),
            uid,
            dest_mailbox: "Nowhere".into(),
        }),
    )
    .await
    .into_response();
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(listed(&state, "INBOX").await.len(), 3);
}

/// Mails that come in quick succession, as the connection that waits for them (IDLE) hears of them: each is there at
/// once, not with the next sync minutes later, and is announced once, though two syncs run at the same time.
#[tokio::test]
async fn mail_server_announces_each_new_mail_once_and_soon() {
    let name = format!("idle{}", chrono::Utc::now().timestamp_micros());
    let Some((state, account)) = account_of(&name, 465).await else {
        return;
    };
    let mgr = &state.email_sync_manager;
    mgr.sync_and_report(&account.account_id, None)
        .await
        .unwrap();
    let mut told = state.sse_broadcaster.subscribe(USER);
    mgr.ensure_task_for(&account.account_id);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let mut s =
        crate::imap_client::connect(&mgr.servers, "localhost", 1993, &name, &account.password)
            .await
            .unwrap();
    for n in 0..8 {
        s.append("INBOX", None, None, mail(&format!("{n}@x"), "", "x"))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(70 * n)).await;
    }
    mgr.trigger(
        &account.account_id,
        crate::email_sync::EmailSyncTrigger::Full,
    );
    let mut new = Vec::new();
    let wait = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
    while let Ok(Ok(message)) = tokio::time::timeout_at(wait, told.recv()).await {
        if let crate::sse::SseMessage::NewEmail { uid, .. } = message {
            new.push(uid);
        }
    }
    new.sort();
    assert_eq!(new, (1..=8).collect::<Vec<u32>>());
    assert!(
        listed(&state, "INBOX")
            .await
            .iter()
            .all(|(_, source)| *source)
    );
}
