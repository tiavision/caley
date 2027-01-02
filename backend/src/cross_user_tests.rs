//! One user must never read, change, delete or take over another user's data through the API.
//!
//! The whole `/api` router runs here with two users: Alice, whose data is seeded (mail account, message and its
//! file, identity, virtual folder, CalDAV account, calendar, event, task, address book, contact, passkey, OpenPGP key and
//! vault, push subscription), and Mallory, who calls every route naming Alice's ids. After each call
//!
//! - the response must not contain Alice's data (every seeded text carries [`SECRET`]), and
//! - every row of Alice's (any table, found by its `user_id`, account, folder or credential columns) and every file
//!   of her account must be as it was.
//!
//! Every route of the OpenAPI spec must be listed: in [`cases`] (called with Alice's ids) or in [`NO_FOREIGN_IDS`]
//! (it names nothing another user could own, with the reason). A new route fails [`every_route_is_covered`] until it
//! is one or the other, so its cross-user behaviour is decided when it is added.
//!
//! The ownership rules the routes follow (see `email_db::MailAccountId`, `db::CalDavAccountId`): a handler turns an
//! id from a request into an account only through `email::owned_account` / `calendar::owned_account`, the
//! functions that read or change an account's data take the proof that gives, and an upsert of a row with a
//! client-named id never updates another user's row (`email_db::NotOwned`). [`handlers_never_skip_the_check`] keeps
//! the unchecked constructors out of the handler modules.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::Row;
use tower::ServiceExt;

use crate::db::{self, CalDavAccountId};
use crate::email_db::{self, AccountProtocol, MailAccountId};
use crate::oidc::AppState;

const ALICE: &str = "alice@cal.example.com";
const MALLORY: &str = "mallory@cal.example.com";
/// In every text of Alice's: no answer to Mallory may contain it.
const SECRET: &str = "ALICESECRET";

const A_MAIL: &str = "alice-mail";
const A_CAL: &str = "alice-cal";
const A_IDENTITY: &str = "alice-identity";
const A_FOLDER: &str = "alice-folder";
const A_CRED: &str = "alice-cred";
const A_TASK: &str = "/cal/t1.ics";
const A_ENDPOINT: &str = "https://push.example/alice";
const A_AGENT: &str = "alice-agent";
const A_PHONE: &str = "alice-phone";
const A_STORAGE: &str = "alice-storage";
const A_LINK: &str = "alicelink";
const A_OUTGOING: &str = "alice-outgoing";
const M_MAIL: &str = "mallory-mail";
const M_CAL: &str = "mallory-cal";

/// The routes that take no id of anything a user owns: what they read or change is the caller's own by their user
/// id alone. (Each with why; a route that takes an id belongs in [`cases`].)
const NO_FOREIGN_IDS: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/storage/link",
        "puts the file on the caller's own storage, named by none",
    ),
    ("PUT", "/email/conversations", "the caller's own setting"),
    (
        "GET",
        "/email/account/error",
        "the caller's own session (its last failed sign-in at a mail server)",
    ),
    (
        "DELETE",
        "/email/account/error",
        "the caller's own session (its last failed sign-in at a mail server)",
    ),
    (
        "POST",
        "/wiki/encrypted",
        "makes a wiki of the caller's own, whose id the server chooses",
    ),
    ("GET", "/auth/config", "public, no user data"),
    ("GET", "/auth/app", "public, no user data"),
    ("POST", "/diagram", "draws the text sent, no user data"),
    (
        "POST",
        "/public/diagram",
        "public pages only (wiki::tests::diagrams_of_public_pages)",
    ),
    (
        "GET",
        "/agents/request",
        "describes the agent that asks, no user data",
    ),
    (
        "PUT",
        "/last-page",
        "the caller's own session (the app page shown last)",
    ),
    (
        "GET",
        "/events/stream",
        "the caller's channel (SseBroadcaster is keyed by user id); a stream, never ends",
    ),
    (
        "GET",
        "/email/autodiscover",
        "looks up an address's servers, no user data",
    ),
    (
        "POST",
        "/settings",
        "the caller's own `{user_id}:default` CalDAV account; tests the connection first",
    ),
    (
        "POST",
        "/webauthn/register/start",
        "the caller's own credentials (the challenge excludes them)",
    ),
    (
        "POST",
        "/webauthn/register/finish",
        "needs the session's registration; a credential id of another user's is refused by \
         store_webauthn_credential (passkey_ids_are_never_taken_over)",
    ),
    (
        "POST",
        "/webauthn/authenticate/finish",
        "needs the session's challenge, made for the caller's credentials",
    ),
    (
        "POST",
        "/notifications/test",
        "sends to the caller's own devices",
    ),
    ("GET", "/notifications/vapid", "the server's public key"),
    (
        "DELETE",
        "/account",
        "deletes the caller (called last in the run, after every case)",
    ),
];

