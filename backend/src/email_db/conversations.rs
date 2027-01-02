//! A mailbox or virtual folder as conversations: its mails grouped by what answers what, the conversation with the
//! newest mail in the folder first.
//!
//! Nothing is stored for it. Each mail names one other, the one it answers (`thread_id`: In-Reply-To, else the last of
//! References), and mails that name each other, or the same mail, belong together, whichever mailbox of the account
//! they are in (as `list_thread_messages` follows them from one mail). That is worked out from the indexes of
//! the two ids at each request.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use sqlx::SqlitePool;

use super::messages_db::{MessageRow, row_to_message};
use super::{MailAccountId, mailbox_kind};

/// A conversation with more mails of the folder than this is shown as several (a mail a machine sends every hour may
/// name the same mail each time).
pub const MAX_LISTED: usize = 100;
/// At most this many of a conversation's mails from other mailboxes (the newest).
const MAX_ELSEWHERE: usize = 100;

/// Whose mails are listed.
pub enum Folder<'a> {
    Mailbox(MailAccountId<'a>, &'a str),
    Virtual {
        user_id: &'a str,
        folder_id: &'a str,
    },
}

/// A mail of a listed conversation.
pub struct ConversationMessage {
    pub message: MessageRow,
    /// the same for the mails of one conversation: the row of its oldest mail in the folder, so it stays as new mails
    /// come
    pub conversation: i64,
    /// not in the folder listed: an answer in Sent, a mail already filed elsewhere
    pub elsewhere: bool,
}

/// A mail of the folder, before its conversation is known: row, account.
type Listed = (i64, String);

/// The mails of `limit` conversations after the first `offset`, conversation by conversation, newest mail first; and
/// how many conversations the folder has. Mails of the conversations that are elsewhere come along, but not those in
/// Junk, Trash and Drafts, and no copies of mails that are there already.
pub async fn list_conversations(
    pool: &SqlitePool,
    folder: Folder<'_>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<ConversationMessage>, i64)> {
    let listed = listed(pool, &folder).await?;
    let accounts: HashSet<&str> = listed.iter().map(|(_, account)| account.as_str()).collect();
    // in Junk, Trash and Drafts each mail is by itself: one looks for a mail there, not for what was said
    let single = match folder {
        Folder::Mailbox(account, mailbox) => {
            is_put_away(special(pool, account, mailbox).await?.as_deref(), mailbox)
        }
        Folder::Virtual { .. } => false,
    };
    let groups = if single {
        HashMap::new()
    } else {
        connected(pool, &accounts).await?
    };

    let conversations = conversations(&listed, &groups);
    let total = conversations.len() as i64;
    let page: Vec<&Vec<i64>> = conversations
        .iter()
        .skip(offset.max(0) as usize)
        .take(limit.max(0) as usize)
        .collect();

    // the other mails of the page's conversations: with the newest part of one shown as several
    let here: HashSet<i64> = listed.iter().map(|(row, _)| *row).collect();
    let mut wanted: HashMap<i64, Vec<i64>> = HashMap::new();
    for rows in &page {
        if let Some(group) = groups.get(&rows[0]) {
            wanted.entry(*group).or_default();
        }
    }
    for (row, group) in &groups {
        if !here.contains(row)
            && let Some(rows) = wanted.get_mut(group)
        {
            rows.push(*row);
        }
    }

    let all: Vec<i64> = page
        .iter()
        .flat_map(|rows| rows.iter())
        .chain(wanted.values().flatten())
        .copied()
        .collect();
    let mut messages = rows(pool, &all).await?;
    let unwanted = unwanted_mailboxes(pool, &messages).await?;

    let mut result = Vec::with_capacity(messages.len());
    for listed in page {
        let conversation = *listed.last().expect("a conversation has a mail");
        let mut copies = HashSet::new();
        for row in listed {
            // (gone since it was listed)
            let Some(message) = messages.remove(row) else {
                continue;
            };
            copies.extend(copy_key(&message));
            result.push(ConversationMessage {
                message,
                conversation,
                elsewhere: false,
            });
        }
        let Some(others) = groups.get(&listed[0]).and_then(|g| wanted.remove(g)) else {
            continue;
        };
        let mut others: Vec<MessageRow> = others
            .iter()
            .filter_map(|row| messages.remove(row))
            .filter(|m| !unwanted.contains(&(m.account_id.clone(), m.mailbox.clone())))
            .collect();
        others.sort_by_key(|m| std::cmp::Reverse((m.sent_at, m.rowid)));
        others.retain(|m| copy_key(m).is_none_or(|key| copies.insert(key)));
        others.truncate(MAX_ELSEWHERE);
        result.extend(others.into_iter().map(|message| ConversationMessage {
            message,
            conversation,
            elsewhere: true,
        }));
    }
    Ok((result, total))
}

