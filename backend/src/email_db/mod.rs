use anyhow::Result;
use sqlx::{Row, SqlitePool};

use crate::crypto;

mod conversations;
pub(crate) mod folders_db;
pub(crate) mod jmap_db;
pub(crate) mod messages_db;
mod readable;

pub use conversations::{Folder, list_conversations};
pub use folders_db::{
    add_image_blacklist, add_image_origin, create_virtual_folder, delete_virtual_folder,
    get_image_blacklist, get_image_whitelist, is_origin_whitelisted, list_virtual_folders,
    remove_image_blacklist, remove_image_origin, update_virtual_folder,
};
pub use messages_db::{
    AttachmentRow, MessageBodyRow, MessageHeader, MessageRow, PageCursor, PageDirection,
    SearchFilters, SearchScope, accounts_with_draft, copies_of, delete_attachments_by_uids,
    delete_attachments_for_mailbox, delete_attachments_for_message, delete_message,
    delete_messages_by_uids, find_archive_mailbox, find_by_message_id, find_mailbox_of_kind,
    find_trash_mailbox, get_attachment_by_cid, get_attachment_by_filename,
    get_cached_message_flags, get_cached_uids, get_cached_uids_missing_body,
    get_cached_uids_sent_before, get_message, get_message_render_body, insert_attachment,
    last_mail_with, list_attachments, list_messages, list_messages_virtual, list_thread_messages,
    recent_uids, replace_message_addresses, search_messages, set_message_reply_to,
    set_message_size, still_missing_body, suggest_addrs, uids_with_message_id, update_message_body,
    update_message_flags, upsert_message_header, upsert_message_render_body,
};

pub use readable::{
    Readable, Wanted, contact_addresses, mailbox_title, readable_mailboxes, readable_messages,
    set_mailbox_special,
};

// ── Account ──────────────────────────────────────────────────────────────────

pub struct ImapAccountRow {
    pub account_id: String,
    pub display_name: String,
    pub host: String,
    pub port: i64,
    pub username: String,
    pub password: String,
    pub use_tls: bool,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<i64>,
    pub sort_order: i64,
    /// `imap` or `jmap`
    pub protocol: String,
    /// a JMAP account's session URL
    pub jmap_url: Option<String>,
    /// how a JMAP account signs in: `password` (Basic), `bearer` (the password is an API token), `oidc` (the
    /// user's OIDC access token), `oauth` (the server's own sign-in, `jmap_oauth_tokens`)
    pub auth: String,
    /// `oauth`: the OAuth client the server has for Caley
    pub oauth_client_id: Option<String>,
    /// its secret; `None` for a public client
    pub oauth_client_secret: Option<String>,
    /// the authserv-ids of the account's own mail server, space-separated: only its `Authentication-Results`
    /// fields are read (email/sender.rs); `None`: none are
    pub authserv_id: Option<String>,
    /// private: a row is only made here, from a query for its user, so holding one proves the user owns it
    sealed: (),
}

impl ImapAccountRow {
    pub fn is_jmap(&self) -> bool {
        self.protocol == "jmap"
    }

    /// The account's id as proof of ownership, for the functions that read or change the account's data.
    pub fn id(&self) -> MailAccountId<'_> {
        let () = self.sealed;
        MailAccountId(&self.account_id)
    }
}

/// The id of a mail account checked to be its user's. A handler gets one only from an [`ImapAccountRow`]
/// (`get_account` / `list_accounts`, both filtered by the user), so the functions that read or change an account's
/// cached mail take this instead of a `&str`, and an id from a request cannot reach them unchecked. Background tasks
/// that work on the accounts the database lists (not on ids from a request) use [`MailAccountId::internal`]; handler
/// modules must not (`cross_user_tests` checks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailAccountId<'a>(&'a str);

impl<'a> MailAccountId<'a> {
    pub fn as_str(self) -> &'a str {
        self.0
    }

    /// An id not checked against a user: only for background tasks (sync) and tests.
    pub(crate) fn internal(account_id: &'a str) -> Self {
        MailAccountId(account_id)
    }
}

/// An upsert of a row with a client-named id found the id taken by another user and changed nothing.
#[derive(Debug)]
pub struct NotOwned;

