//! The phone app's sign-in where the identity provider has no client for it: Caley signs the app in itself, and what the
//! provider knows is the pages' own client alone. To the app Caley then looks as a provider does (authorization code with
//! PKCE), so it does the same in both cases.
//!
//! 1. `GET /api/auth/app` names Caley as the issuer. The app reads its addresses ([`discovery`]) and opens [`authorize`]
//!    in the phone's browser.
//! 2. There the user signs in as on every page and is asked whether to let the app in. The question is needed: any app on
//!    the phone can open that address, and a browser that is signed in would otherwise hand out a sign-in unseen.
//! 3. The browser goes back to the app with a code, which the app exchanges for tokens ([`token`]); only who began the
//!    sign-in can (PKCE), so a code that another app catches opens nothing.
//! 4. An access token becomes a session (`POST /auth/app`), as one of the provider's does.
//!
//! A sign-in ends when it was not used for 90 days, when the user ends it in the settings or signs out in the app, or when
//! a token turns up twice. Its sessions, event streams and notifications end with it.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use axum_extra::extract::Query;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_sessions::Session;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::ApiError;
use crate::db::Db;
use crate::oidc::{AppState, CurrentUser};
use crate::oidc_tokens::now;
use crate::plain_page::{self, escaped};
use crate::public_origin::RequestOrigin;
use crate::sse::SseMessage;

/// The app's name as a client, and the only address a sign-in goes back to (android/…/SignIn.kt).
pub(super) const CLIENT: &str = "caley-app";
const REDIRECT: &str = "app.caley://signed-in";

const CODE_SECONDS: i64 = 60;
const ACCESS_SECONDS: i64 = 3600;
/// A phone that was not used for this long signs in again.
const UNUSED_SECONDS: i64 = 90 * 24 * 3600;
/// `last_used_at` is written at most this often.
const TOUCH_SECONDS: i64 = 3600;
const MAX_DEVICE_CHARS: usize = 60;

/// Under this name a session keeps which sign-in it belongs to.
const SESSION_KEY: &str = "app_sign_in";

/// Whether Caley signs the app in itself.
pub(super) fn is_on(state: &AppState) -> bool {
    state.oidc_enabled && state.app_auth.is_none() && !state.demo_mode
}

/// The origin to tell the app. Behind a TLS proxy that is not in `TRUSTED_PROXIES` a request looks like `http://`,
/// which the app refuses: `APP_BASE_URL` knows better when it names the same host.
pub(super) fn public_origin(state: &AppState, origin: String) -> String {
    let host = |o: &str| o.split_once("://").map(|(_, host)| host.to_owned());
    let configured = state.origin.public();
    if host(configured) == host(&origin) {
        configured.to_owned()
    } else {
        origin
    }
}

/// Not the origin alone: that one is the issuer the AI agents know (agents/oauth.rs).
pub(super) fn issuer(origin: &str) -> String {
    format!("{origin}/auth/app")
}

fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// (256 random bits need no salt)
fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

fn failed(e: impl Into<anyhow::Error>) -> Response {
    eprintln!("[app sign-in] {:#}", e.into());
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError::new("failed")),
    )
        .into_response()
}

/// What of a provider's discovery document the app reads.
async fn discovery(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
) -> Response {
    if !is_on(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let issuer = issuer(&public_origin(&state, origin));
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "revocation_endpoint": format!("{issuer}/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true,
    }))
    .into_response()
}

// ── The question in the browser ──────────────────────────────────────────────

#[derive(Deserialize)]
struct Ask {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    state: String,
    /// what the phone calls itself, for the settings' list
    #[serde(default)]
    device: String,
}

impl Ask {
    fn is_the_apps(&self) -> bool {
        self.client_id == CLIENT
            && self.redirect_uri == REDIRECT
            && self.response_type == "code"
            && self.code_challenge_method == "S256"
            // S256 of anything is 43 characters of base64url
            && self.code_challenge.len() == 43
            && URL_SAFE_NO_PAD.decode(&self.code_challenge).is_ok()
            && self.state.len() <= 200
            && self.device.len() <= 1000
    }

    fn device(&self) -> String {
        crate::display_text::clean(&self.device)
            .trim()
            .chars()
            .take(MAX_DEVICE_CHARS)
            .collect()
    }

    /// The request's address again, to come back to after the sign-in.
    fn address(&self) -> String {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(self.pairs())
            .finish();
        format!("/auth/app/authorize?{query}")
    }

