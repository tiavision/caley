use std::collections::HashSet;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Json},
};
use axum_typed_multipart::{TryFromMultipart, TypedMultipart};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::api::{ApiError, JsonField};

use crate::email_autodiscover;
use crate::email_db;
use crate::email_sync::EmailSyncTrigger;
use crate::imap_client;
use crate::oidc::{AppState, CurrentUser};

// ── Raw send ─────────────────────────────────────────────────────────────────

/// The multipart form of a raw send.
#[derive(TryFromMultipart, ToSchema)]
pub struct SendRawForm {
    /// the identity to send as: its account's SMTP server, its address the envelope sender
    /// (must be the message's only From)
    pub(super) identity_id: String,
    /// JSON array of the envelope's To addresses
    #[schema(value_type = Option<String>)]
    pub(super) envelope_to: Option<JsonField<Vec<String>>>,
    /// JSON array of the envelope's Cc addresses
    #[schema(value_type = Option<String>)]
    pub(super) envelope_cc: Option<JsonField<Vec<String>>>,
    /// JSON array of the envelope's Bcc addresses
    #[schema(value_type = Option<String>)]
    pub(super) envelope_bcc: Option<JsonField<Vec<String>>>,
    /// the message (`message/rfc822`): ASCII only, no Bcc header
    #[schema(value_type = String, format = Binary)]
    pub(super) raw_mime: Bytes,
    /// the Message-ID (bare, without `<>`) of the draft this message was written as: once it is sent, the draft's
    /// copies are deleted from the drafts mailbox
    pub(super) draft_message_id: Option<String>,
    /// the Message-ID (bare) of the mail this one passes on: the user's copies of it are marked `$Forwarded` once it is
    /// sent, as those of the mail its In-Reply-To names are marked `\\Answered`
    pub(super) forwards: Option<String>,
    /// seconds (at most 60) in which it can still be taken back: it is kept and sent then, answered with 202
    pub(super) hold: Option<u32>,
}

/// Sends a MIME message the client built (signed, encrypted) through the identity's SMTP server to
/// the envelope's recipients (at most 100), then appends it to the Sent mailbox. A JMAP account
/// sends it with EmailSubmission, its copy imported into the Sent mailbox. With `hold` it is checked and
/// kept, and sent once that time is over, unless DELETE /email/outgoing takes it back before;
/// `outgoing_sent` or `outgoing_failed` reports what became of it.
#[utoipa::path(
    post,
    path = "/email/send-raw",
    request_body(content = SendRawForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "sent (empty body); also with `hold` when too many mails are held already"),
        (status = 202, body = super::outgoing::Held, description = "held, sent later"),
        (status = 400, description = "an invalid form, message or recipient, or a JMAP server with no identity for the address (plain text)"),
        (status = 404, description = "identity or account not found (plain text)"),
        (status = 500, description = "database error"),
        (status = 502, description = "the SMTP (or JMAP) server refused it (plain text)")
    )
)]
pub async fn send_raw_email(
    State(state): State<AppState>,
    user: CurrentUser,
    TypedMultipart(SendRawForm {
        identity_id,
        envelope_to,
        envelope_cc,
        envelope_bcc,
        raw_mime,
        draft_message_id,
        forwards,
        hold,
    }): TypedMultipart<SendRawForm>,
) -> impl IntoResponse {
    // a draft id no draft could have been saved under names nothing to delete: the message is sent all the same
    let draft_message_id = draft_message_id.as_deref().and_then(bare_message_id);
    let forwards = forwards.as_deref().and_then(bare_message_id);
    let addresses = |field: Option<JsonField<Vec<String>>>| field.map(|f| f.0).unwrap_or_default();
    let (envelope_to, envelope_cc, envelope_bcc) = (
        addresses(envelope_to),
        addresses(envelope_cc),
        addresses(envelope_bcc),
    );

    let Checked {
        account,
        smtp_from,
        parsed,
    } = match check_message(&state, &user.user_id, &identity_id, &raw_mime).await {
        Ok(checked) => checked,
        Err(response) => return response,
    };
    if parsed.bcc().is_some() {
        return (
            StatusCode::BAD_REQUEST,
            "Bcc header is not permitted in raw MIME",
        )
            .into_response();
    }

    let mut seen = HashSet::new();
    let mut recipients = Vec::new();
    for address in [&envelope_to, &envelope_cc, &envelope_bcc]
        .into_iter()
        .flatten()
    {
        let Some(normalized) = (match normalize_envelope_address(address) {
            Ok(address) => address,
            Err(NormalizeAddressError::SmtpUtf8Required) => {
                return (
                    StatusCode::BAD_REQUEST,
                    "recipient address requires SMTPUTF8",
                )
                    .into_response();
            }
            Err(NormalizeAddressError::Invalid) => {
                return (StatusCode::BAD_REQUEST, "invalid recipient address").into_response();
            }
        }) else {
            continue;
        };
        let lower = normalized.to_ascii_lowercase();
        if seen.insert(lower) {
            recipients.push(normalized);
        }
    }
    if recipients.is_empty() {
        return (StatusCode::BAD_REQUEST, "no recipients").into_response();
    }
    if recipients.len() > 100 {
        return (StatusCode::BAD_REQUEST, "too many recipients").into_response();
    }
    if recipients
        .iter()
        .any(|recipient| recipient.parse::<lettre::Address>().is_err())
    {
        return (StatusCode::BAD_REQUEST, "invalid recipient address").into_response();
    }

    let mail = Outgoing {
        account: &account,
        smtp_from: &smtp_from,
        recipients: &recipients,
        bcc: &envelope_bcc,
        raw: raw_mime.clone(),
        draft_message_id: draft_message_id.as_deref(),
        forwards: forwards.as_deref(),
    };
    if let Some(secs) = hold.filter(|secs| *secs > 0) {
        let subject = parsed.subject().unwrap_or_default();
        let message_id = parsed.message_id().and_then(bare_message_id);
        let held = super::outgoing::hold(&state, &user.user_id, &mail, subject, message_id, secs);
        match held.await {
            Ok(Some(held)) => return (StatusCode::ACCEPTED, Json(held)).into_response(),
            Ok(None) => {}
            Err(e) => {
                eprintln!("[email] holding a mail: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
            }
        }
    }
    match send_now(&state, &user.user_id, mail).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => e.into_response(),
    }
}

