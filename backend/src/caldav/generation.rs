use chrono::{NaiveDate, NaiveDateTime, Utc};
use uuid::Uuid;

use super::types::{Alarm, Attendee, RecurrenceInfo};

pub fn generate_new_uid() -> String {
    Uuid::new_v4().to_string()
}

/// At most this many events (VEVENTs, overrides of a recurring event counted each) in one imported
/// file (a larger one is refused).
pub const MAX_IMPORT_EVENTS: usize = 1000;
/// A VTIMEZONE larger than this is not carried into the events (real ones are a few KB).
const MAX_VTIMEZONE_BYTES: usize = 16 * 1024;
/// At most this many VTIMEZONEs per event.
const MAX_EVENT_TIMEZONES: usize = 4;
/// At most this many calendar-level property lines, each at most this long, are carried into each event.
const MAX_CALENDAR_LINES: usize = 8;
const MAX_CALENDAR_LINE_BYTES: usize = 256;

/// `text` with every line break an iCalendar reader might see written as `\n`: CRLF and a bare CR
/// (a line break to ical4j and vobject) become `\n`, and the other control characters but TAB, which
/// no value may hold (RFC 5545 3.1), are left out. Caley's reading of a file is then every server's.
pub(super) fn normalise_breaks(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect()
}

/// The component a `BEGIN:`/`END:` line names, upper-cased (iCalendar names are case-insensitive).
pub(super) fn delimiter(line: &str, keyword: &str) -> Option<String> {
    let head = line.get(..keyword.len())?;
    head.eq_ignore_ascii_case(keyword)
        .then(|| line[keyword.len()..].trim().to_ascii_uppercase())
}

