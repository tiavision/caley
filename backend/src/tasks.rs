//! Tasks (VTODO): the task routes under `/api` (`/tasks`, `/tasks/days`, `/task`, `/task/status`, `/tasks/order`,
//! `/tasks/board`), served from the task cache (`db::task_db`, filled by the sync) and written to the CalDAV server
//! as in-place edits of the stored object (`caldav::tasks`).
//!
//! - A task is named by its `key`, `account_id|href` (the account and the object's href). An account id may hold a
//!   `|` itself (an OIDC subject such as `auth0|…`), so a key is split at the first `|` whose left part is one of the
//!   caller's accounts holding that href.
//! - Only collections that take tasks (`has_tasks`) and are active (not in `deactivated_calendars`) are listed.
//! - Dates are the viewer's (`tz`, an IANA name; default UTC): a time with a zone is shown in the viewer's zone, a
//!   floating time and a date as written.
//! - Every write of an existing object is `If-Match` its cached ETag (none cached: the object is read first); after
//!   a 412 the object is read again and the edit applied to the fresh copy for one more PUT; a second 412 is a 409.
//!   A new object is `If-None-Match: *`. Demo mode writes the cache only.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::Query;
use chrono::{Datelike as _, NaiveDate, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::{ApiError, StatusOk};
use crate::caldav::tasks::{
    TaskEdit, TaskStatus, TaskTime, TaskZone, apply_edit, complete, new_task, reopen, rule_value,
    sort_between,
};
use crate::caldav::{CalDavClient, Precondition, generate_new_uid, is_precondition_failed};
use crate::calendar::events::{delete_object, write_error};
use crate::calendar::{MAX_DAYS, owned_account, require_account_client, require_writable};
use crate::db::{self, CalDavAccount, task_db::TaskRow};
use crate::oidc::{AppState, CurrentUser};
use crate::sse::{SseMessage, TaskSse};
use crate::sync::SyncTrigger;
use crate::task_reminders;

/// At most this many tasks in the `completed` smart list.
const MAX_COMPLETED: usize = 200;
/// The longest URL a task may be given.
const MAX_URL: usize = 4096;
/// The colour of a list without one (as the calendars').
const NEUTRAL_COLOR: &str = "var(--tm-text-muted)";

// ── JSON types ────────────────────────────────────────────────────────────────

/// A task's status.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TaskStatusJson {
    NeedsAction,
    InProcess,
    Completed,
    Cancelled,
}

impl From<TaskStatus> for TaskStatusJson {
    fn from(s: TaskStatus) -> Self {
        match s {
            TaskStatus::NeedsAction => TaskStatusJson::NeedsAction,
            TaskStatus::InProcess => TaskStatusJson::InProcess,
            TaskStatus::Completed => TaskStatusJson::Completed,
            TaskStatus::Cancelled => TaskStatusJson::Cancelled,
        }
    }
}

impl From<TaskStatusJson> for TaskStatus {
    fn from(s: TaskStatusJson) -> Self {
        match s {
            TaskStatusJson::NeedsAction => TaskStatus::NeedsAction,
            TaskStatusJson::InProcess => TaskStatus::InProcess,
            TaskStatusJson::Completed => TaskStatus::Completed,
            TaskStatusJson::Cancelled => TaskStatus::Cancelled,
        }
    }
}

/// How a task repeats: its rule's FREQ (`other` for one shorter than a day).
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Repeats {
    Daily,
    Weekly,
    Monthly,
    Yearly,
    Other,
}

/// A DUE or DTSTART: a date, or a date and time.
///
/// In answers a time with a zone is in the viewer's zone (`tz` the viewer's, so it can be sent back as it is), a
/// floating time and a date as written (`tz` null). Sent: `tz` null is floating time (a date without `time`),
/// `UTC` or an IANA name a time in that zone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, ToSchema)]
pub struct TaskTimeJson {
    /// `YYYY-MM-DD`
    #[schema(format = Date)]
    pub date: String,
    /// `HH:MM`; null for a date
    #[serde(default)]
    #[schema(required)]
    pub time: Option<String>,
    /// the zone `date` and `time` are in; null for floating time and dates
    #[serde(default)]
    #[schema(required)]
    pub tz: Option<String>,
}

/// A task (the current occurrence of a repeating one). Dates in the viewer's zone (`tz`).
#[derive(Serialize, Clone, Debug, ToSchema)]
pub struct Task {
    /// `account_id|href`: names the task in every write
    pub key: String,
    pub uid: String,
    pub account_id: String,
    /// the task's list (collection)
    pub calendar_href: String,
    /// the calendar object's href
    pub href: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub status: TaskStatusJson,
    /// 0 none, 1–4 high, 5 medium, 6–9 low
    pub priority: u8,
    /// PERCENT-COMPLETE, 0–100
    pub percent: u8,
    #[schema(required)]
    pub due: Option<TaskTimeJson>,
    #[schema(required)]
    pub dtstart: Option<TaskTimeJson>,
    /// when it was completed, RFC 3339 (UTC)
    #[schema(required)]
    pub completed: Option<String>,
    /// the parent task's UID (RELATED-TO, RELTYPE=PARENT or none)
    #[schema(required)]
    pub parent_uid: Option<String>,
    /// X-APPLE-SORT-ORDER: the order in its list and its board column (smaller first)
    #[schema(required)]
    pub sort_order: Option<i64>,
    /// CATEGORIES (tags)
    pub categories: Vec<String>,
    /// the RRULE's value
    #[schema(required)]
    pub rrule: Option<String>,
    #[schema(required)]
    pub repeats: Option<Repeats>,
    /// it has a VALARM
    pub has_alarm: bool,
    /// X-OC-HIDESUBTASKS: its subtasks are collapsed
    pub hide_subtasks: bool,
    /// the list's colour (a CSS variable for a list without one)
    pub color: String,
    pub list_name: String,
    /// its list is read-only (`CalendarJson.read_only`): shown, not changed
    pub read_only: bool,
    /// an open task whose date (DUE, else DTSTART) is before the viewer's today: by how many days; else 0
    pub days_late: i64,
    /// the URL property (where the task came from: a mail in Caley is `{origin}/mail/?mid=<Message-ID>`)
    #[schema(required)]
    pub url: Option<String>,
    /// the Message-ID (without `<>`) of the mail `url` links to: a Caley mail link (any origin, with or without a
    /// language prefix); else null
    #[schema(required)]
    pub mail_mid: Option<String>,
}

/// A day of `/tasks/days` with its tasks: open ones first (dates before times, then by time), completed ones
/// after them.
#[derive(Serialize, ToSchema)]
pub struct TaskDayJson {
    /// `YYYY-MM-DD`
    pub date_iso: String,
    pub is_today: bool,
    pub tasks: Vec<Task>,
}

// ── Viewer's dates ────────────────────────────────────────────────────────────

fn time_json(t: &TaskTime, tz: chrono_tz::Tz) -> TaskTimeJson {
    let fmt_date = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    match (t.time, &t.zone) {
        (None, _) => TaskTimeJson {
            date: fmt_date(t.date),
            time: None,
            tz: None,
        },
        (Some(time), TaskZone::Floating) => TaskTimeJson {
            date: fmt_date(t.date),
            time: Some(time.format("%H:%M").to_string()),
            tz: None,
        },
        (Some(_), _) => {
            let local = t.to_utc(tz).with_timezone(&tz);
            TaskTimeJson {
                date: fmt_date(local.date_naive()),
                time: Some(local.format("%H:%M").to_string()),
                tz: Some(tz.name().to_owned()),
            }
        }
    }
}

