use crate::db;
use crate::email_sync::EmailSyncManager;
use crate::landing;
use crate::public_origin::RequestOrigin;
use crate::search::SearchMode;
use axum::{
    body::Body,
    extract::{FromRequestParts, Query, State},
    http::{Method, Request, StatusCode, request::Parts},
    response::{IntoResponse, Json, Redirect, Response},
};
use clap::ValueEnum;
use futures_util::future::BoxFuture;
use openidconnect::core::{CoreAuthenticationFlow, CoreClient};
use openidconnect::{
    AuthorizationCode, CsrfToken, EndSessionUrl, EndpointMaybeSet, EndpointNotSet, EndpointSet,
    LogoutRequest, Nonce, OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier,
    PostLogoutRedirectUrl, RedirectUrl, Scope, TokenResponse,
};
use serde_json::json;
use std::{
    borrow::Cow,
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    task::{Context, Poll},
};
use tower::{Layer, Service};
use tower_sessions::Session;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use webauthn_rs::Webauthn;

/// The concrete CoreClient type produced by `from_provider_metadata` after discovery.
/// HasAuthUrl=Set (authorization_endpoint always present in discovery),
/// HasTokenUrl=MaybeSet, HasUserInfoUrl=MaybeSet (both optional in discovery).
pub type OidcCoreClient = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

pub struct OidcProvider {
    pub client: OidcCoreClient,
    pub end_session_endpoint: Option<EndSessionUrl>,
    pub http_client: OidcHttpClient,
}

/// Adapter so `openidconnect` (which bundles reqwest 0.12) can use our reqwest 0.13 client.
pub struct OidcHttpClient(pub reqwest::Client);

impl<'c> openidconnect::AsyncHttpClient<'c> for OidcHttpClient {
    type Error = openidconnect::HttpClientError<reqwest::Error>;
    type Future = BoxFuture<'c, Result<openidconnect::HttpResponse, Self::Error>>;

    fn call(&'c self, request: openidconnect::HttpRequest) -> Self::Future {
        Box::pin(async move {
            let response = self
                .0
                .execute(request.try_into().map_err(Box::new)?)
                .await
                .map_err(Box::new)?;
            let mut builder = openidconnect::http::Response::builder()
                .status(response.status())
                .version(response.version());
            for (name, value) in response.headers() {
                builder = builder.header(name, value);
            }
            builder
                .body(response.bytes().await.map_err(Box::new)?.to_vec())
                .map_err(openidconnect::HttpClientError::Http)
        })
    }
}

#[derive(Clone, Debug, ValueEnum)]
pub enum UserIdClaim {
    Sub,
    PreferredUsername,
    Email,
    Name,
}

#[derive(Clone)]
pub struct AppState {
    pub db: db::Db,
    pub do_oidc_logout: bool,
    pub oidc_user_id_claim: UserIdClaim,
    pub encryption_key: [u8; 32],
    pub sync_manager: Arc<crate::sync::SyncManager>,
    pub email_sync_manager: Arc<EmailSyncManager>,
    pub sse_broadcaster: Arc<crate::sse::SseBroadcaster>,
    /// Web Push to the user's devices (notifications.rs)
    pub notifier: Arc<crate::notifications::Notifier>,
    pub oidc_enabled: bool,
    pub search_mode: SearchMode,
    pub map_url: String,
    /// the largest file of a wiki page, in MB (`WIKI_MAX_FILE_MB`)
    pub wiki_max_file_mb: u64,
    pub data_dir: PathBuf,
    pub webauthn: Arc<Webauthn>,
    pub demo_mode: bool,
    /// a public demo (`DEMO_PUBLIC`): each visitor's own copy (demo/sandboxes.rs)
    pub sandboxes: Option<Arc<crate::demo::sandboxes::Sandboxes>>,
    pub oidc_provider: Option<Arc<OidcProvider>>,
    /// the phone app's sign-in (app_auth.rs), when it is configured
    pub app_auth: Option<Arc<crate::app_auth::AppAuth>>,
    pub origin: Arc<crate::public_origin::OriginConfig>,
    /// the tokens of the users' OIDC sign-ins (JMAP accounts that sign in with them)
    pub oidc_tokens: Arc<crate::oidc_tokens::OidcTokens>,
    /// scopes asked for besides `openid profile email` (`OIDC_SCOPES`)
    pub oidc_scopes: Vec<String>,
    /// the personal wikis (wiki.rs)
    pub wiki: hazel_cms::Cms,
    /// which wiki pages link to what else is in Caley (wiki/links.rs)
    pub wiki_links: Arc<crate::wiki::links::Links>,
    /// the pages of encrypted wikis that people edit now (wiki/sealed/live.rs)
    pub sealed_live: Arc<crate::wiki::sealed::live::Live>,
    /// draws the wiki's D2 diagrams (diagrams.rs)
    pub diagrams: Arc<crate::diagrams::Diagrams>,
    /// the moves of mails that can still be undone (email/undo.rs)
    pub undos: Arc<crate::email::undo::Undos>,
    /// the AI agents connected over MCP (agents/)
    pub agents: Arc<crate::agents::Agents>,
    /// what visitors with a file's link have under way (storage.rs)
    pub visitors: Arc<crate::storage::Visitors>,
}

