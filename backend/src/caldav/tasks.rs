//! Tasks (VTODO): reading a calendar object's task and changing it in place. Pure: no database, no
//! HTTP.
//!
//! An edit replaces, adds or removes only the property lines it changes, in the VTODO it changes;
//! every other line (X- properties, VALARMs, ATTACHs, other components, VTIMEZONEs) stays byte for
//! byte. Lines are unfolded to be read and only the lines written are folded again (75 octets).
//!
//! Repeating tasks: completing one moves it forward (DUE and DTSTART to the next occurrence, a COUNT
//! lowered by one, the last occurrence completes it), unless the object already has override VTODOs
//! (RECURRENCE-ID: jtx Board, Thunderbird), which keep that style: completing adds a completed
//! override for the current occurrence, the first one without a completed or cancelled override.
//! There a DUE/DTSTART edit changes the current occurrence alone, in its override (made for it when
//! it has none); the master and its rule stay.
//!
//! Calendar data comes from anyone, so reading is bounded as the events' is (`parsing.rs`): its rule
//! limits and `catch_unwind` around the rrule crate, at most `MAX_RELATED` RELATED-TO lines and
//! `MAX_CATEGORIES` categories read, at most `MAX_OVERRIDES` overrides considered; an unparseable value
//! is absent.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};

use anyhow::{Context as _, bail};
use chrono::{DateTime, Datelike as _, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Utc};
use chrono::{Days, TimeZone as _};

use super::generation::{escape_ical_text, fold_lines, split_property};
use super::parsing::{
    MAX_ALARMS, ResolvedTz, TzResolver, occurrences_between, trigger_alarm, unescape_ical_text,
    usable_rule,
};

/// At most this many RELATED-TO lines of a VTODO are read.
const MAX_RELATED: usize = 50;
/// At most this many categories of a VTODO are read (all CATEGORIES lines together).
const MAX_CATEGORIES: usize = 100;
/// At most this many override VTODOs (RECURRENCE-ID) of the task are considered.
const MAX_OVERRIDES: usize = 1000;
/// At most this many EXDATE values are passed to the rule's expansion.
const MAX_EXDATES: usize = 5000;
/// The step between sort values given at a list's edge.
const SORT_GAP: i64 = 1024;
/// How far ahead of its first occurrence a rule is expanded (bounded besides by the walk limits).
const EXPAND_YEARS: u64 = 400;
/// The events' MAX_OCCURRENCES: one expansion yields at most this many.
const OCCURRENCE_CAP: usize = 1000;

const PRODID: &str = "-//Caley//Caley//EN";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    NeedsAction,
    InProcess,
    Completed,
    Cancelled,
}

impl TaskStatus {
    /// The API's name: `needs-action`, `in-process`, `completed`, `cancelled`.
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::NeedsAction => "needs-action",
            TaskStatus::InProcess => "in-process",
            TaskStatus::Completed => "completed",
            TaskStatus::Cancelled => "cancelled",
        }
    }

    /// From the API's name (`as_str`), or the iCalendar value (`NEEDS-ACTION`, …), any case.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_uppercase().as_str() {
            "NEEDS-ACTION" => TaskStatus::NeedsAction,
            "IN-PROCESS" => TaskStatus::InProcess,
            "COMPLETED" => TaskStatus::Completed,
            "CANCELLED" => TaskStatus::Cancelled,
            _ => return None,
        })
    }

    fn ical(self) -> &'static str {
        match self {
            TaskStatus::NeedsAction => "NEEDS-ACTION",
            TaskStatus::InProcess => "IN-PROCESS",
            TaskStatus::Completed => "COMPLETED",
            TaskStatus::Cancelled => "CANCELLED",
        }
    }

    /// Completed or cancelled.
    pub fn is_done(self) -> bool {
        matches!(self, TaskStatus::Completed | TaskStatus::Cancelled)
    }
}

/// A DUE / DTSTART value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTime {
    pub date: NaiveDate,
    /// None = a DATE value.
    pub time: Option<NaiveTime>,
    /// Floating for DATE values.
    pub zone: TaskZone,
}

/// A TaskTime's zone. A TZID known only by the object's VTIMEZONE (no IANA or Windows name) is read
/// as the instant it names, in UTC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskZone {
    Utc,
    /// An IANA name (Windows names are mapped as the events' are). Written as `TZID=<name>`; a name
    /// that is no IANA zone is written as floating time.
    Named(String),
    Floating,
}

impl TaskTime {
    /// The naive date and time (midnight for a DATE value).
    fn naive(&self) -> NaiveDateTime {
        self.date.and_time(self.time.unwrap_or(NaiveTime::MIN))
    }

    /// The instant in UTC (Floating/date values read in `viewer_tz`).
    pub fn to_utc(&self, viewer_tz: chrono_tz::Tz) -> DateTime<Utc> {
        let naive = self.naive();
        if self.time.is_none() {
            return in_zone(viewer_tz, naive);
        }
        match &self.zone {
            TaskZone::Utc => naive.and_utc(),
            TaskZone::Named(name) => in_zone(named_zone(name).unwrap_or(viewer_tz), naive),
            TaskZone::Floating => in_zone(viewer_tz, naive),
        }
    }

    /// The calendar date in the viewer's zone (a DATE value is its date).
    pub fn local_date(&self, viewer_tz: chrono_tz::Tz) -> NaiveDate {
        match (&self.zone, self.time) {
            (_, None) | (TaskZone::Floating, _) => self.date,
            _ => self
                .to_utc(viewer_tz)
                .with_timezone(&viewer_tz)
                .date_naive(),
        }
    }
}

/// `naive` in `tz` (the earlier of an ambiguous time; a time in a gap an hour later).
fn in_zone(tz: chrono_tz::Tz, naive: NaiveDateTime) -> DateTime<Utc> {
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            naive
                .checked_add_signed(TimeDelta::hours(1))
                .and_then(|n| tz.from_local_datetime(&n).earliest())
        })
        .map_or_else(|| naive.and_utc(), |d| d.with_timezone(&Utc))
}

/// An IANA zone by its name, or by a Windows name.
fn named_zone(name: &str) -> Option<chrono_tz::Tz> {
    name.parse::<chrono_tz::Tz>()
        .ok()
        .or_else(|| super::windows_tz::windows_to_iana(name).and_then(|iana| iana.parse().ok()))
}

/// The task's current state, overrides applied.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskInfo {
    pub uid: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub status: TaskStatus,
    /// 0 (none) to 9 as written.
    pub priority: u8,
    pub percent: u8,
    /// Of the current occurrence.
    pub dtstart: Option<TaskTime>,
    /// Of the current occurrence.
    pub due: Option<TaskTime>,
    pub completed: Option<DateTime<Utc>>,
    pub parent_uid: Option<String>,
    pub sort_order: Option<i64>,
    pub categories: Vec<String>,
    /// None when not recurring (also for a rule Caley does not expand: SECONDLY, MINUTELY, not ASCII).
    pub rrule: Option<String>,
    pub has_alarm: bool,
    pub hide_subtasks: bool,
    pub created: Option<DateTime<Utc>>,
    pub last_modified: Option<DateTime<Utc>>,
    /// The master's URL (a link to where the task came from, e.g. its mail in Caley).
    pub url: Option<String>,
}

