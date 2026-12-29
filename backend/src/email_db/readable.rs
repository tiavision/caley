//! The mails an AI agent may read (`agents/mail.rs`), decided in one place and asked for each list and each mail anew.
//!
//! Never, whatever the user has chosen: spam, rejected mail and trash. A mailbox counts as such by what the server says
//! it is for (`cached_mailboxes.special`) and by its name, in the languages mail servers and programs name them in, and
//! so does everything below it. A name merely like it is left out too: the user can rename a folder, but cannot take
//! back what an agent has read. Neither are mails that also lie in such a mailbox, or are marked as spam or deleted,
//! nor encrypted ones.

use anyhow::Result;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::messages_db::{MessageRow, row_to_message};
use super::{MailAccountId, PageCursor};

/// Words that make a mailbox one that is never read, wherever in its name they stand.
const NEVER_PARTS: &[&str] = &[
    // English
    "spam",
    "junk",
    "trash",
    "reject",
    "quarant",
    "deleted",
    "phish",
    "virus",
    "malware",
    "infected",
    "discard",
    // German
    "papierkorb",
    "gelösch",
    "geloesch",
    "abgelehn",
    "abgewies",
    "unerwünscht",
    "unerwuenscht",
    "werbemüll",
    // Dutch, Danish, Norwegian, Swedish, Finnish
    "prullenbak",
    "prullenmand",
    "ongewenst",
    "verwijder",
    "papirkurv",
    "slettet",
    "uønsk",
    "søppel",
    "papperskorg",
    "skräp",
    "borttag",
    "raderad",
    "oönskad",
    "roskakori",
    "roskaposti",
    "poistet",
    // French, Spanish, Portuguese, Italian, Romanian
    "corbeille",
    "indésirable",
    "indesirable",
    "pourriel",
    "supprim",
    "rejeté",
    "papelera",
    "eliminad",
    "basura",
    "no deseado",
    "rechazad",
    "lixeira",
    "lixo",
    "excluíd",
    "excluid",
    "apagad",
    "rejeitad",
    "cestino",
    "eliminat",
    "indesiderat",
    "rifiutat",
    "coș de gunoi",
    "nedorit",
    "șterse",
    // Polish, Czech, Slovak, Hungarian, Turkish
    "kosz",
    "usunięt",
    "śmieci",
    "niechcian",
    "odstraněn",
    "nevyžádan",
    "odstránen",
    "nevyžiadan",
    "lomtár",
    "levélszemét",
    "törölt",
    "çöp",
    "istenmeyen",
    "silinmiş",
    "gereksiz",
    // Russian, Ukrainian, Greek
    "спам",
    "корзин",
    "удал",
    "нежелат",
    "отклон",
    "кошик",
    "видален",
    "небажан",
    "κάδος",
    "ανεπιθύμητ",
    "διαγραμμέν",
    "απορρίμματ",
    // Chinese, Japanese, Korean, Hebrew, Arabic
    "垃圾",
    "已删除",
    "已刪除",
    "廢紙",
    "废纸",
    "病毒",
    "迷惑",
    "ごみ箱",
    "ゴミ箱",
    "削除",
    "스팸",
    "휴지통",
    "정크",
    "지운",
    "דואר זבל",
    "אשפה",
    "פריטים שנמחקו",
    "المهملات",
    "المحذوف",
    "غير المرغوب",
    "مزعج",
];

/// The same, but only as a word of its own.
const NEVER_WORDS: &[&str] = &["bin", "bulk", "refused", "rebut", "koš", "kôš", "çöp"];

/// Whether a mailbox of this name is one no agent ever reads.
fn never_by_name(name: &str) -> bool {
    [name.to_lowercase(), decoded(name).to_lowercase()]
        .iter()
        .any(|name| {
            NEVER_PARTS.iter().any(|part| name.contains(part))
                || name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| NEVER_WORDS.contains(&word))
        })
}

