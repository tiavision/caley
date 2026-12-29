//! The whole app as `main` serves it, with an identity provider that knows only the pages' client.

use super::*;
use axum::body::Body;
use tower::ServiceExt;

use crate::jmap::api_tests::{USER, app_state};

const VERIFIER: &str = "a-verifier-of-the-apps-own-making-0123456789";
const HERE: &str = "http://localhost:3000";

struct Phone {
    app: Router,
    state: AppState,
    store: crate::session_store::SqliteStore,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap()
    }
    fn location(&self) -> &str {
        self.headers["location"].to_str().unwrap()
    }
    fn cookie(&self) -> String {
        let cookie = self.headers["set-cookie"].to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }
}

impl Phone {
    async fn new() -> Self {
        Self::with(app_state().await).await
    }

    async fn with(state: AppState) -> Self {
        let store = crate::session_store::SqliteStore::new(state.db.clone());
        store.migrate().await.unwrap();
        let dir = state.data_dir.to_str().unwrap().to_owned();
        let app = crate::app(state.clone(), store.clone(), &dir).unwrap();
        Self { app, state, store }
    }

    async fn send(&self, method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> Answer {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost:3000");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::from(body.to_owned())).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        Answer {
            status,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    async fn form(&self, uri: &str, cookie: Option<&str>, fields: &[(&str, &str)]) -> Answer {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        let mut headers = vec![("content-type", "application/x-www-form-urlencoded")];
        headers.extend(cookie.map(|c| ("cookie", c)));
        self.send("POST", uri, &headers, &body).await
    }

    /// A browser signed in as `USER`: its cookie.
    async fn browser(&self) -> String {
        let session = Session::new(None, std::sync::Arc::new(self.store.clone()), None);
        session.insert("user_id", USER).await.unwrap();
        session.insert("display_name", "Ann <b>").await.unwrap();
        session.save().await.unwrap();
        format!("id={}", session.id().unwrap())
    }

    /// The user allows the app in; the code the app is given.
    async fn code(&self) -> String {
        let answer = self
            .form("/auth/app/authorize", Some(&self.browser().await), &ask())
            .await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        let to = url::Url::parse(answer.location()).unwrap();
        assert_eq!(to.scheme(), "app.caley");
        let of = |key| to.query_pairs().find(|(k, _)| k == key).unwrap().1;
        assert_eq!(of("state"), "s1");
        assert_eq!(of("iss"), format!("{HERE}/auth/app"));
        of("code").into_owned()
    }

    async fn exchange(&self, code: &str, verifier: &str) -> Answer {
        let fields = [
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("code_verifier", verifier),
        ];
        self.form("/auth/app/token", None, &fields).await
    }

    /// The tokens after a whole sign-in: (access, refresh).
    async fn sign_in(&self) -> (String, String) {
        tokens(&self.exchange(&self.code().await, VERIFIER).await)
    }

    async fn renew(&self, refresh: &str) -> Answer {
        let fields = [
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT),
            ("refresh_token", refresh),
        ];
        self.form("/auth/app/token", None, &fields).await
    }

    async fn session(&self, access: &str) -> Answer {
        let bearer = format!("Bearer {access}");
        self.send("POST", "/auth/app", &[("authorization", &bearer)], "")
            .await
    }

    async fn user(&self, cookie: &str) -> StatusCode {
        self.send("GET", "/api/user", &[("cookie", cookie)], "")
            .await
            .status
    }

    async fn phones(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM app_sign_ins")
            .fetch_one(&self.state.db)
            .await
            .unwrap()
    }
}

fn challenge() -> &'static str {
    static CHALLENGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CHALLENGE.get_or_init(|| URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER)))
}

fn ask() -> [(&'static str, &'static str); 7] {
    [
        ("client_id", CLIENT),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("code_challenge", challenge()),
        ("code_challenge_method", "S256"),
        ("state", "s1"),
        ("device", "Pixel \u{202e}9"),
    ]
}

fn ask_with(name: &str, value: &str) -> String {
    let fields = ask().map(|(n, v)| (n, if n == name { value } else { v }));
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish();
    format!("/auth/app/authorize?{query}")
}

fn tokens(answer: &Answer) -> (String, String) {
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.headers["cache-control"], "no-store");
    let of = |name| answer.json()[name].as_str().unwrap().to_owned();
    (of("access_token"), of("refresh_token"))
}

