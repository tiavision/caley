//! When the user was last in touch with each contact (`GET /contacts/last-touch`), by address: the latest mail from or
//! to it, or the latest event it is a guest or the organizer of. Computed at each request, stored nowhere.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::Query;
use chrono::{NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::parse_typed_entries;
use crate::calendar::{last_occurrence_day, people_in, viewer_today, viewer_tz};
use crate::db;
use crate::email_db;
use crate::oidc::{AppState, CurrentUser};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct LastTouchQuery {
    /// the viewer's IANA timezone (default, also for an unknown one: the server's)
    #[serde(default, deserialize_with = "viewer_tz")]
    #[param(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
}

/// The last day the user was in touch with one of their contacts' addresses.
#[derive(Serialize, ToSchema)]
pub(crate) struct LastTouch {
    /// lowercase
    email: String,
    /// `YYYY-MM-DD` in the viewer's timezone, never after today
    #[schema(format = Date)]
    day: String,
}

/// The day of the latest mail or event with each address of the user's contacts; addresses without either are left out.
/// Mail in junk, trash and drafts does not count, nor do events of hidden calendars or events to come.
#[utoipa::path(
    get,
    path = "/contacts/last-touch",
    params(LastTouchQuery),
    responses(
        (status = 200, body = Vec<LastTouch>),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn last_touch(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(LastTouchQuery { tz }): Query<LastTouchQuery>,
) -> Response {
    match days(&state, &user.user_id, tz).await {
        Ok(found) => Json(found).into_response(),
        Err(e) => {
            eprintln!("[contacts] last touch: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response()
        }
    }
}

async fn days(
    state: &AppState,
    user_id: &str,
    tz: Option<chrono_tz::Tz>,
) -> anyhow::Result<Vec<LastTouch>> {
    let addresses: HashSet<String> = db::contact_emails(&state.db, user_id)
        .await?
        .iter()
        .flat_map(|emails| parse_typed_entries(emails))
        .map(|e| e.value.trim().to_lowercase())
        .filter(|e| e.contains('@'))
        .collect();
    if addresses.is_empty() {
        return Ok(Vec::new());
    }
    let today = viewer_today(tz);
    let mut last: HashMap<String, NaiveDate> = HashMap::new();
    let mut touched = |email: String, day: NaiveDate| {
        let latest = last.entry(email).or_insert(day);
        *latest = day.max(*latest);
    };

    let now = Utc::now().timestamp();
    for (email, mailbox, at) in
        email_db::last_mail_with(&state.db, user_id, &addresses, now).await?
    {
        if matches!(
            email_db::mailbox_kind(&mailbox),
            "junk" | "trash" | "drafts"
        ) {
            continue;
        }
        let day = match tz {
            Some(tz) => tz.timestamp_opt(at, 0).single().map(|t| t.date_naive()),
            None => chrono::Local
                .timestamp_opt(at, 0)
                .single()
                .map(|t| t.date_naive()),
        };
        if let Some(day) = day {
            touched(email, day.min(today));
        }
    }

    let mut events = db::events_with_people(&state.db, user_id).await?;
    let accounts: HashSet<String> = events.iter().map(|e| e.account_id.clone()).collect();
    for account in accounts {
        let off = db::get_deactivated_calendars(&state.db, &account, &state.encryption_key).await?;
        events.retain(|e| e.account_id != account || !off.contains(&e.calendar_href));
    }
    // (expanding is synchronous work, off the async workers)
    let met = tokio::task::spawn_blocking(move || {
        let mut met = Vec::new();
        for event in &events {
            let mut people = people_in(&event.raw_ical);
            people.retain(|p| addresses.contains(p));
            if people.is_empty() {
                continue;
            }
            if let Some(day) = last_occurrence_day(event, today) {
                met.extend(people.into_iter().map(|p| (p, day)));
            }
        }
        met
    })
    .await?;
    for (email, day) in met {
        touched(email, day);
    }

    let mut found: Vec<LastTouch> = last
        .into_iter()
        .map(|(email, day)| LastTouch {
            email,
            day: day.format("%Y-%m-%d").to_string(),
        })
        .collect();
    found.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(found)
}

#[cfg(test)]
#[path = "last_touch_tests.rs"]
mod tests;
