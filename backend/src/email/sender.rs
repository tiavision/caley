//! What the user's own data says of a message's sender, for the reader's phishing hints (`Message.sender`, GET
//! /email/message): whether the address is known (the user's own, a contact's, one the user wrote to, one mail came
//! from before), whether the display name is a contact's or the user's own on a foreign address, whether the domain
//! looks like one the user trusts, and what the account's own mail server says of the message
//! (`Authentication-Results`, RFC 8601, from the authserv-ids configured on the account). Only the user's own
//! identities, accounts, contacts and cached mail are read: no network, no lists of brands.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Query, State},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use unicode_normalization::UnicodeNormalization;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::email_db;
use crate::oidc::{AppState, CurrentUser};

// ── API types ─────────────────────────────────────────────────────────────────

/// What the user's own data says of a message's sender (`from_address`): from the user's identities, mail accounts,
/// contacts and cached mail only.
#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct SenderFacts {
    /// how the user knows the address, the strongest that applies: `self` one of the user's own addresses (an
    /// identity's, a mail account's user name); `contact` an address of a contact; `written` the user wrote to it (a
    /// To/Cc recipient of a cached message from one of the user's addresses, not in Drafts, or in a Sent mailbox);
    /// `received` another cached message is from it (not this one or a copy of it; Junk and Trash not counted);
    /// `new` none of these
    pub known: Known,
    /// the From display name is the name of one of the user's contacts or own identities, on an address that is not
    /// theirs. Only when `known` is `received` or `new`
    #[schema(required)]
    pub impersonates: Option<Impersonation>,
    /// a domain the user trusts (of the user's own addresses, of contacts' addresses, of addresses the user wrote
    /// to) that the sender's domain looks like but is not: the same after folding lookalike characters (`paypa1`,
    /// Cyrillic `а`, `rn` for `m`), or one character inserted, removed, replaced or two swapped in a label long
    /// enough to tell (`gooogle.com`, `example.co` for `example.com`); never a subdomain of it. ASCII (punycode)
    /// form. Only when `known` is `received` or `new`
    #[schema(required)]
    pub resembles: Option<String>,
    /// what the account's own mail server says of the message (its `Authentication-Results`); null when the account
    /// has no `authserv_id`, or the message has no field with one of them
    #[schema(required)]
    pub auth: Option<SenderAuth>,
}

/// How the user knows a sender's address.
#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Known {
    /// one of the user's own addresses: an identity's, or a mail account's user name
    #[serde(rename = "self")]
    Own,
    /// an address of one of the user's contacts
    Contact,
    /// the user has written to it: a recipient (To, Cc) of a cached message in one of the user's Sent mailboxes
    /// (a From elsewhere is whatever its sender wrote)
    Written,
    /// another cached message is from it (not this message or a copy of it; Junk and Trash not counted)
    Received,
    /// none of these: the first message from this address
    New,
}

/// Whose name a sender uses.
#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct Impersonation {
    /// the name as the user has it (the contact's full name, the identity's name)
    pub name: String,
    /// the name is one of the user's own identities' (else a contact's)
    pub own: bool,
    /// up to 3 of the addresses the name is known under
    pub addresses: Vec<String>,
}

/// The account's own mail server's verdict on a message.
#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct SenderAuth {
    /// `pass`: DMARC passed for the From address's domain (or a parent of it), or, without a DMARC pass or failure,
    /// a DKIM signature of it passed; `fail`: DMARC failed; `none`: the server checked the message but proves
    /// neither (no DMARC record, SPF only, a signature of another domain)
    pub result: AuthResult,
    /// `pass`: the domain the server authenticated (DMARC's `header.from`, or the DKIM signer `header.d`): the From
    /// address's domain or a parent domain of it. Null otherwise
    #[schema(required)]
    pub domain: Option<String>,
}

/// What the server's `Authentication-Results` prove of the From address.
#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthResult {
    /// DMARC passed for the From address's domain (or a parent of it); without a DMARC pass or failure, a DKIM
    /// signature of that domain passed
    Pass,
    /// DMARC failed: the From address's domain did not send it
    Fail,
    /// the server checked the message but proves neither (no DMARC record and no DKIM signature of the From
    /// domain, SPF only, a signature of another domain)
    #[serde(rename = "none")]
    Unproven,
}

// ── The facts ─────────────────────────────────────────────────────────────────