/// Whether a calendar-level line is carried into each event: CALSCALE and the X- properties
/// (X-WR-CALNAME, X-WR-TIMEZONE, …) of real exports. Anything else (METHOD; VERSION and PRODID, which
/// the wrapper writes; a line some reader might take for part of a component) stays out.
fn kept_calendar_line(line: &str) -> bool {
    let Some((parts, _)) = split_property(line) else {
        return false;
    };
    let name = parts[0];
    name.eq_ignore_ascii_case("CALSCALE")
        || (name.len() > 2
            && name[..2].eq_ignore_ascii_case("X-")
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// A VCALENDAR file split into its calendar objects, each wrapped on demand (`events`), so a file is
/// held once.
pub struct SplitCalendar {
    /// Calendar-level property lines (not VERSION, PRODID or METHOD: a stored object has no METHOD).
    header: String,
    /// (TZID, the VTIMEZONE's lines).
    timezones: Vec<(String, String)>,
    /// One per calendar object: its UID (`None`: a VEVENT without one, an object of its own) and its
    /// VEVENT blocks, CRLF-joined: a recurring event's master first, then its overrides (RECURRENCE-ID).
    objects: Vec<(Option<String>, Vec<String>)>,
    /// More than MAX_IMPORT_EVENTS events: only the first are in `objects`.
    pub too_many: bool,
}

/// A VEVENT block's UID, `None` when it has none.
fn block_uid(block: &str) -> Option<String> {
    unfold(block)
        .iter()
        .find_map(|l| l.strip_prefix("UID:").map(|u| u.trim().to_string()))
        .filter(|u| !u.is_empty())
}

impl SplitCalendar {
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// Each calendar object's (uid, VCALENDAR): its VEVENTs (all of one UID: a recurring event with its
    /// overrides is one object), the calendar-level lines and the VTIMEZONEs their TZIDs name. An event
    /// without UID gets a new one.
    pub fn events(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.objects.iter().map(|(uid, blocks)| {
            let uid = uid.clone().unwrap_or_else(generate_new_uid);
            let unfolded: Vec<String> = blocks.iter().flat_map(|b| unfold(b)).collect();
            let mut tzids: Vec<&str> = Vec::new();
            for line in &unfolded {
                for tzid in line_tzids(line) {
                    if !tzids.contains(&tzid) && tzids.len() < MAX_EVENT_TIMEZONES {
                        tzids.push(tzid);
                    }
                }
            }
            let mut wrapped =
                String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Caley//Caley//EN\r\n");
            wrapped.push_str(&self.header);
            for (_, vtimezone) in self
                .timezones
                .iter()
                .filter(|(id, _)| tzids.contains(&id.as_str()))
            {
                wrapped.push_str(vtimezone);
            }
            wrapped.push_str(&blocks.join("\r\n"));
            wrapped.push_str("\r\nEND:VCALENDAR\r\n");
            (uid, wrapped)
        })
    }
}

/// The lines of a block with folded continuation lines joined.
pub(super) fn unfold(block: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in block.lines() {
        match (line.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => out.push(line.to_owned()),
        }
    }
    out
}

/// The TZID parameters of a property line (`DTSTART;TZID=Europe/Berlin:…`, quoted or not).
fn line_tzids(line: &str) -> impl Iterator<Item = &str> {
    // the parameters end at the first `:` outside quotes
    let mut quoted = false;
    let end = line
        .char_indices()
        .find(|&(_, c)| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ':' && !quoted
        })
        .map_or(line.len(), |(i, _)| i);
    line[..end].split(';').skip(1).filter_map(|param| {
        let (k, v) = param.split_once('=')?;
        k.eq_ignore_ascii_case("TZID").then(|| v.trim_matches('"'))
    })
}

/// Split a multi-VEVENT VCALENDAR blob into its calendar objects (`SplitCalendar::events`): the
/// VEVENTs of one UID together, at most MAX_IMPORT_EVENTS VEVENTs. Each keeps only what it needs: the
/// VTIMEZONEs its TZIDs name, and a few calendar-level lines; other components (VTODO, …) and METHOD
/// are left out.
pub fn split_vcalendar_into_events(ical_content: &str) -> SplitCalendar {
    let normalised = normalise_breaks(ical_content);
    let mut split = SplitCalendar {
        header: String::new(),
        timezones: Vec::new(),
        objects: Vec::new(),
        too_many: false,
    };
    let mut events = 0usize;
    // the object of each UID seen
    let mut by_uid: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut header_lines = 0;
    // the top-level component being read (other than VCALENDAR), and how deep inside it
    let mut component: Option<(String, Vec<&str>)> = None;
    let mut depth = 0usize;

    for line in normalised.lines() {
        if let Some((name, lines)) = component.as_mut() {
            lines.push(line);
            if delimiter(line, "BEGIN:").is_some() {
                depth += 1;
            } else if delimiter(line, "END:").is_some() {
                depth -= 1;
                if depth == 0 {
                    let (name, lines) = (name.clone(), std::mem::take(lines));
                    component = None;
                    match name.as_str() {
                        "VEVENT" if events < MAX_IMPORT_EVENTS => {
                            events += 1;
                            let block = lines.join("\r\n");
                            let uid = block_uid(&block);
                            match uid.as_ref().and_then(|u| by_uid.get(u)) {
                                Some(&i) => {
                                    let blocks = &mut split.objects[i].1;
                                    let is_master = !unfold(&block)
                                        .iter()
                                        .any(|l| l.starts_with("RECURRENCE-ID"));
                                    if is_master {
                                        blocks.insert(0, block);
                                    } else {
                                        blocks.push(block);
                                    }
                                }
                                None => {
                                    if let Some(uid) = &uid {
                                        by_uid.insert(uid.clone(), split.objects.len());
                                    }
                                    split.objects.push((uid, vec![block]));
                                }
                            }
                        }
                        "VEVENT" => split.too_many = true,
                        "VTIMEZONE" => {
                            let text = lines.join("\r\n") + "\r\n";
                            let tzid = unfold(&text)
                                .iter()
                                .find_map(|l| l.strip_prefix("TZID:").map(|t| t.trim().to_owned()));
                            if let Some(tzid) = tzid {
                                if text.len() <= MAX_VTIMEZONE_BYTES
                                    && !split.timezones.iter().any(|(id, _)| *id == tzid)
                                {
                                    split.timezones.push((tzid, text));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        } else if let Some(name) = delimiter(line, "BEGIN:") {
            if name != "VCALENDAR" {
                component = Some((name, vec![line]));
                depth = 1;
            }
        } else if line.starts_with([' ', '\t']) {
            // a folded line (of a dropped one)
        } else if header_lines < MAX_CALENDAR_LINES
            && line.len() <= MAX_CALENDAR_LINE_BYTES
            && kept_calendar_line(line)
        {
            split.header.push_str(line);
            split.header.push_str("\r\n");
            header_lines += 1;
        }
    }
    split
}

/// A TEXT value: a line break (CRLF, CR or LF) escaped as `\n`, other control characters dropped (a
/// TEXT value holds none, and a CR would end the content line for some readers), `\ ; ,` escaped.
pub(super) fn escape_ical_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect::<String>()
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

/// A value written as it is (a UID, an address): without control characters, which would end the line.
fn raw_value(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// A parameter value (RFC 5545 3.2): without control characters and `"` (a quoted value holds none),
/// quoted when it holds `:`, `;` or `,`.
pub(super) fn param_value(s: &str) -> String {
    let clean: String = s.chars().filter(|&c| c != '"' && !c.is_control()).collect();
    if clean.contains([':', ';', ',']) {
        format!("\"{clean}\"")
    } else {
        clean
    }
}

/// The frequencies of RFC 5545 3.3.10.
const FREQS: [&str; 7] = [
    "SECONDLY", "MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY",
];

/// A BYDAY value: an optional signed week number and a weekday (`MO`, `-1FR`, `+2TU`).
fn is_by_day(token: &str) -> bool {
    if !token.is_ascii() {
        return false;
    }
    let (n, day) = token.split_at(token.len().saturating_sub(2));
    let n = n.strip_prefix(['+', '-']).unwrap_or(n);
    n.len() <= 2
        && n.bytes().all(|b| b.is_ascii_digit())
        && ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].contains(&day.to_ascii_uppercase().as_str())
}

/// An UNTIL as Caley formats it (`YYYY-MM-DD`, `YYYY-MM-DD HH:MM:SS`) or as a rule writes it
/// (`YYYYMMDD[THHMMSS][Z]`, given back unchanged when Caley could not read it).
fn is_until(until: &str) -> bool {
    NaiveDate::parse_from_str(until, "%Y-%m-%d").is_ok()
        || NaiveDateTime::parse_from_str(until, "%Y-%m-%d %H:%M:%S").is_ok()
        || (!until.is_empty()
            && until
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'T' | b'Z' | b't' | b'z')))
}

/// Whether a recurrence from a client writes a valid RRULE: a FREQ of RFC 5545, BYDAY values of its
/// shape and an UNTIL of a date's shape, no part another line or part. An empty FREQ is no rule.
pub fn recurrence_is_valid(info: &RecurrenceInfo) -> bool {
    (info.freq.is_empty() || FREQS.contains(&info.freq.to_ascii_uppercase().as_str()))
        && info.by_day.iter().all(|d| is_by_day(d))
        && info.until.as_deref().is_none_or(is_until)
}

/// Whether a zone from a client may name an event's TZID: one the tz database here knows, or one of
/// its names' shape (`Area/Location`, letters, digits, `_ + - /`), which a browser with a newer database
/// may give; written as today, nothing else can reach the line.
pub fn zone_is_valid(tz: &str) -> bool {
    tz.is_empty()
        || tz.parse::<chrono_tz::Tz>().is_ok()
        || (tz.len() <= 64
            && tz
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/')))
}

/// Generate a VCALENDAR with a single VEVENT.
/// `recurrence_id` is set for "edit this instance" overrides.
/// `recurrence` carries the RRULE information (None for non-recurring or instance overrides).
#[allow(clippy::too_many_arguments)]
pub fn generate_ical_event(
    uid: &str,
    summary: &str,
    description: &str,
    location: &str,
    date: &str,
    end_date: Option<&str>,
    start_time: Option<&str>,
    end_time: Option<&str>,
    tz: &str,
    is_all_day: bool,
    recurrence_id: Option<(&str, &StartForm)>,
    recurrence: Option<&RecurrenceInfo>,
    alarms: &[Alarm],
    attendees: &[Attendee],
) -> String {
    let (dtstart, dtend) = event_bounds(date, end_date, start_time, end_time, tz, is_all_day);

    let mut ical = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Caley//Caley//EN\r\nBEGIN:VEVENT\r\n",
    );

    ical.push_str(&format!("UID:{}\r\n", raw_value(uid)));
    ical.push_str(&format!(
        "DTSTAMP:{}\r\n",
        Utc::now().format("%Y%m%dT%H%M%SZ")
    ));
    ical.push_str("SEQUENCE:0\r\n");

    if is_all_day {
        ical.push_str(&format!("DTSTART;VALUE=DATE:{}\r\n", dtstart));
        ical.push_str(&format!("DTEND;VALUE=DATE:{}\r\n", dtend));
    } else if tz.is_empty() || tz == "UTC" {
        ical.push_str(&format!("DTSTART:{}\r\n", dtstart));
        ical.push_str(&format!("DTEND:{}\r\n", dtend));
    } else {
        ical.push_str(&format!("DTSTART;TZID={}:{}\r\n", param_value(tz), dtstart));
        ical.push_str(&format!("DTEND;TZID={}:{}\r\n", param_value(tz), dtend));
    }

    if let Some(rec) = recurrence {
        if FREQS.contains(&rec.freq.to_ascii_uppercase().as_str()) {
            ical.push_str(&format!(
                "RRULE:{}\r\n",
                recurrence_info_to_rrule(rec, tz, is_all_day)
            ));
        }
    }

    if let Some((rid, form)) = recurrence_id {
        ical.push_str(&form.property("RECURRENCE-ID", rid));
        ical.push_str("\r\n");
    }

    ical.push_str(&format!("SUMMARY:{}\r\n", escape_ical_text(summary)));
    if !description.is_empty() {
        ical.push_str(&format!(
            "DESCRIPTION:{}\r\n",
            escape_ical_text(description)
        ));
    }
    if !location.is_empty() {
        ical.push_str(&format!("LOCATION:{}\r\n", escape_ical_text(location)));
    }

    for attendee in attendees {
        let cn_param = if !attendee.cn.is_empty() {
            format!(";CN={}", param_value(&attendee.cn))
        } else {
            String::new()
        };
        ical.push_str(&format!(
            "ATTENDEE{};PARTSTAT={}:mailto:{}\r\n",
            cn_param,
            attendee.partstat.to_ical(),
            raw_value(&attendee.email)
        ));
    }

    for alarm in alarms {
        ical.push_str("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\n");
        match alarm.trigger_type.as_str() {
            "absolute" => {
                if let Some(ref dt) = alarm.datetime {
                    ical.push_str(&format!("TRIGGER;VALUE=DATE-TIME:{}\r\n", dt));
                }
            }
            "end" => {
                if let Some(mins) = alarm.minutes {
                    let sign = if mins < 0 { "-" } else { "" };
                    ical.push_str(&format!(
                        "TRIGGER;RELATED=END:{}PT{}M\r\n",
                        sign,
                        mins.unsigned_abs()
                    ));
                }
            }
            _ => {
                if let Some(mins) = alarm.minutes {
                    let sign = if mins < 0 { "-" } else { "" };
                    ical.push_str(&format!("TRIGGER:{}PT{}M\r\n", sign, mins.unsigned_abs()));
                }
            }
        }
        ical.push_str("END:VALARM\r\n");
    }

    ical.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
    ical
}

/// Convert a RecurrenceInfo back to an iCal RRULE string (inverse of parse_rrule_info).
pub fn recurrence_info_to_rrule(info: &RecurrenceInfo, tz: &str, is_all_day: bool) -> String {
    // each part of its shape only: a value from a client cannot add a part or a line
    let mut parts = vec![format!("FREQ={}", info.freq.to_ascii_uppercase())];
    if info.interval > 1 {
        parts.push(format!("INTERVAL={}", info.interval));
    }
    let by_day: Vec<String> = info
        .by_day
        .iter()
        .filter(|d| is_by_day(d))
        .map(|d| d.to_ascii_uppercase())
        .collect();
    if !by_day.is_empty() {
        parts.push(format!("BYDAY={}", by_day.join(",")));
    }
    if !info.by_month_day.is_empty() {
        parts.push(format!(
            "BYMONTHDAY={}",
            info.by_month_day
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if !info.by_month.is_empty() {
        parts.push(format!(
            "BYMONTH={}",
            info.by_month
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if !info.by_set_pos.is_empty() {
        parts.push(format!(
            "BYSETPOS={}",
            info.by_set_pos
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if let Some(count) = info.count {
        parts.push(format!("COUNT={}", count));
    }
    if let Some(until) = info.until.as_deref().filter(|u| is_until(u)) {
        parts.push(format!("UNTIL={}", format_until(until, tz, is_all_day)));
    }
    parts.join(";")
}

fn format_until(until: &str, _tz: &str, is_all_day: bool) -> String {
    if is_all_day {
        if let Ok(d) = NaiveDate::parse_from_str(until, "%Y-%m-%d") {
            d.format("%Y%m%d").to_string()
        } else {
            until.to_string()
        }
    } else if let Ok(dt) = NaiveDateTime::parse_from_str(until, "%Y-%m-%d %H:%M:%S") {
        format!("{}T{}Z", dt.format("%Y%m%d"), dt.format("%H%M%S"))
    } else if let Ok(d) = NaiveDate::parse_from_str(until, "%Y-%m-%d") {
        format!("{}T235959Z", d.format("%Y%m%d"))
    } else {
        until.to_string()
    }
}

/// DTSTART and DTEND values of an event from the form's fields. `end_date` is the last day of an all-day event
/// (inclusive; DTEND is the day after it) or the day a timed event ends on; missing, the event ends on `date`,
/// a timed one on the next day when its end time is before its start time (it runs past midnight). An end
/// before the start is the start's day (all-day) or the start itself (timed): the handler refuses those first.
pub(crate) fn event_bounds(
    date: &str,
    end_date: Option<&str>,
    start_time: Option<&str>,
    end_time: Option<&str>,
    tz: &str,
    is_all_day: bool,
) -> (String, String) {
    let start_day = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::Local::now().date_naive());
    let end_day = end_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    if is_all_day {
        let last = end_day.filter(|d| *d > start_day).unwrap_or(start_day);
        // exclusive end: the day after the last (none after chrono's last date: that day, not a panic)
        return (
            start_day.format("%Y%m%d").to_string(),
            last.succ_opt().unwrap_or(last).format("%Y%m%d").to_string(),
        );
    }
    let time = |t: &str| {
        chrono::NaiveTime::parse_from_str(t, "%H:%M")
            .or_else(|_| chrono::NaiveTime::parse_from_str(t, "%H:%M:%S"))
            .ok()
    };
    let start_t = start_time.and_then(time).unwrap_or(chrono::NaiveTime::MIN);
    let end_t = end_time
        .and_then(time)
        .or_else(|| start_time.and_then(time))
        .unwrap_or_else(|| chrono::NaiveTime::from_hms_opt(1, 0, 0).unwrap());
    let start = start_day.and_time(start_t);
    let end = match end_day {
        Some(d) => d.and_time(end_t),
        None if end_t < start_t => start_day.succ_opt().unwrap_or(start_day).and_time(end_t),
        None => start_day.and_time(end_t),
    };
    let end = end.max(start);
    let fmt = |dt: NaiveDateTime| {
        if tz.is_empty() || tz == "UTC" {
            dt.format("%Y%m%dT%H%M00Z").to_string()
        } else {
            dt.format("%Y%m%dT%H%M00").to_string()
        }
    };
    (fmt(start), fmt(end))
}

/// Whether a RECURRENCE-ID line (`RECURRENCE-ID;…:value`) names the occurrence that starts at `occurrence` (as
/// `StartForm::property` takes it: `YYYY-MM-DD`, or its wall clock in the series' zone with any `Z`/offset): the
/// same day and time of day, whatever form the line has (an override written in another form, an older Caley's
/// included), or a `Z` value of the same instant as the occurrence's offset gives. A date alone matches a date. Not
/// the day alone: a series may have several occurrences a day (`BYHOUR=9,17`), each with its own override.
fn names_occurrence(line: &str, occurrence: &str) -> bool {
    let Some(value) = line.rsplit(':').next().map(str::trim) else {
        return false;
    };
    let digits = |s: &str| -> String { s.chars().filter(char::is_ascii_digit).collect() };
    let (occ_date, occ_time) = occurrence.split_once('T').unwrap_or((occurrence, ""));
    let occ_day = digits(occ_date);
    let occ_wall: String = digits(occ_time.get(..8).unwrap_or(occ_time))
        .chars()
        .chain(std::iter::repeat('0'))
        .take(6)
        .collect();
    let (rid_day, rid_time) = value.split_once(['T', 't']).unwrap_or((value, ""));
    if digits(rid_day).get(..8) != occ_day.get(..8) && !value.ends_with(['Z', 'z']) {
        return false;
    }
    if rid_time.is_empty() || occ_time.is_empty() {
        return digits(rid_day).get(..8) == occ_day.get(..8);
    }
    let rid_wall: String = digits(rid_time).chars().take(6).collect();
    if digits(rid_day).get(..8) == occ_day.get(..8) && rid_wall == occ_wall {
        return true;
    }
    // a UTC RECURRENCE-ID on a zoned series: the occurrence's instant, from the offset it carries
    if value.ends_with(['Z', 'z'])
        && let Ok(at) = chrono::DateTime::parse_from_rfc3339(occurrence)
    {
        let utc = at.with_timezone(&Utc).format("%Y%m%d%H%M%S").to_string();
        return format!("{}{}", digits(rid_day), rid_wall) == utc;
    }
    false
}

/// Inject or replace a RECURRENCE-ID override VEVENT into an existing iCal string.
pub fn add_recurrence_override(
    ical_data: &str,
    override_vevent: &str,
    recurrence_id_value: &str,
) -> String {
    let ical = ical_data.replace("\r\n", "\n");
    let override_vevent = override_vevent.replace("\r\n", "\n");

    let mut result = String::new();
    let mut found = false;
    let mut search_from = 0;

    while let Some(start) = ical[search_from..].find("BEGIN:VEVENT") {
        let abs_start = search_from + start;
        result.push_str(&ical[search_from..abs_start]);

        if let Some(end) = ical[abs_start..].find("\nEND:VEVENT") {
            let abs_end = abs_start + end + 1 + 10;
            let block = &ical[abs_start..abs_end];

            let needs_replace = block.lines().any(|l| {
                let t = l.trim();
                if !t.starts_with("RECURRENCE-ID:") && !t.starts_with("RECURRENCE-ID;") {
                    return false;
                }
                names_occurrence(t, recurrence_id_value)
            });

            if needs_replace && !found {
                result.push_str(&override_vevent);
                if !override_vevent.ends_with('\n') {
                    result.push('\n');
                }
                found = true;
            } else {
                result.push_str(block);
                if !block.ends_with('\n') {
                    result.push('\n');
                }
            }
            search_from = abs_end;
        } else {
            result.push_str(&ical[search_from..]);
            search_from = ical.len();
            break;
        }
    }
    result.push_str(&ical[search_from..]);

    if !found {
        if let Some(pos) = result.rfind("END:VCALENDAR") {
            let before = result[..pos].to_string();
            let after = result[pos..].to_string();
            let sep = if override_vevent.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            result = format!("{}{}{}{}", before, override_vevent, sep, after);
        }
    }

    result.replace('\n', "\r\n")
}

/// How a series' master VEVENT writes its DTSTART. An EXDATE or a RECURRENCE-ID names an occurrence
/// in that same form (RFC 5545 3.8.4.4, 3.8.5.1): dates for an all-day series, its TZID for a zoned
/// one, `Z` for a UTC one, and no zone for a floating one. Another form names another instant (06:30
/// floating is not 06:30 UTC), which other clients and servers do not match to the occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartForm {
    Date,
    Utc,
    Zoned(String),
    Floating,
}

impl StartForm {
    /// The form the client's values say, for an object without a master (only overrides):
    /// a date, else `tz` (`""`/`UTC`, or a `Z` value: UTC).
    pub fn from_client(occurrence: &str, tz: &str) -> Self {
        if !occurrence.contains('T') {
            StartForm::Date
        } else if occurrence.ends_with('Z') || tz.is_empty() || tz == "UTC" {
            StartForm::Utc
        } else {
            StartForm::Zoned(tz.to_string())
        }
    }

    /// The property `name` naming the occurrence that starts at `occurrence` (`YYYY-MM-DD` or
    /// `YYYY-MM-DDTHH:MM:SS`, any `Z`/offset after it ignored: the wall clock in the series' zone,
    /// as `GET /api/events` gives it), e.g. `EXDATE;TZID=Europe/Berlin:20261203T100000`.
    pub fn property(&self, name: &str, occurrence: &str) -> String {
        let (date_part, time_part) = occurrence.split_once('T').unwrap_or((occurrence, ""));
        let date: String = date_part
            .chars()
            .filter(char::is_ascii_digit)
            .take(8)
            .collect();
        let time: String = time_part
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ':')
            .filter(char::is_ascii_digit)
            .chain(std::iter::repeat('0'))
            .take(6)
            .collect();
        match self {
            StartForm::Date => format!("{name};VALUE=DATE:{date}"),
            StartForm::Utc => format!("{name}:{date}T{time}Z"),
            StartForm::Floating => format!("{name}:{date}T{time}"),
            StartForm::Zoned(tz) => format!("{name};TZID={}:{date}T{time}", param_value(tz)),
        }
    }
}

/// The DTSTART form of the series' master (its VEVENT without RECURRENCE-ID); `None` without one.
pub fn master_start_form(ical: &str) -> Option<StartForm> {
    let text = unfold_lines(ical);
    let mut in_event = false;
    let mut is_override = false;
    let mut dtstart: Option<&str> = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line == "BEGIN:VEVENT" {
            (in_event, is_override, dtstart) = (true, false, None);
        } else if line == "END:VEVENT" {
            if in_event
                && !is_override
                && let Some(d) = dtstart
            {
                return Some(parse_start_form(d));
            }
            in_event = false;
        } else if in_event {
            let upper = line.get(..14).unwrap_or(line).to_ascii_uppercase();
            if upper.starts_with("RECURRENCE-ID:") || upper.starts_with("RECURRENCE-ID;") {
                is_override = true;
            } else if dtstart.is_none()
                && (upper.starts_with("DTSTART:") || upper.starts_with("DTSTART;"))
            {
                dtstart = Some(line);
            }
        }
    }
    None
}

/// The form of a DTSTART line (`DTSTART;TZID="X":20261201T100000`).
fn parse_start_form(line: &str) -> StartForm {
    // the value starts at the first ':' outside a quoted parameter value
    let mut quoted = false;
    let split = line
        .char_indices()
        .find(|&(_, c)| {
            if c == '"' {
                quoted = !quoted;
            }
            c == ':' && !quoted
        })
        .map_or(line.len(), |(i, _)| i);
    let (head, value) = (&line[..split], line.get(split + 1..).unwrap_or("").trim());
    let mut tzid = None;
    let mut is_date = !value.contains('T');
    for param in head.split(';').skip(1) {
        let Some((k, v)) = param.split_once('=') else {
            continue;
        };
        if k.eq_ignore_ascii_case("VALUE") && v.eq_ignore_ascii_case("DATE") {
            is_date = true;
        } else if k.eq_ignore_ascii_case("TZID") {
            tzid = Some(v.trim_matches('"').to_string());
        }
    }
    if is_date {
        StartForm::Date
    } else if value.ends_with('Z') || value.ends_with('z') {
        StartForm::Utc
    } else if let Some(tz) = tzid.filter(|t| !t.is_empty()) {
        StartForm::Zoned(tz)
    } else {
        StartForm::Floating
    }
}

/// Add EXDATE for one occurrence to the master VEVENT and drop any existing
/// override VEVENT for the same date.
pub fn add_exdate(ical_data: &str, occurrence_dtstart: &str, tz: &str) -> String {
    let ical = ical_data.replace("\r\n", "\n");
    let form =
        master_start_form(&ical).unwrap_or_else(|| StartForm::from_client(occurrence_dtstart, tz));
    let exdate_line = form.property("EXDATE", occurrence_dtstart);

    let mut result = String::new();
    let mut search_from = 0;
    let mut master_modified = false;

    while let Some(rel_start) = ical[search_from..].find("BEGIN:VEVENT") {
        let abs_start = search_from + rel_start;
        result.push_str(&ical[search_from..abs_start]);

        if let Some(rel_end) = ical[abs_start..].find("\nEND:VEVENT") {
            let abs_end = abs_start + rel_end + 1 + 10; // \n + "END:VEVENT"
            let block = &ical[abs_start..abs_end];

            let has_recurrence_id = block.lines().any(|l| {
                let t = l.trim();
                t.starts_with("RECURRENCE-ID:") || t.starts_with("RECURRENCE-ID;")
            });

            if has_recurrence_id {
                let is_target = block.lines().any(|l| {
                    let t = l.trim();
                    if !t.starts_with("RECURRENCE-ID:") && !t.starts_with("RECURRENCE-ID;") {
                        return false;
                    }
                    names_occurrence(t, occurrence_dtstart)
                });
                if !is_target {
                    result.push_str(block);
                }
            } else if !master_modified {
                let before_end = &ical[abs_start..abs_start + rel_end];
                result.push_str(before_end);
                result.push('\n');
                result.push_str(&exdate_line);
                result.push('\n');
                result.push_str("END:VEVENT");
                master_modified = true;
            } else {
                result.push_str(block);
            }
            search_from = abs_end;
        } else {
            result.push_str(&ical[search_from..]);
            search_from = ical.len();
            break;
        }
    }
    result.push_str(&ical[search_from..]);
    result.replace('\n', "\r\n")
}

// ── Non-destructive event update ─────────────────────────────────────────────

/// Undo RFC 5545 line folding: join continuation lines (CRLF + whitespace).
fn unfold_lines(ical: &str) -> String {
    ical.replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "")
}

/// Re-fold lines to ≤75 bytes each, using CRLF + SP continuation per RFC 5545.
pub(super) fn fold_lines(ical: &str) -> String {
    let mut out = String::with_capacity(ical.len() + ical.len() / 32);
    for line in ical.split('\n') {
        if line.is_empty() {
            out.push_str("\r\n");
            continue;
        }
        let bytes = line.as_bytes();
        if bytes.len() <= 75 {
            out.push_str(line);
            out.push_str("\r\n");
            continue;
        }
        let mut pos = 75;
        while !line.is_char_boundary(pos) {
            pos -= 1;
        }
        out.push_str(&line[..pos]);
        out.push_str("\r\n");
        let mut rest = &line[pos..];
        while !rest.is_empty() {
            out.push(' ');
            let chunk = 74.min(rest.len());
            let mut end = chunk;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&rest[..end]);
            out.push_str("\r\n");
            rest = &rest[end..];
        }
    }
    out
}

/// The parts of a property line's name and parameters split at `;` outside quotes, and the rest from the
/// first `:` outside quotes (the value with its `:`); `None` for a line without value.
pub(super) fn split_property(line: &str) -> Option<(Vec<&str>, &str)> {
    let mut quoted = false;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&line[start..i]);
                start = i + 1;
            }
            ':' if !quoted => {
                parts.push(&line[start..i]);
                return Some((parts, &line[i..]));
            }
            _ => {}
        }
    }
    None
}

/// `ical` with `SCHEDULE-AGENT=CLIENT` on every ORGANIZER and ATTENDEE line (RFC 6638 §7.1: the server
/// sends no invitation, update or reply for them), replacing a SCHEDULE-AGENT there; the lines are
/// unfolded and folded again at 75 octets. For imported files: an event the user creates or edits in the
/// app is not changed.
///
/// Every such line, whatever component Caley takes it to be in: readers disagree on a file's structure
/// (`end:valarm` ends the alarm for a case-insensitive one), and the line is what a server schedules by.
/// An alarm's recipient (an EMAIL VALARM's ATTENDEE) is no scheduling, so the parameter means nothing
/// there and readers ignore it. A line whose parameters do not read the same to every reader (an
/// unbalanced quote, a parameter without value) is left out rather than passed on.
pub fn without_server_scheduling(ical: &str) -> String {
    let mut out = String::with_capacity(ical.len() + 64);
    for line in unfold(&normalise_breaks(ical)) {
        if line.is_empty() {
            continue;
        }
        if !is_scheduling_property(&line) {
            out.push_str(&fold_lines(&line));
            continue;
        }
        let Some((parts, value)) = split_property(&line).filter(|(parts, _)| {
            parts[1..].iter().all(|p| {
                p.split_once('=')
                    .is_some_and(|(k, v)| plain_parameter(k, v))
            })
        }) else {
            continue;
        };
        let mut head: Vec<&str> = parts
            .into_iter()
            .enumerate()
            .filter(|(i, p)| {
                *i == 0
                    || !p
                        .split_once('=')
                        .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("SCHEDULE-AGENT"))
            })
            .map(|(_, p)| p)
            .collect();
        head.push("SCHEDULE-AGENT=CLIENT");
        out.push_str(&fold_lines(&format!("{}{value}", head.join(";"))));
    }
    out
}

/// Whether a line is an ORGANIZER or ATTENDEE property (any case, with a group prefix or blanks around
/// its name, as a lenient reader takes it), parsed or not.
fn is_scheduling_property(line: &str) -> bool {
    let end = line.find([';', ':']).unwrap_or(line.len());
    let name = line[..end].trim();
    let name = name.rsplit_once('.').map_or(name, |(_, n)| n).trim();
    name.eq_ignore_ascii_case("ORGANIZER") || name.eq_ignore_ascii_case("ATTENDEE")
}

/// Whether a parameter reads the same to every reader: a name of letters, digits and `-`, and values
/// (comma-separated) each either quoted without a quote inside or without a quote at all.
fn plain_parameter(name: &str, value: &str) -> bool {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return false;
    }
    let mut rest = value;
    loop {
        let item_end = if let Some(quoted) = rest.strip_prefix('"') {
            let Some(close) = quoted.find('"') else {
                return false;
            };
            close + 2
        } else {
            rest.find(',').unwrap_or(rest.len())
        };
        if rest[..item_end].trim_matches('"').contains('"') {
            return false;
        }
        match rest[item_end..].strip_prefix(',') {
            Some(next) => rest = next,
            None => return item_end == rest.len(),
        }
    }
}

/// Extract the property name from an unfolded iCal line (part before first `:` or `;`).
fn prop_name(line: &str) -> &str {
    let c = line.find(':').unwrap_or(line.len());
    let s = line.find(';').unwrap_or(line.len());
    &line[..c.min(s)]
}

/// Properties we replace when doing a non-destructive update.
const REPLACE_PROPS: &[&str] = &[
    "DTSTAMP",
    "LAST-MODIFIED",
    "SEQUENCE",
    "SUMMARY",
    "DESCRIPTION",
    "LOCATION",
    "DTSTART",
    "DTEND",
    "DURATION",
    "RRULE",
    "RECURRENCE-ID",
];

/// Extract the email from an unfolded ATTENDEE line (the part after the last `:mailto:`).
fn attendee_email(line: &str) -> Option<&str> {
    line.rfind(":mailto:").map(|pos| &line[pos + 8..])
}

/// Return a copy of an ATTENDEE line with PARTSTAT set to `new_partstat`.
fn update_attendee_partstat(line: &str, new_partstat: &str) -> String {
    let Some(value_start) = line.rfind(":mailto:") else {
        return line.to_string();
    };
    let params = &line[..value_start];
    let value = &line[value_start..];
    let new_params = if let Some(ps) = params.find("PARTSTAT=") {
        let after = &params[ps + 9..];
        let end = after.find(';').unwrap_or(after.len());
        format!(
            "{}PARTSTAT={}{}",
            &params[..ps],
            new_partstat,
            &after[end..]
        )
    } else {
        format!("{};PARTSTAT={}", params, new_partstat)
    };
    format!("{}{}", new_params, value)
}

#[allow(clippy::too_many_arguments)]
fn rebuild_vevent(
    block: &str,
    summary: &str,
    description: &str,
    location: &str,
    date: &str,
    end_date: Option<&str>,
    start_time: Option<&str>,
    end_time: Option<&str>,
    tz: &str,
    is_all_day: bool,
    new_sequence: u32,
    target_recurrence_id: Option<(&str, &StartForm)>,
    recurrence: Option<&RecurrenceInfo>,
    alarms: &[Alarm],
    attendees: &[Attendee],
) -> String {
    let (dtstart, dtend) = event_bounds(date, end_date, start_time, end_time, tz, is_all_day);

    let mut kept = String::new();
    let mut original_attendee_lines: Vec<String> = Vec::new();
    let mut preserved_valarns: Vec<String> = Vec::new();
    let mut original_rrule: Option<&str> = None;
    let mut was_all_day = false;
    let mut in_valarm = false;
    let mut current_valarm: Vec<&str> = Vec::new();
    for line in block.lines() {
        if line == "BEGIN:VALARM" {
            in_valarm = true;
            current_valarm.clear();
            continue;
        }
        if line == "END:VALARM" {
            in_valarm = false;
            // Preserve VALARMs whose ACTION is not DISPLAY — those are managed
            // by other clients (EMAIL, AUDIO) and should survive our edits.
            let is_display = current_valarm
                .iter()
                .any(|l| l.trim().eq_ignore_ascii_case("ACTION:DISPLAY"));
            if !is_display {
                let mut blk = String::from("BEGIN:VALARM\n");
                for vl in &current_valarm {
                    blk.push_str(vl);
                    blk.push('\n');
                }
                blk.push_str("END:VALARM\n");
                preserved_valarns.push(blk);
            }
            continue;
        }
        if in_valarm {
            current_valarm.push(line);
            continue;
        }
        if line == "BEGIN:VEVENT" || line == "END:VEVENT" {
            continue;
        }
        let pname = prop_name(line).to_ascii_uppercase();
        if pname == "ATTENDEE" {
            original_attendee_lines.push(line.to_string());
            continue;
        }
        if pname == "RRULE" {
            original_rrule = line.split_once(':').map(|(_, rule)| rule);
        }
        if pname == "DTSTART" {
            was_all_day = line
                .rsplit_once(':')
                .is_some_and(|(_, value)| !value.contains('T'));
        }
        if REPLACE_PROPS.contains(&pname.as_str()) {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }

    let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut out = String::from("BEGIN:VEVENT\n");
    out.push_str(&kept);
    out.push_str(&format!("DTSTAMP:{}\n", now));
    out.push_str(&format!("LAST-MODIFIED:{}\n", now));
    out.push_str(&format!("SEQUENCE:{}\n", new_sequence));

    if is_all_day {
        out.push_str(&format!("DTSTART;VALUE=DATE:{}\n", dtstart));
        out.push_str(&format!("DTEND;VALUE=DATE:{}\n", dtend));
    } else if tz.is_empty() || tz == "UTC" {
        out.push_str(&format!("DTSTART:{}\n", dtstart));
        out.push_str(&format!("DTEND:{}\n", dtend));
    } else {
        out.push_str(&format!("DTSTART;TZID={}:{}\n", param_value(tz), dtstart));
        out.push_str(&format!("DTEND;TZID={}:{}\n", param_value(tz), dtend));
    }

    if let Some(rec) = recurrence {
        // the rule sent back as it was read stays as written: `RecurrenceInfo` does not hold all a rule may
        // say (BYMONTHDAY=-1, BYWEEKNO, WKST). (UNTIL is of DTSTART's kind: a date or a time.)
        let unchanged = original_rrule.filter(|rule| {
            (rec.until.is_none() || was_all_day == is_all_day)
                && super::parsing::parse_rrule_info(rule) == *rec
        });
        if let Some(rule) = unchanged {
            out.push_str(&format!("RRULE:{rule}\n"));
        } else if FREQS.contains(&rec.freq.to_ascii_uppercase().as_str()) {
            out.push_str(&format!(
                "RRULE:{}\n",
                recurrence_info_to_rrule(rec, tz, is_all_day)
            ));
        }
    }

    if let Some((rid, form)) = target_recurrence_id {
        out.push_str(&form.property("RECURRENCE-ID", rid));
        out.push('\n');
    }

    out.push_str(&format!("SUMMARY:{}\n", escape_ical_text(summary)));
    if !description.is_empty() {
        out.push_str(&format!("DESCRIPTION:{}\n", escape_ical_text(description)));
    }
    if !location.is_empty() {
        out.push_str(&format!("LOCATION:{}\n", escape_ical_text(location)));
    }

    // Attendee smart merge: for known emails, preserve the original line and
    // update only PARTSTAT; for new emails, generate a minimal line.
    for att in attendees {
        let email_lower = att.email.trim().to_lowercase();
        let orig = original_attendee_lines.iter().find(|l| {
            attendee_email(l)
                .map(|e| e.trim().to_lowercase())
                .as_deref()
                == Some(email_lower.as_str())
        });
        if let Some(orig_line) = orig {
            out.push_str(&update_attendee_partstat(
                orig_line,
                &att.partstat.to_ical(),
            ));
        } else {
            let cn = if !att.cn.is_empty() {
                format!(";CN={}", param_value(&att.cn))
            } else {
                String::new()
            };
            out.push_str(&format!(
                "ATTENDEE{};PARTSTAT={}:mailto:{}",
                cn,
                att.partstat.to_ical(),
                raw_value(&att.email)
            ));
        }
        out.push('\n');
    }

    // Emit preserved non-DISPLAY VALARMs (EMAIL, AUDIO) before form-managed ones.
    for valarm in &preserved_valarns {
        out.push_str(valarm);
    }
    for alarm in alarms {
        out.push_str("BEGIN:VALARM\nACTION:DISPLAY\nDESCRIPTION:Reminder\n");
        match alarm.trigger_type.as_str() {
            "absolute" => {
                if let Some(ref dt) = alarm.datetime {
                    out.push_str(&format!("TRIGGER;VALUE=DATE-TIME:{}\n", dt));
                }
            }
            "end" => {
                if let Some(mins) = alarm.minutes {
                    let sign = if mins < 0 { "-" } else { "" };
                    out.push_str(&format!(
                        "TRIGGER;RELATED=END:{}PT{}M\n",
                        sign,
                        mins.unsigned_abs()
                    ));
                }
            }
            _ => {
                if let Some(mins) = alarm.minutes {
                    let sign = if mins < 0 { "-" } else { "" };
                    out.push_str(&format!("TRIGGER:{}PT{}M\n", sign, mins.unsigned_abs()));
                }
            }
        }
        out.push_str("END:VALARM\n");
    }

    out.push_str("END:VEVENT");
    out
}

/// Update an existing event in a VCALENDAR non-destructively.
///
/// Returns None if the target VEVENT is not found (caller should fall back to
/// generate_ical_event).
#[allow(clippy::too_many_arguments)]
pub fn update_vcalendar_event(
    original_ical: &str,
    summary: &str,
    description: &str,
    location: &str,
    date: &str,
    end_date: Option<&str>,
    start_time: Option<&str>,
    end_time: Option<&str>,
    tz: &str,
    is_all_day: bool,
    target_recurrence_id: Option<(&str, &StartForm)>,
    recurrence: Option<&RecurrenceInfo>,
    alarms: &[Alarm],
    attendees: &[Attendee],
) -> Option<String> {
    let text = unfold_lines(original_ical);

    let mut result = String::new();
    let mut search_from = 0;
    let mut found_target = false;

    while let Some(rel_start) = text[search_from..].find("BEGIN:VEVENT") {
        let abs_start = search_from + rel_start;
        result.push_str(&text[search_from..abs_start]);

        let Some(rel_end) = text[abs_start..].find("\nEND:VEVENT") else {
            result.push_str(&text[search_from..]);
            search_from = text.len();
            break;
        };
        let abs_end = abs_start + rel_end + 1 + 10; // '\n' + "END:VEVENT"
        let block = &text[abs_start..abs_end];

        let is_target = if !found_target {
            match target_recurrence_id {
                None => !block
                    .lines()
                    .any(|l| l.starts_with("RECURRENCE-ID:") || l.starts_with("RECURRENCE-ID;")),
                Some((rid, _)) => block.lines().any(|l| {
                    (l.starts_with("RECURRENCE-ID:") || l.starts_with("RECURRENCE-ID;"))
                        && names_occurrence(l, rid)
                }),
            }
        } else {
            false
        };

        if is_target {
            let new_sequence = block
                .lines()
                .find(|l| l.starts_with("SEQUENCE:"))
                .and_then(|l| l.trim_start_matches("SEQUENCE:").parse::<u32>().ok())
                .unwrap_or(0)
                .saturating_add(1);

            let rebuilt = rebuild_vevent(
                block,
                summary,
                description,
                location,
                date,
                end_date,
                start_time,
                end_time,
                tz,
                is_all_day,
                new_sequence,
                target_recurrence_id,
                recurrence,
                alarms,
                attendees,
            );
            result.push_str(&rebuilt);
            result.push('\n');
            found_target = true;
        } else {
            result.push_str(block);
            result.push('\n');
        }
        search_from = abs_end;
    }
    result.push_str(&text[search_from..]);

    if !found_target {
        return None;
    }

    Some(fold_lines(&result))
}

#[cfg(test)]
mod split_tests {
    use super::*;

    const BERLIN: &str = "BEGIN:VTIMEZONE\nTZID:Custom Berlin\nBEGIN:STANDARD\nDTSTART:16011028T030000\nRRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=10\nTZOFFSETFROM:+0200\nTZOFFSETTO:+0100\nEND:STANDARD\nBEGIN:DAYLIGHT\nDTSTART:16010325T020000\nRRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=3\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\nEND:DAYLIGHT\nEND:VTIMEZONE\n";

    /// Several events sharing a VTIMEZONE: each gets it (and only the zones it names), no METHOD, no
    /// other component.
    #[test]
    fn events_carry_the_timezones_they_name() {
        let ics = format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:x\nMETHOD:PUBLISH\nX-WR-CALNAME:Team\n{BERLIN}\
             BEGIN:VTIMEZONE\nTZID:Other\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0300\nTZOFFSETTO:+0300\nEND:STANDARD\nEND:VTIMEZONE\n\
             BEGIN:VTODO\nUID:todo\nEND:VTODO\n\
             BEGIN:VEVENT\nUID:a\nDTSTART;TZID=\"Custom Berlin\":20260702T080000\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:b\nDTSTART;TZID=Custom Berlin:20261124T080000\nDTEND;TZID=Custom Ber\n lin:20261124T090000\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:c\nDTSTART:20261124T080000Z\nEND:VEVENT\nEND:VCALENDAR\n"
        );
        let split = split_vcalendar_into_events(&ics);
        assert!(!split.too_many);
        let events: Vec<(String, String)> = split.events().collect();
        assert_eq!(
            events.iter().map(|(u, _)| u.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        for (uid, wrapped) in &events {
            assert!(!wrapped.contains("METHOD"), "{uid}");
            assert!(!wrapped.contains("VTODO"), "{uid}");
            assert!(!wrapped.contains("TZID:Other"), "{uid}");
            assert!(wrapped.contains("X-WR-CALNAME:Team"), "{uid}");
            assert_eq!(wrapped.contains("TZID:Custom Berlin"), uid != "c", "{uid}");
        }
        // the timezone is used: summer and winter offsets
        let a = crate::caldav::preview_events_from_raw_ical(&events[0].1);
        assert_eq!(a[0].dtstart, "2026-07-02T08:00:00+02:00");
        let b = crate::caldav::preview_events_from_raw_ical(&events[1].1);
        assert_eq!(b[0].dtstart, "2026-11-24T08:00:00+01:00");
        assert_eq!(b[0].dtend.as_deref(), Some("2026-11-24T09:00:00+01:00"));
    }

    /// A recurring event and its overrides (one UID) are one object, the master first, wherever the file
    /// has them; events without UID are objects of their own.
    #[test]
    fn the_events_of_one_uid_are_one_object() {
        let ics = "BEGIN:VCALENDAR\nVERSION:2.0\n\
             BEGIN:VEVENT\nUID:r\nRECURRENCE-ID:20261201T080000Z\nDTSTART:20261201T100000Z\nSUMMARY:Moved\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:x\nDTSTART:20261124T080000Z\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:r\nDTSTART:20261124T080000Z\nRRULE:FREQ=WEEKLY\nSUMMARY:Weekly\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:r\nRECURRENCE-ID:20261208T080000Z\nDTSTART:20261208T090000Z\nSUMMARY:Later\nEND:VEVENT\n\
             BEGIN:VEVENT\nDTSTART:20261124T080000Z\nEND:VEVENT\n\
             BEGIN:VEVENT\nDTSTART:20261125T080000Z\nEND:VEVENT\nEND:VCALENDAR\n";
        let split = split_vcalendar_into_events(ics);
        let objects: Vec<(String, String)> = split.events().collect();
        assert_eq!(objects.len(), 4);
        assert_eq!(objects[0].0, "r");
        assert_eq!(objects[1].0, "x");
        assert_ne!(objects[2].0, objects[3].0, "no UID: a new one each");
        let r = &objects[0].1;
        assert_eq!(r.matches("BEGIN:VEVENT").count(), 3);
        let weekly = r.find("SUMMARY:Weekly").unwrap();
        assert!(weekly < r.find("SUMMARY:Moved").unwrap(), "master first");
        assert!(r.find("SUMMARY:Moved").unwrap() < r.find("SUMMARY:Later").unwrap());
        // the object reads as the recurring event with its overrides
        let events = crate::caldav::CalDavClient::events_from_raw_ical(
            r,
            NaiveDate::from_ymd_opt(2026, 11, 24).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
        );
        let mut starts: Vec<(String, String)> =
            events.into_iter().map(|e| (e.dtstart, e.summary)).collect();
        starts.sort();
        assert_eq!(
            starts,
            [
                ("2026-11-24T08:00:00Z".to_string(), "Weekly".to_string()),
                ("2026-12-01T10:00:00Z".to_string(), "Moved".to_string()),
                ("2026-12-08T09:00:00Z".to_string(), "Later".to_string()),
            ]
        );
        let preview = crate::caldav::preview_events_from_raw_ical(r);
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0].summary, "Weekly");

        // the limit counts events, overrides each
        let mut many = String::from(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:m\nDTSTART:20261124T080000Z\nRRULE:FREQ=DAILY\nEND:VEVENT\n",
        );
        for i in 1..=MAX_IMPORT_EVENTS {
            many.push_str(&format!(
                "BEGIN:VEVENT\nUID:m\nRECURRENCE-ID:{}\nDTSTART:20261124T080000Z\nEND:VEVENT\n",
                (NaiveDate::from_ymd_opt(2026, 11, 24).unwrap()
                    + chrono::TimeDelta::days(i as i64))
                .format("%Y%m%dT080000Z")
            ));
        }
        many.push_str("END:VCALENDAR\n");
        assert!(split_vcalendar_into_events(&many).too_many);
    }

    /// Every ORGANIZER and ATTENDEE of the events gets SCHEDULE-AGENT=CLIENT (an existing one replaced),
    /// folded and quoted ones included; nothing else changes, and the lines are folded again.
    #[test]
    fn imported_attendees_are_not_scheduled_by_the_server() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261124T080000Z\r\n\
            DESCRIPTION:ATTENDEE;X=1:not a property\\, \"quoted\r\n\
            ORGANIZER;CN=\"Boss: The; Big\";schedule-agent=SERVER:mailto:boss@example\r\n \
            .com\r\n\
            ATTENDEE;CN=\"Doe\r\n ; Jane: CEO\";SCHEDULE-AGENT=NONE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE;ROLE=REQ-PA\r\n\
            \x20RTICIPANT:mailto:jane.doe.with.a.long.address@example.com\r\n\
            attendee:mailto:plain@example.com\r\n\
            BEGIN:VALARM\r\nACTION:EMAIL\r\nATTENDEE:mailto:me@example.com\r\nEND:VALARM\r\n\
            END:VEVENT\r\nEND:VCALENDAR\r\n";
        let out = without_server_scheduling(ics);
        for line in out.split("\r\n") {
            assert!(line.len() <= 75, "{line:?}");
        }
        let lines = unfold(&out);
        let find = |prefix: &str| -> Vec<&str> {
            lines
                .iter()
                .filter(|l| l.to_ascii_uppercase().starts_with(prefix))
                .map(String::as_str)
                .collect()
        };
        assert_eq!(
            find("ORGANIZER"),
            ["ORGANIZER;CN=\"Boss: The; Big\";SCHEDULE-AGENT=CLIENT:mailto:boss@example.com"]
        );
        assert_eq!(
            find("ATTENDEE"),
            [
                "ATTENDEE;CN=\"Doe; Jane: CEO\";PARTSTAT=NEEDS-ACTION;RSVP=TRUE;ROLE=REQ-PARTICIPANT;SCHEDULE-AGENT=CLIENT:mailto:jane.doe.with.a.long.address@example.com",
                "attendee;SCHEDULE-AGENT=CLIENT:mailto:plain@example.com",
                // the alarm's recipient: the parameter means nothing there
                "ATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:me@example.com",
            ]
        );
        assert_eq!(
            find("DESCRIPTION"),
            ["DESCRIPTION:ATTENDEE;X=1:not a property\\, \"quoted"]
        );

        // still read as before (the reader knows upper-case ATTENDEE only)
        let event = &crate::caldav::preview_events_from_raw_ical(&out)[0];
        let emails: Vec<&str> = event.attendees.iter().map(|a| a.email.as_str()).collect();
        assert_eq!(emails, ["jane.doe.with.a.long.address@example.com"]);
        assert_eq!(event.attendees[0].cn, "Doe; Jane: CEO");
    }

    /// The objects an import PUTs for a file.
    fn imported(ics: &str) -> Vec<String> {
        split_vcalendar_into_events(ics)
            .events()
            .map(|(_, wrapped)| without_server_scheduling(&wrapped))
            .collect()
    }

    /// Every line any reader could take for an ORGANIZER or ATTENDEE carries SCHEDULE-AGENT=CLIENT and
    /// no other SCHEDULE-AGENT, and no reader sees a line break Caley did not.
    fn assert_unscheduled(object: &str) {
        assert!(
            !object
                .replace("\r\n", "")
                .chars()
                .any(|c| c.is_control() && c != '\t'),
            "{object:?}"
        );
        for line in unfold(object) {
            // case-insensitively and wherever it is: a lenient reader's view
            let upper = line.to_ascii_uppercase();
            if is_scheduling_property(&line) {
                assert_eq!(upper.matches("SCHEDULE-AGENT").count(), 1, "{line}");
                assert!(upper.contains(";SCHEDULE-AGENT=CLIENT:"), "{line}");
            }
        }
    }

    /// A case-insensitive reader (sabre/vobject, Stalwart) reads `end:valarm` as the alarm's end: the
    /// ORGANIZER and ATTENDEE after it are the event's, and are not scheduled either.
    #[test]
    fn lower_case_delimiters_hide_no_attendee() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261124T080000Z\r\n\
            SUMMARY:Pay now\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nend:valarm\r\n\
            ORGANIZER:mailto:victim@example.com\r\nATTENDEE:mailto:target@example.com\r\n\
            begin:valarm\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let objects = imported(ics);
        assert_eq!(objects.len(), 1);
        assert_unscheduled(&objects[0]);
        assert!(
            objects[0].contains("ATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:target@example.com"),
            "{}",
            objects[0]
        );
        assert!(objects[0].contains("ORGANIZER;SCHEDULE-AGENT=CLIENT:mailto:victim@example.com"));
    }

    /// A lower-case component at the calendar's level is a component, not a calendar-level line copied
    /// into every object; unknown calendar-level lines and any METHOD stay out.
    #[test]
    fn calendar_level_lines_carry_no_component() {
        let ics = "BEGIN:VCALENDAR\nVERSION:2.0\nmethod:REQUEST\nMethod:PUBLISH\nCALSCALE:GREGORIAN\n\
            X-WR-TIMEZONE:Europe/Berlin\nATTENDEE:mailto:top@example.com\nbegin:vevent\nUID:s\n\
            ATTENDEE:mailto:t@example.com\nend:vevent\nBEGIN:VEVENT\nUID:b\nDTSTART:20261124T080000Z\n\
            END:VEVENT\nEND:VCALENDAR\n";
        let objects = imported(ics);
        assert_eq!(objects.len(), 2, "{objects:?}");
        for object in &objects {
            assert_unscheduled(object);
            let upper = object.to_ascii_uppercase();
            assert!(!upper.contains("METHOD"), "{object}");
            assert!(!upper.contains("TOP@EXAMPLE.COM"), "{object}");
            assert!(object.contains("CALSCALE:GREGORIAN\r\n"), "{object}");
            assert!(
                object.contains("X-WR-TIMEZONE:Europe/Berlin\r\n"),
                "{object}"
            );
        }
        assert!(objects[0].contains("ATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:t@example.com"));
        assert!(!objects[1].to_ascii_uppercase().contains("ATTENDEE"));
    }

    /// A line whose parameters readers could read differently is left out; a mixed-case name is
    /// rewritten; a bare CR is a line break (as ical4j and vobject read it), other controls are dropped.
    #[test]
    fn ambiguous_lines_are_rewritten_or_left_out() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:q\r\nDTSTART:20261124T080000Z\r\n\
            ATTENDEE;CN=\"Open:mailto:hidden@example.com\r\n\
            ATTENDEE;CN=a\"b;X=\":mailto:odd@example.com\r\n\
            Attendee;Cn=Mixed;Schedule-Agent=SERVER:mailto:mixed@example.com\r\n\
            grp.ATTENDEE:mailto:group@example.com\r\n\
            DESCRIPTION:hello\rATTENDEE:mailto:cr@example.com\r\n\
            SUMMARY:a\x0bATTENDEE:mailto:vt@example.com\x00\r\n\
            END:VEVENT\r\nEND:VCALENDAR\r\n";
        let objects = imported(ics);
        assert_eq!(objects.len(), 1);
        let object = &objects[0];
        assert_unscheduled(object);
        assert!(!object.contains("hidden@example.com"), "{object}");
        assert!(!object.contains("odd@example.com"), "{object}");
        assert!(
            object.contains("Attendee;Cn=Mixed;SCHEDULE-AGENT=CLIENT:mailto:mixed@example.com")
        );
        assert!(object.contains("grp.ATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:group@example.com"));
        assert!(object.contains(
            "\r\nDESCRIPTION:hello\r\nATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:cr@example.com\r\n"
        ));
        // a vertical tab is no line break to the CalDAV servers' readers: dropped, the line stays text
        assert!(
            object.contains("\r\nSUMMARY:aATTENDEE:mailto:vt@example.com\r\n"),
            "{object}"
        );
    }

    /// A large calendar-level part is not copied into every event, and the events are bounded.
    #[test]
    fn a_file_is_held_once() {
        let mut ics = format!("BEGIN:VCALENDAR\nX-PAD:{}\n", "x".repeat(100_000));
        ics.push_str(&format!(
            "BEGIN:VTIMEZONE\nTZID:Big\nX-PAD:{}\nEND:VTIMEZONE\n",
            "y".repeat(50_000)
        ));
        for i in 0..MAX_IMPORT_EVENTS {
            ics.push_str(&format!(
                "BEGIN:VEVENT\nUID:e{i}\nDTSTART;TZID=Big:20261124T080000\nEND:VEVENT\n"
            ));
        }
        ics.push_str("END:VCALENDAR\n");
        let split = split_vcalendar_into_events(&ics);
        assert!(!split.too_many);
        let largest = split.events().map(|(_, w)| w.len()).max().unwrap();
        assert!(largest < 200, "{largest}");
        assert_eq!(split.events().count(), MAX_IMPORT_EVENTS);

        let more = ics.replace(
            "END:VCALENDAR\n",
            "BEGIN:VEVENT\nUID:one-more\nEND:VEVENT\nEND:VCALENDAR\n",
        );
        assert!(split_vcalendar_into_events(&more).too_many);
    }
}

