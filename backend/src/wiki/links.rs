//! Which wiki pages link to a mail, an event, a task or a contact (`GET /api/linked-pages`): the reader, an event's
//! detail, the task form and a contact's page show them. hazel-cms keeps no list of the links that lead out of it, so
//! the pages' texts are read once per wiki and their links kept in memory, until hazel-cms's event log names a change in
//! that wiki. Nothing is stored.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Query;
use hazel_cms::Cms;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{HOME, Wiki, call_as, wikis_of};
use crate::api::ApiError;
use crate::oidc::{AppState, CurrentUser};

/// The changes read from the event log to see whether a wiki is as it was read; past them it is read again.
const MAX_EVENTS: u32 = 500;
/// How many things one request may ask about (a company's people).
const MAX_IDS: usize = 200;

/// What a link leads to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Linked {
    Mail,
    Event,
    Task,
    Contact,
}

/// What a link to each kind begins with; the Message-ID or UID follows (frontend/src/lib/wiki-links.ts).
const LINKS: [(Linked, &str); 4] = [
    (Linked::Mail, "/mail/?mid="),
    (Linked::Event, "/calendar/?uid="),
    (Linked::Task, "/tasks/?uid="),
    (Linked::Contact, "/contacts/?uid="),
];

/// A page of the wiki that links to something else in Caley.
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct LinkingPage {
    pub id: String,
    /// the shared wiki it is in; empty for the user's own
    pub space: String,
    /// the shared wiki's name; empty for the user's own
    pub wiki: String,
    pub title: String,
    pub path: String,
    /// when it was saved last (RFC 3339)
    pub changed: String,
    /// its status on the wiki's board (`stage`); empty for none
    pub stage: String,
}

/// A page with links out of the wiki.
struct Page {
    id: String,
    title: String,
    path: String,
    changed: String,
    stage: String,
    links: HashSet<(Linked, String)>,
}

#[derive(Clone)]
struct ReadWiki {
    /// the newest change in the event log that `pages` is known to hold
    upto: i64,
    pages: Arc<Vec<Page>>,
}

/// The links of the wikis read so far, by what hazel-cms keeps a wiki's pages under.
#[derive(Default)]
pub struct Links(Mutex<HashMap<String, ReadWiki>>);

impl Links {
    /// The pages of the user's wikis that link to one of `ids`, each once, the last changed first.
    pub async fn to(
        &self,
        cms: &Cms,
        db: &sqlx::SqlitePool,
        user: &str,
        kind: Linked,
        ids: Vec<String>,
    ) -> anyhow::Result<Vec<LinkingPage>> {
        let mut found = Vec::new();
        if ids.is_empty() {
            return Ok(found);
        }
        let wanted: HashSet<_> = ids.into_iter().map(|id| (kind, id)).collect();
        for wiki in wikis_of(cms, db, user).await? {
            let pages = self.pages_of(cms, user, &wiki).await?;
            found.extend(
                pages
                    .iter()
                    .filter(|p| !p.links.is_disjoint(&wanted))
                    .map(|p| LinkingPage {
                        id: p.id.clone(),
                        space: if wiki.space == HOME {
                            String::new()
                        } else {
                            wiki.space.clone()
                        },
                        wiki: wiki.name.clone(),
                        title: p.title.clone(),
                        path: p.path.clone(),
                        changed: p.changed.clone(),
                        stage: p.stage.clone(),
                    }),
            );
        }
        found.sort_by(|a, b| b.changed.cmp(&a.changed));
        Ok(found)
    }

    /// The wiki's pages with links, read again only when something in it has changed.
    async fn pages_of(&self, cms: &Cms, user: &str, wiki: &Wiki) -> anyhow::Result<Arc<Vec<Page>>> {
        let (oldest, newest) = cms.store().event_bounds().await?.unwrap_or_default();
        let known = self.0.lock().unwrap().get(&wiki.scope).cloned();
        let same = match known {
            Some(known) if unchanged(cms, wiki, known.upto, oldest, newest).await? => Some(known),
            _ => None,
        };
        let pages = match same {
            Some(known) => known.pages,
            None => Arc::new(read(cms, user, wiki).await?),
        };
        // (`newest` is from before the reading: a change made meanwhile has it read again the next time)
        let now = ReadWiki {
            upto: newest,
            pages: pages.clone(),
        };
        self.0.lock().unwrap().insert(wiki.scope.clone(), now);
        Ok(pages)
    }
}

