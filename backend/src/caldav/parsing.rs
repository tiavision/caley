use anyhow::bail;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use chrono::{
    Datelike as _, Days, FixedOffset, NaiveDate, NaiveDateTime, TimeDelta, TimeZone as _, Utc,
};
use quick_xml::Reader;
use quick_xml::events::Event as XmlEvent;
use rrule::RRuleSet;

use crate::xml_util::resolve_ref;

use super::types::{Alarm, Attendee, Calendar, Event, PartStat, RecurrenceInfo, SyncResult};

struct DateProperty {
    value: String,
    tzid: Option<String>,
    resolved: ResolvedTz,
}

struct RawIcalEvent {
    uid: String,
    summary: String,
    description: String,
    location: String,
    dtstart: NaiveDateTime,
    dtstart_is_date: bool,
    /// DTSTART's TZID as written (an occurrence of a VTIMEZONE-only zone is resolved again on its date).
    dtstart_tzid: Option<String>,
    dtstart_tz: ResolvedTz,
    duration: TimeDelta,
    rrule: Option<String>,
    rdates: Vec<DateProperty>,
    exdates: Vec<DateProperty>,
    recurrence_id: Option<NaiveDateTime>,
    recurrence_id_tz: ResolvedTz,
    alarms: Vec<Alarm>,
    attendees: Vec<Attendee>,
    organizer: String,
    server_tells: bool,
}

/// A resolved iCalendar TZID, produced by `resolve_tzid` and reused by every
/// downstream formatting/matching/expansion step for a given date value.
#[derive(Clone, Debug)]
pub(super) enum ResolvedTz {
    /// Resolved to a real IANA zone, either matched directly against the raw
    /// TZID or via the Windows/CLDR timezone name table.
    Named(chrono_tz::Tz),
    /// Resolved via an embedded VTIMEZONE block, with no IANA equivalent found: the UTC offset in
    /// effect on this value's date (a recurring event's occurrences each resolve their own, see
    /// `expand_events`). `canonical` is the raw TZID string, kept only as a display label.
    Fixed {
        offset: FixedOffset,
        canonical: String,
    },
    /// The raw value carried a `Z` suffix (RFC 5545 UTC form).
    Utc,
    /// No TZID and no `Z` suffix (RFC 5545 floating time), or the TZID could
    /// not be resolved by any fallback in `resolve_tzid`. The wall-clock time
    /// is preserved as-is and rendered in the viewer's local timezone.
    Floating,
}

impl ResolvedTz {
    /// The string to store as `Event.tz` for display purposes. Empty means
    /// floating time.
    fn display_tz(&self) -> String {
        match self {
            ResolvedTz::Named(tz) => tz.name().to_string(),
            ResolvedTz::Fixed { canonical, .. } => canonical.clone(),
            ResolvedTz::Utc => "UTC".to_string(),
            ResolvedTz::Floating => String::new(),
        }
    }

    /// Whether the value denotes a fixed instant (anything but floating time).
    fn is_anchored(&self) -> bool {
        !matches!(self, ResolvedTz::Floating)
    }
}

/// Resolves the TZIDs of one calendar object, with the transitions of its VTIMEZONEs computed once per
/// year (an Outlook VTIMEZONE's rules start in 1601, and an event may name it in thousands of EXDATEs).
pub(super) struct TzResolver {
    timezones: Vec<ical::parser::ical::component::IcalTimeZone>,
    /// A VTIMEZONE's transitions (sorted) around one year, keyed by its index and the year; `None`
    /// for one that cannot be used.
    years: RefCell<HashMap<(usize, i32), Option<Vec<(NaiveDateTime, FixedOffset)>>>>,
    /// Transition years computed by the rrule crate (rules not of the usual shape), bounded per object.
    walks: Cell<usize>,
    warned: RefCell<HashSet<String>>,
}

/// How many (VTIMEZONE, year) pairs of an unusual shape one object may have computed by the crate.
const MAX_ZONE_WALKS: usize = 4;

impl TzResolver {
    pub(super) fn new(timezones: Vec<ical::parser::ical::component::IcalTimeZone>) -> Self {
        Self {
            timezones,
            years: RefCell::default(),
            walks: Cell::new(0),
            warned: RefCell::default(),
        }
    }

    /// Resolve a raw ICS TZID string to a usable timezone, trying in order:
    /// 1. Direct IANA parse (the common case: Google/Apple/Thunderbird-style
    ///    producers already use IANA names).
    /// 2. A Windows/CLDR timezone name table lookup (handles Outlook/Exchange
    ///    TZIDs like "Eastern Standard Time").
    /// 3. The event's own embedded VTIMEZONE block, if any, evaluated for `at`.
    /// 4. Floating — the wall-clock time is preserved as-is.
    ///
    /// `value_is_utc` reflects whether the raw date value carried a `Z` suffix;
    /// it decides between UTC and floating when no TZID resolves.
    pub(super) fn resolve(
        &self,
        tzid: Option<&str>,
        at: NaiveDateTime,
        value_is_utc: bool,
    ) -> ResolvedTz {
        let Some(tzid) = tzid else {
            return if value_is_utc {
                ResolvedTz::Utc
            } else {
                ResolvedTz::Floating
            };
        };

        if let Ok(tz) = tzid.parse::<chrono_tz::Tz>() {
            return ResolvedTz::Named(tz);
        }

        if let Some(iana) = super::windows_tz::windows_to_iana(tzid) {
            if let Ok(tz) = iana.parse::<chrono_tz::Tz>() {
                return ResolvedTz::Named(tz);
            }
        }

        if let Some(i) = self
            .timezones
            .iter()
            .position(|vtz| vtimezone_tzid(vtz).as_deref() == Some(tzid))
        {
            if let Some(offset) = self.vtimezone_offset(i, at) {
                return ResolvedTz::Fixed {
                    offset,
                    canonical: tzid.to_string(),
                };
            }
        }

        if self.warned.borrow_mut().insert(tzid.to_string()) {
            log_once(format!(
                "caldav: unable to resolve TZID {:?}, treating time as floating",
                log_text(tzid)
            ));
        }
        if value_is_utc {
            ResolvedTz::Utc
        } else {
            ResolvedTz::Floating
        }
    }

    /// The UTC offset in effect at `at` (a naive local datetime in the VTIMEZONE's own wall clock):
    /// whichever transition (across all STANDARD/DAYLIGHT rules) most recently took effect on or
    /// before `at`, else the earliest one known.
    fn vtimezone_offset(&self, index: usize, at: NaiveDateTime) -> Option<FixedOffset> {
        let key = (index, at.year());
        if !self.years.borrow().contains_key(&key) {
            let transitions = self.transitions_around(&self.timezones[index], at.year());
            self.years.borrow_mut().insert(key, transitions);
        }
        let years = self.years.borrow();
        let transitions = years.get(&key)?.as_ref()?;
        transitions
            .iter()
            .rev()
            .find(|(t, _)| *t <= at)
            .or(transitions.first())
            .map(|(_, offset)| *offset)
    }

    /// The transitions of `vtz` from the start of `year - 1` to the end of `year + 1` (a transition
    /// without RRULE wherever it is), sorted; `None` when the zone cannot be used.
    fn transitions_around(
        &self,
        vtz: &ical::parser::ical::component::IcalTimeZone,
        year: i32,
    ) -> Option<Vec<(NaiveDateTime, FixedOffset)>> {
        let from = NaiveDate::from_ymd_opt(year.checked_sub(1)?, 1, 1)?.and_hms_opt(0, 0, 0)?;
        let to = NaiveDate::from_ymd_opt(year.checked_add(1)?, 12, 31)?.and_hms_opt(23, 59, 59)?;
        let mut out = Vec::new();
        for transition in &vtz.transitions {
            let prop = |name: &str| {
                transition
                    .properties
                    .iter()
                    .find(|p| p.name == name)
                    .and_then(|p| p.value.as_deref())
            };
            let dtstart = parse_dtstart(prop("DTSTART")?)?;
            let offset_to = parse_ical_utc_offset(prop("TZOFFSETTO")?)?;
            let Some(rule) = prop("RRULE") else {
                out.push((dtstart, offset_to));
                continue;
            };
            // A rule of another frequency (an occurrence a second, …) makes the zone unusable.
            if !rule.is_ascii() || rule_freq(rule).as_deref() != Some("YEARLY") {
                return None;
            }
            let dates = match yearly_transitions(dtstart, rule, from, to) {
                Some(dates) => dates,
                None => {
                    if self.walks.get() >= MAX_ZONE_WALKS {
                        return None;
                    }
                    self.walks.set(self.walks.get() + 1);
                    let start = fast_forward(dtstart, rule, from);
                    let text =
                        format!("DTSTART:{}Z\nRRULE:{rule}\n", start.format("%Y%m%dT%H%M%S"));
                    let utc = |dt: NaiveDateTime| rrule::Tz::UTC.from_utc_datetime(&dt);
                    match occurrences_between(&text, utc(from), utc(to), |_| true) {
                        Some(dates) => dates.into_iter().map(|d| d.naive_utc()).collect(),
                        // the crate refuses it (or panics on it): the transition happens once
                        None => vec![dtstart],
                    }
                }
            };
            out.extend(dates.into_iter().map(|d| (d, offset_to)));
        }
        out.sort_by_key(|(t, _)| *t);
        Some(out)
    }
}

fn vtimezone_tzid(vtz: &ical::parser::ical::component::IcalTimeZone) -> Option<String> {
    vtz.properties
        .iter()
        .find(|p| p.name == "TZID")
        .and_then(|p| p.value.clone())
}

/// A rule's FREQ, upper case.
fn rule_freq(rule: &str) -> Option<String> {
    rule.split(';').find_map(|part| {
        let (k, v) = part.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case("FREQ")
            .then(|| v.trim().to_ascii_uppercase())
    })
}

/// A recurrence rule Caley expands: ASCII (the rrule crate panics slicing inside a multibyte
/// character) and neither SECONDLY nor MINUTELY (no real event recurs that often, and expanding one
/// is unbounded work); an event with any other rule shows once, at its DTSTART.
pub(super) fn usable_rule(rule: &str) -> bool {
    rule.is_ascii() && !matches!(rule_freq(rule).as_deref(), Some("SECONDLY" | "MINUTELY"))
}

/// The occurrences from `from` to `to` of a VTIMEZONE transition's yearly rule of the usual shape
/// (`FREQ=YEARLY`, an optional `BYMONTH` and `BYDAY=<n><weekday>`, an optional `UNTIL`), computed
/// directly; `None` for any other rule.
pub(super) fn yearly_transitions(
    dtstart: NaiveDateTime,
    rule: &str,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Option<Vec<NaiveDateTime>> {
    let mut month = dtstart.month();
    let mut by_day: Option<(i32, chrono::Weekday)> = None;
    let mut until: Option<NaiveDateTime> = None;
    for part in rule.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=')?;
        match k.to_ascii_uppercase().as_str() {
            "FREQ" => {}
            "INTERVAL" if v.trim() == "1" => {}
            "BYMONTH" => month = v.trim().parse().ok().filter(|m| (1..=12).contains(m))?,
            "BYDAY" => {
                let v = v.trim();
                let (n, wd) = v.split_at(v.len().checked_sub(2)?);
                let n: i32 = n.trim_start_matches('+').parse().ok()?;
                if n == 0 || !(-5..=5).contains(&n) {
                    return None;
                }
                by_day = Some((n, weekday_from_ical(wd)?));
            }
            "UNTIL" => until = Some(parse_dtstart(v.trim())?),
            _ => return None,
        }
    }
    let mut out = Vec::new();
    for year in from.year()..=to.year() {
        let day = match by_day {
            Some((n, wd)) => nth_weekday(year, month, n, wd),
            None => NaiveDate::from_ymd_opt(year, month, dtstart.day()),
        };
        let Some(at) = day.map(|d| d.and_time(dtstart.time())) else {
            continue;
        };
        if at >= dtstart && at >= from && at <= to && until.is_none_or(|u| at <= u) {
            out.push(at);
        }
    }
    Some(out)
}

fn weekday_from_ical(s: &str) -> Option<chrono::Weekday> {
    use chrono::Weekday::*;
    Some(match s.to_ascii_uppercase().as_str() {
        "MO" => Mon,
        "TU" => Tue,
        "WE" => Wed,
        "TH" => Thu,
        "FR" => Fri,
        "SA" => Sat,
        "SU" => Sun,
        _ => return None,
    })
}

