//! What the pages tell the user in the bar at their top: for now the errors of what runs in the background
//! (syncs, deleting files whose links have ended), which nobody would see otherwise.
//!
//! Per kind and thing it is about (an account, a storage) there is one notice, the latest error. Every attempt
//! reports: a failed one with [`Notices::failed`], one that did everything with [`Notices::worked`], which removes
//! the notice. A partial attempt (one folder, one calendar) that works says nothing about the rest and reports
//! nothing. A notice the user closed stays closed on all devices until its reason changes, or until it has worked
//! and fails again.
//!
//! A new kind needs a `Kind` with its table, and its words in the frontend (`src/lib/notices.ts`).

use anyhow::Error;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum_extra::extract::Query;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::{ApiError, StatusOk};
use crate::oidc::{AppState, CurrentUser};
use crate::sse::{SseBroadcaster, SseMessage};

/// An error's own words are cut after this many characters, a name after `MAX_ITEM`.
const MAX_DETAIL: usize = 500;
const MAX_ITEM: usize = 200;

/// What a notice is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// a mail account's sync (`subject`: its `account_id`)
    Mail,
    /// the sync of a CalDAV account's calendars and task lists (its `account_id`)
    Calendars,
    /// the sync of a CalDAV account's address books (its `account_id`)
    Contacts,
    /// deleting files whose links have ended from a storage (its `storage_id`)
    SharedFiles,
    /// a mail that was not sent (its id in `outgoing_mails`; `name` its subject, `item` the drafts folder it was put
    /// into, `null` when it is still here: trying again sends it, closing the notice deletes it)
    OutgoingMail,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Kind::Mail,
        Kind::Calendars,
        Kind::Contacts,
        Kind::SharedFiles,
        Kind::OutgoingMail,
    ];

    fn key(self) -> &'static str {
        match self {
            Kind::Mail => "mail",
            Kind::Calendars => "calendars",
            Kind::Contacts => "contacts",
            Kind::SharedFiles => "shared_files",
            Kind::OutgoingMail => "outgoing_mail",
        }
    }

    /// The table its subjects are in and their id there: a notice is kept and shown only while its subject exists.
    fn subjects(self) -> (&'static str, &'static str) {
        match self {
            Kind::Mail => ("imap_accounts", "account_id"),
            Kind::Calendars | Kind::Contacts => ("caldav_accounts", "account_id"),
            Kind::SharedFiles => ("storages", "storage_id"),
            Kind::OutgoingMail => ("outgoing_mails", "id"),
        }
    }
}

/// Why it failed, as far as the user can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// the server refused the username, the password or the token
    SignIn,
    /// the sign-in at the mail server has expired: sign in there again (the account dialog)
    SignInExpired,
    /// the user's own sign-in, which the account uses, has expired: sign in to Caley again
    SignedOut,
    /// the server did not answer
    Unreachable,
    /// a server on an address this Caley does not connect to (`ALLOW_PRIVATE_SERVERS`)
    NotAllowed,
    /// anything else: `detail` says it
    Failed,
}

impl Reason {
    fn key(self) -> &'static str {
        match self {
            Reason::SignIn => "sign_in",
            Reason::SignInExpired => "sign_in_expired",
            Reason::SignedOut => "signed_out",
            Reason::Unreachable => "unreachable",
            Reason::NotAllowed => "not_allowed",
            Reason::Failed => "failed",
        }
    }

    pub(crate) fn of(e: &Error) -> Reason {
        e.chain().find_map(Self::of_cause).unwrap_or(Reason::Failed)
    }

    fn of_cause(e: &(dyn std::error::Error + 'static)) -> Option<Reason> {
        use crate::public_net::{CheckError, NotAllowed};
        if let Some(crate::jmap::JmapError::Unauthorized) = e.downcast_ref() {
            return Some(Reason::SignIn);
        }
        if e.is::<crate::imap_client::SignInRefused>() {
            return Some(Reason::SignIn);
        }
        if let Some(answered) = e.downcast_ref::<crate::caldav::Answered>() {
            return (answered.status == StatusCode::UNAUTHORIZED).then_some(Reason::SignIn);
        }
        if let Some(crate::storage::DavError::Status(status)) = e.downcast_ref() {
            return (*status == StatusCode::UNAUTHORIZED).then_some(Reason::SignIn);
        }
        if e.is::<crate::jmap::oauth::SignInAgain>() {
            return Some(Reason::SignInExpired);
        }
        if e.is::<crate::oidc_tokens::TokenError>() {
            return Some(Reason::SignedOut);
        }
        if e.is::<NotAllowed>() {
            return Some(Reason::NotAllowed);
        }
        match e.downcast_ref::<CheckError>() {
            Some(CheckError::Resolve(..)) => return Some(Reason::Unreachable),
            Some(CheckError::NotAllowed(_)) => return Some(Reason::NotAllowed),
            None => {}
        }
        if let Some(e) = e.downcast_ref::<lettre::transport::smtp::Error>()
            && let Some(code) = e.status()
        {
            // (530, 534, 535: RFC 4954)
            let sign_in = matches!(code.to_string().as_str(), "530" | "534" | "535");
            return sign_in.then_some(Reason::SignIn);
        }
        if let Some(e) = e.downcast_ref::<reqwest::Error>() {
            return (e.is_connect() || e.is_timeout()).then_some(Reason::Unreachable);
        }
        if let Some(async_imap::error::Error::ConnectionLost) = e.downcast_ref() {
            return Some(Reason::Unreachable);
        }
        use std::io::ErrorKind::*;
        let io = match e.downcast_ref::<async_imap::error::Error>() {
            Some(async_imap::error::Error::Io(io)) => io,
            _ => e.downcast_ref::<std::io::Error>()?,
        };
        matches!(
            io.kind(),
            ConnectionRefused
                | ConnectionReset
                | ConnectionAborted
                | NotConnected
                | BrokenPipe
                | TimedOut
                | UnexpectedEof
                | HostUnreachable
                | NetworkUnreachable
        )
        .then_some(Reason::Unreachable)
    }
}