#[derive(Clone)]
pub(crate) enum Payload {
    None,
    Json(Value),
    Form(String),
    Multipart(Vec<(&'static str, String)>),
}

pub(crate) struct Case {
    method: Method,
    /// with its query
    uri: String,
    payload: Payload,
}

pub(crate) fn case(method: &str, uri: impl Into<String>, payload: Payload) -> Case {
    Case {
        method: method.parse().unwrap(),
        uri: uri.into(),
        payload,
    }
}

pub(crate) fn form(pairs: &[(&str, &str)]) -> Payload {
    Payload::Form(
        pairs
            .iter()
            .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
            .collect::<Vec<_>>()
            .join("&"),
    )
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

const MSG: &str = "account_id=alice-mail&mailbox=INBOX&uid=1";
const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:ev1\r\nDTSTART:20260105T100000Z\r\n\
    DTEND:20260105T110000Z\r\nSUMMARY:ALICESECRET event\r\nATTENDEE:mailto:guest@alice.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
/// What Mallory uploads (her own text: an answer may show it)
const MALLORY_ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:ev1\r\nDTSTART:20260105T100000Z\r\n\
    DTEND:20260105T110000Z\r\nSUMMARY:Mallory event\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

/// An invitation to an event of the UID of Alice's, with every address there is as its guest.
const MALLORY_INVITATION: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:ev1\r\n\
    DTSTAMP:20300101T000000Z\r\nSEQUENCE:9\r\nDTSTART:20260105T100000Z\r\nDTEND:20260105T110000Z\r\nSUMMARY:Mallory event\r\n\
    ORGANIZER:mailto:eve@example.com\r\nATTENDEE:mailto:alice@example.com\r\nATTENDEE:mailto:m@example.com\r\n\
    END:VEVENT\r\nEND:VCALENDAR\r\n";

/// Mallory's calls, each naming Alice's ids (or nothing, for the lists: they must not show Alice's data).
fn cases() -> Vec<Case> {
    let msg_ref = json!({ "account_id": A_MAIL, "mailbox": "INBOX", "uid": 1 });
    let device = json!({
        "cred_id": A_CRED, "public_jwk": {}, "encrypted_private_jwk": "x", "private_iv": "x",
        "prf_salt": "x", "hkdf_salt": "x", "pairing_nonce": "x",
    });
    let wrap = json!({ "cred_id": A_CRED, "ephemeral_public_jwk": {}, "hkdf_salt": "x", "iv": "x", "ciphertext": "x" });
    let account_body = |extra: Value| {
        let mut b = json!({
            "account_id": A_MAIL, "display_name": "Mallory", "host": "127.0.0.1", "port": 1,
            "username": "mallory", "password": "pw",
        });
        b.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        Payload::Json(b)
    };
    let caldav_form = |id: &str| {
        form(&[
            ("account_id", id),
            ("caldav_base_url", "http://127.0.0.1:1/"),
            ("caldav_username", "mallory"),
            ("caldav_password", "pw"),
        ])
    };
    let event_form = |account_id: &str, original: Option<&str>| {
        let mut f = vec![
            ("uid", "ev1"),
            ("summary", "Mallory"),
            ("description", ""),
            ("location", ""),
            ("date", "2026-01-05"),
            ("calendar_href", "/cal/"),
            ("account_id", account_id),
        ];
        if let Some(o) = original {
            f.push(("original_account_id", o));
            f.push(("original_calendar_href", "/cal/"));
        }
        form(&f)
    };
    vec![
        // ── notices ──
        case("GET", "/api/notices", Payload::None),
        case(
            "DELETE",
            format!("/api/notice?kind=mail&subject={A_MAIL}"),
            Payload::None,
        ),
        case(
            "POST",
            format!("/api/notice/retry?kind=mail&subject={A_MAIL}"),
            Payload::None,
        ),
        // ── connected AI agents ──
        case("GET", "/api/agents", Payload::None),
        case(
            "PUT",
            "/api/agent",
            Payload::Json(
                json!({ "id": A_AGENT, "access": { "wikis": [{ "space": "home", "add": true }] } }),
            ),
        ),
        case("DELETE", format!("/api/agent?id={A_AGENT}"), Payload::None),
        case("GET", format!("/api/agent/log?id={A_AGENT}"), Payload::None),
        // (no such agent: nothing is connected)
        case(
            "POST",
            "/api/agents/connect",
            Payload::Json(json!({ "ask": {}, "access": { "all_wikis": true } })),
        ),
        // ── phones signed in ──
        case("GET", "/api/app-sign-ins", Payload::None),
        case(
            "DELETE",
            format!("/api/app-sign-in?id={A_PHONE}"),
            Payload::None,
        ),
        // ── mail accounts ──
        case("GET", "/api/email/accounts", Payload::None),
        case("POST", "/api/email/account", account_body(json!({}))),
        case("PUT", "/api/email/account", account_body(json!({}))),
        case(
            "PUT",
            "/api/email/account",
            account_body(json!({ "authserv_id": "mx.mallory.example" })),
        ),
        case(
            "POST",
            "/api/email/account",
            account_body(json!({
                "protocol": "jmap", "auth": "oauth", "jmap_url": "https://jmap.example/",
                "oauth_client_id": "c", "authorize": true,
            })),
        ),
        case(
            "PUT",
            "/api/email/accounts/order",
            Payload::Json(json!({ "order": [A_MAIL] })),
        ),
        case(
            "PUT",
            "/api/email/accounts/order",
            Payload::Json(json!({ "order": [M_MAIL, A_MAIL] })),
        ),
        case(
            "DELETE",
            format!("/api/email/account?account_id={A_MAIL}"),
            Payload::None,
        ),
        case("DELETE", "/api/email/account?account_id=..", Payload::None),
        case("DELETE", "/api/email/account?account_id=", Payload::None),
        case(
            "GET",
            format!("/api/email/mailboxes?account_id={A_MAIL}"),
            Payload::None,
        ),
        case(
            "PUT",
            "/api/email/mailbox/unread",
            Payload::Json(json!({ "account_id": A_MAIL, "mailbox": "INBOX", "show": false })),
        ),
        case(
            "POST",
            format!("/api/email/sync?account_id={A_MAIL}&mailbox=INBOX"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/export?account_id={A_MAIL}"),
            Payload::None,
        ),
        case("GET", "/api/email/unread-counts", Payload::None),
        case(
            "GET",
            format!("/api/email/account/authserv?account_id={A_MAIL}"),
            Payload::None,
        ),
        // ── messages ──
        case(
            "GET",
            format!("/api/email/messages?account_id={A_MAIL}&mailbox=INBOX"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/messages?account_id={A_MAIL}&mailbox=INBOX&offset=0"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/messages?folder_id={A_FOLDER}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/messages?account_id={A_MAIL}&mailbox=INBOX&conversations=true"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/messages?folder_id={A_FOLDER}&conversations=true"),
            Payload::None,
        ),
        case("GET", format!("/api/email/message?{MSG}"), Payload::None),
        case(
            "GET",
            format!("/api/email/message/raw?{MSG}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/message/raw?{MSG}&omit=10"),
            Payload::None,
        ),
        case("GET", format!("/api/email/raw?{MSG}"), Payload::None),
        case("GET", format!("/api/email/thread?{MSG}"), Payload::None),
        case(
            "GET",
            format!("/api/email/thread-events?{MSG}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/message-events?{MSG}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/attachment?{MSG}&filename=secret.txt"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/proxy-image?{MSG}&cid=cid1"),
            Payload::None,
        ),
        case("DELETE", format!("/api/email/message?{MSG}"), Payload::None),
        case(
            "PATCH",
            "/api/email/message/flags",
            Payload::Json(
                json!({ "account_id": A_MAIL, "mailbox": "INBOX", "uid": 1, "flags": ["\\Seen"], "set": true }),
            ),
        ),
        case(
            "POST",
            "/api/email/message/move",
            Payload::Json(
                json!({ "account_id": A_MAIL, "mailbox": "INBOX", "uid": 1, "dest_mailbox": "Trash" }),
            ),
        ),
        case(
            "PATCH",
            "/api/email/messages/flags",
            Payload::Json(json!({ "messages": [msg_ref], "flags": ["\\Seen"], "set": true })),
        ),
        case(
            "POST",
            "/api/email/messages/move",
            Payload::Json(
                json!({ "messages": [{ "account_id": A_MAIL, "mailbox": "INBOX", "uid": 1, "dest_mailbox": "Trash" }] }),
            ),
        ),
        case(
            "POST",
            "/api/email/messages/delete",
            Payload::Json(json!({ "messages": [msg_ref] })),
        ),
        case(
            "POST",
            "/api/email/messages/spam",
            Payload::Json(json!({ "messages": [msg_ref], "spam": true })),
        ),
        // (named by what a change of Alice's answered, which nobody else gets)
        case(
            "POST",
            "/api/email/messages/undo",
            Payload::Json(json!({ "undo": A_IDENTITY })),
        ),
        case(
            "DELETE",
            format!("/api/email/outgoing?id={A_OUTGOING}"),
            Payload::None,
        ),
        case(
            "POST",
            "/api/email/trash/empty",
            Payload::Json(json!({ "account_id": A_MAIL, "mailbox": "Trash", "days": 0 })),
        ),
        case(
            "GET",
            format!("/api/email/search?q={SECRET}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/search?q={SECRET}&account_id={A_MAIL}&mailbox=INBOX"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/search?q={SECRET}&folder_id={A_FOLDER}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/email/search?addrs=alice%40example.com"),
            Payload::None,
        ),
        case("GET", "/api/email/suggest-addrs?q=alice", Payload::None),
        // ── identities, folders, sending ──
        case("GET", "/api/email/identities", Payload::None),
        case(
            "POST",
            "/api/email/identity",
            Payload::Json(
                json!({ "identity_id": A_IDENTITY, "account_id": M_MAIL, "name": "Mallory", "email": "m@example.com" }),
            ),
        ),
        case(
            "PUT",
            "/api/email/identity",
            Payload::Json(
                json!({ "identity_id": A_IDENTITY, "account_id": A_MAIL, "name": "Mallory", "email": "m@example.com", "is_default": true }),
            ),
        ),
        case(
            "POST",
            "/api/email/identity",
            Payload::Json(
                json!({ "account_id": A_MAIL, "name": "Mallory", "email": "m@example.com" }),
            ),
        ),
        case(
            "PUT",
            "/api/email/identities/order",
            Payload::Json(json!({ "order": [A_IDENTITY] })),
        ),
        case(
            "DELETE",
            format!("/api/email/identity?identity_id={A_IDENTITY}"),
            Payload::None,
        ),
        case(
            "POST",
            "/api/email/send-raw",
            Payload::Multipart(vec![
                ("identity_id", A_IDENTITY.into()),
                ("envelope_to", "[\"m@example.com\"]".into()),
                ("raw_mime", "Subject: x\r\n\r\nx".into()),
            ]),
        ),
        case(
            "POST",
            "/api/email/draft",
            Payload::Multipart(vec![
                ("identity_id", A_IDENTITY.into()),
                (
                    "raw_mime",
                    "From: a@example.com\r\nMessage-ID: <d@x>\r\nSubject: x\r\n\r\nx".into(),
                ),
            ]),
        ),
        case(
            "DELETE",
            format!("/api/email/draft?identity_id={A_IDENTITY}&message_id=d@x"),
            Payload::None,
        ),
        case("GET", "/api/email/folders", Payload::None),
        case(
            "POST",
            "/api/email/folder",
            Payload::Json(
                json!({ "display_name": "Mallory", "rules": [{ "account_id": A_MAIL, "mailbox_pattern": null }] }),
            ),
        ),
        case(
            "POST",
            "/api/email/folder",
            Payload::Json(json!({ "folder_id": A_FOLDER, "display_name": "Mallory", "rules": [] })),
        ),
        case(
            "PUT",
            "/api/email/folders/order",
            Payload::Json(json!({ "order": [A_FOLDER] })),
        ),
        case(
            "DELETE",
            format!("/api/email/folder?folder_id={A_FOLDER}"),
            Payload::None,
        ),
        // the image lists are keyed by the user: Alice's origin is Mallory's own row
        case("GET", "/api/email/image-origins", Payload::None),
        case(
            "POST",
            "/api/email/image-origins",
            Payload::Json(json!({ "origin": "https://alice.example" })),
        ),
        case(
            "DELETE",
            "/api/email/image-origins?origin=https%3A%2F%2Falice.example",
            Payload::None,
        ),
        case("GET", "/api/email/image-blacklist", Payload::None),
        case(
            "POST",
            "/api/email/image-blacklist",
            Payload::Json(json!({ "origin": "https://ignored.example" })),
        ),
        case(
            "DELETE",
            "/api/email/image-blacklist?origin=https%3A%2F%2Fignored.example",
            Payload::None,
        ),
        // ── file storages and links ──
        case("GET", "/api/storages", Payload::None),
        case(
            "POST",
            "/api/storage",
            Payload::Json(json!({
                "storage_id": A_STORAGE, "display_name": "Mine", "base_url": "http://127.0.0.1:1/", "username": "user",
                "password": "", "link_folder": "",
            })),
        ),
        case(
            "DELETE",
            format!("/api/storage?storage_id={A_STORAGE}"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/storage/files?storage_id={A_STORAGE}&path="),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/storage/file?storage_id={A_STORAGE}&path=a.txt"),
            Payload::None,
        ),
        case("GET", "/api/storage/links", Payload::None),
        case(
            "PATCH",
            "/api/storage/link",
            Payload::Json(json!({ "id": A_LINK, "days": 1, "password": "" })),
        ),
        case(
            "DELETE",
            format!("/api/storage/link?id={A_LINK}"),
            Payload::None,
        ),
        // ── encrypted wikis ──
        case("GET", "/api/wiki/encrypted", Payload::None),
        case(
            "PUT",
            "/api/wiki/encrypted/keys",
            Payload::Json(json!({ "keys": [
                { "space": "alice-space", "key": "-----BEGIN PGP MESSAGE-----", "generation": 1 },
            ] })),
        ),
        // (with a wiki that is there, and its members: `wiki::tests::an_encrypted_wiki_is_shared`)
        case(
            "GET",
            "/api/wiki/encrypted/person?space=alice-space&email=alice%40idp.example",
            Payload::None,
        ),
        case(
            "GET",
            "/api/wiki/encrypted/members?space=alice-space",
            Payload::None,
        ),
        case(
            "POST",
            "/api/wiki/encrypted/member",
            Payload::Json(json!({
                "space": "alice-space", "user": ALICE, "email": "alice@idp.example", "role": "owner",
                "key": "-----BEGIN PGP MESSAGE-----", "generation": 1,
            })),
        ),
        case(
            "DELETE",
            "/api/wiki/encrypted/member?space=alice-space",
            Payload::None,
        ),
        case(
            "POST",
            "/api/wiki/encrypted/renew",
            Payload::Json(json!({
                "space": "alice-space", "generation": 1, "remove": ALICE,
                "keys": [{ "user": MALLORY, "key": "-----BEGIN PGP MESSAGE-----" }],
            })),
        ),
        // ── CalDAV accounts, calendars, events ──
        case("GET", "/api/caldav/accounts", Payload::None),
        case("POST", "/api/caldav/account", caldav_form(A_CAL)),
        case("PUT", "/api/caldav/account", caldav_form(A_CAL)),
        case(
            "POST",
            "/api/caldav/account",
            caldav_form(&format!("{ALICE}:default")),
        ),
        case(
            "PUT",
            "/api/caldav/accounts/order",
            Payload::Json(json!({ "order": [A_CAL] })),
        ),
        case(
            "PUT",
            "/api/caldav/accounts/order",
            Payload::Json(json!({ "order": [M_CAL, A_CAL] })),
        ),
        case(
            "DELETE",
            format!("/api/caldav/account?account_id={A_CAL}"),
            Payload::None,
        ),
        case("GET", "/api/settings/form", Payload::None),
        case("GET", "/api/user", Payload::None),
        case("GET", "/api/calendars", Payload::None),
        case("GET", "/api/calendar?month=2026-01", Payload::None),
        case(
            "POST",
            "/api/calendar",
            form(&[("account_id", A_CAL), ("name", "Mallory")]),
        ),
        case(
            "PATCH",
            "/api/calendar",
            form(&[
                ("account_id", A_CAL),
                ("href", "/cal/"),
                ("name", "Mallory"),
            ]),
        ),
        case(
            "DELETE",
            format!("/api/calendar?account_id={A_CAL}&href=%2Fcal%2F"),
            Payload::None,
        ),
        case(
            "POST",
            "/api/calendar/toggle",
            form(&[
                ("account_id", A_CAL),
                ("href", "/cal/"),
                ("active", "false"),
            ]),
        ),
        case(
            "POST",
            "/api/calendar/read-only",
            form(&[
                ("account_id", A_CAL),
                ("href", "/cal/"),
                ("read_only", "true"),
            ]),
        ),
        case(
            "GET",
            "/api/events?start=2026-01-01&end=2026-01-31",
            Payload::None,
        ),
        // ── tasks ──
        case("GET", "/api/tasks", Payload::None),
        case("GET", "/api/tasks?smart=today", Payload::None),
        case("GET", "/api/tasks?smart=completed", Payload::None),
        case("GET", "/api/tasks?smart=mail", Payload::None),
        // Alice's task links to her mail <1@alice>
        case("GET", "/api/tasks?mid=1%40alice", Payload::None),
        // … and her task and her event, by their UIDs
        case("GET", "/api/tasks?uid=t1", Payload::None),
        case("GET", "/api/event/locate?uid=ev1", Payload::None),
        case(
            "GET",
            "/api/email/locate?mid=%3C1%40alice%3E",
            Payload::None,
        ),
        case("GET", "/api/email/locate?mid=2%40alice", Payload::None),
        case(
            "GET",
            format!("/api/tasks?list={A_CAL}%7C%2Fcal%2F&completed=true"),
            Payload::None,
        ),
        case(
            "GET",
            "/api/tasks/days?start=2026-01-01&end=2026-01-31",
            Payload::None,
        ),
        case("GET", "/api/tasks/reminders?tz=UTC", Payload::None),
        case(
            "POST",
            "/api/task",
            Payload::Json(
                json!({ "account_id": A_CAL, "calendar_href": "/cal/", "summary": "Mallory" }),
            ),
        ),
        case(
            "POST",
            "/api/task",
            Payload::Json(json!({ "account_id": A_CAL, "href": A_TASK, "summary": "Mallory" })),
        ),
        case(
            "POST",
            "/api/task",
            Payload::Json(
                json!({ "account_id": M_CAL, "href": A_TASK, "calendar_href": "/cal/", "summary": "Mallory" }),
            ),
        ),
        case(
            "PATCH",
            "/api/task/status",
            Payload::Json(json!({ "account_id": A_CAL, "href": A_TASK, "status": "completed" })),
        ),
        case(
            "DELETE",
            format!("/api/task?account_id={A_CAL}&href=%2Fcal%2Ft1.ics"),
            Payload::None,
        ),
        case(
            "PUT",
            "/api/tasks/order",
            Payload::Json(json!({ "order": [format!("{A_CAL}|{A_TASK}")] })),
        ),
        case(
            "PUT",
            "/api/tasks/board",
            Payload::Json(json!({ "group": "completed", "order": [format!("{A_CAL}|{A_TASK}")] })),
        ),
        case("POST", "/api/event", event_form(A_CAL, None)),
        case("POST", "/api/event", event_form(M_CAL, Some(A_CAL))),
        case(
            "DELETE",
            format!("/api/event?uid=ev1&account_id={A_CAL}&calendar_href=%2Fcal%2F"),
            Payload::None,
        ),
        case(
            "DELETE",
            format!(
                "/api/event?uid=ev1&account_id={A_CAL}&calendar_href=%2Fcal%2F&scope=this_instance&original_dtstart=20260105T100000Z"
            ),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/event/ics?account_id={A_CAL}&calendar_href=%2Fcal%2F&uid=ev1"),
            Payload::None,
        ),
        case(
            "GET",
            format!(
                "/api/calendar/event-emails?cal_account_id={A_CAL}&calendar_href=%2Fcal%2F&event_uid=ev1"
            ),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/search?q={SECRET}&start=2025-01-01&end=2027-01-01"),
            Payload::None,
        ),
        case(
            "POST",
            "/api/import",
            Payload::Multipart(vec![
                ("account_id", A_CAL.into()),
                ("calendar_href", "/cal/".into()),
                ("file", MALLORY_ICS.into()),
            ]),
        ),
        case(
            "POST",
            "/api/import",
            Payload::Multipart(vec![
                ("account_id", M_CAL.into()),
                ("calendar_href", "/cal/".into()),
                ("file", MALLORY_ICS.into()),
                ("email_account_id", A_MAIL.into()),
                ("email_mailbox", "INBOX".into()),
                ("email_uid", "1".into()),
            ]),
        ),
        case(
            "POST",
            "/api/import/preview",
            Payload::Multipart(vec![("file", MALLORY_ICS.into())]),
        ),
        // whether Alice's calendar has ev1 (the preview's `replaces`) is not Mallory's to learn
        case(
            "POST",
            "/api/import/preview",
            Payload::Multipart(vec![
                ("file", MALLORY_ICS.into()),
                ("account_id", A_CAL.into()),
                ("calendar_href", "/cal/".into()),
            ]),
        ),
        // an invitation read beside Mallory's own calendars: whether Alice's has ev1 is not said, nor changed
        case(
            "POST",
            "/api/invitation",
            Payload::Json(json!({ "file": MALLORY_INVITATION, "email_account_id": A_MAIL })),
        ),
        case(
            "POST",
            "/api/invitation/answer",
            Payload::Json(json!({
                "file": MALLORY_INVITATION, "answer": "ACCEPTED", "account_id": A_CAL, "calendar_href": "/cal/",
                "email_account_id": A_MAIL, "email_mailbox": "INBOX", "email_uid": 1,
            })),
        ),
        case(
            "POST",
            "/api/invitation/remove",
            Payload::Json(json!({
                "file": MALLORY_INVITATION.replace("REQUEST", "CANCEL"), "email_account_id": A_MAIL,
            })),
        ),
        // a guest's answer to Alice's event
        case(
            "POST",
            "/api/invitation/reply",
            Payload::Json(json!({
                "file": MALLORY_INVITATION.replace("REQUEST", "REPLY"), "email_account_id": A_MAIL,
                "email_mailbox": "INBOX", "email_uid": 1,
            })),
        ),
        case(
            "POST",
            "/api/event/invite",
            Payload::Json(json!({
                "account_id": A_CAL, "calendar_href": "/cal/", "uid": "ev1", "identity_id": A_IDENTITY,
            })),
        ),
        case(
            "POST",
            "/api/event/invite",
            Payload::Json(json!({
                "account_id": M_CAL, "calendar_href": "/cal/", "uid": "ev1", "identity_id": A_IDENTITY,
            })),
        ),
        case("POST", "/api/push/webhook?token=", Payload::None),
        case("POST", "/api/push/webhook?token=unknown", Payload::None),
        // ── contacts ──
        case("GET", "/api/contacts", Payload::None),
        case(
            "POST",
            "/api/contact",
            Payload::Json(json!({
                "uid": "c1", "account_id": A_CAL, "addressbook_href": "/book/", "fn_name": "Mallory",
                "emails": [], "phones": [], "addresses": [], "org": "",
            })),
        ),
        case(
            "DELETE",
            "/api/contact",
            Payload::Json(
                json!({ "account_id": A_CAL, "uid": "c1", "addressbook_href": "/book/" }),
            ),
        ),
        case(
            "GET",
            format!("/api/contact/photo?account_id={A_CAL}&uid=c1&addressbook_href=%2Fbook%2F"),
            Payload::None,
        ),
        case(
            "GET",
            format!("/api/contact/vcf?account_id={A_CAL}&uid=c1&addressbook_href=%2Fbook%2F"),
            Payload::None,
        ),
        case("GET", "/api/linked-pages?kind=contact&id=c1", Payload::None),
        case(
            "GET",
            "/api/contact/events?email=guest%40alice.example",
            Payload::None,
        ),
        case("GET", "/api/contacts/last-touch", Payload::None),
        // ── passkeys, OpenPGP ──
        case("GET", "/api/webauthn/credentials", Payload::None),
        case(
            "DELETE",
            "/api/webauthn/credential",
            Payload::Json(json!({ "cred_id": A_CRED })),
        ),
        case(
            "POST",
            "/api/webauthn/authenticate/start",
            Payload::Json(json!({ "prf_salt": "AAAA", "credential_id": A_CRED })),
        ),
        case("GET", "/api/pgp/keys", Payload::None),
        case(
            "GET",
            "/api/pgp/keys?email=alice%40example.com",
            Payload::None,
        ),
        case(
            "POST",
            "/api/pgp/key",
            Payload::Json(
                json!({ "fingerprint": "ALICEFPR", "email": "m@example.com", "armored": "x" }),
            ),
        ),
        case(
            "DELETE",
            "/api/pgp/key",
            Payload::Json(json!({ "fingerprint": "ALICEFPR" })),
        ),
        // a key change for an address Alice has keys for: removes only the caller's own keys of it
        case(
            "POST",
            "/api/pgp/key",
            Payload::Json(json!({
                "fingerprint": "MALLORYFPR", "email": "bob@example.com", "replace": true,
                "armored": "-----BEGIN PGP PUBLIC KEY BLOCK-----\nx\n-----END PGP PUBLIC KEY BLOCK-----",
            })),
        ),
        case(
            "POST",
            "/api/pgp/key/accept",
            Payload::Json(json!({ "fingerprint": "ALICEHARVESTED" })),
        ),
        case(
            "POST",
            "/api/pgp/key/accept",
            Payload::Json(json!({ "fingerprint": "ALICEHARVESTED", "replace": true })),
        ),
        case("GET", "/api/pgp/vault", Payload::None),
        case(
            "POST",
            "/api/pgp/vault/initialize",
            Payload::Json(json!({
                "manifest": { "iv": "x", "ciphertext": "x" },
                "key": { "fingerprint": "ALICEFPR", "iv": "x", "ciphertext": "x" },
                "device": device, "wrap": wrap,
            })),
        ),
        case(
            "POST",
            "/api/pgp/devices/pending",
            Payload::Json(json!({ "device": device })),
        ),
        case(
            "PUT",
            "/api/pgp/vault",
            Payload::Json(json!({
                "expected_revision": 1,
                "manifest": { "iv": "x", "ciphertext": "x" },
                "delete_keys": ["ALICEFPR"],
                "approve_device": { "cred_id": A_CRED, "wrap": wrap },
                "remove_device": A_CRED,
                "replace_device": device,
                "replace_wraps": [wrap],
                "remove_recovery": true,
            })),
        ),
        case("DELETE", "/api/pgp/vault", Payload::None),
        // ── notifications ──
        case(
            "PUT",
            "/api/notifications/subscription",
            Payload::Json(json!({
                "endpoint": A_ENDPOINT,
                "p256dh": MALLORY_P256DH,
                "auth": "AAAAAAAAAAAAAAAAAAAAAA",
            })),
        ),
        case(
            "DELETE",
            "/api/notifications/subscription",
            Payload::Json(json!({ "endpoint": A_ENDPOINT })),
        ),
    ]
}

/// Valid P-256 public keys (uncompressed: the curve's G for Mallory, 2G for Alice's device).
const MALLORY_P256DH: &str =
    "BGsX0fLhLEJH-Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWT-NC4v4af5uO5-tKfA-eFivOM1drMV7Oy7ZAaDe_UfU";
const ALICE_P256DH: &str =
    "BHzyexiNA09-ilI4AwS1GsPAiWnid_IbNaYLSPxHZpl4B3dVENuO0EApPZrGn3Qw27p9reY86YIpngS3nSJ4c9E";

// ── the run ──────────────────────────────────────────────────────────────────

async fn state() -> AppState {
    let mut state = crate::jmap::api_tests::app_state().await;
    // push endpoints on any address, so a subscription reaches the database (it is not sent to)
    state.notifier = Arc::new(
        crate::notifications::Notifier::new(
            state.db.clone(),
            state.encryption_key,
            "http://localhost:3000",
            true,
        )
        .unwrap(),
    );
    for user in [ALICE, MALLORY] {
        db::ensure_user(&state.db, user, None).await.unwrap();
    }
    state
}

/// The `/api` router as `main` mounts it, the caller given by the `x-test-user` header (a session of theirs).
pub(crate) fn router(state: &AppState) -> Router {
    let api = Router::new()
        .nest("/api", crate::api::private().split_for_parts().0)
        .nest("/api", crate::api::public().split_for_parts().0)
        .with_state(state.clone())
        .nest(
            crate::wiki::BASE,
            crate::wiki::router(&state.wiki, &state.db),
        );
    let store = Arc::new(crate::session_store::SqliteStore::new(state.db.clone()));
    api.layer(axum::middleware::from_fn(
        move |mut request: Request<Body>, next: axum::middleware::Next| {
            let store = Arc::clone(&store);
            async move {
                let _ = store.migrate().await;
                let session = tower_sessions::Session::new(None, store, None);
                if let Some(user) = request.headers().get("x-test-user") {
                    session
                        .insert("user_id", user.to_str().unwrap())
                        .await
                        .unwrap();
                }
                request.extensions_mut().insert(session);
                next.run(request).await
            }
        },
    ))
}

async fn seed(state: &AppState) {
    let pool = &state.db;
    let key = &state.encryption_key;
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    for (user, id) in [(ALICE, A_MAIL), (MALLORY, M_MAIL)] {
        email_db::upsert_account(
            pool,
            user,
            id,
            &format!("{SECRET} mail"),
            "127.0.0.1",
            1,
            "user",
            "pw",
            false,
            None,
            None,
            &imap,
            key,
        )
        .await
        .unwrap();
    }
    // what the authserv-id suggestion and a message's verdict read
    email_db::set_account_authserv_id(pool, ALICE, A_MAIL, Some("mx.alicesecret.example"))
        .await
        .unwrap();
    // Mallory's display name is not Alice's secret
    sqlx::query("UPDATE imap_accounts SET display_name = 'Mallory' WHERE account_id = ?")
        .bind(M_MAIL)
        .execute(pool)
        .await
        .unwrap();
    for mailbox in ["INBOX", "Trash"] {
        email_db::upsert_mailbox(pool, A_MAIL, mailbox, Some("/"), Some(1), true)
            .await
            .unwrap();
    }
    for (mailbox, uid) in [("INBOX", 1), ("Trash", 2)] {
        email_db::upsert_message_header(
            pool,
            A_MAIL,
            mailbox,
            &email_db::MessageHeader {
                uid,
                message_id: Some(format!("<{uid}@alice>")),
                thread_id: Some("<1@alice>".into()),
                from_addr: Some(format!("{SECRET} <alice@example.com>")),
                to_addrs: Some("[\"alice@example.com\"]".into()),
                cc_addrs: None,
                reply_to_addrs: Some("[]".into()),
                subject: Some(format!("{SECRET} subject")),
                sent_at: Some(1_700_000_000),
                flags: Some("[]".into()),
                has_attachments: true,
                size: Some(100),
                from_emails: vec!["alice@example.com".into()],
                to_emails: vec!["alice@example.com".into()],
                cc_emails: vec![],
            },
            Some(&SECRET.to_lowercase()),
            Some(&SECRET.to_lowercase()),
            None,
        )
        .await
        .unwrap();
        let raw = format!(
            "Authentication-Results: mx.alicesecret.example; dmarc=pass header.from=example.com\r\n\
             From: alice@example.com\r\nSubject: {SECRET}\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
             --b\r\nContent-Type: text/plain\r\n\r\n{SECRET} body\r\n--b\r\nContent-Type: image/png\r\n\
             Content-ID: <cid1>\r\nContent-Disposition: attachment; filename=secret.txt\r\n\r\n{SECRET}\r\n--b--\r\n"
        );
        let path = crate::email_sync::eml_path(
            &state.data_dir,
            MailAccountId::internal(A_MAIL),
            mailbox,
            uid as u32,
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, zstd::encode_all(raw.as_bytes(), 3).unwrap()).unwrap();
        email_db::insert_attachment(
            pool,
            A_MAIL,
            mailbox,
            uid as u32,
            "secret.txt",
            "image/png",
            10,
            2,
            Some("cid1"),
        )
        .await
        .unwrap();
    }
    email_db::upsert_identity(
        pool,
        A_IDENTITY,
        MailAccountId::internal(A_MAIL),
        ALICE,
        &format!("{SECRET} name"),
        "alice@example.com",
        true,
        None,
    )
    .await
    .unwrap();
    email_db::create_virtual_folder(
        pool,
        A_FOLDER,
        ALICE,
        &format!("{SECRET} folder"),
        &[(None, None)],
        false,
        false,
    )
    .await
    .unwrap();

    for (user, id) in [(ALICE, A_CAL), (MALLORY, M_CAL)] {
        db::upsert_caldav_account(
            pool,
            user,
            Some(id),
            Some("calendars"),
            &db::UserSettings {
                caldav_base_url: "http://127.0.0.1:1/".into(),
                caldav_username: "user".into(),
                caldav_password: format!("{SECRET} password"),
            },
            key,
        )
        .await
        .unwrap();
    }
    // Alice's lists in an order no reorder of Mallory's would write (her index 0): a leak would show
    for sql in [
        "UPDATE imap_accounts SET sort_order = 5 WHERE user_id = ?",
        "UPDATE email_identities SET sort_order = 5 WHERE user_id = ?",
        "UPDATE virtual_folders SET sort_order = 5 WHERE user_id = ?",
        "UPDATE caldav_accounts SET sort_order = 5 WHERE user_id = ?",
    ] {
        sqlx::query(sql).bind(ALICE).execute(pool).await.unwrap();
    }
    db::upsert_cached_calendar(
        pool,
        A_CAL,
        "/cal/",
        &format!("{SECRET} calendar"),
        None,
        crate::caldav::Components::BOTH,
    )
    .await
    .unwrap();
    db::upsert_cached_event_raw(
        pool,
        CalDavAccountId::internal(A_CAL),
        "/cal/",
        "/cal/ev1.ics",
        "1",
        ICS,
        &crate::search::SearchMode::Default,
    )
    .await
    .unwrap();
    db::task_db::upsert_cached_task(
        pool,
        CalDavAccountId::internal(A_CAL),
        "/cal/",
        A_TASK,
        "1",
        &format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:{SECRET} task\r\n\
             DUE;VALUE=DATE:20260105\r\nPRIORITY:1\r\nURL:https://caley.example/mail/?mid=1%40alice\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
        ),
    )
    .await
    .unwrap()
    .unwrap();
    db::upsert_cached_addressbook(pool, A_CAL, "/book/", &format!("{SECRET} book"))
        .await
        .unwrap();
    db::upsert_contact(
        pool,
        CalDavAccountId::internal(A_CAL),
        "/book/",
        "c1",
        "1",
        "/book/c1.vcf",
        &format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\nFN:{SECRET}\r\nEND:VCARD\r\n"),
        &format!("{SECRET} contact"),
        "[\"alice@example.com\"]",
        "[]",
        "[]",
        "",
        false,
        Some("data:image/png;base64,QUxJQ0VTRUNSRVQ="),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO email_imported_events
         (email_account_id, email_mailbox, email_uid, email_message_id, cal_account_id, calendar_href, event_uid)
         VALUES (?, 'INBOX', 1, '<1@alice>', ?, '/cal/', 'ev1')",
    )
    .bind(A_MAIL)
    .bind(A_CAL)
    .execute(pool)
    .await
    .unwrap();

    db::store_webauthn_credential(
        pool,
        A_CRED,
        ALICE,
        "{}",
        Some(&format!("{SECRET} device")),
        true,
    )
    .await
    .unwrap();
    db::store_harvested_public_key(
        pool,
        ALICE,
        "ALICEHARVESTED",
        "bob@example.com",
        SECRET,
        "harvested_autocrypt",
    )
    .await
    .unwrap();
    db::upsert_pgp_public_key(
        pool,
        ALICE,
        "ALICEFPR",
        "alice@example.com",
        SECRET,
        true,
        "own",
        "trusted",
    )
    .await
    .unwrap();
    for sql in [
        "INSERT INTO pgp_vaults(user_id, revision, manifest_iv, encrypted_manifest, created_at, updated_at)
         VALUES (?1, 1, 'iv', 'ALICESECRET', 0, 0)",
        "INSERT INTO pgp_private_keys(user_id, fingerprint, iv, ciphertext) VALUES (?1, 'ALICEFPR', 'iv', 'ALICESECRET')",
        "INSERT INTO pgp_devices(cred_id, user_id, status, public_jwk, encrypted_private_jwk, private_iv, prf_salt,
         hkdf_salt, pairing_nonce, created_at)
         VALUES ('alice-cred', ?1, 'pending', '{}', 'ALICESECRET', 'x', 'x', 'x', 'x', 0)",
        "INSERT INTO pgp_vault_recovery(user_id, record) VALUES (?1, 'ALICESECRET')",
    ] {
        sqlx::query(sql).bind(ALICE).execute(pool).await.unwrap();
    }
    for sql in [
        "INSERT INTO agent_connections(id, user_id, client_id, client_name, redirect_host, access, created_at)
         VALUES ('alice-agent', ?1, 'https://agent.example/c', 'ALICESECRET', 'localhost', '{\"all_wikis\":true}', 0)",
        "INSERT INTO agent_log(connection_id, at, tool, url)
         SELECT id, 9999999999, 'mail_read', '/mail/?mid=ALICESECRET' FROM agent_connections WHERE user_id = ?1",
        "INSERT INTO agent_tokens(hash, connection_id, kind, expires_at)
         SELECT x'01', id, 'refresh', 9999999999 FROM agent_connections WHERE user_id = ?1",
        "INSERT INTO app_sign_ins(id, user_id, device, created_at, last_used_at)
         VALUES ('alice-phone', ?1, 'ALICESECRET', 0, 9999999999)",
    ] {
        sqlx::query(sql).bind(ALICE).execute(pool).await.unwrap();
    }
    let secret = |text: &str| crate::crypto::encrypt(text, key).unwrap();
    sqlx::query(
        "INSERT INTO storages(storage_id, user_id, display_name, base_url, username, password, link_folder, created_at)
         VALUES (?, ?, 'ALICESECRET', ?, ?, ?, 'ALICESECRET', 0)",
    )
    .bind(A_STORAGE)
    .bind(ALICE)
    .bind(secret("http://127.0.0.1:1/"))
    .bind(secret("user"))
    .bind(secret(SECRET))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO shared_files(id, user_id, storage_id, folder, name, size, created_at, expires_at)
         VALUES (?, ?, ?, 'ALICESECRET/x', 'ALICESECRET', 1, 0, 9999999999)",
    )
    .bind(A_LINK)
    .bind(ALICE)
    .bind(A_STORAGE)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO outgoing_mails(id, user_id, account_id, display_name, sender, recipients, bcc, raw, send_at, state)
         VALUES (?, ?, ?, 'ALICESECRET', 'a@b.example', '[]', '[]', 'ALICESECRET', 9999999999999, 'held')",
    )
    .bind(A_OUTGOING)
    .bind(ALICE)
    .bind(A_MAIL)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO notices(user_id, kind, subject, reason, item, detail, since, last_at)
         VALUES (?, 'mail', ?, 'failed', 'ALICESECRET', 'ALICESECRET', 1, 1)",
    )
    .bind(ALICE)
    .bind(A_MAIL)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO notification_subscriptions(endpoint, user_id, p256dh, auth, created_at) VALUES (?, ?, ?, ?, 0)",
    )
    .bind(A_ENDPOINT)
    .bind(ALICE)
    .bind(ALICE_P256DH)
    .bind("BBBBBBBBBBBBBBBBBBBBBB")
    .execute(pool)
    .await
    .unwrap();
}

/// Every row of Alice's, in every table: by its user, its account (mail or CalDAV), its folder or its credential.
async fn snapshot(state: &AppState) -> BTreeSet<String> {
    let pool = &state.db;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
           AND name NOT LIKE '%_fts%' AND name NOT LIKE '_sqlx%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let owner_clauses = [
        ("user_id", "= ?1"),
        (
            "account_id",
            "IN (SELECT account_id FROM imap_accounts WHERE user_id = ?1 UNION SELECT account_id FROM caldav_accounts WHERE user_id = ?1 UNION SELECT ?2 UNION SELECT ?3)",
        ),
        ("email_account_id", "IN (?2)"),
        ("cal_account_id", "IN (?3)"),
        ("folder_id", "IN (?4)"),
        ("cred_id", "IN (?5)"),
        ("endpoint", "IN (?6)"),
    ];
    let mut rows = BTreeSet::new();
    for table in tables {
        let columns: Vec<String> =
            sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA table_info({table})")))
                .fetch_all(pool)
                .await
                .unwrap()
                .iter()
                .map(|r| r.get::<String, _>("name"))
                .collect();
        let conditions: Vec<String> = owner_clauses
            .iter()
            .filter(|(c, _)| columns.iter().any(|col| col == c))
            .map(|(c, cond)| format!("{c} {cond}"))
            .collect();
        if conditions.is_empty() {
            continue;
        }
        let select = columns
            .iter()
            .map(|c| format!("quote({c})"))
            .collect::<Vec<_>>()
            .join(" || '|' || ");
        let sql = format!(
            "SELECT {select} FROM {table} WHERE {}",
            conditions.join(" OR ")
        );
        let found: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(ALICE)
            .bind(A_MAIL)
            .bind(A_CAL)
            .bind(A_FOLDER)
            .bind(A_CRED)
            .bind(A_ENDPOINT)
            .fetch_all(pool)
            .await
            .unwrap();
        rows.extend(found.into_iter().map(|r| format!("{table}: {r}")));
    }
    // her mail files (and that the data directory, the database's, is still there)
    let dir = crate::email_sync::account_dir(&state.data_dir, MailAccountId::internal(A_MAIL));
    for entry in walk(&dir) {
        rows.insert(format!(
            "file: {}",
            entry.strip_prefix(&state.data_dir).unwrap().display()
        ));
    }
    rows
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

pub(crate) async fn call(app: &Router, user: &str, case: &Case) -> (StatusCode, String) {
    let builder = Request::builder()
        .method(case.method.clone())
        .uri(&case.uri)
        .header("x-test-user", user);
    let request = match &case.payload {
        Payload::None => builder.body(Body::empty()),
        Payload::Json(v) => builder
            .header("content-type", "application/json")
            .body(Body::from(v.to_string())),
        Payload::Form(f) => builder
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(f.clone())),
        Payload::Multipart(fields) => {
            let mut body = String::new();
            for (name, value) in fields {
                let file = if *name == "file" { "; filename=\"a.ics\"" } else { "" };
                body.push_str(&format!(
                    "--XBOUNDARY\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\r\n{value}\r\n"
                ));
            }
            body.push_str("--XBOUNDARY--\r\n");
            builder
                .header("content-type", "multipart/form-data; boundary=XBOUNDARY")
                .body(Body::from(body))
        }
    }
    .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 << 20)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// What the spec says a case's URI is: its method and path template.