/// The `n`th `weekday` of a month (`-1` the last), `None` when the month has no such day.
fn nth_weekday(year: i32, month: u32, n: i32, weekday: chrono::Weekday) -> Option<NaiveDate> {
    if n > 0 {
        NaiveDate::from_weekday_of_month_opt(year, month, weekday, u8::try_from(n).ok()?)
    } else {
        let first_next = if month == 12 {
            NaiveDate::from_ymd_opt(year.checked_add(1)?, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        let last = first_next.pred_opt()?;
        let back = (7 + last.weekday().num_days_from_monday() - weekday.num_days_from_monday()) % 7;
        let day = last.checked_sub_days(Days::new(u64::from(back)))?;
        let day = day.checked_sub_days(Days::new(7 * u64::try_from(-n - 1).ok()?))?;
        (day.month() == month).then_some(day)
    }
}

/// At most this many occurrences of one event in one requested window.
const MAX_OCCURRENCES: usize = 1000;
/// At most this many occurrences are walked before the window (after `fast_forward`); a rule that
/// needs more (a COUNT or UNTIL rule from far back, or BY parts that rarely match) shows nothing there.
const WALK_BUDGET: usize = 20_000;
/// At most this many RDATE and EXDATE values each per event; later ones are ignored.
const MAX_DATES: usize = 5000;
/// What one event contributes to every occurrence is bounded, far above real events: a DESCRIPTION
/// of at most this many bytes (longer: cut at a character boundary), SUMMARY and LOCATION at most
/// MAX_SHORT_TEXT_BYTES, at most MAX_ATTENDEES attendees (later ones are ignored) whose name and
/// address are cut at MAX_ATTENDEE_TEXT_BYTES, and at most MAX_ALARMS alarms.
pub(super) const MAX_DESCRIPTION_BYTES: usize = 256 * 1024;
pub(super) const MAX_SHORT_TEXT_BYTES: usize = 8 * 1024;
pub(super) const MAX_ATTENDEES: usize = 2000;
pub(super) const MAX_ATTENDEE_TEXT_BYTES: usize = 1024;
pub(super) const MAX_ALARMS: usize = 64;
/// At most this many VEVENTs (a master and its overrides) are read from one object; later ones are
/// ignored (an occurrence whose override is ignored shows as the master's).
pub(super) const MAX_OBJECT_EVENTS: usize = 2000;
/// What an object's occurrences in one window may add up to, each counted as OCCURRENCE_BYTES plus
/// its texts and attendees, times the days of the window it covers (it is listed on each): past it,
/// the later occurrences are left out. A daily one-hour event with a 30 KB description fills a 6-week
/// month view with a sixth of it; only an object made to multiply its size reaches it.
pub(super) const MAX_EXPANSION_BYTES: usize = 16 * 1024 * 1024;
const OCCURRENCE_BYTES: usize = 512;
/// At most this many overrides that began before the window (and are still on in it) further back
/// than the master's length are looked for, each by its own expansion.
const MAX_LONG_OVERRIDES: usize = 32;

/// `text` cut to at most `max` bytes, at a character boundary.
fn bounded(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Text from an object for the log: control characters replaced, at most 120 characters.
pub(super) fn log_text(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(120)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(120).is_some() {
        out.push('…');
    }
    out
}

/// Logs `message` unless it was logged already since the start (or since the last 4,096 different
/// ones): an object is read again on every request and by the reminders every minute.
pub(super) fn log_once(message: String) {
    use std::hash::{Hash, Hasher};
    static LOGGED: std::sync::Mutex<Option<HashSet<u64>>> = std::sync::Mutex::new(None);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    message.hash(&mut hasher);
    let key = hasher.finish();
    let mut logged = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    let logged = logged.get_or_insert_with(HashSet::new);
    if logged.len() >= 4096 {
        logged.clear();
    }
    if logged.insert(key) {
        eprintln!("{message}");
    }
}

/// The occurrences of the recurrence set `text` (the rrule crate's input) from `from` to `to` that
/// `keep` keeps, at most MAX_OCCURRENCES; `None` for a set the crate refuses or panics on.
pub(super) fn occurrences_between(
    text: &str,
    from: chrono::DateTime<rrule::Tz>,
    to: chrono::DateTime<rrule::Tz>,
    keep: impl Fn(&chrono::DateTime<rrule::Tz>) -> bool,
) -> Option<Vec<chrono::DateTime<rrule::Tz>>> {
    if !text.is_ascii() {
        return None;
    }
    let walk = || {
        let set = match text.parse::<RRuleSet>() {
            Ok(set) => set.limit(),
            Err(e) => {
                log_once(format!(
                    "Failed to parse RRuleSet: {} - string was: {:?}",
                    log_text(&e.to_string()),
                    log_text(text)
                ));
                return None;
            }
        };
        let mut out = Vec::new();
        for (step, dt) in (&set).into_iter().enumerate() {
            if dt > to {
                break;
            }
            if dt >= from {
                if keep(&dt) {
                    out.push(dt);
                    if out.len() >= MAX_OCCURRENCES {
                        break;
                    }
                }
            } else if step >= WALK_BUDGET {
                eprintln!(
                    "caldav: recurrence walked {WALK_BUDGET} occurrences before {from}, stopped"
                );
                break;
            }
        }
        Some(out)
    };
    // nothing the walk touches is used after a panic
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(walk))
        .ok()
        .flatten()
}

/// `dtstart` moved forward by whole periods of `rule` to at most `target`, where that leaves the
/// occurrences from `target` on as they are: no COUNT (it counts from the first), no UNTIL before
/// `target`, and a period of whole days (DAILY, WEEKLY, HOURLY in whole days) or of months with the
/// same day (MONTHLY, YEARLY), so the crate need not walk from a DTSTART centuries back.
pub(super) fn fast_forward(
    dtstart: NaiveDateTime,
    rule: &str,
    target: NaiveDateTime,
) -> NaiveDateTime {
    if dtstart >= target {
        return dtstart;
    }
    let mut freq = None;
    let mut interval: u32 = 1;
    for part in rule.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => freq = Some(v.to_ascii_uppercase()),
            "INTERVAL" => match v.parse() {
                Ok(n) if n > 0 => interval = n,
                _ => return dtstart,
            },
            "COUNT" => return dtstart,
            "UNTIL" => match parse_dtstart(v) {
                Some(u) if target.checked_add_days(Days::new(2)).is_some_and(|t| u > t) => {}
                _ => return dtstart,
            },
            _ => {}
        }
    }
    let days = |step: u64| {
        let k = u64::try_from((target - dtstart).num_days()).unwrap_or(0) / step;
        dtstart
            .checked_add_days(Days::new(k * step))
            .unwrap_or(dtstart)
    };
    let months = |step: u32| {
        let diff =
            (target.year() - dtstart.year()) * 12 + target.month() as i32 - dtstart.month() as i32;
        let mut k = u32::try_from(diff).unwrap_or(0) / step;
        // the same day of the month, and not past `target` (a month without that day is skipped)
        for _ in 0..24 {
            if k == 0 {
                break;
            }
            if let Some(dt) = dtstart.checked_add_months(chrono::Months::new(k * step)) {
                if dt.day() == dtstart.day() && dt <= target {
                    return dt;
                }
            }
            k -= 1;
        }
        dtstart
    };
    let interval64 = u64::from(interval);
    match freq.as_deref() {
        Some("DAILY") => days(interval64),
        Some("WEEKLY") => days(7 * interval64),
        // whole days of `interval` hours: lcm(interval, 24) hours
        Some("HOURLY") => days(interval64 / gcd(interval64, 24)),
        Some("MONTHLY") => months(interval),
        Some("YEARLY") => interval.checked_mul(12).map_or(dtstart, months),
        _ => dtstart,
    }
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Parse an RFC 5545 §3.3.14 UTC-offset value (`[+-]HHMM[SS]`) as used in
/// VTIMEZONE's `TZOFFSETFROM`/`TZOFFSETTO` properties.
fn parse_ical_utc_offset(s: &str) -> Option<FixedOffset> {
    let s = s.trim();
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'+') => (1, &s[1..]),
        Some(b'-') => (-1, &s[1..]),
        _ => (1, s),
    };
    if digits.len() < 4 {
        return None;
    }
    let hours: i32 = digits.get(0..2)?.parse().ok()?;
    let mins: i32 = digits.get(2..4)?.parse().ok()?;
    let secs: i32 = digits.get(4..6).and_then(|s| s.parse().ok()).unwrap_or(0);
    FixedOffset::east_opt(sign * (hours * 3600 + mins * 60 + secs))
}

/// Convert a naive local datetime under a fixed offset into naive UTC.
fn fixed_offset_to_utc_naive(dt: NaiveDateTime, offset: FixedOffset) -> NaiveDateTime {
    match offset.from_local_datetime(&dt) {
        chrono::LocalResult::Single(local_dt) => local_dt.naive_utc(),
        chrono::LocalResult::Ambiguous(local_dt, _) => local_dt.naive_utc(),
        chrono::LocalResult::None => dt,
    }
}

pub(crate) fn resolve_url(current_url: &str, href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else if href.starts_with('/') {
        let scheme_end = current_url.find("://").map(|i| i + 3).unwrap_or(0);
        let after_scheme = &current_url[scheme_end..];
        let host = after_scheme.split('/').next().unwrap_or("");
        let scheme = &current_url[..scheme_end.saturating_sub(3)];
        format!("{scheme}://{host}{href}")
    } else {
        let base_trimmed = current_url.trim_end_matches('/');
        let href_trimmed = href.trim_start_matches('/');
        format!("{base_trimmed}/{href_trimmed}")
    }
}

pub(crate) fn extract_hrefs(xml: &str, element_local_name: &str) -> anyhow::Result<Vec<String>> {
    let mut reader = Reader::from_str(xml);

    let mut in_target = false;
    let mut in_href = false;
    let mut hrefs = Vec::new();
    let mut current_href = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                let local = e.local_name();
                let local = local.into_inner();
                if local == element_local_name {
                    in_target = true;
                } else if in_target && local == "href" {
                    in_href = true;
                    current_href.clear();
                }
            }
            XmlEvent::Text(e) => {
                if in_href {
                    current_href.push_str(&e.xml10_content());
                }
            }
            XmlEvent::GeneralRef(r) => {
                if in_href {
                    current_href.push_str(&resolve_ref(&r));
                }
            }
            XmlEvent::End(e) => {
                let local = e.local_name();
                let local = local.into_inner();
                if local == "href" {
                    if in_href && !current_href.is_empty() {
                        hrefs.push(current_href.trim().to_string());
                    }
                    in_href = false;
                    current_href = String::new();
                } else if local == element_local_name {
                    in_target = false;
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }

    if hrefs.is_empty() {
        bail!("element '{element_local_name}' not found in response")
    }
    Ok(hrefs)
}

pub(crate) fn extract_text_prop(xml: &str, prop_local_name: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut in_prop = false;
    let mut text = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            XmlEvent::Start(e) => {
                let local = e.local_name().into_inner().to_string();
                if local == prop_local_name {
                    in_prop = true;
                    text.clear();
                }
            }
            XmlEvent::Text(e) => {
                if in_prop {
                    text.push_str(&e.xml10_content());
                }
            }
            XmlEvent::GeneralRef(r) => {
                if in_prop {
                    text.push_str(&resolve_ref(&r));
                }
            }
            XmlEvent::End(e) => {
                let local = e.local_name().into_inner().to_string();
                if local == prop_local_name && in_prop {
                    let trimmed = text.trim().to_string();
                    if !trimmed.is_empty() {
                        return Some(trimmed);
                    }
                    in_prop = false;
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    None
}

/// The first `status` of a multistatus that is not `HTTP/1.x 2xx` (a PROPPATCH's refused property), if any.
pub(crate) fn failed_propstat(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut in_status = false;
    let mut text = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            XmlEvent::Start(e) if e.local_name().into_inner() == "status" => {
                in_status = true;
                text.clear();
            }
            XmlEvent::Text(e) if in_status => text.push_str(&e.xml10_content()),
            XmlEvent::End(e) if e.local_name().into_inner() == "status" => {
                in_status = false;
                let code = text.split_whitespace().nth(1).unwrap_or("");
                if !code.starts_with('2') {
                    return Some(text.trim().to_string());
                }
            }
            XmlEvent::Eof => return None,
            _ => {}
        }
    }
}

const CALDAV_NS: &str = "urn:ietf:params:xml:ns:caldav";
const DAV_NS: &str = "DAV:";
const CALENDARSERVER_NS: &str = "http://calendarserver.org/ns/";
const OWNCLOUD_NS: &str = "http://owncloud.org/ns";

/// What one propstat of a calendar home's PROPFIND says; taken over only when its status is 2xx.
struct CollectionPropStat {
    /// `Some(is a calendar)` when a resourcetype was given
    calendar: Option<bool>,
    events: bool,
    tasks: bool,
    /// a component set listed any component
    any_comp: bool,
    /// `Some(grants a write privilege)` when a `current-user-privilege-set` was given
    writable: Option<bool>,
    sharing: Sharing,
    ok: bool,
}

/// What a propstat says of who else has the collection. Servers tell it in different ways, or not at all.
#[derive(Default)]
struct Sharing {
    /// resourcetype `shared` (CalendarServer, Nextcloud): somebody else's, shared with the user
    shared: bool,
    /// resourcetype `shared-owner`: the user's; some servers put it on every calendar of theirs
    shared_owner: bool,
    /// `Some(names anyone but the owner)` when an `invite` was given (DAV, CalendarServer's, ownCloud's)
    invited: Option<bool>,
    /// DAV:owner (RFC 3744) and DAV:current-user-principal (RFC 5397)
    owner: Option<String>,
    user: Option<String>,
    /// the property being read, whose hrefs are not the collection's
    within: Option<People>,
    /// within a DAV:sharee: whether it is the owner itself
    sharee_is_owner: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum People {
    Owner,
    User,
    Invite,
}

impl Sharing {
    fn start(&mut self, ns: &quick_xml::name::ResolveResult, local: &str) {
        let known = [DAV_NS, CALENDARSERVER_NS, OWNCLOUD_NS]
            .iter()
            .any(|n| *ns == quick_xml::name::ResolveResult::Bound(quick_xml::name::Namespace(n)));
        if !known {
            return;
        }
        match (self.within, local) {
            (None, "owner") => self.within = Some(People::Owner),
            (None, "current-user-principal") => self.within = Some(People::User),
            (None, "invite") => {
                self.within = Some(People::Invite);
                self.invited.get_or_insert(false);
            }
            (Some(People::Owner), "href") => self.owner = Some(String::new()),
            (Some(People::User), "href") => self.user = Some(String::new()),
            // (CalendarServer's and ownCloud's; the owner is their `organizer`)
            (Some(People::Invite), "user") => self.invited = Some(true),
            (Some(People::Invite), "sharee") => self.sharee_is_owner = false,
            (Some(People::Invite), "shared-owner") => self.sharee_is_owner = true,
            _ => {}
        }
    }

    fn href_text(&mut self, text: &str) {
        match self.within {
            Some(People::Owner) => self.owner.get_or_insert_default().push_str(text),
            Some(People::User) => self.user.get_or_insert_default().push_str(text),
            _ => {}
        }
    }

    fn end(&mut self, local: &str) {
        match local {
            "sharee" if self.within == Some(People::Invite) && !self.sharee_is_owner => {
                self.invited = Some(true);
            }
            "owner" | "current-user-principal" | "invite" => self.within = None,
            _ => {}
        }
    }

    /// Takes over what another (2xx) propstat of the same collection says.
    fn add(&mut self, other: Sharing) {
        self.shared |= other.shared;
        self.shared_owner |= other.shared_owner;
        self.invited = match (self.invited, other.invited) {
            (Some(a), Some(b)) => Some(a || b),
            (a, b) => a.or(b),
        };
        self.owner = self.owner.take().or(other.owner);
        self.user = self.user.take().or(other.user);
    }

    /// Whether anybody else has the collection too, as far as the server says.
    fn with_others(&self, base_url: &str) -> bool {
        let principal = |href: &Option<String>| {
            let href = href.as_deref().map(str::trim).filter(|h| !h.is_empty())?;
            let url = resolve_url(base_url, href);
            let url = percent_encoding::percent_decode_str(url.trim_end_matches('/'))
                .decode_utf8_lossy()
                .into_owned();
            Some(url)
        };
        let others = match (principal(&self.owner), principal(&self.user)) {
            (Some(owner), Some(user)) => owner != user,
            _ => false,
        };
        // (`shared-owner` alone does not say whether it is shared with anyone: taken as yes)
        others || self.shared || self.invited.unwrap_or(self.shared_owner)
    }
}

impl CollectionPropStat {
    fn new() -> Self {
        CollectionPropStat {
            calendar: None,
            events: false,
            tasks: false,
            any_comp: false,
            writable: None,
            sharing: Sharing::default(),
            ok: true,
        }
    }

