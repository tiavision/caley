//! A demo open to anyone (`DEMO_PUBLIC=true`): whoever enters it gets a copy of the demo's data of their own, so that
//! nobody sees what another visitor typed, and it is deleted after [`KEPT_HOURS`].
//!
//! Visitors are strangers. So nothing is fetched for them (remote images, agents' descriptions), sent (push), or made
//! public at the demo's address (wiki pages), and what they store is bounded ([`guard`]). Everything else is the
//! ordinary demo, which reaches no other server anyway.
//!
//! A visitor's user ID holds when they came, `visitor-<Unix seconds>-<random>@demo.example`: nothing else is kept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::body::HttpBody as _;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_sessions::Session;

use super::{DEMO_ALICE_ID, Demo};
use crate::api::ApiError;
use crate::oidc::AppState;

/// How long a visitor's copy is kept.
pub const KEPT_HOURS: i64 = 48;
/// Copies at once. When there are as many, the oldest makes room, unless it is younger than an hour.
const MAX_COPIES: usize = 200;
const YOUNG_SECONDS: i64 = 3600;
/// What a visitor may send in all, uploads and texts together.
const MAX_SENT_BYTES: u64 = 50 * 1024 * 1024;

pub struct Sandboxes {
    app_base_url: String,
    /// one copy is made at a time
    making: tokio::sync::Mutex<()>,
    /// what each visitor has sent, since the server started
    sent: Mutex<HashMap<String, u64>>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// When the visitor `user_id` came; none for any other user.
fn came_at(user_id: &str) -> Option<i64> {
    let (at, _) = user_id
        .strip_prefix("visitor-")?
        .strip_suffix("@demo.example")?
        .split_once('-')?;
    at.parse().ok()
}

/// The visitors there are, the oldest first.
async fn visitors(state: &AppState) -> sqlx::Result<Vec<(i64, String)>> {
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM user_settings WHERE user_id LIKE 'visitor-%@demo.example'",
    )
    .fetch_all(&state.db)
    .await?;
    let mut visitors: Vec<_> = users
        .into_iter()
        .filter_map(|user| Some((came_at(&user)?, user)))
        .collect();
    visitors.sort();
    Ok(visitors)
}

async fn exists(state: &AppState, user_id: &str) -> sqlx::Result<bool> {
    let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM user_settings WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?;
    Ok(found.is_some())
}

/// Deletes a visitor's copy: wikis, rows and mail files.
pub async fn delete(state: &AppState, user_id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(came_at(user_id).is_some(), "not a visitor");
    let accounts =
        crate::email_db::list_accounts(&state.db, user_id, &state.encryption_key).await?;
    crate::wiki::delete_visitor(&state.wiki, &state.db, user_id).await?;
    state.email_sync_manager.stop_all_for(user_id).await;
    crate::db::delete_user(&state.db, user_id).await?;
    crate::local_auth::remove_mail_files(state, &accounts).await;
    if let Some(sandboxes) = &state.sandboxes {
        sandboxes.sent.lock().unwrap().remove(user_id);
    }
    Ok(())
}

impl Sandboxes {
    pub fn new(app_base_url: &str) -> Self {
        Sandboxes {
            app_base_url: app_base_url.to_owned(),
            making: tokio::sync::Mutex::default(),
            sent: Mutex::default(),
        }
    }