/// A checked message (`check_message`) with its envelope.
pub(super) struct Outgoing<'a> {
    pub account: &'a email_db::ImapAccountRow,
    pub smtp_from: &'a str,
    pub recipients: &'a [String],
    /// those of them only the user's own copy names
    pub bcc: &'a [String],
    pub raw: Bytes,
    /// the draft it was written as
    pub draft_message_id: Option<&'a str>,
    /// the mail it passes on (its Message-ID)
    pub forwards: Option<&'a str>,
}

/// Why a message was not sent.
#[derive(Debug)]
pub(super) struct Unsent {
    status: StatusCode,
    pub error: anyhow::Error,
}

impl Unsent {
    /// The mail server could not be reached or refused it.
    fn refused(error: anyhow::Error) -> Self {
        eprintln!("[email] not sent: {error:#}");
        Self {
            status: StatusCode::BAD_GATEWAY,
            error,
        }
    }
}

impl IntoResponse for Unsent {
    fn into_response(self) -> axum::response::Response {
        let text = if self.status == StatusCode::BAD_GATEWAY {
            format!("Failed to send: {:#}", self.error)
        } else {
            self.error.to_string()
        };
        (self.status, text).into_response()
    }
}

/// Sends a message, deletes the draft it was written as and marks the mail it answers or passes on.
pub(super) async fn send_now(
    state: &AppState,
    user_id: &str,
    mail: Outgoing<'_>,
) -> Result<(), Unsent> {
    let (account, draft, forwards) = (mail.account, mail.draft_message_id, mail.forwards);
    let answers = mail_parser::MessageParser::default()
        .parse_headers(&mail.raw[..])
        .and_then(|m| m.in_reply_to()?.first().and_then(|id| bare_message_id(id)));
    deliver(state, user_id, mail).await?;
    if let Some(id) = draft {
        delete_sent_draft(state, user_id, account, id).await;
        delete_drafts_elsewhere(state, user_id, account, id).await;
    }
    super::messages::mark_originals(state, user_id, answers.as_deref(), forwards).await;
    Ok(())
}

/// Sends a message and keeps a copy in the account's Sent mailbox. Demo mode sends nothing.
async fn deliver(state: &AppState, user_id: &str, mail: Outgoing<'_>) -> Result<(), Unsent> {
    let Outgoing {
        account,
        smtp_from,
        recipients,
        bcc,
        raw: raw_mime,
        ..
    } = mail;
    if state.demo_mode {
        eprintln!("[demo] a mail as {smtp_from} not sent");
        return Ok(());
    }

    if account.is_jmap() {
        let copy = with_bcc(bcc, &raw_mime);
        return send_over_jmap(
            state, user_id, account, smtp_from, recipients, raw_mime, copy,
        )
        .await;
    }

    let smtp_host = account.smtp_host.as_deref().unwrap_or(&account.host);
    let smtp_port = account.smtp_port.unwrap_or(587) as u16;
    imap_client::send_raw_email(
        &state.email_sync_manager.servers,
        smtp_host,
        smtp_port,
        &account.username,
        &account.password,
        smtp_from,
        recipients,
        &raw_mime,
    )
    .await
    .map_err(Unsent::refused)?;

    let copy = with_bcc(bcc, &raw_mime).map_or(raw_mime, Bytes::from);
    if let Err(e) = keep_sent(state, account, &copy).await {
        eprintln!("[email] failed to append sent message: {e:#}");
        keep_sent_later(state.clone(), account.account_id.clone(), copy);
    }
    Ok(())
}

/// Puts a sent message into the account's Sent mailbox (IMAP), unless it is there already.
async fn keep_sent(
    state: &AppState,
    account: &email_db::ImapAccountRow,
    copy: &[u8],
) -> anyhow::Result<()> {
    let id = mail_parser::MessageParser::default()
        .parse_headers(copy)
        .and_then(|m| m.message_id().and_then(bare_message_id));
    let kept = imap_client::append_to_sent(
        &state.email_sync_manager.servers,
        &account.host,
        account.port as u16,
        &account.username,
        &account.password,
        copy,
        id.as_deref(),
    )
    .await?;
    match kept {
        Some(mailbox) => state
            .email_sync_manager
            .trigger(&account.account_id, EmailSyncTrigger::Mailbox(mailbox)),
        None => anyhow::bail!("the account has no Sent mailbox, and the server makes none"),
    }
    Ok(())
}

/// The message went out, but its copy did not get into the Sent mailbox: tried again for some minutes, since it may be
/// the only one.
fn keep_sent_later(state: AppState, account_id: String, copy: Bytes) {
    tokio::spawn(async move {
        for secs in [10, 60, 300, 900] {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            // (read anew: it may have been changed or deleted meanwhile)
            let Ok((account, _)) = state.email_sync_manager.load_account(&account_id).await else {
                return;
            };
            match keep_sent(&state, &account, &copy).await {
                Ok(()) => return,
                Err(e) => eprintln!("[email] failed to append sent message: {e:#}"),
            }
        }
    });
}

/// A mail Caley writes itself about an event (`calendar/invitations.rs`, `inviting.rs`): a text, and the calendar part programs act
/// on. (A calendar part's `method` is the one of its METHOD property, RFC 6047 2.4.)
pub(crate) struct CalendarMail<'a> {
    pub identity_id: &'a str,
    pub to: &'a [crate::caldav::itip::Person],
    pub subject: &'a str,
    pub text: &'a str,
    pub method: &'a str,
    pub ics: &'a str,
}