/// A name in the form IMAP servers give it (RFC 3501's modified UTF-7: `Gel&APY-scht`), decoded. What is not in it stays.
fn decoded(name: &str) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD_NO_PAD;
    let mut out = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let Some((coded, then)) = after.split_once('-') else {
            out.push('&');
            rest = after;
            continue;
        };
        rest = then;
        if coded.is_empty() {
            out.push('&');
            continue;
        }
        match STANDARD_NO_PAD.decode(coded.replace(',', "/")) {
            Ok(bytes) => {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
                    .collect();
                out.push_str(&String::from_utf16_lossy(&units));
            }
            Err(_) => out.push_str(coded),
        }
    }
    out.push_str(rest);
    out
}

/// A mailbox's name as a person reads it.
pub fn mailbox_title(name: &str) -> String {
    decoded(name)
}

/// Keeps what the server says a mailbox is for.
pub async fn set_mailbox_special(
    pool: &SqlitePool,
    account_id: &str,
    name: &str,
    special: &str,
) -> Result<()> {
    sqlx::query("UPDATE cached_mailboxes SET special = ? WHERE account_id = ? AND name = ?")
        .bind(special)
        .bind(account_id)
        .bind(name)
        .execute(pool)
        .await?;
    Ok(())
}

/// An account's mailboxes that agents may be allowed to read, and those they never are.
async fn sorted_mailboxes(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
) -> Result<(Vec<String>, Vec<String>)> {
    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT name, delimiter, special FROM cached_mailboxes WHERE account_id = ?",
    )
    .bind(account.as_str())
    .fetch_all(pool)
    .await?;
    let never: Vec<(&str, &str)> = rows
        .iter()
        // (one no sync has described yet is not read, but says nothing about those below it)
        .filter(|(name, _, special)| {
            never_by_name(name) || special.as_deref().is_some_and(|s| !s.is_empty())
        })
        .map(|(name, delimiter, _)| (name.as_str(), delimiter.as_deref().unwrap_or("/")))
        .collect();
    let (mut may, mut not) = (Vec::new(), Vec::new());
    for (name, _, special) in &rows {
        let below = never.iter().any(|(n, delimiter)| {
            name.strip_prefix(n)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(delimiter))
        });
        if special.is_none() || below {
            not.push(name.clone());
        } else {
            may.push(name.clone());
        }
    }
    Ok((may, not))
}

/// What of the user's mail may be read.
pub struct Readable<'a> {
    pub accounts: Vec<MailAccountId<'a>>,
    /// only mail sent since then (Unix time)
    pub since: Option<i64>,
    /// only mail from one of these addresses (lower case)
    pub from: Option<Vec<String>>,
}

/// What is looked for in it.
#[derive(Default)]
pub struct Wanted {
    /// for the text index (`SearchMode::build_fts_query`); empty: everything
    pub fts: String,
    /// part of the sender's address or name
    pub from: Option<String>,
    pub after: Option<i64>,
    /// (not included)
    pub before: Option<i64>,
    pub unread_only: bool,
    /// one row
    pub rowid: Option<i64>,
    pub older_than: Option<PageCursor>,
}

