//! Invitations as calendars exchange them (iTIP, RFC 5546), on the text alone: what an invitation, a change or a
//! cancellation in a mail says, how the user's copy of the event changes by it, and the answer that goes back.
//! Nothing here sends or stores anything (`calendar/invitations.rs` does).
//!
//! The copy written to the user's calendar carries `SCHEDULE-AGENT=CLIENT` (`without_server_scheduling`): Caley
//! mails the answer itself, since servers differ in whether they would. Which version of the invitation it holds is
//! noted in `X-CALEY-INVITED` on each VEVENT, as the user's own edits of the copy raise its SEQUENCE.

use chrono::{TimeZone, Utc};

use super::PartStat;
use super::generation::{
    StartForm, delimiter, fold_lines, master_start_form, normalise_breaks, param_value,
    split_property, split_vcalendar_into_events, unfold, without_server_scheduling,
};
use super::parsing::{
    ResolvedTz, TzResolver, naive_to_utc_timestamp, parse_dtstart, unescape_ical_text,
    without_mailto,
};

const INVITED: &str = "X-CALEY-INVITED";
/// Names and addresses are cut at this many characters where they leave this module.
const MAX_NAME: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// an invitation, or a change of one
    Request,
    /// the organizer called it off (or took the guest out)
    Cancel,
}

/// A calendar user, by address (as written; compared without case).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub email: String,
}

/// An invitation's version (RFC 5546 2.1.5): SEQUENCE, then DTSTAMP (UTC, so its text sorts).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub sequence: u32,
    pub stamp: String,
}

/// What a calendar file sent by mail asks of the user: one event of one organizer.
pub struct Itip {
    pub method: Method,
    pub uid: String,
    pub organizer: Person,
    pub version: Version,
    /// the event as a calendar object (one VCALENDAR without METHOD)
    pub ical: String,
    /// it is about single occurrences of a series only: each named by its RECURRENCE-ID, no master among them
    pub occurrences_only: bool,
}

/// How an invitation relates to the copy in the user's calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// the calendar has nothing of it
    New,
    /// it is newer than the copy
    Newer,
    /// the copy is of this version
    Same,
    /// the copy is of a later version
    Older,
}

/// A calendar object as its unfolded lines: what is around the VEVENTs, and each of them with its delimiters.
#[derive(Clone)]
struct Object {
    before: Vec<String>,
    events: Vec<Vec<String>>,
}

impl Object {
    fn read(ical: &str) -> Self {
        let mut object = Object {
            before: Vec::new(),
            events: Vec::new(),
        };
        let mut event: Option<Vec<String>> = None;
        for line in unfold(&normalise_breaks(ical)) {
            if line.trim().is_empty() || delimiter(&line, "END:").as_deref() == Some("VCALENDAR") {
                continue;
            }
            if let Some(lines) = event.as_mut() {
                let ends = delimiter(&line, "END:").as_deref() == Some("VEVENT");
                lines.push(line);
                if ends {
                    object.events.extend(event.take());
                }
            } else if delimiter(&line, "BEGIN:").as_deref() == Some("VEVENT") {
                event = Some(vec![line]);
            } else {
                object.before.push(line);
            }
        }
        object
    }

    fn write(&self) -> String {
        let mut out = String::new();
        for line in self.before.iter().chain(self.events.iter().flatten()) {
            out.push_str(&fold_lines(line));
        }
        out.push_str("END:VCALENDAR\r\n");
        out
    }

    fn master(&self) -> Option<&Vec<String>> {
        self.events
            .iter()
            .find(|e| prop(e, "RECURRENCE-ID").is_none())
    }

    /// Adds the VTIMEZONEs of `other` this object has not.
    fn take_timezones(&mut self, other: &Object) {
        let have = timezones(&self.before);
        for (tzid, lines) in timezones(&other.before) {
            if !have.iter().any(|(id, _)| *id == tzid) {
                self.before.extend(lines);
            }
        }
    }
}

/// The VTIMEZONEs among calendar-level lines, by TZID.
fn timezones(lines: &[String]) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    let mut zone: Option<Vec<String>> = None;
    for line in lines {
        if delimiter(line, "BEGIN:").as_deref() == Some("VTIMEZONE") {
            zone = Some(Vec::new());
        }
        if let Some(z) = zone.as_mut() {
            z.push(line.clone());
        }
        if delimiter(line, "END:").as_deref() == Some("VTIMEZONE")
            && let Some(z) = zone.take()
        {
            let tzid = z.iter().find_map(|l| value(l, "TZID").map(str::to_owned));
            found.extend(tzid.map(|id| (id, z)));
        }
    }
    found
}