/// Sends it as the user's identity: `Err` is why it was not sent, a response as `/email/send-raw`'s.
pub(crate) async fn send_calendar_mail(
    state: &AppState,
    user_id: &str,
    mail: CalendarMail<'_>,
) -> Result<(), axum::response::Response> {
    use lettre::message::{Attachment, Body, Mailbox, MultiPart, SinglePart, header};
    let bad = |text: &'static str| (StatusCode::BAD_REQUEST, text).into_response();
    let identity = match email_db::get_identity(&state.db, mail.identity_id, user_id).await {
        Ok(Some(identity)) => identity,
        Ok(None) => return Err((StatusCode::NOT_FOUND, "identity not found").into_response()),
        Err(e) => {
            eprintln!("[email] identity lookup: {e}");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response());
        }
    };
    let mut to = Vec::new();
    for person in mail.to {
        match normalize_envelope_address(&person.email) {
            Ok(Some(address)) => to.push((person.name.as_str(), address)),
            _ => {
                let why = format!("invalid recipient address: {}", person.email);
                return Err((StatusCode::BAD_REQUEST, why).into_response());
            }
        }
    }
    let from = match normalize_envelope_address(&identity.email) {
        Ok(Some(from)) => from,
        _ => return Err(bad("selected identity address requires SMTPUTF8")),
    };
    let one_line = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
    };
    let mailbox = |name: &str, address: &str| {
        let name = one_line(name).trim().to_owned();
        Some(Mailbox::new(
            (!name.is_empty()).then_some(name),
            address.parse().ok()?,
        ))
    };
    let boxes: Option<Vec<Mailbox>> = to.iter().map(|(name, a)| mailbox(name, a)).collect();
    let (Some(from), Some(boxes)) = (mailbox(&identity.name, &from), boxes) else {
        return Err(bad("invalid recipient address"));
    };
    let domain = identity.email.rsplit('@').next().unwrap_or("caley.local");
    let calendar_type = |s: String| header::ContentType::parse(&s).expect("a valid content type");
    let base64 = |text: &str| {
        Body::new_with_encoding(
            text.as_bytes().to_vec(),
            header::ContentTransferEncoding::Base64,
        )
        .expect("base64 takes anything")
    };
    let message = boxes
        .into_iter()
        .fold(lettre::Message::builder().from(from), |m, to| m.to(to))
        .subject(one_line(mail.subject))
        .message_id(Some(format!("<{}@{domain}>", uuid::Uuid::new_v4())))
        .multipart(
            MultiPart::mixed()
                .multipart(
                    MultiPart::alternative()
                        .singlepart(
                            SinglePart::builder()
                                .header(header::ContentType::TEXT_PLAIN)
                                .body(base64(mail.text)),
                        )
                        .singlepart(
                            SinglePart::builder()
                                .header(calendar_type(format!(
                                    "text/calendar; charset=UTF-8; method={}",
                                    mail.method
                                )))
                                .body(base64(mail.ics)),
                        ),
                )
                // the same as a file, for programs that show no calendar part
                .singlepart(
                    Attachment::new("invite.ics".to_owned())
                        .body(base64(mail.ics), calendar_type("application/ics".into())),
                ),
        );
    let raw = match message {
        Ok(message) => message.formatted(),
        Err(e) => {
            eprintln!("[email] building a calendar mail: {e}");
            return Err(bad("the mail could not be written"));
        }
    };
    let Checked {
        account, smtp_from, ..
    } = check_message(state, user_id, mail.identity_id, &raw).await?;
    let recipients: Vec<String> = to.into_iter().map(|(_, address)| address).collect();
    let mail = Outgoing {
        account: &account,
        smtp_from: &smtp_from,
        recipients: &recipients,
        bcc: &[],
        raw: Bytes::from(raw.clone()),
        draft_message_id: None,
        forwards: None,
    };
    deliver(state, user_id, mail)
        .await
        .map_err(IntoResponse::into_response)
}

/// What a message to send or keep as a draft was checked for: its account, the identity's address
/// as the envelope sender, the message parsed (From that address alone, ASCII).
struct Checked<'a> {
    account: email_db::ImapAccountRow,
    smtp_from: String,
    parsed: mail_parser::Message<'a>,
}

/// The user's identity and the account it sends from, or the answer that says there is none.
async fn identity_account(
    state: &AppState,
    user_id: &str,
    identity_id: &str,
) -> Result<(email_db::EmailIdentityRow, email_db::ImapAccountRow), axum::response::Response> {
    let identity = match email_db::get_identity(&state.db, identity_id, user_id).await {
        Ok(Some(identity)) => identity,
        Ok(None) => return Err((StatusCode::NOT_FOUND, "identity not found").into_response()),
        Err(e) => {
            eprintln!("[email] identity lookup: {e}");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response());
        }
    };
    let account = match email_db::get_account(
        &state.db,
        &identity.account_id,
        user_id,
        &state.encryption_key,
    )
    .await
    {
        Ok(Some(account)) => account,
        Ok(None) => return Err((StatusCode::NOT_FOUND, "account not found").into_response()),
        Err(e) => {
            eprintln!("[email] account lookup: {e}");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response());
        }
    };
    Ok((identity, account))
}

async fn check_message<'a>(
    state: &AppState,
    user_id: &str,
    identity_id: &str,
    raw_mime: &'a [u8],
) -> Result<Checked<'a>, axum::response::Response> {
    let bad = |text: &'static str| (StatusCode::BAD_REQUEST, text).into_response();
    if identity_id.is_empty() || raw_mime.is_empty() {
        return Err(bad("missing identity_id or raw_mime"));
    }

    let (identity, account) = identity_account(state, user_id, identity_id).await?;

    let smtp_from = match normalize_envelope_address(&identity.email) {
        Ok(Some(address)) => address,
        Ok(None) | Err(_) => return Err(bad("selected identity address requires SMTPUTF8")),
    };

    let parsed = match mail_parser::MessageParser::default().parse(raw_mime) {
        Some(parsed) => parsed,
        None => return Err(bad("invalid raw mime")),
    };
    if !raw_mime.is_ascii() {
        return Err(bad(
            "raw MIME contains non-ASCII bytes; use MIME transfer encoding",
        ));
    }
    let from_addresses = parsed.from().map(raw_address_emails).unwrap_or_default();
    let normalized_from = from_addresses
        .first()
        .and_then(|address| normalize_envelope_address(address).ok().flatten());
    if from_addresses.len() != 1
        || !normalized_from
            .as_deref()
            .is_some_and(|from| from.eq_ignore_ascii_case(&smtp_from))
    {
        return Err(bad("From does not match selected identity"));
    }
    Ok(Checked {
        account,
        smtp_from,
        parsed,
    })
}

