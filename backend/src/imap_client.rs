use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::{Result, anyhow};
use async_imap::Client;
use futures_util::StreamExt;
use rustls_pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, rustls};

use crate::email_db::MessageHeader;
use crate::public_net::ServerPolicy;

pub type ImapSession = async_imap::Session<tokio_rustls::client::TlsStream<Deadline<TcpStream>>>;

/// How long an IMAP server may take: one account's server must not hold its sync (or a request) forever. Limits
/// no real server reaches.
///
/// Connecting (TCP).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The TLS handshake, the greeting and the sign-in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(60);
/// A message sent over SMTP, from its envelope to the server's word that it took it (RFC 5321 4.5.3.2 has clients wait
/// 10 minutes for that alone).
const SMTP_SEND_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// A connection on which nothing moves (no byte read or written while one is awaited) this long is dropped.
pub const READ_TIMEOUT: Duration = Duration::from_secs(300);
/// The same for an IDLE connection, which waits 25 minutes between its commands (RFC 2177).
pub const IDLE_READ_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// A message's source fetched: larger ones are skipped (logged) by the sizes the server gives, and dropped when
/// they turn out larger. Mail providers take messages of up to 50–150 MB; IMAP providers' limits are lower.
pub const MAX_MESSAGE_BYTES: u64 = 150 * 1024 * 1024;
/// The UIDs whose headers one fetch asks for.
pub const HEADER_FETCH_UIDS: usize = 500;

/// A stream whose reads and writes fail with `TimedOut` once one has waited `timeout` without progress.
#[derive(Debug)]
pub struct Deadline<S> {
    inner: S,
    timeout: Duration,
    read: Option<Pin<Box<tokio::time::Sleep>>>,
    write: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S> Deadline<S> {
    pub fn new(inner: S, timeout: Duration) -> Self {
        Self {
            inner,
            timeout,
            read: None,
            write: None,
        }
    }
}

/// `Ready` progress clears the timer; `Pending` starts it (once) and fails when it ran out.
fn waited<T>(
    poll: Poll<std::io::Result<T>>,
    timer: &mut Option<Pin<Box<tokio::time::Sleep>>>,
    timeout: Duration,
    cx: &mut Context<'_>,
) -> Poll<std::io::Result<T>> {
    match poll {
        Poll::Ready(r) => {
            *timer = None;
            Poll::Ready(r)
        }
        Poll::Pending => {
            let sleep = timer.get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)));
            match sleep.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    *timer = None;
                    Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the server did not answer in time",
                    )))
                }
                Poll::Pending => Poll::Pending,
            }
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Deadline<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_read(cx, buf);
        waited(poll, &mut this.read, this.timeout, cx)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Deadline<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_write(cx, buf);
        waited(poll, &mut this.write, this.timeout, cx)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_flush(cx);
        waited(poll, &mut this.write, this.timeout, cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// Shared TLS config (bundled webpki roots) for IMAP and reqwest, so no system CA store is needed.
pub fn tls_config() -> rustls::ClientConfig {
    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[cfg(test)]
    root_store.add_parsable_certificates(test_ca());
    // The provider installed at startup (ring; tests install it too).
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .expect("a rustls crypto provider is installed at startup");
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the provider supports TLS 1.2 and 1.3")
        .with_root_certificates(root_store)
        .with_no_client_auth()
}

/// The authority of the mail servers of `scripts/mail-test.sh` (`email/mail_server_tests.rs`), if they are tested.
#[cfg(test)]
fn test_ca() -> Vec<rustls_pki_types::CertificateDer<'static>> {
    use rustls_pki_types::pem::PemObject;
    std::env::var("MAIL_TEST_CA")
        .ok()
        .map(|path| rustls_pki_types::CertificateDer::from_pem_file(path).unwrap())
        .into_iter()
        .collect()
}

fn tls_connector() -> Result<TlsConnector> {
    Ok(TlsConnector::from(Arc::new(tls_config())))
}

/// Connects and signs in to an IMAP server over TLS: to an address `servers` allows (the one checked, not the name
/// resolved again), the certificate verified against the host name.
pub async fn connect(
    servers: &ServerPolicy,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<ImapSession> {
    connect_with_timeout(servers, host, port, username, password, READ_TIMEOUT).await
}

/// `connect`, the connection dropped once it waited `read_timeout` without progress (`Deadline`).
pub async fn connect_with_timeout(
    servers: &ServerPolicy,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    read_timeout: Duration,
) -> Result<ImapSession> {
    let connector = tls_connector()?;
    let addrs = servers.connect_addrs(host, port).await?;
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addrs[..]))
        .await
        .map_err(|_| timed_out(format!("IMAP connection to {host} timed out")))??;
    let server_name: ServerName<'static> = ServerName::try_from(host.to_owned())
        .map_err(|_| anyhow!("invalid IMAP hostname: {host}"))?;
    let login = async {
        let tls_stream = connector
            .connect(server_name, Deadline::new(tcp, read_timeout))
            .await?;
        let client = Client::new(tls_stream);
        client
            .login(username, password)
            .await
            .map_err(|(e, _)| login_failed(e))
    };
    tokio::time::timeout(LOGIN_TIMEOUT, login)
        .await
        .map_err(|_| timed_out(format!("IMAP sign-in at {host} timed out")))?
}

fn timed_out(what: String) -> anyhow::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, what).into()
}

/// The IMAP server refused the username or the password (not a server that cannot check them just now).
#[derive(Debug)]
pub struct SignInRefused(String);

impl std::fmt::Display for SignInRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IMAP login failed: {}", self.0)
    }
}

impl std::error::Error for SignInRefused {}

fn login_failed(e: async_imap::error::Error) -> anyhow::Error {
    let said = e.to_string();
    match e {
        // RFC 5530: codes of a refusal that has nothing to do with the credentials
        async_imap::error::Error::No(_)
            if !["UNAVAILABLE", "INUSE", "LIMIT", "SERVERBUG"]
                .iter()
                .any(|code| said.contains(code)) =>
        {
            SignInRefused(said).into()
        }
        e => anyhow::Error::from(e).context("IMAP login failed"),
    }
}

/// A mailbox as the server lists it.
pub struct ServerMailbox {
    pub name: String,
    pub delimiter: Option<String>,
    pub subscribed: bool,
    /// what it is for, by its special-use attribute (RFC 6154): `junk`, `trash`, or empty for anything else
    pub special: &'static str,
}

/// Every mailbox on the server.
pub async fn list_mailboxes(session: &mut ImapSession) -> Result<Vec<ServerMailbox>> {
    use async_imap::types::NameAttribute;
    let mut stream = session.list(None, Some("*")).await?;
    let mut out = Vec::new();
    while let Some(item) = stream.next().await {
        let name_info = item?;
        let name = name_info.name().to_owned();
        let delim = name_info.delimiter().map(|d| d.to_owned());
        let subscribed = !name_info.attributes().iter().any(|a| match a {
            NameAttribute::NoSelect => true,
            // (RFC 5258: only there because mailboxes below it are)
            NameAttribute::Extension(other) => other.eq_ignore_ascii_case("\\NonExistent"),
            _ => false,
        });
        let special = name_info
            .attributes()
            .iter()
            .map(|a| match a {
                NameAttribute::Junk => "junk",
                NameAttribute::Trash => "trash",
                NameAttribute::Extension(other)
                    if other.eq_ignore_ascii_case("\\Spam")
                        || other.eq_ignore_ascii_case("\\Junk") =>
                {
                    "junk"
                }
                _ => "",
            })
            .find(|s| !s.is_empty())
            .unwrap_or("");
        out.push(ServerMailbox {
            name,
            delimiter: delim,
            subscribed,
            special,
        });
    }
    Ok(out)
}

/// Selects a mailbox and returns its UIDVALIDITY.
pub async fn select_mailbox(session: &mut ImapSession, mailbox: &str) -> Result<(u32, u32)> {
    let mb = session.select(mailbox).await?;
    let uidvalidity = mb.uid_validity.unwrap_or(0);
    let exists = mb.exists;
    Ok((uidvalidity, exists))
}

/// Whether the server says that it has no such mailbox (one it only lets nobody open counts as gone, too). Nothing is
/// selected afterwards.
pub async fn is_gone(session: &mut ImapSession, mailbox: &str) -> Result<bool> {
    match session.select(mailbox).await {
        Ok(_) => Ok(false),
        Err(async_imap::error::Error::No(_)) => Ok(true),
        Err(e) => Err(e.into()),
    }
}

