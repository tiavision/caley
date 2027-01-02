use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use std::path::Path;

pub use sqlx::SqlitePool as Db;

pub(crate) mod calendar_db;
mod compact;
pub(crate) mod contact_db;
#[cfg(test)]
mod contact_tests;
pub(crate) mod pgp_db;
pub(crate) mod task_db;
pub(crate) mod webauthn_db;

pub use calendar_db::{
    CachedCalendar, CalDavAccount, CalDavAccountId, activate_calendar, apply_incremental_sync,
    deactivate_calendar, delete_cached_event, delete_caldav_account, delete_calendar_cache,
    delete_event_by_href, ensure_fts_schema, events_naming, events_with_people, events_with_uid,
    get_cached_calendars, get_caldav_account, get_calendar_sync_state, get_deactivated_calendars,
    get_event_etag, get_event_href, get_push_subscription, get_raw_events,
    get_user_and_calendar_from_push_token, has_cached_calendar, has_cached_event,
    is_calendar_read_only, list_caldav_accounts, remove_stale_calendars, rename_cached_calendar,
    replace_calendar_events, set_calendar_read_only, set_calendar_shared, set_server_read_only,
    upsert_cached_calendar, upsert_cached_event_raw, upsert_caldav_account,
    upsert_push_subscription,
};
pub use compact::compact;
pub use contact_db::{
    CachedAddressbook, CachedContact, ContactListRow, apply_incremental_contact_sync,
    contact_emails, delete_contact_from_cache, get_addressbook_sync_state, get_cached_addressbooks,
    get_contact, get_contact_push_subscription, get_contacts,
    get_user_and_addressbook_from_push_token, remove_stale_addressbooks,
    replace_addressbook_contacts, upsert_cached_addressbook, upsert_contact,
    upsert_contact_push_subscription,
};
#[cfg(test)]
pub use pgp_db::upsert_pgp_public_key;
pub use pgp_db::{
    TrustedKey, delete_pgp_public_key, get_pgp_public_key, get_pgp_public_keys,
    store_harvested_public_key, store_trusted_public_key, trust_pgp_public_key,
};
pub use webauthn_db::{
    delete_webauthn_credential, get_webauthn_cred_ids, get_webauthn_credentials,
    store_webauthn_credential, update_webauthn_credential,
};

pub struct UserSettings {
    pub caldav_base_url: String,
    pub caldav_username: String,
    pub caldav_password: String,
}

pub async fn init_db(path: &str) -> anyhow::Result<SqlitePool> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        // NORMAL is durable under WAL and avoids an fsync on every commit, which
        // otherwise lets a write-heavy email sync starve concurrent calendar syncs.
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(std::time::Duration::from_secs(30))
        .pragma("foreign_keys", "ON");

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;

    Ok(pool)
}

/// Whether the user's mail lists are shown as conversations (their setting, on at first).
pub async fn groups_mails(pool: &SqlitePool, user_id: &str) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT group_mails FROM user_settings WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?
            .unwrap_or(true),
    )
}

pub async fn set_groups_mails(pool: &SqlitePool, user_id: &str, on: bool) -> anyhow::Result<()> {
    sqlx::query("UPDATE user_settings SET group_mails = ? WHERE user_id = ?")
        .bind(on)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Ensure a user-identity row exists. Called on every successful login so that
/// `user_settings` (referenced by the cache/contacts/email tables) is present
/// even before any CalDAV account is configured.
pub async fn ensure_user(
    pool: &SqlitePool,
    user_id: &str,
    display_name: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO user_settings (user_id, display_name) VALUES (?, ?)
         ON CONFLICT(user_id) DO NOTHING",
    )
    .bind(user_id)
    .bind(display_name)
    .execute(pool)
    .await?;
    Ok(())
}

/// What the identity provider said of the user at this sign-in: their name, and the email address it has verified
/// (none: any from before is gone).
pub async fn set_signed_in(
    pool: &SqlitePool,
    user_id: &str,
    display_name: Option<&str>,
    verified_email: Option<&str>,
) -> anyhow::Result<()> {
    ensure_user(pool, user_id, display_name).await?;
    sqlx::query(
        "UPDATE user_settings SET display_name = COALESCE(?, display_name), verified_email = ? WHERE user_id = ?",
    )
    .bind(display_name)
    .bind(verified_email.map(email_key))
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The user whose identity provider has verified `email`, and their name. An address two users have finds nobody:
/// it would be a guess whose it is.
pub async fn user_by_verified_email(
    pool: &SqlitePool,
    email: &str,
) -> anyhow::Result<Option<(String, Option<String>)>> {
    let mut users = sqlx::query_as(
        "SELECT user_id, display_name FROM user_settings WHERE verified_email = ? LIMIT 2",
    )
    .bind(email_key(email))
    .fetch_all(pool)
    .await?;
    Ok(if users.len() == 1 { users.pop() } else { None })
}

fn email_key(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Return the user's first CalDAV account for legacy code paths (the single-account
/// settings form, `/api/user`'s `has_settings`). New calendar/contact code should use account-specific APIs.
pub async fn get_settings(
    pool: &SqlitePool,
    user_id: &str,
    key: &[u8; 32],
) -> anyhow::Result<Option<UserSettings>> {
    Ok(calendar_db::list_caldav_accounts(pool, user_id, key)
        .await?
        .into_iter()
        .next()
        .map(|a| UserSettings {
            caldav_base_url: a.caldav_base_url,
            caldav_username: a.caldav_username,
            caldav_password: a.caldav_password,
        }))
}

pub async fn upsert_settings(
    pool: &SqlitePool,
    user_id: &str,
    settings: &UserSettings,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let account_id = format!("{user_id}:default");
    calendar_db::upsert_caldav_account(pool, user_id, Some(&account_id), None, settings, key)
        .await?;
    Ok(())
}

pub async fn clear_user_cache(pool: &SqlitePool, user_id: &str) -> anyhow::Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "DELETE FROM cached_calendars
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM cached_events
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM cached_tasks
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM push_subscriptions
         WHERE account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete_user(pool: &SqlitePool, user_id: &str) -> anyhow::Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // the one table of a user's data without a foreign key to cascade through
    sqlx::query(
        "DELETE FROM email_imported_events
         WHERE email_account_id IN (SELECT account_id FROM imap_accounts WHERE user_id = ?1)
            OR cal_account_id IN (SELECT account_id FROM caldav_accounts WHERE user_id = ?1)",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    // ON DELETE CASCADE propagates to all child tables.
    sqlx::query("DELETE FROM user_settings WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
