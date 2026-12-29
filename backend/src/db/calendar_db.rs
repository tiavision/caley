use sqlx::{AssertSqlSafe, Row, SqlitePool};
use std::collections::HashSet;
use uuid::Uuid;

use crate::caldav::unescape_ical_text;
use crate::search::SearchMode;

#[allow(unused_imports)]
use chrono::Utc;

fn encrypt_field(value: &str, key: &[u8; 32]) -> anyhow::Result<String> {
    crate::crypto::encrypt(value, key)
}

fn decrypt_field(value: &str, key: &[u8; 32]) -> anyhow::Result<String> {
    crate::crypto::decrypt(value, key)
}

#[derive(sqlx::FromRow)]
pub struct CachedCalendar {
    pub account_id: String,
    pub href: String,
    pub name: String,
    pub color: Option<String>,
    /// the collection takes VEVENTs
    pub has_events: bool,
    /// the collection takes VTODOs
    pub has_tasks: bool,
    /// the server grants no write privilege on it (`current-user-privilege-set`)
    pub server_read_only: bool,
    /// the user made it read-only in Caley (`read_only_calendars`)
    pub user_read_only: bool,
    /// others have it too, as far as its server says
    pub shared: bool,
}

impl CachedCalendar {
    /// Caley writes nothing to it: the server's or the user's choice.
    pub fn read_only(&self) -> bool {
        self.server_read_only || self.user_read_only
    }
}

pub struct CalDavAccount {
    pub account_id: String,
    pub display_name: Option<String>,
    pub caldav_base_url: String,
    pub caldav_username: String,
    pub caldav_password: String,
    pub sort_order: i64,
    /// private: a row is only made here, from a query for its user, so holding one proves the user owns it
    sealed: (),
}

impl CalDavAccount {
    /// The account's id as proof of ownership, for the functions that read or change the account's cached data.
    pub fn id(&self) -> CalDavAccountId<'_> {
        let () = self.sealed;
        CalDavAccountId(&self.account_id)
    }
}

/// The id of a CalDAV/CardDAV account checked to be its user's: a handler gets one only from a [`CalDavAccount`]
/// (`get_caldav_account` / `list_caldav_accounts`, both filtered by the user), so the functions that read or change
/// an account's cached calendars and contacts by a client-named id take this instead of a `&str`. Background tasks
/// (sync) use [`CalDavAccountId::internal`]; handler modules must not (`cross_user_tests` checks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalDavAccountId<'a>(&'a str);

impl<'a> CalDavAccountId<'a> {
    pub fn as_str(self) -> &'a str {
        self.0
    }

    /// An id not checked against a user: only for background tasks (sync) and tests.
    pub(crate) fn internal(account_id: &'a str) -> Self {
        CalDavAccountId(account_id)
    }
}

// ── Calendar deactivation ─────────────────────────────────────────────────────

pub async fn get_deactivated_calendars(
    pool: &SqlitePool,
    account_id: &str,
    key: &[u8; 32],
) -> anyhow::Result<HashSet<String>> {
    let rows = sqlx::query("SELECT calendar_href FROM deactivated_calendars WHERE account_id = ?")
        .bind(account_id)
        .fetch_all(pool)
        .await?;
    let mut set = HashSet::new();
    for row in rows {
        let enc_href: String = row.get(0);
        set.insert(decrypt_field(&enc_href, key)?);
    }
    Ok(set)
}

pub async fn deactivate_calendar(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let account_id = account.as_str();
    // the href is encrypted with a random nonce, so the unique key never matches: a row of the href
    // is looked for by decrypting, in the transaction that adds it
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = sqlx::query("SELECT calendar_href FROM deactivated_calendars WHERE account_id = ?")
        .bind(account_id)
        .fetch_all(&mut *tx)
        .await?;
    for row in rows {
        if decrypt_field(&row.get::<String, _>(0), key)? == calendar_href {
            return Ok(());
        }
    }
    let enc_href = encrypt_field(calendar_href, key)?;
    sqlx::query("INSERT INTO deactivated_calendars (account_id, calendar_href) VALUES (?, ?)")
        .bind(account_id)
        .bind(enc_href)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn activate_calendar(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let account_id = account.as_str();
    let rows =
        sqlx::query("SELECT rowid, calendar_href FROM deactivated_calendars WHERE account_id = ?")
            .bind(account_id)
            .fetch_all(pool)
            .await?;
    for row in rows {
        let rowid: i64 = row.get(0);
        let enc_href: String = row.get(1);
        // every row of the href: earlier versions added one at each toggle
        if decrypt_field(&enc_href, key)? == calendar_href {
            sqlx::query("DELETE FROM deactivated_calendars WHERE rowid = ?")
                .bind(rowid)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

// ── Read-only collections ─────────────────────────────────────────────────────

/// Makes the collection read-only in Caley (`read_only`) or writable again (as far as the server allows).
pub async fn set_calendar_read_only(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    read_only: bool,
) -> anyhow::Result<()> {
    let query = if read_only {
        "INSERT INTO read_only_calendars (account_id, calendar_href) VALUES (?, ?)
         ON CONFLICT(account_id, calendar_href) DO NOTHING"
    } else {
        "DELETE FROM read_only_calendars WHERE account_id = ? AND calendar_href = ?"
    };
    sqlx::query(query)
        .bind(account.as_str())
        .bind(calendar_href)
        .execute(pool)
        .await?;
    Ok(())
}

/// Whether Caley may write to the collection: false when the server or the user made it read-only. A collection
/// not cached counts as writable (the server answers for it).
pub async fn is_calendar_read_only(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
) -> anyhow::Result<bool> {
    let row: Option<(bool,)> = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM cached_calendars WHERE account_id = ?1 AND href = ?2 AND server_read_only != 0)
             OR EXISTS(SELECT 1 FROM read_only_calendars WHERE account_id = ?1 AND calendar_href = ?2)",
    )
    .bind(account.as_str())
    .bind(calendar_href)
    .fetch_optional(pool)
    .await?;
    Ok(row.is_some_and(|(r,)| r))
}

/// Whether the account has the collection `href` cached.
pub async fn has_cached_calendar(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    href: &str,
) -> anyhow::Result<bool> {
    let (found,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM cached_calendars WHERE account_id = ? AND href = ?)",
    )
    .bind(account.as_str())
    .bind(href)
    .fetch_one(pool)
    .await?;
    Ok(found)
}

/// The cached collection's new name and colour (after the server took them; `None`: the colour kept).
pub async fn rename_cached_calendar(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    href: &str,
    name: &str,
    color: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE cached_calendars SET name = ?, color = COALESCE(?, color) WHERE account_id = ? AND href = ?",
    )
    .bind(name)
    .bind(color)
    .bind(account.as_str())
    .bind(href)
    .execute(pool)
    .await?;
    Ok(())
}

