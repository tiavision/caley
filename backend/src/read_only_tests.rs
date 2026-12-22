//! Read-only collections: the user's switch (`POST /calendar/read-only`), the server's privileges
//! (`cached_calendars.server_read_only`), both in `/calendars`, and every write to an object of such a collection
//! (or into it, or out of it) refused with a 403 `read_only` before anything is written.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::caldav::Components;
use crate::cross_user_tests::{Payload, call, case, form, router};
use crate::db::{self, CalDavAccountId};
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::AppState;
use crate::search::SearchMode;

/// The user's switch turns it read-only.
const MINE: &str = "/mine/";
/// The server grants no write privilege.
const SERVER: &str = "/server/";
const OPEN: &str = "/open/";

fn event(uid: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\n\
         DTSTART:20260105T100000Z\r\nDTEND:20260105T110000Z\r\nSUMMARY:{uid}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

fn todo(uid: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\n\
         SUMMARY:{uid}\r\nX-APPLE-SORT-ORDER:1024\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    )
}

/// A demo-mode state (writes reach the cache only) with three collections, an event and a task in each.
async fn state() -> (AppState, String) {
    let mut state = app_state().await;
    state.demo_mode = true;
    let account = db::upsert_caldav_account(
        &state.db,
        USER,
        None,
        None,
        &db::UserSettings {
            caldav_base_url: "http://127.0.0.1:1/".into(),
            caldav_username: "u".into(),
            caldav_password: "p".into(),
        },
        &state.encryption_key,
    )
    .await
    .unwrap();
    for (href, name) in [(MINE, "Partner"), (SERVER, "Birthdays"), (OPEN, "Work")] {
        db::upsert_cached_calendar(&state.db, &account, href, name, None, Components::BOTH)
            .await
            .unwrap();
        let id = CalDavAccountId::internal(&account);
        let tag = href.trim_matches('/');
        db::upsert_cached_event_raw(
            &state.db,
            id,
            href,
            &format!("{href}ev-{tag}.ics"),
            "v1",
            &event(&format!("ev-{tag}")),
            &SearchMode::Default,
        )
        .await
        .unwrap();
        db::task_db::upsert_cached_task(
            &state.db,
            id,
            href,
            &format!("{href}t-{tag}.ics"),
            "v1",
            &todo(&format!("t-{tag}")),
        )
        .await
        .unwrap();
    }
    assert!(
        db::set_server_read_only(&state.db, &account, SERVER, true)
            .await
            .unwrap()
    );
    (state, account)
}

async fn send(state: &AppState, method: &str, uri: &str, payload: Payload) -> (StatusCode, String) {
    call(&router(state), USER, &case(method, uri, payload)).await
}

fn refused((status, body): (StatusCode, String)) {
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"error": "read_only"})
    );
}

fn done((status, body): (StatusCode, String)) {
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn set_read_only(state: &AppState, account: &str, href: &str, read_only: bool) {
    let flag = if read_only { "true" } else { "false" };
    done(
        send(
            state,
            "POST",
            "/api/calendar/read-only",
            form(&[("account_id", account), ("href", href), ("read_only", flag)]),
        )
        .await,
    );
}

/// `(href, read_only, server_read_only)` of each calendar.
async fn calendars(state: &AppState) -> Vec<(String, bool, bool)> {
    let (status, body) = send(state, "GET", "/api/calendars", Payload::None).await;
    assert_eq!(status, StatusCode::OK);
    let mut list: Vec<_> = serde_json::from_str::<Value>(&body)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["href"].as_str().unwrap().to_owned(),
                c["read_only"].as_bool().unwrap(),
                c["server_read_only"].as_bool().unwrap(),
            )
        })
        .collect();
    list.sort();
    list
}

fn event_form<'a>(account: &'a str, href: &'a str, extra: &[(&'a str, &'a str)]) -> Payload {
    let mut fields = vec![
        ("account_id", account),
        ("calendar_href", href),
        ("summary", "Changed"),
        ("date", "2026-01-06"),
        ("start_time", "10:00"),
        ("end_time", "11:00"),
        ("tz", "UTC"),
    ];
    fields.extend_from_slice(extra);
    form(&fields)
}