#[cfg(test)]
mod injection_tests {
    use super::*;
    use crate::caldav::PartStat;

    /// The property names of an object's lines, each line ended by CRLF and holding no other break.
    fn names(ical: &str) -> Vec<String> {
        let body = ical.strip_suffix("\r\n").expect("ends with CRLF");
        body.split("\r\n")
            .map(|line| {
                assert!(!line.contains(['\r', '\n']), "{line:?}");
                assert!(!line.chars().any(|c| c.is_control()), "{line:?}");
                line.split([';', ':']).next().unwrap().to_string()
            })
            .collect()
    }

    /// A rule that is sent back as it was read stays as it is written, what Caley does not read of it
    /// included; a changed one, or one whose UNTIL is no longer of DTSTART's kind, is written anew.
    #[test]
    fn an_unchanged_rule_stays_as_written() {
        let stored = "FREQ=MONTHLY;WKST=MO;BYMONTHDAY=-1;UNTIL=20271231T080000Z";
        let ical = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART;TZID=Europe/Berlin:20261130T090000\r\n\
             RRULE:{stored}\r\nSUMMARY:Pay\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let read = crate::caldav::parsing::parse_rrule_info(stored);
        let edit = |rule: &RecurrenceInfo, all_day: bool| {
            update_vcalendar_event(
                &ical,
                "Pay rent",
                "",
                "",
                "2026-11-30",
                None,
                Some("09:00"),
                Some("09:30"),
                "Europe/Berlin",
                all_day,
                None,
                Some(rule),
                &[],
                &[],
            )
            .unwrap()
        };
        let same = edit(&read, false);
        assert!(same.contains(&format!("\r\nRRULE:{stored}\r\n")), "{same}");
        let other = edit(
            &RecurrenceInfo {
                interval: 2,
                ..read.clone()
            },
            false,
        );
        assert!(
            other.contains("\r\nRRULE:FREQ=MONTHLY;INTERVAL=2;UNTIL=20271231T080000Z\r\n"),
            "{other}"
        );
        assert!(!edit(&read, true).contains(stored));
    }

