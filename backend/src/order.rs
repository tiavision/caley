//! The user's ordered lists (mail accounts, virtual folders, identities, CalDAV accounts): each list's
//! `PUT <list>/order` writes `sort_order` from the body `{"order": [ids]}` (what sinter-alloy's `<alloy-sortable>`
//! sends) and answers the list as its GET does.
//!
//! - `sort_order` is each id's index in `order`, written in one transaction.
//! - Every id must name one of the caller's rows of that list: one that does not (another user's, unknown) is a 404,
//!   and nothing changes.
//! - An id given twice is a 400.
//! - The caller's rows the body leaves out keep their relative order after the listed ones (a tab that has not seen
//!   a row added elsewhere does not lose or refuse it).

use std::collections::HashSet;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::api::ApiError;

/// A list's new order.
#[derive(Deserialize, ToSchema)]
pub struct OrderBody {
    /// the ids in their new order, each once and each one of the caller's rows of the list; rows left out keep their
    /// relative order after the listed ones
    pub order: Vec<String>,
}

/// A list `PUT …/order` reorders: the user's rows of one table.
#[derive(Clone, Copy, Debug)]
pub enum OrderedList {
    MailAccounts,
    VirtualFolders,
    Identities,
    CalDavAccounts,
}

impl OrderedList {
    /// The user's ids in the list's current order (the order its GET lists them in).
    fn select(self) -> &'static str {
        match self {
            OrderedList::MailAccounts => {
                "SELECT account_id FROM imap_accounts WHERE user_id = ? ORDER BY sort_order, display_name"
            }
            OrderedList::VirtualFolders => {
                "SELECT folder_id FROM virtual_folders WHERE user_id = ? ORDER BY sort_order, display_name"
            }
            OrderedList::Identities => {
                "SELECT identity_id FROM email_identities WHERE user_id = ? ORDER BY sort_order, name"
            }
            OrderedList::CalDavAccounts => {
                "SELECT account_id FROM caldav_accounts WHERE user_id = ? ORDER BY sort_order, account_id"
            }
        }
    }

    /// Sets one row's `sort_order` (binds: the index, the id, the user).
    fn update(self) -> &'static str {
        match self {
            OrderedList::MailAccounts => {
                "UPDATE imap_accounts SET sort_order = ? WHERE account_id = ? AND user_id = ?"
            }
            OrderedList::VirtualFolders => {
                "UPDATE virtual_folders SET sort_order = ? WHERE folder_id = ? AND user_id = ?"
            }
            OrderedList::Identities => {
                "UPDATE email_identities SET sort_order = ? WHERE identity_id = ? AND user_id = ?"
            }
            OrderedList::CalDavAccounts => {
                "UPDATE caldav_accounts SET sort_order = ? WHERE account_id = ? AND user_id = ?"
            }
        }
    }
}

/// Why a reorder was refused.
#[derive(Debug)]
pub enum OrderError {
    /// an id given twice (400)
    Duplicate(String),
    /// an id that is not one of the user's rows of the list (404)
    NotFound,
    Db(anyhow::Error),
}

impl From<sqlx::Error> for OrderError {
    fn from(e: sqlx::Error) -> Self {
        OrderError::Db(e.into())
    }
}

impl IntoResponse for OrderError {
    fn into_response(self) -> Response {
        match self {
            OrderError::Duplicate(id) => (
                StatusCode::BAD_REQUEST,
                Json(ApiError::new(format!("{id} is in the order twice"))),
            )
                .into_response(),
            OrderError::NotFound => {
                (StatusCode::NOT_FOUND, Json(ApiError::new("not found"))).into_response()
            }
            OrderError::Db(e) => {
                eprintln!("[order] {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
            }
        }
    }
}

/// Writes the user's rows of `list` in the order `order` gives (see the module's doc): all or nothing.
pub async fn reorder(
    pool: &SqlitePool,
    list: OrderedList,
    user_id: &str,
    order: &[String],
) -> Result<(), OrderError> {
    let mut listed = HashSet::new();
    for id in order {
        if !listed.insert(id.as_str()) {
            return Err(OrderError::Duplicate(id.clone()));
        }
    }
    // reads, then writes: begun deferred, another connection's commit in between would fail the first write at once
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Vec<String> = sqlx::query_scalar(list.select())
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await?;
    let owned: HashSet<&str> = current.iter().map(String::as_str).collect();
    if order.iter().any(|id| !owned.contains(id.as_str())) {
        return Err(OrderError::NotFound);
    }
    let left_out = current.iter().filter(|id| !listed.contains(id.as_str()));
    for (index, id) in order.iter().chain(left_out).enumerate() {
        sqlx::query(list.update())
            .bind(index as i64)
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
