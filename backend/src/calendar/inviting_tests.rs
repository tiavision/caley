//! Inviting, against the servers of `invitations_tests.rs`.

use serde_json::{Value, json};

use super::super::invitations::tests::{World, calendar_part, world};
use super::*;
use crate::calendar::events::{DeleteEventQuery, EventForm, delete_event, save_event};
use crate::jmap::api_tests::{USER, text, user};

async fn form(pairs: &[(&str, &str)]) -> axum_extra::extract::Form<EventForm> {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        query.append_pair(k, v);
    }
    let request = axum::http::Request::post("/")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(query.finish()))
        .unwrap();
    <axum_extra::extract::Form<EventForm> as axum::extract::FromRequest<()>>::from_request(
        request,
        &(),
    )
    .await
    .unwrap()
}

impl World {
    /// Saves the event as the form does, and answers its UID.
    async fn save(&self, uid: Option<&str>, day: &str, guests: &[&str]) -> String {
        let mut pairs = vec![
            ("summary", "Plan"),
            ("date", day),
            ("start_time", "10:00"),
            ("end_time", "11:00"),
            ("tz", "Europe/Berlin"),
            ("account_id", self.account.as_str()),
            ("calendar_href", self.calendar.as_str()),
        ];
        pairs.extend(uid.map(|u| ("uid", u)));
        for g in guests {
            pairs.push(("attendee_cn", ""));
            pairs.push(("attendee_email", g));
            pairs.push(("attendee_partstat", "NEEDS-ACTION"));
        }
        let r = save_event(State(self.state.clone()), user(), form(&pairs).await).await;
        let (status, text) = text(r).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let saved: Value = serde_json::from_str(&text).unwrap();
        saved["uid"].as_str().unwrap().to_owned()
    }

