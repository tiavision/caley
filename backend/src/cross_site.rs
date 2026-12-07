//! Writes another site makes are refused. The session cookie is `SameSite=Lax`, which keeps it off a
//! cross-site POST but not off one from a same-site origin (another subdomain of the registrable domain:
//! another app, user content), and a form or a multipart body needs no preflight. So every request with
//! an unsafe method (anything but GET, HEAD, OPTIONS), on any path, is checked before a session is
//! loaded, a handler runs or a body is read:
//!
//! - `Sec-Fetch-Site` decides when it is there: `same-origin` and `none` (the user's own) pass,
//!   `same-site` and `cross-site` are refused. Browsers send it on secure origins (https, localhost).
//! - Without it, an `Origin` must name the host the request was made to (`public_origin.rs`; host and
//!   port, not the scheme); `null` is refused. Plain-http origins other than localhost get here.
//! - Neither: not a browser (a CalDAV server's push webhook, the Android app's own requests, curl),
//!   which a page cannot make: a page cannot take these headers off its requests.
//!
//! `GET /logout` has its own check (oidc.rs).

use crate::api::ApiError;
use crate::public_origin::OriginConfig;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};
use std::net::SocketAddr;
use std::sync::Arc;

pub async fn refuse(
    State(origin): State<Arc<OriginConfig>>,
    request: Request,
    next: Next,
) -> Response {
    if is_safe(request.method()) || from_this_site(&origin, &request) {
        return next.run(request).await;
    }
    (StatusCode::FORBIDDEN, Json(ApiError::new("cross_site"))).into_response()
}

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Whether a write comes from the app's own pages, the user, or no browser at all (module docs).
fn from_this_site(origin: &OriginConfig, request: &Request) -> bool {
    let headers = request.headers();
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }
    let Some(request_origin) = headers.get("origin") else {
        return true;
    };
    let Ok(request_origin) = request_origin.to_str() else {
        return false;
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let authority = request.uri().authority().map(|a| a.as_str());
    origin.is_request_origin(request_origin, headers, authority, peer)
}

#[cfg(test)]
mod tests {
    use crate::oidc::AppState;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{Request, StatusCode};
    use std::net::SocketAddr;
    use std::sync::Arc;
    use tower::ServiceExt;

    /// The whole app as `main` serves it, in demo mode (its sign-in), with the demo's data, and
    /// `10.0.0.1` as a trusted proxy.
    async fn app() -> (Router, AppState, String) {
        let mut state = crate::jmap::api_tests::app_state().await;
        state.demo_mode = true;
        state.origin = Arc::new(
            crate::public_origin::OriginConfig::new("http://localhost:3000", &["10.0.0.1".into()])
                .unwrap(),
        );
        crate::demo::seed(
            &state.db,
            &state.encryption_key,
            &state.data_dir,
            "http://localhost:3000",
        )
        .await
        .unwrap();
        let store = crate::session_store::SqliteStore::new(state.db.clone());
        store.migrate().await.unwrap();
        let app = crate::app(state.clone(), store, state.data_dir.to_str().unwrap()).unwrap();
        // signed in with no Sec-Fetch-Site or Origin, as a client that is not a browser
        let response = app
            .clone()
            .oneshot(Request::post("/auth/login").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()["set-cookie"].to_str().unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        (app, state, cookie)
    }

    struct Call {
        method: &'static str,
        uri: &'static str,
        content_type: Option<&'static str>,
        body: &'static str,
    }

    const TOGGLE: Call = Call {
        method: "POST",
        uri: "/api/calendar/toggle",
        content_type: Some("application/x-www-form-urlencoded"),
        body: "account_id=demo-caldav&href=%2Fcross-site%2F&active=false",
    };
    const IMPORT: Call = Call {
        method: "POST",
        uri: "/api/import",
        content_type: Some("multipart/form-data; boundary=XB"),
        body: "--XB\r\nContent-Disposition: form-data; name=\"account_id\"\r\n\r\nnone\r\n\
               --XB\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.ics\"\r\n\r\nx\r\n--XB--\r\n",
    };
    const BODILESS: Call = Call {
        method: "POST",
        uri: "/api/notifications/test",
        content_type: None,
        body: "",
    };
    const JSON_ROUTE: Call = Call {
        method: "PUT",
        uri: "/api/email/identities/order",
        content_type: Some("application/json"),
        body: r#"{"order": []}"#,
    };
    const WEBHOOK: Call = Call {
        method: "POST",
        uri: "/api/push/webhook?token=nobody",
        content_type: None,
        body: "",
    };
    const STATIC: Call = Call {
        method: "POST",
        uri: "/calendar/",
        content_type: None,
        body: "",
    };

    async fn send(
        app: &Router,
        cookie: &str,
        call: &Call,
        headers: &[(&str, &str)],
        peer: Option<&str>,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(call.method)
            .uri(call.uri)
            .header("host", "localhost:3000")
            .header("cookie", cookie);
        if let Some(content_type) = call.content_type {
            builder = builder.header("content-type", content_type);
        }
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let mut request = builder.body(Body::from(call.body)).unwrap();
        if let Some(peer) = peer {
            let peer: SocketAddr = peer.parse().unwrap();
            request.extensions_mut().insert(ConnectInfo(peer));
        }
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    fn refused((status, body): &(StatusCode, String)) -> bool {
        *status == StatusCode::FORBIDDEN && body == r#"{"error":"cross_site"}"#
    }

    async fn deactivated(state: &AppState) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM deactivated_calendars")
            .fetch_one(&state.db)
            .await
            .unwrap()
    }

    /// A same-site or cross-site write is refused before its handler runs; the app's own, the user's and a
    /// client's that is not a browser pass.
    #[tokio::test]
    async fn writes_from_another_site_are_refused() {
        let (app, state, cookie) = app().await;
        let routes = [&TOGGLE, &IMPORT, &BODILESS, &JSON_ROUTE, &WEBHOOK, &STATIC];
        for call in routes {
            for site in ["same-site", "cross-site"] {
                let answer = send(&app, &cookie, call, &[("sec-fetch-site", site)], None).await;
                assert!(refused(&answer), "{} {site}: {answer:?}", call.uri);
            }
        }
        assert_eq!(deactivated(&state).await, 0, "the toggle's handler ran");

        for call in routes {
            for headers in [
                &[("sec-fetch-site", "same-origin")][..],
                &[("sec-fetch-site", "none")],
                &[],
                // Sec-Fetch-Site decides when it is there
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("origin", "http://localhost:3000"),
                ],
            ] {
                let answer = send(&app, &cookie, call, headers, None).await;
                assert!(!refused(&answer), "{} {headers:?}: {answer:?}", call.uri);
            }
        }
        // a row each time (the href is stored encrypted, with a nonce of its own)
        assert_eq!(
            deactivated(&state).await,
            4,
            "the toggle's handler did not run each time"
        );
        // the handlers' own answers, so they ran
        let ok = |call| {
            send(
                &app,
                &cookie,
                call,
                &[("sec-fetch-site", "same-origin")],
                None,
            )
        };
        assert_eq!(ok(&TOGGLE).await.0, StatusCode::OK);
        assert_eq!(ok(&BODILESS).await.0, StatusCode::OK);
        assert_eq!(ok(&JSON_ROUTE).await.0, StatusCode::OK);
        assert_eq!(ok(&WEBHOOK).await.0, StatusCode::CREATED);
        assert_eq!(ok(&IMPORT).await.0, StatusCode::BAD_REQUEST);

        // the demo's sign-in too
        let login = Call {
            method: "POST",
            uri: "/auth/login",
            content_type: None,
            body: "",
        };
        let answer = send(&app, "", &login, &[("sec-fetch-site", "cross-site")], None).await;
        assert!(refused(&answer), "{answer:?}");
    }

