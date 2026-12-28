//! What agents read of the user's calendars and task lists, and the events and tasks they add.
//!
//! An agent adds only where nobody but the user looks, as far as the server says who has a collection
//! (`CachedCalendar.shared`), and never with guests: an event with guests makes some servers send invitations, which
//! would be a way out for what the agent has read.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Query;
use chrono::{NaiveDate, NaiveTime};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Access;
use super::mcp::{Answer, Caller, NoResult, ToolDef, Tools, UNTRUSTED, arguments, encode, say};
use crate::caldav::RecurrenceInfo;
use crate::calendar::MAX_DAYS;
use crate::calendar::events::{NewEvent, add_event};
use crate::db::{self, CachedCalendar};
use crate::oidc::{AppState, CurrentUser};
use crate::tasks::{TaskBody, TaskTimeJson, TzQuery, save_task, tasks_of};

/// Events or tasks in one answer.
const MAX_ITEMS: usize = 300;
/// What an answer holds of an event's or a task's notes.
const NOTES_CHARS: usize = 2_000;
/// What one may be given.
const MAX_TITLE_CHARS: usize = 300;
const MAX_NOTES_CHARS: usize = 10_000;

const NOTES: &str = "Plain text, or simple Markdown (lists, checklists, links, bold). Other apps show it as it is written.";
/// Four weeks.
const MAX_REMINDER_MINUTES: u32 = 28 * 24 * 60;

const CALENDAR: &str = "Id of the calendar, from calendars_and_lists.";
const LIST: &str = "Id of the task list, from calendars_and_lists.";
const TIMEZONE: &str =
    "IANA name of the timezone the times are in, such as Europe/Berlin. Left out: the user's own.";
const REPEAT: [&str; 4] = ["daily", "weekly", "monthly", "yearly"];

pub(super) static TOOLS: &[ToolDef] = &[
    ToolDef {
        name: "calendars_and_lists",
        title: "List calendars and task lists",
        description: "The user's calendars and task lists that you may read, with their ids and whether you may add to \
            each, and today's date and the time in the user's timezone.",
        adds: false,
        allowed: |access| access.reads_calendars() || access.reads_tasks(),
        arguments: || (json!({}), &[]),
    },
    ToolDef {
        name: "calendar_events",
        title: "Read the calendar",
        description: "The events from `start` to `end`, the earliest first, each occurrence of a repeating one by \
            itself. Dates and times are in the user's timezone.",
        adds: false,
        allowed: Access::reads_calendars,
        arguments: || {
            (
                json!({
                    "start": { "type": "string", "format": "date", "description": "First day, YYYY-MM-DD. Left out: today." },
                    "end": { "type": "string", "format": "date", "description": "Last day, at most a year later. Left out: six days after `start`." },
                    "calendar": { "type": "string", "description": "Only this calendar (an id from calendars_and_lists)." },
                }),
                &[],
            )
        },
    },
    ToolDef {
        name: "calendar_add_event",
        title: "Add an event",
        description: "Adds an event to the user's calendar. You cannot invite anybody, and you cannot change or delete \
            it afterwards, so add only what the user asked for.",
        adds: true,
        allowed: Access::adds_events,
        arguments: || {
            (
                json!({
                    "calendar": { "type": "string", "description": CALENDAR },
                    "title": { "type": "string", "maxLength": MAX_TITLE_CHARS },
                    "date": { "type": "string", "format": "date", "description": "First day, YYYY-MM-DD." },
                    "end_date": { "type": "string", "format": "date", "description": "Last day, for an event of several days." },
                    "start_time": { "type": "string", "description": "HH:MM. Left out: an event for the whole day." },
                    "end_time": { "type": "string", "description": "HH:MM; needed with `start_time`." },
                    "timezone": { "type": "string", "description": TIMEZONE },
                    "location": { "type": "string" },
                    "notes": { "type": "string", "description": NOTES },
                    "repeat": { "type": "string", "enum": REPEAT },
                    "repeat_until": { "type": "string", "format": "date", "description": "Last day it may repeat on." },
                    "reminder_minutes": { "type": "integer", "minimum": 1, "maximum": MAX_REMINDER_MINUTES, "description": "Remind the user this many minutes before." },
                }),
                &["calendar", "title", "date"],
            )
        },
    },
    ToolDef {
        name: "tasks_list",
        title: "Read tasks",
        description: "The user's open tasks, those due first at the top, or the completed ones. Dates and times are in \
            the user's timezone. A subtask names its task in `part_of`.",
        adds: false,
        allowed: Access::reads_tasks,
        arguments: || {
            (
                json!({
                    "list": { "type": "string", "description": "Only this task list (an id from calendars_and_lists)." },
                    "completed": { "type": "boolean", "description": "true: the completed tasks instead, the latest first." },
                }),
                &[],
            )
        },
    },
    ToolDef {
        name: "tasks_add",
        title: "Add a task",
        description: "Adds a task to one of the user's lists. You cannot change, complete or delete it afterwards, so \
            add only what the user asked for.",
        adds: true,
        allowed: Access::adds_tasks,
        arguments: || {
            (
                json!({
                    "list": { "type": "string", "description": LIST },
                    "title": { "type": "string", "maxLength": MAX_TITLE_CHARS },
                    "notes": { "type": "string", "description": NOTES },
                    "due": { "type": "string", "format": "date", "description": "YYYY-MM-DD." },
                    "due_time": { "type": "string", "description": "HH:MM; only with `due`." },
                    "timezone": { "type": "string", "description": TIMEZONE },
                    "priority": { "type": "string", "enum": ["high", "medium", "low"] },
                    "repeat": { "type": "string", "enum": REPEAT, "description": "Only with `due`." },
                }),
                &["list", "title"],
            )
        },
    },
];

