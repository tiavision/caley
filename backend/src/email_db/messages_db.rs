use anyhow::Result;

use super::MailAccountId;
use std::collections::HashMap;

use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

// ── Message types ─────────────────────────────────────────────────────────────

pub struct MessageHeader {
    pub uid: i64,
    pub message_id: Option<String>,
    pub thread_id: Option<String>,
    pub from_addr: Option<String>,
    pub to_addrs: Option<String>,
    pub cc_addrs: Option<String>,
    /// JSON array of Reply-To addresses; `[]` when the header is absent.
    pub reply_to_addrs: Option<String>,
    pub subject: Option<String>,
    pub sent_at: Option<i64>,
    pub flags: Option<String>,
    pub has_attachments: bool,
    pub size: Option<i64>,
    /// Lowercased, display-name-stripped email addresses, by header field.
    pub from_emails: Vec<String>,
    pub to_emails: Vec<String>,
    pub cc_emails: Vec<String>,
}

pub struct MessageRow {
    pub uid: i64,
    pub account_id: String,
    pub mailbox: String,
    pub message_id: Option<String>,
    pub thread_id: Option<String>,
    pub from_addr: Option<String>,
    pub to_addrs: Option<String>,
    pub cc_addrs: Option<String>,
    pub subject: Option<String>,
    pub sent_at: Option<i64>,
    pub flags: Option<String>,
    pub has_attachments: bool,
    pub rowid: i64,
    #[allow(dead_code)]
    pub size: Option<i64>,
    pub is_encrypted: bool,
    /// JSON array of Reply-To addresses; NULL for rows cached before it was tracked.
    pub reply_to_addrs: Option<String>,
}

pub struct PageCursor {
    pub sent_at: Option<i64>,
    pub rowid: i64,
}

pub enum PageDirection {
    Forward,
    Backward,
    Last,
}

pub struct AttachmentRow {
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub size: Option<i64>,
    pub part_index: i64,
    pub content_id: Option<String>,
}

/// What `/email/message` says of a cached body (the reader reads the body itself from the message's source).
pub struct MessageBodyRow {
    pub is_signed: bool,
}

pub struct SearchFilters {
    pub addrs: Vec<String>,
    pub date_from: Option<i64>,
    pub date_to: Option<i64>,
    pub unread_only: bool,
}

impl SearchFilters {
    pub fn is_empty(&self) -> bool {
        self.addrs.is_empty()
            && self.date_from.is_none()
            && self.date_to.is_none()
            && !self.unread_only
    }
}

// ── Message operations ────────────────────────────────────────────────────────

pub async fn upsert_message_header<'e>(
    db: impl sqlx::Executor<'e, Database = Sqlite>,
    account_id: &str,
    mailbox: &str,
    h: &MessageHeader,
    subject_idx: Option<&str>,
    from_idx: Option<&str>,
    to_idx: Option<&str>,
) -> Result<()> {
    let is_unread = h
        .flags
        .as_deref()
        .map(|f| if f.contains("\\Seen") { 0i64 } else { 1i64 })
        .unwrap_or(1);
    sqlx::query(
        "INSERT INTO cached_messages
            (account_id, mailbox, uid, message_id, thread_id, from_addr, to_addrs, cc_addrs,
             reply_to_addrs, subject, sent_at, flags, has_attachments, size, subject_idx,
             from_idx, to_idx, is_unread)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(account_id, mailbox, uid) DO UPDATE SET
            message_id      = excluded.message_id,
            thread_id       = excluded.thread_id,
            from_addr       = excluded.from_addr,
            to_addrs        = excluded.to_addrs,
            cc_addrs        = excluded.cc_addrs,
            reply_to_addrs  = excluded.reply_to_addrs,
            subject         = excluded.subject,
            sent_at         = excluded.sent_at,
            flags           = excluded.flags,
            has_attachments = excluded.has_attachments,
            size            = excluded.size,
            subject_idx     = excluded.subject_idx,
            from_idx        = excluded.from_idx,
            to_idx          = excluded.to_idx,
            is_unread       = excluded.is_unread",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(h.uid)
    .bind(&h.message_id)
    .bind(&h.thread_id)
    .bind(&h.from_addr)
    .bind(&h.to_addrs)
    .bind(&h.cc_addrs)
    .bind(&h.reply_to_addrs)
    .bind(&h.subject)
    .bind(h.sent_at)
    .bind(&h.flags)
    .bind(h.has_attachments as i64)
    .bind(h.size)
    .bind(subject_idx)
    .bind(from_idx)
    .bind(to_idx)
    .bind(is_unread)
    .execute(db)
    .await?;
    Ok(())
}

/// At most this many address rows per message (sender first, then To, then Cc): what search and
/// suggestions read; the message's own address columns keep them all.
pub const MAX_MESSAGE_ADDRESSES: usize = 1000;
/// Rows per INSERT (5 binds each, well under SQLite's variable limit).
const ADDRESS_ROWS_PER_INSERT: usize = 200;

/// Replaces the normalized address rows for one message: each address once per field, at most
/// MAX_MESSAGE_ADDRESSES.
pub async fn replace_message_addresses(
    conn: &mut sqlx::SqliteConnection,
    account_id: &str,
    mailbox: &str,
    uid: i64,
    from_emails: &[String],
    to_emails: &[String],
    cc_emails: &[String],
) -> Result<()> {
    sqlx::query("DELETE FROM message_addresses WHERE account_id = ? AND mailbox = ? AND uid = ?")
        .bind(account_id)
        .bind(mailbox)
        .bind(uid)
        .execute(&mut *conn)
        .await?;

    let mut seen = std::collections::HashSet::new();
    let rows: Vec<(&str, &String)> = from_emails
        .iter()
        .map(|a| ("from", a))
        .chain(to_emails.iter().map(|a| ("to", a)))
        .chain(cc_emails.iter().map(|a| ("cc", a)))
        .filter(|row| seen.insert(*row))
        .take(MAX_MESSAGE_ADDRESSES)
        .collect();
    for chunk in rows.chunks(ADDRESS_ROWS_PER_INSERT) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "INSERT INTO message_addresses (account_id, mailbox, uid, field, addr) ",
        );
        qb.push_values(chunk, |mut b, &(field, addr)| {
            b.push_bind(account_id)
                .push_bind(mailbox)
                .push_bind(uid)
                .push_bind(field)
                .push_bind(addr);
        });
        qb.build().execute(&mut *conn).await?;
    }
    Ok(())
}

