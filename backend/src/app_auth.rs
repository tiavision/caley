//! The phone app's sign-in (android/). The app signs in once at the identity provider in the phone's browser, with a
//! public client of its own (`APP_CLIENT_ID`), and asks there for an access token meant for Caley (`APP_RESOURCE`,
//! RFC 8707). A proxy with a sign-in of its own (authward) takes that same token, so one sign-in opens both. Caley
//! exchanges it for an ordinary session ([`sign_in`]): everything after that is what the pages do.
//!
//! The token is checked here (signature against the provider's keys, issuer, audience, client, expiry): an access
//! token, not an ID token, so `openidconnect`'s verifier (which wants the client as the audience) does not fit.

//!
//! Without a client for the app at the provider (no `APP_CLIENT_ID`), Caley signs the app in itself ([`own`]).

pub mod own;

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openidconnect::JsonWebKey;
use openidconnect::core::{CoreJsonWebKey, CoreJsonWebKeySet, CoreJwsSigningAlgorithm};
use serde_json::Value;
use tokio::sync::Mutex;
use tower_sessions::Session;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::ApiError;
use crate::oidc::{AppState, UserIdClaim};
use crate::public_origin::RequestOrigin;

/// How far the provider's clock may be off.
const LEEWAY_SECS: i64 = 60;
/// The provider's keys are read again after this long, or for a key not among them.
const KEYS_MAX_AGE: Duration = Duration::from_secs(3600);
/// At most one read of the keys in this long, whatever tokens are sent.
const KEYS_MIN_AGE: Duration = Duration::from_secs(10);
/// A key set or a userinfo answer is small.
const MAX_ANSWER_BYTES: usize = 1024 * 1024;
/// An access token is a few KB.
const MAX_TOKEN_BYTES: usize = 16 * 1024;

/// The app's sign-in as configured (`APP_CLIENT_ID`, `APP_RESOURCE`, `APP_SCOPES`), with what the provider's
/// discovery said.
pub struct AppAuth {
    pub issuer: String,
    pub client_id: String,
    pub resource: String,
    pub scopes: Vec<String>,
    pub jwks_uri: String,
    pub userinfo_endpoint: Option<String>,
    pub http: reqwest::Client,
    keys: Mutex<Option<(Instant, Arc<CoreJsonWebKeySet>)>>,
}

/// Why a token is no sign-in.
#[derive(Debug, PartialEq)]
enum Refused {
    /// not a JWT, or one without what an access token has
    Malformed,
    Signature,
    Issuer,
    /// not a token for Caley
    Audience,
    /// a token another client of the provider got
    Client,
    Expired,
    /// the provider's keys or userinfo could not be read
    Provider(String),
}

