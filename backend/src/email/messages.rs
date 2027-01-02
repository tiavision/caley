use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use chrono::{Datelike, Duration, Utc};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::undo;
use crate::api::ApiError;
use crate::display_text::clean_opt;
use crate::email_db::{self, jmap_db};
use crate::email_sync::eml_path;
use crate::imap_client;
use crate::jmap;
use crate::oidc::{AppState, CurrentUser};
use crate::sse::SseMessage;

// ── Messages ──────────────────────────────────────────────────────────────────

/// A page of a mailbox (`account_id` + `mailbox`) or of a virtual folder (`folder_id`), newest first.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListMessagesQuery {
    /// the account of `mailbox` (required without `folder_id`)
    pub account_id: Option<String>,
    /// the IMAP mailbox name (required without `folder_id`)
    pub mailbox: Option<String>,
    /// a virtual folder instead of a mailbox
    pub folder_id: Option<String>,
    /// page size, default 50, at most 200
    pub limit: Option<i64>,
    /// keyset cursor: `sent_at` of the row the page starts after (or before, `backward`)
    pub cursor_sent_at: Option<i64>,
    /// keyset cursor: `rowid` of that row (no cursor without it)
    pub cursor_rowid: Option<i64>,
    /// `forward` (default: older than the cursor), `backward` (newer) or `last` (the oldest page)
    pub direction: Option<String>,
    /// rows to skip instead of a cursor
    pub offset: Option<i64>,
    /// `true`: as conversations, the one with the newest mail first, unless the user has switched them off
    /// (`PUT /email/conversations`; the list is then as without this, `conversation` null). `limit`, `offset` (no cursor) and `total` then
    /// count conversations, and `messages` has all mails of the page's, one conversation after the other, newest mail
    /// first, then those that are in other mailboxes (`elsewhere`). In Junk, Trash and Drafts each mail is one
    pub conversations: Option<bool>,
}

/// A page of messages (list rows: no body, no attachments).
#[derive(serde::Serialize, ToSchema)]
pub struct MessagesResponse {
    pub messages: Vec<Message>,
    /// the number of messages (or conversations) in the mailbox or folder
    pub total: i64,
}

/// A message, as the list, search and the message endpoint send it.
#[derive(serde::Serialize, ToSchema)]
pub struct Message {
    pub uid: i64,
    pub account_id: String,
    pub mailbox: String,
    /// the cache row; with `sent_at` the list's keyset cursor
    pub rowid: i64,
    #[schema(required)]
    pub message_id: Option<String>,
    #[schema(required)]
    pub thread_id: Option<String>,
    /// the From header, for display (`Name <addr>`; without control, bidirectional and invisible format
    /// characters, as `to`, `cc`, `reply_to` and `subject`)
    #[schema(required)]
    pub from: Option<String>,
    /// the sender's address (lowercased): the From header's single mailbox, read from the cached source; null when
    /// From has no mailbox or more than one, or the source is not cached. What a sender's keys are bound to, never
    /// `from`. GET /email/message only; null in lists
    #[schema(required)]
    pub from_address: Option<String>,
    /// what the user's own data says of `from_address` (phishing hints); null when `from_address` is. GET
    /// /email/message only; null in lists
    #[schema(required)]
    pub sender: Option<super::sender::SenderFacts>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub reply_to: Vec<String>,
    /// whom it also went to, unseen by the others: in the user's own copy of a sent mail, and in drafts. GET
    /// /email/message only; empty in lists
    pub bcc: Vec<String>,
    /// the mails the conversation had before this one (`<id>` list, space-separated), for an answer's References. GET
    /// /email/message only; null in lists
    #[schema(required)]
    pub references: Option<String>,
    #[schema(required)]
    pub subject: Option<String>,
    /// Unix seconds
    #[schema(required)]
    pub sent_at: Option<i64>,
    /// IMAP flags (`\Seen`, `\Flagged`, ...)
    pub flags: Vec<String>,
    pub has_attachments: bool,
    /// whether the body was cached (GET /email/message only; false in lists). The reader reads the body from the
    /// message's source (`/email/message/raw`).
    pub body_cached: bool,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_encrypted: bool,
    pub is_signed: bool,
    /// GET /email/message only; empty in lists
    pub attachments: Vec<Attachment>,
    /// what editing a draft needs beyond the rest: for a draft (`\\Draft`, or in a drafts mailbox) in GET
    /// /email/message; null otherwise and in lists
    #[schema(required)]
    pub draft: Option<DraftFields>,
    /// the same number for the mails of one conversation; GET /email/messages with `conversations` only, null otherwise
    #[schema(required)]
    pub conversation: Option<i64>,
    /// with `conversation`: a mail of it that is not in the mailbox or folder listed (an answer in Sent, say)
    pub elsewhere: bool,
}

/// A draft's fields that only its source has.
#[derive(serde::Serialize, ToSchema)]
pub struct DraftFields {
    /// the Bcc a draft keeps, `Name <addr>` as `to`
    pub bcc: Vec<String>,
    /// the message it answers, `<id>`
    #[schema(required)]
    pub in_reply_to: Option<String>,
    /// `<id>` list, space-separated
    #[schema(required)]
    pub references: Option<String>,
    /// the message it passes on, `<id>`
    #[schema(required)]
    pub forwards: Option<String>,
}

/// An attachment of a message (GET /email/attachment downloads it).
#[derive(serde::Serialize, ToSchema)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    /// bytes
    pub size: i64,
    /// the Content-ID of an inline part (`cid:` images)
    #[schema(required)]
    pub content_id: Option<String>,
}

/// A message of a conversation.
#[derive(serde::Serialize, ToSchema)]
pub struct ThreadNode {
    pub uid: i64,
    pub account_id: String,
    pub mailbox: String,
    #[schema(required)]
    pub message_id: Option<String>,
    /// the message this one replies to (its Message-ID)
    #[schema(required)]
    pub parent_message_id: Option<String>,
    #[schema(required)]
    pub from: Option<String>,
    #[schema(required)]
    pub subject: Option<String>,
    /// Unix seconds
    #[schema(required)]
    pub sent_at: Option<i64>,
    pub is_read: bool,
}

/// The conversation of a message, oldest first, one entry per Message-ID.
#[derive(serde::Serialize, ToSchema)]
pub struct ThreadResponse {
    pub messages: Vec<ThreadNode>,
}

/// Search results (a page; no `total`).
#[derive(serde::Serialize, ToSchema)]
pub struct SearchResponse {
    pub messages: Vec<Message>,
    /// whether there are more results past this page, in the direction asked for
    pub has_more: bool,
}

/// Addresses seen in the user's mail that contain the query.
#[derive(serde::Serialize, ToSchema)]
pub struct AddrSuggestions {
    pub addrs: Vec<String>,
}

#[derive(serde::Serialize, ToSchema)]
pub struct TrashEmptied {
    /// the number of messages deleted
    pub deleted: usize,
}

fn parse_direction(s: Option<&str>) -> email_db::PageDirection {
    match s {
        Some("backward") => email_db::PageDirection::Backward,
        Some("last") => email_db::PageDirection::Last,
        _ => email_db::PageDirection::Forward,
    }
}

fn parse_cursor(sent_at: Option<i64>, rowid: Option<i64>) -> Option<email_db::PageCursor> {
    rowid.map(|r| email_db::PageCursor { sent_at, rowid: r })
}