/// Records the size a message's source turned out to have (more than the server said): a sync that finds it over
/// its limit skips it by this size from then on, without fetching it again.
pub async fn set_message_size(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uid: u32,
    size: u64,
) -> Result<()> {
    sqlx::query(
        "UPDATE cached_messages SET size = ? WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(i64::try_from(size).unwrap_or(i64::MAX))
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_message_flags(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uid: u32,
    flags: &str,
) -> Result<()> {
    let is_unread = if flags.contains("\\Seen") { 0i64 } else { 1i64 };
    sqlx::query(
        "UPDATE cached_messages SET flags = ?, is_unread = ? WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(flags)
    .bind(is_unread)
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_cached_message_flags(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<HashMap<u32, Option<String>>> {
    let rows =
        sqlx::query("SELECT uid, flags FROM cached_messages WHERE account_id = ? AND mailbox = ?")
            .bind(account_id)
            .bind(mailbox)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get::<i64, _>(0) as u32, r.get(1)))
        .collect())
}

pub async fn update_message_body<'e, E>(
    executor: E,
    account_id: &str,
    mailbox: &str,
    uid: u32,
    body_idx: &str,
    has_attachments: bool,
    is_encrypted: bool,
) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "UPDATE cached_messages SET body_idx = ?, has_attachments = ?, is_encrypted = ? WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(body_idx)
    .bind(has_attachments as i64)
    .bind(is_encrypted as i64)
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .execute(executor)
    .await?;
    Ok(())
}

/// Records that the message's body was synced (its source is the cached .eml), and whether it is signed.
pub async fn upsert_message_render_body<'e, E>(
    executor: E,
    account_id: &str,
    mailbox: &str,
    uid: u32,
    is_signed: bool,
) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO cached_message_bodies (account_id, mailbox, uid, is_signed)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(account_id, mailbox, uid) DO UPDATE SET is_signed = excluded.is_signed",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .bind(is_signed as i64)
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn get_message_render_body(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Result<Option<MessageBodyRow>> {
    let account_id = account.as_str();
    let row = sqlx::query(
        "SELECT is_signed
         FROM cached_message_bodies WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|r| MessageBodyRow {
        is_signed: r.get::<i64, _>(0) != 0,
    }))
}

pub async fn delete_message(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uid: u32,
) -> Result<()> {
    sqlx::query("DELETE FROM cached_messages WHERE account_id = ? AND mailbox = ? AND uid = ?")
        .bind(account_id)
        .bind(mailbox)
        .bind(uid as i64)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_messages_by_uids(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uids: &[u32],
) -> Result<()> {
    // (as one value: SQLite takes only so many of them, and a mailbox can lose more messages at once)
    sqlx::query(
        "DELETE FROM cached_messages
          WHERE account_id = ? AND mailbox = ? AND uid IN (SELECT value FROM json_each(?))",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(serde_json::to_string(uids)?)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_attachments_by_uids(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uids: &[u32],
) -> Result<()> {
    // (as one value: SQLite takes only so many of them, and a mailbox can lose more messages at once)
    sqlx::query(
        "DELETE FROM cached_attachments
          WHERE account_id = ? AND mailbox = ? AND uid IN (SELECT value FROM json_each(?))",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(serde_json::to_string(uids)?)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_attachments_for_mailbox(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM cached_attachments WHERE account_id = ? AND mailbox = ?")
        .bind(account_id)
        .bind(mailbox)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_cached_uids(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<Vec<u32>> {
    let rows = sqlx::query("SELECT uid FROM cached_messages WHERE account_id = ? AND mailbox = ?")
        .bind(account_id)
        .bind(mailbox)
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(|r| r.get::<i64, _>(0) as u32).collect())
}

/// The UIDs of a mailbox's `limit` newest messages (by Date), newest first.
pub async fn recent_uids(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    limit: i64,
) -> Result<Vec<u32>> {
    let rows = sqlx::query(
        "SELECT uid FROM cached_messages WHERE account_id = ? AND mailbox = ?
         ORDER BY sent_at DESC, uid DESC LIMIT ?",
    )
    .bind(account.as_str())
    .bind(mailbox)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| r.get::<i64, _>(0) as u32).collect())
}

pub async fn get_cached_uids_sent_before(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    cutoff_ts: i64,
) -> Result<Vec<u32>> {
    let rows = sqlx::query(
        "SELECT uid FROM cached_messages
         WHERE account_id = ? AND mailbox = ? AND sent_at IS NOT NULL AND sent_at < ?",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(cutoff_ts)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| r.get::<i64, _>(0) as u32).collect())
}

/// The cached messages of a mailbox whose source is not stored yet, newest first, each with the size the
/// server gave for it (RFC822.SIZE; none: unknown).
pub async fn get_cached_uids_missing_body(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
) -> Result<Vec<(u32, Option<u64>)>> {
    let rows = sqlx::query(
        "SELECT uid, size FROM cached_messages
          WHERE account_id = ? AND mailbox = ? AND body_idx IS NULL ORDER BY uid DESC",
    )
    .bind(account_id)
    .bind(mailbox)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let size: Option<i64> = r.get(1);
            (
                r.get::<i64, _>(0) as u32,
                size.and_then(|s| u64::try_from(s).ok()),
            )
        })
        .collect())
}

