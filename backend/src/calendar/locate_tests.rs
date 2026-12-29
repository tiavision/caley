use super::*;
use crate::db::CalDavAccountId;
use crate::jmap::api_tests::{USER, app_state, user};
use chrono::Utc;
use serde_json::Value;

pub const CAL: &str = "/cal/";
pub const OTHER: &str = "/other/";

pub async fn account(state: &AppState, owner: &str, id: &str) {
    db::ensure_user(&state.db, owner, None).await.unwrap();
    sqlx::query(
        "INSERT INTO caldav_accounts (account_id, user_id, caldav_base_url, caldav_username, caldav_password)
         VALUES (?, ?, 'http://127.0.0.1:1/', 'me', '')",
    )
    .bind(id)
    .bind(owner)
    .execute(&state.db)
    .await
    .unwrap();
    for href in [CAL, OTHER] {
        db::upsert_cached_calendar(
            &state.db,
            id,
            href,
            "Calendar",
            None,
            crate::caldav::Components {
                events: true,
                tasks: false,
            },
        )
        .await
        .unwrap();
    }
}

pub async fn put(state: &AppState, account: &str, calendar: &str, uid: &str, lines: &str) {
    let raw = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    db::upsert_cached_event_raw(
        &state.db,
        CalDavAccountId::internal(account),
        calendar,
        &format!("{calendar}{uid}.ics"),
        "e",
        &raw,
        &state.search_mode,
    )
    .await
    .unwrap();
}

async fn locate(state: &AppState, uid: &str, on: Option<&str>) -> (StatusCode, Value) {
    let resp = locate_event(
        State(state.clone()),
        user(),
        Query(LocateEventQuery {
            uid: uid.into(),
            on: on.map(|d| d.parse().unwrap()),
            tz: Some(chrono_tz::UTC),
        }),
    )
    .await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn an_event_is_found_where_it_is_now() {
    let state = app_state().await;
    account(&state, USER, "a").await;
    put(
        &state,
        "a",
        CAL,
        "one",
        "SUMMARY:Review\r\nDTSTART:20200310T100000Z\r\nDTEND:20200310T110000Z",
    )
    .await;
    // the day in the link is the one it was on when the link was made
    for on in [None, Some("2020-03-10"), Some("2020-01-01")] {
        let (status, ev) = locate(&state, "one", on).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ev["start_date"], "2020-03-10");
        assert_eq!(ev["calendar_href"], CAL);
    }
    assert_eq!(locate(&state, "none", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(locate(&state, "", None).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_recurring_event_opens_on_the_day_named_or_next() {
    let state = app_state().await;
    account(&state, USER, "a").await;
    put(
        &state,
        "a",
        CAL,
        "daily",
        "SUMMARY:Standup\r\nDTSTART:20200101T090000Z\r\nDTEND:20200101T091500Z\r\nRRULE:FREQ=DAILY",
    )
    .await;
    put(
        &state,
        "a",
        CAL,
        "over",
        "SUMMARY:Course\r\nDTSTART:20200101T090000Z\r\nDTEND:20200101T100000Z\r\nRRULE:FREQ=WEEKLY;COUNT=3",
    )
    .await;
    let (_, ev) = locate(&state, "daily", Some("2021-05-04")).await;
    assert_eq!(ev["start_date"], "2021-05-04");
    let before = Utc::now().date_naive().to_string();
    let (_, ev) = locate(&state, "daily", None).await;
    let after = Utc::now().date_naive().to_string();
    let day = ev["start_date"].as_str().unwrap();
    assert!(day == before || day == after, "{day}");
    // long over: named by its day, or the event as it began
    let (_, ev) = locate(&state, "over", Some("2020-01-08")).await;
    assert_eq!(ev["start_date"], "2020-01-08");
    let (_, ev) = locate(&state, "over", None).await;
    assert_eq!(ev["start_date"], "2020-01-01");
}

#[tokio::test]
async fn a_calendar_that_is_shown_goes_first_and_other_users_events_are_not_found() {
    let state = app_state().await;
    account(&state, USER, "a").await;
    account(&state, "someone", "b").await;
    let lines = "SUMMARY:Party\r\nDTSTART:20200310T100000Z\r\nDTEND:20200310T110000Z";
    put(&state, "a", CAL, "party", lines).await;
    put(&state, "a", OTHER, "party", lines).await;
    put(&state, "b", CAL, "secret", lines).await;
    db::deactivate_calendar(
        &state.db,
        CalDavAccountId::internal("a"),
        CAL,
        &state.encryption_key,
    )
    .await
    .unwrap();
    assert_eq!(
        locate(&state, "party", None).await.1["calendar_href"],
        OTHER
    );
    assert_eq!(
        locate(&state, "secret", None).await.0,
        StatusCode::NOT_FOUND
    );
}