    fn pairs(&self) -> [(&'static str, &str); 7] {
        [
            ("client_id", &self.client_id),
            ("redirect_uri", &self.redirect_uri),
            ("response_type", &self.response_type),
            ("code_challenge", &self.code_challenge),
            ("code_challenge_method", &self.code_challenge_method),
            ("state", &self.state),
            ("device", &self.device),
        ]
    }

    /// The app's address with an answer to it.
    fn back(&self, issuer: &str, key: &str, value: &str) -> String {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair(key, value)
            .append_pair("state", &self.state)
            .append_pair("iss", issuer)
            .finish();
        format!("{REDIRECT}?{query}")
    }
}

struct Words {
    lang: &'static str,
    question: &'static str,
    as_whom: &'static str,
    only_if: &'static str,
    ends: &'static str,
    yes: &'static str,
    no: &'static str,
    wrong_title: &'static str,
    wrong: &'static str,
}

static ENGLISH: Words = Words {
    lang: "en",
    question: "Let the Caley app in?",
    as_whom: "The app on this phone can then read and change everything in your Caley. You are signed in as",
    only_if: "Only allow this if you have just tapped “Sign in” in the Caley app.",
    ends: "You can end it at any time: in the app, or in Caley under Settings.",
    yes: "Allow",
    no: "Cancel",
    wrong_title: "This sign-in cannot go on",
    wrong: "Go back to the Caley app and start again.",
};

static GERMAN: Words = Words {
    lang: "de",
    question: "Die Caley-App hereinlassen?",
    as_whom: "Die App auf diesem Handy kann dann alles in deinem Caley lesen und ändern. Du bist angemeldet als",
    only_if: "Erlaube das nur, wenn du gerade in der Caley-App auf „Anmelden“ getippt hast.",
    ends: "Du kannst es jederzeit beenden: in der App oder in Caley unter Einstellungen.",
    yes: "Erlauben",
    no: "Abbrechen",
    wrong_title: "Diese Anmeldung kann nicht weitergehen",
    wrong: "Geh zurück zur Caley-App und beginne noch einmal.",
};

fn words(headers: &HeaderMap) -> &'static Words {
    if plain_page::is_german(headers) {
        &GERMAN
    } else {
        &ENGLISH
    }
}

fn wrong(words: &Words) -> Response {
    let card = format!("<h1>{}</h1><p>{}</p>", words.wrong_title, words.wrong);
    plain_page::page(StatusCode::BAD_REQUEST, words.lang, &card, "'none'")
}

/// Whether this session may let an app in: a person's in a browser. An app's own must not, or a phone whose sign-in is
/// about to be ended could give itself another.
async fn is_a_browsers(session: &Session) -> bool {
    of_session(session).await.is_none()
}