/// The edit with each sent date-time in the zone the stored value has: times are answered in the viewer's zone
/// (`time_json`), so a time sent back (a task dragged to another day) would otherwise replace a task's own TZID
/// with the viewer's. A sent time in the viewer's zone (or UTC) is turned into the same instant in the stored
/// value's zone (UTC or a named zone); DATE values, floating times, and values with no stored date-time stay as sent.
fn in_stored_zones(edit: &TaskEdit, raw: &str, viewer: chrono_tz::Tz) -> TaskEdit {
    let Some(stored) = crate::caldav::tasks::parse_task(raw) else {
        return edit.clone();
    };
    let keep =
        |sent: &Option<Option<TaskTime>>, old: &Option<TaskTime>| -> Option<Option<TaskTime>> {
            let (Some(Some(new)), Some(old)) = (sent, old) else {
                return sent.clone();
            };
            let sent_in_viewer = match &new.zone {
                TaskZone::Utc => true,
                TaskZone::Named(name) => name == viewer.name(),
                TaskZone::Floating => false,
            };
            if new.time.is_none() || old.time.is_none() || !sent_in_viewer || old.zone == new.zone {
                return sent.clone();
            }
            let instant = new.to_utc(viewer);
            let moved = match &old.zone {
                TaskZone::Utc => instant.naive_utc(),
                TaskZone::Named(name) => match name.parse::<chrono_tz::Tz>() {
                    Ok(tz) => instant.with_timezone(&tz).naive_local(),
                    Err(_) => return sent.clone(),
                },
                TaskZone::Floating => return sent.clone(),
            };
            Some(Some(TaskTime {
                date: moved.date(),
                time: Some(moved.time()),
                zone: old.zone.clone(),
            }))
        };
    TaskEdit {
        due: keep(&edit.due, &stored.due),
        dtstart: keep(&edit.dtstart, &stored.dtstart),
        ..edit.clone()
    }
}

/// A time as sent: 400 text for one that cannot be read.
fn parse_time_json(t: &TaskTimeJson) -> Result<TaskTime, String> {
    let date = NaiveDate::parse_from_str(&t.date, "%Y-%m-%d")
        .map_err(|_| format!("invalid date `{}` (YYYY-MM-DD)", t.date))?;
    let time = match t.time.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(
            NaiveTime::parse_from_str(s, "%H:%M")
                .or_else(|_| NaiveTime::parse_from_str(s, "%H:%M:%S"))
                .map_err(|_| format!("invalid time `{s}` (HH:MM)"))?,
        ),
    };
    let zone = match (time, t.tz.as_deref().filter(|s| !s.is_empty())) {
        (None, _) | (_, None) => TaskZone::Floating,
        (_, Some("UTC")) => TaskZone::Utc,
        (_, Some(name)) => {
            name.parse::<chrono_tz::Tz>()
                .map_err(|_| format!("unknown time zone `{name}`"))?;
            TaskZone::Named(name.to_owned())
        }
    };
    Ok(TaskTime { date, time, zone })
}

fn repeats(rrule: Option<&str>) -> Option<Repeats> {
    let rule = rrule?.to_ascii_uppercase();
    let freq = rule
        .split(';')
        .find_map(|part| part.strip_prefix("FREQ="))
        .unwrap_or("");
    Some(match freq {
        "DAILY" => Repeats::Daily,
        "WEEKLY" => Repeats::Weekly,
        "MONTHLY" => Repeats::Monthly,
        "YEARLY" => Repeats::Yearly,
        _ => Repeats::Other,
    })
}

/// The task's date in the viewer's zone: DUE, else DTSTART.
fn task_date(row: &TaskRow, tz: chrono_tz::Tz) -> Option<NaiveDate> {
    row.due()
        .or_else(|| row.dtstart())
        .map(|t| t.local_date(tz))
}

/// What a list shows of its collection: colour and name.
#[derive(Clone)]
struct ListInfo {
    color: String,
    name: String,
    /// Caley writes nothing to the list (`CalendarJson.read_only`)
    read_only: bool,
}

/// The viewer: zone and today.
#[derive(Clone, Copy)]
struct Viewer {
    tz: chrono_tz::Tz,
    today: NaiveDate,
}

impl Viewer {
    fn new(tz: Option<chrono_tz::Tz>) -> Self {
        let tz = tz.unwrap_or(chrono_tz::UTC);
        Viewer {
            tz,
            today: Utc::now().with_timezone(&tz).date_naive(),
        }
    }
}

fn task_json(row: &TaskRow, list: Option<&ListInfo>, viewer: Viewer) -> Task {
    let status = row.status();
    let days_late = match task_date(row, viewer.tz) {
        Some(d) if !status.is_done() && d < viewer.today => (viewer.today - d).num_days(),
        _ => 0,
    };
    Task {
        key: format!("{}|{}", row.account_id, row.href),
        uid: row.uid.clone(),
        account_id: row.account_id.clone(),
        calendar_href: row.calendar_href.clone(),
        href: row.href.clone(),
        summary: row.summary.clone(),
        description: row.description.clone(),
        location: row.location.clone(),
        status: status.into(),
        priority: row.priority.clamp(0, 9) as u8,
        percent: row.percent.clamp(0, 100) as u8,
        due: row.due().map(|t| time_json(&t, viewer.tz)),
        dtstart: row.dtstart().map(|t| time_json(&t, viewer.tz)),
        completed: row
            .completed()
            .map(|c| c.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        parent_uid: row.parent_uid.clone(),
        sort_order: row.sort_order,
        categories: row.categories(),
        rrule: row.rrule.clone(),
        repeats: repeats(row.rrule.as_deref()),
        has_alarm: row.has_alarm,
        hide_subtasks: row.hide_subtasks,
        color: list.map_or(NEUTRAL_COLOR.to_owned(), |l| l.color.clone()),
        list_name: list.map(|l| l.name.clone()).unwrap_or_default(),
        read_only: list.is_some_and(|l| l.read_only),
        days_late,
        url: row.url.clone(),
        mail_mid: row.mail_mid.clone(),
    }
}

// ── Reading ───────────────────────────────────────────────────────────────────

type ListKey = (String, String);

/// The user's task lists: every collection that takes tasks (`active` whether it is shown).
async fn task_lists(
    state: &AppState,
    user_id: &str,
) -> anyhow::Result<HashMap<ListKey, (ListInfo, bool)>> {
    let calendars = db::get_cached_calendars(&state.db, user_id).await?;
    let mut deactivated: HashMap<String, HashSet<String>> = HashMap::new();
    let mut lists = HashMap::new();
    for c in calendars.into_iter().filter(|c| c.has_tasks) {
        if !deactivated.contains_key(&c.account_id) {
            let set =
                db::get_deactivated_calendars(&state.db, &c.account_id, &state.encryption_key)
                    .await
                    .unwrap_or_default();
            deactivated.insert(c.account_id.clone(), set);
        }
        let active = !deactivated[&c.account_id].contains(&c.href);
        let read_only = c.read_only();
        let color = c
            .color
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| NEUTRAL_COLOR.to_owned());
        lists.insert(
            (c.account_id, c.href),
            (
                ListInfo {
                    color,
                    name: c.name,
                    read_only,
                },
                active,
            ),
        );
    }
    Ok(lists)
}

/// The tasks of the user's active task lists, with the lists.
async fn visible_tasks(
    state: &AppState,
    user_id: &str,
) -> anyhow::Result<(Vec<TaskRow>, HashMap<ListKey, ListInfo>)> {
    let lists: HashMap<ListKey, ListInfo> = task_lists(state, user_id)
        .await?
        .into_iter()
        .filter(|(_, (_, active))| *active)
        .map(|(k, (info, _))| (k, info))
        .collect();
    let rows = db::task_db::user_tasks(&state.db, user_id)
        .await?
        .into_iter()
        .filter(|r| lists.contains_key(&(r.account_id.clone(), r.calendar_href.clone())))
        .collect();
    Ok((rows, lists))
}

/// A Message-ID as a mail link names it: without `<>`.
pub(crate) fn bare_message_id(mid: &str) -> String {
    let mid = mid.trim();
    let mid = mid.strip_prefix('<').unwrap_or(mid);
    mid.strip_suffix('>').unwrap_or(mid).trim().to_owned()
}

fn list_of<'a>(lists: &'a HashMap<ListKey, ListInfo>, row: &TaskRow) -> Option<&'a ListInfo> {
    lists.get(&(row.account_id.clone(), row.calendar_href.clone()))
}

fn database_error(e: impl std::fmt::Display) -> Response {
    eprintln!("[tasks] database error: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response()
}

fn bad_request(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(ApiError::new(msg))).into_response()
}

fn not_found(msg: &str) -> Response {
    (StatusCode::NOT_FOUND, Json(ApiError::new(msg))).into_response()
}

/// The smart lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug, ToSchema)]
#[schema(rename_all = "lowercase")]
pub enum SmartList {
    /// open tasks whose date (DUE, else DTSTART) is today or earlier
    Today,
    /// open tasks with a date
    Scheduled,
    /// open tasks of priority 1–4
    Important,
    /// completed tasks, the latest first, at most 200
    Completed,
    /// open tasks made from a mail (`mail_mid`)
    Mail,
}

