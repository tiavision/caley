//! The mail handlers with JMAP accounts, called as axum calls them, against the fake server: saving an account
//! (its session checked first), listing it, flags, the trash, sending.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;

use super::fake::FakeJmap;
use super::tests::mail;
use crate::email::{AccountAuth, AccountBody, Protocol};
use crate::email_db;
use crate::oidc::{AppState, CurrentUser};

pub(crate) const USER: &str = "api-user@example.com";

/// An app state over a fresh database, as `main` builds it (no OIDC provider, not demo mode), its users' servers
/// allowed on loopback (the tests' servers are on 127.0.0.1).
pub(crate) async fn app_state() -> AppState {
    app_state_with(crate::public_net::ServerPolicy::allowing_loopback()).await
}

/// `app_state` with the policy `servers` for the users' servers.
pub(crate) async fn app_state_with(servers: crate::public_net::ServerPolicy) -> AppState {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = std::env::temp_dir().join(format!("caley-api-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
        .await
        .unwrap();
    crate::db::ensure_user(&db, USER, None).await.unwrap();
    let key = [5; 32];
    let broadcaster = Arc::new(crate::sse::SseBroadcaster::new());
    let tokens = Arc::new(crate::oidc_tokens::OidcTokens::new(db.clone(), key, None));
    let origin = url::Url::parse("http://localhost:3000").unwrap();
    let notifier = Arc::new(
        crate::notifications::Notifier::new(db.clone(), key, origin.as_str(), false).unwrap(),
    );
    let wiki = crate::wiki::open(
        &dir,
        "wiki",
        &crate::search::SearchMode::Default,
        crate::wiki::MAX_FILE_MB,
        db.clone(),
    )
    .await
    .unwrap();
    AppState {
        visitors: Arc::default(),
        wiki,
        wiki_max_file_mb: crate::wiki::MAX_FILE_MB,
        undos: Arc::default(),
        diagrams: Arc::new(crate::diagrams::Diagrams::new(None)),
        agents: Arc::new(crate::agents::Agents::new().unwrap()),
        wiki_links: Arc::default(),
        sealed_live: Arc::default(),
        sync_manager: crate::sync::SyncManager::new(
            db.clone(),
            key,
            Arc::clone(&broadcaster),
            origin.to_string(),
            60,
            crate::search::SearchMode::Default,
            false,
            servers.clone(),
        ),
        email_sync_manager: crate::email_sync::EmailSyncManager::new(
            db.clone(),
            key,
            Arc::clone(&broadcaster),
            60,
            crate::search::SearchMode::Default,
            dir.clone(),
            false,
            Arc::clone(&tokens),
            servers,
        ),
        db,
        do_oidc_logout: false,
        oidc_user_id_claim: crate::oidc::UserIdClaim::Sub,
        encryption_key: key,
        notifier,
        sse_broadcaster: broadcaster,
        oidc_enabled: true,
        search_mode: crate::search::SearchMode::Default,
        map_url: String::new(),
        data_dir: dir,
        webauthn: Arc::new(
            webauthn_rs::WebauthnBuilder::new("localhost", &origin)
                .unwrap()
                .build()
                .unwrap(),
        ),
        demo_mode: false,
        sandboxes: None,
        oidc_provider: None,
        app_auth: None,
        origin: Arc::new(crate::public_origin::OriginConfig::new(origin.as_str(), &[]).unwrap()),
        oidc_tokens: tokens,
        oidc_scopes: Vec::new(),
    }
}

pub(crate) fn user() -> CurrentUser {
    CurrentUser {
        user_id: USER.into(),
        display_name: None,
    }
}

pub(crate) fn body(
    fake: &FakeJmap,
    auth: AccountAuth,
    username: &str,
    password: &str,
) -> AccountBody {
    AccountBody {
        account_id: None,
        display_name: "Fake".into(),
        protocol: Some(Protocol::Jmap),
        jmap_url: Some(fake.url.clone()),
        auth: Some(auth),
        host: String::new(),
        port: 0,
        username: username.into(),
        password: Some(password.into()),
        use_tls: None,
        smtp_host: Some("ignored.example".into()),
        smtp_port: Some(25),
        sender_name: Some("Me".into()),
        oauth_client_id: None,
        oauth_client_secret: None,
        authorize: None,
        authserv_id: None,
    }
}

pub(crate) async fn text(r: axum::response::Response) -> (StatusCode, String) {
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A signed-in session over the app's database, as the session layer gives handlers.
pub(crate) async fn session(state: &AppState) -> tower_sessions::Session {
    let store = crate::session_store::SqliteStore::new(state.db.clone());
    let _ = store.migrate().await;
    let session = tower_sessions::Session::new(None, Arc::new(store), None);
    session.insert("user_id", USER).await.unwrap();
    session
}

/// Saves an account with a session; the answer.
pub(crate) async fn save_in(
    state: &AppState,
    session: &tower_sessions::Session,
    body: AccountBody,
) -> axum::response::Response {
    save_from(state, session, "http://localhost:3000", body).await
}

/// Saves an account with a session, the page at `origin`; the answer.
pub(crate) async fn save_from(
    state: &AppState,
    session: &tower_sessions::Session,
    origin: &str,
    body: AccountBody,
) -> axum::response::Response {
    crate::email::save_account(
        State(state.clone()),
        user(),
        session.clone(),
        crate::public_origin::RequestOrigin(origin.into()),
        Json(body),
    )
    .await
    .into_response()
}

/// Saves a JMAP account; its id.
pub(crate) async fn save(state: &AppState, body: AccountBody) -> (StatusCode, String) {
    let r = save_in(state, &session(state).await, body).await;
    let (status, text) = text(r).await;
    if status == StatusCode::OK {
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        return (status, v["account_id"].as_str().unwrap().to_owned());
    }
    (status, text)
}

#[tokio::test]
async fn a_jmap_account_is_saved_once_its_session_answers() {
    let fake = FakeJmap::start().await;
    let state = app_state().await;
    let (status, id) = save(&state, body(&fake, AccountAuth::Password, "user", "secret")).await;
    assert_eq!(status, StatusCode::OK, "{id}");

    let account = email_db::get_account(&state.db, &id, USER, &state.encryption_key)
        .await
        .unwrap()
        .unwrap();
    assert!(account.is_jmap());
    assert_eq!(
        account.jmap_url.as_deref(),
        Some(format!("{}/.well-known/jmap", fake.url).as_str())
    );
    assert_eq!(account.host, "127.0.0.1", "the host of its URL");
    assert!(!account.use_tls, "an http:// URL");
    assert_eq!(account.smtp_host, None, "no SMTP server for JMAP");
    let identities = email_db::list_identities(&state.db, USER).await.unwrap();
    assert_eq!(
        identities[0].email, "user",
        "the default identity has the username"
    );

    let r = crate::email::list_accounts(State(state.clone()), user())
        .await
        .into_response();
    let (_, listed) = text(r).await;
    let v: serde_json::Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(v["accounts"][0]["protocol"], "jmap");
    assert_eq!(v["accounts"][0]["auth"], "password");
    assert!(
        v["accounts"][0]["jmap_url"]
            .as_str()
            .unwrap()
            .ends_with("/.well-known/jmap")
    );
    state.email_sync_manager.stop_idle_for(&id);
    state.email_sync_manager.stop_task_for(&id);
}

/// A server on an address that is not public (the fake's 127.0.0.1) is refused before anything is sent to it, with
/// the answer saying so (and how the operator allows it); also an OAuth account's metadata is not asked for there.
#[tokio::test]
async fn a_jmap_account_on_a_private_address_is_refused() {
    let fake = FakeJmap::start().await;
    let state = app_state_with(crate::public_net::ServerPolicy::default()).await;
    let (status, message) =
        save(&state, body(&fake, AccountAuth::Password, "user", "secret")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("not on a public address"), "{message}");
    assert!(message.contains("ALLOW_PRIVATE_SERVERS"), "{message}");

    let mut oauth = body(&fake, AccountAuth::Oauth, "user", "");
    oauth.oauth_client_id = Some("caley".into());
    let (status, message) = save(&state, oauth).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("ALLOW_PRIVATE_SERVERS"), "{message}");
    assert!(
        email_db::list_accounts(&state.db, USER, &state.encryption_key)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_refused_sign_in_is_not_saved() {
    let fake = FakeJmap::start().await;
    let state = app_state().await;
    let (status, message) = save(&state, body(&fake, AccountAuth::Password, "user", "wrong")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("refused"), "{message}");
    assert!(
        email_db::list_accounts(&state.db, USER, &state.encryption_key)
            .await
            .unwrap()
            .is_empty()
    );

    let (status, message) = save(
        &state,
        AccountBody {
            jmap_url: Some("http://127.0.0.1:9".into()),
            ..body(&fake, AccountAuth::Password, "user", "secret")
        },
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("could not be used"), "{message}");
}

#[tokio::test]
async fn an_oidc_account_needs_a_kept_sign_in_and_no_password() {
    let fake = FakeJmap::start().await;
    fake.require_bearer("oidc-token");
    let state = app_state().await;
    let mut b = body(&fake, AccountAuth::Oidc, "", "");
    b.password = None;
    let (status, message) = save(&state, b).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("sign in"), "{message}");

    state
        .oidc_tokens
        .store(USER, "oidc-token", None, None)
        .await
        .unwrap();
    let mut b = body(&fake, AccountAuth::Oidc, "", "");
    b.password = None;
    let (status, id) = save(&state, b).await;
    assert_eq!(status, StatusCode::OK, "{id}");
    let account = email_db::get_account(&state.db, &id, USER, &state.encryption_key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.auth, "oidc");
    assert_eq!(
        account.username, "user@example.com",
        "the session's username"
    );
    assert_eq!(account.password, "");
    state.email_sync_manager.stop_idle_for(&id);
    state.email_sync_manager.stop_task_for(&id);
}

#[tokio::test]
async fn another_jmap_server_drops_the_cache_of_the_old_one() {
    let fake = FakeJmap::start().await;
    let other = FakeJmap::start().await;
    let state = app_state().await;
    let (_, id) = save(&state, body(&fake, AccountAuth::Password, "user", "secret")).await;
    state.email_sync_manager.stop_task_for(&id);
    state.email_sync_manager.stop_idle_for(&id);
    fake.deliver(
        &[&fake.mailbox_id("inbox")],
        &mail("Old server", "a@example.org"),
        &[],
    );
    let (account, _) = state.email_sync_manager.load_account(&id).await.unwrap();
    state
        .email_sync_manager
        .jmap_sync(&account, USER, None)
        .await
        .unwrap();
    assert_eq!(
        email_db::list_mailboxes(&state.db, crate::email_db::MailAccountId::internal(&id))
            .await
            .unwrap()
            .len(),
        5
    );

    // another server: the password is given again (an empty one is refused there, stored_secret_tests.rs)
    let mut b = body(&other, AccountAuth::Password, "user", "secret");
    b.account_id = Some(id.clone());
    let (status, _) = save(&state, b).await;
    assert_eq!(status, StatusCode::OK);
    state.email_sync_manager.stop_task_for(&id);
    state.email_sync_manager.stop_idle_for(&id);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cached_messages WHERE account_id = ?")
        .bind(&id)
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(n, 0, "the old server's messages are gone");
    assert!(
        crate::email_db::jmap_db::jmap_state(&state.db, &id, "Email")
            .await
            .unwrap()
            .is_none()
    );
    let account = email_db::get_account(&state.db, &id, USER, &state.encryption_key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.password, "secret");
}

/// A saved, synced JMAP account over the fake: (state, account id).
async fn synced(fake: &FakeJmap) -> (AppState, String) {
    let state = app_state().await;
    let (_, id) = save(&state, body(fake, AccountAuth::Password, "user", "secret")).await;
    state.email_sync_manager.stop_task_for(&id);
    state.email_sync_manager.stop_idle_for(&id);
    let (account, _) = state.email_sync_manager.load_account(&id).await.unwrap();
    state
        .email_sync_manager
        .jmap_sync(&account, USER, None)
        .await
        .unwrap();
    (state, id)
}

#[tokio::test]
async fn flag_and_delete_handlers_change_the_server() {
    let fake = FakeJmap::start().await;
    let inbox = fake.mailbox_id("inbox");
    let email = fake.deliver(&[&inbox], &mail("Handled", "a@example.org"), &[]);
    let (state, id) = synced(&fake).await;
    let uid: i64 = sqlx::query_scalar(
        "SELECT uid FROM cached_messages WHERE account_id = ? AND mailbox = 'INBOX'",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await
    .unwrap();

    let r = crate::email::messages::update_flags(
        State(state.clone()),
        user(),
        Json(crate::email::messages::FlagsBody {
            account_id: id.clone(),
            mailbox: "INBOX".into(),
            uid: uid as u32,
            flags: vec!["\\Flagged".into()],
            set: true,
        }),
    )
    .await
    .into_response();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(fake.email(&email).unwrap().keywords.contains("$flagged"));

    // a deletion outside the trash is a move to the trash (its role)
    let r = crate::email::messages::delete_message(
        State(state.clone()),
        user(),
        axum::extract::Query(crate::email::messages::DeleteMessageQuery {
            account_id: id.clone(),
            mailbox: "INBOX".into(),
            uid: uid as u32,
        }),
    )
    .await
    .into_response();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    let trash = fake.mailbox_id("trash");
    assert_eq!(
        fake.email(&email).unwrap().mailbox_ids,
        [trash].into_iter().collect()
    );
}

/// What the server did not do is not done in the cache: nothing would ever put it back, since nothing changed there.
#[tokio::test]
async fn a_message_the_server_does_not_move_stays() {
    use crate::email::messages::*;
    let fake = FakeJmap::start().await;
    let inbox = fake.mailbox_id("inbox");
    fake.deliver(&[&inbox], &mail("Stays", "a@example.org"), &[]);
    let (state, id) = synced(&fake).await;
    let uid = cached_uid(&state, &id, "INBOX").await;
    let to_nowhere = MoveMessageBody {
        account_id: id.clone(),
        mailbox: "INBOX".into(),
        uid,
        dest_mailbox: "Nowhere".into(),
    };
    let r = move_message(State(state.clone()), user(), Json(to_nowhere)).await;
    assert_eq!(r.into_response().status(), StatusCode::BAD_GATEWAY);
    assert_eq!(cached_uid(&state, &id, "INBOX").await, uid);
}

#[tokio::test]
async fn emptying_a_jmap_trash_by_date_is_unsupported() {
    let fake = FakeJmap::start().await;
    let (state, id) = synced(&fake).await;
    let r = crate::email::messages::empty_trash(
        State(state.clone()),
        user(),
        Json(crate::email::messages::EmptyTrashBody {
            account_id: id,
            mailbox: "Deleted Items".into(),
            days: 30,
        }),
    )
    .await
    .into_response();
    let (status, body) = text(r).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    assert!(body.contains("savedate_unsupported"));
}

#[tokio::test]
async fn the_user_says_whether_an_oidc_sign_in_is_kept() {
    let state = app_state().await;
    let read = |state: AppState| async move {
        let session = session(&state).await;
        let r = crate::oidc::user_info(State(state), user(), session)
            .await
            .into_response();
        let (_, body) = text(r).await;
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["oidc_signed_in"].clone()
    };
    assert_eq!(read(state.clone()).await, false);
    state
        .oidc_tokens
        .store(USER, "t", None, None)
        .await
        .unwrap();
    assert_eq!(read(state.clone()).await, true);
}

#[tokio::test]
async fn logout_ends_the_session_only_with_its_token() {
    let state = app_state().await;
    let session = session(&state).await;
    let token = crate::oidc::logout_token(&session).await;
    let logout = |query: String, site: &'static str| {
        let (state, session) = (state.clone(), session.clone());
        async move {
            let mut headers = axum::http::HeaderMap::new();
            headers.insert("sec-fetch-site", site.parse().unwrap());
            let uri: axum::http::Uri = format!("/logout{query}").parse().unwrap();
            let query = axum::extract::Query::try_from_uri(&uri).unwrap();
            let r = crate::oidc::logout_handler(
                State(state),
                crate::public_origin::RequestOrigin("http://localhost:3000".into()),
                session.clone(),
                headers,
                query,
            )
            .await;
            assert!(r.status().is_redirection());
            // still signed in?
            session.get::<String>("user_id").await.unwrap().is_some()
        }
    };
    // a mail's link to /logout is on the app's own page: same-origin, without the token
    assert!(logout(String::new(), "same-origin").await);
    assert!(logout("?t=wrong".into(), "same-origin").await);
    assert!(logout(format!("?t={token}"), "cross-site").await);
    assert!(!logout(format!("?t={token}"), "same-origin").await);
}

async fn cached_uid(state: &AppState, id: &str, mailbox: &str) -> u32 {
    sqlx::query_scalar::<_, i64>(
        "SELECT uid FROM cached_messages WHERE account_id = ? AND mailbox = ?",
    )
    .bind(id)
    .bind(mailbox)
    .fetch_one(&state.db)
    .await
    .unwrap() as u32
}

async fn report(state: &AppState, id: &str, mailbox: &str, uid: u32, spam: bool) -> String {
    let r = crate::email::messages::report_spam(
        State(state.clone()),
        user(),
        Json(crate::email::messages::ReportSpamBody {
            messages: vec![crate::email::messages::MessageRef {
                account_id: id.to_owned(),
                mailbox: mailbox.to_owned(),
                uid,
            }],
            spam,
        }),
    )
    .await
    .into_response();
    let (status, body) = text(r).await;
    assert_eq!(status, StatusCode::OK);
    let mut body: serde_json::Value = serde_json::from_str(&body).unwrap();
    // (random; undo_tests.rs has what it does)
    let answer = body.as_object_mut().unwrap();
    answer.remove("undo");
    answer.remove("moved");
    body.to_string()
}

#[tokio::test]
async fn reporting_spam_moves_to_junk_and_sets_the_keywords() {
    let fake = FakeJmap::start().await;
    let junk = fake.mailbox_id("junk");
    let inbox = fake.mailbox_id("inbox");
    let email = fake.deliver(
        &[&inbox],
        &mail("Cheap pills", "a@example.org"),
        &["$notjunk"],
    );
    let (state, id) = synced(&fake).await;

    let uid = cached_uid(&state, &id, "INBOX").await;
    assert_eq!(
        report(&state, &id, "INBOX", uid, true).await,
        r#"{"failed":[]}"#
    );
    let e = fake.email(&email).unwrap();
    assert_eq!(e.mailbox_ids, [junk.clone()].into_iter().collect());
    assert!(e.keywords.contains("$junk"));
    assert!(!e.keywords.contains("$notjunk"));

    // not spam: back to the inbox
    let (account, _) = state.email_sync_manager.load_account(&id).await.unwrap();
    state
        .email_sync_manager
        .jmap_sync(&account, USER, None)
        .await
        .unwrap();
    let uid = cached_uid(&state, &id, "Junk Mail").await;
    report(&state, &id, "Junk Mail", uid, false).await;
    let e = fake.email(&email).unwrap();
    assert_eq!(e.mailbox_ids, [inbox].into_iter().collect());
    assert!(e.keywords.contains("$notjunk"));
    assert!(!e.keywords.contains("$junk"));
}

#[tokio::test]
async fn reporting_spam_without_a_junk_mailbox_fails_and_changes_nothing() {
    let fake = FakeJmap::start().await;
    fake.destroy_mailbox(&fake.mailbox_id("junk"));
    let inbox = fake.mailbox_id("inbox");
    let email = fake.deliver(&[&inbox], &mail("Hello", "a@example.org"), &[]);
    let (state, id) = synced(&fake).await;
    let uid = cached_uid(&state, &id, "INBOX").await;
    let body = report(&state, &id, "INBOX", uid, true).await;
    assert!(body.contains(r#""uid":"#), "{body}");
    let e = fake.email(&email).unwrap();
    assert_eq!(e.mailbox_ids, [inbox].into_iter().collect());
    assert!(e.keywords.is_empty());
}

/// A mail that arrives while another connection writes waits for it, also on a connection that has not written
/// mail yet: its transaction takes the write lock first (`BEGIN IMMEDIATE`). Begun deferred, preparing its INSERT
/// opened the search index, a read that made the INSERT fail at once with SQLITE_BUSY ("database is locked"), and
/// the sync skipped the mail.
#[tokio::test]
async fn a_mail_waits_for_another_writer() {
    let fake = FakeJmap::start().await;
    let (state, id) = synced(&fake).await;
    let other = state.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let store = tokio::spawn({
        let (state, id) = (state.clone(), id.clone());
        async move {
            let raw = mail("Hello", "a@example.org");
            let h = crate::imap_client::header_from_bytes(1, raw.as_ref(), &[], Some(1), None);
            state
                .email_sync_manager
                .store_header(&id, USER, "INBOX", &h, false)
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    other.commit().await.unwrap();
    store.await.unwrap().unwrap();
    assert_eq!(cached_uid(&state, &id, "INBOX").await, 1);
}
