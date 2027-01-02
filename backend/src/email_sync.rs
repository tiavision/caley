use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_imap::extensions::idle::IdleResponse;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant, sleep, sleep_until};

use crate::email_db::{self, MailAccountId};
use crate::imap_client;
use crate::notices::{In, Kind, Notices};
use crate::oidc_tokens::OidcTokens;
use crate::search::SearchMode;
use crate::sse::{SseBroadcaster, SseMessage};
use crate::sync::{TaskEntry, TaskMap};

/// How many message sources one IMAP fetch asks for at most.
const BODY_BATCH_MESSAGES: usize = 50;
/// How many bytes of message sources one IMAP fetch asks for at most (by the sizes the server gave): its
/// answers are held in memory, parsed, until they are stored. A message larger than this is fetched alone.
const BODY_BATCH_BYTES: u64 = 32 * 1024 * 1024;

/// The messages (UID, size) in fetches of at most `max_messages` and `max_bytes` each, in their order. A
/// message of unknown size counts as `max_bytes`: it is fetched alone, as one larger than that is.
fn body_batches(
    messages: &[(u32, Option<u64>)],
    max_messages: usize,
    max_bytes: u64,
) -> Vec<Vec<u32>> {
    let mut batches: Vec<Vec<u32>> = Vec::new();
    let mut bytes = 0u64;
    for &(uid, size) in messages {
        let size = size.unwrap_or(max_bytes);
        match batches.last_mut() {
            Some(batch)
                if batch.len() < max_messages && bytes.saturating_add(size) <= max_bytes =>
            {
                batch.push(uid);
                bytes += size;
            }
            _ => {
                batches.push(vec![uid]);
                bytes = size;
            }
        }
    }
    batches
}

/// How often a JMAP server is asked to ping on the push stream. The stream is otherwise silent while no mail comes,
/// and proxies close a connection on which nothing moves, often after 5 minutes, some after one.
pub(crate) const PUSH_PING_SECS: u32 = 45;

/// How long to wait before opening an account's live connection (IDLE, JMAP push) again once it has ended.
pub(crate) struct Reconnect {
    wait: Duration,
    /// when the connection was open and listening; None while it is not
    opened: Option<Instant>,
    /// whether a connection has been tried before
    again: bool,
}

impl Reconnect {
    const FIRST: Duration = Duration::from_secs(5);
    const LONGEST: Duration = Duration::from_secs(300);
    /// A connection that lasted this long worked: that it ended is no reason to wait longer the next time.
    const WORKED: Duration = Duration::from_secs(60);

    pub(crate) fn new() -> Self {
        Self {
            wait: Self::FIRST,
            opened: None,
            again: false,
        }
    }

    /// The connection is open and listens. True when it is not the first one: the server does not tell what came
    /// in between, so the caller asks for a sync.
    pub(crate) fn opened(&mut self) -> bool {
        self.opened = Some(Instant::now());
        self.again
    }

    /// The connection ended, or could not be opened: how long to wait now. Longer each time, but for one that
    /// worked for a while.
    pub(crate) fn ended(&mut self) -> Duration {
        self.again = true;
        if self
            .opened
            .take()
            .is_some_and(|at| at.elapsed() >= Self::WORKED)
        {
            self.wait = Self::FIRST;
        }
        let wait = self.wait;
        self.wait = (wait * 2).min(Self::LONGEST);
        wait
    }
}

pub enum EmailSyncTrigger {
    Full,
    Mailbox(String),
}

pub struct EmailSyncManager {
    pub(crate) db: sqlx::SqlitePool,
    pub(crate) encryption_key: [u8; 32],
    pub(crate) broadcaster: Arc<SseBroadcaster>,
    sync_interval: Duration,
    pub(crate) search_mode: SearchMode,
    pub(crate) data_dir: PathBuf,
    /// keyed by account_id
    tasks: TaskMap<EmailSyncTrigger>,
    /// persistent IDLE connections (JMAP: push streams), one per account — keyed by account_id
    idle_tasks: Mutex<HashMap<String, JoinHandle<()>>>,
    demo_mode: bool,
    /// where the accounts' servers may be (`ALLOW_PRIVATE_SERVERS`): IMAP and SMTP connect, autodiscovery asks
    pub(crate) servers: crate::public_net::ServerPolicy,
    /// the HTTP client of JMAP accounts (following `servers`)
    pub(crate) http: crate::jmap::Http,
    /// the users' OIDC tokens, for JMAP accounts that sign in with them
    pub(crate) oidc_tokens: Arc<OidcTokens>,
    /// one JMAP sync of an account at a time (a task restarted while its last sync runs would otherwise give an
    /// email two UIDs in one mailbox)
    pub(crate) jmap_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// one sync of an IMAP mailbox's list at a time, by account and mailbox: two would report a new mail twice
    mailbox_locks: Mutex<HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>>,
    /// the messages whose sources a sync is fetching, by account, mailbox and UID: another leaves them to it
    fetching: Mutex<HashSet<(String, String, u32)>>,
    /// one renewal of a JMAP account's own OAuth sign-in at a time
    pub(crate) oauth_locks: crate::jmap::oauth::Locks,
    /// messages an undo moves back: found again, they are no new mail
    pub(crate) returning: crate::email::undo::Returning,
}

