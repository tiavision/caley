//! Mails that can still be taken back: `POST /email/send-raw` with `hold` keeps the checked mail for some seconds and
//! then sends it, whether a page is open or not and also after a restart; `DELETE /email/outgoing` in that time takes it
//! back. `outgoing_sent` or `outgoing_failed` says what became of it.
//!
//! One that could not be sent is put into the account's drafts folder, and a notice says so (`notices.rs`). When there is
//! no getting it there either, it stays here until the user tries again or closes the notice. What was being sent when
//! the server stopped is treated so too, never sent again by itself: it may have gone out.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::send::{self, Outgoing};
use crate::api::ApiError;
use crate::notices::{In, Kind, Notices};
use crate::oidc::{AppState, CurrentUser};
use crate::sse::SseMessage;

/// The longest a mail is held.
pub(super) const MAX_HOLD_SECS: u32 = 60;
/// The most mails held for one user; another is sent at once.
const MOST: i64 = 20;

/// Read-locked while a mail is being sent, so that the server does not stop in the middle of one (`finish`).
static SENDING: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// A mail that is held.
#[derive(Serialize, ToSchema)]
pub struct Held {
    /// for DELETE /email/outgoing, and in `outgoing_sent` and `outgoing_failed`
    pub id: String,
    /// when it is sent, epoch milliseconds
    pub send_at: i64,
    /// its Message-ID (bare); `null` without a usable one
    #[schema(required)]
    pub message_id: Option<String>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn notices(state: &AppState) -> Notices<'_> {
    Notices {
        db: &state.db,
        broadcaster: &state.sse_broadcaster,
    }
}

/// Keeps a checked mail for `secs` seconds and has it sent then; `None` when the user has too many held already.
pub(super) async fn hold(
    state: &AppState,
    user_id: &str,
    mail: &Outgoing<'_>,
    subject: &str,
    message_id: Option<String>,
    secs: u32,
) -> anyhow::Result<Option<Held>> {
    let id = uuid::Uuid::new_v4().to_string();
    let send_at = now() + i64::from(secs.min(MAX_HOLD_SECS)) * 1000;
    let subject: String = crate::display_text::clean(subject)
        .chars()
        .take(200)
        .collect();
    let done = sqlx::query(
        "INSERT INTO outgoing_mails
            (id, user_id, account_id, display_name, sender, recipients, bcc, raw, draft_message_id, send_at, state, forwards)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'held', ?12
         WHERE (SELECT COUNT(*) FROM outgoing_mails WHERE user_id = ?2 AND state = 'held') < ?11",
    )
    .bind(&id)
    .bind(user_id)
    .bind(&mail.account.account_id)
    .bind(subject)
    .bind(mail.smtp_from)
    .bind(serde_json::to_string(mail.recipients)?)
    .bind(serde_json::to_string(mail.bcc)?)
    .bind(&mail.raw[..])
    .bind(mail.draft_message_id)
    .bind(send_at)
    .bind(MOST)
    .bind(mail.forwards)
    .execute(&state.db)
    .await?;
    if done.rows_affected() == 0 {
        return Ok(None);
    }
    send_later(state, id.clone(), send_at);
    Ok(Some(Held {
        id,
        send_at,
        message_id,
    }))
}

fn send_later(state: &AppState, id: String, send_at: i64) {
    let state = state.clone();
    tokio::spawn(async move {
        let wait = u64::try_from(send_at - now()).unwrap_or(0);
        tokio::time::sleep(Duration::from_millis(wait)).await;
        dispatch(&state, &id, "held").await;
    });
}

/// Sends the mail if it is still in the state `from`: whoever changes that first (this, or the user taking it back) has it.
async fn dispatch(state: &AppState, id: &str, from: &str) {
    let _sending = SENDING.read().await;
    let row = sqlx::query(
        "UPDATE outgoing_mails SET state = 'sending' WHERE id = ? AND state = ? AND length(raw) > 0
         RETURNING user_id, account_id, sender, recipients, bcc, raw, draft_message_id, forwards",
    )
    .bind(id)
    .bind(from)
    .fetch_optional(&state.db)
    .await;
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return,
        Err(e) => return eprintln!("[outgoing] {e}"),
    };
    let user_id: String = row.get("user_id");
    let sent = async {
        let account_id: String = row.get("account_id");
        let account =
            crate::email_db::get_account(&state.db, &account_id, &user_id, &state.encryption_key)
                .await?
                .ok_or_else(|| anyhow::anyhow!("account not found"))?;
        let recipients: Vec<String> = serde_json::from_str(row.get("recipients"))?;
        let bcc: Vec<String> = serde_json::from_str(row.get("bcc"))?;
        let mail = Outgoing {
            account: &account,
            smtp_from: row.get("sender"),
            recipients: &recipients,
            bcc: &bcc,
            raw: Bytes::from(row.get::<Vec<u8>, _>("raw")),
            draft_message_id: row.get("draft_message_id"),
            forwards: row.get("forwards"),
        };
        send::send_now(state, &user_id, mail)
            .await
            .map_err(|e| e.error)
    }
    .await;
    match sent {
        Ok(()) => {
            forget(state, id).await;
            state
                .sse_broadcaster
                .send(&user_id, SseMessage::OutgoingSent { id: id.to_owned() });
        }
        Err(e) => {
            eprintln!("[outgoing] not sent: {e:#}");
            failed(state, id, e).await;
        }
    }
}

