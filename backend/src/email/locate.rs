//! Finding a mail by its Message-ID (`GET /email/locate`): what a link to a mail names (`/mail/?mid=<Message-ID>`,
//! the URL of a task made from a mail), turned into the message's place in the user's own cache.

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
use crate::oidc::{AppState, CurrentUser};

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
/// not in Junk or Trash, then the newest.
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
    let mut found = Vec::new();
    for account in &accounts {
        let rows = match email_db::find_by_message_id(&state.db, account.id(), &mid).await {
            Ok(rows) => rows,
            Err(e) => return db_error(e),
        };
        found.extend(rows.into_iter().map(|(mailbox, uid, sent_at)| Found {
            rank: (email_db::shows_unread_by_default(&mailbox), sent_at, uid),
            location: MessageLocation {
                account_id: account.account_id.clone(),
                mailbox,
                uid,
            },
        }));
    }
    match best(found) {
        Some(location) => Json(location).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new("no such message")),
        )
            .into_response(),
    }
}

/// This file's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(locate_message))
}

#[cfg(test)]
#[path = "locate_tests.rs"]
mod tests;