/// The folder's mails, newest first.
async fn listed(pool: &SqlitePool, folder: &Folder<'_>) -> Result<Vec<Listed>> {
    Ok(match folder {
        Folder::Mailbox(account, mailbox) => {
            sqlx::query_as(
                "SELECT rowid, account_id FROM cached_messages
                  WHERE account_id = ? AND mailbox = ?
                  ORDER BY sent_at DESC, rowid DESC",
            )
            .bind(account.as_str())
            .bind(*mailbox)
            .fetch_all(pool)
            .await?
        }
        Folder::Virtual { user_id, folder_id } => {
            sqlx::query_as(
                "SELECT DISTINCT m.rowid, m.account_id, m.sent_at
                   FROM cached_messages m
                   JOIN imap_accounts a ON a.account_id = m.account_id
                   JOIN virtual_folder_rules r ON r.folder_id = ?
                       AND (r.account_id = '' OR r.account_id = m.account_id)
                       AND (r.mailbox_pattern = '' OR m.mailbox LIKE r.mailbox_pattern)
                   JOIN virtual_folders vf ON vf.folder_id = r.folder_id AND vf.user_id = a.user_id
                  WHERE a.user_id = ?
                    AND (vf.only_flagged = 0 OR EXISTS (SELECT 1 FROM json_each(m.flags) WHERE value = '\\Flagged'))
                    AND (vf.only_attachments = 0 OR m.has_attachments = 1)
                  ORDER BY m.sent_at DESC, m.rowid DESC",
            )
            .bind(*folder_id)
            .bind(*user_id)
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|(row, account, _): (i64, String, Option<i64>)| (row, account))
            .collect()
        }
    })
}

/// Each mail's group (the row of one of its mails): an account's mails that share an id, as their own (Message-ID) or
/// as the one they answer, are in one.
///
/// Read from indexes alone, which have all of it: the table's rows hold the mails' texts besides, and reading past
/// them takes several times as long.
async fn connected(pool: &SqlitePool, accounts: &HashSet<&str>) -> Result<HashMap<i64, i64>> {
    // the mails (their rows), and the place and account of each row
    let mut mails: Vec<i64> = Vec::new();
    let mut places: HashMap<i64, (usize, usize)> = HashMap::new();
    for (account, account_id) in accounts.iter().enumerate() {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT rowid FROM cached_messages INDEXED BY cached_messages_sent WHERE account_id = ?",
        )
        .bind(account_id)
        .fetch_all(pool)
        .await?;
        for row in rows {
            places.insert(row, (mails.len(), account));
            mails.push(row);
        }
    }

    let mut parents: Vec<usize> = (0..mails.len()).collect();
    fn root(parents: &mut [usize], mut i: usize) -> usize {
        while parents[i] != i {
            parents[i] = parents[parents[i]];
            i = parents[i];
        }
        i
    }
    let mut first: HashMap<(usize, String), usize> = HashMap::with_capacity(mails.len());
    for named in [
        "SELECT message_id, rowid FROM cached_messages INDEXED BY cached_messages_message_id WHERE message_id > ''",
        "SELECT thread_id, rowid FROM cached_messages INDEXED BY cached_messages_thread WHERE thread_id > ''",
    ] {
        let named: Vec<(String, i64)> = sqlx::query_as(named).fetch_all(pool).await?;
        for (id, row) in named {
            // (every user's are in the index)
            let Some(&(i, account)) = places.get(&row) else {
                continue;
            };
            let other = *first.entry((account, id)).or_insert(i);
            let (a, b) = (root(&mut parents, i), root(&mut parents, other));
            parents[a] = b;
        }
    }
    Ok((0..mails.len())
        .map(|i| (mails[i], mails[root(&mut parents, i)]))
        .collect())
}

