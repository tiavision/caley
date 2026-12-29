//! Connecting an agent: OAuth 2.1 as MCP asks for it (authorization code with PKCE, public clients).
//!
//! 1. The agent calls `/mcp` without a token and is told where to look (`WWW-Authenticate`), which leads it to the two
//!    `/.well-known/` documents here.
//! 2. It sends the user's browser to `/connect/`, a page of the app, so the user is signed in to Caley as always. The
//!    page asks `GET /api/agents/request` who is asking, the user chooses, and `POST /api/agents/connect` answers with
//!    the address to go back to, with a code in it.
//! 3. The agent exchanges the code for tokens at `/mcp/token`: one for an hour, and one to renew it with, which is
//!    replaced at each use.
//!
//! An agent is not registered here. Its `client_id` is the address of a document in which it describes itself (OAuth
//! Client ID Metadata Document): its name and where sign-ins may go back to. Caley fetches it when the user is asked,
//! from public addresses only. The name is whatever the document says, so the page shows the document's host with it.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use axum_extra::extract::Query;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use url::Url;
use utoipa::{IntoParams, ToSchema};

use super::{Access, clear_expired, failed, known_zone, refused};
use crate::api::ApiError;
use crate::oidc::{AppState, CurrentUser};
use crate::oidc_tokens::now;
use crate::public_net::{PublicOnly, literal_host_is_public, read_limited};
use crate::public_origin::RequestOrigin;

pub(super) const TOKEN_PATH: &str = "/mcp/token";

const CODE_SECONDS: i64 = 60;
const ACCESS_SECONDS: i64 = 3600;
/// An agent not used for this long has to be connected again.
const REFRESH_SECONDS: i64 = 90 * 24 * 3600;
/// A used refresh token still works for this long: the answer to its first use may have been lost, or two of the
/// agent's requests may have renewed at once. Used later, somebody has a copy, and the connection ends.
const REUSE_SECONDS: i64 = 60;

const MAX_DOCUMENT_BYTES: usize = 64 << 10;
const MAX_NAME_CHARS: usize = 60;

/// The demo's own agent (`DEMO_MODE` only), whose description needs no network: the connect page can be tried with it.
pub(super) const DEMO_CLIENT: &str = "https://agent.demo.example/client.json";

/// Fetches the agents' documents: public addresses only, no redirects, no proxy (public_net.rs says why).
pub(super) fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .use_preconfigured_tls(crate::imap_client::tls_config())
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(PublicOnly))
        .no_proxy()
        .build()?)
}

pub(super) fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

// ── What the agent finds out by itself ──────────────────────────────────────────────────────────────────────────

pub(super) fn resource(origin: &str) -> String {
    format!("{origin}{}", super::mcp::PATH)
}

pub(super) async fn protected_resource(RequestOrigin(origin): RequestOrigin) -> Response {
    Json(json!({
        "resource": resource(&origin),
        "resource_name": "Caley",
        "authorization_servers": [origin],
        "bearer_methods_supported": ["header"],
    }))
    .into_response()
}

pub(super) async fn authorization_server(RequestOrigin(origin): RequestOrigin) -> Response {
    Json(json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/connect/"),
        "token_endpoint": format!("{origin}{TOKEN_PATH}"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
        // what an agent asks for to be given a refresh token; it always is
        "scopes_supported": ["offline_access"],
    }))
    .into_response()
}

// ── Who is asking ───────────────────────────────────────────────────────────────────────────────────────────────

/// What an agent puts in the address of the connect page.
#[derive(Clone, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
pub(super) struct AgentAsk {
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub response_type: String,
    #[serde(default)]
    pub code_challenge: String,
    #[serde(default)]
    pub code_challenge_method: String,
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    pub state: Option<String>,
    #[serde(default, deserialize_with = "crate::api::empty_as_none")]
    pub resource: Option<String>,
}

/// The agent that asks to be connected.
#[derive(Serialize, ToSchema)]
pub(super) struct AgentRequest {
    /// what it calls itself
    name: String,
    /// the site that says so
    client_host: String,
    /// where the sign-in goes back to
    returns_to: String,
    /// it goes back to a program on this computer, which could be any
    local: bool,
    /// where to go when the user says no
    cancel: String,
}