    /// `resourcetype`, CalDAV's `calendar` in it, `comp` (in a component set) and the privileges of a
    /// `current-user-privilege-set`, as `<x/>` or `<x>…</x>`.
    fn element(
        &mut self,
        ns: &quick_xml::name::ResolveResult,
        local: &str,
        e: &quick_xml::events::BytesStart,
        in_resourcetype: bool,
        in_privileges: bool,
    ) {
        use quick_xml::name::{Namespace, ResolveResult};
        let caldav = *ns == ResolveResult::Bound(Namespace(CALDAV_NS));
        let dav = *ns == ResolveResult::Bound(Namespace(DAV_NS));
        match local {
            "current-user-privilege-set" if dav => {
                self.writable.get_or_insert(false);
            }
            // RFC 3744 3.12: `all` aggregates every privilege, `write` aggregates `write-content` (and `bind`,
            // `unbind`, `write-properties`, which alone change no object)
            "all" | "write" | "write-content" if dav && in_privileges => self.writable = Some(true),
            "resourcetype" => {
                self.calendar.get_or_insert(false);
            }
            "calendar" if caldav && in_resourcetype => self.calendar = Some(true),
            "shared" if in_resourcetype => self.sharing.shared = true,
            "shared-owner" if in_resourcetype => self.sharing.shared_owner = true,
            "comp" if caldav => {
                let name = e
                    .try_get_attribute("name")
                    .ok()
                    .flatten()
                    .map(|a| a.value.into_owned())
                    .unwrap_or_default();
                self.any_comp = true;
                self.events |= name.eq_ignore_ascii_case("VEVENT");
                self.tasks |= name.eq_ignore_ascii_case("VTODO");
            }
            _ => {}
        }
    }
}

/// The calendars of a calendar home set's Depth 1 PROPFIND (`displayname`, `calendar-color`, `resourcetype`,
/// `supported-calendar-component-set`). A response whose resourcetype (in a 2xx propstat) lacks CalDAV's
/// `calendar` is no calendar (the home itself, a schedule inbox/outbox, a subscription, a folder); a response
/// without a resourcetype is kept. `has_events`/`has_tasks` come from the component set (VEVENT/VTODO; a set
/// of VJOURNAL alone is neither); no set (or an empty one) is both. `read_only` when a `current-user-privilege-set`
/// (2xx) grants neither `write`, `write-content` nor `all`; none given (Radicale): writable. `shared`: `Sharing`.
pub(super) fn parse_all_calendars(xml: &str, base_url: &str) -> anyhow::Result<Vec<Calendar>> {
    let mut reader = quick_xml::NsReader::from_str(xml);

    let base_url_resolved = resolve_url(base_url, "");
    let mut calendars = Vec::new();
    let mut current_href: Option<String> = None;
    let mut current_displayname: Option<String> = None;
    let mut current_color: Option<String> = None;
    let mut is_calendar: Option<bool> = None;
    let mut components: Option<(bool, bool)> = None;
    let mut propstat = CollectionPropStat::new();
    let mut in_href = false;
    let mut in_displayname = false;
    let mut in_color = false;
    let mut in_status = false;
    let mut in_resourcetype = false;
    let mut in_privileges = false;
    let mut read_only = false;
    let mut sharing = Sharing::default();
    let mut status = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_resolved_event_into(&mut buf)? {
            (ns, XmlEvent::Empty(e)) => {
                let local = e.local_name();
                let local = local.into_inner();
                propstat.element(&ns, local, &e, in_resourcetype, in_privileges);
                propstat.sharing.start(&ns, local);
                propstat.sharing.end(local);
            }
            (ns, XmlEvent::Start(e)) => {
                let local = e.local_name();
                let local = local.into_inner();
                propstat.element(&ns, local, &e, in_resourcetype, in_privileges);
                let others = propstat.sharing.within.is_some();
                propstat.sharing.start(&ns, local);
                match local {
                    "response" => {
                        current_href = None;
                        current_displayname = None;
                        current_color = None;
                        is_calendar = None;
                        components = None;
                        read_only = false;
                        sharing = Sharing::default();
                        propstat = CollectionPropStat::new();
                    }
                    "propstat" => propstat = CollectionPropStat::new(),
                    "status" => {
                        in_status = true;
                        status.clear();
                    }
                    "resourcetype" => in_resourcetype = true,
                    "current-user-privilege-set" => in_privileges = true,
                    "href" => {
                        in_href = true;
                        if !others {
                            current_href = Some(String::new());
                        }
                    }
                    "displayname" => {
                        in_displayname = true;
                        current_displayname = Some(String::new());
                    }
                    "calendar-color" => {
                        in_color = true;
                        current_color = Some(String::new());
                    }
                    _ => {}
                }
            }
            (_, XmlEvent::Text(e)) => {
                let text = e.xml10_content();
                if in_href && propstat.sharing.within.is_some() {
                    propstat.sharing.href_text(&text);
                } else if in_href {
                    current_href.get_or_insert_default().push_str(&text);
                } else if in_displayname {
                    current_displayname.get_or_insert_default().push_str(&text);
                } else if in_color {
                    current_color.get_or_insert_default().push_str(&text);
                } else if in_status {
                    status.push_str(&text);
                }
            }
            (_, XmlEvent::GeneralRef(r)) => {
                let text = resolve_ref(&r);
                if in_href && propstat.sharing.within.is_some() {
                    propstat.sharing.href_text(&text);
                } else if in_href {
                    current_href.get_or_insert_default().push_str(&text);
                } else if in_displayname {
                    current_displayname.get_or_insert_default().push_str(&text);
                } else if in_color {
                    current_color.get_or_insert_default().push_str(&text);
                }
            }
            (_, XmlEvent::End(e)) => {
                let local = e.local_name();
                let local = local.into_inner();
                propstat.sharing.end(local);
                match local {
                    "href" => in_href = false,
                    "displayname" => in_displayname = false,
                    "calendar-color" => in_color = false,
                    "resourcetype" => in_resourcetype = false,
                    "current-user-privilege-set" => in_privileges = false,
                    "status" => {
                        in_status = false;
                        // `HTTP/1.1 200 OK`
                        propstat.ok = status
                            .split_whitespace()
                            .nth(1)
                            .is_none_or(|code| code.starts_with('2'));
                    }
                    "propstat" | "response" => {
                        // (at `response`: properties outside a propstat, not RFC 4918 but harmless)
                        if propstat.ok {
                            if let Some(cal) = propstat.calendar {
                                is_calendar = Some(is_calendar.unwrap_or(false) || cal);
                            }
                            if propstat.any_comp {
                                components = Some((propstat.events, propstat.tasks));
                            }
                            if propstat.writable == Some(false) {
                                read_only = true;
                            }
                            sharing.add(std::mem::take(&mut propstat.sharing));
                        }
                        propstat = CollectionPropStat::new();
                    }
                    _ => {}
                }
                if local == "response" {
                    if let Some(resolved) = current_href
                        .as_deref()
                        .map(str::trim)
                        .filter(|h| !h.is_empty())
                        .and_then(|href| super::pin::resolve_href(base_url, href))
                        .filter(|_| is_calendar != Some(false))
                    {
                        if resolved.trim_end_matches('/') != base_url_resolved.trim_end_matches('/')
                        {
                            let name = current_displayname
                                .as_deref()
                                .map(str::trim)
                                .filter(|n| !n.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| {
                                    resolved
                                        .trim_end_matches('/')
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or("unknown")
                                        .to_string()
                                });
                            let (has_events, has_tasks) = components.unwrap_or((true, true));
                            calendars.push(Calendar {
                                name,
                                href: resolved,
                                color: current_color
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|c| !c.is_empty())
                                    .map(str::to_string),
                                has_events,
                                has_tasks,
                                read_only,
                                shared: sharing.with_others(base_url),
                            });
                        }
                    }
                    current_href = None;
                    current_displayname = None;
                    current_color = None;
                    is_calendar = None;
                    components = None;
                    read_only = false;
                    sharing = Sharing::default();
                }
            }
            (_, XmlEvent::Eof) => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(calendars)
}

pub(crate) fn unescape_ical_text(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'n' | 'N' => {
                    result.push('\n');
                    i += 2;
                }
                ',' => {
                    result.push(',');
                    i += 2;
                }
                ';' => {
                    result.push(';');
                    i += 2;
                }
                '\\' => {
                    result.push('\\');
                    i += 2;
                }
                _ => {
                    result.push(chars[i]);
                    i += 1;
                }
            }
        } else {
            result.push(chars[i]);
            i += 1;
        }
    }
    result
}

/// The object's VEVENTs, and the resolver of its TZIDs (its VTIMEZONEs), which expanding them uses.
fn parse_raw_events(ical_data: &str) -> (Vec<RawIcalEvent>, TzResolver) {
    let calendar = match ical::IcalParser::new(ical_data.as_bytes()).next() {
        Some(Ok(c)) => c,
        _ => return (vec![], TzResolver::new(vec![])),
    };

    let tz = TzResolver::new(calendar.timezones);
    let mut results = Vec::new();

    for event in calendar.events.into_iter().take(MAX_OBJECT_EVENTS) {
        let mut uid: Option<String> = None;
        let mut summary: Option<String> = None;
        let mut description: Option<String> = None;
        let mut location: Option<String> = None;
        let mut dtstart_value: Option<String> = None;
        let mut dtstart_tzid: Option<String> = None;
        let mut dtstart_is_date = false;
        let mut dtend_value: Option<String> = None;
        let mut dtend_tzid: Option<String> = None;
        let mut duration_str: Option<String> = None;
        let mut rrule: Option<String> = None;
        let mut rdates: Vec<DateProperty> = Vec::new();
        let mut exdates: Vec<DateProperty> = Vec::new();
        let mut recurrence_id_value: Option<String> = None;
        let mut recurrence_id_tzid: Option<String> = None;
        let mut attendees: Vec<Attendee> = Vec::new();
        let mut organizer = String::new();
        let mut server_tells = false;

        for property in event.properties {
            match property.name.as_str() {
                "UID" => uid = property.value,
                "SUMMARY" => {
                    summary = property
                        .value
                        .map(|v| bounded(unescape_ical_text(&v), MAX_SHORT_TEXT_BYTES))
                }
                "DESCRIPTION" => {
                    description = property
                        .value
                        .map(|v| bounded(unescape_ical_text(&v), MAX_DESCRIPTION_BYTES))
                }
                "LOCATION" => {
                    location = property
                        .value
                        .map(|v| bounded(unescape_ical_text(&v), MAX_SHORT_TEXT_BYTES))
                }
                "DTSTART" => {
                    dtstart_value = property.value.clone();
                    let mut found_tzid = None;
                    let mut found_value_date = false;
                    if let Some(params) = &property.params {
                        for (key, vals) in params {
                            if key == "TZID" {
                                if let Some(first_val) = vals.first() {
                                    found_tzid = Some(first_val.clone());
                                }
                            }
                            if key == "VALUE" {
                                if let Some(first_val) = vals.first() {
                                    if first_val == "DATE" {
                                        found_value_date = true;
                                    }
                                }
                            }
                        }
                    }
                    dtstart_tzid = found_tzid;
                    if !found_value_date {
                        if let Some(ref val) = property.value {
                            if !val.contains('T') {
                                dtstart_is_date = true;
                            }
                        }
                    } else {
                        dtstart_is_date = true;
                    }
                }
                "DTEND" => {
                    dtend_value = property.value;
                    if let Some(params) = &property.params {
                        for (key, vals) in params {
                            if key == "TZID" {
                                if let Some(first_val) = vals.first() {
                                    dtend_tzid = Some(first_val.clone());
                                }
                            }
                        }
                    }
                }
                "DURATION" => duration_str = property.value,
                "RRULE" => rrule = property.value.filter(|r| usable_rule(r)),
                "RDATE" => {
                    if let Some(val) = property.value {
                        let mut rdate_tzid = None;
                        if let Some(params) = &property.params {
                            for (key, vals) in params {
                                if key == "TZID" {
                                    if let Some(first_val) = vals.first() {
                                        rdate_tzid = Some(first_val.clone());
                                    }
                                }
                            }
                        }
                        for v in val.split(',') {
                            let v = v.trim();
                            if !v.is_empty() && v.is_ascii() && rdates.len() < MAX_DATES {
                                rdates.push(DateProperty {
                                    value: v.to_string(),
                                    tzid: rdate_tzid.clone(),
                                    resolved: ResolvedTz::Floating,
                                });
                            }
                        }
                    }
                }
                "EXDATE" => {
                    if let Some(val) = property.value {
                        let mut exdate_tzid = None;
                        if let Some(params) = &property.params {
                            for (key, vals) in params {
                                if key == "TZID" {
                                    if let Some(first_val) = vals.first() {
                                        exdate_tzid = Some(first_val.clone());
                                    }
                                }
                            }
                        }
                        for v in val.split(',') {
                            let v = v.trim();
                            if !v.is_empty() && v.is_ascii() && exdates.len() < MAX_DATES {
                                exdates.push(DateProperty {
                                    value: v.to_string(),
                                    tzid: exdate_tzid.clone(),
                                    resolved: ResolvedTz::Floating,
                                });
                            }
                        }
                    }
                }
                "RECURRENCE-ID" => {
                    recurrence_id_value = property.value;
                    if let Some(params) = property.params {
                        for (key, vals) in params {
                            if key == "TZID" {
                                if let Some(first_val) = vals.first() {
                                    recurrence_id_tzid = Some(first_val.clone());
                                }
                            }
                        }
                    }
                }
                "ORGANIZER" => {
                    let raw = property.value.as_deref().unwrap_or("");
                    let email = without_mailto(raw);
                    organizer = bounded(email.to_string(), MAX_ATTENDEE_TEXT_BYTES);
                    let agent = property.params.iter().flatten().find_map(|(key, vals)| {
                        key.eq_ignore_ascii_case("SCHEDULE-AGENT")
                            .then(|| vals.first())?
                    });
                    server_tells = !organizer.is_empty()
                        && agent.is_none_or(|a| a.eq_ignore_ascii_case("SERVER"));
                }
                "ATTENDEE" if attendees.len() < MAX_ATTENDEES => {
                    let raw = property.value.as_deref().unwrap_or("");
                    let email = bounded(without_mailto(raw).to_string(), MAX_ATTENDEE_TEXT_BYTES);
                    if !email.is_empty() {
                        let mut cn = String::new();
                        let mut partstat = PartStat::default();
                        if let Some(params) = &property.params {
                            for (key, vals) in params {
                                match key.as_str() {
                                    "CN" => {
                                        cn = bounded(
                                            vals.first()
                                                .map(|s| unescape_ical_text(s))
                                                .unwrap_or_default(),
                                            MAX_ATTENDEE_TEXT_BYTES,
                                        )
                                    }
                                    "PARTSTAT" => {
                                        partstat = PartStat::from_ical(
                                            vals.first().map(|s| s.as_str()).unwrap_or(""),
                                        )
                                    }
                                    _ => {}
                                }
                            }
                        }
                        attendees.push(Attendee {
                            cn,
                            email,
                            partstat,
                        });
                    }
                }
                _ => {}
            }
        }

        let uid = uid.unwrap_or_default();
        let summary = summary.unwrap_or_default();
        let description = description.unwrap_or_default();
        let location = location.unwrap_or_default();
        let raw_dtstart = match dtstart_value.as_deref() {
            Some(s) => s,
            None => continue,
        };
        let dtstart = match parse_dtstart(raw_dtstart) {
            Some(dt) => dt,
            None => continue,
        };
        let dtstart_tz = tz.resolve(dtstart_tzid.as_deref(), dtstart, raw_dtstart.ends_with('Z'));

        let duration = if let Some(ref dtend_raw) = dtend_value {
            match parse_dtstart(dtend_raw) {
                Some(dtend) => {
                    let dtend_tz =
                        tz.resolve(dtend_tzid.as_deref(), dtend, dtend_raw.ends_with('Z'));
                    if dtstart_tz.is_anchored() && dtend_tz.is_anchored() {
                        // Instant delta: honors a DTEND whose TZID (or UTC
                        // form) differs from DTSTART's.
                        TimeDelta::seconds(
                            naive_to_utc_timestamp(dtend, &dtend_tz)
                                - naive_to_utc_timestamp(dtstart, &dtstart_tz),
                        )
                    } else {
                        // Floating on either side: nominal wall-clock delta.
                        dtend - dtstart
                    }
                }
                None => continue,
            }
        } else if let Some(ref dur) = duration_str {
            parse_ical_duration(dur).unwrap_or_else(|| {
                if dtstart_is_date {
                    TimeDelta::days(1)
                } else {
                    TimeDelta::zero()
                }
            })
        } else if dtstart_is_date {
            TimeDelta::days(1)
        } else {
            TimeDelta::zero()
        };
        // An end past the dates chrono knows (`DURATION:P100000000D`) is no end: the default length.
        let duration = if dtstart.checked_add_signed(duration).is_some() {
            duration
        } else if dtstart_is_date {
            TimeDelta::days(1)
        } else {
            TimeDelta::zero()
        };

        let recurrence_id = recurrence_id_value.as_ref().and_then(|v| parse_dtstart(v));
        let recurrence_id_tz = match recurrence_id {
            Some(rid) => tz.resolve(
                recurrence_id_tzid.as_deref(),
                rid,
                recurrence_id_value
                    .as_deref()
                    .is_some_and(|v| v.ends_with('Z')),
            ),
            None => ResolvedTz::Floating,
        };

        for rdate in rdates.iter_mut() {
            let at = parse_dtstart(&rdate.value).unwrap_or(dtstart);
            rdate.resolved = tz.resolve(rdate.tzid.as_deref(), at, rdate.value.ends_with('Z'));
        }
        for exdate in exdates.iter_mut() {
            let at = parse_dtstart(&exdate.value).unwrap_or(dtstart);
            exdate.resolved = tz.resolve(exdate.tzid.as_deref(), at, exdate.value.ends_with('Z'));
        }

        let mut alarms: Vec<Alarm> = Vec::new();
        for alarm in event.alarms.iter().take(MAX_ALARMS) {
            let Some(trigger) = alarm.properties.iter().find(|p| p.name == "TRIGGER") else {
                continue;
            };
            let Some(ref value) = trigger.value else {
                continue;
            };

            let mut is_absolute = false;
            let mut is_end_relative = false;
            if let Some(params) = &trigger.params {
                for (key, vals) in params {
                    if key == "VALUE" && vals.iter().any(|v| v == "DATE-TIME") {
                        is_absolute = true;
                    }
                    if key == "RELATED" && vals.iter().any(|v| v == "END") {
                        is_end_relative = true;
                    }
                }
            }

            alarms.extend(trigger_alarm(value, is_absolute, is_end_relative));
        }

        results.push(RawIcalEvent {
            uid,
            summary,
            description,
            location,
            dtstart,
            dtstart_is_date,
            dtstart_tzid,
            dtstart_tz,
            duration,
            rrule,
            rdates,
            exdates,
            recurrence_id,
            recurrence_id_tz,
            alarms,
            attendees,
            organizer,
            server_tells,
        });
    }

    (results, tz)
}

