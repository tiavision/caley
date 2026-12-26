//! The task cache and routes: storage by the sync, the smart lists, the calendar's days, order and board, and
//! conditional writes against a local CalDAV server (`If-Match`, a 412 applied again to a fresh copy).

use std::sync::{Arc, Mutex};

use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum_extra::extract::Query;
use chrono::{NaiveDate, TimeDelta, Utc};
use serde_json::Value;

use super::*;
use crate::caldav::Components;
use crate::db::CalDavAccountId;
use crate::jmap::api_tests::{USER, app_state};
use crate::search::SearchMode;

const LIST: &str = "/tasks/";

fn user() -> CurrentUser {
    CurrentUser {
        user_id: USER.into(),
        display_name: None,
    }
}

fn vtodo(uid: &str, lines: &[&str]) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\nBEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\n{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        lines.join("\r\n")
    )
}

fn d(date: NaiveDate) -> String {
    date.format("%Y%m%d").to_string()
}

/// A demo-mode state (writes go to the cache only) with an account and its task list.
async fn demo_state() -> (AppState, String) {
    let mut state = app_state().await;
    state.demo_mode = true;
    let account = account(&state, "http://127.0.0.1:1").await;
    (state, account)
}

async fn account(state: &AppState, base: &str) -> String {
    let account = db::upsert_caldav_account(
        &state.db,
        USER,
        None,
        None,
        &db::UserSettings {
            caldav_base_url: format!("{base}/"),
            caldav_username: "u".into(),
            caldav_password: "p".into(),
        },
        &state.encryption_key,
    )
    .await
    .unwrap();
    db::upsert_cached_calendar(
        &state.db,
        &account,
        LIST,
        "Chores",
        Some("#123456"),
        Components::TASKS,
    )
    .await
    .unwrap();
    account
}

async fn put(state: &AppState, account: &str, uid: &str, lines: &[&str]) -> String {
    let href = format!("{LIST}{uid}.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(account),
        LIST,
        &href,
        "v1",
        &vtodo(uid, lines),
    )
    .await
    .unwrap()
    .unwrap();
    format!("{account}|{href}")
}

async fn json(resp: Response) -> Value {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

fn summaries(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| t["summary"].as_str().unwrap().to_owned())
        .collect()
}

async fn list(state: &AppState, smart: Option<SmartList>, list: Option<String>) -> Value {
    json(
        list_tasks(
            State(state.clone()),
            user(),
            Query(TasksQuery {
                list,
                smart,
                completed: None,
                mid: None,
                uid: None,
                tz: Some(chrono_tz::UTC),
            }),
        )
        .await,
    )
    .await
}

// ── order ─────────────────────────────────────────────────────────────────────

#[test]
fn a_moved_task_alone_gets_a_value_between_its_neighbours() {
    // the third moved to the front
    assert_eq!(
        plan_order(&[Some(3072), Some(1024), Some(2048)], &[]),
        [Some(0), None, None]
    );
    // ambiguous: the run 2048, 3072 is kept, 1024 goes between them
    assert_eq!(
        plan_order(&[Some(2048), Some(1024), Some(3072)], &[]),
        [None, Some(2560), None]
    );
    // tasks without a value get one, the others keep theirs
    assert_eq!(
        plan_order(&[Some(1024), None, Some(2048)], &[]),
        [None, Some(1536), None]
    );
    assert_eq!(plan_order(&[None, None], &[]), [Some(0), Some(1024)]);
    assert_eq!(plan_order(&[], &[]), Vec::<Option<i64>>::new());
}

#[test]
fn no_gap_renumbers_the_list() {
    assert_eq!(
        plan_order(&[Some(2), Some(1), Some(3)], &[]),
        [Some(1024), Some(2048), Some(3072)]
    );
    // values already right are not written again
    assert_eq!(
        plan_order(&[Some(1024), Some(3), Some(2)], &[]),
        [None, Some(2048), Some(3072)]
    );
}

/// Read-only tasks (`locked`) are never given a value: the writable ones are placed around them.
#[test]
fn read_only_neighbours_keep_their_values() {
    // a writable task moved to the front, past a read-only one
    assert_eq!(
        plan_order(&[Some(3072), Some(1024), Some(2048)], &[false, true, false]),
        [Some(0), None, None]
    );
    // the plain run (2048, 3072) would move the read-only task: the run keeps it, the writable one moves
    assert_eq!(
        plan_order(&[Some(2048), Some(1024), Some(3072)], &[false, true, false]),
        [Some(0), None, None]
    );
    // no gap: only the writable tasks between the two read-only ones are renumbered
    assert_eq!(
        plan_order(
            &[Some(5), Some(0), Some(2), Some(1), Some(3), Some(9)],
            &[false, true, false, false, true, false]
        ),
        [Some(-1024), None, Some(1), Some(2), None, None]
    );
    // no room at all between two read-only tasks: the nearest value, the lower one's (shown by date among equals)
    assert_eq!(
        plan_order(&[Some(1), Some(5000), Some(2)], &[true, false, true]),
        [None, Some(1), None]
    );
    // read-only tasks out of order among themselves keep their values; a read-only task without one keeps none
    assert_eq!(
        plan_order(
            &[Some(2048), Some(1024), Some(4096), None],
            &[true, true, false, true]
        ),
        [None, None, None, None]
    );
    // nothing locked: as before
    assert_eq!(
        plan_order(&[Some(2), Some(1), Some(3)], &[false; 3]),
        [Some(1024), Some(2048), Some(3072)]
    );
}

#[test]
fn the_task_moved_is_found() {
    assert_eq!(moved_items(&[0, 1, 2]), Vec::<usize>::new());
    // two neighbours swapped: either
    assert_eq!(moved_items(&[0, 2, 1]), [1, 2]);
    // the last one now first (it was at the end)
    assert_eq!(moved_items(&[1, 2, 3, 0]), [0]);
    // the first one now last
    assert_eq!(moved_items(&[3, 0, 1, 2]), [3]);
    // two moves: none
    assert_eq!(moved_items(&[1, 0, 3, 2]), Vec::<usize>::new());
}