/// Returns all UIDs in the currently-selected mailbox, which held `exists` messages when it was selected.
pub async fn fetch_all_uids(session: &mut ImapSession, exists: u32) -> Result<Vec<u32>> {
    let uid_set = session.uid_search("ALL").await?;
    // (async-imap gives no UIDs when the server refuses the search: every cached message would count as deleted)
    anyhow::ensure!(
        exists == 0 || !uid_set.is_empty(),
        "the server listed none of the mailbox's {exists} messages"
    );
    let mut v: Vec<u32> = uid_set.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

/// Returns true when the selected mailbox advertises save-date storage.
pub async fn selected_mailbox_supports_savedate(session: &mut ImapSession) -> Result<bool> {
    if !session.capabilities().await?.has_str("SAVEDATE") {
        return Ok(false);
    }
    let all_uids = session.uid_search("ALL").await?;
    if all_uids.is_empty() {
        return Ok(true);
    }
    Ok(!session.uid_search("SAVEDATESUPPORTED").await?.is_empty())
}

/// Finds UIDs whose RFC 8514 save date is before the given IMAP date.
pub async fn search_saved_before(session: &mut ImapSession, imap_date: &str) -> Result<Vec<u32>> {
    let uid_set = session
        .uid_search(format!("SAVEDBEFORE {imap_date}"))
        .await?;
    let mut v: Vec<u32> = uid_set.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

fn flag_name(flag: async_imap::types::Flag<'_>) -> String {
    match flag {
        async_imap::types::Flag::Seen => "\\Seen".to_owned(),
        async_imap::types::Flag::Answered => "\\Answered".to_owned(),
        async_imap::types::Flag::Flagged => "\\Flagged".to_owned(),
        async_imap::types::Flag::Deleted => "\\Deleted".to_owned(),
        async_imap::types::Flag::Draft => "\\Draft".to_owned(),
        // (about the connection that was told of the message first, nothing of the message)
        async_imap::types::Flag::Recent => String::new(),
        async_imap::types::Flag::Custom(c) => c.to_string(),
        _ => String::new(),
    }
}

fn fetch_flags(fetch: &async_imap::types::Fetch) -> Vec<String> {
    fetch
        .flags()
        .map(flag_name)
        .filter(|s| !s.is_empty())
        .collect()
}

/// Fetches only IMAP flags for a list of UIDs in the currently-selected mailbox.
pub async fn fetch_message_flags(
    session: &mut ImapSession,
    uids: &[u32],
) -> Result<Vec<(u32, Vec<String>)>> {
    if uids.is_empty() {
        return Ok(vec![]);
    }
    let uid_set = uids_to_set(uids);
    let mut stream = session.uid_fetch(&uid_set, "(FLAGS)").await?;
    let mut out = Vec::new();
    while let Some(item) = stream.next().await {
        let fetch = item?;
        if let Some(uid) = fetch.uid {
            out.push((uid, fetch_flags(&fetch)));
        }
    }
    Ok(out)
}

/// Fetches headers for a list of UIDs. Returns parsed MessageHeaders.
pub async fn fetch_headers(session: &mut ImapSession, uids: &[u32]) -> Result<Vec<MessageHeader>> {
    if uids.is_empty() {
        return Ok(vec![]);
    }
    let uid_set = uids_to_set(uids);
    let fetch_items = "(FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC REPLY-TO SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO)])";

    let mut stream = session.uid_fetch(&uid_set, fetch_items).await?;
    let mut headers = Vec::new();
    while let Some(item) = stream.next().await {
        let fetch = item?;
        let uid = match fetch.uid {
            Some(u) => u,
            None => continue,
        };

        let flags = fetch_flags(&fetch);
        let size = fetch.size.map(|s| s as i64);
        headers.push(header_from_bytes(
            uid,
            fetch.header().unwrap_or_default(),
            &flags,
            size,
            fetch.internal_date().map(|d| d.timestamp()),
        ));
    }
    Ok(headers)
}

/// The cached header row of a message from its header section (an IMAP header fetch, or a JMAP email's raw header
/// fields), its flags and size, and when the server received it.
pub(crate) fn header_from_bytes(
    uid: u32,
    header_bytes: &[u8],
    flags: &[String],
    size: Option<i64>,
    received: Option<i64>,
) -> MessageHeader {
    let flags_json = serde_json::to_string(flags).unwrap_or_default();
    let (
        message_id,
        thread_id,
        from_addr,
        to_addrs,
        cc_addrs,
        reply_to_addrs,
        subject,
        sent_at,
        from_emails,
        to_emails,
        cc_emails,
    ) = if header_bytes.is_empty() {
        Default::default()
    } else {
        parse_header_bytes(header_bytes)
    };
    MessageHeader {
        uid: uid as i64,
        message_id,
        thread_id,
        from_addr,
        to_addrs: to_addrs.map(|v| serde_json::to_string(&v).unwrap_or_default()),
        cc_addrs: cc_addrs.map(|v| serde_json::to_string(&v).unwrap_or_default()),
        reply_to_addrs: Some(serde_json::to_string(&reply_to_addrs).unwrap_or_default()),
        subject,
        sent_at: believable_date(sent_at, received),
        flags: Some(flags_json),
        has_attachments: false,
        size,
        from_emails,
        to_emails,
        cc_emails,
    }
}

/// When a message was sent: its Date, but when the server received it where the Date is missing or lies more than a
/// day after that. The lists are sorted by it, so the one would never be seen and the other stay on top.
fn believable_date(date: Option<i64>, received: Option<i64>) -> Option<i64> {
    const DAY: i64 = 24 * 60 * 60;
    match (date.filter(|date| *date > 0), received) {
        (Some(date), Some(received)) if date > received.saturating_add(DAY) => Some(received),
        (date, received) => date.or(received),
    }
}

/// Parsed attachment extracted from a MIME message.
pub struct AttachmentPart {
    pub filename: Option<String>,
    pub content_type: String,
    pub content_id: Option<String>,
    pub size: i64,
    pub part_index: usize,
}

/// What the sync keeps of a message's body: its text for the search index, and whether it is signed (the reader reads
/// the body itself from the message's source).
pub struct MessageRenderBody {
    pub search_text: String,
    pub is_signed: bool,
}

/// Fetches full raw bodies for a list of UIDs in one IMAP command.
/// Detect PGP-encrypted content in raw message bytes.
pub fn detect_pgp_encrypted(raw: &[u8]) -> bool {
    let mime = String::from_utf8_lossy(raw).to_ascii_lowercase();
    (mime.contains("multipart/encrypted") && mime.contains("application/pgp-encrypted"))
        || raw.windows(27).any(|w| w == b"-----BEGIN PGP MESSAGE-----")
}

pub fn detect_pgp_signed(raw: &[u8]) -> bool {
    let mime = String::from_utf8_lossy(raw).to_ascii_lowercase();
    (mime.contains("multipart/signed") && mime.contains("application/pgp-signature"))
        || raw
            .windows(b"-----BEGIN PGP SIGNED MESSAGE-----".len())
            .any(|w| w == b"-----BEGIN PGP SIGNED MESSAGE-----")
}

/// A message's source as the sync caches it: (UID, raw bytes, render body, has attachments, attachments).
pub type FetchedBody = (u32, Vec<u8>, MessageRenderBody, bool, Vec<AttachmentPart>);

/// What becomes of a fetched source in `fetch_bodies`.
#[derive(Debug, PartialEq)]
enum Take {
    Keep,
    /// larger than a message may be: not kept, its size recorded
    Oversized,
    /// the batch holds enough already: fetched again next time
    Later,
}

/// The sources one fetch keeps: each at most `max_message` bytes, together at most `max_total` (the first one
/// always, so that every fetch makes progress).
struct BodyBudget {
    max_message: u64,
    max_total: u64,
    kept: u64,
}

impl BodyBudget {
    fn new(max_message: u64, max_total: u64) -> Self {
        Self {
            max_message,
            max_total,
            kept: 0,
        }
    }

    fn take(&mut self, len: u64) -> Take {
        if len > self.max_message {
            Take::Oversized
        } else if self.kept > 0 && self.kept.saturating_add(len) > self.max_total {
            Take::Later
        } else {
            self.kept += len;
            Take::Keep
        }
    }
}

/// What `fetch_bodies` got:the sources it kept, and the messages larger than the limit (UID, size), which were
/// not.
#[derive(Default)]
pub struct FetchedBodies {
    pub bodies: Vec<FetchedBody>,
    pub oversized: Vec<(u32, u64)>,
}

/// Returns raw bytes plus the small render body and attachment index for each UID. A source larger than
/// `max_message` is not kept (`oversized`); once the kept sources hold `max_total` bytes (the server's sizes said
/// less), the rest of the answer is read and dropped, for the next fetch.
pub async fn fetch_bodies(
    session: &mut ImapSession,
    uids: &[u32],
    max_message: u64,
    max_total: u64,
) -> Result<FetchedBodies> {
    let mut out = FetchedBodies::default();
    if uids.is_empty() {
        return Ok(out);
    }
    let uid_set = uids_to_set(uids);
    let mut stream = session.uid_fetch(&uid_set, "(BODY.PEEK[])").await?;
    let mut budget = BodyBudget::new(max_message, max_total);
    while let Some(item) = stream.next().await {
        let fetch = item?;
        let uid = match fetch.uid {
            Some(u) => u,
            None => continue,
        };
        if let Some(body_bytes) = fetch.body() {
            let len = body_bytes.len() as u64;
            match budget.take(len) {
                Take::Keep => {}
                Take::Oversized => {
                    out.oversized.push((uid, len));
                    continue;
                }
                Take::Later => continue,
            }
            let raw = body_bytes.to_vec();
            let (render_body, has_attach, attachments) = parse_body_bytes(body_bytes)?;
            out.bodies
                .push((uid, raw, render_body, has_attach, attachments));
        }
    }
    Ok(out)
}

/// Moves a message to `dest_mailbox` using MOVE (RFC 6851) when the server
/// supports it, otherwise falls back to COPY + \Deleted + EXPUNGE.
pub async fn move_message_on_server(
    session: &mut ImapSession,
    uid: u32,
    dest_mailbox: &str,
) -> Result<()> {
    if session.capabilities().await?.has_str("MOVE") {
        session.uid_mv(&uid.to_string(), dest_mailbox).await?;
    } else {
        session.uid_copy(&uid.to_string(), dest_mailbox).await?;
        delete_on_server_batch(session, &[uid]).await?;
    }
    Ok(())
}

/// Stores the \Deleted flag and expunges on the server.
pub async fn delete_on_server(session: &mut ImapSession, uid: u32) -> Result<()> {
    delete_on_server_batch(session, &[uid]).await
}

/// Stores the \Deleted flag for a UID set and expunges it on the server.
pub async fn delete_on_server_batch(session: &mut ImapSession, uids: &[u32]) -> Result<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let uid_set = uids_to_set(uids);
    // (run so that a refusal is an error: async-imap's own commands for these do not tell)
    session
        .run_command_and_check_ok(format!("UID STORE {uid_set} +FLAGS.SILENT (\\Deleted)"))
        .await?;
    // Expunge only the targeted UIDs when the server supports UIDPLUS, so other messages flagged \Deleted aren't purged
    // as collateral; otherwise fall back to a mailbox-wide EXPUNGE.
    let expunge = if session.capabilities().await?.has_str("UIDPLUS") {
        format!("UID EXPUNGE {uid_set}")
    } else {
        "EXPUNGE".to_owned()
    };
    session.run_command_and_check_ok(expunge).await?;
    Ok(())
}

/// Whether a client may set or clear `flag`: one of the system flags a client stores (RFC 3501 2.3.2; not
/// `\Recent`), or a keyword: an atom (no space, control, `(`, `)`, `{`, `%`, `*`, `"`, `\` or `]`) of at most 255
/// characters, as JMAP limits keywords (`$Junk`, `$NotJunk`, `$Forwarded`, `$MDNSent`, …). The STORE command is
/// written with the flags as they are, so anything else could end the command and start another.
pub fn is_storable_flag(flag: &str) -> bool {
    const SYSTEM: [&str; 5] = ["\\Seen", "\\Answered", "\\Flagged", "\\Deleted", "\\Draft"];
    if SYSTEM.iter().any(|s| s.eq_ignore_ascii_case(flag)) {
        return true;
    }
    !flag.is_empty()
        && flag.len() <= 255
        && flag.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(b, b'(' | b')' | b'{' | b'%' | b'*' | b'"' | b'\\' | b']')
        })
}

