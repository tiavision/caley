//! The events with a person (`GET /contact/events`): those that name one of their addresses as a guest or organizer,
//! for the contact's page.

use std::collections::HashSet;

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::Query;
use chrono::{NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::locate::{occurrence, occurrences};
use super::{EventJson, bad_request, build_event_json, mark_read_only, viewer_today, viewer_tz};
use crate::api::ApiError;
use crate::db;
use crate::oidc::{AppState, CurrentUser};

/// How many addresses one request may name.
const MAX_ADDRESSES: usize = 200;
/// How many events that name an address are looked at, the latest first.
const MAX_LOOKED_AT: i64 = 300;
/// How many are answered of those to come, and of those past.
const MAX_SHOWN: usize = 10;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ContactEventsQuery {
    /// the person's email addresses (at most 200)
    #[serde(default)]
    email: Vec<String>,
    /// the viewer's IANA timezone (default, also for an unknown one: the server's)
    #[serde(default, deserialize_with = "viewer_tz")]
    #[param(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
}

/// The events with a person, at most 10 of each kind. A recurring event is there once, with its next occurrence, or
/// its last one when it is over.
#[derive(Serialize, ToSchema)]
pub(crate) struct ContactEvents {
    /// today and later, the next one first
    upcoming: Vec<EventJson>,
    /// before today, the latest first
    past: Vec<EventJson>,
}

/// The event's lines about its guests and organizer, lowercase and unfolded.
fn people_lines(raw: &str) -> String {
    let unfolded = raw
        .replace('\r', "")
        .replace("\n ", "")
        .replace("\n\t", "")
        .to_lowercase();
    unfolded
        .lines()
        .filter(|l| l.starts_with("attendee") || l.starts_with("organizer"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn of_address(c: char) -> bool {
    c.is_alphanumeric() || "._%+-@".contains(c)
}

/// The addresses (lowercase) of an event's guests and its organizer.
pub(crate) fn people_in(raw: &str) -> HashSet<String> {
    people_lines(raw)
        .split(|c: char| !of_address(c) && c != '\'')
        .map(|word| word.trim_matches('\''))
        .filter(|word| word.contains('@'))
        .map(str::to_owned)
        .collect()
}

/// The last day up to `today` on which an event took place (began); none for one that is only to come. A recurring one is looked
/// at for the last two months, then for the last year.
pub(crate) fn last_occurrence_day(
    event: &db::calendar_db::EventCopy,
    today: NaiveDate,
) -> Option<NaiveDate> {
    let first = event
        .dtstart
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok());
    if event.is_recurring {
        for days in [62, 366] {
            let since = today.checked_sub_signed(TimeDelta::days(days));
            let past = occurrences(&event.raw_ical, since, Some(today));
            if let Some(day) = past.iter().map(|e| e.date).filter(|d| *d <= today).max() {
                return Some(day);
            }
        }
    }
    first.filter(|day| *day <= today)
}

/// Whether a line of the event names one of `addresses` (lowercase) as a guest or the organizer. An address is only
/// that address: `ann@x.org` is neither `joann@x.org` nor `ann@x.org.example`.
fn is_with(raw: &str, addresses: &[String]) -> bool {
    people_lines(raw).lines().any(|line| {
        addresses.iter().any(|address| {
            line.match_indices(address.as_str()).any(|(at, _)| {
                !line[..at].ends_with(of_address)
                    && !line[at + address.len()..].starts_with(of_address)
            })
        })
    })
}

/// The caller's events in the calendars that are shown with one of the addresses among the guests, or as organizer.
#[utoipa::path(
    get,
    path = "/contact/events",
    params(ContactEventsQuery),
    responses(
        (status = 200, body = ContactEvents),
        (status = 400, body = ApiError, description = "more than 200 addresses"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn contact_events(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(ContactEventsQuery { email, tz }): Query<ContactEventsQuery>,
) -> Response {
    if email.len() > MAX_ADDRESSES {
        return bad_request("too many addresses");
    }
    let addresses: Vec<String> = email
        .iter()
        .map(|e| e.trim().to_lowercase())
        .filter(|e| e.contains('@'))
        .collect();
    let failed = |e: anyhow::Error| {
        eprintln!("[calendar] events of a contact: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
    };
    let mut copies =
        match db::events_naming(&state.db, &user.user_id, &addresses, MAX_LOOKED_AT).await {
            Ok(copies) => copies,
            Err(e) => return failed(e),
        };
    let accounts: std::collections::BTreeSet<String> =
        copies.iter().map(|c| c.account_id.clone()).collect();
    for account in accounts {
        match db::get_deactivated_calendars(&state.db, &account, &state.encryption_key).await {
            Ok(off) => {
                copies.retain(|c| c.account_id != account || !off.contains(&c.calendar_href))
            }
            Err(e) => return failed(e),
        }
    }
    let today = viewer_today(tz);
    // (expanding is synchronous work, off the async workers)
    let found = tokio::task::spawn_blocking(move || {
        let mut seen = std::collections::HashSet::new();
        let mut events: Vec<EventJson> = Vec::new();
        for c in copies.iter().filter(|c| is_with(&c.raw_ical, &addresses)) {
            let first = c
                .dtstart
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok());
            let Some(event) = occurrence(&c.raw_ical, c.is_recurring, first, None, today) else {
                continue;
            };
            // the same event in two calendars is one meeting
            if seen.insert(event.uid.clone()) {
                let color = c.color.as_deref().unwrap_or("");
                events.push(build_event_json(
                    &event,
                    &c.account_id,
                    color,
                    &c.calendar_href,
                    tz,
                ));
            }
        }
        events
    })
    .await;
    let Ok(mut events) = found else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response();
    };
    events.sort_by(|a, b| (&a.start_date, &a.time_range).cmp(&(&b.start_date, &b.time_range)));
    let today = today.format("%Y-%m-%d").to_string();
    // (an event of several days is to come until its last one)
    let (mut upcoming, mut past): (Vec<_>, Vec<_>) =
        events.into_iter().partition(|e| e.end_date >= today);
    past.reverse();
    upcoming.truncate(MAX_SHOWN);
    past.truncate(MAX_SHOWN);
    mark_read_only(
        &state,
        &user.user_id,
        upcoming.iter_mut().chain(past.iter_mut()),
    )
    .await;
    Json(ContactEvents { upcoming, past }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::locate::tests::{CAL, OTHER, account, put};
    use crate::jmap::api_tests::{USER, app_state, user};
    use chrono::Utc;
    use serde_json::Value;

    #[test]
    fn an_address_is_found_whole_and_across_folded_lines() {
        let ann = ["ann@x.org".to_owned()];
        let guest = |line: &str| is_with(&format!("BEGIN:VEVENT\r\n{line}\r\nEND:VEVENT"), &ann);
        assert!(guest("ATTENDEE;CN=Ann:mailto:Ann@X.org"));
        assert!(guest(
            "ATTENDEE;CN=Ann;PARTSTAT=ACCEPTED:mailto:an\r\n n@x.org"
        ));
        assert!(guest("ORGANIZER:mailto:ann@x.org"));
        assert!(guest("ATTENDEE;EMAIL=\"ann@x.org\":/principals/7/"));
        assert!(!guest("ATTENDEE:mailto:joann@x.org"));
        assert!(!guest("ATTENDEE:mailto:ann@x.org.example"));
        assert!(!guest("DESCRIPTION:write to ann@x.org"));
        assert!(!is_with("ATTENDEE:mailto:ann@x.org", &[]));
    }

    async fn ask(state: &AppState, email: &[&str]) -> (Vec<String>, Vec<String>) {
        let resp = contact_events(
            State(state.clone()),
            user(),
            Query(ContactEventsQuery {
                email: email.iter().map(|e| e.to_string()).collect(),
                tz: Some(chrono_tz::UTC),
            }),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        let uids = |list: &Value| {
            let list = list.as_array().unwrap().iter();
            list.map(|e| e["uid"].as_str().unwrap().to_owned())
                .collect()
        };
        (uids(&body["upcoming"]), uids(&body["past"]))
    }

    #[tokio::test]
    async fn events_with_a_person_next_and_past() {
        let state = app_state().await;
        account(&state, USER, "a").await;
        account(&state, "auth0|mallory", "m").await;
        let on = |days: i64| {
            let day = (Utc::now().date_naive() + TimeDelta::days(days)).format("%Y%m%d");
            format!("DTSTART:{day}T100000Z\r\nDTEND:{day}T110000Z\r\nSUMMARY:x")
        };
        let ann = "ATTENDEE;CN=Ann:mailto:Ann@x.org";
        for (account, calendar, uid, lines) in [
            ("a", CAL, "soon", format!("{}\r\n{ann}", on(2))),
            ("a", OTHER, "soon", format!("{}\r\n{ann}", on(2))),
            ("a", CAL, "later", format!("{}\r\n{ann}", on(9))),
            ("a", CAL, "before", format!("{}\r\n{ann}", on(-3))),
            ("a", CAL, "long-ago", format!("{}\r\n{ann}", on(-90))),
            (
                "a",
                CAL,
                "weekly",
                format!("{}\r\nRRULE:FREQ=WEEKLY\r\n{ann}", on(-700 + 5)),
            ),
            (
                "a",
                CAL,
                "ben",
                format!("{}\r\nATTENDEE:mailto:ben@x.org", on(1)),
            ),
            ("m", CAL, "not-mine", format!("{}\r\n{ann}", on(1))),
        ] {
            put(&state, account, calendar, uid, &lines).await;
        }
        let owned = |uids: &[&str]| uids.iter().map(|u| u.to_string()).collect::<Vec<_>>();
        assert_eq!(
            ask(&state, &["ann@X.org"]).await,
            (
                owned(&["soon", "weekly", "later"]),
                owned(&["before", "long-ago"])
            )
        );
        assert_eq!(ask(&state, &["ben@x.org", ""]).await.0, owned(&["ben"]));
        // no address names nobody
        assert_eq!(ask(&state, &[]).await, (vec![], vec![]));
        assert_eq!(ask(&state, &["%"]).await, (vec![], vec![]));
    }
}