/// None = unchanged; Some(None) = remove.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskEdit {
    pub summary: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    /// 0 removes it; 1–4 is written 1, 5 is 5, 6–9 is 9.
    pub priority: Option<u8>,
    /// 0 removes it; at most 100.
    pub percent: Option<u8>,
    pub due: Option<Option<TaskTime>>,
    pub dtstart: Option<Option<TaskTime>>,
    pub parent_uid: Option<Option<String>>,
    pub sort_order: Option<i64>,
    /// Empty removes them.
    pub categories: Option<Vec<String>>,
    /// The rule (with or without `RRULE:`); a rule Caley does not expand is an error.
    pub rrule: Option<Option<String>>,
    pub hide_subtasks: Option<bool>,
    pub status: Option<TaskStatus>,
    /// The master's URL (a URI: control characters and spaces dropped; empty removes it).
    pub url: Option<Option<String>>,
}

// ── Lines ────────────────────────────────────────────────────────────────────

/// A logical line: its bytes as they are in the object (folds and line end included) and its
/// unfolded text.
struct Line {
    raw: String,
    text: String,
}

impl Line {
    fn new(text: String) -> Self {
        Line {
            raw: fold_lines(&text),
            text,
        }
    }
}

struct Doc {
    lines: Vec<Line>,
}

impl Doc {
    fn parse(raw: &str) -> Self {
        let mut lines: Vec<Line> = Vec::new();
        for phys in raw.split_inclusive('\n') {
            let content = phys.strip_suffix('\n').unwrap_or(phys);
            let content = content.strip_suffix('\r').unwrap_or(content);
            if let Some(cont) = content.strip_prefix([' ', '\t'])
                && let Some(last) = lines.last_mut()
            {
                last.raw.push_str(phys);
                last.text.push_str(cont);
                continue;
            }
            lines.push(Line {
                raw: phys.to_string(),
                text: content.to_string(),
            });
        }
        Doc { lines }
    }

    fn render(&self) -> String {
        self.lines.iter().map(|l| l.raw.as_str()).collect()
    }

    /// Insert `new` before line `at`.
    fn insert(&mut self, at: usize, new: Vec<String>) {
        if new.is_empty() {
            return;
        }
        if let Some(prev) = at.checked_sub(1).and_then(|i| self.lines.get_mut(i))
            && !prev.raw.ends_with('\n')
        {
            prev.raw.push_str("\r\n");
        }
        let tail = self.lines.split_off(at.min(self.lines.len()));
        self.lines.extend(new.into_iter().map(Line::new));
        self.lines.extend(tail);
    }
}

/// `BEGIN:`/`END:` lines: (is it a BEGIN, the component's name upper case).
fn begin_end(text: &str) -> Option<(bool, String)> {
    if text
        .get(..6)
        .is_some_and(|h| h.eq_ignore_ascii_case("BEGIN:"))
    {
        return Some((true, text[6..].trim().to_ascii_uppercase()));
    }
    if text
        .get(..4)
        .is_some_and(|h| h.eq_ignore_ascii_case("END:"))
    {
        return Some((false, text[4..].trim().to_ascii_uppercase()));
    }
    None
}

/// A property line taken apart.
struct Prop<'a> {
    /// Upper case.
    name: String,
    /// Names upper case, values without quotes.
    params: Vec<(String, String)>,
    /// The name and parameters as written (the line up to its value's `:`).
    head: &'a str,
    value: &'a str,
}

impl<'a> Prop<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let (parts, value) = split_property(text)?;
        let head = &text[..text.len() - value.len()];
        let name = parts.first()?.trim().to_ascii_uppercase();
        let params = parts[1..]
            .iter()
            .filter_map(|p| {
                let (k, v) = p.split_once('=')?;
                Some((
                    k.trim().to_ascii_uppercase(),
                    v.trim().trim_matches('"').to_string(),
                ))
            })
            .collect();
        Some(Prop {
            name,
            params,
            head,
            value: &value[1..],
        })
    }

    fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A VTODO directly in the VCALENDAR: its line range and its own property lines.
struct Comp {
    /// Its place among the object's VTODOs (stable across the edits here: VTODOs are only added after
    /// the task's last one).
    ord: usize,
    begin: usize,
    end: usize,
    props: Vec<usize>,
    has_alarm: bool,
}

fn scan(doc: &Doc) -> Vec<Comp> {
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut cur: Option<Comp> = None;
    let mut ord = 0;
    for (i, line) in doc.lines.iter().enumerate() {
        if let Some((is_begin, name)) = begin_end(&line.text) {
            if is_begin {
                if stack.len() == 1 && stack[0] == "VCALENDAR" && name == "VTODO" {
                    cur = Some(Comp {
                        ord,
                        begin: i,
                        end: i,
                        props: Vec::new(),
                        has_alarm: false,
                    });
                    ord += 1;
                } else if name == "VALARM"
                    && let Some(c) = cur.as_mut()
                {
                    c.has_alarm = true;
                }
                stack.push(name);
            } else if let Some(pos) = stack.iter().rposition(|n| *n == name) {
                if pos == 1
                    && stack.len() == 2
                    && name == "VTODO"
                    && let Some(mut c) = cur.take()
                {
                    c.end = i;
                    out.push(c);
                }
                stack.truncate(pos);
                if stack.len() < 2 {
                    // a VTODO left unclosed: not one to read or edit
                    cur = None;
                }
            }
            continue;
        }
        if stack.len() == 2
            && let Some(c) = cur.as_mut()
        {
            c.props.push(i);
        }
    }
    out
}

/// Replace the own property lines of the VTODO beginning at `begin` that `pred` matches with `new`
/// (unfolded lines), at the first one's place, else before its first sub-component (VALARM) or its END.
fn replace(doc: &mut Doc, begin: usize, pred: impl Fn(&Prop) -> bool, new: Vec<String>) {
    let Some(comp) = scan(doc).into_iter().find(|c| c.begin == begin) else {
        return;
    };
    let end = comp.end;
    let matches: Vec<usize> = comp
        .props
        .iter()
        .copied()
        .filter(|&i| Prop::parse(&doc.lines[i].text).is_some_and(|p| pred(&p)))
        .collect();
    let first_sub = (begin + 1..end)
        .find(|&i| begin_end(&doc.lines[i].text).is_some_and(|(is_begin, _)| is_begin));
    if matches.len() == new.len()
        && matches
            .iter()
            .zip(&new)
            .all(|(&i, text)| doc.lines[i].text == *text)
    {
        return;
    }
    let at = matches.first().copied().or(first_sub).unwrap_or(end);
    if !matches.is_empty() {
        let mut k = 0;
        let mut index = 0;
        doc.lines.retain(|_| {
            let keep = matches.get(k) != Some(&index);
            if !keep {
                k += 1;
            }
            index += 1;
            keep
        });
    }
    doc.insert(at, new);
}

fn set(doc: &mut Doc, begin: usize, name: &str, line: Option<String>) {
    replace(doc, begin, |p| p.name == name, line.into_iter().collect());
}

// ── Values ───────────────────────────────────────────────────────────────────

/// A DATE or DATE-TIME value as written.
#[derive(Clone, Debug)]
struct RawTime {
    naive: NaiveDateTime,
    is_date: bool,
    utc: bool,
    tzid: Option<String>,
}

impl RawTime {
    fn parse(p: &Prop) -> Option<Self> {
        let v = p.value.trim();
        let tzid = p.param("TZID").map(str::to_string);
        if v.len() == 8 {
            let date = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
            return Some(RawTime {
                naive: date.and_time(NaiveTime::MIN),
                is_date: true,
                utc: false,
                tzid: None,
            });
        }
        let (v, utc) = match v.strip_suffix(['Z', 'z']) {
            Some(v) => (v, true),
            None => (v, false),
        };
        let naive = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
        Some(RawTime {
            naive,
            is_date: false,
            utc,
            tzid: if utc { None } else { tzid },
        })
    }

