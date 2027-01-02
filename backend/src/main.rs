mod agents;
mod api;
mod app_auth;
mod caldav;
mod calendar;
mod carddav;
mod contacts;
#[cfg(test)]
mod contacts_tests;
mod cross_site;
#[cfg(test)]
mod cross_user_tests;
mod crypto;
mod db;
mod demo;
mod diagrams;
mod display_text;
mod email;
mod email_autodiscover;
mod email_db;
mod email_sync;
mod embed;
mod etag;
mod imap_client;
mod jmap;
mod landing;
mod local_auth;
mod notices;
mod notifications;
mod oidc;
mod oidc_tokens;
mod order;
mod pgp;
mod plain_page;
mod public_net;
mod public_origin;
mod raster_image;
#[cfg(test)]
mod read_only_tests;
mod reminders;
mod search;
mod session_store;
mod settings;
mod sse;
mod static_files;
mod storage;
#[cfg(test)]
mod stored_secret_tests;
mod sync;
mod task_reminders;
mod tasks;
mod version;
mod wiki;
mod xml_util;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use clap::Parser;
use dotenvy::dotenv;
use oidc::{AppState, OidcProvider, UserIdClaim};
use openidconnect::core::CoreClient;
use openidconnect::{ClientId, ClientSecret, IssuerUrl, ProviderMetadataWithLogout, RedirectUrl};
use search::SearchMode;
use session_store::SqliteStore;
use std::future::IntoFuture;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_sessions::{Expiry, SessionManagerLayer, cookie::SameSite};
use webauthn_rs::prelude::*;