impl std::str::FromStr for SmartList {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "today" => SmartList::Today,
            "scheduled" => SmartList::Scheduled,
            "important" => SmartList::Important,
            "completed" => SmartList::Completed,
            "mail" => SmartList::Mail,
            _ => {
                return Err(format!(
                    "invalid smart list `{s}` (today, scheduled, important, mail or completed)"
                ));
            }
        })
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TasksQuery {
    /// a task list, `account_id|calendar_href` (else every active task list)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    list: Option<String>,
    /// a smart list over every active task list (instead of `list`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    #[param(inline)]
    smart: Option<SmartList>,
    /// `true`: also the completed and cancelled tasks, after the open ones, the latest first (not for `smart`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    completed: Option<bool>,
    /// only the tasks made from the mail of this Message-ID (`mail_mid`; with or without `<>`), open and done
    /// (`completed` is implied), in every active task list (not with `list` or `smart`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    mid: Option<String>,
    /// only the task of this UID, open or done (`completed` is implied), in every active task list: what a link to a
    /// task names (not with `list`, `smart` or `mid`)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    uid: Option<String>,
    /// the viewer's IANA timezone (default, also for an unknown one: UTC)
    #[serde(default, deserialize_with = "crate::calendar::viewer_tz")]
    #[param(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
}

/// Open tasks: by date (instant; none last), then priority (high first, none last), then the order they were
/// made in (CREATED: tasks added one after another stay in that order), then summary.
fn by_date(a: &TaskRow, b: &TaskRow, tz: chrono_tz::Tz) -> std::cmp::Ordering {
    let instant = |r: &TaskRow| r.due().or_else(|| r.dtstart()).map(|t| t.to_utc(tz));
    let prio = |r: &TaskRow| if r.priority <= 0 { 10 } else { r.priority };
    match (instant(a), instant(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
    .then_with(|| prio(a).cmp(&prio(b)))
    .then_with(|| a.created_utc.cmp(&b.created_utc))
    .then_with(|| a.summary.cmp(&b.summary))
}

/// A list's own order: sort order (none last), then as [`by_date`].
fn by_sort_order(a: &TaskRow, b: &TaskRow, tz: chrono_tz::Tz) -> std::cmp::Ordering {
    match (a.sort_order, b.sort_order) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
    .then_with(|| by_date(a, b, tz))
}

/// The order a task list's answer has (`list_tasks`): open tasks in their own order, then the done ones.
fn by_list_order(a: &TaskRow, b: &TaskRow, tz: chrono_tz::Tz) -> std::cmp::Ordering {
    match (a.status().is_done(), b.status().is_done()) {
        (false, false) => by_sort_order(a, b, tz),
        (true, true) => by_completion(a, b),
        (done, _) => done.cmp(&!done),
    }
}

/// The latest completed first (cancelled ones, without a completion, last).
fn by_completion(a: &TaskRow, b: &TaskRow) -> std::cmp::Ordering {
    b.completed_utc
        .cmp(&a.completed_utc)
        .then_with(|| a.summary.cmp(&b.summary))
}

/// The tasks of a task list (`list`), a smart list (`smart`) or of every active task list (neither): open tasks
/// in the list's order (a task list: its sort order; else by date), then, with `completed=true`, the done ones.
/// Subtasks are tasks of their own (`parent_uid`).
#[utoipa::path(
    get,
    path = "/tasks",
    params(TasksQuery),
    responses(
        (status = 200, body = Vec<Task>),
        (status = 400, body = ApiError, description = "two of `list`, `smart`, `mid` and `uid` together"),
        (status = 404, body = ApiError, description = "`list` is none of the caller's task lists")
    )
)]
pub async fn list_tasks(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TasksQuery {
        list,
        smart,
        completed,
        mid,
        uid,
        tz,
    }): Query<TasksQuery>,
) -> Response {
    let mid = mid.as_deref().map(bare_message_id);
    if [
        list.is_some(),
        smart.is_some(),
        mid.is_some(),
        uid.is_some(),
    ]
    .iter()
    .filter(|x| **x)
    .count()
        > 1
    {
        return bad_request("two of `list`, `smart`, `mid` and `uid` together");
    }
    let completed = if mid.is_some() || uid.is_some() {
        Some(true)
    } else {
        completed
    };
    let viewer = Viewer::new(tz);
    let (rows, lists) = match visible_tasks(&state, &user.user_id).await {
        Ok(r) => r,
        Err(e) => return database_error(e),
    };
    let list = match list {
        None => None,
        Some(key) => match resolve_list(&state, &user, &key).await {
            Some((account, href)) => Some((account.account_id.clone(), href)),
            None => return not_found("no such task list"),
        },
    };
    let (mut open, mut done): (Vec<TaskRow>, Vec<TaskRow>) = rows
        .into_iter()
        .filter(|r| {
            list.as_ref()
                .is_none_or(|(a, h)| r.account_id == *a && r.calendar_href == *h)
                && mid
                    .as_deref()
                    .is_none_or(|m| r.mail_mid.as_deref() == Some(m))
                && uid.as_deref().is_none_or(|u| r.uid == u)
        })
        .partition(|r| !r.status().is_done());
    let tz = viewer.tz;
    let rows: Vec<TaskRow> = match smart {
        Some(SmartList::Completed) => {
            done.retain(|r| r.status() == TaskStatus::Completed);
            done.sort_by(by_completion);
            done.truncate(MAX_COMPLETED);
            done
        }
        Some(smart) => {
            open.retain(|r| match smart {
                SmartList::Today => task_date(r, tz).is_some_and(|d| d <= viewer.today),
                SmartList::Scheduled => task_date(r, tz).is_some(),
                SmartList::Mail => r.mail_mid.is_some(),
                _ => (1..=4).contains(&r.priority),
            });
            open.sort_by(|a, b| by_date(a, b, tz));
            open
        }
        None => {
            if list.is_some() {
                open.sort_by(|a, b| by_sort_order(a, b, tz));
            } else {
                open.sort_by(|a, b| by_date(a, b, tz));
            }
            if completed == Some(true) {
                done.sort_by(by_completion);
                open.extend(done);
            }
            open
        }
    };
    let tasks: Vec<Task> = rows
        .iter()
        .map(|r| task_json(r, list_of(&lists, r), viewer))
        .collect();
    Json(tasks).into_response()
}