impl std::fmt::Display for NotOwned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the id belongs to another user")
    }
}

impl std::error::Error for NotOwned {}

const ACCOUNT_COLUMNS: &str = "account_id, display_name, host, port, username, password, use_tls, smtp_host, \
    smtp_port, sort_order, protocol, jmap_url, auth, oauth_client_id, oauth_client_secret, authserv_id";

fn account_row(r: &sqlx::sqlite::SqliteRow, key: &[u8; 32]) -> Result<ImapAccountRow> {
    Ok(ImapAccountRow {
        account_id: r.get(0),
        display_name: r.get(1),
        host: crypto::decrypt(r.get::<String, _>(2).as_str(), key)?,
        port: r.get(3),
        username: crypto::decrypt(r.get::<String, _>(4).as_str(), key)?,
        password: crypto::decrypt(r.get::<String, _>(5).as_str(), key)?,
        use_tls: r.get::<i64, _>(6) != 0,
        smtp_host: r
            .get::<Option<String>, _>(7)
            .map(|s| crypto::decrypt(&s, key))
            .transpose()?,
        smtp_port: r.get(8),
        sort_order: r.get(9),
        protocol: r.get(10),
        jmap_url: r
            .get::<Option<String>, _>(11)
            .map(|s| crypto::decrypt(&s, key))
            .transpose()?,
        auth: r.get(12),
        oauth_client_id: r.get(13),
        oauth_client_secret: r
            .get::<Option<String>, _>(14)
            .map(|s| crypto::decrypt(&s, key))
            .transpose()?,
        authserv_id: r.get(15),
        sealed: (),
    })
}

/// The protocol-specific part of an account to save.
pub struct AccountProtocol<'a> {
    pub protocol: &'a str,
    pub jmap_url: Option<&'a str>,
    pub auth: &'a str,
    pub oauth_client_id: Option<&'a str>,
    pub oauth_client_secret: Option<&'a str>,
}

pub async fn list_accounts(
    pool: &SqlitePool,
    user_id: &str,
    key: &[u8; 32],
) -> Result<Vec<ImapAccountRow>> {
    let sql = format!(
        "SELECT {ACCOUNT_COLUMNS} FROM imap_accounts WHERE user_id = ? ORDER BY sort_order, display_name"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    rows.iter().map(|r| account_row(r, key)).collect()
}

pub async fn get_account(
    pool: &SqlitePool,
    account_id: &str,
    user_id: &str,
    key: &[u8; 32],
) -> Result<Option<ImapAccountRow>> {
    let sql =
        format!("SELECT {ACCOUNT_COLUMNS} FROM imap_accounts WHERE account_id = ? AND user_id = ?");
    let r = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    r.map(|r| account_row(&r, key)).transpose()
}

pub async fn upsert_account(
    pool: &SqlitePool,
    user_id: &str,
    account_id: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    use_tls: bool,
    smtp_host: Option<&str>,
    smtp_port: Option<u16>,
    kind: &AccountProtocol<'_>,
    key: &[u8; 32],
) -> Result<()> {
    let enc_host = crypto::encrypt(host, key)?;
    let enc_user = crypto::encrypt(username, key)?;
    let enc_pass = crypto::encrypt(password, key)?;
    let enc_smtp = smtp_host.map(|h| crypto::encrypt(h, key)).transpose()?;
    let enc_jmap = kind.jmap_url.map(|u| crypto::encrypt(u, key)).transpose()?;
    let enc_client_secret = kind
        .oauth_client_secret
        .filter(|s| !s.is_empty())
        .map(|s| crypto::encrypt(s, key))
        .transpose()?;

    // Another user's account_id changes nothing (the WHERE of the update): never a takeover.
    let result = sqlx::query(
        "INSERT INTO imap_accounts
            (account_id, user_id, display_name, host, port, username, password, use_tls, smtp_host, smtp_port,
             protocol, jmap_url, auth, oauth_client_id, oauth_client_secret, sort_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                 (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM imap_accounts WHERE user_id = ?2))
         ON CONFLICT(account_id) DO UPDATE SET
            display_name = excluded.display_name,
            host         = excluded.host,
            port         = excluded.port,
            username     = excluded.username,
            password     = excluded.password,
            use_tls      = excluded.use_tls,
            smtp_host    = excluded.smtp_host,
            smtp_port    = excluded.smtp_port,
            protocol     = excluded.protocol,
            jmap_url     = excluded.jmap_url,
            auth         = excluded.auth,
            oauth_client_id     = excluded.oauth_client_id,
            oauth_client_secret = excluded.oauth_client_secret
         WHERE imap_accounts.user_id = excluded.user_id",
    )
    .bind(account_id)
    .bind(user_id)
    .bind(display_name)
    .bind(enc_host)
    .bind(port as i64)
    .bind(enc_user)
    .bind(enc_pass)
    .bind(use_tls as i64)
    .bind(enc_smtp)
    .bind(smtp_port.map(|p| p as i64))
    .bind(kind.protocol)
    .bind(enc_jmap)
    .bind(kind.auth)
    .bind(kind.oauth_client_id)
    .bind(enc_client_secret)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(NotOwned.into());
    }
    Ok(())
}

