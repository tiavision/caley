//! Where `/` sends someone who is signed in: decided by the server, so the login page is never painted
//! on the way (a redirect has no body).
//!
//! - `next`: the page a signed-out visitor wanted (`/?next=/mail/?uid=3`, or the page request that
//!   `RequireAuthLayer` sent to the IdP). Kept in the session until the sign-in, used once.
//! - `last_page`: the app page the signed-in user was on last (its path, without the query). Recorded by
//!   `RequireAuthLayer` when the browser loads a page, and by `PUT /api/last-page` when one is swapped in:
//!   sinter fetches a page's HTML when its link is only hovered, with the same request a swap uses, so the
//!   page itself says that it is shown (frontend `src/islands/common.ts`).
//! - otherwise the calendar.
//!
//! The pages are built once per language under its prefix (`/de/mail/`, sinter's `localePrefix`), so every
//! path here may start with one; an unprefixed one is sent on to the visitor's language by the embed layer
//! (sinter-axum), and the calendar fallback is unprefixed for that.

use axum::Json;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::StatusOk;
use crate::oidc::{AppState, CurrentUser};

const NEXT_KEY: &str = "login_next";
const LAST_PAGE_KEY: &str = "last_page";
const FALLBACK: &str = "/calendar/";

/// The app's pages (each answers at its directory URL).
const PAGES: &[&str] = &[
    "/calendar/",
    "/tasks/",
    "/wiki/",
    "/mail/",
    "/contacts/",
    "/search/",
    FIND,
    "/settings/",
];

/// The search over everything: a page to come back to with its words, but not one to open the app with.
const FIND: &str = "/find/";

/// Where an AI agent sends the user to be connected (agents/oauth.rs): a page to come back to after a sign-in, but not one
/// to remember as the last page.
const CONNECT: &str = "/connect/";

/// Where the phone app asks to be let in (app_auth/own.rs): likewise.
const APP: &str = "/auth/app/authorize?";

/// `path` without its language prefix (`/de/mail/` is `/mail/`, `/de/` is `/`): a first segment of two
/// lowercase letters, optionally with a region (`pt-BR`), followed by a `/`.
pub fn without_locale(path: &str) -> &str {
    let Some(rest) = path.strip_prefix('/') else {
        return path;
    };
    let Some(end) = rest.find('/') else {
        return path;
    };
    let (lang, region) = rest[..end].split_once('-').unwrap_or((&rest[..end], ""));
    let is_lang = lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_lowercase());
    let is_region = region.is_empty() || region.bytes().all(|b| b.is_ascii_alphabetic());
    if is_lang && is_region {
        &rest[end..]
    } else {
        path
    }
}

/// `path`'s language prefix (`/de` of `/de/mail/`), or ''.
pub fn locale_prefix(path: &str) -> &str {
    &path[..path.len() - without_locale(path).len()]
}

/// The login page: `/`, or its copy in a language (`/de/`).
pub fn is_login_page(path: &str) -> bool {
    without_locale(path) == "/"
}

/// The page that shows a wiki page made public (`/s/<id>`, and `/s/?id=<id>`, that is `/de/s/?id=<id>`): for
/// everyone, signed in or not.
pub fn is_public_page(path: &str) -> bool {
    path.starts_with("/s/") || without_locale(path) == "/s/"
}

/// An address of one of the app's pages, as a link in a wiki page may have it (`/mail/?mid=…`, `/de/contacts/?uid=…`).
pub fn is_app_address(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    PAGES
        .iter()
        .any(|page| without_locale(path).starts_with(page))
}

/// `/s/<id>`, the lasting address of a public wiki page (`x-cms-share-url`, wiki/pages.yaml), to the page that shows
/// it, which the embed layer sends on to the visitor's language. Whoever has the address has the page, so search
/// engines are asked not to list it.
pub async fn public_page(axum::extract::Path(id): axum::extract::Path<String>) -> Response {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        [("x-robots-tag", "noindex")],
        Redirect::temporary(&format!("/s/?id={id}")),
    )
        .into_response()
}

