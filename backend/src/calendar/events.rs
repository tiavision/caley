use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::{Form, Query};
use serde::Deserialize;

use super::{
    CalendarJson, build_event_json, extract_vevent, parse_alarm_from_fields,
    require_account_client, require_writable,
};
use crate::caldav::generation::{recurrence_is_valid, zone_is_valid};
use crate::caldav::itip;
use crate::caldav::{
    Alarm, Attendee, CalDavClient, Components, PartStat, Precondition, RecurrenceInfo, StartForm,
    add_exdate, add_recurrence_override, generate_ical_event, generate_new_uid,
    is_precondition_failed, master_start_form, update_vcalendar_event,
};
use crate::db;
use crate::oidc::{AppState, CurrentUser};
use crate::sync::SyncTrigger;
use utoipa::{IntoParams, ToSchema};

/// An event's days and times as the form sends them: the end not before the start (`date` and `end_date`
/// `YYYY-MM-DD`, the times `HH:MM`). Without `end_date` anything goes (a timed end before the start runs
/// past midnight, `caldav::event_bounds`).
fn check_event_span(
    date: &str,
    end_date: Option<&str>,
    start_time: Option<&str>,
    end_time: Option<&str>,
    is_all_day: bool,
) -> Result<(), &'static str> {
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    // iCalendar's dates have four digits: a later year would be written `+10000…`, which no reader takes
    if [Some(date), end_date]
        .into_iter()
        .flatten()
        .filter_map(day)
        .any(|d| !(0..=9999).contains(&chrono::Datelike::year(&d)))
    {
        return Err("Invalid date");
    }
    let Some(end_date) = end_date else {
        return Ok(());
    };
    let (Some(start), Some(end)) = (day(date), day(end_date)) else {
        return Err("Invalid date");
    };
    if end < start {
        return Err("The event ends before it starts");
    }
    // the times as `event_bounds` reads them (HH:MM or HH:MM:SS, unpadded too), not as text ("10:00" < "9:00")
    let time = |t: &str| {
        chrono::NaiveTime::parse_from_str(t, "%H:%M")
            .or_else(|_| chrono::NaiveTime::parse_from_str(t, "%H:%M:%S"))
            .ok()
    };
    if !is_all_day
        && end == start
        && let (Some(s), Some(e)) = (start_time.and_then(time), end_time.and_then(time))
        && e < s
    {
        return Err("The event ends before it starts");
    }
    Ok(())
}

/// What an event write applies to.
#[derive(Clone, Copy, PartialEq, Eq, ToSchema)]
#[schema(rename_all = "snake_case")]
pub(crate) enum EventScope {
    /// the event (all occurrences of a recurring one)
    Series,
    /// one occurrence of a recurring event (`original_dtstart`)
    ThisInstance,
}

impl std::str::FromStr for EventScope {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "series" => Ok(EventScope::Series),
            "this_instance" => Ok(EventScope::ThisInstance),
            _ => Err(format!(
                "invalid scope `{s}` (expected `series` or `this_instance`)"
            )),
        }
    }
}

/// `RecurrenceInfo` sent as JSON in a form field; empty or `{}` is none.
fn recurrence_json<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<RecurrenceInfo>, D::Error> {
    use serde::Deserialize as _;
    match Option::<String>::deserialize(de)?.as_deref() {
        None | Some("") | Some("{}") => Ok(None),
        Some(json) => serde_json::from_str(json)
            .map(Some)
            .map_err(|e| serde::de::Error::custom(format!("invalid recurrence: {e}"))),
    }
}

/// An event to create (no `uid`) or save. The alarm and attendee fields repeat, once
/// per alarm / attendee, in the same order. Empty optional fields count as missing.
#[derive(Deserialize, ToSchema)]
pub(crate) struct EventForm {
    /// missing: a new event
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    uid: Option<String>,
    summary: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    location: String,
    /// `YYYY-MM-DD`: the first day
    date: String,
    /// `YYYY-MM-DD`: the last day of an all-day event, the day a timed one ends on (default `date`; a timed
    /// event whose `end_time` is before its `start_time` then ends the next day). Not before `date`.
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    end_date: Option<String>,
    /// `HH:MM` (default `00:00`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    start_time: Option<String>,
    /// `HH:MM` (default `start_time`, or `01:00` without one)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    end_time: Option<String>,
    /// IANA timezone (default `UTC`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    tz: Option<String>,
    /// `true` for an all-day event
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    is_all_day: Option<bool>,
    calendar_href: String,
    account_id: String,
    /// default `series`
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    scope: Option<EventScope>,
    /// the occurrence's original start (`this_instance`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    original_dtstart: Option<String>,
    /// the timezone the recurring master was authored in (default `tz`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    original_tz: Option<String>,
    /// the calendar the event was in, when it moves
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    original_calendar_href: Option<String>,
    /// the account the event was in, when it moves
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    original_account_id: Option<String>,
    /// `RecurrenceInfo` as JSON; empty or `{}` for none
    #[serde(default, deserialize_with = "recurrence_json")]
    #[schema(value_type = Option<String>)]
    recurrence: Option<RecurrenceInfo>,
    /// `before-start`, `after-start`, `before-end`, `after-end` or `absolute`
    #[serde(default)]
    alarm_direction: Vec<String>,
    /// the amount of `alarm_unit`s (relative alarms)
    #[serde(default)]
    alarm_value: Vec<String>,
    /// minutes per unit (default `1`)
    #[serde(default)]
    alarm_unit: Vec<String>,
    /// `YYYY-MM-DDTHH:MM` in `tz` (absolute alarms)
    #[serde(default)]
    alarm_datetime: Vec<String>,
    #[serde(default)]
    attendee_cn: Vec<String>,
    /// an attendee without an address is left out
    #[serde(default)]
    attendee_email: Vec<String>,
    /// iCalendar PARTSTAT (default `NEEDS-ACTION`)
    #[serde(default)]
    attendee_partstat: Vec<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteEventQuery {
    uid: String,
    account_id: String,
    calendar_href: String,
    /// `this_instance` (with `original_dtstart`) deletes one occurrence; else the event
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    #[param(inline)]
    scope: Option<EventScope>,
    /// the occurrence's original start (`this_instance`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    original_dtstart: Option<String>,
    /// the occurrence's timezone, used only for an object without its series' master (default `UTC`):
    /// the EXDATE takes the master's DTSTART form
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    tz: Option<String>,
    /// mail the guests who know of the event that it (or the occurrence) is off, before it is deleted
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    tell: Option<bool>,
    /// the language of that mail, `de` or `en` (the default)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    lang: Option<String>,
}

/// What a new collection holds.
#[derive(Clone, Copy, PartialEq, Eq, ToSchema)]
#[schema(rename_all = "snake_case")]
pub(crate) enum CollectionKind {
    /// a calendar: events (VEVENT)
    Events,
    /// a task list: tasks (VTODO)
    Tasks,
}

impl std::str::FromStr for CollectionKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "events" => Ok(CollectionKind::Events),
            "tasks" => Ok(CollectionKind::Tasks),
            _ => Err(format!(
                "invalid components `{s}` (expected `events` or `tasks`)"
            )),
        }
    }
}