#[derive(Deserialize)]
struct ClientDocument {
    client_id: String,
    #[serde(default)]
    client_name: String,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

/// An agent as its document describes it, with where this sign-in goes back to.
#[derive(Debug)]
struct Client {
    name: String,
    redirect: Url,
}

/// Why an agent cannot be connected; `ApiError`'s code.
type Refusal = &'static str;

fn is_loopback(url: &Url) -> bool {
    url.scheme() == "http"
        && matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
        )
}

/// Whether `asked` is the address `listed` in the document: the same, or for a program on the user's computer the same
/// but for the port, which it takes as it finds one free (RFC 8252, 7.3).
fn same_redirect(listed: &str, asked: &Url) -> bool {
    let Ok(mut listed) = Url::parse(listed) else {
        return false;
    };
    if is_loopback(&listed) && is_loopback(asked) && listed.set_port(asked.port()).is_err() {
        return false;
    }
    listed == *asked
}

/// The document at `client_id`, checked: it is about that address, and lists where the sign-in is to go back to.
fn read_document(client_id: &str, document: &[u8], redirect_uri: &str) -> Result<Client, Refusal> {
    let document: ClientDocument = serde_json::from_slice(document).map_err(|_| "client")?;
    if document.client_id != client_id {
        return Err("client");
    }
    let redirect = Url::parse(redirect_uri).map_err(|_| "redirect")?;
    let safe = redirect.scheme() == "https" || is_loopback(&redirect);
    if !safe
        || redirect.fragment().is_some()
        || !redirect.username().is_empty()
        || redirect.password().is_some()
        || !document
            .redirect_uris
            .iter()
            .any(|listed| same_redirect(listed, &redirect))
    {
        return Err("redirect");
    }
    let name: String = crate::display_text::clean(&document.client_name)
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let name = if name.is_empty() {
        host_of(client_id)
    } else {
        name
    };
    Ok(Client { name, redirect })
}

/// Whether `client_id` can be the address of a document: https, a path, nothing that hides where it is.
fn document_url(client_id: &str) -> Option<Url> {
    let url = Url::parse(client_id).ok()?;
    (url.scheme() == "https"
        && url.path() != "/"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && client_id.len() <= 1000
        && literal_host_is_public(&url))
    .then_some(url)
}

async fn fetch_document(state: &AppState, client_id: &str) -> Result<Vec<u8>, Refusal> {
    if state.demo_mode && client_id == DEMO_CLIENT {
        return Ok(json!({
            "client_id": DEMO_CLIENT,
            "client_name": "Demo agent",
            "redirect_uris": ["http://localhost/callback"],
        })
        .to_string()
        .into_bytes());
    }
    // (a public demo fetches nothing for visitors)
    if state.sandboxes.is_some() {
        return Err("client");
    }
    let url = document_url(client_id).ok_or("client")?;
    let answer = async {
        let response = state
            .agents
            .http
            .get(url)
            .header(header::ACCEPT, "application/json")
            .send()
            .await?;
        // (a redirect is not followed, and no document)
        anyhow::ensure!(
            response.status() == StatusCode::OK,
            "status {}",
            response.status()
        );
        read_limited(response, MAX_DOCUMENT_BYTES).await
    };
    answer.await.map_err(|e| {
        eprintln!(
            "[agents] the description of an agent could not be read ({}): {e:#}",
            host_of(client_id)
        );
        "client_unreachable"
    })
}

/// Checks what the agent asked for. Nothing is ever sent back to an address that was not checked.
async fn check(state: &AppState, origin: &str, ask: &AgentAsk) -> Result<Client, Refusal> {
    let document = fetch_document(state, &ask.client_id).await?;
    let client = read_document(&ask.client_id, &document, &ask.redirect_uri)?;
    // S256 of anything is 43 characters of base64url
    let challenge_ok = ask.code_challenge_method == "S256"
        && ask.code_challenge.len() == 43
        && URL_SAFE_NO_PAD.decode(&ask.code_challenge).is_ok();
    let state_ok = ask.state.as_ref().is_none_or(|s| s.len() <= 4000);
    if ask.response_type != "code" || !challenge_ok || !state_ok {
        return Err("request");
    }
    if !names_this(origin, ask.resource.as_deref()) {
        return Err("resource");
    }
    Ok(client)
}