/// The facts on `address`, the message's From address (`imap_client::single_sender_mailbox`), with its display
/// `name`; `head` is the start of the message's source (its header section). None on a database error (logged).
pub(crate) async fn sender_facts(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    msg: &email_db::MessageRow,
    address: &str,
    name: Option<&str>,
    head: &[u8],
) -> Option<SenderFacts> {
    let auth = account.authserv_id.as_deref().and_then(|ids| {
        let ids: Vec<&str> = ids.split_whitespace().collect();
        auth_verdict(head, &ids, address.rsplit_once('@')?.1)
    });
    match facts(state, user_id, msg, address, name).await {
        Ok((known, impersonates, resembles)) => Some(SenderFacts {
            known,
            impersonates,
            resembles,
            auth,
        }),
        Err(e) => {
            eprintln!("[email] sender facts: {e}");
            None
        }
    }
}

async fn facts(
    state: &AppState,
    user_id: &str,
    msg: &email_db::MessageRow,
    address: &str,
    name: Option<&str>,
) -> anyhow::Result<(Known, Option<Impersonation>, Option<String>)> {
    let book = Book::load(&state.db, user_id, &state.encryption_key).await?;
    let known = if book.own.contains(address) {
        Known::Own
    } else if book.contact_addrs.contains(address) {
        Known::Contact
    } else if written_to(&state.db, user_id, address).await? {
        Known::Written
    } else if received_from(&state.db, user_id, address, msg).await? {
        Known::Received
    } else {
        Known::New
    };
    if !matches!(known, Known::Received | Known::New) {
        return Ok((known, None, None));
    }
    let impersonates = name.and_then(|name| impersonation(&book, name));
    let resembles = match address.rsplit_once('@').and_then(|(_, d)| ascii_domain(d)) {
        Some(domain) => {
            let mut trusted = book.domains();
            trusted.extend(written_domains(&state.db, user_id).await?);
            resembles(&domain, &trusted)
        }
        None => None,
    };
    Ok((known, impersonates, resembles))
}

/// The user's own addresses and names and the contacts', lowercased.
#[derive(Default)]
struct Book {
    own: HashSet<String>,
    /// (normalized name, name, address) of each identity
    own_names: Vec<(String, String, String)>,
    contact_addrs: HashSet<String>,
    /// (normalized full name, full name, addresses) of each contact
    contacts: Vec<(String, String, Vec<String>)>,
}

/// At most this many contacts are read.
const MAX_CONTACTS: i64 = 20_000;

impl Book {
    async fn load(db: &SqlitePool, user_id: &str, key: &[u8; 32]) -> anyhow::Result<Book> {
        let mut book = Book::default();
        for identity in email_db::list_identities(db, user_id).await? {
            let email = identity.email.trim().to_lowercase();
            if email.contains('@') {
                book.own.insert(email.clone());
                book.own_names
                    .push((normalize_name(&identity.name), identity.name, email));
            }
        }
        for account in email_db::list_accounts(db, user_id, key).await? {
            let username = account.username.trim().to_lowercase();
            if username.contains('@') {
                book.own.insert(username);
            }
        }
        let rows = sqlx::query(
            "SELECT c.fn_name, c.emails FROM cached_contacts c
               JOIN caldav_accounts ca ON ca.account_id = c.account_id
              WHERE ca.user_id = ? LIMIT ?",
        )
        .bind(user_id)
        .bind(MAX_CONTACTS)
        .fetch_all(db)
        .await?;
        for row in rows {
            let name: String = row.get(0);
            let emails = contact_emails(&row.get::<String, _>(1));
            book.contact_addrs.extend(emails.iter().cloned());
            book.contacts.push((normalize_name(&name), name, emails));
        }
        Ok(book)
    }

    /// The domains of the user's own and the contacts' addresses (ASCII form), sorted.
    fn domains(&self) -> Vec<String> {
        let mut domains: Vec<String> = self
            .own
            .iter()
            .chain(self.contact_addrs.iter())
            .filter_map(|a| ascii_domain(a.rsplit_once('@')?.1))
            .collect();
        domains.sort_unstable();
        domains.dedup();
        domains
    }
}

/// A contact's addresses (`cached_contacts.emails`: `[{ value, type_label }]`, or plain strings), lowercased.
pub(crate) fn contact_emails(json: &str) -> Vec<String> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.get("value").unwrap_or(item).as_str())
        .map(|e| e.trim().to_lowercase())
        .filter(|e| e.contains('@'))
        .collect()
}