impl From<CollectionKind> for Components {
    fn from(kind: CollectionKind) -> Self {
        match kind {
            CollectionKind::Events => Components::EVENTS,
            CollectionKind::Tasks => Components::TASKS,
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct CreateCalendarForm {
    account_id: String,
    name: String,
    /// CSS color; empty or missing for none
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    color: Option<String>,
    /// what the collection holds (default `events`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    components: Option<CollectionKind>,
}

/// A collection's new name (and colour): `PATCH /calendar`.
#[derive(Deserialize, ToSchema)]
pub(crate) struct UpdateCalendarForm {
    account_id: String,
    href: String,
    name: String,
    /// CSS color; empty or missing keeps the collection's
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    color: Option<String>,
}

/// The collection `DELETE /calendar` removes.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteCalendarQuery {
    account_id: String,
    href: String,
}

#[derive(serde::Serialize, ToSchema)]
pub(crate) struct SavedEvent {
    uid: String,
}

#[utoipa::path(
    post,
    path = "/event",
    request_body(content = EventForm, content_type = "application/x-www-form-urlencoded"),
    responses(
        (status = 200, body = SavedEvent, description = "saved, nobody told (`POST /event/invite`); the event arrives as an `event_updated` SSE event"),
        (status = 400, description = "a required field is missing, or `tz` is no timezone name or `recurrence` no valid rule (plain text)"),
        (status = 403, body = crate::api::ApiError, description = "`read_only`: the event's collection (or the one it moves to or from) is read-only"),
        (status = 404, description = "no such CalDAV account or event (plain text)"),
        (status = 409, body = crate::api::ApiError, description = "`uid_exists`: the calendar moved to holds an event of this UID already (nothing written); else, in plain text, the event changed on the CalDAV server while it was written, twice"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn save_event(
    State(state): State<AppState>,
    user: CurrentUser,
    Form(EventForm {
        uid,
        summary,
        description,
        location,
        date,
        end_date,
        start_time,
        end_time,
        tz,
        is_all_day,
        calendar_href,
        account_id,
        scope,
        original_dtstart,
        original_tz,
        original_calendar_href,
        original_account_id,
        recurrence,
        alarm_direction,
        alarm_value,
        alarm_unit,
        alarm_datetime,
        attendee_cn,
        attendee_email,
        attendee_partstat,
    }): Form<EventForm>,
) -> Response {
    let is_edit = uid.is_some();
    let uid = uid.unwrap_or_else(generate_new_uid);
    let start_time = start_time.as_deref();
    let end_time = end_time.as_deref();
    let end_date = end_date.as_deref();
    let tz = tz.unwrap_or_else(|| "UTC".to_string());
    let is_all_day = is_all_day.unwrap_or(false);
    if account_id.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing account_id").into_response();
    }
    let scope = scope.unwrap_or(EventScope::Series);
    let original_dtstart = original_dtstart.as_deref();
    // Timezone the recurring master was authored in; the RECURRENCE-ID must
    // stay in that zone even when the edited override is saved in `tz`.
    let original_tz = original_tz.unwrap_or_else(|| tz.clone());

    let alarms: Vec<Alarm> = alarm_direction
        .iter()
        .enumerate()
        .filter_map(|(i, dir)| {
            parse_alarm_from_fields(
                dir,
                alarm_value.get(i).map_or("", String::as_str),
                alarm_unit.get(i).map_or("1", String::as_str),
                alarm_datetime.get(i).map_or("", String::as_str),
                &tz,
            )
        })
        .collect();

    let attendees: Vec<Attendee> = attendee_email
        .iter()
        .enumerate()
        .filter_map(|(i, email)| {
            let email = email.trim();
            if email.is_empty() {
                return None;
            }
            Some(Attendee {
                cn: attendee_cn.get(i).cloned().unwrap_or_default(),
                email: email.to_string(),
                partstat: PartStat::from_ical(attendee_partstat.get(i).map_or("", String::as_str)),
            })
        })
        .collect();

    if summary.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing summary").into_response();
    }
    if date.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing date").into_response();
    }
    if let Err(e) = check_event_span(&date, end_date, start_time, end_time, is_all_day) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    // both are written into the event's lines
    if !zone_is_valid(&tz) {
        return (StatusCode::BAD_REQUEST, "Invalid tz").into_response();
    }
    if recurrence.as_ref().is_some_and(|r| !recurrence_is_valid(r)) {
        return (StatusCode::BAD_REQUEST, "Invalid recurrence").into_response();
    }

    let (account, client) = match require_account_client(&state, &user, &account_id).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_writable(&state, account.id(), &calendar_href).await {
        return r;
    }
    let event_href = resolve_event_href(&state, account.id(), &calendar_href, &uid).await;

    if scope == EventScope::ThisInstance {
        let stored = match fetch_event_ical(&state, &client, account.id(), &calendar_href, &uid)
            .await
        {
            Ok(Some(s)) => s,
            Ok(None) => return (StatusCode::NOT_FOUND, "Event not found").into_response(),
            Err(e) => {
                eprintln!("Failed to fetch event for override: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to read event").into_response();
            }
        };
        // the occurrence is named in the form of the master's DTSTART (a floating series' in
        // floating time), whatever zone the override is saved in; read from the copy the edit
        // applies to (a fresh one after a 412)
        let rid_value = original_dtstart.unwrap_or("");
        let changed = |raw_ical: &str| {
            let rid_form = master_start_form(raw_ical)
                .unwrap_or_else(|| StartForm::from_client(rid_value, &original_tz));
            match update_vcalendar_event(
                raw_ical,
                &summary,
                &description,
                &location,
                &date,
                end_date,
                start_time,
                end_time,
                &tz,
                is_all_day,
                Some((rid_value, &rid_form)),
                None,
                &alarms,
                &attendees,
            ) {
                Some(updated) => updated,
                None => {
                    let override_ical = generate_ical_event(
                        &uid,
                        &summary,
                        &description,
                        &location,
                        &date,
                        end_date,
                        start_time,
                        end_time,
                        &tz,
                        is_all_day,
                        Some((rid_value, &rid_form)),
                        None,
                        &alarms,
                        &attendees,
                    );
                    let override_vevent = extract_vevent(&override_ical);
                    add_recurrence_override(raw_ical, &override_vevent, rid_value)
                }
            }
        };
        let edit = |raw_ical: &str| itip::own::still_ours(raw_ical, changed(raw_ical));

        match put_over(
            &state,
            &client,
            account.id(),
            &calendar_href,
            &uid,
            &event_href,
            stored,
            &edit,
        )
        .await
        {
            Ok((modified, etag)) => {
                optimistic_upsert(
                    &state,
                    &user.user_id,
                    account.id(),
                    &calendar_href,
                    &event_href,
                    etag.as_deref(),
                    &modified,
                    &uid,
                )
                .await;
                state
                    .sync_manager
                    .trigger(&user.user_id, SyncTrigger::Incremental);
                Json(SavedEvent { uid: uid.clone() }).into_response()
            }
            Err(e) => {
                eprintln!("Failed to update event instance: {e}");
                write_error("Failed to save event", &e)
            }
        }
    } else {
        let fetch_href = original_calendar_href.as_deref().unwrap_or(&calendar_href);
        let original = match original_account_id.as_deref() {
            Some(orig_account_id) if orig_account_id != account_id => {
                match require_account_client(&state, &user, orig_account_id).await {
                    Ok(c) => Some(c),
                    Err(r) => return r,
                }
            }
            _ => None,
        };
        let (original_account, original_client) = match &original {
            Some((a, c)) => (a, Some(c)),
            None => (&account, None),
        };
        if let Err(r) = require_writable(&state, original_account.id(), fetch_href).await {
            // (moved out of a read-only collection)
            return r;
        }
        let moved_account = original_account_id
            .as_deref()
            .is_some_and(|id| id != account_id);
        let moved = original_calendar_href
            .as_deref()
            .is_some_and(|orig| !orig.is_empty() && (orig != calendar_href || moved_account));
        let generate = || {
            generate_ical_event(
                &uid,
                &summary,
                &description,
                &location,
                &date,
                end_date,
                start_time,
                end_time,
                &tz,
                is_all_day,
                None,
                recurrence.as_ref(),
                &alarms,
                &attendees,
            )
        };
        let changed = |orig_ical: &str| match update_vcalendar_event(
            orig_ical,
            &summary,
            &description,
            &location,
            &date,
            end_date,
            start_time,
            end_time,
            &tz,
            is_all_day,
            None,
            recurrence.as_ref(),
            &alarms,
            &attendees,
        ) {
            Some(updated) => updated,
            None => {
                eprintln!("update_vcalendar_event: master VEVENT not found in {uid}, falling back");
                generate()
            }
        };
        let edit = |orig_ical: &str| itip::own::still_ours(orig_ical, changed(orig_ical));
        // the stored object (and its ETag), for an edit
        let stored = if is_edit {
            match fetch_event_ical(
                &state,
                original_client.unwrap_or(&client),
                original_account.id(),
                fetch_href,
                &uid,
            )
            .await
            .and_then(|o| o.ok_or_else(|| anyhow::anyhow!("event not in cache")))
            {
                Ok(stored) => Some(stored),
                Err(e) => {
                    eprintln!(
                        "Failed to fetch original event {uid} for non-destructive update: {e}"
                    );
                    None
                }
            }
        } else {
            None
        };
        // the old object's ETag, for deleting it after a move written without it
        let old_etag = stored.as_ref().and_then(|(_, etag)| etag.clone());
        // whether the move deleted the old object already
        let mut old_deleted = false;

        let written = match stored {
            // an edit in place: If-Match, and applied again to a fresh copy after a 412
            Some(stored) if !moved => {
                put_over(
                    &state,
                    &client,
                    account.id(),
                    &calendar_href,
                    &uid,
                    &event_href,
                    stored,
                    &edit,
                )
                .await
            }
            // moved: a new object in the other calendar, the old one deleted as it was read
            Some(stored) => {
                let written = move_event(
                    &state,
                    &client,
                    original_client.unwrap_or(&client),
                    original_account.id(),
                    fetch_href,
                    &uid,
                    &event_href,
                    stored,
                    &edit,
                )
                .await;
                old_deleted = written.is_ok();
                written
            }
            None => {
                let ical = generate();
                let condition = if is_edit {
                    Precondition::Any
                } else {
                    Precondition::New
                };
                client
                    .put_event(&event_href, &ical, condition)
                    .await
                    .map(|etag| (ical, etag))
            }
        };

        match written {
            Ok((ical, etag)) => {
                if let (true, Some(orig)) = (moved, original_calendar_href.as_deref()) {
                    let delete_client = original_client.unwrap_or(&client);
                    let old_href =
                        resolve_event_href(&state, original_account.id(), orig, &uid).await;
                    let deleted = if old_deleted {
                        Ok(())
                    } else {
                        delete_object(delete_client, &old_href, old_etag.as_deref()).await
                    };
                    if let Err(e) = deleted {
                        eprintln!("Failed to delete event from old calendar: {e}");
                    } else {
                        let _ = db::delete_event_by_href(
                            &state.db,
                            original_account.id().as_str(),
                            orig,
                            &old_href,
                        )
                        .await;
                    }
                }
                optimistic_upsert(
                    &state,
                    &user.user_id,
                    account.id(),
                    &calendar_href,
                    &event_href,
                    etag.as_deref(),
                    &ical,
                    &uid,
                )
                .await;
                state
                    .sync_manager
                    .trigger(&user.user_id, SyncTrigger::Incremental);
                Json(SavedEvent { uid: uid.clone() }).into_response()
            }
            Err(e) if e.downcast_ref::<UidExists>().is_some() => (
                StatusCode::CONFLICT,
                Json(crate::api::ApiError::new("uid_exists")),
            )
                .into_response(),
            Err(e) => {
                eprintln!("Failed to save event: {e}");
                write_error("Failed to save event", &e)
            }
        }
    }
}

/// A new event as an AI agent gives it (`agents/planner.rs`): without guests, so no server invites anybody.
pub(crate) struct NewEvent<'a> {
    pub summary: &'a str,
    pub description: &'a str,
    pub location: &'a str,
    /// `YYYY-MM-DD`
    pub date: &'a str,
    pub end_date: Option<&'a str>,
    /// `HH:MM`; none: all day
    pub start_time: Option<&'a str>,
    pub end_time: Option<&'a str>,
    pub tz: chrono_tz::Tz,
    pub recurrence: Option<RecurrenceInfo>,
    pub alarm_minutes_before: Option<u32>,
}