/// Those of `uids` whose source is not stored yet, newest first.
pub async fn still_missing_body(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uids: &[u32],
) -> Result<Vec<u32>> {
    let uids = sqlx::query_scalar(
        "SELECT uid FROM cached_messages
          WHERE account_id = ? AND mailbox = ? AND body_idx IS NULL
            AND uid IN (SELECT value FROM json_each(?))
          ORDER BY uid DESC",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(serde_json::to_string(uids)?)
    .fetch_all(pool)
    .await?;
    Ok(uids)
}

// ── Attachments ───────────────────────────────────────────────────────────────

pub async fn insert_attachment<'e, E>(
    executor: E,
    account_id: &str,
    mailbox: &str,
    uid: u32,
    filename: &str,
    content_type: &str,
    size: i64,
    part_index: i64,
    content_id: Option<&str>,
) -> Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(
        "INSERT INTO cached_attachments (account_id, mailbox, uid, filename, content_type, size, part_index, content_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .bind(filename)
    .bind(content_type)
    .bind(size)
    .bind(part_index)
    .bind(content_id)
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn list_attachments(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Result<Vec<AttachmentRow>> {
    let account_id = account.as_str();
    let rows = sqlx::query(
        "SELECT filename, content_type, size, part_index, content_id
         FROM cached_attachments WHERE account_id = ? AND mailbox = ? AND uid = ? ORDER BY id",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .fetch_all(pool)
    .await?;

    Ok(names_apart(
        rows.iter()
            .map(|r| AttachmentRow {
                filename: r.get(0),
                content_type: r.get(1),
                size: r.get(2),
                part_index: r.get(3),
                content_id: r.get(4),
            })
            .collect(),
    ))
}

/// The attachments of one message, each with a name of its own: the later ones of a name (`image.png` several times, as
/// pasted pictures are called) are `image-2.png`, … A name is what tells an attachment from the others everywhere.
fn names_apart(mut rows: Vec<AttachmentRow>) -> Vec<AttachmentRow> {
    use std::collections::{HashMap, HashSet};
    let mut taken: HashSet<String> = rows.iter().filter_map(|r| r.filename.clone()).collect();
    let mut last: HashMap<String, usize> = HashMap::new();
    for row in &mut rows {
        let Some(name) = row.filename.clone() else {
            continue;
        };
        let Some(n) = last.get_mut(&name) else {
            last.insert(name, 1);
            continue;
        };
        let (stem, ext) = match name.rfind('.') {
            Some(at) if at > 0 => name.split_at(at),
            _ => (name.as_str(), ""),
        };
        loop {
            *n += 1;
            let other = format!("{stem}-{n}{ext}");
            if taken.insert(other.clone()) {
                row.filename = Some(other);
                break;
            }
        }
    }
    rows
}

#[cfg(test)]
#[test]
fn attachments_of_one_name_are_told_apart() {
    let row = |name: &str| AttachmentRow {
        filename: Some(name.into()),
        content_type: None,
        size: None,
        part_index: 0,
        content_id: None,
    };
    let names = [
        "image.png",
        "image.png",
        "image-2.png",
        "notes",
        "image.png",
        "notes",
    ];
    let named: Vec<String> = names_apart(names.map(row).into())
        .into_iter()
        .filter_map(|r| r.filename)
        .collect();
    assert_eq!(
        named,
        [
            "image.png",
            "image-3.png",
            "image-2.png",
            "notes",
            "image-4.png",
            "notes-2"
        ]
    );
}

pub async fn get_attachment_by_cid(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
    cid: &str,
) -> Result<Option<AttachmentRow>> {
    let account_id = account.as_str();
    let row = sqlx::query(
        "SELECT filename, content_type, size, part_index, content_id
         FROM cached_attachments
         WHERE account_id = ? AND mailbox = ? AND uid = ? AND content_id = ?",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .bind(cid)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|r| AttachmentRow {
        filename: r.get(0),
        content_type: r.get(1),
        size: r.get(2),
        part_index: r.get(3),
        content_id: r.get(4),
    }))
}

/// The attachment of this name, as `list_attachments` names them.
pub async fn get_attachment_by_filename(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
    filename: &str,
) -> Result<Option<AttachmentRow>> {
    Ok(list_attachments(pool, account, mailbox, uid)
        .await?
        .into_iter()
        .find(|a| a.filename.as_deref() == Some(filename)))
}

/// The account's trash among its cached mailboxes: as the server says (its special-use attribute), else by its name
/// (`trash_of`).
pub async fn find_trash_mailbox(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
) -> Result<Option<String>> {
    let account_id = account.as_str();
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT name, special FROM cached_mailboxes WHERE account_id = ? ORDER BY name",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;
    let said = rows.iter().find(|(_, s)| s.as_deref() == Some("trash"));
    if let Some((name, _)) = said {
        return Ok(Some(name.clone()));
    }
    let names: Vec<String> = rows.into_iter().map(|(name, _)| name).collect();
    Ok(trash_of(&names))
}

/// The account's archive among its cached mailboxes, by name.
pub async fn find_archive_mailbox(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
) -> Result<Option<String>> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM cached_mailboxes WHERE account_id = ? AND subscribed = 1 ORDER BY name",
    )
    .bind(account.as_str())
    .fetch_all(pool)
    .await?;
    Ok(archive_of(&names))
}

/// Which of `names` is the archive: the one called just that, at the top rather than in a folder, else the only one that
/// is called an archive of something ("Archive 2026"); none when there are several of those.
fn archive_of(names: &[String]) -> Option<String> {
    let leaf = |name: &str| {
        let leaf = name.rsplit(['/', '.']).next().unwrap_or(name);
        leaf.trim().to_lowercase()
    };
    let plain = names
        .iter()
        .filter(|n| matches!(leaf(n).as_str(), "archive" | "archives" | "archiv"))
        .min_by_key(|n| n.matches(['/', '.']).count());
    if plain.is_some() {
        return plain.cloned();
    }
    let mut others = names.iter().filter(|n| super::mailbox_kind(n) == "archive");
    match (others.next(), others.next()) {
        (Some(one), None) => Some(one.clone()),
        _ => None,
    }
}