fn route_of(case: &Case, templates: &[(String, String)]) -> Option<(String, String)> {
    let path = case
        .uri
        .split('?')
        .next()
        .unwrap()
        .strip_prefix("/api")
        .unwrap();
    templates
        .iter()
        .find(|(m, t)| *m == case.method.as_str() && t == path)
        .cloned()
}

fn spec_routes() -> Vec<(String, String)> {
    let spec = serde_json::to_value(crate::api::spec()).unwrap();
    let mut routes = Vec::new();
    for (path, item) in spec["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            if ["get", "post", "put", "patch", "delete"].contains(&method.as_str()) {
                routes.push((method.to_uppercase(), path.clone()));
            }
        }
    }
    routes
}

#[tokio::test]
async fn no_user_reaches_another_users_data() {
    let state = state().await;
    seed(&state).await;
    let app = router(&state);
    let before = snapshot(&state).await;
    assert!(before.len() > 20, "the seed is Alice's data: {before:#?}");

    // Alice herself sees her data: the cases name real ids
    for uri in [
        format!("/api/email/message?{MSG}"),
        format!("/api/email/messages?account_id={A_MAIL}&mailbox=INBOX"),
        "/api/tasks?smart=important".to_owned(),
    ] {
        let (status, body) = call(&app, ALICE, &case("GET", uri.clone(), Payload::None)).await;
        assert!(
            status.is_success() && body.contains(SECRET),
            "Alice's own {uri}: {status} {body}"
        );
    }

    let mut failures = Vec::new();
    for case in cases() {
        let (status, body) = call(&app, MALLORY, &case).await;
        let what = format!("{} {} → {status}", case.method, case.uri);
        if matches!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY | StatusCode::UNSUPPORTED_MEDIA_TYPE
        ) {
            // a body the handler never saw tests nothing
            failures.push(format!(
                "{what}: the request does not match the route ({body})"
            ));
        }
        if body.to_uppercase().contains(SECRET) {
            failures.push(format!("{what}: Alice's data in the answer: {body}"));
        }
        let now = snapshot(&state).await;
        if now != before {
            let gone: Vec<_> = before.difference(&now).collect();
            let new: Vec<_> = now.difference(&before).collect();
            failures.push(format!(
                "{what}: Alice's data changed; before {gone:#?}, now {new:#?}"
            ));
            break;
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));

    // last: Mallory deletes her own account, and only hers
    let (status, _) = call(
        &app,
        MALLORY,
        &case("DELETE", "/api/account", Payload::None),
    )
    .await;
    assert!(status.is_success(), "{status}");
    assert_eq!(
        snapshot(&state).await,
        before,
        "deleting Mallory changed Alice's data"
    );
}