/// `GET /auth/app/authorize`: signs in if need be, then asks.
async fn authorize(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    user: Result<CurrentUser, Response>,
    session: Session,
    headers: HeaderMap,
    Query(ask): Query<Ask>,
) -> Response {
    if !is_on(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let words = words(&headers);
    if !ask.is_the_apps() || !is_a_browsers(&session).await {
        return wrong(words);
    }
    let Ok(user) = user else {
        crate::landing::remember_next(&session, &ask.address()).await;
        return Redirect::to("/auth/oidc").into_response();
    };
    let fields: String = ask
        .pairs()
        .iter()
        .map(|(name, value)| {
            format!(
                r#"<input type="hidden" name="{name}" value="{}">"#,
                escaped(value)
            )
        })
        .collect();
    let cancel = ask.back(
        &issuer(&public_origin(&state, origin)),
        "error",
        "access_denied",
    );
    let card = format!(
        r#"<h1>{}</h1><p>{} <strong><bdi>{}</bdi></strong>.</p><p>{}</p>
<form method="post" action="/auth/app/authorize">{fields}<button>{}</button></form>
<a class="quiet" href="{}">{}</a><p>{}</p>"#,
        words.question,
        words.as_whom,
        escaped(user.display_name.as_deref().unwrap_or(&user.user_id)),
        words.only_if,
        words.yes,
        escaped(&cancel),
        words.no,
        words.ends,
    );
    // (the form's answer leads to the app, which browsers hold to `form-action` too)
    plain_page::page(StatusCode::OK, words.lang, &card, "'self' app.caley:")
}

/// `POST /auth/app/authorize`: the user said yes. Only the page above can send it (cross_site.rs).
async fn allow(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    user: Result<CurrentUser, Response>,
    session: Session,
    headers: HeaderMap,
    Form(ask): Form<Ask>,
) -> Response {
    if !is_on(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !ask.is_the_apps() || !is_a_browsers(&session).await {
        return wrong(words(&headers));
    }
    let Ok(user) = user else {
        // signed out meanwhile: once more from the start
        return Redirect::to(&ask.address()).into_response();
    };
    let code = secret();
    let stored = sqlx::query(
        "INSERT INTO app_codes (hash, user_id, challenge, device, expires_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(hash(&code))
    .bind(&user.user_id)
    .bind(&ask.code_challenge)
    .bind(ask.device())
    .bind(now() + CODE_SECONDS)
    .execute(&state.db)
    .await;
    match stored {
        Ok(_) => {
            let issuer = issuer(&public_origin(&state, origin));
            Redirect::to(&ask.back(&issuer, "code", &code)).into_response()
        }
        Err(e) => failed(e),
    }
}

// ── Tokens ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct TokenRequest {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
}

/// An access and a refresh token, or none: the grant is not good (any more).
type Given = anyhow::Result<Option<(String, String)>>;

/// `POST /auth/app/token`: a code or a refresh token against new tokens.
async fn token(State(state): State<AppState>, Form(request): Form<TokenRequest>) -> Response {
    if !is_on(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let refuse =
        |error: &str| (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response();
    if request.client_id != CLIENT {
        return refuse("invalid_client");
    }
    let given = match request.grant_type.as_str() {
        "authorization_code" => collect(&state, &request).await,
        "refresh_token" => renew(&state, &request.refresh_token).await,
        _ => return refuse("unsupported_grant_type"),
    };
    match given {
        Ok(Some((access, refresh))) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "access_token": access,
                "token_type": "Bearer",
                "expires_in": ACCESS_SECONDS,
                "refresh_token": refresh,
            })),
        )
            .into_response(),
        Ok(None) => refuse("invalid_grant"),
        Err(e) => failed(e),
    }
}

/// Deletes what no longer counts.
async fn clear_expired(db: &Db) -> sqlx::Result<()> {
    let unused = now() - UNUSED_SECONDS;
    sqlx::query("DELETE FROM app_codes WHERE expires_at <= ?")
        .bind(now())
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM app_sign_ins WHERE last_used_at <= ?")
        .bind(unused)
        .execute(db)
        .await?;
    // (the refresh token to renew with next is the unused one, whatever its age)
    sqlx::query(
        "DELETE FROM app_tokens WHERE created_at <= ? AND (kind = 'access' OR used_at IS NOT NULL OR void)",
    )
    .bind(unused)
    .execute(db)
    .await?;
    Ok(())
}

/// The sign-in is made when the app comes with the code: one it never collects leaves nothing.
async fn collect(state: &AppState, request: &TokenRequest) -> Given {
    // (anybody may ask here: who brings no code of ours has nothing written for them, nor the database locked)
    let known: Option<i64> = sqlx::query_scalar("SELECT 1 FROM app_codes WHERE hash = ?")
        .bind(hash(&request.code))
        .fetch_optional(&state.db)
        .await?;
    if known.is_none() {
        return Ok(None);
    }
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // (used up also when it turns out below that the wrong one came with it)
    let code: Option<(String, String, String, i64)> = sqlx::query_as(
        "DELETE FROM app_codes WHERE hash = ? RETURNING user_id, challenge, device, expires_at",
    )
    .bind(hash(&request.code))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((user_id, challenge, device, expires_at)) = code else {
        return Ok(None);
    };
    let proven = URL_SAFE_NO_PAD.encode(Sha256::digest(request.code_verifier.as_bytes()));
    if expires_at <= now() || challenge != proven || request.redirect_uri != REDIRECT {
        tx.commit().await?;
        return Ok(None);
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO app_sign_ins (id, user_id, device, created_at, last_used_at) VALUES (?1, ?2, ?3, ?4, ?4)",
    )
    .bind(&id)
    .bind(&user_id)
    .bind(&device)
    .bind(now())
    .execute(&mut *tx)
    .await?;
    let tokens = give(&mut tx, &id, 0).await?;
    tx.commit().await?;
    clear_expired(&state.db).await?;
    Ok(Some(tokens))
}

#[derive(sqlx::FromRow)]
struct TokenRow {
    sign_in_id: String,
    user_id: String,
    generation: i64,
    created_at: i64,
    void: bool,
}