impl EmailSyncManager {
    pub fn new(
        db: sqlx::SqlitePool,
        encryption_key: [u8; 32],
        broadcaster: Arc<SseBroadcaster>,
        sync_interval_mins: u64,
        search_mode: SearchMode,
        data_dir: PathBuf,
        demo_mode: bool,
        oidc_tokens: Arc<OidcTokens>,
        servers: crate::public_net::ServerPolicy,
    ) -> Arc<Self> {
        Arc::new(Self {
            http: crate::jmap::http_client(&servers).expect("the JMAP HTTP client"),
            servers,
            oidc_tokens,
            jmap_locks: Mutex::new(HashMap::new()),
            mailbox_locks: Default::default(),
            fetching: Default::default(),
            oauth_locks: Default::default(),
            returning: Default::default(),
            db,
            encryption_key,
            broadcaster,
            sync_interval: Duration::from_secs(sync_interval_mins.saturating_mul(60)),
            search_mode,
            data_dir,
            tasks: Mutex::new(HashMap::new()),
            idle_tasks: Mutex::new(HashMap::new()),
            demo_mode,
        })
    }

    /// Starts the sync tasks of every account, one after another: mail comes in, and reaches the phones, whether or not
    /// anyone has opened a page since the server started.
    pub fn start_all(self: &Arc<Self>) {
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let ids: Vec<String> = match sqlx::query_scalar("SELECT account_id FROM imap_accounts")
                .fetch_all(&mgr.db)
                .await
            {
                Ok(ids) => ids,
                Err(e) => return eprintln!("[email_sync] failed to list the accounts: {e}"),
            };
            for id in ids {
                mgr.ensure_task_for(&id);
                sleep(crate::sync::START_APART).await;
            }
        });
    }

    /// Start sync tasks for all accounts belonging to this user (called on login / SSE connect).
    pub async fn ensure_tasks_for_user(self: &Arc<Self>, user_id: &str) {
        let account_ids = match email_db::get_all_account_ids(&self.db, user_id).await {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!("[email_sync] failed to list accounts for {user_id}: {e}");
                return;
            }
        };
        for id in account_ids {
            self.ensure_task_for(&id);
        }
    }

    pub fn ensure_task_for(self: &Arc<Self>, account_id: &str) {
        let mut tasks = self.tasks.lock().unwrap();
        if tasks.contains_key(account_id) {
            drop(tasks);
            self.ensure_idle_for(account_id);
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let weak = tx.downgrade();
        tasks.insert(account_id.to_owned(), tx);
        drop(tasks);

        let mgr = Arc::clone(self);
        let aid = account_id.to_owned();
        tokio::spawn(async move {
            let _entry = TaskEntry {
                tasks: &mgr.tasks,
                id: aid.clone(),
                tx: weak,
            };
            Arc::clone(&mgr).run_account_loop(aid, rx).await;
        });

        self.ensure_idle_for(account_id);
    }

    /// Start an IMAP IDLE watcher for this account if one isn't already running.
    pub fn ensure_idle_for(self: &Arc<Self>, account_id: &str) {
        let mut idle_tasks = self.idle_tasks.lock().unwrap();
        if let Some(h) = idle_tasks.get(account_id) {
            if !h.is_finished() {
                return;
            }
        }
        let mgr = Arc::clone(self);
        let aid = account_id.to_owned();
        let handle = tokio::spawn(async move {
            mgr.run_idle_loop(aid).await;
        });
        idle_tasks.insert(account_id.to_owned(), handle);
    }

    /// Abort the IDLE watcher for this account (call on account deletion or credential update).
    pub fn stop_idle_for(&self, account_id: &str) {
        if let Some(h) = self.idle_tasks.lock().unwrap().remove(account_id) {
            h.abort();
        }
    }

    pub async fn stop_all_for(&self, user_id: &str) {
        let account_ids = match email_db::get_all_account_ids(&self.db, user_id).await {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!("[email_sync] failed to list accounts for {user_id}: {e}");
                return;
            }
        };

        for id in account_ids {
            self.stop_idle_for(&id);
            self.stop_task_for(&id);
        }
    }

    /// Drop the sync task sender for this account, causing the sync loop to exit.
    pub fn stop_task_for(&self, account_id: &str) {
        self.tasks.lock().unwrap().remove(account_id);
    }

    pub fn trigger(&self, account_id: &str, trigger: EmailSyncTrigger) {
        let tasks = self.tasks.lock().unwrap();
        if let Some(tx) = tasks.get(account_id) {
            let _ = tx.send(trigger);
        }
    }

    /// Whether the account has a sync task.
    #[cfg(test)]
    pub(crate) fn runs(&self, account_id: &str) -> bool {
        self.tasks.lock().unwrap().contains_key(account_id)
    }

    /// Receives the account's triggers in place of its sync task.
    #[cfg(test)]
    pub(crate) fn triggers(&self, account_id: &str) -> mpsc::UnboundedReceiver<EmailSyncTrigger> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.tasks.lock().unwrap().insert(account_id.to_owned(), tx);
        rx
    }

    async fn run_account_loop(
        self: Arc<Self>,
        account_id: String,
        mut rx: mpsc::UnboundedReceiver<EmailSyncTrigger>,
    ) {
        // The whole account is synced beside the mailboxes asked for, each with a connection of its own: a first sync
        // can take an hour, and new mail does not wait for it.
        let whole = || {
            let (mgr, id) = (Arc::clone(&self), account_id.clone());
            tokio::spawn(async move {
                if let Err(e) = mgr.sync_and_report(&id, None).await {
                    eprintln!("[email_sync] sync failed for account {id}: {e}");
                }
            })
        };
        let mut running = Some(whole());
        let mut again = false;
        let mut next = Instant::now();
        loop {
            tokio::select! {
                // (a sync that panicked ended, too)
                _ = async { running.as_mut().unwrap().await }, if running.is_some() => {
                    running = std::mem::take(&mut again).then(&whole);
                    next = Instant::now() + self.sync_interval;
                }
                _ = sleep_until(next), if running.is_none() => running = Some(whole()),
                msg = rx.recv() => {
                    let Some(first) = msg else { break };
                    // a burst (mails archived one after another, pushed changes) is one sync of each mailbox
                    let mut mailboxes: Vec<String> = Vec::new();
                    let mut full = false;
                    let mut trigger = Some(first);
                    while let Some(one) = trigger {
                        match one {
                            EmailSyncTrigger::Mailbox(mb) if mailboxes.contains(&mb) => {}
                            EmailSyncTrigger::Mailbox(mb) => mailboxes.push(mb),
                            EmailSyncTrigger::Full => full = true,
                        }
                        trigger = rx.try_recv().ok();
                    }
                    if full {
                        // (one that runs may be past what this one is about)
                        if running.is_some() {
                            again = true;
                        } else {
                            running = Some(whole());
                        }
                    }
                    for mb in mailboxes {
                        if let Err(e) = self.sync_and_report(&account_id, Some(&mb)).await {
                            eprintln!("[email_sync] mailbox sync failed for {mb}: {e}");
                        }
                    }
                }
            }
        }
    }

    /// Syncs an account, or one mailbox of it, and reports how it went (notices.rs): one mailbox that works says
    /// nothing about the others.
    pub(crate) async fn sync_and_report(
        &self,
        account_id: &str,
        mailbox: Option<&str>,
    ) -> anyhow::Result<()> {
        let result = match mailbox {
            None => self.sync_account(account_id).await,
            Some(mailbox) => self.sync_mailbox(account_id, mailbox).await,
        };
        let notices = Notices {
            db: &self.db,
            broadcaster: &self.broadcaster,
        };
        match (&result, mailbox) {
            (Ok(()), Some(_)) => {}
            _ => notices.whole(Kind::Mail, account_id, &result).await,
        }
        result
    }

    /// An account and its user.
    pub(crate) async fn load_account(
        &self,
        account_id: &str,
    ) -> anyhow::Result<(email_db::ImapAccountRow, String)> {
        // We need user_id to look up the account; get it from DB
        let row = sqlx::query("SELECT user_id FROM imap_accounts WHERE account_id = ?")
            .bind(account_id)
            .fetch_optional(&self.db)
            .await?;
        let user_id: String = match row {
            Some(r) => sqlx::Row::get(&r, 0),
            None => return Err(anyhow::anyhow!("account {account_id} not found")),
        };

        let account = email_db::get_account(&self.db, account_id, &user_id, &self.encryption_key)
            .await?
            .ok_or_else(|| anyhow::anyhow!("account {account_id} not found for user"))?;
        Ok((account, user_id))
    }

    async fn load_session(
        &self,
        account_id: &str,
    ) -> anyhow::Result<(imap_client::ImapSession, String)> {
        self.load_session_waiting(account_id, imap_client::READ_TIMEOUT)
            .await
    }

    /// `load_session`, the connection dropped once it waited `read_timeout` without progress.
    async fn load_session_waiting(
        &self,
        account_id: &str,
        read_timeout: Duration,
    ) -> anyhow::Result<(imap_client::ImapSession, String)> {
        let (account, user_id) = self.load_account(account_id).await?;
        let session = imap_client::connect_with_timeout(
            &self.servers,
            &account.host,
            account.port as u16,
            &account.username,
            &account.password,
            read_timeout,
        )
        .await?;
        Ok((session, user_id))
    }

    async fn sync_account(&self, account_id: &str) -> anyhow::Result<()> {
        if self.demo_mode {
            return Ok(());
        }
        let (account, user_id) = self.load_account(account_id).await?;
        if account.is_jmap() {
            return self.jmap_sync(&account, &user_id, None).await;
        }
        let (mut session, user_id) = self.load_session(account_id).await?;

        // Discover + cache mailboxes. (The cached ones are read first: one made meanwhile is not gone.)
        let cached = email_db::mailbox_names(&self.db, account_id).await?;
        let mut server_mailboxes = imap_client::list_mailboxes(&mut session).await?;
        // new mail first
        server_mailboxes.sort_by_key(|m| !m.name.eq_ignore_ascii_case("INBOX"));
        for mailbox in &server_mailboxes {
            email_db::upsert_mailbox(
                &self.db,
                account_id,
                &mailbox.name,
                mailbox.delimiter.as_deref(),
                None,
                mailbox.subscribed,
            )
            .await?;
            email_db::set_mailbox_special(&self.db, account_id, &mailbox.name, mailbox.special)
                .await?;
        }
        // Deleted or renamed on the server: gone here too, when the server also refuses to open it (a listing it broke
        // off names fewer than there are)
        for name in &cached {
            if name.eq_ignore_ascii_case("INBOX")
                || server_mailboxes.is_empty()
                || server_mailboxes.iter().any(|m| m.name == *name)
                || !imap_client::is_gone(&mut session, name).await?
            {
                continue;
            }
            eprintln!("[email_sync] {account_id}: mailbox {name} is not on the server any more");
            self.drop_mailbox(account_id, name).await?;
        }
        if !server_mailboxes.is_empty() {
            self.broadcaster.send(
                &user_id,
                SseMessage::MailboxesChanged {
                    account_id: account_id.to_owned(),
                },
            );
        }

        // Sync each subscribed mailbox; the first failure is the result, the others still sync
        let mut failure = None;
        for mailbox in &server_mailboxes {
            if !mailbox.subscribed {
                continue;
            }
            let name = &mailbox.name;
            self.broadcaster.send(
                &user_id,
                SseMessage::SyncStarted {
                    account_id: account_id.to_owned(),
                    mailbox: name.to_owned(),
                },
            );
            let result = self
                .sync_mailbox_session(&mut session, account_id, &user_id, name)
                .await;
            self.broadcaster.send(
                &user_id,
                SseMessage::SyncCompleted {
                    account_id: account_id.to_owned(),
                    mailbox: name.to_owned(),
                },
            );
            if let Err(e) = result {
                eprintln!("[email_sync] mailbox {name} sync error: {e}");
                failure.get_or_insert_with(|| e.context(In(name.clone())));
            }
        }

        let _ = session.logout().await;
        failure.map_or(Ok(()), Err)
    }

    async fn sync_mailbox(&self, account_id: &str, mailbox: &str) -> anyhow::Result<()> {
        if self.demo_mode {
            return Ok(());
        }
        let (account, user_id) = self.load_account(account_id).await?;
        if account.is_jmap() {
            // a JMAP sync asks for the account's changes, which cost no more than one mailbox's
            return self.jmap_sync(&account, &user_id, Some(mailbox)).await;
        }
        let (mut session, user_id) = self.load_session(account_id).await?;
        self.broadcaster.send(
            &user_id,
            SseMessage::SyncStarted {
                account_id: account_id.to_owned(),
                mailbox: mailbox.to_owned(),
            },
        );
        let result = self
            .sync_mailbox_session(&mut session, account_id, &user_id, mailbox)
            .await;
        self.broadcaster.send(
            &user_id,
            SseMessage::SyncCompleted {
                account_id: account_id.to_owned(),
                mailbox: mailbox.to_owned(),
            },
        );
        let _ = session.logout().await;
        result.map_err(|e| e.context(In(mailbox.to_owned())))
    }

    // ── IMAP IDLE ─────────────────────────────────────────────────────────────

    async fn run_idle_loop(self: Arc<Self>, account_id: String) {
        if self.demo_mode {
            return;
        }
        let mut reconnect = Reconnect::new();
        let is_jmap = match self.load_account(&account_id).await {
            Ok((account, _)) => account.is_jmap(),
            Err(e) => {
                eprintln!("[idle] {account_id}: {e}");
                self.idle_tasks.lock().unwrap().remove(&account_id);
                return;
            }
        };
        if is_jmap {
            self.run_push_loop(&account_id).await;
            self.idle_tasks.lock().unwrap().remove(&account_id);
            return;
        }
        loop {
            match self.idle_once(&account_id, &mut reconnect).await {
                Ok(true) => sleep(reconnect.ended()).await,
                Ok(false) => {
                    eprintln!(
                        "[idle] {account_id}: server does not support IDLE, falling back to polling"
                    );
                    break;
                }
                Err(e) => {
                    let wait = reconnect.ended();
                    eprintln!("[idle] {account_id}: error ({e:#}), retrying in {wait:?}");
                    sleep(wait).await;
                }
            }
        }
        self.idle_tasks.lock().unwrap().remove(&account_id);
    }

    /// Opens a dedicated IMAP connection, enters IDLE on INBOX, and triggers
    /// a mailbox sync whenever the server signals a change.
    ///
    /// Returns `Ok(true)` on a clean disconnect/reconnect cycle, `Ok(false)` if
    /// the server doesn't support IDLE, and `Err` on any other failure.
    async fn idle_once(&self, account_id: &str, reconnect: &mut Reconnect) -> anyhow::Result<bool> {
        let (mut session, _user_id) = self
            .load_session_waiting(account_id, imap_client::IDLE_READ_TIMEOUT)
            .await?;

        let caps = session
            .capabilities()
            .await
            .map_err(|e| anyhow::anyhow!("CAPABILITY failed: {e}"))?;
        if !caps.has_str("IDLE") {
            return Ok(false);
        }

        session
            .select("INBOX")
            .await
            .map_err(|e| anyhow::anyhow!("SELECT INBOX failed: {e}"))?;

        let mut handle = session.idle();
        handle
            .init()
            .await
            .map_err(|e| anyhow::anyhow!("IDLE init failed: {e}"))?;
        if reconnect.opened() {
            self.trigger(account_id, EmailSyncTrigger::Mailbox("INBOX".to_owned()));
        }

        loop {
            // RFC 2177: re-issue IDLE at least every 29 minutes. We use 25 min to be safe.
            let (wait_fut, _stop_source) = handle.wait_with_timeout(Duration::from_secs(25 * 60));
            let resp = wait_fut
                .await
                .map_err(|e| anyhow::anyhow!("IDLE wait error: {e}"))?;

            match resp {
                IdleResponse::NewData(_) => {
                    let session = handle
                        .done()
                        .await
                        .map_err(|e| anyhow::anyhow!("IDLE done failed: {e}"))?;
                    handle = session.idle();
                    handle
                        .init()
                        .await
                        .map_err(|e| anyhow::anyhow!("IDLE re-init failed: {e}"))?;
                    // Only now that it listens again: what the server says between two IDLEs is told to nobody, and
                    // the sync finds it
                    self.trigger(account_id, EmailSyncTrigger::Mailbox("INBOX".to_owned()));
                }
                IdleResponse::Timeout => {
                    // Keep the connection alive by sending DONE and re-issuing IDLE
                    let session = handle
                        .done()
                        .await
                        .map_err(|e| anyhow::anyhow!("IDLE done (timeout) failed: {e}"))?;
                    handle = session.idle();
                    handle
                        .init()
                        .await
                        .map_err(|e| anyhow::anyhow!("IDLE re-init (timeout) failed: {e}"))?;
                }
                IdleResponse::ManualInterrupt => {
                    let _ = handle.done().await;
                    return Ok(true);
                }
            }
        }
    }

    async fn sync_mailbox_session(
        &self,
        session: &mut imap_client::ImapSession,
        account_id: &str,
        user_id: &str,
        mailbox: &str,
    ) -> anyhow::Result<()> {
        let unstored = self
            .sync_mailbox_list(session, account_id, user_id, mailbox)
            .await?;
        self.sync_mailbox_bodies(session, account_id, mailbox, &unstored)
            .await
    }

    /// Selects a mailbox and makes the cache list its messages as the server does: those gone, flags, new ones (their
    /// headers, newest first). The new ones that could not be stored.
    async fn sync_mailbox_list(
        &self,
        session: &mut imap_client::ImapSession,
        account_id: &str,
        user_id: &str,
        mailbox: &str,
    ) -> anyhow::Result<HashSet<u32>> {
        let lock = {
            let mut locks = self.mailbox_locks.lock().unwrap();
            let key = (account_id.to_owned(), mailbox.to_owned());
            Arc::clone(locks.entry(key).or_default())
        };
        let _one = lock.lock().await;

        // (before the server's: a message moved away in between would be stored again as a new one)
        let mut cached_uids: HashSet<u32> =
            email_db::get_cached_uids(&self.db, account_id, mailbox)
                .await?
                .into_iter()
                .collect();
        let (uidvalidity, exists) = imap_client::select_mailbox(session, mailbox).await?;
        let cached_uidvalidity =
            email_db::get_mailbox_uidvalidity(&self.db, account_id, mailbox).await?;
        let notify_new_inbox_mail =
            mailbox.eq_ignore_ascii_case("INBOX") && cached_uidvalidity == Some(uidvalidity);

        // UIDVALIDITY changed → full re-fetch
        if cached_uidvalidity.map_or(false, |v| v != uidvalidity) {
            email_db::delete_attachments_for_mailbox(&self.db, account_id, mailbox).await?;
            email_db::delete_messages_for_mailbox(&self.db, account_id, mailbox).await?;
            cached_uids.clear();
            // Delete the mailbox's entire .eml directory
            let _ = tokio::fs::remove_dir_all(mailbox_dir(
                &self.data_dir,
                MailAccountId::internal(account_id),
                mailbox,
            ))
            .await;
            self.broadcaster.send(
                user_id,
                SseMessage::EmailsRefetch {
                    account_id: account_id.to_owned(),
                    mailbox: mailbox.to_owned(),
                },
            );
        }

        email_db::upsert_mailbox(&self.db, account_id, mailbox, None, Some(uidvalidity), true)
            .await?;

        let server_uids: HashSet<u32> = imap_client::fetch_all_uids(session, exists)
            .await?
            .into_iter()
            .collect();

        // Deleted on server
        let deleted: Vec<u32> = cached_uids.difference(&server_uids).copied().collect();
        if !deleted.is_empty() {
            for &uid in &deleted {
                let _ = tokio::fs::remove_file(eml_path(
                    &self.data_dir,
                    MailAccountId::internal(account_id),
                    mailbox,
                    uid,
                ))
                .await;
            }
            email_db::delete_attachments_by_uids(&self.db, account_id, mailbox, &deleted).await?;
            email_db::delete_messages_by_uids(&self.db, account_id, mailbox, &deleted).await?;
            for uid in &deleted {
                self.broadcaster.send(
                    user_id,
                    SseMessage::EmailRemoved {
                        account_id: account_id.to_owned(),
                        uid: *uid,
                        mailbox: mailbox.to_owned(),
                    },
                );
            }
        }

        let surviving_cached_uids: Vec<u32> =
            server_uids.intersection(&cached_uids).copied().collect();
        if !surviving_cached_uids.is_empty() {
            let cached_flags =
                email_db::get_cached_message_flags(&self.db, account_id, mailbox).await?;
            for chunk in surviving_cached_uids.chunks(200) {
                let remote_flags = imap_client::fetch_message_flags(session, chunk).await?;
                for (uid, flags) in remote_flags {
                    let flags = normalize_flags(flags);
                    let cached = cached_flags.get(&uid).and_then(|f| f.as_deref());
                    if flags_match(cached, &flags) {
                        continue;
                    }

                    let flags_json = serde_json::to_string(&flags)?;
                    email_db::update_message_flags(&self.db, account_id, mailbox, uid, &flags_json)
                        .await?;
                    self.broadcaster.send(
                        user_id,
                        SseMessage::EmailUpdated {
                            account_id: account_id.to_owned(),
                            uid,
                            mailbox: mailbox.to_owned(),
                            flags,
                        },
                    );
                }
            }
        }

        // New on server — fetch headers
        let mut new_uids: Vec<u32> = server_uids.difference(&cached_uids).copied().collect();
        new_uids.sort_unstable_by(|a, b| b.cmp(a));
        let mut unstored: HashSet<u32> = HashSet::new();
        let refetch = || {
            self.broadcaster.send(
                user_id,
                SseMessage::EmailsRefetch {
                    account_id: account_id.to_owned(),
                    mailbox: mailbox.to_owned(),
                },
            );
        };
        let mut fetched_headers = false;
        let mut shown = false;
        // a few hundred at a time: a large mailbox's answer is not held at once
        for chunk in new_uids.chunks(imap_client::HEADER_FETCH_UIDS) {
            let headers = imap_client::fetch_headers(session, chunk).await?;
            fetched_headers |= !headers.is_empty();
            for h in &headers {
                // one message that cannot be stored is tried again with the next sync, the others still stored
                if let Err(e) = self
                    .store_header(account_id, user_id, mailbox, h, notify_new_inbox_mail)
                    .await
                {
                    eprintln!("[email_sync] {mailbox} UID {} not stored: {e}", h.uid);
                    unstored.insert(h.uid as u32);
                }
            }
            // the newest at once, the others when they are all there
            if fetched_headers && !shown {
                shown = true;
                refetch();
            }
        }
        if fetched_headers && new_uids.len() > imap_client::HEADER_FETCH_UIDS {
            refetch();
        }
        Ok(unstored)
    }

    /// Fetches the sources the cache of the selected mailbox still misses, but for those in `unstored`.
    async fn sync_mailbox_bodies(
        &self,
        session: &mut imap_client::ImapSession,
        account_id: &str,
        mailbox: &str,
        unstored: &HashSet<u32>,
    ) -> anyhow::Result<()> {
        // Fetch bodies + attachments eagerly for any cached messages missing them (the new ones among them),
        // a bounded number of bytes at a time: a fetch's answers are held in memory until they are stored
        let missing: Vec<(u32, Option<u64>)> =
            email_db::get_cached_uids_missing_body(&self.db, account_id, mailbox)
                .await?
                .into_iter()
                .filter(|(uid, _)| !unstored.contains(uid))
                .collect();
        // larger than a message may be (by the size the server gave): not fetched, here or later
        let (missing, too_large): (Vec<_>, Vec<_>) = missing
            .into_iter()
            .partition(|(_, size)| !size.is_some_and(|s| s > imap_client::MAX_MESSAGE_BYTES));
        if !too_large.is_empty() {
            eprintln!(
                "[email_sync] {mailbox}: {} message(s) larger than {} bytes not fetched",
                too_large.len(),
                imap_client::MAX_MESSAGE_BYTES
            );
        }

        // the first failed batch is the result, the others are still tried
        let mut failure = None;
        for batch in body_batches(&missing, BODY_BATCH_MESSAGES, BODY_BATCH_BYTES) {
            // (another sync of the mailbox may have them by now, or be at it)
            let claim = self.claim(account_id, mailbox, batch);
            let batch =
                email_db::still_missing_body(&self.db, account_id, mailbox, &claim.uids).await?;
            if batch.is_empty() {
                continue;
            }
            let fetched = match imap_client::fetch_bodies(
                session,
                &batch,
                imap_client::MAX_MESSAGE_BYTES,
                BODY_BATCH_BYTES,
            )
            .await
            {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("[email_sync] fetch_bodies error for {mailbox}: {e}");
                    failure.get_or_insert(e);
                    continue;
                }
            };
            // larger than its size said: its size recorded, so that the next syncs skip it
            for (uid, size) in fetched.oversized {
                eprintln!("[email_sync] {mailbox} UID {uid}: {size} bytes, not kept");
                email_db::set_message_size(&self.db, account_id, mailbox, uid, size).await?;
            }
            self.store_bodies(account_id, mailbox, fetched.bodies)
                .await?;
        }

        failure.map_or(Ok(()), Err)
    }

    /// Those of `uids` whose sources no other sync is fetching, kept from others until the answer is dropped.
    fn claim(&self, account_id: &str, mailbox: &str, uids: Vec<u32>) -> Claim<'_> {
        let mut all = self.fetching.lock().unwrap();
        let uids = uids
            .into_iter()
            .filter(|uid| all.insert((account_id.to_owned(), mailbox.to_owned(), *uid)))
            .collect();
        Claim {
            fetching: &self.fetching,
            account_id: account_id.to_owned(),
            mailbox: mailbox.to_owned(),
            uids,
        }
    }

    /// Drops a mailbox from the cache: its messages, their files, its row.
    pub(crate) async fn drop_mailbox(&self, account_id: &str, name: &str) -> anyhow::Result<()> {
        email_db::delete_attachments_for_mailbox(&self.db, account_id, name).await?;
        email_db::delete_messages_for_mailbox(&self.db, account_id, name).await?;
        let _ = tokio::fs::remove_dir_all(mailbox_dir(
            &self.data_dir,
            MailAccountId::internal(account_id),
            name,
        ))
        .await;
        email_db::jmap_db::delete_cached_mailbox(&self.db, account_id, name).await?;
        Ok(())
    }

    /// Caches a message's header row and addresses (both or neither); `new_email` reports it when `notify`
    /// and it is unread.
    pub(crate) async fn store_header(
        &self,
        account_id: &str,
        user_id: &str,
        mailbox: &str,
        h: &email_db::MessageHeader,
        notify: bool,
    ) -> anyhow::Result<()> {
        let subject_idx = h
            .subject
            .as_deref()
            .map(|s| self.search_mode.normalize_text(s));
        let from_idx = h
            .from_addr
            .as_deref()
            .map(|s| self.search_mode.normalize_text(s));
        let recipients = email_db::recipients_text(h.to_addrs.as_deref(), h.cc_addrs.as_deref());
        let to_idx = (h.to_addrs.is_some() || h.cc_addrs.is_some())
            .then(|| self.search_mode.normalize_text(&recipients));
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        email_db::upsert_message_header(
            &mut *tx,
            account_id,
            mailbox,
            h,
            subject_idx.as_deref(),
            from_idx.as_deref(),
            to_idx.as_deref(),
        )
        .await?;
        email_db::replace_message_addresses(
            &mut tx,
            account_id,
            mailbox,
            h.uid,
            &h.from_emails,
            &h.to_emails,
            &h.cc_emails,
        )
        .await?;
        tx.commit().await?;
        if notify
            && !h.flags.as_deref().unwrap_or_default().contains("\\Seen")
            && !self.returning.is(account_id, h)
        {
            self.broadcaster.send(
                user_id,
                SseMessage::NewEmail {
                    account_id: account_id.to_owned(),
                    uid: h.uid as u32,
                    mailbox: mailbox.to_owned(),
                    from_addr: crate::display_text::clean_opt(h.from_addr.as_deref()),
                    subject: crate::display_text::clean_opt(h.subject.as_deref()),
                },
            );
        }
        Ok(())
    }

    /// Caches the sources of messages (their `.eml` files), their search text and attachments.
    pub(crate) async fn store_bodies(
        &self,
        account_id: &str,
        mailbox: &str,
        bodies: Vec<imap_client::FetchedBody>,
    ) -> anyhow::Result<()> {
        // Write .eml files to disk first (outside the DB transaction) so the
        // SQLite write lock is held only for the fast DB writes, not file I/O.
        let mut prepared: Vec<PreparedMessage> = Vec::with_capacity(bodies.len());
        for (uid, raw_bytes, render_body, has_attach, attachments) in bodies {
            let is_encrypted = imap_client::detect_pgp_encrypted(&raw_bytes);
            // For encrypted messages, exclude body from FTS index.
            let body_idx = if is_encrypted {
                String::new()
            } else {
                self.search_mode.normalize_text(&render_body.search_text)
            };

            let path = eml_path(
                &self.data_dir,
                MailAccountId::internal(account_id),
                mailbox,
                uid,
            );
            if let Some(dir) = path.parent() {
                tokio::fs::create_dir_all(dir).await?;
            }
            let compressed = zstd::encode_all(raw_bytes.as_slice(), 6)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            tokio::fs::write(&path, compressed).await?;

            let att_params = attachments
                .into_iter()
                .map(|att| PreparedAttachment {
                    filename: att.filename.unwrap_or_else(|| "untitled".to_owned()),
                    content_type: att.content_type,
                    size: att.size,
                    part_index: att.part_index,
                    content_id: att.content_id,
                })
                .collect();

            prepared.push(PreparedMessage {
                uid,
                has_attach,
                body_idx,
                is_encrypted,
                is_signed: render_body.is_signed,
                attachments: att_params,
            });
        }

        // A sync still running when its user deleted their account (local_auth.rs) would leave these files on disk
        // for good: that deletion removes the files after the rows, so a batch that finds the account gone after
        // writing removes them itself.
        let exists = sqlx::query("SELECT 1 FROM imap_accounts WHERE account_id = ?")
            .bind(account_id)
            .fetch_optional(&self.db)
            .await?
            .is_some();
        if !exists {
            let _ = tokio::fs::remove_dir_all(account_dir(
                &self.data_dir,
                MailAccountId::internal(account_id),
            ))
            .await;
            anyhow::bail!("account {account_id} was deleted");
        }

        // Commit all DB writes for the chunk in a single transaction (one fsync
        // instead of dozens), then yield so concurrent calendar syncs can write.
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        for m in &prepared {
            email_db::update_message_body(
                &mut *tx,
                account_id,
                mailbox,
                m.uid,
                &m.body_idx,
                m.has_attach,
                m.is_encrypted,
            )
            .await?;
            email_db::upsert_message_render_body(&mut *tx, account_id, mailbox, m.uid, m.is_signed)
                .await?;
            for att in &m.attachments {
                email_db::insert_attachment(
                    &mut *tx,
                    account_id,
                    mailbox,
                    m.uid,
                    &att.filename,
                    &att.content_type,
                    att.size,
                    att.part_index as i64,
                    att.content_id.as_deref(),
                )
                .await?;
            }
        }
        tx.commit().await?;
        tokio::task::yield_now().await;
        Ok(())
    }
}