pub struct CurrentUser {
    pub user_id: String,
    pub display_name: Option<String>,
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(session) = parts.extensions.get::<Session>().cloned() {
            if let Some(user_id) = session.get::<String>("user_id").await.ok().flatten() {
                let display_name = session.get::<String>("display_name").await.ok().flatten();
                return Ok(CurrentUser {
                    user_id,
                    display_name,
                });
            }
        }
        Err((StatusCode::UNAUTHORIZED, "Unauthorized").into_response())
    }
}

impl UserIdClaim {
    /// A warning for a claim that is only as safe as the identity provider makes it: the user ID decides
    /// whose data a sign-in reaches, so a claim users can set themselves lets one become another.
    pub fn warning(&self) -> Option<&'static str> {
        match self {
            UserIdClaim::Sub => None,
            UserIdClaim::Email => Some(
                "OIDC_USER_ID_CLAIM=email: a sign-in is refused unless the ID token says email_verified",
            ),
            UserIdClaim::PreferredUsername => Some(
                "OIDC_USER_ID_CLAIM=preferred-username identifies users by a name: safe only if the identity \
                 provider keeps it unique and users cannot change it",
            ),
            UserIdClaim::Name => Some(
                "OIDC_USER_ID_CLAIM=name identifies users by their display name, which users can usually \
                 change: anyone who takes another user's name signs in as them. Use sub",
            ),
        }
    }
}

/// The user ID of a sign-in: the configured claim, and nothing in its place. Without the claim (or with an
/// email the provider has not verified) there is no ID: falling back to `sub` would let one user's `sub`
/// be another's email or name.
pub fn extract_user_id(
    claims: &openidconnect::IdTokenClaims<
        openidconnect::EmptyAdditionalClaims,
        openidconnect::core::CoreGenderClaim,
    >,
    claim: &UserIdClaim,
) -> Option<String> {
    let id = match claim {
        UserIdClaim::Sub => Some(claims.subject().as_str().to_owned()),
        UserIdClaim::PreferredUsername => {
            claims.preferred_username().map(|u| u.as_str().to_owned())
        }
        UserIdClaim::Email => verified_email(claims),
        UserIdClaim::Name => claims
            .name()
            .and_then(|n| n.get(None))
            .map(|s| s.as_str().to_owned()),
    };
    id.filter(|id| !id.trim().is_empty())
}

/// The ID token's email address, if the provider says that it has verified it.
fn verified_email(
    claims: &openidconnect::IdTokenClaims<
        openidconnect::EmptyAdditionalClaims,
        openidconnect::core::CoreGenderClaim,
    >,
) -> Option<String> {
    claims
        .email()
        .filter(|_| claims.email_verified() == Some(true))
        .map(|e| e.as_str().to_owned())
        .filter(|e| !e.trim().is_empty())
}

