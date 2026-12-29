use super::*;

fn file(method: &str, events: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\nMETHOD:{method}\r\n{events}END:VCALENDAR\r\n"
    )
}

fn event(sequence: u32, extra: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:meet@acme\r\nSEQUENCE:{sequence}\r\nDTSTAMP:2026010{}T000000Z\r\n\
         DTSTART;TZID=Europe/Berlin:20260706T100000\r\nDTEND;TZID=Europe/Berlin:20260706T110000\r\n\
         SUMMARY:Plan\\, part {sequence}\r\nORGANIZER;CN=\"Ann: A\":MAILTO:ann@acme.example\r\n\
         ATTENDEE;CN=Me;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:MAILTO:Me@home.example\r\n\
         ATTENDEE;PARTSTAT=ACCEPTED:mailto:bob@acme.example\r\n{extra}END:VEVENT\r\n",
        sequence + 1
    )
}

fn request(sequence: u32, extra: &str) -> Itip {
    read(&file("REQUEST", &event(sequence, extra))).unwrap()
}

fn has(ical: &str, line: &str) -> bool {
    unfold(&normalise_breaks(ical)).iter().any(|l| l == line)
}

const ALARM: &str =
    "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\n";
const RULE: &str = "RRULE:FREQ=WEEKLY\r\n";

#[test]
fn an_invitation_is_read() {
    let it = request(0, "");
    assert_eq!(it.method, Method::Request);
    assert_eq!(it.uid, "meet@acme");
    assert_eq!(it.organizer.email, "ann@acme.example");
    assert_eq!(it.organizer.name, "Ann: A");
    let me = it
        .invited_as(["other@x.example", "me@home.example"])
        .unwrap();
    assert_eq!(
        (me.name.as_str(), me.email.as_str()),
        ("Me", "Me@home.example")
    );
    assert!(it.invited_as(["other@x.example"]).is_none());
}

#[test]
fn other_files_are_no_invitation() {
    let ev = event(0, "");
    assert!(read(&file("PUBLISH", &ev)).is_none());
    assert!(read(&file("REPLY", &ev)).is_none());
    // without METHOD, or with one inside the event only
    assert!(read(&file("REQUEST", &ev).replace("METHOD:REQUEST\r\n", "")).is_none());
    assert!(
        read(&file("REQUEST", &event(0, "METHOD:REQUEST\r\n")).replacen(
            "METHOD:REQUEST\r\n",
            "",
            1
        ))
        .is_none()
    );
    // two events, no organizer, nobody one could write to
    let two = format!("{ev}{}", ev.replace("meet@acme", "other@acme"));
    assert!(read(&file("REQUEST", &two)).is_none());
    assert!(read(&file("REQUEST", &ev.replace("ORGANIZER", "X-ORGANIZER"))).is_none());
    assert!(
        read(&file(
            "REQUEST",
            &ev.replace("ann@acme.example", "a b@acme.example")
        ))
        .is_none()
    );
}

#[test]
fn accepting_writes_the_copy_and_leaves_the_server_out() {
    let copy = request(0, ALARM).accepted(None, "me@home.example", &PartStat::Accepted);
    assert!(has(
        &copy,
        "ATTENDEE;CN=Me;PARTSTAT=ACCEPTED;SCHEDULE-AGENT=CLIENT:MAILTO:Me@home.example"
    ));
    assert!(has(
        &copy,
        "ORGANIZER;CN=\"Ann: A\";SCHEDULE-AGENT=CLIENT:MAILTO:ann@acme.example"
    ));
    assert!(copy.contains("TRIGGER:-PT10M"));
    assert!(!copy.contains("METHOD"));
    assert!(!is_scheduled_by_server(&copy));
    assert!(is_scheduled_by_server(&file("REQUEST", &event(0, ""))));
}

#[test]
fn versions_are_told_apart_even_after_the_users_own_edits() {
    let copy = request(1, "").accepted(None, "me@home.example", &PartStat::Accepted);
    // the user's edits raise the copy's SEQUENCE
    let edited = copy
        .replace("SEQUENCE:1", "SEQUENCE:7")
        .replace("DTSTAMP:20260102", "DTSTAMP:20270102");
    for stored in [copy.as_str(), edited.as_str()] {
        assert_eq!(request(0, "").standing(Some(stored)), Standing::Older);
        assert_eq!(request(1, "").standing(Some(stored)), Standing::Same);
        assert_eq!(request(2, "").standing(Some(stored)), Standing::Newer);
    }
    assert_eq!(request(0, "").standing(None), Standing::New);
}