/// A VALARM's TRIGGER: an instant (`VALUE=DATE-TIME`), or minutes from the start (`RELATED=END`: the end).
pub(super) fn trigger_alarm(
    value: &str,
    is_absolute: bool,
    is_end_relative: bool,
) -> Option<Alarm> {
    if is_absolute {
        return Some(Alarm {
            trigger_type: "absolute".to_string(),
            minutes: None,
            datetime: Some(value.to_string()),
        });
    }
    let minutes = parse_ical_duration(value)?.num_minutes();
    // an alarm more than ~100 years from its event is no alarm (and its arithmetic cannot overflow)
    (minutes.unsigned_abs() <= 100 * 366 * 1440).then(|| Alarm {
        trigger_type: if is_end_relative { "end" } else { "start" }.to_string(),
        minutes: Some(minutes),
        datetime: None,
    })
}

/// An RFC 5545 duration; `None` for a malformed one or one beyond what `TimeDelta` holds.
fn parse_ical_duration(s: &str) -> Option<TimeDelta> {
    let s = s.trim();
    let negative = s.starts_with('-');
    let s = s.trim_start_matches('+').trim_start_matches('-');
    let s = s.strip_prefix('P')?;

    let total = |n: &str, unit: i64| n.parse::<i64>().ok()?.checked_mul(unit);
    let mut total_secs: i64 = 0;

    if let Some(week_pos) = s.find('W') {
        total_secs = total(&s[..week_pos], 7 * 86400)?;
    } else {
        let (date_part, time_part) = match s.find('T') {
            Some(t_pos) => (&s[..t_pos], &s[t_pos + 1..]),
            None => (s, ""),
        };

        if let Some(day_pos) = date_part.find('D') {
            total_secs = total_secs.checked_add(total(&date_part[..day_pos], 86400)?)?;
        }

        let mut remaining = time_part;
        for (unit, secs) in [('H', 3600), ('M', 60), ('S', 1)] {
            if let Some(pos) = remaining.find(unit) {
                total_secs = total_secs.checked_add(total(&remaining[..pos], secs)?)?;
                remaining = &remaining[pos + 1..];
            }
        }
    }

    TimeDelta::try_seconds(if negative { -total_secs } else { total_secs })
}

/// When an occurrence starting at `start` ends; one that would end past the dates chrono knows
/// ends where it starts.
fn end_of(start: NaiveDateTime, duration: TimeDelta) -> NaiveDateTime {
    start.checked_add_signed(duration).unwrap_or(start)
}

pub(super) fn parse_and_expand_events(
    raw_ical: &str,
    start: NaiveDate,
    end: NaiveDate,
) -> Vec<Event> {
    let (raw_events, tz) = parse_raw_events(raw_ical);
    expand_events(raw_events, &tz, start, end)
}

/// The zone of an occurrence of `master` at `dt` (its wall clock): a VTIMEZONE-only zone's offset on
/// that date (the master's when the zone gives none there), any other zone as the master's.
fn occurrence_tz(master: &RawIcalEvent, tz: &TzResolver, dt: NaiveDateTime) -> ResolvedTz {
    match &master.dtstart_tz {
        ResolvedTz::Fixed { .. } => match tz.resolve(master.dtstart_tzid.as_deref(), dt, false) {
            fixed @ ResolvedTz::Fixed { .. } => fixed,
            _ => master.dtstart_tz.clone(),
        },
        other => other.clone(),
    }
}

/// What an occurrence of `event` counts against MAX_EXPANSION_BYTES: OCCURRENCE_BYTES and its texts
/// and attendees, once for each day of the window (at most `window_days`) it is on.
fn occurrence_weight(event: &RawIcalEvent, window_days: usize) -> usize {
    let texts = event.summary.len()
        + event.description.len()
        + event.location.len()
        + event
            .attendees
            .iter()
            .map(|a| a.cn.len() + a.email.len() + 32)
            .sum::<usize>()
        + event.alarms.len() * 64;
    // whole days, rounded up, and one more: an hour may cross midnight
    let days = ((event.duration.num_seconds().max(0) as u64).div_ceil(86_400) as usize)
        .saturating_add(1)
        .min(window_days);
    (OCCURRENCE_BYTES + texts).saturating_mul(days)
}

fn expand_events(
    raw_events: Vec<RawIcalEvent>,
    tz: &TzResolver,
    start: NaiveDate,
    end: NaiveDate,
) -> Vec<Event> {
    use std::collections::HashMap;

    let mut groups: HashMap<String, Vec<RawIcalEvent>> = HashMap::new();
    for event in raw_events {
        groups.entry(event.uid.clone()).or_default().push(event);
    }

    let mut events = Vec::new();

    for (_, group) in groups {
        let master = group.iter().find(|e| e.recurrence_id.is_none());
        let overrides: Vec<&RawIcalEvent> =
            group.iter().filter(|e| e.recurrence_id.is_some()).collect();

        let Some(master) = master else { continue };

        if master.rrule.is_some() || !master.rdates.is_empty() {
            let recurrence = master.rrule.as_ref().map(|r| parse_rrule_info(r));
            // an occurrence that starts before the window and is still on when it opens is in it too (a
            // multi-day event): the rule is expanded from the master's length (whole days, rounded up) before
            // the window; an override still on when the window opens that started further back (one occurrence
            // made longer, at most a year) is found by expanding the rule around its original start alone (a day
            // either side: its RECURRENCE-ID may be in another zone than the master's wall clock), so a frequent
            // rule's occurrences before the window never take the window's share of the occurrence cap. Those
            // looked back at that end before the window opens are left out below.
            let window_opens = start.and_time(chrono::NaiveTime::MIN);
            let master_days = (master.duration.num_seconds().max(0) as u64).div_ceil(86_400);
            let from = start
                .checked_sub_days(Days::new(master_days.min(366)))
                .unwrap_or(start);
            let year_back = start.checked_sub_days(Days::new(366)).unwrap_or(start);
            let mut expanded: Vec<NaiveDateTime> = Vec::new();
            let mut long_overrides: Vec<NaiveDate> = overrides
                .iter()
                .filter(|o| {
                    o.dtstart < window_opens && end_of(o.dtstart, o.duration) > window_opens
                })
                .filter_map(|o| o.recurrence_id.map(|rid| rid.date()))
                .filter(|d| *d >= year_back && *d <= from)
                .collect();
            long_overrides.sort();
            long_overrides.dedup();
            // the nearest ones: each is an expansion of its own
            let skip = long_overrides.len().saturating_sub(MAX_LONG_OVERRIDES);
            for day in long_overrides.into_iter().skip(skip) {
                let around = expand_recurring(
                    master,
                    tz,
                    day.pred_opt().unwrap_or(day),
                    day.succ_opt().unwrap_or(day),
                );
                // before `from` only: the main expansion has the rest
                for dt in around {
                    if dt.date() < from && !expanded.contains(&dt) {
                        expanded.push(dt);
                    }
                }
            }
            expanded.extend(expand_recurring(master, tz, from, end));
            // each expansion reaches a day further back than asked: an occurrence in both is one
            expanded.sort();
            expanded.dedup();

            let master_dtstart_str = if master.dtstart_is_date {
                format_datetime_with_tz(master.dtstart, &ResolvedTz::Floating)
                    .split('T')
                    .next()
                    .unwrap_or("")
                    .to_string()
            } else {
                format_datetime_with_tz(master.dtstart, &master.dtstart_tz)
            };

            // each override by the instant it replaces, computed once (the first of an instant counts)
            let mut by_instant: HashMap<i64, &RawIcalEvent> = HashMap::new();
            for o in &overrides {
                if let Some(rid) = o.recurrence_id {
                    by_instant
                        .entry(naive_to_utc_timestamp(rid, &o.recurrence_id_tz))
                        .or_insert(o);
                }
            }
            let window_days = (end - start).num_days().max(0) as usize + 1;
            let mut spent = 0usize;

            for dt in expanded {
                let dt_tz = occurrence_tz(master, tz, dt);
                let matched_override = by_instant.get(&naive_to_utc_timestamp(dt, &dt_tz)).copied();

                // the occurrence's original start, which an override keeps as its RECURRENCE-ID: what a save of
                // this occurrence alone names (`original_dtstart`, `original_tz`), wherever an override moved it
                let (recurrence_id, recurrence_tz) = if master.dtstart_is_date {
                    (dt.format("%Y-%m-%d").to_string(), String::new())
                } else {
                    (format_datetime_with_tz(dt, &dt_tz), dt_tz.display_tz())
                };
                // looked back at: only one still on when the window opens (an end is exclusive)
                if dt.date() < start {
                    let ends = match matched_override {
                        Some(o) => end_of(o.dtstart, o.duration),
                        None => end_of(dt, master.duration),
                    };
                    if ends <= window_opens {
                        continue;
                    }
                }
                // an object whose occurrences would multiply its texts past the bound shows its first ones
                let weight = occurrence_weight(matched_override.unwrap_or(master), window_days);
                if spent > 0 && spent.saturating_add(weight) > MAX_EXPANSION_BYTES {
                    break;
                }
                spent = spent.saturating_add(weight);
                let mut occurrence = if let Some(override_event) = matched_override {
                    create_event(
                        &override_event.uid,
                        &override_event.summary,
                        &override_event.description,
                        &override_event.location,
                        override_event.dtstart,
                        override_event.dtstart_is_date,
                        Some(end_of(override_event.dtstart, override_event.duration)),
                        override_event.dtstart_is_date,
                        &override_event.dtstart_tz,
                        true,
                        recurrence.clone(),
                        master_dtstart_str.clone(),
                        override_event.alarms.clone(),
                        override_event.attendees.clone(),
                    )
                } else {
                    create_event(
                        &master.uid,
                        &master.summary,
                        &master.description,
                        &master.location,
                        dt,
                        master.dtstart_is_date,
                        Some(end_of(dt, master.duration)),
                        master.dtstart_is_date,
                        &dt_tz,
                        true,
                        recurrence.clone(),
                        master_dtstart_str.clone(),
                        master.alarms.clone(),
                        master.attendees.clone(),
                    )
                };
                occurrence.recurrence_id = recurrence_id;
                occurrence.recurrence_tz = recurrence_tz;
                let invites = matched_override
                    .filter(|o| !o.organizer.is_empty())
                    .unwrap_or(master);
                occurrence.organizer = invites.organizer.clone();
                occurrence.server_tells = invites.server_tells;
                events.push(occurrence);
            }
        } else {
            let mut event = create_event(
                &master.uid,
                &master.summary,
                &master.description,
                &master.location,
                master.dtstart,
                master.dtstart_is_date,
                Some(end_of(master.dtstart, master.duration)),
                master.dtstart_is_date,
                &master.dtstart_tz,
                false,
                None,
                String::new(),
                master.alarms.clone(),
                master.attendees.clone(),
            );
            event.organizer = master.organizer.clone();
            event.server_tells = master.server_tells;
            events.push(event);
        }
    }

    events
}