/// A Message-ID as the cache keeps it (without `<>`), when it is one a draft can be found by: printable ASCII without
/// spaces, quotes or backslashes, at most 250 characters, an `@` in it.
fn bare_message_id(id: &str) -> Option<String> {
    let id = id.trim();
    let id = id.strip_prefix('<').unwrap_or(id);
    let id = id.strip_suffix('>').unwrap_or(id);
    let ok = !id.is_empty()
        && id.len() <= 250
        && id.contains('@')
        && id
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'<' | b'>'));
    ok.then(|| id.to_owned())
}

// ── Drafts ───────────────────────────────────────────────────────────────────

/// The multipart form of a draft.
#[derive(TryFromMultipart, ToSchema)]
pub struct DraftForm {
    /// the identity it is written as (must be the draft's only From); the draft goes to that identity's account
    pub(crate) identity_id: String,
    /// the draft (`message/rfc822`): ASCII only, with a Message-ID that stays the same across its saves (the earlier
    /// copies of it are replaced); it may have a Bcc header
    #[schema(value_type = String, format = Binary)]
    pub(crate) raw_mime: Bytes,
}

/// Where a draft was kept.
#[derive(Serialize, ToSchema)]
pub struct DraftSaved {
    /// the drafts mailbox
    pub mailbox: String,
    /// the draft's Message-ID (bare)
    pub message_id: String,
}

/// Keeps a draft in its account's drafts mailbox (`\\Draft`, read) and deletes its earlier copies there (the messages
/// with its Message-ID). Sending it with `draft_message_id` deletes it. `email_removed` reports the replaced copies,
/// the sync of the drafts mailbox the new one.
#[utoipa::path(
    post,
    path = "/email/draft",
    request_body(content = DraftForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, body = DraftSaved),
        (status = 400, description = "an invalid form or message, or one without a Message-ID (plain text)"),
        (status = 404, description = "identity or account not found (plain text)"),
        (status = 409, body = ApiError, description = "`no_drafts_mailbox`: the account has none"),
        (status = 500, description = "database error"),
        (status = 502, description = "the IMAP (or JMAP) server refused it (plain text)")
    )
)]
pub async fn save_draft(
    State(state): State<AppState>,
    user: CurrentUser,
    TypedMultipart(DraftForm {
        identity_id,
        raw_mime,
    }): TypedMultipart<DraftForm>,
) -> impl IntoResponse {
    let Checked {
        account, parsed, ..
    } = match check_message(&state, &user.user_id, &identity_id, &raw_mime).await {
        Ok(checked) => checked,
        Err(response) => return response,
    };
    let Some(message_id) = parsed.message_id().and_then(bare_message_id) else {
        return (
            StatusCode::BAD_REQUEST,
            "the draft has no usable Message-ID",
        )
            .into_response();
    };
    match keep_draft(&state, &user.user_id, &account, &raw_mime, &message_id).await {
        Ok(Some(mailbox)) => {
            delete_drafts_elsewhere(&state, &user.user_id, &account, &message_id).await;
            Json(DraftSaved {
                mailbox,
                message_id,
            })
            .into_response()
        }
        Ok(None) => (
            StatusCode::CONFLICT,
            Json(ApiError::new("no_drafts_mailbox")),
        )
            .into_response(),
        Err(e) => {
            eprintln!("[email] draft: {e:#}");
            if state.demo_mode {
                return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
            }
            (StatusCode::BAD_GATEWAY, format!("Failed to save: {e:#}")).into_response()
        }
    }
}

/// Which draft.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DraftQuery {
    /// the identity it was saved as
    pub identity_id: String,
    /// its Message-ID, with or without `<>`
    pub message_id: String,
}

/// Deletes a draft kept with `POST /email/draft`: every copy with its Message-ID in the drafts mailbox of the
/// identity's account, and those saved in the user's other accounts before another sender was chosen. For good, not
/// into the trash; one that is not there is no error. `email_removed` reports the copies.
#[utoipa::path(
    delete,
    path = "/email/draft",
    params(DraftQuery),
    responses(
        (status = 204, description = "it is not there any more"),
        (status = 400, description = "no Message-ID a draft can have (plain text)"),
        (status = 404, description = "identity or account not found (plain text)"),
        (status = 500, description = "database error"),
        (status = 502, description = "the IMAP (or JMAP) server refused it (plain text)")
    )
)]
pub async fn delete_draft(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<DraftQuery>,
) -> impl IntoResponse {
    let Some(message_id) = bare_message_id(&query.message_id) else {
        return (StatusCode::BAD_REQUEST, "not a draft's Message-ID").into_response();
    };
    let account = match identity_account(&state, &user.user_id, &query.identity_id).await {
        Ok((_, account)) => account,
        Err(response) => return response,
    };
    if let Err(e) = delete_draft_copies(&state, &user.user_id, &account, &message_id).await {
        eprintln!("[email] deleting a draft: {e:#}");
        if state.demo_mode {
            return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
        }
        return (StatusCode::BAD_GATEWAY, format!("Failed to delete: {e:#}")).into_response();
    }
    delete_drafts_elsewhere(&state, &user.user_id, &account, &message_id).await;
    StatusCode::NO_CONTENT.into_response()
}

