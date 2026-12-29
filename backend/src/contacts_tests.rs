//! Saving a contact against a CardDAV server: nothing the form does not show is lost, and nothing changed on
//! the server meanwhile is overwritten.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use serde_json::{Value, json};

use crate::cross_user_tests::{Payload, call, case, router};
use crate::db::{self, CalDavAccountId};
use crate::jmap::api_tests::{USER, app_state};
use crate::oidc::AppState;

/// As an iPhone writes a card: grouped properties with labels, types in lower case, several per number.
const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Apple Inc.//iPhone OS 18.0//EN\r\nUID:c1\r\n\
    N:Meyer;Anna;Maria;Dr.;\r\nFN:Dr. Anna Maria Meyer\r\nORG:Acme\\, Inc.;Sales;Europe\r\nTITLE:Buyer\r\n\
    EMAIL;type=INTERNET;type=WORK;type=pref:anna@acme.example\r\n\
    TEL;type=CELL;type=VOICE;type=pref:+49 1\r\n\
    item1.TEL:+49 2\r\nitem1.X-ABLabel:Front desk\r\n\
    item2.ADR;type=HOME:PO 7;2nd floor;Main St 1;Berlin;;10115;Germany\r\nitem2.X-ABADR:de\r\n\
    item3.URL;type=pref:https://acme.example\r\nitem3.X-ABLabel:_$!<HomePage>!$_\r\n\
    NOTE:Met in\r\n  May\\, 2025\r\nBDAY:1980-02-03\r\nEND:VCARD\r\n";

/// The server's one card and its version; `None`: deleted. `race`: replaces the card right before each PUT.
#[derive(Default)]
struct Dav {
    card: Option<(String, u32)>,
    race: Option<String>,
    puts: usize,
    /// answers a PUT without the new ETag
    silent: bool,
}

type Shared = Arc<Mutex<Dav>>;