#[tokio::test]
async fn the_switch_and_the_server_make_a_collection_read_only() {
    let (state, account) = state().await;
    assert_eq!(
        calendars(&state).await,
        [
            (MINE.into(), false, false),
            (OPEN.into(), false, false),
            (SERVER.into(), true, true),
        ]
    );
    set_read_only(&state, &account, MINE, true).await;
    // switching the server's off changes nothing: the server still refuses
    set_read_only(&state, &account, SERVER, false).await;
    assert_eq!(
        calendars(&state).await,
        [
            (MINE.into(), true, false),
            (OPEN.into(), false, false),
            (SERVER.into(), true, true),
        ]
    );
    // the account listing says the same
    let (_, body) = send(&state, "GET", "/api/caldav/accounts", Payload::None).await;
    let accounts: Value = serde_json::from_str(&body).unwrap();
    let mine = accounts["accounts"][0]["calendars"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["href"] == MINE)
        .unwrap();
    assert_eq!(mine["read_only"], true);
    assert_eq!(mine["server_read_only"], false);
    // and the tasks
    let (_, body) = send(&state, "GET", "/api/tasks", Payload::None).await;
    let tasks: Value = serde_json::from_str(&body).unwrap();
    let ro: Vec<(String, bool)> = tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["calendar_href"].as_str().unwrap().to_owned(),
                t["read_only"].as_bool().unwrap(),
            )
        })
        .collect();
    assert!(ro.contains(&(MINE.into(), true)));
    assert!(ro.contains(&(SERVER.into(), true)));
    assert!(ro.contains(&(OPEN.into(), false)));

    // and the events
    let (_, body) = send(
        &state,
        "GET",
        "/api/events?start=2026-01-05&end=2026-01-05",
        Payload::None,
    )
    .await;
    let days: Value = serde_json::from_str(&body).unwrap();
    let mut events: Vec<(String, bool)> = days[0]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["uid"].as_str().unwrap().to_owned(),
                e["read_only"].as_bool().unwrap(),
            )
        })
        .collect();
    events.sort();
    assert_eq!(
        events,
        [
            ("ev-mine".into(), true),
            ("ev-open".into(), false),
            ("ev-server".into(), true)
        ]
    );

    set_read_only(&state, &account, MINE, false).await;
    assert_eq!(calendars(&state).await[0], (MINE.into(), false, false));
}

