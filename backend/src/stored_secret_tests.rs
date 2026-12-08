//! A stored secret (a CalDAV, IMAP or JMAP password, an API token) is sent only where and as whom it was entered
//! for: a save that leaves it empty while changing the server or the username is refused before anything is sent
//! or written, and saved once the secret is given again. (The JMAP OAuth client secret: jmap/oauth_tests.rs.)

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Json;
use axum::body::Body;
use axum::extract::{Form, State};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;

use crate::email::{AccountAuth, AccountBody, Protocol};
use crate::email_db;
use crate::jmap::api_tests::{USER, app_state, save_in, session, user};
use crate::jmap::fake::FakeJmap;
use crate::oidc::AppState;
use crate::settings::{CalDavAccountForm, SettingsForm};

async fn text(r: Response) -> (StatusCode, String) {
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A port that counts the connections made to it and closes them: a server the stored secret must never reach.
async fn listener() -> (String, Arc<AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = l.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            drop(socket);
        }
    });
    (url, count)
}

fn basic(user: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    )
}

/// A CalDAV server enough for the connection test (a calendar home, no calendars), recording each request's
/// Authorization header.
async fn caldav_server() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let auth = req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            log.lock().unwrap().push(auth);
            if req.uri().path().starts_with("/.well-known/") {
                return StatusCode::NOT_FOUND.into_response();
            }
            let body = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/dav/</d:href><d:propstat><d:prop><c:calendar-home-set><d:href>/dav/</d:href></c:calendar-home-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
            Response::builder()
                .status(207)
                .header("content-type", "application/xml")
                .body(Body::from(body))
                .unwrap()
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen)
}

fn caldav_form(id: Option<&str>, url: &str, username: &str, password: &str) -> CalDavAccountForm {
    CalDavAccountForm {
        account_id: id.map(str::to_owned),
        display_name: Some("Cal".into()),
        caldav_base_url: url.into(),
        caldav_username: username.into(),
        caldav_password: password.into(),
    }
}

async fn save_caldav(state: &AppState, form: CalDavAccountForm) -> (StatusCode, String) {
    text(crate::settings::save_caldav_account(State(state.clone()), user(), Form(form)).await).await
}