/// Sets or clears flags on the server. Only flags `is_storable_flag` allows.
pub async fn set_flags(
    session: &mut ImapSession,
    uid: u32,
    flags: &[&str],
    set: bool,
) -> Result<()> {
    anyhow::ensure!(
        flags.iter().all(|f| is_storable_flag(f)),
        "not an IMAP flag: {flags:?}"
    );
    let sign = if set { '+' } else { '-' };
    session
        .run_command_and_check_ok(format!(
            "UID STORE {uid} {sign}FLAGS.SILENT ({})",
            flags.join(" ")
        ))
        .await?;
    Ok(())
}

/// Appends a transmitted RFC 5322 message to the account's existing sent mailbox.
/// Returns the mailbox name when a suitable destination was found (one is made in an account without). Nothing is
/// appended when a message with its Message-ID (`id`, bare) is there: some servers, Gmail's among them, keep what goes
/// out through them by themselves.
pub async fn append_to_sent(
    servers: &ServerPolicy,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    raw_message: &[u8],
    id: Option<&str>,
) -> Result<Option<String>> {
    let mut session = connect(servers, host, port, username, password).await?;
    let sent_mailbox = match find_sent_mailbox(&mut session).await? {
        None => create_mailbox(&mut session, "Sent").await?,
        found => found,
    };
    if let Some(mailbox) = &sent_mailbox {
        if let Some(id) = id {
            let looked = async {
                select_mailbox(&mut session, mailbox).await?;
                search_message_id(&mut session, id).await
            };
            match looked.await {
                Ok(there) if !there.is_empty() => {
                    let _ = session.logout().await;
                    return Ok(sent_mailbox);
                }
                Ok(_) => {}
                // (rather twice than not at all)
                Err(e) => eprintln!("[imap] looking for a sent message in {mailbox:?}: {e}"),
            }
        }
        append_message(&mut session, mailbox, "\\Seen", raw_message).await?;
    }
    let _ = session.logout().await;
    Ok(sent_mailbox)
}

/// Where a draft went and what it replaced: the drafts mailbox and the UIDs of the earlier copies deleted there.
pub struct DraftsChange {
    pub mailbox: String,
    pub deleted: Vec<u32>,
}

/// Stores a draft in the account's drafts mailbox (`\Seen \Draft`) and deletes the earlier copies of it there: the
/// messages with the same Message-ID but the newest (the one just appended has the highest UID). `None` when the
/// account has no drafts mailbox.
pub async fn save_draft(
    servers: &ServerPolicy,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    raw_message: &[u8],
    message_id: &str,
) -> Result<Option<DraftsChange>> {
    let mut session = connect(servers, host, port, username, password).await?;
    let result = async {
        let mailbox = match find_drafts_mailbox(&mut session).await? {
            None => create_mailbox(&mut session, "Drafts").await?,
            found => found,
        };
        let Some(mailbox) = mailbox else {
            return Ok(None);
        };
        append_message(&mut session, &mailbox, "\\Seen \\Draft", raw_message).await?;
        // the draft is kept: an earlier copy that cannot be removed is logged, not the save's failure (a retry
        // would only add a copy)
        let cleanup = async {
            select_mailbox(&mut session, &mailbox).await?;
            let mut uids = search_message_id(&mut session, message_id).await?;
            uids.sort_unstable();
            uids.pop();
            delete_on_server_batch(&mut session, &uids).await?;
            Ok::<_, anyhow::Error>(uids)
        }
        .await;
        let deleted = cleanup.unwrap_or_else(|e| {
            eprintln!("[imap] earlier copies of a draft in {mailbox:?} not removed: {e}");
            Vec::new()
        });
        Ok(Some(DraftsChange { mailbox, deleted }))
    }
    .await;
    let _ = session.logout().await;
    result
}

/// Deletes every copy of a draft (its Message-ID) from the account's drafts mailbox, once it was sent. `None` when
/// the account has no drafts mailbox.
pub async fn delete_draft(
    servers: &ServerPolicy,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    message_id: &str,
) -> Result<Option<DraftsChange>> {
    let mut session = connect(servers, host, port, username, password).await?;
    let result = async {
        let Some(mailbox) = find_drafts_mailbox(&mut session).await? else {
            return Ok(None);
        };
        select_mailbox(&mut session, &mailbox).await?;
        let uids = search_message_id(&mut session, message_id).await?;
        delete_on_server_batch(&mut session, &uids).await?;
        Ok(Some(DraftsChange {
            mailbox,
            deleted: uids,
        }))
    }
    .await;
    let _ = session.logout().await;
    result
}

/// The UIDs of the selected mailbox's messages whose Message-ID is `message_id` (bare, without `<>`): SEARCH HEADER
/// matches substrings, so each hit's Message-ID is fetched and compared exactly.
pub async fn search_message_id(session: &mut ImapSession, message_id: &str) -> Result<Vec<u32>> {
    let id = quote_imap_string(message_id)?;
    let hits: Vec<u32> = session
        .uid_search(format!("HEADER Message-ID {id}"))
        .await?
        .into_iter()
        .collect();
    if hits.is_empty() {
        return Ok(hits);
    }
    let mut exact = Vec::new();
    let mut stream = session
        .uid_fetch(uids_to_set(&hits), "BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)]")
        .await?;
    while let Some(item) = stream.next().await {
        let fetch = item?;
        let (Some(uid), Some(header)) = (fetch.uid, fetch.header()) else {
            continue;
        };
        if same_message_id(header, message_id) {
            exact.push(uid);
        }
    }
    Ok(exact)
}