/// A page of a mailbox or virtual folder.
#[utoipa::path(
    get,
    path = "/email/messages",
    params(ListMessagesQuery),
    responses(
        (status = 200, body = MessagesResponse),
        (status = 400, description = "neither `folder_id` nor `account_id` and `mailbox` (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn list_messages(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<ListMessagesQuery>,
) -> impl IntoResponse {
    // at least 1: a page of none would divide by zero (`direction=last`) and `LIMIT -1` is every row
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let cursor = parse_cursor(q.cursor_sent_at, q.cursor_rowid);
    let direction = parse_direction(q.direction.as_deref());
    let offset = q.offset.map(|o| o.max(0));

    let conversations = q.conversations.unwrap_or(false)
        && crate::db::groups_mails(&state.db, &user.user_id)
            .await
            .unwrap_or(true);

    let result = if let Some(folder_id) = q.folder_id {
        if conversations {
            let folder = email_db::Folder::Virtual {
                user_id: &user.user_id,
                folder_id: &folder_id,
            };
            return conversations_page(&state, folder, limit, offset).await;
        }
        email_db::list_messages_virtual(
            &state.db,
            &user.user_id,
            &folder_id,
            limit,
            cursor,
            direction,
            offset,
        )
        .await
    } else {
        let account_id = match q.account_id {
            Some(id) => id,
            None => {
                return (StatusCode::BAD_REQUEST, "account_id or folder_id required")
                    .into_response();
            }
        };
        let mailbox = match q.mailbox {
            Some(mb) => mb,
            None => return (StatusCode::BAD_REQUEST, "mailbox required").into_response(),
        };
        let account = match super::owned_account(&state, &user.user_id, &account_id).await {
            Ok(account) => account,
            Err(response) => return response,
        };
        if conversations {
            let folder = email_db::Folder::Mailbox(account.id(), &mailbox);
            return conversations_page(&state, folder, limit, offset).await;
        }
        email_db::list_messages(
            &state.db,
            account.id(),
            &mailbox,
            limit,
            cursor,
            direction,
            offset,
        )
        .await
    };

    match result {
        Ok((messages, total)) => {
            let messages = messages.iter().map(message_to_json).collect();
            Json(MessagesResponse { messages, total }).into_response()
        }
        Err(e) => {
            eprintln!("[email] list_messages error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
    }
}

/// Whether the user's mail lists are shown as conversations.
#[derive(Deserialize, ToSchema)]
pub struct ConversationsBody {
    pub on: bool,
}

/// The user's setting: mail lists as conversations, or mail by mail (`GET /user`'s `group_mails`).
#[utoipa::path(
    put,
    path = "/email/conversations",
    request_body = ConversationsBody,
    responses(
        (status = 200, body = crate::api::StatusOk),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn set_conversations(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<ConversationsBody>,
) -> impl IntoResponse {
    match crate::db::set_groups_mails(&state.db, &user.user_id, body.on).await {
        Ok(()) => Json(crate::api::StatusOk::OK).into_response(),
        Err(e) => {
            eprintln!("[email] set_conversations error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
    }
}

async fn conversations_page(
    state: &AppState,
    folder: email_db::Folder<'_>,
    limit: i64,
    offset: Option<i64>,
) -> axum::response::Response {
    match email_db::list_conversations(&state.db, folder, limit, offset.unwrap_or(0)).await {
        Ok((messages, total)) => {
            let messages = messages
                .iter()
                .map(|m| Message {
                    conversation: Some(m.conversation),
                    elsewhere: m.elsewhere,
                    ..message_to_json(&m.message)
                })
                .collect();
            Json(MessagesResponse { messages, total }).into_response()
        }
        Err(e) => {
            eprintln!("[email] list_conversations error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
    }
}

/// Where a message lives.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GetMessageQuery {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
}

/// A message with its cached body and attachments.
#[utoipa::path(
    get,
    path = "/email/message",
    params(GetMessageQuery),
    responses(
        (status = 200, body = Message),
        (status = 404, description = "no such account or message (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn get_message(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<GetMessageQuery>,
) -> impl IntoResponse {
    let account = match super::owned_account(&state, &user.user_id, &q.account_id).await {
        Ok(account) => account,
        Err(response) => return response,
    };

    match email_db::get_message(&state.db, account.id(), &q.mailbox, q.uid).await {
        Ok(Some(mut msg)) => {
            if msg.reply_to_addrs.is_none() {
                msg.reply_to_addrs = backfill_reply_to(&state, account.id(), &q).await;
            }
            let attachments =
                email_db::list_attachments(&state.db, account.id(), &q.mailbox, q.uid)
                    .await
                    .unwrap_or_default();
            let render_body =
                email_db::get_message_render_body(&state.db, account.id(), &q.mailbox, q.uid)
                    .await
                    .unwrap_or_default();
            let mut json =
                message_to_json_with_attachments(&msg, &attachments, render_body.as_ref());
            let head = load_eml_head(&state.data_dir, account.id(), &q.mailbox, q.uid).await;
            let is_draft = json.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Draft"))
                || email_db::mailbox_kind(&q.mailbox) == "drafts";
            if let Some(head) = head.as_deref() {
                let f = imap_client::draft_fields(head);
                json.bcc = f.bcc.clone();
                json.references = f.references.clone();
                if is_draft {
                    json.draft = Some(DraftFields {
                        bcc: f.bcc,
                        in_reply_to: f.in_reply_to,
                        references: f.references,
                        forwards: f.forwards,
                    });
                }
            }
            let sender = head.as_deref().and_then(imap_client::single_sender_mailbox);
            if let (Some(head), Some((address, name))) = (head.as_deref(), sender) {
                json.sender = super::sender::sender_facts(
                    &state,
                    &user.user_id,
                    &account,
                    &msg,
                    &address,
                    name.as_deref(),
                    head,
                )
                .await;
                json.from_address = Some(address);
            }
            Json(json).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "message not found").into_response(),
        Err(e) => {
            eprintln!("[email] get_message error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
    }
}

/// Parses Reply-To from the cached .eml for rows synced before the column existed.
async fn backfill_reply_to(
    state: &AppState,
    account: email_db::MailAccountId<'_>,
    q: &GetMessageQuery,
) -> Option<String> {
    let raw = load_raw_eml(&state.data_dir, account, &q.mailbox, q.uid).await?;
    let addrs = serde_json::to_string(&crate::imap_client::parse_reply_to(&raw)).ok()?;
    if let Err(e) =
        email_db::set_message_reply_to(&state.db, account, &q.mailbox, q.uid, &addrs).await
    {
        eprintln!("[email] reply_to backfill error: {e}");
    }
    Some(addrs)
}

async fn load_raw_eml(
    data_dir: &std::path::Path,
    account: email_db::MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Option<Vec<u8>> {
    let account_id = account.as_str();
    let path = eml_path(data_dir, account, mailbox, uid);
    match super::source::with_source(path, |raw| raw.to_vec()).await {
        Ok(raw) => Some(raw),
        Err(super::source::SourceError::Missing) => None,
        Err(e) => {
            eprintln!("[email] raw_eml {account_id}/{mailbox}/{uid}: {e}");
            None
        }
    }
}

/// The start of a message's cached source, enough for its header section (`imap_client::single_sender_mailbox`
/// checks that the section ends in it): decompressed only that far.
pub(crate) async fn load_eml_head(
    data_dir: &std::path::Path,
    account: email_db::MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Option<Vec<u8>> {
    use std::io::Read;
    const LIMIT: u64 = 256 * 1024;
    let compressed = tokio::fs::read(eml_path(data_dir, account, mailbox, uid))
        .await
        .ok()?;
    let mut head = Vec::new();
    zstd::stream::read::Decoder::new(compressed.as_slice())
        .ok()?
        .take(LIMIT)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

/// Which message's source, and whether its large attachments are left out.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RawMessageQuery {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
    /// leave out the bodies of attachments larger than this many bytes (encoded): a cut message (sinter-mail's
    /// "Large attachments: cut messages"), the cuts in the `Mail-Holes` header. Inline images count from 512 KiB
    /// (or this, if larger).
    #[serde(default)]
    pub omit: Option<usize>,
}

/// The message's MIME source, as the reader reads it (sinter-mail's `mail.mime`). With `omit`, a cut message: the
/// bodies of large attachments left out, where they were in `Mail-Holes` (JSON, `[{ start, end, size }]`, offsets of
/// the whole message, `size` decoded). Without it the whole message, which answers a `Range` (one range of bytes,
/// `If-Range` with its `ETag`), so a cut body is fetched when it is opened. Both carry the whole message's `ETag`.
#[utoipa::path(
    get,
    path = "/email/message/raw",
    params(RawMessageQuery),
    responses(
        (status = 200, body = crate::api::Binary, content_type = "message/rfc822", description = "the cached .eml, or with `omit` the cut message",
         headers(("ETag" = String, description = "the whole message's"), ("Mail-Holes" = String, description = "with `omit`: the cuts (JSON)"))),
        (status = 206, body = crate::api::Binary, content_type = "application/octet-stream", description = "the range of the whole message a `Range` asked for"),
        (status = 404, description = "no such account or no cached source (plain text)"),
        (status = 416, description = "a range outside the message (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn get_raw_message(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<RawMessageQuery>,
    headers: axum::http::HeaderMap,
) -> Response {
    let account = match super::owned_account(&state, &user.user_id, &q.account_id).await {
        Ok(account) => account,
        Err(response) => return response,
    };

    // the cut, the digest and the copy are work on the whole message: off the async workers with the reading
    let path = eml_path(&state.data_dir, account.id(), &q.mailbox, q.uid);
    let omit = q.omit;
    match super::source::with_source(path, move |raw| raw_response(raw, omit, &headers)).await {
        Ok(response) => response,
        Err(e) => {
            if !matches!(e, super::source::SourceError::Missing) {
                let account_id = account.id().as_str();
                eprintln!(
                    "[email] raw message {account_id}/{}/{}: {e}",
                    q.mailbox, q.uid
                );
            }
            (StatusCode::NOT_FOUND, "message source not found").into_response()
        }
    }
}

/// The policy of a raw message's responses: a sandbox (an opaque origin, no script) that loads nothing.
pub(crate) const RAW_CSP: &str = "sandbox; default-src 'none'";

/// The response of `get_raw_message` for the whole message `raw`.
fn raw_response(raw: &[u8], omit: Option<usize>, request: &axum::http::HeaderMap) -> Response {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(raw);
    let etag = format!(
        "\"{}\"",
        digest[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let common = [
        (header::CACHE_CONTROL, "private, no-store".to_owned()),
        (
            header::HeaderName::from_static("x-content-type-options"),
            "nosniff".to_owned(),
        ),
        (header::ETAG, etag.clone()),
        // read by the app with fetch(), which neither header affects; a browser that would ever show the message
        // as a page gets an opaque origin without script, and a download
        (header::CONTENT_SECURITY_POLICY, RAW_CSP.to_owned()),
        (header::CONTENT_DISPOSITION, "attachment".to_owned()),
    ];

    if let Some(over) = omit {
        let options = super::cut::CutOptions {
            over,
            related_over: over.max(512 * 1024),
            ..Default::default()
        };
        let (cut, holes) = super::cut::cut(raw, &options);
        let holes = serde_json::to_string(&holes).unwrap_or_else(|_| "[]".to_owned());
        return (
            common,
            [
                (header::CONTENT_TYPE, "message/rfc822".to_owned()),
                (header::HeaderName::from_static("mail-holes"), holes),
            ],
            cut,
        )
            .into_response();
    }

    let range = request.get(header::RANGE).and_then(|v| v.to_str().ok());
    let current = request
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v == etag);
    if let (Some(range), true) = (range, current) {
        return match byte_range(range, raw.len()) {
            Some((from, to)) => (
                StatusCode::PARTIAL_CONTENT,
                common,
                [
                    (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                    (
                        header::CONTENT_RANGE,
                        format!("bytes {from}-{to}/{}", raw.len()),
                    ),
                ],
                raw[from..=to].to_vec(),
            )
                .into_response(),
            None => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{}", raw.len()))],
                "range not satisfiable",
            )
                .into_response(),
        };
    }
    (
        common,
        [
            (header::CONTENT_TYPE, "message/rfc822".to_owned()),
            (header::ACCEPT_RANGES, "bytes".to_owned()),
        ],
        raw.to_vec(),
    )
        .into_response()
}

/// One range of a `Range: bytes=…` header (`a-b`, `a-`, `-n`) within `len` bytes: its first and last byte.
fn byte_range(value: &str, len: usize) -> Option<(usize, usize)> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    let (from, to) = if a.is_empty() {
        let n: usize = b.parse().ok()?;
        (len.checked_sub(n.min(len)).filter(|_| n > 0)?, len - 1)
    } else {
        let from: usize = a.parse().ok()?;
        let to = if b.is_empty() {
            len - 1
        } else {
            b.parse::<usize>().ok()?.min(len - 1)
        };
        (from, to)
    };
    (from <= to && from < len).then_some((from, to))
}

/// The conversation of a message.
#[utoipa::path(
    get,
    path = "/email/thread",
    params(GetMessageQuery),
    responses(
        (status = 200, body = ThreadResponse),
        (status = 404, description = "no such account (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn get_thread(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<GetMessageQuery>,
) -> impl IntoResponse {
    let account = match super::owned_account(&state, &user.user_id, &q.account_id).await {
        Ok(account) => account,
        Err(response) => return response,
    };

    match email_db::list_thread_messages(&state.db, account.id(), &q.mailbox, q.uid).await {
        Ok(messages) => {
            let messages = dedupe_thread_messages(messages, &q.account_id, &q.mailbox, q.uid);
            let messages = messages.iter().map(thread_message_to_json).collect();
            Json(ThreadResponse { messages }).into_response()
        }
        Err(e) => {
            eprintln!("[email] get_thread error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
        }
    }
}

/// One row per message of a thread: copies of a message (in several mailboxes) are one. Rows are copies only when
/// their Message-ID, sender (`from_addr`, the From header as parsed) and Date all match, since a Message-ID is
/// whatever the sender writes: a mail carrying another's Message-ID is shown beside it, never instead of it. Of
/// copies the open message is kept, else the one cached first.
fn dedupe_thread_messages(
    mut messages: Vec<email_db::MessageRow>,
    account_id: &str,
    mailbox: &str,
    uid: u32,
) -> Vec<email_db::MessageRow> {
    messages.sort_by_key(|m| m.rowid);
    let mut result: Vec<email_db::MessageRow> = Vec::new();
    let mut copies: HashMap<(String, Option<String>, Option<i64>), usize> = HashMap::new();
    for message in messages {
        let is_open_message = message.account_id == account_id
            && message.mailbox == mailbox
            && message.uid == uid as i64;
        if let Some(message_id) = message.message_id.clone() {
            let key = (message_id, message.from_addr.clone(), message.sent_at);
            if let Some(&index) = copies.get(&key) {
                if is_open_message {
                    result[index] = message;
                }
                continue;
            }
            copies.insert(key, result.len());
        }
        result.push(message);
    }
    result.sort_by_key(|m| (m.sent_at.is_none(), m.sent_at.unwrap_or_default(), m.rowid));
    result
}

// ── Flags, moves, deletions ───────────────────────────────────────────────────
//
// One message (the reader, a dragged row) or many (the list's bulk menu): both run `apply`, which makes the
// changes of one account's messages on its IMAP server over one connection, then in the cache, and reports each
// with `email_updated` / `email_removed` (and `emails_refetch` for a move's destination). What the
// server refuses stays in the cache as it was, and the answer says so.

/// A message: its account, mailbox and UID.
#[derive(Clone, PartialEq, Deserialize, serde::Serialize, ToSchema)]
pub struct MessageRef {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
}

/// What happens to one message.
enum Change {
    Flags {
        flags: Vec<String>,
        set: bool,
    },
    Move {
        dest: String,
    },
    /// to the account's archive (`apply_bulk` says which)
    Archive,
    /// to the account's trash (made when it has none); deleted outright in it, or when the server makes none
    Delete,
    /// reported as spam (`$Junk`, to the junk mailbox) or as not spam (`$NotJunk`, to the inbox): the keywords RFC 5788
    /// registers for this, which servers' spam filters learn from, as from the move itself
    Report {
        spam: bool,
        dest: String,
    },
}

impl Change {
    /// The keywords a report sets and the one it clears.
    fn report_keywords(spam: bool) -> ([String; 1], [String; 1]) {
        let (junk, not_junk) = ("$Junk".to_owned(), "$NotJunk".to_owned());
        if spam {
            ([junk], [not_junk])
        } else {
            ([not_junk], [junk])
        }
    }
}

/// The messages' accounts, each looked up once, with the indices of its messages. The messages of an account that
/// does not exist (or could not be read) go to `failed`.
async fn accounts_of(
    state: &AppState,
    user_id: &str,
    refs: &[&MessageRef],
    failed: &mut Vec<MessageRef>,
) -> Vec<(email_db::ImapAccountRow, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        match groups.iter_mut().find(|(id, _)| *id == r.account_id) {
            Some((_, idx)) => idx.push(i),
            None => groups.push((r.account_id.clone(), vec![i])),
        }
    }
    let mut out = Vec::new();
    for (account_id, idx) in groups {
        match email_db::get_account(&state.db, &account_id, user_id, &state.encryption_key).await {
            Ok(Some(account)) => out.push((account, idx)),
            other => {
                if let Err(e) = other {
                    eprintln!("[email] account lookup: {e}");
                }
                failed.extend(idx.iter().map(|&i| refs[i].clone()));
            }
        }
    }
    out
}

/// Makes the changes of one account's messages: on the server, in the cache, and in the server events. Answers the
/// messages that were moved, as `undo.rs` needs them.
async fn apply(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    changes: Vec<(MessageRef, Change)>,
) -> Applied {
    // A deletion outside the trash is a move to it.
    let in_trash = |mailbox: &str, trash: &Option<String>| {
        trash.as_deref() == Some(mailbox) || (!account.is_jmap() && is_trash_mailbox_name(mailbox))
    };
    let trash = if changes
        .iter()
        .any(|(m, c)| matches!(c, Change::Delete) && !in_trash(&m.mailbox, &None))
    {
        match mailbox_for(state, user_id, account, "trash").await {
            Ok(trash) => trash,
            Err(e) => {
                // (without an answer nothing is deleted for good: the messages stay)
                eprintln!("[email] looking for the trash: {e:#}");
                let refused: Vec<MessageRef> = changes.into_iter().map(|(m, _)| m).collect();
                still_there(state, user_id, &refused);
                return Applied {
                    moved: Vec::new(),
                    refused,
                };
            }
        }
    } else {
        None
    };
    let changes: Vec<(MessageRef, Change)> = changes
        .into_iter()
        .map(|(m, c)| match (c, &trash) {
            (Change::Delete, Some(t)) if !in_trash(&m.mailbox, &trash) => {
                (m, Change::Move { dest: t.clone() })
            }
            (c, _) => (m, c),
        })
        .collect();

    let mut moved = Vec::new();
    for (m, change) in &changes {
        let (dest, report) = match change {
            Change::Move { dest } => (dest, false),
            Change::Report { dest, .. } => (dest, true),
            Change::Flags { .. } | Change::Delete | Change::Archive => continue,
        };
        moved.extend(undo::before(state, account, m, dest, report).await);
    }
    // what the server did not do cannot be undone either
    let mut refused: HashSet<(String, u32)> = HashSet::new();
    let refuse = |m: &MessageRef| (m.mailbox.clone(), m.uid);

    if state.demo_mode {
        // the cache alone
        for (m, change) in &changes {
            if let Change::Move { dest } | Change::Report { dest, .. } = change
                && let Err(e) = demo_move(state, user_id, account, m, dest).await
            {
                eprintln!("[demo] moving {} {}: {e}", m.mailbox, m.uid);
                refused.insert(refuse(m));
            }
        }
    } else if account.is_jmap() {
        refused = apply_on_jmap(state, user_id, account, &changes).await;
    } else {
        match imap_client::connect(
            &state.email_sync_manager.servers,
            &account.host,
            account.port as u16,
            &account.username,
            &account.password,
        )
        .await
        {
            Ok(mut session) => {
                let mut selected: Option<&str> = None;
                for (m, change) in &changes {
                    if selected != Some(m.mailbox.as_str()) {
                        if let Err(e) = imap_client::select_mailbox(&mut session, &m.mailbox).await
                        {
                            eprintln!("[email] select {}: {e}", m.mailbox);
                            selected = None;
                            refused.insert(refuse(m));
                            continue;
                        }
                        selected = Some(m.mailbox.as_str());
                    }
                    let result = match change {
                        Change::Flags { flags, set } => {
                            let flags: Vec<&str> = flags.iter().map(|s| s.as_str()).collect();
                            imap_client::set_flags(&mut session, m.uid, &flags, *set).await
                        }
                        Change::Move { dest } => {
                            imap_client::move_message_on_server(&mut session, m.uid, dest).await
                        }
                        Change::Archive => Ok(()),
                        Change::Delete => imap_client::delete_on_server(&mut session, m.uid).await,
                        Change::Report { spam, dest } => {
                            let (set, clear) = Change::report_keywords(*spam);
                            // a server that keeps no keywords still learns from the move
                            for (flags, on) in [(&set, true), (&clear, false)] {
                                let flags: Vec<&str> = flags.iter().map(|s| s.as_str()).collect();
                                if let Err(e) =
                                    imap_client::set_flags(&mut session, m.uid, &flags, on).await
                                {
                                    eprintln!("[email] keywords of {} {}: {e}", m.mailbox, m.uid);
                                }
                            }
                            imap_client::move_message_on_server(&mut session, m.uid, dest).await
                        }
                    };
                    if let Err(e) = result {
                        eprintln!("[email] change of {} {}: {e}", m.mailbox, m.uid);
                        refused.insert(refuse(m));
                    }
                }
                let _ = session.logout().await;
            }
            Err(e) => {
                eprintln!("[email] connect for a message change: {e}");
                refused.extend(changes.iter().map(|(m, _)| refuse(m)));
            }
        }
    }
    moved.retain(|m| !refused.contains(&refuse(&m.from)));
    // The cache keeps what the server did not do as it was: on JMAP nothing would ever put it back, since nothing
    // changed there.
    let (kept, changes): (Vec<_>, Vec<_>) = changes
        .into_iter()
        .partition(|(m, _)| refused.contains(&refuse(m)));
    let refused: Vec<MessageRef> = kept.into_iter().map(|(m, _)| m).collect();
    still_there(state, user_id, &refused);

    // IMAP: what is read again at once (JMAP's sync is asked for in `apply_on_jmap`). The cache has a moved message
    // again only once its new mailbox is synced, and until then no link finds it; where the server refused something,
    // the cache may be behind it.
    let mut resync: Vec<String> = Vec::new();
    if !state.demo_mode && !account.is_jmap() {
        let moved_to = changes.iter().filter_map(|(_, change)| match change {
            Change::Move { dest } | Change::Report { dest, .. } => Some(dest),
            Change::Flags { .. } | Change::Delete | Change::Archive => None,
        });
        for mailbox in refused.iter().map(|m| &m.mailbox).chain(moved_to) {
            if !resync.contains(mailbox) {
                resync.push(mailbox.clone());
            }
        }
    }

    let mut refetch: Vec<String> = Vec::new();
    for (m, change) in changes {
        match change {
            Change::Flags { flags, set } => {
                cache_flags(state, user_id, account.id(), m, &flags, set).await
            }
            Change::Move { dest } | Change::Report { dest, .. } => {
                cache_remove(state, user_id, account.id(), m).await;
                if !refetch.contains(&dest) {
                    refetch.push(dest);
                }
            }
            Change::Archive => {}
            Change::Delete => cache_remove(state, user_id, account.id(), m).await,
        }
    }
    for mailbox in refetch {
        state.sse_broadcaster.send(
            user_id,
            SseMessage::EmailsRefetch {
                account_id: account.account_id.clone(),
                mailbox,
            },
        );
    }
    for mailbox in resync {
        state.email_sync_manager.trigger(
            &account.account_id,
            crate::email_sync::EmailSyncTrigger::Mailbox(mailbox),
        );
    }
    Applied { moved, refused }
}

/// What `apply` did.
struct Applied {
    /// for the undo
    moved: Vec<undo::Moved>,
    /// what the server refused, or could not be asked for: unchanged
    refused: Vec<MessageRef>,
}

/// Has the lists read these messages' mailboxes again: a page may show them changed already.
fn still_there(state: &AppState, user_id: &str, messages: &[MessageRef]) {
    let mailboxes: HashSet<(&str, &str)> = messages
        .iter()
        .map(|m| (m.account_id.as_str(), m.mailbox.as_str()))
        .collect();
    for (account_id, mailbox) in mailboxes {
        state.sse_broadcaster.send(
            user_id,
            SseMessage::EmailsRefetch {
                account_id: account_id.to_owned(),
                mailbox: mailbox.to_owned(),
            },
        );
    }
}

/// The account's mailbox for `kind`, `archive` or `trash`: the one it has, else one made on its server; `None` when that
/// refuses. An error: the server could not be asked.
async fn mailbox_for(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    kind: &str,
) -> anyhow::Result<Option<String>> {
    let cached = async || {
        if account.is_jmap() {
            let found = jmap_db::jmap_mailbox_by_role(&state.db, &account.account_id, kind).await?;
            if let Some((_, name)) = found {
                return Ok(Some(name));
            }
        }
        if kind == "trash" {
            email_db::find_trash_mailbox(&state.db, account.id()).await
        } else {
            email_db::find_archive_mailbox(&state.db, account.id()).await
        }
    };
    if let Some(name) = cached().await? {
        return Ok(Some(name));
    }
    let name = if kind == "trash" { "Trash" } else { "Archive" };
    if !state.demo_mode && account.is_jmap() {
        let client = state
            .email_sync_manager
            .jmap_client(account, user_id)
            .await?;
        if !client.create_mailbox(name, kind).await? {
            return Ok(None);
        }
        state
            .email_sync_manager
            .jmap_sync(account, user_id, None)
            .await?;
        return cached().await;
    }
    let made = if state.demo_mode {
        Some(name.to_owned())
    } else {
        let servers = &state.email_sync_manager.servers;
        imap_client::find_or_create_mailbox(servers, account, kind).await?
    };
    if let Some(name) = &made {
        // (the next sync reads its delimiter, and what it is for)
        email_db::note_mailbox(&state.db, account.id(), name).await?;
        state.sse_broadcaster.send(
            user_id,
            SseMessage::MailboxesChanged {
                account_id: account.account_id.clone(),
            },
        );
    }
    Ok(made)
}

/// Demo mode moves a message in the cache alone: its copy in `dest`, with a new UID. The caller drops the old one.
pub(super) async fn demo_move(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    m: &MessageRef,
    dest: &str,
) -> anyhow::Result<()> {
    let row = email_db::get_message(&state.db, account.id(), &m.mailbox, m.uid).await?;
    let flags = json_strings(row.as_ref().and_then(|row| row.flags.as_deref()));
    let raw = load_raw_eml(&state.data_dir, account.id(), &m.mailbox, m.uid)
        .await
        .ok_or_else(|| anyhow::anyhow!("no source"))?;
    super::send::store_demo(state, user_id, account, dest, &raw, &flags).await
}

/// Makes the changes on a JMAP server (Email/set); failures are logged, as IMAP's are, and answered: the messages
/// (mailbox, UID) that stayed as they were. The server's push then syncs the account, which gives a moved message its
/// UID in the destination.
async fn apply_on_jmap(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    changes: &[(MessageRef, Change)],
) -> HashSet<(String, u32)> {
    let all = || {
        changes
            .iter()
            .map(|(m, _)| (m.mailbox.clone(), m.uid))
            .collect()
    };
    let client = match state.email_sync_manager.jmap_client(account, user_id).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[email] connect for a message change: {e}");
            return all();
        }
    };
    let keywords: Vec<([String; 1], [String; 1])> = changes
        .iter()
        .map(|(_, c)| match c {
            Change::Report { spam, .. } => Change::report_keywords(*spam),
            _ => Default::default(),
        })
        .collect();
    // a report is its keywords and the move, one patch of the email (apply_changes merges them)
    let ops: Vec<(&str, u32, jmap::ops::Change)> = changes
        .iter()
        .zip(&keywords)
        .flat_map(|((m, c), (set, clear))| {
            let ops = match c {
                Change::Flags { flags, set } => {
                    vec![jmap::ops::Change::Flags { flags, set: *set }]
                }
                Change::Move { dest } => vec![jmap::ops::Change::Move { dest }],
                Change::Archive => vec![],
                Change::Delete => vec![jmap::ops::Change::Delete],
                Change::Report { dest, .. } => vec![
                    jmap::ops::Change::Flags {
                        flags: set,
                        set: true,
                    },
                    jmap::ops::Change::Flags {
                        flags: clear,
                        set: false,
                    },
                    jmap::ops::Change::Move { dest },
                ],
            };
            ops.into_iter().map(|op| (m.mailbox.as_str(), m.uid, op))
        })
        .collect();
    let refused =
        match jmap::ops::apply_changes(&client, &state.db, &account.account_id, &ops).await {
            Ok(failed) => failed
                .into_iter()
                .map(|((mailbox, uid), reason)| {
                    eprintln!("[email] change of {mailbox} {uid}: {reason}");
                    (mailbox, uid)
                })
                .collect(),
            Err(e) => {
                eprintln!("[email] JMAP change: {e}");
                all()
            }
        };
    // the moved messages' UIDs in their destinations come with the account's next sync, as does what became of those
    // the server does not know any more
    let refused: HashSet<(String, u32)> = refused;
    if !refused.is_empty()
        || changes
            .iter()
            .any(|(_, c)| matches!(c, Change::Move { .. } | Change::Report { .. }))
    {
        state.email_sync_manager.trigger(
            &account.account_id,
            crate::email_sync::EmailSyncTrigger::Full,
        );
    }
    refused
}

/// Adds or removes flags of a cached message; `email_updated` reports the new flags.
async fn cache_flags(
    state: &AppState,
    user_id: &str,
    account: email_db::MailAccountId<'_>,
    m: MessageRef,
    flags: &[String],
    set: bool,
) {
    let mut current: Vec<String> = email_db::get_message(&state.db, account, &m.mailbox, m.uid)
        .await
        .ok()
        .flatten()
        .and_then(|row| row.flags)
        .and_then(|f| serde_json::from_str(&f).ok())
        .unwrap_or_default();
    if set {
        for f in flags {
            if !current.contains(f) {
                current.push(f.clone());
            }
        }
    } else {
        current.retain(|f| !flags.contains(f));
    }
    let flags_json = serde_json::to_string(&current).unwrap_or_default();
    let _ =
        email_db::update_message_flags(&state.db, account.as_str(), &m.mailbox, m.uid, &flags_json)
            .await;
    state.sse_broadcaster.send(
        user_id,
        SseMessage::EmailUpdated {
            account_id: m.account_id,
            uid: m.uid,
            mailbox: m.mailbox,
            flags: current,
        },
    );
}

/// Drops a message from the cache (its .eml, attachments and row); `email_removed` reports it.
async fn cache_remove(
    state: &AppState,
    user_id: &str,
    account: email_db::MailAccountId<'_>,
    m: MessageRef,
) {
    let _ = tokio::fs::remove_file(eml_path(&state.data_dir, account, &m.mailbox, m.uid)).await;
    let _ =
        email_db::delete_attachments_for_message(&state.db, account.as_str(), &m.mailbox, m.uid)
            .await;
    if let Err(e) = email_db::delete_message(&state.db, account.as_str(), &m.mailbox, m.uid).await {
        eprintln!(
            "[email] {} {} not dropped from the cache: {e}",
            m.mailbox, m.uid
        );
    }
    state.sse_broadcaster.send(
        user_id,
        SseMessage::EmailRemoved {
            account_id: m.account_id,
            uid: m.uid,
            mailbox: m.mailbox,
        },
    );
}

/// Drops messages of a mailbox from the cache (as `cache_remove`): those the server no longer has.
pub(super) async fn remove_cached(
    state: &AppState,
    user_id: &str,
    account: email_db::MailAccountId<'_>,
    mailbox: &str,
    uids: &[u32],
) {
    for &uid in uids {
        let m = MessageRef {
            account_id: account.as_str().to_owned(),
            mailbox: mailbox.to_owned(),
            uid,
        };
        cache_remove(state, user_id, account, m).await;
    }
}

/// Marks the user's copies of the mails that one just sent answers and passes on (bare Message-IDs): `\\Answered` and
/// `$Forwarded`, as other mail programs set them. A copy that has the mark already is left alone.
pub(super) async fn mark_originals(
    state: &AppState,
    user_id: &str,
    answers: Option<&str>,
    forwards: Option<&str>,
) {
    for (id, flag) in [(answers, "\\Answered"), (forwards, "$Forwarded")] {
        let Some(id) = id else { continue };
        let copies = email_db::copies_of(&state.db, user_id, id)
            .await
            .unwrap_or_else(|e| {
                eprintln!("[email] looking for the mail answered: {e}");
                Vec::new()
            });
        let changes = copies
            .into_iter()
            .map(|(account_id, mailbox, uid)| {
                let flags = vec![flag.to_owned()];
                let m = MessageRef {
                    account_id,
                    mailbox,
                    uid,
                };
                (m, Change::Flags { flags, set: true })
            })
            .collect::<Vec<_>>();
        if !changes.is_empty() {
            apply_bulk(state, user_id, changes).await;
        }
    }
}

/// Runs one change per message, grouped by account; the messages whose account is unknown failed.
async fn apply_bulk(
    state: &AppState,
    user_id: &str,
    items: Vec<(MessageRef, Change)>,
) -> BulkResult {
    let mut failed = Vec::new();
    let refs: Vec<&MessageRef> = items.iter().map(|(m, _)| m).collect();
    let groups = accounts_of(state, user_id, &refs, &mut failed).await;
    let mut items: Vec<Option<(MessageRef, Change)>> = items.into_iter().map(Some).collect();
    let mut moved = Vec::new();
    for (account, idx) in groups {
        let mut changes: Vec<(MessageRef, Change)> =
            idx.iter().filter_map(|&i| items[i].take()).collect();
        if changes.iter().any(|(_, c)| matches!(c, Change::Archive)) {
            let archive = mailbox_for(state, user_id, &account, "archive").await;
            let archive = archive.unwrap_or_else(|e| {
                eprintln!("[email] looking for the archive: {e:#}");
                None
            });
            let mut kept = Vec::new();
            for (m, change) in changes {
                match (change, &archive) {
                    (Change::Archive, None) => failed.push(m),
                    // (there already)
                    (Change::Archive, Some(dest)) if *dest == m.mailbox => {}
                    (Change::Archive, Some(dest)) => {
                        kept.push((m, Change::Move { dest: dest.clone() }))
                    }
                    (change, _) => kept.push((m, change)),
                }
            }
            changes = kept;
            if changes.is_empty() {
                continue;
            }
        }
        let applied = apply(state, user_id, &account, changes).await;
        moved.extend(applied.moved);
        failed.extend(applied.refused);
    }
    BulkResult::of(state, user_id, failed, moved)
}

/// Sets or clears IMAP flags on a message.
#[derive(Deserialize, ToSchema)]
pub struct FlagsBody {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
    /// e.g. `\Seen`, `\Flagged`
    pub flags: Vec<String>,
    /// true adds the flags, false removes them
    pub set: bool,
}

/// Sets or clears flags on the server and in the cache; `email_updated` reports the new flags.
#[utoipa::path(
    patch,
    path = "/email/message/flags",
    request_body = FlagsBody,
    responses(
        (status = 200, description = "applied (empty body)"),
        (status = 400, description = "a flag that is neither an IMAP system flag nor a keyword (plain text)"),
        (status = 404, description = "no such account (plain text)"),
        (status = 502, description = "the mail server refused it or could not be reached: nothing was changed (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn update_flags(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<FlagsBody>,
) -> impl IntoResponse {
    if let Err(response) = check_flags(&body.flags) {
        return response;
    }
    let account = match super::owned_account(&state, &user.user_id, &body.account_id).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let m = MessageRef {
        account_id: body.account_id,
        mailbox: body.mailbox,
        uid: body.uid,
    };
    let change = Change::Flags {
        flags: body.flags,
        set: body.set,
    };
    applied_one(&state, &user.user_id, &account, m, change, StatusCode::OK).await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteMessageQuery {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
}

/// Moves a message to the trash (deletes it outright in the trash); `email_removed` reports it.
#[utoipa::path(
    delete,
    path = "/email/message",
    params(DeleteMessageQuery),
    responses(
        (status = 204, description = "deleted"),
        (status = 404, description = "no such account (plain text)"),
        (status = 502, description = "the mail server refused it or could not be reached: nothing was changed (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn delete_message(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<DeleteMessageQuery>,
) -> impl IntoResponse {
    let account = match super::owned_account(&state, &user.user_id, &q.account_id).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let m = MessageRef {
        account_id: q.account_id,
        mailbox: q.mailbox,
        uid: q.uid,
    };
    let done = StatusCode::NO_CONTENT;
    applied_one(&state, &user.user_id, &account, m, Change::Delete, done).await
}

/// Moves a message to another mailbox of its account.
#[derive(Deserialize, ToSchema)]
pub struct MoveMessageBody {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
    pub dest_mailbox: String,
}

/// Moves a message; `email_removed` and `emails_refetch` (of the destination) report it.
#[utoipa::path(
    post,
    path = "/email/message/move",
    request_body = MoveMessageBody,
    responses(
        (status = 204, description = "moved"),
        (status = 404, description = "no such account (plain text)"),
        (status = 502, description = "the mail server refused it or could not be reached: nothing was changed (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn move_message(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<MoveMessageBody>,
) -> impl IntoResponse {
    let account = match super::owned_account(&state, &user.user_id, &body.account_id).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let (m, change) = move_change(body);
    let done = StatusCode::NO_CONTENT;
    applied_one(&state, &user.user_id, &account, m, change, done).await
}

/// Makes one change: `done`, or 502 when the mail server refused it or could not be reached.
async fn applied_one(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    m: MessageRef,
    change: Change,
    done: StatusCode,
) -> Response {
    let applied = apply(state, user_id, account, vec![(m, change)]).await;
    if applied.refused.is_empty() {
        done.into_response()
    } else {
        (
            StatusCode::BAD_GATEWAY,
            "the mail server did not change the message",
        )
            .into_response()
    }
}

fn move_change(body: MoveMessageBody) -> (MessageRef, Change) {
    let m = MessageRef {
        account_id: body.account_id,
        mailbox: body.mailbox,
        uid: body.uid,
    };
    (
        m,
        Change::Move {
            dest: body.dest_mailbox,
        },
    )
}

// ── Bulk ──────────────────────────────────────────────────────────────────────

/// What a bulk change could not do: the messages whose account does not exist, or has no archive and makes none, and
/// those the mail server refused to change or could not be reached for (the others were changed).
#[derive(serde::Serialize, ToSchema)]
pub struct BulkResult {
    pub failed: Vec<MessageRef>,
    /// names what was moved (also to the trash or the junk mailbox), for POST /email/messages/undo; `null` when nothing was
    #[schema(required)]
    pub undo: Option<String>,
    /// how many messages that moves back
    pub moved: usize,
}

impl BulkResult {
    /// Keeps what was moved for its undo.
    fn of(
        state: &AppState,
        user_id: &str,
        failed: Vec<MessageRef>,
        moved: Vec<undo::Moved>,
    ) -> Self {
        Self {
            failed,
            moved: moved.len(),
            undo: state.undos.keep(user_id, moved),
        }
    }
}

/// Sets or clears flags on several messages.
#[derive(Deserialize, ToSchema)]
pub struct BulkFlagsBody {
    pub messages: Vec<MessageRef>,
    /// e.g. `\Seen`, `\Flagged`
    pub flags: Vec<String>,
    /// true adds the flags, false removes them
    pub set: bool,
}

/// Sets or clears flags of several messages (each as PATCH /email/message/flags); `email_updated` reports each.
#[utoipa::path(
    patch,
    path = "/email/messages/flags",
    request_body = BulkFlagsBody,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, description = "more than 2,000 messages, or a flag that is neither an IMAP system flag nor a keyword (plain text)")
    )
)]
pub async fn bulk_flags(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<BulkFlagsBody>,
) -> Response {
    if let Err(response) = check_bulk(body.messages.len()).and(check_flags(&body.flags)) {
        return response;
    }
    let items = body
        .messages
        .into_iter()
        .map(|m| {
            let change = Change::Flags {
                flags: body.flags.clone(),
                set: body.set,
            };
            (m, change)
        })
        .collect();
    Json(apply_bulk(&state, &user.user_id, items).await).into_response()
}

/// The most messages one bulk request changes (a page of the list is at most 200).
const MAX_BULK: usize = 2000;

/// 400 for more than `MAX_BULK` messages.
fn check_bulk(n: usize) -> Result<(), Response> {
    if n > MAX_BULK {
        return Err((StatusCode::BAD_REQUEST, "too many messages").into_response());
    }
    Ok(())
}

/// 400 for a flag a client may not store (`imap_client::is_storable_flag`), before anything reaches a server.
fn check_flags(flags: &[String]) -> Result<(), Response> {
    if !flags.iter().all(|f| imap_client::is_storable_flag(f)) {
        return Err((StatusCode::BAD_REQUEST, "invalid flag").into_response());
    }
    Ok(())
}

/// Moves several messages, each to its `dest_mailbox`.
#[derive(Deserialize, ToSchema)]
pub struct BulkMoveBody {
    pub messages: Vec<MoveOrArchive>,
}

/// A message, and where it goes.
#[derive(Deserialize, ToSchema)]
pub struct MoveOrArchive {
    pub account_id: String,
    pub mailbox: String,
    pub uid: u32,
    /// `null`: to the account's archive, which is made when it has none
    #[serde(default)]
    pub dest_mailbox: Option<String>,
}

/// Moves several messages (each as POST /email/message/move); `email_removed` and `emails_refetch` report them.
#[utoipa::path(
    post,
    path = "/email/messages/move",
    request_body = BulkMoveBody,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, description = "more than 2,000 messages (plain text)")
    )
)]
pub async fn bulk_move(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<BulkMoveBody>,
) -> Response {
    if let Err(response) = check_bulk(body.messages.len()) {
        return response;
    }
    let items = body
        .messages
        .into_iter()
        .map(|m| {
            let change = match m.dest_mailbox {
                Some(dest) => Change::Move { dest },
                None => Change::Archive,
            };
            let m = MessageRef {
                account_id: m.account_id,
                mailbox: m.mailbox,
                uid: m.uid,
            };
            (m, change)
        })
        .collect();
    Json(apply_bulk(&state, &user.user_id, items).await).into_response()
}

/// Several messages.
#[derive(Deserialize, ToSchema)]
pub struct BulkMessagesBody {
    pub messages: Vec<MessageRef>,
}

/// Deletes several messages (each as DELETE /email/message: to the trash, outright in the trash); `email_removed`
/// reports each.
#[utoipa::path(
    post,
    path = "/email/messages/delete",
    request_body = BulkMessagesBody,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, description = "more than 2,000 messages (plain text)")
    )
)]
pub async fn bulk_delete(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<BulkMessagesBody>,
) -> Response {
    if let Err(response) = check_bulk(body.messages.len()) {
        return response;
    }
    let items = body
        .messages
        .into_iter()
        .map(|m| (m, Change::Delete))
        .collect();
    Json(apply_bulk(&state, &user.user_id, items).await).into_response()
}

/// Reports several messages as spam or as not spam.
#[derive(Deserialize, ToSchema)]
pub struct ReportSpamBody {
    pub messages: Vec<MessageRef>,
    /// true: spam (to the account's junk mailbox, `$Junk`); false: not spam (to the inbox, `$NotJunk`)
    pub spam: bool,
}

/// Reports messages as spam (moved to their account's junk mailbox, keyword `$Junk` set and `$NotJunk` cleared) or as
/// not spam (moved to the inbox, the other way round), which teaches the server's spam filter. A message already
/// there gets the keywords alone. `failed`: the messages whose account does not exist or has no junk mailbox.
/// `email_removed` and `emails_refetch` (of the destination) report the moves.
#[utoipa::path(
    post,
    path = "/email/messages/spam",
    request_body = ReportSpamBody,
    responses(
        (status = 200, body = BulkResult),
        (status = 400, description = "more than 2,000 messages (plain text)")
    )
)]
pub async fn report_spam(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<ReportSpamBody>,
) -> Response {
    if let Err(response) = check_bulk(body.messages.len()) {
        return response;
    }
    let mut failed = Vec::new();
    let refs: Vec<&MessageRef> = body.messages.iter().collect();
    let groups = accounts_of(&state, &user.user_id, &refs, &mut failed).await;
    let mut items: Vec<Option<MessageRef>> = body.messages.into_iter().map(Some).collect();
    let mut moved = Vec::new();
    for (account, idx) in groups {
        let messages: Vec<MessageRef> = idx.iter().filter_map(|&i| items[i].take()).collect();
        let Some(dest) = report_destination(&state, &account, body.spam).await else {
            failed.extend(messages);
            continue;
        };
        let changes = messages
            .into_iter()
            .map(|m| {
                if m.mailbox == dest {
                    let (set, clear) = Change::report_keywords(body.spam);
                    vec![
                        (
                            m.clone(),
                            Change::Flags {
                                flags: set.to_vec(),
                                set: true,
                            },
                        ),
                        (
                            m,
                            Change::Flags {
                                flags: clear.to_vec(),
                                set: false,
                            },
                        ),
                    ]
                } else {
                    let change = Change::Report {
                        spam: body.spam,
                        dest: dest.clone(),
                    };
                    vec![(m, change)]
                }
            })
            .flatten()
            .collect();
        let applied = apply(&state, &user.user_id, &account, changes).await;
        moved.extend(applied.moved);
        // (a report in the mailbox it leads to is two changes of one message)
        for m in applied.refused {
            if !failed.contains(&m) {
                failed.push(m);
            }
        }
    }
    Json(BulkResult::of(&state, &user.user_id, failed, moved)).into_response()
}

/// Where a report moves an account's messages: its junk mailbox (JMAP: the `junk` role) for spam, its inbox for not
/// spam. `None` when it has no junk mailbox.
async fn report_destination(
    state: &AppState,
    account: &email_db::ImapAccountRow,
    spam: bool,
) -> Option<String> {
    let kind = if spam { "junk" } else { "inbox" };
    let found = if account.is_jmap() {
        jmap_db::jmap_mailbox_by_role(&state.db, &account.account_id, kind)
            .await
            .map(|m| m.map(|(_, name)| name))
    } else {
        email_db::find_mailbox_of_kind(&state.db, account.id(), kind).await
    };
    match found {
        Ok(Some(name)) => Some(name),
        Ok(None) if !spam => Some("INBOX".to_owned()),
        Ok(None) => None,
        Err(e) => {
            eprintln!("[email] report destination: {e}");
            None
        }
    }
}

/// Deletes the messages of a trash mailbox put there more than `days` ago.
#[derive(Deserialize, ToSchema)]
pub struct EmptyTrashBody {
    pub account_id: String,
    /// a trash mailbox
    pub mailbox: String,
    /// 1 to 3650
    pub days: i64,
}

/// Empties a trash mailbox of old messages (IMAP SAVEDATE); `emails_refetch` reports it.
#[utoipa::path(
    post,
    path = "/email/trash/empty",
    request_body = EmptyTrashBody,
    responses(
        (status = 200, body = TrashEmptied),
        (status = 400, description = "`days` out of range or not a trash mailbox (plain text)"),
        (status = 404, description = "no such account (plain text)"),
        (status = 412, body = ApiError, description = "`savedate_unsupported`: the server cannot tell when messages were trashed"),
        (status = 500, description = "database error (plain text)"),
        (status = 502, description = "the IMAP server failed (plain text)")
    )
)]
pub async fn empty_trash(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<EmptyTrashBody>,
) -> impl IntoResponse {
    if body.days <= 0 || body.days > 3650 {
        return (StatusCode::BAD_REQUEST, "days must be between 1 and 3650").into_response();
    }
    if !is_trash_mailbox_name(&body.mailbox) {
        return (StatusCode::BAD_REQUEST, "mailbox is not trash").into_response();
    }

    let account = match super::owned_account(&state, &user.user_id, &body.account_id).await {
        Ok(account) => account,
        Err(response) => return response,
    };

    if account.is_jmap() && !state.demo_mode {
        // JMAP has no date a message was put in a mailbox (IMAP's SAVEDATE); receivedAt would empty a trash of
        // old mail trashed today
        return (
            StatusCode::PRECONDITION_FAILED,
            Json(ApiError::new("savedate_unsupported")),
        )
            .into_response();
    }

    let deleted_uids = if state.demo_mode {
        let cutoff_ts = Utc::now().timestamp() - body.days * 24 * 60 * 60;
        match email_db::get_cached_uids_sent_before(
            &state.db,
            &body.account_id,
            &body.mailbox,
            cutoff_ts,
        )
        .await
        {
            Ok(uids) => uids,
            Err(e) => {
                eprintln!("[email] empty_trash demo cache query: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
            }
        }
    } else {
        let mut session = match imap_client::connect(
            &state.email_sync_manager.servers,
            &account.host,
            account.port as u16,
            &account.username,
            &account.password,
        )
        .await
        {
            Ok(session) => session,
            Err(e) => {
                eprintln!("[email] empty_trash connect: {e}");
                return (StatusCode::BAD_GATEWAY, "imap connection failed").into_response();
            }
        };

        let result = async {
            imap_client::select_mailbox(&mut session, &body.mailbox).await?;
            if !imap_client::selected_mailbox_supports_savedate(&mut session).await? {
                return Ok::<_, anyhow::Error>(None);
            }
            let cutoff_date = imap_savedbefore_date(body.days);
            let uids = imap_client::search_saved_before(&mut session, &cutoff_date).await?;
            imap_client::delete_on_server_batch(&mut session, &uids).await?;
            Ok(Some(uids))
        }
        .await;
        let _ = session.logout().await;

        match result {
            Ok(Some(uids)) => uids,
            Ok(None) => {
                return (
                    StatusCode::PRECONDITION_FAILED,
                    Json(ApiError::new("savedate_unsupported")),
                )
                    .into_response();
            }
            Err(e) => {
                eprintln!("[email] empty_trash imap: {e}");
                return (StatusCode::BAD_GATEWAY, "imap delete failed").into_response();
            }
        }
    };

    if let Err(e) =
        delete_cached_messages_and_files(&state, account.id(), &body.mailbox, &deleted_uids).await
    {
        eprintln!("[email] empty_trash cache cleanup: {e}");
        return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
    }

    state.sse_broadcaster.send(
        &user.user_id,
        SseMessage::EmailsRefetch {
            account_id: body.account_id,
            mailbox: body.mailbox,
        },
    );

    Json(TrashEmptied {
        deleted: deleted_uids.len(),
    })
    .into_response()
}

fn is_trash_mailbox_name(mailbox: &str) -> bool {
    email_db::mailbox_kind(mailbox) == "trash"
}

fn imap_savedbefore_date(days: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let cutoff = Utc::now().date_naive() - Duration::days(days);
    format!(
        "{}-{}-{}",
        cutoff.day(),
        MONTHS[cutoff.month0() as usize],
        cutoff.year()
    )
}

async fn delete_cached_messages_and_files(
    state: &AppState,
    account: email_db::MailAccountId<'_>,
    mailbox: &str,
    uids: &[u32],
) -> anyhow::Result<()> {
    let account_id = account.as_str();
    if uids.is_empty() {
        return Ok(());
    }
    for uid in uids {
        let _ = tokio::fs::remove_file(eml_path(&state.data_dir, account, mailbox, *uid)).await;
    }
    for chunk in uids.chunks(500) {
        email_db::delete_attachments_by_uids(&state.db, account_id, mailbox, chunk).await?;
        email_db::delete_messages_by_uids(&state.db, account_id, mailbox, chunk).await?;
    }
    Ok(())
}

// ── Search ────────────────────────────────────────────────────────────────────

/// A full-text search with filters, in one mailbox, one virtual folder or all mail.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// the search text (may be empty when a filter is set)
    pub q: Option<String>,
    /// with `mailbox`: search that mailbox
    pub account_id: Option<String>,
    /// with `account_id`: search that mailbox
    pub mailbox: Option<String>,
    /// search a virtual folder (takes precedence over `account_id`/`mailbox`)
    pub folder_id: Option<String>,
    /// comma-separated addresses the message must be from or to
    pub addrs: Option<String>,
    /// `YYYY-MM-DD`: sent on or after
    pub date_from: Option<String>,
    /// `YYYY-MM-DD`: sent on or before
    pub date_to: Option<String>,
    /// only unread messages
    pub unread_only: Option<bool>,
    /// keyset cursor: `sent_at` of the row the page starts after
    pub cursor_sent_at: Option<i64>,
    /// keyset cursor: `rowid` of that row
    pub cursor_rowid: Option<i64>,
    /// `forward` (default) or `backward`
    pub direction: Option<String>,
    /// page size, default 51, at most 200
    pub limit: Option<i64>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SuggestAddrsQuery {
    /// part of an address
    q: Option<String>,
}

/// Up to five addresses from the user's mail that contain `q` (none for an empty `q` or on error).
#[utoipa::path(
    get,
    path = "/email/suggest-addrs",
    params(SuggestAddrsQuery),
    responses((status = 200, body = AddrSuggestions))
)]
pub async fn suggest_addrs(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<SuggestAddrsQuery>,
) -> Response {
    let query = q.q.unwrap_or_default();
    if query.trim().is_empty() {
        return Json(AddrSuggestions { addrs: Vec::new() }).into_response();
    }
    let addrs = super::sender::suggested(&state.db, &user.user_id, query.trim(), 5)
        .await
        .unwrap_or_else(|e| {
            eprintln!("[email] suggesting addresses: {e}");
            Vec::new()
        });
    Json(AddrSuggestions { addrs }).into_response()
}