/// Which of `names` (sorted) is the trash: the first a trash by its words (`mailbox_kind`: "Trash", "Deleted Items",
/// "[Gmail]/Bin", the frontend's reading too), else the first whose last part contains "trash" or "deleted", or "bin" as
/// a word ("Rubbish Bin", "Deleted Mail"); a "Cabinet" or "Robin" is none.
fn trash_of(names: &[String]) -> Option<String> {
    if let Some(name) = names.iter().find(|n| super::mailbox_kind(n) == "trash") {
        return Some(name.clone());
    }
    names
        .iter()
        .find(|name| {
            let leaf = name
                .rsplit(|c| c == '/' || c == '.')
                .next()
                .unwrap_or(name)
                .to_ascii_lowercase();
            leaf.contains("trash")
                || leaf.contains("deleted")
                || leaf
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == "bin")
        })
        .cloned()
}

/// The account's mailbox of a kind (`mailbox_kind`: `junk`, `drafts`, …) : the one the server marks as it, else by its
/// cached name, a subscribed one first, then by name.
pub async fn find_mailbox_of_kind(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    kind: &str,
) -> Result<Option<String>> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT name, special FROM cached_mailboxes WHERE account_id = ? ORDER BY subscribed DESC, name",
    )
    .bind(account.as_str())
    .fetch_all(pool)
    .await?;
    // (`special` is only ever `junk` or `trash`)
    let said = rows.iter().find(|(_, s)| s.as_deref() == Some(kind));
    let named = || {
        rows.iter()
            .find(|(name, _)| super::mailbox_kind(name) == kind)
    };
    Ok(said.or_else(named).map(|(name, _)| name.clone()))
}

/// The UIDs of a mailbox's cached messages with this Message-ID (bare, as the cache keeps it).
pub async fn uids_with_message_id(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    message_id: &str,
) -> Result<Vec<u32>> {
    let rows = sqlx::query(
        "SELECT uid FROM cached_messages WHERE account_id = ? AND mailbox = ? AND message_id = ?",
    )
    .bind(account.as_str())
    .bind(mailbox)
    .bind(message_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| r.get::<i64, _>(0) as u32).collect())
}

/// The user's accounts with a cached draft of this Message-ID (bare).
pub async fn accounts_with_draft(
    pool: &SqlitePool,
    user_id: &str,
    message_id: &str,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT m.account_id FROM cached_messages m
           JOIN imap_accounts a ON a.account_id = m.account_id
          WHERE a.user_id = ? AND m.message_id = ? AND m.flags LIKE '%Draft%'",
    )
    .bind(user_id)
    .bind(message_id)
    .fetch_all(pool)
    .await?)
}

/// The user's cached copies of a mail (its bare Message-ID), not those in a drafts folder: account, mailbox and UID of
/// at most 20.
pub async fn copies_of(
    pool: &SqlitePool,
    user_id: &str,
    message_id: &str,
) -> Result<Vec<(String, String, u32)>> {
    Ok(sqlx::query_as(
        "SELECT m.account_id, m.mailbox, m.uid FROM cached_messages m
           JOIN imap_accounts a ON a.account_id = m.account_id
          WHERE a.user_id = ? AND m.message_id IN (?, '<' || ? || '>') AND COALESCE(m.flags, '') NOT LIKE '%Draft%'
          LIMIT 20",
    )
    .bind(user_id)
    .bind(message_id)
    .bind(message_id)
    .fetch_all(pool)
    .await?)
}

pub async fn delete_attachments_for_message(
    pool: &SqlitePool,
    account_id: &str,
    mailbox: &str,
    uid: u32,
) -> Result<()> {
    sqlx::query("DELETE FROM cached_attachments WHERE account_id = ? AND mailbox = ? AND uid = ?")
        .bind(account_id)
        .bind(mailbox)
        .bind(uid as i64)
        .execute(pool)
        .await?;
    Ok(())
}

// ── Keyset pagination helpers ─────────────────────────────────────────────────

fn push_keyset_forward(qb: &mut QueryBuilder<Sqlite>, cursor: &PageCursor) {
    match cursor.sent_at {
        Some(cs) => {
            qb.push(" AND (m.sent_at < ")
                .push_bind(cs)
                .push(" OR (m.sent_at = ")
                .push_bind(cs)
                .push(" AND m.rowid < ")
                .push_bind(cursor.rowid)
                .push(") OR m.sent_at IS NULL)");
        }
        None => {
            qb.push(" AND m.sent_at IS NULL AND m.rowid < ")
                .push_bind(cursor.rowid);
        }
    }
}

fn push_keyset_backward(qb: &mut QueryBuilder<Sqlite>, cursor: &PageCursor) {
    match cursor.sent_at {
        Some(cs) => {
            qb.push(" AND (m.sent_at > ")
                .push_bind(cs)
                .push(" OR (m.sent_at = ")
                .push_bind(cs)
                .push(" AND m.rowid > ")
                .push_bind(cursor.rowid)
                .push("))");
        }
        None => {
            qb.push(" AND (m.sent_at IS NULL AND m.rowid > ")
                .push_bind(cursor.rowid)
                .push(" OR m.sent_at IS NOT NULL)");
        }
    }
}

// ── Message listing ───────────────────────────────────────────────────────────