async fn dav() -> (String, Shared) {
    let shared: Shared = Arc::default();
    let dav = shared.clone();
    let app = axum::Router::new().fallback(move |req: Request<Body>| {
        let dav = dav.clone();
        async move {
            let (parts, body) = req.into_parts();
            let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            let header = |name: &str| {
                parts
                    .headers
                    .get(name)
                    .map(|v| v.to_str().unwrap().to_owned())
            };
            let answer = |status: u16, etag: Option<u32>, body: String| {
                let mut resp = Response::builder().status(status);
                if let Some(v) = etag {
                    resp = resp.header("etag", format!("\"v{v}\""));
                }
                resp.body(Body::from(body)).unwrap()
            };
            let mut dav = dav.lock().unwrap();
            match parts.method.as_str() {
                "GET" => match &dav.card {
                    Some((card, v)) => answer(200, Some(*v), card.clone()),
                    None => answer(404, None, String::new()),
                },
                "PUT" => {
                    dav.puts += 1;
                    if let Some(card) = dav.race.clone() {
                        let v = dav.card.as_ref().map_or(0, |(_, v)| *v);
                        dav.card = Some((card, v + 1));
                    }
                    let current = dav.card.as_ref().map(|(_, v)| format!("\"v{v}\""));
                    let refused = match (header("if-match"), header("if-none-match")) {
                        (Some(tag), _) => current != Some(tag),
                        (_, Some(_)) => current.is_some(),
                        _ => false,
                    };
                    if refused {
                        return answer(412, None, String::new());
                    }
                    let v = dav.card.as_ref().map_or(0, |(_, v)| *v) + 1;
                    dav.card = Some((body, v));
                    answer(201, Some(v).filter(|_| !dav.silent), String::new())
                }
                _ => answer(405, None, String::new()),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, shared)
}

struct Setup {
    state: AppState,
    account: String,
    book: String,
    dav: Shared,
}

/// A user whose address book holds `card`, synced (version 1).
async fn setup(card: &str) -> Setup {
    let (url, dav) = dav().await;
    let state = app_state().await;
    let settings = db::UserSettings {
        caldav_base_url: url.clone(),
        caldav_username: "u".into(),
        caldav_password: "p".into(),
    };
    let account = db::upsert_caldav_account(
        &state.db,
        USER,
        None,
        None,
        &settings,
        &state.encryption_key,
    )
    .await
    .unwrap();
    let book = format!("{url}/book/");
    db::upsert_cached_addressbook(&state.db, &account, &book, "Book")
        .await
        .unwrap();
    let setup = Setup {
        state,
        account,
        book,
        dav,
    };
    setup.server_has(card, 1);
    setup.sync().await;
    setup
}

impl Setup {
    fn server_has(&self, card: &str, version: u32) {
        self.dav.lock().unwrap().card = Some((card.to_owned(), version));
    }

    fn server_card(&self) -> String {
        self.dav.lock().unwrap().card.clone().unwrap().0
    }

    /// The server's card into the cache, as a sync does.
    async fn sync(&self) {
        let (card, version) = self.dav.lock().unwrap().card.clone().unwrap();
        let changed = vec![(format!("{}x.vcf", self.book), format!("v{version}"), card)];
        db::apply_incremental_contact_sync(
            &self.state.db,
            &self.account,
            &self.book,
            changed,
            vec![],
            "t",
            None,
        )
        .await
        .unwrap();
    }

    /// The contact as the page has it.
    async fn shown(&self) -> Value {
        let (_, body) = call(
            &router(&self.state),
            USER,
            &case("GET", "/api/contacts", Payload::None),
        )
        .await;
        serde_json::from_str::<Value>(&body).unwrap()["contacts"][0].clone()
    }

    /// Saves the form opened on `shown` and changed by `edit`, as the page does.
    async fn save(&self, shown: &Value, edit: impl FnOnce(&mut Value)) -> (StatusCode, String) {
        let fields = ["fn_name", "emails", "phones", "addresses", "org"];
        let base: serde_json::Map<String, Value> = fields
            .iter()
            .map(|f| (f.to_string(), shown[f].clone()))
            .collect();
        let mut body = Value::Object(base.clone());
        edit(&mut body);
        body["uid"] = shown["uid"].clone();
        body["account_id"] = json!(self.account);
        body["addressbook_href"] = json!(self.book);
        body["base"] = Value::Object(base);
        call(
            &router(&self.state),
            USER,
            &case("POST", "/api/contact", Payload::Json(body)),
        )
        .await
    }

    async fn cached(&self) -> db::CachedContact {
        let id = CalDavAccountId::internal(&self.account);
        db::get_contact(&self.state.db, id, &self.book, "c1")
            .await
            .unwrap()
            .unwrap()
    }
}

/// `card` without the lines an edit renews.
fn lines(card: &str) -> Vec<&str> {
    card.split("\r\n")
        .filter(|l| !l.is_empty() && !l.starts_with("PRODID"))
        .collect()
}

#[tokio::test]
async fn an_edit_changes_only_its_line() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    let (status, body) = s
        .save(&shown, |c| {
            c["emails"][0]["value"] = json!("am@acme.example")
        })
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // (the names of a rewritten line's parameters in upper case)
    let expected = CARD.replace(
        "EMAIL;type=INTERNET;type=WORK;type=pref:anna@acme.example",
        "EMAIL;TYPE=INTERNET;TYPE=WORK;TYPE=pref:am@acme.example",
    );
    let saved = s.server_card();
    assert_eq!(lines(&saved), lines(&expected));
    let cached = s.cached().await;
    assert_eq!((cached.raw_vcard, cached.etag), (saved, "v2".to_owned()));
}

#[tokio::test]
async fn name_parts_survive() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.save(&shown, |c| c["phones"] = json!([])).await;
    assert!(s.server_card().contains("\r\nN:Meyer;Anna;Maria;Dr.;\r\n"));
}

#[tokio::test]
async fn departments_survive() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.save(&shown, |c| c["phones"] = json!([])).await;
    assert!(
        s.server_card()
            .contains("\r\nORG:Acme\\, Inc.;Sales;Europe\r\n")
    );
}