/// The property name of a line, without a group prefix.
fn name(line: &str) -> &str {
    let end = line.find([';', ':']).unwrap_or(line.len());
    let name = line[..end].trim();
    name.rsplit_once('.').map_or(name, |(_, n)| n)
}

/// The value of a line, if it is the property `of`.
fn value<'a>(line: &'a str, of: &str) -> Option<&'a str> {
    name(line)
        .eq_ignore_ascii_case(of)
        .then(|| split_property(line).map(|(_, v)| v[1..].trim()))
        .flatten()
}

fn param<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    split_property(line)?.0.into_iter().skip(1).find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().trim_matches('"'))
    })
}

/// The indexes of a VEVENT's own lines: not its delimiters, nor what is in its alarms.
fn own_lines(event: &[String]) -> Vec<usize> {
    let mut depth = 0usize;
    let mut own = Vec::new();
    for (i, line) in event.iter().enumerate() {
        if delimiter(line, "BEGIN:").is_some() {
            depth += 1;
        } else if delimiter(line, "END:").is_some() {
            depth = depth.saturating_sub(1);
        } else if depth == 1 {
            own.push(i);
        }
    }
    own
}

fn prop<'a>(event: &'a [String], of: &str) -> Option<&'a str> {
    own_lines(event)
        .into_iter()
        .map(|i| event[i].as_str())
        .find(|l| name(l).eq_ignore_ascii_case(of))
}

/// The address an ORGANIZER or ATTENDEE line names: its `mailto:`, else its EMAIL parameter (RFC 7986, where the
/// value is a server's own name for the person).
fn address(line: &str) -> Option<String> {
    let (_, value) = split_property(line)?;
    let email = without_mailto(value[1..].trim());
    let email = if email.contains('@') && !email.contains([':', '/']) {
        email
    } else {
        param(line, "EMAIL").map(without_mailto)?
    };
    let email = email.trim();
    // what could not be written to is nobody's address (and never reaches a mail's header)
    (email.contains('@')
        && email.len() <= 254
        && !email.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"')
        }))
    .then(|| email.to_owned())
}

fn person(line: &str) -> Option<Person> {
    Some(Person {
        name: unescape_ical_text(param(line, "CN").unwrap_or(""))
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_NAME)
            .collect(),
        email: address(line)?,
    })
}

