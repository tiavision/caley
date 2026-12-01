use chrono::{DateTime, NaiveDate, NaiveTime, Utc};

use super::*;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 10, 30, 0).unwrap()
}

fn crlf(lines: &[&str]) -> String {
    lines.iter().map(|l| format!("{l}\r\n")).collect()
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn time(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

/// The unfolded lines of an object.
fn lines(raw: &str) -> Vec<String> {
    Doc::parse(raw).lines.into_iter().map(|l| l.text).collect()
}

/// The raw (folded) lines of `before` that are not in `after`, and those of `after` not in `before`,
/// by their exact bytes.
fn changed(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let a: Vec<String> = Doc::parse(before)
        .lines
        .into_iter()
        .map(|l| l.raw)
        .collect();
    let b: Vec<String> = Doc::parse(after).lines.into_iter().map(|l| l.raw).collect();
    let removed = a.iter().filter(|l| !b.contains(l)).cloned().collect();
    let added = b.iter().filter(|l| !a.contains(l)).cloned().collect();
    (removed, added)
}

fn names(raws: &[String]) -> Vec<String> {
    let mut out: Vec<String> = raws
        .iter()
        .map(|r| {
            let text = r.trim_end();
            text.split([';', ':']).next().unwrap().to_string()
        })
        .collect();
    out.sort();
    out
}

fn count(raw: &str, needle: &str) -> usize {
    lines(raw).iter().filter(|l| l.starts_with(needle)).count()
}

// ── Shapes other clients write ───────────────────────────────────────────────

fn nextcloud() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//Nextcloud Tasks v0.16.1",
        "BEGIN:VTODO",
        "UID:child-1",
        "CREATED:20261101T080000",
        "LAST-MODIFIED:20261102T080000",
        "DTSTAMP:20261102T080000",
        "SUMMARY:Write the report",
        "PRIORITY:1",
        "PERCENT-COMPLETE:60",
        "STATUS:IN-PROCESS",
        "RELATED-TO:parent-uid",
        "X-APPLE-SORT-ORDER:-2147483000",
        "X-OC-HIDESUBTASKS:1",
        "CATEGORIES:Work,Q4\\, urgent",
        "CATEGORIES:Reports",
        "DUE;VALUE=DATE:20261203",
        "BEGIN:VALARM",
        "ACTION:DISPLAY",
        "TRIGGER;RELATED=START:-PT15M",
        "END:VALARM",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

fn tasks_org() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:+//IDN tasks.org//android-130804//EN",
        "BEGIN:VTODO",
        "DTSTAMP:20261120T101010Z",
        "UID:3361917542137413421",
        "CREATED:20261120T100000Z",
        "LAST-MODIFIED:20261120T101010Z",
        "SUMMARY:Buy milk",
        "DESCRIPTION:Two litres\\, organic\\nfrom the market",
        "PRIORITY:9",
        "RELATED-TO;RELTYPE=PARENT:groceries-uid",
        "RELATED-TO;RELTYPE=CHILD:other-uid",
        "X-MOZ-LASTACK:20261120T100500Z",
        "X-MOZ-SNOOZE-TIME:20261121T080000Z",
        "X-TASKS-ORG-UNKNOWN;X-PARAM=\"a;b:c\":keep me exactly",
        "SEQUENCE:3",
        "DUE;TZID=Europe/Berlin:20261204T180000",
        "ATTACH;FMTTYPE=text/plain;ENCODING=BASE64;VALUE=BINARY:aGVsbG8gd29ybGQgaGVsbG8gd29y",
        " bGQgaGVsbG8gd29ybGQgaGVsbG8gd29ybGQgaGVsbG8gd29ybGQ=",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

#[test]
fn reads_nextcloud_tasks() {
    let t = parse_task(&nextcloud()).unwrap();
    assert_eq!(t.uid, "child-1");
    assert_eq!(t.summary, "Write the report");
    assert_eq!(t.status, TaskStatus::InProcess);
    assert_eq!(t.priority, 1);
    assert_eq!(t.percent, 60);
    assert_eq!(t.parent_uid.as_deref(), Some("parent-uid"));
    assert_eq!(t.sort_order, Some(-2147483000));
    assert!(t.hide_subtasks);
    assert!(t.has_alarm);
    assert_eq!(t.categories, vec!["Work", "Q4, urgent", "Reports"]);
    assert_eq!(
        t.due,
        Some(TaskTime {
            date: date(2026, 12, 3),
            time: None,
            zone: TaskZone::Floating
        })
    );
    assert_eq!(t.dtstart, None);
    assert_eq!(t.rrule, None);
    assert_eq!(
        t.created,
        Some(Utc.with_ymd_and_hms(2026, 11, 1, 8, 0, 0).unwrap())
    );
}

#[test]
fn reads_tasks_org() {
    let t = parse_task(&tasks_org()).unwrap();
    assert_eq!(t.description, "Two litres, organic\nfrom the market");
    assert_eq!(t.parent_uid.as_deref(), Some("groceries-uid"));
    assert_eq!(t.priority, 9);
    assert_eq!(t.status, TaskStatus::NeedsAction);
    let due = t.due.unwrap();
    assert_eq!(due.zone, TaskZone::Named("Europe/Berlin".into()));
    assert_eq!(due.time, Some(time(18, 0)));
    assert_eq!(
        due.to_utc(chrono_tz::UTC),
        Utc.with_ymd_and_hms(2026, 12, 4, 17, 0, 0).unwrap()
    );
    assert!(!t.has_alarm);
}

#[test]
fn a_child_relation_first_is_not_the_parent() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:a",
        "RELATED-TO;RELTYPE=CHILD:c",
        "RELATED-TO;RELTYPE=SIBLING:s",
        "RELATED-TO;RELTYPE=parent:p",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    assert_eq!(parse_task(&raw).unwrap().parent_uid.as_deref(), Some("p"));
}

#[test]
fn no_vtodo_is_none() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VEVENT",
        "UID:e",
        "DTSTART:20261201T100000Z",
        "END:VEVENT",
        "END:VCALENDAR",
    ]);
    assert!(parse_task(&raw).is_none());
    assert!(parse_task("").is_none());
    assert!(complete(&raw, now()).is_err());
    assert!(apply_edit(&raw, &TaskEdit::default(), now()).is_err());
}

#[test]
fn completed_without_status() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:a",
        "COMPLETED:20261130T120000Z",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(
        t.completed,
        Some(Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap())
    );
}

// ── Zones ────────────────────────────────────────────────────────────────────

#[test]
fn windows_and_vtimezone_only_zones() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTIMEZONE",
        "TZID:Custom Zone",
        "BEGIN:STANDARD",
        "DTSTART:19700101T000000",
        "TZOFFSETFROM:+0300",
        "TZOFFSETTO:+0300",
        "END:STANDARD",
        "END:VTIMEZONE",
        "BEGIN:VTODO",
        "UID:a",
        "DTSTART;TZID=W. Europe Standard Time:20261201T090000",
        "DUE;TZID=Custom Zone:20261201T120000",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let t = parse_task(&raw).unwrap();
    assert_eq!(
        t.dtstart.unwrap().zone,
        TaskZone::Named("Europe/Berlin".into())
    );
    let due = t.due.unwrap();
    assert_eq!(due.zone, TaskZone::Utc);
    assert_eq!(due.time, Some(time(9, 0)));
}

