//! The demo's task lists and tasks (`cached_tasks`): Work (events and tasks), Home and Caley (tasks only), dates
//! relative to the day the demo first starts. Inserted only when missing, so edits survive a restart.

use chrono::{Datelike as _, NaiveDate, TimeDelta, Utc};
use sqlx::SqlitePool;

use super::{
    DEMO_CALDAV_ACCOUNT, DEMO_CALEY_LIST, DEMO_FAMILY_CAL, DEMO_HOME_LIST, DEMO_PERSONAL_CAL,
    DEMO_WORK_CAL, Demo,
};
use crate::db::CalDavAccountId;

/// The task lists: Home and Caley take tasks only; Personal and Family events only (Work both).
pub(super) async fn seed_task_lists(pool: &SqlitePool, demo: &Demo) -> anyhow::Result<()> {
    for (href, name, color) in [
        (DEMO_HOME_LIST, "Home", "#9C27B0"),
        (DEMO_CALEY_LIST, "Caley", "#7C4DFF"),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO cached_calendars
                (account_id, href, name, color, sync_token, last_synced, has_events, has_tasks)
             VALUES (?, ?, ?, ?, 'demo-token', strftime('%s','now'), 0, 1)",
        )
        .bind(demo.id(DEMO_CALDAV_ACCOUNT))
        .bind(href)
        .bind(name)
        .bind(color)
        .execute(pool)
        .await?;
    }
    for href in [DEMO_PERSONAL_CAL, DEMO_FAMILY_CAL] {
        sqlx::query("UPDATE cached_calendars SET has_tasks = 0 WHERE account_id = ? AND href = ?")
            .bind(demo.id(DEMO_CALDAV_ACCOUNT))
            .bind(href)
            .execute(pool)
            .await?;
    }
    Ok(())
}

struct TaskSeed {
    uid: &'static str,
    list: &'static str,
    /// the VTODO's lines besides UID, DTSTAMP and CREATED
    lines: Vec<String>,
}

fn date(d: NaiveDate) -> String {
    d.format("%Y%m%d").to_string()
}

/// The URL of a task made from the demo mail with this Message-ID (`src/demo/email.rs`), as the reader writes it.
fn mail_link(origin: &str, mid: &str) -> String {
    let mid = mid.trim_start_matches('<').trim_end_matches('>');
    let mid: String = url::form_urlencoded::byte_serialize(mid.as_bytes()).collect();
    format!("URL:{}/mail/?mid={mid}", origin.trim_end_matches('/'))
}

