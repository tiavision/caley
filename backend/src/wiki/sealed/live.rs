//! People who edit a page of an encrypted wiki at the same time. Their browsers hold the shared text and put everybody's
//! changes together (Yjs; frontend/src/lib/sealed-live.ts); each change comes here encrypted with the wiki's key, once,
//! and is passed on as it is to whoever has the page open in the editor. What the server learns: who that is, and when
//! messages come and how large they are, which the browsers make alike.
//!
//! `GET /api/wiki/encrypted/live?space=&page=&key=` is a WebSocket (`page`: hazel-cms's id of it, `key`: the number of the
//! wiki's key the browser has). The server says `hello` and sends the changes so far, then what comes in. A message to
//! the server is a kind (a byte), the number of a change (4 bytes, big-endian) and a ciphertext:
//!
//! - `CHANGE`: kept and passed on. (Where someone writes is in it, too: the server is not to tell the two apart.)
//! - `WHOLE`: the text with every change up to that number, in whose place it is kept. The server asks for one (`compact`).
//! - `START`: the first change of a text nobody has typed in; of two who send one the first counts.
//!
//! One from the server is the change's number, the connection it came from (0: from before) and the ciphertext. Whoever
//! sent a change hears its number (`got`).
//!
//! The changes are in memory while someone edits and in the database about a second later, so what nobody has saved is
//! there when the next one edits the page. The last one to leave says whether anything is unsaved (`clean`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Query;
use hazel_cms::SpaceRole;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::sync::{Mutex, broadcast};
use tokio::time::Instant;

use super::{COLLECTION, generation_of, is_encrypted};
use crate::oidc::{AppState, CurrentUser};

const CHANGE: u8 = 0;
const WHOLE: u8 = 1;
const START: u8 = 2;
/// The kind and the number before a ciphertext.
const PREFIX: usize = 5;

/// How long after a change it is written to the database.
const KEEP_AFTER: Duration = Duration::from_secs(1);
/// A connection ends after this long, and the browser comes back: with a session that still is one.
const RENEW: Duration = Duration::from_secs(5 * 60);
/// Also how often it is looked up whether someone may still edit the page.
const PING: Duration = Duration::from_secs(25);
const SILENT: Duration = Duration::from_secs(60);
const SEND: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 8 << 20;
/// How much a page's changes may take, together.
const MAX_ROOM: usize = 24 << 20;
/// After so many changes, or so much of them besides the first, the server asks for the whole text in their place.
const COMPACT_AFTER: usize = 400;
const COMPACT_SIZE: usize = 1 << 20;
/// Changes that may wait for one who reads slowly. Whoever falls behind comes back for all of them.
const WAITING: usize = 128;
/// Pages one person may have open in the editor at a time.
const MAX_CONNECTIONS: usize = 50;

/// Why a connection ends, in hazel-cms's numbers, which its live editing (`@tiavision/hazel-cms-live`) goes by. After the
/// first two the browser comes back.
mod close {
    pub const RENEW: u16 = 4000;
    pub const RESTARTED: u16 = 4009;
    pub const BAD_MESSAGE: u16 = 4400;
    pub const FORBIDDEN: u16 = 4403;
    pub const GONE: u16 = 4404;
    pub const TOO_LARGE: u16 = 4413;
}

/// The pages people edit now.
#[derive(Default)]
pub struct Live {
    rooms: Mutex<HashMap<Key, Arc<Room>>>,
    connections: AtomicU32,
}

/// A space and a page in it.
type Key = (String, String);

struct Room {
    key: Key,
    now: Mutex<Now>,
    out: broadcast::Sender<Out>,
    /// Whether a task is about to write to the database.
    keeping: AtomicBool,
}

struct Item {
    seq: u32,
    from: u32,
    data: Bytes,
}

struct Now {
    doc: String,
    items: VecDeque<Item>,
    size: usize,
    last: u32,
    /// The database has the changes up to this one.
    kept: u32,
    /// The first item stands for more than the database knows.
    rewritten: bool,
    /// How many changes there were when the whole text was asked for last.
    asked: usize,
    here: BTreeMap<u32, (String, Option<String>)>,
}