pub async fn list_messages(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    limit: i64,
    cursor: Option<PageCursor>,
    direction: PageDirection,
    offset: Option<i64>,
) -> Result<(Vec<MessageRow>, i64)> {
    let account_id = account.as_str();
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM cached_messages WHERE account_id = ? AND mailbox = ?",
    )
    .bind(account_id)
    .bind(mailbox)
    .fetch_one(pool)
    .await?;

    if let Some(off) = offset {
        let rows = sqlx::query(
            "SELECT uid, account_id, mailbox, message_id, thread_id, from_addr, to_addrs, cc_addrs,
                    subject, sent_at, flags, has_attachments, rowid, is_encrypted, reply_to_addrs
             FROM cached_messages
             WHERE account_id = ? AND mailbox = ?
             ORDER BY sent_at DESC, rowid DESC
             LIMIT ? OFFSET ?",
        )
        .bind(account_id)
        .bind(mailbox)
        .bind(limit)
        .bind(off)
        .fetch_all(pool)
        .await?;
        return Ok((rows.iter().map(row_to_message).collect(), total));
    }

    let fetch_limit = match direction {
        PageDirection::Last => ((total - 1).max(0) % limit) + 1,
        _ => limit,
    };

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
                m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
                m.rowid, m.is_encrypted, m.reply_to_addrs
         FROM cached_messages m
         WHERE m.account_id = ",
    );
    qb.push_bind(account_id)
        .push(" AND m.mailbox = ")
        .push_bind(mailbox);

    match direction {
        PageDirection::Forward => {
            if let Some(ref c) = cursor {
                push_keyset_forward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at DESC, m.rowid DESC LIMIT ")
                .push_bind(fetch_limit);
        }
        PageDirection::Backward => {
            if let Some(ref c) = cursor {
                push_keyset_backward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at ASC, m.rowid ASC LIMIT ")
                .push_bind(fetch_limit);
        }
        PageDirection::Last => {
            qb.push(" ORDER BY m.sent_at ASC, m.rowid ASC LIMIT ")
                .push_bind(fetch_limit);
        }
    }

    let rows = qb.build().fetch_all(pool).await?;
    let mut messages: Vec<MessageRow> = rows.iter().map(row_to_message).collect();
    if matches!(direction, PageDirection::Backward | PageDirection::Last) {
        messages.reverse();
    }
    Ok((messages, total))
}

pub async fn list_messages_virtual(
    pool: &SqlitePool,
    user_id: &str,
    folder_id: &str,
    limit: i64,
    cursor: Option<PageCursor>,
    direction: PageDirection,
    offset: Option<i64>,
) -> Result<(Vec<MessageRow>, i64)> {
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT m.rowid) FROM cached_messages m
         JOIN imap_accounts a ON a.account_id = m.account_id
         JOIN virtual_folder_rules r ON r.folder_id = ?
             AND (r.account_id = '' OR r.account_id = m.account_id)
             AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
         JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id
         WHERE a.user_id = ?
           AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
           AND (vf.only_attachments = 0 OR m.has_attachments = 1)",
    )
    .bind(folder_id)
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    if let Some(off) = offset {
        let rows = sqlx::query(
            "SELECT DISTINCT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
                    m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
                    m.rowid, m.is_encrypted, m.reply_to_addrs
             FROM cached_messages m
             JOIN imap_accounts a ON a.account_id = m.account_id
             JOIN virtual_folder_rules r ON r.folder_id = ?
                 AND (r.account_id = '' OR r.account_id = m.account_id)
                 AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
             JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id
             WHERE a.user_id = ?
               AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
               AND (vf.only_attachments = 0 OR m.has_attachments = 1)
             ORDER BY m.sent_at DESC, m.rowid DESC
             LIMIT ? OFFSET ?",
        )
        .bind(folder_id)
        .bind(user_id)
        .bind(limit)
        .bind(off)
        .fetch_all(pool)
        .await?;
        return Ok((rows.iter().map(row_to_message).collect(), total));
    }

    let fetch_limit = match direction {
        PageDirection::Last => ((total - 1).max(0) % limit) + 1,
        _ => limit,
    };

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT DISTINCT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
                m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
                m.rowid, m.is_encrypted, m.reply_to_addrs
         FROM cached_messages m
         JOIN imap_accounts a ON a.account_id = m.account_id
         JOIN virtual_folder_rules r ON r.folder_id = ",
    );
    qb.push_bind(folder_id).push(
        " AND (r.account_id = '' OR r.account_id = m.account_id)
             AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
         JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id
         WHERE a.user_id = ",
    );
    qb.push_bind(user_id).push(
        " AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
           AND (vf.only_attachments = 0 OR m.has_attachments = 1)",
    );

    match direction {
        PageDirection::Forward => {
            if let Some(ref c) = cursor {
                push_keyset_forward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at DESC, m.rowid DESC LIMIT ")
                .push_bind(fetch_limit);
        }
        PageDirection::Backward => {
            if let Some(ref c) = cursor {
                push_keyset_backward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at ASC, m.rowid ASC LIMIT ")
                .push_bind(fetch_limit);
        }
        PageDirection::Last => {
            qb.push(" ORDER BY m.sent_at ASC, m.rowid ASC LIMIT ")
                .push_bind(fetch_limit);
        }
    }

    let rows = qb.build().fetch_all(pool).await?;
    let mut messages: Vec<MessageRow> = rows.iter().map(row_to_message).collect();
    if matches!(direction, PageDirection::Backward | PageDirection::Last) {
        messages.reverse();
    }
    Ok((messages, total))
}

pub async fn get_message(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Result<Option<MessageRow>> {
    let account_id = account.as_str();
    let row = sqlx::query(
        "SELECT uid, account_id, mailbox, message_id, thread_id, from_addr, to_addrs, cc_addrs,
                subject, sent_at, flags, has_attachments, size, rowid, is_encrypted, reply_to_addrs
         FROM cached_messages WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(row_to_message_full))
}

/// The account's cached messages whose Message-ID is `mid` (without `<>`; stored with or without them): mailbox,
/// uid and `sent_at` of each.
pub async fn find_by_message_id(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mid: &str,
) -> Result<Vec<(String, i64, Option<i64>)>> {
    let rows = sqlx::query(
        "SELECT mailbox, uid, sent_at FROM cached_messages
         WHERE account_id = ? AND message_id IN (?, ?) LIMIT 100",
    )
    .bind(account.as_str())
    .bind(mid)
    .bind(format!("<{mid}>"))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get("mailbox"), r.get("uid"), r.get("sent_at")))
        .collect())
}

