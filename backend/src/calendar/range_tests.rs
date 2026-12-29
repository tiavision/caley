//! The ranges `/events` and `/calendar` take: bounded before anything is read, and dates at chrono's edges
//! refused rather than a panic.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum_extra::extract::Query;
use chrono::{Datelike as _, NaiveDate};
use serde_json::Value;

use super::{EventsQuery, Month, MonthQuery, list_calendar, list_events};
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::{AppState, CurrentUser};

fn user() -> CurrentUser {
    CurrentUser {
        user_id: USER.into(),
        display_name: None,
    }
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

async fn events(state: &AppState, start: NaiveDate, end: NaiveDate) -> Response {
    list_events(
        State(state.clone()),
        user(),
        Query(EventsQuery {
            start: Some(start),
            end: Some(end),
            tz: None,
        }),
    )
    .await
}

async fn month(state: &AppState, first: NaiveDate) -> Response {
    list_calendar(
        State(state.clone()),
        user(),
        Query(MonthQuery {
            month: Some(Month(first)),
            tz: None,
        }),
    )
    .await
}

async fn json(resp: Response) -> Value {
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn days(state: &AppState, start: NaiveDate, end: NaiveDate) -> usize {
    let resp = events(state, start, end).await;
    assert_eq!(resp.status(), StatusCode::OK);
    json(resp).await.as_array().unwrap().len()
}

#[tokio::test]
async fn the_pages_ranges_answer_one_entry_per_day() {
    let state = app_state().await;
    // a day, a week, a month grid (six weeks), a leap year
    assert_eq!(days(&state, day(2026, 12, 7), day(2026, 12, 7)).await, 1);
    assert_eq!(days(&state, day(2026, 12, 7), day(2026, 12, 13)).await, 7);
    assert_eq!(days(&state, day(2026, 11, 30), day(2027, 1, 10)).await, 42);
    assert_eq!(days(&state, day(2028, 1, 1), day(2028, 12, 31)).await, 366);
}

#[tokio::test]
async fn a_range_too_long_or_reversed_is_a_400() {
    let state = app_state().await;
    let started = std::time::Instant::now();
    for (start, end) in [
        (day(1, 1, 1), day(9999, 12, 31)),
        (NaiveDate::MIN, NaiveDate::MAX),
        // 367 days
        (day(2026, 1, 1), day(2027, 1, 2)),
        (day(2026, 12, 7), day(2026, 12, 6)),
        (NaiveDate::MAX, NaiveDate::MIN),
    ] {
        let resp = events(&state, start, end).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{start} to {end}");
        assert!(json(resp).await["error"].is_string());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[tokio::test]
async fn dates_at_chronos_edges_are_a_400() {
    let state = app_state().await;
    for (start, end) in [
        (NaiveDate::MAX, NaiveDate::MAX),
        (NaiveDate::MIN, NaiveDate::MIN),
    ] {
        let resp = events(&state, start, end).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{start} to {end}");
    }
    for first in [
        day(NaiveDate::MAX.year(), 12, 1),
        day(NaiveDate::MIN.year(), 1, 1),
    ] {
        let resp = month(&state, first).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{first}");
        assert!(json(resp).await["error"].is_string());
    }
}

#[tokio::test]
async fn a_month_answers_its_grid() {
    let state = app_state().await;
    // December 2026 begins on a Tuesday: five weeks
    let resp = month(&state, day(2026, 12, 1)).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let grid = json(resp).await;
    assert_eq!(grid["days"].as_array().unwrap().len(), 35);
    assert_eq!(grid["prev_month"], "2026-11");
    assert_eq!(grid["next_month"], "2027-01");
    // and January 2026 the year before
    let grid = json(month(&state, day(2026, 1, 1)).await).await;
    assert_eq!(grid["prev_month"], "2025-12");
    assert_eq!(grid["days"][0]["date_str"], "2025-12-29");
}