/// Whether a header section's Message-ID is `message_id` (bare).
fn same_message_id(header: &[u8], message_id: &str) -> bool {
    mail_parser::MessageParser::default()
        .parse(header)
        .and_then(|m| {
            m.message_id()
                .map(|id| id.trim_matches(['<', '>']) == message_id)
        })
        .unwrap_or(false)
}

async fn append_message(
    session: &mut ImapSession,
    mailbox: &str,
    flags: &str,
    raw_message: &[u8],
) -> Result<()> {
    use async_imap::imap_proto::{Response, Status};
    use tokio::io::AsyncWriteExt;

    let mailbox_arg = quote_imap_string(mailbox)?;
    let request_id = session
        .run_command(format!(
            "APPEND {mailbox_arg} ({flags}) {{{}}}",
            raw_message.len()
        ))
        .await?;

    loop {
        let response = session.read_response().await?.ok_or_else(|| {
            anyhow!("IMAP connection closed while appending to mailbox {mailbox:?}")
        })?;
        match response.parsed() {
            Response::Continue { .. } => break,
            Response::Done {
                tag,
                status,
                outcome,
            } if tag == &request_id => {
                return Err(anyhow!(
                    "IMAP APPEND to mailbox {mailbox:?} rejected before upload: {status:?} {:?} {}",
                    outcome.code,
                    outcome.information.as_deref().unwrap_or("")
                ));
            }
            _ => {}
        }
    }

    session.as_mut().write_all(raw_message).await?;
    session.as_mut().write_all(b"\r\n").await?;
    session.as_mut().flush().await?;

    loop {
        let response = session.read_response().await?.ok_or_else(|| {
            anyhow!("IMAP connection closed while completing APPEND to mailbox {mailbox:?}")
        })?;
        if let Response::Done {
            tag,
            status,
            outcome,
        } = response.parsed()
        {
            if tag != &request_id {
                continue;
            }
            return match status {
                Status::Ok => Ok(()),
                _ => Err(anyhow!(
                    "IMAP APPEND to mailbox {mailbox:?} rejected after upload: {status:?} {:?} {}",
                    outcome.code,
                    outcome.information.as_deref().unwrap_or("")
                )),
            };
        }
    }
}