/// Adds an event to the user's calendar, always as a new object, and answers its UID.
pub(crate) async fn add_event(
    state: &AppState,
    user: &CurrentUser,
    account_id: &str,
    calendar_href: &str,
    event: NewEvent<'_>,
) -> Result<String, Response> {
    let refused = |why: &'static str| (StatusCode::BAD_REQUEST, why).into_response();
    let is_all_day = event.start_time.is_none();
    check_event_span(
        event.date,
        event.end_date,
        event.start_time,
        event.end_time,
        is_all_day,
    )
    .map_err(refused)?;
    if event
        .recurrence
        .as_ref()
        .is_some_and(|r| !recurrence_is_valid(r))
    {
        return Err(refused("Invalid recurrence"));
    }
    let alarms: Vec<Alarm> = event
        .alarm_minutes_before
        .and_then(|m| parse_alarm_from_fields("before-start", &m.to_string(), "1", "", ""))
        .into_iter()
        .collect();
    let (account, client) = require_account_client(state, user, account_id).await?;
    require_writable(state, account.id(), calendar_href).await?;
    let uid = generate_new_uid();
    let href = crate::caldav::new_event_href(calendar_href, &uid);
    let ical = generate_ical_event(
        &uid,
        event.summary,
        event.description,
        event.location,
        event.date,
        event.end_date,
        event.start_time,
        event.end_time,
        event.tz.name(),
        is_all_day,
        None,
        event.recurrence.as_ref(),
        &alarms,
        &[],
    );
    let etag = client
        .put_event(&href, &ical, Precondition::New)
        .await
        .map_err(|e| {
            eprintln!("Failed to add event: {e}");
            write_error("Failed to save event", &e)
        })?;
    optimistic_upsert(
        state,
        &user.user_id,
        account.id(),
        calendar_href,
        &href,
        etag.as_deref(),
        &ical,
        &uid,
    )
    .await;
    state
        .sync_manager
        .trigger(&user.user_id, SyncTrigger::Incremental);
    Ok(uid)
}