    /// Values from the event form never start a line of their own, whatever they hold.
    #[test]
    fn form_values_add_no_lines() {
        let recurrence = RecurrenceInfo {
            freq: "weekly".into(),
            interval: 1,
            until: Some("20261231".into()),
            count: None,
            by_day: vec!["MO".into(), "MO\r\nATTENDEE:mailto:x@evil.example".into()],
            by_month_day: vec![],
            by_month: vec![],
            by_set_pos: vec![],
        };
        let attendee = Attendee {
            cn: "Bob\r\nORGANIZER:mailto:x@evil.example;\"q\"".into(),
            email: "bob@example.com\r\nX-INJ:1".into(),
            partstat: PartStat::Accepted,
        };
        let ical = generate_ical_event(
            "u1\r\nX-INJ:1",
            "Hi\rATTENDEE:mailto:x@evil.example",
            "a\r\nb\x0bc",
            "here\nATTENDEE:mailto:x@evil.example",
            "2026-12-01",
            None,
            Some("10:00"),
            Some("11:00"),
            "Europe/Berlin\r\nATTENDEE:mailto:x@evil.example",
            false,
            None,
            Some(&recurrence),
            &[],
            std::slice::from_ref(&attendee),
        );
        let names = names(&ical);
        assert_eq!(
            names.iter().filter(|n| *n == "ATTENDEE").count(),
            1,
            "{ical}"
        );
        assert!(
            !names.iter().any(|n| n == "ORGANIZER" || n == "X-INJ"),
            "{ical}"
        );
        assert!(
            ical.contains("\r\nRRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20261231\r\n"),
            "{ical}"
        );
        assert!(ical.contains("\r\nDESCRIPTION:a\\nbc\r\n"), "{ical}");
        assert!(ical.contains(
            "ATTENDEE;CN=\"BobORGANIZER:mailto:x@evil.example;q\";PARTSTAT=ACCEPTED:mailto:bob@example.comX-INJ:1\r\n"
        ));

        // an edit writes them the same way
        let edited = update_vcalendar_event(
            &ical,
            "s",
            "",
            "",
            "2026-12-01",
            None,
            Some("10:00"),
            Some("11:00"),
            "Europe/Berlin\nX-INJ:1",
            false,
            None,
            Some(&recurrence),
            &[],
            &[Attendee {
                email: "new@example.com\nX-INJ:1".into(),
                ..attendee
            }],
        )
        .unwrap();
        let names = super::injection_tests::names(&edited);
        assert!(
            !names.iter().any(|n| n == "X-INJ" || n == "ORGANIZER"),
            "{edited}"
        );

        // a zone named as the master's DTSTART form, or a client's
        let line = StartForm::Zoned("Berlin\r\nX-INJ:1;\"x\"".into())
            .property("EXDATE", "2026-12-01T10:00:00");
        assert_eq!(line, "EXDATE;TZID=\"BerlinX-INJ:1;x\":20261201T100000");
    }

