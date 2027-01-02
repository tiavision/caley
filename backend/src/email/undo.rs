//! Taking back a move, a deletion (a move to the trash) or a spam report. The change is made at once, as ever; its
//! answer names what was done (`undo`), and `POST /email/messages/undo` with that moves the messages back. What was
//! done is kept in memory for ten minutes, so nothing can be undone past a restart.
//!
//! A moved message has a new UID that IMAP servers need not tell. It is looked for in the mailbox it went to: by its
//! Message-ID, sender and Date together (a Message-ID alone is whatever a sender writes), the newest that has them. A
//! JMAP email keeps its id.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::Deserialize;
use serde_json::{Map, Value};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::messages::{BulkResult, MessageRef};
use crate::api::ApiError;
use crate::email_db::{self, jmap_db};
use crate::email_sync::EmailSyncTrigger;
use crate::imap_client;
use crate::jmap::pointer_escape;
use crate::oidc::{AppState, CurrentUser};

const KEPT: Duration = Duration::from_secs(600);
/// How long after a move the cache may not have the message in its new mailbox yet: that one's sync has been asked for,
/// but may wait for another.
const ARRIVING: Duration = Duration::from_secs(60);
/// The most changes remembered for one user (the oldest go first).
const MOST: usize = 20;
/// Among how many of the newest messages of a mailbox a moved one is looked for when its Message-ID does not find it.
const NEWEST: usize = 100;

/// What a message is known by wherever it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Identity {
    message_id: Option<String>,
    from_addr: Option<String>,
    sent_at: Option<i64>,
}

impl Identity {
    /// Of the bare Message-ID and address: rows cached by an earlier version, and the demo's, write them otherwise.
    fn new(message_id: Option<&str>, from_addr: Option<&str>, sent_at: Option<i64>) -> Self {
        let bare = |s: &str| s.trim().trim_matches(['<', '>']).to_owned();
        Self {
            message_id: message_id.map(bare),
            from_addr: from_addr.map(|from| {
                let address = from.rsplit_once('<').map_or(from, |(_, address)| address);
                bare(address).to_lowercase()
            }),
            sent_at,
        }
    }

    fn of_row(m: &email_db::MessageRow) -> Self {
        Self::new(m.message_id.as_deref(), m.from_addr.as_deref(), m.sent_at)
    }

    pub(crate) fn of_header(h: &email_db::MessageHeader) -> Self {
        Self::new(h.message_id.as_deref(), h.from_addr.as_deref(), h.sent_at)
    }
}

/// A message that was moved.
#[derive(Clone)]
pub(crate) struct Moved {
    /// where it was
    pub from: MessageRef,
    /// the mailbox it went to
    pub dest: String,
    identity: Identity,
    /// its id on a JMAP server
    email_id: Option<String>,
    /// it was in `dest` as well (JMAP), and stays there
    in_dest: bool,
    /// a spam report's keywords as they were before: ($Junk, $NotJunk)
    keywords: Option<(bool, bool)>,
}

impl Moved {
    /// The keywords to set and to clear so that they are as before.
    fn keywords_back(&self) -> Option<(Vec<&'static str>, Vec<&'static str>)> {
        let (junk, not_junk) = self.keywords?;
        Some([("$Junk", junk), ("$NotJunk", not_junk)].into_iter().fold(
            Default::default(),
            |(mut set, mut clear), (k, was)| {
                if was { &mut set } else { &mut clear }.push(k);
                (set, clear)
            },
        ))
    }
}

/// What a cached message is before it is moved to `dest`; `None` when it could not be found again there.
pub(super) async fn before(
    state: &AppState,
    account: &email_db::ImapAccountRow,
    m: &MessageRef,
    dest: &str,
    report: bool,
) -> Option<Moved> {
    if m.mailbox == dest {
        return None;
    }
    let row = email_db::get_message(&state.db, account.id(), &m.mailbox, m.uid)
        .await
        .ok()??;
    let (mut email_id, mut in_dest) = (None, false);
    if account.is_jmap() {
        let id = jmap_db::jmap_message(&state.db, &account.account_id, &m.mailbox, m.uid)
            .await
            .ok()??
            .0;
        in_dest = jmap_db::jmap_memberships(&state.db, &account.account_id, &id)
            .await
            .ok()?
            .iter()
            .any(|(mailbox, _)| mailbox == dest);
        email_id = Some(id);
    }
    let has = |flag: &str| {
        row.flags
            .as_deref()
            .and_then(|f| serde_json::from_str::<Vec<String>>(f).ok())
            .is_some_and(|f| f.iter().any(|f| f.eq_ignore_ascii_case(flag)))
    };
    Some(Moved {
        from: m.clone(),
        dest: dest.to_owned(),
        identity: Identity::of_row(&row),
        email_id,
        in_dest,
        keywords: report.then(|| (has("$Junk"), has("$NotJunk"))),
    })
}