/// Whether nothing in the wiki has changed after the change `upto`.
async fn unchanged(
    cms: &Cms,
    wiki: &Wiki,
    upto: i64,
    oldest: i64,
    newest: i64,
) -> anyhow::Result<bool> {
    if newest <= upto {
        return Ok(newest == upto);
    }
    // the log is kept for some days only: what it no longer has may have been about this wiki
    if oldest > upto + 1 {
        return Ok(false);
    }
    let events = cms.store().events_after(upto, MAX_EVENTS).await?;
    Ok(events.len() < MAX_EVENTS as usize
        && !events.iter().any(|e| {
            e.collection
                .split_once('~')
                .is_some_and(|(_, s)| s == wiki.scope)
        }))
}

/// Reads the wiki's pages, some at a time, and keeps those with links out of it.
async fn read(cms: &Cms, user: &str, wiki: &Wiki) -> anyhow::Result<Vec<Page>> {
    let mut pages = Vec::new();
    let mut cursor = String::new();
    loop {
        let path = format!(
            "/admin/api/collections/pages/entries?limit=50&fields=title,body,stage&space={}&cursor={cursor}",
            wiki.space
        );
        let listed = call_as(cms, user, Method::GET, &path, None).await?;
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        for page in listed["items"].as_array().into_iter().flatten() {
            let links = links_in(page["data"]["body"].as_str().unwrap_or_default());
            if !links.is_empty() {
                pages.push(Page {
                    id: text(&page["id"]),
                    title: text(&page["data"]["title"]),
                    path: text(&page["path"]),
                    changed: text(&page["updated_at"]),
                    stage: text(&page["data"]["stage"]),
                    links,
                });
            }
        }
        match listed["next"].as_str() {
            Some(next) => cursor = next.to_owned(),
            None => return Ok(pages),
        }
    }
}

/// What a page's text links to, also by a whole address or one with a language in it.
fn links_in(text: &str) -> HashSet<(Linked, String)> {
    let mut found = HashSet::new();
    for (kind, link) in LINKS {
        for (at, _) in text.match_indices(link) {
            let rest = &text[at + link.len()..];
            let end = rest
                .find(|c: char| c.is_whitespace() || "&#)>\"<]".contains(c))
                .unwrap_or(rest.len());
            if let Ok(id) = percent_encoding::percent_decode_str(&rest[..end]).decode_utf8()
                && !id.is_empty()
            {
                found.insert((kind, id.into_owned()));
            }
        }
    }
    found
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LinkedPagesQuery {
    #[param(inline)]
    pub kind: Linked,
    /// the mails' Message-IDs (without `<>`), or the UIDs of the events, tasks or contacts; at most 200
    #[serde(default)]
    pub id: Vec<String>,
}

/// The pages of the user's wikis that link to one of these mails, events, tasks or contacts, each once, the last changed
/// first. A link names the thing by an id of its own, so the caller needs no such thing.
#[utoipa::path(
    get,
    path = "/linked-pages",
    params(LinkedPagesQuery),
    responses(
        (status = 200, body = Vec<LinkingPage>),
        (status = 400, body = ApiError, description = "more than 200 ids"),
        (status = 500, description = "the wiki could not be read (plain text)")
    )
)]
pub async fn get_linked_pages(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<LinkedPagesQuery>,
) -> Response {
    if q.id.len() > MAX_IDS {
        return (StatusCode::BAD_REQUEST, Json(ApiError::new("too many ids"))).into_response();
    }
    let pages = state
        .wiki_links
        .to(&state.wiki, &state.db, &user.user_id, q.kind, q.id);
    match pages.await {
        Ok(pages) => Json(pages).into_response(),
        Err(e) => {
            eprintln!("[wiki] pages linking to something: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "Wiki error").into_response()
        }
    }
}

/// This module's routes, for signed-in users, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_linked_pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_links_of_a_text() {
        let text = "[a](/mail/?mid=a%40x) <https://c.example/de/calendar/?uid=e1&on=2026-12-01> \
                    [t](/tasks/?uid=t%2F1) [c](/contacts/?uid=c) /mail/?mid= [w](/wiki/?path=x)";
        let id = |kind, id: &str| (kind, id.to_owned());
        assert_eq!(
            links_in(text),
            HashSet::from([
                id(Linked::Mail, "a@x"),
                id(Linked::Event, "e1"),
                id(Linked::Task, "t/1"),
                id(Linked::Contact, "c"),
            ])
        );
    }
}
