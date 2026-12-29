-- Tasks (VTODO) of task-capable collections, one row per calendar object (its href), read by caldav::tasks::parse_task
-- (overrides folded in: the current occurrence's state). DUE and DTSTART are kept as written (date, `HH:MM:SS` time or
-- NULL for a DATE, zone: NULL floating/DATE, 'UTC', or an IANA name) since their day depends on the viewer's zone;
-- `*_utc` is the instant (floating and DATE values read as UTC) for sorting.
CREATE TABLE cached_tasks (
    account_id        TEXT NOT NULL REFERENCES caldav_accounts(account_id) ON DELETE CASCADE,
    calendar_href     TEXT NOT NULL,
    href              TEXT NOT NULL,
    uid               TEXT NOT NULL,
    etag              TEXT NOT NULL DEFAULT '',
    raw_ical          TEXT NOT NULL,
    summary           TEXT NOT NULL DEFAULT '',
    description       TEXT NOT NULL DEFAULT '',
    location          TEXT NOT NULL DEFAULT '',
    status            TEXT NOT NULL DEFAULT 'needs-action',
    priority          INTEGER NOT NULL DEFAULT 0,
    percent           INTEGER NOT NULL DEFAULT 0,
    due_date          TEXT,
    due_time          TEXT,
    due_tz            TEXT,
    due_utc           INTEGER,
    start_date        TEXT,
    start_time        TEXT,
    start_tz          TEXT,
    start_utc         INTEGER,
    completed_utc     INTEGER,
    parent_uid        TEXT,
    sort_order        INTEGER,
    categories        TEXT NOT NULL DEFAULT '[]',
    rrule             TEXT,
    is_recurring      INTEGER NOT NULL DEFAULT 0,
    has_alarm         INTEGER NOT NULL DEFAULT 0,
    hide_subtasks     INTEGER NOT NULL DEFAULT 0,
    created_utc       INTEGER,
    last_modified_utc INTEGER,
    PRIMARY KEY (account_id, calendar_href, href)
);
CREATE INDEX cached_tasks_href ON cached_tasks(account_id, href);
CREATE INDEX cached_tasks_uid ON cached_tasks(account_id, uid);