fn same_address(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The organizer an object names (of its first VEVENT that has one).
pub fn organizer(ical: &str) -> Option<Person> {
    let object = Object::read(ical);
    object
        .events
        .iter()
        .find_map(|e| person(prop(e, "ORGANIZER")?))
}

/// The guests of an event, each once, over all its VEVENTs.
pub fn guests(ical: &str) -> Vec<(Person, PartStat)> {
    let mut found: Vec<(Person, PartStat)> = Vec::new();
    for event in &Object::read(ical).events {
        for i in own_lines(event) {
            if !name(&event[i]).eq_ignore_ascii_case("ATTENDEE") {
                continue;
            }
            if let Some(p) = person(&event[i])
                && !found.iter().any(|(f, _)| same_address(&f.email, &p.email))
            {
                found.push((p, answer_on(&event[i])));
            }
        }
    }
    found
}

fn answer_on(line: &str) -> PartStat {
    PartStat::from_ical(&param(line, "PARTSTAT").unwrap_or("").to_ascii_uppercase())
}

/// Whether the calendar server answers for the user when they change their part in this copy (RFC 6638 7.1): an
/// ORGANIZER that is not left to the client.
pub fn is_scheduled_by_server(ical: &str) -> bool {
    Object::read(ical).events.iter().any(|e| {
        prop(e, "ORGANIZER").is_some_and(|l| {
            param(l, "SCHEDULE-AGENT").is_none_or(|a| a.eq_ignore_ascii_case("SERVER"))
        })
    })
}

/// Whether Caley wrote this copy from an invitation.
pub fn is_noted(ical: &str) -> bool {
    Object::read(ical)
        .events
        .iter()
        .any(|e| prop(e, INVITED).is_some())
}

fn version(event: &[String]) -> Version {
    // the version the copy was made from, before the user's own edits of it
    if let Some((sequence, stamp)) = prop(event, INVITED)
        .and_then(|l| value(l, INVITED))
        .and_then(|v| v.split_once('/'))
        && let Ok(sequence) = sequence.parse()
    {
        return Version {
            sequence,
            stamp: stamp.to_owned(),
        };
    }
    let text = |of: &str| {
        prop(event, of)
            .and_then(|l| value(l, of))
            .unwrap_or("")
            .to_owned()
    };
    Version {
        sequence: text("SEQUENCE").parse().unwrap_or(0),
        stamp: text("DTSTAMP")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(16)
            .collect(),
    }
}

/// Which occurrence a VEVENT is about, comparable between two copies that may write it differently (in UTC, in the
/// series' zone); `None`: the series, or an event that does not repeat.
fn occurrence(event: &[String]) -> Option<String> {
    let line = prop(event, "RECURRENCE-ID")?;
    let raw = value(line, "RECURRENCE-ID")?;
    let Some(at) = parse_dtstart(raw) else {
        return Some(raw.to_owned());
    };
    let zone = TzResolver::new(Vec::new()).resolve(param(line, "TZID"), at, raw.ends_with('Z'));
    Some(match zone {
        ResolvedTz::Floating => at.format("%Y%m%dT%H%M%S").to_string(),
        zone => naive_to_utc_timestamp(at, &zone).to_string(),
    })
}

/// The METHOD of a calendar file: a property of the VCALENDAR itself.
fn method_of(ics: &str) -> Option<String> {
    let mut depth = 0usize;
    unfold(&normalise_breaks(ics)).iter().find_map(|line| {
        if delimiter(line, "BEGIN:").is_some() {
            depth += 1;
        } else if delimiter(line, "END:").is_some() {
            depth = depth.saturating_sub(1);
        } else if depth == 1 {
            return value(line, "METHOD").map(str::to_ascii_uppercase);
        }
        None
    })
}

/// Reads an invitation or a cancellation: a file with that METHOD, one event and one organizer. Anything else (a
/// file to import, an answer, several events) is `None`.
pub fn read(ics: &str) -> Option<Itip> {
    let method = match method_of(ics)?.as_str() {
        "REQUEST" => Method::Request,
        "CANCEL" => Method::Cancel,
        _ => return None,
    };
    let split = split_vcalendar_into_events(ics);
    if split.too_many {
        return None;
    }
    let mut objects = split.events();
    let (uid, ical) = objects.next()?;
    if objects.next().is_some() {
        return None;
    }
    // (ours alone to write)
    let mut object = Object::read(&ical);
    for event in &mut object.events {
        remove(event, INVITED);
    }
    let ical = object.write();
    // a VEVENT without UID was given one of its own: no other copy could ever be matched to it
    let main = object.master().or_else(|| object.events.first())?;
    prop(main, "UID")?;
    prop(main, "DTSTART")?;
    let organizer = person(prop(main, "ORGANIZER")?)?;
    // one organizer in all of it: who may change it is told by them
    let others = object.events.iter().any(|e| {
        !prop(e, "ORGANIZER")
            .and_then(address)
            .is_none_or(|a| same_address(&a, &organizer.email))
    });
    if others {
        return None;
    }
    Some(Itip {
        method,
        uid,
        organizer,
        version: version(main),
        occurrences_only: object.master().is_none(),
        ical,
    })
}

impl Itip {
    /// The first guest among `own` (addresses): as whom the user was invited.
    pub fn invited_as<'a>(&self, own: impl IntoIterator<Item = &'a str>) -> Option<Person> {
        let guests = guests(&self.ical);
        own.into_iter().find_map(|mine| {
            guests
                .iter()
                .find(|(p, _)| same_address(&p.email, mine))
                .map(|(p, _)| p.clone())
        })
    }

    /// What names the occurrence it is about, for one; empty for the series or an event that does not repeat.
    pub fn occurrence_key(&self) -> String {
        if !self.occurrences_only {
            return String::new();
        }
        Object::read(&self.ical)
            .events
            .first()
            .and_then(|e| occurrence(e))
            .unwrap_or_default()
    }

    /// Whether the copy in the user's calendar is of the same organizer: only they may change it.
    pub fn is_of(&self, stored: &str) -> bool {
        organizer(stored).is_some_and(|o| same_address(&o.email, &self.organizer.email))
    }

    pub fn standing(&self, stored: Option<&str>) -> Standing {
        let Some(stored) = stored else {
            return Standing::New;
        };
        let (stored, new) = (Object::read(stored), Object::read(&self.ical));
        let Some(main) = new.master().or_else(|| new.events.first()) else {
            return Standing::Older;
        };
        let key = occurrence(main);
        let of_it = stored.events.iter().find(|e| occurrence(e) == key);
        let have = match (of_it, stored.master()) {
            (Some(e), _) => version(e),
            // an occurrence changed for the first time: against the series it is of
            (None, Some(master)) if self.occurrences_only => {
                return if version(master).sequence > self.version.sequence {
                    Standing::Older
                } else {
                    Standing::Newer
                };
            }
            // other occurrences of the series only
            (None, _) => return Standing::Newer,
        };
        match self.version.cmp(&have) {
            std::cmp::Ordering::Greater => Standing::Newer,
            std::cmp::Ordering::Equal => Standing::Same,
            std::cmp::Ordering::Less => Standing::Older,
        }
    }

    /// The user's copy after they answered `answer` as `me`: the event as invited (over an earlier copy only when
    /// that is of an earlier version; the user's own reminders stay), left to Caley to answer for.
    pub fn accepted(&self, stored: Option<&str>, me: &str, answer: &PartStat) -> String {
        let mut new = Object::read(&self.ical);
        for event in &mut new.events {
            let v = version(event);
            remove(event, INVITED);
            event.insert(1, format!("{INVITED}:{}/{}", v.sequence, v.stamp));
        }
        let new = match stored {
            None => new,
            Some(raw) => {
                let mut kept = Object::read(raw);
                if self.standing(stored) == Standing::Same {
                    kept
                } else {
                    for event in &mut new.events {
                        let key = occurrence(event);
                        let earlier = kept.events.iter().find(|e| occurrence(e) == key);
                        if let Some(earlier) = earlier.or(kept.master()) {
                            take_alarms(event, earlier);
                        }
                    }
                    if self.occurrences_only {
                        kept.take_timezones(&new);
                        for event in new.events {
                            let key = occurrence(&event);
                            kept.events.retain(|e| occurrence(e) != key);
                            kept.events.push(event);
                        }
                        kept
                    } else {
                        new
                    }
                }
            }
        };
        let only = self.occurrences_only.then(|| self.occurrence_key());
        without_server_scheduling(&answered(new, me, answer, only.as_deref()).write())
    }

    /// The user's copy without what was cancelled (or declined): `None` when nothing of the event is left.
    pub fn removed_from(&self, stored: &str) -> Option<String> {
        if !self.occurrences_only {
            return None;
        }
        let mut kept = Object::read(stored);
        let form = master_start_form(stored);
        for gone in &Object::read(&self.ical).events {
            let key = occurrence(gone);
            kept.events.retain(|e| occurrence(e) != key);
            if let (Some(line), Some(form)) = (prop(gone, "RECURRENCE-ID"), &form)
                && let Some(exdate) = exdate(line, form)
                && let Some(master) = kept
                    .events
                    .iter_mut()
                    .find(|e| prop(e, "RECURRENCE-ID").is_none())
                && !master.contains(&exdate)
            {
                let end = master.len() - 1;
                master.insert(end, exdate);
            }
        }
        (!kept.events.is_empty()).then(|| kept.write())
    }

    /// The answer to the organizer (METHOD:REPLY): the event named by its UID, version and times, and `me` as its
    /// only guest.
    pub fn reply(&self, me: &Person, answer: &PartStat) -> String {
        let object = Object::read(&self.ical);
        let now = Utc::now().format("%Y%m%dT%H%M%SZ");
        let mut lines: Vec<String> = [
            "BEGIN:VCALENDAR",
            "VERSION:2.0",
            "PRODID:-//Caley//Caley//EN",
            "METHOD:REPLY",
        ]
        .map(str::to_owned)
        .into();
        for (_, zone) in timezones(&object.before) {
            lines.extend(zone);
        }
        // the series stands for its occurrences; without it, each occurrence is answered
        let events: Vec<&Vec<String>> = match object.master() {
            Some(master) => vec![master],
            None => object.events.iter().collect(),
        };
        for event in events {
            lines.push("BEGIN:VEVENT".into());
            for i in own_lines(event) {
                let line = &event[i];
                let copied = [
                    "UID",
                    "SEQUENCE",
                    "RECURRENCE-ID",
                    "DTSTART",
                    "DTEND",
                    "DURATION",
                    "SUMMARY",
                ];
                if copied.iter().any(|p| name(line).eq_ignore_ascii_case(p)) {
                    lines.push(line.clone());
                }
            }
            lines.push(format!("DTSTAMP:{now}"));
            lines.push(calendar_user("ORGANIZER", &self.organizer, None));
            lines.push(calendar_user("ATTENDEE", me, Some(answer)));
            lines.push("END:VEVENT".into());
        }
        lines.push("END:VCALENDAR".into());
        lines.iter().map(|l| fold_lines(l)).collect()
    }
}