/// Puts a draft into the account's drafts mailbox in place of its earlier copies: that mailbox, `None` without one.
async fn keep_draft(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    raw: &[u8],
    message_id: &str,
) -> anyhow::Result<Option<String>> {
    if state.demo_mode {
        return store_demo_draft(state, user_id, account, raw, message_id).await;
    }
    let mailbox = if account.is_jmap() {
        let client = state
            .email_sync_manager
            .jmap_client(account, user_id)
            .await?;
        let saved = crate::jmap::ops::save_draft(
            &client,
            &state.db,
            &account.account_id,
            raw.to_vec(),
            message_id,
        )
        .await;
        match saved {
            Ok(mailbox) => mailbox,
            Err(e) if e.is::<crate::jmap::ops::NoDraftsMailbox>() => return Ok(None),
            Err(e) => return Err(e),
        }
    } else {
        let saved = imap_client::save_draft(
            &state.email_sync_manager.servers,
            &account.host,
            account.port as u16,
            &account.username,
            &account.password,
            raw,
            message_id,
        )
        .await?;
        let Some(change) = saved else {
            return Ok(None);
        };
        super::messages::remove_cached(
            state,
            user_id,
            account.id(),
            &change.mailbox,
            &change.deleted,
        )
        .await;
        change.mailbox
    };
    state.email_sync_manager.trigger(
        &account.account_id,
        EmailSyncTrigger::Mailbox(mailbox.clone()),
    );
    Ok(Some(mailbox))
}

/// Keeps a message that was not sent as a draft, with its Bcc and the mail it passes on: the drafts mailbox, `None` when it cannot be one.
pub(super) async fn keep_unsent(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    bcc: &[String],
    forwards: Option<&str>,
    raw: Vec<u8>,
) -> anyhow::Result<Option<String>> {
    let message_id = mail_parser::MessageParser::default()
        .parse_headers(&raw)
        .and_then(|m| m.message_id().and_then(bare_message_id));
    let Some(message_id) = message_id else {
        return Ok(None);
    };
    let mut draft = with_bcc(bcc, &raw).unwrap_or(raw);
    if let Some(id) = forwards.and_then(bare_message_id) {
        draft.splice(
            ..0,
            format!("X-Forwarded-Message-Id: <{id}>\r\n").into_bytes(),
        );
    }
    keep_draft(state, user_id, account, &draft, &message_id).await
}

/// The message as the user's own copy of it: with a Bcc header, which the one sent never has. `None` without any.
fn with_bcc(bcc: &[String], raw: &[u8]) -> Option<Vec<u8>> {
    // (only addresses, each made anew: nothing of them can be another header line)
    let bcc: Vec<String> = bcc
        .iter()
        .filter_map(|a| normalize_envelope_address(a).ok().flatten())
        .collect();
    (!bcc.is_empty()).then(|| {
        let mut copy = format!("Bcc: {}\r\n", bcc.join(",\r\n ")).into_bytes();
        copy.extend_from_slice(raw);
        copy
    })
}

/// Deletes the copies of a draft in the user's other accounts: it was saved there before another sender was chosen.
/// Found by the cached drafts.
async fn delete_drafts_elsewhere(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    message_id: &str,
) {
    let others = email_db::accounts_with_draft(&state.db, user_id, message_id)
        .await
        .unwrap_or_else(|e| {
            eprintln!("[email] looking for a draft's copies: {e}");
            Vec::new()
        });
    for id in others.iter().filter(|id| **id != account.account_id) {
        match email_db::get_account(&state.db, id, user_id, &state.encryption_key).await {
            Ok(Some(other)) => delete_sent_draft(state, user_id, &other, message_id).await,
            Ok(None) => {}
            Err(e) => eprintln!("[email] account lookup: {e}"),
        }
    }
}

/// Deletes a sent draft's copies from the drafts mailbox; failures are logged (the message was sent).
async fn delete_sent_draft(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    message_id: &str,
) {
    if let Err(e) = delete_draft_copies(state, user_id, account, message_id).await {
        eprintln!("[email] deleting a sent draft: {e:#}");
    }
}

/// Deletes the copies of a draft (its Message-ID) from the account's drafts mailbox; none there is no error.
async fn delete_draft_copies(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    message_id: &str,
) -> anyhow::Result<()> {
    if state.demo_mode {
        if let Some(mailbox) =
            email_db::find_mailbox_of_kind(&state.db, account.id(), "drafts").await?
        {
            let uids =
                email_db::uids_with_message_id(&state.db, account.id(), &mailbox, message_id)
                    .await?;
            super::messages::remove_cached(state, user_id, account.id(), &mailbox, &uids).await;
        }
        return Ok(());
    }
    if account.is_jmap() {
        let client = state
            .email_sync_manager
            .jmap_client(account, user_id)
            .await?;
        let deleted =
            crate::jmap::ops::delete_draft(&client, &state.db, &account.account_id, message_id)
                .await?;
        if let Some(mailbox) = deleted {
            state
                .email_sync_manager
                .trigger(&account.account_id, EmailSyncTrigger::Mailbox(mailbox));
        }
        return Ok(());
    }
    let deleted = imap_client::delete_draft(
        &state.email_sync_manager.servers,
        &account.host,
        account.port as u16,
        &account.username,
        &account.password,
        message_id,
    )
    .await?;
    if let Some(change) = deleted {
        super::messages::remove_cached(
            state,
            user_id,
            account.id(),
            &change.mailbox,
            &change.deleted,
        )
        .await;
    }
    Ok(())
}

/// Demo mode keeps a draft in the cache alone (no server): a new UID in the drafts mailbox, the earlier copies (its
/// Message-ID) removed. `None` when the account has no drafts mailbox.
async fn store_demo_draft(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    raw: &[u8],
    message_id: &str,
) -> anyhow::Result<Option<String>> {
    let Some(mailbox) = email_db::find_mailbox_of_kind(&state.db, account.id(), "drafts").await?
    else {
        return Ok(None);
    };
    let earlier =
        email_db::uids_with_message_id(&state.db, account.id(), &mailbox, message_id).await?;
    let flags = ["\\Seen".to_owned(), "\\Draft".to_owned()];
    store_demo(state, user_id, account, &mailbox, raw, &flags).await?;
    super::messages::remove_cached(state, user_id, account.id(), &mailbox, &earlier).await;
    Ok(Some(mailbox))
}