/// The tasks of the user's active lists that `reads` takes (account, href): the open ones by date, or the completed
/// ones, the latest first.
pub(crate) async fn tasks_of(
    state: &AppState,
    user_id: &str,
    tz: chrono_tz::Tz,
    completed: bool,
    reads: impl Fn(&str, &str) -> bool,
) -> anyhow::Result<Vec<Task>> {
    let viewer = Viewer::new(Some(tz));
    let (mut rows, lists) = visible_tasks(state, user_id).await?;
    rows.retain(|r| {
        reads(&r.account_id, &r.calendar_href)
            && match r.status() {
                TaskStatus::Completed => completed,
                status => !completed && !status.is_done(),
            }
    });
    if completed {
        rows.sort_by(by_completion);
    } else {
        rows.sort_by(|a, b| by_date(a, b, tz));
    }
    Ok(rows
        .iter()
        .map(|r| task_json(r, list_of(&lists, r), viewer))
        .collect())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TaskDaysQuery {
    /// first day, `YYYY-MM-DD` (default: Monday of the current week)
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    #[param(value_type = Option<String>, format = Date)]
    start: Option<NaiveDate>,
    /// last day, `YYYY-MM-DD` (default: Sunday of the current week); at most 366 days after `start`
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    #[param(value_type = Option<String>, format = Date)]
    end: Option<NaiveDate>,
    /// the viewer's IANA timezone (default, also for an unknown one: UTC)
    #[serde(default, deserialize_with = "crate::calendar::viewer_tz")]
    #[param(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
}

/// The day a task is shown on in the calendar, in the viewer's zone: an open task on its date (DUE, else DTSTART),
/// an overdue one on today; a completed one on the day it was completed (its date without COMPLETED). None for a
/// task without DUE and DTSTART, and for a cancelled one.
fn calendar_day(row: &TaskRow, viewer: Viewer) -> Option<NaiveDate> {
    let date = task_date(row, viewer.tz)?;
    match row.status() {
        TaskStatus::Cancelled => None,
        TaskStatus::Completed => Some(
            row.completed()
                .map_or(date, |c| c.with_timezone(&viewer.tz).date_naive()),
        ),
        _ => Some(date.max(viewer.today)),
    }
}

/// A day's order: open before done; open ones: dates before times, by time, priority, summary; done ones by
/// completion.
fn day_order(a: &TaskRow, b: &TaskRow, tz: chrono_tz::Tz) -> std::cmp::Ordering {
    let done = |r: &TaskRow| r.status().is_done();
    let time = |r: &TaskRow| {
        r.due()
            .or_else(|| r.dtstart())
            .and_then(|t| t.time.map(|_| t.to_utc(tz)))
    };
    done(a).cmp(&done(b)).then_with(|| {
        if done(a) {
            a.completed_utc.cmp(&b.completed_utc)
        } else {
            time(a).cmp(&time(b)).then_with(|| by_date(a, b, tz))
        }
    })
}

/// The tasks of the calendar's days, one entry per day from `start` to `end` (as `/events`): open tasks on their
/// date (DUE, else DTSTART), overdue ones on today (`days_late`), completed ones on the day they were completed;
/// tasks without DUE and DTSTART and cancelled ones are on no day. Only active task lists.
#[utoipa::path(
    get,
    path = "/tasks/days",
    params(TaskDaysQuery),
    responses(
        (status = 200, description = "one entry per day from `start` to `end`", body = Vec<TaskDayJson>),
        (status = 400, body = ApiError, description = "`end` before `start`, or more than 366 days")
    )
)]
pub async fn list_task_days(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TaskDaysQuery { start, end, tz }): Query<TaskDaysQuery>,
) -> Response {
    let viewer = Viewer::new(tz);
    let week_start =
        viewer.today - TimeDelta::days(viewer.today.weekday().num_days_from_monday() as i64);
    let start = start.unwrap_or(week_start);
    let end = end.unwrap_or(week_start + TimeDelta::days(6));
    if end < start || (end - start).num_days() >= MAX_DAYS {
        return bad_request("`end` must be from `start` to 366 days after it");
    }
    let (rows, lists) = match visible_tasks(&state, &user.user_id).await {
        Ok(r) => r,
        Err(e) => return database_error(e),
    };
    let mut by_day: HashMap<NaiveDate, Vec<&TaskRow>> = HashMap::new();
    for row in &rows {
        if let Some(day) = calendar_day(row, viewer).filter(|d| (start..=end).contains(d)) {
            by_day.entry(day).or_default().push(row);
        }
    }
    let days: Vec<TaskDayJson> = (0..=(end - start).num_days())
        .map(|i| {
            let day = start + TimeDelta::days(i);
            let mut tasks = by_day.remove(&day).unwrap_or_default();
            tasks.sort_by(|a, b| day_order(a, b, viewer.tz));
            TaskDayJson {
                date_iso: day.format("%Y-%m-%d").to_string(),
                is_today: day == viewer.today,
                tasks: tasks
                    .into_iter()
                    .map(|r| task_json(r, list_of(&lists, r), viewer))
                    .collect(),
            }
        })
        .collect();
    Json(days).into_response()
}

/// A task's reminder: when its notification is due.
#[derive(Serialize, ToSchema)]
pub struct TaskReminder {
    /// the notification's tag, the one a device's pushed reminder has too
    pub tag: String,
    pub summary: String,
    /// when it is due to be shown, epoch seconds
    pub fire_at: i64,
    /// the task's DUE, else its DTSTART, in the viewer's zone
    #[schema(required)]
    pub due: Option<TaskTimeJson>,
    /// the Tasks page with the task open (a path without the language)
    pub url: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TaskRemindersQuery {
    /// the viewer's IANA timezone (default, also for an unknown one: UTC)
    #[serde(default, deserialize_with = "crate::calendar::viewer_tz")]
    #[param(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
}

/// How far back and ahead `/tasks/reminders` goes: back for a page that slept over one, ahead for one that asks
/// again every hour.
const REMINDERS_BACK: i64 = 12 * 60 * 60;
const REMINDERS_AHEAD: i64 = 24 * 60 * 60;
/// At most this many reminders in an answer.
const MAX_REMINDERS: usize = 200;

/// The reminders of the open tasks of every active task list, from 12 hours ago to 24 hours ahead, by time: at a
/// task's own alarms, else when it is due (a day without a time: at 9:00).
#[utoipa::path(
    get,
    path = "/tasks/reminders",
    params(TaskRemindersQuery),
    responses((status = 200, body = Vec<TaskReminder>))
)]
pub async fn list_task_reminders(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TaskRemindersQuery { tz }): Query<TaskRemindersQuery>,
) -> Response {
    let tz = tz.unwrap_or(chrono_tz::UTC);
    let now = Utc::now().timestamp();
    let lists = match task_lists(&state, &user.user_id).await {
        Ok(l) => l,
        Err(e) => return database_error(e),
    };
    let rows = match db::task_db::tasks_to_remind(&state.db, &user.user_id, now).await {
        Ok(r) => r,
        Err(e) => return database_error(e),
    };
    let mut out = Vec::new();
    for row in rows {
        let list = (row.account_id.clone(), row.calendar_href.clone());
        if !lists.get(&list).is_some_and(|(_, active)| *active) {
            continue;
        }
        let fires = task_reminders::fire_times(&row, tz);
        for fire in fires.range(now - REMINDERS_BACK..=now + REMINDERS_AHEAD) {
            out.push(TaskReminder {
                tag: task_reminders::tag(&row.uid, *fire),
                summary: row.summary.clone(),
                fire_at: *fire,
                due: row
                    .due()
                    .or_else(|| row.dtstart())
                    .map(|t| time_json(&t, tz)),
                url: task_reminders::url(&row.uid),
            });
        }
    }
    out.sort_by_key(|r| r.fire_at);
    // the ones ahead matter most: of too many, the oldest go
    let past = out.partition_point(|r| r.fire_at < now);
    out.drain(..out.len().saturating_sub(MAX_REMINDERS).min(past));
    out.truncate(MAX_REMINDERS);
    Json(out).into_response()
}

// ── Keys ──────────────────────────────────────────────────────────────────────

/// How many places a key is tried at: account ids with up to three `|` (an OIDC `sub` such as `auth0|42`).
const MAX_KEY_SPLITS: usize = 4;

/// The tasks `PUT /tasks/order` and `/tasks/board` take at most.
const MAX_ORDER: usize = 2000;

/// The places `key` may be split at `|`: (account id, rest), the leftmost first, at most [`MAX_KEY_SPLITS`].
fn splits(key: &str) -> impl Iterator<Item = (&str, &str)> {
    key.match_indices('|')
        .take(MAX_KEY_SPLITS)
        .map(move |(i, _)| (&key[..i], &key[i + 1..]))
}

/// The caller's task `key` (`account_id|href`): the account and the cached task.
async fn resolve_key(
    state: &AppState,
    user: &CurrentUser,
    key: &str,
) -> Option<(CalDavAccount, TaskRow)> {
    for (account_id, href) in splits(key) {
        if account_id.is_empty() || href.is_empty() {
            continue;
        }
        let Ok(account) = owned_account(state, &user.user_id, account_id).await else {
            continue;
        };
        if let Ok(Some(row)) = db::task_db::get_task(&state.db, account.id(), href).await {
            return Some((account, row));
        }
    }
    None
}

/// The caller's task list `key` (`account_id|calendar_href`): the account and the collection's href.
async fn resolve_list(
    state: &AppState,
    user: &CurrentUser,
    key: &str,
) -> Option<(CalDavAccount, String)> {
    let calendars = db::get_cached_calendars(&state.db, &user.user_id)
        .await
        .ok()?;
    for (account_id, href) in splits(key) {
        let Some(cal) = calendars
            .iter()
            .find(|c| c.account_id == account_id && c.href == href && c.has_tasks)
        else {
            continue;
        };
        if let Ok(account) = owned_account(state, &user.user_id, &cal.account_id).await {
            return Some((account, href.to_owned()));
        }
    }
    None
}

// ── Writing ───────────────────────────────────────────────────────────────────

/// Why a write failed.
enum WriteFailure {
    /// the edit cannot be applied to the object (400)
    Edit(String),
    /// the CalDAV server refused it, or changed it twice meanwhile (409)
    Write(anyhow::Error),
}