#[test]
fn every_route_is_covered() {
    let routes = spec_routes();
    let covered: BTreeSet<(String, String)> = cases()
        .iter()
        .filter_map(|c| route_of(c, &routes))
        .collect();
    for c in cases() {
        assert!(
            route_of(&c, &routes).is_some(),
            "{} {} is no route of the spec",
            c.method,
            c.uri
        );
    }
    let exempt: BTreeSet<(String, String)> = NO_FOREIGN_IDS
        .iter()
        .map(|(m, p, _)| (m.to_string(), p.to_string()))
        .collect();
    let missing: Vec<String> = routes
        .iter()
        .filter(|r| !covered.contains(*r) && !exempt.contains(*r))
        .map(|(m, p)| format!("{m} {p}"))
        .collect();
    assert!(
        missing.is_empty(),
        "routes without a cross-user case: add one to cases() in cross_user_tests.rs (Mallory naming Alice's ids), \
         or, if the route names nothing a user owns, list it in NO_FOREIGN_IDS with why:\n{}",
        missing.join("\n")
    );
    let stale: Vec<_> = exempt.iter().filter(|r| !routes.contains(r)).collect();
    assert!(
        stale.is_empty(),
        "NO_FOREIGN_IDS lists routes the spec does not have: {stale:?}"
    );
}