async fn find(db: &Db, token: &str, kind: &str) -> sqlx::Result<Option<TokenRow>> {
    sqlx::query_as(
        "SELECT t.sign_in_id, s.user_id, t.generation, t.created_at, t.void
         FROM app_tokens t JOIN app_sign_ins s ON s.id = t.sign_in_id
         WHERE t.hash = ? AND t.kind = ? AND s.last_used_at > ?",
    )
    .bind(hash(token))
    .bind(kind)
    .bind(now() - UNUSED_SECONDS)
    .fetch_optional(db)
    .await
}

/// A refresh token is used once. A phone loses connections, though, and with one perhaps the answer that had the next
/// token: so one works again as long as nothing that came after it was used. What it was given then is void, and whoever
/// brings that, or a token whose successor was used, has a copy: the sign-in ends.
async fn renew(state: &AppState, refresh: &str) -> Given {
    let Some(token) = find(&state.db, refresh, "refresh").await? else {
        return Ok(None);
    };
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // (read again: another request may have renewed meanwhile)
    let (void, moved_on): (bool, bool) = match sqlx::query_as(
        "SELECT t.void, EXISTS(SELECT 1 FROM app_tokens n WHERE n.sign_in_id = t.sign_in_id
                                AND n.generation > t.generation AND n.used_at IS NOT NULL)
         FROM app_tokens t WHERE t.hash = ?",
    )
    .bind(hash(refresh))
    .fetch_optional(&mut *tx)
    .await?
    {
        Some(row) => row,
        None => return Ok(None),
    };
    if void || moved_on {
        drop(tx);
        copied(state, &token).await?;
        return Ok(None);
    }
    sqlx::query("UPDATE app_tokens SET void = 1 WHERE sign_in_id = ? AND generation > ?")
        .bind(&token.sign_in_id)
        .bind(token.generation)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE app_tokens SET used_at = ? WHERE hash = ?")
        .bind(now())
        .bind(hash(refresh))
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE app_sign_ins SET last_used_at = ? WHERE id = ?")
        .bind(now())
        .bind(&token.sign_in_id)
        .execute(&mut *tx)
        .await?;
    let last: i64 =
        sqlx::query_scalar("SELECT MAX(generation) FROM app_tokens WHERE sign_in_id = ?")
            .bind(&token.sign_in_id)
            .fetch_one(&mut *tx)
            .await?;
    let tokens = give(&mut tx, &token.sign_in_id, last + 1).await?;
    tx.commit().await?;
    Ok(Some(tokens))
}

async fn copied(state: &AppState, token: &TokenRow) -> sqlx::Result<()> {
    eprintln!(
        "[app sign-in] a token was used that somebody must have copied: the sign-in is ended"
    );
    end(state, &token.user_id, &token.sign_in_id).await?;
    Ok(())
}

/// New tokens for the sign-in: (access, refresh).
async fn give(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sign_in: &str,
    generation: i64,
) -> sqlx::Result<(String, String)> {
    let (access, refresh) = (secret(), secret());
    for (token, kind) in [(&access, "access"), (&refresh, "refresh")] {
        sqlx::query(
            "INSERT INTO app_tokens (hash, sign_in_id, kind, generation, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(hash(token))
        .bind(sign_in)
        .bind(kind)
        .bind(generation)
        .bind(now())
        .execute(&mut **tx)
        .await?;
    }
    Ok((access, refresh))
}

/// `POST /auth/app` with a token of Caley's own: the session becomes the user's. False when the token is not good.
pub(super) async fn collect_session(
    state: &AppState,
    session: &Session,
    access: &str,
) -> anyhow::Result<bool> {
    let Some(token) = find(&state.db, access, "access").await? else {
        return Ok(false);
    };
    if token.void {
        copied(state, &token).await?;
        return Ok(false);
    }
    if token.created_at + ACCESS_SECONDS <= now() {
        return Ok(false);
    }
    sqlx::query("UPDATE app_tokens SET used_at = COALESCE(used_at, ?) WHERE hash = ?")
        .bind(now())
        .bind(hash(access))
        .execute(&state.db)
        .await?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT display_name FROM user_settings WHERE user_id = ?")
            .bind(&token.user_id)
            .fetch_one(&state.db)
            .await?;
    super::begin_session(state, session, &token.user_id, name.as_deref()).await?;
    session.insert(SESSION_KEY, &token.sign_in_id).await?;
    Ok(true)
}

#[derive(Deserialize)]
struct Revoke {
    #[serde(default)]
    token: String,
}

/// `POST /auth/app/revoke` (RFC 7009): the app signs out, with its refresh token. 200 whether there was one or not.
async fn revoke(State(state): State<AppState>, Form(Revoke { token }): Form<Revoke>) -> Response {
    let ended = async {
        if let Some(token) = find(&state.db, &token, "refresh").await? {
            end(&state, &token.user_id, &token.sign_in_id).await?;
        }
        Ok::<(), sqlx::Error>(())
    };
    match ended.await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => failed(e),
    }
}

