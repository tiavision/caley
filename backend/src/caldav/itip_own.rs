//! The organizer's side of iTIP, on the text alone: the user's own event as its guests get it (METHOD:REQUEST), its
//! end (CANCEL), and a guest's answer (REPLY). `calendar/inviting.rs` sends and stores.
//!
//! The user's copy leaves everything to Caley (`SCHEDULE-AGENT=CLIENT`), so that a calendar server never mails the
//! guests by itself: whether they are told is asked at every change.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};

use super::*;

/// What of an event its guests get: nothing of the user's own (reminders, attachments, other programs' notes).
const TOLD: [&str; 16] = [
    "UID",
    "SEQUENCE",
    "RECURRENCE-ID",
    "DTSTART",
    "DTEND",
    "DURATION",
    "RRULE",
    "RDATE",
    "EXDATE",
    "SUMMARY",
    "DESCRIPTION",
    "LOCATION",
    "STATUS",
    "TRANSP",
    "CLASS",
    "URL",
];
/// What says when an event is.
const TIMES: [&str; 5] = ["DTSTART", "DTEND", "DURATION", "RRULE", "RDATE"];

/// When an event and its changed occurrences are, by occurrence (empty: the event itself).
pub type Times = BTreeMap<String, String>;

pub fn times(ical: &str) -> Times {
    Object::read(ical)
        .events
        .iter()
        .map(|e| (occurrence(e).unwrap_or_default(), times_of(e)))
        .collect()
}

fn times_of(event: &[String]) -> String {
    let mut lines: Vec<String> = own_lines(event)
        .into_iter()
        .map(|i| &event[i])
        .filter_map(|l| {
            let of = TIMES
                .into_iter()
                .find(|p| name(l).eq_ignore_ascii_case(p))?;
            Some(format!(
                "{of} {} {}",
                param(l, "TZID").unwrap_or(""),
                value(l, of)?
            ))
        })
        .collect();
    lines.sort();
    lines.join("\n")
}

/// Whether an event of an object is at another time than `told`: a changed occurrence nobody was told of, when it is
/// not where the series has it.
fn is_retimed(event: &[String], told: &Times) -> bool {
    let key = occurrence(event).unwrap_or_default();
    match told.get(&key) {
        Some(t) => *t != times_of(event),
        None => {
            let at = |of: &str| prop(event, of).and_then(|l| value(l, of));
            !key.is_empty() && at("DTSTART") != at("RECURRENCE-ID")
        }
    }
}

pub fn retimed(ical: &str, told: &Times) -> bool {
    Object::read(ical)
        .events
        .iter()
        .any(|e| is_retimed(e, told))
}

/// What guests are told of an event, but for who they are: the same text for the same news.
pub fn news(ical: &str) -> String {
    let nobody = Person {
        name: String::new(),
        email: "-".into(),
    };
    let mut lines: Vec<String> = Object::read(ical)
        .events
        .iter()
        .flat_map(|e| told_lines(e, &nobody, 0))
        .filter(|l| !name(l).eq_ignore_ascii_case("DTSTAMP"))
        .collect();
    lines.sort();
    lines.join("\n")
}

/// The zone an event is written in, where it is one Caley knows.
pub fn zone(ical: &str) -> Option<chrono_tz::Tz> {
    match master_start_form(ical)? {
        StartForm::Zoned(tzid) => tzid.parse().ok(),
        _ => None,
    }
}

/// The highest SEQUENCE in an object.
pub fn sequence(ical: &str) -> u32 {
    let object = Object::read(ical);
    object
        .events
        .iter()
        .map(|e| sequence_of(e))
        .max()
        .unwrap_or(0)
}