/// A smart list's board mixing a read-only list: a writable card moved past a read-only one is placed around it; a
/// read-only card moved is refused.
#[tokio::test]
async fn a_board_with_read_only_cards() {
    let (state, account) = demo_state().await;
    const RO: &str = "/ro/";
    db::upsert_cached_calendar(&state.db, &account, RO, "Shared", None, Components::TASKS)
        .await
        .unwrap();
    db::set_calendar_read_only(&state.db, CalDavAccountId::internal(&account), RO, true)
        .await
        .unwrap();
    let w1 = put(
        &state,
        &account,
        "w1",
        &["SUMMARY:W1", "X-APPLE-SORT-ORDER:1024"],
    )
    .await;
    let w2 = put(
        &state,
        &account,
        "w2",
        &["SUMMARY:W2", "X-APPLE-SORT-ORDER:3072"],
    )
    .await;
    let w3 = put(
        &state,
        &account,
        "w3",
        &["SUMMARY:W3", "X-APPLE-SORT-ORDER:4096"],
    )
    .await;
    let ro_href = format!("{RO}r.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        RO,
        &ro_href,
        "v1",
        &vtodo("r", &["SUMMARY:R", "X-APPLE-SORT-ORDER:2048"]),
    )
    .await
    .unwrap()
    .unwrap();
    let r = format!("{account}|{ro_href}");
    let board = |order: Vec<String>| {
        let state = state.clone();
        async move {
            board_tasks(
                State(state),
                user(),
                Query(TzQuery { tz: None }),
                Json(TaskBoardBody {
                    group: TaskStatusJson::NeedsAction,
                    order,
                }),
            )
            .await
        }
    };
    let stored_r = || async {
        db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &ro_href)
            .await
            .unwrap()
            .unwrap()
            .raw_ical
    };
    let before = stored_r().await;

    // W2 above R (shown W1 R W2 W3): W2 alone written, between W1 and R; the answer is the whole column
    let changed = json(board(vec![w1.clone(), w2.clone(), r.clone(), w3.clone()]).await).await;
    assert_eq!(summaries(&changed), ["W1", "W2", "R", "W3"]);
    assert_eq!(changed[1]["sort_order"], 1536);
    assert_eq!(changed[2]["sort_order"], 2048);
    assert_eq!(stored_r().await, before);

    // R dragged to the top (shown W1 W2 R W3): refused, nothing written
    let resp = board(vec![r.clone(), w1.clone(), w2.clone(), w3.clone()]).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(stored_r().await, before);
}

// ── storage by the sync ───────────────────────────────────────────────────────

#[tokio::test]
async fn the_sync_stores_tasks_and_removes_them() {
    let (state, account) = demo_state().await;
    let mode = SearchMode::Default;
    let event = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:ev\r\nDTSTART:20260105T100000Z\r\nSUMMARY:E\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let objects = vec![
        (
            format!("{LIST}a.ics"),
            "1".to_owned(),
            vtodo("a", &["SUMMARY:A"]),
        ),
        (format!("{LIST}ev.ics"), "1".to_owned(), event.to_owned()),
    ];
    let takes =
        db::replace_calendar_events(&state.db, &account, LIST, objects, None, Some("t1"), &mode)
            .await
            .unwrap();
    assert!(takes);
    assert_eq!(summaries(&list(&state, None, None).await), ["A"]);

    // changed: a new task, `a` changed; then deleted
    let changed = vec![
        (
            format!("{LIST}a.ics"),
            "2".to_owned(),
            vtodo("a", &["SUMMARY:A2"]),
        ),
        (
            format!("{LIST}b.ics"),
            "1".to_owned(),
            vtodo("b", &["SUMMARY:B"]),
        ),
    ];
    let result = db::apply_incremental_sync(
        &state.db,
        &account,
        LIST,
        changed,
        vec![],
        "t2",
        None,
        &mode,
    )
    .await
    .unwrap();
    assert_eq!(result.tasks_changed.len(), 2);
    assert_eq!(summaries(&list(&state, None, None).await), ["A2", "B"]);
    let result = db::apply_incremental_sync(
        &state.db,
        &account,
        LIST,
        vec![],
        vec![format!("{LIST}a.ics")],
        "t3",
        None,
        &mode,
    )
    .await
    .unwrap();
    assert_eq!(
        result
            .tasks_deleted
            .iter()
            .map(|t| t.uid.as_str())
            .collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(summaries(&list(&state, None, None).await), ["B"]);

    // a full refresh replaces them
    let objects = vec![(
        format!("{LIST}c.ics"),
        "1".to_owned(),
        vtodo("c", &["SUMMARY:C"]),
    )];
    db::replace_calendar_events(&state.db, &account, LIST, objects, None, None, &mode)
        .await
        .unwrap();
    assert_eq!(summaries(&list(&state, None, None).await), ["C"]);
}

#[tokio::test]
async fn a_collection_without_tasks_stores_none() {
    let (state, account) = demo_state().await;
    db::upsert_cached_calendar(
        &state.db,
        &account,
        "/cal/",
        "Cal",
        None,
        Components::EVENTS,
    )
    .await
    .unwrap();
    let objects = vec![(
        "/cal/a.ics".to_owned(),
        "1".to_owned(),
        vtodo("a", &["SUMMARY:A"]),
    )];
    let takes = db::replace_calendar_events(
        &state.db,
        &account,
        "/cal/",
        objects.clone(),
        None,
        None,
        &SearchMode::Default,
    )
    .await
    .unwrap();
    assert!(!takes);
    let result = db::apply_incremental_sync(
        &state.db,
        &account,
        "/cal/",
        objects,
        vec![],
        "t",
        None,
        &SearchMode::Default,
    )
    .await
    .unwrap();
    assert!(result.tasks_changed.is_empty());
    assert!(
        db::task_db::user_tasks(&state.db, USER)
            .await
            .unwrap()
            .is_empty()
    );
}

/// Collections synced before tasks were cached kept no VTODO: the migration forgets their sync state, so the next
/// sync is a full fetch (which stores the tasks); collections without tasks keep theirs.
#[tokio::test]
async fn the_upgrade_fetches_task_collections_again() {
    let (state, account) = demo_state().await;
    db::upsert_cached_calendar(
        &state.db,
        &account,
        "/cal/",
        "Cal",
        None,
        Components::EVENTS,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE cached_calendars SET ctag = 'c1', sync_token = 't1'")
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/0040_refetch_task_collections.sql"
    ))
    .execute(&state.db)
    .await
    .unwrap();
    assert_eq!(
        db::get_calendar_sync_state(&state.db, &account, LIST)
            .await
            .unwrap(),
        (None, None)
    );
    assert_eq!(
        db::get_calendar_sync_state(&state.db, &account, "/cal/")
            .await
            .unwrap(),
        (Some("c1".to_owned()), Some("t1".to_owned()))
    );
}