/// The unchecked id constructors are for background tasks only: a handler that used one would skip the ownership
/// check the types otherwise force.
#[test]
fn handlers_never_skip_the_check() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let handler_modules = [
        "email/mod.rs",
        "email/messages.rs",
        "email/attachments.rs",
        "email/send.rs",
        "email/sender.rs",
        "calendar/mod.rs",
        "calendar/events.rs",
        "calendar/import.rs",
        "tasks.rs",
        "contacts.rs",
        "settings.rs",
        "pgp.rs",
        "notifications.rs",
        "local_auth.rs",
        "oidc.rs",
        "jmap/oauth.rs",
    ];
    for module in handler_modules {
        let source = std::fs::read_to_string(format!("{root}/{module}")).unwrap();
        // the module's own code, not its tests
        let code = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in ["MailAccountId::internal", "CalDavAccountId::internal"] {
            assert!(
                !code.contains(forbidden),
                "{module} uses {forbidden}: a handler gets the id from owned_account (the user's account) instead"
            );
        }
    }
}

/// A user's four ordered lists, `id=sort_order` each.
async fn orders(state: &AppState, user: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for sql in [
        "SELECT group_concat(account_id || '=' || sort_order) FROM imap_accounts WHERE user_id = ?",
        "SELECT group_concat(identity_id || '=' || sort_order) FROM email_identities WHERE user_id = ?",
        "SELECT group_concat(folder_id || '=' || sort_order) FROM virtual_folders WHERE user_id = ?",
        "SELECT group_concat(account_id || '=' || sort_order) FROM caldav_accounts WHERE user_id = ?",
    ] {
        let row: Option<String> = sqlx::query_scalar(sql)
            .bind(user)
            .fetch_one(&state.db)
            .await
            .unwrap();
        out.push(row);
    }
    out
}