/// The user's Sent mailboxes (account id, name): a JMAP mailbox by its role, others by name
/// (`email_db::mailbox_kind`). Only the user's own mail is there; a From in any other mailbox is whatever its sender
/// wrote (an attacker's mail "from" the user to the attacker's address must not make that address one the user
/// wrote to).
async fn sent_mailboxes(
    db: &SqlitePool,
    user_id: &str,
) -> anyhow::Result<HashSet<(String, String)>> {
    let rows = sqlx::query(
        "SELECT m.account_id, m.name, j.mailbox_id IS NOT NULL, j.role
           FROM cached_mailboxes m
           JOIN imap_accounts a ON a.account_id = m.account_id
           LEFT JOIN jmap_mailboxes j ON j.account_id = m.account_id AND j.name = m.name
          WHERE a.user_id = ?",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|row| {
            let name: String = row.get(1);
            if row.get::<bool, _>(2) {
                row.get::<Option<String>, _>(3).as_deref() == Some("sent")
            } else {
                email_db::mailbox_kind(&name) == "sent"
            }
        })
        .map(|row| (row.get(0), row.get(1)))
        .collect())
}

/// The addresses to offer for what is being typed (`email_db::suggest_addrs`).
pub(super) async fn suggested(
    db: &SqlitePool,
    user_id: &str,
    query: &str,
    limit: i64,
) -> anyhow::Result<Vec<String>> {
    let sent: Vec<(String, String)> = sent_mailboxes(db, user_id).await?.into_iter().collect();
    email_db::suggest_addrs(db, user_id, query, &sent, limit).await
}

/// Whether the user has written to `address`: it is a recipient (To, Cc) of a cached message in one of the user's
/// Sent mailboxes (`sent_mailboxes`).
async fn written_to(db: &SqlitePool, user_id: &str, address: &str) -> anyhow::Result<bool> {
    let sent = sent_mailboxes(db, user_id).await?;
    if sent.is_empty() {
        return Ok(false);
    }
    let rows = sqlx::query(
        "SELECT DISTINCT r.account_id, r.mailbox
           FROM message_addresses r
           JOIN imap_accounts a ON a.account_id = r.account_id
          WHERE a.user_id = ? AND r.addr = ? AND r.field IN ('to', 'cc')",
    )
    .bind(user_id)
    .bind(address)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .any(|row| sent.contains(&(row.get(0), row.get(1)))))
}

/// Whether another cached message of the user's is from `address`: not `msg` or a copy of it (the same
/// Message-ID, From and Date), and not in Junk or Trash (by name, `email_db::shows_unread_by_default`).
async fn received_from(
    db: &SqlitePool,
    user_id: &str,
    address: &str,
    msg: &email_db::MessageRow,
) -> anyhow::Result<bool> {
    let rows = sqlx::query(
        "SELECT m.mailbox
           FROM message_addresses f
           JOIN imap_accounts a ON a.account_id = f.account_id
           JOIN cached_messages m ON m.account_id = f.account_id AND m.mailbox = f.mailbox AND m.uid = f.uid
          WHERE a.user_id = ? AND f.addr = ? AND f.field = 'from'
            AND NOT (m.account_id = ? AND m.mailbox = ? AND m.uid = ?)
            AND NOT (? IS NOT NULL AND m.message_id IS ? AND m.from_addr IS ? AND m.sent_at IS ?)
          GROUP BY m.account_id, m.mailbox",
    )
    .bind(user_id)
    .bind(address)
    .bind(&msg.account_id)
    .bind(&msg.mailbox)
    .bind(msg.uid)
    .bind(&msg.message_id)
    .bind(&msg.message_id)
    .bind(&msg.from_addr)
    .bind(msg.sent_at)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .any(|row| email_db::shows_unread_by_default(&row.get::<String, _>(0))))
}