/// The signed-in user (an OIDC or a demo session alike).
#[derive(serde::Serialize, ToSchema)]
pub struct User {
    /// says whether two sign-ins are the same person's, which a name does not; a hash, nothing to show
    pub id: String,
    /// the name to show; the user ID when there is none
    pub display_name: String,
    /// whether a CalDAV account is set up
    pub has_settings: bool,
    /// the same as `has_settings`
    pub has_caldav: bool,
    pub oidc_enabled: bool,
    /// the map URL template for locations, `{q}` the query (`MAP_URL`)
    pub map_url: String,
    /// the largest file a wiki page can have, in MB (`WIKI_MAX_FILE_MB`)
    pub wiki_max_file_mb: u64,
    /// the language whose word forms the search knows (`SEARCH_MODE`), in lower case; null for the modes without one
    #[schema(required)]
    pub search_language: Option<String>,
    /// whether the user's OIDC sign-in is kept for mail accounts that sign in with it (JMAP)
    pub oidc_signed_in: bool,
    /// whether the mail lists are shown as conversations (the user's setting, `PUT /email/conversations`)
    pub group_mails: bool,
    /// the session's logout token: `GET /logout?t=<token>` ends the session, nothing else does
    pub logout_token: String,
}

/// What the login page offers.
#[derive(serde::Serialize, ToSchema)]
pub struct AuthConfig {
    /// whether OIDC sign-in is configured
    pub oidc_enabled: bool,
    /// whether this is the demo (`DEMO_MODE`): it signs in without credentials, `POST /auth/login`
    pub demo_mode: bool,
    /// a public demo (`DEMO_PUBLIC`): how many hours a visitor's own copy is kept; null for any other instance
    #[schema(required)]
    pub demo_hours: Option<i64>,
}

/// The user ID as the apps get it (`User.id`): the same at every sign-in, another for every person.
fn opaque_id(user_id: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let hash = sha2::Sha256::digest(format!("caley user\0{user_id}"));
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&hash[..16])
}

/// The signed-in user; starts the user's sync task.
#[utoipa::path(
    get,
    path = "/user",
    responses((status = 200, body = User), (status = 401, body = crate::api::ApiError))
)]
pub async fn user_info(
    State(state): State<AppState>,
    user: CurrentUser,
    session: Session,
) -> impl IntoResponse {
    let logout_token = logout_token(&session).await;
    let display_name = user.display_name.unwrap_or_else(|| user.user_id.clone());

    let has_settings = db::get_settings(&state.db, &user.user_id, &state.encryption_key)
        .await
        .ok()
        .flatten()
        .is_some();

    let _ = state.sync_manager.ensure_task_for(&user.user_id);
    let oidc_signed_in = state.oidc_enabled && state.oidc_tokens.has(&user.user_id).await;

    let group_mails = db::groups_mails(&state.db, &user.user_id)
        .await
        .unwrap_or(true);

    Json(User {
        group_mails,
        id: opaque_id(&user.user_id),
        oidc_signed_in,
        display_name,
        has_settings,
        has_caldav: has_settings,
        oidc_enabled: state.oidc_enabled,
        map_url: state.map_url,
        wiki_max_file_mb: state.wiki_max_file_mb,
        search_language: state.search_mode.language(),
        logout_token,
    })
}

/// Public endpoint so the login page can decide what to offer: OIDC, the demo's sign-in.
#[utoipa::path(get, path = "/auth/config", responses((status = 200, body = AuthConfig)))]
pub async fn auth_config(State(state): State<AppState>) -> impl IntoResponse {
    Json(AuthConfig {
        oidc_enabled: state.oidc_enabled,
        demo_mode: state.demo_mode,
        demo_hours: state
            .sandboxes
            .as_ref()
            .map(|_| crate::demo::sandboxes::KEPT_HOURS),
    })
}

/// Whether a request comes from the app itself or from the user (the address bar, a bookmark): what
/// `Sec-Fetch-Site` says, `same-origin` or `none`. A browser that does not send the header is let through.
fn from_this_site(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .is_none_or(|v| v == "same-origin" || v == "none")
}

const LOGOUT_TOKEN: &str = "logout_token";

/// The session's logout token (32 random bytes, base64url), made on first need and kept in the session: what
/// `GET /logout` must be given. A link in a mail is on the app's own page (same-origin), so only a secret the
/// app's pages know tells the app's logout link from a mail's.
pub async fn logout_token(session: &Session) -> String {
    if let Some(token) = session.get::<String>(LOGOUT_TOKEN).await.ok().flatten() {
        return token;
    }
    use base64::Engine;
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    if let Err(e) = session.insert(LOGOUT_TOKEN, &token).await {
        eprintln!("[auth] logout token not kept: {e}");
    }
    token
}

