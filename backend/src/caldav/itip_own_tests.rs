use super::*;

fn mine(extra: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:u1\r\nSEQUENCE:2\r\n\
         DTSTART;TZID=Europe/Berlin:20300107T100000\r\nDTEND;TZID=Europe/Berlin:20300107T110000\r\n\
         SUMMARY:Plan\r\nX-NOTE:private\r\nATTENDEE;CN=Ann;PARTSTAT=ACCEPTED:mailto:ann@acme.example\r\n\
         ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:bob@acme.example\r\n{extra}\
         BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:secret\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

fn me() -> Person {
    Person {
        name: "Me, Myself".into(),
        email: "me@home.example".into(),
    }
}

fn lines(ical: &str) -> Vec<String> {
    unfold(&normalise_breaks(ical))
}

fn has(ical: &str, line: &str) -> bool {
    lines(ical).iter().any(|l| l == line)
}

#[test]
fn the_copy_names_the_organizer_and_leaves_no_mail_to_the_server() {
    let copy = organized(&mine(""), &me(), None).unwrap();
    assert!(!is_scheduled_by_server(&copy));
    assert_eq!(organizer(&copy), Some(me()));
    for l in lines(&copy) {
        if l.starts_with("ATTENDEE") {
            assert!(l.contains("SCHEDULE-AGENT=CLIENT"), "{l}");
        }
    }
    assert!(
        copy.contains("PARTSTAT=ACCEPTED") && copy.contains("X-NOTE") && copy.contains("VALARM")
    );
    assert_eq!(organized(&copy, &me(), Some(&times(&copy))), None);
    // a server that sorts an object's lines has it as it is
    let sorted = copy.replacen("SUMMARY:Plan\r\n", "", 1).replacen(
        "UID:u1\r\n",
        "SUMMARY:Plan\r\nUID:u1\r\n",
        1,
    );
    assert_eq!(organized(&sorted, &me(), None), None);
}

#[test]
fn another_time_asks_the_guests_anew() {
    let copy = organized(&mine(""), &me(), None).unwrap();
    let told = times(&copy);
    let renamed = copy.replace("SUMMARY:Plan", "SUMMARY:Other");
    assert!(!retimed(&renamed, &told) && news(&renamed) != news(&copy));
    assert_eq!(organized(&renamed, &me(), Some(&told)), None);
    let moved = copy.replace("20300107T10", "20300108T10");
    assert!(retimed(&moved, &told));
    let asked = organized(&moved, &me(), Some(&told)).unwrap();
    assert!(!asked.contains("PARTSTAT=ACCEPTED"));
    // who comes is no news to the others
    let one_more = copy.replace(
        "BEGIN:VALARM",
        "ATTENDEE:mailto:cy@acme.example\r\nBEGIN:VALARM",
    );
    assert_eq!(news(&one_more), news(&copy));
}

#[test]
fn a_changed_occurrence_is_new_only_at_another_time() {
    let series = mine("RRULE:FREQ=WEEKLY\r\n");
    let told = times(&series);
    let with = |start: &str| {
        series.replace(
            "END:VCALENDAR",
            &format!(
                "BEGIN:VEVENT\r\nUID:u1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20300114T100000\r\n\
                 DTSTART;TZID=Europe/Berlin:{start}\r\nSUMMARY:Other\r\n\
                 ATTENDEE;PARTSTAT=ACCEPTED:mailto:ann@acme.example\r\nEND:VEVENT\r\nEND:VCALENDAR"
            ),
        )
    };
    assert!(!retimed(&with("20300114T100000"), &told));
    assert!(retimed(&with("20300115T100000"), &told));
    let asked = organized(&with("20300115T100000"), &me(), Some(&told)).unwrap();
    // the series' answers stay, the moved one's are asked for anew
    assert_eq!(asked.matches("PARTSTAT=ACCEPTED").count(), 1);
}

#[test]
fn guests_get_the_event_without_what_is_the_users_own() {
    let copy = organized(&mine("RRULE:FREQ=WEEKLY\r\n"), &me(), None).unwrap();
    let mail = request(&copy, &me());
    assert!(has(&mail, "METHOD:REQUEST") && has(&mail, "SEQUENCE:2"));
    assert!(has(&mail, "RRULE:FREQ=WEEKLY") && has(&mail, "SUMMARY:Plan"));
    assert!(has(
        &mail,
        "ATTENDEE;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:bob@acme.example"
    ));
    assert!(has(
        &mail,
        "ATTENDEE;CN=Ann;PARTSTAT=ACCEPTED:mailto:ann@acme.example"
    ));
    for own in ["VALARM", "secret", "X-NOTE", "SCHEDULE-AGENT"] {
        assert!(!mail.contains(own), "{own} in {mail}");
    }
    // what a guest's Caley makes of it
    let read = read(&mail).unwrap();
    assert_eq!((read.uid.as_str(), &read.organizer), ("u1", &me()));
    assert!(read.invited_as(["BOB@acme.example"]).is_some());
}

#[test]
fn a_mail_brings_the_zone_along() {
    let mail = request(&mine(""), &me());
    for l in [
        "TZID:Europe/Berlin",
        "BEGIN:DAYLIGHT",
        "DTSTART:20290325T020000",
        "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
        "TZOFFSETTO:+0200",
        "DTSTART:20291028T030000",
        "RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU",
    ] {
        assert!(has(&mail, l), "{l} not in {mail}");
    }
    let zone = |tz: chrono_tz::Tz| vtimezone(tz, 2027).join("\n");
    assert!(zone(chrono_tz::America::New_York).contains("BYMONTH=3;BYDAY=2SU"));
    assert!(zone(chrono_tz::America::New_York).contains("BYMONTH=11;BYDAY=1SU"));
    let kolkata = zone(chrono_tz::Asia::Kolkata);
    assert!(kolkata.contains("TZOFFSETTO:+0530") && !kolkata.contains("RRULE"));
    // (Morocco's clock follows Ramadan)
    let casablanca = zone(chrono_tz::Africa::Casablanca);
    assert!(!casablanca.contains("RRULE") && casablanca.matches("BEGIN:").count() > 15);
}

#[test]
fn an_event_and_one_occurrence_are_called_off() {
    let series = mine("RRULE:FREQ=WEEKLY\r\n");
    let bob = [Person {
        name: String::new(),
        email: "bob@acme.example".into(),
    }];
    let all = cancellation(&series, &me(), &bob, None);
    assert!(has(&all, "METHOD:CANCEL") && has(&all, "STATUS:CANCELLED"));
    assert!(has(&all, "SEQUENCE:3") && has(&all, "RRULE:FREQ=WEEKLY"));
    assert!(!all.contains("ann@acme"));
    let one = cancellation(&series, &me(), &bob, Some("2030-01-14T10:00:00"));
    assert!(has(
        &one,
        "RECURRENCE-ID;TZID=Europe/Berlin:20300114T100000"
    ));
    assert!(!one.contains("RRULE:FREQ=WEEKLY") && !one.contains("20300107"));
    let read = read(&one).unwrap();
    assert!(read.method == Method::Cancel && read.occurrences_only);
}

fn reply(answer: &str, extra: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:u1\r\nSEQUENCE:2\r\n\
         DTSTAMP:20291201T000000Z\r\nORGANIZER:mailto:me@home.example\r\n\
         ATTENDEE;PARTSTAT={answer}:mailto:Bob@acme.example\r\n{extra}END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

#[test]
fn an_answer_goes_into_the_copy() {
    let it = read_reply(&reply("DECLINED", "")).unwrap();
    assert_eq!(
        (it.answer.clone(), it.version.sequence),
        (PartStat::Declined, 2)
    );
    let Taken::Changed(copy) = with_reply(&mine(""), &it) else {
        panic!("not changed");
    };
    assert_eq!(
        guests(&copy)
            .into_iter()
            .map(|(_, a)| a)
            .collect::<Vec<_>>(),
        [PartStat::Accepted, PartStat::Declined]
    );
    assert_eq!(with_reply(&copy, &it), Taken::Already);
    let one = "RECURRENCE-ID;TZID=Europe/Berlin:20300114T100000\r\n";
    let one = read_reply(&reply("DECLINED", one)).unwrap();
    assert_eq!(with_reply(&mine(""), &one), Taken::OneDate);
    let nobody = mine("").replace("bob@", "rob@");
    assert_eq!(with_reply(&nobody, &it), Taken::NoGuest);
    for not in [
        reply("NEEDS-ACTION", ""),
        reply("ACCEPTED", "ATTENDEE:mailto:x@y.example\r\n"),
        reply("ACCEPTED", "").replace("REPLY", "REQUEST"),
    ] {
        assert!(read_reply(&not).is_none(), "{not}");
    }
}

/// The event form writes new guests and changed occurrences as if a server were to invite them.
#[test]
fn an_edit_stays_out_of_the_servers_hands() {
    let copy = organized(&mine(""), &me(), None).unwrap();
    let edited = copy.replace(
        "BEGIN:VALARM",
        "ATTENDEE:mailto:cy@acme.example\r\nBEGIN:VALARM",
    );
    let safe = still_ours(&copy, edited);
    assert!(
        lines(&safe)
            .iter()
            .filter(|l| l.contains("mailto:"))
            .all(|l| l.contains("SCHEDULE-AGENT=CLIENT"))
    );
    let theirs = mine("ORGANIZER:mailto:me@home.example\r\n");
    assert_eq!(still_ours(&theirs, "as it is".into()), "as it is");
}