/// The mails that may be read and are wanted, the newest first.
pub async fn readable_messages(
    pool: &SqlitePool,
    readable: &Readable<'_>,
    wanted: &Wanted,
    limit: i64,
) -> Result<Vec<MessageRow>> {
    let mut places = Vec::new();
    for account in &readable.accounts {
        let (may, never) = sorted_mailboxes(pool, *account).await?;
        if !may.is_empty() {
            places.push((*account, may, never));
        }
    }
    if places.is_empty() {
        return Ok(Vec::new());
    }
    let list = |names: &[String]| serde_json::json!(names).to_string();
    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT m.uid, m.account_id, m.mailbox, m.message_id, m.thread_id, m.from_addr, m.to_addrs, m.cc_addrs,
                m.subject, m.sent_at, m.flags, m.has_attachments, m.rowid, m.is_encrypted, m.reply_to_addrs",
    );
    qb.push(if wanted.fts.is_empty() {
        " FROM cached_messages m WHERE "
    } else {
        " FROM messages_fts f JOIN cached_messages m ON m.rowid = f.rowid WHERE "
    });
    if !wanted.fts.is_empty() {
        qb.push("messages_fts MATCH ")
            .push_bind(&wanted.fts)
            .push(" AND ");
    }
    qb.push("(");
    for (i, (account, may, never)) in places.iter().enumerate() {
        if i > 0 {
            qb.push(" OR ");
        }
        qb.push("(m.account_id = ")
            .push_bind(account.as_str())
            .push(" AND m.mailbox IN (SELECT value FROM json_each(")
            .push_bind(list(may))
            .push(
                ")) AND NOT EXISTS (SELECT 1 FROM cached_messages t WHERE t.message_id = m.message_id \
                 AND t.message_id <> '' AND t.account_id = m.account_id \
                 AND t.mailbox IN (SELECT value FROM json_each(",
            )
            .push_bind(list(never))
            .push("))))");
    }
    qb.push(
        ") AND m.is_encrypted = 0 AND NOT EXISTS (SELECT 1 FROM json_each(COALESCE(m.flags, '[]')) \
         WHERE lower(value) IN ('\\deleted', '$junk', 'junk'))",
    );
    if let Some(since) = readable.since.max(wanted.after) {
        qb.push(" AND m.sent_at >= ").push_bind(since);
    }
    if let Some(before) = wanted.before {
        qb.push(" AND m.sent_at < ").push_bind(before);
    }
    if let Some(from) = &readable.from {
        qb.push(
            " AND EXISTS (SELECT 1 FROM message_addresses a WHERE a.account_id = m.account_id \
             AND a.mailbox = m.mailbox AND a.uid = m.uid AND a.field = 'from' \
             AND lower(a.addr) IN (SELECT value FROM json_each(",
        )
        .push_bind(list(from))
        .push(")))");
    }
    if let Some(from) = &wanted.from {
        qb.push(" AND instr(lower(COALESCE(m.from_addr, '')), ")
            .push_bind(from.to_lowercase())
            .push(") > 0");
    }
    if wanted.unread_only {
        qb.push(" AND m.is_unread = 1");
    }
    if let Some(rowid) = wanted.rowid {
        qb.push(" AND m.rowid = ").push_bind(rowid);
    }
    if let Some(PageCursor { sent_at, rowid }) = wanted.older_than {
        let at = sent_at.unwrap_or(i64::MIN);
        qb.push(" AND (COALESCE(m.sent_at, ")
            .push_bind(i64::MIN)
            .push("), m.rowid) < (")
            .push_bind(at)
            .push(", ")
            .push_bind(rowid)
            .push(")");
    }
    qb.push(" ORDER BY m.sent_at DESC, m.rowid DESC LIMIT ")
        .push_bind(limit);
    let rows = qb.build().fetch_all(pool).await?;
    Ok(rows.iter().map(row_to_message).collect())
}

/// The folders of an account that may be read, by their names.
pub async fn readable_mailboxes(
    pool: &SqlitePool,
    account: MailAccountId<'_>,
) -> Result<Vec<String>> {
    Ok(sorted_mailboxes(pool, account).await?.0)
}

/// The addresses of all the user's contacts, in lower case.
pub async fn contact_addresses(pool: &SqlitePool, user_id: &str) -> Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT c.emails FROM cached_contacts c JOIN caldav_accounts a ON a.account_id = c.account_id
         WHERE a.user_id = ?",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .flat_map(|r| crate::email::sender::contact_emails(&r.get::<String, _>(0)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spam_rejects_and_trash_are_told_by_their_names() {
        for name in [
            "Junk",
            "INBOX.Spam",
            "Junk E-Mail",
            "[Gmail]/Spam",
            "Rejects",
            "INBOX/Rejected",
            "Quarantine",
            "Trash",
            "[Google Mail]/Bin",
            "Deleted Items",
            "INBOX.Trash.2024",
            "Spam Rules",
            "Papierkorb",
            "Gel&APY-schte Elemente",
            "Gelöschte Objekte",
            "Abgelehnt",
            "Bulk Mail",
            "&BCEEPwQwBDw-",
            "Corbeille",
            "TRASH",
        ] {
            assert!(never_by_name(name), "{name}");
        }
        for name in [
            "INBOX",
            "Sent",
            "Drafts",
            "Archive",
            "Cabinet",
            "Robin",
            "R&-D",
            "R&D",
            "Entw&APw-rfe",
            "Work.Projects",
            "a & b",
            "&&&",
            "&!!!-",
        ] {
            assert!(!never_by_name(name), "{name}");
        }
        assert_eq!(decoded("R&-D &APw-ber &x"), "R&D über &x");
    }
}