/// The user's collections that are switched on: a hidden one is shown to nobody.
pub(super) async fn collections(
    state: &AppState,
    user_id: &str,
) -> anyhow::Result<Vec<CachedCalendar>> {
    let mut all = db::get_cached_calendars(&state.db, user_id).await?;
    let mut hidden: HashMap<String, HashSet<String>> = HashMap::new();
    for account in all.iter().map(|c| c.account_id.clone()) {
        if !hidden.contains_key(&account) {
            let off =
                db::get_deactivated_calendars(&state.db, &account, &state.encryption_key).await?;
            hidden.insert(account, off);
        }
    }
    all.retain(|c| !hidden[&c.account_id].contains(&c.href));
    Ok(all)
}

/// Whether an agent may be allowed to add to it at all.
pub(super) fn takes_additions(collection: &CachedCalendar) -> bool {
    !collection.read_only() && !collection.shared
}

/// What names a collection to the agent: its address would tell the user's server and account.
pub(super) fn id_of(account_id: &str, href: &str) -> String {
    let hash = Sha256::digest(format!("{account_id}\0{href}"));
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Somebody's text without what is only there to hide or reorder some of it.
pub(super) fn plain(text: &str, max: usize) -> String {
    let lines: Vec<_> = text.lines().map(crate::display_text::clean).collect();
    let text = lines.join("\n");
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{} […]", &text[..end]),
        None => text,
    }
}

pub(super) fn a_day(text: &str) -> Result<NaiveDate, NoResult> {
    match NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d") {
        Ok(day) if (1900..=2200).contains(&chrono::Datelike::year(&day)) => Ok(day),
        _ => say(format!("`{text}` is no date: write it as YYYY-MM-DD.")),
    }
}

fn a_time(text: &str) -> Result<String, NoResult> {
    match NaiveTime::parse_from_str(text.trim(), "%H:%M") {
        Ok(time) => Ok(time.format("%H:%M").to_string()),
        Err(_) => say(format!("`{text}` is no time: write it as HH:MM.")),
    }
}