    #[test]
    fn zones_and_rules_from_a_client_are_checked() {
        for ok in [
            "",
            "UTC",
            "Europe/Berlin",
            "Etc/GMT+5",
            "America/Ciudad_Juarez",
            "Future/New_Zone",
        ] {
            assert!(zone_is_valid(ok), "{ok}");
        }
        for bad in [
            "Europe/Berlin\r\nX:1",
            "A;B",
            "A:B",
            "Berlin \"x\"",
            &"A".repeat(65),
        ] {
            assert!(!zone_is_valid(bad), "{bad}");
        }
        let rule = |freq: &str, by_day: &[&str], until: Option<&str>| RecurrenceInfo {
            freq: freq.into(),
            interval: 1,
            until: until.map(Into::into),
            count: None,
            by_day: by_day.iter().map(|d| d.to_string()).collect(),
            by_month_day: vec![],
            by_month: vec![],
            by_set_pos: vec![],
        };
        assert!(recurrence_is_valid(&rule(
            "WEEKLY",
            &["MO", "-1FR", "+2tu"],
            Some("2026-12-31")
        )));
        assert!(recurrence_is_valid(&rule(
            "monthly",
            &[],
            Some("2026-12-31 23:59:59")
        )));
        assert!(recurrence_is_valid(&rule(
            "DAILY",
            &[],
            Some("20261231T100000Z")
        )));
        assert!(recurrence_is_valid(&rule("", &[], None)));
        assert!(!recurrence_is_valid(&rule("WEEKLY\r\nX:1", &[], None)));
        assert!(!recurrence_is_valid(&rule("FORTNIGHTLY", &[], None)));
        assert!(!recurrence_is_valid(&rule("WEEKLY", &["MO;COUNT=1"], None)));
        assert!(!recurrence_is_valid(&rule("WEEKLY", &["ä"], None)));
        assert!(!recurrence_is_valid(&rule("WEEKLY", &[], Some("2026;X=1"))));
    }
}