    /// This value's shape (DATE, UTC or local) with another date and time.
    fn format(&self, naive: NaiveDateTime) -> String {
        if self.is_date {
            naive.format("%Y%m%d").to_string()
        } else if self.utc {
            naive.format("%Y%m%dT%H%M%SZ").to_string()
        } else {
            naive.format("%Y%m%dT%H%M%S").to_string()
        }
    }

    fn with(&self, naive: NaiveDateTime) -> Self {
        RawTime {
            naive,
            ..self.clone()
        }
    }
}

/// The TZIDs of one object: IANA and Windows names directly, others by its VTIMEZONEs (read once,
/// when one is needed).
struct Zones<'a> {
    raw: &'a str,
    resolver: OnceCell<TzResolver>,
}

impl<'a> Zones<'a> {
    fn new(raw: &'a str) -> Self {
        Zones {
            raw,
            resolver: OnceCell::new(),
        }
    }

    fn resolve(&self, t: &RawTime) -> ResolvedTz {
        if t.is_date {
            return ResolvedTz::Floating;
        }
        if t.utc {
            return ResolvedTz::Utc;
        }
        let Some(tzid) = t.tzid.as_deref() else {
            return ResolvedTz::Floating;
        };
        if let Some(tz) = named_zone(tzid) {
            return ResolvedTz::Named(tz);
        }
        self.resolver
            .get_or_init(|| {
                let timezones = match ical::IcalParser::new(self.raw.as_bytes()).next() {
                    Some(Ok(calendar)) => calendar.timezones,
                    _ => Vec::new(),
                };
                TzResolver::new(timezones)
            })
            .resolve(Some(tzid), t.naive, false)
    }

    fn task_time(&self, t: &RawTime) -> TaskTime {
        if t.is_date {
            return TaskTime {
                date: t.naive.date(),
                time: None,
                zone: TaskZone::Floating,
            };
        }
        let (naive, zone) = match self.resolve(t) {
            ResolvedTz::Named(tz) => (t.naive, TaskZone::Named(tz.name().to_string())),
            ResolvedTz::Utc => (t.naive, TaskZone::Utc),
            ResolvedTz::Floating => (t.naive, TaskZone::Floating),
            ResolvedTz::Fixed { offset, .. } => (
                t.naive
                    .checked_sub_signed(TimeDelta::seconds(i64::from(offset.local_minus_utc())))
                    .unwrap_or(t.naive),
                TaskZone::Utc,
            ),
        };
        TaskTime {
            date: naive.date(),
            time: Some(naive.time()),
            zone,
        }
    }

    /// The instant in seconds (floating time read as UTC), for matching RECURRENCE-IDs.
    fn timestamp(&self, t: &RawTime) -> i64 {
        match self.resolve(t) {
            ResolvedTz::Named(tz) => tz
                .from_local_datetime(&t.naive)
                .earliest()
                .map_or_else(|| t.naive.and_utc().timestamp(), |d| d.timestamp()),
            ResolvedTz::Fixed { offset, .. } => {
                t.naive.and_utc().timestamp() - i64::from(offset.local_minus_utc())
            }
            ResolvedTz::Utc | ResolvedTz::Floating => t.naive.and_utc().timestamp(),
        }
    }
}

fn parse_utc(p: &Prop) -> Option<DateTime<Utc>> {
    let v = p.value.trim();
    let v = v.strip_suffix(['Z', 'z']).unwrap_or(v);
    NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S")
        .ok()
        .map(|n| n.and_utc())
}

