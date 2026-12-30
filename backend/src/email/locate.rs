//! Finding a mail by its Message-ID (`GET /email/locate`): what a link to a mail names (`/mail/?mid=<Message-ID>`,
//! the URL of a task made from a mail), turned into the message's place in the user's own cache.
//!
//! A message just moved (archived, …) is in no mailbox of the cache until the sync has read its new one, so a link to
//! it waits for that instead of saying that the message is gone.

use std::time::Duration;

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use axum_extra::extract::Query;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::ApiError;
use crate::email_db;
use crate::email_sync::eml_path;
use crate::oidc::{AppState, CurrentUser};

/// How long a link to a message that was just moved waits for it, and how often it looks.
const WAIT: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_millis(250);

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct LocateQuery {
    /// the Message-ID, with or without `<>`
    mid: String,
}

/// Where a message is: open it with `/mail/?account_id=&mailbox=&uid=`.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub struct MessageLocation {
    pub account_id: String,
    pub mailbox: String,
    pub uid: i64,
}

/// A copy found: (not in Junk or Trash, sent_at) ranks it, the higher the better.
struct Found {
    location: MessageLocation,
    rank: (bool, Option<i64>, i64),
}

/// The best of the copies: not in Junk or Trash (by the mailbox's name, as unread counts tell them:
/// `email_db::shows_unread_by_default`), then the newest (`sent_at`, then the highest uid).
fn best(found: Vec<Found>) -> Option<MessageLocation> {
    found
        .into_iter()
        .max_by(|a, b| a.rank.cmp(&b.rank))
        .map(|f| f.location)
}

/// The caller's cached message with this Message-ID, in any of the caller's mail accounts; of several copies the one
/// not in Junk or Trash, then the newest. One that was just moved is waited for, up to 10 seconds.
#[utoipa::path(
    get,
    path = "/email/locate",
    params(LocateQuery),
    responses(
        (status = 200, body = MessageLocation),
        (status = 400, body = ApiError, description = "an empty `mid`"),
        (status = 404, body = ApiError, description = "no message of the caller's has this Message-ID"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn locate_message(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(LocateQuery { mid }): Query<LocateQuery>,
) -> Response {
    let mid = crate::tasks::bare_message_id(&mid);
    if mid.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(ApiError::new("empty `mid`"))).into_response();
    }
    let db_error = |e: anyhow::Error| {
        eprintln!("[email] locate error: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
    };
    let accounts =
        match email_db::list_accounts(&state.db, &user.user_id, &state.encryption_key).await {
            Ok(accounts) => accounts,
            Err(e) => return db_error(e),
        };
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let found = match copies(&state, &accounts, &mid).await {
            Ok(found) => best(found),
            Err(e) => return db_error(e),
        };
        let arriving = tokio::time::Instant::now() < deadline
            && (state.undos.just_moved(&user.user_id, &mid)
                || accounts.iter().any(|a| {
                    let returning = &state.email_sync_manager.returning;
                    returning.just_moved(&a.account_id, &mid)
                }));
        match found {
            // (of one just moved the source comes a moment after its row: without it the message could not be read)
            Some(at) if !arriving || has_source(&state, &accounts, &at).await => {
                return Json(at).into_response();
            }
            None if !arriving => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(ApiError::new("no such message")),
                )
                    .into_response();
            }
            _ => tokio::time::sleep(LOOK).await,
        }
    }
}

/// The cached messages of these accounts with this bare Message-ID.
async fn copies(
    state: &AppState,
    accounts: &[email_db::ImapAccountRow],
    mid: &str,
) -> anyhow::Result<Vec<Found>> {
    let mut found = Vec::new();
    for account in accounts {
        let rows = email_db::find_by_message_id(&state.db, account.id(), mid).await?;
        found.extend(rows.into_iter().map(|(mailbox, uid, sent_at)| Found {
            rank: (email_db::shows_unread_by_default(&mailbox), sent_at, uid),
            location: MessageLocation {
                account_id: account.account_id.clone(),
                mailbox,
                uid,
            },
        }));
    }
    Ok(found)
}

/// Whether the message's source is cached.
async fn has_source(
    state: &AppState,
    accounts: &[email_db::ImapAccountRow],
    at: &MessageLocation,
) -> bool {
    let Some(account) = accounts.iter().find(|a| a.account_id == at.account_id) else {
        return false;
    };
    let path = eml_path(&state.data_dir, account.id(), &at.mailbox, at.uid as u32);
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

/// This file's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(locate_message))
}

#[cfg(test)]
#[path = "locate_tests.rs"]
mod tests;