// ── lists ─────────────────────────────────────────────────────────────────────

/// A list without a manual order (no X-APPLE-SORT-ORDER, as other apps leave it): tasks without a date are
/// in the order they were made in, not by title, so tasks added one after another stay in that order.
#[tokio::test]
async fn a_list_without_sort_orders_keeps_the_order_tasks_were_made_in() {
    let (state, account) = demo_state().await;
    for (uid, summary, created) in [
        ("w", "Write report", "20261201T191633Z"),
        ("c", "Call the bank", "20261201T191634Z"),
        ("p", "Plan trip", "20261201T191635Z"),
    ] {
        put(
            &state,
            &account,
            uid,
            &[&format!("SUMMARY:{summary}"), &format!("CREATED:{created}")],
        )
        .await;
    }
    put(
        &state,
        &account,
        "dated",
        &["SUMMARY:Dated", "DUE;VALUE=DATE:20261205"],
    )
    .await;
    assert_eq!(
        summaries(&list(&state, None, Some(format!("{account}|{LIST}"))).await),
        ["Dated", "Write report", "Call the bank", "Plan trip"]
    );
}

#[tokio::test]
async fn smart_lists() {
    let (state, account) = demo_state().await;
    let today = Utc::now().date_naive();
    let day = |n: i64| d(today + TimeDelta::days(n));
    put(
        &state,
        &account,
        "late",
        &["SUMMARY:Late", &format!("DUE;VALUE=DATE:{}", day(-2))],
    )
    .await;
    put(
        &state,
        &account,
        "now",
        &[
            "SUMMARY:Now",
            &format!("DUE:{}T235900Z", day(0)),
            "PRIORITY:1",
        ],
    )
    .await;
    put(
        &state,
        &account,
        "begun",
        &["SUMMARY:Begun", &format!("DTSTART;VALUE=DATE:{}", day(-1))],
    )
    .await;
    put(
        &state,
        &account,
        "later",
        &[
            "SUMMARY:Later",
            &format!("DUE;VALUE=DATE:{}", day(4)),
            "PRIORITY:3",
        ],
    )
    .await;
    put(
        &state,
        &account,
        "someday",
        &["SUMMARY:Someday", "PRIORITY:9"],
    )
    .await;
    put(
        &state,
        &account,
        "done",
        &[
            "SUMMARY:Done",
            "STATUS:COMPLETED",
            &format!("COMPLETED:{}T100000Z", day(-1)),
            &format!("DUE;VALUE=DATE:{}", day(-5)),
        ],
    )
    .await;
    put(
        &state,
        &account,
        "done2",
        &[
            "SUMMARY:Done2",
            "STATUS:COMPLETED",
            &format!("COMPLETED:{}T100000Z", day(0)),
        ],
    )
    .await;
    put(
        &state,
        &account,
        "gone",
        &["SUMMARY:Gone", "STATUS:CANCELLED", "PRIORITY:1"],
    )
    .await;

    let today_list = list(&state, Some(SmartList::Today), None).await;
    assert_eq!(summaries(&today_list), ["Late", "Begun", "Now"]);
    assert_eq!(today_list[0]["days_late"], 2);
    assert_eq!(today_list[0]["color"], "#123456");
    assert_eq!(today_list[0]["list_name"], "Chores");
    assert_eq!(today_list[0]["key"], format!("{account}|{LIST}late.ics"));
    assert_eq!(
        summaries(&list(&state, Some(SmartList::Scheduled), None).await),
        ["Late", "Begun", "Now", "Later"]
    );
    assert_eq!(
        summaries(&list(&state, Some(SmartList::Important), None).await),
        ["Now", "Later"]
    );
    assert_eq!(
        summaries(&list(&state, Some(SmartList::Completed), None).await),
        ["Done2", "Done"]
    );

    // a real list: its open tasks; with `completed`, the done ones after them
    let key = format!("{account}|{LIST}");
    assert_eq!(
        list(&state, None, Some(key.clone()))
            .await
            .as_array()
            .unwrap()
            .len(),
        5
    );
    let all = json(
        list_tasks(
            State(state.clone()),
            user(),
            Query(TasksQuery {
                list: Some(key),
                smart: None,
                completed: Some(true),
                mid: None,
                uid: None,
                tz: None,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(all.as_array().unwrap().len(), 8);
    assert_eq!(all[7]["status"], "cancelled");

    // another user's list, or a hidden one
    let resp = list_tasks(
        State(state.clone()),
        user(),
        Query(TasksQuery {
            list: Some("someone|/tasks/".into()),
            smart: None,
            completed: None,
            mid: None,
            uid: None,
            tz: None,
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    db::deactivate_calendar(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &state.encryption_key,
    )
    .await
    .unwrap();
    assert!(
        list(&state, None, None)
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn days_place_overdue_on_today_and_completed_on_their_day() {
    let (state, account) = demo_state().await;
    // UTC+14: an instant's day there is often not its UTC day
    let tz: chrono_tz::Tz = "Pacific/Kiritimati".parse().unwrap();
    let today = Utc::now().with_timezone(&tz).date_naive();
    let day = |n: i64| d(today + TimeDelta::days(n));
    put(
        &state,
        &account,
        "late",
        &["SUMMARY:Late", &format!("DUE;VALUE=DATE:{}", day(-2))],
    )
    .await;
    // 12:00 UTC is 02:00 the next day at UTC+14
    put(
        &state,
        &account,
        "timed",
        &["SUMMARY:Timed", &format!("DUE:{}T120000Z", day(2))],
    )
    .await;
    // floating: its own wall clock, whatever the zone
    put(
        &state,
        &account,
        "floating",
        &["SUMMARY:Floating", &format!("DUE:{}T230000", day(2))],
    )
    .await;
    put(
        &state,
        &account,
        "date",
        &["SUMMARY:Date", &format!("DUE;VALUE=DATE:{}", day(2))],
    )
    .await;
    put(
        &state,
        &account,
        "start",
        &["SUMMARY:Start", &format!("DTSTART;VALUE=DATE:{}", day(4))],
    )
    .await;
    put(&state, &account, "nodate", &["SUMMARY:No date"]).await;
    // completed at 12:00 UTC two days ago: one day ago at UTC+14
    put(
        &state,
        &account,
        "done",
        &[
            "SUMMARY:Done",
            "STATUS:COMPLETED",
            &format!("COMPLETED:{}T120000Z", day(-2)),
            &format!("DUE;VALUE=DATE:{}", day(3)),
        ],
    )
    .await;
    put(
        &state,
        &account,
        "cancelled",
        &[
            "SUMMARY:Cancelled",
            "STATUS:CANCELLED",
            &format!("DUE;VALUE=DATE:{}", day(1)),
        ],
    )
    .await;

    let days = json(
        list_task_days(
            State(state.clone()),
            user(),
            Query(TaskDaysQuery {
                start: Some(today - TimeDelta::days(1)),
                end: Some(today + TimeDelta::days(5)),
                tz: Some(tz),
            }),
        )
        .await,
    )
    .await;
    let days = days.as_array().unwrap();
    assert_eq!(days.len(), 7);
    let on = |n: usize| summaries(&days[n]["tasks"]);
    // index 0 is yesterday
    assert_eq!(on(0), ["Done"]);
    assert_eq!(on(1), ["Late"]);
    assert_eq!(days[1]["is_today"], true);
    assert_eq!(days[1]["tasks"][0]["days_late"], 2);
    assert!(on(2).is_empty());
    // dates first, then times
    assert_eq!(on(3), ["Date", "Floating"]);
    assert_eq!(on(4), ["Timed"]);
    assert_eq!(days[4]["tasks"][0]["due"]["time"], "02:00");
    assert_eq!(days[4]["tasks"][0]["due"]["tz"], "Pacific/Kiritimati");
    assert_eq!(days[3]["tasks"][1]["due"]["tz"], Value::Null);
    assert_eq!(on(5), ["Start"]);
    assert!(on(6).is_empty());
}

// ── writes (demo mode: the cache only) ────────────────────────────────────────

async fn save(state: &AppState, body: Value) -> Response {
    save_task(
        State(state.clone()),
        user(),
        Query(TzQuery { tz: None }),
        Json(serde_json::from_value(body).unwrap()),
    )
    .await
}

#[tokio::test]
async fn create_change_complete_and_delete() {
    let (state, account) = demo_state().await;
    put(
        &state,
        &account,
        "first",
        &["SUMMARY:First", "X-APPLE-SORT-ORDER:5000"],
    )
    .await;
    let task = json(
        save(
            &state,
            serde_json::json!({
                "account_id": account, "calendar_href": LIST, "summary": "New",
                "due": { "date": "2026-12-24", "time": "17:00", "tz": "Europe/Berlin" }, "priority": 1,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(task["summary"], "New");
    assert_eq!(task["priority"], 1);
    // shown in UTC: 16:00
    assert_eq!(task["due"]["time"], "16:00");
    // at the list's end
    assert_eq!(task["sort_order"], 5000 + 1024);
    let href = task["href"].as_str().unwrap().to_owned();
    assert!(href.starts_with(LIST));

    let task = json(
        save(
            &state,
            serde_json::json!({ "account_id": account, "href": href, "due": null, "categories": ["x"] }),
        )
        .await,
    )
    .await;
    assert_eq!(task["due"], Value::Null);
    assert_eq!(task["summary"], "New");
    assert_eq!(task["categories"], serde_json::json!(["x"]));

    // an empty summary, an unknown zone
    for body in [
        serde_json::json!({ "account_id": account, "href": href, "summary": " " }),
        serde_json::json!({ "account_id": account, "href": href, "due": { "date": "2026-12-24", "time": "17:00", "tz": "Mars/Base" } }),
    ] {
        assert_eq!(save(&state, body).await.status(), StatusCode::BAD_REQUEST);
    }

    let task = json(
        set_task_status(
            State(state.clone()),
            user(),
            Query(TzQuery { tz: None }),
            Json(TaskStatusBody {
                account_id: account.clone(),
                href: href.clone(),
                status: TaskStatusJson::Completed,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(task["status"], "completed");
    assert_eq!(task["percent"], 100);
    assert!(task["completed"].is_string());

    let resp = delete_task(
        State(state.clone()),
        user(),
        Query(TaskRefQuery {
            account_id: account.clone(),
            href: href.clone(),
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(summaries(&list(&state, None, None).await), ["First"]);
}

/// A smart board: a read-only card without a sort order dragged above a writable one without one. Nothing needs a
/// value (the writable card is the one out of place, and stays without one), so nothing is written; the answer is
/// the whole column as it is, the read-only card's null included, so the page drops its optimistic value.
#[tokio::test]
async fn a_read_only_card_moved_without_effect_gets_its_values_back() {
    let (state, account) = demo_state().await;
    const RO: &str = "/ro/";
    db::upsert_cached_calendar(&state.db, &account, RO, "Shared", None, Components::TASKS)
        .await
        .unwrap();
    db::set_calendar_read_only(&state.db, CalDavAccountId::internal(&account), RO, true)
        .await
        .unwrap();
    let a = put(
        &state,
        &account,
        "a",
        &["SUMMARY:A", "X-APPLE-SORT-ORDER:10"],
    )
    .await;
    let b = put(
        &state,
        &account,
        "b",
        &["SUMMARY:B", "X-APPLE-SORT-ORDER:20"],
    )
    .await;
    let c = put(
        &state,
        &account,
        "c",
        &["SUMMARY:C", "CREATED:20261101T100000Z"],
    )
    .await;
    let ro_href = format!("{RO}l.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        RO,
        &ro_href,
        "v1",
        &vtodo("l", &["SUMMARY:L", "CREATED:20261101T100001Z"]),
    )
    .await
    .unwrap()
    .unwrap();
    let l = format!("{account}|{ro_href}");
    let resp = board_tasks(
        State(state.clone()),
        user(),
        Query(TzQuery { tz: None }),
        Json(TaskBoardBody {
            group: TaskStatusJson::NeedsAction,
            order: vec![a.clone(), b.clone(), l.clone(), c.clone()],
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let answer = json(resp).await;
    assert_eq!(summaries(&answer), ["A", "B", "L", "C"]);
    assert_eq!(answer[2]["sort_order"], Value::Null);
    assert_eq!(answer[2]["status"], "needs-action");
    assert_eq!(answer[3]["sort_order"], Value::Null);
}

#[tokio::test]
async fn order_and_board() {
    let (state, account) = demo_state().await;
    let a = put(
        &state,
        &account,
        "a",
        &["SUMMARY:A", "X-APPLE-SORT-ORDER:1024"],
    )
    .await;
    let b = put(
        &state,
        &account,
        "b",
        &["SUMMARY:B", "X-APPLE-SORT-ORDER:2048"],
    )
    .await;
    let c = put(
        &state,
        &account,
        "c",
        &["SUMMARY:C", "X-APPLE-SORT-ORDER:3072"],
    )
    .await;
    let order = |keys: Vec<String>| {
        let state = state.clone();
        async move {
            order_tasks(
                State(state),
                user(),
                Query(TzQuery { tz: None }),
                Json(TaskOrderBody { order: keys }),
            )
            .await
        }
    };

    // c to the front: c alone changes; the answer is the list as it is now
    let changed = json(order(vec![c.clone(), a.clone(), b.clone()]).await).await;
    assert_eq!(summaries(&changed), ["C", "A", "B"]);
    assert_eq!(changed[0]["sort_order"], 0);
    assert_eq!(changed[1]["sort_order"], 1024);
    let key = format!("{account}|{LIST}");
    assert_eq!(
        summaries(&list(&state, None, Some(key.clone())).await),
        ["C", "A", "B"]
    );

    // between neighbours without a gap: the list renumbered
    let dk = put(
        &state,
        &account,
        "d",
        &["SUMMARY:D", "X-APPLE-SORT-ORDER:1"],
    )
    .await;
    let ek = put(
        &state,
        &account,
        "e",
        &["SUMMARY:E", "X-APPLE-SORT-ORDER:2"],
    )
    .await;
    // C 0, D 1, E 2, A 1024, B 2048: A between C and D
    let changed = json(order(vec![c.clone(), a.clone(), dk, ek, b.clone()]).await).await;
    assert_eq!(changed.as_array().unwrap().len(), 5);
    assert_eq!(
        summaries(&list(&state, None, Some(key.clone())).await),
        ["C", "A", "D", "E", "B"]
    );

    // a key twice, another user's key
    assert_eq!(
        order(vec![a.clone(), a.clone()]).await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        order(vec![a.clone(), "other|/tasks/x.ics".into()])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // onto the board's Done column: completed, the others unchanged
    let changed = json(
        board_tasks(
            State(state.clone()),
            user(),
            Query(TzQuery { tz: None }),
            Json(TaskBoardBody {
                group: TaskStatusJson::Completed,
                order: vec![b.clone()],
            }),
        )
        .await,
    )
    .await;
    assert_eq!(summaries(&changed), ["B"]);
    assert_eq!(changed[0]["status"], "completed");
    assert_eq!(
        summaries(&list(&state, None, Some(key)).await),
        ["C", "A", "D", "E"]
    );
}

/// A list other apps filled (no X-APPLE-SORT-ORDER): a move writes the moved task, not the tasks after it that
/// stay in the order the list shows them (without a value, a task is shown after those with one).
#[tokio::test]
async fn a_move_leaves_the_tasks_without_sort_order_after_it_alone() {
    let (state, account) = demo_state().await;
    let mut keys = Vec::new();
    for (uid, created) in [
        ("a", "20261101T100000Z"),
        ("b", "20261101T100001Z"),
        ("c", "20261101T100002Z"),
        ("d", "20261101T100003Z"),
    ] {
        let summary = uid.to_uppercase();
        keys.push(
            put(
                &state,
                &account,
                uid,
                &[&format!("SUMMARY:{summary}"), &format!("CREATED:{created}")],
            )
            .await,
        );
    }
    let order = |keys: Vec<String>| {
        let state = state.clone();
        async move {
            json(
                order_tasks(
                    State(state),
                    user(),
                    Query(TzQuery { tz: None }),
                    Json(TaskOrderBody { order: keys }),
                )
                .await,
            )
            .await
        }
    };
    let list_key = format!("{account}|{LIST}");

    // B to the front: B alone gets a value, A, C and D stay in their order without one (and out of the answer:
    // <alloy-sortable> would read their null as 0)
    let changed = order(vec![
        keys[1].clone(),
        keys[0].clone(),
        keys[2].clone(),
        keys[3].clone(),
    ])
    .await;
    assert_eq!(summaries(&changed), ["B"]);
    let shown = list(&state, None, Some(list_key.clone())).await;
    assert_eq!(summaries(&shown), ["B", "A", "C", "D"]);
    assert_eq!(shown[1]["sort_order"], Value::Null);
    assert_eq!(shown[2]["sort_order"], Value::Null);
    assert_eq!(shown[3]["sort_order"], Value::Null);

    // D before C: D needs a value, so does A before it; C stays without one
    let changed = order(vec![
        keys[1].clone(),
        keys[0].clone(),
        keys[3].clone(),
        keys[2].clone(),
    ])
    .await;
    assert_eq!(summaries(&changed), ["B", "A", "D"]);
    assert_eq!(
        summaries(&list(&state, None, Some(list_key)).await),
        ["B", "A", "D", "C"]
    );
}

#[test]
fn keys_split_at_the_account() {
    let splits: Vec<_> = splits("auth0|42:default|/tasks/a|b.ics").collect();
    assert_eq!(
        splits,
        [
            ("auth0", "42:default|/tasks/a|b.ics"),
            ("auth0|42:default", "/tasks/a|b.ics"),
            ("auth0|42:default|/tasks/a", "b.ics"),
        ]
    );
}

// ── conditional writes against a server ───────────────────────────────────────

/// method, If-Match, body
type Seen = (String, Option<String>, String);

/// A server whose object another client changes once Caley's first PUT is sent (412 then); `always` answers every
/// PUT 412.
async fn server(always: bool) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let method = req.method().to_string();
            let if_match = req
                .headers()
                .get("if-match")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let mut log = log.lock().unwrap();
            log.push((method.clone(), if_match.clone(), body));
            let (status, etag, body) = match method.as_str() {
                "GET" => (200, "\"v2\"", vtodo("t", &["SUMMARY:T", "X-OTHER:changed"])),
                "PUT" if !always && if_match.as_deref() == Some("\"v2\"") => {
                    (204, "\"v3\"", String::new())
                }
                _ => (412, "\"v2\"", String::new()),
            };
            axum::http::Response::builder()
                .status(status)
                .header("etag", etag)
                .body(Body::from(body))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

#[tokio::test]
async fn a_changed_task_is_edited_again() {
    let (base, seen) = server(false).await;
    let state = app_state().await;
    let account = account(&state, &base).await;
    let href = format!("{base}{LIST}t.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &href,
        "v1",
        &vtodo("t", &["SUMMARY:T"]),
    )
    .await
    .unwrap();
    let task = json(
        set_task_status(
            State(state.clone()),
            user(),
            Query(TzQuery { tz: None }),
            Json(TaskStatusBody {
                account_id: account.clone(),
                href: href.clone(),
                status: TaskStatusJson::Completed,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(task["status"], "completed");
    let seen: Vec<(String, Option<String>, bool, bool)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(m, if_match, body)| {
            (
                m.clone(),
                if_match.clone(),
                body.contains("STATUS:COMPLETED"),
                body.contains("X-OTHER:changed"),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            // the cached ETag
            ("PUT".into(), Some("\"v1\"".into()), true, false),
            ("GET".into(), None, false, false),
            // the edit applied to the fresh copy: the other client's change kept
            ("PUT".into(), Some("\"v2\"".into()), true, true),
        ]
    );
    let row = db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &href)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.etag, "v3");
    assert!(row.raw_ical.contains("X-OTHER:changed"));
}

#[tokio::test]
async fn a_task_changed_twice_is_a_conflict() {
    let (base, seen) = server(true).await;
    let state = app_state().await;
    let account = account(&state, &base).await;
    let href = format!("{base}{LIST}t.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &href,
        "v1",
        &vtodo("t", &["SUMMARY:T"]),
    )
    .await
    .unwrap();
    let resp = save(
        &state,
        serde_json::json!({ "account_id": account, "href": href, "summary": "New" }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    assert_eq!(seen.lock().unwrap().len(), 3);
    // the cache keeps what the server has not taken
    let row = db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &href)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.summary, "T");

    // a new task is If-None-Match: * (the fake server refuses every PUT)
    let resp = save(
        &state,
        serde_json::json!({ "account_id": account, "calendar_href": format!("{base}{LIST}"), "summary": "N" }),
    )
    .await;
    // the list is cached as LIST, not under the server's URL
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// A time sent back in the viewer's zone (a task dragged to another day) keeps the task's own TZID.
#[test]
fn sent_times_keep_the_stored_zone() {
    let raw = vtodo(
        "z",
        &[
            "DUE;TZID=America/New_York:20261201T100000",
            "DTSTART:20261130",
        ],
    );
    let berlin: chrono_tz::Tz = "Europe/Berlin".parse().unwrap();
    let sent = |date: &str, time: Option<&str>, zone: TaskZone| TaskTime {
        date: NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap(),
        time: time.map(|t| chrono::NaiveTime::parse_from_str(t, "%H:%M").unwrap()),
        zone,
    };
    let edit = TaskEdit {
        // 10:00 New York is 16:00 Berlin; a day later
        due: Some(Some(sent(
            "2026-12-02",
            Some("16:00"),
            TaskZone::Named("Europe/Berlin".into()),
        ))),
        // a DATE start stays a DATE
        dtstart: Some(Some(sent("2026-12-01", None, TaskZone::Floating))),
        ..TaskEdit::default()
    };
    let kept = in_stored_zones(&edit, &raw, berlin);
    assert_eq!(
        kept.due,
        Some(Some(sent(
            "2026-12-02",
            Some("10:00"),
            TaskZone::Named("America/New_York".into())
        )))
    );
    assert_eq!(kept.dtstart, edit.dtstart);
    let written = apply_edit(&raw, &kept, Utc::now()).unwrap();
    assert!(
        written.contains("DUE;TZID=America/New_York:20261202T100000"),
        "{written}"
    );

    // a time in another zone than the viewer's is the caller's choice: written as sent
    let other = TaskEdit {
        due: Some(Some(sent(
            "2026-12-02",
            Some("09:00"),
            TaskZone::Named("Asia/Tokyo".into()),
        ))),
        ..TaskEdit::default()
    };
    assert_eq!(in_stored_zones(&other, &raw, berlin).due, other.due);
}

// ── tasks from mail ───────────────────────────────────────────────────────────

async fn by_mid(state: &AppState, mid: &str) -> Value {
    json(
        list_tasks(
            State(state.clone()),
            user(),
            Query(TasksQuery {
                list: None,
                smart: None,
                completed: None,
                mid: Some(mid.into()),
                uid: None,
                tz: Some(chrono_tz::UTC),
            }),
        )
        .await,
    )
    .await
}

#[tokio::test]
async fn tasks_from_a_mail_and_the_from_mail_list() {
    let (state, account) = demo_state().await;
    put(
        &state,
        &account,
        "a",
        &[
            "SUMMARY:Answer Bob",
            "URL:https://caley.example/de/mail/?mid=bob%40example.org",
        ],
    )
    .await;
    put(
        &state,
        &account,
        "b",
        &[
            "SUMMARY:Pay invoice",
            "STATUS:COMPLETED",
            "COMPLETED:20261130T100000Z",
            "URL:http://localhost:3000/mail/?mid=%3Cbob%40example.org%3E",
        ],
    )
    .await;
    put(
        &state,
        &account,
        "c",
        &[
            "SUMMARY:Elsewhere",
            "URL:https://example.org/mail/x?mid=bob",
        ],
    )
    .await;
    put(&state, &account, "d", &["SUMMARY:Plain"]).await;

    // the mail's tasks, open and done, with or without <>
    for mid in ["bob@example.org", "<bob@example.org>"] {
        let tasks = by_mid(&state, mid).await;
        assert_eq!(summaries(&tasks), ["Answer Bob", "Pay invoice"]);
        assert_eq!(tasks[0]["mail_mid"], "bob@example.org");
        assert_eq!(
            tasks[0]["url"],
            "https://caley.example/de/mail/?mid=bob%40example.org"
        );
    }
    assert!(
        by_mid(&state, "other@x")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    // From mail: the open ones with a mail link
    let mail = list(&state, Some(SmartList::Mail), None).await;
    assert_eq!(summaries(&mail), ["Answer Bob"]);
    let plain = list(&state, None, None).await;
    let c = plain
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["summary"] == "Elsewhere")
        .unwrap();
    assert_eq!(c["mail_mid"], Value::Null);
    assert_eq!(c["url"], "https://example.org/mail/x?mid=bob");

    // mid with list or smart is a 400
    let resp = list_tasks(
        State(state.clone()),
        user(),
        Query(TasksQuery {
            list: None,
            smart: Some(SmartList::Mail),
            completed: None,
            mid: Some("bob@example.org".into()),
            uid: None,
            tz: None,
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_task_made_from_a_mail_keeps_its_link() {
    let (state, account) = demo_state().await;
    let url = "https://caley.example/mail/?mid=x%40y.example";
    let task = json(
        save(
            &state,
            serde_json::json!({
                "account_id": account, "calendar_href": LIST, "summary": "From mail",
                "description": "From: Bob <bob@y.example>", "url": url,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(task["url"], url);
    assert_eq!(task["mail_mid"], "x@y.example");
    let row = db::task_db::get_task(
        &state.db,
        CalDavAccountId::internal(&account),
        task["href"].as_str().unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(row.raw_ical.contains(&format!("URL:{url}\r\n")));

    // removed with null
    let changed = json(
        save(
            &state,
            serde_json::json!({ "account_id": account, "href": task["href"], "url": null }),
        )
        .await,
    )
    .await;
    assert_eq!(changed["url"], Value::Null);
    assert_eq!(changed["mail_mid"], Value::Null);

    // only http(s)
    for bad in ["javascript:alert(1)", "not a url"] {
        let resp = save(
            &state,
            serde_json::json!({ "account_id": account, "href": task["href"], "url": bad }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

// ── review fixes ──────────────────────────────────────────────────────────────

/// A Thunderbird task (Europe/Berlin, overrides in UTC for the Mondays done) dragged in the calendar two days on:
/// the drag sends the current occurrence's due date in the viewer's zone; that occurrence gets an override due two
/// days later, the master and the occurrences done stay.
#[tokio::test]
async fn a_repeating_task_with_overrides_dragged_in_the_calendar() {
    let (state, account) = demo_state().await;
    let berlin: chrono_tz::Tz = "Europe/Berlin".parse().unwrap();
    let raw = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Mozilla.org/NONSGML Mozilla Calendar V1.1//EN\r\n\
        BEGIN:VTODO\r\nUID:tb\r\nSUMMARY:Standup notes\r\nDTSTART;TZID=Europe/Berlin:20260323T090000\r\n\
        DUE;TZID=Europe/Berlin:20260323T100000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:tb\r\nRECURRENCE-ID:20260323T080000Z\r\nSTATUS:COMPLETED\r\nCOMPLETED:20260323T100000Z\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:tb\r\nRECURRENCE-ID:20260330T070000Z\r\nSTATUS:COMPLETED\r\nCOMPLETED:20260330T100000Z\r\nEND:VTODO\r\n\
        END:VCALENDAR\r\n";
    let href = format!("{LIST}tb.ics");
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &href,
        "v1",
        raw,
    )
    .await
    .unwrap()
    .unwrap();
    let task = json(
        save_task(
            State(state.clone()),
            user(),
            Query(TzQuery { tz: Some(berlin) }),
            Json(
                serde_json::from_value(serde_json::json!({
                    "account_id": account, "href": href,
                    "due": { "date": "2026-04-08", "time": "10:00", "tz": "Europe/Berlin" },
                }))
                .unwrap(),
            ),
        )
        .await,
    )
    .await;
    assert_eq!(task["due"]["date"], "2026-04-08");
    assert_eq!(task["due"]["time"], "10:00");
    assert_eq!(task["dtstart"]["date"], "2026-04-06");
    assert_eq!(task["status"], "needs-action");
    let row = db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &href)
        .await
        .unwrap()
        .unwrap();
    assert!(
        row.raw_ical
            .starts_with(&raw[..raw.find("BEGIN:VTODO\r\nUID:tb\r\nRECURRENCE-ID").unwrap()]),
        "the master stays: {}",
        row.raw_ical
    );
    assert!(
        row.raw_ical
            .contains("RECURRENCE-ID;TZID=Europe/Berlin:20260406T090000\r\n")
    );
    assert!(
        row.raw_ical
            .contains("DUE;TZID=Europe/Berlin:20260408T100000\r\n")
    );
    assert!(row.raw_ical.contains("RECURRENCE-ID:20260330T070000Z\r\n"));
}

/// A rule Caley does not expand is a 400, for a new task as for a change.
#[tokio::test]
async fn a_rule_caley_does_not_expand_is_a_400() {
    let (state, account) = demo_state().await;
    let key = put(&state, &account, "r", &["SUMMARY:R"]).await;
    let href = key.split_once('|').unwrap().1.to_owned();
    for rule in ["FREQ=SECONDLY", "FREQ=DAILY;X=ä"] {
        let resp = save(
            &state,
            serde_json::json!({
                "account_id": account, "calendar_href": LIST, "summary": "New", "rrule": rule,
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{rule}");
        let resp = save(
            &state,
            serde_json::json!({ "account_id": account, "href": href, "rrule": rule }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{rule}");
    }
    // nothing was created
    assert_eq!(summaries(&list(&state, None, None).await), ["R"]);
}

#[tokio::test]
async fn an_order_is_bounded() {
    let (state, _account) = demo_state().await;
    let order: Vec<String> = (0..=MAX_ORDER).map(|i| format!("x|{i}")).collect();
    let resp = order_tasks(
        State(state.clone()),
        user(),
        Query(TzQuery { tz: None }),
        Json(TaskOrderBody { order }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    // a key of many `|` is tried at a few places only
    let key = "a|".repeat(10_000);
    assert_eq!(splits(&key).count(), MAX_KEY_SPLITS);
}

/// method, path, If-Match, body
type MoveRequest = (String, String, Option<String>, String);

/// The move server: the old object at `/tasks/t.ics` changes `changes` times between Caley's read and its DELETE.
async fn move_server(changes: usize) -> (String, Arc<Mutex<Vec<MoveRequest>>>) {
    let seen: Arc<Mutex<Vec<MoveRequest>>> = Arc::default();
    let log = seen.clone();
    let version = Arc::new(Mutex::new((1usize, changes)));
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        let version = version.clone();
        async move {
            let method = req.method().to_string();
            let path = req.uri().path().to_owned();
            let if_match = req
                .headers()
                .get("if-match")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            log.lock()
                .unwrap()
                .push((method.clone(), path.clone(), if_match.clone(), body));
            let mut v = version.lock().unwrap();
            let (status, etag, body) = match (method.as_str(), path.as_str()) {
                ("GET", "/tasks/t.ics") => (
                    200,
                    format!("\"s{}\"", v.0),
                    vtodo("t", &["SUMMARY:T", &format!("X-REMOTE:{}", v.0)]),
                ),
                ("DELETE", "/tasks/t.ics") => {
                    if v.1 > 0 {
                        v.1 -= 1;
                        v.0 += 1;
                        (412, String::new(), String::new())
                    } else if if_match == Some(format!("\"s{}\"", v.0)) {
                        (204, String::new(), String::new())
                    } else {
                        (412, String::new(), String::new())
                    }
                }
                ("PUT", "/other/t.ics") => (201, "\"n1\"".into(), String::new()),
                ("DELETE", "/other/t.ics") => (204, String::new(), String::new()),
                _ => (404, String::new(), String::new()),
            };
            let mut resp = axum::http::Response::builder().status(status);
            if !etag.is_empty() {
                resp = resp.header("etag", etag);
            }
            resp.body(Body::from(body)).unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

async fn moving_account(base: &str) -> (AppState, String) {
    let state = app_state().await;
    let account = account(&state, base).await;
    db::upsert_cached_calendar(
        &state.db,
        &account,
        &format!("{base}/other/"),
        "Other",
        None,
        Components::TASKS,
    )
    .await
    .unwrap();
    // the cache holds an older copy
    db::task_db::upsert_cached_task(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &format!("{base}{LIST}t.ics"),
        "s0",
        &vtodo("t", &["SUMMARY:T", "X-REMOTE:0"]),
    )
    .await
    .unwrap();
    (state, account)
}

/// A task moved to another list is copied from the object as the server has it now; the old one is deleted only
/// as it was read (a change meanwhile: copied again).
#[tokio::test]
async fn a_moved_task_keeps_a_change_made_meanwhile() {
    let (base, seen) = move_server(1).await;
    let (state, account) = moving_account(&base).await;
    let (old, other) = (format!("{base}{LIST}t.ics"), format!("{base}/other/"));
    let task = json(
        save(
            &state,
            serde_json::json!({
                "account_id": account, "href": old, "calendar_href": other,
                "summary": "Moved",
            }),
        )
        .await,
    )
    .await;
    assert_eq!(task["calendar_href"], other);
    let seen: Vec<(String, String, Option<String>, bool)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(m, path, if_match, body)| {
            (
                m.clone(),
                path.clone(),
                if_match.clone(),
                body.contains("SUMMARY:Moved"),
            )
        })
        .collect();
    let req = |m: &str, p: &str, i: Option<&str>, moved: bool| {
        (m.to_owned(), p.to_owned(), i.map(str::to_owned), moved)
    };
    assert_eq!(
        seen,
        [
            req("GET", "/tasks/t.ics", None, false),
            req("PUT", "/other/t.ics", None, true),
            req("DELETE", "/tasks/t.ics", Some("\"s1\""), false),
            req("GET", "/tasks/t.ics", None, false),
            req("PUT", "/other/t.ics", Some("\"n1\""), true),
            req("DELETE", "/tasks/t.ics", Some("\"s2\""), false),
        ]
    );
    let row = db::task_db::get_task(
        &state.db,
        CalDavAccountId::internal(&account),
        &format!("{other}t.ics"),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(row.raw_ical.contains("X-REMOTE:2"), "{}", row.raw_ical);
    assert!(
        db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &old)
            .await
            .unwrap()
            .is_none()
    );
}

/// Changed again after the second copy: the copy is removed, the old object stays, and the answer is a 409.
#[tokio::test]
async fn a_task_changed_twice_while_moved_stays_where_it_was() {
    let (base, seen) = move_server(2).await;
    let (state, account) = moving_account(&base).await;
    let (old, other) = (format!("{base}{LIST}t.ics"), format!("{base}/other/"));
    let resp = save(
        &state,
        serde_json::json!({
            "account_id": account, "href": old, "calendar_href": other,
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        (last.0.as_str(), last.1.as_str()),
        ("DELETE", "/other/t.ics")
    );
    assert!(
        db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &old)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        db::task_db::get_task(
            &state.db,
            CalDavAccountId::internal(&account),
            &format!("{other}t.ics")
        )
        .await
        .unwrap()
        .is_none()
    );
}

#[tokio::test]
async fn a_task_by_its_uid_open_or_done() {
    let (state, account) = demo_state().await;
    put(&state, &account, "a", &["SUMMARY:Open"]).await;
    put(
        &state,
        &account,
        "b",
        &[
            "SUMMARY:Done",
            "STATUS:COMPLETED",
            "COMPLETED:20261130T100000Z",
        ],
    )
    .await;
    for (uid, found) in [("a", vec!["Open"]), ("b", vec!["Done"]), ("x", vec![])] {
        let query = |smart| {
            Query(TasksQuery {
                list: None,
                smart,
                completed: None,
                mid: None,
                uid: Some(uid.into()),
                tz: None,
            })
        };
        let resp = list_tasks(State(state.clone()), user(), query(None)).await;
        assert_eq!(summaries(&json(resp).await), found);
        let resp = list_tasks(State(state.clone()), user(), query(Some(SmartList::Mail))).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }
}