/// Messages a sync fetches the sources of (`EmailSyncManager::claim`).
struct Claim<'a> {
    fetching: &'a Mutex<HashSet<(String, String, u32)>>,
    account_id: String,
    mailbox: String,
    uids: Vec<u32>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let mut all = self.fetching.lock().unwrap();
        for uid in &self.uids {
            all.remove(&(self.account_id.clone(), self.mailbox.clone(), *uid));
        }
    }
}

struct PreparedMessage {
    uid: u32,
    has_attach: bool,
    body_idx: String,
    is_encrypted: bool,
    is_signed: bool,
    attachments: Vec<PreparedAttachment>,
}

struct PreparedAttachment {
    filename: String,
    content_type: String,
    size: i64,
    part_index: usize,
    content_id: Option<String>,
}

fn normalize_flags(mut flags: Vec<String>) -> Vec<String> {
    flags.retain(|f| !f.is_empty());
    flags.sort();
    flags.dedup();
    flags
}

fn flags_match(cached_json: Option<&str>, remote_flags: &[String]) -> bool {
    let cached_flags = cached_json
        .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
        .map(normalize_flags)
        .unwrap_or_default();
    cached_flags == remote_flags
}

fn sha2_hex(input: String) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The directory of an account's `.eml.zst` files. Only an owned (or a sync's own) account has one: the id is
/// never a path from a request.
pub fn account_dir(
    data_dir: &std::path::Path,
    account: crate::email_db::MailAccountId<'_>,
) -> std::path::PathBuf {
    data_dir.join("messages").join(account.as_str())
}

