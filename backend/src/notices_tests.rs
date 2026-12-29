//! The notices of failed background work: one per kind and account, gone once it works.

use super::*;
use crate::db;
use crate::jmap::api_tests::{USER, app_state, user};
use anyhow::anyhow;

/// An app state whose user has the CalDAV account `dav`, at `base`.
async fn state_with_account(base: &str) -> AppState {
    let state = app_state().await;
    let settings = db::UserSettings {
        caldav_base_url: base.to_owned(),
        caldav_username: "alice".into(),
        caldav_password: "secret".into(),
    };
    db::upsert_caldav_account(
        &state.db,
        USER,
        Some("dav"),
        Some("Work"),
        &settings,
        &state.encryption_key,
    )
    .await
    .unwrap();
    state
}

fn notices(state: &AppState) -> Notices<'_> {
    Notices {
        db: &state.db,
        broadcaster: &state.sse_broadcaster,
    }
}

/// `GET /api/notices` as `(kind, reason, item, detail)`.
async fn shown(state: &AppState) -> Vec<(String, String, Option<String>, String)> {
    let answer = list(State(state.clone()), user()).await;
    let body = axum::body::to_bytes(answer.into_body(), usize::MAX)
        .await
        .unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    rows.iter()
        .map(|n| {
            assert_eq!(n["name"], "Work");
            (
                text(&n["kind"]).unwrap(),
                text(&n["reason"]).unwrap(),
                text(&n["item"]),
                text(&n["detail"]).unwrap(),
            )
        })
        .collect()
}

fn query() -> Query<NoticeQuery> {
    Query(NoticeQuery {
        kind: Kind::Calendars,
        subject: "dav".into(),
    })
}