#[derive(Clone)]
enum Out {
    Change {
        seq: u32,
        from: u32,
        data: Bytes,
    },
    Say(String),
    Close(u16),
    /// Somebody's rights may have changed.
    Check,
}

impl Now {
    fn push(&mut self, seq: u32, from: u32, data: Bytes) {
        self.size += data.len();
        self.last = self.last.max(seq);
        self.items.push_back(Item { seq, from, data });
    }

    /// Puts `data` in the place of the changes up to `seq`; false when those are not there (any more).
    fn replace(&mut self, seq: u32, data: Bytes) -> bool {
        if seq > self.last || self.items.front().is_none_or(|first| first.seq >= seq) {
            return false;
        }
        while let Some(first) = self.items.pop_front_if(|i| i.seq <= seq) {
            self.size -= first.data.len();
        }
        self.size += data.len();
        self.items.push_front(Item { seq, from: 0, data });
        self.kept = self.kept.min(seq - 1);
        self.rewritten = true;
        self.asked = 0;
        true
    }

    /// Whether the whole text is to be asked for.
    fn compacts(&mut self) -> bool {
        let first = self.items.front().map_or(0, |i| i.data.len());
        let much =
            self.items.len() > COMPACT_AFTER || self.size - first > COMPACT_SIZE.max(2 * first);
        // (again after some more changes: whoever was asked may be gone)
        if !much || (self.asked > 0 && self.items.len() < self.asked + 100) {
            return false;
        }
        self.asked = self.items.len();
        true
    }

    fn people(&self) -> Value {
        let person = |(n, (id, name)): (&u32, &(String, Option<String>))| json!({ "connection": n, "id": id, "name": name });
        self.here.iter().map(person).collect()
    }
}