fn quote_imap_string(value: &str) -> Result<String> {
    if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err(anyhow!("invalid IMAP mailbox name"));
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

async fn find_sent_mailbox(session: &mut ImapSession) -> Result<Option<String>> {
    find_special_mailbox(
        session,
        |a| matches!(a, async_imap::types::NameAttribute::Sent),
        "sent",
        &[
            "sent",
            "sent mail",
            "sent messages",
            "sent items",
            "gesendet",
            "gesendete elemente",
            "gesendete objekte",
            "gesendete nachrichten",
        ],
    )
    .await
}

async fn find_drafts_mailbox(session: &mut ImapSession) -> Result<Option<String>> {
    find_special_mailbox(
        session,
        |a| matches!(a, async_imap::types::NameAttribute::Drafts),
        "drafts",
        // (names come as the server writes them, in modified UTF-7)
        &["drafts", "draft", "entw&apw-rfe", "entwürfe", "entwurf"],
    )
    .await
}

/// The account's archive or trash (`kind`), by its special-use attribute, else by its name, else made. Without an
/// archive the mailbox of all mail is it (Gmail's: a mail is archived by being there alone).
pub async fn find_or_create_mailbox(
    servers: &ServerPolicy,
    account: &crate::email_db::ImapAccountRow,
    kind: &str,
) -> Result<Option<String>> {
    use async_imap::types::NameAttribute::{All, Archive, Trash};
    let port = account.port as u16;
    let (user, password) = (&account.username, &account.password);
    let mut session = connect(servers, &account.host, port, user, password).await?;
    let result = async {
        if kind == "trash" {
            let found =
                find_special_mailbox(&mut session, |a| matches!(a, Trash), kind, &[]).await?;
            return match found {
                None => create_mailbox(&mut session, "Trash").await,
                found => Ok(found),
            };
        }
        if let Some(name) =
            find_special_mailbox(&mut session, |a| matches!(a, Archive), kind, &[]).await?
        {
            return Ok(Some(name));
        }
        match find_special_mailbox(&mut session, |a| matches!(a, All), "all", &[]).await? {
            None => create_mailbox(&mut session, "Archive").await,
            found => Ok(found),
        }
    }
    .await;
    let _ = session.logout().await;
    result
}

/// Makes a mailbox an account does not have, for the copies of sent mails or the drafts: some servers make none by
/// themselves, and those would be lost. Below the inbox where the server wants all mailboxes there; `None` when it refuses.
async fn create_mailbox(session: &mut ImapSession, name: &str) -> Result<Option<String>> {
    let delimiter = {
        let mut stream = session.list(None, Some("INBOX")).await?;
        let mut found = None;
        while let Some(item) = stream.next().await {
            found = found.or(item?.delimiter().map(str::to_owned));
        }
        found.unwrap_or_else(|| ".".to_owned())
    };
    for name in [name.to_owned(), format!("INBOX{delimiter}{name}")] {
        match session.create(&name).await {
            Ok(()) => {
                let _ = session.subscribe(&name).await;
                return Ok(Some(name));
            }
            Err(async_imap::error::Error::No(e)) => {
                eprintln!("[imap] the server makes no mailbox {name:?}: {e}")
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}

/// The mailbox with a special-use attribute (RFC 6154), else the first whose last part is one of `names` or reads as
/// `kind` (`mailbox_kind`).
async fn find_special_mailbox(
    session: &mut ImapSession,
    special: impl Fn(&async_imap::types::NameAttribute<'_>) -> bool,
    kind: &str,
    names: &[&str],
) -> Result<Option<String>> {
    let mut stream = session.list(None, Some("*")).await?;
    // (read to its end: what is left of an answer would be taken for the next command's)
    let (mut found, mut fallback) = (None, None);
    while let Some(item) = stream.next().await {
        let info = item?;
        let name = info.name().to_owned();
        if info
            .attributes()
            .iter()
            .any(|a| matches!(a, async_imap::types::NameAttribute::NoSelect))
        {
            continue;
        }
        if found.is_none() && info.attributes().iter().any(&special) {
            found = Some(name);
            continue;
        }

        let leaf = name
            .rsplit(|c| c == '/' || c == '.')
            .next()
            .unwrap_or(&name)
            .to_lowercase();
        if fallback.is_none()
            && (names.contains(&leaf.as_str()) || crate::email_db::mailbox_kind(&name) == kind)
        {
            fallback = Some(name);
        }
    }
    Ok(found.or(fallback))
}

/// What editing a draft needs beyond the cached row: its Bcc (kept in the draft, never in a sent message) and the
/// message it answers or passes on (`<id>` lists, as the headers write them; the last in `X-Forwarded-Message-Id`, as
/// Thunderbird writes it).
pub struct DraftFields {
    pub bcc: Vec<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub forwards: Option<String>,
}

/// The [`DraftFields`] of a message's header section.
pub fn draft_fields(header_bytes: &[u8]) -> DraftFields {
    let ids = |list: Option<mail_parser::TextList<'_>>| {
        let ids: Vec<String> = list
            .map(|l| {
                l.iter()
                    .flat_map(|item| item.split_whitespace())
                    .map(|id| format!("<{}>", id.trim_matches(['<', '>'])))
                    .collect()
            })
            .unwrap_or_default();
        (!ids.is_empty()).then(|| ids.join(" "))
    };
    match mail_parser::MessageParser::default().parse(header_bytes) {
        Some(msg) => DraftFields {
            bcc: msg.bcc().map(address_to_clean_strings).unwrap_or_default(),
            in_reply_to: ids(msg.in_reply_to()),
            references: ids(msg.references()),
            forwards: msg
                .headers()
                .value("X-Forwarded-Message-Id")
                .and_then(|v| v.as_text())
                .and_then(|v| v.split_whitespace().next())
                .map(|id| format!("<{}>", id.trim_matches(['<', '>']))),
        },
        None => DraftFields {
            bcc: Vec::new(),
            in_reply_to: None,
            references: None,
            forwards: None,
        },
    }
}

// ── Header parsing ────────────────────────────────────────────────────────────

fn parse_header_bytes(
    bytes: &[u8],
) -> (
    Option<String>,      // message_id
    Option<String>,      // thread_id (from In-Reply-To / References)
    Option<String>,      // from_addr
    Option<Vec<String>>, // to_addrs
    Option<Vec<String>>, // cc_addrs
    Vec<String>,         // reply_to_addrs
    Option<String>,      // subject
    Option<i64>,         // sent_at
    Vec<String>,         // from_emails (lowercased, name stripped)
    Vec<String>,         // to_emails
    Vec<String>,         // cc_emails
) {
    use mail_parser::MessageParser;
    let parser = MessageParser::default();
    let msg = match parser.parse(bytes) {
        Some(m) => m,
        None => return Default::default(),
    };

    let message_id = msg.message_id().map(str::to_owned);

    // Store the direct reply parent when available, otherwise the nearest
    // referenced ancestor for messages without In-Reply-To.
    let thread_id = first_id(msg.in_reply_to()).or_else(|| last_id(msg.references()));

    // `from_addr` as written: it is part of what makes rows one message (thread dedupe, imported events), so it is
    // cleaned where it is sent (`display_text::clean`), not here. The display strings without that role are cleaned
    // here.
    let from_addr = msg.from().map(|a| {
        let addrs = address_to_strings(a);
        addrs.into_iter().next().unwrap_or_default()
    });
    let to_addrs = msg.to().map(address_to_clean_strings);
    let cc_addrs = msg.cc().map(address_to_clean_strings);
    let reply_to_addrs = msg
        .reply_to()
        .map(address_to_clean_strings)
        .unwrap_or_default();
    let from_emails = msg.from().map(address_to_emails).unwrap_or_default();
    let to_emails = msg.to().map(address_to_emails).unwrap_or_default();
    let cc_emails = msg.cc().map(address_to_emails).unwrap_or_default();
    let subject = crate::display_text::clean_opt(msg.subject());
    let sent_at = msg.date().map(|dt| dt.to_timestamp());

    (
        message_id,
        thread_id,
        from_addr,
        to_addrs,
        cc_addrs,
        reply_to_addrs,
        subject,
        sent_at,
        from_emails,
        to_emails,
        cc_emails,
    )
}

/// Extracts formatted Reply-To addresses from raw message bytes.
pub fn parse_reply_to(bytes: &[u8]) -> Vec<String> {
    mail_parser::MessageParser::default()
        .parse_headers(bytes)
        .and_then(|msg| msg.reply_to().map(address_to_clean_strings))
        .unwrap_or_default()
}

/// The first word of the first item of a message-ID list header.
fn first_id(list: Option<mail_parser::TextList<'_>>) -> Option<String> {
    list?.first()?.split_whitespace().next().map(str::to_owned)
}

/// The last word of the last item of a message-ID list header.
fn last_id(list: Option<mail_parser::TextList<'_>>) -> Option<String> {
    list?.last()?.split_whitespace().last().map(str::to_owned)
}

fn address_to_strings(addrs: mail_parser::AddressList<'_>) -> Vec<String> {
    addrs.mailboxes().map(format_addr).collect()
}

/// [`address_to_strings`] without hidden characters (`display_text::clean`).
fn address_to_clean_strings(addrs: mail_parser::AddressList<'_>) -> Vec<String> {
    addrs
        .mailboxes()
        .map(|a| crate::display_text::clean_owned(format_addr(a)))
        .collect()
}

/// Extracts the bare email addresses (lowercased, display name dropped) from an
/// address header, for the normalized `message_addresses` lookup table.
fn address_to_emails(addrs: mail_parser::AddressList<'_>) -> Vec<String> {
    addrs
        .mailboxes()
        .filter_map(|a| a.address().map(|e| e.trim().to_lowercase()))
        .filter(|e| !e.is_empty())
        .collect()
}

/// A mailbox for display (`Name <addr>`). The name is decoded text a sender chose, so it can never forge an
/// angle-address: `<` and `>` are dropped from it (and from a malformed address), and it is quoted (RFC 5322) when
/// it holds characters that would split or reshape an address list (`"Smith, Ann" <ann@x>`).
fn format_addr(a: mail_parser::Mailbox<'_>) -> String {
    let name = a
        .name()
        .map(|n| n.replace(['<', '>'], "").trim().to_owned())
        .filter(|n| !n.is_empty())
        .map(|n| {
            if n.contains([',', ';', ':', '"', '\\', '@', '(', ')', '[', ']']) {
                format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                n
            }
        });
    let addr = a.address().map(|addr| addr.replace(['<', '>'], ""));
    match (name, addr) {
        (Some(name), Some(addr)) => format!("{name} <{addr}>"),
        (None, Some(addr)) => addr,
        (Some(name), None) => name,
        _ => String::new(),
    }
}

/// The address of [`single_sender_mailbox`] alone.
#[cfg(test)]
pub fn single_sender(header_bytes: &[u8]) -> Option<String> {
    single_sender_mailbox(header_bytes).map(|(addr, _)| addr)
}

/// The bare address (trimmed, lowercased, as keys are stored) of a message's sender: the From header's single
/// mailbox, with its display name (decoded, as the sender wrote it; `None` without one). None for no From, more
/// than one From field, a group, not exactly one mailbox, or no address; also when the header section does not end
/// within `header_bytes`. What a sender's keys are bound to, never the display string `format_addr` makes.
pub fn single_sender_mailbox(header_bytes: &[u8]) -> Option<(String, Option<String>)> {
    use mail_parser::{Address, HeaderName, MessageParser};
    let crlf = header_bytes.windows(4).position(|w| w == b"\r\n\r\n");
    let lf = header_bytes.windows(2).position(|w| w == b"\n\n");
    let end = crlf.into_iter().chain(lf).min()?;
    let msg = MessageParser::default().parse_headers(&header_bytes[..end + 2])?;
    if msg.headers().all(HeaderName::From).count() != 1 {
        return None;
    }
    let from = msg.from()?;
    let mut items = from.iter();
    let (Some(Address::Mailbox(mailbox)), None) = (items.next(), items.next()) else {
        return None;
    };
    let addr = mailbox.address()?.trim().to_lowercase();
    let plain = addr.matches('@').count() == 1
        && !addr.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\",;".contains(c));
    let name = mailbox.name().map(|n| n.to_string());
    plain.then_some((addr, name))
}

pub(crate) fn parse_body_bytes(
    bytes: &[u8],
) -> Result<(MessageRenderBody, bool, Vec<AttachmentPart>)> {
    use mail_parser::MessageParser;
    let parser = MessageParser::default();
    let msg = match parser.parse(bytes) {
        Some(m) => m,
        None => {
            let text = String::from_utf8_lossy(bytes).into_owned();
            return Ok((
                MessageRenderBody {
                    search_text: text,
                    is_signed: detect_pgp_signed(bytes),
                },
                false,
                Vec::new(),
            ));
        }
    };

    let search_text = msg
        .body_text(0)
        .map(|text| text.as_ref().to_owned())
        .unwrap_or_else(|| {
            msg.body_html(0)
                .map(|html| strip_tags(&html))
                .unwrap_or_default()
        });

    let attachments = extract_attachments(&msg);
    // for the lists' paperclip: not the pictures the text itself shows (a signature's logo), nor a signature
    let shown = shown_pictures(&msg);
    let has_attachments = attachments.iter().any(|a| {
        let content_type = a.content_type.to_ascii_lowercase();
        let signature = matches!(
            content_type.as_str(),
            "application/pgp-signature"
                | "application/pkcs7-signature"
                | "application/x-pkcs7-signature"
        );
        let picture = content_type.starts_with("image/")
            && a.content_id.as_ref().is_some_and(|id| shown.contains(id));
        !signature && !picture
    });

    Ok((
        MessageRenderBody {
            search_text,
            is_signed: detect_pgp_signed(bytes),
        },
        has_attachments,
        attachments,
    ))
}

/// The content ids the message's HTML shows (`cid:` addresses).
fn shown_pictures(msg: &mail_parser::Message<'_>) -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    for html in msg.html_bodies() {
        for (at, _) in html.match_indices("cid:") {
            let rest = &html[at + 4..];
            let end = rest
                .find(|c: char| matches!(c, '"' | '\'' | '>' | '<' | ')') || c.is_whitespace())
                .unwrap_or(rest.len());
            ids.insert(rest[..end].replace("%40", "@"));
        }
    }
    ids
}

fn extract_attachments(msg: &mail_parser::Message<'_>) -> Vec<AttachmentPart> {
    use std::collections::HashSet;

    let mut attachments = Vec::new();
    let mut used_filenames = HashSet::new();
    let mut next_fallback = 0;
    // `part_index` is the position among the root message's own parts (nested
    // messages' parts excluded), the numbering stored in `cached_attachments`
    // and read back by `email::attachments`.
    for (idx, part) in msg.root().parts().enumerate() {
        let is_attachment = part
            .content_disposition()
            .map_or(false, |cd| cd.ctype().to_ascii_lowercase() == "attachment");
        let has_filename = part.attachment_name().is_some();
        let content_type = part
            .content_type()
            .map(|ct| format!("{}/{}", ct.ctype(), ct.subtype().unwrap_or("octet-stream")))
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let is_calendar = is_calendar_content_type(&content_type);
        // Treat as inline image if: explicitly Content-Disposition: inline + image/*,
        // OR has a Content-ID + image/* (multipart/related parts built by lettre omit
        // Content-Disposition but still need to be findable by CID for proxy-image).
        let is_inline_image = part
            .content_type()
            .map_or(false, |ct| ct.ctype().starts_with("image/"))
            && (part
                .content_disposition()
                .map_or(false, |cd| cd.ctype().to_ascii_lowercase() == "inline")
                || part.content_id().is_some());

        if !is_attachment && !has_filename && !is_inline_image && !is_calendar {
            continue;
        }

        let filename = part.attachment_name().map(|s| s.to_owned()).or_else(|| {
            if is_calendar {
                return Some(unique_fallback_filename(
                    &mut used_filenames,
                    &mut next_fallback,
                    "noname",
                    "ics",
                ));
            }
            part.content_id().map(|cid| {
                let safe = cid
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .replace(['/', '\\', ':', ' '], "_");
                format!("{safe}.bin")
            })
        });

        if let Some(filename) = filename.as_deref() {
            used_filenames.insert(filename.to_owned());
        }

        let content_id = part
            .content_id()
            .map(|cid| cid.trim_start_matches('<').trim_end_matches('>').to_owned());

        let size = match part.kind() {
            mail_parser::PartKind::Binary | mail_parser::PartKind::InlineBinary => {
                part.decoded_len()
            }
            mail_parser::PartKind::Text | mail_parser::PartKind::Html => {
                part.text().map_or(0, |t| t.len())
            }
            _ => 0,
        } as i64;

        attachments.push(AttachmentPart {
            filename,
            content_type,
            content_id,
            size,
            part_index: idx,
        });
    }
    attachments
}

fn is_calendar_content_type(content_type: &str) -> bool {
    matches!(
        content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "text/calendar" | "application/ics" | "application/icalendar"
    )
}

/// `{stem}.{extension}`, or the first `{stem}-{n}.{extension}` not used yet. `next` is where the search
/// goes on (kept by the caller across a message's parts), so thousands of unnamed parts are not each
/// searched from 2 again.
fn unique_fallback_filename(
    used_filenames: &mut std::collections::HashSet<String>,
    next: &mut usize,
    stem: &str,
    extension: &str,
) -> String {
    if *next < 2 {
        *next = 2;
        let first = format!("{stem}.{extension}");
        if used_filenames.insert(first.clone()) {
            return first;
        }
    }
    loop {
        let candidate = format!("{stem}-{next}.{extension}");
        *next += 1;
        if used_filenames.insert(candidate.clone()) {
            return candidate;
        }
    }
}

fn strip_tags(html: &str) -> String {
    const BLOCK: &[&str] = &[
        "p",
        "div",
        "br",
        "li",
        "tr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "blockquote",
        "hr",
    ];

    let mut result = String::with_capacity(html.len());
    let mut tag_buf = String::new();
    let mut in_tag = false;

    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag_buf.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag_buf
                    .split_ascii_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('/')
                    .to_ascii_lowercase();
                if BLOCK.contains(&name.as_str()) {
                    result.push('\n');
                }
            }
            c if in_tag => tag_buf.push(c),
            c => result.push(c),
        }
    }

    // Collapse 3+ consecutive newlines to 2
    let mut collapsed = String::with_capacity(result.len());
    let mut newline_count = 0u8;
    for c in result.chars() {
        if c == '\n' {
            newline_count += 1;
            if newline_count <= 2 {
                collapsed.push('\n');
            }
        } else {
            newline_count = 0;
            collapsed.push(c);
        }
    }

    collapsed
        .trim()
        .to_owned()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
}