/// A new logout token for a sign-in: none made before it counts.
pub async fn new_logout_token(session: &Session) {
    let _ = session.remove::<String>(LOGOUT_TOKEN).await;
    logout_token(session).await;
}

/// Whether `given` is the session's logout token, compared in constant time.
fn is_logout_token(kept: Option<&str>, given: Option<&str>) -> bool {
    let (Some(kept), Some(given)) = (kept, given) else {
        return false;
    };
    let (kept, given) = (kept.as_bytes(), given.as_bytes());
    !kept.is_empty()
        && kept.len() == given.len()
        && kept
            .iter()
            .zip(given)
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

#[derive(serde::Deserialize)]
pub struct LogoutQuery {
    t: Option<String>,
}

/// Unified logout. For OIDC sessions, performs RP-initiated logout using the
/// end_session_endpoint from discovery. Other sessions (the demo's) just get a flush.
pub async fn logout_handler(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    session: Session,
    headers: axum::http::HeaderMap,
    Query(query): Query<LogoutQuery>,
) -> Response {
    // A GET that ends the session: not for another site to send someone to (the session cookie is
    // SameSite=Lax, which a link or redirect from elsewhere still carries), nor for a link in a mail, which is on
    // the app's own page: only with the session's logout token, which the app's pages have from /api/user.
    let kept = session.get::<String>(LOGOUT_TOKEN).await.ok().flatten();
    if !from_this_site(&headers) || !is_logout_token(kept.as_deref(), query.t.as_deref()) {
        return Redirect::to("/").into_response();
    }
    let is_oidc = session
        .get::<bool>("oidc_session")
        .await
        .ok()
        .flatten()
        .unwrap_or(false);
    let id_token_hint = session.get::<String>("id_token_hint").await.ok().flatten();
    session.flush().await.ok();

    if is_oidc && state.do_oidc_logout {
        if let Some(provider) = &state.oidc_provider {
            if let Some(end_session_endpoint) = &provider.end_session_endpoint {
                let post_logout = format!("{origin}/");
                let redirect_uri = PostLogoutRedirectUrl::new(post_logout)
                    .unwrap_or_else(|_| PostLogoutRedirectUrl::new("/".to_owned()).unwrap());
                let mut url = LogoutRequest::from(end_session_endpoint.clone())
                    .set_post_logout_redirect_uri(redirect_uri)
                    .http_get_url();
                // id_token_hint is stored as a raw JWT string; append it directly.
                if let Some(hint) = id_token_hint {
                    url.query_pairs_mut().append_pair("id_token_hint", &hint);
                }
                return Redirect::to(url.as_str()).into_response();
            }
        }
    }
    Redirect::to("/").into_response()
}

/// Handles both legs of the OIDC authorization code flow at `GET /auth/oidc`.
///
/// - Error leg: IdP rejected a `prompt=none` silent auth attempt → show login page.
/// - Initiate leg: no `code` param → generate PKCE/state, redirect to IdP.
/// - Callback leg: `code` + `state` present → exchange code, verify token, write session.
pub async fn oidc_handler(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
    session: Session,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    // Error leg: IdP returned an error (e.g. prompt=none with no active session).
    if params.contains_key("error") {
        return Redirect::to("/").into_response();
    }

    let provider = match &state.oidc_provider {
        Some(p) => Arc::clone(p),
        None => return Redirect::to("/").into_response(),
    };

    if let Some(code) = params.get("code").cloned() {
        // Callback leg.
        let csrf_token: CsrfToken = match session.get("oidc_csrf").await.ok().flatten() {
            Some(t) => t,
            None => return Redirect::to("/").into_response(),
        };
        let nonce: Nonce = match session.get("oidc_nonce").await.ok().flatten() {
            Some(n) => n,
            None => return Redirect::to("/").into_response(),
        };
        let pkce_verifier: PkceCodeVerifier =
            match session.get("oidc_pkce_verifier").await.ok().flatten() {
                Some(v) => v,
                None => return Redirect::to("/").into_response(),
            };
        // the redirect URI of the authorization request (the token request must repeat it)
        let redirect_uri: Option<RedirectUrl> =
            session.get("oidc_redirect_uri").await.ok().flatten();

        // Remove one-time-use keys before making any network calls.
        session.remove_value("oidc_csrf").await.ok();
        session.remove_value("oidc_nonce").await.ok();
        session.remove_value("oidc_pkce_verifier").await.ok();
        session.remove_value("oidc_redirect_uri").await.ok();

        // Validate state parameter to prevent CSRF.
        if params.get("state").map(|s| s.as_str()) != Some(csrf_token.secret()) {
            return Redirect::to("/").into_response();
        }

        let code_req = match provider.client.exchange_code(AuthorizationCode::new(code)) {
            Ok(req) => match &redirect_uri {
                Some(uri) => req.set_redirect_uri(Cow::Borrowed(uri)),
                None => req,
            }
            .set_pkce_verifier(pkce_verifier),
            Err(e) => {
                eprintln!("OIDC token endpoint not available: {e}");
                return Redirect::to("/").into_response();
            }
        };
        let token_response = match code_req.request_async(&provider.http_client).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("OIDC token request failed: {e}");
                return Redirect::to("/").into_response();
            }
        };

        let id_token = match token_response.id_token() {
            Some(t) => t,
            None => {
                eprintln!("OIDC response missing ID token");
                return Redirect::to("/").into_response();
            }
        };

        let verifier = provider.client.id_token_verifier();
        let claims = match id_token.claims(&verifier, &nonce) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("OIDC claims verification failed: {e}");
                return Redirect::to("/").into_response();
            }
        };

        let id_token_hint = id_token.to_string();

        let Some(user_id) = extract_user_id(claims, &state.oidc_user_id_claim) else {
            eprintln!(
                "OIDC sign-in refused: the ID token has no usable {:?} claim (OIDC_USER_ID_CLAIM; an \
                 email must be email_verified)",
                state.oidc_user_id_claim
            );
            return Redirect::to("/").into_response();
        };
        let display_name = claims
            .name()
            .and_then(|n| n.get(None))
            .map(|s| s.as_str().to_owned())
            .or_else(|| claims.preferred_username().map(|u| u.as_str().to_owned()))
            .or_else(|| Some(claims.subject().as_str().to_owned()));

        // the address others find them by, to share a wiki space with them (wiki.rs)
        let email = verified_email(claims);
        if let Err(e) = db::set_signed_in(
            &state.db,
            &user_id,
            display_name.as_deref(),
            email.as_deref(),
        )
        .await
        {
            eprintln!("could not keep the sign-in of OIDC user {user_id}: {e}");
        }

        if let Err(e) = session.cycle_id().await {
            eprintln!("session cycle_id failed: {e}");
        }
        session.insert("user_id", &user_id).await.ok();
        new_logout_token(&session).await;
        if let Some(ref dn) = display_name {
            session.insert("display_name", dn).await.ok();
        }
        session.insert("oidc_session", true).await.ok();
        session.insert("id_token_hint", &id_token_hint).await.ok();

        // kept for the user's JMAP accounts that sign in with OIDC (oidc_tokens.rs)
        if let Err(e) = state
            .oidc_tokens
            .store(
                &user_id,
                token_response.access_token().secret(),
                token_response.refresh_token().map(|t| t.secret().as_str()),
                token_response.expires_in(),
            )
            .await
        {
            eprintln!("storing the OIDC tokens of {user_id} failed: {e}");
        }
        state
            .email_sync_manager
            .ensure_tasks_for_user(&user_id)
            .await;

        let _ = state.sync_manager.ensure_task_for(&user_id);

        // the page wanted before the sign-in, else the last one used (landing.rs)
        return Redirect::to(&crate::landing::take(&session, "").await).into_response();
    }

    // Initiate leg: generate PKCE + state and redirect to IdP.
    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
    // back to the origin the sign-in started from (public_origin.rs), which must be registered at the IdP
    let redirect_uri = match RedirectUrl::new(format!("{origin}/auth/oidc")) {
        Ok(uri) => uri,
        Err(e) => {
            eprintln!("OIDC redirect URI invalid: {e}");
            return Redirect::to("/").into_response();
        }
    };

    let mut auth_req = provider
        .client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("profile".to_owned()))
        .add_scope(Scope::new("email".to_owned()))
        .add_scopes(state.oidc_scopes.iter().cloned().map(Scope::new))
        .set_pkce_challenge(pkce_challenge)
        .set_redirect_uri(Cow::Borrowed(&redirect_uri));

    // Silent re-auth: RequireAuthLayer appends ?auto=1 for unauthenticated page requests
    // when OIDC is enabled. If the IdP has an active session it redirects back immediately;
    // if not, it responds with error=login_required which we handle in the error leg above.
    if params.get("auto").map(|v| v == "1").unwrap_or(false) {
        auth_req = auth_req.add_extra_param("prompt", "none");
    }

    let (auth_url, csrf_token, nonce) = auth_req.url();

    session.insert("oidc_csrf", &csrf_token).await.ok();
    session.insert("oidc_nonce", &nonce).await.ok();
    session
        .insert("oidc_pkce_verifier", &pkce_verifier)
        .await
        .ok();
    session
        .insert("oidc_redirect_uri", &redirect_uri)
        .await
        .ok();

    Redirect::to(auth_url.as_str()).into_response()
}