/// Demo mode puts a message into a mailbox: in the cache alone, with a new UID.
pub(super) async fn store_demo(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    mailbox: &str,
    raw: &[u8],
    flags: &[String],
) -> anyhow::Result<()> {
    let uid = email_db::get_cached_uids(&state.db, &account.account_id, mailbox)
        .await?
        .into_iter()
        .max()
        .unwrap_or(0)
        + 1;
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(raw.len(), |i| i + 4);
    let header = imap_client::header_from_bytes(
        uid,
        &raw[..header_end],
        flags,
        Some(raw.len() as i64),
        None,
    );
    let (render, has_attach, attachments) = imap_client::parse_body_bytes(raw)?;
    let manager = &state.email_sync_manager;
    manager
        .store_header(&account.account_id, user_id, mailbox, &header, false)
        .await?;
    manager
        .store_bodies(
            &account.account_id,
            mailbox,
            vec![(uid, raw.to_vec(), render, has_attach, attachments)],
        )
        .await?;
    state.sse_broadcaster.send(
        user_id,
        crate::sse::SseMessage::EmailsRefetch {
            account_id: account.account_id.clone(),
            mailbox: mailbox.to_owned(),
        },
    );
    Ok(())
}

/// Sends through a JMAP account (EmailSubmission): the server keeps the copy in its Sent mailbox, which is synced.
async fn send_over_jmap(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    from: &str,
    recipients: &[String],
    raw_mime: Bytes,
    copy: Option<Vec<u8>>,
) -> Result<(), Unsent> {
    let client = state
        .email_sync_manager
        .jmap_client(account, user_id)
        .await
        .map_err(Unsent::refused)?;
    let sent = crate::jmap::ops::send_raw(
        &client,
        &state.db,
        &account.account_id,
        from,
        recipients,
        raw_mime.to_vec(),
        copy,
    )
    .await
    .map_err(|e| {
        if e.is::<crate::jmap::ops::SendError>() {
            Unsent {
                status: StatusCode::BAD_REQUEST,
                error: e,
            }
        } else {
            Unsent::refused(e)
        }
    })?;
    state
        .email_sync_manager
        .trigger(&account.account_id, EmailSyncTrigger::Mailbox(sent));
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum NormalizeAddressError {
    Invalid,
    SmtpUtf8Required,
}

fn normalize_envelope_address(value: &str) -> Result<Option<String>, NormalizeAddressError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let address = trimmed
        .find('<')
        .and_then(|start| {
            trimmed[start + 1..]
                .find('>')
                .map(|end| &trimmed[start + 1..start + 1 + end])
        })
        .unwrap_or(trimmed)
        .trim();
    let (local, domain) = address
        .rsplit_once('@')
        .ok_or(NormalizeAddressError::Invalid)?;
    if local.is_empty() || domain.is_empty() {
        return Err(NormalizeAddressError::Invalid);
    }
    if !local.is_ascii() {
        return Err(NormalizeAddressError::SmtpUtf8Required);
    }
    let ascii_domain = idna::domain_to_ascii(domain).map_err(|_| NormalizeAddressError::Invalid)?;
    if ascii_domain.is_empty() || !ascii_domain.is_ascii() {
        return Err(NormalizeAddressError::Invalid);
    }
    let normalized = format!("{local}@{ascii_domain}");
    normalized
        .parse::<lettre::Address>()
        .map_err(|_| NormalizeAddressError::Invalid)?;
    Ok(Some(normalized))
}

fn raw_address_emails(addresses: mail_parser::AddressList<'_>) -> Vec<String> {
    addresses
        .mailboxes()
        .filter_map(|mailbox| mailbox.address().map(|address| address.trim().to_owned()))
        .filter(|address| !address.is_empty())
        .collect()
}

/// The largest mail sent or kept as a draft: 25 MB of attachments, which are a good third more as base64, and its text.
/// (compose offers links for less already, `frontend/src/lib/storage.ts`)
const MAX_MAIL_BYTES: usize = 36 * 1024 * 1024;