pub async fn list_thread_messages(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> Result<Vec<MessageRow>> {
    let account_id = account.as_str();
    let rows = sqlx::query(
        "WITH RECURSIVE connected(id) AS (
             SELECT message_id FROM cached_messages
              WHERE account_id = ? AND mailbox = ? AND uid = ? AND message_id IS NOT NULL
             UNION
             SELECT thread_id FROM cached_messages
              WHERE account_id = ? AND mailbox = ? AND uid = ? AND thread_id IS NOT NULL
             UNION
             SELECT m.message_id
               FROM cached_messages m JOIN connected c
                 ON m.message_id = c.id OR m.thread_id = c.id
              WHERE m.account_id = ? AND m.message_id IS NOT NULL
             UNION
             SELECT m.thread_id
               FROM cached_messages m JOIN connected c
                 ON m.message_id = c.id OR m.thread_id = c.id
              WHERE m.account_id = ? AND m.thread_id IS NOT NULL
         )
         SELECT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
                m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
                m.rowid, m.is_encrypted, m.reply_to_addrs
           FROM cached_messages m
          WHERE m.account_id = ?
            AND ((m.mailbox = ? AND m.uid = ?)
              OR m.message_id IN (SELECT id FROM connected)
              OR m.thread_id IN (SELECT id FROM connected))
          ORDER BY COALESCE(m.sent_at, 9223372036854775807), m.rowid",
    )
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .bind(account_id)
    .bind(account_id)
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(row_to_message).collect())
}

pub(super) fn row_to_message(r: &sqlx::sqlite::SqliteRow) -> MessageRow {
    MessageRow {
        uid: r.get(0),
        account_id: r.get(1),
        mailbox: r.get(2),
        message_id: r.get(3),
        thread_id: r.get(4),
        from_addr: r.get(5),
        to_addrs: r.get(6),
        cc_addrs: r.get(7),
        subject: r.get(8),
        sent_at: r.get(9),
        flags: r.get(10),
        has_attachments: r.get::<i64, _>(11) != 0,
        rowid: r.get(12),
        size: None,
        is_encrypted: r.get::<i64, _>(13) != 0,
        reply_to_addrs: r.get(14),
    }
}

fn row_to_message_full(r: &sqlx::sqlite::SqliteRow) -> MessageRow {
    MessageRow {
        uid: r.get(0),
        account_id: r.get(1),
        mailbox: r.get(2),
        message_id: r.get(3),
        thread_id: r.get(4),
        from_addr: r.get(5),
        to_addrs: r.get(6),
        cc_addrs: r.get(7),
        subject: r.get(8),
        sent_at: r.get(9),
        flags: r.get(10),
        has_attachments: r.get::<i64, _>(11) != 0,
        size: r.get(12),
        rowid: r.get(13),
        is_encrypted: r.get::<i64, _>(14) != 0,
        reply_to_addrs: r.get(15),
    }
}