/// The domains the user wrote to most (recipients of the 2,000 last cached messages in the user's Sent mailboxes,
/// `sent_mailboxes`), at most 300, most first.
async fn written_domains(db: &SqlitePool, user_id: &str) -> anyhow::Result<Vec<String>> {
    let sent = sent_mailboxes(db, user_id).await?;
    if sent.is_empty() {
        return Ok(Vec::new());
    }
    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT substr(r.addr, instr(r.addr, '@') + 1) AS domain, COUNT(*) AS n
           FROM (SELECT m.account_id, m.mailbox, m.uid
                   FROM cached_messages m
                  WHERE (m.account_id, m.mailbox) IN (VALUES ",
    );
    let mut list = qb.separated(", ");
    for (account_id, mailbox) in &sent {
        list.push("(")
            .push_bind_unseparated(account_id.as_str())
            .push_unseparated(", ")
            .push_bind_unseparated(mailbox.as_str())
            .push_unseparated(")");
    }
    qb.push(
        ") ORDER BY m.rowid DESC LIMIT 2000) s
           JOIN message_addresses r ON r.account_id = s.account_id AND r.mailbox = s.mailbox AND r.uid = s.uid
          WHERE r.field IN ('to', 'cc') AND instr(r.addr, '@') > 0
          GROUP BY domain ORDER BY n DESC LIMIT 300",
    );
    let rows = qb.build().fetch_all(db).await?;
    Ok(rows
        .iter()
        .filter_map(|row| ascii_domain(&row.get::<String, _>(0)))
        .collect())
}

// ── Names ─────────────────────────────────────────────────────────────────────

/// A name as compared: without hidden characters (`display_text`) and joiners, NFKC, lowercase, lookalike letters
/// and accents folded ([`fold_char`]), quotes dropped, other punctuation (but `@ . - _ +`) and runs of whitespace
/// as one space.
pub(crate) fn normalize_name(name: &str) -> String {
    let cleaned = crate::display_text::clean(name);
    let mut out = String::with_capacity(cleaned.len());
    let mut space = true;
    for c in cleaned
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}'))
        .nfkc()
        .flat_map(char::to_lowercase)
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .map(fold_char)
    {
        if matches!(
            c,
            '"' | '\''
                | '`'
                | '\u{2018}'
                | '\u{2019}'
                | '\u{201c}'
                | '\u{201d}'
                | '\u{ab}'
                | '\u{bb}'
        ) {
            continue;
        }
        if c.is_alphanumeric() || "@.-_+".contains(c) {
            out.push(c);
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}')
}

/// Two-word names too generic to be anyone's (normalized).
const GENERIC_NAMES: &[&str] = &[
    "customer service",
    "customer support",
    "customer care",
    "it support",
    "tech support",
    "technical support",
    "help desk",
    "support team",
    "the team",
    "no reply",
    "do not reply",
    "mail delivery",
    "mail delivery system",
    "mail delivery subsystem",
    "accounts payable",
    "accounts receivable",
    "human resources",
    "hr team",
    "sales team",
    "security team",
    "billing department",
];

/// Whether a normalized name is particular enough to be someone's: at least two words with a letter, at least 5
/// letters, and not a generic one ([`GENERIC_NAMES`]); a single word only in a script written without spaces
/// (Chinese, Japanese, Korean, Thai) with at least 2 letters. A contact named "Info" or "Alice" never matches.
fn distinctive(normalized: &str) -> bool {
    if normalized.contains('@') || GENERIC_NAMES.contains(&normalized) {
        return false;
    }
    let letters = normalized.chars().filter(|c| c.is_alphabetic()).count();
    let words = normalized
        .split(' ')
        .filter(|w| w.chars().any(char::is_alphabetic))
        .count();
    let unspaced = normalized.chars().any(|c| {
        matches!(c, '\u{e00}'..='\u{e7f}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
    });
    (words >= 2 && letters >= 5) || (unspaced && letters >= 2)
}

/// Whose name the display `name` is (the sender's address is neither the user's own nor a contact's): an
/// identity's or a contact's name ([`distinctive`] only), or an own or contact address written as the name.
fn impersonation(book: &Book, name: &str) -> Option<Impersonation> {
    let normalized = normalize_name(name);
    if normalized.contains('@') && !normalized.contains(' ') {
        // "alice@acme.example" <someone@else.example>
        if let Some((name, _, _)) = book.own_names.iter().find(|(_, _, a)| *a == normalized) {
            return Some(Impersonation {
                name: name.clone(),
                own: true,
                addresses: vec![normalized],
            });
        }
        if book.own.contains(&normalized) {
            return Some(Impersonation {
                name: normalized.clone(),
                own: true,
                addresses: vec![normalized],
            });
        }
        let (_, name, emails) = book
            .contacts
            .iter()
            .find(|(_, _, emails)| emails.contains(&normalized))?;
        let mut addresses = vec![normalized.clone()];
        addresses.extend(emails.iter().filter(|e| **e != normalized).cloned());
        addresses.truncate(3);
        return Some(Impersonation {
            name: if name.trim().is_empty() {
                normalized
            } else {
                name.clone()
            },
            own: false,
            addresses,
        });
    }
    if !distinctive(&normalized) {
        return None;
    }
    let own: Vec<&(String, String, String)> = book
        .own_names
        .iter()
        .filter(|(n, _, _)| *n == normalized)
        .collect();
    if let Some((_, name, _)) = own.first() {
        return Some(Impersonation {
            name: name.clone(),
            own: true,
            addresses: unique(own.iter().map(|(_, _, a)| a.clone())),
        });
    }
    let contacts: Vec<&(String, String, Vec<String>)> = book
        .contacts
        .iter()
        .filter(|(n, _, emails)| *n == normalized && !emails.is_empty())
        .collect();
    let (_, name, _) = contacts.first()?;
    Some(Impersonation {
        name: name.clone(),
        own: false,
        addresses: unique(contacts.iter().flat_map(|(_, _, e)| e.iter().cloned())),
    })
}

/// The first 3 distinct values.
fn unique(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in values {
        if !out.contains(&v) {
            out.push(v);
            if out.len() == 3 {
                break;
            }
        }
    }
    out
}

// ── Domains ───────────────────────────────────────────────────────────────────

/// A lowercase letter that looks like a Latin one (Cyrillic, Greek, Armenian, Latin variants), as that one; digits
/// that pass for letters (`0`, `1`, `5`) as those.
fn fold_char(c: char) -> char {
    match c {
        // Cyrillic
        'а' => 'a',
        'ԁ' => 'd',
        'е' | 'ё' | 'є' => 'e',
        'ɡ' | 'ց' => 'g',
        'һ' | 'հ' => 'h',
        'і' | 'ї' | 'ı' | 'ɩ' | 'ι' => 'i',
        'ӏ' | 'ℓ' | 'ǀ' | '1' => 'l',
        'ј' => 'j',
        'к' | 'κ' => 'k',
        'о' | 'ο' | 'օ' | '0' => 'o',
        'р' | 'ρ' => 'p',
        'ԛ' => 'q',
        'ѕ' | '5' => 's',
        'с' | 'ϲ' => 'c',
        'у' | 'ү' | 'γ' => 'y',
        'х' | 'χ' => 'x',
        'ԝ' | 'ω' => 'w',
        // Greek, Armenian
        'α' => 'a',
        'ν' => 'v',
        'υ' | 'ս' => 'u',
        'ո' => 'n',
        'τ' => 't',
        _ => c,
    }
}

/// A domain's ASCII form (IDNA, punycode labels), lowercase, without a trailing dot. None for an invalid one.
pub(crate) fn ascii_domain(domain: &str) -> Option<String> {
    let domain = domain.trim().trim_end_matches('.');
    if domain.is_empty() || domain.len() > 253 {
        return None;
    }
    let ascii = idna::domain_to_ascii(domain).ok()?.to_ascii_lowercase();
    (!ascii.is_empty() && ascii.contains('.') && !ascii.contains("..")).then_some(ascii)
}

/// What a domain looks like: its Unicode form, accents dropped, lookalike letters and digits folded
/// ([`fold_char`]), `rn` read as `m` and `vv` as `w`.
pub(crate) fn skeleton(ascii: &str) -> String {
    let (unicode, _) = idna::domain_to_unicode(ascii);
    let folded: String = unicode
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(fold_char)
        .collect();
    folded.replace("rn", "m").replace("vv", "w")
}

/// Whether `a` and `b` are one edit apart: a character inserted, removed or replaced, or two neighbours swapped.
fn one_edit(a: &[char], b: &[char]) -> bool {
    if a == b {
        return false;
    }
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let i = long
        .iter()
        .zip(short.iter())
        .position(|(x, y)| x != y)
        .unwrap_or(short.len());
    match long.len() - short.len() {
        0 => {
            long[i + 1..] == short[i + 1..]
                || (i + 1 < long.len()
                    && long[i] == short[i + 1]
                    && long[i + 1] == short[i]
                    && long[i + 2..] == short[i + 2..])
        }
        1 => long[i + 1..] == short[i..],
        _ => false,
    }
}

/// A label this long at least may differ by one edit from a trusted one and count as a lookalike (`aol` and `aon`
/// are two names).
const MIN_EDITED_LABEL: usize = 5;

/// Whether the sender's domain `d` looks like the trusted domain `t` (both ASCII, lowercase) without being it or a
/// subdomain of it (or `t` of `d`): the same skeleton (or the skeleton of a subdomain of `t`); or, in the last labels
/// as many as `t` has, one label one edit apart: a label of at least [`MIN_EDITED_LABEL`] characters, or the
/// top-level domain (an insertion, removal or swap, or a replacement between names of 3 letters or more, not
/// between two country codes) after a label of at least that length.
pub(crate) fn confusable(d: &str, t: &str) -> bool {
    if d == t || d.ends_with(&format!(".{t}")) || t.ends_with(&format!(".{d}")) {
        return false;
    }
    let (sd, st) = (skeleton(d), skeleton(t));
    if st.len() >= 4 && st.contains('.') && (sd == st || sd.ends_with(&format!(".{st}"))) {
        return true;
    }
    let dl: Vec<Vec<char>> = sd.split('.').map(|l| l.chars().collect()).collect();
    let tl: Vec<Vec<char>> = st.split('.').map(|l| l.chars().collect()).collect();
    let k = tl.len();
    if k < 2 || dl.len() < k {
        return false;
    }
    let dl = &dl[dl.len() - k..];
    let differing: Vec<usize> = (0..k).filter(|&i| dl[i] != tl[i]).collect();
    let [i] = differing[..] else {
        return false;
    };
    let (a, b) = (&dl[i], &tl[i]);
    if !one_edit(a, b) {
        return false;
    }
    if i == k - 1 {
        // the top-level domain, after a long enough name: not one country code for another
        tl[k - 2].len() >= MIN_EDITED_LABEL && !(a.len() == 2 && b.len() == 2)
    } else {
        a.len().min(b.len()) >= MIN_EDITED_LABEL
    }
}

/// The first of the `trusted` domains the sender's domain looks like ([`confusable`]); None when it is one of them.
fn resembles(domain: &str, trusted: &[String]) -> Option<String> {
    if trusted.iter().any(|t| t == domain) {
        return None;
    }
    trusted.iter().find(|t| confusable(domain, t)).cloned()
}

// ── Authentication-Results ────────────────────────────────────────────────────

/// At most this many `Authentication-Results` fields are read, each at most this long (longer ones are left out).
const MAX_AR_FIELDS: usize = 50;
const MAX_AR_LEN: usize = 16 * 1024;

/// The values of the header section's `Authentication-Results` fields, topmost first, unfolded, each with the
/// number of `Received` fields above it (its hop: a server writes its fields together, around its own `Received`).
/// None when the section does not end within `head`.
fn ar_fields(head: &[u8]) -> Option<Vec<(usize, String)>> {
    let mut fields = Vec::new();
    let mut received = 0;
    let mut current: Option<(usize, Vec<u8>)> = None;
    let mut ended = false;
    for line in head.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            ended = true;
            break;
        }
        if matches!(line[0], b' ' | b'\t') {
            if let Some((_, value)) = current.as_mut() {
                if value.len() + line.len() <= MAX_AR_LEN {
                    value.extend_from_slice(line);
                } else {
                    value.clear();
                    value.push(0); // too long: no result
                }
            }
            continue;
        }
        if let Some(value) = current.take() {
            fields.push(value);
        }
        if fields.len() >= MAX_AR_FIELDS {
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = line[..colon].trim_ascii_end();
        if name.eq_ignore_ascii_case(b"authentication-results") {
            current = Some((received, line[colon + 1..].to_vec()));
        } else if name.eq_ignore_ascii_case(b"received") {
            received += 1;
        }
    }
    if !ended {
        return None;
    }
    Some(
        fields
            .into_iter()
            .filter(|(_, v)| !v.contains(&0))
            .map(|(hop, v)| (hop, String::from_utf8_lossy(&v).into_owned()))
            .collect(),
    )
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Quoted(String),
    Equals,
    Semicolon,
}

/// The tokens of a field value: words, quoted strings, `=` and `;`; comments (nested) and whitespace dropped. None
/// for an unterminated quoted string or comment.
fn tokens(value: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {}
            ';' => out.push(Token::Semicolon),
            '=' => out.push(Token::Equals),
            '(' => {
                let mut depth = 1;
                while depth > 0 {
                    match chars.next()? {
                        '\\' => {
                            chars.next()?;
                        }
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                }
            }
            ')' => return None,
            '"' => {
                let mut s = String::new();
                loop {
                    match chars.next()? {
                        '\\' => s.push(chars.next()?),
                        '"' => break,
                        c => s.push(c),
                    }
                }
                out.push(Token::Quoted(s));
            }
            c => {
                let mut s = String::from(c);
                while let Some(&n) = chars.peek() {
                    if matches!(n, ' ' | '\t' | '\r' | '\n' | ';' | '=' | '(' | ')' | '"') {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                out.push(Token::Word(s));
            }
        }
    }
    Some(out)
}

/// A parsed `Authentication-Results` field.
#[derive(Debug, PartialEq)]
struct ArField {
    authserv_id: String,
    results: Vec<ResInfo>,
}

/// One method's result: `method=result` and its properties (`ptype.property` lowercase → value).
#[derive(Debug, PartialEq)]
struct ResInfo {
    method: String,
    result: String,
    props: Vec<(String, String)>,
}

impl ResInfo {
    fn prop(&self, name: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Parses a field value (RFC 8601 §2.2): the authserv-id (a token or quoted string, then an optional version), then
/// `; none` or `;`-separated results. None for a field without an authserv-id (its first part a result, as
/// Microsoft 365 writes them) or a malformed one; a result that is not `method=result` is left out.
fn parse_ar(value: &str) -> Option<ArField> {
    let tokens = tokens(value)?;
    let mut parts = tokens.split(|t| *t == Token::Semicolon);
    let authserv_id = match parts.next()? {
        [Token::Word(id)] | [Token::Quoted(id)] => id.clone(),
        [Token::Word(id) | Token::Quoted(id), Token::Word(version)]
            if version.bytes().all(|b| b.is_ascii_digit()) =>
        {
            id.clone()
        }
        _ => return None,
    };
    if authserv_id.is_empty() {
        return None;
    }
    let mut results = Vec::new();
    for part in parts {
        let [
            Token::Word(method),
            Token::Equals,
            Token::Word(result),
            rest @ ..,
        ] = part
        else {
            continue;
        };
        let method = method
            .split('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        // `reason=…` and `ptype.property=value`; anything else (a stray token) is skipped
        let mut props = Vec::new();
        let mut rest = rest;
        while !rest.is_empty() {
            if let [
                Token::Word(key),
                Token::Equals,
                Token::Word(v) | Token::Quoted(v),
                tail @ ..,
            ] = rest
            {
                props.push((key.to_ascii_lowercase(), v.clone()));
                rest = tail;
            } else {
                rest = &rest[1..];
            }
        }
        results.push(ResInfo {
            method,
            result: result.to_ascii_lowercase(),
            props,
        });
    }
    Some(ArField {
        authserv_id,
        results,
    })
}

/// Whether `domain` is `of` or a subdomain of it (both ASCII lowercase; `of` has a dot).
fn aligned(domain: &str, of: &str) -> bool {
    of.contains('.') && (domain == of || domain.ends_with(&format!(".{of}")))
}

/// The verdict of the account's own server (`ids`, its authserv-ids) on a message from `from_domain`: the fields
/// with another authserv-id are ignored. Each hop prepends its fields, so the receiving server's are on top, and a
/// field further down with the same id may be the sender's own, also right below the server's (Gmail writes its
/// field under its `Received`). So a pass is read from the topmost trusted field alone (a method it does not report
/// is not looked up further down), and a failure from any trusted field of its hop (no `Received` between: one
/// server's milters may each write a field; a forged failure only hurts the forger). `fail` when DMARC failed (or
/// `reject`/`quarantine`; `temperror`/`permerror` are no failure); `pass` when DMARC passed for the From domain (or
/// a parent of it) or, without a DMARC pass or failure, a DKIM signature of it passed (`header.d`, else the domain
/// of `header.i`); `none` otherwise. None when no field is the server's, or the section does not end in `head`.
pub(crate) fn auth_verdict(head: &[u8], ids: &[&str], from_domain: &str) -> Option<SenderAuth> {
    let from_domain = ascii_domain(from_domain)?;
    let mut hop = None;
    let trusted: Vec<ArField> = ar_fields(head)?
        .iter()
        .filter_map(|(h, v)| Some((*h, parse_ar(v)?)))
        .filter(|(_, f)| ids.iter().any(|id| id.eq_ignore_ascii_case(&f.authserv_id)))
        .filter(|(h, _)| *hop.get_or_insert(*h) == *h)
        .map(|(_, f)| f)
        .collect();
    if trusted.is_empty() {
        return None;
    }
    let top = &trusted[0];
    let of_method = |method: &str| -> Vec<&ResInfo> {
        top.results.iter().filter(|r| r.method == method).collect()
    };
    let dmarc = of_method("dmarc");
    if trusted.iter().flat_map(|f| &f.results).any(|r| {
        r.method == "dmarc" && matches!(r.result.as_str(), "fail" | "reject" | "quarantine")
    }) {
        return Some(SenderAuth {
            result: AuthResult::Fail,
            domain: None,
        });
    }
    let pass = |domain: Option<String>| {
        domain.map(|domain| SenderAuth {
            result: AuthResult::Pass,
            domain: Some(domain),
        })
    };
    let dmarc_pass = dmarc
        .iter()
        .filter(|r| r.result == "pass")
        .filter_map(|r| ascii_domain(r.prop("header.from")?))
        .find(|d| aligned(&from_domain, d));
    if let Some(verdict) = pass(dmarc_pass) {
        return Some(verdict);
    }
    let dkim_pass = of_method("dkim")
        .iter()
        .filter(|r| r.result == "pass")
        .filter_map(|r| {
            let d = r
                .prop("header.d")
                .or_else(|| r.prop("header.i")?.rsplit_once('@').map(|(_, d)| d))?;
            ascii_domain(d)
        })
        .find(|d| aligned(&from_domain, d));
    pass(dkim_pass).or(Some(SenderAuth {
        result: AuthResult::Unproven,
        domain: None,
    }))
}

/// The topmost authserv-id of a header section (of its fields that have one).
fn top_authserv_id(head: &[u8]) -> Option<String> {
    ar_fields(head)?
        .iter()
        .find_map(|(_, v)| parse_ar(v))
        .map(|f| f.authserv_id)
}

/// The authserv-ids as stored: the words of `input` (split on whitespace and commas), each at most 255 characters
/// of visible ASCII, at most 20, distinct (ASCII case-insensitively), joined by spaces. None for none.
pub(crate) fn normalize_authserv_ids(input: &str) -> Option<String> {
    let mut ids: Vec<&str> = Vec::new();
    for id in input.split(|c: char| c.is_whitespace() || c == ',') {
        if id.is_empty()
            || id.len() > 255
            || !id
                .bytes()
                .all(|b| b.is_ascii_graphic() && !b"();\"".contains(&b))
            || ids.iter().any(|i| i.eq_ignore_ascii_case(id))
        {
            continue;
        }
        ids.push(id);
        if ids.len() == 20 {
            break;
        }
    }
    (!ids.is_empty()).then(|| ids.join(" "))
}

// ── Suggesting the authserv-id ────────────────────────────────────────────────

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuthservQuery {
    pub account_id: String,
}

/// An authserv-id seen on the account's recent inbox messages.
#[derive(Serialize, ToSchema)]
pub struct AuthservCount {
    pub authserv_id: String,
    /// of how many of the messages read it is the topmost
    pub count: usize,
}

/// The authserv-ids on the account's recent inbox messages, most frequent first.
#[derive(Serialize, ToSchema)]
pub struct AuthservSuggestions {
    pub ids: Vec<AuthservCount>,
    /// how many messages were read (those with a cached source, of the newest 50 in INBOX)
    pub messages: usize,
}

/// The authserv-ids the account's own mail server may write: of each of the newest 50 cached messages in INBOX,
/// the authserv-id of its topmost `Authentication-Results` field that has one, counted (ASCII case-insensitively),
/// most frequent first. What `authserv_id` of the account may be set to (POST /email/account).
#[utoipa::path(
    get,
    path = "/email/account/authserv",
    params(AuthservQuery),
    responses(
        (status = 200, body = AuthservSuggestions),
        (status = 404, description = "no such account (plain text)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn suggest_authserv(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<AuthservQuery>,
) -> Response {
    let account = match super::owned_account(&state, &user.user_id, &q.account_id).await {
        Ok(account) => account,
        Err(response) => return response,
    };
    let uids = match email_db::recent_uids(&state.db, account.id(), "INBOX", 50).await {
        Ok(uids) => uids,
        Err(e) => {
            eprintln!("[email] suggest_authserv error: {e}");
            return (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "database error",
            )
                .into_response();
        }
    };
    let mut messages = 0;
    // lowercased id → (as first seen, count, first position)
    let mut counts: HashMap<String, (String, usize, usize)> = HashMap::new();
    for uid in uids {
        let Some(head) =
            super::messages::load_eml_head(&state.data_dir, account.id(), "INBOX", uid).await
        else {
            continue;
        };
        messages += 1;
        if let Some(id) = top_authserv_id(&head) {
            let next = counts.len();
            counts
                .entry(id.to_ascii_lowercase())
                .or_insert((id, 0, next))
                .1 += 1;
        }
    }
    let mut ids: Vec<(String, usize, usize)> = counts.into_values().collect();
    ids.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    Json(AuthservSuggestions {
        ids: ids
            .into_iter()
            .map(|(authserv_id, count, _)| AuthservCount { authserv_id, count })
            .collect(),
        messages,
    })
    .into_response()
}

/// This file's routes, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(suggest_authserv))
}

#[cfg(test)]
#[path = "sender_tests.rs"]
mod tests;
