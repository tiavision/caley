//! AI agents (Claude, ChatGPT, …) that a user connects to Caley over MCP, the Model Context Protocol.
//!
//! - `oauth.rs`: how an agent is connected. Caley is a small OAuth server for it: the agent sends the user's browser to
//!   `/connect/`, where the signed-in user chooses what it may reach, and gets tokens of its own.
//! - this module: the connections, what each may do (`Access`), and the settings page's API for them.
//! - `mcp.rs`: what agents call, `POST /mcp`: the tools, each checked against the connection's `Access` on every call.
//!   The wikis' are there, the calendars' and task lists' in `planner.rs`.
//!
//! The rules, for every tool: an agent only reads and adds, it never changes, sends or deletes anything. Adding is off
//! until the user switches it on. What a tool returns was partly written by others and is handed over as data
//! (`mcp::untrusted`), but nothing here relies on the agent respecting that: what it may do is decided by `Access`.

mod mcp;
mod oauth;
mod planner;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum_extra::extract::Query;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::ApiError;
use crate::db::{CachedCalendar, Db};
use crate::oidc::{AppState, CurrentUser};
use crate::oidc_tokens::now;

/// Requests one connection may make in a minute.
const MAX_PER_MINUTE: u32 = 120;

/// What agents need besides the database: the client that fetches their descriptions, and how often each has called.
pub struct Agents {
    http: reqwest::Client,
    calls: Mutex<HashMap<String, (Instant, u32)>>,
}

impl Agents {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            http: oauth::http_client()?,
            calls: Mutex::default(),
        })
    }

    /// Counts a call of the connection's; false when it has made too many in the last minute.
    fn may_call(&self, connection: &str) -> bool {
        const MINUTE: Duration = Duration::from_secs(60);
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        calls.retain(|_, (since, _)| since.elapsed() < MINUTE);
        let (_, count) = calls
            .entry(connection.to_owned())
            .or_insert_with(|| (Instant::now(), 0));
        *count += 1;
        *count <= MAX_PER_MINUTE
    }
}

/// What an agent may reach. A field missing in a stored one is "no".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Access {
    /// it reads every wiki the user is in, also those they join later
    #[serde(default)]
    pub all_wikis: bool,
    /// the wikis chosen one by one
    #[serde(default)]
    pub wikis: Vec<WikiAccess>,
    /// it reads every calendar of the user's that is switched on, also those added later
    #[serde(default)]
    pub all_calendars: bool,
    /// the calendars chosen one by one
    #[serde(default)]
    pub calendars: Vec<CollectionAccess>,
    /// it reads every task list of the user's that is switched on, also those added later
    #[serde(default)]
    pub all_task_lists: bool,
    /// the task lists chosen one by one
    #[serde(default)]
    pub task_lists: Vec<CollectionAccess>,
}

/// A calendar or a task list (one that is both is chosen as each).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CollectionAccess {
    pub account_id: String,
    pub href: String,
    /// whether it may also add events or tasks (reading is implied)
    #[serde(default)]
    pub add: bool,
}

fn reads(all: bool, chosen: &[CollectionAccess], account_id: &str, href: &str) -> bool {
    all || chosen
        .iter()
        .any(|c| c.account_id == account_id && c.href == href)
}