#[derive(clap::Parser, Debug)]
struct Cli {
    #[arg(env = "CALDAV_PORT", default_value = "3000")]
    port: u16,
    #[arg(long, env = "OIDC_ISSUER")]
    oidc_issuer: Option<String>,
    #[arg(long, env = "OIDC_CLIENT_ID")]
    oidc_client_id: Option<String>,
    #[arg(long, env = "OIDC_CLIENT_SECRET")]
    oidc_client_secret: Option<String>,
    #[arg(long, env = "APP_BASE_URL")]
    app_base_url: String,
    #[arg(long, env = "OIDC_LOGOUT", default_value = "true")]
    oidc_logout: bool,
    #[arg(long, env = "STATIC_DIR")]
    static_dir: Option<String>,
    #[arg(long, env = "DATABASE_PATH", default_value = "./data/caley.db")]
    database_path: String,
    /// Scopes asked for at the OIDC sign-in besides `openid profile email`, space-separated: `offline_access` gives a
    /// refresh token (JMAP accounts that sign in with OIDC use the access token between requests), and an identity
    /// provider may want a scope (or audience) of its own before Stalwart takes the token.
    #[arg(long, env = "OIDC_SCOPES", default_value = "")]
    oidc_scopes: String,
    #[arg(long, env = "OIDC_USER_ID_CLAIM", default_value = "sub")]
    oidc_user_id_claim: UserIdClaim,
    /// The phone app's sign-in (app_auth.rs, android/): the public OIDC client the identity provider has for the app
    /// (redirect URI `app.caley://signed-in`), and the resource (RFC 8707) its access tokens are asked for: the same
    /// as the proxy's in front of Caley, when it takes such tokens (authward's `resource`). Both or neither.
    #[arg(long, env = "APP_CLIENT_ID", requires = "app_resource")]
    app_client_id: Option<String>,
    #[arg(long, env = "APP_RESOURCE", requires = "app_client_id")]
    app_resource: Option<String>,
    /// Scopes the app asks for besides `openid profile email offline_access`, space-separated
    #[arg(long, env = "APP_SCOPES", default_value = "")]
    app_scopes: String,
    #[arg(long, env = "ENCRYPTION_KEY")]
    encryption_key: String,
    #[arg(long, env = "SYNC_INTERVAL_MINS", default_value = "5")]
    sync_interval_mins: u64,
    #[arg(long, env = "SEARCH_MODE", default_value = "default")]
    search_mode: String,
    #[arg(
        long,
        env = "MAP_URL",
        default_value = "https://www.openstreetmap.org/search?query={q}"
    )]
    map_url: String,
    /// The largest file a wiki page can have, in MB (images are shown up to 20 MB)
    #[arg(long, env = "WIKI_MAX_FILE_MB", default_value_t = wiki::MAX_FILE_MB, value_parser = clap::value_parser!(u64).range(1..=1024 * 1024))]
    wiki_max_file_mb: u64,

    /// The program that draws the wiki's D2 diagrams (backend/d2); `caley-d2` beside this one by default
    #[arg(long, env = "D2_PATH")]
    d2_path: Option<PathBuf>,
    /// Reverse proxies (IPs or CIDRs, comma-separated) whose `Forwarded` / `X-Forwarded-Proto` /
    /// `X-Forwarded-Host` headers give the URL a request was made to (public_origin.rs).
    #[arg(long, env = "TRUSTED_PROXIES", value_delimiter = ',')]
    trusted_proxies: Vec<String>,
    #[arg(long, env = "WEBAUTHN_EXTRA_ORIGINS")]
    webauthn_extra_origins: Vec<String>,
    #[arg(long, env = "DEMO_MODE", default_value_t = false)]
    demo_mode: bool,
    /// A demo open to anyone: each sign-in gets a copy of its own, deleted after two days, and nothing is fetched,
    /// published or sent for visitors (demo/sandboxes.rs)
    #[arg(long, env = "DEMO_PUBLIC", default_value_t = false)]
    demo_public: bool,
    /// Push endpoints on loopback, private and other non-public addresses allowed (notifications.rs),
    /// for a push service such as ntfy on the server's own network.
    #[arg(long, env = "NOTIFICATIONS_ALLOW_PRIVATE", default_value_t = false)]
    notifications_allow_private: bool,
    /// The users' mail and calendar servers (IMAP, SMTP, JMAP, CalDAV/CardDAV) are reached only on public
    /// addresses, besides these (comma-separated): IP addresses, networks (CIDR) and exact host names
    /// (public_net.rs), for servers on the instance's own network.
    #[arg(long, env = "ALLOW_PRIVATE_SERVERS", value_delimiter = ',')]
    allow_private_servers: Vec<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `caley --openapi`: print the OpenAPI spec of the JSON API and exit, needing no configuration.
    // The Dockerfile writes it into the frontend, whose build checks the pages against it.
    if std::env::args().skip(1).eq(["--openapi"]) {
        println!("{}", api::spec().to_pretty_json()?);
        return Ok(());
    }
    // `caley --wiki-openapi`: the same for the wiki's API (wiki.rs)
    if std::env::args().skip(1).eq(["--wiki-openapi"]) {
        println!("{:#}", wiki::spec()?);
        return Ok(());
    }
    dotenv().ok();
    log_wiki_warnings();
    rustls::crypto::ring::default_provider()
        .install_default()
        .unwrap();
    let args = Cli::parse();

    // OIDC is the only sign-in (the demo has its own): without it nobody could sign in.
    let use_oidc = args.oidc_issuer.is_some()
        && args.oidc_client_id.is_some()
        && args.oidc_client_secret.is_some();
    if !use_oidc && !args.demo_mode {
        anyhow::bail!(
            "No way to sign in: set OIDC_ISSUER, OIDC_CLIENT_ID and OIDC_CLIENT_SECRET (OIDC is the only \
             sign-in), or DEMO_MODE=true for the demo"
        );
    }

    if args.demo_public && (!args.demo_mode || use_oidc) {
        anyhow::bail!(
            "DEMO_PUBLIC=true is for a demo alone: set DEMO_MODE=true and no OIDC_ variables"
        );
    }

    // In demo mode use an isolated database so the dev/prod DB is never touched.
    let database_path = if args.demo_mode {
        let data_dir = std::path::Path::new(&args.database_path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("./data"));
        data_dir.join("demo.db").to_string_lossy().into_owned()
    } else {
        args.database_path.clone()
    };

    // checked before anything is set up: an invalid entry stops the server
    let servers = public_net::ServerPolicy::parse(&args.allow_private_servers)?;

    let db = db::init_db(&database_path).await?;

    let search_mode = args.search_mode.parse::<SearchMode>().unwrap_or_else(|e| {
        eprintln!("Warning: invalid SEARCH_MODE — {e}");
        SearchMode::Default
    });
    db::ensure_fts_schema(&db, &search_mode).await?;
    db::compact(&db, &database_path).await?;

    let encryption_key = crypto::derive_key(&args.encryption_key);

    let data_dir = PathBuf::from(&database_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("./data"));

    // (a public demo is filled for each visitor)
    let shared_demo = args.demo_mode && !args.demo_public;
    if shared_demo {
        println!("Demo mode: seeding demo database");
        demo::seed(
            &db,
            &demo::Demo::shared(),
            &encryption_key,
            &data_dir,
            &args.app_base_url,
        )
        .await?;
    }

    // the personal wikis: a database and a folder of files of their own, beside Caley's (wiki.rs)
    let wiki_name = if args.demo_mode { "demo-wiki" } else { "wiki" };
    let wiki = wiki::open(
        &data_dir,
        wiki_name,
        &search_mode,
        args.wiki_max_file_mb,
        db.clone(),
    )
    .await?;
    if shared_demo {
        wiki::seed_demo(&wiki, demo::DEMO_USER_ID).await?;
        wiki::seed_demo_space(&wiki, demo::DEMO_USER_ID, demo::DEMO_ALICE_ID).await?;
    }

    let sse_broadcaster = Arc::new(sse::SseBroadcaster::new());
    let notifier = Arc::new(notifications::Notifier::new(
        db.clone(),
        encryption_key,
        &args.app_base_url,
        args.notifications_allow_private,
    )?);
    sse_broadcaster.set_notifier(Arc::clone(&notifier));
    notifier.spawn_cleanup();
    reminders::spawn(db.clone(), encryption_key, Arc::clone(&notifier));

    let sync_manager = sync::SyncManager::new(
        db.clone(),
        encryption_key,
        Arc::clone(&sse_broadcaster),
        args.app_base_url.clone(),
        args.sync_interval_mins,
        search_mode.clone(),
        args.demo_mode,
        servers.clone(),
    );

    let session_store = SqliteStore::new(db.clone());
    session_store.migrate().await?;
    session_store.spawn_cleanup();

    // Build the WebAuthn instance from APP_BASE_URL (rp_id = host, origin = full URL).
    let webauthn = {
        let origin = url::Url::parse(&args.app_base_url)
            .map_err(|e| anyhow::anyhow!("Invalid APP_BASE_URL for WebAuthn: {e}"))?;
        let rp_id = origin
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("APP_BASE_URL has no host"))?
            .to_owned();
        let mut builder = WebauthnBuilder::new(&rp_id, &origin)
            .map_err(|e| anyhow::anyhow!("WebauthnBuilder error: {e:?}"))?
            .rp_name("Caley");
        for extra in &args.webauthn_extra_origins {
            let extra_url = url::Url::parse(extra)
                .map_err(|e| anyhow::anyhow!("Invalid WEBAUTHN_EXTRA_ORIGINS entry: {e}"))?;
            builder = builder.append_allowed_origin(&extra_url);
        }
        Arc::new(
            builder
                .build()
                .map_err(|e| anyhow::anyhow!("Webauthn build error: {e:?}"))?,
        )
    };

    if let (true, Some(warning)) = (use_oidc, args.oidc_user_id_claim.warning()) {
        eprintln!("Warning: {warning}");
    }

    let mut token_url: Option<String> = None;
    let mut app_auth = None;
    let oidc_provider: Option<Arc<OidcProvider>> = if use_oidc {
        let http_client = oidc::OidcHttpClient(
            reqwest::Client::builder()
                .user_agent(version::USER_AGENT)
                .use_preconfigured_tls(imap_client::tls_config())
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        );
        let issuer = IssuerUrl::new(args.oidc_issuer.clone().unwrap())?;
        let provider_meta = ProviderMetadataWithLogout::discover_async(issuer, &http_client)
            .await
            .map_err(|e| anyhow::anyhow!("OIDC discovery failed: {e}"))?;
        let end_session_endpoint = provider_meta
            .additional_metadata()
            .end_session_endpoint
            .clone();
        token_url = provider_meta.token_endpoint().map(|u| u.to_string());
        if let (Some(client_id), Some(resource)) = (&args.app_client_id, &args.app_resource) {
            app_auth = Some(Arc::new(app_auth::AppAuth::new(
                provider_meta.issuer().to_string(),
                client_id.clone(),
                resource.clone(),
                &args.app_scopes,
                provider_meta.jwks_uri().to_string(),
                provider_meta.userinfo_endpoint().map(|u| u.to_string()),
                oidc_tokens::provider_http_client()?,
            )));
        }
        let client = CoreClient::from_provider_metadata(
            provider_meta,
            ClientId::new(args.oidc_client_id.clone().unwrap()),
            Some(ClientSecret::new(args.oidc_client_secret.clone().unwrap())),
        )
        .set_redirect_uri(RedirectUrl::new(format!(
            "{}/auth/oidc",
            args.app_base_url
        ))?);
        Some(Arc::new(OidcProvider {
            client,
            end_session_endpoint,
            http_client,
        }))
    } else {
        None
    };

    let refresher = match (use_oidc, token_url) {
        // the app's own identity provider, which the operator configured: not restricted to public addresses
        (true, Some(token_url)) => Some(oidc_tokens::Refresher {
            http: oidc_tokens::provider_http_client()?,
            token_url,
            client_id: args.oidc_client_id.clone().unwrap_or_default(),
            client_secret: args.oidc_client_secret.clone().unwrap_or_default(),
        }),
        _ => None,
    };
    let oidc_tokens = Arc::new(oidc_tokens::OidcTokens::new(
        db.clone(),
        encryption_key,
        refresher,
    ));

    let email_sync_manager = email_sync::EmailSyncManager::new(
        db.clone(),
        encryption_key,
        Arc::clone(&sse_broadcaster),
        args.sync_interval_mins,
        search_mode.clone(),
        data_dir.clone(),
        args.demo_mode,
        Arc::clone(&oidc_tokens),
        servers,
    );

    let state = AppState {
        visitors: Arc::default(),
        oidc_tokens,
        oidc_scopes: args
            .oidc_scopes
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        db,
        do_oidc_logout: args.oidc_logout,
        oidc_user_id_claim: args.oidc_user_id_claim,
        encryption_key,
        sync_manager,
        email_sync_manager,
        sse_broadcaster,
        notifier,
        oidc_enabled: use_oidc,
        search_mode,
        map_url: args.map_url,
        wiki_max_file_mb: args.wiki_max_file_mb,
        data_dir,
        webauthn,
        demo_mode: args.demo_mode,
        sandboxes: args
            .demo_public
            .then(|| Arc::new(demo::sandboxes::Sandboxes::new(&args.app_base_url))),
        oidc_provider,
        app_auth,
        origin: Arc::new(public_origin::OriginConfig::new(
            &args.app_base_url,
            &args.trusted_proxies,
        )?),
        wiki: wiki.clone(),
        wiki_links: Arc::default(),
        sealed_live: Arc::default(),
        undos: Arc::default(),
        diagrams: Arc::new(diagrams::Diagrams::new(args.d2_path)),
        agents: Arc::new(agents::Agents::new()?),
    };

    if args.demo_mode {
        println!("Demo mode: active — no external network calls will be made");
    }

    let static_dir = args
        .static_dir
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/dist").to_string());

    match (args.demo_mode, use_oidc) {
        (true, true) => println!("Auth: demo sign-in + OIDC"),
        (true, false) => println!("Auth: demo sign-in"),
        _ => println!("Auth: OIDC"),
    }
    storage::spawn_cleanup(&state);
    demo::sandboxes::spawn_cleanup(&state);
    email::outgoing::resume(&state);
    if !args.demo_mode {
        state.email_sync_manager.start_all();
        state.sync_manager.start_all();
    }
    email::reindex::spawn(
        state.db.clone(),
        state.data_dir.clone(),
        state.search_mode.clone(),
    );
    let (sealed_live, live_db) = (Arc::clone(&state.sealed_live), state.db.clone());
    let app = app(state, session_store, &static_dir)?;

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", args.port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    let listener = listener
        // An embedded page is two writes (the head at once, then its data): without TCP_NODELAY the
        // second can wait for the first's ACK (~40 ms).
        .tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        });
    // The wiki's background work, which ends its open event streams when the server stops.
    let shutdown = CancellationToken::new();
    let wiki_tasks = tokio::spawn(wiki::run(wiki, live_db.clone(), shutdown.clone()));
    // the peer address tells a trusted proxy from a direct request (public_origin.rs)
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown.clone().cancelled_owned());
    let stopped = async {
        stop_signal().await;
        shutdown.cancel();
        // requests under way get a moment; Caley's own event streams never end by themselves
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };
    tokio::select! {
        served = server.into_future() => served?,
        () = stopped => {}
    }
    shutdown.cancel();
    sealed_live.keep_all(&live_db).await;
    email::outgoing::finish().await;
    let _ = tokio::time::timeout(SHUTDOWN_GRACE, wiki_tasks).await;

    Ok(())
}