struct Kept {
    user_id: String,
    id: String,
    at: Instant,
    moved: Vec<Moved>,
}

/// The changes that can be undone.
#[derive(Default)]
pub struct Undos(Mutex<Vec<Kept>>);

impl Undos {
    /// Keeps what was moved and answers the name it is undone by; `None` when nothing was.
    pub(super) fn keep(&self, user_id: &str, moved: Vec<Moved>) -> Option<String> {
        if moved.is_empty() {
            return None;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut kept = self.0.lock().unwrap();
        kept.retain(|k| k.at.elapsed() < KEPT);
        if kept.iter().filter(|k| k.user_id == user_id).count() >= MOST
            && let Some(oldest) = kept.iter().position(|k| k.user_id == user_id)
        {
            kept.remove(oldest);
        }
        kept.push(Kept {
            user_id: user_id.to_owned(),
            id: id.clone(),
            at: Instant::now(),
            moved,
        });
        Some(id)
    }

    /// Whether a message with this bare Message-ID was moved a moment ago (`ARRIVING`): its new mailbox may not
    /// have been synced yet.
    pub(super) fn just_moved(&self, user_id: &str, mid: &str) -> bool {
        let kept = self.0.lock().unwrap();
        kept.iter()
            .filter(|k| k.user_id == user_id && k.at.elapsed() < ARRIVING)
            .flat_map(|k| &k.moved)
            .any(|m| m.identity.message_id.as_deref() == Some(mid))
    }

    /// The change `id` of this user, once.
    fn take(&self, user_id: &str, id: &str) -> Option<Vec<Moved>> {
        let mut kept = self.0.lock().unwrap();
        kept.retain(|k| k.at.elapsed() < KEPT);
        let at = kept
            .iter()
            .position(|k| k.user_id == user_id && k.id == id)?;
        Some(kept.remove(at).moved)
    }
}

/// The messages on their way back to where they were: the sync that finds one there announces no new mail.
#[derive(Default)]
pub(crate) struct Returning(Mutex<HashMap<(String, Identity), Instant>>);

impl Returning {
    fn expect(&self, account_id: &str, identity: &Identity) {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, at| at.elapsed() < KEPT);
        all.insert((account_id.to_owned(), identity.clone()), Instant::now());
    }

    /// Whether a message of the account with this bare Message-ID was moved back a moment ago (`ARRIVING`).
    pub(super) fn just_moved(&self, account_id: &str, mid: &str) -> bool {
        let all = self.0.lock().unwrap();
        all.iter().any(|((account, identity), at)| {
            account == account_id
                && identity.message_id.as_deref() == Some(mid)
                && at.elapsed() < ARRIVING
        })
    }

    pub(crate) fn is(&self, account_id: &str, h: &email_db::MessageHeader) -> bool {
        let all = self.0.lock().unwrap();
        !all.is_empty()
            && all
                .get(&(account_id.to_owned(), Identity::of_header(h)))
                .is_some_and(|at| at.elapsed() < KEPT)
    }
}

/// Names a change to undo.
#[derive(Deserialize, ToSchema)]
pub struct UndoBody {
    /// `undo` of the change's answer
    pub undo: String,
}

