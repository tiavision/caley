//! The relay of encrypted pages over real WebSockets: what one browser sends is what the others and the database get.

use std::net::SocketAddr;

use axum::Router;
use axum::http::StatusCode;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::cross_user_tests::{Payload, call, case, router};
use crate::jmap::api_tests::app_state;
use crate::oidc::AppState;

const ALICE: &str = "auth0|alice";
const BOB: &str = "auth0|bob";
const MALLORY: &str = "auth0|mallory";
const HERE: &str = "http://localhost:3000";

struct Wiki {
    state: AppState,
    app: Router,
    at: SocketAddr,
    space: String,
    page: String,
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn api(app: &Router, user: &str, method: &str, path: &str, body: Value) -> Value {
    let (status, answer) = call(app, user, &case(method, path, Payload::Json(body))).await;
    assert!(status.is_success(), "{method} {path}: {status} {answer}");
    serde_json::from_str(&answer).unwrap_or_default()
}

/// Alice's encrypted wiki with a page, Bob in it as an editor.
async fn wiki() -> Wiki {
    let state = app_state().await;
    for (user, email) in [
        (ALICE, "a@x.example"),
        (BOB, "b@x.example"),
        (MALLORY, "m@x.example"),
    ] {
        crate::db::set_signed_in(&state.db, user, Some(user), Some(email))
            .await
            .unwrap();
    }
    let app = router(&state);
    let made = api(
        &app,
        ALICE,
        "POST",
        "/api/wiki/encrypted",
        json!({ "name": "Us" }),
    )
    .await;
    let space = made["space"].as_str().unwrap().to_owned();
    let boxed = format!("1.{}", "a".repeat(40));
    let data = json!({ "head": boxed, "slug": "a".repeat(32), "body": boxed });
    let path = format!("/admin/api/collections/sealed/entries?space={space}");
    let (status, page) = crate::wiki::ask_as(
        &state.wiki,
        ALICE,
        None,
        axum::http::Method::POST,
        &path,
        Some(json!({ "data": data })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED, "{page}");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, app.clone()).into_future());
    let wiki = Wiki {
        page: page["id"].as_str().unwrap().to_owned(),
        state,
        app,
        at,
        space,
    };
    wiki.add_bob("editor", 1).await;
    wiki
}

impl Wiki {
    async fn add_bob(&self, role: &str, generation: i64) {
        let bob = json!({ "space": self.space, "user": BOB, "email": "b@x.example", "role": role,
            "key": "-----BEGIN PGP MESSAGE-----", "generation": generation });
        api(&self.app, ALICE, "POST", "/api/wiki/encrypted/member", bob).await;
    }

    async fn try_open(
        &self,
        user: &str,
        page: &str,
        key: i64,
        origin: Option<&str>,
    ) -> Result<Socket, u16> {
        let url = format!(
            "ws://{}/api/wiki/encrypted/live?space={}&page={page}&key={key}",
            self.at, self.space
        );
        let mut request = url.into_client_request().unwrap();
        request
            .headers_mut()
            .insert("x-test-user", user.parse().unwrap());
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert("origin", origin.parse().unwrap());
        }
        match tokio_tungstenite::connect_async(request).await {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(answer)) => Err(answer.status().as_u16()),
            Err(e) => panic!("{e}"),
        }
    }

    async fn open(&self, user: &str, key: i64) -> Socket {
        self.try_open(user, &self.page, key, Some(HERE))
            .await
            .unwrap()
    }

    async fn rows(&self) -> Vec<(u32, Vec<u8>)> {
        sqlx::query_as("SELECT seq, data FROM encrypted_wiki_live ORDER BY seq")
            .fetch_all(&self.state.db)
            .await
            .unwrap()
    }
}

async fn next(socket: &mut Socket) -> Message {
    loop {
        let m = tokio::time::timeout(std::time::Duration::from_secs(10), socket.next());
        match m.await.expect("nothing comes") {
            Some(Ok(Message::Ping(_))) => {}
            m => return m.unwrap().unwrap(),
        }
    }
}