fn a_title(text: &str) -> Result<String, NoResult> {
    let title = crate::display_text::clean(text).trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return say(format!(
            "`title` must have 1 to {MAX_TITLE_CHARS} characters."
        ));
    }
    Ok(title)
}

fn some_notes(text: Option<String>, name: &str) -> Result<String, NoResult> {
    let text = text.unwrap_or_default();
    if text.chars().count() > MAX_NOTES_CHARS {
        return say(format!(
            "`{name}` is too long: at most {MAX_NOTES_CHARS} characters."
        ));
    }
    Ok(text)
}

fn a_zone(caller: &Caller, asked: Option<&str>) -> Result<chrono_tz::Tz, NoResult> {
    match asked {
        None => Ok(caller.timezone),
        Some(name) => name
            .parse()
            .or_else(|_| say(format!("There is no timezone `{name}`."))),
    }
}

/// Why Caley's own code did not take something, for the agent.
pub(super) async fn refusal(response: Response) -> NoResult {
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 << 10)
        .await
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&body);
    if status.is_client_error() {
        NoResult::Said(format!("Caley did not take it: {text}"))
    } else {
        NoResult::Failed(anyhow::anyhow!("{status} {text}"))
    }
}

pub(super) fn user_of(caller: &Caller) -> CurrentUser {
    CurrentUser {
        user_id: caller.user.clone(),
        display_name: None,
    }
}

impl Tools {
    pub(super) async fn plan(&self, caller: &Caller, tool: &str, given: Value) -> Answer {
        match tool {
            "calendars_and_lists" => {
                let Nothing {} = arguments(given)?;
                self.calendars_and_lists(caller).await
            }
            "calendar_events" => self.calendar_events(caller, arguments(given)?).await,
            "calendar_add_event" => self.calendar_add_event(caller, arguments(given)?).await,
            "tasks_list" => self.tasks_list(caller, arguments(given)?).await,
            "tasks_add" => self.tasks_add(caller, arguments(given)?).await,
            _ => self.mail(caller, tool, given).await,
        }
    }

    /// The calendars that the agent may read.
    async fn calendars(&self, caller: &Caller) -> anyhow::Result<Vec<CachedCalendar>> {
        let mut found = collections(&self.0, &caller.user).await?;
        found.retain(|c| c.has_events && caller.access.reads_calendar(&c.account_id, &c.href));
        Ok(found)
    }

    /// The task lists that the agent may read.
    async fn lists(&self, caller: &Caller) -> anyhow::Result<Vec<CachedCalendar>> {
        let mut found = collections(&self.0, &caller.user).await?;
        found.retain(|c| c.has_tasks && caller.access.reads_list(&c.account_id, &c.href));
        Ok(found)
    }

    async fn calendars_and_lists(&self, caller: &Caller) -> Answer {
        let shown = |c: CachedCalendar, add: bool| {
            json!({
                "id": id_of(&c.account_id, &c.href),
                "name": plain(&c.name, MAX_TITLE_CHARS),
                "you_may_add": add && takes_additions(&c),
            })
        };
        let calendars: Vec<Value> = self
            .calendars(caller)
            .await?
            .into_iter()
            .map(|c| {
                let add = caller.access.adds_to_calendar(&c.account_id, &c.href);
                shown(c, add)
            })
            .collect();
        let lists: Vec<Value> = self
            .lists(caller)
            .await?
            .into_iter()
            .map(|c| {
                let add = caller.access.adds_to_list(&c.account_id, &c.href);
                shown(c, add)
            })
            .collect();
        let now = chrono::Utc::now().with_timezone(&caller.timezone);
        Ok(json!({
            "note": UNTRUSTED,
            "now": now.format("%A, %Y-%m-%d %H:%M").to_string(),
            "timezone": caller.timezone.name(),
            "calendars": calendars,
            "task_lists": lists,
        }))
    }