/// Moves the messages of a move, a deletion or a spam report back to where they were (once, within ten minutes).
/// `failed`: the ones that could not be found or moved, by where they were. `email_removed` and `emails_refetch` report
/// the others; they have new UIDs.
#[utoipa::path(
    post,
    path = "/email/messages/undo",
    request_body = UndoBody,
    responses(
        (status = 200, body = BulkResult),
        (status = 404, body = ApiError, description = "`too_late`: no such change, or not any more")
    )
)]
pub async fn undo_messages(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<UndoBody>,
) -> Response {
    let Some(moved) = state.undos.take(&user.user_id, &body.undo) else {
        return (StatusCode::NOT_FOUND, Json(ApiError::new("too_late"))).into_response();
    };
    let mut accounts: Vec<(String, Vec<Moved>)> = Vec::new();
    for m in moved {
        match accounts.iter_mut().find(|(id, _)| *id == m.from.account_id) {
            Some((_, list)) => list.push(m),
            None => accounts.push((m.from.account_id.clone(), vec![m])),
        }
    }
    let mut failed = Vec::new();
    for (account_id, moved) in accounts {
        // (the account may be gone by now)
        let Ok(account) = super::owned_account(&state, &user.user_id, &account_id).await else {
            failed.extend(moved.into_iter().map(|m| m.from));
            continue;
        };
        let back = move_back(&state, &user.user_id, &account, &moved).await;
        let back = back.unwrap_or_else(|e| {
            eprintln!("[email] undoing a move: {e:#}");
            HashSet::new()
        });
        failed.extend(
            moved
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !back.contains(i))
                .map(|(_, m)| m.from),
        );
    }
    let none = BulkResult {
        failed,
        undo: None,
        moved: 0,
    };
    Json(none).into_response()
}

/// Moves an account's messages back: the indices of those that are.
async fn move_back(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    moved: &[Moved],
) -> anyhow::Result<HashSet<usize>> {
    if state.demo_mode {
        return demo_back(state, user_id, account, moved).await;
    }
    let manager = &state.email_sync_manager;
    for m in moved {
        manager.returning.expect(&account.account_id, &m.identity);
    }
    if account.is_jmap() {
        let back = jmap_back(state, user_id, account, moved).await;
        manager.trigger(&account.account_id, EmailSyncTrigger::Full);
        return back;
    }
    let mut session = imap_client::connect(
        &manager.servers,
        &account.host,
        account.port as u16,
        &account.username,
        &account.password,
    )
    .await?;
    let mut back = HashSet::new();
    let dests: HashSet<&str> = moved.iter().map(|m| m.dest.as_str()).collect();
    for dest in dests {
        if let Err(e) = imap_back(
            state,
            user_id,
            account,
            &mut session,
            dest,
            moved,
            &mut back,
        )
        .await
        {
            eprintln!("[email] undoing a move to {dest}: {e:#}");
        }
    }
    let _ = session.logout().await;
    let sources: HashSet<&str> = moved.iter().map(|m| m.from.mailbox.as_str()).collect();
    for mailbox in sources {
        manager.trigger(
            &account.account_id,
            EmailSyncTrigger::Mailbox(mailbox.to_owned()),
        );
    }
    Ok(back)
}