/// The part of an account that failed, put on its error with `context` (a mail folder, a calendar).
#[derive(Debug)]
pub(crate) struct In(pub String);

impl std::fmt::Display for In {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An error's words with its causes', each said once, without the part's name.
fn detail(e: &Error) -> String {
    let named = e.downcast_ref::<In>().is_some();
    let mut text = String::new();
    for cause in e.chain().skip(usize::from(named)) {
        let cause = cause.to_string();
        if text.contains(&cause) {
            continue;
        }
        if !text.is_empty() {
            text.push_str(": ");
        }
        text.push_str(&cause);
    }
    cut(&text, MAX_DETAIL)
}

fn cut(s: &str, max: usize) -> String {
    let s = crate::display_text::clean(s);
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.into_owned(),
    }
}

/// Where background work reports how it went.
pub(crate) struct Notices<'a> {
    pub db: &'a SqlitePool,
    pub broadcaster: &'a SseBroadcaster,
}

impl Notices<'_> {
    /// An attempt over the whole subject: [`failed`](Self::failed) or [`worked`](Self::worked).
    pub async fn whole(&self, kind: Kind, subject: &str, result: &Result<(), Error>) {
        match result {
            Ok(()) => self.worked(kind, subject).await,
            Err(e) => self.failed(kind, subject, e).await,
        }
    }

    /// The latest attempt failed, all of it or a part ([`In`]).
    pub async fn failed(&self, kind: Kind, subject: &str, e: &Error) {
        let (table, id) = kind.subjects();
        // nothing for a subject deleted while it was tried
        let user = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
            "INSERT INTO notices (user_id, kind, subject, reason, item, detail, since, last_at)
             SELECT user_id, ?1, {id}, ?2, ?3, ?4, ?5, ?5 FROM {table} WHERE {id} = ?6
             ON CONFLICT (user_id, kind, subject) DO UPDATE SET
                dismissed = notices.dismissed AND notices.reason = excluded.reason,
                reason = excluded.reason, item = excluded.item, detail = excluded.detail,
                last_at = excluded.last_at
             RETURNING user_id"
        )))
        .bind(kind.key())
        .bind(Reason::of(e).key())
        .bind(e.downcast_ref::<In>().map(|i| cut(&i.0, MAX_ITEM)))
        .bind(detail(e))
        .bind(chrono::Utc::now().timestamp_millis())
        .bind(subject)
        .fetch_optional(self.db)
        .await;
        self.changed(user);
    }

    /// The latest attempt did everything there was to do: whatever failed before is over.
    pub async fn worked(&self, kind: Kind, subject: &str) {
        let user = sqlx::query_scalar::<_, String>(
            "DELETE FROM notices WHERE kind = ? AND subject = ? RETURNING user_id",
        )
        .bind(kind.key())
        .bind(subject)
        .fetch_optional(self.db)
        .await;
        self.changed(user);
    }

    fn changed(&self, user: sqlx::Result<Option<String>>) {
        match user {
            Ok(Some(user)) => self.broadcaster.send(&user, SseMessage::NoticesChanged),
            Ok(None) => {}
            Err(e) => eprintln!("[notices] {e}"),
        }
    }
}

// ── API ──────────────────────────────────────────────────────────────────────

/// A notice shown at the top of the pages.
#[derive(Serialize, ToSchema)]
pub struct Notice {
    pub kind: Kind,
    /// the id of what it is about: an account's or a storage's
    pub subject: String,
    /// its name
    pub name: String,
    pub reason: Reason,
    /// the part that failed (a mail folder, a calendar, an address book, a file), `null` for all of it
    #[schema(required)]
    pub item: Option<String>,
    /// the error's own words, in English or the server's language
    pub detail: String,
    /// the first failure since it last worked, epoch milliseconds
    pub since: i64,
    /// the latest attempt, epoch milliseconds
    pub last_at: i64,
}