/// A URL on this site under one of the app's pages, safe to redirect to (no other origin, no `//host`).
pub fn valid_next(next: &str) -> bool {
    let next_path = without_locale(next);
    !next.contains(['\\', '\r', '\n'])
        && (PAGES.iter().any(|p| next_path.starts_with(p))
            || next_path.starts_with(CONNECT)
            || next.starts_with(APP))
        && !next.split(['?', '#']).next().unwrap_or("").contains("/.")
}

/// The page to remember as the last one: an app page itself, not the standalone message view (a
/// window of its own, without the rail), nor the search over everything, which would open empty.
fn is_landing_page(path: &str) -> bool {
    let path = without_locale(path);
    path != FIND && PAGES.contains(&path)
}

/// The browser loading a page: not a speculation-rules or link prefetch, which only maybe becomes one, and not
/// a script's `fetch()` (sinter's, for a link hovered or followed: `Sec-Fetch-Dest: empty`). Without that header
/// (plain http other than localhost) a `fetch()` cannot be told apart and counts.
fn is_page_load(method: &Method, headers: &HeaderMap) -> bool {
    method == Method::GET
        && !headers
            .get("sec-purpose")
            .or_else(|| headers.get("purpose"))
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("prefetch"))
        && headers
            .get("sec-fetch-dest")
            .is_none_or(|v| v == "document")
}

/// Signed in: remember `path` if it is an app page being loaded.
pub async fn record(session: &Session, method: &Method, headers: &HeaderMap, path: &str) {
    if is_page_load(method, headers) {
        remember_last(session, path).await;
    }
}

/// Remember `path` as the last page (ignored unless it is one of the app's).
async fn remember_last(session: &Session, path: &str) {
    if is_landing_page(path)
        && session
            .get::<String>(LAST_PAGE_KEY)
            .await
            .ok()
            .flatten()
            .as_deref()
            != Some(path)
    {
        session.insert(LAST_PAGE_KEY, path).await.ok();
    }
}

#[derive(serde::Deserialize, ToSchema)]
pub struct LastPageBody {
    /// the page's path, with its language prefix (`/de/mail/`)
    path: String,
}

/// The page now shown, sent by a page that was swapped in: where `/` goes from now on. A path that is no
/// app page is ignored.
#[utoipa::path(
    put,
    path = "/last-page",
    request_body = LastPageBody,
    responses((status = 200, body = StatusOk), (status = 401, body = crate::api::ApiError))
)]
pub async fn put_last_page(
    _user: CurrentUser,
    session: Session,
    Json(body): Json<LastPageBody>,
) -> Json<StatusOk> {
    remember_last(&session, &body.path).await;
    Json(StatusOk::OK)
}

/// This module's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(put_last_page))
}

/// Signed out: keep the page wanted until the sign-in (ignored unless it is one of the app's).
pub async fn remember_next(session: &Session, next: &str) {
    if valid_next(next) {
        session.insert(NEXT_KEY, next).await.ok();
    }
}

/// Signed in: where to go now (the `next` kept is used up). `lang` is the prefix of the page asking
/// (`/de` for the login page at `/de/`, else ''), for the calendar fallback.
pub async fn take(session: &Session, lang: &str) -> String {
    if let Some(next) = session
        .remove::<String>(NEXT_KEY)
        .await
        .ok()
        .flatten()
        .filter(|n| valid_next(n))
    {
        return next;
    }
    session
        .get::<String>(LAST_PAGE_KEY)
        .await
        .ok()
        .flatten()
        .filter(|p| is_landing_page(p))
        .unwrap_or_else(|| format!("{lang}{FALLBACK}"))
}