#[derive(Clone)]
pub struct RequireAuthLayer {
    pub oidc_enabled: bool,
}

impl<S> Layer<S> for RequireAuthLayer {
    type Service = RequireAuthService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireAuthService {
            inner,
            oidc_enabled: self.oidc_enabled,
        }
    }
}

#[derive(Clone)]
pub struct RequireAuthService<S> {
    inner: S,
    oidc_enabled: bool,
}

impl<S> Service<Request<Body>> for RequireAuthService<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let inner = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, inner);
        let oidc_enabled = self.oidc_enabled;

        let path = request.uri().path().to_string();
        // Always-public paths: auth endpoints and static assets referenced before authentication,
        // such as the web app manifest and icons. (The login page, `/` or `/de/`, is public too: below.)
        let is_static = is_public_static_asset(&path);
        if path.starts_with("/auth/")
            || path == "/logout"
            || path == "/api/auth/config"
            || crate::wiki::open_to_visitors(request.method(), &path)
            || landing::is_public_page(&path)
            || is_static
        {
            return Box::pin(async move { inner.call(request).await });
        }

        let session = request.extensions().get::<Session>().cloned();
        Box::pin(async move {
            let authenticated = match &session {
                Some(s) => s.get::<String>("user_id").await.ok().flatten().is_some(),
                None => false,
            };
            // The login page: signed in, a redirect to the page wanted or last used (landing.rs), so
            // the login page is never painted on the way; signed out, the page, keeping `?next=`.
            if landing::is_login_page(&path) {
                if let (Some(s), true) = (&session, request.method() == Method::GET) {
                    let next = landing::next_param(request.uri().query());
                    if authenticated {
                        if let Some(next) = next {
                            landing::remember_next(s, &next).await;
                        }
                        let to = landing::take(s, landing::locale_prefix(&path)).await;
                        return Ok(Redirect::to(&to).into_response());
                    }
                    if let Some(next) = next {
                        landing::remember_next(s, &next).await;
                    }
                }
                return inner.call(request).await;
            }
            if authenticated {
                if let Some(s) = &session {
                    landing::record(s, request.method(), request.headers(), &path).await;
                }
                return inner.call(request).await;
            }
            if path.starts_with("/api/") || path.starts_with("/wiki-api/") {
                return Ok((
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error": "Unauthorized"})),
                )
                    .into_response());
            }
            // A page, signed out: keep it for after the sign-in.
            let wanted = match request.uri().query() {
                Some(q) => format!("{path}?{q}"),
                None => path.clone(),
            };
            // Silent re-auth: if OIDC is enabled, redirect to the OIDC handler with
            // prompt=none so users who are still logged into the IdP are re-authenticated
            // without seeing the login page. The IdP returns error=login_required if no
            // session exists, and oidc_handler falls back to showing the login page.
            if oidc_enabled {
                if let Some(s) = &session {
                    landing::remember_next(s, &wanted).await;
                }
                return Ok(Redirect::temporary("/auth/oidc?auto=1").into_response());
            }
            // the login page in the language of the page asked for (`/de/mail/` → `/de/`)
            let login = format!("{}/", landing::locale_prefix(&path));
            if !landing::valid_next(&wanted) {
                return Ok(Redirect::temporary(&login).into_response());
            }
            let to: String =
                url::form_urlencoded::Serializer::for_suffix(format!("{login}?"), login.len() + 1)
                    .append_pair("next", &wanted)
                    .finish();
            Ok(Redirect::temporary(&to).into_response())
        })
    }
}