#[test]
fn task_time_conversions() {
    let berlin: chrono_tz::Tz = "Europe/Berlin".parse().unwrap();
    let ny: chrono_tz::Tz = "America/New_York".parse().unwrap();
    let floating = TaskTime {
        date: date(2026, 7, 1),
        time: Some(time(23, 30)),
        zone: TaskZone::Floating,
    };
    assert_eq!(
        floating.to_utc(berlin),
        Utc.with_ymd_and_hms(2026, 7, 1, 21, 30, 0).unwrap()
    );
    assert_eq!(floating.local_date(ny), date(2026, 7, 1));
    let utc = TaskTime {
        date: date(2026, 7, 2),
        time: Some(time(1, 0)),
        zone: TaskZone::Utc,
    };
    assert_eq!(utc.local_date(ny), date(2026, 7, 1));
    let day = TaskTime {
        date: date(2026, 7, 2),
        time: None,
        zone: TaskZone::Floating,
    };
    assert_eq!(day.local_date(ny), date(2026, 7, 2));
    assert_eq!(
        day.to_utc(ny),
        Utc.with_ymd_and_hms(2026, 7, 2, 4, 0, 0).unwrap()
    );
    let named = TaskTime {
        date: date(2026, 1, 15),
        time: Some(time(9, 0)),
        zone: TaskZone::Named("Europe/Berlin".into()),
    };
    assert_eq!(
        named.to_utc(ny),
        Utc.with_ymd_and_hms(2026, 1, 15, 8, 0, 0).unwrap()
    );
    // in the spring-forward gap
    let gap = TaskTime {
        date: date(2026, 3, 29),
        time: Some(time(2, 30)),
        zone: TaskZone::Named("Europe/Berlin".into()),
    };
    assert_eq!(
        gap.to_utc(ny),
        Utc.with_ymd_and_hms(2026, 3, 29, 1, 30, 0).unwrap()
    );
}

// ── Editing in place ─────────────────────────────────────────────────────────

#[test]
fn an_edit_keeps_every_other_line_byte_for_byte() {
    let raw = tasks_org();
    let edit = TaskEdit {
        summary: Some("Buy oat milk".into()),
        ..TaskEdit::default()
    };
    let out = apply_edit(&raw, &edit, now()).unwrap();
    let (removed, added) = changed(&raw, &out);
    assert_eq!(
        names(&removed),
        ["DTSTAMP", "LAST-MODIFIED", "SEQUENCE", "SUMMARY"]
    );
    assert_eq!(
        names(&added),
        ["DTSTAMP", "LAST-MODIFIED", "SEQUENCE", "SUMMARY"]
    );
    assert!(out.contains("SUMMARY:Buy oat milk\r\n"));
    assert!(out.contains("SEQUENCE:4\r\n"));
    assert!(out.contains("DTSTAMP:20261201T103000Z\r\n"));
    assert!(out.contains("LAST-MODIFIED:20261201T103000Z\r\n"));
    // the folded ATTACH and the quoted parameter are untouched
    assert!(out.contains(
        "ATTACH;FMTTYPE=text/plain;ENCODING=BASE64;VALUE=BINARY:aGVsbG8gd29ybGQgaGVsbG8gd29y\r\n bGQg"
    ));
    assert!(out.contains("X-TASKS-ORG-UNKNOWN;X-PARAM=\"a;b:c\":keep me exactly\r\n"));
    // the lines keep their order
    let l = lines(&out);
    let pos = |p: &str| l.iter().position(|x| x.starts_with(p)).unwrap();
    assert!(pos("CREATED") < pos("SUMMARY") && pos("SUMMARY") < pos("DESCRIPTION"));
}

#[test]
fn an_edit_without_changes_only_stamps() {
    let raw = nextcloud();
    let out = apply_edit(&raw, &TaskEdit::default(), now()).unwrap();
    let (removed, added) = changed(&raw, &out);
    assert_eq!(names(&removed), ["DTSTAMP", "LAST-MODIFIED"]);
    assert_eq!(names(&added), ["DTSTAMP", "LAST-MODIFIED"]);
}