    async fn invite(&self, uid: &str) -> (StatusCode, Value) {
        let identity: String = sqlx::query_scalar("SELECT identity_id FROM email_identities")
            .fetch_one(&self.state.db)
            .await
            .unwrap();
        let body = serde_json::from_value(json!({
            "account_id": self.account, "calendar_href": self.calendar, "uid": uid,
            "identity_id": identity, "lang": "de",
        }))
        .unwrap();
        let r = super::invite(State(self.state.clone()), user(), Json(body)).await;
        let (status, text) = text(r).await;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn delete(&self, uid: &str, tell: bool) -> StatusCode {
        let query: DeleteEventQuery = serde_json::from_value(json!({
            "uid": uid, "account_id": self.account, "calendar_href": self.calendar, "tell": tell.to_string(),
        }))
        .unwrap();
        delete_event(
            State(self.state.clone()),
            user(),
            axum_extra::extract::Query(query),
        )
        .await
        .status()
    }

    async fn reply(&self, file: &str, by_hand: bool) -> Value {
        let file = serde_json::from_value(json!({ "file": file, "tz": "UTC" })).unwrap();
        let r = take_reply(&self.state, &user(), &file, by_hand).await;
        serde_json::to_value(r.ok().unwrap()).unwrap()
    }

    /// method and recipients of the mails sent since the last look
    fn news(&self, seen: &mut usize) -> Vec<(String, Vec<String>)> {
        let sent = self.sent();
        let new = sent[*seen..]
            .iter()
            .map(|(to, raw)| {
                let to = to.as_array().unwrap().iter();
                (
                    calendar_part(raw).0,
                    to.map(|t| t["email"].as_str().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect();
        *seen = sent.len();
        new
    }
}

const ANN: &str = "ann@acme.example";
const BOB: &str = "bob@acme.example";

fn reply_of(uid: &str, guest: &str, answer: &str, sequence: u32, second: u32) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         SEQUENCE:{sequence}\r\nDTSTAMP:20291201T00000{second}Z\r\nORGANIZER:mailto:me@home.example\r\n\
         ATTENDEE;PARTSTAT={answer}:mailto:{guest}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

#[tokio::test]
async fn guests_are_told_only_when_asked_for_and_only_what_is_new_to_them() {
    let w = world(false).await;
    let mut seen = 0;
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    assert_eq!(w.news(&mut seen), []);
    let (status, told) = w.invite(&uid).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(told["invited"], json!([ANN]));
    let request = |to: &[&str]| {
        let to = to.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        ("REQUEST".to_owned(), to)
    };
    assert_eq!(w.news(&mut seen), [request(&[ANN])]);
    let raw = &w.sent()[0].1;
    let mail = mail_parser::MessageParser::default()
        .parse(raw.as_bytes())
        .unwrap();
    assert_eq!(mail.subject(), Some("Einladung: Plan"));
    let words = mail.body_text(0).unwrap();
    assert!(
        words.contains("Me Müller lädt ein:")
            && words.contains("Montag, 7. Januar 2030, 10:00–11:00 (Europe/Berlin)"),
        "{words}"
    );
    assert!(w.stored().unwrap().contains("SCHEDULE-AGENT=CLIENT"));

    // one more guest: the first is not written to again
    w.save(Some(&uid), "2030-01-07", &[ANN, BOB]).await;
    w.invite(&uid).await;
    assert_eq!(w.news(&mut seen), [request(&[BOB])]);
    // another day: both, in one mail
    w.save(Some(&uid), "2030-01-08", &[ANN, BOB]).await;
    w.invite(&uid).await;
    assert_eq!(w.news(&mut seen), [request(&[ANN, BOB])]);
    // one taken out
    w.save(Some(&uid), "2030-01-08", &[ANN]).await;
    let (_, told) = w.invite(&uid).await;
    assert_eq!(told, json!({ "invited": [], "removed": [BOB] }));
    assert_eq!(w.news(&mut seen), [("CANCEL".into(), vec![BOB.into()])]);

    assert_eq!(w.delete(&uid, true).await, StatusCode::OK);
    assert_eq!(w.news(&mut seen), [("CANCEL".into(), vec![ANN.into()])]);
    assert_eq!(w.stored(), None);
}

#[tokio::test]
async fn an_event_deleted_quietly_or_never_sent_tells_nobody() {
    let w = world(false).await;
    let mut seen = 0;
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    assert_eq!(w.delete(&uid, true).await, StatusCode::OK);
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    w.invite(&uid).await;
    w.news(&mut seen);
    assert_eq!(w.delete(&uid, false).await, StatusCode::OK);
    assert_eq!(w.news(&mut seen), []);
}

/// The mail refused: the event stays, and the same request writes to those who got nothing.
#[tokio::test]
async fn a_mail_that_failed_is_sent_by_asking_again() {
    let w = world(false).await;
    let mut seen = 0;
    let refuse = |why: Option<&str>| {
        w.fake.inner.lock().unwrap().refuse_submission = why.map(str::to_owned);
    };
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    refuse(Some("forbiddenToSend"));
    let (status, e) = w.invite(&uid).await;
    assert_eq!(
        (status, &e["error"]),
        (StatusCode::BAD_GATEWAY, &json!("not_told"))
    );
    refuse(None);
    assert_eq!(w.invite(&uid).await.0, StatusCode::OK);
    assert_eq!(w.news(&mut seen).len(), 1);
    refuse(Some("forbiddenToSend"));
    assert_eq!(w.delete(&uid, true).await, StatusCode::BAD_GATEWAY);
    assert!(w.stored().is_some(), "nothing is deleted");
}

#[tokio::test]
async fn somebody_elses_event_and_a_server_that_invites_are_left_alone() {
    let w = world(true).await;
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    let put = |organizer: &str| {
        let line = format!("ORGANIZER:mailto:{organizer}\r\nEND:VEVENT");
        let mut objects = w.dav.objects.lock().unwrap();
        for ical in objects.values_mut() {
            let plain: String = ical
                .split_inclusive("\r\n")
                .filter(|l| !l.starts_with("ORGANIZER"))
                .collect();
            *ical = plain.replace("END:VEVENT", &line);
        }
    };
    put("eve@evil.example");
    assert_eq!(w.invite(&uid).await.1["error"], "not_organizer");
    put("me@home.example");
    assert_eq!(w.invite(&uid).await.1["error"], "server_tells");
    let uid = w.save(None, "2030-01-07", &[]).await;
    assert_eq!(w.invite(&uid).await.1["error"], "no_guests");
    assert!(w.sent().is_empty());
}

#[tokio::test]
async fn a_guests_answer_is_noted_and_an_old_one_is_not() {
    let w = world(false).await;
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    w.invite(&uid).await;
    let accepted = reply_of(&uid, ANN, "ACCEPTED", 0, 1);
    // a file nobody can be held to: the user decides
    let seen = w.reply(&accepted, false).await;
    assert_eq!(seen["standing"], "open");
    assert_eq!(seen["event"]["summary"], "Plan");
    assert!(!w.stored().unwrap().contains("PARTSTAT=ACCEPTED"));
    assert_eq!(w.reply(&accepted, true).await["standing"], "noted");
    assert!(w.stored().unwrap().contains("PARTSTAT=ACCEPTED"));
    let declined = reply_of(&uid, ANN, "DECLINED", 0, 2);
    assert_eq!(w.reply(&declined, true).await["standing"], "noted");
    assert_eq!(w.reply(&accepted, true).await["standing"], "outdated");
    assert!(w.stored().unwrap().contains("PARTSTAT=DECLINED"));
    let eve = reply_of(&uid, "eve@evil.example", "ACCEPTED", 0, 3);
    assert_eq!(w.reply(&eve, true).await["standing"], "stranger");

    // at another time the guest is asked anew, and the answer to the old one counts no more
    w.save(Some(&uid), "2030-01-09", &[ANN]).await;
    w.invite(&uid).await;
    assert!(w.stored().unwrap().contains("PARTSTAT=NEEDS-ACTION"));
    let late = reply_of(&uid, ANN, "ACCEPTED", 0, 4);
    assert_eq!(w.reply(&late, true).await["standing"], "outdated");
    let new = reply_of(&uid, ANN, "ACCEPTED", 1, 5);
    assert_eq!(w.reply(&new, true).await["standing"], "noted");
}

/// Opening the guest's own mail notes the answer; a mail of somebody else's does not.
#[tokio::test]
async fn an_answer_in_the_guests_own_mail_is_noted_by_itself() {
    let w = world(false).await;
    let uid = w.save(None, "2030-01-07", &[ANN]).await;
    w.invite(&uid).await;
    let account = email_db::get_account(&w.state.db, &w.mail, USER, &w.state.encryption_key)
        .await
        .unwrap()
        .unwrap();
    for (from, standing) in [
        ("eve@evil.example", "open"),
        ("Ann <ann@ACME.example>", "noted"),
    ] {
        let raw = format!("From: {from}\r\nSubject: x\r\n\r\nhi\r\n");
        let path = crate::email_sync::eml_path(&w.state.data_dir, account.id(), "INBOX", 77);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, zstd::encode_all(raw.as_bytes(), 1).unwrap()).unwrap();
        let file = serde_json::from_value(json!({
            "file": reply_of(&uid, ANN, "ACCEPTED", 0, 1), "tz": "UTC",
            "email_account_id": w.mail, "email_mailbox": "INBOX", "email_uid": 77,
        }))
        .unwrap();
        let reply = take_reply(&w.state, &user(), &file, false)
            .await
            .ok()
            .unwrap();
        assert_eq!(serde_json::to_value(reply).unwrap()["standing"], standing);
    }
}