fn new_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl Room {
    async fn load(db: &SqlitePool, key: Key) -> sqlx::Result<Room> {
        let rows: Vec<(String, u32, Vec<u8>)> = sqlx::query_as(
            "SELECT doc, seq, data FROM encrypted_wiki_live WHERE space = ? AND page = ? ORDER BY seq",
        )
        .bind(&key.0)
        .bind(&key.1)
        .fetch_all(db)
        .await?;
        let mut now = Now {
            doc: rows.first().map_or_else(new_name, |r| r.0.clone()),
            items: VecDeque::new(),
            size: 0,
            last: 0,
            kept: 0,
            rewritten: false,
            asked: 0,
            here: BTreeMap::new(),
        };
        for (_, seq, data) in rows {
            now.push(seq, 0, data.into());
        }
        now.kept = now.last;
        Ok(Room {
            key,
            now: Mutex::new(now),
            out: broadcast::Sender::new(WAITING),
            keeping: AtomicBool::new(false),
        })
    }

    async fn keep(&self, db: &SqlitePool, now: &mut Now) -> sqlx::Result<()> {
        if !now.rewritten && now.kept == now.last {
            return Ok(());
        }
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        if now.rewritten {
            let first = now.items.front().map_or(0, |i| i.seq);
            self.forget(&mut tx, first).await?;
        }
        for item in now.items.iter().filter(|i| i.seq > now.kept) {
            // (one after the first may be there: the first alone was written anew)
            sqlx::query(
                "INSERT INTO encrypted_wiki_live (space, page, doc, seq, data) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&self.key.0)
            .bind(&self.key.1)
            .bind(&now.doc)
            .bind(item.seq)
            .bind(item.data.as_ref())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        now.kept = now.last;
        now.rewritten = false;
        Ok(())
    }

    async fn forget(&self, db: &mut sqlx::SqliteConnection, up_to: u32) -> sqlx::Result<()> {
        sqlx::query("DELETE FROM encrypted_wiki_live WHERE space = ? AND page = ? AND seq <= ?")
            .bind(&self.key.0)
            .bind(&self.key.1)
            .bind(up_to)
            .execute(db)
            .await?;
        Ok(())
    }

    async fn keep_or_log(&self, db: &SqlitePool, now: &mut Now) {
        // (a wiki deleted meanwhile has no place for it)
        if let Err(e) = self.keep(db, now).await {
            eprintln!("[wiki] what was typed into an encrypted page could not be kept: {e}");
        }
    }

    fn keep_soon(self: &Arc<Self>, db: &SqlitePool) {
        if self.keeping.swap(true, Ordering::Relaxed) {
            return;
        }
        let (room, db) = (Arc::clone(self), db.clone());
        tokio::spawn(async move {
            tokio::time::sleep(KEEP_AFTER).await;
            let mut now = room.now.lock().await;
            room.keeping.store(false, Ordering::Relaxed);
            room.keep_or_log(&db, &mut now).await;
        });
    }

    /// Takes in a message of the connection `me`; the error is why it ends.
    async fn take(self: &Arc<Self>, db: &SqlitePool, me: u32, said: Bytes) -> Result<(), u16> {
        if said.len() <= PREFIX {
            return Err(close::BAD_MESSAGE);
        }
        let number = u32::from_be_bytes([said[1], said[2], said[3], said[4]]);
        let data = said.slice(PREFIX..);
        let mut now = self.now.lock().await;
        if now.size + data.len() > MAX_ROOM {
            return Err(close::TOO_LARGE);
        }
        match said[0] {
            CHANGE if now.items.is_empty() => return Err(close::RESTARTED),
            // (the text of whoever was first comes to this one as a change)
            START if !now.items.is_empty() => return Ok(()),
            CHANGE | START => {
                let seq = now.last + 1;
                now.push(seq, me, data.clone());
                let _ = self.out.send(Out::Change {
                    seq,
                    from: me,
                    data,
                });
            }
            WHOLE => {
                now.replace(number, data);
            }
            _ => return Err(close::BAD_MESSAGE),
        }
        drop(now);
        self.keep_soon(db);
        Ok(())
    }

    /// Forgets the text once its last editor has everything saved: nobody else is here, and they know all changes.
    async fn clean(&self, db: &SqlitePool, me: u32, seen: u32) {
        let mut now = self.now.lock().await;
        let alone = now.here.keys().all(|n| *n == me);
        if !alone || now.items.iter().any(|i| i.seq > seen && i.from != me) {
            return;
        }
        let forgotten = async {
            let mut db = db.acquire().await?;
            self.forget(&mut db, u32::MAX).await
        };
        if let Err(e) = forgotten.await {
            eprintln!("[wiki] a shared text that is saved stays: {e}");
            return;
        }
        now.items.clear();
        (now.size, now.last, now.kept, now.asked, now.rewritten) = (0, 0, 0, 0, false);
        now.doc = new_name();
    }
}

impl Live {
    /// Opens a page for one more person. Their number, what they are told first and what comes after it.
    async fn enter(
        &self,
        db: &SqlitePool,
        key: Key,
        user: &CurrentUser,
    ) -> sqlx::Result<(Arc<Room>, u32, Vec<Message>, broadcast::Receiver<Out>)> {
        let mut rooms = self.rooms.lock().await;
        let room = match rooms.get(&key) {
            Some(room) => Arc::clone(room),
            None => {
                let room = Arc::new(Room::load(db, key.clone()).await?);
                rooms.insert(key, Arc::clone(&room));
                room
            }
        };
        // (0 is nobody)
        let me = self.connections.fetch_add(1, Ordering::Relaxed) + 1;
        let mut now = room.now.lock().await;
        now.here
            .insert(me, (user.user_id.clone(), user.display_name.clone()));
        let _ = room.out.send(people(&now));
        let hello = json!({ "type": "hello", "doc": now.doc, "connection": me, "people": now.people(), "changes": now.items.len() });
        let mut first = vec![Message::text(hello.to_string())];
        first.extend(now.items.iter().map(|i| message(i.seq, 0, &i.data)));
        let out = room.out.subscribe();
        drop(now);
        Ok((room, me, first, out))
    }

    async fn leave(&self, db: &SqlitePool, room: &Arc<Room>, me: u32) {
        let mut rooms = self.rooms.lock().await;
        let mut now = room.now.lock().await;
        now.here.remove(&me);
        let _ = room.out.send(people(&now));
        if now.here.is_empty() {
            // kept before anyone can open it again
            room.keep_or_log(db, &mut now).await;
            if rooms.get(&room.key).is_some_and(|r| Arc::ptr_eq(r, room)) {
                rooms.remove(&room.key);
            }
        }
    }

    async fn tell(&self, space: &str, what: Out) {
        let rooms = self.rooms.lock().await;
        for room in rooms.values().filter(|r| r.key.0 == space) {
            let _ = room.out.send(what.clone());
        }
    }

    /// The wiki has a new key: everyone comes back with it, or, taken out, not at all.
    pub(super) async fn key_changed(&self, space: &str) {
        self.tell(space, Out::Close(close::RESTARTED)).await;
    }

    /// Somebody has left the wiki.
    pub(super) async fn members_changed(&self, space: &str) {
        self.tell(space, Out::Check).await;
    }

    /// Writes what was typed last to the database, before the server stops.
    pub async fn keep_all(&self, db: &SqlitePool) {
        let rooms: Vec<_> = self.rooms.lock().await.values().cloned().collect();
        for room in rooms {
            let mut now = room.now.lock().await;
            room.keep_or_log(db, &mut now).await;
        }
    }

    async fn open_by(&self, user: &str) -> usize {
        let mut n = 0;
        for room in self.rooms.lock().await.values() {
            let now = room.now.lock().await;
            n += now.here.values().filter(|(id, _)| id == user).count();
        }
        n
    }
}

fn people(now: &Now) -> Out {
    Out::Say(json!({ "type": "people", "people": now.people() }).to_string())
}

fn message(seq: u32, from: u32, data: &Bytes) -> Message {
    let mut all = Vec::with_capacity(8 + data.len());
    all.extend(seq.to_be_bytes());
    all.extend(from.to_be_bytes());
    all.extend_from_slice(data);
    Message::binary(all)
}

/// Forgets what was typed into a page that is deleted.
pub(super) async fn forget_page(db: &SqlitePool, space: &str, page: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM encrypted_wiki_live WHERE space = ? AND page = ?")
        .bind(space)
        .bind(page)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(serde::Deserialize)]
pub struct LiveQuery {
    space: String,
    page: String,
    key: i64,
}

/// Why someone may not edit the page together with others (now): for the plain request, and for an open connection.
struct Refusal(StatusCode, &'static str, u16);

async fn may_edit(state: &AppState, user: &str, q: &LiveQuery) -> anyhow::Result<Option<Refusal>> {
    let spaces = state.wiki.spaces_of(user).await?;
    let role = spaces.into_iter().find(|(s, _)| s.id == q.space);
    let Some((_, role)) = role else {
        return Ok(Some(Refusal(
            StatusCode::FORBIDDEN,
            "forbidden",
            close::FORBIDDEN,
        )));
    };
    if !is_encrypted(&state.db, &q.space).await? {
        return Ok(Some(Refusal(
            StatusCode::NOT_FOUND,
            "not_found",
            close::GONE,
        )));
    }
    if matches!(role, SpaceRole::Viewer) {
        return Ok(Some(Refusal(
            StatusCode::FORBIDDEN,
            "forbidden",
            close::FORBIDDEN,
        )));
    }
    let encoded = |s: &str| {
        percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
    };
    let path = format!(
        "/admin/api/collections/{COLLECTION}/entries/{}?space={}",
        encoded(&q.page),
        encoded(&q.space)
    );
    let (status, _) =
        crate::wiki::ask_as(&state.wiki, user, None, Method::GET, &path, None).await?;
    if status == StatusCode::NOT_FOUND {
        return Ok(Some(Refusal(status, "not_found", close::GONE)));
    }
    anyhow::ensure!(status.is_success(), "a page to edit: {status}");
    if generation_of(&state.db, &q.space).await? != Some(q.key) {
        return Ok(Some(Refusal(
            StatusCode::CONFLICT,
            super::KEY_CHANGED,
            close::RESTARTED,
        )));
    }
    Ok(None)
}

fn answer(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "code": code, "error": code }))).into_response()
}