    /// The visitor's user ID: the one of this session while its copy is there, else a new copy's.
    pub async fn enter(&self, state: &AppState, session: &Session) -> Result<String, Response> {
        let failed = |e: anyhow::Error| {
            eprintln!("[demo] no copy for a visitor: {e:#}");
            let error = ApiError::new("The demo could not be opened. Please try again.");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(error)).into_response()
        };
        if let Ok(Some(user)) = session.get::<String>("user_id").await
            && came_at(&user).is_some()
            && exists(state, &user).await.unwrap_or(false)
        {
            return Ok(user);
        }
        let _one = self.making.lock().await;
        let there = visitors(state).await.map_err(|e| failed(e.into()))?;
        if there.len() >= MAX_COPIES {
            let (at, oldest) = &there[0];
            if now() - at < YOUNG_SECONDS {
                let error =
                    ApiError::new("The demo is full at the moment. Please try again in an hour.");
                return Err((StatusCode::SERVICE_UNAVAILABLE, Json(error)).into_response());
            }
            delete(state, oldest).await.map_err(failed)?;
        }
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let demo = Demo {
            user: format!("visitor-{}-{tag}@demo.example", now()),
            tag: Some(tag),
        };
        if let Err(e) = self.fill(state, &demo).await {
            if let Err(e) = delete(state, &demo.user).await {
                eprintln!("[demo] a copy half made was not deleted: {e:#}");
            }
            return Err(failed(e));
        }
        Ok(demo.user)
    }

    async fn fill(&self, state: &AppState, demo: &Demo) -> anyhow::Result<()> {
        super::seed(
            &state.db,
            demo,
            &state.encryption_key,
            &state.data_dir,
            &self.app_base_url,
        )
        .await?;
        crate::wiki::seed_demo(&state.wiki, &demo.user).await?;
        crate::wiki::seed_demo_space(&state.wiki, &demo.user, DEMO_ALICE_ID).await
    }

    /// Counts what `user` sends; false when it is too much.
    fn may_send(&self, user: &str, bytes: u64) -> bool {
        let mut sent = self.sent.lock().unwrap();
        let sum = sent.entry(user.to_owned()).or_default();
        if sum.saturating_add(bytes) > MAX_SENT_BYTES {
            return false;
        }
        *sum += bytes;
        true
    }
}

/// Deletes the copies that are over, now and every ten minutes.
pub fn spawn_cleanup(state: &AppState) {
    if state.sandboxes.is_none() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            every.tick().await;
            clean_up(&state, now()).await;
        }
    });
}

async fn clean_up(state: &AppState, now: i64) {
    let there = match visitors(state).await {
        Ok(there) => there,
        Err(e) => return eprintln!("[demo] visitors: {e}"),
    };
    for (_, user) in there.iter().filter(|(at, _)| now - at >= KEPT_HOURS * 3600) {
        if let Err(e) = delete(state, user).await {
            eprintln!("[demo] a visitor's copy was not deleted: {e:#}");
        }
    }
}

/// What would leave the visitor's own copy: a wiki page made public, a push service named.
fn leaves_the_copy(method: &Method, path: &str) -> bool {
    let shares =
        path.starts_with(crate::wiki::BASE) && path.trim_end_matches('/').ends_with("/share");
    let pushes = path.starts_with("/api/notifications/") && method != Method::DELETE;
    !method.is_safe() && (shares || pushes)
}

/// Middleware inside the session layer, in a public demo only: the session of a copy that is gone is none, and a
/// visitor stays within theirs.
pub async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let refuse = |status, error: &str| (status, Json(ApiError::new(error))).into_response();
    let Some(sandboxes) = &state.sandboxes else {
        return next.run(request).await;
    };
    let path = request.uri().path();
    let session = request.extensions().get::<Session>().cloned();
    let user = match &session {
        Some(session) if !path.starts_with("/assets/") => {
            session.get::<String>("user_id").await.ok().flatten()
        }
        _ => None,
    };
    let (Some(session), Some(user)) = (session, user) else {
        return next.run(request).await;
    };
    match exists(&state, &user).await {
        Ok(true) => {}
        Ok(false) => {
            if session.flush().await.is_err() {
                return refuse(StatusCode::INTERNAL_SERVER_ERROR, "session error");
            }
            return next.run(request).await;
        }
        Err(e) => {
            eprintln!("[demo] {e}");
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "database error");
        }
    }
    if leaves_the_copy(request.method(), path) {
        return refuse(StatusCode::FORBIDDEN, "not_in_demo");
    }
    if !request.method().is_safe() {
        let Some(bytes) = request.body().size_hint().upper() else {
            return refuse(StatusCode::LENGTH_REQUIRED, "length_required");
        };
        if !sandboxes.may_send(&user, bytes) {
            return refuse(StatusCode::PAYLOAD_TOO_LARGE, "demo_full");
        }
    }
    next.run(request).await
}

/// A state whose demo is public.
#[cfg(test)]
pub(crate) fn make_public(state: &mut AppState) {
    state.demo_mode = true;
    state.oidc_enabled = false;
    state.sandboxes = Some(Arc::new(Sandboxes::new("http://localhost:3000")));
    state.sync_manager = crate::sync::SyncManager::new(
        state.db.clone(),
        state.encryption_key,
        Arc::clone(&state.sse_broadcaster),
        "http://localhost:3000".to_owned(),
        60,
        state.search_mode.clone(),
        true,
        state.sync_manager.servers.clone(),
    );
}

#[cfg(test)]
#[path = "sandboxes_tests.rs"]
mod tests;