    async fn calendar_events(&self, caller: &Caller, asked: CalendarEvents) -> Answer {
        let today = chrono::Utc::now()
            .with_timezone(&caller.timezone)
            .date_naive();
        let start = asked.start.as_deref().map_or(Ok(today), a_day)?;
        let end = match asked.end.as_deref() {
            Some(end) => a_day(end)?,
            None => start + chrono::TimeDelta::days(6),
        };
        if end < start || (end - start).num_days() >= MAX_DAYS {
            return say("`end` must be from `start` to a year after it.");
        }
        let calendars = among(self.calendars(caller).await?, asked.calendar.as_deref())?;
        let chosen: HashSet<(&str, &str)> = calendars
            .iter()
            .map(|c| (c.account_id.as_str(), c.href.as_str()))
            .collect();
        let found = crate::calendar::events_between(
            &self.0,
            &caller.user,
            start,
            end,
            Some(caller.timezone),
            |c| chosen.contains(&(c.account_id.as_str(), c.href.as_str())),
        )
        .await;
        let mut found = match found {
            Ok(found) => found,
            Err(r) => return Err(refusal(r).await),
        };
        // (a whole day before its times)
        found.sort_by(|(a, _, x), (b, _, y)| {
            (a, !x.is_all_day, &x.time_range).cmp(&(b, !y.is_all_day, &y.time_range))
        });
        let more = found.len() > MAX_ITEMS;
        let events: Vec<Value> = found
            .into_iter()
            .take(MAX_ITEMS)
            .map(|(_, _, e)| {
                let guests: Vec<String> = e
                    .attendees
                    .iter()
                    .take(50)
                    .map(|a| plain(&format!("{} <{}>", a.cn, a.email), 200))
                    .collect();
                json!({
                    "title": plain(&e.summary, MAX_TITLE_CHARS),
                    "calendar": id_of(&e.account_id, &e.calendar_href),
                    "date": e.start_date,
                    "end_date": e.end_date,
                    "time": e.time_range,
                    "location": plain(&e.location, MAX_TITLE_CHARS),
                    "notes": plain(&e.description, NOTES_CHARS),
                    "guests": guests,
                    "repeats": e.is_recurring,
                    "url": event_url(caller, &e.uid, e.is_recurring.then_some(e.start_date.as_str())),
                })
            })
            .collect();
        Ok(json!({
            "note": UNTRUSTED,
            "timezone": caller.timezone.name(),
            "events": events,
            "more": more.then_some("There are more events: ask for a shorter time."),
        }))
    }

    async fn calendar_add_event(&self, caller: &Caller, asked: AddEvent) -> Answer {
        let calendar = named(self.calendars(caller).await?, &asked.calendar)?;
        if !caller
            .access
            .adds_to_calendar(&calendar.account_id, &calendar.href)
        {
            return say("The user has not allowed you to add events to this calendar.");
        }
        if !takes_additions(&calendar) {
            return say(NOT_ITS_OWN);
        }
        let title = a_title(&asked.title)?;
        let notes = some_notes(asked.notes, "notes")?;
        let location = some_notes(asked.location, "location")?;
        let tz = a_zone(caller, asked.timezone.as_deref())?;
        let day = a_day(&asked.date)?;
        let date = day.to_string();
        let end_date = match asked.end_date.as_deref() {
            Some(end) => Some(a_day(end)?.to_string()),
            None => None,
        };
        let (start_time, end_time) = match (&asked.start_time, &asked.end_time) {
            (None, None) => (None, None),
            (Some(start), Some(end)) => (Some(a_time(start)?), Some(a_time(end)?)),
            _ => return say("`start_time` and `end_time` go together."),
        };
        let until = match (asked.repeat, asked.repeat_until.as_deref()) {
            (_, None) => None,
            (None, Some(_)) => return say("`repeat_until` needs `repeat`."),
            (Some(_), Some(until)) => Some(a_day(until)?),
        };
        if until.is_some_and(|until| until < day) {
            return say("`repeat_until` is before the event.");
        }
        let recurrence = asked.repeat.map(|repeat| RecurrenceInfo {
            freq: repeat.freq().to_owned(),
            interval: 1,
            until: until.map(|day| day.to_string()),
            count: None,
            by_day: vec![],
            by_month_day: vec![],
            by_month: vec![],
            by_set_pos: vec![],
        });
        if asked
            .reminder_minutes
            .is_some_and(|m| !(1..=MAX_REMINDER_MINUTES).contains(&m))
        {
            return say("`reminder_minutes` is out of range.");
        }
        let event = NewEvent {
            summary: &title,
            description: &notes,
            location: &location,
            date: &date,
            end_date: end_date.as_deref(),
            start_time: start_time.as_deref(),
            end_time: end_time.as_deref(),
            tz,
            recurrence,
            alarm_minutes_before: asked.reminder_minutes,
        };
        let user = user_of(caller);
        match add_event(&self.0, &user, &calendar.account_id, &calendar.href, event).await {
            Ok(uid) => Ok(json!({
                "added": true,
                "timezone": tz.name(),
                "url": event_url(caller, &uid, None),
            })),
            Err(r) => Err(refusal(r).await),
        }
    }