/// Browsers let any site open a WebSocket to any other, with its cookies, and say only which site it was. (No page can
/// set `X-Forwarded-Host`: whichever proxy did, it is ours.)
fn from_here(state: &AppState, headers: &HeaderMap) -> bool {
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(site) = get("sec-fetch-site") {
        return site == "same-origin";
    }
    let Some(origin) = get("origin") else {
        return false;
    };
    let forwarded = get("x-forwarded-host").map(|h| h.split(',').next().unwrap_or_default().trim());
    origin == state.origin.public()
        || state.origin.is_request_origin(origin, headers, None, None)
        || state
            .origin
            .is_request_origin(origin, &HeaderMap::new(), forwarded, None)
}

/// The WebSocket (module docs). It is not in the API's description, which has no way to say what goes over one.
pub(super) async fn connect(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<LiveQuery>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    match may_edit(&state, &user.user_id, &q).await {
        Ok(None) => {}
        Ok(Some(Refusal(status, code, _))) => return answer(status, code),
        Err(e) => {
            eprintln!("[wiki] an encrypted page to edit together: {e}");
            return answer(StatusCode::INTERNAL_SERVER_ERROR, "failed");
        }
    }
    let Ok(ws) = ws else {
        return answer(StatusCode::UPGRADE_REQUIRED, "websocket_required");
    };
    if !from_here(&state, &headers) {
        return answer(StatusCode::FORBIDDEN, "other_origin");
    }
    if state.sealed_live.open_by(&user.user_id).await >= MAX_CONNECTIONS {
        return answer(StatusCode::TOO_MANY_REQUESTS, "too_many_connections");
    }
    ws.max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(async move |mut socket| {
            // (in a task of its own: it leaves the room whatever becomes of the connection)
            let why = serve(&state, &user, &q, &mut socket).await;
            let bye = Message::Close(Some(CloseFrame {
                code: why,
                reason: "".into(),
            }));
            let _ = tokio::time::timeout(SEND, socket.send(bye)).await;
        })
}