/// How long requests under way may take to finish once the server is asked to stop.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Resolves when the process is asked to stop: SIGTERM (`docker stop`) or Ctrl+C.
async fn stop_signal() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}

/// hazel-cms reports what goes wrong through `tracing`, which Caley itself does not use: its warnings and errors
/// on stderr, nobody else's.
fn log_wiki_warnings() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(false),
        )
        .with(
            tracing_subscriber::filter::Targets::new()
                .with_target("hazel_cms", tracing_subscriber::filter::LevelFilter::WARN),
        )
        .init();
}

/// The whole app as it is served: the routes, the static files and every layer over them.
fn app(state: AppState, session_store: SqliteStore, static_dir: &str) -> anyhow::Result<Router> {
    // A session lives an hour until someone signs in with it, then 7 days of inactivity (session_store.rs).
    let session_layer = SessionManagerLayer::new(session_store)
        .with_same_site(SameSite::Lax)
        .with_expiry(Expiry::OnInactivity(session_store::SIGNED_OUT));
    let sessions = middleware::from_fn(session_store::signed_in_expiry);

    // The JSON API (api.rs): every route under /api, described by frontend/openapi.json.
    // Public — no authentication required
    let public = Router::new()
        .nest("/api", api::public().split_for_parts().0)
        .with_state(state.clone());
    // What AI agents call, with tokens of their own instead of a session (agents/)
    let agents = agents::open_routes().with_state(state.clone());
    // files sent as links, for whoever has the link (storage/public.rs)
    let links = storage::public::open_routes().with_state(state.clone());

    // Shared private routes (both auth modes)
    let shared_private: Router<oidc::AppState> =
        Router::new().nest("/api", api::private().split_for_parts().0);

    // Protected routes: OIDC handler + the demo's sign-in + unified logout + everything else.
    // RequireAuthLayer allows public paths and requires a session user_id for all others.
    // When OIDC is enabled, unauthenticated page requests are redirected to /auth/oidc?auto=1
    // for silent re-authentication; API requests always get 401.
    //
    // The pages come with their API data (embed.rs): the layer calls these API routes in-process, with
    // the page request's session cookie, and sits inside RequireAuthLayer, so a signed-out request for an
    // app page is redirected before anything is fetched.
    let wiki = Router::new().nest(wiki::BASE, wiki::router(&state.wiki, &state.db));
    let embed_api = Router::new()
        .merge(public.clone())
        .merge(wiki.clone())
        .merge(shared_private.clone().with_state(state.clone()))
        .layer(sessions.clone())
        .layer(session_layer.clone());
    let mut private = shared_private
        .route("/auth/oidc", get(oidc::oidc_handler))
        .route("/auth/app", post(app_auth::sign_in))
        .merge(app_auth::own::open_routes())
        .route("/auth/jmap", get(jmap::oauth::callback))
        .route("/logout", get(oidc::logout_handler))
        .route("/s/{id}", get(landing::public_page));
    // the demo's sign-in, without credentials (local_auth.rs); a real instance signs in only with OIDC
    if state.demo_mode {
        private = private.route("/auth/login", post(local_auth::demo_login));
    }
    let mut private = private
        .with_state(state.clone())
        // the personal wikis' API, behind the same sign-in (wiki.rs)
        .merge(wiki)
        .fallback_service(static_files::service(static_dir));
    if let Some(embed) = embed::layer(static_dir, embed_api)? {
        private = private.layer(embed);
    }
    let private = private.layer(oidc::RequireAuthLayer {
        oidc_enabled: state.oidc_enabled,
    });

    let mut app = Router::new().merge(public).merge(private);
    // what a public demo's visitors may not do, inside the sessions (demo/sandboxes.rs)
    if state.sandboxes.is_some() {
        app = app.layer(middleware::from_fn_with_state(
            state.clone(),
            demo::sandboxes::guard,
        ));
    }
    let app = app
        // a phone whose sign-in was ended is signed out, whatever it asks for (app_auth/own.rs)
        .layer(middleware::from_fn_with_state(
            state.db.clone(),
            app_auth::own::end_sessions,
        ))
        .layer(sessions)
        .layer(session_layer)
        .merge(agents)
        .merge(links);

    // Every response compressed (br, zstd, gzip or deflate, as the browser accepts), except what
    // tower-http's default predicate leaves alone: event streams (compressing them would hold events
    // back), images (already compressed) and bodies under 32 bytes.
    Ok(app
        // writes another site makes are refused before any session, handler or body (cross_site.rs);
        // inside the security headers, which its refusals get too
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state.origin),
            cross_site::refuse,
        ))
        // validators for the API's JSON (etag.rs): a reload that changed nothing is a 304
        .layer(middleware::from_fn(etag::etag))
        .layer(middleware::from_fn(security_headers))
        // (a file of any kind is most often compressed itself, and its download keeps its length and can go on: `Range`)
        .layer(CompressionLayer::new().compress_when(
            DefaultPredicate::new().and(NotForContentType::const_new("application/octet-stream")),
        )))
}