/// The folder's conversations, the one with the newest mail first; of each its mails in the folder, newest first. One
/// of more than `MAX_LISTED` mails is cut into parts, counted from the oldest mail, so that a new mail changes the
/// newest part only.
fn conversations(listed: &[Listed], groups: &HashMap<i64, i64>) -> Vec<Vec<i64>> {
    let mut sizes: HashMap<i64, usize> = HashMap::new();
    let group = |row: &i64| groups.get(row).copied().unwrap_or(*row);
    for (row, _) in listed {
        *sizes.entry(group(row)).or_default() += 1;
    }
    let mut places: HashMap<(i64, usize), usize> = HashMap::new();
    let mut result: Vec<Vec<i64>> = Vec::new();
    for (row, _) in listed {
        let group = group(row);
        // how many older ones are left
        let left = sizes.get_mut(&group).expect("counted above");
        *left -= 1;
        let place = *places
            .entry((group, *left / MAX_LISTED))
            .or_insert_with(|| {
                result.push(Vec::new());
                result.len() - 1
            });
        result[place].push(*row);
    }
    result
}

/// What copies of one mail have in common (a Message-ID alone is whatever its sender writes).
fn copy_key(m: &MessageRow) -> Option<(String, String, Option<String>, Option<i64>)> {
    Some((
        m.account_id.clone(),
        m.message_id.clone()?,
        m.from_addr.clone(),
        m.sent_at,
    ))
}

async fn rows(pool: &SqlitePool, rows: &[i64]) -> Result<HashMap<i64, MessageRow>> {
    let found = sqlx::query(
        "SELECT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr,
                m.to_addrs, m.cc_addrs, m.subject, m.sent_at, m.flags, m.has_attachments,
                m.rowid, m.is_encrypted, m.reply_to_addrs
           FROM cached_messages m
          WHERE m.rowid IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(rows)?)
    .fetch_all(pool)
    .await?;
    Ok(found
        .iter()
        .map(row_to_message)
        .map(|m| (m.rowid, m))
        .collect())
}

/// Junk, Trash and Drafts: as the server says (`cached_mailboxes.special`, only ever the first two), else by name.
fn is_put_away(special: Option<&str>, mailbox: &str) -> bool {
    matches!(special, Some("junk" | "trash"))
        || matches!(mailbox_kind(mailbox), "junk" | "trash" | "drafts")
}

async fn special(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
    mailbox: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>(
        "SELECT special FROM cached_mailboxes WHERE account_id = ? AND name = ?",
    )
    .bind(account.as_str())
    .bind(mailbox)
    .fetch_optional(pool)
    .await?
    .flatten())
}

/// The mailboxes (account, name) of these mails' accounts whose mails are no part of a conversation shown elsewhere:
/// Junk, Trash and Drafts.
async fn unwanted_mailboxes(
    pool: &SqlitePool,
    messages: &HashMap<i64, MessageRow>,
) -> Result<HashSet<(String, String)>> {
    let accounts: HashSet<&str> = messages.values().map(|m| m.account_id.as_str()).collect();
    let all: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT account_id, name, special FROM cached_mailboxes
          WHERE account_id IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(&accounts)?)
    .fetch_all(pool)
    .await?;
    Ok(all
        .into_iter()
        .filter(|(_, name, special)| is_put_away(special.as_deref(), name))
        .map(|(account, name, _)| (account, name))
        .collect())
}