#[utoipa::path(
    delete,
    path = "/event",
    params(DeleteEventQuery),
    responses(
        (status = 200, description = "deleted (empty body)"),
        (status = 400, description = "a required parameter is missing (plain text)"),
        (status = 403, body = crate::api::ApiError, description = "`read_only`: the event's collection (or the one it moves to or from) is read-only"),
        (status = 404, description = "no such CalDAV account or event (plain text)"),
        (status = 409, description = "the event changed on the CalDAV server while it was written, twice (plain text)"),
        (status = 500, description = "the CalDAV server refused it (plain text)"),
        (status = 502, body = super::NotTold, description = "`not_told`: with `tell`, the mail to the guests was not sent; nothing is deleted")
    )
)]
pub async fn delete_event(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(DeleteEventQuery {
        uid,
        account_id,
        calendar_href,
        scope,
        original_dtstart,
        tz,
        tell,
        lang,
    }): Query<DeleteEventQuery>,
) -> Response {
    if uid.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing uid").into_response();
    }
    if calendar_href.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing calendar_href").into_response();
    }
    if account_id.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing account_id").into_response();
    }

    let (account, client) = match require_account_client(&state, &user, &account_id).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(r) = require_writable(&state, account.id(), &calendar_href).await {
        return r;
    }

    let only = original_dtstart.filter(|_| scope == Some(EventScope::ThisInstance));
    if tell == Some(true) {
        let told = super::inviting::call_off(
            &state,
            &user,
            &account,
            &client,
            &calendar_href,
            &uid,
            only.as_deref(),
            lang.as_deref(),
        )
        .await;
        if let Err(r) = told {
            return r;
        }
    }

    if let Some(original_dtstart) = only {
        let stored =
            match fetch_event_ical(&state, &client, account.id(), &calendar_href, &uid).await {
                Ok(Some(s)) => s,
                Ok(None) => return (StatusCode::NOT_FOUND, "Event not found").into_response(),
                Err(e) => {
                    eprintln!("Failed to GET event for instance delete: {e}");
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Failed to get event: {e}"),
                    )
                        .into_response();
                }
            };
        let tz = tz.as_deref().unwrap_or("UTC");
        let event_href = resolve_event_href(&state, account.id(), &calendar_href, &uid).await;
        return match put_over(
            &state,
            &client,
            account.id(),
            &calendar_href,
            &uid,
            &event_href,
            stored,
            |raw_ical: &str| add_exdate(raw_ical, &original_dtstart, tz),
        )
        .await
        {
            Ok((modified, etag)) => {
                optimistic_upsert(
                    &state,
                    &user.user_id,
                    account.id(),
                    &calendar_href,
                    &event_href,
                    etag.as_deref(),
                    &modified,
                    &uid,
                )
                .await;
                state
                    .sync_manager
                    .trigger(&user.user_id, SyncTrigger::Incremental);
                StatusCode::OK.into_response()
            }
            Err(e) => {
                eprintln!("Failed to PUT event after instance delete: {e}");
                write_error("Failed to update event", &e)
            }
        };
    }

    let href = resolve_event_href(&state, account.id(), &calendar_href, &uid).await;
    let etag = db::get_event_etag(&state.db, account.id(), &calendar_href, &uid)
        .await
        .ok()
        .flatten();
    match delete_object(&client, &href, etag.as_deref()).await {
        Ok(_) => {
            let _ = db::delete_cached_event(&state.db, account.id(), &calendar_href, &uid).await;
            super::inviting::forget(&state.db, &user.user_id, &uid).await;
            state.sse_broadcaster.send(
                &user.user_id,
                crate::sse::SseMessage::EventRemoved {
                    account_id: account_id.clone(),
                    uid: uid.clone(),
                    calendar_href: calendar_href.clone(),
                },
            );
            state
                .sync_manager
                .trigger(&user.user_id, SyncTrigger::Incremental);
            StatusCode::OK.into_response()
        }
        Err(e) => {
            eprintln!("Failed to delete event: {e}");
            write_error("Failed to delete event", &e)
        }
    }
}

