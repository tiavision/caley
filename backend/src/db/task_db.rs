//! The task cache (`cached_tasks`): one row per calendar object holding a VTODO, in collections that take tasks
//! (`cached_calendars.has_tasks`), read by `caldav::tasks::parse_task`. The sync stores tasks beside the events
//! (`calendar_db::apply_incremental_sync`, `replace_calendar_events` call [`store_tasks`] and [`delete_tasks`] in their
//! transactions); the task routes (`tasks.rs`) write the object they PUT with [`upsert_cached_task`].

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

use super::CalDavAccountId;
use crate::caldav::tasks::{TaskInfo, TaskStatus, TaskTime, TaskZone, mail_mid, parse_task};

/// A cached task as stored.
#[derive(FromRow, Clone, Debug)]
pub struct TaskRow {
    pub account_id: String,
    pub calendar_href: String,
    pub href: String,
    pub uid: String,
    pub etag: String,
    pub raw_ical: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    /// `TaskStatus::as_str`
    pub status: String,
    pub priority: i64,
    pub percent: i64,
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    pub due_tz: Option<String>,
    pub start_date: Option<String>,
    pub start_time: Option<String>,
    pub start_tz: Option<String>,
    pub completed_utc: Option<i64>,
    pub parent_uid: Option<String>,
    pub sort_order: Option<i64>,
    /// a JSON array of strings
    pub categories: String,
    pub rrule: Option<String>,
    pub has_alarm: bool,
    pub hide_subtasks: bool,
    pub created_utc: Option<i64>,
    /// the URL property
    pub url: Option<String>,
    /// the Message-ID (without `<>`) of the mail `url` links to (`caldav::tasks::mail_mid`)
    pub mail_mid: Option<String>,
}

impl TaskRow {
    pub fn status(&self) -> TaskStatus {
        TaskStatus::parse(&self.status).unwrap_or(TaskStatus::NeedsAction)
    }

    pub fn due(&self) -> Option<TaskTime> {
        task_time(&self.due_date, &self.due_time, &self.due_tz)
    }

    pub fn dtstart(&self) -> Option<TaskTime> {
        task_time(&self.start_date, &self.start_time, &self.start_tz)
    }

    pub fn completed(&self) -> Option<DateTime<Utc>> {
        self.completed_utc
            .and_then(|s| DateTime::<Utc>::from_timestamp(s, 0))
    }

    pub fn categories(&self) -> Vec<String> {
        serde_json::from_str(&self.categories).unwrap_or_default()
    }
}

const COLUMNS: &str = "account_id, calendar_href, href, uid, etag, raw_ical, summary, description, location, status, \
    priority, percent, due_date, due_time, due_tz, start_date, start_time, start_tz, completed_utc, parent_uid, \
    sort_order, categories, rrule, has_alarm != 0 AS has_alarm, hide_subtasks != 0 AS hide_subtasks, created_utc, url, mail_mid";

fn task_time(
    date: &Option<String>,
    time: &Option<String>,
    tz: &Option<String>,
) -> Option<TaskTime> {
    let date = NaiveDate::parse_from_str(date.as_deref()?, "%Y-%m-%d").ok()?;
    let time = time
        .as_deref()
        .and_then(|t| NaiveTime::parse_from_str(t, "%H:%M:%S").ok());
    let zone = match (time, tz.as_deref()) {
        (None, _) | (_, None) => TaskZone::Floating,
        (_, Some("UTC")) => TaskZone::Utc,
        (_, Some(name)) => TaskZone::Named(name.to_owned()),
    };
    Some(TaskTime { date, time, zone })
}

/// A time's columns: date, time, zone, instant (floating and DATE values read as UTC).
type TimeColumns = (Option<String>, Option<String>, Option<String>, Option<i64>);

fn time_columns(t: Option<&TaskTime>) -> TimeColumns {
    let Some(t) = t else {
        return (None, None, None, None);
    };
    let zone = match (&t.zone, t.time) {
        (_, None) | (TaskZone::Floating, _) => None,
        (TaskZone::Utc, _) => Some("UTC".to_owned()),
        (TaskZone::Named(name), _) => Some(name.clone()),
    };
    (
        Some(t.date.format("%Y-%m-%d").to_string()),
        t.time.map(|t| t.format("%H:%M:%S").to_string()),
        zone,
        Some(t.to_utc(chrono_tz::UTC).timestamp()),
    )
}

