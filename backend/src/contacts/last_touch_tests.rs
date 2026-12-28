use chrono::TimeDelta;
use serde_json::{Value, json};

use super::*;
use crate::calendar::locate::tests::{CAL, account, put};
use crate::db::CalDavAccountId;
use crate::jmap::api_tests::{USER, app_state, user};

const MALLORY: &str = "auth0|mallory";

async fn contact(state: &AppState, account: &str, uid: &str, emails: Value) {
    db::upsert_contact(
        &state.db,
        CalDavAccountId::internal(account),
        "/book/",
        uid,
        "e",
        &format!("/book/{uid}.vcf"),
        "",
        uid,
        &emails.to_string(),
        "[]",
        "[]",
        "",
        false,
        None,
    )
    .await
    .unwrap();
}

async fn mail(state: &AppState, account: &str, mailbox: &str, uid: i64, addr: &str, days: i64) {
    let at = (Utc::now() + TimeDelta::days(days)).timestamp();
    sqlx::query(
        "INSERT INTO cached_messages (account_id, mailbox, uid, sent_at) VALUES (?, ?, ?, ?)",
    )
    .bind(account)
    .bind(mailbox)
    .bind(uid)
    .bind(at)
    .execute(&state.db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO message_addresses (account_id, mailbox, uid, field, addr) VALUES (?, ?, ?, 'to', ?)")
        .bind(account)
        .bind(mailbox)
        .bind(uid)
        .bind(addr)
        .execute(&state.db)
        .await
        .unwrap();
}

async fn mail_account(state: &AppState, owner: &str, id: &str) {
    sqlx::query(
        "INSERT INTO imap_accounts (account_id, user_id, display_name, host, port, username, password)
         VALUES (?, ?, 'x', '127.0.0.1', 1, 'me', '')",
    )
    .bind(id)
    .bind(owner)
    .execute(&state.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_latest_mail_or_event_with_each_address() {
    let state = app_state().await;
    account(&state, USER, "a").await;
    account(&state, MALLORY, "m").await;
    mail_account(&state, USER, "mail").await;
    mail_account(&state, MALLORY, "theirs").await;
    for name in ["ann", "ben", "cat", "dan", "eve", "fay"] {
        contact(
            &state,
            "a",
            name,
            json!([{ "value": format!("{name}@X.org"), "type_label": "work" }]),
        )
        .await;
    }

    // a mail each; only the latest counts, and none in junk, trash or drafts or with a date to come
    mail(&state, "mail", "INBOX", 1, "ann@x.org", -40).await;
    mail(&state, "mail", "Sent", 1, "ann@x.org", -5).await;
    mail(&state, "mail", "Junk", 1, "ann@x.org", -1).await;
    mail(&state, "mail", "Drafts", 1, "ann@x.org", 0).await;
    mail(&state, "mail", "INBOX", 2, "ann@x.org", 30).await;
    mail(&state, "mail", "INBOX", 3, "ben@x.org", -90).await;
    mail(&state, "mail", "INBOX", 4, "stranger@x.org", -2).await;
    mail(&state, "theirs", "INBOX", 1, "eve@x.org", -2).await;

    let on = |days: i64| {
        let day = (Utc::now().date_naive() + TimeDelta::days(days)).format("%Y%m%d");
        format!("DTSTART:{day}T100000Z\r\nDTEND:{day}T110000Z\r\nSUMMARY:x")
    };
    let guest = |name: &str| format!("ATTENDEE;CN=x:mailto:{name}@x.org");
    for (account, uid, lines) in [
        ("a", "met", format!("{}\r\n{}", on(-10), guest("ben"))),
        ("a", "to-come", format!("{}\r\n{}", on(3), guest("dan"))),
        (
            "a",
            "weekly",
            format!("{}\r\nRRULE:FREQ=WEEKLY\r\n{}", on(-702), guest("cat")),
        ),
        (
            "a",
            "over",
            format!(
                "{}\r\nRRULE:FREQ=DAILY;COUNT=3\r\n{}",
                on(-900),
                guest("fay")
            ),
        ),
        ("m", "theirs", format!("{}\r\n{}", on(-1), guest("eve"))),
    ] {
        put(&state, account, CAL, uid, &lines).await;
    }

    let resp = last_touch(
        State(state.clone()),
        user(),
        Query(LastTouchQuery {
            tz: Some(chrono_tz::UTC),
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let ago = |days: i64| (Utc::now().date_naive() - TimeDelta::days(days)).to_string();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!([
            { "email": "ann@x.org", "day": ago(5) },
            { "email": "ben@x.org", "day": ago(10) },
            // (702 = 100 weeks and 2 days)
            { "email": "cat@x.org", "day": ago(2) },
            // over for longer than is looked back: the day it began
            { "email": "fay@x.org", "day": ago(900) },
        ])
    );
}