#[tokio::test]
async fn event_writes_are_refused() {
    let (state, account) = state().await;
    set_read_only(&state, &account, MINE, true).await;
    for ro in [MINE, SERVER] {
        let tag = ro.trim_matches('/');
        let uid = format!("ev-{tag}");
        // a new event, an edit, a move out of it, a move into it
        refused(send(&state, "POST", "/api/event", event_form(&account, ro, &[])).await);
        refused(
            send(
                &state,
                "POST",
                "/api/event",
                event_form(&account, ro, &[("uid", &uid)]),
            )
            .await,
        );
        refused(
            send(
                &state,
                "POST",
                "/api/event",
                event_form(
                    &account,
                    OPEN,
                    &[
                        ("uid", &uid),
                        ("original_calendar_href", ro),
                        ("original_account_id", &account),
                    ],
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "POST",
                "/api/event",
                event_form(
                    &account,
                    ro,
                    &[
                        ("uid", "ev-open"),
                        ("original_calendar_href", OPEN),
                        ("original_account_id", &account),
                    ],
                ),
            )
            .await,
        );
        // one occurrence
        refused(
            send(
                &state,
                "POST",
                "/api/event",
                event_form(
                    &account,
                    ro,
                    &[
                        ("uid", &uid),
                        ("scope", "this_instance"),
                        ("original_dtstart", "20260105T100000Z"),
                    ],
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "DELETE",
                &format!("/api/event?uid={uid}&account_id={account}&calendar_href={ro}"),
                Payload::None,
            )
            .await,
        );
        // an import into it
        refused(
            send(
                &state,
                "POST",
                "/api/import",
                Payload::Multipart(vec![
                    ("account_id", account.clone()),
                    ("calendar_href", ro.to_owned()),
                    ("file", event("imported")),
                ]),
            )
            .await,
        );
        assert!(
            db::has_cached_event(&state.db, CalDavAccountId::internal(&account), ro, &uid)
                .await
                .unwrap()
        );
    }
    // the writable one takes them
    done(
        send(
            &state,
            "POST",
            "/api/event",
            event_form(&account, OPEN, &[("uid", "ev-open")]),
        )
        .await,
    );
    done(
        send(
            &state,
            "POST",
            "/api/import",
            Payload::Multipart(vec![
                ("account_id", account.clone()),
                ("calendar_href", OPEN.to_owned()),
                ("file", event("imported")),
            ]),
        )
        .await,
    );
    // switched writable again
    set_read_only(&state, &account, MINE, false).await;
    done(
        send(
            &state,
            "POST",
            "/api/event",
            event_form(&account, MINE, &[("uid", "ev-mine")]),
        )
        .await,
    );
}

#[tokio::test]
async fn task_writes_are_refused() {
    let (state, account) = state().await;
    set_read_only(&state, &account, MINE, true).await;
    let key = |href: &str| {
        let tag = href.trim_matches('/');
        format!("{account}|{href}t-{tag}.ics")
    };
    let href = |list: &str| format!("{list}t-{}.ics", list.trim_matches('/'));
    for ro in [MINE, SERVER] {
        // a new task, an edit, a move into it, a move out of it
        refused(
            send(
                &state,
                "POST",
                "/api/task",
                Payload::Json(
                    json!({ "account_id": account, "calendar_href": ro, "summary": "New" }),
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "POST",
                "/api/task",
                Payload::Json(
                    json!({ "account_id": account, "href": href(ro), "summary": "Changed" }),
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "POST",
                "/api/task",
                Payload::Json(
                    json!({ "account_id": account, "href": href(OPEN), "calendar_href": ro }),
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "POST",
                "/api/task",
                Payload::Json(
                    json!({ "account_id": account, "href": href(ro), "calendar_href": OPEN }),
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "PATCH",
                "/api/task/status",
                Payload::Json(
                    json!({ "account_id": account, "href": href(ro), "status": "completed" }),
                ),
            )
            .await,
        );
        refused(
            send(
                &state,
                "DELETE",
                &format!("/api/task?account_id={account}&href={}", href(ro)),
                Payload::None,
            )
            .await,
        );
        // an order with it: the writable task placed around it, it is not written
        done(
            send(
                &state,
                "PUT",
                "/api/tasks/order",
                Payload::Json(json!({ "order": [key(OPEN), key(ro)] })),
            )
            .await,
        );
        // a board column that would change its status; nothing written, not even the writable task
        refused(
            send(
                &state,
                "PUT",
                "/api/tasks/board",
                Payload::Json(json!({ "group": "completed", "order": [key(OPEN), key(ro)] })),
            )
            .await,
        );
        let row = db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &href(ro))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.summary, format!("t-{}", ro.trim_matches('/')));
        assert!(!row.status().is_done());
    }
    let open = db::task_db::get_task(&state.db, CalDavAccountId::internal(&account), &href(OPEN))
        .await
        .unwrap()
        .unwrap();
    assert!(!open.status().is_done());
    // a board column that leaves a read-only task as it is (already open, in order) writes the others
    done(
        send(
            &state,
            "PUT",
            "/api/tasks/board",
            Payload::Json(json!({ "group": "needs-action", "order": [key(MINE)] })),
        )
        .await,
    );
    done(
        send(
            &state,
            "PATCH",
            "/api/task/status",
            Payload::Json(
                json!({ "account_id": account, "href": href(OPEN), "status": "completed" }),
            ),
        )
        .await,
    );
}

/// Renaming and deleting a collection (`PATCH`/`DELETE /calendar`): refused for a read-only one and for an href the
/// account does not have; an open one is renamed in place and deleted with its events and tasks.
#[tokio::test]
async fn read_only_collections_are_neither_renamed_nor_deleted() {
    let (state, account) = state().await;
    set_read_only(&state, &account, MINE, true).await;
    for href in [MINE, SERVER] {
        refused(
            send(
                &state,
                "PATCH",
                "/api/calendar",
                form(&[("account_id", &account), ("href", href), ("name", "New")]),
            )
            .await,
        );
        refused(
            send(
                &state,
                "DELETE",
                &format!("/api/calendar?account_id={account}&href={href}"),
                Payload::None,
            )
            .await,
        );
    }
    let (status, _) = send(
        &state,
        "DELETE",
        &format!("/api/calendar?account_id={account}&href=/"),
        Payload::None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    done(
        send(
            &state,
            "PATCH",
            "/api/calendar",
            form(&[
                ("account_id", &account),
                ("href", OPEN),
                ("name", " Errands "),
                ("color", "#ff0000"),
            ]),
        )
        .await,
    );
    let cals = db::get_cached_calendars(&state.db, USER).await.unwrap();
    let open = cals.iter().find(|c| c.href == OPEN).unwrap();
    assert_eq!(open.name, "Errands");
    assert_eq!(open.color.as_deref(), Some("#ff0000"));

    done(
        send(
            &state,
            "DELETE",
            &format!("/api/calendar?account_id={account}&href={OPEN}"),
            Payload::None,
        )
        .await,
    );
    assert_eq!(
        calendars(&state).await,
        [(MINE.into(), true, false), (SERVER.into(), true, true)]
    );
    let (_, body) = send(&state, "GET", "/api/tasks", Payload::None).await;
    assert!(!body.contains("t-open"), "{body}");
    let (_, body) = send(
        &state,
        "GET",
        "/api/events?start=2026-01-01&end=2026-01-31",
        Payload::None,
    )
    .await;
    assert!(!body.contains("ev-open"), "{body}");
    assert!(body.contains("ev-mine"), "{body}");
}