/// The object's task, `None` (logged) for an object without a VTODO or one that cannot be read.
pub fn read_task(href: &str, raw_ical: &str) -> Option<TaskInfo> {
    if !raw_ical.contains("VTODO") {
        return None;
    }
    match std::panic::catch_unwind(|| parse_task(raw_ical)) {
        Ok(Some(task)) if !task.uid.is_empty() => Some(task),
        Ok(_) => None,
        Err(_) => {
            eprintln!("[sync] skipping task object {href}: it cannot be read");
            None
        }
    }
}

/// A task the cache changed, for the pages (SSE).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRef {
    pub account_id: String,
    pub calendar_href: String,
    pub href: String,
    pub uid: String,
}

/// Writes the row of one object's task (inserted or replaced).
async fn write_row(
    conn: &mut SqliteConnection,
    account_id: &str,
    calendar_href: &str,
    href: &str,
    etag: &str,
    raw_ical: &str,
    task: &TaskInfo,
) -> anyhow::Result<()> {
    let (due_date, due_time, due_tz, due_utc) = time_columns(task.due.as_ref());
    let (start_date, start_time, start_tz, start_utc) = time_columns(task.dtstart.as_ref());
    sqlx::query(
        "INSERT INTO cached_tasks
             (account_id, calendar_href, href, uid, etag, raw_ical, summary, description, location, status,
              priority, percent, due_date, due_time, due_tz, due_utc, start_date, start_time, start_tz, start_utc,
              completed_utc, parent_uid, sort_order, categories, rrule, is_recurring, has_alarm, hide_subtasks,
              created_utc, last_modified_utc, url, mail_mid)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(account_id, calendar_href, href) DO UPDATE SET
             uid = excluded.uid, etag = excluded.etag, raw_ical = excluded.raw_ical, summary = excluded.summary,
             description = excluded.description, location = excluded.location, status = excluded.status,
             priority = excluded.priority, percent = excluded.percent, due_date = excluded.due_date,
             due_time = excluded.due_time, due_tz = excluded.due_tz, due_utc = excluded.due_utc,
             start_date = excluded.start_date, start_time = excluded.start_time, start_tz = excluded.start_tz,
             start_utc = excluded.start_utc, completed_utc = excluded.completed_utc,
             parent_uid = excluded.parent_uid, sort_order = excluded.sort_order, categories = excluded.categories,
             rrule = excluded.rrule, is_recurring = excluded.is_recurring, has_alarm = excluded.has_alarm,
             hide_subtasks = excluded.hide_subtasks, created_utc = excluded.created_utc,
             last_modified_utc = excluded.last_modified_utc, url = excluded.url, mail_mid = excluded.mail_mid",
    )
    .bind(account_id)
    .bind(calendar_href)
    .bind(href)
    .bind(&task.uid)
    .bind(etag)
    .bind(raw_ical)
    .bind(&task.summary)
    .bind(&task.description)
    .bind(&task.location)
    .bind(task.status.as_str())
    .bind(i64::from(task.priority))
    .bind(i64::from(task.percent))
    .bind(due_date)
    .bind(due_time)
    .bind(due_tz)
    .bind(due_utc)
    .bind(start_date)
    .bind(start_time)
    .bind(start_tz)
    .bind(start_utc)
    .bind(task.completed.map(|c| c.timestamp()))
    .bind(&task.parent_uid)
    .bind(task.sort_order)
    .bind(serde_json::to_string(&task.categories).unwrap_or_else(|_| "[]".into()))
    .bind(&task.rrule)
    .bind(task.rrule.is_some())
    .bind(task.has_alarm)
    .bind(task.hide_subtasks)
    .bind(task.created.map(|c| c.timestamp()))
    .bind(task.last_modified.map(|c| c.timestamp()))
    .bind(&task.url)
    .bind(task.url.as_deref().and_then(mail_mid))
    .execute(conn)
    .await?;
    Ok(())
}

/// Whether the collection takes tasks (a collection not cached: yes, as an absent component set says).
pub(crate) async fn takes_tasks(
    conn: &mut SqliteConnection,
    account_id: &str,
    calendar_href: &str,
) -> anyhow::Result<bool> {
    let has: Option<bool> = sqlx::query_scalar(
        "SELECT has_tasks != 0 FROM cached_calendars WHERE account_id = ? AND href = ?",
    )
    .bind(account_id)
    .bind(calendar_href)
    .fetch_optional(conn)
    .await?;
    Ok(has.unwrap_or(true))
}