/// Stores Reply-To addresses parsed lazily for rows cached before the column existed.
pub async fn set_message_reply_to(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
    reply_to_addrs: &str,
) -> Result<()> {
    let account_id = account.as_str();
    sqlx::query(
        "UPDATE cached_messages SET reply_to_addrs = ? WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(reply_to_addrs)
    .bind(account_id)
    .bind(mailbox)
    .bind(uid as i64)
    .execute(pool)
    .await?;
    Ok(())
}

// ── Search ────────────────────────────────────────────────────────────────────

fn push_filter_clauses(qb: &mut QueryBuilder<Sqlite>, filters: &SearchFilters) {
    if filters.unread_only {
        qb.push(" AND m.is_unread = 1");
    }
    if !filters.addrs.is_empty() {
        qb.push(
            " AND EXISTS (SELECT 1 FROM message_addresses ma
                          WHERE ma.account_id = m.account_id
                            AND ma.mailbox = m.mailbox
                            AND ma.uid = m.uid
                            AND ma.addr IN (",
        );
        let mut sep = qb.separated(", ");
        for addr in &filters.addrs {
            sep.push_bind(addr.trim().to_lowercase());
        }
        qb.push("))");
    }
    if let Some(ts) = filters.date_from {
        qb.push(" AND m.sent_at >= ").push_bind(ts);
    }
    if let Some(ts) = filters.date_to {
        qb.push(" AND m.sent_at <= ").push_bind(ts);
    }
}

/// Where a search looks: every account of the user, one mailbox, or a virtual folder's rules.
pub enum SearchScope<'a> {
    All,
    Mailbox {
        account: MailAccountId<'a>,
        mailbox: &'a str,
    },
    Virtual {
        folder_id: &'a str,
    },
}

/// The search's `FROM … WHERE …`: the user's messages in `scope` matching `fts_query` (all of them when empty)
/// and `filters`.
fn push_search_body(
    qb: &mut QueryBuilder<Sqlite>,
    user_id: &str,
    scope: &SearchScope<'_>,
    fts_query: &str,
    filters: &SearchFilters,
) {
    if fts_query.is_empty() {
        qb.push(" FROM cached_messages m");
    } else {
        qb.push(" FROM messages_fts f JOIN cached_messages m ON m.rowid = f.rowid");
    }
    qb.push(" JOIN imap_accounts a ON a.account_id = m.account_id");
    if let SearchScope::Virtual { folder_id } = scope {
        qb.push(" JOIN virtual_folder_rules r ON r.folder_id = ")
            .push_bind(folder_id.to_string())
            .push(
                " AND (r.account_id = '' OR r.account_id = m.account_id)
                   AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
                  JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id",
            );
    }
    qb.push(" WHERE a.user_id = ")
        .push_bind(user_id.to_string());
    if !fts_query.is_empty() {
        qb.push(" AND messages_fts MATCH ")
            .push_bind(fts_query.to_string());
    }
    match scope {
        SearchScope::All => {}
        SearchScope::Mailbox { account, mailbox } => {
            qb.push(" AND m.account_id = ")
                .push_bind(account.as_str().to_string())
                .push(" AND m.mailbox = ")
                .push_bind(mailbox.to_string());
        }
        SearchScope::Virtual { .. } => {
            qb.push(
                " AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
                   AND (vf.only_attachments = 0 OR m.has_attachments = 1)",
            );
        }
    }
    push_filter_clauses(qb, filters);
}

/// One page of a search (keyset, as the mailbox list). No total: counting every match of a broad search costs
/// as much as the search itself; the list tracks its position from the page moves.
pub async fn search_messages(
    pool: &SqlitePool,
    user_id: &str,
    scope: SearchScope<'_>,
    fts_query: &str,
    filters: &SearchFilters,
    limit: i64,
    cursor: Option<PageCursor>,
    direction: PageDirection,
) -> Result<Vec<MessageRow>> {
    // a message can match several rules of a virtual folder: listed once
    let distinct = matches!(scope, SearchScope::Virtual { .. });
    let mut qb = QueryBuilder::<Sqlite>::new(if distinct {
        "SELECT DISTINCT"
    } else {
        "SELECT"
    });
    qb.push(
        " m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
          m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
          m.rowid, m.is_encrypted, m.reply_to_addrs",
    );
    push_search_body(&mut qb, user_id, &scope, fts_query, filters);
    match direction {
        PageDirection::Forward => {
            if let Some(ref c) = cursor {
                push_keyset_forward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at DESC, m.rowid DESC LIMIT ")
                .push_bind(limit);
        }
        PageDirection::Backward | PageDirection::Last => {
            if let Some(ref c) = cursor {
                push_keyset_backward(&mut qb, c);
            }
            qb.push(" ORDER BY m.sent_at ASC, m.rowid ASC LIMIT ")
                .push_bind(limit);
        }
    }
    let rows = qb.build().fetch_all(pool).await?;
    let mut messages: Vec<MessageRow> = rows.iter().map(row_to_message).collect();
    if matches!(direction, PageDirection::Backward | PageDirection::Last) {
        messages.reverse();
    }
    Ok(messages)
}

/// The user's correspondents whose address contains `query`: those they have written to (in a mailbox of `sent`, by
/// account and name) first, the ones written to most before the others, then by how recent their latest mail is. Junk
/// and trash suggest nobody.
pub async fn suggest_addrs(
    pool: &SqlitePool,
    user_id: &str,
    query: &str,
    sent: &[(String, String)],
    limit: i64,
) -> Result<Vec<String>> {
    let mailboxes: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT m.account_id, m.name, m.special FROM cached_mailboxes m
           JOIN imap_accounts a ON a.account_id = m.account_id WHERE a.user_id = ?",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let unwanted: Vec<(&str, &str)> = mailboxes
        .iter()
        .filter(|(_, name, special)| {
            matches!(special.as_deref(), Some("junk" | "trash"))
                || matches!(super::mailbox_kind(name), "junk" | "trash")
        })
        .map(|(account, name, _)| (account.as_str(), name.as_str()))
        .collect();
    let query = query.to_lowercase();
    let addrs = sqlx::query_scalar(
        "WITH unwanted AS (SELECT value ->> 0 AS account_id, value ->> 1 AS name FROM json_each(?1)),
              sent AS (SELECT value ->> 0 AS account_id, value ->> 1 AS name FROM json_each(?2))
         SELECT ma.addr
           FROM message_addresses ma
           JOIN imap_accounts a ON a.account_id = ma.account_id
           JOIN cached_messages m
             ON m.account_id = ma.account_id AND m.mailbox = ma.mailbox AND m.uid = ma.uid
          WHERE a.user_id = ?3 AND instr(ma.addr, ?4) > 0
            AND (ma.account_id, ma.mailbox) NOT IN (SELECT account_id, name FROM unwanted)
          GROUP BY ma.addr
          ORDER BY SUM(ma.field <> 'from'
                       AND (ma.account_id, ma.mailbox) IN (SELECT account_id, name FROM sent)) DESC,
                   MAX(m.sent_at) DESC, ma.addr
          LIMIT ?5",
    )
    .bind(serde_json::to_string(&unwanted)?)
    .bind(serde_json::to_string(sent)?)
    .bind(user_id)
    .bind(query)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(addrs)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn thread_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE cached_messages (
                account_id TEXT NOT NULL, mailbox TEXT NOT NULL, uid INTEGER NOT NULL,
                message_id TEXT, thread_id TEXT, from_addr TEXT, to_addrs TEXT, cc_addrs TEXT,
                subject TEXT, sent_at INTEGER, flags TEXT, has_attachments INTEGER NOT NULL DEFAULT 0,
                rowid_override INTEGER, is_unread INTEGER NOT NULL DEFAULT 1,
                is_encrypted INTEGER NOT NULL DEFAULT 0, reply_to_addrs TEXT,
                PRIMARY KEY (account_id, mailbox, uid)
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE cached_message_bodies (
                account_id TEXT NOT NULL, mailbox TEXT NOT NULL, uid INTEGER NOT NULL,
                is_signed INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, mailbox, uid),
                FOREIGN KEY (account_id, mailbox, uid)
                    REFERENCES cached_messages(account_id, mailbox, uid) ON DELETE CASCADE
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    #[tokio::test]
    async fn stores_and_reads_render_body() {
        let pool = thread_pool().await;
        insert_thread_message(&pool, "account", "INBOX", 1, "message", None, 1).await;
        upsert_message_render_body(&pool, "account", "INBOX", 1, true)
            .await
            .unwrap();

        let body = get_message_render_body(&pool, MailAccountId::internal("account"), "INBOX", 1)
            .await
            .unwrap()
            .unwrap();
        assert!(body.is_signed);
    }

    async fn insert_thread_message(
        pool: &SqlitePool,
        account_id: &str,
        mailbox: &str,
        uid: i64,
        message_id: &str,
        parent: Option<&str>,
        sent_at: i64,
    ) {
        sqlx::query(
            "INSERT INTO cached_messages
             (account_id, mailbox, uid, message_id, thread_id, subject, sent_at, flags)
             VALUES (?, ?, ?, ?, ?, ?, ?, '[]')",
        )
        .bind(account_id)
        .bind(mailbox)
        .bind(uid)
        .bind(message_id)
        .bind(parent)
        .bind(message_id)
        .bind(sent_at)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn thread_lookup_finds_connected_messages_across_mailboxes_in_one_account() {
        let pool = thread_pool().await;
        insert_thread_message(&pool, "account", "INBOX", 1, "root", None, 1).await;
        insert_thread_message(&pool, "account", "Sent", 2, "reply", Some("root"), 2).await;
        insert_thread_message(&pool, "account", "Archive", 3, "leaf", Some("reply"), 3).await;
        insert_thread_message(&pool, "other", "INBOX", 4, "foreign", Some("reply"), 4).await;

        let messages =
            list_thread_messages(&pool, MailAccountId::internal("account"), "Archive", 3)
                .await
                .unwrap();
        let ids: Vec<_> = messages
            .iter()
            .filter_map(|m| m.message_id.as_deref())
            .collect();
        assert_eq!(ids, vec!["root", "reply", "leaf"]);
    }

    #[tokio::test]
    async fn update_message_flags_keeps_unread_index_in_sync() {
        let pool = thread_pool().await;
        insert_thread_message(&pool, "account", "INBOX", 1, "msg", None, 1).await;

        update_message_flags(&pool, "account", "INBOX", 1, r#"["\\Seen"]"#)
            .await
            .unwrap();
        let is_unread: i64 =
            sqlx::query_scalar("SELECT is_unread FROM cached_messages WHERE uid = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(is_unread, 0);

        update_message_flags(&pool, "account", "INBOX", 1, r#"[]"#)
            .await
            .unwrap();
        let is_unread: i64 =
            sqlx::query_scalar("SELECT is_unread FROM cached_messages WHERE uid = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(is_unread, 1);
    }

    #[test]
    fn the_trash_by_its_words_first() {
        let trash = |names: &[&str]| {
            let mut names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            names.sort();
            trash_of(&names)
        };
        // a folder whose name only contains "bin" no longer wins over the real trash by sorting first
        assert_eq!(
            trash(&["INBOX", "Cabinet", "Trash"]).as_deref(),
            Some("Trash")
        );
        assert_eq!(
            trash(&["Combined", "Robin", "Deleted Items"]).as_deref(),
            Some("Deleted Items")
        );
        assert_eq!(
            trash(&["Archive", "[Gmail]/Bin", "[Gmail]/All Mail"]).as_deref(),
            Some("[Gmail]/Bin")
        );
        assert_eq!(
            trash(&["INBOX.Trash", "INBOX.Robin"]).as_deref(),
            Some("INBOX.Trash")
        );
        assert_eq!(
            trash(&["Deleted Messages", "Notes"]).as_deref(),
            Some("Deleted Messages")
        );
        // a trash only the old reading found is still found
        assert_eq!(
            trash(&["INBOX", "Rubbish Bin"]).as_deref(),
            Some("Rubbish Bin")
        );
        assert_eq!(
            trash(&["INBOX", "Deleted Mail"]).as_deref(),
            Some("Deleted Mail")
        );
        assert_eq!(trash(&["TrashBin", "INBOX"]).as_deref(), Some("TrashBin"));
        // a name that only contains "bin" is none
        assert_eq!(trash(&["INBOX", "Cabinet"]), None);
        assert_eq!(
            trash(&["INBOX", "Papierkorb"]).as_deref(),
            Some("Papierkorb")
        );
    }

    #[test]
    fn the_archive_called_just_that_first() {
        let archive =
            |names: &[&str]| archive_of(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(
            archive(&["Archive", "Archive/2026", "Work/Archive"]).as_deref(),
            Some("Archive")
        );
        assert_eq!(
            archive(&["INBOX.Archiv", "INBOX.Alt.Archiv"]).as_deref(),
            Some("INBOX.Archiv")
        );
        assert_eq!(
            archive(&["INBOX", "Archive 2026"]).as_deref(),
            Some("Archive 2026")
        );
        assert_eq!(archive(&["Archive 2025", "Archive 2026"]), None);
        assert_eq!(archive(&["INBOX", "Trash"]), None);
    }
}

/// The latest mail from or to each of `addresses` (lowercase) in each mailbox that has one: address, mailbox, when it
/// was sent (seconds). A date after `now` is a wrong one and does not count.
pub async fn last_mail_with(
    pool: &SqlitePool,
    user_id: &str,
    addresses: &std::collections::HashSet<String>,
    now: i64,
) -> Result<Vec<(String, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT ma.addr, m.mailbox, MAX(m.sent_at)
           FROM json_each(?) wanted
           JOIN message_addresses ma ON ma.addr = wanted.value
           JOIN imap_accounts a ON a.account_id = ma.account_id AND a.user_id = ?
           JOIN cached_messages m ON m.account_id = ma.account_id AND m.mailbox = ma.mailbox AND m.uid = ma.uid
          WHERE m.sent_at <= ?
          GROUP BY ma.addr, m.account_id, m.mailbox",
    )
    .bind(serde_json::to_string(addresses)?)
    .bind(user_id)
    .bind(now)
    .fetch_all(pool)
    .await?)
}