#[cfg(test)]
mod bounds_tests {
    use super::event_bounds;

    #[test]
    fn an_all_day_event_ends_the_day_after_its_last() {
        let one = event_bounds("2026-12-01", None, None, None, "Europe/Berlin", true);
        assert_eq!(one, ("20261201".into(), "20261202".into()));
        let three = event_bounds(
            "2026-12-01",
            Some("2026-12-03"),
            None,
            None,
            "Europe/Berlin",
            true,
        );
        assert_eq!(three, ("20261201".into(), "20261204".into()));
        // an end before the start is the start's day
        let back = event_bounds("2026-12-05", Some("2026-12-01"), None, None, "", true);
        assert_eq!(back, ("20261205".into(), "20261206".into()));
    }

    #[test]
    fn a_timed_event_ends_on_its_end_date() {
        let span = event_bounds(
            "2026-12-01",
            Some("2026-12-03"),
            Some("09:00"),
            Some("17:30"),
            "Europe/Berlin",
            false,
        );
        assert_eq!(span, ("20261201T090000".into(), "20261203T173000".into()));
        let utc = event_bounds(
            "2026-12-01",
            None,
            Some("09:00"),
            Some("10:00"),
            "UTC",
            false,
        );
        assert_eq!(utc, ("20261201T090000Z".into(), "20261201T100000Z".into()));
    }