fn adds(chosen: &[CollectionAccess], account_id: &str, href: &str) -> bool {
    chosen
        .iter()
        .any(|c| c.add && c.account_id == account_id && c.href == href)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WikiAccess {
    /// the wiki's space; `home` is the user's own
    pub space: String,
    /// whether it may also add pages (reading is implied)
    #[serde(default)]
    pub add: bool,
}

impl Access {
    fn is_empty(&self) -> bool {
        !self.reads_wikis() && !self.reads_calendars() && !self.reads_tasks()
    }

    fn reads_wikis(&self) -> bool {
        self.all_wikis || !self.wikis.is_empty()
    }

    fn reads_calendars(&self) -> bool {
        self.all_calendars || !self.calendars.is_empty()
    }

    fn reads_tasks(&self) -> bool {
        self.all_task_lists || !self.task_lists.is_empty()
    }

    fn reads_calendar(&self, account_id: &str, href: &str) -> bool {
        reads(self.all_calendars, &self.calendars, account_id, href)
    }

    fn reads_list(&self, account_id: &str, href: &str) -> bool {
        reads(self.all_task_lists, &self.task_lists, account_id, href)
    }

    fn adds_to_calendar(&self, account_id: &str, href: &str) -> bool {
        adds(&self.calendars, account_id, href)
    }

    fn adds_to_list(&self, account_id: &str, href: &str) -> bool {
        adds(&self.task_lists, account_id, href)
    }

    fn adds_events(&self) -> bool {
        self.calendars.iter().any(|c| c.add)
    }

    fn adds_tasks(&self) -> bool {
        self.task_lists.iter().any(|c| c.add)
    }

    fn reads_wiki(&self, space: &str) -> bool {
        self.all_wikis || self.wikis.iter().any(|w| w.space == space)
    }

    /// An agent that reads what others can send the user (an invitation) adds pages to the user's own wiki only:
    /// tricked by one, it could otherwise put what it has read where they see it.
    fn adds_to_wiki(&self, space: &str) -> bool {
        (space == crate::wiki::HOME || !self.reads_calendars())
            && self.wikis.iter().any(|w| w.space == space && w.add)
    }

    fn adds_pages(&self) -> bool {
        self.wikis.iter().any(|w| self.adds_to_wiki(&w.space))
    }

    /// The access as asked for, without what is not the user's; adding only where they may write themselves, and in
    /// calendars and task lists only where nobody else sees it.
    async fn checked(mut self, state: &AppState, user_id: &str) -> anyhow::Result<Self> {
        let wikis = crate::wiki::wikis_of(&state.wiki, user_id).await?;
        let mut kept: Vec<WikiAccess> = Vec::new();
        for asked in self.wikis {
            let Some(wiki) = wikis.iter().find(|w| w.space == asked.space) else {
                continue;
            };
            if !kept.iter().any(|w| w.space == asked.space) {
                let add = asked.add && wiki.writable;
                kept.push(WikiAccess { add, ..asked });
            }
        }
        self.wikis = kept;
        let collections = crate::db::get_cached_calendars(&state.db, user_id).await?;
        let known = |asked: Vec<CollectionAccess>, takes: fn(&CachedCalendar) -> bool| {
            let mut kept: Vec<CollectionAccess> = Vec::new();
            for c in asked {
                let same = |id: &str, href: &str| c.account_id == id && c.href == href;
                let Some(found) = collections
                    .iter()
                    .find(|f| takes(f) && same(&f.account_id, &f.href))
                else {
                    continue;
                };
                if !kept.iter().any(|k| same(&k.account_id, &k.href)) {
                    let add = c.add && planner::takes_additions(found);
                    kept.push(CollectionAccess { add, ..c });
                }
            }
            kept
        };
        self.calendars = known(self.calendars, |c| c.has_events);
        self.task_lists = known(self.task_lists, |c| c.has_tasks);
        for i in 0..self.wikis.len() {
            self.wikis[i].add = self.adds_to_wiki(&self.wikis[i].space);
        }
        Ok(self)
    }
}

/// An agent the user has connected.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentConnection {
    pub id: String,
    /// what the agent calls itself
    pub name: String,
    /// the site that says so
    pub client_host: String,
    /// where its sign-in went back to; `localhost` for a program on the user's computer
    pub returns_to: String,
    pub access: Access,
    /// Unix time
    pub created_at: i64,
    #[schema(required)]
    pub last_used_at: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct ConnectionRow {
    id: String,
    client_id: String,
    client_name: String,
    redirect_host: String,
    access: String,
    created_at: i64,
    last_used_at: Option<i64>,
}

impl From<ConnectionRow> for AgentConnection {
    fn from(row: ConnectionRow) -> Self {
        Self {
            client_host: oauth::host_of(&row.client_id),
            id: row.id,
            name: row.client_name,
            returns_to: row.redirect_host,
            // (one that cannot be read allows nothing)
            access: serde_json::from_str(&row.access).unwrap_or_default(),
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// Ends the connections that no token is left for (not used for as long as a refresh token lives), and clears what
/// else has expired.
async fn clear_expired(db: &Db) -> sqlx::Result<()> {
    let now = now();
    for sql in [
        "DELETE FROM agent_codes WHERE expires_at <= ?",
        "DELETE FROM agent_tokens WHERE expires_at <= ?",
    ] {
        sqlx::query(sql).bind(now).execute(db).await?;
    }
    sqlx::query(
        "DELETE FROM agent_connections WHERE NOT EXISTS
           (SELECT 1 FROM agent_tokens t WHERE t.connection_id = agent_connections.id)",
    )
    .execute(db)
    .await?;
    Ok(())
}

fn failed(e: impl std::fmt::Display) -> Response {
    eprintln!("[agents] {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "could not do that").into_response()
}

fn refused(status: StatusCode, error: &str) -> Response {
    (status, Json(ApiError::new(error))).into_response()
}

/// The user's connected agents, the newest first.
#[utoipa::path(
    get,
    path = "/agents",
    responses((status = 200, body = Vec<AgentConnection>), (status = 401, body = ApiError))
)]
async fn list(State(state): State<AppState>, user: CurrentUser) -> Response {
    let rows = async {
        clear_expired(&state.db).await?;
        sqlx::query_as::<_, ConnectionRow>(
            "SELECT id, client_id, client_name, redirect_host, access, created_at, last_used_at
             FROM agent_connections WHERE user_id = ? ORDER BY created_at DESC, id",
        )
        .bind(&user.user_id)
        .fetch_all(&state.db)
        .await
    };
    match rows.await {
        Ok(rows) => Json(
            rows.into_iter()
                .map(AgentConnection::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => failed(e),
    }
}

#[derive(Deserialize, ToSchema)]
struct AgentUpdate {
    id: String,
    access: Access,
    /// the browser's timezone (IANA), for what "today" means to the agent; left out: as it was
    #[serde(default)]
    timezone: Option<String>,
}

/// The timezone if it is one.
fn known_zone(name: Option<String>) -> Option<String> {
    name.filter(|n| n.parse::<chrono_tz::Tz>().is_ok())
}

/// Changes what a connected agent may reach, from its next call on.
#[utoipa::path(
    put,
    path = "/agent",
    request_body = AgentUpdate,
    responses(
        (status = 200, body = AgentConnection),
        (status = 400, body = ApiError, description = "`nothing`: no access left; end the connection instead"),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError)
    )
)]
async fn update(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<AgentUpdate>,
) -> Response {
    let access = match body.access.checked(&state, &user.user_id).await {
        Ok(access) if access.is_empty() => return refused(StatusCode::BAD_REQUEST, "nothing"),
        Ok(access) => access,
        Err(e) => return failed(e),
    };
    let row = sqlx::query_as::<_, ConnectionRow>(
        "UPDATE agent_connections SET access = ?, timezone = COALESCE(?, timezone) WHERE id = ? AND user_id = ?
         RETURNING id, client_id, client_name, redirect_host, access, created_at, last_used_at",
    )
    .bind(serde_json::json!(access).to_string())
    .bind(known_zone(body.timezone))
    .bind(&body.id)
    .bind(&user.user_id)
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(Some(row)) => Json(AgentConnection::from(row)).into_response(),
        Ok(None) => refused(StatusCode::NOT_FOUND, "not_found"),
        Err(e) => failed(e),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct AgentId {
    id: String,
}

/// Ends a connection: its tokens stop working at once.
#[utoipa::path(
    delete,
    path = "/agent",
    params(AgentId),
    responses(
        (status = 204, description = "ended"),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError)
    )
)]
async fn disconnect(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(AgentId { id }): Query<AgentId>,
) -> Response {
    match sqlx::query("DELETE FROM agent_connections WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(&user.user_id)
        .execute(&state.db)
        .await
    {
        Ok(done) if done.rows_affected() == 0 => refused(StatusCode::NOT_FOUND, "not_found"),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failed(e),
    }
}

/// This module's routes for the signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(update, disconnect))
        .routes(routes!(oauth::request))
        .routes(routes!(oauth::connect))
}

/// What agents call themselves, without Caley's session: the only paths a proxy in front of Caley that asks for a
/// sign-in of its own has to leave open for them (README, "AI agents"), so keep them few.
pub fn open_routes() -> axum::Router<AppState> {
    use oauth::{authorization_server, protected_resource};
    axum::Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource),
        )
        // (RFC 9728: where the resource `/mcp` is described)
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
        .route(oauth::TOKEN_PATH, post(oauth::token))
        .route(mcp::PATH, axum::routing::any(mcp::serve))
}