/// The next thing said of that type; people who come and go are passed over.
async fn told(socket: &mut Socket, what: &str) -> Value {
    loop {
        let m = next(socket).await;
        let Message::Text(text) = &m else {
            panic!("{what} expected: {m:?}")
        };
        let said: Value = serde_json::from_str(text).unwrap();
        if said["type"] == what {
            return said;
        }
        assert_eq!(said["type"], "people", "{said}");
    }
}

/// The next change: its number, whether it came from someone who is there, and what it is.
async fn change(socket: &mut Socket) -> (u32, bool, Vec<u8>) {
    loop {
        match next(socket).await {
            Message::Binary(b) => {
                let n = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
                return (n(0), n(4) != 0, b[8..].to_vec());
            }
            Message::Text(_) => {}
            m => panic!("{m:?}"),
        }
    }
}

async fn closed(socket: &mut Socket) -> u16 {
    loop {
        match next(socket).await {
            Message::Close(Some(frame)) => return frame.code.into(),
            Message::Close(None) => return 0,
            _ => {}
        }
    }
}

async fn say(socket: &mut Socket, kind: u8, number: u32, data: &[u8]) {
    let mut m = vec![kind];
    m.extend(number.to_be_bytes());
    m.extend(data);
    socket.send(Message::binary(m)).await.unwrap();
}

#[tokio::test]
async fn what_one_types_reaches_the_others_and_stays() {
    let wiki = wiki().await;
    let mut alice = wiki.open(ALICE, 1).await;
    let hello = told(&mut alice, "hello").await;
    assert_eq!(
        (&hello["changes"], hello["people"].as_array().unwrap().len()),
        (&json!(0), 1)
    );
    let mut bob = wiki.open(BOB, 1).await;
    let his = told(&mut bob, "hello").await;
    assert_eq!(
        (&his["doc"], &his["people"][0]["id"]),
        (&hello["doc"], &json!(ALICE))
    );

    // both begin the text: the first counts, and the other hears it
    say(&mut alice, 2, 0, b"alice's").await;
    assert_eq!(told(&mut alice, "got").await["seq"], 1);
    say(&mut bob, 2, 0, b"bob's").await;
    assert_eq!(change(&mut bob).await, (1, true, b"alice's".to_vec()));
    say(&mut bob, 0, 0, b"two").await;
    assert_eq!(told(&mut bob, "got").await["seq"], 2);
    assert_eq!(change(&mut alice).await, (2, true, b"two".to_vec()));
    say(&mut alice, 0, 0, b"three").await;
    told(&mut alice, "got").await;

    // the whole in the place of the first two; whoever comes later gets that and the rest
    say(&mut alice, 1, 2, b"one and two").await;
    say(&mut alice, 0, 0, b"four").await;
    told(&mut alice, "got").await;
    let mut late = wiki.open(BOB, 1).await;
    assert_eq!(told(&mut late, "hello").await["changes"], 3);
    let all = [(2, "one and two"), (3, "three"), (4, "four")];
    for (seq, text) in all {
        assert_eq!(
            change(&mut late).await,
            (seq, false, text.as_bytes().to_vec())
        );
    }
    tokio::time::sleep(super::KEEP_AFTER + std::time::Duration::from_millis(500)).await;
    let kept = all.map(|(seq, text)| (seq, text.as_bytes().to_vec()));
    assert_eq!(wiki.rows().await, kept);

    // it is there for the next one, and gone once the last one out has it saved
    drop(late);
    for theirs in ["three", "four"] {
        assert_eq!(change(&mut bob).await.2, theirs.as_bytes());
    }
    say(&mut bob, 0, 0, b"five").await;
    told(&mut bob, "got").await;
    alice.close(None).await.unwrap();
    bob.close(None).await.unwrap();
    while !wiki.state.sealed_live.rooms.lock().await.is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(wiki.rows().await.len(), 4);
    let mut alice = wiki.open(ALICE, 1).await;
    let again = told(&mut alice, "hello").await;
    assert_eq!(
        (&again["doc"], &again["changes"]),
        (&hello["doc"], &json!(4))
    );
    for (seen, left) in [(4, 4), (5, 0)] {
        let clean = json!({ "type": "clean", "seq": seen }).to_string();
        alice.send(Message::text(clean)).await.unwrap();
        // (an answer that comes after it was taken in)
        alice.send(Message::Ping(vec![].into())).await.unwrap();
        while !matches!(next(&mut alice).await, Message::Pong(_)) {}
        assert_eq!(wiki.rows().await.len(), left);
    }
    // a change of the text that was forgotten is none of the next one
    say(&mut alice, 0, 0, b"six").await;
    assert_eq!(closed(&mut alice).await, 4009);
}

