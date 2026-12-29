//! Answering invitations against a CalDAV server that keeps what is written to it and a mail server (the JMAP fake)
//! that keeps what is sent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, Response as HttpResponse};
use serde_json::{Value, json};

use super::*;
use crate::email::AccountAuth;
use crate::jmap::api_tests::{USER, app_state, body, save, text, user};
use crate::jmap::fake::FakeJmap;

#[derive(Clone, Default)]
pub(crate) struct Dav {
    pub objects: Arc<Mutex<HashMap<String, String>>>,
    /// it says it exchanges invitations itself
    schedules: bool,
}

async fn dav(schedules: bool) -> (String, Dav) {
    let dav = Dav {
        schedules,
        ..Dav::default()
    };
    let server = dav.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let dav = server.clone();
        async move {
            let (method, path) = (req.method().to_string(), req.uri().path().to_owned());
            let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap();
            let mut objects = dav.objects.lock().unwrap();
            let (status, answer) = match method.as_str() {
                "GET" if objects.contains_key(&path) => (200, objects[&path].clone()),
                "PUT" => {
                    objects.insert(path, String::from_utf8(body.to_vec()).unwrap());
                    (201, String::new())
                }
                "DELETE" if objects.remove(&path).is_some() => (204, String::new()),
                "OPTIONS" => (200, String::new()),
                _ => (404, String::new()),
            };
            let class = if dav.schedules {
                "1, calendar-access, calendar-auto-schedule"
            } else {
                "1, calendar-access"
            };
            HttpResponse::builder()
                .status(status)
                .header("dav", class)
                .body(Body::from(answer))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, dav)
}

pub(crate) struct World {
    pub state: AppState,
    pub fake: FakeJmap,
    pub dav: Dav,
    pub account: String,
    pub calendar: String,
    pub mail: String,
}

pub(crate) async fn world(schedules: bool) -> World {
    let (base, dav) = dav(schedules).await;
    let state = app_state().await;
    let account = db::upsert_caldav_account(
        &state.db,
        USER,
        None,
        None,
        &db::UserSettings {
            caldav_base_url: format!("{base}/"),
            caldav_username: "u".into(),
            caldav_password: "p".into(),
        },
        &state.encryption_key,
    )
    .await
    .unwrap();
    let calendar = format!("{base}/cal/");
    sqlx::query("INSERT INTO cached_calendars (account_id, href, name) VALUES (?, ?, 'Mine')")
        .bind(&account)
        .bind(&calendar)
        .execute(&state.db)
        .await
        .unwrap();
    let fake = FakeJmap::start().await;
    let (status, mail) = save(&state, body(&fake, AccountAuth::Password, "user", "secret")).await;
    assert_eq!(status, StatusCode::OK, "{mail}");
    // sending needs the folders, which the account's first sync, in the background, lists
    let listed = async {
        while sqlx::query("SELECT 1 FROM jmap_mailboxes WHERE account_id = ? AND role = 'sent'")
            .bind(&mail)
            .fetch_optional(&state.db)
            .await
            .unwrap()
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), listed)
        .await
        .expect("the first sync lists the mailboxes");
    sqlx::query("UPDATE email_identities SET name = 'Me Müller', email = 'me@home.example'")
        .execute(&state.db)
        .await
        .unwrap();
    fake.inner.lock().unwrap().identities = vec![("I1".into(), "me@home.example".into())];
    World {
        state,
        fake,
        dav,
        account,
        calendar,
        mail,
    }
}