    async fn tasks_list(&self, caller: &Caller, asked: TasksList) -> Answer {
        let lists = among(self.lists(caller).await?, asked.list.as_deref())?;
        let chosen: HashSet<(&str, &str)> = lists
            .iter()
            .map(|c| (c.account_id.as_str(), c.href.as_str()))
            .collect();
        let found = tasks_of(
            &self.0,
            &caller.user,
            caller.timezone,
            asked.completed,
            |account, href| chosen.contains(&(account, href)),
        )
        .await?;
        let titles: HashMap<&str, &str> = found
            .iter()
            .map(|t| (t.uid.as_str(), t.summary.as_str()))
            .collect();
        let when = |t: &TaskTimeJson| match &t.time {
            Some(time) => format!("{} {time}", t.date),
            None => t.date.clone(),
        };
        let tasks: Vec<Value> = found
            .iter()
            .take(MAX_ITEMS)
            .map(|t| {
                json!({
                    "title": plain(&t.summary, MAX_TITLE_CHARS),
                    "list": id_of(&t.account_id, &t.calendar_href),
                    "due": t.due.as_ref().map(when),
                    "starts": t.dtstart.as_ref().map(when),
                    "days_late": t.days_late,
                    "priority": match t.priority {
                        1..=4 => "high",
                        5 => "medium",
                        6..=9 => "low",
                        _ => "none",
                    },
                    "percent": t.percent,
                    "completed_at": t.completed,
                    "tags": t.categories.iter().take(20).map(|c| plain(c, 100)).collect::<Vec<_>>(),
                    "repeats": t.rrule.is_some(),
                    "part_of": t.parent_uid.as_deref().and_then(|p| titles.get(p)).map(|t| plain(t, MAX_TITLE_CHARS)),
                    "notes": plain(&t.description, NOTES_CHARS),
                    "url": task_url(caller, &t.uid),
                })
            })
            .collect();
        Ok(json!({
            "note": UNTRUSTED,
            "timezone": caller.timezone.name(),
            "tasks": tasks,
            "more": (found.len() > MAX_ITEMS).then_some("There are more tasks: ask for one list."),
        }))
    }