/// A failed write to the CalDAV server: 409 when it changed there twice under the edit (`PreconditionFailed`
/// again after one retry), else 500; plain text.
pub(crate) fn write_error(what: &str, e: &anyhow::Error) -> Response {
    if is_precondition_failed(e) {
        (
            StatusCode::CONFLICT,
            format!("{what}: it changed on the server meanwhile; try again"),
        )
            .into_response()
    } else {
        (StatusCode::INTERNAL_SERVER_ERROR, format!("{what}: {e}")).into_response()
    }
}

/// PUTs `build(stored object)` at `event_href`, `If-Match` the stored object's ETag. On a 412 (it changed on
/// the server since it was read) the object is read again and `build` applied to the fresh copy for one more
/// PUT; a second 412 is the error. The object written and its new ETag (when the server said it).
#[allow(clippy::too_many_arguments)]
pub(super) async fn put_over(
    state: &AppState,
    client: &CalDavClient,
    account: db::CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
    event_href: &str,
    stored: (String, Option<String>),
    build: impl Fn(&str) -> String,
) -> anyhow::Result<(String, Option<String>)> {
    let (raw, etag) = stored;
    let ical = build(&raw);
    match client
        .put_event(event_href, &ical, Precondition::matching(etag.as_deref()))
        .await
    {
        Ok(etag) => Ok((ical, etag)),
        Err(e) if is_precondition_failed(&e) => {
            let (raw, etag) = fetch_event_ical(state, client, account, calendar_href, uid)
                .await?
                .ok_or_else(|| anyhow::anyhow!("the event was deleted on the server"))?;
            let ical = build(&raw);
            let etag = client
                .put_event(event_href, &ical, Precondition::matching(etag.as_deref()))
                .await?;
            Ok((ical, etag))
        }
        Err(e) => Err(e),
    }
}

