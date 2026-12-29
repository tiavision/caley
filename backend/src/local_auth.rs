use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use serde_json::json;
use tower_sessions::Session;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::ApiError;

use crate::oidc::{AppState, CurrentUser};

/// The demo's sign-in (`POST /auth/login`, registered only with `DEMO_MODE`, main.rs): no credentials, the
/// session is the fixed demo user's, or in a public demo a visitor's own (demo/sandboxes.rs). Answers where the login page goes next.
pub async fn demo_login(State(state): State<AppState>, session: Session) -> Response {
    let demo_user_id = match &state.sandboxes {
        Some(sandboxes) => match sandboxes.enter(&state, &session).await {
            Ok(user) => user,
            Err(response) => return response,
        },
        None => {
            let user = crate::demo::DEMO_USER_ID;
            if let Err(e) = crate::db::ensure_user(&state.db, user, Some("Demo User")).await {
                eprintln!("Demo login: ensure_user failed: {e}");
            }
            user.to_owned()
        }
    };
    // Rotate the session ID on the privilege transition to prevent session fixation.
    if let Err(e) = session.cycle_id().await {
        eprintln!("Session error: {e}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "Session error"})),
        )
            .into_response();
    }
    let _ = session.insert("user_id", &demo_user_id).await;
    crate::oidc::new_logout_token(&session).await;
    let _ = session.insert("display_name", "Demo User").await;
    state.sync_manager.ensure_task_for(&demo_user_id);
    // where the login page goes next (landing.rs)
    let redirect = crate::landing::take(&session, "").await;
    Json(json!({"status": "ok", "redirect": redirect})).into_response()
}

/// The account was deleted and the session ended.
#[derive(serde::Serialize, ToSchema)]
pub struct AccountDeleted {
    /// where to go next: always `/`, the login page
    pub redirect: &'static str,
}

/// Deletes the user with all their data (accounts, caches, mail files, wiki) and ends the session.
#[utoipa::path(
    delete,
    path = "/account",
    responses(
        (status = 200, body = AccountDeleted),
        (status = 409, body = ApiError, description = "`owns_spaces`: others are in a wiki space that only this user owns; nothing was deleted"),
        (status = 500, body = ApiError),
    )
)]
pub async fn delete_account(
    State(state): State<AppState>,
    user: CurrentUser,
    session: Session,
) -> Response {
    // a public demo's visitor: the demo's shared wiki has others in it, who are nobody
    if state.sandboxes.is_some() {
        if let Err(e) = crate::demo::sandboxes::delete(&state, &user.user_id).await {
            eprintln!("[demo] a visitor's copy was not deleted: {e:#}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiError::new("Failed to delete account")),
            )
                .into_response();
        }
        session.flush().await.ok();
        return Json(AccountDeleted { redirect: "/" }).into_response();
    }
    let failed = || {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError::new("Failed to delete account")),
        )
            .into_response()
    };
    // the mail accounts whose files go, listed before their rows do
    let accounts =
        match crate::email_db::list_accounts(&state.db, &user.user_id, &state.encryption_key).await
        {
            Ok(accounts) => accounts,
            Err(e) => {
                eprintln!(
                    "Error listing the mail accounts of user {}: {e}",
                    user.user_id
                );
                return failed();
            }
        };
    // first, since it can be refused
    match crate::wiki::delete_user(&state.wiki, &user.user_id).await {
        Ok(()) => {}
        Err(crate::wiki::NotDeleted::OwnsSpaces) => {
            return (StatusCode::CONFLICT, Json(ApiError::new("owns_spaces"))).into_response();
        }
        Err(crate::wiki::NotDeleted::Failed(e)) => {
            eprintln!("Error deleting the wiki of user {}: {e}", user.user_id);
            return failed();
        }
    }
    // the others in those wikis are to have a new key
    if let Err(e) = crate::wiki::sealed::members::left(&state.db, &user.user_id, None).await {
        eprintln!(
            "Error marking the encrypted wikis user {} was in: {e}",
            user.user_id
        );
    }
    state.email_sync_manager.stop_all_for(&user.user_id).await;

    if let Err(e) = crate::db::delete_user(&state.db, &user.user_id).await {
        eprintln!("Error deleting user {}: {e}", user.user_id);
        return failed();
    }

    remove_mail_files(&state, &accounts).await;

    session.flush().await.ok();

    Json(AccountDeleted { redirect: "/" }).into_response()
}

/// The cached mail files of `accounts`, whose rows are gone.
pub(crate) async fn remove_mail_files(
    state: &AppState,
    accounts: &[crate::email_db::ImapAccountRow],
) {
    // The cached mail files, after the rows: a sync still writing a batch removes what it wrote once it finds
    // the account gone (`EmailSyncManager::store_bodies`). No path is built from the user ID, which the identity
    // provider chooses.
    for account in accounts {
        let _ = tokio::fs::remove_dir_all(crate::email_sync::account_dir(
            &state.data_dir,
            account.id(),
        ))
        .await;
    }
}