async fn serve(state: &AppState, user: &CurrentUser, q: &LiveQuery, socket: &mut WebSocket) -> u16 {
    let key = (q.space.clone(), q.page.clone());
    let (room, me, first, mut out) = match state.sealed_live.enter(&state.db, key, user).await {
        Ok(entered) => entered,
        Err(e) => {
            eprintln!("[wiki] an encrypted page to edit together: {e}");
            return close::RENEW;
        }
    };
    // a new key, or somebody taken out, between the first look and now
    let mut why = still(state, user, q).await;
    if why.is_none() {
        for m in first {
            if !say(socket, m).await {
                why = Some(close::RENEW);
                break;
            }
        }
    }
    let why = match why {
        Some(why) => why,
        None => exchange(state, user, q, &room, me, socket, &mut out).await,
    };
    state.sealed_live.leave(&state.db, &room, me).await;
    if why == close::GONE
        && let Err(e) = forget_page(&state.db, &q.space, &q.page).await
    {
        eprintln!("[wiki] what was typed into a deleted page stays: {e}");
    }
    why
}

/// Why the connection has to end now.
async fn still(state: &AppState, user: &CurrentUser, q: &LiveQuery) -> Option<u16> {
    match may_edit(state, &user.user_id, q).await {
        Ok(refusal) => refusal.map(|r| r.2),
        Err(e) => {
            eprintln!("[wiki] an encrypted page to edit together: {e}");
            Some(close::RENEW)
        }
    }
}