    #[test]
    fn without_an_end_date_a_night_runs_into_the_next_day() {
        let night = event_bounds("2026-12-01", None, Some("22:00"), Some("02:00"), "", false);
        assert_eq!(
            night,
            ("20261201T220000Z".into(), "20261202T020000Z".into())
        );
    }

    /// The form's date is any date chrono parses; its last one has no next day, which is no panic.
    #[test]
    fn the_last_date_chrono_knows_is_no_panic() {
        let last = chrono::NaiveDate::MAX.format("%Y-%m-%d").to_string();
        let all_day = event_bounds(&last, None, None, None, "", true);
        assert_eq!(all_day.0, all_day.1);
        let night = event_bounds(&last, None, Some("22:00"), Some("02:00"), "", false);
        assert_eq!(night.0, night.1);
    }
}

/// Naming one occurrence of a series: EXDATE (deleting it) and RECURRENCE-ID (editing it).
#[cfg(test)]
mod occurrence_tests {
    use super::*;

    fn series(dtstart: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:u\r\n{dtstart}\r\n\
             RRULE:FREQ=DAILY\r\nSUMMARY:S\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        )
    }

    fn exdates(ical: &str) -> Vec<&str> {
        ical.lines().filter(|l| l.starts_with("EXDATE")).collect()
    }

    #[test]
    fn an_exdate_takes_the_form_of_the_series_start() {
        // floating: the client sends no zone (the server's default is UTC), the EXDATE stays floating
        let ical = add_exdate(
            &series("DTSTART:20261202T063000"),
            "2026-12-04T06:30:00",
            "UTC",
        );
        assert_eq!(exdates(&ical), ["EXDATE:20261204T063000"]);
        let ical = add_exdate(
            &series("DTSTART;TZID=Europe/Berlin:20261201T100000"),
            "2026-12-03T10:00:00+01:00",
            "Europe/Berlin",
        );
        assert_eq!(
            exdates(&ical),
            ["EXDATE;TZID=Europe/Berlin:20261203T100000"]
        );
        // the master's TZID, not the zone the client names
        let ical = add_exdate(
            &series("DTSTART;TZID=\"W. Europe Standard Time\":20261201T100000"),
            "2026-12-03T10:00:00+01:00",
            "Europe/Berlin",
        );
        assert_eq!(
            exdates(&ical),
            ["EXDATE;TZID=W. Europe Standard Time:20261203T100000"]
        );
        let ical = add_exdate(
            &series("DTSTART:20261201T100000Z"),
            "2026-12-03T10:00:00Z",
            "UTC",
        );
        assert_eq!(exdates(&ical), ["EXDATE:20261203T100000Z"]);
        let ical = add_exdate(&series("DTSTART;VALUE=DATE:20261201"), "2026-12-03", "");
        assert_eq!(exdates(&ical), ["EXDATE;VALUE=DATE:20261203"]);
    }

    fn starts(ical: &str) -> Vec<(String, String)> {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        crate::caldav::CalDavClient::events_from_raw_ical(ical, day(1), day(10))
            .into_iter()
            .map(|e| (e.summary, e.dtstart))
            .collect()
    }

    #[test]
    fn an_override_of_a_floating_series_replaces_its_occurrence() {
        let master = series("DTSTART:20261208T063000");
        let form = master_start_form(&master).unwrap();
        assert_eq!(form, StartForm::Floating);
        // saved in the browser's zone, it is still named in floating time
        let override_ical = generate_ical_event(
            "u",
            "Moved",
            "",
            "",
            "2026-12-09",
            None,
            Some("08:00"),
            Some("09:00"),
            "Europe/Berlin",
            false,
            Some(("2026-12-09T06:30:00", &form)),
            None,
            &[],
            &[],
        );
        assert!(
            override_ical.contains("\r\nRECURRENCE-ID:20261209T063000\r\n"),
            "{override_ical}"
        );
        let vevent = extract_vevent_block(&override_ical);
        let ical = add_recurrence_override(&master, &vevent, "2026-12-09T06:30:00");
        let got = starts(&ical);
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0], ("S".into(), "2026-12-08T06:30:00".into()));
        assert_eq!(got[1].0, "Moved");
        assert_eq!(got[2], ("S".into(), "2026-12-10T06:30:00".into()));
        // deleting that occurrence drops the override and names it floating
        let ical = add_exdate(&ical, "2026-12-09T06:30:00", "");
        assert_eq!(exdates(&ical), ["EXDATE:20261209T063000"]);
        assert_eq!(starts(&ical).len(), 2);
    }

    fn extract_vevent_block(ical: &str) -> String {
        let start = ical.find("BEGIN:VEVENT").unwrap();
        let end = ical.find("END:VEVENT").unwrap() + "END:VEVENT".len();
        ical[start..end].to_string()
    }
}