/// Stores what discovery found of the collection's privileges; true when that changed.
pub async fn set_server_read_only(
    pool: &SqlitePool,
    account_id: &str,
    href: &str,
    read_only: bool,
) -> anyhow::Result<bool> {
    let done = sqlx::query(
        "UPDATE cached_calendars SET server_read_only = ? WHERE account_id = ? AND href = ? AND server_read_only != ?",
    )
    .bind(read_only)
    .bind(account_id)
    .bind(href)
    .bind(read_only)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Stores whether others have the collection too, as discovery found; true when that changed.
pub async fn set_calendar_shared(
    pool: &SqlitePool,
    account_id: &str,
    href: &str,
    shared: bool,
) -> anyhow::Result<bool> {
    let done = sqlx::query(
        "UPDATE cached_calendars SET shared = ? WHERE account_id = ? AND href = ? AND shared != ?",
    )
    .bind(shared)
    .bind(account_id)
    .bind(href)
    .bind(shared)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

// ── CalDAV accounts ───────────────────────────────────────────────────────────

pub async fn list_caldav_accounts(
    pool: &SqlitePool,
    user_id: &str,
    key: &[u8; 32],
) -> anyhow::Result<Vec<CalDavAccount>> {
    let rows = sqlx::query(
        "SELECT account_id, display_name, caldav_base_url, caldav_username, caldav_password, sort_order
         FROM caldav_accounts
         WHERE user_id = ?
         ORDER BY sort_order, account_id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|r| {
            Ok(CalDavAccount {
                account_id: r.get(0),
                display_name: r.get(1),
                caldav_base_url: decrypt_field(&r.get::<String, _>(2), key)?,
                caldav_username: decrypt_field(&r.get::<String, _>(3), key)?,
                caldav_password: decrypt_field(&r.get::<String, _>(4), key)?,
                sort_order: r.get(5),
                sealed: (),
            })
        })
        .collect()
}

pub async fn get_caldav_account(
    pool: &SqlitePool,
    user_id: &str,
    account_id: &str,
    key: &[u8; 32],
) -> anyhow::Result<Option<CalDavAccount>> {
    let row = sqlx::query(
        "SELECT account_id, display_name, caldav_base_url, caldav_username, caldav_password, sort_order
         FROM caldav_accounts
         WHERE user_id = ? AND account_id = ?",
    )
    .bind(user_id)
    .bind(account_id)
    .fetch_optional(pool)
    .await?;

    row.map(|r| {
        Ok(CalDavAccount {
            account_id: r.get(0),
            display_name: r.get(1),
            caldav_base_url: decrypt_field(&r.get::<String, _>(2), key)?,
            caldav_username: decrypt_field(&r.get::<String, _>(3), key)?,
            caldav_password: decrypt_field(&r.get::<String, _>(4), key)?,
            sort_order: r.get(5),
            sealed: (),
        })
    })
    .transpose()
}

pub async fn upsert_caldav_account(
    pool: &SqlitePool,
    user_id: &str,
    account_id: Option<&str>,
    display_name: Option<&str>,
    settings: &super::UserSettings,
    key: &[u8; 32],
) -> anyhow::Result<String> {
    let account_id = account_id
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{user_id}:{}", Uuid::new_v4()));
    let sort_order: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM caldav_accounts WHERE user_id = ?",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let enc_url = encrypt_field(&settings.caldav_base_url, key)?;
    let enc_user = encrypt_field(&settings.caldav_username, key)?;
    let enc_pass = encrypt_field(&settings.caldav_password, key)?;
    // Another user's account_id changes nothing (the WHERE of the update): never a takeover.
    let result = sqlx::query(
        "INSERT INTO caldav_accounts
            (account_id, user_id, display_name, caldav_base_url, caldav_username, caldav_password, sort_order)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(account_id) DO UPDATE SET
            display_name = excluded.display_name,
            caldav_base_url = excluded.caldav_base_url,
            caldav_username = excluded.caldav_username,
            caldav_password = excluded.caldav_password
         WHERE caldav_accounts.user_id = excluded.user_id",
    )
    .bind(&account_id)
    .bind(user_id)
    .bind(display_name)
    .bind(enc_url)
    .bind(enc_user)
    .bind(enc_pass)
    .bind(sort_order)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(crate::email_db::NotOwned.into());
    }
    Ok(account_id)
}

pub async fn delete_caldav_account(
    pool: &SqlitePool,
    user_id: &str,
    account_id: &str,
) -> anyhow::Result<bool> {
    let result = sqlx::query("DELETE FROM caldav_accounts WHERE user_id = ? AND account_id = ?")
        .bind(user_id)
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

// ── Push subscriptions ────────────────────────────────────────────────────────

pub async fn upsert_push_subscription(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
    webhook_token: &str,
    transport: &str,
    expires_at: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO push_subscriptions (account_id, calendar_href, webhook_token, transport, expires_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(account_id, calendar_href) DO UPDATE SET
             webhook_token = excluded.webhook_token,
             transport = excluded.transport,
             expires_at = excluded.expires_at",
    )
    .bind(account_id)
    .bind(calendar_href)
    .bind(webhook_token)
    .bind(transport)
    .bind(expires_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_push_subscription(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
) -> anyhow::Result<Option<(String, i64)>> {
    let row = sqlx::query(
        "SELECT webhook_token, expires_at FROM push_subscriptions WHERE account_id = ? AND calendar_href = ?",
    )
    .bind(account_id)
    .bind(calendar_href)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

pub async fn get_user_and_calendar_from_push_token(
    pool: &SqlitePool,
    token: &str,
) -> anyhow::Result<Option<(String, String, String)>> {
    let row = sqlx::query(
        "SELECT ca.user_id, p.account_id, p.calendar_href
         FROM push_subscriptions p
         JOIN caldav_accounts ca ON ca.account_id = p.account_id
         WHERE p.webhook_token = ?",
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.get(0), r.get(1), r.get(2))))
}

// ── Calendar cache ────────────────────────────────────────────────────────────

pub async fn upsert_cached_calendar(
    pool: &SqlitePool,
    account_id: &str,
    href: &str,
    name: &str,
    color: Option<&str>,
    components: crate::caldav::Components,
) -> anyhow::Result<()> {
    let now = chrono::Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO cached_calendars (account_id, href, name, color, last_synced, has_events, has_tasks)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(account_id, href) DO UPDATE SET
            name = excluded.name,
            color = excluded.color,
            last_synced = excluded.last_synced,
            has_events = excluded.has_events,
            has_tasks = excluded.has_tasks",
    )
    .bind(account_id)
    .bind(href)
    .bind(name)
    .bind(color)
    .bind(now)
    .bind(components.events)
    .bind(components.tasks)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_cached_calendars(
    pool: &SqlitePool,
    user_id: &str,
) -> anyhow::Result<Vec<CachedCalendar>> {
    let cals = sqlx::query_as::<_, CachedCalendar>(
        "SELECT c.account_id, c.href, c.name, c.color, c.has_events != 0 AS has_events, c.has_tasks != 0 AS has_tasks,
                c.server_read_only != 0 AS server_read_only,
                EXISTS(SELECT 1 FROM read_only_calendars r WHERE r.account_id = c.account_id AND r.calendar_href = c.href)
                    AS user_read_only,
                c.shared != 0 AS shared
         FROM cached_calendars c
         JOIN caldav_accounts ca ON ca.account_id = c.account_id
         WHERE ca.user_id = ?
         ORDER BY ca.sort_order, c.name",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(cals)
}

pub async fn get_calendar_sync_state(
    pool: &SqlitePool,
    account_id: &str,
    href: &str,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    let row = sqlx::query(
        "SELECT ctag, sync_token FROM cached_calendars WHERE account_id = ? AND href = ?",
    )
    .bind(account_id)
    .bind(href)
    .fetch_optional(pool)
    .await?;
    match row {
        Some(r) => Ok((r.get(0), r.get(1))),
        None => Ok((None, None)),
    }
}

/// Remove cached data for calendars that no longer exist on the CalDAV server.
pub async fn remove_stale_calendars(
    pool: &SqlitePool,
    account_id: &str,
    fresh_hrefs: &HashSet<String>,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let placeholders = fresh_hrefs
        .iter()
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(",");

    if !fresh_hrefs.is_empty() {
        let sql = format!(
            "DELETE FROM push_subscriptions WHERE account_id = ? AND calendar_href NOT IN ({placeholders})"
        );
        let mut q = sqlx::query(AssertSqlSafe(sql)).bind(account_id);
        for h in fresh_hrefs {
            q = q.bind(h.as_str());
        }
        q.execute(&mut *tx).await?;

        let sql = format!(
            "DELETE FROM cached_events WHERE account_id = ? AND calendar_href NOT IN ({placeholders})"
        );
        let mut q = sqlx::query(AssertSqlSafe(sql)).bind(account_id);
        for h in fresh_hrefs {
            q = q.bind(h.as_str());
        }
        q.execute(&mut *tx).await?;

        let sql = format!(
            "DELETE FROM cached_tasks WHERE account_id = ? AND calendar_href NOT IN ({placeholders})"
        );
        let mut q = sqlx::query(AssertSqlSafe(sql)).bind(account_id);
        for h in fresh_hrefs {
            q = q.bind(h.as_str());
        }
        q.execute(&mut *tx).await?;

        let sql = format!(
            "DELETE FROM read_only_calendars WHERE account_id = ? AND calendar_href NOT IN ({placeholders})"
        );
        let mut q = sqlx::query(AssertSqlSafe(sql)).bind(account_id);
        for h in fresh_hrefs {
            q = q.bind(h.as_str());
        }
        q.execute(&mut *tx).await?;

        let sql = format!(
            "DELETE FROM cached_calendars WHERE account_id = ? AND href NOT IN ({placeholders})"
        );
        let mut q = sqlx::query(AssertSqlSafe(sql)).bind(account_id);
        for h in fresh_hrefs {
            q = q.bind(h.as_str());
        }
        q.execute(&mut *tx).await?;
    } else {
        sqlx::query("DELETE FROM push_subscriptions WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM cached_events WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM cached_tasks WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM read_only_calendars WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM cached_calendars WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
    }

    // deactivated_calendars hrefs are encrypted with random nonces, so decrypt each to compare
    let rows =
        sqlx::query("SELECT rowid, calendar_href FROM deactivated_calendars WHERE account_id = ?")
            .bind(account_id)
            .fetch_all(&mut *tx)
            .await?;
    for row in rows {
        let rowid: i64 = row.get(0);
        let enc_href: String = row.get(1);
        if let Ok(decrypted) = decrypt_field(&enc_href, key) {
            if !fresh_hrefs.contains(&decrypted) {
                sqlx::query("DELETE FROM deactivated_calendars WHERE rowid = ?")
                    .bind(rowid)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }

    tx.commit().await?;
    Ok(())
}

/// Delete all cached data for a single calendar. Used when a calendar returns 404.
pub async fn delete_calendar_cache(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    sqlx::query("DELETE FROM push_subscriptions WHERE account_id = ? AND calendar_href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(&mut *tx)
        .await?;

    sqlx::query("DELETE FROM cached_events WHERE account_id = ? AND calendar_href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(&mut *tx)
        .await?;
    super::task_db::clear_collection_tasks(&mut tx, account_id, calendar_href).await?;

    // deactivated_calendars hrefs are encrypted, so decrypt each to compare
    let rows =
        sqlx::query("SELECT rowid, calendar_href FROM deactivated_calendars WHERE account_id = ?")
            .bind(account_id)
            .fetch_all(&mut *tx)
            .await?;
    for row in rows {
        let rowid: i64 = row.get(0);
        let enc_href: String = row.get(1);
        if let Ok(decrypted) = decrypt_field(&enc_href, key) {
            if decrypted == calendar_href {
                sqlx::query("DELETE FROM deactivated_calendars WHERE rowid = ?")
                    .bind(rowid)
                    .execute(&mut *tx)
                    .await?;
                break;
            }
        }
    }

    sqlx::query("DELETE FROM read_only_calendars WHERE account_id = ? AND calendar_href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(&mut *tx)
        .await?;

    sqlx::query("DELETE FROM cached_calendars WHERE account_id = ? AND href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(())
}

// ── Event cache ───────────────────────────────────────────────────────────────

fn ical_dt_to_date_str(s: &str) -> String {
    let date_part = s.split('T').next().unwrap_or(s).trim();
    // `get`, not slicing: a server's value may have a multibyte character there.
    match (date_part.get(..4), date_part.get(4..6), date_part.get(6..8)) {
        (Some(y), Some(m), Some(d)) => format!("{y}-{m}-{d}"),
        _ => date_part.to_string(),
    }
}

/// uid, summary, dtstart, dtend, description, location, all-day, recurring.
type IcalMetadata = (String, String, String, String, String, String, bool, bool);

/// The cached columns of a calendar object, `None` (logged) for one that cannot be read, so one bad
/// object is skipped and the rest of its collection (and its sync token) still stored.
fn object_metadata(href: &str, raw_ical: &str) -> Option<IcalMetadata> {
    let read = || {
        #[cfg(test)]
        assert!(!raw_ical.contains("X-CALEY-TEST-PANIC"), "a test's panic");
        extract_ical_metadata(raw_ical)
    };
    match std::panic::catch_unwind(read) {
        Ok(m) if m.0.is_empty() => None,
        Ok(m) => Some(m),
        Err(_) => {
            eprintln!("[sync] skipping calendar object {href}: it cannot be read");
            None
        }
    }
}

fn extract_ical_metadata(raw_ical: &str) -> IcalMetadata {
    let calendar = match ical::IcalParser::new(raw_ical.as_bytes()).next() {
        Some(Ok(c)) => c,
        _ => {
            return (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                false,
                false,
            );
        }
    };

    let mut uid = String::new();
    let mut summary = String::new();
    let mut dtstart_date = String::new();
    let mut dtend_date = String::new();
    let mut description = String::new();
    let mut location = String::new();
    let mut is_all_day = false;
    let mut is_recurring = false;

    for event in &calendar.events {
        for prop in &event.properties {
            match prop.name.as_str() {
                "UID" => uid = prop.value.clone().unwrap_or_default(),
                "SUMMARY" => {
                    summary = prop
                        .value
                        .as_deref()
                        .map(unescape_ical_text)
                        .unwrap_or_default()
                }
                "DESCRIPTION" => {
                    description = prop
                        .value
                        .as_deref()
                        .map(unescape_ical_text)
                        .unwrap_or_default()
                }
                "LOCATION" => {
                    location = prop
                        .value
                        .as_deref()
                        .map(unescape_ical_text)
                        .unwrap_or_default()
                }
                "DTSTART" => {
                    if let Some(ref val) = prop.value {
                        dtstart_date = ical_dt_to_date_str(val);
                        let value_is_date = prop.params.as_ref().map_or(false, |params| {
                            params
                                .iter()
                                .any(|(k, v)| k == "VALUE" && v.iter().any(|s| s == "DATE"))
                        });
                        is_all_day = value_is_date || !val.contains('T');
                    }
                }
                "DTEND" | "DUE" => {
                    if let Some(ref val) = prop.value {
                        dtend_date = ical_dt_to_date_str(val);
                    }
                }
                "RRULE" | "RDATE" => is_recurring = true,
                _ => {}
            }
        }
        if !uid.is_empty() {
            break;
        }
    }

    if dtend_date.is_empty() {
        dtend_date = dtstart_date.clone();
    }

    (
        uid,
        summary,
        dtstart_date,
        dtend_date,
        description,
        location,
        is_all_day,
        is_recurring,
    )
}

pub async fn upsert_cached_event_raw(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    event_href: &str,
    etag: &str,
    raw_ical: &str,
    mode: &SearchMode,
) -> anyhow::Result<()> {
    let account_id = account.as_str();
    let Some((uid, summary, dtstart, dtend, description, location, is_all_day, is_recurring)) =
        object_metadata(event_href, raw_ical)
    else {
        return Ok(());
    };
    let summary_idx = mode.normalize_text(&summary);
    let description_idx = mode.normalize_text(&description);
    let location_idx = mode.normalize_text(&location);
    let now = chrono::Utc::now().timestamp();
    sqlx::query(
        "INSERT INTO cached_events
             (account_id, calendar_href, uid, etag, href, raw_ical, summary, dtstart, dtend, description, location, is_all_day, is_recurring, last_modified, summary_idx, description_idx, location_idx)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(account_id, calendar_href, uid) DO UPDATE SET
             etag = excluded.etag,
             href = excluded.href,
             raw_ical = excluded.raw_ical,
             summary = excluded.summary,
             dtstart = excluded.dtstart,
             dtend = excluded.dtend,
             description = excluded.description,
             location = excluded.location,
             is_all_day = excluded.is_all_day,
             is_recurring = excluded.is_recurring,
             last_modified = excluded.last_modified,
             summary_idx = excluded.summary_idx,
             description_idx = excluded.description_idx,
             location_idx = excluded.location_idx",
    )
    .bind(account_id)
    .bind(calendar_href)
    .bind(&uid)
    .bind(etag)
    .bind(event_href)
    .bind(raw_ical)
    .bind(&summary)
    .bind(&dtstart)
    .bind(&dtend)
    .bind(&description)
    .bind(&location)
    .bind(is_all_day as i32)
    .bind(is_recurring as i32)
    .bind(now)
    .bind(&summary_idx)
    .bind(&description_idx)
    .bind(&location_idx)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_event_by_href(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
    event_href: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "DELETE FROM cached_events WHERE account_id = ? AND calendar_href = ? AND href = ?",
    )
    .bind(account_id)
    .bind(calendar_href)
    .bind(event_href)
    .execute(pool)
    .await?;
    Ok(())
}

/// The href the server gave a cached calendar object, by its UID.
pub async fn get_event_href(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT href FROM cached_events WHERE account_id = ? AND calendar_href = ? AND uid = ? AND href <> ''",
    )
    .bind(account.as_str())
    .bind(calendar_href)
    .bind(uid)
    .fetch_optional(pool)
    .await?)
}

/// The cached ETag of the event `uid` in `calendar_href` (keyed as `get_event_href`), when one is known.
pub async fn get_event_etag(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT etag FROM cached_events WHERE account_id = ? AND calendar_href = ? AND uid = ? AND etag <> ''",
    )
    .bind(account.as_str())
    .bind(calendar_href)
    .bind(uid)
    .fetch_optional(pool)
    .await?)
}

/// A cached copy of an event ([`events_with_uid`]).
#[derive(sqlx::FromRow)]
pub struct EventCopy {
    pub account_id: String,
    pub calendar_href: String,
    pub color: Option<String>,
    /// the day of the (first) occurrence, as cached
    pub dtstart: Option<String>,
    pub is_recurring: bool,
    pub raw_ical: String,
}

/// The user's cached copies of the event `uid`, one per calendar that has it, in the accounts' order.
pub async fn events_with_uid(
    pool: &SqlitePool,
    user_id: &str,
    uid: &str,
) -> anyhow::Result<Vec<EventCopy>> {
    Ok(sqlx::query_as(
        "SELECT e.account_id, e.calendar_href, c.color, e.dtstart, e.is_recurring, e.raw_ical
         FROM caldav_accounts ca
         JOIN cached_calendars c ON c.account_id = ca.account_id
         JOIN cached_events e ON e.account_id = c.account_id AND e.calendar_href = c.href AND e.uid = ?
         WHERE ca.user_id = ?
         ORDER BY ca.sort_order, ca.account_id, c.href",
    )
    .bind(uid)
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

/// The user's cached events whose text names one of `addresses` (lowercase) anywhere, at most `limit`: recurring ones,
/// whose first day says nothing of the next, then the latest. Lines are unfolded first, since an address may be cut by
/// a line's end; whether it is a guest's is for the caller to see.
pub async fn events_naming(
    pool: &SqlitePool,
    user_id: &str,
    addresses: &[String],
    limit: i64,
) -> anyhow::Result<Vec<EventCopy>> {
    if addresses.is_empty() {
        return Ok(Vec::new());
    }
    let addresses = serde_json::to_string(addresses)?;
    Ok(sqlx::query_as(
        "SELECT e.account_id, e.calendar_href, c.color, e.dtstart, e.is_recurring, e.raw_ical
         FROM caldav_accounts ca
         JOIN cached_calendars c ON c.account_id = ca.account_id
         JOIN cached_events e ON e.account_id = c.account_id AND e.calendar_href = c.href
         WHERE ca.user_id = ? AND EXISTS (
             SELECT 1 FROM json_each(?) a
             WHERE instr(lower(replace(replace(replace(e.raw_ical, char(13), ''), char(10) || ' ', ''), char(10) || char(9), '')),
                         a.value) > 0)
         ORDER BY e.is_recurring DESC, e.dtstart DESC
         LIMIT ?",
    )
    .bind(user_id)
    .bind(addresses)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// How many events [`events_with_people`] gives.
const MAX_WITH_PEOPLE: i64 = 5000;

/// The user's cached events that began by tomorrow and name guests or an organizer: recurring ones first, then the
/// latest.
pub async fn events_with_people(
    pool: &SqlitePool,
    user_id: &str,
) -> anyhow::Result<Vec<EventCopy>> {
    Ok(sqlx::query_as(
        "SELECT e.account_id, e.calendar_href, c.color, e.dtstart, e.is_recurring, e.raw_ical
         FROM caldav_accounts ca
         JOIN cached_calendars c ON c.account_id = ca.account_id
         JOIN cached_events e ON e.account_id = c.account_id AND e.calendar_href = c.href
         WHERE ca.user_id = ? AND substr(e.dtstart, 1, 10) <= date('now', '+1 day')
           AND (instr(upper(e.raw_ical), 'ATTENDEE') > 0 OR instr(upper(e.raw_ical), 'ORGANIZER') > 0)
         ORDER BY e.is_recurring DESC, e.dtstart DESC
         LIMIT ?",
    )
    .bind(user_id)
    .bind(MAX_WITH_PEOPLE)
    .fetch_all(pool)
    .await?)
}

/// Whether `calendar_href` has the event `uid` cached (keyed as `get_event_href`, with or without an
/// href): importing a file with that UID into the calendar replaces it.
pub async fn has_cached_event(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM cached_events WHERE account_id = ? AND calendar_href = ? AND uid = ? LIMIT 1",
    )
    .bind(account.as_str())
    .bind(calendar_href)
    .bind(uid)
    .fetch_optional(pool)
    .await?
    .is_some())
}

pub async fn delete_cached_event(
    pool: &SqlitePool,
    account: CalDavAccountId<'_>,
    calendar_href: &str,
    uid: &str,
) -> anyhow::Result<()> {
    let account_id = account.as_str();
    sqlx::query("DELETE FROM cached_events WHERE account_id = ? AND calendar_href = ? AND uid = ?")
        .bind(account_id)
        .bind(calendar_href)
        .bind(uid)
        .execute(pool)
        .await?;
    Ok(())
}

pub struct EventRef {
    pub account_id: String,
    pub uid: String,
    pub calendar_href: String,
}

pub struct SyncApplyResult {
    pub changed: Vec<EventRef>,
    pub deleted: Vec<EventRef>,
    /// tasks stored (`cached_tasks`, collections that take tasks)
    pub tasks_changed: Vec<super::task_db::TaskRef>,
    /// tasks removed (deleted objects, or objects that hold no task any more)
    pub tasks_deleted: Vec<super::task_db::TaskRef>,
}

/// Apply incremental sync results atomically.
pub async fn apply_incremental_sync(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
    changed: Vec<(String, String, String)>,
    deleted: Vec<String>,
    new_token: &str,
    stored_ctag: Option<&str>,
    mode: &SearchMode,
) -> anyhow::Result<SyncApplyResult> {
    // IMMEDIATE: the first statement reads (`takes_tasks`); begun deferred, a commit of another connection
    // before the first write would fail it at once (SQLITE_BUSY, no busy wait) instead of waiting.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let now = chrono::Utc::now().timestamp();

    let (mut tasks_changed, mut tasks_deleted) = (Vec::new(), Vec::new());
    if super::task_db::takes_tasks(&mut tx, account_id, calendar_href).await? {
        (tasks_changed, tasks_deleted) =
            super::task_db::store_tasks(&mut tx, account_id, calendar_href, &changed).await?;
        tasks_deleted.extend(
            super::task_db::delete_tasks(&mut tx, account_id, calendar_href, &deleted).await?,
        );
    }

    let mut changed_result: Vec<EventRef> = Vec::new();
    for (href, etag, raw_ical) in changed {
        let Some((uid, summary, dtstart, dtend, description, location, is_all_day, is_recurring)) =
            object_metadata(&href, &raw_ical)
        else {
            continue;
        };
        let summary_idx = mode.normalize_text(&summary);
        let description_idx = mode.normalize_text(&description);
        let location_idx = mode.normalize_text(&location);
        sqlx::query(
            "INSERT INTO cached_events
                 (account_id, calendar_href, uid, etag, href, raw_ical, summary, dtstart, dtend, description, location, is_all_day, is_recurring, last_modified, summary_idx, description_idx, location_idx)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(account_id, calendar_href, uid) DO UPDATE SET
                 etag = excluded.etag,
                 href = excluded.href,
                 raw_ical = excluded.raw_ical,
                 summary = excluded.summary,
                 dtstart = excluded.dtstart,
                 dtend = excluded.dtend,
                 description = excluded.description,
                 location = excluded.location,
                 is_all_day = excluded.is_all_day,
                 is_recurring = excluded.is_recurring,
                 last_modified = excluded.last_modified,
                 summary_idx = excluded.summary_idx,
                 description_idx = excluded.description_idx,
                 location_idx = excluded.location_idx",
        )
        .bind(account_id)
        .bind(calendar_href)
        .bind(&uid)
        .bind(&etag)
        .bind(&href)
        .bind(&raw_ical)
        .bind(&summary)
        .bind(&dtstart)
        .bind(&dtend)
        .bind(&description)
        .bind(&location)
        .bind(is_all_day as i32)
        .bind(is_recurring as i32)
        .bind(now)
        .bind(&summary_idx)
        .bind(&description_idx)
        .bind(&location_idx)
        .execute(&mut *tx)
        .await?;
        changed_result.push(EventRef {
            account_id: account_id.to_string(),
            uid,
            calendar_href: calendar_href.to_string(),
        });
    }

    let mut deleted_result: Vec<EventRef> = Vec::new();
    for href in deleted {
        let uid: Option<String> = sqlx::query_scalar(
            "SELECT uid FROM cached_events WHERE account_id = ? AND calendar_href = ? AND href = ?",
        )
        .bind(account_id)
        .bind(calendar_href)
        .bind(&href)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(uid) = uid {
            deleted_result.push(EventRef {
                account_id: account_id.to_string(),
                uid,
                calendar_href: calendar_href.to_string(),
            });
        }
        sqlx::query(
            "DELETE FROM cached_events WHERE account_id = ? AND calendar_href = ? AND href = ?",
        )
        .bind(account_id)
        .bind(calendar_href)
        .bind(&href)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "UPDATE cached_calendars SET ctag = ?, sync_token = ? WHERE account_id = ? AND href = ?",
    )
    .bind(stored_ctag)
    .bind(new_token)
    .bind(account_id)
    .bind(calendar_href)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(SyncApplyResult {
        changed: changed_result,
        deleted: deleted_result,
        tasks_changed,
        tasks_deleted,
    })
}

/// Replace all cached events and tasks (`cached_tasks`, when the collection takes tasks) for a calendar
/// atomically. Whether the collection takes tasks.
pub async fn replace_calendar_events(
    pool: &SqlitePool,
    account_id: &str,
    calendar_href: &str,
    all_raw: Vec<(String, String, String)>,
    new_ctag: Option<&str>,
    new_token: Option<&str>,
    mode: &SearchMode,
) -> anyhow::Result<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let now = chrono::Utc::now().timestamp();

    super::task_db::clear_collection_tasks(&mut tx, account_id, calendar_href).await?;
    let takes_tasks = super::task_db::takes_tasks(&mut tx, account_id, calendar_href).await?;
    if takes_tasks {
        super::task_db::store_tasks(&mut tx, account_id, calendar_href, &all_raw).await?;
    }

    sqlx::query("DELETE FROM cached_events WHERE account_id = ? AND calendar_href = ?")
        .bind(account_id)
        .bind(calendar_href)
        .execute(&mut *tx)
        .await?;

    for (href, etag, raw_ical) in all_raw {
        let Some((uid, summary, dtstart, dtend, description, location, is_all_day, is_recurring)) =
            object_metadata(&href, &raw_ical)
        else {
            continue;
        };
        let summary_idx = mode.normalize_text(&summary);
        let description_idx = mode.normalize_text(&description);
        let location_idx = mode.normalize_text(&location);
        sqlx::query(
            "INSERT INTO cached_events
                 (account_id, calendar_href, uid, etag, href, raw_ical, summary, dtstart, dtend, description, location, is_all_day, is_recurring, last_modified, summary_idx, description_idx, location_idx)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(account_id, calendar_href, uid) DO UPDATE SET
                 etag = excluded.etag,
                 href = excluded.href,
                 raw_ical = excluded.raw_ical,
                 summary = excluded.summary,
                 dtstart = excluded.dtstart,
                 dtend = excluded.dtend,
                 description = excluded.description,
                 location = excluded.location,
                 is_all_day = excluded.is_all_day,
                 is_recurring = excluded.is_recurring,
                 last_modified = excluded.last_modified,
                 summary_idx = excluded.summary_idx,
                 description_idx = excluded.description_idx,
                 location_idx = excluded.location_idx",
        )
        .bind(account_id)
        .bind(calendar_href)
        .bind(&uid)
        .bind(&etag)
        .bind(&href)
        .bind(&raw_ical)
        .bind(&summary)
        .bind(&dtstart)
        .bind(&dtend)
        .bind(&description)
        .bind(&location)
        .bind(is_all_day as i32)
        .bind(is_recurring as i32)
        .bind(now)
        .bind(&summary_idx)
        .bind(&description_idx)
        .bind(&location_idx)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "UPDATE cached_calendars SET ctag = ?, sync_token = ? WHERE account_id = ? AND href = ?",
    )
    .bind(new_ctag)
    .bind(new_token)
    .bind(account_id)
    .bind(calendar_href)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(takes_tasks)
}

// ── Event queries ─────────────────────────────────────────────────────────────

/// Returns (account_id, calendar_href, raw_ical) tuples for events in the date range or recurring.
pub async fn get_raw_events(
    pool: &SqlitePool,
    calendar_keys: &[(String, String)],
    start: &str,
    end: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    if calendar_keys.is_empty() {
        return Ok(vec![]);
    }

    let placeholders = calendar_keys
        .iter()
        .map(|_| "(?, ?)")
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT account_id, calendar_href, raw_ical FROM cached_events
         WHERE
         AND (is_recurring = 1 OR (dtstart <= ? AND dtend >= ?))
         AND (account_id, calendar_href) IN ({})",
        placeholders
    )
    .replacen("WHERE\n         AND", "WHERE", 1);

    let mut q = sqlx::query(AssertSqlSafe(sql)).bind(end).bind(start);
    for (account_id, href) in calendar_keys {
        q = q.bind(account_id.as_str()).bind(href.as_str());
    }
    let rows = q.fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect())
}

// ── FTS schema ────────────────────────────────────────────────────────────────

/// Check whether the active search mode matches the stored one and rebuild the FTS
/// index if they differ.
pub async fn ensure_fts_schema(pool: &SqlitePool, mode: &SearchMode) -> anyhow::Result<()> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT value FROM app_config WHERE key = 'search_mode'")
            .fetch_optional(pool)
            .await?;

    let mode_str = mode.as_str();
    if stored.as_deref() == Some(mode_str.as_str()) {
        return Ok(());
    }

    println!("[search] mode changed to '{mode_str}', rebuilding FTS index…");

    let old_is_trigram = stored.as_deref() == Some("trigram");
    let new_is_trigram = mode_str == "trigram";

    if old_is_trigram != new_is_trigram {
        let tokenizer = mode.fts_tokenizer();
        sqlx::query("DROP TRIGGER IF EXISTS events_fts_ai")
            .execute(pool)
            .await?;
        sqlx::query("DROP TRIGGER IF EXISTS events_fts_ad")
            .execute(pool)
            .await?;
        sqlx::query("DROP TRIGGER IF EXISTS events_fts_au")
            .execute(pool)
            .await?;
        sqlx::query("DROP TABLE IF EXISTS events_fts")
            .execute(pool)
            .await?;

        sqlx::query(AssertSqlSafe(format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS events_fts USING fts5(
                summary_idx, description_idx, location_idx,
                content='cached_events',
                content_rowid='rowid',
                tokenize='{tokenizer}'
            )"
        )))
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS events_fts_ai AFTER INSERT ON cached_events BEGIN
                INSERT INTO events_fts(rowid, summary_idx, description_idx, location_idx)
                VALUES (new.rowid, new.summary_idx, new.description_idx, new.location_idx);
            END",
        )
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS events_fts_ad AFTER DELETE ON cached_events BEGIN
                INSERT INTO events_fts(events_fts, rowid, summary_idx, description_idx, location_idx)
                VALUES ('delete', old.rowid, old.summary_idx, old.description_idx, old.location_idx);
            END",
        )
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS events_fts_au AFTER UPDATE ON cached_events BEGIN
                INSERT INTO events_fts(events_fts, rowid, summary_idx, description_idx, location_idx)
                VALUES ('delete', old.rowid, old.summary_idx, old.description_idx, old.location_idx);
                INSERT INTO events_fts(rowid, summary_idx, description_idx, location_idx)
                VALUES (new.rowid, new.summary_idx, new.description_idx, new.location_idx);
            END",
        )
        .execute(pool)
        .await?;

        sqlx::query("DROP TRIGGER IF EXISTS messages_fts_ai")
            .execute(pool)
            .await?;
        sqlx::query("DROP TRIGGER IF EXISTS messages_fts_ad")
            .execute(pool)
            .await?;
        sqlx::query("DROP TRIGGER IF EXISTS messages_fts_au")
            .execute(pool)
            .await?;
        sqlx::query("DROP TABLE IF EXISTS messages_fts")
            .execute(pool)
            .await?;

        sqlx::query(AssertSqlSafe(format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                subject_idx, body_idx, from_idx, to_idx,
                content='cached_messages',
                content_rowid='rowid',
                tokenize='{tokenizer}'
            )"
        )))
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON cached_messages BEGIN
                INSERT INTO messages_fts(rowid, subject_idx, body_idx, from_idx, to_idx)
                VALUES (new.rowid, new.subject_idx, new.body_idx, new.from_idx, new.to_idx);
            END",
        )
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON cached_messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject_idx, body_idx, from_idx, to_idx)
                VALUES ('delete', old.rowid, old.subject_idx, old.body_idx, old.from_idx, old.to_idx);
            END",
        )
        .execute(pool)
        .await?;

        sqlx::query(
            "CREATE TRIGGER IF NOT EXISTS messages_fts_au AFTER UPDATE ON cached_messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject_idx, body_idx, from_idx, to_idx)
                VALUES ('delete', old.rowid, old.subject_idx, old.body_idx, old.from_idx, old.to_idx);
                INSERT INTO messages_fts(rowid, subject_idx, body_idx, from_idx, to_idx)
                VALUES (new.rowid, new.subject_idx, new.body_idx, new.from_idx, new.to_idx);
            END",
        )
        .execute(pool)
        .await?;
    }

    let rows = sqlx::query("SELECT rowid, summary, description, location FROM cached_events")
        .fetch_all(pool)
        .await?;

    for row in &rows {
        let rowid: i64 = row.get(0);
        let summary: String = row.get::<Option<String>, _>(1).unwrap_or_default();
        let description: String = row.get::<Option<String>, _>(2).unwrap_or_default();
        let location: String = row.get::<Option<String>, _>(3).unwrap_or_default();

        sqlx::query(
            "UPDATE cached_events SET summary_idx = ?, description_idx = ?, location_idx = ? WHERE rowid = ?",
        )
        .bind(mode.normalize_text(&summary))
        .bind(mode.normalize_text(&description))
        .bind(mode.normalize_text(&location))
        .bind(rowid)
        .execute(pool)
        .await?;
    }

    sqlx::query("INSERT INTO events_fts(events_fts) VALUES('rebuild')")
        .execute(pool)
        .await?;

    let msg_rows = sqlx::query("SELECT rowid, subject, from_addr, to_addrs FROM cached_messages")
        .fetch_all(pool)
        .await?;

    for row in &msg_rows {
        let rowid: i64 = row.get(0);
        let subject: String = row.get::<Option<String>, _>(1).unwrap_or_default();
        let from_addr: String = row.get::<Option<String>, _>(2).unwrap_or_default();
        let to_addrs_json: Option<String> = row.get(3);

        let to_plain = to_addrs_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<Vec<String>>(j).ok())
            .map(|v| v.join(" "))
            .unwrap_or_default();

        // body_idx stays: none says that the message's source is still to be fetched
        sqlx::query(
            "UPDATE cached_messages
             SET subject_idx = ?, from_idx = ?, to_idx = ?
             WHERE rowid = ?",
        )
        .bind(mode.normalize_text(&subject))
        .bind(mode.normalize_text(&from_addr))
        .bind(mode.normalize_text(&to_plain))
        .bind(rowid)
        .execute(pool)
        .await?;
    }

    sqlx::query("INSERT INTO messages_fts(messages_fts) VALUES('rebuild')")
        .execute(pool)
        .await?;

    sqlx::query(
        "INSERT INTO app_config(key, value) VALUES('search_mode', ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(mode_str)
    .execute(pool)
    .await?;

    println!("[search] FTS rebuild complete.");
    Ok(())
}