/// Stores the tasks among a collection's changed objects `(href, etag, raw)` (an object that holds no task any more
/// leaves the cache), in the sync's transaction. The tasks stored and removed.
pub(crate) async fn store_tasks(
    conn: &mut SqliteConnection,
    account_id: &str,
    calendar_href: &str,
    objects: &[(String, String, String)],
) -> anyhow::Result<(Vec<TaskRef>, Vec<TaskRef>)> {
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    for (href, etag, raw) in objects {
        match read_task(href, raw) {
            Some(task) => {
                write_row(
                    &mut *conn,
                    account_id,
                    calendar_href,
                    href,
                    etag,
                    raw,
                    &task,
                )
                .await?;
                changed.push(TaskRef {
                    account_id: account_id.to_owned(),
                    calendar_href: calendar_href.to_owned(),
                    href: href.clone(),
                    uid: task.uid,
                });
            }
            None => removed.extend(
                delete_tasks(
                    &mut *conn,
                    account_id,
                    calendar_href,
                    std::slice::from_ref(href),
                )
                .await?,
            ),
        }
    }
    Ok((changed, removed))
}

/// Removes the tasks of the objects `hrefs` (deleted on the server), in the sync's transaction.
pub(crate) async fn delete_tasks(
    conn: &mut SqliteConnection,
    account_id: &str,
    calendar_href: &str,
    hrefs: &[String],
) -> anyhow::Result<Vec<TaskRef>> {
    let mut removed = Vec::new();
    for href in hrefs {
        let uid: Option<String> = sqlx::query_scalar(
            "DELETE FROM cached_tasks WHERE account_id = ? AND calendar_href = ? AND href = ? RETURNING uid",
        )
        .bind(account_id)
        .bind(calendar_href)
        .bind(href)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(uid) = uid {
            removed.push(TaskRef {
                account_id: account_id.to_owned(),
                calendar_href: calendar_href.to_owned(),
                href: href.clone(),
                uid,
            });
        }
    }
    Ok(removed)
}

/// Removes all of a collection's tasks (before a full refresh stores them again).
pub(crate) async fn clear_collection_tasks(
    conn: &mut SqliteConnection,
    account_id: &str,
    calendar_href: &str,
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM cached_tasks WHERE account_id = ? AND calendar_href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(conn)
        .await?;
    Ok(())
}

/// Caches the object a task route just wrote (its new ETag, or empty so the next sync reads it again). The task
/// stored; `None` when the object holds no task (nothing stored).
pub async fn upsert_cached_task(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    href: &str,
    etag: &str,
    raw_ical: &str,
) -> anyhow::Result<Option<TaskRow>> {
    let Some(task) = read_task(href, raw_ical) else {
        return Ok(None);
    };
    let mut conn = pool.acquire().await?;
    write_row(
        &mut conn,
        account.as_str(),
        calendar_href,
        href,
        etag,
        raw_ical,
        &task,
    )
    .await?;
    get_task(pool, account, href).await
}

/// The account's cached task of the object `href`.
pub async fn get_task(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    href: &str,
) -> anyhow::Result<Option<TaskRow>> {
    let sql =
        format!("SELECT {COLUMNS} FROM cached_tasks WHERE account_id = ? AND href = ? LIMIT 1");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(account.as_str())
        .bind(href)
        .fetch_optional(pool)
        .await?)
}

/// Removes the account's task of the object `href` from the cache.
pub async fn delete_cached_task(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    href: &str,
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM cached_tasks WHERE account_id = ? AND href = ?")
        .bind(account.as_str())
        .bind(href)
        .execute(pool)
        .await?;
    Ok(())
}

/// Every cached task of the user's CalDAV accounts.
pub async fn user_tasks(pool: &SqlitePool, user_id: &str) -> anyhow::Result<Vec<TaskRow>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM cached_tasks
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(user_id)
        .fetch_all(pool)
        .await?)
}

/// The user's open tasks that may remind around `now` (epoch seconds): those with alarms, and those due (else
/// starting) within two days of it (floating times and days are stored as UTC's, up to 14 hours off).
pub async fn tasks_to_remind(
    pool: &SqlitePool,
    user_id: &str,
    now: i64,
) -> anyhow::Result<Vec<TaskRow>> {
    const AROUND: i64 = 2 * 24 * 60 * 60;
    let sql = format!(
        "SELECT {COLUMNS} FROM cached_tasks
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)
           AND status NOT IN ('completed', 'cancelled')
           AND (has_alarm != 0 OR COALESCE(due_utc, start_utc) BETWEEN ? AND ?)"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(user_id)
        .bind(now - AROUND)
        .bind(now + AROUND)
        .fetch_all(pool)
        .await?)
}