/// Append an `RDATE`/`EXDATE` line to a synthetic RRULE-crate input string,
/// using the property's resolved timezone (mirrors the DTSTART handling in
/// `expand_recurring`). `wall` is the master's VTIMEZONE-only zone (its TZID) when the set is
/// expanded in that zone's wall clock: a value is then written as that wall clock.
fn push_date_property_line(
    out: &mut String,
    prop: &str,
    date_property: &DateProperty,
    wall: Option<(&str, &TzResolver)>,
) {
    if let Some((tzid, tz)) = wall {
        let v = &date_property.value;
        let same_zone = date_property.tzid.as_deref() == Some(tzid);
        let line = match parse_dtstart(v) {
            Some(dt) if v.contains('T') => {
                let local = if same_zone || !date_property.resolved.is_anchored() {
                    dt
                } else {
                    // an instant: the zone's wall clock then (the offset looked up at the UTC
                    // time, off only within a few hours of a transition)
                    let utc = chrono::DateTime::from_timestamp(
                        naive_to_utc_timestamp(dt, &date_property.resolved),
                        0,
                    )
                    .map_or(dt, |d| d.naive_utc());
                    match tz.resolve(Some(tzid), utc, false) {
                        ResolvedTz::Fixed { offset, .. } => utc
                            .checked_add_signed(TimeDelta::seconds(i64::from(
                                offset.local_minus_utc(),
                            )))
                            .unwrap_or(utc),
                        _ => utc,
                    }
                };
                format!("{prop}:{}Z\n", local.format("%Y%m%dT%H%M%S"))
            }
            _ => format!("{prop};VALUE=DATE-TIME:{v}\n"),
        };
        out.push_str(&line);
        return;
    }
    match &date_property.resolved {
        ResolvedTz::Named(tz) => {
            out.push_str(&format!(
                "{prop};TZID={}:{}\n",
                tz.name(),
                date_property.value
            ));
        }
        ResolvedTz::Fixed { offset, .. } => {
            let line = parse_dtstart(&date_property.value)
                .map(|dt| fixed_offset_to_utc_naive(dt, *offset))
                .map(|utc_dt| format!("{prop}:{}Z\n", utc_dt.format("%Y%m%dT%H%M%S")))
                .unwrap_or_else(|| format!("{prop};VALUE=DATE-TIME:{}\n", date_property.value));
            out.push_str(&line);
        }
        // UTC and floating both use the synthetic block's internal UTC label
        // (matching the DTSTART line in `expand_recurring`); expansion results
        // are read back as naive wall clock, so the label cancels out.
        ResolvedTz::Utc | ResolvedTz::Floating => {
            let v = &date_property.value;
            if v.contains('T') {
                out.push_str(&format!("{prop}:{}Z\n", v.trim_end_matches('Z')));
            } else {
                out.push_str(&format!("{prop};VALUE=DATE-TIME:{v}\n"));
            }
        }
    }
}

/// The occurrences of `master` from `start` to `end` (at most MAX_OCCURRENCES). DTSTART is first moved
/// forward to the window (`fast_forward`) and the walk to it is bounded (WALK_BUDGET); a set the
/// crate refuses or panics on is the event once, at its DTSTART.
///
/// A VTIMEZONE-only zone (`ResolvedTz::Fixed`) is expanded in its wall clock, as floating time is: the
/// rule, BYDAY and the window see the zone's local dates, and each occurrence gets the offset of its
/// own date afterwards (`occurrence_tz`).
fn expand_recurring(
    master: &RawIcalEvent,
    tz: &TzResolver,
    start: NaiveDate,
    end: NaiveDate,
) -> Vec<NaiveDateTime> {
    let (Some(from), Some(to)) = (
        start
            .checked_sub_days(Days::new(1))
            .and_then(|d| d.and_hms_opt(0, 0, 0)),
        end.checked_add_days(Days::new(1))
            .and_then(|d| d.and_hms_opt(23, 59, 59)),
    ) else {
        return vec![];
    };
    // a day's margin more for the offset between the event's zone and the window's UTC
    let dtstart = match (&master.rrule, from.checked_sub_days(Days::new(1))) {
        (Some(rule), Some(target)) => fast_forward(master.dtstart, rule, target),
        _ => master.dtstart,
    };

    let mut rrule_str = String::new();

    if master.dtstart_is_date {
        rrule_str.push_str(&format!(
            "DTSTART;VALUE=DATE:{}\n",
            dtstart.format("%Y%m%d")
        ));
    } else {
        match &master.dtstart_tz {
            ResolvedTz::Named(tz) => {
                rrule_str.push_str(&format!(
                    "DTSTART;TZID={}:{}\n",
                    tz.name(),
                    dtstart.format("%Y%m%dT%H%M%S")
                ));
            }
            // the wall clock, labelled UTC as floating time is (read back as naive wall clock)
            ResolvedTz::Fixed { .. } | ResolvedTz::Utc | ResolvedTz::Floating => {
                rrule_str.push_str(&format!("DTSTART:{}Z\n", dtstart.format("%Y%m%dT%H%M%S")));
            }
        }
    }

    if let Some(ref rrule) = master.rrule {
        rrule_str.push_str(&format!("RRULE:{rrule}\n"));
    }

    let wall = match (&master.dtstart_tz, master.dtstart_tzid.as_deref()) {
        (ResolvedTz::Fixed { .. }, Some(tzid)) if !master.dtstart_is_date => Some((tzid, tz)),
        _ => None,
    };
    for rdate in &master.rdates {
        push_date_property_line(&mut rrule_str, "RDATE", rdate, wall);
    }

    for exdate in &master.exdates {
        push_date_property_line(&mut rrule_str, "EXDATE", exdate, wall);
    }

    let utc = |dt: NaiveDateTime| rrule::Tz::UTC.from_utc_datetime(&dt);
    let in_window = |dt: &chrono::DateTime<rrule::Tz>| {
        let date = dt.naive_local().date();
        date >= start && date <= end
    };
    match occurrences_between(&rrule_str, utc(from), utc(to), in_window) {
        Some(dates) => dates.into_iter().map(|dt| dt.naive_local()).collect(),
        None => vec![master.dtstart],
    }
}

fn format_datetime_with_tz(dt: NaiveDateTime, tz: &ResolvedTz) -> String {
    match tz {
        ResolvedTz::Named(tz) => match tz.from_local_datetime(&dt) {
            chrono::LocalResult::Single(local_dt) => {
                local_dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
            }
            chrono::LocalResult::Ambiguous(local_dt, _) => {
                local_dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
            }
            chrono::LocalResult::None => {
                format!("{}Z", dt.format("%Y-%m-%dT%H:%M:%S"))
            }
        },
        ResolvedTz::Fixed { offset, .. } => match offset.from_local_datetime(&dt) {
            chrono::LocalResult::Single(local_dt) => {
                local_dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
            }
            chrono::LocalResult::Ambiguous(local_dt, _) => {
                local_dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
            }
            chrono::LocalResult::None => {
                format!("{}Z", dt.format("%Y-%m-%dT%H:%M:%S"))
            }
        },
        ResolvedTz::Utc => format!("{}Z", dt.format("%Y-%m-%dT%H:%M:%S")),
        // Floating time keeps its naive form — no offset suffix — so the
        // frontend renders the wall clock in the viewer's local timezone.
        ResolvedTz::Floating => dt.format("%Y-%m-%dT%H:%M:%S").to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn create_event(
    uid: &str,
    summary: &str,
    description: &str,
    location: &str,
    dtstart: NaiveDateTime,
    dtstart_is_date: bool,
    dtend: Option<NaiveDateTime>,
    dtend_is_date: bool,
    tz: &ResolvedTz,
    is_recurring: bool,
    recurrence: Option<RecurrenceInfo>,
    master_dtstart: String,
    alarms: Vec<Alarm>,
    attendees: Vec<Attendee>,
) -> Event {
    let dtstart_str = if dtstart_is_date {
        dtstart.format("%Y-%m-%d").to_string()
    } else {
        format_datetime_with_tz(dtstart, tz)
    };

    let date = dtstart.date();
    let start_time = if dtstart_is_date {
        None
    } else {
        Some(dtstart.format("%H:%M").to_string())
    };

    let (dtend_str, end_time) = match dtend {
        Some(dt) => {
            let s = if dtend_is_date {
                dt.format("%Y-%m-%d").to_string()
            } else {
                format_datetime_with_tz(dt, tz)
            };
            let et = if dtend_is_date {
                None
            } else {
                Some(dt.format("%H:%M").to_string())
            };
            (Some(s), et)
        }
        None => (None, None),
    };

    let anchored_ts = |dt: NaiveDateTime, is_date: bool| {
        (!is_date && tz.is_anchored()).then(|| naive_to_utc_timestamp(dt, tz))
    };

    Event {
        uid: uid.to_string(),
        summary: summary.to_string(),
        description: description.to_string(),
        location: location.to_string(),
        dtstart: dtstart_str,
        dtend: dtend_str,
        date,
        start_time,
        end_time,
        start_ts: anchored_ts(dtstart, dtstart_is_date),
        end_ts: dtend.and_then(|dt| anchored_ts(dt, dtend_is_date)),
        is_all_day: dtstart_is_date,
        tz: tz.display_tz(),
        is_recurring,
        recurrence,
        master_dtstart,
        recurrence_id: String::new(),
        recurrence_tz: String::new(),
        alarms,
        attendees,
        organizer: String::new(),
        server_tells: false,
    }
}

pub(super) fn parse_rrule_info(rrule_str: &str) -> RecurrenceInfo {
    let mut info = RecurrenceInfo {
        freq: String::new(),
        interval: 1,
        until: None,
        count: None,
        by_day: Vec::new(),
        by_month_day: Vec::new(),
        by_month: Vec::new(),
        by_set_pos: Vec::new(),
    };

    for part in rrule_str.split(';') {
        let part = part.trim();
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        match key {
            "FREQ" => info.freq = val.to_string(),
            "INTERVAL" => info.interval = val.parse().unwrap_or(1),
            "UNTIL" => {
                let s = val.trim_end_matches('Z');
                let formatted = if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%S") {
                    dt.format("%Y-%m-%d %H:%M:%S").to_string()
                } else if let Ok(d) = NaiveDate::parse_from_str(s, "%Y%m%d") {
                    d.format("%Y-%m-%d").to_string()
                } else {
                    val.to_string()
                };
                info.until = Some(formatted);
            }
            "COUNT" => info.count = val.parse().ok(),
            "BYDAY" => {
                info.by_day = val.split(',').map(|s| s.trim().to_string()).collect();
            }
            "BYMONTHDAY" => {
                info.by_month_day = val
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
            }
            "BYMONTH" => {
                info.by_month = val
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
            }
            "BYSETPOS" => {
                info.by_set_pos = val
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
            }
            _ => {}
        }
    }

    info
}

/// A calendar user's address without its `mailto:` (`MAILTO:` too, as Outlook writes it).
pub(super) fn without_mailto(raw: &str) -> &str {
    match raw.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("mailto:") => &raw[7..],
        _ => raw,
    }
}

pub(super) fn naive_to_utc_timestamp(dt: NaiveDateTime, tz: &ResolvedTz) -> i64 {
    match tz {
        ResolvedTz::Named(tz) => match tz.from_local_datetime(&dt) {
            chrono::LocalResult::Single(local_dt) => local_dt.timestamp(),
            chrono::LocalResult::Ambiguous(local_dt, _) => local_dt.timestamp(),
            chrono::LocalResult::None => dt.and_utc().timestamp(),
        },
        ResolvedTz::Fixed { offset, .. } => match offset.from_local_datetime(&dt) {
            chrono::LocalResult::Single(local_dt) => local_dt.timestamp(),
            chrono::LocalResult::Ambiguous(local_dt, _) => local_dt.timestamp(),
            chrono::LocalResult::None => dt.and_utc().timestamp(),
        },
        // Floating has no true instant; labeling it UTC keeps RECURRENCE-ID
        // matching self-consistent.
        ResolvedTz::Utc | ResolvedTz::Floating => dt.and_utc().timestamp(),
    }
}

pub(super) fn parse_dtstart(raw: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%S")
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%SZ").ok())
        .or_else(|| {
            NaiveDate::parse_from_str(raw, "%Y%m%d")
                .ok()
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap())
        })
}

/// The day an object's first VEVENT begins on (its master's, when that comes first).
pub(crate) fn first_day(raw_ical: &str) -> Option<NaiveDate> {
    parse_raw_events(raw_ical)
        .0
        .first()
        .map(|e| e.dtstart.date())
}

pub fn preview_events_from_raw_ical(raw_ical: &str) -> Vec<Event> {
    parse_raw_events(raw_ical)
        .0
        .into_iter()
        .filter(|raw| raw.recurrence_id.is_none())
        .map(|raw| {
            let recurrence = raw.rrule.as_ref().map(|r| parse_rrule_info(r));
            create_event(
                &raw.uid,
                &raw.summary,
                &raw.description,
                &raw.location,
                raw.dtstart,
                raw.dtstart_is_date,
                Some(end_of(raw.dtstart, raw.duration)),
                raw.dtstart_is_date,
                &raw.dtstart_tz,
                raw.rrule.is_some() || !raw.rdates.is_empty(),
                recurrence,
                String::new(),
                raw.alarms,
                raw.attendees,
            )
        })
        .collect()
}

pub(super) fn extract_events_with_hrefs(
    xml: &str,
    base_url: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut reader = Reader::from_str(xml);

    let mut results = Vec::new();
    let mut in_response = false;
    let mut in_href = false;
    let mut in_etag = false;
    let mut in_calendar_data = false;
    let mut current_href = String::new();
    let mut current_etag = String::new();
    let mut current_ical = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "response" => {
                        in_response = true;
                        current_href.clear();
                        current_etag.clear();
                        current_ical.clear();
                    }
                    "href" if in_response => in_href = true,
                    "getetag" => in_etag = true,
                    "calendar-data" => {
                        in_calendar_data = true;
                        current_ical.clear();
                    }
                    _ => {}
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content();
                if in_calendar_data {
                    current_ical.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                }
            }
            XmlEvent::GeneralRef(r) => {
                let text = resolve_ref(&r);
                if in_calendar_data {
                    current_ical.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                }
            }
            XmlEvent::End(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "href" => in_href = false,
                    "getetag" => in_etag = false,
                    "calendar-data" => in_calendar_data = false,
                    "response" => {
                        let href = (!current_href.is_empty())
                            .then(|| super::pin::resolve_href(base_url, current_href.trim()))
                            .flatten();
                        if let Some(href) = href.filter(|_| !current_ical.is_empty()) {
                            results.push((
                                href,
                                current_etag.trim().trim_matches('"').to_string(),
                                current_ical.trim().to_string(),
                            ));
                        }
                        in_response = false;
                    }
                    _ => {}
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(results)
}