fn tasks(today: NaiveDate, origin: &str) -> Vec<TaskSeed> {
    let day = |n: i64| today + TimeDelta::days(n);
    let stamp = |d: NaiveDate, hms: &str| format!("{}T{hms}Z", date(d));
    let next_friday = day((4 - today.weekday().num_days_from_monday() as i64).rem_euclid(7));
    let next_sunday = day(6 - today.weekday().num_days_from_monday() as i64);
    let parent = "RELATED-TO;RELTYPE=PARENT:demo-task-slides".to_string();
    let s = |v: &str| v.to_string();
    vec![
        // ── Work ──
        TaskSeed {
            uid: "demo-task-report",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Send the quarterly report"),
                format!("DUE:{}T170000", date(today)),
                s("PRIORITY:1"),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:1024"),
                s(
                    "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nTRIGGER:-PT30M\r\nEND:VALARM",
                ),
            ],
        },
        TaskSeed {
            uid: "demo-task-slides",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Prepare the board slides"),
                s("DESCRIPTION:Numbers, outline and charts for Thursday's board meeting."),
                format!("DUE;VALUE=DATE:{}", date(day(3))),
                s("PRIORITY:5"),
                s("STATUS:IN-PROCESS"),
                s("PERCENT-COMPLETE:60"),
                s("CATEGORIES:board,slides"),
                s("X-APPLE-SORT-ORDER:2048"),
            ],
        },
        TaskSeed {
            uid: "demo-task-slides-numbers",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Collect the Q3 numbers"),
                parent.clone(),
                s("STATUS:COMPLETED"),
                s("PERCENT-COMPLETE:100"),
                format!("COMPLETED:{}", stamp(day(-1), "150000")),
                s("X-APPLE-SORT-ORDER:3072"),
            ],
        },
        TaskSeed {
            uid: "demo-task-slides-outline",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Draft the outline"),
                parent.clone(),
                format!("DUE;VALUE=DATE:{}", date(day(1))),
                s("STATUS:COMPLETED"),
                s("PERCENT-COMPLETE:100"),
                format!("COMPLETED:{}", stamp(today, "090000")),
                s("X-APPLE-SORT-ORDER:4096"),
            ],
        },
        TaskSeed {
            uid: "demo-task-slides-charts",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Design the charts"),
                parent,
                format!("DUE;VALUE=DATE:{}", date(day(2))),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:5120"),
            ],
        },
        TaskSeed {
            uid: "demo-task-badge",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Renew the conference badge"),
                format!("DUE;VALUE=DATE:{}", date(day(-3))),
                s("PRIORITY:5"),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:6144"),
            ],
        },
        TaskSeed {
            uid: "demo-task-timesheet",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Fill in the timesheet"),
                format!("DUE;VALUE=DATE:{}", date(next_friday)),
                s("RRULE:FREQ=WEEKLY;BYDAY=FR"),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:7168"),
            ],
        },
        TaskSeed {
            uid: "demo-task-reviews",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Review open pull requests"),
                s("PRIORITY:9"),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:8192"),
            ],
        },
        // made from mails (INBOX uids 4 and 10 of demo-work)
        TaskSeed {
            uid: "demo-task-invoice",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Pay invoice #2405"),
                s(
                    "DESCRIPTION:From: Accounts <billing@acme.example>\\nSubject: Invoice #2405 — May Services",
                ),
                format!("DUE;VALUE=DATE:{}", date(day(4))),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:9216"),
                mail_link(origin, "<invoice-may@work.example>"),
            ],
        },
        TaskSeed {
            uid: "demo-task-webhooks",
            list: DEMO_WORK_CAL,
            lines: vec![
                s("SUMMARY:Answer James about webhook signatures"),
                s(
                    "DESCRIPTION:From: James Wilson <james.wilson@citybank.example>\\nSubject: Integration question — webhook signatures",
                ),
                s("PRIORITY:5"),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:10240"),
                mail_link(origin, "<customer-inquiry@work.example>"),
            ],
        },
        // ── Home ──
        TaskSeed {
            uid: "demo-task-groceries",
            list: DEMO_HOME_LIST,
            lines: vec![
                s("SUMMARY:Buy groceries"),
                s("DESCRIPTION:Milk\\, eggs\\, bread\\, apples"),
                format!("DUE;VALUE=DATE:{}", date(day(1))),
                s("CATEGORIES:errands"),
                s("STATUS:NEEDS-ACTION"),
            ],
        },
        TaskSeed {
            uid: "demo-task-dentist",
            list: DEMO_HOME_LIST,
            lines: vec![
                s("SUMMARY:Book a dentist appointment"),
                format!("DUE;VALUE=DATE:{}", date(day(-1))),
                s("PRIORITY:1"),
                s("STATUS:NEEDS-ACTION"),
            ],
        },
        TaskSeed {
            uid: "demo-task-grandma",
            list: DEMO_HOME_LIST,
            lines: vec![
                s("SUMMARY:Call grandma"),
                format!("DUE;TZID=Europe/Berlin:{}T180000", date(next_sunday)),
                s("RRULE:FREQ=WEEKLY"),
                s("STATUS:NEEDS-ACTION"),
            ],
        },
        TaskSeed {
            uid: "demo-task-bike",
            list: DEMO_HOME_LIST,
            lines: vec![
                s("SUMMARY:Fix the bike tyre"),
                format!("DUE;VALUE=DATE:{}", date(day(-2))),
                s("STATUS:COMPLETED"),
                s("PERCENT-COMPLETE:100"),
                format!("COMPLETED:{}", stamp(day(-2), "170000")),
            ],
        },
        // ── Caley ──
        TaskSeed {
            uid: "demo-task-tick",
            list: DEMO_CALEY_LIST,
            lines: vec![
                s("SUMMARY:Tick off a task in the calendar"),
                format!("DUE;VALUE=DATE:{}", date(today)),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:1024"),
            ],
        },
        TaskSeed {
            uid: "demo-task-drag",
            list: DEMO_CALEY_LIST,
            lines: vec![
                s("SUMMARY:Drag a task to another day"),
                format!("DUE;VALUE=DATE:{}", date(day(2))),
                s("STATUS:NEEDS-ACTION"),
                s("X-APPLE-SORT-ORDER:2048"),
            ],
        },
        TaskSeed {
            uid: "demo-task-board",
            list: DEMO_CALEY_LIST,
            lines: vec![
                s("SUMMARY:Try the board view"),
                s("STATUS:IN-PROCESS"),
                s("PERCENT-COMPLETE:30"),
                s("X-APPLE-SORT-ORDER:3072"),
            ],
        },
        TaskSeed {
            uid: "demo-task-notes",
            list: DEMO_CALEY_LIST,
            lines: vec![
                s("SUMMARY:Read the release notes"),
                format!("DUE;VALUE=DATE:{}", date(today)),
                s("STATUS:COMPLETED"),
                s("PERCENT-COMPLETE:100"),
                format!("COMPLETED:{}", stamp(today, "080000")),
                s("X-APPLE-SORT-ORDER:4096"),
            ],
        },
    ]
}