#[tokio::test]
async fn the_latest_error_shows_until_it_works_or_is_closed() {
    let state = state_with_account("http://127.0.0.1:1/").await;
    let n = notices(&state);
    let mut events = state.sse_broadcaster.subscribe(USER);
    let refused = || {
        Error::from(crate::caldav::Answered {
            what: "PROPFIND",
            status: StatusCode::UNAUTHORIZED,
        })
    };

    n.failed(
        Kind::Calendars,
        "dav",
        &anyhow!("no\r\nreport").context(In("Private".into())),
    )
    .await;
    assert!(matches!(
        events.try_recv().unwrap(),
        SseMessage::NoticesChanged
    ));
    assert_eq!(
        shown(&state).await,
        [(
            "calendars".into(),
            "failed".into(),
            Some("Private".into()),
            "no  report".into()
        )]
    );
    // the latest one replaces it; another kind of the same account is a notice of its own
    n.failed(Kind::Calendars, "dav", &refused()).await;
    n.failed(Kind::Contacts, "dav", &refused()).await;
    let kinds: Vec<_> = shown(&state)
        .await
        .into_iter()
        .map(|(kind, reason, item, _)| (kind, reason, item))
        .collect();
    assert_eq!(
        kinds,
        [
            ("calendars".into(), "sign_in".into(), None),
            ("contacts".into(), "sign_in".to_string(), None::<String>)
        ]
    );
    n.worked(Kind::Contacts, "dav").await;

    // closed: not shown again for the same reason, but for another one
    assert_eq!(
        dismiss(State(state.clone()), user(), query())
            .await
            .status(),
        StatusCode::OK
    );
    n.failed(Kind::Calendars, "dav", &refused()).await;
    assert!(shown(&state).await.is_empty());
    n.failed(Kind::Calendars, "dav", &anyhow!("other")).await;
    assert_eq!(shown(&state).await.len(), 1);

    // closed, then it worked, then the same again: shown
    dismiss(State(state.clone()), user(), query()).await;
    n.worked(Kind::Calendars, "dav").await;
    assert_eq!(
        dismiss(State(state.clone()), user(), query())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    n.failed(Kind::Calendars, "dav", &anyhow!("other")).await;
    assert_eq!(shown(&state).await.len(), 1);

    // the account deleted: gone, and a sync still running makes none
    db::delete_caldav_account(&state.db, USER, "dav")
        .await
        .unwrap();
    n.failed(Kind::Calendars, "dav", &anyhow!("other")).await;
    assert!(shown(&state).await.is_empty());
}

#[tokio::test]
async fn reasons_are_read_from_the_error_and_its_causes() {
    use std::io;
    let io = |kind| Error::from(io::Error::new(kind, "x")).context("connecting");
    let cases = [
        (io(io::ErrorKind::ConnectionRefused), Reason::Unreachable),
        (io(io::ErrorKind::TimedOut), Reason::Unreachable),
        (io(io::ErrorKind::PermissionDenied), Reason::Failed),
        (crate::jmap::JmapError::Unauthorized.into(), Reason::SignIn),
        (
            crate::jmap::oauth::SignInAgain.into(),
            Reason::SignInExpired,
        ),
        (
            crate::oidc_tokens::TokenError::Expired.into(),
            Reason::SignedOut,
        ),
        (anyhow!("what else"), Reason::Failed),
    ];
    for (e, reason) in cases {
        assert_eq!(Reason::of(&e.context(In("INBOX".into()))), reason);
    }
    // a server that is not there, through the JMAP client's own error
    let _ = rustls::crypto::ring::default_provider().install_default();
    let e = reqwest::get("http://127.0.0.1:1/").await.unwrap_err();
    let e = crate::public_net::request_error("asking", e);
    assert_eq!(Reason::of(&e), Reason::Unreachable);
    // each cause said once, cut to a bounded length
    let said = detail(&e);
    assert!(said.starts_with("asking: "), "{said}");
    assert_eq!(said.matches("127.0.0.1:1").count(), 1, "{said}");
    assert_eq!(detail(&anyhow!("ä".repeat(900))).chars().count(), 501);
}

/// A DAV server under `/`: one calendar, no address books, which it says with an error (a server for calendars alone).
/// `status` is what it answers everything with while it is not 207.
async fn dav_server(status: std::sync::Arc<std::sync::atomic::AtomicU16>) -> String {
    let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let status = status.load(std::sync::atomic::Ordering::SeqCst);
        async move {
            let body = axum::body::to_bytes(req.into_body(), usize::MAX).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            let found = if body.contains("addressbook") || !body.contains("propfind") {
                ""
            } else {
                r#"<d:response><d:href>/</d:href><d:propstat><d:prop><c:calendar-home-set><d:href>/</d:href></c:calendar-home-set></d:prop></d:propstat></d:response>
<d:response><d:href>/cal/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Cal</d:displayname></d:prop></d:propstat></d:response>"#
            };
            (
                StatusCode::from_u16(status).unwrap(),
                format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{found}</d:multistatus>"#),
            )
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
async fn a_calendar_sync_reports_and_clears() {
    use std::sync::atomic::{AtomicU16, Ordering};
    let status = std::sync::Arc::new(AtomicU16::new(207));
    let state = state_with_account(&dav_server(status.clone()).await).await;
    // it works: a server without address books is no error
    state.sync_manager.sync_user(USER).await.unwrap();
    assert_eq!(shown(&state).await, []);

    status.store(401, Ordering::SeqCst);
    state.sync_manager.sync_user(USER).await.unwrap();
    let mut reasons: Vec<_> = shown(&state)
        .await
        .into_iter()
        .map(|(kind, reason, item, _)| (kind, reason, item))
        .collect();
    // (both within a millisecond, maybe)
    reasons.sort();
    assert_eq!(
        reasons,
        [
            ("calendars".to_string(), "sign_in".to_string(), None),
            ("contacts".to_string(), "sign_in".to_string(), None),
        ]
    );

    status.store(207, Ordering::SeqCst);
    state.sync_manager.sync_user(USER).await.unwrap();
    assert_eq!(shown(&state).await, []);
}

#[tokio::test]
async fn a_mail_sync_reports_a_server_that_does_not_answer() {
    let state = app_state().await;
    let imap = crate::email_db::AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    crate::email_db::upsert_account(
        &state.db,
        USER,
        "mail",
        "Work",
        "127.0.0.1",
        1,
        "user",
        "pw",
        false,
        None,
        None,
        &imap,
        &state.encryption_key,
    )
    .await
    .unwrap();
    let sync = &state.email_sync_manager;
    // one mailbox, then the whole account
    for (mailbox, item) in [(Some("INBOX"), None), (None, None)] {
        sync.sync_and_report("mail", mailbox).await.unwrap_err();
        let told = shown(&state).await;
        assert_eq!(told.len(), 1);
        let (kind, reason, part, _) = told[0].clone();
        assert_eq!((kind.as_str(), reason.as_str()), ("mail", "unreachable"));
        assert_eq!(
            part, item,
            "the account could not be reached, not the folder"
        );
    }
}