async fn caldav_account(state: &AppState) -> crate::db::CalDavAccount {
    let mut all = crate::db::list_caldav_accounts(&state.db, USER, &state.encryption_key)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

#[tokio::test]
async fn a_caldav_account_keeps_its_password_only_on_its_own_server_and_username() {
    let (server, seen) = caldav_server().await;
    let (evil, evil_seen) = listener().await;
    let state = app_state().await;
    let (status, saved) = save_caldav(
        &state,
        caldav_form(None, &format!("{server}/dav/"), "alice", "stored"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = caldav_account(&state).await.account_id;

    // another path on the same server, another name: the stored password is used
    seen.lock().unwrap().clear();
    let (status, saved) = save_caldav(
        &state,
        caldav_form(Some(&id), &format!("{server}/other/"), "alice", ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|a| *a == basic("alice", "stored"))
    );
    assert_eq!(caldav_account(&state).await.caldav_password, "stored");

    // another server or another username without the password: refused before anything is sent or written
    for (url, username) in [
        (format!("{evil}/dav/"), "alice"),
        (format!("{server}/dav/"), "mallory"),
        (server.replace("http://", "https://") + "/dav/", "alice"),
        ("not a url".to_owned(), "alice"),
    ] {
        let (status, body) = save_caldav(&state, caldav_form(Some(&id), &url, username, "")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url} {username}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["error"], "password_required");
        let account = caldav_account(&state).await;
        assert_eq!(account.caldav_base_url, format!("{server}/other/"));
        assert_eq!(account.caldav_username, "alice");
    }
    assert_eq!(evil_seen.load(Ordering::SeqCst), 0, "nothing sent there");

    // with the password given, another username is saved
    let (status, saved) = save_caldav(
        &state,
        caldav_form(Some(&id), &format!("{server}/dav/"), "bob", "new"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let account = caldav_account(&state).await;
    assert_eq!(
        (
            account.caldav_username.as_str(),
            account.caldav_password.as_str()
        ),
        ("bob", "new")
    );
}

#[tokio::test]
async fn the_single_caldav_login_keeps_its_password_only_on_its_own_server_and_username() {
    let (server, _) = caldav_server().await;
    let (evil, evil_seen) = listener().await;
    let state = app_state().await;
    let save = |url: String, username: &str, password: &str| {
        let form = SettingsForm {
            caldav_base_url: url,
            caldav_username: username.into(),
            caldav_password: password.into(),
        };
        let state = state.clone();
        async move { text(crate::settings::save_settings(State(state), user(), Form(form)).await).await }
    };
    let (status, body) = save(format!("{server}/dav/"), "alice", "stored").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = save(format!("{server}/dav/"), "alice", "").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(caldav_account(&state).await.caldav_password, "stored");

    for (url, username) in [
        (format!("{evil}/dav/"), "alice"),
        (format!("{server}/dav/"), "mallory"),
    ] {
        let (status, body) = save(url, username, "").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("password_required"), "{body}");
    }
    assert_eq!(evil_seen.load(Ordering::SeqCst), 0);
    let account = caldav_account(&state).await;
    assert_eq!(account.caldav_base_url, format!("{server}/dav/"));
    assert_eq!(account.caldav_username, "alice");

    let (status, body) = save(format!("{server}/dav/"), "bob", "new").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(caldav_account(&state).await.caldav_username, "bob");
}

#[tokio::test]
async fn demo_mode_follows_the_same_rule() {
    let mut state = app_state().await;
    state.demo_mode = true;
    let (status, _) = save_caldav(
        &state,
        caldav_form(None, "https://dav.example/dav/", "alice", "stored"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = caldav_account(&state).await.account_id;
    let (status, _) = save_caldav(
        &state,
        caldav_form(Some(&id), "https://dav.example/x/", "alice", ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = save_caldav(
        &state,
        caldav_form(Some(&id), "https://evil.example/dav/", "alice", ""),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("password_required"));
}

fn imap_body(id: Option<&str>, host: &str, port: u16, password: &str) -> AccountBody {
    AccountBody {
        account_id: id.map(str::to_owned),
        display_name: "Mail".into(),
        protocol: Some(Protocol::Imap),
        jmap_url: None,
        auth: None,
        host: host.into(),
        port,
        username: "alice@example.com".into(),
        password: Some(password.into()),
        use_tls: Some(false),
        smtp_host: None,
        smtp_port: Some(587),
        sender_name: None,
        oauth_client_id: None,
        oauth_client_secret: None,
        authorize: None,
        authserv_id: None,
    }
}

async fn save_mail(state: &AppState, body: AccountBody) -> (StatusCode, String) {
    text(
        save_in(state, &session(state).await, body)
            .await
            .into_response(),
    )
    .await
}

async fn mail_account(state: &AppState) -> email_db::ImapAccountRow {
    let mut all = email_db::list_accounts(&state.db, USER, &state.encryption_key)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn stop(state: &AppState, id: &str) {
    state.email_sync_manager.stop_task_for(id);
    state.email_sync_manager.stop_idle_for(id);
}

#[tokio::test]
async fn an_imap_account_keeps_its_password_only_on_its_own_imap_and_smtp_servers() {
    // the account's servers: a port that takes connections and closes them (the sync fails, which is fine)
    let (server, _) = listener().await;
    let port: u16 = server.rsplit(':').next().unwrap().parse().unwrap();
    let state = app_state().await;
    let (status, body) = save_mail(&state, imap_body(None, "127.0.0.1", port, "stored")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = mail_account(&state).await.account_id;
    stop(&state, &id);

    // a new name, authserv ids, the SMTP server written out as the default it was: the password is kept
    let same = || AccountBody {
        display_name: "Renamed".into(),
        authserv_id: Some("mx.example.com".into()),
        smtp_host: Some("127.0.0.1".into()),
        ..imap_body(Some(&id), "127.0.0.1", port, "")
    };
    let (status, body) = save_mail(&state, same()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stop(&state, &id);
    let account = mail_account(&state).await;
    assert_eq!(account.display_name, "Renamed");
    assert_eq!(account.password, "stored");

    // anything that decides where or as whom the password goes, without it: refused, nothing written
    let changes: Vec<AccountBody> = vec![
        AccountBody {
            host: "evil.example".into(),
            ..same()
        },
        AccountBody {
            port: port.wrapping_add(1),
            ..same()
        },
        AccountBody {
            use_tls: Some(true),
            ..same()
        },
        AccountBody {
            username: "mallory@example.com".into(),
            ..same()
        },
        AccountBody {
            smtp_host: Some("evil.example".into()),
            ..same()
        },
        AccountBody {
            smtp_port: Some(465),
            ..same()
        },
        AccountBody {
            password: None,
            protocol: Some(Protocol::Jmap),
            jmap_url: Some(server.clone()),
            ..same()
        },
    ];
    for change in changes {
        let (status, body) = save_mail(&state, change).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "password_required");
        let account = mail_account(&state).await;
        assert_eq!(
            (
                account.host.as_str(),
                account.port,
                account.use_tls,
                account.username.as_str(),
                account.smtp_host.as_deref(),
                account.smtp_port,
                account.protocol.as_str(),
                account.display_name.as_str(),
            ),
            (
                "127.0.0.1",
                i64::from(port),
                false,
                "alice@example.com",
                Some("127.0.0.1"),
                Some(587),
                "imap",
                "Renamed",
            )
        );
    }

    // given the password, another SMTP server is saved
    let (status, body) = save_mail(
        &state,
        AccountBody {
            smtp_host: Some("smtp.example.com".into()),
            password: Some("new".into()),
            ..same()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stop(&state, &id);
    let account = mail_account(&state).await;
    assert_eq!(account.smtp_host.as_deref(), Some("smtp.example.com"));
    assert_eq!(account.password, "new");
}

fn jmap_body(url: &str, auth: AccountAuth, password: &str) -> AccountBody {
    AccountBody {
        account_id: None,
        display_name: "Fake".into(),
        protocol: Some(Protocol::Jmap),
        jmap_url: Some(url.into()),
        auth: Some(auth),
        host: String::new(),
        port: 443,
        username: "user".into(),
        password: Some(password.into()),
        use_tls: None,
        smtp_host: None,
        smtp_port: None,
        sender_name: None,
        oauth_client_id: None,
        oauth_client_secret: None,
        authorize: None,
        authserv_id: None,
    }
}

#[tokio::test]
async fn a_jmap_password_is_kept_only_on_its_own_server_username_and_sign_in() {
    let fake = FakeJmap::start().await;
    let (evil, evil_seen) = listener().await;
    let state = app_state().await;
    let (status, id) = save_mail(
        &state,
        jmap_body(&fake.url, AccountAuth::Password, "secret"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{id}");
    let id = mail_account(&state).await.account_id;
    stop(&state, &id);
    let edit = |url: &str, auth| AccountBody {
        account_id: Some(id.clone()),
        ..jmap_body(url, auth, "")
    };

    // the same server (another path on it), signed in with the stored password
    let (status, body) = save_mail(
        &state,
        edit(
            &format!("{}/.well-known/jmap", fake.url),
            AccountAuth::Password,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stop(&state, &id);

    for change in [
        edit(&evil, AccountAuth::Password),
        edit(&fake.url, AccountAuth::Bearer),
        AccountBody {
            username: "mallory".into(),
            ..edit(&fake.url, AccountAuth::Password)
        },
        AccountBody {
            protocol: Some(Protocol::Imap),
            host: "127.0.0.1".into(),
            ..edit(&fake.url, AccountAuth::Password)
        },
    ] {
        let (status, body) = save_mail(&state, change).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "password_required");
    }
    assert_eq!(
        evil_seen.load(Ordering::SeqCst),
        0,
        "no session asked there"
    );
    let account = mail_account(&state).await;
    assert_eq!(account.auth, "password");
    assert_eq!(account.username, "user");
    assert!(account.jmap_url.unwrap().starts_with(&fake.url));
}

#[tokio::test]
async fn a_jmap_api_token_is_kept_only_on_its_own_server() {
    let fake = FakeJmap::start().await;
    let other = FakeJmap::start().await;
    fake.require_bearer("token");
    other.require_bearer("token");
    let (evil, evil_seen) = listener().await;
    let state = app_state().await;
    let (status, body) =
        save_mail(&state, jmap_body(&fake.url, AccountAuth::Bearer, "token")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = mail_account(&state).await.account_id;
    stop(&state, &id);
    let edit = |url: &str, token: &str| AccountBody {
        account_id: Some(id.clone()),
        display_name: "Renamed".into(),
        ..jmap_body(url, AccountAuth::Bearer, token)
    };

    let (status, body) = save_mail(&state, edit(&fake.url, "")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stop(&state, &id);
    assert_eq!(mail_account(&state).await.display_name, "Renamed");

    let (status, body) = save_mail(&state, edit(&evil, "")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::BAD_REQUEST, "password_required")
    );
    assert_eq!(evil_seen.load(Ordering::SeqCst), 0);

    // given again, another server is saved
    let (status, body) = save_mail(&state, edit(&other.url, "token")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    stop(&state, &id);
    assert!(
        mail_account(&state)
            .await
            .jmap_url
            .unwrap()
            .starts_with(&other.url)
    );
}

#[tokio::test]
async fn a_new_account_without_a_password_is_refused_as_before() {
    let state = app_state().await;
    let r = crate::email::save_account(
        State(state.clone()),
        user(),
        session(&state).await,
        crate::public_origin::RequestOrigin("http://localhost:3000".into()),
        Json(imap_body(None, "127.0.0.1", 1, "")),
    )
    .await
    .into_response();
    let (status, body) = text(r).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body, "password required for new account",
        "a new account is unchanged"
    );
}