#[tokio::test]
async fn grouped_properties_survive_and_are_shown() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.save(&shown, |c| c["fn_name"] = json!("Dr. Anna Maria Schulz"))
        .await;
    let saved = s.server_card();
    assert!(saved.contains(
        "\r\nitem3.URL;type=pref:https://acme.example\r\nitem3.X-ABLabel:_$!<HomePage>!$_\r\n"
    ));
    assert!(saved.contains("\r\nitem1.TEL:+49 2\r\nitem1.X-ABLabel:Front desk\r\n"));
    assert_eq!(shown["phones"][1]["value"], "+49 2");
    assert_eq!(shown["phones"][1]["name"], "Front desk");
    assert_eq!(shown["addresses"][0]["street"], "Main St 1");
}

#[tokio::test]
async fn a_change_on_the_phone_since_the_last_sync_is_kept() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.server_has(
        &CARD
            .replace("TITLE:Buyer", "TITLE:Head of Buying")
            .replace("+49 1", "+49 111"),
        2,
    );
    let (status, body) = s
        .save(&shown, |c| {
            c["emails"][0]["value"] = json!("am@acme.example")
        })
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = s.server_card();
    for kept in [
        "TITLE:Head of Buying",
        "pref:+49 111\r\n",
        "am@acme.example",
    ] {
        assert!(saved.contains(kept), "{kept} in {saved}");
    }
    assert!(!saved.contains("pref:+49 1\r\n"), "{saved}");
    // the answer is the card as it is now, the other change included
    let answer: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(answer["phones"][0]["value"], "+49 111");
}

/// Without an ETag to compare (the server did not say it at the last save), the card is read before it is written.
#[tokio::test]
async fn without_an_etag_the_card_is_read_first() {
    let s = setup(CARD).await;
    s.dav.lock().unwrap().silent = true;
    let shown = s.shown().await;
    s.save(&shown, |c| c["org"] = json!("Acme")).await;
    assert_eq!(s.cached().await.etag, "");
    let theirs = s.server_card().replace("TITLE:Buyer", "TITLE:Boss");
    s.server_has(&theirs, 7);
    let shown = s.shown().await;
    s.save(&shown, |c| c["org"] = json!("Acme AG")).await;
    let saved = s.server_card();
    assert!(saved.contains("ORG:Acme AG;Sales;Europe\r\n"), "{saved}");
    assert!(saved.contains("TITLE:Boss\r\n"), "{saved}");
}

/// The form was opened before a sync brought another change: what it shows of that is old, not the user's edit.
#[tokio::test]
async fn a_change_synced_while_the_form_is_open_is_kept() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.server_has(&CARD.replace("+49 1", "+49 111"), 2);
    s.sync().await;
    s.save(&shown, |c| c["org"] = json!("Acme AG")).await;
    let saved = s.server_card();
    assert!(saved.contains("pref:+49 111\r\n"), "{saved}");
    assert!(!saved.contains("pref:+49 1\r\n"), "{saved}");
}

/// A card that changes under every write, or is gone, is not written; the cache stays as it was.
#[tokio::test]
async fn a_second_conflict_and_a_deleted_card_are_refused() {
    let s = setup(CARD).await;
    let shown = s.shown().await;
    s.dav.lock().unwrap().race = Some(CARD.replace("Buyer", "Boss"));
    let (status, _) = s.save(&shown, |c| c["org"] = json!("Acme")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(s.dav.lock().unwrap().puts, 2);
    assert!(s.server_card().contains("TITLE:Boss"));
    {
        let mut dav = s.dav.lock().unwrap();
        dav.race = None;
        dav.card = None;
    }
    let (status, _) = s.save(&shown, |c| c["org"] = json!("Acme")).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(s.dav.lock().unwrap().card.is_none());
    assert_eq!(
        s.cached().await.raw_vcard,
        CARD.trim_end_matches('\n').to_owned() + "\n"
    );
}