impl AppAuth {
    pub fn new(
        issuer: String,
        client_id: String,
        resource: String,
        scopes: &str,
        jwks_uri: String,
        userinfo_endpoint: Option<String>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            issuer,
            client_id,
            resource,
            scopes: scopes.split_whitespace().map(str::to_owned).collect(),
            jwks_uri,
            userinfo_endpoint,
            http,
            keys: Mutex::new(None),
        }
    }

    /// The claims of a valid access token.
    async fn claims(&self, token: &str) -> Result<Value, Refused> {
        let token = Token::parse(token)?;
        // first what costs nothing: only a token that would do has the keys read
        self.check(&token.claims, chrono::Utc::now().timestamp())?;
        let (keys, fresh) = self.keys(KEYS_MAX_AGE).await?;
        if token.signed_by(&keys) {
            return Ok(token.claims);
        }
        if !fresh {
            // the provider may have a new key since
            let (keys, _) = self.keys(KEYS_MIN_AGE).await?;
            if token.signed_by(&keys) {
                return Ok(token.claims);
            }
        }
        Err(Refused::Signature)
    }

    fn check(&self, claims: &Value, now: i64) -> Result<(), Refused> {
        if claims["iss"].as_str() != Some(self.issuer.as_str()) {
            return Err(Refused::Issuer);
        }
        let aud = &claims["aud"];
        let for_us = aud.as_str() == Some(self.resource.as_str())
            || aud
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(self.resource.as_str())));
        if !for_us {
            return Err(Refused::Audience);
        }
        // RFC 9068 names the client `client_id`, some providers `azp`; a token that names none is refused too
        let client = claims["client_id"].as_str().or(claims["azp"].as_str());
        if client != Some(self.client_id.as_str()) {
            return Err(Refused::Client);
        }
        let exp = claims["exp"].as_f64().ok_or(Refused::Malformed)? as i64;
        let nbf = claims["nbf"].as_f64().unwrap_or(0.0) as i64;
        // (the claims are not checked yet: a number as large as there is must not overflow)
        if now > exp.saturating_add(LEEWAY_SECS) || now + LEEWAY_SECS < nbf {
            return Err(Refused::Expired);
        }
        Ok(())
    }

    /// The provider's keys, read again when older than `max_age`; whether they were read just now.
    async fn keys(&self, max_age: Duration) -> Result<(Arc<CoreJsonWebKeySet>, bool), Refused> {
        let mut kept = self.keys.lock().await;
        if let Some((at, keys)) = kept.as_ref()
            && at.elapsed() < max_age
        {
            return Ok((Arc::clone(keys), false));
        }
        let text = self.get(&self.jwks_uri, None).await?;
        let keys: CoreJsonWebKeySet =
            serde_json::from_str(&text).map_err(|e| Refused::Provider(e.to_string()))?;
        let keys = Arc::new(keys);
        *kept = Some((Instant::now(), Arc::clone(&keys)));
        Ok((keys, true))
    }

    async fn get(&self, url: &str, token: Option<&str>) -> Result<String, Refused> {
        let mut request = self.http.get(url).timeout(Duration::from_secs(15));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let provider = |e: String| Refused::Provider(e);
        let response = request
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| provider(e.to_string()))?;
        crate::public_net::read_text_limited(response, MAX_ANSWER_BYTES)
            .await
            .map_err(|e| provider(e.to_string()))
    }

    /// Who the token is for: the ID by the configured claim (as at the pages' sign-in: that claim and nothing in
    /// its place), the name to show and the verified email.
    async fn person(&self, token: &str, claim: &UserIdClaim) -> Result<Option<Person>, Refused> {
        let claims = self.claims(token).await?;
        let sub = claims["sub"].as_str().filter(|s| !s.trim().is_empty());
        let Some(sub) = sub else {
            return Err(Refused::Malformed);
        };
        // An access token names the user by `sub` alone; the rest is asked for.
        let info = match &self.userinfo_endpoint {
            Some(url) => match self.get(url, Some(token)).await {
                Ok(text) => serde_json::from_str::<Value>(&text)
                    .ok()
                    .filter(|v| v["sub"].as_str() == Some(sub)),
                Err(e) if matches!(claim, UserIdClaim::Sub) => {
                    eprintln!("[app sign-in] userinfo: {e:?}");
                    None
                }
                Err(e) => return Err(e),
            },
            None => None,
        }
        .unwrap_or(Value::Null);
        Ok(person_of(sub, &info, claim))
    }
}

#[derive(Debug, PartialEq)]
struct Person {
    id: String,
    name: Option<String>,
    email: Option<String>,
    /// whether the provider's userinfo was read: without it nothing is known of the name and email
    known: bool,
}