fn utc_value(t: DateTime<Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

/// TEXT values separated by unescaped commas, unescaped.
fn split_text_list(v: &str) -> impl Iterator<Item = String> + '_ {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (i, c) in v.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            ',' => {
                parts.push(&v[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&v[start..]);
    parts.into_iter().map(unescape_ical_text)
}

fn is_parent_relation(p: &Prop) -> bool {
    p.name == "RELATED-TO"
        && p.param("RELTYPE")
            .is_none_or(|r| r.eq_ignore_ascii_case("PARENT"))
}

/// A string for a TEXT value: control characters dropped (newlines kept when `multiline`, else
/// spaces), escaped.
fn text_value(s: &str, multiline: bool) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = s
        .chars()
        .filter_map(|c| match c {
            '\n' if multiline => Some('\n'),
            '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    escape_ical_text(&cleaned)
}

/// A UID or other identifier: no control characters, trimmed.
fn plain_value(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// A URI value as read or written: no control characters or whitespace (a URI has none; a TEXT-style `\,` or `\;`
/// some apps write is read as the character).
fn url_value(s: &str) -> String {
    s.replace("\\,", ",")
        .replace("\\;", ";")
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect()
}

fn time_line(name: &str, t: &TaskTime) -> String {
    let Some(time) = t.time else {
        return format!("{name};VALUE=DATE:{}", t.date.format("%Y%m%d"));
    };
    let naive = t.date.and_time(time).format("%Y%m%dT%H%M%S");
    match &t.zone {
        TaskZone::Utc => format!("{name}:{naive}Z"),
        TaskZone::Named(zone) => match named_zone(zone) {
            Some(tz) => format!("{name};TZID={}:{naive}", tz.name()),
            None => format!("{name}:{naive}"),
        },
        TaskZone::Floating => format!("{name}:{naive}"),
    }
}

/// A rule as the edit gives it, checked: ASCII, one line, with a FREQ Caley expands.
pub(crate) fn rule_value(rule: &str) -> anyhow::Result<String> {
    let rule = rule.trim();
    let rule = match rule.get(..6) {
        Some(head) if head.eq_ignore_ascii_case("RRULE:") => &rule[6..],
        _ => rule,
    }
    .trim();
    if rule.is_empty()
        || !rule.is_ascii()
        || rule.chars().any(|c| c.is_ascii_control())
        || !rule.to_ascii_uppercase().contains("FREQ=")
        || !usable_rule(rule)
    {
        bail!("invalid recurrence rule");
    }
    Ok(rule.to_string())
}

// ── Reading ──────────────────────────────────────────────────────────────────

/// One VTODO read.
struct Todo {
    comp: Comp,
    uid: String,
    recurrence_id: Option<RawTime>,
    summary: Option<String>,
    description: Option<String>,
    location: Option<String>,
    status: Option<TaskStatus>,
    priority: Option<u8>,
    percent: Option<u8>,
    dtstart: Option<RawTime>,
    due: Option<RawTime>,
    completed: Option<DateTime<Utc>>,
    created: Option<DateTime<Utc>>,
    last_modified: Option<DateTime<Utc>>,
    parent: Option<String>,
    sort_order: Option<i64>,
    categories: Option<Vec<String>>,
    rrule: Option<String>,
    exdates: Vec<RawTime>,
    hide_subtasks: bool,
    url: Option<String>,
}

impl Todo {
    fn read(doc: &Doc, comp: Comp) -> Self {
        let mut t = Todo {
            comp,
            uid: String::new(),
            recurrence_id: None,
            summary: None,
            description: None,
            location: None,
            status: None,
            priority: None,
            percent: None,
            dtstart: None,
            due: None,
            completed: None,
            created: None,
            last_modified: None,
            parent: None,
            sort_order: None,
            categories: None,
            rrule: None,
            exdates: Vec::new(),
            hide_subtasks: false,
            url: None,
        };
        let mut related = 0;
        let mut category_count = 0;
        for &i in &t.comp.props {
            let Some(p) = Prop::parse(&doc.lines[i].text) else {
                continue;
            };
            let v = p.value;
            match p.name.as_str() {
                "UID" if t.uid.is_empty() => t.uid = v.trim().to_string(),
                "RECURRENCE-ID" if t.recurrence_id.is_none() => {
                    t.recurrence_id = RawTime::parse(&p)
                }
                "SUMMARY" if t.summary.is_none() => t.summary = Some(unescape_ical_text(v)),
                "DESCRIPTION" if t.description.is_none() => {
                    t.description = Some(unescape_ical_text(v))
                }
                "LOCATION" if t.location.is_none() => t.location = Some(unescape_ical_text(v)),
                "STATUS" if t.status.is_none() => t.status = TaskStatus::parse(v),
                "PRIORITY" if t.priority.is_none() => {
                    t.priority = v.trim().parse().ok().filter(|n| *n <= 9)
                }
                "PERCENT-COMPLETE" if t.percent.is_none() => {
                    t.percent = v.trim().parse().ok().filter(|n| *n <= 100)
                }
                "DTSTART" if t.dtstart.is_none() => t.dtstart = RawTime::parse(&p),
                "DUE" if t.due.is_none() => t.due = RawTime::parse(&p),
                "COMPLETED" if t.completed.is_none() => t.completed = parse_utc(&p),
                "CREATED" if t.created.is_none() => t.created = parse_utc(&p),
                "LAST-MODIFIED" if t.last_modified.is_none() => t.last_modified = parse_utc(&p),
                "RELATED-TO" if related < MAX_RELATED => {
                    related += 1;
                    if t.parent.is_none() && is_parent_relation(&p) {
                        let uid = v.trim();
                        if !uid.is_empty() {
                            t.parent = Some(uid.to_string());
                        }
                    }
                }
                "X-APPLE-SORT-ORDER" if t.sort_order.is_none() => {
                    t.sort_order = v.trim().parse().ok()
                }
                "X-OC-HIDESUBTASKS" => t.hide_subtasks = v.trim() == "1",
                "CATEGORIES" => {
                    let list = t.categories.get_or_insert_with(Vec::new);
                    for c in split_text_list(v) {
                        if category_count >= MAX_CATEGORIES {
                            break;
                        }
                        category_count += 1;
                        let c = c.trim();
                        if !c.is_empty() && !list.iter().any(|x| x == c) {
                            list.push(c.to_string());
                        }
                    }
                }
                "RRULE" if t.rrule.is_none() => t.rrule = Some(v.trim().to_string()),
                "URL" if t.url.is_none() => {
                    let url = url_value(v);
                    t.url = (!url.is_empty()).then_some(url);
                }
                "EXDATE" if t.exdates.len() < MAX_EXDATES => {
                    for value in v.split(',').take(MAX_EXDATES - t.exdates.len()) {
                        let one = Prop {
                            name: String::new(),
                            params: p.params.clone(),
                            head: "",
                            value,
                        };
                        if let Some(x) = RawTime::parse(&one) {
                            t.exdates.push(x);
                        }
                    }
                }
                _ => {}
            }
        }
        t
    }

    fn status(&self) -> TaskStatus {
        self.status
            .unwrap_or(if self.completed.is_some() || self.percent == Some(100) {
                TaskStatus::Completed
            } else {
                TaskStatus::NeedsAction
            })
    }

    /// The value the rule repeats: DTSTART, else DUE (tasks.org and others repeat by DUE alone).
    fn anchor(&self) -> Option<&RawTime> {
        self.dtstart.as_ref().or(self.due.as_ref())
    }
}

/// The task's VTODOs: the master and its overrides (the same UID, with RECURRENCE-ID).
struct Series {
    master: Todo,
    overrides: Vec<Todo>,
}

/// The first VTODO's UID; its master is the VTODO of that UID without RECURRENCE-ID (else the first
/// VTODO, read as a task of its own).
fn series(doc: &Doc) -> Option<Series> {
    let mut todos: Vec<Todo> = scan(doc).into_iter().map(|c| Todo::read(doc, c)).collect();
    let uid = todos.first()?.uid.clone();
    if uid.is_empty() {
        return None;
    }
    todos.retain(|t| t.uid == uid);
    let master = match todos.iter().position(|t| t.recurrence_id.is_none()) {
        Some(i) => todos.remove(i),
        None => {
            let first = todos.remove(0);
            return Some(Series {
                master: first,
                overrides: Vec::new(),
            });
        }
    };
    todos.truncate(MAX_OVERRIDES);
    Some(Series {
        master,
        overrides: todos,
    })
}

/// How the task repeats.
enum Plan {
    /// Not recurring (or a rule Caley does not expand).
    Plain,
    /// Completing moves DTSTART/DUE forward; `next` is the occurrence after the current one.
    Forward { next: Option<NaiveDateTime> },
    /// Overrides record the occurrences done.
    Overrides(Current),
}

enum Current {
    /// The first occurrence without a done override, and its override if it has one (an index into
    /// `Series::overrides`).
    Open {
        at: NaiveDateTime,
        over: Option<usize>,
    },
    /// Every occurrence is done; the latest done override.
    AllDone { last: usize },
}

/// The occurrences (wall clock, in the anchor's own zone) of the master's rule from its anchor on (after
/// `after`, when given), at most the events' MAX_OCCURRENCES, and whether there may be more past them;
/// `None` for a rule Caley does not expand or the crate refuses.
fn occurrences(
    master: &Todo,
    zones: &Zones,
    after: Option<NaiveDateTime>,
) -> Option<(Vec<NaiveDateTime>, bool)> {
    let rule = master.rrule.as_deref().filter(|r| usable_rule(r))?;
    let anchor = master.anchor()?;
    let resolved = zones.resolve(anchor);
    let fmt = |n: NaiveDateTime| n.format("%Y%m%dT%H%M%S").to_string();
    let dtstart = if anchor.is_date {
        format!("DTSTART;VALUE=DATE:{}\n", anchor.naive.format("%Y%m%d"))
    } else if let ResolvedTz::Named(tz) = &resolved {
        format!("DTSTART;TZID={}:{}\n", tz.name(), fmt(anchor.naive))
    } else {
        // UTC, floating and a VTIMEZONE-only zone: the wall clock, labelled UTC (as the events do)
        format!("DTSTART:{}Z\n", fmt(anchor.naive))
    };
    let mut exdates = String::new();
    for x in &master.exdates {
        let line = if anchor.is_date {
            format!("EXDATE;VALUE=DATE:{}\n", x.naive.format("%Y%m%d"))
        } else if x.is_date {
            continue;
        } else if x.utc && anchor.utc {
            format!("EXDATE:{}Z\n", fmt(x.naive))
        } else if let ResolvedTz::Named(tz) = &resolved {
            match zones.resolve(x) {
                ResolvedTz::Utc => format!("EXDATE:{}Z\n", fmt(x.naive)),
                _ => format!("EXDATE;TZID={}:{}\n", tz.name(), fmt(x.naive)),
            }
        } else {
            format!("EXDATE:{}Z\n", fmt(x.naive))
        };
        exdates.push_str(&line);
    }
    let start = after.unwrap_or(anchor.naive);
    let from = start.checked_sub_days(Days::new(2))?;
    let limit = NaiveDate::from_ymd_opt(9000, 1, 1)?.and_time(NaiveTime::MIN);
    let to = start
        .checked_add_days(Days::new(EXPAND_YEARS * 366))
        .map_or(limit, |t| t.min(limit));
    let utc = |n: NaiveDateTime| rrule::Tz::UTC.from_utc_datetime(&n);
    let run = |text: &str| occurrences_between(text, utc(from), utc(to), |_| true);
    let base = format!("{dtstart}RRULE:{rule}\n");
    let found = if exdates.is_empty() {
        run(&base)
    } else {
        run(&format!("{base}{exdates}")).or_else(|| run(&base))
    }?;
    let more = found.len() >= OCCURRENCE_CAP;
    let mut out: Vec<NaiveDateTime> = found
        .into_iter()
        .map(|d| d.naive_local())
        .filter(|n| *n >= anchor.naive && after.is_none_or(|a| *n > a))
        .collect();
    out.sort();
    out.dedup();
    Some((out, more))
}

fn plan(s: &Series, zones: &Zones) -> Plan {
    let Some((mut occ, mut more)) = occurrences(&s.master, zones, None) else {
        return Plan::Plain;
    };
    let Some(anchor) = s.master.anchor() else {
        return Plan::Plain;
    };
    if s.overrides.is_empty() {
        let next = occ.into_iter().find(|n| *n > anchor.naive);
        return Plan::Forward { next };
    }
    if occ.is_empty() {
        return Plan::Plain;
    }
    // an occurrence's key: its date for a DATE rule, else its instant
    let key = |t: &RawTime| -> i64 {
        if anchor.is_date {
            i64::from(t.naive.date().num_days_from_ce())
        } else {
            zones.timestamp(t)
        }
    };
    let mut by_key: HashMap<i64, usize> = HashMap::new();
    for (i, o) in s.overrides.iter().enumerate() {
        if let Some(rid) = &o.recurrence_id {
            by_key.entry(key(rid)).or_insert(i);
        }
    }
    let mut last_done: Option<(i64, usize)> = None;
    // at most MAX_OVERRIDES occurrences are done, so a few windows of occurrences find an open one
    for _ in 0..3 {
        let last = occ.last().copied();
        for at in std::mem::take(&mut occ) {
            let k = key(&anchor.with(at));
            match by_key.get(&k) {
                Some(&i) if s.overrides[i].status().is_done() => {
                    if last_done.is_none_or(|(lk, _)| k >= lk) {
                        last_done = Some((k, i));
                    }
                }
                over => {
                    return Plan::Overrides(Current::Open {
                        at,
                        over: over.copied(),
                    });
                }
            }
        }
        match (more, last) {
            (true, Some(last)) => match occurrences(&s.master, zones, Some(last)) {
                Some((next, next_more)) => (occ, more) = (next, next_more),
                None => break,
            },
            _ => break,
        }
    }
    match last_done {
        Some((_, last)) => Plan::Overrides(Current::AllDone { last }),
        None => Plan::Plain,
    }
}

/// The task's state: the master's, or for a task with overrides, the current occurrence's.
fn info(s: &Series, zones: &Zones, plan: &Plan) -> TaskInfo {
    let m = &s.master;
    let recurring = !matches!(plan, Plan::Plain);
    let mut info = TaskInfo {
        uid: m.uid.clone(),
        summary: m.summary.clone().unwrap_or_default(),
        description: m.description.clone().unwrap_or_default(),
        location: m.location.clone().unwrap_or_default(),
        status: m.status(),
        priority: m.priority.unwrap_or(0),
        percent: m.percent.unwrap_or(0),
        dtstart: m.dtstart.as_ref().map(|t| zones.task_time(t)),
        due: m.due.as_ref().map(|t| zones.task_time(t)),
        completed: m.completed,
        parent_uid: m.parent.clone(),
        sort_order: m.sort_order,
        categories: m.categories.clone().unwrap_or_default(),
        rrule: if recurring { m.rrule.clone() } else { None },
        has_alarm: m.comp.has_alarm,
        hide_subtasks: m.hide_subtasks,
        created: m.created,
        last_modified: m.last_modified,
        url: m.url.clone(),
    };
    let (delta, over) = match plan {
        Plan::Overrides(Current::Open { at, over }) => {
            let delta = m.anchor().map_or(TimeDelta::zero(), |a| *at - a.naive);
            (delta, over.map(|i| &s.overrides[i]))
        }
        Plan::Overrides(Current::AllDone { last }) => {
            let o = &s.overrides[*last];
            let delta = match (m.anchor(), &o.recurrence_id) {
                (Some(a), Some(rid)) => rid.naive - a.naive,
                _ => TimeDelta::zero(),
            };
            (delta, Some(o))
        }
        _ => return info,
    };
    let shift = |t: &RawTime| {
        zones.task_time(&t.with(t.naive.checked_add_signed(delta).unwrap_or(t.naive)))
    };
    info.dtstart = m.dtstart.as_ref().map(shift);
    info.due = m.due.as_ref().map(shift);
    if let Some(o) = over {
        if let Some(v) = &o.summary {
            info.summary = v.clone();
        }
        if let Some(v) = &o.description {
            info.description = v.clone();
        }
        if let Some(v) = &o.location {
            info.location = v.clone();
        }
        if let Some(v) = &o.categories {
            info.categories = v.clone();
        }
        if let Some(v) = o.priority {
            info.priority = v;
        }
        if let Some(t) = &o.dtstart {
            info.dtstart = Some(zones.task_time(t));
        }
        if let Some(t) = &o.due {
            info.due = Some(zones.task_time(t));
        }
        info.status = o.status();
        info.percent = o.percent.unwrap_or(0);
        info.completed = o.completed;
        info.has_alarm = o.comp.has_alarm || info.has_alarm;
    }
    info
}

/// The object's task (the first VTODO's UID; overrides folded in). None when it holds no VTODO or
/// cannot be read.
pub fn parse_task(raw: &str) -> Option<TaskInfo> {
    let doc = Doc::parse(raw);
    let zones = Zones::new(raw);
    let s = series(&doc)?;
    let plan = plan(&s, &zones);
    Some(info(&s, &zones, &plan))
}

/// The alarms (VALARM) of the object's task: the current occurrence's override's when it has any, else the master's;
/// at most `MAX_ALARMS`. `ACTION:NONE` (Apple's mark for "no default alarm") is none.
pub fn task_alarms(raw: &str) -> Vec<super::Alarm> {
    let doc = Doc::parse(raw);
    let zones = Zones::new(raw);
    let Some(s) = series(&doc) else {
        return Vec::new();
    };
    let comp = match plan(&s, &zones) {
        Plan::Overrides(Current::Open { over: Some(i), .. }) if s.overrides[i].comp.has_alarm => {
            &s.overrides[i].comp
        }
        _ => &s.master.comp,
    };
    let mut out = Vec::new();
    // the VALARM being read: its trigger, and whether its action is NONE
    let mut current: Option<(Option<super::Alarm>, bool)> = None;
    for line in &doc.lines[comp.begin + 1..comp.end] {
        if let Some((is_begin, name)) = begin_end(&line.text) {
            if name == "VALARM" {
                if is_begin {
                    current = Some((None, false));
                } else if let Some((Some(alarm), false)) = current.take() {
                    out.push(alarm);
                    if out.len() >= MAX_ALARMS {
                        break;
                    }
                }
            }
            continue;
        }
        let Some((trigger, none)) = current.as_mut() else {
            continue;
        };
        let Some(p) = Prop::parse(&line.text) else {
            continue;
        };
        match p.name.as_str() {
            "TRIGGER" if trigger.is_none() => {
                let is = |param: &str, value: &str| {
                    p.param(param)
                        .is_some_and(|v| v.eq_ignore_ascii_case(value))
                };
                *trigger = trigger_alarm(
                    p.value.trim(),
                    is("VALUE", "DATE-TIME"),
                    is("RELATED", "END"),
                );
            }
            "ACTION" => *none = p.value.trim().eq_ignore_ascii_case("NONE"),
            _ => {}
        }
    }
    out
}

// ── Changing ─────────────────────────────────────────────────────────────────

/// An object being changed, and the VTODOs (by `Comp::ord`) changed so far, stamped at the end.
struct Edit<'a> {
    doc: Doc,
    zones: Zones<'a>,
    touched: BTreeSet<usize>,
}

impl<'a> Edit<'a> {
    fn new(raw: &'a str) -> Self {
        Edit {
            doc: Doc::parse(raw),
            zones: Zones::new(raw),
            touched: BTreeSet::new(),
        }
    }

    fn series(&self) -> anyhow::Result<Series> {
        series(&self.doc).context("the object holds no task")
    }

    /// The first line of the VTODO `ord`, marking it changed.
    fn begin(&mut self, ord: usize) -> usize {
        self.touched.insert(ord);
        scan(&self.doc)
            .into_iter()
            .find(|c| c.ord == ord)
            .map_or(usize::MAX, |c| c.begin)
    }

    fn set(&mut self, ord: usize, name: &str, line: Option<String>) {
        let begin = self.begin(ord);
        if begin != usize::MAX {
            set(&mut self.doc, begin, name, line);
        }
    }

    fn mark_completed(&mut self, ord: usize, now: DateTime<Utc>) {
        self.set(ord, "STATUS", Some("STATUS:COMPLETED".into()));
        self.set(
            ord,
            "COMPLETED",
            Some(format!("COMPLETED:{}", utc_value(now))),
        );
        self.set(ord, "PERCENT-COMPLETE", Some("PERCENT-COMPLETE:100".into()));
    }

    /// Open again: NEEDS-ACTION (IN-PROCESS when a percent 1–99 is kept), without COMPLETED.
    fn mark_open(&mut self, todo: &Todo) {
        let ord = todo.comp.ord;
        let kept = todo.percent.filter(|p| (1..=99).contains(p));
        let status = if kept.is_some() {
            TaskStatus::InProcess
        } else {
            TaskStatus::NeedsAction
        };
        self.set(ord, "STATUS", Some(format!("STATUS:{}", status.ical())));
        self.set(ord, "COMPLETED", None);
        if kept.is_none() {
            self.set(ord, "PERCENT-COMPLETE", None);
        }
    }

    /// Rewrite the value of the VTODO's `name` line moved by `delta`, keeping its parameters.
    fn shift(&mut self, todo: &Todo, name: &str, delta: TimeDelta) {
        let line = todo.comp.props.iter().find_map(|&i| {
            let p = Prop::parse(&self.doc.lines[i].text)?;
            (p.name == name).then_some(())?;
            let t = RawTime::parse(&p)?;
            let moved = t.naive.checked_add_signed(delta)?;
            Some(format!("{}:{}", p.head, t.format(moved)))
        });
        if let Some(line) = line {
            self.set(todo.comp.ord, name, Some(line));
        }
    }

    fn complete(&mut self, now: DateTime<Utc>) -> anyhow::Result<()> {
        let s = self.series()?;
        let plan = plan(&s, &self.zones);
        if info(&s, &self.zones, &plan).status == TaskStatus::Completed {
            return Ok(());
        }
        let m = &s.master;
        match plan {
            Plan::Plain | Plan::Forward { next: None } => self.mark_completed(m.comp.ord, now),
            Plan::Forward { next: Some(next) } => {
                let Some(anchor) = m.anchor() else {
                    return Ok(());
                };
                let delta = next - anchor.naive;
                self.shift(m, "DTSTART", delta);
                self.shift(m, "DUE", delta);
                if let Some(line) = self.lower_count(m) {
                    self.set(m.comp.ord, "RRULE", Some(line));
                }
                self.set(m.comp.ord, "STATUS", Some("STATUS:NEEDS-ACTION".into()));
                self.set(m.comp.ord, "COMPLETED", None);
                self.set(m.comp.ord, "PERCENT-COMPLETE", None);
            }
            Plan::Overrides(Current::Open { over: Some(i), .. }) => {
                self.mark_completed(s.overrides[i].comp.ord, now)
            }
            Plan::Overrides(Current::Open { at, over: None }) => {
                self.add_override(&s, at, now, true);
            }
            Plan::Overrides(Current::AllDone { .. }) => {}
        }
        Ok(())
    }

    /// The master's RRULE line with its COUNT lowered by one (None without a COUNT above 1).
    fn lower_count(&self, m: &Todo) -> Option<String> {
        m.comp.props.iter().find_map(|&i| {
            let p = Prop::parse(&self.doc.lines[i].text)?;
            (p.name == "RRULE").then_some(())?;
            let mut changed = false;
            let parts: Vec<String> = p
                .value
                .split(';')
                .map(|part| match part.split_once('=') {
                    Some((k, v)) if k.trim().eq_ignore_ascii_case("COUNT") => {
                        match v.trim().parse::<u64>() {
                            Ok(n) if n > 1 => {
                                changed = true;
                                format!("{k}={}", n - 1)
                            }
                            _ => part.to_string(),
                        }
                    }
                    _ => part.to_string(),
                })
                .collect();
            changed.then(|| format!("{}:{}", p.head, parts.join(";")))
        })
    }

    /// An override for the occurrence `at`, after the task's last VTODO: the master's RECURRENCE-ID shape (DATE
    /// or DATE-TIME, its TZID), its texts and dates (moved to the occurrence) copied; completed when `completed`,
    /// else with the master's status and percent unless it is done. Its `Comp::ord`.
    fn add_override(
        &mut self,
        s: &Series,
        at: NaiveDateTime,
        now: DateTime<Utc>,
        completed: bool,
    ) -> Option<usize> {
        let m = &s.master;
        let anchor = m.anchor()?;
        let delta = at - anchor.naive;
        let anchor_name = if m.dtstart.is_some() {
            "DTSTART"
        } else {
            "DUE"
        };
        let mut lines = vec!["BEGIN:VTODO".to_string()];
        let mut copied: HashMap<String, usize> = HashMap::new();
        for &i in &m.comp.props {
            let Some(p) = Prop::parse(&self.doc.lines[i].text) else {
                continue;
            };
            match p.name.as_str() {
                "UID" | "SUMMARY" | "DESCRIPTION" | "LOCATION" | "PRIORITY" | "CATEGORIES"
                | "CLASS" | "RELATED-TO" | "X-APPLE-SORT-ORDER" => {
                    let n = copied.entry(p.name.clone()).or_default();
                    if *n < MAX_RELATED {
                        *n += 1;
                        lines.push(self.doc.lines[i].text.clone());
                    }
                }
                "DTSTART" | "DUE" => {
                    let Some(t) = RawTime::parse(&p) else {
                        continue;
                    };
                    let moved = t.naive.checked_add_signed(delta).unwrap_or(t.naive);
                    lines.push(format!("{}:{}", p.head, t.format(moved)));
                    if p.name == anchor_name {
                        let params: Vec<&str> = split_property(&self.doc.lines[i].text)
                            .map(|(parts, _)| parts)
                            .unwrap_or_default()
                            .into_iter()
                            .skip(1)
                            .filter(|part| {
                                part.split_once('=').is_some_and(|(k, _)| {
                                    let k = k.trim();
                                    k.eq_ignore_ascii_case("TZID")
                                        || k.eq_ignore_ascii_case("VALUE")
                                })
                            })
                            .collect();
                        let mut head = String::from("RECURRENCE-ID");
                        for param in params {
                            head.push(';');
                            head.push_str(param);
                        }
                        lines.push(format!("{head}:{}", t.format(at)));
                    }
                }
                _ => {}
            }
        }
        let stamp = utc_value(now);
        lines.push(format!("DTSTAMP:{stamp}"));
        lines.push(format!("LAST-MODIFIED:{stamp}"));
        if completed {
            lines.push("STATUS:COMPLETED".into());
            lines.push(format!("COMPLETED:{stamp}"));
            lines.push("PERCENT-COMPLETE:100".into());
        } else if !m.status().is_done() {
            if let Some(status) = m.status {
                lines.push(format!("STATUS:{}", status.ical()));
            }
            if let Some(p) = m.percent.filter(|p| *p > 0) {
                lines.push(format!("PERCENT-COMPLETE:{p}"));
            }
        }
        lines.push("END:VTODO".into());
        let after = std::iter::once(&s.master)
            .chain(&s.overrides)
            .map(|t| t.comp.end)
            .max()
            .unwrap_or(m.comp.end);
        self.doc.insert(after + 1, lines);
        scan(&self.doc)
            .into_iter()
            .find(|c| c.begin == after + 1)
            .map(|c| c.ord)
    }

    fn reopen(&mut self) -> anyhow::Result<()> {
        let s = self.series()?;
        let plan = plan(&s, &self.zones);
        let target = match &plan {
            Plan::Overrides(current) => {
                let key = |t: &Todo| t.recurrence_id.as_ref().map(|r| self.zones.timestamp(r));
                let before = match current {
                    Current::Open { at, .. } => s
                        .master
                        .anchor()
                        .map(|a| self.zones.timestamp(&a.with(*at))),
                    Current::AllDone { .. } => None,
                };
                s.overrides
                    .iter()
                    .filter(|o| o.status().is_done())
                    .filter(|o| before.is_none_or(|b| key(o).is_some_and(|k| k < b)))
                    .max_by_key(|o| key(o))
            }
            _ => None,
        };
        match target {
            Some(o) => self.mark_open(o),
            None if s.master.status().is_done() => self.mark_open(&s.master),
            None => {}
        }
        Ok(())
    }

    /// The VTODO a status or percent applies to: the current occurrence's override when it has one,
    /// else the master.
    fn status_target(&self, s: &Series) -> usize {
        match plan(s, &self.zones) {
            Plan::Overrides(Current::Open { over: Some(i), .. }) => s.overrides[i].comp.ord,
            Plan::Overrides(Current::AllDone { last }) => s.overrides[last].comp.ord,
            _ => s.master.comp.ord,
        }
    }

    fn set_status(&mut self, status: TaskStatus, now: DateTime<Utc>) -> anyhow::Result<()> {
        let s = self.series()?;
        let current = info(&s, &self.zones, &plan(&s, &self.zones));
        match status {
            TaskStatus::Completed => return self.complete(now),
            TaskStatus::NeedsAction if current.status.is_done() => return self.reopen(),
            _ => {}
        }
        let ord = self.status_target(&s);
        self.set(ord, "STATUS", Some(format!("STATUS:{}", status.ical())));
        self.set(ord, "COMPLETED", None);
        if status == TaskStatus::InProcess && current.percent == 100 {
            self.set(ord, "PERCENT-COMPLETE", None);
        }
        Ok(())
    }

    /// An edit of DUE or DTSTART of a task with overrides (jtx Board, Thunderbird), whose dates shown are its
    /// current occurrence's: written into that occurrence's override (RFC 5545's way), made for it when it has none,
    /// each value as sent (its value type and zone); the master, its rule, its EXDATEs and the other overrides stay
    /// as they are. A value sent as shown changes nothing. Removing a value removes it from every VTODO of the
    /// series; the value the rule repeats (DTSTART, else DUE) cannot be removed.
    fn occurrence_dates(&mut self, e: &TaskEdit, now: DateTime<Utc>) -> anyhow::Result<()> {
        if e.due.is_none() && e.dtstart.is_none() {
            return Ok(());
        }
        let s = self.series()?;
        for (name, sent) in [("DUE", &e.due), ("DTSTART", &e.dtstart)] {
            if !matches!(sent, Some(None)) {
                continue;
            }
            let is_anchor = match name {
                "DTSTART" => s.master.dtstart.is_some(),
                _ => s.master.dtstart.is_none() && s.master.due.is_some(),
            };
            if is_anchor {
                bail!("the date a repeating task repeats by cannot be removed");
            }
            let ords: Vec<usize> = std::iter::once(&s.master)
                .chain(&s.overrides)
                .map(|t| t.comp.ord)
                .collect();
            for ord in ords {
                self.set(ord, name, None);
            }
        }
        let s = self.series()?;
        let plan = plan(&s, &self.zones);
        let shown = info(&s, &self.zones, &plan);
        let changes: Vec<(&str, &TaskTime)> = [
            ("DUE", &e.due, &shown.due),
            ("DTSTART", &e.dtstart, &shown.dtstart),
        ]
        .into_iter()
        .filter_map(|(name, sent, shown)| match sent {
            Some(Some(new)) if shown.as_ref() != Some(new) => Some((name, new)),
            _ => None,
        })
        .collect();
        if changes.is_empty() {
            return Ok(());
        }
        let (ord, existing) = match plan {
            Plan::Overrides(Current::Open { over: Some(i), .. })
            | Plan::Overrides(Current::AllDone { last: i }) => (s.overrides[i].comp.ord, Some(i)),
            Plan::Overrides(Current::Open { at, over: None }) => {
                match self.add_override(&s, at, now, false) {
                    Some(ord) => (ord, None),
                    None => return Ok(()),
                }
            }
            _ => return Ok(()),
        };
        // an override read without one of the dates shows the master's, moved: it gets it written
        if let Some(i) = existing {
            let o = &s.overrides[i];
            for (name, has, value) in [
                ("DUE", o.due.is_some(), &shown.due),
                ("DTSTART", o.dtstart.is_some(), &shown.dtstart),
            ] {
                if let Some(value) = value.as_ref().filter(|_| !has) {
                    self.set(ord, name, Some(time_line(name, value)));
                }
            }
        }
        for (name, new) in changes {
            self.set(ord, name, Some(time_line(name, new)));
        }
        Ok(())
    }

    fn fields(&mut self, e: &TaskEdit, now: DateTime<Utc>) -> anyhow::Result<()> {
        let rule = match &e.rrule {
            Some(Some(r)) => Some(Some(rule_value(r)?)),
            Some(None) => Some(None),
            None => None,
        };
        let s = self.series()?;
        let ord = s.master.comp.ord;
        let text = |name: &str, v: &str, multiline: bool| {
            (!v.trim().is_empty()).then(|| format!("{name}:{}", text_value(v, multiline)))
        };
        if let Some(v) = &e.summary {
            self.set(ord, "SUMMARY", text("SUMMARY", v, false));
        }
        if let Some(v) = &e.description {
            self.set(ord, "DESCRIPTION", text("DESCRIPTION", v, true));
        }
        if let Some(v) = &e.location {
            self.set(ord, "LOCATION", text("LOCATION", v, false));
        }
        if let Some(p) = e.priority {
            let p = match p {
                0 => None,
                1..=4 => Some(1),
                5 => Some(5),
                _ => Some(9),
            };
            self.set(ord, "PRIORITY", p.map(|p| format!("PRIORITY:{p}")));
        }
        let series_plan = plan(&s, &self.zones);
        let rule_changed = rule
            .as_ref()
            .is_some_and(|r| r.as_deref() != s.master.rrule.as_deref().map(str::trim));
        if matches!(series_plan, Plan::Overrides(_)) && rule_changed {
            // a new rule is a change of the series: it starts at the occurrence shown, with the dates sent, in the
            // master (an override for the old rule's occurrence would be no occurrence of the new one)
            let shown = info(&s, &self.zones, &series_plan);
            for (name, sent, shown) in [
                ("DUE", &e.due, shown.due),
                ("DTSTART", &e.dtstart, shown.dtstart),
            ] {
                let value = match sent {
                    Some(v) => v.clone(),
                    None => shown,
                };
                self.set(ord, name, value.map(|t| time_line(name, &t)));
            }
        } else if matches!(series_plan, Plan::Overrides(_)) {
            self.occurrence_dates(e, now)?;
        } else {
            if let Some(t) = &e.due {
                self.set(ord, "DUE", t.as_ref().map(|t| time_line("DUE", t)));
            }
            if let Some(t) = &e.dtstart {
                self.set(ord, "DTSTART", t.as_ref().map(|t| time_line("DTSTART", t)));
            }
        }
        if let Some(parent) = &e.parent_uid {
            let line = parent
                .as_deref()
                .map(plain_value)
                .filter(|p| !p.is_empty())
                .map(|p| format!("RELATED-TO;RELTYPE=PARENT:{p}"));
            let begin = self.begin(ord);
            if begin != usize::MAX {
                replace(
                    &mut self.doc,
                    begin,
                    is_parent_relation,
                    line.into_iter().collect(),
                );
            }
        }
        if let Some(n) = e.sort_order {
            self.set(
                ord,
                "X-APPLE-SORT-ORDER",
                Some(format!("X-APPLE-SORT-ORDER:{n}")),
            );
        }
        if let Some(list) = &e.categories {
            let mut values: Vec<String> = Vec::new();
            for c in list.iter().take(MAX_CATEGORIES) {
                let v = text_value(c.trim(), false);
                if !v.is_empty() && !values.contains(&v) {
                    values.push(v);
                }
            }
            let line = (!values.is_empty()).then(|| format!("CATEGORIES:{}", values.join(",")));
            self.set(ord, "CATEGORIES", line);
        }
        if let Some(rule) = rule {
            self.set(ord, "RRULE", rule.map(|r| format!("RRULE:{r}")));
        }
        if let Some(url) = &e.url {
            let line = url
                .as_deref()
                .map(url_value)
                .filter(|u| !u.is_empty())
                .map(|u| format!("URL:{u}"));
            self.set(ord, "URL", line);
        }
        if let Some(hide) = e.hide_subtasks {
            self.set(
                ord,
                "X-OC-HIDESUBTASKS",
                hide.then(|| "X-OC-HIDESUBTASKS:1".into()),
            );
        }
        if let Some(p) = e.percent {
            let s = self.series()?;
            let target = self.status_target(&s);
            let p = p.min(100);
            self.set(
                target,
                "PERCENT-COMPLETE",
                (p > 0).then(|| format!("PERCENT-COMPLETE:{p}")),
            );
        }
        // an edit that changed nothing else stamps the master
        if self.touched.is_empty() {
            self.touched.insert(ord);
        }
        Ok(())
    }

    /// LAST-MODIFIED and DTSTAMP to now, SEQUENCE one more where there is one, in each VTODO changed.
    fn finish(mut self, now: DateTime<Utc>) -> String {
        let stamp = utc_value(now);
        for ord in std::mem::take(&mut self.touched) {
            let Some(comp) = scan(&self.doc).into_iter().find(|c| c.ord == ord) else {
                continue;
            };
            let sequence = comp.props.iter().find_map(|&i| {
                let p = Prop::parse(&self.doc.lines[i].text)?;
                (p.name == "SEQUENCE").then(|| p.value.trim().parse::<u32>().ok())?
            });
            let begin = comp.begin;
            set(
                &mut self.doc,
                begin,
                "DTSTAMP",
                Some(format!("DTSTAMP:{stamp}")),
            );
            set(
                &mut self.doc,
                begin,
                "LAST-MODIFIED",
                Some(format!("LAST-MODIFIED:{stamp}")),
            );
            if let Some(n) = sequence {
                set(
                    &mut self.doc,
                    begin,
                    "SEQUENCE",
                    Some(format!("SEQUENCE:{}", n.saturating_add(1))),
                );
            }
        }
        self.doc.render()
    }
}

/// Apply an edit in place. status Completed/NeedsAction go through complete()/reopen() semantics
/// (NeedsAction of a task that is not done only sets the status); InProcess and Cancelled set the
/// status (and remove COMPLETED) of the current occurrence's override when it has one, else of the
/// master. A percent goes where a status goes; every other field to the master.
pub fn apply_edit(raw: &str, edit: &TaskEdit, now: DateTime<Utc>) -> anyhow::Result<String> {
    let mut e = Edit::new(raw);
    e.fields(edit, now)?;
    if let Some(status) = edit.status {
        e.set_status(status, now)?;
    }
    Ok(e.finish(now))
}

/// Complete the task's current occurrence (see the module's description); nothing changes for a task
/// already completed.
pub fn complete(raw: &str, now: DateTime<Utc>) -> anyhow::Result<String> {
    let mut e = Edit::new(raw);
    e.complete(now)?;
    Ok(e.finish(now))
}

/// Open the task again: a completed or cancelled task, or, for a task with overrides, the latest
/// occurrence done before the current one. A task moved forward has no history: nothing to reopen.
pub fn reopen(raw: &str, now: DateTime<Utc>) -> anyhow::Result<String> {
    let mut e = Edit::new(raw);
    e.reopen()?;
    Ok(e.finish(now))
}

/// A new object: VCALENDAR (PRODID like the events'), one VTODO with UID, DTSTAMP, CREATED, the edit's
/// fields. A rule Caley does not expand is left out.
pub fn new_task(uid: &str, edit: &TaskEdit, now: DateTime<Utc>) -> String {
    let stamp = utc_value(now);
    let skeleton = [
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        format!("PRODID:{PRODID}"),
        "BEGIN:VTODO".into(),
        format!("UID:{}", plain_value(uid)),
        format!("DTSTAMP:{stamp}"),
        format!("CREATED:{stamp}"),
        format!("LAST-MODIFIED:{stamp}"),
        "STATUS:NEEDS-ACTION".into(),
        "END:VTODO".into(),
        "END:VCALENDAR".into(),
    ]
    .iter()
    .map(|l| fold_lines(l))
    .collect::<String>();
    apply_edit(&skeleton, edit, now)
        .or_else(|_| {
            let without_rule = TaskEdit {
                rrule: None,
                ..edit.clone()
            };
            apply_edit(&skeleton, &without_rule, now)
        })
        .unwrap_or(skeleton)
}

/// The Message-ID (without `<>`) of the mail a task's URL links to: a Caley mail page link, any origin, with or without
/// a language prefix (`https://caley.example/de/mail/?mid=abc%40example.org`): an http(s) URL whose path ends in
/// `/mail/` and has a non-empty `mid` query parameter. None for any other URL.
pub fn mail_mid(url: &str) -> Option<String> {
    let url = url::Url::parse(url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.path().ends_with("/mail/") {
        return None;
    }
    let (_, mid) = url.query_pairs().find(|(k, _)| k == "mid")?;
    let mid = mid.trim();
    let mid = mid.strip_prefix('<').unwrap_or(mid);
    let mid = mid.strip_suffix('>').unwrap_or(mid).trim();
    (!mid.is_empty() && !mid.chars().any(char::is_control)).then(|| mid.to_owned())
}

/// A sort value between two neighbours (None = list edge); None when there is no integer gap.
pub fn sort_between(before: Option<i64>, after: Option<i64>) -> Option<i64> {
    match (before, after) {
        (None, None) => Some(0),
        (Some(b), None) => b.checked_add(SORT_GAP).or_else(|| {
            let half = (i64::MAX - b) / 2;
            (half > 0).then(|| b + half)
        }),
        (None, Some(a)) => a.checked_sub(SORT_GAP).or_else(|| {
            let half = (a - i64::MIN) / 2;
            (half > 0).then(|| a - half)
        }),
        (Some(b), Some(a)) => {
            let gap = i128::from(a) - i128::from(b);
            (gap >= 2).then(|| (i128::from(b) + gap / 2) as i64)
        }
    }
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