/// Searches messages; no text and no filter is an empty result.
#[utoipa::path(
    get,
    path = "/email/search",
    params(SearchQuery),
    responses(
        (status = 200, body = SearchResponse),
        (status = 500, description = "search error (plain text)")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let raw_q = q.q.as_deref().unwrap_or("").trim().to_owned();
    let addrs: Vec<String> = q
        .addrs
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.split(',')
                .map(|a| a.trim().to_owned())
                .filter(|a| !a.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let filters = email_db::SearchFilters {
        addrs,
        date_from: parse_date_start(q.date_from.as_deref()),
        date_to: parse_date_end(q.date_to.as_deref()),
        unread_only: q.unread_only.unwrap_or(false),
    };

    if raw_q.is_empty() && filters.is_empty() {
        return Json(SearchResponse {
            messages: Vec::new(),
            has_more: false,
        })
        .into_response();
    }

    let fts_query = state.search_mode.build_fts_query(&raw_q);
    // what has no word to look for ("?!", or two letters in trigram mode) finds nothing, rather than every mail
    if !raw_q.is_empty() && fts_query.is_empty() {
        return Json(SearchResponse {
            messages: Vec::new(),
            has_more: false,
        })
        .into_response();
    }
    let cursor = parse_cursor(q.cursor_sent_at, q.cursor_rowid);
    let direction = parse_direction(q.direction.as_deref());
    let limit = q.limit.unwrap_or(51).clamp(1, 200);
    let backward = matches!(
        direction,
        email_db::PageDirection::Backward | email_db::PageDirection::Last
    );

    let account = match (
        q.folder_id.as_deref(),
        q.account_id.as_deref(),
        q.mailbox.as_deref(),
    ) {
        (None, Some(account_id), Some(_)) => {
            match super::owned_account(&state, &user.user_id, account_id).await {
                Ok(account) => Some(account),
                Err(response) => return response,
            }
        }
        _ => None,
    };
    let scope = if let Some(folder_id) = q.folder_id.as_deref() {
        email_db::SearchScope::Virtual { folder_id }
    } else if let (Some(account), Some(mailbox)) = (&account, q.mailbox.as_deref()) {
        email_db::SearchScope::Mailbox {
            account: account.id(),
            mailbox,
        }
    } else {
        email_db::SearchScope::All
    };
    let result = email_db::search_messages(
        &state.db,
        &user.user_id,
        scope,
        &fts_query,
        &filters,
        // one more than the page: whether there are more results
        limit + 1,
        cursor,
        direction,
    )
    .await;

    match result {
        Ok(mut messages) => {
            let has_more = messages.len() as i64 > limit;
            if has_more {
                // the extra one is the farthest from the cursor: last going forward, first going backward
                if backward {
                    messages.remove(0);
                } else {
                    messages.pop();
                }
            }
            let messages = messages.iter().map(message_to_json).collect();
            Json(SearchResponse { messages, has_more }).into_response()
        }
        Err(e) => {
            eprintln!("[email] search error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "search error").into_response()
        }
    }
}

fn parse_date_start(s: Option<&str>) -> Option<i64> {
    let s = s?.trim();
    if s.is_empty() {
        return None;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp())
}

fn parse_date_end(s: Option<&str>) -> Option<i64> {
    let s = s?.trim();
    if s.is_empty() {
        return None;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .map(|d| d.and_hms_opt(23, 59, 59).unwrap().and_utc().timestamp())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn json_strings(s: Option<&str>) -> Vec<String> {
    s.and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

/// A stored list of display strings, without hidden characters (rows cached before they were cleaned at sync).
fn display_strings(s: Option<&str>) -> Vec<String> {
    json_strings(s)
        .into_iter()
        .map(crate::display_text::clean_owned)
        .collect()
}

pub(super) fn message_to_json(m: &email_db::MessageRow) -> Message {
    message_to_json_with_attachments(m, &[], None)
}

pub(super) fn message_to_json_with_attachments(
    m: &email_db::MessageRow,
    attachments: &[email_db::AttachmentRow],
    render_body: Option<&email_db::MessageBodyRow>,
) -> Message {
    let flags = json_strings(m.flags.as_deref());
    Message {
        uid: m.uid,
        account_id: m.account_id.clone(),
        mailbox: m.mailbox.clone(),
        rowid: m.rowid,
        message_id: m.message_id.clone(),
        thread_id: m.thread_id.clone(),
        from: clean_opt(m.from_addr.as_deref()),
        from_address: None,
        sender: None,
        to: display_strings(m.to_addrs.as_deref()),
        cc: display_strings(m.cc_addrs.as_deref()),
        reply_to: display_strings(m.reply_to_addrs.as_deref()),
        bcc: Vec::new(),
        references: None,
        subject: clean_opt(m.subject.as_deref()),
        sent_at: m.sent_at,
        has_attachments: m.has_attachments,
        body_cached: render_body.is_some(),
        is_read: flags.iter().any(|f| f == "\\Seen"),
        is_flagged: flags.iter().any(|f| f == "\\Flagged"),
        is_encrypted: m.is_encrypted,
        is_signed: render_body.map(|body| body.is_signed).unwrap_or(false),
        attachments: attachments
            .iter()
            .map(|a| Attachment {
                // The sync always stores the three (`untitled` for a part without a name); the columns allow NULL.
                filename: a.filename.clone().unwrap_or_else(|| "untitled".to_owned()),
                content_type: a
                    .content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_owned()),
                size: a.size.unwrap_or(0),
                content_id: a.content_id.clone(),
            })
            .collect(),
        draft: None,
        conversation: None,
        elsewhere: false,
        flags,
    }
}

pub(super) fn thread_message_to_json(m: &email_db::MessageRow) -> ThreadNode {
    let flags = json_strings(m.flags.as_deref());
    ThreadNode {
        uid: m.uid,
        account_id: m.account_id.clone(),
        mailbox: m.mailbox.clone(),
        message_id: m.message_id.clone(),
        parent_message_id: m.thread_id.clone(),
        from: clean_opt(m.from_addr.as_deref()),
        subject: clean_opt(m.subject.as_deref()),
        sent_at: m.sent_at,
        is_read: flags.iter().any(|f| f == "\\Seen"),
    }
}

/// This file's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_messages))
        .routes(routes!(set_conversations))
        .routes(routes!(get_message, delete_message))
        .routes(routes!(get_raw_message))
        .routes(routes!(get_thread))
        .routes(routes!(update_flags))
        .routes(routes!(move_message))
        .routes(routes!(bulk_flags))
        .routes(routes!(bulk_move))
        .routes(routes!(bulk_delete))
        .routes(routes!(report_spam))
        .routes(routes!(empty_trash))
        .routes(routes!(search))
        .routes(routes!(suggest_addrs))
}

#[cfg(test)]
mod tests {
    use super::{dedupe_thread_messages, message_to_json_with_attachments};
    use crate::email_db::{MessageBodyRow, MessageRow};

    fn thread_row(mailbox: &str, uid: i64, message_id: &str, sent_at: i64) -> MessageRow {
        MessageRow {
            uid,
            account_id: "account".to_owned(),
            mailbox: mailbox.to_owned(),
            message_id: Some(message_id.to_owned()),
            thread_id: None,
            from_addr: None,
            to_addrs: None,
            cc_addrs: None,
            subject: None,
            sent_at: Some(sent_at),
            flags: None,
            has_attachments: false,
            rowid: uid,
            size: None,
            is_encrypted: false,
            reply_to_addrs: None,
        }
    }

    #[test]
    fn thread_messages_deduplicate_mailbox_copies_and_keep_open_locator() {
        let messages = vec![
            thread_row("Archive", 1, "same", 1),
            thread_row("INBOX", 2, "same", 1),
            thread_row("INBOX", 3, "reply", 2),
        ];
        let result = dedupe_thread_messages(messages, "account", "INBOX", 2);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].mailbox, "INBOX");
        assert_eq!(result[0].uid, 2);
    }

    fn from(mut row: MessageRow, from: &str) -> MessageRow {
        row.from_addr = Some(from.to_owned());
        row
    }

    #[test]
    fn a_mail_with_a_known_message_id_never_stands_in_for_the_real_one() {
        // the real message, then a forgery with its Message-ID and an earlier Date, then one from another sender
        let messages = vec![
            from(
                thread_row("INBOX", 1, "known", 100),
                "Alice <alice@example.com>",
            ),
            from(
                thread_row("INBOX", 2, "known", 50),
                "Alice <alice@example.com>",
            ),
            from(
                thread_row("INBOX", 3, "known", 100),
                "Mallory <alice@example.com.evil>",
            ),
        ];
        let result = dedupe_thread_messages(messages, "account", "INBOX", 9);
        let uids: Vec<i64> = result.iter().map(|m| m.uid).collect();
        assert_eq!(uids, vec![2, 1, 3]);
    }

    #[test]
    fn copies_keep_the_one_cached_first_unless_another_is_open() {
        let copy = |mailbox, uid| from(thread_row(mailbox, uid, "same", 7), "a@example.com");
        // cached in Archive first (rowid 1), then INBOX
        let result = dedupe_thread_messages(
            vec![copy("INBOX", 2), copy("Archive", 1)],
            "account",
            "Sent",
            5,
        );
        assert_eq!(result.len(), 1);
        assert_eq!((result[0].mailbox.as_str(), result[0].uid), ("Archive", 1));
        let result = dedupe_thread_messages(
            vec![copy("INBOX", 2), copy("Archive", 1)],
            "account",
            "INBOX",
            2,
        );
        assert_eq!(result.len(), 1);
        assert_eq!((result[0].mailbox.as_str(), result[0].uid), ("INBOX", 2));
    }

    #[test]
    fn message_detail_says_the_body_is_cached_but_carries_neither_it_nor_raw_mime() {
        let message = thread_row("INBOX", 1, "message", 1);
        let body = MessageBodyRow { is_signed: false };

        let json =
            serde_json::to_value(message_to_json_with_attachments(&message, &[], Some(&body)))
                .unwrap();

        assert_eq!(json["body_cached"], true);
        assert!(json.get("body_text").is_none() && json.get("body_html").is_none());
        assert!(json.get("raw_eml").is_none());
        // the sender's address only from the source (GET /email/message), present and null in lists
        assert!(json["from_address"].is_null());
        assert!(json["sender"].is_null());
    }

    #[test]
    fn rows_cached_before_are_sent_without_hidden_characters() {
        let mut row = thread_row("INBOX", 1, "message", 1);
        row.from_addr = Some("\"Bank\u{202e}\" <a@evil.example>".into());
        row.subject = Some("invoice\u{202e}fdp.exe".into());
        row.to_addrs = Some(r#"["Bob\u200b <bob@example.com>"]"#.into());
        let json = serde_json::to_value(message_to_json_with_attachments(&row, &[], None)).unwrap();
        assert_eq!(json["from"], "\"Bank\" <a@evil.example>");
        assert_eq!(json["subject"], "invoicefdp.exe");
        assert_eq!(json["to"][0], "Bob <bob@example.com>");
        let node = serde_json::to_value(super::thread_message_to_json(&row)).unwrap();
        assert_eq!(node["from"], "\"Bank\" <a@evil.example>");
    }

    #[tokio::test]
    async fn the_senders_address_comes_from_the_cached_source_never_the_display_name() {
        let dir = std::env::temp_dir().join(format!("caley-sender-{}", uuid::Uuid::new_v4()));
        let account = crate::email_db::MailAccountId::internal("account");
        let path = crate::email_sync::eml_path(&dir, account, "INBOX", 1);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let raw =
            b"From: \"<ceo@bank.example>\" <Attacker@Evil.example>\r\nSubject: hi\r\n\r\nbody";
        std::fs::write(&path, zstd::encode_all(&raw[..], 3).unwrap()).unwrap();

        let head = super::load_eml_head(&dir, account, "INBOX", 1)
            .await
            .unwrap();
        assert_eq!(
            crate::imap_client::single_sender(&head).as_deref(),
            Some("attacker@evil.example")
        );
        assert!(
            super::load_eml_head(&dir, account, "INBOX", 2)
                .await
                .is_none()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod raw_tests {
    use super::*;

    #[test]
    fn byte_ranges() {
        assert_eq!(byte_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(byte_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(byte_range("bytes=95-", 100), Some((95, 99)));
        assert_eq!(byte_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(byte_range("bytes=100-", 100), None);
        assert_eq!(byte_range("bytes=5-1", 100), None);
        assert_eq!(byte_range("bytes=0-1,5-6", 100), None);
        assert_eq!(byte_range("items=0-1", 100), None);
    }

    #[tokio::test]
    async fn the_whole_message_cut_and_by_range() {
        let raw = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHi\r\n\
                    --b\r\nContent-Type: application/pdf\r\n\r\n0123456789abcdef\r\n--b--\r\n".to_vec();
        let none = axum::http::HeaderMap::new();
        let cut = raw_response(&raw, Some(8), &none);
        assert_eq!(cut.status(), StatusCode::OK);
        let holes: serde_json::Value =
            serde_json::from_str(cut.headers()["mail-holes"].to_str().unwrap()).unwrap();
        let (start, end) = (
            holes[0]["start"].as_u64().unwrap() as usize,
            holes[0]["end"].as_u64().unwrap() as usize,
        );
        assert_eq!(&raw[start..end], b"0123456789abcdef");
        let etag = cut.headers()[header::ETAG].clone();

        let mut ranged = axum::http::HeaderMap::new();
        ranged.insert(
            header::RANGE,
            format!("bytes={start}-{}", end - 1).parse().unwrap(),
        );
        ranged.insert(header::IF_RANGE, etag);
        let part = raw_response(&raw, None, &ranged);
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        for response in [&cut, &part, &raw_response(&raw, None, &none)] {
            let h = response.headers();
            assert_eq!(h[header::CONTENT_SECURITY_POLICY], RAW_CSP);
            assert_eq!(h[header::CONTENT_DISPOSITION], "attachment");
            assert_eq!(h[header::CACHE_CONTROL], "private, no-store");
        }
        let body = axum::body::to_bytes(part.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"0123456789abcdef");

        ranged.insert(header::IF_RANGE, "\"other\"".parse().unwrap());
        assert_eq!(raw_response(&raw, None, &ranged).status(), StatusCode::OK); // changed: the whole message
    }

    /// A page size of zero or less is one of 1 (no division by zero for the last page, no `LIMIT -1`), a negative
    /// offset the first page.
    #[tokio::test]
    async fn page_sizes_are_at_least_one() {
        use crate::email_db::AccountProtocol;
        use crate::jmap::api_tests::{USER, app_state, user};
        let state = app_state().await;
        let account = "limits";
        email_db::upsert_account(
            &state.db,
            USER,
            account,
            account,
            "127.0.0.1",
            1,
            "me",
            "pw",
            false,
            None,
            None,
            &AccountProtocol {
                protocol: "imap",
                jmap_url: None,
                auth: "password",
                oauth_client_id: None,
                oauth_client_secret: None,
            },
            &state.encryption_key,
        )
        .await
        .unwrap();
        for uid in 1..=3 {
            email_db::upsert_message_header(
                &state.db,
                account,
                "INBOX",
                &email_db::MessageHeader {
                    uid,
                    message_id: Some(format!("<{uid}@x>")),
                    thread_id: None,
                    from_addr: Some("bob@example.org".into()),
                    to_addrs: Some("[]".into()),
                    cc_addrs: None,
                    reply_to_addrs: Some("[]".into()),
                    subject: Some("Hi".into()),
                    sent_at: Some(uid),
                    flags: Some("[]".into()),
                    has_attachments: false,
                    size: Some(1),
                    from_emails: vec![],
                    to_emails: vec![],
                    cc_emails: vec![],
                },
                None,
                None,
                None,
            )
            .await
            .unwrap();
        }
        for (limit, direction, offset) in [
            (0, Some("last"), None),
            (-1, Some("last"), None),
            (0, None, None),
            (-1, None, Some(0)),
            (-1, None, Some(-5)),
            (0, None, Some(1)),
        ] {
            let response = list_messages(
                State(state.clone()),
                user(),
                Query(ListMessagesQuery {
                    account_id: Some(account.into()),
                    mailbox: Some("INBOX".into()),
                    folder_id: None,
                    limit: Some(limit),
                    cursor_sent_at: None,
                    cursor_rowid: None,
                    direction: direction.map(Into::into),
                    offset,
                    conversations: None,
                }),
            )
            .await
            .into_response();
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{limit} {direction:?} {offset:?}"
            );
            let body = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(json["total"], 3);
            assert_eq!(
                json["messages"].as_array().unwrap().len(),
                1,
                "{limit} {direction:?} {offset:?}"
            );
        }
    }

    #[test]
    fn storable_flags() {
        use crate::imap_client::is_storable_flag;
        for ok in [
            "\\Seen",
            "\\seen",
            "\\Flagged",
            "\\Answered",
            "\\Deleted",
            "\\Draft",
            "$Junk",
            "$NotJunk",
            "$Forwarded",
            "$MDNSent",
            "$label1",
            "Work",
        ] {
            assert!(is_storable_flag(ok), "{ok}");
        }
        for bad in [
            "",
            "\\Recent",
            "\\Seen) X",
            "a b",
            "a\r\nA1 LOGOUT",
            "(x",
            "x)",
            "{5}",
            "a%",
            "a*",
            "\"q\"",
            "a]",
            "\\Custom",
            "\u{e9}t\u{e9}",
        ] {
            assert!(!is_storable_flag(bad), "{bad:?}");
        }
        assert!(is_storable_flag(&"k".repeat(255)));
        assert!(!is_storable_flag(&"k".repeat(256)));
    }

    /// A flag that could inject into the IMAP command, or too many messages, is a 400 before the account is even
    /// looked up (here: none exists, which would be a 404).
    #[tokio::test]
    async fn flags_and_bulk_sizes_are_checked_first() {
        use crate::jmap::api_tests::{app_state, user};
        let state = app_state().await;
        let one = |uid| MessageRef {
            account_id: "nobody".into(),
            mailbox: "INBOX".into(),
            uid,
        };
        let status = update_flags(
            State(state.clone()),
            user(),
            Json(FlagsBody {
                account_id: "nobody".into(),
                mailbox: "INBOX".into(),
                uid: 1,
                flags: vec!["\\Seen)\r\nA1 DELETE INBOX".into()],
                set: true,
            }),
        )
        .await
        .into_response()
        .status();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let status = update_flags(
            State(state.clone()),
            user(),
            Json(FlagsBody {
                account_id: "nobody".into(),
                mailbox: "INBOX".into(),
                uid: 1,
                flags: vec!["$Junk".into()],
                set: true,
            }),
        )
        .await
        .into_response()
        .status();
        assert_eq!(status, StatusCode::NOT_FOUND);

        let flags = |messages: Vec<MessageRef>, flag: &str| BulkFlagsBody {
            messages,
            flags: vec![flag.into()],
            set: true,
        };
        let bulk = |n: u32| (0..n).map(one).collect::<Vec<_>>();
        let status = |r: Response| r.status();
        assert_eq!(
            status(bulk_flags(State(state.clone()), user(), Json(flags(bulk(1), "a b"))).await),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(
                bulk_flags(
                    State(state.clone()),
                    user(),
                    Json(flags(bulk(2001), "\\Seen"))
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(
                bulk_flags(
                    State(state.clone()),
                    user(),
                    Json(flags(bulk(2000), "\\Seen"))
                )
                .await
            ),
            StatusCode::OK
        );
        assert_eq!(
            status(
                bulk_delete(
                    State(state.clone()),
                    user(),
                    Json(BulkMessagesBody {
                        messages: bulk(2001)
                    })
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(
                report_spam(
                    State(state.clone()),
                    user(),
                    Json(ReportSpamBody {
                        messages: bulk(2001),
                        spam: true
                    })
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
        let moves = (0..2001)
            .map(|uid| MoveOrArchive {
                account_id: "nobody".into(),
                mailbox: "INBOX".into(),
                uid,
                dest_mailbox: None,
            })
            .collect();
        assert_eq!(
            status(
                bulk_move(
                    State(state.clone()),
                    user(),
                    Json(BulkMoveBody { messages: moves })
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
    }
}
