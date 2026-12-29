//! Finding an event by its UID (`GET /event/locate`): what a link to an event names (`/calendar/?uid=<UID>`, with
//! `&on=<day>` one occurrence), turned into the event as it is now, in whichever of the user's calendars it is.
//! The UID is the event's own, the same for everyone who has it, so a link in a shared wiki opens for each of
//! them in their calendar, and it goes on working when the event moves to another day or calendar.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::Query;
use chrono::{NaiveDate, TimeDelta};
use serde::Deserialize;
use utoipa::IntoParams;

use super::{EventJson, bad_request, build_event_json, mark_read_only, viewer_today, viewer_tz};
use crate::api::ApiError;
use crate::caldav::{CalDavClient, Event};
use crate::db;
use crate::oidc::{AppState, CurrentUser};

/// How far from today the next (else the last) occurrence of a recurring event is looked for.
const NEAR: TimeDelta = TimeDelta::days(366);

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct LocateEventQuery {
    /// the event's UID
    pub(super) uid: String,
    /// the day of the occurrence meant, `YYYY-MM-DD`, for a recurring event
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    #[param(value_type = Option<String>, format = Date)]
    pub(super) on: Option<NaiveDate>,
    /// the viewer's IANA timezone (default, also for an unknown one: the server's)
    #[serde(default, deserialize_with = "viewer_tz")]
    #[param(value_type = Option<String>)]
    pub(super) tz: Option<chrono_tz::Tz>,
}

/// The occurrences between two days, in order; none at the edge of the dates the server knows.
pub(super) fn occurrences(raw: &str, from: Option<NaiveDate>, to: Option<NaiveDate>) -> Vec<Event> {
    let (Some(from), Some(to)) = (from, to) else {
        return Vec::new();
    };
    let mut found = CalDavClient::events_from_raw_ical(raw, from, to);
    found.sort_by(|a, b| (a.date, a.start_ts).cmp(&(b.date, b.start_ts)));
    found
}

/// The occurrence a link means: the one on `on` (or, seen from another timezone, a day beside it), else the next one,
/// else the last one, else the one the event starts with (`first`). An event that does not repeat has only that.
pub(super) fn occurrence(
    raw: &str,
    recurring: bool,
    first: Option<NaiveDate>,
    on: Option<NaiveDate>,
    today: NaiveDate,
) -> Option<Event> {
    if recurring {
        if let Some(on) = on {
            let near = occurrences(raw, on.pred_opt(), on.succ_opt());
            let nearest = near
                .into_iter()
                .min_by_key(|e| (e.date - on).num_days().abs());
            if nearest.is_some() {
                return nearest;
            }
        }
        let next = occurrences(raw, Some(today), today.checked_add_signed(NEAR));
        if let Some(next) = next.into_iter().next() {
            return Some(next);
        }
        let past = occurrences(raw, today.checked_sub_signed(NEAR), Some(today));
        if let Some(last) = past.into_iter().next_back() {
            return Some(last);
        }
    }
    occurrences(raw, first, first).into_iter().next()
}

/// The caller's event with this UID; in several calendars, the one in a calendar that is shown. Of a recurring event
/// the occurrence on `on`, else its next one (else the last).
#[utoipa::path(
    get,
    path = "/event/locate",
    params(LocateEventQuery),
    responses(
        (status = 200, body = EventJson),
        (status = 400, body = ApiError, description = "an empty `uid`"),
        (status = 404, body = ApiError, description = "no event of the caller's has this UID"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn locate_event(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(LocateEventQuery { uid, on, tz }): Query<LocateEventQuery>,
) -> Response {
    if uid.is_empty() {
        return bad_request("empty `uid`");
    }
    let copies = match db::events_with_uid(&state.db, &user.user_id, &uid).await {
        Ok(copies) => copies,
        Err(e) => {
            eprintln!("[calendar] locate error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
        }
    };
    let (mut shown, mut hidden) = (Vec::new(), Vec::new());
    for copy in copies {
        let off = db::get_deactivated_calendars(&state.db, &copy.account_id, &state.encryption_key)
            .await
            .unwrap_or_default();
        if off.contains(&copy.calendar_href) {
            hidden.push(copy);
        } else {
            shown.push(copy);
        }
    }
    let today = viewer_today(tz);
    // (expanding is synchronous work, off the async workers)
    let found = tokio::task::spawn_blocking(move || {
        shown.into_iter().chain(hidden).find_map(|c| {
            let first = c
                .dtstart
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok());
            let event = occurrence(&c.raw_ical, c.is_recurring, first, on, today)?;
            let color = c.color.as_deref().unwrap_or("");
            Some(build_event_json(
                &event,
                &c.account_id,
                color,
                &c.calendar_href,
                tz,
            ))
        })
    })
    .await;
    match found {
        Ok(Some(mut event)) => {
            mark_read_only(&state, &user.user_id, std::iter::once(&mut event)).await;
            Json(event).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(ApiError::new("no such event"))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response(),
    }
}

#[cfg(test)]
#[path = "locate_tests.rs"]
pub(crate) mod tests;