/// This file's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    let (schemas, paths, send_raw) = routes!(send_raw_email);
    let (draft_schemas, draft_paths, draft) = routes!(save_draft, delete_draft);
    OpenApiRouter::new()
        .routes(routes!(autodiscover_handler))
        .routes((
            schemas,
            paths,
            send_raw.layer(axum::extract::DefaultBodyLimit::max(MAX_MAIL_BYTES)),
        ))
        .routes((
            draft_schemas,
            draft_paths,
            draft.layer(axum::extract::DefaultBodyLimit::max(MAX_MAIL_BYTES)),
        ))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn normalize_ascii_address() {
        assert_eq!(
            normalize_envelope_address("User@example.com"),
            Ok(Some("User@example.com".to_owned()))
        );
    }

    #[test]
    fn normalize_idn_domain_to_punycode() {
        assert_eq!(
            normalize_envelope_address("user@bücher.example"),
            Ok(Some("user@xn--bcher-kva.example".to_owned()))
        );
    }

    #[test]
    fn normalize_address_with_display_name() {
        assert_eq!(
            normalize_envelope_address("Example User <user@example.com>"),
            Ok(Some("user@example.com".to_owned()))
        );
    }

    #[test]
    fn reject_non_ascii_local_part() {
        assert_eq!(
            normalize_envelope_address("müller@example.com"),
            Err(NormalizeAddressError::SmtpUtf8Required)
        );
    }

    pub(in crate::email) async fn jmap_account() -> (
        crate::jmap::fake::FakeJmap,
        AppState,
        email_db::ImapAccountRow,
    ) {
        use crate::jmap::api_tests::{USER, app_state, save};
        let fake = crate::jmap::fake::FakeJmap::start().await;
        let state = app_state().await;
        let (_, id) = save(
            &state,
            crate::email::AccountBody {
                account_id: None,
                display_name: "Fake".into(),
                protocol: Some(crate::email::Protocol::Jmap),
                jmap_url: Some(fake.url.clone()),
                auth: Some(crate::email::AccountAuth::Password),
                host: String::new(),
                port: 0,
                username: "user".into(),
                password: Some("secret".into()),
                use_tls: None,
                smtp_host: None,
                smtp_port: None,
                sender_name: None,
                oauth_client_id: None,
                oauth_client_secret: None,
                authorize: None,
                authserv_id: None,
            },
        )
        .await;
        state.email_sync_manager.stop_task_for(&id);
        state.email_sync_manager.stop_idle_for(&id);
        let (account, _) = state.email_sync_manager.load_account(&id).await.unwrap();
        state
            .email_sync_manager
            .jmap_sync(&account, USER, None)
            .await
            .unwrap();
        (fake, state, account)
    }

    #[tokio::test]
    async fn a_jmap_account_sends_with_email_submission() {
        let (fake, state, account) = jmap_account().await;
        let raw = Bytes::from_static(
            b"From: user@example.com\r\nTo: b@example.org\r\nSubject: s\r\n\r\nx\r\n",
        );
        let r = send_over_jmap(
            &state,
            crate::jmap::api_tests::USER,
            &account,
            "user@example.com",
            &["b@example.org".to_owned()],
            raw,
            None,
        )
        .await;
        assert!(r.is_ok());
        assert_eq!(fake.inner.lock().unwrap().submissions.len(), 1);
    }

    #[tokio::test]
    async fn a_jmap_send_without_an_identity_is_a_bad_request() {
        let (_fake, state, account) = jmap_account().await;
        let r = send_over_jmap(
            &state,
            crate::jmap::api_tests::USER,
            &account,
            "stranger@example.net",
            &["b@example.org".to_owned()],
            Bytes::from_static(b"x"),
            None,
        )
        .await;
        assert_eq!(r.unwrap_err().status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_jmap_submission_the_server_refuses_is_a_bad_gateway() {
        let (fake, state, account) = jmap_account().await;
        fake.inner.lock().unwrap().refuse_submission = Some("forbiddenToSend".into());
        let r = send_over_jmap(
            &state,
            crate::jmap::api_tests::USER,
            &account,
            "user@example.com",
            &["b@example.org".to_owned()],
            Bytes::from_static(b"x"),
            None,
        )
        .await;
        assert_eq!(r.unwrap_err().status, StatusCode::BAD_GATEWAY);
    }

    pub(in crate::email) async fn identity(
        state: &AppState,
        account: &email_db::ImapAccountRow,
    ) -> String {
        email_db::upsert_identity(
            &state.db,
            "draft-identity",
            account.id(),
            crate::jmap::api_tests::USER,
            "User",
            "user@example.com",
            true,
            None,
        )
        .await
        .unwrap();
        "draft-identity".to_owned()
    }

    fn draft(body: &str) -> Bytes {
        Bytes::from(format!(
            "From: user@example.com\r\nTo: b@example.org\r\nBcc: c@example.org\r\n\
             Message-ID: <draft-1@caley.local>\r\nSubject: s\r\n\r\n{body}\r\n"
        ))
    }

    async fn save(state: &AppState, identity_id: &str, raw: Bytes) -> axum::response::Response {
        save_draft(
            State(state.clone()),
            crate::jmap::api_tests::user(),
            TypedMultipart(DraftForm {
                identity_id: identity_id.to_owned(),
                raw_mime: raw,
            }),
        )
        .await
        .into_response()
    }

    /// The fake's emails in its Drafts mailbox: their bodies' last lines.
    pub(in crate::email) fn drafts(fake: &crate::jmap::fake::FakeJmap) -> Vec<String> {
        let drafts = fake.mailbox_id("drafts");
        let inner = fake.inner.lock().unwrap();
        inner
            .emails
            .values()
            .filter(|e| e.mailbox_ids.contains(&drafts))
            .map(|e| {
                assert!(e.keywords.contains("$draft"));
                let raw = String::from_utf8_lossy(&inner.blobs[&e.blob_id]).into_owned();
                raw.trim_end().rsplit("\r\n").next().unwrap().to_owned()
            })
            .collect()
    }

    #[tokio::test]
    async fn a_draft_replaces_its_earlier_copy_and_sending_it_deletes_it() {
        let (fake, state, account) = jmap_account().await;
        let id = identity(&state, &account).await;
        assert_eq!(
            save(&state, &id, draft("first")).await.status(),
            StatusCode::OK
        );
        assert_eq!(drafts(&fake), ["first"]);
        let r = save(&state, &id, draft("second")).await;
        assert_eq!(r.status(), StatusCode::OK);
        let body = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains(r#""message_id":"draft-1@caley.local""#));
        assert_eq!(drafts(&fake), ["second"]);

        delete_sent_draft(
            &state,
            crate::jmap::api_tests::USER,
            &account,
            "draft-1@caley.local",
        )
        .await;
        assert!(drafts(&fake).is_empty());
    }

    /// Discarding deletes the copy for good; one that is gone already, as after a second click, is no error.
    #[tokio::test]
    async fn a_discarded_draft_is_deleted_by_its_message_id() {
        let (fake, state, account) = jmap_account().await;
        let id = identity(&state, &account).await;
        save(&state, &id, draft("first")).await;
        let discard = |message_id: &str| {
            delete_draft(
                State(state.clone()),
                crate::jmap::api_tests::user(),
                Query(DraftQuery {
                    identity_id: id.clone(),
                    message_id: message_id.to_owned(),
                }),
            )
        };
        let status = |r: axum::response::Response| r.status();
        let r = discard("no id").await.into_response();
        assert_eq!(status(r), StatusCode::BAD_REQUEST);
        let r = discard("another@caley.local").await.into_response();
        assert_eq!(status(r), StatusCode::NO_CONTENT);
        assert_eq!(drafts(&fake), ["first"]);
        for _ in 0..2 {
            let r = discard("<draft-1@caley.local>").await.into_response();
            assert_eq!(status(r), StatusCode::NO_CONTENT);
            assert!(drafts(&fake).is_empty());
        }
    }

    /// A draft saved in one account and sent from another: the one left behind goes too, never another user's.
    #[tokio::test]
    async fn a_draft_left_in_another_account_is_deleted() {
        let (fake, state, account) = jmap_account().await;
        let id = identity(&state, &account).await;
        save(&state, &id, draft("first")).await;
        let mailbox = "Drafts";
        // (the sync that saving starts may have stored it already)
        sqlx::query(
            "INSERT INTO cached_messages (account_id, mailbox, uid, message_id, flags) VALUES (?, ?, 1, ?, '[\"\\\\Draft\"]')
             ON CONFLICT DO NOTHING",
        )
        .bind(&account.account_id)
        .bind(mailbox)
        .bind("draft-1@caley.local")
        .execute(&state.db)
        .await
        .unwrap();
        let mut sender = account;
        sender.account_id = "the-other-account".to_owned();
        delete_drafts_elsewhere(&state, "somebody-else", &sender, "draft-1@caley.local").await;
        assert_eq!(drafts(&fake), ["first"]);
        let user = crate::jmap::api_tests::USER;
        delete_drafts_elsewhere(&state, user, &sender, "draft-1@caley.local").await;
        assert!(drafts(&fake).is_empty());
    }

    #[tokio::test]
    async fn a_draft_needs_its_identity_as_from_and_a_message_id() {
        let (_fake, state, account) = jmap_account().await;
        let id = identity(&state, &account).await;
        let other = Bytes::from_static(
            b"From: x@example.net\r\nMessage-ID: <d@x>\r\nSubject: s\r\n\r\nx\r\n",
        );
        assert_eq!(
            save(&state, &id, other).await.status(),
            StatusCode::BAD_REQUEST
        );
        let no_id = Bytes::from_static(b"From: user@example.com\r\nSubject: s\r\n\r\nx\r\n");
        assert_eq!(
            save(&state, &id, no_id).await.status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn message_ids_of_drafts() {
        assert_eq!(bare_message_id("<a@b>").as_deref(), Some("a@b"));
        assert_eq!(bare_message_id(" a@b ").as_deref(), Some("a@b"));
        assert_eq!(bare_message_id("no-at"), None);
        assert_eq!(bare_message_id("a\"b@c"), None);
        assert_eq!(bare_message_id("a b@c"), None);
    }

    #[test]
    fn reject_invalid_address() {
        assert_eq!(
            normalize_envelope_address("not an address"),
            Err(NormalizeAddressError::Invalid)
        );
    }
}

// ── Autodiscover ──────────────────────────────────────────────────────────────

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AutodiscoverQuery {
    /// the address to find the servers of
    pub email: String,
}

/// What autodiscovery found for an address: `{"found": false}`, or `found` with all the IMAP and SMTP
/// servers' fields (`provider_name` may be `null`); `jmap_url` when the domain has a JMAP server (found
/// or not).
#[derive(Serialize, ToSchema)]
pub struct Autodiscovery {
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, required = false)]
    pub jmap_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, required = false)]
    pub imap_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = u16, required = false)]
    pub imap_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = bool, required = false)]
    pub imap_use_tls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, required = false)]
    pub imap_username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, required = false)]
    pub smtp_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = u16, required = false)]
    pub smtp_port: Option<u16>,
}