pub(super) fn extract_sync_result(xml: &str, base_url: &str) -> anyhow::Result<SyncResult> {
    let mut reader = Reader::from_str(xml);

    let mut new_token = String::new();
    let mut changed = Vec::new();
    let mut deleted = Vec::new();

    let mut depth: usize = 0;
    let mut in_response = false;
    let mut in_sync_token_top = false;
    let mut in_href = false;
    let mut in_etag = false;
    let mut in_calendar_data = false;
    let mut in_status = false;

    let mut current_href = String::new();
    let mut current_etag = String::new();
    let mut current_ical = String::new();
    let mut current_status = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                depth += 1;
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "sync-token" if depth == 2 => in_sync_token_top = true,
                    "response" => {
                        in_response = true;
                        current_href.clear();
                        current_etag.clear();
                        current_ical.clear();
                        current_status.clear();
                    }
                    "href" if in_response => in_href = true,
                    "getetag" => in_etag = true,
                    "calendar-data" => {
                        in_calendar_data = true;
                        current_ical.clear();
                    }
                    "status" => in_status = true,
                    _ => {}
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content();
                if in_sync_token_top {
                    new_token.push_str(&text);
                } else if in_calendar_data {
                    current_ical.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                } else if in_status {
                    current_status.push_str(&text);
                }
            }
            XmlEvent::GeneralRef(r) => {
                let text = resolve_ref(&r);
                if in_sync_token_top {
                    new_token.push_str(&text);
                } else if in_calendar_data {
                    current_ical.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                } else if in_status {
                    current_status.push_str(&text);
                }
            }
            XmlEvent::End(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "sync-token" => in_sync_token_top = false,
                    "href" => in_href = false,
                    "getetag" => in_etag = false,
                    "calendar-data" => in_calendar_data = false,
                    "status" => in_status = false,
                    "response" => {
                        match super::pin::resolve_href(base_url, current_href.trim()) {
                            Some(href) if current_status.contains("404") => deleted.push(href),
                            Some(href) if !current_ical.is_empty() => changed.push((
                                href,
                                current_etag.trim().trim_matches('"').to_string(),
                                current_ical.trim().to_string(),
                            )),
                            _ => {}
                        }
                        in_response = false;
                    }
                    _ => {}
                }
                depth = depth.saturating_sub(1);
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(SyncResult {
        new_token: new_token.trim().to_string(),
        changed,
        deleted,
    })
}

pub(crate) fn extract_ctag_and_token(xml: &str) -> (Option<String>, Option<String>) {
    let mut reader = Reader::from_str(xml);

    let mut ctag: Option<String> = None;
    let mut sync_token: Option<String> = None;
    let mut in_ctag = false;
    let mut in_token = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "getctag" => in_ctag = true,
                    "sync-token" => in_token = true,
                    _ => {}
                }
            }
            Ok(XmlEvent::Text(e)) => {
                let text = e.xml10_content();
                let text = text.trim().to_string();
                if !text.is_empty() {
                    if in_ctag {
                        ctag = Some(text);
                    } else if in_token {
                        sync_token = Some(text);
                    }
                }
            }
            Ok(XmlEvent::End(e)) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "getctag" => in_ctag = false,
                    "sync-token" => in_token = false,
                    _ => {}
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (ctag, sync_token)
}

/// Parse the expiry from a WebDAV push SUBSCRIBE response.
pub(super) fn extract_push_expiry(xml: &str) -> Option<i64> {
    let mut reader = Reader::from_str(xml);

    let mut in_expires = false;
    let mut expires_text = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(XmlEvent::Start(e)) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                if local == "expires" {
                    in_expires = true;
                    expires_text.clear();
                }
            }
            Ok(XmlEvent::Text(e)) => {
                if in_expires {
                    expires_text.push_str(&e.xml10_content());
                }
            }
            Ok(XmlEvent::GeneralRef(r)) => {
                if in_expires {
                    expires_text.push_str(&resolve_ref(&r));
                }
            }
            Ok(XmlEvent::End(e)) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                if local == "expires" {
                    in_expires = false;
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            _ => {}
        }
    }

    let text = expires_text.trim();
    if text.is_empty() {
        return None;
    }

    let now = Utc::now().timestamp();

    if text.starts_with('P') {
        let seconds = parse_iso_duration_secs(text)?;
        return now.checked_add(seconds);
    }

    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.timestamp());
    }

    if let Ok(dt) = chrono::DateTime::parse_from_str(text, "%a, %d %b %Y %H:%M:%S GMT") {
        return Some(dt.timestamp());
    }

    None
}

fn parse_iso_duration_secs(s: &str) -> Option<i64> {
    let s = s.strip_prefix('P')?;
    let (date_part, time_part) = if let Some(t) = s.split_once('T') {
        (t.0, t.1)
    } else {
        (s, "")
    };

    let mut total: i64 = 0;

    let mut rest = date_part;
    if let Some(pos) = rest.find('D') {
        let days: i64 = rest[..pos].parse().ok()?;
        total = total.checked_add(days.checked_mul(86400)?)?;
        rest = &rest[pos + 1..];
    }
    let _ = rest;

    let mut rest = time_part;
    if let Some(pos) = rest.find('H') {
        let hours: i64 = rest[..pos].parse().ok()?;
        total = total.checked_add(hours.checked_mul(3600)?)?;
        rest = &rest[pos + 1..];
    }
    if let Some(pos) = rest.find('M') {
        let mins: i64 = rest[..pos].parse().ok()?;
        total = total.checked_add(mins.checked_mul(60)?)?;
        rest = &rest[pos + 1..];
    }
    if let Some(pos) = rest.find('S') {
        let secs: i64 = rest[..pos].parse().ok()?;
        total = total.checked_add(secs)?;
    }

    if total > 0 { Some(total) } else { None }
}

#[cfg(test)]
mod tz_resolution_tests {
    use super::*;

    fn preview_one(ical: &str) -> Event {
        preview_events_from_raw_ical(ical)
            .into_iter()
            .next()
            .expect("expected at least one previewed event")
    }

    #[test]
    fn direct_iana_tzid_is_unaffected() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:direct-iana\r\n\
DTSTART;TZID=America/New_York:20260115T090000\r\n\
DTEND;TZID=America/New_York:20260115T100000\r\n\
SUMMARY:Winter Meeting\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "America/New_York");
        assert!(event.dtstart.starts_with("2026-01-15T09:00:00-05:00"));
    }

    /// Who invited is read of every occurrence; an event nobody invites to names no one.
    #[test]
    fn the_organizer_is_read() {
        let of = |line: &str| {
            let ical = format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:o\r\nDTSTART:20260115T090000Z\r\n\
                 DTEND:20260115T100000Z\r\nRRULE:FREQ=DAILY;COUNT=2\r\n{line}SUMMARY:S\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            let day = |d| NaiveDate::from_ymd_opt(2026, 1, d).unwrap();
            let events = parse_and_expand_events(&ical, day(15), day(17));
            events.into_iter().map(|e| e.organizer).collect::<Vec<_>>()
        };
        assert_eq!(
            of("ORGANIZER;CN=\"A: B\":MAILTO:ann@x.org\r\n"),
            ["ann@x.org", "ann@x.org"]
        );
        assert_eq!(of(""), ["", ""]);
    }

    #[test]
    fn windows_tzid_without_vtimezone_resolves_via_table() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:windows-name\r\n\
DTSTART;TZID=Eastern Standard Time:20260715T090000\r\n\
DTEND;TZID=Eastern Standard Time:20260715T100000\r\n\
SUMMARY:Summer Meeting\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "America/New_York");
        // July is EDT (UTC-4), proving DST is correctly derived once
        // resolved to the real IANA zone, not just a raw offset guess.
        assert!(event.dtstart.starts_with("2026-07-15T09:00:00-04:00"));
    }

    #[test]
    fn windows_table_is_tried_before_embedded_vtimezone() {
        // Deliberately wrong VTIMEZONE offset (+09:00) attached to a
        // TZID that the Windows-name table already resolves correctly
        // (-05:00 in January). The table lookup must win.
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VTIMEZONE\r\n\
TZID:Eastern Standard Time\r\n\
BEGIN:STANDARD\r\n\
DTSTART:19700101T000000\r\n\
TZOFFSETFROM:+0900\r\n\
TZOFFSETTO:+0900\r\n\
TZNAME:BOGUS\r\n\
END:STANDARD\r\n\
END:VTIMEZONE\r\n\
BEGIN:VEVENT\r\n\
UID:ordering\r\n\
DTSTART;TZID=Eastern Standard Time:20260115T090000\r\n\
SUMMARY:Ordering Test\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "America/New_York");
        assert!(event.dtstart.starts_with("2026-01-15T09:00:00-05:00"));
    }

    #[test]
    fn custom_tzid_falls_back_to_embedded_vtimezone_fixed_offset() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VTIMEZONE\r\n\
TZID:Custom Zone\r\n\
BEGIN:STANDARD\r\n\
DTSTART:19700101T000000\r\n\
TZOFFSETFROM:-0300\r\n\
TZOFFSETTO:-0300\r\n\
TZNAME:CUSTOM\r\n\
END:STANDARD\r\n\
END:VTIMEZONE\r\n\
BEGIN:VEVENT\r\n\
UID:custom-zone\r\n\
DTSTART;TZID=Custom Zone:20260115T120000\r\n\
SUMMARY:Custom Zone Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "Custom Zone");
        assert!(event.dtstart.starts_with("2026-01-15T12:00:00-03:00"));
    }

    #[test]
    fn embedded_vtimezone_dst_transitions_are_resolved_per_date() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VTIMEZONE\r\n\
TZID:My/Custom\r\n\
BEGIN:STANDARD\r\n\
DTSTART:20071104T020000\r\n\
TZOFFSETFROM:-0400\r\n\
TZOFFSETTO:-0500\r\n\
TZNAME:CST\r\n\
RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\n\
END:STANDARD\r\n\
BEGIN:DAYLIGHT\r\n\
DTSTART:20070311T020000\r\n\
TZOFFSETFROM:-0500\r\n\
TZOFFSETTO:-0400\r\n\
TZNAME:CDT\r\n\
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\n\
END:DAYLIGHT\r\n\
END:VTIMEZONE\r\n\
BEGIN:VEVENT\r\n\
UID:summer\r\n\
DTSTART;TZID=My/Custom:20260715T090000\r\n\
SUMMARY:Summer\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:winter\r\n\
DTSTART;TZID=My/Custom:20260115T090000\r\n\
SUMMARY:Winter\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let events = preview_events_from_raw_ical(ical);
        assert_eq!(events.len(), 2);
        let summer = events.iter().find(|e| e.uid == "summer").unwrap();
        let winter = events.iter().find(|e| e.uid == "winter").unwrap();
        assert_eq!(summer.tz, "My/Custom");
        assert!(summer.dtstart.starts_with("2026-07-15T09:00:00-04:00"));
        assert!(winter.dtstart.starts_with("2026-01-15T09:00:00-05:00"));
    }

    /// A zone known only by its VTIMEZONE (+01:00 in winter, +02:00 in summer, EU rules).
    const CUSTOM_ZONE: &str = "BEGIN:VTIMEZONE\r\n\
TZID:Custom/Zone\r\n\
BEGIN:STANDARD\r\n\
DTSTART:19701025T030000\r\n\
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n\
TZOFFSETFROM:+0200\r\n\
TZOFFSETTO:+0100\r\n\
END:STANDARD\r\n\
BEGIN:DAYLIGHT\r\n\
DTSTART:19700329T020000\r\n\
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\n\
TZOFFSETFROM:+0100\r\n\
TZOFFSETTO:+0200\r\n\
END:DAYLIGHT\r\n\
END:VTIMEZONE\r\n";

    fn starts(events: &[Event]) -> Vec<(String, String)> {
        events
            .iter()
            .map(|e| (e.summary.clone(), e.dtstart.clone()))
            .collect()
    }

    fn ts(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    /// A rule in a VTIMEZONE-only zone recurs in that zone's wall clock, each occurrence with the
    /// offset in effect on its date; overrides, EXDATE and RDATE match in that zone.
    #[test]
    fn recurring_event_in_embedded_vtimezone_keeps_its_wall_clock() {
        let ical = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{CUSTOM_ZONE}\
BEGIN:VEVENT\r\n\
UID:weekly\r\n\
SUMMARY:Weekly\r\n\
DTSTART;TZID=Custom/Zone:20260105T090000\r\n\
DTEND;TZID=Custom/Zone:20260105T100000\r\n\
RRULE:FREQ=WEEKLY\r\n\
EXDATE;TZID=Custom/Zone:20260126T090000\r\n\
EXDATE:20260608T070000Z\r\n\
RDATE;TZID=Custom/Zone:20260707T090000\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:weekly\r\n\
SUMMARY:Moved\r\n\
RECURRENCE-ID;TZID=Custom/Zone:20260112T090000\r\n\
DTSTART;TZID=Custom/Zone:20260112T110000\r\n\
DTEND;TZID=Custom/Zone:20260112T120000\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n"
        );
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 7, 31).unwrap();
        let events = parse_and_expand_events(&ical, start, end);
        let on = |date: &str| -> Vec<&Event> {
            events
                .iter()
                .filter(|e| e.date.to_string() == date)
                .collect()
        };

        let winter = on("2026-01-19");
        assert_eq!(winter.len(), 1, "{:?}", starts(&events));
        assert_eq!(winter[0].dtstart, "2026-01-19T09:00:00+01:00");
        assert_eq!(
            winter[0].dtend.as_deref(),
            Some("2026-01-19T10:00:00+01:00")
        );
        assert_eq!(winter[0].start_ts, Some(ts("2026-01-19T08:00:00Z")));
        assert_eq!(winter[0].tz, "Custom/Zone");

        let summer = on("2026-07-13");
        assert_eq!(summer.len(), 1);
        assert_eq!(summer[0].dtstart, "2026-07-13T09:00:00+02:00");
        assert_eq!(summer[0].start_ts, Some(ts("2026-07-13T07:00:00Z")));

        // the override replaces its occurrence
        let moved = on("2026-01-12");
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].summary, "Moved");
        assert_eq!(moved[0].dtstart, "2026-01-12T11:00:00+01:00");

        // EXDATE removes one, RDATE adds one (a Tuesday in summer time)
        assert!(on("2026-01-26").is_empty());
        // an EXDATE in UTC: 07:00Z is 09:00 summer time
        assert!(on("2026-06-08").is_empty());
        let extra = on("2026-07-07");
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].dtstart, "2026-07-07T09:00:00+02:00");

        // every other occurrence is a Monday at 09:00 local
        for e in events.iter().filter(|e| e.date.to_string() != "2026-07-07") {
            assert_eq!(e.date.weekday(), chrono::Weekday::Mon, "{}", e.dtstart);
            assert_eq!(
                e.start_time.as_deref(),
                Some(if e.summary == "Moved" {
                    "11:00"
                } else {
                    "09:00"
                })
            );
        }
        // 30 Mondays from Jan 5 to Jul 27, less the EXDATEs, plus the RDATE
        assert_eq!(events.len(), 29);
    }

    /// BYDAY and the window are the zone's local dates: 00:30 on a Monday stays on Monday.
    #[test]
    fn byday_in_embedded_vtimezone_is_the_local_weekday() {
        let ical = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{CUSTOM_ZONE}\
BEGIN:VEVENT\r\n\
UID:late\r\n\
SUMMARY:Late\r\n\
DTSTART;TZID=Custom/Zone:20260105T003000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n"
        );
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        let events = parse_and_expand_events(&ical, start, end);
        let mut dates: Vec<String> = events.iter().map(|e| e.date.to_string()).collect();
        dates.sort();
        assert_eq!(
            dates,
            ["2026-01-05", "2026-01-12", "2026-01-19", "2026-01-26"],
            "{:?}",
            starts(&events)
        );
        for e in &events {
            assert_eq!(e.start_time.as_deref(), Some("00:30"));
            assert!(e.dtstart.ends_with("T00:30:00+01:00"), "{}", e.dtstart);
        }
    }

    #[test]
    fn recurring_event_with_windows_tzid_does_not_collapse() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:weekly\r\n\