/// A move into a calendar that holds an event of the moved one's UID already: refused (409 `uid_exists`).
#[derive(Debug)]
struct UidExists;

impl std::fmt::Display for UidExists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an event with this UID is already in that calendar")
    }
}

impl std::error::Error for UidExists {}

/// Moves the event `uid` from `from_calendar` (of `from_account`, through `from`) to `new_href` (through `to`):
/// `build` applied to the object as read (`stored`, a fresh GET with its ETag) is PUT there (`If-None-Match: *`),
/// then the old object is deleted `If-Match` the ETag read. When it changed meanwhile (412), the copy is built
/// again from a fresh read and PUT `If-Match` the copy's ETag, and the old object deleted once more; a second 412
/// removes the copy and is the error (409). The object written and its ETag.
#[allow(clippy::too_many_arguments)]
async fn move_event(
    state: &AppState,
    to: &CalDavClient,
    from: &CalDavClient,
    from_account: db::CalDavAccountId<'_>,
    from_calendar: &str,
    uid: &str,
    new_href: &str,
    stored: (String, Option<String>),
    build: impl Fn(&str) -> String,
) -> anyhow::Result<(String, Option<String>)> {
    let old_href = resolve_event_href(state, from_account, from_calendar, uid).await;
    let mut read = Some(stored);
    // the copy's ETag once it is written
    let mut copy: Option<Option<String>> = None;
    let failure = loop {
        let (raw, etag) = match read.take() {
            Some(stored) => stored,
            None => match fetch_event_ical(state, from, from_account, from_calendar, uid)
                .await
                .and_then(|o| {
                    o.ok_or_else(|| anyhow::anyhow!("the event was deleted on the server"))
                }) {
                Ok(fresh) => fresh,
                Err(e) => break e,
            },
        };
        let ical = build(&raw);
        let precondition = match &copy {
            None => Precondition::New,
            Some(etag) => Precondition::matching(etag.as_deref()),
        };
        let new_etag = match to.put_event(new_href, &ical, precondition).await {
            Ok(etag) => etag,
            // the first copy refused: the calendar holds an event of that UID already
            Err(e) if copy.is_none() && is_precondition_failed(&e) => break UidExists.into(),
            Err(e) => break e,
        };
        let retried = copy.is_some();
        copy = Some(new_etag.clone());
        match from.delete_event(&old_href, etag.as_deref()).await {
            Ok(()) => return Ok((ical, new_etag)),
            Err(e) if !retried && is_precondition_failed(&e) => continue,
            Err(e) => break e,
        }
    };
    if let Some(etag) = copy
        && let Err(e) = to.delete_event(new_href, etag.as_deref()).await
    {
        eprintln!("Removing the copy of an event not moved failed: {e}");
    }
    Err(failure)
}

/// DELETEs the object at `href`, `If-Match` its stored `etag`; after a 412 (it changed on the server) once more
/// with the ETag it has now: the user asked to delete it, whatever changed.
pub(crate) async fn delete_object(
    client: &CalDavClient,
    href: &str,
    etag: Option<&str>,
) -> anyhow::Result<()> {
    match client.delete_event(href, etag).await {
        Err(e) if is_precondition_failed(&e) => {
            let (_, fresh) = client.get_event_tagged(href).await?;
            client.delete_event(href, fresh.as_deref()).await
        }
        result => result,
    }
}