    /// Without Sec-Fetch-Site (plain http other than localhost), the Origin must be the host asked.
    #[tokio::test]
    async fn without_sec_fetch_site_the_origin_must_be_this_host() {
        let (app, state, cookie) = app().await;
        for call in [&TOGGLE, &IMPORT, &BODILESS, &JSON_ROUTE, &WEBHOOK] {
            for origin in ["http://localhost:3000", "https://localhost:3000"] {
                let answer = send(&app, &cookie, call, &[("origin", origin)], None).await;
                assert!(!refused(&answer), "{} {origin}: {answer:?}", call.uri);
            }
            for origin in [
                "http://other.localhost:3000",
                "http://localhost:3001",
                "https://evil.example",
                "null",
            ] {
                let answer = send(&app, &cookie, call, &[("origin", origin)], None).await;
                assert!(refused(&answer), "{} {origin}: {answer:?}", call.uri);
            }
            // behind a trusted proxy: the host it forwarded
            let forwarded = [
                ("origin", "https://cal.example.com"),
                ("x-forwarded-host", "cal.example.com"),
                ("x-forwarded-proto", "https"),
            ];
            let answer = send(&app, &cookie, call, &forwarded, Some("10.0.0.1:5000")).await;
            assert!(!refused(&answer), "{} via proxy: {answer:?}", call.uri);
            // ... and only from that proxy
            let answer = send(&app, &cookie, call, &forwarded, Some("10.0.0.9:5000")).await;
            assert!(refused(&answer), "{} forged forward: {answer:?}", call.uri);
        }
        // the toggle ran for the three origins that passed, not for the five refused
        assert_eq!(deactivated(&state).await, 3);
    }

    /// A refusal has the security headers and sets no session.
    #[tokio::test]
    async fn a_refusal_gets_the_security_headers_and_no_session() {
        let (app, _, _) = app().await;
        let request = Request::post("/auth/login")
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert!(response.headers().contains_key("content-security-policy"));
        assert!(!response.headers().contains_key("set-cookie"));
    }

    /// Reads are never refused, wherever they come from.
    #[tokio::test]
    async fn reads_are_never_refused() {
        let (app, _, cookie) = app().await;
        for method in ["GET", "HEAD"] {
            let call = Call {
                method,
                uri: "/api/user",
                content_type: None,
                body: "",
            };
            for headers in [
                &[("sec-fetch-site", "cross-site")][..],
                &[("origin", "https://evil.example")],
            ] {
                let answer = send(&app, &cookie, &call, headers, None).await;
                assert_eq!(answer.0, StatusCode::OK, "{method} {headers:?}");
            }
        }
    }
}