impl WriteFailure {
    fn into_response(self) -> Response {
        match self {
            WriteFailure::Edit(msg) => bad_request(msg),
            WriteFailure::Write(e) => {
                eprintln!("[tasks] write failed: {e}");
                write_error("Failed to save the task", &e)
            }
        }
    }
}

/// The object `href` and its ETag: the cached copy when its ETag is known (demo mode: always), else read from
/// the server.
async fn stored_object(
    state: &AppState,
    client: &CalDavClient,
    row: &TaskRow,
) -> anyhow::Result<(String, Option<String>)> {
    if state.demo_mode || !row.etag.is_empty() {
        let etag = (!row.etag.is_empty()).then(|| row.etag.clone());
        return Ok((row.raw_ical.clone(), etag));
    }
    client.get_event_tagged(&row.href).await
}

/// PUTs `build(stored object)` over the task's object, `If-Match` its ETag; after a 412 reads it again and applies
/// `build` to the fresh copy for one more PUT. Caches what was written and tells the pages. The task as cached.
async fn write_task(
    state: &AppState,
    user: &CurrentUser,
    account: &CalDavAccount,
    client: &CalDavClient,
    row: &TaskRow,
    build: impl Fn(&str) -> anyhow::Result<String>,
) -> Result<TaskRow, WriteFailure> {
    let (raw, etag) = stored_object(state, client, row)
        .await
        .map_err(WriteFailure::Write)?;
    let ical = build(&raw).map_err(|e| WriteFailure::Edit(e.to_string()))?;
    let (ical, etag) = match client
        .put_event(&row.href, &ical, Precondition::matching(etag.as_deref()))
        .await
    {
        Ok(etag) => (ical, etag),
        Err(e) if is_precondition_failed(&e) => {
            let (raw, etag) = client
                .get_event_tagged(&row.href)
                .await
                .map_err(WriteFailure::Write)?;
            let ical = build(&raw).map_err(|e| WriteFailure::Edit(e.to_string()))?;
            let etag = client
                .put_event(&row.href, &ical, Precondition::matching(etag.as_deref()))
                .await
                .map_err(WriteFailure::Write)?;
            (ical, etag)
        }
        Err(e) => return Err(WriteFailure::Write(e)),
    };
    let stored = cache_written(
        state,
        user,
        account,
        &row.calendar_href,
        &row.href,
        etag.as_deref(),
        &ical,
    )
    .await;
    stored.ok_or_else(|| WriteFailure::Edit("the object holds no task any more".into()))
}

/// The object `href` as the server has it now, and its ETag (demo mode: the cached copy).
async fn fresh_object(
    state: &AppState,
    client: &CalDavClient,
    row: &TaskRow,
) -> anyhow::Result<(String, Option<String>)> {
    if state.demo_mode {
        return stored_object(state, client, row).await;
    }
    client.get_event_tagged(&row.href).await
}

/// Moves the task's object to `new_href` (another list): `build` applied to a fresh read of the old object is
/// PUT there, then the old object is deleted `If-Match` the ETag read. When it changed meanwhile (412), the copy
/// is built again from a fresh read and the old object deleted once more; a second 412 removes the copy and is
/// the error (409). The object written and its ETag.
async fn move_object(
    state: &AppState,
    client: &CalDavClient,
    row: &TaskRow,
    new_href: &str,
    build: impl Fn(&str) -> anyhow::Result<String>,
) -> Result<(String, Option<String>), WriteFailure> {
    // the copy's ETag once it is written
    let mut copy: Option<Option<String>> = None;
    let failure = loop {
        let (raw, etag) = match fresh_object(state, client, row).await {
            Ok(fresh) => fresh,
            Err(e) => break WriteFailure::Write(e),
        };
        let ical = match build(&raw) {
            Ok(ical) => ical,
            Err(e) => break WriteFailure::Edit(e.to_string()),
        };
        let precondition = match &copy {
            None => Precondition::New,
            Some(etag) => Precondition::matching(etag.as_deref()),
        };
        let new_etag = match client.put_event(new_href, &ical, precondition).await {
            Ok(etag) => etag,
            Err(e) => break WriteFailure::Write(e),
        };
        let retried = copy.is_some();
        copy = Some(new_etag.clone());
        match client.delete_event(&row.href, etag.as_deref()).await {
            Ok(()) => return Ok((ical, new_etag)),
            Err(e) if !retried && is_precondition_failed(&e) => continue,
            Err(e) => break WriteFailure::Write(e),
        }
    };
    if let Some(etag) = copy
        && let Err(e) = client.delete_event(new_href, etag.as_deref()).await
    {
        eprintln!("[tasks] removing the copy of a task not moved failed: {e}");
    }
    Err(failure)
}

/// Caches an object just written (its ETag, or empty so the next sync reads it again), tells the pages and starts
/// a sync. The task cached.
async fn cache_written(
    state: &AppState,
    user: &CurrentUser,
    account: &CalDavAccount,
    calendar_href: &str,
    href: &str,
    etag: Option<&str>,
    ical: &str,
) -> Option<TaskRow> {
    let row = match db::task_db::upsert_cached_task(
        &state.db,
        account.id(),
        calendar_href,
        href,
        etag.unwrap_or(""),
        ical,
    )
    .await
    {
        Ok(row) => row,
        Err(e) => {
            eprintln!("[tasks] caching the task written failed: {e}");
            None
        }
    };
    if let Some(row) = &row {
        state
            .sse_broadcaster
            .send(&user.user_id, SseMessage::TaskUpdated(sse_of(row)));
    }
    state
        .sync_manager
        .trigger(&user.user_id, SyncTrigger::Incremental);
    row
}

fn sse_of(row: &TaskRow) -> TaskSse {
    TaskSse {
        key: format!("{}|{}", row.account_id, row.href),
        account_id: row.account_id.clone(),
        calendar_href: row.calendar_href.clone(),
        href: row.href.clone(),
        uid: row.uid.clone(),
    }
}

/// The answer for a task written: the task, with its list.
async fn task_answer(state: &AppState, user: &CurrentUser, row: &TaskRow, viewer: Viewer) -> Task {
    let lists = task_lists(state, &user.user_id).await.unwrap_or_default();
    let list = lists
        .get(&(row.account_id.clone(), row.calendar_href.clone()))
        .map(|(info, _)| info);
    task_json(row, list, viewer)
}

/// `Some(x)` for a present field, including `null` (`Some(None)`); a missing one is `None` (`#[serde(default)]`).
fn double_option<'de, D, T>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

/// The viewer's zone for a write's answer.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TzQuery {
    /// the viewer's IANA timezone, for the dates in the answer (default, also for an unknown one: UTC)
    #[serde(default, deserialize_with = "crate::calendar::viewer_tz")]
    #[param(value_type = Option<String>)]
    pub(crate) tz: Option<chrono_tz::Tz>,
}

/// A task to create (no `href`) or change (`href`). Fields left out stay as they are (a new task: unset); `null`
/// removes a field that may be removed.
#[derive(Default, Deserialize, ToSchema)]
pub struct TaskBody {
    pub account_id: String,
    /// the list: required to create; to change, another list of the same account moves the task there
    #[serde(default)]
    pub calendar_href: Option<String>,
    /// the task's object (`Task.href`), to change it
    #[serde(default)]
    pub href: Option<String>,
    /// required to create; never empty
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    /// 0 none, 1–4 high, 5 medium, 6–9 low (written as 1, 5 or 9)
    #[serde(default)]
    pub priority: Option<u8>,
    /// 0–100 (0 removes it)
    #[serde(default)]
    pub percent: Option<u8>,
    /// null removes it
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<TaskTimeJson>)]
    pub due: Option<Option<TaskTimeJson>>,
    /// null removes it
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<TaskTimeJson>)]
    pub dtstart: Option<Option<TaskTimeJson>>,
    /// the parent task's UID; null or empty: no parent
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub parent_uid: Option<Option<String>>,
    /// X-APPLE-SORT-ORDER (a new task without one goes to its list's end)
    #[serde(default)]
    pub sort_order: Option<i64>,
    #[serde(default)]
    pub categories: Option<Vec<String>>,
    /// an RRULE value (`FREQ=WEEKLY;BYDAY=MO`); null or empty: not repeating
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub rrule: Option<Option<String>>,
    #[serde(default)]
    pub hide_subtasks: Option<bool>,
    /// `completed` completes it (a repeating task moves on to its next occurrence)
    #[serde(default)]
    pub status: Option<TaskStatusJson>,
    /// the URL property: an http(s) URL (a task made from a mail: `{origin}/mail/?mid=<Message-ID>`); null or empty
    /// removes it
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub url: Option<Option<String>>,
}