async fn say(socket: &mut WebSocket, m: Message) -> bool {
    matches!(tokio::time::timeout(SEND, socket.send(m)).await, Ok(Ok(())))
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Said {
    /// Whoever says it has nothing unsaved, having seen the changes up to this one.
    Clean { seq: u32 },
}

async fn exchange(
    state: &AppState,
    user: &CurrentUser,
    q: &LiveQuery,
    room: &Arc<Room>,
    me: u32,
    socket: &mut WebSocket,
    out: &mut broadcast::Receiver<Out>,
) -> u16 {
    let ends = Instant::now() + RENEW;
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval_at(heard + PING, PING);
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(ends) => return close::RENEW,
            _ = ping.tick() => {
                if heard.elapsed() > SILENT || !say(socket, Message::Ping(Bytes::new())).await {
                    return close::RENEW;
                }
                if let Some(why) = still(state, user, q).await {
                    return why;
                }
            }
            news = out.recv() => {
                let m = match news {
                    Ok(Out::Change { seq, from, .. }) if from == me => {
                        Message::text(json!({ "type": "got", "seq": seq }).to_string())
                    }
                    Ok(Out::Change { seq, from, data }) => message(seq, from, &data),
                    Ok(Out::Say(text)) => Message::text(text),
                    Ok(Out::Close(why)) => return why,
                    Ok(Out::Check) => {
                        if let Some(why) = still(state, user, q).await {
                            return why;
                        }
                        continue;
                    }
                    Err(_) => return close::RENEW,
                };
                if !say(socket, m).await {
                    return close::RENEW;
                }
            }
            said = socket.recv() => {
                heard = Instant::now();
                match said {
                    Some(Ok(Message::Binary(said))) => {
                        if let Err(why) = room.take(&state.db, me, said).await {
                            return why;
                        }
                        let asks = room.now.lock().await.compacts();
                        if asks && !say(socket, Message::text(r#"{"type":"compact"}"#)).await {
                            return close::RENEW;
                        }
                    }
                    Some(Ok(Message::Text(said))) => match serde_json::from_str(&said) {
                        Ok(Said::Clean { seq }) => room.clean(&state.db, me, seq).await,
                        Err(_) => return close::BAD_MESSAGE,
                    },
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return close::RENEW,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(changes: u32) -> Now {
        let mut now = Now {
            doc: String::new(),
            items: VecDeque::new(),
            size: 0,
            last: 0,
            kept: 0,
            rewritten: false,
            asked: 0,
            here: BTreeMap::new(),
        };
        for seq in 1..=changes {
            now.push(seq, 1, Bytes::from_static(b"12345"));
        }
        now
    }

    #[test]
    fn the_whole_text_takes_the_place_of_changes() {
        let mut n = now(5);
        n.kept = 5;
        assert!(
            !n.replace(6, Bytes::from_static(b"x")),
            "of what is to come"
        );
        assert!(n.replace(3, Bytes::from_static(b"abc")));
        let seqs = |n: &Now| n.items.iter().map(|i| i.seq).collect::<Vec<_>>();
        assert_eq!((seqs(&n), n.size, n.last), (vec![3, 4, 5], 13, 5));
        assert!((n.kept, n.rewritten) == (2, true));
        assert!(
            !n.replace(3, Bytes::from_static(b"x")),
            "of what one stands for"
        );
        assert!(n.replace(5, Bytes::from_static(b"y")));
        assert_eq!((seqs(&n), n.size), (vec![5], 1));
    }

    #[test]
    fn it_is_asked_for_now_and_then() {
        let mut n = now(COMPACT_AFTER as u32);
        assert!(!n.compacts());
        n.push(401, 1, Bytes::from_static(b"x"));
        assert!(n.compacts() && !n.compacts());
        for seq in 402..=501 {
            n.push(seq, 1, Bytes::from_static(b"x"));
        }
        assert!(n.compacts(), "again, of whoever is there now");
        n = now(1);
        n.push(2, 1, vec![0; COMPACT_SIZE + 1].into());
        assert!(n.compacts());
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod relay_tests;