/// `ORGANIZER;CN=…:mailto:…`, or an ATTENDEE with its PARTSTAT.
fn calendar_user(property: &str, person: &Person, answer: Option<&PartStat>) -> String {
    let mut line = property.to_owned();
    if !person.name.is_empty() {
        line.push_str(&format!(";CN={}", param_value(&person.name)));
    }
    if let Some(answer) = answer {
        line.push_str(&format!(";PARTSTAT={}", answer.to_ical()));
    }
    format!("{line}:mailto:{}", person.email)
}

fn remove(event: &mut Vec<String>, property: &str) {
    let gone: Vec<usize> = own_lines(event)
        .into_iter()
        .filter(|&i| name(&event[i]).eq_ignore_ascii_case(property))
        .collect();
    for i in gone.into_iter().rev() {
        event.remove(i);
    }
}

/// The alarms of `from` in place of the event's own.
fn take_alarms(event: &mut Vec<String>, from: &[String]) {
    let alarms = |lines: &[String]| -> Vec<usize> {
        let own = own_lines(lines);
        (1..lines.len().saturating_sub(1))
            .filter(|i| !own.contains(i))
            .collect()
    };
    for i in alarms(event).into_iter().rev() {
        event.remove(i);
    }
    let theirs = alarms(from).into_iter().map(|i| from[i].clone());
    let end = event.len() - 1;
    event.splice(end..end, theirs);
}