#[cfg(test)]
mod object_tests {
    use super::*;

    fn ics(uid: &str, body: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:S\r\n{body}END:VEVENT\r\nEND:VCALENDAR\r\n"
        )
    }

    /// Another SEARCH_MODE leaves a mail whose source was not fetched yet to be fetched.
    #[tokio::test]
    async fn a_new_search_mode_keeps_what_is_still_to_be_fetched() {
        let (db, _) = calendar().await;
        let mut conn = db.acquire().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO cached_messages (account_id, mailbox, uid, body_idx) VALUES ('a', 'INBOX', 1, NULL), ('a', 'INBOX', 2, 'text')")
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);

        ensure_fts_schema(&db, &"German".parse().unwrap())
            .await
            .unwrap();

        let bodies: Vec<Option<String>> =
            sqlx::query_scalar("SELECT body_idx FROM cached_messages ORDER BY uid")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(bodies, [None, Some("text".to_owned())]);
    }

    /// A database with a user's account (its id) and its calendar `/cal/`.
    async fn calendar() -> (SqlitePool, String) {
        let dir = std::env::temp_dir().join(format!("caley-objects-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
            .await
            .unwrap();
        crate::db::ensure_user(&db, "u@example", None)
            .await
            .unwrap();
        let settings = crate::db::UserSettings {
            caldav_base_url: "https://dav.example/".into(),
            caldav_username: "u".into(),
            caldav_password: "p".into(),
        };
        let acc = upsert_caldav_account(&db, "u@example", None, None, &settings, &[9; 32])
            .await
            .unwrap();
        upsert_cached_calendar(
            &db,
            &acc,
            "/cal/",
            "Work",
            None,
            crate::caldav::Components::BOTH,
        )
        .await
        .unwrap();
        (db, acc)
    }

    /// Switching a calendar off again adds no row, and switching it on removes every row of it
    /// (rows earlier versions added at each toggle included).
    #[tokio::test]
    async fn toggling_a_calendar_is_idempotent() {
        let (db, acc) = calendar().await;
        let key = [9; 32];
        let account = CalDavAccountId::internal(&acc);
        let count = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deactivated_calendars")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        for _ in 0..5 {
            deactivate_calendar(&db, account, "/cal/", &key)
                .await
                .unwrap();
        }
        deactivate_calendar(&db, account, "/other/", &key)
            .await
            .unwrap();
        assert_eq!(count().await, 2);
        // duplicates as earlier versions wrote them
        for _ in 0..3 {
            sqlx::query(
                "INSERT INTO deactivated_calendars (account_id, calendar_href) VALUES (?, ?)",
            )
            .bind(&acc)
            .bind(encrypt_field("/cal/", &key).unwrap())
            .execute(&db)
            .await
            .unwrap();
        }
        activate_calendar(&db, account, "/cal/", &key)
            .await
            .unwrap();
        let left = get_deactivated_calendars(&db, &acc, &key).await.unwrap();
        assert_eq!(left, HashSet::from(["/other/".to_string()]));
        assert_eq!(count().await, 1);
    }

    /// Dates with a multibyte character where the digits should be, and an object that cannot be
    /// read at all: stored or skipped, the collection's others and its sync token stored.
    #[tokio::test]
    async fn bad_objects_do_not_stop_a_collection() {
        let (db, acc) = calendar().await;
        let mode = SearchMode::Default;
        for (i, body) in [
            "DTSTART:202\u{e9}1125T080000Z\r\n",
            "DTSTART:20261125T080000Z\r\nDTEND:202\u{e9}xxxx\r\n",
            "DTSTART:20261125T080000Z\r\nDUE:2026\u{1F600}11\r\n",
        ]
        .into_iter()
        .enumerate()
        {
            upsert_cached_event_raw(
                &db,
                CalDavAccountId::internal(&acc),
                "/cal/",
                &format!("/cal/{i}.ics"),
                "1",
                &ics(&format!("m{i}"), body),
                &mode,
            )
            .await
            .unwrap();
        }

        let objects = vec![
            (
                "/cal/a.ics".into(),
                "1".into(),
                ics("a", "DTSTART:20261125T080000Z\r\nX-CALEY-TEST-PANIC:1\r\n"),
            ),
            (
                "/cal/b.ics".into(),
                "1".into(),
                ics("b", "DTSTART:202\u{e9}1125T080000Z\r\n"),
            ),
            (
                "/cal/c.ics".into(),
                "1".into(),
                ics("c", "DTSTART:20261125T080000Z\r\n"),
            ),
        ];
        apply_incremental_sync(
            &db,
            &acc,
            "/cal/",
            objects.clone(),
            vec![],
            "token-2",
            None,
            &mode,
        )
        .await
        .unwrap();
        let uids: Vec<String> = sqlx::query_scalar(
            "SELECT uid FROM cached_events WHERE uid IN ('a', 'b', 'c') ORDER BY uid",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(uids, ["b", "c"]);
        let token: Option<String> =
            sqlx::query_scalar("SELECT sync_token FROM cached_calendars WHERE href = '/cal/'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(token.as_deref(), Some("token-2"));

        replace_calendar_events(
            &db,
            &acc,
            "/cal/",
            objects,
            Some("ctag-3"),
            Some("token-3"),
            &mode,
        )
        .await
        .unwrap();
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM cached_events WHERE calendar_href = '/cal/'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(n, 2);
    }

    /// The full fetch asks for every component: objects without a VEVENT (tasks, journals) are no events.
    #[tokio::test]
    async fn objects_without_an_event_are_not_cached_as_events() {
        let (db, acc) = calendar().await;
        let mode = SearchMode::Default;
        let todo = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Task\r\nDUE:20261125T080000Z\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        let journal = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VJOURNAL\r\nUID:j1\r\nDTSTART:20261125\r\nEND:VJOURNAL\r\nEND:VCALENDAR\r\n";
        let objects = vec![
            ("/cal/t1.ics".into(), "1".into(), todo.to_owned()),
            ("/cal/j1.ics".into(), "1".into(), journal.to_owned()),
            (
                "/cal/e.ics".into(),
                "1".into(),
                ics("e", "DTSTART:20261125T080000Z\r\n"),
            ),
        ];
        replace_calendar_events(&db, &acc, "/cal/", objects.clone(), None, None, &mode)
            .await
            .unwrap();
        apply_incremental_sync(&db, &acc, "/cal/", objects, vec![], "t", None, &mode)
            .await
            .unwrap();
        upsert_cached_event_raw(
            &db,
            CalDavAccountId::internal(&acc),
            "/cal/",
            "/cal/t2.ics",
            "",
            &todo.replace("t1", "t2"),
            &mode,
        )
        .await
        .unwrap();
        let uids: Vec<String> = sqlx::query_scalar("SELECT uid FROM cached_events ORDER BY uid")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(uids, ["e"]);
    }

    /// A collection's components are stored and read back; rediscovery updates them.
    #[tokio::test]
    async fn calendar_components_are_stored() {
        let (db, acc) = calendar().await;
        let read = |db: SqlitePool| async move {
            let cals = get_cached_calendars(&db, "u@example").await.unwrap();
            (cals[0].has_events, cals[0].has_tasks)
        };
        assert_eq!(read(db.clone()).await, (true, true));
        upsert_cached_calendar(
            &db,
            &acc,
            "/cal/",
            "Work",
            None,
            crate::caldav::Components::TASKS,
        )
        .await
        .unwrap();
        assert_eq!(read(db.clone()).await, (false, true));
    }

    /// An event the server named itself is addressed by that name (an edit or a re-import replaces it).
    #[tokio::test]
    async fn an_event_keeps_its_href() {
        let (db, acc) = calendar().await;
        let acc = CalDavAccountId::internal(&acc);
        let href = "https://dav.example/cal/server-chose-this.ics";
        upsert_cached_event_raw(
            &db,
            acc,
            "/cal/",
            href,
            "1",
            &ics("../x?", "DTSTART:20261125T080000Z\r\n"),
            &SearchMode::Default,
        )
        .await
        .unwrap();
        assert_eq!(
            get_event_href(&db, acc, "/cal/", "../x?")
                .await
                .unwrap()
                .as_deref(),
            Some(href)
        );
        assert_eq!(
            get_event_href(&db, acc, "/cal/", "other").await.unwrap(),
            None
        );
    }

    /// A sync that starts while another connection writes waits for it: its transaction takes the write
    /// lock first (`BEGIN IMMEDIATE`). Begun deferred, its first read (does the collection take tasks?) held
    /// a snapshot that the other commit made stale, and its first write failed at once with
    /// SQLITE_BUSY_SNAPSHOT ("database is locked", code 517), which a CalDAV server's push made common.
    #[tokio::test]
    async fn a_sync_waits_for_another_writer() {
        let (db, acc) = calendar().await;
        let mut other = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("UPDATE cached_calendars SET ctag = 'other'")
            .execute(&mut *other)
            .await
            .unwrap();
        let sync = tokio::spawn({
            let (db, acc) = (db.clone(), acc.clone());
            async move {
                let objects = vec![(
                    "/cal/e.ics".to_string(),
                    "1".to_string(),
                    ics("e", "DTSTART:20261125T080000Z\r\n"),
                )];
                apply_incremental_sync(
                    &db,
                    &acc,
                    "/cal/",
                    objects,
                    vec![],
                    "t",
                    None,
                    &SearchMode::Default,
                )
                .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        other.commit().await.unwrap();
        sync.await.unwrap().unwrap();
        let token: Option<String> =
            sqlx::query_scalar("SELECT sync_token FROM cached_calendars WHERE href = '/cal/'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(token.as_deref(), Some("t"));
    }

    /// The public webhook's lookups by token use an index, not a scan of the table.
    #[tokio::test]
    async fn push_tokens_are_looked_up_by_index() {
        let dir = std::env::temp_dir().join(format!("caley-push-index-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
            .await
            .unwrap();
        for table in ["push_subscriptions", "contact_push_subscriptions"] {
            let plan: Vec<String> = sqlx::query(sqlx::AssertSqlSafe(format!(
                "EXPLAIN QUERY PLAN SELECT account_id FROM {table} WHERE webhook_token = 'x'"
            )))
            .fetch_all(&db)
            .await
            .unwrap()
            .iter()
            .map(|r| r.get::<String, _>(3))
            .collect();
            assert!(
                plan.iter().any(|d| d.contains("USING INDEX")),
                "{table}: {plan:?}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