/// Defense-in-depth response headers applied to every response.
///
/// The production frontend (Vite build) loads only same-origin scripts (its inline `<script>`s
/// are JSON data, which is not executed), so `script-src 'self'`; inline `style=` attributes require
/// `style-src 'unsafe-inline'`. Email HTML is parsed in the page by sinter-mail and rendered as
/// part of it (no iframe, so `frame-src 'none'`); its images are proxied to same-origin or `data:`,
/// both covered below. A response with a policy of its own keeps it (an attachment shown in the
/// browser is sandboxed, email/attachments.rs); a handler that sets one must keep it as strict.
async fn security_headers(req: Request, next: Next) -> Response {
    const CSP: &str = "default-src 'self'; \
        base-uri 'self'; \
        object-src 'none'; \
        frame-ancestors 'none'; \
        form-action 'self'; \
        img-src 'self' data:; \
        manifest-src 'self'; \
        style-src 'self' 'unsafe-inline'; \
        script-src 'self'; \
        frame-src 'none'";

    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        );
    }
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert(
        "referrer-policy",
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    resp
}

#[cfg(test)]
mod tests {
    use axum::{Router, body::Body, http::Request, middleware, routing::get};
    use tower::ServiceExt;

    /// Every response gets the app's policy, unless it has its own.
    #[tokio::test]
    async fn a_responses_own_policy_is_kept() {
        let app = Router::new()
            .route("/plain", get(|| async { "x" }))
            .route(
                "/own",
                get(|| async { ([("content-security-policy", "sandbox")], "x") }),
            )
            .layer(middleware::from_fn(super::security_headers));
        let csp = |path: &'static str| {
            let app = app.clone();
            async move {
                let response = app
                    .oneshot(Request::get(path).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(response.headers()["x-content-type-options"], "nosniff");
                response.headers()["content-security-policy"]
                    .to_str()
                    .unwrap()
                    .to_owned()
            }
        };
        assert!(csp("/plain").await.contains("script-src 'self'"));
        assert_eq!(csp("/own").await, "sandbox");
    }
}