/// Two occurrences on one day: deleting or editing one leaves the other's override alone.
#[cfg(test)]
mod same_day_tests {
    use super::*;

    const TWICE_A_DAY: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:u\r\n\
        DTSTART;TZID=Europe/Berlin:20261201T090000\r\nRRULE:FREQ=DAILY;BYHOUR=9,17\r\nSUMMARY:S\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:u\r\nRECURRENCE-ID;TZID=Europe/Berlin:20261203T170000\r\n\
        DTSTART;TZID=Europe/Berlin:20261203T180000\r\nSUMMARY:Evening moved\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn deleting_one_occurrence_keeps_the_other_overrides_of_its_day() {
        let ical = add_exdate(TWICE_A_DAY, "2026-12-03T09:00:00+01:00", "Europe/Berlin");
        assert!(ical.contains("Evening moved"), "{ical}");
        // the overridden one itself goes, its override with it
        let ical = add_exdate(TWICE_A_DAY, "2026-12-03T17:00:00+01:00", "Europe/Berlin");
        assert!(!ical.contains("Evening moved"), "{ical}");
    }

    #[test]
    fn editing_one_occurrence_replaces_only_its_own_override() {
        let form = master_start_form(TWICE_A_DAY).unwrap();
        let morning = generate_ical_event(
            "u",
            "Morning moved",
            "",
            "",
            "2026-12-03",
            None,
            Some("10:00"),
            Some("11:00"),
            "Europe/Berlin",
            false,
            Some(("2026-12-03T09:00:00+01:00", &form)),
            None,
            &[],
            &[],
        );
        let vevent = extract_vevent_block(&morning);
        let ical = add_recurrence_override(TWICE_A_DAY, &vevent, "2026-12-03T09:00:00+01:00");
        assert!(
            ical.contains("Evening moved") && ical.contains("Morning moved"),
            "{ical}"
        );
        // and an edit of the morning's override in place leaves the evening's
        let edited = update_vcalendar_event(
            &ical,
            "Morning again",
            "",
            "",
            "2026-12-03",
            None,
            Some("10:30"),
            Some("11:00"),
            "Europe/Berlin",
            false,
            Some(("2026-12-03T09:00:00+01:00", &form)),
            None,
            &[],
            &[],
        )
        .unwrap();
        assert!(
            edited.contains("Evening moved") && edited.contains("Morning again"),
            "{edited}"
        );
        assert!(!edited.contains("Morning moved"), "{edited}");
    }

    #[test]
    fn an_override_in_another_form_is_still_found() {
        // another client's RECURRENCE-ID in UTC (16:00Z is 17:00 in Berlin in December)
        let utc = TWICE_A_DAY.replace(
            "RECURRENCE-ID;TZID=Europe/Berlin:20261203T170000",
            "RECURRENCE-ID:20261203T160000Z",
        );
        assert!(add_exdate(&utc, "2026-12-03T09:00:00+01:00", "").contains("Evening moved"));
        assert!(!add_exdate(&utc, "2026-12-03T17:00:00+01:00", "").contains("Evening moved"));
        // an older Caley's override of a floating series, written with a Z: the same wall clock
        let old = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART:20261201T063000\r\nRRULE:FREQ=DAILY\r\n\
            END:VEVENT\r\nBEGIN:VEVENT\r\nUID:u\r\nRECURRENCE-ID:20261203T063000Z\r\nDTSTART:20261203T080000\r\n\
            SUMMARY:Moved\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(!add_exdate(old, "2026-12-03T06:30:00", "").contains("Moved"));
    }

    fn extract_vevent_block(ical: &str) -> String {
        let start = ical.find("BEGIN:VEVENT").unwrap();
        let end = ical.find("END:VEVENT").unwrap() + "END:VEVENT".len();
        ical[start..end].to_string()
    }
}