/// Whether the token is asked for this server (RFC 8707). An agent that names none means it.
fn names_this(origin: &str, asked: Option<&str>) -> bool {
    asked.is_none_or(|r| r.trim_end_matches('/') == resource(origin))
}

/// The agent's address with an answer to it.
fn back(client: &Client, origin: &str, ask: &AgentAsk, key: &str, value: &str) -> String {
    let mut to = client.redirect.clone();
    {
        let mut query = to.query_pairs_mut();
        query.append_pair(key, value);
        if let Some(state) = &ask.state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", origin);
    }
    to.into()
}

/// Who asks to be connected, for the connect page.
#[utoipa::path(
    get,
    path = "/agents/request",
    params(AgentAsk),
    responses(
        (status = 200, body = AgentRequest),
        (status = 400, body = ApiError, description = "`client` (its description is not one), `client_unreachable`, `redirect` (not where it may go back to), `resource` (another server is meant), `request`"),
        (status = 401, body = ApiError)
    )
)]
pub(super) async fn request(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    _user: CurrentUser,
    Query(ask): Query<AgentAsk>,
) -> Response {
    match check(&state, &origin, &ask).await {
        Ok(client) => Json(AgentRequest {
            client_host: host_of(&ask.client_id),
            returns_to: client.redirect.host_str().unwrap_or_default().to_owned(),
            local: is_loopback(&client.redirect),
            cancel: back(&client, &origin, &ask, "error", "access_denied"),
            name: client.name,
        })
        .into_response(),
        Err(refusal) => refused(StatusCode::BAD_REQUEST, refusal),
    }
}

#[derive(Deserialize, ToSchema)]
pub(super) struct AgentConnect {
    /// the connect page's own address parameters
    ask: AgentAsk,
    access: Access,
    /// the browser's timezone (IANA), for what "today" means to the agent
    #[serde(default)]
    timezone: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(super) struct AgentConnected {
    /// where the browser goes now: back to the agent
    redirect: String,
}

/// Connects the agent with the access chosen.
#[utoipa::path(
    post,
    path = "/agents/connect",
    request_body = AgentConnect,
    responses(
        (status = 200, body = AgentConnected),
        (status = 400, body = ApiError, description = "as `GET /agents/request`, or `nothing`: no access was chosen"),
        (status = 401, body = ApiError)
    )
)]
pub(super) async fn connect(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    user: CurrentUser,
    Json(AgentConnect {
        ask,
        access,
        timezone,
    }): Json<AgentConnect>,
) -> Response {
    let client = match check(&state, &origin, &ask).await {
        Ok(client) => client,
        Err(refusal) => return refused(StatusCode::BAD_REQUEST, refusal),
    };
    let access = match access.checked(&state, &user.user_id).await {
        Ok(access) if access.is_empty() => return refused(StatusCode::BAD_REQUEST, "nothing"),
        Ok(access) => access,
        Err(e) => return failed(e),
    };
    let code = secret();
    let stored = sqlx::query(
        "INSERT INTO agent_codes (hash, user_id, client_id, client_name, redirect_uri, challenge, access, expires_at, timezone)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(hash(&code))
    .bind(&user.user_id)
    .bind(&ask.client_id)
    .bind(&client.name)
    .bind(&ask.redirect_uri)
    .bind(&ask.code_challenge)
    .bind(json!(access).to_string())
    .bind(now() + CODE_SECONDS)
    .bind(known_zone(timezone))
    .execute(&state.db)
    .await;
    match stored {
        Ok(_) => Json(AgentConnected {
            redirect: back(&client, &origin, &ask, "code", &code),
        })
        .into_response(),
        Err(e) => failed(e),
    }
}

// ── Tokens ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// A new secret for an agent. It is 256 random bits, so its hash needs no salt.
fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub(super) fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

#[derive(Deserialize)]
pub(super) struct TokenRequest {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    resource: Option<String>,
}

/// Why no token is given: the error codes of RFC 6749 and RFC 8707.
enum NoToken {
    Because(&'static str),
    Failed(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for NoToken {
    fn from(e: E) -> Self {
        NoToken::Failed(e.into())
    }
}

const INVALID_GRANT: NoToken = NoToken::Because("invalid_grant");

/// `POST /mcp/token`: a code or a refresh token against new tokens.
pub(super) async fn token(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    Form(request): Form<TokenRequest>,
) -> Response {
    let given = if !names_this(&origin, request.resource.as_deref()) {
        Err(NoToken::Because("invalid_target"))
    } else {
        match request.grant_type.as_str() {
            "authorization_code" => collect(&state, &request).await,
            "refresh_token" => renew(&state, &request).await,
            _ => Err(NoToken::Because("unsupported_grant_type")),
        }
    };
    match given {
        Ok((access, refresh)) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "access_token": access,
                "token_type": "Bearer",
                "expires_in": ACCESS_SECONDS,
                "refresh_token": refresh,
            })),
        )
            .into_response(),
        Err(NoToken::Because(error)) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
        }
        Err(NoToken::Failed(e)) => failed(e),
    }
}