fn is_public_static_asset(path: &str) -> bool {
    path.starts_with("/assets/")
        || path.starts_with("/icons/")
        || matches!(
            path,
            "/site.webmanifest"
                | "/favicon.ico"
                | "/favicon.png"
                | "/caley-favicon.png"
                | "/caley-logo.png"
                | "/apple-touch-icon.png"
        )
}

/// This module's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(user_info))
}

/// This module's public routes, relative to `/api` (api.rs).
pub fn public_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(auth_config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use openidconnect::core::CoreIdTokenClaims;

    fn claims(extra: serde_json::Value) -> CoreIdTokenClaims {
        let mut claims = json!({
            "iss": "https://idp.example", "sub": "u-1", "aud": ["caley"], "exp": 4102444800u64, "iat": 1700000000,
        });
        claims
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(claims).unwrap()
    }

    #[test]
    fn the_id_the_apps_get_is_the_persons_and_does_not_say_the_user_id() {
        assert_eq!(opaque_id("u-1"), opaque_id("u-1"));
        assert_ne!(opaque_id("u-1"), opaque_id("u-2"));
        assert!(!opaque_id("ann@example.org").contains("ann"));
    }

    #[test]
    fn the_user_id_is_the_configured_claim_or_none() {
        let id = |extra, claim| extract_user_id(&claims(extra), &claim);
        assert_eq!(id(json!({}), UserIdClaim::Sub).as_deref(), Some("u-1"));
        // an email counts only when the provider has verified it
        let email = json!({"email": "a@example.org"});
        assert_eq!(id(email, UserIdClaim::Email), None);
        let unverified = json!({"email": "a@example.org", "email_verified": false});
        assert_eq!(id(unverified, UserIdClaim::Email), None);
        let verified = json!({"email": "a@example.org", "email_verified": true});
        assert_eq!(
            id(verified, UserIdClaim::Email).as_deref(),
            Some("a@example.org")
        );
        // a missing claim is no ID: never the `sub` in its place
        assert_eq!(id(json!({}), UserIdClaim::Email), None);
        assert_eq!(id(json!({}), UserIdClaim::PreferredUsername), None);
        assert_eq!(id(json!({}), UserIdClaim::Name), None);
        assert_eq!(id(json!({"name": "  "}), UserIdClaim::Name), None);
        assert_eq!(
            id(
                json!({"preferred_username": "ann"}),
                UserIdClaim::PreferredUsername
            )
            .as_deref(),
            Some("ann")
        );
        assert!(UserIdClaim::Sub.warning().is_none());
        assert!(UserIdClaim::Name.warning().is_some());
    }

    #[test]
    fn logout_is_for_the_app_and_the_user() {
        let from = |site: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(site) = site {
                h.insert("sec-fetch-site", site.parse().unwrap());
            }
            from_this_site(&h)
        };
        assert!(from(Some("same-origin")) && from(Some("none")) && from(None));
        assert!(!from(Some("cross-site")) && !from(Some("same-site")));
    }

    #[test]
    fn logout_needs_the_sessions_token() {
        assert!(is_logout_token(Some("abc"), Some("abc")));
        assert!(!is_logout_token(Some("abc"), Some("abd")));
        assert!(!is_logout_token(Some("abc"), Some("ab")));
        assert!(!is_logout_token(Some("abc"), None));
        assert!(!is_logout_token(None, Some("abc")));
        assert!(!is_logout_token(None, None));
        assert!(!is_logout_token(Some(""), Some("")));
    }

    #[tokio::test]
    async fn the_logout_token_is_made_once_per_session() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let store = std::sync::Arc::new(crate::session_store::SqliteStore::new(pool));
        store.migrate().await.unwrap();
        let session = Session::new(None, store.clone(), None);
        let token = logout_token(&session).await;
        assert_eq!(token.len(), 43);
        assert_eq!(logout_token(&session).await, token);
        let other = Session::new(None, store, None);
        assert_ne!(logout_token(&other).await, token);
    }
}