/// This module's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(delete_account))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::cross_user_tests::{Payload, call, case, router};
    use crate::email_db::{self, AccountProtocol, MailAccountId};
    use crate::oidc::AppState;

    /// A mail account of the user's with one cached message file; the file's path.
    async fn mail_with_file(state: &AppState, user: &str, account_id: &str) -> PathBuf {
        crate::db::ensure_user(&state.db, user, None).await.unwrap();
        let imap = AccountProtocol {
            protocol: "imap",
            jmap_url: None,
            auth: "password",
            oauth_client_id: None,
            oauth_client_secret: None,
        };
        email_db::upsert_account(
            &state.db,
            user,
            account_id,
            "mail",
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
        let path = crate::email_sync::eml_path(
            &state.data_dir,
            MailAccountId::internal(account_id),
            "INBOX",
            1,
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"mail").unwrap();
        path
    }

    async fn delete(state: &AppState, user: &str) {
        let (status, body) = call(
            &router(state),
            user,
            &case("DELETE", "/api/account", Payload::None),
        )
        .await;
        assert!(status.is_success(), "{status} {body}");
    }

    fn account_dir(state: &AppState, account_id: &str) -> PathBuf {
        crate::email_sync::account_dir(&state.data_dir, MailAccountId::internal(account_id))
    }

    /// Deleting the account deletes its cached mail on disk, and nobody else's.
    #[tokio::test]
    async fn deleting_the_account_removes_its_mail_files_only() {
        let state = crate::jmap::api_tests::app_state().await;
        let mine = mail_with_file(&state, "leaving", "leaving-mail").await;
        let theirs = mail_with_file(&state, "staying", "staying-mail").await;
        sqlx::query(
            "INSERT INTO email_imported_events
             (email_account_id, email_mailbox, email_uid, cal_account_id, calendar_href, event_uid)
             VALUES ('leaving-mail', 'INBOX', 1, 'x', '/cal/', 'e1'),
                    ('staying-mail', 'INBOX', 1, 'x', '/cal/', 'e1')",
        )
        .execute(&state.db)
        .await
        .unwrap();

        delete(&state, "leaving").await;

        assert!(!mine.exists());
        assert!(!account_dir(&state, "leaving-mail").exists());
        assert!(theirs.exists());
        let left: Vec<String> =
            sqlx::query_scalar("SELECT email_account_id FROM email_imported_events")
                .fetch_all(&state.db)
                .await
                .unwrap();
        assert_eq!(left, ["staying-mail"]);
    }

    /// A user ID is the identity provider's (an absolute path, `..`): nothing outside the user's own mail
    /// directories is removed, whatever it is.
    #[tokio::test]
    async fn a_user_id_never_names_what_is_deleted() {
        let state = crate::jmap::api_tests::app_state().await;
        let outside = std::env::temp_dir().join(format!("caley-outside-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), b"x").unwrap();
        // the old layout's directory, which a `..` was resolved against
        std::fs::create_dir_all(state.data_dir.join("attachments")).unwrap();
        let sibling = state.data_dir.join("victim");
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sibling.join("keep"), b"x").unwrap();
        // (not `/` or `../..`: run against a build with the bug, those would remove far more than the test's own)
        let ids = [outside.to_str().unwrap().to_owned(), "../victim".to_owned()];
        let others = mail_with_file(&state, "other", "other-mail").await;
        for id in &ids {
            crate::db::ensure_user(&state.db, id, None).await.unwrap();
            delete(&state, id).await;
        }
        for kept in [&outside.join("keep"), &sibling.join("keep"), &others] {
            assert!(Path::new(kept).exists(), "{} was removed", kept.display());
        }
        assert!(state.data_dir.join("t.db").exists());
        let _ = std::fs::remove_dir_all(&outside);
    }

    /// A sync still writing a batch when the account goes removes what it wrote.
    #[tokio::test]
    async fn a_sync_after_the_deletion_leaves_no_files() {
        let state = crate::jmap::api_tests::app_state().await;
        mail_with_file(&state, "leaving", "leaving-mail").await;
        delete(&state, "leaving").await;

        let raw = b"From: a@example.com\r\nSubject: late\r\n\r\nbody\r\n".to_vec();
        let (render, has_attach, attachments) = crate::imap_client::parse_body_bytes(&raw).unwrap();
        let stored = state
            .email_sync_manager
            .store_bodies(
                "leaving-mail",
                "INBOX",
                vec![(2, raw, render, has_attach, attachments)],
            )
            .await;
        assert!(stored.is_err());
        assert!(!account_dir(&state, "leaving-mail").exists());
    }
}