/// The object with `me`'s PARTSTAT set, in all its VEVENTs or in the one about the occurrence `only`.
fn answered(mut object: Object, me: &str, answer: &PartStat, only: Option<&str>) -> Object {
    for event in &mut object.events {
        if only.is_some() && occurrence(event).as_deref() != only {
            continue;
        }
        for i in own_lines(event) {
            if name(&event[i]).eq_ignore_ascii_case("ATTENDEE")
                && address(&event[i]).is_some_and(|a| same_address(&a, me))
            {
                event[i] = with_answer(&event[i], answer);
            }
        }
    }
    object
}

/// A copy with `me`'s part changed and nothing else, for a server that answers the organizer itself.
pub fn with_my_answer(stored: &str, me: &str, answer: &PartStat, only: &str) -> String {
    let only = (!only.is_empty()).then_some(only);
    answered(Object::read(stored), me, answer, only).write()
}

/// An ATTENDEE line with this PARTSTAT, no longer asking for an answer.
fn with_answer(line: &str, answer: &PartStat) -> String {
    let Some((parts, value)) = split_property(line) else {
        return line.to_owned();
    };
    let mut kept: Vec<String> = parts
        .into_iter()
        .enumerate()
        .filter(|(i, p)| {
            let key = p.split_once('=').map_or("", |(k, _)| k.trim());
            *i == 0 || !(key.eq_ignore_ascii_case("PARTSTAT") || key.eq_ignore_ascii_case("RSVP"))
        })
        .map(|(_, p)| p.to_owned())
        .collect();
    kept.push(format!("PARTSTAT={}", answer.to_ical()));
    format!("{}{value}", kept.join(";"))
}

/// The EXDATE that takes the occurrence a RECURRENCE-ID line names out of a series whose starts are of `form`.
fn exdate(rid: &str, form: &StartForm) -> Option<String> {
    let raw = value(rid, "RECURRENCE-ID")?;
    let at = parse_dtstart(raw)?;
    let resolver = TzResolver::new(Vec::new());
    let from = resolver.resolve(param(rid, "TZID"), at, raw.ends_with('Z'));
    let to = match form {
        StartForm::Zoned(tz) => resolver.resolve(Some(tz), at, false),
        StartForm::Utc => ResolvedTz::Utc,
        StartForm::Date | StartForm::Floating => ResolvedTz::Floating,
    };
    // the same instant on the series' clock; where either has none, the wall clock as written
    let wall = match (&from, &to) {
        (ResolvedTz::Floating, _) | (_, ResolvedTz::Floating | ResolvedTz::Fixed { .. }) => at,
        (from, to) => {
            let instant = naive_to_utc_timestamp(at, from);
            match to {
                ResolvedTz::Named(tz) => tz.timestamp_opt(instant, 0).single()?.naive_local(),
                _ => Utc.timestamp_opt(instant, 0).single()?.naive_utc(),
            }
        }
    };
    Some(form.property("EXDATE", &wall.format("%Y-%m-%dT%H:%M:%S").to_string()))
}

#[path = "itip_own.rs"]
pub mod own;

#[cfg(test)]
#[path = "itip_tests.rs"]
mod tests;