#[tokio::test]
async fn only_editors_with_the_newest_key_are_let_in() {
    let wiki = wiki().await;
    let page = wiki.page.as_str();
    for (user, page, key, origin, expected) in [
        (MALLORY, page, 1, Some(HERE), 403),
        (BOB, "nothing", 1, Some(HERE), 404),
        (BOB, page, 2, Some(HERE), 409),
        (BOB, page, 1, Some("https://evil.example"), 403),
        (BOB, page, 1, None, 403),
    ] {
        let answer = wiki.try_open(user, page, key, origin).await.err();
        assert_eq!(answer, Some(expected), "{user} {page} {key} {origin:?}");
    }

    // taken out: the connection ends, and for those who stay as well, who come back with the new key
    let (mut alice, mut bob) = (wiki.open(ALICE, 1).await, wiki.open(BOB, 1).await);
    say(&mut alice, 2, 0, b"text").await;
    change(&mut bob).await;
    let renewed = json!({ "space": wiki.space, "generation": 1, "remove": BOB,
        "keys": [{ "user": ALICE, "key": "-----BEGIN PGP MESSAGE-----" }] });
    api(
        &wiki.app,
        ALICE,
        "POST",
        "/api/wiki/encrypted/renew",
        renewed,
    )
    .await;
    assert_eq!(
        (closed(&mut alice).await, closed(&mut bob).await),
        (4009, 4009)
    );
    let refused = async |user, key| wiki.try_open(user, page, key, Some(HERE)).await.err();
    assert_eq!(
        (
            refused(BOB, 1).await,
            refused(BOB, 2).await,
            refused(ALICE, 1).await
        ),
        (Some(403), Some(403), Some(409))
    );
    let mut alice = wiki.open(ALICE, 2).await;
    assert_eq!(told(&mut alice, "hello").await["changes"], 1);

    // who only reads does not write; who leaves is out at once
    wiki.add_bob("viewer", 2).await;
    assert_eq!(refused(BOB, 2).await, Some(403));
    let leave = format!("/api/wiki/encrypted/member?space={}", wiki.space);
    api(&wiki.app, BOB, "DELETE", &leave, Value::Null).await;
    wiki.add_bob("editor", 2).await;
    let mut bob = wiki.open(BOB, 2).await;
    told(&mut bob, "hello").await;
    api(&wiki.app, BOB, "DELETE", &leave, Value::Null).await;
    assert_eq!(closed(&mut bob).await, 4403);

    // a page in the trash keeps nothing of it
    let path = format!(
        "/admin/api/collections/sealed/entries/{page}?space={}&force=true",
        wiki.space
    );
    assert_eq!(wiki.rows().await.len(), 1);
    let delete = axum::http::Method::DELETE;
    let cms = &wiki.state.wiki;
    let (status, answer) = crate::wiki::ask_as(cms, ALICE, None, delete, &path, None)
        .await
        .unwrap();
    assert!(status.is_success(), "{answer}");
    super::forget_page(&wiki.state.db, &wiki.space, page)
        .await
        .unwrap();
    assert!(wiki.rows().await.is_empty());
}