impl Autodiscovery {
    const NOT_FOUND: Autodiscovery = Autodiscovery {
        found: false,
        jmap_url: None,
        provider_name: None,
        imap_host: None,
        imap_port: None,
        imap_use_tls: None,
        imap_username: None,
        smtp_host: None,
        smtp_port: None,
    };

    fn found(r: email_autodiscover::AutodiscoverResult) -> Self {
        Autodiscovery {
            found: true,
            jmap_url: None,
            provider_name: Some(r.provider_name),
            imap_host: Some(r.imap_host),
            imap_port: Some(r.imap_port),
            imap_use_tls: Some(r.imap_use_tls),
            imap_username: Some(r.imap_username),
            smtp_host: Some(r.smtp_host),
            smtp_port: Some(r.smtp_port),
        }
    }
}

/// The IMAP and SMTP servers of an address (Thunderbird's ISPDB, then the domain's autoconfig), and its
/// JMAP server (`/.well-known/jmap`).
#[utoipa::path(
    get,
    path = "/email/autodiscover",
    params(AutodiscoverQuery),
    responses((status = 200, body = Autodiscovery))
)]
pub async fn autodiscover_handler(
    State(state): State<AppState>,
    _user: CurrentUser,
    Query(params): Query<AutodiscoverQuery>,
) -> impl IntoResponse {
    if state.demo_mode {
        let local = params.email.split('@').next().unwrap_or(&params.email);
        return Json(Autodiscovery::found(
            email_autodiscover::AutodiscoverResult {
                provider_name: Some("Demo Mail".to_owned()),
                imap_host: "imap.demo.example".to_owned(),
                imap_port: 993,
                imap_use_tls: true,
                imap_username: local.to_owned(),
                smtp_host: "smtp.demo.example".to_owned(),
                smtp_port: 587,
            },
        ))
        .into_response();
    }

    // the domain's own hosts: only where the policy allows (`ALLOW_PRIVATE_SERVERS`)
    let client = match state
        .email_sync_manager
        .servers
        .client_builder()
        .timeout(Duration::from_secs(10))
        .user_agent(crate::version::USER_AGENT)
        .use_preconfigured_tls(crate::imap_client::tls_config())
        .build()
    {
        Ok(c) => c,
        Err(_) => return Json(Autodiscovery::NOT_FOUND).into_response(),
    };

    let (imap, jmap_url) = tokio::join!(
        email_autodiscover::autodiscover(&params.email, &client, &state.email_sync_manager.servers),
        email_autodiscover::discover_jmap(
            &params.email,
            &client,
            &state.email_sync_manager.servers
        ),
    );
    let mut found = match imap {
        Some(r) => Autodiscovery::found(r),
        None => Autodiscovery::NOT_FOUND,
    };
    found.jmap_url = jmap_url;
    Json(found).into_response()
}