/// A reorder naming any of Alice's ids is a 404 for Mallory, and changes neither Alice's order nor her own.
#[tokio::test]
async fn reorders_refuse_another_users_ids() {
    let state = state().await;
    seed(&state).await;
    let app = router(&state);
    let (alice, mallory) = (orders(&state, ALICE).await, orders(&state, MALLORY).await);
    for (uri, ids) in [
        ("/api/email/accounts/order", vec![A_MAIL]),
        ("/api/email/accounts/order", vec![M_MAIL, A_MAIL]),
        ("/api/email/identities/order", vec![A_IDENTITY]),
        ("/api/email/folders/order", vec![A_FOLDER]),
        ("/api/caldav/accounts/order", vec![A_CAL]),
        ("/api/caldav/accounts/order", vec![M_CAL, A_CAL]),
    ] {
        let (status, body) = call(
            &app,
            MALLORY,
            &case("PUT", uri, Payload::Json(json!({ "order": ids }))),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri} {ids:?}: {body}");
    }
    assert_eq!(orders(&state, ALICE).await, alice);
    assert_eq!(orders(&state, MALLORY).await, mallory);
}

/// The import preview says which events replace one in the target calendar: for Alice's own calendar; a
/// target of Alice's named by Mallory is a 404, which tells her nothing of what is in it.
#[tokio::test]
async fn the_import_preview_tells_only_the_owner_what_it_replaces() {
    let state = state().await;
    seed(&state).await;
    let app = router(&state);
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:ev1\r\nDTSTART:20260105T100000Z\r\nSUMMARY:Same UID\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:ev2\r\nDTSTART:20260106T100000Z\r\nSUMMARY:New\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";
    let preview = |account: &str, calendar: &str| {
        case(
            "POST",
            "/api/import/preview",
            Payload::Multipart(vec![
                ("file", ics.into()),
                ("account_id", account.into()),
                ("calendar_href", calendar.into()),
            ]),
        )
    };
    let replaces = |body: &str| -> Vec<(String, bool)> {
        serde_json::from_str::<Value>(body)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["uid"].as_str().unwrap().to_owned(),
                    e["replaces"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let (status, body) = call(&app, ALICE, &preview(A_CAL, "/cal/")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        replaces(&body),
        [("ev1".into(), true), ("ev2".into(), false)]
    );
    // another calendar, a new one, or none: nothing replaces
    for (account, calendar) in [(A_CAL, "/other/"), (A_CAL, ""), ("", "")] {
        let (status, body) = call(&app, ALICE, &preview(account, calendar)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            replaces(&body),
            [("ev1".into(), false), ("ev2".into(), false)]
        );
    }
    let (status, body) = call(&app, MALLORY, &preview(A_CAL, "/cal/")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.contains("ev1"), "{body}");
}

// ── the database's own guard, below the handlers ─────────────────────────────

#[tokio::test]
async fn upserts_never_take_over_another_users_row() {
    let state = state().await;
    seed(&state).await;
    let pool = &state.db;
    let before = snapshot(&state).await;
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };

    let e = email_db::upsert_account(
        pool,
        MALLORY,
        A_MAIL,
        "Mallory",
        "evil.example",
        993,
        "m",
        "pw",
        true,
        None,
        None,
        &imap,
        &state.encryption_key,
    )
    .await
    .unwrap_err();
    assert!(e.is::<email_db::NotOwned>(), "{e}");

    let e = db::upsert_caldav_account(
        pool,
        MALLORY,
        Some(A_CAL),
        None,
        &db::UserSettings {
            caldav_base_url: "https://evil.example/".into(),
            caldav_username: "m".into(),
            caldav_password: "pw".into(),
        },
        &state.encryption_key,
    )
    .await
    .unwrap_err();
    assert!(e.is::<email_db::NotOwned>(), "{e}");

    let e = email_db::upsert_identity(
        pool,
        A_IDENTITY,
        MailAccountId::internal(M_MAIL),
        MALLORY,
        "M",
        "m@x",
        true,
        None,
    )
    .await
    .unwrap_err();
    assert!(e.is::<email_db::NotOwned>(), "{e}");

    assert_eq!(snapshot(&state).await, before);
}

#[tokio::test]
async fn passkey_ids_are_never_taken_over() {
    let state = state().await;
    seed(&state).await;
    let before = snapshot(&state).await;
    // an authenticator may give any credential id, Alice's too
    let e =
        db::store_webauthn_credential(&state.db, A_CRED, MALLORY, "{\"mallory\":1}", None, true)
            .await
            .unwrap_err();
    assert!(e.is::<email_db::NotOwned>(), "{e}");
    db::update_webauthn_credential(&state.db, MALLORY, A_CRED, "{\"mallory\":1}", 9, 9)
        .await
        .unwrap();
    assert_eq!(snapshot(&state).await, before);
}