impl TaskBody {
    fn edit(&self) -> Result<TaskEdit, String> {
        let time = |t: &Option<Option<TaskTimeJson>>| -> Result<Option<Option<TaskTime>>, String> {
            match t {
                None => Ok(None),
                Some(None) => Ok(Some(None)),
                Some(Some(t)) => parse_time_json(t).map(|t| Some(Some(t))),
            }
        };
        let text = |t: &Option<Option<String>>| {
            t.as_ref().map(|v| {
                v.as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
        };
        if self.summary.as_deref().is_some_and(|s| s.trim().is_empty()) {
            return Err("the summary is empty".into());
        }
        if self.priority.is_some_and(|p| p > 9) {
            return Err("priority is 0–9".into());
        }
        if self.percent.is_some_and(|p| p > 100) {
            return Err("percent is 0–100".into());
        }
        let rrule = text(&self.rrule);
        if let Some(Some(rule)) = &rrule
            && rule_value(rule).is_err()
        {
            return Err("a recurrence rule Caley does not expand".into());
        }
        let url = text(&self.url);
        if let Some(Some(u)) = &url
            && (u.len() > MAX_URL
                || !url::Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https")))
        {
            return Err("the URL is not an http(s) URL".into());
        }
        Ok(TaskEdit {
            summary: self.summary.as_ref().map(|s| s.trim().to_owned()),
            description: self.description.clone(),
            location: self.location.clone(),
            priority: self.priority,
            percent: self.percent,
            due: time(&self.due)?,
            dtstart: time(&self.dtstart)?,
            parent_uid: text(&self.parent_uid),
            sort_order: self.sort_order,
            categories: self.categories.clone(),
            rrule,
            hide_subtasks: self.hide_subtasks,
            status: self.status.map(Into::into),
            url,
        })
    }
}

/// Whether the account has the task list `calendar_href` (a collection that takes tasks).
async fn has_list(state: &AppState, user: &CurrentUser, account_id: &str, href: &str) -> bool {
    db::get_cached_calendars(&state.db, &user.user_id)
        .await
        .unwrap_or_default()
        .iter()
        .any(|c| c.account_id == account_id && c.href == href && c.has_tasks)
}

/// Creates a task (without `href`) or changes one (with it), as an edit in place of its object. Answers the task.
#[utoipa::path(
    post,
    path = "/task",
    params(TzQuery),
    request_body = TaskBody,
    responses(
        (status = 200, body = Task, description = "the task saved; also sent as a `task_updated` SSE event"),
        (status = 400, body = ApiError, description = "a field that cannot be read or applied (an empty summary, \
            a time, a rule Caley does not expand), or a list that takes no tasks"),
        (status = 403, body = ApiError, description = "`read_only`: the task's list (or the one it moves to) is read-only"),
        (status = 404, body = ApiError, description = "no such account, list or task of the caller's"),
        (status = 409, description = "the task changed on the CalDAV server while it was written, twice (plain text)"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn save_task(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TzQuery { tz }): Query<TzQuery>,
    Json(body): Json<TaskBody>,
) -> Response {
    let viewer = Viewer::new(tz);
    let mut edit = match body.edit() {
        Ok(e) => e,
        Err(msg) => return bad_request(msg),
    };
    let (account, client) = match require_account_client(&state, &user, &body.account_id).await {
        Ok(c) => c,
        Err(_) => return not_found("no such CalDAV account"),
    };
    let now = Utc::now();
    let Some(href) = body.href.as_deref().filter(|h| !h.is_empty()) else {
        // a new task
        let Some(calendar_href) = body.calendar_href.as_deref().filter(|h| !h.is_empty()) else {
            return bad_request("a new task needs `calendar_href`");
        };
        if edit.summary.is_none() {
            return bad_request("a new task needs a summary");
        }
        if !has_list(&state, &user, &account.account_id, calendar_href).await {
            return not_found("no such task list");
        }
        if let Err(r) = require_writable(&state, account.id(), calendar_href).await {
            return r;
        }
        if edit.sort_order.is_none() {
            edit.sort_order = end_of_list(&state, &user, &account, calendar_href).await;
        }
        let uid = generate_new_uid();
        let href = crate::caldav::new_event_href(calendar_href, &uid);
        let ical = new_task(&uid, &edit, now);
        return match client.put_event(&href, &ical, Precondition::New).await {
            Ok(etag) => {
                match cache_written(
                    &state,
                    &user,
                    &account,
                    calendar_href,
                    &href,
                    etag.as_deref(),
                    &ical,
                )
                .await
                {
                    Some(row) => {
                        Json(task_answer(&state, &user, &row, viewer).await).into_response()
                    }
                    None => database_error("the new task was not cached"),
                }
            }
            Err(e) => WriteFailure::Write(e).into_response(),
        };
    };
    let row = match db::task_db::get_task(&state.db, account.id(), href).await {
        Ok(Some(row)) => row,
        Ok(None) => return not_found("no such task"),
        Err(e) => return database_error(e),
    };
    if let Err(r) = require_writable(&state, account.id(), &row.calendar_href).await {
        return r;
    }
    let build = |raw: &str| apply_edit(raw, &in_stored_zones(&edit, raw, viewer.tz), now);
    match body
        .calendar_href
        .as_deref()
        .filter(|h| !h.is_empty() && *h != row.calendar_href)
    {
        None => match write_task(&state, &user, &account, &client, &row, build).await {
            Ok(row) => Json(task_answer(&state, &user, &row, viewer).await).into_response(),
            Err(e) => e.into_response(),
        },
        Some(target) => {
            // moved to another list: a new object there, then the old one deleted
            if !has_list(&state, &user, &account.account_id, target).await {
                return not_found("no such task list");
            }
            if let Err(r) = require_writable(&state, account.id(), target).await {
                return r;
            }
            let new_href = crate::caldav::new_event_href(target, &row.uid);
            let (ical, new_etag) = match move_object(&state, &client, &row, &new_href, build).await
            {
                Ok(written) => written,
                Err(e) => return e.into_response(),
            };
            let _ = db::task_db::delete_cached_task(&state.db, account.id(), &row.href).await;
            state
                .sse_broadcaster
                .send(&user.user_id, SseMessage::TaskRemoved(sse_of(&row)));
            match cache_written(
                &state,
                &user,
                &account,
                target,
                &new_href,
                new_etag.as_deref(),
                &ical,
            )
            .await
            {
                Some(row) => Json(task_answer(&state, &user, &row, viewer).await).into_response(),
                None => database_error("the moved task was not cached"),
            }
        }
    }
}

/// A sort order after the list's last task (none when no task of the list has one).
async fn end_of_list(
    state: &AppState,
    user: &CurrentUser,
    account: &CalDavAccount,
    calendar_href: &str,
) -> Option<i64> {
    let last = db::task_db::user_tasks(&state.db, &user.user_id)
        .await
        .ok()?
        .into_iter()
        .filter(|r| r.account_id == account.account_id && r.calendar_href == calendar_href)
        .filter_map(|r| r.sort_order)
        .max()?;
    sort_between(Some(last), None)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct TaskRefQuery {
    account_id: String,
    /// the task's object (`Task.href`)
    href: String,
}

/// Deletes a task's object (`If-Match` its cached ETag; after a 412 once more with the fresh one).
#[utoipa::path(
    delete,
    path = "/task",
    params(TaskRefQuery),
    responses(
        (status = 200, body = StatusOk, description = "deleted; also sent as a `task_removed` SSE event"),
        (status = 403, body = ApiError, description = "`read_only`: the task's list (or the one it moves to) is read-only"),
        (status = 404, body = ApiError, description = "no such task of the caller's"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn delete_task(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TaskRefQuery { account_id, href }): Query<TaskRefQuery>,
) -> Response {
    let (account, client) = match require_account_client(&state, &user, &account_id).await {
        Ok(c) => c,
        Err(_) => return not_found("no such CalDAV account"),
    };
    let row = match db::task_db::get_task(&state.db, account.id(), &href).await {
        Ok(Some(row)) => row,
        Ok(None) => return not_found("no such task"),
        Err(e) => return database_error(e),
    };
    if let Err(r) = require_writable(&state, account.id(), &row.calendar_href).await {
        return r;
    }
    let etag = (!row.etag.is_empty()).then_some(row.etag.as_str());
    if let Err(e) = delete_object(&client, &row.href, etag).await {
        eprintln!("[tasks] delete failed: {e}");
        return write_error("Failed to delete the task", &e);
    }
    if let Err(e) = db::task_db::delete_cached_task(&state.db, account.id(), &row.href).await {
        eprintln!("[tasks] uncaching the deleted task failed: {e}");
    }
    state
        .sse_broadcaster
        .send(&user.user_id, SseMessage::TaskRemoved(sse_of(&row)));
    state
        .sync_manager
        .trigger(&user.user_id, SyncTrigger::Incremental);
    Json(StatusOk::OK).into_response()
}

/// A task's new status.
#[derive(Deserialize, ToSchema)]
pub struct TaskStatusBody {
    pub account_id: String,
    /// the task's object (`Task.href`)
    pub href: String,
    /// `completed` completes it (STATUS, COMPLETED and PERCENT-COMPLETE 100 together; a repeating task moves on to
    /// its next occurrence instead); `needs-action` opens a done task again
    pub status: TaskStatusJson,
}

/// Sets a task's status: ticking it off (`completed`) or opening it again (`needs-action`).
#[utoipa::path(
    patch,
    path = "/task/status",
    params(TzQuery),
    request_body = TaskStatusBody,
    responses(
        (status = 200, body = Task, description = "the task saved; also sent as a `task_updated` SSE event"),
        (status = 400, body = ApiError, description = "the object cannot be edited"),
        (status = 403, body = ApiError, description = "`read_only`: the task's list (or the one it moves to) is read-only"),
        (status = 404, body = ApiError, description = "no such task of the caller's"),
        (status = 409, description = "the task changed on the CalDAV server while it was written, twice (plain text)"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn set_task_status(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TzQuery { tz }): Query<TzQuery>,
    Json(body): Json<TaskStatusBody>,
) -> Response {
    let viewer = Viewer::new(tz);
    let (account, client) = match require_account_client(&state, &user, &body.account_id).await {
        Ok(c) => c,
        Err(_) => return not_found("no such CalDAV account"),
    };
    let row = match db::task_db::get_task(&state.db, account.id(), &body.href).await {
        Ok(Some(row)) => row,
        Ok(None) => return not_found("no such task"),
        Err(e) => return database_error(e),
    };
    if let Err(r) = require_writable(&state, account.id(), &row.calendar_href).await {
        return r;
    }
    let status: TaskStatus = body.status.into();
    let was_done = row.status().is_done();
    let edit = TaskEdit {
        status: Some(status),
        ..TaskEdit::default()
    };
    let now = Utc::now();
    match write_task(&state, &user, &account, &client, &row, |raw| match status {
        TaskStatus::Completed => complete(raw, now),
        TaskStatus::NeedsAction if was_done => reopen(raw, now),
        _ => apply_edit(raw, &edit, now),
    })
    .await
    {
        Ok(row) => Json(task_answer(&state, &user, &row, viewer).await).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The new sort orders for items in their new order, given each one's current value and whether it is `locked` (a
/// read-only task: never given one): `Some(v)` for the items that need a new value, `None` for those that keep
/// theirs. The items already in order keep theirs: the longest strictly increasing run of current values, with as
/// many locked items in it as can be (a locked item out of it keeps its value and is no neighbour). The others get
/// one between their new neighbours (`sort_between`). Where there is no gap, the unlocked items between the two
/// locked ones of the run around it (or the list's ends) are renumbered: steps of 1024, else spread evenly between
/// those two; where they leave no room at all (values one apart), they get the nearest value they can take (the
/// lower one's, the next ones up to the upper's less one), so they tie with a read-only neighbour and the list
/// shows them in its order of equal values (by date).
pub(crate) fn plan_order(current: &[Option<i64>], locked: &[bool]) -> Vec<Option<i64>> {
    let n = current.len();
    let is_locked = |i: usize| locked.get(i).copied().unwrap_or(false);
    let keep = longest_increasing(current, &(0..n).map(is_locked).collect::<Vec<_>>());
    // the run's locked items split the list into segments of unlocked items, each between two bounds
    let mut values: Vec<Option<i64>> = current
        .iter()
        .zip(&keep)
        .map(|(v, k)| if *k { *v } else { None })
        .collect();
    let mut start = 0;
    let mut lo: Option<i64> = None;
    while start <= n {
        let end = (start..n).find(|&i| is_locked(i) && keep[i]).unwrap_or(n);
        let hi = if end < n { current[end] } else { None };
        let items: Vec<usize> = (start..end).filter(|&i| !is_locked(i)).collect();
        if !place_between(&mut values, &keep, &items, lo, hi) {
            renumber(&mut values, &items, lo, hi);
        }
        lo = hi;
        start = end + 1;
    }
    values
        .into_iter()
        .zip(current)
        .enumerate()
        .map(|(i, (new, old))| {
            if !is_locked(i) && new != *old {
                new
            } else {
                None
            }
        })
        .collect()
}

/// Gives each of `items` (in order) not kept a value between its neighbours among them (`lo` and `hi` at the ends);
/// false when there is no gap for one.
fn place_between(
    values: &mut [Option<i64>],
    keep: &[bool],
    items: &[usize],
    lo: Option<i64>,
    hi: Option<i64>,
) -> bool {
    for (k, &i) in items.iter().enumerate() {
        if keep[i] {
            continue;
        }
        let before = k.checked_sub(1).map_or(lo, |j| values[items[j]]);
        let after = items[k + 1..]
            .iter()
            .find_map(|&j| if keep[j] { values[j] } else { None })
            .or(hi);
        match sort_between(before, after) {
            Some(v) if before.is_none_or(|b| v > b) && after.is_none_or(|a| v < a) => {
                values[i] = Some(v)
            }
            _ => return false,
        }
    }
    true
}

/// `items` numbered anew between `lo` and `hi` (see `plan_order`).
fn renumber(values: &mut [Option<i64>], items: &[usize], lo: Option<i64>, hi: Option<i64>) {
    let n = items.len() as i128;
    for (k, &i) in items.iter().enumerate() {
        let k = k as i128;
        let v: i128 = match (lo, hi) {
            (None, None) => (k + 1) * 1024,
            (Some(lo), None) => i128::from(lo) + (k + 1) * 1024,
            (None, Some(hi)) => i128::from(hi) - (n - k) * 1024,
            (Some(lo), Some(hi)) => {
                let (lo, hi) = (i128::from(lo), i128::from(hi));
                let step = ((hi - lo) / (n + 1)).min(1024);
                if step >= 1 {
                    lo + step * (k + 1)
                } else {
                    (lo + k + 1).min(hi - 1).max(lo)
                }
            }
        };
        values[i] = Some(v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
    }
}

/// Which items to keep: a strictly increasing subsequence of the present values with as many `heavy` items as there
/// can be, then as many others.
fn longest_increasing(values: &[Option<i64>], heavy: &[bool]) -> Vec<bool> {
    let n = values.len();
    let weight = |i: usize| if heavy[i] { n + 1 } else { 1 };
    let mut best = vec![0usize; n];
    let mut prev = vec![usize::MAX; n];
    for i in 0..n {
        let Some(v) = values[i] else { continue };
        best[i] = weight(i);
        for j in 0..i {
            if let Some(w) = values[j]
                && w < v
                && best[j] + weight(i) > best[i]
            {
                best[i] = best[j] + weight(i);
                prev[i] = j;
            }
        }
    }
    let mut keep = vec![false; n];
    if let Some(mut i) = (0..n)
        .filter(|&i| best[i] > 0)
        .max_by_key(|&i| (best[i], usize::MAX - i))
    {
        loop {
            keep[i] = true;
            if prev[i] == usize::MAX {
                break;
            }
            i = prev[i];
        }
    }
    keep
}

/// The item that moved, when `order` (the items' indices in their current order) is the new order (0, 1, …) with one
/// item moved: every index that may be it (two neighbours swapped: either); none for another change.
fn moved_items(order: &[usize]) -> Vec<usize> {
    let Some(p) = (0..order.len()).find(|&i| order[i] != i) else {
        return Vec::new();
    };
    let q = (0..order.len()).rfind(|&i| order[i] != i).unwrap_or(p);
    let mut out = Vec::new();
    // the item now at p was further down
    if order[q] == p && (p..q).all(|i| order[i] == i + 1) {
        out.push(p);
    }
    // the item now at q was further up
    if order[p] == q && (p + 1..=q).all(|i| order[i] == i - 1) {
        out.push(q);
    }
    out
}

/// The order of a list's tasks (what `<alloy-sortable>` sends).
#[derive(Deserialize, ToSchema)]
pub struct TaskOrderBody {
    /// the tasks' keys (`Task.key`) in their new order, each once; at most 2,000
    pub order: Vec<String>,
}

/// A board column's cards (what `<alloy-board>` sends).
#[derive(Deserialize, ToSchema)]
pub struct TaskBoardBody {
    /// the column: the status its cards get
    pub group: TaskStatusJson,
    /// the column's tasks' keys (`Task.key`) in their new order, each once; at most 2,000
    pub order: Vec<String>,
}

/// Writes tasks in the order `order` gives (a new sort order only for those that need one), and `status` to those
/// that have another. The tasks of the order as they are now (see the routes).
async fn reorder(
    state: &AppState,
    user: &CurrentUser,
    order: &[String],
    status: Option<TaskStatus>,
    viewer: Viewer,
) -> Response {
    if order.len() > MAX_ORDER {
        return bad_request(format!(
            "at most {MAX_ORDER} tasks are put in order at once"
        ));
    }
    let mut seen = HashSet::new();
    for key in order {
        if !seen.insert(key.as_str()) {
            return bad_request(format!("{key} is in the order twice"));
        }
    }
    let mut tasks = Vec::new();
    for key in order {
        match resolve_key(state, user, key).await {
            Some(t) => tasks.push(t),
            None => return not_found("no such task"),
        }
    }
    // The tasks at the end without a sort order that are still in the order the list shows them keep none: a
    // task without one is shown after those with one. (A list other apps filled has none: a move writes the
    // tasks it has to, not every task of the list.)
    let mut free = 0;
    for i in (0..tasks.len()).rev() {
        let row = &tasks[i].1;
        let in_order = tasks
            .get(i + 1)
            .is_none_or(|(_, next)| by_list_order(row, next, viewer.tz).is_lt());
        if row.sort_order.is_some() || !in_order {
            break;
        }
        free += 1;
    }
    let fixed = tasks.len() - free;
    let mut read_only: HashMap<(String, String), bool> = HashMap::new();
    let mut locked = Vec::with_capacity(tasks.len());
    for (account, row) in &tasks {
        let list = (account.account_id.clone(), row.calendar_href.clone());
        let ro = match read_only.get(&list) {
            Some(ro) => *ro,
            None => {
                let ro = require_writable(state, account.id(), &row.calendar_href)
                    .await
                    .is_err();
                read_only.insert(list, ro);
                ro
            }
        };
        locked.push(ro);
    }
    // a read-only task dragged is refused: the order is the current one with one task moved, a read-only one
    let mut current: Vec<usize> = (0..tasks.len()).collect();
    current.sort_by(|&a, &b| by_sort_order(&tasks[a].1, &tasks[b].1, viewer.tz));
    let moved = moved_items(&current);
    // nothing is written when a read-only task would be: its status, or the task dragged
    for (i, (account, row)) in tasks.iter().enumerate() {
        let writes = status.is_some_and(|s| s != row.status())
            || (!moved.is_empty() && moved.iter().all(|&m| locked[m]) && moved.contains(&i));
        if writes && locked[i] {
            if let Err(r) = require_writable(state, account.id(), &row.calendar_href).await {
                return r;
            }
        }
    }
    let mut plan = plan_order(
        &tasks[..fixed]
            .iter()
            .map(|(_, r)| r.sort_order)
            .collect::<Vec<_>>(),
        &locked[..fixed],
    );
    plan.resize(tasks.len(), None);
    let mut clients: HashMap<String, CalDavClient> = HashMap::new();
    let now = Utc::now();
    // the tasks of the order as they are now: each task the page holds gets the server's values back (its
    // optimistic one replaced, also where nothing was written)
    let mut answer: Vec<TaskRow> = Vec::with_capacity(tasks.len());
    for ((account, row), sort_order) in tasks.iter().zip(plan) {
        let new_status = status.filter(|s| *s != row.status());
        if sort_order.is_none() && new_status.is_none() {
            answer.push(row.clone());
            continue;
        }
        if !clients.contains_key(&account.account_id) {
            match require_account_client(state, user, &account.account_id).await {
                Ok((_, client)) => {
                    clients.insert(account.account_id.clone(), client);
                }
                Err(r) => return r,
            }
        }
        let client = &clients[&account.account_id];
        let edit = TaskEdit {
            sort_order,
            status: new_status,
            ..TaskEdit::default()
        };
        match write_task(state, user, account, client, row, |raw| {
            apply_edit(raw, &edit, now)
        })
        .await
        {
            Ok(row) => answer.push(row),
            Err(e) => return e.into_response(),
        }
    }
    let lists = task_lists(state, &user.user_id).await.unwrap_or_default();
    let tasks: Vec<Task> = answer
        .iter()
        // `<alloy-sortable>` reads a value it is given as a number (null as 0): a list's tasks without a sort order
        // are left out of its answer (the page keeps theirs); a board column's carry their null back
        .filter(|r| status.is_some() || r.sort_order.is_some())
        .map(|r| {
            let list = lists
                .get(&(r.account_id.clone(), r.calendar_href.clone()))
                .map(|(info, _)| info);
            task_json(r, list, viewer)
        })
        .collect();
    Json(tasks).into_response()
}

/// Puts a list's tasks in the order `order` gives: only the tasks out of place get a new sort order, between their
/// new neighbours (all of them renumbered where there is no gap). Answers the list's tasks with a sort order, changed or
/// not, so the page ends in the server's order.
#[utoipa::path(
    put,
    path = "/tasks/order",
    params(TzQuery),
    request_body = TaskOrderBody,
    responses(
        (status = 200, body = Vec<Task>, description = "the list's tasks with a sort order, as the server has them now, \
            changed or not (the changed ones also sent as `task_updated` SSE events)"),
        (status = 400, body = ApiError, description = "a key given twice, more than 2,000 keys, or an object that \
            cannot be edited"),
        (status = 403, body = ApiError, description = "`read_only`: a read-only task moved, or given another status; \
            read-only tasks are never written, the others are placed around them"),
        (status = 404, body = ApiError, description = "a key that is none of the caller's tasks (nothing changed)"),
        (status = 409, description = "a task changed on the CalDAV server while it was written, twice (plain text)"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn order_tasks(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TzQuery { tz }): Query<TzQuery>,
    Json(body): Json<TaskOrderBody>,
) -> Response {
    reorder(&state, &user, &body.order, None, Viewer::new(tz)).await
}

/// A board column: its tasks get the column's status (`completed` completes a task: a repeating one moves on to
/// its next occurrence and is open again) and the order `order` gives, as `PUT /tasks/order`. Answers every task of
/// the column, changed or not (a read-only card dragged and not written gets its values back).
#[utoipa::path(
    put,
    path = "/tasks/board",
    params(TzQuery),
    request_body = TaskBoardBody,
    responses(
        (status = 200, body = Vec<Task>, description = "every task of the column, as the server has it now, changed or \
            not (the changed ones also sent as `task_updated` SSE events)"),
        (status = 400, body = ApiError, description = "a key given twice, more than 2,000 keys, or an object that \
            cannot be edited"),
        (status = 403, body = ApiError, description = "`read_only`: a read-only task moved, or given another status; \
            read-only tasks are never written, the others are placed around them"),
        (status = 404, body = ApiError, description = "a key that is none of the caller's tasks (nothing changed)"),
        (status = 409, description = "a task changed on the CalDAV server while it was written, twice (plain text)"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub async fn board_tasks(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(TzQuery { tz }): Query<TzQuery>,
    Json(body): Json<TaskBoardBody>,
) -> Response {
    reorder(
        &state,
        &user,
        &body.order,
        Some(body.group.into()),
        Viewer::new(tz),
    )
    .await
}

/// This module's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_tasks))
        .routes(routes!(list_task_days))
        .routes(routes!(list_task_reminders))
        .routes(routes!(save_task, delete_task))
        .routes(routes!(set_task_status))
        .routes(routes!(order_tasks))
        .routes(routes!(board_tasks))
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