#[derive(sqlx::FromRow)]
struct CodeRow {
    user_id: String,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    challenge: String,
    access: String,
    expires_at: i64,
    timezone: Option<String>,
}

/// The connection the user approved is made when the agent comes with the code: one it never collects leaves nothing.
async fn collect(state: &AppState, request: &TokenRequest) -> Result<(String, String), NoToken> {
    // (anybody may ask here: who brings no code of ours has nothing written for them, nor the database locked)
    if !is_ours(
        state,
        "SELECT 1 FROM agent_codes WHERE hash = ?",
        &request.code,
    )
    .await?
    {
        return Err(INVALID_GRANT);
    }
    clear_expired(&state.db).await?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // (used up also when it turns out below that the wrong one came with it)
    let code: Option<CodeRow> = sqlx::query_as(
        "DELETE FROM agent_codes WHERE hash = ?
         RETURNING user_id, client_id, client_name, redirect_uri, challenge, access, expires_at, timezone",
    )
    .bind(hash(&request.code))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(code) = code else {
        return Err(INVALID_GRANT);
    };
    let proven = URL_SAFE_NO_PAD.encode(Sha256::digest(request.code_verifier.as_bytes()));
    if code.expires_at <= now()
        || code.client_id != request.client_id
        || code.challenge != proven
        // (OAuth 2.1 no longer has agents send it)
        || request.redirect_uri.as_ref().is_some_and(|r| *r != code.redirect_uri)
    {
        tx.commit().await?;
        return Err(INVALID_GRANT);
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO agent_connections (id, user_id, client_id, client_name, redirect_host, access, created_at, timezone)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&code.user_id)
    .bind(&code.client_id)
    .bind(&code.client_name)
    .bind(host_of(&code.redirect_uri))
    .bind(&code.access)
    .bind(now())
    .bind(&code.timezone)
    .execute(&mut *tx)
    .await?;
    let tokens = give(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(tokens)
}

async fn is_ours(state: &AppState, sql: &'static str, secret: &str) -> sqlx::Result<bool> {
    let found: Option<i64> = sqlx::query_scalar(sql)
        .bind(hash(secret))
        .fetch_optional(&state.db)
        .await?;
    Ok(found.is_some())
}

async fn renew(state: &AppState, request: &TokenRequest) -> Result<(String, String), NoToken> {
    const KNOWN: &str = "SELECT 1 FROM agent_tokens WHERE hash = ? AND kind = 'refresh'";
    if !is_ours(state, KNOWN, &request.refresh_token).await? {
        return Err(INVALID_GRANT);
    }
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let token: Option<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT c.id, c.client_id, t.used_at FROM agent_tokens t JOIN agent_connections c ON c.id = t.connection_id
         WHERE t.hash = ? AND t.kind = 'refresh' AND t.expires_at > ?",
    )
    .bind(hash(&request.refresh_token))
    .bind(now())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((connection, client_id, used_at)) = token else {
        return Err(INVALID_GRANT);
    };
    if client_id != request.client_id {
        return Err(INVALID_GRANT);
    }
    if used_at.is_some_and(|used| used + REUSE_SECONDS < now()) {
        eprintln!("[agents] a used refresh token was used again: the connection is ended");
        sqlx::query("DELETE FROM agent_connections WHERE id = ?")
            .bind(&connection)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(INVALID_GRANT);
    }
    sqlx::query("UPDATE agent_tokens SET used_at = COALESCE(used_at, ?) WHERE hash = ?")
        .bind(now())
        .bind(hash(&request.refresh_token))
        .execute(&mut *tx)
        .await?;
    let tokens = give(&mut tx, &connection).await?;
    tx.commit().await?;
    Ok(tokens)
}

