//! The DAV client against local servers: credentials reach only the account's server.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};

use super::{CalDavClient, Service};
use crate::carddav;

/// A request a test server saw: method, path, and whether it carried credentials.
type Seen = (String, String, bool);

/// A local server answering with `answer(method, path)` (status, headers, body), recording what it saw.
async fn server(
    answer: impl Fn(&str, &str) -> (u16, Vec<(&'static str, String)>, String) + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let answer = Arc::new(answer);
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        let answer = answer.clone();
        async move {
            let method = req.method().to_string();
            let path = req.uri().path().to_owned();
            let auth = req.headers().contains_key("authorization");
            log.lock()
                .unwrap()
                .push((method.clone(), path.clone(), auth));
            let (status, headers, body) = answer(&method, &path);
            let mut resp = Response::builder().status(StatusCode::from_u16(status).unwrap());
            for (k, v) in headers {
                resp = resp.header(k, v);
            }
            resp.body(Body::from(body)).unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

fn client(base: &str) -> CalDavClient {
    let _ = rustls::crypto::ring::default_provider().install_default();
    CalDavClient::new(
        base.to_owned(),
        "alice".into(),
        "secret".into(),
        &crate::public_net::ServerPolicy::allowing_loopback(),
    )
    .unwrap()
}

fn multistatus(responses: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{responses}</d:multistatus>"#
    )
}

/// The other host: whatever it is asked, it answers 200, and records it.
async fn other() -> (String, Arc<Mutex<Vec<Seen>>>) {
    server(|_, _| (200, vec![], multistatus(""))).await
}

#[tokio::test]
async fn a_redirect_to_another_origin_is_refused_without_credentials_sent() {
    let (evil, evil_seen) = other().await;
    let target = format!("{evil}/steal/");
    let (base, seen) = server(move |_, path| match path {
        "/cal/" => (301, vec![("location", target.clone())], String::new()),
        _ => (404, vec![], String::new()),
    })
    .await;
    let c = client(&base);
    let e = c
        .propfind(&format!("{base}/cal/"), "0", "<propfind/>")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("not the account's server"), "{e}");
    let e = c
        .put_event(
            &format!("{base}/cal/x.ics"),
            "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
            super::Precondition::Any,
        )
        .await;
    assert!(e.is_err());
    // PUT /cal/x.ics was answered 404 by the account's server; the PROPFIND's redirect not followed
    assert!(
        evil_seen.lock().unwrap().is_empty(),
        "{:?}",
        evil_seen.lock().unwrap()
    );
    assert!(seen.lock().unwrap().iter().all(|(_, _, auth)| *auth));
}

#[tokio::test]
async fn a_relative_redirect_on_the_same_origin_is_followed() {
    let (base, seen) = server(|method, path| match (method, path) {
        ("PROPFIND", "/old/") => (308, vec![("location", "/new/".into())], String::new()),
        ("PROPFIND", "/new/") => (
            207,
            vec![],
            multistatus("<d:response><d:href>/new/</d:href></d:response>"),
        ),
        ("DELETE", "/new/a.ics") => (307, vec![("location", "b.ics".into())], String::new()),
        ("DELETE", "/new/b.ics") => (204, vec![], String::new()),
        _ => (404, vec![], String::new()),
    })
    .await;
    let c = client(&base);
    let xml = c
        .propfind(&format!("{base}/old/"), "0", "<propfind/>")
        .await
        .unwrap();
    assert!(xml.contains("/new/"));
    c.delete_event(&format!("{base}/new/a.ics"), None)
        .await
        .unwrap();
    let seen = seen.lock().unwrap();
    let paths: Vec<&str> = seen.iter().map(|(_, p, _)| p.as_str()).collect();
    assert_eq!(paths, ["/old/", "/new/", "/new/a.ics", "/new/b.ics"]);
}

#[tokio::test]
async fn a_stored_href_on_another_origin_is_never_requested() {
    let (evil, evil_seen) = other().await;
    let (base, _) = server(|_, _| (404, vec![], String::new())).await;
    let c = client(&base);
    let href = format!("{evil}/cal/x.ics");
    let e = c
        .put_event(
            &href,
            "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
            super::Precondition::Any,
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("refused"), "{e}");
    assert!(c.delete_event(&href, None).await.is_err());
    assert!(c.get_event(&href).await.is_err());
    assert!(
        c.register_push(
            &format!("{evil}/cal/"),
            "https://caley.example/push",
            "k",
            "a"
        )
        .await
        .is_err()
    );
    assert!(
        carddav::put_contact(
            &c,
            &format!("{evil}/ab/x.vcf"),
            "BEGIN:VCARD\r\nEND:VCARD\r\n",
            super::Precondition::New
        )
        .await
        .is_err()
    );
    assert!(
        carddav::delete_contact(&c, &format!("{evil}/ab/x.vcf"))
            .await
            .is_err()
    );
    assert!(evil_seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn well_known_discovery_moves_only_over_https() {
    // same origin, relative: discovery starts there
    let (base, _) = server(|_, path| match path {
        "/.well-known/caldav" => (301, vec![("location", "/dav/".into())], String::new()),
        _ => (404, vec![], String::new()),
    })
    .await;
    let c = client(&base);
    assert_eq!(
        c.start_url_for(Service::CalDav).await,
        format!("{base}/dav")
    );

    // another origin over http: not adopted, and nothing sent there
    let (evil, evil_seen) = other().await;
    let target = format!("{evil}/dav/");
    let (base, _) = server(move |_, path| match path {
        "/.well-known/caldav" | "/.well-known/carddav" => {
            (301, vec![("location", target.clone())], String::new())
        }
        _ => (404, vec![], String::new()),
    })
    .await;
    let c = client(&base);
    assert_eq!(c.start_url_for(Service::CalDav).await, base);
    assert_eq!(c.start_url_for(Service::CardDav).await, base);
    assert!(c.calendars().await.is_err());
    assert!(c.get_event(&format!("{evil}/dav/x.ics")).await.is_err());
    assert!(evil_seen.lock().unwrap().is_empty());
}

/// Discovery over https to another host (seeded: the test servers speak http) pins that host: its hrefs
/// are requested, a third host's are not.
#[tokio::test]
async fn the_origin_well_known_reached_is_the_accounts() {
    let (base, _) = server(|_, _| (404, vec![], String::new())).await;
    let c = client(&base);
    c.well_known[Service::CalDav as usize]
        .set(Some(
            url::Url::parse("https://dav.provider.example/dav/").unwrap(),
        ))
        .unwrap();
    let servers = c
        .servers_for(&url::Url::parse("https://dav.provider.example/cal/x.ics").unwrap())
        .await;
    assert!(
        servers
            .iter()
            .any(|s| s.host_str() == Some("dav.provider.example"))
    );
    assert!(
        super::pin::redirect_target(
            &url::Url::parse("https://dav.provider.example/cal/").unwrap(),
            "https://third.example/",
            &servers,
            "PROPFIND"
        )
        .is_err()
    );
}

#[tokio::test]
async fn an_absolute_href_on_another_origin_in_a_multistatus_is_skipped() {
    let (evil, evil_seen) = other().await;
    let foreign = format!("{evil}/home/evil/");
    let (base, _) = server(move |method, path| match (method, path) {
        ("PROPFIND", "/") => (
            207,
            vec![],
            multistatus("<d:response><d:href>/</d:href><d:propstat><d:prop><d:current-user-principal><d:href>/p/</d:href></d:current-user-principal></d:prop></d:propstat></d:response>"),
        ),
        ("PROPFIND", "/p/") => (
            207,
            vec![],
            multistatus("<d:response><d:href>/p/</d:href><d:propstat><d:prop><c:calendar-home-set><d:href>/home/</d:href></c:calendar-home-set></d:prop></d:propstat></d:response>"),
        ),
        ("PROPFIND", "/home/") => (
            207,
            vec![],
            multistatus(&format!(
                "<d:response><d:href>/home/</d:href></d:response>\
                 <d:response><d:href>/home/work/</d:href><d:propstat><d:prop><d:displayname>Work</d:displayname></d:prop></d:propstat></d:response>\
                 <d:response><d:href>{foreign}</d:href><d:propstat><d:prop><d:displayname>Evil</d:displayname></d:prop></d:propstat></d:response>"
            )),
        ),
        ("REPORT", "/home/work/") => (
            207,
            vec![],
            multistatus(&format!(
                "<d:sync-token>t2</d:sync-token>\
                 <d:response><d:href>/home/work/a.ics</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag><c:calendar-data>BEGIN:VCALENDAR\r\nEND:VCALENDAR</c:calendar-data></d:prop></d:propstat></d:response>\
                 <d:response><d:href>{foreign}b.ics</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag><c:calendar-data>BEGIN:VCALENDAR\r\nEND:VCALENDAR</c:calendar-data></d:prop></d:propstat></d:response>\
                 <d:response><d:href>{foreign}c.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>"
            )),
        ),
        _ => (404, vec![], String::new()),
    })
    .await;
    let c = client(&base);
    let calendars = c.calendars().await.unwrap();
    let hrefs: Vec<&str> = calendars.iter().map(|c| c.href.as_str()).collect();
    assert_eq!(hrefs, [format!("{base}/home/work/")]);
    let work = format!("{base}/home/work/");
    let sync = c.sync_collection(&work, Some("t1")).await.unwrap();
    let changed: Vec<&str> = sync.changed.iter().map(|(h, _, _)| h.as_str()).collect();
    assert_eq!(changed, [format!("{base}/home/work/a.ics")]);
    assert!(sync.deleted.is_empty());
    let all = c.fetch_all_raw(&work).await.unwrap();
    assert_eq!(all.len(), 1);
    assert!(evil_seen.lock().unwrap().is_empty());
}

/// Writes are conditional: `If-Match` the stored ETag (quoted again), `If-None-Match: *` for a new object; a
/// 412 is a `PreconditionFailed`; a PUT's ETag is returned as the cache stores it.
#[tokio::test]
async fn conditional_writes_send_their_precondition() {
    type Headers = (String, Option<String>, Option<String>);
    let seen: Arc<Mutex<Vec<Headers>>> = Arc::default();
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let header = |name: &str| {
                req.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let if_match = header("if-match");
            log.lock().unwrap().push((
                req.method().to_string(),
                if_match.clone(),
                header("if-none-match"),
            ));
            let status = match if_match.as_deref() {
                Some("\"stale\"") => StatusCode::PRECONDITION_FAILED,
                _ => StatusCode::CREATED,
            };
            Response::builder()
                .status(status)
                .header("etag", "\"v2\"")
                .body(Body::empty())
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = client(&base);
    let href = format!("{base}/cal/a.ics");
    let ical = "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";

    let etag = c
        .put_event(&href, ical, super::Precondition::New)
        .await
        .unwrap();
    assert_eq!(etag.as_deref(), Some("v2"));
    c.put_event(&href, ical, super::Precondition::Matches("v1"))
        .await
        .unwrap();
    let e = c
        .put_event(&href, ical, super::Precondition::Matches("stale"))
        .await
        .unwrap_err();
    assert!(super::is_precondition_failed(&e), "{e}");
    let e = c.delete_event(&href, Some("stale")).await.unwrap_err();
    assert!(super::is_precondition_failed(&e), "{e}");
    c.delete_event(&href, Some("W/\"weak")).await.unwrap();
    c.put_event(&href, ical, super::Precondition::matching(None))
        .await
        .unwrap();

    let seen = seen.lock().unwrap();
    let h = |m: &str, a: Option<&str>, b: Option<&str>| {
        (m.to_owned(), a.map(str::to_owned), b.map(str::to_owned))
    };
    assert_eq!(
        *seen,
        [
            h("PUT", None, Some("*")),
            h("PUT", Some("\"v1\""), None),
            h("PUT", Some("\"stale\""), None),
            h("DELETE", Some("\"stale\""), None),
            h("DELETE", None, None),
            h("PUT", None, None),
        ]
    );
}

/// Saving an account on a server at an address that is not public (an address or a name resolving to one) is
/// refused before anything is sent there, and the answer says why (and how the operator allows it).
#[tokio::test]
async fn an_account_on_a_private_address_is_refused() {
    let (base, seen) = other().await;
    let state =
        crate::jmap::api_tests::app_state_with(crate::public_net::ServerPolicy::default()).await;
    let port = url::Url::parse(&base).unwrap().port().unwrap();
    for url in [
        format!("{base}/dav/"),
        format!("http://localhost:{port}/dav/"),
    ] {
        let form = serde_json::from_value(serde_json::json!({
            "caldav_base_url": url,
            "caldav_username": "alice",
            "caldav_password": "secret",
        }))
        .unwrap();
        let r = crate::settings::save_caldav_account(
            axum::extract::State(state.clone()),
            crate::jmap::api_tests::user(),
            axum::extract::Form(form),
        )
        .await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{url}");
        let body = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("not on a public address"), "{url}: {body}");
        assert!(body.contains("ALLOW_PRIVATE_SERVERS"), "{url}: {body}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

/// A client of `limits` for `base`.
fn limited(base: &str, limits: super::DavLimits) -> CalDavClient {
    let _ = rustls::crypto::ring::default_provider().install_default();
    CalDavClient::with_limits(
        base.to_owned(),
        "alice".into(),
        "secret".into(),
        &crate::public_net::ServerPolicy::allowing_loopback(),
        limits,
    )
    .unwrap()
}

/// An answer larger than the client reads is an error, not held; a server that does not answer is given up on.
#[tokio::test]
async fn answers_are_bounded_in_size_and_time() {
    let (base, _) = server(|_, _| (207, vec![], multistatus(&"x".repeat(4000)))).await;
    let small = super::DavLimits {
        max_response: 1000,
        ..super::DavLimits::DEFAULT
    };
    let e = limited(&base, small)
        .propfind(&format!("{base}/cal/"), "0", "<propfind/>")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("larger than 1000 bytes"), "{e:#}");
    client(&base)
        .propfind(&format!("{base}/cal/"), "0", "<propfind/>")
        .await
        .unwrap();

    // accepts connections and never answers
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((sock, _)) = listener.accept().await {
            held.push(sock);
        }
    });
    let quick = super::DavLimits {
        read_timeout: std::time::Duration::from_millis(200),
        timeout: std::time::Duration::from_secs(5),
        ..super::DavLimits::DEFAULT
    };
    let started = std::time::Instant::now();
    limited(&silent, quick)
        .propfind(&format!("{silent}/cal/"), "0", "<propfind/>")
        .await
        .unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
}