/// The mail and its notice go.
async fn forget(state: &AppState, id: &str) {
    if let Err(e) = sqlx::query("DELETE FROM outgoing_mails WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await
    {
        eprintln!("[outgoing] {e}");
    }
    notices(state).worked(Kind::OutgoingMail, id).await;
}

/// A mail that was not sent: said to the page it was written on, which takes it back; else it is kept as a draft, and a
/// notice says so.
async fn failed(state: &AppState, id: &str, error: anyhow::Error) {
    let row = sqlx::query(
        "UPDATE outgoing_mails SET state = 'failed' WHERE id = ? RETURNING user_id, account_id, bcc, raw, forwards",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await;
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return,
        Err(e) => return eprintln!("[outgoing] {e}"),
    };
    let user_id: String = row.get("user_id");
    state.sse_broadcaster.send(
        &user_id,
        SseMessage::OutgoingFailed {
            id: id.to_owned(),
            error: format!("{error:#}"),
        },
    );
    let drafted = async {
        let account = crate::email_db::get_account(
            &state.db,
            row.get("account_id"),
            &user_id,
            &state.encryption_key,
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("account not found"))?;
        let bcc: Vec<String> = serde_json::from_str(row.get("bcc"))?;
        let forwards: Option<String> = row.get("forwards");
        send::keep_unsent(
            state,
            &user_id,
            &account,
            &bcc,
            forwards.as_deref(),
            row.get("raw"),
        )
        .await
    }
    .await
    .unwrap_or_else(|e| {
        eprintln!("[outgoing] an unsent mail not kept as a draft: {e:#}");
        None
    });
    let error = match drafted {
        Some(mailbox) => {
            let _ = sqlx::query("UPDATE outgoing_mails SET raw = x'' WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await;
            error.context(In(mailbox))
        }
        None => error,
    };
    // (none when the page took the mail back meanwhile: a notice needs its subject)
    notices(state).failed(Kind::OutgoingMail, id, &error).await;
}

/// Tries a mail again that is still here (the notice's "Try again").
pub(crate) fn retry(state: &AppState, id: String) {
    let state = state.clone();
    tokio::spawn(async move { dispatch(&state, &id, "failed").await });
}

/// The user closed the notice of an unsent mail: nothing of it stays here.
pub(crate) async fn discard(state: &AppState, user_id: &str, id: &str) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "DELETE FROM outgoing_mails WHERE id = ? AND user_id = ? AND state IN ('held', 'failed')",
    )
    .bind(id)
    .bind(user_id)
    .execute(&state.db)
    .await?
    .rows_affected()
        > 0;
    if done {
        notices(state).worked(Kind::OutgoingMail, id).await;
    }
    Ok(done)
}

/// At the server's start: what was held goes out when its time comes (or now), what was being sent is a failure.
pub fn resume(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        let rows = sqlx::query(
            "SELECT id, send_at, state FROM outgoing_mails WHERE state IN ('held', 'sending')",
        )
        .fetch_all(&state.db)
        .await;
        for row in rows
            .inspect_err(|e| eprintln!("[outgoing] {e}"))
            .unwrap_or_default()
        {
            let id: String = row.get("id");
            if row.get::<&str, _>("state") == "held" {
                send_later(&state, id, row.get("send_at"));
            } else {
                let why = "Caley was stopped while it was being sent: it may have gone out";
                failed(&state, &id, anyhow::anyhow!(why)).await;
            }
        }
    });
}

/// Waits for the mails being sent, and starts no other: the server stops.
pub async fn finish() {
    if let Ok(all) = tokio::time::timeout(Duration::from_secs(5), SENDING.write()).await {
        std::mem::forget(all);
    }
}

/// Names a mail that was held.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OutgoingQuery {
    pub id: String,
}

/// Takes back a mail that is held, or one that could not be sent: it is deleted here and not sent.
#[utoipa::path(
    delete,
    path = "/email/outgoing",
    params(OutgoingQuery),
    responses(
        (status = 204, description = "taken back"),
        (status = 404, body = ApiError, description = "`too_late`: it is on its way or sent, or there is no such mail"),
        (status = 500, body = ApiError)
    )
)]
pub async fn take_back(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<OutgoingQuery>,
) -> Response {
    match discard(&state, &user.user_id, &q.id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(ApiError::new("too_late"))).into_response(),
        Err(e) => {
            eprintln!("[outgoing] {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiError::new("database error")),
            )
                .into_response()
        }
    }
}

/// This file's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(take_back))
}

#[cfg(test)]
#[path = "outgoing_tests.rs"]
mod tests;
