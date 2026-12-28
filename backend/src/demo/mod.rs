//! Demo mode seed data.
//!
//! Called once on startup when DEMO_MODE=true. Credentials and account rows use
//! INSERT … ON CONFLICT DO UPDATE so stale data from a previous run (e.g. before
//! an encryption-key change) is always corrected. Content rows (events, messages,
//! contacts) still use INSERT OR IGNORE so user edits survive a restart.

use sqlx::SqlitePool;

pub(crate) mod calendars;
pub(crate) mod contacts;
pub(crate) mod email;
pub(crate) mod tasks;

pub const DEMO_USER_ID: &str = "demo@demo.example";
pub const DEMO_ALICE_ID: &str = "alice@acme.example";
pub(super) const DEMO_CALDAV_ACCOUNT: &str = "demo-caldav";
pub(super) const DEMO_CALDAV_URL: &str = "https://demo.caldav.example";
pub(super) const DEMO_WORK_ACCOUNT: &str = "demo-work";
pub(super) const DEMO_PERSONAL_ACCOUNT: &str = "demo-personal";
pub(super) const DEMO_ADDRESSBOOK_HREF: &str = "/addressbooks/demo/contacts/";
pub(super) const DEMO_WORK_CAL: &str = "/calendars/demo/work/";
pub(super) const DEMO_PERSONAL_CAL: &str = "/calendars/demo/personal/";
pub(super) const DEMO_FAMILY_CAL: &str = "/calendars/demo/family/";
/// read-only on the server (as RustiCal's `_birthdays_<addressbook>` calendars)
pub(super) const DEMO_BIRTHDAYS_CAL: &str = "/calendars/demo/_birthdays_contacts/";
pub(super) const DEMO_HOME_LIST: &str = "/calendars/demo/home/";
pub(super) const DEMO_CALEY_LIST: &str = "/calendars/demo/caley/";

pub async fn seed(
    pool: &SqlitePool,
    encryption_key: &[u8; 32],
    data_dir: &std::path::Path,
    app_base_url: &str,
) -> anyhow::Result<()> {
    println!("[demo] seeding demo database for user {DEMO_USER_ID}");
    seed_user(pool).await?;
    seed_caldav_account(pool, encryption_key).await?;
    calendars::seed_calendars(pool).await?;
    calendars::seed_events(pool).await?;
    tasks::seed_task_lists(pool).await?;
    tasks::seed_tasks(pool, app_base_url).await?;
    contacts::seed_addressbook(pool).await?;
    contacts::seed_contacts(pool).await?;
    email::seed_imap_accounts(pool, encryption_key).await?;
    email::seed_mailboxes(pool).await?;
    email::seed_messages(pool, data_dir).await?;
    crate::storage::seed_demo(pool, DEMO_USER_ID, encryption_key).await?;
    Ok(())
}

async fn seed_user(pool: &SqlitePool) -> anyhow::Result<()> {
    // (nobody signs in as Alice: she is who the demo's shared wiki is shared with, and can be added to another)
    for (id, name) in [
        (DEMO_USER_ID, "Demo User"),
        (DEMO_ALICE_ID, "Alice Brennan"),
        ("ben@demo.example", "Ben Okafor"),
    ] {
        crate::db::set_signed_in(pool, id, Some(name), Some(id)).await?;
    }
    Ok(())
}

async fn seed_caldav_account(pool: &SqlitePool, key: &[u8; 32]) -> anyhow::Result<()> {
    let enc_url = crate::crypto::encrypt(DEMO_CALDAV_URL, key)?;
    let enc_user = crate::crypto::encrypt("demo", key)?;
    let enc_pass = crate::crypto::encrypt("demo", key)?;
    sqlx::query(
        "INSERT INTO caldav_accounts
            (account_id, user_id, display_name, caldav_base_url, caldav_username, caldav_password, sort_order)
         VALUES (?, ?, ?, ?, ?, ?, 0)
         ON CONFLICT(account_id) DO UPDATE SET
            caldav_base_url = excluded.caldav_base_url,
            caldav_username = excluded.caldav_username,
            caldav_password = excluded.caldav_password",
    )
    .bind(DEMO_CALDAV_ACCOUNT)
    .bind(DEMO_USER_ID)
    .bind("Demo CalDAV")
    .bind(enc_url)
    .bind(enc_user)
    .bind(enc_pass)
    .execute(pool)
    .await?;
    Ok(())
}