    async fn tasks_add(&self, caller: &Caller, asked: AddTask) -> Answer {
        let list = named(self.lists(caller).await?, &asked.list)?;
        if !caller.access.adds_to_list(&list.account_id, &list.href) {
            return say("The user has not allowed you to add tasks to this list.");
        }
        if !takes_additions(&list) {
            return say(NOT_ITS_OWN);
        }
        let title = a_title(&asked.title)?;
        let notes = some_notes(asked.notes, "notes")?;
        let tz = a_zone(caller, asked.timezone.as_deref())?;
        let due = match (asked.due.as_deref(), asked.due_time.as_deref()) {
            (None, None) => None,
            (None, Some(_)) => return say("`due_time` needs `due`."),
            (Some(day), time) => {
                let time = time.map(a_time).transpose()?;
                Some(TaskTimeJson {
                    date: a_day(day)?.to_string(),
                    tz: time.is_some().then(|| tz.name().to_owned()),
                    time,
                })
            }
        };
        if asked.repeat.is_some() && due.is_none() {
            return say("A task that repeats needs `due`.");
        }
        let body = TaskBody {
            account_id: list.account_id,
            calendar_href: Some(list.href),
            summary: Some(title),
            description: (!notes.is_empty()).then_some(notes),
            due: due.map(Some),
            priority: asked.priority.map(|p| match p {
                Priority::High => 1,
                Priority::Medium => 5,
                Priority::Low => 9,
            }),
            rrule: asked.repeat.map(|r| Some(format!("FREQ={}", r.freq()))),
            ..TaskBody::default()
        };
        let response = save_task(
            State(self.0.clone()),
            user_of(caller),
            Query(TzQuery { tz: Some(tz) }),
            axum::Json(body),
        )
        .await
        .into_response();
        if !response.status().is_success() {
            return Err(refusal(response).await);
        }
        let task = axum::body::to_bytes(response.into_body(), 1 << 20).await?;
        let task: Value = serde_json::from_slice(&task)?;
        Ok(json!({
            "added": true,
            "url": task_url(caller, task["uid"].as_str().unwrap_or_default()),
        }))
    }
}

const NOT_ITS_OWN: &str = "You cannot add to this one: it is read-only, or other people have it too. Choose another or tell the user.";

/// The collection of that id.
fn named(found: Vec<CachedCalendar>, id: &str) -> Result<CachedCalendar, NoResult> {
    let id = id.trim();
    match found
        .into_iter()
        .find(|c| id_of(&c.account_id, &c.href) == id)
    {
        Some(collection) => Ok(collection),
        None => say(
            "There is no such calendar or task list, or the user has not allowed it. calendars_and_lists gives the \
             ids of those you may read.",
        ),
    }
}

/// The one of that id, else all of them.
fn among(found: Vec<CachedCalendar>, id: Option<&str>) -> Result<Vec<CachedCalendar>, NoResult> {
    match id {
        Some(id) => Ok(vec![named(found, id)?]),
        None => Ok(found),
    }
}

/// Where the user finds it in Caley (frontend/src/lib/wiki-links.ts has the same addresses).
fn event_url(caller: &Caller, uid: &str, on: Option<&str>) -> String {
    let on = on.map(|day| format!("&on={day}")).unwrap_or_default();
    format!("{}/calendar/?uid={}{on}", caller.origin, encode(uid))
}

fn task_url(caller: &Caller, uid: &str) -> String {
    format!("{}/tasks/?uid={}", caller.origin, encode(uid))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalendarEvents {
    start: Option<String>,
    end: Option<String>,
    calendar: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Repeat {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    fn freq(self) -> &'static str {
        match self {
            Repeat::Daily => "DAILY",
            Repeat::Weekly => "WEEKLY",
            Repeat::Monthly => "MONTHLY",
            Repeat::Yearly => "YEARLY",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddEvent {
    calendar: String,
    title: String,
    date: String,
    end_date: Option<String>,
    start_time: Option<String>,
    end_time: Option<String>,
    timezone: Option<String>,
    location: Option<String>,
    notes: Option<String>,
    repeat: Option<Repeat>,
    repeat_until: Option<String>,
    reminder_minutes: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TasksList {
    list: Option<String>,
    #[serde(default)]
    completed: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Priority {
    High,
    Medium,
    Low,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddTask {
    list: String,
    title: String,
    notes: Option<String>,
    due: Option<String>,
    due_time: Option<String>,
    timezone: Option<String>,
    priority: Option<Priority>,
    repeat: Option<Repeat>,
}