fn ics(method: &str, sequence: u32, extra: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:meet@acme\r\n\
         SEQUENCE:{sequence}\r\nDTSTAMP:20260101T00000{sequence}Z\r\nDTSTART:20300107T100000Z\r\n\
         DTEND:20300107T110000Z\r\nSUMMARY:Plan {sequence}\r\nORGANIZER;CN=Ann:mailto:ann@acme.example\r\n\
         ATTENDEE;CN=Me;PARTSTAT=NEEDS-ACTION:mailto:Me@home.example\r\n{extra}END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

impl World {
    async fn see(&self, file: &str) -> Value {
        let file = serde_json::from_value(json!({ "file": file, "tz": "UTC" })).unwrap();
        let (status, text) =
            text(read_invitation(State(self.state.clone()), user(), Json(file)).await).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["invitation"].clone()
    }

    async fn answer(&self, file: &str, answer: &str) -> (StatusCode, Value) {
        let body = serde_json::from_value(json!({
            "file": file, "tz": "UTC", "answer": answer, "lang": "de",
            "account_id": self.account, "calendar_href": self.calendar,
        }))
        .unwrap();
        let r = answer_invitation(State(self.state.clone()), user(), Json(body)).await;
        let (status, text) = text(r).await;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn remove(&self, file: &str) -> StatusCode {
        let file = serde_json::from_value(json!({ "file": file, "tz": "UTC" })).unwrap();
        remove_cancelled(State(self.state.clone()), user(), Json(file))
            .await
            .status()
    }

    pub(crate) fn stored(&self) -> Option<String> {
        self.dav.objects.lock().unwrap().values().next().cloned()
    }

    /// recipients and source of the mails sent
    pub(crate) fn sent(&self) -> Vec<(Value, String)> {
        let inner = self.fake.inner.lock().unwrap();
        inner
            .submissions
            .iter()
            .map(|s| {
                let email = &inner.emails[s["emailId"].as_str().unwrap()];
                let raw = String::from_utf8(inner.blobs[&email.blob_id].clone()).unwrap();
                (s["envelope"]["rcptTo"].clone(), raw)
            })
            .collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.state.email_sync_manager.stop_idle_for(&self.mail);
        self.state.email_sync_manager.stop_task_for(&self.mail);
    }
}

/// The calendar part of a mail, and its Content-Type's method.
pub(crate) fn calendar_part(raw: &str) -> (String, String) {
    let mail = mail_parser::MessageParser::default()
        .parse(raw.as_bytes())
        .unwrap();
    let part = mail
        .root()
        .parts()
        .find(|p| {
            p.content_type().is_some_and(|t| {
                t.subtype()
                    .is_some_and(|s| s.eq_ignore_ascii_case("calendar"))
            })
        })
        .unwrap();
    let method = part.content_type().unwrap().attribute("method").unwrap();
    (method.to_owned(), part.text().unwrap().into_owned())
}

#[tokio::test]
async fn an_accepted_invitation_is_kept_and_the_organizer_told() {
    let w = world(false).await;
    let file = ics("REQUEST", 0, "");
    let seen = w.see(&file).await;
    assert_eq!(seen["kind"], "request");
    assert_eq!(seen["standing"], "new");
    assert_eq!(seen["answer"], Value::Null);
    assert_eq!(seen["invited"]["email"], "Me@home.example");
    assert_eq!(seen["organizer"]["email"], "ann@acme.example");
    assert_eq!(seen["event"]["time_range"], "10:00-11:00");

    let (status, now) = w.answer(&file, "ACCEPTED").await;
    assert_eq!(status, StatusCode::OK, "{now}");
    assert_eq!(
        (&now["standing"], &now["answer"]),
        (&json!("same"), &json!("ACCEPTED"))
    );
    assert_eq!(now["calendar_href"], w.calendar);
    let stored = w.stored().unwrap();
    assert!(stored.contains("PARTSTAT=ACCEPTED") && stored.contains("SCHEDULE-AGENT=CLIENT"));

    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0[0]["email"], "ann@acme.example");
    let (method, reply) = calendar_part(&sent[0].1);
    assert_eq!(method, "REPLY");
    assert!(reply.contains("METHOD:REPLY") && reply.contains("PARTSTAT=ACCEPTED"));
    let mail = mail_parser::MessageParser::default()
        .parse(sent[0].1.as_bytes())
        .unwrap();
    assert_eq!(mail.subject(), Some("Zugesagt: Plan 0"));
    assert_eq!(
        mail.from().unwrap().first().unwrap().name(),
        Some("Me Müller")
    );

    // another answer to the same version changes the copy and tells the organizer again
    let (status, now) = w.answer(&file, "TENTATIVE").await;
    assert_eq!(
        (status, &now["answer"]),
        (StatusCode::OK, &json!("TENTATIVE"))
    );
    assert_eq!(w.sent().len(), 2);
    // declined, it is not kept, and still known to be declined
    let (_, now) = w.answer(&file, "DECLINED").await;
    assert_eq!(
        (&now["standing"], &now["answer"]),
        (&json!("new"), &json!("DECLINED"))
    );
    assert_eq!(w.stored(), None);
}

#[tokio::test]
async fn a_change_asks_again_and_an_old_one_does_nothing() {
    let w = world(false).await;
    w.answer(&ics("REQUEST", 1, ""), "ACCEPTED").await;
    let seen = w.see(&ics("REQUEST", 2, "")).await;
    assert_eq!(
        (&seen["standing"], &seen["answer"]),
        (&json!("newer"), &Value::Null)
    );
    let old = ics("REQUEST", 0, "");
    assert_eq!(w.see(&old).await["standing"], "older");
    let (status, e) = w.answer(&old, "DECLINED").await;
    assert_eq!(
        (status, &e["error"]),
        (StatusCode::CONFLICT, &json!("outdated"))
    );
    // somebody else's change of the same event
    let forged = ics("REQUEST", 9, "").replace("ann@acme", "eve@evil");
    assert_eq!(w.see(&forged).await["standing"], "foreign");
    let (status, e) = w.answer(&forged, "ACCEPTED").await;
    assert_eq!(
        (status, &e["error"]),
        (StatusCode::CONFLICT, &json!("foreign"))
    );
    let forged = ics("CANCEL", 9, "").replace("ann@acme", "eve@evil");
    assert_eq!(w.remove(&forged).await, StatusCode::CONFLICT);
    assert!(w.stored().unwrap().contains("Plan 1"));
    assert_eq!(w.sent().len(), 1);

    let cancel = ics("CANCEL", 3, "");
    assert_eq!(w.see(&cancel).await["standing"], "newer");
    assert_eq!(w.remove(&cancel).await, StatusCode::OK);
    assert_eq!(w.stored(), None);
    assert_eq!(w.sent().len(), 1, "a cancellation is not answered");
}

/// The mail refused: the calendar has the event, the card says nobody was told, and the same answer sends it.
#[tokio::test]
async fn an_answer_that_was_not_sent_is_not_called_given() {
    let w = world(false).await;
    let file = ics("REQUEST", 0, "");
    w.fake.inner.lock().unwrap().refuse_submission = Some("forbiddenToSend".into());
    let (status, e) = w.answer(&file, "ACCEPTED").await;
    assert_eq!(
        (status, &e["error"]),
        (StatusCode::BAD_GATEWAY, &json!("not_told"))
    );
    assert!(w.stored().is_some());
    assert_eq!(w.see(&file).await["answer"], Value::Null);
    w.fake.inner.lock().unwrap().refuse_submission = None;
    let (status, now) = w.answer(&file, "ACCEPTED").await;
    assert_eq!(
        (status, &now["answer"]),
        (StatusCode::OK, &json!("ACCEPTED"))
    );
    assert_eq!(w.sent().len(), 1);
}

/// An event the server put there itself and answers for: only the user's part changes, and no second answer goes out.
#[tokio::test]
async fn a_server_that_answers_itself_is_left_to_it() {
    for schedules in [true, false] {
        let w = world(schedules).await;
        let file = ics("REQUEST", 0, "");
        let raw = file.replace("METHOD:REQUEST\r\n", "");
        let href = format!("{}x.ics", w.calendar);
        w.dav
            .objects
            .lock()
            .unwrap()
            .insert("/cal/x.ics".into(), raw.clone());
        db::upsert_cached_event_raw(
            &w.state.db,
            db::CalDavAccountId::internal(&w.account),
            &w.calendar,
            &href,
            "",
            &raw,
            &w.state.search_mode,
        )
        .await
        .unwrap();
        let (status, now) = w.answer(&file, "DECLINED").await;
        assert_eq!(
            (status, &now["answer"]),
            (StatusCode::OK, &json!("DECLINED"))
        );
        if schedules {
            let stored = w.stored().unwrap();
            assert!(stored.contains("PARTSTAT=DECLINED") && !stored.contains("SCHEDULE-AGENT"));
            assert_eq!(w.sent().len(), 0);
        } else {
            assert_eq!(w.stored(), None);
            assert_eq!(w.sent().len(), 1);
        }
    }
}

#[tokio::test]
async fn nobody_answers_what_they_were_not_invited_to() {
    let w = world(false).await;
    let other = ics("REQUEST", 0, "").replace("Me@home.example", "you@home.example");
    assert_eq!(w.see(&other).await["invited"], Value::Null);
    let (status, e) = w.answer(&other, "ACCEPTED").await;
    assert_eq!(
        (status, &e["error"]),
        (StatusCode::CONFLICT, &json!("not_invited"))
    );
    // the user's own invitation, back in their mailbox
    let own = ics("REQUEST", 0, "").replace("ann@acme.example", "me@home.example");
    assert_eq!(w.see(&own).await["invited"], Value::Null);
    assert_eq!(
        w.see("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n").await,
        Value::Null
    );
    assert_eq!(w.sent().len(), 0);
}

#[tokio::test]
async fn other_events_at_that_time_are_named() {
    let w = world(false).await;
    for (uid, from, to) in [
        ("before", "080000", "100000"),
        ("during", "103000", "120000"),
        ("after", "110000", "120000"),
    ] {
        let raw = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20300107T{from}Z\r\n\
             DTEND:20300107T{to}Z\r\nSUMMARY:{uid}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        db::upsert_cached_event_raw(
            &w.state.db,
            db::CalDavAccountId::internal(&w.account),
            &w.calendar,
            &format!("{}{uid}.ics", w.calendar),
            "",
            &raw,
            &w.state.search_mode,
        )
        .await
        .unwrap();
    }
    let seen = w.see(&ics("REQUEST", 0, "")).await;
    let names: Vec<&str> = seen["clashes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["summary"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["during"]);
}