/// New tokens for the connection: (access, refresh).
async fn give(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    connection: &str,
) -> sqlx::Result<(String, String)> {
    let (access, refresh) = (secret(), secret());
    for (token, kind, seconds) in [
        (&access, "access", ACCESS_SECONDS),
        (&refresh, "refresh", REFRESH_SECONDS),
    ] {
        sqlx::query(
            "INSERT INTO agent_tokens (hash, connection_id, kind, expires_at) VALUES (?, ?, ?, ?)",
        )
        .bind(hash(token))
        .bind(connection)
        .bind(kind)
        .bind(now() + seconds)
        .execute(&mut **tx)
        .await?;
    }
    Ok((access, refresh))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "https://claude.example/oauth/client.json";

    fn read(document: serde_json::Value, redirect: &str) -> Result<Client, Refusal> {
        read_document(ID, document.to_string().as_bytes(), redirect)
    }

    #[test]
    fn a_document_says_where_a_sign_in_goes_back_to() {
        let document = json!({
            "client_id": ID, "client_name": "Clau\u{202e}de",
            "redirect_uris": ["https://claude.example/back", "http://localhost/callback", "http://127.0.0.1/callback",
                "claude://callback", "http://claude.example/plain"],
        });
        for ok in [
            "https://claude.example/back",
            "http://localhost/callback",
            "http://localhost:51234/callback",
            "http://127.0.0.1:51234/callback",
        ] {
            assert_eq!(read(document.clone(), ok).unwrap().name, "Claude", "{ok}");
        }
        for wrong in [
            "",
            "https://claude.example/back/",
            "https://claude.example:444/back",
            "https://claude.example/back?x=1",
            "https://claude.example/back#x",
            "https://evil.example/back",
            "https://user@claude.example/back",
            "http://localhost:1/other",
            "https://localhost:1/callback",
            "http://localhost.evil.example/callback",
            // listed, but not a safe place to go
            "claude://callback",
            "http://claude.example/plain",
        ] {
            assert_eq!(
                read(document.clone(), wrong).unwrap_err(),
                "redirect",
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_document_is_about_its_own_address() {
        let redirects = json!(["https://a.example/b"]);
        let other =
            json!({ "client_id": "https://evil.example/c.json", "redirect_uris": redirects });
        assert_eq!(read(other, "https://a.example/b").unwrap_err(), "client");
        let nameless = json!({ "client_id": ID, "redirect_uris": redirects });
        assert_eq!(
            read(nameless, "https://a.example/b").unwrap().name,
            "claude.example"
        );
        assert_eq!(
            read_document(ID, b"<html>", "https://a.example/b").unwrap_err(),
            "client"
        );
    }

    #[test]
    fn only_public_https_addresses_are_fetched() {
        assert!(document_url(ID).is_some());
        for wrong in [
            "claude",
            "http://claude.example/c",
            "https://claude.example",
            "https://claude.example/",
            "https://u:p@claude.example/c",
            "https://claude.example/c#x",
            "https://10.0.0.1/c",
            "https://[::1]/c",
        ] {
            assert!(document_url(wrong).is_none(), "{wrong}");
        }
    }
}