#[test]
fn a_change_keeps_the_users_reminders() {
    let first = request(0, "").accepted(None, "me@home.example", &PartStat::Accepted);
    let with_alarm = first.replace("END:VEVENT", &format!("{ALARM}END:VEVENT"));
    let second = request(
        1,
        "BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT99M\r\nEND:VALARM\r\n",
    )
    .accepted(Some(&with_alarm), "me@home.example", &PartStat::Tentative);
    assert!(has(&second, "SUMMARY:Plan\\, part 1"));
    assert!(second.contains("TRIGGER:-PT10M") && !second.contains("-PT99M"));
    assert!(second.contains("PARTSTAT=TENTATIVE"));
}

#[test]
fn the_same_version_again_changes_only_the_answer() {
    let first = request(0, "").accepted(None, "me@home.example", &PartStat::Accepted);
    let mine = first.replace("SUMMARY:Plan\\, part 0", "SUMMARY:My words");
    let again = request(0, "").accepted(Some(&mine), "me@home.example", &PartStat::Tentative);
    assert!(has(&again, "SUMMARY:My words") && again.contains("PARTSTAT=TENTATIVE"));
}

fn one(method: &str, sequence: u32, rid: &str) -> Itip {
    read(&file(method, &event(sequence, rid))).unwrap()
}

#[test]
fn one_occurrence_is_changed_and_cancelled_alone() {
    let series = request(0, RULE).accepted(None, "me@home.example", &PartStat::Accepted);
    // named in UTC, while the series is in its zone
    let change = one("REQUEST", 1, "RECURRENCE-ID:20260713T080000Z\r\n");
    assert!(change.occurrences_only);
    assert_eq!(change.standing(Some(&series)), Standing::Newer);
    let changed = change.accepted(Some(&series), "me@home.example", &PartStat::Tentative);
    assert_eq!(changed.matches("BEGIN:VEVENT").count(), 2);
    assert_eq!(changed.matches("PARTSTAT=TENTATIVE").count(), 1);
    assert_eq!(change.standing(Some(&changed)), Standing::Same);

    let cancel = one(
        "CANCEL",
        2,
        "RECURRENCE-ID;TZID=Europe/Berlin:20260713T100000\r\n",
    );
    assert_eq!(cancel.occurrence_key(), change.occurrence_key());
    let left = cancel.removed_from(&changed).unwrap();
    assert_eq!(left.matches("BEGIN:VEVENT").count(), 1);
    assert!(has(&left, "EXDATE;TZID=Europe/Berlin:20260713T100000"));
    // named in UTC, the series' EXDATE is on the series' clock all the same
    let left = change.removed_from(&series).unwrap();
    assert!(has(&left, "EXDATE;TZID=Europe/Berlin:20260713T100000"));
    // only that occurrence was there
    let alone = change.accepted(None, "me@home.example", &PartStat::Accepted);
    assert!(cancel.removed_from(&alone).is_none());
    assert!(one("CANCEL", 3, "").removed_from(&series).is_none());
}

#[test]
fn the_reply_names_the_event_and_only_the_user() {
    let it = request(3, RULE);
    let me = it.invited_as(["me@home.example"]).unwrap();
    let reply = it.reply(&me, &PartStat::Declined);
    assert_eq!(method_of(&reply).as_deref(), Some("REPLY"));
    for line in [
        "UID:meet@acme",
        "SEQUENCE:3",
        "DTSTART;TZID=Europe/Berlin:20260706T100000",
        "ORGANIZER;CN=\"Ann: A\":mailto:ann@acme.example",
        "ATTENDEE;CN=Me;PARTSTAT=DECLINED:mailto:Me@home.example",
    ] {
        assert!(has(&reply, line), "{line}\n{reply}");
    }
    assert!(!reply.contains("bob@"));
}

/// Names and texts of an invitation come from anyone: none begins a line of its own in the reply.
#[test]
fn a_reply_holds_no_line_of_the_senders_making() {
    let it = request(0, "")
        .ical
        .replace("CN=Me", "CN=\"M^nATTENDEE:mailto:x@evil\"");
    let it = read(&it.replace("VERSION:2.0", "VERSION:2.0\r\nMETHOD:REQUEST")).unwrap();
    let me = it.invited_as(["me@home.example"]).unwrap();
    let reply = it.reply(&me, &PartStat::Accepted);
    assert_eq!(
        unfold(&reply)
            .iter()
            .filter(|l| l.starts_with("ATTENDEE"))
            .count(),
        1
    );
}

#[test]
fn only_the_organizer_changes_a_copy() {
    let copy = request(0, "").accepted(None, "me@home.example", &PartStat::Accepted);
    assert!(request(1, "").is_of(&copy));
    let other = file("CANCEL", &event(1, "")).replace("ann@acme", "eve@acme");
    assert!(!read(&other).unwrap().is_of(&copy));
}