/// Current iCalendar data of an event and its ETag (when the server sent one). Demo mode has no CalDAV
/// server, so the local cache is the source of truth there; `Ok(None)` means not cached.
pub(super) async fn fetch_event_ical(
    state: &AppState,
    client: &CalDavClient,
    account: db::CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> anyhow::Result<Option<(String, Option<String>)>> {
    if state.demo_mode {
        let raw = sqlx::query_scalar::<_, String>(
            "SELECT raw_ical FROM cached_events WHERE account_id = ? AND calendar_href = ? AND uid = ? LIMIT 1",
        )
        .bind(account.as_str())
        .bind(calendar_href)
        .bind(uid)
        .fetch_optional(&state.db)
        .await?;
        return Ok(raw.map(|raw| (raw, None)));
    }
    let href = resolve_event_href(state, account, calendar_href, uid).await;
    client.get_event_tagged(&href).await.map(Some)
}

/// The href of the event `uid` in `calendar_href`: the one the server gave it when it is cached, else
/// where a new one goes (`caldav::new_event_href`, a name the UID cannot turn into another path).
pub(super) async fn resolve_event_href(
    state: &AppState,
    account: db::CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> String {
    match db::get_event_href(&state.db, account, calendar_href, uid).await {
        Ok(Some(href)) => href,
        _ => crate::caldav::new_event_href(calendar_href, uid),
    }
}

/// Caches the object just written with the ETag the server gave it (none: empty, so the next sync reads it
/// again) and tells the pages.
#[allow(clippy::too_many_arguments)]
pub(super) async fn optimistic_upsert(
    state: &AppState,
    user_id: &str,
    account: db::CalDavAccountId<'_>,
    calendar_href: &str,
    event_href: &str,
    etag: Option<&str>,
    raw_ical: &str,
    uid: &str,
) {
    let account_id = account.as_str();
    if let Err(e) = db::upsert_cached_event_raw(
        &state.db,
        account,
        calendar_href,
        event_href,
        etag.unwrap_or(""),
        raw_ical,
        &state.search_mode,
    )
    .await
    {
        eprintln!("Optimistic cache update failed: {e}");
    }
    let event_json = if !raw_ical.contains("RRULE:") {
        let today = chrono::Local::now().date_naive();
        let wide_start = today - chrono::TimeDelta::days(365);
        let wide_end = today + chrono::TimeDelta::days(730);
        let calendars = db::get_cached_calendars(&state.db, user_id)
            .await
            .unwrap_or_default();
        let calendar = calendars
            .iter()
            .find(|c| c.account_id == account_id && c.href == calendar_href);
        let color = calendar.and_then(|c| c.color.as_deref()).unwrap_or("");
        let read_only = calendar.is_some_and(|c| c.read_only());
        CalDavClient::events_from_raw_ical(raw_ical, wide_start, wide_end)
            .into_iter()
            .next()
            .and_then(|ev| {
                let mut json = build_event_json(&ev, account_id, color, calendar_href, None);
                json.read_only = read_only;
                serde_json::to_string(&json).ok()
            })
    } else {
        None
    };
    state.sse_broadcaster.send(
        user_id,
        crate::sse::SseMessage::EventUpdated {
            account_id: account_id.to_string(),
            uid: uid.to_string(),
            calendar_href: calendar_href.to_string(),
            event_json,
        },
    );
}

#[utoipa::path(
    post,
    path = "/calendar",
    request_body(content = CreateCalendarForm, content_type = "application/x-www-form-urlencoded"),
    responses(
        (status = 200, body = CalendarJson),
        (status = 400, description = "missing `name` or `account_id` (plain text)"),
        (status = 404, description = "no such CalDAV account (plain text)"),
        (status = 502, description = "the CalDAV server refused MKCALENDAR (plain text)")
    )
)]
pub async fn create_calendar_handler(
    State(state): State<crate::oidc::AppState>,
    user: CurrentUser,
    Form(CreateCalendarForm {
        account_id,
        name,
        color,
        components,
    }): Form<CreateCalendarForm>,
) -> Response {
    let name = name.trim().to_string();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing calendar name").into_response();
    }
    if account_id.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing account_id").into_response();
    }
    let (account, client) = match require_account_client(&state, &user, &account_id).await {
        Ok(c) => c,
        Err(r) => return r,
    };

    let components = Components::from(components.unwrap_or(CollectionKind::Events));
    match create_calendar(
        &state,
        &user,
        &client,
        account.id(),
        &name,
        color.as_deref(),
        components,
    )
    .await
    {
        Ok(href) => Json(CalendarJson {
            account_id,
            href,
            name,
            color,
            is_active: true,
            has_events: components.events,
            has_tasks: components.tasks,
            read_only: false,
            server_read_only: false,
            shared: false,
        })
        .into_response(),
        Err(r) => r,
    }
}

/// The user's collection `href` of `account_id` with a client for its server, when Caley may change it: 404 when the
/// account or the collection is not the user's, 403 `read_only` when it is read-only (the server's or the user's).
async fn writable_collection(
    state: &AppState,
    user: &CurrentUser,
    account_id: &str,
    href: &str,
) -> Result<(db::CalDavAccount, CalDavClient), Response> {
    if account_id.is_empty() || href.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Missing account_id or href").into_response());
    }
    let (account, client) = require_account_client(state, user, account_id).await?;
    match db::has_cached_calendar(&state.db, account.id(), href).await {
        Ok(true) => {}
        Ok(false) => return Err((StatusCode::NOT_FOUND, "Calendar not found").into_response()),
        Err(e) => {
            eprintln!("Database error: {e}");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response());
        }
    }
    super::require_writable(state, account.id(), href).await?;
    Ok((account, client))
}

#[utoipa::path(
    patch,
    path = "/calendar",
    request_body(content = UpdateCalendarForm, content_type = "application/x-www-form-urlencoded"),
    responses(
        (status = 200, body = crate::api::StatusOk, description = "renamed; also sent as a `calendars_changed` SSE event"),
        (status = 400, description = "missing `name`, `href` or `account_id` (plain text)"),
        (status = 403, body = crate::api::ApiError, description = "`read_only`: the collection is read-only"),
        (status = 404, description = "no such CalDAV account or collection (plain text)"),
        (status = 502, description = "the CalDAV server refused the PROPPATCH (plain text)")
    )
)]
pub async fn update_calendar_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Form(UpdateCalendarForm {
        account_id,
        href,
        name,
        color,
    }): Form<UpdateCalendarForm>,
) -> Response {
    let name = name.trim();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing calendar name").into_response();
    }
    let (account, client) = match writable_collection(&state, &user, &account_id, &href).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(e) = client.update_calendar(&href, name, color.as_deref()).await {
        eprintln!("PROPPATCH failed: {e}");
        return (StatusCode::BAD_GATEWAY, format!("{e}")).into_response();
    }
    if let Err(e) =
        db::rename_cached_calendar(&state.db, account.id(), &href, name, color.as_deref()).await
    {
        eprintln!("Failed to cache the calendar's new name: {e}");
    }
    state
        .sse_broadcaster
        .send(&user.user_id, crate::sse::SseMessage::CalendarsChanged);
    // the tasks carry their list's name and colour
    state
        .sse_broadcaster
        .send(&user.user_id, crate::sse::SseMessage::TasksRefetch);
    Json(crate::api::StatusOk::OK).into_response()
}