/// Sets the authserv-ids of the user's account `account_id` (`None`: no authentication checks); nothing for an
/// account that is not the user's.
pub async fn set_account_authserv_id(
    pool: &SqlitePool,
    user_id: &str,
    account_id: &str,
    authserv_id: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE imap_accounts SET authserv_id = ? WHERE account_id = ? AND user_id = ?")
        .bind(authserv_id)
        .bind(account_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_account(pool: &SqlitePool, account: MailAccountId<'_>) -> Result<()> {
    let account_id = account.as_str();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM cached_messages WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM cached_mailboxes WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM cached_attachments WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM virtual_folder_rules WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    // no foreign key to cascade through (as in `db::delete_user`)
    sqlx::query("DELETE FROM email_imported_events WHERE email_account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM imap_accounts WHERE account_id = ?")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Drops an account's cached mail (not its files: the caller removes them), for an account now on another server.
pub async fn reset_account_cache(pool: &SqlitePool, account: MailAccountId<'_>) -> Result<()> {
    let account_id = account.as_str();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for sql in [
        "DELETE FROM cached_attachments WHERE account_id = ?",
        "DELETE FROM cached_messages WHERE account_id = ?",
        "DELETE FROM cached_mailboxes WHERE account_id = ?",
        "DELETE FROM jmap_mailboxes WHERE account_id = ?",
        "DELETE FROM jmap_states WHERE account_id = ?",
    ] {
        sqlx::query(sql).bind(account_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn get_all_account_ids(pool: &SqlitePool, user_id: &str) -> Result<Vec<String>> {
    let rows = sqlx::query("SELECT account_id FROM imap_accounts WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

// ── Identities ───────────────────────────────────────────────────────────────

pub struct EmailIdentityRow {
    pub identity_id: String,
    pub account_id: String,
    pub name: String,
    pub email: String,
    pub is_default: bool,
    pub sort_order: i64,
    pub signature: String,
}

pub async fn list_identities(pool: &SqlitePool, user_id: &str) -> Result<Vec<EmailIdentityRow>> {
    let rows = sqlx::query(
        "SELECT identity_id, account_id, name, email, is_default, sort_order, signature
         FROM email_identities WHERE user_id = ? ORDER BY sort_order, name",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .iter()
        .map(|r| EmailIdentityRow {
            identity_id: r.get(0),
            account_id: r.get(1),
            name: r.get(2),
            email: r.get(3),
            is_default: r.get::<i64, _>(4) != 0,
            sort_order: r.get(5),
            signature: r.get(6),
        })
        .collect())
}

pub async fn get_identity(
    pool: &SqlitePool,
    identity_id: &str,
    user_id: &str,
) -> Result<Option<EmailIdentityRow>> {
    let r = sqlx::query(
        "SELECT identity_id, account_id, name, email, is_default, sort_order, signature
         FROM email_identities WHERE identity_id = ? AND user_id = ?",
    )
    .bind(identity_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;

    Ok(r.map(|r| EmailIdentityRow {
        identity_id: r.get(0),
        account_id: r.get(1),
        name: r.get(2),
        email: r.get(3),
        is_default: r.get::<i64, _>(4) != 0,
        sort_order: r.get(5),
        signature: r.get(6),
    }))
}

/// Without a `signature` a new identity has none, and one that exists keeps its own.
#[allow(clippy::too_many_arguments)]
pub async fn upsert_identity(
    pool: &SqlitePool,
    identity_id: &str,
    account: MailAccountId<'_>,
    user_id: &str,
    name: &str,
    email: &str,
    is_default: bool,
    signature: Option<&str>,
) -> Result<()> {
    let account_id = account.as_str();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if is_default {
        sqlx::query(
            "UPDATE email_identities SET is_default = 0 WHERE user_id = ? AND identity_id != ?",
        )
        .bind(user_id)
        .bind(identity_id)
        .execute(&mut *tx)
        .await?;
    }
    let result = sqlx::query(
        "INSERT INTO email_identities (identity_id, account_id, user_id, name, email, is_default, sort_order, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                 (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM email_identities WHERE user_id = ?3),
                 COALESCE(?7, ''))
         ON CONFLICT(identity_id) DO UPDATE SET
            name       = excluded.name,
            email      = excluded.email,
            is_default = excluded.is_default,
            signature  = COALESCE(?7, email_identities.signature)
         WHERE email_identities.user_id = excluded.user_id",
    )
    .bind(identity_id)
    .bind(account_id)
    .bind(user_id)
    .bind(name)
    .bind(email)
    .bind(is_default as i64)
    .bind(signature)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        // another user's identity_id: the transaction (the defaults cleared) is dropped
        return Err(NotOwned.into());
    }
    tx.commit().await?;
    Ok(())
}

pub async fn delete_identity(pool: &SqlitePool, identity_id: &str, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM email_identities WHERE identity_id = ? AND user_id = ?")
        .bind(identity_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

// ── Mailboxes ─────────────────────────────────────────────────────────────────

pub struct MailboxRow {
    pub account_id: String,
    pub name: String,
    pub delimiter: Option<String>,
    #[allow(dead_code)]
    pub uidvalidity: Option<i64>,
    pub subscribed: bool,
    /// whether its unread messages are counted: the user's choice, else `shows_unread_by_default`
    pub show_unread: bool,
}

/// Whether a mailbox's unread messages are counted when the user has not chosen: not in Junk and Trash, by the
/// mailbox's name (`mailbox_kind`).
pub fn shows_unread_by_default(name: &str) -> bool {
    !matches!(mailbox_kind(name), "trash" | "junk")
}

/// The words a mailbox's name may have for each kind: at least one of the first list, the others only from both
/// lists ("Junk E-mail", "Deleted Items"), so a folder whose name merely contains one ("Cabinet", "Spam Rules",
/// "Consent") is a folder.
const KIND_WORDS: [(&str, &[&str], &[&str]); 4] = [
    (
        "sent",
        &["sent", "gesendet", "gesendete"],
        &[
            "items",
            "mail",
            "messages",
            "elemente",
            "objekte",
            "nachrichten",
        ],
    ),
    ("drafts", &["draft", "drafts", "entwürfe", "entwurf"], &[]),
    (
        "trash",
        &[
            "trash",
            "deleted",
            "bin",
            "papierkorb",
            "gelöscht",
            "gelöschte",
        ],
        &[
            "items",
            "messages",
            "recycle",
            "elemente",
            "objekte",
            "nachrichten",
        ],
    ),
    ("junk", &["junk", "spam", "bulk"], &["e", "mail", "email"]),
];

/// What a mailbox is by its name, as the frontend's `folderKind` (lib/mailUtils.ts) reads it (its last part,
/// in words: `KIND_WORDS`): `inbox`, `sent`, `drafts`, `trash`, `junk`, `archive` or `folder`. For IMAP accounts,
/// whose cache keeps no special-use attributes; a JMAP account's mailboxes have roles
/// (`jmap_db::jmap_mailbox_by_role`).
pub fn mailbox_kind(name: &str) -> &'static str {
    let leaf = name.rsplit(['/', '.']).next().unwrap_or(name);
    let leaf = if leaf.is_empty() { name } else { leaf };
    let leaf = mailbox_title(leaf.trim()).to_lowercase();
    if leaf == "inbox" {
        return "inbox";
    }
    let words: Vec<&str> = leaf
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for (kind, core, extra) in KIND_WORDS {
        if words.iter().any(|w| core.contains(w))
            && words.iter().all(|w| core.contains(w) || extra.contains(w))
        {
            return kind;
        }
    }
    if words
        .iter()
        .any(|w| matches!(*w, "archive" | "archives" | "archiv"))
    {
        "archive"
    } else {
        "folder"
    }
}

/// The stored choice (`cached_mailboxes.show_unread`), else the default.
fn shows_unread(name: &str, stored: Option<i64>) -> bool {
    stored.map_or_else(|| shows_unread_by_default(name), |v| v != 0)
}

/// Sets whether a mailbox's unread messages are counted. `false` when the account has no such mailbox.
pub async fn set_mailbox_show_unread(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    name: &str,
    show: bool,
) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE cached_mailboxes SET show_unread = ? WHERE account_id = ? AND name = ?",
    )
    .bind(show as i64)
    .bind(account.as_str())
    .bind(name)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn list_mailboxes(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
) -> Result<Vec<MailboxRow>> {
    let account_id = account.as_str();
    let rows = sqlx::query(
        "SELECT account_id, name, delimiter, uidvalidity, subscribed, show_unread
         FROM cached_mailboxes WHERE account_id = ? ORDER BY name",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .iter()
        .map(|r| {
            let name: String = r.get(1);
            let show_unread = shows_unread(&name, r.get(5));
            MailboxRow {
                account_id: r.get(0),
                name,
                delimiter: r.get(2),
                uidvalidity: r.get(3),
                subscribed: r.get::<i64, _>(4) != 0,
                show_unread,
            }
        })
        .collect())
}

pub async fn upsert_mailbox(
    pool: &SqlitePool,
    account_id: &str,
    name: &str,
    delimiter: Option<&str>,
    uidvalidity: Option<u32>,
    subscribed: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO cached_mailboxes (account_id, name, delimiter, uidvalidity, subscribed)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(account_id, name) DO UPDATE SET
            delimiter   = COALESCE(excluded.delimiter, cached_mailboxes.delimiter),
            uidvalidity = COALESCE(excluded.uidvalidity, cached_mailboxes.uidvalidity),
            subscribed  = excluded.subscribed,
            last_synced = strftime('%s','now')",
    )
    .bind(account_id)
    .bind(name)
    .bind(delimiter)
    .bind(uidvalidity.map(|v| v as i64))
    .bind(subscribed as i64)
    .execute(pool)
    .await?;
    Ok(())
}

/// A message's recipients as the search index has them (`to_idx`), from its To and Cc as they are cached (JSON arrays).
pub fn recipients_text(to: Option<&str>, cc: Option<&str>) -> String {
    let all = [to, cc].into_iter().flatten();
    let all = all.filter_map(|json| serde_json::from_str::<Vec<String>>(json).ok());
    all.flatten().collect::<Vec<_>>().join(" ")
}

/// The names of an account's cached mailboxes.
pub async fn mailbox_names(pool: &SqlitePool, account_id: &str) -> Result<Vec<String>> {
    let names = sqlx::query_scalar("SELECT name FROM cached_mailboxes WHERE account_id = ?")
        .bind(account_id)
        .fetch_all(pool)
        .await?;
    Ok(names)
}

/// Keeps a mailbox just made on the server, until the sync lists it.
pub async fn note_mailbox(pool: &SqlitePool, account: MailAccountId<'_>, name: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO cached_mailboxes (account_id, name, subscribed) VALUES (?, ?, 1) ON CONFLICT DO NOTHING",
    )
    .bind(account.as_str())
    .bind(name)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_mailbox_uidvalidity(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<Option<u32>> {
    let row =
        sqlx::query("SELECT uidvalidity FROM cached_mailboxes WHERE account_id = ? AND name = ?")
            .bind(account_id)
            .bind(mailbox)
            .fetch_optional(pool)
            .await?;
    Ok(row
        .and_then(|r| r.get::<Option<i64>, _>(0))
        .map(|v| v as u32))
}

pub async fn delete_messages_for_mailbox(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM cached_messages WHERE account_id = ? AND mailbox = ?")
        .bind(account_id)
        .bind(mailbox)
        .execute(pool)
        .await?;
    Ok(())
}

// ── Unread counts ─────────────────────────────────────────────────────────────

/// Returns (account_id, mailbox, unread_count) for the mailboxes with at least one unread message whose unread
/// messages are counted (`show_unread`).
pub async fn get_unread_counts(
    pool: &SqlitePool,
    user_id: &str,
) -> Result<Vec<(String, String, i64)>> {
    let rows = sqlx::query(
        "SELECT m.account_id, m.mailbox, COUNT(*) as cnt,
                (SELECT cm.show_unread FROM cached_mailboxes cm
                  WHERE cm.account_id = m.account_id AND cm.name = m.mailbox)
         FROM cached_messages m
         JOIN imap_accounts a ON a.account_id = m.account_id
         WHERE a.user_id = ?
           AND m.is_unread = 1
         GROUP BY m.account_id, m.mailbox",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .filter(|r| shows_unread(&r.get::<String, _>(1), r.get(3)))
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect())
}

/// Returns (folder_id, unread_count) for all virtual folders with at least one unread message, counting only the
/// mailboxes whose unread messages are counted (`show_unread`).
pub async fn get_unread_counts_virtual(
    pool: &SqlitePool,
    user_id: &str,
) -> Result<Vec<(String, i64)>> {
    let rows = sqlx::query(
        "SELECT sub.folder_id, sub.mailbox, COUNT(*),
                (SELECT cm.show_unread FROM cached_mailboxes cm
                  WHERE cm.account_id = sub.account_id AND cm.name = sub.mailbox)
         FROM (
             SELECT DISTINCT r.folder_id, m.account_id, m.mailbox, m.uid
             FROM cached_messages m
             JOIN imap_accounts a ON a.account_id = m.account_id
             JOIN virtual_folder_rules r
                 ON (r.account_id = '' OR r.account_id = m.account_id)
                 AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
             JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id
             WHERE a.user_id = ?
               AND m.is_unread = 1
               AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
               AND (vf.only_attachments = 0 OR m.has_attachments = 1)
         ) sub GROUP BY sub.folder_id, sub.account_id, sub.mailbox",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut counts: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for r in &rows {
        if shows_unread(&r.get::<String, _>(1), r.get(3)) {
            *counts.entry(r.get(0)).or_default() += r.get::<i64, _>(2);
        }
    }
    Ok(counts.into_iter().collect())
}

#[cfg(test)]
mod conversations_tests;
#[cfg(test)]
mod unread_tests;

#[cfg(test)]
#[test]
fn mailbox_kinds_as_the_frontend_reads_them() {
    assert_eq!(mailbox_kind("INBOX"), "inbox");
    assert_eq!(mailbox_kind("INBOX.Junk"), "junk");
    assert_eq!(mailbox_kind("[Gmail]/Spam"), "junk");
    assert_eq!(mailbox_kind("Drafts"), "drafts");
    assert_eq!(mailbox_kind("Sent Items"), "sent");
    for (name, kind) in [
        ("Gesendete Objekte", "sent"),
        ("Entw&APw-rfe", "drafts"),
        ("INBOX.Papierkorb", "trash"),
        ("Gel&APY-schte Elemente", "trash"),
        ("Archiv", "archive"),
    ] {
        assert_eq!(mailbox_kind(name), kind, "{name}");
    }
    assert_eq!(mailbox_kind("Projects"), "folder");
    assert_eq!(mailbox_kind("Junk E-mail"), "junk");
    assert_eq!(mailbox_kind("INBOX.Deleted Items"), "trash");
    assert_eq!(mailbox_kind("[Gmail]/Sent Mail"), "sent");
    // a word inside another, or among other words, is a folder
    for name in [
        "Projects/Cabinet",
        "Robin",
        "Combined",
        "Spam Rules",
        "Spam reports",
        "Consent",
        "Sent (deleted)",
    ] {
        assert_eq!(mailbox_kind(name), "folder", "{name}");
    }
}