pub(super) async fn seed_tasks(pool: &SqlitePool, demo: &Demo, origin: &str) -> anyhow::Result<()> {
    let now = Utc::now();
    let today = now.date_naive();
    let created = now.format("%Y%m%dT%H%M%SZ").to_string();
    for t in tasks(today, origin) {
        let href = format!("{}/{}.ics", t.list.trim_end_matches('/'), t.uid);
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM cached_tasks WHERE account_id = ? AND href = ?")
                .bind(demo.id(DEMO_CALDAV_ACCOUNT))
                .bind(&href)
                .fetch_optional(pool)
                .await?;
        if exists.is_some() {
            continue;
        }
        let raw = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Caley Demo//EN\r\nBEGIN:VTODO\r\nUID:{uid}\r\n\
             DTSTAMP:{created}\r\nCREATED:{created}\r\n{lines}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
            uid = t.uid,
            lines = t.lines.join("\r\n"),
        );
        crate::db::task_db::upsert_cached_task(
            pool,
            CalDavAccountId::internal(&demo.id(DEMO_CALDAV_ACCOUNT)),
            t.list,
            &href,
            "demo",
            &raw,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every seeded task is read back as written.
    #[test]
    fn every_seed_is_a_task() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        for t in tasks(today, "http://localhost:3000") {
            let raw = format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{}\r\n{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
                t.uid,
                t.lines.join("\r\n")
            );
            let task = crate::caldav::tasks::parse_task(&raw).expect(t.uid);
            assert_eq!(task.uid, t.uid);
            assert!(!task.summary.is_empty(), "{}", t.uid);
        }
        let linked: Vec<_> = tasks(today, "http://localhost:3000/")
            .into_iter()
            .filter_map(|t| {
                t.lines
                    .iter()
                    .find_map(|l| l.strip_prefix("URL:").map(str::to_owned))
            })
            .collect();
        assert_eq!(
            linked,
            [
                "http://localhost:3000/mail/?mid=invoice-may%40work.example",
                "http://localhost:3000/mail/?mid=customer-inquiry%40work.example",
            ]
        );
    }
}