fn sequence_of(event: &[String]) -> u32 {
    prop(event, "SEQUENCE")
        .and_then(|l| value(l, "SEQUENCE"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// The user's copy with them as its organizer, left to Caley. The guests of what is at another time than `told` have
/// to answer anew. `None` when the copy is so already.
pub fn organized(ical: &str, organizer: &Person, told: Option<&Times>) -> Option<String> {
    let before = Object::read(ical);
    let mut object = before.clone();
    for event in &mut object.events {
        remove(event, INVITED);
        remove(event, "ORGANIZER");
        event.insert(1, calendar_user("ORGANIZER", organizer, None));
        if !told.is_some_and(|t| is_retimed(event, t)) {
            continue;
        }
        for i in own_lines(event) {
            if name(&event[i]).eq_ignore_ascii_case("ATTENDEE")
                && answer_on(&event[i]) != PartStat::NeedsAction
                && address(&event[i]).is_some_and(|a| !same_address(&a, &organizer.email))
            {
                event[i] = with_answer(&event[i], &PartStat::NeedsAction);
            }
        }
    }
    let after = without_server_scheduling(&object.write());
    (lines_of(&before.write()) != lines_of(&after)).then_some(after)
}

/// An object's lines in no order: servers sort them.
fn lines_of(ical: &str) -> Vec<String> {
    let mut lines = unfold(&normalise_breaks(ical));
    lines.sort();
    lines
}

/// An edit of the user's copy, `after`, still left to Caley when `before` was (the event form writes new guests, and
/// occurrences of their own, without saying so, and a server would mail them).
pub fn still_ours(before: &str, after: String) -> String {
    match organizer(before) {
        Some(o) if !is_scheduled_by_server(before) => {
            let mut object = Object::read(&after);
            for event in &mut object.events {
                if prop(event, "ORGANIZER").is_none() {
                    event.insert(1, calendar_user("ORGANIZER", &o, None));
                }
            }
            without_server_scheduling(&object.write())
        }
        _ => after,
    }
}

/// The event as its guests get it.
pub fn request(ical: &str, organizer: &Person) -> String {
    let object = Object::read(ical);
    let events = object
        .events
        .iter()
        .map(|event| {
            let mut lines = told_lines(event, organizer, sequence_of(event));
            for i in own_lines(event) {
                if !name(&event[i]).eq_ignore_ascii_case("ATTENDEE") {
                    continue;
                }
                let Some(guest) = person(&event[i]) else {
                    continue;
                };
                let answer = answer_on(&event[i]);
                let line = calendar_user("ATTENDEE", &guest, Some(&answer));
                lines.push(if answer == PartStat::NeedsAction {
                    line.replacen("ATTENDEE", "ATTENDEE;RSVP=TRUE", 1)
                } else {
                    line
                });
            }
            lines
        })
        .collect();
    message("REQUEST", &object, events)
}

/// The end of the event for `guests`: of all of it, or of the occurrence that was to start at `only` (as
/// `StartForm::property` takes it).
pub fn cancellation(
    ical: &str,
    organizer: &Person,
    guests: &[Person],
    only: Option<&str>,
) -> String {
    let object = Object::read(ical);
    let next = sequence(ical).saturating_add(1);
    let Some(main) = object.master().or_else(|| object.events.first()) else {
        return String::new();
    };
    let mut lines = told_lines(main, organizer, next);
    if let (Some(at), Some(form)) = (only, master_start_form(ical)) {
        lines.retain(|l| {
            !["DTEND", "DURATION", "RRULE", "RDATE", "EXDATE", "DTSTART"]
                .iter()
                .any(|p| name(l).eq_ignore_ascii_case(p))
        });
        lines.push(form.property("DTSTART", at));
        lines.push(form.property("RECURRENCE-ID", at));
    }
    lines.retain(|l| !name(l).eq_ignore_ascii_case("STATUS"));
    lines.push("STATUS:CANCELLED".into());
    lines.extend(guests.iter().map(|g| calendar_user("ATTENDEE", g, None)));
    message("CANCEL", &object, vec![lines])
}

fn told_lines(event: &[String], organizer: &Person, sequence: u32) -> Vec<String> {
    let mut lines: Vec<String> = own_lines(event)
        .into_iter()
        .map(|i| &event[i])
        .filter(|l| TOLD[2..].iter().any(|p| name(l).eq_ignore_ascii_case(p)))
        .cloned()
        .collect();
    lines.extend(prop(event, "UID").map(str::to_owned));
    lines.push(format!("SEQUENCE:{sequence}"));
    lines.push(format!("DTSTAMP:{}", Utc::now().format("%Y%m%dT%H%M%SZ")));
    lines.push(calendar_user("ORGANIZER", organizer, None));
    lines
}

/// A VCALENDAR with this METHOD, and a VTIMEZONE for every zone its events name (Outlook reads no zone without one).
fn message(method: &str, from: &Object, events: Vec<Vec<String>>) -> String {
    let have = timezones(&from.before);
    let mut zones: Vec<&str> = events
        .iter()
        .flatten()
        .filter_map(|l| param(l, "TZID"))
        .collect();
    zones.sort_unstable();
    zones.dedup();
    let mut lines: Vec<String> = vec![
        "BEGIN:VCALENDAR".into(),
        "VERSION:2.0".into(),
        "PRODID:-//Caley//Caley//EN".into(),
        format!("METHOD:{method}"),
    ];
    let year = events
        .iter()
        .flatten()
        .filter_map(|l| value(l, "DTSTART"))
        .filter_map(|v| v.get(..4)?.parse().ok())
        .min()
        .unwrap_or(2000);
    for tzid in zones {
        if let Some((_, zone)) = have.iter().find(|(id, _)| id == tzid) {
            lines.extend(zone.iter().cloned());
        } else if let Ok(tz) = tzid.parse::<chrono_tz::Tz>() {
            lines.extend(vtimezone(tz, year));
        }
    }
    for event in events {
        lines.push("BEGIN:VEVENT".into());
        lines.extend(event);
        lines.push("END:VEVENT".into());
    }
    lines.push("END:VCALENDAR".into());
    lines.iter().map(|l| fold_lines(l)).collect()
}

/// A change of a zone's clock: the wall clock before it, and the offsets (seconds) before and after.
#[derive(Clone, Copy, PartialEq)]
struct Shift {
    at: NaiveDateTime,
    from: i32,
    to: i32,
}

impl Shift {
    /// Its month, weekday, which of these in the month (-1: the last) and time: what repeats every year.
    fn rule(&self) -> (u32, chrono::Weekday, i32, chrono::NaiveTime, i32, i32) {
        let day = self.at.date();
        let last = (day + Duration::days(7)).month() != day.month();
        let nth = if last {
            -1
        } else {
            i32::try_from(day.day0() / 7).unwrap_or(0) + 1
        };
        (
            day.month(),
            day.weekday(),
            nth,
            self.at.time(),
            self.from,
            self.to,
        )
    }
}

fn shifts(tz: chrono_tz::Tz, year: i32) -> Vec<Shift> {
    let offset = |at: DateTime<Utc>| {
        tz.offset_from_utc_datetime(&at.naive_utc())
            .fix()
            .local_minus_utc()
    };
    let Some(mut day) = NaiveDate::from_ymd_opt(year, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc())
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    while day.year() == year {
        let next = day + Duration::days(1);
        let (from, to) = (offset(day), offset(next));
        if from != to {
            let (mut before, mut after) = (day, next);
            while after - before > Duration::minutes(1) {
                let middle = before + (after - before) / 2;
                if offset(middle) == from {
                    before = middle;
                } else {
                    after = middle;
                }
            }
            // (to the minute: every change of today's zones is on one)
            let minute = (after.timestamp() + 30).div_euclid(60) * 60;
            if let Some(at) = DateTime::from_timestamp(minute, 0) {
                found.push(Shift {
                    at: at.naive_utc() + Duration::seconds(i64::from(from)),
                    from,
                    to,
                });
            }
        }
        day = next;
    }
    found
}

/// The VTIMEZONE of an IANA zone for events from `year` on: its yearly rules, else its changes one by one for ten
/// years.
fn vtimezone(tz: chrono_tz::Tz, year: i32) -> Vec<String> {
    let year = year.clamp(1971, 2200);
    let utc_offset = |s: i32| {
        let (sign, s) = (if s < 0 { '-' } else { '+' }, s.abs());
        format!("{sign}{:02}{:02}", s / 3600, s % 3600 / 60)
    };
    // from the year before, so that the first days of `year` are covered
    let first = shifts(tz, year - 1);
    let rules = |s: &[Shift]| s.iter().map(Shift::rule).collect::<Vec<_>>();
    let yearly = first.len() == 2 && (0..3).all(|n| rules(&shifts(tz, year + n)) == rules(&first));
    let changes = if yearly {
        first
    } else {
        (year - 1..year + 10).flat_map(|y| shifts(tz, y)).collect()
    };
    let mut lines = vec!["BEGIN:VTIMEZONE".to_owned(), format!("TZID:{}", tz.name())];
    let mut part = |kind: &str, at: String, from: i32, to: i32, rule: Option<String>| {
        lines.push(format!("BEGIN:{kind}"));
        lines.push(format!("DTSTART:{at}"));
        lines.extend(rule);
        lines.push(format!("TZOFFSETFROM:{}", utc_offset(from)));
        lines.push(format!("TZOFFSETTO:{}", utc_offset(to)));
        lines.push(format!("END:{kind}"));
    };
    if !yearly {
        let start = NaiveDate::from_ymd_opt(year - 1, 1, 1)
            .unwrap_or_default()
            .and_time(chrono::NaiveTime::MIN);
        let offset = tz.offset_from_utc_datetime(&start).fix().local_minus_utc();
        part("STANDARD", "19700101T000000".into(), offset, offset, None);
    }
    for s in changes {
        let (month, weekday, nth, ..) = s.rule();
        let day = weekday.to_string().to_uppercase();
        let rule =
            yearly.then(|| format!("RRULE:FREQ=YEARLY;BYMONTH={month};BYDAY={nth}{}", &day[..2]));
        part(
            if s.to > s.from {
                "DAYLIGHT"
            } else {
                "STANDARD"
            },
            s.at.format("%Y%m%dT%H%M%S").to_string(),
            s.from,
            s.to,
            rule,
        );
    }
    lines.push("END:VTIMEZONE".into());
    lines
}

/// A guest's answer that came by mail (METHOD:REPLY).
pub struct Reply {
    pub uid: String,
    pub guest: Person,
    pub answer: PartStat,
    pub version: Version,
    /// the occurrence it is about; empty for the event
    pub occurrence: String,
}

/// Reads a guest's answer: a file with METHOD:REPLY about one event, naming one guest.
pub fn read_reply(ics: &str) -> Option<Reply> {
    if method_of(ics)? != "REPLY" {
        return None;
    }
    let split = split_vcalendar_into_events(ics);
    if split.too_many {
        return None;
    }
    let mut objects = split.events();
    let (uid, ical) = objects.next()?;
    if objects.next().is_some() {
        return None;
    }
    let object = Object::read(&ical);
    let main = object.master().or_else(|| object.events.first())?;
    prop(main, "UID")?;
    let mut guests = own_lines(main)
        .into_iter()
        .map(|i| &main[i])
        .filter(|l| name(l).eq_ignore_ascii_case("ATTENDEE"));
    let line = guests.next()?;
    if guests.next().is_some() {
        return None;
    }
    let answer = answer_on(line);
    if answer == PartStat::NeedsAction {
        return None;
    }
    let mut version = version(main);
    version.sequence = sequence_of(main);
    Some(Reply {
        uid,
        guest: person(line)?,
        answer,
        version,
        occurrence: occurrence(main).unwrap_or_default(),
    })
}

/// How the user's copy takes a guest's answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// it says so already
    Already,
    Changed(String),
    /// they are no guest of it
    NoGuest,
    /// about one occurrence, which the copy has no version of its own of
    OneDate,
}

pub fn with_reply(stored: &str, reply: &Reply) -> Taken {
    let mut object = Object::read(stored);
    let mut at = None;
    for (e, event) in object.events.iter().enumerate() {
        if occurrence(event).unwrap_or_default() == reply.occurrence {
            at = Some((e, event));
        }
    }
    let guest_line = |event: &[String]| {
        own_lines(event).into_iter().find(|&i| {
            name(&event[i]).eq_ignore_ascii_case("ATTENDEE")
                && address(&event[i]).is_some_and(|a| same_address(&a, &reply.guest.email))
        })
    };
    let Some((e, event)) = at else {
        return if object.events.iter().any(|e| guest_line(e).is_some()) {
            Taken::OneDate
        } else {
            Taken::NoGuest
        };
    };
    let Some(line) = guest_line(event) else {
        return Taken::NoGuest;
    };
    if answer_on(&event[line]) == reply.answer {
        return Taken::Already;
    }
    let changed = with_answer(&event[line], &reply.answer);
    object.events[e][line] = changed;
    Taken::Changed(object.write())
}

#[cfg(test)]
#[path = "itip_own_tests.rs"]
mod tests;