/// `next` from a query string (`/?next=…`).
pub fn next_param(query: Option<&str>) -> Option<String> {
    url::form_urlencoded::parse(query?.as_bytes())
        .find(|(k, _)| k == "next")
        .map(|(_, v)| v.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_must_be_an_app_page() {
        assert!(valid_next("/mail/?account_id=a&uid=3"));
        assert!(valid_next("/mail/view/?uid=3"));
        assert!(valid_next("/calendar/#today"));
        assert!(!valid_next("/"));
        assert!(!valid_next("//evil.example/mail/"));
        assert!(!valid_next("https://evil.example/mail/"));
        assert!(!valid_next("/mail/../logout"));
        assert!(!valid_next("/mail/\\evil"));
        assert!(!valid_next("/assets/x.js"));
        assert!(valid_next("/de/mail/?uid=3"));
        assert!(valid_next(
            "/connect/?client_id=https%3A%2F%2Fa.example%2Fc"
        ));
        assert!(valid_next("/auth/app/authorize?client_id=caley-app"));
        assert!(!valid_next("/auth/app/authorize/../../logout"));
        assert!(!valid_next("/auth/oidc?auto=1"));
        assert!(!is_landing_page("/de/connect/"));
        assert!(!valid_next("/de/"));
        assert!(!valid_next("/de//evil.example/mail/"));
    }

    #[test]
    fn language_prefixes() {
        for app in ["/mail/?mid=x@y", "/de/contacts/?uid=1", "/wiki/?path=diary"] {
            assert!(is_app_address(app), "{app}");
        }
        for other in [
            "/s/1",
            "/wiki-api/media/1/a.png",
            "https://x.example/mail/",
            "#missing",
        ] {
            assert!(!is_app_address(other), "{other}");
        }
        assert_eq!(without_locale("/de/mail/"), "/mail/");
        assert_eq!(without_locale("/pt-BR/mail/"), "/mail/");
        assert_eq!(without_locale("/de/"), "/");
        assert_eq!(without_locale("/mail/"), "/mail/");
        assert_eq!(without_locale("/de"), "/de");
        assert_eq!(without_locale("/api/user"), "/api/user");
        assert!(is_login_page("/") && is_login_page("/en/") && !is_login_page("/mail/"));
    }

    #[test]
    fn only_pages_are_remembered() {
        assert!(is_landing_page("/contacts/"));
        assert!(is_landing_page("/tasks/"));
        assert!(is_landing_page("/de/wiki/"));
        // a file of the wiki opened as a page of its own
        assert!(!is_landing_page("/wiki-api/media/1/a.png"));
        assert!(is_landing_page("/de/contacts/"));
        assert!(!is_landing_page("/de/mail/view/"));
        assert!(!is_landing_page("/mail/view/"));
        assert!(!is_landing_page("/api/user"));
        assert!(!is_landing_page("/de/find/") && valid_next("/de/find/?q=trip"));
    }

    #[test]
    fn prefetches_are_not_page_loads() {
        let mut h = HeaderMap::new();
        assert!(is_page_load(&Method::GET, &h));
        h.insert("sec-purpose", "prefetch;prerender".parse().unwrap());
        assert!(!is_page_load(&Method::GET, &h));
        assert!(!is_page_load(&Method::HEAD, &HeaderMap::new()));
    }

    /// sinter fetches a hovered link's page: only the browser's own load counts by itself.
    #[test]
    fn fetched_pages_are_not_page_loads() {
        let mut h = HeaderMap::new();
        h.insert("sec-fetch-dest", "document".parse().unwrap());
        assert!(is_page_load(&Method::GET, &h));
        h.insert("sec-fetch-dest", "empty".parse().unwrap());
        assert!(!is_page_load(&Method::GET, &h));
    }

    #[tokio::test]
    async fn a_hovered_page_is_not_where_the_app_opens_a_shown_one_is() {
        let store = std::sync::Arc::new(tower_sessions::MemoryStore::default());
        let session = Session::new(None, store, None);
        let (mut load, mut fetch) = (HeaderMap::new(), HeaderMap::new());
        load.insert("sec-fetch-dest", "document".parse().unwrap());
        fetch.insert("sec-fetch-dest", "empty".parse().unwrap());

        record(&session, &Method::GET, &load, "/en/calendar/").await;
        record(&session, &Method::GET, &fetch, "/en/contacts/").await;
        assert_eq!(take(&session, "/en").await, "/en/calendar/");

        remember_last(&session, "/en/contacts/").await;
        assert_eq!(take(&session, "/en").await, "/en/contacts/");
        remember_last(&session, "https://evil.example/mail/").await;
        remember_last(&session, "/en/mail/view/").await;
        assert_eq!(take(&session, "/en").await, "/en/contacts/");
    }

    #[test]
    fn next_from_query() {
        assert_eq!(
            next_param(Some("next=%2Fmail%2F%3Fuid%3D3")).as_deref(),
            Some("/mail/?uid=3")
        );
        assert_eq!(next_param(Some("a=1")), None);
        assert_eq!(next_param(None), None);
    }
}