DTSTART;TZID=Romance Standard Time:20260302T140000\r\n\
DTEND;TZID=Romance Standard Time:20260302T150000\r\n\
RRULE:FREQ=WEEKLY;COUNT=5\r\n\
SUMMARY:Weekly Meeting\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 4, 30).unwrap();
        let events = parse_and_expand_events(ical, start, end);

        assert_eq!(events.len(), 5);
        assert_eq!(events[0].tz, "Europe/Paris");
    }

    #[test]
    fn an_occurrence_that_began_before_the_window_is_in_it() {
        // a three-day all-day event every week, from Saturday to Monday
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:weekend\r\n\
DTSTART;VALUE=DATE:20261107\r\n\
DTEND;VALUE=DATE:20261110\r\n\
RRULE:FREQ=WEEKLY\r\n\
SUMMARY:Away\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        // Monday 16 to Sunday 22: the weekend from the 14th is still on on the 16th
        let start = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        let starts: Vec<String> = parse_and_expand_events(ical, start, end)
            .into_iter()
            .map(|e| e.dtstart)
            .collect();
        assert!(starts.contains(&"2026-11-14".to_string()), "{starts:?}");
        assert!(starts.contains(&"2026-11-21".to_string()), "{starts:?}");
    }

    #[test]
    fn an_occurrence_an_override_lengthened_is_in_the_window_it_runs_into() {
        // a one-day event every Saturday; the one of the 14th runs to Monday the 16th
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:sat\r\n\
DTSTART;VALUE=DATE:20261107\r\n\
DTEND;VALUE=DATE:20261108\r\n\
RRULE:FREQ=WEEKLY\r\n\
SUMMARY:Market\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:sat\r\n\
RECURRENCE-ID;VALUE=DATE:20261114\r\n\
DTSTART;VALUE=DATE:20261114\r\n\
DTEND;VALUE=DATE:20261117\r\n\
SUMMARY:Market weekend\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let start = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        let events = parse_and_expand_events(ical, start, end);
        assert!(
            events.iter().any(|e| e.summary == "Market weekend"),
            "{:?}",
            events.iter().map(|e| &e.dtstart).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_long_override_far_back_does_not_take_the_windows_occurrences() {
        // hourly since January; the occurrence of May 1st, 09:00 runs until November 20th
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:hourly\r\n\
DTSTART:20260101T000000\r\n\
DTEND:20260101T001500\r\n\
RRULE:FREQ=HOURLY\r\n\
SUMMARY:Ping\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:hourly\r\n\
RECURRENCE-ID:20260501T090000\r\n\
DTSTART:20260501T090000\r\n\
DTEND:20261120T090000\r\n\
SUMMARY:Long ping\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let start = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
        let events = parse_and_expand_events(ical, start, end);
        assert!(events.iter().any(|e| e.summary == "Long ping"));
        // every hour of the three days, once
        let pings: Vec<&String> = events
            .iter()
            .filter(|e| e.summary == "Ping")
            .map(|e| &e.dtstart)
            .collect();
        assert_eq!(pings.len(), 72, "{:?}", pings.first());
        assert_eq!(pings[0], "2026-11-16T00:00:00");
    }

    #[test]
    fn an_occurrence_keeps_its_original_start_once_an_override_moved_it() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:weekly\r\n\
DTSTART;TZID=Europe/Berlin:20261102T100000\r\n\
DTEND;TZID=Europe/Berlin:20261102T110000\r\n\
RRULE:FREQ=WEEKLY;COUNT=3\r\n\
SUMMARY:Groceries\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:weekly\r\n\
RECURRENCE-ID;TZID=Europe/Berlin:20261109T100000\r\n\
DTSTART;TZID=Europe/Berlin:20261111T100000\r\n\
DTEND;TZID=Europe/Berlin:20261111T110000\r\n\
SUMMARY:Groceries\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let start = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let events = parse_and_expand_events(ical, start, end);
        let got: Vec<(&str, &str, &str)> = events
            .iter()
            .map(|e| {
                (
                    e.dtstart.as_str(),
                    e.recurrence_id.as_str(),
                    e.recurrence_tz.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    "2026-11-02T10:00:00+01:00",
                    "2026-11-02T10:00:00+01:00",
                    "Europe/Berlin"
                ),
                // moved to Wednesday: still named by its Monday
                (
                    "2026-11-11T10:00:00+01:00",
                    "2026-11-09T10:00:00+01:00",
                    "Europe/Berlin"
                ),
                (
                    "2026-11-16T10:00:00+01:00",
                    "2026-11-16T10:00:00+01:00",
                    "Europe/Berlin"
                ),
            ]
        );
        // an event that does not recur names nothing
        let single = parse_and_expand_events(
            &ical
                .replace("RRULE:FREQ=WEEKLY;COUNT=3\r\n", "")
                .replace("UID:weekly\r\nRECURRENCE-ID", "UID:other\r\nX-RID"),
            start,
            end,
        );
        assert!(single.iter().all(|e| e.recurrence_id.is_empty()));
    }

    #[test]
    fn floating_time_stays_floating() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:floating\r\n\
DTSTART:20260115T090000\r\n\
DTEND:20260115T100000\r\n\
SUMMARY:Floating Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "");
        assert_eq!(event.dtstart, "2026-01-15T09:00:00");
        assert_eq!(event.dtend.as_deref(), Some("2026-01-15T10:00:00"));
    }

    #[test]
    fn utc_z_value_reported_as_utc() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:utc-z\r\n\
DTSTART:20260115T090000Z\r\n\
DTEND:20260115T100000Z\r\n\
SUMMARY:UTC Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "UTC");
        assert_eq!(event.dtstart, "2026-01-15T09:00:00Z");
        assert_eq!(event.dtend.as_deref(), Some("2026-01-15T10:00:00Z"));
    }

    #[test]
    fn unresolvable_tzid_falls_back_to_floating() {
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:nonsense-zone\r\n\
DTSTART;TZID=Nonsense/Zone:20260115T090000\r\n\
SUMMARY:Unknown Zone Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert_eq!(event.tz, "");
        // Wall clock is preserved instead of being shifted via a UTC relabel.
        assert_eq!(event.dtstart, "2026-01-15T09:00:00");
    }

    #[test]
    fn dtend_with_different_tzid_uses_instant_duration() {
        // Berlin 09:00 to New York 06:00 is a 3-hour event; the displayed
        // dtend stays in DTSTART's zone.
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:cross-tzid\r\n\
DTSTART;TZID=Europe/Berlin:20260115T090000\r\n\
DTEND;TZID=America/New_York:20260115T060000\r\n\
SUMMARY:Cross Zone Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert!(event.dtstart.starts_with("2026-01-15T09:00:00+01:00"));
        assert_eq!(event.dtend.as_deref(), Some("2026-01-15T12:00:00+01:00"));
    }

    #[test]
    fn dtend_utc_with_zoned_dtstart() {
        // New York 09:00 (14:00Z) to 15:00Z is a one-hour event.
        let ical = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:zoned-start-utc-end\r\n\
DTSTART;TZID=America/New_York:20260115T090000\r\n\
DTEND:20260115T150000Z\r\n\
SUMMARY:Mixed Form Event\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

        let event = preview_one(ical);
        assert!(event.dtstart.starts_with("2026-01-15T09:00:00-05:00"));
        assert_eq!(event.dtend.as_deref(), Some("2026-01-15T10:00:00-05:00"));
    }
}

#[cfg(test)]
mod xml_entity_tests {
    use super::*;

    // quick-xml 0.42 reports entity references as separate events; make sure the
    // DAV parsers still reassemble text values that contain `&amp;` etc.

    #[test]
    fn extract_hrefs_reassembles_entities_in_href() {
        let xml = r#"<multistatus xmlns="DAV:">
            <response>
                <href>/calendars/user/a&amp;b/</href>
            </response>
        </multistatus>"#;
        let hrefs = extract_hrefs(xml, "response").unwrap();
        assert_eq!(hrefs, vec!["/calendars/user/a&b/"]);
    }

    #[test]
    fn extract_text_prop_reassembles_entities() {
        let xml = r#"<multistatus xmlns="DAV:">
            <prop><displayname>Rock &amp; Roll &#128512;</displayname></prop>
        </multistatus>"#;
        assert_eq!(
            extract_text_prop(xml, "displayname").as_deref(),
            Some("Rock & Roll 😀")
        );
    }

    #[test]
    fn extract_events_with_hrefs_parses_calendar_data_report() {
        let xml = "<multistatus xmlns=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">\
            <response>\
                <href>/cal/work/evt1.ics</href>\
                <propstat><prop>\
                    <getetag>\"abc&amp;123\"</getetag>\
                    <c:calendar-data>\n\
BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:evt1\r\nEND:VEVENT\r\nEND:VCALENDAR\n\
                    </c:calendar-data>\
                </prop></propstat>\
            </response>\
        </multistatus>";
        let out = extract_events_with_hrefs(xml, "https://dav.example.com/").unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "https://dav.example.com/cal/work/evt1.ics");
        assert_eq!(out[0].1, "abc&123");
        assert!(out[0].2.starts_with("BEGIN:VCALENDAR"));
        assert!(out[0].2.ends_with("END:VCALENDAR"));
    }

    #[test]
    fn parse_all_calendars_keeps_entity_in_displayname() {
        let xml = r#"<multistatus xmlns="DAV:">
            <response>
                <href>/cal/work/</href>
                <propstat><prop>
                    <displayname>Me &amp; Work</displayname>
                </prop></propstat>
            </response>
        </multistatus>"#;
        let cals = parse_all_calendars(xml, "https://dav.example.com/cal/").unwrap();
        assert_eq!(cals.len(), 1);
        assert_eq!(cals[0].name, "Me & Work");
    }
}

