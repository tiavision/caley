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

use crate::api::JsonField;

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
    identity_id: String,
    /// JSON array of the envelope's To addresses
    #[schema(value_type = Option<String>)]
    envelope_to: Option<JsonField<Vec<String>>>,
    /// JSON array of the envelope's Cc addresses
    #[schema(value_type = Option<String>)]
    envelope_cc: Option<JsonField<Vec<String>>>,
    /// JSON array of the envelope's Bcc addresses
    #[schema(value_type = Option<String>)]
    envelope_bcc: Option<JsonField<Vec<String>>>,
    /// the message (`message/rfc822`): ASCII only, no Bcc header
    #[schema(value_type = String, format = Binary)]
    raw_mime: Bytes,
}

/// Sends a MIME message the client built (signed, encrypted) through the identity's SMTP server to
/// the envelope's recipients (at most 100), then appends it to the Sent mailbox. A JMAP account
/// sends it with EmailSubmission, its copy imported into the Sent mailbox.
#[utoipa::path(
    post,
    path = "/email/send-raw",
    request_body(content = SendRawForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "sent (empty body)"),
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
    }): TypedMultipart<SendRawForm>,
) -> impl IntoResponse {
    let addresses = |field: Option<JsonField<Vec<String>>>| field.map(|f| f.0).unwrap_or_default();
    let (envelope_to, envelope_cc, envelope_bcc) = (
        addresses(envelope_to),
        addresses(envelope_cc),
        addresses(envelope_bcc),
    );

    if identity_id.is_empty() || raw_mime.is_empty() {
        return (StatusCode::BAD_REQUEST, "missing identity_id or raw_mime").into_response();
    }

    let identity = match email_db::get_identity(&state.db, &identity_id, &user.user_id).await {
        Ok(Some(identity)) => identity,
        Ok(None) => return (StatusCode::NOT_FOUND, "identity not found").into_response(),
        Err(e) => {
            eprintln!("[email] send_raw identity lookup: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
        }
    };
    let account = match email_db::get_account(
        &state.db,
        &identity.account_id,
        &user.user_id,
        &state.encryption_key,
    )
    .await
    {
        Ok(Some(account)) => account,
        Ok(None) => return (StatusCode::NOT_FOUND, "account not found").into_response(),
        Err(e) => {
            eprintln!("[email] send_raw account lookup: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response();
        }
    };

    let smtp_from = match normalize_envelope_address(&identity.email) {
        Ok(Some(address)) => address,
        Ok(None) | Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                "selected identity address requires SMTPUTF8",
            )
                .into_response();
        }
    };

    let parsed = match mail_parser::MessageParser::default().parse(&raw_mime) {
        Some(parsed) => parsed,
        None => return (StatusCode::BAD_REQUEST, "invalid raw mime").into_response(),
    };
    if !raw_mime.is_ascii() {
        return (
            StatusCode::BAD_REQUEST,
            "raw MIME contains non-ASCII bytes; use MIME transfer encoding",
        )
            .into_response();
    }
    if parsed.bcc().is_some() {
        return (
            StatusCode::BAD_REQUEST,
            "Bcc header is not permitted in raw MIME",
        )
            .into_response();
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
        return (
            StatusCode::BAD_REQUEST,
            "From does not match selected identity",
        )
            .into_response();
    }

    let mut seen = HashSet::new();
    let mut recipients = Vec::new();
    for address in envelope_to
        .into_iter()
        .chain(envelope_cc)
        .chain(envelope_bcc)
    {
        let Some(normalized) = (match normalize_envelope_address(&address) {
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

    if state.demo_mode {
        eprintln!(
            "[demo] send_raw_email suppressed for identity {}",
            identity.email
        );
        return StatusCode::OK.into_response();
    }

    if account.is_jmap() {
        return send_over_jmap(
            &state,
            &user.user_id,
            &account,
            &smtp_from,
            &recipients,
            raw_mime,
        )
        .await;
    }

    let smtp_host = account.smtp_host.as_deref().unwrap_or(&account.host);
    let smtp_port = account.smtp_port.unwrap_or(587) as u16;
    if let Err(e) = imap_client::send_raw_email(
        smtp_host,
        smtp_port,
        &account.username,
        &account.password,
        &smtp_from,
        &recipients,
        &raw_mime,
    )
    .await
    {
        eprintln!("[email] send_raw error: {e}");
        return (StatusCode::BAD_GATEWAY, format!("Failed to send: {e}")).into_response();
    }

    match imap_client::append_to_sent(
        &account.host,
        account.port as u16,
        &account.username,
        &account.password,
        &raw_mime,
    )
    .await
    {
        Ok(Some(mailbox)) => {
            state
                .email_sync_manager
                .trigger(&account.account_id, EmailSyncTrigger::Mailbox(mailbox));
        }
        Ok(None) => eprintln!(
            "[email] sent mailbox not found for account {}",
            account.account_id
        ),
        Err(e) => eprintln!("[email] failed to append sent message: {e}"),
    }

    StatusCode::OK.into_response()
}

/// Sends through a JMAP account (EmailSubmission): the server keeps the copy in its Sent mailbox, which is synced.
async fn send_over_jmap(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    from: &str,
    recipients: &[String],
    raw_mime: Bytes,
) -> axum::response::Response {
    let client = match state.email_sync_manager.jmap_client(account, user_id).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[email] send_raw JMAP connect: {e}");
            return (StatusCode::BAD_GATEWAY, format!("Failed to send: {e}")).into_response();
        }
    };
    match crate::jmap::ops::send_raw(
        &client,
        &state.db,
        &account.account_id,
        from,
        recipients,
        raw_mime.to_vec(),
    )
    .await
    {
        Ok(sent) => {
            state
                .email_sync_manager
                .trigger(&account.account_id, EmailSyncTrigger::Mailbox(sent));
            StatusCode::OK.into_response()
        }
        Err(e) if e.downcast_ref::<crate::jmap::ops::SendError>().is_some() => {
            (StatusCode::BAD_REQUEST, e.to_string()).into_response()
        }
        Err(e) => {
            eprintln!("[email] send_raw JMAP: {e}");
            (StatusCode::BAD_GATEWAY, format!("Failed to send: {e}")).into_response()
        }
    }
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

/// This file's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    let (schemas, paths, send_raw) = routes!(send_raw_email);
    OpenApiRouter::new()
        .routes(routes!(autodiscover_handler))
        .routes((
            schemas,
            paths,
            send_raw.layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024)),
        ))
}

#[cfg(test)]
mod tests {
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

    async fn jmap_account() -> (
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
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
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
        )
        .await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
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
        )
        .await;
        assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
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

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(crate::version::USER_AGENT)
        .use_preconfigured_tls(crate::imap_client::tls_config())
        .build()
    {
        Ok(c) => c,
        Err(_) => return Json(Autodiscovery::NOT_FOUND).into_response(),
    };

    let (imap, jmap_url) = tokio::join!(
        email_autodiscover::autodiscover(&params.email, &client),
        email_autodiscover::discover_jmap(&params.email, &client),
    );
    let mut found = match imap {
        Some(r) => Autodiscovery::found(r),
        None => Autodiscovery::NOT_FOUND,
    };
    found.jmap_url = jmap_url;
    Json(found).into_response()
}