#[test]
fn lf_only_objects_keep_their_line_ends() {
    let raw = tasks_org().replace("\r\n", "\n");
    let out = apply_edit(
        &raw,
        &TaskEdit {
            location: Some("Market".into()),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(out.contains("\nX-MOZ-LASTACK:20261120T100500Z\n"));
    assert!(out.contains("LOCATION:Market\r\n"));
    assert_eq!(parse_task(&out).unwrap().location, "Market");
}

#[test]
fn long_lines_written_are_folded() {
    let raw = nextcloud();
    let summary = "ä".repeat(100);
    let out = apply_edit(
        &raw,
        &TaskEdit {
            summary: Some(summary.clone()),
            description: Some("line one\r\nline two; with, punctuation\\".into()),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    for physical in out.split("\r\n") {
        assert!(physical.len() <= 75, "{physical:?}");
    }
    let t = parse_task(&out).unwrap();
    assert_eq!(t.summary, summary);
    assert_eq!(t.description, "line one\nline two; with, punctuation\\");
}

#[test]
fn every_field_written_and_read_back() {
    let raw = nextcloud();
    let edit = TaskEdit {
        summary: Some("New".into()),
        description: Some("Desc".into()),
        location: Some("Office".into()),
        priority: Some(3),
        percent: Some(0),
        due: Some(Some(TaskTime {
            date: date(2026, 12, 10),
            time: Some(time(17, 0)),
            zone: TaskZone::Named("Europe/Berlin".into()),
        })),
        dtstart: Some(Some(TaskTime {
            date: date(2026, 12, 9),
            time: Some(time(8, 0)),
            zone: TaskZone::Utc,
        })),
        parent_uid: Some(Some("new-parent".into())),
        sort_order: Some(42),
        categories: Some(vec!["a,b".into(), "c".into(), "c".into(), " ".into()]),
        rrule: Some(Some("RRULE:FREQ=WEEKLY;COUNT=5".into())),
        hide_subtasks: Some(false),
        status: None,
        url: Some(Some("https://example.org/x".into())),
    };
    let out = apply_edit(&raw, &edit, now()).unwrap();
    assert!(out.contains("URL:https://example.org/x\r\n"));
    assert!(out.contains("DUE;TZID=Europe/Berlin:20261210T170000\r\n"));
    assert!(out.contains("DTSTART:20261209T080000Z\r\n"));
    assert!(out.contains("RELATED-TO;RELTYPE=PARENT:new-parent\r\n"));
    assert!(out.contains("PRIORITY:1\r\n"));
    assert!(out.contains("CATEGORIES:a\\,b,c\r\n"));
    assert_eq!(count(&out, "CATEGORIES"), 1);
    assert_eq!(count(&out, "PERCENT-COMPLETE"), 0);
    assert_eq!(count(&out, "X-OC-HIDESUBTASKS"), 0);
    // the alarm is still there, after the properties
    let l = lines(&out);
    let pos = |p: &str| l.iter().position(|x| x.starts_with(p)).unwrap();
    assert!(pos("LOCATION") < pos("BEGIN:VALARM"));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.summary, "New");
    assert_eq!(t.location, "Office");
    assert_eq!(t.priority, 1);
    assert_eq!(t.percent, 0);
    assert_eq!(t.sort_order, Some(42));
    assert_eq!(t.categories, vec!["a,b", "c"]);
    assert_eq!(t.parent_uid.as_deref(), Some("new-parent"));
    assert_eq!(t.rrule.as_deref(), Some("FREQ=WEEKLY;COUNT=5"));
    assert!(!t.hide_subtasks);
    assert!(t.has_alarm);
    assert_eq!(t.due.unwrap().date, date(2026, 12, 10));

    // removing
    let out = apply_edit(
        &out,
        &TaskEdit {
            due: Some(None),
            dtstart: Some(None),
            parent_uid: Some(None),
            categories: Some(vec![]),
            rrule: Some(None),
            priority: Some(0),
            summary: Some(String::new()),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    for gone in [
        "DUE",
        "DTSTART",
        "RELATED-TO",
        "CATEGORIES",
        "RRULE",
        "PRIORITY",
        "SUMMARY",
    ] {
        assert_eq!(count(&out, gone), 0, "{gone}");
    }
}

#[test]
fn priorities_written_as_1_5_9() {
    for (given, written) in [(1, "1"), (4, "1"), (5, "5"), (6, "9"), (9, "9"), (200, "9")] {
        let out = apply_edit(
            &nextcloud(),
            &TaskEdit {
                priority: Some(given),
                ..TaskEdit::default()
            },
            now(),
        )
        .unwrap();
        assert!(out.contains(&format!("PRIORITY:{written}\r\n")), "{given}");
    }
}

#[test]
fn parent_edit_keeps_other_relations() {
    let raw = tasks_org();
    let out = apply_edit(
        &raw,
        &TaskEdit {
            parent_uid: Some(Some("other-parent".into())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(out.contains("RELATED-TO;RELTYPE=CHILD:other-uid\r\n"));
    assert!(!out.contains("groceries-uid"));
    assert_eq!(
        parse_task(&out).unwrap().parent_uid.as_deref(),
        Some("other-parent")
    );
    // Nextcloud's relation without RELTYPE is the parent, replaced
    let out = apply_edit(
        &nextcloud(),
        &TaskEdit {
            parent_uid: Some(Some("p2".into())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(!out.contains("RELATED-TO:parent-uid"));
    assert_eq!(count(&out, "RELATED-TO"), 1);
}

#[test]
fn a_rule_caley_does_not_expand_is_refused() {
    for rule in [
        "FREQ=SECONDLY",
        "FREQ=MINUTELY;INTERVAL=1",
        "FREQ=DAILY\r\nX:1",
        "FREQ=DAILY;X=ä",
        "",
        "COUNT=3",
    ] {
        let edit = TaskEdit {
            rrule: Some(Some(rule.into())),
            ..TaskEdit::default()
        };
        assert!(apply_edit(&nextcloud(), &edit, now()).is_err(), "{rule:?}");
        // a new task leaves it out
        let raw = new_task("u", &edit, now());
        assert_eq!(count(&raw, "RRULE"), 0);
    }
}

#[test]
fn only_the_master_is_edited() {
    let raw = jtx();
    let out = apply_edit(
        &raw,
        &TaskEdit {
            summary: Some("Water the plants".into()),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    // the override keeps its own summary
    assert_eq!(count(&out, "SUMMARY:Water the plants"), 1);
    assert_eq!(count(&out, "SUMMARY:Water plants"), 1);
}

// ── Completing and reopening ─────────────────────────────────────────────────

#[test]
fn complete_and_reopen_a_plain_task() {
    let raw = tasks_org();
    let done = complete(&raw, now()).unwrap();
    assert!(done.contains("STATUS:COMPLETED\r\n"));
    assert!(done.contains("COMPLETED:20261201T103000Z\r\n"));
    assert!(done.contains("PERCENT-COMPLETE:100\r\n"));
    let t = parse_task(&done).unwrap();
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.completed, Some(now()));
    assert_eq!(t.percent, 100);
    // completing again changes nothing
    assert_eq!(complete(&done, now()).unwrap(), done);

    let open = reopen(&done, now()).unwrap();
    assert!(open.contains("STATUS:NEEDS-ACTION\r\n"));
    assert_eq!(count(&open, "COMPLETED"), 0);
    assert_eq!(count(&open, "PERCENT-COMPLETE"), 0);
    // reopening an open task changes nothing
    assert_eq!(reopen(&open, now()).unwrap(), open);
}

#[test]
fn reopen_keeps_a_partial_percent() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:a",
        "STATUS:COMPLETED",
        "PERCENT-COMPLETE:40",
        "COMPLETED:20261130T120000Z",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let open = reopen(&raw, now()).unwrap();
    let t = parse_task(&open).unwrap();
    assert_eq!(t.status, TaskStatus::InProcess);
    assert_eq!(t.percent, 40);
    assert_eq!(t.completed, None);
}

#[test]
fn status_edits() {
    let raw = tasks_org();
    let set = |raw: &str, status| {
        apply_edit(
            raw,
            &TaskEdit {
                status: Some(status),
                ..TaskEdit::default()
            },
            now(),
        )
        .unwrap()
    };
    let doing = set(&raw, TaskStatus::InProcess);
    assert_eq!(parse_task(&doing).unwrap().status, TaskStatus::InProcess);
    let done = set(&doing, TaskStatus::Completed);
    assert_eq!(parse_task(&done).unwrap().status, TaskStatus::Completed);
    // out of Done into Doing: no COMPLETED, no 100 %
    let doing = set(&done, TaskStatus::InProcess);
    let t = parse_task(&doing).unwrap();
    assert_eq!(
        (t.status, t.completed, t.percent),
        (TaskStatus::InProcess, None, 0)
    );
    let todo = set(&doing, TaskStatus::NeedsAction);
    assert_eq!(parse_task(&todo).unwrap().status, TaskStatus::NeedsAction);
    let cancelled = set(&todo, TaskStatus::Cancelled);
    assert_eq!(
        parse_task(&cancelled).unwrap().status,
        TaskStatus::Cancelled
    );
    let todo = set(&cancelled, TaskStatus::NeedsAction);
    assert_eq!(parse_task(&todo).unwrap().status, TaskStatus::NeedsAction);
    // a percent with the status
    let out = apply_edit(
        &todo,
        &TaskEdit {
            percent: Some(30),
            status: Some(TaskStatus::InProcess),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    let t = parse_task(&out).unwrap();
    assert_eq!((t.status, t.percent), (TaskStatus::InProcess, 30));
}

fn weekly_berlin() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "BEGIN:VTODO",
        "UID:weekly",
        "DTSTART;TZID=Europe/Berlin:20260326T090000",
        "DUE;TZID=Europe/Berlin:20260326T170000",
        "RRULE:FREQ=WEEKLY",
        "SUMMARY:Weekly review",
        "X-CUSTOM:stays",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

#[test]
fn completing_a_repeating_task_moves_it_forward_across_dst() {
    let raw = weekly_berlin();
    let before = parse_task(&raw).unwrap();
    assert_eq!(before.rrule.as_deref(), Some("FREQ=WEEKLY"));
    let out = complete(&raw, now()).unwrap();
    assert!(out.contains("DTSTART;TZID=Europe/Berlin:20260402T090000\r\n"));
    assert!(out.contains("DUE;TZID=Europe/Berlin:20260402T170000\r\n"));
    assert!(out.contains("STATUS:NEEDS-ACTION\r\n"));
    assert!(out.contains("RRULE:FREQ=WEEKLY\r\n"));
    assert!(out.contains("X-CUSTOM:stays\r\n"));
    assert_eq!(count(&out, "COMPLETED"), 0);
    let t = parse_task(&out).unwrap();
    assert_eq!(t.status, TaskStatus::NeedsAction);
    // 09:00 local both times: CET before, CEST after
    assert_eq!(
        before.dtstart.unwrap().to_utc(chrono_tz::UTC),
        Utc.with_ymd_and_hms(2026, 3, 26, 8, 0, 0).unwrap()
    );
    assert_eq!(
        t.dtstart.unwrap().to_utc(chrono_tz::UTC),
        Utc.with_ymd_and_hms(2026, 4, 2, 7, 0, 0).unwrap()
    );
}

#[test]
fn count_is_lowered_and_the_last_occurrence_completes() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:d",
        "DTSTART;VALUE=DATE:20261130",
        "DUE;VALUE=DATE:20261201",
        "RRULE:FREQ=DAILY;COUNT=3;INTERVAL=2",
        "PERCENT-COMPLETE:20",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let one = complete(&raw, now()).unwrap();
    assert!(one.contains("DTSTART;VALUE=DATE:20261202\r\n"));
    assert!(one.contains("DUE;VALUE=DATE:20261203\r\n"));
    assert!(one.contains("RRULE:FREQ=DAILY;COUNT=2;INTERVAL=2\r\n"));
    assert_eq!(count(&one, "PERCENT-COMPLETE"), 0);
    let two = complete(&one, now()).unwrap();
    assert!(two.contains("RRULE:FREQ=DAILY;COUNT=1;INTERVAL=2\r\n"));
    assert!(two.contains("DTSTART;VALUE=DATE:20261204\r\n"));
    assert_eq!(parse_task(&two).unwrap().status, TaskStatus::NeedsAction);
    let three = complete(&two, now()).unwrap();
    assert!(three.contains("RRULE:FREQ=DAILY;COUNT=1;INTERVAL=2\r\n"));
    assert!(three.contains("DTSTART;VALUE=DATE:20261204\r\n"));
    let t = parse_task(&three).unwrap();
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.completed, Some(now()));
    // and stays completed
    assert_eq!(complete(&three, now()).unwrap(), three);
}

#[test]
fn until_passed_completes() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:u",
        "DTSTART:20261101T090000Z",
        "RRULE:FREQ=WEEKLY;UNTIL=20261105T000000Z",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let out = complete(&raw, now()).unwrap();
    assert!(out.contains("DTSTART:20261101T090000Z\r\n"));
    assert_eq!(parse_task(&out).unwrap().status, TaskStatus::Completed);
}

#[test]
fn a_rule_on_due_alone_moves_due() {
    // tasks.org repeats a task with only a DUE
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:t",
        "DUE:20261130T180000",
        "RRULE:FREQ=MONTHLY;BYMONTHDAY=30",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let out = complete(&raw, now()).unwrap();
    assert!(out.contains("DUE:20261230T180000\r\n"), "{out}");
    assert_eq!(count(&out, "DTSTART"), 0);
}

#[test]
fn exdates_are_skipped_when_moving() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:x",
        "DTSTART;VALUE=DATE:20261201",
        "RRULE:FREQ=DAILY",
        "EXDATE;VALUE=DATE:20261202,20261203",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let out = complete(&raw, now()).unwrap();
    assert!(out.contains("DTSTART;VALUE=DATE:20261204\r\n"), "{out}");

    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:x",
        "DTSTART;TZID=Europe/Berlin:20261201T090000",
        "RRULE:FREQ=DAILY",
        "EXDATE;TZID=Europe/Berlin:20261202T090000",
        "EXDATE:20261203T080000Z",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let out = complete(&raw, now()).unwrap();
    assert!(
        out.contains("DTSTART;TZID=Europe/Berlin:20261204T090000\r\n"),
        "{out}"
    );
}

// ── Overrides (jtx Board, Thunderbird) ───────────────────────────────────────

fn jtx() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:+//IDN bitfire.at//jtx Board//EN",
        "BEGIN:VTODO",
        "UID:jtx-1",
        "DTSTAMP:20261120T100000Z",
        "SUMMARY:Water plants",
        "CATEGORIES:Home",
        "DTSTART;VALUE=DATE:20261128",
        "DUE;VALUE=DATE:20261129",
        "RRULE:FREQ=DAILY;COUNT=5",
        "STATUS:NEEDS-ACTION",
        "X-JTX-SOMETHING:keep",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:jtx-1",
        "DTSTAMP:20261128T100000Z",
        "RECURRENCE-ID;VALUE=DATE:20261128",
        "SUMMARY:Water plants",
        "DTSTART;VALUE=DATE:20261128",
        "DUE;VALUE=DATE:20261129",
        "STATUS:COMPLETED",
        "COMPLETED:20261128T180000Z",
        "PERCENT-COMPLETE:100",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

#[test]
fn overrides_give_the_current_occurrence() {
    let t = parse_task(&jtx()).unwrap();
    assert_eq!(t.status, TaskStatus::NeedsAction);
    assert_eq!(t.dtstart.unwrap().date, date(2026, 11, 29));
    assert_eq!(t.due.unwrap().date, date(2026, 11, 30));
    assert_eq!(t.rrule.as_deref(), Some("FREQ=DAILY;COUNT=5"));
    assert_eq!(t.categories, vec!["Home"]);
}

#[test]
fn completing_with_overrides_adds_one() {
    let raw = jtx();
    let out = complete(&raw, now()).unwrap();
    // the master and the first override untouched: everything before is the same
    let master_and_first = raw.trim_end_matches("END:VCALENDAR\r\n");
    assert!(out.starts_with(master_and_first));
    let added = &out[master_and_first.len()..];
    assert!(added.starts_with("BEGIN:VTODO\r\nUID:jtx-1\r\n"));
    assert!(added.contains("RECURRENCE-ID;VALUE=DATE:20261129\r\n"));
    assert!(added.contains("DTSTART;VALUE=DATE:20261129\r\n"));
    assert!(added.contains("DUE;VALUE=DATE:20261130\r\n"));
    assert!(added.contains("SUMMARY:Water plants\r\n"));
    assert!(added.contains("CATEGORIES:Home\r\n"));
    assert!(added.contains("STATUS:COMPLETED\r\n"));
    assert!(added.contains("COMPLETED:20261201T103000Z\r\n"));
    assert!(added.contains("PERCENT-COMPLETE:100\r\n"));
    assert!(added.ends_with("END:VTODO\r\nEND:VCALENDAR\r\n"));
    assert_eq!(count(&out, "RRULE:FREQ=DAILY;COUNT=5"), 1);

    let t = parse_task(&out).unwrap();
    assert_eq!(t.dtstart.unwrap().date, date(2026, 11, 30));
    assert_eq!(t.status, TaskStatus::NeedsAction);

    // complete all the rest: the task is done
    let mut raw = out;
    for _ in 0..3 {
        raw = complete(&raw, now()).unwrap();
    }
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(t.dtstart.unwrap().date, date(2026, 12, 2));
    assert_eq!(count(&raw, "BEGIN:VTODO"), 6);
    assert_eq!(complete(&raw, now()).unwrap(), raw);

    // reopen: the latest done occurrence is open again
    let open = reopen(&raw, now()).unwrap();
    let t = parse_task(&open).unwrap();
    assert_eq!(t.status, TaskStatus::NeedsAction);
    assert_eq!(t.dtstart.unwrap().date, date(2026, 12, 2));
    assert_eq!(count(&open, "BEGIN:VTODO"), 6);
}

#[test]
fn reopen_with_overrides_opens_the_one_before_the_current() {
    let raw = complete(&jtx(), now()).unwrap();
    let open = reopen(&raw, now()).unwrap();
    let t = parse_task(&open).unwrap();
    assert_eq!(t.dtstart.unwrap().date, date(2026, 11, 29));
    // the master is left alone
    assert_eq!(count(&open, "DTSTAMP:20261120T100000Z"), 1);
}

#[test]
fn an_open_override_is_the_current_occurrence() {
    let raw = jtx().replace(
        "END:VCALENDAR\r\n",
        &crlf(&[
            "BEGIN:VTODO",
            "UID:jtx-1",
            "RECURRENCE-ID;VALUE=DATE:20261129",
            "SUMMARY:Water plants (balcony)",
            "STATUS:IN-PROCESS",
            "PERCENT-COMPLETE:50",
            "SEQUENCE:1",
            "END:VTODO",
            "END:VCALENDAR",
        ]),
    );
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.summary, "Water plants (balcony)");
    assert_eq!(t.status, TaskStatus::InProcess);
    assert_eq!(t.percent, 50);
    // its dates come from the master, moved
    assert_eq!(t.due.unwrap().date, date(2026, 11, 30));

    // a percent goes to the override
    let out = apply_edit(
        &raw,
        &TaskEdit {
            percent: Some(70),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(parse_task(&out).unwrap().percent, 70);
    assert!(out.contains("SEQUENCE:2\r\n"));

    let out = complete(&raw, now()).unwrap();
    assert_eq!(count(&out, "BEGIN:VTODO"), 3);
    let t = parse_task(&out).unwrap();
    assert_eq!(t.dtstart.unwrap().date, date(2026, 11, 30));
}

/// A weekly task with two occurrences done (the overrides style): DTSTART 09:00, DUE 17:00 on Mondays.
fn weekly_with_done_overrides() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:+//IDN bitfire.at//jtx Board//EN",
        "BEGIN:VTODO",
        "UID:wk",
        "DTSTAMP:20260101T000000Z",
        "SUMMARY:Report",
        "DTSTART:20260105T090000Z",
        "DUE:20260105T170000Z",
        "RRULE:FREQ=WEEKLY",
        "EXDATE:20260209T090000Z,20260216T090000Z",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:wk",
        "RECURRENCE-ID:20260105T090000Z",
        "DTSTART:20260105T090000Z",
        "DUE:20260105T170000Z",
        "STATUS:COMPLETED",
        "COMPLETED:20260105T160000Z",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:wk",
        "RECURRENCE-ID:20260112T090000Z",
        "STATUS:COMPLETED",
        "COMPLETED:20260112T160000Z",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

fn at_utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> TaskTime {
    TaskTime {
        date: date(y, m, d),
        time: Some(time(h, min)),
        zone: TaskZone::Utc,
    }
}

/// The weekly series on Mondays (`BYDAY=MO`, as jtx Board and Thunderbird write it) with two occurrences done.
fn mondays_with_done_overrides() -> String {
    weekly_with_done_overrides().replace("RRULE:FREQ=WEEKLY\r\n", "RRULE:FREQ=WEEKLY;BYDAY=MO\r\n")
}

/// The object's VTODOs, each as its lines.
fn vtodos(raw: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<String>> = None;
    for l in lines(raw) {
        if l == "BEGIN:VTODO" {
            cur = Some(Vec::new());
        } else if l == "END:VTODO" {
            out.extend(cur.take());
        } else if let Some(c) = cur.as_mut() {
            c.push(l);
        }
    }
    out
}

/// The dates of a task with overrides are its current occurrence's: a form's edit of them is written into that
/// occurrence's override (made for it); the master, its rule and EXDATEs, the other overrides stay.
#[test]
fn a_date_edit_on_a_series_with_overrides_moves_the_current_occurrence_only() {
    let raw = mondays_with_done_overrides();
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.dtstart, Some(at_utc(2026, 1, 19, 9, 0)));
    assert_eq!(t.due, Some(at_utc(2026, 1, 19, 17, 0)));

    // the same values sent back change nothing
    let same = TaskEdit {
        due: Some(t.due.clone()),
        dtstart: Some(t.dtstart.clone()),
        ..TaskEdit::default()
    };
    let out = apply_edit(&raw, &same, now()).unwrap();
    assert_eq!(vtodos(&out)[1..], vtodos(&raw)[1..]);
    assert_eq!(count(&out, "BEGIN:VTODO"), 3);

    // the form: this Monday's occurrence on Tuesday
    let tuesday = TaskEdit {
        dtstart: Some(Some(at_utc(2026, 1, 20, 9, 0))),
        due: Some(Some(at_utc(2026, 1, 20, 17, 0))),
        ..TaskEdit::default()
    };
    let out = apply_edit(&raw, &tuesday, now()).unwrap();
    let before = vtodos(&raw);
    let after = vtodos(&out);
    assert_eq!(after.len(), 4, "{out}");
    assert_eq!(after[..3], before[..], "the master and the overrides stay");
    let over = &after[3];
    assert!(over.contains(&"UID:wk".to_string()), "{out}");
    assert!(over.contains(&"RECURRENCE-ID:20260119T090000Z".to_string()));
    assert!(over.contains(&"DTSTART:20260120T090000Z".to_string()));
    assert!(over.contains(&"DUE:20260120T170000Z".to_string()));
    assert!(over.contains(&"SUMMARY:Report".to_string()));
    assert!(!over.iter().any(|l| l.starts_with("STATUS:COMPLETED")));
    assert!(out.contains("EXDATE:20260209T090000Z,20260216T090000Z\r\n"));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.status, TaskStatus::NeedsAction);
    assert_eq!(t.dtstart, Some(at_utc(2026, 1, 20, 9, 0)));
    assert_eq!(t.due, Some(at_utc(2026, 1, 20, 17, 0)));

    // edited again: the same override, in place
    let again = apply_edit(
        &out,
        &TaskEdit {
            due: Some(Some(at_utc(2026, 1, 20, 18, 0))),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(count(&again, "BEGIN:VTODO"), 4);
    assert_eq!(vtodos(&again)[..3], before[..]);
    assert_eq!(
        parse_task(&again).unwrap().due,
        Some(at_utc(2026, 1, 20, 18, 0))
    );

    // done: the moved occurrence is done, the next Monday is current; the occurrences done stay done
    let done = complete(&out, now()).unwrap();
    assert_eq!(count(&done, "BEGIN:VTODO"), 4);
    let t = parse_task(&done).unwrap();
    assert_eq!(t.status, TaskStatus::NeedsAction);
    assert_eq!(t.dtstart, Some(at_utc(2026, 1, 26, 9, 0)));
    assert_eq!(t.due, Some(at_utc(2026, 1, 26, 17, 0)));
}

/// A task dragged to another day in the calendar: the drag sends DUE alone; the occurrence keeps its start.
#[test]
fn a_dragged_occurrence_of_a_series_with_overrides_gets_its_own_due() {
    let raw = mondays_with_done_overrides();
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(Some(at_utc(2026, 1, 21, 17, 0))),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    let after = vtodos(&out);
    assert_eq!(after[..3], vtodos(&raw)[..], "{out}");
    let over = &after[3];
    assert!(over.contains(&"RECURRENCE-ID:20260119T090000Z".to_string()));
    assert!(over.contains(&"DTSTART:20260119T090000Z".to_string()));
    assert!(over.contains(&"DUE:20260121T170000Z".to_string()));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.dtstart, Some(at_utc(2026, 1, 19, 9, 0)));
    assert_eq!(t.due, Some(at_utc(2026, 1, 21, 17, 0)));
    // the occurrences done stay done: the series is not open on an earlier Monday
    assert_eq!(t.status, TaskStatus::NeedsAction);
}

/// One save that changes the repeat rule and a date of a series with overrides: a series change, written into the
/// master (the series then starts at the occurrence shown), so the task shows the date sent; no override is made.
#[test]
fn a_rule_change_with_a_date_edit_goes_to_the_master() {
    let cases = [
        (
            mondays_with_done_overrides(),
            at_utc(2026, 1, 19, 9, 0),
            at_utc(2026, 1, 21, 17, 0),
        ),
        (
            thunderbird(),
            TaskTime {
                date: date(2026, 4, 6),
                time: Some(time(9, 0)),
                zone: TaskZone::Named("Europe/Berlin".into()),
            },
            TaskTime {
                date: date(2026, 4, 8),
                time: Some(time(10, 0)),
                zone: TaskZone::Named("Europe/Berlin".into()),
            },
        ),
    ];
    for (raw, start, due) in cases {
        let before = count(&raw, "BEGIN:VTODO");
        assert_eq!(parse_task(&raw).unwrap().dtstart, Some(start.clone()));
        for (rule, repeats) in [(None, None), (Some("FREQ=MONTHLY"), Some("FREQ=MONTHLY"))] {
            let out = apply_edit(
                &raw,
                &TaskEdit {
                    rrule: Some(rule.map(String::from)),
                    due: Some(Some(due.clone())),
                    ..TaskEdit::default()
                },
                now(),
            )
            .unwrap();
            assert_eq!(
                count(&out, "BEGIN:VTODO"),
                before,
                "no override made: {out}"
            );
            let t = parse_task(&out).unwrap();
            assert_eq!(t.due, Some(due.clone()), "{rule:?}: {out}");
            assert_eq!(t.dtstart, Some(start.clone()), "{rule:?}: {out}");
            assert_eq!(t.status, TaskStatus::NeedsAction);
            assert_eq!(t.rrule.as_deref(), repeats);
            let master = &vtodos(&out)[0];
            assert!(master.contains(&time_line_for_test("DUE", &due)), "{out}");
        }
    }
}

fn time_line_for_test(name: &str, t: &TaskTime) -> String {
    match (&t.time, &t.zone) {
        (Some(h), TaskZone::Named(z)) => format!(
            "{name};TZID={z}:{}T{}",
            t.date.format("%Y%m%d"),
            h.format("%H%M%S")
        ),
        (Some(h), TaskZone::Utc) => {
            format!("{name}:{}T{}Z", t.date.format("%Y%m%d"), h.format("%H%M%S"))
        }
        _ => unreachable!(),
    }
}

/// jtx Board: a date-only weekly series on Mondays; a time given to the current occurrence is written there, as a
/// DATE-TIME (the series keeps its DATE values).
#[test]
fn a_time_given_to_a_date_only_occurrence_is_kept() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:+//IDN bitfire.at//jtx Board//EN",
        "BEGIN:VTODO",
        "UID:jtx-mo",
        "DTSTAMP:20260101T000000Z",
        "SUMMARY:Bins out",
        "DTSTART;VALUE=DATE:20260105",
        "DUE;VALUE=DATE:20260105",
        "RRULE:FREQ=WEEKLY;BYDAY=MO",
        "EXDATE;VALUE=DATE:20260126",
        "X-JTX-SOMETHING:keep",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:jtx-mo",
        "RECURRENCE-ID;VALUE=DATE:20260105",
        "DTSTART;VALUE=DATE:20260105",
        "DUE;VALUE=DATE:20260105",
        "STATUS:COMPLETED",
        "COMPLETED:20260105T180000Z",
        "PERCENT-COMPLETE:100",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.due.as_ref().unwrap().date, date(2026, 1, 12));
    let berlin = TaskTime {
        date: date(2026, 1, 13),
        time: Some(time(14, 0)),
        zone: TaskZone::Named("Europe/Berlin".into()),
    };
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(Some(berlin.clone())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    let after = vtodos(&out);
    assert_eq!(after[..2], vtodos(&raw)[..], "{out}");
    let over = &after[2];
    assert!(over.contains(&"RECURRENCE-ID;VALUE=DATE:20260112".to_string()));
    assert!(over.contains(&"DTSTART;VALUE=DATE:20260112".to_string()));
    assert!(over.contains(&"DUE;TZID=Europe/Berlin:20260113T140000".to_string()));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.due, Some(berlin));
    assert_eq!(t.dtstart.unwrap().date, date(2026, 1, 12));
    assert!(out.contains("EXDATE;VALUE=DATE:20260126\r\n"));

    // done, the next Monday is current; the EXDATE still skips 01-26
    let done = complete(&out, now()).unwrap();
    let t = parse_task(&done).unwrap();
    assert_eq!(t.due.unwrap().date, date(2026, 1, 19));
    let done = complete(&done, now()).unwrap();
    assert_eq!(
        parse_task(&done).unwrap().due.unwrap().date,
        date(2026, 2, 2)
    );
}

/// Thunderbird: overrides named in UTC, the rule in Europe/Berlin on Mondays. The current occurrence moved gets an
/// override named as the master names its start.
#[test]
fn a_thunderbird_occurrence_moved_keeps_the_series() {
    let raw = thunderbird();
    let tuesday = TaskTime {
        date: date(2026, 4, 7),
        time: Some(time(10, 0)),
        zone: TaskZone::Named("Europe/Berlin".into()),
    };
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(Some(tuesday.clone())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    let after = vtodos(&out);
    assert_eq!(after[..3], vtodos(&raw)[..], "{out}");
    assert!(after[3].contains(&"RECURRENCE-ID;TZID=Europe/Berlin:20260406T090000".to_string()));
    assert!(after[3].contains(&"DUE;TZID=Europe/Berlin:20260407T100000".to_string()));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.due, Some(tuesday));
    assert_eq!(t.dtstart.unwrap().date, date(2026, 4, 6));
    // done: the next Monday
    let done = complete(&out, now()).unwrap();
    assert_eq!(
        parse_task(&done).unwrap().dtstart.unwrap().date,
        date(2026, 4, 13)
    );
}

/// An open override without dates of its own (read with the master's, moved) is edited in place and gets both.
#[test]
fn an_open_override_edited_gets_its_dates() {
    let raw = jtx().replace(
        "END:VCALENDAR\r\n",
        &crlf(&[
            "BEGIN:VTODO",
            "UID:jtx-1",
            "RECURRENCE-ID;VALUE=DATE:20261129",
            "STATUS:IN-PROCESS",
            "END:VTODO",
            "END:VCALENDAR",
        ]),
    );
    let day = |d: u32| TaskTime {
        date: date(2026, 12, d),
        time: None,
        zone: TaskZone::Floating,
    };
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(Some(day(3))),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(count(&out, "BEGIN:VTODO"), 3);
    let after = vtodos(&out);
    assert_eq!(after[..2], vtodos(&raw)[..2], "{out}");
    assert!(after[2].contains(&"DUE;VALUE=DATE:20261203".to_string()));
    assert!(after[2].contains(&"DTSTART;VALUE=DATE:20261129".to_string()));
    let t = parse_task(&out).unwrap();
    assert_eq!(t.due, Some(day(3)));
    assert_eq!(t.status, TaskStatus::InProcess);
}

/// Removing a date of a series with overrides: DUE from every VTODO; the date the rule repeats cannot go.
#[test]
fn removing_dates_of_a_series_with_overrides() {
    let raw = jtx();
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(None),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(count(&out, "DUE"), 0);
    assert_eq!(parse_task(&out).unwrap().due, None);
    assert!(
        apply_edit(
            &raw,
            &TaskEdit {
                dtstart: Some(None),
                ..TaskEdit::default()
            },
            now(),
        )
        .is_err()
    );
}

/// A repeating task without overrides (moved forward when completed) shows the master's dates: written as sent.
#[test]
fn a_task_moved_forward_gets_its_dates_as_sent() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "BEGIN:VTODO",
        "UID:fw",
        "DTSTART:20260105T090000Z",
        "DUE:20260105T170000Z",
        "RRULE:FREQ=WEEKLY",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    let out = apply_edit(
        &raw,
        &TaskEdit {
            due: Some(Some(at_utc(2026, 1, 7, 18, 0))),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(out.contains("DUE:20260107T180000Z\r\n"), "{out}");
    assert!(out.contains("DTSTART:20260105T090000Z\r\n"));
    assert_eq!(
        parse_task(&out).unwrap().due,
        Some(at_utc(2026, 1, 7, 18, 0))
    );
}

fn thunderbird() -> String {
    crlf(&[
        "BEGIN:VCALENDAR",
        "PRODID:-//Mozilla.org/NONSGML Mozilla Calendar V1.1//EN",
        "VERSION:2.0",
        "BEGIN:VTIMEZONE",
        "TZID:Europe/Berlin",
        "BEGIN:STANDARD",
        "DTSTART:19701025T030000",
        "TZOFFSETFROM:+0200",
        "TZOFFSETTO:+0100",
        "RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU",
        "END:STANDARD",
        "BEGIN:DAYLIGHT",
        "DTSTART:19700329T020000",
        "TZOFFSETFROM:+0100",
        "TZOFFSETTO:+0200",
        "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
        "END:DAYLIGHT",
        "END:VTIMEZONE",
        "BEGIN:VTODO",
        "UID:tb-1",
        "SUMMARY:Standup notes",
        "DTSTART;TZID=Europe/Berlin:20260323T090000",
        "DUE;TZID=Europe/Berlin:20260323T100000",
        "RRULE:FREQ=WEEKLY;BYDAY=MO",
        "BEGIN:VALARM",
        "ACTION:DISPLAY",
        "TRIGGER:-PT5M",
        "END:VALARM",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:tb-1",
        "RECURRENCE-ID:20260323T080000Z",
        "STATUS:COMPLETED",
        "COMPLETED:20260323T100000Z",
        "END:VTODO",
        "BEGIN:VTODO",
        "UID:tb-1",
        "RECURRENCE-ID:20260330T070000Z",
        "STATUS:CANCELLED",
        "END:VTODO",
        "END:VCALENDAR",
    ])
}

#[test]
fn thunderbird_overrides_in_utc_match_a_zoned_rule() {
    let raw = thunderbird();
    let t = parse_task(&raw).unwrap();
    let start = t.dtstart.unwrap();
    assert_eq!(start.date, date(2026, 4, 6));
    assert_eq!(start.time, Some(time(9, 0)));
    assert_eq!(start.zone, TaskZone::Named("Europe/Berlin".into()));
    assert!(t.has_alarm);
    let out = complete(&raw, now()).unwrap();
    assert!(out.contains("RECURRENCE-ID;TZID=Europe/Berlin:20260406T090000\r\n"));
    assert!(out.contains("DUE;TZID=Europe/Berlin:20260406T100000\r\n"));
    assert_eq!(
        parse_task(&out).unwrap().dtstart.unwrap().date,
        date(2026, 4, 13)
    );
}

// ── New tasks, sort values ───────────────────────────────────────────────────

#[test]
fn new_tasks() {
    let edit = TaskEdit {
        summary: Some("Send report".into()),
        priority: Some(1),
        due: Some(Some(TaskTime {
            date: date(2026, 12, 1),
            time: Some(time(17, 0)),
            zone: TaskZone::Named("Europe/Berlin".into()),
        })),
        categories: Some(vec!["Work".into()]),
        parent_uid: Some(Some("p".into())),
        sort_order: Some(5),
        rrule: Some(Some("FREQ=WEEKLY".into())),
        ..TaskEdit::default()
    };
    let raw = new_task("new-1", &edit, now());
    assert!(raw.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Caley//Caley//EN\r\nBEGIN:VTODO\r\nUID:new-1\r\n"));
    assert!(raw.contains("CREATED:20261201T103000Z\r\n"));
    assert!(raw.ends_with("END:VTODO\r\nEND:VCALENDAR\r\n"));
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.uid, "new-1");
    assert_eq!(t.summary, "Send report");
    assert_eq!(t.status, TaskStatus::NeedsAction);
    assert_eq!(t.priority, 1);
    assert_eq!(t.categories, vec!["Work"]);
    assert_eq!(t.parent_uid.as_deref(), Some("p"));
    assert_eq!(t.sort_order, Some(5));
    assert_eq!(t.rrule.as_deref(), Some("FREQ=WEEKLY"));
    assert_eq!(t.created, Some(now()));
    assert_eq!(t.due.unwrap().time, Some(time(17, 0)));

    let done = new_task(
        "new-2\r\nX:evil",
        &TaskEdit {
            summary: Some("Done already".into()),
            status: Some(TaskStatus::Completed),
            ..TaskEdit::default()
        },
        now(),
    );
    let t = parse_task(&done).unwrap();
    assert_eq!(t.uid, "new-2X:evil");
    assert_eq!(t.status, TaskStatus::Completed);
    assert_eq!(count(&done, "X:"), 0);
}

#[test]
fn unknown_zone_is_written_floating() {
    let out = apply_edit(
        &nextcloud(),
        &TaskEdit {
            due: Some(Some(TaskTime {
                date: date(2026, 12, 1),
                time: Some(time(17, 0)),
                zone: TaskZone::Named("Mars/Olympus".into()),
            })),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(out.contains("DUE:20261201T170000\r\n"));
}

#[test]
fn sort_values() {
    assert_eq!(sort_between(None, None), Some(0));
    assert_eq!(sort_between(Some(10), None), Some(10 + 1024));
    assert_eq!(sort_between(None, Some(10)), Some(10 - 1024));
    assert_eq!(sort_between(Some(10), Some(20)), Some(15));
    assert_eq!(sort_between(Some(10), Some(12)), Some(11));
    assert_eq!(sort_between(Some(10), Some(11)), None);
    assert_eq!(sort_between(Some(10), Some(10)), None);
    assert_eq!(sort_between(Some(20), Some(10)), None);
    let v = sort_between(Some(i64::MAX - 10), None).unwrap();
    assert!(v > i64::MAX - 10);
    assert_eq!(sort_between(Some(i64::MAX), None), None);
    assert_eq!(sort_between(None, Some(i64::MIN)), None);
    let v = sort_between(Some(i64::MIN), Some(i64::MAX)).unwrap();
    assert!(v > i64::MIN && v < i64::MAX);
}

// ── Hostile input ────────────────────────────────────────────────────────────

#[test]
fn hostile_input_does_not_panic() {
    let mut relations = vec!["BEGIN:VCALENDAR", "BEGIN:VTODO", "UID:h"];
    let many: Vec<String> = (0..5000)
        .map(|i| format!("RELATED-TO;RELTYPE=CHILD:c{i}"))
        .collect();
    relations.extend(many.iter().map(String::as_str));
    relations.extend(["RELATED-TO:late-parent", "END:VTODO", "END:VCALENDAR"]);
    let raw = crlf(&relations);
    let t = parse_task(&raw).unwrap();
    // only the first 50 are read
    assert_eq!(t.parent_uid, None);
    let out = apply_edit(
        &raw,
        &TaskEdit {
            parent_uid: Some(Some("p".into())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(count(&out, "RELATED-TO;RELTYPE=CHILD"), 5000);

    let cats = format!(
        "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:c\r\nCATEGORIES:{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        (0..10_000)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(parse_task(&cats).unwrap().categories.len(), 100);

    for rule in [
        "FREQ=SECONDLY",
        "FREQ=MINUTELY;COUNT=100000000",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=DAILY;BYSETPOS=400;BYHOUR=1,2,3",
        "FREQ=HOURLY;INTERVAL=1;BYYEARDAY=366;BYMONTH=2",
        "FREQ=DAILY;UNTIL=garbage",
        "FREQ=WEEKLY;BYDAY=ä",
        "FREQ=;;;==",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ=DAILY;COUNT=99999999999999999999",
    ] {
        let raw = crlf(&[
            "BEGIN:VCALENDAR",
            "BEGIN:VTODO",
            "UID:r",
            "DTSTART:20261201T090000Z",
            &format!("RRULE:{rule}"),
            "END:VTODO",
            "BEGIN:VTODO",
            "UID:r",
            "RECURRENCE-ID:20261201T090000Z",
            "STATUS:COMPLETED",
            "END:VTODO",
            "END:VCALENDAR",
        ]);
        let _ = parse_task(&raw);
        let _ = complete(&raw, now());
        let _ = reopen(&raw, now());
        let alone = raw.replace(
            "BEGIN:VTODO\r\nUID:r\r\nRECURRENCE-ID:20261201T090000Z\r\nSTATUS:COMPLETED\r\nEND:VTODO\r\n",
            "",
        );
        let _ = parse_task(&alone);
        let _ = complete(&alone, now());
    }

    for garbage in [
        "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:x\r\n",
        "BEGIN:VTODO\r\nUID:x\r\nEND:VTODO\r\n",
        "END:VTODO\r\nEND:VCALENDAR\r\nBEGIN:",
        "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:x\r\nDUE:2026\r\nDTSTART;TZID=\"\":X\r\nPRIORITY:-1\r\nPERCENT-COMPLETE:900\r\nX-APPLE-SORT-ORDER:1e9\r\nBEGIN:VALARM\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        " \r\n\t\r\n:::\r\n;;;\r\n",
        "\u{0}\u{1}BEGIN\u{FEFF}:VCALENDAR",
    ] {
        let _ = parse_task(garbage);
        let _ = complete(garbage, now());
        let _ = apply_edit(
            garbage,
            &TaskEdit {
                summary: Some("s".into()),
                parent_uid: Some(None),
                ..TaskEdit::default()
            },
            now(),
        );
    }

    // many overrides
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "BEGIN:VTODO".into(),
        "UID:m".into(),
        "DTSTART;VALUE=DATE:20200101".into(),
        "RRULE:FREQ=DAILY".into(),
        "END:VTODO".into(),
    ];
    let start = date(2020, 1, 1);
    for i in 0..1500u64 {
        let d = start.checked_add_days(chrono::Days::new(i)).unwrap();
        lines.extend([
            "BEGIN:VTODO".into(),
            "UID:m".into(),
            format!("RECURRENCE-ID;VALUE=DATE:{}", d.format("%Y%m%d")),
            "STATUS:COMPLETED".into(),
            "END:VTODO".into(),
        ]);
    }
    lines.push("END:VCALENDAR".into());
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let raw = crlf(&refs);
    let t = parse_task(&raw).unwrap();
    // only the first 1,000 overrides count
    assert_eq!(t.dtstart.unwrap().date, date(2022, 9, 27));
    let _ = complete(&raw, now()).unwrap();
}

#[test]
fn deep_nesting_and_unclosed_components() {
    let mut raw = String::from("BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:n\r\nSUMMARY:outer\r\n");
    for _ in 0..10_000 {
        raw.push_str("BEGIN:X\r\n");
    }
    raw.push_str("SUMMARY:inner\r\n");
    for _ in 0..10_000 {
        raw.push_str("END:X\r\n");
    }
    raw.push_str("END:VTODO\r\nEND:VCALENDAR\r\n");
    let t = parse_task(&raw).unwrap();
    assert_eq!(t.summary, "outer");
    let out = apply_edit(
        &raw,
        &TaskEdit {
            summary: Some("changed".into()),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(out.contains("SUMMARY:inner\r\n"));
    assert_eq!(parse_task(&out).unwrap().summary, "changed");
}

// ── URL: the link to a task's mail ───────────────────────────────────────────

#[test]
fn reads_and_writes_the_url_in_place() {
    let raw = tasks_org();
    assert_eq!(parse_task(&raw).unwrap().url, None);
    let long = format!(
        "https://caley.example/de/mail/?mid={}%40mail.example.org",
        "a".repeat(80)
    );
    let edit = TaskEdit {
        url: Some(Some(long.clone())),
        ..TaskEdit::default()
    };
    let out = apply_edit(&raw, &edit, now()).unwrap();
    let (gone, added) = changed(&raw, &out);
    // only the URL is new (and the stamps, SEQUENCE); folded at 75 octets
    assert!(
        added
            .iter()
            .any(|l| l.starts_with("URL:https://caley.example/de/mail/"))
    );
    assert!(added.iter().any(|l| l.contains("\r\n ")), "{added:?}");
    assert!(gone.iter().all(|l| l.starts_with("DTSTAMP")
        || l.starts_with("LAST-MODIFIED")
        || l.starts_with("SEQUENCE")));
    assert_eq!(
        parse_task(&out).unwrap().url.as_deref(),
        Some(long.as_str())
    );

    // another URL replaces it; removing it removes the line
    let other = apply_edit(
        &out,
        &TaskEdit {
            url: Some(Some("https://example.org/x".into())),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(other.matches("URL:").count(), 1);
    assert_eq!(
        parse_task(&other).unwrap().url.as_deref(),
        Some("https://example.org/x")
    );
    let removed = apply_edit(
        &other,
        &TaskEdit {
            url: Some(None),
            ..TaskEdit::default()
        },
        now(),
    )
    .unwrap();
    assert!(!removed.contains("URL:"));
    assert_eq!(parse_task(&removed).unwrap().url, None);
}

#[test]
fn a_new_task_carries_its_url() {
    let raw = new_task(
        "u1",
        &TaskEdit {
            summary: Some("Answer Bob".into()),
            url: Some(Some("https://caley.example/mail/?mid=x%40y \r\n".into())),
            ..TaskEdit::default()
        },
        now(),
    );
    assert!(raw.contains("URL:https://caley.example/mail/?mid=x%40y\r\n"));
    assert_eq!(
        parse_task(&raw).unwrap().url.as_deref(),
        Some("https://caley.example/mail/?mid=x%40y")
    );
}

#[test]
fn a_url_escaped_as_text_is_read_as_written() {
    let raw = crlf(&[
        "BEGIN:VCALENDAR",
        "BEGIN:VTODO",
        "UID:u",
        "SUMMARY:x",
        "URL:https://example.org/a\\,b",
        "END:VTODO",
        "END:VCALENDAR",
    ]);
    assert_eq!(
        parse_task(&raw).unwrap().url.as_deref(),
        Some("https://example.org/a,b")
    );
}

#[test]
fn mail_mid_reads_caley_mail_links_only() {
    assert_eq!(
        mail_mid("https://caley.example/mail/?mid=abc%40example.org").as_deref(),
        Some("abc@example.org")
    );
    // a language prefix, another origin, a port, other parameters
    assert_eq!(
        mail_mid("http://localhost:3000/de/mail/?x=1&mid=a%2Bb%40c.d").as_deref(),
        Some("a+b@c.d")
    );
    // angle brackets are not part of it
    assert_eq!(
        mail_mid("https://c.example/mail/?mid=%3Cabc%40d%3E").as_deref(),
        Some("abc@d")
    );
    for other in [
        "https://c.example/mail/?uid=3",
        "https://c.example/mail/?mid=",
        "https://c.example/mail/view/?mid=abc",
        "https://c.example/tasks/?mid=abc",
        "https://c.example/mailbox/?mid=abc",
        "mailto:x@y?mid=abc",
        "ftp://c.example/mail/?mid=abc",
        "not a url",
    ] {
        assert_eq!(mail_mid(other), None, "{other}");
    }
}