/// A set's occurrences from `from` to `to` (naive UTC), as the expansion walks them.
#[cfg(test)]
pub(super) fn occurrences_for_tests(
    text: &str,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Option<Vec<NaiveDateTime>> {
    let utc = |dt: NaiveDateTime| rrule::Tz::UTC.from_utc_datetime(&dt);
    occurrences_between(text, utc(from), utc(to), |_| true)
        .map(|v| v.into_iter().map(|d| d.naive_utc()).collect())
}

/// Calendar discovery: which collections of a home set are calendars, and what each takes.
#[cfg(test)]
mod collection_tests {
    use super::*;

    /// (href, has_events, has_tasks) of each calendar found.
    fn found(xml: &str, base: &str) -> Vec<(String, bool, bool)> {
        parse_all_calendars(xml, base)
            .unwrap()
            .into_iter()
            .map(|c| (c.href, c.has_events, c.has_tasks))
            .collect()
    }

    fn cal(href: &str, events: bool, tasks: bool) -> (String, bool, bool) {
        (href.to_owned(), events, tasks)
    }

    #[test]
    fn nextcloud() {
        let xml = r##"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:displayname/><x1:calendar-color xmlns:x1="http://apple.com/ns/ical/"/><cal:supported-calendar-component-set/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/personal/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:displayname>Personal</d:displayname>
   <x1:calendar-color xmlns:x1="http://apple.com/ns/ical/">#0082c9</x1:calendar-color>
   <cal:supported-calendar-component-set><cal:comp name="VEVENT"/></cal:supported-calendar-component-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/tasks/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:displayname>Tasks</d:displayname>
   <cal:supported-calendar-component-set><cal:comp name="VTODO"/></cal:supported-calendar-component-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/both/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/><cs:shared-owner/></d:resourcetype>
   <d:displayname>Both</d:displayname>
   <cal:supported-calendar-component-set><cal:comp name="VEVENT"/><cal:comp name="VTODO"/></cal:supported-calendar-component-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/inbox/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><cal:schedule-inbox/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:displayname/><cal:supported-calendar-component-set/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/outbox/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><cal:schedule-outbox/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/trashbin/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><nc:trash-bin/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/subscribed-holidays/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><cs:subscribed/></d:resourcetype><d:displayname>Holidays</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
</d:multistatus>"##;
        let base = "https://cloud.example/remote.php/dav/calendars/alice/";
        assert_eq!(
            found(xml, base),
            [
                cal(&format!("{base}personal/"), true, false),
                cal(&format!("{base}tasks/"), false, true),
                cal(&format!("{base}both/"), true, true),
            ]
        );
        let cals = parse_all_calendars(xml, base).unwrap();
        assert_eq!(cals[0].name, "Personal");
        assert_eq!(cals[0].color.as_deref(), Some("#0082c9"));
    }

    /// Who else has a collection: servers tell it by its owner, its invites or its resourcetype, or not at all.
    #[test]
    fn shared_with_others() {
        const ME: &str = "<d:current-user-principal><d:href>/principals/me%40example/</d:href></d:current-user-principal>";
        let shared = |resourcetype: &str, props: &str| {
            let xml = format!(
                r#"<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:oc="http://owncloud.org/ns">
<d:response><d:href>/dav/one/</d:href>
 <d:propstat><d:prop>{props}<d:resourcetype><d:collection/><cal:calendar/>{resourcetype}</d:resourcetype><d:displayname>One</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 <d:propstat><d:prop><d:invite/><cs:invite/><oc:invite><oc:user/></oc:invite></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
</d:response></d:multistatus>"#
            );
            let cals = parse_all_calendars(&xml, "https://dav.example/dav/").unwrap();
            // (the hrefs of people are not the collection's)
            assert_eq!(cals.len(), 1, "{props}");
            assert_eq!(cals[0].href, "https://dav.example/dav/one/", "{props}");
            assert_eq!(cals[0].name, "One");
            cals[0].shared
        };
        let owner = |href: &str| format!("{ME}<d:owner><d:href>{href}</d:href></d:owner>");
        // nothing said
        assert!(!shared("", ""));
        assert!(!shared("", ME));
        // the owner
        assert!(!shared("", &owner("/principals/me@example")));
        assert!(!shared(
            "",
            &owner("https://dav.example/principals/me%40example/")
        ));
        assert!(!shared("", &format!("{ME}<d:owner/>")));
        assert!(shared("", &owner("/principals/group/")));
        // the resourcetype
        assert!(shared("<cs:shared/>", ""));
        assert!(shared("<cs:shared-owner/>", ""));
        // the invites: sabre's servers say `shared-owner` of every calendar
        assert!(!shared("<cs:shared-owner/>", "<cs:invite/>"));
        let organizer = "<cs:invite><cs:organizer><d:href>/principals/me%40example/</d:href></cs:organizer></cs:invite>";
        assert!(!shared("<cs:shared-owner/>", organizer));
        assert!(!shared("", "<oc:invite/>"));
        for user in [
            "<oc:invite><oc:user><d:href>principal:principals/users/bob</d:href><oc:access><oc:read/></oc:access></oc:user></oc:invite>",
            "<cs:invite><cs:user><d:href>mailto:bob@example.org</d:href></cs:user></cs:invite>",
        ] {
            assert!(shared("", user), "{user}");
        }
        let sharee = |href: &str, access: &str| {
            format!(
                "<d:sharee><d:href>{href}</d:href><d:share-access><d:{access}/></d:share-access></d:sharee>"
            )
        };
        let me = sharee("/principals/me/", "shared-owner");
        let bob = sharee("mailto:bob@example.org", "read");
        assert!(!shared(
            "<cs:shared-owner/>",
            &format!("<d:invite>{me}</d:invite>")
        ));
        assert!(shared("", &format!("<d:invite>{me}{bob}</d:invite>")));
        assert!(shared("", &format!("<d:invite>{bob}{me}</d:invite>")));
    }

    /// Radicale: the default namespace is DAV:, the CalDAV prefix `C`, prop names unprefixed.
    #[test]
    fn radicale() {
        let xml = r##"<?xml version='1.0' encoding='utf-8'?>
<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:ICAL="http://apple.com/ns/ical/">
  <response>
    <href>/alice/</href>
    <propstat><prop><resourcetype><principal /><collection /></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>
    <propstat><prop><displayname /><ICAL:calendar-color /><C:supported-calendar-component-set /></prop><status>HTTP/1.1 404 Not Found</status></propstat>
  </response>
  <response>
    <href>/alice/8d5e7a1c-0000-4f3a-9a52-17a1d2b0e6f3/</href>
    <propstat><prop>
      <resourcetype><C:calendar /><collection /></resourcetype>
      <displayname>Journal &amp; Tasks</displayname>
      <ICAL:calendar-color>#ff0000ff</ICAL:calendar-color>
      <C:supported-calendar-component-set><C:comp name="VTODO" /><C:comp name="VJOURNAL" /></C:supported-calendar-component-set>
    </prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
  <response>
    <href>/alice/contacts/</href>
    <propstat><prop><resourcetype><CR:addressbook xmlns:CR="urn:ietf:params:xml:ns:carddav" /><collection /></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
</multistatus>"##;
        let base = "https://radicale.example/alice/";
        assert_eq!(
            found(xml, base),
            [cal(
                "https://radicale.example/alice/8d5e7a1c-0000-4f3a-9a52-17a1d2b0e6f3/",
                false,
                true
            )]
        );
        assert_eq!(
            parse_all_calendars(xml, base).unwrap()[0].name,
            "Journal & Tasks"
        );
    }

    /// Baïkal (SabreDAV): `d:`/`cal:` prefixes, a calendar without a component set (both), lower-case names
    /// in `comp` are read case-insensitively.
    #[test]
    fn baikal_sabredav() {
        let xml = r##"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/">
 <d:response>
  <d:href>/dav.php/calendars/alice/default/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:displayname>Default calendar</d:displayname>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><x1:calendar-color xmlns:x1="http://apple.com/ns/ical/"/><cal:supported-calendar-component-set/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav.php/calendars/alice/work/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:displayname>Work</d:displayname>
   <cal:supported-calendar-component-set><cal:comp name="vevent"></cal:comp></cal:supported-calendar-component-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav.php/calendars/alice/inbox/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><cal:schedule-inbox/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav.php/calendars/alice/outbox/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/><cal:schedule-outbox/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
</d:multistatus>"##;
        let base = "https://baikal.example/dav.php/calendars/alice/";
        assert_eq!(
            found(xml, base),
            [
                cal(&format!("{base}default/"), true, true),
                cal(&format!("{base}work/"), true, false),
            ]
        );
    }

    /// iCloud: the namespaces declared on each element, no prefix for DAV:, absolute hrefs elsewhere on the server.
    #[test]
    fn icloud() {
        let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<multistatus xmlns="DAV:">
<response><href>/123456789/calendars/</href><propstat><prop><resourcetype xmlns="DAV:"><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>
<response><href>/123456789/calendars/home/</href><propstat><prop>
<resourcetype xmlns="DAV:"><calendar xmlns="urn:ietf:params:xml:ns:caldav"/><collection/></resourcetype>
<displayname xmlns="DAV:">Home</displayname>
<calendar-color xmlns="http://apple.com/ns/ical/" symbolic-color="blue">#1BADF8FF</calendar-color>
<supported-calendar-component-set xmlns="urn:ietf:params:xml:ns:caldav"><comp name="VEVENT"/></supported-calendar-component-set>
</prop><status>HTTP/1.1 200 OK</status></propstat></response>
<response><href>/123456789/calendars/tasks/</href><propstat><prop>
<resourcetype xmlns="DAV:"><calendar xmlns="urn:ietf:params:xml:ns:caldav"/><collection/></resourcetype>
<displayname xmlns="DAV:">Reminders</displayname>
<supported-calendar-component-set xmlns="urn:ietf:params:xml:ns:caldav"><comp name="VTODO"/></supported-calendar-component-set>
</prop><status>HTTP/1.1 200 OK</status></propstat></response>
<response><href>/123456789/calendars/inbox/</href><propstat><prop><resourcetype xmlns="DAV:"><schedule-inbox xmlns="urn:ietf:params:xml:ns:caldav"/><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>
<response><href>/123456789/calendars/outbox/</href><propstat><prop><resourcetype xmlns="DAV:"><schedule-outbox xmlns="urn:ietf:params:xml:ns:caldav"/><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>
<response><href>/123456789/calendars/notification/</href><propstat><prop><resourcetype xmlns="DAV:"><notification xmlns="http://calendarserver.org/ns/"/><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>
</multistatus>"##;
        let base = "https://p42-caldav.icloud.com/123456789/calendars/";
        assert_eq!(
            found(xml, base),
            [
                cal(&format!("{base}home/"), true, false),
                cal(&format!("{base}tasks/"), false, true),
            ]
        );
    }

    /// (href, read_only) of each calendar found.
    fn read_only(xml: &str, base: &str) -> Vec<(String, bool)> {
        parse_all_calendars(xml, base)
            .unwrap()
            .into_iter()
            .map(|c| (c.href, c.read_only))
            .collect()
    }

    /// RustiCal 0.20: its own calendars grant `all`; a `_birthdays_<addressbook>` calendar (and a subscription)
    /// only `read` and `write-properties` (a PUT is a 403).
    #[test]
    fn rustical_privileges() {
        let xml = r##"<?xml version="1.0" encoding="utf-8"?>
<multistatus xmlns="DAV:" xmlns:CAL="urn:ietf:params:xml:ns:caldav" xmlns:ICAL="http://apple.com/ns/ical/">
  <response>
    <href>/caldav/principal/alice/</href>
    <propstat><prop><resourcetype><collection/><principal/></resourcetype><current-user-privilege-set><privilege><all/></privilege></current-user-privilege-set></prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
  <response>
    <href>/caldav/principal/alice/work/</href>
    <propstat><prop>
      <resourcetype><collection/><CAL:calendar/></resourcetype>
      <displayname>Work</displayname>
      <CAL:supported-calendar-component-set><CAL:comp name="VEVENT"/><CAL:comp name="VTODO"/></CAL:supported-calendar-component-set>
      <current-user-privilege-set><privilege><all/></privilege></current-user-privilege-set>
    </prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
  <response>
    <href>/caldav/principal/alice/_birthdays_contacts/</href>
    <propstat><prop>
      <resourcetype><collection/><CAL:calendar/></resourcetype>
      <displayname>Contacts birthdays</displayname>
      <CAL:supported-calendar-component-set><CAL:comp name="VEVENT"/></CAL:supported-calendar-component-set>
      <current-user-privilege-set><privilege><read/></privilege><privilege><write-properties/></privilege><privilege><read-acl/></privilege><privilege><read-current-user-privilege-set/></privilege></current-user-privilege-set>
    </prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
</multistatus>"##;
        let base = "https://dav.example/caldav/principal/alice/";
        assert_eq!(
            read_only(xml, base),
            [
                (format!("{base}work/"), false),
                (format!("{base}_birthdays_contacts/"), true),
            ]
        );
    }

    /// Nextcloud (SabreDAV): a calendar shared read-only lists `read` and its sub-privileges (CalDAV's
    /// `read-free-busy` among them, prefixed); a shared read-write one `write`, the user's own `all`.
    #[test]
    fn sabredav_privileges() {
        let xml = r##"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/">
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/personal/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:current-user-privilege-set>
    <d:privilege><d:write/></d:privilege><d:privilege><d:write-acl/></d:privilege><d:privilege><d:write-properties/></d:privilege>
    <d:privilege><d:write-content/></d:privilege><d:privilege><d:bind/></d:privilege><d:privilege><d:unbind/></d:privilege>
    <d:privilege><d:unlock/></d:privilege><d:privilege><d:read/></d:privilege><d:privilege><d:read-acl/></d:privilege>
    <d:privilege><d:read-current-user-privilege-set/></d:privilege><d:privilege><cal:read-free-busy/></d:privilege><d:privilege><d:all/></d:privilege>
   </d:current-user-privilege-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/partner_shared_by_bob/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/><cs:shared/></d:resourcetype>
   <d:current-user-privilege-set>
    <d:privilege><d:read/></d:privilege><d:privilege><d:read-acl/></d:privilege>
    <d:privilege><d:read-current-user-privilege-set/></d:privilege><d:privilege><cal:read-free-busy/></d:privilege>
    <d:privilege><d:write-properties/></d:privilege>
   </d:current-user-privilege-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/team_shared_by_carol/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/><cs:shared/></d:resourcetype>
   <d:current-user-privilege-set><d:privilege><d:read/></d:privilege><d:privilege><d:write/></d:privilege></d:current-user-privilege-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/calendars/alice/content_only/</d:href>
  <d:propstat><d:prop>
   <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
   <d:current-user-privilege-set><d:privilege><d:read/></d:privilege><d:privilege><d:write-content/></d:privilege></d:current-user-privilege-set>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
</d:multistatus>"##;
        let base = "https://cloud.example/remote.php/dav/calendars/alice/";
        assert_eq!(
            read_only(xml, base),
            [
                (format!("{base}personal/"), false),
                (format!("{base}partner_shared_by_bob/"), true),
                (format!("{base}team_shared_by_carol/"), false),
                (format!("{base}content_only/"), false),
            ]
        );
    }

    /// Radicale answers the property 404 (or leaves it out): writable. A privilege outside DAV:'s namespace, or
    /// a `write` outside the privilege set, grants nothing; an empty set grants nothing either.
    #[test]
    fn missing_or_foreign_privileges() {
        let xml = r##"<?xml version='1.0' encoding='utf-8'?>
<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:x="http://example.com/ns">
  <response>
    <href>/alice/cal/</href>
    <propstat><prop><resourcetype><C:calendar /><collection /></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>
    <propstat><prop><current-user-privilege-set /></prop><status>HTTP/1.1 404 Not Found</status></propstat>
  </response>
  <response>
    <href>/alice/plain/</href>
    <propstat><prop><resourcetype><C:calendar /><collection /></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
  <response>
    <href>/alice/foreign/</href>
    <propstat><prop><resourcetype><C:calendar /><collection /></resourcetype>
      <current-user-privilege-set><privilege><read/></privilege><privilege><x:write/></privilege></current-user-privilege-set>
    </prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
  <response>
    <href>/alice/empty/</href>
    <propstat><prop><resourcetype><C:calendar /><collection /></resourcetype><current-user-privilege-set/></prop><status>HTTP/1.1 200 OK</status></propstat>
  </response>
</multistatus>"##;
        let base = "https://radicale.example/alice/";
        assert_eq!(
            read_only(xml, base),
            [
                (format!("{base}cal/"), false),
                (format!("{base}plain/"), false),
                (format!("{base}foreign/"), true),
                (format!("{base}empty/"), true),
            ]
        );
    }

    /// A `calendar` element outside CalDAV's namespace is not CalDAV's; a server that sends no resourcetype at
    /// all keeps its collections (as before discovery asked for it).
    #[test]
    fn resourcetype_is_read_by_namespace() {
        let xml = r#"<multistatus xmlns="DAV:" xmlns:x="http://example.com/ns">
            <response><href>/cal/fake/</href><propstat><prop><resourcetype><collection/><x:calendar/></resourcetype></prop></propstat></response>
            <response><href>/cal/plain/</href><propstat><prop><displayname>Plain</displayname></prop></propstat></response>
            <response><href>/cal/tasks/</href><propstat><prop>
                <C:supported-calendar-component-set xmlns:C="urn:ietf:params:xml:ns:caldav"><C:comp name="VTODO"/></C:supported-calendar-component-set>
            </prop></propstat></response>
        </multistatus>"#;
        let base = "https://dav.example.com/cal/";
        assert_eq!(
            found(xml, base),
            [
                cal("https://dav.example.com/cal/plain/", true, true),
                cal("https://dav.example.com/cal/tasks/", false, true),
            ]
        );
    }
}

#[cfg(test)]
mod propstat_tests {
    use super::failed_propstat;

    #[test]
    fn a_refused_property_is_reported() {
        let ok = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/c/</d:href><d:propstat><d:prop><d:displayname/></d:prop>
            <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
        assert_eq!(failed_propstat(ok), None);
        let refused = r#"<multistatus xmlns="DAV:"><response><href>/c/</href>
            <propstat><prop><displayname/></prop><status>HTTP/1.1 424 Failed Dependency</status></propstat>
            <propstat><prop><calendar-color xmlns="http://apple.com/ns/ical/"/></prop><status>HTTP/1.1 403 Forbidden</status></propstat>
            </response></multistatus>"#;
        assert_eq!(
            failed_propstat(refused).as_deref(),
            Some("HTTP/1.1 424 Failed Dependency")
        );
        assert_eq!(failed_propstat(""), None);
    }
}