fn person_of(sub: &str, info: &Value, claim: &UserIdClaim) -> Option<Person> {
    let text = |key: &str| {
        info[key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    let email = text("email").filter(|_| info["email_verified"] == Value::Bool(true));
    let id = match claim {
        UserIdClaim::Sub => Some(sub.to_owned()),
        UserIdClaim::PreferredUsername => text("preferred_username"),
        UserIdClaim::Email => email.clone(),
        UserIdClaim::Name => text("name"),
    }?;
    Some(Person {
        id,
        name: text("name").or_else(|| text("preferred_username")),
        email,
        known: !info.is_null(),
    })
}

struct Token {
    claims: Value,
    alg: CoreJwsSigningAlgorithm,
    kid: Option<String>,
    signed: String,
    signature: Vec<u8>,
}

impl Token {
    fn parse(token: &str) -> Result<Self, Refused> {
        if token.len() > MAX_TOKEN_BYTES {
            return Err(Refused::Malformed);
        }
        let parts: Vec<&str> = token.split('.').collect();
        let [head, body, signature] = parts[..] else {
            return Err(Refused::Malformed);
        };
        let bytes = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| Refused::Malformed);
        let json = |part: &str| {
            serde_json::from_slice::<Value>(&bytes(part)?).map_err(|_| Refused::Malformed)
        };
        let header = json(head)?;
        // an access token (RFC 9068), or a JWT that does not say; never another kind (`logout+jwt`)
        if let Some(typ) = header["typ"].as_str() {
            let typ = typ.to_ascii_lowercase();
            if !matches!(typ.as_str(), "at+jwt" | "application/at+jwt" | "jwt") {
                return Err(Refused::Malformed);
            }
        }
        let alg: CoreJwsSigningAlgorithm =
            serde_json::from_value(header["alg"].clone()).map_err(|_| Refused::Malformed)?;
        // only signatures by the provider's private key: no `none`, and no HMAC, whose key would be the public one
        if matches!(
            alg,
            CoreJwsSigningAlgorithm::None
                | CoreJwsSigningAlgorithm::HmacSha256
                | CoreJwsSigningAlgorithm::HmacSha384
                | CoreJwsSigningAlgorithm::HmacSha512
        ) {
            return Err(Refused::Malformed);
        }
        Ok(Self {
            claims: json(body)?,
            alg,
            kid: header["kid"].as_str().map(str::to_owned),
            signed: format!("{head}.{body}"),
            signature: bytes(signature)?,
        })
    }

    fn signed_by(&self, keys: &CoreJsonWebKeySet) -> bool {
        let named = |key: &&CoreJsonWebKey| match &self.kid {
            Some(kid) => key.key_id().is_some_and(|id| id.as_str() == kid),
            None => true,
        };
        keys.keys().iter().filter(named).any(|key| {
            key.verify_signature(&self.alg, self.signed.as_bytes(), &self.signature)
                .is_ok()
        })
    }
}

/// How the phone app signs in here: at `issuer`, as the public client `client_id`, asking for a token for `resource`.
/// The issuer is the identity provider (`APP_CLIENT_ID`), or Caley itself, whose own sign-in the browser then shows.
#[derive(serde::Serialize, ToSchema)]
pub struct AppConfig {
    /// whether the app can sign in (always, but in the demo); the fields below are null otherwise
    pub enabled: bool,
    /// whether this is the demo, which signs in without credentials (`POST /auth/login`)
    pub demo_mode: bool,
    #[schema(required)]
    pub issuer: Option<String>,
    #[schema(required)]
    pub client_id: Option<String>,
    #[schema(required)]
    pub resource: Option<String>,
    /// scopes to ask for besides `openid profile email offline_access` (`APP_SCOPES`)
    pub scopes: Vec<String>,
}

/// Public: what the phone app needs to know before anyone is signed in.
#[utoipa::path(get, path = "/auth/app", responses((status = 200, body = AppConfig)))]
pub async fn config(
    State(state): State<AppState>,
    RequestOrigin(origin): RequestOrigin,
) -> Json<AppConfig> {
    if own::is_on(&state) {
        let origin = own::public_origin(&state, origin);
        return Json(AppConfig {
            enabled: true,
            demo_mode: false,
            issuer: Some(own::issuer(&origin)),
            client_id: Some(own::CLIENT.to_owned()),
            resource: Some(origin),
            scopes: Vec::new(),
        });
    }
    let auth = state.app_auth.as_deref();
    Json(AppConfig {
        enabled: auth.is_some(),
        demo_mode: state.demo_mode,
        issuer: auth.map(|a| a.issuer.clone()),
        client_id: auth.map(|a| a.client_id.clone()),
        resource: auth.map(|a| a.resource.clone()),
        scopes: auth.map(|a| a.scopes.clone()).unwrap_or_default(),
    })
}

/// `POST /auth/app`, `Authorization: Bearer <access token>`: the session becomes the user's the token is for.
/// 204, or 401 `invalid_token` (the app renews the token or signs in again), 502 `provider` (try again later).
pub async fn sign_in(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
) -> Response {
    let refuse =
        |status: StatusCode, error: &str| (status, Json(ApiError::new(error))).into_response();
    if state.app_auth.is_none() && !own::is_on(&state) {
        return refuse(StatusCode::NOT_FOUND, "not_configured");
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    let Some(token) = token else {
        return refuse(StatusCode::UNAUTHORIZED, "invalid_token");
    };
    let Some(auth) = state.app_auth.as_deref() else {
        return match own::collect_session(&state, &session, token).await {
            Ok(true) => StatusCode::NO_CONTENT.into_response(),
            Ok(false) => refuse(StatusCode::UNAUTHORIZED, "invalid_token"),
            Err(e) => {
                eprintln!("[app sign-in] {e:#}");
                refuse(StatusCode::INTERNAL_SERVER_ERROR, "failed")
            }
        };
    };
    let person = match auth.person(token, &state.oidc_user_id_claim).await {
        Ok(Some(person)) => person,
        Ok(None) => {
            eprintln!(
                "[app sign-in] refused: the provider's userinfo has no usable {:?} claim (OIDC_USER_ID_CLAIM)",
                state.oidc_user_id_claim
            );
            return refuse(StatusCode::UNAUTHORIZED, "invalid_token");
        }
        Err(Refused::Provider(e)) => {
            eprintln!("[app sign-in] identity provider: {e}");
            return refuse(StatusCode::BAD_GATEWAY, "provider");
        }
        Err(why) => {
            eprintln!("[app sign-in] token refused: {why:?}");
            return refuse(StatusCode::UNAUTHORIZED, "invalid_token");
        }
    };
    let (name, email) = (person.name.as_deref(), person.email.as_deref());
    // the email others find the user by (wiki.rs) stays as it was when the provider could not be asked
    let kept = if person.known {
        crate::db::set_signed_in(&state.db, &person.id, name, email).await
    } else {
        crate::db::ensure_user(&state.db, &person.id, name).await
    };
    if let Err(e) = kept {
        eprintln!(
            "[app sign-in] could not keep the sign-in of {}: {e}",
            person.id
        );
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "failed");
    }
    if let Err(e) = begin_session(&state, &session, &person.id, person.name.as_deref()).await {
        eprintln!("[app sign-in] {e:#}");
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "failed");
    }
    StatusCode::NO_CONTENT.into_response()
}

