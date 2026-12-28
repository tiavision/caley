//! When tasks remind, and the page's list of it.

use axum::extract::State;
use axum_extra::extract::Query;
use chrono::Utc;

use super::*;
use crate::caldav::Components;
use crate::db::{self, CalDavAccountId, task_db};
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::{AppState, CurrentUser};

const LIST: &str = "/tasks/";

fn utc(s: &str) -> i64 {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M")
        .unwrap()
        .and_utc()
        .timestamp()
}

fn alarm(lines: &str) -> String {
    format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\n{lines}\r\nEND:VALARM")
}

async fn state() -> (AppState, String) {
    let state = app_state().await;
    let settings = db::UserSettings {
        caldav_base_url: "https://dav.example/".into(),
        caldav_username: "u".into(),
        caldav_password: "p".into(),
    };
    let account = db::upsert_caldav_account(
        &state.db,
        USER,
        None,
        None,
        &settings,
        &state.encryption_key,
    )
    .await
    .unwrap();
    db::upsert_cached_calendar(&state.db, &account, LIST, "Chores", None, Components::TASKS)
        .await
        .unwrap();
    (state, account)
}

async fn put(state: &AppState, account: &str, uid: &str, lines: &[&str]) -> TaskRow {
    let raw = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VTODO\r\nUID:{uid}\r\nSUMMARY:Task {uid}\r\n{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        lines.join("\r\n")
    );
    let href = format!("{LIST}{uid}.ics");
    let account = CalDavAccountId::internal(account);
    task_db::upsert_cached_task(&state.db, account, LIST, &href, "1", &raw)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_task_reminds_by_its_alarms_or_when_due() {
    let (state, account) = state().await;
    let berlin = chrono_tz::Europe::Berlin;
    let half_before = alarm("TRIGGER:-PT30M");
    let hour_and_half = alarm("TRIGGER;RELATED=END:-PT1H30M");
    let week = alarm("TRIGGER;RELATED=END:-P1W");
    let on_the_day = alarm("TRIGGER;RELATED=END:PT0S");
    let absolute = alarm("TRIGGER;VALUE=DATE-TIME:20261125T060000Z");
    let none =
        "BEGIN:VALARM\r\nACTION:NONE\r\nTRIGGER;VALUE=DATE-TIME:19760401T005545Z\r\nEND:VALARM";
    let day = "DUE;VALUE=DATE:20261125";
    let timed = "DUE;TZID=Europe/Berlin:20261125T170000";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        ("a day: 9:00", vec![day], vec!["2026-11-25 08:00"]),
        ("a time", vec![timed], vec!["2026-11-25 16:00"]),
        (
            "floating",
            vec!["DUE:20261125T170000"],
            vec!["2026-11-25 16:00"],
        ),
        (
            "only a start",
            vec!["DTSTART;VALUE=DATE:20261125"],
            vec!["2026-11-25 08:00"],
        ),
        ("no date", vec![], vec![]),
        ("done", vec![day, "STATUS:COMPLETED"], vec![]),
        ("made later", vec![day, "CREATED:20261125T100000Z"], vec![]),
        (
            "made before",
            vec![day, "CREATED:20261124T100000Z"],
            vec!["2026-11-25 08:00"],
        ),
        // its own alarm instead
        (
            "before",
            vec![timed, &half_before],
            vec!["2026-11-25 15:30"],
        ),
        (
            "two units",
            vec![timed, &hour_and_half],
            vec!["2026-11-25 14:30"],
        ),
        ("weeks", vec![timed, &week], vec!["2026-11-18 16:00"]),
        (
            "on the day",
            vec![day, &on_the_day],
            vec!["2026-11-25 08:00"],
        ),
        ("absolute", vec![timed, &absolute], vec!["2026-11-25 06:00"]),
        (
            "absolute, no date",
            vec![&absolute],
            vec!["2026-11-25 06:00"],
        ),
        // the task was moved to the next day: its alarm stayed behind
        (
            "moved",
            vec!["DUE;VALUE=DATE:20261126", &absolute],
            vec!["2026-11-26 08:00"],
        ),
        ("Apple's none", vec![timed, none], vec!["2026-11-25 16:00"]),
    ];
    for (name, lines, expected) in cases {
        let row = put(&state, &account, "t", &lines).await;
        let fires: Vec<i64> = fire_times(&row, berlin).into_iter().collect();
        let expected: Vec<i64> = expected.into_iter().map(utc).collect();
        assert_eq!(fires, expected, "{name}");
    }
}

/// The page's list: the open tasks around now, of the lists switched on, with the tag and link a push has.
#[tokio::test]
async fn the_pages_reminders() {
    let (state, account) = state().await;
    let at = |minutes: i64| {
        let t = Utc::now() + chrono::TimeDelta::minutes(minutes);
        format!("DUE:{}", t.format("%Y%m%dT%H%M%SZ"))
    };
    put(&state, &account, "soon&", &[&at(30)]).await;
    put(&state, &account, "past", &[&at(-30)]).await;
    put(&state, &account, "far", &[&at(3 * 24 * 60)]).await;
    put(&state, &account, "done", &[&at(30), "STATUS:COMPLETED"]).await;

    let list = async || {
        let user = CurrentUser {
            user_id: USER.into(),
            display_name: None,
        };
        let query = serde_json::from_value(serde_json::json!({ "tz": "Europe/Berlin" })).unwrap();
        let answer =
            crate::tasks::list_task_reminders(State(state.clone()), user, Query(query)).await;
        let body = axum::body::to_bytes(answer.into_body(), 1 << 20)
            .await
            .unwrap();
        serde_json::from_slice::<Vec<serde_json::Value>>(&body).unwrap()
    };
    let shown = list().await;
    let titles: Vec<&str> = shown
        .iter()
        .map(|r| r["summary"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Task past", "Task soon&"]);
    let fire = shown[1]["fire_at"].as_i64().unwrap();
    assert_eq!(shown[1]["tag"], format!("reminder|soon&|{fire}"));
    assert_eq!(shown[1]["url"], "/tasks/?uid=soon%26");
    assert_eq!(shown[1]["due"]["tz"], "Europe/Berlin");

    db::deactivate_calendar(
        &state.db,
        CalDavAccountId::internal(&account),
        LIST,
        &state.encryption_key,
    )
    .await
    .unwrap();
    assert!(list().await.is_empty());
}