fn uids_to_set(uids: &[u32]) -> String {
    if uids.is_empty() {
        return String::new();
    }
    // Build compact RFC 3501 sequence set with ranges
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    let mut parts = Vec::new();
    let mut start = sorted[0];
    let mut end = sorted[0];
    for &uid in &sorted[1..] {
        if uid == end + 1 {
            end = uid;
        } else {
            if start == end {
                parts.push(start.to_string());
            } else {
                parts.push(format!("{start}:{end}"));
            }
            start = uid;
            end = uid;
        }
    }
    if start == end {
        parts.push(start.to_string());
    } else {
        parts.push(format!("{start}:{end}"));
    }
    parts.join(",")
}

/// Relay an already-built RFC 5322 message without reconstructing its MIME headers.
pub async fn send_raw_email(
    servers: &ServerPolicy,
    smtp_host: &str,
    smtp_port: u16,
    username: &str,
    password: &str,
    from: &str,
    recipients: &[String],
    raw_mime: &[u8],
) -> Result<()> {
    use lettre::{
        address::{Address, Envelope},
        transport::smtp::authentication::{Credentials, DEFAULT_MECHANISMS},
        transport::smtp::client::AsyncSmtpConnection,
        transport::smtp::extension::ClientId,
    };

    let sender: Address = from
        .parse()
        .map_err(|e| anyhow!("invalid from address: {e}"))?;
    let recipient_addresses = recipients
        .iter()
        .map(|recipient| {
            recipient
                .parse::<Address>()
                .map_err(|e| anyhow!("invalid recipient address: {e}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let envelope = Envelope::new(Some(sender), recipient_addresses)
        .map_err(|e| anyhow!("invalid SMTP envelope: {e}"))?;

    let creds = Credentials::new(username.to_owned(), password.to_owned());
    // Connected to an address `servers` allows, the one checked (lettre would resolve the name again): the
    // connection's server is that address, its TLS parameters the host name, which the certificate is verified
    // against.
    let addrs = servers.connect_addrs(smtp_host, smtp_port).await?;
    let tls = smtp_tls(smtp_host)?;
    let hello = ClientId::default();
    let connect = async |addr: std::net::SocketAddr| {
        let wrapped = (smtp_port == 465).then(|| tls.clone());
        let mut conn =
            AsyncSmtpConnection::connect_tokio1(addr, Some(CONNECT_TIMEOUT), &hello, wrapped, None)
                .await?;
        if smtp_port != 465 {
            conn.starttls(tls.clone(), &hello).await?;
        }
        Ok::<_, lettre::transport::smtp::Error>(conn)
    };
    // (lettre waits for a server's answers for ever: each step has its time here)
    let mut last = anyhow!("SMTP send failed: {smtp_host} has no address");
    for addr in addrs {
        // the next address when this one could not be talked to: nothing was sent
        let mut conn = match tokio::time::timeout(LOGIN_TIMEOUT, connect(addr)).await {
            Ok(Ok(conn)) => conn,
            Ok(Err(e)) => {
                last = anyhow::Error::new(e).context("SMTP send failed");
                continue;
            }
            Err(_) => {
                last = timed_out(format!(
                    "SMTP send failed: {smtp_host} does not answer on port {smtp_port}"
                ));
                continue;
            }
        };
        tokio::time::timeout(LOGIN_TIMEOUT, conn.auth(DEFAULT_MECHANISMS, &creds))
            .await
            .map_err(|_| timed_out(format!("SMTP sign-in at {smtp_host} timed out")))?
            .map_err(|e| anyhow::Error::new(e).context("SMTP send failed"))?;
        tokio::time::timeout(SMTP_SEND_TIMEOUT, conn.send(&envelope, raw_mime))
            .await
            .map_err(|_| {
                timed_out(format!(
                    "{smtp_host} did not say that it took the mail: it may have gone out"
                ))
            })?
            .map_err(|e| anyhow::Error::new(e).context("SMTP send failed"))?;
        // (sent: how the connection ends does not matter)
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.quit()).await;
        return Ok(());
    }
    Err(last)
}

fn smtp_tls(host: &str) -> Result<lettre::transport::smtp::client::TlsParameters> {
    use lettre::transport::smtp::client::TlsParameters;
    let tls = TlsParameters::builder(host.to_owned());
    #[cfg(test)]
    let tls = test_ca().into_iter().fold(tls, |tls, ca| {
        tls.add_root_certificate(
            lettre::transport::smtp::client::Certificate::from_der(ca.to_vec()).unwrap(),
        )
    });
    tls.build().map_err(|e| anyhow!("SMTP TLS error: {e}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A local TCP server counting the connections it takes (and closing them); its port.
    async fn listener() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = hits.clone();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((socket, _)) = l.accept().await {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                drop(socket);
            }
        });
        (port, hits)
    }

    /// IMAP and SMTP connect only to addresses the policy allows: a refused one (an address, or a name resolving to
    /// one) gets no connection, and the error says why.
    #[tokio::test]
    async fn imap_and_smtp_connect_only_where_allowed() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (port, hits) = listener().await;
        let count = || hits.load(std::sync::atomic::Ordering::SeqCst);
        let none = ServerPolicy::default();
        for host in ["127.0.0.1", "localhost"] {
            let e = connect(&none, host, port, "u", "p").await.err().unwrap();
            assert!(e.to_string().contains("ALLOW_PRIVATE_SERVERS"), "{e}");
            let e = send_raw_email(
                &none,
                host,
                port,
                "u",
                "p",
                "a@example.org",
                &["b@example.org".to_owned()],
                b"Subject: x\r\n\r\nx",
            )
            .await
            .unwrap_err();
            assert!(e.to_string().contains("ALLOW_PRIVATE_SERVERS"), "{e}");
        }
        assert_eq!(count(), 0);

        // allowed: connected (the test server closes at once, so the sign-in fails)
        let loopback = ServerPolicy::allowing_loopback();
        assert!(
            connect(&loopback, "127.0.0.1", port, "u", "p")
                .await
                .is_err()
        );
        assert_eq!(count(), 1);
    }

    /// A connection on which nothing arrives fails once the timeout ran out; one on which bytes keep arriving
    /// does not, however long it lasts in all.
    #[tokio::test]
    async fn a_silent_server_is_given_up_on() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (near, mut far) = tokio::io::duplex(64);
        let mut conn = Deadline::new(near, Duration::from_millis(400));
        let mut buf = [0u8; 8];
        let feed = tokio::spawn(async move {
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                far.write_all(b"x").await.unwrap();
            }
            far
        });
        for _ in 0..5 {
            assert_eq!(conn.read(&mut buf).await.unwrap(), 1);
        }
        let _far = feed.await.unwrap();
        let e = conn.read(&mut buf).await.unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    }

    /// Sources over the per-message limit are not kept; once a fetch holds its bytes, the rest wait for the next
    /// one, except the first, which is always kept.
    #[test]
    fn a_fetch_keeps_what_its_limits_allow() {
        let mut b = BodyBudget::new(100, 150);
        assert_eq!(b.take(101), Take::Oversized);
        assert_eq!(b.take(100), Take::Keep);
        assert_eq!(b.take(60), Take::Later);
        assert_eq!(b.take(50), Take::Keep);
        assert_eq!(b.take(1), Take::Later);
        let mut b = BodyBudget::new(100, 10);
        assert_eq!(b.take(90), Take::Keep, "the first always");
    }

    #[test]
    fn message_ids_match_exactly() {
        let h = b"Message-ID: <abc@example.org>\r\n\r\n";
        assert!(same_message_id(h, "abc@example.org"));
        assert!(!same_message_id(h, "bc@example.org"));
        assert!(!same_message_id(
            b"Message-ID: <xabc@example.org>\r\n\r\n",
            "abc@example.org"
        ));
    }

    #[test]
    fn a_drafts_bcc_and_references() {
        let f = draft_fields(
            b"Bcc: \"Doe, J\" <j@example.org>, k@example.org\r\nIn-Reply-To: <a@x>\r\n\
              References: <r@x>\r\n <a@x>\r\n\r\nbody",
        );
        assert_eq!(f.bcc, ["\"Doe, J\" <j@example.org>", "k@example.org"]);
        assert_eq!(f.in_reply_to.as_deref(), Some("<a@x>"));
        assert_eq!(f.references.as_deref(), Some("<r@x> <a@x>"));
        let none = draft_fields(b"Subject: x\r\n\r\n");
        assert!(none.bcc.is_empty() && none.in_reply_to.is_none() && none.references.is_none());
    }

    #[test]
    fn decodes_cp1252_alias_encoded_word_subject() {
        // Real-world senders commonly label windows-1252 as "Cp1252" (or
        // "cp1252") rather than the canonical "windows-1252" charset name.
        let raw = b"Subject: =?Cp1252?Q?Zahnarztpraxis_Dr._Julia_Pennig_Terminbest=E4tigung?=\r\n\r\nbody";
        let (_, _, _, _, _, _, subject, ..) = parse_header_bytes(raw);
        assert_eq!(
            subject.as_deref(),
            Some("Zahnarztpraxis Dr. Julia Pennig Terminbestätigung")
        );
    }

    #[test]
    fn parses_reply_to_addresses() {
        let raw = b"From: Sender <sender@example.test>\r\nReply-To: List <list@example.test>, other@example.test\r\n\r\nbody";
        let (_, _, _, _, _, reply_to, ..) = parse_header_bytes(raw);
        let expected = vec![
            "List <list@example.test>".to_owned(),
            "other@example.test".to_owned(),
        ];
        assert_eq!(reply_to, expected);
        assert_eq!(parse_reply_to(raw), expected);
        assert!(parse_reply_to(b"From: a@example.test\r\n\r\nbody").is_empty());
    }

    #[test]
    fn display_strings_lose_hidden_characters_but_from_is_kept_as_written() {
        let raw = "From: \"Pay\u{202e}laP\" <a@evil.example>\r\nTo: \"Bob\u{200b}\" <bob@example.com>\r\n\
                   Reply-To: \"R\u{2066}x\" <r@example.com>\r\nSubject: invoice\u{202e}fdp.exe\r\n\r\nbody";
        let (_, _, from, to, _, reply_to, subject, ..) = parse_header_bytes(raw.as_bytes());
        // the stored sender is one of the values that make rows one message: cleaned where it is sent
        assert_eq!(from.as_deref(), Some("Pay\u{202e}laP <a@evil.example>"));
        assert_eq!(to, Some(vec!["Bob <bob@example.com>".to_owned()]));
        assert_eq!(reply_to, vec!["Rx <r@example.com>".to_owned()]);
        assert_eq!(subject.as_deref(), Some("invoicefdp.exe"));
        assert_eq!(
            single_sender_mailbox(raw.as_bytes()),
            Some((
                "a@evil.example".to_owned(),
                Some("Pay\u{202e}laP".to_owned())
            ))
        );
    }

    fn from_of(raw: &[u8]) -> (Option<String>, Option<String>) {
        let (_, _, from, ..) = parse_header_bytes(raw);
        (from, single_sender(raw))
    }

    #[test]
    fn a_display_name_never_forges_the_senders_address() {
        let attacker = Some("attacker@evil.example".to_owned());
        // a quoted name that looks like an angle-address
        let (from, sender) =
            from_of(b"From: \"<ceo@bank.example>\" <attacker@evil.example>\r\n\r\nbody");
        assert_eq!(
            from.as_deref(),
            Some("\"ceo@bank.example\" <attacker@evil.example>")
        );
        assert_eq!(sender, attacker);
        // the same name as an RFC 2047 encoded word
        let (from, sender) = from_of(
            b"From: =?utf-8?Q?=3Cceo=40bank.example=3E?= <attacker@evil.example>\r\n\r\nbody",
        );
        assert_eq!(
            from.as_deref(),
            Some("\"ceo@bank.example\" <attacker@evil.example>")
        );
        assert_eq!(sender, attacker);
        // stray angle brackets in a name are dropped
        let (from, sender) = from_of(b"From: \"Ann > Bob <x\" <attacker@evil.example>\r\n\r\nbody");
        assert_eq!(from.as_deref(), Some("Ann  Bob x <attacker@evil.example>"));
        assert_eq!(sender, attacker);
        // two angle-addresses: mail-parser joins them into one malformed address, which is nobody's
        let (from, sender) =
            from_of(b"From: <ceo@bank.example> <attacker@evil.example>\r\n\r\nbody");
        assert_eq!(
            from.as_deref(),
            Some("ceo@bank.exampleattacker@evil.example")
        );
        assert_eq!(sender, None);
        // a name without an address
        let (from, sender) = from_of(b"From: \"<ceo@bank.example>\"\r\n\r\nbody");
        assert_eq!(from.as_deref(), Some("\"ceo@bank.example\""));
        assert_eq!(sender, None);
        // a name that would split an address list is quoted, its quotes escaped
        let (from, _) = from_of(b"From: \"Smith, \\\"Ann\\\"\" <ann@example.test>\r\n\r\nbody");
        assert_eq!(
            from.as_deref(),
            Some("\"Smith, \\\"Ann\\\"\" <ann@example.test>")
        );
    }

    #[test]
    fn the_sender_is_the_single_mailbox_of_one_from_field() {
        assert_eq!(
            single_sender(b"From: Ann <Ann@Example.TEST >\r\n\r\nbody").as_deref(),
            Some("ann@example.test")
        );
        assert_eq!(
            single_sender(b"From: ann@example.test\n\nbody").as_deref(),
            Some("ann@example.test")
        );
        // two mailboxes, a group, no address, no From, two From fields, no end of the header section
        for raw in [
            &b"From: ann@example.test, bob@example.test\r\n\r\nbody"[..],
            b"From: team: ann@example.test;\r\n\r\nbody",
            b"From: undisclosed-recipients:;\r\n\r\nbody",
            b"From: Ann\r\n\r\nbody",
            b"Subject: hi\r\n\r\nbody",
            b"From: ann@example.test\r\nFrom: bob@example.test\r\n\r\nbody",
            b"From: ann@example.test\r\n",
        ] {
            assert_eq!(single_sender(raw), None, "{}", String::from_utf8_lossy(raw));
        }
    }

    #[test]
    fn test_reply_parent_prefers_in_reply_to() {
        let raw = b"Message-ID: <child@example.test>\r\nIn-Reply-To: <parent@example.test>\r\nReferences: <root@example.test> <other@example.test>\r\n\r\nbody";
        let (_, parent, ..) = parse_header_bytes(raw);
        assert_eq!(parent.as_deref(), Some("parent@example.test"));
    }

    #[test]
    fn test_reply_parent_uses_nearest_reference() {
        let raw = b"Message-ID: <child@example.test>\r\nReferences: <root@example.test> <parent@example.test>\r\n\r\nbody";
        let (_, parent, ..) = parse_header_bytes(raw);
        assert_eq!(parent.as_deref(), Some("parent@example.test"));
    }

    #[test]
    fn extracts_unnamed_calendar_part_as_ics_attachment() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n--b\r\nContent-Type: text/calendar; method=REQUEST; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\nBEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n--b--\r\n";

        let (_, has_attachments, attachments) = parse_body_bytes(raw).unwrap();

        assert!(has_attachments);
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].filename.as_deref(), Some("noname.ics"));
        assert_eq!(attachments[0].content_type, "text/calendar");
    }

    #[test]
    fn keeps_named_calendar_attachment_filename() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n--b\r\nContent-Type: text/calendar; name=\"invite.ics\"\r\nContent-Disposition: attachment; filename=\"invite.ics\"\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b--\r\n";

        let (_, has_attachments, attachments) = parse_body_bytes(raw).unwrap();

        assert!(has_attachments);
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].filename.as_deref(), Some("invite.ics"));
    }

    /// The lists' paperclip is for files, not for a signature's logo or an OpenPGP signature.
    #[test]
    fn a_picture_the_text_shows_is_no_attachment_to_speak_of() {
        let mail = |html: &str, more: &str| {
            format!(
                "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n{html}\r\n--b\r\nContent-Type: image/png; name=logo.png\r\nContent-Disposition: inline\r\nContent-ID: <logo@x>\r\n\r\nPNG\r\n{more}--b--\r\n"
            )
        };
        let clip = |raw: String| parse_body_bytes(raw.as_bytes()).unwrap().1;
        assert!(!clip(mail("<img src=\"cid:logo@x\">", "")));
        assert!(!clip(mail("<img src='cid:logo%40x'>", "")));
        assert!(clip(mail("<p>see the picture</p>", "")));
        let part = |t: &str| format!("--b\r\nContent-Type: {t}; name=a\r\n\r\nx\r\n");
        let shown = "<img src=cid:logo@x>";
        assert!(!clip(mail(shown, &part("application/pgp-signature"))));
        assert!(clip(mail(shown, &part("application/pdf"))));
    }

    #[test]
    fn a_date_that_cannot_be_is_when_it_came() {
        const DAY: i64 = 86_400;
        assert_eq!(believable_date(Some(100), Some(200)), Some(100));
        assert_eq!(believable_date(Some(200 + DAY), Some(200)), Some(200 + DAY));
        assert_eq!(believable_date(Some(201 + DAY), Some(200)), Some(200));
        assert_eq!(believable_date(None, Some(200)), Some(200));
        assert_eq!(believable_date(Some(0), Some(200)), Some(200));
        assert_eq!(believable_date(Some(100), None), Some(100));
    }

    #[test]
    fn gives_multiple_unnamed_calendar_parts_unique_filenames() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n--b\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b\r\nContent-Type: application/ics\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b--\r\n";

        let (_, has_attachments, attachments) = parse_body_bytes(raw).unwrap();

        assert!(has_attachments);
        let filenames: Vec<_> = attachments
            .iter()
            .filter_map(|att| att.filename.as_deref())
            .collect();
        assert_eq!(filenames, vec!["noname.ics", "noname-2.ics"]);
    }

    /// Thousands of unnamed calendar parts (a small mail from anyone) each get the next free name: the
    /// search goes on where the last one ended, and skips names the mail uses itself.
    #[test]
    fn names_thousands_of_unnamed_calendar_parts_in_one_pass() {
        let mut used = std::collections::HashSet::from(["noname-3.ics".to_owned()]);
        let mut next = 0;
        let names: Vec<String> = (0..4)
            .map(|_| unique_fallback_filename(&mut used, &mut next, "noname", "ics"))
            .collect();
        assert_eq!(
            names,
            ["noname.ics", "noname-2.ics", "noname-4.ics", "noname-5.ics"]
        );
        assert_eq!(next, 6); // one step per name, not a search from 2 each time

        let mut raw = String::from("Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n");
        for _ in 0..5000 {
            raw.push_str(
                "--b\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
            );
        }
        raw.push_str("--b--\r\n");
        let (_, _, attachments) = parse_body_bytes(raw.as_bytes()).unwrap();
        assert_eq!(attachments.len(), 5000);
        assert_eq!(
            attachments[4999].filename.as_deref(),
            Some("noname-5000.ics")
        );
        let unique: std::collections::HashSet<_> =
            attachments.iter().map(|a| &a.filename).collect();
        assert_eq!(unique.len(), 5000);
    }

    /// Message with a forwarded message before an attachment: the parts of the
    /// forwarded message are not counted, as with mail-parser 0.11, so the
    /// `part_index` values already stored stay valid.
    pub(crate) const FORWARDED_THEN_ATTACHMENT: &[u8] = b"Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nSee below\r\n--b\r\nContent-Type: message/rfc822\r\n\r\nSubject: Forwarded\r\nContent-Type: multipart/mixed; boundary=\"n\"\r\n\r\n--n\r\nContent-Type: text/plain\r\n\r\nInner\r\n--n\r\nContent-Type: application/pdf; name=\"inner.pdf\"\r\n\r\nINNER\r\n--n--\r\n--b\r\nContent-Type: application/octet-stream; name=\"outer.bin\"\r\nContent-Disposition: attachment; filename=\"outer.bin\"\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--b--\r\n";

    #[test]
    fn numbers_attachments_among_the_root_message_parts() {
        let (_, _, attachments) = parse_body_bytes(FORWARDED_THEN_ATTACHMENT).unwrap();

        let outer: Vec<_> = attachments
            .iter()
            .map(|att| (att.filename.as_deref(), att.part_index, att.size))
            .collect();
        assert_eq!(outer, vec![(Some("outer.bin"), 3, 5)]);
    }

    #[test]
    fn does_not_expose_plain_text_body_as_attachment() {
        let raw = b"Content-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n";

        let (_, has_attachments, attachments) = parse_body_bytes(raw).unwrap();

        assert!(!has_attachments);
        assert!(attachments.is_empty());
    }

    #[test]
    fn extracts_the_search_text_of_an_alternative() {
        let raw = b"From: Alice <alice@example.test>\r\nAutocrypt: addr=alice@example.test;\r\n keydata=YWJj\r\nContent-Type: multipart/alternative; boundary=alt\r\n\r\n--alt\r\nContent-Type: text/plain\r\n\r\nHello\r\n--alt\r\nContent-Type: text/html\r\n\r\n<p>Hello</p>\r\n--alt--\r\n";

        let (body, _, _) = parse_body_bytes(raw).unwrap();

        assert_eq!(body.search_text, "Hello");
        assert!(!body.is_signed);
    }

    #[test]
    fn detects_pgp_mime_encrypted_mail() {
        let raw = b"Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--e--\r\n";

        assert!(detect_pgp_encrypted(raw));
    }

    #[test]
    fn detects_inline_pgp_encrypted_mail() {
        let raw = b"Content-Type: text/plain\r\n\r\n-----BEGIN PGP MESSAGE-----\r\nx\r\n-----END PGP MESSAGE-----";

        assert!(detect_pgp_encrypted(raw));
    }

    #[test]
    fn does_not_treat_signed_mail_as_encrypted() {
        let raw = b"Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"s\"\r\n\r\n--s\r\nContent-Type: text/plain\r\n\r\nHello\r\n--s\r\nContent-Type: application/pgp-signature\r\n\r\n-----BEGIN PGP SIGNATURE-----\r\nx\r\n-----END PGP SIGNATURE-----\r\n--s--\r\n";

        assert!(!detect_pgp_encrypted(raw));
        assert!(detect_pgp_signed(raw));
    }

    #[test]
    fn does_not_treat_ordinary_mail_as_encrypted() {
        let raw = b"Content-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n";

        assert!(!detect_pgp_encrypted(raw));
    }
}