/// The session becomes `user_id`'s.
async fn begin_session(
    state: &AppState,
    session: &Session,
    user_id: &str,
    name: Option<&str>,
) -> anyhow::Result<()> {
    // a new session ID at the change of privilege, against session fixation
    session.cycle_id().await?;
    session.insert("user_id", user_id).await?;
    crate::oidc::new_logout_token(session).await;
    let _ = session
        .insert("display_name", name.unwrap_or(user_id))
        .await;
    state
        .email_sync_manager
        .ensure_tasks_for_user(user_id)
        .await;
    let _ = state.sync_manager.ensure_task_for(user_id);
    Ok(())
}

/// This module's public routes, relative to `/api` (api.rs).
pub fn public_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    const RESOURCE: &str = "https://caley.example/api";

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_slice(&[seed; 32]).unwrap()
    }

    fn jwk(key: &SigningKey, kid: &str) -> Value {
        let point = key.verifying_key().to_sec1_point(false);
        json!({
            "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": kid,
            "x": URL_SAFE_NO_PAD.encode(point.x().unwrap()), "y": URL_SAFE_NO_PAD.encode(point.y().unwrap()),
        })
    }

    fn token(key: &SigningKey, header: Value, claims: &Value) -> String {
        let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let signed = format!("{}.{}", part(&header), part(claims));
        let signature: Signature = key.sign(signed.as_bytes());
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    fn header(kid: &str) -> Value {
        json!({"alg": "ES256", "typ": "at+jwt", "kid": kid})
    }

    /// An identity provider with one key (`kid` "k1", seed 1) and Ann's userinfo; how often its keys were read.
    async fn provider() -> (AppAuth, Arc<AtomicUsize>) {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&reads);
        let app = Router::new()
            .route(
                "/jwks",
                get(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { Json(json!({"keys": [jwk(&key(1), "k1")]})) }
                }),
            )
            .route(
                "/userinfo",
                get(|| async {
                    Json(json!({"sub": "u-ann", "name": "Ann", "email": "Ann@idp.example", "email_verified": true}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let _ = rustls::crypto::ring::default_provider().install_default();
        let auth = AppAuth::new(
            "https://idp.example".into(),
            "caley-app".into(),
            RESOURCE.into(),
            "caley:use",
            format!("{base}/jwks"),
            Some(format!("{base}/userinfo")),
            crate::oidc_tokens::provider_http_client().unwrap(),
        );
        (auth, reads)
    }

    fn claims() -> Value {
        json!({
            "iss": "https://idp.example", "sub": "u-ann", "aud": [RESOURCE, "https://idp.example"],
            "client_id": "caley-app", "exp": chrono::Utc::now().timestamp() + 600,
        })
    }

    #[tokio::test]
    async fn only_a_token_for_this_app_and_caley_counts() {
        let (auth, reads) = provider().await;
        let good = token(&key(1), header("k1"), &claims());
        assert_eq!(auth.claims(&good).await.unwrap()["sub"], "u-ann");
        let with = |name: &str, value: Value| {
            let mut c = claims();
            c[name] = value;
            token(&key(1), header("k1"), &c)
        };
        let past = chrono::Utc::now().timestamp() - 120;
        for (bad, why) in [
            (with("iss", json!("https://other.example")), Refused::Issuer),
            (
                with("aud", json!("https://photos.example")),
                Refused::Audience,
            ),
            // an ID token of the pages' own client: its audience is the client
            (with("aud", json!("caley-app")), Refused::Audience),
            (with("client_id", json!("another-app")), Refused::Client),
            (with("client_id", Value::Null), Refused::Client),
            (with("exp", json!(past)), Refused::Expired),
            (with("exp", Value::Null), Refused::Malformed),
            (with("nbf", json!(past + 1000)), Refused::Expired),
            ("a.b".into(), Refused::Malformed),
            ("x".repeat(MAX_TOKEN_BYTES + 1), Refused::Malformed),
        ] {
            assert_eq!(auth.claims(&bad).await.unwrap_err(), why, "{bad}");
        }
        // signed by somebody else, or changed after it was signed
        let forged = token(&key(2), header("k1"), &claims());
        assert_eq!(auth.claims(&forged).await.unwrap_err(), Refused::Signature);
        // (an expiry as far off as a number goes, read before the signature is checked, does not overflow)
        let mut endless = claims();
        endless["exp"] = json!(1e300);
        let forged = token(&key(2), header("k1"), &endless);
        assert_eq!(auth.claims(&forged).await.unwrap_err(), Refused::Signature);
        let unsigned = {
            let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
            format!("{}.{}.", part(json!({"alg": "none"})), part(claims()))
        };
        assert_eq!(
            auth.claims(&unsigned).await.unwrap_err(),
            Refused::Malformed
        );
        for head in [
            json!({"alg": "HS256", "kid": "k1"}),
            json!({"alg": "ES256", "kid": "k1", "typ": "logout+jwt"}),
        ] {
            let t = token(&key(1), head, &claims());
            assert_eq!(auth.claims(&t).await.unwrap_err(), Refused::Malformed);
        }
        // tokens with unknown keys do not make Caley ask the provider each time
        for _ in 0..20 {
            let t = token(&key(3), header("k3"), &claims());
            assert_eq!(auth.claims(&t).await.unwrap_err(), Refused::Signature);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_user_is_the_configured_claim_or_nobody() {
        let (auth, _) = provider().await;
        let t = token(&key(1), header("k1"), &claims());
        let id = async |claim| auth.person(&t, &claim).await.unwrap().map(|p| p.id);
        assert_eq!(id(UserIdClaim::Sub).await.as_deref(), Some("u-ann"));
        assert_eq!(
            id(UserIdClaim::Email).await.as_deref(),
            Some("Ann@idp.example")
        );
        assert_eq!(id(UserIdClaim::PreferredUsername).await, None);
        // the userinfo of somebody else is not used
        let mut other = claims();
        other["sub"] = json!("u-bob");
        let bob = auth
            .person(&token(&key(1), header("k1"), &other), &UserIdClaim::Sub)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (bob.id.as_str(), bob.name, bob.email, bob.known),
            ("u-bob", None, None, false)
        );
        let info = json!({"email": "a@b.example", "email_verified": false});
        assert_eq!(person_of("u", &info, &UserIdClaim::Email), None);
    }

    #[tokio::test]
    async fn the_token_becomes_a_session() {
        let (auth, _) = provider().await;
        let mut state = crate::jmap::api_tests::app_state().await;
        let store = crate::session_store::SqliteStore::new(state.db.clone());
        store.migrate().await.unwrap();
        let call = async |state: &AppState, bearer: Option<String>| {
            let app = Router::new()
                .route("/auth/app", post(sign_in))
                .route("/api/auth/app", get(config))
                .route(
                    "/me",
                    get(|user: crate::oidc::CurrentUser| async move { user.user_id }),
                )
                .with_state(state.clone())
                .layer(tower_sessions::SessionManagerLayer::new(store.clone()).with_secure(false));
            let mut request = Request::post("/auth/app");
            if let Some(b) = bearer {
                request = request.header("authorization", b);
            }
            let answer = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = answer.status();
            let Some(cookie) = answer.headers().get("set-cookie") else {
                return (status, String::new());
            };
            let cookie = cookie
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned();
            let me = Request::get("/me")
                .header("cookie", cookie)
                .body(Body::empty());
            let me = app.oneshot(me.unwrap()).await.unwrap();
            let body = axum::body::to_bytes(me.into_body(), 1000).await.unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        };
        let good = format!("Bearer {}", token(&key(1), header("k1"), &claims()));
        // a provider's token means nothing where Caley signs the app in itself
        assert_eq!(
            call(&state, Some(good.clone())).await.0,
            StatusCode::UNAUTHORIZED
        );
        state.app_auth = Some(Arc::new(auth));
        assert_eq!(
            call(&state, Some(good)).await,
            (StatusCode::NO_CONTENT, "u-ann".to_owned())
        );
        let found = crate::db::user_by_verified_email(&state.db, "ann@idp.example").await;
        assert_eq!(found.unwrap(), Some(("u-ann".into(), Some("Ann".into()))));
        let forged = format!("Bearer {}", token(&key(2), header("k1"), &claims()));
        for bad in [None, Some("Basic YTpi".into()), Some(forged)] {
            assert_eq!(
                call(&state, bad).await,
                (StatusCode::UNAUTHORIZED, String::new())
            );
        }
    }
}
