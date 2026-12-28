//! When tasks remind: the times an open task's notification is due, for the user's devices (reminders.rs, pushed)
//! and for an open page (`GET /api/tasks/reminders`, `<task-reminders>` in the nav rail), with the same tags.
//!
//! A task reminds by its own alarms (VALARM, which other apps write), else when it is due: at its time, or at
//! [`DAY_HOUR`] on a day without one (DUE, else DTSTART: the day the calendar shows it on). Floating times and days
//! are the viewer's (the device's, or the page's zone).

use std::collections::BTreeSet;

use chrono::{DateTime, NaiveDateTime, NaiveTime};

use crate::caldav::Alarm;
use crate::caldav::tasks::{TaskTime, TaskZone, task_alarms};
use crate::db::task_db::TaskRow;

/// The hour a task due on a day, without a time, reminds at.
const DAY_HOUR: u32 = 9;
const DAY: i64 = 24 * 60 * 60;

/// The instants (epoch seconds, ascending) the task reminds at in `tz`; none for a done task, and none before the
/// task was made (one added at noon for today does not remind of 9:00).
pub(crate) fn fire_times(row: &TaskRow, tz: chrono_tz::Tz) -> BTreeSet<i64> {
    if row.status().is_done() {
        return BTreeSet::new();
    }
    let (due, start) = (row.due(), row.dtstart());
    let when_due = due.as_ref().or(start.as_ref()).map(|t| at_due(t, tz));
    let alarms = if row.has_alarm {
        // the object is anyone's: one its reader panics on reminds when it is due
        std::panic::catch_unwind(|| task_alarms(&row.raw_ical)).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut fires: BTreeSet<i64> = alarms
        .iter()
        .filter_map(|alarm| match alarm.trigger_type.as_str() {
            // An absolute alarm stays where it was when the task is moved to another day (or repeats): one from a
            // day or more before the task is due is a former date's, and does not stand for this one's.
            "absolute" => absolute(alarm).filter(|at| when_due.is_none_or(|due| *at > due - DAY)),
            "end" => relative(due.as_ref().or(start.as_ref())?, alarm, tz),
            _ => relative(start.as_ref().or(due.as_ref())?, alarm, tz),
        })
        .collect();
    if fires.is_empty() {
        fires.extend(when_due);
    }
    fires.retain(|at| row.created_utc.is_none_or(|made| *at >= made));
    fires
}

fn at_due(t: &TaskTime, tz: chrono_tz::Tz) -> i64 {
    match t.time {
        Some(_) => t.to_utc(tz).timestamp(),
        None => TaskTime {
            date: t.date,
            time: NaiveTime::from_hms_opt(DAY_HOUR, 0, 0),
            zone: TaskZone::Floating,
        }
        .to_utc(tz)
        .timestamp(),
    }
}

/// An alarm counted from `t`: from midnight for a day, but one on the day itself without an offset is [`DAY_HOUR`]'s.
fn relative(t: &TaskTime, alarm: &Alarm, tz: chrono_tz::Tz) -> Option<i64> {
    let minutes = alarm.minutes?;
    if t.time.is_none() && minutes == 0 {
        return Some(at_due(t, tz));
    }
    t.to_utc(tz)
        .timestamp()
        .checked_add(minutes.checked_mul(60)?)
}

fn absolute(alarm: &Alarm) -> Option<i64> {
    let at = alarm.datetime.as_deref()?.trim_end_matches('Z');
    NaiveDateTime::parse_from_str(at, "%Y%m%dT%H%M%S")
        .ok()
        .map(|at| at.and_utc().timestamp())
}

/// The tag of a task's notification, the same on a device and on a page, so they replace each other.
pub(crate) fn tag(uid: &str, fire: i64) -> String {
    crate::reminders::reminder_tag(uid, fire)
}

/// The Tasks page with the task open.
pub(crate) fn url(uid: &str) -> String {
    let uid: String = url::form_urlencoded::byte_serialize(uid.as_bytes()).collect();
    format!("/tasks/?uid={uid}")
}

/// What a device's notification says of the task: its title, and the instant (a time) or day it is due.
pub(crate) fn payload(
    row: &TaskRow,
    tz: chrono_tz::Tz,
    fire: i64,
) -> crate::notifications::Payload {
    let due = row.due().or_else(|| row.dtstart());
    let day = due
        .as_ref()
        .map(|t| t.local_date(tz))
        .or_else(|| DateTime::from_timestamp(fire, 0).map(|at| at.with_timezone(&tz).date_naive()))
        .unwrap_or_default();
    let start = due
        .as_ref()
        .filter(|t| t.time.is_some())
        .map(|t| t.to_utc(tz).timestamp());
    crate::notifications::Payload::Reminder {
        summary: row.summary.clone(),
        location: row.location.clone(),
        start,
        end: None,
        all_day: start.is_none(),
        date: day.format("%Y-%m-%d").to_string(),
        tag: tag(&row.uid, fire),
        url: url(&row.uid),
        task: true,
    }
}

#[cfg(test)]
#[path = "task_reminders_tests.rs"]
mod tests;