// ── What belongs to a sign-in, and its end ───────────────────────────────────

/// The app's sign-in a session belongs to; none for a browser's.
pub async fn of_session(session: &Session) -> Option<String> {
    session.get(SESSION_KEY).await.ok().flatten()
}

/// Ends the user's sign-in `id`; whether there was one. Its tokens and notifications go with the row, its open streams
/// now, its sessions when they are used next ([`end_sessions`]).
async fn end(state: &AppState, user_id: &str, id: &str) -> sqlx::Result<bool> {
    let done = sqlx::query("DELETE FROM app_sign_ins WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    state
        .sse_broadcaster
        .send(user_id, SseMessage::AppSignInEnded(id.to_owned()));
    Ok(true)
}

/// Middleware inside the session layer: the session of a sign-in that was ended is none. Notes that the others are used.
pub async fn end_sessions(State(db): State<Db>, request: Request, next: Next) -> Response {
    if let Some(session) = request.extensions().get::<Session>().cloned()
        && !request.uri().path().starts_with("/assets/")
        && let Some(id) = of_session(&session).await
    {
        let used: sqlx::Result<Option<i64>> =
            sqlx::query_scalar("SELECT last_used_at FROM app_sign_ins WHERE id = ?")
                .bind(&id)
                .fetch_optional(&db)
                .await;
        match used {
            Ok(Some(at)) if at + TOUCH_SECONDS < now() => {
                let touched = sqlx::query("UPDATE app_sign_ins SET last_used_at = ? WHERE id = ?")
                    .bind(now())
                    .bind(&id)
                    .execute(&db)
                    .await;
                if let Err(e) = touched {
                    eprintln!("[app sign-in] {e}");
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                if let Err(e) = session.flush().await {
                    return failed(e);
                }
            }
            Err(e) => return failed(e),
        }
    }
    next.run(request).await
}

/// A phone signed in with the app.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AppSignIn {
    pub id: String,
    /// what the phone calls itself; may be empty
    pub device: String,
    /// Unix time
    pub created_at: i64,
    /// Unix time, to the hour
    pub last_used_at: i64,
}

/// The phones the user is signed in on with the app, the last used first (those that Caley signed in itself: a sign-in at
/// the identity provider, `APP_CLIENT_ID`, ends there).
#[utoipa::path(
    get,
    path = "/app-sign-ins",
    responses((status = 200, body = Vec<AppSignIn>), (status = 401, body = ApiError))
)]
async fn list(State(state): State<AppState>, user: CurrentUser) -> Response {
    let rows = sqlx::query_as::<_, AppSignIn>(
        "SELECT id, device, created_at, last_used_at FROM app_sign_ins
         WHERE user_id = ? AND last_used_at > ? ORDER BY last_used_at DESC, id",
    )
    .bind(&user.user_id)
    .bind(now() - UNUSED_SECONDS)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => failed(e),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SignInId {
    id: String,
}

/// Signs a phone out: it reaches nothing any more, from its next request on.
#[utoipa::path(
    delete,
    path = "/app-sign-in",
    params(SignInId),
    responses(
        (status = 204, description = "ended"),
        (status = 401, body = ApiError),
        (status = 404, body = ApiError)
    )
)]
async fn sign_out(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(SignInId { id }): Query<SignInId>,
) -> Response {
    match end(&state, &user.user_id, &id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(ApiError::new("not_found"))).into_response(),
        Err(e) => failed(e),
    }
}

/// This module's routes for the signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(sign_out))
}

/// What the app and the phone's browser use before anyone is signed in (`/auth/` is public, `RequireAuthLayer`).
pub fn open_routes() -> Router<AppState> {
    Router::new()
        .route("/auth/app/.well-known/openid-configuration", get(discovery))
        .route("/auth/app/authorize", get(authorize).post(allow))
        .route("/auth/app/token", post(token))
        .route("/auth/app/revoke", post(revoke))
}

#[cfg(test)]
mod tests;