/// Moves the messages that went to `dest` back over IMAP, noting each in `back`.
async fn imap_back(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    session: &mut imap_client::ImapSession,
    dest: &str,
    moved: &[Moved],
    back: &mut HashSet<usize>,
) -> anyhow::Result<()> {
    let (_, exists) = imap_client::select_mailbox(session, dest).await?;
    let mut wanted: Vec<usize> = (0..moved.len())
        .filter(|&i| moved[i].dest == dest)
        .collect();
    let mut found: Vec<(usize, u32)> = Vec::new();
    let mut candidates = Vec::new();
    for &i in &wanted {
        if let Some(id) = &moved[i].identity.message_id {
            // (one the server cannot be asked for is looked for among the newest)
            candidates.extend(
                imap_client::search_message_id(session, id)
                    .await
                    .unwrap_or_default(),
            );
        }
    }
    for newest in [false, true] {
        if newest && !wanted.is_empty() {
            candidates = imap_client::fetch_all_uids(session, exists).await?;
            candidates.sort_unstable_by(|a, b| b.cmp(a));
            candidates.truncate(wanted.len() + NEWEST);
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut headers = Vec::new();
        for chunk in candidates.chunks(imap_client::HEADER_FETCH_UIDS) {
            headers.extend(imap_client::fetch_headers(session, chunk).await?);
        }
        headers.sort_unstable_by_key(|h| std::cmp::Reverse(h.uid));
        wanted.retain(|&i| {
            let hit = headers.iter().find(|h| {
                Identity::of_header(h) == moved[i].identity
                    && !found.iter().any(|(_, uid)| i64::from(*uid) == h.uid)
            });
            if let Some(h) = hit {
                found.push((i, h.uid as u32));
            }
            hit.is_none()
        });
        candidates.clear();
    }
    let mut gone = Vec::new();
    for (i, uid) in found {
        if let Some((set, clear)) = moved[i].keywords_back() {
            // (a server that keeps no keywords has none to put right)
            for (flags, on) in [(set, true), (clear, false)] {
                if !flags.is_empty() {
                    let _ = imap_client::set_flags(session, uid, &flags, on).await;
                }
            }
        }
        match imap_client::move_message_on_server(session, uid, &moved[i].from.mailbox).await {
            Ok(()) => {
                back.insert(i);
                gone.push(uid);
            }
            Err(e) => eprintln!("[email] undoing the move of {dest} {uid}: {e}"),
        }
    }
    super::messages::remove_cached(state, user_id, account.id(), dest, &gone).await;
    Ok(())
}

async fn jmap_back(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    moved: &[Moved],
) -> anyhow::Result<HashSet<usize>> {
    let client = state
        .email_sync_manager
        .jmap_client(account, user_id)
        .await?;
    let mut update = Map::new();
    let mut back: HashMap<String, usize> = HashMap::new();
    for (i, m) in moved.iter().enumerate() {
        let id = |name| jmap_db::jmap_mailbox_id(&state.db, &account.account_id, name);
        let (Some(email_id), Some(from), Some(dest)) =
            (&m.email_id, id(&m.from.mailbox).await?, id(&m.dest).await?)
        else {
            continue;
        };
        let mut patch = Map::new();
        patch.insert(
            format!("mailboxIds/{}", pointer_escape(&from)),
            Value::Bool(true),
        );
        if !m.in_dest {
            patch.insert(format!("mailboxIds/{}", pointer_escape(&dest)), Value::Null);
        }
        if let Some((set, clear)) = m.keywords_back() {
            for (flags, value) in [(set, Value::Bool(true)), (clear, Value::Null)] {
                for keyword in flags.iter().filter_map(|f| crate::jmap::flag_to_keyword(f)) {
                    patch.insert(
                        format!("keywords/{}", pointer_escape(&keyword)),
                        value.clone(),
                    );
                }
            }
        }
        update.insert(email_id.clone(), Value::Object(patch));
        back.insert(email_id.clone(), i);
    }
    for (id, reason) in client.set_emails(update, Vec::new()).await? {
        eprintln!("[email] undoing the move of {id}: {reason}");
        back.remove(&id);
    }
    Ok(back.into_values().collect())
}

/// Demo mode has the messages in the cache alone.
async fn demo_back(
    state: &AppState,
    user_id: &str,
    account: &email_db::ImapAccountRow,
    moved: &[Moved],
) -> anyhow::Result<HashSet<usize>> {
    let mut back = HashSet::new();
    for (i, m) in moved.iter().enumerate() {
        let uids = email_db::get_cached_uids(&state.db, &account.account_id, &m.dest).await?;
        let mut newest: Vec<u32> = uids.into_iter().collect();
        newest.sort_unstable_by(|a, b| b.cmp(a));
        for uid in newest {
            let row = email_db::get_message(&state.db, account.id(), &m.dest, uid).await?;
            if row.is_some_and(|row| Identity::of_row(&row) == m.identity) {
                let from = MessageRef {
                    account_id: account.account_id.clone(),
                    mailbox: m.dest.clone(),
                    uid,
                };
                super::messages::demo_move(state, user_id, account, &from, &m.from.mailbox).await?;
                super::messages::remove_cached(state, user_id, account.id(), &m.dest, &[uid]).await;
                back.insert(i);
                break;
            }
        }
    }
    Ok(back)
}

/// This file's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(undo_messages))
}

#[cfg(test)]
#[path = "undo_tests.rs"]
pub(crate) mod tests;