#[utoipa::path(
    delete,
    path = "/calendar",
    params(DeleteCalendarQuery),
    responses(
        (status = 200, body = crate::api::StatusOk, description = "deleted on the server with its events and tasks; also sent as `calendars_changed` and `tasks_refetch` SSE events"),
        (status = 400, description = "missing `href` or `account_id` (plain text)"),
        (status = 403, body = crate::api::ApiError, description = "`read_only`: the collection is read-only"),
        (status = 404, description = "no such CalDAV account or collection (plain text)"),
        (status = 502, description = "the CalDAV server refused the DELETE (plain text)")
    )
)]
pub async fn delete_calendar_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(DeleteCalendarQuery { account_id, href }): Query<DeleteCalendarQuery>,
) -> Response {
    let (account, client) = match writable_collection(&state, &user, &account_id, &href).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Err(e) = client.delete_calendar(&href).await {
        eprintln!("DELETE of a collection failed: {e}");
        return (StatusCode::BAD_GATEWAY, format!("{e}")).into_response();
    }
    if let Err(e) = db::delete_calendar_cache(
        &state.db,
        account.id().as_str(),
        &href,
        &state.encryption_key,
    )
    .await
    {
        eprintln!("Failed to remove a deleted calendar from the cache: {e}");
        return (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response();
    }
    state
        .sse_broadcaster
        .send(&user.user_id, crate::sse::SseMessage::CalendarsChanged);
    state
        .sse_broadcaster
        .send(&user.user_id, crate::sse::SseMessage::TasksRefetch);
    state
        .sse_broadcaster
        .send(&user.user_id, crate::sse::SseMessage::EventsRefetch);
    Json(crate::api::StatusOk::OK).into_response()
}

/// Creates a collection for `components` on the account's CalDAV server (MKCALENDAR) and caches it: its href, or a
/// 502 with the server's error.
pub(super) async fn create_calendar(
    state: &AppState,
    user: &CurrentUser,
    client: &CalDavClient,
    account: db::CalDavAccountId<'_>,
    name: &str,
    color: Option<&str>,
    components: Components,
) -> Result<String, Response> {
    match client.create_calendar(name, color, components).await {
        Ok(href) => {
            if let Err(e) = db::upsert_cached_calendar(
                &state.db,
                account.as_str(),
                &href,
                name,
                color,
                components,
            )
            .await
            {
                eprintln!("Failed to cache new calendar: {e}");
            }
            state
                .sse_broadcaster
                .send(&user.user_id, crate::sse::SseMessage::CalendarsChanged);
            state.sync_manager.trigger(&user.user_id, SyncTrigger::Full);
            Ok(href)
        }
        Err(e) => {
            eprintln!("MKCALENDAR failed: {e}");
            Err((StatusCode::BAD_GATEWAY, format!("{e}")).into_response())
        }
    }
}

#[cfg(test)]
mod span_tests {
    use super::check_event_span;

    /// A year iCalendar cannot write is refused.
    #[test]
    fn years_past_9999_are_refused() {
        assert!(check_event_span("9999-12-31", None, None, None, true).is_ok());
        assert!(check_event_span("+10000-01-01", None, None, None, true).is_err());
        assert!(check_event_span("2026-12-01", Some("+262142-01-01"), None, None, true).is_err());
    }

    #[test]
    fn the_end_is_not_before_the_start() {
        assert!(check_event_span("2026-12-01", None, Some("10:00"), Some("09:00"), false).is_ok());
        assert!(check_event_span("2026-12-01", Some("2026-12-03"), None, None, true).is_ok());
        assert!(
            check_event_span(
                "2026-12-01",
                Some("2026-12-02"),
                Some("22:00"),
                Some("02:00"),
                false
            )
            .is_ok()
        );
        assert!(
            check_event_span(
                "2026-12-01",
                Some("2026-12-01"),
                Some("10:00"),
                Some("10:00"),
                false
            )
            .is_ok()
        );
        assert!(check_event_span("2026-12-03", Some("2026-12-01"), None, None, true).is_err());
        assert!(
            check_event_span(
                "2026-12-01",
                Some("2026-12-01"),
                Some("10:00"),
                Some("09:00"),
                false
            )
            .is_err()
        );
        assert!(check_event_span("2026-12-01", Some("soon"), None, None, true).is_err());
        // times compare as times, not as text
        let same_day =
            |s, e| check_event_span("2026-12-01", Some("2026-12-01"), Some(s), Some(e), false);
        assert!(same_day("9:00", "10:00").is_ok());
        assert!(same_day("09:00:00", "10:00").is_ok());
        assert!(same_day("10:00", "9:30").is_err());
    }
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod write_tests;
