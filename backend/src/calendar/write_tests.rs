//! Event writes against a local CalDAV server: `If-Match` the object's ETag, and after a 412 the edit applied
//! again to a fresh copy.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response, StatusCode};
use axum_extra::extract::{Form, Query};

use super::{DeleteEventQuery, EventForm, delete_event, save_event};
use crate::db;
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::CurrentUser;

/// method, path, If-Match, If-None-Match, body
type Seen = (String, String, Option<String>, Option<String>, String);

fn object(extra: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\nBEGIN:VEVENT\r\nUID:ev1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:20260105T100000Z\r\nDTEND:20260105T110000Z\r\nSUMMARY:Old\r\n{extra}END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// A server whose object `/cal/ev1.ics` another client changes once, right after Caley read it: the
/// first PUT and the first DELETE are answered 412.
async fn server() -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let method = req.method().to_string();
            let path = req.uri().path().to_owned();
            let headers = req.headers().clone();
            let header = |name: &str| {
                headers
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let (if_match, if_none) = (header("if-match"), header("if-none-match"));
            let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            answer(&log, method, path, if_match, if_none, body)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

fn answer(
    log: &Mutex<Vec<Seen>>,
    method: String,
    path: String,
    if_match: Option<String>,
    if_none: Option<String>,
    body: String,
) -> Response<Body> {
    if !path.starts_with("/cal/") || !matches!(method.as_str(), "GET" | "PUT" | "DELETE") {
        return Response::builder().status(404).body(Body::empty()).unwrap();
    }
    let mut log = log.lock().unwrap();
    let puts = log.iter().filter(|s| s.0 == "PUT").count();
    let deletes = log.iter().filter(|s| s.0 == "DELETE").count();
    log.push((method.clone(), path, if_match.clone(), if_none, body));
    let (status, etag, body) = match method.as_str() {
        // changed by another client once the first PUT and the first DELETE were sent
        "GET" if puts == 0 => (200, "\"v1\"", object("")),
        "GET" if deletes == 0 => (200, "\"v2\"", object("X-OTHER:changed\r\n")),
        "GET" => (200, "\"v4\"", object("X-OTHER:again\r\n")),
        "PUT" if if_match.as_deref() == Some("\"v2\"") => (204, "\"v3\"", String::new()),
        "PUT" => (412, "\"v2\"", String::new()),
        "DELETE" if if_match.as_deref() == Some("\"v4\"") => (204, "", String::new()),
        _ => (412, "", String::new()),
    };
    let mut resp = Response::builder().status(StatusCode::from_u16(status).unwrap());
    if !etag.is_empty() {
        resp = resp.header("etag", etag);
    }
    resp.body(Body::from(body)).unwrap()
}

fn form(account_id: &str, calendar_href: &str) -> EventForm {
    EventForm {
        uid: Some("ev1".into()),
        summary: "New".into(),
        description: String::new(),
        location: String::new(),
        date: "2026-01-05".into(),
        end_date: None,
        start_time: Some("10:00".into()),
        end_time: Some("11:00".into()),
        tz: Some("UTC".into()),
        is_all_day: None,
        calendar_href: calendar_href.into(),
        account_id: account_id.into(),
        scope: None,
        original_dtstart: None,
        original_tz: None,
        original_calendar_href: None,
        original_account_id: None,
        recurrence: None,
        alarm_direction: vec![],
        alarm_value: vec![],
        alarm_unit: vec![],
        alarm_datetime: vec![],
        attendee_cn: vec![],
        attendee_email: vec![],
        attendee_partstat: vec![],
    }
}

#[tokio::test]
async fn a_changed_object_is_edited_again_and_its_etag_kept() {
    let (base, seen) = server().await;
    let state = app_state().await;
    let account_id = db::upsert_caldav_account(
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
    let calendar = format!("{base}/cal/");
    let user = || CurrentUser {
        user_id: USER.into(),
        display_name: None,
    };

    let resp = save_event(
        State(state.clone()),
        user(),
        Form(form(&account_id, &calendar)),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let writes: Vec<(String, Option<String>, bool, bool)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(m, _, if_match, _, body)| {
            (
                m.clone(),
                if_match.clone(),
                body.contains("SUMMARY:New"),
                body.contains("X-OTHER:changed"),
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            ("GET".into(), None, false, false),
            ("PUT".into(), Some("\"v1\"".into()), true, false),
            ("GET".into(), None, false, false),
            // the edit applied to the fresh copy: the other client's change kept
            ("PUT".into(), Some("\"v2\"".into()), true, true),
        ]
    );
    let etag = db::get_event_etag(
        &state.db,
        db::CalDavAccountId::internal(&account_id),
        &calendar,
        "ev1",
    )
    .await
    .unwrap();
    assert_eq!(etag.as_deref(), Some("v3"));

    let before = seen.lock().unwrap().len();
    let resp = delete_event(
        State(state.clone()),
        user(),
        Query(DeleteEventQuery {
            uid: "ev1".into(),
            account_id: account_id.clone(),
            calendar_href: calendar.clone(),
            scope: None,
            original_dtstart: None,
            tz: None,
        }),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let deletes: Vec<(String, Option<String>)> = seen
        .lock()
        .unwrap()
        .iter()
        .skip(before)
        .map(|(m, _, if_match, _, _)| (m.clone(), if_match.clone()))
        .collect();
    assert_eq!(
        deletes,
        [
            ("DELETE".into(), Some("\"v3\"".into())),
            ("GET".into(), None),
            ("DELETE".into(), Some("\"v4\"".into())),
        ]
    );
}

/// A new event may not replace an object that is there already.
#[tokio::test]
async fn a_new_event_is_put_if_none_match() {
    let (base, seen) = server().await;
    let state = app_state().await;
    let account_id = db::upsert_caldav_account(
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
    let calendar = format!("{base}/cal/");
    let mut new = form(&account_id, &calendar);
    new.uid = None;
    let resp = save_event(
        State(state),
        CurrentUser {
            user_id: USER.into(),
            display_name: None,
        },
        Form(new),
    )
    .await;
    // the fake server answers every PUT without If-Match "v2" with 412
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "PUT");
    assert_eq!(
        (seen[0].2.as_deref(), seen[0].3.as_deref()),
        (None, Some("*"))
    );
}