#[tokio::test]
async fn the_app_is_let_in_and_out_again() {
    let phone = Phone::new().await;
    // where to sign in: at Caley, whose addresses the app reads as any provider's
    let config = phone.send("GET", "/api/auth/app", &[], "").await.json();
    assert_eq!(config["enabled"], true);
    assert_eq!(config["issuer"], format!("{HERE}/auth/app"));
    let found = "/auth/app/.well-known/openid-configuration";
    let found = phone.send("GET", found, &[], "").await.json();
    assert_eq!(found["issuer"], config["issuer"]);
    assert_eq!(
        found["authorization_endpoint"],
        format!("{HERE}/auth/app/authorize")
    );

    // signed out, the browser signs in first and comes back to the question
    let page = ask_with("", "");
    let answer = phone.send("GET", &page, &[], "").await;
    assert_eq!(
        (answer.status, answer.location()),
        (StatusCode::SEE_OTHER, "/auth/oidc")
    );
    let id = answer.cookie()[3..].parse().unwrap();
    let session = Session::new(Some(id), std::sync::Arc::new(phone.store.clone()), None);
    assert_eq!(crate::landing::take(&session, "").await, page);

    // the question: nothing is given out by opening it
    let browser = phone.browser().await;
    let german = [("cookie", &*browser), ("accept-language", "de-DE,en;q=0.5")];
    let answer = phone.send("GET", &page, &german, "").await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.body.contains("Erlauben") && answer.body.contains("Ann &lt;b&gt;"));
    let policy = answer.headers["content-security-policy"].to_str().unwrap();
    assert!(policy.contains("frame-ancestors 'none'") && policy.contains("'self' app.caley:"));

    let (access, refresh) = phone.sign_in().await;
    let session = phone.session(&access).await;
    assert_eq!(session.status, StatusCode::NO_CONTENT);
    let cookie = session.cookie();
    assert_eq!(phone.user(&cookie).await, StatusCode::OK);

    // its notifications, and an open stream
    let subscribed = "INSERT INTO notification_subscriptions(endpoint, user_id, p256dh, auth, created_at, app_sign_in)
                      SELECT 'https://push.example/1', user_id, 'k', 'a', 0, id FROM app_sign_ins";
    sqlx::query(subscribed)
        .execute(&phone.state.db)
        .await
        .unwrap();
    let request = Request::get("/api/events/stream").header("cookie", &cookie);
    let stream = phone.app.clone();
    let stream = stream.oneshot(request.body(Body::empty()).unwrap()).await;
    let stream = axum::body::to_bytes(stream.unwrap().into_body(), 1 << 20);

    // the phone cannot let another one in
    let phones = [("cookie", &*cookie)];
    let answer = phone.send("GET", &page, &phones, "").await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    let answer = phone
        .form("/auth/app/authorize", Some(&cookie), &ask())
        .await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);

    // the settings list it, and end it: session, tokens, stream and notifications
    let settings = [("cookie", &*browser)];
    let list = phone.send("GET", "/api/app-sign-ins", &settings, "").await;
    assert_eq!(list.json()[0]["device"], "Pixel 9");
    let id = list.json()[0]["id"].as_str().unwrap().to_owned();
    let gone = format!("/api/app-sign-in?id={id}");
    let ended = phone.send("DELETE", &gone, &settings, "").await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT);
    let ended = tokio::time::timeout(std::time::Duration::from_secs(10), stream).await;
    ended.expect("the stream ends").unwrap();
    assert_eq!(phone.user(&cookie).await, StatusCode::UNAUTHORIZED);
    assert_eq!(phone.user(&browser).await, StatusCode::OK);
    assert_eq!(
        phone.session(&access).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(phone.renew(&refresh).await.status, StatusCode::BAD_REQUEST);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_subscriptions")
        .fetch_one(&phone.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_code_is_for_who_asked_and_once() {
    let phone = Phone::new().await;
    // another app caught the code: without the verifier it is nothing, and used up
    let code = phone.code().await;
    let stolen = phone.exchange(&code, "a guess").await;
    assert_eq!(
        (stolen.status, &stolen.json()["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );
    assert_eq!(
        phone.exchange(&code, VERIFIER).await.status,
        StatusCode::BAD_REQUEST
    );
    let code = phone.code().await;
    tokens(&phone.exchange(&code, VERIFIER).await);
    assert_eq!(
        phone.exchange(&code, VERIFIER).await.status,
        StatusCode::BAD_REQUEST
    );
    // too late
    let code = phone.code().await;
    sqlx::query("UPDATE app_codes SET expires_at = 0")
        .execute(&phone.state.db)
        .await
        .unwrap();
    assert_eq!(
        phone.exchange(&code, VERIFIER).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(phone.phones().await, 1);

    // no other client, and no other place to go back to
    let browser = phone.browser().await;
    for (name, value) in [
        ("client_id", "another"),
        ("redirect_uri", "https://evil.example/"),
        ("redirect_uri", "app.caley://signed-in.evil"),
        ("response_type", "token"),
        ("code_challenge", "short"),
        ("code_challenge_method", "plain"),
    ] {
        let page = ask_with(name, value);
        let answer = phone.send("GET", &page, &[("cookie", &browser)], "").await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{name}={value}");
        let mut fields = ask();
        fields.iter_mut().find(|(n, _)| *n == name).unwrap().1 = value;
        let answer = phone
            .form("/auth/app/authorize", Some(&browser), &fields)
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{name}={value}");
    }
    // another site cannot say yes for the user
    let headers = [("cookie", &*browser), ("sec-fetch-site", "cross-site")];
    let answer = phone
        .send("POST", "/auth/app/authorize", &headers, "")
        .await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_lost_answer_is_no_theft_and_a_copied_token_is() {
    let phone = Phone::new().await;
    let (_, first) = phone.sign_in().await;
    // the answer never arrived: the same token works again, however much later
    let (lost_access, lost) = tokens(&phone.renew(&first).await);
    let (access, second) = tokens(&phone.renew(&first).await);
    assert_eq!(phone.session(&access).await.status, StatusCode::NO_CONTENT);
    let (_, third) = tokens(&phone.renew(&second).await);
    assert_eq!(phone.phones().await, 1);
    // what was used up comes back after its successor was used: somebody has a copy
    assert_eq!(phone.renew(&first).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(phone.phones().await, 0);
    assert_eq!(phone.renew(&third).await.status, StatusCode::BAD_REQUEST);

    // the thief was first, and the phone comes with what the thief's renewal made void
    for lost_is_refresh in [true, false] {
        let (_, first) = phone.sign_in().await;
        let (phones_access, phones) = tokens(&phone.renew(&first).await);
        let (thiefs, _) = tokens(&phone.renew(&first).await);
        let cookie = phone.session(&thiefs).await.cookie();
        assert_eq!(phone.user(&cookie).await, StatusCode::OK);
        if lost_is_refresh {
            assert_eq!(phone.renew(&phones).await.status, StatusCode::BAD_REQUEST);
        } else {
            let refused = phone.session(&phones_access).await.status;
            assert_eq!(refused, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(phone.user(&cookie).await, StatusCode::UNAUTHORIZED);
        assert_eq!(phone.phones().await, 0);
    }
    let _ = (lost_access, lost);
}

#[tokio::test]
async fn a_sign_in_lasts_as_long_as_it_is_used() {
    let phone = Phone::new().await;
    let (access, refresh) = phone.sign_in().await;
    let cookie = phone.session(&access).await.cookie();
    let set = async |sql: &'static str, at: i64| {
        sqlx::query(sql)
            .bind(at)
            .execute(&phone.state.db)
            .await
            .unwrap();
    };
    // an old phone in daily use: its session says so
    let day = 24 * 3600;
    set("UPDATE app_tokens SET created_at = ?", now() - 200 * day).await;
    set("UPDATE app_sign_ins SET last_used_at = ?", now() - 2 * day).await;
    assert_eq!(phone.user(&cookie).await, StatusCode::OK);
    let used: i64 = sqlx::query_scalar("SELECT last_used_at FROM app_sign_ins")
        .fetch_one(&phone.state.db)
        .await
        .unwrap();
    assert!(now() - used < 60);
    // the access token is long over, the other renews it, also after old ones were cleared away
    assert_eq!(
        phone.session(&access).await.status,
        StatusCode::UNAUTHORIZED
    );
    clear_expired(&phone.state.db).await.unwrap();
    let (_, refresh) = tokens(&phone.renew(&refresh).await);
    // in a drawer for a quarter of a year
    set("UPDATE app_sign_ins SET last_used_at = ?", now() - 91 * day).await;
    assert_eq!(phone.renew(&refresh).await.status, StatusCode::BAD_REQUEST);

    // signing out in the app
    let (access, refresh) = phone.sign_in().await;
    let cookie = phone.session(&access).await.cookie();
    let out = phone
        .form("/auth/app/revoke", None, &[("token", &refresh)])
        .await;
    assert_eq!(out.status, StatusCode::OK);
    assert_eq!(phone.user(&cookie).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_where_the_provider_has_no_client_for_the_app() {
    let mut demo = app_state().await;
    demo.demo_mode = true;
    let mut provider = app_state().await;
    let http = crate::oidc_tokens::provider_http_client().unwrap();
    provider.app_auth = Some(std::sync::Arc::new(super::super::AppAuth::new(
        "https://idp.example".into(),
        "the-providers-client".into(),
        "https://caley.example/api".into(),
        "caley groups",
        "http://127.0.0.1:1/jwks".into(),
        None,
        http,
    )));
    for (state, issuer) in [
        (demo, json!(null)),
        (provider, json!("https://idp.example")),
    ] {
        let phone = Phone::with(state).await;
        let config = phone.send("GET", "/api/auth/app", &[], "").await.json();
        assert_eq!(config["issuer"], issuer);
        let browser = phone.browser().await;
        let page = ask_with("", "");
        let answer = phone.send("GET", &page, &[("cookie", &browser)], "").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND);
        let answer = phone.renew("x").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn behind_a_proxy_nobody_told_caley_about_the_address_is_the_configured_one() {
    let mut state = app_state().await;
    let config = crate::public_origin::OriginConfig::new("https://caley.example/", &[]).unwrap();
    state.origin = std::sync::Arc::new(config);
    let told = |o: &str| public_origin(&state, o.to_owned());
    assert_eq!(told("http://caley.example"), "https://caley.example");
    assert_eq!(told("https://caley.example"), "https://caley.example");
    assert_eq!(told("http://10.0.0.5:3000"), "http://10.0.0.5:3000");
}