/// The notices to show, the oldest first: background work whose latest attempt failed, without the ones the user
/// closed.
#[utoipa::path(
    get,
    path = "/notices",
    responses((status = 200, body = Vec<Notice>), (status = 500, body = ApiError))
)]
pub async fn list(State(state): State<AppState>, user: CurrentUser) -> Response {
    let mut notices = Vec::new();
    for kind in Kind::ALL {
        let (table, id) = kind.subjects();
        // (a CalDAV account may have no name)
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT n.subject, COALESCE(s.display_name, '') AS name, n.reason, n.item, n.detail, n.since, n.last_at
             FROM notices n JOIN {table} s ON s.{id} = n.subject AND s.user_id = n.user_id
             WHERE n.user_id = ? AND n.kind = ? AND NOT n.dismissed"
        )))
        .bind(&user.user_id)
        .bind(kind.key())
        .fetch_all(&state.db)
        .await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => return database_error(e),
        };
        notices.extend(rows.iter().map(|r| {
            Notice {
                kind,
                subject: r.get("subject"),
                name: r.get("name"),
                reason: serde_json::from_value(r.get::<String, _>("reason").into())
                    .unwrap_or(Reason::Failed),
                item: r.get("item"),
                detail: r.get("detail"),
                since: r.get("since"),
                last_at: r.get("last_at"),
            }
        }));
    }
    notices.sort_by_key(|n| n.since);
    Json(notices).into_response()
}

/// Names a notice.
#[derive(Deserialize, IntoParams)]
pub struct NoticeQuery {
    pub kind: Kind,
    pub subject: String,
}

/// Closes a notice on all the user's devices, until its reason changes or it has worked and fails again.
#[utoipa::path(
    delete,
    path = "/notice",
    params(NoticeQuery),
    responses(
        (status = 200, body = StatusOk),
        (status = 404, body = ApiError, description = "no such notice"),
        (status = 500, body = ApiError)
    )
)]
pub async fn dismiss(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<NoticeQuery>,
) -> Response {
    if q.kind == Kind::OutgoingMail {
        return match crate::email::outgoing::discard(&state, &user.user_id, &q.subject).await {
            Ok(true) => Json(StatusOk::OK).into_response(),
            Ok(false) => not_found(),
            Err(e) => database_error(e),
        };
    }
    let done = sqlx::query(
        "UPDATE notices SET dismissed = 1 WHERE user_id = ? AND kind = ? AND subject = ?",
    )
    .bind(&user.user_id)
    .bind(q.kind.key())
    .bind(&q.subject)
    .execute(&state.db)
    .await;
    match done {
        Ok(done) if done.rows_affected() > 0 => {
            state
                .sse_broadcaster
                .send(&user.user_id, SseMessage::NoticesChanged);
            Json(StatusOk::OK).into_response()
        }
        Ok(_) => not_found(),
        Err(e) => database_error(e),
    }
}

/// Tries what failed again, in the background: `notices_changed` on the event stream says when it is done, the notice
/// gone or with a new `last_at`.
#[utoipa::path(
    post,
    path = "/notice/retry",
    params(NoticeQuery),
    responses(
        (status = 200, body = StatusOk),
        (status = 404, body = ApiError, description = "no such notice"),
        (status = 500, body = ApiError)
    )
)]
pub async fn retry(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<NoticeQuery>,
) -> Response {
    let known = sqlx::query("SELECT 1 FROM notices WHERE user_id = ? AND kind = ? AND subject = ?")
        .bind(&user.user_id)
        .bind(q.kind.key())
        .bind(&q.subject)
        .fetch_optional(&state.db)
        .await;
    match known {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(),
        Err(e) => return database_error(e),
    }
    match q.kind {
        Kind::Mail => {
            let sync = &state.email_sync_manager;
            sync.ensure_task_for(&q.subject);
            sync.trigger(&q.subject, crate::email_sync::EmailSyncTrigger::Full);
        }
        // (a task just started syncs anyway)
        Kind::Calendars | Kind::Contacts => {
            if !state.sync_manager.ensure_task_for(&user.user_id) {
                state
                    .sync_manager
                    .trigger(&user.user_id, crate::sync::SyncTrigger::Full);
            }
        }
        Kind::SharedFiles => crate::storage::clean_storage(&state, q.subject),
        Kind::OutgoingMail => crate::email::outgoing::retry(&state, q.subject),
    }
    Json(StatusOk::OK).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(ApiError::new("not_found"))).into_response()
}

fn database_error(e: sqlx::Error) -> Response {
    eprintln!("[notices] {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError::new("database error")),
    )
        .into_response()
}

/// This module's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(dismiss))
        .routes(routes!(retry))
}

#[cfg(test)]
#[path = "notices_tests.rs"]
mod tests;
