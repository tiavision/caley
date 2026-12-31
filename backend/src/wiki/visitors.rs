//! What a visitor who is not signed in can get out of the wiki, and make it do: these paths are open to anyone (also
//! past a proxy that asks for a sign-in of its own, docs/deployment.md), and hazel-cms decides which pages and files are public.
//! Here is what Caley adds: a public page's answer says no more than the page shows, images are resized only as
//! Caley's own pages ask for them, and downloads that are not read do not go on for ever.

use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{Extensions, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower_sessions::Session;

use super::{ActingFor, MAX_PAGE_BYTES};
use crate::api::ApiError;

/// Files sent to visitors at once: each is read from the disk piece by piece, however slowly a visitor takes it.
static DOWNLOADS: Semaphore = Semaphore::const_new(DOWNLOADS_AT_ONCE);
pub(super) const DOWNLOADS_AT_ONCE: usize = 64;
/// How long a visitor's request for a file waits for its turn.
const PATIENCE: Duration = Duration::from_secs(20);
/// How long a visitor may take nothing of a file before its turn is over.
const STALLED: Duration = Duration::from_secs(120);

fn refused(status: StatusCode, error: &str) -> Response {
    (status, Json(ApiError::new(error))).into_response()
}

/// A public page (`/api/v1/pages/{id}`) as it is shown, for everybody: its title and parsed text. hazel-cms also gives
/// the Markdown and the ids of the pages it links to, and leaves links into the user's own data (a mail by its
/// Message-ID, a contact) as they are, which the page shows as plain text: those lead nowhere here.
pub(super) async fn as_shown(mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if !path.starts_with("/api/v1/pages/") {
        return next.run(request).await;
    }
    let Ok(uri) = format!("{path}?md=tree").parse() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    *request.uri_mut() = uri;
    let get = request.method() == Method::GET;
    let mut response = next.run(request).await;
    // (no copy of it outlives that the page is public)
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    if !get || response.status() != StatusCode::OK {
        return response;
    }
    // hazel-cms's ETag stays: what is left out here follows from what it is made of
    let (mut parts, body) = response.into_parts();
    let page = match axum::body::to_bytes(body, MAX_PAGE_BYTES).await {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let mut page = match page {
        Ok(page) => page,
        Err(e) => {
            eprintln!("[wiki] a public page could not be read: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut text = page["md"]["body"].take();
    close_app_links(&mut text);
    let shown = json!({
        "id": page["id"],
        "published_at": page["published_at"],
        "data": { "title": page["data"]["title"] },
        "md": { "body": text },
    });
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(shown.to_string()))
}

/// Takes the addresses of Caley's own pages out of a parsed text (`#missing`, as for a page that is not public).
fn close_app_links(node: &mut Value) {
    if let Some(url) = node.get_mut("url")
        && url.as_str().is_some_and(crate::landing::is_app_address)
    {
        *url = "#missing".into();
    }
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        children.iter_mut().for_each(close_app_links);
    }
}

/// `/img` takes a width, which hazel-cms rounds to one of its steps, so an image has a few variants, each made once.
/// With a height of the caller's choice there would be thousands: every request work for all processors, and the
/// variants the pages do show no longer kept.
pub(super) async fn only_widths(request: Request, next: Next) -> Response {
    if request.uri().path() == "/img" {
        let query = request.uri().query().unwrap_or_default();
        if url::form_urlencoded::parse(query.as_bytes()).any(|(k, _)| k != "url" && k != "w") {
            return refused(StatusCode::BAD_REQUEST, "only_widths");
        }
    }
    next.run(request).await
}

/// Files for visitors take turns (`DOWNLOADS`). Whoever is signed in does not wait for them.
pub(super) async fn in_turn(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if !(path.starts_with("/media/") || path == "/img") || signed_in(request.extensions()).await {
        return next.run(request).await;
    }
    let Ok(Ok(turn)) = tokio::time::timeout(PATIENCE, DOWNLOADS.acquire()).await else {
        let mut busy = refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
        busy.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
        return busy;
    };
    let (parts, body) = next.run(request).await.into_parts();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, axum::Error>>(2);
    tokio::spawn(async move {
        // over when the last piece is taken, or the visitor gone or no longer reading
        let _turn = turn;
        let mut pieces = body.into_data_stream();
        while let Some(piece) = pieces.next().await {
            // (an error ends the answer early: a broken download, not a whole file)
            let last = piece.is_err();
            match tokio::time::timeout(STALLED, tx.send(piece)).await {
                Ok(Ok(())) if !last => {}
                _ => break,
            }
        }
    });
    let pieces = tokio_stream::wrappers::ReceiverStream::new(rx);
    Response::from_parts(parts, Body::from_stream(pieces))
}

async fn signed_in(asking: &Extensions) -> bool {
    if asking.get::<ActingFor>().is_some() {
        return true;
    }
    match asking.get::<Session>() {
        Some(session) => matches!(session.get::<String>("user_id").await, Ok(Some(_))),
        None => false,
    }
}