/// The directory of a mailbox's `.eml.zst` files.
pub fn mailbox_dir(
    data_dir: &std::path::Path,
    account: crate::email_db::MailAccountId<'_>,
    mailbox: &str,
) -> std::path::PathBuf {
    account_dir(data_dir, account).join(sha2_hex(mailbox.to_owned()))
}

/// Deterministic path to the compressed `.eml.zst` file for a given message.
pub fn eml_path(
    data_dir: &std::path::Path,
    account: crate::email_db::MailAccountId<'_>,
    mailbox: &str,
    uid: u32,
) -> std::path::PathBuf {
    mailbox_dir(data_dir, account, mailbox).join(format!("{uid}.eml.zst"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bodies are fetched a bounded number of bytes at a time, not only a bounded number of messages:
    /// fifty maximum-size mails are fifty fetches, not one held in memory whole.
    #[test]
    fn body_fetches_are_bounded_by_bytes() {
        let mb = 1024 * 1024;
        // small mails: by count
        let small: Vec<(u32, Option<u64>)> = (1..=120).map(|uid| (uid, Some(10_000))).collect();
        let batches = body_batches(&small, 50, 32 * mb);
        assert_eq!(
            batches.iter().map(Vec::len).collect::<Vec<_>>(),
            [50, 50, 20]
        );
        // large mails: by bytes; one above the limit, or of unknown size, alone
        let large = [
            (1, Some(20 * mb)),
            (2, Some(12 * mb)),
            (3, Some(1)),
            (4, Some(50 * mb)),
            (5, Some(1)),
            (6, None),
            (7, Some(1)),
            (8, Some(u64::MAX)),
            (9, Some(1)),
        ];
        assert_eq!(
            body_batches(&large, 50, 32 * mb),
            [
                vec![1, 2],
                vec![3],
                vec![4],
                vec![5],
                vec![6],
                vec![7],
                vec![8],
                vec![9]
            ]
        );
        let fifty_big: Vec<(u32, Option<u64>)> = (1..=50).map(|uid| (uid, Some(25 * mb))).collect();
        assert_eq!(body_batches(&fifty_big, 50, 32 * mb).len(), 50);
        assert!(body_batches(&[], 50, 32 * mb).is_empty());
    }

    /// Two syncs of a mailbox do not fetch the same sources.
    #[tokio::test]
    async fn a_source_is_fetched_by_one_sync() {
        let state = crate::jmap::api_tests::app_state().await;
        let mgr = &state.email_sync_manager;
        let first = mgr.claim("a", "INBOX", vec![3, 2]);
        assert_eq!(mgr.claim("a", "INBOX", vec![4, 3]).uids, [4]);
        assert_eq!(mgr.claim("a", "Sent", vec![3]).uids, [3]);
        drop(first);
        assert_eq!(mgr.claim("a", "INBOX", vec![4, 3]).uids, [4, 3]);
    }

    /// Connections that never last wait longer and longer; one that lasted starts over.
    #[test]
    fn a_live_connection_that_worked_is_opened_again_soon() {
        let secs = Duration::from_secs;
        let mut reconnect = Reconnect::new();
        assert!(!reconnect.opened(), "the first one asks for no sync");
        assert_eq!(reconnect.ended(), secs(5));
        assert_eq!(reconnect.ended(), secs(10), "it could not be opened");
        assert!(reconnect.opened());
        assert_eq!(reconnect.ended(), secs(20), "it broke at once");
        for _ in 0..5 {
            reconnect.ended();
        }
        assert_eq!(reconnect.ended(), secs(300));
        for _ in 0..3 {
            assert!(reconnect.opened());
            reconnect.opened = reconnect.opened.map(|at| at - secs(300));
            assert_eq!(reconnect.ended(), secs(5), "it worked for 5 minutes");
        }
    }

    #[test]
    fn flag_comparison_ignores_order_and_duplicates() {
        let remote = normalize_flags(vec![
            "\\Flagged".to_owned(),
            "\\Seen".to_owned(),
            "\\Seen".to_owned(),
        ]);

        assert!(flags_match(Some(r#"["\\Seen","\\Flagged"]"#), &remote));
        assert!(!flags_match(Some(r#"["\\Seen"]"#), &remote));
    }
}
